//! 晾衣绳离屏探针：直接画一条出来存 PNG，先看视觉对不对。
//!
//! 运行：`cargo run --release -p fraqon-app --example shelf_probe`

use fraqon_overlay::shelfview::{self, Item, Scene};
use fraqon_ui::Theme;
use skia_safe::{AlphaType, ColorType, Data, Image, ImageInfo};

fn thumb(i: usize) -> Image {
    let (w, h) = (300usize, 200usize);
    let mut buf = vec![0u8; w * h * 4];
    let palettes = [
        (60u8, 120u8, 220u8),
        (220, 120, 60),
        (80, 180, 120),
        (150, 100, 200),
    ];
    let (r, g, b) = palettes[i % palettes.len()];
    for y in 0..h {
        for x in 0..w {
            let o = (y * w + x) * 4;
            buf[o] = b;
            buf[o + 1] = g;
            buf[o + 2] = r;
            buf[o + 3] = 255;
        }
    }
    let info = ImageInfo::new((w as i32, h as i32), ColorType::BGRA8888, AlphaType::Premul, None);
    skia_safe::images::raster_from_data(&info, Data::new_copy(&buf), w * 4).unwrap()
}

fn save(name: &str, buf: &[u8], w: usize, h: usize) {
    let info = ImageInfo::new((w as i32, h as i32), ColorType::BGRA8888, AlphaType::Premul, None);
    let image = skia_safe::images::raster_from_data(&info, Data::new_copy(buf), w * 4).unwrap();
    #[allow(deprecated)]
    let png = image
        .encode_to_data(skia_safe::EncodedImageFormat::PNG)
        .unwrap();
    std::fs::write(format!("/tmp/shelf-{name}.png"), png.as_bytes()).unwrap();
    println!("/tmp/shelf-{name}.png");
}

fn main() {
    let scale = 2.0f32;
    let (lw, lh) = (980usize, 156usize);
    let (w, h) = ((lw as f32 * scale) as usize, (lh as f32 * scale) as usize);
    for theme in [Theme::LIGHT, Theme::DARK] {
        for hover in [None, Some(1usize)] {
            let th = [thumb(0), thumb(1), thumb(2)];
            let items: Vec<Item> = th
                .iter()
                .enumerate()
                .map(|(i, image)| Item {
                    image,
                    label: format!("{:02}:{:02} · 1512×982", 9 + i, 10 + i * 5),
                })
                .collect();
            let mut buf = vec![0u8; w * h * 4];
            let scene = Scene {
                items: &items,
                hover,
                theme,
                scale,
                hint: "点一下写回剪贴板 · ⌥ 拖成文件 · 空格 Quick Look",
            };
            shelfview::render(&mut buf, w, h, scale, &scene);
            let name = format!(
                "{}-{}",
                if matches!(theme, Theme::LIGHT) { "light" } else { "dark" },
                if hover.is_some() { "hover" } else { "idle" }
            );
            save(&name, &buf, w, h);
        }
    }
    // 空状态
    let mut buf = vec![0u8; w * h * 4];
    let scene = Scene { items: &[], hover: None, theme: Theme::DARK, scale, hint: "点一下写回剪贴板 · ⌥ 拖成文件 · 空格 Quick Look" };
    shelfview::render(&mut buf, w, h, scale, &scene);
    save("empty", &buf, w, h);
}
