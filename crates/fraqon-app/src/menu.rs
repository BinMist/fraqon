//! 菜单栏下拉面板：透明无边框小窗 + 自绘卡片。
//!
//! 不用 `muda` 的系统菜单，是因为行高、分隔线、快捷键提示的对齐都改不了。
//! 这里沿用偏好窗口那套「自持像素 + CALayer」（ADR 0002），只是窗口本身
//! 无边框、透明、PopUpMenu 层级，贴在菜单栏图标正下方。
//!
//! 窗口带 12 pt 的透明边给阴影用，所以「窗口尺寸 = 面板 + 24”。

#![cfg(target_os = "macos")]

use std::sync::Arc;

use fraqon_overlay::traymenu::{self, Entry};
use fraqon_ui::Theme;
use winit::dpi::{LogicalSize, PhysicalPosition};
use winit::event_loop::ActiveEventLoop;
use winit::window::{Window, WindowLevel};

use crate::present::Presenter;

pub(crate) struct MenuWindow {
    pub(crate) window: Arc<Window>,
    presenter: Presenter,
    pub(crate) entries: Vec<Entry>,
    pub(crate) hover: Option<usize>,
    theme: Theme,
    /// 是否真的拿到过焦点。刚展开时 App 还在激活中，会先来一发
    /// `Focused(false)`；只有先 `true` 过，后面的 `false` 才是「点了别处」。
    pub(crate) focused: bool,
    /// 面板展开的时刻。激活策略切换期间焦点会抖一下，这段时间里的
    /// `Focused(false)` 不能当成「点了别处」。
    pub(crate) shown_at: std::time::Instant,
    /// 最近一次光标位置（窗口内物理像素）。`MouseInput` 不带坐标，靠它命中。
    pub(crate) cursor: PhysicalPosition<f64>,
    size: (u32, u32),
    scale: f64,
}

impl MenuWindow {
    /// 在托盘图标正下方开一张面板。`anchor` 是托盘图标的物理矩形。
    pub(crate) fn new(
        event_loop: &ActiveEventLoop,
        entries: Vec<Entry>,
        theme: Theme,
        material: bool,
    ) -> Option<Self> {
        let (pw, ph) = traymenu::window_size(&entries);
        let window = Arc::new(
            event_loop
                .create_window(
                    // 带标题栏样式而不是纯 borderless：AppKit 的 borderless 窗口
                    // 天生 `canBecomeKey == false`，鼠标移动/点击/Esc 全都收不到。
                    // 这里把标题栏藏干净（透明、无标题、无红绿灯、内容铺满），
                    // 视觉上仍是圆角面板，但窗口能成为 key window。
                    {
                        use winit::platform::macos::WindowAttributesExtMacOS;
                        Window::default_attributes()
                            .with_title("Fraqon")
                            .with_decorations(true)
                            .with_transparent(true)
                            .with_titlebar_transparent(true)
                            .with_title_hidden(true)
                            .with_titlebar_buttons_hidden(true)
                            .with_fullsize_content_view(true)
                            // 后台常驻的 Accessory App 打开面板时，系统可能还没
                            // 完成激活；不接第一下鼠标，用户点「截图」就只会把
                            // 面板关掉。显式打开 acceptsFirstMouse。
                            .with_accepts_first_mouse(true)
                            .with_resizable(false)
                            .with_window_level(WindowLevel::AlwaysOnTop)
                            .with_inner_size(LogicalSize::new(pw, ph))
                            .with_visible(false)
                    },
                )
                .ok()?,
        );
        // 透明无边窗：AppKit 那边还得把窗口设成非不透明、底色清空，
        // 否则面板圆角外面那圈阴影留白会画成一块黑底。
        {
            use winit::raw_window_handle::{HasWindowHandle, RawWindowHandle};
            if let Ok(handle) = window.window_handle()
                && let RawWindowHandle::AppKit(appkit) = handle.as_raw()
            {
                // SAFETY: ns_window 由 winit 提供，窗口存活期间有效；AppKit 调用在主线程。
                unsafe {
                    use objc2_app_kit::{NSColor, NSStatusWindowLevel, NSView};
                    let view = &*appkit.ns_view.as_ptr().cast::<NSView>();
                    let ns = view.window().expect("窗口还没建好");
                    ns.setOpaque(false);
                    ns.setBackgroundColor(Some(&NSColor::clearColor()));
                    ns.setHasShadow(false);
                    ns.setLevel(NSStatusWindowLevel + 1);
                }
            }
        }
        if material {
            // 卡片铺满窗口（OUTER 为 0），圆角 10 与 traymenu 的 RADIUS 对齐。
            crate::vibrancy::install_rounded(&window, 0.0, 10.0);
        }
        let scale = window.scale_factor();
        let size = window.inner_size();
        let presenter = Presenter::new(&window, size.width, size.height, scale)?;
        Some(Self {
            window,
            presenter,
            entries,
            hover: None,
            theme,
            focused: false,
            shown_at: std::time::Instant::now(),
            cursor: PhysicalPosition::new(0.0, 0.0),
            size: (size.width, size.height),
            scale,
        })
    }

