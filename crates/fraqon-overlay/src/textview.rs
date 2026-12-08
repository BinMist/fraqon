//! 文字结果窗：把 OCR / 翻译出来的文本铺成可读的一段，带滚动和两个按钮。
//!
//! 只做「看和抄」：文本不可编辑，`复制全部` 一键进剪贴板。

use skia_safe::{AlphaType, Canvas, ClipOp, ColorType, ImageInfo, Paint, Rect, RRect};

use fraqon_ui::Color;

use crate::annotate::ui_font;

const PAD: f32 = 20.0;
const BTN_H: f32 = 30.0;
const BTN_W: f32 = 92.0;
const GAP: f32 = 10.0;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Button {
    CopyAll,
    Close,
}

#[derive(Debug)]
pub struct Scene<'a> {
    pub body: &'a str,
    pub scroll: f32,
    pub hover: Option<Button>,
    pub theme: fraqon_ui::Theme,
    pub scale: f32,
}

#[derive(Debug)]
pub struct Layout {
    /// 折好行的文本。
    pub lines: Vec<String>,
    pub text_area: Rect,
    pub copy: Rect,
    pub close: Rect,
    pub line_h: f32,
    pub max_scroll: f32,
}

/// 按窗口宽度硬折行：中英混排不做断词，先把每个字符量一遍宽度。
pub fn layout(width: f32, height: f32, body: &str) -> Layout {
    let font = ui_font(13.0, false);
    let text_w = width - PAD * 2.0;
    let mut lines = Vec::new();
    for para in body.split('\n') {
        if para.is_empty() {
            lines.push(String::new());
            continue;
        }
        let mut line = String::new();
        let mut used = 0.0;
        for ch in para.chars() {
            let w = font.measure_str(ch.to_string(), None).0;
            if used + w > text_w && !line.is_empty() {
                lines.push(std::mem::take(&mut line));
                used = 0.0;
            }
            line.push(ch);
            used += w;
        }
        if !line.is_empty() {
            lines.push(line);
        }
    }

    let line_h = 22.0;
    let footer = PAD + BTN_H;
    let text_area = Rect::from_ltrb(PAD, PAD, width - PAD, height - footer - 12.0);
    let content = lines.len() as f32 * line_h + 8.0;
    let max_scroll = (content - text_area.height()).max(0.0);
    let by = height - PAD - BTN_H;
    Layout {
        lines,
        text_area,
        copy: Rect::from_xywh(PAD, by, BTN_W, BTN_H),
        close: Rect::from_xywh(PAD + BTN_W + GAP, by, BTN_W, BTN_H),
        line_h,
        max_scroll,
    }
}

pub fn hit(layout: &Layout, x: f32, y: f32) -> Option<Button> {
    let inside = |r: Rect| x >= r.left() && x <= r.right() && y >= r.top() && y <= r.bottom();
    if inside(layout.copy) {
        Some(Button::CopyAll)
    } else if inside(layout.close) {
        Some(Button::Close)
    } else {
        None
    }
}

