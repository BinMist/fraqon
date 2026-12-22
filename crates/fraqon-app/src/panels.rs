//! 两个「结果面板」：贴图库网格、OCR/翻译文字窗。
//!
//! 和偏好设置同一套做法：原生窗口（标题栏、红绿灯、拖动都交给系统）+ Skia
//! 画内容。事件只在面板内部转一圈，要动贴图就去问 app 层。

#![cfg(target_os = "macos")]

use std::sync::Arc;

use fraqon_capture::Frame;
use fraqon_overlay::clipview;
use fraqon_overlay::pinlib;
use fraqon_overlay::recthumb;
use fraqon_overlay::textview;
use fraqon_ui::Theme;
use objc2_foundation::{NSPoint, NSRect, NSSize};
use skia_safe::image::images;
use skia_safe::{AlphaType, ColorType, Data, Image, ImageInfo};
use winit::dpi::{LogicalSize, PhysicalPosition, PhysicalSize};
use winit::event::{ElementState, MouseButton, MouseScrollDelta, WindowEvent};
use winit::event_loop::ActiveEventLoop;
use winit::keyboard::{Key, ModifiersState};
use winit::window::{Window, WindowLevel};

use crate::present::Presenter;

const LIBRARY_W: f64 = 660.0;
/// 晾衣绳：贴着屏幕顶端的一条。
const SHELF_W: f64 = 980.0;
/// 绳子起点到屏幕上沿的留白；窗口高度跟着绳子走。
const SHELF_H: f64 = 268.0;
/// 晾衣绳滑出的时长（秒）。
const SLIDE_SECONDS: f64 = 0.7;
/// 删除后其余卡片重新排位的时长（秒）。
const SHELF_MOVE_SECONDS: f32 = 0.34;
const LIBRARY_H: f64 = 520.0;
const TEXT_W: f64 = 750.0;
const TEXT_H: f64 = 518.0;

pub(crate) enum Kind {
    Library,
    /// 截图成品库：扫保存目录得到的历史成品，点开看文件、⌥ 拖出。
    Shots,
    Text {
        body: String,
    },
    /// 录屏完成后的右下角预览缩略图。
    Record,
    /// 剪贴板历史列表。
    Clipboard,
    /// 剪贴板隐私：选择要排除的应用。
    Exclude,
    /// 晾衣绳：顶部滑下的最近截图条。
    Shelf,
    /// 新建 / 编辑便签的小窗。
    NoteEdit,
    /// 全局搜索：OCR 全文索引的命中列表（视觉复用剪贴板列表）。
    Search,
    /// 命令面板：内置命令 + 插件命令。
    Palette,
    /// 插件市场：远程索引里挑一个装。
    Market,
    /// 首启权限引导：两行按钮，不走搜索框输入。
    Guide,
    /// 安装前确认：一行「安装」、一行「取消」。
    Confirm,
}

/// 录屏完成后缩略图的状态。图片只在这里留一份像素。
pub(crate) struct RecordUi {
    pub image: Image,
    pub video: (f32, f32),
    pub path: std::path::PathBuf,
}

/// 面板要 app 层替它做的事。没动作就是 `None`。
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Action {
    None,
    /// 截图成品库：用系统默认应用打开第 n 个文件。
    OpenShot(usize),
    Close,
    /// 把第 n 张贴图提到最前。
    Raise(usize),
    /// 复制第 n 张贴图到剪贴板。
    Copy(usize),
    /// 删掉第 n 张贴图。
    Delete(usize),
    /// 把晾衣绳上的第 n 张摘下来（不动历史，只重排绳）。
    ShelfRemove(usize),
    /// 新建一张便签：绳尾的「＋」卡点了它。
    NewNote,
    /// 把某张便签的正文写回剪贴板。
    CopyNote(u64),
    /// 删掉某张便签（从 notes.json 里也抹掉）。
    DeleteNote(u64),
    /// 编辑窗回车：把草稿存成便签。
    SaveNote,
    /// 复制文字窗的全部内容。
    CopyText,
    /// 复制文字窗的全部内容并关闭窗口。
    CopyTextExit,
    /// 固定区域模式：按上一次区域再识别一次。
    OcrRedo,
    /// 切换文字窗的连续识别。
    ToggleOcrContinuous,
    /// 切换文字窗的固定区域。
    ToggleOcrFixed,
    /// 搜索命中：把这条索引的文字写回剪贴板（id 是索引条目 id）。
    CopySearch(u64),
    /// 命令面板选中第 n 条命令。
    PaletteRun(usize),
    /// 插件市场：装第 n 个条目。
    MarketInstall(usize),
    /// 权限引导：第 n 行（0 = 打开系统设置，1 = 重新检查）。
    Guide(usize),
    /// 确认安装 / 取消。
    ConfirmYes,
    ConfirmNo,
    /// 点录屏缩略图：用 QuickTime 打开。
    OpenRecord,
    /// 点缩略图上的叉：把录屏移进废纸篓。
    DiscardRecord,
    /// 把第 n 条剪贴板历史写回系统剪贴板。
    CopyClip(usize),
    /// 把网面上这张图的原始字节写回剪贴板（成品目录里的截图不一定在历史里）。
    CopyImage(Vec<u8>, bool),
    /// 剪贴板历史点选：写回剪贴板并直接向原应用发一次 ⌘V。
    PasteClip(usize),
    DeleteClip(usize),
    ClearClips,
    /// 切换排除列表里的第 n 个应用。
    ToggleExclude(usize),
}

/// 绳上的一张卡：照片来自剪贴板图片，便签来自剪贴板文字 / 网址。
pub(crate) enum ShelfCard {
    Photo {
        image: Image,
        label: String,
        /// 剪贴板历史里的下标，点击时写回它。
        index: usize,
        bytes: Vec<u8>,
        png: bool,
    },
    Note {
        text: String,
        label: String,
        index: usize,
        link: bool,
    },
    /// 自己手写的便签，长住在绳上。
    Manual {
        id: u64,
        text: String,
        label: String,
    },
    /// 绳尾的「＋」卡。
    Add,
}

/// 删除一张后，其余卡片从旧站位平滑移到新站位。
struct ShelfMove {
    from: Vec<(f32, f32)>,
    at: std::time::Instant,
}

/// 两张卡是不是同一张：用于找出「被新内容挤掉」的那张旧卡。
fn same_shelf_card(a: &ShelfCard, b: &ShelfCard) -> bool {
    match (a, b) {
        (ShelfCard::Photo { bytes: ab, .. }, ShelfCard::Photo { bytes: bb, .. }) => ab == bb,
        (ShelfCard::Note { index: ai, .. }, ShelfCard::Note { index: bi, .. }) => ai == bi,
        (ShelfCard::Manual { id: ai, .. }, ShelfCard::Manual { id: bi, .. }) => ai == bi,
        (ShelfCard::Add, ShelfCard::Add) => true,
        _ => false,
    }
}

pub(crate) struct Panel {
    pub(crate) window: Arc<Window>,
    presenter: Presenter,
    kind: Kind,
    /// 贴图库的缩略图与说明；文字窗为空。
    images: Vec<Image>,
    labels: Vec<String>,
    size: PhysicalSize<u32>,
    scale: f64,
    cursor: PhysicalPosition<f64>,
    pub(crate) hover: Option<usize>,
    /// 录屏缩略图：光标在窗内 / 正压在关闭按钮上。
    record_hover: bool,
    record_close: bool,
    hover_button: Option<textview::Button>,
    /// OCR 结果窗的模式开关。
    text_continuous: bool,
    text_fixed: bool,
    scroll: f32,
    /// 键盘选中（点过或用方向键移过）的那张。
    pub(crate) selected: Option<usize>,
    pub(crate) record: Option<RecordUi>,
    /// 全量行（按历史顺序），搜索只在它上面过滤。
    clip_all: Vec<clipview::Row>,
    /// 过滤后真正显示的行；下标是「可见位置」，写回时用它身上的 `index`。
    clip_rows: Vec<clipview::Row>,
    /// 面板里的搜索词。
    clip_query: String,
    /// 排除应用窗的行。
    exclude_rows: Vec<fraqon_overlay::applist::Row>,
    /// 晾衣绳上的卡（照片 / 便签 / 网址），顺序即从左到右。
    shelf_cards: Vec<ShelfCard>,
    /// 晾衣绳每张卡片对应的「历史下标 + PNG 字节」，拖拽和预览要用。
    shelf_meta: Vec<(usize, Vec<u8>, bool)>,
    /// 首帧上屏后再启动图层滑入，避免窗口创建耗时把动画开头吃掉。
    shelf_intro: bool,
    /// 新建 / 编辑便签的草稿；只有 `Kind::NoteEdit` 用。
    note_text: String,
    /// 确认窗自定义标题（插件安装 / 应用更新各用各的），`None` 用 i18n 默认。
    confirm_title: Option<String>,
    /// 正在改哪张便签（`None` 表示新建）。
    note_editing: Option<u64>,
    /// 绳上第一张被挤掉的那次下落动画的起点。
    shelf_drop: Option<std::time::Instant>,
    /// `shelf_drop` 对应的卡片下标：被挤掉或被删除的那张往下掉。
    shelf_drop_index: usize,
    /// 最后一张也掉完了，等主循环把空绳收起来。
    shelf_close_after_drop: bool,
    /// 删除一张后，其余卡片的重新排位动画。
    shelf_move: Option<ShelfMove>,
    /// 网面当前页，10 张一页。
    shelf_page: usize,
    /// 正在拖动网面时，按下位置的窗内 y。
    shelf_drag: Option<f32>,
    /// 拖动累计位移。
    shelf_drag_dy: f32,
    /// 松手后的回弹 / 翻页动画：(起始偏移, 开始时间)。
    shelf_page_anim: Option<(f32, std::time::Instant)>,
    /// 新截图落下 + 网震 + 丝线缠绕的起点。
    shelf_capture: Option<std::time::Instant>,
    /// 上一次滚轮翻页的时间，防止触控板惯性连翻三页。
    shelf_wheel_at: Option<std::time::Instant>,

    /// 截图成品库每一项对应的文件路径。
    shot_paths: Vec<std::path::PathBuf>,
    modifiers: ModifiersState,
    /// 晾衣绳的动画时钟（Panel 打开那一刻）。
    opened: std::time::Instant,
    /// 晾衣绳卡片宽度（偏好「小 / 中 / 大」）。
    shelf_card: f32,
    /// 绳头要正对的菜单栏图标中心（屏幕逻辑点）。
    shelf_anchor: f32,
    /// 绳子窗口实际的左边缘（逻辑点），光标命中要换算回窗内坐标。
    shelf_left: f64,
    /// 光标是否还停在晾衣绳这块区域里（非 key 窗口收不到移动事件，靠主线程轮询喂）。
    shelf_in: bool,
    /// 光标蹭进过绳的窗口没有：没进过就不认「移出」，否则自动放下后会瞬间收起。
    shelf_armed: bool,
}

impl Panel {
    pub(crate) fn new_library(
        event_loop: &ActiveEventLoop,
        items: Vec<(&Frame, String)>,
    ) -> Option<Self> {
        let title = format!("Fraqon · {}", fraqon_i18n::t(fraqon_i18n::Key::PinLibTitle));
        let mut panel = Self::new(event_loop, &title, LIBRARY_W, LIBRARY_H, Kind::Library)?;
        panel.set_items(items);
        Some(panel)
    }

    /// 截图成品库：数据源是保存目录里的文件，不是内存里的贴图。
    pub(crate) fn new_shots(
        event_loop: &ActiveEventLoop,
        items: Vec<(&Frame, String)>,
        paths: Vec<std::path::PathBuf>,
    ) -> Option<Self> {
        let mut panel = Self::new(
            event_loop,
            &format!(
                "Fraqon · {}",
                fraqon_i18n::t(fraqon_i18n::Key::ShotLibTitle)
            ),
            LIBRARY_W,
            LIBRARY_H,
            Kind::Shots,
        )?;
        panel.set_items(items);
        panel.shot_paths = paths;
        Some(panel)
    }

