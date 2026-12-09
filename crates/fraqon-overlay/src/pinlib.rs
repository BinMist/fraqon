//! 贴图库：把所有贴图的缩略图排成网格，点一张就把它提到最前。
//!
//! 和 `prefs` 一样只画不建窗——窗口、事件、滚动都由 app 层负责。

use skia_safe::{
    AlphaType, Canvas, ClipOp, ColorType, Font, Image, ImageInfo, Paint, Rect, RRect,
};

use fraqon_ui::Color;

use crate::annotate::ui_font;

/// 网格参数（逻辑点）。
const PAD: f32 = 20.0;
const GAP: f32 = 16.0;
const COLS: usize = 3;
const FOOTER: f32 = 34.0;
const RADIUS: f32 = 10.0;

#[derive(Debug)]
pub struct Item<'a> {
    pub image: &'a Image,
    pub label: String,
}

#[derive(Debug)]
pub struct Scene<'a> {
    pub items: &'a [Item<'a>],
    /// 底栏提示（已按当前语言取好），空串就不画。
    pub hint: &'a str,
    pub hover: Option<usize>,
    pub scroll: f32,
    pub theme: fraqon_ui::Theme,
    pub scale: f32,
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
    pub max_scroll: f32,
    pub empty: bool,
}

fn card_width(width: f32) -> f32 {
    (width - PAD * 2.0 - GAP * (COLS as f32 - 1.0)) / COLS as f32
}

