//! 偏好设置窗口的布局、命中测试与绘制。
//!
//! 这里是「界面」的唯一真源：布局（每个控件在哪）、命中（点到的是什么）、
//! 绘制（长什么样）都在同一份几何上算，不会出现「画的位置」和「点的位置」
//! 对不上的老问题。
//!
//! 视觉取 macOS 系统设置的骨架：左侧栏 + 右侧分组卡片。所有尺寸以逻辑点计，
//! 物理像素由 `scale` 统一放大；窗口不可缩放，所以布局不随尺寸变化。

use crate::annotate::{ToolbarButton, draw_button_glyph, ui_font};
use fraqon_config::{
    DefaultTool, Lang, MAX_CORNER, MAX_PIN_CORNER, MAX_QUALITY, MAX_SHADOW, MIN_PIN_ALPHA,
    MIN_QUALITY, SaveFormat, Settings, ShadowColor, ThemeMode,
};
use fraqon_ui::{Color, Radius, Theme};
use skia_safe::{
    AlphaType, Canvas, ColorType, Image, ImageInfo, Paint, PaintStyle, RRect, Rect, SamplingOptions,
};

/// 窗口内容区的逻辑尺寸。宽度够放「标签 + 三档分段 + 留白」。
pub const WINDOW_W: f32 = 900.0;
/// 固定窗高：内容更高的页签在卡片区上下滚动，窗口不再随内容伸缩。
pub const WINDOW_H: f32 = 660.0;

/// 侧栏宽度。
const SIDEBAR_W: f32 = 196.0;
/// 侧栏标题基线。压在红绿灯下方一点，别离窗口顶太远。
const BRAND_BASELINE: f32 = 66.0;
/// 副标题与标题的基线间距。
const BRAND_SUBTITLE_GAP: f32 = 24.0;
/// 侧栏第一个标签的顶边。和副标题之间留出呼吸空间，不然「偏好设置」贴着「通用」。
const TABS_TOP: f32 = 126.0;
const TAB_H: f32 = 34.0;
const TAB_GAP: f32 = 2.0;
/// 内容区左边距（相对窗口）。
const CONTENT_X: f32 = SIDEBAR_W + 32.0;
/// 内容区右边距。
const CONTENT_RIGHT_PAD: f32 = 28.0;
/// 卡片第一行的顶边。
const ROWS_TOP: f32 = 128.0;
const ROW_H: f32 = 44.0;
const CARD_PAD: f32 = 6.0;

/// 分区页签。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PrefsTab {
    General,
    Capture,
    Effects,
    Output,
    Annotate,
    /// OCR 后处理与截图翻译。
    Text,
    Pin,
    Clipboard,
    Shelf,
    Plugins,
    About,
}

impl PrefsTab {
    pub const ALL: [PrefsTab; 11] = [
        PrefsTab::General,
        PrefsTab::Capture,
        PrefsTab::Effects,
        PrefsTab::Output,
        PrefsTab::Annotate,
        PrefsTab::Text,
        PrefsTab::Pin,
        PrefsTab::Clipboard,
        PrefsTab::Shelf,
        PrefsTab::Plugins,
        PrefsTab::About,
    ];

    pub fn label(self) -> &'static str {
        use fraqon_i18n::{Key, t};
        match self {
            PrefsTab::General => t(Key::TabGeneral),
            PrefsTab::Capture => t(Key::TabCapture),
            PrefsTab::Effects => t(Key::TabEffects),
            PrefsTab::Output => t(Key::TabOutput),
            PrefsTab::Annotate => t(Key::TabAnnotate),
            PrefsTab::Text => fraqon_i18n::tr("文字"),
            PrefsTab::Pin => t(Key::TabPin),
            PrefsTab::Clipboard => t(Key::TabClipboard),
            PrefsTab::Shelf => fraqon_i18n::tr("晾衣绳"),
            PrefsTab::Plugins => fraqon_i18n::tr("插件"),
            PrefsTab::About => t(Key::TabAbout),
        }
    }

    fn title(self) -> &'static str {
        use fraqon_i18n::{Key, t};
        match self {
            PrefsTab::General => t(Key::TitleGeneral),
            PrefsTab::Capture => t(Key::TitleCapture),
            PrefsTab::Effects => t(Key::TitleEffects),
            PrefsTab::Output => t(Key::TitleOutput),
            PrefsTab::Annotate => t(Key::TitleAnnotate),
            PrefsTab::Text => fraqon_i18n::tr("文字"),
            PrefsTab::Pin => t(Key::TitlePin),
            PrefsTab::Clipboard => t(Key::TitleClipboard),
            PrefsTab::Shelf => fraqon_i18n::tr("晾衣绳"),
            PrefsTab::Plugins => fraqon_i18n::tr("插件"),
            PrefsTab::About => t(Key::TitleAbout),
        }
    }

    fn hint(self) -> &'static str {
        use fraqon_i18n::{Key, t};
        match self {
            PrefsTab::General => t(Key::HintGeneral),
            PrefsTab::Capture => t(Key::HintCapture),
            PrefsTab::Effects => t(Key::HintEffects),
            PrefsTab::Output => t(Key::HintOutput),
            PrefsTab::Annotate => t(Key::HintAnnotate),
            PrefsTab::Text => fraqon_i18n::tr("OCR 后处理、二维码与翻译目标语言"),
            PrefsTab::Pin => t(Key::HintPin),
            PrefsTab::Clipboard => t(Key::HintClipboard),
            PrefsTab::Shelf => fraqon_i18n::tr("挂在桌面顶部的那条绳"),
            PrefsTab::Plugins => fraqon_i18n::tr("插件命令只出现在命令面板，停用后仍在磁盘上"),
            PrefsTab::About => t(Key::HintAbout),
        }
    }
}

/// 可交互元素。分段控件用「变体 + 下标」表达。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PrefsItem {
    Tab(PrefsTab),
    Theme(usize),
    /// 界面语言：参数是 `fraqon_config::Lang::ALL` 的下标。
    Lang(usize),
    /// 面板毛玻璃材质。
    Material,
    /// 自动收录系统截图。
    AutoCollect,
    /// 同时监听桌面文件夹（会触发 macOS 的桌面访问授权）。
    DesktopCollect,
    /// 全局快捷键表：参数是 `fraqon_config::HotkeySlot::ALL` 的下标。
    HotkeySlot(usize),
    Launch,
    CopyAfter,
    /// 把所有内置快捷键恢复成预设表。
    ResetHotkeys,
    Snap,
    Magnifier,
    Crosshair,
    CaptureCursor,
    /// 框选内键位说明（只读）。
    KeyGuide,
    /// 选区确认后工具条的弹出延迟，参数是 TOOLBAR_DELAYS 的下标。
    ToolbarDelay(usize),
    /// 把工具条拖出来的偏移恢复默认。
    ResetToolbarPos,
    /// 取色键位说明（只读）。
    ColorGuide,
    /// 取色输出色彩空间，参数是 ColorSpace::ALL 的下标。
    ColorSpace(usize),
    /// 取色快捷输出格式，参数是 ColorPreset::ALL 的下标。
    ColorPreset(usize),
    /// 数值输出时追加色名。
    ColorIncludeName,
    /// 编辑自定义格式模板。
    ColorTemplate,
    /// 录屏时收麦克风。
    RecordMic,
    /// 录屏时叠摄像头浮窗。
    RecordCamera,
    /// 录屏时显示鼠标点击涟漪。
    RecordClicks,
    /// OCR 后处理：把识别出的每行拼成一段。
    OcrJoinLines,
    /// OCR 后处理：整理标点与空格。
    OcrTidyPunct,
    /// OCR 时同时识别二维码 / 条形码。
    OcrQr,
    /// 截图翻译的目标语言，参数是 TranslateLang::ALL 的下标。
    TranslateTarget(usize),
    /// 录屏时收系统声音。
    RecordSystemAudio,
    /// 录屏格式：参数是 `fraqon_config::RecordFormat::ALL` 的下标。
    RecordFormat(usize),
    /// 录屏帧率：参数是 `fraqon_config::RECORD_FPS` 的下标。
    RecordFps(usize),
    /// 录屏尺寸百分比：参数是 `fraqon_config::RECORD_SCALES` 的下标。
    RecordScale(usize),
    /// 带壳机型：参数是 `fraqon_config::ShellModel::ALL` 的下标。
    ShellModel(usize),
    /// 延时装截：参数是 `fraqon_config::CAPTURE_DELAYS` 的下标。
    Delay(usize),
    /// 预设区域尺寸：参数是 `fraqon_config::PRESET_SIZES` 的下标。
    PresetSize(usize),
    Sound,
    Shadow,
    ShadowSize,
    ShadowColor(usize),
    Corner,
    /// 效果页底部的实时预览，只画不交互。
    EffectsPreview,
    AutoSave,
    ChooseDir,
    Format(usize),
    Quality,
    Tool(usize),
    /// 标注文字的默认字体：参数是 `TextFont::ALL` 的下标。
    AnnotateFont(usize),
    /// 标注页的快捷键表：参数是 `KEY_ROWS` 的下标。
    KeyRow(usize),
    ResetKeys,
    /// 贴图页的只读快捷键行：参数是 `PIN_KEYS` 的下标。
    PinKey(usize),
    PinButtons,
    PinDoubleClick,
    PinSingleSpace,
    PinCorner,
    /// 只存在于界面上：`pin_alpha` 是不透明度，界面给的是「透明度」= 100 − alpha。
    PinAlpha,
    ResetPin,
    /// 检查更新（比发布清单的版本号，不自动下载）。
    CheckUpdate,
    /// 跳过当前提示的新版本。
    UpdateSkip,
    /// 记录复制的文字。
    ClipText,
    /// 记录复制的图片。
    ClipImage,
    /// 剪贴板保留时长：参数是 `fraqon_config::CLIP_KEEP_OPTIONS` 的下标。
    ClipKeep(usize),
    /// 打开「排除的应用」选择窗。
    ClipExclude,
    /// 光标停在菜单栏下沿时自动放下晾衣绳（0 = 悬停，1 = 只按快捷键）。
    ShelfEdge(usize),
    /// 有新内容时自动放下晾衣绳。
    ShelfOnNew,
    /// 绳上保留几张。
    ShelfKeep(usize),
    /// 卡片大小。
    ShelfSize(usize),
    /// 插件页：第 n 个插件的启停开关（n 对应插件列表下标）。
    PluginToggle(usize),
    /// 插件页：在访达里打开插件目录。
    OpenPluginsDir,
    /// 插件页：卸载第 n 个插件（第一次点变「确认」，第二次才删）。
    PluginRemove(usize),
    /// 插件页：展开 / 收起第 n 个插件的命令清单。
    PluginExpand(usize),
    /// 插件页：执行第 n 个插件的第 m 条命令。
    PluginRun(usize, usize),
    /// 插件页：给第 n 个插件的第 m 条命令录一个全局热键。
    PluginHotkey(usize, usize),
    /// 关于页：版本行（只读）。
    AboutVersion,
    /// 关于页：签名与架构行（只读）。
    AboutBuild,
    /// 关于页：更新清单地址行（只读）。
    AboutFeed,
    /// 关于页：已装插件统计行（只读）。
    AboutPlugins,
}

/// 行里控件的类型。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RowKind {
    Toggle,
    Segment {
        count: usize,
    },
    /// 下拉选择：控件里只显示当前值，点开是一张浮起的列表。
    /// 语言有八项，横着排八格挤得太满，所以改用下拉。
    Select {
        count: usize,
    },
    Button,
    Path,
    Slider,
    Link,
    /// 检查更新：左侧标题 + 状态/进度，右侧一个或两个动作按钮。
    Update,
    /// 快捷键表里的一行：左边图标、右边键帽。`editable` 为假时只读。
    KeyChip {
        editable: bool,
    },
    /// 紧凑行里的按钮：右边一个描边小按钮，文案见 `row.label` 的补充。
    Action,
    /// 纯文字行：没有控件，点了也不做事（插件命令清单用）。
    Label,
    /// 效果页预览块：整行一张画布，不参与命中。
    Preview,
}

/// 插件页要显示的一个插件（由 app 层扫描结果转换而来）。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PluginInfo {
    pub id: String,
    pub name: String,
    pub version: String,
    pub enabled: bool,
    pub description: String,
    /// 清单里声明的命令条数，插件页副标题用。
    pub commands: usize,
    /// 命令标题，展开时缩进列出来。
    pub command_titles: Vec<String>,
    /// 命令 id，热键配置按它存。
    pub command_ids: Vec<String>,
    /// 每条命令的全局热键展示文案；空串表示还没设。
    pub hotkeys: Vec<String>,
}

/// 关于页的发布信息（app 层按构建与插件扫描结果填）。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AboutInfo {
    pub version: String,
    pub bundle_id: String,
    pub feed: String,
    pub plugins_total: usize,
    pub plugins_enabled: usize,
}

/// 检查更新行现在处在哪一步。设置页只读这个状态，不再弹确认窗。
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum UpdateState {
    /// 还没查过，或窗口刚打开。
    #[default]
    Idle,
    /// 正在拉清单。
    Checking,
    /// 已是最新。
    Latest,
    /// 发现新版本，等用户点「立即更新」。
    Available,
    /// 正在下载 / 校验 / 解包。
    Downloading,
    /// 下载完成，脚本正在替换应用。
    Installing,
    /// 用户跳过了这一版。
    Skipped,
    /// 检查或安装失败。
    Failed,
}

/// 检查更新行的全部界面状态。
#[derive(Clone, Debug, Default, PartialEq)]
pub struct UpdateInfo {
    pub state: UpdateState,
    /// 清单里的新版本号；没有新版本时为空。
    pub version: String,
    /// 下载进度 0–100。
    pub progress: f32,
    /// 失败原因或失败时的提示。
    pub message: String,
}

impl UpdateInfo {
    /// 状态文字：显示在标题下面一行。
    pub fn status_text(&self) -> String {
        match self.state {
            UpdateState::Idle => fraqon_i18n::tr("点右侧按钮检查新版本").to_owned(),
            UpdateState::Checking => fraqon_i18n::tr("正在检查更新…").to_owned(),
            UpdateState::Latest => {
                format!("{} {}", fraqon_i18n::tr("已是最新版本"), self.version)
            }
            UpdateState::Available => {
                format!("{} v{}", fraqon_i18n::tr("发现新版本"), self.version)
            }
            UpdateState::Downloading => format!(
                "{} v{} · {:.0}%",
                fraqon_i18n::tr("正在下载"),
                self.version,
                self.progress
            ),
            UpdateState::Installing => {
                format!(
                    "{} v{}，{}",
                    fraqon_i18n::tr("正在安装"),
                    self.version,
                    fraqon_i18n::tr("完成后自动重启")
                )
            }
            UpdateState::Skipped => {
                format!("{} v{}", fraqon_i18n::tr("已跳过"), self.version)
            }
            UpdateState::Failed => {
                if self.message.trim().is_empty() {
                    fraqon_i18n::tr("检查失败，请稍后重试").to_owned()
                } else {
                    self.message.clone()
                }
            }
        }
    }

    /// 右侧主按钮文案；`None` 表示这一步没有可点的主按钮。
    pub fn primary_label(&self) -> Option<&'static str> {
        match self.state {
            UpdateState::Available | UpdateState::Skipped => Some(fraqon_i18n::tr("立即更新")),
            UpdateState::Failed if !self.version.is_empty() => Some(fraqon_i18n::tr("立即更新")),
            UpdateState::Idle | UpdateState::Latest | UpdateState::Failed => {
                Some(fraqon_i18n::tr("立即检查"))
            }
            UpdateState::Checking | UpdateState::Downloading | UpdateState::Installing => None,
        }
    }

    /// 下载中才画进度条。
    pub fn shows_progress(&self) -> bool {
        matches!(
            self.state,
            UpdateState::Downloading | UpdateState::Installing
        )
    }
}

/// 一行（标签在左、控件在右）。
#[derive(Clone, Debug)]
pub struct Row {
    pub item: PrefsItem,
    /// 图标列。只有快捷键表才有。
    pub glyph: Option<ToolbarButton>,
    pub label: String,
    pub hint: Option<&'static str>,
    pub kind: RowKind,
    /// 整行的矩形。
    pub row: Rect,
    /// 行高。快捷键表更紧凑，所以不能读全局常量。
    pub h: f32,
    /// 控件命中区。
    pub control: Rect,
    /// 控件左侧可用给数值/路径文本的右边界。
    pub value_right: f32,
    /// 同行右边第二个小控件（插件行的「卸载」），命中直接返回这里的 item。
    pub extra: Option<(Rect, PrefsItem)>,
    /// 行底下那行小字（插件页放描述和命令条数），和 `hint` 二选一。
    pub note: Option<String>,
    /// 点整行（控件之外）时返回的条目；插件行用它来展开命令清单。
    pub label_hit: Option<PrefsItem>,
}

/// 一次布局的全部几何。
#[derive(Clone, Debug)]
pub struct Layout {
    pub tab: PrefsTab,
    pub tabs: Vec<(PrefsTab, Rect)>,
    pub rows: Vec<Row>,
    pub card: Rect,
    pub content_right: f32,
}

#[derive(Clone)]
struct RowSpec {
    item: PrefsItem,
    label: &'static str,
    hint: Option<&'static str>,
    kind: RowKind,
}