    pub(crate) fn new_text(
        event_loop: &ActiveEventLoop,
        title: &str,
        body: String,
    ) -> Option<Self> {
        Self::new(event_loop, title, TEXT_W, TEXT_H, Kind::Text { body })
    }

    /// 剪贴板历史窗。
    pub(crate) fn new_clipboard(
        event_loop: &ActiveEventLoop,
        rows: Vec<clipview::Row>,
    ) -> Option<Self> {
        let mut panel = Self::new(
            event_loop,
            &format!("Fraqon · {}", fraqon_i18n::t(fraqon_i18n::Key::ClipTitle)),
            f64::from(clipview::PANEL_W),
            f64::from(clipview::PANEL_H),
            Kind::Clipboard,
        )?;
        panel.set_clip_rows(rows);
        Some(panel)
    }

    /// 晾衣绳：照片与便签混排，顺序即从左到右。
    pub(crate) fn new_shelf(
        event_loop: &ActiveEventLoop,
        cards: Vec<ShelfCard>,
        width: f64,
        height: f64,
        card: f32,
        anchor_x: f32,
    ) -> Option<Self> {
        let mut panel = Self::new_bare(
            event_loop,
            &format!("Fraqon · {}", fraqon_i18n::t(fraqon_i18n::Key::ShelfTitle)),
            width,
            height,
            Kind::Shelf,
        )?;
        panel.shelf_card = card;
        panel.shelf_anchor = anchor_x;
        panel.shelf_page = 0;
        // 整窗透明，连图层阴影也不要：否则每张卡片的轮廓都会被系统补一圈灰影。
        crate::vibrancy::clear_shadow(&panel.window);
        set_nonactivating(&panel.window);
        panel.shelf_meta = cards
            .iter()
            .map(|card| match card {
                ShelfCard::Photo {
                    index, bytes, png, ..
                } => (*index, bytes.clone(), *png),
                ShelfCard::Note { index, .. } => (*index, Vec::new(), false),
                ShelfCard::Manual { .. } | ShelfCard::Add => (0, Vec::new(), false),
            })
            .collect();
        panel.shelf_cards = cards;
        panel.slide_from_top();
        Some(panel)
    }

    /// 便签编辑窗：`editing` 有值就是改旧便签，没有就是新建。
    pub(crate) fn new_note(
        event_loop: &ActiveEventLoop,
        editing: Option<(u64, &str)>,
    ) -> Option<Self> {
        // 要能打字就得是真 key 窗口，所以这里走带激活的建窗：无边框，但把 App 拉到前台。
        let mut panel = Self::new_styled(
            event_loop,
            &format!("Fraqon · {}", fraqon_i18n::t(fraqon_i18n::Key::NewNote)),
            f64::from(fraqon_overlay::noteedit::PW),
            f64::from(fraqon_overlay::noteedit::PH),
            Kind::NoteEdit,
            false,
            true,
        )?;
        panel.window.set_ime_allowed(true);
        panel.center_top();
        // AppKit 有时会把无边框窗拉成整屏宽，这里再钉一次尺寸。
        let _ = panel
            .window
            .request_inner_size(winit::dpi::LogicalSize::new(
                f64::from(fraqon_overlay::noteedit::PW),
                f64::from(fraqon_overlay::noteedit::PH),
            ));
        // 摆位和改尺寸之后 AppKit 可能把 key 状态弄丢，再抢一次。
        focus(&panel.window);
        tracing::info!("便签编辑窗：{:?}", panel.window.inner_size());
        if let Some((id, text)) = editing {
            panel.note_editing = Some(id);
            panel.note_text = text.to_string();
        }
        panel.join_all_spaces();
        Some(panel)
    }

    /// 便签编辑窗：水平居中、离屏幕顶 120pt，别压住菜单栏。
    fn center_top(&self) {
        let Some(monitor) = self.window.current_monitor() else {
            return;
        };
        let size = monitor.size();
        let scale = monitor.scale_factor();
        let (w, h) = (self.lw(), self.lh());
        let x = (f64::from(size.width) / scale - f64::from(w)) / 2.0;
        let y = 120.0 + crate::panels::top_inset() as f64;
        self.window
            .set_outer_position(winit::dpi::LogicalPosition::new(x, y));
        let _ = h;
    }

    /// 编辑窗里的草稿，回车时由 macos 取走落盘。
    pub(crate) fn note_draft(&self) -> (&str, Option<u64>) {
        (self.note_text.as_str(), self.note_editing)
    }

    pub(crate) fn is_note_edit(&self) -> bool {
        matches!(self.kind, Kind::NoteEdit)
    }

    /// 安装前确认窗：标题「安装插件」，两行按钮。
    pub(crate) fn new_confirm(
        event_loop: &ActiveEventLoop,
        rows: Vec<clipview::Row>,
        title: &str,
    ) -> Option<Self> {
        let mut panel = Self::new_styled(
            event_loop,
            &format!("Fraqon · {title}"),
            f64::from(clipview::PANEL_W),
            220.0,
            Kind::Confirm,
            false,
            true,
        )?;
        panel.center_top();
        let _ = panel
            .window
            .request_inner_size(winit::dpi::LogicalSize::new(
                f64::from(clipview::PANEL_W),
                220.0,
            ));
        panel.center_top();
        panel.confirm_title = Some(title.to_owned());
        panel.clip_all = rows;
        panel.apply_clip_filter();
        focus(&panel.window);
        panel.join_all_spaces();
        Some(panel)
    }

    /// 权限引导窗：和搜索窗同一套列表，只放两行操作。
    pub(crate) fn new_guide(
        event_loop: &ActiveEventLoop,
        rows: Vec<clipview::Row>,
    ) -> Option<Self> {
        let mut panel = Self::new_styled(
            event_loop,
            &format!("Fraqon · {}", fraqon_i18n::t(fraqon_i18n::Key::GuideTitle)),
            f64::from(clipview::PANEL_W),
            170.0,
            Kind::Guide,
            false,
            true,
        )?;
        panel.center_top();
        let _ = panel
            .window
            .request_inner_size(winit::dpi::LogicalSize::new(
                f64::from(clipview::PANEL_W),
                170.0,
            ));
        panel.center_top();
        panel.clip_all = rows;
        panel.apply_clip_filter();
        focus(&panel.window);
        panel.join_all_spaces();
        Some(panel)
    }

    /// 插件市场：和命令面板同一套列表，右侧显示版本 / 已装。
    pub(crate) fn new_market(
        event_loop: &ActiveEventLoop,
        rows: Vec<clipview::Row>,
    ) -> Option<Self> {
        let mut panel = Self::new_styled(
            event_loop,
            &format!("Fraqon · {}", fraqon_i18n::t(fraqon_i18n::Key::MarketTitle)),
            f64::from(clipview::PANEL_W),
            f64::from(clipview::PANEL_H),
            Kind::Market,
            false,
            true,
        )?;
        panel.window.set_ime_allowed(true);
        panel.center_top();
        let _ = panel
            .window
            .request_inner_size(winit::dpi::LogicalSize::new(
                f64::from(clipview::PANEL_W),
                f64::from(clipview::PANEL_H),
            ));
        panel.center_top();
        panel.clip_all = rows;
        panel.apply_clip_filter();
        focus(&panel.window);
        panel.join_all_spaces();
        Some(panel)
    }

    /// 命令面板：和搜索窗同一套列表，标题换成「命令面板」，也不画「清空」。
    pub(crate) fn new_palette(
        event_loop: &ActiveEventLoop,
        rows: Vec<clipview::Row>,
    ) -> Option<Self> {
        let mut panel = Self::new_styled(
            event_loop,
            &format!(
                "Fraqon · {}",
                fraqon_i18n::t(fraqon_i18n::Key::PaletteTitle)
            ),
            f64::from(clipview::PANEL_W),
            f64::from(clipview::PANEL_H),
            Kind::Palette,
            false,
            true,
        )?;
        panel.window.set_ime_allowed(true);
        panel.center_top();
        let _ = panel
            .window
            .request_inner_size(winit::dpi::LogicalSize::new(
                f64::from(clipview::PANEL_W),
                f64::from(clipview::PANEL_H),
            ));
        panel.center_top();
        panel.clip_all = rows;
        panel.apply_clip_filter();
        focus(&panel.window);
        panel.join_all_spaces();
        Some(panel)
    }

    /// 全局搜索窗：UI 和剪贴板列表同一套（搜索框 + 命中行），只是数据来自 OCR 索引。
    pub(crate) fn new_search(
        event_loop: &ActiveEventLoop,
        rows: Vec<clipview::Row>,
    ) -> Option<Self> {
        let mut panel = Self::new_styled(
            event_loop,
            &format!("Fraqon · {}", fraqon_i18n::t(fraqon_i18n::Key::SearchTitle)),
            f64::from(clipview::PANEL_W),
            f64::from(clipview::PANEL_H),
            Kind::Search,
            false,
            true,
        )?;
        panel.window.set_ime_allowed(true);
        panel.center_top();
        // AppKit 有时把无边框窗拉成整屏宽，再钉一次尺寸。
        let _ = panel
            .window
            .request_inner_size(winit::dpi::LogicalSize::new(
                f64::from(clipview::PANEL_W),
                f64::from(clipview::PANEL_H),
            ));
        panel.center_top();
        panel.clip_all = rows;
        panel.apply_clip_filter();
        focus(&panel.window);
        panel.join_all_spaces();
        Some(panel)
    }

    /// 排除应用窗。
    pub(crate) fn new_exclude(
        event_loop: &ActiveEventLoop,
        rows: Vec<fraqon_overlay::applist::Row>,
    ) -> Option<Self> {
        let mut panel = Self::new(
            event_loop,
            &format!(
                "Fraqon · {}",
                fraqon_i18n::t(fraqon_i18n::Key::ClipExcludeTitle)
            ),
            f64::from(fraqon_overlay::applist::PANEL_W),
            f64::from(fraqon_overlay::applist::PANEL_H),
            Kind::Exclude,
        )?;
        panel.exclude_rows = rows;
        Some(panel)
    }

    /// 换掉排除应用窗的行（切换之后重画）。
    pub(crate) fn set_exclude_rows(&mut self, rows: Vec<fraqon_overlay::applist::Row>) {
        if matches!(self.kind, Kind::Exclude) {
            self.exclude_rows = rows;
            self.redraw();
        }
    }

    /// 排除窗里第 n 行（点它时用来取 bundle id）。
    pub(crate) fn exclude_row(&self, index: usize) -> Option<&fraqon_overlay::applist::Row> {
        self.exclude_rows.get(index)
    }

    /// 录屏完成后的右下角预览缩略图。`png` 是已经抽好的预览帧，解码失败就不开窗。
    /// 录屏完成后的悬浮缩略图：不抢前台，贴在屏幕右下角，点开才进后处理。
    pub(crate) fn new_record_thumb(
        event_loop: &ActiveEventLoop,
        path: std::path::PathBuf,
        video: (f32, f32),
        png: &[u8],
    ) -> Option<Self> {
        let data = Data::new_copy(png);
        let image = Image::from_encoded(data)?;
        let (w, h) = recthumb::size(video);
        let mut panel = Self::new_styled(
            event_loop,
            "Fraqon · 录屏完成",
            f64::from(w),
            f64::from(h),
            Kind::Record,
            false,
            false,
        )?;
        panel.record = Some(RecordUi { image, video, path });
        // 窗口遮罩的圆角要和画面一致，否则白边会被裁掉一圈。
        crate::vibrancy::round_corners(&panel.window, 8.0);
        set_nonactivating(&panel.window);
        panel.join_all_spaces();
        place_bottom_right(&panel.window, f64::from(w), f64::from(h));
        panel.window.request_redraw();
        Some(panel)
    }

    fn new_bare(
        event_loop: &ActiveEventLoop,
        title: &str,
        w: f64,
        h: f64,
        kind: Kind,
    ) -> Option<Self> {
        let mut panel = Self::new_styled(event_loop, title, w, h, kind, false, false)?;
        panel.shelf_meta.clear();
        panel.join_all_spaces();
        Some(panel)
    }

