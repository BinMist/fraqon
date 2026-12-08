//! 菜单栏托盘：常驻图标 + 下拉菜单。
//!
//! 用 `tray-icon` + `muda` 而不是手写 `NSStatusItem`：这层没什么可自绘的，
//! 系统原生控件反而更稳（深色模式、点击区域、VoiceOver 都不用自己管）。
//! 菜单事件通过 `MenuEvent::set_event_handler` 直接投回 winit 事件循环，
//! 不走轮询——轮询在空闲时会白烧主线程。

use muda::{Menu, MenuEvent, MenuItem, PredefinedMenuItem};
use tray_icon::{Icon, TrayIcon, TrayIconBuilder};

use crate::AppEvent;

/// 返回托盘图标和「预设区域」那条菜单：改了尺寸要回写标题，得留个句柄。
pub(crate) fn build(
    proxy: winit::event_loop::EventLoopProxy<AppEvent>,
    preset: (u16, u16),
) -> Result<(TrayIcon, MenuItem), String> {
    let menu = Menu::new();
    let capture = MenuItem::with_id("capture", "截图  F1", true, None);
    let window = MenuItem::with_id("window", "截取光标下的窗口", true, None);
    let (pw, ph) = preset;
    let preset = MenuItem::with_id("preset", format!("预设区域 {pw} × {ph}"), true, None);
    let last = MenuItem::with_id("last", "重复上次区域", true, None);
    let long = MenuItem::with_id("long", "滚动长截图", true, None);
    let multi = MenuItem::with_id("multi", "多窗口截图", true, None);
    let reveal = MenuItem::with_id("reveal", "打开截图文件夹", true, None);
    let prefs = MenuItem::with_id("prefs", "偏好设置…  ⌘,", true, None);
    let quit = MenuItem::with_id("quit", "退出 Fraqon", true, None);
    menu.append_items(&[
        &capture,
        &window,
        &preset,
        &last,
        &long,
        &multi,
        &reveal,
        &PredefinedMenuItem::separator(),
        &prefs,
        &PredefinedMenuItem::separator(),
        &quit,
    ])
    .map_err(|e| e.to_string())?;

    // 一次性挂上全局处理器：muda 的菜单事件在 AppKit 的 action 里产生，
    // 这里只做投递，真正的处理在事件循环里。
    MenuEvent::set_event_handler(Some(std::sync::Arc::new(move |event: MenuEvent| {
        let action = match event.id().0.as_str() {
            "capture" => Some(AppEvent::Menu(crate::MenuAction::Capture)),
            "window" => Some(AppEvent::Menu(crate::MenuAction::CaptureWindow)),
            "preset" => Some(AppEvent::Menu(crate::MenuAction::CapturePreset)),
            "last" => Some(AppEvent::Menu(crate::MenuAction::CaptureLast)),
            "long" => Some(AppEvent::Menu(crate::MenuAction::CaptureLong)),
            "multi" => Some(AppEvent::Menu(crate::MenuAction::CaptureMulti)),
            "reveal" => Some(AppEvent::Menu(crate::MenuAction::Reveal)),
            "prefs" => Some(AppEvent::Menu(crate::MenuAction::Preferences)),
            "quit" => Some(AppEvent::Menu(crate::MenuAction::Quit)),
            _ => None,
        };
        if let Some(action) = action {
            let _ = proxy.send_event(action);
        }
    })));

    let icon = TrayIconBuilder::new()
        .with_menu(Box::new(menu))
        .with_tooltip("Fraqon · 按 F1 截图")
        // 模板图：由系统按菜单栏明暗自动反色，不用准备两套图。
        .with_icon_templated(glyph_icon()?)
        .build()
        .map_err(|e| e.to_string())?;
    Ok((icon, preset))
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
