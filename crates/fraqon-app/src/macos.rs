//! Fraqon macOS 运行时：常驻托盘 + 全局热键 + 一次性的截图会话。
//!
//! 和 M1 的区别是「生命周期」：M1 是启动即截图、截完就退出；M2 变成常驻进程，
//! 平时没有窗口，只在热键/托盘触发时开一个覆盖层窗口，截完销毁窗口回到待机。
//!
//! 三条硬约束（都是 M1 踩出来的，改动前先看 [`docs/BENCH.md`](../../../docs/BENCH.md)）：
//!
//! 1. 抓帧必须在子线程，结果经 `EventLoopProxy` 回投；主线程用
//!    `ControlFlow::Wait` 真正阻塞，否则 SCK 的完成回调等不到。
//! 2. 覆盖层窗口必须等帧就绪再 `set_visible(true)`，否则截到的是自己。
//! 3. 覆盖层不进原生全屏，用 `NSWindow` 提到 `NSStatusWindowLevel + 1` 再铺满整屏。

use std::sync::Arc;

use std::time::Instant;

use crate::present::Presenter;
use fraqon_capture::{Frame, RectInPixels};
use fraqon_core::geometry::{Logical, Point};
use fraqon_core::selection::SelectionMachine;
use fraqon_overlay::{Backdrop, OverlayRenderer, OverlayScene};
use fraqon_platform::{Hotkey, MacSystem, Permission, PermissionState, SystemIntegration};
use fraqon_ui::Theme;
use tray_icon::TrayIcon;
use winit::application::ApplicationHandler;
use winit::dpi::{PhysicalPosition, PhysicalSize};
use winit::event::{ElementState, MouseButton, WindowEvent};
use winit::event_loop::{ActiveEventLoop, ControlFlow, EventLoop, EventLoopProxy};
use winit::keyboard::{Key, NamedKey};
use winit::window::{CursorIcon, Window, WindowLevel};

/// 托盘菜单动作。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum MenuAction {
    Capture,
    Reveal,
    Quit,
}

/// 事件循环收到的外部事件：热键、托盘菜单、抓帧结果。
#[derive(Debug)]
pub(crate) enum AppEvent {
    Hotkey,
    Menu(MenuAction),
    /// 抓帧结果 + 用过的后端（首次抓帧时顺带创建，之后复用，省掉每次重新枚举显示器）。
    Frame(Result<(Frame, Arc<fraqon_capture_mac::MacCapture>), String>),
    /// 启动预热：后端已就绪且管线已跑过一次。
    Warm(Arc<fraqon_capture_mac::MacCapture>),
    /// 后台编好的 PNG，回主线程追加到剪贴板（`NSPasteboard` 只能在主线程动）。
    Encoded(Vec<u8>),
}

pub(crate) fn run() {
    tracing_subscriber::fmt()
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_default_env()
                .unwrap_or_else(|_| tracing_subscriber::EnvFilter::new("info")),
        )
        .init();

    let event_loop = EventLoop::<AppEvent>::with_user_event()
        .build()
        .expect("event loop");
    let proxy = event_loop.create_proxy();
    let mut app = App::new(proxy);
    event_loop.run_app(&mut app).expect("run app");
}

struct App {
    window: Option<Arc<Window>>,
    presenter: Option<Presenter>,
    renderer: Option<OverlayRenderer>,
    scene: OverlayScene,
    selection: SelectionMachine,
    size: PhysicalSize<u32>,
    scale: f64,
    /// 当前会话的整屏帧，未就绪时为 `None`。
    frame: Option<Frame>,
    proxy: EventLoopProxy<AppEvent>,
    tray: Option<TrayIcon>,
    /// 热键/菜单触发到覆盖层首帧可交互的计时起点。
    trigger_at: Option<Instant>,
    /// 已经打过「可交互」的日志，避免每次重绘都打。
    interactive_logged: bool,
    capture_in_flight: bool,
    capture_started: Option<Instant>,
    /// 常驻抓帧后端。首次抓到帧后由后台线程交回来，之后一直复用。
    capture: Option<Arc<fraqon_capture_mac::MacCapture>>,
    /// 本次会话抓哪块屏（`MacCapture` 的显示器下标）。多屏时跟随光标所在屏。
    display_index: usize,
}

