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
/// 小票纸顶端离屏幕顶部的距离。
const RECEIPT_TOP: f32 = 26.0;
/// 小票表头高度、每行高度、页脚高度。
const HEADER_H: f32 = 58.0;
const ROW_H: f32 = 80.0;
const FOOTER_H: f32 = 38.0;
/// 一页小票最多打印 10 行。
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

/// 一条从菜单栏垂下来的热敏纸小票：最近截图按时间打印成一列，连续不断。
/// `photos[i]` 为真时这一行是图片，左侧带缩略图；便签和「＋」用文字行。
pub fn layout_photos(lw: f32, lh: f32, photos: &[bool], _card_w: f32) -> Layout {
    let count = photos.len().min(SHELF_ROWS);
    let paper_w = receipt_width(lw);
    let left = (lw - paper_w) / 2.0;
    let top = RECEIPT_TOP;
    let bottom = (top + HEADER_H + count as f32 * ROW_H + FOOTER_H).min(lh - 6.0);
    let rope_len = bottom;
    if count == 0 {
        return Layout {
            cards: Vec::new(),
            empty: (lw / 2.0, top + HEADER_H + 24.0),
            rope_len,
        };
    }
    let mut cards = Vec::with_capacity(count);
    for index in 0..count {
        // 胶片越往下越远：画幅逐格缩小，形成近大远小的过片纵深。
        let scale = 1.0 - index as f32 * 0.032;
        let fw = (paper_w - 78.0) * scale;
        let fh = 62.0 * scale;
        let row_top = top + HEADER_H + index as f32 * ROW_H;
        let center = (lw / 2.0, row_top + ROW_H / 2.0);
        let rect = Rect::from_xywh(center.0 - fw / 2.0, center.1 - fh / 2.0, fw, fh);
        cards.push(Card {
            rect,
            center,
            angle: 0.0,
            index,
            side: 1.0,
        });
    }
    Layout {
        cards,
        empty: (lw / 2.0, top + HEADER_H + 24.0),
        rope_len,
    }
}

