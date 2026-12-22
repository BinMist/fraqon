//! 晾衣绳：从菜单栏下沿垂下来的一条「绳」，最近截图像照片一样夹在绳上。
//!
//! 视觉参考 Tendero：透明底、没有面板矩形，只有一根从导航栏两端挂钩垂下的
//! 绳、几个白色相框和夹子；绳和照片会随风持续轻摆，看起来像真的挂上去的。

use fraqon_ui::Theme;
use skia_safe::{
    Canvas, ClipOp, Color, Image, ImageInfo, MaskFilter, Paint, PathBuilder, RRect, Rect,
};

use crate::annotate::ui_font;

/// 绳子两端挂在菜单栏下沿（窗内 y=0）。
const ROPE_TOP: f32 = 0.0;
/// 绳子两端几乎贴住屏幕左右边：整条绳从左到右铺满。
const ROPE_INSET: f32 = 8.0;
/// 绳子中段下垂量，越大越像晾衣绳。
const SAG: f32 = 96.0;
/// 相框外径（含白边）。
const CARD_W: f32 = 150.0;
const CARD_H: f32 = 108.0;
/// 白边宽度。
const FRAME: f32 = 6.0;
/// 左右留白。
/// 悬停时左上角那个叉号按钮的半径与内缩。
const CLOSE_R: f32 = 9.5;
const CLOSE_INSET: f32 = 13.0;
const MARGIN: f32 = 26.0;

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
    /// 悬停时为 `Some(秒数)`：绳子按这个相位轻轻摆动，像有风。
    pub wind: Option<f32>,
    /// 被挤掉的那张的下落进度 0.0→1.0；`None` 表示正在稳定挂着的状态。
    pub drop: Option<f32>,
    /// 正在下落的是第几张（新卡入绳时是尾巴那张）。
    pub drop_index: usize,
    /// 卡片当前的中心位置：删除后其余卡片正从旧位置滑向新位置。
    pub centers: Option<&'a [(f32, f32)]>,
    /// 卡片宽度（逻辑点），跟着偏好里的「小 / 中 / 大」走。
    pub card: f32,
    pub page: usize,
    pub pages: usize,
    pub page_shift: f32,
    /// 自上而下滑入的位移：初始为负的整窗高度，归零后停在最终位置。
    pub slide: f32,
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
}

/// 绳子两个挂钩的横坐标：从菜单栏下沿垂下来的两个点。
pub fn anchors(lw: f32) -> (f32, f32) {
    (ROPE_INSET, (lw - ROPE_INSET).max(ROPE_INSET + 40.0))
}

/// 绳子的纵坐标：两端挂在菜单栏下沿（y=0），中间下垂 SAG。
pub fn rope_y(lw: f32, x: f32) -> f32 {
    let (left, right) = anchors(lw);
    let t = ((x - left) / (right - left).max(1.0)).clamp(0.0, 1.0);
    // 抛物线 y = 4·SAG·t·(1-t)：两端贴导航栏，正中最深。
    ROPE_TOP + 4.0 * SAG * t * (1.0 - t)
}

/// 起风后的渐入系数：刚唤出时别让整条绳突然跳一下。
fn wind_ramp(wind: Option<f32>) -> f32 {
    wind.map_or(1.0, |wind| (wind / 0.8).min(1.0))
}

/// 整条绳的横向漂移。
fn wind_drift(wind: Option<f32>) -> f32 {
    wind.map_or(0.0, |wind| {
        (wind * 0.9).sin() * 20.0 * wind_ramp(Some(wind))
    })
}

/// 低频阵风：控制卡片和绳一起轻微起伏。
fn wind_gust(wind: Option<f32>) -> f32 {
    let wind = wind.unwrap_or(0.0);
    ((wind * 0.27).sin() * 0.6 + (wind * 0.11 + 1.7).sin() * 0.4).clamp(-1.0, 1.0)
}

