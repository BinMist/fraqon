//! 标注模型：矩形、椭圆、箭头、文字、画笔、荧光笔、马赛克，附带撤销/重做。
//!
//! 坐标一律是**相对选区左上角的逻辑点**。这样导出时只要把画布平移到选区原点
//! 再乘 scale，覆盖层与成品用的是同一套坐标，不会出现「画在这里、存出来偏
//! 几个像素」的问题。
//!
//! 这个模块不画任何东西，也不认识 Skia；渲染在 `fraqon-overlay` 里。

use crate::geometry::{Logical, Point, Rect};

/// 当前工具。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Tool {
    Rect,
    Ellipse,
    Arrow,
    Text,
    Pen,
    Highlight,
    Mosaic,
}

impl Tool {
    pub fn label(self) -> &'static str {
        match self {
            Tool::Rect => "矩形",
            Tool::Ellipse => "椭圆",
            Tool::Arrow => "箭头",
            Tool::Text => "文字",
            Tool::Pen => "画笔",
            Tool::Highlight => "荧光笔",
            Tool::Mosaic => "马赛克",
        }
    }
}

/// 一条标注。
#[derive(Clone, Debug, PartialEq)]
pub enum Shape {
    Rect {
        rect: Rect<Logical>,
        stroke: f32,
    },
    Ellipse {
        rect: Rect<Logical>,
        stroke: f32,
    },
    /// 自由手绘。点已经按最小步长抽稀过，不会一步一个像素地堆。
    Pen {
        points: Vec<Point<Logical>>,
        stroke: f32,
    },
    /// 荧光笔：同一条折线，画的时候更粗、半透明、加法叠加。
    Highlight {
        points: Vec<Point<Logical>>,
        stroke: f32,
    },
    /// 马赛克：只记范围与块边长，像素从底图上现取，所以撤销/重做不占内存。
    Mosaic {
        rect: Rect<Logical>,
        block: f32,
    },
    Arrow {
        from: Point<Logical>,
        to: Point<Logical>,
        stroke: f32,
    },
    Text {
        origin: Point<Logical>,
        text: String,
        size: f32,
    },
}

impl Shape {
    /// 拖动范围小于这个距离就不算一条标注，避免误点留下碎屑。
    pub const MIN_EXTENT: f64 = 4.0;
}

/// 马赛克的块边长（逻辑点）。太大糊成一片，太小看不出「打码」的意图。
pub const MOSAIC_BLOCK: f32 = 9.0;
/// 画笔/荧光笔的最小采点步长。鼠标 120 Hz，全记下来一条线就是上千个点。
pub const PEN_STEP: f64 = 1.5;
/// 荧光笔的线宽。比画笔粗得多，覆盖两三行正文。
pub const HIGHLIGHT_STROKE: f32 = 16.0;

/// 正在输入的文字。
#[derive(Clone, Debug, PartialEq)]
pub struct TextDraft {
    pub origin: Point<Logical>,
    /// 已提交的字符（输入法上屏后的结果）。
    pub text: String,
    /// 输入法的预编辑串，画下划线提示。
    pub preedit: String,
}

/// 标注状态机。
#[derive(Debug)]
pub struct Annotator {
    tool: Tool,
    shapes: Vec<Shape>,
    redo: Vec<Shape>,
    draft: Option<Shape>,
    text: Option<TextDraft>,
    stroke: f32,
    text_size: f32,
}

impl Default for Annotator {
    fn default() -> Self {
        Self::new()
    }
}

impl Annotator {
    pub fn new() -> Self {
        Self {
            tool: Tool::Rect,
            shapes: Vec::new(),
            redo: Vec::new(),
            draft: None,
            text: None,
            stroke: 3.0,
            text_size: 14.0,
        }
    }

    pub fn tool(&self) -> Tool {
        self.tool
    }

    /// 切换工具前先把正在输入的文字收尾，免得用户切走了还以为文本丢了。
    pub fn set_tool(&mut self, tool: Tool) {
        self.finish_text();
        self.draft = None;
        self.tool = tool;
    }

    pub fn shapes(&self) -> &[Shape] {
        &self.shapes
    }

    pub fn draft(&self) -> Option<&Shape> {
        self.draft.as_ref()
    }

    pub fn text_draft(&self) -> Option<&TextDraft> {
        self.text.as_ref()
    }

    pub fn can_undo(&self) -> bool {
        !self.shapes.is_empty()
    }

