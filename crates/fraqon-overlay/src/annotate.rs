//! 标注绘制：图形、文字、工具栏。
//!
//! 覆盖层与导出共用这里的绘制函数——同一份代码画在窗口上就是预览，画在导出
//! 画布上就是成品，不存在「预览对了、存出来不一样」。
//!
//! 坐标约定：调用方负责把画布平移到选区原点并按 `scale` 缩放，这里收到的
//! 都是逻辑点。

use fraqon_config::DEFAULT_TOOL_KEYS;
use fraqon_core::geometry::{Logical, Point};
use fraqon_core::{Shape, TextDraft, Tool};
use fraqon_ui::{Color, Radius, Theme};
use skia_safe::{Canvas, Font, FontMgr, FontStyle, Paint, PaintStyle, PathBuilder, Rect};

/// 工具栏按钮。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ToolbarButton {
    Select,
    Rect,
    Ellipse,
    Arrow,
    Text,
    Pen,
    Highlight,
    Mosaic,
    Step,
    Undo,
    Redo,
    Drag,
    SaveAs,
    Pin,
    Ocr,
    Done,
    Cancel,
}

/// 绘图工具的数字键顺序：1 矩形、2 椭圆、3 文字、4 箭头、5 画笔、6 荧光笔、7 马赛克。
pub const TOOL_ORDER: [ToolbarButton; 7] = [
    ToolbarButton::Rect,
    ToolbarButton::Ellipse,
    ToolbarButton::Text,
    ToolbarButton::Arrow,
    ToolbarButton::Pen,
    ToolbarButton::Highlight,
    ToolbarButton::Mosaic,
];

impl ToolbarButton {
    /// 这个按钮代表哪个工具；动作类按钮返回 `None`。
    pub fn tool(self) -> Option<Tool> {
        match self {
            ToolbarButton::Select => Some(Tool::Select),
            ToolbarButton::Rect => Some(Tool::Rect),
            ToolbarButton::Ellipse => Some(Tool::Ellipse),
            ToolbarButton::Arrow => Some(Tool::Arrow),
            ToolbarButton::Text => Some(Tool::Text),
            ToolbarButton::Pen => Some(Tool::Pen),
            ToolbarButton::Highlight => Some(Tool::Highlight),
            ToolbarButton::Mosaic => Some(Tool::Mosaic),
            ToolbarButton::Step => Some(Tool::Step),
            _ => None,
        }
    }
}

impl ToolbarButton {
    /// 悬停提示里显示的名字。带「工具」后缀的只有画图类，动作类就是动作本身。
    pub fn label(self) -> &'static str {
        match self {
            ToolbarButton::Select => "选择工具",
            ToolbarButton::Rect => "矩形工具",
            ToolbarButton::Ellipse => "椭圆工具",
            ToolbarButton::Arrow => "箭头工具",
            ToolbarButton::Text => "文字工具",
            ToolbarButton::Pen => "画笔工具",
            ToolbarButton::Highlight => "荧光笔工具",
            ToolbarButton::Mosaic => "马赛克工具",
            ToolbarButton::Step => "步骤标注工具",
            ToolbarButton::Undo => "撤销",
            ToolbarButton::Redo => "重做",
            ToolbarButton::Drag => "拖出到其他应用",
            ToolbarButton::SaveAs => "另存为",
            ToolbarButton::Pin => "贴图",
            ToolbarButton::Ocr => "OCR 识别",
            ToolbarButton::Done => "完成",
            ToolbarButton::Cancel => "取消",
        }
    }

    /// 悬停提示里那个键帽。没有快捷键的动作就不画第二行。
    ///
    /// 绘图工具的数字键来自偏好（`tool_keys`），其余动作是写死的修饰键组合。
    pub fn shortcut(self, tool_keys: &str) -> Option<String> {
        let digit = |index: usize| {
            tool_keys
                .chars()
                .nth(index)
                .or_else(|| DEFAULT_TOOL_KEYS.chars().nth(index))
                .map(|c| c.to_string())
        };
        match self {
            ToolbarButton::Select => Some("V".to_owned()),
            ToolbarButton::Rect => digit(0),
            ToolbarButton::Ellipse => digit(1),
            ToolbarButton::Text => digit(2),
            ToolbarButton::Arrow => digit(3),
            ToolbarButton::Pen => digit(4),
            ToolbarButton::Highlight => digit(5),
            ToolbarButton::Mosaic => digit(6),
            ToolbarButton::Undo => Some("Cmd Z".to_owned()),
            ToolbarButton::Redo => Some("Shift Cmd Z".to_owned()),
            ToolbarButton::Drag => None,
            ToolbarButton::SaveAs => None,
            ToolbarButton::Pin => Some("P".to_owned()),
            ToolbarButton::Step | ToolbarButton::Ocr => None,
            ToolbarButton::Done => Some("Enter".to_owned()),
            ToolbarButton::Cancel => Some("Esc".to_owned()),
        }
    }

    /// 这个按钮在 `tool_keys` 里的下标（只有绘图工具才有）。
    pub fn key_index(self) -> Option<usize> {
        match self {
            ToolbarButton::Rect => Some(0),
            ToolbarButton::Ellipse => Some(1),
            ToolbarButton::Text => Some(2),
            ToolbarButton::Arrow => Some(3),
            ToolbarButton::Pen => Some(4),
            ToolbarButton::Highlight => Some(5),
            ToolbarButton::Mosaic => Some(6),
            _ => None,
        }
    }
}

/// 编辑态的一帧快照。由 app 每帧填，避免渲染器反向依赖应用状态。
#[derive(Clone, Debug)]
pub struct AnnotateView {
    /// 逻辑点 → 物理像素的比例（Retina 是 2）。
    pub scale: f32,
    pub shapes: Vec<Shape>,
    pub draft: Option<Shape>,
    pub text: Option<TextDraft>,
    pub tool: Tool,
    pub can_undo: bool,
    pub can_redo: bool,
    /// 选择工具当前点中的那条标注。
    pub selected: Option<usize>,
    /// 当前偏好里的七个数字键，提示卡的键帽按它显示。
    pub tool_keys: String,
    /// 当前线宽 / 字号。
    pub stroke: f32,
    /// 当前颜色（含透明度）。
    pub color: fraqon_core::annotate::Rgba,
    /// 形状是否填充内部。
    pub fill: bool,
    /// 矩形是否圆角。
    pub round: bool,
    /// 荧光笔笔头是否为椭圆。
    pub highlight_round: bool,
    /// 二级样式菜单是否展开。
    pub style_open: bool,
}

/// 二级菜单里的一个可点击项。
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum StyleHit {
    Stroke(f32),
    TextSize(f32),
    Opacity(u8),
    Color(fraqon_core::annotate::Rgba),
    /// 打开系统取色器。
    ColorPicker,
    ToggleFill,
    ToggleRound,
    ToggleHighlightRound,
}

/// 二级菜单里的颜色盘，沿用系统强调色的高饱和版本。
pub const STYLE_COLORS: [fraqon_core::annotate::Rgba; 5] = [
    [255, 59, 48, 255],
    [255, 45, 85, 255],
    [0, 122, 255, 255],
    [255, 204, 0, 255],
    [52, 199, 89, 255],
];

const STYLE_W: f32 = 308.0;
const STYLE_H: f32 = 70.0;
const STYLE_GAP: f32 = 5.0;
/// 二级菜单整体缩到设计尺寸的 88%，贴着工具条但不抢画面。
const STYLE_SCALE: f32 = 0.88;

pub fn style_menu_rect(viewport_w: f32, viewport_h: f32, selection: Rect) -> Rect {
    let bar = toolbar_bar(viewport_w, viewport_h, selection);
    let w = (STYLE_W * STYLE_SCALE).min((viewport_w - 16.0).max(1.0));
    let h = STYLE_H * STYLE_SCALE;
    let x = bar.left().clamp(8.0, (viewport_w - w - 8.0).max(8.0));
    let below = bar.bottom() + STYLE_GAP;
    let above = bar.top() - STYLE_GAP - h;
    let y = if below + h <= viewport_h - 8.0 {
        below
    } else {
        above.max(8.0)
    };
    Rect::from_xywh(x, y, w, h)
}

fn slider_track(menu: Rect, row: usize) -> Rect {
    Rect::from_xywh(
        menu.left() + 58.0,
        menu.top() + 22.0 + row as f32 * 24.0,
        76.0,
        3.0,
    )
}

fn style_color_rect(menu: Rect, index: usize) -> Rect {
    let sw = 20.0;
    let gap = 8.0;
    let col = index % 3;
    let row = index / 3;
    Rect::from_xywh(
        menu.left() + 168.0 + col as f32 * (sw + gap),
        menu.top() + 12.0 + row as f32 * 26.0,
        sw,
        sw,
    )
}

fn style_toggle_rect(menu: Rect, row: usize) -> Rect {
    Rect::from_xywh(
        menu.left() + 256.0,
        menu.top() + 16.0 + row as f32 * 28.0,
        40.0,
        16.0,
    )
}

fn slider_style(row: usize, t: f32, tool: Tool) -> StyleHit {
    if row == 0 {
        if tool == Tool::Text {
            StyleHit::TextSize(
                fraqon_core::annotate::MIN_TEXT_SIZE
                    + (fraqon_core::annotate::MAX_TEXT_SIZE - fraqon_core::annotate::MIN_TEXT_SIZE)
                        * t,
            )
        } else if tool == Tool::Step {
            StyleHit::Stroke(
                fraqon_core::annotate::MIN_STEP_SIZE
                    + (fraqon_core::annotate::MAX_STEP_SIZE - fraqon_core::annotate::MIN_STEP_SIZE)
                        * t,
            )
        } else {
            StyleHit::Stroke(1.0 + 23.0 * t)
        }
    } else {
        if tool == Tool::Highlight {
            // 荧光笔显示「不透明度」：往右更实，和参考的习惯一致。
            StyleHit::Opacity((t * 255.0).round() as u8)
        } else {
            // 其它工具显示「透明度」：往右更透明。
            StyleHit::Opacity(((1.0 - t) * 255.0).round() as u8)
        }
    }
}

/// 拖动滑杆时按横坐标求值。拖出两端也按 0..1 夹住，这是滑杆该有的手感。
pub fn style_slider_value(
    viewport_w: f32,
    viewport_h: f32,
    selection: Rect,
    row: usize,
    px: f32,
    tool: Tool,
) -> Option<StyleHit> {
    let menu_screen = style_menu_rect(viewport_w, viewport_h, selection);
    let local_x = (px - menu_screen.left()) / STYLE_SCALE;
    let track = slider_track(Rect::from_xywh(0.0, 0.0, STYLE_W, STYLE_H), row);
    let t = ((local_x - track.left()) / track.width()).clamp(0.0, 1.0);
    Some(slider_style(row, t, tool))
}

