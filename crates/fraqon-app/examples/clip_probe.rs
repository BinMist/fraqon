//! 剪贴板面板与排除应用窗的离屏探针：渲染成 PNG，用来先看视觉。
//!
//! 运行：`cargo run --release -p fraqon-app --example clip_probe`

use fraqon_overlay::{applist, clipview};
use fraqon_ui::Theme;
use skia_safe::{AlphaType, ColorType, Data, ImageInfo};

fn save(name: &str, buf: &[u32], w: u32, h: u32) {
    let info = ImageInfo::new(
        (w as i32, h as i32),
        ColorType::RGBA8888,
        AlphaType::Unpremul,
        None,
    );
    let rgba: Vec<u8> = buf
        .iter()
        .flat_map(|px| {
            let b = (px & 0xFF) as u8;
            let g = ((px >> 8) & 0xFF) as u8;
            let r = ((px >> 16) & 0xFF) as u8;
            [r, g, b, 255]
        })
        .collect();
    let data = Data::new_copy(&rgba);
    let image = skia_safe::images::raster_from_data(&info, data, w as usize * 4).unwrap();
    #[allow(deprecated)]
    let png = image
        .encode_to_data(skia_safe::EncodedImageFormat::PNG)
        .unwrap();
    std::fs::write(name, png.as_bytes()).unwrap();
    println!("{name}");
}

fn main() {
    fraqon_i18n::set_lang(fraqon_config::Lang::Zh);
    let scale = 2.0;
    let theme = Theme::by_dark_mode(false);

    let rows: Vec<clipview::Row> = [
        (
            "fraqon 项目整体开发进度：P1 剩余四项已全部落地",
            "2 分钟前",
            "Fraqon",
        ),
        ("https://github.com/binsail/fraqon", "12 分钟前", "Safari"),
        (
            "SELECT * FROM clip_entries WHERE app = 'com.apple.Notes'",
            "1 小时前",
            "Terminal",
        ),
        ("会议纪要：剪贴板搜索 + 隐私排除", "昨天", "飞书"),
    ]
    .into_iter()
    .enumerate()
    .map(|(index, (text, when, source))| clipview::Row {
        text: text.to_owned(),
        when: when.to_owned(),
        kind: if text.starts_with("http") {
            clipview::Kind::Link
        } else {
            clipview::Kind::Text
        },
        thumb: None,
        index,
        source: source.to_owned(),
    })
    .collect();

    for query in ["", "fraqon"] {
        let w = (clipview::PANEL_W * scale) as u32;
        let h = (clipview::PANEL_H * scale) as u32;
        let mut buf = vec![0u32; (w * h) as usize];
        clipview::render(
            &mut buf,
            w,
            h,
            &clipview::Scene {
                rows: &rows,
                hover: Some(0),
                scroll: 0.0,
                theme,
                scale,
                query,
                title: None,
                clear: true,
                empty: None,
                search: true,
                icons: true,
                placeholder: None,
                highlight: None,
                close: true,
                count: true,
            },
        );
        save(
            &format!(
                "/tmp/clip-probe-{}.png",
                if query.is_empty() {
                    "search-empty"
                } else {
                    query
                }
            ),
            &buf,
            w,
            h,
        );
    }

    let apps: Vec<applist::Row> = [
        ("飞书", "com.bytedance.lark", true),
        ("终端", "com.apple.Terminal", false),
        ("Safari", "com.apple.Safari", false),
        ("1Password", "com.1password.1password", true),
    ]
    .into_iter()
    .map(|(name, bundle, on)| applist::Row {
        name: name.to_owned(),
        bundle: bundle.to_owned(),
        on,
    })
    .collect();
    let w = (applist::PANEL_W * scale) as u32;
    let h = (applist::PANEL_H * scale) as u32;
    let mut buf = vec![0u32; (w * h) as usize];
    applist::render(
        &mut buf,
        w,
        h,
        &applist::Scene {
            rows: &apps,
            hover: Some(1),
            scroll: 0.0,
            theme,
            scale,
        },
    );
    save("/tmp/clip-probe-exclude.png", &buf, w, h);
}
