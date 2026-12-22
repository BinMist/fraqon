//! 用户偏好的模型与持久化。
//!
//! 刻意独立成一个 crate：既不给 `fraqon-core` 引入 serde（它是「无第三方依赖、
//! 纯逻辑」的底线），也不让界面层去碰文件系统。这里只有两件事——**数据结构**
//! 和 **一份 JSON 的读写**。
//!
//! 配置文件：`~/Library/Application Support/Fraqon/settings.json`。写入走
//! 「临时文件 + rename」，中途崩溃也不会留下半截 JSON；读取对损坏内容宽容，
//! 坏文件直接回默认值而不是让应用启动不了。

use std::path::PathBuf;

use serde::{Deserialize, Serialize};

use fraqon_core::color::{ColorPreset, ColorSpace};

/// 界面明暗。默认跟随系统。
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ThemeMode {
    #[default]
    Auto,
    Light,
    Dark,
}

impl ThemeMode {
    pub const ALL: [ThemeMode; 3] = [ThemeMode::Auto, ThemeMode::Light, ThemeMode::Dark];

    pub const fn label(self) -> &'static str {
        match self {
            ThemeMode::Auto => "跟随系统",
            ThemeMode::Light => "浅色",
            ThemeMode::Dark => "深色",
        }
    }

    /// 结合系统当前明暗，算出真正要用的那一套。
    pub const fn resolve(self, system_dark: bool) -> bool {
        match self {
            ThemeMode::Auto => system_dark,
            ThemeMode::Light => false,
            ThemeMode::Dark => true,
        }
    }
}

/// 界面语言。默认简体中文；其余七种先覆盖菜单与面板文案。
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Lang {
    #[default]
    Zh,
    En,
    Ja,
    ZhHant,
    Ko,
    Fr,
    De,
    Es,
}

impl Lang {
    pub const ALL: [Lang; 8] = [
        Lang::Zh,
        Lang::En,
        Lang::Ja,
        Lang::ZhHant,
        Lang::Ko,
        Lang::Fr,
        Lang::De,
        Lang::Es,
    ];

    /// 分段控件里用的两三个字符的短标记：八种语言并排放不下全长名。
    pub const fn code(self) -> &'static str {
        match self {
            Lang::Zh => "简",
            Lang::En => "EN",
            Lang::Ja => "日",
            Lang::ZhHant => "繁",
            Lang::Ko => "한",
            Lang::Fr => "FR",
            Lang::De => "DE",
            Lang::Es => "ES",
        }
    }

    /// 语言自称，设置页直接显示。
    pub const fn label(self) -> &'static str {
        match self {
            Lang::Zh => "简体中文",
            Lang::En => "English",
            Lang::Ja => "日本語",
            Lang::ZhHant => "繁體中文",
            Lang::Ko => "한국어",
            Lang::Fr => "Français",
            Lang::De => "Deutsch",
            Lang::Es => "Español",
        }
    }
}

/// 图片格式。PNG 与 TIFF 无损，JPEG 按质量编码；WebP 走 VP8L 无损。
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SaveFormat {
    #[default]
    Png,
    Jpeg,
    Webp,
    /// 印刷与排版流程常用的无损位图；用 LZW 压缩，体积远小于未压缩 TIFF。
    Tiff,
}

/// 带壳截图的机型。`Auto` 按成品宽高比挑最接近的一台；具体外形参数在
/// `fraqon-overlay::shell` 里，配置层只存名字和屏幕比例。
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ShellModel {
    #[default]
    Auto,
    MacBookAir13,
    MacBookPro14,
    MacBookPro16,
    Imac24,
    StudioDisplay,
    IPhone15Pro,
    IPhone16ProMax,
    IPhone17ProMax,
    IPadPro11,
    IPadPro13,
}

impl ShellModel {
    pub const ALL: [ShellModel; 11] = [
        ShellModel::Auto,
        ShellModel::MacBookAir13,
        ShellModel::MacBookPro14,
        ShellModel::MacBookPro16,
        ShellModel::Imac24,
        ShellModel::StudioDisplay,
        ShellModel::IPhone15Pro,
        ShellModel::IPhone16ProMax,
        ShellModel::IPhone17ProMax,
        ShellModel::IPadPro11,
        ShellModel::IPadPro13,
    ];

    pub const fn label(self) -> &'static str {
        match self {
            ShellModel::Auto => "自动匹配",
            ShellModel::MacBookAir13 => "MacBook Air 13″",
            ShellModel::MacBookPro14 => "MacBook Pro 14″",
            ShellModel::MacBookPro16 => "MacBook Pro 16″",
            ShellModel::Imac24 => "iMac 24″",
            ShellModel::StudioDisplay => "Studio Display",
            ShellModel::IPhone15Pro => "iPhone 15 Pro",
            ShellModel::IPhone16ProMax => "iPhone 16 Pro Max",
            ShellModel::IPhone17ProMax => "iPhone 17 Pro Max",
            ShellModel::IPadPro11 => "iPad Pro 11″",
            ShellModel::IPadPro13 => "iPad Pro 13″",
        }
    }

    /// 屏幕宽 / 高。`Auto` 没有固定比例。
    pub const fn aspect(self) -> Option<f32> {
        match self {
            ShellModel::Auto => None,
            ShellModel::MacBookAir13 | ShellModel::MacBookPro14 | ShellModel::MacBookPro16 => {
                Some(1.6)
            }
            ShellModel::Imac24 | ShellModel::StudioDisplay => Some(16.0 / 9.0),
            ShellModel::IPhone15Pro => Some(393.0 / 852.0),
            ShellModel::IPhone16ProMax | ShellModel::IPhone17ProMax => Some(440.0 / 956.0),
            ShellModel::IPadPro11 => Some(1668.0 / 2388.0),
            ShellModel::IPadPro13 => Some(2064.0 / 2752.0),
        }
    }

    /// 把 `Auto` 落成具体机型：比较宽高比的对数距离，避免竖图被挑成宽屏。
    pub fn resolve(self, width: u32, height: u32) -> ShellModel {
        if self != ShellModel::Auto {
            return self;
        }
        let aspect = width.max(1) as f32 / height.max(1) as f32;
        ShellModel::ALL
            .iter()
            .copied()
            .filter_map(|model| model.aspect().map(|model_aspect| (model, model_aspect)))
            .min_by(|(_, a), (_, b)| {
                (aspect.ln() - a.ln())
                    .abs()
                    .total_cmp(&(aspect.ln() - b.ln()).abs())
            })
            .map(|(model, _)| model)
            .unwrap_or(ShellModel::MacBookPro14)
    }
}

/// 录屏落盘格式。动图三种（GIF / APNG / 动图 WebP）都是「先录 MP4 再抽帧转码」，
/// 没有音轨。
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum RecordFormat {
    #[default]
    Mp4,
    Mov,
    Gif,
    Apng,
    Webp,
}

impl RecordFormat {
    pub const ALL: [RecordFormat; 5] = [
        RecordFormat::Mp4,
        RecordFormat::Mov,
        RecordFormat::Gif,
        RecordFormat::Apng,
        RecordFormat::Webp,
    ];

    pub const fn label(self) -> &'static str {
        match self {
            RecordFormat::Mp4 => "MP4",
            RecordFormat::Mov => "MOV",
            RecordFormat::Gif => "GIF",
            RecordFormat::Apng => "APNG",
            RecordFormat::Webp => "WebP",
        }
    }

    pub const fn extension(self) -> &'static str {
        match self {
            RecordFormat::Mp4 => "mp4",
            RecordFormat::Mov => "mov",
            RecordFormat::Gif => "gif",
            RecordFormat::Apng => "apng",
            RecordFormat::Webp => "webp",
        }
    }

    /// 动图没有音轨：录之前就把系统声音 / 麦克风关掉，省得白开两路音频。
    pub const fn has_audio(self) -> bool {
        !self.is_animated()
    }

    /// 要不要走「录 MP4 → 抽帧转码」这条路径。
    pub const fn is_animated(self) -> bool {
        matches!(
            self,
            RecordFormat::Gif | RecordFormat::Apng | RecordFormat::Webp
        )
    }

    /// 帧率越高文件越大，动图还多一道抽帧；只有 MP4 / MOV 给 60。
    pub const fn max_fps(self) -> u8 {
        if self.is_animated() { 30 } else { 60 }
    }
}

