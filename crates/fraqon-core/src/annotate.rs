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
    Select,
    Rect,
    Ellipse,
    Arrow,
    Text,
    Pen,
    Highlight,
    Mosaic,
    /// 步骤序号：点一下落一个带编号的圆点，编号自动递增。
    Step,
}

impl Tool {
    pub fn label(self) -> &'static str {
        match self {
            Tool::Select => "选择",
            Tool::Rect => "矩形",
            Tool::Ellipse => "椭圆",
            Tool::Arrow => "箭头",
            Tool::Text => "文字",
            Tool::Pen => "画笔",
            Tool::Highlight => "荧光笔",
            Tool::Mosaic => "马赛克",
            Tool::Step => "步骤标注",
        }
    }
}

/// 标注颜色，RGBA 四通道。
pub type Rgba = [u8; 4];
/// 默认墨色，与界面强调色一致。
pub const DEFAULT_INK: Rgba = [0, 113, 227, 255];
/// 荧光笔默认颜色，半透明才有覆盖感。
pub const DEFAULT_HIGHLIGHT: Rgba = [255, 214, 10, 150];

/// 一条标注。
#[derive(Clone, Debug, PartialEq)]
pub enum Shape {
    Rect {
        rect: Rect<Logical>,
        stroke: f32,
        color: Rgba,
        /// 填充内部，而不只是描边。
        fill: bool,
        /// 四角圆角，半径随线宽走。
        round: bool,
    },
    Ellipse {
        rect: Rect<Logical>,
        stroke: f32,
        color: Rgba,
        /// 填充内部，而不只是描边。
        fill: bool,
    },
    /// 自由手绘。点已经按最小步长抽稀过，不会一步一个像素地堆。
    Pen {
        points: Vec<Point<Logical>>,
        stroke: f32,
        color: Rgba,
    },
    /// 荧光笔：同一条折线，画的时候更粗、半透明、加法叠加。
    Highlight {
        points: Vec<Point<Logical>>,
        stroke: f32,
        color: Rgba,
        /// 笔头是否为椭圆（圆头）；false 是矩形笔头。
        round: bool,
    },
    /// 马赛克：只记范围与块边长，像素从底图上现取，所以撤销/重做不占内存。
    Mosaic { rect: Rect<Logical>, block: f32 },
    Arrow {
        from: Point<Logical>,
        to: Point<Logical>,
        stroke: f32,
        color: Rgba,
    },
    /// 步骤序号：实心圆 + 居中白字，编号只在落笔时定下。
    Step {
        center: Point<Logical>,
        number: u32,
        size: f32,
        color: Rgba,
        /// 圆点上方的可编辑标题。
        label: String,
    },
    Text {
        origin: Point<Logical>,
        text: String,
        size: f32,
        color: Rgba,
    },
}

impl Shape {
    /// 拖动范围小于这个距离就不算一条标注，避免误点留下碎屑。
    pub const MIN_EXTENT: f64 = 4.0;
}

/// 马赛克的块边长（逻辑点）。太大糊成一片，太小看不出「打码」的意图。
pub const MOSAIC_BLOCK: f32 = 9.0;
/// 步骤圆点默认直径与可调范围（逻辑点）。
pub const STEP_SIZE: f32 = 30.0;
pub const MIN_STEP_SIZE: f32 = 16.0;
pub const MAX_STEP_SIZE: f32 = 48.0;
/// 步骤标题字号。比正文标注小一号，避免压过截图内容。
pub const STEP_LABEL_SIZE: f32 = 13.0;
/// 步骤圆点默认颜色：红底白字，和常见的教程标注一致。
pub const DEFAULT_STEP: Rgba = [255, 59, 48, 255];
/// 画笔/荧光笔的最小采点步长。鼠标 120 Hz，全记下来一条线就是上千个点。
pub const PEN_STEP: f64 = 1.5;
/// 荧光笔的线宽。比画笔粗得多，覆盖两三行正文。
pub const HIGHLIGHT_STROKE: f32 = 16.0;
/// 文字字号范围。再小看不清，再大一行字就撑爆选区。
pub const MIN_TEXT_SIZE: f32 = 10.0;
pub const MAX_TEXT_SIZE: f32 = 72.0;
/// 文字默认字号与调字号步长。
pub const TEXT_SIZE: f32 = 14.0;
pub const TEXT_SIZE_STEP: f32 = 2.0;

/// 正在输入的文字。
#[derive(Clone, Debug, PartialEq)]
pub struct TextDraft {
    pub origin: Point<Logical>,
    /// 已提交的字符（输入法上屏后的结果）。
    pub text: String,
    /// 输入法的预编辑串，画下划线提示。
    pub preedit: String,
    /// 字号。重编辑时沿用原文字号。
    pub size: f32,
    /// 正在改第几条已有文字；`None` 表示新写一条。
    pub edit: Option<usize>,
    /// 这一条文字的折行宽度（逻辑点）。
    pub limit: f64,
    /// 这一条文字的颜色。
    pub color: Rgba,
    /// 这条草稿在改哪个步骤点的标题；None 表示普通文字标注。
    pub step: Option<usize>,
}

/// 缩放已有框时抓住的角。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum ResizeCorner {
    TopLeft,
    Top,
    TopRight,
    Right,
    BottomRight,
    Bottom,
    BottomLeft,
    Left,
}

/// 一次缩放：缩放前形状 + 原始矩形，松手时记一步撤销。
#[derive(Debug)]
struct Resizing {
    index: usize,
    before: Shape,
    before_rect: Rect<Logical>,
    handle: ResizeCorner,
}

/// 标注状态机。
#[derive(Debug)]
pub struct Annotator {
    tool: Tool,
    shapes: Vec<Shape>,
    draft: Option<Shape>,
    text: Option<TextDraft>,
    stroke: f32,
    color: Rgba,
    /// 普通画笔工具的线宽 / 颜色；切到荧光笔时暂存，切回来恢复。
    pen_stroke: f32,
    pen_color: Rgba,
    /// 荧光笔自己的线宽 / 颜色 / 笔头，和画笔互不串。
    highlight_stroke: f32,
    highlight_color: Rgba,
    highlight_round: bool,
    /// 步骤圆点自己的大小 / 颜色。
    step_size: f32,
    step_color: Rgba,
    fill: bool,
    round: bool,
    text_size: f32,
    /// 文字可以铺多宽；超出就自动折行。每次开始输入前由界面按选区剩余宽度设置。
    text_limit: f64,
    /// 用「选择」工具点中的第几条；只影响界面，不写进配置。
    selected: Option<usize>,
    /// 拖动已有标注时的起点与原始形状，松手才进撤销栈。
    moving: Option<(usize, Shape, Point<Logical>)>,
    /// 正在拖角缩放。
    resizing: Option<Resizing>,
    history: Vec<Step>,
    redo_stack: Vec<Step>,
}