    fn new(event_loop: &ActiveEventLoop, title: &str, w: f64, h: f64, kind: Kind) -> Option<Self> {
        Self::new_styled(event_loop, title, w, h, kind, true, true)
    }

    fn new_styled(
        event_loop: &ActiveEventLoop,
        title: &str,
        w: f64,
        h: f64,
        kind: Kind,
        decorated: bool,
        // 要不要把整个 App 拉到前台。晾衣绳不走这条，否则一唤出就换成了 Fraqon。
        activate: bool,
    ) -> Option<Self> {
        use winit::platform::macos::WindowAttributesExtMacOS;
        let window = Arc::new(
            event_loop
                .create_window(
                    Window::default_attributes()
                        .with_accepts_first_mouse(true)
                        .with_title(title)
                        .with_inner_size(LogicalSize::new(w, h))
                        .with_resizable(false)
                        .with_decorations(decorated)
                        .with_window_level(WindowLevel::Normal)
                        // 透明窗口 + 下面挂的材质层：毛玻璃靠这条链才透得出来。
                        .with_transparent(true)
                        .with_visible(false),
                )
                .ok()?,
        );
        // 窗口底子清成透明；不开材质时 Skia 铺满整窗，视觉上和原来一样。
        crate::vibrancy::clear_background(&window);
        // 无边框浮层统一切圆角，跟系统面板一个形状；有标题栏的窗交给 AppKit。
        if !decorated {
            crate::vibrancy::round_corners(&window, 12.0);
        }
        let scale = window.scale_factor();
        let size = window.inner_size();
        let presenter = Presenter::new(&window, size.width, size.height, scale)?;
        // 贴图窗是 AlwaysOnTop（3），普通窗口会被压在下面，点不到也看不见，
        // 所以面板抬到状态栏那一档——比贴图高，又还在下拉菜单之下。
        raise_level(&window);
        window.set_visible(true);
        if activate {
            focus(&window);
        } else {
            show_passive(&window);
        }
        // winit 默认把面板丢在屏幕右下角，录屏后处理窗会有一半跑出屏幕。
        // 显示之后再摆位置：先摆会被 AppKit 的首次布局改回去。
        if decorated {
            center_on_cursor(event_loop, &window, w, h);
        } else {
            place_top_full(&window, h);
        }
        Some(Self {
            window,
            presenter,
            kind,
            images: Vec::new(),
            labels: Vec::new(),
            shot_paths: Vec::new(),
            size,
            scale,
            cursor: PhysicalPosition::new(0.0, 0.0),
            hover: None,
            record_hover: false,
            record_close: false,
            hover_button: None,
            text_continuous: false,
            text_fixed: false,
            scroll: 0.0,
            selected: None,
            record: None,
            clip_rows: Vec::new(),
            clip_all: Vec::new(),
            clip_query: String::new(),
            exclude_rows: Vec::new(),
            shelf_cards: Vec::new(),
            note_text: String::new(),
            confirm_title: None,
            note_editing: None,
            shelf_drop: None,
            shelf_drop_index: 0,
            shelf_close_after_drop: false,
            shelf_move: None,
            shelf_page: 0,
            shelf_drag: None,
            shelf_drag_dy: 0.0,
            shelf_page_anim: None,
            shelf_capture: None,
            shelf_wheel_at: None,
            shelf_meta: Vec::new(),
            shelf_intro: false,
            opened: std::time::Instant::now(),
            shelf_in: false,
            shelf_armed: false,
            shelf_card: 150.0,
            shelf_anchor: 0.0,
            shelf_left: 0.0,
            modifiers: ModifiersState::empty(),
        })
    }

    /// 让绳子在所有 Space（含全屏应用）里都看得见：系统级悬浮条的标准做法。
    fn join_all_spaces(&self) {
        use winit::raw_window_handle::{HasWindowHandle, RawWindowHandle};
        const CAN_JOIN_ALL_SPACES: u64 = 1 << 0;
        const FULL_SCREEN_AUXILIARY: u64 = 1 << 8;
        let Ok(handle) = self.window.window_handle() else {
            return;
        };
        let RawWindowHandle::AppKit(handle) = handle.as_raw() else {
            return;
        };
        // SAFETY: 句柄由 winit 提供、窗口存活；主线程调用。
        let view = unsafe { &*handle.ns_view.as_ptr().cast::<objc2_app_kit::NSView>() };
        let Some(ns_window) = view.window() else {
            return;
        };
        unsafe {
            let behavior: u64 = objc2::msg_send![&*ns_window, collectionBehavior];
            let _: () = objc2::msg_send![
                &*ns_window,
                setCollectionBehavior: behavior | CAN_JOIN_ALL_SPACES | FULL_SCREEN_AUXILIARY
            ];
        }
    }

    /// 从屏幕顶端滑下来：用 AppKit 自带的窗口动画（`setFrame:display:animate:`），
    /// 先摆到屏幕上方，再动画到贴边，不阻塞事件循环。
    fn slide_from_top(&mut self) {
        use objc2::MainThreadMarker;
        use objc2_app_kit::NSScreen;
        use winit::raw_window_handle::{HasWindowHandle, RawWindowHandle};

        let Ok(handle) = self.window.window_handle() else {
            return;
        };
        let RawWindowHandle::AppKit(handle) = handle.as_raw() else {
            return;
        };
        // SAFETY: 句柄由 winit 提供、窗口在调用期间存活；调用都在主线程。
        let view = unsafe { &*handle.ns_view.as_ptr().cast::<objc2_app_kit::NSView>() };
        let Some(ns_window) = view.window() else {
            return;
        };
        let Some(mtm) = MainThreadMarker::new() else {
            return;
        };
        let Some(screen) = NSScreen::mainScreen(mtm) else {
            return;
        };
        let frame = screen.frame();
        let visible = screen.visibleFrame();
        let inset = (frame.size.height - (visible.origin.y + visible.size.height)).max(0.0);
        // 晾衣绳是一根从菜单栏图标下面垂下来的细线：窗口只占一列，
        // 横向正对图标，纵向从菜单栏下沿一直垂到屏幕底部。
        let h = self.lh() as f64;
        let w = self.lw() as f64;
        // 横向晾衣绳铺满屏宽时，窗口正好和屏幕一样宽，不再留 4pt 内缩。
        let min_left = frame.origin.x;
        let max_left = (frame.origin.x + frame.size.width - w).max(min_left);
        let left = (f64::from(self.shelf_anchor) - w / 2.0).clamp(min_left, max_left);
        self.shelf_left = left;
        let target = NSRect::new(
            NSPoint::new(left, frame.origin.y + frame.size.height - inset - h),
            NSSize::new(w, h),
        );
        // 窗口本身不移动：一开始就落在最终位置，避免透明窗滑过时盖住菜单栏、
        // 截走托盘图标的点击。滑入改成窗口内部整体从上方平移下来。
        ns_window.setFrame_display(target, false);
        ns_window.setAlphaValue(1.0);
        // 等首帧真正挂上图层再启动滑入：这里只记一个待办。
        self.shelf_intro = true;
        self.window.request_redraw();
    }

    /// 重排缩略图（打开时、删掉一张之后）。
    pub(crate) fn set_items(&mut self, items: Vec<(&Frame, String)>) {
        self.images = items
            .iter()
            .filter_map(|(frame, _)| image_of(frame))
            .collect();
        self.labels = items.iter().map(|(_, label)| label.clone()).collect();
        tracing::info!(
            "贴图库缩略图：{} 张转入，{} 张成像",
            items.len(),
            self.images.len()
        );
        self.selected = None;
        self.hover = None;
        self.scroll = 0.0;
    }

    fn logical(&self, position: PhysicalPosition<f64>) -> (f32, f32) {
        (
            (position.x / self.scale) as f32,
            (position.y / self.scale) as f32,
        )
    }

    fn lw(&self) -> f32 {
        self.size.width as f32 / self.scale as f32
    }

    fn lh(&self) -> f32 {
        self.size.height as f32 / self.scale as f32
    }

    /// 在网面空白处按下：开始拉网。压到卡片或叉号时不算拖拽。
    fn shelf_begin_drag(&mut self) -> bool {
        if !self.is_shelf() {
            return false;
        }
        let (x, y) = self.logical(self.cursor);
        let layout = self.shelf_layout();
        let wind = self.shelf_wind();
        if fraqon_overlay::shelfview::hit_at(&layout, self.lw(), wind, x, y).is_some()
            || fraqon_overlay::shelfview::hit_close_at(&layout, self.lw(), wind, x, y).is_some()
        {
            return false;
        }
        if !(0.0..=self.lh()).contains(&y) {
            return false;
        }
        self.shelf_drag = Some(y);
        self.shelf_drag_dy = 0.0;
        self.hover = None;
        let _ = self.window.set_cursor(winit::window::CursorIcon::Grab);
        true
    }

    fn shelf_drag_to(&mut self, y: f32) {
        let Some(start) = self.shelf_drag else {
            return;
        };
        self.shelf_drag_dy = (y - start).clamp(-120.0, 120.0);
        self.hover = None;
        self.window.request_redraw();
    }

    /// 松手：超过阈值翻一页，否则弹回原页。
    fn shelf_end_drag(&mut self) {
        if self.shelf_drag.is_none() {
            return;
        }
        let dy = self.shelf_drag_dy;
        self.shelf_drag = None;
        self.shelf_drag_dy = 0.0;
        let pages = self.shelf_page_count();
        let mut start_shift = dy * 0.55;
        if dy < -55.0 && self.shelf_page + 1 < pages {
            self.shelf_page += 1;
            self.selected = None;
            self.hover = None;
            start_shift = self.lh() * 0.62;
        } else if dy > 55.0 && self.shelf_page > 0 {
            self.shelf_page -= 1;
            self.selected = None;
            self.hover = None;
            start_shift = -self.lh() * 0.62;
        }
        self.shelf_page_anim = Some((start_shift, std::time::Instant::now()));
        self.window.request_redraw();
    }

    fn shelf_flip(&mut self, delta: i32) {
        let pages = self.shelf_page_count();
        let target = if delta > 0 {
            (self.shelf_page + 1).min(pages.saturating_sub(1))
        } else {
            self.shelf_page.saturating_sub(1)
        };
        if target == self.shelf_page {
            return;
        }
        let shift = if delta > 0 {
            self.lh() * 0.62
        } else {
            -self.lh() * 0.62
        };
        self.shelf_page = target;
        self.selected = None;
        self.hover = None;
        self.shelf_page_anim = Some((shift, std::time::Instant::now()));
        self.window.request_redraw();
    }

    fn shelf_page_count(&self) -> usize {
        self.shelf_cards.len().div_ceil(10).max(1)
    }

    fn shelf_page_start(&self) -> usize {
        self.shelf_page
            .min(self.shelf_page_count().saturating_sub(1))
            * 10
    }

    fn shelf_visible(&self) -> &[ShelfCard] {
        let start = self.shelf_page_start();
        let end = (start + 10).min(self.shelf_cards.len());
        &self.shelf_cards[start..end]
    }

    /// 当前帧的网面偏移：拖动时跟手，松手后回弹或翻页。
    fn shelf_page_shift(&mut self) -> f32 {
        if let Some((start, at)) = self.shelf_page_anim {
            let t = (at.elapsed().as_secs_f32() / 0.28).min(1.0);
            // 轻微过冲再回到 0，像丝网把纸片兜住。
            let ease = 1.0 - (1.0 - t).powi(3);
            let shift = start * (1.0 - ease) + (t * std::f32::consts::PI).sin() * 2.4;
            if t >= 1.0 {
                self.shelf_page_anim = None;
                self.window.request_redraw();
                return 0.0;
            }
            self.window.request_redraw();
            return shift;
        }
        if self.shelf_drag.is_some() {
            return (self.shelf_drag_dy * 0.55).clamp(-90.0, 90.0);
        }
        0.0
    }

