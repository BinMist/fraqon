//! 几何与坐标空间。
//!
//! 截图工具的疑难 bug 绝大多数出在坐标换算上，所以这里用类型把四个空间分开：
//!
//! | 空间 | 含义 |
//! |---|---|
//! | [`Physical`] | 像素坐标，屏幕捕获缓冲的坐标系（每屏从 0,0 开始） |
//! | [`Logical`] | 逻辑点坐标，窗口事件（tao）给出的坐标系 |
//! | [`Global`] | 跨屏拼接坐标，主屏左上为原点，副屏在主屏左侧时为负 |
//! | [`ImageSpace`] | 裁剪后图片内部的坐标，标注图元一律存这个空间 |
//!
//! 不允许把裸 `f64` 在函数之间当作坐标传递。

use serde::{Deserialize, Serialize};
use std::marker::PhantomData;
use std::ops::{Add, Div, Mul, Sub};

macro_rules! space {
    ($($name:ident),*) => {
        $(
            #[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Default)]
            pub struct $name;
        )*
    };
}
space!(Physical, Logical, Global, ImageSpace);

/// 一个点。`S` 是它所属的坐标空间。
#[derive(Clone, Copy, Debug, PartialEq, Default, Serialize, Deserialize)]
#[serde(bound = "")]
pub struct Point<S> {
    pub x: f64,
    pub y: f64,
    #[serde(skip)]
    _space: PhantomData<S>,
}

impl<S: Copy> Point<S> {
    pub const fn new(x: f64, y: f64) -> Self {
        Self {
            x,
            y,
            _space: PhantomData,
        }
    }

    pub const fn origin() -> Self {
        Self::new(0.0, 0.0)
    }

    pub fn offset(self, dx: f64, dy: f64) -> Self {
        Self::new(self.x + dx, self.y + dy)
    }

    pub fn distance_to(self, other: Self) -> f64 {
        (self.x - other.x).hypot(self.y - other.y)
    }
}

impl<S: Copy> Add for Point<S> {
    type Output = Self;
    fn add(self, rhs: Self) -> Self {
        Self::new(self.x + rhs.x, self.y + rhs.y)
    }
}

impl<S: Copy> Sub for Point<S> {
    type Output = Self;
    fn sub(self, rhs: Self) -> Self {
        Self::new(self.x - rhs.x, self.y - rhs.y)
    }
}

impl<S: Copy> Mul<f64> for Point<S> {
    type Output = Self;
    fn mul(self, rhs: f64) -> Self {
        Self::new(self.x * rhs, self.y * rhs)
    }
}

impl<S: Copy> Div<f64> for Point<S> {
    type Output = Self;
    fn div(self, rhs: f64) -> Self {
        Self::new(self.x / rhs, self.y / rhs)
    }
}

/// 尺寸。与坐标空间无关。
#[derive(Clone, Copy, Debug, PartialEq, Default, Serialize, Deserialize)]
pub struct Size {
    pub width: f64,
    pub height: f64,
}

impl Size {
    pub const fn new(width: f64, height: f64) -> Self {
        Self { width, height }
    }

    pub fn is_empty(self) -> bool {
        self.width <= 0.0 || self.height <= 0.0
    }
}

/// 矩形，原点 + 尺寸。永远保持 `width >= 0 && height >= 0`。
#[derive(Clone, Copy, Debug, PartialEq, Default, Serialize, Deserialize)]
#[serde(bound = "")]
pub struct Rect<S> {
    pub origin: Point<S>,
    pub size: Size,
}

impl<S: Copy> Rect<S> {
    /// 用两个对角点构造。反向拖拽（从右下往左上）会被自动归一化。
    pub fn from_points(a: Point<S>, b: Point<S>) -> Self {
        let x = a.x.min(b.x);
        let y = a.y.min(b.y);
        Self {
            origin: Point::new(x, y),
            size: Size::new((a.x - b.x).abs(), (a.y - b.y).abs()),
        }
    }

    pub fn new(x: f64, y: f64, width: f64, height: f64) -> Self {
        Self {
            origin: Point::new(x, y),
            size: Size::new(width.abs(), height.abs()),
        }
    }

    pub fn left(&self) -> f64 {
        self.origin.x
    }
    pub fn top(&self) -> f64 {
        self.origin.y
    }
    pub fn right(&self) -> f64 {
        self.origin.x + self.size.width
    }
    pub fn bottom(&self) -> f64 {
        self.origin.y + self.size.height
    }

    pub fn is_empty(&self) -> bool {
        self.size.is_empty()
    }

