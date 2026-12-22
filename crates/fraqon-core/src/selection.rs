//! 选区状态机。
//!
//! 只描述"用户正在框选什么"，不关心怎么绘制、怎么抓屏。

use crate::geometry::{Global, Logical, Point, Rect};

/// 选区交互阶段。
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Phase {
    /// 没有任何选区。
    Idle,
    /// 已按下但未移动（区分"点选窗口"与"拖拽框选"）。
    Pressed { anchor: Point<Logical> },
    /// 正在拖拽。
    Dragging {
        anchor: Point<Logical>,
        current: Point<Logical>,
    },
    /// 已确认的选区（撤销后回到这里）。
    Committed(Rect<Logical>),
}

/// 拖拽超过这个逻辑距离才算框选，否则视为点击。
pub const DRAG_THRESHOLD: f64 = 4.0;

#[derive(Debug)]
pub struct SelectionMachine {
    phase: Phase,
    /// 吸附到的预置矩形（窗口 / UI 元素），拖拽开始后失效。
    snap: Option<Rect<Logical>>,
    /// 锁定长宽比（宽 / 高）。`None` 为自由比例。
    aspect: Option<f64>,
}

impl Default for SelectionMachine {
    fn default() -> Self {
        Self::new()
    }
}

impl SelectionMachine {
    pub fn new() -> Self {
        Self {
            phase: Phase::Idle,
            snap: None,
            aspect: None,
        }
    }

    /// 锁定长宽比（宽 / 高）。数字键 0–9 对应 iShot 的十档：
    /// 0 自由、1 1:1、2 2:3、3 3:4、4 4:5、5 5:7、6 9:16、7 16:9、8 3:2、9 4:3。
    pub fn set_aspect(&mut self, aspect: Option<f64>) {
        self.aspect = aspect.filter(|a| a.is_finite() && *a > 0.0);
        if let Phase::Dragging { anchor, current } = self.phase
            && let Some(aspect) = self.aspect
        {
            let adjusted = fit_aspect(anchor, current, aspect);
            self.phase = Phase::Dragging {
                anchor,
                current: adjusted,
            };
        }
    }

    pub fn aspect(&self) -> Option<f64> {
        self.aspect
    }

    pub fn phase(&self) -> Phase {
        self.phase
    }

    /// 设置当前光标下的吸附目标（未开始拖拽时生效）。
    pub fn set_snap(&mut self, rect: Option<Rect<Logical>>) {
        if matches!(self.phase, Phase::Idle | Phase::Pressed { .. }) {
            self.snap = rect;
        }
    }

    pub fn snap(&self) -> Option<Rect<Logical>> {
        self.snap
    }

    pub fn press(&mut self, at: Point<Logical>) {
        self.phase = Phase::Pressed { anchor: at };
    }

    /// 返回当前应当预览的选区。
    pub fn drag_to(&mut self, at: Point<Logical>) -> Option<Rect<Logical>> {
        match self.phase {
            Phase::Pressed { anchor } => {
                if anchor.distance_to(at) < DRAG_THRESHOLD {
                    return None;
                }
                self.snap = None;
                let current = self
                    .aspect
                    .map_or(at, |aspect| fit_aspect(anchor, at, aspect));
                self.phase = Phase::Dragging { anchor, current };
                Some(Rect::from_points(anchor, current))
            }
            Phase::Dragging { anchor, .. } => {
                let current = self
                    .aspect
                    .map_or(at, |aspect| fit_aspect(anchor, at, aspect));
                self.phase = Phase::Dragging { anchor, current };
                Some(Rect::from_points(anchor, current))
            }
            _ => None,
        }
    }

    /// 松开鼠标。点选时返回吸附目标，拖拽时返回框选矩形。
    pub fn release(&mut self) -> Option<Rect<Logical>> {
        let result = match self.phase {
            Phase::Pressed { .. } => self.snap.take(),
            Phase::Dragging { anchor, current } => {
                let rect = Rect::from_points(anchor, current);
                (!rect.is_empty()).then_some(rect)
            }
            Phase::Committed(rect) => Some(rect),
            Phase::Idle => None,
        };
        if let Some(rect) = result {
            self.phase = Phase::Committed(rect);
        } else {
            self.phase = Phase::Idle;
        }
        result
    }

    pub fn cancel(&mut self) {
        self.phase = Phase::Idle;
        self.snap = None;
        self.aspect = None;
    }
}

/// 把光标点收进固定比例：以拖拽跨度较大的一边为准，另一边按比例补齐。
fn fit_aspect(anchor: Point<Logical>, at: Point<Logical>, aspect: f64) -> Point<Logical> {
    let dx = at.x - anchor.x;
    let dy = at.y - anchor.y;
    let sx = if dx < 0.0 { -1.0 } else { 1.0 };
    let sy = if dy < 0.0 { -1.0 } else { 1.0 };
    let width = dx.abs().max(dy.abs() * aspect);
    let height = width / aspect;
    Point::new(anchor.x + sx * width, anchor.y + sy * height)
}

