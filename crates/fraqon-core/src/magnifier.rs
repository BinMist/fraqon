//! 放大镜：选框期间在光标旁放大像素，顺带读色。
//!
//! 纯几何 + 纯格式化，绘制在 `fraqon-overlay` 里做。坐标都是逻辑点，
//! 「取哪块像素」由调用方换算成物理像素。

use crate::geometry::{Logical, Point, Rect, Size};

/// 放大倍数。整数倍才能让像素格对齐，别用 8.5 这种。
pub const ZOOM: f32 = 10.0;
/// 面板边长（逻辑点）。
pub const PANEL: f64 = 126.0;
/// 面板与光标的间距。
pub const GAP: f64 = 16.0;

/// 一次放大的落位结果。
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Magnifier {
    /// 面板在视口里的位置（逻辑点）。
    pub panel: Rect<Logical>,
    /// 面板内容取自画布的哪一块（逻辑点）。
    pub source: Rect<Logical>,
    pub zoom: f32,
}

/// 算放大镜落在哪：默认在光标右下，贴边就翻到另一侧。
///
/// `viewport` 是覆盖层尺寸（逻辑点），让面板永远留在屏幕内。
pub fn layout(cursor: Point<Logical>, viewport: Size, zoom: f32) -> Magnifier {
    let zoom = if zoom.is_normal() && zoom >= 1.0 {
        zoom
    } else {
        ZOOM
    };
    let half = PANEL / f64::from(zoom) / 2.0;
    let side = PANEL;

    let mut left = cursor.x + GAP;
    if left + side + GAP > viewport.width {
        left = cursor.x - GAP - side;
    }
    let mut top = cursor.y + GAP;
    if top + side + GAP > viewport.height {
        top = cursor.y - GAP - side;
    }
    // 屏幕比面板还窄时把面板贴左上，别让它跑到负坐标去。
    let left = left.max(GAP).min((viewport.width - side - GAP).max(GAP));
    let top = top.max(GAP).min((viewport.height - side - GAP).max(GAP));

    Magnifier {
        panel: Rect::new(left, top, side, side),
        source: Rect::new(cursor.x - half, cursor.y - half, half * 2.0, half * 2.0),
        zoom,
    }
}

/// 把 RGBA 缓冲里的一点取成 `(r, g, b)`。
pub fn rgb_at(
    rgba: &[u8],
    width: usize,
    height: usize,
    x: usize,
    y: usize,
) -> Option<(u8, u8, u8)> {
    if x >= width || y >= height {
        return None;
    }
    let i = (y * width + x) * 4;
    Some((*rgba.get(i)?, *rgba.get(i + 1)?, *rgba.get(i + 2)?))
}

/// 把 RGBA 缓冲里的一点格式化成 `#RRGGBB`。
///
/// 越界返回 `None`——放大镜贴在屏幕边缘时源矩形一定会出血。
pub fn hex_at(rgba: &[u8], width: usize, height: usize, x: usize, y: usize) -> Option<String> {
    let (r, g, b) = rgb_at(rgba, width, height, x, y)?;
    Some(format!("#{r:02X}{g:02X}{b:02X}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn viewport() -> Size {
        Size::new(1512.0, 982.0)
    }

    #[test]
    fn sits_bottom_right_of_cursor() {
        let m = layout(Point::new(300.0, 300.0), viewport(), ZOOM);
        assert_eq!(m.panel.left(), 300.0 + GAP);
        assert_eq!(m.panel.top(), 300.0 + GAP);
        assert_eq!(m.panel.size.width, PANEL);
    }

    #[test]
    fn flips_at_right_and_bottom_edges() {
        let m = layout(Point::new(1480.0, 960.0), viewport(), ZOOM);
        assert!(m.panel.right() < 1480.0, "右侧不够应翻到左边");
        assert!(m.panel.bottom() < 960.0, "底部不够应翻到上面");
        assert!(m.panel.right() <= 1512.0 && m.panel.bottom() <= 982.0);
    }

    #[test]
    fn source_is_centered_on_cursor() {
        let m = layout(Point::new(400.0, 400.0), viewport(), ZOOM);
        assert_eq!(m.source.center(), Point::new(400.0, 400.0));
        let expected = PANEL / f64::from(ZOOM);
        assert!((m.source.size.width - expected).abs() < 1e-9);
    }

    #[test]
    fn degenerate_zoom_falls_back() {
        let m = layout(Point::new(10.0, 10.0), viewport(), 0.0);
        assert_eq!(m.zoom, ZOOM);
    }

    #[test]
    fn hex_formats_and_rejects_out_of_bounds() {
        let buf = vec![0u8, 128, 255, 255];
        assert_eq!(hex_at(&buf, 1, 1, 0, 0).as_deref(), Some("#0080FF"));
        assert_eq!(hex_at(&buf, 1, 1, 1, 0), None);
        assert_eq!(hex_at(&buf, 1, 1, 0, 1), None);
    }
}
