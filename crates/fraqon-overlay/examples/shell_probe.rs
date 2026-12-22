//! 带壳渲染探针：`cargo run --release -p fraqon-overlay --example shell_probe -- in.png out.png model`
//! 只用于验收截图，不参与 app 运行。

use fraqon_capture::Frame;
use fraqon_config::ShellModel;
use fraqon_core::geometry::Size;

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let (Some(input), Some(output)) = (args.get(1), args.get(2)) else {
        eprintln!("用法：shell_probe <in.png> <out.png> [model]");
        std::process::exit(2);
    };
    let model = args
        .get(3)
        .and_then(|name| {
            ShellModel::ALL
                .iter()
                .copied()
                .find(|m| format!("{m:?}").eq_ignore_ascii_case(name))
        })
        .unwrap_or(ShellModel::Auto);

    let bytes = std::fs::read(input).expect("读输入图");
    let data = skia_safe::Data::new_copy(&bytes);
    let image = skia_safe::Image::from_encoded(data).expect("解码输入图");
    let (w, h) = (image.width(), image.height());
    let info = skia_safe::ImageInfo::new(
        (w, h),
        skia_safe::ColorType::RGBA8888,
        skia_safe::AlphaType::Unpremul,
        None,
    );
    let mut rgba = vec![0u8; w as usize * h as usize * 4];
    assert!(image.read_pixels(
        &info,
        rgba.as_mut_slice(),
        w as usize * 4,
        (0, 0),
        skia_safe::image::CachingHint::Allow
    ));

    let frame = Frame {
        size: Size::new(f64::from(w), f64::from(h)),
        scale: 1.0,
        rgba: rgba.into(),
    };
    let out = fraqon_overlay::shell::wrap(&frame, model).expect("套壳");
    let info = skia_safe::ImageInfo::new(
        (out.size.width as i32, out.size.height as i32),
        skia_safe::ColorType::RGBA8888,
        skia_safe::AlphaType::Unpremul,
        None,
    );
    let data = skia_safe::Data::new_copy(&out.rgba);
    let image = skia_safe::images::raster_from_data(&info, data, out.size.width as usize * 4)
        .expect("建输出图");
    let encoded = image
        .encode_to_data(skia_safe::EncodedImageFormat::PNG)
        .expect("编码 PNG");
    std::fs::write(output, encoded.as_bytes()).expect("写输出图");
    println!(
        "{} -> {} ({:?} {}×{})",
        input, output, model, out.size.width, out.size.height
    );
}
