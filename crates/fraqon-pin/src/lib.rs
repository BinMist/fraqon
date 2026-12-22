//! 贴图窗口的状态与几何。
//!
//! 一个贴图 = 一张不可变的裁剪帧 + 一组显示参数。缩放只改窗口尺寸并重采样，
//! 原帧永远不动，所以放大再缩小不会累积模糊。
//!
//! 坐标约定：贴图窗的尺寸用**逻辑点**；帧尺寸是**物理像素**，两者靠
//! `image_scale`（抓帧时的 backing scale）换算。

use fraqon_core::{Point, Size};

/// 缩放上下限。下限放到 10% 是为了「贴一张整屏当参考」时不至于铺满屏幕。
pub const MIN_ZOOM: f32 = 0.1;
pub const MAX_ZOOM: f32 = 4.0;
/// 一次滚轮缩放的比例。
pub const ZOOM_STEP: f32 = 1.1;

/// 透明度下限。再低就基本看不见了，留个「几乎透明但能找回来」的档位。
pub const MIN_OPACITY: f32 = 0.2;
/// 一次透明度调整的步长（`[` / `]` 键、⌥+滚轮、点按钮都走它）。
pub const OPACITY_STEP: f32 = 0.1;

/// 贴图坐标（逻辑点）。
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub struct Logical;

/// 一张贴图的显示状态。
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PinState {
    /// 显示缩放，1.0 表示按逻辑点 1:1。
    zoom: f32,
    /// 不透明度，1.0 = 完全不透明。
    opacity: f32,
    /// 屏幕坐标（左上原点、全局逻辑点）。
    origin: Point<Logical>,
}

impl PinState {
    pub fn new(origin: Point<Logical>) -> Self {
        Self {
            zoom: 1.0,
            opacity: 1.0,
            origin,
        }
    }

    pub fn zoom(&self) -> f32 {
        self.zoom
    }

    pub fn opacity(&self) -> f32 {
        self.opacity
    }

    pub fn origin(&self) -> Point<Logical> {
        self.origin
    }

    pub fn set_origin(&mut self, origin: Point<Logical>) {
        self.origin = origin;
    }

    /// 设一个绝对不透明度，夹到 `[MIN_OPACITY, 1.0]`；值没变就不必重绘。
    pub fn set_opacity(&mut self, opacity: f32) -> bool {
        let next = opacity.clamp(MIN_OPACITY, 1.0);
        if (next - self.opacity).abs() < 0.001 {
            return false;
        }
        self.opacity = next;
        true
    }

    /// 按步长增减透明度，返回是否真的变了。`steps` 为负就是往透明走。
    pub fn opacity_by_step(&mut self, steps: f32) -> bool {
        self.set_opacity(self.opacity + steps * OPACITY_STEP)
    }

    /// 按滚轮方向缩放，返回是否真的变了（到边界就不必重绘）。
    pub fn zoom_by_step(&mut self, steps: f32) -> bool {
        let next = (self.zoom * ZOOM_STEP.powf(steps)).clamp(MIN_ZOOM, MAX_ZOOM);
        if (next - self.zoom).abs() < f32::EPSILON {
            return false;
        }
        self.zoom = next;
        true
    }

    /// 窗口该多大（逻辑点）：帧物理像素 ÷ 抓帧比例 × 显示缩放。
    pub fn window_size(&self, frame: Size, image_scale: f64) -> Size {
        let scale = if image_scale > 0.0 { image_scale } else { 1.0 };
        Size::new(
            frame.width / scale * f64::from(self.zoom),
            frame.height / scale * f64::from(self.zoom),
        )
    }

    /// 呈现缓冲该多大（物理像素）。按 `ceil` 取整，避免右/下边缘留缝。
    pub fn buffer_size(&self, frame: Size, image_scale: f64) -> (u32, u32) {
        let scale = if image_scale > 0.0 { image_scale } else { 1.0 };
        let logical = self.window_size(frame, image_scale);
        // 先收到 0.001 再 ceil：f32 的 1.1 存成 1.10000002，600 × 1.1 × 2 会算成
        // 1320.0001，直接 ceil 会多出 1 像素的透明边。
        let w = (logical.width * scale * 1000.0).round() / 1000.0;
        let h = (logical.height * scale * 1000.0).round() / 1000.0;
        (w.ceil().max(1.0) as u32, h.ceil().max(1.0) as u32)
    }
}

