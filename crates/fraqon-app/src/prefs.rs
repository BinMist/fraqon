//! 偏好设置窗口：原生标题栏 + 全尺寸自绘内容。
//!
//! 为什么用「原生窗口 + 自绘内容」而不是把标题栏也画出来：红绿灯、圆角、
//! 阴影、窗口拖动、全屏按钮都是系统和用户肌肉记忆的一部分，自绘这些只有
//! 坏处。窗口内容交给 Skia（和覆盖层同一套呈现路径，见 ADR 0002），保证
//! 明暗两套主题、像素级布局都在自己的控制里。
//!
//! 窗口固定尺寸、不可缩放：布局不随尺寸变化，省掉一整套响应式规则。

#![cfg(target_os = "macos")]

use std::sync::Arc;

use fraqon_config::Settings;
use fraqon_overlay::prefs::{self, PluginInfo, PrefsItem, PrefsScene, PrefsTab, UpdateInfo};
use fraqon_ui::Theme;
use winit::dpi::{LogicalSize, PhysicalPosition, PhysicalSize};
use winit::event_loop::ActiveEventLoop;
use winit::window::{Window, WindowLevel};

use crate::present::Presenter;

pub(crate) struct PrefsWindow {
    pub(crate) window: Arc<Window>,
    presenter: Presenter,
    pub(crate) tab: PrefsTab,
    /// 插件页的数据：打开设置时由 app 层扫一遍传进来。
    pub(crate) plugins: Vec<PluginInfo>,
    /// 插件页里点了「卸载」、还差一次确认的那个下标。
    pub(crate) remove_confirm: Option<usize>,
    /// 展开命令清单的插件下标。
    pub(crate) expanded_plugin: Option<usize>,
    pub(crate) hover: Option<PrefsItem>,
    /// 正在拖的控件（目前只有质量滑杆）。
    pub(crate) dragging: Option<PrefsItem>,
    /// 正在等按键的快捷键行。非空时下一次数字键就改到这一行。
    pub(crate) capturing: Option<PrefsItem>,
    /// 展开着的下拉控件（目前只有语言）。
    pub(crate) open_select: Option<PrefsItem>,
    /// 卡片区向上滚动的距离。固定窗高下长页靠它看到底部。
    pub(crate) scroll: f32,
    /// 页内提示条：快捷键冲突之类，不弹系统通知。
    pub(crate) notice: Option<String>,
    /// 「关于」页检查更新行的状态。app 层查完/下载中往里写，窗口只负责画。
    pub(crate) update: UpdateInfo,
    size: PhysicalSize<u32>,
    scale: f64,
    /// 最后一次光标位置（物理像素）。`MouseInput` 不带坐标，按下时要靠它。
    cursor: PhysicalPosition<f64>,
}

impl PrefsWindow {
    pub(crate) fn new(
        event_loop: &ActiveEventLoop,
        tab: PrefsTab,
        plugins: Vec<PluginInfo>,
    ) -> Option<Self> {
        let t_start = std::time::Instant::now();
        let window = Arc::new(
            event_loop
                .create_window(
                    Window::default_attributes()
                        .with_title(
                            format!("Fraqon · {}", fraqon_i18n::t(fraqon_i18n::Key::WinPrefs))
                                .as_str(),
                        )
                        .with_inner_size(LogicalSize::new(
                            f64::from(prefs::WINDOW_W),
                            f64::from(prefs::WINDOW_H),
                        ))
                        .with_resizable(false)
                        .with_window_level(WindowLevel::Normal)
                        .with_visible(false),
                )
                .ok()?,
        );
        let t_win = std::time::Instant::now();
        let scale = window.scale_factor();
        let size = window.inner_size();
        // 全尺寸内容 + 透明标题栏：侧栏要能一直画到窗口顶边，红绿灯压在它上面。
        use_full_size_content(&window);
        let t_presenter = std::time::Instant::now();
        let presenter = Presenter::new(&window, size.width, size.height, scale)?;
        tracing::info!(
            "偏好窗：建 NSWindow {:?}，样式+尺寸 {:?}，Presenter {:?}",
            t_win.duration_since(t_start),
            t_win.elapsed(),
            t_presenter.elapsed()
        );
        let shown = Arc::clone(&window);
        let this = Self {
            window,
            presenter,
            tab,
            plugins,
            remove_confirm: None,
            expanded_plugin: None,
            hover: None,
            dragging: None,
            capturing: None,
            open_select: None,
            scroll: 0.0,
            notice: None,
            update: UpdateInfo::default(),
            size,
            scale,
            cursor: PhysicalPosition::new(0.0, 0.0),
        };
        // 菜单栏常驻应用的默认激活策略是 Accessory：窗口能收到点击，但永远不会
        // 成为 key window，红绿灯一直是灰的、标题栏也是灰的。开设置时临时升成
        // Regular（进 Dock、真的激活），关窗时再降回去。
        set_activation_policy(true);
        shown.set_visible(true);
        focus(&shown);
        order_front(&shown);
        Some(this)
    }

