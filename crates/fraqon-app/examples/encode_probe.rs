//! PNG 编码耗时/体积探针：比较不同 quality（PNG 下即 zlib 压缩级别）档位。
use std::time::Instant;

fn main() {
    let (w, h) = (1600i32, 1200i32);
    // 造一张接近真实截图的图：渐变 + 噪声块，避免纯色让压缩率失真。
    let mut rgba = vec![0u8; (w * h * 4) as usize];
    for y in 0..h {
        for x in 0..w {
            let i = ((y * w + x) * 4) as usize;
            rgba[i] = ((x / 3 + y / 5) % 256) as u8;
            rgba[i + 1] = ((y / 2) % 256) as u8;
            rgba[i + 2] = ((x ^ y) % 256) as u8;
            rgba[i + 3] = 255;
        }
    }
    let info = skia_safe::ImageInfo::new(
        (w, h),
        skia_safe::ColorType::RGBA8888,
        skia_safe::AlphaType::Unpremul,
        None,
    );
    let data = skia_safe::Data::new_copy(&rgba);
    let image = skia_safe::images::raster_from_data(&info, data, w as usize * 4).unwrap();

    for q in [100u32, 90, 70, 50, 30, 0] {
        #[allow(deprecated)]
        let mut samples = Vec::new();
        let mut len = 0;
        for _ in 0..3 {
            let t = Instant::now();
            #[allow(deprecated)]
            let d = image
                .encode_to_data_with_quality(skia_safe::EncodedImageFormat::PNG, q)
                .unwrap();
            samples.push(t.elapsed());
            len = d.len();
        }
        samples.sort();
        println!(
            "quality {q:>3}: 中位 {:>7.2?} · 体积 {:>8.1} KB",
            samples[1],
            len as f64 / 1024.0
        );
    }
}
