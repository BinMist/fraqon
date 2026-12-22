//! 「排除的应用」选择窗：列出正在运行的常规应用，点一下切换是否排除。
//!
//! 只画不建窗；列表数据由 app 层从 `NSWorkspace` 取出来，转成 [`Row`]。

use skia_safe::{Canvas, Paint, RRect, Rect};

use fraqon_i18n::{Key, t};
use fraqon_ui::{Color, Theme};

use crate::annotate::ui_font;

pub const PANEL_W: f32 = 520.0;
pub const PANEL_H: f32 = 520.0;

const PAD: f32 = 16.0;
const HEADER: f32 = 56.0;
const ROW_H: f32 = 34.0;
const ROW_GAP: f32 = 2.0;

#[derive(Clone, Debug)]
pub struct Row {
    pub name: String,
    pub bundle: String,
    /// 已经在排除名单里。
    pub on: bool,
}

#[derive(Debug)]
pub struct Layout {
    pub rows: Vec<(usize, Rect)>,
    pub max_scroll: f32,
    pub content: Rect,
}

pub fn layout(width: f32, height: f32, count: usize, scroll: f32) -> Layout {
    let content = Rect::from_ltrb(PAD, HEADER, width - PAD, height - PAD);
    let step = ROW_H + ROW_GAP;
    let content_h = count as f32 * step;
    let max_scroll = (content_h - content.height()).max(0.0);
    let offset = scroll.clamp(0.0, max_scroll);
    let first = (offset / step).floor() as usize;
    let mut rows = Vec::new();
    let mut y = content.top() - (offset - first as f32 * step);
    for index in first..count {
        if y > content.bottom() {
            break;
        }
        if y + ROW_H >= content.top() {
            rows.push((index, Rect::from_xywh(PAD, y, content.width(), ROW_H)));
        }
        y += step;
        if rows.len() > 64 {
            break;
        }
    }
    Layout {
        rows,
        max_scroll,
        content,
    }
}

pub fn hit(layout: &Layout, x: f32, y: f32) -> Option<usize> {
    layout
        .rows
        .iter()
        .find(|(_, rect)| {
            x >= rect.left() && x <= rect.right() && y >= rect.top() && y <= rect.bottom()
        })
        .map(|(index, _)| *index)
}

#[derive(Debug)]
pub struct Scene<'a> {
    pub rows: &'a [Row],
    pub hover: Option<usize>,
    pub scroll: f32,
    pub theme: Theme,
    pub scale: f32,
}

