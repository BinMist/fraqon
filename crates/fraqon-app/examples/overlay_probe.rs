//! M0 探针：Skia 真实首帧（winit 0.30 版）。
//!
//! 测量「按下 F1」到「覆盖层像素真正上屏」的完整耗时，分三段：
//! 唤醒 → 光栅绘制 → 拷贝与呈现。窗口、渲染器与全屏缓冲都在计时前预热，
//! 模拟常驻状态；每轮隐藏 300 ms 后再唤醒，取 `FRAQON_SAMPLES` 轮后自动退出。
//!
//! 从 tao 迁过来的原因见 `docs/adr/0001`：tao 的 macOS 后端不转发 IME 预编辑串。

use std::num::NonZeroU32;
use std::sync::Arc;
use std::time::{Duration, Instant};

use fraqon_overlay::{OverlayRenderer, OverlayScene};
use fraqon_ui::Theme;
use winit::application::ApplicationHandler;
use winit::dpi::PhysicalSize;
use winit::event::{ElementState, WindowEvent};
use winit::event_loop::{ActiveEventLoop, ControlFlow, EventLoop};
use winit::keyboard::{Key, NamedKey};
use winit::window::{Window, WindowLevel};

/// 两轮之间的隐藏时长，模拟两次截图之间的空闲。
const GAP: Duration = Duration::from_millis(300);

type Surface = softbuffer::Surface<Arc<Window>, Arc<Window>>;

struct App {
    samples: usize,
    done: usize,
    totals: Vec<f64>,
    /// 本轮从「唤醒」到现在的起点。
    wakeup: Option<Instant>,
    /// 两轮之间的定时截止点。
    deadline: Option<Instant>,
    window: Option<Arc<Window>>,
    surface: Option<Surface>,
    size: PhysicalSize<u32>,
    renderer: Option<OverlayRenderer>,
    scene: Option<OverlayScene>,
}

impl ApplicationHandler for App {
    fn resumed(&mut self, event_loop: &ActiveEventLoop) {
        if self.window.is_some() {
            return;
        }
        let monitor = event_loop
            .primary_monitor()
            .or_else(|| event_loop.available_monitors().next())
            .expect("no monitor available");
        // macOS 上窗口尺寸与位置都是物理像素，直接用 monitor 的物理尺寸铺满。
        let size = monitor.size();
        self.size = size;
        tracing::info!(
            "显示器 {size:?} @{}x · 默认热键 {}",
            monitor.scale_factor(),
            fraqon_platform::Hotkey::default().label()
        );

        let window = Arc::new(
            event_loop
                .create_window(
                    Window::default_attributes()
                        .with_title("Fraqon 覆盖层探针")
                        .with_inner_size(self.size)
                        .with_decorations(false)
                        .with_resizable(false)
                        .with_window_level(WindowLevel::AlwaysOnTop)
                        .with_visible(false),
                )
                .expect("failed to create overlay window"),
        );

        let context = softbuffer::Context::new(window.clone()).expect("softbuffer context");
        let mut surface =
            softbuffer::Surface::new(&context, window.clone()).expect("softbuffer surface");
        surface
            .resize(
                NonZeroU32::new(self.size.width).expect("width"),
                NonZeroU32::new(self.size.height).expect("height"),
            )
            .expect("resize");

        // 预热：渲染器、Skia 光栅表面与软缓冲全屏表面都在计时前就绪。
        let renderer = OverlayRenderer::new(self.size.width, self.size.height);
        let scene = OverlayScene::sample(self.size.width, self.size.height, Theme::DARK);
        {
            let mut buffer = surface.buffer_mut().expect("buffer");
            renderer.draw_into(&mut buffer, &scene);
            buffer.present().expect("present");
        }

        self.renderer = Some(renderer);
        self.scene = Some(scene);
        self.surface = Some(surface);
        self.window = Some(window.clone());

        // 预热完成即进入第一轮。
        self.wake(event_loop);
    }

