//! 成品装饰样张：一张合成图 + 圆角/阴影，输出 PNG 用肉眼验收。
//!
//! 运行：`cargo run --release -p fraqon-app --example export_probe`
//! 输出：`/tmp/export_probe.png`

use fraqon_capture::Frame;
use fraqon_core::Size;
use fraqon_overlay::Decoration;

fn main() {
    let w = 480u32;
    let h = 300u32;
    let mut rgba = vec![0u8; (w * h * 4) as usize];
    for y in 0..h {
        for x in 0..w {
            let i = ((y * w + x) * 4) as usize;
            // 一道斜向渐变 + 一条竖线，方便看圆角切得干不干净。
            rgba[i] = (60 + (x * 180 / w)) as u8;
            rgba[i + 1] = (90 + (y * 120 / h)) as u8;
            rgba[i + 2] = 200;
            rgba[i + 3] = 255;
        }
    }
    let frame = Frame {
        size: Size::new(f64::from(w), f64::from(h)),
        scale: 1.0,
        rgba: rgba.into(),
    };

    let start = std::time::Instant::now();
    let out = fraqon_overlay::decorate(
        &frame,
        Decoration {
            radius: 12.0,
            shadow: 28.0,
            shadow_rgb: (0, 0, 0),
            scale: 2.0,
        },
    )
    .expect("装饰失败");
    println!(
        "装饰后 {}×{}，耗时 {:?}",
        out.size.width,
        out.size.height,
        start.elapsed()
    );

    // 铺一块白底再贴上去，否则透明区域在查看器里看不出阴影。
    let pad = 60u32;
    let canvas_w = out.size.width as u32 + pad * 2;
    let canvas_h = out.size.height as u32 + pad * 2;
    let mut canvas = vec![255u8; (canvas_w * canvas_h * 4) as usize];
    for y in 0..out.size.height as u32 {
        for x in 0..out.size.width as u32 {
            let src = ((y * out.size.width as u32 + x) * 4) as usize;
            let a = out.rgba[src + 3] as u32;
            if a == 0 {
                continue;
            }
            let dst = (((y + pad) * canvas_w + x + pad) * 4) as usize;
            for c in 0..3 {
                let v = out.rgba[src + c] as u32;
                let bg = canvas[dst + c] as u32;
                canvas[dst + c] = ((v * a + bg * (255 - a)) / 255) as u8;
            }
            canvas[dst + 3] = 255;
        }
    }

    let info = skia_safe::ImageInfo::new(
        (canvas_w as i32, canvas_h as i32),
        skia_safe::ColorType::RGBA8888,
        skia_safe::AlphaType::Unpremul,
        None,
    );
    let data = skia_safe::Data::new_copy(&canvas);
    let image = skia_safe::images::raster_from_data(&info, data, canvas_w as usize * 4).unwrap();
    #[allow(deprecated)]
    let png = image
        .encode_to_data(skia_safe::EncodedImageFormat::PNG)
        .unwrap();
    std::fs::write("/tmp/export_probe.png", png.as_bytes()).unwrap();
    println!("已写出 /tmp/export_probe.png");
}
