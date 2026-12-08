//! 贴图窗口：把一张裁剪帧钉在屏幕最上层。
//!
//! 每个贴图是独立窗口（winit 多窗口），由 `App` 统一持有。交互刻意做得窄：
//! 按住拖、滚轮缩放、⌥+滚轮调透明度、悬停右上角出「关闭 / 透明度」两个按钮、
//! Esc / ⌘W 关掉、⌘C 复制。不做右键菜单和点击穿透——那需要平台私有窗口样式，
//! 留到后面单独一轮。
//!
//! 与覆盖层的关系：覆盖层会话结束时把成品帧交出来，贴图窗只吃成品，
//! 不共享任何渲染状态，所以贴图不会因为「旧会话被重置」而变空白。

use std::sync::Arc;
use std::time::Instant;

use fraqon_capture::Frame;
use fraqon_core::Point;
use fraqon_overlay::pin::PinButton;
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
    /// 鼠标当前压着哪个按钮（`None` = 不在窗口里，或只是压在图上）。
    hover: Option<PinButton>,
    /// 最近一次光标位置（物理像素）。按下事件本身不带坐标，得记上一次的。
    cursor: winit::dpi::PhysicalPosition<f64>,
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
            // 半透明贴图要能透出下面的桌面：窗口本身得是透明窗，
            // 否则降低图层不透明度只会跟窗口底色混，看起来发灰。
            .with_transparent(true)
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
            hover: None,
            cursor: winit::dpi::PhysicalPosition::new(0.0, 0.0),
        };
        pin.render();
        Some(pin)
    }

    /// 重画一次。缩放过就先让 `Presenter` 换缓冲尺寸，再整张重采样。
    pub(crate) fn render(&mut self) {
        let start = Instant::now();
        let (w, h) = self.state.buffer_size(self.frame.size, self.frame.scale);
        self.presenter.resize(w, h, self.frame.scale);
        // 控件常画在缓冲里，窗口整体透明度交给 CALayer。
        self.presenter.set_opacity(self.state.opacity());
        fraqon_overlay::render_pin(
            self.presenter.buffer_mut(),
            w,
            h,
            &self.frame,
            Theme::DARK,
            self.hover,
            self.state.opacity(),
        );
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

    /// 光标进了窗口哪个位置。返回 true 表示悬停态变了，需要重绘。
    pub(crate) fn hover_at(&mut self, position: winit::dpi::PhysicalPosition<f64>) -> bool {
        self.cursor = position;
        let size = self.window.inner_size();
        let scale = self.frame.scale.max(0.01);
        let at = Point::new(position.x / scale, position.y / scale);
        let next = fraqon_overlay::pin::hit_controls(
            fraqon_core::geometry::Size::new(
                f64::from(size.width) / scale,
                f64::from(size.height) / scale,
            ),
            at,
        );
        self.set_hover(next)
    }

    pub(crate) fn clear_hover(&mut self) -> bool {
        self.set_hover(None)
    }

    fn set_hover(&mut self, next: Option<PinButton>) -> bool {
        if self.hover == next {
            return false;
        }
        self.hover = next;
        true
    }

    /// 光标此刻压着的按钮；`None` 表示这一下该当拖动。
    pub(crate) fn hit_current(&self) -> Option<PinButton> {
        let size = self.window.inner_size();
        let scale = self.frame.scale.max(0.01);
        fraqon_overlay::pin::hit_controls(
            fraqon_core::geometry::Size::new(
                f64::from(size.width) / scale,
                f64::from(size.height) / scale,
            ),
            Point::new(self.cursor.x / scale, self.cursor.y / scale),
        )
    }

    /// 点一下透明度按钮：按 10% 一档往下走，到底了回到 100%。
    pub(crate) fn cycle_opacity(&mut self) -> bool {
        if !self.state.opacity_by_step(-2.0) {
            return self.state.set_opacity(1.0);
        }
        true
    }

    pub(crate) fn opacity_by_step(&mut self, steps: f32) -> bool {
        self.state.opacity_by_step(steps)
    }
}