/// 命中二级菜单。返回具体操作；点在菜单空白处返回 `None` 但调用方仍应吞掉这次点击。
pub fn hit_style_menu(
    viewport_w: f32,
    viewport_h: f32,
    selection: Rect,
    (px, py): (f32, f32),
    tool: Tool,
    _current: f32,
) -> Option<StyleHit> {
    let menu_screen = style_menu_rect(viewport_w, viewport_h, selection);
    if px < menu_screen.left()
        || px > menu_screen.right()
        || py < menu_screen.top()
        || py > menu_screen.bottom()
    {
        return None;
    }
    // 换算回菜单内部的设计坐标。
    let px = (px - menu_screen.left()) / STYLE_SCALE;
    let py = (py - menu_screen.top()) / STYLE_SCALE;
    let menu = Rect::from_xywh(0.0, 0.0, STYLE_W, STYLE_H);
    // 颜色盘下方是「实心 / 圆角」开关。椭圆没有圆角，箭头和画笔也不适用。
    if matches!(tool, Tool::Rect | Tool::Ellipse) {
        let fill_rect = style_toggle_rect(menu, 0);
        if px >= fill_rect.left()
            && px <= fill_rect.right()
            && py >= fill_rect.top()
            && py <= fill_rect.bottom()
        {
            return Some(StyleHit::ToggleFill);
        }
    }
    if tool == Tool::Highlight {
        let cap_rect = style_toggle_rect(menu, 0);
        if px >= cap_rect.left()
            && px <= cap_rect.right()
            && py >= cap_rect.top()
            && py <= cap_rect.bottom()
        {
            return Some(StyleHit::ToggleHighlightRound);
        }
    }
    if tool == Tool::Rect {
        let round_rect = style_toggle_rect(menu, 1);
        if px >= round_rect.left()
            && px <= round_rect.right()
            && py >= round_rect.top()
            && py <= round_rect.bottom()
        {
            return Some(StyleHit::ToggleRound);
        }
    }
    for row in 0..2 {
        let track = slider_track(menu, row);
        let hit = Rect::from_xywh(
            track.left() - 6.0,
            track.top() - 8.0,
            track.width() + 12.0,
            19.0,
        );
        if px >= hit.left() && px <= hit.right() && py >= hit.top() && py <= hit.bottom() {
            let t = ((px - track.left()) / track.width()).clamp(0.0, 1.0);
            return Some(slider_style(row, t, tool));
        }
    }
    // 与绘制保持同一套几何：两排四列，缩小后放在滑杆右侧。
    for (i, color) in STYLE_COLORS.iter().enumerate() {
        let r = style_color_rect(menu, i);
        if px >= r.left() && px <= r.right() && py >= r.top() && py <= r.bottom() {
            return Some(StyleHit::Color(*color));
        }
    }
    let r = style_color_rect(menu, STYLE_COLORS.len());
    if px >= r.left() && px <= r.right() && py >= r.top() && py <= r.bottom() {
        return Some(StyleHit::ColorPicker);
    }
    None
}

pub fn style_menu_contains(
    viewport_w: f32,
    viewport_h: f32,
    selection: Rect,
    at: (f32, f32),
) -> bool {
    let menu = style_menu_rect(viewport_w, viewport_h, selection);
    at.0 >= menu.left() && at.0 <= menu.right() && at.1 >= menu.top() && at.1 <= menu.bottom()
}

const BTN: f32 = 34.0;
// 悬停提示卡
const TOOLTIP_RADIUS: f32 = 10.0;
const TOOLTIP_PAD_X: f32 = 12.0;
const TOOLTIP_PAD_Y: f32 = 9.0;
const TOOLTIP_TITLE_H: f32 = 19.0;
const TOOLTIP_ROW_GAP: f32 = 6.0;
const TOOLTIP_KEY_H: f32 = 18.0;
const TOOLTIP_KEY_PAD_X: f32 = 5.0;
const TOOLTIP_KEY_GAP: f32 = 8.0;
const GAP: f32 = 6.0;
const PAD: f32 = 6.0;
/// 工具栏整体缩到设计尺寸的三分之二。所有几何都按设计值排，
/// 绘制与命中时统一乘这个系数，图标和提示卡一起等比缩小。
pub const TOOLBAR_SCALE: f32 = 2.0 / 3.0;

fn buttons() -> [ToolbarButton; 17] {
    [
        ToolbarButton::Select,
        ToolbarButton::Rect,
        ToolbarButton::Ellipse,
        ToolbarButton::Text,
        ToolbarButton::Arrow,
        ToolbarButton::Pen,
        ToolbarButton::Highlight,
        ToolbarButton::Mosaic,
        ToolbarButton::Step,
        ToolbarButton::Undo,
        ToolbarButton::Redo,
        ToolbarButton::Drag,
        ToolbarButton::SaveAs,
        ToolbarButton::Pin,
        ToolbarButton::Ocr,
        ToolbarButton::Done,
        ToolbarButton::Cancel,
    ]
}

fn button_width(button: ToolbarButton) -> f32 {
    match button {
        ToolbarButton::Drag | ToolbarButton::Pin => 52.0,
        _ => BTN,
    }
}

/// 屏幕上沿的安全区：菜单栏 + 刘海。工具栏翻到选区上方时不能进这块，
/// 否则会被刘海和菜单栏压住。
pub const SAFE_TOP: f32 = 34.0;
/// 屏幕下沿的安全区，给 Dock 留一点。
pub const SAFE_BOTTOM: f32 = 16.0;

fn toolbar_base_size() -> (f32, f32) {
    let w = PAD * 2.0
        + buttons().iter().map(|b| button_width(*b)).sum::<f32>()
        + GAP * (buttons().len() as f32 - 1.0);
    (w, BTN + PAD * 2.0)
}

/// 工具栏外框（显示坐标，已按 2/3 缩放）。
///
/// 三条优先级：选区下方 → 选区上方（且不进刘海/菜单栏）→ 贴屏幕底部。
/// 最后一条是为了「上方也不安全」的极端情况（选区几乎顶到刘海又不高），
/// 这时候宁可把工具栏放到屏幕最下面，也不能压在刘海下。
pub fn toolbar_bar(viewport_w: f32, viewport_h: f32, selection: Rect) -> Rect {
    let (base_w, base_h) = toolbar_base_size();
    let width = base_w * TOOLBAR_SCALE;
    let height = base_h * TOOLBAR_SCALE;
    let bottom_limit = viewport_h - SAFE_BOTTOM;
    let below = selection.bottom() + 12.0 * TOOLBAR_SCALE;
    let above = selection.top() - 12.0 * TOOLBAR_SCALE - height;
    let y = if below + height <= bottom_limit {
        below
    } else if above >= SAFE_TOP {
        above
    } else {
        (bottom_limit - height).max(SAFE_TOP)
    };
    let x = ((selection.left() + selection.right()) / 2.0 - width / 2.0)
        .clamp(8.0, (viewport_w - width - 8.0).max(8.0));
    Rect::from_xywh(
        x.max(8.0),
        y.max(SAFE_TOP),
        width.min(viewport_w - 16.0).max(1.0),
        height,
    )
}

/// 命中测试：返回按钮与它自己的矩形。
pub fn hit_toolbar(
    viewport_w: f32,
    viewport_h: f32,
    selection: Rect,
    (px, py): (f32, f32),
) -> Option<ToolbarButton> {
    let bar = toolbar_bar(viewport_w, viewport_h, selection);
    let mut x = bar.left() + PAD * TOOLBAR_SCALE;
    let y = bar.top() + PAD * TOOLBAR_SCALE;
    for button in buttons() {
        let w = button_width(button) * TOOLBAR_SCALE;
        let rect = Rect::from_xywh(x, y, w, BTN * TOOLBAR_SCALE);
        if px >= rect.left() && px < rect.right() && py >= rect.top() && py < rect.bottom() {
            return Some(button);
        }
        x += w + GAP * TOOLBAR_SCALE;
    }
    None
}

/// 画工具栏。
pub fn draw_toolbar(
    canvas: &Canvas,
    viewport_w: f32,
    viewport_h: f32,
    selection: Rect,
    theme: Theme,
    view: &AnnotateView,
    hover: Option<ToolbarButton>,
) {
    // 画布是物理像素，工具条按逻辑点设计，这里统一缩放一次，
    // 布局与命中测试（hit_toolbar，逻辑点）才能对齐。
    let s = view.scale.max(0.1);
    let viewport_w = viewport_w / s;
    let viewport_h = viewport_h / s;
    let selection = Rect::from_ltrb(
        selection.left / s,
        selection.top / s,
        selection.right / s,
        selection.bottom / s,
    );
    canvas.save();
    canvas.scale((s, s));
    draw_toolbar_scaled(
        canvas, viewport_w, viewport_h, selection, theme, view, hover,
    );
    if view.style_open {
        draw_style_menu(canvas, viewport_w, viewport_h, selection, theme, view);
    }
    canvas.restore();
}

fn draw_checkbox(canvas: &Canvas, (x, y): (f32, f32), label: &str, on: bool, theme: Theme) {
    let box_rect = Rect::from_xywh(x, y, 13.0, 13.0);
    let mut fill = Paint::default();
    fill.set_anti_alias(true);
    fill.set_color(skia_color(if on { theme.accent } else { theme.surface }));
    canvas.draw_round_rect(box_rect, 3.0, 3.0, &fill);
    let mut edge = Paint::default();
    edge.set_anti_alias(true);
    edge.set_style(PaintStyle::Stroke);
    edge.set_stroke_width(1.0);
    edge.set_color(skia_color(if on { theme.accent } else { theme.border }));
    canvas.draw_round_rect(box_rect, 3.0, 3.0, &edge);
    if on {
        let mut check = Paint::default();
        check.set_anti_alias(true);
        check.set_style(PaintStyle::Stroke);
        check.set_stroke_width(1.6);
        check.set_color(skia_color(Color::rgb(255, 255, 255)));
        canvas.draw_line(
            (box_rect.left() + 2.5, box_rect.top() + 6.5),
            (box_rect.left() + 5.5, box_rect.top() + 9.5),
            &check,
        );
        canvas.draw_line(
            (box_rect.left() + 5.5, box_rect.top() + 9.5),
            (box_rect.left() + 10.5, box_rect.top() + 3.5),
            &check,
        );
    }
    let font = ui_font(10.5, false);
    let mut text = Paint::default();
    text.set_anti_alias(true);
    text.set_color(skia_color(theme.text_primary));
    canvas.draw_str(label, (x + 18.0, y + 10.0), &font, &text);
}

