//! M0 探针：Skia 真实首帧。
//!
//! 测量「按下 F1」到「覆盖层像素真正上屏」的完整耗时，分三段：
//! 唤醒 → 光栅绘制 → 拷贝与呈现。窗口、渲染器与全屏缓冲都在计时前预热，
//! 模拟常驻状态；每轮隐藏 300 ms 后再唤醒，取 `FRAQON_SAMPLES` 轮后自动退出。

use std::num::NonZeroU32;
use std::rc::Rc;
use std::time::{Duration, Instant};

use fraqon_overlay::{OverlayRenderer, OverlayScene};
use fraqon_ui::Theme;
use tao::event::{ElementState, Event, StartCause, WindowEvent};
use tao::event_loop::{ControlFlow, EventLoop};
use tao::keyboard::Key;
use tao::window::WindowBuilder;

/// 两轮之间的隐藏时长，模拟两次截图之间的空闲。
const GAP: Duration = Duration::from_millis(300);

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
    let event_loop = EventLoop::new();
    let monitor = event_loop
        .primary_monitor()
        .or_else(|| event_loop.available_monitors().next())
        .expect("no monitor available");
    let size = monitor.size();
    let position = monitor.position();
    tracing::info!(
        "显示器 {:?} @{}x · 默认热键 {}",
        size,
        monitor.scale_factor(),
        fraqon_platform::Hotkey::default().label()
    );

    let window = Rc::new(
        WindowBuilder::new()
            .with_title("Fraqon 覆盖层探针")
            .with_inner_size(size)
            .with_position(position)
            .with_decorations(false)
            .with_resizable(false)
            .with_always_on_top(true)
            .with_visible(false)
            .build(&event_loop)
            .expect("failed to create overlay window"),
    );

    let context = softbuffer::Context::new(window.clone()).expect("softbuffer context");
    let mut surface =
        softbuffer::Surface::new(&context, window.clone()).expect("softbuffer surface");
    surface
        .resize(
            NonZeroU32::new(size.width).expect("width"),
            NonZeroU32::new(size.height).expect("height"),
        )
        .expect("resize");

    // 预热：渲染器、Skia 光栅表面与软缓冲全屏表面都在计时前就绪。
    let renderer = OverlayRenderer::new(size.width, size.height);
    let scene = OverlayScene::sample(size.width, size.height, Theme::DARK);
    {
        let mut buffer = surface.buffer_mut().expect("buffer");
        renderer.draw_into(&mut buffer, &scene);
        buffer.present().expect("present");
    }
    tracing::info!("预热完成：{:?}", boot.elapsed());

    let mut done = 0usize;
    let mut wakeup: Option<Instant> = None;
    let mut deadline: Option<Instant> = None;
    let mut totals: Vec<f64> = Vec::with_capacity(samples);

    event_loop.run(move |event, _, control_flow| {
        match event {
            Event::NewEvents(StartCause::Init) => {
                wakeup = Some(Instant::now());
                window.set_visible(true);
                window.request_redraw();
            }
            Event::NewEvents(StartCause::ResumeTimeReached { .. }) => {
                deadline = None;
                wakeup = Some(Instant::now());
                window.set_visible(true);
                window.request_redraw();
            }
            Event::RedrawRequested(_) => {
                let start = Instant::now();
                let mut buffer = surface.buffer_mut().expect("buffer");
                renderer.draw_into(&mut buffer, &scene);
                let raster = start.elapsed();
                buffer.present().expect("present");
                let presented = start.elapsed();

                if let Some(t) = wakeup.take() {
                    let total = t.elapsed();
                    let ms = total.as_secs_f64() * 1e3;
                    totals.push(ms);
                    done += 1;
                    let wake_cost = (total - presented).as_secs_f64() * 1e3;
                    tracing::info!(
                        "#{done} 唤醒→上屏 {ms:.1}ms · 其中等待 {wake_cost:.1}ms · 光栅 {:.1}ms · 呈现 {:.1}ms",
                        raster.as_secs_f64() * 1e3,
                        (presented - raster).as_secs_f64() * 1e3,
                    );
                }

                if done >= samples {
                    report(&mut totals);
                    *control_flow = ControlFlow::Exit;
                    return;
                }
                window.set_visible(false);
                deadline = Some(Instant::now() + GAP);
            }
            Event::WindowEvent { event, .. } => match event {
                WindowEvent::KeyboardInput { event, .. } => {
                    if matches!(event.state, ElementState::Pressed)
                        && event.logical_key == Key::Escape
                    {
                        *control_flow = ControlFlow::Exit;
                        return;
                    }
                }
                WindowEvent::CloseRequested => {
                    *control_flow = ControlFlow::Exit;
                    return;
                }
                _ => {}
            },
            _ => {}
        }

        *control_flow = match deadline {
            Some(t) => ControlFlow::WaitUntil(t),
            None => ControlFlow::Wait,
        };
    });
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
