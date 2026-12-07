//! M0 探针：ScreenCaptureKit 单帧抓取延迟。
//!
//! 两个场景各测一轮：
//! 1. 整屏原生像素（Retina 2x）——全屏预览必须承受的量；
//! 2. 选区 800×600 点 @2x——成品图实际走的路（SCK 抓取阶段就裁好）。
//!
//! 记录三段耗时：建 filter / 抓 CGImage / 转 RGBA；顺手把首帧存 PNG，
//! 避免「延迟很低但抓的是空图」这种假通过。
//!
//! 用法：`cargo run --release -p fraqon-capture-mac --example capture_probe`
//! 环境变量 `FRAQON_SAMPLES` 控制每轮样本数（默认 10）。

use std::time::{Duration, Instant};

use fraqon_capture::ScreenCapture;
use fraqon_capture_mac::{MacCapture, permission};
use fraqon_core::geometry::Rect;

fn main() {
    let samples: usize = std::env::var("FRAQON_SAMPLES")
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(10)
        .max(1);

    println!("== Fraqon · ScreenCaptureKit 抓帧探针 ==");
    let granted = permission::preflight();
    println!("录屏权限 preflight = {granted}");

    if !granted {
        println!("当前未授权，调用 request() 触发系统授权框……");
        let result = permission::request();
        println!("request() 返回 {result}");
        println!("若刚在弹框里点了「允许」，需要重启本进程才会生效（TCC 既有行为）。");
        println!("未授权路径结论：权限可查、可请求，且以下是真实拒绝而不是空帧");
        std::process::exit(2);
    }

    let setup_started = Instant::now();
    let capture = MacCapture::new().expect("构造 MacCapture 失败");
    println!(
        "枚举显示器耗时 {:?}，共 {} 个",
        setup_started.elapsed(),
        capture.display_count()
    );
    for (index, info) in capture.displays().iter().enumerate() {
        println!(
            "  [{index}] display {}: {:.0}×{:.0} 点 · {:.0}×{:.0} 像素 · @{:.0}x",
            info.display_id,
            info.points.width,
            info.points.height,
            info.pixels.width,
            info.pixels.height,
            info.scale
        );
    }
    let info = capture.display_info(0).expect("没有显示器");

    // 预热：第一次抓取会带上 SCK 内部初始化与 GPU 管线建立，不能计入稳态。
    let warm_started = Instant::now();
    let (warm_frame, warm_timing) = capture.grab_with_timing(0).expect("预热抓帧失败");
    println!(
        "预热一帧 {:?}（filter {:?} / capture {:?} / convert {:?}）",
        warm_started.elapsed(),
        warm_timing.filter,
        warm_timing.capture,
        warm_timing.convert
    );
    if !warm_frame.is_consistent() {
        println!(
            "帧缓冲不自洽：声明 {}×{}，实际 {} 字节",
            warm_frame.size.width,
            warm_frame.size.height,
            warm_frame.byte_len()
        );
        std::process::exit(1);
    }
    println!(
        "首帧 {:.0}×{:.0} · {:.1} MB",
        warm_frame.size.width,
        warm_frame.size.height,
        warm_frame.byte_len() as f64 / 1e6
    );
    if let Err(err) = save_png("/tmp/fraqon-capture.png", &warm_frame) {
        println!("PNG 落盘失败：{err}");
    } else {
        println!("首帧已存 /tmp/fraqon-capture.png，用来确认抓的是真实画面");
    }

    // 选区：屏幕正中 800×600 点。
    let roi = {
        let width = 800.0_f64.min(info.points.width);
        let height = 600.0_f64.min(info.points.height);
        Rect::new(
            (info.points.width - width) / 2.0,
            (info.points.height - height) / 2.0,
            width,
            height,
        )
    };

    println!(
        "\n-- 整屏原生像素 {:.0}×{:.0}（{:?} 样本） --",
        info.pixels.width, info.pixels.height, samples
    );
    let full = run_round(samples, || capture.grab_with_timing(0));

    println!(
        "\n-- 选区 {:.0}×{:.0} 点 @{:.0}x（成品图路径） --",
        roi.right() - roi.left(),
        roi.bottom() - roi.top(),
        info.scale
    );
    let region = run_round(samples, || capture.grab_region_with_timing(0, roi));

    println!("\n== 结论（目标：抓帧→可显示 ≤ 40 ms） ==");
    verdict("整屏原生像素", &full);
    verdict("选区 800×600", &region);
}