fn draw_style_menu(
    canvas: &Canvas,
    viewport_w: f32,
    viewport_h: f32,
    selection: Rect,
    theme: Theme,
    view: &AnnotateView,
) {
    use fraqon_core::annotate::{MAX_TEXT_SIZE, MIN_TEXT_SIZE};
    let menu_screen = style_menu_rect(viewport_w, viewport_h, selection);
    // 内部仍按 392×128 设计尺寸绘制，整体缩放后命中与视觉共用同一套几何。
    canvas.save();
    canvas.translate((menu_screen.left(), menu_screen.top()));
    canvas.scale((STYLE_SCALE, STYLE_SCALE));
    let menu = Rect::from_xywh(0.0, 0.0, STYLE_W, STYLE_H);
    let mut bg = Paint::default();
    bg.set_anti_alias(true);
    bg.set_color(skia_color(theme.surface_raised));
    canvas.draw_round_rect(menu, Radius::MD as f32, Radius::MD as f32, &bg);
    bg.set_style(PaintStyle::Stroke);
    bg.set_stroke_width(1.0);
    bg.set_color(skia_color(theme.border.with_alpha(160)));
    canvas.draw_round_rect(menu, Radius::MD as f32, Radius::MD as f32, &bg);

    let font = ui_font(11.0, false);
    let title = ui_font(11.0, false);
    let text_paint = |color: Color| {
        let mut p = Paint::default();
        p.set_anti_alias(true);
        p.set_color(skia_color(color));
        p
    };
    let primary = text_paint(theme.text_primary);
    let secondary = text_paint(theme.text_secondary);

    let label = if view.tool == Tool::Text {
        "字号"
    } else if matches!(view.tool, Tool::Highlight | Tool::Step) {
        "大小"
    } else {
        "粗细"
    };
    canvas.draw_str(
        label,
        (menu.left() + 10.0, menu.top() + 26.0),
        &title,
        &secondary,
    );
    let value = if view.tool == Tool::Text {
        format!("{:.0}", view.stroke)
    } else {
        format!("{:.1}", view.stroke)
            .trim_end_matches(".0")
            .to_owned()
    };
    canvas.draw_str(
        &value,
        (menu.left() + 140.0, menu.top() + 26.0),
        &font,
        &primary,
    );

    // 线宽滑杆
    for (row, valid) in [(0usize, true), (1usize, true)] {
        let track = slider_track(menu, row);
        let mut p = Paint::default();
        p.set_anti_alias(true);
        p.set_color(skia_color(theme.border.with_alpha(180)));
        canvas.draw_round_rect(track, 1.5, 1.5, &p);
        let t = if row == 0 {
            if view.tool == Tool::Text {
                ((view.stroke - MIN_TEXT_SIZE) / (MAX_TEXT_SIZE - MIN_TEXT_SIZE)).clamp(0.0, 1.0)
            } else if view.tool == Tool::Step {
                ((view.stroke - fraqon_core::annotate::MIN_STEP_SIZE)
                    / (fraqon_core::annotate::MAX_STEP_SIZE - fraqon_core::annotate::MIN_STEP_SIZE))
                    .clamp(0.0, 1.0)
            } else {
                ((view.stroke - 1.0) / 23.0).clamp(0.0, 1.0)
            }
        } else if view.tool == Tool::Highlight {
            // 荧光笔是「不透明度」：alpha 越大，拇指越靠右。
            f32::from(view.color[3]) / 255.0
        } else {
            // 其它工具是「透明度」：alpha 越大越不透明，拇指越靠左。
            1.0 - f32::from(view.color[3]) / 255.0
        };
        let thumb = (track.left() + track.width() * t, track.top() + 1.5);
        p.set_color(skia_color(if valid {
            theme.accent
        } else {
            theme.text_secondary
        }));
        canvas.draw_circle(thumb, 5.5, &p);
    }
    let opacity_label = if view.tool == Tool::Highlight {
        "不透明度"
    } else {
        "透明度"
    };
    canvas.draw_str(
        opacity_label,
        (menu.left() + 10.0, menu.top() + 50.0),
        &title,
        &secondary,
    );
    let opacity_value = if view.tool == Tool::Highlight {
        f32::from(view.color[3]) / 255.0 * 100.0
    } else {
        100.0 - f32::from(view.color[3]) / 255.0 * 100.0
    };
    canvas.draw_str(
        &format!("{opacity_value:.0}"),
        (menu.left() + 140.0, menu.top() + 50.0),
        &font,
        &primary,
    );

    // 颜色盘：五个默认色 + 一个取色器，三列两排圆点。
    for (i, color) in STYLE_COLORS.iter().enumerate() {
        let r = style_color_rect(menu, i);
        let mut fill = Paint::default();
        fill.set_anti_alias(true);
        fill.set_color(skia_color(rgba(*color)));
        canvas.draw_circle((r.center_x(), r.center_y()), r.width() / 2.0, &fill);
        if color[..3] == view.color[..3] {
            let mut ring = Paint::default();
            ring.set_anti_alias(true);
            ring.set_style(PaintStyle::Stroke);
            ring.set_stroke_width(2.0);
            ring.set_color(skia_color(theme.text_primary));
            canvas.draw_circle((r.center_x(), r.center_y()), r.width() / 2.0 + 2.0, &ring);
        }
    }

    // 取色器：彩虹圆盘 + 右下角蓝色吸管角标。
    let picker = style_color_rect(menu, STYLE_COLORS.len());
    const WHEEL: [fraqon_core::annotate::Rgba; 6] = [
        [255, 59, 48, 255],
        [255, 149, 0, 255],
        [255, 204, 0, 255],
        [52, 199, 89, 255],
        [0, 122, 255, 255],
        [175, 82, 222, 255],
    ];
    for (k, color) in WHEEL.iter().enumerate() {
        let mut p = Paint::default();
        p.set_anti_alias(true);
        p.set_color(skia_color(rgba(*color)));
        canvas.draw_arc(picker, -90.0 + k as f32 * 60.0, 60.0, true, &p);
    }
    let mut rim = Paint::default();
    rim.set_anti_alias(true);
    rim.set_style(PaintStyle::Stroke);
    rim.set_stroke_width(1.0);
    rim.set_color(skia_color(theme.border));
    canvas.draw_circle(
        (picker.center_x(), picker.center_y()),
        picker.width() / 2.0,
        &rim,
    );
    let badge = Rect::from_xywh(picker.right() - 8.0, picker.bottom() - 8.0, 12.0, 12.0);
    let mut badge_fill = Paint::default();
    badge_fill.set_anti_alias(true);
    badge_fill.set_color(skia_color(theme.accent));
    canvas.draw_circle((badge.center_x(), badge.center_y()), 6.0, &badge_fill);
    let mut drip = Paint::default();
    drip.set_anti_alias(true);
    drip.set_style(PaintStyle::Stroke);
    drip.set_stroke_width(1.5);
    drip.set_color(skia_color(rgba([255, 255, 255, 255])));
    canvas.draw_line(
        (badge.center_x() - 2.8, badge.center_y() + 2.8),
        (badge.center_x() + 2.4, badge.center_y() - 2.4),
        &drip,
    );
    canvas.draw_circle((badge.center_x() + 3.2, badge.center_y() - 3.2), 1.6, &drip);

    // 实心 / 圆角开关，放在取色器右侧。
    if matches!(view.tool, Tool::Rect | Tool::Ellipse) {
        let r = style_toggle_rect(menu, 0);
        draw_checkbox(canvas, (r.left(), r.top()), "实心", view.fill, theme);
    }
    if view.tool == Tool::Rect {
        let r = style_toggle_rect(menu, 1);
        draw_checkbox(canvas, (r.left(), r.top()), "圆角", view.round, theme);
    }
    if view.tool == Tool::Highlight {
        let r = style_toggle_rect(menu, 0);
        draw_checkbox(
            canvas,
            (r.left(), r.top()),
            "椭圆",
            view.highlight_round,
            theme,
        );
    }
    canvas.restore();
}

fn draw_toolbar_scaled(
    canvas: &Canvas,
    viewport_w: f32,
    viewport_h: f32,
    selection: Rect,
    theme: Theme,
    view: &AnnotateView,
    hover: Option<ToolbarButton>,
) {
    let bar_screen = toolbar_bar(viewport_w, viewport_h, selection);
    // 在显示位置铺开后按设计坐标绘制：之后的图标、圆角都随 transform 等比缩小。
    canvas.save();
    canvas.translate((bar_screen.left(), bar_screen.top()));
    canvas.scale((TOOLBAR_SCALE, TOOLBAR_SCALE));
    let (base_w, base_h) = toolbar_base_size();
    let bar = Rect::from_xywh(0.0, 0.0, base_w, base_h);

    let mut paint = Paint::default();
    paint.set_anti_alias(true);
    paint.set_color(skia_color(theme.surface_raised));
    canvas.draw_round_rect(bar, Radius::MD as f32, Radius::MD as f32, &paint);
    paint.set_style(PaintStyle::Stroke);
    paint.set_stroke_width(1.0);
    paint.set_color(skia_color(theme.border));
    canvas.draw_round_rect(bar, Radius::MD as f32, Radius::MD as f32, &paint);

    let mut x = bar.left() + PAD;
    let y = bar.top() + PAD;
    // 循环里顺手记下悬停的那个按钮，循环外再画提示卡——不然会被后面的按钮盖住。
    let mut hovered: Option<(ToolbarButton, Rect)> = None;
    for button in buttons() {
        let w = button_width(button);
        let rect = Rect::from_xywh(x, y, w, BTN);
        if button == ToolbarButton::Drag {
            let mut line = Paint::default();
            line.set_anti_alias(true);
            line.set_color(skia_color(theme.border));
            line.set_stroke_width(1.0);
            canvas.draw_line(
                (rect.left() - GAP / 2.0, y + 8.0),
                (rect.left() - GAP / 2.0, y + BTN - 8.0),
                &line,
            );
        }
        let active = button.tool() == Some(view.tool);
        let enabled = match button {
            ToolbarButton::Undo => view.can_undo,
            ToolbarButton::Redo => view.can_redo,
            _ => true,
        };

        if active {
            let mut bg = Paint::default();
            bg.set_anti_alias(true);
            bg.set_color(skia_color(theme.accent));
            canvas.draw_round_rect(rect, Radius::SM as f32, Radius::SM as f32, &bg);
        } else if hover == Some(button) && enabled {
            let mut bg = Paint::default();
            bg.set_anti_alias(true);
            bg.set_color(skia_color(theme.surface));
            canvas.draw_round_rect(rect, Radius::SM as f32, Radius::SM as f32, &bg);
        }

        let fg = if !enabled {
            theme.text_secondary.with_alpha(90)
        } else if active {
            Color::rgb(255, 255, 255)
        } else {
            theme.text_primary
        };
        draw_button_glyph(canvas, button, rect, fg, theme);

        if hover == Some(button) {
            hovered = Some((button, rect));
        }
        x += w + GAP;
    }

    canvas.restore();

    // 提示卡画在工具条上方，并且脱离工具条的缩放变换：之前画在变换里，
    // 按钮的局部 y 只有 4，判断「上方放不下」后总是翻到工具条下面。
    if let Some((button, rect)) = hovered {
        let screen = Rect::from_xywh(
            bar_screen.left() + rect.left() * TOOLBAR_SCALE,
            bar_screen.top() + rect.top() * TOOLBAR_SCALE,
            rect.width() * TOOLBAR_SCALE,
            rect.height() * TOOLBAR_SCALE,
        );
        draw_tooltip(
            canvas,
            button,
            screen,
            viewport_w,
            viewport_h,
            theme,
            &view.tool_keys,
        );
    }
}

