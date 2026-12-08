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

/// 图片格式。`Png` 无损，另外两种按质量参数编码。
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SaveFormat {
    #[default]
    Png,
    Jpeg,
    Webp,
}

impl SaveFormat {
    pub const ALL: [SaveFormat; 3] = [SaveFormat::Png, SaveFormat::Jpeg, SaveFormat::Webp];

    pub const fn label(self) -> &'static str {
        match self {
            SaveFormat::Png => "PNG",
            SaveFormat::Jpeg => "JPEG",
            SaveFormat::Webp => "WebP",
        }
    }

    pub const fn extension(self) -> &'static str {
        match self {
            SaveFormat::Png => "png",
            SaveFormat::Jpeg => "jpg",
            SaveFormat::Webp => "webp",
        }
    }

    /// 有损格式才有质量参数；PNG 走滑块也没用，界面上要置灰。
    pub const fn is_lossy(self) -> bool {
        matches!(self, SaveFormat::Jpeg | SaveFormat::Webp)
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

/// 截图热键的预设。V1 不做任意组合录制：Carbon 注册失败时没有回滚路径，
/// 让用户随便按一个已被占用的组合，比只给几个安全候选更糟。
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum HotkeyPreset {
    #[default]
    F1,
    F2,
    F3,
}

impl HotkeyPreset {
    pub const ALL: [HotkeyPreset; 3] = [HotkeyPreset::F1, HotkeyPreset::F2, HotkeyPreset::F3];

    pub const fn label(self) -> &'static str {
        match self {
            HotkeyPreset::F1 => "F1",
            HotkeyPreset::F2 => "F2",
            HotkeyPreset::F3 => "F3",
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

/// 全部偏好。字段都带 `#[serde(default)]`，所以旧版本配置里缺的键会取默认值，
/// 不会因为「多了一个字段」就整份读不出来。
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    pub theme: ThemeMode,
    pub hotkey: HotkeyPreset,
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
    /// 按下截图键后等几秒再抓帧，给用户时间摆出要截的画面。0 = 立即。
    /// 取值只认 `CAPTURE_DELAYS` 里的档位。
    pub capture_delay: u8,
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
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            theme: ThemeMode::Auto,
            hotkey: HotkeyPreset::F1,
            launch_at_login: false,
            copy_after_capture: true,
            snap_windows: true,
            magnifier: true,
            crosshair: true,
            capture_cursor: false,
            capture_delay: 0,
            preset_size: 0,
            sound: true,
            auto_save: true,
            save_dir: None,
            format: SaveFormat::Png,
            quality: 92,
            default_tool: DefaultTool::Rect,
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
/// 默认键位：1 矩形、2 箭头、3 文字、4 椭圆、5 画笔、6 荧光笔、7 马赛克。
/// 和 M3 以来一直用的手感一致，改键只影响之后的行为。
pub const DEFAULT_TOOL_KEYS: &str = "1234567";
/// 能用的键位字符：只给数字。字母会和「输入文字」抢，功能键又不够直观。
pub const TOOL_KEY_CHARS: [char; 9] = ['1', '2', '3', '4', '5', '6', '7', '8', '9'];

/// 工具键位。长度固定 7，每个字符互不相同且都在 [`TOOL_KEY_CHARS`] 里，
/// 否则一律回默认——手改 JSON 写错时宁可回到能用的状态，也不要一个按不出来的键。
pub fn sanitize_tool_keys(keys: &str) -> String {
    let chars: Vec<char> = keys.chars().collect();
    let ok = chars.len() == 7 && {
        let mut seen = std::collections::HashSet::new();
        chars
            .iter()
            .all(|c| TOOL_KEY_CHARS.contains(c) && seen.insert(*c))
    };
    if ok {
        keys.to_owned()
    } else {
        DEFAULT_TOOL_KEYS.to_owned()
    }
}

/// 把第 `index` 个工具的键改成 `key`。别人占着这个键就跟它换位，
/// 保证七条键位永远互不冲突（否则两个键按出来一个工具，用户会以为坏了）。
pub fn assign_tool_key(keys: &str, index: usize, key: char) -> String {
    if index >= 7 || !TOOL_KEY_CHARS.contains(&key) {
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
        self.quality = self.quality.clamp(MIN_QUALITY, MAX_QUALITY);
        self.shadow_size = self.shadow_size.min(MAX_SHADOW);
        self.corner_radius = self.corner_radius.min(MAX_CORNER);
        self.pin_corner = self.pin_corner.min(MAX_PIN_CORNER);
        self.pin_alpha = self.pin_alpha.clamp(MIN_PIN_ALPHA, 100);
        if usize::from(self.preset_size) >= PRESET_SIZES.len() {
            self.preset_size = 0;
        }
        if !CAPTURE_DELAYS.contains(&self.capture_delay) {
            self.capture_delay = 0;
        }
        if let Some([_, _, w, h]) = self.last_region
            && (w <= 1 || h <= 1)
        {
            self.last_region = None;
        }
        self.tool_keys = sanitize_tool_keys(&self.tool_keys);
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
}

/// 延时装截的可选档位（秒）。0 = 不延时。
pub const CAPTURE_DELAYS: [u8; 4] = [0, 3, 5, 10];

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
        assert_eq!(settings.hotkey, HotkeyPreset::F1);
        assert!(settings.copy_after_capture);
        assert!(settings.snap_windows);
        assert!(settings.magnifier);
        assert!(settings.auto_save);
        assert_eq!(settings.format, SaveFormat::Png);
        assert_eq!(settings.default_tool, DefaultTool::Rect);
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
    fn blank_save_dir_becomes_default() {        let settings = Settings {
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
        assert!(!SaveFormat::Png.is_lossy());
        assert!(SaveFormat::Jpeg.is_lossy());
        assert!(SaveFormat::Webp.is_lossy());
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
        let mut settings = Settings::default();
        settings.last_region = Some([10, 20, 0, 300]);
        assert_eq!(settings.clone().sanitized().last_region, None);
        settings.last_region = Some([10, 20, 400, 300]);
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
    fn tool_keys_are_seven_unique_digits() {
        assert_eq!(sanitize_tool_keys(DEFAULT_TOOL_KEYS), DEFAULT_TOOL_KEYS);
        assert_eq!(sanitize_tool_keys("123"), DEFAULT_TOOL_KEYS, "长度不对");
        assert_eq!(sanitize_tool_keys("1123456"), DEFAULT_TOOL_KEYS, "有重复");
        assert_eq!(sanitize_tool_keys("123456a"), DEFAULT_TOOL_KEYS, "有字母");
        assert_eq!(sanitize_tool_keys("2345671"), "2345671", "换顺序是合法的");
    }

    #[test]
    fn assigning_a_key_swaps_with_the_previous_holder() {
        assert_eq!(assign_tool_key(DEFAULT_TOOL_KEYS, 0, '4'), "4231567");
        // 改成自己已有的键，等于没改。
        assert_eq!(assign_tool_key(DEFAULT_TOOL_KEYS, 0, '1'), DEFAULT_TOOL_KEYS);
        // 越界下标与非法字符都不产生破坏。
        assert_eq!(assign_tool_key(DEFAULT_TOOL_KEYS, 9, '4'), DEFAULT_TOOL_KEYS);
        assert_eq!(assign_tool_key(DEFAULT_TOOL_KEYS, 0, 'x'), DEFAULT_TOOL_KEYS);

        // 反复改键之后，仍然是 7 个互不相同的数字。
        let mut keys = DEFAULT_TOOL_KEYS.to_owned();
        for index in 0..7 {
            keys = assign_tool_key(&keys, index, TOOL_KEY_CHARS[(index + 3) % 9]);
            assert_eq!(keys.chars().count(), 7);
            let set: std::collections::HashSet<char> = keys.chars().collect();
            assert_eq!(set.len(), 7);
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
