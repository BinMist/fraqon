//! 文字结果窗：把 OCR / 翻译出来的文本铺成可读的一段，带滚动和操作按钮。
//!
//! 只做「看和抄」：文本不可编辑，`拷贝` 一键进剪贴板。
//!
//! 视觉参考桌面 OCR 工具：大窗口、顶部「识别结果」标题、圆角文本区，
//! 左侧模式开关、右侧纵向操作按钮。

use skia_safe::{AlphaType, Canvas, ClipOp, ColorType, ImageInfo, Paint, RRect, Rect};

use fraqon_ui::Color;

use crate::annotate::ui_font;

// 尺寸与 iShot Pro 的 OCR 窗口对齐：总窗 750×550，标题栏 28，
// 内容区 750×522。下面所有坐标都是内容区坐标。
const PAD: f32 = 28.0;
const LABEL_TOP: f32 = 17.0;
const TEXT_TOP: f32 = 35.0;
const FOOTER_H: f32 = 107.0;
const TEXT_BOX_BOTTOM_GAP: f32 = 21.0;
// iShot 的控件实测：按钮 120×27、复选框 14×14，按钮纵向只隔 2。
const BTN_H: f32 = 27.0;
const BTN_W: f32 = 120.0;
const BTN_GAP: f32 = 2.0;
const CHECK_W: f32 = 150.0;
const CHECK_COL_GAP: f32 = 8.0;
const CHECK_H: f32 = 20.0;
const CHECK_SIZE: f32 = 14.0;
const CHECK_ROW_GAP: f32 = 31.0;
const TEXT_INSET_X: f32 = 16.0;
const TEXT_INSET_TOP: f32 = 18.0;
const TEXT_INSET_BOTTOM: f32 = 12.0;
const TEXT_FONT: f32 = 13.0;
const LINE_H: f32 = 22.0;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Button {
    CopyAll,
    /// 拷贝并关闭窗口。
    CopyExit,
    /// 固定区域模式：按上一次区域立刻再识别一次。
    Redo,
    ToggleContinuous,
    ToggleFixed,
    Close,
}

#[derive(Debug)]
pub struct Scene<'a> {
    pub body: &'a str,
    pub scroll: f32,
    pub hover: Option<Button>,
    pub theme: fraqon_ui::Theme,
    pub scale: f32,
    /// 连续识别：下次 OCR 结果合并进当前文本。
    pub continuous: bool,
    /// 固定区域：保留上次识别区域，可一键重识别。
    pub fixed: bool,
}

#[derive(Debug)]
pub struct Layout {
    /// 折好行的文本。
    pub lines: Vec<String>,
    pub label: Rect,
    pub text_box: Rect,
    pub text_area: Rect,
    pub copy: Rect,
    pub copy_exit: Rect,
    pub redo: Rect,
    pub continuous: Rect,
    pub fixed: Rect,
    pub close: Rect,
    pub line_h: f32,
    pub max_scroll: f32,
}

