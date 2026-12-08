//! 菜单栏托盘：常驻图标 + 下拉菜单。
//!
//! 用 `tray-icon` + `muda` 而不是手写 `NSStatusItem`：这层没什么可自绘的，
//! 系统原生控件反而更稳（深色模式、点击区域、VoiceOver 都不用自己管）。
//! 菜单事件通过 `MenuEvent::set_event_handler` 直接投回 winit 事件循环，
//! 不走轮询——轮询在空闲时会白烧主线程。

use muda::{Menu, MenuEvent, MenuItem, PredefinedMenuItem};
use tray_icon::{Icon, TrayIcon, TrayIconBuilder};

use crate::AppEvent;

/// 托盘图标的边长（@2x 下按 22 pt 的菜单栏标准尺寸取 44）。
const GLYPH: u32 = 44;

pub(crate) fn build(
    proxy: winit::event_loop::EventLoopProxy<AppEvent>,
) -> Result<TrayIcon, String> {
    let menu = Menu::new();
    let capture = MenuItem::with_id("capture", "截图  F1", true, None);
    let reveal = MenuItem::with_id("reveal", "打开截图文件夹", true, None);
    let prefs = MenuItem::with_id("prefs", "偏好设置…  ⌘,", true, None);
    let quit = MenuItem::with_id("quit", "退出 Fraqon", true, None);
    menu.append_items(&[
        &capture,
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
            "reveal" => Some(AppEvent::Menu(crate::MenuAction::Reveal)),
            "prefs" => Some(AppEvent::Menu(crate::MenuAction::Preferences)),
            "quit" => Some(AppEvent::Menu(crate::MenuAction::Quit)),
            _ => None,
        };
        if let Some(action) = action {
            let _ = proxy.send_event(action);
        }
    })));

    TrayIconBuilder::new()
        .with_menu(Box::new(menu))
        .with_tooltip("Fraqon · 按 F1 截图")
        // 模板图：由系统按菜单栏明暗自动反色，不用准备两套图。
        .with_icon_templated(glyph_icon()?)
        .build()
        .map_err(|e| e.to_string())
}

/// 画一个「取景框」符号：四个角括号。
///
/// 菜单栏图标必须是纯黑 + alpha 的模板图，所以这里不设主题色。
fn glyph_icon() -> Result<Icon, String> {
    use skia_safe::paint::Style;
    use skia_safe::{Color, Paint, PathBuilder, Rect, surfaces};

    let size = GLYPH as i32;
    let mut surface = surfaces::raster_n32_premul((size, size)).ok_or("建不出图标画布")?;
    let canvas = surface.canvas();
    canvas.clear(Color::TRANSPARENT);

    let inset = 9.0_f32;
    let arm = 8.0_f32;
    let mut paint = Paint::default();
    paint.set_anti_alias(true);
    paint.set_color(Color::BLACK);
    paint.set_stroke_width(3.4);
    paint.set_style(Style::Stroke);

    let s = GLYPH as f32;
    let (left, top, right, bottom) = (inset, inset, s - inset, s - inset);
    let mut path = PathBuilder::new();
    // 左上
    path.move_to((left, top + arm));
    path.line_to((left, top));
    path.line_to((left + arm, top));
    // 右上
    path.move_to((right - arm, top));
    path.line_to((right, top));
    path.line_to((right, top + arm));
    // 右下
    path.move_to((right, bottom - arm));
    path.line_to((right, bottom));
    path.line_to((right - arm, bottom));
    // 左下
    path.move_to((left + arm, bottom));
    path.line_to((left, bottom));
    path.line_to((left, bottom - arm));
    let path = path.detach();
    canvas.draw_path(&path, &paint);

    // 中间一道斜线，暗示「框选」。
    let mut slash = Paint::default();
    slash.set_anti_alias(true);
    slash.set_color(Color::BLACK);
    slash.set_stroke_width(2.6);
    slash.set_style(Style::Stroke);
    let r = Rect::from_ltrb(s * 0.34, s * 0.62, s * 0.62, s * 0.34);
    canvas.draw_line((r.left, r.bottom), (r.right, r.top), &slash);

    let image = surface.image_snapshot();
    let info = skia_safe::ImageInfo::new(
        (GLYPH as i32, GLYPH as i32),
        skia_safe::ColorType::RGBA8888,
        skia_safe::AlphaType::Unpremul,
        None,
    );
    let mut rgba = vec![0u8; (GLYPH * GLYPH * 4) as usize];
    let ok = image.read_pixels(
        &info,
        &mut rgba,
        GLYPH as usize * 4,
        (0, 0),
        skia_safe::image::CachingHint::Allow,
    );
    if !ok {
        return Err("读不出图标像素".into());
    }

    Icon::from_rgba(rgba, GLYPH, GLYPH).map_err(|e| e.to_string())
}
