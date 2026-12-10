//! 晾衣绳：从菜单栏下沿垂下来的一条手账棉线，最近截图和便签像拼贴一样夹在绳上。
//!
//! 透明底、没有面板矩形：一根带绞纹的靛蓝棉线、木夹子、拍立得相纸、撕边横线纸
//! 和和纸胶带；绳与纸片会随风持续轻摆，看起来像真的从导航栏挂下来的一页手账。

use fraqon_ui::Theme;
use skia_safe::{
    Canvas, ClipOp, Color, Font, FontMgr, FontStyle, Image, ImageInfo, Paint, PaintStyle, Path,
    PathBuilder, RRect, Rect,
};

use crate::annotate::ui_font;

/// 第一张卡片离导航栏的距离，留出绳头。
const TOP_GAP: f32 = 58.0;
/// 一页最多挂十张。
const SHELF_ROWS: usize = 10;
/// 绳尾留白。
const BOTTOM_GAP: f32 = 24.0;
/// 卡片之间至少留出的空隙。
const CARD_GAP: f32 = 12.0;
/// 相框外径（含白边）。
const CARD_W: f32 = 150.0;
const CARD_H: f32 = 108.0;
/// 白边宽度。
const FRAME: f32 = 5.0;
/// 悬停时卡片外侧那个叉号按钮的半径，以及它离卡片边缘的间距。
const CLOSE_R: f32 = 7.5;
const CLOSE_GAP: f32 = 5.0;

/// 绳上的一张卡：有图就是照片，没图就是便签（剪贴板文字或网址）。
#[allow(missing_debug_implementations)]
pub struct Item<'a> {
    pub image: Option<&'a Image>,
    /// 便签正文；照片为空。
    pub text: &'a str,
    /// 是不是网址卡：右下角标域名、左沿加一道强调色。
    pub link: bool,
    /// 绳尾的「＋」卡：点开就是新建便签。
    pub add: bool,
    pub label: String,
}

#[allow(missing_debug_implementations)]
pub struct Scene<'a> {
    pub items: &'a [Item<'a>],
    pub hover: Option<usize>,
    pub theme: Theme,
    pub scale: f32,
    pub hint: &'a str,
    /// 悬停时为 `Some(秒数)`：绳子和卡片按这个相位持续轻摆，像有风。
    pub wind: Option<f32>,
    /// 第一张被挤掉时的下落进度 0.0→1.0；`None` 表示正在稳定挂着的状态。
    pub drop: Option<f32>,
    /// 卡片宽度（逻辑点），跟着偏好里的「小 / 中 / 大」走。
    pub card: f32,
    pub page: usize,
    pub pages: usize,
    pub page_shift: f32,
    pub capture: Option<f32>,
}

/// 一张卡片落成的几何：中心、尺寸、倾角（度）和相框矩形。
#[derive(Clone, Copy, Debug)]
pub struct Card {
    pub rect: Rect,
    pub center: (f32, f32),
    pub angle: f32,
    pub index: usize,
}

#[allow(missing_debug_implementations)]
pub struct Layout {
    pub cards: Vec<Card>,
    /// 空态时文字落点。
    pub empty: (f32, f32),
    /// 绳尾纵坐标，绳子从这里垂到屏幕下方。
    pub rope_len: f32,
}

/// 绳子在纵向的锚点横坐标：窗口正中，正对菜单栏图标。
pub fn rope_x(lw: f32) -> f32 {
    lw / 2.0
}

/// 每张卡片的倾角：固定节奏、不随机，重排后也稳定。
fn tilt(index: usize) -> f32 {
    const ANGLES: [f32; 6] = [-1.6, 1.2, -0.9, 1.8, -1.3, 0.7];
    ANGLES[index % ANGLES.len()]
}