/// 按窗口宽度硬折行：中英混排不做断词，先把每个字符量一遍宽度。
pub fn layout(width: f32, height: f32, body: &str) -> Layout {
    let font = ui_font(TEXT_FONT, false);
    let text_box = Rect::from_ltrb(
        PAD,
        TEXT_TOP,
        width - PAD,
        height - FOOTER_H - TEXT_BOX_BOTTOM_GAP,
    );
    // 右侧给滚动条留 10pt，滚动条贴文本框内沿；上下留出内边距。
    let text_area = Rect::from_ltrb(
        text_box.left() + TEXT_INSET_X,
        text_box.top() + TEXT_INSET_TOP,
        text_box.right() - 10.0,
        text_box.bottom() - TEXT_INSET_BOTTOM,
    );
    let text_w = text_area.width();
    let mut lines = Vec::new();
    for para in body.split('\n') {
        if para.is_empty() {
            lines.push(String::new());
            continue;
        }
        let mut line = String::new();
        let mut used = 0.0;
        for ch in para.chars() {
            let w = font.measure_str(ch.to_string(), None).0;
            if used + w > text_w && !line.is_empty() {
                lines.push(std::mem::take(&mut line));
                used = 0.0;
            }
            line.push(ch);
            used += w;
        }
        if !line.is_empty() {
            lines.push(line);
        }
    }

    let content = lines.len() as f32 * LINE_H + 8.0;
    let max_scroll = (content - text_area.height()).max(0.0);

    let footer_top = height - FOOTER_H;
    let bx = width - PAD - BTN_W;
    let by = footer_top + 4.0;
    Layout {
        lines,
        label: Rect::from_ltrb(PAD, LABEL_TOP, width - PAD, LABEL_TOP + 18.0),
        text_box,
        text_area,
        copy: Rect::from_xywh(bx, by, BTN_W, BTN_H),
        copy_exit: Rect::from_xywh(bx, by + BTN_H + BTN_GAP, BTN_W, BTN_H),
        close: Rect::from_xywh(bx, by + (BTN_H + BTN_GAP) * 2.0, BTN_W, BTN_H),
        // 固定区域时，“重新识别”落在左列第三行，和右侧第三个按钮同高。
        redo: Rect::from_xywh(
            PAD,
            footer_top + CHECK_H * 2.0 + CHECK_ROW_GAP * 2.0 + 2.0,
            BTN_W,
            BTN_H,
        ),
        continuous: Rect::from_xywh(PAD, footer_top, CHECK_W, CHECK_H),
        fixed: Rect::from_xywh(
            PAD + CHECK_W + CHECK_COL_GAP,
            footer_top + CHECK_H + CHECK_ROW_GAP,
            CHECK_W,
            CHECK_H,
        ),
        line_h: LINE_H,
        max_scroll,
    }
}

pub fn hit(layout: &Layout, x: f32, y: f32, fixed: bool) -> Option<Button> {
    let inside = |r: Rect| x >= r.left() && x <= r.right() && y >= r.top() && y <= r.bottom();
    if inside(layout.copy) {
        Some(Button::CopyAll)
    } else if inside(layout.copy_exit) {
        Some(Button::CopyExit)
    } else if fixed && inside(layout.redo) {
        Some(Button::Redo)
    } else if inside(layout.continuous) {
        Some(Button::ToggleContinuous)
    } else if inside(layout.fixed) {
        Some(Button::ToggleFixed)
    } else if inside(layout.close) {
        Some(Button::Close)
    } else {
        None
    }
}

