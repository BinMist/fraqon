//! 临时：四种标注字体的样张，用来核对映射是否真的落到绘制层。

use fraqon_core::annotate::{Shape, TextFont};
use fraqon_core::geometry::Point;
use fraqon_overlay::annotate::draw_shapes_for_export;
use fraqon_ui::theme::Theme;

fn main() {
    let (w, h) = (860, 520);
    let mut surface = skia_safe::surfaces::raster_n32_premul((w, h)).expect("surface");
    let canvas = surface.canvas();
    canvas.clear(skia_safe::Color::from_rgb(32, 33, 36));

    let mut shapes = Vec::new();
    for (i, font) in TextFont::ALL.iter().enumerate() {
        let y = 90.0 + i as f64 * 110.0;
        shapes.push(Shape::Text {
            origin: Point::new(40.0, y),
            text: format!("{}：截图文字样张 Reqon Aa 123", font.label()),
            size: 30.0,
            color: fraqon_core::annotate::DEFAULT_INK,
            font: *font,
        });
    }
    draw_shapes_for_export(canvas, &shapes, Theme::by_dark_mode(false), None);

    let image = surface.image_snapshot();
    #[allow(deprecated)]
    let png = image
        .encode_to_data(skia_safe::EncodedImageFormat::PNG)
        .expect("png");
    let out = std::env::args()
        .nth(1)
        .unwrap_or_else(|| "/tmp/text_probe.png".into());
    std::fs::write(&out, png.as_bytes()).expect("write");
    println!("已写出 {out}");
}
