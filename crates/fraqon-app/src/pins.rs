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
use winit::dpi::{LogicalPosition, LogicalSize};
use winit::event_loop::ActiveEventLoop;
use winit::platform::macos::WindowAttributesExtMacOS;
use winit::window::{Window, WindowAttributes, WindowLevel};

use crate::present::Presenter;

/// 新贴图窗的初始外观，全部来自偏好。
#[derive(Clone, Copy, Debug)]
pub(crate) struct PinOptions {
    /// 显示关闭/透明度按钮。
    pub(crate) buttons: bool,
    /// 双击左键关闭。
    pub(crate) double_click: bool,
    /// 只留在创建时的桌面。
    pub(crate) single_space: bool,
    /// 圆角（逻辑点）。
    pub(crate) corner: f32,
    /// 不透明度 0.0–1.0。
    pub(crate) opacity: f32,
    /// 窗口底下要不要铺毛玻璃（半透明贴图与空角会透出模糊的桌面）。
    pub(crate) material: bool,
}

pub(crate) struct PinWindow {
    pub(crate) window: Arc<Window>,
    presenter: Presenter,
    frame: Frame,
    pub(crate) state: PinState,
    /// 鼠标当前压着哪个按钮（`None` = 不在窗口里，或只是压在图上）。
    hover: Option<PinButton>,
    /// 最近一次光标位置（物理像素）。按下事件本身不带坐标，得记上一次的。
    cursor: winit::dpi::PhysicalPosition<f64>,
    options: PinOptions,
    /// 上一次左键按下的时刻与位置，用来认双击。
    last_press: Option<(Instant, winit::dpi::PhysicalPosition<f64>)>,
    /// 攒着还没画的滚轮步数：触控板一次推十几条事件，逐条重排窗口会卡。
    zoom_pending: f32,
}

/// 双击判定窗口：0.45 秒内、同一处 5pt 以内。
const DOUBLE_CLICK_MS: u64 = 450;
const DOUBLE_CLICK_SLOP: f64 = 5.0;

impl PinWindow {
    /// 在屏幕 `origin`（逻辑点）处钉一张图。尺寸按帧的物理像素和抓帧比例算，
    /// 1:1 显示时看起来和原选区一模一样。
    pub(crate) fn new(
        event_loop: &ActiveEventLoop,
        frame: Frame,
        origin: Point<Logical>,
        options: PinOptions,
    ) -> Option<Self> {
        let mut state = PinState::new(origin);
        state.set_opacity(options.opacity.max(fraqon_pin::MIN_OPACITY));
        let logical = state.window_size(frame.size, frame.scale);
        let attrs: WindowAttributes = Window::default_attributes()
            .with_title("Fraqon Pin")
            .with_decorations(false)
            .with_resizable(false)
            .with_window_level(WindowLevel::AlwaysOnTop)
            // AppKit 默认给窗口挂一圈系统投影。贴图本身是「图片 + 圆角」，
            // 这圈投影会被当成灰色蒙版 / 厚边框，和 iShot 的贴图观感不符。
            .with_has_shadow(false)
            // 半透明贴图要能透出下面的桌面：窗口本身得是透明窗，
            // 否则降低图层不透明度只会跟窗口底色混，看起来发灰。
            .with_transparent(true)
            .with_inner_size(LogicalSize::new(logical.width, logical.height))
            .with_position(LogicalPosition::new(origin.x, origin.y));
        let window = Arc::new(event_loop.create_window(attrs).ok()?);

        let (w, h) = state.buffer_size(frame.size, frame.scale);
        let presenter = Presenter::new(&window, w, h, frame.scale)?;
        let mut pin = Self {
            window: window.clone(),
            presenter,
            frame,
            state,
            hover: None,
            cursor: winit::dpi::PhysicalPosition::new(0.0, 0.0),
            options,
            last_press: None,
            zoom_pending: 0.0,
        };
        if options.material {
            // 贴图内容不透明时这层被完全盖住；只有降到半透明才看得见。
            crate::vibrancy::install_rounded(&window, 0.0, options.corner);
        }
        // 贴图通常挂在别人的窗口上面，那时 App 不在前台：不装这条，
        // 第一下点击只会把 App 拉起来，× 和拖拽都得点两下。
        crate::firstmouse::install(&window);
        pin.apply_space_behavior(options.single_space);
        pin.render();
        Some(pin)
    }