/// 快捷键槽的显示名。`HotkeySlot::label` 是中文常量（日志也在用），
/// 界面这边走 i18n 表，两者共用同一套叫法。
fn slot_label(slot: fraqon_config::HotkeySlot) -> &'static str {
    use fraqon_config::HotkeySlot as S;
    use fraqon_i18n::{Key, t};
    match slot {
        S::Area => t(Key::TrayCapture),
        S::Window => t(Key::TrayWindow),
        S::Preset => t(Key::TrayPreset),
        S::Last => t(Key::TrayRepeat),
        S::Long => t(Key::TrayScroll),
        S::Multi => t(Key::TrayMulti),
        S::Pin => t(Key::SlotPin),
        S::PinToggle => t(Key::SlotPinToggle),
        S::DelayFull => t(Key::TrayDelayFull),
        S::Frame => t(Key::TrayFrame),
        S::Ocr => t(Key::TrayOcr),
        S::Translate => t(Key::TrayTranslate),
        S::Record => t(Key::TrayRecord),
        S::RecordArea => t(Key::TrayRecordArea),
        S::Audio => t(Key::TrayAudio),
        S::PinLib => t(Key::TrayPinLib),
        S::Clipboard => t(Key::TrayClipboard),
        S::Shelf => t(Key::TrayShelf),
        S::NewNote => t(Key::NewNote),
        S::Search => t(Key::TraySearch),
        S::Palette => t(Key::TrayPalette),
        S::RecordPause => fraqon_i18n::tr("暂停 / 继续录屏"),
    }
}

fn rows_for(tab: PrefsTab) -> Vec<RowSpec> {
    use RowKind::{
        Action, Button, KeyChip, Label, Path, Preview, Segment, Select, Slider, Toggle, Update,
    };
    match tab {
        PrefsTab::General => {
            let mut rows = vec![
                RowSpec {
                    item: PrefsItem::Theme(0),
                    label: fraqon_i18n::t(fraqon_i18n::Key::SetTheme),
                    hint: Some(fraqon_i18n::tr("跟随系统时随 macOS 明暗自动切换")),
                    kind: Select { count: 3 },
                },
                RowSpec {
                    item: PrefsItem::Lang(0),
                    label: fraqon_i18n::t(fraqon_i18n::Key::SetLanguage),
                    // 说明得短：八格分段控件几乎贴着左侧标签，长句会被压到控件底下。
                    hint: Some(fraqon_i18n::tr("立即生效")),
                    kind: Select { count: 8 },
                },
            ];
            for (index, slot) in fraqon_config::HotkeySlot::ALL.iter().enumerate() {
                rows.push(RowSpec {
                    item: PrefsItem::HotkeySlot(index),
                    label: slot_label(*slot),
                    // 两列排布时行宽只有一半，说明文字会压到键帽上，索性只留标题。
                    hint: None,
                    kind: KeyChip { editable: true },
                });
            }
            rows.extend([
                RowSpec {
                    item: PrefsItem::Launch,
                    label: fraqon_i18n::t(fraqon_i18n::Key::SetLaunch),
                    hint: Some(fraqon_i18n::tr("常驻菜单栏，不弹出任何窗口")),
                    kind: Toggle,
                },
                RowSpec {
                    item: PrefsItem::CopyAfter,
                    label: fraqon_i18n::t(fraqon_i18n::Key::SetCopyAfter),
                    hint: Some(fraqon_i18n::tr("TIFF 先行，PNG 随后追加到同一条目")),
                    kind: Toggle,
                },
                RowSpec {
                    item: PrefsItem::ResetHotkeys,
                    label: fraqon_i18n::tr("恢复默认快捷键"),
                    hint: Some(fraqon_i18n::tr("按预设表重排全部内置热键")),
                    kind: Action,
                },
            ]);
            rows
        }
        PrefsTab::Capture => vec![
            RowSpec {
                item: PrefsItem::AutoCollect,
                label: fraqon_i18n::t(fraqon_i18n::Key::SetAutoCollect),
                hint: Some(fraqon_i18n::tr("保存目录里新出现的图片自动进剪贴板历史")),
                kind: Toggle,
            },
            RowSpec {
                item: PrefsItem::DesktopCollect,
                label: fraqon_i18n::t(fraqon_i18n::Key::SetDesktopCollect),
                hint: Some(fraqon_i18n::tr(
                    "同时收录桌面上的新图片；开启时 macOS 会请求一次桌面访问权限",
                )),
                kind: Toggle,
            },
            RowSpec {
                item: PrefsItem::Snap,
                label: fraqon_i18n::tr("窗口吸附"),
                hint: Some(fraqon_i18n::tr("光标移到窗口上，自动框住整块窗口")),
                kind: Toggle,
            },
            RowSpec {
                item: PrefsItem::Magnifier,
                label: fraqon_i18n::tr("像素放大镜"),
                hint: Some(fraqon_i18n::tr("10× 放大，光标处显示 #RRGGBB 色值")),
                kind: Toggle,
            },
            RowSpec {
                item: PrefsItem::Crosshair,
                label: fraqon_i18n::tr("十字辅助线"),
                hint: Some(fraqon_i18n::tr("从光标拉出贯穿全屏的细线，对齐边缘用")),
                kind: Toggle,
            },
            RowSpec {
                item: PrefsItem::CaptureCursor,
                label: fraqon_i18n::tr("截取鼠标指针"),
                hint: Some(fraqon_i18n::tr("把指针一起截进画面，讲操作步骤时有用")),
                kind: Toggle,
            },
            RowSpec {
                item: PrefsItem::ToolbarDelay(0),
                label: fraqon_i18n::tr("工具条弹出延迟"),
                hint: Some(fraqon_i18n::tr(
                    "选区确认后等一会儿再出现，避免打断框选节奏",
                )),
                kind: Select { count: 4 },
            },
            RowSpec {
                item: PrefsItem::ResetToolbarPos,
                label: fraqon_i18n::tr("工具条位置"),
                hint: Some(fraqon_i18n::tr(
                    "可直接拖动工具条背景移动，这里恢复默认位置",
                )),
                kind: Action,
            },
            RowSpec {
                item: PrefsItem::KeyGuide,
                label: fraqon_i18n::tr(
                    "框选键位：D 上次区域 · F 全屏 · 0 自由 · 1–9 锁定比例 · Option+数字 选区后改比例",
                ),
                hint: None,
                kind: Label,
            },
            RowSpec {
                item: PrefsItem::ColorGuide,
                label: fraqon_i18n::tr(
                    "取色键位：R 复制 rgb · H/C 复制 HEX · Z 复制十进制 · T 按取色格式 · Control 收起工具栏",
                ),
                hint: None,
                kind: Label,
            },
            RowSpec {
                item: PrefsItem::ColorSpace(0),
                label: fraqon_i18n::tr("取色色彩空间"),
                hint: Some(fraqon_i18n::tr("数值按所选色域换算；原生值保留抓帧字节")),
                kind: Select { count: 4 },
            },
            RowSpec {
                item: PrefsItem::ColorPreset(0),
                label: fraqon_i18n::tr("取色格式"),
                hint: Some(fraqon_i18n::tr(
                    "T 键按此格式复制；H/C/R/Z 仍保留各自快捷格式",
                )),
                kind: Select { count: 5 },
            },
            RowSpec {
                item: PrefsItem::ColorIncludeName,
                label: fraqon_i18n::tr("同时输出色名"),
                hint: Some(fraqon_i18n::tr("例如 #FF0000 · 红色")),
                kind: Toggle,
            },
            RowSpec {
                item: PrefsItem::ColorTemplate,
                label: fraqon_i18n::tr("自定义格式模板"),
                hint: Some(fraqon_i18n::tr("格式选“自定义模板”后可编辑，占位符见提示")),
                kind: Action,
            },
            RowSpec {
                item: PrefsItem::RecordSystemAudio,
                label: fraqon_i18n::tr("录屏收录系统声音"),
                hint: Some(fraqon_i18n::tr(
                    "把应用正在放的声音录进去；和麦克风可同时开",
                )),
                kind: Toggle,
            },
            RowSpec {
                item: PrefsItem::RecordMic,
                label: fraqon_i18n::tr("录屏收录麦克风"),
                hint: Some(fraqon_i18n::tr(
                    "用系统默认输入设备录声音，适合边操作边讲解",
                )),
                kind: Toggle,
            },
            RowSpec {
                item: PrefsItem::RecordCamera,
                label: fraqon_i18n::tr("录屏摄像头浮窗"),
                hint: Some(fraqon_i18n::tr(
                    "在画面右下角叠一个可拖动的摄像头圆圈，会一起录进成片",
                )),
                kind: Toggle,
            },
            RowSpec {
                item: PrefsItem::RecordClicks,
                label: fraqon_i18n::tr("显示鼠标点击"),
                hint: Some(fraqon_i18n::tr("每次点击画一圈涟漪，讲操作时更清楚")),
                kind: Toggle,
            },
            RowSpec {
                item: PrefsItem::RecordFormat(0),
                label: fraqon_i18n::tr("录屏格式"),
                hint: Some(fraqon_i18n::tr(
                    "动图三种只留画面、体积小；MP4 / MOV 带音轨",
                )),
                kind: Select { count: 5 },
            },
            RowSpec {
                item: PrefsItem::RecordFps(0),
                label: fraqon_i18n::tr("录屏帧率"),
                hint: Some(fraqon_i18n::tr(
                    "画面越流畅文件越大；动图（GIF / APNG / WebP）固定 12 fps",
                )),
                kind: Select { count: 3 },
            },
            RowSpec {
                item: PrefsItem::RecordScale(0),
                label: fraqon_i18n::tr("录屏尺寸"),
                hint: Some(fraqon_i18n::tr(
                    "按选区物理像素缩放，缩一半体积约剩四分之一",
                )),
                kind: Select { count: 3 },
            },
            RowSpec {
                item: PrefsItem::Delay(0),
                label: fraqon_i18n::tr("延时截图"),
                hint: Some(fraqon_i18n::tr("按截图热键后等几秒再抓帧，方便展开菜单")),
                kind: Select { count: 4 },
            },
            RowSpec {
                item: PrefsItem::PresetSize(0),
                label: fraqon_i18n::tr("预设区域尺寸"),
                hint: Some(fraqon_i18n::tr("托盘「预设区域」用这块，统一 4:3")),
                kind: Select { count: 4 },
            },
            RowSpec {
                item: PrefsItem::Sound,
                label: fraqon_i18n::tr("截图音效"),
                hint: Some(fraqon_i18n::tr("抓帧完成时播一声，确认已经抓到了")),
                kind: Toggle,
            },
        ],
        PrefsTab::Effects => vec![
            RowSpec {
                item: PrefsItem::ShellModel(0),
                label: fraqon_i18n::tr("带壳机型"),
                hint: Some(fraqon_i18n::tr(
                    "按截图比例自动匹配，也可以指定 iPhone / iPad / Mac",
                )),
                kind: Select {
                    count: fraqon_config::ShellModel::ALL.len(),
                },
            },
            RowSpec {
                item: PrefsItem::Material,
                label: fraqon_i18n::t(fraqon_i18n::Key::SetMaterial),
                hint: Some(fraqon_i18n::tr("面板背景改用系统材质，透过窗口能看到桌面")),
                kind: Toggle,
            },
            RowSpec {
                item: PrefsItem::Shadow,
                label: fraqon_i18n::tr("添加阴影"),
                hint: Some(fraqon_i18n::tr("成品四周留出透明边，压一层投影")),
                kind: Toggle,
            },
            RowSpec {
                item: PrefsItem::ShadowSize,
                label: fraqon_i18n::tr("阴影大小"),
                hint: Some(fraqon_i18n::tr("0–40 pt，越大越虚")),
                kind: Slider,
            },
            RowSpec {
                item: PrefsItem::ShadowColor(0),
                label: fraqon_i18n::tr("阴影颜色"),
                hint: Some(fraqon_i18n::tr("只是背景装饰，不必配得跟主题一致")),
                kind: Select { count: 3 },
            },
            RowSpec {
                item: PrefsItem::Corner,
                label: fraqon_i18n::tr("增加圆角"),
                hint: Some(fraqon_i18n::tr("0 pt 就是直角，最多 40 pt")),
                kind: Slider,
            },
            RowSpec {
                item: PrefsItem::EffectsPreview,
                label: "",
                hint: None,
                kind: Preview,
            },
        ],
        PrefsTab::Text => vec![
            RowSpec {
                item: PrefsItem::OcrJoinLines,
                label: fraqon_i18n::tr("取消识别换行"),
                hint: Some(fraqon_i18n::tr("中文行直接拼在一起，英文行补一个空格")),
                kind: Toggle,
            },
            RowSpec {
                item: PrefsItem::OcrTidyPunct,
                label: fraqon_i18n::tr("整理标点"),
                hint: Some(fraqon_i18n::tr(
                    "中文语境下的半角标点转全角，顺手清掉多余空格",
                )),
                kind: Toggle,
            },
            RowSpec {
                item: PrefsItem::OcrQr,
                label: fraqon_i18n::tr("识别二维码"),
                hint: Some(fraqon_i18n::tr("OCR 时一并读出二维码 / 条形码里的文字")),
                kind: Toggle,
            },
            RowSpec {
                item: PrefsItem::TranslateTarget(0),
                label: fraqon_i18n::tr("翻译目标语言"),
                hint: Some(fraqon_i18n::tr(
                    "源语言由系统自动判断，语言包在系统设置里下载",
                )),
                kind: Select {
                    count: fraqon_config::TranslateLang::ALL.len(),
                },
            },
        ],
        PrefsTab::Output => vec![
            RowSpec {
                item: PrefsItem::AutoSave,
                label: fraqon_i18n::tr("自动保存到文件"),
                hint: Some(fraqon_i18n::tr("每张截图都写一份到下面的目录")),
                kind: Toggle,
            },
            RowSpec {
                item: PrefsItem::ChooseDir,
                label: fraqon_i18n::tr("保存位置"),
                hint: None,
                kind: Path,
            },
            RowSpec {
                item: PrefsItem::Format(0),
                label: fraqon_i18n::tr("图片格式"),
                hint: None,
                kind: Select {
                    count: SaveFormat::ALL.len(),
                },
            },
            RowSpec {
                item: PrefsItem::Quality,
                label: fraqon_i18n::tr("图片质量"),
                hint: Some(fraqon_i18n::tr("仅 JPEG 生效，PNG / TIFF / WebP 都是无损")),
                kind: Slider,
            },
        ],
        PrefsTab::Annotate => {
            let mut rows = vec![
                RowSpec {
                    item: PrefsItem::AnnotateFont(0),
                    label: fraqon_i18n::tr("标注文字字体"),
                    hint: Some(fraqon_i18n::tr(
                        "只影响文字标注与步骤标题；已有文字保留当时的字体",
                    )),
                    kind: Select {
                        count: fraqon_core::annotate::TextFont::ALL.len(),
                    },
                },
                RowSpec {
                    item: PrefsItem::Tool(0),
                    label: fraqon_i18n::tr("默认工具"),
                    hint: None,
                    kind: Select { count: 3 },
                },
            ];
            for (index, button) in KEY_ROWS.iter().enumerate() {
                rows.push(RowSpec {
                    item: PrefsItem::KeyRow(index),
                    label: key_row_label(*button),
                    hint: None,
                    kind: KeyChip {
                        editable: button.key_index().is_some(),
                    },
                });
            }
            rows.push(RowSpec {
                item: PrefsItem::ResetKeys,
                label: fraqon_i18n::tr("工具快捷键"),
                hint: None,
                kind: Action,
            });
            rows
        }
        PrefsTab::Pin => vec![
            RowSpec {
                item: PrefsItem::PinKey(0),
                label: fraqon_i18n::tr("贴图剪贴板内容"),
                hint: Some(fraqon_i18n::tr("把剪贴板里的图片贴到光标处")),
                kind: KeyChip { editable: false },
            },
            RowSpec {
                item: PrefsItem::PinKey(1),
                label: fraqon_i18n::tr("隐藏 / 显示全部贴图"),
                hint: Some(fraqon_i18n::tr("再按一次就全部露出来")),
                kind: KeyChip { editable: false },
            },
            RowSpec {
                item: PrefsItem::PinButtons,
                label: fraqon_i18n::tr("显示贴图窗口按钮"),
                hint: Some(fraqon_i18n::tr("鼠标移入时右上角出现关闭与透明度按钮")),
                kind: Toggle,
            },
            RowSpec {
                item: PrefsItem::PinDoubleClick,
                label: fraqon_i18n::tr("双击鼠标左键关闭贴图"),
                hint: None,
                kind: Toggle,
            },
            RowSpec {
                item: PrefsItem::PinSingleSpace,
                label: fraqon_i18n::tr("固定在单个桌面上"),
                hint: Some(fraqon_i18n::tr("只在创建它当时所在的那个桌面出现")),
                kind: Toggle,
            },
            RowSpec {
                item: PrefsItem::PinCorner,
                label: fraqon_i18n::tr("默认圆角大小"),
                hint: Some(fraqon_i18n::tr("0–24 pt，只影响之后新建的贴图")),
                kind: Slider,
            },
            RowSpec {
                item: PrefsItem::PinAlpha,
                label: fraqon_i18n::tr("默认透明度"),
                hint: Some(fraqon_i18n::tr("0% 完全不透明，最多 80%")),
                kind: Slider,
            },
            RowSpec {
                item: PrefsItem::ResetPin,
                label: fraqon_i18n::tr("贴图默认设置"),
                hint: None,
                kind: Action,
            },
        ],
        PrefsTab::Clipboard => vec![
            RowSpec {
                item: PrefsItem::ClipText,
                label: fraqon_i18n::t(fraqon_i18n::Key::SetClipText),
                hint: Some(fraqon_i18n::tr("关掉后复制的文字不进历史")),
                kind: Toggle,
            },
            RowSpec {
                item: PrefsItem::ClipImage,
                label: fraqon_i18n::t(fraqon_i18n::Key::SetClipImage),
                hint: Some(fraqon_i18n::tr("关掉后复制的图片不进历史")),
                kind: Toggle,
            },
            RowSpec {
                item: PrefsItem::ClipKeep(0),
                label: fraqon_i18n::t(fraqon_i18n::Key::SetClipKeep),
                hint: Some(fraqon_i18n::tr("超过这个时长的记录会自动清理，默认 8 小时")),
                kind: Segment {
                    count: fraqon_config::CLIP_KEEP_OPTIONS.len(),
                },
            },
            RowSpec {
                item: PrefsItem::ClipExclude,
                label: fraqon_i18n::t(fraqon_i18n::Key::SetClipExclude),
                hint: Some(fraqon_i18n::tr("名单里的应用，复制的内容一律不进历史")),
                kind: Action,
            },
        ],
        PrefsTab::Shelf => vec![
            RowSpec {
                item: PrefsItem::ShelfEdge(0),
                label: fraqon_i18n::tr("放下晾衣绳"),
                hint: Some(fraqon_i18n::tr("光标贴到菜单栏下沿时自动滑出")),
                kind: Select { count: 2 },
            },
            RowSpec {
                item: PrefsItem::ShelfOnNew,
                label: fraqon_i18n::tr("有新内容挂上时"),
                hint: Some(fraqon_i18n::tr("截了新图或复制了新图片就放下绳")),
                kind: Toggle,
            },
            RowSpec {
                item: PrefsItem::ShelfKeep(0),
                label: fraqon_i18n::tr("绳上保留"),
                hint: Some(fraqon_i18n::tr("只挂最近的这么多张，多了自动挤掉最老的")),
                kind: Select { count: 3 },
            },
            RowSpec {
                item: PrefsItem::ShelfSize(0),
                label: fraqon_i18n::tr("大小"),
                hint: Some(fraqon_i18n::tr("卡片宽度，小 / 中 / 大三档")),
                kind: Select { count: 3 },
            },
        ],
        PrefsTab::Plugins => vec![RowSpec {
            item: PrefsItem::OpenPluginsDir,
            label: fraqon_i18n::tr("打开插件目录"),
            hint: Some(fraqon_i18n::tr(
                "插件与清单都在这个文件夹里，卸载就是删掉对应子目录",
            )),
            kind: Action,
        }],
        PrefsTab::About => vec![
            RowSpec {
                item: PrefsItem::AboutVersion,
                label: fraqon_i18n::tr("版本"),
                hint: None,
                kind: Label,
            },
            RowSpec {
                item: PrefsItem::AboutBuild,
                label: fraqon_i18n::tr("构建"),
                hint: None,
                kind: Label,
            },
            RowSpec {
                item: PrefsItem::AboutFeed,
                label: fraqon_i18n::tr("更新清单"),
                hint: None,
                kind: Label,
            },
            RowSpec {
                item: PrefsItem::AboutPlugins,
                label: fraqon_i18n::tr("插件"),
                hint: None,
                kind: Label,
            },
            RowSpec {
                item: PrefsItem::CheckUpdate,
                label: fraqon_i18n::tr("检查更新"),
                hint: Some(fraqon_i18n::tr("比发布清单的版本号，有新版会提示下载")),
                kind: Update,
            },
            RowSpec {
                item: PrefsItem::Tab(PrefsTab::About),
                label: fraqon_i18n::tr("许可"),
                hint: None,
                kind: Button,
            },
        ],
    }
}

