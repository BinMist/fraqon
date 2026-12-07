//! 贴图窗口的渲染：把一张裁剪帧按缩放画进窗口缓冲。
//!
//! 刻意不用 `OverlayRenderer`——那个是给全屏覆盖层用的（蒙版、准星、选区），
//! 贴图窗只需要「一张图 + 一圈边框」，共用会带来一堆永远走不到的分支。
//!
//! 缓冲是 BGRA8888 的 `u32` 数组，与 `fraqon-app::present::Presenter` 对齐。

use fraqon_capture::Frame;
use fraqon_ui::{Color, Theme};
use skia_safe::{
    AlphaType, ColorType, Data, FilterMode, ImageInfo, Paint, PaintStyle, Rect, SamplingOptions,
};

/// 把 `frame` 铺满整块缓冲。
///
/// `theme` 只用来画边框：贴图压在任意背景上，没有边框在浅色底上会糊掉。
pub fn render_pin(buffer: &mut [u32], width: u32, height: u32, frame: &Frame, theme: Theme) {
    if width == 0 || height == 0 {
        return;
    }
    let expected = width as usize * height as usize;
    if buffer.len() < expected {
        return;
    }

    let info = ImageInfo::new(
        (width as i32, height as i32),
        ColorType::BGRA8888,
        AlphaType::Premul,
        None,
    );
    // SAFETY: 缓冲是 `u32`（无填充、对齐强于 u8），按字节视图重解释安全；
    // 长度按 `u32::MAX` 上限裁剪后不会越界。
    let bytes = unsafe {
        std::slice::from_raw_parts_mut(buffer.as_mut_ptr().cast::<u8>(), buffer.len() * 4)
    };
    let Some(mut surface) =
        skia_safe::surfaces::wrap_pixels(&info, bytes, width as usize * 4, None)
    else {
        return;
    };
    let canvas = surface.canvas();
    canvas.clear(skia_safe::Color::TRANSPARENT);

    let (sw, sh) = (frame.size.width as i32, frame.size.height as i32);
    if sw > 0 && sh > 0 {
        let src_info = ImageInfo::new((sw, sh), ColorType::RGBA8888, AlphaType::Unpremul, None);
        let data = Data::new_copy(&frame.rgba);
        if let Some(image) = skia_safe::images::raster_from_data(&src_info, data, sw as usize * 4) {
            let mut paint = Paint::default();
            paint.set_anti_alias(true);
            canvas.draw_image_rect_with_sampling_options(
                &image,
                None,
                Rect::from_wh(width as f32, height as f32),
                SamplingOptions::from(FilterMode::Linear),
                &paint,
            );
        }
    }

    // 1px 边框：贴着缓冲内沿画，缩放到 4x 时也不会被裁掉。
    let mut border = Paint::default();
    border.set_anti_alias(false);
    border.set_style(PaintStyle::Stroke);
    border.set_stroke_width(1.0);
    border.set_color(skia_to_color(theme.border));
    canvas.draw_rect(
        Rect::from_ltrb(0.5, 0.5, width as f32 - 0.5, height as f32 - 0.5),
        &border,
    );
}

fn skia_to_color(color: Color) -> skia_safe::Color {
    skia_safe::Color::from_argb(color.a, color.r, color.g, color.b)
}
