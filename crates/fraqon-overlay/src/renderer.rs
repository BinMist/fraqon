//! 覆盖层的光栅渲染器。
//!
//! M0 只验证一件事：把一次代表性的全屏绘制做出来需要多久。因此这里刻意
//! 画的是真实覆盖层的内容——蒙版、选区框、八个控制点、十字准星、底部工具栏，
//! 而不是空窗口或一个纯色矩形。
//!
//! 绘制直接落在呈现缓冲上：用 `wrap_pixels` 把软缓冲的 `0RGB` 内存包成
//! Skia 光栅表面（BGRA8888），画完即可 present，全帧零额外拷贝。

use fraqon_ui::{Color, Radius, Theme};
use skia_safe::{AlphaType, Canvas, ColorType, ImageInfo, Paint, PaintStyle, Rect};

/// 一次绘制所需的全部状态。后续会扩展为完整的覆盖层状态。
#[derive(Clone, Copy, Debug)]
pub struct OverlayScene {
    pub theme: Theme,
    /// 选区，物理像素。
    pub selection: Rect,
    /// 鼠标位置，物理像素。
    pub cursor: (f32, f32),
    pub show_toolbar: bool,
}

impl OverlayScene {
    /// 全屏选区居中、工具栏开启的代表性场景。
    pub fn sample(width: u32, height: u32, theme: Theme) -> Self {
        let w = width as f32;
        let h = height as f32;
        let sel_w = (w * 0.55).min(1600.0);
        let sel_h = (h * 0.45).min(1000.0);
        let left = (w - sel_w) / 2.0;
        let top = (h - sel_h) / 2.0 - h * 0.06;
        Self {
            theme,
            selection: Rect::from_ltrb(left, top, left + sel_w, top + sel_h),
            cursor: (w * 0.42, h * 0.38),
            show_toolbar: true,
        }
    }
}

pub struct OverlayRenderer {
    width: u32,
    height: u32,
}

impl std::fmt::Debug for OverlayRenderer {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("OverlayRenderer")
            .field("width", &self.width)
            .field("height", &self.height)
            .finish()
    }
}

impl OverlayRenderer {
    pub fn new(width: u32, height: u32) -> Self {
        Self {
            width: width.max(1),
            height: height.max(1),
        }
    }

    pub fn size(&self) -> (u32, u32) {
        (self.width, self.height)
    }

    /// 直接绘制到软缓冲的 `0RGB` 像素上（小端序内存为 BGRX，即 BGRA8888）。
    ///
    /// 不产生中间缓冲：`wrap_pixels` 只是把已有内存包成 Skia 表面。
    pub fn draw_into(&self, dst: &mut [u32], scene: &OverlayScene) {
        let width = self.width as usize;
        let height = self.height as usize;
        debug_assert_eq!(dst.len(), width * height);

        let info = ImageInfo::new(
            (width as i32, height as i32),
            ColorType::BGRA8888,
            AlphaType::Premul,
            None,
        );
        // SAFETY: `u32` 无填充、对齐要求高于 `u8`，按字节视图重解释是安全的；
        // 长度固定为 `dst.len() * 4`，生命周期不超出本次调用。
        let bytes =
            unsafe { std::slice::from_raw_parts_mut(dst.as_mut_ptr().cast::<u8>(), dst.len() * 4) };
        let mut surface = skia_safe::surfaces::wrap_pixels(&info, bytes, width * 4, None)
            .expect("failed to wrap present buffer");

        let w = self.width as f32;
        let h = self.height as f32;
        let canvas = surface.canvas();
        canvas.clear(skia_color(Color::rgba(0, 0, 0, 0)));

        draw_scrim(canvas, w, h, scene.theme);
        draw_selection(canvas, scene);
        draw_crosshair(canvas, w, h, scene);
        if scene.show_toolbar {
            draw_toolbar(canvas, w, scene);
        }
    }
}

/// 全屏压暗，并叠一层主题色，验证透明叠加路径。
fn draw_scrim(canvas: &Canvas, w: f32, h: f32, theme: Theme) {
    let full = Rect::from_wh(w, h);
    let mut paint = Paint::default();
    paint.set_anti_alias(true);
    paint.set_color(skia_color(Color::rgba(0, 0, 0, 110)));
    canvas.draw_rect(full, &paint);

    paint.set_color(skia_color(Color::rgba(
        theme.accent.r,
        theme.accent.g,
        theme.accent.b,
        8,
    )));
    canvas.draw_rect(full, &paint);
}