pub fn render(dst: &mut [u32], width: u32, height: u32, scene: &Scene) {
    let w = width as usize;
    let h = height as usize;
    if w == 0 || h == 0 || dst.len() < w * h {
        return;
    }
    let info = ImageInfo::new(
        (width as i32, height as i32),
        ColorType::BGRA8888,
        AlphaType::Premul,
        None,
    );
    // SAFETY: u32 视图无填充、对齐足够，长度固定。
    let bytes =
        unsafe { std::slice::from_raw_parts_mut(dst.as_mut_ptr().cast::<u8>(), dst.len() * 4) };
    let Some(mut surface) = skia_safe::surfaces::wrap_pixels(&info, bytes, w * 4, None) else {
        return;
    };

    let canvas = surface.canvas();
    canvas.scale((scene.scale, scene.scale));
    let lw = width as f32 / scene.scale;
    let lh = height as f32 / scene.scale;

    fill(canvas, Rect::from_wh(lw, lh), scene.theme.background);

    let layout = self::layout(lw, lh, scene.body);

    // 正文：裁剪到文本区，按滚动偏移逐行画。
    canvas.save();
    canvas.clip_rect(layout.text_area, ClipOp::Intersect, true);
    let font = ui_font(13.0, false);
    let mut paint = Paint::default();
    paint.set_anti_alias(true);
    paint.set_color(skia_color(scene.theme.text_primary));
    for (i, line) in layout.lines.iter().enumerate() {
        let y = layout.text_area.top() + 18.0 + i as f32 * layout.line_h - scene.scroll;
        if y < layout.text_area.top() - layout.line_h || y > layout.text_area.bottom() + layout.line_h
        {
            continue;
        }
        canvas.draw_str(line, (layout.text_area.left(), y), &font, &paint);
    }
    canvas.restore();

    if layout.max_scroll > 0.0 {
        let frac = (scene.scroll / layout.max_scroll).clamp(0.0, 1.0);
        let track = Rect::from_ltrb(
            layout.text_area.right() - 6.0,
            layout.text_area.top(),
            layout.text_area.right() - 2.0,
            layout.text_area.bottom(),
        );
        fill(canvas, track, with_alpha(scene.theme.border, 40));
        let thumb_h = (track.height() * (layout.text_area.height() / (layout.lines.len() as f32 * layout.line_h)).min(1.0)).max(24.0);
        let top = track.top() + (track.height() - thumb_h) * frac;
        fill(
            canvas,
            Rect::from_xywh(track.left(), top, track.width(), thumb_h),
            with_alpha(scene.theme.text_secondary, 90),
        );
    }

    button(canvas, layout.copy, "复制全部", scene, scene.hover == Some(Button::CopyAll));
    button(canvas, layout.close, "关闭", scene, scene.hover == Some(Button::Close));
}

fn button(canvas: &Canvas, rect: Rect, label: &str, scene: &Scene, hovered: bool) {
    let bg = if hovered {
        with_alpha(scene.theme.accent, 24)
    } else {
        with_alpha(scene.theme.surface_raised, 235)
    };
    let radius = 7.0;
    let rrect = RRect::new_rect_radii(
        rect,
        &[
            skia_safe::Point::new(radius, radius),
            skia_safe::Point::new(radius, radius),
            skia_safe::Point::new(radius, radius),
            skia_safe::Point::new(radius, radius),
        ],
    );
    let mut paint = Paint::default();
    paint.set_anti_alias(true);
    paint.set_color(skia_color(bg));
    canvas.draw_rrect(rrect, &paint);

    paint.set_style(skia_safe::PaintStyle::Stroke);
    paint.set_stroke_width(1.0);
    paint.set_color(skia_color(if hovered {
        scene.theme.accent
    } else {
        with_alpha(scene.theme.border, 90)
    }));
    canvas.draw_rrect(rrect, &paint);

    let font = ui_font(12.0, false);
    let width = font.measure_str(label, None).0;
    let mut paint = Paint::default();
    paint.set_anti_alias(true);
    paint.set_color(skia_color(if hovered {
        scene.theme.accent
    } else {
        scene.theme.text_primary
    }));
    canvas.draw_str(
        label,
        (
            rect.left() + (rect.width() - width) / 2.0,
            rect.top() + 19.0,
        ),
        &font,
        &paint,
    );
}

fn fill(canvas: &Canvas, rect: Rect, color: Color) {
    let mut paint = Paint::default();
    paint.set_anti_alias(true);
    paint.set_color(skia_color(color));
    canvas.draw_rect(rect, &paint);
}

fn with_alpha(color: Color, alpha: u8) -> Color {
    Color::rgba(color.r, color.g, color.b, alpha)
}

fn skia_color(c: Color) -> skia_safe::Color {
    skia_safe::Color::from_argb(c.a, c.r, c.g, c.b)
}