/// 小票的宽度：窗口窄时跟着缩，最宽 368pt，两侧始终留出空白。
pub fn receipt_width(lw: f32) -> f32 {
    (lw - 120.0).clamp(290.0, 364.0)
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
    let film_w = receipt_width(lw);
    let left = (lw - film_w) / 2.0;
    let right = left + film_w;
    let top = RECEIPT_TOP;
    let rows = layout.cards.len();
    let bottom = top + HEADER_H + rows as f32 * ROW_H + FOOTER_H;

    // 胶片基色：深炭黑，齿孔是奶白色，帧号和时间用暖橙色。
    let film = Color::from_argb(250, 26, 25, 24);
    let hole = Color::from_argb(235, 246, 241, 228);
    let cream = Color::from_argb(232, 232, 228, 214);
    let orange = Color::from_argb(235, 244, 167, 88);
    let red = Color::from_argb(238, 255, 72, 62);
    let mute = Color::from_argb(170, 176, 172, 160);

    canvas.save();
    canvas.translate((0.0, scene.page_shift));

    // 一条完整的胶片：直边，上下收口，没有投影。
    let mut pb = PathBuilder::new();
    pb.move_to((left, top));
    pb.line_to((right, top));
    pb.line_to((right, bottom));
    pb.line_to((left, bottom));
    pb.close();
    let film_path = pb.detach();
    let mut fill = Paint::default();
    fill.set_anti_alias(true);
    fill.set_color(film);
    canvas.draw_path(&film_path, &fill);

    let mut edge = Paint::default();
    edge.set_anti_alias(true);
    edge.set_style(PaintStyle::Stroke);
    edge.set_stroke_width(0.8);
    edge.set_color(Color::from_argb(120, 90, 86, 78));
    canvas.draw_path(&film_path, &edge);

    // 齿孔：整条胶片两侧连续打孔，孔距固定。
    let mut hole_paint = Paint::default();
    hole_paint.set_anti_alias(true);
    hole_paint.set_color(hole);
    let mut y = top + 9.0;
    while y < bottom - 10.0 {
        for x in [left + 9.0, right - 18.0] {
            canvas.draw_rrect(
                RRect::new_rect_xy(Rect::from_xywh(x, y, 9.0, 5.0), 2.0, 2.0),
                &hole_paint,
            );
        }
        y += 15.0;
    }

    // 片头：乳剂编号和“最近截图”，像刚装进相机的一卷胶片。
    let mut ink = Paint::default();
    ink.set_anti_alias(true);
    ink.set_color(cream);
    let brand = ui_font(11.0, true);
    text_at(canvas, "FRAQON 400", &brand, left + 30.0, top + 20.0, &ink);
    let mut accent = Paint::default();
    accent.set_anti_alias(true);
    accent.set_color(orange);
    let sub = ui_font(8.5, true);
    text_at(
        canvas,
        "RECENT SHOTS  ·  最近截图",
        &sub,
        left + 30.0,
        top + 37.0,
        &accent,
    );
    let exp = format!("{:02} EXP", rows);
    let ew = sub.measure_str(&exp, None).0;
    text_at(canvas, &exp, &sub, right - 28.0 - ew, top + 37.0, &accent);

    if scene.items.is_empty() {
        let font = ui_font(12.0, false);
        let text = fraqon_i18n::t(fraqon_i18n::Key::ShelfEmpty);
        let w = font.measure_str(text, None).0;
        let mut p = Paint::default();
        p.set_anti_alias(true);
        p.set_color(mute);
        text_at(
            canvas,
            text,
            &font,
            (lw - w) / 2.0,
            top + HEADER_H + 18.0,
            &p,
        );
    }

    for (item, card) in scene.items.iter().zip(layout.cards.iter()) {
        let hovered = scene.hover == Some(card.index);
        let frame = card.rect;
        let save_before = canvas.save_count();
        canvas.save();
        if card.index == 0 {
            if let Some(t) = scene.drop {
                canvas.translate((0.0, t.clamp(0.0, 1.0).powi(2) * 60.0));
            }
        }

        // 片门：一格画面压在黑色片基上，边缘留一圈奶白描边。
        let mut gate = Paint::default();
        gate.set_anti_alias(true);
        gate.set_style(PaintStyle::Stroke);
        gate.set_stroke_width(if hovered { 1.6 } else { 0.7 });
        gate.set_color(if hovered {
            Color::from_argb(220, 255, 210, 150)
        } else if dark {
            Color::from_argb(70, 240, 236, 220)
        } else {
            Color::from_argb(66, 240, 236, 220)
        });
        canvas.draw_rect(frame, &gate);

        if let Some(image) = item.image {
            let (iw, ih) = (image.width() as f32, image.height() as f32);
            if iw > 0.0 && ih > 0.0 {
                // 以宽度铺满、从顶部裁切：截图上方通常是标题/代码，最先被认出来。
                let fit = frame.width() / iw;
                let (tw, th) = (iw * fit, ih * fit);
                let tx = frame.left();
                let ty = frame.top();
                canvas.save();
                canvas.clip_rect(frame, ClipOp::Intersect, true);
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
            // 日期压在画面左下，像胶片边缘的曝光时间。
            let date = item
                .label
                .split(['・', '·'])
                .next()
                .unwrap_or(&item.label)
                .trim();
            let font = ui_font(8.0, true);
            let tw = font.measure_str(date, None).0;
            let mut plate = Paint::default();
            plate.set_anti_alias(true);
            plate.set_color(Color::from_argb(150, 16, 15, 14));
            canvas.draw_rrect(
                RRect::new_rect_xy(
                    Rect::from_xywh(frame.left() + 4.0, frame.bottom() - 16.0, tw + 8.0, 12.0),
                    2.0,
                    2.0,
                ),
                &plate,
            );
            let mut dt = Paint::default();
            dt.set_anti_alias(true);
            dt.set_color(orange);
            text_at(
                canvas,
                date,
                &font,
                frame.left() + 8.0,
                frame.bottom() - 5.0,
                &dt,
            );
        } else if item.add {
            let font = ui_font(15.0, true);
            let mut p = Paint::default();
            p.set_anti_alias(true);
            p.set_color(orange);
            let text = "＋ 新建便签";
            let w = font.measure_str(text, None).0;
            text_at(
                canvas,
                text,
                &font,
                frame.center().x - w / 2.0,
                frame.center().y + 5.0,
                &p,
            );
        } else {
            let (title, body_text) = if item.link {
                (
                    link_host(item.text).unwrap_or_else(|| "链接".to_string()),
                    link_path(item.text),
                )
            } else {
                split_title_body(item.text)
            };
            let title_font = ui_font(11.0, true);
            let body_font = ui_font(8.5, false);
            let pad = 10.0;
            let limit = frame.width() - pad * 2.0;
            let mut tp = Paint::default();
            tp.set_anti_alias(true);
            tp.set_color(cream);
            let shown = ellipsize(&title, &title_font, limit);
            text_at(
                canvas,
                &shown,
                &title_font,
                frame.left() + pad,
                frame.top() + 18.0,
                &tp,
            );
            let mut bp = Paint::default();
            bp.set_anti_alias(true);
            bp.set_color(mute);
            let body = ellipsize(&body_text.replace('\n', "  "), &body_font, limit);
            text_at(
                canvas,
                &body,
                &body_font,
                frame.left() + pad,
                frame.top() + 34.0,
                &bp,
            );
        }

        // 帧号：右侧片边上的小字，跟着画面缩放。
        let no = format!("{:02}A", card.index + 1);
        let nf = ui_font(7.0, true);
        let nw = nf.measure_str(&no, None).0;
        let mut np = Paint::default();
        np.set_anti_alias(true);
        np.set_color(Color::from_argb(180, 224, 160, 96));
        text_at(
            canvas,
            &no,
            &nf,
            right - 27.0 - nw,
            frame.center().y + 3.0,
            &np,
        );

        // 最新一格：红笔框住，像暗房里刚挑出来的一张。
        if card.index == 0 {
            let mut redp = Paint::default();
            redp.set_anti_alias(true);
            redp.set_style(PaintStyle::Stroke);
            redp.set_stroke_width(2.0);
            redp.set_color(red);
            let b = 8.0;
            let r = frame;
            for (x, y, dx, dy) in [
                (r.left() - 3.0, r.top() - 3.0, 1.0, 1.0),
                (r.right() + 3.0, r.top() - 3.0, -1.0, 1.0),
                (r.left() - 3.0, r.bottom() + 3.0, 1.0, -1.0),
                (r.right() + 3.0, r.bottom() + 3.0, -1.0, -1.0),
            ] {
                canvas.draw_line((x, y), (x + b * dx, y), &redp);
                canvas.draw_line((x, y), (x, y + b * dy), &redp);
            }
            canvas.draw_circle((left + 8.0, r.top() + 12.0), 3.2, &redp);
        }

        if hovered {
            let cxx = frame.right() - 2.0;
            let cyy = frame.top() + 2.0;
            let mut disc = Paint::default();
            disc.set_anti_alias(true);
            disc.set_color(Color::from_argb(120, 20, 18, 16));
            canvas.draw_circle((cxx, cyy), 6.0, &disc);
            let mut cross = Paint::default();
            cross.set_anti_alias(true);
            cross.set_color(Color::from_argb(240, 255, 240, 220));
            cross.set_stroke_width(1.3);
            let d = 3.0;
            canvas.draw_line((cxx - d, cyy - d), (cxx + d, cyy + d), &cross);
            canvas.draw_line((cxx - d, cyy + d), (cxx + d, cyy - d), &cross);
        }
        canvas.restore_to_count(save_before);
    }

    // 片尾：页码和过片提示。
    let foot = ui_font(7.5, true);
    let mut fp = Paint::default();
    fp.set_anti_alias(true);
    fp.set_color(mute);
    let page_text = format!("PAGE {:02}/{:02}", scene.page + 1, scene.pages.max(1));
    text_at(canvas, &page_text, &foot, left + 30.0, bottom - 11.0, &fp);
    let hint = "DRAG TO ADVANCE  →";
    let hw = foot.measure_str(hint, None).0;
    let mut hp = Paint::default();
    hp.set_anti_alias(true);
    hp.set_color(orange);
    text_at(canvas, hint, &foot, right - 28.0 - hw, bottom - 11.0, &hp);

    canvas.restore();

    if !scene.hint.is_empty() {
        let font = ui_font(10.5, false);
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
    fn receipt_rows_share_one_column() {
        let layout = layout_photos(980.0, 600.0, &[false, true, false, true], CARD_W);
        let first = layout.cards[0].rect;
        let second = layout.cards[1].rect;
        // 小票只有一条纸：所有行同宽、同左缘，从上往下连续打印。
        assert!((first.center().x - second.center().x).abs() < 0.5);
        assert!(second.width() < first.width());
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