    pub fn can_redo(&self) -> bool {
        !self.redo.is_empty()
    }

    pub fn is_empty(&self) -> bool {
        self.shapes.is_empty() && self.draft.is_none() && self.text.is_none()
    }

    /// 按下：矩形/箭头开始拉，文字开始输入。
    pub fn press(&mut self, at: Point<Logical>) {
        match self.tool {
            Tool::Rect => {
                self.draft = Some(Shape::Rect {
                    rect: Rect::new(at.x, at.y, 0.0, 0.0),
                    stroke: self.stroke,
                });
            }
            Tool::Ellipse => {
                self.draft = Some(Shape::Ellipse {
                    rect: Rect::new(at.x, at.y, 0.0, 0.0),
                    stroke: self.stroke,
                });
            }
            Tool::Mosaic => {
                self.draft = Some(Shape::Mosaic {
                    rect: Rect::new(at.x, at.y, 0.0, 0.0),
                    block: MOSAIC_BLOCK,
                });
            }
            Tool::Pen => {
                self.draft = Some(Shape::Pen {
                    points: vec![at],
                    stroke: self.stroke,
                });
            }
            Tool::Highlight => {
                self.draft = Some(Shape::Highlight {
                    points: vec![at],
                    stroke: HIGHLIGHT_STROKE,
                });
            }
            Tool::Arrow => {
                self.draft = Some(Shape::Arrow {
                    from: at,
                    to: at,
                    stroke: self.stroke,
                });
            }
            Tool::Text => {
                self.finish_text();
                self.text = Some(TextDraft {
                    origin: at,
                    text: String::new(),
                    preedit: String::new(),
                });
            }
        }
    }

    /// 拖动：只更新草稿，不进撤销栈。
    pub fn drag(&mut self, at: Point<Logical>) {
        match self.draft.take() {
            Some(Shape::Rect { rect, stroke }) => {
                // 起点记在 `left/top` 那一角，拖动时用对角点重建，反向拖也正确。
                let start = Point::new(rect.left(), rect.top());
                self.draft = Some(Shape::Rect {
                    rect: Rect::from_points(start, at),
                    stroke,
                });
            }
            Some(Shape::Ellipse { rect, stroke }) => {
                let start = Point::new(rect.left(), rect.top());
                self.draft = Some(Shape::Ellipse {
                    rect: Rect::from_points(start, at),
                    stroke,
                });
            }
            Some(Shape::Mosaic { rect, block }) => {
                let start = Point::new(rect.left(), rect.top());
                self.draft = Some(Shape::Mosaic {
                    rect: Rect::from_points(start, at),
                    block,
                });
            }
            Some(Shape::Pen { mut points, stroke }) => {
                push_sample(&mut points, at);
                self.draft = Some(Shape::Pen { points, stroke });
            }
            Some(Shape::Highlight { mut points, stroke }) => {
                push_sample(&mut points, at);
                self.draft = Some(Shape::Highlight { points, stroke });
            }
            Some(Shape::Arrow { from, stroke, .. }) => {
                self.draft = Some(Shape::Arrow {
                    from,
                    to: at,
                    stroke,
                });
            }
            other => self.draft = other,
        }
    }

    /// 松开：草稿进撤销栈；太小就丢掉。返回是否真的落下一条。
    pub fn release(&mut self) -> bool {
        let Some(draft) = self.draft.take() else {
            return false;
        };
        let keep = match &draft {
            Shape::Rect { rect, .. } | Shape::Ellipse { rect, .. } | Shape::Mosaic { rect, .. } => {
                rect.size.width >= Shape::MIN_EXTENT && rect.size.height >= Shape::MIN_EXTENT
            }
            Shape::Arrow { from, to, .. } => from.distance_to(*to) >= Shape::MIN_EXTENT,
            Shape::Pen { points, .. } | Shape::Highlight { points, .. } => {
                path_length(points) >= Shape::MIN_EXTENT
            }
            Shape::Text { .. } => false,
        };
        if keep {
            self.shapes.push(draft);
            self.redo.clear();
        }
        keep
    }

    /// 撤销一条。正在输入的文字一起作废，避免「撤销了图形、文字还在」。
    pub fn undo(&mut self) -> bool {
        if self.text.take().is_some() {
            return true;
        }
        match self.shapes.pop() {
            Some(shape) => {
                self.redo.push(shape);
                true
            }
            None => false,
        }
    }