/// 一张竖着挂的晾衣绳：卡片一张接一张夹在绳上，从导航栏往下垂。
/// `photos[i]` 为真时这张是图片，用大卡；便签和「＋」用小卡。
pub fn layout_photos(lw: f32, lh: f32, photos: &[bool], card_w: f32) -> Layout {
    let count = photos.len().min(SHELF_ROWS);
    let rope_len = (lh - 12.0).max(1.0);
    if count == 0 {
        return Layout {
            cards: Vec::new(),
            empty: (rope_x(lw), TOP_GAP + 34.0),
            rope_len,
        };
    }
    let mut cards = Vec::with_capacity(count);
    let mut y = TOP_GAP + 38.0;
    let mut index = 0;
    while index < count {
        let pair: Vec<usize> = (index..(index + 2).min(count)).collect();
        let mut sizes = Vec::with_capacity(pair.len());
        let mut row_h: f32 = 0.0;
        for &i in &pair {
            let cw = if photos[i] {
                (card_w * 1.30).clamp(150.0, 210.0)
            } else {
                (card_w * 0.78).clamp(96.0, 132.0)
            };
            let ch = if photos[i] { cw * 0.68 } else { cw * 0.66 };
            row_h = row_h.max(ch);
            sizes.push((cw, ch));
        }
        for (slot, &i) in pair.iter().enumerate() {
            let (cw, ch) = sizes[slot];
            let side = if i % 2 == 0 { -1.0 } else { 1.0 };
            let center = (rope_x(lw) + side * (cw / 2.0 + 9.0), y + row_h / 2.0);
            let rect = Rect::from_xywh(center.0 - cw / 2.0, center.1 - ch / 2.0, cw, ch);
            cards.push(Card {
                rect,
                center,
                angle: tilt(i) * 0.8,
                index: i,
            });
        }
        y += row_h + 22.0;
        index += 2;
    }
    Layout {
        cards,
        empty: (rope_x(lw), TOP_GAP + 34.0),
        rope_len,
    }
}

/// 统一大小的布局，保留给探针和测试用。
pub fn layout(lw: f32, lh: f32, count: usize, card_w: f32) -> Layout {
    layout_photos(lw, lh, &vec![false; count], card_w)
}

/// 命中判定：先把点转回卡片本地坐标，再比矩形。
pub fn hit(layout: &Layout, x: f32, y: f32) -> Option<usize> {
    layout.cards.iter().find_map(|card| {
        let angle = -card.angle.to_radians();
        let (w, h) = (card.rect.width(), card.rect.height());
        let side = if card.index % 2 == 0 { -1.0 } else { 1.0 };
        let pivot = (-side * w / 2.0, -h / 2.0);
        let (dx, dy) = (x - card.center.0 - pivot.0, y - card.center.1 - pivot.1);
        let lx = dx * angle.cos() - dy * angle.sin() + pivot.0;
        let ly = dx * angle.sin() + dy * angle.cos() + pivot.1;
        if lx.abs() <= w / 2.0 + 2.0 && ly.abs() <= h / 2.0 + 6.0 {
            Some(card.index)
        } else {
            None
        }
    })
}

/// 命中叉号：只在卡片悬停时才画，所以点它也必须落在悬停的那张上。
pub fn hit_close(layout: &Layout, x: f32, y: f32) -> Option<usize> {
    layout.cards.iter().find_map(|card| {
        let angle = -card.angle.to_radians();
        let (w, h) = (card.rect.width(), card.rect.height());
        let side = if card.index % 2 == 0 { -1.0 } else { 1.0 };
        let pivot = (-side * w / 2.0, -h / 2.0);
        let (dx, dy) = (x - card.center.0 - pivot.0, y - card.center.1 - pivot.1);
        let lx = dx * angle.cos() - dy * angle.sin() + pivot.0;
        let ly = dx * angle.sin() + dy * angle.cos() + pivot.1;
        let cxx = side * (w / 2.0 + CLOSE_GAP);
        let cyy = -h / 2.0 + CLOSE_R + 2.0;
        if (lx - cxx).hypot(ly - cyy) <= CLOSE_R + 3.0 {
            Some(card.index)
        } else {
            None
        }
    })
}

