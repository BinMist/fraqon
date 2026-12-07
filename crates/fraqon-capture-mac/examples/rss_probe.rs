//! 诊断探针：连续抓帧时进程真实占用会不会涨。
//!
//! 背景：M2 里每完成一次截图会话，`ps` 的 RSS 就多约 24 MB（正好一帧整屏），
//! 一度怀疑抓帧路径有句柄没释放。查下来是**量错了指标**：整屏抓帧会把自己
//! 那张 IOSurface 只读映射进本进程，页面算进 RSS，但属于 clean/可回收页，
//! 不计入 phys_footprint。实测连抓 200 帧后 RSS 768 MB、phys_footprint 仍 28 MB。
//!
//! 所以判内存用 `footprint -p <pid>` 的 phys_footprint，不用 RSS。
//! 这个探针留着做回归：抓帧路径真泄漏时 phys_footprint 会跟着涨。
//!
//! 跑法：`cargo run --release -p fraqon-capture-mac --example rss_probe`
//! 配合：`footprint -p $(pgrep -f rss_probe)`

use std::time::Duration;

use fraqon_capture::ScreenCapture;

fn main() {
    let rounds: usize = std::env::var("FRAQON_ROUNDS")
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(10);
    println!("抓 {rounds} 帧，每帧间隔 600 ms；外部用 footprint 采样 phys_footprint");

    // FRAQON_RENEW=1：每轮都新建 MacCapture（等于每轮重新查一次 SCShareableContent），
    // 用来验证「每次抓帧重建后端」会不会留下不回收的窗口快照。
    let renew = std::env::var("FRAQON_RENEW").is_ok();

    std::thread::sleep(Duration::from_millis(800));
    for i in 0..rounds {
        let _ = renew;
        let capture = fraqon_capture_mac::MacCapture::new().expect("capture");
        let frame = capture.grab_display(0).expect("grab");
        let bytes = frame.rgba.len();
        drop(frame);
        println!("{i:02}: 抓完并丢弃 {bytes} 字节");
        std::thread::sleep(Duration::from_millis(600));
    }
    println!("结束");
}
