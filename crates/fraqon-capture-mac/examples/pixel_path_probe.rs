//! 探针：SCK 单帧的像素格式与两条取像素路径的耗时对比。
//!
//! 现在抓帧后统一走 `rgba_data()`，它内部开一个 `CGBitmapContext` 把 CGImage
//! 重绘一遍。整屏 3024×1964 时这一段实测 24–35 ms，是 `帧到达` 里的第二大块。
//!
//! 这个探针回答两件事：
//! 1. SCK 给的 `CGImage` 到底是不是 32 位 BGRA、行是否紧排（决定能不能直接读字节）；
//! 2. 「CGBitmapContext 重绘」比「provider 取字节 + 一次 swizzle」慢多少。
//!
//! 用法：`cargo run --release -p fraqon-capture-mac --example pixel_path_probe`

#![cfg(target_os = "macos")]

use std::ffi::c_void;
use std::time::Instant;

use screencapturekit::screenshot_manager::{CGImageExt, SCScreenshotManager};
use screencapturekit::shareable_content::SCShareableContent;
use screencapturekit::stream::configuration::SCStreamConfiguration;
use screencapturekit::stream::content_filter::SCContentFilter;

unsafe extern "C" {
    fn CGImageGetDataProvider(image: *const c_void) -> *const c_void;
    fn CGDataProviderCopyData(provider: *const c_void) -> *const c_void;
    fn CFDataGetBytePtr(data: *const c_void) -> *const u8;
    fn CFDataGetLength(data: *const c_void) -> isize;
    fn CFRelease(cf: *const c_void);
    fn CGImageGetAlphaInfo(image: *const c_void) -> u32;
    fn CGImageGetBitmapInfo(image: *const c_void) -> u32;
}

fn main() {
    let samples: usize = std::env::var("FRAQON_SAMPLES")
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(8)
        .max(1);

    let content = SCShareableContent::get().expect("SCShareableContent 失败（可能没录屏权限）");
    let display = content.displays().into_iter().next().expect("没有显示器");
    let filter = SCContentFilter::create()
        .with_display(&display)
        .build()
        .expect("建 filter 失败");
    let config = SCStreamConfiguration::new()
        .with_width(display.width())
        .with_height(display.height())
        .with_shows_cursor(false);

    // 预热一帧，排除 SCK 内部管线建立。
    let _ = SCScreenshotManager::capture_image(&filter, &config).expect("预热抓帧失败");

    let mut render_ms = Vec::new();
    let mut provider_ms = Vec::new();
    let mut swizzle_ms = Vec::new();
    let mut layout_printed = false;

    for _ in 0..samples {
        let image = SCScreenshotManager::capture_image(&filter, &config).expect("抓帧失败");

        if !layout_printed {
            let (w, h) = (image.width(), image.height());
            let bpc = image.bits_per_component();
            let bpp = image.bits_per_pixel();
            let stride = image.bytes_per_row();
            let tight = w * 4;
            println!("== CGImage 布局 ==");
            println!("  {w}×{h} · bits/component {bpc} · bits/pixel {bpp}");
            println!(
                "  bytesPerRow {stride}（紧排应为 {tight}），padding {} ",
                stride - tight
            );
            println!(
                "  alphaInfo {:#x} · bitmapInfo {:#x}",
                unsafe { CGImageGetAlphaInfo(image.as_ptr()) },
                unsafe { CGImageGetBitmapInfo(image.as_ptr()) }
            );
            println!(
                "  判定：{}",
                if bpp == 32 && bpc == 8 && stride == tight {
                    "可直接读字节（32 位、行紧排）"
                } else if bpp == 32 && bpc == 8 {
                    "可直接读字节（32 位、行有 padding，需逐行拷）"
                } else {
                    "不能直接读：位深/布局不符，必须走 CGBitmapContext 重绘"
                }
            );
            layout_printed = true;
        }

        // 路径 A：CGBitmapContext 重绘（现状）
        let started = Instant::now();
        let rendered = image.rgba_data().expect("rgba_data 失败");
        render_ms.push(started.elapsed().as_secs_f64() * 1000.0);

        // 路径 B：provider 取字节 + 一次行拷贝 + BGRA→RGBA swizzle
        let started = Instant::now();
        let (w, h) = (image.width(), image.height());
        let stride = image.bytes_per_row();
        let mut out = vec![0u8; w * h * 4];
        unsafe {
            let provider = CGImageGetDataProvider(image.as_ptr());
            assert!(!provider.is_null(), "CGImage 没有 data provider");
            let data = CGDataProviderCopyData(provider);
            assert!(!data.is_null(), "CGDataProviderCopyData 失败");
            let ptr = CFDataGetBytePtr(data);
            let len = CFDataGetLength(data) as usize;
            assert!(len >= stride * h, "CFData 长度 {len} 小于 {stride}×{h}");
            for row in 0..h {
                let src = ptr.add(row * stride);
                let dst = out.as_mut_ptr().add(row * w * 4);
                std::ptr::copy_nonoverlapping(src, dst, w * 4);
            }
            CFRelease(data);
        }
        let copy_done = started.elapsed().as_secs_f64() * 1000.0;
        provider_ms.push(copy_done);

        // swizzle：BGRA → RGBA（按 u32 换首尾字节）
        let started = Instant::now();
        let words = out.as_mut_ptr().cast::<u32>();
        for i in 0..w * h {
            let p = unsafe { words.add(i).read() };
            let b = p & 0xFF;
            let r = (p >> 16) & 0xFF;
            let v = (p & 0xFF00FF00) | (b << 16) | r;
            unsafe { words.add(i).write(v) };
        }
        swizzle_ms.push(started.elapsed().as_secs_f64() * 1000.0);

        assert_eq!(out.len(), rendered.len(), "两条路径字节数不一致");
        // 抽样校验：中心像素一致才说明 swizzle 对了
        let mid = ((h / 2) * w + w / 2) * 4;
        assert_eq!(
            &out[mid..mid + 4],
            &rendered[mid..mid + 4],
            "中心像素与 CGBitmapContext 结果不一致"
        );
    }

    let med = |v: &mut Vec<f64>| {
        v.sort_by(|a, b| a.partial_cmp(b).unwrap());
        v[v.len() / 2]
    };
    println!("== 耗时中位（{} 次）==", samples);
    println!(
        "  A  rgba_data（CGBitmapContext 重绘）  {:.2} ms",
        med(&mut render_ms)
    );
    println!(
        "  B1 provider 取字节 + 行拷贝          {:.2} ms",
        med(&mut provider_ms)
    );
    println!(
        "  B2 swizzle BGRA→RGBA                 {:.2} ms",
        med(&mut swizzle_ms)
    );
    let b_total = med(&mut provider_ms) + med(&mut swizzle_ms);
    println!(
        "  B 合计 {:.2} ms → 相对 A 省 {:.2} ms",
        b_total,
        med(&mut render_ms) - b_total
    );
}