impl App {
    fn new(proxy: EventLoopProxy<AppEvent>) -> Self {
        Self {
            window: None,
            presenter: None,
            renderer: None,
            scene: OverlayScene {
                theme: Theme::DARK,
                selection: skia_safe::Rect::from_wh(0.0, 0.0),
                cursor: (0.0, 0.0),
                show_toolbar: false,
                backdrop: None,
            },
            selection: SelectionMachine::new(),
            size: PhysicalSize::new(1, 1),
            scale: 1.0,
            frame: None,
            proxy,
            tray: None,
            trigger_at: None,
            interactive_logged: false,
            capture_in_flight: false,
            capture_started: None,
            capture: None,
            display_index: 0,
        }
    }

    /// 常驻初始化：托盘、热键、权限。只在第一个 `resumed` 里跑一次。
    fn setup(&mut self) {
        // 1. 权限。没授权就直接弹系统对话框——比等抓帧失败再报错体验好。
        let permission = MacSystem::new();
        let state = permission.permission_state(Permission::ScreenRecording);
        if state != PermissionState::Granted {
            tracing::warn!("屏幕录制权限未授予，向系统发起请求");
            let after = permission.request_permission(Permission::ScreenRecording);
            if after != PermissionState::Granted {
                tracing::error!(
                    "仍然没有屏幕录制权限：系统设置 → 隐私与安全性 → 屏幕与系统音频录制 → Fraqon"
                );
            }
        }

        // 2. 热键。回调里只做投递，热键派发发生在事件循环内部。
        let system = MacSystem::new();
        system.set_hotkey_handler({
            let proxy = self.proxy.clone();
            move || {
                let _ = proxy.send_event(AppEvent::Hotkey);
            }
        });
        match system.register_hotkey(Hotkey::default()) {
            Ok(()) => tracing::info!("全局热键就绪：{}", Hotkey::default().label()),
            Err(err) => tracing::error!("全局热键注册失败：{err}"),
        }

        // 3. 预热抓帧后端：枚举显示器 + 建一次 filter/config 是 100 ms 级的固定成本，
        //    放在启动时摊掉，别让第一次按 F1 的人等它。
        {
            let proxy = self.proxy.clone();
            std::thread::spawn(move || {
                use fraqon_capture::ScreenCapture;
                let Ok(capture) = fraqon_capture_mac::MacCapture::new() else {
                    // 没权限就等真正的截图时报错，这里不占用日志噪音。
                    return;
                };
                let _ = capture.grab_display(0);
                let _ = proxy.send_event(AppEvent::Warm(Arc::new(capture)));
            });
        }

        // 4. 托盘。
        match crate::tray::build(self.proxy.clone()) {
            Ok(tray) => {
                self.tray = Some(tray);
                tracing::info!("托盘就绪");
            }
            Err(err) => tracing::error!("托盘创建失败：{err}"),
        }
    }