    pub(crate) fn render(&mut self, theme: Theme) {
        // 窗口摆好之后图层才知道自己多大：每帧先对齐一次，否则无边框面板
        // 会一直显示零尺寸图层（窗口白底、内容空白）。
        let size = self.window.inner_size();
        let scale = self.window.scale_factor();
        if size.width != self.size.width || size.height != self.size.height || scale != self.scale {
            self.size = size;
            self.scale = scale;
        }
        self.presenter.sync(size.width, size.height, scale);
        let (w, h) = (self.size.width.max(1), self.size.height.max(1));
        if self.shelf_drop.is_some() {
            // 下落动画期间自己续帧，不用等外部事件。
            self.window.request_redraw();
        }
        match &self.kind {
            Kind::Library | Kind::Shots => {
                let items: Vec<pinlib::Item> = self
                    .images
                    .iter()
                    .zip(self.labels.iter())
                    .map(|(image, label)| pinlib::Item {
                        image,
                        label: label.clone(),
                    })
                    .collect();
                let hint = if matches!(self.kind, Kind::Shots) {
                    fraqon_i18n::t(fraqon_i18n::Key::ShotLibHint)
                } else {
                    fraqon_i18n::t(fraqon_i18n::Key::PinLibHint)
                };
                let scene = pinlib::Scene {
                    hint,
                    items: &items,
                    hover: self.hover,
                    scroll: self.scroll,
                    theme,
                    scale: self.scale as f32,
                };
                pinlib::render(self.presenter.buffer_mut(), w, h, &scene);
                let max = pinlib::layout(self.lw(), self.lh(), items.len(), 0.0).max_scroll;
                self.scroll = self.scroll.min(max);
            }
            Kind::Text { body } => {
                // 先夹住滚动范围再渲染。若先画后夹，越过底部的那一帧会把
                // 正文整体上移露出空白，下一帧再弹回来，形成抖动。
                let max = textview::layout(self.lw(), self.lh(), body).max_scroll;
                self.scroll = self.scroll.clamp(0.0, max);
                // 只参考布局；配色跟随软件当前主题（浅色 / 深色 / 材质）。
                let scene = textview::Scene {
                    body,
                    scroll: self.scroll,
                    hover: self.hover_button,
                    theme,
                    scale: self.scale as f32,
                    continuous: self.text_continuous,
                    fixed: self.text_fixed,
                };
                textview::render(self.presenter.buffer_mut(), w, h, &scene);
            }
            Kind::NoteEdit => {
                let scene = fraqon_overlay::noteedit::Scene {
                    text: &self.note_text,
                    theme,
                    scale: self.scale as f32,
                    hint: "回车保存 · Esc 取消",
                };
                let buffer = self.presenter.buffer_mut();
                // SAFETY: u32 缓冲区就是 BGRA 像素本尊，只在本帧内借出去画。
                let bytes = unsafe {
                    std::slice::from_raw_parts_mut(
                        buffer.as_mut_ptr().cast::<u8>(),
                        buffer.len() * 4,
                    )
                };
                fraqon_overlay::noteedit::render(
                    bytes,
                    w as usize,
                    h as usize,
                    self.scale as f32,
                    &scene,
                );
            }
            Kind::Clipboard => {
                let scene = clipview::Scene {
                    rows: &self.clip_rows,
                    hover: self.hover,
                    scroll: self.scroll,
                    theme,
                    scale: self.scale as f32,
                    query: &self.clip_query,
                    title: None,
                    clear: true,
                    empty: None,
                    search: true,
                    icons: true,
                    placeholder: None,
                    highlight: None,
                    close: matches!(
                        &self.kind,
                        Kind::Confirm | Kind::Search | Kind::Palette | Kind::Market
                    ),
                    count: !matches!(&self.kind, Kind::Confirm),
                };
                clipview::render(self.presenter.buffer_mut(), w, h, &scene);
                let max = clipview::layout(self.lw(), self.lh(), self.clip_rows.len(), self.scroll)
                    .max_scroll;
                self.scroll = self.scroll.min(max);
            }
            Kind::Shelf => {
                if self
                    .shelf_move
                    .as_ref()
                    .is_some_and(|mv| mv.at.elapsed().as_secs_f32() >= SHELF_MOVE_SECONDS)
                {
                    self.shelf_move = None;
                } else if self.shelf_move.is_some() {
                    // 排位动画期间主动续帧，不能只靠 25fps 的风。
                    self.window.request_redraw();
                }
                if self
                    .shelf_drop
                    .is_some_and(|at| at.elapsed().as_secs_f32() >= 0.9)
                {
                    // 掉完了就把它从绳上摘掉；如果这是最后一张，等主循环收绳。
                    let index = self.shelf_drop_index;
                    let page_start = self.shelf_page_start();
                    let local = index
                        .checked_sub(page_start)
                        .filter(|local| *local < self.shelf_visible().len());
                    // 先记住其余卡片现在的位置，移除后从这个旧位滑向新位。
                    let from = local.map(|local| {
                        self.shelf_layout()
                            .cards
                            .iter()
                            .filter(|card| card.index != local)
                            .map(|card| card.center)
                            .collect::<Vec<_>>()
                    });
                    self.remove_shelf(index);
                    self.shelf_drop = None;
                    if let Some(from) = from {
                        self.shelf_move = Some(ShelfMove {
                            from,
                            at: std::time::Instant::now(),
                        });
                    }
                    if self.shelf_empty() {
                        self.shelf_close_after_drop = true;
                    }
                }
                let drop = self
                    .shelf_drop
                    .map(|at| (at.elapsed().as_secs_f32() / 0.9).min(1.0));
                let pages = self.shelf_page_count();
                let page = self.shelf_page.min(pages.saturating_sub(1));
                let page_shift = self.shelf_page_shift();
                // 滑入交给图层动画；这里只画最终位置，避免整窗逐帧重绘。
                let slide = 0.0;
                let capture = self.shelf_capture.map(|at| {
                    let t = (at.elapsed().as_secs_f32() / 0.75).min(1.0);
                    if t >= 1.0 {
                        self.shelf_capture = None;
                    } else {
                        self.window.request_redraw();
                    }
                    t
                });
                let start = page.min(pages.saturating_sub(1)) * 10;
                let end = (start + 10).min(self.shelf_cards.len());
                let items: Vec<fraqon_overlay::shelfview::Item> = self.shelf_cards[start..end]
                    .iter()
                    .map(|card| match card {
                        ShelfCard::Photo { image, label, .. } => fraqon_overlay::shelfview::Item {
                            image: Some(image),
                            text: "",
                            link: false,
                            add: false,
                            label: label.clone(),
                        },
                        ShelfCard::Note {
                            text, label, link, ..
                        } => fraqon_overlay::shelfview::Item {
                            image: None,
                            text,
                            link: *link,
                            add: false,
                            label: label.clone(),
                        },
                        ShelfCard::Manual { text, label, .. } => fraqon_overlay::shelfview::Item {
                            image: None,
                            text,
                            link: false,
                            add: false,
                            label: label.clone(),
                        },
                        ShelfCard::Add => fraqon_overlay::shelfview::Item {
                            image: None,
                            text: "",
                            link: false,
                            add: true,
                            label: String::new(),
                        },
                    })
                    .collect();
                // 删除后其余卡片正从旧位往新位滑：把当前帧的插值位置交给场景。
                let centers = self.shelf_move.as_ref().map(|_| {
                    self.shelf_layout()
                        .cards
                        .iter()
                        .map(|card| card.center)
                        .collect::<Vec<_>>()
                });
                let scene = fraqon_overlay::shelfview::Scene {
                    items: &items,
                    centers: centers.as_deref(),
                    hover: self.hover,
                    theme,
                    scale: self.scale as f32,
                    // 目标样式没有说明文字：操作提示留在贴图库面板里，绳上只挂照片。
                    hint: "",
                    // 鼠标进来才开始晃，鼠标走了立刻停住，避免后台一直重绘。
                    // 晾衣绳挂出来就一直在风里轻轻摇，不只是鼠标悬停时。
                    wind: Some(self.opened.elapsed().as_secs_f32()),
                    card: self.shelf_card,
                    drop,
                    // 场景只能看到当前页，全局下标要先换成本页下标。
                    drop_index: self.shelf_drop_index.saturating_sub(start),
                    page,
                    pages,
                    page_shift,
                    slide,
                    capture,
                };
                let buffer = self.presenter.buffer_mut();
                // SAFETY: u32 缓冲区就是 BGRA 像素本尊，只在本帧内借出去画。
                let bytes = unsafe {
                    std::slice::from_raw_parts_mut(
                        buffer.as_mut_ptr().cast::<u8>(),
                        buffer.len() * 4,
                    )
                };
                fraqon_overlay::shelfview::render(
                    bytes,
                    w as usize,
                    h as usize,
                    self.scale as f32,
                    &scene,
                );
            }
            Kind::Search | Kind::Palette | Kind::Market | Kind::Guide | Kind::Confirm => {
                let (title, empty) = match &self.kind {
                    Kind::Confirm => (
                        self.confirm_title
                            .as_deref()
                            .unwrap_or_else(|| fraqon_i18n::t(fraqon_i18n::Key::ConfirmTitle)),
                        fraqon_i18n::t(fraqon_i18n::Key::ConfirmEmpty),
                    ),
                    Kind::Guide => (
                        fraqon_i18n::t(fraqon_i18n::Key::GuideTitle),
                        fraqon_i18n::t(fraqon_i18n::Key::GuideEmpty),
                    ),
                    Kind::Palette => (
                        fraqon_i18n::t(fraqon_i18n::Key::PaletteTitle),
                        fraqon_i18n::t(fraqon_i18n::Key::PaletteEmpty),
                    ),
                    Kind::Market => (
                        fraqon_i18n::t(fraqon_i18n::Key::MarketTitle),
                        fraqon_i18n::t(fraqon_i18n::Key::MarketEmpty),
                    ),
                    _ => (
                        fraqon_i18n::t(fraqon_i18n::Key::SearchTitle),
                        fraqon_i18n::t(fraqon_i18n::Key::SearchEmpty),
                    ),
                };
                let scene = clipview::Scene {
                    rows: &self.clip_rows,
                    hover: self.hover,
                    scroll: self.scroll,
                    theme,
                    scale: self.scale as f32,
                    query: &self.clip_query,
                    title: Some(title),
                    clear: false,
                    empty: Some(empty),
                    search: matches!(&self.kind, Kind::Search | Kind::Palette | Kind::Market),
                    count: !matches!(&self.kind, Kind::Confirm),
                    icons: matches!(&self.kind, Kind::Palette | Kind::Market),
                    placeholder: matches!(&self.kind, Kind::Search)
                        .then(|| fraqon_i18n::t(fraqon_i18n::Key::SearchPlaceholder)),
                    highlight: matches!(&self.kind, Kind::Search)
                        .then_some(self.clip_query.as_str())
                        .filter(|q| !q.trim().is_empty()),
                    close: true,
                };
                clipview::render(self.presenter.buffer_mut(), w, h, &scene);
                let max = clipview::layout(self.lw(), self.lh(), self.clip_rows.len(), self.scroll)
                    .max_scroll;
                self.scroll = self.scroll.min(max);
            }
            Kind::Exclude => {
                let scene = fraqon_overlay::applist::Scene {
                    rows: &self.exclude_rows,
                    hover: self.hover,
                    scroll: self.scroll,
                    theme,
                    scale: self.scale as f32,
                };
                fraqon_overlay::applist::render(self.presenter.buffer_mut(), w, h, &scene);
                let max = fraqon_overlay::applist::layout(
                    self.lw(),
                    self.lh(),
                    self.exclude_rows.len(),
                    self.scroll,
                )
                .max_scroll;
                self.scroll = self.scroll.min(max);
            }
            Kind::Record => {
                if let Some(record) = self.record.as_ref() {
                    let image = record.image.clone();
                    let hover = self.record_close;
                    let scene = recthumb::Scene {
                        image: &image,
                        hover,
                    };
                    let buffer = self.presenter.buffer_mut();
                    recthumb::render(buffer, w as usize, h as usize, self.scale as f32, &scene);
                }
            }
        }
        self.presenter.sync(w, h, self.scale);
        self.presenter.present();
        if self.shelf_intro {
            self.shelf_intro = false;
            // 内容已经在图层上，位移完全交给合成器：0.55 s 缓出。
            self.presenter.slide_in_from_top(self.lh() as f64, 0.55);
        }
    }