/// 每张卡自己的横向位移和摆角；绘制和命中必须用同一份。
fn sway_at(index: usize, wind: Option<f32>) -> (f32, f32) {
    if wind.is_none() {
        return (0.0, 0.0);
    }
    let wind = wind.unwrap_or(0.0);
    let gusty = 1.0 + wind_gust(Some(wind)) * 0.5;
    let seed = index as f32;
    // 周期 0.45~0.85 rad/s，越往右越不肯同步。
    let freq = 0.45 + ((seed * 12.9898).sin().abs()) * 0.4;
    let phase = (seed * 78.233).sin() * 2.4 + 1.9;
    // 幅度 0.55~1.3，夹得松的纸片晃得大，夹得紧的几乎不动。
    let amp = 0.55 + ((seed * 37.719).sin().abs()) * 0.75;
    // 主摆 + 一个二倍频小摆动，轨迹才不像标准正弦。
    let base = (wind * freq + phase).sin() * 0.8 + (wind * freq * 2.13 + phase * 1.7).sin() * 0.18;
    // 阵风对每张的推法轻重不同，整片草地式的错落感。
    let extra = wind_gust(Some(wind)) * 0.3 * (seed * 5.13 + 0.7).sin();
    let swing = (base + extra) * amp * gusty;
    (wind_drift(Some(wind)) * 0.3 + swing * 2.0, swing * 1.05)
}

/// 绳上某点的横向漂移：两端钉死，中段摆得最开。
fn wind_at(lw: f32, x: f32, wind: Option<f32>) -> f32 {
    let (anchor_l, anchor_r) = anchors(lw);
    let span = (anchor_r - anchor_l).max(1.0);
    let u = ((x - anchor_l) / span).clamp(0.0, 1.0);
    let envelope = (std::f32::consts::PI * u).sin();
    let travel = wind.map_or(0.0, |wind| {
        (wind * 1.35 - u * 6.0).sin() * 5.0 * envelope * wind_ramp(Some(wind))
    });
    (wind_drift(wind) + travel) * envelope
}

/// 卡片最终落点：中心加风漂、绳下垂差，以及卡片自己的摆动角。
fn card_place(card: &Card, lw: f32, wind: Option<f32>) -> (f32, f32, f32) {
    let (dx, dangle) = sway_at(card.index, wind);
    let rope_dx = wind_at(lw, card.center.0, wind);
    let dy = rope_y(lw, card.center.0 + rope_dx) - rope_y(lw, card.center.0);
    (
        card.center.0 + rope_dx + dx,
        card.center.1 + dy,
        card.angle + dangle,
    )
}

/// 把屏幕点转回卡片本地坐标，考虑当前风向和摆动。
fn card_local(card: &Card, lw: f32, wind: Option<f32>, x: f32, y: f32) -> (f32, f32) {
    let (cx, cy, angle) = card_place(card, lw, wind);
    let angle = -angle.to_radians();
    let (dx, dy) = (x - cx, y - cy);
    (
        dx * angle.cos() - dy * angle.sin(),
        dx * angle.sin() + dy * angle.cos(),
    )
}

/// 每张卡片的倾角：固定节奏、不随机，重排后也稳定。
fn tilt(index: usize) -> f32 {
    const ANGLES: [f32; 6] = [-1.6, 1.2, -0.9, 1.8, -1.3, 0.7];
    ANGLES[index % ANGLES.len()]
}

pub fn layout(lw: f32, lh: f32, count: usize, card_w: f32) -> Layout {
    if count == 0 {
        return Layout {
            cards: Vec::new(),
            empty: (lw / 2.0, ROPE_TOP + SAG + 24.0),
        };
    }
    // 卡片从左到右铺满整条绳：卡宽固定，剩下宽度均分成间距。
    let (left_anchor, right_anchor) = anchors(lw);
    let usable = (right_anchor - left_anchor - MARGIN * 2.0).max(1.0);
    let mut cw = card_w.clamp(84.0, 150.0);
    let mut gap = if count > 1 {
        ((usable - cw * count as f32) / (count as f32 - 1.0)).clamp(8.0, 90.0)
    } else {
        0.0
    };
    let mut total = cw * count as f32 + gap * (count as f32 - 1.0);
    if total > usable && count > 1 {
        // 张数太多时先收窄卡片，保证首尾都能贴到绳的两端。
        cw = ((usable - gap * (count as f32 - 1.0)) / count as f32).clamp(84.0, cw);
        gap = ((usable - cw * count as f32) / (count as f32 - 1.0)).max(8.0);
        total = cw * count as f32 + gap * (count as f32 - 1.0);
    }
    let left = left_anchor + MARGIN + (usable - total).max(0.0) / 2.0;
    let ch = cw * (CARD_H / CARD_W);
    let mut cards = Vec::with_capacity(count);
    for index in 0..count {
        let cx = left + (cw + gap) * index as f32 + cw / 2.0;
        let angle = tilt(index);
        // 卡片挂在绳下：夹口压住卡上沿，卡片中心再往下半个卡高。
        let cy = rope_y(lw, cx) + 10.0 + ch / 2.0;
        cards.push(Card {
            rect: Rect::from_xywh(cx - cw / 2.0, cy - ch / 2.0, cw, ch),
            center: (cx, cy),
            angle,
            index,
        });
    }
    let _ = lh;
    Layout {
        cards,
        empty: (lw / 2.0, ROPE_TOP + SAG * 0.5 + 40.0),
    }
}

