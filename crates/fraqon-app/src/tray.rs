//! 菜单栏托盘：常驻图标；点击后弹自己画的下拉面板（见 `menu.rs`）。
//!
//! 图标仍用 `tray-icon` 挂 `NSStatusItem`：位置、点击区域、模板反色这些
//! 交给系统最稳。菜单本身不交给 `muda`——原生 NSMenu 的行高、分隔线、
//! 快捷键对齐全改不了，和参考视觉差得远，所以只留图标、面板自绘。

use tray_icon::{Icon, TrayIcon, TrayIconBuilder};

use crate::AppEvent;

/// 建托盘图标，并把「点图标」投回事件循环。面板内容在外面按需现拼。
pub(crate) fn build(
    proxy: winit::event_loop::EventLoopProxy<AppEvent>,
    area_hotkey: &str,
) -> Result<TrayIcon, String> {
    // 点图标就开面板。左键右键都算：系统菜单已经拆掉，右键没有别的含义。
    tray_icon::TrayIconEvent::set_event_handler(Some(move |event: tray_icon::TrayIconEvent| {
        match event {
            tray_icon::TrayIconEvent::Click {
                rect,
                button_state: tray_icon::MouseButtonState::Up,
                ..
            } => {
                let _ = proxy.send_event(AppEvent::TrayClick(rect));
            }
            // 鼠标移进 / 移出图标：晾衣绳只在这段时间里垂下来。
            tray_icon::TrayIconEvent::Enter { rect, .. } => {
                let _ = proxy.send_event(AppEvent::TrayHover(true, rect));
            }
            tray_icon::TrayIconEvent::Leave { rect, .. } => {
                let _ = proxy.send_event(AppEvent::TrayHover(false, rect));
            }
            _ => {}
        }
    }));

    let icon = TrayIconBuilder::new()
        .with_tooltip(format!("Fraqon · 按 {area_hotkey} 截图"))
        // 模板图：由系统按菜单栏明暗自动反色，不用准备两套图。
        .with_icon_templated(glyph_icon()?)
        .build()
        .map_err(|e| e.to_string())?;
    Ok(icon)
}

/// 菜单栏图标直接用品牌单色 logo（07 号变体，纯黑 + alpha 的模板图）。
///
/// 模板图由系统按菜单栏明暗自动反色，深浅两套主题都不用另准备。
/// 资产是 **2x 位图**（32 × 28 px，图形本体 28 × 24 px），按 2 像素/点声明，
/// 落地尺寸约 16 × 14 pt，和系统自带的菜单栏图标同重。
fn glyph_icon() -> Result<Icon, String> {
    const PNG: &[u8] = include_bytes!("../../../assets/tray-template@2x.png");
    let data = skia_safe::Data::new_copy(PNG);
    let image = skia_safe::Image::from_encoded(data).ok_or("托盘图标解不开")?;
    let (w, h) = (image.width(), image.height());
    let info = skia_safe::ImageInfo::new(
        (w, h),
        skia_safe::ColorType::RGBA8888,
        skia_safe::AlphaType::Unpremul,
        None,
    );
    let mut rgba = vec![0u8; (w * h * 4) as usize];
    if !image.read_pixels(
        &info,
        &mut rgba,
        w as usize * 4,
        (0, 0),
        skia_safe::image::CachingHint::Allow,
    ) {
        return Err("托盘图标读不出像素".into());
    }
    // 这张图是 2x 位图：按 2 像素/点声明，AppKit 才会 1:1 贴到 Retina
    // 物理像素上。按 1x 声明的话系统会把它整数放大两倍，笔画全糊。
    Icon::from_rgba_with_scale(rgba, w as u32, h as u32, 2.0).map_err(|e| e.to_string())
}
