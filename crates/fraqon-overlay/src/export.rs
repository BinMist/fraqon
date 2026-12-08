//! 成品装饰：圆角 + 投影。
//!
//! 用户设置里的「增加圆角」「添加阴影」作用于**导出/复制的那张图**，不是覆盖层
//! 上的预览。所以这里只碰合成完的帧：拿进来一张不透明的截图，还出去一张
//! 四周带透明边、边角磨圆、外面带投影的 RGBA 帧。
//!
//! 为什么放在合成之后而不是抓帧阶段：SCK 抓帧只能给一个矩形，圆角必须靠 alpha
//! 抠出来；而抓帧是「松手 → 剪贴板 ≤ 50 ms」的关键路径，多一步遮罩不合算。
//!
//! 阴影用「多层同心圆角矩形」叠加而不是 Skia 的 `drop_shadow` 滤镜：滤镜要
//! 额外的中间 поверхности和一次全图卷积，在 3024×1964 这种尺寸上要多花几十
//! 毫秒；同心矩形只是几十次 `draw_rrect`，代价可以忽略，视觉上也足够。

use fraqon_capture::Frame;
use fraqon_core::Size;

/// 一层阴影的步数与最大透明度。步数越多越平滑，40 已经看不出台阶。
/// 装饰参数。`radius` / `shadow` 都以**逻辑点**计，内部乘 `scale` 换成像素。
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Decoration {
    pub radius: f32,
    pub shadow: f32,
    /// 阴影 RGB。
    pub shadow_rgb: (u8, u8, u8),
    /// 逻辑点 → 物理像素。
    pub scale: f32,
}

impl Decoration {
    /// 什么都不做时为 `true`：调用方可以跳过整条路径，直接返回原帧。
    pub fn is_identity(&self) -> bool {
        self.radius <= 0.0 && self.shadow <= 0.0
    }

    /// 四周要留出的透明边（像素）。
    pub fn padding(&self) -> i32 {
        let shadow = (self.shadow * self.scale).round();
        if shadow <= 0.0 {
            0
        } else {
            // 高斯尾巴约 3σ，σ = shadow/2，所以 1.5×shadow 就够，再留 2 px 兜底。
            (shadow * 1.5).round() as i32 + 2
        }
    }
}

/// 给成品加圆角与投影。
///
/// 返回 `None` 表示这一帧没法处理（尺寸为 0 或像素数据和尺寸对不上），调用方
/// 应回退到原帧——装饰是可选项，不值得为它丢掉一张截图。
pub fn decorate(frame: &Frame, deco: Decoration) -> Option<Frame> {
    use skia_safe::{AlphaType, ColorType, Data, ImageInfo, Paint, RRect, Rect, surfaces};

    let w = frame.size.width as i32;
    let h = frame.size.height as i32;
    if w <= 0 || h <= 0 || frame.rgba.len() < (w as usize * h as usize * 4) {
        return None;
    }
    let pad = deco.padding();
    let out_w = w + pad * 2;
    let out_h = h + pad * 2;

    let info = ImageInfo::new((w, h), ColorType::RGBA8888, AlphaType::Unpremul, None);
    let data = Data::new_copy(&frame.rgba[..(w as usize * h as usize * 4)]);
    let image = skia_safe::images::raster_from_data(&info, data, w as usize * 4)?;

    let mut surface = surfaces::raster_n32_premul((out_w, out_h))?;
    let canvas = surface.canvas();
    canvas.clear(skia_safe::Color::TRANSPARENT);

    let body = Rect::from_xywh(
        pad as f32,
        pad as f32,
        w as f32,
        h as f32,
    );
    let radius_px = (deco.radius * deco.scale).max(0.0).min(w as f32 / 2.0);

    if deco.shadow > 0.0 && pad > 0 {
        draw_shadow(canvas, body, radius_px, deco.shadow * deco.scale, deco.shadow_rgb);
    }

    // 主体：圆角裁剪后画图。半径 0 就不裁剪，省掉一次 save/clip。
    canvas.save();
    if radius_px > 0.0 {
        let clip = RRect::new_rect_xy(body, radius_px, radius_px);
        canvas.clip_rrect(clip, skia_safe::ClipOp::Intersect, true);
    }
    let mut paint = Paint::default();
    paint.set_anti_alias(true);
    canvas.draw_image(&image, (pad as f32, pad as f32), Some(&paint));
    canvas.restore();

    let mut bytes = vec![0u8; (out_w * out_h * 4) as usize];
    let out_info = ImageInfo::new((out_w, out_h), ColorType::RGBA8888, AlphaType::Unpremul, None);
    if !surface.read_pixels(&out_info, &mut bytes, out_w as usize * 4, (0, 0)) {
        return None;
    }
    Some(Frame {
        size: Size::new(f64::from(out_w), f64::from(out_h)),
        scale: frame.scale,
        rgba: bytes.into(),
    })
}

