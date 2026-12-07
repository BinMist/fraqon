//! 诊断：在子线程里调用 SCScreenshotManager 是否会超时。

use fraqon_capture::ScreenCapture;

fn main() {
    let handle = std::thread::spawn(|| {
        let started = std::time::Instant::now();
        let capture = fraqon_capture_mac::MacCapture::new();
        let result = match capture {
            Ok(c) => match c.grab_display(0) {
                Ok(f) => format!("ok {:.0}x{:.0}", f.size.width, f.size.height),
                Err(e) => format!("grab err: {e}"),
            },
            Err(e) => format!("init err: {e}"),
        };
        println!("子线程结果（{:?}）：{result}", started.elapsed());
    });
    handle.join().unwrap();
}
