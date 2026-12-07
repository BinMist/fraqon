//! Fraqon M1 最小闭环：按下即抓帧 → 覆盖层框选 → 松手进剪贴板。
//!
//! 这个版本把三件事串起来验证：
//! 1. 抓帧在独立线程，覆盖层先上（蒙版），帧到了补绘底图——SCK 单帧要 84 ms，
//!    不能压事件循环，否则拉框会发滞；
//! 2. 选区走 `fraqon-core` 的 `SelectionMachine`，逻辑坐标进、逻辑坐标出；
//! 3. 松手即裁剪 + 写剪贴板，再落一份 PNG 到 `/tmp/fraqon-shot.png` 供核对。
//!
//! 还没有的：全局热键、多屏、标注。Esc 退出，R 重抓一帧。

use std::num::NonZeroU32;
use std::sync::Arc;
use std::time::Instant;

use fraqon_capture::{Frame, RectInPixels};
use fraqon_core::geometry::{Logical, Point};
use fraqon_core::selection::SelectionMachine;
use fraqon_overlay::{Backdrop, OverlayRenderer, OverlayScene};
use fraqon_ui::Theme;
use winit::application::ApplicationHandler;
use winit::dpi::{PhysicalPosition, PhysicalSize};
use winit::event::{ElementState, MouseButton, WindowEvent};
use winit::event_loop::{ActiveEventLoop, ControlFlow, EventLoop, EventLoopProxy};
use winit::keyboard::{Key, NamedKey};
use winit::window::{CursorIcon, Window, WindowLevel};

type Surface = softbuffer::Surface<Arc<Window>, Arc<Window>>;

/// 抓帧线程回投给事件循环的消息。
///
/// 不能用「轮询 channel」：主线程一旦在 `AboutToWait` 里高频返回，macOS 的
/// 主队列就得不到服务，SCK 的完成回调永远不触发（实测卡死 >4 s）。
/// 走 `EventLoopProxy` 让事件循环真正空闲下来，回调用完再唤醒。
#[derive(Debug)]
enum AppEvent {
    Frame(Result<Frame, String>),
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
    let empty_scene = OverlayScene {
        theme: Theme::DARK,
        selection: skia_safe::Rect::from_wh(0.0, 0.0),
        cursor: (0.0, 0.0),
        show_toolbar: false,
        backdrop: None,
    };
    let mut app = App {
        window: None,
        surface: None,
        renderer: None,
        scene: empty_scene,
        selection: SelectionMachine::new(),
        size: PhysicalSize::new(1, 1),
        scale: 1.0,
        frame: None,
        proxy,
        capture_in_flight: false,
        capture_started: None,
        copied_at: None,
    };
    event_loop.run_app(&mut app).expect("run app");
}

struct App {
    window: Option<Arc<Window>>,
    surface: Option<Surface>,
    renderer: Option<OverlayRenderer>,
    scene: OverlayScene,
    selection: SelectionMachine,
    size: PhysicalSize<u32>,
    scale: f64,
    /// 最新一帧（整屏），帧未到时为 `None`。
    frame: Option<Frame>,
    proxy: EventLoopProxy<AppEvent>,
    capture_in_flight: bool,
    capture_started: Option<Instant>,
    copied_at: Option<Instant>,
}