    /// 切页签：窗口尺寸不动，只把滚动位置归零。
    pub(crate) fn set_tab(&mut self, tab: PrefsTab) {
        self.tab = tab;
        self.scroll = 0.0;
    }

    /// 滚轮：正值（向上）回到顶部，负值（向下）看底部。
    pub(crate) fn wheel(&mut self, steps: f32) -> bool {
        let max = prefs::max_scroll(self.tab, &self.plugins, self.expanded_plugin);
        let next = (self.scroll - steps * 40.0).clamp(0.0, max);
        if (next - self.scroll).abs() > 0.01 {
            self.scroll = next;
            true
        } else {
            false
        }
    }

    pub(crate) fn remember_cursor(&mut self, position: PhysicalPosition<f64>) {
        self.cursor = position;
    }

    pub(crate) fn cursor(&self) -> PhysicalPosition<f64> {
        self.cursor
    }

    pub(crate) fn focus_window(&self) {
        focus(&self.window);
    }

    /// 物理坐标 → 逻辑坐标。
    fn logical(&self, position: PhysicalPosition<f64>) -> (f32, f32) {
        (
            (position.x / self.scale) as f32,
            (position.y / self.scale) as f32,
        )
    }

    /// 命中当前页签里的元素。
    pub(crate) fn hit(
        &self,
        settings: &Settings,
        position: PhysicalPosition<f64>,
    ) -> Option<PrefsItem> {
        let (x, y) = self.logical(position);
        prefs::hit_scrolled(
            &prefs::layout_with_update(self.tab, &self.plugins, self.expanded_plugin, &self.update),
            settings,
            x,
            y,
            self.scroll,
        )
    }

    /// 拖滑杆：某个物理横坐标在 `item` 这条滑杆上的取值。
    ///
    /// 找不到那一行就返回当前值，调用方据此判断「没变化」。
    pub(crate) fn slider_at(&self, item: PrefsItem, x_physical: f64) -> Option<u8> {
        let layout = prefs::layout_with_plugins(self.tab, &self.plugins, self.expanded_plugin);
        let row = layout.rows.iter().find(|row| row.item == item)?;
        let x = (x_physical / self.scale) as f32;
        Some(prefs::slider_at(item, row.control, x))
    }

    /// 画一帧并上屏。
    pub(crate) fn render(&mut self, settings: &Settings, theme: Theme) {
        let about = prefs::AboutInfo {
            version: env!("CARGO_PKG_VERSION").to_owned(),
            bundle_id: "app.fraqon.dev".to_owned(),
            feed: fraqon_config::DEFAULT_UPDATE_URL.to_owned(),
            plugins_total: self.plugins.len(),
            plugins_enabled: self.plugins.iter().filter(|plugin| plugin.enabled).count(),
        };
        let update = self.update.clone();
        let scene = PrefsScene {
            tab: self.tab,
            settings,
            hover: self.hover,
            capturing: self.capturing,
            open: self.open_select,
            pointer: Some(self.logical(self.cursor)),
            theme,
            scale: self.scale as f32,
            plugins: &self.plugins,
            remove_confirm: self.remove_confirm,
            expanded_plugin: self.expanded_plugin,
            about: Some(&about),
            update: &update,
            scroll: self.scroll,
            notice: self.notice.as_deref(),
        };
        prefs::render(
            self.presenter.buffer_mut(),
            self.size.width.max(1),
            self.size.height.max(1),
            &scene,
        );
        self.presenter.present();
    }

    /// 外部写入更新状态：存下来并立刻重画，不必等鼠标再动。
    pub(crate) fn set_update(&mut self, update: UpdateInfo) {
        self.update = update;
    }

    pub(crate) fn resize(&mut self, size: PhysicalSize<u32>, scale: f64) {
        self.size = size;
        self.scale = scale;
        self.presenter
            .resize(size.width.max(1), size.height.max(1), scale);
    }

