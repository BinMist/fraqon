//! Fraqon 核心逻辑：与平台无关、无第三方依赖，可完全单测。
//!
//! 平台相关的东西（窗口、抓屏、热键、剪贴板）一律不进这个 crate。

pub mod geometry;
pub mod selection;

pub use geometry::{DisplaySpace, Global, ImageSpace, Logical, Physical, Point, Rect, Size};
