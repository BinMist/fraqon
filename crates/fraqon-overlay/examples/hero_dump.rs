//! 用真实覆盖层渲染器出官网配图。
//!
//! 输入一张屏幕底图（RGBA 原始字节），按给定选区渲染出与真机完全一致的
//! 覆盖层画面：蒙版、选区白框、八个控制点、十字准星、底部工具栏。
//!
//! 用法：hero_dump <in.rgba> <w> <h> <x0> <y0> <x1> <y1> <out.rgba>

use std::io::Read;

use fraqon_overlay::{AnnotateView, Backdrop, CursorKind, OverlayRenderer, OverlayScene};
use fraqon_core::annotate::Tool;
use fraqon_ui::Theme;
use skia_safe::Rect;

fn main() {
    let args: Vec<String> = std::env::args().collect();
    if args.len() < 8 {
        eprintln!("hero_dump <in.rgba> <w> <h> <x0> <y0> <x1> <y1> <out.rgba>");
        std::process::exit(2);
    }
    let w: u32 = args[2].parse().expect("w");
    let h: u32 = args[3].parse().expect("h");
    let x0: f32 = args[4].parse().expect("x0");
    let y0: f32 = args[5].parse().expect("y0");
    let x1: f32 = args[6].parse().expect("x1");
    let y1: f32 = args[7].parse().expect("y1");

    let mut rgba = Vec::new();
    std::fs::File::open(&args[1])
        .expect("in")
        .read_to_end(&mut rgba)
        .expect("read");
    assert_eq!(rgba.len(), (w * h * 4) as usize, "底图尺寸不符");

    let backdrop = Backdrop {
        width: w,
        height: h,
        rgba: rgba.into(),
    };

    let mut renderer = OverlayRenderer::new(w, h);
    renderer.set_backdrop(Some(&backdrop));

    let mut scene = OverlayScene::sample(w, h, Theme::by_dark_mode(false));
    scene.selection = Rect::from_ltrb(x0, y0, x1, y1);
    scene.cursor = (x1 - 60.0, y1 - 40.0);
    scene.cursor_kind = CursorKind::Grab;
    scene.show_toolbar = true;
    scene.backdrop = Some(backdrop);
    scene.crosshair = false;
    scene.magnifier = None;
    // 进入标注态：工具栏按真实布局画出来（而非选区阶段的占位点）。
    scene.annotate = Some(AnnotateView {
        scale: 2.0,
        shapes: Vec::new(),
        draft: None,
        text: None,
        tool: Tool::Rect,
        can_undo: false,
        can_redo: false,
        selected: None,
        tool_keys: "123456789".to_string(),
        stroke: 4.0,
        color: [255, 59, 48, 255],
        fill: false,
        round: false,
        highlight_round: false,
        style_open: false,
    });

    let mut dst = vec![0u32; (w * h) as usize];
    renderer.draw_into(&mut dst, &scene);

    // dst 是 BGRA8888（premul），转回 RGBA 供 PIL 写 PNG。
    let mut out = Vec::with_capacity(dst.len() * 4);
    for px in dst {
        let b = (px & 0xFF) as u8;
        let g = ((px >> 8) & 0xFF) as u8;
        let r = ((px >> 16) & 0xFF) as u8;
        let a = ((px >> 24) & 0xFF) as u8;
        out.extend_from_slice(&[r, g, b, a]);
    }
    std::fs::write(&args[8], out).expect("write");
    println!("rendered {}x{} -> {}", w, h, args[8]);
}