    /// 开一次截图会话：建隐藏覆盖层 → 先画蒙版（可交互）→ 子线程抓帧。
    fn begin_capture(&mut self, event_loop: &ActiveEventLoop) {
        if self.window.is_some() {
            tracing::debug!("已有会话在跑，忽略这次的触发");
            return;
        }
        let cursor = global_cursor_points();
        let monitors = event_loop.available_monitors().collect::<Vec<_>>();
        let monitor = pick_monitor(&monitors, cursor)
            .or_else(|| event_loop.primary_monitor())
            .or_else(|| event_loop.available_monitors().next())
            .expect("no monitor available");
        let size = monitor.size();
        self.size = size;
        self.scale = monitor.scale_factor();
        // 把 winit 的显示器（物理像素、主屏左上为原点）换算成点，去和 SCK 的显示器对齐。
        let scale = monitor.scale_factor();
        let pos = monitor.position();
        let origin = (pos.x as f64 / scale, pos.y as f64 / scale);
        self.display_index = self
            .capture
            .as_ref()
            .map(|capture| match_display(capture, origin, size, scale))
            .unwrap_or(0);
        tracing::debug!(
            "会话落在显示器 {}（原点 {origin:?}，{scale}x）",
            self.display_index
        );

        let window = Arc::new(
            event_loop
                .create_window(
                    Window::default_attributes()
                        .with_title("Fraqon")
                        .with_inner_size(size)
                        .with_decorations(false)
                        .with_resizable(false)
                        .with_window_level(WindowLevel::AlwaysOnTop)
                        .with_visible(false),
                )
                .expect("create overlay window"),
        );
        window.set_cursor(CursorIcon::Crosshair);
        cover_screen(&window, size, scale);

        let presenter = Presenter::new(&window, size.width, size.height, self.scale);
        if presenter.is_none() {
            tracing::error!("取窗口图层失败，覆盖层可能无法上屏");
        }
        self.renderer = Some(OverlayRenderer::new(size.width, size.height));
        self.presenter = presenter;
        self.selection.cancel();
        self.scene.selection = skia_safe::Rect::from_wh(0.0, 0.0);
        self.scene.backdrop = None;
        self.interactive_logged = false;
        self.window = Some(window);

        self.request_capture();
    }

    /// 挂掉窗口，回到待机。
    fn end_capture(&mut self) {
        if let Some(window) = self.window.as_ref() {
            window.set_visible(false);
        }
        if let Some(presenter) = self.presenter.as_ref() {
            presenter.clear();
        }
        self.presenter = None;
        self.window = None;
        self.renderer = None;
        self.frame = None;
        self.scene.backdrop = None;
        self.selection.cancel();
        self.scene.selection = skia_safe::Rect::from_wh(0.0, 0.0);
        self.capture_in_flight = false;
        self.trigger_at = None;
        // Skia 的全局资源缓存会留着刚用过的位图/图像；整屏 3024×1964 一张就
        // 23.7 MB，不主动排空的话每次会话 phys_footprint 都涨一张整屏。
        skia_safe::graphics::purge_all_caches();
        release_free_memory();
    }

    /// 抓一帧。
    ///
    /// 抓帧放到子线程、结果用 `EventLoopProxy` 回投，主线程保持空闲
    /// （`ControlFlow::Wait`）。两个坑都实测过：
    /// 1. 主线程同步调用会死锁——SCK 的完成回调要走主队列，而主线程正被自己的
    ///    回调阻塞着，回调永远等不到；
    /// 2. 主线程轮询 channel 也不行——`AboutToWait` 里高频返回会把主队列饿死，
    ///    同样超时。必须让事件循环真正阻塞。
    ///
    /// 也不要尝试在回调里泵 `CFRunLoop`：那会让 winit 收到嵌套事件并 panic。
    fn request_capture(&mut self) {
        if self.capture_in_flight {
            return;
        }
        self.capture_in_flight = true;
        self.capture_started = Some(Instant::now());
        let proxy = self.proxy.clone();
        let warm = self.capture.clone();
        let display = self.display_index;
        std::thread::spawn(move || {
            let result = capture_once(warm, display).map_err(|e| e.to_string());
            let _ = proxy.send_event(AppEvent::Frame(result));
        });
    }