/// 兼容新入口：横向绳上所有卡同尺寸。
pub fn layout_photos(lw: f32, lh: f32, photos: &[bool], card_w: f32) -> Layout {
    layout(lw, lh, photos.len(), card_w)
}

/// 用外部给的中心替换布局位置；卡片尺寸不变。
pub fn place_cards(layout: &mut Layout, centers: &[(f32, f32)]) {
    for (card, center) in layout.cards.iter_mut().zip(centers) {
        let (w, h) = (card.rect.width(), card.rect.height());
        card.center = *center;
        card.rect = Rect::from_xywh(center.0 - w / 2.0, center.1 - h / 2.0, w, h);
    }
}

/// 命中判定：按当前的漂移/摆动位置换算，别用静止坐标。
pub fn hit_at(layout: &Layout, lw: f32, wind: Option<f32>, x: f32, y: f32) -> Option<usize> {
    layout.cards.iter().find_map(|card| {
        let (lx, ly) = card_local(card, lw, wind, x, y);
        let (w, h) = (card.rect.width(), card.rect.height());
        if lx.abs() <= w / 2.0 + 2.0 && ly.abs() <= h / 2.0 + 6.0 {
            Some(card.index)
        } else {
            None
        }
    })
}

/// 静止状态下的兼容入口（测试和预览用）。
pub fn hit(layout: &Layout, x: f32, y: f32) -> Option<usize> {
    hit_at(layout, 0.0, None, x, y)
}

/// 命中叉号：同样跟着风走，否则会差十几像素，点上去变成点卡片。
pub fn hit_close_at(layout: &Layout, lw: f32, wind: Option<f32>, x: f32, y: f32) -> Option<usize> {
    layout.cards.iter().find_map(|card| {
        let (lx, ly) = card_local(card, lw, wind, x, y);
        let (w, h) = (card.rect.width(), card.rect.height());
        let (cxx, cyy) = (-w / 2.0 + CLOSE_INSET, -h / 2.0 + CLOSE_INSET);
        // 多给一点余量：绘制和点击之间风还在继续吹。
        if (lx - cxx).hypot(ly - cyy) <= CLOSE_R + 6.0 {
            Some(card.index)
        } else {
            None
        }
    })
}

/// 静止状态下的兼容入口。
pub fn hit_close(layout: &Layout, x: f32, y: f32) -> Option<usize> {
    hit_close_at(layout, 0.0, None, x, y)
}

/// `draw_str` 的 y 是基线，直接给个方便点的封装。

