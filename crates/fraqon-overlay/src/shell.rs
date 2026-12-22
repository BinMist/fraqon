//! 带壳截图：把成品套进真实设备的壳里。
//!
//! 不是只给 macOS 窗口加个标题栏：这里按机型画机身、屏幕黑边、摄像头、
//! 灵动岛 / 刘海、底部横条和支架。尺寸统一用「屏幕宽 = 1000 单位」，再按
//! 原图分辨率算缩放，所以 Retina 截图不会被降采样两次。
//!
//! 背景仍是浅灰渐变，机身投影落在背景上。`ShellModel::Auto` 按图片宽高比
//! 挑最接近的机型，避免竖图被套进 MacBook。

use fraqon_capture::Frame;
use fraqon_config::ShellModel;
use fraqon_core::geometry::Size;
use skia_safe::{
    AlphaType, BlurStyle, Canvas, ClipOp, Color, ColorType, Data, FilterMode, ImageInfo,
    MaskFilter, Paint, RRect, Rect, SamplingOptions,
};
use std::sync::Arc;

/// 屏幕宽度的抽象单位；所有机身参数都以它为准。
const SCREEN_UNITS: f32 = 1000.0;
/// 成品四周留白（单位）。
const PAD_UNITS: f32 = 64.0;

#[derive(Clone, Copy)]
struct ShellSpec {
    /// 屏幕宽高比。
    aspect: f32,
    /// 左右黑边。
    bezel_x: f32,
    /// 上黑边。
    bezel_top: f32,
    /// 下黑边 / 下巴。
    bezel_bottom: f32,
    body_radius: f32,
    screen_radius: f32,
    body: (u8, u8, u8),
    /// 屏幕四周的黑色边框。
    bezel: (u8, u8, u8),
    /// 屏幕内的刘海 / 灵动岛。
    island: Option<(f32, f32)>,
    /// 摄像头圆点直径；刘海机型不需要。
    camera: Option<f32>,
    /// 底部 Home 横条。
    home_bar: bool,
    /// 有底座（iMac / Studio Display）。
    stand: bool,
    /// 机身高光边。
    edge: (u8, u8, u8),
}

fn spec(model: ShellModel) -> ShellSpec {
    const SILVER: (u8, u8, u8) = (226, 230, 235);
    const TITANIUM: (u8, u8, u8) = (72, 73, 78);
    const BLACK: (u8, u8, u8) = (10, 11, 13);
    match model {
        // iMac 与 Studio Display 的比例一样，外形不同：iMac 下巴更厚、机身更圆。
        ShellModel::Imac24 => ShellSpec {
            aspect: 16.0 / 9.0,
            bezel_x: 14.0,
            bezel_top: 14.0,
            bezel_bottom: 118.0,
            body_radius: 26.0,
            screen_radius: 10.0,
            body: (232, 235, 239),
            bezel: BLACK,
            island: None,
            camera: Some(6.0),
            home_bar: false,
            stand: true,
            edge: (206, 211, 218),
        },
        ShellModel::StudioDisplay => ShellSpec {
            aspect: 16.0 / 9.0,
            bezel_x: 14.0,
            bezel_top: 14.0,
            bezel_bottom: 66.0,
            body_radius: 18.0,
            screen_radius: 8.0,
            body: SILVER,
            bezel: BLACK,
            island: None,
            camera: Some(7.0),
            home_bar: false,
            stand: true,
            edge: (198, 203, 210),
        },
        ShellModel::IPhone15Pro => phone_spec(393.0 / 852.0, 58.0, TITANIUM, (122, 126, 132)),
        ShellModel::IPhone16ProMax | ShellModel::IPhone17ProMax => {
            phone_spec(440.0 / 956.0, 62.0, TITANIUM, (132, 136, 142))
        }
        ShellModel::IPadPro11 => pad_spec(1668.0 / 2388.0, 42.0, SILVER),
        ShellModel::IPadPro13 => pad_spec(2064.0 / 2752.0, 44.0, SILVER),
        ShellModel::MacBookAir13 | ShellModel::MacBookPro14 | ShellModel::MacBookPro16 => {
            laptop_spec(model)
        }
        ShellModel::Auto => laptop_spec(ShellModel::MacBookPro14),
    }
}

