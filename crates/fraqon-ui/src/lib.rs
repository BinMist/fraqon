//! Fraqon 的自绘 UI 层：设计令牌与控件，跨平台唯一实现。
//!
//! 只有一个原则：**界面外观由数据决定，不由平台分支决定**。同一个控件在
//! macOS 与 Windows 上应当渲染出同一结果，差异只来自 [`Theme`]。

pub mod theme;

pub use theme::{Color, Radius, Spacing, Theme, contrast_ratio};