impl ApplicationHandler<AppEvent> for App {
    fn resumed(&mut self, event_loop: &ActiveEventLoop) {
        if self.window.is_some() {
            return;
        }
        let monitor = event_loop
            .primary_monitor()
            .or_else(|| event_loop.available_monitors().next())
            .expect("no monitor available");
        let size = monitor.size();
        self.size = size;
        self.scale = monitor.scale_factor();

        let window = Arc::new(
            event_loop
                .create_window(
                    Window::default_attributes()
                        .with_title("Fraqon")
                        .with_inner_size(size)
                        .with_decorations(false)
                        .with_resizable(false)
                        .with_window_level(WindowLevel::AlwaysOnTop)
                        // 先隐藏：抓帧必须在自己的覆盖层上屏之前完成，
                        // 否则抓到的就是我们自己的黑窗口（M1 第一版就踩了这个）。
                        .with_visible(false),
                )
                .expect("create overlay window"),
        );
        window.set_cursor(CursorIcon::Crosshair);

        // 普通窗口会被系统压到菜单栏下方，抓到的帧整体下沉 32pt（M1 踩过）。
        // 提到 NSStatusWindowLevel 再铺满屏幕才盖得住菜单栏和 Dock。
        cover_screen(&window);

        let context = softbuffer::Context::new(window.clone()).expect("softbuffer context");
        let mut surface =
            softbuffer::Surface::new(&context, window.clone()).expect("softbuffer surface");
        surface
            .resize(
                NonZeroU32::new(size.width).expect("width"),
                NonZeroU32::new(size.height).expect("height"),
            )
            .expect("resize");

        self.renderer = Some(OverlayRenderer::new(size.width, size.height));
        self.surface = Some(surface);
        self.window = Some(window);
        self.scene.theme = Theme::DARK;
        self.scene.selection = skia_safe::Rect::from_wh(0.0, 0.0);

        tracing::info!("覆盖层就绪：{size:?} @{}x", monitor.scale_factor());
        self.request_capture();
        self.redraw();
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
                if let Some(surface) = self.surface.as_mut() {
                    let _ = surface.resize(
                        NonZeroU32::new(size.width.max(1)).expect("width"),
                        NonZeroU32::new(size.height.max(1)).expect("height"),
                    );
                }
                self.renderer = Some(OverlayRenderer::new(size.width, size.height));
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
                        event_loop.exit();
                    }
                }
            },
            WindowEvent::KeyboardInput { event, .. } => match event.logical_key {
                Key::Named(NamedKey::Escape) => event_loop.exit(),
                Key::Character(ref ch) if ch.eq_ignore_ascii_case("r") => {
                    self.selection.cancel();
                    self.scene.selection = skia_safe::Rect::from_wh(0.0, 0.0);
                    if let Some(window) = self.window.as_ref() {
                        window.set_visible(false);
                    }
                    self.request_capture();
                }
                _ => {}
            },
            WindowEvent::CloseRequested => event_loop.exit(),
            _ => {}
        }
    }

    fn user_event(&mut self, _event_loop: &ActiveEventLoop, event: AppEvent) {
        match event {
            AppEvent::Frame(result) => self.handle_frame(result),
        }
    }

    fn about_to_wait(&mut self, event_loop: &ActiveEventLoop) {
        // 空闲等待。主线程必须真正阻塞，macOS 主队列才能服务，
        // SCK 的完成回调才会来（轮询会把主队列饿死，实测直接超时）。
        event_loop.set_control_flow(ControlFlow::Wait);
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

    /// 抓一帧。
    ///
    /// 抓帧放到子线程、结果用 `EventLoopProxy` 回投，主线程保持空闲
    /// （`ControlFlow::Wait`）。两个坑都实测过：
    /// 1. 主线程同步调用会死锁——SCK 的完成回调要走主队列，而主线程正被自己的
    ///    回调阻塞着，回调永远等不到；
    /// 2. 主线程轮询 channel 也不行——`AboutToWait` 里高频返回会把主队列饿死，
    ///    同样超时。必须让事件循环真正阻塞。
    ///
    /// 也不要尝试在回调里泵 `CFRunLoop`：那会让 winit 收到嵌套事件并 panic
    /// （`tried to handle event while another event is currently being handled`）。
    ///
    fn request_capture(&mut self) {
        if self.capture_in_flight {
            return;
        }
        self.capture_in_flight = true;
        self.capture_started = Some(Instant::now());
        let proxy = self.proxy.clone();
        std::thread::spawn(move || {
            let result = capture_once().map_err(|e| e.to_string());
            let _ = proxy.send_event(AppEvent::Frame(result));
        });
    }

    fn handle_frame(&mut self, result: Result<Frame, String>) {
        self.capture_in_flight = false;
        match result {
            Ok(frame) => {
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
                // 帧就绪才上屏：底图直接铺满，不需要窗口透明，
                // 也就绕开了 softbuffer 的 alpha 通道限制。
                if let Some(window) = self.window.as_ref() {
                    window.set_visible(true);
                }
                self.redraw();
            }
            Err(err) => {
                tracing::error!("抓帧失败：{err}");
            }
        }
    }

    fn redraw(&mut self) {
        if let Some(window) = self.window.as_ref() {
            window.request_redraw();
        }
    }

    fn paint(&mut self) {
        let (Some(surface), Some(renderer)) = (self.surface.as_mut(), self.renderer.as_ref())
        else {
            return;
        };
        let mut buffer = surface.buffer_mut().expect("buffer");
        renderer.draw_into(&mut buffer, &self.scene);
        buffer.present().expect("present");
        tracing::trace!(
            "已呈现 backup={} 选区={}x{}",
            self.scene.backdrop.is_some(),
            self.scene.selection.width(),
            self.scene.selection.height()
        );
    }

    /// 松手：裁剪 → 剪贴板 → 落 PNG → 退出。
    fn commit(&mut self, rect: fraqon_core::geometry::Rect<Logical>) {
        let Some(frame) = self.frame.as_ref() else {
            tracing::warn!("帧还没到，本次框选作废");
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
            return;
        };

        let started = Instant::now();
        match arboard::Clipboard::new().and_then(|mut clipboard| {
            clipboard.set_image(arboard::ImageData {
                width: cropped.size.width as usize,
                height: cropped.size.height as usize,
                bytes: std::borrow::Cow::Borrowed(&cropped.rgba),
            })
        }) {
            Ok(()) => {
                self.copied_at = Some(Instant::now());
                tracing::info!(
                    "已复制 {:.0}×{:.0} 到剪贴板，耗时 {:?}",
                    cropped.size.width,
                    cropped.size.height,
                    started.elapsed()
                );
            }
            Err(err) => tracing::error!("写剪贴板失败：{err}"),
        }

        match save_png("/tmp/fraqon-shot.png", &cropped) {
            Ok(()) => tracing::info!("另存 /tmp/fraqon-shot.png"),
            Err(err) => tracing::warn!("PNG 落盘失败：{err}"),
        }
    }
}