/// 标注页的快捷键表：前八个是可改键的绘图工具，后面是写死组合键的动作。
pub const KEY_ROWS: [ToolbarButton; 13] = [
    ToolbarButton::Rect,
    ToolbarButton::Ellipse,
    ToolbarButton::Text,
    ToolbarButton::Arrow,
    ToolbarButton::Pen,
    ToolbarButton::Highlight,
    ToolbarButton::Mosaic,
    ToolbarButton::Zoom,
    ToolbarButton::Undo,
    ToolbarButton::Redo,
    ToolbarButton::Pin,
    ToolbarButton::Done,
    ToolbarButton::Cancel,
];

/// 表里显示的名字。工具去掉「工具」后缀，表头已经很清楚了。
fn key_row_label(button: ToolbarButton) -> &'static str {
    match button {
        ToolbarButton::Rect => fraqon_i18n::tr("矩形"),
        ToolbarButton::Ellipse => fraqon_i18n::tr("椭圆"),
        ToolbarButton::Arrow => fraqon_i18n::tr("箭头"),
        ToolbarButton::Text => fraqon_i18n::tr("文字"),
        ToolbarButton::Pen => fraqon_i18n::tr("画笔"),
        ToolbarButton::Highlight => fraqon_i18n::tr("荧光笔"),
        ToolbarButton::Mosaic => fraqon_i18n::tr("马赛克"),
        ToolbarButton::Zoom => fraqon_i18n::tr("局部放大"),
        other => fraqon_i18n::tr(other.label()),
    }
}

/// 行高。标注页是 14 行表格，48pt 一行就装不下了：普通行压到 25，
/// 只有「默认工具」那条分段控件要留住 48 才不显得憋。
fn row_height(tab: PrefsTab, item: PrefsItem) -> f32 {
    match (tab, item) {
        (PrefsTab::Annotate, PrefsItem::Tool(_)) => ROW_H,
        // 按钮行留高一点，否则描边贴着卡片边显得挤。
        (PrefsTab::Annotate, PrefsItem::ResetKeys) => 34.0,
        // 通用页快捷键从 15 条涨到 21 条（搜索 / 命令面板），28 会顶出页脚，压到 25。
        (PrefsTab::General, PrefsItem::HotkeySlot(_)) => 25.0,
        // 25 pt 时十二行挤在一起、标签几乎贴着分隔线；32 pt 之后每行有呼吸。
        (PrefsTab::Annotate, _) => 32.0,
        // 贴图页八行，按 42 挤一挤刚好落在卡片里；两行只读键帽与按钮再矮一点。
        // 键帽行带一句说明，比普通行再高一点，不然说明会贴到下一行标题。
        (PrefsTab::Pin, PrefsItem::PinKey(_)) => 48.0,
        (PrefsTab::Pin, PrefsItem::ResetPin) => 34.0,
        (PrefsTab::Pin, _) => 48.0,
        // 「标题 + 说明」两行按关于页的 48 留白，长页交给滚动，不再压扁。
        (PrefsTab::General, _) => 48.0,
        (PrefsTab::Capture, _) => 48.0,
        (PrefsTab::Effects, PrefsItem::EffectsPreview) => 238.0,
        (PrefsTab::Plugins, _) => 48.0,
        // 检查更新行是「标题 + 状态 + 进度条」三段，给它单独的行高。
        (PrefsTab::About, PrefsItem::CheckUpdate) => 78.0,
        // 关于页的信息行是「标题 + 一行说明」，44 太挤，放开到 52。
        (
            PrefsTab::About,
            PrefsItem::AboutVersion
            | PrefsItem::AboutBuild
            | PrefsItem::AboutFeed
            | PrefsItem::AboutPlugins,
        ) => 52.0,
        _ => 48.0,
    }
}

/// 这一行左边要不要画工具栏同款图标。
fn glyph_for(item: PrefsItem) -> Option<ToolbarButton> {
    match item {
        // 「完成/取消」在工具条上就是文字，图标列再画一遍会重字。
        PrefsItem::KeyRow(index) => KEY_ROWS
            .get(index)
            .copied()
            .filter(|b| !matches!(b, ToolbarButton::Done | ToolbarButton::Cancel)),
        _ => None,
    }
}

/// 算一次布局。`tab` 决定右侧的行。
/// 把一行规格和它的矩形拼成可绘制 / 可命中的 `Row`，控件统一贴右。
fn build_row(spec: RowSpec, row: Rect, h: f32, right: f32) -> Row {
    let cy = row.top() + h / 2.0;
    let (control, value_right) = match spec.kind {
        RowKind::Toggle => {
            let w = 40.0;
            (
                Rect::from_xywh(right - 16.0 - w, cy - 12.0, w, 24.0),
                right - 16.0 - w - 12.0,
            )
        }
        RowKind::Select { .. } => {
            let w = 160.0;
            (
                Rect::from_xywh(right - 16.0 - w, cy - 14.0, w, 28.0),
                right - 16.0 - w - 12.0,
            )
        }
        RowKind::Segment { count } => {
            let total = segment_total(count);
            (
                Rect::from_xywh(right - 16.0 - total, cy - 14.0, total, 28.0),
                right - 16.0 - total - 12.0,
            )
        }
        RowKind::Action | RowKind::Button | RowKind::Link => {
            // 「恢复默认」在法语/德语下比中文长，按钮留 104 才不把字挤出去。
            let w = if matches!(spec.item, PrefsItem::ResetKeys | PrefsItem::ResetPin) {
                122.0
            } else if matches!(spec.item, PrefsItem::ClipExclude) {
                104.0
            } else {
                84.0
            };
            let bh = (h - 4.0).min(30.0);
            (
                Rect::from_xywh(right - 16.0 - w, cy - bh / 2.0, w, bh),
                right - 16.0 - w - 12.0,
            )
        }
        RowKind::Path => {
            let w = 84.0;
            let bh = (h - 4.0).min(30.0);
            (
                Rect::from_xywh(right - 16.0 - w, cy - bh / 2.0, w, bh),
                right - 16.0 - w - 12.0,
            )
        }
        RowKind::Slider => {
            let w = 168.0;
            (
                Rect::from_xywh(right - 16.0 - 30.0 - w, cy - 10.0, w, 20.0),
                right - 16.0 - 30.0 - w - 12.0,
            )
        }
        RowKind::Label => (
            Rect::from_xywh(right - 16.0, cy - 1.0, 0.0, 0.0),
            right - 28.0,
        ),
        RowKind::Preview => (
            Rect::from_xywh(
                row.left() + 16.0,
                row.top() + 8.0,
                row.width() - 32.0,
                h - 16.0,
            ),
            right - 28.0,
        ),
        // 真正的位置由 `build_update_row` 按状态重排，这里先放一个主按钮占位。
        RowKind::Update => {
            let w = 92.0;
            let bh = 28.0;
            (
                Rect::from_xywh(right - 16.0 - w, row.top() + 12.0, w, bh),
                right - 16.0 - w - 12.0,
            )
        }
        RowKind::KeyChip { .. } => {
            // 整宽行给 92 pt 放得下「Shift+Cmd+Z」；两列排布时收窄到 78，别顶掉标题。
            let w = if row.width() < 300.0 { 78.0 } else { 92.0 };
            (
                Rect::from_xywh(right - 16.0 - w, cy - 13.0, w, 26.0),
                right - 16.0 - w - 12.0,
            )
        }
    };
    Row {
        item: spec.item,
        glyph: glyph_for(spec.item),
        h,
        label: spec.label.to_owned(),
        hint: spec.hint,
        kind: spec.kind,
        row,
        control,
        value_right,
        extra: None,
        note: None,
        label_hit: None,
    }
}

/// 检查更新行的真实控件排布。
/// 两枚按钮都在右上：主按钮永远在最右，「跳过」只在发现新版本时出现；
/// 下载/安装阶段没有按钮，位置让给状态文字和进度条。
fn build_update_row(row: &mut Row, update: &UpdateInfo, right: f32) {
    let w = 92.0;
    let skip_w = 64.0;
    let bh = 28.0;
    let py = row.row.top() + 12.0;
    let primary = Rect::from_xywh(right - 16.0 - w, py, w, bh);
    // 检查中 / 下载中 / 安装中没有主按钮，命中区也一起收掉：
    // 否则点右侧空白会再发一次 UpdateInstall，重复下载。
    row.control = if update.primary_label().is_some() {
        primary
    } else {
        Rect::from_xywh(right - 16.0, py, 0.0, 0.0)
    };
    row.value_right = primary.left() - 12.0;
    row.extra = if update.state == UpdateState::Available {
        let skip = Rect::from_xywh(primary.left() - 8.0 - skip_w, py, skip_w, bh);
        Some((skip, PrefsItem::UpdateSkip))
    } else {
        None
    };
}

/// 让窗口高度贴近当前页内容：卡片底边 + 页脚留白，限制在 [560, 760]。
/// 侧栏十个页签到 484 pt 结束，560 仍然装得下。
/// 当前页签需要滚动的最大距离。卡片底边离窗口下沿还有余量时为 0。
pub fn max_scroll(tab: PrefsTab, plugins: &[PluginInfo], expanded: Option<usize>) -> f32 {
    let layout = layout_with_plugins(tab, plugins, expanded);
    (layout.card.bottom() + 16.0 - (WINDOW_H - 12.0)).max(0.0)
}

#[allow(unused_assignments)]
pub fn layout(tab: PrefsTab) -> Layout {
    layout_with_plugins(tab, &[], None)
}

#[allow(unused_assignments)]
pub fn layout_with_plugins(
    tab: PrefsTab,
    plugins: &[PluginInfo],
    expanded: Option<usize>,
) -> Layout {
    layout_with_update(tab, plugins, expanded, &UpdateInfo::default())
}

/// 带更新状态的布局：检查更新行会按状态多出「跳过」按钮。
pub fn layout_with_update(
    tab: PrefsTab,
    plugins: &[PluginInfo],
    expanded: Option<usize>,
    update: &UpdateInfo,
) -> Layout {
    let mut tabs = Vec::with_capacity(PrefsTab::ALL.len());
    for (index, t) in PrefsTab::ALL.iter().enumerate() {
        let y = TABS_TOP + index as f32 * (TAB_H + TAB_GAP);
        tabs.push((*t, Rect::from_xywh(12.0, y, SIDEBAR_W - 24.0, TAB_H)));
    }

    let content_right = WINDOW_W - CONTENT_RIGHT_PAD;
    let specs = rows_for(tab);
    let mut rows = Vec::with_capacity(specs.len());
    let mut top = ROWS_TOP;
    let mut rows_end = ROWS_TOP;

    // 通用页十五条快捷键排两列，否则整页顶出页脚。
    if tab == PrefsTab::General {
        let mut hot = Vec::new();
        let mut others = Vec::new();
        for spec in specs {
            if matches!(spec.item, PrefsItem::HotkeySlot(_)) {
                hot.push(spec);
            } else {
                others.push(spec);
            }
        }
        // 外观行横着占满一行。
        if let Some(spec) = others.first().cloned() {
            let h = row_height(tab, spec.item);
            let row = Rect::from_xywh(CONTENT_X, top, content_right - CONTENT_X, h);
            rows.push(build_row(spec, row, h, content_right));
            top += h;
            rows_end = top;
            others.remove(0);
        }

        // 快捷键：左 8 右 7，两列等宽。
        const COL_GAP: f32 = 20.0;
        let col_w = (content_right - CONTENT_X - COL_GAP) / 2.0;
        let per_col = hot.len().div_ceil(2);
        let col_top = top;
        for (index, spec) in hot.into_iter().enumerate() {
            let col = index / per_col;
            let offset = index % per_col;
            let x = CONTENT_X + col as f32 * (col_w + COL_GAP);
            let h = 40.0;
            let row = Rect::from_xywh(x, col_top + offset as f32 * h, col_w, h);
            rows.push(build_row(spec, row, h, x + col_w));
        }
        top = col_top + per_col as f32 * 40.0;
        rows_end = top;

        // 关掉的两个开关和剩下的行，整宽排在下面。
        for spec in others {
            let h = row_height(tab, spec.item);
            let row = Rect::from_xywh(CONTENT_X, top, content_right - CONTENT_X, h);
            rows.push(build_row(spec, row, h, content_right));
            top += h;
            rows_end = top;
        }
    } else {
        for spec in specs.into_iter() {
            let h = row_height(tab, spec.item);
            let row = Rect::from_xywh(CONTENT_X, top, content_right - CONTENT_X, h);
            let mut built = build_row(spec, row, h, content_right);
            if built.item == PrefsItem::CheckUpdate {
                build_update_row(&mut built, update, content_right);
            }
            rows.push(built);
            top += h;
            rows_end = top;
        }
        if tab == PrefsTab::Plugins {
            for (index, plugin) in plugins.iter().enumerate() {
                let h = 48.0;
                let row = Rect::from_xywh(CONTENT_X, top, content_right - CONTENT_X, h);
                let mut built = build_row(
                    RowSpec {
                        item: PrefsItem::PluginToggle(index),
                        label: "",
                        hint: None,
                        kind: RowKind::Toggle,
                    },
                    row,
                    h,
                    content_right,
                );
                built.label = if plugin.version.is_empty() {
                    plugin.name.clone()
                } else {
                    format!("{}  ·  v{}", plugin.name, plugin.version)
                };
                built.hint = Some("");
                built.note = Some(if plugin.description.trim().is_empty() {
                    format!("{} 条命令", plugin.commands)
                } else {
                    format!("{} · {} 条命令", plugin.description, plugin.commands)
                });
                // 开关左边留一个「卸载」小按钮，第一次点要再确认一次。
                let erase_w = 52.0;
                let rect = Rect::from_xywh(
                    built.control.left() - 10.0 - erase_w,
                    built.control.top() + (built.control.height() - 24.0) / 2.0,
                    erase_w,
                    24.0,
                );
                built.extra = Some((rect, PrefsItem::PluginRemove(index)));
                built.label_hit = Some(PrefsItem::PluginExpand(index));
                rows.push(built);
                top += h;
                rows_end = top;
                // 展开时把命令清单缩进挂在插件下面。
                if expanded == Some(index) {
                    for (command_index, command) in plugin.command_titles.iter().enumerate() {
                        let ch = 30.0;
                        let row = Rect::from_xywh(CONTENT_X, top, content_right - CONTENT_X, ch);
                        let mut cmd = build_row(
                            RowSpec {
                                item: PrefsItem::PluginRun(index, command_index),
                                label: "",
                                hint: None,
                                kind: RowKind::Label,
                            },
                            row,
                            ch,
                            content_right,
                        );
                        cmd.label = format!("    ·  {}", command);
                        cmd.label_hit = Some(PrefsItem::PluginRun(index, command_index));
                        let key_w = 78.0;
                        let key_h = 22.0;
                        let rect = Rect::from_xywh(
                            content_right - 16.0 - key_w,
                            row.top() + (ch - key_h) / 2.0,
                            key_w,
                            key_h,
                        );
                        cmd.extra = Some((rect, PrefsItem::PluginHotkey(index, command_index)));
                        cmd.value_right = rect.left() - 8.0;
                        rows.push(cmd);
                        top += ch;
                        rows_end = top;
                    }
                }
            }
        }
    }

    let card = Rect::from_ltrb(
        CONTENT_X - 4.0,
        ROWS_TOP - CARD_PAD,
        content_right + 4.0,
        rows_end + CARD_PAD,
    );

    Layout {
        tab,
        tabs,
        rows,
        card,
        content_right,
    }
}