    fn handle_frame(
        &mut self,
        result: Result<(Frame, Arc<fraqon_capture_mac::MacCapture>), String>,
    ) {
        self.capture_in_flight = false;
        match result {
            Ok((frame, capture)) => {
                self.capture = Some(capture);
                tracing::info!(
                    "帧到达（{}）· {:.0}×{:.0}",
                    self.capture_started
                        .map(|t| format!("{:?}", t.elapsed()))
                        .unwrap_or_else(|| "未知".into()),
                    frame.size.width,
                    frame.size.height
                );
                self.scene.backdrop = Some(Backdrop {
                    width: frame.size.width as u32,
                    height: frame.size.height as u32,
                    rgba: frame.rgba.clone(),
                });
                if let Some(renderer) = self.renderer.as_mut() {
                    renderer.set_backdrop(self.scene.backdrop.as_ref());
                }
                self.frame = Some(frame);
                if let Some(window) = self.window.as_ref() {
                    window.set_visible(true);
                    tracing::info!("窗口上屏 visible={:?}", window.is_visible());
                }
                self.redraw();
            }
            Err(err) => {
                tracing::error!("抓帧失败：{err}");
                // 后端可能已经过期（比如显示器热插拔），丢掉它，下次重建。
                self.capture = None;
                self.end_capture();
            }
        }
    }

    fn redraw(&mut self) {
        if let Some(window) = self.window.as_ref() {
            window.request_redraw();
        }
    }

    fn paint(&mut self) {
        let (Some(presenter), Some(renderer)) = (self.presenter.as_mut(), self.renderer.as_ref())
        else {
            return;
        };
        renderer.draw_into(presenter.buffer_mut(), &self.scene);
        presenter.present();

        // 首帧可交互 = 蒙版已经上屏、用户能开始拉框，不等抓帧。
        if !self.interactive_logged {
            self.interactive_logged = true;
            if let Some(started) = self.trigger_at {
                tracing::info!("覆盖层可交互（触发 → 首帧 {:?}）", started.elapsed());
            }
        }
    }

    /// 松手：裁剪 → 剪贴板 → 落 PNG → 收起窗口。
    fn commit(&mut self, rect: fraqon_core::geometry::Rect<Logical>) {
        let Some(frame) = self.frame.as_ref() else {
            tracing::warn!("帧还没到，本次框选作废");
            self.end_capture();
            return;
        };
        let scale = self.scale;
        let Some(cropped) = frame.crop(RectInPixels::new(
            rect.left() * scale,
            rect.top() * scale,
            rect.size.width * scale,
            rect.size.height * scale,
        )) else {
            tracing::warn!("选区为空或越界");
            self.end_capture();
            return;
        };

        let started = Instant::now();
        match crate::output::write_tiff(&cropped) {
            Ok(()) => tracing::info!(
                "已复制 {:.0}×{:.0} 到剪贴板（TIFF），耗时 {:?}",
                cropped.size.width,
                cropped.size.height,
                started.elapsed()
            ),
            Err(err) => tracing::error!("写剪贴板失败：{err}"),
        }

        // PNG 编码 50 ms 级，放后台：编完再追加到剪贴板 + 落盘，主线程不等它。
        let proxy = self.proxy.clone();
        std::thread::spawn(move || match crate::output::encode_png(&cropped) {
            Ok(png) => {
                match crate::output::save(&png) {
                    Ok(saved) => tracing::info!("已保存 {}", saved.path.display()),
                    Err(err) => tracing::warn!("落盘失败：{err}"),
                }
                let _ = proxy.send_event(AppEvent::Encoded(png));
            }
            Err(err) => tracing::error!("PNG 编码失败：{err}"),
        });
        self.end_capture();
    }
}

impl ApplicationHandler<AppEvent> for App {
    fn resumed(&mut self, event_loop: &ActiveEventLoop) {
        if self.tray.is_none() {
            self.setup();
        }
        // 开发/演示用：带 `--capture` 启动就直接截一张，不用按 F1。
        if std::env::args().any(|arg| arg == "--capture") && self.window.is_none() {
            self.trigger_at = Some(Instant::now());
            self.begin_capture(event_loop);
        }
    }