fn phone_spec(aspect: f32, body_radius: f32, body: (u8, u8, u8), edge: (u8, u8, u8)) -> ShellSpec {
    ShellSpec {
        aspect,
        bezel_x: 16.0,
        bezel_top: 16.0,
        bezel_bottom: 16.0,
        body_radius,
        screen_radius: body_radius - 14.0,
        body,
        bezel: (8, 8, 10),
        // 灵动岛：按屏宽 1000 的比例，约 126×38。
        island: Some((286.0, 40.0)),
        camera: None,
        home_bar: true,
        stand: false,
        edge,
    }
}

fn pad_spec(aspect: f32, body_radius: f32, body: (u8, u8, u8)) -> ShellSpec {
    ShellSpec {
        aspect,
        bezel_x: 26.0,
        bezel_top: 26.0,
        bezel_bottom: 26.0,
        body_radius,
        screen_radius: 16.0,
        body,
        bezel: (8, 8, 10),
        island: None,
        camera: Some(6.5),
        home_bar: false,
        stand: false,
        edge: (198, 202, 208),
    }
}

fn laptop_spec(model: ShellModel) -> ShellSpec {
    let (notch, body, edge) = match model {
        ShellModel::MacBookAir13 => (Some((66.0, 13.0)), (232, 235, 240), (202, 207, 214)),
        ShellModel::MacBookPro16 => (Some((72.0, 14.0)), (222, 225, 230), (188, 193, 200)),
        _ => (Some((68.0, 13.0)), (226, 229, 234), (194, 199, 206)),
    };
    ShellSpec {
        aspect: 1.6,
        bezel_x: 13.0,
        bezel_top: 13.0,
        bezel_bottom: 30.0,
        body_radius: 22.0,
        screen_radius: 8.0,
        body,
        bezel: (9, 10, 12),
        island: notch,
        camera: None,
        home_bar: false,
        stand: false,
        edge,
    }
}