/// 跑一轮采样，打印每次的分段耗时，返回总耗时与帧尺寸。
fn run_round(
    samples: usize,
    mut grab: impl FnMut() -> Result<
        (fraqon_capture::Frame, fraqon_capture_mac::StageTiming),
        fraqon_capture::CaptureError,
    >,
) -> Round {
    let mut totals = Vec::with_capacity(samples);
    let mut round = Round::default();
    for index in 1..=samples {
        let (frame, timing) = grab().expect("抓帧失败");
        let total = timing.total();
        totals.push(total);
        round.size = (frame.size.width, frame.size.height);
        round.bytes = frame.byte_len();
        round.consistent &= frame.is_consistent();
        println!(
            "#{index:<2} 总计 {:>6.1} ms · filter {:>5.1} / capture {:>5.1} / convert {:>5.1} · {:.0}×{:.0} · {:.1} MB{}",
            ms(total),
            ms(timing.filter),
            ms(timing.capture),
            ms(timing.convert),
            frame.size.width,
            frame.size.height,
            frame.byte_len() as f64 / 1e6,
            if frame.is_consistent() {
                ""
            } else {
                "  ✗ 长度不自洽"
            }
        );
    }
    println!(
        "帧 {:.0}×{:.0} · {:.1} MB/帧 · 中位 {:.1} ms · p95 {:.1} ms",
        round.size.0,
        round.size.1,
        round.bytes as f64 / 1e6,
        ms(median(&totals)),
        ms(p95(&totals))
    );
    round.totals = totals;
    round
}

#[derive(Default)]
struct Round {
    totals: Vec<Duration>,
    size: (f64, f64),
    bytes: usize,
    consistent: bool,
}

fn verdict(label: &str, round: &Round) {
    let p = p95(&round.totals);
    let pass = p <= Duration::from_millis(40);
    println!(
        "{label}: 中位 {:.1} ms · p95 {:.1} ms · 帧 {:.0}×{:.0} → {}",
        ms(median(&round.totals)),
        ms(p),
        round.size.0,
        round.size.1,
        if pass { "PASS" } else { "FAIL" }
    );
}

fn median(values: &[Duration]) -> Duration {
    let mut sorted = values.to_vec();
    sorted.sort();
    sorted[sorted.len() / 2]
}

fn p95(values: &[Duration]) -> Duration {
    let mut sorted = values.to_vec();
    sorted.sort();
    let index = ((sorted.len() as f64 * 0.95).ceil() as usize)
        .saturating_sub(1)
        .min(sorted.len() - 1);
    sorted[index]
}

fn ms(d: Duration) -> f64 {
    d.as_secs_f64() * 1e3
}

/// 把 RGBA8 帧写成 PNG，用来肉眼确认抓到的不是黑图。
fn save_png(path: &str, frame: &fraqon_capture::Frame) -> Result<(), String> {
    use skia_safe::{AlphaType, ColorType, Data, ImageInfo};

    let (w, h) = (frame.size.width as i32, frame.size.height as i32);
    let info = ImageInfo::new((w, h), ColorType::RGBA8888, AlphaType::Unpremul, None);
    let data = Data::new_copy(&frame.rgba);
    let image = skia_safe::images::raster_from_data(&info, data, frame.size.width as usize * 4)
        .ok_or("raster_from_data 失败")?;
    // skia-safe 0.158 只提供旧的 encode_to_data；这里编的是光栅图，路径本身安全。
    #[allow(deprecated)]
    let encoded = image
        .encode_to_data(skia_safe::EncodedImageFormat::PNG)
        .ok_or("PNG 编码失败")?;
    std::fs::write(path, encoded.as_bytes()).map_err(|e| e.to_string())
}