    pub(crate) fn redraw(&self) {
        self.window.request_redraw();
    }
}

impl Drop for PrefsWindow {
    fn drop(&mut self) {
        set_activation_policy(false);
        // 图层是挂在窗口上的，窗口销毁时一起走；这里只保证内存不被 Skia 缓存挂住。
        self.window.set_visible(false);
        skia_safe::graphics::purge_all_caches();
    }
}

/// 让内容铺满整扇窗口，标题栏透明。
///
/// `fullSizeContentView` 之后 `contentView` 从窗口顶边开始，标题栏是叠在上面的
/// 独立视图（红绿灯可见、可点），所以我们要自己给顶部留出 56 pt。
/// 强制上屏：激活策略刚切换时 `makeKeyAndOrderFront` 可能被系统推迟，
/// 窗口会「建好了但看不见」，用 orderFrontRegardless 兜一层。
fn order_front(window: &Window) {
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
    // SAFETY: 主线程；ns_view 由 winit 持有且此刻存活。
    unsafe {
        let view = &*handle.ns_view.as_ptr().cast::<NSView>();
        if let Some(ns) = view.window() {
            ns.orderFrontRegardless();
            ns.makeKeyWindow();
        }
    }
}

fn use_full_size_content(window: &Window) {
    use objc2::MainThreadMarker;
    use objc2_app_kit::{NSView, NSWindowStyleMask, NSWindowTitleVisibility};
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
    // SAFETY: ns_view 由 winit 持有且在调用期间存活；都在主线程。
    unsafe {
        let view = &*handle.ns_view.as_ptr().cast::<NSView>();
        let Some(ns_window) = view.window() else {
            return;
        };
        let mask = ns_window.styleMask() | NSWindowStyleMask::FullSizeContentView;
        ns_window.setStyleMask(mask);
        ns_window.setTitlebarAppearsTransparent(true);
        ns_window.setTitleVisibility(NSWindowTitleVisibility::Hidden);
        // 窗口背景由 Skia 全量覆盖，别让系统再填一层浅色。
        ns_window.setOpaque(false);
        ns_window.setBackgroundColor(None);
        ns_window.setHasShadow(true);
    }
}

/// 打开窗口并把应用提到前台（用户刚点了菜单，本来就该激活）。
fn focus(window: &Window) {
    use objc2::MainThreadMarker;
    use objc2_app_kit::{NSApplication, NSView};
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
    // SAFETY: 主线程，窗口存活。
    unsafe {
        let view = &*handle.ns_view.as_ptr().cast::<NSView>();
        if let Some(ns_window) = view.window() {
            ns_window.makeKeyAndOrderFront(None);
        }
        NSApplication::sharedApplication(mtm).activate();
    }
}

/// 在 Regular / Accessory 之间切换激活策略。
pub(crate) fn set_activation_policy(regular: bool) {
    use objc2::MainThreadMarker;
    use objc2_app_kit::{NSApplication, NSApplicationActivationPolicy};

    let Some(mtm) = MainThreadMarker::new() else {
        return;
    };
    let app = NSApplication::sharedApplication(mtm);
    let policy = if regular {
        NSApplicationActivationPolicy::Regular
    } else {
        NSApplicationActivationPolicy::Accessory
    };
    app.setActivationPolicy(policy);
    if regular {
        app.activate();
    }
}

/// 让系统目录选择面板跑起来，返回用户选的目录。
pub(crate) fn choose_directory(start: Option<&std::path::Path>) -> Option<String> {
    use objc2::MainThreadMarker;
    use objc2_app_kit::{NSModalResponseOK, NSOpenPanel};
    use objc2_foundation::{NSString, NSURL};

    let mtm = MainThreadMarker::new()?;
    let panel = NSOpenPanel::openPanel(mtm);
    panel.setCanChooseDirectories(true);
    panel.setCanChooseFiles(false);
    panel.setAllowsMultipleSelection(false);
    panel.setMessage(Some(&NSString::from_str("选择截图的保存位置")));
    if let Some(dir) = start {
        let path = dir.to_string_lossy().to_string();
        panel.setDirectoryURL(Some(&NSURL::fileURLWithPath(&NSString::from_str(&path))));
    }
    if panel.runModal() != NSModalResponseOK {
        return None;
    }
    let urls = panel.URLs();
    urls.iter()
        .next()
        .and_then(|url| url.path())
        .map(|path| path.to_string())
}

