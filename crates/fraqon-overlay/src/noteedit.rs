//! 新建便签的编辑窗：一张纸、一段文字、一条光标。

use fraqon_ui::Theme;
use skia_safe::{Canvas, Color, ImageInfo, Paint, RRect, Rect};

use crate::annotate::ui_font;

pub const PW: f32 = 460.0;
pub const PH: f32 = 220.0;

#[allow(missing_debug_implementations)]
pub struct Scene<'a> {
    pub text: &'a str,
    pub theme: Theme,
    pub scale: f32,
    pub hint: &'a str,
}

fn text_at(canvas: &Canvas, text: &str, font: &skia_safe::Font, x: f32, y: f32, paint: &Paint) {
    canvas.draw_str(text, skia_safe::Point::new(x, y), font, paint);
}

fn skia_color(color: fraqon_ui::Color) -> Color {
    Color::from_argb(color.a, color.r, color.g, color.b)
}

pub fn render(buffer: &mut [u8], width: usize, height: usize, scale: f32, scene: &Scene) {
    let Some(mut surface) = skia_safe::surfaces::wrap_pixels(
        &ImageInfo::new(
            (width as i32, height as i32),
            skia_safe::ColorType::BGRA8888,
            skia_safe::AlphaType::Premul,
            None,
        ),
        buffer,
        width * 4,
        None,
    ) else {
        return;
    };
    let canvas = surface.canvas();
    canvas.clear(Color::TRANSPARENT);
    canvas.scale((scale, scale));
    let lw = width as f32 / scale;
    let lh = height as f32 / scale;

    let mut paper = Paint::default();
    paper.set_anti_alias(true);
    paper.set_color(skia_color(scene.theme.surface));
    canvas.draw_rrect(
        RRect::new_rect_xy(Rect::from_xywh(0.0, 0.0, lw, lh), 12.0, 12.0),
        &paper,
    );

    let pad = 18.0;
    let body = ui_font(13.5, false);
    let mut ink = Paint::default();
    ink.set_anti_alias(true);
    ink.set_color(skia_color(scene.theme.text_primary));

    // 按窗宽折行，行数超了就整体上滚，让光标那行始终看得见。
    let limit = lw - pad * 2.0;
    let line_h = 19.0;
    let rows = ((lh - pad * 2.0 - 22.0) / line_h).floor().max(1.0) as usize;
    let mut lines: Vec<String> = Vec::new();
    let mut current = String::new();
    for ch in scene.text.chars() {
        if ch == '\n' {
            lines.push(std::mem::take(&mut current));
            continue;
        }
        let mut probe = current.clone();
        probe.push(ch);
        if body.measure_str(&probe, None).0 > limit && !current.is_empty() {
            lines.push(std::mem::take(&mut current));
        }
        current.push(ch);
    }
    lines.push(current);
    let shown = lines.len().saturating_sub(rows);
    for (row, text) in lines.iter().skip(shown).enumerate() {
        let y = pad + line_h * (row as f32 + 1.0) - 5.0;
        if !text.is_empty() {
            text_at(&canvas, text, &body, pad, y, &ink);
        }
        // 光标画在最后一行末尾。
        if row + shown == lines.len() - 1 {
            let w = body.measure_str(text, None).0;
            let mut caret = Paint::default();
            caret.set_anti_alias(true);
            caret.set_color(skia_color(scene.theme.accent));
            caret.set_stroke_width(1.6);
            canvas.draw_line((pad + w + 1.0, y - 12.0), (pad + w + 1.0, y + 3.0), &caret);
        }
    }

    let hint_font = ui_font(11.0, false);
    let mut hint = Paint::default();
    hint.set_anti_alias(true);
    hint.set_color(skia_color(scene.theme.text_secondary));
    text_at(&canvas, scene.hint, &hint_font, pad, lh - 12.0, &hint);
}
