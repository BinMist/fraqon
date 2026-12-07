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
        }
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
                self.phase = Phase::Dragging {
                    anchor,
                    current: at,
                };
                Some(Rect::from_points(anchor, at))
            }
            Phase::Dragging { anchor, .. } => {
                self.phase = Phase::Dragging {
                    anchor,
                    current: at,
                };
                Some(Rect::from_points(anchor, at))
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
    }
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
    fn cancel_clears_everything() {
        let mut m = SelectionMachine::new();
        m.press(Point::new(0.0, 0.0));
        m.drag_to(Point::new(80.0, 80.0));
        m.cancel();
        assert_eq!(m.phase(), Phase::Idle);
    }

    #[test]
    fn local_rect_maps_into_global_with_display_origin() {
        let rect = Rect::<Logical>::new(100.0, 100.0, 50.0, 50.0);
        let g = to_global(rect, Point::new(-1512.0, 0.0));
        assert_eq!(g.left(), -1412.0);
        assert_eq!(g.size.width, 50.0);
    }
}