    pub fn redo(&mut self) -> bool {
        self.finish_text();
        match self.redo.pop() {
            Some(shape) => {
                self.shapes.push(shape);
                true
            }
            None => false,
        }
    }

    /// 输入法上屏。
    pub fn insert_text(&mut self, text: &str) {
        if let Some(draft) = self.text.as_mut() {
            draft.text.push_str(text);
            draft.preedit.clear();
        }
    }

    /// 输入法预编辑串。
    pub fn set_preedit(&mut self, preedit: &str) {
        if let Some(draft) = self.text.as_mut() {
            draft.preedit = preedit.to_string();
        }
    }

    /// 文字工具正在等输入吗（决定要不要开 IME）。
    pub fn is_typing(&self) -> bool {
        self.text.is_some()
    }

    /// 把正在输入的文字收成一条标注。
    pub fn finish_text(&mut self) -> bool {
        let Some(draft) = self.text.take() else {
            return false;
        };
        if draft.text.trim().is_empty() {
            return false;
        }
        self.shapes.push(Shape::Text {
            origin: draft.origin,
            text: draft.text,
            size: self.text_size,
        });
        self.redo.clear();
        true
    }

    /// 放弃正在输入的文字（Esc 的第一段语义）。
    pub fn cancel_text(&mut self) {
        self.text = None;
    }

    /// 清空所有标注。
    pub fn clear(&mut self) {
        self.shapes.clear();
        self.redo.clear();
        self.draft = None;
        self.text = None;
    }
}

/// 只有挪够了最小步长才记一个点，否则一条线会堆成上千个几乎重合的点。
fn push_sample(points: &mut Vec<Point<Logical>>, at: Point<Logical>) {
    if let Some(last) = points.last()
        && last.distance_to(at) < PEN_STEP
    {
        return;
    }
    points.push(at);
}