    pub fn contains(&self, p: Point<S>) -> bool {
        p.x >= self.left() && p.x < self.right() && p.y >= self.top() && p.y < self.bottom()
    }

    pub fn center(&self) -> Point<S> {
        Point::new(
            self.origin.x + self.size.width / 2.0,
            self.origin.y + self.size.height / 2.0,
        )
    }

    pub fn intersection(&self, other: &Self) -> Option<Self> {
        let left = self.left().max(other.left());
        let top = self.top().max(other.top());
        let right = self.right().min(other.right());
        let bottom = self.bottom().min(other.bottom());
        if right <= left || bottom <= top {
            None
        } else {
            Some(Self::new(left, top, right - left, bottom - top))
        }
    }

    pub fn intersection_or_empty(&self, other: &Self) -> Self {
        self.intersection(other)
            .unwrap_or_else(|| Self::new(0.0, 0.0, 0.0, 0.0))
    }

    pub fn union(&self, other: &Self) -> Self {
        if self.is_empty() {
            return *other;
        }
        if other.is_empty() {
            return *self;
        }
        let left = self.left().min(other.left());
        let top = self.top().min(other.top());
        let right = self.right().max(other.right());
        let bottom = self.bottom().max(other.bottom());
        Self::new(left, top, right - left, bottom - top)
    }

    pub fn expand_to_include(&mut self, p: Point<S>) {
        *self = self.union(&Self::new(p.x, p.y, 0.0, 0.0));
    }

    pub fn translate(&self, dx: f64, dy: f64) -> Self {
        Self {
            origin: self.origin.offset(dx, dy),
            size: self.size,
        }
    }

    /// 以 `at` 为中心摆一块 `width × height` 的矩形，再整体夹进 `bounds`。
    ///
    /// 预设区域截图用它：光标在屏幕边缘时块不能骑到屏幕外，只能往里贴。
    /// 块比 `bounds` 还大时缩到 `bounds` 的尺寸。
    pub fn centered_at(at: Point<S>, width: f64, height: f64, bounds: Self) -> Self {
        let w = width.min(bounds.size.width);
        let h = height.min(bounds.size.height);
        let x = (at.x - w / 2.0).clamp(bounds.left(), bounds.right() - w);
        let y = (at.y - h / 2.0).clamp(bounds.top(), bounds.bottom() - h);
        Self::new(x, y, w, h)
    }

    pub fn inset(&self, by: f64) -> Self {
        let w = (self.size.width - by * 2.0).max(0.0);
        let h = (self.size.height - by * 2.0).max(0.0);
        Self::new(self.left() + by, self.top() + by, w, h)
    }

    /// 对齐到整数像素，并保证至少 1×1。用于把逻辑选区落到物理像素上。
    pub fn snapped(&self) -> Self {
        let left = self.left().floor();
        let top = self.top().floor();
        let right = self.right().ceil();
        let bottom = self.bottom().ceil();
        Self::new(left, top, (right - left).max(1.0), (bottom - top).max(1.0))
    }
}

/// 单个显示器的空间描述。
///
/// `origin_global` 是该屏左上角在 [`Global`] 空间中的位置，`scale` 是 backing scale factor。
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct DisplaySpace {
    pub origin_global: Point<Global>,
    pub scale: f64,
}

impl DisplaySpace {
    pub const fn new(origin_global: Point<Global>, scale: f64) -> Self {
        Self {
            origin_global,
            scale,
        }
    }

    /// 全局坐标 → 该屏物理像素（缓冲内坐标）。
    pub fn global_to_buffer(&self, p: Point<Global>) -> Point<Physical> {
        Point::new(
            (p.x - self.origin_global.x) * self.scale,
            (p.y - self.origin_global.y) * self.scale,
        )
    }

    /// 该屏物理像素 → 全局坐标。
    pub fn buffer_to_global(&self, p: Point<Physical>) -> Point<Global> {
        Point::new(
            p.x / self.scale + self.origin_global.x,
            p.y / self.scale + self.origin_global.y,
        )
    }

    /// 全局矩形 → 该屏缓冲内的物理矩形，并裁剪到屏幕范围内。
    pub fn crop_from_global(
        &self,
        rect: Rect<Global>,
        buffer_size: Size,
    ) -> Option<Rect<Physical>> {
        let a = self.global_to_buffer(rect.origin);
        let b = self.global_to_buffer(Point::new(rect.right(), rect.bottom()));
        let local = Rect::from_points(a, b);
        let bounds = Rect::<Physical>::new(0.0, 0.0, buffer_size.width, buffer_size.height);
        local.intersection(&bounds).map(|r| r.snapped())
    }
}