/// 录屏帧率档位。60 只在 MP4 / MOV 下开放（GIF 转码固定 12 fps 抽帧，60 没意义）。
pub const RECORD_FPS: [u8; 3] = [15, 30, 60];
/// 录屏输出尺寸：相对选区物理像素的百分比。缩到一半，文件和时间都砍掉四分之三。
pub const RECORD_SCALES: [u8; 3] = [100, 75, 50];

impl SaveFormat {
    pub const ALL: [SaveFormat; 4] = [
        SaveFormat::Png,
        SaveFormat::Jpeg,
        SaveFormat::Webp,
        SaveFormat::Tiff,
    ];

    pub const fn label(self) -> &'static str {
        match self {
            SaveFormat::Png => "PNG",
            SaveFormat::Jpeg => "JPEG",
            SaveFormat::Webp => "WebP",
            SaveFormat::Tiff => "TIFF",
        }
    }

    pub const fn extension(self) -> &'static str {
        match self {
            SaveFormat::Png => "png",
            SaveFormat::Jpeg => "jpg",
            SaveFormat::Webp => "webp",
            SaveFormat::Tiff => "tif",
        }
    }

    /// 有损格式才有质量参数。PNG / TIFF / WebP 都无损（WebP 走 VP8L），置灰滑块。
    pub const fn is_lossy(self) -> bool {
        matches!(self, SaveFormat::Jpeg)
    }
}

/// 进标注态时默认选中的工具。
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DefaultTool {
    #[default]
    Rect,
    Arrow,
    Text,
}

impl DefaultTool {
    pub const ALL: [DefaultTool; 3] = [DefaultTool::Rect, DefaultTool::Arrow, DefaultTool::Text];

    pub const fn label(self) -> &'static str {
        match self {
            DefaultTool::Rect => "矩形",
            DefaultTool::Arrow => "箭头",
            DefaultTool::Text => "文字",
        }
    }
}

/// 一个快捷键组合，存成可读的字符串（`F1`、`Alt+S`、`Shift+Meta+Z`）。
///
/// 为什么不存结构体：这份字符串既是磁盘格式、也是界面上的释义来源，手改
/// `settings.json` 时一看就懂。规范化放在 [`KeyCombo::new`] 里，写进来的是
/// 什么写法都会被折成同一套（修饰键顺序 ⌃⌥⇧⌘，主键大写）。
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct KeyCombo(String);

impl KeyCombo {
    pub fn new(raw: &str) -> Self {
        Self(normalize_combo(raw))
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }

    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    /// 界面与菜单里显示的样子。用 `Opt`/`Cmd` 而不是 ⌥⌘：PingFang 缺这些
    /// 符号字形，画出来会掉字（真机上就是只剩一个 `S`）。
    pub fn label(&self) -> String {
        pretty_combo(&self.0)
    }

    /// 主键部分（去掉修饰键）。空组合时返回空串。
    pub fn key(&self) -> &str {
        self.0.rsplit('+').next().unwrap_or("")
    }

    /// 有没有修饰键。全局热键里字母键必须带修饰符，否则会把正常打字吃掉。
    pub fn has_modifier(&self) -> bool {
        self.0.contains('+')
    }
}

impl Serialize for KeyCombo {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_str(&self.0)
    }
}

impl<'de> Deserialize<'de> for KeyCombo {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let raw = String::deserialize(deserializer)?;
        Ok(Self::new(&raw))
    }
}

/// 把各种写法折成规范形式：修饰键按 ⌃⌥⇧⌘ 排、主键大写。
fn normalize_combo(raw: &str) -> String {
    let mut ctrl = false;
    let mut alt = false;
    let mut shift = false;
    let mut meta = false;
    let mut key = String::new();
    for token in raw.split(['+', ' ']).filter(|t| !t.is_empty()) {
        let lower = token.to_ascii_lowercase();
        match lower.as_str() {
            "ctrl" | "control" | "⌃" => ctrl = true,
            "alt" | "opt" | "option" | "⌥" => alt = true,
            "shift" | "⇧" => shift = true,
            "meta" | "cmd" | "command" | "super" | "⌘" => meta = true,
            "escape" | "esc" => key = "Esc".into(),
            "return" | "enter" => key = "Enter".into(),
            "space" | "spacebar" => key = "Space".into(),
            "tab" => key = "Tab".into(),
            "backspace" | "delete" => key = "Delete".into(),
            _ => key = token.to_ascii_uppercase(),
        }
    }
    let mut out = String::new();
    for (on, symbol) in [
        (ctrl, "Ctrl"),
        (alt, "Alt"),
        (shift, "Shift"),
        (meta, "Meta"),
    ] {
        if on {
            out.push_str(symbol);
            out.push('+');
        }
    }
    out.push_str(&key);
    out
}

/// 规范形式 → 显示形式。
fn pretty_combo(canonical: &str) -> String {
    let tokens: Vec<&str> = canonical.split('+').filter(|t| !t.is_empty()).collect();
    let mut out = String::new();
    for token in &tokens[..tokens.len().saturating_sub(1)] {
        out.push_str(match *token {
            "Ctrl" => "Ctrl+",
            "Alt" => "Opt+",
            "Shift" => "Shift+",
            "Meta" => "Cmd+",
            other => other,
        });
    }
    if let Some(key) = tokens.last() {
        out.push_str(key);
    }
    out
}

/// 可自定义的全局快捷键槽位。下标就是托盘/热点里的 dispatch id 顺序。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HotkeySlot {
    /// 自己框选区域。
    Area,
    /// 截取光标下的窗口。
    Window,
    /// 预设区域。
    Preset,
    /// 重复上次区域。
    Last,
    /// 滚动长截图。
    Long,
    /// 多窗口截图。
    Multi,
    /// 把剪贴板里的图钉到光标处。
    Pin,
    /// 隐藏 / 显示全部贴图。
    PinToggle,
    // 新增：延时全屏、带壳、OCR、翻译、录屏、录音、贴图库
    DelayFull,
    Frame,
    Ocr,
    Translate,
    Record,
    /// 框一块区域录屏。
    RecordArea,
    Audio,
    PinLib,
    /// 剪贴板历史。
    Clipboard,
    /// 晾衣绳：顶部滑下的最近截图条。
    Shelf,
    /// 手写便签：⌥N 直接开一张空便签写。
    NewNote,
    /// 全局搜索：OCR 索引里找字。
    Search,
    /// 命令面板：内置命令 + 插件命令。
    Palette,
    /// 录屏时暂停 / 继续。只在录制中有意义。
    RecordPause,
}

impl HotkeySlot {
    pub const ALL: [HotkeySlot; 22] = [
        HotkeySlot::Area,
        HotkeySlot::Window,
        HotkeySlot::Preset,
        HotkeySlot::Last,
        HotkeySlot::Long,
        HotkeySlot::Multi,
        HotkeySlot::Pin,
        HotkeySlot::PinToggle,
        HotkeySlot::DelayFull,
        HotkeySlot::Frame,
        HotkeySlot::Ocr,
        HotkeySlot::Translate,
        HotkeySlot::Record,
        HotkeySlot::RecordArea,
        HotkeySlot::Audio,
        HotkeySlot::PinLib,
        HotkeySlot::Clipboard,
        HotkeySlot::Shelf,
        HotkeySlot::NewNote,
        HotkeySlot::Search,
        HotkeySlot::Palette,
        HotkeySlot::RecordPause,
    ];