    fn window_event(
        &mut self,
        event_loop: &ActiveEventLoop,
        _id: winit::window::WindowId,
        event: WindowEvent,
    ) {
        match event {
            WindowEvent::RedrawRequested => {
                let (Some(surface), Some(renderer), Some(scene)) = (
                    self.surface.as_mut(),
                    self.renderer.as_ref(),
                    self.scene.as_ref(),
                ) else {
                    return;
                };

                let start = Instant::now();
                let mut buffer = surface.buffer_mut().expect("buffer");
                renderer.draw_into(&mut buffer, scene);
                let raster = start.elapsed();
                buffer.present().expect("present");
                let presented = start.elapsed();

                if let Some(wakeup) = self.wakeup.take() {
                    let total = wakeup.elapsed();
                    let ms = total.as_secs_f64() * 1e3;
                    self.totals.push(ms);
                    self.done += 1;
                    tracing::info!(
                        "#{} 唤醒→上屏 {ms:.1}ms · 其中等待 {:.1}ms · 光栅 {:.1}ms · 呈现 {:.1}ms",
                        self.done,
                        total.saturating_sub(presented).as_secs_f64() * 1e3,
                        raster.as_secs_f64() * 1e3,
                        (presented - raster).as_secs_f64() * 1e3,
                    );
                }

                if self.done >= self.samples {
                    report(&mut self.totals);
                    event_loop.exit();
                    return;
                }
                if let Some(window) = self.window.as_ref() {
                    window.set_visible(false);
                }
                self.deadline = Some(Instant::now() + GAP);
                event_loop.set_control_flow(ControlFlow::WaitUntil(Instant::now() + GAP));
            }
            WindowEvent::KeyboardInput { event, .. } => {
                if event.state == ElementState::Pressed
                    && matches!(event.logical_key, Key::Named(NamedKey::Escape))
                {
                    event_loop.exit();
                }
            }
            WindowEvent::CloseRequested => event_loop.exit(),
            _ => {}
        }
    }

    fn new_events(&mut self, event_loop: &ActiveEventLoop, cause: winit::event::StartCause) {
        if matches!(cause, winit::event::StartCause::ResumeTimeReached { .. })
            && self.deadline.take().is_some()
        {
            self.wake(event_loop);
        }
    }

    fn about_to_wait(&mut self, event_loop: &ActiveEventLoop) {
        // 没设截止点时阻塞等待，避免空转。
        match self.deadline {
            Some(deadline) => event_loop.set_control_flow(ControlFlow::WaitUntil(deadline)),
            None => event_loop.set_control_flow(ControlFlow::Wait),
        }
    }
}

impl App {
    fn wake(&mut self, _event_loop: &ActiveEventLoop) {
        self.wakeup = Some(Instant::now());
        if let Some(window) = self.window.as_ref() {
            window.set_visible(true);
            window.request_redraw();
        }
    }
}

fn main() {
    tracing_subscriber::fmt()
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_default_env()
                .unwrap_or_else(|_| tracing_subscriber::EnvFilter::new("info")),
        )
        .init();

    let samples: usize = std::env::var("FRAQON_SAMPLES")
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(1)
        .max(1);

    let boot = Instant::now();
    let event_loop = EventLoop::new().expect("event loop");

    let mut app = App {
        samples,
        done: 0,
        totals: Vec::with_capacity(samples),
        wakeup: None,
        deadline: None,
        window: None,
        surface: None,
        // 真实尺寸在 resumed 里由主显示器决定。
        size: PhysicalSize::new(1, 1),
        renderer: None,
        scene: None,
    };

    tracing::info!("事件循环就绪（含预热前）{:?}", boot.elapsed());

    event_loop.run_app(&mut app).expect("run app");
}

/// 输出中位数与 p95，并按 80 ms 阈值给结论。
fn report(totals: &mut [f64]) {
    totals.sort_by(f64::total_cmp);
    let n = totals.len();
    let median = totals[n / 2];
    let p95 = totals[((n as f64 * 0.95).ceil() as usize)
        .saturating_sub(1)
        .min(n - 1)];
    let verdict = if p95 <= 80.0 { "PASS" } else { "FAIL" };
    tracing::info!("样本 {n} · 中位 {median:.1}ms · p95 {p95:.1}ms · 目标 ≤80ms → {verdict}");
}