pub fn render(dst: &mut [u32], width: u32, height: u32, scene: &Scene) {
    let w = width as usize;
    let h = height as usize;
    if w == 0 || h == 0 || dst.len() < w * h {
        return;
    }
    let info = ImageInfo::new(
        (width as i32, height as i32),
        ColorType::BGRA8888,
        AlphaType::Premul,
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

    let layout = self::layout(lw, lh, scene.body);

    // 顶部说明文字：iShot 这里是 13pt 常规字重。
    let label_font = ui_font(13.0, false);
    let mut ink = Paint::default();
    ink.set_anti_alias(true);
    ink.set_color(skia_color(scene.theme.text_primary));
    canvas.draw_str(
        "识别结果:",
        (layout.label.left(), layout.label.top() + 14.0),
        &label_font,
        &ink,
    );

    // 文本区：圆角边框 + 很轻的底色，和窗口背景拉开一层。
    rounded_outline(
        canvas,
        layout.text_box,
        6.0,
        with_alpha(scene.theme.surface, 70),
        with_alpha(scene.theme.border, 120),
    );

    // 正文：裁剪到文本区，按滚动偏移逐行画。
    canvas.save();
    canvas.clip_rect(layout.text_area, ClipOp::Intersect, true);
    let font = ui_font(TEXT_FONT, false);
    let mut paint = Paint::default();
    paint.set_anti_alias(true);
    paint.set_color(skia_color(scene.theme.text_primary));
    for (i, line) in layout.lines.iter().enumerate() {
        let y = layout.text_area.top() + 14.0 + i as f32 * layout.line_h - scene.scroll;
        if y < layout.text_area.top() - layout.line_h
            || y > layout.text_area.bottom() + layout.line_h
        {
            continue;
        }
        canvas.draw_str(line, (layout.text_area.left(), y), &font, &paint);
    }
    canvas.restore();

    if layout.max_scroll > 0.0 {
        let frac = (scene.scroll / layout.max_scroll).clamp(0.0, 1.0);
        // 贴住文本框内沿：只留 1pt 描边距离，不再缩在正文内边距里。
        let track = Rect::from_ltrb(
            layout.text_box.right() - 4.5,
            layout.text_box.top() + 5.0,
            layout.text_box.right() - 0.5,
            layout.text_box.bottom() - 5.0,
        );
        fill(canvas, track, with_alpha(scene.theme.border, 40));
        let thumb_h = (track.height()
            * (layout.text_area.height() / (layout.lines.len() as f32 * layout.line_h)).min(1.0))
        .max(24.0);
        let top = track.top() + (track.height() - thumb_h) * frac;
        fill(
            canvas,
            Rect::from_xywh(track.left(), top, track.width(), thumb_h),
            with_alpha(scene.theme.text_secondary, 90),
        );
    }

    button(
        canvas,
        layout.copy,
        "拷贝",
        scene,
        scene.hover == Some(Button::CopyAll),
    );
    button(
        canvas,
        layout.copy_exit,
        "拷贝后退出",
        scene,
        scene.hover == Some(Button::CopyExit),
    );
    if scene.fixed {
        button(
            canvas,
            layout.redo,
            "重新识别",
            scene,
            scene.hover == Some(Button::Redo),
        );
    }
    checkbox(
        canvas,
        layout.continuous,
        "连续识别模式",
        scene.continuous,
        scene,
        scene.hover == Some(Button::ToggleContinuous),
    );
    checkbox(
        canvas,
        layout.fixed,
        "固定区域模式",
        scene.fixed,
        scene,
        scene.hover == Some(Button::ToggleFixed),
    );
    button(
        canvas,
        layout.close,
        "关闭",
        scene,
        scene.hover == Some(Button::Close),
    );
}

fn rounded_outline(canvas: &Canvas, rect: Rect, radius: f32, fill_color: Color, border: Color) {
    let rrect = RRect::new_rect_radii(
        rect,
        &[
            skia_safe::Point::new(radius, radius),
            skia_safe::Point::new(radius, radius),
            skia_safe::Point::new(radius, radius),
            skia_safe::Point::new(radius, radius),
        ],
    );
    let mut paint = Paint::default();
    paint.set_anti_alias(true);
    paint.set_color(skia_color(fill_color));
    canvas.draw_rrect(rrect, &paint);
    paint.set_style(skia_safe::PaintStyle::Stroke);
    paint.set_stroke_width(1.0);
    paint.set_color(skia_color(border));
    canvas.draw_rrect(rrect, &paint);
}

fn checkbox(canvas: &Canvas, rect: Rect, label: &str, checked: bool, scene: &Scene, hovered: bool) {
    let box_rect = Rect::from_xywh(
        rect.left(),
        rect.top() + (rect.height() - CHECK_SIZE) / 2.0,
        CHECK_SIZE,
        CHECK_SIZE,
    );
    let radius = 3.0;
    let mut fill = Paint::default();
    fill.set_anti_alias(true);
    fill.set_color(skia_color(if checked {
        scene.theme.accent
    } else {
        scene.theme.surface
    }));
    canvas.draw_round_rect(box_rect, radius, radius, &fill);
    let mut edge = Paint::default();
    edge.set_anti_alias(true);
    edge.set_style(skia_safe::PaintStyle::Stroke);
    edge.set_stroke_width(1.0);
    edge.set_color(skia_color(if checked {
        scene.theme.accent
    } else if hovered {
        scene.theme.accent
    } else {
        scene.theme.border
    }));
    canvas.draw_round_rect(box_rect, radius, radius, &edge);
    if checked {
        let mut check = Paint::default();
        check.set_anti_alias(true);
        check.set_style(skia_safe::PaintStyle::Stroke);
        check.set_stroke_width(1.6);
        check.set_color(skia_color(Color::rgb(255, 255, 255)));
        canvas.draw_line(
            (box_rect.left() + 2.5, box_rect.top() + 7.0),
            (box_rect.left() + 5.8, box_rect.top() + 10.2),
            &check,
        );
        canvas.draw_line(
            (box_rect.left() + 5.8, box_rect.top() + 10.2),
            (box_rect.left() + 11.2, box_rect.top() + 4.0),
            &check,
        );
    }

    let font = ui_font(13.0, false);
    let mut ink = Paint::default();
    ink.set_anti_alias(true);
    ink.set_color(skia_color(if hovered {
        scene.theme.accent
    } else {
        scene.theme.text_primary
    }));
    canvas.draw_str(
        label,
        (box_rect.right() + 7.0, rect.top() + 15.0),
        &font,
        &ink,
    );
}

fn button(canvas: &Canvas, rect: Rect, label: &str, scene: &Scene, hovered: bool) {
    let bg = if hovered {
        scene.theme.surface_raised
    } else {
        with_alpha(scene.theme.surface_raised, 150)
    };
    let radius = 5.0;
    let rrect = RRect::new_rect_radii(
        rect,
        &[
            skia_safe::Point::new(radius, radius),
            skia_safe::Point::new(radius, radius),
            skia_safe::Point::new(radius, radius),
            skia_safe::Point::new(radius, radius),
        ],
    );
    let mut paint = Paint::default();
    paint.set_anti_alias(true);
    paint.set_color(skia_color(bg));
    canvas.draw_rrect(rrect, &paint);

    paint.set_style(skia_safe::PaintStyle::Stroke);
    paint.set_stroke_width(1.0);
    paint.set_color(skia_color(with_alpha(scene.theme.border, 150)));
    canvas.draw_rrect(rrect, &paint);

    let font = ui_font(13.0, false);
    let width = font.measure_str(label, None).0;
    let mut paint = Paint::default();
    paint.set_anti_alias(true);
    paint.set_color(skia_color(if hovered {
        scene.theme.accent
    } else {
        scene.theme.text_primary
    }));
    canvas.draw_str(
        label,
        (
            rect.left() + (rect.width() - width) / 2.0,
            rect.top() + 19.0,
        ),
        &font,
        &paint,
    );
}

fn fill(canvas: &Canvas, rect: Rect, color: Color) {
    let mut paint = Paint::default();
    paint.set_anti_alias(true);
    paint.set_color(skia_color(color));
    canvas.draw_rect(rect, &paint);
}

fn with_alpha(color: Color, alpha: u8) -> Color {
    Color::rgba(color.r, color.g, color.b, alpha)
}

fn skia_color(c: Color) -> skia_safe::Color {
    skia_safe::Color::from_argb(c.a, c.r, c.g, c.b)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mode_toggles_are_hittable_above_footer() {
        let layout = layout(750.0, 518.0, "hello");
        assert_eq!(
            hit(
                &layout,
                layout.continuous.left() + 2.0,
                layout.continuous.top() + 2.0,
                false
            ),
            Some(Button::ToggleContinuous)
        );
        assert_eq!(
            hit(
                &layout,
                layout.fixed.left() + 2.0,
                layout.fixed.top() + 2.0,
                false
            ),
            Some(Button::ToggleFixed)
        );
        assert_eq!(
            hit(
                &layout,
                layout.redo.left() + 2.0,
                layout.redo.top() + 2.0,
                false
            ),
            None,
            "未开启固定区域时不显示重识别按钮"
        );
        assert_eq!(
            hit(
                &layout,
                layout.redo.left() + 2.0,
                layout.redo.top() + 2.0,
                true
            ),
            Some(Button::Redo)
        );
    }

    #[test]
    fn copy_exit_button_is_separate_from_copy() {
        let layout = layout(750.0, 518.0, "hello");
        assert_eq!(
            hit(
                &layout,
                layout.copy_exit.left() + 2.0,
                layout.copy_exit.top() + 2.0,
                false
            ),
            Some(Button::CopyExit)
        );
        assert!(layout.copy.bottom() < layout.copy_exit.top());
    }
}
