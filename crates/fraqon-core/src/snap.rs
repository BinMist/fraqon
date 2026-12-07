//! 窗口吸附：从一串候选矩形里挑出「光标所在的那个窗口」。
//!
//! 候选由平台层给（macOS 是 `CGWindowListCopyWindowInfo`），这里只做纯选择，
//! 不碰任何系统接口，方便单测。

use crate::geometry::{Logical, Point, Rect};

/// 小于这个尺寸的窗口不参与吸附——菜单、气泡、提示条这类碎片会把
/// 「拖过桌面时随手一点」变成莫名其妙的小选区。
pub const MIN_SNAP_EXTENT: f64 = 24.0;

/// 这个矩形值不值得吸附。
pub fn is_snappable(rect: &Rect<Logical>) -> bool {
    !rect.is_empty() && rect.size.width >= MIN_SNAP_EXTENT && rect.size.height >= MIN_SNAP_EXTENT
}

/// 从候选里挑光标下的窗口。
///
/// 候选顺序就是合成顺序（前 → 后），**第一个命中的才是用户看见的那一层**。
/// 早先按「面积最小」挑，理由是对话框浮在主窗上、小的更精确；真机实测翻车：
/// 被完全挡住的后台窗口（比如垫在下面的文本编辑）面积更小，会被吸走，
/// 高亮框正好框住一块用户看不见的窗口。前到后的顺序天然处理了嵌套关系。
pub fn pick(candidates: &[Rect<Logical>], at: Point<Logical>) -> Option<Rect<Logical>> {
    candidates
        .iter()
        .copied()
        .find(|rect| is_snappable(rect) && rect.contains(at))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rect(x: f64, y: f64, w: f64, h: f64) -> Rect<Logical> {
        Rect::new(x, y, w, h)
    }

    #[test]
    fn picks_frontmost_containing_window() {
        let screen = rect(0.0, 0.0, 1512.0, 982.0);
        let dialog = rect(400.0, 300.0, 320.0, 200.0);
        // 前 → 后：对话框先出现，它就是用户看见的那个。
        let picked = pick(&[dialog, screen], Point::new(500.0, 400.0));
        assert_eq!(picked, Some(dialog));
    }

    #[test]
    fn frontmost_wins_over_smaller_occluded_window() {
        // 大窗口在前、小窗口在后：用户看见的是大窗口，别去吸被挡住的。
        let back_small = rect(200.0, 200.0, 200.0, 200.0);
        let front_big = rect(0.0, 0.0, 1200.0, 800.0);
        assert_eq!(
            pick(&[front_big, back_small], Point::new(300.0, 300.0)),
            Some(front_big)
        );
        // 光标不在大窗口里时才轮到后面的。
        let front_big = rect(0.0, 0.0, 100.0, 100.0);
        assert_eq!(
            pick(&[front_big, back_small], Point::new(300.0, 300.0)),
            Some(back_small)
        );
    }

    #[test]
    fn ignores_cursor_outside_every_window() {
        let a = rect(0.0, 0.0, 100.0, 100.0);
        assert_eq!(pick(&[a], Point::new(200.0, 200.0)), None);
    }

    #[test]
    fn skips_slivers() {
        let tiny = rect(10.0, 10.0, 12.0, 400.0);
        assert!(!is_snappable(&tiny));
        assert_eq!(pick(&[tiny], Point::new(15.0, 50.0)), None);
    }

    #[test]
    fn empty_candidates_is_none() {
        assert_eq!(pick(&[], Point::new(0.0, 0.0)), None);
    }
}
