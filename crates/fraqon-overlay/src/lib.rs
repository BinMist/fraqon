//! 覆盖层：选区、准星、放大镜、标注绘制。
//!
//! 待实现（M1）。职责边界：
//!
//! - 只消费 [`fraqon_capture::Frame`]，自己不做抓屏
//! - 只调用 [`fraqon_ui`] 的令牌绘制，不写魔法数字
//! - 选区状态由 `fraqon_core::selection` 维护，这里只负责「画出它」
//!
//! 待定的两个技术点：
//! 1. Skia 的 GPU 后端在 macOS（Metal）与 Windows（D3D12）上的 surface 创建路径
//! 2. 预热窗口里如何复用同一块 surface，避免每次唤醒重建

#[derive(Debug, Default)]
pub struct Overlay;

pub mod annotate;
pub mod applist;
pub mod clipview;
pub mod export;
pub mod noteedit;
pub mod pin;
pub mod pinlib;
pub mod prefs;
pub mod recthumb;
pub mod renderer;
pub mod shelfview;
pub mod shell;
pub mod textview;
pub mod traymenu;

pub use annotate::{AnnotateView, TOOL_ORDER, ToolbarButton};
pub use export::{Decoration, decorate};
pub use pin::render_pin;
pub use prefs::{PrefsItem, PrefsScene, PrefsTab};
pub use renderer::{Backdrop, CursorKind, OverlayRenderer, OverlayScene};