    pub const fn label(self) -> &'static str {
        match self {
            HotkeySlot::Area => "截图",
            HotkeySlot::Window => "截取光标下的窗口",
            HotkeySlot::Preset => "预设区域",
            HotkeySlot::Last => "重复上次区域",
            HotkeySlot::Long => "滚动长截图",
            HotkeySlot::Multi => "多窗口截图",
            HotkeySlot::Pin => "贴图剪贴板内容",
            HotkeySlot::PinToggle => "隐藏 / 显示全部贴图",
            HotkeySlot::DelayFull => "延时全屏截图",
            HotkeySlot::Frame => "带壳截图",
            HotkeySlot::Ocr => "截图 OCR",
            HotkeySlot::Translate => "截图翻译",
            HotkeySlot::Record => "开始 / 停止录屏",
            HotkeySlot::RecordArea => "框选区域录屏",
            HotkeySlot::Audio => "开始 / 停止录音",
            HotkeySlot::PinLib => "打开贴图库",
            HotkeySlot::Clipboard => "剪贴板历史",
            HotkeySlot::Shelf => "晾衣绳（最近截图）",
            HotkeySlot::NewNote => "新建便签",
            HotkeySlot::Search => "全局搜索",
            HotkeySlot::Palette => "命令面板",
            HotkeySlot::RecordPause => "暂停 / 继续录屏",
        }
    }

    pub const fn hint(self) -> Option<&'static str> {
        match self {
            HotkeySlot::Area => Some("全局生效，任何应用前台时都能按"),
            HotkeySlot::Pin => Some("字母键要搭配 Opt / Ctrl / Cmd 这类修饰键"),
            _ => None,
        }
    }

    /// 托盘分发用的 id：1..=8，和 `register_hotkey` 一一对应。
    pub const fn index(self) -> usize {
        match self {
            HotkeySlot::Area => 1,
            HotkeySlot::Window => 2,
            HotkeySlot::Preset => 3,
            HotkeySlot::Last => 4,
            HotkeySlot::Long => 5,
            HotkeySlot::Multi => 6,
            HotkeySlot::Pin => 7,
            HotkeySlot::PinToggle => 8,
            HotkeySlot::DelayFull => 9,
            HotkeySlot::Frame => 10,
            HotkeySlot::Ocr => 11,
            HotkeySlot::Translate => 12,
            HotkeySlot::Record => 13,
            HotkeySlot::RecordArea => 14,
            HotkeySlot::Audio => 15,
            HotkeySlot::PinLib => 16,
            HotkeySlot::Clipboard => 17,
            HotkeySlot::Shelf => 18,
            HotkeySlot::NewNote => 19,
            HotkeySlot::Search => 20,
            HotkeySlot::Palette => 21,
            HotkeySlot::RecordPause => 22,
        }
    }

    pub const fn get(self, keys: &Hotkeys) -> &KeyCombo {
        match self {
            HotkeySlot::Area => &keys.area,
            HotkeySlot::Window => &keys.window,
            HotkeySlot::Preset => &keys.preset,
            HotkeySlot::Last => &keys.last,
            HotkeySlot::Long => &keys.long,
            HotkeySlot::Multi => &keys.multi,
            HotkeySlot::Pin => &keys.pin,
            HotkeySlot::PinToggle => &keys.pin_toggle,
            HotkeySlot::DelayFull => &keys.delay_full,
            HotkeySlot::Frame => &keys.frame,
            HotkeySlot::Ocr => &keys.ocr,
            HotkeySlot::Translate => &keys.translate,
            HotkeySlot::Record => &keys.record,
            HotkeySlot::RecordArea => &keys.record_area,
            HotkeySlot::Audio => &keys.audio,
            HotkeySlot::PinLib => &keys.pin_lib,
            HotkeySlot::Clipboard => &keys.clipboard,
            HotkeySlot::Shelf => &keys.shelf,
            HotkeySlot::NewNote => &keys.new_note,
            HotkeySlot::Search => &keys.search,
            HotkeySlot::Palette => &keys.palette,
            HotkeySlot::RecordPause => &keys.record_pause,
        }
    }

    pub fn set(self, keys: &mut Hotkeys, combo: KeyCombo) {
        match self {
            HotkeySlot::Area => keys.area = combo,
            HotkeySlot::Window => keys.window = combo,
            HotkeySlot::Preset => keys.preset = combo,
            HotkeySlot::Last => keys.last = combo,
            HotkeySlot::Long => keys.long = combo,
            HotkeySlot::Multi => keys.multi = combo,
            HotkeySlot::Pin => keys.pin = combo,
            HotkeySlot::PinToggle => keys.pin_toggle = combo,
            HotkeySlot::DelayFull => keys.delay_full = combo,
            HotkeySlot::Frame => keys.frame = combo,
            HotkeySlot::Ocr => keys.ocr = combo,
            HotkeySlot::Translate => keys.translate = combo,
            HotkeySlot::Record => keys.record = combo,
            HotkeySlot::RecordArea => keys.record_area = combo,
            HotkeySlot::Audio => keys.audio = combo,
            HotkeySlot::PinLib => keys.pin_lib = combo,
            HotkeySlot::Clipboard => keys.clipboard = combo,
            HotkeySlot::Shelf => keys.shelf = combo,
            HotkeySlot::NewNote => keys.new_note = combo,
            HotkeySlot::Search => keys.search = combo,
            HotkeySlot::Palette => keys.palette = combo,
            HotkeySlot::RecordPause => keys.record_pause = combo,
        }
    }
}

/// 全部全局快捷键。默认沿用参考产品的习惯：F 键给截图系列，⌥S/⌥H 给贴图。
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Hotkeys {
    pub area: KeyCombo,
    pub window: KeyCombo,
    pub preset: KeyCombo,
    pub last: KeyCombo,
    pub long: KeyCombo,
    pub multi: KeyCombo,
    pub pin: KeyCombo,
    pub pin_toggle: KeyCombo,
    pub delay_full: KeyCombo,
    pub frame: KeyCombo,
    pub ocr: KeyCombo,
    pub translate: KeyCombo,
    pub record: KeyCombo,
    pub record_area: KeyCombo,
    pub audio: KeyCombo,
    pub pin_lib: KeyCombo,
    pub clipboard: KeyCombo,
    pub shelf: KeyCombo,
    pub new_note: KeyCombo,
    pub search: KeyCombo,
    pub palette: KeyCombo,
    pub record_pause: KeyCombo,
}

impl Hotkeys {
    /// 空组合回落到默认；字母键必须带修饰键；两个动作落到同一个组合时，
    /// 后来的那个退回默认值——宁可让用户重设一次，也不让一个键触发两个动作。
    pub fn sanitized(mut self) -> Self {
        let defaults = Self::default();
        let mut used: Vec<KeyCombo> = Vec::with_capacity(HotkeySlot::ALL.len());
        for slot in HotkeySlot::ALL {
            let combo = slot.get(&self).clone();
            let valid = !combo.is_empty()
                && (!combo.key().chars().all(|c| c.is_ascii_alphabetic()) || combo.has_modifier());
            if !valid {
                slot.set(&mut self, slot.get(&defaults).clone());
            }
            // 重复组合不能「退回自己的默认」了事——默认值可能正被前一个槽位占着，
            // 结果还是重复，Carbon 注册时必然失败。这里改找第一个没被占用的默认值。
            let mut final_combo = slot.get(&self).clone();
            if used.contains(&final_combo) {
                if let Some(free) = HotkeySlot::ALL
                    .iter()
                    .map(|candidate| candidate.get(&defaults))
                    .find(|candidate| !candidate.is_empty() && !used.contains(candidate))
                {
                    final_combo = free.clone();
                    slot.set(&mut self, final_combo.clone());
                }
            }
            used.push(final_combo);
        }
        self
    }
}