/// 把跨屏全局选区裁剪出的图片坐标换算成 [`ImageSpace`]。
///
/// 图片的左下角为图片自身的原点，所以这里只是把全局矩形平移到图片原点。
pub fn to_image_space(rect: Rect<Global>) -> Rect<ImageSpace> {
    Rect::new(0.0, 0.0, rect.size.width, rect.size.height)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn preset_block_centers_on_the_cursor() {
        let bounds = Rect::<Logical>::new(0.0, 0.0, 1512.0, 982.0);
        let rect = Rect::centered_at(Point::new(700.0, 500.0), 400.0, 300.0, bounds);
        assert_eq!(rect.size.width, 400.0);
        assert_eq!(rect.size.height, 300.0);
        assert_eq!(rect.center(), Point::new(700.0, 500.0));
    }

    #[test]
    fn preset_block_is_pushed_inside_near_the_edges() {
        let bounds = Rect::<Logical>::new(0.0, 0.0, 1512.0, 982.0);
        let top_left = Rect::centered_at(Point::new(10.0, 10.0), 400.0, 300.0, bounds);
        assert_eq!(top_left.left(), 0.0);
        assert_eq!(top_left.top(), 0.0);
        let bottom_right = Rect::centered_at(Point::new(1500.0, 970.0), 400.0, 300.0, bounds);
        assert_eq!(bottom_right.right(), 1512.0);
        assert_eq!(bottom_right.bottom(), 982.0);
    }

    #[test]
    fn retina_single_display_maps_global_to_double_pixels() {
        let display = DisplaySpace::new(Point::<Global>::origin(), 2.0);
        let p = display.global_to_buffer(Point::new(100.0, 50.0));
        assert_eq!(p, Point::<Physical>::new(200.0, 100.0));
    }

    #[test]
    fn secondary_display_left_of_main_has_negative_global_origin() {
        let secondary = DisplaySpace::new(Point::new(-1512.0, 0.0), 2.0);
        let p = secondary.global_to_buffer(Point::new(-1450.0, 10.0));
        assert_eq!(p, Point::<Physical>::new(124.0, 20.0));
        let back = secondary.buffer_to_global(p);
        assert_eq!(back, Point::<Global>::new(-1450.0, 10.0));
    }

    #[test]
    fn mixed_scale_displays_do_not_drift() {
        let main = DisplaySpace::new(Point::new(0.0, 0.0), 2.0);
        let external = DisplaySpace::new(Point::new(1512.0, 0.0), 1.0);
        let g = Point::<Global>::new(1600.0, 300.0);
        assert_eq!(main.buffer_to_global(main.global_to_buffer(g)), g);
        assert_eq!(external.buffer_to_global(external.global_to_buffer(g)), g);
        assert_eq!(
            external.global_to_buffer(g),
            Point::<Physical>::new(88.0, 300.0)
        );
    }

    #[test]
    fn reverse_drag_is_normalized() {
        let r = Rect::<Logical>::from_points(Point::new(400.0, 300.0), Point::new(100.0, 50.0));
        assert_eq!(r, Rect::new(100.0, 50.0, 300.0, 250.0));
    }

    #[test]
    fn crop_clamps_selection_to_display_bounds() {
        let display = DisplaySpace::new(Point::new(0.0, 0.0), 2.0);
        let selection = Rect::<Global>::new(1700.0, 1050.0, 200.0, 200.0);
        let cropped = display
            .crop_from_global(selection, Size::new(3456.0, 2234.0))
            .unwrap();
        assert_eq!(cropped.left(), 3400.0);
        assert_eq!(cropped.top(), 2100.0);
        assert_eq!(cropped.right(), 3456.0);
        assert_eq!(cropped.bottom(), 2234.0);
    }

    #[test]
    fn selection_outside_display_yields_none() {
        let display = DisplaySpace::new(Point::new(0.0, 0.0), 2.0);
        let selection = Rect::<Global>::new(5000.0, 5000.0, 100.0, 100.0);
        assert!(
            display
                .crop_from_global(selection, Size::new(3456.0, 2234.0))
                .is_none()
        );
    }

    #[test]
    fn image_space_origin_is_zero_with_selection_size() {
        let img = to_image_space(Rect::<Global>::new(-200.0, 40.0, 320.0, 180.0));
        assert_eq!(img.origin, Point::<ImageSpace>::origin());
        assert_eq!(img.size, Size::new(320.0, 180.0));
    }

    #[test]
    fn snapped_rect_never_collapses() {
        let r = Rect::<Physical>::new(10.2, 10.2, 0.0, 0.0).snapped();
        assert_eq!(r.size, Size::new(1.0, 1.0));
    }
}
