//! 晾衣绳：从菜单栏下沿垂下来的一条手账棉线，最近截图和便签像拼贴一样夹在绳上。
//!
//! 透明底、没有面板矩形：一根带绞纹的靛蓝棉线、木夹子、拍立得相纸、撕边横线纸
//! 和和纸胶带；绳与纸片会随风持续轻摆，看起来像真的从导航栏挂下来的一页手账。

use fraqon_ui::Theme;
use skia_safe::{
    Canvas, ClipOp, Color, Font, FontMgr, FontStyle, Image, ImageInfo, Paint, Path, PathBuilder,
    RRect, Rect,
};

use crate::annotate::ui_font;

/// 第一张卡片离导航栏的距离，留出绳头。
const TOP_GAP: f32 = 58.0;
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
    /// 当前页（0 为最近一页）。
    pub page: usize,
    /// 总页数。
    pub pages: usize,
    /// 拖动 / 翻页时的纵向偏移（逻辑点）。
    pub page_shift: f32,
    /// 新截图捕获进度 0..1；`None` 表示静止。
    pub capture: Option<f32>,
}

/// 一张卡片落成的几何：中心、尺寸、倾角（度）和相框矩形。
#[derive(Clone, Copy, Debug)]
pub struct Card {
    pub rect: Rect,
    pub center: (f32, f32),
    pub angle: f32,
    pub index: usize,
    /// -1 挂在网左侧，+1 挂在网右侧；决定旋转支点和外侧关闭按钮的方向。
    pub side: f32,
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
    let count = photos.len().min(10);
    let rope_len = (lh - BOTTOM_GAP).max(1.0);
    if count == 0 {
        return Layout {
            cards: Vec::new(),
            empty: (rope_x(lw), TOP_GAP + 42.0),
            rope_len,
        };
    }
    let cx = rope_x(lw);
    let max_side = ((lw - 36.0) / 2.0).max(70.0);
    // 四圈从内到外：1 + 2 + 3 + 4 = 10 个挂点，越往外代表越旧。
    const SLOTS: [(usize, f32); 10] = [
        (0, 0.0),
        (1, -15.0),
        (1, 15.0),
        (2, -20.0),
        (2, 0.0),
        (2, 20.0),
        (3, -22.0),
        (3, -7.5),
        (3, 7.5),
        (3, 22.0),
    ];
    const PHOTO_SCALE: [f32; 4] = [1.10, 0.88, 0.73, 0.60];
    const NOTE_SCALE: [f32; 4] = [0.55, 0.50, 0.45, 0.40];
    let mut cards = Vec::with_capacity(count);
    for (index, &photo) in photos.iter().take(count).enumerate() {
        let (ring, degrees) = SLOTS[index];
        let radius = ring_radius(ring, lh);
        let angle = degrees.to_radians();
        let scale = if photo {
            PHOTO_SCALE[ring]
        } else {
            NOTE_SCALE[ring]
        };
        let cw = (card_w * scale).clamp(72.0, max_side);
        let ch = cw * (CARD_H / CARD_W);
        let side = if degrees < 0.0 { -1.0 } else { 1.0 };
        let center = (cx + angle.sin() * radius, angle.cos() * radius);
        // 卡片只轻微倾斜，不跟着主丝大角度旋转，保证截图里的字还能读。
        let tilt = degrees * 0.16 + if index % 2 == 0 { -1.2 } else { 1.2 };
        let rect = Rect::from_xywh(center.0 - cw / 2.0, center.1 - ch / 2.0, cw, ch);
        cards.push(Card {
            rect,
            center,
            angle: tilt,
            index,
            side,
        });
    }
    Layout {
        cards,
        empty: (cx, TOP_GAP + 42.0),
        rope_len,
    }
}

/// 蛛网四圈的半径。窗口高度变化时等比缩放，保持圈与圈之间的节奏。
pub fn ring_radius(ring: usize, lh: f32) -> f32 {
    const BASE: [f32; 4] = [205.0, 385.0, 555.0, 700.0];
    (BASE[ring.min(3)] * (lh / 942.0).clamp(0.55, 1.25)).max(70.0)
}