impl Default for Hotkeys {
    fn default() -> Self {
        Self {
            area: KeyCombo::new("Alt+A"),
            window: KeyCombo::new("Alt+Q"),
            preset: KeyCombo::new("Alt+1"),
            last: KeyCombo::new("Alt+2"),
            long: KeyCombo::new("Alt+3"),
            multi: KeyCombo::new("Alt+4"),
            pin: KeyCombo::new("Alt+S"),
            pin_toggle: KeyCombo::new("Alt+H"),
            delay_full: KeyCombo::new("Alt+D"),
            frame: KeyCombo::new("Alt+R"),
            ocr: KeyCombo::new("Alt+O"),
            translate: KeyCombo::new("Alt+T"),
            record: KeyCombo::new("Alt+W"),
            record_area: KeyCombo::new("Alt+Shift+W"),
            audio: KeyCombo::new("Alt+E"),
            pin_lib: KeyCombo::new("Alt+F"),
            clipboard: KeyCombo::new("Alt+Shift+V"),
            shelf: KeyCombo::new("Alt+Shift+T"),
            new_note: KeyCombo::new("Alt+N"),
            search: KeyCombo::new("Alt+K"),
            palette: KeyCombo::new("Alt+P"),
            record_pause: KeyCombo::new("Alt+Shift+P"),
        }
    }
}

/// 阴影颜色。只给三档而不是调色盘：阴影是背景装饰，几乎没人真的需要一个
/// 自定义色；给出三档既省掉一个取色面板，也不会有人调出「荧光绿阴影」。
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ShadowColor {
    #[default]
    Black,
    Gray,
    Blue,
}

impl ShadowColor {
    pub const ALL: [ShadowColor; 3] = [ShadowColor::Black, ShadowColor::Gray, ShadowColor::Blue];

    pub const fn label(self) -> &'static str {
        match self {
            ShadowColor::Black => "黑",
            ShadowColor::Gray => "灰",
            ShadowColor::Blue => "蓝",
        }
    }

    /// 阴影的 RGB。透明度由渲染层按距离衰减，不在这里定。
    pub const fn rgb(self) -> (u8, u8, u8) {
        match self {
            ShadowColor::Black => (0, 0, 0),
            ShadowColor::Gray => (90, 90, 96),
            ShadowColor::Blue => (46, 96, 200),
        }
    }
}

/// 剪贴板隐私排除项。
#[derive(Clone, Debug, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct ExcludedApp {
    pub bundle: String,
    pub name: String,
}

impl ExcludedApp {
    pub fn new(bundle: impl Into<String>, name: impl Into<String>) -> Self {
        Self {
            bundle: bundle.into(),
            name: name.into(),
        }
    }
}

/// 全部偏好。字段都带 `#[serde(default)]`，所以旧版本配置里缺的键会取默认值，
/// 不会因为「多了一个字段」就整份读不出来。
/// 晾衣绳上的卡片大小。参考 Tendedero 的「小 / 中 / 大」三档。
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum ShelfSize {
    Small,
    #[default]
    Medium,
    Large,
}

impl ShelfSize {
    pub const ALL: [ShelfSize; 3] = [ShelfSize::Small, ShelfSize::Medium, ShelfSize::Large];

    /// 卡片宽度（逻辑点）。
    pub fn card_width(self) -> f32 {
        match self {
            ShelfSize::Small => 148.0,
            ShelfSize::Medium => 196.0,
            ShelfSize::Large => 240.0,
        }
    }

    /// 整个晾衣绳窗口的高度：卡片越高，绳下面的余地要跟着长。
    pub fn height(self) -> f64 {
        match self {
            ShelfSize::Small => 262.0,
            ShelfSize::Medium => 318.0,
            ShelfSize::Large => 364.0,
        }
    }
}

/// 剪贴板保留时长可选档位（小时）。
pub const CLIP_KEEP_OPTIONS: [u32; 5] = [1, 8, 24, 72, 168];

/// 截图翻译的目标语言。用 BCP-47 标识交给系统 Translation，界面上只显示常用名。
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TranslateLang {
    #[default]
    ZhHans,
    ZhHant,
    En,
    Ja,
    Ko,
    Fr,
    De,
    Es,
    Ru,
    Pt,
    It,
}

impl TranslateLang {
    pub const ALL: [TranslateLang; 11] = [
        TranslateLang::ZhHans,
        TranslateLang::ZhHant,
        TranslateLang::En,
        TranslateLang::Ja,
        TranslateLang::Ko,
        TranslateLang::Fr,
        TranslateLang::De,
        TranslateLang::Es,
        TranslateLang::Ru,
        TranslateLang::Pt,
        TranslateLang::It,
    ];

    pub const fn identifier(self) -> &'static str {
        match self {
            TranslateLang::ZhHans => "zh-Hans",
            TranslateLang::ZhHant => "zh-Hant",
            TranslateLang::En => "en",
            TranslateLang::Ja => "ja",
            TranslateLang::Ko => "ko",
            TranslateLang::Fr => "fr",
            TranslateLang::De => "de",
            TranslateLang::Es => "es",
            TranslateLang::Ru => "ru",
            TranslateLang::Pt => "pt",
            TranslateLang::It => "it",
        }
    }

    pub const fn label(self) -> &'static str {
        match self {
            TranslateLang::ZhHans => "简体中文",
            TranslateLang::ZhHant => "繁体中文",
            TranslateLang::En => "英语",
            TranslateLang::Ja => "日语",
            TranslateLang::Ko => "韩语",
            TranslateLang::Fr => "法语",
            TranslateLang::De => "德语",
            TranslateLang::Es => "西班牙语",
            TranslateLang::Ru => "俄语",
            TranslateLang::Pt => "葡萄牙语",
            TranslateLang::It => "意大利语",
        }
    }
}

