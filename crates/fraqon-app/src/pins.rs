//! 贴图窗口：把一张裁剪帧钉在屏幕最上层。
//!
//! 每个贴图是独立窗口（winit 多窗口），由 `App` 统一持有。交互刻意做得窄：
//! 按住拖、滚轮缩放、Esc / ⌘W 关掉、⌘C 复制。不做右键菜单和点击穿透——
//! 那需要平台私有窗口样式，留到后面单独一轮。
//!
//! 与覆盖层的关系：覆盖层会话结束时把成品帧交出来，贴图窗只吃成品，
//! 不共享任何渲染状态，所以贴图不会因为「旧会话被重置」而变空白。

use std::sync::Arc;
use std::time::Instant;

use fraqon_capture::Frame;
use fraqon_core::Point;
use fraqon_pin::{Logical, PinState};
use fraqon_ui::Theme;
use winit::dpi::{LogicalPosition, LogicalSize};
use winit::event_loop::ActiveEventLoop;
use winit::window::{Window, WindowAttributes, WindowLevel};

use crate::present::Presenter;

pub(crate) struct PinWindow {
    pub(crate) window: Arc<Window>,
    presenter: Presenter,
    frame: Frame,
    pub(crate) state: PinState,
}

impl PinWindow {
    /// 在屏幕 `origin`（逻辑点）处钉一张图。尺寸按帧的物理像素和抓帧比例算，
    /// 1:1 显示时看起来和原选区一模一样。
    pub(crate) fn new(
        event_loop: &ActiveEventLoop,
        frame: Frame,
        origin: Point<Logical>,
    ) -> Option<Self> {
        let state = PinState::new(origin);
        let logical = state.window_size(frame.size, frame.scale);
        let attrs: WindowAttributes = Window::default_attributes()
            .with_title("Fraqon Pin")
            .with_decorations(false)
            .with_resizable(false)
            .with_window_level(WindowLevel::AlwaysOnTop)
            .with_inner_size(LogicalSize::new(logical.width, logical.height))
            .with_position(LogicalPosition::new(origin.x, origin.y));
        let window = Arc::new(event_loop.create_window(attrs).ok()?);

        let (w, h) = state.buffer_size(frame.size, frame.scale);
        let presenter = Presenter::new(&window, w, h, frame.scale)?;
        let mut pin = Self {
            window,
            presenter,
            frame,
            state,
        };
        pin.render();
        Some(pin)
    }

    /// 重画一次。缩放过就先让 `Presenter` 换缓冲尺寸，再整张重采样。
    pub(crate) fn render(&mut self) {
        let start = Instant::now();
        let (w, h) = self.state.buffer_size(self.frame.size, self.frame.scale);
        self.presenter.resize(w, h, self.frame.scale);
        fraqon_overlay::render_pin(self.presenter.buffer_mut(), w, h, &self.frame, Theme::DARK);
        self.presenter.present();
        tracing::debug!(
            "贴图重绘 {w}×{h} {:.2} ms",
            start.elapsed().as_secs_f64() * 1e3
        );
    }

    /// 滚轮缩放，锚定左上角（窗口跟着变大变小，位置不动）。
    pub(crate) fn zoom(&mut self, steps: f32) {
        if !self.state.zoom_by_step(steps) {
            return;
        }
        let logical = self.state.window_size(self.frame.size, self.frame.scale);
        let _ = self
            .window
            .request_inner_size(LogicalSize::new(logical.width, logical.height));
        self.render();
    }

    pub(crate) fn frame(&self) -> &Frame {
        &self.frame
    }
}
