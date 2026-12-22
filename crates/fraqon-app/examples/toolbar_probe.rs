//! 工具栏离屏样张：不用真机截图就能看图标、悬停高亮与提示卡。
//!
//! 用法：`cargo run --release -p fraqon-app --example toolbar_probe`

use fraqon_core::annotate::Tool;

use fraqon_overlay::annotate::{AnnotateView, ToolbarButton, draw_toolbar};
use fraqon_ui::theme::Theme;

fn dump(dark: bool, hover: Option<ToolbarButton>, can_redo: bool, path: &str) {
    let w = 1300i32;
    let h = 260i32;
    let mut surface = skia_safe::surfaces::raster_n32_premul((w, h)).expect("surface");
    let canvas = surface.canvas();
    canvas.clear(skia_safe::Color::from_argb(255, 236, 236, 238));
    let view = AnnotateView {
        scale: 2.0,
        shapes: Vec::new(),
        draft: None,
        text: None,
        tool: Tool::Rect,
        can_undo: true,
        can_redo,
        selected: None,
        tool_keys: fraqon_config::DEFAULT_TOOL_KEYS.to_owned(),
        stroke: fraqon_core::annotate::INK_STROKE,
        color: fraqon_core::annotate::DEFAULT_INK,
        fill: false,
        round: false,
        highlight_round: false,
        style_open: true,
    };
    // 选区只用来定位工具条：宽 620、底边 200，工具条会贴在它下方。
    draw_toolbar(
        canvas,
        w as f32,
        h as f32,
        skia_safe::Rect::from_xywh(60.0, 60.0, 1180.0, 160.0),
        Theme::by_dark_mode(dark),
        &view,
        hover,
    );
    let image = surface.image_snapshot();
    #[allow(deprecated)]
    let png = image
        .encode_to_data(skia_safe::EncodedImageFormat::PNG)
        .expect("png");
    std::fs::write(path, png.as_bytes()).expect("write");
    println!("已写出 {path}");
}

fn main() {
    dump(
        false,
        Some(ToolbarButton::Pin),
        true,
        "/tmp/toolbar_probe_light.png",
    );
    dump(true, None, false, "/tmp/toolbar_probe_dark.png");
}