/// 全部偏好。字段都带 `#[serde(default)]`，所以旧版本配置里缺的键会取默认值，
/// 不会因为「多了一个字段」就整份读不出来。
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    pub theme: ThemeMode,
    /// 界面语言。
    pub lang: Lang,
    /// 面板是否用系统毛玻璃材质（关掉是纯色卡片）。
    pub material: bool,
    /// 自动把系统截图目录里新出现的图片收进剪贴板历史。
    pub auto_collect: bool,
    /// 是否同时监听 `~/Desktop`。桌面属于 macOS 的受保护目录，读取会触发
    /// 「想访问桌面文件夹」授权；默认关闭，只有用户主动打开才去碰它。
    pub collect_desktop: bool,
    /// 记文字与链接。
    pub clip_text: bool,
    /// 记图片。
    pub clip_image: bool,
    /// 不记录这些应用复制出去的内容（隐私排除，存 bundle id）。
    pub clip_exclude: Vec<ExcludedApp>,
    /// 剪贴板历史保留多少小时，超时的记录自动清理。默认 8 小时。
    pub clip_keep_hours: u32,
    /// 全局快捷键（截图系列 + 贴图两条）。
    pub hotkeys: Hotkeys,
    /// 登录时自动启动：写一份 LaunchAgent，而不是调已弃用的 `LSSharedFileList`。
    pub launch_at_login: bool,
    /// 截图后立刻把成品放进剪贴板。
    pub copy_after_capture: bool,
    /// 光标下的窗口自动吸附成整块选区。
    pub snap_windows: bool,
    /// 10× 像素放大镜与色值显示。
    pub magnifier: bool,
    /// 框选时从光标拉出贯穿全屏的十字辅助线。
    pub crosshair: bool,
    /// 抓帧时把鼠标指针一起截进画面（SCK 的 `showsCursor`）。
    pub capture_cursor: bool,
    /// 录屏时用系统默认输入设备收录麦克风。
    pub record_mic: bool,
    /// 录屏时把系统正在放的声音也录进去（ScreenCaptureKit 内录）。
    pub record_system_audio: bool,
    /// 录屏落盘格式：MP4 / MOV / GIF。
    pub record_format: RecordFormat,
    /// 录屏帧率，取值来自 [`RECORD_FPS`]。
    pub record_fps: u8,
    /// 录屏输出尺寸百分比，取值来自 [`RECORD_SCALES`]。
    pub record_scale: u8,
    /// 录屏时在画面右下角叠一个摄像头浮窗。
    pub record_camera: bool,
    /// 录屏时在鼠标点击处画一圈涟漪。
    pub record_clicks: bool,
    /// 带壳截图的机型；`Auto` 按成品比例自动挑。
    pub shell_model: ShellModel,
    /// OCR 结果是否把每行拼成一段（中文直接相连，英文补空格）。
    pub ocr_join_lines: bool,
    /// OCR 结果是否整理中英文标点与多余空格。
    pub ocr_tidy_punct: bool,
    /// OCR 时同时识别二维码 / 条形码内容。
    pub ocr_qr: bool,
    /// 截图翻译的目标语言。
    pub translate_target: TranslateLang,
    /// 取色输出按哪个色彩空间换算。
    pub color_space: ColorSpace,
    /// 取色快捷输出使用的预设格式（T 键）。
    pub color_preset: ColorPreset,
    /// 数值格式后面是否追加色名。
    pub color_include_name: bool,
    /// 自定义格式模板，占位符见 `fraqon_core::color::expand`。
    pub color_template: String,
    /// 按下截图键后等几秒再抓帧，给用户时间摆出要截的画面。0 = 立即。
    /// 取值只认 `CAPTURE_DELAYS` 里的档位。
    pub capture_delay: u8,
    /// 选区确认后等多久再弹出工具条。0 = 立即。
    /// 取值只认 `TOOLBAR_DELAYS` 里的档位。
    pub toolbar_delay_ms: u16,
    /// 工具条相对默认位置的偏移（逻辑点）。用户拖过工具条后记住。
    pub toolbar_offset: [i16; 2],
    /// 预设区域用第几档尺寸，`PRESET_SIZES` 的下标。
    pub preset_size: u8,
    /// 抓帧完成时播一声系统音效。
    pub sound: bool,
    /// 截图自动落盘。
    pub auto_save: bool,
    /// 保存目录。`None` 表示用默认目录 `~/Pictures/Fraqon`。
    pub save_dir: Option<String>,
    pub format: SaveFormat,
    /// 有损格式的质量，30–100。
    pub quality: u8,
    pub default_tool: DefaultTool,
    /// 标注文字默认字体；每条新文字落笔时沿用，已在图上的文字保留自己的字体。
    pub text_font: fraqon_core::annotate::TextFont,
    /// 成品四周加圆角（0 表示不加）。
    pub corner_radius: u8,
    /// 成品四周加投影。
    pub shadow: bool,
    /// 阴影大小（模糊半径），0–40 pt。
    pub shadow_size: u8,
    pub shadow_color: ShadowColor,
    /// 贴图窗是否显示关闭/透明度按钮。
    pub pin_buttons: bool,
    /// 双击贴图是否直接关掉。
    pub pin_double_click: bool,
    /// 贴图只留在创建时那个桌面（关掉则跟随切桌面）。
    pub pin_single_space: bool,
    /// 新贴图的默认圆角，0–24 pt。
    pub pin_corner: u8,
    /// 新贴图的默认不透明度，20–100（100 = 不透明）。
    pub pin_alpha: u8,
    /// 上一次确认的选区（全局逻辑点 `[x, y, w, h]`），给「重复上次区域」用。
    /// 整数点是为了让 `Settings` 继续能 `Eq`（`f64` 不满足）。
    pub last_region: Option<[u32; 4]>,
    /// 七个绘图工具的键位，按工具栏顺序（矩形/箭头/文字/椭圆/画笔/荧光笔/马赛克），
    /// 每个字符是一个数字键。用字符串而不是定长数组：JSON 里好读、也好手改。
    pub tool_keys: String,
    /// 光标停在菜单栏下沿时自动放下晾衣绳。
    pub shelf_edge: bool,
    /// 有新截图 / 新复制图片时自动把绳放下来。
    pub shelf_on_new: bool,
    /// 绳上最多挂几张（8 / 12 / 16）。
    pub shelf_keep: u8,
    /// 卡片大小。
    pub shelf_size: ShelfSize,
    /// 插件市场索引地址（HTTPS 或本地路径，联调可用 `FRAQON_MARKET` 覆盖）。
    pub market_url: String,
    /// 更新检查地址（返回 `{version, url, notes}`，联调可用 `FRAQON_UPDATE` 覆盖）。
    pub update_url: String,
    /// 用户点过「跳过」的版本号。自动/手动检查再看到这一版就不再提示；
    /// 更新清单出现更高的版本时照常提示。
    pub update_skipped_version: String,
    /// 首启权限引导已经展示过，别每次启动都弹。
    pub perm_hint_shown: bool,
    /// 被停用的插件 id：还在磁盘上，但扫描时跳过、命令面板不列。
    pub disabled_plugins: Vec<String>,
    /// 上次已提示过的插件更新签名（名称+新版本），避免每次启动重复弹通知。
    pub plugin_update_seen: String,
    /// 插件命令的全局热键：键是「插件 id::命令 id」，值是组合键字符串。
    /// 插件可能被卸载，配置里的孤儿项在注册时自然跳过。
    pub plugin_hotkeys: std::collections::BTreeMap<String, String>,
}

/// 更新清单的默认地址。Gitee 仓库的 `updates.json` 是唯一发布真源。
pub const DEFAULT_UPDATE_URL: &str = "https://gitee.com/binsail/fraqon/raw/main/updates.json";
/// 插件市场索引的默认地址，和更新清单放在同一个仓库里。
pub const DEFAULT_MARKET_URL: &str = "https://gitee.com/binsail/fraqon/raw/main/plugins/index.json";
/// 旧版默认地址。用户配置里存过这一份，加载时迁到 Gitee。
const LEGACY_UPDATE_URL: &str = "https://fraqon.app/updates.json";
const LEGACY_MARKET_URL: &str = "https://fraqon.app/plugins/index.json";

impl Default for Settings {
    fn default() -> Self {
        Self {
            theme: ThemeMode::Auto,
            lang: Lang::Zh,
            material: false,
            auto_collect: true,
            collect_desktop: false,
            clip_text: true,
            clip_image: true,
            clip_exclude: Vec::new(),
            clip_keep_hours: 8,
            hotkeys: Hotkeys::default(),
            launch_at_login: false,
            copy_after_capture: true,
            snap_windows: true,
            magnifier: true,
            crosshair: true,
            capture_cursor: false,
            record_mic: false,
            record_system_audio: false,
            record_format: RecordFormat::Mp4,
            record_fps: 30,
            record_scale: 100,
            record_camera: false,
            record_clicks: false,
            shell_model: ShellModel::Auto,
            ocr_join_lines: true,
            ocr_tidy_punct: true,
            ocr_qr: true,
            translate_target: TranslateLang::ZhHans,
            color_space: ColorSpace::Native,
            color_preset: ColorPreset::Hex,
            color_include_name: false,
            color_template: fraqon_core::color::DEFAULT_TEMPLATE.to_owned(),
            capture_delay: 0,
            toolbar_delay_ms: 200,
            toolbar_offset: [0, 0],
            preset_size: 0,
            sound: true,
            auto_save: true,
            save_dir: None,
            format: SaveFormat::Png,
            quality: 92,
            default_tool: DefaultTool::Rect,
            text_font: fraqon_core::annotate::TextFont::Sans,
            corner_radius: 0,
            shadow: false,
            shadow_size: 24,
            shadow_color: ShadowColor::Black,
            pin_buttons: true,
            pin_double_click: true,
            pin_single_space: false,
            pin_corner: 8,
            pin_alpha: 100,
            last_region: None,
            tool_keys: DEFAULT_TOOL_KEYS.to_owned(),
            shelf_edge: true,
            shelf_on_new: false,
            shelf_keep: 8,
            shelf_size: ShelfSize::Medium,
            market_url: DEFAULT_MARKET_URL.to_owned(),
            update_url: DEFAULT_UPDATE_URL.to_owned(),
            update_skipped_version: String::new(),
            perm_hint_shown: false,
            disabled_plugins: Vec::new(),
            plugin_hotkeys: std::collections::BTreeMap::new(),
            plugin_update_seen: String::new(),
        }
    }
}