/// 抓一帧整屏。抽成函数是为了让线程体保持最小。
fn capture_once() -> Result<Frame, fraqon_capture::CaptureError> {
    use fraqon_capture::ScreenCapture;

    tracing::debug!(
        "抓帧 · 权限 preflight={}",
        fraqon_capture_mac::permission::preflight()
    );
    let started = Instant::now();
    let capture = fraqon_capture_mac::MacCapture::new().map_err(|e| match e {
        fraqon_capture::CaptureError::PermissionDenied => fraqon_capture::CaptureError::Backend(
            "没有录屏权限：系统设置 → 隐私与安全性 → 屏幕与系统音频录制".into(),
        ),
        other => other,
    })?;
    tracing::debug!(
        "抓帧 · 枚举显示器 {:?} · {} 个",
        started.elapsed(),
        capture.display_count()
    );
    let started = Instant::now();
    let frame = capture.grab_display(0);
    tracing::debug!("抓帧 · grab_display {:?}", started.elapsed());
    frame
}

fn save_png(path: &str, frame: &Frame) -> Result<(), String> {
    use skia_safe::{AlphaType, ColorType, Data, ImageInfo};

    let info = ImageInfo::new(
        (frame.size.width as i32, frame.size.height as i32),
        ColorType::RGBA8888,
        AlphaType::Unpremul,
        None,
    );
    let data = Data::new_copy(&frame.rgba);
    let image = skia_safe::images::raster_from_data(&info, data, frame.size.width as usize * 4)
        .ok_or("raster_from_data 失败")?;
    #[allow(deprecated)]
    let encoded = image
        .encode_to_data(skia_safe::EncodedImageFormat::PNG)
        .ok_or("PNG 编码失败")?;
    std::fs::write(path, encoded.as_bytes()).map_err(|e| e.to_string())
}

/// 把覆盖层窗口提到菜单栏之上，并铺满整块屏幕。
fn cover_screen(window: &Window) {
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
        if let Some(screen) = NSScreen::mainScreen(mtm) {
            ns_window.setFrame_display(screen.frame(), true);
        }
    }
}
