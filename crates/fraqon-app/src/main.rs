//! M0 探针：验证「预热窗口的唤醒延迟」。
//!
//! 启动时创建覆盖层窗口但保持隐藏（预热态），然后模拟按下 F1 的唤醒路径：
//! `set_visible(true)` + `request_redraw()`，测量到首帧绘制的耗时。
//! 目标：≤ 80 ms。按 Esc 退出。

use std::time::Instant;

use tao::dpi::LogicalSize;
use tao::event::{ElementState, Event, WindowEvent};
use tao::event_loop::{ControlFlow, EventLoop};
use tao::keyboard::Key;
use tao::window::WindowBuilder;

fn main() {
    tracing_subscriber::fmt()
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_default_env()
                .unwrap_or_else(|_| tracing_subscriber::EnvFilter::new("info")),
        )
        .init();

    tracing::info!(
        "默认热键 {} · 捕获后端显示器数 {}",
        fraqon_platform::Hotkey::default().label(),
        fraqon_capture::backend::create().display_count()
    );

    let boot = Instant::now();
    let event_loop = EventLoop::new();

    // 预热：窗口创建后不显示，常驻在内存里。
    let window = WindowBuilder::new()
        .with_title("Fraqon")
        .with_inner_size(LogicalSize::new(560.0, 320.0))
        .with_decorations(false)
        .with_resizable(false)
        .with_always_on_top(true)
        .with_transparent(true)
        .with_visible(false)
        .build(&event_loop)
        .expect("failed to create overlay window");

    tracing::info!("窗口创建完成，预热耗时 {:?}", boot.elapsed());

    if let Some(monitor) = window.current_monitor() {
        tracing::info!(
            "显示器：{} · 物理 {:?} · 缩放因子 {}",
            monitor.name().as_deref().unwrap_or("<unknown>"),
            monitor.size(),
            monitor.scale_factor()
        );
    }

    let mut wakeup: Option<Instant> = None;
    let mut reported = false;
    let mut shown = false;

    event_loop.run(move |event, _, control_flow| {
        *control_flow = ControlFlow::Wait;

        match event {
            // 模拟按下 F1：预热态窗口第一次显示的时刻就是唤醒起点。
            Event::NewEvents(tao::event::StartCause::Init) if !shown => {
                shown = true;
                wakeup = Some(Instant::now());
                window.set_visible(true);
                window.request_redraw();
            }
            // tao 把重绘事件放在顶层，而不是 WindowEvent 里。
            Event::RedrawRequested(_) => {
                if let Some(t) = wakeup
                    && !reported
                {
                    reported = true;
                    let cost = t.elapsed();
                    let verdict = if cost.as_millis() <= 80 {
                        "PASS"
                    } else {
                        "FAIL"
                    };
                    tracing::info!("唤醒到首帧：{cost:?} [{verdict}]，目标 ≤ 80ms");
                }
            }
            Event::WindowEvent { event, .. } => match event {
                WindowEvent::KeyboardInput { event, .. } => {
                    if matches!(event.state, ElementState::Pressed)
                        && event.logical_key == Key::Escape
                    {
                        *control_flow = ControlFlow::Exit;
                    }
                }
                WindowEvent::CloseRequested => *control_flow = ControlFlow::Exit,
                _ => {}
            },
            Event::LoopDestroyed => tracing::info!("退出"),
            _ => {}
        }
    });
}
