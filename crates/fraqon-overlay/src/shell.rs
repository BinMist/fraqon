//! 带壳截图：把一张图套进「macOS 窗口」的样子——浅色标题栏、三个圆点、
//! 圆角卡片、柔和投影，整体落在渐变背景上。
//!
//! 只做一张静态合成图，不碰窗口：输入是抓到的成品帧，输出是四周留白的
//! 新帧，随后走和普通截图一样的剪贴板/落盘路径。

use fraqon_capture::Frame;
use fraqon_core::geometry::Size;
use skia_safe::{AlphaType, Color, ColorType, ImageInfo, MaskFilter, Paint, PaintStyle, RRect, Rect};
use std::sync::Arc;

const PAD_PT: f32 = 44.0;
const TITLEBAR_PT: f32 = 30.0;
const RADIUS_PT: f32 = 12.0;

/// 套壳。返回的新帧比原图大一圈，四周是渐变背景。
pub fn wrap(frame: &Frame) -> Option<Frame> {
    let scale = frame.scale as f32;
    let img_w = frame.size.width as f32;
    let img_h = frame.size.height as f32;
    let pad = PAD_PT * scale;
    let bar = TITLEBAR_PT * scale;
    let out_w = img_w + pad * 2.0;
    let out_wi = out_w.round() as u32;
    let out_hi = (img_h + bar + pad * 2.0).round() as u32;
    let out_h = out_hi as f32;
    let size = Size::new(f64::from(out_wi), f64::from(out_hi));

    let info = ImageInfo::new(
        (out_wi as i32, out_hi as i32),
        ColorType::RGBA8888,
        AlphaType::Premul,
        None,
    );
    let mut pixels = vec![0u8; out_wi as usize * out_hi as usize * 4];
    // SAFETY: `Vec<u8>` 连续，长度按 width*height*4 分配。
    let bytes = unsafe {
        std::slice::from_raw_parts_mut(pixels.as_mut_ptr().cast::<u8>(), pixels.len())
    };
    let mut surface = skia_safe::surfaces::wrap_pixels(&info, bytes, out_wi as usize * 4, None)?;
    let canvas = surface.canvas();

    // 1. 背景：上浅下深的两个色块拼出来，够用还不用碰渐变 shader。
    let mut backdrop = Paint::default();
    backdrop.set_color(Color::from_rgb(236, 239, 244));
    canvas.draw_rect(Rect::from_wh(out_w, out_h), &backdrop);
    backdrop.set_color(Color::from_rgb(215, 221, 231));
    canvas.draw_rect(Rect::from_xywh(0.0, out_h * 0.55, out_w, out_h * 0.45), &backdrop);

    // 2. 卡片：投影 + 圆角白底。
    let card = Rect::from_xywh(pad, pad, img_w, img_h + bar);
    let rrect = RRect::new_rect_xy(card, RADIUS_PT * scale, RADIUS_PT * scale);
    let mut shadow = Paint::default();
    shadow.set_anti_alias(true);
    shadow.set_color(Color::from_argb(90, 20, 26, 40));
    shadow.set_mask_filter(MaskFilter::blur(skia_safe::BlurStyle::Normal, 18.0 * scale, None));
    canvas.draw_rrect(
        RRect::new_rect_xy(
            Rect::from_xywh(pad, pad + 10.0 * scale, img_w, img_h + bar),
            RADIUS_PT * scale,
            RADIUS_PT * scale,
        ),
        &shadow,
    );
    let mut white = Paint::default();
    white.set_anti_alias(true);
    white.set_style(PaintStyle::Fill);
    white.set_color(Color::WHITE);
    canvas.draw_rrect(rrect, &white);

    // 3. 标题栏三个圆点。
    let dot = 6.0 * scale;
    let dot_y = pad + (bar - dot) / 2.0;
    for (index, color) in [(255, 95, 86), (255, 189, 46), (39, 201, 63)].into_iter().enumerate() {
        let mut paint = Paint::default();
        paint.set_anti_alias(true);
        paint.set_color(Color::from_rgb(color.0, color.1, color.2));
        canvas.draw_circle(
            (pad + 16.0 * scale + (dot + 8.0 * scale) * index as f32, dot_y + dot / 2.0),
            dot / 2.0,
            &paint,
        );
    }

    // 4. 截图本身：裁进卡片下半部分。
    let data = skia_safe::Data::new_copy(&frame.rgba);
    let image = skia_safe::images::raster_from_data(
        &ImageInfo::new(
            (img_w as i32, img_h as i32),
            ColorType::RGBA8888,
            AlphaType::Unpremul,
            None,
        ),
        data,
        img_w as usize * 4,
    )?;
    canvas.save();
    canvas.clip_rrect(
        RRect::new_rect_xy(
            Rect::from_xywh(pad, pad + bar, img_w, img_h),
            RADIUS_PT * scale,
            RADIUS_PT * scale,
        ),
        skia_safe::ClipOp::Intersect,
        true,
    );
    canvas.draw_image(&image, (pad, pad + bar), None);
    canvas.restore();

    drop(surface);
    Some(Frame {
        size,
        scale: frame.scale,
        rgba: Arc::from(pixels),
    })
}