/// 悬停提示卡：白色卡片 + 工具名 + 「快捷键」+ 键帽。
///
/// 卡片贴着按钮上方居中；顶上放不下就翻到下方，左右夹在视口内。
fn draw_tooltip(
    canvas: &Canvas,
    button: ToolbarButton,
    button_rect: Rect,
    viewport_w: f32,
    viewport_h: f32,
    theme: Theme,
    tool_keys: &str,
) {
    let title_font = ui_font(14.0, false);
    let meta_font = ui_font(11.5, false);
    let (title_w, _) = title_font.measure_str(button.label(), None);

    let shortcut = button.shortcut(tool_keys);
    // 第二行 = 「快捷键」 + 间距 + 键帽
    let (meta_w, _) = meta_font.measure_str("快捷键", None);
    let key_w = shortcut
        .as_deref()
        .map_or(0.0, |key| meta_font.measure_str(key, None).0);
    let row2_w = meta_w + TOOLTIP_KEY_GAP + key_w + TOOLTIP_KEY_PAD_X * 2.0;

    let content_w = title_w.max(row2_w);
    let content_h = if shortcut.is_some() {
        TOOLTIP_TITLE_H + TOOLTIP_ROW_GAP + TOOLTIP_KEY_H
    } else {
        TOOLTIP_TITLE_H
    };
    let w = content_w + TOOLTIP_PAD_X * 2.0;
    let h = content_h + TOOLTIP_PAD_Y * 2.0;
    let rect = tooltip_rect(button_rect, w, h, viewport_w, viewport_h);

    // 阴影：一层大范围低透明 + 一层贴边，接近 macOS 的浮层投影。
    let mut shadow = Paint::default();
    shadow.set_anti_alias(true);
    shadow.set_color(skia_color(Color::rgba(0, 0, 0, 26)));
    canvas.draw_round_rect(
        Rect::from_ltrb(
            rect.left() + 1.0,
            rect.top + 4.0,
            rect.right() + 1.0,
            rect.bottom + 6.0,
        ),
        TOOLTIP_RADIUS + 1.0,
        TOOLTIP_RADIUS + 1.0,
        &shadow,
    );
    shadow.set_color(skia_color(Color::rgba(0, 0, 0, 14)));
    canvas.draw_round_rect(
        Rect::from_ltrb(rect.left(), rect.top + 1.0, rect.right(), rect.bottom + 2.0),
        TOOLTIP_RADIUS,
        TOOLTIP_RADIUS,
        &shadow,
    );

    let mut bg = Paint::default();
    bg.set_anti_alias(true);
    bg.set_color(skia_color(theme.surface_raised));
    canvas.draw_round_rect(rect, TOOLTIP_RADIUS, TOOLTIP_RADIUS, &bg);
    // 一圈发丝边：卡片压在白色截图内容上时，没有边就只剩「浮着的字」。
    bg.set_style(PaintStyle::Stroke);
    bg.set_stroke_width(1.0);
    bg.set_color(skia_color(theme.border.with_alpha(150)));
    canvas.draw_round_rect(rect, TOOLTIP_RADIUS, TOOLTIP_RADIUS, &bg);

    let mut ink = Paint::default();
    ink.set_anti_alias(true);
    ink.set_color(skia_color(theme.text_primary));
    let baseline = rect.top + TOOLTIP_PAD_Y + title_font.metrics().1.ascent.abs();
    canvas.draw_str(
        button.label(),
        (rect.left() + TOOLTIP_PAD_X, baseline),
        &title_font,
        &ink,
    );

    let Some(key) = shortcut else {
        return;
    };
    let mut muted = Paint::default();
    muted.set_anti_alias(true);
    muted.set_color(skia_color(theme.text_secondary));
    let row2_top = rect.top + TOOLTIP_PAD_Y + TOOLTIP_TITLE_H + TOOLTIP_ROW_GAP;
    let meta_baseline = row2_top + (TOOLTIP_KEY_H + meta_font.metrics().1.ascent.abs()) / 2.0 - 1.0;
    canvas.draw_str(
        "快捷键",
        (rect.left() + TOOLTIP_PAD_X, meta_baseline),
        &meta_font,
        &muted,
    );

    // 键帽：浅底 + 细边，数字/组合键读起来像一颗实体键。
    let key_rect = Rect::from_xywh(
        rect.left() + TOOLTIP_PAD_X + meta_w + TOOLTIP_KEY_GAP,
        row2_top,
        key_w + TOOLTIP_KEY_PAD_X * 2.0,
        TOOLTIP_KEY_H,
    );
    let mut chip = Paint::default();
    chip.set_anti_alias(true);
    chip.set_color(skia_color(theme.surface));
    canvas.draw_round_rect(key_rect, 4.0, 4.0, &chip);
    chip.set_style(PaintStyle::Stroke);
    chip.set_stroke_width(1.0);
    chip.set_color(skia_color(theme.border));
    canvas.draw_round_rect(key_rect, 4.0, 4.0, &chip);

    let key_baseline = row2_top + (TOOLTIP_KEY_H + meta_font.metrics().1.ascent.abs()) / 2.0 - 1.0;
    canvas.draw_str(
        key,
        (key_rect.left() + TOOLTIP_KEY_PAD_X, key_baseline),
        &meta_font,
        &ink,
    );
}

/// 提示卡的落点：优先按钮正上方，顶上放不下就翻到下方，左右夹在视口里。
pub fn tooltip_rect(button: Rect, w: f32, h: f32, viewport_w: f32, viewport_h: f32) -> Rect {
    let margin = 8.0;
    let gap = 10.0;
    let left = (button.center_x() - w / 2.0).clamp(margin, (viewport_w - margin - w).max(margin));
    // 提示卡固定在工具条上方；只有在屏幕顶端实在放不下时才贴到安全区内，
    // 不再翻到工具条下面。
    let above = button.top - gap - h;
    let top = if above >= margin { above } else { margin };
    let _ = viewport_h;
    Rect::from_xywh(left, top, w, h)
}

/// 重做图标：用户给的「左向回环箭头」，按 0..1 归一化后填充绘制。
/// 路径本身是闭合轮廓（带宽度的箭头轮廓），所以填色不需要再描边。
/// 贴图图标：用户给的图钉（闭合多边形，按 0..1 归一化，y 轴向下与 Skia 一致）。
const PIN_GLYPH: [(f32, f32); 16] = [
    (0.3543, 0.3961),
    (0.1786, 0.3961),
    (0.1367, 0.4388),
    (0.3101, 0.6153),
    (0.0000, 0.9999),
    (0.3968, 0.7037),
    (0.5693, 0.8791),
    (0.6125, 0.8351),
    (0.6152, 0.6590),
    (0.8814, 0.3099),
    (0.9613, 0.3912),
    (1.0000, 0.3519),
    (0.6542, 0.0000),
    (0.6156, 0.0393),
    (0.7018, 0.1278),
    (0.3543, 0.3961),
];

fn draw_pin_glyph(canvas: &Canvas, cx: f32, cy: f32, size: f32, color: Color) {
    let left = cx - size / 2.0;
    let top = cy - size / 2.0;
    let mut path = PathBuilder::new();
    for (i, (x, y)) in PIN_GLYPH.iter().enumerate() {
        let point = (left + x * size, top + y * size);
        if i == 0 {
            path.move_to(point);
        } else {
            path.line_to(point);
        }
    }
    path.close();
    fill(canvas, &mut path, color);
}

/// 撤销 / 重做图标：用户给的回环箭头轮廓，按 0..1 归一后填充绘制。
/// 原图向左指：撤销保持原朝向，重做水平镜像，和传统的一对镜像箭头一致。
fn draw_return_glyph(canvas: &Canvas, cx: f32, cy: f32, size: f32, color: Color, mirror: bool) {
    let left = cx - size / 2.0;
    let top = cy - size / 2.0;
    let p = |x: f32, y: f32| {
        let x = if mirror { 1.0 - x } else { x };
        (left + x * size, top + y * size)
    };
    let mut path = PathBuilder::new();
    path.move_to(p(0.2343, 0.3959));
    path.cubic_to(p(0.2474, 0.4089), p(0.2474, 0.4301), p(0.2343, 0.4432));
    path.cubic_to(p(0.2212, 0.4562), p(0.2001, 0.4562), p(0.1870, 0.4432));
    path.line_to(p(0.0105, 0.2666));
    path.cubic_to(p(-0.0026, 0.2536), p(-0.0026, 0.2324), p(0.0105, 0.2193));
    path.line_to(p(0.1870, 0.0428));
    path.cubic_to(p(0.2001, 0.0297), p(0.2212, 0.0297), p(0.2343, 0.0428));
    path.cubic_to(p(0.2474, 0.0559), p(0.2474, 0.0770), p(0.2343, 0.0901));
    path.line_to(p(0.1153, 0.2091));
    path.line_to(p(0.6204, 0.2091));
    path.cubic_to(p(0.8297, 0.2091), p(0.9993, 0.3788), p(0.9993, 0.5880));
    path.cubic_to(p(0.9993, 0.7973), p(0.8297, 0.9670), p(0.6204, 0.9670));
    path.line_to(p(0.1322, 0.9670));
    path.cubic_to(p(0.1137, 0.9670), p(0.0988, 0.9520), p(0.0988, 0.9336));
    path.cubic_to(p(0.0988, 0.9151), p(0.1137, 0.9001), p(0.1322, 0.9001));
    path.line_to(p(0.6204, 0.9001));
    path.cubic_to(p(0.7927, 0.9001), p(0.9324, 0.7604), p(0.9324, 0.5880));
    path.cubic_to(p(0.9324, 0.4157), p(0.7927, 0.2760), p(0.6204, 0.2760));
    path.line_to(p(0.1144, 0.2760));
    path.line_to(p(0.2343, 0.3959));
    path.close();
    fill(canvas, &mut path, color);
}

fn fill(canvas: &Canvas, path: &mut PathBuilder, color: Color) {
    let mut paint = Paint::default();
    paint.set_anti_alias(true);
    paint.set_color(skia_color(color));
    canvas.draw_path(&path.detach(), &paint);
}

/// 荧光笔图标：用户给的马克笔轮廓（含椭圆弧，已由 SVG 的 a 指令转成三次贝塞尔）。
/// 按 0..1 归一化后填充，路径本身闭合，不需要描边。
fn draw_highlighter_glyph(canvas: &Canvas, cx: f32, cy: f32, size: f32, color: Color) {
    let left = cx - size / 2.0;
    let top = cy - size / 2.0;
    let p = |x: f32, y: f32| (left + x * size, top + y * size);
    let mut path = PathBuilder::new();
    path.move_to(p(0.4600, 0.7947));
    path.cubic_to(p(0.4943, 0.7598), p(0.5295, 0.7229), p(0.5658, 0.6841));
    path.line_to(p(0.6210, 0.7356));
    path.cubic_to(p(0.5742, 0.7858), p(0.5266, 0.8352), p(0.4781, 0.8838));
    path.cubic_to(p(0.4706, 0.8914), p(0.4601, 0.8954), p(0.4494, 0.8948));
    path.cubic_to(p(0.3560, 0.8897), p(0.2940, 0.9145), p(0.2223, 0.9862));
    path.cubic_to(p(0.2111, 0.9974), p(0.1941, 1.0004), p(0.1797, 0.9938));
    path.cubic_to(p(0.1688, 0.9888), p(0.1221, 0.9666), p(0.1101, 0.9610));
    path.cubic_to(p(0.0816, 0.9476), p(0.0528, 0.9349), p(0.0236, 0.9230));
    path.cubic_to(p(0.0124, 0.9185), p(0.0040, 0.9089), p(0.0011, 0.8971));
    path.cubic_to(p(-0.0018, 0.8853), p(0.0011, 0.8729), p(0.0089, 0.8637));
    path.cubic_to(p(0.0924, 0.7648), p(0.1137, 0.7055), p(0.1084, 0.5531));
    path.cubic_to(p(0.1080, 0.5426), p(0.1120, 0.5325), p(0.1195, 0.5251));
    path.cubic_to(p(0.2674, 0.3771), p(0.4531, 0.2098), p(0.6767, 0.0231));
    path.cubic_to(p(0.7117, -0.0061), p(0.7633, -0.0038), p(0.7955, 0.0285));
    path.line_to(p(0.9743, 0.2072));
    path.cubic_to(p(1.0068, 0.2398), p(1.0088, 0.2919), p(0.9788, 0.3269));
    path.cubic_to(p(0.8677, 0.4564), p(0.7935, 0.5424), p(0.7562, 0.5850));
    path.line_to(p(0.6994, 0.5352));
    path.cubic_to(p(0.7365, 0.4929), p(0.8106, 0.4070), p(0.9215, 0.2777));
    path.cubic_to(p(0.9258, 0.2727), p(0.9255, 0.2652), p(0.9208, 0.2606));
    path.line_to(p(0.7421, 0.0819));
    path.cubic_to(p(0.7375, 0.0773), p(0.7302, 0.0770), p(0.7251, 0.0811));
    path.cubic_to(p(0.7004, 0.1018), p(0.6762, 0.1222), p(0.6524, 0.1423));
    path.line_to(p(0.8058, 0.2958));
    path.line_to(p(0.7524, 0.3492));
    path.line_to(p(0.5947, 0.1915));
    path.cubic_to(p(0.4465, 0.3188), p(0.3177, 0.4361), p(0.2085, 0.5432));
    path.line_to(p(0.4600, 0.7947));
    path.line_to(p(0.4600, 0.7947));
    path.move_to(p(0.3798, 0.8213));
    path.line_to(p(0.1840, 0.6256));
    path.cubic_to(p(0.1799, 0.7299), p(0.1556, 0.7961), p(0.0984, 0.8726));
    path.cubic_to(p(0.1125, 0.8788), p(0.1268, 0.8854), p(0.1421, 0.8925));
    path.cubic_to(p(0.1498, 0.8961), p(0.1709, 0.9061), p(0.1882, 0.9143));
    path.cubic_to(p(0.2485, 0.8593), p(0.3082, 0.8299), p(0.3798, 0.8213));
    path.line_to(p(0.3798, 0.8213));
    fill(canvas, &mut path, color);
}