/// 算每一张卡的位置。`width`/`height` 是逻辑点。
pub fn layout(width: f32, height: f32, count: usize, scroll: f32) -> Layout {
    let cw = card_width(width).max(80.0);
    let thumb_h = cw * 0.62;
    let ch = thumb_h + FOOTER;
    let mut cards = Vec::with_capacity(count);
    for index in 0..count {
        let col = index % COLS;
        let row = index / COLS;
        let x = PAD + col as f32 * (cw + GAP);
        let y = PAD + row as f32 * (ch + GAP) - scroll;
        let rect = Rect::from_xywh(x, y, cw, ch);
        // 完全在窗口外的就不画了，滚动时省点力气。
        if rect.bottom() >= 0.0 && rect.top() <= height {
            cards.push(Card {
                rect,
                thumb: Rect::from_xywh(x, y, cw, thumb_h),
                index,
            });
        }
    }
    let rows = count.div_ceil(COLS);
    let content = PAD * 2.0 + rows as f32 * ch + rows.saturating_sub(1) as f32 * GAP;
    Layout {
        cards,
        max_scroll: (content + 26.0 - height).max(0.0),
        empty: count == 0,
    }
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

pub fn render(dst: &mut [u32], width: u32, height: u32, scene: &Scene) {
    let w = width as usize;
    let h = height as usize;
    debug_assert_eq!(dst.len(), w * h);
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
    let layout = self::layout(lw, lh, scene.items.len(), scene.scroll);

    if layout.empty {
        let font = ui_font(14.0, false);
        let text = "贴图库是空的 · 截一张图，或按 ⌥S 从剪贴板贴图";
        let w_text = font.measure_str(text, None).0;
        text_at(
            canvas,
            text,
            (lw - w_text) / 2.0,
            lh / 2.0,
            14.0,
            scene.theme.text_secondary,
        );
        return;
    }

    for card in &layout.cards {
        let Some(item) = scene.items.get(card.index) else {
            continue;
        };
        let hovered = scene.hover == Some(card.index);
        // 卡片底：悬停时提亮一档。
        let bg = scene.theme.surface_raised;
        let rrect = RRect::new_rect_radii(
            card.rect,
            &[
                skia_safe::Point::new(RADIUS, RADIUS),
                skia_safe::Point::new(RADIUS, RADIUS),
                skia_safe::Point::new(RADIUS, RADIUS),
                skia_safe::Point::new(RADIUS, RADIUS),
            ],
        );
        let mut paint = Paint::default();
        paint.set_anti_alias(true);
        paint.set_color(skia_color(bg));
        canvas.draw_rrect(rrect, &paint);
        round_stroke(
            canvas,
            card.rect,
            RADIUS,
            if hovered {
                scene.theme.accent
            } else {
                with_alpha(scene.theme.border, 60)
            },
            if hovered { 1.5 } else { 1.0 },
        );

        // 缩略图：按比例放进卡片的图形区，居中；超出用圆角裁掉。
        let thumb = Rect::from_ltrb(
            card.thumb.left() + 6.0,
            card.thumb.top() + 6.0,
            card.thumb.right() - 6.0,
            card.thumb.bottom() - 6.0,
        );
        let well = RRect::new_rect_radii(
            thumb,
            &[
                skia_safe::Point::new(6.0, 6.0),
                skia_safe::Point::new(6.0, 6.0),
                skia_safe::Point::new(6.0, 6.0),
                skia_safe::Point::new(6.0, 6.0),
            ],
        );
        let mut paint = Paint::default();
        paint.set_anti_alias(true);
        paint.set_color(skia_color(scene.theme.surface));
        canvas.draw_rrect(well, &paint);

        let (iw, ih) = (item.image.width() as f32, item.image.height() as f32);
        let fit = (thumb.width() / iw).min(thumb.height() / ih);
        let tw = iw * fit;
        let th = ih * fit;
        let tx = thumb.left() + (thumb.width() - tw) / 2.0;
        let ty = thumb.top() + (thumb.height() - th) / 2.0;
        let target = Rect::from_xywh(tx, ty, tw, th);

        canvas.save();
        let clip = RRect::new_rect_radii(
            thumb,
            &[
                skia_safe::Point::new(6.0, 6.0),
                skia_safe::Point::new(6.0, 6.0),
                skia_safe::Point::new(6.0, 6.0),
                skia_safe::Point::new(6.0, 6.0),
            ],
        );
        canvas.clip_rrect(clip, ClipOp::Intersect, true);
        canvas.draw_image_rect_with_sampling_options(
            item.image,
            None,
            target,
            skia_safe::SamplingOptions::from(skia_safe::FilterMode::Linear),
            &Paint::default(),
        );
        canvas.restore();

        // 底部：尺寸 + 序号。
        let base = card.rect.bottom() - 12.0;
        text_at(
            canvas,
            &item.label,
            card.rect.left() + 8.0,
            base,
            12.0,
            scene.theme.text_secondary,
        );
        let badge = format!("#{}", card.index + 1);
        let font = ui_font(12.0, false);
        let bw = font.measure_str(&badge, None).0;
        text_at(
            canvas,
            &badge,
            card.rect.right() - 8.0 - bw,
            base,
            12.0,
            scene.theme.text_secondary,
        );
    }

    // 底栏提示：先铺一层底色，把滚到下面的卡片盖住，否则文字会和缩略图叠在一起。
    if !scene.hint.is_empty() {
        fill(
            canvas,
            Rect::from_xywh(0.0, lh - 30.0, lw, 30.0),
            scene.theme.background.with_alpha(255),
        );
        let font = ui_font(12.0, false);
        let width = font.measure_str(scene.hint, None).0;
        text_at(
            canvas,
            scene.hint,
            (lw - width) / 2.0,
            lh - 12.0,
            12.0,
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

fn round_stroke(canvas: &Canvas, rect: Rect, radius: f32, color: Color, width: f32) {
    let mut paint = Paint::default();
    paint.set_anti_alias(true);
    paint.set_style(skia_safe::PaintStyle::Stroke);
    paint.set_stroke_width(width);
    let c = skia_color(color);
    paint.set_color(c);
    canvas.draw_rrect(
        RRect::new_rect_radii(
            rect,
            &[
                skia_safe::Point::new(radius, radius),
                skia_safe::Point::new(radius, radius),
                skia_safe::Point::new(radius, radius),
                skia_safe::Point::new(radius, radius),
            ],
        ),
        &paint,
    );
}

fn text_at(canvas: &Canvas, value: &str, x: f32, baseline: f32, size: f32, color: Color) {
    let font: Font = ui_font(size, false);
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