/// 七根主丝的张角（度），从最左到最右。
pub const WEB_SPOKES: [f32; 7] = [-22.0, -15.0, -7.5, 0.0, 7.5, 15.0, 22.0];

pub fn layout(lw: f32, lh: f32, count: usize, card_w: f32) -> Layout {
    layout_photos(lw, lh, &vec![false; count], card_w)
}

/// 命中判定：先把点转回卡片本地坐标，再比矩形。
pub fn hit(layout: &Layout, x: f32, y: f32) -> Option<usize> {
    layout.cards.iter().find_map(|card| {
        let angle = -card.angle.to_radians();
        let (w, h) = (card.rect.width(), card.rect.height());
        let side = card.side;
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
        let side = card.side;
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

/// 蛛丝缠角：上方两根丝向网心收拢，下方两根丝轻轻拉住纸角。
/// 只画在卡片外侧，不跨过截图内容。
fn draw_wraps(canvas: &Canvas, cw: f32, ch: f32, pivot_x: f32, thread: Color, reveal: f32) {
    if reveal <= 0.0 {
        return;
    }
    let mut silk = Paint::default();
    silk.set_anti_alias(true);
    silk.set_color(Color::from_argb(150, thread.r(), thread.g(), thread.b()));
    silk.set_stroke_width(0.9);
    let anchor = (pivot_x * 0.4, -ch / 2.0 - 17.0);
    for (x, y) in [(-cw / 2.0, -ch / 2.0), (cw / 2.0, -ch / 2.0)] {
        canvas.draw_line((x, y), anchor, &silk);
    }
    for (x, y, dx, dy) in [
        (-cw / 2.0, ch / 2.0, -6.0, 9.0),
        (cw / 2.0, ch / 2.0, 6.0, 9.0),
    ] {
        canvas.draw_line((x, y), (x + dx, y + dy), &silk);
    }
    let mut dew = Paint::default();
    dew.set_anti_alias(true);
    dew.set_color(Color::from_argb(180, 235, 242, 248));
    canvas.draw_circle(anchor, 1.2, &dew);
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
    let lw = width as f32 / scale;
    let lh = height as f32 / scale;

    let photos: Vec<bool> = scene
        .items
        .iter()
        .map(|item| item.image.is_some())
        .collect();
    let layout = layout_photos(lw, lh, &photos, scene.card);
    // 风：绳头钉在菜单栏下沿，越往下摆幅越大；前 0.8 秒渐入，避免一出现就跳。
    let wind = scene.wind.unwrap_or(0.0);
    let ramp = if scene.wind.is_some() {
        (wind / 0.8).min(1.0)
    } else {
        1.0
    };
    let drift = if scene.wind.is_some() {
        (wind * 0.9).sin() * 13.0 * ramp
    } else {
        0.0
    };
    // 阵风：低频起伏（0.27 / 0.11 两个周期叠加），让绳尾一会儿甩出去、一会儿荡回来。
    let gust = ((wind * 0.27).sin() * 0.6 + (wind * 0.11 + 1.7).sin() * 0.4).clamp(-1.0, 1.0);
    let gusty = 1.0 + gust * 0.5;
    let rope_len = layout.rope_len;
    // 同一条绳上的点共用一套位移：t=0 固定在导航栏，t=1 是绳尾。
    let sway_at = |y: f32| -> f32 {
        if scene.wind.is_none() {
            return 0.0;
        }
        let t = (y / rope_len.max(1.0)).clamp(0.0, 1.0);
        let lever = t.powf(1.55);
        let travel = (wind * 1.25 - t * 4.2).sin() * 6.0 * lever;
        (drift + travel) * lever
    };
    // 每张卡各有自己的周期、相位和幅度：纸片不会被同一阵风吹成一个整体。
    let card_swing = |index: usize| -> (f32, f32) {
        if scene.wind.is_none() {
            return (0.0, 0.0);
        }
        let seed = index as f32;
        let freq = 0.45 + ((seed * 12.9898).sin().abs()) * 0.4;
        let phase = (seed * 78.233).sin() * 2.4 + 1.9;
        let amp = 0.55 + ((seed * 37.719).sin().abs()) * 0.75;
        let base =
            (wind * freq + phase).sin() * 0.8 + (wind * freq * 2.13 + phase * 1.7).sin() * 0.18;
        let extra = gust * 0.3 * (seed * 5.13 + 0.7).sin();
        let swing = (base + extra) * amp * gusty;
        (swing * 1.8, swing * 0.85)
    };
    // 绳子是一条从菜单栏垂下来的细线，带一点投影。
    let rope: Vec<(f32, f32)> = (0..=80)
        .map(|i| {
            let t = i as f32 / 80.0;
            let y = rope_len * t;
            (rope_x(lw) + sway_at(y), y)
        })
        .collect();
    let draw = |canvas: &Canvas, paint: &Paint| {
        for pair in rope.windows(2) {
            canvas.draw_line(pair[0], pair[1], paint);
        }
    };

    // 写实蛛丝：主线银白偏冷，深色主题下略提亮；所有线只用透明度，不加投影。
    let silk = if dark {
        Color::from_argb(150, 228, 236, 242)
    } else {
        Color::from_argb(135, 92, 96, 104)
    };
    let hub = (rope_x(lw), 1.5);
    let web_len = (lh - 18.0).max(200.0);
    let mut line = Paint::default();
    line.set_anti_alias(true);
    line.set_color(silk);
    line.set_stroke_width(0.9);

    // 七根主丝：从托盘图标下方放射出去，带一点风造成的横向偏移。
    for degrees in WEB_SPOKES {
        let angle = degrees.to_radians();
        let mut prev = hub;
        for step in 1..=14 {
            let t = step as f32 / 14.0;
            let y = web_len * t;
            let x = hub.0 + angle.sin() * web_len * t + sway_at(y) * t.powf(1.2);
            let point = (x, y);
            canvas.draw_line(prev, point, &line);
            prev = point;
        }
    }

    // 四圈环丝：每圈是一段微微内凹的弧，节点挂露珠。
    let mut dew = Paint::default();
    dew.set_anti_alias(true);
    dew.set_color(Color::from_argb(180, 235, 242, 248));
    for ring in 0..4 {
        let mut radius = ring_radius(ring, lh);
        if let Some(t) = scene.capture.filter(|_| scene.page == 0) {
            // 新图落下时整张网从中心弹一下，越外圈越晚、越轻。
            radius +=
                (t * 18.0 - ring as f32 * 2.2).sin() * 5.5 * (1.0 - t) * (ring as f32 * 0.25 + 1.0);
        }
        let mut points = Vec::with_capacity(25);
        for step in 0..=24 {
            let degrees = -22.0 + 44.0 * step as f32 / 24.0;
            let angle = degrees.to_radians();
            let y = radius * angle.cos();
            // 环丝不是正圆：中间略向下坠，像真实蛛网受重力。
            let sag = 6.0 * (1.0 - (degrees.abs() / 22.0)).max(0.0);
            let x = hub.0 + angle.sin() * radius + sway_at(y);
            points.push((x, y + sag));
        }
        for pair in points.windows(2) {
            canvas.draw_line(pair[0], pair[1], &line);
        }
        // 主丝与环丝的交点各挂一颗小露珠。
        for degrees in WEB_SPOKES {
            let angle = degrees.to_radians();
            let y = radius * angle.cos();
            let sag = 6.0 * (1.0 - (degrees.abs() / 22.0)).max(0.0);
            let x = hub.0 + angle.sin() * radius + sway_at(y);
            canvas.draw_circle((x, y + sag), 1.25, &dew);
        }
    }

    // 几根断丝：只做少量不对称，避免整张网像 CAD 画的。
    let mut broken = Paint::default();
    broken.set_anti_alias(true);
    broken.set_color(Color::from_argb(70, silk.r(), silk.g(), silk.b()));
    broken.set_stroke_width(0.7);
    for (ring, a0, a1) in [
        (1usize, 4.0f32, 10.0f32),
        (2, -18.0, -12.0),
        (3, 12.0, 19.0),
    ] {
        let r = ring_radius(ring, lh) * 0.98;
        let p0 = (hub.0 + a0.to_radians().sin() * r, a0.to_radians().cos() * r);
        let p1 = (
            hub.0 + a1.to_radians().sin() * (r + 24.0),
            a1.to_radians().cos() * (r + 24.0),
        );
        canvas.draw_line(p0, p1, &broken);
    }

    // 绳头：托盘图标下沿的一枚丝结。
    let mut knot = Paint::default();
    knot.set_anti_alias(true);
    knot.set_color(silk);
    canvas.draw_circle((hub.0, 3.0), 3.2, &knot);
    let mut knot_light = Paint::default();
    knot_light.set_anti_alias(true);
    knot_light.set_color(Color::from_argb(110, 255, 255, 255));
    knot_light.set_stroke_width(1.0);
    canvas.draw_arc(
        Rect::from_xywh(hub.0 - 3.2, -0.2, 6.4, 6.4),
        200.0,
        140.0,
        false,
        &knot_light,
    );

    if scene.items.is_empty() {
        let mut paint = Paint::default();
        paint.set_anti_alias(true);
        paint.set_color(skia_color(scene.theme.text_secondary));
        let font = ui_font(13.0, false);
        let text = fraqon_i18n::t(fraqon_i18n::Key::ShelfEmpty);
        let w = font.measure_str(text, None).0;
        text_at(canvas, text, &font, (lw - w) / 2.0, layout.empty.1, &paint);
        return;
    }

    for (item, card) in scene.items.iter().zip(layout.cards.iter()) {
        let hovered = scene.hover == Some(card.index);
        let cw = card.rect.width();
        let ch = card.rect.height();
        canvas.save();
        // 悬停只改投影和叉号，不动位置：照片永远沿着绳左右慢慢摇，不会上下跳。
        let (dx, dangle) = card_swing(card.index);
        // 被挤掉的第一张：绕夹子往下翻，边掉边淡出。
        let drop = if card.index == 0 {
            scene.drop.map(|t| t.clamp(0.0, 1.0))
        } else {
            None
        };
        if let Some(t) = drop {
            // 整张卡一起淡出：后面的绘制全落在这一层里。
            canvas.save_layer_alpha(None, ((1.0 - t) * 255.0) as u32);
        }
        // 卡片夹在绳的一侧：绕靠绳那个上角摆动，绳头才不会被甩脱。
        let rope_dx = sway_at(card.rect.top());
        let side = card.side;
        let pivot_x = -side * cw / 2.0;
        let pivot_y = -ch / 2.0;
        if let Some(t) = drop {
            canvas.translate((0.0, t * t * 260.0));
        }
        let birth = if scene.page == 0 && card.index == 0 {
            scene.capture
        } else {
            None
        };
        if let Some(t) = birth {
            // 新图从图标下沿落到自己的挂点，带一点回弹。
            let fall = (1.0 - t).powi(2) * 150.0;
            canvas.translate((0.0, -fall));
        }
        canvas.translate((
            card.center.0 + rope_dx + dx,
            card.center.1 + scene.page_shift,
        ));
        // 绕夹子摆动：夹子钉在绳上，照片像钟摆一样在下面左右摇。
        canvas.rotate(
            card.angle + dangle + drop.map_or(0.0, |t| t * 24.0),
            Some(skia_safe::Point::new(pivot_x, pivot_y)),
        );
        let rect = Rect::from_xywh(-cw / 2.0, -ch / 2.0, cw, ch);

        if let Some(image) = item.image {
            // 拍立得：奶白相纸、厚白边，底部留一条手写日期条。
            let mut frame = Paint::default();
            frame.set_anti_alias(true);
            frame.set_color(if hovered {
                Color::WHITE
            } else {
                Color::from_argb(248, 253, 251, 244)
            });
            canvas.draw_rrect(RRect::new_rect_xy(rect, 1.6, 1.6), &frame);

            let pad = 6.0;
            let caption_h = 18.0;
            let inner = Rect::from_xywh(
                rect.left() + pad,
                rect.top() + pad,
                cw - pad * 2.0,
                ch - pad - caption_h,
            );
            let (iw, ih) = (image.width() as f32, image.height() as f32);
            if iw > 0.0 && ih > 0.0 {
                let fit = (inner.width() / iw).max(inner.height() / ih);
                let (tw, th) = (iw * fit, ih * fit);
                let tx = inner.left() + (inner.width() - tw) / 2.0;
                let ty = inner.top() + (inner.height() - th) / 2.0;
                canvas.save();
                canvas.clip_rect(inner, ClipOp::Intersect, true);
                canvas.draw_image_rect_with_sampling_options(
                    image,
                    None,
                    Rect::from_xywh(tx, ty, tw, th),
                    skia_safe::SamplingOptions::from(skia_safe::CubicResampler::catmull_rom()),
                    &Paint::default(),
                );
                canvas.restore();
            }

            // 相纸内侧一圈极浅的压边，给白边一点层次，不用投影。
            let mut edge = Paint::default();
            edge.set_anti_alias(true);
            edge.set_color(Color::from_argb(120, 222, 216, 202));
            edge.set_stroke_width(0.8);
            canvas.draw_rect(inner, &edge);

            // 底边的手写日期：只取「几分钟前」这一段，像在照片下面记了一笔。
            let date = item
                .label
                .split(['・', '·'])
                .next()
                .unwrap_or(&item.label)
                .trim();
            let cap_font = hand_font(8.8);
            let mut cap_ink = Paint::default();
            cap_ink.set_anti_alias(true);
            cap_ink.set_color(if dark {
                Color::from_argb(210, 188, 192, 204)
            } else {
                Color::from_argb(215, 92, 88, 80)
            });
            let mut cap: Vec<char> = date.chars().collect();
            while cap.len() > 1
                && cap_font
                    .measure_str(&cap.iter().collect::<String>(), None)
                    .0
                    > cw - pad * 2.0
            {
                cap.pop();
            }
            text_at(
                canvas,
                &cap.iter().collect::<String>(),
                &cap_font,
                rect.left() + pad + 1.0,
                rect.bottom() - 5.6,
                &cap_ink,
            );
            // 右下角一枚小十字，像手账里盖的日期戳。
            let stamp_x = rect.right() - pad - 4.0;
            let stamp_y = rect.bottom() - 9.2;
            cap_ink.set_stroke_width(0.9);
            canvas.draw_line((stamp_x - 2.0, stamp_y), (stamp_x + 2.0, stamp_y), &cap_ink);
            canvas.draw_line((stamp_x, stamp_y - 2.0), (stamp_x, stamp_y + 2.0), &cap_ink);

            draw_wraps(
                canvas,
                cw,
                ch,
                pivot_x,
                silk,
                birth.map_or(1.0, |t| ((t - 0.25) / 0.35).clamp(0.0, 1.0)),
            );
        } else if item.add {
            // 「＋」卡：一张半透明撕纸，中间手写一个大加号，点它新建便签。
            let paper = torn_paper(cw, ch, card.index as f32 + 7.0);
            let accent = skia_color(scene.theme.accent);
            let mut fill = Paint::default();
            fill.set_anti_alias(true);
            fill.set_color(Color::from_argb(
                if hovered { 130 } else { 78 },
                accent.r(),
                accent.g(),
                accent.b(),
            ));
            canvas.draw_path(&paper, &fill);
            let mut edge = Paint::default();
            edge.set_anti_alias(true);
            edge.set_color(Color::from_argb(
                if hovered { 170 } else { 110 },
                accent.r(),
                accent.g(),
                accent.b(),
            ));
            edge.set_style(skia_safe::PaintStyle::Stroke);
            edge.set_stroke_width(1.1);
            canvas.draw_path(&paper, &edge);
            let plus = hand_font(25.0);
            let mut ink = Paint::default();
            ink.set_anti_alias(true);
            ink.set_color(Color::from_argb(220, accent.r(), accent.g(), accent.b()));
            let w = plus.measure_str("+", None).0;
            text_at(canvas, "+", &plus, -w / 2.0, 8.0, &ink);
            draw_tape(
                canvas,
                side * (cw / 2.0 - 20.0),
                rect.top() + 4.0,
                26.0,
                8.0,
                -side * 12.0,
                Color::from_argb(150, 255, 226, 140),
            );
            draw_wraps(
                canvas,
                cw,
                ch,
                pivot_x,
                silk,
                birth.map_or(1.0, |t| ((t - 0.25) / 0.35).clamp(0.0, 1.0)),
            );
        } else {
            // 便签：撕边纸、横线、页边红线，再压一段和纸胶带，像从手账本上撕下来的一页。
            let paper = torn_paper(cw, ch, card.index as f32);
            let mut sheet = Paint::default();
            sheet.set_anti_alias(true);
            let base = if dark {
                Color::from_argb(255, 58, 56, 52)
            } else {
                Color::from_argb(255, 255, 247, 224)
            };
            sheet.set_color(if hovered {
                if dark {
                    Color::from_argb(255, 68, 66, 60)
                } else {
                    Color::from_argb(255, 255, 250, 233)
                }
            } else {
                base
            });
            canvas.draw_path(&paper, &sheet);

            // 手账横线：极浅，不抢正文。
            let mut rule = Paint::default();
            rule.set_anti_alias(true);
            rule.set_color(if dark {
                Color::from_argb(38, 220, 216, 206)
            } else {
                Color::from_argb(34, 176, 158, 120)
            });
            rule.set_stroke_width(0.8);
            let mut y = rect.top() + 32.0;
            while y < rect.bottom() - 8.0 {
                canvas.draw_line((rect.left() + 9.0, y), (rect.right() - 9.0, y), &rule);
                y += 13.0;
            }
            // 页边红线。
            let mut margin = Paint::default();
            margin.set_anti_alias(true);
            margin.set_color(if dark {
                Color::from_argb(95, 226, 136, 132)
            } else {
                Color::from_argb(105, 226, 118, 116)
            });
            margin.set_stroke_width(0.9);
            canvas.draw_line(
                (rect.left() + 8.0, rect.top() + 6.0),
                (rect.left() + 8.0, rect.bottom() - 6.0),
                &margin,
            );

            // 和纸胶带贴在远离绳子的那个上角。
            let tints = [
                Color::from_argb(155, 255, 224, 138),
                Color::from_argb(150, 150, 200, 236),
                Color::from_argb(150, 242, 168, 176),
            ];
            draw_tape(
                canvas,
                side * (cw / 2.0 - 22.0),
                rect.top() + 4.0,
                30.0,
                8.5,
                -side * 13.0,
                tints[card.index % tints.len()],
            );

            // 夹子同款，压住纸边和绳线。
            draw_wraps(
                canvas,
                cw,
                ch,
                pivot_x,
                silk,
                birth.map_or(1.0, |t| ((t - 0.25) / 0.35).clamp(0.0, 1.0)),
            );

            // 笔记卡：首行做标题，后面的内容才是正文；网址卡把域名当标题，
            // 路径 / 查询串放在下面。这样一叠卡里不用逐行读也能分清主题。
            let (title, body_text) = if item.link {
                let title = link_host(item.text).unwrap_or_else(|| "链接".to_string());
                let body_text = link_path(item.text);
                (title, body_text)
            } else {
                split_title_body(item.text)
            };
            let pad = 11.0;
            let left = rect.left() + pad + if item.link { 3.0 } else { 0.0 };
            let limit = cw - pad * 2.0 - if item.link { 3.0 } else { 0.0 };
            let top = rect.top() + pad;
            let bottom = rect.bottom() - 15.0;
            let title_font = hand_font(if cw < 108.0 { 12.0 } else { 13.5 });
            let body_font = ui_font(9.5, false);
            let mut ink = Paint::default();
            ink.set_anti_alias(true);
            ink.set_color(if dark {
                Color::from_argb(235, 233, 234, 238)
            } else {
                Color::from_argb(240, 44, 46, 52)
            });
            let mut muted = Paint::default();
            muted.set_anti_alias(true);
            muted.set_color(if dark {
                Color::from_argb(190, 186, 188, 196)
            } else {
                Color::from_argb(190, 92, 94, 102)
            });
            let title_color = if item.link {
                let mut accent = Paint::default();
                accent.set_anti_alias(true);
                accent.set_color(skia_color(scene.theme.accent));
                accent
            } else {
                ink.clone()
            };
            if !title.is_empty() {
                let shown = ellipsize(&title, &title_font, limit);
                text_at(canvas, &shown, &title_font, left, top + 14.0, &title_color);
            }
            let body_top = top + 30.0;
            let line_h = 13.0;
            let max_lines = (((bottom - body_top) / line_h).floor() as usize).max(1);
            let mut lines: Vec<String> = Vec::new();
            let mut current = String::new();
            let mut clipped = false;
            'wrap: for ch in body_text.chars() {
                if ch == '\n' {
                    lines.push(std::mem::take(&mut current));
                    if lines.len() >= max_lines {
                        clipped = true;
                        break 'wrap;
                    }
                    continue;
                }
                let mut probe = current.clone();
                probe.push(ch);
                if body_font.measure_str(&probe, None).0 > limit && !current.is_empty() {
                    lines.push(std::mem::take(&mut current));
                    if lines.len() >= max_lines {
                        clipped = true;
                        break 'wrap;
                    }
                }
                current.push(ch);
            }
            if !current.is_empty() && lines.len() < max_lines {
                lines.push(current);
            }
            if clipped {
                if let Some(last) = lines.last_mut() {
                    *last = ellipsize(last, &body_font, limit);
                }
            }
            for (row, text) in lines.iter().enumerate() {
                if text.is_empty() {
                    continue;
                }
                text_at(
                    canvas,
                    text,
                    &body_font,
                    left,
                    body_top + line_h * (row as f32 + 1.0) - 3.0,
                    &muted,
                );
            }
        }

        if item.image.is_none() {
            // 标签：便签底下单独一行小字，悬停时换成强调色；照片的日期已经写进相纸底边。
            let mut label = Paint::default();
            label.set_anti_alias(true);
            label.set_color(if hovered {
                skia_color(scene.theme.accent)
            } else {
                skia_color(scene.theme.text_secondary)
            });
            let font = hand_font(10.0);
            // 卡片窄的时候标签必须截断，宁可省略也不能彼此叠在一起。
            // 逐字缩短；省略号只在最后拼一次，别每轮都拼回去原地打转。
            let mut chars: Vec<char> = item.label.chars().collect();
            let limit = cw - 6.0;
            while chars.len() > 1
                && font
                    .measure_str(&format!("{}…", chars.iter().collect::<String>()), None)
                    .0
                    > limit
            {
                chars.pop();
            }
            let shown = if chars.len() < item.label.chars().count() {
                format!("{}…", chars.into_iter().collect::<String>().trim_end())
            } else {
                item.label.clone()
            };
            let tw = font.measure_str(&shown, None).0;
            text_at(canvas, &shown, &font, -tw / 2.0, ch / 2.0 + 16.0, &label);
        }

        // 悬停时左上角冒出叉号：删掉这张、绳上重排。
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
            cross.set_stroke_width(1.8);
            let d = 4.0;
            canvas.draw_line((cxx - d, cyy - d), (cxx + d, cyy + d), &cross);
            canvas.draw_line((cxx - d, cyy + d), (cxx + d, cyy - d), &cross);
        }
        canvas.restore();
    }

    // 页码：网底三颗露珠，当前页更亮；上方左侧标出这一页的时间层。
    if scene.pages > 1 {
        let accent = skia_color(scene.theme.accent);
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
        // 左侧一条很淡的时间刻度：四圈分别对应今天 / 昨天 / 本周 / 更早。
        let mut paint = Paint::default();
        paint.set_anti_alias(true);
        paint.set_color(Color::from_argb(76, 205, 214, 228));
        let font = hand_font(10.0);
        let labels = ["今天", "昨天", "本周", "更早"];
        for (ring, label) in labels.iter().enumerate() {
            let y = hub.1 + ring_radius(ring, lh) * 0.76;
            text_at(canvas, label, &font, 12.0, y, &paint);
        }
    }

    // 提示只占左上一小块，不铺满整条。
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
            let side = card.side;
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
