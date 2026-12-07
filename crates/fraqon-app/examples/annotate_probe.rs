//! 标注合成耗时探针：量化「点完成 → 带标注成品」里 compose_export 那一步。
//!
//! 关注的不是 PNG 编码（那段在 `encode_probe` 里量过），而是「把帧搬进新 surface
//! + 重画标注 + 读回像素」的总成本——它直接决定提交时的体感延迟。

use std::sync::Arc;
use std::time::Instant;

use fraqon_capture::Frame;
use fraqon_core::annotate::Shape;
use fraqon_core::geometry::{Point, Rect, Size};
use fraqon_ui::theme::Theme;

fn frame(w: i32, h: i32, scale: f64) -> Frame {
    let mut rgba = vec![0u8; (w * h * 4) as usize];
    for y in 0..h {
        for x in 0..w {
            let i = ((y * w + x) * 4) as usize;
            rgba[i] = ((x / 3 + y / 5) % 256) as u8;
            rgba[i + 1] = ((y / 2) % 256) as u8;
            rgba[i + 2] = ((x ^ y) % 256) as u8;
            rgba[i + 3] = 255;
        }
    }
    Frame {
        size: Size::new(w as f64, h as f64),
        scale,
        rgba: Arc::from(rgba.into_boxed_slice()),
    }
}

fn shapes() -> Vec<Shape> {
    vec![
        Shape::Rect {
            rect: Rect::new(40.0, 30.0, 400.0, 240.0),
            stroke: 3.0,
        },
        Shape::Arrow {
            from: Point::new(60.0, 300.0),
            to: Point::new(420.0, 360.0),
            stroke: 3.0,
        },
        Shape::Text {
            origin: Point::new(80.0, 400.0),
            text: "Fraqon 标注".into(),
            size: 14.0,
        },
    ]
}

fn main() {
    // 1200×800 @2x 是常见的中等选区；1600×1200 用于看面积放大的影响。
    for (w, h) in [(1200i32, 800i32), (1600, 1200), (3024, 1964)] {
        let f = frame(w, h, 2.0);
        let s = shapes();
        let mut samples = Vec::new();
        for _ in 0..7 {
            let t = Instant::now();
            let out = fraqon_overlay::annotate::compose_export(&f, &s, 2.0, Theme::by_dark_mode(true));
            samples.push(t.elapsed());
            assert!(out.is_some(), "compose 不应失败");
        }
        samples.sort();
        println!(
            "{w}×{h}: 中位 {:.2} ms，最好 {:.2} ms，最差 {:.2} ms",
            samples[3].as_secs_f64() * 1e3,
            samples[0].as_secs_f64() * 1e3,
            samples[6].as_secs_f64() * 1e3
        );
    }
}