/// 马赛克图标：用户给的「圆角框 + 五个色块」网格（3×3 里空一格，暗示打码）。
/// 外框按描边画，色块按填充画，坐标都是从原 SVG 的 1025 视框归一而来。
fn draw_mosaic_glyph(canvas: &Canvas, cx: f32, cy: f32, size: f32, color: Color) {
    let left = cx - size / 2.0;
    let top = cy - size / 2.0;
    let at = |x: f32, y: f32, w: f32, h: f32| {
        Rect::from_xywh(left + x * size, top + y * size, w * size, h * size)
    };

    let mut frame = Paint::default();
    frame.set_anti_alias(true);
    frame.set_color(skia_color(color));
    frame.set_style(PaintStyle::Stroke);
    frame.set_stroke_width(1.6);
    canvas.draw_round_rect(
        at(0.100, 0.100, 0.800, 0.800),
        0.08 * size,
        0.08 * size,
        &frame,
    );

    let mut block = Paint::default();
    block.set_anti_alias(true);
    block.set_color(skia_color(color));
    block.set_style(PaintStyle::Fill);
    // 3×3 网格：左中右 × 上中下，取其中五格。
    for (gx, gy) in [(0, 0), (1, 1), (2, 0), (0, 2), (2, 2)] {
        let x = 0.194 + gx as f32 * 0.212;
        let y = 0.179 + gy as f32 * 0.208;
        canvas.draw_round_rect(at(x, y, 0.199, 0.199), 0.03 * size, 0.03 * size, &block);
    }
}

/// 箭头图标：细长斜杆 + 大三角头（头部后缘带内凹倒钩），尾部平切。
/// 比例取自用户参考图：杆身约占全长 70%，头宽约为对角线的 40%。
fn draw_arrow_glyph(canvas: &Canvas, cx: f32, cy: f32, size: f32, color: Color) {
    let left = cx - size / 2.0;
    let top = cy - size / 2.0;
    let p = |x: f32, y: f32| (left + x * size, top + y * size);
    let mut path = PathBuilder::new();
    path.move_to(p(0.0000, 0.8700));
    path.line_to(p(0.6966, 0.1461));
    path.line_to(p(0.6189, 0.0827));
    path.line_to(p(1.0000, 0.0000));
    path.line_to(p(0.7988, 0.4783));
    path.line_to(p(0.7891, 0.3495));
    path.line_to(p(0.0591, 1.0000));
    path.close();
    fill(canvas, &mut path, color);
}

/// 画笔图标：用户给的毛笔轮廓（笔头 + 斜笔杆），两条子路径合并成一条填充路径。
fn draw_brush_glyph(canvas: &Canvas, cx: f32, cy: f32, size: f32, color: Color) {
    let left = cx - size / 2.0;
    let top = cy - size / 2.0;
    let p = |x: f32, y: f32| (left + x * size, top + y * size);
    let mut path = PathBuilder::new();
    path.move_to(p(0.2388, 0.6336));
    path.cubic_to(p(0.1904, 0.7174), p(0.2295, 1.0000), p(0.2399, 0.9821));
    path.cubic_to(p(0.3237, 0.8369), p(0.4524, 0.9459), p(0.5422, 0.8088));
    path.cubic_to(p(0.5905, 0.7250), p(0.5619, 0.6179), p(0.4781, 0.5697));
    path.cubic_to(p(0.3943, 0.5212), p(0.2872, 0.5498), p(0.2388, 0.6336));
    path.line_to(p(0.2388, 0.6336));
    path.move_to(p(0.4986, 0.5338));
    path.cubic_to(p(0.4506, 0.5061), p(0.3951, 0.5039), p(0.3473, 0.5225));
    path.line_to(p(0.7018, 0.0277));
    path.cubic_to(p(0.7182, 0.0057), p(0.7496, 0.0000), p(0.7746, 0.0145));
    path.cubic_to(p(0.7985, 0.0282), p(0.8096, 0.0562), p(0.8009, 0.0809));
    path.line_to(p(0.5819, 0.6477));
    path.cubic_to(p(0.5716, 0.6015), p(0.5428, 0.5594), p(0.4986, 0.5338));
    path.line_to(p(0.4986, 0.5338));

    fill(canvas, &mut path, color);
}

pub(crate) fn draw_button_glyph(
    canvas: &Canvas,
    button: ToolbarButton,
    rect: Rect,
    fg: Color,
    theme: Theme,
) {
    let cx = rect.center_x();
    let cy = rect.center_y();
    let mut paint = Paint::default();
    paint.set_anti_alias(true);
    paint.set_color(skia_color(fg));
    paint.set_stroke_width(1.6);
    paint.set_style(PaintStyle::Stroke);

    match button {
        ToolbarButton::Select => {
            // 鼠标指针：选择工具的直觉符号。
            paint.set_style(PaintStyle::Fill);
            let mut path = PathBuilder::new();
            path.move_to((cx - 4.0, cy - 8.0));
            path.line_to((cx + 6.5, cy + 1.0));
            path.line_to((cx + 1.0, cy + 2.0));
            path.line_to((cx + 4.0, cy + 7.5));
            path.line_to((cx + 1.5, cy + 9.0));
            path.line_to((cx - 1.0, cy + 3.5));
            path.line_to((cx - 4.0, cy + 7.0));
            path.close();
            canvas.draw_path(&path.detach(), &paint);
        }
        ToolbarButton::Pin => draw_pin_glyph(canvas, cx, cy, 18.0, fg),
        ToolbarButton::Drag => {
            // 四向箭头：暗示「拖走」
            canvas.draw_line((cx - 8.0, cy), (cx + 8.0, cy), &paint);
            canvas.draw_line((cx, cy - 8.0), (cx, cy + 8.0), &paint);
            for (dx, dy) in [(-8.0, 0.0), (8.0, 0.0), (0.0, -8.0), (0.0, 8.0)] {
                let mut tip = PathBuilder::new();
                tip.move_to((cx + dx * 0.62 - dy * 0.3, cy + dy * 0.62 + dx * 0.3));
                tip.line_to((cx + dx, cy + dy));
                tip.line_to((cx + dx * 0.62 + dy * 0.3, cy + dy * 0.62 - dx * 0.3));
                canvas.draw_path(&tip.detach(), &paint);
            }
        }
        ToolbarButton::Rect => {
            let r = Rect::from_xywh(cx - 7.0, cy - 6.0, 14.0, 12.0);
            canvas.draw_round_rect(r, 2.0, 2.0, &paint);
        }
        ToolbarButton::Ellipse => {
            canvas.draw_oval(Rect::from_xywh(cx - 8.0, cy - 6.5, 16.0, 13.0), &paint);
        }
        ToolbarButton::Pen => draw_brush_glyph(canvas, cx, cy, 20.0, fg),
        ToolbarButton::Highlight => draw_highlighter_glyph(canvas, cx, cy, 20.0, fg),
        ToolbarButton::Mosaic => draw_mosaic_glyph(canvas, cx, cy, 19.0, fg),
        ToolbarButton::Arrow => draw_arrow_glyph(canvas, cx, cy, 19.5, fg),
        ToolbarButton::Text => {
            paint.set_style(PaintStyle::Fill);
            let font = ui_font(15.0, true);
            let (w, _) = font.measure_str("T", None);
            canvas.draw_str("T", (cx - w / 2.0, cy + 5.5), &font, &paint);
        }
        ToolbarButton::Step => {
            paint.set_style(PaintStyle::Stroke);
            canvas.draw_circle((cx, cy), 7.5, &paint);
            paint.set_style(PaintStyle::Fill);
            let font = ui_font(10.0, true);
            let (w, _) = font.measure_str("1", None);
            canvas.draw_str("1", (cx - w / 2.0, cy + 3.8), &font, &paint);
        }
        ToolbarButton::Ocr => {
            paint.set_style(PaintStyle::Fill);
            let font = ui_font(9.0, true);
            let (w, _) = font.measure_str("OCR", None);
            canvas.draw_str("OCR", (cx - w / 2.0, cy + 3.0), &font, &paint);
        }
        ToolbarButton::Undo => draw_return_glyph(canvas, cx, cy, 17.0, fg, false),
        ToolbarButton::Redo => draw_return_glyph(canvas, cx, cy, 17.0, fg, true),
        ToolbarButton::SaveAs => {
            // 下载箭头落进托盘：另存为。
            canvas.draw_line((cx, cy - 8.0), (cx, cy + 3.0), &paint);
            let mut head = PathBuilder::new();
            head.move_to((cx - 4.0, cy - 1.0));
            head.line_to((cx, cy + 3.0));
            head.line_to((cx + 4.0, cy - 1.0));
            canvas.draw_path(&head.detach(), &paint);
            let mut tray = PathBuilder::new();
            tray.move_to((cx - 7.0, cy + 3.0));
            tray.line_to((cx - 7.0, cy + 7.0));
            tray.line_to((cx + 7.0, cy + 7.0));
            tray.line_to((cx + 7.0, cy + 3.0));
            canvas.draw_path(&tray.detach(), &paint);
        }
        ToolbarButton::Done => {
            let mut check = PathBuilder::new();
            check.move_to((cx - 6.0, cy));
            check.line_to((cx - 1.0, cy + 5.0));
            check.line_to((cx + 6.0, cy - 6.0));
            canvas.draw_path(&check.detach(), &paint);
        }
        ToolbarButton::Cancel => {
            canvas.draw_line((cx - 6.0, cy - 6.0), (cx + 6.0, cy + 6.0), &paint);
            canvas.draw_line((cx + 6.0, cy - 6.0), (cx - 6.0, cy + 6.0), &paint);
        }
    }
    let _ = theme;
}

/// 马赛克要用的底图像素。
///
/// 马赛克本身只记范围，像素必须现取——覆盖层从窗口底图取，导出从裁剪帧取。
/// 两个调用点的坐标系不同，所以这里显式给出「图的左上角在标注坐标系里的位置」
/// 与「一个逻辑点是几个像素」。
#[derive(Clone, Copy, Debug)]
pub struct MosaicSource<'a> {
    /// 紧密排列的 RGBA8888（非预乘）。
    pub rgba: &'a [u8],
    pub width: usize,
    pub height: usize,
    /// 图片左上角在标注坐标系（选区左上角为原点的逻辑点）里的位置。
    pub origin: (f32, f32),
    pub pixels_per_point: f32,
}

/// 画已有标注 + 正在拖的草稿 + 正在输入的文字。
///
/// `region` 是允许绘制的范围（物理像素，选区），标注按逻辑点绘制，因此内部
/// 先切到 `region` 原点再按 `scale` 放大。
pub fn draw_annotations(
    canvas: &Canvas,
    region: Rect,
    view: &AnnotateView,
    theme: Theme,
    mosaic: Option<MosaicSource<'_>>,
) {
    canvas.save();
    canvas.clip_rect(region, skia_safe::ClipOp::Intersect, true);
    canvas.translate((region.left(), region.top()));
    canvas.scale((view.scale, view.scale));

    let editing = view.text.as_ref().and_then(|draft| draft.edit);
    for (index, shape) in view.shapes.iter().enumerate() {
        // 正在重编辑的那条由草稿层画，原形状藏起来，否则会叠两层字。
        if Some(index) == editing {
            continue;
        }
        draw_shape(canvas, shape, theme, mosaic);
    }
    if let Some(shape) = view.selected.and_then(|index| view.shapes.get(index)) {
        draw_selection(canvas, shape, theme);
    }
    if let Some(draft) = view.draft.as_ref() {
        draw_shape(canvas, draft, theme, mosaic);
    }
    if let Some(text) = view.text.as_ref() {
        draw_text_draft(canvas, text, theme);
    }
    canvas.restore();
}