/// 命中测试。`settings` 用来判断置灰行（PNG 下的质量滑杆不可点）。
pub fn hit(layout: &Layout, settings: &Settings, x: f32, y: f32) -> Option<PrefsItem> {
    hit_scrolled(layout, settings, x, y, 0.0)
}

/// 带滚动偏移的命中：窗口坐标先加回滚动距离，再按整页布局判断。
/// 卡片上方（标题区）和窗口外都不参与行命中，避免滚动后点到看不见的行。
pub fn hit_scrolled(
    layout: &Layout,
    settings: &Settings,
    x: f32,
    y: f32,
    scroll: f32,
) -> Option<PrefsItem> {
    let p = (x, y);
    for (tab, rect) in &layout.tabs {
        if inside(*rect, p.0, p.1) {
            return Some(PrefsItem::Tab(*tab));
        }
    }
    if y < layout.card.top() || y > WINDOW_H {
        return None;
    }
    let y = y + scroll;
    for row in &layout.rows {
        if !inside(row.row, p.0, y) {
            continue;
        }
        if let Some((rect, item)) = row.extra {
            if inside(rect, p.0, y) {
                return Some(item);
            }
        }
        if let Some(item) = row.label_hit {
            if !inside(row.control, p.0, y) {
                return Some(item);
            }
        }
        if matches!(row.kind, RowKind::Label | RowKind::Preview) {
            continue;
        }
        // 置灰的行点了也没意义，直接不给命中。
        if is_disabled(row.item, settings) {
            return None;
        }
        if matches!(row.kind, RowKind::Action) {
            if inside(row.control, p.0, y) {
                return Some(row.item);
            }
            continue;
        }
        if let RowKind::KeyChip { editable } = row.kind {
            if editable && inside(row.control, p.0, y) {
                return Some(row.item);
            }
            continue;
        }
        if let RowKind::Select { .. } = row.kind {
            if inside(row.control, p.0, y) {
                return Some(row.item);
            }
            continue;
        }
        if let RowKind::Segment { count } = row.kind {
            if inside(row.control, p.0, y) {
                let seg = segment_width(count);
                let index = ((p.0 - row.control.left() - 4.0) / seg).floor();
                if index >= 0.0 && (index as usize) < count {
                    return Some(with_index(row.item, index as usize));
                }
            }
            continue;
        }
        if inside(row.control, p.0, y) {
            return Some(row.item);
        }
        // 链接行整行可点，其它行只认控件本身的矩形。
        if matches!(row.kind, RowKind::Link) {
            return Some(row.item);
        }
    }
    None
}

fn inside(rect: Rect, x: f32, y: f32) -> bool {
    x >= rect.left() && x <= rect.right() && y >= rect.top() && y <= rect.bottom()
}

pub fn with_index(item: PrefsItem, index: usize) -> PrefsItem {
    match item {
        PrefsItem::Theme(_) => PrefsItem::Theme(index),
        PrefsItem::HotkeySlot(_) => PrefsItem::HotkeySlot(index),
        PrefsItem::Format(_) => PrefsItem::Format(index),
        PrefsItem::RecordFormat(_) => PrefsItem::RecordFormat(index),
        PrefsItem::RecordFps(_) => PrefsItem::RecordFps(index),
        PrefsItem::RecordScale(_) => PrefsItem::RecordScale(index),
        PrefsItem::ShellModel(_) => PrefsItem::ShellModel(index),
        PrefsItem::Tool(_) => PrefsItem::Tool(index),
        PrefsItem::ShadowColor(_) => PrefsItem::ShadowColor(index),
        PrefsItem::Delay(_) => PrefsItem::Delay(index),
        PrefsItem::PresetSize(_) => PrefsItem::PresetSize(index),
        PrefsItem::ShelfEdge(_) => PrefsItem::ShelfEdge(index),
        PrefsItem::ShelfKeep(_) => PrefsItem::ShelfKeep(index),
        PrefsItem::ColorSpace(_) => PrefsItem::ColorSpace(index),
        PrefsItem::ColorPreset(_) => PrefsItem::ColorPreset(index),
        PrefsItem::ToolbarDelay(_) => PrefsItem::ToolbarDelay(index),
        PrefsItem::AnnotateFont(_) => PrefsItem::AnnotateFont(index),
        PrefsItem::ShelfSize(_) => PrefsItem::ShelfSize(index),
        other => other,
    }
}

/// 每格宽度。4 档（延时截图）比 3 档窄，否则控件会压到左边的说明文字。
fn segment_width(count: usize) -> f32 {
    if count >= 8 {
        // 八种语言一格 48 pt：全长名放不下，标签用 `Lang::code` 的两三字符。
        48.0
    } else if count >= 4 {
        60.0
    } else {
        76.0
    }
}

/// 整条分段控件的宽度（含左右各 4 pt 内边距）。
fn segment_total(count: usize) -> f32 {
    count as f32 * segment_width(count) + 8.0
}

/// 每个滑杆的取值范围。新增滑杆只要在这里登记，命中、绘制、换算全都跟着走。
pub fn slider_range(item: PrefsItem) -> (u8, u8) {
    match item {
        PrefsItem::ShadowSize => (0, MAX_SHADOW),
        PrefsItem::Corner => (0, MAX_CORNER),
        PrefsItem::PinCorner => (0, MAX_PIN_CORNER),
        PrefsItem::PinAlpha => (0, 100 - MIN_PIN_ALPHA),
        _ => (MIN_QUALITY, MAX_QUALITY),
    }
}

/// 滑杆当前值。
pub fn slider_value(item: PrefsItem, settings: &Settings) -> u8 {
    match item {
        PrefsItem::ShadowSize => settings.shadow_size,
        PrefsItem::Corner => settings.corner_radius,
        PrefsItem::PinCorner => settings.pin_corner,
        PrefsItem::PinAlpha => 100 - settings.pin_alpha,
        _ => settings.quality,
    }
}

/// 滑杆的取值：按横坐标换算成该滑杆自己的区间。
pub fn slider_at(item: PrefsItem, rect: Rect, x: f32) -> u8 {
    let (min, max) = slider_range(item);
    let t = ((x - rect.left()) / rect.width()).clamp(0.0, 1.0);
    let span = f32::from(max - min);
    min + (t * span).round() as u8
}

/// 滑杆端点位置（画填充与圆点用）。
fn slider_pos(item: PrefsItem, rect: Rect, value: u8) -> f32 {
    let (min, max) = slider_range(item);
    let span = f32::from(max - min);
    if span <= 0.0 {
        return rect.left();
    }
    let t = f32::from(value.clamp(min, max) - min) / span;
    rect.left() + t * rect.width()
}

/// 这一行现在点不点得动。置灰的两条规则：
/// 1. 质量滑杆只在有损格式下有效；
/// 2. 阴影大小/颜色只在「添加阴影」打开时可调。
pub fn is_disabled(item: PrefsItem, settings: &Settings) -> bool {
    match item {
        PrefsItem::Quality => !settings.format.is_lossy(),
        PrefsItem::ShadowSize | PrefsItem::ShadowColor(_) => !settings.shadow,
        PrefsItem::ColorTemplate => !matches!(
            settings.color_preset,
            fraqon_core::color::ColorPreset::Custom
        ),
        _ => false,
    }
}

/// 绘制所需的全部状态。
#[derive(Debug)]
pub struct PrefsScene<'a> {
    pub tab: PrefsTab,
    pub settings: &'a Settings,
    pub hover: Option<PrefsItem>,
    /// 正在等用户按一个数字键的那一行。
    pub capturing: Option<PrefsItem>,
    /// 下拉控件展开的行（目前只有语言）。
    pub open: Option<PrefsItem>,
    /// 光标（逻辑坐标），用来给下拉选项做悬停高亮。
    pub pointer: Option<(f32, f32)>,
    pub theme: Theme,
    pub scale: f32,
    /// 插件页用：app 层传进来的插件清单（含启停状态）。
    pub plugins: &'a [PluginInfo],
    /// 正在等第二次确认的卸载下标（插件页）。
    pub remove_confirm: Option<usize>,
    /// 展开着命令清单的插件下标。
    pub expanded_plugin: Option<usize>,
    /// 关于页用：版本、签名、更新清单与插件统计。
    pub about: Option<&'a AboutInfo>,
    /// 检查更新行的状态（不再弹确认窗）。
    pub update: &'a UpdateInfo,
    /// 内容卡片向上滚了多远。
    pub scroll: f32,
    /// 页内提示条（快捷键冲突等），为空就不画。
    pub notice: Option<&'a str>,
}

/// 关于页的只读信息写进行的副标题位置。
fn apply_about(layout: &mut Layout, about: &AboutInfo) {
    for row in &mut layout.rows {
        row.note = match row.item {
            PrefsItem::AboutVersion => {
                Some(format!("Fraqon {} · arm64 · macOS 14+", about.version))
            }
            PrefsItem::AboutBuild => Some(format!("{} · Apple Development 签名", about.bundle_id)),
            PrefsItem::AboutFeed => Some(about.feed.clone()),
            PrefsItem::AboutPlugins => Some(format!(
                "共 {} 个 · 启用 {} 个",
                about.plugins_total, about.plugins_enabled
            )),
            _ => None,
        };
    }
}

/// 把一帧偏好界面画进 BGRA 呈现缓冲。
pub fn render(dst: &mut [u32], width: u32, height: u32, scene: &PrefsScene) {
    let w = width as usize;
    let h = height as usize;
    debug_assert_eq!(dst.len(), w * h);

    let info = ImageInfo::new(
        (width as i32, height as i32),
        ColorType::BGRA8888,
        AlphaType::Premul,
        None,
    );
    // SAFETY: `u32` 无填充、对齐高于 `u8`，按字节视图重解释安全；长度固定。
    let bytes =
        unsafe { std::slice::from_raw_parts_mut(dst.as_mut_ptr().cast::<u8>(), dst.len() * 4) };
    let Some(mut surface) = skia_safe::surfaces::wrap_pixels(&info, bytes, w * 4, None) else {
        return;
    };

    let mut layout = layout_with_update(
        scene.tab,
        scene.plugins,
        scene.expanded_plugin,
        scene.update,
    );
    if let Some(about) = scene.about {
        apply_about(&mut layout, about);
    }
    let scroll_max = max_scroll(scene.tab, scene.plugins, scene.expanded_plugin);
    let scroll = scene.scroll.clamp(0.0, scroll_max);
    let canvas = surface.canvas();
    // 同上：半透明材质下必须每帧清底，避免残影。
    canvas.clear(skia_safe::Color::TRANSPARENT);
    canvas.scale((scene.scale, scene.scale));
    let logical_w = width as f32 / scene.scale;
    let logical_h = height as f32 / scene.scale;

    // 1. 背景 + 侧栏
    fill_rect(
        canvas,
        Rect::from_wh(logical_w, logical_h),
        scene.theme.background,
        0.0,
    );
    fill_rect(
        canvas,
        Rect::from_xywh(0.0, 0.0, SIDEBAR_W, logical_h),
        scene.theme.surface,
        0.0,
    );

    // 2. 品牌 logo 与页签。深色主题换反白版，青色 Q 两个版本都保留。
    draw_brand_logo(canvas, scene.theme);
    text(
        canvas,
        fraqon_i18n::tr("偏好设置"),
        24.0,
        BRAND_BASELINE + BRAND_SUBTITLE_GAP,
        11.0,
        false,
        scene.theme.text_secondary,
    );
    for (tab, rect) in &layout.tabs {
        let selected = *tab == scene.tab;
        let hovered = scene.hover == Some(PrefsItem::Tab(*tab));
        if selected {
            fill_rect(
                canvas,
                *rect,
                scene.theme.accent.with_alpha(38),
                Radius::SM as f32,
            );
        } else if hovered {
            fill_rect(
                canvas,
                *rect,
                scene.theme.surface_raised.with_alpha(180),
                Radius::SM as f32,
            );
        }
        let color = if selected {
            scene.theme.text_primary
        } else {
            scene.theme.text_secondary
        };
        text(
            canvas,
            tab.label(),
            rect.left() + 14.0,
            rect.top() + 22.0,
            13.0,
            selected,
            color,
        );
    }

    // 3. 内容标题
    let title = scene.tab.title();
    text(
        canvas,
        title,
        CONTENT_X,
        78.0,
        20.0,
        true,
        scene.theme.text_primary,
    );
    let title_font = ui_font(20.0, true);
    let (title_w, _) = title_font.measure_str(title, None);
    let page_info = Rect::from_xywh(CONTENT_X + title_w + 8.0, 65.0, 14.0, 14.0);
    let page_info_hot = scene
        .pointer
        .map(|(px, py)| inside(page_info, px, py))
        .unwrap_or(false);
    draw_info_icon(canvas, page_info, page_info_hot, scene.theme);

    // 4. 卡片与行：固定窗高下只滚动卡片区，标题和侧栏保持不动。
    canvas.save();
    canvas.clip_rect(
        Rect::from_xywh(0.0, layout.card.top() - 1.0, logical_w, logical_h),
        None,
        true,
    );
    canvas.translate((0.0, -scroll));
    fill_rect(canvas, layout.card, scene.theme.surface, Radius::MD as f32);
    hairline_rect(
        canvas,
        layout.card,
        scene.theme.border.with_alpha(90),
        Radius::MD as f32,
    );

    for (index, row) in layout.rows.iter().enumerate() {
        if index > 0 {
            // 行间发丝线：只画在两行正中，不画到卡片边缘。
            let y = row.row.top();
            let mut paint = Paint::default();
            paint.set_anti_alias(true);
            paint.set_color(skia_color(scene.theme.border.with_alpha(160)));
            canvas.draw_line(
                (row.row.left() + 16.0, y),
                (row.row.right() - 16.0, y),
                &paint,
            );
        }
        let hovered = scene.hover == Some(row.item);
        draw_row(canvas, row, scene, hovered);
    }

    // 4.5 展开的下拉列表要压在所有行之上。
    if let Some(open) = scene.open {
        draw_select_popup(canvas, &layout, open, scene);
    }
    canvas.restore();

    // 4.54 说明提示卡：页面标题与行内 ⓘ 都只在悬停时出现，画在裁切之外，
    // 不会被卡片底边或滚动区切掉。
    if scene.open.is_none() {
        if page_info_hot {
            draw_hint_tooltip(
                canvas,
                scene.tab.hint(),
                page_info,
                scene.theme,
                logical_w,
                logical_h,
            );
        } else if let Some((hint, icon)) = hovered_row_hint(&layout, scene, scroll) {
            draw_hint_tooltip(canvas, hint, icon, scene.theme, logical_w, logical_h);
        }
    }

    // 4.55 页内提示条：冲突/失败不再只靠系统通知，当前这一页直接给一句话。
    if let Some(notice) = scene.notice {
        let font = ui_font(12.0, false);
        let max_w = (logical_w - CONTENT_X * 2.0 - 24.0).max(120.0);
        let (full_w, _) = font.measure_str(notice, None);
        let w = full_w.min(max_w) + 28.0;
        let rect = Rect::from_xywh(
            CONTENT_X + ((logical_w - CONTENT_X * 2.0) - w).max(0.0) / 2.0,
            logical_h - 52.0,
            w,
            30.0,
        );
        let red = Color::from_hex(0xD70015);
        fill_rect(canvas, rect, red, 8.0);
        text_fit(
            canvas,
            notice,
            rect.left() + 14.0,
            rect.top() + 19.0,
            12.0,
            Color::rgba(255, 255, 255, 245),
            (rect.width() - 28.0).max(60.0),
        );
    }

    // 4.6 滚动条：只在内容超出可视高度时出现。
    if scroll_max > 0.5 {
        let track_top = layout.card.top() + 2.0;
        let track_h = logical_h - track_top - 12.0;
        let track = Rect::from_xywh(logical_w - 14.0, track_top, 3.5, track_h);
        fill_rect(canvas, track, scene.theme.border.with_alpha(80), 1.75);
        let knob_h = (track_h * track_h / (track_h + scroll_max)).max(26.0);
        let knob_top = track_top + (track_h - knob_h) * (scroll / scroll_max);
        let knob = Rect::from_xywh(track.left(), knob_top, track.width(), knob_h);
        fill_rect(
            canvas,
            knob,
            scene.theme.text_secondary.with_alpha(150),
            1.75,
        );
    }
}

/// 名称后面的 ⓘ 的几何：按标签实际宽度落在后面，且不压到右侧控件。
fn hint_icon_rect(row: &Row, label_x: f32, cy: f32) -> Rect {
    let limit = if row.control.width() > 0.0 {
        row.control.left() - 8.0
    } else {
        row.value_right
    };
    let available = (limit - label_x - 6.0 - 20.0).max(24.0);
    let font = ui_font(13.0, false);
    let (label_w, _) = font.measure_str(&row.label, None);
    let label_w = label_w.min(available);
    Rect::from_xywh(label_x + label_w + 6.0, cy - 7.0, 14.0, 14.0)
}

