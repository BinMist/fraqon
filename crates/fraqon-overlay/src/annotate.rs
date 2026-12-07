//! 标注绘制：图形、文字、工具栏。
//!
//! 覆盖层与导出共用这里的绘制函数——同一份代码画在窗口上就是预览，画在导出
//! 画布上就是成品，不存在「预览对了、存出来不一样」。
//!
//! 坐标约定：调用方负责把画布平移到选区原点并按 `scale` 缩放，这里收到的
//! 都是逻辑点。

use fraqon_core::{Shape, TextDraft, Tool};
use fraqon_ui::{Color, Radius, Theme};
use skia_safe::{Canvas, Font, FontMgr, FontStyle, Paint, PaintStyle, PathBuilder, Rect};

/// 工具栏按钮。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ToolbarButton {
    Rect,
    Arrow,
    Text,
    Undo,
    Redo,
    Drag,
    Pin,
    Done,
    Cancel,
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
}

const BTN: f32 = 34.0;
const GAP: f32 = 6.0;
const PAD: f32 = 6.0;

fn buttons() -> [ToolbarButton; 9] {
    [
        ToolbarButton::Rect,
        ToolbarButton::Arrow,
        ToolbarButton::Text,
        ToolbarButton::Undo,
        ToolbarButton::Redo,
        ToolbarButton::Drag,
        ToolbarButton::Pin,
        ToolbarButton::Done,
        ToolbarButton::Cancel,
    ]
}

fn button_width(button: ToolbarButton) -> f32 {
    match button {
        ToolbarButton::Drag | ToolbarButton::Pin | ToolbarButton::Done | ToolbarButton::Cancel => {
            52.0
        }
        _ => BTN,
    }
}

/// 工具栏外框（物理像素）。
pub fn toolbar_bar(viewport_w: f32, viewport_h: f32, selection: Rect) -> Rect {
    let width: f32 = PAD * 2.0
        + buttons().iter().map(|b| button_width(*b)).sum::<f32>()
        + GAP * (buttons().len() as f32 - 1.0);
    let height = BTN + PAD * 2.0;
    // 优先放选区下方；下方挤不下就翻到上方，再不行贴屏幕底。
    let below = selection.bottom() + 12.0;
    let y = if below + height + 12.0 <= viewport_h {
        below
    } else {
        (selection.top() - 12.0 - height).max(12.0)
    };
    let x = (viewport_w - width) / 2.0;
    Rect::from_xywh(x.max(8.0), y, width.min(viewport_w - 16.0).max(1.0), height)
}

/// 命中测试：返回按钮与它自己的矩形。
pub fn hit_toolbar(
    viewport_w: f32,
    viewport_h: f32,
    selection: Rect,
    (px, py): (f32, f32),
) -> Option<ToolbarButton> {
    let bar = toolbar_bar(viewport_w, viewport_h, selection);
    let mut x = bar.left() + PAD;
    let y = bar.top() + PAD;
    for button in buttons() {
        let w = button_width(button);
        let rect = Rect::from_xywh(x, y, w, BTN);
        if px >= rect.left() && px < rect.right() && py >= rect.top() && py < rect.bottom() {
            return Some(button);
        }
        x += w + GAP;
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
    let bar = toolbar_bar(viewport_w, viewport_h, selection);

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
        let active = match button {
            ToolbarButton::Rect => view.tool == Tool::Rect,
            ToolbarButton::Arrow => view.tool == Tool::Arrow,
            ToolbarButton::Text => view.tool == Tool::Text,
            _ => false,
        };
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
        x += w + GAP;
    }
}