/// 一步可撤销的操作。标注本身存在 `shapes` 里，这里只记「怎么回退」。
#[derive(Clone, Debug, PartialEq)]
enum Step {
    /// 新加的一条，撤销时从末尾弹掉、重做时原样补回。
    Add(Shape),
    /// 原地改了一条（文字重编辑），记下前后内容才能回退。
    Replace {
        index: usize,
        before: Shape,
        after: Shape,
    },
    /// 删除一条，撤销时按原下标插回去。
    Remove { index: usize, shape: Shape },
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
            draft: None,
            text: None,
            stroke: 3.0,
            color: DEFAULT_INK,
            pen_stroke: 3.0,
            pen_color: DEFAULT_INK,
            highlight_stroke: HIGHLIGHT_STROKE,
            highlight_color: DEFAULT_HIGHLIGHT,
            highlight_round: false,
            step_size: STEP_SIZE,
            step_color: DEFAULT_STEP,
            fill: false,
            round: false,
            text_size: 14.0,
            text_limit: 400.0,
            selected: None,
            moving: None,
            resizing: None,
            history: Vec::new(),
            redo_stack: Vec::new(),
        }
    }

    pub fn tool(&self) -> Tool {
        self.tool
    }

    /// 切换工具前先把正在输入的文字收尾，免得用户切走了还以为文本丢了。
    pub fn set_tool(&mut self, tool: Tool) {
        self.finish_text();
        self.draft = None;
        self.moving = None;
        self.resizing = None;
        self.selected = None;
        if self.tool != tool {
            // 荧光笔和普通画笔各有自己的粗细/颜色，切工具时别互相覆盖。
            match self.tool {
                Tool::Highlight => {
                    self.highlight_stroke = self.stroke;
                    self.highlight_color = self.color;
                }
                Tool::Step => {
                    self.step_size = self.stroke;
                    self.step_color = self.color;
                }
                _ => {
                    self.pen_stroke = self.stroke;
                    self.pen_color = self.color;
                }
            }
            match tool {
                Tool::Highlight => {
                    self.stroke = self.highlight_stroke;
                    self.color = self.highlight_color;
                }
                Tool::Step => {
                    self.stroke = self.step_size;
                    self.color = self.step_color;
                }
                _ => {
                    self.stroke = self.pen_stroke;
                    self.color = self.pen_color;
                }
            }
        }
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
        !self.history.is_empty() || self.text.is_some()
    }

    pub fn can_redo(&self) -> bool {
        !self.redo_stack.is_empty()
    }

    pub fn is_empty(&self) -> bool {
        self.shapes.is_empty() && self.draft.is_none() && self.text.is_none()
    }

    pub fn selected(&self) -> Option<usize> {
        self.selected
    }

    /// 选中光标下最上面的一条。点空白处清空选择。
    pub fn select_at(&mut self, at: Point<Logical>) -> Option<usize> {
        self.selected = hit_shape(&self.shapes, at);
        self.selected
    }

    /// 非选择工具下点到已有的框：自动切到选择工具并开始拖动。
    /// 只认矩形 / 椭圆 / 马赛克，避免画箭头、写字时误抓别的标注。
    pub fn grab_box_at(&mut self, at: Point<Logical>) -> bool {
        // 只在画矩形/椭圆时让位给选择；画笔、荧光笔、箭头、文字、马赛克
        // 仍然可以在已有框内继续落笔。
        if !matches!(self.tool, Tool::Rect | Tool::Ellipse) {
            return false;
        }
        let hit = self.shapes.iter().enumerate().rev().find(|(_, shape)| {
            matches!(
                shape,
                Shape::Rect { .. } | Shape::Ellipse { .. } | Shape::Mosaic { .. }
            ) && {
                let bounds = shape_bounds(shape);
                at.x >= bounds.left() - 3.0
                    && at.x <= bounds.right() + 3.0
                    && at.y >= bounds.top() - 3.0
                    && at.y <= bounds.bottom() + 3.0
            }
        });
        let Some((_, _)) = hit else {
            return false;
        };
        self.set_tool(Tool::Select);
        self.begin_move(at);
        true
    }

    /// 开始拖动已选中的标注。返回是否真的抓住了东西。
    pub fn begin_move(&mut self, at: Point<Logical>) -> bool {
        let Some(index) = hit_shape(&self.shapes, at) else {
            self.selected = None;
            return false;
        };
        self.selected = Some(index);
        self.moving = Some((index, self.shapes[index].clone(), at));
        true
    }

    /// 选中框的四角附近按下：进入缩放，而不是整体平移。
    fn begin_resize(&mut self, at: Point<Logical>) -> bool {
        let Some(index) = self.selected else {
            return false;
        };
        let Some(shape) = self.shapes.get(index) else {
            return false;
        };
        let Some(corner) = resize_handle(shape, at) else {
            return false;
        };
        let before_rect = shape_bounds(shape);
        self.resizing = Some(Resizing {
            index,
            before: shape.clone(),
            before_rect,
            handle: corner,
        });
        true
    }

    /// 拖动中：按固定对角点重建矩形。
    fn resize_to(&mut self, at: Point<Logical>) {
        let Some(resizing) = self.resizing.as_ref() else {
            return;
        };
        let index = resizing.index;
        let b = resizing.before_rect;
        let handle = resizing.handle;
        let rect = resize_rect(b, handle, at);
        if let Some(shape) = self.shapes.get_mut(index) {
            set_shape_rect(shape, rect);
        }
    }

    fn finish_resize(&mut self) -> bool {
        let Some(resizing) = self.resizing.take() else {
            return false;
        };
        let Some(after) = self.shapes.get(resizing.index).cloned() else {
            return false;
        };
        if resizing.before == after {
            return false;
        }
        self.history.push(Step::Replace {
            index: resizing.index,
            before: resizing.before,
            after,
        });
        self.redo_stack.clear();
        true
    }

    /// 拖动中：整条标注按光标位移平移。
    pub fn move_to(&mut self, at: Point<Logical>) {
        let Some((index, before, last)) = self.moving.as_mut() else {
            return;
        };
        let dx = at.x - last.x;
        let dy = at.y - last.y;
        *last = at;
        if let Some(shape) = self.shapes.get_mut(*index) {
            let _ = before;
            translate_shape(shape, dx, dy);
        }
    }

    /// 松开：位移过才记一步，避免点一下也污染撤销栈。
    pub fn finish_move(&mut self) -> bool {
        let Some((index, before, _)) = self.moving.take() else {
            return false;
        };
        let Some(after) = self.shapes.get(index).cloned() else {
            return false;
        };
        if before == after {
            return false;
        }
        self.history.push(Step::Replace {
            index,
            before,
            after,
        });
        self.redo_stack.clear();
        true
    }

    /// 删除选中的一条（Delete / Backspace）。
    pub fn delete_selected(&mut self) -> bool {
        let Some(index) = self.selected.take() else {
            return false;
        };
        if index >= self.shapes.len() {
            return false;
        }
        let shape = self.shapes.remove(index);
        self.history.push(Step::Remove { index, shape });
        self.redo_stack.clear();
        self.selected = if index > 0 && index <= self.shapes.len() {
            Some(index - 1)
        } else {
            None
        };
        true
    }

    /// 调选中标注的线宽（矩形 / 椭圆 / 箭头 / 画笔 / 荧光笔）。
    pub fn adjust_selected_stroke(&mut self, delta: f32) -> bool {
        let Some(index) = self.selected else {
            return false;
        };
        let Some(after) = self.shapes.get(index).cloned() else {
            return false;
        };
        let before = after.clone();
        let mut after = after;
        let changed = set_stroke(&mut after, delta);
        if !changed {
            return false;
        }
        self.shapes[index] = after.clone();
        self.history.push(Step::Replace {
            index,
            before,
            after,
        });
        self.redo_stack.clear();
        true
    }

    /// 按下：矩形/箭头开始拉，文字开始输入。
    /// 选择工具按下：点到已有标注就缩放/平移它，返回 true；点到空白
    /// 返回 false，调用方可以据此改成拖动选区框。
    pub fn select_press(&mut self, at: Point<Logical>) -> bool {
        if self.tool != Tool::Select {
            return false;
        }
        if self.begin_resize(at) {
            return true;
        }
        self.begin_move(at)
    }

    pub fn press(&mut self, at: Point<Logical>) {
        match self.tool {
            Tool::Select => {
                self.select_press(at);
            }
            Tool::Rect => {
                self.draft = Some(Shape::Rect {
                    rect: Rect::new(at.x, at.y, 0.0, 0.0),
                    stroke: self.stroke,
                    color: self.color,
                    fill: self.fill,
                    round: self.round,
                });
            }
            Tool::Ellipse => {
                self.draft = Some(Shape::Ellipse {
                    rect: Rect::new(at.x, at.y, 0.0, 0.0),
                    stroke: self.stroke,
                    color: self.color,
                    fill: self.fill,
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
                    color: self.color,
                });
            }
            Tool::Highlight => {
                self.draft = Some(Shape::Highlight {
                    points: vec![at],
                    stroke: self.stroke,
                    color: self.color,
                    round: self.highlight_round,
                });
            }
            Tool::Arrow => {
                self.draft = Some(Shape::Arrow {
                    from: at,
                    to: at,
                    stroke: self.stroke,
                    color: self.color,
                });
            }
            Tool::Step => {
                self.finish_text();
                // 点已有步骤：直接进入拖动，而不是又叠一个。
                if let Some(index) = hit_shape(&self.shapes, at)
                    .filter(|index| matches!(self.shapes.get(*index), Some(Shape::Step { .. })))
                {
                    self.selected = Some(index);
                    self.begin_move(at);
                    return;
                }
                let number = self
                    .shapes
                    .iter()
                    .filter_map(|shape| match shape {
                        Shape::Step { number, .. } => Some(*number),
                        _ => None,
                    })
                    .max()
                    .unwrap_or(0)
                    + 1;
                let shape = Shape::Step {
                    center: at,
                    number,
                    size: self.stroke,
                    color: self.color,
                    label: String::new(),
                };
                self.shapes.push(shape.clone());
                self.history.push(Step::Add(shape));
                self.redo_stack.clear();
                let index = self.shapes.len() - 1;
                self.selected = Some(index);
                // 放好圆点就打开标题输入：鼠标松开后直接打字。
                self.text = Some(TextDraft {
                    origin: Point::new(at.x, at.y - f64::from(self.stroke) / 2.0 - 8.0),
                    text: String::new(),
                    preedit: String::new(),
                    size: STEP_LABEL_SIZE,
                    edit: None,
                    limit: self.text_limit,
                    color: self.color,
                    step: Some(index),
                });
            }
            Tool::Text => {
                self.finish_text();
                self.text = Some(TextDraft {
                    origin: at,
                    text: String::new(),
                    preedit: String::new(),
                    size: self.text_size,
                    edit: None,
                    limit: self.text_limit,
                    color: self.color,
                    step: None,
                });
            }
        }
    }

    /// 拖动：只更新草稿，不进撤销栈。
    pub fn drag(&mut self, at: Point<Logical>) {
        if self.tool == Tool::Select {
            if self.resizing.is_some() {
                self.resize_to(at);
            } else {
                self.move_to(at);
            }
            return;
        }
        if self.tool == Tool::Step {
            self.move_to(at);
            return;
        }
        match self.draft.take() {
            Some(Shape::Rect {
                rect,
                stroke,
                color,
                fill,
                round,
            }) => {
                // 起点记在 `left/top` 那一角，拖动时用对角点重建，反向拖也正确。
                let start = Point::new(rect.left(), rect.top());
                self.draft = Some(Shape::Rect {
                    rect: Rect::from_points(start, at),
                    stroke,
                    color,
                    fill,
                    round,
                });
            }
            Some(Shape::Ellipse {
                rect,
                stroke,
                color,
                fill,
            }) => {
                let start = Point::new(rect.left(), rect.top());
                self.draft = Some(Shape::Ellipse {
                    rect: Rect::from_points(start, at),
                    stroke,
                    color,
                    fill,
                });
            }
            Some(Shape::Mosaic { rect, block }) => {
                let start = Point::new(rect.left(), rect.top());
                self.draft = Some(Shape::Mosaic {
                    rect: Rect::from_points(start, at),
                    block,
                });
            }
            Some(Shape::Pen {
                mut points,
                stroke,
                color,
            }) => {
                push_sample(&mut points, at);
                self.draft = Some(Shape::Pen {
                    points,
                    stroke,
                    color,
                });
            }
            Some(Shape::Highlight {
                mut points,
                stroke,
                color,
                round,
            }) => {
                push_sample(&mut points, at);
                self.draft = Some(Shape::Highlight {
                    points,
                    stroke,
                    color,
                    round,
                });
            }
            Some(Shape::Arrow {
                from,
                stroke,
                color,
                ..
            }) => {
                self.draft = Some(Shape::Arrow {
                    from,
                    to: at,
                    stroke,
                    color,
                });
            }
            other => self.draft = other,
        }
    }

    /// 松开：草稿进撤销栈；太小就丢掉。返回是否真的落下一条。
    pub fn release(&mut self) -> bool {
        if self.tool == Tool::Select {
            return self.finish_resize() | self.finish_move();
        }
        if self.tool == Tool::Step {
            // 空点落下时步骤已经在 press 里入栈；这里只可能是拖完已有步骤。
            return self.finish_move();
        }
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
            Shape::Step { .. } => true,
            Shape::Text { .. } => false,
        };
        if keep {
            self.shapes.push(draft.clone());
            self.history.push(Step::Add(draft));
            self.redo_stack.clear();
        }
        keep
    }

    /// 撤销一条。正在输入的文字先作废，避免「撤销了图形、文字还在」。
    /// 重编辑中的文字不丢原形状，撤销直接回到编辑前。
    pub fn undo(&mut self) -> bool {
        if self.text.is_some() {
            self.cancel_text();
            return true;
        }
        match self.history.pop() {
            Some(step) => {
                self.rollback(&step);
                self.redo_stack.push(step);
                true
            }
            None => false,
        }
    }

    pub fn redo(&mut self) -> bool {
        self.finish_text();
        match self.redo_stack.pop() {
            Some(step) => {
                self.replay(&step);
                self.history.push(step);
                true
            }
            None => false,
        }
    }

    fn rollback(&mut self, step: &Step) {
        match step {
            Step::Add(_) => {
                self.shapes.pop();
            }
            Step::Remove { index, shape } => {
                self.shapes.insert(*index, shape.clone());
            }
            Step::Replace { index, before, .. } => {
                if let Some(slot) = self.shapes.get_mut(*index) {
                    *slot = before.clone();
                }
            }
        }
    }

    fn replay(&mut self, step: &Step) {
        match step {
            Step::Add(shape) => {
                self.shapes.push(shape.clone());
            }
            Step::Remove { index, .. } => {
                if *index < self.shapes.len() {
                    self.shapes.remove(*index);
                }
            }
            Step::Replace { index, after, .. } => {
                if let Some(slot) = self.shapes.get_mut(*index) {
                    *slot = after.clone();
                }
            }
        }
    }

    /// 输入法上屏。
    pub fn insert_text(&mut self, text: &str) {
        if let Some(draft) = self.text.as_mut() {
            draft.text.push_str(text);
            draft.preedit.clear();
        }
    }

    /// 退格：删掉已上屏的最后一个字符。预编辑串由输入法自己管，不碰。
    pub fn backspace_text(&mut self) -> bool {
        let Some(draft) = self.text.as_mut() else {
            return false;
        };
        if draft.text.pop().is_some() {
            draft.preedit.clear();
            true
        } else {
            false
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
    ///
    /// 两种情况：新写一条就追加；重编辑已有文字则原地替换，并把「改前改后」
    /// 记进历史栈，撤销时能退回原来的文字。
    pub fn finish_text(&mut self) -> bool {
        let Some(draft) = self.text.take() else {
            return false;
        };
        if draft.text.trim().is_empty() {
            return false;
        }
        if let Some(index) = draft.step {
            let Some(before) = self.shapes.get(index).cloned() else {
                return false;
            };
            let mut after = before.clone();
            let Shape::Step { label, .. } = &mut after else {
                return false;
            };
            *label = wrap_text(&draft.text, STEP_LABEL_SIZE, draft.limit);
            if before == after {
                return false;
            }
            self.shapes[index] = after.clone();
            self.history.push(Step::Replace {
                index,
                before,
                after,
            });
            self.redo_stack.clear();
            return true;
        }
        let shape = Shape::Text {
            origin: draft.origin,
            text: wrap_text(&draft.text, draft.size, self.text_limit),
            size: draft.size,
            color: self.color,
        };
        match draft.edit {
            Some(index) => {
                let Some(before) = self.shapes.get(index).cloned() else {
                    return false;
                };
                if before == shape {
                    return false;
                }
                self.shapes[index] = shape.clone();
                self.history.push(Step::Replace {
                    index,
                    before,
                    after: shape,
                });
            }
            None => {
                self.shapes.push(shape.clone());
                self.history.push(Step::Add(shape));
            }
        }
        self.redo_stack.clear();
        true
    }

    /// 放弃正在输入的文字（Esc 的第一段语义）。
    ///
    /// 重编辑时原标注一直留在 `shapes` 里没动，所以直接丢掉草稿就回到原样。
    pub fn cancel_text(&mut self) {
        self.text = None;
    }

    /// 点中已有的文字，进入重编辑：沿用原位置、原文、原字号，光标停在末尾。
    pub fn edit_text(&mut self, index: usize) -> bool {
        self.finish_text();
        let Some(Shape::Text {
            origin,
            text,
            size,
            color,
        }) = self.shapes.get(index).cloned()
        else {
            return false;
        };
        self.text = Some(TextDraft {
            origin,
            text,
            preedit: String::new(),
            size,
            edit: Some(index),
            limit: self.text_limit,
            color,
            step: None,
        });
        self.draft = None;
        true
    }

    /// 正在编辑的文字是哪一条（渲染时要把原形状藏起来，免得叠两层）。
    pub fn editing_index(&self) -> Option<usize> {
        self.text.as_ref().and_then(|draft| draft.edit)
    }

    pub fn text_size(&self) -> f32 {
        self.text_size
    }

    /// 设置折行宽度（逻辑点）。小于一个字宽时按一个字宽兜底。
    pub fn set_text_limit(&mut self, width: f64) {
        self.text_limit = width.max(f64::from(MIN_TEXT_SIZE));
        if let Some(draft) = self.text.as_mut() {
            draft.limit = self.text_limit;
        }
    }

    pub fn text_limit(&self) -> f64 {
        self.text_limit
    }

    /// 调字号，同时作用到正在编辑的那条文字上。
    pub fn set_text_size(&mut self, size: f32) {
        self.text_size = size.clamp(MIN_TEXT_SIZE, MAX_TEXT_SIZE);
        if let Some(draft) = self.text.as_mut() {
            draft.size = self.text_size;
            draft.limit = self.text_limit;
        }
    }

    /// 当前线宽。
    pub fn stroke(&self) -> f32 {
        self.stroke
    }

    /// 设置线宽，选中图形时一起改，并记一步撤销。
    pub fn set_stroke(&mut self, width: f32) {
        let (min, max) = if self.tool == Tool::Step {
            (MIN_STEP_SIZE, MAX_STEP_SIZE)
        } else {
            (1.0, 24.0)
        };
        self.stroke = width.clamp(min, max);
        self.apply_style_to_selected();
    }

    /// 当前颜色。
    pub fn color(&self) -> Rgba {
        self.color
    }

    /// 设置颜色（含透明度），选中图形时一起改。
    pub fn set_color(&mut self, color: Rgba) {
        self.color = color;
        self.apply_style_to_selected();
    }

    /// 形状是否填充内部。
    pub fn fill(&self) -> bool {
        self.fill
    }

    pub fn set_fill(&mut self, fill: bool) {
        self.fill = fill;
        self.apply_style_to_selected();
    }

    /// 矩形是否圆角。
    pub fn round(&self) -> bool {
        self.round
    }

    pub fn set_round(&mut self, round: bool) {
        self.round = round;
        self.apply_style_to_selected();
    }

    /// 荧光笔笔头：true 为椭圆（圆头），false 为矩形。
    pub fn highlight_round(&self) -> bool {
        self.highlight_round
    }

    pub fn set_highlight_round(&mut self, round: bool) {
        self.highlight_round = round;
        self.apply_style_to_selected();
    }

    /// 选中标注和新标注共用一套样式；改样式时同步到已选中的那条。
    fn apply_style_to_selected(&mut self) {
        let Some(index) = self.selected else {
            return;
        };
        let Some(before) = self.shapes.get(index).cloned() else {
            return;
        };
        let mut after = before.clone();
        let changed = match &mut after {
            Shape::Rect {
                stroke,
                color,
                fill,
                round,
                ..
            } => {
                *stroke = self.stroke;
                *color = self.color;
                *fill = self.fill;
                *round = self.round;
                true
            }
            Shape::Ellipse {
                stroke,
                color,
                fill,
                ..
            } => {
                *stroke = self.stroke;
                *color = self.color;
                *fill = self.fill;
                true
            }
            Shape::Arrow { stroke, color, .. } | Shape::Pen { stroke, color, .. } => {
                *stroke = self.stroke;
                *color = self.color;
                true
            }
            Shape::Highlight {
                stroke,
                color,
                round,
                ..
            } => {
                *stroke = self.stroke;
                *color = self.color;
                *round = self.highlight_round;
                true
            }
            Shape::Step { size, color, .. } => {
                *size = self.stroke;
                *color = self.color;
                true
            }
            Shape::Text { color, .. } => {
                *color = self.color;
                true
            }
            Shape::Mosaic { .. } => false,
        };
        if !changed || before == after {
            return;
        }
        self.shapes[index] = after.clone();
        self.history.push(Step::Replace {
            index,
            before,
            after,
        });
        self.redo_stack.clear();
    }

    /// 清空所有标注。
    pub fn clear(&mut self) {
        self.shapes.clear();
        self.history.clear();
        self.redo_stack.clear();
        self.draft = None;
        self.text = None;
    }
}

/// 按字号粗算宽度：ASCII 约半个字宽，CJK 一个字宽。
fn char_width(c: char, size: f32) -> f64 {
    if c.is_ascii() {
        f64::from(size) * 0.55
    } else {
        f64::from(size)
    }
}

/// 自动折行：保留用户敲的换行；超宽时优先在最近的空格断，英文单词不劈开。
pub fn wrap_text(text: &str, size: f32, limit: f64) -> String {
    let limit = limit.max(f64::from(size));
    let mut out = String::new();
    for (line_index, raw) in text.split('\n').enumerate() {
        if line_index > 0 {
            out.push('\n');
        }
        let mut line = String::new();
        let mut width = 0.0;
        for c in raw.chars() {
            let cw = char_width(c, size);
            if width + cw > limit && !line.is_empty() {
                if let Some(space) = line.rfind(' ') {
                    let tail = line.split_off(space + 1);
                    out.push_str(line.trim_end());
                    out.push('\n');
                    line = tail;
                    width = line.chars().map(|c| char_width(c, size)).sum();
                    if c == ' ' {
                        continue;
                    }
                } else {
                    out.push_str(&line);
                    out.push('\n');
                    line.clear();
                    width = 0.0;
                }
            }
            line.push(c);
            width += cw;
        }
        out.push_str(line.trim_end());
    }
    out
}

/// 一条标注的外接矩形（逻辑点）。选择态画虚框、文字命中和缩放都要用。
pub fn shape_bounds(shape: &Shape) -> Rect<Logical> {
    match shape {
        Shape::Rect { rect, .. } | Shape::Ellipse { rect, .. } | Shape::Mosaic { rect, .. } => {
            *rect
        }
        Shape::Step {
            center,
            size,
            label,
            ..
        } => {
            let circle = Rect::new(
                center.x - f64::from(*size) / 2.0,
                center.y - f64::from(*size) / 2.0,
                f64::from(*size),
                f64::from(*size),
            );
            if label.is_empty() {
                return circle;
            }
            // 标题画在圆点上方；成品边界必须把它算进来，否则导出会裁掉。
            let lines: Vec<&str> = label.split('\n').collect();
            let width = lines
                .iter()
                .map(|line| {
                    line.chars()
                        .map(|c| {
                            if c.is_ascii() {
                                f64::from(STEP_LABEL_SIZE) * 0.55
                            } else {
                                f64::from(STEP_LABEL_SIZE)
                            }
                        })
                        .sum::<f64>()
                })
                .fold(f64::from(STEP_LABEL_SIZE) * 0.4, f64::max);
            let height = f64::from(STEP_LABEL_SIZE) * 1.35 * lines.len() as f64;
            let left = (center.x - width / 2.0).min(circle.left());
            let top = circle.top() - 8.0 - height;
            let right = (center.x + width / 2.0).max(circle.right());
            Rect::new(left, top, right - left, circle.bottom() - top)
        }
        Shape::Arrow { from, to, .. } => Rect::from_points(*from, *to),
        Shape::Pen { points, .. } | Shape::Highlight { points, .. } => points_bounds(points),
        Shape::Text {
            origin, text, size, ..
        } => {
            let lines: Vec<&str> = text.split('\n').collect();
            let width = lines
                .iter()
                .map(|line| {
                    line.chars()
                        .map(|c| {
                            if c.is_ascii() {
                                f64::from(*size) * 0.55
                            } else {
                                f64::from(*size)
                            }
                        })
                        .sum::<f64>()
                })
                .fold(f64::from(*size) * 0.4, f64::max);
            Rect::new(
                origin.x,
                origin.y - f64::from(*size),
                width,
                f64::from(*size) * (1.0 + 1.3 * lines.len() as f64),
            )
        }
    }
}

fn points_bounds(points: &[Point<Logical>]) -> Rect<Logical> {
    let Some(first) = points.first() else {
        return Rect::new(0.0, 0.0, 0.0, 0.0);
    };
    let (mut left, mut top, mut right, mut bottom) = (first.x, first.y, first.x, first.y);
    for point in points {
        left = left.min(point.x);
        top = top.min(point.y);
        right = right.max(point.x);
        bottom = bottom.max(point.y);
    }
    Rect::new(left, top, right - left, bottom - top)
}

fn hit_shape(shapes: &[Shape], at: Point<Logical>) -> Option<usize> {
    shapes.iter().enumerate().rev().find_map(|(index, shape)| {
        let bounds = shape_bounds(shape);
        let pad = match shape {
            Shape::Pen { stroke, .. } | Shape::Highlight { stroke, .. } => {
                f64::from(*stroke) * 0.5 + 4.0
            }
            Shape::Arrow { stroke, .. } => f64::from(*stroke) * 0.5 + 6.0,
            _ => 4.0,
        };
        let inside = at.x >= bounds.left() - pad
            && at.x <= bounds.right() + pad
            && at.y >= bounds.top() - pad
            && at.y <= bounds.bottom() + pad;
        if !inside {
            return None;
        }
        let precise = match shape {
            Shape::Rect { .. } | Shape::Ellipse { .. } | Shape::Mosaic { .. } => true,
            Shape::Text { .. } => true,
            Shape::Step { center, size, .. } => {
                at.distance_to(*center) <= f64::from(*size) * 0.5 + 4.0
            }
            Shape::Arrow { from, to, .. } => distance_to_segment(at, *from, *to) <= pad,
            Shape::Pen { points, .. } | Shape::Highlight { points, .. } => points
                .windows(2)
                .any(|pair| distance_to_segment(at, pair[0], pair[1]) <= pad),
        };
        precise.then_some(index)
    })
}

fn distance_to_segment(p: Point<Logical>, a: Point<Logical>, b: Point<Logical>) -> f64 {
    let dx = b.x - a.x;
    let dy = b.y - a.y;
    let len2 = dx * dx + dy * dy;
    if len2 <= f64::EPSILON {
        return p.distance_to(a);
    }
    let t = (((p.x - a.x) * dx + (p.y - a.y) * dy) / len2).clamp(0.0, 1.0);
    p.distance_to(Point::new(a.x + t * dx, a.y + t * dy))
}

/// 光标是否落在可缩放框的八个控制点附近。只对矩形 / 椭圆 / 马赛克生效。
fn resize_handle(shape: &Shape, at: Point<Logical>) -> Option<ResizeCorner> {
    let rect = match shape {
        Shape::Rect { rect, .. } | Shape::Ellipse { rect, .. } | Shape::Mosaic { rect, .. } => {
            *rect
        }
        Shape::Step { .. } => shape_bounds(shape),
        _ => return None,
    };
    let d = 8.0;
    let center = rect.center();
    let cx = center.x;
    let cy = center.y;
    let candidates = [
        (ResizeCorner::TopLeft, rect.left(), rect.top()),
        (ResizeCorner::Top, cx, rect.top()),
        (ResizeCorner::TopRight, rect.right(), rect.top()),
        (ResizeCorner::Right, rect.right(), cy),
        (ResizeCorner::BottomRight, rect.right(), rect.bottom()),
        (ResizeCorner::Bottom, cx, rect.bottom()),
        (ResizeCorner::BottomLeft, rect.left(), rect.bottom()),
        (ResizeCorner::Left, rect.left(), cy),
    ];
    candidates.into_iter().find_map(|(corner, x, y)| {
        ((at.x - x).abs() <= d && (at.y - y).abs() <= d).then_some(corner)
    })
}

/// 按抓到的控制点重建矩形：角拖两个方向，边只改一个方向。
fn resize_rect(before: Rect<Logical>, handle: ResizeCorner, at: Point<Logical>) -> Rect<Logical> {
    let min = Shape::MIN_EXTENT;
    let mut rect = match handle {
        ResizeCorner::TopLeft => Rect::from_points(Point::new(before.right(), before.bottom()), at),
        ResizeCorner::TopRight => Rect::from_points(Point::new(before.left(), before.bottom()), at),
        ResizeCorner::BottomLeft => Rect::from_points(Point::new(before.right(), before.top()), at),
        ResizeCorner::BottomRight => Rect::from_points(Point::new(before.left(), before.top()), at),
        ResizeCorner::Top => Rect::new(
            before.left(),
            at.y.min(before.bottom() - min),
            before.size.width,
            before.bottom() - at.y.min(before.bottom() - min),
        ),
        ResizeCorner::Bottom => Rect::new(
            before.left(),
            before.top(),
            before.size.width,
            (at.y - before.top()).max(min),
        ),
        ResizeCorner::Left => Rect::new(
            at.x.min(before.right() - min),
            before.top(),
            before.right() - at.x.min(before.right() - min),
            before.size.height,
        ),
        ResizeCorner::Right => Rect::new(
            before.left(),
            before.top(),
            (at.x - before.left()).max(min),
            before.size.height,
        ),
    };
    if rect.size.width < min {
        rect.size.width = min;
    }
    if rect.size.height < min {
        rect.size.height = min;
    }
    rect
}

fn set_shape_rect(shape: &mut Shape, rect: Rect<Logical>) {
    match shape {
        Shape::Rect { rect: r, .. }
        | Shape::Ellipse { rect: r, .. }
        | Shape::Mosaic { rect: r, .. } => {
            *r = rect;
        }
        // 步骤圆点按外接框中心缩放，保持正圆。
        Shape::Step { center, size, .. } => {
            *size =
                (rect.size.width.min(rect.size.height) as f32).clamp(MIN_STEP_SIZE, MAX_STEP_SIZE);
            *center = rect.center();
        }
        // 画笔和荧光笔是点集：缩放手柄按外接框等比映射每个点。
        Shape::Pen { points, .. } | Shape::Highlight { points, .. } => {
            let old = points_bounds(points);
            if old.size.width < 0.01 || old.size.height < 0.01 {
                for point in points {
                    point.x = rect.center().x;
                    point.y = rect.center().y;
                }
                return;
            }
            for point in points {
                let tx = (point.x - old.left()) / old.size.width;
                let ty = (point.y - old.top()) / old.size.height;
                point.x = rect.left() + tx * rect.size.width;
                point.y = rect.top() + ty * rect.size.height;
            }
        }
        _ => {}
    }
}

fn translate_shape(shape: &mut Shape, dx: f64, dy: f64) {
    match shape {
        Shape::Rect { rect, .. } | Shape::Ellipse { rect, .. } | Shape::Mosaic { rect, .. } => {
            rect.origin.x += dx;
            rect.origin.y += dy;
        }
        Shape::Arrow { from, to, .. } => {
            from.x += dx;
            from.y += dy;
            to.x += dx;
            to.y += dy;
        }
        Shape::Pen { points, .. } | Shape::Highlight { points, .. } => {
            for point in points {
                point.x += dx;
                point.y += dy;
            }
        }
        Shape::Step { center, .. } => {
            center.x += dx;
            center.y += dy;
        }
        Shape::Text { origin, .. } => {
            origin.x += dx;
            origin.y += dy;
        }
    }
}

fn set_stroke(shape: &mut Shape, delta: f32) -> bool {
    match shape {
        Shape::Rect { stroke, .. }
        | Shape::Ellipse { stroke, .. }
        | Shape::Arrow { stroke, .. }
        | Shape::Pen { stroke, .. }
        | Shape::Highlight { stroke, .. } => {
            let next = (*stroke + delta).clamp(1.0, 24.0);
            if (next - *stroke).abs() < f32::EPSILON {
                return false;
            }
            *stroke = next;
            true
        }
        Shape::Step { size, .. } => {
            let next = (*size + delta).clamp(MIN_STEP_SIZE, MAX_STEP_SIZE);
            if (next - *size).abs() < f32::EPSILON {
                return false;
            }
            *size = next;
            true
        }
        Shape::Mosaic { .. } | Shape::Text { .. } => false,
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

    fn type_text(a: &mut Annotator, at: (f64, f64), text: &str) {
        a.set_tool(Tool::Text);
        a.press(p(at.0, at.1));
        a.insert_text(text);
        assert!(a.finish_text());
    }

    #[test]
    fn edit_text_keeps_original_position_and_size() {
        let mut a = Annotator::new();
        type_text(&mut a, (40.0, 60.0), "旧文案");
        assert!(a.edit_text(0));
        let draft = a.text_draft().expect("应进入编辑");
        assert_eq!(draft.text, "旧文案", "重编辑要带上原文，不是空白重打");
        assert_eq!(draft.size, TEXT_SIZE);
        assert_eq!(a.editing_index(), Some(0));

        a.insert_text("新");
        assert!(a.finish_text());
        let Shape::Text { text, origin, .. } = &a.shapes()[0] else {
            panic!("应是文字");
        };
        assert_eq!(text, "旧文案新");
        assert_eq!(
            (origin.x, origin.y),
            (40.0, 60.0),
            "位置不该被点中的位置带跑"
        );
        assert_eq!(a.shapes().len(), 1, "原地改，不该多出一条");
    }

    #[test]
    fn undo_after_text_edit_restores_previous_text() {
        let mut a = Annotator::new();
        type_text(&mut a, (10.0, 10.0), "第一版");
        assert!(a.edit_text(0));
        a.insert_text("-第二版");
        assert!(a.finish_text());

        assert!(a.undo(), "编辑也应可撤销");
        let Shape::Text { text, .. } = &a.shapes()[0] else {
            panic!("应是文字");
        };
        assert_eq!(text, "第一版");

        assert!(a.redo());
        let Shape::Text { text, .. } = &a.shapes()[0] else {
            panic!("应是文字");
        };
        assert_eq!(text, "第一版-第二版");
    }

    #[test]
    fn escape_from_edit_leaves_text_untouched() {
        let mut a = Annotator::new();
        type_text(&mut a, (10.0, 10.0), "原文");
        assert!(a.edit_text(0));
        a.insert_text("乱改");
        a.cancel_text();
        let Shape::Text { text, .. } = &a.shapes()[0] else {
            panic!("应是文字");
        };
        assert_eq!(text, "原文");
    }

    #[test]
    fn backspace_removes_last_char() {
        let mut a = Annotator::new();
        a.set_tool(Tool::Text);
        a.press(p(0.0, 0.0));
        a.insert_text("中文abc");
        assert!(a.backspace_text());
        assert_eq!(a.text_draft().expect("还在输入").text, "中文ab");
        assert!(a.backspace_text());
        assert_eq!(a.text_draft().expect("还在输入").text, "中文a");
        for _ in 0..3 {
            a.backspace_text();
        }
        assert_eq!(a.text_draft().expect("还在输入").text, "");
        assert!(!a.backspace_text(), "空了就不该再返回 true");
    }

    #[test]
    fn text_size_is_clamped_and_applies_to_draft() {
        let mut a = Annotator::new();
        a.set_tool(Tool::Text);
        a.press(p(0.0, 0.0));
        a.set_text_size(200.0);
        assert_eq!(a.text_size(), MAX_TEXT_SIZE);
        assert_eq!(a.text_draft().expect("还在输入").size, MAX_TEXT_SIZE);
        a.set_text_size(1.0);
        assert_eq!(a.text_size(), MIN_TEXT_SIZE);
        a.insert_text("大");
        assert!(a.finish_text());
        let Shape::Text { size, .. } = &a.shapes()[0] else {
            panic!("应是文字");
        };
        assert_eq!(*size, MIN_TEXT_SIZE);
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

    #[test]
    fn select_press_on_blank_returns_false_for_frame_move() {
        let mut a = Annotator::new();
        a.set_tool(Tool::Select);
        assert!(!a.select_press(p(10.0, 10.0)));
    }

    #[test]
    fn select_drag_moves_shape_and_undo_restores() {
        let mut a = Annotator::new();
        a.press(p(10.0, 10.0));
        a.drag(p(60.0, 50.0));
        assert!(a.release());

        a.set_tool(Tool::Select);
        assert!(a.begin_move(p(20.0, 20.0)));

        let Shape::Rect { rect, .. } = &a.shapes()[0] else {
            panic!("应是矩形");
        };
        let before = (rect.left(), rect.top());

        a.move_to(p(40.0, 30.0));
        assert!(a.finish_move());
        let Shape::Rect { rect, .. } = &a.shapes()[0] else {
            panic!("应是矩形");
        };
        assert_eq!(
            (rect.left(), rect.top()),
            (before.0 + 20.0, before.1 + 10.0)
        );

        assert!(a.undo());
        let Shape::Rect { rect, .. } = &a.shapes()[0] else {
            panic!("应是矩形");
        };
        assert_eq!((rect.left(), rect.top()), before);
    }

    #[test]
    fn select_click_without_drag_does_not_add_history() {
        let mut a = Annotator::new();
        a.press(p(10.0, 10.0));
        a.drag(p(60.0, 50.0));
        assert!(a.release());

        a.set_tool(Tool::Select);
        let steps = a.history.len();
        a.begin_move(p(30.0, 30.0));
        a.move_to(p(30.0, 30.0));
        assert!(!a.finish_move());
        assert_eq!(a.history.len(), steps);
    }

    #[test]
    fn delete_selected_can_be_undo_and_redo() {
        let mut a = Annotator::new();
        a.press(p(10.0, 10.0));
        a.drag(p(60.0, 50.0));
        assert!(a.release());
        a.press(p(80.0, 80.0));
        a.drag(p(120.0, 120.0));
        assert!(a.release());
        assert_eq!(a.shapes().len(), 2);

        a.set_tool(Tool::Select);
        assert_eq!(a.select_at(p(100.0, 100.0)), Some(1));
        assert!(a.delete_selected());
        assert_eq!(a.shapes().len(), 1);

        assert!(a.undo());
        assert_eq!(a.shapes().len(), 2);
        assert!(a.redo());
        assert_eq!(a.shapes().len(), 1);
    }

    #[test]
    fn stroke_adjust_skips_shapes_without_stroke() {
        let mut a = Annotator::new();
        a.press(p(10.0, 10.0));
        a.drag(p(60.0, 50.0));
        assert!(a.release());
        a.set_tool(Tool::Select);
        assert_eq!(a.select_at(p(30.0, 30.0)), Some(0));
        let Shape::Rect { stroke, .. } = &a.shapes()[0] else {
            panic!("应是矩形");
        };
        let before = *stroke;
        assert!(a.adjust_selected_stroke(2.0));
        let Shape::Rect { stroke, .. } = &a.shapes()[0] else {
            panic!("应是矩形");
        };
        assert_eq!(*stroke, before + 2.0);
    }

    #[test]
    fn pen_still_draws_inside_an_existing_box() {
        let mut a = Annotator::new();
        a.press(p(10.0, 10.0));
        a.drag(p(110.0, 60.0));
        a.release();
        a.set_tool(Tool::Pen);
        assert!(!a.grab_box_at(p(60.0, 35.0)));
        a.press(p(40.0, 30.0));
        a.drag(p(80.0, 40.0));
        a.release();
        assert_eq!(a.tool(), Tool::Pen);
        assert_eq!(a.shapes().len(), 2, "框内这一笔应该照常落下");
    }

    #[test]
    fn edge_handle_resizes_only_that_side() {
        let mut a = Annotator::new();
        a.press(p(10.0, 10.0));
        a.drag(p(110.0, 60.0));
        a.release();
        a.set_tool(Tool::Select);
        a.press(p(60.0, 35.0));
        a.release();
        // 抓右边中点，只把宽度拖大，高度不变。
        a.press(p(110.0, 35.0));
        a.drag(p(150.0, 35.0));
        a.release();
        let Shape::Rect { rect, .. } = &a.shapes()[0] else {
            panic!("应是矩形");
        };
        assert!((rect.origin.x - 10.0).abs() < 0.01);
        assert!((rect.size.width - 140.0).abs() < 0.01);
        assert!((rect.size.height - 50.0).abs() < 0.01);
    }

    #[test]
    fn clicking_a_box_with_draw_tool_switches_to_select_and_drags_it() {
        let mut a = Annotator::new();
        a.press(p(10.0, 10.0));
        a.drag(p(110.0, 60.0));
        a.release();
        a.set_tool(Tool::Rect);
        assert!(a.grab_box_at(p(60.0, 35.0)));
        assert_eq!(a.tool(), Tool::Select);
        a.drag(p(70.0, 45.0));
        a.release();
        let Shape::Rect { rect, .. } = &a.shapes()[0] else {
            panic!("应是矩形");
        };
        assert!((rect.origin.x - 20.0).abs() < 0.01);
        assert!((rect.origin.y - 20.0).abs() < 0.01);
        assert!(a.can_undo());
    }

    #[test]
    fn selected_box_can_be_resized_from_its_corner() {
        let mut a = Annotator::new();
        a.press(p(10.0, 10.0));
        a.drag(p(110.0, 60.0));
        a.release();
        a.set_tool(Tool::Select);
        // 先选中矩形，再从右下角往外拖。
        a.press(p(60.0, 35.0));
        a.release();
        assert_eq!(a.selected(), Some(0));
        a.press(p(110.0, 60.0));
        a.drag(p(140.0, 90.0));
        a.release();
        let Shape::Rect { rect, .. } = &a.shapes()[0] else {
            panic!("应是矩形");
        };
        assert!((rect.size.width - 130.0).abs() < 0.01, "宽度应跟着角拖大");
        assert!((rect.size.height - 80.0).abs() < 0.01, "高度应跟着角拖大");
        assert!(a.can_undo());
    }

    #[test]
    fn wrap_text_breaks_cjk_by_width_and_keeps_manual_lines() {
        let out = wrap_text("一二三四五", 14.0, 28.0);
        assert_eq!(out, "一二\n三四\n五");
        assert_eq!(wrap_text("一\n二", 14.0, 28.0), "一\n二");
    }

    #[test]
    fn wrap_text_breaks_english_on_space() {
        let out = wrap_text("hello world", 10.0, 60.0);
        assert_eq!(out, "hello\nworld");
    }

    #[test]
    fn finish_text_wraps_to_limit_and_bounds_grow() {
        let mut a = Annotator::new();
        a.set_text_limit(28.0);
        a.set_tool(Tool::Text);
        a.press(p(0.0, 20.0));
        a.insert_text("一二三四五");
        assert!(a.finish_text());
        let Shape::Text { text, .. } = &a.shapes()[0] else {
            panic!("应是文字");
        };
        assert_eq!(text, "一二\n三四\n五");
        let bounds = shape_bounds(&a.shapes()[0]);
        assert!(bounds.size.height > 14.0 * 2.0);
    }

    #[test]
    fn highlighter_keeps_its_own_size_color_and_cap() {
        let mut a = Annotator::new();
        a.set_tool(Tool::Highlight);
        assert_eq!(a.stroke(), HIGHLIGHT_STROKE);
        assert_eq!(a.color(), DEFAULT_HIGHLIGHT);
        assert!(!a.highlight_round());

        a.set_stroke(8.0);
        a.set_color([0, 200, 255, 120]);
        a.set_highlight_round(true);

        // 切回画笔：画笔的粗细/颜色不被荧光笔覆盖。
        a.set_tool(Tool::Pen);
        assert_eq!(a.stroke(), 3.0);
        assert_eq!(a.color(), DEFAULT_INK);

        // 再切回荧光笔：之前调好的样式还在。
        a.set_tool(Tool::Highlight);
        assert_eq!(a.stroke(), 8.0);
        assert_eq!(a.color(), [0, 200, 255, 120]);
        assert!(a.highlight_round());
    }

    #[test]
    fn step_tool_numbers_in_order_and_reuses_after_undo() {
        let mut a = Annotator::new();
        a.set_tool(Tool::Step);
        for x in [40.0, 80.0, 120.0] {
            a.press(p(x, 40.0));
            assert_eq!(a.shapes().len(), (x / 40.0) as usize);
            a.finish_text();
        }
        let numbers: Vec<u32> = a
            .shapes()
            .iter()
            .filter_map(|shape| match shape {
                Shape::Step { number, .. } => Some(*number),
                _ => None,
            })
            .collect();
        assert_eq!(numbers, vec![1, 2, 3]);

        a.undo();
        a.press(p(160.0, 40.0));
        a.release();
        let last = a.shapes().last().expect("还有步骤");
        assert!(matches!(last, Shape::Step { number: 3, .. }));
        a.finish_text();
    }

    #[test]
    fn step_tool_style_is_independent_and_sized_by_slider() {
        let mut a = Annotator::new();
        a.set_tool(Tool::Step);
        assert_eq!(a.stroke(), STEP_SIZE);
        assert_eq!(a.color(), DEFAULT_STEP);
        a.set_stroke(40.0);
        assert_eq!(a.stroke(), 40.0);
        a.press(p(50.0, 50.0));
        a.finish_text();
        assert!(matches!(a.shapes()[0], Shape::Step { size: 40.0, .. }));
        // 切到画笔不应把步骤的大小/颜色带走。
        a.set_tool(Tool::Pen);
        assert_eq!(a.stroke(), 3.0);
        a.set_tool(Tool::Step);
        assert_eq!(a.stroke(), 40.0);
    }

    #[test]
    fn step_caption_is_typed_above_and_step_can_be_dragged() {
        let mut a = Annotator::new();
        a.set_tool(Tool::Step);
        a.press(p(80.0, 80.0));
        a.insert_text("点击这里");
        assert!(a.is_typing());
        assert!(a.finish_text());
        assert!(matches!(
            a.shapes()[0],
            Shape::Step { ref label, .. } if label == "点击这里"
        ));

        // 仍停留在步骤工具：按住编号本身应当拖动，而不是再落一个。
        let count = a.shapes().len();
        a.press(p(80.0, 80.0));
        a.drag(p(120.0, 110.0));
        assert!(a.release());
        assert_eq!(a.shapes().len(), count);
        assert!(matches!(
            a.shapes()[0],
            Shape::Step { center, .. } if center == p(120.0, 110.0)
        ));

        // 点空白仍然新增编号，并且自动接着编号。
        a.press(p(240.0, 120.0));
        assert_eq!(a.shapes().len(), count + 1);
    }

    #[test]
    fn step_resize_keeps_a_square_and_center() {
        let mut shape = Shape::Step {
            center: p(50.0, 50.0),
            number: 1,
            size: 30.0,
            color: DEFAULT_STEP,
            label: String::new(),
        };
        set_shape_rect(&mut shape, Rect::new(20.0, 20.0, 80.0, 60.0));
        let Shape::Step { center, size, .. } = shape else {
            panic!("应是步骤点");
        };
        assert_eq!(center, p(60.0, 50.0));
        assert_eq!(size, 48.0);
    }

    #[test]
    fn resizing_highlight_maps_points_into_new_bounds() {
        let mut shape = Shape::Highlight {
            points: vec![p(10.0, 10.0), p(110.0, 30.0)],
            stroke: 16.0,
            color: DEFAULT_HIGHLIGHT,
            round: false,
        };
        set_shape_rect(&mut shape, Rect::new(20.0, 40.0, 200.0, 60.0));
        let Shape::Highlight { points, .. } = shape else {
            panic!("应是荧光笔");
        };
        assert_eq!(points[0], p(20.0, 40.0));
        assert_eq!(points[1], p(220.0, 100.0));
    }
}
