//! 贴图窗口的渲染：把一张裁剪帧按缩放画进窗口缓冲。
//!
//! 刻意不用 `OverlayRenderer`——那个是给全屏覆盖层用的（蒙版、准星、选区），
//! 贴图窗只需要「一张图 + 一圈边框」，共用会带来一堆永远走不到的分支。
//!
//! 缓冲是 BGRA8888 的 `u32` 数组，与 `fraqon-app::present::Presenter` 对齐。

use fraqon_capture::Frame;
use fraqon_core::geometry::{Logical, Point, Rect as LogicalRect, Size};
use fraqon_ui::{Color, Theme};
use skia_safe::{
    AlphaType, Canvas, ColorType, Data, FilterMode, ImageInfo, Paint, PaintStyle, Rect,
    SamplingOptions,
};

/// 悬停控件：贴图窗没标题栏，关闭与透明度得自己长出来。
///
/// 只在鼠标进来时才画——常驻会挡住图片右上角那几像素的内容。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PinButton {
    Close,
    Opacity,
}

/// 控件的逻辑点几何（相对贴图窗左上角）。
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PinControls {
    pub close: LogicalRect<Logical>,
    pub opacity: Option<LogicalRect<Logical>>,
}

const BTN_SIZE: f64 = 20.0;
const BTN_MARGIN: f64 = 8.0;
const BTN_GAP: f64 = 6.0;
/// 窗口窄到连两个按钮都放不下时只留关闭。
const TWO_BUTTON_MIN_WIDTH: f64 = BTN_SIZE * 2.0 + BTN_GAP + BTN_MARGIN * 2.0;

/// 按窗口尺寸算出两个按钮的位置。小图只给关闭——不然按钮会把图整个盖住。
pub fn controls(size: Size) -> PinControls {
    let close_left = (size.width - BTN_MARGIN - BTN_SIZE).max(0.0);
    let close = LogicalRect::new(close_left, BTN_MARGIN, BTN_SIZE, BTN_SIZE);
    let opacity = (size.width >= TWO_BUTTON_MIN_WIDTH).then(|| {
        LogicalRect::new(
            close_left - BTN_GAP - BTN_SIZE,
            BTN_MARGIN,
            BTN_SIZE,
            BTN_SIZE,
        )
    });
    PinControls { close, opacity }
}

/// 命中测试。坐标是相对窗口左上角的逻辑点。
///
/// `show` 为假时（偏好里关掉「显示窗口按钮」）任何位置都当拖动。
pub fn hit_controls(size: Size, at: Point<Logical>, show: bool) -> Option<PinButton> {
    if !show {
        return None;
    }
    let controls = controls(size);
    let inside = |rect: &LogicalRect<Logical>| {
        at.x >= rect.left() && at.x < rect.right() && at.y >= rect.top() && at.y < rect.bottom()
    };
    if inside(&controls.close) {
        return Some(PinButton::Close);
    }
    controls
        .opacity
        .filter(|rect| inside(rect))
        .map(|_| PinButton::Opacity)
}

/// 把 `frame` 铺满整块缓冲，并在需要时画出悬停控件。
///
/// `theme` 只用来画边框：贴图压在任意背景上，没有边框在浅色底上会糊掉。
/// 透明度不在这里做：窗口整体透明由 `CALayer.opacity` 负责，这里只管控件。
#[allow(clippy::too_many_arguments)]
pub fn render_pin(
    buffer: &mut [u32],
    width: u32,
    height: u32,
    frame: &Frame,
    theme: Theme,
    hover: Option<PinButton>,
    opacity: f32,
    // 圆角半径（物理像素）。0 就是直角。
    radius: f32,
    // 是否画悬停控件（偏好里可关）。
    show_buttons: bool,
) {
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
    if radius > 0.0 {
        // 圆角靠裁剪做：贴图本身是位图，只有剪掉四个角才真的透出桌面。
        let rect = Rect::from_wh(width as f32, height as f32);
        canvas.clip_rrect(
            skia_safe::RRect::new_rect_xy(rect, radius, radius),
            None,
            true,
        );
    }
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

    if show_buttons && hover.is_some() {
        // 缓冲是物理像素，控件按逻辑点布局，得把 scale 传进来。
        draw_controls(canvas, width, height, frame.scale, hover, opacity);
    }
}