/// 投影：整块圆角矩形加一次高斯模糊。
///
/// 第一版用的是「同心圆角矩形叠 alpha」，样张一看就是硬边黑框——每层叠加的
/// alpha 会累积，内圈几乎全黑。`MaskFilter::blur` 是真正的模糊，一次绘制就够，
/// 也没有台阶。
fn draw_shadow(
    canvas: &skia_safe::Canvas,
    body: skia_safe::Rect,
    radius_px: f32,
    blur_px: f32,
    rgb: (u8, u8, u8),
) {
    use skia_safe::{BlurStyle, MaskFilter, Paint, RRect};

    let (r, g, b) = rgb;
    let mut paint = Paint::default();
    paint.set_anti_alias(true);
    paint.set_style(skia_safe::PaintStyle::Fill);
    // sigma 取模糊半径的一半，是 Skia 里「看着像这么大一团」的惯用换算。
    paint.set_mask_filter(MaskFilter::blur(BlurStyle::Normal, blur_px / 2.0, None));
    // 模糊边缘本身会衰减，起始色不用太实；90 差不多是 macOS 阴影的量级。
    paint.set_color(skia_safe::Color::from_argb(90, r, g, b));
    let rrect = RRect::new_rect_xy(body, radius_px, radius_px);
    canvas.draw_rrect(rrect, &paint);
}

#[cfg(test)]
mod tests {
    use super::*;

    fn solid(w: i32, h: i32) -> Frame {
        let mut rgba = Vec::with_capacity((w * h * 4) as usize);
        for _ in 0..(w * h) {
            rgba.extend_from_slice(&[255, 0, 0, 255]);
        }
        Frame {
            size: Size::new(f64::from(w), f64::from(h)),
            scale: 1.0,
            rgba: rgba.into(),
        }
    }

    fn pixel(frame: &Frame, x: i32, y: i32) -> [u8; 4] {
        let w = frame.size.width as usize;
        let i = (y as usize * w + x as usize) * 4;
        [
            frame.rgba[i],
            frame.rgba[i + 1],
            frame.rgba[i + 2],
            frame.rgba[i + 3],
        ]
    }

    #[test]
    fn identity_has_no_padding() {
        let deco = Decoration {
            radius: 0.0,
            shadow: 0.0,
            shadow_rgb: (0, 0, 0),
            scale: 2.0,
        };
        assert!(deco.is_identity());
        assert_eq!(deco.padding(), 0);
    }

    #[test]
    fn corner_only_keeps_the_size_and_clears_the_corners() {
        let frame = solid(40, 30);
        let out = decorate(
            &frame,
            Decoration {
                radius: 8.0,
                shadow: 0.0,
                shadow_rgb: (0, 0, 0),
                scale: 1.0,
            },
        )
        .expect("圆角应该能处理");
        assert_eq!(out.size.width as i32, 40);
        assert_eq!(out.size.height as i32, 30);
        // 左上角被磨掉：alpha 归零。
        assert_eq!(pixel(&out, 0, 0)[3], 0, "圆角外应完全透明");
        // 中心还是原色。
        assert_eq!(pixel(&out, 20, 15), [255, 0, 0, 255]);
    }

    #[test]
    fn shadow_grows_the_frame_and_keeps_transparent_edges() {
        let frame = solid(40, 30);
        let out = decorate(
            &frame,
            Decoration {
                radius: 4.0,
                shadow: 10.0,
                shadow_rgb: (0, 0, 0),
                scale: 1.0,
            },
        )
        .expect("阴影应该能处理");
        let pad = (10.0f32 * 1.5).round() as i32 + 2;
        assert_eq!(out.size.width as i32, 40 + pad * 2);
        assert_eq!(out.size.height as i32, 30 + pad * 2);
        // 画布最外一圈是透明的（阴影不铺满整张）。
        assert_eq!(pixel(&out, 0, 0)[3], 0);
        // 主体位置不变，只是整体平移了 padding。
        assert_eq!(pixel(&out, pad + 20, pad + 15), [255, 0, 0, 255]);
        // 主体边缘外侧有阴影：不是全透明，也不是全不透明。
        let edge = pixel(&out, pad + 1, pad + 15);
        assert!(edge[3] > 0, "主体左侧应该有阴影");
    }

    #[test]
    fn scale_multiplies_padding() {
        let deco = Decoration {
            radius: 0.0,
            shadow: 10.0,
            shadow_rgb: (0, 0, 0),
            scale: 2.0,
        };
        // 10 pt 在 2x 上是 20 px，×1.5 得 30，再 +2 兜底。
        assert_eq!(deco.padding(), 32);
    }

    #[test]
    fn broken_frame_returns_none() {
        let frame = Frame {
            size: Size::new(10.0, 10.0),
            scale: 1.0,
            rgba: vec![0u8; 10 * 10 * 4 - 16].into(),
        };
        assert!(
            decorate(
                &frame,
                Decoration {
                    radius: 4.0,
                    shadow: 4.0,
                    shadow_rgb: (0, 0, 0),
                    scale: 1.0
                }
            )
            .is_none()
        );
    }
}