fn hovered_row_hint<'a>(
    layout: &'a Layout,
    scene: &PrefsScene,
    scroll: f32,
) -> Option<(&'a str, Rect)> {
    let (px, py) = scene.pointer?;
    for row in &layout.rows {
        let hint = row.hint?;
        if hint.is_empty() {
            continue;
        }
        let label_x = if matches!(row.kind, RowKind::KeyChip { .. }) {
            row.row.left() + 46.0
        } else {
            row.row.left() + 18.0
        };
        let cy = row.row.top() + row.h / 2.0;
        let icon = hint_icon_rect(row, label_x, cy);
        let visible = Rect::from_xywh(
            icon.left(),
            icon.top() - scroll,
            icon.width(),
            icon.height(),
        );
        if inside(visible, px, py) {
            return Some((hint, visible));
        }
    }
    None
}

fn draw_info_icon(canvas: &Canvas, rect: Rect, active: bool, theme: Theme) {
    let c = (
        rect.left() + rect.width() / 2.0,
        rect.top() + rect.height() / 2.0,
    );
    let color = if active {
        theme.accent
    } else {
        theme.text_secondary.with_alpha(165)
    };
    let mut ring = Paint::default();
    ring.set_anti_alias(true);
    ring.set_style(PaintStyle::Stroke);
    ring.set_stroke_width(1.0);
    ring.set_color(skia_color(color));
    canvas.draw_circle(c, 6.0, &ring);
    let font = ui_font(8.5, true);
    let paint = text_paint(color);
    let (w, _) = font.measure_str("i", Some(&paint));
    canvas.draw_str("i", (c.0 - w / 2.0, c.1 + 3.2), &font, &paint);
}

fn draw_hint_tooltip(
    canvas: &Canvas,
    text_value: &str,
    anchor: Rect,
    theme: Theme,
    logical_w: f32,
    logical_h: f32,
) {
    let font = ui_font(11.5, false);
    let paint = text_paint(theme.text_primary);
    let max_text_w = 250.0;
    let mut lines = Vec::new();
    let mut line = String::new();
    for ch in text_value.chars() {
        let candidate = format!("{line}{ch}");
        if !line.is_empty() && font.measure_str(&candidate, Some(&paint)).0 > max_text_w {
            lines.push(std::mem::take(&mut line));
        }
        line.push(ch);
    }
    if !line.is_empty() {
        lines.push(line);
    }
    let text_w = lines
        .iter()
        .map(|l| font.measure_str(l, Some(&paint)).0)
        .fold(0.0_f32, f32::max);
    let w = (text_w + 20.0).min(max_text_w + 20.0);
    let h = lines.len() as f32 * 16.0 + 12.0;
    let mut x = anchor.left() + anchor.width() / 2.0 - w / 2.0;
    x = x.clamp(8.0, (logical_w - w - 8.0).max(8.0));
    let below_y = anchor.bottom() + 6.0;
    let y = if below_y + h <= logical_h - 8.0 {
        below_y
    } else {
        (anchor.top() - h - 6.0).max(8.0)
    };
    let rect = Rect::from_xywh(x, y, w, h);
    fill_rect(
        canvas,
        rect,
        theme.surface_raised.with_alpha(248),
        Radius::SM as f32,
    );
    hairline_rect(
        canvas,
        rect,
        theme.border.with_alpha(190),
        Radius::SM as f32,
    );
    for (i, l) in lines.iter().enumerate() {
        canvas.draw_str(
            l,
            (rect.left() + 10.0, rect.top() + 18.0 + i as f32 * 16.0),
            &font,
            &paint,
        );
    }
}

/// 检查更新行：标题在上，状态在下一行；有按钮时贴右上，下载时下面走进度条。
fn draw_update_row(canvas: &Canvas, row: &Row, scene: &PrefsScene) {
    let theme = scene.theme;
    let update = scene.update;
    let label_x = row.row.left() + 18.0;
    let right = row.row.right() - 16.0;

    text_fit(
        canvas,
        &row.label,
        label_x,
        row.row.top() + 25.0,
        13.0,
        theme.text_primary,
        (right - label_x).max(60.0),
    );

    let status = update.status_text();
    let status_color = match update.state {
        UpdateState::Available => theme.accent,
        UpdateState::Failed => Color::from_hex(0xD70015),
        UpdateState::Latest => Color::from_hex(0x1D8A3A),
        _ => theme.text_secondary,
    };
    text_fit(
        canvas,
        &status,
        label_x,
        row.row.top() + 45.0,
        11.0,
        status_color,
        (right - label_x).max(60.0),
    );

    if update.shows_progress() {
        let track = Rect::from_ltrb(label_x, row.row.top() + 56.0, right, row.row.top() + 61.0);
        fill_rect(canvas, track, theme.border.with_alpha(140), 2.5);
        let pct = update.progress.clamp(0.0, 100.0) / 100.0;
        if pct > 0.0 {
            let filled = Rect::from_ltrb(
                track.left(),
                track.top(),
                track.left() + track.width() * pct,
                track.bottom(),
            );
            fill_rect(canvas, filled, theme.accent, 2.5);
        }
    }

    if let Some(label) = update.primary_label() {
        let active = scene
            .pointer
            .map(|(px, py)| inside(row.control, px, py))
            .unwrap_or(false);
        draw_primary_button(canvas, row.control, label, active, theme);
    }
    if let Some((skip, _)) = row.extra {
        let active = scene
            .pointer
            .map(|(px, py)| inside(skip, px, py))
            .unwrap_or(false);
        draw_button(canvas, skip, fraqon_i18n::tr("跳过"), active, theme);
    }
}

fn draw_effects_preview(canvas: &Canvas, row: &Row, settings: &Settings, theme: Theme) {
    // 这张预览不追求像素级还原成品，而是把「当前这几档参数组合起来是什么感觉」
    // 直给：壳/阴影/圆角/材质都按设置缩放成缩略图。所有参数变化都走同一条重绘链路。
    let stage = row.control;
    let body = fraqon_config::ShellModel::ALL
        .iter()
        .copied()
        .find(|m| *m == settings.shell_model)
        .unwrap_or(fraqon_config::ShellModel::Auto);
    let resolved = body.resolve(16, 10);
    let shell_on = body != fraqon_config::ShellModel::Auto;

    // 预览区跟随当前主题：浅色下是一块浅灰画布，深色下才用深色舞台。
    // 之前写死深色，在浅色设置页里像贴了一张黑胶带。
    let dark = theme.background.r < 128;
    let stage_bg = if dark {
        skia_safe::Color::from_argb(255, 28, 32, 40)
    } else {
        skia_safe::Color::from_argb(255, 244, 246, 250)
    };
    let mut paint = Paint::default();
    paint.set_anti_alias(true);
    paint.set_color(stage_bg);
    canvas.draw_round_rect(stage, 12.0, 12.0, &paint);

    // 浅色下一道内描边界定画布，深色下用一条极淡的顶部高光。
    let shine = Rect::from_xywh(
        stage.left() + 1.0,
        stage.top() + 1.0,
        stage.width() - 2.0,
        54.0,
    );
    if dark {
        paint.set_color(skia_safe::Color::from_argb(18, 255, 255, 255));
        canvas.draw_round_rect(shine, 11.0, 11.0, &paint);
    } else {
        paint.set_style(PaintStyle::Stroke);
        paint.set_stroke_width(1.0);
        paint.set_color(skia_color(theme.border.with_alpha(150)));
        canvas.draw_round_rect(stage, 12.0, 12.0, &paint);
        paint.set_style(PaintStyle::Fill);
    }

    let title_color = if dark {
        Color::rgba(244, 246, 250, 255)
    } else {
        theme.text_primary
    };
    text(
        canvas,
        fraqon_i18n::tr("成品预览"),
        stage.left() + 18.0,
        stage.top() + 25.0,
        12.0,
        true,
        title_color,
    );

    // 画布内部的安全区：上下留标题与参数摘要，左右留阴影余量。
    let content = Rect::from_ltrb(
        stage.left() + 30.0,
        stage.top() + 58.0,
        stage.right() - 30.0,
        stage.bottom() - 46.0,
    );
    let aspect = resolved.aspect().unwrap_or(1.6).max(0.2);
    // 机身和投影都算进占位里，按外壳而不是屏幕来缩，避免壳或阴影探出画布。
    let shell_pad = if shell_on { 16.0 } else { 0.0 };
    let shadow_pad = if settings.shadow {
        (settings.shadow_size as f32 * 0.26 + 8.0).min(26.0)
    } else {
        0.0
    };
    let max_w = (stage.width() * 0.54)
        .min((content.width() - shell_pad * 2.0 - shadow_pad * 2.0).max(40.0));
    let max_h = (content.height() - shell_pad * 2.0 - shadow_pad * 2.0).max(40.0);
    let mut sw = max_w;
    let mut sh = sw / aspect;
    if sh > max_h {
        sh = max_h;
        sw = sh * aspect;
    }
    let cx = content.center_x();
    let cy = content.center_y();
    let screen = Rect::from_xywh(cx - sw / 2.0, cy - sh / 2.0, sw, sh);

    // 所有预览笔触裁在画布圆角内，阴影或机身即使贴边也不会漏到卡片外面。
    canvas.save();
    canvas.clip_rrect(
        RRect::new_rect_xy(stage, 12.0, 12.0),
        skia_safe::ClipOp::Intersect,
        true,
    );

    // 阴影：用几层递进圆角矩形近似 blur，参数越大越散。
    if settings.shadow {
        let base = settings.shadow_size as f32 * 0.16 + 2.0;
        let rgb = settings.shadow_color.rgb();
        for layer in 0..4 {
            let grow = base * (0.45 + layer as f32 * 0.34);
            let alpha = (36 - layer * 7).max(10) as u8;
            paint.set_color(skia_safe::Color::from_argb(alpha, rgb.0, rgb.1, rgb.2));
            let r = screen.left() - grow;
            let t = screen.top() + 2.0 + grow * 0.45;
            let w = screen.width() + grow * 2.0;
            let h = screen.height() + grow * 2.0;
            canvas.draw_round_rect(
                Rect::from_xywh(r, t, w, h),
                12.0 + grow * 0.4,
                12.0 + grow * 0.4,
                &paint,
            );
        }
    }

    // 带壳：先画机身，再把屏幕内容压上去。
    if shell_on {
        let pad = (screen.width() * 0.022).clamp(6.0, 12.0);
        let body_rect = Rect::from_xywh(
            screen.left() - pad,
            screen.top() - pad * 0.8,
            screen.width() + pad * 2.0,
            screen.height() + pad * 1.7,
        );
        let phone = matches!(
            resolved,
            fraqon_config::ShellModel::IPhone15Pro
                | fraqon_config::ShellModel::IPhone16ProMax
                | fraqon_config::ShellModel::IPhone17ProMax
                | fraqon_config::ShellModel::IPadPro11
                | fraqon_config::ShellModel::IPadPro13
        );
        paint.set_color(if phone {
            skia_safe::Color::from_argb(255, 42, 44, 48)
        } else {
            skia_safe::Color::from_argb(255, 208, 212, 218)
        });
        canvas.draw_round_rect(body_rect, 13.0, 13.0, &paint);
        paint.set_color(skia_safe::Color::from_argb(255, 8, 9, 11));
        let bezel = Rect::from_xywh(
            body_rect.left() + pad * 0.65,
            body_rect.top() + pad * 0.65,
            body_rect.width() - pad * 1.3,
            body_rect.height() - pad * 1.3,
        );
        canvas.draw_round_rect(bezel, 9.0, 9.0, &paint);

        // 笔记本刘海 / 手机灵动岛。
        let notch_w = if phone {
            body_rect.width() * 0.26
        } else {
            body_rect.width() * 0.13
        };
        let notch_h = (body_rect.height() * 0.026).clamp(4.0, 7.0);
        paint.set_color(skia_safe::Color::from_argb(255, 5, 6, 8));
        canvas.draw_round_rect(
            Rect::from_xywh(
                body_rect.left() + (body_rect.width() - notch_w) / 2.0,
                bezel.top(),
                notch_w,
                notch_h,
            ),
            4.0,
            4.0,
            &paint,
        );
    }

    // 屏幕里的截图内容：浅色卡片 + 标题栏圆点 + 几行占位文字。
    let radius = (settings.corner_radius as f32 * 0.42).clamp(0.0, 18.0);
    let paper = if settings.material {
        skia_safe::Color::from_argb(246, 252, 253, 255)
    } else {
        skia_safe::Color::from_argb(255, 255, 255, 255)
    };
    paint.set_color(paper);
    canvas.draw_round_rect(screen, radius, radius, &paint);
    if !dark {
        paint.set_style(PaintStyle::Stroke);
        paint.set_stroke_width(1.0);
        paint.set_color(skia_color(theme.border.with_alpha(120)));
        canvas.draw_round_rect(screen, radius, radius, &paint);
        paint.set_style(PaintStyle::Fill);
    }

    let bar_h = (screen.height() * 0.12).clamp(9.0, 18.0);
    paint.set_color(skia_safe::Color::from_argb(255, 238, 240, 245));
    canvas.draw_rect(
        Rect::from_xywh(screen.left(), screen.top(), screen.width(), bar_h),
        &paint,
    );
    let dot_r = (bar_h * 0.20).max(1.4);
    for (index, color) in [(255, 96, 92), (255, 190, 70), (70, 190, 100)]
        .into_iter()
        .enumerate()
    {
        paint.set_color(skia_safe::Color::from_argb(255, color.0, color.1, color.2));
        canvas.draw_circle(
            (
                screen.left() + 8.0 + index as f32 * dot_r * 3.6,
                screen.top() + bar_h * 0.5,
            ),
            dot_r,
            &paint,
        );
    }

    // 内容骨架：左侧一条强调色竖条，右侧标题和段落线。
    let content_x = screen.left() + screen.width() * 0.12;
    let content_w = screen.width() * 0.76;
    let top = screen.top() + bar_h + screen.height() * 0.10;
    paint.set_color(skia_safe::Color::from_argb(255, 0, 113, 227));
    canvas.draw_round_rect(
        Rect::from_xywh(
            content_x,
            top,
            (content_w * 0.08).max(3.0),
            (screen.height() * 0.10).max(4.0),
        ),
        2.0,
        2.0,
        &paint,
    );
    paint.set_color(skia_safe::Color::from_argb(255, 210, 214, 222));
    for line in 0..4 {
        let y = top + line as f32 * (screen.height() * 0.095);
        let w = content_w
            * if line == 0 {
                0.44
            } else {
                0.68 - line as f32 * 0.04
            };
        canvas.draw_round_rect(Rect::from_xywh(content_x, y, w, 2.0), 1.0, 1.0, &paint);
    }
    // 右下角一小块渐变色的示意图，不要让预览看起来像纯文字稿。
    paint.set_color(skia_safe::Color::from_argb(255, 225, 234, 247));
    canvas.draw_round_rect(
        Rect::from_xywh(
            content_x + content_w * 0.58,
            top + screen.height() * 0.24,
            content_w * 0.26,
            screen.height() * 0.18,
        ),
        3.0,
        3.0,
        &paint,
    );

    // 底部参数摘要。
    let caption = if shell_on {
        format!(
            "{}  ·  阴影 {} pt  ·  圆角 {} pt{}",
            resolved.label(),
            settings.shadow_size,
            settings.corner_radius,
            if settings.material {
                "  ·  毛玻璃"
            } else {
                ""
            }
        )
    } else {
        format!(
            "无壳  ·  阴影 {} pt  ·  圆角 {} pt{}",
            settings.shadow_size,
            settings.corner_radius,
            if settings.material {
                "  ·  毛玻璃"
            } else {
                ""
            }
        )
    };
    text_fit(
        canvas,
        &caption,
        stage.left() + 18.0,
        stage.bottom() - 16.0,
        11.0,
        Color::rgba(190, 198, 210, 230),
        stage.width() - 72.0,
    );

    // 右上角显示当前是否是自动匹配。
    let mode = if body == fraqon_config::ShellModel::Auto {
        fraqon_i18n::tr("自动匹配")
    } else {
        fraqon_i18n::tr("指定机型")
    };
    text(
        canvas,
        mode,
        stage.right() - 18.0 - ui_font(10.5, false).measure_str(mode, None).0,
        stage.top() + 25.0,
        10.5,
        false,
        if dark {
            Color::rgba(190, 198, 210, 210)
        } else {
            theme.text_secondary
        },
    );
    canvas.restore();
}