    fn window_event(
        &mut self,
        event_loop: &ActiveEventLoop,
        _id: winit::window::WindowId,
        event: WindowEvent,
    ) {
        match event {
            WindowEvent::Resized(size) => {
                self.size = size;
                if let Some(presenter) = self.presenter.as_mut() {
                    presenter.resize(size.width.max(1), size.height.max(1), self.scale);
                }
                self.renderer = Some(OverlayRenderer::new(size.width, size.height));
                if let (Some(backdrop), Some(renderer)) =
                    (self.scene.backdrop.as_ref(), self.renderer.as_mut())
                {
                    renderer.set_backdrop(Some(backdrop));
                }
                self.redraw();
            }
            WindowEvent::RedrawRequested => self.paint(),
            WindowEvent::CursorMoved { position, .. } => {
                self.scene.cursor = (position.x as f32, position.y as f32);
                if let Some(rect) = self.selection.drag_to(self.to_logical(position)) {
                    self.scene.selection = self.to_skia(rect);
                }
                self.redraw();
            }
            WindowEvent::MouseInput {
                state,
                button: MouseButton::Left,
                ..
            } => match state {
                ElementState::Pressed => {
                    let at = PhysicalPosition::new(
                        f64::from(self.scene.cursor.0),
                        f64::from(self.scene.cursor.1),
                    );
                    self.selection.press(self.to_logical(at));
                    self.scene.selection = skia_safe::Rect::from_wh(0.0, 0.0);
                    self.redraw();
                }
                ElementState::Released => {
                    if let Some(rect) = self.selection.release() {
                        self.commit(rect);
                    } else {
                        // 单击不拖拽：当作取消，别留一个 0 尺寸选区挂着。
                        self.end_capture();
                    }
                }
            },
            WindowEvent::KeyboardInput { event, .. } => match event.logical_key {
                Key::Named(NamedKey::Escape) => self.end_capture(),
                Key::Character(ref ch) if ch.eq_ignore_ascii_case("r") => {
                    if let Some(window) = self.window.as_ref() {
                        window.set_visible(false);
                    }
                    self.frame = None;
                    self.scene.backdrop = None;
                    if let Some(renderer) = self.renderer.as_mut() {
                        renderer.set_backdrop(None);
                    }
                    self.request_capture();
                }
                _ => {}
            },
            WindowEvent::CloseRequested => self.end_capture(),
            _ => {}
        }
        // 事件循环要一直活着等热键，不能因为窗口没了就退出。
        let _ = event_loop;
    }

    fn user_event(&mut self, event_loop: &ActiveEventLoop, event: AppEvent) {
        match event {
            AppEvent::Hotkey => {
                self.trigger_at = Some(Instant::now());
                self.begin_capture(event_loop);
            }
            AppEvent::Menu(MenuAction::Capture) => {
                self.trigger_at = Some(Instant::now());
                self.begin_capture(event_loop);
            }
            AppEvent::Menu(MenuAction::Reveal) => crate::output::reveal_dir(),
            AppEvent::Menu(MenuAction::Quit) => event_loop.exit(),
            AppEvent::Frame(result) => self.handle_frame(result),
            AppEvent::Warm(capture) => {
                tracing::info!("抓帧管线预热完成");
                self.capture = Some(capture);
            }
            AppEvent::Encoded(png) => match crate::output::append_png(&png) {
                Ok(true) => tracing::info!("PNG 已追加到剪贴板（{} KB）", png.len() / 1024),
                Ok(false) => tracing::debug!("剪贴板已被接管，跳过 PNG 追加"),
                Err(err) => tracing::warn!("追加 PNG 失败：{err}"),
            },
        }
    }

    fn about_to_wait(&mut self, event_loop: &ActiveEventLoop) {
        // 空闲等待。主线程必须真正阻塞，macOS 主队列才能服务，
        // SCK 的完成回调才会来（轮询会把主队列饿死，实测直接超时）。
        event_loop.set_control_flow(ControlFlow::Wait);
    }

    fn exiting(&mut self, _event_loop: &ActiveEventLoop) {
        self.tray = None;
    }
}

impl App {
    fn to_logical(&self, at: PhysicalPosition<f64>) -> Point<Logical> {
        Point::new(at.x / self.scale, at.y / self.scale)
    }

