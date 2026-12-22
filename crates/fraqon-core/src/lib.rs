//! Fraqon 核心逻辑：与平台无关、无第三方依赖，可完全单测。
//!
//! 平台相关的东西（窗口、抓屏、热键、剪贴板）一律不进这个 crate。

pub mod annotate;
pub mod color;
pub mod geometry;
pub mod magnifier;
pub mod scroll;
pub mod selection;
pub mod snap;
pub mod text;

pub use annotate::{Annotator, Shape, TextDraft, Tool};
pub use geometry::{DisplaySpace, Global, ImageSpace, Logical, Physical, Point, Rect, Size};
