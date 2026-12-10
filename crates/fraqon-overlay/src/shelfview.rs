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
    const NOTE_SCALE: [f32; 4] = [0.48, 0.42, 0.36, 0.32];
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

/// 装饰环：真实蛛网不会只有四条承重环，中间还夹着更密的丝圈。
fn web_ring_radius(ring: usize, lh: f32) -> f32 {
    const BASE: [f32; 9] = [64.0, 120.0, 185.0, 255.0, 330.0, 410.0, 490.0, 575.0, 660.0];
    (BASE[ring.min(8)] * (lh / 942.0).clamp(0.55, 1.25)).max(36.0)
}

/// 九根主丝的张角（度），从最左到最右；比原来更密，接近真实圆网的丝距。
pub const WEB_SPOKES: [f32; 0] = [];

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
    silk.set_stroke_width(0.7);
    let anchor = (pivot_x * 0.4, -ch / 2.0 - 30.0);
    for (x, y) in [(-cw / 2.0, -ch / 2.0), (cw / 2.0, -ch / 2.0)] {
        canvas.draw_line((x, y), anchor, &silk);
        canvas.draw_line(
            (x, y),
            (x + if x < 0.0 { -16.0 } else { 16.0 }, y - 12.0),
            &silk,
        );
    }
    for (x, y, dx, dy) in [
        (-cw / 2.0, ch / 2.0, -14.0, 16.0),
        (cw / 2.0, ch / 2.0, 14.0, 16.0),
    ] {
        canvas.draw_line((x, y), (x + dx, y + dy), &silk);
        canvas.draw_line((x, y), (x + dx * 0.55, y + dy * 2.1), &silk);
    }
    let mut dew = Paint::default();
    dew.set_anti_alias(true);
    dew.set_color(Color::from_argb(180, 235, 242, 248));
    canvas.draw_circle(anchor, 1.2, &dew);
}