pub fn render(dst: &mut [u32], width: u32, height: u32, scene: &Scene) {
    let w = width as usize;
    let h = height as usize;
    if w == 0 || h == 0 || dst.len() < w * h {
        return;
    }
    let info = skia_safe::ImageInfo::new(
        (width as i32, height as i32),
        skia_safe::ColorType::BGRA8888,
        skia_safe::AlphaType::Premul,
        None,
    );
    // SAFETY: u32 视图无填充、对齐足够，长度固定。
    let bytes =
        unsafe { std::slice::from_raw_parts_mut(dst.as_mut_ptr().cast::<u8>(), dst.len() * 4) };
    let Some(mut surface) = skia_safe::surfaces::wrap_pixels(&info, bytes, w * 4, None) else {
        return;
    };
    let canvas = surface.canvas();
    canvas.clear(skia_safe::Color::TRANSPARENT);
    canvas.scale((scene.scale, scene.scale));
    let lw = width as f32 / scene.scale;
    let lh = height as f32 / scene.scale;
    fill(canvas, Rect::from_wh(lw, lh), scene.theme.background);
    let layout = layout(lw, lh, scene.rows.len(), scene.scroll);

    text_at(
        canvas,
        t(Key::ClipExcludeTitle),
        PAD,
        30.0,
        15.0,
        scene.theme.text_primary,
    );
    text_at(
        canvas,
        fraqon_i18n::tr("勾选的应用，它复制的内容不会进历史"),
        PAD,
        46.0,
        11.0,
        scene.theme.text_secondary,
    );
    let mut paint = Paint::default();
    paint.set_anti_alias(true);
    paint.set_color(skia_color(scene.theme.border));
    canvas.draw_line((PAD, HEADER - 6.0), (lw - PAD, HEADER - 6.0), &paint);

    if scene.rows.is_empty() {
        let hint = t(Key::ClipExcludeEmpty);
        let tw = ui_font(12.5, false).measure_str(hint, None).0;
        text_at(
            canvas,
            hint,
            (lw - tw) / 2.0,
            lh / 2.0 + 5.0,
            12.5,
            scene.theme.text_secondary,
        );
        return;
    }

    for (index, rect) in &layout.rows {
        let Some(row) = scene.rows.get(*index) else {
            continue;
        };
        let hovered = scene.hover == Some(*index);
        if hovered {
            fill_round(canvas, *rect, 8.0, scene.theme.surface);
        }
        // 左侧勾选圈：选中的填强调色并画一道勾。
        let box_ = Rect::from_xywh(
            rect.left() + 8.0,
            rect.top() + (ROW_H - 18.0) * 0.5,
            18.0,
            18.0,
        );
        stroke_round(canvas, box_, 9.0, scene.theme.border, 1.0);
        if row.on {
            fill_round(canvas, box_, 9.0, scene.theme.accent);
            let mut paint = Paint::default();
            paint.set_anti_alias(true);
            paint.set_style(skia_safe::PaintStyle::Stroke);
            paint.set_stroke_width(1.6);
            paint.set_color(skia_color(scene.theme.background));
            canvas.draw_line(
                (box_.left() + 4.6, box_.top() + 9.2),
                (box_.left() + 7.9, box_.top() + 12.6),
                &paint,
            );
            canvas.draw_line(
                (box_.left() + 7.9, box_.top() + 12.6),
                (box_.left() + 13.2, box_.top() + 5.6),
                &paint,
            );
        }
        text_at(
            canvas,
            &row.name,
            rect.left() + 36.0,
            rect.top() + ROW_H * 0.5 + 1.5,
            13.0,
            scene.theme.text_primary,
        );
        let nw = ui_font(13.0, false).measure_str(&row.name, None).0;
        text_at(
            canvas,
            &row.bundle,
            rect.left() + 40.0 + nw,
            rect.top() + ROW_H * 0.5 + 2.0,
            10.5,
            scene.theme.text_secondary,
        );
    }
}

fn fill(canvas: &Canvas, rect: Rect, color: Color) {
    let mut paint = Paint::default();
    paint.set_anti_alias(true);
    paint.set_color(skia_color(color));
    canvas.draw_rect(rect, &paint);
}

fn fill_round(canvas: &Canvas, rect: Rect, radius: f32, color: Color) {
    let mut paint = Paint::default();
    paint.set_anti_alias(true);
    paint.set_color(skia_color(color));
    canvas.draw_rrect(rrect(rect, radius), &paint);
}

fn stroke_round(canvas: &Canvas, rect: Rect, radius: f32, color: Color, width: f32) {
    let mut paint = Paint::default();
    paint.set_anti_alias(true);
    paint.set_style(skia_safe::PaintStyle::Stroke);
    paint.set_stroke_width(width);
    paint.set_color(skia_color(color));
    canvas.draw_rrect(rrect(rect, radius), &paint);
}

fn rrect(rect: Rect, radius: f32) -> RRect {
    RRect::new_rect_radii(
        rect,
        &[
            skia_safe::Point::new(radius, radius),
            skia_safe::Point::new(radius, radius),
            skia_safe::Point::new(radius, radius),
            skia_safe::Point::new(radius, radius),
        ],
    )
}

fn text_at(canvas: &Canvas, value: &str, x: f32, baseline: f32, size: f32, color: Color) {
    let font = ui_font(size, false);
    let mut paint = Paint::default();
    paint.set_anti_alias(true);
    paint.set_color(skia_color(color));
    canvas.draw_str(value, (x, baseline), &font, &paint);
}

fn skia_color(c: Color) -> skia_safe::Color {
    skia_safe::Color::from_argb(c.a, c.r, c.g, c.b)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rows_inside_content() {
        let layout = layout(PANEL_W, PANEL_H, 40, 0.0);
        assert!(!layout.rows.is_empty());
        assert!(layout.max_scroll > 0.0);
        for (_, rect) in &layout.rows {
            assert!(rect.right() <= PANEL_W);
        }
    }
}
