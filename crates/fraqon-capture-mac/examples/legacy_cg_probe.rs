//! 对照探针：CoreGraphics 旧接口（`CGDisplayCreateImage`）的抓帧耗时。
//!
//! 存在的理由：`SCScreenshotManager` 单帧有 ~40 ms 的固定开销，需要一组对照
//! 数据来判断「换快路径」值不值。这个接口在 macOS 14 起被标记弃用，但仍可用，
//! 且直接返回原生 2x 像素。
//!
//! 用法：`cargo run --release -p fraqon-capture-mac --example legacy_cg_probe`

use std::ffi::c_void;
use std::time::{Duration, Instant};

use screencapturekit::cg::CGRect;

#[link(name = "CoreGraphics", kind = "framework")]
unsafe extern "C" {
    fn CGMainDisplayID() -> u32;
    fn CGDisplayPixelsWide(display: u32) -> usize;
    fn CGDisplayPixelsHigh(display: u32) -> usize;
    fn CGDisplayCopyDisplayMode(display: u32) -> *mut c_void;
    fn CGDisplayModeGetPixelWidth(mode: *mut c_void) -> usize;
    fn CGDisplayModeGetPixelHeight(mode: *mut c_void) -> usize;
    fn CGDisplayCreateImage(display: u32) -> *mut c_void;
    fn CGImageGetWidth(image: *mut c_void) -> usize;
    fn CGImageGetHeight(image: *mut c_void) -> usize;
    fn CGColorSpaceCreateDeviceRGB() -> *mut c_void;
    fn CGColorSpaceRelease(space: *mut c_void);
    fn CGBitmapContextCreate(
        data: *mut c_void,
        width: usize,
        height: usize,
        bits_per_component: usize,
        bytes_per_row: usize,
        space: *mut c_void,
        bitmap_info: u32,
    ) -> *mut c_void;
    fn CGContextDrawImage(ctx: *mut c_void, rect: CGRect, image: *mut c_void);
    fn CGContextRelease(ctx: *mut c_void);
}

#[link(name = "CoreFoundation", kind = "framework")]
unsafe extern "C" {
    fn CFRelease(obj: *const c_void);
}

fn main() {
    let samples: usize = std::env::var("FRAQON_SAMPLES")
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(10)
        .max(1);

    let display = unsafe { CGMainDisplayID() };
    let (points_w, points_h) =
        unsafe { (CGDisplayPixelsWide(display), CGDisplayPixelsHigh(display)) };
    println!("== CGDisplayCreateImage 对照探针 ==");
    println!("display {display} · CGDisplayPixels {points_w}×{points_h}（实际是点的数量）");
    unsafe {
        let mode = CGDisplayCopyDisplayMode(display);
        if !mode.is_null() {
            println!(
                "显示模式像素 {}×{}",
                CGDisplayModeGetPixelWidth(mode),
                CGDisplayModeGetPixelHeight(mode)
            );
            CFRelease(mode);
        }
    }

    let mut totals = Vec::with_capacity(samples);
    let mut captures = Vec::with_capacity(samples);
    let mut converts = Vec::with_capacity(samples);
    let mut size = (0usize, 0usize);

    for index in 1..=samples {
        let started = Instant::now();
        let image = unsafe { CGDisplayCreateImage(display) };
        let capture = started.elapsed();
        if image.is_null() {
            println!("#{index} 返回 null：缺录屏权限");
            std::process::exit(2);
        }
        let (width, height) = unsafe { (CGImageGetWidth(image), CGImageGetHeight(image)) };
        size = (width, height);
        let bytes = width * height * 4;
        let mut buffer = vec![0u8; bytes];

        let convert_started = Instant::now();
        unsafe {
            let space = CGColorSpaceCreateDeviceRGB();
            // premultiplied last + byte order 32 big ⇒ 内存序即 RGBA8
            let context = CGBitmapContextCreate(
                buffer.as_mut_ptr().cast(),
                width,
                height,
                8,
                width * 4,
                space,
                0x4001,
            );
            if context.is_null() {
                println!("CGBitmapContextCreate 返回 null");
                std::process::exit(1);
            }
            CGContextDrawImage(
                context,
                CGRect::new(0.0, 0.0, width as f64, height as f64),
                image,
            );
            CGContextRelease(context);
            CGColorSpaceRelease(space);
            CFRelease(image);
        }
        converts.push(convert_started.elapsed());
        totals.push(started.elapsed());
        captures.push(capture);

        println!(
            "#{index:<2} 总计 {:>6.1} ms · capture {:>5.1} / convert {:>5.1} · {width}×{height} · 非零字节 {}/{}",
            ms(started.elapsed()),
            ms(capture),
            ms(convert_started.elapsed()),
            buffer.iter().filter(|b| **b != 0).count(),
            bytes
        );
    }

    println!(
        "帧 {}×{} · 中位 {:.1} ms · p95 {:.1} ms",
        size.0,
        size.1,
        ms(median(&totals)),
        ms(p95(&totals))
    );
    println!(
        "其中 capture 中位 {:.1} / p95 {:.1} ms · convert 中位 {:.1} / p95 {:.1} ms",
        ms(median(&captures)),
        ms(p95(&captures)),
        ms(median(&converts)),
        ms(p95(&converts))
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
