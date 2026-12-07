//! 贴图窗口：置顶显示、缩放、透明度、点击穿透。
//!
//! 待实现（P0）。职责边界：
//!
//! - 每个贴图是独立窗口，由 `fraqon-app` 统一管理生命周期
//! - 贴图内容不可变，缩放只影响显示，不重采样原图
//! - 点击穿透依赖平台能力，走 `fraqon-platform`

#[derive(Debug, Default)]
pub struct Pin;