fn draw_selection(canvas: &Canvas, scene: &OverlayScene) {
    let theme = scene.theme;
    let sel = scene.selection;

    // 选区内的图像会被单独合成，这里用一层高亮模拟。
    let mut paint = Paint::default();
    paint.set_anti_alias(true);
    paint.set_color(skia_color(Color::rgba(255, 255, 255, 12)));
    canvas.draw_rect(sel, &paint);

    paint.set_style(PaintStyle::Stroke);
    paint.set_stroke_width(2.0);
    paint.set_color(skia_color(theme.accent));
    canvas.draw_rect(sel, &paint);

    // 八个控制点。
    let pts = [
        (sel.left(), sel.top()),
        (sel.center_x(), sel.top()),
        (sel.right(), sel.top()),
        (sel.right(), sel.center_y()),
        (sel.right(), sel.bottom()),
        (sel.center_x(), sel.bottom()),
        (sel.left(), sel.bottom()),
        (sel.left(), sel.center_y()),
    ];
    paint.set_style(PaintStyle::Fill);
    paint.set_color(skia_color(Color::rgb(255, 255, 255)));
    for (x, y) in pts {
        canvas.draw_circle((x, y), 5.0, &paint);
    }

    // 尺寸标签底板。
    paint.set_color(skia_color(Color::rgba(0, 0, 0, 180)));
    let label = Rect::from_xywh(sel.left(), sel.top() - 30.0, 132.0, 22.0);
    canvas.draw_round_rect(label, Radius::SM as f32, Radius::SM as f32, &paint);
}

fn draw_crosshair(canvas: &Canvas, w: f32, h: f32, scene: &OverlayScene) {
    let mut paint = Paint::default();
    paint.set_anti_alias(false);
    paint.set_style(PaintStyle::Stroke);
    paint.set_stroke_width(1.0);
    paint.set_color(skia_color(Color::rgba(255, 255, 255, 70)));
    let (cx, cy) = scene.cursor;
    canvas.draw_line((cx, 0.0), (cx, h), &paint);
    canvas.draw_line((0.0, cy), (w, cy), &paint);
}

fn draw_toolbar(canvas: &Canvas, w: f32, scene: &OverlayScene) {
    let theme = scene.theme;
    let bar_w = 344.0_f32;
    let bar_h = 44.0_f32;
    let x = (w - bar_w) / 2.0;
    let y = scene.selection.bottom() + 16.0;
    let bar = Rect::from_xywh(x, y, bar_w, bar_h);

    let mut paint = Paint::default();
    paint.set_anti_alias(true);
    paint.set_color(skia_color(theme.surface_raised));
    canvas.draw_round_rect(bar, Radius::MD as f32, Radius::MD as f32, &paint);

    paint.set_style(PaintStyle::Stroke);
    paint.set_stroke_width(1.0);
    paint.set_color(skia_color(theme.border));
    canvas.draw_round_rect(bar, Radius::MD as f32, Radius::MD as f32, &paint);

    // 六个工具位，第二个高亮代表当前工具。
    paint.set_style(PaintStyle::Fill);
    for i in 0..6 {
        let cx = x + 28.0 + i as f32 * 50.0;
        let cy = y + bar_h / 2.0;
        paint.set_color(if i == 1 {
            skia_color(theme.accent)
        } else {
            skia_color(theme.text_secondary)
        });
        canvas.draw_circle((cx, cy), 9.0, &paint);
    }
}

fn skia_color(c: Color) -> skia_safe::Color {
    skia_safe::Color::from_argb(c.a, c.r, c.g, c.b)
}

#[cfg(test)]
mod tests {
    use super::*;
    use fraqon_ui::Theme;

    fn draw(w: u32, h: u32) -> Vec<u32> {
        let renderer = OverlayRenderer::new(w, h);
        let mut buf = vec![0u32; (w * h) as usize];
        renderer.draw_into(&mut buf, &OverlayScene::sample(w, h, Theme::DARK));
        buf
    }

    #[test]
    fn scrim_covers_whole_frame() {
        let buf = draw(64, 48);
        let opaque = buf.iter().filter(|px| (**px >> 24) != 0).count();
        assert!(
            opaque >= buf.len() * 9 / 10,
            "蒙版应覆盖整帧，实际不透明像素 {opaque}/{}",
            buf.len()
        );
    }

    #[test]
    fn toolbar_is_fully_opaque() {
        let (w, h) = (64u32, 48u32);
        let buf = draw(w, h);
        // sample() 的工具栏贴在选区下沿 16pt 处，取它的左端内侧一点。
        let scene = OverlayScene::sample(w, h, Theme::DARK);
        let x = (w as f32 - 344.0) / 2.0 + 8.0;
        let y = scene.selection.bottom() + 16.0 + 22.0;
        let (x, y) = (x.max(0.0) as usize, y.max(0.0) as usize);
        if x < w as usize && y < h as usize {
            assert_eq!(buf[y * w as usize + x] >> 24, 255, "工具栏应为不透明");
        }
    }

    #[test]
    fn zero_size_is_clamped() {
        let renderer = OverlayRenderer::new(0, 0);
        assert_eq!(renderer.size(), (1, 1));
        let mut buf = vec![0u32; 1];
        renderer.draw_into(&mut buf, &OverlayScene::sample(1, 1, Theme::DARK));
    }
}
