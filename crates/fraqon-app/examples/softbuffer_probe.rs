//! 诊断探针：softbuffer 画出来的东西到底有没有上屏。
//!
//! 背景：M1 的覆盖层窗口在 `CGWindowList` 里能看到（layer 3、onscreen），但
//! `screencapture` 拍不到任何内容，`kCGWindowMemoryUsage` 只有 2368 字节。
//! 这个探针只做一件事：开一个普通可见窗口，刷成纯红，然后停在那里。
//!
//! 跑法：`cargo run --release -p fraqon-app --example softbuffer_probe`
//! 然后另开终端 `screencapture -x /tmp/probe.png`，看有没有红块。

use std::num::NonZeroU32;
use std::sync::Arc;

use winit::application::ApplicationHandler;
use winit::dpi::LogicalSize;
use winit::event::WindowEvent;
use winit::event_loop::{ActiveEventLoop, ControlFlow, EventLoop};
use winit::window::{Window, WindowId};

struct Probe {
    window: Option<Arc<Window>>,
    surface: Option<softbuffer::Surface<Arc<Window>, Arc<Window>>>,
}

impl ApplicationHandler for Probe {
    fn resumed(&mut self, event_loop: &ActiveEventLoop) {
        let window = Arc::new(
            event_loop
                .create_window(
                    Window::default_attributes()
                        .with_title("softbuffer probe")
                        .with_inner_size(if std::env::var("PROBE_FULL").is_ok() {
                            let m = event_loop.primary_monitor().unwrap();
                            winit::dpi::Size::Physical(m.size())
                        } else {
                            winit::dpi::Size::Logical(LogicalSize::new(800.0, 600.0))
                        })
                        .with_decorations(std::env::var("PROBE_DECOR").is_err())
                        .with_resizable(std::env::var("PROBE_DECOR").is_err())
                        // 复现 M1 的时序：先隐藏建窗，抓帧完成（这里用 1 s 代替）后再上屏。
                        .with_visible(std::env::var("PROBE_EARLY").is_err()),
                )
                .expect("window"),
        );
        let context = softbuffer::Context::new(window.clone()).expect("context");
        let mut surface = softbuffer::Surface::new(&context, window.clone()).expect("surface");
        let size = window.inner_size();
        surface
            .resize(
                NonZeroU32::new(size.width).unwrap(),
                NonZeroU32::new(size.height).unwrap(),
            )
            .expect("resize");
        surface
            .buffer_mut()
            .expect("buffer")
            .present()
            .expect("present");
        tracing::info!("probe 窗口已创建并 present 一次");
        if std::env::var("PROBE_EARLY").is_err() {
            let w = window.clone();
            std::thread::spawn(move || {
                std::thread::sleep(std::time::Duration::from_millis(1000));
                w.set_visible(true);
                println!("1s 后 set_visible(true)");
            });
        }
        self.window = Some(window);
        self.surface = Some(surface);
        event_loop.set_control_flow(ControlFlow::Wait);
    }

    fn window_event(&mut self, _event_loop: &ActiveEventLoop, _id: WindowId, event: WindowEvent) {
        if let WindowEvent::RedrawRequested = event {
            let (Some(window), Some(surface)) = (self.window.as_ref(), self.surface.as_mut())
            else {
                return;
            };
            let size = window.inner_size();
            if size.width > 0 && size.height > 0 {
                surface
                    .resize(
                        NonZeroU32::new(size.width).unwrap(),
                        NonZeroU32::new(size.height).unwrap(),
                    )
                    .expect("resize");
                let mut buffer = surface.buffer_mut().expect("buffer");
                for px in buffer.iter_mut() {
                    *px = 0x00_00_ff; // softbuffer 用 0RGB，红色在上两位
                }
                buffer.present().expect("present");
                println!("present 完成 {:?}", size);
            }
        }
    }
}

fn main() {
    tracing_subscriber::fmt()
        .with_max_level(tracing::Level::INFO)
        .init();
    let event_loop = EventLoop::new().expect("event loop");
    let mut probe = Probe {
        window: None,
        surface: None,
    };
    event_loop.run_app(&mut probe).expect("run");
}