    pub(crate) fn event(&mut self, event: &WindowEvent) -> Action {
        if matches!(self.kind, Kind::Record) {
            return self.record_thumb_event(event);
        }
        match event {
            WindowEvent::CloseRequested => return Action::Close,
            WindowEvent::Resized(size) => {
                self.size = *size;
                self.presenter
                    .resize(size.width.max(1), size.height.max(1), self.scale);
            }
            WindowEvent::ModifiersChanged(modifiers) => {
                self.modifiers = modifiers.state();
            }
            WindowEvent::CursorMoved { position, .. } => {
                self.cursor = *position;
                if self.is_shelf() && self.shelf_drag.is_some() {
                    let (_, y) = self.logical(*position);
                    self.shelf_drag_to(y);
                    return Action::None;
                }
                // 晾衣绳是「顶部悬停条」：光标往下走出面板就收起来。
                if self.is_shelf() {
                    let (_, y) = self.logical(*position);
                    if y > self.lh() + 10.0 {
                        return Action::Close;
                    }
                }
                self.refresh_hover();
            }
            WindowEvent::CursorLeft { .. } => {
                self.hover = None;
                self.hover_button = None;
            }
            WindowEvent::MouseWheel { delta, .. } => {
                let dy = match delta {
                    MouseScrollDelta::LineDelta(_, y) => -*y * 42.0,
                    MouseScrollDelta::PixelDelta(p) => -p.y as f32,
                };
                // 文本窗在滚轮这一层就夹到底，避免把越界偏移写进状态。
                if let Kind::Text { body } = &self.kind {
                    let max = textview::layout(self.lw(), self.lh(), body).max_scroll;
                    self.scroll = scrolled_offset(self.scroll, dy, max);
                    return Action::None;
                }
                if self.is_shelf() {
                    // 触控板动量会连发几十个 wheel 事件，250ms 内只认一次。
                    let now = std::time::Instant::now();
                    if self
                        .shelf_wheel_at
                        .is_some_and(|at| now.duration_since(at).as_millis() < 250)
                    {
                        return Action::None;
                    }
                    self.shelf_wheel_at = Some(now);
                    if dy.abs() > 3.0 {
                        self.shelf_flip(if dy < 0.0 { 1 } else { -1 });
                    }
                    return Action::None;
                }
                self.scroll = (self.scroll + dy).max(0.0);
            }
            WindowEvent::MouseInput {
                state: ElementState::Pressed,
                button: MouseButton::Left,
                ..
            } => {
                if self.is_shelf() && self.shelf_begin_drag() {
                    return Action::None;
                }
                let action = self.click();
                if action != Action::None {
                    return action;
                }
            }
            WindowEvent::MouseInput {
                state: ElementState::Released,
                button: MouseButton::Left,
                ..
            } if self.is_shelf() => {
                self.shelf_end_drag();
                return Action::None;
            }
            WindowEvent::KeyboardInput { event, .. } => {
                if event.state != ElementState::Pressed {
                    return Action::None;
                }
                return self.key(&event.logical_key);
            }
            // 中文输入法上屏走 Ime，不会变成 KeyboardInput：这里收下来当搜索词。
            WindowEvent::Ime(winit::event::Ime::Commit(text)) if self.is_note_edit() => {
                self.note_text.push_str(&text);
                self.window.request_redraw();
            }
            WindowEvent::Ime(winit::event::Ime::Commit(text))
                if self.is_search() || self.is_palette() || self.is_market() =>
            {
                if !text.is_empty() {
                    self.clip_query.push_str(&text);
                    self.apply_clip_filter();
                    self.redraw();
                }
                return Action::None;
            }
            WindowEvent::Ime(winit::event::Ime::Commit(text)) if self.is_clipboard() => {
                if !text.is_empty() {
                    self.clip_query.push_str(text);
                    self.apply_clip_filter();
                    self.redraw();
                }
                return Action::None;
            }
            WindowEvent::RedrawRequested => {}
            _ => {}
        }
        Action::None
    }

    /// 缩略图的交互：移动只影响关闭按钮是否出现；点击画面进入后处理。
    fn record_thumb_event(&mut self, event: &WindowEvent) -> Action {
        match event {
            WindowEvent::CloseRequested => Action::DiscardRecord,
            WindowEvent::Resized(size) => {
                self.size = *size;
                self.presenter
                    .resize(size.width.max(1), size.height.max(1), self.scale);
                Action::None
            }
            WindowEvent::CursorMoved { position, .. } => {
                self.cursor = *position;
                Action::None
            }
            WindowEvent::CursorLeft { .. } => Action::None,
            WindowEvent::MouseInput {
                state: ElementState::Pressed,
                button: MouseButton::Left,
                ..
            } => {
                // 后台窗可能收不到 CursorMoved，叉号命中靠外部光标轮询。
                if self.record_close {
                    Action::DiscardRecord
                } else {
                    Action::OpenRecord
                }
            }
            WindowEvent::KeyboardInput { event, .. }
                if event.state == ElementState::Pressed
                    && matches!(
                        event.logical_key,
                        Key::Named(winit::keyboard::NamedKey::Escape)
                    ) =>
            {
                Action::DiscardRecord
            }
            _ => Action::None,
        }
    }

    /// 录屏文件路径（调用方要关面板时用所有权版）。
    pub(crate) fn record_path_owned(&self) -> Option<std::path::PathBuf> {
        self.record.as_ref().map(|r| r.path.clone())
    }

    pub(crate) fn is_record_thumb(&self) -> bool {
        matches!(self.kind, Kind::Record)
    }

    /// 鼠标是否停在缩略图上：停着就不自动收回。
    pub(crate) fn record_thumb_hovered(&self) -> bool {
        matches!(self.kind, Kind::Record) && self.record_hover
    }

    /// 外部（后台查全局光标）设置缩略图悬停 / 是否压在叉号上。
    pub(crate) fn set_record_thumb_hover(&mut self, inside: bool, close: bool) {
        if self.record_hover != inside || self.record_close != close {
            self.record_hover = inside;
            self.record_close = close;
            self.window.request_redraw();
        }
    }

    /// 窗口刚建好时 AppKit 会补发一次「失去焦点」；这 250ms 内的焦点变化不算用户点击，
    /// 否则热键唤出的浮层会自己立刻关掉。
    pub(crate) fn focus_settled(&self) -> bool {
        self.opened.elapsed() > std::time::Duration::from_millis(250)
    }

    /// 失焦时是否自动收起。晾衣绳是悬停条，不算弹窗；设置窗不在 Panel 里。
    pub(crate) fn closes_on_resign(&self) -> bool {
        !self.is_shelf()
    }

    /// 当前面板是不是剪贴板历史。
    pub(crate) fn is_clipboard(&self) -> bool {
        matches!(self.kind, Kind::Clipboard)
    }

    /// 当前面板是不是全局搜索。
    pub(crate) fn is_search(&self) -> bool {
        matches!(self.kind, Kind::Search)
    }

    /// 当前面板是不是命令面板。
    pub(crate) fn is_palette(&self) -> bool {
        matches!(self.kind, Kind::Palette)
    }

    /// 当前面板是不是插件市场。
    /// 搜索窗预填关键词（自动化截图用，也方便以后做「带词打开」）。
    pub(crate) fn prefill_query(&mut self, query: &str) {
        self.clip_query = query.to_owned();
        self.apply_clip_filter();
        self.hover = Some(0);
    }

    pub(crate) fn is_guide(&self) -> bool {
        matches!(self.kind, Kind::Guide)
    }

    pub(crate) fn is_market(&self) -> bool {
        matches!(self.kind, Kind::Market)
    }

    /// 晾衣绳要整窗透明，不能铺毛玻璃底。
    /// 从绳上摘掉一张：图、标签、原始字节三份对齐着删，然后重排。
    /// 满员后来了新内容：旧的第一张留在原位往下掉，新卡接在后面。
    pub(crate) fn shelf_push(&mut self, cards: Vec<ShelfCard>) {
        if !self.is_shelf() {
            return;
        }
        // 绳子原本已经挂满：先找出新列表里不再有的那张旧卡，
        // 让它在原来的槽位单独往下掉；其余新卡照常重排。
        // 不能简单留下尾巴：便签和照片的排序不同，尾巴可能仍在新列表里，会短暂重影。
        let falling = if self.shelf_cards.len() >= cards.len() && !cards.is_empty() {
            let index = (0..self.shelf_cards.len()).rev().find(|index| {
                let old = &self.shelf_cards[*index];
                !cards.iter().any(|new| same_shelf_card(old, new))
            });
            index.map(|index| (index, self.shelf_cards.remove(index)))
        } else {
            None
        };
        // 网面用整页重排；新内容永远落在第一页，用户停在旧页时不强行跳回。
        self.shelf_cards = cards;
        self.shelf_drop = None;
        self.shelf_move = None;
        if let Some((index, card)) = falling {
            let index = index.min(self.shelf_cards.len());
            self.shelf_cards.insert(index, card);
            self.shelf_drop_index = index;
            self.shelf_drop = Some(std::time::Instant::now());
        }
        if self.shelf_page == 0 {
            self.shelf_capture = Some(std::time::Instant::now());
        }
        self.shelf_page = self
            .shelf_page
            .min(self.shelf_page_count().saturating_sub(1));
        self.shelf_page_anim = None;
        self.shelf_meta = self
            .shelf_cards
            .iter()
            .map(|card| match card {
                ShelfCard::Photo {
                    index, bytes, png, ..
                } => (*index, bytes.clone(), *png),
                ShelfCard::Note { index, .. } => (*index, Vec::new(), false),
                ShelfCard::Manual { .. } | ShelfCard::Add => (0, Vec::new(), false),
            })
            .collect();
        self.hover = None;
        self.selected = None;
        self.shelf_page = self
            .shelf_page
            .min(self.shelf_page_count().saturating_sub(1));
        self.window.request_redraw();
    }

    /// 绳上现在挂着哪些卡（macos 用来按 id 找便签、定位叉号对应的那张）。
    pub(crate) fn shelf_cards(&self) -> &[ShelfCard] {
        &self.shelf_cards
    }

    pub(crate) fn remove_shelf(&mut self, index: usize) {
        if !self.is_shelf() || index >= self.shelf_cards.len() {
            return;
        }
        self.shelf_cards.remove(index);
        if index < self.shelf_meta.len() {
            self.shelf_meta.remove(index);
        }
        self.hover = None;
        self.selected = None;
        self.window.request_redraw();
    }

    /// 删除时先让这张卡绕夹子掉下去，0.9 秒后 `render` 再真正摘掉。
    pub(crate) fn drop_shelf(&mut self, index: usize) {
        if !self.is_shelf() || index >= self.shelf_cards.len() || self.shelf_drop.is_some() {
            return;
        }
        self.shelf_drop_index = index;
        self.shelf_drop = Some(std::time::Instant::now());
        self.hover = None;
        self.selected = None;
        self.window.request_redraw();
    }

    /// 主线程轮询喂进来的光标位置（屏幕逻辑点）。返回 `true` 表示光标已经
    /// 往下走出面板，该收起来了。
    pub(crate) fn shelf_pointer(&mut self, x: f32, y: f32) -> bool {
        if !self.is_shelf() {
            return false;
        }
        if self.shelf_close_after_drop {
            return true;
        }
        // 传进来的是主屏坐标（y 从屏幕顶端往下），窗口从菜单栏下面开始，先换成窗内坐标。
        let y = y - top_inset() as f32;
        let x = x - self.shelf_left as f32;
        // 这根绳只占图标下面一列：横向离开窗口也就该收了，不能等光标掉到屏幕底部。
        if y > self.lh() + 8.0 || x < -8.0 || x > self.lw() + 8.0 {
            let was_armed = self.shelf_armed;
            self.shelf_armed = false;
            self.shelf_in = false;
            self.hover = None;
            return was_armed;
        }
        self.shelf_armed = true;
        // 拉网或翻页动画期间不认悬停，避免卡片从指针下面划过时闪叉号。
        if self.shelf_drag.is_some() || self.shelf_page_anim.is_some() {
            self.hover = None;
            self.window.request_redraw();
            return false;
        }
        let layout = self.shelf_layout();
        let wind = self.shelf_wind();
        // 光标在菜单栏那一条（窗内 y<0）时不算悬停任何一张。
        let hover = if y >= 0.0 {
            // 叉号现在悬在卡片外侧：光标移上去时也要保持这张卡的悬停态，
            // 否则按钮会先消失，根本点不到。
            fraqon_overlay::shelfview::hit_at(&layout, self.lw(), wind, x, y)
                .or_else(|| fraqon_overlay::shelfview::hit_close_at(&layout, self.lw(), wind, x, y))
        } else {
            None
        };
        let inside = true;
        if self.shelf_in != inside || self.hover != hover {
            self.shelf_in = inside;
            self.hover = hover;
        }
        // 风一直在吹：每轮热边轮询都重画一帧，绳子才会持续漂。
        self.window.request_redraw();
        false
    }