fn draw_row(canvas: &Canvas, row: &Row, scene: &PrefsScene, hovered: bool) {
    let theme = scene.theme;
    if matches!(row.kind, RowKind::Update) {
        draw_update_row(canvas, row, scene);
        return;
    }
    if matches!(row.kind, RowKind::Preview) {
        draw_effects_preview(canvas, row, scene.settings, theme);
        return;
    }
    let settings = scene.settings;
    let cy = row.row.top() + row.h / 2.0;
    // 快捷键表整列缩进一致，没图标的行（完成/取消）也对齐在同一条线上。
    let label_x = if matches!(row.kind, RowKind::KeyChip { .. }) {
        row.row.left() + 46.0
    } else {
        row.row.left() + 18.0
    };

    // 置灰：整体降透明度，暗示「现在不生效」。
    let disabled = is_disabled(row.item, settings);
    if disabled {
        let _ = canvas.save_layer_alpha(None, 110);
    }

    if let Some(button) = row.glyph {
        draw_button_glyph(
            canvas,
            button,
            Rect::from_xywh(row.row.left() + 16.0, cy - 9.0, 18.0, 18.0),
            theme.text_primary,
            theme,
        );
    }
    if let Some(note) = &row.note {
        let hint_right = row
            .extra
            .map_or(row.value_right, |(rect, _)| rect.left() - 8.0);
        text_fit(
            canvas,
            note,
            row.row.left() + 18.0,
            if matches!(row.kind, RowKind::Label) {
                cy + 20.0
            } else {
                cy + 17.0
            },
            10.5,
            theme.text_secondary,
            (hint_right - row.row.left() - 18.0).max(40.0),
        );
    }
    match row.hint {
        Some(hint) if !hint.is_empty() => {
            // 说明文字不再常驻占一行：名称后面跟一个 ⓘ，移入才展开提示卡。
            let icon = hint_icon_rect(row, label_x, cy);
            text_fit(
                canvas,
                &row.label,
                label_x,
                cy + 4.5,
                13.0,
                theme.text_primary,
                (icon.left() - label_x - 6.0).max(24.0),
            );
            let active = scene
                .pointer
                .map(|(px, py)| inside(icon, px, py))
                .unwrap_or(false);
            draw_info_icon(canvas, icon, active, theme);
        }
        Some(_) => {
            // 插件行：hint 留空，名称下面那行 note 仍在（描述 + 命令条数）。
            text_fit(
                canvas,
                &row.label,
                label_x,
                cy - 5.0,
                13.0,
                theme.text_primary,
                (row.value_right - label_x - 6.0).max(24.0),
            );
        }
        None => {
            // 保存位置行的路径文字从 left + 96 起，标签最远只能到那儿再让 8pt。
            let limit = if matches!(row.kind, RowKind::Path) {
                row.control.left() - 12.0
            } else {
                row.value_right
            };
            text_fit(
                canvas,
                &row.label,
                label_x,
                if matches!(row.kind, RowKind::Label) {
                    cy - 5.5
                } else {
                    cy + 4.5
                },
                13.0,
                theme.text_primary,
                (limit - label_x - 6.0).max(24.0),
            );
        }
    }

    match row.kind {
        RowKind::Toggle => {
            let on = toggle_value(row.item, settings, scene.plugins);
            draw_toggle(canvas, row.control, on, hovered, theme);
        }
        RowKind::Segment { count } => {
            let selected = segment_value(row.item, settings);
            draw_segments(canvas, row, count, selected, theme);
        }
        RowKind::Select { count } => {
            let selected = segment_value(row.item, settings).min(count.saturating_sub(1));
            draw_select(
                canvas,
                row,
                selected,
                theme,
                hovered || scene.open == Some(row.item),
            );
        }
        RowKind::Button => {
            if matches!(row.item, PrefsItem::CheckUpdate) {
                // 手动检查更新是动作，不是只读信息；画成实心按钮，别让这一行只剩标题。
                draw_primary_button(
                    canvas,
                    row.control,
                    fraqon_i18n::tr("立即检查"),
                    hovered,
                    theme,
                );
            } else {
                // 版本/许可这类行是只读的：右侧画成纯文字，不做按钮外观。
                // 标签已经是当前语言，比较也得比译名，否则切语言后这里会画成空。
                let value = if row.label == fraqon_i18n::tr("版本") {
                    concat!("v", env!("CARGO_PKG_VERSION"))
                } else if row.label == fraqon_i18n::tr("许可") {
                    "MIT"
                } else {
                    ""
                };
                text_right(
                    canvas,
                    value,
                    row.control.right(),
                    cy + 4.5,
                    12.0,
                    theme.text_secondary,
                );
            }
        }
        RowKind::Link => {
            let url_label = "GitHub ↗";
            let hover_color = if hovered {
                theme.accent.with_alpha(220)
            } else {
                theme.text_secondary
            };
            text_right(
                canvas,
                url_label,
                row.control.right(),
                cy + 4.5,
                12.0,
                hover_color,
            );
        }
        RowKind::Path => {
            let dir = settings.target_dir();
            // 路径文字跟着标签实际宽度走：德/法语的标签比中文长，固定 96 会撞上。
            let label_w = ui_font(13.0, false).measure_str(&row.label, None).0;
            let path_x = (row.row.left() + 18.0 + label_w + 16.0).max(row.row.left() + 96.0);
            let shown = elide_middle(
                &dir.display().to_string(),
                (row.control.left() - path_x - 8.0).max(40.0),
                11.0,
            );
            text(
                canvas,
                &shown,
                path_x,
                cy + 4.0,
                11.0,
                false,
                theme.text_secondary,
            );
            draw_button(
                canvas,
                row.control,
                fraqon_i18n::tr("更改…"),
                hovered,
                theme,
            );
        }
        RowKind::Action => {
            if matches!(row.item, PrefsItem::ColorTemplate) {
                // 模板行：按钮左边显示当前模板，省得用户点开才知道里面是什么。
                let label_w = ui_font(13.0, false).measure_str(&row.label, None).0;
                let text_x = (row.row.left() + 18.0 + label_w + 16.0).max(row.row.left() + 96.0);
                let shown = elide_middle(
                    &settings.color_template,
                    (row.control.left() - text_x - 8.0).max(40.0),
                    11.0,
                );
                text(
                    canvas,
                    &shown,
                    text_x,
                    cy + 4.0,
                    11.0,
                    false,
                    theme.text_secondary,
                );
            }
            // 紧凑行里的按钮：描边胶囊，文字居中。
            let mut paint = Paint::default();
            paint.set_anti_alias(true);
            paint.set_color(skia_color(theme.surface_raised));
            canvas.draw_round_rect(row.control, 6.0, 6.0, &paint);
            paint.set_style(PaintStyle::Stroke);
            paint.set_stroke_width(1.0);
            paint.set_color(skia_color(if hovered {
                theme.accent
            } else {
                theme.border
            }));
            canvas.draw_round_rect(row.control, 6.0, 6.0, &paint);
            let label = match row.item {
                PrefsItem::ClipExclude => fraqon_i18n::t(fraqon_i18n::Key::ClipPickShort),
                PrefsItem::OpenPluginsDir => fraqon_i18n::tr("打开"),
                PrefsItem::ColorTemplate => fraqon_i18n::tr("编辑…"),
                PrefsItem::ResetToolbarPos => fraqon_i18n::tr("重置"),
                _ => fraqon_i18n::tr("恢复默认"),
            };
            let font = ui_font(12.5, false);
            let (w, _) = font.measure_str(label, None);
            text(
                canvas,
                label,
                row.control.right() - row.control.width() / 2.0 - w / 2.0,
                cy + 4.5,
                12.5,
                false,
                theme.text_primary,
            );
        }
        RowKind::KeyChip { editable } => {
            let capturing = scene.capturing == Some(row.item);
            let key = chip_text(row.item, settings);
            draw_key_chip(
                canvas,
                row.control,
                &key,
                editable,
                capturing,
                hovered,
                theme,
            );
        }
        RowKind::Label => {}
        // 检查更新在 `draw_update_row` 里已经整行画完并提前返回。
        RowKind::Update => {}
        RowKind::Preview => {}
        RowKind::Slider => {
            let value = slider_value(row.item, settings);
            let suffix = match row.item {
                PrefsItem::Quality => "",
                PrefsItem::PinAlpha => " %",
                _ => " pt",
            };
            draw_slider(canvas, row, value, suffix, theme, hovered);
        }
    }

    if let Some((rect, item)) = row.extra {
        let confirming = match item {
            PrefsItem::PluginRemove(index) => scene.remove_confirm == Some(index),
            _ => false,
        };
        let hotkey_label = match item {
            PrefsItem::PluginHotkey(plugin, command) => {
                if scene.capturing == Some(item) {
                    Some(fraqon_i18n::tr("按键…").to_owned())
                } else {
                    Some(
                        scene
                            .plugins
                            .get(plugin)
                            .and_then(|info| info.hotkeys.get(command))
                            .filter(|combo| !combo.is_empty())
                            .cloned()
                            .unwrap_or_else(|| fraqon_i18n::tr("设键").to_owned()),
                    )
                }
            }
            _ => None,
        };
        let mut paint = Paint::default();
        paint.set_anti_alias(true);
        paint.set_color(skia_color(theme.background));
        canvas.draw_round_rect(rect, 6.0, 6.0, &paint);
        paint.set_style(PaintStyle::Stroke);
        paint.set_stroke_width(1.0);
        paint.set_color(skia_color(if confirming {
            theme.accent
        } else {
            theme.border
        }));
        canvas.draw_round_rect(rect, 6.0, 6.0, &paint);
        let label = if confirming {
            fraqon_i18n::tr("确认").to_owned()
        } else if let Some(label) = hotkey_label {
            label
        } else {
            fraqon_i18n::tr("卸载").to_owned()
        };
        let font = ui_font(11.5, false);
        let (w, _) = font.measure_str(&label, None);
        text(
            canvas,
            &label,
            rect.right() - rect.width() / 2.0 - w / 2.0,
            rect.top() + rect.height() / 2.0 + 4.0,
            11.5,
            false,
            if confirming {
                theme.accent
            } else {
                theme.text_secondary
            },
        );
    }

    if disabled {
        canvas.restore();
    }
}

fn toggle_value(item: PrefsItem, settings: &Settings, plugins: &[PluginInfo]) -> bool {
    match item {
        PrefsItem::Launch => settings.launch_at_login,
        PrefsItem::CopyAfter => settings.copy_after_capture,
        PrefsItem::Snap => settings.snap_windows,
        PrefsItem::Magnifier => settings.magnifier,
        PrefsItem::Crosshair => settings.crosshair,
        PrefsItem::CaptureCursor => settings.capture_cursor,
        PrefsItem::RecordMic => settings.record_mic,
        PrefsItem::RecordCamera => settings.record_camera,
        PrefsItem::RecordClicks => settings.record_clicks,
        PrefsItem::RecordSystemAudio => settings.record_system_audio,
        PrefsItem::ColorIncludeName => settings.color_include_name,
        PrefsItem::OcrJoinLines => settings.ocr_join_lines,
        PrefsItem::OcrTidyPunct => settings.ocr_tidy_punct,
        PrefsItem::OcrQr => settings.ocr_qr,
        PrefsItem::Sound => settings.sound,
        PrefsItem::Shadow => settings.shadow,
        PrefsItem::Material => settings.material,
        PrefsItem::AutoCollect => settings.auto_collect,
        PrefsItem::DesktopCollect => settings.collect_desktop,
        PrefsItem::ClipText => settings.clip_text,
        PrefsItem::ClipImage => settings.clip_image,
        PrefsItem::ClipKeep(_) => false,
        PrefsItem::AutoSave => settings.auto_save,
        PrefsItem::PluginToggle(index) => plugins.get(index).is_some_and(|p| p.enabled),
        _ => false,
    }
}

fn segment_value(item: PrefsItem, settings: &Settings) -> usize {
    let pick = |found: Option<usize>| found.unwrap_or(0);
    match item {
        PrefsItem::Theme(_) => pick(ThemeMode::ALL.iter().position(|t| *t == settings.theme)),
        PrefsItem::Lang(_) => pick(Lang::ALL.iter().position(|l| *l == settings.lang)),
        PrefsItem::Format(_) => pick(SaveFormat::ALL.iter().position(|f| *f == settings.format)),
        PrefsItem::ToolbarDelay(_) => pick(
            fraqon_config::TOOLBAR_DELAYS
                .iter()
                .position(|ms| *ms == settings.toolbar_delay_ms),
        ),
        PrefsItem::RecordFormat(_) => pick(
            fraqon_config::RecordFormat::ALL
                .iter()
                .position(|f| *f == settings.record_format),
        ),
        PrefsItem::RecordFps(_) => pick(
            fraqon_config::RECORD_FPS
                .iter()
                .position(|f| *f == settings.record_fps),
        ),
        PrefsItem::ShellModel(_) => pick(
            fraqon_config::ShellModel::ALL
                .iter()
                .position(|m| *m == settings.shell_model),
        ),
        PrefsItem::TranslateTarget(_) => pick(
            fraqon_config::TranslateLang::ALL
                .iter()
                .position(|l| *l == settings.translate_target),
        ),
        PrefsItem::ColorSpace(_) => pick(
            fraqon_core::color::ColorSpace::ALL
                .iter()
                .position(|space| *space == settings.color_space),
        ),
        PrefsItem::ColorPreset(_) => pick(
            fraqon_core::color::ColorPreset::ALL
                .iter()
                .position(|preset| *preset == settings.color_preset),
        ),
        PrefsItem::RecordScale(_) => pick(
            fraqon_config::RECORD_SCALES
                .iter()
                .position(|s| *s == settings.record_scale),
        ),
        PrefsItem::Tool(_) => pick(
            DefaultTool::ALL
                .iter()
                .position(|t| *t == settings.default_tool),
        ),
        PrefsItem::AnnotateFont(_) => pick(
            fraqon_core::annotate::TextFont::ALL
                .iter()
                .position(|f| *f == settings.text_font),
        ),
        PrefsItem::ShadowColor(_) => pick(
            ShadowColor::ALL
                .iter()
                .position(|c| *c == settings.shadow_color),
        ),
        PrefsItem::Delay(_) => pick(
            fraqon_config::CAPTURE_DELAYS
                .iter()
                .position(|d| *d == settings.capture_delay),
        ),
        PrefsItem::PresetSize(_) => pick(Some(usize::from(settings.preset_size))),
        PrefsItem::ShelfEdge(_) => pick(Some(usize::from(!settings.shelf_edge))),
        PrefsItem::ClipKeep(_) => pick(
            fraqon_config::CLIP_KEEP_OPTIONS
                .iter()
                .position(|hours| *hours == settings.clip_keep_hours),
        ),
        PrefsItem::ShelfKeep(_) => pick(match settings.shelf_keep {
            12 => Some(1),
            16 => Some(2),
            _ => Some(0),
        }),
        PrefsItem::ShelfSize(_) => pick(
            fraqon_config::ShelfSize::ALL
                .iter()
                .position(|s| *s == settings.shelf_size),
        ),
        _ => 0,
    }
}

fn segment_labels(item: PrefsItem) -> Vec<&'static str> {
    match item {
        PrefsItem::Theme(_) => ThemeMode::ALL
            .iter()
            .map(|mode| match mode {
                ThemeMode::Auto => fraqon_i18n::t(fraqon_i18n::Key::SetThemeAuto),
                ThemeMode::Light => fraqon_i18n::t(fraqon_i18n::Key::SetThemeLight),
                ThemeMode::Dark => fraqon_i18n::t(fraqon_i18n::Key::SetThemeDark),
            })
            .collect(),
        PrefsItem::Lang(_) => Lang::ALL.iter().map(|l| l.code()).collect(),
        PrefsItem::Format(_) => SaveFormat::ALL.iter().map(|f| f.label()).collect(),
        PrefsItem::ToolbarDelay(_) => ["关闭", "0.2 秒", "0.5 秒", "1 秒"]
            .iter()
            .map(|label| fraqon_i18n::tr(*label))
            .collect(),
        PrefsItem::RecordFormat(_) => fraqon_config::RecordFormat::ALL
            .iter()
            .map(|f| f.label())
            .collect(),
        PrefsItem::RecordFps(_) => fraqon_config::RECORD_FPS
            .iter()
            .map(|f| match f {
                15 => "15",
                60 => "60",
                _ => "30",
            })
            .collect(),
        PrefsItem::ShellModel(_) => fraqon_config::ShellModel::ALL
            .iter()
            .map(|m| m.label())
            .collect(),
        PrefsItem::TranslateTarget(_) => fraqon_config::TranslateLang::ALL
            .iter()
            .map(|l| fraqon_i18n::tr(l.label()))
            .collect(),
        PrefsItem::ColorSpace(_) => fraqon_core::color::ColorSpace::ALL
            .iter()
            .map(|space| fraqon_i18n::tr(space.label()))
            .collect(),
        PrefsItem::ColorPreset(_) => fraqon_core::color::ColorPreset::ALL
            .iter()
            .map(|preset| fraqon_i18n::tr(preset.label()))
            .collect(),
        PrefsItem::RecordScale(_) => fraqon_config::RECORD_SCALES
            .iter()
            .map(|s| match s {
                75 => "75%",
                50 => "50%",
                _ => "100%",
            })
            .collect(),
        PrefsItem::Tool(_) => DefaultTool::ALL
            .iter()
            .map(|t| fraqon_i18n::tr(t.label()))
            .collect(),
        PrefsItem::AnnotateFont(_) => fraqon_core::annotate::TextFont::ALL
            .iter()
            .map(|f| fraqon_i18n::tr(f.label()))
            .collect(),
        PrefsItem::ShadowColor(_) => ShadowColor::ALL
            .iter()
            .map(|c| fraqon_i18n::tr(c.label()))
            .collect(),
        PrefsItem::ClipKeep(_) => fraqon_config::CLIP_KEEP_OPTIONS
            .iter()
            .map(|hours| match hours {
                1 => fraqon_i18n::tr("1小时"),
                8 => fraqon_i18n::tr("8小时"),
                24 => fraqon_i18n::tr("1天"),
                72 => fraqon_i18n::tr("3天"),
                _ => fraqon_i18n::tr("7天"),
            })
            .collect(),
        PrefsItem::ShelfEdge(_) => vec![
            fraqon_i18n::tr("指针停在菜单栏时"),
            fraqon_i18n::tr("只按快捷键"),
        ],
        PrefsItem::ShelfKeep(_) => vec!["8", "12", "16"],
        PrefsItem::ShelfSize(_) => fraqon_config::ShelfSize::ALL
            .iter()
            .map(|size| match size {
                fraqon_config::ShelfSize::Small => fraqon_i18n::tr("小"),
                fraqon_config::ShelfSize::Medium => fraqon_i18n::tr("中"),
                fraqon_config::ShelfSize::Large => fraqon_i18n::tr("大"),
            })
            .collect(),
        PrefsItem::Delay(_) => fraqon_config::CAPTURE_DELAYS
            .iter()
            .map(|d| {
                // 文案是 String，这里借出去需要 'static，所以只在 0 与非 0 两档上
                // 用预制常量，避免为 4 个档位搞一次泄漏。
                match d {
                    0 => fraqon_i18n::tr("关闭"),
                    3 => fraqon_i18n::tr("3 秒"),
                    5 => fraqon_i18n::tr("5 秒"),
                    _ => fraqon_i18n::tr("10 秒"),
                }
            })
            .collect(),
        PrefsItem::PresetSize(_) => ["400×300", "480×360", "600×450", "800×600"]
            .into_iter()
            .collect(),
        _ => Vec::new(),
    }
}