/// 质量滑块的最低值：再低就糊成缩略图，不如不给。
pub const MIN_QUALITY: u8 = 30;
pub const MAX_QUALITY: u8 = 100;
/// 阴影大小上限：再大就成了一张糊掉的描边，主体反而变小。
pub const MAX_SHADOW: u8 = 40;
/// 贴图圆角上限。再大就把一张小图磨成椭圆了。
pub const MAX_PIN_CORNER: u8 = 24;
/// 贴图不透明度下限：和贴图窗里的 [`fraqon_pin::MIN_OPACITY`] 对齐。
pub const MIN_PIN_ALPHA: u8 = 20;
/// 圆角上限。40 pt 已经把 13 英寸屏上的一张全屏截图磨成胶囊了。
pub const MAX_CORNER: u8 = 40;
/// 默认键位：1 矩形、2 椭圆、3 文字、4 箭头、5 画笔、6 荧光笔、7 马赛克、8 局部放大。
/// 和 M3 以来一直用的手感一致，改键只影响之后的行为。
pub const DEFAULT_TOOL_KEYS: &str = "12345678";
/// 能用的键位字符：只给数字。字母会和「输入文字」抢，功能键又不够直观。
pub const TOOL_KEY_CHARS: [char; 9] = ['1', '2', '3', '4', '5', '6', '7', '8', '9'];

/// 工具键位长度。新增局部放大后从 7 涨到 8。
pub const TOOL_KEY_COUNT: usize = 8;

/// 工具键位。长度固定 8，每个字符互不相同且都在 [`TOOL_KEY_CHARS`] 里，
/// 否则一律回默认——手改 JSON 写错时宁可回到能用的状态，也不要一个按不出来的键。
///
/// 旧配置只有 7 个键：保留用户原来的顺序，自动补上第一个空闲数字，
/// 这样新增工具不会把整套自定义键位重置回默认。
pub fn sanitize_tool_keys(keys: &str) -> String {
    let mut chars: Vec<char> = keys.chars().collect();
    let mut seen = std::collections::HashSet::new();
    let unique = chars
        .iter()
        .all(|c| TOOL_KEY_CHARS.contains(c) && seen.insert(*c));
    if unique && chars.len() == TOOL_KEY_COUNT - 1 {
        if let Some(free) = TOOL_KEY_CHARS.iter().find(|c| !seen.contains(c)) {
            chars.push(*free);
        }
    }
    if chars.len() == TOOL_KEY_COUNT && unique {
        chars.into_iter().collect()
    } else {
        DEFAULT_TOOL_KEYS.to_owned()
    }
}

/// 把第 `index` 个工具的键改成 `key`。别人占着这个键就跟它换位，
/// 保证七条键位永远互不冲突（否则两个键按出来一个工具，用户会以为坏了）。
pub fn assign_tool_key(keys: &str, index: usize, key: char) -> String {
    if index >= TOOL_KEY_COUNT || !TOOL_KEY_CHARS.contains(&key) {
        return sanitize_tool_keys(keys);
    }
    let mut chars: Vec<char> = sanitize_tool_keys(keys).chars().collect();
    if let Some(other) = chars.iter().position(|c| *c == key)
        && other != index
    {
        chars.swap(index, other);
    }
    chars[index] = key;
    chars.into_iter().collect()
}

impl Settings {
    /// 收敛到合法范围。读盘与写盘前各调一次，避免手改 JSON 写出越界值。
    pub fn sanitized(mut self) -> Self {
        self.hotkeys = self.hotkeys.sanitized();
        self.quality = self.quality.clamp(MIN_QUALITY, MAX_QUALITY);
        self.shadow_size = self.shadow_size.min(MAX_SHADOW);
        self.corner_radius = self.corner_radius.min(MAX_CORNER);
        self.pin_corner = self.pin_corner.min(MAX_PIN_CORNER);
        self.pin_alpha = self.pin_alpha.clamp(MIN_PIN_ALPHA, 100);
        self.clip_keep_hours = self.clip_keep_hours.clamp(1, 24 * 30);
        if usize::from(self.preset_size) >= PRESET_SIZES.len() {
            self.preset_size = 0;
        }
        if !CAPTURE_DELAYS.contains(&self.capture_delay) {
            self.capture_delay = 0;
        }
        if !TOOLBAR_DELAYS.contains(&self.toolbar_delay_ms) {
            self.toolbar_delay_ms = 200;
        }
        self.toolbar_offset = [
            self.toolbar_offset[0].clamp(-2000, 2000),
            self.toolbar_offset[1].clamp(-2000, 2000),
        ];
        if let Some([_, _, w, h]) = self.last_region
            && (w <= 1 || h <= 1)
        {
            self.last_region = None;
        }
        self.tool_keys = sanitize_tool_keys(&self.tool_keys);
        if self.update_url.trim().is_empty() || self.update_url == LEGACY_UPDATE_URL {
            self.update_url = DEFAULT_UPDATE_URL.to_owned();
        }
        if self.market_url.trim().is_empty() || self.market_url == LEGACY_MARKET_URL {
            self.market_url = DEFAULT_MARKET_URL.to_owned();
        }
        if let Some(dir) = self.save_dir.as_ref()
            && dir.trim().is_empty()
        {
            self.save_dir = None;
        }
        self
    }

    /// 真正要写入的目录（默认目录也算出来）。
    pub fn target_dir(&self) -> PathBuf {
        match self.save_dir.as_deref() {
            Some(dir) if !dir.trim().is_empty() => expand_home(dir),
            _ => default_dir(),
        }
    }

    /// 自动收录实际要读的目录。
    ///
    /// `~/Desktop` 是 macOS 的受保护目录：只要 `read_dir` 一次，系统就会弹
    /// 「想访问桌面文件夹中的文件」。所以桌面必须由用户单独打开
    /// `collect_desktop` 才进列表；保存目录如果自己就在桌面下面，也同理。
    pub fn collector_dirs(&self) -> Vec<PathBuf> {
        if !self.auto_collect {
            return Vec::new();
        }
        let home = std::env::var("HOME").unwrap_or_default();
        let desktop = PathBuf::from(home).join("Desktop");
        let target = self.target_dir();
        let mut dirs = Vec::new();
        if self.collect_desktop {
            dirs.push(desktop.clone());
        }
        // 保存目录在桌面下时，同样要等 collect_desktop 打开才碰。
        if self.collect_desktop || !target.starts_with(&desktop) {
            if target != desktop {
                dirs.push(target);
            }
        }
        dirs
    }
}

/// 延时装截的可选档位（秒）。0 = 不延时。
pub const CAPTURE_DELAYS: [u8; 4] = [0, 3, 5, 10];
/// 工具条延迟弹出的档位（毫秒）。默认 200 ms，够看清选区又不拖沓。
pub const TOOLBAR_DELAYS: [u16; 4] = [0, 200, 500, 1000];