/// 折线总长，用来判断「笔尖真的动过」。
fn path_length(points: &[Point<Logical>]) -> f64 {
    points
        .windows(2)
        .map(|pair| pair[0].distance_to(pair[1]))
        .sum()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn p(x: f64, y: f64) -> Point<Logical> {
        Point::new(x, y)
    }

    #[test]
    fn rect_needs_drag_beyond_threshold() {
        let mut a = Annotator::new();
        a.press(p(10.0, 10.0));
        a.drag(p(12.0, 12.0));
        assert!(!a.release(), "两像素的抖动不该落成标注");
        assert!(a.shapes().is_empty());
    }

    #[test]
    fn rect_is_normalized_regardless_of_drag_direction() {
        let mut a = Annotator::new();
        a.press(p(100.0, 100.0));
        a.drag(p(40.0, 60.0));
        assert!(a.release());
        let Shape::Rect { rect, .. } = &a.shapes()[0] else {
            panic!("应是矩形");
        };
        assert_eq!(
            (rect.left(), rect.top(), rect.size.width, rect.size.height),
            (40.0, 60.0, 60.0, 40.0)
        );
    }

    #[test]
    fn undo_then_redo_round_trips() {
        let mut a = Annotator::new();
        a.press(p(0.0, 0.0));
        a.drag(p(50.0, 50.0));
        assert!(a.release());
        assert!(a.can_undo());

        assert!(a.undo());
        assert!(a.shapes().is_empty());
        assert!(a.can_redo());

        assert!(a.redo());
        assert_eq!(a.shapes().len(), 1);
        assert!(!a.can_redo());
    }

    #[test]
    fn new_shape_clears_redo_stack() {
        let mut a = Annotator::new();
        a.press(p(0.0, 0.0));
        a.drag(p(50.0, 50.0));
        a.release();
        a.undo();
        assert!(a.can_redo());

        a.press(p(80.0, 80.0));
        a.drag(p(140.0, 140.0));
        a.release();
        assert!(!a.can_redo(), "新标注之后 redo 分支必须失效");
    }

    #[test]
    fn text_uses_ime_commit_and_ignores_blank() {
        let mut a = Annotator::new();
        a.set_tool(Tool::Text);
        a.press(p(20.0, 20.0));
        a.insert_text("");
        assert!(!a.finish_text(), "空文字不该落成标注");

        a.press(p(20.0, 20.0));
        a.set_preedit("zhong");
        a.insert_text("中文");
        assert!(a.finish_text());
        let Shape::Text { text, .. } = &a.shapes()[0] else {
            panic!("应是文字");
        };
        assert_eq!(text, "中文");
    }

    #[test]
    fn undo_drops_pending_text_instead_of_shape() {
        let mut a = Annotator::new();
        a.press(p(0.0, 0.0));
        a.drag(p(50.0, 50.0));
        a.release();

        a.set_tool(Tool::Text);
        a.press(p(10.0, 10.0));
        a.insert_text("x");
        assert!(a.undo(), "第一次撤销应吃掉待输入文字");
        assert_eq!(a.shapes().len(), 1, "已落下的矩形还在");
    }

    #[test]
    fn ellipse_normalizes_like_rect() {
        let mut a = Annotator::new();
        a.set_tool(Tool::Ellipse);
        a.press(p(120.0, 90.0));
        a.drag(p(40.0, 30.0));
        assert!(a.release());
        let Shape::Ellipse { rect, .. } = &a.shapes()[0] else {
            panic!("应是椭圆");
        };
        assert_eq!(
            (rect.left(), rect.top(), rect.size.width, rect.size.height),
            (40.0, 30.0, 80.0, 60.0)
        );
    }

    /// 屏幕 120 Hz 鼠标全记下来一条线就是上千个点，必须按最小步长抽稀。
    #[test]
    fn pen_thins_out_samples() {
        let mut a = Annotator::new();
        a.set_tool(Tool::Pen);
        a.press(p(0.0, 0.0));
        for i in 1..=40 {
            a.drag(p(f64::from(i) * 0.2, 0.0));
        }
        let Shape::Pen { points, .. } = a.draft().expect("应有草稿") else {
            panic!("应是画笔");
        };
        assert!(
            points.len() < 10,
            "40 次 0.2pt 的移动应被抽稀，实际记了 {} 个点",
            points.len()
        );
    }

    #[test]
    fn pen_needs_real_movement() {
        let mut a = Annotator::new();
        a.set_tool(Tool::Pen);
        a.press(p(10.0, 10.0));
        a.drag(p(11.0, 10.0));
        assert!(!a.release(), "一两个像素的点不该留下一条线");
    }

    #[test]
    fn highlight_is_fat_and_pen_is_thin() {
        let mut a = Annotator::new();
        a.set_tool(Tool::Pen);
        a.press(p(0.0, 20.0));
        a.drag(p(80.0, 20.0));
        a.release();

        a.set_tool(Tool::Highlight);
        a.press(p(0.0, 60.0));
        a.drag(p(80.0, 60.0));
        a.release();

        let Shape::Pen { stroke: pen, .. } = &a.shapes()[0] else {
            panic!("应是画笔");
        };
        let Shape::Highlight { stroke: hi, .. } = &a.shapes()[1] else {
            panic!("应是荧光笔");
        };
        assert!(hi > pen, "荧光笔必须比画笔粗：{hi} vs {pen}");
    }

    #[test]
    fn mosaic_stores_area_and_block_size() {
        let mut a = Annotator::new();
        a.set_tool(Tool::Mosaic);
        a.press(p(30.0, 30.0));
        a.drag(p(90.0, 70.0));
        assert!(a.release());
        let Shape::Mosaic { rect, block } = &a.shapes()[0] else {
            panic!("应是马赛克");
        };
        assert_eq!((rect.size.width, rect.size.height), (60.0, 40.0));
        assert_eq!(*block, MOSAIC_BLOCK);
    }

    #[test]
    fn pen_undo_redo_round_trips() {
        let mut a = Annotator::new();
        a.set_tool(Tool::Pen);
        a.press(p(0.0, 0.0));
        a.drag(p(30.0, 30.0));
        assert!(a.release());
        assert!(a.undo());
        assert!(a.shapes().is_empty());
        assert!(a.redo());
        assert_eq!(a.shapes().len(), 1);
    }

    #[test]
    fn arrow_records_endpoint_distance() {
        let mut a = Annotator::new();
        a.set_tool(Tool::Arrow);
        a.press(p(0.0, 0.0));
        a.drag(p(1.0, 1.0));
        assert!(!a.release());
        a.press(p(0.0, 0.0));
        a.drag(p(60.0, 0.0));
        assert!(a.release());
        let Shape::Arrow { to, .. } = &a.shapes()[0] else {
            panic!("应是箭头");
        };
        assert_eq!(to.x, 60.0);
    }
}