fn draw_toggle(canvas: &Canvas, rect: Rect, on: bool, hovered: bool, theme: Theme) {
    let radius = rect.height() / 2.0;
    let track = if on {
        theme.accent
    } else {
        theme.border.with_alpha(if hovered { 230 } else { 190 })
    };
    fill_rect(canvas, rect, track, radius);
    let d = rect.height() - 4.0;
    let cx = if on {
        rect.right() - 2.0 - d / 2.0
    } else {
        rect.left() + 2.0 + d / 2.0
    };
    let mut paint = Paint::default();
    paint.set_anti_alias(true);
    paint.set_color(skia_color(Color::rgb(255, 255, 255)));
    canvas.draw_circle((cx, rect.top() + rect.height() / 2.0), d / 2.0, &paint);
}

/// 下拉控件里显示的值文案。目前只有语言与主题用到。
fn select_label(item: PrefsItem, index: usize) -> &'static str {
    // 语言下拉显示语言自称（「日本語」「Français」），其它选项沿用分段控件那套文案。
    if matches!(item, PrefsItem::Lang(_))
        && let Some(lang) = Lang::ALL.get(index)
    {
        return lang.label();
    }
    segment_labels(item).get(index).copied().unwrap_or("")
}

/// 一行下拉控件：当前值 + 右侧小箭头。
fn draw_select(canvas: &Canvas, row: &Row, selected: usize, theme: Theme, active: bool) {
    let rect = row.control;
    fill_rect(
        canvas,
        rect,
        theme.surface_raised.with_alpha(210),
        Radius::SM as f32,
    );
    hairline_rect(
        canvas,
        rect,
        if active {
            theme.accent.with_alpha(200)
        } else {
            theme.border.with_alpha(120)
        },
        Radius::SM as f32,
    );
    let label = select_label(row.item, selected);
    text_fit(
        canvas,
        label,
        rect.left() + 12.0,
        rect.top() + rect.height() / 2.0 + 4.0,
        12.5,
        theme.text_primary,
        rect.width() - 34.0,
    );
    // 箭头：一条细竖线加两个斜边的「V」，用两条线段拼出来就够。
    let mut paint = Paint::default();
    paint.set_anti_alias(true);
    paint.set_color(skia_color(theme.text_secondary));
    let cx = rect.right() - 14.0;
    let cy = rect.top() + rect.height() / 2.0;
    canvas.draw_line((cx - 4.0, cy - 2.0), (cx, cy + 2.0), &paint);
    canvas.draw_line((cx, cy + 2.0), (cx + 4.0, cy - 2.0), &paint);
}

/// 展开列表的矩形：优先往下展开，下方放不下就翻到上方。
fn select_popup_rect(row: &Row, count: usize) -> Rect {
    const ITEM_H: f32 = 28.0;
    const PAD: f32 = 6.0;
    let w = row.control.width().max(168.0);
    let h = count as f32 * ITEM_H + PAD * 2.0;
    let x = row.control.right() - w;
    let below = row.control.bottom() + 6.0;
    let y = if below + h <= WINDOW_H - 16.0 {
        below
    } else {
        (row.control.top() - 6.0 - h).max(16.0)
    };
    Rect::from_xywh(x, y, w, h)
}

fn draw_select_popup(canvas: &Canvas, layout: &Layout, open: PrefsItem, scene: &PrefsScene) {
    let Some(row) = layout.rows.iter().find(|row| row.item == open) else {
        return;
    };
    let count = match row.kind {
        RowKind::Select { count } => count,
        _ => return,
    };
    let rect = select_popup_rect(row, count);
    // 阴影做一点点，浮起感靠层次而不是描边。
    let mut shadow = Paint::default();
    shadow.set_anti_alias(true);
    shadow.set_color(skia_safe::Color::from_argb(0, 0, 0, 56));
    canvas.draw_round_rect(
        Rect::from_xywh(
            rect.left() + 1.0,
            rect.top() + 3.0,
            rect.width(),
            rect.height(),
        ),
        9.0,
        9.0,
        &shadow,
    );
    // 列表必须不透明：窗口开着材质时 surface 是半透明的，底下的行会透上来叠字。
    fill_rect(canvas, rect, scene.theme.surface.with_alpha(255), 8.0);
    hairline_rect(canvas, rect, scene.theme.border.with_alpha(200), 8.0);
    let selected = segment_value(row.item, scene.settings).min(count.saturating_sub(1));
    for index in 0..count {
        let cell = Rect::from_xywh(
            rect.left() + 4.0,
            rect.top() + 6.0 + index as f32 * 28.0,
            rect.width() - 8.0,
            28.0,
        );
        let hovered = scene
            .pointer
            .map(|(x, y)| inside(cell, x, y))
            .unwrap_or(false);
        if hovered {
            fill_rect(canvas, cell, scene.theme.accent.with_alpha(30), 6.0);
        }
        let color = if index == selected {
            scene.theme.text_primary
        } else {
            scene.theme.text_secondary
        };
        text(
            canvas,
            select_label(row.item, index),
            cell.left() + 10.0,
            cell.top() + 19.0,
            12.5,
            index == selected,
            color,
        );
        if index == selected {
            // 选中项右侧一条短竖线表示「当前值」。
            let mut paint = Paint::default();
            paint.set_anti_alias(true);
            paint.set_color(skia_color(scene.theme.accent));
            canvas.draw_round_rect(
                Rect::from_xywh(cell.right() - 22.0, cell.top() + 9.0, 3.0, 10.0),
                1.5,
                1.5,
                &paint,
            );
        }
    }
}

/// 这一行是不是下拉控件。应用层据此决定「点一下是展开列表」而不是直接改值。
pub fn is_select_row(layout: &Layout, item: PrefsItem) -> bool {
    layout
        .rows
        .iter()
        .any(|row| row.item == item && matches!(row.kind, RowKind::Select { .. }))
}

/// 展开列表里的命中：返回被点中的选项序号。
pub fn select_option_hit(layout: &Layout, open: PrefsItem, x: f32, y: f32) -> Option<usize> {
    select_option_hit_scrolled(layout, open, x, y, 0.0)
}

/// 下拉列表跟着内容滚动，命中同样要加回滚动距离。
pub fn select_option_hit_scrolled(
    layout: &Layout,
    open: PrefsItem,
    x: f32,
    y: f32,
    scroll: f32,
) -> Option<usize> {
    let y = y + scroll;
    let row = layout.rows.iter().find(|row| row.item == open)?;
    let count = match row.kind {
        RowKind::Select { count } => count,
        _ => return None,
    };
    let rect = select_popup_rect(row, count);
    if !inside(rect, x, y) {
        return None;
    }
    let index = ((y - rect.top() - 6.0) / 28.0).floor();
    if index >= 0.0 && (index as usize) < count {
        Some(index as usize)
    } else {
        None
    }
}

fn draw_segments(canvas: &Canvas, row: &Row, count: usize, selected: usize, theme: Theme) {
    let rect = row.control;
    fill_rect(
        canvas,
        rect,
        theme.surface_raised.with_alpha(200),
        Radius::SM as f32,
    );
    hairline_rect(
        canvas,
        rect,
        theme.border.with_alpha(120),
        Radius::SM as f32,
    );
    let seg = segment_width(count);
    for (index, label) in segment_labels(row.item).into_iter().enumerate() {
        let x = rect.left() + 4.0 + index as f32 * seg;
        let cell = Rect::from_xywh(x, rect.top() + 4.0, seg, rect.height() - 8.0);
        if index == selected {
            fill_rect(canvas, cell, theme.accent, Radius::SM as f32 - 2.0);
        }
        let color = if index == selected {
            theme.on_accent
        } else {
            theme.text_secondary
        };
        text_center(canvas, label, cell, 12.0, index == selected, color);
    }
    let _ = seg;
}

fn draw_primary_button(canvas: &Canvas, rect: Rect, label: &str, hovered: bool, theme: Theme) {
    fill_rect(
        canvas,
        rect,
        if hovered {
            theme.accent.with_alpha(235)
        } else {
            theme.accent
        },
        Radius::SM as f32,
    );
    text_center(canvas, label, rect, 12.0, true, theme.on_accent);
}

fn draw_button(canvas: &Canvas, rect: Rect, label: &str, hovered: bool, theme: Theme) {
    fill_rect(
        canvas,
        rect,
        if hovered {
            theme.surface_raised
        } else {
            theme.surface_raised.with_alpha(150)
        },
        Radius::SM as f32,
    );
    hairline_rect(
        canvas,
        rect,
        theme.border.with_alpha(150),
        Radius::SM as f32,
    );
    text_center(canvas, label, rect, 12.0, false, theme.text_primary);
}

fn draw_slider(canvas: &Canvas, row: &Row, value: u8, suffix: &str, theme: Theme, hovered: bool) {
    let rect = row.control;
    let knob_x = slider_pos(row.item, rect, value);
    let cy = rect.top() + rect.height() / 2.0;
    let track = Rect::from_ltrb(rect.left(), cy - 2.0, rect.right(), cy + 2.0);
    fill_rect(canvas, track, theme.border.with_alpha(150), 2.0);
    let filled = Rect::from_ltrb(rect.left(), cy - 2.0, knob_x, cy + 2.0);
    fill_rect(canvas, filled, theme.accent, 2.0);

    let mut paint = Paint::default();
    paint.set_anti_alias(true);
    paint.set_color(skia_color(Color::rgb(255, 255, 255)));
    canvas.draw_circle((knob_x, cy), 7.0, &paint);
    let mut ring = Paint::default();
    ring.set_anti_alias(true);
    ring.set_style(PaintStyle::Stroke);
    ring.set_stroke_width(1.0);
    ring.set_color(skia_color(if hovered {
        theme.accent
    } else {
        theme.border
    }));
    canvas.draw_circle((knob_x, cy), 7.0, &ring);

    // 数值贴在滑杆右侧，固定宽度对齐。
    text_right(
        canvas,
        &format!("{value}{suffix}"),
        rect.right() + 34.0,
        cy + 4.0,
        11.0,
        theme.text_secondary,
    );
}

fn fill_rect(canvas: &Canvas, rect: Rect, color: Color, radius: f32) {
    let mut paint = Paint::default();
    paint.set_anti_alias(true);
    paint.set_color(skia_color(color));
    if radius > 0.0 {
        let rrect = RRect::new_rect_xy(rect, radius, radius);
        canvas.draw_rrect(rrect, &paint);
    } else {
        canvas.draw_rect(rect, &paint);
    }
}

fn hairline_rect(canvas: &Canvas, rect: Rect, color: Color, radius: f32) {
    let mut paint = Paint::default();
    paint.set_anti_alias(true);
    paint.set_color(skia_color(color));
    paint.set_style(PaintStyle::Stroke);
    paint.set_stroke_width(1.0);
    let rrect = RRect::new_rect_xy(rect, radius, radius);
    canvas.draw_rrect(rrect, &paint);
}

/// 键帽里显示的字。动作类的组合键固定，工具类的读偏好里的键位表。
/// 侧栏顶部的品牌 logo（横向彩色版，透明底，22 pt 高）。
///
/// 图片只在第一次绘制时解码，之后复用；两个主题各缓存一份。
fn draw_brand_logo(canvas: &Canvas, theme: Theme) {
    use std::sync::OnceLock;
    static LIGHT: OnceLock<Option<Image>> = OnceLock::new();
    static DARK: OnceLock<Option<Image>> = OnceLock::new();
    let decode = |bytes: &'static [u8]| Image::from_encoded(skia_safe::Data::new_copy(bytes));
    // 深色主题的判据就看背景亮度：背景暗 → 用反白版。
    let image = if theme.background.r < 128 {
        DARK.get_or_init(|| decode(include_bytes!("../../../assets/logo-horizontal-dark.png")))
    } else {
        LIGHT.get_or_init(|| decode(include_bytes!("../../../assets/logo-horizontal-light.png")))
    };
    let Some(image) = image else {
        return;
    };
    let height = 22.0_f32;
    let width = height * image.width() as f32 / image.height() as f32;
    let dst = Rect::from_xywh(24.0, BRAND_BASELINE - 19.0, width, height);
    canvas.draw_image_rect_with_sampling_options(
        image,
        None,
        dst,
        SamplingOptions::default(),
        &Paint::default(),
    );
}

/// 贴图页只读键帽的文案，与 `fraqon-app` 实际注册的热键同源（写死 ⌥S / ⌥H）。
// ⌥ 在苹方里没有字形，M12 已经踩过这个坑（Skia 会画出空白），这里直接写 Option。
const PIN_KEYS: [&str; 2] = ["Option S", "Option H"];

fn chip_text(item: PrefsItem, settings: &Settings) -> String {
    match item {
        PrefsItem::HotkeySlot(index) => fraqon_config::HotkeySlot::ALL
            .get(index)
            .map(|slot| slot.get(&settings.hotkeys).label())
            .unwrap_or_default(),
        PrefsItem::PinKey(index) => PIN_KEYS.get(index).copied().unwrap_or_default().to_string(),
        PrefsItem::KeyRow(index) => KEY_ROWS
            .get(index)
            .and_then(|button| button.shortcut(&settings.tool_keys))
            .unwrap_or_default(),
        _ => String::new(),
    }
}

/// 键帽。读得出来的（动作）用浅灰底，可改的（工具）用白底 + 悬停描边，
/// 录制中换成强调色描边并显示「按键…」。
fn draw_key_chip(
    canvas: &Canvas,
    rect: Rect,
    key: &str,
    editable: bool,
    capturing: bool,
    hovered: bool,
    theme: Theme,
) {
    let mut paint = Paint::default();
    paint.set_anti_alias(true);
    paint.set_color(skia_color(if editable {
        theme.surface_raised
    } else {
        theme.surface
    }));
    canvas.draw_round_rect(rect, 5.0, 5.0, &paint);

    let border = if capturing || (hovered && editable) {
        theme.accent
    } else {
        theme.border
    };
    paint.set_style(PaintStyle::Stroke);
    paint.set_stroke_width(if capturing { 1.5 } else { 1.0 });
    paint.set_color(skia_color(border));
    canvas.draw_round_rect(rect, 5.0, 5.0, &paint);

    let shown = if capturing {
        fraqon_i18n::tr("按键…").to_owned()
    } else {
        key.to_owned()
    };
    let font = ui_font(11.5, false);
    let (w, _) = font.measure_str(&shown, None);
    let ascent = font.metrics().1.ascent.abs();
    let baseline = rect.top() + (rect.height() + ascent) / 2.0 - 1.0;
    let paint = text_paint(theme.text_primary);
    canvas.draw_str(
        &shown,
        (rect.right() - rect.width() / 2.0 - w / 2.0, baseline),
        &font,
        &paint,
    );
}

/// 按可用宽度收尾加省略号。英文标签比中文长得多，不这么做会被键帽压掉半截。
fn text_fit(
    canvas: &Canvas,
    value: &str,
    x: f32,
    baseline: f32,
    size: f32,
    color: Color,
    max_width: f32,
) {
    let font = ui_font(size, false);
    let paint = text_paint(color);
    let mut label = value.to_owned();
    if font.measure_str(&label, Some(&paint)).0 > max_width {
        let mut cut = label.chars().count();
        while cut > 1 {
            cut -= 1;
            let candidate: String = label.chars().take(cut).collect::<String>() + "…";
            if font.measure_str(&candidate, Some(&paint)).0 <= max_width {
                label = candidate;
                break;
            }
        }
    }
    canvas.draw_str(&label, (x, baseline), &font, &paint);
}

fn text(canvas: &Canvas, value: &str, x: f32, baseline: f32, size: f32, bold: bool, color: Color) {
    let font = ui_font(size, bold);
    let paint = text_paint(color);
    canvas.draw_str(value, (x, baseline), &font, &paint);
}

fn text_right(canvas: &Canvas, value: &str, right: f32, baseline: f32, size: f32, color: Color) {
    let font = ui_font(size, false);
    let paint = text_paint(color);
    let width = font.measure_str(value, Some(&paint)).0;
    canvas.draw_str(value, (right - width, baseline), &font, &paint);
}

fn text_center(canvas: &Canvas, value: &str, rect: Rect, size: f32, bold: bool, color: Color) {
    let font = ui_font(size, bold);
    let paint = text_paint(color);
    let (width, _) = font.measure_str(value, Some(&paint));
    let cx = rect.left() + (rect.width() - width) / 2.0;
    let baseline = rect.top() + rect.height() / 2.0 + size * 0.36;
    canvas.draw_str(value, (cx, baseline), &font, &paint);
}

fn text_paint(color: Color) -> Paint {
    let mut paint = Paint::default();
    paint.set_anti_alias(true);
    paint.set_color(skia_color(color));
    paint
}

fn skia_color(c: Color) -> skia_safe::Color {
    skia_safe::Color::from_argb(c.a, c.r, c.g, c.b)
}

