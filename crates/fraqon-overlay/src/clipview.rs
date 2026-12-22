//! 剪贴板历史面板：一行一条，点一下写回剪贴板。
//!
//! 只画不建窗；列表数据由 app 层从 `history` 里取出来，转成 [`Row`]。

use skia_safe::{Canvas, ImageInfo, Paint, RRect, Rect};

use fraqon_i18n::{self as i18n, Key, t};
use fraqon_ui::{Color, Theme};

use crate::annotate::ui_font;

pub const PANEL_W: f32 = 560.0;
pub const PANEL_H: f32 = 520.0;

const PAD: f32 = 16.0;
const HEADER: f32 = 48.0;
const ROW_H: f32 = 36.0;
const ROW_GAP: f32 = 2.0;

/// 条目类型，决定左侧那个小标记。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Text,
    Image,
    Link,
}

#[derive(Clone, Debug)]
pub struct Row {
    pub text: String,
    pub when: String,
    pub kind: Kind,
    /// 图片行的缩略图；没有就画「图」字徽章。
    pub thumb: Option<skia_safe::Image>,
    /// 这条对应的历史下标。搜索过滤后列表会变短，写回时要用原下标。
    pub index: usize,
    /// 来源应用名，没有就是空串。
    pub source: String,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Hit {
    Row(usize),
    Clear,
    Search,
    /// 右上角的关闭按钮。
    Close,
}

#[derive(Debug)]
pub struct Layout {
    pub clear: Rect,
    pub rows: Vec<(usize, Rect)>,
    pub max_scroll: f32,
    pub content: Rect,
    /// 头部搜索框。
    pub search: Rect,
    /// 右上角关闭按钮。
    pub close: Rect,
}

pub fn layout(width: f32, height: f32, count: usize, scroll: f32) -> Layout {
    let content_top = HEADER + 8.0;
    let content = Rect::from_ltrb(PAD, content_top, width - PAD, height - 12.0);
    // 关闭按钮常驻最右；搜索框与「清空」依次往左让位。
    let close = Rect::from_xywh(width - PAD - 26.0, 12.0, 26.0, 26.0);
    let search = Rect::from_xywh(close.left() - 8.0 - 196.0, 12.0, 196.0, 26.0);
    let clear = Rect::from_xywh(search.left() - 8.0 - 64.0, 12.0, 64.0, 26.0);
    let row_w = content.width();
    let mut rows = Vec::with_capacity(count);
    for index in 0..count {
        let y = content_top + index as f32 * (ROW_H + ROW_GAP) - scroll;
        let rect = Rect::from_xywh(PAD, y, row_w, ROW_H);
        if rect.bottom() >= content_top && rect.top() <= height {
            rows.push((index, rect));
        }
    }
    let content_h = count as f32 * (ROW_H + ROW_GAP);
    Layout {
        clear,
        rows,
        max_scroll: (content_h - content.height()).max(0.0),
        content,
        search,
        close,
    }
}

pub fn hit(layout: &Layout, x: f32, y: f32) -> Option<Hit> {
    let inside = |r: Rect| x >= r.left() && x <= r.right() && y >= r.top() && y <= r.bottom();
    if inside(layout.clear) {
        return Some(Hit::Clear);
    }
    if inside(layout.search) {
        return Some(Hit::Search);
    }
    if inside(layout.close) {
        return Some(Hit::Close);
    }
    layout
        .rows
        .iter()
        .find(|(_, rect)| inside(*rect))
        .map(|(index, _)| Hit::Row(*index))
}

#[derive(Debug)]
pub struct Scene<'a> {
    pub rows: &'a [Row],
    pub hover: Option<usize>,
    pub scroll: f32,
    pub theme: Theme,
    pub scale: f32,
    /// 当前搜索词，空串表示没在搜。
    pub query: &'a str,
    /// 标题；`None` 用默认的「剪贴板历史」。
    pub title: Option<&'a str>,
    /// 右上角「清空」按钮画不画（搜索窗没有可清的数据）。
    pub clear: bool,
    /// 空列表时的那句话；`None` 用剪贴板的默认文案。
    pub empty: Option<&'a str>,
    /// 画不画搜索框（权限引导这种按钮列表不画）。
    pub search: bool,
    /// 画不画左侧类型图标（纯文字按钮列表不画）。
    pub icons: bool,
    /// 搜索框占位词；`None` 用默认的「搜索」。
    pub placeholder: Option<&'a str>,
    /// 标题右边画不画「N 条」计数（确认窗这种按钮列表不画）。
    pub count: bool,
    /// 需要高亮的关键词（空格分词），`None` 不画。
    pub highlight: Option<&'a str>,
    /// 画不画右上角关闭按钮。
    pub close: bool,
}