    /// 绳上还有没有照片（摘光了就该收）。
    pub(crate) fn shelf_empty(&self) -> bool {
        // 绳尾那个「＋」不算内容：照片和便签都摘光了就该收起来。
        self.is_shelf()
            && !self
                .shelf_cards
                .iter()
                .any(|card| !matches!(card, ShelfCard::Add))
    }

    pub(crate) fn is_shelf(&self) -> bool {
        matches!(self.kind, Kind::Shelf)
    }

    /// 绘制和命中都用同一个风相位，卡片飘到哪就点到哪。
    fn shelf_wind(&self) -> Option<f32> {
        self.is_shelf().then(|| self.opened.elapsed().as_secs_f32())
    }

    /// 图片卡大、便签卡小的绳上布局；命中和绘制必须用同一份。
    fn shelf_layout(&self) -> fraqon_overlay::shelfview::Layout {
        let photos: Vec<bool> = self
            .shelf_visible()
            .iter()
            .map(|card| matches!(card, ShelfCard::Photo { .. }))
            .collect();
        let mut layout = fraqon_overlay::shelfview::layout_photos(
            self.lw(),
            self.lh(),
            &photos,
            self.shelf_card,
        );
        if let Some(mv) = &self.shelf_move {
            let t = (mv.at.elapsed().as_secs_f32() / SHELF_MOVE_SECONDS).min(1.0);
            let ease = 1.0 - (1.0 - t).powi(3);
            let centers: Vec<(f32, f32)> = layout
                .cards
                .iter()
                .zip(&mv.from)
                .map(|(card, from)| {
                    (
                        from.0 + (card.center.0 - from.0) * ease,
                        from.1 + (card.center.1 - from.1) * ease,
                    )
                })
                .collect();
            fraqon_overlay::shelfview::place_cards(&mut layout, &centers);
        }
        layout
    }

    /// 换掉剪贴板列表（新记一条 / 删一条 / 清空之后）。
    pub(crate) fn set_clip_rows(&mut self, rows: Vec<clipview::Row>) {
        if !self.is_clipboard() {
            return;
        }
        self.clip_all = rows;
        self.apply_clip_filter();
    }

    /// 按当前搜索词重算可见行。搜索只在文字和来源名上做，够用也不误导人。
    fn apply_clip_filter(&mut self) {
        let needle = self.clip_query.to_lowercase();
        let terms: Vec<String> = needle.split_whitespace().map(str::to_owned).collect();
        self.clip_rows = if terms.is_empty() {
            self.clip_all.clone()
        } else if matches!(self.kind, Kind::Search) {
            // 搜索窗和索引查询同口径：空格分词，全部命中才算。
            self.clip_all
                .iter()
                .filter(|row| {
                    let text = row.text.to_lowercase();
                    terms
                        .iter()
                        .all(|term| text.contains(term) || row.source.to_lowercase().contains(term))
                })
                .cloned()
                .collect()
        } else {
            self.clip_all
                .iter()
                .filter(|row| {
                    row.text.to_lowercase().contains(&needle)
                        || row.source.to_lowercase().contains(&needle)
                })
                .cloned()
                .collect()
        };
        self.selected = None;
        self.hover = None;
        self.scroll = 0.0;
    }

    /// 可见位置 → 历史里的原下标。
    fn clip_index(&self, visible: usize) -> Option<usize> {
        self.clip_rows.get(visible).map(|row| row.index)
    }

    pub(crate) fn shot_path(&self, index: usize) -> Option<std::path::PathBuf> {
        self.shot_paths.get(index).cloned()
    }

    pub(crate) fn record_path(&self) -> Option<&std::path::Path> {
        self.record.as_ref().map(|r| r.path.as_path())
    }

    fn refresh_hover(&mut self) {
        let (x, y) = self.logical(self.cursor);
        match &self.kind {
            Kind::Library | Kind::Shots => {
                let layout = pinlib::layout(self.lw(), self.lh(), self.images.len(), self.scroll);
                self.hover = pinlib::hit(&layout, x, y);
            }
            Kind::Text { body } => {
                let layout = textview::layout(self.lw(), self.lh(), body);
                self.hover_button = textview::hit(&layout, x, y, self.text_fixed);
            }
            Kind::Record => {}
            Kind::NoteEdit => {}
            Kind::Confirm => {
                let layout =
                    clipview::layout(self.lw(), self.lh(), self.clip_rows.len(), self.scroll);
                self.hover = match clipview::hit(&layout, x, y) {
                    Some(clipview::Hit::Row(index)) => Some(index),
                    _ => None,
                };
            }
            Kind::Exclude => {
                let layout = fraqon_overlay::applist::layout(
                    self.lw(),
                    self.lh(),
                    self.exclude_rows.len(),
                    self.scroll,
                );
                self.hover = fraqon_overlay::applist::hit(&layout, x, y);
            }
            Kind::Shelf => {
                let layout = self.shelf_layout();
                let wind = self.shelf_wind();
                self.hover = fraqon_overlay::shelfview::hit_at(&layout, self.lw(), wind, x, y)
                    .or_else(|| {
                        fraqon_overlay::shelfview::hit_close_at(&layout, self.lw(), wind, x, y)
                    });
            }
            Kind::Search | Kind::Palette | Kind::Market | Kind::Guide | Kind::Clipboard => {
                let layout =
                    clipview::layout(self.lw(), self.lh(), self.clip_rows.len(), self.scroll);
                self.hover = match clipview::hit(&layout, x, y) {
                    Some(clipview::Hit::Row(index)) => Some(index),
                    _ => None,
                };
            }
        }
    }

    fn click(&mut self) -> Action {
        let (x, y) = self.logical(self.cursor);
        match &self.kind {
            Kind::Library | Kind::Shots => {
                let layout = pinlib::layout(self.lw(), self.lh(), self.images.len(), self.scroll);
                let Some(index) = pinlib::hit(&layout, x, y) else {
                    self.selected = None;
                    return Action::None;
                };
                self.selected = Some(index);
                if self.modifiers.super_key() {
                    return if matches!(self.kind, Kind::Shots) {
                        Action::None
                    } else {
                        Action::Copy(index)
                    };
                }
                // ⌥ 拖：直接拖成 PNG 文件，Finder / 聊天窗 / 浏览器都能接。
                if self.modifiers.alt_key() {
                    self.drag_out(index);
                    return Action::None;
                }
                if matches!(self.kind, Kind::Shots) {
                    return Action::OpenShot(index);
                }
                // 单击就把这张提到前面，然后收起面板——用户点它是为了看它。
                Action::Raise(index)
            }
            Kind::Text { body } => {
                let layout = textview::layout(self.lw(), self.lh(), body);
                match textview::hit(&layout, x, y, self.text_fixed) {
                    Some(textview::Button::CopyAll) => Action::CopyText,
                    Some(textview::Button::CopyExit) => Action::CopyTextExit,
                    Some(textview::Button::Redo) => Action::OcrRedo,
                    Some(textview::Button::ToggleContinuous) => Action::ToggleOcrContinuous,
                    Some(textview::Button::ToggleFixed) => Action::ToggleOcrFixed,
                    Some(textview::Button::Close) => Action::Close,
                    None => Action::None,
                }
            }
            // 录屏缩略图的点击由 `record_thumb_event` 处理。
            Kind::Record => Action::None,
            // 便签编辑窗只有键盘，鼠标点了不做事。
            Kind::NoteEdit => Action::None,
            Kind::Exclude => {
                let layout = fraqon_overlay::applist::layout(
                    self.lw(),
                    self.lh(),
                    self.exclude_rows.len(),
                    self.scroll,
                );
                match fraqon_overlay::applist::hit(&layout, x, y) {
                    Some(index) => Action::ToggleExclude(index),
                    None => Action::None,
                }
            }
            Kind::Shelf => {
                let layout = self.shelf_layout();
                let wind = self.shelf_wind();
                let base = self
                    .shelf_page
                    .min(self.shelf_page_count().saturating_sub(1))
                    * 10;
                if let Some(local) =
                    fraqon_overlay::shelfview::hit_close_at(&layout, self.lw(), wind, x, y)
                {
                    let index = base + local;
                    // 手写便签的叉号是真删除：绳上和 notes.json 里一起抹掉。
                    return match self.shelf_cards.get(index) {
                        Some(ShelfCard::Manual { id, .. }) => Action::DeleteNote(*id),
                        Some(ShelfCard::Add) | None => Action::None,
                        _ => Action::ShelfRemove(index),
                    };
                }
                let Some(local) = fraqon_overlay::shelfview::hit_at(&layout, self.lw(), wind, x, y)
                else {
                    self.selected = None;
                    return Action::None;
                };
                let index = base + local;
                self.selected = Some(index);
                if self.modifiers.alt_key() {
                    // 便签没有文件可拖，按住 ⌥ 就当普通点击。
                    if matches!(self.shelf_cards.get(index), Some(ShelfCard::Photo { .. })) {
                        self.drag_shelf(index);
                        return Action::None;
                    }
                }
                // 点一下就是「拿这张去用」：写回剪贴板并收起晾衣绳。
                match self.shelf_cards.get(index) {
                    Some(ShelfCard::Photo { bytes, png, .. }) => {
                        Action::CopyImage(bytes.clone(), *png)
                    }
                    Some(ShelfCard::Note { index, .. }) => Action::CopyClip(*index),
                    Some(ShelfCard::Manual { id, .. }) => Action::CopyNote(*id),
                    Some(ShelfCard::Add) => Action::NewNote,
                    None => Action::None,
                }
            }
            Kind::Search | Kind::Palette | Kind::Market | Kind::Guide | Kind::Confirm => {
                let layout =
                    clipview::layout(self.lw(), self.lh(), self.clip_rows.len(), self.scroll);
                match clipview::hit(&layout, x, y) {
                    Some(clipview::Hit::Close) => return Action::Close,
                    Some(clipview::Hit::Row(index)) => {
                        if let Some(row) = self.clip_rows.get(index) {
                            return match self.kind {
                                Kind::Palette => Action::PaletteRun(row.index),
                                Kind::Market => Action::MarketInstall(row.index),
                                Kind::Guide => Action::Guide(row.index),
                                Kind::Confirm => {
                                    if row.index == 0 {
                                        Action::ConfirmYes
                                    } else {
                                        Action::ConfirmNo
                                    }
                                }
                                _ => Action::CopySearch(row.index as u64),
                            };
                        }
                        Action::Close
                    }
                    // 点列表空白处也算「点外面」，直接收起。
                    _ => Action::Close,
                }
            }
            Kind::Clipboard => {
                let layout =
                    clipview::layout(self.lw(), self.lh(), self.clip_rows.len(), self.scroll);
                match clipview::hit(&layout, x, y) {
                    Some(clipview::Hit::Clear) => Action::ClearClips,
                    Some(clipview::Hit::Close) => Action::Close,
                    Some(clipview::Hit::Search) => Action::None,
                    Some(clipview::Hit::Row(index)) => {
                        let Some(original) = self.clip_index(index) else {
                            return Action::None;
                        };
                        self.selected = Some(index);
                        // 点一条就是为了直接粘到刚才的应用里。
                        Action::PasteClip(original)
                    }
                    None => {
                        self.selected = None;
                        Action::Close
                    }
                }
            }
        }
    }

