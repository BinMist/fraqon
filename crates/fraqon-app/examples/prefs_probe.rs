//! 偏好设置窗口的离屏探针：把每个页签 × 明暗两套渲染成 PNG。
//!
//! 不建窗口、不碰 AppKit，纯 Skia 光栅——用来在真机截图之前先把视觉敲定，
//! 每次改布局跑一遍就能看到结果。
//!
//! 运行：`cargo run --release -p fraqon-app --example prefs_probe`

use fraqon_config::{DefaultTool, SaveFormat, Settings, ShadowColor, ThemeMode};
use fraqon_overlay::prefs::{self, AboutInfo, PrefsItem, PrefsScene, PrefsTab, WINDOW_H, WINDOW_W};
use fraqon_ui::Theme;
use skia_safe::{AlphaType, ColorType, Data, ImageInfo};

fn main() {
    // 语言由环境变量指定，方便一次跑出多语种的截图。
    let lang = match std::env::var("FRAQON_PROBE_LANG").as_deref() {
        Ok("en") => fraqon_config::Lang::En,
        Ok("ja") => fraqon_config::Lang::Ja,
        Ok("ko") => fraqon_config::Lang::Ko,
        Ok("fr") => fraqon_config::Lang::Fr,
        Ok("de") => fraqon_config::Lang::De,
        Ok("es") => fraqon_config::Lang::Es,
        Ok("tw") => fraqon_config::Lang::ZhHant,
        _ => fraqon_config::Lang::Zh,
    };
    fraqon_i18n::set_lang(lang);

    let settings = Settings {
        lang,
        theme: ThemeMode::Dark,
        format: SaveFormat::Jpeg,
        quality: 78,
        default_tool: DefaultTool::Arrow,
        save_dir: Some("/Users/binsail/Pictures/Fraqon/2026-12".into()),
        magnifier: false,
        shadow: true,
        shadow_size: 28,
        shadow_color: ShadowColor::Gray,
        corner_radius: 12,
        ..Settings::default()
    };

    for dark in [false, true] {
        let mut theme = Theme::by_dark_mode(dark);
        if std::env::var("FRAQON_PROBE_MATERIAL").is_ok() {
            theme = theme.translucent(200);
        }
        for (tab_index, &tab) in PrefsTab::ALL.iter().enumerate() {
            let scale = 2.0;
            let w = (WINDOW_W * scale) as u32;
            let h = (WINDOW_H * scale) as u32;
            let mut buf = vec![0u32; (w * h) as usize];
            let hover = match tab {
                PrefsTab::General => Some(PrefsItem::Theme(1)),
                PrefsTab::Capture => Some(PrefsItem::Crosshair),
                PrefsTab::Effects => Some(PrefsItem::Corner),
                PrefsTab::Output => Some(PrefsItem::ChooseDir),
                _ => None,
            };
            let update = fraqon_overlay::prefs::UpdateInfo {
                state: match std::env::var("FRAQON_PROBE_UPDATE").as_deref() {
                    Ok("available") => fraqon_overlay::prefs::UpdateState::Available,
                    Ok("downloading") => fraqon_overlay::prefs::UpdateState::Downloading,
                    Ok("latest") => fraqon_overlay::prefs::UpdateState::Latest,
                    _ => fraqon_overlay::prefs::UpdateState::Idle,
                },
                version: "0.1.12".into(),
                progress: 62.0,
                message: String::new(),
            };
            let about = (tab == PrefsTab::About).then(|| AboutInfo {
                version: "0.1.11".into(),
                bundle_id: "app.fraqon.dev".into(),
                feed: fraqon_config::DEFAULT_UPDATE_URL.to_owned(),
                plugins_total: 2,
                plugins_enabled: 2,
            });
            prefs::render(
                &mut buf,
                w,
                h,
                &PrefsScene {
                    tab,
                    settings: &settings,
                    hover,
                    capturing: None,
                    open: std::env::var("FRAQON_PROBE_OPEN")
                        .ok()
                        .map(|_| PrefsItem::Lang(0)),
                    pointer: std::env::var("FRAQON_PROBE_POINTER").ok().and_then(|v| {
                        let mut it = v.split(',');
                        Some((it.next()?.parse().ok()?, it.next()?.parse().ok()?))
                    }),
                    theme,
                    scale,
                    plugins: &[],
                    remove_confirm: None,
                    expanded_plugin: None,
                    about: about.as_ref(),
                    update: &update,
                    notice: std::env::var("FRAQON_PROBE_NOTICE").ok().as_deref(),
                    scroll: std::env::var("FRAQON_PROBE_SCROLL")
                        .ok()
                        .and_then(|v| v.parse().ok())
                        .unwrap_or(0.0),
                },
            );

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
            let name = format!(
                "/tmp/prefs-tab{tab_index}-{:?}-{}.png",
                lang,
                if dark { "dark" } else { "light" }
            );
            std::fs::write(&name, png.as_bytes()).unwrap();
            println!("{name}");
        }
    }
}