fn draw_button_glyph(canvas: &Canvas, button: ToolbarButton, rect: Rect, fg: Color, theme: Theme) {
    let cx = rect.center_x();
    let cy = rect.center_y();
    let mut paint = Paint::default();
    paint.set_anti_alias(true);
    paint.set_color(skia_color(fg));
    paint.set_stroke_width(1.6);
    paint.set_style(PaintStyle::Stroke);

    match button {
        ToolbarButton::Pin => {
            // 图钉：一个圆头 + 一根斜针
            let mut head = PathBuilder::new();
            head.add_circle((cx, cy - 3.5), 4.0, None);
            canvas.draw_path(&head.detach(), &paint);
            canvas.draw_line((cx, cy + 0.5), (cx - 3.5, cy + 7.0), &paint);
        }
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
        ToolbarButton::Arrow => {
            let mut path = PathBuilder::new();
            path.move_to((cx - 8.0, cy + 7.0));
            path.line_to((cx + 8.0, cy - 7.0));
            canvas.draw_path(&path.detach(), &paint);
            // 箭头头部
            let mut head = PathBuilder::new();
            head.move_to((cx + 1.0, cy - 7.5));
            head.line_to((cx + 8.0, cy - 7.0));
            head.line_to((cx + 7.5, cy));
            canvas.draw_path(&head.detach(), &paint);
        }
        ToolbarButton::Text => {
            paint.set_style(PaintStyle::Fill);
            let font = ui_font(15.0, true);
            let (w, _) = font.measure_str("T", None);
            canvas.draw_str("T", (cx - w / 2.0, cy + 5.5), &font, &paint);
        }
        ToolbarButton::Undo | ToolbarButton::Redo => {
            let dir = if button == ToolbarButton::Undo {
                -1.0
            } else {
                1.0
            };
            let mut arc = PathBuilder::new();
            arc.add_arc(Rect::from_xywh(cx - 6.5, cy - 4.0, 13.0, 11.0), 20.0, 140.0);
            canvas.draw_path(&arc.detach(), &paint);
            let mut tip = PathBuilder::new();
            let tx = cx + dir * 6.5;
            tip.move_to((tx - dir * 3.0, cy + 4.0));
            tip.line_to((tx, cy - 1.0));
            tip.line_to((tx + dir * 3.0, cy + 4.0));
            canvas.draw_path(&tip.detach(), &paint);
        }
        ToolbarButton::Done | ToolbarButton::Cancel => {
            paint.set_style(PaintStyle::Fill);
            let font = ui_font(12.5, false);
            let label = if button == ToolbarButton::Done {
                "完成"
            } else {
                "取消"
            };
            let (w, _) = font.measure_str(label, None);
            canvas.draw_str(label, (cx - w / 2.0, cy + 4.5), &font, &paint);
        }
    }
    let _ = theme;
}

/// 画已有标注 + 正在拖的草稿 + 正在输入的文字。
///
/// `region` 是允许绘制的范围（物理像素，选区），标注按逻辑点绘制，因此内部
/// 先切到 `region` 原点再按 `scale` 放大。
pub fn draw_annotations(canvas: &Canvas, region: Rect, view: &AnnotateView, theme: Theme) {
    canvas.save();
    canvas.clip_rect(region, skia_safe::ClipOp::Intersect, true);
    canvas.translate((region.left(), region.top()));
    canvas.scale((view.scale, view.scale));

    for shape in &view.shapes {
        draw_shape(canvas, shape, theme);
    }
    if let Some(draft) = view.draft.as_ref() {
        draw_shape(canvas, draft, theme);
    }
    if let Some(text) = view.text.as_ref() {
        draw_text_draft(canvas, text, theme);
    }
    canvas.restore();
}

/// 导出用：在已经缩放好的画布上画标注（坐标仍是逻辑点）。
pub fn draw_shapes_for_export(canvas: &Canvas, shapes: &[Shape], theme: Theme) {
    for shape in shapes {
        draw_shape(canvas, shape, theme);
    }
}