    fn key(&mut self, key: &Key) -> Action {
        // 便签编辑窗：自己吃键盘，别让 Ctrl+C、Backspace 落到别处。
        if self.is_note_edit() {
            match key {
                Key::Named(winit::keyboard::NamedKey::Escape) => return Action::Close,
                Key::Named(winit::keyboard::NamedKey::Enter) => return Action::SaveNote,
                Key::Named(winit::keyboard::NamedKey::Backspace) => {
                    self.note_text.pop();
                }
                Key::Named(winit::keyboard::NamedKey::Delete) => {}
                Key::Character(text)
                    if !self.modifiers.super_key() && !self.modifiers.control_key() =>
                {
                    self.note_text.push_str(text);
                }
                _ => {}
            }
            self.window.request_redraw();
            return Action::None;
        }
        if matches!(self.kind, Kind::Confirm) {
            return match key {
                Key::Named(winit::keyboard::NamedKey::Escape) => Action::ConfirmNo,
                Key::Named(winit::keyboard::NamedKey::Enter) => Action::ConfirmYes,
                _ => Action::None,
            };
        }
        if self.is_guide() {
            if matches!(key, Key::Named(winit::keyboard::NamedKey::Escape)) {
                return Action::Close;
            }
            if matches!(key, Key::Named(winit::keyboard::NamedKey::Enter)) {
                return self
                    .clip_rows
                    .first()
                    .map_or(Action::None, |row| Action::Guide(row.index));
            }
            return Action::None;
        }
        if self.is_search() || self.is_palette() || self.is_market() {
            match key {
                Key::Named(winit::keyboard::NamedKey::Escape) => return Action::Close,
                Key::Named(winit::keyboard::NamedKey::Backspace) => {
                    if self.clip_query.pop().is_some() {
                        self.apply_clip_filter();
                        self.redraw();
                    }
                    return Action::None;
                }
                Key::Named(winit::keyboard::NamedKey::Enter) => {
                    // 回车直接拿第一条：搜索窗的用途就是「找到 -> 用上」。
                    if self.is_market() {
                        return self
                            .clip_rows
                            .first()
                            .map_or(Action::None, |row| Action::MarketInstall(row.index));
                    }
                    if self.is_palette() {
                        return self
                            .clip_rows
                            .first()
                            .map_or(Action::None, |row| Action::PaletteRun(row.index));
                    }
                    if let Some(row) = self.clip_rows.first() {
                        return Action::CopySearch(row.index as u64);
                    }
                    return Action::None;
                }
                Key::Character(text)
                    if !self.modifiers.super_key() && !self.modifiers.control_key() =>
                {
                    self.clip_query.push_str(text);
                    self.apply_clip_filter();
                    self.redraw();
                    return Action::None;
                }
                _ => {}
            }
        }
        if self.is_clipboard() {
            match key {
                Key::Named(winit::keyboard::NamedKey::Escape) => {
                    if self.clip_query.is_empty() {
                        return Action::Close;
                    }
                    self.clip_query.clear();
                    self.apply_clip_filter();
                    self.redraw();
                    return Action::None;
                }
                Key::Named(winit::keyboard::NamedKey::Backspace) => {
                    if self.clip_query.pop().is_some() {
                        self.apply_clip_filter();
                        self.redraw();
                        return Action::None;
                    }
                    if let Some(index) = self
                        .selected
                        .or(self.hover)
                        .and_then(|v| self.clip_index(v))
                    {
                        return Action::DeleteClip(index);
                    }
                    return Action::None;
                }
                Key::Named(winit::keyboard::NamedKey::Delete) => {
                    if let Some(index) = self
                        .selected
                        .or(self.hover)
                        .and_then(|v| self.clip_index(v))
                    {
                        return Action::DeleteClip(index);
                    }
                    return Action::None;
                }
                Key::Character(text)
                    if !self.modifiers.super_key() && !self.modifiers.control_key() =>
                {
                    self.clip_query.push_str(text);
                    self.apply_clip_filter();
                    self.redraw();
                    return Action::None;
                }
                _ => {}
            }
        }
        // 贴图库 / 剪贴板图片行：空格用 Quick Look 看一眼，不看就走。
        if let (
            Key::Named(winit::keyboard::NamedKey::Space),
            Kind::Library | Kind::Shots,
            Some(index),
        ) = (key, &self.kind, self.selected.or(self.hover))
        {
            self.quick_look(index);
            return Action::None;
        }
        let shelf_index = self
            .selected
            .or_else(|| self.hover.map(|local| self.shelf_page_start() + local));
        if let (Key::Named(winit::keyboard::NamedKey::Space), Kind::Shelf, Some(index)) =
            (key, &self.kind, shelf_index)
        {
            if matches!(self.shelf_cards.get(index), Some(ShelfCard::Photo { .. })) {
                self.shelf_quick_look(index);
            }
            return Action::None;
        }
        if let (Key::Named(winit::keyboard::NamedKey::Escape), Kind::Shelf) = (key, &self.kind) {
            return Action::Close;
        }
        match key {
            Key::Named(winit::keyboard::NamedKey::Escape) => return Action::Close,
            Key::Named(winit::keyboard::NamedKey::Delete)
            | Key::Named(winit::keyboard::NamedKey::Backspace) => {
                if let (Kind::Library, Some(index)) = (&self.kind, self.selected.or(self.hover)) {
                    return Action::Delete(index);
                }
                if let (Kind::Clipboard, Some(index)) = (&self.kind, self.selected.or(self.hover)) {
                    return Action::DeleteClip(index);
                }
            }
            Key::Character(text) => {
                let text = text.to_lowercase();
                if self.modifiers.super_key() && text == "c" {
                    return match &self.kind {
                        Kind::Text { .. } => Action::CopyText,
                        Kind::Library => self
                            .selected
                            .or(self.hover)
                            .map_or(Action::None, Action::Copy),
                        Kind::Shots => Action::None,
                        Kind::Record | Kind::Exclude | Kind::Shelf | Kind::NoteEdit => Action::None,
                        Kind::Search
                        | Kind::Palette
                        | Kind::Market
                        | Kind::Guide
                        | Kind::Confirm => self
                            .clip_rows
                            .first()
                            .map_or(Action::None, |row| Action::CopySearch(row.index as u64)),
                        Kind::Clipboard => self
                            .selected
                            .or(self.hover)
                            .and_then(|v| self.clip_index(v))
                            .map_or(Action::None, Action::CopyClip),
                    };
                }
                if self.modifiers.super_key() && text == "w" {
                    return Action::Close;
                }
            }
            _ => {}
        }
        Action::None
    }

    pub(crate) fn is_text(&self) -> bool {
        matches!(self.kind, Kind::Text { .. })
    }

    pub(crate) fn set_text_modes(&mut self, continuous: bool, fixed: bool) {
        self.text_continuous = continuous;
        self.text_fixed = fixed;
    }

    pub(crate) fn text_modes(&self) -> (bool, bool) {
        (self.text_continuous, self.text_fixed)
    }

    pub(crate) fn set_text_body(&mut self, text: String) {
        if let Kind::Text { body } = &mut self.kind {
            *body = text;
            self.scroll = 0.0;
        }
    }

    /// 连续识别：把新结果接到已有文本后面，中间空一行。
    pub(crate) fn append_text(&mut self, text: String) {
        if let Kind::Text { body } = &mut self.kind {
            append_segment(body, &text);
            self.scroll = f32::MAX;
        }
    }

    pub(crate) fn body(&self) -> Option<&str> {
        match &self.kind {
            Kind::Text { body } => Some(body),
            Kind::Library
            | Kind::Shots
            | Kind::Record
            | Kind::Clipboard
            | Kind::Exclude
            | Kind::Shelf
            | Kind::NoteEdit
            | Kind::Search
            | Kind::Palette
            | Kind::Market
            | Kind::Guide
            | Kind::Confirm => None,
        }
    }

    /// 第 n 张贴图编码成 PNG 字节，拖拽和 Quick Look 共用。
    /// 晾衣绳卡片拖出：字节本来就已经是 PNG，直接落盘。
    fn drag_shelf(&self, index: usize) {
        let Some(path) = self.shelf_png(index) else {
            return;
        };
        if crate::drag::begin_file_from_window(&self.window, &path, Box::new(|_| {})) {
            tracing::debug!("晾衣绳拖出：{}", path.display());
        }
    }

    /// 拖出/预览要的临时 PNG：剪贴板里如果是 TIFF，就把缩略图转成 PNG 再落盘。
    fn shelf_png(&self, index: usize) -> Option<std::path::PathBuf> {
        let (_, bytes, png) = self.shelf_meta.get(index)?;
        if *png {
            return write_temp_png(bytes, index);
        }
        let image = self.images.get(index)?;
        #[allow(deprecated)]
        let encoded = image.encode_to_data(skia_safe::EncodedImageFormat::PNG)?;
        write_temp_png(encoded.as_bytes(), index)
    }

    fn shelf_quick_look(&self, index: usize) {
        let Some(path) = self.shelf_png(index) else {
            return;
        };
        let _ = std::process::Command::new("/usr/bin/qlmanage")
            .arg("-p")
            .arg(&path)
            .spawn();
    }

    #[allow(deprecated)]
    fn png_of_library(&self, index: usize) -> Option<Vec<u8>> {
        let image = self.images.get(index)?;
        // skia-safe 0.158 只留了旧的编码入口；这里的图都是 CPU 解码出来的光栅图。
        image
            .encode_to_data(skia_safe::EncodedImageFormat::PNG)
            .map(|data| data.as_bytes().to_vec())
    }

    /// ⌥ 拖：写一份临时 PNG，用文件 URL 起拖拽。
    fn drag_out(&self, index: usize) {
        let Some(png) = self.png_of_library(index) else {
            tracing::warn!("贴图 {index} 编码失败，拖拽取消");
            return;
        };
        let Some(path) = write_temp_png(&png, index) else {
            return;
        };
        if crate::drag::begin_file_from_window(&self.window, &path, Box::new(|_| {})) {
            tracing::debug!("贴图 {index} 开始拖出：{}", path.display());
        }
    }

    /// 空格：把这张写到临时文件，交给系统 Quick Look 预览。
    fn quick_look(&self, index: usize) {
        let Some(png) = self.png_of_library(index) else {
            return;
        };
        let Some(path) = write_temp_png(&png, index) else {
            return;
        };
        // qlmanage 就是 Quick Look 的服务端本体，和 Finder 里按空格是同一个窗口。
        let _ = std::process::Command::new("/usr/bin/qlmanage")
            .arg("-p")
            .arg(&path)
            .spawn();
        tracing::debug!("Quick Look：{}", path.display());
    }

    pub(crate) fn redraw(&self) {
        self.window.request_redraw();
    }
}

impl Drop for Panel {
    fn drop(&mut self) {
        self.window.set_visible(false);
        skia_safe::graphics::purge_all_caches();
    }
}

/// 把 PNG 落到缓存目录，返回路径。文件名带序号，Quick Look 的窗口标题好认。
fn write_temp_png(png: &[u8], index: usize) -> Option<std::path::PathBuf> {
    let home = std::env::var_os("HOME")?;
    let dir = std::path::PathBuf::from(home).join("Library/Caches/Fraqon/preview");
    std::fs::create_dir_all(&dir).ok()?;
    let stamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .ok()?
        .as_millis();
    let path = dir.join(format!("fraqon-{stamp}-{index}.png"));
    std::fs::write(&path, png).ok()?;
    Some(path)
}

/// `Frame` 的 RGBA → Skia `Image`。
///
/// 贴图库里每张图只留一份像素（`Data::new_copy` 复制一次），缩略图靠 Skia
/// 的采样在绘制时缩放，比在这里手写重采样省事。
fn image_of(frame: &Frame) -> Option<Image> {
    if !frame.is_consistent() || frame.size.width < 1.0 || frame.size.height < 1.0 {
        return None;
    }
    let info = ImageInfo::new(
        (frame.size.width as i32, frame.size.height as i32),
        ColorType::RGBA8888,
        AlphaType::Unpremul,
        None,
    );
    let pixels = Data::new_copy(&frame.rgba);
    images::raster_from_data(&info, pixels, frame.size.width as usize * 4)
}