/// 选中标注的控制点：只画四角小圆点，不画外框。
fn draw_selection(canvas: &Canvas, shape: &Shape, theme: Theme) {
    // 步骤点靠标题输入和直接拖动操作，不需要八个缩放点；画出来反而挡住标题。
    if matches!(shape, Shape::Step { .. }) {
        return;
    }
    let bounds = fraqon_core::annotate::shape_bounds(shape);
    let rect = Rect::from_xywh(
        bounds.left() as f32 - 3.0,
        bounds.top() as f32 - 3.0,
        (bounds.size.width as f32 + 6.0).max(8.0),
        (bounds.size.height as f32 + 6.0).max(8.0),
    );
    // 不画外框描边，只在四角留小圆点：能看清可缩放，又不给成品加一圈蓝边。
    let mut handle = Paint::default();
    handle.set_anti_alias(true);
    handle.set_color(skia_color(theme.accent));
    let cx = rect.left() + rect.width() / 2.0;
    let cy = rect.top() + rect.height() / 2.0;
    for (x, y) in [
        (rect.left(), rect.top()),
        (cx, rect.top()),
        (rect.right(), rect.top()),
        (rect.right(), cy),
        (rect.right(), rect.bottom()),
        (cx, rect.bottom()),
        (rect.left(), rect.bottom()),
        (rect.left(), cy),
    ] {
        canvas.draw_circle((x, y), 3.0, &handle);
    }
}

/// 导出用：在已经缩放好的画布上画标注（坐标仍是逻辑点）。
pub fn draw_shapes_for_export(
    canvas: &Canvas,
    shapes: &[Shape],
    theme: Theme,
    mosaic: Option<MosaicSource<'_>>,
) {
    for shape in shapes {
        draw_shape(canvas, shape, theme, mosaic);
    }
}

fn draw_shape(canvas: &Canvas, shape: &Shape, theme: Theme, mosaic: Option<MosaicSource<'_>>) {
    let mut paint = Paint::default();
    paint.set_anti_alias(true);
    paint.set_style(PaintStyle::Stroke);
    paint.set_stroke_cap(skia_safe::PaintCap::Round);
    paint.set_stroke_join(skia_safe::PaintJoin::Round);

    match shape {
        Shape::Rect {
            rect,
            stroke,
            color,
            fill,
            round,
        } => {
            let r = to_skia_rect(*rect);
            // 圆角半径跟着线宽走，粗线配大圆角，细线不至于糊成一团。
            let radius = if *round {
                (*stroke * 3.0).clamp(3.0, 16.0)
            } else {
                0.0
            };
            if *fill {
                paint.set_style(PaintStyle::Fill);
                paint.set_color(skia_color(rgba(*color)));
                canvas.draw_round_rect(r, radius, radius, &paint);
            }
            paint.set_style(PaintStyle::Stroke);
            // 纯色实线：不垫黑边、不加阴影，颜色是多少就画多少。
            paint.set_color(skia_color(rgba(*color)));
            paint.set_stroke_width(*stroke);
            canvas.draw_round_rect(r, radius, radius, &paint);
        }
        Shape::Ellipse {
            rect,
            stroke,
            color,
            fill,
        } => {
            let r = to_skia_rect(*rect);
            if *fill {
                paint.set_style(PaintStyle::Fill);
                paint.set_color(skia_color(rgba(*color)));
                canvas.draw_oval(r, &paint);
            }
            paint.set_style(PaintStyle::Stroke);
            paint.set_color(skia_color(rgba(*color)));
            paint.set_stroke_width(*stroke);
            canvas.draw_oval(r, &paint);
        }
        Shape::Pen {
            points,
            stroke,
            color,
        } => {
            // 纯色线条，不再垫半透明黑边。
            paint.set_stroke_width(*stroke);
            paint.set_color(skia_color(rgba(*color)));
            draw_polyline(canvas, points, &paint);
        }
        Shape::Highlight {
            points,
            stroke,
            color,
            round,
        } => {
            // 荧光笔不做黑边：它本来就是「盖一层颜色」，描边反而脏。
            paint.set_stroke_width(*stroke);
            paint.set_color(skia_color(rgba(*color)));
            paint.set_stroke_cap(if *round {
                skia_safe::PaintCap::Round
            } else {
                skia_safe::PaintCap::Butt
            });
            paint.set_stroke_join(if *round {
                skia_safe::PaintJoin::Round
            } else {
                skia_safe::PaintJoin::Miter
            });
            draw_polyline(canvas, points, &paint);
        }
        Shape::Step {
            center,
            number,
            size,
            color,
            label,
        } => {
            let cx = center.x as f32;
            let cy = center.y as f32;
            let radius = size / 2.0;
            paint.set_style(PaintStyle::Fill);
            paint.set_color(skia_color(rgba(*color)));
            canvas.draw_circle((cx, cy), radius, &paint);
            // 细白边让红点压在深色背景上也分得开。
            paint.set_style(PaintStyle::Stroke);
            paint.set_stroke_width(1.0);
            paint.set_color(skia_color(rgba([255, 255, 255, 210])));
            canvas.draw_circle((cx, cy), radius, &paint);
            paint.set_style(PaintStyle::Fill);
            paint.set_color(skia_color(rgba([255, 255, 255, 255])));
            let font = ui_font((size * 0.55).clamp(9.0, 26.0), true);
            let text = number.to_string();
            let (w, _) = font.measure_str(&text, None);
            canvas.draw_str(text, (cx - w / 2.0, cy + size * 0.18), &font, &paint);
            if !label.is_empty() {
                draw_step_caption(
                    canvas,
                    label,
                    fraqon_core::annotate::STEP_LABEL_SIZE,
                    cx,
                    cy - radius - 8.0,
                    *color,
                    theme,
                    false,
                );
            }
        }
        Shape::Mosaic { rect, block } => {
            if let Some(source) = mosaic {
                draw_mosaic(canvas, to_skia_rect(*rect), *block, &source);
            }
        }
        Shape::Arrow {
            from,
            to,
            stroke,
            color,
        } => {
            // 箭头是平涂实心块，不再垫黑边：垫边会给轮廓加一圈脏边。
            paint.set_stroke_width(*stroke);
            paint.set_color(skia_color(rgba(*color)));
            draw_arrow(
                canvas,
                (from.x as f32, from.y as f32),
                (to.x as f32, to.y as f32),
                &paint,
            );
        }
        Shape::Text {
            origin,
            text,
            size,
            color,
        } => {
            draw_text(
                canvas,
                text,
                *size,
                (origin.x as f32, origin.y as f32),
                None,
                false,
                rgba(*color),
            );
        }
    }
}

/// 文字排版的基本量：宽度、上/下沿留白、内边距。
/// 画、量、命中三处都走这里，避免「看得到的框」和「点得到的框」不一致。
fn text_metrics(text: &str, size: f32) -> (f32, f32, f32) {
    let font = ui_font(size, false);
    let (width, _) = font.measure_str(text, None);
    let metrics = font.metrics().1;
    (width, metrics.ascent, metrics.descent)
}

/// 一条文字在逻辑点坐标下的包围盒（含半透明底衬的那圈内边距）。
pub fn text_bounds(text: &str, size: f32, origin: (f32, f32)) -> Rect {
    let (width, ascent, descent) = text_metrics(text, size);
    let pad = size * 0.25;
    Rect::from_xywh(
        origin.0 - pad,
        origin.1 - pad,
        width + pad * 2.0,
        (descent - ascent) + pad * 2.0,
    )
}

/// 点在哪条文字上（后画的压在上面，所以从后往前找）。
pub fn text_hit(shapes: &[Shape], at: (f32, f32)) -> Option<usize> {
    shapes.iter().enumerate().rev().find_map(|(index, shape)| {
        let Shape::Text {
            origin, text, size, ..
        } = shape
        else {
            return None;
        };
        let bounds = text_bounds(text, *size, (origin.x as f32, origin.y as f32));
        let padded = Rect::from_ltrb(
            bounds.left() - 3.0,
            bounds.top() - 3.0,
            bounds.right() + 3.0,
            bounds.bottom() + 3.0,
        );
        let inside = at.0 >= padded.left()
            && at.0 <= padded.right()
            && at.1 >= padded.top()
            && at.1 <= padded.bottom();
        inside.then_some(index)
    })
}

fn rgba(c: fraqon_core::annotate::Rgba) -> Color {
    Color::rgba(c[0], c[1], c[2], c[3])
}

fn draw_polyline(canvas: &Canvas, points: &[Point<Logical>], paint: &Paint) {
    if points.is_empty() {
        return;
    }
    if points.len() == 1 {
        canvas.draw_circle((points[0].x as f32, points[0].y as f32), 1.0, paint);
        return;
    }
    let mut path = PathBuilder::new();
    path.move_to((points[0].x as f32, points[0].y as f32));
    for point in &points[1..] {
        path.line_to((point.x as f32, point.y as f32));
    }
    canvas.draw_path(&path.detach(), paint);
}

// 马赛克：按块取样，块内填同一个颜色。
//
// 块网格对齐到 block 的整数倍，两笔相邻时格子不会错位。块各向外扩半个像素，
// 否则 1x 屏上会出现发丝缝。
fn draw_mosaic(canvas: &Canvas, rect: Rect, block: f32, source: &MosaicSource<'_>) {
    if block <= 1.0 || source.width == 0 || source.height == 0 {
        return;
    }
    let ppp = source.pixels_per_point.max(0.01);
    let left = rect.left();
    let top = rect.top();
    let right = rect.right();
    let bottom = rect.bottom();

    canvas.save();
    canvas.clip_rect(rect, skia_safe::ClipOp::Intersect, true);

    let mut paint = Paint::default();
    paint.set_anti_alias(false);

    let mut y = (top / block).floor() * block;
    while y < bottom {
        let mut x = (left / block).floor() * block;
        while x < right {
            // 取块中心那一个像素，颜色就是它的颜色。
            let cx = x + block / 2.0;
            let cy = y + block / 2.0;
            let sx = ((cx - source.origin.0) * ppp).floor();
            let sy = ((cy - source.origin.1) * ppp).floor();
            if sx >= 0.0 && sy >= 0.0 {
                let (px, py) = (sx as usize, sy as usize);
                if px < source.width && py < source.height {
                    let index = (py * source.width + px) * 4;
                    let rgba = &source.rgba[index..index + 4];
                    paint.set_color(skia_safe::Color::from_argb(
                        rgba[3], rgba[0], rgba[1], rgba[2],
                    ));
                    let cell = Rect::from_ltrb(
                        (x - 0.5).max(left),
                        (y - 0.5).max(top),
                        (x + block + 0.5).min(right),
                        (y + block + 0.5).min(bottom),
                    );
                    canvas.draw_rect(cell, &paint);
                }
            }
            x += block;
        }
        y += block;
    }
    canvas.restore();
}