/// `draw_str` 的 y 是基线，直接给个方便点的封装。
fn text_at(canvas: &Canvas, text: &str, font: &skia_safe::Font, x: f32, y: f32, paint: &Paint) {
    canvas.draw_str(text, skia_safe::Point::new(x, y), font, paint);
}

fn skia_color(color: fraqon_ui::Color) -> Color {
    Color::from_argb(color.a, color.r, color.g, color.b)
}

/// 手账里的手写体：中文用楷体，找不到就退回界面字体。
fn hand_font(size: f32) -> Font {
    use std::sync::OnceLock;
    static TYPEFACE: OnceLock<Option<skia_safe::Typeface>> = OnceLock::new();
    let typeface = TYPEFACE.get_or_init(|| {
        let manager = FontMgr::new();
        ["Kaiti SC", "STKaiti", "KaiTi", "Bradley Hand"]
            .iter()
            .find_map(|name| manager.match_family_style(name, FontStyle::normal()))
    });
    match typeface {
        Some(typeface) => Font::new(typeface.clone(), size),
        None => ui_font(size, false),
    }
}

/// 和纸胶带：半透明色带 + 斜向白纹，贴在纸角上，像手账里随手撕的一段。
fn draw_tape(canvas: &Canvas, cx: f32, cy: f32, w: f32, h: f32, angle: f32, tint: Color) {
    canvas.save();
    canvas.translate((cx, cy));
    canvas.rotate(angle, None);
    let rect = Rect::from_xywh(-w / 2.0, -h / 2.0, w, h);
    let mut tape = Paint::default();
    tape.set_anti_alias(true);
    tape.set_color(tint);
    canvas.draw_rrect(RRect::new_rect_xy(rect, 1.0, 1.0), &tape);
    canvas.save();
    canvas.clip_rect(rect, ClipOp::Intersect, true);
    let mut stripe = Paint::default();
    stripe.set_anti_alias(true);
    stripe.set_color(Color::from_argb(52, 255, 255, 255));
    stripe.set_stroke_width(1.4);
    for i in -3..5 {
        let x = -w / 2.0 + i as f32 * 7.0;
        canvas.draw_line((x, -h), (x + h * 1.6, h), &stripe);
    }
    canvas.restore();
    canvas.restore();
}

/// 便签的撕纸轮廓：边缘带一点不规则起伏，不再是一张规整的矩形。
fn torn_paper(cw: f32, ch: f32, seed: f32) -> Path {
    let (left, top) = (-cw / 2.0, -ch / 2.0);
    let (right, bottom) = (cw / 2.0, ch / 2.0);
    let jitter = |i: i32| -> f32 {
        (((i as f32 * 12.9898 + seed * 78.233).sin() * 43_758.547).fract()).abs()
    };
    let steps = 9;
    let mut path = PathBuilder::new();
    path.move_to((left + 1.0, top + 1.2));
    for i in 0..=steps {
        let x = left + cw * i as f32 / steps as f32;
        let y = top + 0.6 + jitter(i) * 0.9;
        path.line_to((x, y));
    }
    for i in 0..=steps {
        let y = top + ch * i as f32 / steps as f32;
        let x = right - 0.6 - jitter(i + 40) * 0.8;
        path.line_to((x, y));
    }
    for i in (0..=steps).rev() {
        let x = left + cw * i as f32 / steps as f32;
        let y = bottom - 0.5 - jitter(i + 80) * 1.6;
        path.line_to((x, y));
    }
    for i in (0..=steps).rev() {
        let y = top + ch * i as f32 / steps as f32;
        let x = left + 0.6 + jitter(i + 120) * 1.0;
        path.line_to((x, y));
    }
    path.close();
    path.detach()
}