/// 文件夹子（长尾夹）：黑色夹身咬住卡片，两侧银色金属手柄折下来贴着夹身。
/// 绳在 `-ch/2 - 10` 处，夹身整个跨过绳，夹口再压住卡片上沿。
fn draw_peg(canvas: &Canvas, ch: f32, dark: bool) {
    let rope = -ch / 2.0 - 10.0;
    let w = 24.0;
    let top = rope - 9.0;
    let bottom = rope + 14.0;
    let body = if dark {
        Color::from_argb(248, 34, 36, 41)
    } else {
        Color::from_argb(248, 42, 44, 49)
    };
    let metal = if dark {
        Color::from_argb(238, 206, 208, 215)
    } else {
        Color::from_argb(238, 148, 150, 158)
    };

    // 夹身：折角矩形，比圆角木夹更像金属长尾夹。
    let mut shape = PathBuilder::new();
    let corner = 3.0;
    shape.move_to((-w / 2.0, top + corner));
    shape.line_to((-w / 2.0 + corner, top));
    shape.line_to((w / 2.0 - corner, top));
    shape.line_to((w / 2.0, top + corner));
    shape.line_to((w / 2.0, bottom - 2.0));
    shape.line_to((w / 2.0 - 2.0, bottom));
    shape.line_to((-w / 2.0 + 2.0, bottom));
    shape.line_to((-w / 2.0, bottom - 2.0));
    shape.close();
    let mut fill = Paint::default();
    fill.set_anti_alias(true);
    fill.set_color(body);
    canvas.draw_path(&shape.detach(), &fill);

    // 夹身上沿的金属铰链。
    let mut wire = Paint::default();
    wire.set_anti_alias(true);
    wire.set_color(metal);
    wire.set_style(skia_safe::PaintStyle::Stroke);
    wire.set_stroke_width(1.2);
    wire.set_stroke_cap(skia_safe::PaintCap::Round);
    wire.set_stroke_join(skia_safe::PaintJoin::Round);
    canvas.draw_line(
        (-w / 2.0 + 3.0, top + 2.6),
        (w / 2.0 - 3.0, top + 2.6),
        &wire,
    );
    canvas.draw_circle((-w / 2.0 + 3.0, top + 2.6), 1.1, &wire);
    canvas.draw_circle((w / 2.0 - 3.0, top + 2.6), 1.1, &wire);

    // 两侧折下来的长尾手柄：贴着夹身外沿，形成细长的金属线框。
    let span = w / 2.0 + 3.2;
    let mut left = PathBuilder::new();
    left.move_to((-w / 2.0 + 2.0, top + 4.8));
    left.line_to((-span, top + 8.0));
    left.line_to((-span, bottom - 5.5));
    left.line_to((-w / 2.0 + 1.6, bottom - 2.0));
    canvas.draw_path(&left.detach(), &wire);
    let mut right = PathBuilder::new();
    right.move_to((w / 2.0 - 2.0, top + 4.8));
    right.line_to((span, top + 8.0));
    right.line_to((span, bottom - 5.5));
    right.line_to((w / 2.0 - 1.6, bottom - 2.0));
    canvas.draw_path(&right.detach(), &wire);

    // 左沿一点高光、右沿一道暗边，让黑色夹身有金属折面。
    let mut shine = Paint::default();
    shine.set_anti_alias(true);
    shine.set_color(Color::from_argb(56, 255, 255, 255));
    canvas.draw_rrect(
        RRect::new_rect_xy(
            Rect::from_xywh(-w / 2.0 + 2.3, top + 5.0, 1.3, bottom - top - 10.0),
            0.6,
            0.6,
        ),
        &shine,
    );
    let mut edge = Paint::default();
    edge.set_anti_alias(true);
    edge.set_color(Color::from_argb(80, 0, 0, 0));
    canvas.draw_rect(
        Rect::from_xywh(w / 2.0 - 2.0, top + 5.0, 0.9, bottom - top - 10.0),
        &edge,
    );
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
    let dark = scene.theme.surface.relative_luminance() < 0.5;
    canvas.scale((scale, scale));
    let lw = width as f32 / scale;
    let lh = height as f32 / scale;
    canvas.save();
    canvas.translate((0.0, scene.page_shift + scene.slide));

    // 风：鼠标在面板里时绳子左右缓慢漂，像被一阵风推着走。
    // 0.9 rad/s ≈ 7 秒一个来回；前 0.8 秒把幅度渐入，避免一到就跳。
    let wind = scene.wind;
    let ramp = wind_ramp(wind);
    let gust = wind_gust(wind);
    let (anchor_l, anchor_r) = anchors(lw);
    let span = (anchor_r - anchor_l).max(1.0);
    // 绳子：一条从导航栏垂下来、中段下坠的线，带一点投影。
    let rope: Vec<(f32, f32)> = (0..=64)
        .map(|i| {
            let u = i as f32 / 64.0;
            let x = anchor_l + span * u;
            let lift = if scene.wind.is_some() {
                gust * 3.0 * (std::f32::consts::PI * u).sin() * ramp
            } else {
                0.0
            };
            (x + wind_at(lw, x, wind), rope_y(lw, x) - lift)
        })
        .collect();
    let mut shadow = Paint::default();
    shadow.set_anti_alias(true);
    shadow.set_color(Color::from_argb(45, 0, 0, 0));
    shadow.set_stroke_width(3.0);
    shadow.set_mask_filter(MaskFilter::blur(skia_safe::BlurStyle::Normal, 2.5, None));
    let draw = |canvas: &Canvas, paint: &Paint| {
        for pair in rope.windows(2) {
            canvas.draw_line(pair[0], pair[1], paint);
        }
    };
    draw(canvas, &shadow);

    let mut line = Paint::default();
    line.set_anti_alias(true);
    line.set_color(if dark {
        Color::from_argb(200, 244, 244, 248)
    } else {
        Color::from_argb(195, 112, 114, 122)
    });
    line.set_stroke_width(1.6);
    draw(canvas, &line);

    // 两个挂钩：小圆头 + 一小段竖杆，说明绳是从导航栏下沿垂下来的。
    let (hook_l, hook_r) = (rope[0], *rope.last().unwrap_or(&rope[0]));
    let mut hook = Paint::default();
    hook.set_anti_alias(true);
    hook.set_color(if dark {
        Color::from_argb(210, 236, 236, 242)
    } else {
        Color::from_argb(200, 118, 120, 128)
    });
    hook.set_style(skia_safe::PaintStyle::Stroke);
    hook.set_stroke_width(3.0);
    for x in [hook_l.0, hook_r.0] {
        canvas.draw_line((x, -2.0), (x, 6.0), &hook);
        canvas.draw_circle((x, 8.0), 3.0, &hook);
    }

    let mut layout = layout(lw, lh, scene.items.len(), scene.card);
    if let Some(centers) = scene.centers {
        place_cards(&mut layout, centers);
    }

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
        let (dx, dangle) = sway_at(card.index, wind);
        // 被挤掉的第一张：绕夹子往下翻，边掉边淡出。
        let drop = if card.index == scene.drop_index {
            scene.drop.map(|t| t.clamp(0.0, 1.0))
        } else {
            None
        };
        if let Some(t) = drop {
            // 整张卡一起淡出：后面的绘制全落在这一层里。
            canvas.save_layer_alpha(None, ((1.0 - t) * 255.0) as u32);
        }
        // 卡片跟着绳的横漂一起上下微调，夹子才不会脱绳。
        let rope_dx = wind_at(lw, card.center.0, wind);
        let dy = rope_y(lw, card.center.0 + rope_dx) - rope_y(lw, card.center.0);
        let pivot_y = -ch / 2.0 - 10.0;
        if let Some(t) = drop {
            canvas.translate((0.0, t * t * 260.0));
        }
        canvas.translate((card.center.0 + rope_dx + dx, card.center.1 + dy + pivot_y));
        // 绕夹子摆动：上端钉住，照片像钟摆一样在下面左右摇。
        canvas.rotate(card.angle + dangle + drop.map_or(0.0, |t| t * 24.0), None);
        canvas.translate((0.0, -pivot_y));
        let rect = Rect::from_xywh(-cw / 2.0, -ch / 2.0, cw, ch);

        // 投影：悬停时更重、更散。
        let mut blur = Paint::default();
        blur.set_anti_alias(true);
        blur.set_color(Color::from_argb(if hovered { 70 } else { 45 }, 0, 0, 0));
        blur.set_mask_filter(MaskFilter::blur(
            skia_safe::BlurStyle::Normal,
            if hovered { 9.0 } else { 5.0 },
            None,
        ));
        canvas.draw_rrect(
            RRect::new_rect_xy(
                Rect::from_xywh(rect.left() + 1.0, rect.top() + 4.0, cw, ch),
                3.0,
                3.0,
            ),
            &blur,
        );

        if let Some(image) = item.image {
            // 白相框
            let mut frame = Paint::default();
            frame.set_anti_alias(true);
            frame.set_color(if hovered {
                Color::WHITE
            } else {
                Color::from_argb(245, 252, 252, 254)
            });
            canvas.draw_rrect(RRect::new_rect_xy(rect, 3.0, 3.0), &frame);

            // 照片本体：居中裁剪，铺满白边以内。
            let inner = Rect::from_xywh(
                rect.left() + FRAME,
                rect.top() + FRAME,
                cw - FRAME * 2.0,
                ch - FRAME * 2.0,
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
                    skia_safe::SamplingOptions::from(skia_safe::CubicResampler::mitchell()),
                    &Paint::default(),
                );
                if drop.is_some() {
                    canvas.restore();
                }
                canvas.restore();
            }

            // 长尾夹：夹身跨过绳，夹口咬住相框上沿。
            draw_peg(canvas, ch, dark);
        } else if item.add {
            // 「＋」卡：虚线感的浅纸，中间一个大加号，点它新建便签。
            let mut paper = Paint::default();
            paper.set_anti_alias(true);
            let accent = skia_color(scene.theme.accent);
            paper.set_color(Color::from_argb(
                if hovered { 120 } else { 78 },
                accent.r(),
                accent.g(),
                accent.b(),
            ));
            canvas.draw_rrect(RRect::new_rect_xy(rect, 3.0, 3.0), &paper);
            let mut edge = Paint::default();
            edge.set_anti_alias(true);
            edge.set_color(Color::from_argb(
                if hovered { 160 } else { 110 },
                accent.r(),
                accent.g(),
                accent.b(),
            ));
            edge.set_stroke_width(1.2);
            canvas.draw_rrect(RRect::new_rect_xy(rect, 3.0, 3.0), &edge);
            let plus = ui_font(24.0, false);
            let mut ink = Paint::default();
            ink.set_anti_alias(true);
            ink.set_color(Color::from_argb(210, accent.r(), accent.g(), accent.b()));
            let w = plus.measure_str("+", None).0;
            text_at(canvas, "+", &plus, -w / 2.0, 8.0, &ink);
        } else {
            // 便签：一张纸，不装相框。网址卡在左沿加一道强调色，一眼能和普通文字分开。
            let mut paper = Paint::default();
            paper.set_anti_alias(true);
            let base = if dark {
                Color::from_argb(255, 52, 54, 62)
            } else {
                Color::from_argb(255, 255, 247, 219)
            };
            paper.set_color(if hovered {
                if dark {
                    Color::from_argb(255, 62, 64, 74)
                } else {
                    Color::from_argb(255, 255, 250, 226)
                }
            } else {
                base
            });
            canvas.draw_rrect(RRect::new_rect_xy(rect, 3.0, 3.0), &paper);
            if item.link {
                let mut edge = Paint::default();
                edge.set_anti_alias(true);
                edge.set_color(skia_color(scene.theme.accent));
                canvas.draw_rrect(
                    RRect::new_rect_xy(Rect::from_xywh(rect.left(), rect.top(), 3.0, ch), 1.5, 1.5),
                    &edge,
                );
            }
            // 夹子同款。
            draw_peg(canvas, ch, dark);

            // 笔记卡：首行做标题，后面的内容才是正文；网址卡把域名当标题，
            // 路径 / 查询串放在下面。这样一叠卡里不用逐行读也能分清主题。
            let (title, body_text) = if item.link {
                let title = link_host(item.text).unwrap_or_else(|| "链接".to_string());
                let body_text = link_path(item.text);
                (title, body_text)
            } else {
                split_title_body(item.text)
            };
            let pad = 9.0;
            let left = rect.left() + pad + if item.link { 3.0 } else { 0.0 };
            let limit = cw - pad * 2.0 - if item.link { 3.0 } else { 0.0 };
            let top = rect.top() + pad;
            let bottom = rect.bottom() - 15.0;
            let title_font = ui_font(if cw < 108.0 { 11.0 } else { 12.0 }, true);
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
                text_at(canvas, &shown, &title_font, left, top + 13.0, &title_color);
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

        // 标签：相框底下单独一行小字，悬停时换成强调色。
        let mut label = Paint::default();
        label.set_anti_alias(true);
        label.set_color(if hovered {
            skia_color(scene.theme.accent)
        } else {
            skia_color(scene.theme.text_secondary)
        });
        let font = ui_font(10.0, false);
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

        // 悬停时左上角冒出叉号：删掉这张、绳上重排。
        if hovered {
            let (cxx, cyy) = (-cw / 2.0 + CLOSE_INSET, -ch / 2.0 + CLOSE_INSET);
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
    canvas.restore();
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
    fn hits_follow_the_wind() {
        let lw = 980.0;
        let wind = Some(1.5);
        let layout = layout(lw, 300.0, 1, CARD_W);
        let card = &layout.cards[0];
        let (w, h) = (card.rect.width(), card.rect.height());
        let (cx, cy, angle) = card_place(card, lw, wind);
        // 叉号在卡片本地坐标的左上角，按当前风相位转回屏幕。
        let (lx, ly) = (-w / 2.0 + CLOSE_INSET, -h / 2.0 + CLOSE_INSET);
        let rad = angle.to_radians();
        let (sx, sy) = (
            cx + lx * rad.cos() - ly * rad.sin(),
            cy + lx * rad.sin() + ly * rad.cos(),
        );
        assert_eq!(hit_close_at(&layout, lw, wind, sx, sy), Some(0));
        assert_eq!(hit_at(&layout, lw, wind, cx, cy), Some(0));
    }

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
    fn empty_strip_has_no_cards() {
        let layout = layout(980.0, 300.0, 0, CARD_W);
        assert!(layout.cards.is_empty());
    }

    #[test]
    fn hit_finds_the_card_under_the_pointer() {
        let layout = layout(980.0, 300.0, 4, CARD_W);
        let card = layout.cards[1];
        assert_eq!(hit(&layout, card.center.0, card.center.1), Some(1));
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