pub fn render(dst: &mut [u32], width: u32, height: u32, scene: &Scene) {
    let w = width as usize;
    let h = height as usize;
    debug_assert_eq!(dst.len(), w * h);
    if w == 0 || h == 0 || dst.len() < w * h {
        return;
    }
    let info = ImageInfo::new(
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
    // 缓冲复用且面板可能半透明：先清成透明，否则上一帧的像素会透上来。
    canvas.clear(skia_safe::Color::TRANSPARENT);
    canvas.scale((scene.scale, scene.scale));
    let lw = width as f32 / scene.scale;
    let lh = height as f32 / scene.scale;

    fill(canvas, Rect::from_wh(lw, lh), scene.theme.background);
    let layout = layout(lw, lh, scene.rows.len(), scene.scroll);

    // 头部：标题 + 条数 + 清空按钮。
    text_at(
        canvas,
        scene.title.unwrap_or_else(|| t(Key::ClipTitle)),
        PAD,
        30.0,
        15.0,
        scene.theme.text_primary,
    );
    let title = scene.title.unwrap_or_else(|| t(Key::ClipTitle));
    if scene.count {
        let count = i18n::count(scene.rows.len());
        let cw = ui_font(12.0, false).measure_str(&count, None).0;
        text_at(
            canvas,
            &count,
            PAD + ui_font(15.0, false).measure_str(title, None).0 + 10.0,
            30.0,
            12.0,
            scene.theme.text_secondary,
        );
        let _ = cw;
    }
    let mut paint = Paint::default();
    paint.set_anti_alias(true);
    paint.set_color(skia_color(scene.theme.border));
    canvas.draw_line((PAD, HEADER), (lw - PAD, HEADER), &paint);

    // 搜索框：左边放大镜，空着时显示占位词。
    if scene.search {
        stroke_round(canvas, layout.search, 6.0, scene.theme.border, 1.0);
        {
            let cx = layout.search.left() + 12.0;
            let cy = layout.search.top() + layout.search.height() / 2.0 - 1.0;
            let mut paint = Paint::default();
            paint.set_anti_alias(true);
            paint.set_style(skia_safe::PaintStyle::Stroke);
            paint.set_stroke_width(1.3);
            paint.set_color(skia_color(scene.theme.text_secondary));
            canvas.draw_circle((cx, cy), 4.4, &paint);
            canvas.draw_line((cx + 3.2, cy + 3.2), (cx + 6.4, cy + 6.4), &paint);
        }
        let field_x = layout.search.left() + 25.0;
        if scene.query.is_empty() {
            text_at(
                canvas,
                t(Key::ClipSearch),
                field_x,
                layout.search.top() + layout.search.height() / 2.0 + 4.5,
                12.0,
                scene.theme.text_secondary,
            );
        } else {
            let room = layout.search.width() - 34.0;
            let font = ui_font(12.0, false);
            let mut shown = scene.query.to_owned();
            if font.measure_str(&shown, None).0 > room {
                let mut cut = shown.chars().count();
                while cut > 1 {
                    cut -= 1;
                    let candidate: String = shown.chars().take(cut).collect::<String>() + "…";
                    if font.measure_str(&candidate, None).0 <= room {
                        shown = candidate;
                        break;
                    }
                }
            }
            text_at(
                canvas,
                &shown,
                field_x,
                layout.search.top() + layout.search.height() / 2.0 + 4.5,
                12.0,
                scene.theme.text_primary,
            );
        }
    }

    if scene.clear {
        stroke_round(canvas, layout.clear, 6.0, scene.theme.border, 1.0);
        let tw = ui_font(12.0, false).measure_str(t(Key::ClipClear), None).0;
        text_at(
            canvas,
            t(Key::ClipClear),
            layout.clear.left() + (layout.clear.width() - tw) / 2.0,
            layout.clear.top() + layout.clear.height() / 2.0 + 4.5,
            12.0,
            scene.theme.text_primary,
        );
    }

    if scene.close {
        stroke_round(
            canvas,
            layout.close,
            layout.close.height() / 2.0,
            scene.theme.border,
            1.0,
        );
        let cx = layout.close.left() + layout.close.width() / 2.0;
        let cy = layout.close.top() + layout.close.height() / 2.0;
        let mut paint = Paint::default();
        paint.set_anti_alias(true);
        paint.set_style(skia_safe::PaintStyle::Stroke);
        paint.set_stroke_width(1.4);
        paint.set_color(skia_color(scene.theme.text_secondary));
        canvas.draw_line((cx - 4.2, cy - 4.2), (cx + 4.2, cy + 4.2), &paint);
        canvas.draw_line((cx - 4.2, cy + 4.2), (cx + 4.2, cy - 4.2), &paint);
    }

    if scene.rows.is_empty() {
        let hint = if let Some(text) = scene.empty {
            text
        } else if scene.query.is_empty() {
            t(Key::ClipEmpty)
        } else {
            t(Key::ClipNoMatch)
        };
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

        // 左侧 28×28 槽位：图片铺缩略图；文字只给一个小 T，不占方块。
        let slot = 28.0;
        let box_ = Rect::from_xywh(
            rect.left() + 6.0,
            rect.top() + (ROW_H - slot) * 0.5,
            slot,
            slot,
        );
        if let Some(thumb) = &row.thumb {
            fill_round(canvas, box_, 6.0, scene.theme.surface_raised);
            stroke_round(canvas, box_, 6.0, scene.theme.border, 0.75);
            let iw = thumb.width() as f32;
            let ih = thumb.height() as f32;
            if iw > 0.0 && ih > 0.0 {
                let side = iw.min(ih);
                let src = Rect::from_xywh((iw - side) * 0.5, (ih - side) * 0.5, side, side);
                canvas.save();
                canvas.clip_rrect(rrect(box_, 6.0), skia_safe::ClipOp::Intersect, true);
                let mut paint = Paint::default();
                paint.set_anti_alias(true);
                canvas.draw_image_rect(
                    thumb,
                    Some((&src, skia_safe::canvas::SrcRectConstraint::Fast)),
                    box_,
                    &paint,
                );
                canvas.restore();
            }
        } else if scene.icons {
            // 文字行：一个 T 就够了，别再加底色方块；链接行画链环图标。
            if row.kind == Kind::Link {
                draw_link_icon(
                    canvas,
                    box_.left() + box_.width() / 2.0,
                    box_.top() + box_.height() / 2.0,
                    scene.theme.text_secondary,
                );
            } else {
                let (glyph, size) = match row.kind {
                    Kind::Image => ("图", 12.0),
                    _ => ("T", 14.0),
                };
                let tw = ui_font(size, false).measure_str(glyph, None).0;
                text_at(
                    canvas,
                    glyph,
                    box_.left() + (box_.width() - tw) / 2.0,
                    box_.top() + box_.height() / 2.0 + size * 0.36,
                    size,
                    scene.theme.text_secondary,
                );
            }
        }

        let ww = ui_font(11.5, false).measure_str(&row.when, None).0;
        let source_w = if row.source.is_empty() {
            0.0
        } else {
            ui_font(11.0, false).measure_str(&row.source, None).0 + 12.0
        };
        // 正文让出右侧「来源 · 时间」的位置，超了就用省略号收尾。
        let text_left = rect.left() + if scene.icons { 44.0 } else { 16.0 };
        let room = (rect.right() - 8.0 - ww - source_w - 10.0 - text_left).max(24.0);
        let font = ui_font(13.0, false);
        let mut label = row.text.clone();
        if font.measure_str(&label, None).0 > room {
            let mut cut = label.chars().count();
            while cut > 1 {
                cut -= 1;
                let candidate: String = label.chars().take(cut).collect::<String>() + "…";
                if font.measure_str(&candidate, None).0 <= room {
                    label = candidate;
                    break;
                }
            }
        }
        text_at(
            canvas,
            &label,
            text_left,
            rect.top() + ROW_H * 0.5 + 4.5,
            13.0,
            scene.theme.text_primary,
        );
        // 命中词用强调色再描一遍，叠在原文上，不改布局。
        if let Some(query) = scene.highlight {
            let font = ui_font(13.0, false);
            let lower = label.to_lowercase();
            for term in query.split_whitespace() {
                let term = term.to_lowercase();
                if term.is_empty() {
                    continue;
                }
                let mut from = 0;
                while let Some(at) = lower[from..].find(&term) {
                    let start = from + at;
                    let end = start + term.chars().count();
                    let prefix: String = label.chars().take(start).collect();
                    let frag: String = label.chars().skip(start).take(end - start).collect();
                    let x = text_left + font.measure_str(&prefix, None).0;
                    text_at(
                        canvas,
                        &frag,
                        x,
                        rect.top() + ROW_H * 0.5 + 4.5,
                        13.0,
                        scene.theme.accent,
                    );
                    from = start + term.len();
                    if from >= lower.len() {
                        break;
                    }
                }
            }
        }
        text_at(
            canvas,
            &row.when,
            rect.right() - 8.0 - ww,
            rect.top() + ROW_H * 0.5 + 4.5,
            11.5,
            scene.theme.text_secondary,
        );
        if !row.source.is_empty() {
            let sx = rect.right() - 8.0 - ww - source_w;
            text_at(
                canvas,
                &row.source,
                sx + 8.0,
                rect.top() + ROW_H * 0.5 + 4.5,
                11.0,
                scene.theme.text_secondary,
            );
            text_at(
                canvas,
                "·",
                sx + 1.0,
                rect.top() + ROW_H * 0.5 + 4.5,
                11.0,
                scene.theme.text_secondary,
            );
        }
    }
}

fn fill(canvas: &Canvas, rect: Rect, color: Color) {
    let mut paint = Paint::default();
    paint.set_anti_alias(true);
    paint.set_color(skia_color(color));
    canvas.draw_rect(rect, &paint);
}

/// 链接类型的小图标：两节链环斜着扣在一起，和正文同一灰度。
fn draw_link_icon(canvas: &Canvas, cx: f32, cy: f32, color: Color) {
    let mut paint = Paint::default();
    paint.set_anti_alias(true);
    paint.set_style(skia_safe::PaintStyle::Stroke);
    paint.set_stroke_width(1.4);
    paint.set_color(skia_color(color));
    canvas.save();
    canvas.translate((cx, cy));
    canvas.rotate(-45.0, None);
    // 左右两节胶囊，中心重叠一格，看起来就是一个链环套一个链环。
    for dx in [-3.6f32, 3.6f32] {
        canvas.draw_rrect(
            rrect(Rect::from_xywh(dx - 4.2, -3.2, 8.4, 6.4), 3.2),
            &paint,
        );
    }
    canvas.restore();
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
        let layout = layout(PANEL_W, PANEL_H, 20, 0.0);
        assert!(layout.rows.len() >= 7);
        assert!(layout.max_scroll > 0.0);
        for (_, rect) in &layout.rows {
            assert_eq!(rect.left(), PAD);
            assert!(rect.right() <= PANEL_W);
        }
    }

    #[test]
    fn close_button_sits_top_right_and_hits() {
        let layout = layout(PANEL_W, PANEL_H, 5, 0.0);
        assert!(layout.close.right() <= PANEL_W);
        assert!(layout.close.top() <= HEADER);
        assert_eq!(
            hit(
                &layout,
                layout.close.left() + layout.close.width() / 2.0,
                layout.close.top() + layout.close.height() / 2.0
            ),
            Some(Hit::Close)
        );
        // 搜索框要给关闭按钮让位，不能压在一起。
        assert!(layout.search.right() < layout.close.left());
    }

    #[test]
    fn hit_rows_and_clear() {
        let layout = layout(PANEL_W, PANEL_H, 5, 0.0);
        assert_eq!(hit(&layout, PAD + 10.0, HEADER + 30.0), Some(Hit::Row(0)));
        assert_eq!(
            hit(&layout, layout.clear.left() + 4.0, layout.clear.top() + 4.0),
            Some(Hit::Clear)
        );
        assert_eq!(hit(&layout, 10.0, 10.0), None);
    }
}
