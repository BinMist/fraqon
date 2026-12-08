//! 晾衣绳：屏幕顶部滑下的一条横向缩略条，放最近的截图 / 剪贴板图片。
//!
//! 和 `pinlib` 一样只画不建窗：窗口、动画、拖拽都由 app 层负责。
//! 点一下 = 写回剪贴板；⌥ 拖 = 拖成文件；空格 = Quick Look。

use skia_safe::{Canvas, ClipOp, Image, ImageInfo, Paint, RRect, Rect};

use fraqon_ui::{Color, Theme};

use crate::annotate::ui_font;

/// 卡片与间距（逻辑点）。
const PAD: f32 = 14.0;
/// 顶部留一点给「晾衣绳」的杆子和标题。
pub const HEADER: f32 = 26.0;
const CARD_W: f32 = 156.0;
const CARD_H: f32 = 108.0;
const GAP: f32 = 12.0;
const RADIUS: f32 = 8.0;

#[derive(Debug)]
pub struct Item<'a> {
    pub image: &'a Image,
    /// 右下角说明（时间 / 尺寸）。
    pub label: String,
}

#[derive(Debug)]
pub struct Scene<'a> {
    pub items: &'a [Item<'a>],
    pub hover: Option<usize>,
    pub theme: Theme,
    pub scale: f32,
    /// 底栏提示，已按语言取好。
    pub hint: &'a str,
}

#[derive(Clone, Copy, Debug)]
pub struct Card {
    pub rect: Rect,
    pub thumb: Rect,
    pub index: usize,
}

#[derive(Debug)]
pub struct Layout {
    pub cards: Vec<Card>,
    pub empty: bool,
}

/// 横向排卡片；超宽就按可用宽度压缩间距，不做滚动——晾衣绳的定位是「一眼能看全」。
pub fn layout(lw: f32, lh: f32, count: usize) -> Layout {
    if count == 0 {
        return Layout {
            cards: Vec::new(),
            empty: true,
        };
    }
    let avail = (lw - PAD * 2.0).max(1.0);
    let fit = ((avail + GAP) / (CARD_W + GAP)).floor().max(1.0);
    let shown = count.min(fit as usize);
    let gap = if shown > 1 {
        ((avail - CARD_W * shown as f32) / (shown as f32 - 1.0)).clamp(4.0, GAP)
    } else {
        0.0
    };
    let total = CARD_W * shown as f32 + gap * (shown as f32 - 1.0);
    let left = PAD + (avail - total) / 2.0;
    let top = HEADER + 4.0;
    let mut cards = Vec::with_capacity(shown);
    for index in 0..shown {
        let x = left + index as f32 * (CARD_W + gap);
        let rect = Rect::from_xywh(x, top, CARD_W, CARD_H);
        let thumb = Rect::from_ltrb(rect.left() + 4.0, rect.top() + 4.0, rect.right() - 4.0, rect.bottom() - 24.0);
        cards.push(Card { rect, thumb, index });
    }
    let _ = lh;
    Layout { cards, empty: false }
}

