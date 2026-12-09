//! 录屏结束后的预览缩略图。
//!
//! 对齐 macOS 原生录屏：录完不抢前台，只在屏幕右下角浮一张小预览；
//! 点它才进入后处理，几秒不点就自己收回。这里只画，不建窗。

use skia_safe::{Image, ImageInfo, Paint, Rect, RRect};

use fraqon_ui::Color;

/// 缩略图宽度（逻辑点）。
pub const WIDTH: f32 = 160.0;
/// 缩略图高度上限，竖屏视频也不至于顶穿屏幕。
pub const MAX_HEIGHT: f32 = 120.0;
/// 关闭按钮直径。
const CLOSE: f32 = 20.0;
/// 关闭按钮距边。
const CLOSE_INSET: f32 = 6.0;
/// 圆角。
const RADIUS: f32 = 8.0;

/// 按视频比例算缩略图尺寸。
pub fn size(video: (f32, f32)) -> (f32, f32) {
    if video.0 < 1.0 || video.1 < 1.0 {
        return (WIDTH, 120.0);
    }
    let h = (WIDTH * video.1 / video.0).clamp(80.0, MAX_HEIGHT);
    (WIDTH, h)
}

/// 关闭按钮的矩形（左上角，和系统录屏预览一致）。
pub fn close_rect() -> Rect {
    Rect::from_xywh(CLOSE_INSET, CLOSE_INSET, CLOSE, CLOSE)
}

pub struct Scene<'a> {
    pub image: &'a Image,
    pub hover: bool,
}

pub fn render(dst: &mut [u32], width: usize, height: usize, scale: f32, scene: &Scene) {
    let w = width as usize;
    let h = height as usize;
    debug_assert_eq!(dst.len(), w * h);
    if w == 0 || h == 0 || dst.len() < w * h {
        return;
    }
    // 缩略图是透明窗：先擦干净，再只画圆角里的画面。
    dst.fill(0);

    let info = ImageInfo::new(
        (width as i32, height as i32),
        skia_safe::ColorType::BGRA8888,
        skia_safe::AlphaType::Premul,
        None,
    );
    let bytes =
        unsafe { std::slice::from_raw_parts_mut(dst.as_mut_ptr().cast::<u8>(), dst.len() * 4) };
    let Some(mut surface) = skia_safe::surfaces::wrap_pixels(&info, bytes, w * 4, None) else {
        return;
    };
    let canvas = surface.canvas();
    canvas.scale((scale, scale));
    let lw = width as f32 / scale;
    let lh = height as f32 / scale;

    let full = Rect::from_xywh(0.0, 0.0, lw, lh);
    let r = skia_safe::Point::new(RADIUS, RADIUS);
    let rrect = RRect::new_rect_radii(full, &[r; 4]);

    canvas.save();
    canvas.clip_rrect(rrect, skia_safe::ClipOp::Intersect, true);
    let mut paint = Paint::default();
    paint.set_anti_alias(true);
    canvas.draw_image_rect(scene.image, None, full, &paint);
    canvas.restore();

    // 系统截图缩略图有一圈细白边，深色画面上尤其明显。
    let mut stroke = Paint::default();
    stroke.set_anti_alias(true);
    stroke.set_style(skia_safe::PaintStyle::Stroke);
    stroke.set_stroke_width(1.5);
    stroke.set_color(skia_color(Color::rgba(255, 255, 255, 220)));
    canvas.draw_rrect(rrect, &stroke);

    if scene.hover {
        let close = close_rect();
        let mut fill = Paint::default();
        fill.set_anti_alias(true);
        fill.set_color(skia_color(Color::rgba(20, 20, 22, 150)));
        canvas.draw_rrect(
            RRect::new_rect_radii(
                close,
                &[skia_safe::Point::new(CLOSE / 2.0, CLOSE / 2.0); 4],
            ),
            &fill,
        );
        let center = close.center();
        let arm = CLOSE * 0.22;
        let mut x = Paint::default();
        x.set_anti_alias(true);
        x.set_color(skia_color(Color::rgb(255, 255, 255)));
        x.set_stroke_width(1.4);
        canvas.draw_line(
            (center.x - arm, center.y - arm),
            (center.x + arm, center.y + arm),
            &x,
        );
        canvas.draw_line(
            (center.x + arm, center.y - arm),
            (center.x - arm, center.y + arm),
            &x,
        );
    }
}

fn skia_color(c: Color) -> skia_safe::Color {
    skia_safe::Color::from_argb(c.a, c.r, c.g, c.b)
}