    fn to_skia(&self, rect: fraqon_core::geometry::Rect<Logical>) -> skia_safe::Rect {
        let scale = self.scale as f32;
        skia_safe::Rect::from_ltrb(
            rect.left() as f32 * scale,
            rect.top() as f32 * scale,
            rect.right() as f32 * scale,
            rect.bottom() as f32 * scale,
        )
    }
}

/// 抓一帧整屏。抽成函数是为了让线程体保持最小。
fn capture_once(
    warm: Option<Arc<fraqon_capture_mac::MacCapture>>,
    display: usize,
) -> Result<(Frame, Arc<fraqon_capture_mac::MacCapture>), fraqon_capture::CaptureError> {
    use fraqon_capture::ScreenCapture;

    if !MacSystem::has_screen_permission() {
        return Err(fraqon_capture::CaptureError::PermissionDenied);
    }
    let capture = match warm {
        Some(capture) => capture,
        None => {
            let started = Instant::now();
            let capture = Arc::new(fraqon_capture_mac::MacCapture::new()?);
            tracing::debug!("枚举显示器 {:?}", started.elapsed());
            capture
        }
    };
    let frame = capture.grab_display(display)?;
    Ok((frame, capture))
}

/// 把覆盖层窗口提到菜单栏之上，并铺满整块屏幕。
///
/// winit 的 `WindowLevel` 最高只到 `NSFloatingWindowLevel`（3），够不到菜单栏
/// （25）。普通窗口会被系统压到菜单栏下方，截到的帧整体下沉 32 pt。
fn cover_screen(window: &Window, size: PhysicalSize<u32>, scale: f64) {
    use objc2::MainThreadMarker;
    use objc2_app_kit::{NSScreen, NSStatusWindowLevel, NSWindowCollectionBehavior};
    use winit::raw_window_handle::{HasWindowHandle, RawWindowHandle};

    let Ok(handle) = window.window_handle() else {
        return;
    };
    let RawWindowHandle::AppKit(handle) = handle.as_raw() else {
        return;
    };
    let Some(mtm) = MainThreadMarker::new() else {
        return;
    };
    // SAFETY: ns_view 由 winit 提供，窗口在本调用期间存活；NSWindow 的调用都在主线程。
    unsafe {
        let view = &*handle.ns_view.as_ptr().cast::<objc2_app_kit::NSView>();
        let Some(ns_window) = view.window() else {
            return;
        };
        ns_window.setLevel(NSStatusWindowLevel + 1);
        ns_window.setCollectionBehavior(
            ns_window.collectionBehavior()
                | NSWindowCollectionBehavior::CanJoinAllSpaces
                | NSWindowCollectionBehavior::Stationary,
        );
        // 多屏：找和这块窗口同尺寸同缩放的那块 NSScreen，别一律铺主屏。
        let screens = NSScreen::screens(mtm);
        let want_w = size.width as f64 / scale;
        let want_h = size.height as f64 / scale;
        let target = screens.iter().find(|screen| {
            let frame = screen.frame();
            (frame.size.width - want_w).abs() < 1.0 && (frame.size.height - want_h).abs() < 1.0
        });
        match target {
            Some(screen) => ns_window.setFrame_display(screen.frame(), true),
            None => {
                if let Some(screen) = NSScreen::mainScreen(mtm) {
                    ns_window.setFrame_display(screen.frame(), true);
                }
            }
        }
    }
}

/// 光标在全局坐标里的位置（点，主屏左上为原点、y 向下）。
///
/// `NSEvent::mouseLocation` 用的是 AppKit 的**左下**原点，所以要用主屏高度翻一下。
fn global_cursor_points() -> Option<(f64, f64)> {
    use objc2_app_kit::{NSEvent, NSScreen};

    let mtm = objc2::MainThreadMarker::new()?;
    let screen = NSScreen::mainScreen(mtm)?;
    let height = screen.frame().size.height;
    let at = NSEvent::mouseLocation();
    Some((at.x, height - at.y))
}