/// 木夹子：两片木头横跨纸边和绳线，中间一枚金属弹簧，绳从弹簧中心穿过。
/// 纯色平涂，不加投影。
fn draw_clip(canvas: &Canvas, pivot_x: f32, card_top: f32, dark: bool, rope: Color) {
    let (w, h) = (34.0, 10.0);
    let rect = Rect::from_xywh(pivot_x - w / 2.0, card_top - 4.0, w, h);
    // 木头的暖色：深色主题压暗，浅色主题保留木纹的浅棕。
    let mut body = Paint::default();
    body.set_anti_alias(true);
    body.set_color(if dark {
        Color::from_argb(235, 126, 100, 72)
    } else {
        Color::from_argb(240, 205, 168, 116)
    });
    canvas.draw_rrect(RRect::new_rect_xy(rect, 3.0, 3.0), &body);

    // 上下两片的接缝，以及两道浅木纹。
    let mut seam = Paint::default();
    seam.set_anti_alias(true);
    seam.set_color(if dark {
        Color::from_argb(120, 60, 46, 34)
    } else {
        Color::from_argb(110, 140, 104, 64)
    });
    seam.set_stroke_width(1.0);
    canvas.draw_line(
        (rect.left() + 2.0, rect.center_y()),
        (rect.right() - 2.0, rect.center_y()),
        &seam,
    );
    seam.set_stroke_width(0.7);
    seam.set_color(if dark {
        Color::from_argb(70, 230, 200, 160)
    } else {
        Color::from_argb(70, 255, 238, 205)
    });
    canvas.draw_line(
        (rect.left() + 3.0, rect.top() + 2.6),
        (rect.right() - 3.0, rect.top() + 2.6),
        &seam,
    );
    canvas.draw_line(
        (rect.left() + 3.0, rect.bottom() - 2.4),
        (rect.right() - 3.0, rect.bottom() - 2.4),
        &seam,
    );

    // 金属弹簧：夹子中线一枚圆环，绳从环里穿过去。
    let mut spring = Paint::default();
    spring.set_anti_alias(true);
    spring.set_color(if dark {
        Color::from_argb(240, 148, 150, 158)
    } else {
        Color::from_argb(240, 112, 114, 122)
    });
    canvas.draw_circle((pivot_x, rect.center_y()), 3.4, &spring);
    let mut hole = Paint::default();
    hole.set_anti_alias(true);
    hole.set_color(if dark {
        Color::from_argb(235, 62, 48, 36)
    } else {
        Color::from_argb(235, 158, 126, 84)
    });
    canvas.draw_circle((pivot_x, rect.center_y()), 1.8, &hole);
    let mut shine = Paint::default();
    shine.set_anti_alias(true);
    shine.set_color(Color::from_argb(95, 255, 255, 255));
    shine.set_stroke_width(1.0);
    canvas.draw_arc(
        Rect::from_xywh(pivot_x - 3.4, rect.center_y() - 3.4, 6.8, 6.8),
        205.0,
        130.0,
        false,
        &shine,
    );

    // 绳在夹子中线继续露出来，视觉上夹子贯穿了绳。
    let mut thread = Paint::default();
    thread.set_anti_alias(true);
    thread.set_color(rope);
    thread.set_stroke_width(2.4);
    canvas.draw_line(
        (pivot_x, rect.top() - 2.0),
        (pivot_x, rect.bottom() + 2.0),
        &thread,
    );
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
    let dark = scene.theme.surface.relative_luminance() < 0.5;
    canvas.scale((scale, scale));
    let (lw, lh) = (width as f32 / scale, height as f32 / scale);

    let photos: Vec<bool> = scene
        .items
        .iter()
        .map(|item| item.image.is_some())
        .collect();
    let layout = layout_photos(lw, lh, &photos, scene.card);
    let wind = scene.wind.unwrap_or(0.0);
    let accent = skia_color(scene.theme.accent);
    let ink = if dark {
        Color::from_argb(235, 235, 238, 242)
    } else {
        Color::from_argb(238, 42, 44, 50)
    };
    let muted = if dark {
        Color::from_argb(170, 170, 174, 182)
    } else {
        Color::from_argb(170, 108, 108, 114)
    };

    canvas.save();
    canvas.translate((0.0, scene.page_shift));

    // 一条从菜单栏垂到屏幕底部的棉线：主股 + 细高光，风一吹会在纵向缓慢摆动。
    let rope = |y: f32| rope_x(lw) + (y * 0.012 + wind * 0.8).sin() * 3.2;
    let mut pb = PathBuilder::new();
    pb.move_to((rope(0.0), 0.0));
    let mut y = 8.0;
    while y <= layout.rope_len {
        pb.line_to((rope(y), y));
        y += 12.0;
    }
    let path = pb.detach();
    let mut rope_paint = Paint::default();
    rope_paint.set_anti_alias(true);
    rope_paint.set_style(PaintStyle::Stroke);
    rope_paint.set_stroke_width(2.6);
    rope_paint.set_color(Color::from_argb(225, 42, 74, 186));
    canvas.draw_path(&path, &rope_paint);
    let mut rope_hi = Paint::default();
    rope_hi.set_anti_alias(true);
    rope_hi.set_style(PaintStyle::Stroke);
    rope_hi.set_stroke_width(0.8);
    rope_hi.set_color(Color::from_argb(110, 170, 196, 255));
    canvas.draw_path(&path, &rope_hi);

    if scene.items.is_empty() {
        let font = ui_font(12.0, false);
        let text = fraqon_i18n::t(fraqon_i18n::Key::ShelfEmpty);
        let w = font.measure_str(text, None).0;
        let mut p = Paint::default();
        p.set_anti_alias(true);
        p.set_color(muted);
        text_at(canvas, text, &font, (lw - w) / 2.0, layout.empty.1, &p);
    }

    for (item, card) in scene.items.iter().zip(layout.cards.iter()) {
        let hovered = scene.hover == Some(card.index);
        let side = if card.index % 2 == 0 { -1.0 } else { 1.0 };
        let cw = card.rect.width();
        let ch = card.rect.height();
        let save_before = canvas.save_count();
        canvas.save();
        let dangle = (wind * 0.6 + card.index as f32 * 0.4).sin() * 0.8;
        let mut drop = 0.0;
        if card.index == 0 {
            if let Some(t) = scene.drop {
                drop = t.clamp(0.0, 1.0).powi(2) * 90.0;
            }
        }
        canvas.translate((
            card.center.0 + (wind * 0.8).sin() * 1.4,
            card.center.1 + drop,
        ));
        canvas.rotate(
            card.angle + dangle,
            Some(skia_safe::Point::new(-side * cw / 2.0, -ch / 2.0)),
        );
        let rect = Rect::from_xywh(-cw / 2.0, -ch / 2.0, cw, ch);

        if let Some(image) = item.image {
            // 干净白卡：照片铺满，只留 2pt 白边，没有投影。
            let mut frame = Paint::default();
            frame.set_anti_alias(true);
            frame.set_color(if hovered {
                Color::WHITE
            } else {
                Color::from_argb(255, 253, 253, 251)
            });
            canvas.draw_rrect(RRect::new_rect_xy(rect, 4.0, 4.0), &frame);
            let inner = rect.with_inset((2.0, 2.0));
            let (iw, ih) = (image.width() as f32, image.height() as f32);
            if iw > 0.0 && ih > 0.0 {
                let fit = (inner.width() / iw).max(inner.height() / ih);
                let (tw, th) = (iw * fit, ih * fit);
                let tx = inner.left() + (inner.width() - tw) / 2.0;
                let ty = inner.top() + (inner.height() - th) / 2.0;
                canvas.save();
                canvas.clip_rrect(RRect::new_rect_xy(inner, 3.0, 3.0), ClipOp::Intersect, true);
                let mut img = Paint::default();
                img.set_anti_alias(true);
                img.set_alpha(255);
                canvas.draw_image_rect_with_sampling_options(
                    image,
                    None,
                    Rect::from_xywh(tx, ty, tw, th),
                    skia_safe::SamplingOptions::from(skia_safe::CubicResampler::catmull_rom()),
                    &img,
                );
                canvas.restore();
            }
            let mut rim = Paint::default();
            rim.set_anti_alias(true);
            rim.set_style(PaintStyle::Stroke);
            rim.set_stroke_width(0.7);
            rim.set_color(Color::from_argb(50, 42, 46, 56));
            canvas.draw_rrect(RRect::new_rect_xy(rect, 4.0, 4.0), &rim);
        } else if item.add {
            let mut sheet = Paint::default();
            sheet.set_anti_alias(true);
            sheet.set_color(Color::from_argb(
                if hovered { 232 } else { 206 },
                250,
                250,
                248,
            ));
            canvas.draw_rrect(RRect::new_rect_xy(rect, 4.0, 4.0), &sheet);
            let font = ui_font(20.0, true);
            let text = "＋";
            let w = font.measure_str(text, None).0;
            let mut p = Paint::default();
            p.set_anti_alias(true);
            p.set_color(accent);
            text_at(canvas, text, &font, -w / 2.0, 7.0, &p);
        } else {
            let (title, body_text) = if item.link {
                (
                    link_host(item.text).unwrap_or_else(|| "链接".to_string()),
                    link_path(item.text),
                )
            } else {
                split_title_body(item.text)
            };
            let mut sheet = Paint::default();
            sheet.set_anti_alias(true);
            sheet.set_color(if dark {
                Color::from_argb(240, 58, 57, 54)
            } else {
                Color::from_argb(238, 252, 251, 247)
            });
            canvas.draw_rrect(RRect::new_rect_xy(rect, 4.0, 4.0), &sheet);
            let pad = 9.0;
            let limit = cw - pad * 2.0;
            let title_font = ui_font(10.5, true);
            let body_font = ui_font(8.0, false);
            let mut tp = Paint::default();
            tp.set_anti_alias(true);
            tp.set_color(if item.link {
                Color::from_argb(230, accent.r(), accent.g(), accent.b())
            } else {
                ink
            });
            let shown = ellipsize(&title, &title_font, limit);
            text_at(
                canvas,
                &shown,
                &title_font,
                -cw / 2.0 + pad,
                -ch / 2.0 + 16.0,
                &tp,
            );
            let mut bp = Paint::default();
            bp.set_anti_alias(true);
            bp.set_color(muted);
            let body = ellipsize(&body_text.replace('\n', "  "), &body_font, limit);
            text_at(
                canvas,
                &body,
                &body_font,
                -cw / 2.0 + pad,
                -ch / 2.0 + 31.0,
                &bp,
            );
        }

        // 木夹：横跨绳和卡片内上角。两条夹腿咬着纸，绳从夹口穿过。
        let clip_x = -side * (cw / 2.0 - 10.0);
        let clip_top = -ch / 2.0 - 5.0;
        let mut clip = Paint::default();
        clip.set_anti_alias(true);
        clip.set_color(Color::from_argb(238, 184, 140, 92));
        canvas.draw_rrect(
            RRect::new_rect_xy(
                Rect::from_xywh(clip_x - 11.0, clip_top, 22.0, 5.0),
                2.0,
                2.0,
            ),
            &clip,
        );
        let mut leg = Paint::default();
        leg.set_anti_alias(true);
        leg.set_color(Color::from_argb(228, 164, 120, 74));
        canvas.draw_rrect(
            RRect::new_rect_xy(
                Rect::from_xywh(clip_x - 8.5, clip_top + 4.0, 4.0, 9.0),
                1.5,
                1.5,
            ),
            &leg,
        );
        canvas.draw_rrect(
            RRect::new_rect_xy(
                Rect::from_xywh(clip_x + 4.5, clip_top + 4.0, 4.0, 9.0),
                1.5,
                1.5,
            ),
            &leg,
        );
        let mut spring = Paint::default();
        spring.set_anti_alias(true);
        spring.set_stroke_width(1.0);
        spring.set_color(Color::from_argb(190, 92, 78, 66));
        canvas.draw_line(
            (clip_x - 5.0, clip_top + 5.5),
            (clip_x + 5.0, clip_top + 5.5),
            &spring,
        );

        // 日期放在卡片下方，小字，不抢图。
        let date = item
            .label
            .split(['・', '·'])
            .next()
            .unwrap_or(&item.label)
            .trim();
        let date_font = ui_font(7.5, false);
        let dw = date_font.measure_str(date, None).0;
        let mut dp = Paint::default();
        dp.set_anti_alias(true);
        dp.set_color(muted);
        text_at(canvas, date, &date_font, -dw / 2.0, ch / 2.0 + 12.0, &dp);

        if hovered {
            let cxx = side * (cw / 2.0 + CLOSE_GAP);
            let cyy = -ch / 2.0 + CLOSE_R + 2.0;
            let mut disc = Paint::default();
            disc.set_anti_alias(true);
            disc.set_color(Color::from_argb(200, 28, 28, 32));
            canvas.draw_circle((cxx, cyy), CLOSE_R, &disc);
            let mut cross = Paint::default();
            cross.set_anti_alias(true);
            cross.set_color(Color::from_argb(240, 255, 255, 255));
            cross.set_stroke_width(1.6);
            let d = 3.8;
            canvas.draw_line((cxx - d, cyy - d), (cxx + d, cyy + d), &cross);
            canvas.draw_line((cxx - d, cyy + d), (cxx + d, cyy - d), &cross);
        }
        canvas.restore_to_count(save_before);
    }

    // 页码三颗小点，放在绳子底端。
    if scene.pages > 1 {
        let y = lh - 24.0;
        for index in 0..scene.pages {
            let offset = (index as f32 - (scene.pages as f32 - 1.0) / 2.0) * 13.0;
            let mut dot = Paint::default();
            dot.set_anti_alias(true);
            if index == scene.page {
                dot.set_color(Color::from_argb(230, accent.r(), accent.g(), accent.b()));
                canvas.draw_circle((rope_x(lw) + offset, y), 3.6, &dot);
            } else {
                dot.set_color(Color::from_argb(110, 210, 218, 230));
                canvas.draw_circle((rope_x(lw) + offset, y), 2.2, &dot);
            }
        }
    }

    canvas.restore();

    if !scene.hint.is_empty() {
        let font = ui_font(11.0, false);
        let mut paint = Paint::default();
        paint.set_anti_alias(true);
        paint.set_color(Color::from_argb(
            200,
            if dark { 235 } else { 60 },
            if dark { 235 } else { 60 },
            if dark { 240 } else { 66 },
        ));
        text_at(canvas, scene.hint, &font, 14.0, lh - 10.0, &paint);
    }
}