/// 文字的统一画法：半透明黑底衬 + 白字，可选画预编辑下划线与末尾光标。
fn draw_text(
    canvas: &Canvas,
    text: &str,
    size: f32,
    origin: (f32, f32),
    preedit: Option<&str>,
    caret: bool,
    color: Color,
) {
    let font = ui_font(size, false);
    let pad = size * 0.25;
    let line_h = size * 1.3;
    let mut paint = Paint::default();
    paint.set_anti_alias(true);
    paint.set_style(PaintStyle::Fill);

    // 已提交的正文按 \n 拆行，预编辑串挂在最后一行末尾。
    let mut lines: Vec<String> = text.split('\n').map(str::to_owned).collect();
    if lines.is_empty() {
        lines.push(String::new());
    }
    let pre = preedit.unwrap_or("");
    if !pre.is_empty() {
        if let Some(last) = lines.last_mut() {
            last.push_str(pre);
        }
    }

    let (_, ascent, _) = text_metrics("国Ay", size);
    let box_w = lines
        .iter()
        .map(|line| text_metrics(line, size).0)
        .fold(size * 0.4, f32::max);
    let box_h = line_h * lines.len() as f32;
    let top = origin.1 - ascent + pad * 0.5 - line_h * 0.15;
    let bounds = Rect::from_xywh(origin.0, top, box_w + pad, box_h + pad * 0.5);
    paint.set_color(skia_color(Color::rgba(0, 0, 0, 120)));
    canvas.draw_round_rect(bounds, 3.0, 3.0, &paint);

    paint.set_color(skia_color(Color::rgb(255, 255, 255)));
    let baseline0 = origin.1 - ascent + pad * 0.5;
    for (index, line) in lines.iter().enumerate() {
        if line.is_empty() {
            continue;
        }
        canvas.draw_str(
            line,
            (origin.0, baseline0 + line_h * index as f32),
            &font,
            &paint,
        );
    }

    let last = lines.len().saturating_sub(1);
    let last_line = lines.last().map(String::as_str).unwrap_or("");
    let last_baseline = baseline0 + line_h * last as f32;

    // 预编辑串下面画一条下划线，提示「还没上屏」。
    if !pre.is_empty() {
        let committed = text.split('\n').last().unwrap_or("");
        let (committed_w, _, _) = text_metrics(committed, size);
        let (full_w, _, _) = text_metrics(last_line, size);
        let mut underline = Paint::default();
        underline.set_anti_alias(true);
        underline.set_color(skia_color(Color::rgb(255, 255, 255)));
        underline.set_stroke_width(1.2);
        let y = last_baseline + size * 0.12;
        canvas.draw_line(
            (origin.0 + committed_w, y),
            (origin.0 + full_w, y),
            &underline,
        );
    }

    if !caret {
        return;
    }
    // 光标停在最后一行的末尾；空串时也画，告诉用户「可以打字了」。
    let (shown_w, _, _) = text_metrics(last_line, size);
    let mut caret = Paint::default();
    caret.set_anti_alias(true);
    caret.set_color(skia_color(Color::rgb(255, 255, 255)));
    caret.set_stroke_width(1.5);
    canvas.draw_line(
        (origin.0 + shown_w + 1.0, last_baseline - size * 0.85),
        (origin.0 + shown_w + 1.0, last_baseline + size * 0.15),
        &caret,
    );
}

/// 步骤标题：居中、压在圆点上方。
/// `editing` 为真时画一个输入框：空标题显示占位提示，末尾带光标，用户一眼就知道能打字。
fn draw_step_caption(
    canvas: &Canvas,
    text: &str,
    size: f32,
    center_x: f32,
    bottom_y: f32,
    color: fraqon_core::annotate::Rgba,
    theme: Theme,
    editing: bool,
) {
    let font = ui_font(size, true);
    let line_height = size * 1.35;
    let placeholder = "输入说明，回车完成";
    let shown = if editing && text.is_empty() {
        placeholder
    } else {
        text
    };
    let lines: Vec<&str> = shown.split('\n').collect();
    let text_width = lines
        .iter()
        .map(|line| font.measure_str(line, None).0)
        .fold(0.0, f32::max);
    let block_height = line_height * lines.len() as f32;

    if editing {
        let pad_x = 7.0;
        let pad_y = 5.0;
        let box_width = text_width.max(96.0) + pad_x * 2.0;
        let box_rect = Rect::from_xywh(
            center_x - box_width / 2.0,
            bottom_y - block_height - pad_y,
            box_width,
            block_height + pad_y * 2.0,
        );
        let mut bg = Paint::default();
        bg.set_anti_alias(true);
        bg.set_color(skia_color(theme.surface_raised.with_alpha(235)));
        canvas.draw_round_rect(box_rect, 6.0, 6.0, &bg);
        let mut edge = Paint::default();
        edge.set_anti_alias(true);
        edge.set_style(PaintStyle::Stroke);
        edge.set_stroke_width(1.0);
        edge.set_color(skia_color(rgba(color).with_alpha(150)));
        canvas.draw_round_rect(box_rect, 6.0, 6.0, &edge);
    }

    let text_color = if editing && text.is_empty() {
        theme.text_secondary
    } else {
        rgba(color)
    };
    let mut fill = Paint::default();
    fill.set_anti_alias(true);
    fill.set_color(skia_color(text_color));
    let mut halo = Paint::default();
    halo.set_anti_alias(true);
    halo.set_color(skia_color(rgba([0, 0, 0, 90])));
    for (i, line) in lines.iter().enumerate() {
        let (w, _) = font.measure_str(line, None);
        let x = center_x - text_width / 2.0 + (text_width - w) / 2.0;
        let y = bottom_y - (lines.len() - 1 - i) as f32 * line_height;
        if !editing {
            for (dx, dy) in [(1.0, 1.0), (-1.0, 1.0), (1.0, -1.0), (-1.0, -1.0)] {
                canvas.draw_str(line, (x + dx, y + dy), &font, &halo);
            }
        }
        canvas.draw_str(line, (x, y), &font, &fill);
    }

    if editing {
        let (last_width, _) = font.measure_str(lines.last().copied().unwrap_or(""), None);
        let caret_x = if text.is_empty() {
            center_x - text_width / 2.0 - 1.0
        } else {
            center_x - text_width / 2.0 + (text_width - last_width) / 2.0 + last_width + 1.0
        };
        let mut caret = Paint::default();
        caret.set_anti_alias(true);
        caret.set_color(skia_color(rgba(color)));
        let baseline = bottom_y - (lines.len() - 1) as f32 * line_height;
        canvas.draw_line(
            (caret_x, baseline - size * 0.8),
            (caret_x, baseline + 2.0),
            &caret,
        );
    }
}

fn draw_text_draft(canvas: &Canvas, draft: &TextDraft, _theme: Theme) {
    let preedit = if draft.preedit.is_empty() {
        None
    } else {
        Some(draft.preedit.as_str())
    };
    // 输入过程中就按选区宽度软折行，不等到提交才跳成多行。
    let shown = fraqon_core::annotate::wrap_text(&draft.text, draft.size, draft.limit);
    if draft.step.is_some() {
        let shown = match preedit {
            Some(pre) => format!("{shown}{pre}"),
            None => shown,
        };
        draw_step_caption(
            canvas,
            &shown,
            draft.size,
            draft.origin.x as f32,
            draft.origin.y as f32,
            draft.color,
            _theme,
            true,
        );
        return;
    }
    draw_text(
        canvas,
        &shown,
        draft.size,
        (draft.origin.x as f32, draft.origin.y as f32),
        preedit,
        true,
        rgba(draft.color),
    );
}

fn draw_arrow(canvas: &Canvas, from: (f32, f32), to: (f32, f32), paint: &Paint) {
    let (dx, dy) = (to.0 - from.0, to.1 - from.1);
    let len = (dx * dx + dy * dy).sqrt();
    if len < 0.01 {
        return;
    }
    let (ux, uy) = (dx / len, dy / len);
    let (nx, ny) = (-uy, ux);

    // 笔锋式箭头：杆身从尾部细端渐宽，头部是带后掠倒钩的实心三角。
    let stroke = paint.stroke_width();
    let w_tail = (len * 0.013).max(stroke * 0.9);
    let w_neck = (len * 0.036).max(stroke * 1.7);
    let w_head = (len * 0.112).max(stroke * 3.6);
    let head_len = (len * 0.24).max(stroke * 4.0).min(len * 0.45);
    let neck = len - head_len * 0.92;

    let at = |s: f32, n: f32| (from.0 + ux * s + nx * n, from.1 + uy * s + ny * n);

    let mut path = PathBuilder::new();
    path.move_to(at(0.0, -w_tail));
    path.line_to(at(neck, -w_neck));
    // 倒钩：从头三角后缘往里收一点，再向尖端收拢。
    path.line_to(at(len - head_len, -w_head));
    path.line_to((to.0, to.1));
    path.line_to(at(len - head_len, w_head));
    path.line_to(at(neck, w_neck));
    path.line_to(at(0.0, w_tail));
    // 尾部圆头收笔：半圆回勾到起点。
    let k = 0.552;
    path.cubic_to(
        at(-k * w_tail, w_tail),
        at(-w_tail, k * w_tail),
        at(-w_tail, 0.0),
    );
    path.cubic_to(
        at(-w_tail, -k * w_tail),
        at(-k * w_tail, -w_tail),
        at(0.0, -w_tail),
    );
    path.close();
    let mut fill = Paint::default();
    fill.set_anti_alias(true);
    fill.set_color(paint.color());
    canvas.draw_path(&path.detach(), &fill);
}

fn to_skia_rect(rect: fraqon_core::Rect<fraqon_core::Logical>) -> Rect {
    Rect::from_ltrb(
        rect.left() as f32,
        rect.top() as f32,
        rect.right() as f32,
        rect.bottom() as f32,
    )
}

fn skia_color(c: Color) -> skia_safe::Color {
    skia_safe::Color::from_argb(c.a, c.r, c.g, c.b)
}

/// 界面字体：优先苹方，中文标注不至于掉成方框。
pub(crate) fn ui_font(size: f32, bold: bool) -> Font {
    use std::sync::OnceLock;
    static TYPEFACE: OnceLock<Option<skia_safe::Typeface>> = OnceLock::new();
    static KOREAN: OnceLock<Option<skia_safe::Typeface>> = OnceLock::new();

    // 苹方没有韩文字形（Skia 遇到缺字形直接画空白），韩语界面得换字体，
    // 否则整页标签会「消失」。
    let korean = matches!(fraqon_i18n::lang(), fraqon_config::Lang::Ko);
    let typeface = if korean {
        KOREAN.get_or_init(|| {
            let manager = FontMgr::new();
            ["Apple SD Gothic Neo", "AppleGothic"]
                .iter()
                .find_map(|name| manager.match_family_style(name, FontStyle::normal()))
        })
    } else {
        TYPEFACE.get_or_init(|| {
            let manager = FontMgr::new();
            ["PingFang SC", "Hiragino Sans GB", "Helvetica Neue"]
                .iter()
                .find_map(|name| manager.match_family_style(name, FontStyle::normal()))
                .or_else(|| manager.legacy_make_typeface(None, FontStyle::normal()))
        })
    };

    let mut font = match typeface.as_ref() {
        Some(tf) => Font::new(tf.clone(), size),
        None => Font::default(),
    };
    font.set_size(size);
    font.set_subpixel(true);
    font.set_edging(skia_safe::font::Edging::AntiAlias);
    if bold {
        font.set_embolden(true);
    }
    font
}

/// 拉丁字体：⌥⌘⇧ 这类符号在苹方里没有字形，快捷键提示得换一套字。
pub(crate) fn latin_font(size: f32) -> Font {
    use std::sync::OnceLock;
    static TYPEFACE: OnceLock<Option<skia_safe::Typeface>> = OnceLock::new();

    let typeface = TYPEFACE.get_or_init(|| {
        let manager = FontMgr::new();
        [
            ".AppleSystemUIFont",
            "Menlo",
            "Arial Unicode MS",
            "Helvetica Neue",
        ]
        .iter()
        .find_map(|name| manager.match_family_style(name, FontStyle::normal()))
    });

    let mut font = match typeface.as_ref() {
        Some(tf) => Font::new(tf.clone(), size),
        None => ui_font(size, false),
    };
    font.set_size(size);
    font.set_subpixel(true);
    font.set_edging(skia_safe::font::Edging::AntiAlias);
    font
}