/// 真实蛛网素材：一次性解码，作为整张网的质感底。矢量丝只留很淡的一层，
/// 负责风动、捕获时的几何变化，不再靠圆圈线框撑“真实感”。
fn web_texture() -> Option<&'static skia_safe::Image> {
    static TEXTURE: std::sync::OnceLock<Option<skia_safe::Image>> = std::sync::OnceLock::new();
    TEXTURE
        .get_or_init(|| {
            skia_safe::Image::from_encoded(skia_safe::Data::new_copy(include_bytes!(
                "../assets/spiderweb.png"
            )))
        })
        .as_ref()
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

    // 写实蛛丝：白亮丝芯 + 一圈很薄的冷灰底，浅色桌面上也能看清。
    let silk = if dark {
        Color::from_argb(190, 236, 242, 248)
    } else {
        Color::from_argb(130, 74, 80, 90)
    };
    let core = if dark {
        Color::from_argb(70, 250, 252, 255)
    } else {
        Color::from_argb(52, 252, 253, 255)
    };
    let halo = if dark {
        Color::from_argb(44, 0, 0, 0)
    } else {
        Color::from_argb(72, 36, 42, 52)
    };
    let hub = (rope_x(lw), 1.5);
    let web_len = (lh - 18.0).max(200.0);

    // 真实蛛网铺底：素材中心对准托盘图标，整张网随一阵风轻轻偏移。
    if let Some(texture) = web_texture() {
        let tw = lw * 1.20;
        let th = tw * 1400.0 / 933.0;
        let left = hub.0 - tw / 2.0 + (wind * 0.55).sin() * 2.0;
        let top = 26.0 - th * 0.31;
        let mut paint = Paint::default();
        paint.set_anti_alias(true);
        // 白底素材用正片叠底：白色完全让位，只留下深灰丝线，整窗仍然透明。
        paint.set_blend_mode(skia_safe::BlendMode::Multiply);
        paint.set_alpha(165);
        canvas.draw_image_rect_with_sampling_options(
            texture,
            None,
            Rect::from_xywh(left, top, tw, th),
            skia_safe::SamplingOptions::from(skia_safe::CubicResampler::catmull_rom()),
            &paint,
        );
    }

    let mut under = Paint::default();
    under.set_anti_alias(true);
    under.set_color(halo);
    under.set_stroke_width(2.6);
    let mut light = Paint::default();
    light.set_anti_alias(true);
    light.set_color(core);
    light.set_stroke_width(1.05);

    let draw_web_line = |a: (f32, f32), b: (f32, f32)| {
        if !dark {
            canvas.draw_line(a, b, &under);
        }
        canvas.draw_line(a, b, &light);
    };

    // 九根主丝：从托盘图标下方放射出去，带一点风造成的横向偏移。
    for degrees in WEB_SPOKES {
        let angle = degrees.to_radians();
        let mut prev = hub;
        for step in 1..=18 {
            let t = step as f32 / 18.0;
            let y = web_len * t;
            let x = hub.0 + angle.sin() * web_len * t + sway_at(y) * t.powf(1.2);
            let point = (x, y);
            draw_web_line(prev, point);
            prev = point;
        }
    }

    // 七圈环丝：中间密、外圈疏，像真实圆网；节点挂露珠。
    for ring in 0..9 {
        let mut radius = web_ring_radius(ring, lh);
        if let Some(t) = scene.capture.filter(|_| scene.page == 0) {
            // 新图落下时整张网从中心弹一下，越外圈越晚、越轻。
            radius +=
                (t * 22.0 - ring as f32 * 2.0).sin() * 6.0 * (1.0 - t) * (ring as f32 * 0.2 + 1.0);
        }
        let mut points = Vec::with_capacity(31);
        for step in 0..=30 {
            let degrees = -22.0 + 44.0 * step as f32 / 30.0;
            let angle = degrees.to_radians();
            let y = radius * angle.cos();
            // 环丝受重力向下坠：越靠中间下坠越明显。
            let sag = 14.0 * (1.0 - (degrees.abs() / 22.0)).max(0.0);
            let x = hub.0 + angle.sin() * radius + sway_at(y);
            points.push((x, y + sag));
        }
        for pair in points.windows(2) {
            draw_web_line(pair[0], pair[1]);
        }
    }

    // 露珠：环丝交点 + 主丝上的挂珠，大小有变化，才不像规则点阵。
    let mut bead_rim = Paint::default();
    bead_rim.set_anti_alias(true);
    bead_rim.set_color(Color::from_argb(if dark { 55 } else { 72 }, 38, 44, 54));
    let mut bead = Paint::default();
    bead.set_anti_alias(true);
    bead.set_color(Color::from_argb(242, 246, 248, 252));
    let mut glint = Paint::default();
    glint.set_anti_alias(true);
    glint.set_color(Color::from_argb(210, 255, 255, 255));
    for (ring, _) in (0..9).enumerate() {
        let radius = web_ring_radius(ring, lh);
        for (idx, degrees) in WEB_SPOKES.iter().enumerate() {
            let angle = degrees.to_radians();
            let y = radius * angle.cos();
            let sag = 14.0 * (1.0 - (degrees.abs() / 22.0)).max(0.0);
            let x = hub.0 + angle.sin() * radius + sway_at(y);
            let size = 1.05 + ((ring * 7 + idx * 3) % 5) as f32 * 0.24;
            canvas.draw_circle((x, y + sag), size + 0.9, &bead_rim);
            canvas.draw_circle((x, y + sag), size, &bead);
            canvas.draw_circle(
                (x - size * 0.35, y + sag - size * 0.35),
                size * 0.32,
                &glint,
            );
        }
    }
    for (idx, degrees) in WEB_SPOKES.iter().enumerate() {
        for k in 1..6 {
            let radius = web_ring_radius(8, lh) * (k as f32 + 0.55) / 6.0;
            let angle = degrees.to_radians();
            let y = radius * angle.cos();
            let x = hub.0 + angle.sin() * radius + sway_at(y);
            let size = 0.9 + ((idx + k * 2) % 4) as f32 * 0.22;
            canvas.draw_circle((x, y), size + 0.55, &bead_rim);
            canvas.draw_circle((x, y), size, &bead);
        }
    }

    // 图标下面那团小圆网：模拟蛛在菜单栏角落结的网。
    for r in [10.0f32, 18.0, 26.0] {
        let rect = Rect::from_xywh(hub.0 - r, 10.0 - r, r * 2.0, r * 2.0);
        if !dark {
            let mut u = Paint::default();
            u.set_anti_alias(true);
            u.set_color(halo);
            u.set_stroke_width(1.4);
            canvas.draw_circle((hub.0, 10.0), r, &u);
        }
        let mut p = Paint::default();
        p.set_anti_alias(true);
        p.set_color(core);
        p.set_stroke_width(0.7);
        canvas.draw_circle((hub.0, 10.0), r, &p);
        let _ = rect;
    }
    for i in 0..8 {
        let angle = std::f32::consts::PI * 2.0 * i as f32 / 8.0;
        let p = (hub.0 + angle.cos() * 30.0, 12.0 + angle.sin() * 30.0);
        draw_web_line((hub.0, 12.0), p);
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
        let save_before = canvas.save_count();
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
            // 截图不做拍立得：一张干净的白框玻璃片，直接浮在网里。
            let radius = 4.5;
            let mut frame = Paint::default();
            frame.set_anti_alias(true);
            frame.set_color(if hovered {
                Color::WHITE
            } else {
                Color::from_argb(255, 253, 253, 251)
            });
            canvas.draw_rrect(RRect::new_rect_xy(rect, radius, radius), &frame);

            let pad = 2.0;
            let inner = Rect::from_xywh(
                rect.left() + pad,
                rect.top() + pad,
                cw - pad * 2.0,
                ch - pad * 2.0,
            );
            let (iw, ih) = (image.width() as f32, image.height() as f32);
            if iw > 0.0 && ih > 0.0 {
                let fit = (inner.width() / iw).max(inner.height() / ih);
                let (tw, th) = (iw * fit, ih * fit);
                let tx = inner.left() + (inner.width() - tw) / 2.0;
                let ty = inner.top() + (inner.height() - th) / 2.0;
                canvas.save();
                canvas.clip_rrect(
                    RRect::new_rect_xy(inner, radius, radius),
                    ClipOp::Intersect,
                    true,
                );
                let mut img_paint = Paint::default();
                img_paint.set_alpha(255);
                img_paint.set_blend_mode(skia_safe::BlendMode::SrcOver);
                canvas.draw_image_rect_with_sampling_options(
                    image,
                    None,
                    Rect::from_xywh(tx, ty, tw, th),
                    skia_safe::SamplingOptions::from(skia_safe::CubicResampler::catmull_rom()),
                    &img_paint,
                );
                canvas.restore();
            }

            // 一圈极细冷灰边，让白卡在浅色桌面上也有轮廓，不靠投影。
            let mut rim = Paint::default();
            rim.set_anti_alias(true);
            rim.set_color(Color::from_argb(if dark { 100 } else { 66 }, 42, 46, 56));
            rim.set_stroke_width(0.8);
            canvas.draw_rrect(
                RRect::new_rect_xy(rect, radius, radius).with_inset((0.4, 0.4)),
                &rim,
            );

            // 日期缩成图片左下角一枚半透明小胶囊。
            let date = item
                .label
                .split(['・', '·'])
                .next()
                .unwrap_or(&item.label)
                .trim();
            let cap_font = hand_font(8.6);
            let mut cap: Vec<char> = date.chars().collect();
            while cap.len() > 1
                && cap_font
                    .measure_str(&cap.iter().collect::<String>(), None)
                    .0
                    > cw - 22.0
            {
                cap.pop();
            }
            let shown: String = cap.iter().collect();
            let tw = cap_font.measure_str(&shown, None).0;
            let pill = Rect::from_xywh(rect.left() + 7.0, rect.bottom() - 17.0, tw + 10.0, 12.5);
            let mut pill_ink = Paint::default();
            pill_ink.set_anti_alias(true);
            pill_ink.set_color(Color::from_argb(92, 18, 20, 24));
            canvas.draw_rrect(RRect::new_rect_xy(pill, 3.5, 3.5), &pill_ink);
            let mut cap_ink = Paint::default();
            cap_ink.set_anti_alias(true);
            cap_ink.set_color(Color::from_argb(232, 250, 250, 252));
            text_at(
                canvas,
                &shown,
                &cap_font,
                pill.left() + 5.0,
                pill.bottom() - 3.0,
                &cap_ink,
            );

            draw_wraps(
                canvas,
                cw,
                ch,
                pivot_x,
                silk,
                birth.map_or(1.0, |t| ((t - 0.25) / 0.35).clamp(0.0, 1.0)),
            );
        } else if item.add {
            let accent = skia_color(scene.theme.accent);
            let mut fill = Paint::default();
            fill.set_anti_alias(true);
            fill.set_color(Color::from_argb(
                if hovered { 76 } else { 42 },
                255,
                255,
                255,
            ));
            canvas.draw_rrect(RRect::new_rect_xy(rect, 4.5, 4.5), &fill);
            let mut edge = Paint::default();
            edge.set_anti_alias(true);
            edge.set_color(Color::from_argb(170, accent.r(), accent.g(), accent.b()));
            edge.set_stroke_width(1.0);
            canvas.draw_rrect(RRect::new_rect_xy(rect, 4.5, 4.5), &edge);
            let plus = hand_font(25.0);
            let mut ink = Paint::default();
            ink.set_anti_alias(true);
            ink.set_color(Color::from_argb(220, accent.r(), accent.g(), accent.b()));
            let w = plus.measure_str("+", None).0;
            text_at(canvas, "+", &plus, -w / 2.0, 8.0, &ink);
            draw_wraps(
                canvas,
                cw,
                ch,
                pivot_x,
                silk,
                birth.map_or(1.0, |t| ((t - 0.25) / 0.35).clamp(0.0, 1.0)),
            );
        } else {
            // 便签：一张干净的浅色纸片，不再撕边、贴胶带。
            let mut sheet = Paint::default();
            sheet.set_anti_alias(true);
            sheet.set_color(if dark {
                Color::from_argb(255, 56, 55, 52)
            } else if hovered {
                Color::from_argb(255, 255, 255, 253)
            } else {
                Color::from_argb(252, 251, 249, 245)
            });
            canvas.draw_rrect(RRect::new_rect_xy(rect, 3.5, 3.5), &sheet);

            let mut edge = Paint::default();
            edge.set_anti_alias(true);
            edge.set_color(if dark {
                Color::from_argb(90, 220, 220, 226)
            } else {
                Color::from_argb(56, 70, 64, 58)
            });
            edge.set_stroke_width(0.8);
            canvas.draw_rrect(RRect::new_rect_xy(rect, 3.5, 3.5), &edge);

            if item.link {
                let mut accent = Paint::default();
                accent.set_anti_alias(true);
                accent.set_color(skia_color(scene.theme.accent));
                canvas.draw_rect(
                    Rect::from_xywh(rect.left(), rect.top() + 7.0, 2.4, ch - 14.0),
                    &accent,
                );
            }
            draw_wraps(
                canvas,
                cw,
                ch,
                pivot_x,
                silk,
                birth.map_or(1.0, |t| ((t - 0.25) / 0.35).clamp(0.0, 1.0)),
            );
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
        // 不管中间开了多少层（卡片 save、下落卡片的 alpha layer），都回到进门前的状态；
        // 少还一层就会把后面的卡片和页码留在半透明层里，整张网发灰。
        canvas.restore_to_count(save_before);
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
        // 参考稿里没有时间文字，时间层只靠四圈位置和卡片日期表达。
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
