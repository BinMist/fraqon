//! 录屏后处理面板：预览一帧、拖拽选裁剪范围、挑压缩档，然后交给
//! `fraqon-video` 重新导出。
//!
//! 只画不建窗，窗口与事件在 app 层（`panels.rs`）。和贴图库、文字窗一样，
//! 面板内部先把几何算成逻辑点，再统一 `canvas.scale(scale)`。

use skia_safe::{Canvas, Image, ImageInfo, Paint, Rect, RRect};

use fraqon_ui::{Color, Theme};

use crate::annotate::ui_font;

pub const PANEL_W: f32 = 720.0;
pub const PANEL_H: f32 = 540.0;

const PAD: f32 = 24.0;
const PREVIEW_TOP: f32 = 20.0;
const TOOLBAR_H: f32 = 48.0;
/// 裁剪框最小边长（视频像素）：比这更小的框在预览上根本拖不准。
pub const MIN_CROP: f32 = 24.0;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Hit {
    /// 画面区域：按下开始拉裁剪框。
    Preview,
    Save,
    Skip,
    Quality(usize),
}

#[derive(Debug)]
pub struct Layout {
    pub preview: Rect,
    pub toolbar: Rect,
    pub skip: Rect,
    pub save: Rect,
    pub qualities: [Rect; 3],
    /// 压缩档位文字（原画 / 均衡 / 最小）。
    pub labels: [&'static str; 3],
}

pub fn labels() -> [&'static str; 3] {
    use fraqon_i18n::{t, Key};
    [t(Key::RecHigh), t(Key::RecMedium), t(Key::RecLow)]
}

pub fn layout(width: f32, height: f32) -> Layout {
    let preview = Rect::from_xywh(
        PAD,
        PREVIEW_TOP,
        (width - PAD * 2.0).max(40.0),
        (height - PREVIEW_TOP - TOOLBAR_H - 16.0).max(40.0),
    );
    let toolbar_top = height - TOOLBAR_H;
    let toolbar = Rect::from_xywh(PAD, toolbar_top, width - PAD * 2.0, TOOLBAR_H - 12.0);
    let save = Rect::from_xywh(toolbar.right() - 84.0, toolbar_top + 4.0, 84.0, 32.0);
    let skip = Rect::from_xywh(save.left() - 8.0 - 104.0, toolbar_top + 4.0, 104.0, 32.0);
    let seg_w = 60.0;
    let seg_left = PAD + 44.0;
    let seg = Rect::from_xywh(
        seg_left,
        toolbar_top + 6.0,
        seg_w * 3.0,
        28.0,
    );
    let qualities = [
        Rect::from_xywh(seg.left(), seg.top(), seg_w, seg.height()),
        Rect::from_xywh(seg.left() + seg_w, seg.top(), seg_w, seg.height()),
        Rect::from_xywh(seg.left() + seg_w * 2.0, seg.top(), seg_w, seg.height()),
    ];
    Layout {
        preview,
        toolbar,
        skip,
        save,
        qualities,
        labels: labels(),
    }
}

/// 视频画面按比例放进预览区的矩形。
pub fn image_rect(layout: &Layout, video: (f32, f32)) -> Rect {
    let (vw, vh) = video;
    if vw < 1.0 || vh < 1.0 {
        return layout.preview;
    }
    let fit = (layout.preview.width() / vw).min(layout.preview.height() / vh);
    let w = vw * fit;
    let h = vh * fit;
    Rect::from_xywh(
        layout.preview.left() + (layout.preview.width() - w) / 2.0,
        layout.preview.top() + (layout.preview.height() - h) / 2.0,
        w,
        h,
    )
}

/// 预览坐标 → 视频像素坐标（夹在画面内）。
pub fn to_video(layout: &Layout, video: (f32, f32), x: f32, y: f32) -> (f32, f32) {
    let img = image_rect(layout, video);
    let s = if img.width() > 0.0 {
        video.0 / img.width()
    } else {
        1.0
    };
    (
        ((x - img.left()) * s).clamp(0.0, video.0),
        ((y - img.top()) * s).clamp(0.0, video.1),
    )
}

/// 视频像素坐标 → 预览坐标。
pub fn to_screen(layout: &Layout, video: (f32, f32), crop: Rect) -> Rect {
    let img = image_rect(layout, video);
    let s = if video.0 > 0.0 {
        img.width() / video.0
    } else {
        1.0
    };
    Rect::from_xywh(
        img.left() + crop.left() * s,
        img.top() + crop.top() * s,
        crop.width() * s,
        crop.height() * s,
    )
}

pub fn hit(layout: &Layout, x: f32, y: f32) -> Option<Hit> {
    let p = (x, y);
    for (index, rect) in layout.qualities.iter().enumerate() {
        if inside(*rect, p) {
            return Some(Hit::Quality(index));
        }
    }
    if inside(layout.save, p) {
        return Some(Hit::Save);
    }
    if inside(layout.skip, p) {
        return Some(Hit::Skip);
    }
    if inside(layout.preview, p) {
        return Some(Hit::Preview);
    }
    None
}

#[derive(Debug)]
pub struct Scene<'a> {
    pub image: &'a Image,
    pub video: (f32, f32),
    /// 裁剪范围（视频像素坐标）。
    pub crop: Rect,
    pub quality: usize,
    pub hover: Option<Hit>,
    pub theme: Theme,
    pub scale: f32,
}