fn draw_controls(
    canvas: &Canvas,
    width: u32,
    height: u32,
    scale: f64,
    hover: Option<PinButton>,
    opacity: f32,
) {
    let size = Size::new(f64::from(width) / scale, f64::from(height) / scale);
    let controls = controls(size);
    let mut buttons = Vec::with_capacity(2);
    buttons.push((PinButton::Close, controls.close));
    if let Some(rect) = controls.opacity {
        buttons.push((PinButton::Opacity, rect));
    }

    for (kind, rect) in buttons {
        let rect = Rect::from_xywh(
            rect.left() as f32 * scale as f32,
            rect.top() as f32 * scale as f32,
            rect.size.width as f32 * scale as f32,
            rect.size.height as f32 * scale as f32,
        );
        let mut bg = Paint::default();
        bg.set_anti_alias(true);
        bg.set_style(PaintStyle::Fill);
        // 底衬：深色半透明，压在任意背景上都认得出这是按钮。
        bg.set_color(skia_to_color(if hover == Some(kind) {
            Color::rgba(40, 40, 40, 235)
        } else {
            Color::rgba(20, 20, 20, 180)
        }));
        canvas.draw_round_rect(rect, rect.height() / 2.0, rect.height() / 2.0, &bg);

        let mut ink = Paint::default();
        ink.set_anti_alias(true);
        ink.set_style(PaintStyle::Stroke);
        ink.set_stroke_width(1.5 * scale as f32);
        ink.set_color(skia_to_color(Color::rgba(255, 255, 255, 240)));

        match kind {
            PinButton::Close => {
                // 两条对角线，比 X 字符稳。
                let pad = 5.0 * scale as f32;
                canvas.draw_line(
                    (rect.left() + pad, rect.top() + pad),
                    (rect.right() - pad, rect.bottom() - pad),
                    &ink,
                );
                canvas.draw_line(
                    (rect.right() - pad, rect.top() + pad),
                    (rect.left() + pad, rect.bottom() - pad),
                    &ink,
                );
            }
            PinButton::Opacity => {
                // ◐：外圈 + 左半圆实心，直观表示「半透明」。
                canvas.draw_oval(rect, &ink);
                let mut fill = Paint::default();
                fill.set_anti_alias(true);
                fill.set_color(skia_to_color(Color::rgba(255, 255, 255, 150)));
                canvas.draw_arc(rect, 90.0, 180.0, false, &fill);
                // 透明度低的时候再补一道斜线，暗示「更透」。
                if opacity < 0.6 {
                    let pad = 7.0 * scale as f32;
                    canvas.draw_line(
                        (rect.left() + pad, rect.bottom() - pad),
                        (rect.right() - pad, rect.top() + pad),
                        &ink,
                    );
                }
            }
        }
    }
}

fn skia_to_color(color: Color) -> skia_safe::Color {
    skia_safe::Color::from_argb(color.a, color.r, color.g, color.b)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn controls_sit_at_the_top_right_inside_the_image() {
        let size = Size::new(300.0, 200.0);
        let controls = controls(size);
        assert_eq!(controls.close.right(), 300.0 - BTN_MARGIN);
        assert_eq!(controls.close.top(), BTN_MARGIN);
        assert_eq!(controls.close.size.width, BTN_SIZE);
        let opacity = controls.opacity.expect("300pt 宽放得下两个按钮");
        assert_eq!(opacity.right(), controls.close.left() - BTN_GAP);
        assert!(opacity.left() > 0.0);
    }

    #[test]
    fn narrow_pins_only_get_a_close_button() {
        let size = Size::new(50.0, 40.0);
        let controls = controls(size);
        assert!(controls.opacity.is_none(), "窄图放两个按钮会盖住内容");
        assert!(controls.close.right() <= 50.0);
        assert!(controls.close.left() >= 0.0);
    }

    #[test]
    fn tiny_pins_keep_the_close_button_on_screen() {
        let controls = controls(Size::new(30.0, 20.0));
        assert!(controls.close.left() >= 0.0);
        assert!(controls.close.right() <= 30.0, "按钮不该伸出窗外");
    }

    #[test]
    fn hit_controls_maps_centers_to_the_right_button() {
        let size = Size::new(300.0, 200.0);
        let controls = controls(size);
        let center = |rect: LogicalRect<Logical>| {
            Point::new(
                rect.left() + rect.size.width / 2.0,
                rect.top() + rect.size.height / 2.0,
            )
        };
        assert_eq!(
            hit_controls(size, center(controls.close), true),
            Some(PinButton::Close)
        );
        assert_eq!(
            hit_controls(size, center(controls.opacity.unwrap()), true),
            Some(PinButton::Opacity)
        );
        assert_eq!(hit_controls(size, Point::new(10.0, 10.0), true), None);
        // 关掉窗口按钮后，原来按钮的位置也当拖动（否则那里会变成死区）。
        assert_eq!(
            hit_controls(size, center(controls.close), false),
            None,
            "按钮关掉后不该再吃掉点击"
        );
    }

    #[test]
    fn narrow_pin_has_no_opacity_hit_area() {
        let size = Size::new(50.0, 40.0);
        let controls = controls(size);
        let probe = Point::new(controls.close.left() - BTN_GAP - BTN_SIZE / 2.0, 18.0);
        assert_eq!(hit_controls(size, probe, true), None);
    }
}