/// 光标落在哪块 winit 显示器上。命中不到就返回 `None`（调用方退回主屏）。
fn pick_monitor(
    monitors: &[winit::monitor::MonitorHandle],
    cursor: Option<(f64, f64)>,
) -> Option<winit::monitor::MonitorHandle> {
    let (cx, cy) = cursor?;
    monitors
        .iter()
        .find(|monitor| {
            let scale = monitor.scale_factor();
            let pos = monitor.position();
            let size = monitor.size();
            let x0 = pos.x as f64 / scale;
            let y0 = pos.y as f64 / scale;
            let w = size.width as f64 / scale;
            let h = size.height as f64 / scale;
            cx >= x0 && cx < x0 + w && cy >= y0 && cy < y0 + h
        })
        .cloned()
}

/// 把 winit 显示器的「原点 + 尺寸」映射到 `MacCapture` 的显示器下标。
fn match_display(
    capture: &fraqon_capture_mac::MacCapture,
    origin: (f64, f64),
    size: PhysicalSize<u32>,
    scale: f64,
) -> usize {
    match_display_in(&capture.displays(), origin, size, scale)
}

/// `match_display` 的纯函数版本，方便单测。
fn match_display_in(
    displays: &[fraqon_capture_mac::DisplayInfo],
    origin: (f64, f64),
    size: PhysicalSize<u32>,
    scale: f64,
) -> usize {
    let want_w = size.width as f64 / scale;
    let want_h = size.height as f64 / scale;
    displays
        .iter()
        .position(|info| {
            (info.origin.0 - origin.0).abs() < 1.0
                && (info.origin.1 - origin.1).abs() < 1.0
                && (info.points.width - want_w).abs() < 1.0
                && (info.points.height - want_h).abs() < 1.0
        })
        .unwrap_or(0)
}

/// 把已经回还给分配器的页再还给系统。
///
/// 一次会话里同时存在四份整屏缓冲（帧、Skia 图像、呈现缓冲、裁剪副本，各 24 MB）。
/// `drop` 只是把内存还回 malloc，macOS 默认不让 RSS 掉下来；菜单栏常驻进程里
/// 这个数字会一直挂着（实测一次会话后 219 MB）。`malloc_zone_pressure_relief`
/// 让分配器把空闲页交回内核，RSS 能回落。
fn release_free_memory() {
    #[link(name = "System")]
    unsafe extern "C" {
        fn malloc_zone_pressure_relief(zone: *mut std::ffi::c_void, goal: usize) -> usize;
    }
    // SAFETY: zone 传 null 表示所有 zone，只做回收，不动活跃内存。
    unsafe {
        let _ = malloc_zone_pressure_relief(std::ptr::null_mut(), 0);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use fraqon_capture_mac::DisplayInfo;

    fn display(x: f64, y: f64, w: f64, h: f64) -> DisplayInfo {
        DisplayInfo {
            display_id: 1,
            origin: (x, y),
            points: fraqon_core::Size::new(w, h),
            pixels: fraqon_core::Size::new(w * 2.0, h * 2.0),
            scale: 2.0,
        }
    }

    #[test]
    fn main_and_secondary_displays_map_to_their_index() {
        let displays = vec![
            display(0.0, 0.0, 1512.0, 982.0),
            display(1512.0, 0.0, 1920.0, 1080.0),
        ];
        assert_eq!(
            match_display_in(&displays, (0.0, 0.0), PhysicalSize::new(3024, 1964), 2.0),
            0
        );
        assert_eq!(
            match_display_in(&displays, (1512.0, 0.0), PhysicalSize::new(3840, 2160), 2.0),
            1
        );
    }

    #[test]
    fn 对不上任何屏时退回主屏() {
        let displays = vec![display(0.0, 0.0, 1512.0, 982.0)];
        assert_eq!(
            match_display_in(&displays, (999.0, 999.0), PhysicalSize::new(800, 600), 1.0),
            0
        );
    }
}