pub fn render(dst: &mut [u32], width: u32, height: u32, scene: &Scene) {
    let w = width as usize;
    let h = height as usize;
    debug_assert_eq!(dst.len(), w * h);
    if w == 0 || h == 0 || dst.len() < w * h {
        return;
    }
    let info = ImageInfo::new(
        (width as i32, height as i32),
        skia_safe::ColorType::BGRA8888,
        skia_safe::AlphaType::Premul,
        None,
    );
    // SAFETY: u32 视图无填充、对齐足够，长度固定。
    let bytes =
        unsafe { std::slice::from_raw_parts_mut(dst.as_mut_ptr().cast::<u8>(), dst.len() * 4) };
    let Some(mut surface) = skia_safe::surfaces::wrap_pixels(&info, bytes, w * 4, None) else {
        return;
    };

    let canvas = surface.canvas();
    canvas.scale((scene.scale, scene.scale));
    let lw = width as f32 / scene.scale;
    let lh = height as f32 / scene.scale;
    fill(canvas, Rect::from_wh(lw, lh), scene.theme.background);

    let layout = layout(lw, lh);
    // 预览底座：浅一档的圆角块，画面不贴窗口边。
    fill_round(canvas, layout.preview, 8.0, scene.theme.surface);

    let img = image_rect(&layout, scene.video);
    canvas.draw_image_rect_with_sampling_options(
        scene.image,
        None,
        img,
        skia_safe::SamplingOptions::from(skia_safe::FilterMode::Linear),
        &Paint::default(),
    );

    // 裁剪框外压暗：四块矩形拼一圈，比整图蒙版再挖洞简单，也不会有边缘半透明。
    let crop = to_screen(&layout, scene.video, scene.crop);
    let shade = Color::rgba(0, 0, 0, 110);
    for rect in [
        Rect::from_ltrb(img.left(), img.top(), img.right(), crop.top()),
        Rect::from_ltrb(img.left(), crop.bottom(), img.right(), img.bottom()),
        Rect::from_ltrb(img.left(), crop.top(), crop.left(), crop.bottom()),
        Rect::from_ltrb(crop.right(), crop.top(), img.right(), crop.bottom()),
    ] {
        if rect.width() > 0.0 && rect.height() > 0.0 {
            fill(canvas, rect, shade);
        }
    }
    // 裁剪框：accent 1.5 pt；四角给小白点做把手，提示这里能拖。
    stroke_round(canvas, crop, 0.0, scene.theme.accent, 1.5);
    for (x, y) in [
        (crop.left(), crop.top()),
        (crop.right(), crop.top()),
        (crop.left(), crop.bottom()),
        (crop.right(), crop.bottom()),
    ] {
        let mut paint = Paint::default();
        paint.set_anti_alias(true);
        paint.set_color(skia_color(scene.theme.accent));
        canvas.draw_circle((x, y), 3.5, &paint);
    }

    // 工具栏：「压缩」标签 + 三档分段。
    let cy = layout.toolbar.top() + 22.0;
    text_at(
        canvas,
        fraqon_i18n::t(fraqon_i18n::Key::RecCompress),
        PAD,
        cy + 4.5,
        12.5,
        scene.theme.text_secondary,
    );
    let segs = layout.qualities;
    fill_round(
        canvas,
        Rect::from_ltrb(segs[0].left(), segs[0].top(), segs[2].right(), segs[0].bottom()),
        6.0,
        scene.theme.surface,
    );
    for (index, rect) in segs.iter().enumerate() {
        let active = scene.quality == index;
        if active {
            fill_round(canvas, *rect, 6.0, scene.theme.accent);
        } else if scene.hover == Some(Hit::Quality(index)) {
            fill_round(canvas, *rect, 6.0, scene.theme.surface_raised);
        }
        let color = if active {
            scene.theme.on_accent
        } else {
            scene.theme.text_primary
        };
        let label = layout.labels[index];
        let tw = ui_font(12.0, false).measure_str(label, None).0;
        text_at(
            canvas,
            label,
            rect.left() + (rect.width() - tw) / 2.0,
            rect.top() + rect.height() / 2.0 + 4.0,
            12.0,
            color,
        );
    }

    // 跳过：描边按钮；保存：实心 accent。
    let skip_hover = scene.hover == Some(Hit::Skip);
    stroke_round(
        canvas,
        layout.skip,
        6.0,
        if skip_hover {
            scene.theme.accent
        } else {
            scene.theme.border
        },
        1.0,
    );
    let skip_label = fraqon_i18n::t(fraqon_i18n::Key::RecSkip);
    let tw = ui_font(12.5, false).measure_str(skip_label, None).0;
    text_at(
        canvas,
        skip_label,
        layout.skip.left() + (layout.skip.width() - tw) / 2.0,
        layout.skip.top() + layout.skip.height() / 2.0 + 4.5,
        12.5,
        scene.theme.text_primary,
    );
    let save_on = scene.hover == Some(Hit::Save);
    fill_round(
        canvas,
        layout.save,
        6.0,
        if save_on {
            with_alpha(scene.theme.accent, 225)
        } else {
            scene.theme.accent
        },
    );
    let save_label = fraqon_i18n::t(fraqon_i18n::Key::RecSave);
    let tw = ui_font(12.5, false).measure_str(save_label, None).0;
    text_at(
        canvas,
        save_label,
        layout.save.left() + (layout.save.width() - tw) / 2.0,
        layout.save.top() + layout.save.height() / 2.0 + 4.5,
        12.5,
        scene.theme.on_accent,
    );

    let hint = fraqon_i18n::t(fraqon_i18n::Key::RecHint);
    let tw = ui_font(11.0, false).measure_str(hint, None).0;
    text_at(
        canvas,
        hint,
        (lw - tw) / 2.0,
        lh - 8.0,
        11.0,
        scene.theme.text_secondary,
    );
}