    /// 面板卡片左边缘对齐图标左边缘、正下方 8 pt，超出屏幕就往回挪。
    ///
    /// 全部用物理像素算：新窗口没上屏之前 `scale_factor()` 未必已经是 2，
    /// 拿它换算会把面板甩到屏外。
    pub(crate) fn place(&self, anchor: tray_icon::Rect) {
        let (w, h) = (f64::from(self.size.0), f64::from(self.size.1));
        // 卡片左边缘和图标左边缘对齐，往右展开（和参考图一致）。
        // 只有贴近屏幕右边时才整体往左挪，保证不出屏。
        let scale = self.scale;
        let pad = f64::from(fraqon_overlay::traymenu::OUTER) * scale; // 窗口内边距（现在不做投影，为 0）
        let left = anchor.position.x;
        let mut x = left - pad;
        let mut y = anchor.position.y + anchor.size.height as f64 - pad + 8.0;
        if let Some(monitor) = self.window.current_monitor() {
            let pos = monitor.position();
            let size = monitor.size();
            x = x.clamp(
                f64::from(pos.x) + pad,
                (f64::from(pos.x) + f64::from(size.width) - w - pad).max(f64::from(pos.x) + pad),
            );
            let max_y = f64::from(pos.y) + f64::from(size.height) - pad;
            if y + h > max_y {
                // 菜单比屏还高：贴着屏底，宁可上面被裁也不出屏。
                y = (max_y - h).max(f64::from(pos.y) + 8.0);
            }
        }
        tracing::info!("面板落位：物理 ({x:.0}, {y:.0})，尺寸 {w:.0}×{h:.0}");
        self.window.set_outer_position(PhysicalPosition::new(x, y));
    }

    pub(crate) fn show(&mut self) {
        use objc2::MainThreadMarker;
        use objc2_app_kit::{NSApplication, NSView};
        use winit::raw_window_handle::{HasWindowHandle, RawWindowHandle};

        self.shown_at = std::time::Instant::now();
        self.window.set_visible(true);
        self.window.focus_window();
        // 无边框窗默认成不了 key window，鼠标移动/点击就都收不到。
        // 显式 makeKeyAndOrderFront：菜单栏应用激活不了整 App，但自己的面板可以成 key。
        if let Ok(handle) = self.window.window_handle()
            && let RawWindowHandle::AppKit(appkit) = handle.as_raw()
            && let Some(mtm) = MainThreadMarker::new()
        {
            // SAFETY: 主线程，窗口存活。
            unsafe {
                let view = &*appkit.ns_view.as_ptr().cast::<NSView>();
                if let Some(ns) = view.window() {
                    ns.orderFrontRegardless();
                    ns.makeKeyAndOrderFront(None);
                }
                let app = NSApplication::sharedApplication(mtm);
                app.activate();
                // `activate()` 在 macOS 14+ 是「合作式」激活，可能被系统延后；
                // 面板这时不是 key，第一下点击就会被当成激活点击吞掉。
                // 用强制激活兜底，保证面板一出现就能接收点击。
                #[allow(deprecated)]
                app.activateIgnoringOtherApps(true);
            }
        }
    }

    pub(crate) fn render(&mut self) {
        {
            let buffer = self.presenter.buffer_mut();
            traymenu::render(
                buffer,
                self.size.0,
                self.size.1,
                &self.entries,
                self.theme,
                self.scale as f32,
                self.hover,
            );
        }
        self.presenter.present();
    }

    /// 物理坐标下的命中。
    pub(crate) fn hit(&self, position: PhysicalPosition<f64>) -> Option<&'static str> {
        let x = (position.x / self.scale) as f32;
        let y = (position.y / self.scale) as f32;
        traymenu::hit(&self.entries, x, y)
    }

    pub(crate) fn row_at(&self, position: PhysicalPosition<f64>) -> Option<usize> {
        let x = (position.x / self.scale) as f32;
        let y = (position.y / self.scale) as f32;
        traymenu::rows(&self.entries)
            .into_iter()
            .position(|rect| x >= rect.left() && x <= rect.right() && y >= rect.top() && y <= rect.bottom())
    }
}
