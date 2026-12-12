//! 临时：文字标注样张（已提交 / 编辑中 / 多种字号）。

use fraqon_core::annotate::{Shape, TextDraft, Tool};
use fraqon_core::geometry::Point;
use fraqon_overlay::annotate::{AnnotateView, draw_annotations};
use fraqon_ui::theme::Theme;

fn main() {
    let (w, h) = (760, 420);
    let mut surface = skia_safe::surfaces::raster_n32_premul((w, h)).expect("surface");
    let canvas = surface.canvas();
    canvas.clear(skia_safe::Color::WHITE);

    let shapes = vec![
        Shape::Text {
            origin: Point::new(40.0, 70.0),
            text: "12pt 小字".into(),
            size: 12.0,
            color: fraqon_core::annotate::DEFAULT_INK,
        },
        Shape::Text {
            origin: Point::new(40.0, 140.0),
            text: "Fraqon 默认 14pt".into(),
            size: 14.0,
            color: fraqon_core::annotate::DEFAULT_INK,
        },
        Shape::Text {
            origin: Point::new(40.0, 240.0),
            text: "28pt 大字".into(),
            size: 28.0,
            color: fraqon_core::annotate::DEFAULT_INK,
        },
    ];
    let view = AnnotateView {
        scale: 1.0,
        shapes: shapes.clone(),
        draft: None,
        text: Some(TextDraft {
            origin: Point::new(40.0, 330.0),
            text: "编辑中：光标在末尾".into(),
            preedit: "shur".into(),
            size: 18.0,
            edit: None,
            limit: 600.0,
            color: fraqon_core::annotate::DEFAULT_INK,
            step: None,
        }),
        tool: Tool::Text,
        can_undo: true,
        can_redo: false,
        selected: None,
        tool_keys: fraqon_config::DEFAULT_TOOL_KEYS.to_owned(),
        stroke: 14.0,
        color: fraqon_core::annotate::DEFAULT_INK,
        fill: false,
        round: false,
        highlight_round: false,
        style_open: false,
    };
    draw_annotations(
        canvas,
        skia_safe::Rect::from_xywh(0.0, 0.0, w as f32, h as f32),
        &view,
        Theme::by_dark_mode(false),
        None,
    );

    let image = surface.image_snapshot();
    #[allow(deprecated)]
    let png = image
        .encode_to_data(skia_safe::EncodedImageFormat::PNG)
        .expect("png");
    std::fs::write("/tmp/text_probe.png", png.as_bytes()).expect("write");
    println!("已写出 /tmp/text_probe.png");
}