/// 盖一张图。`model` 为 `Auto` 时按成品比例自动挑机型。
pub fn wrap(frame: &Frame, model: ShellModel) -> Option<Frame> {
    let img_w = frame.size.width as usize;
    let img_h = frame.size.height as usize;
    if img_w < 2 || img_h < 2 || frame.rgba.len() < img_w * img_h * 4 {
        return None;
    }

    let model = model.resolve(frame.size.width as u32, frame.size.height as u32);
    let s = spec(model);
    // 图片按「屏幕宽 / 高取较小缩放」塞进屏幕，避免拉伸。
    let screen_w = SCREEN_UNITS;
    let screen_h = screen_w / s.aspect;
    let u = (img_w as f32 / screen_w).min(img_h as f32 / screen_h);
    if !u.is_finite() || u <= 0.0 {
        return None;
    }

    let pad = PAD_UNITS * u;
    let bezel_x = s.bezel_x * u;
    let bezel_top = s.bezel_top * u;
    let bezel_bottom = s.bezel_bottom * u;
    let stand_h = if s.stand { 112.0 * u } else { 0.0 };
    let body_w = screen_w * u + bezel_x * 2.0;
    let body_h = screen_h * u + bezel_top + bezel_bottom + stand_h;
    let out_w = body_w + pad * 2.0;
    let out_h = body_h + pad * 2.0;
    let out_wi = out_w.round().max(1.0) as u32;
    let out_hi = out_h.round().max(1.0) as u32;

    let info = ImageInfo::new(
        (out_wi as i32, out_hi as i32),
        ColorType::RGBA8888,
        AlphaType::Premul,
        None,
    );
    let mut pixels = vec![0u8; out_wi as usize * out_hi as usize * 4];
    // SAFETY: 连续 Vec，长度按 width*height*4 分配。
    let bytes =
        unsafe { std::slice::from_raw_parts_mut(pixels.as_mut_ptr().cast::<u8>(), pixels.len()) };
    let mut surface = skia_safe::surfaces::wrap_pixels(&info, bytes, out_wi as usize * 4, None)?;
    let canvas = surface.canvas();

    draw_backdrop(canvas, out_w, out_h);

    let body_x = pad;
    let body_y = pad;
    let body = Rect::from_xywh(body_x, body_y, body_w, body_h);
    let radius = s.body_radius * u;

    // 底座先画，机身压在上面。阴影把底座也罩进去。
    if s.stand {
        draw_shadow(canvas, body, radius, u, true);
        draw_stand(canvas, body, screen_h * u, s, u);
    } else {
        draw_shadow(canvas, body, radius, u, false);
    }

    // 机身：高光边 + 主色。
    let mut paint = Paint::default();
    paint.set_anti_alias(true);
    paint.set_color(rgb(s.edge));
    canvas.draw_rrect(
        RRect::new_rect_xy(
            Rect::from_xywh(body_x, body_y, body_w, body_h),
            radius + 1.0 * u,
            radius + 1.0 * u,
        ),
        &paint,
    );
    paint.set_color(rgb(s.body));
    canvas.draw_rrect(
        RRect::new_rect_xy(
            Rect::from_xywh(
                body_x + 1.0 * u,
                body_y + 1.0 * u,
                body_w - 2.0 * u,
                body_h - 2.0 * u,
            ),
            radius,
            radius,
        ),
        &paint,
    );

    let screen_x = body_x + bezel_x;
    let screen_y = body_y + bezel_top;
    let screen = Rect::from_xywh(screen_x, screen_y, screen_w * u, screen_h * u);

    // 屏幕外的黑边。
    paint.set_color(rgb(s.bezel));
    canvas.draw_rrect(
        RRect::new_rect_xy(
            Rect::from_xywh(
                screen_x - 2.0 * u,
                screen_y - 2.0 * u,
                screen.width() + 4.0 * u,
                screen.height() + 4.0 * u,
            ),
            (s.screen_radius + 2.0) * u,
            (s.screen_radius + 2.0) * u,
        ),
        &paint,
    );

    draw_screen(canvas, frame, screen, s, u);

    // 屏幕上的开孔：刘海 / 灵动岛，压在画面之上。
    if let Some((w, h)) = s.island {
        paint.set_color(rgb((5, 5, 7)));
        let iw = w * u;
        let ih = h * u;
        canvas.draw_rrect(
            RRect::new_rect_xy(
                Rect::from_xywh(screen_x + (screen.width() - iw) / 2.0, screen_y, iw, ih),
                10.0 * u,
                10.0 * u,
            ),
            &paint,
        );
    }
    if let Some(d) = s.camera {
        let r = d * 0.5 * u;
        paint.set_color(rgb((6, 8, 10)));
        canvas.draw_circle(
            (screen_x + screen.width() / 2.0, screen_y + 7.0 * u),
            r,
            &paint,
        );
        paint.set_color(Color::from_argb(255, 42, 48, 56));
        canvas.draw_circle(
            (screen_x + screen.width() / 2.0, screen_y + 7.0 * u),
            r * 0.46,
            &paint,
        );
    }
    if s.home_bar {
        paint.set_color(Color::from_argb(190, 255, 255, 255));
        let bw = 300.0 * u;
        let bh = 9.0 * u;
        canvas.draw_rrect(
            RRect::new_rect_xy(
                Rect::from_xywh(
                    screen_x + (screen.width() - bw) / 2.0,
                    screen_y + screen.height() - 18.0 * u,
                    bw,
                    bh,
                ),
                bh / 2.0,
                bh / 2.0,
            ),
            &paint,
        );
    }

    drop(surface);
    Some(Frame {
        size: Size::new(f64::from(out_wi), f64::from(out_hi)),
        scale: frame.scale,
        rgba: Arc::from(pixels),
    })
}

fn draw_backdrop(canvas: &Canvas, w: f32, h: f32) {
    let mut paint = Paint::default();
    paint.set_color(Color::from_rgb(238, 241, 246));
    canvas.draw_rect(Rect::from_wh(w, h), &paint);
    paint.set_color(Color::from_rgb(216, 222, 231));
    canvas.draw_rect(Rect::from_xywh(0.0, h * 0.56, w, h * 0.44), &paint);
    // 一层很淡的径向亮斑，避免背景像一张纯色纸。
    paint.set_color(Color::from_argb(36, 255, 255, 255));
    canvas.draw_circle((w * 0.25, h * 0.18), w * 0.36, &paint);
}

fn draw_shadow(canvas: &Canvas, body: Rect, radius: f32, u: f32, stand: bool) {
    let mut paint = Paint::default();
    paint.set_anti_alias(true);
    paint.set_color(Color::from_argb(92, 20, 25, 36));
    paint.set_mask_filter(MaskFilter::blur(BlurStyle::Normal, 30.0 * u, None));
    let mut rect = body;
    rect.offset((0.0, 16.0 * u));
    if stand {
        rect.outset((0.0, 26.0 * u));
    }
    canvas.draw_rrect(RRect::new_rect_xy(rect, radius, radius), &paint);
}