/// 首行当标题，其余行当正文；首行前的空行跳过。
fn split_title_body(text: &str) -> (String, String) {
    let mut lines = text.lines();
    let mut title = String::new();
    for line in lines.by_ref() {
        let t = line.trim();
        if !t.is_empty() {
            title = t.to_string();
            break;
        }
    }
    let body = lines.collect::<Vec<_>>().join("\n");
    (title, body.trim_start_matches('\n').to_string())
}

/// 从网址里取主机名，`https://www.example.com/a` → `example.com`。
fn link_host(text: &str) -> Option<String> {
    let text = text.trim();
    let rest = if let Some(rest) = text.strip_prefix("https://") {
        rest
    } else if let Some(rest) = text.strip_prefix("http://") {
        rest
    } else if let Some(rest) = text.strip_prefix("mailto:") {
        rest
    } else {
        return None;
    };
    let host = rest.split(['/', '?', '#']).next().unwrap_or("").trim();
    if host.is_empty() {
        return None;
    }
    Some(host.strip_prefix("www.").unwrap_or(host).to_string())
}

/// 网址卡正文：去掉 scheme 和主机，只留路径 / 查询串。
fn link_path(text: &str) -> String {
    let text = text.trim();
    let rest = text
        .strip_prefix("https://")
        .or_else(|| text.strip_prefix("http://"))
        .unwrap_or(text);
    let Some((_, path)) = rest.split_once('/') else {
        return String::new();
    };
    path.to_string()
}

