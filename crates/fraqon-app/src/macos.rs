//! Fraqon macOS 运行时：常驻托盘 + 全局热键 + 一次性的截图会话。
//!
//! 和 M1 的区别是「生命周期」：M1 是启动即截图、截完就退出；M2 变成常驻进程，
//! 平时没有窗口，只在热键/托盘触发时开一个覆盖层窗口，截完销毁窗口回到待机。
//!
//! 三条硬约束（都是 M1 踩出来的，改动前先看 [`docs/BENCH.md`](../../../docs/BENCH.md)）：
//!
//! 1. 抓帧必须在子线程，结果经 `EventLoopProxy` 回投；主线程用
//!    `ControlFlow::Wait` 真正阻塞，否则 SCK 的完成回调等不到。
//! 2. 覆盖层窗口必须等帧就绪再 `set_visible(true)`，否则截到的是自己。
//! 3. 覆盖层不进原生全屏，用 `NSWindow` 提到 `NSStatusWindowLevel + 1` 再铺满整屏。

use std::collections::VecDeque;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, OnceLock};

use std::time::{Duration, Instant};

use crate::present::Presenter;
use crate::snap::WindowHit;
use fraqon_capture::{Frame, RectInPixels};
use fraqon_config::{DefaultTool, HotkeySlot, Hotkeys, KeyCombo, SaveFormat, Settings, ThemeMode};
use fraqon_core::annotate::{Annotator, Tool};
use fraqon_core::color::ColorPreset;
use fraqon_core::geometry::{DisplaySpace, Global, Logical, Point, Rect, Size};
use fraqon_core::magnifier;
use fraqon_core::selection::{Phase, SelectionMachine, refit_aspect};
use fraqon_core::snap;
use fraqon_overlay::prefs::{PrefsTab, UpdateInfo, UpdateState};
use fraqon_overlay::{Backdrop, CursorKind, OverlayRenderer, OverlayScene};
use fraqon_platform::{
    Hotkey, Key as PlatformKey, MacSystem, Modifiers, Permission, PermissionState,
    SystemIntegration,
};
use fraqon_ui::Theme;
use tray_icon::TrayIcon;
use winit::application::ApplicationHandler;
use winit::dpi::{LogicalPosition, LogicalSize, PhysicalPosition, PhysicalSize};
use winit::event::{ElementState, Ime, MouseButton, MouseScrollDelta, WindowEvent};
use winit::event_loop::{ActiveEventLoop, ControlFlow, EventLoop, EventLoopProxy};
use winit::keyboard::{Key, ModifiersState, NamedKey};
use winit::window::{CursorIcon, Window, WindowLevel};

/// 文字识别临时图序号：并发触发过时同一进程会写同一个文件，必须分开。
static TEXT_JOB_SEQ: AtomicU64 = AtomicU64::new(1);

/// 托盘菜单动作。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum ColorFormat {
    Hex,
    Rgb,
    Decimal,
    /// T：按设置里的取色格式（含自定义模板）输出。
    Preset,
}

/// 本次截图使用的系统指针：像素、热点和全局位置。
///
/// 抓帧完成时会用 `snapshot_cursor` 整份重拍，跟随等待期间的光标形状变化。
struct CursorSnapshot {
    rgba: Vec<u8>,
    width: u32,
    height: u32,
    hot_x: f64,
    hot_y: f64,
    /// 全局逻辑点坐标。
    at_x: f64,
    at_y: f64,
}

/// 一次 OCR 会话。模式开关在结果窗里，选区在覆盖层里。
#[derive(Clone, Copy, Debug)]
struct OcrSession {
    rect: Rect<Logical>,
    /// 这块固定区域属于哪块屏；换屏时需要按屏幕尺寸重新落位。
    display_origin: (f64, f64),
    /// 所属屏幕的逻辑点尺寸，用于把固定区域按相对位置映射到另一块屏。
    display_size: (f64, f64),
    continuous: bool,
    fixed: bool,
}

/// 触发文字任务那一刻的 OCR/翻译选项。后台线程不读 `self`，把需要的字段拷进来。
#[derive(Clone, Copy, Debug)]
struct TextOptions {
    join_lines: bool,
    tidy_punct: bool,
    qr: bool,
    target: fraqon_config::TranslateLang,
}

/// 一次排队的文字识别任务。OCR / 翻译都走这一条队列，
/// 保证连续识别按触发顺序出结果，不会两个线程同时跑、结果乱序盖面板。
#[derive(Debug)]
struct OcrJob {
    path: std::path::PathBuf,
    title: &'static str,
    post: PostProcess,
    continuous: bool,
    fixed: bool,
    options: TextOptions,
    /// 触发这一单时的结果窗代数；关窗后旧单的结果即使晚到也不能重开窗。
    generation: u64,
}

/// 托盘菜单动作。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum MenuAction {
    Capture,
    /// 直接截光标下面的那块窗口，不用框选。
    /// 以光标为中心截一块 400 × 300。
    /// 复用上一次确认的选区。
    /// 滚动长截图：先框一条，之后自动滚着抓、拼成一张长图。
    CaptureLong,
    /// 多窗口：点几个窗口，排成一列拼成一张。
    CaptureMulti,
    /// ⌥S：把剪贴板里的图钉到光标处。
    PinClipboard,
    /// ⌥D：延时几秒后整屏截一张。
    DelayFull,
    /// ⌥R：带壳截图——截一窗，套进 macOS 窗口壳里。
    Frame,
    /// ⌥O：框选后识别文字，贴进剪贴板。
    Ocr,
    /// ⌥T：框选后识别 + 翻译，贴进剪贴板。
    Translate,
    /// ⌥W：开始 / 停止录屏。
    Record,
    /// ⌥⇧P：录屏暂停 / 继续。
    RecordPause,
    /// ⌃⌥⇧W：框一块区域录屏。
    RecordArea,
    /// ⌥E：开始 / 停止录音。
    Audio,
    /// ⌥F：把贴图库（所有贴图）提到前面。
    PinLib,
    /// 截图成品库：保存目录里的历史成品。
    Shelf,
    /// 打开可再次编辑的 `.fraqon` 标注文档。
    OpenDocument,
    /// ⌥K：OCR 索引里搜字。
    Search,
    /// ⌥P：命令面板（内置命令 + 插件命令）。
    Palette,
    /// 新建便签（命令面板 / 托盘共用）。
    NewNote,
    /// ⌥⇧V：打开剪贴板历史。
    Clipboard,
    Reveal,
    Preferences,
    Quit,
}

/// 命令面板里一条命令的来源。
#[derive(Clone, Debug)]
enum PaletteRun {
    /// 内置动作，直接复用托盘那套 MenuAction。
    Builtin(MenuAction),
    /// 插件命令：插件下标 + 命令 id。
    Plugin(usize, String),
    /// 打开插件市场。
    Market,
    /// 启用 / 停用某个插件：插件 id。
    TogglePlugin(String),
}

#[derive(Clone, Debug)]
struct PaletteEntry {
    title: String,
    source: &'static str,
    run: PaletteRun,
}

/// 成品交出去之前要做的二次加工。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum PostProcess {
    /// 原样交出去。
    None,
    /// 套一层窗口壳（带壳截图）。
    Shell,
    /// 识别文字，把文本进剪贴板。
    Ocr,
    /// 识别 + 翻译，把译文进剪贴板。
    Translate,
}

/// 启动时静默比对市场索引后，发现的一条可升级插件。
#[derive(Clone, Debug)]
struct PluginUpdate {
    name: String,
    old: String,
    new: String,
}

/// 事件循环收到的外部事件：热键、托盘菜单、抓帧结果。
#[derive(Debug)]
pub(crate) enum AppEvent {
    Hotkey,
    /// ⌥H：隐藏/显示全部贴图。
    TogglePins,
    Menu(MenuAction),
    /// 某一个动作的专属快捷键（窗口 / 预设区域 / 上次区域 / 长图 / 多窗口）。
    HotkeyMode(CaptureMode),
    /// 拖拽会话结束：true 表示目标应用真的接收了文件。
    DragFinished(bool),
    /// 点了菜单栏图标：带着图标矩形来，面板贴着它开。
    TrayClick(tray_icon::Rect),
    /// 鼠标移进（true）/ 移出（false）菜单栏图标；附带图标矩形。
    TrayHover(bool, tray_icon::Rect),
    /// 新建便签（需要 ActiveEventLoop 建窗，先转一圈）。
    NewNote,
    /// 全局搜索：OCR 索引里找字。
    Search,
    /// 命令面板。
    Palette,
    /// 长截图期间全局左键点击（系统坐标，逻辑点）。
    LongGlobalClick(f64, f64),
    /// 长截图期间全局按键（keyCode）。
    LongGlobalKey(u16),
    /// 长截图期间全局滚轮（像素增量，正数向上）。
    LongScroll(f32),
    /// 后台 OCR 完的文字，回主线程追加进全文索引。
    IndexText(String),
    /// 命令面板：用户选中了第 n 条。
    PaletteRun(usize),
    /// 自动化钩子：直接打开插件市场。
    OpenMarket,
    /// 检查更新（About 页按钮）。
    CheckUpdate,
    /// 整屏像素按需补齐的结果：抓帧线程只带回原生 CGImage，像素由另一条
    /// 线程补（24 MB 的 BGRA→RGBA 重排不进「帧到达」）。
    FramePixels(std::sync::Arc<[u8]>),
    /// 用户点了「立即更新」：下载 + 校验 + 解包。
    UpdateInstall(crate::updates::Release),
    /// 更新包下载进度 0–100（后台线程每读到一次文件大小就报一次）。
    UpdateProgress(f32),
    /// 更新包准备好了（`Fraqon.app` 路径 + 版本），主线程做替换并退出。
    UpdateReady(Result<(std::path::PathBuf, String), String>),
    /// 启动后台检查插件更新。
    CheckPluginUpdates,
    /// 插件更新检查结果：逐条可升级项。
    PluginUpdates(Vec<PluginUpdate>),
    /// 首启权限引导。
    Guide,
    /// 更新清单回来了。
    UpdateChecked(Result<crate::updates::Release, String>),
    /// 插件市场：装第 n 个条目（回事件循环起线程）。
    MarketInstall(usize),
    /// 插件市场：先弹确认窗（记下待装下标）。
    MarketConfirm(usize),
    /// 插件市场：索引拉回来了。
    MarketLoaded(Result<Vec<crate::market::Entry>, String>),
    /// 插件市场：某个插件装完了。
    MarketInstalled {
        name: String,
        upgraded: bool,
        result: Result<String, String>,
    },
    /// 命令面板：插件子进程跑完了。
    /// 插件命令热键：热键 id（1000 + 注册表下标），主线程再查表。
    PluginHotkey(u32),
    PluginDone {
        title: String,
        result: Result<String, String>,
    },
    /// 贴图缩放攒到一帧了，可以落地。
    PinZoom,
    /// 抓帧结果 + 用过的后端（首次抓帧时顺带创建，之后复用，省掉每次重新枚举显示器）。
    Frame(Result<(Frame, Arc<fraqon_capture_mac::MacCapture>), String>),
    /// 窗口模式：光标下那块窗口的独立抓图（与整屏抓帧并行跑的），
    /// 带回窗口号好和帧到达时重新命中的窗口对齐。
    WindowClean(Result<(u32, Frame), String>),
    /// 启动预热：后端已就绪且管线已跑过一次。
    Warm(Arc<fraqon_capture_mac::MacCapture>),
    /// 后台编好的 PNG，回主线程追加到剪贴板（`NSPasteboard` 只能在主线程动）。
    Encoded(Vec<u8>),
    /// 自动化钩子：直接打开某个页签的偏好设置。
    OpenPrefs(PrefsTab),
    /// 晾衣绳滑入结束后补一帧，让风吹动和最终位置对齐。
    ShelfRefresh,
    /// 长图拼好了。
    LongDone(Result<Frame, String>),
    /// 手动长截图：用户滚动后抓到的新视口。
    LongStep(Result<Frame, String>),
    /// OCR / 翻译出的文字，回主线程开结果窗。
    TextResult {
        title: &'static str,
        body: String,
        continuous: bool,
        fixed: bool,
        generation: u64,
    },
    /// 一单文字任务彻底结束（成功、没认出字或失败都算），队列可以放下一单。
    TextFinished,
    /// 自动化钩子：事件循环起来后回报托盘图标的真实矩形（起跑时 `rect()` 还是 0）。
    ProbeTray,
}

pub(crate) fn run() {
    tracing_subscriber::fmt()
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_default_env()
                .unwrap_or_else(|_| tracing_subscriber::EnvFilter::new("info")),
        )
        .init();

    install_crash_hook();

    if !acquire_single_instance() {
        tracing::warn!("已有 Fraqon 在运行，本次启动退出");
        return;
    }

    let event_loop = EventLoop::<AppEvent>::with_user_event()
        .build()
        .expect("event loop");
    let proxy = event_loop.create_proxy();
    let mut app = App::new(proxy);
    event_loop.run_app(&mut app).expect("run app");
}

/// 单实例锁：两个 Fraqon 同时运行会各注册一份 Carbon 全局热键，
/// 一次 ⌥A 会被两个进程同时收到，结果就是「按一次截两张图」。
///
/// 用 flock 而不是 PID 文件：进程被 kill -9 时内核自动释放锁，不会留下
/// 一个需要人工清理的死 PID。锁文件留在临时目录，只作为 inode 载体。
fn acquire_single_instance() -> bool {
    use std::fs::OpenOptions;
    use std::io::Write;

    static INSTANCE: OnceLock<std::fs::File> = OnceLock::new();
    let path = std::env::temp_dir().join("fraqon-single-instance.lock");
    let mut file = match OpenOptions::new()
        .create(true)
        .read(true)
        .write(true)
        .truncate(false)
        .open(&path)
    {
        Ok(file) => file,
        Err(err) => {
            // 临时目录都写不了时不要挡用户用应用，只记日志。
            tracing::warn!("单实例锁文件打不开：{err}");
            return true;
        }
    };
    // SAFETY: fd 由 file 持有，调用期间有效；flock 只在进程内使用。
    let locked = unsafe {
        libc::flock(
            std::os::fd::AsRawFd::as_raw_fd(&file),
            libc::LOCK_EX | libc::LOCK_NB,
        )
    };
    if locked != 0 {
        return false;
    }
    let pid = std::process::id();
    let _ = file.set_len(0);
    let _ = file.write_all(pid.to_string().as_bytes());
    let _ = INSTANCE.set(file);
    true
}

/// 崩溃日志：每次 panic 写一份到 `~/Library/Logs/Fraqon/crash-<时间>.log`，
/// 保留默认 hook（终端里仍能看到），再追加文件。V1 没有崩溃上报，这份文件
/// 就是用户反馈问题时唯一能拿到的现场。
fn install_crash_hook() {
    let default_hook = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        let stamp = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_secs())
            .unwrap_or(0);
        let dir = std::env::var_os("HOME")
            .map(std::path::PathBuf::from)
            .unwrap_or_default()
            .join("Library/Logs/Fraqon");
        let _ = std::fs::create_dir_all(&dir);
        let path = dir.join(format!("crash-{stamp}.log"));
        let backtrace = std::backtrace::Backtrace::force_capture();
        let body = format!(
            "Fraqon {} / {} \n时间戳：{stamp}\n位置：{:?}\n信息：{info}\n\n{backtrace}\n",
            crate::updates::current(),
            std::env::consts::OS,
            info.location(),
        );
        let _ = std::fs::write(&path, body);
        default_hook(info);
    }));
}

/// 幂等：把「一个快捷键组合」拆成平台层的修饰键 + 主键。
///
/// 只认截图工具真会用的键：F1–F19、单字符、Esc/Enter/Space/Tab/Delete。
/// 解析不了的组合返回 `None`，调用方退回默认值而不是悄悄失效。
fn hotkey_of(combo: &KeyCombo) -> Option<Hotkey> {
    if combo.is_empty() {
        return None;
    }
    let mut modifiers = Modifiers::none();
    let mut tokens = combo.as_str().split('+');
    let mut key = None;
    for token in tokens.by_ref() {
        match token {
            "Ctrl" => modifiers.ctrl = true,
            "Alt" => modifiers.alt = true,
            "Shift" => modifiers.shift = true,
            "Meta" => modifiers.meta = true,
            other => key = Some(other.to_owned()),
        }
    }
    let key = match key?.as_str() {
        "Esc" => PlatformKey::Escape,
        "Enter" => PlatformKey::Enter,
        "Space" => PlatformKey::Char(' '),
        "Tab" => PlatformKey::Char('\t'),
        "Delete" => PlatformKey::Char('\u{7f}'),
        other => {
            if let Some(digits) = other.strip_prefix('F')
                && let Ok(n) = digits.parse::<u8>()
                && (1..=19).contains(&n)
            {
                PlatformKey::Function(n)
            } else {
                let mut chars = other.chars();
                let ch = chars.next()?;
                if chars.next().is_some() {
                    return None;
                }
                PlatformKey::Char(ch)
            }
        }
    };
    Some(Hotkey::new(modifiers, key))
}

/// 把当前设置里的八个快捷键全挂上。改键成功后会再调它一次。
///
/// 每个槽位返回注册结果：失败不会静默——设置页拿它决定要不要回退。
fn register_all_hotkeys(system: &MacSystem, keys: &Hotkeys) -> Vec<Result<(), String>> {
    let mut results: Vec<Result<(), String>> =
        vec![Err("未注册".to_owned()); HotkeySlot::ALL.len()];
    for slot in HotkeySlot::ALL {
        let Some(hotkey) = hotkey_of(slot.get(keys)) else {
            results[slot.index() - 1] = Err("组合解析不了".to_owned());
            continue;
        };
        match system.register_hotkey(hotkey, slot.index() as u32) {
            Ok(()) => {
                tracing::info!("全局热键就绪：{} {}", hotkey.label(), slot.label());
                results[slot.index() - 1] = Ok(());
            }
            Err(err) => {
                tracing::error!("热键 {} 注册失败：{err}", hotkey.label());
                results[slot.index() - 1] = Err(err.to_string());
            }
        }
    }
    results
}

/// 插件命令热键注册：id 从 1000 起，与返回的映射表下标一一对应。
/// 配置里指向已卸载插件的项自然跳过，不占 id。
fn register_plugin_hotkeys(
    system: &MacSystem,
    keys: &std::collections::BTreeMap<String, String>,
) -> Vec<(String, String)> {
    let mut map = Vec::new();
    for (key, combo) in keys {
        let Some((plugin, command)) = key.split_once("::") else {
            continue;
        };
        if combo.trim().is_empty() {
            continue;
        }
        let Some(hotkey) = hotkey_of(&fraqon_config::KeyCombo::new(combo)) else {
            tracing::error!("插件热键解析不了：{key} = {combo}");
            continue;
        };
        let id = 1000 + map.len() as u32;
        map.push((plugin.to_owned(), command.to_owned()));
        match system.register_hotkey(hotkey, id) {
            Ok(()) => tracing::info!("插件热键就绪：{} {}", hotkey.label(), key),
            Err(err) => tracing::error!("插件热键 {key} 注册失败：{err}"),
        }
    }
    map
}

/// 这一次会话怎么定选区。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum CaptureMode {
    /// 让用户自己框。
    Area,
    /// 整屏：抓完直接全选提交，不给框选机会。
    Full,
    /// 抓帧后直接选光标下的窗口。
    WindowUnderCursor,
    /// 抓帧后直接选光标周围一块固定尺寸。
    Preset,
    /// 抓帧后直接选上次那块（全局坐标存盘，跨会话也能用）。
    LastRegion,
    /// 框完选区之后不标注，改成自动滚动抓帧拼长图。
    Long,
    /// 点窗口累积选区，回车拼成一张。
    Multi,
    /// 框完选区直接开录，不截图。
    RecordArea,
}

/// 选区八个可拖拽的控制点：四角改两个方向，四边只改一个方向。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum ResizeHandle {
    TopLeft,
    Top,
    TopRight,
    Right,
    BottomRight,
    Bottom,
    BottomLeft,
    Left,
}

/// 选区控制点在逻辑点空间的位置；绘制和命中用同一份。
fn resize_handles(sel: Rect<Logical>) -> [(ResizeHandle, f64, f64); 8] {
    let cx = (sel.left() + sel.right()) / 2.0;
    let cy = (sel.top() + sel.bottom()) / 2.0;
    [
        (ResizeHandle::TopLeft, sel.left(), sel.top()),
        (ResizeHandle::Top, cx, sel.top()),
        (ResizeHandle::TopRight, sel.right(), sel.top()),
        (ResizeHandle::Right, sel.right(), cy),
        (ResizeHandle::BottomRight, sel.right(), sel.bottom()),
        (ResizeHandle::Bottom, cx, sel.bottom()),
        (ResizeHandle::BottomLeft, sel.left(), sel.bottom()),
        (ResizeHandle::Left, sel.left(), cy),
    ]
}

/// 命中选区的边线或角点。容差只覆盖边线两侧几像素，
/// 离开边线就回到普通工具光标，不做「整块都能拖」的模糊判断。
fn resize_hit_rect(sel: Rect<Logical>, p: Point<Logical>) -> Option<ResizeHandle> {
    const TOL: f64 = 6.0;
    let left =
        (p.x - sel.left()).abs() <= TOL && p.y >= sel.top() - TOL && p.y <= sel.bottom() + TOL;
    let right =
        (p.x - sel.right()).abs() <= TOL && p.y >= sel.top() - TOL && p.y <= sel.bottom() + TOL;
    let top = (p.y - sel.top()).abs() <= TOL && p.x >= sel.left() - TOL && p.x <= sel.right() + TOL;
    let bottom =
        (p.y - sel.bottom()).abs() <= TOL && p.x >= sel.left() - TOL && p.x <= sel.right() + TOL;
    match (left, right, top, bottom) {
        (true, _, true, _) => Some(ResizeHandle::TopLeft),
        (_, true, true, _) => Some(ResizeHandle::TopRight),
        (true, _, _, true) => Some(ResizeHandle::BottomLeft),
        (_, true, _, true) => Some(ResizeHandle::BottomRight),
        (true, _, _, _) => Some(ResizeHandle::Left),
        (_, true, _, _) => Some(ResizeHandle::Right),
        (_, _, true, _) => Some(ResizeHandle::Top),
        (_, _, _, true) => Some(ResizeHandle::Bottom),
        _ => None,
    }
}

/// 标注框的缩放方向 → 覆盖层自绘光标。角是斜向双箭头，边是单向箭头。
fn annotate_resize_cursor(corner: fraqon_core::annotate::ResizeCorner) -> CursorKind {
    use fraqon_core::annotate::ResizeCorner as C;
    match corner {
        C::Left | C::Right => CursorKind::ResizeEw,
        C::Top | C::Bottom => CursorKind::ResizeNs,
        C::TopLeft | C::BottomRight => CursorKind::ResizeNwse,
        C::TopRight | C::BottomLeft => CursorKind::ResizeNesw,
    }
}

/// 屏幕全局逻辑坐标 → 标注器坐标系里的缩放控制点。
///
/// 标注一律存在「选区内的相对坐标」里（落笔前要减选区原点），
/// 光标探测也必须走同一套换算，否则永远算不到框线上、光标一直是抓手。
fn annotate_corner_at(
    annotator: &fraqon_core::annotate::Annotator,
    selection: Rect<Logical>,
    at: Point<Logical>,
) -> Option<fraqon_core::annotate::ResizeCorner> {
    let local = Point::new(at.x - selection.left(), at.y - selection.top());
    annotator.resize_corner_at(local)
}

/// 一次进行中的录屏。helper 用哨兵文件停，`screencapture` 用 SIGINT 停。
struct Recording {
    child: std::process::Child,
    stop_file: Option<std::path::PathBuf>,
    /// 最终成品路径。
    out: std::path::PathBuf,
    /// GIF 的中间 MP4，转完就删。
    temp: Option<std::path::PathBuf>,
    /// 暂停哨兵：helper 看到这个文件就把时间轴冻住。
    pause_file: Option<std::path::PathBuf>,
    /// 摄像头 / 点击高亮 helper（独立进程，才会被 SCK 录进去）。
    cam_child: Option<std::process::Child>,
    cam_stop: Option<std::path::PathBuf>,
    paused: bool,
}

struct LongCapture {
    rect: Rect<Logical>,
    display: usize,
    scale: f64,
    pid: Option<i32>,
    /// 选区下面的目标窗口号：抓帧只抓这个窗口，避免把覆盖层截进去。
    window_id: Option<u32>,
    /// 目标窗口的全局矩形（逻辑点），用于把选区裁出窗口内偏移。
    window_rect: Option<Rect<Global>>,
    stitcher: Option<fraqon_core::scroll::Stitcher>,
}

/// 正在拖动工具条：按下点、按下时的偏移、默认位置外框。
struct ToolbarDrag {
    start: Point<Logical>,
    start_offset: (f32, f32),
    bar: skia_safe::Rect,
}

/// 上一次截图会话收尾时留下的覆盖层（窗口 + 图层），留给下一次复用。
///
/// 覆盖层每个会话几乎都是「同一块屏、同一缩放」的全屏窗口，`create_window`
/// 加取 `CAMetalLayer` 在冷启要 300 ms 级、热态也要 10 ms 级，而这段正好卡在
/// 「按下快捷键 → 看到蒙版」上。窗口留着不销毁，下次尺寸一致就直接拿回来。
struct SpareOverlay {
    window: Arc<Window>,
    presenter: Presenter,
    size: winit::dpi::PhysicalSize<u32>,
    scale: f64,
}

struct App {
    window: Option<Arc<Window>>,
    presenter: Option<Presenter>,
    /// 上次会话留下的覆盖层，见 [`SpareOverlay`]。
    overlay_spare: Option<SpareOverlay>,
    /// 本次会话的窗口号是不是那张截图覆盖层。只有它才值得留成 `overlay_spare`
    /// ——「打开标注文档」也会占 `window`/`presenter`，那份尺寸不是整屏。
    capture_window_id: Option<winit::window::WindowId>,
    renderer: Option<OverlayRenderer>,
    /// 底图（冻结帧那层）是否需要重画。底图是静态的，只有新帧到达或窗口
    /// 尺寸变化时才置脏；鼠标拖动只重画上面的装饰层。
    base_dirty: bool,
    /// 整屏蒙版层需要重画（换主题 / 换尺寸 / 新会话）。
    scrim_dirty: bool,
    /// 上一帧补丁的脏区，和本帧取并集后一起盖掉，避免残影。
    patch_last: Option<[u32; 4]>,
    /// 已提交给合成器的吸附高亮矩形，避免每次鼠标移动都改 12 个图层。
    snap_last: Option<([u32; 4], (u8, u8, u8))>,
    scene: OverlayScene,
    /// 最近一次设给窗口的系统光标，只在类型变化时才重新设，避免每次
    /// 鼠标移动都触碰 Cocoa 光标状态。
    last_cursor: Option<CursorKind>,
    selection: SelectionMachine,
    size: PhysicalSize<u32>,
    scale: f64,
    /// 当前会话的整屏帧，未就绪时为 `None`。
    frame: Option<Frame>,
    /// 按下快捷键时的系统指针形状 + 抓帧时的实时位置；区域/窗口模式抓完帧后合成。
    pending_cursor: Option<CursorSnapshot>,
    /// 当前 OCR 会话：连续识别合并文本，固定区域复用选区。
    ocr_session: Option<OcrSession>,
    /// 文字识别单任务串行队列：前一张没出结果，后一张先排队。
    ocr_queue: VecDeque<OcrJob>,
    /// 是否已有识别/翻译线程在跑。
    ocr_busy: bool,
    /// 取消在跑的 OCR 子进程并清空排队任务；结果窗关掉时置位。
    ocr_cancel: Arc<AtomicBool>,
    /// 固定区域模式：这次抓完帧直接按这个选区识别，不再让用户重选。
    reuse_ocr_rect: Option<Rect<Logical>>,
    /// OCR 结果窗是否还开着；连续识别只在窗口开着时合并。
    text_open: bool,
    /// 结果窗代数：关窗时 +1，旧任务晚到的结果按代数丢弃。
    text_generation: u64,
    proxy: EventLoopProxy<AppEvent>,
    tray: Option<TrayIcon>,
    /// 托盘图标最近一次报上来的物理矩形：绳头要从图标正下方垂下来。
    tray_rect: Option<tray_icon::Rect>,
    /// 托盘下拉面板（自绘）。开着的时候点别处要收起来。
    menu: Option<crate::menu::MenuWindow>,
    /// 多窗口模式已选中的窗口（窗口坐标、逻辑点）。
    multi: Vec<Rect<Logical>>,
    /// 热键/菜单触发到覆盖层首帧可交互的计时起点。
    trigger_at: Option<Instant>,
    /// 延时装截：到点再开工。`(到点时间, 这次怎么定选区)`。
    pending: Option<(Instant, CaptureMode)>,
    /// 当前会话怎么定选区。
    mode: CaptureMode,
    /// 手动长截图会话：选区固定，用户在框内滚动，后台抓帧拼接。
    long: Option<LongCapture>,
    /// 下一次抓帧的时间（滚轮停下后再抓，避免抓到滚动过程中的糊帧）。
    long_due: Option<Instant>,
    /// 当前是否把覆盖层设成可接收鼠标（光标在长截图小工具条上时为 true）。
    long_hit_testing: bool,
    /// 滚轮像素余量：触控板小增量累加，避免被取整吞掉。
    long_wheel_frac: f32,
    /// 是否已经有一张长截图抓帧在路上。
    long_busy: bool,
    /// 长截图上一次重绘的时间，用来限制滚动中工具条文字刷新频率。
    long_last_draw: Option<Instant>,
    /// 最近一次收到滚轮的时间：只有滚动活跃时才持续抓帧。
    long_last_scroll: Option<Instant>,
    /// 长截图期间鼠标左键上一拍是否按下，用来在忽略命中的窗口上仍能点到工具条。
    long_mouse_was_down: bool,
    /// 长截图期间安装的 AppKit 全局事件监听，负责在窗口忽略鼠标时也能点工具条、按 Esc/Enter。
    long_monitor: Option<objc2::rc::Retained<objc2::runtime::AnyObject>>,
    /// 长截图工具条的独立点击窗：覆盖层忽略鼠标时，它单独接收按钮点击。
    long_click_window: Option<Arc<Window>>,
    /// 滚轮投递期间临时让事件穿到下层，之后恢复命中的时间点。
    long_passthrough_until: Option<Instant>,
    /// 触控板/滚轮每帧的增量很小，攒到 24 像素再投递，避免细碎事件被吞。
    long_wheel_accum: f32,
    long_synth_until: Option<Instant>,
    /// 已经打过「可交互」的日志，避免每次重绘都打。
    interactive_logged: bool,
    /// 覆盖层是否走了「蒙版先上屏」路径（不等抓帧就 set_visible）。
    /// 只有这类会话的「可交互」时间才在帧到达后单独记一笔。
    shown_early: bool,
    /// 本次会话抓到的整屏原生图（IOSurface 支撑）。底图能直接挂它上屏，
    /// 省掉整屏光栅与位图上传；窗口模式替换了局部像素、或尺寸对不上时，
    /// 退回 `scene.backdrop` 的缓冲路径。
    base_native: Option<std::sync::Arc<fraqon_capture_mac::NativeFrameImage>>,
    /// 底图被局部像素换过（窗口模式抓了干净窗口贴进来），原生图不再等于
    /// 真正要显示的底图，必须走缓冲路径。
    backdrop_patched: bool,
    /// 窗口模式并行预抓的结果（窗口号 + 干净图）。窗口独立抓图要 75 ms，
    /// 和整屏抓帧并行发起，等整屏帧回来时它通常已经就绪。
    window_clean: Option<(u32, Frame)>,
    capture_in_flight: bool,
    capture_started: Option<Instant>,
    /// 常驻抓帧后端。首次抓到帧后由后台线程交回来，之后一直复用。
    capture: Option<Arc<fraqon_capture_mac::MacCapture>>,
    /// 当前会话如果是从文档打开的，提交时写回同一份文档。
    document_path: Option<std::path::PathBuf>,
    /// 本次会话抓哪块屏（`MacCapture` 的显示器下标）。多屏时跟随光标所在屏。
    display_index: usize,
    /// 下一次检查「光标是否顶到屏幕上沿」的时间（晾衣绳的热边）。
    shelf_edge_next: Instant,
    /// 已确认的选区（逻辑点、窗口坐标）。标注坐标都相对它的左上角。
    selection_logical: Option<fraqon_core::Rect<Logical>>,
    /// 正在拖哪个控制点，以及按下时的原始选区。
    resize_handle: Option<ResizeHandle>,
    resize_from: Option<fraqon_core::Rect<Logical>>,
    /// 正在拖动整个选区框：按下点 + 按下时的原始框。选择工具点空白处开始。
    frame_move: Option<(Point<Logical>, Rect<Logical>)>,
    annotator: Annotator,
    modifiers: ModifiersState,
    /// 单独按下 Control 还没松手：松手时才切换工具栏。
    /// 中途按下任何其它键（Ctrl+C 之类）就清掉，不让组合键误触。
    control_tap_pending: bool,
    /// Control 按下的时刻：只有快速轻按才认，长按留给系统组合键。
    control_tap_at: Option<Instant>,
    /// Control 按住期间是否观察到其它物理键；系统吞键时也能发现。
    control_other_key: Arc<AtomicBool>,
    /// 探针代次：每次按下 Control 换代，松开时旧线程自然退出。
    control_probe_gen: Arc<AtomicU64>,
    /// 是否正在拖一条标注（鼠标按下且没松）。
    drawing: bool,
    /// 正在拖动工具条的位置。
    toolbar_drag: Option<ToolbarDrag>,
    /// 延迟弹出工具条的到点时间；`None` 表示没有排队的弹出。
    toolbar_show_at: Option<Instant>,
    /// 标注工具的颜色 / 粗细二级菜单是否展开。
    style_open: bool,
    /// 正在拖动的样式滑杆：0 粗细 / 字号，1 透明度。
    style_drag: Option<usize>,
    /// 系统取色器是否由样式菜单打开。
    color_picker_open: bool,
    /// 上一轮从取色器读到的 RGB，避免每帧都重设颜色。
    picker_rgb: Option<[u8; 3]>,
    /// 截图开始时最前面的那个 App，会话结束要把焦点还给它。
    return_pid: Option<i32>,
    /// 截图覆盖层存在期间全局热键被注销了，收尾时要重新挂上。
    /// OCR 结果窗不在此列：固定区域识别还要用 OCR 热键再抓一帧。
    capture_hotkeys_paused: bool,
    /// 已经钉在屏幕上的贴图窗。销毁由 `pin_event` 负责，这里只保活。
    pins: Vec<crate::pins::PinWindow>,
    /// 贴图缩放节流：最近一次真正改尺寸的时刻，以及是否已经排了一个延迟刷新。
    pin_zoom_at: Option<std::time::Instant>,
    pin_zoom_scheduled: bool,
    /// ⌥H 之后贴图是藏着的还是露着的。
    pins_hidden: bool,
    /// 当前显示器的全局原点（逻辑点），窗口吸附要把全局矩形换算回来。
    display_origin: (f64, f64),
    /// 上次枚举窗口的时间：鼠标移动是高频事件，吸附查询按 40 ms 节流。
    snap_checked: Option<Instant>,
    /// 光标下当前吸附到的窗口（窗口坐标、逻辑点）。
    snap_rect: Option<Rect<Logical>>,
    /// 用户偏好，启动时从磁盘读入，任何改动都立即落盘。
    settings: Settings,
    /// 系统当前是否深色。`ThemeMode::Auto` 用它决定实际主题。
    system_dark: bool,
    /// 偏好设置窗口。同一时刻最多一个，重复打开就提到前面。
    prefs: Option<crate::prefs::PrefsWindow>,
    /// 设置页页内提示条的出现时间；到点自动清掉。
    prefs_notice_at: Option<Instant>,
    /// 贴图库 / 文字结果窗。同一时刻最多一个。
    panel: Option<crate::panels::Panel>,
    /// 这次会话的成品要不要二次加工（壳 / OCR / 翻译）。
    post: PostProcess,
    /// 正在进行的录屏进程（`screencapture -v`）；None 表示没在录。
    recorder: Option<Recording>,
    /// 正在进行的录音进程（`fraqon-rec`）。
    audio: Option<std::process::Child>,
    /// 刚录完、等着弹右下角预览缩略图的文件。放到 `about_to_wait` 再建窗，
    /// 是为了拿到 `ActiveEventLoop`（停录的调用点没有它）。
    pending_thumb: Option<std::path::PathBuf>,
    /// 预览缩略图的自动收起时间。
    thumb_until: Option<Instant>,

    /// 剪贴板历史（文字 / 图片，内存里留一份，落盘一份）。
    history: crate::history::History,
    /// 打开剪贴板历史前的前台应用；点条目后 ⌘V 直接发给它。
    clip_paste_target: Option<i32>,
    /// 自己手写的便签（长住在绳上）。
    notes: Vec<crate::notes::Note>,
    /// OCR 全文索引（搜索窗的数据源）。
    search: Vec<crate::search::Entry>,
    /// 命令面板里的条目（打开时重建）。
    palette: Vec<PaletteEntry>,
    /// 插件清单（启动时扫一遍，打开面板时再扫）。
    plugins: Vec<crate::plugins::Plugin>,
    /// 市场索引条目（面板打开时拉一次）。
    market: Vec<crate::market::Entry>,
    /// 确认窗正在等哪个条目的「安装」。
    pending_market: Option<usize>,
    /// 确认窗正在等哪个应用版本的「安装」。
    pending_update: Option<crate::updates::Release>,
    /// 磁盘上的全部插件（含停用的），命令面板据此给开关项。
    all_plugins: Vec<crate::plugins::Plugin>,
    /// 已注册的插件命令热键：「插件 id::命令 id」，下标对应热键 id - 1000。
    plugin_hotkey_map: Vec<(String, String)>,
    /// 启动时查到的可升级插件，命令面板据此加角标文案。
    plugin_updates: Vec<PluginUpdate>,
    /// 下一次轮询剪贴板的时间。
    clip_next: Instant,
    /// 下一次自动检查更新的时间。启动 8 秒后先查一次，之后每 24 小时一次。
    update_next: Instant,
    /// 「关于」页检查更新行的界面状态，跨窗存活：关掉设置再打开还能看到进度。
    update_info: UpdateInfo,
    /// 偏好页点了「选择…」：下一轮 about_to_wait 里把排除窗建出来（那里才有 event_loop）。
    want_exclude_panel: bool,
    /// 关掉最后一个窗口后，隔一小会儿再退回 Accessory。
    /// 立刻退会和「马上要开的窗口」抢激活策略，导致首开窗口不出现。
    downgrade_at: Option<Instant>,
    /// 下一次扫截图目录的时间。
    collect_next: Instant,
    /// 已经见过的截图文件（含启动前的基线），只收之后新出现的。
    collect_seen: std::collections::HashSet<std::path::PathBuf>,
    /// 自动收录的起算时间：比它旧的截图不算“新出现”，不会一开应用就灌一屏。
    collect_since: std::time::SystemTime,
}

impl App {
    fn new(proxy: EventLoopProxy<AppEvent>) -> Self {
        Self {
            window: None,
            presenter: None,
            overlay_spare: None,
            capture_window_id: None,
            renderer: None,
            base_dirty: true,
            scrim_dirty: true,
            patch_last: None,
            snap_last: None,
            last_cursor: None,
            menu: None,
            scene: OverlayScene {
                marks: Vec::new(),
                theme: Theme::DARK,
                selection: skia_safe::Rect::from_wh(0.0, 0.0),
                cursor: (0.0, 0.0),
                cursor_kind: CursorKind::Arrow,
                show_toolbar: false,
                backdrop: None,
                annotate: None,
                hover: None,
                scale: 1.0,
                snap: None,
                magnifier: None,
                crosshair: true,
                recording: false,
                aspect_label: None,
                long_capture: false,
                long_height: 0,
                long_hover: None,
                annotate_no_scrim_below_toolbar: false,
                toolbar_offset: (0.0, 0.0),
            },
            selection: SelectionMachine::new(),
            size: PhysicalSize::new(1, 1),
            scale: 1.0,
            frame: None,
            pending_cursor: None,
            ocr_session: None,
            ocr_queue: VecDeque::new(),
            ocr_busy: false,
            ocr_cancel: Arc::new(AtomicBool::new(false)),
            reuse_ocr_rect: None,
            text_open: false,
            text_generation: 0,
            proxy,
            tray: None,
            tray_rect: None,
            multi: Vec::new(),
            trigger_at: None,
            pending: None,
            mode: CaptureMode::Area,
            long: None,
            long_due: None,
            long_hit_testing: false,
            long_wheel_frac: 0.0,
            long_busy: false,
            long_last_draw: None,
            long_last_scroll: None,
            long_mouse_was_down: false,
            long_monitor: None,
            long_click_window: None,
            long_passthrough_until: None,
            long_wheel_accum: 0.0,
            long_synth_until: None,
            interactive_logged: false,
            shown_early: false,
            base_native: None,
            backdrop_patched: false,
            window_clean: None,
            capture_in_flight: false,
            capture_started: None,
            capture: None,
            document_path: None,
            display_index: 0,
            selection_logical: None,
            resize_handle: None,
            resize_from: None,
            frame_move: None,
            annotator: Annotator::new(),
            modifiers: ModifiersState::empty(),
            control_tap_pending: false,
            control_tap_at: None,
            control_other_key: Arc::new(AtomicBool::new(false)),
            control_probe_gen: Arc::new(AtomicU64::new(0)),
            drawing: false,
            style_open: false,
            style_drag: None,
            return_pid: None,
            capture_hotkeys_paused: false,
            color_picker_open: false,
            picker_rgb: None,
            toolbar_drag: None,
            toolbar_show_at: None,
            pins: Vec::new(),
            pin_zoom_at: None,
            pin_zoom_scheduled: false,
            pins_hidden: false,
            display_origin: (0.0, 0.0),
            snap_checked: None,
            snap_rect: None,
            settings: Settings::default(),
            system_dark: false,
            prefs: None,
            prefs_notice_at: None,
            panel: None,
            post: PostProcess::None,
            recorder: None,
            audio: None,
            pending_thumb: None,
            thumb_until: None,
            history: crate::history::History::load(),
            clip_paste_target: None,
            notes: crate::notes::load(),
            search: crate::search::load(),
            palette: Vec::new(),
            plugins: Vec::new(),
            market: Vec::new(),
            pending_market: None,
            pending_update: None,
            all_plugins: Vec::new(),
            plugin_hotkey_map: Vec::new(),
            plugin_updates: Vec::new(),
            clip_next: Instant::now(),
            update_next: Instant::now() + std::time::Duration::from_secs(8),
            update_info: UpdateInfo::default(),
            shelf_edge_next: Instant::now(),
            want_exclude_panel: false,
            downgrade_at: None,
            collect_next: Instant::now(),
            collect_seen: std::collections::HashSet::new(),
            collect_since: std::time::SystemTime::now(),
        }
    }

    /// 常驻初始化：托盘、热键、权限。只在第一个 `resumed` 里跑一次。
    fn setup(&mut self) {
        // 0. 偏好：先读盘，热键与主题都按它来。
        self.settings = fraqon_config::load().sanitized();
        self.scene.toolbar_offset = (
            f32::from(self.settings.toolbar_offset[0]),
            f32::from(self.settings.toolbar_offset[1]),
        );
        self.history.prune(self.settings.clip_keep_hours);
        fraqon_i18n::set_lang(self.settings.lang);
        self.system_dark = system_is_dark();
        tracing::info!(
            "偏好已加载：主题={:?} 热键={} 吸附={} 放大镜={} 复制={} 自动保存={} 格式={}",
            self.settings.theme,
            self.settings.hotkeys.area.label(),
            self.settings.snap_windows,
            self.settings.magnifier,
            self.settings.copy_after_capture,
            self.settings.auto_save,
            self.settings.format.label(),
        );

        self.sync_collector();

        // 1. 权限。没授权就直接弹系统对话框——比等抓帧失败再报错体验好。
        let permission = MacSystem::new();
        let state = permission.permission_state(Permission::ScreenRecording);
        if state != PermissionState::Granted {
            tracing::warn!("屏幕录制权限未授予，向系统发起请求");
            let after = permission.request_permission(Permission::ScreenRecording);
            if after != PermissionState::Granted {
                tracing::error!(
                    "仍然没有屏幕录制权限：系统设置 → 隐私与安全性 → 屏幕与系统音频录制 → Fraqon"
                );
                if !self.settings.perm_hint_shown {
                    self.settings.perm_hint_shown = true;
                    self.persist();
                    let proxy = self.proxy.clone();
                    std::thread::spawn(move || {
                        std::thread::sleep(std::time::Duration::from_millis(900));
                        let _ = proxy.send_event(AppEvent::Guide);
                    });
                }
            }
        }

        // 2. 热键。回调里只做投递，热键派发发生在事件循环内部。
        let system = MacSystem::new();
        system.set_hotkey_handler({
            let proxy = self.proxy.clone();
            move |id| {
                let event = match id {
                    2 => AppEvent::HotkeyMode(CaptureMode::WindowUnderCursor),
                    3 => AppEvent::HotkeyMode(CaptureMode::Preset),
                    4 => AppEvent::HotkeyMode(CaptureMode::LastRegion),
                    5 => AppEvent::HotkeyMode(CaptureMode::Long),
                    6 => AppEvent::HotkeyMode(CaptureMode::Multi),
                    7 => AppEvent::Menu(MenuAction::PinClipboard),
                    8 => AppEvent::TogglePins,
                    9 => AppEvent::Menu(MenuAction::DelayFull),
                    10 => AppEvent::Menu(MenuAction::Frame),
                    11 => AppEvent::Menu(MenuAction::Ocr),
                    12 => AppEvent::Menu(MenuAction::Translate),
                    13 => AppEvent::Menu(MenuAction::Record),
                    14 => AppEvent::Menu(MenuAction::RecordArea),
                    15 => AppEvent::Menu(MenuAction::Audio),
                    16 => AppEvent::Menu(MenuAction::PinLib),
                    17 => AppEvent::Menu(MenuAction::Clipboard),
                    18 => AppEvent::Menu(MenuAction::Shelf),
                    19 => AppEvent::NewNote,
                    20 => AppEvent::Search,
                    21 => AppEvent::Palette,
                    22 => AppEvent::Menu(MenuAction::RecordPause),
                    id if id >= 1000 => AppEvent::PluginHotkey(id),
                    _ => AppEvent::Hotkey,
                };
                let _ = proxy.send_event(event);
            }
        });
        let _ = register_all_hotkeys(&system, &self.settings.hotkeys);
        self.rescan_plugins();
        self.plugin_hotkey_map = register_plugin_hotkeys(&system, &self.settings.plugin_hotkeys);

        // 3. 预热抓帧后端：枚举显示器 + 建一次 filter/config 是 100 ms 级的固定成本，
        //    放在启动时摊掉，别让第一次按 F1 的人等它。
        {
            let proxy = self.proxy.clone();
            std::thread::spawn(move || {
                use fraqon_capture::ScreenCapture;
                let Ok(capture) = fraqon_capture_mac::MacCapture::new() else {
                    // 没权限就等真正的截图时报错，这里不占用日志噪音。
                    return;
                };
                let _ = capture.grab_display(0);
                let _ = proxy.send_event(AppEvent::Warm(Arc::new(capture)));
            });
        }

        // 4. 自动化钩子：`FRAQON_AUTOCAPTURE=<毫秒>` 启动后自动触发一次抓帧。
        //    合成键盘事件在部分机器上投不进 Carbon 热键，留个不依赖输入的入口给脚本用。
        if let Some(ms) = std::env::var("FRAQON_AUTOCAPTURE")
            .ok()
            .and_then(|v| v.parse::<u64>().ok())
        {
            let proxy = self.proxy.clone();
            std::thread::spawn(move || {
                std::thread::sleep(std::time::Duration::from_millis(ms));
                let _ = proxy.send_event(AppEvent::Hotkey);
            });
            tracing::info!("自动化钩子已装：{ms} ms 后自动抓帧");
        }

        // 4.1 自动化钩子：`FRAQON_AUTOPREFS=1` 启动后直接打开设置窗。
        //     托盘菜单点不到时，用它给脚本和截图留一条入口。
        if let Ok(code) = std::env::var("FRAQON_AUTOPREFS") {
            let tab = code
                .parse::<usize>()
                .ok()
                .and_then(|index| PrefsTab::ALL.get(index).copied())
                .unwrap_or(PrefsTab::General);
            let proxy = self.proxy.clone();
            std::thread::spawn(move || {
                std::thread::sleep(std::time::Duration::from_millis(600));
                let _ = proxy.send_event(AppEvent::OpenPrefs(tab));
            });
        }

        // 5. 托盘。
        if std::env::var_os("FRAQON_TRAYPOS").is_some() {
            let proxy = self.proxy.clone();
            std::thread::spawn(move || {
                std::thread::sleep(std::time::Duration::from_millis(1200));
                let _ = proxy.send_event(AppEvent::ProbeTray);
            });
        }

        // 自动化钩子：`FRAQON_AUTOSEARCH=<毫秒>` 直接开全局搜索（截图 / 联调用）。
        if let Some(ms) = std::env::var("FRAQON_AUTOSEARCH")
            .ok()
            .and_then(|v| v.parse::<u64>().ok())
        {
            let proxy = self.proxy.clone();
            std::thread::spawn(move || {
                std::thread::sleep(std::time::Duration::from_millis(ms));
                let _ = proxy.send_event(AppEvent::Search);
            });
        }

        // 自动化钩子：`FRAQON_AUTOGUIDE=<毫秒>` 直接开权限引导窗（截图用）。
        if let Some(ms) = std::env::var("FRAQON_AUTOGUIDE")
            .ok()
            .and_then(|v| v.parse::<u64>().ok())
        {
            let proxy = self.proxy.clone();
            std::thread::spawn(move || {
                std::thread::sleep(std::time::Duration::from_millis(ms));
                let _ = proxy.send_event(AppEvent::Guide);
            });
        }

        // 插件更新后台检查：默认启动 5 秒后查一次索引；`FRAQON_PLUGINCHECK=<毫秒>` 可提前（联调用）。
        {
            let delay = std::env::var("FRAQON_PLUGINCHECK")
                .ok()
                .and_then(|v| v.parse::<u64>().ok())
                .unwrap_or(5000);
            let proxy = self.proxy.clone();
            std::thread::spawn(move || {
                std::thread::sleep(std::time::Duration::from_millis(delay));
                let _ = proxy.send_event(AppEvent::CheckPluginUpdates);
            });
        }

        // 自动化钩子：`FRAQON_AUTOUPDATE=<毫秒>` 直接跑一次检查更新（联调 / 截图用）。
        if let Some(ms) = std::env::var("FRAQON_AUTOUPDATE")
            .ok()
            .and_then(|v| v.parse::<u64>().ok())
        {
            let proxy = self.proxy.clone();
            std::thread::spawn(move || {
                std::thread::sleep(std::time::Duration::from_millis(ms));
                let _ = proxy.send_event(AppEvent::CheckUpdate);
            });
        }

        // 自动化钩子：`FRAQON_AUTOMARKET=<毫秒>` 直接开插件市场（联调 / 截图用）。
        if let Some(ms) = std::env::var("FRAQON_AUTOMARKET")
            .ok()
            .and_then(|v| v.parse::<u64>().ok())
        {
            let proxy = self.proxy.clone();
            std::thread::spawn(move || {
                std::thread::sleep(std::time::Duration::from_millis(ms));
                let _ = proxy.send_event(AppEvent::OpenMarket);
            });
        }

        // 自动化钩子：`FRAQON_AUTOTOGGLE=<插件 id>` 启动时翻一次插件开关（自检用）。
        if let Ok(id) = std::env::var("FRAQON_AUTOTOGGLE") {
            self.toggle_plugin(&id);
        }

        // 自动化钩子：`FRAQON_AUTOPALETTE=<毫秒>` 直接开命令面板（截图 / 联调用）。
        if let Some(ms) = std::env::var("FRAQON_AUTOPALETTE")
            .ok()
            .and_then(|text| text.parse::<u64>().ok())
        {
            let proxy = self.proxy.clone();
            std::thread::spawn(move || {
                std::thread::sleep(std::time::Duration::from_millis(ms));
                let _ = proxy.send_event(AppEvent::Palette);
            });
        }

        // 自动化钩子：`FRAQON_AUTONOTE=<毫秒>` 直接开一次便签编辑窗（写便签链路自检用）。
        if let Some(ms) = std::env::var("FRAQON_AUTONOTE")
            .ok()
            .and_then(|v| v.parse::<u64>().ok())
        {
            let proxy = self.proxy.clone();
            std::thread::spawn(move || {
                std::thread::sleep(std::time::Duration::from_millis(ms));
                let _ = proxy.send_event(AppEvent::NewNote);
            });
        }

        // 自动化钩子：`FRAQON_AUTOMENU=<毫秒>` 直接弹一次下拉面板（托盘点不到时用）。
        if let Some(ms) = std::env::var("FRAQON_AUTOMENU")
            .ok()
            .and_then(|v| v.parse::<u64>().ok())
        {
            let proxy = self.proxy.clone();
            std::thread::spawn(move || {
                std::thread::sleep(std::time::Duration::from_millis(ms));
                let _ = proxy.send_event(AppEvent::TrayClick(tray_icon::Rect {
                    position: winit::dpi::PhysicalPosition::new(2960.0, 0.0),
                    size: winit::dpi::PhysicalSize::new(40, 24),
                }));
            });
        }

        // 自动化钩子：`FRAQON_AUTOSHELF=<毫秒>` 直接开一次晾衣绳（截图 / 联调用）。
        if let Some(ms) = std::env::var("FRAQON_AUTOSHELF")
            .ok()
            .and_then(|v| v.parse::<u64>().ok())
        {
            let proxy = self.proxy.clone();
            std::thread::spawn(move || {
                std::thread::sleep(std::time::Duration::from_millis(ms));
                let _ = proxy.send_event(AppEvent::Menu(MenuAction::Shelf));
            });
        }

        let area_hotkey = self.settings.hotkeys.area.label();
        match crate::tray::build(self.proxy.clone(), &area_hotkey) {
            Ok(tray) => {
                self.tray = Some(tray);
                tracing::info!("托盘就绪");
                if let Some(r) = self.tray.as_ref().and_then(|t| t.rect()) {
                    tracing::info!("托盘矩形：物理 {:?}", r);
                }
            }
            Err(err) => tracing::error!("托盘创建失败：{err}"),
        }
    }

    /// 开一次截图会话：建隐藏覆盖层 → 先画蒙版（可交互）→ 子线程抓帧。
    /// 按偏好决定是立刻开工还是等几秒。
    ///
    /// 延时期间不建窗口、不抓帧：用户可能正要去点菜单，提前把全屏覆盖层
    /// 铺上去等于把他的操作打断。
    fn schedule_capture(&mut self, event_loop: &ActiveEventLoop, mode: CaptureMode) {
        let delay = self.settings.capture_delay;
        self.schedule_capture_after(event_loop, mode, delay);
    }

    /// 指定延时秒数开工。`⌥D` 用它固定等 3 秒，不跟着「截图延时」偏好走。
    fn schedule_capture_after(
        &mut self,
        event_loop: &ActiveEventLoop,
        mode: CaptureMode,
        delay: u8,
    ) {
        if self.capture_busy() {
            tracing::debug!("已有会话在跑，忽略这次的截图调度");
            return;
        }
        if delay == 0 {
            self.trigger_at = Some(Instant::now());
            self.begin_capture(event_loop, mode);
            return;
        }
        let due = Instant::now() + std::time::Duration::from_secs(u64::from(delay));
        self.pending = Some((due, mode));
        tracing::info!("延时截图：{delay} 秒后开工");
    }

    /// 当前有正在跑的覆盖层或延时任务；这期间不该再接受新的截图入口。
    fn capture_busy(&self) -> bool {
        self.window.is_some() || self.pending.is_some()
    }

    /// 走「先加工再交出去」的会话：壳 / OCR / 翻译。
    fn begin_post(&mut self, event_loop: &ActiveEventLoop, mode: CaptureMode, post: PostProcess) {
        // 先判忙再改 post / reuse_ocr_rect：托盘和命令面板能在覆盖层开着时
        // 再触发一次，若先写状态再被 begin_capture 拒绝，就会把当前会话的
        // 提交方式（比如正在标注的图）污染成 OCR / 翻译。
        if self.capture_busy() {
            tracing::debug!("已有会话在跑，忽略这次的后处理触发");
            return;
        }
        self.post = post;
        self.reuse_ocr_rect = if post == PostProcess::Ocr && self.text_open {
            self.ocr_session
                .filter(|session| session.fixed)
                .map(|session| session.rect)
        } else {
            None
        };
        self.schedule_capture(event_loop, mode);
    }

    fn begin_capture(&mut self, event_loop: &ActiveEventLoop, mode: CaptureMode) {
        // 所有会话状态都必须在确认空闲后写；否则托盘/命令面板在标注态
        // 再点一次截图，会把 mode / recording 改掉，影响当前这次提交。
        if self.capture_busy() {
            tracing::debug!("已有会话在跑，忽略这次的触发");
            return;
        }
        self.mode = mode;
        self.scene.recording = mode == CaptureMode::RecordArea;
        self.document_path = None;
        // 唤起截图靠的是 ⌥+字母这类系统热键，键被系统吃掉后覆盖层收不到 ⌥ 松开，
        // 修饰键状态会一直停在「⌥ 按住」，于是标注态里所有数字键都被当成
        // ⌥+数字 去改比例，工具条快捷键整批失效。会话开始时把状态清干净。
        self.modifiers = ModifiersState::empty();
        self.control_tap_pending = false;
        self.control_tap_at = None;
        // 先拍一份兜底：抓帧可能失败，失败时覆盖层仍会上屏；
        // 正常抓帧到达后会再重拍一次，跟随最后时刻的形状与位置。
        self.pending_cursor = if self.settings.capture_cursor && mode != CaptureMode::Full {
            snapshot_cursor()
        } else {
            None
        };
        let cursor = global_cursor_points();
        let monitors = event_loop.available_monitors().collect::<Vec<_>>();
        let monitor = pick_monitor(&monitors, cursor)
            .or_else(|| event_loop.primary_monitor())
            .or_else(|| event_loop.available_monitors().next())
            .expect("no monitor available");
        let size = monitor.size();
        self.size = size;
        self.scale = monitor.scale_factor();
        // 把 winit 的显示器（物理像素、主屏左上为原点）换算成点，去和 SCK 的显示器对齐。
        let scale = monitor.scale_factor();
        let pos = monitor.position();
        let origin = (pos.x as f64 / scale, pos.y as f64 / scale);
        self.display_origin = origin;
        self.snap_rect = None;
        self.snap_checked = None;
        self.scene.crosshair = self.settings.crosshair;
        self.display_index = self
            .capture
            .as_ref()
            .map(|capture| match_display(capture, origin, size, scale))
            .unwrap_or(0);
        tracing::debug!(
            "会话落在显示器 {}（原点 {origin:?}，{scale}x）",
            self.display_index
        );

        // 上一张截图留下的覆盖层，尺寸与缩放对得上就直接复用（见 `SpareOverlay`）。
        let spare = self.overlay_spare.take().filter(|spare| {
            spare.size == size && (spare.scale - self.scale).abs() < f64::EPSILON
        });
        let (window, presenter) = match spare {
            Some(spare) => {
                tracing::debug!("复用上次的覆盖层窗口");
                (spare.window, Some(spare.presenter))
            }
            None => {
                let window = Arc::new(
                    event_loop
                        .create_window(
                            Window::default_attributes()
                                .with_title("Fraqon")
                                .with_inner_size(size)
                                .with_decorations(false)
                                .with_resizable(false)
                                .with_window_level(WindowLevel::AlwaysOnTop)
                                // 长截图时选区要变成真正的透明洞，露出下面滚动的页面；
                                // 不透明窗口会把洞填成黑色。
                                .with_transparent(true)
                                .with_visible(false),
                        )
                        .expect("create overlay window"),
                );
                let presenter = Presenter::new(&window, size.width, size.height, self.scale);
                (window, presenter)
            }
        };
        // 系统光标在整段截图会话里保持隐藏，只由画布绘制当前状态的光标。
        // 光标只由系统绘制；这里不要再画布自绘，否则会看到两个鼠标。
        // 系统光标，和画布光标叠成两个——这里以及后续交互都不要再调用它。
        cover_screen(&window, size, scale, origin);
        // 记下此刻的前台 App：覆盖层会暂时借用前台，收尾时把焦点还回去。
        self.return_pid = Self::frontmost_app_pid().filter(|pid| *pid != std::process::id() as i32);

        if presenter.is_none() {
            tracing::error!("取窗口图层失败，覆盖层可能无法上屏");
        }
        self.renderer = Some(OverlayRenderer::new(size.width, size.height));
        self.presenter = presenter;
        self.scrim_dirty = true;
        self.patch_last = None;
        self.snap_last = None;
        self.selection.cancel();
        self.annotator.clear();
        self.selection_logical = None;
        self.remove_long_global_monitor();
        self.long_click_window = None;
        self.long = None;
        self.long_due = None;
        self.long_wheel_accum = 0.0;
        self.long_hit_testing = false;
        self.long_busy = false;
        self.long_last_scroll = None;
        self.scene.long_capture = false;
        self.scene.long_height = 0;
        self.resize_handle = None;
        self.resize_from = None;
        self.frame_move = None;
        self.drawing = false;
        self.scene.cursor = global_cursor_points()
            .map(|(cx, cy)| {
                (
                    ((cx - origin.0) * scale) as f32,
                    ((cy - origin.1) * scale) as f32,
                )
            })
            .unwrap_or((0.0, 0.0));
        self.scene.cursor_kind = CursorKind::Crosshair;
        self.scene.selection = skia_safe::Rect::from_wh(0.0, 0.0);
        self.scene.backdrop = None;
        self.scene.annotate = None;
        self.scene.scale = self.scale as f32;
        self.scene.theme = self.theme();
        self.interactive_logged = false;
        self.shown_early = false;
        self.base_native = None;
        self.backdrop_patched = false;
        self.window_clean = None;
        // 让覆盖层对截屏 API 彻底隐身：`NSWindowSharingNone` 之后
        // `CGWindowListCreateImage` / `SCShareableContent` 都不再看到它。
        // 这样抓帧端理论上可以不再枚举本进程窗口（省 30+ ms），
        // 只用 `exclude_window` 兜底。
        // 排查 / 出图开关：`FRAQON_SHOW_OVERLAY=1` 时不隐身，系统截图能拍到覆盖层
        // 本身（做官网配图用）。正常运行一律隐身。
        if std::env::var_os("FRAQON_SHOW_OVERLAY").is_none() {
            hide_window_from_capture(&window);
        }
        self.capture_window_id = Some(window.id());
        self.window = Some(window);
        // 覆盖层在的时候，全局热键先摘掉：否则 ⌥1–4 会在改比例的同时又触发
        // 「预设区域 / 重复上次 / 长截图 / 多窗口」，热键分发被抢一次。
        self.pause_capture_hotkeys();

        // 先画进图层，然后**立刻上屏**——不再等抓帧。
        //
        // 抓帧要 100–250 ms。以前这段空窗期窗口一直藏着，用户按完快捷键要
        // 盯着旧桌面干等两百毫秒，体感就是「没响应」。现在建窗、画好暗蒙、
        // 底图层留空（`draw_backdrop` 没有帧时什么都不画），马上 `set_visible`，
        // 用户立刻看到整屏变暗，抓帧回来只把冻结画面补进底层。
        //
        // 两件事必须继续守住：
        // 1. **不提前 activate**：前台 App 收到 resign active 时，弹出菜单 /
        //    气泡会先消失，冻结帧里就拍不到它们。激活仍放在帧回来之后。
        // 2. **抓帧不能拍到自己**：`request_capture` 已经把这个窗口号显式交给
        //    抓帧端排除（`set_exclude_window`），不依赖 SCK 的窗口枚举时序。
        //
        // 唯一例外是前台正挂着浮动窗口（弹出菜单、popover）：这时提前上屏的
        // 一次点击就会把焦点抢走、让菜单消失，退回「等帧再上屏」的旧路径。
        // 抓帧与「画蒙版 / 上屏」并行：抓帧要 50–80 ms 纯 SCK 合成时间，
        // 这段时间里主线程正好在画暗蒙和提交图层，两边不抢同一条链路。
        // 抓帧此刻发起时覆盖层还没显示，SCK 本来就不会拍到它；再加上
        // `hide_window_from_capture` 的隐身，先后顺序不再影响正确性。
        if let Some(capture) = self.capture.as_ref() {
            capture.invalidate_window_cache();
        }
        self.request_capture();
        if self.mode != CaptureMode::Full {
            self.paint();
            if let Some(window) = self.window.as_ref() {
                let front =
                    Self::frontmost_app_pid().filter(|pid| *pid != std::process::id() as i32);
                if front.is_some_and(|pid| crate::snap::floating_popup_present(&[pid])) {
                    tracing::info!("前台有浮动窗口，退回等帧上屏");
                } else {
                    window.set_visible(true);
                    self.shown_early = true;
                    if let Some(started) = self.trigger_at {
                        tracing::info!("蒙版先上屏（触发 → {:?}）", started.elapsed());
                    }
                }
            }
        }
    }

    /// 光标正压着的那块窗口（窗口坐标、逻辑点）。
    ///
    /// 用的是吸附同一份枚举（`CGWindowListCopyWindowInfo`），只读几何、不采内容。
    /// 列表是前到后的顺序，所以取第一个包含光标的就够了——层叠窗口里最上面那块。
    fn window_under_cursor(&self) -> Option<Rect<Logical>> {
        self.window_hit_under_cursor().map(|hit| hit.rect)
    }

    /// 把屏幕底图里的窗口矩形换成该窗口自己的干净内容。
    ///
    /// 为什么不能直接裁屏幕：窗口被别的窗口压住时，裁剪结果会把遮挡物带进成品。
    /// `/usr/sbin/screencapture -l <窗口号>` 按窗口取内容，和窗口在屏幕上的
    /// 前后层级无关；拿到的 PNG 再按同一坐标贴回底图，后续标注坐标完全不变。
    /// 任何一步失败都静默退回屏幕裁剪，不能让窗口截图整体失效。
    fn replace_window_backdrop(&mut self, id: u32, rect: Rect<Logical>) {
        // 先看并行预抓的结果：`request_capture` 那一趟和整屏抓帧同时发出的，
        // 通常整屏帧回来时它已经在手里，省掉 75 ms 的串行等待。
        if let Some((clean_id, clean)) = self.window_clean.take() {
            if clean_id == id {
                tracing::debug!("用并行预抓的窗口图");
                self.apply_window_backdrop(clean, rect);
                return;
            }
            tracing::debug!("预抓窗口号 {clean_id} 与命中窗口 {id} 不一致，重新抓");
        }
        let expected_w = (rect.size.width * self.scale).round() as usize;
        let expected_h = (rect.size.height * self.scale).round() as usize;
        if id == 0 || expected_w == 0 || expected_h == 0 {
            return;
        }
        let t_grab = Instant::now();
        let clean = match fraqon_capture_mac::grab_window(
            id,
            fraqon_core::Size::new(expected_w as f64, expected_h as f64),
            self.scale,
        ) {
            Ok(frame) => frame,
            Err(err) => {
                tracing::warn!("窗口独立抓图失败（ScreenCaptureKit）：{err}，退回屏幕裁剪");
                return;
            }
        };
        tracing::debug!("窗口独立抓图 {} µs", t_grab.elapsed().as_micros());
        self.apply_window_backdrop(clean, rect);
    }

    /// 把已经拿到的干净窗口图按 `rect` 贴回屏幕底图。
    fn apply_window_backdrop(&mut self, clean: Frame, rect: Rect<Logical>) {
        let expected_w = (rect.size.width * self.scale).round() as usize;
        let expected_h = (rect.size.height * self.scale).round() as usize;
        let (cw, ch) = (clean.size.width as usize, clean.size.height as usize);
        if cw.abs_diff(expected_w) > 2 || ch.abs_diff(expected_h) > 2 {
            tracing::warn!(
                "窗口抓图尺寸不符（{cw}×{ch}，期望 {expected_w}×{expected_h}），退回屏幕裁剪"
            );
            return;
        }
        let Some(base) = self.frame.take() else {
            return;
        };
        let bw = base.size.width as usize;
        let bh = base.size.height as usize;
        let dx = (rect.origin.x * self.scale).round() as usize;
        let dy = (rect.origin.y * self.scale).round() as usize;
        if dx + cw > bw || dy + ch > bh {
            tracing::warn!("窗口抓图超出屏幕范围，退回屏幕裁剪");
            self.frame = Some(base);
            return;
        }
        // 窗口图绝大多数像素是不透明的（只有圆角那几个像素带 alpha），
        // 所以先按行判断：整行都不透明就用一次 memcpy 铺过去，别逐像素走
        // 分支——2560×1704 下逐像素判断要二十多毫秒，整行拷贝不到 1 ms。
        let mut rgba = base.rgba.to_vec();
        // 窗口圆角处是透明像素：保留原屏幕像素，避免出现黑角。
        for y in 0..ch {
            let src_row = y * cw * 4;
            let dst_row = ((dy + y) * bw + dx) * 4;
            let row_opaque = clean.rgba[src_row..src_row + cw * 4]
                .chunks_exact(4)
                .all(|px| px[3] == 255);
            if row_opaque {
                rgba[dst_row..dst_row + cw * 4]
                    .copy_from_slice(&clean.rgba[src_row..src_row + cw * 4]);
                continue;
            }
            for x in 0..cw {
                let s = src_row + x * 4;
                let a = u32::from(clean.rgba[s + 3]);
                let d = dst_row + x * 4;
                if a == 0 {
                    continue;
                }
                if a == 255 {
                    rgba[d..d + 4].copy_from_slice(&clean.rgba[s..s + 4]);
                } else {
                    let inv = 255 - a;
                    for c in 0..3 {
                        rgba[d + c] = ((u32::from(clean.rgba[s + c]) * a
                            + u32::from(rgba[d + c]) * inv)
                            / 255) as u8;
                    }
                }
            }
        }
        let frame = Frame {
            size: base.size,
            scale: base.scale,
            rgba: rgba.into(),
        };
        self.scene.backdrop = Some(Backdrop {
            width: frame.size.width as u32,
            height: frame.size.height as u32,
            rgba: frame.rgba.clone(),
        });
        self.frame = Some(frame);
        if let Some(renderer) = self.renderer.as_mut() {
            renderer.set_backdrop(self.scene.backdrop.as_ref());
        }
        // 底图像素已被替换成「干净窗口」，原生整屏图不再等于要显示的内容。
        self.backdrop_patched = true;
        self.base_dirty = true;
        tracing::info!("窗口底图净化：{}×{} px", cw, ch);
    }

    /// 光标下窗口的完整命中信息：窗口坐标、窗口号、所属进程。
    fn window_hit_under_cursor(&self) -> Option<WindowHit> {
        let (cx, cy) = global_cursor_points()?;
        let at = Point::<Logical>::new(cx, cy);
        // 不再排除本进程：设置窗也要能被「截取光标下的窗口」命中。
        // 覆盖层是 always-on-top，早被 window_rects 的 layer 过滤挡掉了。
        let hits = crate::snap::window_hits(0);
        let target = hits.iter().find(|hit| hit.rect.contains(at)).copied()?;

        let vw = f64::from(self.size.width) / self.scale;
        let vh = f64::from(self.size.height) / self.scale;
        let x = (target.rect.origin.x - self.display_origin.0).clamp(0.0, vw);
        let y = (target.rect.origin.y - self.display_origin.1).clamp(0.0, vh);
        let w = target.rect.size.width.min(vw - x);
        let h = target.rect.size.height.min(vh - y);
        // 太薄的窗口（标题栏、分隔条）不值得进标注态，当没命中。
        if w < 8.0 || h < 8.0 {
            return None;
        }
        Some(WindowHit {
            rect: Rect::new(x, y, w, h),
            id: target.id,
            pid: target.pid,
        })
    }

    /// 命中窗口有没有被别的窗口压住。
    ///
    /// 窗口模式要单独抓一份「干净窗口内容」，是因为屏幕底图里可能压着别的
    /// 窗口——直接裁会把遮挡物带进成品。但绝大多数时候用户选的就是屏幕上
    /// 完整可见的那块窗口，这一趟 145 ms 的独立抓图纯属白等。
    ///
    /// `window_hits` 是前到后顺序：排在这个窗口前面的，就是压在它上面的。
    /// 只要它们与窗口矩形没有真实重叠，屏幕裁剪本身就是干净的。
    fn window_hit_is_occluded(&self, target: &WindowHit) -> bool {
        // 排查开关：强制按「被遮挡」处理，用来核对独立抓图那条路没坏。
        if std::env::var_os("FRAQON_FORCE_OCCLUDED").is_some() {
            return true;
        }
        let hits = crate::snap::window_hits(0);
        let Some(index) = hits.iter().position(|hit| hit.id == target.id) else {
            // 列表里找不到（窗口刚关掉、或枚举时机不同）：保守按被遮挡处理。
            return true;
        };
        hits[..index].iter().any(|hit| {
            hit.rect
                .intersection(&target.rect)
                .is_some_and(|overlap| !overlap.is_empty())
        })
    }

    /// 上次确认的选区换算到当前屏的窗口坐标。
    ///
    /// 存的是全局坐标，换屏之后要平移；和当前屏没交集就返回 `None`，
    /// 调用方按手动框选处理，免得在另一块屏上凭空选出一块。
    fn last_region_rect(&self) -> Option<Rect<Logical>> {
        let [x, y, w, h] = self.settings.last_region?;
        let global = Rect::<Logical>::new(f64::from(x), f64::from(y), f64::from(w), f64::from(h));
        let vw = f64::from(self.size.width) / self.scale;
        let vh = f64::from(self.size.height) / self.scale;
        let viewport = Rect::<Logical>::new(0.0, 0.0, vw, vh);
        global
            .translate(-self.display_origin.0, -self.display_origin.1)
            .intersection(&viewport)
            .filter(|rect| !rect.is_empty())
    }

    /// 以光标为中心、夹在屏内的 400 × 300 预设块（窗口坐标、逻辑点）。
    fn preset_rect(&self) -> Rect<Logical> {
        let vw = f64::from(self.size.width) / self.scale;
        let vh = f64::from(self.size.height) / self.scale;
        let bounds = Rect::new(0.0, 0.0, vw, vh);
        let at = match global_cursor_points() {
            Some((cx, cy)) => Point::new(cx - self.display_origin.0, cy - self.display_origin.1),
            None => Point::new(vw / 2.0, vh / 2.0),
        };
        let (w, h) = fraqon_config::preset_dims(self.settings.preset_size);
        Rect::centered_at(at, w, h, bounds)
    }

    /// 挂掉窗口，回到待机。
    fn end_capture(&mut self) {
        self.last_cursor = None;
        // 覆盖层退出时别让 Control 探针线程继续轮询。
        self.control_tap_pending = false;
        self.control_tap_at = None;
        self.stop_control_probe();
        if let Some(window) = self.window.as_ref() {
            window.set_visible(false);
        }
        if let Some(presenter) = self.presenter.as_ref() {
            presenter.clear();
        }
        // 覆盖层留在手边给下一次复用：同尺寸同缩放时省掉建窗与取图层
        // （`create_window` 冷启 300 ms 级、热态 10 ms 级，全压在「按下快捷键
        // → 看到蒙版」上）。只认截图那张窗口，标注文档窗不参与。
        let is_capture_window = self
            .window
            .as_ref()
            .is_some_and(|window| Some(window.id()) == self.capture_window_id);
        let kept = match (self.window.take(), self.presenter.take()) {
            (Some(window), Some(presenter)) if is_capture_window => Some(SpareOverlay {
                window,
                presenter,
                size: self.size,
                scale: self.scale,
            }),
            (window, presenter) => {
                // 拿不全（或不是截图窗口）就不留：下次重建比留着残缺状态省事。
                self.window = window;
                self.presenter = presenter;
                None
            }
        };
        self.overlay_spare = kept;
        self.presenter = None;
        self.window = None;
        self.capture_window_id = None;
        self.renderer = None;
        // 会话结束，把前台交还给按快捷键时正在用的那个 App，别让它丢掉焦点。
        if let Some(pid) = self.return_pid.take() {
            Self::reactivate_app(pid);
        }
        self.frame = None;
        self.pending_cursor = None;
        self.scene.backdrop = None;
        self.selection.cancel();
        self.annotator.clear();
        self.selection_logical = None;
        self.resize_handle = None;
        self.resize_from = None;
        self.drawing = false;
        self.scene.annotate = None;
        self.scene.hover = None;
        self.scene.snap = None;
        self.scene.marks.clear();
        self.multi.clear();
        self.scene.magnifier = None;
        self.scene.aspect_label = None;
        self.snap_rect = None;
        self.snap_checked = None;
        self.scene.selection = skia_safe::Rect::from_wh(0.0, 0.0);
        if let Some(window) = self.window.as_ref() {
            window.set_ime_allowed(false);
        }
        self.capture_in_flight = false;
        self.trigger_at = None;
        self.pending = None;
        self.mode = CaptureMode::Area;
        self.document_path = None;
        self.resume_capture_hotkeys();
        // Skia 的全局资源缓存会留着刚用过的位图/图像；整屏 3024×1964 一张就
        // 23.7 MB，不主动排空的话每次会话 phys_footprint 都涨一张整屏。
        skia_safe::graphics::purge_all_caches();
        release_free_memory();
    }

    /// 抓一帧。
    ///
    /// 抓帧放到子线程、结果用 `EventLoopProxy` 回投，主线程保持空闲
    /// （`ControlFlow::Wait`）。两个坑都实测过：
    /// 1. 主线程同步调用会死锁——SCK 的完成回调要走主队列，而主线程正被自己的
    ///    回调阻塞着，回调永远等不到；
    /// 2. 主线程轮询 channel 也不行——`AboutToWait` 里高频返回会把主队列饿死，
    ///    同样超时。必须让事件循环真正阻塞。
    ///
    /// 也不要尝试在回调里泵 `CFRunLoop`：那会让 winit 收到嵌套事件并 panic。
    fn request_capture(&mut self) {
        if self.capture_in_flight {
            return;
        }
        self.capture_in_flight = true;
        self.capture_started = Some(Instant::now());
        let proxy = self.proxy.clone();
        let warm = self.capture.clone();
        let display = self.display_index;
        // 框选/选窗口时不要指针：抓帧发生在按下快捷键那一刻，
        // 此时指针还是十字，final 图里会永久留一个十字光标。
        // 只有「整屏直出」才按偏好带指针，和系统截图的行为一致。
        let shows_cursor = self.settings.capture_cursor && matches!(self.mode, CaptureMode::Full);
        // 覆盖层已经上屏：把它的窗口号明确交给抓帧端，不能只靠 SCK 的窗口枚举，
        // 枚举慢一拍就会把自己的半透明遮罩拍进底图。
        let exclude = if self.mode == CaptureMode::Full {
            None
        } else {
            self.window.as_deref().and_then(overlay_window_id)
        };
        // 窗口模式最怕别的截图工具正开着整屏蒙版：SCK 会把它也合成进来。
        // 这类浮层只排掉「铺满整屏、半透明或非 0 层」的窗口，不动普通窗口。
        let extra = if self.mode == CaptureMode::WindowUnderCursor {
            let vw = self.size.width as f64 / self.scale;
            let vh = self.size.height as f64 / self.scale;
            crate::snap::full_screen_overlay_ids(vw, vh)
        } else {
            Vec::new()
        };
        // 窗口模式：窗口内容要单独抓一份（遮挡物不能进成品），这一趟要
        // 75 ms 左右。以前是在整屏帧回来之后才串行发起，等于白等一趟；
        // 现在和整屏抓帧并行跑，帧回来时通常已经就绪。
        let window_job = if self.mode == CaptureMode::WindowUnderCursor {
            self.window_hit_under_cursor()
                .filter(|hit| self.window_hit_is_occluded(hit))
                .map(|hit| {
                let px = fraqon_core::Size::new(
                    (hit.rect.size.width * self.scale).round(),
                    (hit.rect.size.height * self.scale).round(),
                );
                (hit.id, px, self.scale, proxy.clone())
            })
        } else {
            None
        };
        if let Some((id, px, scale, proxy)) = window_job {
            std::thread::spawn(move || {
                let result = fraqon_capture_mac::grab_window(id, px, scale)
                    .map(|frame| (id, frame))
                    .map_err(|e| e.to_string());
                let _ = proxy.send_event(AppEvent::WindowClean(result));
            });
        }
        let base = self.trigger_at.unwrap_or_else(Instant::now);
        std::thread::spawn(move || {
            let t_thread = Instant::now();
            let result = capture_once(warm, display, shows_cursor, exclude, extra, base)
                .map_err(|e| e.to_string());
            let t_send = Instant::now();
            let _ = proxy.send_event(AppEvent::Frame(result));
            tracing::debug!(
                "抓帧线程起于 {:?}，本段 {:?}，投递 {:?}",
                t_thread.duration_since(base),
                t_thread.elapsed(),
                t_send.elapsed()
            );
        });
    }

    /// 把补齐的整屏像素装回去：`self.frame`、`scene.backdrop` 与渲染器底图。
    ///
    /// 抓帧只带回原生 CGImage（`frame.rgba` 为空），像素是另一条线程补的，
    /// 也可能由 `ensure_frame_pixels` 在需要前同步补。两条路都走这里，
    /// 保持「谁填、填到哪」只有一处。
    fn install_frame_pixels(&mut self, rgba: std::sync::Arc<[u8]>) -> bool {
        let Some(frame) = self.frame.as_ref() else {
            return false;
        };
        if !frame.rgba.is_empty() {
            return true;
        }
        let expected = frame.expected_byte_len();
        if rgba.len() != expected {
            tracing::warn!("整屏像素长度不符：{} != {expected}", rgba.len());
            return false;
        }
        let width = frame.size.width as u32;
        let height = frame.size.height as u32;
        self.frame = Some(Frame {
            size: frame.size,
            scale: frame.scale,
            rgba: std::sync::Arc::clone(&rgba),
        });
        self.scene.backdrop = Some(Backdrop {
            width,
            height,
            rgba: std::sync::Arc::clone(&rgba),
        });
        if let Some(renderer) = self.renderer.as_mut() {
            renderer.set_backdrop(self.scene.backdrop.as_ref());
        }
        true
    }

    /// 真正要用整屏像素之前调用（导出裁剪、窗口贴回、OCR、长截图、贴图）。
    ///
    /// 返回 false 表示底图不可用（没有帧、也没有原生图）——调用方该按
    /// 「没有底图」处理，而不是拿空缓冲去算。
    fn ensure_frame_pixels(&mut self) -> bool {
        if self
            .frame
            .as_ref()
            .is_some_and(|frame| !frame.rgba.is_empty())
        {
            return true;
        }
        let Some(native) = self.base_native.as_ref() else {
            return false;
        };
        match fraqon_capture_mac::rgba_from_ptr(native.as_ptr()) {
            Ok(bytes) => {
                let rgba: std::sync::Arc<[u8]> = std::sync::Arc::from(bytes.into_boxed_slice());
                self.install_frame_pixels(rgba)
            }
            Err(e) => {
                tracing::warn!("整屏像素补齐失败：{e}");
                false
            }
        }
    }

    /// 补像素线程回来了：装上，并把依赖底图的东西补画一遍。
    fn handle_frame_pixels(&mut self, rgba: std::sync::Arc<[u8]>) {
        if !self.install_frame_pixels(rgba) {
            return;
        }
        // 放大镜、取色、窗口贴回都靠 `scene.backdrop`，底图这时才算齐。
        if self.mode == CaptureMode::WindowUnderCursor
            && let Some(hit) = self.window_hit_under_cursor()
            && self.window_hit_is_occluded(&hit)
        {
            self.replace_window_backdrop(hit.id, hit.rect);
        }
        self.base_dirty = true;
        self.paint();
    }

    fn handle_frame(
        &mut self,
        event_loop: &ActiveEventLoop,
        result: Result<(Frame, Arc<fraqon_capture_mac::MacCapture>), String>,
    ) {
        self.capture_in_flight = false;
        match result {
            Ok((frame, capture)) => {
                self.capture = Some(capture);
                // 只刷新供最终导出使用的光标快照，不把它画进底图。
                // 底图里再画一只、窗口又显示原生指针，就会同时出现两个鼠标。
                if let Some(cursor) = self.pending_cursor.as_mut() {
                    // 抓帧有 100ms+ 的等待，这期间指针可能移到了输入框、
                    // 链接或分隔条上，形状和位置都会变；整份快照直接重拍。
                    if let Some(fresh) = snapshot_cursor() {
                        *cursor = fresh;
                    } else if let Some((x, y)) = global_cursor_points() {
                        cursor.at_x = x;
                        cursor.at_y = y;
                    }
                }
                tracing::info!(
                    "帧到达（{}）· {:.0}×{:.0}",
                    self.capture_started
                        .map(|t| format!("{:?}", t.elapsed()))
                        .unwrap_or_else(|| "未知".into()),
                    frame.size.width,
                    frame.size.height
                );
                let t_frame_ready = Instant::now();
        if let Some(started) = self.trigger_at {
            tracing::debug!("主线程收到帧 {:?}", started.elapsed());
        }
                // 像素可能还在补（`frame.rgba` 为空，底图走原生 CGImage）：
                // 这时先把底图留空，等 `FramePixels` 回来再补上。放大镜、取色
                // 都靠 `scene.backdrop`，没有它自然不画，不会崩。
                self.scene.backdrop = (!frame.rgba.is_empty()).then(|| Backdrop {
                    width: frame.size.width as u32,
                    height: frame.size.height as u32,
                    rgba: frame.rgba.clone(),
                });
                // 整屏原生图：底图可以直接挂它，省光栅与上传（见 paint）。
                self.base_native = self
                    .capture
                    .as_ref()
                    .and_then(|capture| capture.native_image());
                self.backdrop_patched = false;
                // 整屏像素留空了：另开一条线程补，别占着「帧到达 → 可交互」这段。
                if frame.rgba.is_empty()
                    && let Some(native) = self.base_native.as_ref()
                {
                    let native = std::sync::Arc::clone(native);
                    let proxy = self.proxy.clone();
                    std::thread::spawn(move || {
                        let t = Instant::now();
                        match fraqon_capture_mac::rgba_from_ptr(native.as_ptr()) {
                            Ok(bytes) => {
                                tracing::debug!("补整屏像素 {:?}", t.elapsed());
                                let _ = proxy
                                    .send_event(AppEvent::FramePixels(std::sync::Arc::from(
                                        bytes.into_boxed_slice(),
                                    )));
                            }
                            Err(e) => tracing::warn!("补整屏像素失败：{e}"),
                        }
                    });
                }
                let t_backdrop = std::time::Instant::now();
                if let Some(renderer) = self.renderer.as_mut() {
                    renderer.set_backdrop(self.scene.backdrop.as_ref());
                }
                tracing::debug!("建底图 {} µs", t_backdrop.elapsed().as_micros());
                self.base_dirty = true;
                self.frame = Some(frame);
                if let Some(rect) = self.reuse_ocr_rect.take() {
                    let viewport = (
                        f64::from(self.size.width) / self.scale,
                        f64::from(self.size.height) / self.scale,
                    );
                    if let Some(session) = self.ocr_session.filter(|session| session.fixed) {
                        let mapped = if session.display_origin == self.display_origin {
                            tracing::info!("固定区域 OCR：复用上次选区");
                            rect
                        } else {
                            let mapped = map_fixed_region(rect, session.display_size, viewport);
                            tracing::info!(
                                "固定区域 OCR：换屏映射 {:.0}×{:.0} → {:.0}×{:.0} @ ({:.0}, {:.0})",
                                rect.size.width,
                                rect.size.height,
                                mapped.size.width,
                                mapped.size.height,
                                mapped.origin.x,
                                mapped.origin.y
                            );
                            mapped
                        };
                        self.ocr_rect(mapped);
                        return;
                    }
                }
                if self.mode == CaptureMode::Full {
                    let rect = fraqon_core::geometry::Rect::new(
                        0.0,
                        0.0,
                        f64::from(self.size.width) / self.scale,
                        f64::from(self.size.height) / self.scale,
                    );
                    tracing::info!("整屏直出：{:.0}×{:.0}", rect.size.width, rect.size.height);
                    self.commit(event_loop, rect);
                    return;
                }
                // 窗口模式：屏幕底图里若压着别的窗口，直接裁剪会把遮挡物一起截进去。
                // 先按窗口号单独抓一份干净内容，把底图对应区域替换掉；标注、圆角、
                // 阴影后续仍走同一套坐标，不会因为换了底图而错位。
                let window_hit = if self.mode == CaptureMode::WindowUnderCursor {
                    self.window_hit_under_cursor()
                } else {
                    None
                };
                if let Some(hit) = window_hit {
                    if self.window_hit_is_occluded(&hit) {
                        // 贴干净窗口要逐像素比对 alpha，先确保整屏像素在手上
                        // （窗口模式本来就在等窗口图，这点补齐成本无关紧要）。
                        self.ensure_frame_pixels();
                        self.replace_window_backdrop(hit.id, hit.rect);
                    } else {
                        // 窗口完整可见：屏幕底图裁出来就是干净的，不用等窗口图。
                        tracing::debug!("窗口无遮挡，跳过独立抓图（屏幕裁剪即成品）");
                    }
                }
                // 覆盖层出现前光标可能一直没动，不会产生 CursorMoved；这里主动
                // 按当前光标预取一次窗口，保证「唤醒后直接点窗口」也能选中。
                if let Some((cx, cy)) = global_cursor_points() {
                    let at = fraqon_core::geometry::Point::new(
                        cx - self.display_origin.0,
                        cy - self.display_origin.1,
                    );
                    let t_pick = Instant::now();
                    self.refresh_pick(at);
                    tracing::debug!("预取窗口 {} µs", t_pick.elapsed().as_micros());
                }
                // 遮罩建出来时一直没上屏，这里把冻结画面画进图层后再显示，
                // 避免露出窗口自带的黑底，也避免透明窗口在抓帧期间穿透鼠标。
                let t_paint = Instant::now();
                self.paint();
                let paint_cost = t_paint.elapsed();
                tracing::debug!("帧后 paint {} µs", paint_cost.as_micros());
                if let Some(window) = self.window.as_ref() {
                    // 显示和激活必须同时完成：只显示不激活，前台仍是下面那个
                    // App，鼠标移过去会继续触发它的 hover / 光标效果。窗口
                    // 不透明与否不影响 AppKit 的 NSTrackingArea，别指望
                    // setOpaque 能拦住底层的跟踪。
                    let t_show = Instant::now();
                    window.set_visible(true);
                    tracing::debug!("set_visible {} µs", t_show.elapsed().as_micros());
                    let t_act = Instant::now();
                    activate_app();
                    focus_overlay(window);
                    tracing::debug!("激活 {} µs", t_act.elapsed().as_micros());
                    // 激活可能让系统光标回到默认箭头，这里把准星重新设回来。
                    window.set_cursor(CursorIcon::Crosshair);
                    self.last_cursor = Some(CursorKind::Crosshair);
                    tracing::info!("窗口上屏并激活 visible={:?}", window.is_visible());
                    // 蒙版先上屏的会话：真正的「可交互」是在这里（激活完成）才成立，
                    // 单独记一笔，别和上面那条蒙版上屏的耗时混着看。
                    if self.shown_early
                        && !self.interactive_logged
                        && let Some(started) = self.trigger_at
                    {
                        self.interactive_logged = true;
                        tracing::info!(
                            "可交互（触发 → {:?}）· 帧到达后 {:?}",
                            started.elapsed(),
                            t_frame_ready.elapsed()
                        );
                    }
                }
                if self.settings.sound {
                    crate::output::play_capture_sound();
                }
                let auto = match self.mode {
                    CaptureMode::WindowUnderCursor => window_hit.map(|hit| hit.rect),
                    CaptureMode::Preset => Some(self.preset_rect()),
                    CaptureMode::LastRegion => self.last_region_rect(),
                    CaptureMode::Long
                    | CaptureMode::Multi
                    | CaptureMode::Area
                    | CaptureMode::Full
                    | CaptureMode::RecordArea => None,
                };
                if let Some(rect) = auto {
                    tracing::info!(
                        "自动选区（{:?}）：{:.0}×{:.0} @ ({:.0}, {:.0})",
                        self.mode,
                        rect.size.width,
                        rect.size.height,
                        rect.origin.x,
                        rect.origin.y
                    );
                    self.enter_edit(rect);
                }
                self.redraw();
            }
            Err(err) => {
                tracing::error!("抓帧失败：{err}");
                // 后端可能已经过期（比如显示器热插拔），丢掉它，下次重建。
                self.capture = None;
                self.end_capture();
                // 没有屏幕录制权限时抓帧会直接拒绝，覆盖层一闪就没了。单纯吞掉
                // 错误会让用户以为「点了没反应」，这里改成把权限引导窗顶出来。
                // 不在建窗之前用 CGPreflight 预判：macOS 26 上它在已授权时也可能
                // 返回 false，会把正常截图一起挡掉。
                if err.contains("permission denied") || err.contains("TCC") {
                    if !self.settings.perm_hint_shown {
                        self.settings.perm_hint_shown = true;
                        self.persist();
                    }
                    // 启动时的 CGPreflight 可能误报已授权（macOS 26 实测过），
                    // 于是从没向系统登记过这个 App，设置页里也找不到 Fraqon。
                    // 抓帧真被拒时再显式请求一次，让系统把 App 加进「屏幕与系统
                    // 音频录制」列表并弹授权对话框；随后再给引导窗兜底。
                    use fraqon_platform::{Permission, SystemIntegration};
                    activate_app();
                    let state = fraqon_platform::MacSystem::new()
                        .request_permission(Permission::ScreenRecording);
                    tracing::info!("抓帧被拒后再请求屏幕录制权限：{state:?}");
                    self.show_guide(event_loop);
                }
            }
        }
    }

    fn redraw(&mut self) {
        if let Some(window) = self.window.as_ref() {
            window.request_redraw();
        }
    }

    /// 把本帧所有可见装饰的包围盒算出来，作为补丁层的脏区。
    /// 十字线不参与：它由两个 GPU 图层自己移动，不产生像素上传。
    fn decor_patch_rect(scene: &OverlayScene, width: u32, height: u32) -> Option<[u32; 4]> {
        // 脏区唯一来源：渲染层把所有实际绘制元素的真实矩形并起来。
        // 这里不再按工具条 / 选区加固定 margin 猜，避免某个子菜单或提示卡
        // 画在 margin 之外时被补丁层裁掉。
        let bounds = fraqon_overlay::renderer::decor_bounds(scene, width as f32, height as f32)?;
        let left = bounds.left().max(0.0).floor() as u32;
        let top = bounds.top().max(0.0).floor() as u32;
        let right = bounds.right().min(width as f32).ceil() as u32;
        let bottom = bounds.bottom().min(height as f32).ceil() as u32;
        let patch =
            (right > left && bottom > top).then_some([left, top, right - left, bottom - top]);
        #[cfg(any(debug_assertions, feature = "dev-assert", test))]
        if let Some(patch) = patch {
            Self::assert_decor_within_patch(scene, width, height, patch);
        }
        patch
    }

    /// 开发期兜底：任何可见装饰矩形只要越出补丁，就在绘制前 panic，
    /// 不把“被切一半”留给用户验收。release 构建不执行。
    #[cfg(any(debug_assertions, feature = "dev-assert", test))]
    fn assert_decor_within_patch(scene: &OverlayScene, width: u32, height: u32, patch: [u32; 4]) {
        let (px, py, pw, ph) = (
            patch[0] as f32,
            patch[1] as f32,
            patch[2] as f32,
            patch[3] as f32,
        );
        let screen = skia_safe::Rect::from_wh(width as f32, height as f32);
        for (name, rect) in
            fraqon_overlay::renderer::decor_rects(scene, width as f32, height as f32)
        {
            let left = rect.left().max(screen.left());
            let top = rect.top().max(screen.top());
            let right = rect.right().min(screen.right());
            let bottom = rect.bottom().min(screen.bottom());
            if right <= left || bottom <= top {
                continue;
            }
            assert!(
                px <= left && py <= top && px + pw >= right && py + ph >= bottom,
                "装饰「{name}」超出补丁：patch=({px},{py},{pw},{ph}) rect=({left},{top},{right},{bottom})"
            );
        }
    }

    fn union_patch(a: [u32; 4], b: [u32; 4]) -> [u32; 4] {
        let x0 = a[0].min(b[0]);
        let y0 = a[1].min(b[1]);
        let x1 = (a[0] + a[2]).max(b[0] + b[2]);
        let y1 = (a[1] + a[3]).max(b[1] + b[3]);
        [x0, y0, x1 - x0, y1 - y0]
    }

    fn paint(&mut self) {
        let (Some(presenter), Some(renderer)) = (self.presenter.as_mut(), self.renderer.as_ref())
        else {
            return;
        };
        // 原生整屏图（IOSurface 支撑）尺寸和底图缓冲一致、且底图没被局部
        // 替换过时，直接挂给图层：省掉一次整屏光栅（7–13 ms）和一次 24 MB
        // 位图上传（25–30 ms）。两处都必须对上，否则画面会错位或显示旧像素。
        let (base_w, base_h) = presenter.base_size();
        let native = self
            .base_native
            .as_ref()
            .filter(|_| !self.backdrop_patched)
            .map(|image| (image.as_ptr(), image.pixels()))
            .filter(|(_, pixels)| *pixels == (base_w as usize, base_h as usize));
        let started = Instant::now();
        // 底图静态、装饰分层：拖动选区时只重绘上面那层透明缓冲。底图（冻结
        // 帧）只在帧到达/尺寸变化时重画一次，否则每次鼠标移动都要扫一遍整屏
        // 图像，3024×1964 下就是 40 ms 的手感延迟。
        let drew_base = self.base_dirty;
        if self.base_dirty {
            if let Some((ptr, _)) = native {
                let t_native = Instant::now();
                presenter.present_base_native(ptr);
                tracing::debug!("底图 原生直挂 {} µs", t_native.elapsed().as_micros());
            } else {
                let t_raster = Instant::now();
                renderer.draw_base(presenter.buffer_mut(), &self.scene);
                let raster = t_raster.elapsed();
                let t_present = Instant::now();
                presenter.present();
                tracing::debug!(
                    "底图 光栅 {} µs，上屏 {} µs",
                    raster.as_micros(),
                    t_present.elapsed().as_micros()
                );
            }
            self.base_dirty = false;
        }
        let t_decor = Instant::now();
        if self.scrim_dirty {
            let scrim_start = Instant::now();
            renderer.draw_scrim_layer(presenter.decor_buffer_mut(), &self.scene);
            presenter.present_decor();
            self.scrim_dirty = false;
            tracing::trace!("整屏蒙版重绘 {} µs", scrim_start.elapsed().as_micros());
        }
        let (w, h) = renderer.size();
        let current_patch = Self::decor_patch_rect(&self.scene, w, h);
        let patch = match (current_patch, self.patch_last) {
            (Some(a), Some(b)) => Some(Self::union_patch(a, b)),
            (Some(a), None) => Some(a),
            (None, _) => None,
        };
        if let Some([x, y, pw, ph]) = patch {
            let raster_start = Instant::now();
            let dst = presenter.patch_buffer_mut(pw, ph);
            renderer.draw_region(dst, (x as f32, y as f32), (pw, ph), &self.scene);
            let raster = raster_start.elapsed();
            let present_start = Instant::now();
            presenter.present_patch(x, y, pw, ph);
            tracing::trace!(
                "补丁 {}×{} 光栅 {} µs，呈现 {} µs",
                pw,
                ph,
                raster.as_micros(),
                present_start.elapsed().as_micros()
            );
        } else {
            presenter.hide_patch();
        }
        self.patch_last = current_patch;
        let snap = (self.scene.selection.is_empty() && self.scene.annotate.is_none())
            .then_some(self.scene.snap)
            .flatten()
            .map(|r| {
                let x0 = r.left().max(0.0).floor() as u32;
                let y0 = r.top().max(0.0).floor() as u32;
                let x1 = r.right().min(w as f32).ceil() as u32;
                let y1 = r.bottom().min(h as f32).ceil() as u32;
                [x0, y0, x1.saturating_sub(x0), y1.saturating_sub(y0)]
            });
        let accent = (
            self.scene.theme.accent.r,
            self.scene.theme.accent.g,
            self.scene.theme.accent.b,
        );
        let key = snap.map(|rect| (rect, accent));
        if key != self.snap_last {
            presenter.update_snap(snap, accent);
            self.snap_last = key;
        }
        presenter.update_crosshair(
            self.scene.crosshair && self.scene.annotate.is_none(),
            self.scene.cursor,
            (w, h),
        );
        tracing::trace!("光栅+呈现 {} µs", started.elapsed().as_micros());
        if drew_base {
            tracing::debug!(
                "装饰层（蒙版+补丁+准星）{} µs",
                t_decor.elapsed().as_micros()
            );
        }

        // 首帧可交互 = 蒙版已经上屏、用户能开始拉框。
        // 窗口还藏着（等抓帧）时不算，否则这条日志会比实际上屏早一百多毫秒。
        // 「蒙版先上屏」的会话在这里不算数：窗口虽然可见，但还没激活、键盘
        // 事件还进不来，可交互要等 activate 之后，由帧到达那条路径记录。
        let visible = self
            .window
            .as_ref()
            .map(|w| w.is_visible().is_some_and(|v| v))
            .unwrap_or(false);
        if visible && !self.interactive_logged && !self.shown_early {
            self.interactive_logged = true;
            if let Some(started) = self.trigger_at {
                tracing::info!("覆盖层可交互（触发 → 首帧 {:?}）", started.elapsed());
            }
        }
    }

    fn editing(&self) -> bool {
        self.selection_logical.is_some()
    }

    /// 这个工具是否有二级样式菜单。工具条和进入标注态共用，避免两处名单漂移。
    fn tool_has_style_menu(tool: fraqon_core::annotate::Tool) -> bool {
        matches!(
            tool,
            fraqon_core::annotate::Tool::Rect
                | fraqon_core::annotate::Tool::Ellipse
                | fraqon_core::annotate::Tool::Arrow
                | fraqon_core::annotate::Tool::Text
                | fraqon_core::annotate::Tool::Pen
                | fraqon_core::annotate::Tool::Highlight
                | fraqon_core::annotate::Tool::Zoom
                | fraqon_core::annotate::Tool::Step
        )
    }

    /// 选区确认 → 进入标注态：窗口不关，工具栏换成工具条。
    fn enter_edit(&mut self, rect: Rect<Logical>) {
        tracing::info!("enter_edit 被调用");
        self.selection_logical = Some(rect);
        // 记下这块，托盘的「重复上次区域」用它。全局坐标才好跨屏复用。
        self.settings.last_region = Some([
            (rect.origin.x + self.display_origin.0).round().max(0.0) as u32,
            (rect.origin.y + self.display_origin.1).round().max(0.0) as u32,
            rect.size.width.round().max(1.0) as u32,
            rect.size.height.round().max(1.0) as u32,
        ]);
        self.persist();
        self.scene.selection = self.to_skia(rect);
        self.scene.cursor_kind = CursorKind::Arrow;
        self.annotator.set_text_font(self.settings.text_font);
        self.scene.toolbar_offset = (
            f32::from(self.settings.toolbar_offset[0]),
            f32::from(self.settings.toolbar_offset[1]),
        );
        // 选区刚落定先不抢画面：按偏好等一小会儿再弹工具条。
        self.scene.show_toolbar = false;
        self.toolbar_show_at = None;
        if self.settings.toolbar_delay_ms == 0 {
            self.scene.show_toolbar = true;
        } else {
            self.toolbar_show_at = Some(
                Instant::now() + Duration::from_millis(u64::from(self.settings.toolbar_delay_ms)),
            );
        }
        self.scene.hover = None;
        self.scene.snap = None;
        self.scene.magnifier = None;
        self.snap_rect = None;
        // 先进入“选择”态：框内空白处可以直接拖动整框，点到已有标注
        // 则是移动标注。要画东西再点工具条上的对应工具。
        self.annotator.set_tool(Tool::Select);
        // 带样式的工具一进标注态就把二级菜单摆出来，省得再点一次当前工具。
        self.style_open = matches!(
            self.annotator.tool(),
            fraqon_core::annotate::Tool::Rect
                | fraqon_core::annotate::Tool::Ellipse
                | fraqon_core::annotate::Tool::Arrow
                | fraqon_core::annotate::Tool::Text
                | fraqon_core::annotate::Tool::Pen
                | fraqon_core::annotate::Tool::Highlight
        );
        self.style_drag = None;
        if let Some(window) = self.window.as_ref() {
            window.set_cursor(CursorIcon::Default);
            self.last_cursor = Some(CursorKind::Arrow);
        }
        self.sync_annotate_view();
        tracing::info!(
            "选区确认 {:.0}×{:.0}，进入标注态",
            rect.size.width,
            rect.size.height
        );
    }

    /// 把标注状态同步给渲染器。所有会改标注的地方都要调用它。
    fn sync_annotate_view(&mut self) {
        // 长截图态和标注态互斥：一旦 long 还在，任何 sync 都不能把
        // annotate 塞回去，否则完整工具栏会和小工具条画在同一位置。
        if self.long.is_some() {
            self.scene.annotate = None;
            self.scene.show_toolbar = false;
            return;
        }
        if let Some(sel) = self.selection_logical {
            self.annotator.set_bounds(sel.size.width, sel.size.height);
        }
        // 旧文档/旧状态里可能带重复步骤号；第一次显示前自动修好，
        // 不需要用户滚轮碰一下才清理。
        if self.annotator.normalize_step_numbers() {
            tracing::info!("步骤序号重复：已在显示前规范化，旧撤销/重做栈已重置");
        }
        self.scene.annotate = Some(fraqon_overlay::AnnotateView {
            scale: self.scale as f32,
            shapes: self.annotator.shapes().to_vec(),
            draft: self.annotator.draft().cloned(),
            text: self.annotator.text_draft().cloned(),
            tool: self.annotator.tool(),
            can_undo: self.annotator.can_undo(),
            can_redo: self.annotator.can_redo(),
            selected: self.annotator.selected(),
            tool_keys: self.settings.tool_keys.clone(),
            stroke: if self.annotator.tool() == fraqon_core::annotate::Tool::Text {
                self.annotator.text_size()
            } else {
                self.annotator.stroke()
            },
            color: self.annotator.color(),
            fill: self.annotator.fill(),
            round: self.annotator.round(),
            highlight_round: self.annotator.highlight_round(),
            style_open: self.style_open,
        });
    }

    fn hit_toolbar(&self, at: PhysicalPosition<f64>) -> Option<fraqon_overlay::ToolbarButton> {
        // Control 收起后工具条不可见，也不能再抢鼠标：否则用户会在空白处
        // 点到不存在的按钮，光标还会莫名变成手形。
        if !self.scene.show_toolbar || self.scene.annotate.is_none() {
            return None;
        }
        // 工具条在逻辑点空间布局：视口、选区、鼠标位置都要先换算成逻辑点。
        let scale = self.scale as f32;
        let sel = self.scene.selection;
        fraqon_overlay::annotate::hit_toolbar(
            (self.size.width as f64 / self.scale) as f32,
            (self.size.height as f64 / self.scale) as f32,
            skia_safe::Rect::from_ltrb(
                sel.left / scale,
                sel.top / scale,
                sel.right / scale,
                sel.bottom / scale,
            ),
            (
                (at.x / self.scale) as f32 - self.scene.toolbar_offset.0,
                (at.y / self.scale) as f32 - self.scene.toolbar_offset.1,
            ),
        )
    }

    /// 拖动工具条：按按下点到当前点的位移累加，并夹在屏幕安全区内。
    fn drag_toolbar(&mut self, p: Point<Logical>) -> bool {
        let Some(drag) = self.toolbar_drag.as_ref() else {
            return false;
        };
        let vw = (self.size.width as f64 / self.scale) as f32;
        let vh = (self.size.height as f64 / self.scale) as f32;
        let min_x = 8.0 - drag.bar.left();
        let max_x = (vw - drag.bar.width() - 8.0 - drag.bar.left()).max(min_x);
        let min_y = fraqon_overlay::annotate::SAFE_TOP - drag.bar.top();
        let max_y =
            (vh - fraqon_overlay::annotate::SAFE_BOTTOM - drag.bar.height() - drag.bar.top())
                .max(min_y);
        let dx = (drag.start_offset.0 + (p.x as f32 - drag.start.x as f32)).clamp(min_x, max_x);
        let dy = (drag.start_offset.1 + (p.y as f32 - drag.start.y as f32)).clamp(min_y, max_y);
        self.scene.toolbar_offset = (dx, dy);
        true
    }

    /// 鼠标是否压在工具条外框的空白处（按钮之外），用于拖动整条。
    fn toolbar_background_hit(&self, at: PhysicalPosition<f64>) -> bool {
        if !self.scene.show_toolbar || self.scene.annotate.is_none() {
            return false;
        }
        let Some(sel) = self.selection_logical else {
            return false;
        };
        let scale = self.scale as f32;
        let vw = (self.size.width as f64 / self.scale) as f32;
        let vh = (self.size.height as f64 / self.scale) as f32;
        fraqon_overlay::annotate::toolbar_contains(
            vw,
            vh,
            skia_safe::Rect::from_ltrb(
                sel.left() as f32,
                sel.top() as f32,
                sel.right() as f32,
                sel.bottom() as f32,
            ),
            (
                (at.x / self.scale) as f32 - self.scene.toolbar_offset.0,
                (at.y / self.scale) as f32 - self.scene.toolbar_offset.1,
            ),
        )
    }

    /// 命中选区边框。八个小圆点不再只是视觉装饰：整条边和四个角都能拖，
    /// 鼠标只有压到边线上才切成缩放光标。
    fn resize_hit(&self, at: PhysicalPosition<f64>) -> Option<ResizeHandle> {
        let sel = self.selection_logical?;
        resize_hit_rect(sel, self.to_logical(at))
    }

    /// 光标随所在区域实时换形：只有压到选区边线才是缩放箭头，
    /// 工具条是手形，选区内部按当前工具给画笔/抓手，其余保持普通箭头。
    ///
    /// 只把形状记到 `scene` 里由覆盖层自己画。系统光标在整个会话里被隐藏，
    /// 不能再调 `window.set_cursor`——覆盖层已是 key window，那会同时显示
    /// 系统光标和画布光标，看起来就是两个鼠标。
    fn update_cursor(&mut self, at: PhysicalPosition<f64>) {
        let kind = if let Some(handle) = self.resize_handle.or_else(|| self.resize_hit(at)) {
            match handle {
                ResizeHandle::TopLeft | ResizeHandle::BottomRight => CursorKind::ResizeNwse,
                ResizeHandle::TopRight | ResizeHandle::BottomLeft => CursorKind::ResizeNesw,
                ResizeHandle::Left | ResizeHandle::Right => CursorKind::ResizeEw,
                ResizeHandle::Top | ResizeHandle::Bottom => CursorKind::ResizeNs,
            }
        } else if self.hit_toolbar(at).is_some() {
            CursorKind::Pointer
        } else if self.toolbar_background_hit(at) {
            CursorKind::Grab
        } else {
            let p = self.to_logical(at);
            match self.selection_logical.filter(|sel| sel.contains(p)) {
                Some(sel) => {
                    if self.annotator.tool() == fraqon_core::annotate::Tool::Select {
                        match annotate_corner_at(&self.annotator, sel, p) {
                            Some(corner) => annotate_resize_cursor(corner),
                            None => CursorKind::Grab,
                        }
                    } else {
                        CursorKind::Crosshair
                    }
                }
                None => CursorKind::Arrow,
            }
        };
        self.scene.cursor_kind = kind;
        if self.last_cursor == Some(kind) {
            return;
        }
        if let Some(window) = self.window.as_ref() {
            window.set_cursor(match kind {
                CursorKind::Arrow => CursorIcon::Default,
                CursorKind::Crosshair => CursorIcon::Crosshair,
                CursorKind::Grab => CursorIcon::Grab,
                CursorKind::Pointer => CursorIcon::Pointer,
                CursorKind::ResizeEw => CursorIcon::EwResize,
                CursorKind::ResizeNs => CursorIcon::NsResize,
                CursorKind::ResizeNwse => CursorIcon::NwseResize,
                CursorKind::ResizeNesw => CursorIcon::NeswResize,
            });
        }
        self.last_cursor = Some(kind);
    }

    /// 按下控制点：开始调整选区，不再落笔。
    fn begin_resize(&mut self, at: PhysicalPosition<f64>) -> bool {
        let Some(sel) = self.selection_logical else {
            return false;
        };
        let Some(handle) = self.resize_hit(at) else {
            return false;
        };
        self.finish_typing();
        self.resize_handle = Some(handle);
        self.resize_from = Some(sel);
        self.update_cursor(at);
        true
    }

    /// 按当前控制点把原始选区改成新矩形，保持对边 / 对角不动。
    fn resize_rect(
        &self,
        start: Rect<Logical>,
        handle: ResizeHandle,
        p: Point<Logical>,
    ) -> Rect<Logical> {
        const MIN: f64 = 24.0;
        let mut l = start.left();
        let mut t = start.top();
        let mut r = start.right();
        let mut b = start.bottom();
        match handle {
            ResizeHandle::TopLeft => {
                l = p.x.min(r - MIN);
                t = p.y.min(b - MIN);
            }
            ResizeHandle::Top => t = p.y.min(b - MIN),
            ResizeHandle::TopRight => {
                r = p.x.max(l + MIN);
                t = p.y.min(b - MIN);
            }
            ResizeHandle::Right => r = p.x.max(l + MIN),
            ResizeHandle::BottomRight => {
                r = p.x.max(l + MIN);
                b = p.y.max(t + MIN);
            }
            ResizeHandle::Bottom => b = p.y.max(t + MIN),
            ResizeHandle::BottomLeft => {
                l = p.x.min(r - MIN);
                b = p.y.max(t + MIN);
            }
            ResizeHandle::Left => l = p.x.min(r - MIN),
        }
        let lw = (self.size.width as f64 / self.scale) as f64;
        let lh = (self.size.height as f64 / self.scale) as f64;
        Rect::new(
            l.clamp(0.0, lw - MIN),
            t.clamp(0.0, lh - MIN),
            (r - l).max(MIN).min(lw - l),
            (b - t).max(MIN).min(lh - t),
        )
    }

    /// 调整选区后刷新「重复上次区域」。
    fn persist_region(&mut self) {
        let Some(rect) = self.selection_logical else {
            return;
        };
        self.settings.last_region = Some([
            (rect.origin.x + self.display_origin.0).round().max(0.0) as u32,
            (rect.origin.y + self.display_origin.1).round().max(0.0) as u32,
            rect.size.width.round().max(1.0) as u32,
            rect.size.height.round().max(1.0) as u32,
        ]);
        self.persist();
    }

    /// 标注态下的按下：先看是不是点了工具条，否则当作落笔。
    fn edit_press(&mut self, event_loop: &ActiveEventLoop, at: PhysicalPosition<f64>) {
        let hit = self.hit_toolbar(at);
        tracing::debug!("编辑态按下 {at:?}，工具条命中 {hit:?}");
        if let Some(button) = hit {
            self.toolbar_action(event_loop, button);
            return;
        }
        let Some(sel) = self.selection_logical else {
            return;
        };
        let p = self.to_logical(at);
        // 压在工具条背景（按钮之外）就进入整条拖动；按钮仍然只负责点击。
        if self.toolbar_background_hit(at) {
            let vw = (self.size.width as f64 / self.scale) as f32;
            let vh = (self.size.height as f64 / self.scale) as f32;
            let bar = fraqon_overlay::annotate::toolbar_bar(
                vw,
                vh,
                skia_safe::Rect::from_ltrb(
                    sel.left() as f32,
                    sel.top() as f32,
                    sel.right() as f32,
                    sel.bottom() as f32,
                ),
            );
            self.toolbar_drag = Some(ToolbarDrag {
                start: p,
                start_offset: self.scene.toolbar_offset,
                bar,
            });
            tracing::debug!("工具条开始拖动，默认位置 {:?}", bar);
            return;
        }
        if self.style_open {
            let vw = (self.size.width as f64 / self.scale) as f32;
            let vh = (self.size.height as f64 / self.scale) as f32;
            let selection = skia_safe::Rect::from_ltrb(
                sel.left() as f32,
                sel.top() as f32,
                sel.right() as f32,
                sel.bottom() as f32,
            );
            let menu_pos = (
                p.x as f32 - self.scene.toolbar_offset.0,
                p.y as f32 - self.scene.toolbar_offset.1,
            );
            if fraqon_overlay::annotate::style_menu_contains(vw, vh, selection, menu_pos) {
                if let Some(style) = fraqon_overlay::annotate::hit_style_menu(
                    vw,
                    vh,
                    selection,
                    menu_pos,
                    self.annotator.tool(),
                    self.annotator.stroke(),
                ) {
                    use fraqon_overlay::annotate::StyleHit;
                    self.style_drag = match style {
                        StyleHit::Stroke(_) | StyleHit::TextSize(_) => Some(0),
                        StyleHit::Opacity(_) => Some(1),
                        _ => None,
                    };
                    self.apply_style_hit(style);
                    self.sync_annotate_view();
                    self.redraw();
                }
                return;
            }
            // 点到菜单外面：收起菜单，但不要吞掉这一下。用户从工具栏选中
            // 画框/箭头后菜单会自动展开，如果第一次按下只用来关菜单，
            // 就会出现「拖了没反应，要再拖一次」的迟滞感。这里直接继续
            // 走落笔流程，单击仍然只会关菜单（零尺寸草稿在松手时被丢弃）。
            self.style_open = false;
            self.style_drag = None;
            self.sync_annotate_view();
            self.redraw();
        }
        let inside =
            p.x >= sel.left() && p.x <= sel.right() && p.y >= sel.top() && p.y <= sel.bottom();
        if !inside {
            // 点到选区外面：正在输入的文字先收尾，然后什么都不画。
            self.finish_typing();
            self.sync_annotate_view();
            return;
        }
        self.finish_typing();
        let local = Point::new(p.x - sel.left(), p.y - sel.top());
        // 选择工具：先让标注器认领已有标注；空白处则拖动整框。
        if self.annotator.tool() == Tool::Select {
            if self.annotator.select_press(local) {
                self.drawing = true;
            } else {
                self.drawing = false;
                self.frame_move = Some((p, sel));
            }
            self.sync_annotate_view();
            self.redraw();
            return;
        }
        // 文字只铺到选区右边，超出自动折行。
        self.annotator
            .set_text_limit((sel.size.width - local.x - 6.0).max(14.0));
        // 文字工具点到已有文字上：改成重编辑，而不是又叠一条新的。
        if self.annotator.tool() == fraqon_core::annotate::Tool::Text {
            let hit = fraqon_overlay::annotate::text_hit(
                self.annotator.shapes(),
                (local.x as f32, local.y as f32),
            );
            if let Some(index) = hit
                && self.annotator.edit_text(index)
            {
                tracing::debug!("重编辑第 {index} 条文字");
                self.drawing = false;
                self.set_ime(true, p);
                self.sync_annotate_view();
                self.redraw();
                return;
            }
        }
        // 画框时点到已有框：自动切到选择工具，接着就能拖。
        if self.annotator.grab_box_at(local) {
            self.style_open = false;
            self.drawing = true;
            self.sync_annotate_view();
            self.redraw();
            return;
        }
        self.annotator.press(local);
        self.drawing = true;
        if self.annotator.is_typing() {
            self.set_ime(true, p);
        }
        self.sync_annotate_view();
        self.redraw();
    }

    /// 把二级菜单里的一次操作落到标注器上。
    /// 打开 macOS 系统取色器，并把它当前颜色设成标注色。
    fn open_color_picker(&mut self) {
        use objc2::MainThreadMarker;
        use objc2_app_kit::{NSColor, NSColorPanel, NSStatusWindowLevel};
        let Some(mtm) = MainThreadMarker::new() else {
            return;
        };
        let panel = NSColorPanel::sharedColorPanel(mtm);
        let c = self.annotator.color();
        let color = NSColor::colorWithSRGBRed_green_blue_alpha(
            f64::from(c[0]) / 255.0,
            f64::from(c[1]) / 255.0,
            f64::from(c[2]) / 255.0,
            1.0,
        );
        panel.setColor(&color);
        panel.setContinuous(true);
        // 覆盖层在菜单栏之上（StatusWindowLevel+1），取色面板还要再高一级。
        panel.setLevel(NSStatusWindowLevel + 2);
        panel.makeKeyAndOrderFront(None);
        self.color_picker_open = true;
        self.picker_rgb = Some([c[0], c[1], c[2]]);
    }

    /// 取色器开着时轮询它当前的颜色，拖动色轮或吸管取色都能实时落到标注上。
    fn poll_color_picker(&mut self) {
        if !self.color_picker_open {
            return;
        }
        use objc2::MainThreadMarker;
        use objc2_app_kit::{NSColorPanel, NSColorSpace};
        let Some(mtm) = MainThreadMarker::new() else {
            return;
        };
        let panel = NSColorPanel::sharedColorPanel(mtm);
        if !panel.isVisible() {
            self.color_picker_open = false;
            return;
        }
        let Some(color) = panel
            .color()
            .colorUsingColorSpace(&NSColorSpace::sRGBColorSpace())
        else {
            return;
        };
        let rgb = [
            (color.redComponent() * 255.0).round().clamp(0.0, 255.0) as u8,
            (color.greenComponent() * 255.0).round().clamp(0.0, 255.0) as u8,
            (color.blueComponent() * 255.0).round().clamp(0.0, 255.0) as u8,
        ];
        if self.picker_rgb == Some(rgb) {
            return;
        }
        self.picker_rgb = Some(rgb);
        let alpha = self.annotator.color()[3];
        let mut next = [rgb[0], rgb[1], rgb[2], alpha];
        if self.annotator.tool() == fraqon_core::annotate::Tool::Highlight {
            next[3] = 150;
        }
        self.annotator.set_color(next);
        self.sync_annotate_view();
        self.redraw();
    }

    fn apply_style_hit(&mut self, style: fraqon_overlay::annotate::StyleHit) {
        use fraqon_overlay::annotate::StyleHit;
        match style {
            StyleHit::Stroke(width) => self.annotator.set_stroke(width),
            StyleHit::TextSize(size) => self.annotator.set_text_size(size),
            StyleHit::Opacity(percent) => {
                let mut color = self.annotator.color();
                color[3] = ((f32::from(percent) / 100.0) * 255.0).round() as u8;
                self.annotator.set_color(color);
            }
            StyleHit::Color(mut color) => {
                if self.annotator.tool() == fraqon_core::annotate::Tool::Highlight {
                    // 换颜色不该把用户刚调好的透明度重置。
                    color[3] = self.annotator.color()[3];
                }
                self.annotator.set_color(color);
            }
            StyleHit::ColorPicker => self.open_color_picker(),
            StyleHit::ToggleFill => {
                let fill = self.annotator.fill();
                self.annotator.set_fill(!fill);
            }
            StyleHit::ToggleRound => {
                let round = self.annotator.round();
                self.annotator.set_round(!round);
            }
            StyleHit::ToggleHighlightRound => {
                let round = self.annotator.highlight_round();
                self.annotator.set_highlight_round(!round);
            }
            StyleHit::Close => {
                self.style_open = false;
                self.style_drag = None;
            }
        }
    }

    fn toolbar_action(
        &mut self,
        event_loop: &ActiveEventLoop,
        button: fraqon_overlay::ToolbarButton,
    ) {
        use fraqon_overlay::ToolbarButton as B;
        // 工具类按钮一律走 `tool()`，新增工具时不用再改这张表。
        if let Some(tool) = button.tool() {
            let styled = Self::tool_has_style_menu(tool);
            // 再点一次当前工具就是收起二级菜单，给用户一个明显的开关；
            // 切到另一个有样式的工具则保持展开。
            if styled && self.style_open && self.annotator.tool() == tool {
                self.style_open = false;
                self.style_drag = None;
                self.sync_annotate_view();
                self.redraw();
                return;
            }
            self.annotator.set_tool(tool);
            // 有样式的工具展示样式菜单，改完的值立即沿用；选择/马赛克没有样式。
            self.style_open = styled;
        }
        match button {
            B::Undo => {
                self.annotator.undo();
            }
            B::Redo => {
                self.annotator.redo();
            }
            B::Drag => {
                self.start_drag();
                return;
            }
            B::SaveAs => {
                self.save_as();
                return;
            }
            // 工具类按钮已经在上面统一处理了。
            B::Select
            | B::Rect
            | B::Ellipse
            | B::Arrow
            | B::Text
            | B::Pen
            | B::Highlight
            | B::Mosaic
            | B::Zoom
            | B::Step => {}
            B::Pin => {
                self.pin_capture(event_loop);
                return;
            }
            B::Ocr => {
                self.finish_typing();
                // OCR 直接认底图，不叠标注：步骤数字、框和荧光笔不该混进识别文本。
                let Some(rect) = self.selection_logical else {
                    return;
                };
                self.ocr_rect(rect);
                return;
            }
            B::Done => {
                self.finish_typing();
                if let Some(rect) = self.selection_logical {
                    self.commit(event_loop, rect);
                }
                return;
            }
            B::Cancel => {
                self.end_capture();
                return;
            }
        }
        self.drawing = false;
        self.set_ime(false, Point::new(0.0, 0.0));
        self.sync_annotate_view();
    }

    /// 按给定选区识别底图。工具栏的 OCR、固定区域复用的都走这里。
    fn ocr_rect(&mut self, rect: Rect<Logical>) {
        // OCR 要真的读像素：整屏帧的像素可能还在异步补，这里先补到位。
        self.ensure_frame_pixels();
        self.selection_logical = Some(rect);
        let Some(frame) = self.frame.as_ref() else {
            return;
        };
        let Some(cropped) = frame.crop(RectInPixels::new(
            rect.left() * self.scale,
            rect.top() * self.scale,
            rect.size.width * self.scale,
            rect.size.height * self.scale,
        )) else {
            return;
        };
        self.post = PostProcess::Ocr;
        self.commit_frame(cropped);
    }

    /// 开关输入法。文字工具下必须开，否则中文打不进去。
    fn set_ime(&self, allowed: bool, at: Point<Logical>) {
        // `FRAQON_NO_IME=1` 关掉输入法，只走裸字符事件——自动化测试用，
        // 正常使用时输入法必须开着，否则中文打不进去。
        let allowed = allowed && std::env::var_os("FRAQON_NO_IME").is_none();
        if let Some(window) = self.window.as_ref() {
            window.set_ime_allowed(allowed);
            if allowed {
                let scale = self.scale;
                window.set_ime_cursor_area(
                    PhysicalPosition::new(at.x * scale, at.y * scale),
                    PhysicalSize::new(2.0, 20.0 * scale),
                );
            }
        }
    }

    fn finish_typing(&mut self) {
        // 空标题提交不会产生历史记录，但输入态同样结束了；IME 必须一起关，
        // 否则下一次点步骤时会带着上一次的输入法焦点。
        let was_typing = self.annotator.is_typing();
        self.annotator.finish_text();
        if was_typing {
            self.set_ime(false, Point::new(0.0, 0.0));
        }
    }

    fn handle_key(
        &mut self,
        event_loop: &ActiveEventLoop,
        key: &Key,
        text: Option<&str>,
        physical: Option<char>,
    ) {
        // 长截图时工具条窗是 key window，翻页键会先到 Fraqon；
        // 这里把 PageUp/PageDown 定向转给目标进程，页面照样一整屏滚动。
        if self.long.is_some() {
            let lines = match key {
                Key::Named(NamedKey::PageDown) => Some(6),
                Key::Named(NamedKey::PageUp) => Some(-6),
                _ => None,
            };
            if let Some(lines) = lines {
                self.long_scroll_key(lines);
                let _ = event_loop;
                return;
            }
        }
        // 按了 Control 以外的任何键，这次就不算「单独按 Control」。
        if !matches!(key, Key::Named(NamedKey::Control)) {
            self.control_tap_pending = false;
            self.control_tap_at = None;
            self.stop_control_probe();
        }
        let cmd = self.modifiers.super_key();
        match key {
            Key::Named(NamedKey::Escape) => {
                if self.annotator.is_typing() {
                    self.annotator.cancel_text();
                    self.set_ime(false, Point::new(0.0, 0.0));
                    self.sync_annotate_view();
                    self.redraw();
                } else if self.style_open {
                    // 第一下 Esc 只收二级菜单，避免用户想关菜单却把整次截图结束掉。
                    self.style_open = false;
                    self.style_drag = None;
                    self.sync_annotate_view();
                    self.redraw();
                } else {
                    self.end_capture();
                }
            }
            Key::Named(NamedKey::Backspace) if self.annotator.is_typing() => {
                self.annotator.backspace_text();
                self.sync_annotate_view();
                self.redraw();
            }
            // 非输入态：退格/Delete 删掉选中的标注。
            Key::Named(NamedKey::Backspace) | Key::Named(NamedKey::Delete) if self.editing() => {
                if self.annotator.delete_selected() {
                    self.sync_annotate_view();
                    self.redraw();
                }
            }
            Key::Named(NamedKey::Enter) => {
                if self.annotator.is_typing() && self.modifiers.shift_key() {
                    // Shift+Enter 手动换行，普通 Enter 收尾。
                    self.annotator.insert_text("\n");
                    self.sync_annotate_view();
                    self.redraw();
                } else if self.annotator.is_typing() {
                    self.finish_typing();
                    self.sync_annotate_view();
                    self.redraw();
                } else if self.editing()
                    && let Some(rect) = self.selection_logical
                {
                    self.commit(event_loop, rect);
                } else if self.mode == CaptureMode::Multi && !self.multi.is_empty() {
                    self.commit_multi(event_loop);
                }
            }
            Key::Character(ch) if cmd => {
                let lower = ch.to_lowercase();
                match lower.as_str() {
                    "z" => {
                        if self.modifiers.shift_key() {
                            self.annotator.redo();
                        } else {
                            self.annotator.undo();
                        }
                        self.sync_annotate_view();
                        self.redraw();
                    }
                    "c" => {
                        if self.editing()
                            && let Some(rect) = self.selection_logical
                        {
                            self.commit(event_loop, rect);
                        }
                    }
                    "r" => self.recapture(),
                    _ => {}
                }
            }
            // 数字键在框选阶段锁比例；进入标注后同一批键位归工具条。
            // 选区落定后数字键归工具条；这时用 ⌥+数字 改比例，避免两套键位互抢。
            Key::Character(_)
                if self.editing() && !self.annotator.is_typing() && self.modifiers.alt_key() =>
            {
                if let Some(digit) = physical.and_then(|c| c.to_digit(10)) {
                    self.apply_ratio(digit as u8);
                }
            }
            Key::Character(ch) if !self.editing() && ch.len() == 1 => {
                if let Some(digit) = ch.chars().next().and_then(|c| c.to_digit(10)) {
                    self.apply_ratio(digit as u8);
                } else if ch.eq_ignore_ascii_case("d") {
                    if let Some(rect) = self.last_region_rect() {
                        self.enter_edit(rect);
                        self.redraw();
                    }
                } else if ch.eq_ignore_ascii_case("f") {
                    let vw = f64::from(self.size.width) / self.scale;
                    let vh = f64::from(self.size.height) / self.scale;
                    self.enter_edit(Rect::new(0.0, 0.0, vw, vh));
                    self.redraw();
                }
            }
            // 输入法没接住的直接字符（英文、被注入的 Unicode 串）也要能打进去，
            // 否则「文字工具点了没反应」；中文走上面的 `Ime::Commit`。
            Key::Character(ch) if self.annotator.is_typing() => {
                self.annotator.insert_text(ch);
                self.sync_annotate_view();
                self.redraw();
            }
            Key::Character(ch) => match ch.to_lowercase().as_str() {
                // 数字键先查用户改过的键位表；表里没有的才走下面写死的动作键。
                _ if let Some(button) = tool_button_for_key(&self.settings.tool_keys, ch) => {
                    self.toolbar_action(event_loop, button);
                }
                "=" | "+" => self.adjust_text_size(1.0),
                "-" | "_" => self.adjust_text_size(-1.0),
                "v" => self.toolbar_action(event_loop, fraqon_overlay::ToolbarButton::Select),
                // 选中标注后按 [ / ] 调线宽。
                "[" => self.adjust_selected_stroke(-1.0),
                "]" => self.adjust_selected_stroke(1.0),
                "p" => self.toolbar_action(event_loop, fraqon_overlay::ToolbarButton::Pin),
                "c" | "h" => self.copy_cursor_color(ColorFormat::Hex),
                "r" => self.copy_cursor_color(ColorFormat::Rgb),
                "z" => self.copy_cursor_color(ColorFormat::Decimal),
                "t" => self.copy_cursor_color(ColorFormat::Preset),
                _ => {}
            },
            _ => {}
        }
        let _ = text;
    }

    /// 选中标注的线宽加减；没有选中或该形状没有线宽时什么都不做。
    fn adjust_selected_stroke(&mut self, delta: f32) {
        if self.annotator.adjust_selected_stroke(delta) {
            self.sync_annotate_view();
            self.redraw();
        }
    }

    /// 字号加减：`+`/`-` 各走一档，只影响之后写的文字和正在编辑的那条。
    fn adjust_text_size(&mut self, direction: f32) {
        let size = self.annotator.text_size() + direction * fraqon_core::annotate::TEXT_SIZE_STEP;
        self.annotator.set_text_size(size);
        self.sync_annotate_view();
        self.redraw();
    }

    /// R：丢弃当前帧重抓，标注一起清掉。
    fn recapture(&mut self) {
        if let Some(window) = self.window.as_ref() {
            window.set_visible(false);
        }
        self.pending_cursor = if self.settings.capture_cursor && self.mode != CaptureMode::Full {
            snapshot_cursor()
        } else {
            None
        };
        self.frame = None;
        self.annotator.clear();
        self.selection_logical = None;
        self.resize_handle = None;
        self.resize_from = None;
        self.drawing = false;
        self.selection.cancel();
        self.scene.annotate = None;
        self.scene.backdrop = None;
        self.scene.aspect_label = None;
        if let Some(renderer) = self.renderer.as_mut() {
            renderer.set_backdrop(None);
            self.base_dirty = true;
        }
        self.request_capture();
    }

    /// 松手：裁剪 → 剪贴板 → 落 PNG → 收起窗口。
    /// 按选区裁剪并把标注烧进成品。`decorated` 决定是否套偏好里的圆角与阴影：
    /// 导出/拖拽要，贴图不要——贴图窗自己就是边框，再套一圈会多出厚灰边。
    /// 只裁底图，不合成标注；文档保存需要一份干净的底图。
    fn cropped_frame(&self, rect: Rect<Logical>) -> Option<Frame> {
        let frame = self.frame.as_ref()?;
        frame.crop(RectInPixels::new(
            rect.left() * self.scale,
            rect.top() * self.scale,
            rect.size.width * self.scale,
            rect.size.height * self.scale,
        ))
    }

    fn composed_frame(&self, rect: Rect<Logical>, decorated: bool) -> Option<Frame> {
        let cropped = self.cropped_frame(rect)?;
        let composed = if self.annotator.shapes().is_empty() {
            cropped
        } else {
            let shapes = self.annotator.shapes().to_vec();
            match fraqon_overlay::annotate::compose_export(
                &cropped,
                &shapes,
                self.scale as f32,
                self.scene.theme,
            ) {
                Some(composed) => composed,
                None => {
                    tracing::warn!("标注合成失败，回退到未标注版本");
                    cropped
                }
            }
        };
        if decorated {
            Some(self.decorate(composed))
        } else {
            Some(composed)
        }
    }

    /// 圆角 + 阴影。两者都关掉时原样返回，不多花一毫秒。
    fn decorate(&self, frame: Frame) -> Frame {
        let deco = fraqon_overlay::Decoration {
            radius: f32::from(self.settings.corner_radius),
            shadow: if self.settings.shadow {
                f32::from(self.settings.shadow_size)
            } else {
                0.0
            },
            shadow_rgb: self.settings.shadow_color.rgb(),
            scale: self.scale as f32,
        };
        if deco.is_identity() {
            return frame;
        }
        match fraqon_overlay::decorate(&frame, deco) {
            Some(decorated) => decorated,
            None => {
                tracing::warn!("成品装饰失败，回退到未装饰版本");
                frame
            }
        }
    }

    /// 点一下窗口：没选就加进来，已选就摘掉。
    fn toggle_multi(&mut self) {
        let rect = self.snap_rect.or_else(|| self.window_under_cursor());
        let Some(rect) = rect else {
            tracing::debug!("这里没有可选的窗口");
            return;
        };
        if let Some(pos) = self.multi.iter().position(|r| *r == rect) {
            self.multi.remove(pos);
            tracing::debug!("取消选中，剩 {} 个窗口", self.multi.len());
        } else if self.multi.len() >= 6 {
            tracing::info!("最多拼 6 个窗口，先按回车出图");
            return;
        } else {
            self.multi.push(rect);
            tracing::debug!("选中窗口，共 {} 个", self.multi.len());
        }
        self.scene.marks = self.multi.iter().map(|r| self.to_skia(*r)).collect();
        self.redraw();
    }

    /// 多窗口拼图：按选中顺序竖着排一列，窗口之间留 16 pt 透明缝。
    fn commit_multi(&mut self, event_loop: &ActiveEventLoop) {
        self.ensure_frame_pixels();
        let Some(frame) = self.composed_multi() else {
            tracing::warn!("多窗口拼图失败");
            self.end_capture();
            return;
        };
        tracing::info!(
            "多窗口出图：{} 个窗口拼成 {:.0}×{:.0} px",
            self.multi.len(),
            frame.size.width,
            frame.size.height
        );
        self.end_capture();
        if self.settings.sound {
            crate::output::play_capture_sound();
        }
        let preview = frame.clone();
        self.commit_frame(frame);
        self.show_result_preview(event_loop, preview);
    }

    fn composed_multi(&self) -> Option<Frame> {
        let frame = self.frame.as_ref()?;
        let scale = self.scale;
        let gap = (16.0 * scale).round() as usize;
        // 先把每块裁出来，再算画布：宽度取最宽的那块。
        let mut pieces = Vec::with_capacity(self.multi.len());
        for rect in &self.multi {
            let crop = frame.crop(RectInPixels::new(
                rect.origin.x * scale,
                rect.origin.y * scale,
                rect.size.width * scale,
                rect.size.height * scale,
            ))?;
            pieces.push(crop);
        }
        let width = pieces.iter().map(|f| f.size.width as usize).max()?;
        let height = pieces.iter().map(|f| f.size.height as usize).sum::<usize>()
            + gap * pieces.len().saturating_sub(1);
        let mut canvas = vec![0u8; width * height * 4];
        let mut top = 0;
        for piece in &pieces {
            let pw = piece.size.width as usize;
            let ph = piece.size.height as usize;
            for row in 0..ph {
                let src = &piece.rgba[row * pw * 4..(row + 1) * pw * 4];
                let dst = ((top + row) * width) * 4;
                canvas[dst..dst + pw * 4].copy_from_slice(src);
            }
            top += ph + gap;
        }
        Some(Frame {
            size: Size::new(width as f64, height as f64),
            scale,
            rgba: canvas.into(),
        })
    }

    /// 在工具条范围上叠一个透明小窗，只负责接点击。主覆盖层继续忽略
    /// 鼠标让滚轮穿透，这个点击窗却是正常的 key window，按钮和键盘都可用。
    fn create_long_click_window(&mut self, event_loop: &ActiveEventLoop) {
        let (vw, vh) = self.renderer.as_ref().map(|r| r.size()).unwrap_or((1, 1));
        let bar = fraqon_overlay::annotate::long_bar_rect(
            vw as f32,
            vh as f32,
            self.scene.selection,
            self.scale as f32,
        );
        let scale = self.scale as f64;
        let (ox, oy) = self.display_origin;
        let attrs = Window::default_attributes()
            .with_title("Fraqon Long Actions")
            .with_inner_size(LogicalSize::new(
                f64::from(bar.width()) / scale,
                f64::from(bar.height()) / scale,
            ))
            .with_position(LogicalPosition::new(
                (ox + f64::from(bar.left())) / scale,
                (oy + f64::from(bar.top())) / scale,
            ))
            .with_decorations(false)
            .with_resizable(false)
            .with_window_level(WindowLevel::AlwaysOnTop)
            .with_transparent(true)
            .with_visible(true);
        match event_loop.create_window(attrs) {
            Ok(window) => {
                window.set_cursor_hittest(true);
                // 主覆盖层窗口层级是 26；点击窗必须再高一层，否则虽然
                // 覆盖层忽略了鼠标，WindowServer 仍可能先命中它。
                use winit::raw_window_handle::{HasWindowHandle, RawWindowHandle};
                if let Ok(handle) = window.window_handle() {
                    if let RawWindowHandle::AppKit(handle) = handle.as_raw() {
                        let view =
                            unsafe { &*handle.ns_view.as_ptr().cast::<objc2_app_kit::NSView>() };
                        if let Some(ns) = view.window() {
                            // 只接点击，不画任何东西：窗口必须完全透明，
                            // 否则会在主覆盖层画好的小工具条上盖一块白底，
                            // 看起来就是工具条在闪、按钮消失。
                            ns.setOpaque(false);
                            ns.setBackgroundColor(Some(&objc2_app_kit::NSColor::clearColor()));
                            if let Some(content) = ns.contentView() {
                                content.setWantsLayer(true);
                                if let Some(layer) = content.layer() {
                                    layer.setOpaque(false);
                                    let clear =
                                        objc2_core_graphics::CGColor::new_srgb(0.0, 0.0, 0.0, 0.0);
                                    layer.setBackgroundColor(Some(&clear));
                                }
                            }
                            ns.setHasShadow(false);
                            ns.setLevel(27);
                            // winit 的 with_position 在无边框窗上会带进内容区
                            // 偏移（实测点击窗比画出来的工具条高 50pt），
                            // 按钮就点不中。这里直接按 AppKit 坐标校正：
                            // 目标左上角 = 显示器原点 + 工具条在窗口内的位置。
                            use objc2::MainThreadMarker;
                            if let Some(mtm) = MainThreadMarker::new() {
                                if let Some(screen) = objc2_app_kit::NSScreen::mainScreen(mtm) {
                                    let screen_h = screen.frame().size.height;
                                    let target_top = oy + f64::from(bar.top()) / scale;
                                    let target_left = ox + f64::from(bar.left()) / scale;
                                    let target_h = f64::from(bar.height()) / scale;
                                    ns.setFrameOrigin(objc2_core_foundation::CGPoint::new(
                                        target_left,
                                        screen_h - target_top - target_h,
                                    ));
                                    tracing::debug!(
                                        "长截图点击窗定位：left={target_left:.1} top={target_top:.1} h={target_h:.1} frame={:?}",
                                        ns.frame()
                                    );
                                }
                            }
                            // 工具条窗成为 key 才能一次点击生效；它只覆盖
                            // 工具条这一条，选区里的滚轮仍按光标所在窗口路由。
                            ns.makeKeyAndOrderFront(None);
                        }
                    }
                }
                self.long_click_window = Some(Arc::new(window));
            }
            Err(err) => tracing::warn!("长截图按钮窗创建失败：{err}"),
        }
    }

    /// 长截图期间窗口忽略鼠标命中，滚轮才能穿透；但鼠标一忽略，工具条
    /// 按钮和 Esc/Enter 就都收不到。这里用 AppKit 全局监听兜底，把所有
    /// 落在工具条上的点击、Esc/Enter 统一转成 AppEvent 回主线程处理。
    fn install_long_global_monitor(&mut self) {
        use objc2_app_kit::{NSEvent, NSEventMask, NSEventType};
        let proxy = self.proxy.clone();
        let block = block2::RcBlock::new(move |event: std::ptr::NonNull<NSEvent>| {
            let event = unsafe { event.as_ref() };
            let ty = event.r#type();
            if ty == NSEventType::LeftMouseDown {
                if let Some((x, y)) = global_cursor_points() {
                    let _ = proxy.send_event(AppEvent::LongGlobalClick(x, y));
                }
            } else if ty == NSEventType::KeyDown {
                let _ = proxy.send_event(AppEvent::LongGlobalKey(event.keyCode()));
            } else if ty == NSEventType::ScrollWheel {
                // 触控板给的是像素增量，鼠标滚轮给的是行增量；统一换成像素。
                let delta = event.scrollingDeltaY();
                let pixels = if event.hasPreciseScrollingDeltas() {
                    delta
                } else {
                    delta * 40.0
                };
                let _ = proxy.send_event(AppEvent::LongScroll(pixels as f32));
            }
        });
        self.long_monitor = NSEvent::addGlobalMonitorForEventsMatchingMask_handler(
            NSEventMask::LeftMouseDown | NSEventMask::KeyDown | NSEventMask::ScrollWheel,
            &block,
        );
    }

    fn remove_long_global_monitor(&mut self) {
        use objc2_app_kit::NSEvent;
        if let Some(token) = self.long_monitor.take() {
            unsafe { NSEvent::removeMonitor(&token) };
        }
    }

    /// 光标是否落在长截图小工具条上。
    fn long_cursor_on_bar(&self) -> bool {
        let Some(session) = self.long.as_ref() else {
            return false;
        };
        let Some((gx, gy)) = global_cursor_points() else {
            return false;
        };
        let (ox, oy) = self.display_origin;
        // long_bar_rect 用的是物理像素，系统光标是逻辑点，这里必须乘 scale。
        let scale = self.scale as f32;
        let x = (gx - ox) as f32 * scale;
        let y = (gy - oy) as f32 * scale;
        let (w, h) = self.renderer.as_ref().map(|r| r.size()).unwrap_or((1, 1));
        let sel = self.to_skia(session.rect);
        let bar =
            fraqon_overlay::annotate::long_bar_rect(w as f32, h as f32, sel, self.scale as f32);
        x >= bar.left() && x < bar.right() && y >= bar.top() && y < bar.bottom()
    }

    /// 框完选区后进入「框内手动滚动」长截图：覆盖层不收起，选区固定，
    /// 用户在框里滚鼠标滚轮，页面跟着滚，后台把每个新视口拼起来。
    fn begin_long_capture(&mut self, rect: Rect<Logical>, event_loop: &ActiveEventLoop) {
        if rect.is_empty() {
            self.end_capture();
            return;
        }
        // post_to_pid 的合成滚轮同样受辅助功能权限约束。
        let system = MacSystem::new();
        let ax_state = system.permission_state(Permission::Accessibility);
        if ax_state != PermissionState::Granted || !MacSystem::has_post_event_permission() {
            tracing::warn!("长截图需要辅助功能/事件投递权限，已打开系统设置");
            let _ = MacSystem::request_post_event_permission();
            notify(
                "Fraqon",
                "长截图需要「辅助功能」权限，请在系统设置中开启后重试",
            );
            let _ = std::process::Command::new("open")
                .arg(
                    "x-apple.systempreferences:com.apple.preference.security?Privacy_Accessibility",
                )
                .status();
            self.end_capture();
            return;
        }
        let (ox, oy) = self.display_origin;
        let center = Point::<Logical>::new(
            rect.origin.x + ox + rect.size.width / 2.0,
            rect.origin.y + oy + rect.size.height / 2.0,
        );
        let hit = crate::snap::window_hits(0)
            .into_iter()
            .find(|hit| hit.rect.contains(center));
        let pid = hit.as_ref().map(|hit| hit.pid);
        let window_id = hit.as_ref().map(|hit| hit.id);
        let window_rect = hit.as_ref().map(|hit| {
            fraqon_core::geometry::Rect::<fraqon_core::Global>::new(
                hit.rect.origin.x,
                hit.rect.origin.y,
                hit.rect.size.width,
                hit.rect.size.height,
            )
        });
        self.selection_logical = Some(rect);
        self.scene.selection = self.to_skia(rect);
        self.scene.cursor_kind = CursorKind::Crosshair;
        self.scene.show_toolbar = false;
        // 长截图阶段不能再走标注分支：renderer 只要 scene.annotate 是 Some
        // 就会先画普通工具栏并提前返回，长截图小工具条会被顶掉。
        self.scene.annotate = None;
        self.scene.hover = None;
        self.scene.snap = None;
        self.scene.magnifier = None;
        self.scene.long_capture = true;
        self.scene.long_height = (rect.size.height * self.scale).round() as usize;
        self.scene.long_hover = None;
        // 长截图态和标注态是两套完全不同的工具条。只改 scene 不够：
        // 底图/蒙版/补丁层若留着上一态的完整工具栏，鼠标一动补丁刷新，
        // 旧工具栏就会从下面透出来，看起来像「工具条自己切换」。
        self.base_dirty = true;
        self.scrim_dirty = true;
        self.patch_last = None;
        self.long = Some(LongCapture {
            rect,
            display: self.display_index,
            scale: self.scale,
            pid,
            window_id,
            window_rect,
            stitcher: None,
        });
        self.long_due = Some(Instant::now());
        self.scene.annotate_no_scrim_below_toolbar = false;
        self.long_hit_testing = true;
        self.long_busy = false;
        self.long_last_draw = None;
        self.long_last_scroll = None;
        self.long_mouse_was_down = false;
        self.long_passthrough_until = None;
        self.long_wheel_accum = 0.0;
        self.long_synth_until = None;
        // 选区必须是「干净的实时页面」：清掉冻结底图，透明洞里直接看到
        // 下面窗口在滚，而不是把抓到的帧再贴回来。抓帧只用于拼接成品。
        self.scene.backdrop = None;
        if let Some(renderer) = self.renderer.as_mut() {
            renderer.set_backdrop(None);
        }
        if let Some(window) = self.window.as_ref() {
            // 选区必须是原生滚动：覆盖层整块忽略鼠标，滚轮直接落到下面的
            // 目标窗口，手感和普通页面完全一致。工具条由独立点击窗接管，
            // Esc/Enter/滚轮节奏用 AppKit 全局监听兜底。
            window.set_cursor_hittest(false);
        }
        // 工具条单独一个透明点击窗：只覆盖工具条这一条，选区里的
        // 滚轮仍按光标所在窗口原生路由给页面；按钮点击由它直接接收。
        self.create_long_click_window(event_loop);
        self.install_long_global_monitor();
        tracing::info!(
            "手动长截图开始：{:.0}×{:.0}，目标 pid {:?}",
            rect.size.width,
            rect.size.height,
            pid
        );
        tracing::info!(
            "长截图初始化后 long={} longcap={} toolbar={}",
            self.long.is_some(),
            self.scene.long_capture,
            self.scene.show_toolbar
        );
        self.redraw();
    }

    /// 长截图期间不再把抓到的帧贴回底图：选区是透明洞，用户看到的是
    /// 下面窗口的实时页面。抓帧只服务拼接，避免 8fps 重绘导致闪烁。
    /// 手动长截图的一次抓帧结果：只拼、不自动再滚。
    fn handle_long_step(&mut self, event_loop: &ActiveEventLoop, result: Result<Frame, String>) {
        self.long_busy = false;
        let _ = event_loop;
        let Ok(frame) = result else {
            tracing::warn!("长截图抓帧失败：{:?}", result.err());
            // 失败也保持抓帧节奏，避免一次窗口切换就把整个会话停死。
            if self.long.is_some() {
                self.long_due = Some(Instant::now() + std::time::Duration::from_millis(160));
            }
            return;
        };
        let Some(session) = self.long.as_mut() else {
            return;
        };
        let w = frame.size.width.round() as usize;
        let h = frame.size.height.round() as usize;
        if w == 0 || h == 0 || frame.rgba.len() != w * h * 4 {
            tracing::warn!("长截图视口尺寸不自洽，丢弃");
            return;
        }
        let merge = match session.stitcher.as_mut() {
            Some(stitch) => stitch.push(w, h, &frame.rgba),
            None => {
                let mut fresh = fraqon_core::scroll::Stitcher::new(w, h, frame.rgba.to_vec());
                let first = fresh.push(w, h, &frame.rgba);
                session.stitcher = Some(fresh);
                first
            }
        };
        match merge {
            fraqon_core::scroll::Merge::Appended(rows) => {
                tracing::debug!("手动长截图拼上 {rows} 行");
            }
            fraqon_core::scroll::Merge::Duplicate => {
                tracing::debug!("手动长截图：这一帧没动");
            }
            fraqon_core::scroll::Merge::Mismatch => {
                tracing::debug!("手动长截图：这一帧接不上，保留原图继续");
            }
        }
        let height = session
            .stitcher
            .as_ref()
            .map(|stitch| stitch.height())
            .unwrap_or(h);
        self.scene.long_height = height;
        // 每次抓帧回来都重申长截图态，防止上一态残留的 annotate/toolbar 抢绘制。
        self.scene.annotate = None;
        self.scene.show_toolbar = false;
        self.scene.long_capture = true;
        // 只在真的拼上新内容时刷新工具条，且 200ms 内最多刷一次：
        // 8fps 无脑重绘透明补丁层会在滚动中闪。
        let now = Instant::now();
        let appended = matches!(merge, fraqon_core::scroll::Merge::Appended(_));
        if appended
            && self
                .long_last_draw
                .is_none_or(|at| now.duration_since(at) >= std::time::Duration::from_millis(200))
        {
            self.long_last_draw = Some(now);
            self.redraw();
        }
        // 只在滚动活跃时继续抓：用户停手后不再 8fps 空转，透明洞里的
        // 页面也就不需要跟着重绘，工具条不会闪。
        let now = Instant::now();
        let scrolling = self
            .long_last_scroll
            .is_some_and(|at| now.duration_since(at) < std::time::Duration::from_millis(320));
        self.long_due = scrolling.then(|| now + std::time::Duration::from_millis(110));
    }

    /// 长截图滚轮统一入口：只有落在选区里的滚动才驱动页面；
    /// 工具条/选区外的滚动不投给目标 App，避免误滚。winit 这个版本的
    /// 滚轮事件不带坐标，用 about_to_wait 每 16ms 同步进来的物理光标。
    fn long_wheel(&mut self, delta: MouseScrollDelta) {
        if self.long.is_none() {
            return;
        }
        let scale = self.scale as f32;
        let p = Point::<Logical>::new(
            f64::from(self.scene.cursor.0 / scale),
            f64::from(self.scene.cursor.1 / scale),
        );
        let inside = self.selection_logical.is_some_and(|rect| {
            p.x >= rect.left() && p.x < rect.right() && p.y >= rect.top() && p.y < rect.bottom()
        });
        tracing::debug!(
            "长截图滚轮：cursor=({:.0},{:.0}) p=({:.0},{:.0}) inside={inside} delta={delta:?}",
            self.scene.cursor.0,
            self.scene.cursor.1,
            p.x,
            p.y
        );
        if inside {
            let pixels = match delta {
                MouseScrollDelta::LineDelta(_, y) => y * 40.0,
                MouseScrollDelta::PixelDelta(pos) => pos.y as f32,
            };
            self.long_scroll_pixels(pixels);
        }
    }

    /// 滚轮：把用户滚动转给页面所属 App，过一小段时间再抓一帧稳定画面。
    fn long_scroll_pixels(&mut self, pixels: f32) {
        // 工具条点击窗是 key window 时，落在它上面的滚轮会进到这里；
        // 累积成整像素后定向投递给目标进程，保证和页面原生滚动一样连续。
        let Some(session) = self.long.as_ref() else {
            return;
        };
        let (ox, oy) = self.display_origin;
        let at = Point::<Global>::new(
            session.rect.origin.x + ox + session.rect.size.width / 2.0,
            session.rect.origin.y + oy + session.rect.size.height / 2.0,
        );
        if session.pid.is_none() {
            return;
        }
        // 触控板每帧只有几像素，攒到整像素再投，避免小数被 CGEvent
        // 的整数参数吞掉；大增量一次投递，页面跟手。
        self.long_wheel_frac += pixels;
        let now = Instant::now();
        let whole = self.long_wheel_frac.trunc();
        if whole.abs() >= 1.0 {
            self.long_wheel_frac -= whole;
            // CGEvent 的像素滚轮按物理像素计，触控板/系统给的是同一个
            // 物理量；不除 scale 的话，2x 屏页面会滚两倍，看起来又猛又跳。
            let step = (whole as f32 / self.scale as f32).round() as i32;
            // 单次最多 600px：一次几千像素会让 App 直接跳半页，拼接也
            // 容易找不到重叠。拆成多拍反而更接近原生滚动。
            let chunks = (step.abs() / 600).max(1);
            let chunk = step / chunks;
            // CGEventPostToPid 对 Safari 这类 App 的滚轮不生效（实测页面
            // 完全不动），必须走 HID 注入。注入前把主覆盖层临时设为忽略
            // 鼠标，事件才会命中下面的目标窗口；稍后在 about_to_wait 恢复，
            // 不影响按钮点击与后续真实滚轮。切 hittest 只影响事件路由，
            // 不触发重绘，因此不会造成工具条闪烁。
            for _ in 0..chunks {
                scroll_at_hid(at, chunk);
            }
        }
        self.long_last_scroll = Some(now);
        let due = now + std::time::Duration::from_millis(80);
        self.long_due = Some(self.long_due.map_or(due, |at| at.min(due)));
    }

    /// PageUp/PageDown：定向滚若干行，下一帧由 long_due 触发拼接。
    fn long_scroll_key(&mut self, lines: i32) {
        let Some(session) = self.long.as_ref() else {
            return;
        };
        let (ox, oy) = self.display_origin;
        let at = Point::<Global>::new(
            session.rect.origin.x + ox + session.rect.size.width / 2.0,
            session.rect.origin.y + oy + session.rect.size.height / 2.0,
        );
        if session.pid.is_none() {
            return;
        }
        scroll_at_hid_lines(at, lines);
        self.long_due = Some(Instant::now() + std::time::Duration::from_millis(140));
    }

    /// 小工具条的「自动滚轮 / ↓」：一次滚一屏的 80%，再抓一帧。
    fn long_scroll_step(&mut self) {
        let Some(session) = self.long.as_ref() else {
            return;
        };
        let (ox, oy) = self.display_origin;
        let pixels = session.rect.size.height * 0.8;
        let lines = ((pixels / 60.0).round() as i32).clamp(1, 12);
        let at = Point::<Global>::new(
            session.rect.origin.x + ox + session.rect.size.width / 2.0,
            session.rect.origin.y + oy + session.rect.size.height / 2.0,
        );
        if session.pid.is_none() {
            return;
        }
        scroll_at_hid_lines(at, -lines);
        self.long_due = Some(Instant::now() + std::time::Duration::from_millis(160));
    }

    /// ✓：把手动滚动拼出来的图交给普通截图同一条后处理链路，
    /// 自动保存、复制、贴图预览都按现有设置走。
    fn finish_long(&mut self, event_loop: &ActiveEventLoop) {
        tracing::info!("finish_long 被调用");
        self.scene.annotate_no_scrim_below_toolbar = true;
        let Some(session) = self.long.take() else {
            tracing::warn!("finish_long：没有长截图会话");
            return;
        };
        self.scene.long_capture = false;
        // 退出长截图后必须整层重画，否则补丁层里的小工具条会残留到标注态。
        self.base_dirty = true;
        self.scrim_dirty = true;
        self.patch_last = None;
        self.long_due = None;
        self.long_hit_testing = false;
        self.remove_long_global_monitor();
        if let Some(window) = self.window.as_ref() {
            window.set_cursor_hittest(true);
        }
        self.long_busy = false;
        self.remove_long_global_monitor();
        self.long_click_window = None;
        let frame = match session.stitcher {
            Some(stitch) => {
                let (w, h, rgba) = stitch.finish();
                Frame {
                    size: Size::new(w as f64, h as f64),
                    scale: session.scale,
                    rgba: rgba.into(),
                }
            }
            None => self
                .frame
                .as_ref()
                .and_then(|frame| {
                    frame.crop(RectInPixels::new(
                        session.rect.origin.x * session.scale,
                        session.rect.origin.y * session.scale,
                        session.rect.size.width * session.scale,
                        session.rect.size.height * session.scale,
                    ))
                })
                .unwrap_or_else(|| Frame {
                    size: Size::new(1.0, 1.0),
                    scale: session.scale,
                    rgba: vec![0; 4].into(),
                }),
        };
        // 确认后不直接落盘，而是进入普通截图的文档标注态：完整工具栏、
        // 可继续标注/复制/保存。长图可能远高于屏幕，按屏幕 72% 等比缩放。
        let screen_w = f64::from(self.size.width) / self.scale;
        let screen_h = f64::from(self.size.height) / self.scale;
        let fit_w = (screen_w * 0.80).max(320.0);
        let fit_h = (screen_h * 0.72).max(320.0);
        let display_scale = (frame.size.width / fit_w)
            .max(frame.size.height / fit_h)
            .max(frame.scale);
        let doc = crate::document::Document::new(
            display_scale,
            frame.size.width.round() as u32,
            frame.size.height.round() as u32,
            Vec::new(),
        );
        self.long = None;
        self.scene.long_capture = false;
        self.scene.long_height = 0;
        self.scene.backdrop = None;
        if let Some(renderer) = self.renderer.as_mut() {
            renderer.set_backdrop(None);
        }
        self.begin_document(event_loop, None, doc, frame);
    }

    /// 当前拼接结果的非消费快照：OCR / 下载都不该把会话提前吃掉。
    fn long_frame_snapshot(&self) -> Option<Frame> {
        let session = self.long.as_ref()?;
        if let Some(stitch) = session.stitcher.as_ref() {
            let (w, h, rgba) = stitch.snapshot();
            return Some(Frame {
                size: Size::new(w as f64, h as f64),
                scale: session.scale,
                rgba: rgba.into(),
            });
        }
        self.frame.as_ref().and_then(|frame| {
            frame.crop(RectInPixels::new(
                session.rect.origin.x * session.scale,
                session.rect.origin.y * session.scale,
                session.rect.size.width * session.scale,
                session.rect.size.height * session.scale,
            ))
        })
    }

    /// 收起长截图会话，但不结束整个截图流程。
    fn close_long_session(&mut self) {
        self.remove_long_global_monitor();
        self.long_click_window = None;
        self.long = None;
        self.long_due = None;
        self.long_hit_testing = false;
        if let Some(window) = self.window.as_ref() {
            window.set_cursor_hittest(true);
        }
        self.long_busy = false;
        self.scene.long_capture = false;
        self.scene.long_height = 0;
        self.scene.backdrop = None;
        if let Some(renderer) = self.renderer.as_mut() {
            renderer.set_backdrop(None);
        }
    }

    /// 工具条 OCR：直接把当前长图送进现有文字识别链路。
    fn ocr_long(&mut self, _event_loop: &ActiveEventLoop) {
        tracing::info!("长截图 OCR 被调用");
        let Some(frame) = self.long_frame_snapshot() else {
            tracing::warn!("长截图 OCR：没有可用画面");
            return;
        };
        self.close_long_session();
        self.finish_text(frame, PostProcess::Ocr);
    }

    /// 工具条下载：立即按当前保存设置落盘，不进入编辑态。
    fn save_long(&mut self) {
        tracing::info!("长截图下载被调用");
        let Some(frame) = self.long_frame_snapshot() else {
            tracing::warn!("长截图下载：没有可用画面");
            return;
        };
        self.close_long_session();
        let settings = self.settings.clone();
        std::thread::spawn(move || {
            match crate::output::encode(&frame, settings.format, settings.quality) {
                Ok(bytes) => match crate::output::save(&bytes, &settings) {
                    Ok(saved) => {
                        tracing::info!("长截图已保存 {}", saved.path.display());
                        notify(
                            "Fraqon",
                            &format!("长截图已保存到 {}", saved.path.display()),
                        );
                    }
                    Err(err) => tracing::warn!("长截图落盘失败：{err}"),
                },
                Err(err) => tracing::error!("长截图编码失败：{err}"),
            }
        });
        self.end_capture();
    }

    fn cancel_long(&mut self) {
        tracing::info!("cancel_long 被调用");
        self.remove_long_global_monitor();
        self.long_click_window = None;
        self.long = None;
        self.long_due = None;
        self.long_hit_testing = false;
        if let Some(window) = self.window.as_ref() {
            window.set_cursor_hittest(true);
        }
        self.long_busy = false;
        self.scene.long_capture = false;
        self.base_dirty = true;
        self.scrim_dirty = true;
        self.patch_last = None;
        self.end_capture();
    }

    /// 框完选区后切进长截图：覆盖层先收起，后台一边滚一边抓。
    ///
    /// 滚动靠合成滚轮事件打给光标所在的应用窗口，所以覆盖层必须先隐藏，
    /// 否则滚轮全被自己的窗口吃掉。
    fn start_long(&mut self, rect: Rect<Logical>) {
        // 拼接全程都在裁整屏像素，开始前先补到位。
        self.ensure_frame_pixels();
        // 长截图靠合成滚轮事件驱动页面滚动，macOS 要求进程有「辅助功能」权限。
        // 没有权限时先明确引导，不能静默输出一张只有首屏的短图。
        let system = MacSystem::new();
        let ax_state = system.permission_state(Permission::Accessibility);
        let post_ok = MacSystem::has_post_event_permission();
        if ax_state != PermissionState::Granted || !post_ok {
            tracing::warn!("长截图需要辅助功能/事件投递权限，已打开系统设置");
            let _ = MacSystem::request_post_event_permission();
            notify(
                "Fraqon",
                "长截图需要「辅助功能」权限，请在系统设置中开启后重试",
            );
            let _ = std::process::Command::new("open")
                .arg(
                    "x-apple.systempreferences:com.apple.preference.security?Privacy_Accessibility",
                )
                .status();
            self.end_capture();
            return;
        }
        let Some(capture) = self.capture.clone() else {
            tracing::warn!("长截图需要抓帧后端，先退回普通截图");
            self.end_capture();
            return;
        };
        let (ox, oy) = self.display_origin;
        let global = Rect::<Global>::new(
            rect.origin.x + ox,
            rect.origin.y + oy,
            rect.size.width,
            rect.size.height,
        );
        // 抓帧接口要的是「这块屏自己的逻辑坐标」，覆盖层窗口和屏幕同尺寸，
        // 选区坐标直接就能当 roi 用。
        let roi = Rect::<DisplaySpace>::new(
            rect.origin.x,
            rect.origin.y,
            rect.size.width,
            rect.size.height,
        );
        if let Some(window) = self.window.as_ref() {
            window.set_visible(false);
        }
        // 滚动事件打在选区中心，指针待在那儿页面才会跟着滚。
        let at = Point::<Global>::new(
            global.origin.x + global.size.width / 2.0,
            global.origin.y + global.size.height / 2.0,
        );
        // 覆盖层隐藏后，前台仍是 Fraqon 自己；HID 滚轮事件可能被当前 App
        // 吃掉，页面根本不滚。按选区中心找到所属进程，把滚轮定向投递给它。
        let pid = crate::snap::window_hits(0)
            .into_iter()
            .find(|hit| hit.rect.contains(Point::<Logical>::new(at.x, at.y)))
            .map(|hit| hit.pid);
        if let Some(pid) = pid {
            // 覆盖层隐藏后焦点还在 Fraqon 自己身上。先把它还给页面所属 App，
            // 否则滚轮发给前台窗口，页面不会动。等 350 ms 让系统完成切换。
            Self::reactivate_app(pid);
            std::thread::sleep(Duration::from_millis(350));
        }
        let proxy = self.proxy.clone();
        let display = self.display_index;
        let scale = self.scale;
        tracing::info!(
            "长截图开工：{:.0}×{:.0} pt，逐帧滚动抓取（pid {:?}）",
            rect.size.width,
            rect.size.height,
            pid
        );
        std::thread::spawn(move || {
            let result = run_long(capture, display, roi, scale, at);
            let _ = proxy.send_event(AppEvent::LongDone(result));
        });
    }

    /// 长图拼完：出成品、再把整张图缩到屏内钉出来，长图本身不用滚也能看个大概。
    fn handle_long_done(&mut self, event_loop: &ActiveEventLoop, result: Result<Frame, String>) {
        match result {
            Ok(frame) => {
                tracing::info!(
                    "长图完成：{:.0}×{:.0} px",
                    frame.size.width,
                    frame.size.height
                );
                self.end_capture();
                if self.settings.sound {
                    crate::output::play_capture_sound();
                }
                let preview = frame.clone();
                self.commit_frame(frame);
                self.show_result_preview(event_loop, preview);
            }
            Err(err) => {
                tracing::warn!("长截图中断：{err}");
                self.end_capture();
            }
        }
    }

    /// 长图预览：按屏高 60% 等比缩小后钉在屏幕中间。缩放走 `frame.scale`，
    /// 贴图窗拿到的是「像素 / 该比例」，窗口尺寸自然跟着变。
    fn show_result_preview(&mut self, event_loop: &ActiveEventLoop, mut frame: Frame) {
        let vh = f64::from(self.size.height) / self.scale;
        let vw = f64::from(self.size.width) / self.scale;
        let natural = frame.size.height / frame.scale;
        let target = vh * 0.6;
        if natural > target {
            frame.scale *= natural / target;
        }
        let w = frame.size.width / frame.scale;
        let h = frame.size.height / frame.scale;
        // 缩完只剩一条细窄的竖条就没有预览的意义了，长图已经进了剪贴板和文件。
        if w < 110.0 {
            tracing::info!("长图太细长（{w:.0}×{h:.0} pt），跳过钉预览");
            return;
        }
        let origin = Point::new(((vw - w) / 2.0).max(0.0), ((vh - h) / 2.0).max(0.0));
        let options = self.pin_options();
        match crate::pins::PinWindow::new(event_loop, frame, origin, options) {
            Some(pin) => {
                tracing::info!(
                    "长图预览 {w:.0}×{h:.0} pt @ ({:.0}, {:.0})",
                    origin.x,
                    origin.y
                );
                self.pins.push(pin);
                self.pins_hidden = false;
            }
            None => tracing::error!("长图预览建窗失败"),
        }
    }

    /// 「钉住」：把成品钉成一张置顶贴图，覆盖层随即收起。
    ///
    /// 贴图窗位置取剪贴区域的屏幕坐标，所以钉住的图和原来的画面完全重合，
    /// 用户不会看到它「跳」到别处。
    fn pin_capture(&mut self, event_loop: &ActiveEventLoop) {
        self.ensure_frame_pixels();
        let Some(rect) = self.selection_logical else {
            return;
        };
        self.finish_typing();
        let Some(frame) = self.composed_frame(rect, false) else {
            tracing::warn!("没有可用帧，钉住取消");
            return;
        };
        // 覆盖层左上角（物理像素→逻辑点）+ 选区偏移 = 贴图窗该出现的位置。
        let origin = match self
            .window
            .as_ref()
            .and_then(|window| window.outer_position().ok())
        {
            Some(pos) => Point::new(
                f64::from(pos.x) / self.scale + rect.left(),
                f64::from(pos.y) / self.scale + rect.top(),
            ),
            None => Point::new(rect.left(), rect.top()),
        };
        self.end_capture();
        let start = std::time::Instant::now();
        let options = self.pin_options();
        match crate::pins::PinWindow::new(event_loop, frame, origin, options) {
            Some(pin) => {
                let ms = start.elapsed().as_secs_f64() * 1e3;
                tracing::info!(
                    "已钉住 {:.0}×{:.0} pt @ ({:.0}, {:.0}) 建窗 {ms:.1} ms",
                    rect.size.width,
                    rect.size.height,
                    origin.x,
                    origin.y
                );
                self.pins.push(pin);
            }
            None => tracing::error!("贴图窗创建失败"),
        }
    }

    /// 当前偏好决定的贴图窗初始外观。
    fn pin_options(&self) -> crate::pins::PinOptions {
        crate::pins::PinOptions {
            buttons: self.settings.pin_buttons,
            double_click: self.settings.pin_double_click,
            single_space: self.settings.pin_single_space,
            corner: f64::from(self.settings.pin_corner) as f32,
            opacity: f64::from(self.settings.pin_alpha) as f32 / 100.0,
            material: self.settings.material,
        }
    }

    /// ⌥S：剪贴板里的图直接钉在光标处。取不到图就什么都不做（不弹窗打扰）。
    fn pin_from_clipboard(&mut self, event_loop: &ActiveEventLoop) {
        let frame = match crate::output::read_clipboard_image() {
            Ok(frame) => frame,
            Err(err) => {
                tracing::info!("贴图跳过：{err}");
                return;
            }
        };
        let (x, y) = crate::output::cursor_position();
        let origin = self.pin_cascade_origin(Point::new(x, y));
        let options = self.pin_options();
        match crate::pins::PinWindow::new(event_loop, frame, origin, options) {
            Some(pin) => {
                tracing::info!("剪贴板贴图 @ ({x:.0}, {y:.0})");
                self.pins.push(pin);
                self.pins_hidden = false;
            }
            None => tracing::error!("剪贴板贴图建窗失败"),
        }
    }

    /// 新贴图的落点：和已有贴图重合时往右下错开一点。
    ///
    /// 连按 ⌥S 时新贴图会正压着上一张，屏幕上看不出多了一张，接着关掉一张
    /// 又露出下面那张——很像「贴图关了又回来」。错开一格就一目了然了。
    fn pin_cascade_origin(
        &self,
        mut origin: Point<fraqon_pin::Logical>,
    ) -> Point<fraqon_pin::Logical> {
        const STEP: f64 = 24.0;
        const MIN_GAP: f64 = 8.0;
        // 最多错开 6 次；再重就认了，反正总有地方落。
        for _ in 0..6 {
            let clash = self.pins.iter().any(|pin| {
                let o = pin.state.origin();
                (o.x - origin.x).abs() < MIN_GAP && (o.y - origin.y).abs() < MIN_GAP
            });
            if !clash {
                break;
            }
            origin = Point::new(origin.x + STEP, origin.y + STEP);
        }
        origin
    }

    /// ⌥H：全部贴图一起藏起来 / 一起露出来。
    fn toggle_pins(&mut self) {
        if self.pins.is_empty() {
            tracing::info!("没有贴图可切换");
            return;
        }
        let hide = !self.pins_hidden;
        for pin in &self.pins {
            pin.window.set_visible(!hide);
        }
        self.pins_hidden = hide;
        tracing::info!(
            "贴图已{}（{} 张）",
            if hide { "隐藏" } else { "显示" },
            self.pins.len()
        );
    }

    /// OCR / 翻译：把成品编码成 PNG，丢给 Swift 小工具取字，再把文本塞进剪贴板。
    fn finish_text(&mut self, frame: Frame, post: PostProcess) {
        let title = if post == PostProcess::Translate {
            "翻译窗口"
        } else {
            "OCR 窗口"
        };
        let (continuous, fixed) = if post == PostProcess::Ocr {
            let rect = self
                .selection_logical
                .unwrap_or(Rect::new(0.0, 0.0, 0.0, 0.0));
            let viewport = (
                f64::from(self.size.width) / self.scale,
                f64::from(self.size.height) / self.scale,
            );
            let session = self.ocr_session.get_or_insert(OcrSession {
                rect,
                display_origin: self.display_origin,
                display_size: viewport,
                continuous: false,
                fixed: false,
            });
            session.rect = rect;
            session.display_origin = self.display_origin;
            session.display_size = viewport;
            (session.continuous, session.fixed)
        } else {
            (false, false)
        };
        // 一次只跑一单，排队上限防止连续按热键把内存和磁盘堆满。
        if self.ocr_busy && self.ocr_queue.len() >= 6 {
            tracing::info!("文字识别排队已满（6 单），本次触发忽略");
            notify("Fraqon", "识别队列已满，等前面的结果出来再试");
            self.end_capture();
            return;
        }
        let seq = TEXT_JOB_SEQ.fetch_add(1, Ordering::Relaxed);
        let path =
            std::env::temp_dir().join(format!("fraqon-text-{}-{seq}.png", std::process::id()));
        let Ok(bytes) = crate::output::encode(&frame, SaveFormat::Png, self.settings.quality)
        else {
            tracing::error!("OCR 前编码 PNG 失败");
            self.end_capture();
            return;
        };
        if let Err(err) = std::fs::write(&path, &bytes) {
            tracing::error!("OCR 临时图写盘失败：{err}");
            self.end_capture();
            return;
        }
        let job = OcrJob {
            path,
            title,
            post,
            continuous,
            fixed,
            options: TextOptions {
                join_lines: self.settings.ocr_join_lines,
                tidy_punct: self.settings.ocr_tidy_punct,
                qr: self.settings.ocr_qr,
                target: self.settings.translate_target,
            },
            generation: self.text_generation,
        };
        if self.ocr_busy {
            tracing::info!("文字识别排队：前面还有 {} 单", self.ocr_queue.len() + 1);
            self.ocr_queue.push_back(job);
        } else {
            self.ocr_busy = true;
            Self::run_text_job(self.proxy.clone(), self.ocr_cancel.clone(), job);
        }
        self.end_capture();
    }

    /// 统一的入队口：正忙就排队，空闲就立刻起后台线程。
    /// 返回 true 表示这一单立刻开跑；false 表示已排队。
    fn enqueue_text_job(&mut self, job: OcrJob) -> bool {
        if self.ocr_busy {
            tracing::info!("文字识别排队：前面还有 {} 单", self.ocr_queue.len() + 1);
            self.ocr_queue.push_back(job);
            false
        } else {
            self.ocr_busy = true;
            Self::run_text_job(self.proxy.clone(), self.ocr_cancel.clone(), job);
            true
        }
    }

    /// 自动化验收：直接把一张现成图片丢进 OCR 队列，跳过抓屏和框选。
    /// 只给 `FRAQON_OCR_FILE` 用，正常交互不会走到这里。
    fn dev_text_file(&mut self, source: std::path::PathBuf, post: PostProcess) {
        let title = if post == PostProcess::Translate {
            "翻译窗口"
        } else {
            "OCR 窗口"
        };
        // 后台任务结束会删临时图；验收钩子不能把用户给的样本也删掉，先拷一份。
        let copy = std::env::temp_dir().join(format!(
            "fraqon-dev-{}-{}.png",
            std::process::id(),
            TEXT_JOB_SEQ.fetch_add(1, Ordering::Relaxed)
        ));
        if let Err(err) = std::fs::copy(&source, &copy) {
            tracing::error!("验收样本复制失败：{err}");
            notify("Fraqon", "验收样本读不到");
            return;
        }
        let path = copy;
        let _ = self.enqueue_text_job(OcrJob {
            path,
            title,
            post,
            continuous: false,
            fixed: false,
            options: TextOptions {
                join_lines: self.settings.ocr_join_lines,
                tidy_punct: self.settings.ocr_tidy_punct,
                qr: self.settings.ocr_qr,
                target: self.settings.translate_target,
            },
            generation: self.text_generation,
        });
    }

    /// 当前这单结束后再取下一单。队列严格按触发顺序执行。
    fn start_next_text_job(&mut self) {
        if self.ocr_busy {
            return;
        }
        let Some(job) = self.ocr_queue.pop_front() else {
            return;
        };
        self.ocr_busy = true;
        tracing::info!("文字识别队列：开始下一单，还剩 {} 单", self.ocr_queue.len());
        Self::run_text_job(self.proxy.clone(), self.ocr_cancel.clone(), job);
    }

    /// 关掉结果窗：停掉当前这一单，并清空排队任务。
    ///
    /// 用户关窗就是结束这次 OCR；继续把排队任务跑完再自动重开窗会打断用户。
    /// 排队任务的临时图也一并删掉，避免堆在 /tmp。
    fn cancel_text_jobs(&mut self, reason: &str) {
        let running = self.ocr_busy;
        let pending = self.ocr_queue.len();
        if running {
            self.ocr_cancel.store(true, Ordering::Relaxed);
        }
        for job in self.ocr_queue.drain(..) {
            let _ = std::fs::remove_file(&job.path);
        }
        self.text_generation = self.text_generation.wrapping_add(1);
        tracing::info!("关闭结果窗（{reason}）：停止当前 {running} 单，丢弃排队 {pending} 单");
    }

    fn run_text_job(proxy: EventLoopProxy<AppEvent>, cancel: Arc<AtomicBool>, job: OcrJob) {
        let OcrJob {
            path,
            title,
            post,
            continuous,
            fixed,
            options,
            generation,
        } = job;
        std::thread::spawn(move || {
            tracing::info!(
                "文字任务选项：拼行={} 整理标点={} 二维码={} 目标={}",
                options.join_lines,
                options.tidy_punct,
                options.qr,
                options.target.identifier()
            );
            let path_arg = path.to_string_lossy().to_string();
            let mut ocr_args: Vec<&str> = Vec::with_capacity(2);
            if options.qr {
                ocr_args.push("--qr");
            }
            ocr_args.push(path_arg.as_str());
            let raw =
                match run_tool_limited("fraqon-ocr", &ocr_args, Duration::from_secs(30), &cancel) {
                    Ok(text) if !text.trim().is_empty() => text,
                    Ok(_) => {
                        notify("Fraqon", "没认出文字或二维码");
                        let _ = proxy.send_event(AppEvent::TextFinished);
                        let _ = std::fs::remove_file(&path);
                        return;
                    }
                    Err(err) if err == "已取消" => {
                        tracing::info!("OCR 已取消");
                        let _ = proxy.send_event(AppEvent::TextFinished);
                        let _ = std::fs::remove_file(&path);
                        return;
                    }
                    Err(err) => {
                        tracing::error!("OCR 失败：{err}");
                        if err.contains("超时") {
                            notify("Fraqon", "OCR 超时，已取消");
                        } else {
                            notify("Fraqon", "OCR 失败，看日志");
                        }
                        let _ = proxy.send_event(AppEvent::TextFinished);
                        let _ = std::fs::remove_file(&path);
                        return;
                    }
                };
            if cancel.load(Ordering::Relaxed) {
                tracing::info!("文字识别结果已取消，丢弃");
                let _ = proxy.send_event(AppEvent::TextFinished);
                let _ = std::fs::remove_file(&path);
                return;
            }

            let (text, qr) = fraqon_core::text::split_qr_output(&raw);
            let cleaned =
                fraqon_core::text::finish_ocr(&text, options.join_lines, options.tidy_punct);
            if cleaned.is_empty() && qr.is_empty() {
                notify("Fraqon", "没认出文字或二维码");
                let _ = proxy.send_event(AppEvent::TextFinished);
                let _ = std::fs::remove_file(&path);
                return;
            }

            let mut body = match post {
                PostProcess::Translate if !cleaned.is_empty() => {
                    tracing::info!(
                        "翻译目标语言：{} ({})",
                        options.target.identifier(),
                        options.target.label()
                    );
                    match run_tool_limited(
                        "fraqon-tr",
                        &[cleaned.as_str(), options.target.identifier()],
                        Duration::from_secs(15),
                        &cancel,
                    ) {
                        Ok(out) if !out.trim().is_empty() => out.trim().to_owned(),
                        Ok(_) => cleaned.clone(),
                        Err(err) if err == "已取消" => {
                            tracing::info!("翻译已取消");
                            let _ = proxy.send_event(AppEvent::TextFinished);
                            let _ = std::fs::remove_file(&path);
                            return;
                        }
                        Err(err) => {
                            tracing::warn!("翻译失败：{err}");
                            notify(
                                "Fraqon",
                                &format!(
                                    "翻译语言包没装（目标：{}）：系统设置 → 通用 → 语言与地区",
                                    options.target.label()
                                ),
                            );
                            cleaned.clone()
                        }
                    }
                }
                _ => cleaned,
            };
            if !qr.is_empty() {
                if !body.is_empty() {
                    body.push_str("\n\n二维码：\n");
                } else {
                    body.push_str("二维码：\n");
                }
                body.push_str(&qr.join("\n"));
            }

            if cancel.load(Ordering::Relaxed) {
                tracing::info!("文字识别结果已取消，丢弃");
                let _ = proxy.send_event(AppEvent::TextFinished);
                let _ = std::fs::remove_file(&path);
                return;
            }
            let body = body.trim().to_owned();
            match copy_text(&body) {
                Ok(()) => {
                    tracing::info!("已复制 {} 字到剪贴板", body.chars().count());
                }
                Err(err) => tracing::error!("写剪贴板失败：{err}"),
            }
            // OCR 出来的字进全文索引；翻译结果不进，免得中英两份抢命中。
            if post == PostProcess::Ocr {
                let _ = proxy.send_event(AppEvent::IndexText(body.clone()));
            }
            // append 不在这里定：结果到达主线程时再按「窗口是否还开着」判断，
            // 排队中的第二单才能正确追加到第一单结果后面。
            let _ = proxy.send_event(AppEvent::TextResult {
                title,
                body,
                continuous,
                fixed,
                generation,
            });
            // 成功失败都要通知主线程收尾，否则队列会永远卡在 ocr_busy。
            let _ = proxy.send_event(AppEvent::TextFinished);
            let _ = std::fs::remove_file(&path);
        });
    }

    /// 录屏开 / 关。用系统的 `screencapture -v`：拿到的是标准 .mov，
    /// 停的时候给它 SIGINT，它自己会把文件收尾。
    /// 录屏开 / 关。`region` 是全局逻辑点 `(x, y, w, h)`；`None` 录整屏。
    fn toggle_recording(&mut self, region: Option<(f64, f64, f64, f64)>) {
        if self.recorder.is_some() {
            self.stop_recording();
            return;
        }
        let format = self.settings.record_format;
        let dir = dirs_recordings("Movies");
        if let Err(err) = std::fs::create_dir_all(&dir) {
            tracing::error!("建录屏目录失败：{err}");
            return;
        }
        let out = dir.join(format!("fraqon-{}.{}", stamp(), format.extension()));
        let mic = format.has_audio() && self.settings.record_mic;
        let system_audio = format.has_audio() && self.settings.record_system_audio;
        // GIF 转码固定 12 fps 抽帧，录 60 只会把中间文件吹大，这里按格式封顶。
        let fps = self.settings.record_fps.clamp(5, 60).min(format.max_fps());
        let scale = match self.settings.record_scale {
            50 | 75 => self.settings.record_scale,
            _ => 100,
        };
        // 动图三种都先录成 MP4，停了再抽帧转码。
        let anim_temp = format
            .is_animated()
            .then(|| dir.join(format!("fraqon-{}.mp4", stamp())));

        // 优先走 SCK helper：它是唯一能内录系统声音的路子；screencapture 只留作兜底。
        if let Some(bin) = tool_path("fraqon-cap") {
            let target = anim_temp.as_ref().unwrap_or(&out);
            let mut command = std::process::Command::new(bin);
            command.arg("--out").arg(target);
            if let Some((x, y, w, h)) = region {
                command
                    .arg("--x")
                    .arg(format!("{:.1}", x))
                    .arg("--y")
                    .arg(format!("{:.1}", y))
                    .arg("--w")
                    .arg(format!("{:.1}", w.max(1.0)))
                    .arg("--h")
                    .arg(format!("{:.1}", h.max(1.0)));
            }
            command.arg("--fps").arg(fps.to_string());
            command.arg("--scale").arg(scale.to_string());
            command
                .arg("--system-audio")
                .arg(if system_audio { "1" } else { "0" });
            command.arg("--mic").arg(if mic { "1" } else { "0" });
            let stop_file = std::path::PathBuf::from(format!("{}.stop", target.display()));
            let pause_file = std::path::PathBuf::from(format!("{}.pause", target.display()));
            let _ = std::fs::remove_file(&stop_file);
            let _ = std::fs::remove_file(&pause_file);
            match command
                .stdout(std::process::Stdio::null())
                .stderr(std::process::Stdio::inherit())
                .spawn()
            {
                Ok(child) => {
                    tracing::info!(
                        "录屏开始：{}（{}，格式 {}，{fps} fps，{scale}%，系统声 {}，麦克风 {}）",
                        out.display(),
                        if region.is_some() { "选区" } else { "整屏" },
                        format.label(),
                        if system_audio { "开" } else { "关" },
                        if mic { "开" } else { "关" },
                    );
                    // 录屏开始/结束不再走 osascript 通知：那会每次都拉起
                    // 「脚本工具」，在活动监视器/权限提示里很突兀。菜单栏的
                    // 录制指示圆点和录完的右下角预览已经足够反馈。
                    let _ = (format.label(), system_audio, mic);
                    let (cam_child, cam_stop) = self.spawn_cam_helper(region, &out);
                    self.recorder = Some(Recording {
                        child,
                        stop_file: Some(stop_file),
                        out,
                        temp: anim_temp,
                        pause_file: Some(pause_file),
                        cam_child,
                        cam_stop,
                        paused: false,
                    });
                    self.set_recording_indicator(true);
                }
                Err(err) => tracing::error!("启动录屏失败：{err}"),
            }
            return;
        }

        // 兜底：没有 helper 时回到 screencapture，只支持 MOV。
        let path = dir.join(format!("fraqon-{}.mov", stamp()));
        let mut command = std::process::Command::new("screencapture");
        command.arg("-v");
        if let Some((x, y, w, h)) = region {
            command.arg(format!(
                "-R{},{},{},{}",
                x.round() as i64,
                y.round() as i64,
                w.round().max(1.0) as i64,
                h.round().max(1.0) as i64
            ));
        }
        if self.settings.record_mic {
            command.arg("-g");
        }
        command.arg(&path);
        match command.spawn() {
            Ok(child) => {
                tracing::info!("录屏开始（screencapture 兜底）：{}", path.display());
                self.recorder = Some(Recording {
                    child,
                    stop_file: None,
                    out: path,
                    temp: None,
                    pause_file: None,
                    cam_child: None,
                    cam_stop: None,
                    paused: false,
                });
                self.set_recording_indicator(true);
            }
            Err(err) => tracing::error!("启动录屏失败：{err}"),
        }
    }

    /// 录屏增强 helper：摄像头浮窗 + 点击涟漪。起不来就只损失这两项，
    /// 录屏本身照常继续。
    fn spawn_cam_helper(
        &self,
        region: Option<(f64, f64, f64, f64)>,
        out: &std::path::Path,
    ) -> (Option<std::process::Child>, Option<std::path::PathBuf>) {
        if !self.settings.record_camera && !self.settings.record_clicks {
            return (None, None);
        }
        let Some(bin) = tool_path("fraqon-cam") else {
            tracing::warn!("找不到 fraqon-cam，摄像头 / 点击高亮不可用");
            return (None, None);
        };
        let stop = std::path::PathBuf::from(format!("{}.cam.stop", out.display()));
        let _ = std::fs::remove_file(&stop);
        let mut command = std::process::Command::new(bin);
        command
            .arg("--stop")
            .arg(&stop)
            .arg("--camera")
            .arg(if self.settings.record_camera {
                "1"
            } else {
                "0"
            })
            .arg("--clicks")
            .arg(if self.settings.record_clicks {
                "1"
            } else {
                "0"
            });
        if let Some((x, y, w, h)) = region {
            command
                .arg("--x")
                .arg(format!("{x:.1}"))
                .arg("--y")
                .arg(format!("{y:.1}"))
                .arg("--w")
                .arg(format!("{w:.1}"))
                .arg("--h")
                .arg(format!("{h:.1}"));
        }
        match command
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::inherit())
            .spawn()
        {
            Ok(child) => {
                tracing::info!(
                    "录屏增强：摄像头 {}，点击高亮 {}",
                    if self.settings.record_camera {
                        "开"
                    } else {
                        "关"
                    },
                    if self.settings.record_clicks {
                        "开"
                    } else {
                        "关"
                    },
                );
                (Some(child), Some(stop))
            }
            Err(err) => {
                tracing::warn!("启动摄像头 / 点击高亮 helper 失败：{err}");
                (None, None)
            }
        }
    }

    /// 暂停 / 继续当前录屏。暂停期间不写帧，恢复时 helper 把空洞从时间轴剪掉。
    fn toggle_record_pause(&mut self) {
        let Some(recording) = self.recorder.as_mut() else {
            notify("Fraqon", "当前没有正在录制的录屏");
            return;
        };
        let Some(path) = recording.pause_file.clone() else {
            notify("Fraqon", "当前录屏后端不支持暂停");
            return;
        };
        let paused = !recording.paused;
        if paused {
            if let Err(err) = std::fs::write(&path, b"pause") {
                tracing::warn!("暂停哨兵写入失败：{err}");
                notify("Fraqon", "暂停失败，请重试");
                return;
            }
        } else {
            let _ = std::fs::remove_file(&path);
        }
        recording.paused = paused;
        tracing::info!("录屏{}", if paused { "已暂停" } else { "已继续" });
        self.set_recording_indicator(true);
    }

    /// 停录：等 helper 自己收尾，GIF 再跑一次转码。
    fn stop_recording(&mut self) {
        let Some(mut recording) = self.recorder.take() else {
            return;
        };
        self.set_recording_indicator(false);
        if let Some(pause) = &recording.pause_file {
            let _ = std::fs::remove_file(pause);
        }
        // 先让摄像头/点击 helper 收窗，免得录屏最后一帧还留着浮窗。
        if let Some(stop) = &recording.cam_stop {
            let _ = std::fs::write(stop, b"stop");
        }
        if let Some(mut cam) = recording.cam_child.take() {
            for _ in 0..40 {
                if matches!(cam.try_wait(), Ok(Some(_))) {
                    break;
                }
                std::thread::sleep(std::time::Duration::from_millis(25));
            }
            if !matches!(cam.try_wait(), Ok(Some(_))) {
                let _ = cam.kill();
                let _ = cam.wait();
            }
        }
        if let Some(stop) = &recording.cam_stop {
            let _ = std::fs::remove_file(stop);
        }
        match &recording.stop_file {
            Some(path) => {
                let _ = std::fs::write(path, b"stop");
            }
            None => {
                // screencapture 只认 SIGINT：SIGKILL 会让 mov 收不了尾。
                let _ = std::process::Command::new("kill")
                    .arg("-INT")
                    .arg(recording.child.id().to_string())
                    .status();
            }
        }
        // 转码前必须等中间文件写完；最多等 3 秒，超时就硬杀。
        let mut exited = false;
        for _ in 0..300 {
            if matches!(recording.child.try_wait(), Ok(Some(_))) {
                exited = true;
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(50));
        }
        if !exited {
            let _ = recording.child.kill();
            let _ = recording.child.wait();
            tracing::warn!(
                "录屏 helper 超时未退出，已强杀：{}",
                recording.out.display()
            );
        }
        if let Some(stop) = &recording.stop_file {
            let _ = std::fs::remove_file(stop);
        }
        if let Some(temp) = recording.temp.take() {
            let quality = self.settings.quality.to_string();
            let args = [
                temp.to_string_lossy().into_owned(),
                recording.out.to_string_lossy().into_owned(),
                "--quality".to_owned(),
                quality,
            ];
            match run_tool(
                "fraqon-anim",
                &args.iter().map(String::as_str).collect::<Vec<_>>(),
            ) {
                Ok(text) => {
                    tracing::info!("动图转码完成：{} {}", recording.out.display(), text.trim());
                    let _ = std::fs::remove_file(&temp);
                }
                Err(err) => {
                    tracing::error!("动图转码失败：{err}（中间文件留在 {}）", temp.display());
                    notify("Fraqon", "动图转码失败，中间 MP4 还在录屏目录里");
                    return;
                }
            }
        }
        tracing::info!("录屏已停止：{}", recording.out.display());
        // 像 macOS 原生录屏一样，录完只在右下角浮一张预览，不抢前台。
        // 动图已经是最终形态（抽帧转码过），不再进裁剪压缩。
        if recording.out.is_file() && !self.settings.record_format.is_animated() {
            self.pending_thumb = Some(recording.out.clone());
        }
    }

    /// 录制时在菜单栏图标旁挂一个圆点，停止后摘掉。
    fn set_recording_indicator(&mut self, on: bool) {
        let Some(tray) = self.tray.as_mut() else {
            return;
        };
        if on {
            let paused = self
                .recorder
                .as_ref()
                .is_some_and(|recording| recording.paused);
            let _ = tray.set_title(Some(if paused { "● REC ⏸" } else { "● REC" }));
            let _ = tray.set_tooltip(Some(if paused {
                "Fraqon · 录屏已暂停，点此停止"
            } else {
                "Fraqon · 正在录屏，点此停止"
            }));
        } else {
            let _ = tray.set_title(None::<&str>);
            let hotkey = self.settings.hotkeys.area.label();
            let _ = tray.set_tooltip(Some(format!("Fraqon · 按 {hotkey} 截图")));
        }
    }

    /// 点缩略图：和系统一样交给 QuickTime 播放 / 修剪。
    fn open_recording(path: &std::path::Path) {
        match std::process::Command::new("open")
            .arg("-a")
            .arg("QuickTime Player")
            .arg(path)
            .spawn()
        {
            Ok(_) => tracing::info!("QuickTime 打开录屏：{}", path.display()),
            Err(err) => tracing::warn!("QuickTime 打不开录屏：{err}"),
        }
    }

    /// 点缩略图的叉：和系统一样丢弃，移到废纸篓而不是直接删。
    fn discard_recording(path: &std::path::Path) {
        match move_to_trash(path) {
            Ok(dest) => tracing::info!("录屏已移到废纸篓：{}", dest.display()),
            Err(err) => tracing::warn!("移入废纸篓失败：{err}（原文件保留）"),
        }
    }

    /// 录完像系统一样在右下角浮一张小预览，不把 Fraqon 拉到前台。
    /// 光标是否压在缩略图左上角的叉号上。
    fn thumb_cursor_on_close(&self) -> bool {
        let Some(panel) = self.panel.as_ref() else {
            return false;
        };
        let Some((cx, cy)) = global_cursor_points() else {
            return false;
        };
        let Some((x, y, _, _)) = window_global_frame(&panel.window) else {
            return false;
        };
        let x = x + 6.0;
        let y = y + 6.0;
        cx >= x && cx < x + 20.0 && cy >= y && cy < y + 20.0
    }

    /// 光标的全局点是否落在缩略图窗口里。
    fn thumb_cursor_inside(&self) -> bool {
        let Some(panel) = self.panel.as_ref() else {
            return false;
        };
        let Some((cx, cy)) = global_cursor_points() else {
            return false;
        };
        let Some((x, y, w, h)) = window_global_frame(&panel.window) else {
            return false;
        };
        cx >= x && cx < x + w && cy >= y && cy < y + h
    }

    fn show_record_thumb(&mut self, event_loop: &ActiveEventLoop, path: &std::path::Path) {
        let Some((video, png)) = record_preview_parts(path, 480) else {
            return;
        };
        // 新录屏来了就换掉旧预览，不叠两张。
        self.panel = None;
        let Some(panel) =
            crate::panels::Panel::new_record_thumb(event_loop, path.to_path_buf(), video, &png)
        else {
            tracing::warn!("录屏缩略图建不出来：{}", path.display());
            return;
        };
        self.show_panel(panel);
        self.thumb_until = Some(Instant::now() + std::time::Duration::from_secs(5));
        tracing::info!("录屏缩略图：{}", path.display());
    }

    /// 录音开 / 关，走 `fraqon-rec`。
    fn toggle_audio(&mut self) {
        if let Some(mut child) = self.audio.take() {
            let _ = std::process::Command::new("kill")
                .arg("-INT")
                .arg(child.id().to_string())
                .status();
            let _ = child.wait();
            notify("Fraqon", "录音已停止，存到 ~/Music/Fraqon");
            return;
        }
        let dir = dirs_recordings("Music");
        if let Err(err) = std::fs::create_dir_all(&dir) {
            tracing::error!("建录音目录失败：{err}");
            return;
        }
        let path = dir.join(format!("fraqon-{}.m4a", stamp()));
        match tool_path("fraqon-rec") {
            Some(bin) => match std::process::Command::new(bin).arg(&path).spawn() {
                Ok(child) => {
                    notify("Fraqon", "开始录音，再按一次停止");
                    self.audio = Some(child);
                }
                Err(err) => tracing::error!("启动录音失败：{err}"),
            },
            None => {
                tracing::error!("找不到 fraqon-rec，录音不可用");
                notify("Fraqon", "录音工具没打包进来");
            }
        }
    }

    /// 贴图库：把所有贴图排成缩略网格，点一张就把它提到最前。
    fn pin_library(&mut self, event_loop: &ActiveEventLoop) {
        if let Some(panel) = self.panel.as_ref() {
            panel.window.focus_window();
            panel.redraw();
            return;
        }
        let items: Vec<(&Frame, String)> = self
            .pins
            .iter()
            .map(|pin| (pin.frame(), label_of(pin.frame())))
            .collect();
        // 先升成 Regular 再建窗，否则窗口建出来时还是 Accessory，拿不到键盘焦点。
        crate::prefs::set_activation_policy(true);
        let Some(panel) = crate::panels::Panel::new_library(event_loop, items) else {
            tracing::error!("贴图库窗口建不出来");
            return;
        };
        self.show_panel(panel);
        tracing::info!("贴图库：{} 张贴图", self.pins.len());
    }

    /// 截图成品库：扫截图保存目录，按修改时间倒序取最近 60 张成品。
    fn shot_library(&mut self, event_loop: &ActiveEventLoop) {
        if let Some(panel) = self.panel.as_ref() {
            panel.window.focus_window();
            panel.redraw();
            return;
        }
        let dir = self.settings.target_dir();
        let mut files: Vec<(std::time::SystemTime, std::path::PathBuf)> = std::fs::read_dir(&dir)
            .into_iter()
            .flatten()
            .flatten()
            .filter_map(|entry| {
                let path = entry.path();
                let ext = path
                    .extension()
                    .and_then(|ext| ext.to_str())
                    .unwrap_or_default()
                    .to_ascii_lowercase();
                if !matches!(
                    ext.as_str(),
                    "png" | "jpg" | "jpeg" | "tiff" | "heic" | "webp"
                ) {
                    return None;
                }
                let modified = entry
                    .metadata()
                    .and_then(|meta| meta.modified())
                    .unwrap_or(std::time::UNIX_EPOCH);
                Some((modified, path))
            })
            .collect();
        files.sort_by(|a, b| b.0.cmp(&a.0));
        files.truncate(60);

        let mut frames = Vec::new();
        let mut paths = Vec::new();
        let mut labels = Vec::new();
        for (modified, path) in files {
            let Some(frame) = frame_from_file(&path) else {
                continue;
            };
            let when: chrono::DateTime<chrono::Local> = modified.into();
            labels.push(format!(
                "{} · {}",
                when.format("%m-%d %H:%M"),
                label_of(&frame)
            ));
            paths.push(path);
            frames.push(frame);
        }
        if frames.is_empty() {
            notify("Fraqon", fraqon_i18n::t(fraqon_i18n::Key::ShotLibEmpty));
            return;
        }
        crate::prefs::set_activation_policy(true);
        let items: Vec<(&Frame, String)> = frames
            .iter()
            .zip(labels.iter())
            .map(|(frame, label)| (frame, label.clone()))
            .collect();
        let Some(panel) = crate::panels::Panel::new_shots(event_loop, items, paths) else {
            tracing::error!("截图成品库窗口建不出来");
            return;
        };
        self.show_panel(panel);
        tracing::info!("截图成品库：{} 张", frames.len());
    }

    /// 按当前历史 / 手写便签拼出绳上的全部卡片（按容量截断，绳尾永远是「＋」）。
    fn build_shelf_cards(&self) -> Vec<crate::panels::ShelfCard> {
        // 网面按 10 张一页翻：这里先多备几页，翻页时不用重新解码。
        let width = crate::panels::screen_width();
        // 一屏最多挂七张 150pt 的卡：绳不能被压成一条细线，图也要看得清。
        let capacity = (((width - 52.0) + 44.0) / (150.0_f64 + 44.0))
            .floor()
            .max(2.0) as usize;
        let shown = capacity;
        // 最近截图优先，手写便签排在照片后面；网面首先是「最近截图」，不能被便签占满。
        let mut cards: Vec<crate::panels::ShelfCard> = Vec::new();
        // 最近截图优先取成品目录里的文件：剪贴板历史只留在本次开机后，
        // 直接读文件才能把 3 页 / 30 条挂满，也不会随复制清空而消失。
        let mut shots: Vec<std::path::PathBuf> = std::fs::read_dir(fraqon_config::default_dir())
            .map(|dir| {
                dir.flatten()
                    .map(|entry| entry.path())
                    .filter(|path| {
                        path.extension()
                            .and_then(|ext| ext.to_str())
                            .is_some_and(|ext| ext.eq_ignore_ascii_case("png"))
                    })
                    .collect()
            })
            .unwrap_or_default();
        shots.sort_by_key(|path| {
            std::fs::metadata(path)
                .and_then(|meta| meta.modified())
                .ok()
                .map(std::cmp::Reverse)
        });
        for path in shots {
            if cards.len() >= shown.min(capacity.saturating_sub(2)) {
                break;
            }
            let Ok(bytes) = std::fs::read(&path) else {
                continue;
            };
            let Some(thumb) = crate::history::preview_image(&bytes, 1024.0) else {
                continue;
            };
            let when = std::fs::metadata(&path)
                .and_then(|meta| meta.modified())
                .ok()
                .map(chrono::DateTime::<chrono::Local>::from)
                .map(|at| at.format("%m-%d %H:%M").to_string())
                .unwrap_or_else(|| "截图".to_owned());
            cards.push(crate::panels::ShelfCard::Photo {
                image: thumb,
                label: format!("{when} · 截图"),
                index: 0,
                bytes,
                png: true,
            });
        }
        // 手写便签放在截图之后：只有翻到后页才看到，保持首页是一整页截图。
        let manual = 2.min(capacity.saturating_sub(cards.len()));
        for note in self.notes.iter().rev().take(manual) {
            cards.push(crate::panels::ShelfCard::Manual {
                id: note.id,
                text: note.text.clone(),
                label: format!("{} · 便签", crate::history::when(note.at)),
            });
        }
        // 文字卡最多挂 3 张，别把照片挤没了。
        let mut notes = 0usize;
        let notes_max = capacity.saturating_sub(cards.len() + 1).min(2);
        for (index, entry) in self.history.entries.iter().enumerate() {
            if notes >= notes_max {
                break;
            }
            if !matches!(
                entry.kind,
                crate::history::Kind::Text | crate::history::Kind::Link
            ) {
                continue;
            }
            let text = entry.text.trim();
            if text.is_empty() {
                continue;
            }
            let link = entry.kind == crate::history::Kind::Link;
            let label = format!(
                "{} · {}",
                crate::history::when(entry.at),
                if link { "网址" } else { "文本" }
            );
            cards.push(crate::panels::ShelfCard::Note {
                text: text.to_string(),
                label,
                index,
                link,
            });
            notes += 1;
        }
        // 绳尾永远留一个「＋」，点了就能新建便签。
        return cards;
    }

    /// 晾衣绳：把最近几张截图挂到屏幕顶端那一条上。
    fn shelf(&mut self, event_loop: &ActiveEventLoop) {
        if let Some(panel) = self.panel.as_ref() {
            panel.window.focus_window();
            panel.redraw();
            return;
        }
        let cards = self.build_shelf_cards();
        let scale = crate::panels::screen_scale().max(1.0);
        let card = self.settings.shelf_size.card_width();
        // 托盘矩形启动时会短暂是 0 宽；热键唤出时再取一次实时值，绳头仍对着图标。
        let live = self
            .tray
            .as_ref()
            .and_then(|tray| tray.rect())
            .filter(|rect| rect.size.width > 0 && rect.size.height > 0);
        if live.is_some() {
            self.tray_rect = live;
        }
        let mut anchor = self.tray_rect.map_or_else(
            || (crate::panels::screen_width() / 2.0) as f32,
            |rect| ((rect.position.x + f64::from(rect.size.width) / 2.0) / scale) as f32,
        );
        // status item 刚创建时 rect 可能贴在屏幕左缘；低于 100pt 必然是假值，
        // 退回鼠标位置，否则网面会挂到左边屏幕外。
        if anchor < 100.0 {
            if let Some((cx, _)) = global_cursor_points() {
                anchor = cx as f32;
            }
        }
        // 横向晾衣绳：绳从菜单栏两端垂下，铺满屏宽，照片沿绳从左到右挂。
        let width = crate::panels::screen_width();
        let height = self.settings.shelf_size.height().max(300.0);
        tracing::info!("晾衣绳：{} 张卡，锚点 {anchor:.0}", cards.len());
        let Some(panel) = crate::panels::Panel::new_shelf(
            event_loop,
            cards,
            width,
            height,
            card,
            width as f32 / 2.0,
        ) else {
            tracing::error!("晾衣绳建不出来");
            return;
        };
        self.show_panel(panel);
        let proxy = self.proxy.clone();
        std::thread::spawn(move || {
            // 滑入由图层动画负责（0.55 s）；补帧要等动画彻底结束，
            // 否则中途来一帧整窗重绘，正好卡在位移最显眼的位置。
            std::thread::sleep(std::time::Duration::from_millis(650));
            let _ = proxy.send_event(AppEvent::ShelfRefresh);
        });
        tracing::info!("晾衣绳：最近 {} 张", self.history.entries.len());
    }

    /// 剪贴板历史窗。同一时刻只留一个面板。
    fn clipboard_panel(&mut self, event_loop: &ActiveEventLoop) {
        if let Some(panel) = self.panel.as_ref() {
            panel.window.focus_window();
            panel.redraw();
            return;
        }
        // 面板会激活 Fraqon；先把用户刚才那个应用记下来，⌘V 要发给它。
        self.clip_paste_target = Self::frontmost_app_pid();
        crate::prefs::set_activation_policy(true);
        let Some(panel) = crate::panels::Panel::new_clipboard(event_loop, self.clip_rows()) else {
            tracing::error!("剪贴板历史窗建不出来");
            return;
        };
        self.show_panel(panel);
        tracing::info!("剪贴板历史：{} 条", self.history.entries.len());
    }

    fn clip_rows(&self) -> Vec<fraqon_overlay::clipview::Row> {
        self.history
            .entries
            .iter()
            .enumerate()
            .map(|(index, entry)| fraqon_overlay::clipview::Row {
                index,
                source: entry
                    .source
                    .as_ref()
                    .map(|source| source.name.clone())
                    .unwrap_or_default(),
                text: entry.preview(),
                when: crate::history::when(entry.at),
                kind: match entry.kind {
                    crate::history::Kind::Image => fraqon_overlay::clipview::Kind::Image,
                    crate::history::Kind::Link => fraqon_overlay::clipview::Kind::Link,
                    crate::history::Kind::Text => fraqon_overlay::clipview::Kind::Text,
                },
                thumb: entry.thumb.clone(),
            })
            .collect()
    }

    /// 正在运行的常规应用（带 bundle id 的那些），按名字排序给排除窗用。
    fn exclude_rows(&self) -> Vec<fraqon_overlay::applist::Row> {
        let mut apps = running_apps();
        apps.sort_by_key(|(name, _)| name.to_lowercase());
        apps.into_iter()
            .map(|(name, bundle)| {
                let on = self
                    .settings
                    .clip_exclude
                    .iter()
                    .any(|excluded| excluded.bundle == bundle);
                fraqon_overlay::applist::Row { name, bundle, on }
            })
            .collect()
    }

    /// 排除应用窗。
    fn exclude_panel(&mut self, event_loop: &ActiveEventLoop) {
        if self.panel.is_some() {
            self.close_panel();
        }
        crate::prefs::set_activation_policy(true);
        let rows = self.exclude_rows();
        let Some(panel) = crate::panels::Panel::new_exclude(event_loop, rows) else {
            tracing::error!("排除应用窗建不出来");
            return;
        };
        self.show_panel(panel);
    }

    /// 面板开着时，新记下的条目要立刻反映到列表上。
    fn refresh_clip_panel(&mut self) {
        let rows = self.clip_rows();
        if let Some(panel) = self.panel.as_mut()
            && panel.is_clipboard()
        {
            panel.set_clip_rows(rows);
            panel.redraw();
        }
    }

    /// 面板窗口的拖放、滚动、点击、按键，最后按返回的动作落到 App 状态上。
    fn panel_event(&mut self, event: WindowEvent) {
        // 浮层都是「点开就用、点别处就走」：失去键盘焦点（点桌面、点别的窗口，
        // 或切到别的应用）就收起。晾衣绳是常驻悬停条，不能跟着失焦消失。
        if matches!(event, WindowEvent::Focused(false)) {
            let close = self
                .panel
                .as_ref()
                .is_some_and(|panel| panel.focus_settled() && panel.closes_on_resign());
            if close {
                // 便签正在编辑时先落盘再收，别让失焦把草稿丢了。
                let draft = self.panel.as_ref().and_then(|panel| {
                    panel.is_note_edit().then(|| {
                        let (text, editing) = panel.note_draft();
                        (text.to_string(), editing)
                    })
                });
                if let Some((text, editing)) = draft {
                    self.save_note_draft(text, editing);
                }
                tracing::debug!("浮层失焦，收起");
                self.close_panel();
            }
            return;
        }
        let theme = self.panel_theme();
        let redraw = matches!(event, WindowEvent::RedrawRequested);
        let Some(panel) = self.panel.as_mut() else {
            return;
        };
        let action = panel.event(&event);
        // 输入事件只改了状态，不主动请求重绘的话画面会停在旧帧——
        // 「点档位/拖裁剪框没反应」就是这么来的。
        let dirty = matches!(
            event,
            WindowEvent::CursorMoved { .. }
                | WindowEvent::MouseInput { .. }
                | WindowEvent::MouseWheel { .. }
                | WindowEvent::CursorLeft { .. }
        );
        if redraw {
            panel.render(theme);
        } else if dirty {
            panel.window.request_redraw();
        }
        match action {
            crate::panels::Action::None => {}
            crate::panels::Action::Close => self.close_panel(),
            crate::panels::Action::OpenShot(index) => {
                let path = self.panel.as_ref().and_then(|panel| panel.shot_path(index));
                self.close_panel();
                if let Some(path) = path {
                    if let Err(err) = std::process::Command::new("open").arg(&path).spawn() {
                        tracing::warn!("打不开 {}：{err}", path.display());
                    }
                }
            }
            crate::panels::Action::Guide(index) => self.run_guide(index),
            crate::panels::Action::MarketInstall(index) => {
                let _ = self.proxy.send_event(AppEvent::MarketConfirm(index));
            }
            crate::panels::Action::ConfirmYes => {
                if let Some(release) = self.pending_update.take() {
                    let _ = self.proxy.send_event(AppEvent::UpdateInstall(release));
                } else if let Some(index) = self.pending_market.take() {
                    let _ = self.proxy.send_event(AppEvent::MarketInstall(index));
                }
                self.close_panel();
            }
            crate::panels::Action::ConfirmNo => {
                self.pending_market = None;
                self.pending_update = None;
                self.close_panel();
            }
            crate::panels::Action::PaletteRun(index) => {
                // 这里没有 event_loop，转一圈再执行。
                let _ = self.proxy.send_event(AppEvent::PaletteRun(index));
            }
            crate::panels::Action::CopySearch(id) => {
                if let Some(entry) = self.search.iter().find(|entry| entry.id == id) {
                    let text = entry.text.clone();
                    match crate::output::write_text(&text) {
                        Ok(()) => tracing::info!("搜索命中：已复制 {} 字", text.chars().count()),
                        Err(err) => tracing::error!("写剪贴板失败：{err}"),
                    }
                }
                self.close_panel();
            }
            crate::panels::Action::ShelfRemove(index) => {
                if let Some(panel) = self.panel.as_mut() {
                    panel.drop_shelf(index);
                }
            }
            crate::panels::Action::NewNote => {
                // 编辑窗要拿键盘，先把绳收起来，免得两个 always-on-top 互相压。
                self.close_panel();
                let _ = self.proxy.send_event(AppEvent::NewNote);
            }
            crate::panels::Action::SaveNote => {
                let draft = self.panel.as_ref().and_then(|panel| {
                    panel.is_note_edit().then(|| {
                        let (text, editing) = panel.note_draft();
                        (text.to_string(), editing)
                    })
                });
                let Some((text, editing)) = draft else {
                    return;
                };
                self.save_note_draft(text, editing);
                self.close_panel();
            }
            crate::panels::Action::CopyNote(id) => {
                let Some(note) = self.notes.iter().find(|note| note.id == id) else {
                    return;
                };
                let text = note.text.clone();
                match crate::output::write_text(&text) {
                    Ok(()) => tracing::info!("便签写回剪贴板：{} 字", text.chars().count()),
                    Err(err) => tracing::warn!("便签写剪贴板失败：{err}"),
                }
                self.close_panel();
            }
            crate::panels::Action::DeleteNote(id) => {
                self.notes.retain(|note| note.id != id);
                crate::notes::save(&self.notes);
                if let Some(panel) = self.panel.as_mut() {
                    let index = panel
                        .shelf_cards()
                        .iter()
                        .position(|card| matches!(card, crate::panels::ShelfCard::Manual { id: other, .. } if *other == id));
                    if let Some(index) = index {
                        panel.drop_shelf(index);
                    }
                }
                tracing::info!("便签删掉：id {id}");
            }
            crate::panels::Action::Raise(index) => {
                self.close_panel();
                if let Some(pin) = self.pins.get(index) {
                    pin.window.set_visible(true);
                    pin.window.focus_window();
                    pin.window.request_redraw();
                }
                self.pins_hidden = false;
            }
            crate::panels::Action::Copy(index) => {
                let Some(pin) = self.pins.get(index) else {
                    return;
                };
                match crate::output::write_tiff(pin.frame()) {
                    Ok(()) => tracing::info!("贴图 #{} 已复制", index + 1),
                    Err(err) => tracing::warn!("贴图复制失败：{err}"),
                }
            }
            crate::panels::Action::CopyImage(bytes, png) => {
                match crate::output::write_image(&bytes, png) {
                    Ok(()) => tracing::info!("网面截图已写回剪贴板"),
                    Err(err) => tracing::warn!("写回网面截图失败：{err}"),
                }
                self.close_panel();
            }
            crate::panels::Action::CopyClip(index) => {
                match self.history.copy_back(index) {
                    Ok(()) => tracing::info!("剪贴板第 {} 条已写回剪贴板", index + 1),
                    Err(err) => tracing::warn!("写回剪贴板失败：{err}"),
                }
                self.close_panel();
            }
            crate::panels::Action::PasteClip(index) => {
                match self.history.copy_back(index) {
                    Ok(()) => tracing::info!("剪贴板第 {} 条已写回剪贴板，准备粘贴", index + 1),
                    Err(err) => tracing::warn!("写回剪贴板失败：{err}"),
                }
                let target = self.clip_paste_target.take();
                self.close_panel();
                Self::paste_clipboard(target);
            }
            crate::panels::Action::DeleteClip(index) => {
                self.history.remove(index);
                self.refresh_clip_panel();
            }
            crate::panels::Action::ClearClips => {
                self.history.clear();
                self.refresh_clip_panel();
                tracing::info!("剪贴板历史已清空");
            }
            crate::panels::Action::ToggleExclude(index) => {
                let Some(panel) = self.panel.as_ref() else {
                    return;
                };
                let Some(row) = panel.exclude_row(index) else {
                    return;
                };
                let bundle = row.bundle.clone();
                if let Some(at) = self
                    .settings
                    .clip_exclude
                    .iter()
                    .position(|excluded| excluded.bundle == bundle)
                {
                    let removed = self.settings.clip_exclude.remove(at);
                    tracing::info!("剪贴板：不再排除 {}", removed.name);
                } else {
                    self.settings
                        .clip_exclude
                        .push(fraqon_config::ExcludedApp::new(bundle, row.name.clone()));
                    tracing::info!("剪贴板：排除 {}", row.name);
                }
                self.persist();
                let rows = self.exclude_rows();
                if let Some(panel) = self.panel.as_mut() {
                    panel.set_exclude_rows(rows);
                }
            }
            crate::panels::Action::OpenRecord => {
                let path = self
                    .panel
                    .as_ref()
                    .and_then(|panel| panel.record_path_owned());
                self.thumb_until = None;
                self.close_panel();
                self.thumb_until = None;
                self.close_panel();
                if let Some(path) = path {
                    // 和系统一样：缩略图点开交给 QuickTime。
                    Self::open_recording(&path);
                }
            }
            crate::panels::Action::DiscardRecord => {
                let path = self
                    .panel
                    .as_ref()
                    .and_then(|panel| panel.record_path_owned());
                self.thumb_until = None;
                self.close_panel();
                if let Some(path) = path {
                    Self::discard_recording(&path);
                }
            }
            crate::panels::Action::Delete(index) => {
                if index < self.pins.len() {
                    self.pins.remove(index);
                    tracing::info!("贴图库删掉一张，剩 {} 张", self.pins.len());
                }
                {
                    let items: Vec<(&Frame, String)> = self
                        .pins
                        .iter()
                        .map(|pin| (pin.frame(), label_of(pin.frame())))
                        .collect();
                    if let Some(panel) = self.panel.as_mut() {
                        panel.set_items(items);
                    }
                }
                let theme = self.panel_theme();
                if let Some(panel) = self.panel.as_mut() {
                    panel.render(theme);
                }
            }
            crate::panels::Action::CopyText => {
                let body = self
                    .panel
                    .as_ref()
                    .and_then(crate::panels::Panel::body)
                    .map(str::to_owned);
                if let Some(body) = body {
                    match copy_text(&body) {
                        Ok(()) => notify("Fraqon", "已复制全部文字"),
                        Err(err) => tracing::error!("复制失败：{err}"),
                    }
                }
            }
            crate::panels::Action::CopyTextExit => {
                let body = self
                    .panel
                    .as_ref()
                    .and_then(crate::panels::Panel::body)
                    .map(str::to_owned);
                if let Some(body) = body {
                    match copy_text(&body) {
                        Ok(()) => {
                            notify("Fraqon", "已复制全部文字");
                            self.close_panel();
                        }
                        Err(err) => tracing::error!("复制失败：{err}"),
                    }
                }
            }
            crate::panels::Action::ToggleOcrContinuous => {
                if let Some(panel) = self.panel.as_mut() {
                    let (continuous, fixed) = panel.text_modes();
                    panel.set_text_modes(!continuous, fixed);
                }
                let (continuous, _) = self
                    .panel
                    .as_ref()
                    .map(crate::panels::Panel::text_modes)
                    .unwrap_or((false, false));
                if let Some(session) = self.ocr_session.as_mut() {
                    session.continuous = continuous;
                }
                let theme = self.panel_theme();
                if let Some(panel) = self.panel.as_mut() {
                    panel.render(theme);
                }
            }
            crate::panels::Action::ToggleOcrFixed => {
                if let Some(panel) = self.panel.as_mut() {
                    let (continuous, fixed) = panel.text_modes();
                    panel.set_text_modes(continuous, !fixed);
                }
                let (_, fixed) = self
                    .panel
                    .as_ref()
                    .map(crate::panels::Panel::text_modes)
                    .unwrap_or((false, false));
                if let Some(session) = self.ocr_session.as_mut() {
                    session.fixed = fixed;
                }
                if !fixed {
                    self.reuse_ocr_rect = None;
                }
                let theme = self.panel_theme();
                if let Some(panel) = self.panel.as_mut() {
                    panel.render(theme);
                }
            }
            crate::panels::Action::OcrRedo => {
                let _ = self.proxy.send_event(AppEvent::Menu(MenuAction::Ocr));
            }
        }
    }

    /// 把便签窗里的草稿落盘；空草稿不建便签。
    fn save_note_draft(&mut self, text: String, editing: Option<u64>) {
        let text = text.trim().to_string();
        if text.is_empty() {
            return;
        }
        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |d| d.as_secs() as i64);
        let id = match editing {
            Some(id) => {
                if let Some(note) = self.notes.iter_mut().find(|note| note.id == id) {
                    note.text = text.clone();
                    note.at = now;
                }
                id
            }
            None => {
                let id = now as u64;
                self.notes.push(crate::notes::Note {
                    id,
                    text: text.clone(),
                    at: now,
                });
                id
            }
        };
        crate::notes::save(&self.notes);
        tracing::info!("便签已存：{} 字（id {id}）", text.chars().count());
    }

    fn close_panel(&mut self) {
        if self.panel.as_ref().is_some_and(|p| p.is_record_thumb()) {
            self.thumb_until = None;
        }
        if self
            .panel
            .as_ref()
            .is_some_and(crate::panels::Panel::is_text)
        {
            self.text_open = false;
            self.ocr_session = None;
            self.cancel_text_jobs("结果窗关闭");
        }
        self.panel = None;
        // 偏好窗还在的话保持 Regular，别把它的红绿灯变灰。
        if self.prefs.is_none() {
            crate::prefs::set_activation_policy(false);
        }
    }

    /// OCR / 翻译结果窗：同一时刻只留一个。连续识别时追加到现有文本。
    fn open_text_panel(
        &mut self,
        event_loop: &ActiveEventLoop,
        title: &'static str,
        body: String,
        continuous: bool,
        fixed: bool,
        append: bool,
    ) {
        if let Some(session) = self.ocr_session.as_mut() {
            session.continuous = continuous;
            session.fixed = fixed;
        }
        if append
            && self
                .panel
                .as_ref()
                .is_some_and(crate::panels::Panel::is_text)
        {
            if let Some(panel) = self.panel.as_mut() {
                panel.append_text(body);
                panel.set_text_modes(continuous, fixed);
            }
            let theme = self.panel_theme();
            if let Some(panel) = self.panel.as_mut() {
                panel.render(theme);
            }
            crate::prefs::set_activation_policy(true);
            if let Some(panel) = self.panel.as_ref() {
                panel.window.focus_window();
            }
            return;
        }
        self.panel = None;
        crate::prefs::set_activation_policy(true);
        let Some(mut panel) = crate::panels::Panel::new_text(event_loop, title, body) else {
            tracing::error!("文字结果窗建不出来");
            return;
        };
        panel.set_text_modes(continuous, fixed);
        self.show_panel(panel);
        self.text_open = true;
        if let Some(panel) = self.panel.as_ref() {
            panel.window.focus_window();
        }
        let theme = self.panel_theme();
        if let Some(panel) = self.panel.as_mut() {
            panel.render(theme);
        }
    }

    /// 贴图窗自己的事件：拖动、缩放、关闭、复制。
    fn pin_event(&mut self, id: winit::window::WindowId, event: WindowEvent) {
        let Some(index) = self.pins.iter().position(|pin| pin.window.id() == id) else {
            return;
        };
        match event {
            // 修饰键状态是全局的，贴图窗也要更新，否则 ⌘C 判断会用到旧状态。
            WindowEvent::ModifiersChanged(modifiers) => {
                self.modifiers = modifiers.state();
            }
            WindowEvent::RedrawRequested => self.pins[index].render(),
            // 缩放时窗口先换 frame、内容晚一帧跟上，会看到「框先缩、图后缩」。
            // 在 Resized 当场按新尺寸重采样并提交，让窗口几何和新图落在同一轮合成里。
            WindowEvent::Resized(_) => self.pins[index].render(),
            WindowEvent::CursorMoved { position, .. } => {
                if self.pins[index].hover_at(position) {
                    self.pins[index].render();
                }
            }
            WindowEvent::CursorLeft { .. } => {
                if self.pins[index].clear_hover() {
                    self.pins[index].render();
                }
            }
            WindowEvent::MouseInput {
                state: ElementState::Pressed,
                button: MouseButton::Left,
                ..
            } => {
                // 双击直接关掉（参考产品的默认手感），优先级排在按钮和拖动之前。
                if self.pins[index].take_double_click() {
                    self.pins.remove(index);
                    return;
                }
                // 悬停按钮优先级高于拖动：不然点「关闭」会把整张贴图拖着走。
                match self.pins[index].hit_current() {
                    Some(fraqon_overlay::pin::PinButton::Close) => {
                        self.pins.remove(index);
                        return;
                    }
                    Some(fraqon_overlay::pin::PinButton::Opacity) => {
                        if self.pins[index].cycle_opacity() {
                            self.pins[index].render();
                        }
                        return;
                    }
                    None => {}
                }
                // 整块窗口都能拖：无边框窗口没有标题栏，拖拽得自己发起。
                if let Err(err) = self.pins[index].window.drag_window() {
                    tracing::warn!("贴图窗拖动失败：{err}");
                }
            }
            WindowEvent::MouseWheel { delta, .. } => {
                let steps = match delta {
                    MouseScrollDelta::LineDelta(_, y) => y,
                    MouseScrollDelta::PixelDelta(pos) => (pos.y as f32) / 40.0,
                };
                // ⌥+滚轮调透明度：滚上更不透明，滚下更透。
                if self.modifiers.alt_key() {
                    if self.pins[index].opacity_by_step(steps) {
                        self.pins[index].render();
                    }
                } else {
                    self.pins[index].zoom(steps);
                    self.schedule_pin_zoom();
                }
            }
            WindowEvent::KeyboardInput { event, .. } if event.state == ElementState::Pressed => {
                match &event.logical_key {
                    Key::Named(NamedKey::Escape) => {
                        self.pins.remove(index);
                    }
                    // `[` / `]` 微调透明度，和 ⌥+滚轮同一档步长。
                    Key::Character(ch) if ch == "[" || ch == "]" => {
                        let steps = if ch == "]" { 1.0 } else { -1.0 };
                        if self.pins[index].opacity_by_step(steps) {
                            self.pins[index].render();
                        }
                    }
                    Key::Character(ch)
                        if self.modifiers.super_key() && ch.eq_ignore_ascii_case("c") =>
                    {
                        match crate::output::write_tiff(self.pins[index].frame()) {
                            Ok(()) => tracing::info!("贴图已复制到剪贴板（TIFF）"),
                            Err(err) => tracing::error!("贴图复制失败：{err}"),
                        }
                    }
                    _ => {}
                }
            }
            WindowEvent::CloseRequested => {
                self.pins.remove(index);
            }
            _ => {}
        }
    }

    /// 「拖出」：起一次 AppKit 拖拽会话，直接把成品丢进别的 App。
    /// 另存为：先按当前格式编码，再弹系统保存面板，写到用户选的位置。
    /// 走完这一步不自动复制、也不按偏好落盘。
    fn save_as(&mut self) {
        let Some(rect) = self.selection_logical else {
            return;
        };
        self.finish_typing();
        let Some(frame) = self.composed_frame(rect, true) else {
            tracing::warn!("没有可用帧，另存取消");
            return;
        };
        let bytes = match crate::output::encode(&frame, self.settings.format, self.settings.quality)
        {
            Ok(bytes) => bytes,
            Err(err) => {
                tracing::error!("另存编码失败：{err}");
                return;
            }
        };
        let stamp = chrono::Local::now().format("%Y%m%d-%H%M%S");
        let name = format!("fraqon-{stamp}.{}", self.settings.format.extension());
        let dir = self.settings.target_dir();
        let Some(path) = crate::prefs::choose_save_file(Some(&dir), &name) else {
            tracing::debug!("用户取消了另存");
            return;
        };
        match std::fs::write(&path, &bytes) {
            Ok(()) => tracing::info!("另存到 {path}"),
            Err(err) => {
                tracing::error!("另存写盘失败：{err}");
                return;
            }
        }
        self.end_capture();
    }

    fn start_drag(&mut self) {
        let Some(rect) = self.selection_logical else {
            return;
        };
        self.finish_typing();
        let Some(frame) = self.composed_frame(rect, true) else {
            tracing::warn!("没有可用帧，拖拽取消");
            return;
        };
        let png = match crate::output::encode(&frame, SaveFormat::Png, 100) {
            Ok(png) => png,
            Err(err) => {
                tracing::error!("拖拽编码失败：{err}");
                return;
            }
        };
        // 落成临时文件再用 fileURL 拖：Finder、微信、浏览器都更认文件，
        // 也让「拖到桌面」直接得到一张原图。
        let stamp = chrono::Local::now().format("%Y%m%d-%H%M%S-%3f");
        let path = std::path::PathBuf::from(std::env::var("HOME").unwrap_or_default())
            .join("Library/Caches/Fraqon/preview")
            .join(format!("drag-{stamp}.png"));
        if let Some(parent) = path.parent() {
            let _ = std::fs::create_dir_all(parent);
        }
        if let Err(err) = std::fs::write(&path, &png) {
            tracing::error!("拖拽临时文件写入失败：{err}");
            return;
        }
        let Some(window) = self.window.as_ref() else {
            return;
        };
        let proxy = self.proxy.clone();
        let on_end = Box::new(move |accepted| {
            let _ = proxy.send_event(AppEvent::DragFinished(accepted));
        });
        if crate::drag::begin_file_from_window(window, &path, on_end) {
            tracing::debug!("拖拽会话已发起：{}", path.display());
        } else {
            tracing::warn!("拖拽会话没能发起（可能不在鼠标事件里）");
        }
    }

    /// 打开 `.fraqon` 标注文档：底图和标注一起进覆盖层，直接继续编辑。
    fn open_document(&mut self, event_loop: &ActiveEventLoop) {
        if self.window.is_some() {
            tracing::debug!("已有截图/文档会话在跑，忽略打开文档");
            return;
        }
        let start = self.settings.target_dir();
        let Some(path) = crate::prefs::choose_open_file(Some(&start), "选择 Fraqon 标注文档")
        else {
            return;
        };
        self.open_document_path(event_loop, std::path::Path::new(&path));
    }

    fn open_document_path(&mut self, event_loop: &ActiveEventLoop, path: &std::path::Path) {
        // pending 也算会话：延时截图到点后会直接开覆盖层，这时再开文档
        // 会两个会话抢同一个 window / mode 状态。
        if self.capture_busy() {
            tracing::debug!("已有截图/文档会话或延时任务在跑，忽略打开文档");
            return;
        }
        let bytes = match std::fs::read(path) {
            Ok(bytes) => bytes,
            Err(err) => {
                tracing::warn!("读文档失败 {}：{err}", path.display());
                notify("Fraqon", "标注文档读取失败");
                return;
            }
        };
        let (doc, png) = match crate::document::unpack(&bytes) {
            Ok(pair) => pair,
            Err(err) => {
                tracing::warn!("解包文档失败 {}：{err}", path.display());
                notify("Fraqon", &format!("标注文档打不开：{err}"));
                return;
            }
        };
        let frame = match crate::document::decode_frame(&png, doc.scale) {
            Ok(frame) => frame,
            Err(err) => {
                tracing::warn!("文档底图解码失败：{err}");
                notify("Fraqon", "标注文档底图解码失败");
                return;
            }
        };
        if frame.size.width as u32 != doc.width || frame.size.height as u32 != doc.height {
            tracing::warn!(
                "文档尺寸不一致：JSON {}×{}，底图 {:.0}×{:.0}",
                doc.width,
                doc.height,
                frame.size.width,
                frame.size.height
            );
            notify("Fraqon", "标注文档尺寸不一致");
            return;
        }
        self.begin_document(event_loop, Some(path), doc, frame);
    }

    /// 用文档里的底图铺一个可编辑窗口。和截图覆盖层的区别是不抓屏：
    /// 窗口按图片尺寸居中，不铺满整屏，也不再等待 SCK 帧。
    fn begin_document(
        &mut self,
        event_loop: &ActiveEventLoop,
        path: Option<&std::path::Path>,
        doc: crate::document::Document,
        frame: Frame,
    ) {
        let scale = if doc.scale > 0.0 { doc.scale } else { 2.0 };
        let px_w = doc.width.max(1);
        let px_h = doc.height.max(1);
        let image_logical_w = f64::from(px_w) / scale;
        let image_logical_h = f64::from(px_h) / scale;
        // 工具条尺寸固定，不随窗口缩放。窄图文档把窗口加宽到能放下整条工具条，
        // 图片居中；底部再留固定工具条带，保证工具条落在截图区外面。
        let logical_w =
            image_logical_w.max(f64::from(fraqon_overlay::annotate::toolbar_width() + 16.0));
        // 不再给工具条单独留一条底色带：窗口高度只等于图片，
        // 工具条按布局浮在图片底部（或图片上方），下面没有遮罩层。
        let _band = fraqon_overlay::annotate::toolbar_band_height(logical_w as f32);
        let logical_h = image_logical_h;

        let attrs = Window::default_attributes()
            .with_title("Fraqon 文档")
            .with_inner_size(LogicalSize::new(logical_w, logical_h))
            .with_decorations(false)
            .with_resizable(false)
            .with_transparent(true)
            .with_window_level(WindowLevel::AlwaysOnTop)
            .with_visible(false);
        let window = match event_loop.create_window(attrs) {
            Ok(window) => Arc::new(window),
            Err(err) => {
                tracing::warn!("文档窗口创建失败：{err}");
                notify("Fraqon", "标注文档窗口创建失败");
                return;
            }
        };
        if let Some(monitor) = event_loop
            .primary_monitor()
            .or_else(|| event_loop.available_monitors().next())
        {
            let screen = monitor.size();
            let mpos = monitor.position();
            let mscale = monitor.scale_factor();
            let screen_w = f64::from(screen.width) / mscale;
            let screen_h = f64::from(screen.height) / mscale;
            let x = f64::from(mpos.x) / mscale + (screen_w - logical_w) / 2.0;
            let y = f64::from(mpos.y) / mscale + (screen_h - logical_h) / 2.0;
            window.set_outer_position(LogicalPosition::new(x.max(0.0), y.max(0.0)));
        }

        // 四周补主题底色：图片居中放在上方，下面留固定工具条带。
        // 渲染层仍按整窗铺底图，选区只保留图片本身，导出/保存只裁截图区。
        let total_px_w = (logical_w * scale).ceil() as u32;
        let total_px_h = (logical_h * scale).ceil() as u32 + 1;
        let image_x = (total_px_w - px_w) / 2;
        let theme = self.theme();
        let bg = [theme.surface.r, theme.surface.g, theme.surface.b, 255];
        let mut rgba = vec![0u8; total_px_w as usize * total_px_h as usize * 4];
        for pixel in rgba.chunks_exact_mut(4) {
            pixel.copy_from_slice(&bg);
        }
        for row in 0..px_h as usize {
            let src = &frame.rgba[row * px_w as usize * 4..(row + 1) * px_w as usize * 4];
            let dst = (row * total_px_w as usize + image_x as usize) * 4;
            rgba[dst..dst + src.len()].copy_from_slice(src);
        }
        let frame = Frame {
            size: Size::new(total_px_w as f64, total_px_h as f64),
            scale,
            rgba: rgba.into(),
        };

        self.size = PhysicalSize::new(total_px_w, total_px_h);
        self.scale = scale;
        self.display_origin = (0.0, 0.0);
        self.display_index = 0;
        self.return_pid = None;
        self.document_path = path.map(std::path::Path::to_path_buf);
        self.capture_in_flight = false;
        self.pending_cursor = None;
        self.snap_rect = None;
        self.snap_checked = None;
        self.patch_last = None;
        self.snap_last = None;
        self.selection.cancel();
        self.selection_logical = Some(Rect::new(
            f64::from(image_x) / scale,
            0.0,
            image_logical_w,
            image_logical_h,
        ));
        self.resize_handle = None;
        self.resize_from = None;
        self.frame_move = None;
        self.drawing = false;
        self.mode = CaptureMode::Area;
        self.scene.recording = false;
        self.scene.crosshair = false;
        self.scene.cursor = (
            (f64::from(image_x) / scale + image_logical_w / 2.0) as f32,
            (image_logical_h / 2.0) as f32,
        );
        self.scene.cursor_kind = CursorKind::Arrow;
        // 渲染层的 scene.selection 一律是物理像素；工具栏/hit-test 里再除以
        // scale 换回逻辑点。这里如果放逻辑点，Retina 文档的工具栏会算到图外。
        let image_x_px = image_x as f32;
        self.scene.selection =
            skia_safe::Rect::from_ltrb(image_x_px, 0.0, image_x_px + px_w as f32, px_h as f32);
        self.scene.backdrop = Some(Backdrop {
            width: total_px_w,
            height: total_px_h,
            rgba: frame.rgba.clone(),
        });
        self.scene.scale = scale as f32;
        self.scene.theme = self.theme();
        self.scene.show_toolbar = true;
        self.scene.annotate = None;
        self.scene.hover = None;
        self.scene.snap = None;
        self.scene.marks.clear();
        self.multi.clear();
        self.scene.magnifier = None;
        self.scene.aspect_label = None;
        self.base_dirty = true;
        self.scrim_dirty = true;
        self.interactive_logged = false;
        self.frame = Some(frame);

        let presenter = Presenter::new(&window, total_px_w, total_px_h, scale);
        if presenter.is_none() {
            tracing::error!("取文档窗口图层失败，可能无法上屏");
        }
        self.renderer = Some(OverlayRenderer::new(total_px_w, total_px_h));
        if let Some(renderer) = self.renderer.as_mut() {
            renderer.set_backdrop(self.scene.backdrop.as_ref());
        }
        self.presenter = presenter;
        self.window = Some(window.clone());
        self.annotator.clear();
        self.annotator.load_shapes(doc.shapes);
        self.sync_annotate_view();
        self.pause_capture_hotkeys();
        self.paint();
        window.set_visible(true);
        activate_app();
        focus_overlay(&window);
        window.set_cursor(CursorIcon::Default);
        self.last_cursor = Some(CursorKind::Arrow);
        tracing::info!(
            "打开标注文档 {}：{}×{} px，{} 条标注",
            path.map(|p| p.display().to_string())
                .unwrap_or_else(|| "未命名".to_string()),
            px_w,
            px_h,
            self.annotator.shapes().len()
        );
    }

    /// 把当前标注和干净底图写成 `.fraqon`。写盘放后台，不拖慢截图收尾。
    fn persist_document(&mut self, rect: Rect<Logical>) {
        if self.annotator.shapes().is_empty() {
            return;
        }
        if !self.settings.auto_save && self.document_path.is_none() {
            return;
        }
        let Some(base) = self.cropped_frame(rect) else {
            return;
        };
        let shapes = self.annotator.shapes().to_vec();
        let doc = crate::document::Document::new(
            self.scale,
            base.size.width as u32,
            base.size.height as u32,
            shapes,
        );
        let target = self.document_path.clone();
        let settings = self.settings.clone();
        std::thread::spawn(move || {
            let png = match crate::output::encode(&base, SaveFormat::Png, 100) {
                Ok(png) => png,
                Err(err) => {
                    tracing::warn!("标注文档底图编码失败：{err}");
                    return;
                }
            };
            let packed = match crate::document::pack(&doc, &png) {
                Ok(packed) => packed,
                Err(err) => {
                    tracing::warn!("标注文档打包失败：{err}");
                    return;
                }
            };
            let path = match target {
                Some(path) => path,
                None => match crate::output::save_document(&packed, &settings) {
                    Ok(path) => path,
                    Err(err) => {
                        tracing::warn!("标注文档落盘失败：{err}");
                        return;
                    }
                },
            };
            match std::fs::write(&path, packed) {
                Ok(()) => tracing::info!("标注文档已写入 {}", path.display()),
                Err(err) => tracing::warn!("标注文档写盘失败 {}：{err}", path.display()),
            }
        });
    }

    fn commit(&mut self, event_loop: &ActiveEventLoop, rect: fraqon_core::geometry::Rect<Logical>) {
        if self.mode != CaptureMode::RecordArea {
            // 导出要真的裁像素：整屏帧的像素可能还在异步补，这里先补到位
            // （用户从按下快捷键到按 Enter，通常早就补完了，这一步是兜底）。
            self.ensure_frame_pixels();
        }
        if self.mode == CaptureMode::RecordArea {
            // 选区是窗口坐标，录屏要全局坐标。
            let (ox, oy) = self.display_origin;
            let region = if rect.is_empty() {
                None
            } else {
                Some((
                    rect.origin.x + ox,
                    rect.origin.y + oy,
                    rect.size.width,
                    rect.size.height,
                ))
            };
            self.end_capture();
            self.toggle_recording(region);
            return;
        }
        tracing::debug!("提交选区");
        self.persist_document(rect);
        let Some(mut cropped) = self.composed_frame(rect, true) else {
            tracing::warn!("选区为空或越界");
            self.end_capture();
            return;
        };
        // 区域/窗口截图抓帧时不含系统指针；只有最终成品按偏好补一次。
        // 编辑覆盖层上始终只显示系统原生指针，避免预览里出现双光标。
        if self.settings.capture_cursor && self.mode != CaptureMode::Full {
            if let Some(cursor) = self.pending_cursor.as_ref() {
                cropped = composite_cursor(
                    cropped,
                    cursor,
                    (
                        self.display_origin.0 + rect.origin.x,
                        self.display_origin.1 + rect.origin.y,
                    ),
                    self.scale,
                );
            }
        }
        if let Some(preview) = self.commit_frame(cropped) {
            self.show_result_preview(event_loop, preview);
        }
    }

    /// 把一张成品交出去：复制到剪贴板 + 按偏好落盘，然后收窗口。
    /// 长图没有经过覆盖层，所以单独抽出来复用这一段。
    /// 返回 `Some(frame)` 表示这张图在提交前被后处理改过（目前只有带壳），
    /// 调用方应该把改后的成品钉成预览，别让用户只看到文件落盘。
    fn commit_frame(&mut self, cropped: Frame) -> Option<Frame> {
        let post = std::mem::replace(&mut self.post, PostProcess::None);
        let mut preview = None;
        let cropped = match post {
            PostProcess::None => cropped,
            PostProcess::Shell => {
                match fraqon_overlay::shell::wrap(&cropped, self.settings.shell_model) {
                    Some(shell) => {
                        preview = Some(shell.clone());
                        shell
                    }
                    None => {
                        tracing::warn!("套壳失败，退回原图");
                        cropped
                    }
                }
            }
            PostProcess::Ocr | PostProcess::Translate => {
                self.finish_text(cropped, post);
                return None;
            }
        };

        if self.settings.copy_after_capture {
            let started = Instant::now();
            match crate::output::write_tiff(&cropped) {
                Ok(()) => tracing::info!(
                    "已复制 {:.0}×{:.0} 到剪贴板（TIFF），耗时 {:?}",
                    cropped.size.width,
                    cropped.size.height,
                    started.elapsed()
                ),
                Err(err) => tracing::error!("写剪贴板失败：{err}"),
            }
        } else {
            tracing::debug!("偏好关闭了自动复制，跳过剪贴板");
        }

        if !self.settings.auto_save {
            tracing::debug!("偏好关闭了自动保存");
            self.end_capture();
            return preview;
        }

        // 编码几十毫秒，放后台：编完落盘，PNG 还要追加进同一个剪贴板条目。
        // 用户中途改了目录/格式，这一张仍按「松手那一刻」的设置走，行为可预期。
        let settings = self.settings.clone();
        let proxy = self.proxy.clone();
        std::thread::spawn(move || {
            match crate::output::encode(&cropped, settings.format, settings.quality) {
                Ok(bytes) => {
                    match crate::output::save(&bytes, &settings) {
                        Ok(saved) => tracing::info!("已保存 {}", saved.path.display()),
                        Err(err) => tracing::warn!("落盘失败：{err}"),
                    }
                    // 只有 PNG 能无缝补进剪贴板：条目已声明 TIFF，PNG 是同一个图。
                    if settings.copy_after_capture && settings.format == SaveFormat::Png {
                        let _ = proxy.send_event(AppEvent::Encoded(bytes));
                    }
                }
                Err(err) => tracing::error!("图片编码失败：{err}"),
            }
        });
        self.end_capture();
        preview
    }
}

impl ApplicationHandler<AppEvent> for App {
    fn resumed(&mut self, event_loop: &ActiveEventLoop) {
        if self.tray.is_none() {
            self.setup();
        }
        // 开发/演示用：带 `--prefs` 启动就直接打开偏好设置（供审查/回归用）；
        // `--prefs-tab=about` 可指定页签，省得每次手动点。
        if std::env::args().any(|arg| arg == "--prefs")
            || std::env::args().any(|arg| arg.starts_with("--prefs-tab="))
        {
            let tab = std::env::args()
                .find_map(|arg| arg.strip_prefix("--prefs-tab=").map(str::to_string))
                .and_then(|name| match name.as_str() {
                    "capture" => Some(PrefsTab::Capture),
                    "effects" => Some(PrefsTab::Effects),
                    "output" => Some(PrefsTab::Output),
                    "annotate" => Some(PrefsTab::Annotate),
                    "text" => Some(PrefsTab::Text),
                    "about" => Some(PrefsTab::About),
                    _ => None,
                })
                .unwrap_or(PrefsTab::General);
            self.open_prefs_tab(event_loop, tab);
        }
        // 联调钩子：`--open-doc=/path/to/x.fraqon` 直接打开标注文档。
        if let Some(path) =
            std::env::args().find_map(|arg| arg.strip_prefix("--open-doc=").map(str::to_owned))
        {
            self.open_document_path(event_loop, std::path::Path::new(&path));
        }
        // 验收钩子：`--ocr-file=/path/img.png` 直接跑一遍 OCR 流程。
        // 环境变量同样支持，方便脚本里用。
        let ocr_file = std::env::args()
            .find_map(|arg| arg.strip_prefix("--ocr-file=").map(str::to_owned))
            .or_else(|| {
                std::env::var_os("FRAQON_OCR_FILE").map(|p| p.to_string_lossy().into_owned())
            });
        let tr_file = std::env::args()
            .find_map(|arg| arg.strip_prefix("--tr-file=").map(str::to_owned))
            .or_else(|| {
                std::env::var_os("FRAQON_TR_FILE").map(|p| p.to_string_lossy().into_owned())
            });
        if let Some(path) = ocr_file {
            self.dev_text_file(std::path::PathBuf::from(path), PostProcess::Ocr);
        } else if let Some(path) = tr_file {
            self.dev_text_file(std::path::PathBuf::from(path), PostProcess::Translate);
        }
        // 联调钩子：`FRAQON_NOTICE=…` 直接显示一条页内提示（截图验证用）。
        if let Ok(message) = std::env::var("FRAQON_NOTICE") {
            self.show_prefs_notice(&message);
        }
        // 开发/演示用：带 `--capture` 启动就直接截一张，不用按 F1。
        if std::env::args().any(|arg| arg == "--shotlib") {
            self.shot_library(event_loop);
        }
        if std::env::args().any(|arg| arg == "--capture") && self.window.is_none() {
            self.trigger_at = Some(Instant::now());
            self.begin_capture(event_loop, CaptureMode::Area);
        }
        if std::env::args().any(|arg| arg == "--capture-multi") && self.window.is_none() {
            self.trigger_at = Some(Instant::now());
            self.begin_capture(event_loop, CaptureMode::Multi);
        }
        if std::env::args().any(|arg| arg == "--capture-long") && self.window.is_none() {
            self.trigger_at = Some(Instant::now());
            self.begin_capture(event_loop, CaptureMode::Long);
        }
        if std::env::args().any(|arg| arg == "--capture-last") && self.window.is_none() {
            self.trigger_at = Some(Instant::now());
            self.begin_capture(event_loop, CaptureMode::LastRegion);
        }
        if std::env::args().any(|arg| arg == "--capture-preset") && self.window.is_none() {
            self.trigger_at = Some(Instant::now());
            self.begin_capture(event_loop, CaptureMode::Preset);
        }
        if std::env::args().any(|arg| arg == "--capture-window") && self.window.is_none() {
            self.trigger_at = Some(Instant::now());
            self.begin_capture(event_loop, CaptureMode::WindowUnderCursor);
        }
        // 新功能的验收钩子：不按键也能各跑一遍。
        if std::env::args().any(|arg| arg == "--delay-full") {
            self.post = PostProcess::None;
            self.schedule_capture_after(event_loop, CaptureMode::Full, 3);
        }
        if std::env::args().any(|arg| arg == "--record") {
            self.toggle_recording(None);
        }
        if std::env::args().any(|arg| arg == "--audio") {
            self.toggle_audio();
        }
        if std::env::args().any(|arg| arg == "--text-demo") {
            self.open_text_panel(
                event_loop,
                "OCR 窗口",
                concat!(
                    "这是一段用来验收结果窗的示例文本。\n\n",
                    "Fraqon 把 OCR 结果放进这个窗口：可以滚动，可以 Cmd+C 复制全部，",
                    "也可以点左下角的「复制全部」按钮。\n\n",
                    "第二段故意留得长一点，用来检查自动换行：当一行超过窗口宽度时，",
                    "字符会折到下一行。中文不需要断词，英文长串按字符硬切，",
                    "这样既不会撑破窗口，也不会出现横向滚动条。\n\n",
                    "第三段检查纵向滚动，下面这些行只是占位：\n",
                    "· 行一\n· 行二\n· 行三\n· 行四\n· 行五\n· 行六\n",
                    "· 行七\n· 行八\n· 行九\n· 行十\n\n结束。"
                )
                .to_owned(),
                false,
                false,
                false,
            );
        }
        if std::env::args().any(|arg| arg == "--record-area") {
            self.schedule_capture(event_loop, CaptureMode::RecordArea);
        }
        if std::env::args().any(|arg| arg == "--pinlib") {
            self.pin_library(event_loop);
        }
        if std::env::args().any(|arg| arg == "--frame") {
            self.begin_post(
                event_loop,
                CaptureMode::WindowUnderCursor,
                PostProcess::Shell,
            );
        }
        if std::env::args().any(|arg| arg == "--ocr") {
            self.begin_post(event_loop, CaptureMode::Area, PostProcess::Ocr);
        }
        if std::env::args().any(|arg| arg == "--translate") {
            self.begin_post(event_loop, CaptureMode::Area, PostProcess::Translate);
        }
    }

    fn window_event(
        &mut self,
        event_loop: &ActiveEventLoop,
        id: winit::window::WindowId,
        event: WindowEvent,
    ) {
        if self
            .long_click_window
            .as_ref()
            .is_some_and(|window| window.id() == id)
        {
            match event {
                WindowEvent::MouseInput {
                    state: ElementState::Pressed,
                    button: MouseButton::Left,
                    ..
                } => {
                    if let Some((gx, gy)) = global_cursor_points() {
                        let (ox, oy) = self.display_origin;
                        let scale = self.scale as f32;
                        let at = (((gx - ox) as f32) * scale, ((gy - oy) as f32) * scale);
                        let (vw, vh) = self.renderer.as_ref().map(|r| r.size()).unwrap_or((1, 1));
                        if let Some(button) = fraqon_overlay::annotate::hit_long_bar(
                            vw as f32,
                            vh as f32,
                            self.scene.selection,
                            scale,
                            at,
                        ) {
                            match button {
                                fraqon_overlay::annotate::LongButton::Close => self.cancel_long(),
                                fraqon_overlay::annotate::LongButton::Ocr => {
                                    self.ocr_long(event_loop)
                                }
                                fraqon_overlay::annotate::LongButton::Save => self.save_long(),
                                fraqon_overlay::annotate::LongButton::Done => {
                                    self.finish_long(event_loop)
                                }
                            }
                        }
                    }
                }
                WindowEvent::MouseWheel { delta, .. } => {
                    // 小工具条窗是 key window，即使光标在选区里，滚轮也会
                    // 先送到这里；必须原样交给主覆盖层的同一条转发路径，
                    // 否则看起来就是「长截图完全滚不动」。
                    self.long_wheel(delta);
                }
                WindowEvent::KeyboardInput { event, .. }
                    if event.state == ElementState::Pressed =>
                {
                    if event.physical_key
                        == winit::keyboard::PhysicalKey::Code(winit::keyboard::KeyCode::Escape)
                    {
                        self.cancel_long();
                    } else if event.logical_key == Key::Named(NamedKey::Enter) {
                        self.finish_long(event_loop);
                    }
                }
                _ => {}
            }
            return;
        }
        // 下拉面板是独立小窗：自成一摊，不能落到覆盖层状态机上。
        if self.menu.as_ref().is_some_and(|m| m.window.id() == id) {
            self.menu_event(event_loop, event);
            return;
        }
        // 偏好窗口自己一套事件；先认领，别落到贴图/覆盖层上。
        if self.prefs.as_ref().is_some_and(|p| p.window.id() == id) {
            self.prefs_event(event_loop, event);
            return;
        }
        // 贴图库 / 文字结果窗：自己一套事件。
        if self.panel.as_ref().is_some_and(|p| p.window.id() == id) {
            self.panel_event(event);
            return;
        }
        // 贴图窗是独立窗口，事件不能落到覆盖层那套状态机上。
        if self
            .window
            .as_ref()
            .is_none_or(|overlay| overlay.id() != id)
        {
            self.pin_event(id, event);
            return;
        }
        match event {
            WindowEvent::Resized(size) => {
                self.size = size;
                if let Some(presenter) = self.presenter.as_mut() {
                    presenter.resize(size.width.max(1), size.height.max(1), self.scale);
                }
                self.renderer = Some(OverlayRenderer::new(size.width, size.height));
                self.scrim_dirty = true;
                self.patch_last = None;
                self.snap_last = None;
                if let (Some(backdrop), Some(renderer)) =
                    (self.scene.backdrop.as_ref(), self.renderer.as_mut())
                {
                    renderer.set_backdrop(Some(backdrop));
                }
                self.redraw();
            }
            WindowEvent::RedrawRequested => self.paint(),
            WindowEvent::CursorMoved { position, .. } => {
                self.scene.cursor = (position.x as f32, position.y as f32);
                // 长截图期间只更新光标，不跑编辑态分支；否则每次移动都会
                // sync_annotate_view，把完整工具栏重新拉出来。
                if self.long.is_some() {
                    return;
                }
                if self.editing() {
                    let p = self.to_logical(position);
                    if self.toolbar_drag.is_some() {
                        self.drag_toolbar(p);
                        self.scene.hover = self.hit_toolbar(position);
                        self.update_cursor(position);
                        self.redraw();
                        return;
                    }
                    if self.resize_handle.is_some()
                        && let Some(start) = self.resize_from
                        && let Some(handle) = self.resize_handle
                    {
                        self.selection_logical = Some(self.resize_rect(start, handle, p));
                        self.scene.selection = self.to_skia(self.selection_logical.unwrap());
                        self.sync_annotate_view();
                        self.redraw();
                        return;
                    }
                    self.update_cursor(position);
                    if let Some((start, base)) = self.frame_move {
                        let vw = (self.size.width as f64 / self.scale).max(1.0);
                        let vh = (self.size.height as f64 / self.scale).max(1.0);
                        let x = (base.origin.x + p.x - start.x)
                            .clamp(0.0, (vw - base.size.width).max(0.0));
                        let y = (base.origin.y + p.y - start.y)
                            .clamp(0.0, (vh - base.size.height).max(0.0));
                        let rect = Rect::new(x, y, base.size.width, base.size.height);
                        self.selection_logical = Some(rect);
                        self.scene.selection = self.to_skia(rect);
                        self.sync_annotate_view();
                        self.redraw();
                        return;
                    }
                    if self.drawing
                        && let Some(sel) = self.selection_logical
                    {
                        self.annotator
                            .drag(Point::new(p.x - sel.left(), p.y - sel.top()));
                    }
                    if self.style_open
                        && let Some(row) = self.style_drag
                        && let Some(sel) = self.selection_logical
                    {
                        let vw = (self.size.width as f64 / self.scale) as f32;
                        let vh = (self.size.height as f64 / self.scale) as f32;
                        let selection = skia_safe::Rect::from_ltrb(
                            sel.left() as f32,
                            sel.top() as f32,
                            sel.right() as f32,
                            sel.bottom() as f32,
                        );
                        if let Some(style) = fraqon_overlay::annotate::style_slider_value(
                            vw,
                            vh,
                            selection,
                            row,
                            p.x as f32 - self.scene.toolbar_offset.0,
                            self.annotator.tool(),
                        ) {
                            self.apply_style_hit(style);
                        }
                    }
                    self.scene.hover = self.hit_toolbar(position);
                    self.sync_annotate_view();
                } else {
                    let p = self.to_logical(position);
                    if let Some(rect) = self.selection.drag_to(p) {
                        self.scene.selection = self.to_skia(rect);
                    }
                    self.refresh_pick(p);
                }
                self.redraw();
            }
            WindowEvent::MouseWheel { delta, .. } if self.long.is_some() => {
                self.long_wheel(delta);
            }
            WindowEvent::MouseWheel { delta, .. } if self.editing() => {
                // Ctrl+滚轮（系统缩放/横向滚动）也算组合操作。
                self.control_tap_pending = false;
                self.control_tap_at = None;
                self.stop_control_probe();
                if self.style_open {
                    return;
                }
                let steps = match delta {
                    MouseScrollDelta::LineDelta(_, y) => y,
                    MouseScrollDelta::PixelDelta(pos) => (pos.y as f32) / 40.0,
                };
                let dir = if steps > 0.0 {
                    1
                } else if steps < 0.0 {
                    -1
                } else {
                    0
                };
                if dir != 0
                    && let Some(sel) = self.selection_logical
                {
                    let p = self.to_logical(PhysicalPosition::new(
                        f64::from(self.scene.cursor.0),
                        f64::from(self.scene.cursor.1),
                    ));
                    let at = Point::new(p.x - sel.left(), p.y - sel.top());
                    if self.annotator.adjust_step_number_at(at, dir) {
                        self.sync_annotate_view();
                        self.redraw();
                    }
                }
            }
            WindowEvent::CursorLeft { .. } => {
                if let Some(window) = self.window.as_ref() {
                    window.set_cursor(CursorIcon::Default);
                }
                self.last_cursor = Some(CursorKind::Arrow);
                self.scene.cursor_kind = CursorKind::Arrow;
            }
            WindowEvent::MouseInput {
                state,
                button: MouseButton::Left,
                ..
            } => match state {
                ElementState::Pressed => {
                    // Ctrl+点击不算独立按 Control，不切工具栏。
                    self.control_tap_pending = false;
                    self.control_tap_at = None;
                    self.stop_control_probe();
                    let at = PhysicalPosition::new(
                        f64::from(self.scene.cursor.0),
                        f64::from(self.scene.cursor.1),
                    );
                    if self.long.is_some() {
                        let vw = self.size.width as f32;
                        let vh = self.size.height as f32;
                        if let Some(button) = fraqon_overlay::annotate::hit_long_bar(
                            vw,
                            vh,
                            self.scene.selection,
                            self.scale as f32,
                            (at.x as f32, at.y as f32),
                        ) {
                            match button {
                                fraqon_overlay::annotate::LongButton::Close => {
                                    self.cancel_long();
                                }
                                fraqon_overlay::annotate::LongButton::Ocr => {
                                    self.ocr_long(event_loop);
                                }
                                fraqon_overlay::annotate::LongButton::Save => self.save_long(),
                                fraqon_overlay::annotate::LongButton::Done => {
                                    self.finish_long(event_loop);
                                }
                            }
                        }
                        self.redraw();
                        return;
                    } else if self.editing() {
                        if !self.begin_resize(at) {
                            self.edit_press(event_loop, at);
                        }
                    } else if self.mode == CaptureMode::Multi {
                        // 多窗口是点选，不拖框：按下只留着，松手再算。
                    } else {
                        self.selection.press(self.to_logical(at));
                        self.scene.selection = skia_safe::Rect::from_wh(0.0, 0.0);
                    }
                    self.redraw();
                }
                ElementState::Released => {
                    if self.long.is_some() {
                        return;
                    }
                    if self.editing() {
                        self.style_drag = None;
                        if self.toolbar_drag.take().is_some() {
                            // 拖完立即落盘：下次截图按同一位置出现。
                            self.settings.toolbar_offset = [
                                self.scene.toolbar_offset.0.round() as i16,
                                self.scene.toolbar_offset.1.round() as i16,
                            ];
                            self.persist();
                            tracing::info!(
                                "工具条位置已保存：({}, {})",
                                self.settings.toolbar_offset[0],
                                self.settings.toolbar_offset[1]
                            );
                            self.scene.hover = self.hit_toolbar(PhysicalPosition::new(
                                f64::from(self.scene.cursor.0),
                                f64::from(self.scene.cursor.1),
                            ));
                            self.update_cursor(PhysicalPosition::new(
                                f64::from(self.scene.cursor.0),
                                f64::from(self.scene.cursor.1),
                            ));
                            self.redraw();
                            return;
                        }
                        if self.frame_move.take().is_some() {
                            self.drawing = false;
                            self.persist_region();
                            self.update_cursor(PhysicalPosition::new(
                                f64::from(self.scene.cursor.0),
                                f64::from(self.scene.cursor.1),
                            ));
                            self.redraw();
                            return;
                        }
                        if self.resize_handle.take().is_some() {
                            self.resize_from = None;
                            self.update_cursor(PhysicalPosition::new(
                                f64::from(self.scene.cursor.0),
                                f64::from(self.scene.cursor.1),
                            ));
                            self.persist_region();
                            self.redraw();
                            return;
                        }
                        if self.drawing {
                            self.drawing = false;
                            if self.annotator.release() {
                                tracing::debug!("标注 {} 条", self.annotator.shapes().len());
                            }
                            self.sync_annotate_view();
                        }
                    } else if self.mode == CaptureMode::Multi {
                        self.toggle_multi();
                    } else if let Some(rect) = self.selection.release() {
                        if self.mode == CaptureMode::Long {
                            self.begin_long_capture(rect, event_loop);
                        } else if self.mode == CaptureMode::RecordArea {
                            // 录屏选区松手即开录，不能进标注态，否则会弹出截图工具栏。
                            self.commit(event_loop, rect);
                        } else {
                            self.enter_edit(rect);
                        }
                    } else if self.settings.snap_windows
                        && let Some(rect) = self.window_under_cursor()
                    {
                        // 唤醒后没产生 CursorMoved 时 snap 可能还空着；点击再按
                        // 光标位置补一次，别把「点窗口选中」退化成取消。
                        self.enter_edit(rect);
                    } else {
                        // 单击不拖拽：当作取消，别留一个 0 尺寸选区挂着。
                        self.end_capture();
                    }
                    self.redraw();
                }
            },
            WindowEvent::ModifiersChanged(modifiers) => {
                let state = modifiers.state();
                let was_control = self.modifiers.control_key();
                let is_control = state.control_key();
                self.modifiers = state;
                if is_control && !was_control {
                    // Control 按下：先只记一笔，等松开时再决定。
                    self.control_tap_pending = true;
                    self.control_tap_at = Some(Instant::now());
                    self.start_control_probe();
                } else if !is_control && was_control {
                    self.finish_control_tap();
                }
            }
            WindowEvent::Ime(ime) => match ime {
                Ime::Commit(text) => {
                    tracing::debug!("IME commit: {text:?}");
                    self.annotator.insert_text(&text);
                    self.sync_annotate_view();
                    self.redraw();
                }
                Ime::Preedit(text, _) => {
                    tracing::debug!("IME preedit: {text:?}");
                    self.annotator.set_preedit(&text);
                    self.sync_annotate_view();
                    self.redraw();
                }
                _ => {}
            },
            WindowEvent::KeyboardInput { event, .. } => match event.state {
                ElementState::Pressed => {
                    tracing::trace!(
                        "键 {:?} text={:?} typing={}",
                        event.logical_key,
                        event.text,
                        self.annotator.is_typing()
                    );
                    self.handle_key(
                        event_loop,
                        &event.logical_key,
                        event.text.as_deref(),
                        physical_char(&event.physical_key),
                    );
                }
                ElementState::Released => self.handle_key_release(&event.logical_key),
            },
            WindowEvent::Focused(false) => {
                self.control_tap_pending = false;
                self.control_tap_at = None;
                self.stop_control_probe();
                self.stop_control_probe();
            }
            WindowEvent::CloseRequested => self.end_capture(),
            _ => {}
        }
        // 事件循环要一直活着等热键，不能因为窗口没了就退出。
        let _ = event_loop;
    }

    fn user_event(&mut self, event_loop: &ActiveEventLoop, event: AppEvent) {
        match event {
            AppEvent::Hotkey => self.schedule_capture(event_loop, CaptureMode::Area),
            AppEvent::HotkeyMode(mode) => self.schedule_capture(event_loop, mode),
            AppEvent::DragFinished(accepted) => {
                // 拖到别的应用并成功落点后，截图覆盖层就没有继续存在的意义了；
                // 文档编辑窗保留，避免把用户正在改的 .fraqon 直接关掉。
                if accepted && self.document_path.is_none() {
                    tracing::info!("拖拽已落点，自动关闭截图覆盖层");
                    self.end_capture();
                }
            }
            AppEvent::TogglePins => self.toggle_pins(),
            AppEvent::Menu(MenuAction::Capture) => {
                self.schedule_capture(event_loop, CaptureMode::Area)
            }
            AppEvent::ProbeTray => {
                let rect = self.tray.as_ref().and_then(|t| t.rect());
                tracing::info!("托盘矩形：{rect:?}");
                // 启动时 status item 还没布局，`rect()` 会是 0 宽；别把它当绳锚点。
                if rect.is_some_and(|r| r.size.width > 0 && r.size.height > 0) {
                    self.tray_rect = rect;
                }
                tracing::info!("托盘矩形（事件循环后）：物理 {rect:?}");
                if let Some(rect) = rect
                    && std::env::var_os("FRAQON_SHOWMENU").is_some()
                {
                    self.toggle_menu(event_loop, rect);
                }
            }
            AppEvent::TrayClick(rect) => {
                self.tray_rect = Some(rect);
                // 点图标是要看下拉菜单：晾衣绳先收，别两根叠在一起。
                if self.panel.as_ref().is_some_and(|panel| panel.is_shelf()) {
                    self.close_panel();
                }
                self.toggle_menu(event_loop, rect);
            }
            AppEvent::TrayHover(true, rect) => {
                self.tray_rect = Some(rect);
                // 只认「鼠标停在图标上」：其它面板 / 菜单开着时不再垂绳。
                if self.panel.is_none() && self.menu.is_none() && self.prefs.is_none() {
                    self.shelf(event_loop);
                }
            }
            AppEvent::TrayHover(false, rect) => {
                self.tray_rect = Some(rect);
                // 不要在这里立刻收：光标可能正从图标往绳上走。
                // 40ms 一次的热边轮询会判断它到底进没进窗口。
            }
            AppEvent::Menu(MenuAction::CaptureLong) => {
                self.schedule_capture(event_loop, CaptureMode::Long)
            }
            AppEvent::Menu(MenuAction::CaptureMulti) => {
                self.schedule_capture(event_loop, CaptureMode::Multi)
            }
            AppEvent::Menu(MenuAction::PinClipboard) => self.pin_from_clipboard(event_loop),
            AppEvent::Menu(MenuAction::DelayFull) => {
                // 延时动作固定等 3 秒：这个入口本身就是「给我时间摆画面」。
                // 和 begin_post 一样，先看有没有会话；否则托盘在标注态点延时，
                // post 会被提前改成 None，当前这张图的提交方式就丢了。
                if self.capture_busy() {
                    tracing::debug!("已有会话在跑，忽略延时整屏触发");
                } else {
                    self.post = PostProcess::None;
                    self.schedule_capture_after(event_loop, CaptureMode::Full, 3);
                }
            }
            AppEvent::Menu(MenuAction::Frame) => self.begin_post(
                event_loop,
                CaptureMode::WindowUnderCursor,
                PostProcess::Shell,
            ),
            AppEvent::Menu(MenuAction::Ocr) => {
                self.begin_post(event_loop, CaptureMode::Area, PostProcess::Ocr)
            }
            AppEvent::Menu(MenuAction::Translate) => {
                self.begin_post(event_loop, CaptureMode::Area, PostProcess::Translate)
            }
            AppEvent::Menu(MenuAction::Record) => self.toggle_recording(None),
            AppEvent::Menu(MenuAction::RecordPause) => self.toggle_record_pause(),
            AppEvent::Menu(MenuAction::RecordArea) => {
                // 已经在录就当成「停」，否则框一块新的。
                if self.recorder.is_some() {
                    self.toggle_recording(None);
                } else {
                    self.schedule_capture(event_loop, CaptureMode::RecordArea);
                }
            }
            AppEvent::Menu(MenuAction::Audio) => self.toggle_audio(),
            AppEvent::Menu(MenuAction::PinLib) => self.pin_library(event_loop),
            AppEvent::Menu(MenuAction::Clipboard) => {
                if self
                    .panel
                    .as_ref()
                    .is_some_and(|panel| panel.is_clipboard())
                {
                    self.close_panel();
                } else {
                    self.clipboard_panel(event_loop);
                }
            }
            AppEvent::Menu(MenuAction::Shelf) => self.shelf(event_loop),
            AppEvent::Menu(MenuAction::OpenDocument) => self.open_document(event_loop),
            AppEvent::Menu(MenuAction::Search) => self.open_search(event_loop),
            AppEvent::Menu(MenuAction::Palette) => self.open_palette(event_loop),
            AppEvent::Menu(MenuAction::NewNote) => self.open_note(event_loop),
            AppEvent::PaletteRun(index) => self.run_palette(event_loop, index),
            AppEvent::OpenMarket => self.open_market(event_loop),
            AppEvent::CheckUpdate => self.check_update(false),
            AppEvent::CheckPluginUpdates => self.check_plugin_updates(),
            AppEvent::UpdateInstall(release) => {
                tracing::info!("开始下载更新 {}", release.version);
                self.set_update_ui(UpdateInfo {
                    state: UpdateState::Downloading,
                    version: release.version.clone(),
                    progress: 0.0,
                    message: String::new(),
                });
                let proxy = self.proxy.clone();
                std::thread::spawn(move || {
                    let version = release.version.clone();
                    let progress_proxy = proxy.clone();
                    let result = crate::updates::prepare_with_progress(&release, move |pct| {
                        let _ = progress_proxy.send_event(AppEvent::UpdateProgress(pct));
                    })
                    .map(|app| (app, version));
                    let _ = proxy.send_event(AppEvent::UpdateReady(result));
                });
            }
            AppEvent::UpdateProgress(pct) => {
                if self.update_info.state == UpdateState::Downloading {
                    self.update_info.progress = pct.clamp(0.0, 100.0);
                    self.refresh_update_ui();
                }
            }
            AppEvent::UpdateReady(result) => match result {
                Ok((app, version)) => {
                    self.update_info.progress = 100.0;
                    self.update_info.state = UpdateState::Installing;
                    self.refresh_update_ui();
                    self.start_update(event_loop, app, version);
                }
                Err(err) => {
                    tracing::error!("更新包准备失败：{err}");
                    self.update_failed(&format!("更新失败：{err}"));
                }
            },
            AppEvent::PluginUpdates(list) => {
                if list.is_empty() {
                    tracing::info!("插件更新检查：已是最新");
                } else {
                    let names = list
                        .iter()
                        .map(|item| format!("{} v{} → v{}", item.name, item.old, item.new))
                        .collect::<Vec<_>>()
                        .join("、");
                    tracing::info!("插件更新检查：{} 个可升级（{names}）", list.len());
                    let signature = list
                        .iter()
                        .map(|item| format!("{}::{}", item.name, item.new))
                        .collect::<Vec<_>>()
                        .join("|");
                    if self.settings.plugin_update_seen != signature {
                        notify(
                            "Fraqon",
                            &format!("有 {} 个插件可升级：{}", list.len(), names),
                        );
                        self.settings.plugin_update_seen = signature;
                        self.persist();
                    }
                }
                if list.is_empty() && !self.settings.plugin_update_seen.is_empty() {
                    self.settings.plugin_update_seen.clear();
                    self.persist();
                }
                self.plugin_updates = list;
            }
            AppEvent::Guide => self.show_guide(event_loop),
            AppEvent::UpdateChecked(result) => self.show_update(event_loop, result),
            AppEvent::MarketLoaded(result) => self.show_market(event_loop, result),
            AppEvent::MarketInstall(index) => self.install_market(index),
            AppEvent::MarketConfirm(index) => self.confirm_market(event_loop, index),
            AppEvent::MarketInstalled {
                name,
                upgraded,
                result,
            } => match result {
                Ok(path) => {
                    let action = if upgraded {
                        "已升级插件"
                    } else {
                        "已安装插件"
                    };
                    tracing::info!("{action}：{name} -> {path}");
                    notify("Fraqon", &format!("{action}：{name}"));
                    self.rescan_plugins();
                    self.check_plugin_updates();
                    self.check_plugin_updates();
                }
                Err(err) => {
                    tracing::error!("插件 {name} 安装失败：{err}");
                    notify("Fraqon", &format!("安装失败：{err}"));
                }
            },
            AppEvent::ShelfRefresh => {
                if let Some(panel) = self.panel.as_ref() {
                    panel.window.request_redraw();
                }
            }
            AppEvent::Menu(MenuAction::Reveal) => crate::output::reveal_dir(&self.settings),
            AppEvent::TextResult {
                title,
                body,
                continuous,
                fixed,
                generation,
            } => {
                if generation != self.text_generation {
                    // 用户关窗后，线程里已经跑完、但事件还在路上的旧结果：
                    // 不能再把结果窗拉起来。新触发的 OCR 用的是新代数，不受影响。
                    tracing::info!(
                        "丢弃上一代 OCR 结果（gen {generation} != {}）",
                        self.text_generation
                    );
                } else {
                    let append = self.text_open && continuous;
                    self.open_text_panel(event_loop, title, body, continuous, fixed, append);
                }
            }
            AppEvent::TextFinished => {
                self.ocr_busy = false;
                // 上一单可能因为关窗被取消；队列里若已有新触发的任务，从干净状态接着跑。
                self.ocr_cancel.store(false, Ordering::Relaxed);
                self.start_next_text_job();
            }
            AppEvent::LongDone(result) => self.handle_long_done(event_loop, result),
            AppEvent::LongStep(result) => self.handle_long_step(event_loop, result),
            AppEvent::LongGlobalClick(gx, gy) => {
                if self.long.is_some() {
                    let (ox, oy) = self.display_origin;
                    let scale = self.scale as f32;
                    let at = (((gx - ox) as f32) * scale, ((gy - oy) as f32) * scale);
                    let (vw, vh) = self.renderer.as_ref().map(|r| r.size()).unwrap_or((1, 1));
                    if let Some(button) = fraqon_overlay::annotate::hit_long_bar(
                        vw as f32,
                        vh as f32,
                        self.scene.selection,
                        scale,
                        at,
                    ) {
                        match button {
                            fraqon_overlay::annotate::LongButton::Close => self.cancel_long(),
                            fraqon_overlay::annotate::LongButton::Ocr => self.ocr_long(event_loop),
                            fraqon_overlay::annotate::LongButton::Save => self.save_long(),
                            fraqon_overlay::annotate::LongButton::Done => {
                                self.finish_long(event_loop)
                            }
                        }
                    }
                }
            }
            // 全局监听兜底：覆盖层没接住时，滚轮也能转给目标进程。
            AppEvent::LongScroll(pixels) => {
                if self.long.is_some() {
                    // 滚轮已经原生落到目标窗口，无需再合成一次。这里只记录
                    // 滚动活动，停手后抓最后一帧参与拼接。
                    let _ = pixels;
                    let now = Instant::now();
                    self.long_last_scroll = Some(now);
                    let due = now + std::time::Duration::from_millis(80);
                    self.long_due = Some(self.long_due.map_or(due, |at| at.min(due)));
                }
            }
            AppEvent::LongGlobalKey(code) => {
                if self.long.is_some() {
                    if code == 53 {
                        self.cancel_long();
                    } else if code == 36 || code == 76 {
                        self.finish_long(event_loop);
                    }
                }
            }
            AppEvent::Menu(MenuAction::Preferences) => self.open_prefs(event_loop),
            AppEvent::OpenPrefs(tab) => self.open_prefs_tab(event_loop, tab),
            AppEvent::NewNote => self.open_note(event_loop),
            // 弹窗热键都是开关：开着再按一次就收起，不重新建窗。
            AppEvent::Search => {
                if self.panel.as_ref().is_some_and(|panel| panel.is_search()) {
                    self.close_panel();
                } else {
                    self.open_search(event_loop);
                }
            }
            AppEvent::Palette => {
                if self
                    .panel
                    .as_ref()
                    .is_some_and(|panel| panel.is_palette() || panel.is_market())
                {
                    self.close_panel();
                } else {
                    self.open_palette(event_loop);
                }
            }
            AppEvent::PluginHotkey(id) => {
                let slot = self.plugin_hotkey_map.get((id - 1000) as usize).cloned();
                if let Some((plugin, command)) = slot {
                    self.run_plugin_command(&plugin, &command);
                } else {
                    tracing::info!("插件热键 {id} 没有对应命令");
                }
            }
            AppEvent::PluginDone { title, result } => match result {
                Ok(out) if !out.is_empty() => self.open_text_panel(
                    event_loop,
                    "插件输出",
                    format!("{title}\n\n{out}"),
                    false,
                    false,
                    false,
                ),
                Ok(_) => tracing::info!("插件 {title} 没有输出"),
                Err(err) => {
                    tracing::error!("插件 {title} 失败：{err}");
                    notify("Fraqon", &format!("插件 {title} 失败：{err}"));
                }
            },
            AppEvent::IndexText(text) => {
                crate::search::add(&mut self.search, &text);
                tracing::info!("全文索引 +1 条（共 {} 条）", self.search.len());
            }
            AppEvent::PinZoom => {
                self.pin_zoom_scheduled = false;
                self.flush_pin_zoom();
            }
            AppEvent::Menu(MenuAction::Quit) => event_loop.exit(),
            AppEvent::Frame(result) => self.handle_frame(event_loop, result),
            AppEvent::FramePixels(rgba) => self.handle_frame_pixels(rgba),
            AppEvent::WindowClean(result) => match result {
                Ok(clean) => {
                    tracing::debug!(
                        "并行窗口图就绪 {}×{}",
                        clean.1.size.width,
                        clean.1.size.height
                    );
                    self.window_clean = Some(clean);
                }
                Err(err) => tracing::debug!("并行窗口抓图失败：{err}"),
            },
            AppEvent::Warm(capture) => {
                tracing::info!("抓帧管线预热完成");
                self.capture = Some(capture);
            }
            AppEvent::Encoded(png) => match crate::output::append_png(&png) {
                Ok(true) => tracing::info!("PNG 已追加到剪贴板（{} KB）", png.len() / 1024),
                Ok(false) => tracing::debug!("剪贴板已被接管，跳过 PNG 追加"),
                Err(err) => tracing::warn!("追加 PNG 失败：{err}"),
            },
        }
    }

    fn about_to_wait(&mut self, event_loop: &ActiveEventLoop) {
        if let Some(at) = self.toolbar_show_at
            && Instant::now() >= at
        {
            self.toolbar_show_at = None;
            if self.editing() {
                self.scene.show_toolbar = true;
                self.scene.hover = None;
                tracing::debug!("工具条延迟弹出");
                self.redraw();
            }
        }
        if self.long.is_some() {
            // 透明洞把实时页面透出来，鼠标命中默认关掉让滚轮原生穿透；
            // 只有光标进到小工具条时打开命中，按钮才点得到。
            // 覆盖层忽略鼠标时收不到 CursorMoved，点击处理读的是缓存光标，
            // 这里每 16ms 把真实光标同步进来，点工具条才不会用旧坐标。
            if let Some((gx, gy)) = global_cursor_points() {
                let (ox, oy) = self.display_origin;
                let scale = self.scale as f64;
                let at = (((gx - ox) * scale) as f32, ((gy - oy) * scale) as f32);
                self.scene.cursor = at;
                // 小工具条也跟随悬停：只在跨到另一个按钮/离开时重绘一次，
                // 不做逐帧动画，避免透明洞里的工具条跟着闪。
                let (w, h) = self.renderer.as_ref().map(|r| r.size()).unwrap_or((1, 1));
                let hover = fraqon_overlay::annotate::hit_long_bar(
                    w as f32,
                    h as f32,
                    self.scene.selection,
                    self.scale as f32,
                    at,
                );
                if hover != self.scene.long_hover {
                    self.scene.long_hover = hover;
                    self.redraw();
                }
            }
            // 命中始终保留：滚轮由覆盖层统一接收，再按光标是否在选区内
            // 决定要不要转发给目标 App。不再来回切 hittest，避免闪烁。
            // 用 16ms 的定时把循环叫醒，才能持续轮询光标和抓帧。
            event_loop.set_control_flow(ControlFlow::WaitUntil(
                Instant::now() + std::time::Duration::from_millis(16),
            ));
        }
        if self.long.is_some()
            && !self.long_busy
            && self.long_due.is_some_and(|at| Instant::now() >= at)
        {
            tracing::debug!("长截图到点，开始抓帧");
            self.long_due = None;
            if let (Some(capture), Some(session)) = (self.capture.clone(), self.long.as_ref()) {
                self.long_busy = true;
                let window_id = session.window_id;
                let window_rect = session.window_rect;
                let (ox, oy) = self.display_origin;
                let crop = fraqon_core::geometry::Rect::<fraqon_core::Global>::new(
                    session.rect.origin.x + ox,
                    session.rect.origin.y + oy,
                    session.rect.size.width,
                    session.rect.size.height,
                );
                let proxy = self.proxy.clone();
                std::thread::spawn(move || {
                    let result = match (window_id, window_rect) {
                        (Some(id), Some(win)) => capture
                            .grab_window_region(id, win, crop)
                            .map_err(|e| e.to_string()),
                        _ => Err("长截图找不到目标窗口".to_string()),
                    };
                    let _ = proxy.send_event(AppEvent::LongStep(result));
                });
            }
        }
        self.poll_color_picker();
        // 刚录完的视频：先像系统一样浮一张缩略图，不抢前台。
        if let Some(path) = self.pending_thumb.take() {
            self.show_record_thumb(event_loop, &path);
        }
        // 缩略图是后台的非激活窗，收不到 mouseMoved，只能自己查全局光标。
        if self.panel.as_ref().is_some_and(|p| p.is_record_thumb()) {
            let inside = self.thumb_cursor_inside();
            let close = self.thumb_cursor_on_close();
            if let Some(panel) = self.panel.as_mut() {
                panel.set_record_thumb_hover(inside, close);
            }
            if inside {
                // 鼠标停在缩略图上时先不收，离开后再给 5 秒。
                self.thumb_until = Some(Instant::now() + std::time::Duration::from_secs(5));
            }
        }
        if self.thumb_until.is_some_and(|at| Instant::now() >= at) {
            self.thumb_until = None;
            if self.panel.as_ref().is_some_and(|p| p.is_record_thumb()) {
                self.close_panel();
            }
        }
        let now = Instant::now();
        // 自动检查更新：启动后先静默查一次，之后每 24 小时一次。
        if now >= self.update_next {
            self.update_next = now + std::time::Duration::from_secs(24 * 60 * 60);
            self.check_update(true);
        }
        // 页内提示条 4 秒后自己消失，不用用户手动关。
        if let Some(at) = self.prefs_notice_at
            && now.duration_since(at) > std::time::Duration::from_secs(4)
        {
            self.prefs_notice_at = None;
            let theme = self.panel_theme();
            if let Some(prefs) = self.prefs.as_mut() {
                prefs.notice = None;
                prefs.render(&self.settings, theme);
            }
        }
        // 真正该退 Accessory 了：所有窗口都关着，且已过缓冲期。
        if let Some(at) = self.downgrade_at
            && now >= at
        {
            self.downgrade_at = None;
            if self.prefs.is_none() && self.panel.is_none() && self.menu.is_none() {
                tracing::debug!("激活策略：已退回 Accessory");
                crate::prefs::set_activation_policy(false);
            }
        }
        if self.want_exclude_panel {
            self.want_exclude_panel = false;
            self.exclude_panel(event_loop);
        }
        // 剪贴板轮询：0.8 秒一次整数比较，比任何监听都便宜。
        if now >= self.clip_next {
            self.clip_next = now + std::time::Duration::from_millis(800);
            if let Some(index) = self.history.poll(&self.settings) {
                tracing::info!("剪贴板记下一条（共 {} 条）", self.history.entries.len());
                self.refresh_clip_panel();
                // 绳正挂着：新内容接上来，旧的第一张往下掉。
                if self.panel.as_ref().is_some_and(|panel| panel.is_shelf()) {
                    let cards = self.build_shelf_cards();
                    tracing::info!("绳满员：挤掉第一张，新卡 {} 张", cards.len());
                    if let Some(panel) = self.panel.as_mut() {
                        panel.shelf_push(cards);
                    }
                }
                // 「有新内容挂上时」：新来的是图片就把绳放下来，别的类型不理。
                let fresh_image = self
                    .history
                    .entries
                    .get(index)
                    .is_some_and(|entry| entry.kind == crate::history::Kind::Image);
                if fresh_image
                    && self.settings.shelf_on_new
                    && self.panel.is_none()
                    && self.window.is_none()
                    && self.menu.is_none()
                {
                    self.shelf(event_loop);
                }
            }
        }
        // 系统截图目录：1.5 秒扫一遍，捡新落盘的图。
        if now >= self.collect_next {
            self.collect_tick();
        }
        // 晾衣绳热边：光标顶到屏幕上沿 2pt 内就把绳放下来（120 ms 一次判断）。
        if now >= self.shelf_edge_next {
            // 晾衣绳挂着时按 25 fps 重画，绳子的飘动才顺；平时 120 ms 轮询热边就够。
            let shelf_fps = self.panel.as_ref().is_some_and(|panel| panel.is_shelf());
            self.shelf_edge_next =
                now + std::time::Duration::from_millis(if shelf_fps { 40 } else { 120 });
            // 已经挂着的晾衣绳：光标移出面板就收，留在里面就一直吹风。
            if let Some(panel) = self.panel.as_mut().filter(|panel| panel.is_shelf()) {
                match global_cursor_points() {
                    Some((x, y)) if panel.shelf_pointer(x as f32, y as f32) => self.close_panel(),
                    Some(_) => {}
                    None => {}
                }
            }
        }
        // 延时截图到点了就开工；没到点就让事件循环睡到那一刻。
        if let Some((due, mode)) = self.pending
            && now >= due
        {
            self.pending = None;
            self.trigger_at = Some(now);
            self.begin_capture(event_loop, mode);
            return;
        }
        // 空闲等待。主线程必须真正阻塞，macOS 主队列才能服务，
        // SCK 的完成回调才会来（轮询会把主队列饿死，实测直接超时）。
        let mut deadline = self
            .clip_next
            .min(self.collect_next)
            .min(self.shelf_edge_next)
            .min(self.update_next);
        if let Some((due, _)) = self.pending {
            deadline = deadline.min(due);
        }
        if let Some(at) = self.thumb_until {
            deadline = deadline.min(at);
        }
        // 取色器是独立面板，颜色变化没有事件送来，开着的这段时间短轮询。
        if self.color_picker_open {
            deadline = deadline.min(Instant::now() + std::time::Duration::from_millis(60));
        }
        // 缩略图没有鼠标事件，靠 100ms 轮询全局光标画出叉号、暂停收回。
        if self.panel.as_ref().is_some_and(|p| p.is_record_thumb()) {
            deadline = deadline.min(Instant::now() + std::time::Duration::from_millis(100));
        }
        event_loop.set_control_flow(ControlFlow::WaitUntil(deadline));
    }

    fn exiting(&mut self, _event_loop: &ActiveEventLoop) {
        // 退出前把 helper 收尾，别留下还在写、没有 moov 的孤儿 mp4。
        if self.recorder.is_some() {
            self.stop_recording();
        }
        self.tray = None;
        self.menu = None;
    }
}

impl App {
    /// 刷新吸附目标与放大镜落位。只在选区态调用。
    fn refresh_pick(&mut self, at: Point<Logical>) {
        let viewport = Size::new(
            f64::from(self.size.width) / self.scale,
            f64::from(self.size.height) / self.scale,
        );
        // 没有底图时放大出来是空的，不如不画；偏好里关掉就彻底不画。
        self.scene.magnifier = self.scene.backdrop.as_ref().and_then(|_| {
            self.settings
                .magnifier
                .then(|| magnifier::layout(at, viewport, magnifier::ZOOM))
        });

        if !self.settings.snap_windows && self.mode != CaptureMode::Multi {
            self.scene.snap = None;
            return;
        }
        // 拖拽开始后吸附就失效了，`SelectionMachine` 自己会清，这里也别再画高亮。
        if !matches!(self.selection.phase(), Phase::Idle | Phase::Pressed { .. }) {
            self.scene.snap = None;
            return;
        }

        // 枚举窗口是 1 ms 级的系统调用，鼠标 120 Hz 全查没必要，40 ms 一次够跟手。
        let due = self
            .snap_checked
            .is_none_or(|last| last.elapsed() >= Duration::from_millis(40));
        if !due {
            return;
        }
        self.snap_checked = Some(Instant::now());
        let origins = self.display_origin;
        let started = Instant::now();
        // 同样把本进程的普通窗口算进来：设置窗开着时也要能吸附它。
        let rects = crate::snap::window_rects(0)
            .into_iter()
            .map(|rect| crate::snap::to_local(rect, origins))
            .collect::<Vec<Rect<Logical>>>();
        tracing::debug!(
            "窗口枚举 {} 个，{} µs",
            rects.len(),
            started.elapsed().as_micros()
        );
        self.snap_rect = snap::pick(&rects, at);
        self.selection.set_snap(self.snap_rect);
        self.scene.snap = self.snap_rect.map(|rect| self.to_skia(rect));
    }

    /// 当前该用的主题：偏好 + 系统明暗一起算。
    fn theme(&self) -> Theme {
        Theme::by_dark_mode(self.settings.theme.resolve(self.system_dark))
    }

    /// 面板用的主题：开了材质就把底色换成半透明，让下面的模糊透出来。
    fn panel_theme(&self) -> Theme {
        let theme = self.theme();
        if self.settings.material {
            // 0.78 左右的底：浅色下不会糊成白墙，深色下还压得住桌面。
            theme.translucent(200)
        } else {
            theme
        }
    }

    /// 把滑杆的新值写进设置。`Quality` 之外的两条都只影响导出。
    fn set_slider(&mut self, item: fraqon_overlay::PrefsItem, value: u8) {
        use fraqon_overlay::PrefsItem as I;
        match item {
            I::Quality => self.settings.quality = value,
            I::ShadowSize => self.settings.shadow_size = value,
            I::Corner => self.settings.corner_radius = value,
            I::PinCorner => self.settings.pin_corner = value,
            // 界面给的是「透明度」，存的还是「不透明度」，这里反过来。
            I::PinAlpha => self.settings.pin_alpha = 100 - value,
            _ => {}
        }
    }

    fn persist(&self) {
        if let Err(err) = fraqon_config::save(&self.settings) {
            tracing::warn!("保存偏好失败：{err}");
        }
    }

    /// 重建基线：把当前目录里的文件全标记成“已见”，之后只收新的。
    /// 开关从关到开、或保存目录变了，都要重来一遍。
    fn sync_collector(&mut self) {
        self.collect_seen.clear();
        self.collect_since = std::time::SystemTime::now();
        // 关着的时候连目录都不碰：桌面是受保护目录，读一次就会弹系统授权。
        if !self.settings.auto_collect {
            tracing::info!("自动收录：关闭");
            return;
        }
        let dirs = self.settings.collector_dirs();
        for dir in &dirs {
            let Ok(entries) = std::fs::read_dir(dir) else {
                continue;
            };
            for entry in entries.flatten() {
                let path = entry.path();
                if is_image_path(&path) {
                    self.collect_seen.insert(path);
                }
            }
        }
        tracing::info!(
            "自动收录：开启（{}，基线 {} 个文件）",
            dirs.iter()
                .map(|dir| dir.display().to_string())
                .collect::<Vec<_>>()
                .join("、"),
            self.collect_seen.len()
        );
    }

    /// 扫一次截图目录，把新出现的图收进剪贴板历史。
    fn collect_tick(&mut self) {
        if !self.settings.auto_collect {
            return;
        }
        self.collect_next = Instant::now() + std::time::Duration::from_millis(1500);
        let mut fresh = Vec::new();
        for dir in self.settings.collector_dirs() {
            let Ok(entries) = std::fs::read_dir(&dir) else {
                continue;
            };
            for entry in entries.flatten() {
                let path = entry.path();
                if !is_image_path(&path) {
                    continue;
                }
                if !self.collect_seen.insert(path.clone()) {
                    continue;
                }
                // 只有“应用起来之后写下的”才算新截图：省得开着应用扫一遍旧图。
                let modified = entry
                    .metadata()
                    .and_then(|meta| meta.modified())
                    .unwrap_or(std::time::SystemTime::UNIX_EPOCH);
                if modified >= self.collect_since {
                    fresh.push((modified, path));
                }
            }
        }
        if fresh.is_empty() {
            return;
        }
        // 多张一起落盘时按时间排，最后落的那张在列表最上面。
        fresh.sort_by_key(|(time, _)| *time);
        let mut added = 0;
        for (_, path) in fresh {
            let label = path
                .file_name()
                .map(|name| name.to_string_lossy().into_owned())
                .unwrap_or_else(|| path.display().to_string());
            if self
                .history
                .import_image(&path, label, self.settings.clip_keep_hours)
            {
                added += 1;
            }
        }
        if added > 0 {
            tracing::info!(
                "自动收录：+{added} 张（共 {} 条）",
                self.history.entries.len()
            );
            self.refresh_clip_panel();
        }
    }

    /// 面板上屏前的统一收尾：开了材质就先把模糊层挂上，再交给 Presenter 画。
    /// 贴图缩放节流：10ms 内只落地一次，触控板刷一串事件也只重排一次窗口。
    fn schedule_pin_zoom(&mut self) {
        let due = self
            .pin_zoom_at
            .is_none_or(|at| at.elapsed() >= std::time::Duration::from_millis(10));
        if due {
            self.pin_zoom_at = Some(std::time::Instant::now());
            self.flush_pin_zoom();
        } else if !self.pin_zoom_scheduled {
            self.pin_zoom_scheduled = true;
            let proxy = self.proxy.clone();
            std::thread::spawn(move || {
                std::thread::sleep(std::time::Duration::from_millis(10));
                let _ = proxy.send_event(AppEvent::PinZoom);
            });
        }
    }

    fn flush_pin_zoom(&mut self) {
        for pin in &mut self.pins {
            if pin.has_pending_zoom() {
                pin.flush_zoom();
            }
        }
        self.pin_zoom_at = Some(std::time::Instant::now());
    }

    /// 重扫插件目录，按停用清单分「全部」和「启用」两份。
    fn rescan_plugins(&mut self) {
        let all = crate::plugins::scan();
        self.plugins = crate::plugins::enabled(all.clone(), &self.settings.disabled_plugins);
        self.all_plugins = all;
    }

    /// 启停插件：只改配置和扫描结果，不动磁盘上的文件。
    fn toggle_plugin(&mut self, id: &str) {
        if self.settings.disabled_plugins.iter().any(|x| x == id) {
            self.settings.disabled_plugins.retain(|x| x != id);
            tracing::info!("插件已启用：{id}");
        } else {
            self.settings.disabled_plugins.push(id.to_owned());
            tracing::info!("插件已停用：{id}");
        }
        if let Err(err) = fraqon_config::save(&self.settings) {
            tracing::error!("插件开关写配置失败：{err}");
        }
        self.rescan_plugins();
    }

    fn open_note(&mut self, event_loop: &ActiveEventLoop) {
        match crate::panels::Panel::new_note(event_loop, None) {
            Some(panel) => {
                panel.window.focus_window();
                self.show_panel(panel);
                let theme = self.panel_theme();
                if let Some(panel) = self.panel.as_mut() {
                    panel.render(theme);
                }
            }
            None => tracing::error!("便签编辑窗建不出来"),
        }
    }

    /// 命令面板：内置命令在前，插件命令在后；不放进顶栏，只留命令面板入口。
    fn open_palette(&mut self, event_loop: &ActiveEventLoop) {
        // 和搜索窗一样：从别的应用唤出时先变成可激活的普通进程，窗才会拿到焦点。
        crate::prefs::set_activation_policy(true);
        use MenuAction as M;
        self.rescan_plugins();
        let mut entries: Vec<PaletteEntry> = Vec::new();
        let mut push = |title: &str, run: PaletteRun, source: &'static str| {
            entries.push(PaletteEntry {
                title: title.to_owned(),
                source,
                run,
            });
        };
        push("截图", PaletteRun::Builtin(M::Capture), "Fraqon");
        push("滚动长截图", PaletteRun::Builtin(M::CaptureLong), "Fraqon");
        push("多窗口截图", PaletteRun::Builtin(M::CaptureMulti), "Fraqon");
        push("贴图剪贴板", PaletteRun::Builtin(M::PinClipboard), "Fraqon");
        push("贴图库", PaletteRun::Builtin(M::PinLib), "Fraqon");
        push("剪贴板历史", PaletteRun::Builtin(M::Clipboard), "Fraqon");
        push("晾衣绳", PaletteRun::Builtin(M::Shelf), "Fraqon");
        push(
            "打开标注文档…",
            PaletteRun::Builtin(M::OpenDocument),
            "Fraqon",
        );
        push("新建便签", PaletteRun::Builtin(M::NewNote), "Fraqon");
        push("全局搜索", PaletteRun::Builtin(M::Search), "Fraqon");
        push("开始 / 停止录屏", PaletteRun::Builtin(M::Record), "Fraqon");
        push("偏好设置", PaletteRun::Builtin(M::Preferences), "Fraqon");
        if self.plugin_updates.is_empty() {
            push("插件市场", PaletteRun::Market, "Fraqon");
        } else {
            // 有可升级项时顶到第一条，打开面板就能看到，不用往下滚。
            entries.insert(
                0,
                PaletteEntry {
                    title: format!("插件市场（{} 个可升级）", self.plugin_updates.len()),
                    source: "Fraqon",
                    run: PaletteRun::Market,
                },
            );
        }
        for (index, plugin) in self.plugins.iter().enumerate() {
            for command in &plugin.manifest.commands {
                entries.push(PaletteEntry {
                    title: format!("{} · {}", plugin.manifest.name, command.title),
                    source: "插件",
                    run: PaletteRun::Plugin(index, command.id.clone()),
                });
            }
        }
        let disabled = self.settings.disabled_plugins.clone();
        for plugin in &self.all_plugins {
            let id = plugin.manifest.id.clone();
            let enabled = !disabled.iter().any(|x| x == &id);
            let title = if enabled {
                format!("停用插件 · {}", plugin.manifest.name)
            } else {
                format!("启用插件 · {}", plugin.manifest.name)
            };
            entries.push(PaletteEntry {
                title,
                source: "插件",
                run: PaletteRun::TogglePlugin(id),
            });
        }
        self.palette = entries;
        let rows: Vec<fraqon_overlay::clipview::Row> = self
            .palette
            .iter()
            .enumerate()
            .map(|(index, entry)| fraqon_overlay::clipview::Row {
                text: entry.title.clone(),
                // 右侧只显示来源（内置 / 插件），没有时间。
                when: String::new(),
                kind: fraqon_overlay::clipview::Kind::Text,
                thumb: None,
                index,
                source: entry.source.to_owned(),
            })
            .collect();
        tracing::info!(
            "命令面板：{} 条（插件 {} 个）",
            rows.len(),
            self.plugins.len()
        );
        match crate::panels::Panel::new_palette(event_loop, rows) {
            Some(panel) => {
                panel.window.focus_window();
                self.show_panel(panel);
                let theme = self.panel_theme();
                if let Some(panel) = self.panel.as_mut() {
                    panel.render(theme);
                }
            }
            None => tracing::error!("命令面板建不出来"),
        }
    }

    /// 执行命令面板里的第 n 条：内置的直接投递，插件的起子进程。
    fn run_palette(&mut self, event_loop: &ActiveEventLoop, index: usize) {
        let Some(entry) = self.palette.get(index).cloned() else {
            return;
        };
        self.close_panel();
        match entry.run {
            PaletteRun::Builtin(action) => {
                tracing::info!("命令面板：执行 {}", entry.title);
                // 走同一套分发，别为每种命令再写一遍分支。
                let _ = self.proxy.send_event(AppEvent::Menu(action));
                let _ = event_loop;
            }
            PaletteRun::Market => {
                self.open_market(event_loop);
            }
            PaletteRun::TogglePlugin(id) => {
                self.toggle_plugin(&id);
                let state = if self.settings.disabled_plugins.iter().any(|x| x == &id) {
                    "已停用"
                } else {
                    "已启用"
                };
                notify("Fraqon", &format!("插件{state}"));
                tracing::info!("命令面板：插件开关 {id} -> {state}");
            }
            PaletteRun::Plugin(plugin, command) => {
                let Some(plugin) = self.plugins.get(plugin).cloned() else {
                    return;
                };
                let title = format!("{} · {command}", plugin.manifest.name);
                let proxy = self.proxy.clone();
                std::thread::spawn(move || {
                    let result = crate::plugins::run(&plugin, &command).map(|(out, _)| out);
                    let _ = proxy.send_event(AppEvent::PluginDone { title, result });
                });
            }
        }
    }

    /// 全局搜索：把 OCR 索引摊成一行一条，交给搜索窗过滤。
    /// 首启权限引导窗：只在「没权限 + 没提示过」时出现。
    fn show_guide(&mut self, event_loop: &ActiveEventLoop) {
        use fraqon_overlay::clipview;
        let rows = vec![
            clipview::Row {
                text: "① 打开「屏幕与系统音频录制」，没有 Fraqon 就点 + 添加".to_owned(),
                when: String::new(),
                kind: clipview::Kind::Text,
                thumb: None,
                index: 0,
                source: String::new(),
            },
            clipview::Row {
                text: "② 选 /Applications/Fraqon.app，勾选后退出重开 Fraqon".to_owned(),
                when: String::new(),
                kind: clipview::Kind::Text,
                thumb: None,
                index: 1,
                source: String::new(),
            },
            clipview::Row {
                text: "③ 回到这里点一下，重新检查权限".to_owned(),
                when: String::new(),
                kind: clipview::Kind::Text,
                thumb: None,
                index: 2,
                source: String::new(),
            },
        ];
        crate::prefs::set_activation_policy(true);
        match crate::panels::Panel::new_guide(event_loop, rows) {
            Some(panel) => {
                panel.window.focus_window();
                self.show_panel(panel);
                let theme = self.panel_theme();
                if let Some(panel) = self.panel.as_mut() {
                    panel.render(theme);
                }
            }
            None => tracing::error!("权限引导窗建不出来"),
        }
    }

    /// 引导窗的两行：0 跳系统设置，1 重新查权限。
    fn run_guide(&mut self, index: usize) {
        match index {
            0 => {
                crate::output::open_url(
                    "x-apple.systempreferences:com.apple.preference.security?Privacy_ScreenCapture",
                );
            }
            _ => {
                use fraqon_platform::{Permission, PermissionState, SystemIntegration};
                let system = fraqon_platform::MacSystem::new();
                if system.permission_state(Permission::ScreenRecording) == PermissionState::Granted
                {
                    notify("Fraqon", "屏幕录制权限已就绪");
                    self.close_panel();
                } else {
                    notify("Fraqon", "还是没有权限：设置里勾上 Fraqon 后要退出重开");
                }
            }
        }
    }

    /// 检查更新：线程里拉清单，回事件循环再比版本（网络慢不冻设置窗）。
    /// 下载校验完：写一个等本进程退出后替换 .app 的脚本，然后退出让位。
    fn start_update(
        &mut self,
        event_loop: &ActiveEventLoop,
        app: std::path::PathBuf,
        version: String,
    ) {
        let Ok(exe) = std::env::current_exe() else {
            self.update_failed("拿不到当前程序路径，无法自动更新");
            return;
        };
        let Some(bundle) = exe
            .parent()
            .and_then(|p| p.parent())
            .and_then(|p| p.parent())
        else {
            self.update_failed("当前不是 .app 运行，无法自动更新");
            return;
        };
        if bundle.extension().is_none_or(|ext| ext != "app") {
            self.update_failed("开发环境下不替换应用，请手动安装");
            return;
        }
        let log = std::path::PathBuf::from(std::env::var("HOME").unwrap_or_default())
            .join("Library/Logs/Fraqon/update.log");
        // 首次在干净机器上更新时日志目录还不存在；脚本里的 `exec >>` 会直接失败，
        // 后面的等待 / 替换根本没机会执行。先把目录建好。
        if let Some(parent) = log.parent() {
            let _ = std::fs::create_dir_all(parent);
        }
        let script = std::env::temp_dir().join(format!("fraqon-update-{}.sh", std::process::id()));
        let body = format!(
            "#!/bin/sh\nexec >>\"{log}\" 2>&1\nAPP=\"$1\"; NEW=\"$2\"; PID=\"$3\"\necho waiting $PID\nwhile kill -0 \"$PID\" 2>/dev/null; do sleep 0.2; done\nrm -rf \"$APP.old\"\nif mv \"$APP\" \"$APP.old\"; then\n  if ditto \"$NEW\" \"$APP\"; then\n    rm -rf \"$APP.old\"\n    xattr -dr com.apple.quarantine \"$APP\" 2>/dev/null\n    echo updated to {version}\n    open \"$APP\"\n  else\n    echo ditto failed, rolling back\n    rm -rf \"$APP\"\n    mv \"$APP.old\" \"$APP\"\n    open \"$APP\"\n  fi\nelse\n  echo move old app failed\nfi\nrm -rf \"$(dirname \"$NEW\")\"\nrm -f \"$0\"\n",
            log = log.display(),
            version = version
        );
        if let Err(err) = std::fs::write(&script, body) {
            self.update_failed(&format!("写更新脚本失败：{err}"));
            return;
        }
        let spawn = std::process::Command::new("/bin/sh")
            .arg(&script)
            .arg(bundle)
            .arg(&app)
            .arg(std::process::id().to_string())
            .spawn();
        match spawn {
            Ok(_) => {
                tracing::info!("应用更新已排好：{} -> {}", version, bundle.display());
                self.close_panel();
                event_loop.exit();
            }
            Err(err) => self.update_failed(&format!("启动更新脚本失败：{err}")),
        }
    }

    fn check_update(&mut self, silent: bool) {
        if matches!(
            self.update_info.state,
            UpdateState::Checking | UpdateState::Downloading | UpdateState::Installing
        ) {
            return;
        }
        // 后台定时检查只在「还没查过 / 已是最新」时跑：已经摆着更新提示、
        // 跳过状态或失败结果时再查一次只会把行内状态来回覆盖。
        if silent
            && !matches!(
                self.update_info.state,
                UpdateState::Idle | UpdateState::Latest
            )
        {
            return;
        }
        self.set_update_ui(UpdateInfo {
            state: UpdateState::Checking,
            version: self.update_info.version.clone(),
            progress: 0.0,
            message: String::new(),
        });
        let url = crate::updates::index_url(&self.settings.update_url);
        tracing::info!(
            "检查更新：拉清单 {url}（{}）",
            if silent { "自动" } else { "手动" }
        );
        let proxy = self.proxy.clone();
        std::thread::spawn(move || {
            let result = crate::updates::fetch(&url);
            let _ = proxy.send_event(AppEvent::UpdateChecked(result));
        });
    }

    /// 清单回来了：比版本，有新版本就开下载页。
    fn show_update(
        &mut self,
        _event_loop: &ActiveEventLoop,
        result: Result<crate::updates::Release, String>,
    ) {
        match result {
            Ok(release) => {
                if crate::updates::is_newer(&release.version, crate::updates::current()) {
                    let skipped = self.settings.update_skipped_version == release.version;
                    tracing::info!(
                        "发现新版本 {}{}",
                        release.version,
                        if skipped {
                            "（已跳过，设置页仍可手动更新）"
                        } else {
                            ""
                        }
                    );
                    self.pending_update = Some(release.clone());
                    self.set_update_ui(UpdateInfo {
                        state: if skipped {
                            UpdateState::Skipped
                        } else {
                            UpdateState::Available
                        },
                        version: release.version.clone(),
                        progress: 0.0,
                        message: String::new(),
                    });
                    // 自动化钩子：确认窗已经去掉，这里直接进入下载。只触发一次。
                    static AUTO_INSTALL: std::sync::atomic::AtomicBool =
                        std::sync::atomic::AtomicBool::new(false);
                    if std::env::var("FRAQON_AUTOUPDATEINSTALL").is_ok()
                        && !AUTO_INSTALL.swap(true, std::sync::atomic::Ordering::Relaxed)
                    {
                        let proxy = self.proxy.clone();
                        std::thread::spawn(move || {
                            std::thread::sleep(std::time::Duration::from_millis(900));
                            let _ = proxy.send_event(AppEvent::UpdateInstall(release));
                        });
                    }
                } else {
                    tracing::info!("已是最新版本 {}", crate::updates::current());
                    self.pending_update = None;
                    self.set_update_ui(UpdateInfo {
                        state: UpdateState::Latest,
                        version: crate::updates::current().to_owned(),
                        progress: 0.0,
                        message: String::new(),
                    });
                }
            }
            Err(err) => {
                tracing::error!("检查更新失败：{err}");
                self.pending_update = None;
                self.set_update_ui(UpdateInfo {
                    state: UpdateState::Failed,
                    version: String::new(),
                    progress: 0.0,
                    message: format!("检查更新失败：{err}"),
                });
            }
        }
    }

    /// 更新状态变化后同步给设置窗：设置窗开着就立刻重画，不用等鼠标再动。
    fn set_update_ui(&mut self, info: UpdateInfo) {
        self.update_info = info;
        self.refresh_update_ui();
    }

    fn refresh_update_ui(&mut self) {
        let theme = self.panel_theme();
        let info = self.update_info.clone();
        if let Some(prefs) = self.prefs.as_mut() {
            prefs.set_update(info);
            prefs.render(&self.settings, theme);
        }
    }

    fn update_failed(&mut self, message: &str) {
        tracing::error!("更新失败：{message}");
        let version = self.update_info.version.clone();
        self.set_update_ui(UpdateInfo {
            state: UpdateState::Failed,
            version,
            progress: self.update_info.progress,
            message: message.to_owned(),
        });
    }

    /// 安装前确认：列清名字 / 版本 / 下载来源，点「安装」才真下载。
    fn confirm_market(&mut self, event_loop: &ActiveEventLoop, index: usize) {
        let Some(entry) = self.market.get(index).cloned() else {
            return;
        };
        self.pending_market = Some(index);
        use fraqon_overlay::clipview;
        let version = if entry.version.is_empty() {
            String::new()
        } else {
            format!(" v{}", entry.version)
        };
        let installed = self
            .all_plugins
            .iter()
            .find(|plugin| plugin.manifest.id == entry.id)
            .map(|plugin| plugin.manifest.version.clone());
        let (verb, detail) = match &installed {
            None => (
                fraqon_i18n::t(fraqon_i18n::Key::ConfirmInstall),
                String::new(),
            ),
            Some(local) if Self::compare_versions(local, &entry.version).is_lt() => (
                fraqon_i18n::t(fraqon_i18n::Key::ConfirmUpgrade),
                format!("（当前 v{local}）"),
            ),
            Some(local) => (
                fraqon_i18n::t(fraqon_i18n::Key::ConfirmInstall),
                format!("（已装 v{local}）"),
            ),
        };
        let rows = vec![
            clipview::Row {
                text: format!("{verb}「{}{}」{detail}", entry.name, version),
                when: String::new(),
                kind: clipview::Kind::Text,
                thumb: None,
                index: 0,
                source: format!(
                    "SHA-256 {}",
                    entry.sha256.chars().take(8).collect::<String>()
                ),
            },
            clipview::Row {
                text: fraqon_i18n::t(fraqon_i18n::Key::ConfirmCancel).to_owned(),
                when: String::new(),
                kind: clipview::Kind::Text,
                thumb: None,
                index: 1,
                source: String::new(),
            },
        ];
        match crate::panels::Panel::new_confirm(
            event_loop,
            rows,
            fraqon_i18n::t(fraqon_i18n::Key::ConfirmTitle),
        ) {
            Some(panel) => {
                panel.window.focus_window();
                self.show_panel(panel);
                let theme = self.panel_theme();
                if let Some(panel) = self.panel.as_mut() {
                    panel.render(theme);
                }
            }
            None => tracing::error!("安装确认窗建不出来"),
        }
    }

    /// 粗粒度的版本比较：按 `.` / `-` / `+` 切段，数字按数值比，其余按字典序；
    /// 够用于「本地 0.2.0 vs 市场 0.3.0」这类判断，不追求完整 semver。
    fn compare_versions(a: &str, b: &str) -> std::cmp::Ordering {
        let split = |text: &str| {
            text.split(|c: char| c == '.' || c == '-' || c == '+')
                .map(|part| part.trim_start_matches('v').to_owned())
                .collect::<Vec<_>>()
        };
        let left = split(a);
        let right = split(b);
        for (x, y) in left.iter().zip(right.iter()) {
            let order = match (x.parse::<u64>(), y.parse::<u64>()) {
                (Ok(x), Ok(y)) => x.cmp(&y),
                _ => x.cmp(y),
            };
            if order != std::cmp::Ordering::Equal {
                return order;
            }
        }
        left.len().cmp(&right.len())
    }

    /// 装一个市场条目：下载 + 校验 + 解包都在线程里，回来再通知。
    fn install_market(&mut self, index: usize) {
        let Some(entry) = self.market.get(index).cloned() else {
            return;
        };
        let name = entry.name.clone();
        let installed = self
            .all_plugins
            .iter()
            .find(|plugin| plugin.manifest.id == entry.id)
            .map(|plugin| plugin.manifest.version.clone());
        let upgraded = installed.as_deref().is_some_and(|old| {
            Self::compare_versions(old, &entry.version) == std::cmp::Ordering::Less
        });
        self.close_panel();
        let proxy = self.proxy.clone();
        std::thread::spawn(move || {
            let result = crate::market::install(&entry).map(|path| path.display().to_string());
            let _ = proxy.send_event(AppEvent::MarketInstalled {
                name,
                upgraded,
                result,
            });
        });
    }

    /// 后台比对市场索引与本地插件版本：只报告「索引更高」的条目，
    /// 网络失败/索引拉不到就安静跳过，不在启动时打扰人。
    fn check_plugin_updates(&self) {
        let url = crate::market::index_url(&self.settings.market_url);
        let installed = self
            .all_plugins
            .iter()
            .map(|plugin| {
                (
                    plugin.manifest.id.clone(),
                    plugin.manifest.name.clone(),
                    plugin.manifest.version.clone(),
                )
            })
            .collect::<Vec<_>>();
        let proxy = self.proxy.clone();
        std::thread::spawn(move || {
            let entries = match crate::market::fetch_index(&url) {
                Ok(index) => index.plugins,
                Err(err) => {
                    tracing::info!("插件更新检查跳过：{err}");
                    return;
                }
            };
            let mut updates = Vec::new();
            for entry in entries {
                let Some((_, name, local)) = installed.iter().find(|(id, _, _)| id == &entry.id)
                else {
                    continue;
                };
                if entry.version.is_empty() {
                    continue;
                }
                if Self::compare_versions(local, &entry.version).is_lt() {
                    updates.push(PluginUpdate {
                        name: name.clone(),
                        old: local.clone(),
                        new: entry.version.clone(),
                    });
                }
            }
            let _ = proxy.send_event(AppEvent::PluginUpdates(updates));
        });
    }

    /// 打开插件市场：索引在后台拉，回来再建窗（网络慢也不冻界面）。
    fn open_market(&mut self, event_loop: &ActiveEventLoop) {
        let _ = event_loop;
        let url = crate::market::index_url(&self.settings.market_url);
        tracing::info!("插件市场：拉索引 {url}");
        let proxy = self.proxy.clone();
        std::thread::spawn(move || {
            let result = crate::market::fetch_index(&url).map(|index| index.plugins);
            let _ = proxy.send_event(AppEvent::MarketLoaded(result));
        });
    }

    /// 索引回来了：列出条目（已装的标版本 + 已装）。
    fn show_market(
        &mut self,
        event_loop: &ActiveEventLoop,
        result: Result<Vec<crate::market::Entry>, String>,
    ) {
        let entries = match result {
            Ok(entries) => entries,
            Err(err) => {
                tracing::error!("插件市场索引失败：{err}");
                notify("Fraqon", &format!("插件市场：{err}"));
                return;
            }
        };
        self.rescan_plugins();
        self.market = entries;
        let rows: Vec<fraqon_overlay::clipview::Row> = self
            .market
            .iter()
            .enumerate()
            .map(|(index, entry)| {
                let installed = self
                    .all_plugins
                    .iter()
                    .find(|plugin| plugin.manifest.id == entry.id)
                    .map(|plugin| plugin.manifest.version.clone());
                let market = if entry.version.is_empty() {
                    String::new()
                } else {
                    format!("v{}", entry.version)
                };
                let state = match &installed {
                    None if market.is_empty() => "未安装".to_owned(),
                    None => format!("{market} · 未安装"),
                    Some(local) => match Self::compare_versions(local, &entry.version) {
                        std::cmp::Ordering::Less => {
                            format!("可升级 v{local} → {market}")
                        }
                        std::cmp::Ordering::Equal => {
                            if market.is_empty() {
                                format!("已是最新 · v{local}")
                            } else {
                                format!("已是最新 · {market}")
                            }
                        }
                        std::cmp::Ordering::Greater => format!("本地 v{local} · 市场 {market}"),
                    },
                };
                fraqon_overlay::clipview::Row {
                    text: entry.name.clone(),
                    when: String::new(),
                    kind: fraqon_overlay::clipview::Kind::Text,
                    thumb: None,
                    index,
                    source: state,
                }
            })
            .collect();
        tracing::info!("插件市场：{} 个条目", rows.len());
        // 自动化钩子：`FRAQON_AUTOINSTALL=1` 建完窗立刻装第一个（安装链路自检）。
        if std::env::var("FRAQON_AUTOCONFIRM").is_ok() {
            let proxy = self.proxy.clone();
            std::thread::spawn(move || {
                std::thread::sleep(std::time::Duration::from_millis(900));
                let _ = proxy.send_event(AppEvent::MarketConfirm(0));
            });
        }
        if std::env::var("FRAQON_AUTOINSTALL").is_ok() {
            self.confirm_market(event_loop, 0);
            if std::env::var("FRAQON_AUTOCONFIRM").is_ok() {
                let proxy = self.proxy.clone();
                std::thread::spawn(move || {
                    std::thread::sleep(std::time::Duration::from_millis(900));
                    let _ = proxy.send_event(AppEvent::MarketInstall(0));
                });
            }
            return;
        }
        crate::prefs::set_activation_policy(true);
        match crate::panels::Panel::new_market(event_loop, rows) {
            Some(panel) => {
                panel.window.focus_window();
                self.show_panel(panel);
                let theme = self.panel_theme();
                if let Some(panel) = self.panel.as_mut() {
                    panel.render(theme);
                }
            }
            None => tracing::error!("插件市场窗建不出来"),
        }
    }

    fn open_search(&mut self, event_loop: &ActiveEventLoop) {
        // 从别的应用里按 ⌥K 时，Fraqon 还只是菜单栏附属进程，窗口拿不到 key。
        // 先把激活策略抬成 Regular，搜索窗才能真正成为焦点窗、接住「点空白」。
        crate::prefs::set_activation_policy(true);
        let rows: Vec<fraqon_overlay::clipview::Row> = self
            .search
            .iter()
            .map(|entry| {
                let when = crate::history::when(entry.at);
                fraqon_overlay::clipview::Row {
                    text: entry.text.replace('\n', " "),
                    when,
                    kind: fraqon_overlay::clipview::Kind::Text,
                    thumb: None,
                    index: entry.id as usize,
                    source: "OCR".to_owned(),
                }
            })
            .collect();
        tracing::info!("全局搜索：索引 {} 条", rows.len());
        match crate::panels::Panel::new_search(event_loop, rows) {
            Some(mut panel) => {
                if let Ok(query) = std::env::var("FRAQON_SEARCHQ") {
                    panel.prefill_query(&query);
                }
                panel.hover = Some(0);
                panel.window.focus_window();
                self.show_panel(panel);
                let theme = self.panel_theme();
                if let Some(panel) = self.panel.as_mut() {
                    panel.render(theme);
                }
            }
            None => tracing::error!("搜索窗建不出来"),
        }
    }

    fn show_panel(&mut self, panel: crate::panels::Panel) {
        self.downgrade_at = None;
        // 晾衣绳是「绳子挂在桌面上」，整窗透明，铺毛玻璃就成一块灰板了。
        if self.settings.material
            && !panel.is_shelf()
            && !panel.is_note_edit()
            && !panel.is_record_thumb()
        {
            crate::vibrancy::install(&panel.window);
        }
        self.panel = Some(panel);
    }

    /// 材质开关变了：给现存面板挂上 / 拆掉模糊层。
    fn sync_material(&mut self) {
        if let Some(panel) = self.panel.as_ref() {
            if self.settings.material {
                crate::vibrancy::install(&panel.window);
            } else {
                crate::vibrancy::remove(&panel.window);
            }
        }
        // 已经钉着的贴图也要跟着开关走。
        for pin in &self.pins {
            if self.settings.material {
                crate::vibrancy::install_rounded(
                    &pin.window,
                    0.0,
                    f64::from(self.settings.pin_corner) as f32,
                );
            } else {
                crate::vibrancy::remove(&pin.window);
            }
        }
    }

    /// 主题变了：覆盖层与偏好窗口都跟着换，下一次截图也用新主题。
    fn sync_theme(&mut self) {
        self.scene.theme = self.theme();
        self.scrim_dirty = true;
        if self.window.is_some() {
            self.redraw();
        }
    }

    /// 截图覆盖层出现：挂起全局热键。覆盖层自己的键盘事件照常收，只是不再
    /// 经过 Carbon 热键，避免和选区比例键、系统组合键互相抢。
    fn pause_capture_hotkeys(&mut self) {
        if self.capture_hotkeys_paused {
            return;
        }
        MacSystem::new().unregister_hotkeys();
        self.capture_hotkeys_paused = true;
        tracing::info!("截图会话开始，全局热键挂起");
    }

    /// 覆盖层收掉：把用户配置的全局热键重新挂回去。OCR 结果窗不算截图会话，
    /// 否则固定区域模式没法再按 OCR 热键抓第二帧。
    fn resume_capture_hotkeys(&mut self) {
        if !self.capture_hotkeys_paused {
            return;
        }
        self.resume_hotkeys();
        self.capture_hotkeys_paused = false;
        tracing::info!("截图会话结束，全局热键恢复");
    }

    /// 录制快捷键期间挂起全部全局热键。
    fn suspend_hotkeys(&self) {
        MacSystem::new().unregister_hotkeys();
    }

    /// 把当前设置里的热键重新挂上。
    fn resume_hotkeys(&mut self) {
        let system = MacSystem::new();
        system.unregister_hotkeys();
        let _ = register_all_hotkeys(&system, &self.settings.hotkeys);
        self.plugin_hotkey_map = register_plugin_hotkeys(&system, &self.settings.plugin_hotkeys);
    }

    /// 换某一个槽位的快捷键：先注销全部再注册；有一个注册失败就整体回退到旧设置，
    /// 别让用户手里一半快捷键能用、一半不能用。
    /// 在设置页顶部浮一条红色提示；冲突不再只靠系统通知，窗口里能直接看到。
    fn show_prefs_notice(&mut self, message: &str) {
        let theme = self.panel_theme();
        if let Some(prefs) = self.prefs.as_mut() {
            prefs.notice = Some(message.to_owned());
            prefs.render(&self.settings, theme);
        }
        self.prefs_notice_at = Some(Instant::now());
    }

    fn apply_hotkey(&mut self, slot: HotkeySlot, combo: KeyCombo) {
        // 先查内置槽位有没有撞键。Carbon 不允许同一进程重复注册同一组合，
        // 旧逻辑会让 sanitized 把后来者退回默认值，结果仍和前者相同，注册失败后
        // 整体回滚，用户看到的就是「怎么设都没反应」。
        if let Some(owner) = HotkeySlot::ALL
            .iter()
            .find(|other| **other != slot && other.get(&self.settings.hotkeys) == &combo)
        {
            let message = format!("{} 已被「{}」占用", combo.label(), owner.label());
            tracing::warn!("快捷键冲突：{message}");
            self.resume_hotkeys();
            self.show_prefs_notice(&message);
            let theme = self.panel_theme();
            if let Some(prefs) = self.prefs.as_mut() {
                prefs.render(&self.settings, theme);
            }
            return;
        }
        let mut next = self.settings.hotkeys.clone();
        slot.set(&mut next, combo);
        let next = next.sanitized();
        let system = MacSystem::new();
        system.unregister_hotkeys();
        let results = register_all_hotkeys(&system, &next);
        let plugin_map = register_plugin_hotkeys(&system, &self.settings.plugin_hotkeys);
        if results.iter().all(Result::is_ok) {
            self.settings.hotkeys = next;
            self.plugin_hotkey_map = plugin_map;
            tracing::info!(
                "快捷键已改：{} {}",
                slot.label(),
                slot.get(&self.settings.hotkeys).label()
            );
            self.persist();
            if self.recorder.is_none() {
                self.sync_tray_tooltip();
            }
        } else {
            tracing::error!("新快捷键有注册失败的，整体回退");
            self.show_prefs_notice("该组合被其他应用占用，换一个");
            // 回退前必须先把这次刚挂上的注销掉，否则旧键会撞成「已注册」全部失败，
            // 结果是一条热键都不剩。
            system.unregister_hotkeys();
            let _ = register_all_hotkeys(&system, &self.settings.hotkeys);
            self.plugin_hotkey_map =
                register_plugin_hotkeys(&system, &self.settings.plugin_hotkeys);
        }
        let theme = self.panel_theme();
        if let Some(prefs) = self.prefs.as_mut() {
            prefs.render(&self.settings, theme);
        }
    }

    /// 把所有内置快捷键恢复成预设表。注册失败就整体回退，不留下半套热键。
    fn reset_hotkeys(&mut self) {
        let defaults = fraqon_config::Settings::default().hotkeys.sanitized();
        let system = MacSystem::new();
        system.unregister_hotkeys();
        let results = register_all_hotkeys(&system, &defaults);
        let plugin_map = register_plugin_hotkeys(&system, &self.settings.plugin_hotkeys);
        if results.iter().all(Result::is_ok) {
            self.settings.hotkeys = defaults;
            self.plugin_hotkey_map = plugin_map;
            if self.recorder.is_none() {
                self.sync_tray_tooltip();
            }
            tracing::info!("快捷键已恢复默认");
            notify("Fraqon", "已恢复默认快捷键");
        } else {
            tracing::error!("默认快捷键注册失败，保留原设置");
            notify("Fraqon", "默认快捷键被系统或其他应用占用，未恢复");
            system.unregister_hotkeys();
            let _ = register_all_hotkeys(&system, &self.settings.hotkeys);
            self.plugin_hotkey_map =
                register_plugin_hotkeys(&system, &self.settings.plugin_hotkeys);
        }
    }

    /// 当前前台应用的进程号。剪贴板面板会把焦点抢过来，粘贴得回到它。
    fn frontmost_app_pid() -> Option<i32> {
        use objc2_app_kit::NSWorkspace;

        let app = NSWorkspace::sharedWorkspace().frontmostApplication()?;
        let pid = app.processIdentifier();
        (pid > 0).then_some(pid)
    }

    /// 把焦点还给指定进程。覆盖层只是临时借用前台，用完就归还。
    fn reactivate_app(pid: i32) {
        use objc2_app_kit::{NSApplicationActivationOptions, NSRunningApplication};
        if pid <= 0 {
            return;
        }
        let Some(app) = NSRunningApplication::runningApplicationWithProcessIdentifier(pid) else {
            return;
        };
        app.unhide();
        app.activateWithOptions(
            NSApplicationActivationOptions::ActivateAllWindows
                | NSApplicationActivationOptions::ActivateIgnoringOtherApps,
        );
    }

    /// 写回剪贴板后发一次 ⌘V。延迟到面板收起、焦点交回去再发。
    fn paste_clipboard(target: Option<i32>) {
        std::thread::spawn(move || {
            use objc2_core_graphics::{
                CGEvent, CGEventFlags, CGEventSource, CGEventSourceStateID, CGEventTapLocation,
            };

            std::thread::sleep(std::time::Duration::from_millis(180));
            let source = CGEventSource::new(CGEventSourceStateID::HIDSystemState);
            let Some(down) = CGEvent::new_keyboard_event(source.as_deref(), 9, true) else {
                return;
            };
            CGEvent::set_flags(Some(&down), CGEventFlags::MaskCommand);
            match target {
                Some(pid) if pid > 0 => CGEvent::post_to_pid(pid, Some(&down)),
                _ => CGEvent::post(CGEventTapLocation::HIDEventTap, Some(&down)),
            }
            std::thread::sleep(std::time::Duration::from_millis(30));
            if let Some(up) = CGEvent::new_keyboard_event(source.as_deref(), 9, false) {
                CGEvent::set_flags(Some(&up), CGEventFlags::MaskCommand);
                match target {
                    Some(pid) if pid > 0 => CGEvent::post_to_pid(pid, Some(&up)),
                    _ => CGEvent::post(CGEventTapLocation::HIDEventTap, Some(&up)),
                }
            }
        });
    }

    /// 托盘提示里的截图快捷键跟着设置走，改键后立即刷新。
    fn sync_tray_tooltip(&self) {
        let Some(tray) = self.tray.as_ref() else {
            return;
        };
        let hotkey = self.settings.hotkeys.area.label();
        let _ = tray.set_tooltip(Some(format!("Fraqon · 按 {hotkey} 截图")));
    }

    /// 打开偏好设置。已经开着就提到前面，不重复建窗。
    /// 点菜单栏图标：开着就收，没开就在它下面铺一张自绘面板。
    fn toggle_menu(&mut self, event_loop: &ActiveEventLoop, anchor: tray_icon::Rect) {
        if self.menu.is_some() {
            self.close_menu();
            return;
        }
        let paused = self
            .recorder
            .as_ref()
            .is_some_and(|recording| recording.paused);
        let entries = fraqon_overlay::traymenu::entries(
            &self.settings.hotkeys,
            self.recorder.is_some(),
            paused,
        );
        let Some(mut menu) = crate::menu::MenuWindow::new(
            event_loop,
            entries,
            self.panel_theme(),
            self.settings.material,
        ) else {
            tracing::error!("下拉面板创建失败");
            return;
        };
        // 无边框面板要收鼠标事件，App 得先「真激活」。Accessory 状态下的窗口
        // 永远成不了 key window，鼠标移动和点击都不会送到这里。
        crate::prefs::set_activation_policy(true);
        menu.place(anchor);
        menu.render();
        menu.show();
        tracing::info!("下拉面板已展开：anchor={anchor:?}");
        self.menu = Some(menu);
    }

    fn close_menu(&mut self) {
        if self.menu.take().is_some() {
            tracing::debug!("下拉面板收起");

            // 不立刻退回 Accessory：紧接着可能要开设置窗/面板，一退一升之间
            // 新窗会卡在「已建但不上屏」，表现就是第一次点不开、第二次才出来。
            if self.prefs.is_none() && self.panel.is_none() {
                self.downgrade_at = Some(Instant::now() + std::time::Duration::from_millis(400));
                tracing::debug!("激活策略：延后 400ms 再评估是否退回 Accessory");
            }
        }
    }

    /// 面板里的悬停、点击、Esc。点中一条就收起面板再执行动作。
    fn menu_event(&mut self, event_loop: &ActiveEventLoop, event: WindowEvent) {
        let Some(menu) = self.menu.as_mut() else {
            return;
        };
        match event {
            WindowEvent::RedrawRequested => menu.render(),
            WindowEvent::CursorMoved { position, .. } => {
                menu.cursor = position;
                let hover = menu.row_at(position);
                if hover != menu.hover {
                    menu.hover = hover;
                    menu.render();
                }
            }
            WindowEvent::MouseInput {
                state: ElementState::Released,
                button: MouseButton::Left,
                ..
            } => {
                let id = menu.hit(menu.cursor);
                if let Some(id) = id
                    && let Some(action) = action_for(id)
                {
                    self.close_menu();
                    self.user_event(event_loop, AppEvent::Menu(action));
                }
            }
            WindowEvent::KeyboardInput { event, .. } => {
                if let Key::Named(NamedKey::Escape) = event.logical_key {
                    self.close_menu();
                }
            }
            WindowEvent::Focused(focused) => {
                if focused {
                    menu.focused = true;
                } else if menu.focused
                    && menu.shown_at.elapsed() > std::time::Duration::from_millis(250)
                {
                    self.close_menu();
                }
            }
            _ => {}
        }
    }

    fn open_prefs(&mut self, event_loop: &ActiveEventLoop) {
        self.open_prefs_tab(event_loop, PrefsTab::General);
    }

    /// 把当前插件状态转成设置页要显示的列表。
    /// 按插件 id + 命令 id 跑一条命令，结果复用插件输出窗。
    fn run_plugin_command(&mut self, plugin_id: &str, command_id: &str) {
        let Some(plugin) = self
            .all_plugins
            .iter()
            .find(|item| item.manifest.id == plugin_id)
            .cloned()
        else {
            tracing::error!("插件热键指向的插件不存在：{plugin_id}");
            notify("Fraqon", "插件热键指向的插件已经不在了");
            return;
        };
        let Some(spec) = plugin
            .manifest
            .commands
            .iter()
            .find(|command| command.id == command_id)
            .cloned()
        else {
            tracing::error!("插件热键指向的命令不存在：{plugin_id}::{command_id}");
            return;
        };
        let title = format!("{} · {}", plugin.manifest.name, spec.title);
        tracing::info!("插件热键执行：{title}");
        let proxy = self.proxy.clone();
        std::thread::spawn(move || {
            let result = crate::plugins::run(&plugin, &spec.id).map(|(out, _)| out);
            let _ = proxy.send_event(AppEvent::PluginDone { title, result });
        });
    }

    /// 给某条插件命令设（或清）全局热键，成功后立即重挂全部热键。
    fn set_plugin_hotkey(
        &mut self,
        index: usize,
        command: usize,
        combo: Option<fraqon_config::KeyCombo>,
    ) {
        let Some(info) = self
            .prefs
            .as_ref()
            .and_then(|prefs| prefs.plugins.get(index).cloned())
        else {
            self.resume_hotkeys();
            return;
        };
        let Some(command_id) = info.command_ids.get(command).cloned() else {
            self.resume_hotkeys();
            return;
        };
        let key = format!("{}::{}", info.id, command_id);
        let old = self.settings.plugin_hotkeys.get(&key).cloned();
        match combo {
            Some(combo) => {
                self.settings
                    .plugin_hotkeys
                    .insert(key.clone(), combo.as_str().to_owned());
            }
            None => {
                self.settings.plugin_hotkeys.remove(&key);
            }
        }
        let system = MacSystem::new();
        system.unregister_hotkeys();
        let results = register_all_hotkeys(&system, &self.settings.hotkeys);
        if results.iter().any(Result::is_err) {
            tracing::error!("插件热键没挂上（和已有热键冲突），回退");
            match old {
                Some(old) => {
                    self.settings.plugin_hotkeys.insert(key, old);
                }
                None => {
                    self.settings.plugin_hotkeys.remove(&key);
                }
            }
            system.unregister_hotkeys();
            let _ = register_all_hotkeys(&system, &self.settings.hotkeys);
            self.plugin_hotkey_map =
                register_plugin_hotkeys(&system, &self.settings.plugin_hotkeys);
            notify("Fraqon", "这个组合键已被占用");
        } else {
            self.plugin_hotkey_map =
                register_plugin_hotkeys(&system, &self.settings.plugin_hotkeys);
            self.persist();
            tracing::info!(
                "插件热键已改：{key} = {}",
                self.settings
                    .plugin_hotkeys
                    .get(&key)
                    .cloned()
                    .unwrap_or_else(|| "（清空）".to_owned())
            );
        }
        if self.prefs.is_some() {
            let plugins = self.prefs_plugins();
            let theme = self.panel_theme();
            if let Some(prefs) = self.prefs.as_mut() {
                prefs.plugins = plugins;
                prefs.render(&self.settings, theme);
            }
        }
    }

    fn prefs_plugins(&self) -> Vec<fraqon_overlay::prefs::PluginInfo> {
        self.all_plugins
            .iter()
            .map(|plugin| fraqon_overlay::prefs::PluginInfo {
                id: plugin.manifest.id.clone(),
                name: plugin.manifest.name.clone(),
                version: plugin.manifest.version.clone(),
                description: plugin.manifest.description.clone(),
                commands: plugin.manifest.commands.len(),
                command_titles: plugin
                    .manifest
                    .commands
                    .iter()
                    .map(|command| command.title.clone())
                    .collect(),
                command_ids: plugin
                    .manifest
                    .commands
                    .iter()
                    .map(|command| command.id.clone())
                    .collect(),
                hotkeys: plugin
                    .manifest
                    .commands
                    .iter()
                    .map(|command| {
                        self.settings
                            .plugin_hotkeys
                            .get(&format!("{}::{}", plugin.manifest.id, command.id))
                            .map(|combo| fraqon_config::KeyCombo::new(combo).label())
                            .unwrap_or_default()
                    })
                    .collect(),
                enabled: !self
                    .settings
                    .disabled_plugins
                    .iter()
                    .any(|id| id == &plugin.manifest.id),
            })
            .collect()
    }

    fn open_prefs_tab(&mut self, event_loop: &ActiveEventLoop, tab: PrefsTab) {
        if let Some(prefs) = self.prefs.as_ref() {
            prefs.focus_window();
            prefs.redraw();
            return;
        }
        self.downgrade_at = None;
        // 晾衣绳是 always-on-top 的浮窗，偏好窗下面压着它就没法看，开设置前先把它收起来。
        if self.panel.as_ref().is_some_and(|panel| panel.is_shelf()) {
            self.close_panel();
        }
        let started = Instant::now();
        self.rescan_plugins();
        let plugins = self.prefs_plugins();
        let Some(mut prefs) = crate::prefs::PrefsWindow::new(event_loop, tab, plugins) else {
            tracing::error!("偏好窗口创建失败");
            return;
        };
        prefs.set_update(self.update_info.clone());
        // 偏好窗也用同一套材质：否则从面板切过来会一硬一透。
        if self.settings.material {
            crate::vibrancy::install(&prefs.window);
        }
        let created = started.elapsed();
        let t_render = Instant::now();
        prefs.render(&self.settings, self.panel_theme());
        tracing::info!("偏好窗：首次绘制 {:?}", t_render.elapsed());
        tracing::info!(
            "偏好设置已打开：建窗 {created:?}，首帧上屏 {:?}",
            started.elapsed()
        );
        self.prefs = Some(prefs);
    }

    fn close_prefs(&mut self) {
        if let Some(prefs) = self.prefs.take() {
            // 录制中直接关窗也要恢复，别把全局热键留在挂起状态。
            if prefs.capturing.is_some() {
                self.resume_hotkeys();
                tracing::info!("快捷键录制取消：关闭设置，热键已恢复");
            }
            tracing::debug!("偏好设置已关闭");
        }
    }

    /// 偏好窗口的事件：悬停、点击、拖滑杆、关窗。
    fn prefs_event(&mut self, _event_loop: &ActiveEventLoop, event: WindowEvent) {
        let Some(mut prefs) = self.prefs.take() else {
            return;
        };
        tracing::trace!("prefs 事件：{event:?}");
        let mut dirty = false;
        let mut close = false;
        match event {
            WindowEvent::Resized(size) => {
                let scale = prefs.window.scale_factor();
                prefs.resize(size, scale);
                dirty = true;
            }
            WindowEvent::CursorMoved { position, .. } => {
                prefs.remember_cursor(position);
                let hover = prefs.hit(&self.settings, position);
                if hover != prefs.hover {
                    prefs.hover = hover;
                    dirty = true;
                }
                // 说明提示卡的 ⓘ 不是可点击控件，不会改变 `hover`；
                // 光标一移动就重画，才能让提示卡跟着悬停进出。
                dirty = true;
                if prefs.open_select.is_some() {
                    // 列表里的悬停高亮跟着光标走，每动一下都要重画。
                    dirty = true;
                }
                if let Some(item) = prefs.dragging
                    && let Some(value) = prefs.slider_at(item, position.x)
                {
                    self.set_slider(item, value);
                    self.persist();
                    dirty = true;
                }
            }
            WindowEvent::MouseInput {
                state: ElementState::Pressed,
                button: MouseButton::Left,
                ..
            } => {
                let cursor = prefs.cursor();
                // 下拉展开时先判列表：点中选项就落盘，点到别处只收起列表。
                if let Some(open) = prefs.open_select {
                    let (x, y) = (
                        (cursor.x / prefs.window.scale_factor()) as f32,
                        (cursor.y / prefs.window.scale_factor()) as f32,
                    );
                    if let Some(index) = fraqon_overlay::prefs::select_option_hit_scrolled(
                        &fraqon_overlay::prefs::layout_with_plugins(
                            prefs.tab,
                            &prefs.plugins,
                            prefs.expanded_plugin,
                        ),
                        open,
                        x,
                        y,
                        prefs.scroll,
                    ) {
                        let item = fraqon_overlay::prefs::with_index(open, index);
                        prefs.open_select = None;
                        self.apply_prefs_item(&mut prefs, item);
                    } else {
                        prefs.open_select = None;
                    }
                    prefs.redraw();
                    self.prefs = Some(prefs);
                    return;
                }
                if let Some(item) = prefs.hit(&self.settings, cursor) {
                    // 下拉控件只负责展开，不直接改组值。
                    if fraqon_overlay::prefs::is_select_row(
                        &fraqon_overlay::prefs::layout(prefs.tab),
                        item,
                    ) {
                        tracing::debug!("偏好：下拉展开 {item:?}");
                        prefs.open_select = Some(item);
                        prefs.capturing = None;
                        prefs.redraw();
                        self.prefs = Some(prefs);
                        return;
                    }
                    if matches!(
                        item,
                        fraqon_overlay::PrefsItem::Quality
                            | fraqon_overlay::PrefsItem::ShadowSize
                            | fraqon_overlay::PrefsItem::Corner
                            | fraqon_overlay::PrefsItem::PinCorner
                            | fraqon_overlay::PrefsItem::PinAlpha
                    ) {
                        prefs.dragging = Some(item);
                        if let Some(value) = prefs.slider_at(item, cursor.x) {
                            self.set_slider(item, value);
                        }
                        self.persist();
                    } else if let fraqon_overlay::PrefsItem::KeyRow(_) = item {
                        // 点键帽不是立刻改键，而是进入「等下一次按键」状态。
                        prefs.capturing = Some(item);
                    } else {
                        prefs.capturing = None;
                        self.apply_prefs_item(&mut prefs, item);
                    }
                    dirty = true;
                }
            }
            WindowEvent::MouseInput {
                state: ElementState::Released,
                ..
            } => {
                if prefs.dragging.take().is_some() {
                    dirty = true;
                }
            }
            WindowEvent::MouseWheel { delta, .. } => {
                let steps = match delta {
                    winit::event::MouseScrollDelta::LineDelta(_, y) => y,
                    winit::event::MouseScrollDelta::PixelDelta(pos) => (pos.y as f32) / 40.0,
                };
                if prefs.open_select.is_none() && prefs.wheel(steps) {
                    dirty = true;
                }
            }
            WindowEvent::KeyboardInput { event, .. } if event.state == ElementState::Pressed => {
                // 录制时先按下的修饰键本身也会进一条 KeyboardInput（Option / Shift 等）。
                // 它不是组合键的主键，忽略即可；若当成一次失败按键处理，录制会被它取消，
                // 紧接着按下的 Q 就永远记不上——「⌥Q 设置不上」就是这个原因。
                if prefs.capturing.is_some() && is_modifier_key(&event.logical_key) {
                    self.prefs = Some(prefs);
                    return;
                }
                if prefs.open_select.is_some()
                    && matches!(event.logical_key, Key::Named(NamedKey::Escape))
                {
                    prefs.open_select = None;
                    prefs.redraw();
                    self.prefs = Some(prefs);
                    return;
                }
                if let Some(slot) = prefs.capturing {
                    // 快捷键行的录制：组合键（⌃⌥⇧⌘ + 主键/F 键）。
                    if let fraqon_overlay::PrefsItem::HotkeySlot(index) = slot {
                        let combo = recorded_combo(
                            &event.logical_key,
                            Some(&event.physical_key),
                            self.modifiers,
                        );
                        prefs.capturing = None;
                        self.prefs = Some(prefs);
                        match combo {
                            Some(combo) => {
                                if let Some(hotkey_slot) = HotkeySlot::ALL.get(index) {
                                    // apply_hotkey 会重新注册全部热键，不用再单独恢复。
                                    self.apply_hotkey(*hotkey_slot, combo);
                                } else {
                                    self.resume_hotkeys();
                                }
                            }
                            None => {
                                tracing::info!("这次按键记不下（Esc 或纯字母无修饰键）");
                                // 没改成，把录制期间挂起的热键原样挂回去。
                                self.resume_hotkeys();
                            }
                        }
                        return;
                    }
                    if let fraqon_overlay::PrefsItem::PluginHotkey(index, command) = slot {
                        let combo = recorded_combo(
                            &event.logical_key,
                            Some(&event.physical_key),
                            self.modifiers,
                        );
                        prefs.capturing = None;
                        self.prefs = Some(prefs);
                        if let Some(combo) = combo {
                            self.set_plugin_hotkey(index, command, Some(combo));
                        } else {
                            tracing::info!("插件热键这次没记下，保持原样");
                            self.resume_hotkeys();
                        }
                        return;
                    }
                    let digit = match &event.logical_key {
                        Key::Character(ch) => ch.chars().next(),
                        _ => None,
                    };
                    match digit.filter(|c| fraqon_config::TOOL_KEY_CHARS.contains(c)) {
                        Some(key) => {
                            if let fraqon_overlay::PrefsItem::KeyRow(index) = slot
                                && let Some(index) = fraqon_overlay::prefs::KEY_ROWS
                                    .get(index)
                                    .and_then(|button| button.key_index())
                            {
                                self.settings.tool_keys = fraqon_config::assign_tool_key(
                                    &self.settings.tool_keys,
                                    index,
                                    key,
                                );
                                self.persist();
                                tracing::info!("工具键位改为：{}", self.settings.tool_keys);
                            }
                            prefs.capturing = None;
                        }
                        // Esc 只是退出录制，不关窗口。
                        None => {
                            prefs.capturing = None;
                        }
                    }
                    // 录制态吃掉这次按键：改完就退出录制，Esc 只退出不关窗。
                    prefs.render(&self.settings, self.panel_theme());
                    self.prefs = Some(prefs);
                    return;
                }
                match &event.logical_key {
                    Key::Named(NamedKey::Escape) => close = true,
                    Key::Character(ch)
                        if self.modifiers.super_key() && ch.eq_ignore_ascii_case("w") =>
                    {
                        close = true;
                    }
                    _ => {}
                }
            }
            WindowEvent::ModifiersChanged(modifiers) => {
                self.modifiers = modifiers.state();
            }
            WindowEvent::CloseRequested => close = true,
            _ => {}
        }

        if close {
            self.close_prefs();
            return;
        }
        if dirty {
            prefs.render(&self.settings, self.panel_theme());
        }
        self.prefs = Some(prefs);
    }

    /// 把一个交互落到设置上：改值 → 立即生效 → 落盘。
    fn apply_prefs_item(
        &mut self,
        prefs: &mut crate::prefs::PrefsWindow,
        item: fraqon_overlay::PrefsItem,
    ) {
        use fraqon_overlay::PrefsItem as I;
        if !matches!(item, I::PluginRemove(_)) {
            prefs.remove_confirm = None;
        }
        // 录制态被别的点击打断时必须把全局热键挂回来：否则用户点一下键帽、
        // 再去点别的开关或切页签，整机快捷键就一直处于摘掉状态。
        if let Some(capturing) = prefs.capturing {
            if capturing != item {
                prefs.capturing = None;
                self.resume_hotkeys();
                tracing::info!("快捷键录制取消：点了别处，热键已恢复");
            }
        }
        match item {
            I::Tab(tab) => {
                prefs.set_tab(tab);
                return;
            }
            I::AboutVersion
            | I::AboutBuild
            | I::AboutFeed
            | I::AboutPlugins
            | I::KeyGuide
            | I::ColorGuide => return,
            I::PluginToggle(index) => {
                if let Some(plugin) = prefs.plugins.get(index).cloned() {
                    self.toggle_plugin(&plugin.id);
                    prefs.plugins = self.prefs_plugins();
                    prefs.render(&self.settings, self.panel_theme());
                }
                return;
            }
            I::PluginHotkey(index, command) => {
                if prefs.capturing == Some(item) {
                    prefs.capturing = None;
                    self.resume_hotkeys();
                } else {
                    prefs.capturing = Some(item);
                    self.suspend_hotkeys();
                    prefs.render(&self.settings, self.panel_theme());
                }
                let _ = command;
                let _ = index;
                return;
            }
            I::PluginRun(index, command) => {
                let Some(info) = prefs.plugins.get(index).cloned() else {
                    return;
                };
                let Some(plugin) = self
                    .all_plugins
                    .iter()
                    .find(|item| item.manifest.id == info.id)
                    .cloned()
                else {
                    return;
                };
                let Some(spec) = plugin.manifest.commands.get(command).cloned() else {
                    return;
                };
                let title = format!("{} · {}", plugin.manifest.name, spec.title);
                tracing::info!("设置页执行插件命令：{title}");
                let proxy = self.proxy.clone();
                std::thread::spawn(move || {
                    let result = crate::plugins::run(&plugin, &spec.id).map(|(out, _)| out);
                    let _ = proxy.send_event(AppEvent::PluginDone { title, result });
                });
                return;
            }
            I::PluginExpand(index) => {
                prefs.expanded_plugin = if prefs.expanded_plugin == Some(index) {
                    None
                } else {
                    Some(index)
                };
                prefs.render(&self.settings, self.panel_theme());
                return;
            }
            I::PluginRemove(index) => {
                let Some(plugin) = prefs.plugins.get(index).cloned() else {
                    return;
                };
                if prefs.remove_confirm != Some(index) {
                    // 第一次点只换成「确认」，避免误删整块目录。
                    prefs.remove_confirm = Some(index);
                    prefs.render(&self.settings, self.panel_theme());
                    return;
                }
                let dir = self
                    .all_plugins
                    .iter()
                    .find(|item| item.manifest.id == plugin.id)
                    .map(|item| item.dir.clone());
                if let Some(dir) = dir {
                    match std::fs::remove_dir_all(&dir) {
                        Ok(()) => tracing::info!("插件已卸载：{} -> {}", plugin.id, dir.display()),
                        Err(err) => tracing::error!("卸载插件 {} 失败：{err}", plugin.id),
                    }
                }
                self.settings.disabled_plugins.retain(|id| id != &plugin.id);
                if let Err(err) = fraqon_config::save(&self.settings) {
                    tracing::error!("卸载后写配置失败：{err}");
                }
                self.rescan_plugins();
                prefs.plugins = self.prefs_plugins();
                prefs.remove_confirm = None;
                prefs.render(&self.settings, self.panel_theme());
                return;
            }
            I::OpenPluginsDir => {
                let dir = crate::plugins::dir();
                let _ = std::process::Command::new("open").arg(&dir).spawn();
                tracing::info!("打开插件目录：{}", dir.display());
                return;
            }
            I::Theme(index) => {
                if let Some(mode) = ThemeMode::ALL.get(index) {
                    self.settings.theme = *mode;
                    self.sync_theme();
                }
            }
            I::Lang(index) => {
                if let Some(lang) = fraqon_config::Lang::ALL.get(index) {
                    self.settings.lang = *lang;
                    fraqon_i18n::set_lang(*lang);
                    // 托盘菜单是 native 菜单，文案在下次弹出时才重建；面板立即可重绘。
                    prefs.render(&self.settings, self.panel_theme());
                    if let Some(panel) = self.panel.as_mut() {
                        panel.redraw();
                    }
                }
            }
            I::Material => {
                self.settings.material = !self.settings.material;
                self.sync_material();
                if let Some(panel) = self.panel.as_mut() {
                    panel.redraw();
                }
            }
            I::AutoCollect => {
                self.settings.auto_collect = !self.settings.auto_collect;
                self.sync_collector();
            }
            I::DesktopCollect => {
                self.settings.collect_desktop = !self.settings.collect_desktop;
                // 只有用户亲自打开这一项时才去读桌面，系统授权也就在这时候弹。
                self.sync_collector();
            }
            I::ShelfEdge(index) => self.settings.shelf_edge = index == 0,
            I::ShelfOnNew => self.settings.shelf_on_new = !self.settings.shelf_on_new,
            I::ShelfKeep(index) => {
                self.settings.shelf_keep = match index {
                    1 => 12,
                    2 => 16,
                    _ => 8,
                };
            }
            I::ShelfSize(index) => {
                if let Some(size) = fraqon_config::ShelfSize::ALL.get(index) {
                    self.settings.shelf_size = *size;
                }
                // 已经挂在屏上的绳按新尺寸重建，不然得关掉再开才看得到效果。
                if self.panel.as_ref().is_some_and(|panel| panel.is_shelf()) {
                    self.close_panel();
                }
            }
            I::ClipText => self.settings.clip_text = !self.settings.clip_text,
            I::ClipImage => self.settings.clip_image = !self.settings.clip_image,
            I::ClipKeep(index) => {
                if let Some(hours) = fraqon_config::CLIP_KEEP_OPTIONS.get(index) {
                    self.settings.clip_keep_hours = *hours;
                    self.history.prune(*hours);
                }
            }
            I::ClipExclude => {
                // 建窗要 event_loop，这里只留个标记，下一轮 about_to_wait 里开。
                self.want_exclude_panel = true;
            }
            I::HotkeySlot(index) => {
                if let Some(slot) = HotkeySlot::ALL.get(index) {
                    // 键帽点击进入录制态，真正的改键发生在按键回调里。
                    if prefs.capturing == Some(item) {
                        prefs.capturing = None;
                        self.resume_hotkeys();
                    } else {
                        prefs.capturing = Some(item);
                        let _ = slot;
                        // 录制期间先摘掉全局热键：否则按到已占用的组合会直接被系统吃掉，
                        // 录制窗根本收不到这一下，想改回去都改不了。
                        self.suspend_hotkeys();
                    }
                    prefs.render(&self.settings, self.panel_theme());
                }
                return;
            }
            I::Launch => {
                let want = !self.settings.launch_at_login;
                match crate::prefs::set_launch_at_login(want) {
                    Ok(()) => {
                        self.settings.launch_at_login = want;
                        tracing::info!(
                            "登录自启动：{}（LaunchAgent {}）",
                            if want { "已开启" } else { "已关闭" },
                            if want { "已写入" } else { "已删除" }
                        );
                    }
                    Err(err) => tracing::error!("切换登录自启动失败：{err}"),
                }
            }
            I::CopyAfter => {
                self.settings.copy_after_capture = !self.settings.copy_after_capture;
            }
            I::Snap => self.settings.snap_windows = !self.settings.snap_windows,
            I::Magnifier => self.settings.magnifier = !self.settings.magnifier,
            I::Crosshair => {
                self.settings.crosshair = !self.settings.crosshair;
                self.scene.crosshair = self.settings.crosshair;
            }
            I::CaptureCursor => {
                self.settings.capture_cursor = !self.settings.capture_cursor;
                // 抓帧端的 `showsCursor` 是在建后端时定死的，改了就得重建。
                self.capture = None;
            }
            I::RecordMic => self.settings.record_mic = !self.settings.record_mic,
            I::RecordCamera => self.settings.record_camera = !self.settings.record_camera,
            I::RecordClicks => self.settings.record_clicks = !self.settings.record_clicks,
            I::RecordSystemAudio => {
                self.settings.record_system_audio = !self.settings.record_system_audio
            }
            I::RecordFormat(index) => {
                if let Some(format) = fraqon_config::RecordFormat::ALL.get(index) {
                    self.settings.record_format = *format;
                }
            }
            I::RecordFps(index) => {
                if let Some(fps) = fraqon_config::RECORD_FPS.get(index) {
                    self.settings.record_fps = *fps;
                }
            }
            I::RecordScale(index) => {
                if let Some(scale) = fraqon_config::RECORD_SCALES.get(index) {
                    self.settings.record_scale = *scale;
                }
            }
            I::ShellModel(index) => {
                if let Some(model) = fraqon_config::ShellModel::ALL.get(index) {
                    self.settings.shell_model = *model;
                }
            }
            I::PresetSize(index) => {
                if let Some((w, h)) = fraqon_config::PRESET_SIZES.get(index) {
                    self.settings.preset_size = index as u8;
                    tracing::info!("预设区域改为 {w} × {h}");
                }
            }
            I::Delay(index) => {
                if let Some(seconds) = fraqon_config::CAPTURE_DELAYS.get(index) {
                    self.settings.capture_delay = *seconds;
                }
            }
            I::Sound => self.settings.sound = !self.settings.sound,
            I::Shadow => {
                self.settings.shadow = !self.settings.shadow;
                // 关掉阴影时把大小留在原值，重新打开还是上次那样。
            }
            I::ShadowColor(index) => {
                if let Some(color) = fraqon_config::ShadowColor::ALL.get(index) {
                    self.settings.shadow_color = *color;
                }
            }
            I::ShadowSize | I::Corner => {}
            // 效果页预览块只画不点，命中也被 overlay 拦掉了。
            I::EffectsPreview => {}
            I::AutoSave => self.settings.auto_save = !self.settings.auto_save,
            I::ChooseDir => {
                if let Some(dir) = crate::prefs::choose_directory(Some(&self.settings.target_dir()))
                {
                    self.settings.save_dir = Some(dir);
                }
            }
            I::Format(index) => {
                if let Some(format) = SaveFormat::ALL.get(index) {
                    self.settings.format = *format;
                }
            }
            I::Quality | I::KeyRow(_) | I::ResetKeys => {
                if matches!(item, I::ResetKeys) {
                    self.settings.tool_keys = fraqon_config::DEFAULT_TOOL_KEYS.to_owned();
                }
            }
            I::ResetHotkeys => self.reset_hotkeys(),
            I::OcrJoinLines => self.settings.ocr_join_lines = !self.settings.ocr_join_lines,
            I::OcrTidyPunct => self.settings.ocr_tidy_punct = !self.settings.ocr_tidy_punct,
            I::OcrQr => self.settings.ocr_qr = !self.settings.ocr_qr,
            I::ToolbarDelay(index) => {
                if let Some(ms) = fraqon_config::TOOLBAR_DELAYS.get(index) {
                    self.settings.toolbar_delay_ms = *ms;
                }
            }
            I::ResetToolbarPos => {
                self.settings.toolbar_offset = [0, 0];
                self.scene.toolbar_offset = (0.0, 0.0);
                self.toolbar_drag = None;
                tracing::info!("工具条位置已恢复默认");
            }
            I::TranslateTarget(index) => {
                if let Some(lang) = fraqon_config::TranslateLang::ALL.get(index) {
                    self.settings.translate_target = *lang;
                }
            }
            I::ColorSpace(index) => {
                if let Some(space) = fraqon_core::color::ColorSpace::ALL.get(index) {
                    self.settings.color_space = *space;
                }
            }
            I::ColorPreset(index) => {
                if let Some(preset) = fraqon_core::color::ColorPreset::ALL.get(index) {
                    self.settings.color_preset = *preset;
                }
            }
            I::ColorIncludeName => {
                self.settings.color_include_name = !self.settings.color_include_name
            }
            I::ColorTemplate => {
                let initial = self.settings.color_template.clone();
                if let Some(text) = crate::prefs::edit_text(
                    "自定义取色格式",
                    "占位符：{hex} {r} {g} {b} {name} {space} {native} {srgb} {p3} {adobe}",
                    &initial,
                ) && !text.trim().is_empty()
                {
                    self.settings.color_template = text.trim().to_owned();
                    tracing::info!("取色模板改为 {}", self.settings.color_template);
                }
            }
            I::PinButtons => self.settings.pin_buttons = !self.settings.pin_buttons,
            I::PinDoubleClick => self.settings.pin_double_click = !self.settings.pin_double_click,
            I::PinSingleSpace => self.settings.pin_single_space = !self.settings.pin_single_space,
            I::ResetPin => {
                let defaults = fraqon_config::Settings::default();
                self.settings.pin_buttons = defaults.pin_buttons;
                self.settings.pin_double_click = defaults.pin_double_click;
                self.settings.pin_single_space = defaults.pin_single_space;
                self.settings.pin_corner = defaults.pin_corner;
                self.settings.pin_alpha = defaults.pin_alpha;
            }
            I::PinKey(_) | I::PinCorner | I::PinAlpha => {}
            I::Tool(index) => {
                if let Some(tool) = DefaultTool::ALL.get(index) {
                    self.settings.default_tool = *tool;
                }
            }
            I::AnnotateFont(index) => {
                if let Some(font) = fraqon_core::annotate::TextFont::ALL.get(index) {
                    self.settings.text_font = *font;
                }
            }
            I::CheckUpdate => {
                // 行内主按钮在「有新版本 / 已跳过 / 下载失败」时是「立即更新」，
                // 不再经过确认窗；只有确实是重新检查时才发 CheckUpdate。
                if !matches!(
                    self.update_info.state,
                    UpdateState::Idle | UpdateState::Latest
                ) && let Some(release) = self.pending_update.clone()
                {
                    let _ = self.proxy.send_event(AppEvent::UpdateInstall(release));
                } else {
                    let _ = self.proxy.send_event(AppEvent::CheckUpdate);
                }
            }
            I::UpdateSkip => {
                if let Some(release) = self.pending_update.as_ref() {
                    self.settings.update_skipped_version = release.version.clone();
                    tracing::info!("已跳过版本 {}，设置页仍可手动更新", release.version);
                }
                self.update_info.state = UpdateState::Skipped;
                // 设置窗这会儿被 `take()` 出来了，直接写回它自己的状态；
                // 在 `apply_prefs_item` 里调 `refresh_update_ui` 会拿到 None。
                prefs.set_update(self.update_info.clone());
            }
        }
        self.persist();
    }

    /// C：把光标下那一点的颜色（`#RRGGBB`）放进剪贴板。
    fn copy_cursor_color(&mut self, format: ColorFormat) {
        let Some(backdrop) = self.scene.backdrop.as_ref() else {
            return;
        };
        let x = self.scene.cursor.0.max(0.0) as usize;
        let y = self.scene.cursor.1.max(0.0) as usize;
        let Some((r, g, b)) = magnifier::rgb_at(
            &backdrop.rgba,
            backdrop.width as usize,
            backdrop.height as usize,
            x,
            y,
        ) else {
            return;
        };
        // 抓帧缓冲按 sRGB 解释。渲染函数内部会按所选色域换算一次，
        // 这里只在十进制输出时自己换算，避免重复换算导致颜色被“洗淡”。
        let rgb = self.settings.color_space.from_srgb([r, g, b]);
        let srgb = [r, g, b];
        let text = match format {
            ColorFormat::Hex => fraqon_core::color::render(
                ColorPreset::Hex,
                srgb,
                self.settings.color_space,
                self.settings.color_include_name,
                &self.settings.color_template,
            ),
            ColorFormat::Rgb => fraqon_core::color::render(
                ColorPreset::Rgb,
                srgb,
                self.settings.color_space,
                self.settings.color_include_name,
                &self.settings.color_template,
            ),
            ColorFormat::Decimal => {
                let name = self
                    .settings
                    .color_include_name
                    .then(|| fraqon_core::color::color_name(srgb))
                    .unwrap_or_default();
                if name.is_empty() {
                    format!("{}, {}, {}", rgb[0], rgb[1], rgb[2])
                } else {
                    format!("{}, {}, {} · {name}", rgb[0], rgb[1], rgb[2])
                }
            }
            ColorFormat::Preset => fraqon_core::color::render(
                self.settings.color_preset,
                srgb,
                self.settings.color_space,
                self.settings.color_include_name,
                &self.settings.color_template,
            ),
        };
        match crate::output::write_text(&text) {
            Ok(()) => tracing::info!("取色 {text} 已复制"),
            Err(err) => tracing::warn!("取色复制失败：{err}"),
        }
    }

    /// Control 松手。中间没有按别的键、也不在输入文字，才把它当成
    /// 「收起/展开工具栏」的独立轻按；Ctrl+C 这类组合键不会误触。
    fn handle_key_release(&mut self, key: &Key) {
        if matches!(key, Key::Named(NamedKey::Control)) {
            self.finish_control_tap();
        }
    }

    /// Control 已经松开：只有按住期间没碰别的键，才切换工具栏。
    /// Control 按住期间轮询物理键状态。系统吞掉 `Ctrl+Space` 时覆盖层收不到
    /// KeyboardInput，但 Space 的物理状态还在，探针能把它记下来。
    fn start_control_probe(&mut self) {
        self.control_other_key.store(false, Ordering::Relaxed);
        let generation = self.control_probe_gen.fetch_add(1, Ordering::Relaxed) + 1;
        let gen_ref = self.control_probe_gen.clone();
        let found = self.control_other_key.clone();
        std::thread::spawn(move || {
            while gen_ref.load(Ordering::Relaxed) == generation {
                if any_non_modifier_key_down() {
                    found.store(true, Ordering::Relaxed);
                    break;
                }
                std::thread::sleep(Duration::from_millis(12));
            }
        });
    }

    fn stop_control_probe(&self) {
        self.control_probe_gen.fetch_add(1, Ordering::Relaxed);
    }

    fn finish_control_tap(&mut self) {
        let toggle = std::mem::take(&mut self.control_tap_pending);
        let held = self.control_tap_at.take().map(|at| at.elapsed());
        let quick = held.is_some_and(|held| held <= Duration::from_millis(220));
        tracing::debug!("Control 松手：held={held:?} quick={quick}");
        // 系统级组合键可能把后面的字母键吃掉，覆盖层收不到 KeyboardInput，
        // 只能再查一遍：仍按着其它修饰键，或还有非修饰键物理按下，都不算轻按。
        let foreign_modifier =
            self.modifiers.alt_key() || self.modifiers.shift_key() || self.modifiers.super_key();
        self.stop_control_probe();
        let other_key_down =
            self.control_other_key.load(Ordering::Relaxed) || any_non_modifier_key_down();
        if toggle && quick && !foreign_modifier && !other_key_down && !self.annotator.is_typing() {
            self.toolbar_show_at = None;
            self.scene.show_toolbar = !self.scene.show_toolbar;
            if !self.scene.show_toolbar {
                // 收起时一并清掉悬停提示，避免留下一个没有工具条的 tip。
                self.scene.hover = None;
                self.toolbar_drag = None;
            }
            tracing::info!(
                "Control 轻按：工具栏{}",
                if self.scene.show_toolbar {
                    "展开"
                } else {
                    "收起"
                }
            );
            self.redraw();
        }
    }

    /// 数字键锁定框选比例。`0` 解除，其余按 iShot 的十档表。
    fn apply_ratio(&mut self, digit: u8) {
        let (aspect, label) = match digit {
            0 => (None, None),
            1 => (Some(1.0), Some("1:1")),
            2 => (Some(2.0 / 3.0), Some("2:3")),
            3 => (Some(3.0 / 4.0), Some("3:4")),
            4 => (Some(4.0 / 5.0), Some("4:5")),
            5 => (Some(5.0 / 7.0), Some("5:7")),
            6 => (Some(9.0 / 16.0), Some("9:16")),
            7 => (Some(16.0 / 9.0), Some("16:9")),
            8 => (Some(3.0 / 2.0), Some("3:2")),
            9 => (Some(4.0 / 3.0), Some("4:3")),
            _ => return,
        };
        // 画到一半 / 拖标注 / 输入文字时，指针还在旧坐标系里，先不改比例。
        if self.selection_logical.is_some() && self.annotator.is_interacting() {
            tracing::debug!("标注操作进行中，比例键暂不处理");
            return;
        }
        self.selection.set_aspect(aspect);
        self.scene.aspect_label = label.map(str::to_owned);
        if let Phase::Dragging { anchor, current } = self.selection.phase() {
            self.scene.selection = self.to_skia(Rect::from_points(anchor, current));
        } else if let Some(current) = self.selection_logical {
            // 选区已经落定、进入标注态后改比例：保持中心，等比重排当前选区。
            let vw = f64::from(self.size.width) / self.scale;
            let vh = f64::from(self.size.height) / self.scale;
            let fitted = refit_aspect(current, aspect, Rect::new(0.0, 0.0, vw, vh));
            // 标注坐标相对选区左上角：新选区原点会移动，只做反向平移，
            // 让框线、步骤点和文字继续压在原屏幕像素上，不被拉伸。
            self.annotator.reframe_selection(current, fitted);
            self.selection_logical = Some(fitted);
            self.scene.selection = self.to_skia(fitted);
            self.settings.last_region = Some([
                (fitted.origin.x + self.display_origin.0).round().max(0.0) as u32,
                (fitted.origin.y + self.display_origin.1).round().max(0.0) as u32,
                fitted.size.width.round().max(1.0) as u32,
                fitted.size.height.round().max(1.0) as u32,
            ]);
            self.persist();
            self.sync_annotate_view();
            tracing::info!(
                "比例 {}：选区 {:.0}×{:.0}",
                label.unwrap_or("自由"),
                fitted.size.width,
                fitted.size.height
            );
        }
        self.redraw();
    }

    fn to_logical(&self, at: PhysicalPosition<f64>) -> Point<Logical> {
        Point::new(at.x / self.scale, at.y / self.scale)
    }

    fn to_skia(&self, rect: fraqon_core::geometry::Rect<Logical>) -> skia_safe::Rect {
        let scale = self.scale as f32;
        skia_safe::Rect::from_ltrb(
            rect.left() as f32 * scale,
            rect.top() as f32 * scale,
            rect.right() as f32 * scale,
            rect.bottom() as f32 * scale,
        )
    }
}

/// 当前正在运行的、有 bundle id 和无障碍名字的应用（`.app` 与系统后台进程都跳过）。
fn running_apps() -> Vec<(String, String)> {
    use objc2_app_kit::NSWorkspace;
    let mut apps: Vec<(String, String)> = NSWorkspace::sharedWorkspace()
        .runningApplications()
        .iter()
        .filter_map(|app| {
            if !app
                .activationPolicy()
                .eq(&objc2_app_kit::NSApplicationActivationPolicy::Regular)
            {
                return None;
            }
            let bundle = app.bundleIdentifier()?.to_string();
            if bundle == "app.fraqon.dev" {
                return None;
            }
            let name = app
                .localizedName()
                .map(|name| name.to_string())
                .unwrap_or_else(|| bundle.clone());
            Some((name, bundle))
        })
        .collect();
    apps.dedup();
    apps
}

/// 和主程序放在一起的小工具（`fraqon-ocr` 等）。
fn tool_path(name: &str) -> Option<std::path::PathBuf> {
    let exe = std::env::current_exe().ok()?;
    let dir = exe.parent()?;
    let path = dir.join(name);
    path.is_file().then_some(path)
}

/// 当前是否还有非修饰键的物理按键按着。用于识别系统先吃掉的组合键：
/// 覆盖层收不到 `Ctrl+Space` 的后续键，但键状态还在，可以据此取消轻按判定。
fn any_non_modifier_key_down() -> bool {
    use objc2_core_graphics::{CGEventSource, CGEventSourceStateID};
    // 54–63 是 Command / Shift / CapsLock / Option / Control / Fn，不参与判定。
    (0u16..128).any(|code| {
        !(54..=63).contains(&code)
            && CGEventSource::key_state(CGEventSourceStateID::HIDSystemState, code)
    })
}

/// 跑一次小工具，拿 stdout；非零退出把 stderr 一起带回来。
fn run_tool(name: &str, args: &[&str]) -> Result<String, String> {
    let Some(bin) = tool_path(name) else {
        return Err(format!("找不到 {name}"));
    };
    let out = std::process::Command::new(bin)
        .args(args)
        .output()
        .map_err(|err| err.to_string())?;
    if out.status.success() {
        Ok(String::from_utf8_lossy(&out.stdout).into_owned())
    } else {
        Err(String::from_utf8_lossy(&out.stderr).into_owned())
    }
}

/// 和小工具一样找同目录二进制，但允许超时与外部取消。
fn run_tool_limited(
    name: &str,
    args: &[&str],
    timeout: Duration,
    cancel: &AtomicBool,
) -> Result<String, String> {
    let Some(bin) = tool_path(name) else {
        return Err(format!("找不到 {name}"));
    };
    let mut command = std::process::Command::new(bin);
    command.args(args);
    run_command_limited(command, timeout, cancel)
}

/// 跑子进程并轮询：超时或取消就 kill，不能让它把队列永远卡住。
/// stdout/stderr 都接管，退出后一次性读回。
fn run_command_limited(
    mut command: std::process::Command,
    timeout: Duration,
    cancel: &AtomicBool,
) -> Result<String, String> {
    use std::process::Stdio;

    command.stdout(Stdio::piped()).stderr(Stdio::piped());
    let mut child = command.spawn().map_err(|err| err.to_string())?;
    let started = Instant::now();
    loop {
        if cancel.load(Ordering::Relaxed) {
            let _ = child.kill();
            let _ = child.wait();
            return Err("已取消".to_owned());
        }
        match child.try_wait() {
            Ok(Some(_)) => {
                let out = child.wait_with_output().map_err(|err| err.to_string())?;
                return if out.status.success() {
                    Ok(String::from_utf8_lossy(&out.stdout).into_owned())
                } else {
                    Err(String::from_utf8_lossy(&out.stderr).into_owned())
                };
            }
            Ok(None) => {}
            Err(err) => {
                let _ = child.kill();
                let _ = child.wait();
                return Err(err.to_string());
            }
        }
        if started.elapsed() >= timeout {
            let _ = child.kill();
            let _ = child.wait();
            return Err(format!("超时（{} 秒）", timeout.as_secs()));
        }
        std::thread::sleep(Duration::from_millis(40));
    }
}

/// `VIDEO 3024x1964 4.67 audio=1` → `(3024, 1964)`。
/// 抽一帧做预览：读尺寸 + 落一张临时 PNG，读完就删。
fn record_preview(path: &std::path::Path, max: u32) -> Option<(f32, f32, Vec<u8>)> {
    let (video, png) = record_preview_parts(path, max)?;
    Some((video.0, video.1, png))
}

fn record_preview_parts(path: &std::path::Path, max: u32) -> Option<((f32, f32), Vec<u8>)> {
    let source = path.to_string_lossy().into_owned();
    let info = match run_tool("fraqon-video", &["info", &source]) {
        Ok(text) => text,
        Err(err) => {
            tracing::warn!("读视频信息失败：{err}");
            return None;
        }
    };
    let Some(video) = parse_video_size(&info) else {
        tracing::warn!("视频尺寸解析不了：{}", info.trim());
        return None;
    };
    let preview = std::env::temp_dir().join(format!("fraqon-preview-{}.png", std::process::id()));
    let preview_s = preview.to_string_lossy().into_owned();
    if let Err(err) = run_tool(
        "fraqon-video",
        &["frame", &source, &preview_s, "--max", &max.to_string()],
    ) {
        tracing::warn!("抽预览帧失败：{err}");
        return None;
    }
    let png = match std::fs::read(&preview) {
        Ok(bytes) => bytes,
        Err(err) => {
            tracing::warn!("读预览图失败：{err}");
            return None;
        }
    };
    let _ = std::fs::remove_file(&preview);
    Some((video, png))
}

/// 移到 `~/.Trash`，重名时补时间戳；失败就保留原文件。
fn move_to_trash(path: &std::path::Path) -> std::io::Result<std::path::PathBuf> {
    let home =
        std::env::var_os("HOME").ok_or_else(|| std::io::Error::other("没有 HOME 环境变量"))?;
    let trash = std::path::PathBuf::from(home).join(".Trash");
    std::fs::create_dir_all(&trash)?;
    let name = path
        .file_name()
        .map(|n| n.to_os_string())
        .unwrap_or_else(|| "fraqon-recording".into());
    let mut dest = trash.join(&name);
    if dest.exists() {
        let stem = path
            .file_stem()
            .map(|s| s.to_string_lossy().into_owned())
            .unwrap_or_else(|| "fraqon".into());
        let ext = path
            .extension()
            .map(|e| format!(".{}", e.to_string_lossy()))
            .unwrap_or_default();
        let stamp = stamp();
        dest = trash.join(format!("{stem}-{stamp}{ext}"));
    }
    std::fs::rename(path, &dest)?;
    Ok(dest)
}

fn parse_video_size(text: &str) -> Option<(f32, f32)> {
    let body = text.trim().strip_prefix("VIDEO ")?;
    let size = body.split_whitespace().next()?;
    let (w, h) = size.split_once('x')?;
    Some((w.parse().ok()?, h.parse().ok()?))
}

/// 从保存目录里的图片文件还原成 Frame（解码成 RGBA8）。
fn frame_from_file(path: &std::path::Path) -> Option<Frame> {
    let bytes = std::fs::read(path).ok()?;
    let image = skia_safe::Image::from_encoded(skia_safe::Data::new_copy(&bytes))?;
    let (w, h) = (image.width(), image.height());
    if w <= 0 || h <= 0 {
        return None;
    }
    let info = skia_safe::ImageInfo::new(
        (w, h),
        skia_safe::ColorType::RGBA8888,
        skia_safe::AlphaType::Unpremul,
        None,
    );
    let mut rgba = vec![0u8; (w as usize) * (h as usize) * 4];
    if !image.read_pixels(
        &info,
        &mut rgba,
        w as usize * 4,
        (0, 0),
        skia_safe::image::CachingHint::Allow,
    ) {
        return None;
    }
    Some(Frame {
        size: fraqon_core::Size::new(f64::from(w), f64::from(h)),
        scale: 2.0,
        rgba: std::sync::Arc::from(rgba),
    })
}

/// 贴图库里每张图下面的说明：物理像素尺寸。
fn label_of(frame: &Frame) -> String {
    format!(
        "{} × {}",
        frame.size.width.round() as i32,
        frame.size.height.round() as i32
    )
}

/// 把文本塞进系统剪贴板。
fn copy_text(text: &str) -> Result<(), String> {
    use std::io::Write;
    let mut child = std::process::Command::new("pbcopy")
        .stdin(std::process::Stdio::piped())
        .spawn()
        .map_err(|err| err.to_string())?;
    if let Some(stdin) = child.stdin.as_mut() {
        stdin
            .write_all(text.as_bytes())
            .map_err(|err| err.to_string())?;
    }
    child.wait().map_err(|err| err.to_string())?;
    Ok(())
}

/// 系统通知：比弹窗轻，不打断手里的活。
fn notify(title: &str, body: &str) {
    let script = format!(
        "display notification \"{}\" with title \"{}\"",
        body.replace('"', "'"),
        title.replace('"', "'")
    );
    let _ = std::process::Command::new("osascript")
        .arg("-e")
        .arg(script)
        .spawn();
}

/// 录屏 / 录音的落盘目录：`~/<sub>/Fraqon`。
fn dirs_recordings(sub: &str) -> std::path::PathBuf {
    let home = std::env::var("HOME").unwrap_or_default();
    std::path::PathBuf::from(home).join(sub).join("Fraqon")
}

/// 文件名时间戳：`20261208-153012`。
fn stamp() -> String {
    chrono::Local::now().format("%Y%m%d-%H%M%S").to_string()
}

/// 热键预设 → 平台热键。
/// 菜单项 id → 动作。id 字符串和 `traymenu::entries` 里的一一对应。
fn action_for(id: &str) -> Option<MenuAction> {
    Some(match id {
        "capture" => MenuAction::Capture,
        "long" => MenuAction::CaptureLong,
        "multi" => MenuAction::CaptureMulti,
        "pinclip" => MenuAction::PinClipboard,
        "delayfull" => MenuAction::DelayFull,
        "frame" => MenuAction::Frame,
        "ocr" => MenuAction::Ocr,
        "translate" => MenuAction::Translate,
        "record" => MenuAction::Record,
        "recordpause" => MenuAction::RecordPause,
        "recordarea" => MenuAction::RecordArea,
        "audio" => MenuAction::Audio,
        "pinlib" => MenuAction::PinLib,
        "clipboard" => MenuAction::Clipboard,
        "shelf" => MenuAction::Shelf,
        "opendoc" => MenuAction::OpenDocument,
        "search" => MenuAction::Search,
        "palette" => MenuAction::Palette,
        "reveal" => MenuAction::Reveal,
        "prefs" => MenuAction::Preferences,
        "quit" => MenuAction::Quit,
        _ => return None,
    })
}

/// 把录制态收到的一次按键转成 `KeyCombo`。
///
/// 规则：Esc 取消录制；字母键必须带修饰键（否则一按 A 就把全系统输入法吃掉）；
/// F 键可以单独用。其余空格、回车、删除按名字记。
/// 单独的修饰键：录制时忽略，避免它把「等待主键」的状态提前结束。
fn is_modifier_key(key: &Key) -> bool {
    matches!(
        key,
        Key::Named(
            NamedKey::Alt
                | NamedKey::AltGraph
                | NamedKey::Control
                | NamedKey::Shift
                | NamedKey::Super
                | NamedKey::Meta
                | NamedKey::Hyper
                | NamedKey::Symbol
                | NamedKey::Fn
                | NamedKey::CapsLock
        )
    )
}

fn recorded_combo(
    key: &Key,
    physical: Option<&winit::keyboard::PhysicalKey>,
    mods: ModifiersState,
) -> Option<KeyCombo> {
    let key_name = match key {
        Key::Named(NamedKey::Escape) => return None,
        Key::Named(NamedKey::Space) => "Space".to_owned(),
        Key::Named(NamedKey::Enter) => "Enter".to_owned(),
        Key::Named(NamedKey::Tab) => "Tab".to_owned(),
        Key::Named(NamedKey::Backspace | NamedKey::Delete) => "Delete".to_owned(),
        Key::Named(named) => {
            let name = format!("{named:?}");
            let digits = name.strip_prefix('F')?;
            let n: u8 = digits.parse().ok()?;
            format!("F{n}")
        }
        Key::Character(ch) => {
            // 按住 ⌥ 时逻辑键会变成「˚」「◊」这类组合字符，直接记下来没法注册；
            // 所以字母数字一律按物理键位还原成 A–Z / 0–9。
            let physical_char = physical.and_then(physical_char);
            let mut chars = ch.chars();
            let first = chars.next()?;
            let single = chars.next().is_none();
            let first = match (physical_char, single && first.is_ascii_alphanumeric()) {
                (Some(pc), _) => pc,
                (None, true) => first,
                (None, false) => return None,
            };
            if first.is_ascii_alphabetic()
                && !(mods.alt_key() || mods.control_key() || mods.super_key())
            {
                return None;
            }
            first.to_ascii_uppercase().to_string()
        }
        _ => return None,
    };
    let mut combo = String::new();
    if mods.control_key() {
        combo.push_str("Ctrl+");
    }
    if mods.alt_key() {
        combo.push_str("Alt+");
    }
    if mods.shift_key() {
        combo.push_str("Shift+");
    }
    if mods.super_key() {
        combo.push_str("Meta+");
    }
    combo.push_str(&key_name);
    Some(KeyCombo::new(&combo))
}

/// 物理键位 → 字符。只覆盖字母、数字和常用符号，够录制快捷键用。
fn physical_char(key: &winit::keyboard::PhysicalKey) -> Option<char> {
    use winit::keyboard::{KeyCode, PhysicalKey};
    let PhysicalKey::Code(code) = key else {
        return None;
    };
    let c = match code {
        KeyCode::KeyA => 'A',
        KeyCode::KeyB => 'B',
        KeyCode::KeyC => 'C',
        KeyCode::KeyD => 'D',
        KeyCode::KeyE => 'E',
        KeyCode::KeyF => 'F',
        KeyCode::KeyG => 'G',
        KeyCode::KeyH => 'H',
        KeyCode::KeyI => 'I',
        KeyCode::KeyJ => 'J',
        KeyCode::KeyK => 'K',
        KeyCode::KeyL => 'L',
        KeyCode::KeyM => 'M',
        KeyCode::KeyN => 'N',
        KeyCode::KeyO => 'O',
        KeyCode::KeyP => 'P',
        KeyCode::KeyQ => 'Q',
        KeyCode::KeyR => 'R',
        KeyCode::KeyS => 'S',
        KeyCode::KeyT => 'T',
        KeyCode::KeyU => 'U',
        KeyCode::KeyV => 'V',
        KeyCode::KeyW => 'W',
        KeyCode::KeyX => 'X',
        KeyCode::KeyY => 'Y',
        KeyCode::KeyZ => 'Z',
        KeyCode::Digit0 => '0',
        KeyCode::Digit1 => '1',
        KeyCode::Digit2 => '2',
        KeyCode::Digit3 => '3',
        KeyCode::Digit4 => '4',
        KeyCode::Digit5 => '5',
        KeyCode::Digit6 => '6',
        KeyCode::Digit7 => '7',
        KeyCode::Digit8 => '8',
        KeyCode::Digit9 => '9',
        KeyCode::Minus => '-',
        KeyCode::Equal => '=',
        KeyCode::BracketLeft => '[',
        KeyCode::BracketRight => ']',
        KeyCode::Semicolon => ';',
        KeyCode::Quote => '\'',
        KeyCode::Comma => ',',
        KeyCode::Period => '.',
        KeyCode::Slash => '/',
        KeyCode::Backslash => '\\',
        _ => return None,
    };
    Some(c)
}

/// 数字键 → 工具栏按钮。键位表来自偏好，改键后这里自动跟着变。
fn tool_button_for_key(keys: &str, ch: &str) -> Option<fraqon_overlay::ToolbarButton> {
    use fraqon_overlay::ToolbarButton as B;
    let order = fraqon_overlay::TOOL_ORDER;
    let mut chars = ch.chars();
    let first = chars.next()?;
    if chars.next().is_some() {
        return None;
    }
    let index = keys.chars().position(|c| c == first)?;
    order.get(index).copied()
}

/// 系统当前是否深色。用 AppKit 的 effectiveAppearance，而不是某个窗口的
/// 外观状态——偏好窗口可能还没建，覆盖层也可能还没开。
fn system_is_dark() -> bool {
    use objc2::MainThreadMarker;
    use objc2_app_kit::NSApplication;

    let Some(mtm) = MainThreadMarker::new() else {
        return false;
    };
    let app = NSApplication::sharedApplication(mtm);
    app.effectiveAppearance()
        .name()
        .to_string()
        .contains("Dark")
}

/// 抓一帧整屏。抽成函数是为了让线程体保持最小。
fn capture_once(
    warm: Option<Arc<fraqon_capture_mac::MacCapture>>,
    display: usize,
    shows_cursor: bool,
    exclude_window: Option<u32>,
    exclude_extra: Vec<u32>,
    base: Instant,
) -> Result<(Frame, Arc<fraqon_capture_mac::MacCapture>), fraqon_capture::CaptureError> {
    use fraqon_capture::ScreenCapture;

    if !screen_permission_cached() {
        return Err(fraqon_capture::CaptureError::PermissionDenied);
    }
    // 指针设置变了就得换后端：`showsCursor` 是在建 config 时定死的。
    let capture = match warm {
        Some(capture) if capture.shows_cursor() == shows_cursor => capture,
        _ => {
            let started = Instant::now();
            let capture = Arc::new(fraqon_capture_mac::MacCapture::new_with_cursor(
                shows_cursor,
            )?);
            tracing::debug!("枚举显示器 {:?}", started.elapsed());
            capture
        }
    };
    let t_cfg = Instant::now();
    capture.set_exclude_window(exclude_window);
    capture.set_exclude_extra(exclude_extra);
    let (frame, timing) = capture.grab_with_timing(display)?;
    tracing::debug!(
        "抓帧内部起于 {:?}，配置 {:?}，抓帧 {:?}（filter {:?} / capture {:?} / convert {:?}）",
        t_cfg.duration_since(base),
        t_cfg.duration_since(base),
        t_cfg.elapsed(),
        timing.filter,
        timing.capture,
        timing.convert
    );
    Ok((frame, capture))
}

/// `CGPreflightScreenCaptureAccess` 的带缓存版本。
///
/// 这个查询每次都要走一趟 TCC，实测 9.6–13.1 ms，而它正好在抓帧线程的第一行——
/// 也就是「触发 → 帧到达」里白白多出来的那十毫秒。缓存 30 s：权限中途被撤销时，
/// 最多半分钟后重新发现；即便缓存过期前就撤了，抓帧本身也会返回权限错误。
fn screen_permission_cached() -> bool {
    use std::sync::Mutex;
    use std::time::Duration;
    static SLOT: Mutex<Option<(Instant, bool)>> = Mutex::new(None);
    let mut slot = SLOT.lock().unwrap_or_else(|poison| poison.into_inner());
    if let Some((at, ok)) = *slot
        && at.elapsed() < Duration::from_secs(30)
    {
        return ok;
    }
    let ok = MacSystem::has_screen_permission();
    *slot = Some((Instant::now(), ok));
    ok
}

/// 取 winit 窗口对应的原生窗口号，抓帧端用它排掉覆盖层。
fn overlay_window_id(window: &Window) -> Option<u32> {
    use objc2::MainThreadMarker;
    use winit::raw_window_handle::{HasWindowHandle, RawWindowHandle};

    if MainThreadMarker::new().is_none() {
        return None;
    }
    let handle = window.window_handle().ok()?;
    let RawWindowHandle::AppKit(handle) = handle.as_raw() else {
        return None;
    };
    // SAFETY: ns_view 归 winit 所有，窗口存活；主线程上读取窗口号。
    unsafe {
        let view = &*handle.ns_view.as_ptr().cast::<objc2_app_kit::NSView>();
        view.window().map(|w| w.windowNumber().max(0) as u32)
    }
}

/// 把覆盖层窗口提到菜单栏之上，并铺满整块屏幕。
///
/// winit 的 `WindowLevel` 最高只到 `NSFloatingWindowLevel`（3），够不到菜单栏
/// （25）。普通窗口会被系统压到菜单栏下方，截到的帧整体下沉 32 pt。
fn cover_screen(window: &Window, size: PhysicalSize<u32>, scale: f64, origin: (f64, f64)) {
    use objc2::MainThreadMarker;
    use objc2_app_kit::{NSScreen, NSStatusWindowLevel, NSWindowCollectionBehavior};
    use winit::raw_window_handle::{HasWindowHandle, RawWindowHandle};

    let Ok(handle) = window.window_handle() else {
        return;
    };
    let RawWindowHandle::AppKit(handle) = handle.as_raw() else {
        return;
    };
    let Some(mtm) = MainThreadMarker::new() else {
        return;
    };
    // SAFETY: ns_view 由 winit 提供，窗口在本调用期间存活；NSWindow 的调用都在主线程。
    unsafe {
        let view = &*handle.ns_view.as_ptr().cast::<objc2_app_kit::NSView>();
        let Some(ns_window) = view.window() else {
            return;
        };
        // 覆盖层只在冻结帧铺满后才上屏，但窗口本身仍保持 transparent：
        // 标注态要露出底图，贴图/工具栏周围也可能有圆角透明区域，窗口若不透明
        // 会把这些地方填成死灰。鼠标命中和 hover 由激活状态决定，不靠 opaque。
        ns_window.setOpaque(false);
        ns_window.setBackgroundColor(Some(&objc2_app_kit::NSColor::clearColor()));
        // 内容视图的图层默认可能仍按不透明合成，把透明洞填成黑色；
        // 显式给根图层一个全透明底色，长截图才能透出下面的实时页面。
        if let Some(content) = ns_window.contentView() {
            content.setWantsLayer(true);
            if let Some(layer) = content.layer() {
                layer.setOpaque(false);
                let clear = objc2_core_graphics::CGColor::new_srgb(0.0, 0.0, 0.0, 0.0);
                layer.setBackgroundColor(Some(&clear));
            }
        }
        // 遮罩要贴到屏幕物理边缘；系统投影会在窗口四周留 1px 透明边，
        // 看上去就是蒙版没铺满，顶部和右侧尤其明显。
        ns_window.setHasShadow(false);
        ns_window.setLevel(NSStatusWindowLevel + 1);
        ns_window.setCollectionBehavior(
            ns_window.collectionBehavior()
                | NSWindowCollectionBehavior::CanJoinAllSpaces
                | NSWindowCollectionBehavior::Stationary,
        );
        // 多屏：找和这块窗口同原点同尺寸的那块 NSScreen，别一律铺主屏。
        //
        // 只按尺寸找，两块同型号外接（尺寸一模一样）时会永远命中第一块；
        // 所以先按「原点 + 尺寸」精确匹配，再退回按尺寸，最后才铺主屏。
        let screens = NSScreen::screens(mtm);
        let want_w = size.width as f64 / scale;
        let want_h = size.height as f64 / scale;
        // CG 原点是主屏左上、y 向下；NSScreen.frame 原点是主屏左下、y 向上。
        let main_height = NSScreen::mainScreen(mtm)
            .map(|screen| screen.frame().size.height)
            .unwrap_or(0.0);
        let want_x = origin.0;
        let want_y = main_height - origin.1 - want_h;
        let by_both = screens.iter().find(|screen| {
            let frame = screen.frame();
            (frame.size.width - want_w).abs() < 1.0
                && (frame.size.height - want_h).abs() < 1.0
                && (frame.origin.x - want_x).abs() < 1.0
                && (frame.origin.y - want_y).abs() < 1.0
        });
        let by_size = screens.iter().find(|screen| {
            let frame = screen.frame();
            (frame.size.width - want_w).abs() < 1.0 && (frame.size.height - want_h).abs() < 1.0
        });
        match by_both.or(by_size) {
            Some(screen) => ns_window.setFrame_display(screen.frame(), true),
            None => {
                if let Some(screen) = NSScreen::mainScreen(mtm) {
                    ns_window.setFrame_display(screen.frame(), true);
                }
            }
        }
    }
}

/// 只激活本应用，不动窗口可见性。
///
/// 建窗时若顺手 `makeKeyAndOrderFront`，窗口会在画面到位之前就上屏，
/// 露出窗口自带的黑底——用户看到的就是「每次截图黑屏闪一下」。
/// 把窗口标记为「不参与屏幕捕捉」。
///
/// `NSWindowSharingNone` 是 AppKit 给截屏 API 的约定：窗口仍正常显示，
/// 但 window server 不会把它交给 `CGWindowListCreateImage` /
/// `SCShareableContent` / `screencapture`。
fn hide_window_from_capture(window: &winit::window::Window) {
    use winit::raw_window_handle::{HasWindowHandle, RawWindowHandle};
    let Ok(handle) = window.window_handle() else {
        return;
    };
    let RawWindowHandle::AppKit(handle) = handle.as_raw() else {
        return;
    };
    // SAFETY: ns_view 由 winit 提供，窗口在本调用期间存活；AppKit 调用在主线程。
    unsafe {
        let view = &*handle.ns_view.as_ptr().cast::<objc2_app_kit::NSView>();
        if let Some(ns_window) = view.window() {
            ns_window.setSharingType(objc2_app_kit::NSWindowSharingType::None);
        }
    }
}

fn activate_app() {
    use objc2::MainThreadMarker;
    use objc2_app_kit::NSApplication;

    let Some(mtm) = MainThreadMarker::new() else {
        return;
    };
    let app = NSApplication::sharedApplication(mtm);
    app.activate();
}

/// 把已经上屏的覆盖层变成 key window。
///
/// 不做这一步的后果很具体：不开输入法时键盘事件还能收到，但一旦
/// `set_ime_allowed(true)`，字符会进输入上下文，而上下文没有焦点客户端，直接
/// 被丢掉——表现就是「文字工具点了没反应」。
fn focus_overlay(window: &Window) {
    use objc2::MainThreadMarker;
    use objc2_app_kit::NSView;
    use winit::raw_window_handle::{HasWindowHandle, RawWindowHandle};

    let Ok(handle) = window.window_handle() else {
        return;
    };
    let RawWindowHandle::AppKit(handle) = handle.as_raw() else {
        return;
    };
    let Some(_mtm) = MainThreadMarker::new() else {
        return;
    };
    // SAFETY: 都在主线程，且视图/窗口在调用期间存活。
    unsafe {
        let view = &*handle.ns_view.as_ptr().cast::<NSView>();
        if let Some(ns_window) = view.window() {
            ns_window.makeKeyAndOrderFront(None);
        }
    }
}

/// 窗口在全局坐标里的矩形（点，主屏左上为原点、y 向下）。
///
/// `NSWindow::frame` 是 AppKit 的左下原点；winit 的 `outer_position` 在窗口被
/// `setFrame` 直接搬走之后可能还是旧值，缩略图不能靠它做命中。
fn window_global_frame(window: &winit::window::Window) -> Option<(f64, f64, f64, f64)> {
    use objc2::MainThreadMarker;
    use objc2_app_kit::{NSScreen, NSView};
    use winit::raw_window_handle::{HasWindowHandle, RawWindowHandle};

    let handle = window.window_handle().ok()?;
    let RawWindowHandle::AppKit(handle) = handle.as_raw() else {
        return None;
    };
    let mtm = MainThreadMarker::new()?;
    unsafe {
        let view = &*handle.ns_view.as_ptr().cast::<NSView>();
        let frame = view.window()?.frame();
        let h = NSScreen::mainScreen(mtm)?.frame().size.height;
        Some((
            frame.origin.x,
            h - frame.origin.y - frame.size.height,
            frame.size.width,
            frame.size.height,
        ))
    }
}

/// 光标在全局坐标里的位置（点，主屏左上为原点、y 向下）。
///
/// `NSEvent::mouseLocation` 用的是 AppKit 的**左下**原点，所以要用主屏高度翻一下。
/// 长截图的抓帧循环：抓一帧 → 拼一段 → 滚一下，直到画面不再变化或接不上。
///
/// 全程在后台线程跑，主线程只等最后那一帧。滚动事件用像素单位，
/// 一次 100 px，配合 250 ms 的间隔，页面滚动动画基本都能落稳。
const LONG_SCROLL_PX: i32 = 100;
const LONG_STEP_MS: u64 = 250;
const LONG_MAX_STEPS: usize = 80;
const LONG_SETTLE_STEPS: usize = 2;

fn run_long(
    capture: Arc<fraqon_capture_mac::MacCapture>,
    display: usize,
    roi: Rect<fraqon_core::DisplaySpace>,
    scale: f64,
    at: Point<fraqon_core::Global>,
) -> Result<Frame, String> {
    // 覆盖层刚隐藏，合成器还要一两帧才把它真正撤下来；不等就会把蒙版
    // 和选区边框抓进第一帧里。
    std::thread::sleep(std::time::Duration::from_millis(350));
    let mut stitcher: Option<fraqon_core::scroll::Stitcher> = None;
    let mut idle = 0;
    for step in 0..LONG_MAX_STEPS {
        match capture.grab_region_with_timing(display, roi) {
            Ok((frame, _)) => {
                let w = frame.size.width as usize;
                let h = frame.size.height as usize;
                if std::env::var("FRAQON_LONG_DUMP").is_ok() {
                    let path = format!("/tmp/f18-frame-{step}.raw");
                    let _ = std::fs::write(path, frame.rgba.as_ref());
                }
                match stitcher.as_mut() {
                    None => {
                        let mut fresh =
                            fraqon_core::scroll::Stitcher::new(w, h, frame.rgba.to_vec());
                        // 新图先过一遍 push 的尺寸校验，省得后面每帧都信任它。
                        let _ = fresh.push(w, h, &frame.rgba);
                        stitcher = Some(fresh);
                    }
                    Some(stitch) => match stitch.push(w, h, &frame.rgba) {
                        fraqon_core::scroll::Merge::Appended(rows) => {
                            tracing::debug!("拼上 {rows} 行");
                            idle = 0;
                        }
                        fraqon_core::scroll::Merge::Duplicate => {
                            idle += 1;
                            if idle >= LONG_SETTLE_STEPS {
                                tracing::info!("画面 {LONG_SETTLE_STEPS} 帧没动，长截图收工");
                                break;
                            }
                        }
                        fraqon_core::scroll::Merge::Mismatch => {
                            tracing::info!("第 {step} 帧接不上（横向漂移或内容变了），收工");
                            break;
                        }
                    },
                }
                if let Some(stitch) = stitcher.as_ref()
                    && stitch.height() >= fraqon_core::scroll::max_rows(stitch.width())
                {
                    tracing::info!("长度到上限了（{} 行），收工", stitch.height());
                    break;
                }
            }
            Err(err) => {
                if stitcher.is_none() {
                    return Err(format!("第一帧就没抓到：{err}"));
                }
                tracing::warn!("中途抓帧失败：{err}");
                break;
            }
        }
        scroll_at(at, -LONG_SCROLL_PX);
        std::thread::sleep(std::time::Duration::from_millis(LONG_STEP_MS));
    }
    let Some(stitch) = stitcher else {
        return Err("一帧都没抓到".to_owned());
    };
    let (w, h, rgba) = stitch.finish();
    if h <= 1 {
        return Err("长图高度不足".to_owned());
    }
    Ok(Frame {
        size: Size::new(w as f64, h as f64),
        scale,
        rgba: rgba.into(),
    })
}

/// 把滚轮定向投递给页面所属进程：覆盖层仍是前台，普通 HID 滚轮会被
/// 覆盖层自己吃掉，定向投递才能让下面的页面动。
fn scroll_pid(at: Point<fraqon_core::Global>, pid: i32, lines: i32) {
    use objc2_core_graphics::{CGEvent, CGScrollEventUnit};
    let Some(event) =
        CGEvent::new_scroll_wheel_event2(None, CGScrollEventUnit::Line, 1, lines, 0, 0)
    else {
        tracing::warn!("合成定向滚轮事件失败");
        return;
    };
    CGEvent::set_location(
        Some(&event),
        objc2_core_foundation::CGPoint::new(at.x, at.y),
    );
    CGEvent::post_to_pid(pid, Some(&event));
}

/// 定向投递像素级滚轮事件：触控板的小增量也能逐帧还原，
/// 不会像按「行」投递那样一顿一顿。
fn scroll_pid_pixels(at: Point<fraqon_core::Global>, pid: i32, pixels: i32) {
    use objc2_core_graphics::{CGEvent, CGScrollEventUnit};
    let Some(event) =
        CGEvent::new_scroll_wheel_event2(None, CGScrollEventUnit::Pixel, 1, pixels, 0, 0)
    else {
        tracing::warn!("合成定向像素滚轮失败");
        return;
    };
    CGEvent::set_location(
        Some(&event),
        objc2_core_foundation::CGPoint::new(at.x, at.y),
    );
    CGEvent::post_to_pid(pid, Some(&event));
}

/// 向系统 HID 层注入一次按行滚轮。PageUp/PageDown 与自动滚动用。
fn scroll_at_hid_lines(at: Point<fraqon_core::Global>, lines: i32) {
    use objc2_core_graphics::{CGEvent, CGEventTapLocation, CGScrollEventUnit};
    let Some(event) =
        CGEvent::new_scroll_wheel_event2(None, CGScrollEventUnit::Line, 1, lines, 0, 0)
    else {
        tracing::warn!("合成滚轮事件失败，长截图可能滚不动");
        return;
    };
    CGEvent::set_location(
        Some(&event),
        objc2_core_foundation::CGPoint::new(at.x, at.y),
    );
    CGEvent::post(CGEventTapLocation::HIDEventTap, Some(&event));
}

/// 向系统 HID 层注入一次像素滚轮。必需走这一层：PostToPid 对 Safari
/// 不生效，而 SessionEventTap 在覆盖层/工具条窗为 key 时会被吞掉。
fn scroll_at_hid(at: Point<fraqon_core::Global>, pixels: i32) {
    use objc2_core_graphics::{CGEvent, CGEventTapLocation, CGScrollEventUnit};
    let Some(event) =
        CGEvent::new_scroll_wheel_event2(None, CGScrollEventUnit::Pixel, 1, pixels, 0, 0)
    else {
        tracing::warn!("合成滚轮事件失败，长截图可能滚不动");
        return;
    };
    CGEvent::set_location(
        Some(&event),
        objc2_core_foundation::CGPoint::new(at.x, at.y),
    );
    CGEvent::post(CGEventTapLocation::HIDEventTap, Some(&event));
}

/// 在指定点合成一次滚轮事件。用像素单位，滚动条位置没变的话也能感知到。
fn scroll_at(at: Point<fraqon_core::Global>, pixels: i32) {
    use objc2_core_graphics::{CGEvent, CGEventTapLocation, CGScrollEventUnit};
    // 用会话层而不是 HID 层投递：打包版由 LaunchServices 启动时，
    // HID 合成滚轮会被前台窗口吞掉；会话层配合辅助功能授权在两版都稳定。
    let Some(event) =
        CGEvent::new_scroll_wheel_event2(None, CGScrollEventUnit::Pixel, 1, pixels, 0, 0)
    else {
        tracing::warn!("合成滚轮事件失败，长截图可能滚不动");
        return;
    };
    CGEvent::set_location(
        Some(&event),
        objc2_core_foundation::CGPoint::new(at.x, at.y),
    );
    CGEvent::post(CGEventTapLocation::SessionEventTap, Some(&event));
}

fn global_cursor_points() -> Option<(f64, f64)> {
    use objc2_app_kit::{NSEvent, NSScreen};

    let mtm = objc2::MainThreadMarker::new()?;
    let screen = NSScreen::mainScreen(mtm)?;
    let height = screen.frame().size.height;
    let at = NSEvent::mouseLocation();
    Some((at.x, height - at.y))
}

/// 拍一张当前系统指针。先转 PNG 交给 Skia 解码，省得自己判断 NSBitmapImageRep
/// 的通道顺序与预乘格式。
fn snapshot_cursor() -> Option<CursorSnapshot> {
    use objc2_app_kit::{NSBitmapImageFileType, NSBitmapImageRep, NSCursor};
    use objc2_foundation::NSDictionary;

    let cursor = NSCursor::currentSystemCursor()?;
    let image = cursor.image();
    let tiff = image.TIFFRepresentation()?;
    let rep = NSBitmapImageRep::imageRepWithData(&tiff)?;
    // SAFETY: `representationUsingType:properties:` 只是读取位图并编码，入参为空字典。
    let png = unsafe {
        rep.representationUsingType_properties(NSBitmapImageFileType::PNG, &NSDictionary::new())
    }?;
    let bytes = png.to_vec();
    let decoded = skia_safe::Image::from_encoded(skia_safe::Data::new_copy(&bytes))?;
    let width = decoded.width().max(1) as u32;
    let height = decoded.height().max(1) as u32;
    let info = skia_safe::ImageInfo::new(
        (width as i32, height as i32),
        skia_safe::ColorType::RGBA8888,
        skia_safe::AlphaType::Unpremul,
        None,
    );
    let mut rgba = vec![0u8; width as usize * height as usize * 4];
    if !decoded.read_pixels(
        &info,
        &mut rgba,
        width as usize * 4,
        (0, 0),
        skia_safe::image::CachingHint::Allow,
    ) {
        return None;
    }
    let hot = cursor.hotSpot();
    let (at_x, at_y) = global_cursor_points()?;
    Some(CursorSnapshot {
        rgba,
        width,
        height,
        hot_x: hot.x,
        hot_y: hot.y,
        at_x,
        at_y,
    })
}

/// 把指针按热点贴到帧上。指针原图是预乘? 这里统一按非预乘 RGBA 做 alpha 混合。
fn composite_cursor(
    frame: Frame,
    cursor: &CursorSnapshot,
    display_origin: (f64, f64),
    scale: f64,
) -> Frame {
    let width = frame.size.width as usize;
    let height = frame.size.height as usize;
    if width == 0 || height == 0 || frame.rgba.len() < width * height * 4 {
        return frame;
    }
    let mut pixels = frame.rgba.to_vec();
    let origin_x = ((cursor.at_x - display_origin.0) * scale - cursor.hot_x * scale).round() as i64;
    let origin_y = ((cursor.at_y - display_origin.1) * scale - cursor.hot_y * scale).round() as i64;
    for row in 0..cursor.height as i64 {
        let dy = origin_y + row;
        if dy < 0 || dy >= height as i64 {
            continue;
        }
        for col in 0..cursor.width as i64 {
            let dx = origin_x + col;
            if dx < 0 || dx >= width as i64 {
                continue;
            }
            let src = ((row as usize * cursor.width as usize) + col as usize) * 4;
            let dst = ((dy as usize * width) + dx as usize) * 4;
            let a = f64::from(cursor.rgba[src + 3]) / 255.0;
            if a <= 0.0 {
                continue;
            }
            for channel in 0..3 {
                let under = f64::from(pixels[dst + channel]);
                let over = f64::from(cursor.rgba[src + channel]);
                pixels[dst + channel] = (over * a + under * (1.0 - a)).round() as u8;
            }
            pixels[dst + 3] = 255;
        }
    }
    Frame {
        size: frame.size,
        scale: frame.scale,
        rgba: std::sync::Arc::from(pixels.into_boxed_slice()),
    }
}

/// 光标落在哪块 winit 显示器上。命中不到就返回 `None`（调用方退回主屏）。
fn pick_monitor(
    monitors: &[winit::monitor::MonitorHandle],
    cursor: Option<(f64, f64)>,
) -> Option<winit::monitor::MonitorHandle> {
    let (cx, cy) = cursor?;
    monitors
        .iter()
        .find(|monitor| {
            let scale = monitor.scale_factor();
            let pos = monitor.position();
            let size = monitor.size();
            let x0 = pos.x as f64 / scale;
            let y0 = pos.y as f64 / scale;
            let w = size.width as f64 / scale;
            let h = size.height as f64 / scale;
            cx >= x0 && cx < x0 + w && cy >= y0 && cy < y0 + h
        })
        .cloned()
}

/// 把固定 OCR 区域从一块屏映射到另一块屏。
///
/// 保留区域中心在屏幕上的相对位置和原有尺寸；新屏放不下时缩到屏内并夹住原点。
fn map_fixed_region(
    rect: Rect<Logical>,
    from_size: (f64, f64),
    to_size: (f64, f64),
) -> Rect<Logical> {
    let (from_w, from_h) = from_size;
    let (to_w, to_h) = to_size;
    if from_w <= 0.0 || from_h <= 0.0 || to_w <= 0.0 || to_h <= 0.0 {
        return rect;
    }
    // 新屏放不下时按「同一个缩放系数」等比缩小，不能宽高各自夹一遍：
    // 那样会把 4:3 的区域压成 16:9，OCR 截到的内容就偏了。
    let fit = (to_w / rect.size.width)
        .min(to_h / rect.size.height)
        .min(1.0);
    let width = (rect.size.width * fit).clamp(1.0, to_w);
    let height = (rect.size.height * fit).clamp(1.0, to_h);
    let center_x = (rect.left() + rect.size.width / 2.0) / from_w * to_w;
    let center_y = (rect.top() + rect.size.height / 2.0) / from_h * to_h;
    let x = (center_x - width / 2.0).clamp(0.0, to_w - width);
    let y = (center_y - height / 2.0).clamp(0.0, to_h - height);
    Rect::new(x, y, width, height)
}

/// 把 winit 显示器的「原点 + 尺寸」映射到 `MacCapture` 的显示器下标。
fn match_display(
    capture: &fraqon_capture_mac::MacCapture,
    origin: (f64, f64),
    size: PhysicalSize<u32>,
    scale: f64,
) -> usize {
    match_display_in(&capture.displays(), origin, size, scale)
}

/// `match_display` 的纯函数版本，方便单测。
fn match_display_in(
    displays: &[fraqon_capture_mac::DisplayInfo],
    origin: (f64, f64),
    size: PhysicalSize<u32>,
    scale: f64,
) -> usize {
    let want_w = size.width as f64 / scale;
    let want_h = size.height as f64 / scale;
    displays
        .iter()
        .position(|info| {
            (info.origin.0 - origin.0).abs() < 1.0
                && (info.origin.1 - origin.1).abs() < 1.0
                && (info.points.width - want_w).abs() < 1.0
                && (info.points.height - want_h).abs() < 1.0
        })
        .unwrap_or(0)
}

/// 把已经回还给分配器的页再还给系统。
///
/// 一次会话里同时存在四份整屏缓冲（帧、Skia 图像、呈现缓冲、裁剪副本，各 24 MB）。
/// `drop` 只是把内存还回 malloc，macOS 默认不让 RSS 掉下来；菜单栏常驻进程里
/// 这个数字会一直挂着（实测一次会话后 219 MB）。`malloc_zone_pressure_relief`
/// 让分配器把空闲页交回内核，RSS 能回落。
fn release_free_memory() {
    #[link(name = "System")]
    unsafe extern "C" {
        fn malloc_zone_pressure_relief(zone: *mut std::ffi::c_void, goal: usize) -> usize;
    }
    // SAFETY: zone 传 null 表示所有 zone，只做回收，不动活跃内存。
    unsafe {
        let _ = malloc_zone_pressure_relief(std::ptr::null_mut(), 0);
    }
}

/// 自动收录认的图片后缀。系统截图默认是 PNG，`screencapture -t` 也能出 TIFF/JPG。
fn is_image_path(path: &std::path::Path) -> bool {
    matches!(
        path.extension()
            .and_then(|ext| ext.to_str())
            .unwrap_or("")
            .to_ascii_lowercase()
            .as_str(),
        "png" | "tif" | "tiff" | "jpg" | "jpeg"
    )
}

#[cfg(test)]
mod tests {
    fn annotated_scene(width: u32, height: u32, style_open: bool) -> fraqon_overlay::OverlayScene {
        use fraqon_overlay::{AnnotateView, OverlayScene};
        use fraqon_ui::Theme;

        let mut scene = OverlayScene::sample(width, height, Theme::LIGHT);
        scene.annotate = Some(AnnotateView {
            scale: scene.scale,
            shapes: Vec::new(),
            draft: None,
            text: None,
            tool: fraqon_core::annotate::Tool::Rect,
            can_undo: false,
            can_redo: false,
            selected: None,
            tool_keys: "12345678".to_owned(),
            stroke: 4.0,
            color: [0, 0, 0, 255],
            fill: false,
            round: true,
            highlight_round: false,
            style_open,
        });
        scene
    }

    #[test]
    fn cursor_probe_reads_annotations_in_selection_space() {
        use fraqon_core::annotate::{Annotator, ResizeCorner, Tool};
        use fraqon_core::geometry::{Point, Rect};

        // 标注器内部一律用「选区局部坐标」：这里画一条 (100,100)-(300,220) 的框。
        let mut annotator = Annotator::new();
        annotator.press(Point::new(100.0, 100.0));
        annotator.drag(Point::new(300.0, 220.0));
        assert!(annotator.release());
        annotator.set_tool(Tool::Select);

        // 选区在屏幕上从 (600,450) 开始，尺寸比框大一圈。
        let selection = Rect::new(600.0, 450.0, 500.0, 400.0);

        // 全局坐标压在框线上：必须换算出缩放方向，而不是抓手。
        assert_eq!(
            super::annotate_corner_at(
                &annotator,
                selection,
                Point::new(600.0 + 302.0, 450.0 + 160.0)
            ),
            Some(ResizeCorner::Right)
        );
        assert_eq!(
            super::annotate_corner_at(
                &annotator,
                selection,
                Point::new(600.0 + 200.0, 450.0 + 222.0)
            ),
            Some(ResizeCorner::Bottom)
        );
        assert_eq!(
            super::annotate_corner_at(
                &annotator,
                selection,
                Point::new(600.0 + 301.0, 450.0 + 221.0)
            ),
            Some(ResizeCorner::BottomRight)
        );
        // 框内空白、以及离框很远的地方仍然是抓手 / 无缩放。
        assert_eq!(
            super::annotate_corner_at(
                &annotator,
                selection,
                Point::new(600.0 + 200.0, 450.0 + 150.0)
            ),
            None
        );
        assert_eq!(
            super::annotate_corner_at(
                &annotator,
                selection,
                Point::new(600.0 + 20.0, 450.0 + 20.0)
            ),
            None
        );
    }

    #[test]
    fn toolbar_patch_covers_the_hover_tooltip() {
        use fraqon_overlay::annotate::ToolbarButton;

        let (width, height) = (1920, 1200);
        let mut scene = annotated_scene(width, height, false);
        scene.hover = None;
        let base = super::App::decor_patch_rect(&scene, width, height).expect("应有补丁");
        scene.hover = Some(ToolbarButton::Cancel);
        let patch = super::App::decor_patch_rect(&scene, width, height).expect("应有补丁");
        let s = scene.scale.max(0.1);
        let sel = scene.selection;
        let sel_logical = skia_safe::Rect::from_ltrb(
            sel.left() / s,
            sel.top() / s,
            sel.right() / s,
            sel.bottom() / s,
        );
        let tip = fraqon_overlay::annotate::hover_tooltip_rect(
            width as f32 / s,
            height as f32 / s,
            sel_logical,
            ToolbarButton::Cancel,
            &scene.annotate.as_ref().expect("标注态").tool_keys,
        )
        .expect("应有提示卡");
        let (x, y, w, h) = (patch[0], patch[1], patch[2], patch[3]);
        assert!(x as f32 <= tip.left() * s, "补丁左边没盖住提示卡");
        assert!(y as f32 <= tip.top() * s, "补丁上边没盖住提示卡");
        assert!((x + w) as f32 >= tip.right() * s, "补丁右边没盖住提示卡");
        assert!((y + h) as f32 >= tip.bottom() * s, "补丁下边没盖住提示卡");
        assert!(patch[0] <= base[0], "左侧没有为提示卡扩出去");
    }

    #[test]
    fn toolbar_patch_covers_the_style_menu() {
        let (width, height) = (1920, 1200);
        let scene = annotated_scene(width, height, true);
        let patch = super::App::decor_patch_rect(&scene, width, height).expect("应有补丁");
        let s = scene.scale.max(0.1);
        let sel = scene.selection;
        let sel_logical = skia_safe::Rect::from_ltrb(
            sel.left() / s,
            sel.top() / s,
            sel.right() / s,
            sel.bottom() / s,
        );
        let menu = fraqon_overlay::annotate::style_menu_rect(
            width as f32 / s,
            height as f32 / s,
            sel_logical,
        );
        let (x, y, w, h) = (patch[0], patch[1], patch[2], patch[3]);
        assert!(x as f32 <= menu.left() * s, "补丁左边没盖住菜单");
        assert!(y as f32 <= menu.top() * s, "补丁上边没盖住菜单");
        assert!((x + w) as f32 >= menu.right() * s, "补丁右边没盖住菜单");
        assert!((y + h) as f32 >= menu.bottom() * s, "补丁下边没盖住菜单");
    }

    fn annotated_scene_at(
        width: u32,
        height: u32,
        scale: f32,
        selection_logical: [f32; 4],
        style_open: bool,
        hover: Option<fraqon_overlay::annotate::ToolbarButton>,
    ) -> fraqon_overlay::OverlayScene {
        use fraqon_overlay::{AnnotateView, OverlayScene};
        use fraqon_ui::Theme;

        let mut scene = OverlayScene::sample(width, height, Theme::LIGHT);
        scene.scale = scale;
        scene.selection = skia_safe::Rect::from_xywh(
            selection_logical[0] * scale,
            selection_logical[1] * scale,
            selection_logical[2] * scale,
            selection_logical[3] * scale,
        );
        scene.hover = hover;
        scene.annotate = Some(AnnotateView {
            scale,
            shapes: Vec::new(),
            draft: None,
            text: None,
            tool: fraqon_core::annotate::Tool::Rect,
            can_undo: false,
            can_redo: false,
            selected: None,
            tool_keys: "12345678".to_owned(),
            stroke: 4.0,
            color: [0, 0, 0, 255],
            fill: false,
            round: true,
            highlight_round: false,
            style_open,
        });
        scene
    }

    #[test]
    #[should_panic(expected = "超出补丁")]
    fn decor_assertion_panics_when_decor_escapes_patch() {
        let (width, height) = (1920, 1200);
        let scene = annotated_scene(width, height, true);
        super::App::assert_decor_within_patch(&scene, width, height, [0, 0, 1, 1]);
    }

    #[test]
    fn toolbar_patch_matrix_covers_toolbar_menu_and_tooltip() {
        use fraqon_overlay::annotate::{
            ToolbarButton, hover_tooltip_rect, style_menu_rect, toolbar_bar,
        };
        use skia_safe::Rect;

        #[derive(Clone, Copy, Debug)]
        enum Placement {
            Below,
            Above,
            Fallback,
        }

        let (vw, vh) = (960.0_f32, 700.0_f32);
        // 每种 case 都同时跑 1x 和 2x；selection 用逻辑点描述。
        let cases = [
            (
                "下方-贴左",
                [0.0, 150.0, 700.0, 300.0],
                false,
                None,
                Placement::Below,
            ),
            (
                "下方-贴右",
                [vw - 700.0, 150.0, 700.0, 300.0],
                false,
                None,
                Placement::Below,
            ),
            (
                "下方-贴顶",
                [300.0, 0.0, 700.0, 300.0],
                false,
                None,
                Placement::Below,
            ),
            (
                "上方-贴底",
                [300.0, vh - 300.0, 700.0, 300.0],
                true,
                None,
                Placement::Above,
            ),
            (
                "菜单+提示卡",
                [300.0, 200.0, 700.0, 300.0],
                true,
                Some(ToolbarButton::Cancel),
                Placement::Below,
            ),
            (
                "四边全贴",
                [0.0, 0.0, vw, vh],
                false,
                None,
                Placement::Fallback,
            ),
        ];

        for scale in [1.0_f32, 2.0] {
            for (name, sel, style_open, hover, placement) in cases {
                let width = (vw * scale) as u32;
                let height = (vh * scale) as u32;
                let scene = annotated_scene_at(width, height, scale, sel, style_open, hover);
                let patch = super::App::decor_patch_rect(&scene, width, height).expect("应有补丁");

                let sel = Rect::from_xywh(sel[0], sel[1], sel[2], sel[3]);
                let bar = toolbar_bar(vw, vh, sel);
                match placement {
                    Placement::Below => assert!(
                        bar.top() >= sel.bottom(),
                        "{name}@{scale}x: 工具条应在选区下方，bar={bar:?} sel={sel:?}"
                    ),
                    Placement::Above => assert!(
                        bar.bottom() <= sel.top(),
                        "{name}@{scale}x: 工具条应在选区上方，bar={bar:?} sel={sel:?}"
                    ),
                    Placement::Fallback => assert!(
                        bar.bottom() <= vh - 16.0 && bar.top() >= 34.0,
                        "{name}@{scale}x: 工具条应落进屏幕底部安全区，bar={bar:?}"
                    ),
                }

                let mut checks = vec![("工具条", bar)];
                if let Some(button) = hover {
                    checks.push((
                        "提示卡",
                        hover_tooltip_rect(vw, vh, sel, button, "12345678").expect("提示卡"),
                    ));
                }
                if style_open {
                    checks.push(("样式菜单", style_menu_rect(vw, vh, sel)));
                }

                let (px, py, pw, ph) = (patch[0], patch[1], patch[2], patch[3]);
                assert!(px as f32 == 0.0 || px <= width, "{name}@{scale}x: 补丁越界");
                assert!(
                    py as f32 == 0.0 || py <= height,
                    "{name}@{scale}x: 补丁越界"
                );
                assert!(
                    px + pw <= width && py + ph <= height,
                    "{name}@{scale}x: 补丁越界"
                );
                for (label, rect) in checks {
                    let (l, t, r, b) = (
                        rect.left() * scale,
                        rect.top() * scale,
                        rect.right() * scale,
                        rect.bottom() * scale,
                    );
                    assert!(
                        px as f32 <= l
                            && py as f32 <= t
                            && (px + pw) as f32 >= r
                            && (py + ph) as f32 >= b,
                        "{name}@{scale}x: 补丁没盖住{label}；patch=({px},{py},{pw},{ph}) rect=({l},{t},{r},{b})"
                    );
                }
            }
        }
    }

    #[test]
    fn patch_matrix_covers_selection_at_screen_edges() {
        use fraqon_overlay::OverlayScene;
        use fraqon_overlay::renderer::{selection_label_rect, toolbar_placeholder_rect};
        use fraqon_ui::Theme;
        use skia_safe::Rect;

        let (vw, vh) = (960.0_f32, 700.0_f32);
        let cases = [
            ("贴左", [0.0, 200.0, 220.0, 160.0]),
            ("贴顶", [300.0, 0.0, 220.0, 160.0]),
            ("贴右", [vw - 220.0, 200.0, 220.0, 160.0]),
            ("贴底", [300.0, vh - 160.0, 220.0, 160.0]),
        ];

        for scale in [1.0_f32, 2.0] {
            for (name, sel) in cases {
                let width = (vw * scale) as u32;
                let height = (vh * scale) as u32;
                let mut scene = OverlayScene::sample(width, height, Theme::LIGHT);
                scene.scale = scale;
                scene.annotate = None;
                scene.show_toolbar = true;
                scene.selection = Rect::from_xywh(
                    sel[0] * scale,
                    sel[1] * scale,
                    sel[2] * scale,
                    sel[3] * scale,
                );
                let patch = super::App::decor_patch_rect(&scene, width, height).expect("应有补丁");
                let (px, py, pw, ph) = (patch[0], patch[1], patch[2], patch[3]);
                assert!(
                    px + pw <= width && py + ph <= height,
                    "{name}@{scale}x: 补丁越界"
                );

                let screen = Rect::from_wh(width as f32, height as f32);
                let intersect = |r: Rect| {
                    let left = r.left().max(screen.left());
                    let top = r.top().max(screen.top());
                    let right = r.right().min(screen.right());
                    let bottom = r.bottom().min(screen.bottom());
                    Rect::from_ltrb(left, top, right.max(left), bottom.max(top))
                };
                let mut checks = vec![
                    ("选区", scene.selection),
                    ("尺寸标签", selection_label_rect(&scene, width as f32)),
                    ("占位工具条", toolbar_placeholder_rect(width as f32, &scene)),
                ];
                checks = checks
                    .into_iter()
                    .map(|(label, rect)| (label, intersect(rect)))
                    .filter(|(_, rect)| !rect.is_empty())
                    .collect();
                for (label, rect) in checks {
                    assert!(
                        px as f32 <= rect.left()
                            && py as f32 <= rect.top()
                            && (px + pw) as f32 >= rect.right()
                            && (py + ph) as f32 >= rect.bottom(),
                        "{name}@{scale}x: 补丁没盖住{label}；patch=({px},{py},{pw},{ph}) rect={rect:?}"
                    );
                }
            }
        }
    }

    #[test]
    fn toolbar_patch_covers_the_whole_toolbar() {
        // 工具条放大后约 626pt 宽；用 1920px@2x（960pt 视口）验证正常屏幕下
        // 整条工具条都落在补丁里。400/600pt 这种比工具条还窄的视口不属于
        // 支持范围（文档窗最小宽度本身就会把窗口撑到工具条宽度 + 16）。
        let scene = annotated_scene(1920, 1200, false);
        let patch = super::App::decor_patch_rect(&scene, 1920, 1200).expect("应有补丁");
        let s = scene.scale.max(0.1);
        let sel = scene.selection;
        let sel_logical = skia_safe::Rect::from_ltrb(
            sel.left() / s,
            sel.top() / s,
            sel.right() / s,
            sel.bottom() / s,
        );
        let bar = fraqon_overlay::annotate::toolbar_bar(1920.0 / s, 1200.0 / s, sel_logical);
        let (x, _y, w, _h) = (patch[0], patch[1], patch[2], patch[3]);
        assert!(
            x as f32 <= bar.left() * s,
            "补丁左边 {x} 没盖住工具条 {}",
            bar.left() * s
        );
        assert!(
            (x + w) as f32 >= bar.right() * s,
            "补丁右边 {} 没盖住工具条 {}",
            x + w,
            bar.right() * s
        );
    }

    #[test]
    fn limited_command_returns_output() {
        use std::process::Command;
        use std::sync::atomic::AtomicBool;
        use std::time::Duration;

        let mut cmd = Command::new("/bin/sh");
        cmd.args(["-c", "printf ok"]);
        let out = super::run_command_limited(cmd, Duration::from_secs(2), &AtomicBool::new(false))
            .expect("应有输出");
        assert_eq!(out, "ok");
    }

    #[test]
    fn limited_command_times_out() {
        use std::process::Command;
        use std::sync::atomic::AtomicBool;
        use std::time::{Duration, Instant};

        let mut cmd = Command::new("/bin/sh");
        cmd.args(["-c", "sleep 2"]);
        let started = Instant::now();
        let err =
            super::run_command_limited(cmd, Duration::from_millis(120), &AtomicBool::new(false))
                .expect_err("应超时");
        assert!(err.contains("超时"), "{err}");
        assert!(started.elapsed() < Duration::from_secs(1), "应尽快 kill");
    }

    #[test]
    fn limited_command_cancels() {
        use std::process::Command;
        use std::sync::Arc;
        use std::sync::atomic::{AtomicBool, Ordering};
        use std::time::{Duration, Instant};

        let cancel = Arc::new(AtomicBool::new(false));
        let flag = cancel.clone();
        std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(80));
            flag.store(true, Ordering::Relaxed);
        });
        let mut cmd = Command::new("/bin/sh");
        cmd.args(["-c", "sleep 2"]);
        let started = Instant::now();
        let err =
            super::run_command_limited(cmd, Duration::from_secs(2), &cancel).expect_err("应取消");
        assert_eq!(err, "已取消");
        assert!(started.elapsed() < Duration::from_secs(1), "应尽快 kill");
    }

    #[test]
    fn digit_two_selects_ellipse() {
        use fraqon_overlay::ToolbarButton as B;
        assert_eq!(
            super::tool_button_for_key("12345678", "2"),
            Some(B::Ellipse)
        );
        assert_eq!(super::tool_button_for_key("12345678", "1"), Some(B::Rect));
        assert_eq!(super::tool_button_for_key("12345678", "3"), Some(B::Text));
        assert_eq!(super::tool_button_for_key("12345678", "4"), Some(B::Arrow));
        assert_eq!(super::tool_button_for_key("12345678", "8"), Some(B::Zoom));
    }

    #[test]
    fn hotkey_recording_restores_physical_key() {
        use super::recorded_combo;
        use winit::keyboard::{Key, KeyCode, ModifiersState, NamedKey, PhysicalKey};

        // 按住 ⌥ 时逻辑键是组合字符，要按物理键位还原成 Opt+K。
        let combo = recorded_combo(
            &Key::Character("˚".into()),
            Some(&PhysicalKey::Code(KeyCode::KeyK)),
            ModifiersState::ALT,
        );
        assert_eq!(combo.map(|c| c.label()), Some("Opt+K".to_owned()));

        // 纯字母不许录：不然一按就把全系统输入法吃了。
        let plain = recorded_combo(
            &Key::Character("k".into()),
            Some(&PhysicalKey::Code(KeyCode::KeyK)),
            ModifiersState::empty(),
        );
        assert!(plain.is_none());

        // Esc 是退出录制。
        assert!(
            recorded_combo(
                &Key::Named(NamedKey::Escape),
                Some(&PhysicalKey::Code(KeyCode::Escape)),
                ModifiersState::ALT,
            )
            .is_none()
        );

        // F 键可以单独用。
        let f8 = recorded_combo(
            &Key::Named(NamedKey::F8),
            Some(&PhysicalKey::Code(KeyCode::F8)),
            ModifiersState::empty(),
        );
        assert_eq!(f8.map(|c| c.label()), Some("F8".to_owned()));
    }

    /// 录制时先按下的修饰键不能算「失败按键」，否则 ⌥ 一按录制就结束。
    #[test]
    fn modifier_key_keeps_recording_alive() {
        use super::is_modifier_key;
        use winit::keyboard::{Key, NamedKey};

        for key in [
            NamedKey::Alt,
            NamedKey::Shift,
            NamedKey::Control,
            NamedKey::Super,
        ] {
            assert!(is_modifier_key(&Key::Named(key)));
        }
        assert!(!is_modifier_key(&Key::Character("q".into())));
        assert!(!is_modifier_key(&Key::Character("œ".into())));
    }

    use super::*;
    use fraqon_capture_mac::DisplayInfo;

    fn display(x: f64, y: f64, w: f64, h: f64) -> DisplayInfo {
        DisplayInfo {
            display_id: 1,
            origin: (x, y),
            points: fraqon_core::Size::new(w, h),
            pixels: fraqon_core::Size::new(w * 2.0, h * 2.0),
            scale: 2.0,
        }
    }

    #[test]
    fn main_and_secondary_displays_map_to_their_index() {
        let displays = vec![
            display(0.0, 0.0, 1512.0, 982.0),
            display(1512.0, 0.0, 1920.0, 1080.0),
        ];
        assert_eq!(
            match_display_in(&displays, (0.0, 0.0), PhysicalSize::new(3024, 1964), 2.0),
            0
        );
        assert_eq!(
            match_display_in(&displays, (1512.0, 0.0), PhysicalSize::new(3840, 2160), 2.0),
            1
        );
    }

    /// 混合缩放：2x 内置屏 + 1x 外接屏（原点不同、尺寸不同）。
    #[test]
    fn mixed_scale_displays_map_by_origin_and_size() {
        let mut big = display(0.0, 0.0, 1512.0, 982.0);
        let mut small = display(1512.0, 0.0, 1920.0, 1080.0);
        small.pixels = fraqon_core::Size::new(1920.0, 1080.0);
        small.scale = 1.0;
        big.pixels = fraqon_core::Size::new(3024.0, 1964.0);
        let displays = vec![big, small];
        assert_eq!(
            match_display_in(&displays, (0.0, 0.0), PhysicalSize::new(3024, 1964), 2.0),
            0
        );
        assert_eq!(
            match_display_in(&displays, (1512.0, 0.0), PhysicalSize::new(1920, 1080), 1.0),
            1
        );
    }

    /// 两块同型号同尺寸的屏并排：原点不同，必须按原点分，不能永远命中第一块。
    #[test]
    fn same_size_displays_are_not_confused() {
        let displays = vec![
            display(0.0, 0.0, 1920.0, 1080.0),
            display(1920.0, 0.0, 1920.0, 1080.0),
        ];
        assert_eq!(
            match_display_in(&displays, (1920.0, 0.0), PhysicalSize::new(1920, 1080), 1.0),
            1
        );
    }

    #[test]
    fn 版本比较按数值而不是字典序() {
        use std::cmp::Ordering;
        assert_eq!(App::compare_versions("0.2.0", "0.3.0"), Ordering::Less);
        assert_eq!(App::compare_versions("0.10.0", "0.9.0"), Ordering::Greater);
        assert_eq!(App::compare_versions("v1.0.0", "1.0.0"), Ordering::Equal);
        assert_eq!(App::compare_versions("0.2.0", "0.2.0-beta"), Ordering::Less);
    }

    #[test]
    fn 对不上任何屏时退回主屏() {
        let displays = vec![display(0.0, 0.0, 1512.0, 982.0)];
        assert_eq!(
            match_display_in(&displays, (999.0, 999.0), PhysicalSize::new(800, 600), 1.0),
            0
        );
    }

    #[test]
    fn 选区边线与角点才切换缩放方向() {
        let sel = Rect::new(100.0, 100.0, 400.0, 300.0);
        // 正中间是画笔区域，不触发缩放。
        assert_eq!(resize_hit_rect(sel, Point::new(300.0, 250.0)), None);
        // 四条边分别给横向 / 纵向箭头。
        assert_eq!(
            resize_hit_rect(sel, Point::new(100.0, 250.0)),
            Some(ResizeHandle::Left)
        );
        assert_eq!(
            resize_hit_rect(sel, Point::new(500.0, 250.0)),
            Some(ResizeHandle::Right)
        );
        assert_eq!(
            resize_hit_rect(sel, Point::new(300.0, 100.0)),
            Some(ResizeHandle::Top)
        );
        assert_eq!(
            resize_hit_rect(sel, Point::new(300.0, 400.0)),
            Some(ResizeHandle::Bottom)
        );
        // 四角给对角线方向，左上 / 右下都是 NWSE。
        assert_eq!(
            resize_hit_rect(sel, Point::new(100.0, 100.0)),
            Some(ResizeHandle::TopLeft)
        );
        assert_eq!(
            resize_hit_rect(sel, Point::new(500.0, 400.0)),
            Some(ResizeHandle::BottomRight)
        );
        assert_eq!(
            resize_hit_rect(sel, Point::new(500.0, 100.0)),
            Some(ResizeHandle::TopRight)
        );
        // 离开边线 10pt 就回到普通光标。
        assert_eq!(resize_hit_rect(sel, Point::new(110.0, 250.0)), None);
    }

    #[test]
    fn fixed_ocr_region_keeps_relative_center_across_displays() {
        // 老屏 1512×982，区域在中右侧；新屏 960×540，应落在同样的相对位置。
        let mapped = map_fixed_region(
            Rect::new(900.0, 400.0, 300.0, 180.0),
            (1512.0, 982.0),
            (960.0, 540.0),
        );
        assert_eq!(
            (
                mapped.origin.x.round(),
                mapped.origin.y.round(),
                mapped.size.width,
                mapped.size.height
            ),
            (517.0, 179.0, 300.0, 180.0)
        );
    }

    #[test]
    fn fixed_ocr_region_clamps_and_shrinks_on_smaller_display() {
        let clamped = map_fixed_region(
            Rect::new(1300.0, 900.0, 200.0, 80.0),
            (1512.0, 982.0),
            (960.0, 540.0),
        );
        assert_eq!(
            (
                clamped.origin.x.round(),
                clamped.origin.y.round(),
                clamped.size.width,
                clamped.size.height
            ),
            (760.0, 460.0, 200.0, 80.0)
        );

        let shrunk = map_fixed_region(
            Rect::new(0.0, 0.0, 1600.0, 900.0),
            (1512.0, 982.0),
            (960.0, 540.0),
        );
        assert_eq!(
            (
                shrunk.origin.x,
                shrunk.origin.y,
                shrunk.size.width,
                shrunk.size.height
            ),
            (0.0, 0.0, 960.0, 540.0)
        );
    }

    #[test]
    fn fixed_ocr_region_keeps_aspect_when_one_axis_shrinks() {
        // 1600×600 在 960×540 里只能按宽度缩到 0.6，高度也必须同步缩到
        // 360，否则宽高独立夹取会把 8:3 拉成 16:9。
        let wide = map_fixed_region(
            Rect::new(0.0, 0.0, 1600.0, 600.0),
            (1512.0, 982.0),
            (960.0, 540.0),
        );
        assert_eq!(
            (wide.size.width, wide.size.height),
            (960.0, 360.0),
            "宽高必须同倍率缩小"
        );

        // 800×900 则受高度限制，宽度同步得到 480，避免被单独压成 540。
        let tall = map_fixed_region(
            Rect::new(0.0, 0.0, 800.0, 900.0),
            (1512.0, 982.0),
            (960.0, 540.0),
        );
        assert_eq!((tall.size.width, tall.size.height), (480.0, 540.0));
    }

    #[test]
    fn fixed_ocr_region_is_stable_on_same_display() {
        let rect = Rect::new(200.0, 150.0, 320.0, 220.0);
        assert_eq!(
            map_fixed_region(rect, (1512.0, 982.0), (1512.0, 982.0)),
            rect
        );
    }
}