fn draw_shape(canvas: &Canvas, shape: &Shape, theme: Theme) {
    let mut paint = Paint::default();
    paint.set_anti_alias(true);
    paint.set_style(PaintStyle::Stroke);
    paint.set_stroke_cap(skia_safe::PaintCap::Round);
    paint.set_stroke_join(skia_safe::PaintJoin::Round);

    match shape {
        Shape::Rect { rect, stroke } => {
            paint.set_stroke_width(*stroke);
            // 描边压深色底容易糊，先用半透明黑垫一层再盖主色。
            paint.set_color(skia_color(Color::rgba(0, 0, 0, 90)));
            paint.set_stroke_width(stroke + 1.5);
            canvas.draw_rect(to_skia_rect(*rect), &paint);
            paint.set_color(skia_color(theme.accent));
            paint.set_stroke_width(*stroke);
            canvas.draw_rect(to_skia_rect(*rect), &paint);
        }
        Shape::Arrow { from, to, stroke } => {
            paint.set_stroke_width(stroke + 1.5);
            paint.set_color(skia_color(Color::rgba(0, 0, 0, 90)));
            draw_arrow(
                canvas,
                (from.x as f32, from.y as f32),
                (to.x as f32, to.y as f32),
                &paint,
            );
            paint.set_stroke_width(*stroke);
            paint.set_color(skia_color(theme.accent));
            draw_arrow(
                canvas,
                (from.x as f32, from.y as f32),
                (to.x as f32, to.y as f32),
                &paint,
            );
        }
        Shape::Text { origin, text, size } => {
            paint.set_style(PaintStyle::Fill);
            paint.set_color(skia_color(Color::rgb(255, 255, 255)));
            let font = ui_font(*size, false);
            // 半透明黑底衬，保证浅色截图上也读得清。
            let (w, _) = font.measure_str(text, None);
            let metrics = font.metrics().1;
            let pad = size * 0.25;
            let bg = Rect::from_xywh(
                origin.x as f32 - pad,
                origin.y as f32 - pad,
                w + pad * 2.0,
                (metrics.descent - metrics.ascent) + pad * 2.0,
            );
            paint.set_color(skia_color(Color::rgba(0, 0, 0, 120)));
            canvas.draw_round_rect(bg, 3.0, 3.0, &paint);
            paint.set_color(skia_color(Color::rgb(255, 255, 255)));
            canvas.draw_str(
                text,
                (
                    origin.x as f32,
                    origin.y as f32 - metrics.ascent + pad * 0.5,
                ),
                &font,
                &paint,
            );
        }
    }
}

fn draw_text_draft(canvas: &Canvas, draft: &TextDraft, theme: Theme) {
    let font = ui_font(14.0, false);
    let mut paint = Paint::default();
    paint.set_anti_alias(true);
    paint.set_color(skia_color(Color::rgb(255, 255, 255)));

    let shown = format!("{}{}", draft.text, draft.preedit);
    let x = draft.origin.x as f32;
    let y = draft.origin.y as f32 - font.metrics().1.ascent + 3.0;
    if shown.is_empty() {
        // 空输入时画一根闪烁不起来的竖线，至少告诉用户「可以打字了」。
        let mut caret = Paint::default();
        caret.set_anti_alias(true);
        caret.set_color(skia_color(theme.accent));
        caret.set_stroke_width(1.5);
        canvas.draw_line((x, y - 14.0), (x, y + 3.0), &caret);
        return;
    }
    canvas.draw_str(&shown, (x, y), &font, &paint);

    if !draft.preedit.is_empty() {
        let committed_w = {
            let (w, _) = font.measure_str(&draft.text, None);
            w
        };
        let (full_w, _) = font.measure_str(&shown, None);
        let mut underline = Paint::default();
        underline.set_anti_alias(true);
        underline.set_color(skia_color(theme.accent));
        underline.set_stroke_width(1.2);
        canvas.draw_line(
            (x + committed_w, y + 3.0),
            (x + full_w, y + 3.0),
            &underline,
        );
    }
}

fn draw_arrow(canvas: &Canvas, from: (f32, f32), to: (f32, f32), paint: &Paint) {
    let (dx, dy) = (to.0 - from.0, to.1 - from.1);
    let len = (dx * dx + dy * dy).sqrt();
    if len < 0.01 {
        return;
    }
    let (ux, uy) = (dx / len, dy / len);
    // 线身缩短一点，别从箭头尖里穿出来。
    let head = (len * 0.28).clamp(9.0, 26.0);
    let body_end = (to.0 - ux * head * 0.85, to.1 - uy * head * 0.85);
    canvas.draw_line(from, body_end, paint);

    let (nx, ny) = (-uy, ux);
    let wing = head * 0.5;
    let base = (to.0 - ux * head, to.1 - uy * head);
    let mut path = PathBuilder::new();
    path.move_to((base.0 + nx * wing, base.1 + ny * wing));
    path.line_to(to);
    path.line_to((base.0 - nx * wing, base.1 - ny * wing));
    canvas.draw_path(&path.detach(), paint);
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

    let typeface = TYPEFACE.get_or_init(|| {
        let manager = FontMgr::new();
        ["PingFang SC", "Hiragino Sans GB", "Helvetica Neue"]
            .iter()
            .find_map(|name| manager.match_family_style(name, FontStyle::normal()))
            .or_else(|| manager.legacy_make_typeface(None, FontStyle::normal()))
    });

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
    draw_shapes_for_export(canvas, shapes, theme);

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