/// 已有选区改比例时，保持中心不动，把短边补齐到目标比例；超出屏幕就
/// 整体等比缩小，避免选区被顶出边界。
pub fn refit_aspect(
    rect: Rect<Logical>,
    aspect: Option<f64>,
    bounds: Rect<Logical>,
) -> Rect<Logical> {
    let Some(aspect) = aspect.filter(|a| a.is_finite() && *a > 0.0) else {
        return rect;
    };
    if rect.size.width <= 0.0 || rect.size.height <= 0.0 {
        return rect;
    }
    let center = rect.center();
    let cx = center.x;
    let cy = center.y;
    let half_w = (cx - bounds.left()).min(bounds.right() - cx).max(1.0);
    let half_h = (cy - bounds.top()).min(bounds.bottom() - cy).max(1.0);
    let max_w = half_w * 2.0;
    let max_h = half_h * 2.0;

    let mut width = rect.size.width.min(max_w);
    let mut height = width / aspect;
    if height > max_h {
        height = max_h;
        width = height * aspect;
    }
    Rect::new(cx - width / 2.0, cy - height / 2.0, width, height)
}

/// 把逻辑选区投影到 [`Global`] 空间。
pub fn to_global(rect: Rect<Logical>, display_origin: Point<Global>) -> Rect<Global> {
    Rect::new(
        display_origin.x + rect.left(),
        display_origin.y + rect.top(),
        rect.size.width,
        rect.size.height,
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn click_without_drag_selects_snapped_window() {
        let mut m = SelectionMachine::new();
        let window = Rect::<Logical>::new(40.0, 40.0, 300.0, 200.0);
        m.set_snap(Some(window));
        m.press(Point::new(50.0, 50.0));
        assert_eq!(m.release(), Some(window));
        assert!(matches!(m.phase(), Phase::Committed(_)));
    }

    #[test]
    fn drag_below_threshold_does_not_start_selection() {
        let mut m = SelectionMachine::new();
        m.press(Point::new(10.0, 10.0));
        assert_eq!(m.drag_to(Point::new(12.0, 11.0)), None);
        assert!(matches!(m.phase(), Phase::Pressed { .. }));
    }

    #[test]
    fn drag_returns_live_rect_before_release() {
        let mut m = SelectionMachine::new();
        m.press(Point::new(10.0, 10.0));
        let live = m.drag_to(Point::new(110.0, 60.0)).unwrap();
        assert_eq!(live, Rect::new(10.0, 10.0, 100.0, 50.0));
        assert_eq!(m.release(), Some(live));
    }

    #[test]
    fn aspect_locks_drag_to_requested_ratio() {
        let mut m = SelectionMachine::new();
        m.set_aspect(Some(16.0 / 9.0));
        m.press(Point::new(10.0, 10.0));
        let live = m.drag_to(Point::new(330.0, 120.0)).unwrap();
        assert!((live.size.width / live.size.height - 16.0 / 9.0).abs() < 1e-9);
        assert_eq!(live.left(), 10.0);
        assert_eq!(live.top(), 10.0);
        let released = m.release().unwrap();
        assert!((released.size.width / released.size.height - 16.0 / 9.0).abs() < 1e-9);
    }

    #[test]
    fn free_ratio_keeps_cursor_shape() {
        let mut m = SelectionMachine::new();
        m.set_aspect(None);
        m.press(Point::new(10.0, 10.0));
        let live = m.drag_to(Point::new(110.0, 60.0)).unwrap();
        assert_eq!(live, Rect::new(10.0, 10.0, 100.0, 50.0));
    }

    #[test]
    fn cancel_clears_everything() {
        let mut m = SelectionMachine::new();
        m.press(Point::new(0.0, 0.0));
        m.drag_to(Point::new(80.0, 80.0));
        m.cancel();
        assert_eq!(m.phase(), Phase::Idle);
    }

    #[test]
    fn refit_aspect_keeps_center_and_stays_in_bounds() {
        let bounds = Rect::<Logical>::new(0.0, 0.0, 1000.0, 800.0);
        let rect = Rect::<Logical>::new(400.0, 300.0, 200.0, 100.0);
        let fitted = refit_aspect(rect, Some(1.0), bounds);
        assert_eq!(fitted.center().x, 500.0);
        assert_eq!(fitted.center().y, 350.0);
        assert!((fitted.size.width - fitted.size.height).abs() < 1e-9);
        assert!(fitted.right() <= bounds.right());
        assert!(fitted.bottom() <= bounds.bottom());

        let tall = refit_aspect(rect, Some(0.5), bounds);
        assert!(tall.bottom() <= bounds.bottom());
        assert!(tall.top() >= bounds.top());
        assert!((tall.size.width / tall.size.height - 0.5).abs() < 1e-9);

        assert_eq!(refit_aspect(rect, None, bounds), rect);
    }

    #[test]
    fn local_rect_maps_into_global_with_display_origin() {
        let rect = Rect::<Logical>::new(100.0, 100.0, 50.0, 50.0);
        let g = to_global(rect, Point::new(-1512.0, 0.0));
        assert_eq!(g.left(), -1412.0);
        assert_eq!(g.size.width, 50.0);
    }
}