fn inside(rect: Rect, p: (f32, f32)) -> bool {
    p.0 >= rect.left() && p.0 <= rect.right() && p.1 >= rect.top() && p.1 <= rect.bottom()
}

fn fill(canvas: &Canvas, rect: Rect, color: Color) {
    let mut paint = Paint::default();
    paint.set_anti_alias(true);
    paint.set_color(skia_color(color));
    canvas.draw_rect(rect, &paint);
}

fn fill_round(canvas: &Canvas, rect: Rect, radius: f32, color: Color) {
    let mut paint = Paint::default();
    paint.set_anti_alias(true);
    paint.set_color(skia_color(color));
    canvas.draw_rrect(rrect(rect, radius), &paint);
}

fn stroke_round(canvas: &Canvas, rect: Rect, radius: f32, color: Color, width: f32) {
    let mut paint = Paint::default();
    paint.set_anti_alias(true);
    paint.set_style(skia_safe::PaintStyle::Stroke);
    paint.set_stroke_width(width);
    paint.set_color(skia_color(color));
    canvas.draw_rrect(rrect(rect, radius), &paint);
}

fn rrect(rect: Rect, radius: f32) -> RRect {
    RRect::new_rect_radii(
        rect,
        &[
            skia_safe::Point::new(radius, radius),
            skia_safe::Point::new(radius, radius),
            skia_safe::Point::new(radius, radius),
            skia_safe::Point::new(radius, radius),
        ],
    )
}

fn text_at(canvas: &Canvas, value: &str, x: f32, baseline: f32, size: f32, color: Color) {
    let font = ui_font(size, false);
    let mut paint = Paint::default();
    paint.set_anti_alias(true);
    paint.set_color(skia_color(color));
    canvas.draw_str(value, (x, baseline), &font, &paint);
}

fn with_alpha(color: Color, alpha: u8) -> Color {
    color.with_alpha(alpha)
}

fn skia_color(c: Color) -> skia_safe::Color {
    skia_safe::Color::from_argb(c.a, c.r, c.g, c.b)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn image_keeps_aspect() {
        let layout = layout(PANEL_W, PANEL_H);
        let img = image_rect(&layout, (3024.0, 1964.0));
        let ratio = img.width() / img.height();
        assert!((ratio - 3024.0 / 1964.0).abs() < 0.01);
        assert!(img.width() <= layout.preview.width() + 0.01);
        assert!(img.height() <= layout.preview.height() + 0.01);
    }

    #[test]
    fn pointer_round_trip() {
        let layout = layout(PANEL_W, PANEL_H);
        let video = (1200.0, 800.0);
        let img = image_rect(&layout, video);
        let (vx, vy) = to_video(&layout, video, img.left() + img.width() / 2.0, img.top() + img.height() / 2.0);
        assert!((vx - 600.0).abs() < 2.0);
        assert!((vy - 400.0).abs() < 2.0);
        let crop = Rect::from_xywh(100.0, 100.0, 400.0, 300.0);
        let screen = to_screen(&layout, video, crop);
        let (bx, by) = to_video(&layout, video, screen.left(), screen.top());
        assert!((bx - 100.0).abs() < 2.0);
        assert!((by - 100.0).abs() < 2.0);
    }

    #[test]
    fn buttons_inside_panel() {
        let layout = layout(PANEL_W, PANEL_H);
        assert!(layout.save.right() < PANEL_W);
        assert!(layout.save.bottom() <= PANEL_H);
        assert!(layout.preview.bottom() < layout.toolbar.top());
    }
}