/// 以光标为锚点缩放：图片上被指到的那一点保持不动，窗口向四周长/收。
///
/// `anchor` 是光标在窗口内相对左上角的逻辑坐标。旧实现固定左上角，
/// 放大时图往右下跑，和 iShot 的「滚轮放大光标下的内容」手感不一样。
pub fn zoom_anchor(
    origin: Point<Logical>,
    old: Size,
    new: Size,
    anchor: Point<Logical>,
) -> Point<Logical> {
    let rx = if old.width > 0.0 {
        (anchor.x / old.width).clamp(0.0, 1.0)
    } else {
        0.5
    };
    let ry = if old.height > 0.0 {
        (anchor.y / old.height).clamp(0.0, 1.0)
    } else {
        0.5
    };
    Point::new(
        origin.x + anchor.x - new.width * rx,
        origin.y + anchor.y - new.height * ry,
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn origin() -> Point<Logical> {
        Point::new(100.0, 200.0)
    }

    fn frame() -> Size {
        Size::new(1200.0, 800.0)
    }

    #[test]
    fn default_zoom_is_one_to_one() {
        let pin = PinState::new(origin());
        assert_eq!(pin.window_size(frame(), 2.0), Size::new(600.0, 400.0));
        assert_eq!(pin.buffer_size(frame(), 2.0), (1200, 800));
    }

    #[test]
    fn zoom_in_grows_window_and_buffer() {
        let mut pin = PinState::new(origin());
        assert!(pin.zoom_by_step(1.0));
        let size = pin.window_size(frame(), 2.0);
        assert!((size.width - 660.0).abs() < 0.01, "实际 {}", size.width);
        assert_eq!(pin.buffer_size(frame(), 2.0), (1320, 880));
    }

    #[test]
    fn zoom_is_clamped_and_reports_no_change_at_bounds() {
        let mut pin = PinState::new(origin());
        for _ in 0..200 {
            pin.zoom_by_step(1.0);
        }
        assert!((pin.zoom() - MAX_ZOOM).abs() < f32::EPSILON);
        assert!(!pin.zoom_by_step(1.0), "已经在最大值上，不该再变");

        for _ in 0..400 {
            pin.zoom_by_step(-1.0);
        }
        assert!((pin.zoom() - MIN_ZOOM).abs() < f32::EPSILON);
        assert!(!pin.zoom_by_step(-1.0));
    }

    #[test]
    fn buffer_size_rounds_up_to_cover_edges() {
        let mut pin = PinState::new(origin());
        pin.zoom_by_step(1.0); // 1.1
        // 1001 / 2.0 * 1.1 * 2.0 = 1101.1 → 向上取整
        let (w, _) = pin.buffer_size(Size::new(1001.0, 10.0), 2.0);
        assert_eq!(w, 1102);
    }

    #[test]
    fn opacity_clamps_at_both_ends() {
        let mut pin = PinState::new(origin());
        assert!(pin.set_opacity(0.0));
        assert!((pin.opacity() - MIN_OPACITY).abs() < f32::EPSILON);
        assert!(pin.set_opacity(2.0));
        assert!((pin.opacity() - 1.0).abs() < f32::EPSILON);
        assert!(!pin.set_opacity(1.0), "没变就不该说要重绘");
    }

    #[test]
    fn opacity_steps_accumulate_and_stop_at_the_floor() {
        let mut pin = PinState::new(origin());
        for _ in 0..20 {
            pin.opacity_by_step(-1.0);
        }
        assert!((pin.opacity() - MIN_OPACITY).abs() < f32::EPSILON);
        assert!(!pin.opacity_by_step(-1.0), "已经到底，不该再变");
        assert!(pin.opacity_by_step(1.0));
    }

    #[test]
    fn origin_is_kept_verbatim() {
        let mut pin = PinState::new(origin());
        pin.set_origin(Point::new(12.5, -3.0));
        assert_eq!(pin.origin(), Point::new(12.5, -3.0));
    }

    #[test]
    fn zoom_anchor_keeps_the_point_under_the_cursor() {
        let before = Size::new(400.0, 300.0);
        let after = Size::new(800.0, 600.0);
        // 光标在窗口中心 (200,150)，放大后窗口左上角应往左上退 200/150。
        let next = zoom_anchor(
            Point::new(100.0, 100.0),
            before,
            after,
            Point::new(200.0, 150.0),
        );
        assert_eq!(next, Point::new(-100.0, -50.0));
        // 原光标点在新窗口里的相对位置还是中心（光标全局坐标 = origin + anchor）。
        assert!((300.0 - next.x) / after.width - 0.5 < 0.0001);
        assert!((250.0 - next.y) / after.height - 0.5 < 0.0001);
    }

    #[test]
    fn zoom_anchor_at_top_left_does_not_move_window() {
        let next = zoom_anchor(
            Point::new(100.0, 100.0),
            Size::new(400.0, 300.0),
            Size::new(800.0, 600.0),
            Point::new(0.0, 0.0),
        );
        assert_eq!(next, Point::new(100.0, 100.0));
    }
}