    /// 重画一次。按窗口此刻的真实物理尺寸重采样，并把图层 frame 同步到根图层。
    ///
    /// 不能用 `state.buffer_size`：窗口缩放是异步落地的，算出来的目标尺寸和
    /// 这一帧的真实 bounds 可能差一帧，图层就会先跟着窗口缩、内容晚一拍。
    pub(crate) fn render(&mut self) {
        let start = Instant::now();
        let actual = self.window.inner_size();
        let scale = self.window.scale_factor();
        let (w, h) = if actual.width > 0 && actual.height > 0 {
            (actual.width, actual.height)
        } else {
            self.state.buffer_size(self.frame.size, self.frame.scale)
        };
        self.presenter.sync(w, h, scale);
        // 控件常画在缓冲里，窗口整体透明度交给 CALayer。
        self.presenter.set_opacity(self.state.opacity());
        fraqon_overlay::render_pin(
            self.presenter.buffer_mut(),
            w,
            h,
            &self.frame,
            self.hover,
            self.state.opacity(),
            self.options.corner * scale as f32,
            self.options.buttons,
        );
        self.presenter.present();
        tracing::debug!(
            "贴图重绘 {w}×{h} {:.2} ms",
            start.elapsed().as_secs_f64() * 1e3
        );
    }

    /// 滚轮缩放，锚定左上角（窗口跟着变大变小，位置不动）。
    pub(crate) fn zoom(&mut self, steps: f32) {
        // 只记账，真正的缩放在 `flush_zoom` 里一次做完：触控板一推是十几条事件，
        // 每条都重设窗口尺寸 + 全图重画，就会一顿一顿。
        self.zoom_pending = (self.zoom_pending + steps).clamp(-8.0, 8.0);
    }

    pub(crate) fn has_pending_zoom(&self) -> bool {
        self.zoom_pending.abs() > f32::EPSILON
    }

    /// 把攒下的滚轮步数一次应用：改窗口尺寸 + 重画一张。
    ///
    /// 缩放锚点取光标：光标压着哪个像素，放大缩小后那个像素还在原地。
    /// 旧版固定左上角，放大时整张图会往右下跑，手感离 iShot 很远。
    pub(crate) fn flush_zoom(&mut self) {
        let steps = std::mem::take(&mut self.zoom_pending);
        if steps == 0.0 {
            return;
        }
        let old = self.state.window_size(self.frame.size, self.frame.scale);
        if !self.state.zoom_by_step(steps) {
            return;
        }
        let next = self.state.window_size(self.frame.size, self.frame.scale);
        let scale = self.frame.scale.max(0.01);
        let anchor = Point::new(self.cursor.x / scale, self.cursor.y / scale);
        let origin = fraqon_pin::zoom_anchor(self.state.origin(), old, next, anchor);
        self.state.set_origin(origin);
        let _ = self
            .window
            .request_inner_size(LogicalSize::new(next.width, next.height));
        self.window
            .set_outer_position(LogicalPosition::new(origin.x, origin.y));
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
            self.options.buttons,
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
            self.options.buttons,
        )
    }

    /// 这一次左键按下算不算双击（0.45 s 内、原地）。算就清掉标记，只认一次。
    pub(crate) fn take_double_click(&mut self) -> bool {
        if !self.options.double_click {
            return false;
        }
        let now = Instant::now();
        let near = self.last_press.is_some_and(|(at, pos)| {
            now.duration_since(at).as_millis() as u64 <= DOUBLE_CLICK_MS
                && (pos.x - self.cursor.x).abs() <= DOUBLE_CLICK_SLOP
                && (pos.y - self.cursor.y).abs() <= DOUBLE_CLICK_SLOP
        });
        if near {
            self.last_press = None;
            return true;
        }
        self.last_press = Some((now, self.cursor));
        false
    }

    /// 「固定在单个桌面上」：`CanJoinAllSpaces` 会跟着切桌面走，去掉它就留在原桌面。
    fn apply_space_behavior(&self, single_space: bool) {
        use objc2::MainThreadMarker;
        use objc2_app_kit::NSWindowCollectionBehavior;
        use winit::raw_window_handle::{HasWindowHandle, RawWindowHandle};

        let Ok(handle) = self.window.window_handle() else {
            return;
        };
        let RawWindowHandle::AppKit(handle) = handle.as_raw() else {
            return;
        };
        let Some(_mtm) = MainThreadMarker::new() else {
            return;
        };
        // SAFETY: ns_view 由 winit 提供，窗口在本调用期间存活，调用都在主线程。
        unsafe {
            let view = &*handle.ns_view.as_ptr().cast::<objc2_app_kit::NSView>();
            let Some(ns_window) = view.window() else {
                return;
            };
            let behavior = ns_window.collectionBehavior();
            let next = if single_space {
                behavior - NSWindowCollectionBehavior::CanJoinAllSpaces
            } else {
                behavior | NSWindowCollectionBehavior::CanJoinAllSpaces
            };
            ns_window.setCollectionBehavior(next);
        }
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
