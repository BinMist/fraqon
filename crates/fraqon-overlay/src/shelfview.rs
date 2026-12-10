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
const RECEIPT_TOP: f32 = 30.0;
/// 小票表头高度、每行高度、页脚高度。
const HEADER_H: f32 = 92.0;
const ROW_H: f32 = 68.0;
const FOOTER_H: f32 = 44.0;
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
        let row_top = top + HEADER_H + index as f32 * ROW_H;
        let rect = Rect::from_xywh(left + 10.0, row_top + 4.0, paper_w - 20.0, ROW_H - 8.0);
        cards.push(Card {
            rect,
            center: (lw / 2.0, row_top + ROW_H / 2.0),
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
    (lw - 100.0).clamp(300.0, 388.0)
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
    canvas.scale((scale, scale));
    let (lw, lh) = (width as f32 / scale, height as f32 / scale);

    let dark = scene.theme.surface.relative_luminance() < 0.5;
    let photos: Vec<bool> = scene
        .items
        .iter()
        .map(|item| item.image.is_some())
        .collect();
    let layout = layout_photos(lw, lh, &photos, scene.card);
    let paper_w = receipt_width(lw);
    let left = (lw - paper_w) / 2.0;
    let right = left + paper_w;
    let paper_top = RECEIPT_TOP;
    let rows = layout.cards.len();
    let paper_bottom = paper_top + HEADER_H + rows as f32 * ROW_H + FOOTER_H;

    let ink = if dark {
        Color::from_argb(235, 236, 238, 242)
    } else {
        Color::from_argb(240, 30, 31, 35)
    };
    let muted = if dark {
        Color::from_argb(180, 160, 164, 172)
    } else {
        Color::from_argb(180, 104, 106, 112)
    };
    let rule = if dark {
        Color::from_argb(54, 220, 222, 228)
    } else {
        Color::from_argb(54, 92, 94, 100)
    };
    let paper = if dark {
        Color::from_argb(255, 50, 49, 47)
    } else {
        Color::from_argb(255, 252, 251, 247)
    };

    // 整张小票随翻页一起上下移动；纸本身没有投影，边缘就是纸边。
    canvas.save();
    canvas.translate((0.0, scene.page_shift));

    // 纸形：上边贴住菜单栏，下边是撕纸的锯齿。
    let mut pb = PathBuilder::new();
    pb.move_to((left, paper_top));
    pb.line_to((right, paper_top));
    pb.line_to((right, paper_bottom - 8.0));
    let teeth = ((paper_w / 7.0).round() as usize).max(6);
    for i in (0..=teeth).rev() {
        let x = left + paper_w * i as f32 / teeth as f32;
        let y = paper_bottom - if i % 2 == 0 { 9.0 } else { 2.0 };
        pb.line_to((x, y));
    }
    pb.line_to((left, paper_top));
    pb.close();
    let paper_path = pb.detach();
    let mut fill = Paint::default();
    fill.set_anti_alias(true);
    fill.set_color(paper);
    canvas.draw_path(&paper_path, &fill);

    // 纸边：极细的一圈暖灰，不靠阴影区分。
    let mut edge = Paint::default();
    edge.set_anti_alias(true);
    edge.set_style(PaintStyle::Stroke);
    edge.set_stroke_width(0.7);
    edge.set_color(Color::from_argb(if dark { 80 } else { 46 }, 96, 92, 84));
    canvas.draw_path(&paper_path, &edge);

    // 打印纸顶端的压痕，像刚从打印机里吐出来。
    let mut bite = Paint::default();
    bite.set_anti_alias(true);
    bite.set_color(Color::from_argb(if dark { 60 } else { 32 }, 90, 86, 78));
    canvas.draw_rect(
        Rect::from_xywh(left + 7.0, paper_top + 3.0, paper_w - 14.0, 1.0),
        &bite,
    );

    let center_text = |text: &str, font: &Font, y: f32, color: Color| {
        let w = font.measure_str(text, None).0;
        let mut paint = Paint::default();
        paint.set_anti_alias(true);
        paint.set_color(color);
        text_at(canvas, text, font, (lw - w) / 2.0, y, &paint);
    };
    let dash = |y: f32, alpha: u8| {
        let mut paint = Paint::default();
        paint.set_anti_alias(true);
        paint.set_color(Color::from_argb(alpha, rule.r(), rule.g(), rule.b()));
        paint.set_stroke_width(1.0);
        let mut x = left + 10.0;
        while x < right - 10.0 {
            canvas.draw_line((x, y), (x + 3.5, y), &paint);
            x += 7.0;
        }
    };

    // 表头：店名、标题、日期和条数，全是单色热敏打印。
    center_text("F R A Q O N", &ui_font(10.0, true), paper_top + 24.0, ink);
    center_text(
        "最近截图 / RECENT SHOTS",
        &ui_font(15.0, true),
        paper_top + 49.0,
        ink,
    );
    let small = ui_font(8.5, false);
    let stamp = scene
        .items
        .first()
        .map(|item| {
            item.label
                .split('・')
                .next()
                .unwrap_or(&item.label)
                .split("·")
                .next()
                .unwrap_or("")
                .trim()
                .to_string()
        })
        .unwrap_or_default();
    let meta = if stamp.is_empty() {
        format!("PRINT  ·  PAGE {:02}", scene.page + 1)
    } else {
        format!("PRINT {stamp}")
    };
    let mut p = Paint::default();
    p.set_anti_alias(true);
    p.set_color(muted);
    text_at(canvas, &meta, &small, left + 12.0, paper_top + 70.0, &p);
    let count = format!("{:02} ITEMS", rows);
    let cw = small.measure_str(&count, None).0;
    text_at(
        canvas,
        &count,
        &small,
        right - 12.0 - cw,
        paper_top + 70.0,
        &p,
    );
    dash(paper_top + 80.0, if dark { 50 } else { 46 });

    if scene.items.is_empty() {
        center_text(
            fraqon_i18n::t(fraqon_i18n::Key::ShelfEmpty),
            &ui_font(12.0, false),
            paper_top + HEADER_H + 22.0,
            muted,
        );
    }

    let index_font = ui_font(7.5, false);
    for (item, card) in scene.items.iter().zip(layout.cards.iter()) {
        let hovered = scene.hover == Some(card.index);
        let row_top = card.rect.top() - 4.0;
        let row_h = ROW_H;
        let save_before = canvas.save_count();
        canvas.save();
        if card.index == 0 {
            if let Some(t) = scene.drop {
                canvas.translate((0.0, t.clamp(0.0, 1.0).powi(2) * 60.0));
            }
        }
        if hovered {
            let mut hi = Paint::default();
            hi.set_anti_alias(true);
            hi.set_color(Color::from_argb(if dark { 26 } else { 18 }, 80, 80, 86));
            canvas.draw_rrect(
                RRect::new_rect_xy(
                    Rect::from_xywh(left + 6.0, row_top + 1.0, paper_w - 12.0, row_h - 2.0),
                    3.0,
                    3.0,
                ),
                &hi,
            );
        }

        // 行号：像小票上的流水号。
        let n = format!("{:02}", card.index + 1);
        p.set_color(muted);
        text_at(canvas, &n, &index_font, left + 12.0, row_top + 17.0, &p);

        let mut text_x = left + 30.0;
        if let Some(image) = item.image {
            let thumb = Rect::from_xywh(left + 30.0, row_top + 9.0, 92.0, 52.0);
            let (iw, ih) = (image.width() as f32, image.height() as f32);
            if iw > 0.0 && ih > 0.0 {
                let fit = (thumb.width() / iw).max(thumb.height() / ih);
                let (tw, th) = (iw * fit, ih * fit);
                let tx = thumb.left() + (thumb.width() - tw) / 2.0;
                let ty = thumb.top() + (thumb.height() - th) / 2.0;
                canvas.save();
                canvas.clip_rrect(RRect::new_rect_xy(thumb, 2.0, 2.0), ClipOp::Intersect, true);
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
            rim.set_stroke_width(0.6);
            rim.set_color(Color::from_argb(if dark { 90 } else { 56 }, 70, 68, 62));
            canvas.draw_rrect(RRect::new_rect_xy(thumb, 2.0, 2.0), &rim);
            text_x = thumb.right() + 11.0;
        }

        let right_limit = right - 34.0;
        let title_font = ui_font(11.5, true);
        let body_font = ui_font(9.0, false);
        let mut title_color = ink;
        let mut body_color = muted;
        if item.link {
            let accent = skia_color(scene.theme.accent);
            title_color = Color::from_argb(240, accent.r(), accent.g(), accent.b());
            let mut bar = Paint::default();
            bar.set_anti_alias(true);
            bar.set_color(Color::from_argb(210, accent.r(), accent.g(), accent.b()));
            canvas.draw_rect(
                Rect::from_xywh(left + 8.0, row_top + 10.0, 2.0, row_h - 20.0),
                &bar,
            );
        }

        let (title, body_text) = if item.add {
            ("＋ 新建便签".to_string(), String::new())
        } else if item.image.is_some() {
            let mut parts = item.label.split(['・', '·']);
            let when = parts.next().unwrap_or("").trim().to_string();
            (when, "PNG 截图 · 已保存到图库".to_string())
        } else if item.link {
            (item.label.clone(), item.text.to_string())
        } else {
            split_title_body(item.text)
        };
        let shown = ellipsize(&title, &title_font, right_limit - text_x);
        let mut tp = Paint::default();
        tp.set_anti_alias(true);
        tp.set_color(title_color);
        text_at(canvas, &shown, &title_font, text_x, row_top + 22.0, &tp);
        let body = ellipsize(
            &body_text.replace('\n', "  "),
            &body_font,
            right_limit - text_x,
        );
        if !body.is_empty() {
            let mut bp = Paint::default();
            bp.set_anti_alias(true);
            bp.set_color(body_color);
            text_at(canvas, &body, &body_font, text_x, row_top + 38.0, &bp);
        }

        if hovered {
            let cxx = card.rect.right() + 5.0;
            let cyy = row_top + 18.0;
            let mut disc = Paint::default();
            disc.set_anti_alias(true);
            disc.set_color(Color::from_argb(if dark { 90 } else { 36 }, 40, 40, 44));
            canvas.draw_circle((cxx, cyy), 7.0, &disc);
            let mut cross = Paint::default();
            cross.set_anti_alias(true);
            cross.set_color(Color::from_argb(if dark { 210 } else { 160 }, 30, 30, 34));
            cross.set_stroke_width(1.4);
            let d = 3.4;
            canvas.draw_line((cxx - d, cyy - d), (cxx + d, cyy + d), &cross);
            canvas.draw_line((cxx - d, cyy + d), (cxx + d, cyy - d), &cross);
        }

        dash(row_top + row_h, if dark { 34 } else { 30 });
        canvas.restore_to_count(save_before);
    }

    // 页脚：页码、拖动提示，像热敏小票底部的结算行。
    let footer_y = paper_bottom - 22.0;
    dash(footer_y, if dark { 40 } else { 34 });
    let foot = ui_font(8.0, false);
    p.set_color(muted);
    let left_text = format!("PAGE {:02}/{:02}", scene.page + 1, scene.pages.max(1));
    text_at(canvas, &left_text, &foot, left + 12.0, footer_y + 13.0, &p);
    let hint = "← 上下拖动翻页 →";
    let hw = foot.measure_str(hint, None).0;
    text_at(canvas, hint, &foot, right - 12.0 - hw, footer_y + 13.0, &p);

    canvas.restore();

    // 底部提示仍然只占左下一小块。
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
        assert_eq!(first.left(), second.left());
        assert_eq!(first.width(), second.width());
        assert!(second.top() > first.bottom());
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