/// 把标注烧进裁剪结果，得到最终导出的帧。
///
/// `frame` 是选区裁剪后的物理像素帧，`shapes` 的坐标是相对选区的逻辑点，
/// 所以这里按 `scale` 放大后直接画。
pub fn compose_export(
    frame: &fraqon_capture::Frame,
    shapes: &[fraqon_core::Shape],
    scale: f32,
    theme: Theme,
) -> Option<fraqon_capture::Frame> {
    use skia_safe::{AlphaType, ColorType, Data, ImageInfo, surfaces};

    let (w, h) = (frame.size.width as i32, frame.size.height as i32);
    if w <= 0 || h <= 0 {
        return None;
    }
    let info = ImageInfo::new((w, h), ColorType::RGBA8888, AlphaType::Unpremul, None);
    let data = Data::new_copy(&frame.rgba);
    let image = skia_safe::images::raster_from_data(&info, data, w as usize * 4)?;

    let mut surface = surfaces::raster_n32_premul((w, h))?;
    let canvas = surface.canvas();
    canvas.clear(skia_safe::Color::TRANSPARENT);
    canvas.draw_image(&image, (0.0, 0.0), None);
    canvas.scale((scale, scale));
    // 马赛克从裁剪帧里取像素：帧就是选区本身，所以原点在 (0,0)。
    let mosaic = MosaicSource {
        rgba: &frame.rgba,
        width: w as usize,
        height: h as usize,
        origin: (0.0, 0.0),
        pixels_per_point: scale,
    };
    draw_shapes_for_export(canvas, shapes, theme, Some(mosaic));

    let mut bytes = vec![0u8; (w * h * 4) as usize];
    let out_info = ImageInfo::new((w, h), ColorType::RGBA8888, AlphaType::Unpremul, None);
    let ok = surface.read_pixels(&out_info, &mut bytes, w as usize * 4, (0, 0));
    if !ok {
        return None;
    }
    Some(fraqon_capture::Frame {
        size: fraqon_core::Size::new(w as f64, h as f64),
        scale: frame.scale,
        rgba: bytes.into(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn btn(center_x: f32, top: f32) -> Rect {
        Rect::from_xywh(center_x - 17.0, top, 34.0, 34.0)
    }

    #[test]
    fn toolbar_prefers_below_the_selection() {
        let sel = Rect::from_xywh(200.0, 120.0, 500.0, 300.0);
        let bar = toolbar_bar(1512.0, 982.0, sel);
        assert!(bar.top >= sel.bottom(), "默认贴在选区下方");
    }

    #[test]
    fn toolbar_centers_on_the_selection_not_the_screen() {
        // 选区在屏幕右侧：工具条要跟到选区下面，而不是继续挂屏幕正中。
        let sel = Rect::from_xywh(900.0, 120.0, 420.0, 300.0);
        let bar = toolbar_bar(1512.0, 982.0, sel);
        let bar_center = (bar.left() + bar.right()) / 2.0;
        let sel_center = (sel.left() + sel.right()) / 2.0;
        assert!(
            (bar_center - sel_center).abs() <= 1.0,
            "工具条应居中对齐选区"
        );
        assert!(bar.right() <= 1512.0 - 8.0);
    }

    #[test]
    fn toolbar_clamps_when_the_selection_touches_the_edge() {
        let sel = Rect::from_xywh(1400.0, 120.0, 100.0, 200.0);
        let bar = toolbar_bar(1512.0, 982.0, sel);
        assert!(bar.right() <= 1512.0 - 8.0);
    }

    #[test]
    fn toolbar_never_enters_the_notch_area() {
        // 选区贴顶、又矮，下方挤不下：不能翻到 y=12 的菜单栏里
        let sel = Rect::from_xywh(200.0, 36.0, 500.0, 200.0);
        let bar = toolbar_bar(1512.0, 500.0, sel);
        assert!(
            bar.top >= SAFE_TOP,
            "工具栏顶边不能进刘海，实际 {}",
            bar.top()
        );
        assert!(bar.bottom() <= 500.0 - SAFE_BOTTOM, "也不能超出屏幕底部");
    }

    #[test]
    fn toolbar_stays_on_screen_when_the_selection_fills_it() {
        let sel = Rect::from_xywh(0.0, 0.0, 1512.0, 982.0);
        let bar = toolbar_bar(1512.0, 982.0, sel);
        assert!(bar.top >= SAFE_TOP);
        assert!(bar.bottom() <= 982.0 - SAFE_BOTTOM);
    }

    #[test]
    fn tooltip_sits_above_the_button_and_centers_on_it() {
        let tip = tooltip_rect(btn(600.0, 500.0), 120.0, 60.0, 1512.0, 982.0);
        assert!((tip.center_x() - 600.0).abs() < f32::EPSILON);
        assert!(tip.bottom < 500.0, "应该整张落在按钮上方");
        assert!(
            (500.0 - tip.bottom - 10.0).abs() < f32::EPSILON,
            "间距 10pt"
        );
    }

    #[test]
    fn tooltip_clamps_to_the_top_instead_of_flipping_below() {
        let tip = tooltip_rect(btn(600.0, 40.0), 120.0, 60.0, 1512.0, 982.0);
        assert_eq!(tip.top, 8.0, "顶部放不下时贴安全区，不翻到工具条下面");
    }

    #[test]
    fn tooltip_stays_inside_the_viewport_at_the_edges() {
        let left = tooltip_rect(btn(20.0, 500.0), 200.0, 60.0, 640.0, 982.0);
        assert_eq!(left.left(), 8.0);
        let right = tooltip_rect(btn(620.0, 500.0), 200.0, 60.0, 640.0, 982.0);
        assert_eq!(right.right(), 640.0 - 8.0);
    }

    #[test]
    fn toolbar_tools_follow_number_order() {
        let keys: Vec<String> = buttons()
            .iter()
            .filter(|b| b.tool().is_some() && **b != ToolbarButton::Select)
            .filter_map(|b| b.shortcut(DEFAULT_TOOL_KEYS))
            .collect();
        assert_eq!(keys, ["1", "2", "3", "4", "5", "6", "7"]);
    }

    #[test]
    fn every_tool_button_names_its_real_shortcut() {
        let pairs = [
            (ToolbarButton::Rect, "1"),
            (ToolbarButton::Ellipse, "2"),
            (ToolbarButton::Text, "3"),
            (ToolbarButton::Arrow, "4"),
            (ToolbarButton::Pen, "5"),
            (ToolbarButton::Highlight, "6"),
            (ToolbarButton::Mosaic, "7"),
        ];
        for (button, key) in pairs {
            assert_eq!(
                button.shortcut(DEFAULT_TOOL_KEYS).as_deref(),
                Some(key),
                "{:?}",
                button.label()
            );
            assert!(button.tool().is_some());
        }
        // 改键之后，提示卡认的是新键位。
        let remapped = fraqon_config::assign_tool_key(DEFAULT_TOOL_KEYS, 0, '9');
        assert_eq!(
            ToolbarButton::Rect.shortcut(&remapped).as_deref(),
            Some("9")
        );
        // 动作类不跟着变。
        assert_eq!(
            ToolbarButton::Undo.shortcut(&remapped).as_deref(),
            Some("Cmd Z")
        );
    }

    #[test]
    fn text_bounds_cover_the_glyphs_and_their_padding() {
        let b = text_bounds("测试文本", 14.0, (10.0, 20.0));
        assert!(b.width() > 40.0, "四个汉字至少要四十来点宽：{}", b.width());
        assert!(b.height() >= 14.0);
        // 底衬向原点左上各扩了 1/4 字号，文字落点在框内。
        assert!(b.left() < 10.0 && b.top() < 20.0);
        assert!(10.0 >= b.left() && 20.0 <= b.bottom());
    }

    #[test]
    fn text_hit_prefers_the_topmost_and_ignores_other_shapes() {
        use fraqon_core::geometry::Point;
        let shapes = vec![
            Shape::Rect {
                rect: fraqon_core::geometry::Rect::new(0.0, 0.0, 200.0, 100.0),
                stroke: 3.0,
                color: fraqon_core::annotate::DEFAULT_INK,
                fill: false,
                round: false,
            },
            Shape::Text {
                origin: Point::new(20.0, 20.0),
                text: "上层".into(),
                size: 14.0,
                color: fraqon_core::annotate::DEFAULT_INK,
            },
        ];
        assert_eq!(text_hit(&shapes, (30.0, 24.0)), Some(1));
        assert_eq!(text_hit(&shapes, (180.0, 90.0)), None, "矩形不该被判成文字");
        assert_eq!(text_hit(&shapes, (300.0, 300.0)), None);
    }

    #[test]
    fn style_menu_hits_second_color_row_and_toggles() {
        let selection = Rect::from_xywh(200.0, 200.0, 500.0, 300.0);
        let menu = style_menu_rect(1280.0, 900.0, selection);
        let local = Rect::from_xywh(0.0, 0.0, STYLE_W, STYLE_H);
        let to_screen = |r: Rect| {
            (
                menu.left() + r.center_x() * STYLE_SCALE,
                menu.top() + r.center_y() * STYLE_SCALE,
            )
        };
        // 第二排的颜色（索引 4 落在第二排第二列）也要能点中。
        let color = STYLE_COLORS[4];
        assert_eq!(
            hit_style_menu(
                1280.0,
                900.0,
                selection,
                to_screen(style_color_rect(local, 4)),
                Tool::Rect,
                3.0,
            ),
            Some(StyleHit::Color(color))
        );
        assert_eq!(
            hit_style_menu(
                1280.0,
                900.0,
                selection,
                to_screen(style_color_rect(local, STYLE_COLORS.len())),
                Tool::Rect,
                3.0,
            ),
            Some(StyleHit::ColorPicker)
        );
        assert_eq!(
            hit_style_menu(
                1280.0,
                900.0,
                selection,
                to_screen(style_toggle_rect(local, 0)),
                Tool::Rect,
                3.0,
            ),
            Some(StyleHit::ToggleFill)
        );
        assert_eq!(
            hit_style_menu(
                1280.0,
                900.0,
                selection,
                to_screen(style_toggle_rect(local, 1)),
                Tool::Rect,
                3.0,
            ),
            Some(StyleHit::ToggleRound)
        );
    }

    #[test]
    fn toolbar_has_step_and_ocr_buttons() {
        assert_eq!(ToolbarButton::Step.tool(), Some(Tool::Step));
        assert_eq!(ToolbarButton::Ocr.tool(), None);
        assert_eq!(ToolbarButton::Ocr.label(), "OCR 识别");
        assert!(ToolbarButton::Step.shortcut("1432567").is_none());
        assert!(ToolbarButton::Ocr.shortcut("1432567").is_none());
    }

    #[test]
    fn step_size_slider_maps_to_step_range() {
        assert_eq!(
            slider_style(0, 0.0, Tool::Step),
            StyleHit::Stroke(fraqon_core::annotate::MIN_STEP_SIZE)
        );
        assert_eq!(
            slider_style(0, 1.0, Tool::Step),
            StyleHit::Stroke(fraqon_core::annotate::MAX_STEP_SIZE)
        );
    }

    #[test]
    fn highlighter_style_menu_has_cap_toggle_in_first_row() {
        let selection = Rect::from_xywh(200.0, 200.0, 500.0, 300.0);
        let menu = style_menu_rect(1280.0, 900.0, selection);
        let local = Rect::from_xywh(0.0, 0.0, STYLE_W, STYLE_H);
        let point = (
            menu.left() + style_toggle_rect(local, 0).center_x() * STYLE_SCALE,
            menu.top() + style_toggle_rect(local, 0).center_y() * STYLE_SCALE,
        );
        assert_eq!(
            hit_style_menu(1280.0, 900.0, selection, point, Tool::Highlight, 16.0),
            Some(StyleHit::ToggleHighlightRound)
        );
        // 同一个位置给画笔就不是荧光笔的笔头开关。
        assert_eq!(
            hit_style_menu(1280.0, 900.0, selection, point, Tool::Pen, 3.0),
            None
        );
    }
}