/// 单行文本输入面板：用于自定义取色模板这类短字符串。
pub(crate) fn edit_text(title: &str, message: &str, initial: &str) -> Option<String> {
    use objc2::MainThreadMarker;
    use objc2_app_kit::{NSAlert, NSModalResponseOK, NSTextField};
    use objc2_foundation::{NSSize, NSString};

    let mtm = MainThreadMarker::new()?;
    let alert = NSAlert::new(mtm);
    alert.setMessageText(&NSString::from_str(title));
    alert.setInformativeText(&NSString::from_str(message));
    let field = NSTextField::textFieldWithString(&NSString::from_str(initial), mtm);
    field.setFrameSize(NSSize::new(460.0, 24.0));
    alert.setAccessoryView(Some(&field));
    alert.addButtonWithTitle(&NSString::from_str("保存"));
    alert.addButtonWithTitle(&NSString::from_str("取消"));
    if alert.runModal() != NSModalResponseOK {
        return None;
    }
    Some(field.stringValue().to_string())
}

/// 打开文件面板：返回用户选中的一个文件绝对路径。
pub(crate) fn choose_open_file(start: Option<&std::path::Path>, message: &str) -> Option<String> {
    use objc2::MainThreadMarker;
    use objc2_app_kit::{NSModalResponseOK, NSOpenPanel};
    use objc2_foundation::{NSString, NSURL};

    let mtm = MainThreadMarker::new()?;
    let panel = NSOpenPanel::openPanel(mtm);
    panel.setCanChooseDirectories(false);
    panel.setCanChooseFiles(true);
    panel.setAllowsMultipleSelection(false);
    panel.setMessage(Some(&NSString::from_str(message)));
    if let Some(dir) = start {
        let path = dir.to_string_lossy().to_string();
        panel.setDirectoryURL(Some(&NSURL::fileURLWithPath(&NSString::from_str(&path))));
    }
    if panel.runModal() != NSModalResponseOK {
        return None;
    }
    panel
        .URL()
        .and_then(|url| url.path())
        .map(|path| path.to_string())
}

/// 另存为面板：给定建议文件名和初始目录，返回用户选的完整路径。
pub(crate) fn choose_save_file(start_dir: Option<&std::path::Path>, name: &str) -> Option<String> {
    use objc2::MainThreadMarker;
    use objc2_app_kit::{NSModalResponseOK, NSSavePanel};
    use objc2_foundation::{NSString, NSURL};

    let mtm = MainThreadMarker::new()?;
    let panel = NSSavePanel::savePanel(mtm);
    panel.setCanCreateDirectories(true);
    panel.setNameFieldStringValue(&NSString::from_str(name));
    if let Some(dir) = start_dir {
        let path = dir.to_string_lossy().to_string();
        panel.setDirectoryURL(Some(&NSURL::fileURLWithPath(&NSString::from_str(&path))));
    }
    if panel.runModal() != NSModalResponseOK {
        return None;
    }
    panel
        .URL()
        .and_then(|url| url.path())
        .map(|p| p.to_string())
}

/// 写/删 LaunchAgent，实现「登录时自动启动」。
///
/// 选 LaunchAgent 而不是 `SMAppService`：不需要额外签名或权利，V1 是 ad-hoc
/// 签名、官网分发的形态，SMAppService 对未公证的包行为不稳。
pub(crate) fn set_launch_at_login(enabled: bool) -> Result<(), String> {
    let home = std::env::var("HOME").map_err(|_| "读不到 HOME")?;
    let dir = std::path::PathBuf::from(&home).join("Library/LaunchAgents");
    let plist = dir.join("com.fraqon.capture.plist");

    if !enabled {
        if plist.exists() {
            std::fs::remove_file(&plist).map_err(|e| format!("删除 LaunchAgent 失败：{e}"))?;
        }
        return Ok(());
    }

    let exe = std::env::current_exe().map_err(|e| format!("取不到可执行路径：{e}"))?;
    let exe = exe.display().to_string();
    let body = format!(
        r#"<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
    <key>Label</key>
    <string>com.fraqon.capture</string>
    <key>ProgramArguments</key>
    <array>
        <string>{exe}</string>
    </array>
    <key>RunAtLoad</key>
    <true/>
    <key>ProcessType</key>
    <string>Interactive</string>
</dict>
</plist>
"#
    );
    std::fs::create_dir_all(&dir).map_err(|e| format!("建 LaunchAgents 目录失败：{e}"))?;
    std::fs::write(&plist, body).map_err(|e| format!("写 LaunchAgent 失败：{e}"))
}