/// 中间省略：路径太长时保留头尾，中间用 `…`。比尾部截断更好认（能看出目录名）。
fn elide_middle(value: &str, max_width: f32, size: f32) -> String {
    let font = ui_font(size, false);
    let paint = Paint::default();
    if font.measure_str(value, Some(&paint)).0 <= max_width {
        return value.to_owned();
    }
    let chars: Vec<char> = value.chars().collect();
    let mut keep = chars.len().saturating_sub(2);
    while keep > 4 {
        let head = keep.div_ceil(2);
        let tail = keep - head;
        let candidate: String = chars[..head]
            .iter()
            .chain(std::iter::once(&'…'))
            .chain(chars[chars.len() - tail..].iter())
            .collect();
        if font.measure_str(&candidate, Some(&paint)).0 <= max_width {
            return candidate;
        }
        keep -= 2;
    }
    "…".to_owned()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(value: u8) -> Settings {
        Settings {
            format: SaveFormat::Jpeg,
            quality: value,
            ..Settings::default()
        }
    }

    /// 每个控件都必须落在自己那一行里，不然点行的空白处会打到隔壁。
    #[test]
    fn every_control_sits_inside_its_row() {
        for tab in PrefsTab::ALL {
            let layout = layout(tab);
            for row in &layout.rows {
                assert!(
                    row.control.left() >= row.row.left()
                        && row.control.right() <= row.row.right()
                        && row.control.top() >= row.row.top()
                        && row.control.bottom() <= row.row.bottom(),
                    "{tab:?} 的 {:?} 控件越出了行矩形",
                    row.item
                );
            }
        }
    }

    #[test]
    fn rows_stack_without_overlapping() {
        for tab in PrefsTab::ALL {
            let layout = layout(tab);
            // 通用页的快捷键是两列，所以按两两求交判断，而不是只看纵向顺序。
            for (i, a) in layout.rows.iter().enumerate() {
                for b in layout.rows.iter().skip(i + 1) {
                    let w = a.row.right().min(b.row.right()) - a.row.left().max(b.row.left());
                    let h = a.row.bottom().min(b.row.bottom()) - a.row.top().max(b.row.top());
                    assert!(w <= 0.0 || h <= 0.0, "{tab:?} 的行叠在一起了");
                }
            }
            // 卡片要包住所有行。
            let bottom = layout
                .rows
                .iter()
                .map(|row| row.row.bottom())
                .fold(0.0_f32, f32::max);
            assert!(
                layout.card.bottom() >= bottom,
                "{tab:?} 的卡片没包住最后一行"
            );
        }
    }

    #[test]
    fn card_wraps_every_row() {
        for tab in PrefsTab::ALL {
            let layout = layout(tab);
            for row in &layout.rows {
                assert!(row.row.left() >= layout.card.left());
                assert!(row.row.right() <= layout.card.right());
                assert!(row.row.bottom() <= layout.card.bottom());
            }
            // 卡片比内容区左右各外扩 4pt（行是内缩 4pt 画的），但必须留在窗口里。
            assert!(layout.card.right() <= WINDOW_W - 8.0);
            assert!(layout.card.left() >= SIDEBAR_W);
        }
    }

    /// 每一页的行都得在卡片和窗口里，不能压到底部那行说明。
    #[test]
    fn select_control_opens_and_options_are_hittable() {
        let layout = layout(PrefsTab::General);
        let settings = Settings::default();
        let row = layout
            .rows
            .iter()
            .find(|row| row.item == PrefsItem::Lang(0))
            .expect("通用页应当有语言下拉");
        assert!(matches!(row.kind, RowKind::Select { count: 8 }));
        // 控件本身：点一下返回该行（应用层据此展开列表）。
        let cx = row.control.left() + row.control.width() / 2.0;
        let max = max_scroll(PrefsTab::General, &[], None);
        let cy = row.control.top() + row.control.height() / 2.0 - max;
        assert_eq!(
            hit_scrolled(&layout, &settings, cx, cy, max),
            Some(PrefsItem::Lang(0)),
            "点下拉控件应命中语言行"
        );
        // 展开后的列表：第 3 项要能被点中。
        let rect = select_popup_rect(row, 8);
        let third = rect.top() + 6.0 + 2.0 * 28.0 + 14.0 - max;
        assert_eq!(
            select_option_hit_scrolled(&layout, PrefsItem::Lang(0), cx, third, max),
            Some(2)
        );
        // 列表外沿不算命中，避免误点。
        assert_eq!(
            select_option_hit_scrolled(
                &layout,
                PrefsItem::Lang(0),
                cx,
                rect.bottom() + 4.0 - max,
                max
            ),
            None
        );
    }

    #[test]
    fn rows_stay_inside_the_card() {
        for tab in PrefsTab::ALL {
            let layout = layout(tab);
            let last = layout.rows.last().expect("每页至少一行");
            assert!(last.row.bottom() <= layout.card.bottom());
        }
    }

    /// 固定窗高：矮页不滚动，长页给出正的最大滚动距离，滚到底最后一行仍可命中。
    #[test]
    fn tall_pages_scroll_and_remain_hittable() {
        assert_eq!(WINDOW_H, 660.0);
        assert_eq!(max_scroll(PrefsTab::About, &[], None), 0.0);
        let general = layout(PrefsTab::General);
        let max = max_scroll(PrefsTab::General, &[], None);
        assert!(max > 0.0, "通用页应超过固定窗高");
        let last = general.rows.last().unwrap();
        let center = (
            last.control.left() + last.control.width() / 2.0,
            last.row.top() + last.h / 2.0 - max,
        );
        assert_eq!(
            hit_scrolled(&general, &at(60), center.0, center.1, max),
            Some(last.item)
        );
    }

    /// 点控件中心必须落到对应项——这是布局与命中同源的验收。
    #[test]
    fn control_center_routes_to_its_item() {
        for tab in PrefsTab::ALL {
            let settings = at(60);
            let layout = layout(tab);
            for row in &layout.rows {
                if matches!(row.kind, RowKind::Segment { .. } | RowKind::Slider) {
                    continue;
                }
                // 置灰的行（如关掉阴影后的阴影颜色）本来就不给命中。
                if is_disabled(row.item, &settings) {
                    continue;
                }
                // 只读键帽（撤销/重做这些）本来就不接受点击。
                if matches!(row.kind, RowKind::KeyChip { editable: false }) {
                    continue;
                }
                // 纯文字行（关于页的发布信息、插件命令清单）也不接受点击。
                if matches!(row.kind, RowKind::Label | RowKind::Preview) {
                    continue;
                }
                let max = max_scroll(tab, &[], None);
                let center_y = (row.control.top() + row.control.bottom()) / 2.0;
                // 每行只滚到它刚好可见的位置：顶部的行保留在顶部，底部的行滚上来。
                let scroll = (center_y - (WINDOW_H - 20.0)).max(0.0).min(max);
                let (x, y) = (
                    (row.control.left() + row.control.right()) / 2.0,
                    center_y - scroll,
                );
                assert_eq!(
                    hit_scrolled(&layout, &settings, x, y, scroll),
                    Some(row.item),
                    "{tab:?} 的 {:?} 点不中",
                    row.item
                );
            }
        }
    }

    /// 分段控件按 x 折算下标，边界外不命中。
    #[test]
    fn segment_index_follows_x() {
        for tab in PrefsTab::ALL {
            let settings = at(60);
            let layout = layout(tab);
            for row in &layout.rows {
                let RowKind::Segment { count } = row.kind else {
                    continue;
                };
                // 置灰的分段（阴影颜色在「添加阴影」关闭时）点不中，跳过。
                if is_disabled(row.item, &settings) {
                    continue;
                }
                let seg = segment_width(count);
                for index in 0..count {
                    let x = row.control.left() + 4.0 + seg * (index as f32 + 0.5);
                    let y = (row.control.top() + row.control.bottom()) / 2.0;
                    assert_eq!(
                        hit(&layout, &settings, x, y),
                        Some(with_index(row.item, index)),
                        "{tab:?} 的 {:?} 第 {index} 段点错",
                        row.item
                    );
                }
                // 控件右边缘外 10pt 不再属于这一段。
                let beyond = row.control.right() + 10.0;
                let y = (row.control.top() + row.control.bottom()) / 2.0;
                assert_eq!(hit(&layout, &settings, beyond, y), None);
            }
        }
    }

    /// PNG 是无损的，质量滑杆置灰后不该被点中；换成 JPEG 立刻可点。
    #[test]
    fn quality_only_works_for_jpeg() {
        let layout = layout(PrefsTab::Output);
        let row = layout
            .rows
            .iter()
            .find(|row| row.item == PrefsItem::Quality)
            .expect("输出页应该有质量行");
        let (x, y) = (
            (row.control.left() + row.control.right()) / 2.0,
            (row.control.top() + row.control.bottom()) / 2.0,
        );

        let mut png = Settings::default();
        assert_eq!(hit(&layout, &png, x, y), None);

        // WebP 也是无损（VP8L），滑块同样不该接。
        png.format = SaveFormat::Webp;
        assert_eq!(hit(&layout, &png, x, y), None);

        png.format = SaveFormat::Jpeg;
        assert_eq!(hit(&layout, &png, x, y), Some(PrefsItem::Quality));
    }

    /// 阴影相关的三行跟着「添加阴影」一起启用/置灰。
    #[test]
    fn shadow_controls_follow_the_toggle() {
        let layout = layout(PrefsTab::Effects);
        let settings = Settings::default();
        for item in [PrefsItem::ShadowSize, PrefsItem::ShadowColor(0)] {
            let row = layout
                .rows
                .iter()
                .find(|row| row.item == item)
                .expect("效果页应该有这一行");
            let (x, y) = (
                (row.control.left() + row.control.right()) / 2.0,
                (row.control.top() + row.control.bottom()) / 2.0,
            );
            assert_eq!(hit(&layout, &settings, x, y), None, "关掉阴影时不该可点");
        }
        let mut on = settings;
        on.shadow = true;
        let row = layout
            .rows
            .iter()
            .find(|row| row.item == PrefsItem::ShadowSize)
            .unwrap();
        let (x, y) = (
            (row.control.left() + row.control.right()) / 2.0,
            (row.control.top() + row.control.bottom()) / 2.0,
        );
        assert_eq!(hit(&layout, &on, x, y), Some(PrefsItem::ShadowSize));
    }

    /// 关于页顶部四行是发布信息：版本、构建、清单、插件统计。
    #[test]
    fn about_panel_fills_release_info() {
        let mut layout = layout(PrefsTab::About);
        let info = AboutInfo {
            version: "0.1.0".into(),
            bundle_id: "app.fraqon.dev".into(),
            feed: fraqon_config::DEFAULT_UPDATE_URL.to_owned(),
            plugins_total: 2,
            plugins_enabled: 1,
        };
        apply_about(&mut layout, &info);
        let note = |item| {
            layout
                .rows
                .iter()
                .find(|row| row.item == item)
                .and_then(|row| row.note.clone())
                .expect("关于页信息行应该有副标题")
        };
        assert!(note(PrefsItem::AboutVersion).contains("0.1.0"));
        assert!(note(PrefsItem::AboutBuild).contains("app.fraqon.dev"));
        assert_eq!(
            note(PrefsItem::AboutFeed),
            fraqon_config::DEFAULT_UPDATE_URL
        );
        assert_eq!(note(PrefsItem::AboutPlugins), "共 2 个 · 启用 1 个");
        // 只读行点不出任何动作。
        let settings = Settings::default();
        let row = layout
            .rows
            .iter()
            .find(|row| row.item == PrefsItem::AboutVersion)
            .unwrap();
        let y = (row.row.top() + row.row.bottom()) / 2.0;
        assert_eq!(hit(&layout, &settings, row.row.left() + 20.0, y), None);
        // 手动检查更新必须是真的按钮：右端有可点控件，点了能路由到动作。
        let update = layout
            .rows
            .iter()
            .find(|row| row.item == PrefsItem::CheckUpdate)
            .expect("关于页应该有检查更新行");
        assert!(update.control.width() >= 80.0, "检查更新按钮太窄");
        let center = (
            (update.control.left() + update.control.right()) / 2.0,
            (update.control.top() + update.control.bottom()) / 2.0,
        );
        assert_eq!(
            hit(&layout, &settings, center.0, center.1),
            Some(PrefsItem::CheckUpdate)
        );
    }

    /// 发现新版本时行内出现「跳过」；下载阶段没有按钮，进度条接管这一行。
    #[test]
    fn update_row_reflects_state_without_popup() {
        let settings = Settings::default();
        let available = UpdateInfo {
            state: UpdateState::Available,
            version: "0.1.12".into(),
            progress: 0.0,
            message: String::new(),
        };
        let layout = layout_with_update(PrefsTab::About, &[], None, &available);
        let row = layout
            .rows
            .iter()
            .find(|row| row.item == PrefsItem::CheckUpdate)
            .expect("关于页应该有检查更新行");
        assert_eq!(row.row.height(), 78.0, "更新行要给状态和进度留高度");
        assert_eq!(
            hit(
                &layout,
                &settings,
                row.row.left() + 20.0,
                row.row.top() + 20.0
            ),
            None,
            "点标题不该触发更新"
        );
        let (skip, item) = row.extra.expect("发现新版本时要出现跳过按钮");
        assert_eq!(item, PrefsItem::UpdateSkip);
        let center = (
            (skip.left() + skip.right()) / 2.0,
            (skip.top() + skip.bottom()) / 2.0,
        );
        assert_eq!(hit(&layout, &settings, center.0, center.1), Some(item));

        let downloading = UpdateInfo {
            state: UpdateState::Downloading,
            version: "0.1.12".into(),
            progress: 42.0,
            message: String::new(),
        };
        let layout = layout_with_update(PrefsTab::About, &[], None, &downloading);
        let row = layout
            .rows
            .iter()
            .find(|row| row.item == PrefsItem::CheckUpdate)
            .unwrap();
        assert!(row.extra.is_none(), "下载中不该还能点跳过");
        assert!(downloading.shows_progress());
        assert!(downloading.status_text().contains("42%"));
        assert_eq!(downloading.primary_label(), None);
        assert_eq!(available.primary_label(), Some(fraqon_i18n::tr("立即更新")));
        assert_eq!(
            hit(
                &layout,
                &settings,
                row.row.right() - 40.0,
                row.row.top() + 26.0
            ),
            None,
            "下载中右侧空白不该再触发下载"
        );
        // 下载失败但记得版本：主按钮是「立即更新」（重试），不是重新检查。
        let failed = UpdateInfo {
            state: UpdateState::Failed,
            version: "0.1.12".into(),
            progress: 0.0,
            message: "下载失败".into(),
        };
        assert_eq!(failed.primary_label(), Some(fraqon_i18n::tr("立即更新")));
        assert!(failed.status_text().contains("下载失败"));
    }

    /// 链接整行可点，不用非得压在那几个字上。
    #[test]
    fn tab_strip_routes_to_its_tab() {
        let settings = Settings::default();
        let layout = layout(PrefsTab::General);
        for (tab, rect) in &layout.tabs {
            let (x, y) = (
                (rect.left() + rect.right()) / 2.0,
                (rect.top() + rect.bottom()) / 2.0,
            );
            assert_eq!(hit(&layout, &settings, x, y), Some(PrefsItem::Tab(*tab)));
        }
    }

    #[test]
    fn click_outside_window_hits_nothing() {
        let settings = Settings::default();
        let layout = layout(PrefsTab::General);
        assert_eq!(hit(&layout, &settings, -10.0, 20.0), None);
        assert_eq!(hit(&layout, &settings, WINDOW_W + 10.0, 20.0), None);
        assert_eq!(hit(&layout, &settings, 400.0, WINDOW_H + 10.0), None);
    }

    /// 滑杆取值：两端贴边、中间线性、越界夹住。
    #[test]
    fn quality_at_maps_and_clamps() {
        let layout = layout(PrefsTab::Output);
        let row = layout
            .rows
            .iter()
            .find(|row| row.item == PrefsItem::Quality)
            .expect("输出页应该有质量行");
        let item = PrefsItem::Quality;
        assert_eq!(
            slider_at(item, row.control, row.control.left()),
            MIN_QUALITY
        );
        assert_eq!(
            slider_at(item, row.control, row.control.right()),
            MAX_QUALITY
        );
        assert_eq!(
            slider_at(item, row.control, row.control.left() - 40.0),
            MIN_QUALITY
        );
        assert_eq!(
            slider_at(item, row.control, row.control.right() + 40.0),
            MAX_QUALITY
        );

        let middle = (row.control.left() + row.control.right()) / 2.0;
        let value = slider_at(item, row.control, middle);
        let span = MAX_QUALITY - MIN_QUALITY;
        assert!((i32::from(value) - i32::from(MIN_QUALITY)).abs() <= i32::from(span) / 2 + 1);
    }

    /// 每个页签都必须真的有点东西可点，别出现空页面。
    #[test]
    fn every_tab_has_controls() {
        for tab in PrefsTab::ALL {
            let layout = layout(tab);
            assert!(!layout.rows.is_empty(), "{tab:?} 没有任何行");
        }
    }

    #[test]
    fn tab_text_is_complete() {
        for tab in PrefsTab::ALL {
            assert!(!tab.label().is_empty(), "{tab:?} 缺侧栏标签");
            assert!(!tab.title().is_empty(), "{tab:?} 缺标题");
            assert!(!tab.hint().is_empty(), "{tab:?} 缺提示");
        }
        // 侧栏标签不能重名，否则用户点哪个都分不清。
        let mut labels: Vec<&str> = PrefsTab::ALL.iter().map(|tab| tab.label()).collect();
        labels.sort_unstable();
        labels.dedup();
        assert_eq!(labels.len(), PrefsTab::ALL.len());
    }
}