/// 「预设区域」的四档尺寸，统一 4:3，一眼能估出能装下什么内容。
pub const PRESET_SIZES: [(u16, u16); 4] = [(400, 300), (480, 360), (600, 450), (800, 600)];

/// 档位 → 界面文案。
pub fn preset_dims(size: u8) -> (f64, f64) {
    let (w, h) = PRESET_SIZES[usize::from(size).min(PRESET_SIZES.len() - 1)];
    (f64::from(w), f64::from(h))
}

pub fn capture_delay_label(seconds: u8) -> String {
    if seconds == 0 {
        "关闭".to_owned()
    } else {
        format!("{seconds} 秒")
    }
}

/// 默认保存目录：`~/Pictures/Fraqon`。
pub fn default_dir() -> PathBuf {
    let home = std::env::var("HOME").unwrap_or_else(|_| ".".into());
    PathBuf::from(home).join("Pictures").join("Fraqon")
}

/// 配置文件路径：`~/Library/Application Support/Fraqon/settings.json`。
pub fn config_path() -> PathBuf {
    let home = std::env::var("HOME").unwrap_or_else(|_| ".".into());
    PathBuf::from(home)
        .join("Library")
        .join("Application Support")
        .join("Fraqon")
        .join("settings.json")
}

/// 把 `~/xxx` 展开成真实路径；其它形式原样返回。
pub fn expand_home(path: &str) -> PathBuf {
    if let Some(rest) = path.strip_prefix("~/") {
        let home = std::env::var("HOME").unwrap_or_else(|_| ".".into());
        return PathBuf::from(home).join(rest);
    }
    PathBuf::from(path)
}

/// 读配置。文件不存在或内容是坏的，都回到默认值——截图工具不该因为设置文件
/// 坏了就起不来。
pub fn load() -> Settings {
    load_from(&config_path())
}

/// `load` 的可测版本。
pub fn load_from(path: &std::path::Path) -> Settings {
    let Ok(text) = std::fs::read_to_string(path) else {
        return Settings::default();
    };
    match serde_json::from_str::<Settings>(&text) {
        Ok(settings) => settings.sanitized(),
        Err(err) => {
            tracing::warn!("配置文件解析失败，回退默认值：{err}");
            Settings::default()
        }
    }
}

/// 写配置。先写 `.tmp` 再 rename：中途崩溃也不会留下半截文件。
pub fn save(settings: &Settings) -> Result<(), String> {
    save_to(&config_path(), settings)
}