/// 单行标题放不下时用省略号收尾。
fn ellipsize(text: &str, font: &skia_safe::Font, limit: f32) -> String {
    if font.measure_str(text, None).0 <= limit {
        return text.to_string();
    }
    let mut chars: Vec<char> = text.chars().collect();
    while !chars.is_empty() {
        chars.pop();
        let probe = format!("{}…", chars.iter().collect::<String>());
        if font.measure_str(&probe, None).0 <= limit {
            return probe;
        }
    }
    "…".to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cards_fit_inside_the_strip() {
        let layout = layout(980.0, 300.0, 5, CARD_W);
        assert_eq!(layout.cards.len(), 5);
        for card in &layout.cards {
            assert!(card.rect.left() >= 0.0);
            assert!(card.rect.right() <= 980.0);
        }
    }

    #[test]
    fn close_button_hits_outside_each_card() {
        let layout = layout(980.0, 300.0, 4, CARD_W);
        for card in &layout.cards {
            let side = if card.index % 2 == 0 { -1.0 } else { 1.0 };
            let (w, h) = (card.rect.width(), card.rect.height());
            let pivot = (-side * w / 2.0, -h / 2.0);
            let local = (side * (w / 2.0 + CLOSE_GAP), -h / 2.0 + CLOSE_R + 2.0);
            let angle = card.angle.to_radians();
            let (rx, ry) = (local.0 - pivot.0, local.1 - pivot.1);
            let x = card.center.0 + pivot.0 + rx * angle.cos() - ry * angle.sin();
            let y = card.center.1 + pivot.1 + rx * angle.sin() + ry * angle.cos();
            assert_eq!(hit_close(&layout, x, y), Some(card.index));
        }
    }

    #[test]
    fn photo_cards_are_larger_than_notes() {
        let layout = layout_photos(980.0, 600.0, &[false, true, false, true], CARD_W);
        let note = layout.cards[0].rect;
        let photo = layout.cards[1].rect;
        assert!(photo.width() > note.width() + 20.0);
        assert!(photo.height() > note.height());
        // 一叠卡从顶上往下排，不能倒着长到导航栏里。
        assert!(
            layout
                .cards
                .windows(2)
                .all(|w| w[0].rect.top() <= w[1].rect.top())
        );
    }

    #[test]
    fn empty_strip_has_no_cards() {
        let layout = layout(980.0, 300.0, 0, CARD_W);
        assert!(layout.cards.is_empty());
    }

    #[test]
    fn hit_finds_the_card_under_the_pointer() {
        let layout = layout(980.0, 300.0, 4, CARD_W);
        for card in &layout.cards {
            assert_eq!(hit(&layout, card.center.0, card.center.1), Some(card.index));
            // 不能只在正中命中：卡片随风轻摆，光标稍微偏一点也得继续算悬停。
            assert_eq!(
                hit(&layout, card.center.0 + 2.0, card.center.1 - 2.0),
                Some(card.index)
            );
        }
        assert_eq!(hit(&layout, 0.0, 0.0), None);
    }

    #[test]
    fn note_title_is_first_nonempty_line() {
        assert_eq!(
            split_title_body("\n  设计评审  \n第一行正文\n第二行"),
            ("设计评审".into(), "第一行正文\n第二行".into())
        );
        assert_eq!(
            split_title_body("只有一行"),
            ("只有一行".into(), String::new())
        );
    }

    #[test]
    fn link_card_splits_domain_and_path() {
        assert_eq!(
            link_host("https://www.gitee.com/binsail/fraqon/releases"),
            Some("gitee.com".into())
        );
        assert_eq!(
            link_path("https://gitee.com/binsail/fraqon/releases"),
            "binsail/fraqon/releases"
        );
        assert_eq!(link_host("mailto:a@b.com"), Some("a@b.com".into()));
        assert_eq!(link_host("https://"), None);
    }
}