/// 把窗口摆到光标所在显示器的正中间（winit 默认位置不可控）。
/// 无边框条只摆到「屏幕顶端居中」；滑下动画由 `slide_from_top` 接着做。
/// 主屏宽度（逻辑点）：晾衣绳要铺满整屏。
pub(crate) fn screen_height() -> f64 {
    use objc2::MainThreadMarker;
    use objc2_app_kit::NSScreen;
    let Some(mtm) = MainThreadMarker::new() else {
        return 0.0;
    };
    NSScreen::mainScreen(mtm).map_or(0.0, |screen| screen.frame().size.height)
}

/// 主屏的 Retina 缩放：托盘图标给的是物理像素，绳头要换成逻辑点。
pub(crate) fn screen_scale() -> f64 {
    use objc2::MainThreadMarker;
    use objc2_app_kit::NSScreen;
    let Some(mtm) = MainThreadMarker::new() else {
        return 2.0;
    };
    NSScreen::mainScreen(mtm).map_or(2.0, |screen| screen.backingScaleFactor())
}

pub(crate) fn screen_width() -> f64 {
    use objc2::MainThreadMarker;
    use objc2_app_kit::NSScreen;
    let Some(mtm) = MainThreadMarker::new() else {
        return SHELF_W;
    };
    NSScreen::mainScreen(mtm).map_or(SHELF_W, |screen| screen.frame().size.width)
}

/// 主屏顶部被菜单栏占掉的高度（逻辑点）。晾衣绳要从这条线下面开始，别盖住菜单栏。
pub(crate) fn top_inset() -> f64 {
    use objc2::MainThreadMarker;
    use objc2_app_kit::NSScreen;
    let Some(mtm) = MainThreadMarker::new() else {
        return 0.0;
    };
    let Some(screen) = NSScreen::mainScreen(mtm) else {
        return 0.0;
    };
    let frame = screen.frame();
    let visible = screen.visibleFrame();
    (frame.size.height - (visible.origin.y + visible.size.height)).max(0.0)
}

fn place_top_full(window: &winit::window::Window, h: f64) {
    use objc2::MainThreadMarker;
    use objc2_app_kit::NSScreen;
    use winit::raw_window_handle::{HasWindowHandle, RawWindowHandle};

    let Ok(handle) = window.window_handle() else {
        return;
    };
    let RawWindowHandle::AppKit(handle) = handle.as_raw() else {
        return;
    };
    // SAFETY: 句柄由 winit 提供、窗口存活；主线程调用。
    let view = unsafe { &*handle.ns_view.as_ptr().cast::<objc2_app_kit::NSView>() };
    let Some(ns_window) = view.window() else {
        return;
    };
    let Some(mtm) = MainThreadMarker::new() else {
        return;
    };
    let Some(screen) = NSScreen::mainScreen(mtm) else {
        return;
    };
    let frame = screen.frame();
    let visible = screen.visibleFrame();
    let inset = (frame.size.height - (visible.origin.y + visible.size.height)).max(0.0);
    ns_window.setFrame_display(
        NSRect::new(
            NSPoint::new(
                frame.origin.x,
                frame.origin.y + frame.size.height - inset - h,
            ),
            NSSize::new(frame.size.width, h),
        ),
        false,
    );
    // 晾衣绳整窗透明，窗口阴影只会沿着 1512×216 的框画一圈灰边，关掉。
    ns_window.setHasShadow(false);
    // 摆好之后再确一次透明：AppKit 在首次布局时会把窗口底色补回来。
    ns_window.setOpaque(false);
    ns_window.setBackgroundColor(Some(&objc2_app_kit::NSColor::clearColor()));
    view.setWantsLayer(true);
    if let Some(layer) = view.layer() {
        layer.setOpaque(false);
        layer.setBackgroundColor(Some(&objc2_app_kit::NSColor::clearColor().CGColor()));
    }
}

#[allow(dead_code)]
fn place_top_center(window: &winit::window::Window, w: f64, h: f64) {
    use objc2::MainThreadMarker;
    use objc2_app_kit::NSScreen;
    use winit::raw_window_handle::{HasWindowHandle, RawWindowHandle};

    let Ok(handle) = window.window_handle() else {
        return;
    };
    let RawWindowHandle::AppKit(handle) = handle.as_raw() else {
        return;
    };
    // SAFETY: 句柄由 winit 提供、窗口存活；主线程调用。
    let view = unsafe { &*handle.ns_view.as_ptr().cast::<objc2_app_kit::NSView>() };
    let Some(ns_window) = view.window() else {
        return;
    };
    let Some(mtm) = MainThreadMarker::new() else {
        return;
    };
    let Some(screen) = NSScreen::mainScreen(mtm) else {
        return;
    };
    let frame = screen.frame();
    let x = frame.origin.x + (frame.size.width - w) / 2.0;
    let y = frame.origin.y + frame.size.height - h;
    ns_window.setFrame_display(NSRect::new(NSPoint::new(x, y), NSSize::new(w, h)), false);
}

/// 贴到光标所在屏的右下角（让开 Dock）。录屏缩略图像系统预览一样落在角落。
fn place_bottom_right(window: &winit::window::Window, w: f64, h: f64) {
    use objc2::MainThreadMarker;
    use objc2_app_kit::NSScreen;
    use winit::raw_window_handle::{HasWindowHandle, RawWindowHandle};

    let Ok(handle) = window.window_handle() else {
        return;
    };
    let RawWindowHandle::AppKit(handle) = handle.as_raw() else {
        return;
    };
    // SAFETY: 句柄由 winit 提供、窗口存活；主线程调用。
    let view = unsafe { &*handle.ns_view.as_ptr().cast::<objc2_app_kit::NSView>() };
    let Some(ns_window) = view.window() else {
        return;
    };
    let Some(mtm) = MainThreadMarker::new() else {
        return;
    };
    let Some(screen) = NSScreen::mainScreen(mtm) else {
        return;
    };
    let visible = screen.visibleFrame();
    let x = visible.origin.x + visible.size.width - w - 20.0;
    let y = visible.origin.y + 20.0;
    ns_window.setFrame_display(NSRect::new(NSPoint::new(x, y), NSSize::new(w, h)), false);
    ns_window.setOpaque(false);
    ns_window.setBackgroundColor(Some(&objc2_app_kit::NSColor::clearColor()));
}

fn center_on_cursor(event_loop: &ActiveEventLoop, window: &Window, w: f64, h: f64) {
    let cursor = crate::output::cursor_position();
    let monitors = event_loop.available_monitors().collect::<Vec<_>>();
    let monitor = monitors
        .iter()
        .find(|m| {
            let scale = m.scale_factor();
            let pos = m.position();
            let size = m.size();
            let (ox, oy) = (pos.x as f64 / scale, pos.y as f64 / scale);
            let (mw, mh) = (size.width as f64 / scale, size.height as f64 / scale);
            cursor.0 >= ox && cursor.0 < ox + mw && cursor.1 >= oy && cursor.1 < oy + mh
        })
        .or_else(|| monitors.first())
        .map(|m| (m.position(), m.size(), m.scale_factor()));
    let Some((pos, size, scale)) = monitor else {
        return;
    };
    let ox = pos.x as f64 / scale;
    let oy = pos.y as f64 / scale;
    let mw = size.width as f64 / scale;
    let mh = size.height as f64 / scale;
    let x = ox + (mw - w) / 2.0;
    let y = oy + (mh - h) / 2.0;
    window.set_outer_position(PhysicalPosition::new(
        (x * scale).round() as i32,
        (y * scale).round() as i32,
    ));
}

fn raise_level(window: &Window) {
    use objc2::MainThreadMarker;
    use objc2_app_kit::{NSStatusWindowLevel, NSView};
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
    // SAFETY: 主线程，窗口存活。
    unsafe {
        let view = &*handle.ns_view.as_ptr().cast::<NSView>();
        if let Some(ns_window) = view.window() {
            ns_window.setLevel(NSStatusWindowLevel);
        }
    }
}

/// 只上屏、不抢前台：菜单栏和当前 App 都不变，像 Tendedero 那样挂在桌面上。
fn show_passive(window: &Window) {
    use objc2_app_kit::NSView;
    use winit::raw_window_handle::{HasWindowHandle, RawWindowHandle};

    let Ok(handle) = window.window_handle() else {
        return;
    };
    let RawWindowHandle::AppKit(handle) = handle.as_raw() else {
        return;
    };
    // SAFETY: 主线程，窗口存活。
    unsafe {
        let view = &*handle.ns_view.as_ptr().cast::<NSView>();
        if let Some(ns_window) = view.window() {
            ns_window.orderFrontRegardless();
        }
    }
}

/// 让窗口点得动又不激活 App：加 `NonactivatingPanel` 位。
pub(crate) fn set_nonactivating(window: &Window) {
    use objc2_app_kit::{NSView, NSWindowStyleMask};
    use winit::raw_window_handle::{HasWindowHandle, RawWindowHandle};

    let Ok(handle) = window.window_handle() else {
        return;
    };
    let RawWindowHandle::AppKit(handle) = handle.as_raw() else {
        return;
    };
    // SAFETY: 主线程，窗口存活。
    unsafe {
        let view = &*handle.ns_view.as_ptr().cast::<NSView>();
        if let Some(ns_window) = view.window() {
            ns_window.setStyleMask(ns_window.styleMask() | NSWindowStyleMask::NonactivatingPanel);
        }
    }
}

/// 滚轮后的新偏移：上下都必须夹在可滚动范围内。
/// 只夹下界会在底部继续滚动时产生一张越界帧，下一帧再弹回，看起来就是抖动。
fn scrolled_offset(current: f32, delta: f32, max: f32) -> f32 {
    (current + delta).clamp(0.0, max)
}

/// 连续识别的多段文本共用一个正文区：段与段之间插一条横线，
/// 既保留视觉分隔，也不会把两段识别结果粘成一句。
fn append_segment(body: &mut String, text: &str) {
    if !body.is_empty() {
        body.push_str("\n\n────────\n");
    }
    body.push_str(text.trim());
}

#[cfg(test)]
mod tests {
    use super::{append_segment, scrolled_offset};

    #[test]
    fn scroll_beyond_bottom_is_clamped_in_the_same_frame() {
        assert_eq!(scrolled_offset(100.0, 20.0, 100.0), 100.0);
        assert_eq!(scrolled_offset(0.0, -20.0, 100.0), 0.0);
        assert_eq!(scrolled_offset(50.0, 10.0, 100.0), 60.0);
    }

    #[test]
    fn appended_segments_are_separated_and_trimmed() {
        let mut body = String::new();
        append_segment(&mut body, "第一段\n");
        append_segment(&mut body, "\n第二段");
        assert_eq!(body, "第一段\n\n────────\n第二段");
    }

    #[test]
    fn first_segment_has_no_leading_divider() {
        let mut body = String::new();
        append_segment(&mut body, "  只有一段  ");
        assert_eq!(body, "只有一段");
    }
}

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
        #[allow(deprecated)]
        let app = NSApplication::sharedApplication(mtm);
        // 菜单栏应用（LSUIElement）默认是 accessory，系统不给它键盘焦点；
        // 编辑便签这种要打字的窗得临时转成 regular 才能收到按键，关窗时再退回去。
        #[allow(deprecated)]
        app.setActivationPolicy(objc2_app_kit::NSApplicationActivationPolicy::Regular);
        let running = objc2_app_kit::NSRunningApplication::currentApplication();
        #[allow(deprecated)]
        running.activateWithOptions(
            objc2_app_kit::NSApplicationActivationOptions::ActivateIgnoringOtherApps,
        );
        // `activate()` 在后台进程里常被系统忽略，先按老接口强行抢一次前台，
        // 否则面板弹出来时焦点还在别的 App 上，第一次点击只能用来激活。
        #[allow(deprecated)]
        app.activateIgnoringOtherApps(true);
    }
}