pub fn hit(layout: &Layout, x: f32, y: f32) -> Option<usize> {
    layout
        .cards
        .iter()
        .find(|card| {
            x >= card.rect.left()
                && x <= card.rect.right()
                && y >= card.rect.top()
                && y <= card.rect.bottom()
        })
        .map(|card| card.index)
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
    canvas.scale((scale, scale));
    let (lw, lh) = (width as f32 / scale, height as f32 / scale);

    // 底板：圆角 + 细边，材质开着时 alpha 让它透出底下的毛玻璃。
    let r = 14.0;
    let mut paint = Paint::default();
    paint.set_anti_alias(true);
    paint.set_color(skia_color(scene.theme.surface));
    canvas.draw_rrect(round_rect(Rect::from_wh(lw, lh), r), &paint);
    stroke(&canvas, Rect::from_wh(lw, lh), r, with_alpha(scene.theme.border, 70), 1.0);

    // 顶端那根「绳」：一条 1px 亮线，视觉上像挂着的杆子。
    let mut line = Paint::default();
    line.set_anti_alias(true);
    line.set_color(skia_color(with_alpha(scene.theme.border, 120)));
    canvas.draw_rect(Rect::from_ltrb(10.0, 0.5, lw - 10.0, 1.5), &line);

    let layout = layout(lw, lh, scene.items.len());
    if layout.empty {
        let text = fraqon_i18n::t(fraqon_i18n::Key::ShelfEmpty);
        let font = ui_font(13.0, false);
        let w = font.measure_str(text, None).0;
        draw_text(&canvas, text, (lw - w) / 2.0, lh / 2.0 + 4.0, 13.0, scene.theme.text_secondary);
        return;
    }

    for card in &layout.cards {
        let Some(item) = scene.items.get(card.index) else {
            continue;
        };
        let hovered = scene.hover == Some(card.index);
        let bg = if hovered {
            scene.theme.surface_raised
        } else {
            with_alpha(scene.theme.surface_raised, 200)
        };
        let mut paint = Paint::default();
        paint.set_anti_alias(true);
        paint.set_color(skia_color(bg));
        canvas.draw_rrect(round_rect(card.rect, RADIUS), &paint);
        stroke(
            &canvas,
            card.rect,
            RADIUS,
            if hovered {
                scene.theme.accent
            } else {
                with_alpha(scene.theme.border, 60)
            },
            if hovered { 1.5 } else { 1.0 },
        );

        // 缩略图
        let (iw, ih) = (item.image.width() as f32, item.image.height() as f32);
        if iw <= 0.0 || ih <= 0.0 {
            continue;
        }
        let fit = (card.thumb.width() / iw).min(card.thumb.height() / ih);
        let (tw, th) = (iw * fit, ih * fit);
        let tx = card.thumb.left() + (card.thumb.width() - tw) / 2.0;
        let ty = card.thumb.top() + (card.thumb.height() - th) / 2.0;
        canvas.save();
        canvas.clip_rrect(
            round_rect(card.thumb, 6.0),
            ClipOp::Intersect,
            true,
        );
        canvas.draw_image_rect_with_sampling_options(
            item.image,
            None,
            Rect::from_xywh(tx, ty, tw, th),
            skia_safe::SamplingOptions::from(skia_safe::FilterMode::Linear),
            &Paint::default(),
        );
        canvas.restore();

        draw_text(
            &canvas,
            &item.label,
            card.rect.left() + 8.0,
            card.rect.bottom() - 7.0,
            11.0,
            scene.theme.text_secondary,
        );
    }

    if !scene.hint.is_empty() {
        let font = ui_font(11.5, false);
        let w = font.measure_str(scene.hint, None).0;
        draw_text(
            &canvas,
            scene.hint,
            (lw - w) / 2.0,
            18.0,
            11.5,
            with_alpha(scene.theme.text_secondary, 190),
        );
    }
}

fn round_rect(rect: Rect, radius: f32) -> RRect {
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

fn stroke(canvas: &Canvas, rect: Rect, radius: f32, color: Color, width: f32) {
    let mut paint = Paint::default();
    paint.set_anti_alias(true);
    paint.set_style(skia_safe::PaintStyle::Stroke);
    paint.set_stroke_width(width);
    paint.set_color(skia_color(color));
    canvas.draw_rrect(round_rect(rect, radius), &paint);
}

fn draw_text(canvas: &Canvas, value: &str, x: f32, baseline: f32, size: f32, color: Color) {
    let font = ui_font(size, false);
    let mut paint = Paint::default();
    paint.set_anti_alias(true);
    paint.set_color(skia_color(color));
    canvas.draw_str(value, (x, baseline), &font, &paint);
}

fn with_alpha(color: Color, alpha: u8) -> Color {
    Color::rgba(color.r, color.g, color.b, alpha)
}

fn skia_color(c: Color) -> skia_safe::Color {
    skia_safe::Color::from_argb(c.a, c.r, c.g, c.b)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cards_fit_inside_the_strip() {
        let layout = layout(900.0, 150.0, 6);
        assert!(!layout.empty);
        assert!(layout.cards.len() <= 6);
        for card in &layout.cards {
            assert!(card.rect.left() >= 0.0);
            assert!(card.rect.right() <= 900.0);
            assert!(card.rect.bottom() <= 150.0);
        }
    }

    #[test]
    fn empty_strip_has_no_cards() {
        let layout = layout(900.0, 150.0, 0);
        assert!(layout.empty);
        assert!(layout.cards.is_empty());
        assert_eq!(hit(&layout, 100.0, 60.0), None);
    }

    #[test]
    fn hit_finds_the_card_under_the_pointer() {
        let layout = layout(1000.0, 150.0, 5);
        let card = layout.cards[2];
        let center = skia_safe::Point::new(
            (card.rect.left() + card.rect.right()) / 2.0,
            (card.rect.top() + card.rect.bottom()) / 2.0,
        );
        assert_eq!(hit(&layout, center.x, center.y), Some(2));
        assert_eq!(hit(&layout, 0.0, 0.0), None);
    }
}