/// `save` 的可测版本。
pub fn save_to(path: &std::path::Path, settings: &Settings) -> Result<(), String> {
    let settings = settings.clone().sanitized();
    let text = serde_json::to_string_pretty(&settings).map_err(|e| format!("序列化失败：{e}"))?;
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).map_err(|e| format!("建目录失败：{e}"))?;
    }
    let tmp = path.with_extension("json.tmp");
    std::fs::write(&tmp, text).map_err(|e| format!("写临时文件失败：{e}"))?;
    std::fs::rename(&tmp, path).map_err(|e| format!("替换配置文件失败：{e}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_path(name: &str) -> PathBuf {
        std::env::temp_dir().join(format!("fraqon-test-{name}.json"))
    }

    #[test]
    fn defaults_are_the_documented_ones() {
        let settings = Settings::default();
        assert_eq!(settings.theme, ThemeMode::Auto);
        assert_eq!(settings.hotkeys.area.label(), "Opt+A");
        assert!(settings.copy_after_capture);
        assert!(settings.snap_windows);
        assert!(settings.magnifier);
        assert!(settings.auto_save);
        assert_eq!(settings.format, SaveFormat::Png);
        assert_eq!(settings.default_tool, DefaultTool::Rect);
        assert_eq!(settings.text_font, fraqon_core::annotate::TextFont::Sans);
    }

    #[test]
    fn legacy_release_urls_migrate_to_gitee() {
        let mut settings = Settings::default();
        settings.update_url = "https://fraqon.app/updates.json".to_owned();
        settings.market_url = "https://fraqon.app/plugins/index.json".to_owned();
        let fixed = settings.sanitized();
        assert_eq!(fixed.update_url, DEFAULT_UPDATE_URL);
        assert_eq!(fixed.market_url, DEFAULT_MARKET_URL);
    }

    #[test]
    fn round_trips_through_json() {
        let path = temp_path("roundtrip");
        let settings = Settings {
            theme: ThemeMode::Dark,
            format: SaveFormat::Jpeg,
            quality: 71,
            save_dir: Some("/tmp/shots".into()),
            default_tool: DefaultTool::Text,
            text_font: fraqon_core::annotate::TextFont::Serif,
            ..Settings::default()
        };
        save_to(&path, &settings).expect("save");
        let back = load_from(&path);
        assert_eq!(back, settings);
        let _ = std::fs::remove_file(path);
    }

    #[test]
    fn missing_keys_fall_back_to_defaults() {
        let path = temp_path("partial");
        std::fs::write(&path, r#"{"theme":"dark","magnifier":false}"#).unwrap();
        let settings = load_from(&path);
        assert_eq!(settings.theme, ThemeMode::Dark);
        assert!(!settings.magnifier);
        // 没写的键保持默认。
        assert!(settings.auto_save);
        assert_eq!(settings.quality, 92);
        assert_eq!(settings.text_font, fraqon_core::annotate::TextFont::Sans);
        let _ = std::fs::remove_file(path);
    }

    #[test]
    fn corrupt_file_returns_defaults() {
        let path = temp_path("corrupt");
        std::fs::write(&path, "{ this is not json").unwrap();
        assert_eq!(load_from(&path), Settings::default());
        let _ = std::fs::remove_file(path);
    }

    #[test]
    fn missing_file_returns_defaults() {
        assert_eq!(load_from(&temp_path("does-not-exist")), Settings::default());
    }

    #[test]
    fn quality_is_clamped() {
        let mut settings = Settings {
            quality: 5,
            ..Settings::default()
        };
        assert_eq!(settings.clone().sanitized().quality, MIN_QUALITY);
        settings.quality = 250;
        assert_eq!(settings.sanitized().quality, MAX_QUALITY);
    }

    #[test]
    fn blank_save_dir_becomes_default() {
        let settings = Settings {
            save_dir: Some("   ".into()),
            ..Settings::default()
        };
        let clean = settings.sanitized();
        assert!(clean.save_dir.is_none());
        assert_eq!(clean.target_dir(), default_dir());
    }

    #[test]
    fn tilde_path_expands() {
        let path = expand_home("~/Desktop/Shots");
        let home = std::env::var("HOME").unwrap();
        assert!(path.starts_with(home));
        assert!(path.ends_with("Desktop/Shots"));
    }

    #[test]
    fn collector_never_touches_desktop_until_user_asks() {
        let home = PathBuf::from(std::env::var("HOME").unwrap());
        let desktop = home.join("Desktop");
        let settings = Settings::default();
        let dirs = settings.collector_dirs();
        assert!(
            !dirs.iter().any(|dir| dir.starts_with(&desktop)),
            "默认不去读桌面，否则每次启动都会弹系统授权"
        );
        assert!(dirs.contains(&default_dir()));

        // 保存目录被手动设到桌面下时，也不能绕过这个开关。
        let settings = Settings {
            save_dir: Some("~/Desktop/Shots".into()),
            ..Settings::default()
        };
        assert!(settings.collector_dirs().is_empty());

        // 用户主动打开后才把桌面纳入监听。
        let settings = Settings {
            collect_desktop: true,
            ..Settings::default()
        };
        assert!(settings.collector_dirs().contains(&desktop));

        let off = Settings {
            auto_collect: false,
            collect_desktop: true,
            ..Settings::default()
        };
        assert!(off.collector_dirs().is_empty());
    }

    #[test]
    fn theme_resolution_respects_auto() {
        assert!(ThemeMode::Auto.resolve(true));
        assert!(!ThemeMode::Auto.resolve(false));
        assert!(!ThemeMode::Light.resolve(true));
        assert!(ThemeMode::Dark.resolve(false));
    }

    #[test]
    fn formats_map_to_extensions() {
        assert_eq!(SaveFormat::Png.extension(), "png");
        assert_eq!(SaveFormat::Jpeg.extension(), "jpg");
        assert_eq!(SaveFormat::Webp.extension(), "webp");
        assert_eq!(SaveFormat::Tiff.extension(), "tif");
        assert!(!SaveFormat::Png.is_lossy());
        assert!(SaveFormat::Jpeg.is_lossy());
        // WebP 走 VP8L 无损，质量滑块对它不生效。
        assert!(!SaveFormat::Webp.is_lossy());
        assert!(!SaveFormat::Tiff.is_lossy());
    }

    #[test]
    fn capture_options_default_to_sensible_states() {
        let settings = Settings::default();
        // 十字线默认开：它是「对齐」的辅助，不想要的人会去关。
        assert!(settings.crosshair);
        // 光标默认不截：多数截图不希望指针压在内容上。
        assert!(!settings.capture_cursor);
        assert!(settings.sound);
        assert!(!settings.shadow);
        assert_eq!(settings.corner_radius, 0);
        assert_eq!(settings.shadow_size, 24);
        assert_eq!(settings.shadow_color, ShadowColor::Black);
    }

    #[test]
    fn shadow_and_corner_are_clamped() {
        let settings = Settings {
            corner_radius: 200,
            shadow_size: 90,
            ..Settings::default()
        };
        let clean = settings.sanitized();
        assert_eq!(clean.corner_radius, MAX_CORNER);
        assert_eq!(clean.shadow_size, MAX_SHADOW);
    }

    #[test]
    fn pin_settings_are_clamped() {
        let clean = Settings {
            pin_corner: 99,
            pin_alpha: 3,
            ..Settings::default()
        }
        .sanitized();
        assert_eq!(clean.pin_corner, MAX_PIN_CORNER);
        assert_eq!(clean.pin_alpha, MIN_PIN_ALPHA);
        assert!(clean.pin_buttons, "默认要显示贴图按钮");
        assert!(clean.pin_double_click, "默认双击关闭");
        assert!(!clean.pin_single_space, "默认跟随切桌面");
    }

    #[test]
    fn tiny_last_region_is_dropped() {
        let settings = Settings {
            last_region: Some([10, 20, 0, 300]),
            ..Settings::default()
        };
        assert_eq!(settings.clone().sanitized().last_region, None);
        let settings = Settings {
            last_region: Some([10, 20, 400, 300]),
            ..Settings::default()
        };
        assert_eq!(
            settings.clone().sanitized().last_region,
            Some([10, 20, 400, 300])
        );
    }

    #[test]
    fn capture_delay_only_accepts_the_offered_steps() {
        let mut settings = Settings::default();
        assert_eq!(settings.capture_delay, 0);
        for step in CAPTURE_DELAYS {
            settings.capture_delay = step;
            assert_eq!(settings.clone().sanitized().capture_delay, step);
        }
        settings.capture_delay = 7;
        assert_eq!(settings.sanitized().capture_delay, 0, "非法档位回到关闭");
    }

    #[test]
    fn key_combo_normalizes_and_pretty_prints() {
        assert_eq!(KeyCombo::new("f1").as_str(), "F1");
        assert_eq!(KeyCombo::new("opt+s").as_str(), "Alt+S");
        assert_eq!(KeyCombo::new("⌘+⇧+z").as_str(), "Shift+Meta+Z");
        assert_eq!(KeyCombo::new("Alt+S").label(), "Opt+S");
        assert_eq!(KeyCombo::new("Shift+Meta+Z").label(), "Shift+Cmd+Z");
    }

    #[test]
    fn letter_keys_need_a_modifier_and_duplicates_fall_back() {
        let keys = Hotkeys {
            area: KeyCombo::new("A"),
            window: KeyCombo::new("F1"),
            ..Hotkeys::default()
        }
        .sanitized();
        assert_eq!(keys.area.label(), "Opt+A", "纯字母要回落到默认");
        assert_eq!(keys.window.label(), "F1", "F1 仍然空闲，不需要回落");
    }

    /// 抢了别人的默认键时，后来者不能「退回自己的默认」又撞回去。
    #[test]
    fn duplicate_defaults_are_resolved_to_a_free_key() {
        let keys = Hotkeys {
            area: KeyCombo::new("Alt+W"),
            ..Hotkeys::default()
        }
        .sanitized();
        assert_eq!(keys.area.label(), "Opt+W");
        assert_ne!(keys.record.label(), "Opt+W", "录屏不能还占着同一个组合");
        let mut seen = std::collections::HashSet::new();
        for slot in HotkeySlot::ALL {
            assert!(
                seen.insert(slot.get(&keys).as_str().to_owned()),
                "{slot:?} 仍重复"
            );
        }
    }

    #[test]
    fn tool_keys_are_eight_unique_digits() {
        assert_eq!(sanitize_tool_keys(DEFAULT_TOOL_KEYS), DEFAULT_TOOL_KEYS);
        assert_eq!(sanitize_tool_keys("123"), DEFAULT_TOOL_KEYS, "长度不对");
        assert_eq!(sanitize_tool_keys("112345678"), DEFAULT_TOOL_KEYS, "有重复");
        assert_eq!(sanitize_tool_keys("1234567a"), DEFAULT_TOOL_KEYS, "有字母");
        assert_eq!(
            sanitize_tool_keys("2345671"),
            "23456718",
            "旧七键配置保留顺序并补第一个空闲数字"
        );
        assert_eq!(
            sanitize_tool_keys("9876543"),
            "98765431",
            "补的是没被占用的数字"
        );
    }

    #[test]
    fn assigning_a_key_swaps_with_the_previous_holder() {
        assert_eq!(assign_tool_key(DEFAULT_TOOL_KEYS, 0, '4'), "42315678");
        // 改成自己已有的键，等于没改。
        assert_eq!(
            assign_tool_key(DEFAULT_TOOL_KEYS, 0, '1'),
            DEFAULT_TOOL_KEYS
        );
        // 越界下标与非法字符都不产生破坏。
        assert_eq!(
            assign_tool_key(DEFAULT_TOOL_KEYS, 9, '4'),
            DEFAULT_TOOL_KEYS
        );
        assert_eq!(
            assign_tool_key(DEFAULT_TOOL_KEYS, 0, 'x'),
            DEFAULT_TOOL_KEYS
        );

        // 反复改键之后，仍然是 8 个互不相同的数字。
        let mut keys = DEFAULT_TOOL_KEYS.to_owned();
        for index in 0..TOOL_KEY_COUNT {
            keys = assign_tool_key(&keys, index, TOOL_KEY_CHARS[(index + 3) % 9]);
            assert_eq!(keys.chars().count(), TOOL_KEY_COUNT);
            let set: std::collections::HashSet<char> = keys.chars().collect();
            assert_eq!(set.len(), TOOL_KEY_COUNT);
        }
    }

    #[test]
    fn old_config_without_new_keys_still_loads() {
        let path = temp_path("legacy-capture-opts");
        // 模拟 M10 时代的配置文件：没有 capture_cursor / shade 相关键。
        std::fs::write(&path, r#"{"format":"webp","quality":80}"#).unwrap();
        let settings = load_from(&path);
        assert_eq!(settings.format, SaveFormat::Webp);
        assert!(settings.crosshair, "缺的键取默认值");
        assert!(!settings.capture_cursor);
        let _ = std::fs::remove_file(path);
    }
}