fn draw_stand(canvas: &Canvas, body: Rect, screen_h: f32, s: ShellSpec, u: f32) {
    let cx = body.center_x();
    let body_bottom = body.bottom();
    let mut paint = Paint::default();
    paint.set_anti_alias(true);
    paint.set_color(rgb(s.body));
    // 脖子。
    let neck_w = 150.0 * u;
    let neck_h = 48.0 * u;
    canvas.draw_rrect(
        RRect::new_rect_xy(
            Rect::from_xywh(cx - neck_w / 2.0, body_bottom - 2.0 * u, neck_w, neck_h),
            8.0 * u,
            8.0 * u,
        ),
        &paint,
    );
    // 底座：一块扁椭圆。
    let base_w = 300.0 * u;
    let base_h = 22.0 * u;
    let base_y = body_bottom + neck_h - 8.0 * u;
    let mut oval = Paint::default();
    oval.set_anti_alias(true);
    oval.set_color(rgb(s.edge));
    canvas.draw_rrect(
        RRect::new_rect_xy(
            Rect::from_xywh(cx - base_w / 2.0, base_y, base_w, base_h),
            base_h / 2.0,
            base_h / 2.0,
        ),
        &oval,
    );
    let _ = screen_h;
}

fn draw_screen(canvas: &Canvas, frame: &Frame, screen: Rect, s: ShellSpec, u: f32) {
    let img_w = frame.size.width as usize;
    let img_h = frame.size.height as usize;
    let data = Data::new_copy(&frame.rgba);
    let Some(image) = skia_safe::images::raster_from_data(
        &ImageInfo::new(
            (img_w as i32, img_h as i32),
            ColorType::RGBA8888,
            AlphaType::Unpremul,
            None,
        ),
        data,
        img_w * 4,
    ) else {
        return;
    };

    canvas.save();
    canvas.clip_rrect(
        RRect::new_rect_xy(screen, s.screen_radius * u, s.screen_radius * u),
        ClipOp::Intersect,
        true,
    );
    // 画面以外的部位用近黑底，出现比例不一致时不会露出灰块。
    let mut paint = Paint::default();
    paint.set_color(rgb((7, 8, 10)));
    canvas.draw_rect(screen, &paint);

    let fit = (screen.width() / img_w as f32).min(screen.height() / img_h as f32);
    let dw = img_w as f32 * fit;
    let dh = img_h as f32 * fit;
    let dst = Rect::from_xywh(
        screen.left() + (screen.width() - dw) / 2.0,
        screen.top() + (screen.height() - dh) / 2.0,
        dw,
        dh,
    );
    let src = Rect::from_wh(img_w as f32, img_h as f32);
    let sampling = SamplingOptions::from(FilterMode::Linear);
    canvas.draw_image_rect_with_sampling_options(
        &image,
        Some((&src, skia_safe::canvas::SrcRectConstraint::Fast)),
        dst,
        sampling,
        &paint,
    );
    canvas.restore();
}

fn rgb((r, g, b): (u8, u8, u8)) -> Color {
    Color::from_rgb(r, g, b)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn solid(width: usize, height: usize) -> Frame {
        let rgba = vec![180u8; width * height * 4];
        Frame {
            size: Size::new(width as f64, height as f64),
            scale: 2.0,
            rgba: Arc::from(rgba),
        }
    }

    #[test]
    fn wraps_landscape_into_laptop() {
        let out = wrap(&solid(1600, 1000), ShellModel::Auto).expect("壳");
        assert!(out.size.width > 1600.0);
        assert!(out.size.height > 1000.0);
        assert!(out.rgba.iter().any(|v| *v > 0));
    }

    #[test]
    fn wraps_portrait_into_phone() {
        let out = wrap(&solid(900, 1950), ShellModel::Auto).expect("壳");
        assert!(out.size.height > out.size.width);
    }

    #[test]
    fn auto_picks_phone_for_tall_image() {
        assert_eq!(ShellModel::Auto.resolve(900, 1950), ShellModel::IPhone15Pro);
    }
}
