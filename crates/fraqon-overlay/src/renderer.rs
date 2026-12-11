//! 覆盖层的光栅渲染器。
//!
//! M0 只验证一件事：把一次代表性的全屏绘制做出来需要多久。因此这里刻意
//! 画的是真实覆盖层的内容——蒙版、选区框、八个控制点、十字准星、底部工具栏，
//! 而不是空窗口或一个纯色矩形。
//!
//! 绘制直接落在呈现缓冲上：用 `wrap_pixels` 把软缓冲的 `0RGB` 内存包成
//! Skia 光栅表面（BGRA8888），画完即可 present，全帧零额外拷贝。

use std::sync::Arc;

use fraqon_ui::{Color, Radius, Theme};

use crate::annotate::{
    AnnotateView, MosaicSource, ToolbarButton, draw_annotations, draw_toolbar, ui_font,
};
use fraqon_core::magnifier::Magnifier;
use skia_safe::{
    AlphaType, Canvas, ClipOp, ColorType, Data, FilterMode, Image, ImageInfo, Paint, PaintStyle,
    PathBuilder, Rect, SamplingOptions,
};

/// 抓到的屏幕帧，作为覆盖层底图。渲染器负责把它包成 Skia 图像并缓存，
/// 每帧重绘时不再复制 24 MB。
#[derive(Clone, Debug)]
pub struct Backdrop {
    pub width: u32,
    pub height: u32,
    pub rgba: Arc<[u8]>,
}

/// 覆盖层自己画的光标。macOS 的窗口光标只在本应用是前台时生效，
/// 截图覆盖层刻意不去抢前台（否则会关掉待截的菜单/气泡），
/// 所以系统箭头不会变，只能把光标画在画布里。
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum CursorKind {
    #[default]
    Arrow,
    Crosshair,
    Grab,
    Pointer,
    ResizeEw,
    ResizeNs,
    ResizeNwse,
    ResizeNesw,
}

/// 一次绘制所需的全部状态。后续会扩展为完整的覆盖层状态。
#[derive(Clone, Debug)]
pub struct OverlayScene {
    pub theme: Theme,
    /// 选区，物理像素。
    pub selection: Rect,
    /// 鼠标位置，物理像素。
    pub cursor: (f32, f32),
    /// 覆盖层自绘光标形状。
    pub cursor_kind: CursorKind,
    pub show_toolbar: bool,
    /// 还没抓到帧时为 `None`：先上蒙版与工具栏，帧到了再补绘底图。
    pub backdrop: Option<Backdrop>,
    /// 选区已确认、进入标注态时才有值。
    pub annotate: Option<AnnotateView>,
    /// 鼠标悬停的工具栏按钮（只影响视觉反馈）。
    pub hover: Option<ToolbarButton>,
    /// 画布比例：逻辑点 → 物理像素。
    pub scale: f32,
    /// 光标下的候选窗口（物理像素），点一下就选它。
    pub snap: Option<Rect>,
    /// 放大镜落位（逻辑点）。拖拽或悬停时才有值。
    pub magnifier: Option<Magnifier>,
    /// 是否从光标拉出十字辅助线（跟随偏好 `crosshair`）。
    pub crosshair: bool,
    /// 多窗口模式里已经选中的窗口（物理像素），画成高亮描边。
    pub marks: Vec<Rect>,
    /// 录屏选区模式：边框换成红色，并在顶部提示「松手开始录制」。
    pub recording: bool,
}

impl OverlayScene {
    /// 全屏选区居中、工具栏开启的代表性场景。
    pub fn sample(width: u32, height: u32, theme: Theme) -> Self {
        let w = width as f32;
        let h = height as f32;
        let sel_w = (w * 0.55).min(1600.0);
        let sel_h = (h * 0.45).min(1000.0);
        let left = (w - sel_w) / 2.0;
        let top = (h - sel_h) / 2.0 - h * 0.06;
        Self {
            theme,
            selection: Rect::from_ltrb(left, top, left + sel_w, top + sel_h),
            cursor: (w * 0.42, h * 0.38),
            cursor_kind: CursorKind::Crosshair,
            show_toolbar: true,
            backdrop: None,
            annotate: None,
            hover: None,
            scale: 2.0,
            snap: None,
            magnifier: None,
            crosshair: true,
            marks: Vec::new(),
            recording: false,
        }
    }
}

pub struct OverlayRenderer {
    width: u32,
    height: u32,
    backdrop: Option<Image>,
    /// 底图原始像素，放大镜读色用（`Backdrop` 内部是 `Arc`，克隆不复制）。
    backdrop_px: Option<Backdrop>,
}

impl std::fmt::Debug for OverlayRenderer {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("OverlayRenderer")
            .field("width", &self.width)
            .field("height", &self.height)
            .finish()
    }
}

impl OverlayRenderer {
    pub fn new(width: u32, height: u32) -> Self {
        Self {
            width: width.max(1),
            height: height.max(1),
            backdrop: None,
            backdrop_px: None,
        }
    }

    /// 换底图。`None` 表示擦掉底图（例如用户取消后重新框选）。
    ///
    /// 这里会复制一次像素到 Skia 的 `Data`，只有抓帧完成时调用一次，不在绘制路径上。
    pub fn set_backdrop(&mut self, backdrop: Option<&Backdrop>) {
        self.backdrop_px = backdrop.cloned();
        self.backdrop = backdrop.and_then(|b| {
            let info = ImageInfo::new(
                (b.width as i32, b.height as i32),
                ColorType::RGBA8888,
                AlphaType::Unpremul,
                None,
            );
            let data = Data::new_copy(&b.rgba);
            skia_safe::images::raster_from_data(&info, data, b.width as usize * 4)
        });
    }

    pub fn size(&self) -> (u32, u32) {
        (self.width, self.height)
    }

    /// 直接绘制到软缓冲的 `0RGB` 像素上（小端序内存为 BGRX，即 BGRA8888）。
    ///
    /// 不产生中间缓冲：`wrap_pixels` 只是把已有内存包成 Skia 表面。
    pub fn draw_into(&self, dst: &mut [u32], scene: &OverlayScene) {
        let width = self.width as usize;
        let height = self.height as usize;
        debug_assert_eq!(dst.len(), width * height);

        let info = ImageInfo::new(
            (width as i32, height as i32),
            ColorType::BGRA8888,
            AlphaType::Premul,
            None,
        );
        // SAFETY: `u32` 无填充、对齐要求高于 `u8`，按字节视图重解释是安全的；
        // 长度固定为 `dst.len() * 4`，生命周期不超出本次调用。
        let bytes =
            unsafe { std::slice::from_raw_parts_mut(dst.as_mut_ptr().cast::<u8>(), dst.len() * 4) };
        let mut surface = skia_safe::surfaces::wrap_pixels(&info, bytes, width * 4, None)
            .expect("failed to wrap present buffer");

        let w = self.width as f32;
        let h = self.height as f32;
        let canvas = surface.canvas();
        canvas.clear(skia_color(Color::rgba(0, 0, 0, 0)));

        if let Some(image) = self.backdrop.as_ref() {
            let mut paint = Paint::default();
            paint.set_anti_alias(true);
            canvas.draw_image_rect_with_sampling_options(
                image,
                None,
                Rect::from_wh(w, h),
                SamplingOptions::from(skia_safe::FilterMode::Linear),
                &paint,
            );
        }
        // 选区一出现就挖空：底图还没到时也不能让选区盖着灰。
        // 否则按下快捷键立刻拖，前 200–300 ms 里选区内仍是一层灰。
        let hole = if !scene.selection.is_empty() {
            Some(scene.selection)
        } else {
            None
        };
        draw_scrim(canvas, w, h, scene.theme, hole);

        if let Some(view) = scene.annotate.as_ref() {
            // 标注态：不再画控制点与准星，避免和「正在画的东西」抢注意力。
            draw_selection_border(canvas, scene.selection, scene.theme);
            // 马赛克要读底图：窗口底图是整窗物理像素，先把它挪到「选区原点」的
            // 标注坐标系里，再把一个逻辑点换算成 scale 个像素。
            let mosaic = self.backdrop_px.as_ref().map(|backdrop| MosaicSource {
                rgba: &backdrop.rgba,
                width: backdrop.width as usize,
                height: backdrop.height as usize,
                origin: (
                    -scene.selection.left() / view.scale.max(0.01),
                    -scene.selection.top() / view.scale.max(0.01),
                ),
                pixels_per_point: view.scale,
            });
            draw_annotations(canvas, scene.selection, view, scene.theme, mosaic);
            draw_toolbar(
                canvas,
                w,
                h,
                scene.selection,
                scene.theme,
                view,
                scene.hover,
            );
            draw_cursor(canvas, scene);
            return;
        }

        draw_selection(canvas, scene);
        for mark in &scene.marks {
            draw_mark(canvas, *mark, scene.theme, scene.scale);
        }
        if let Some(snap) = scene.snap {
            draw_snap(canvas, snap, scene.theme, scene.scale);
        }
        if scene.crosshair {
            draw_crosshair(canvas, w, h, scene);
        }
        if let Some(magnifier) = scene.magnifier {
            draw_magnifier(
                canvas,
                h,
                scene,
                magnifier,
                self.backdrop.as_ref(),
                self.backdrop_px.as_ref(),
            );
        }
        if scene.recording {
            draw_recording_badge(canvas, w);
        }
        if scene.show_toolbar {
            draw_toolbar_placeholder(canvas, w, scene);
        }
        draw_cursor(canvas, scene);
    }
}

/// 画覆盖层自己的光标。尺寸按物理像素缩放，热点精确落在鼠标坐标上。
fn draw_cursor(canvas: &Canvas, scene: &OverlayScene) {
    let (x, y) = scene.cursor;
    let s = scene.scale.max(1.0);
    match scene.cursor_kind {
        CursorKind::Arrow => draw_arrow_cursor(canvas, x, y, s),
        CursorKind::Crosshair => draw_crosshair_cursor(canvas, x, y, s),
        CursorKind::Grab => draw_hand_cursor(canvas, x, y, s, false),
        CursorKind::Pointer => draw_hand_cursor(canvas, x, y, s, true),
        CursorKind::ResizeEw => draw_resize_cursor(canvas, x, y, s, (1.0, 0.0)),
        CursorKind::ResizeNs => draw_resize_cursor(canvas, x, y, s, (0.0, 1.0)),
        CursorKind::ResizeNwse => draw_resize_cursor(canvas, x, y, s, (0.7071, 0.7071)),
        CursorKind::ResizeNesw => draw_resize_cursor(canvas, x, y, s, (0.7071, -0.7071)),
    }
}

fn cursor_paints() -> (Paint, Paint) {
    let mut ink = Paint::default();
    ink.set_anti_alias(true);
    ink.set_style(PaintStyle::Fill);
    ink.set_color(skia_color(Color::rgb(17, 17, 17)));
    let mut halo = Paint::default();
    halo.set_anti_alias(true);
    halo.set_style(PaintStyle::Stroke);
    halo.set_color(skia_color(Color::rgb(255, 255, 255)));
    (ink, halo)
}

fn draw_arrow_cursor(canvas: &Canvas, x: f32, y: f32, s: f32) {
    let pts = [
        (0.0, 0.0),
        (0.0, 17.5),
        (4.6, 13.2),
        (7.2, 19.2),
        (9.9, 18.0),
        (7.3, 12.1),
        (12.6, 11.6),
    ];
    let mut builder = PathBuilder::new();
    for (i, (px, py)) in pts.iter().enumerate() {
        let at = (x + px * s, y + py * s);
        if i == 0 {
            builder.move_to(at);
        } else {
            builder.line_to(at);
        }
    }
    builder.close();
    let path = builder.detach();
    let (ink, mut halo) = cursor_paints();
    halo.set_stroke_width(2.6 * s);
    canvas.draw_path(&path, &halo);
    canvas.draw_path(&path, &ink);
}

fn draw_crosshair_cursor(canvas: &Canvas, x: f32, y: f32, s: f32) {
    let gap = 4.0 * s;
    let arm = 13.0 * s;
    let mut builder = PathBuilder::new();
    for (x1, y1, x2, y2) in [
        (-arm, 0.0, -gap, 0.0),
        (gap, 0.0, arm, 0.0),
        (0.0, -arm, 0.0, -gap),
        (0.0, gap, 0.0, arm),
    ] {
        builder.move_to((x + x1, y + y1));
        builder.line_to((x + x2, y + y2));
    }
    let path = builder.detach();
    let (mut ink, mut halo) = cursor_paints();
    halo.set_stroke_width(2.2 * s);
    canvas.draw_path(&path, &halo);
    ink.set_style(PaintStyle::Stroke);
    ink.set_stroke_width(1.0 * s);
    canvas.draw_path(&path, &ink);
}

/// 手形：`pointing=true` 是工具栏上的点击手，否则是选区里的拖拽手。
fn draw_hand_cursor(canvas: &Canvas, x: f32, y: f32, s: f32, pointing: bool) {
    let pts: &[(f32, f32)] = if pointing {
        &[
            (6.4, 0.0),
            (8.6, 0.0),
            (8.9, 8.0),
            (11.6, 8.4),
            (14.4, 11.2),
            (15.0, 15.2),
            (13.4, 18.0),
            (5.2, 18.0),
            (3.6, 15.0),
            (3.8, 10.2),
            (6.4, 8.4),
        ]
    } else {
        &[
            (2.2, 8.4),
            (2.0, 12.6),
            (4.8, 17.0),
            (12.8, 17.0),
            (14.8, 13.0),
            (14.8, 7.0),
            (13.4, 7.0),
            (13.4, 4.0),
            (11.9, 4.0),
            (11.9, 7.0),
            (10.4, 7.0),
            (10.4, 2.8),
            (8.9, 2.8),
            (8.9, 7.0),
            (7.4, 7.0),
            (7.4, 3.2),
            (5.9, 3.2),
            (5.9, 7.0),
            (4.4, 7.0),
            (4.4, 4.6),
            (2.9, 4.6),
            (2.9, 8.4),
        ]
    };
    let mut builder = PathBuilder::new();
    for (i, (px, py)) in pts.iter().enumerate() {
        let at = (x + px * s, y + py * s);
        if i == 0 {
            builder.move_to(at);
        } else {
            builder.line_to(at);
        }
    }
    builder.close();
    let path = builder.detach();
    let (ink, mut halo) = cursor_paints();
    halo.set_stroke_width(2.4 * s);
    canvas.draw_path(&path, &halo);
    canvas.draw_path(&path, &ink);
}

fn draw_resize_cursor(canvas: &Canvas, x: f32, y: f32, s: f32, dir: (f32, f32)) {
    let len = 12.0 * s;
    let tip_a = (x + dir.0 * len, y + dir.1 * len);
    let tip_b = (x - dir.0 * len, y - dir.1 * len);
    let mut shaft = PathBuilder::new();
    shaft.move_to(tip_b);
    shaft.line_to(tip_a);
    let path = shaft.detach();
    let (mut ink, mut halo) = cursor_paints();
    halo.set_stroke_width(3.2 * s);
    canvas.draw_path(&path, &halo);
    ink.set_style(PaintStyle::Stroke);
    ink.set_stroke_width(1.2 * s);
    canvas.draw_path(&path, &ink);

    let mut fill = ink.clone();
    fill.set_style(PaintStyle::Fill);
    for (tip, d) in [(tip_a, (-dir.0, -dir.1)), (tip_b, dir)] {
        let base = (tip.0 + d.0 * 5.2 * s, tip.1 + d.1 * 5.2 * s);
        let perp = (-d.1, d.0);
        let mut head = PathBuilder::new();
        head.move_to(tip);
        head.line_to((
            base.0 + perp.0 * 4.0 * s,
            base.1 + perp.1 * 4.0 * s,
        ));
        head.line_to((
            base.0 - perp.0 * 4.0 * s,
            base.1 - perp.1 * 4.0 * s,
        ));
        head.close();
        let path = head.detach();
        let mut h = halo.clone();
        h.set_stroke_width(2.4 * s);
        canvas.draw_path(&path, &h);
        canvas.draw_path(&path, &fill);
    }
}

/// 录屏选区顶部提示：红点 + 一句话，明确「这不是截图」。
fn draw_recording_badge(canvas: &Canvas, w: f32) {
    let text = fraqon_i18n::t(fraqon_i18n::Key::RecordAreaHint);
    let font = crate::annotate::ui_font(14.0, true);
    let text_w = font.measure_str(&text, None).0;
    let pill_w = (text_w + 58.0).max(240.0);
    let pill = Rect::from_xywh((w - pill_w) / 2.0, 34.0, pill_w, 38.0);
    let mut bg = Paint::default();
    bg.set_anti_alias(true);
    bg.set_color(skia_color(Color::rgba(0, 0, 0, 220)));
    canvas.draw_round_rect(pill, 19.0, 19.0, &bg);
    let mut dot = Paint::default();
    dot.set_anti_alias(true);
    dot.set_color(skia_color(Color::rgb(255, 69, 58)));
    canvas.draw_circle((pill.left() + 22.0, pill.center_y()), 5.0, &dot);
    let mut ink = Paint::default();
    ink.set_anti_alias(true);
    ink.set_color(skia_color(Color::rgb(255, 255, 255)));
    let baseline = pill.center_y() + font.metrics().1.ascent.abs() / 2.0;
    canvas.draw_str(&text, (pill.left() + 38.0, baseline), &font, &ink);
}

/// 全屏压暗。有底图且选区非空时，选区内部不压暗——用户看到的就是最终结果。
fn draw_scrim(canvas: &Canvas, w: f32, h: f32, theme: Theme, hole: Option<Rect>) {
    let full = Rect::from_wh(w, h);
    let mut paint = Paint::default();
    paint.set_anti_alias(true);

    let cut_hole = hole.filter(|r| !r.is_empty());
    if let Some(hole) = cut_hole {
        canvas.save();
        // 只挖掉选区这一块；不要把 full 也 Difference 掉——那会把整块画布剪空，
        // 蒙版直接消失（M1 踩过：截图看着跟没加蒙版一模一样）。
        canvas.clip_rect(hole, ClipOp::Difference, true);
    }

    paint.set_color(skia_color(Color::rgba(0, 0, 0, 110)));
    canvas.draw_rect(full, &paint);

    paint.set_color(skia_color(Color::rgba(
        theme.accent.r,
        theme.accent.g,
        theme.accent.b,
        8,
    )));
    canvas.draw_rect(full, &paint);

    if cut_hole.is_some() {
        canvas.restore();
    }
}

fn draw_selection(canvas: &Canvas, scene: &OverlayScene) {
    let theme = scene.theme;
    let sel = scene.selection;

    // 选区里不再叠任何高亮：底图原样透出来，避免看起来发灰。
    let mut paint = Paint::default();
    paint.set_anti_alias(true);
    paint.set_style(PaintStyle::Stroke);
    paint.set_stroke_width(2.0);
    paint.set_color(skia_color(if scene.recording {
        Color::rgb(255, 69, 58)
    } else {
        theme.accent
    }));
    canvas.draw_rect(sel, &paint);

    // 八个控制点。
    let pts = [
        (sel.left(), sel.top()),
        (sel.center_x(), sel.top()),
        (sel.right(), sel.top()),
        (sel.right(), sel.center_y()),
        (sel.right(), sel.bottom()),
        (sel.center_x(), sel.bottom()),
        (sel.left(), sel.bottom()),
        (sel.left(), sel.center_y()),
    ];
    paint.set_style(PaintStyle::Fill);
    paint.set_color(skia_color(Color::rgb(255, 255, 255)));
    for (x, y) in pts {
        canvas.draw_circle((x, y), 5.0, &paint);
    }

    // 尺寸标签底板。
    paint.set_color(skia_color(Color::rgba(0, 0, 0, 180)));
    let label = Rect::from_xywh(sel.left(), sel.top() - 30.0, 132.0, 22.0);
    canvas.draw_round_rect(label, Radius::SM as f32, Radius::SM as f32, &paint);
}

fn draw_crosshair(canvas: &Canvas, w: f32, h: f32, scene: &OverlayScene) {
    let mut paint = Paint::default();
    paint.set_anti_alias(false);
    paint.set_style(PaintStyle::Stroke);
    paint.set_stroke_width(1.0);
    paint.set_color(skia_color(Color::rgba(255, 255, 255, 70)));
    let (cx, cy) = scene.cursor;
    canvas.draw_line((cx, 0.0), (cx, h), &paint);
    canvas.draw_line((0.0, cy), (w, cy), &paint);
}

fn draw_selection_border(canvas: &Canvas, sel: Rect, theme: Theme) {
    let mut paint = Paint::default();
    paint.set_anti_alias(true);
    paint.set_style(PaintStyle::Stroke);
    paint.set_stroke_width(1.0);
    paint.set_color(skia_color(theme.accent));
    canvas.draw_rect(sel, &paint);

    // 八个控制点：标注态也能拖它们改截图框大小。
    let pts = [
        (sel.left(), sel.top()),
        (sel.center_x(), sel.top()),
        (sel.right(), sel.top()),
        (sel.right(), sel.center_y()),
        (sel.right(), sel.bottom()),
        (sel.center_x(), sel.bottom()),
        (sel.left(), sel.bottom()),
        (sel.left(), sel.center_y()),
    ];
    let mut fill = Paint::default();
    fill.set_anti_alias(true);
    fill.set_style(PaintStyle::Fill);
    fill.set_color(skia_color(Color::rgb(255, 255, 255)));
    let mut edge = Paint::default();
    edge.set_anti_alias(true);
    edge.set_style(PaintStyle::Stroke);
    edge.set_stroke_width(1.2);
    edge.set_color(skia_color(theme.accent));
    for (x, y) in pts {
        canvas.draw_circle((x, y), 4.2, &fill);
        canvas.draw_circle((x, y), 4.2, &edge);
    }
}

/// 吸附高亮：整窗描边 + 四角加粗刻线，和「自己拖出来的选区」区分开。
/// 已选中的窗口：细一号的实线描边，和悬停那套 L 形角标区分开。
fn draw_mark(canvas: &Canvas, mark: Rect, theme: Theme, scale: f32) {
    let mut paint = Paint::default();
    paint.set_anti_alias(true);
    paint.set_style(PaintStyle::Stroke);
    paint.set_stroke_width(2.0 * scale);
    paint.set_color(skia_color(theme.accent));
    canvas.draw_rect(mark, &paint);
}

fn draw_snap(canvas: &Canvas, snap: Rect, theme: Theme, scale: f32) {
    let mut paint = Paint::default();
    paint.set_anti_alias(true);
    paint.set_style(PaintStyle::Stroke);
    paint.set_stroke_width(2.0 * scale);
    paint.set_color(skia_color(Color::rgba(
        theme.accent.r,
        theme.accent.g,
        theme.accent.b,
        200,
    )));
    canvas.draw_rect(snap, &paint);

    // 四角的 L 形刻线，长度取短边的 8%，最长 24 逻辑点。
    let arm = (snap.width().min(snap.height()) * 0.08).clamp(8.0 * scale, 24.0 * scale);
    paint.set_stroke_width(4.0 * scale);
    paint.set_color(skia_color(theme.accent));
    let (l, t, r, b) = (snap.left(), snap.top(), snap.right(), snap.bottom());
    for (x0, y0, x1, y1) in [
        (l, t, l + arm, t),
        (l, t, l, t + arm),
        (r, t, r - arm, t),
        (r, t, r, t + arm),
        (l, b, l + arm, b),
        (l, b, l, b - arm),
        (r, b, r - arm, b),
        (r, b, r, b - arm),
    ] {
        canvas.draw_line((x0, y0), (x1, y1), &paint);
    }
}

/// 放大镜：光标旁一块 `zoom` 倍的像素窗，附中心取色。
fn draw_magnifier(
    canvas: &Canvas,
    viewport_h: f32,
    scene: &OverlayScene,
    magnifier: Magnifier,
    image: Option<&Image>,
    pixels: Option<&Backdrop>,
) {
    let scale = scene.scale;
    let panel = Rect::from_xywh(
        magnifier.panel.left() as f32 * scale,
        magnifier.panel.top() as f32 * scale,
        magnifier.panel.size.width as f32 * scale,
        magnifier.panel.size.height as f32 * scale,
    );

    // 底板：半透明深色，底图缺失时也要看得见面板在哪。
    let mut paint = Paint::default();
    paint.set_anti_alias(true);
    paint.set_color(skia_color(Color::rgba(24, 24, 27, 235)));
    canvas.draw_round_rect(
        panel,
        Radius::SM as f32 * scale,
        Radius::SM as f32 * scale,
        &paint,
    );

    if let Some(image) = image {
        let src = Rect::from_xywh(
            magnifier.source.left() as f32 * scale,
            magnifier.source.top() as f32 * scale,
            magnifier.source.size.width as f32 * scale,
            magnifier.source.size.height as f32 * scale,
        );
        canvas.save();
        let clip = skia_safe::RRect::new_rect_xy(
            panel,
            Radius::SM as f32 * scale,
            Radius::SM as f32 * scale,
        );
        canvas.clip_rrect(clip, skia_safe::ClipOp::Intersect, true);
        // 最近邻取样：放大镜的意义就是看清像素边界，插值会把格子糊掉。
        canvas.draw_image_rect_with_sampling_options(
            image,
            Some((&src, skia_safe::canvas::SrcRectConstraint::Fast)),
            panel,
            SamplingOptions::from(FilterMode::Nearest),
            &paint,
        );

        // 像素格：一格 = zoom 个逻辑点。
        let cell = magnifier.zoom * scale;
        if cell >= 6.0 {
            let mut grid = Paint::default();
            grid.set_anti_alias(false);
            grid.set_style(PaintStyle::Stroke);
            grid.set_stroke_width(1.0);
            // 中性灰：纯白网格在浅色界面上完全看不见，纯黑在深色上同理。
            grid.set_color(skia_color(Color::rgba(140, 140, 140, 110)));
            let mut x = panel.left();
            while x <= panel.right() {
                canvas.draw_line((x, panel.top()), (x, panel.bottom()), &grid);
                x += cell;
            }
            let mut y = panel.top();
            while y <= panel.bottom() {
                canvas.draw_line((panel.left(), y), (panel.right(), y), &grid);
                y += cell;
            }
        }
        canvas.restore();
    }

    // 面板描边。
    paint.set_style(PaintStyle::Stroke);
    paint.set_stroke_width(1.0 * scale);
    paint.set_color(skia_color(Color::rgba(255, 255, 255, 60)));
    canvas.draw_round_rect(
        panel,
        Radius::SM as f32 * scale,
        Radius::SM as f32 * scale,
        &paint,
    );

    // 中心方块：标出「这一格就是取到的颜色」。
    let center = panel.center();
    let half = magnifier.zoom * scale / 2.0;
    paint.set_style(PaintStyle::Stroke);
    paint.set_stroke_width(1.5 * scale);
    paint.set_color(skia_color(scene.theme.accent));
    canvas.draw_rect(
        Rect::from_xywh(center.x - half, center.y - half, half * 2.0, half * 2.0),
        &paint,
    );

    // 取色文字：贴在面板下方，出屏就贴上方。
    let hex = pixels.and_then(|b| {
        let cx = (scene.cursor.0).max(0.0) as usize;
        let cy = (scene.cursor.1).max(0.0) as usize;
        fraqon_core::magnifier::hex_at(&b.rgba, b.width as usize, b.height as usize, cx, cy)
    });
    let Some(hex) = hex else {
        return;
    };
    let font = ui_font(12.0 * scale, false);
    let text_w = font.measure_str(&hex, Some(&paint)).0;
    let pad = 6.0 * scale;
    let chip_w = text_w + pad * 2.0;
    let chip_h = 20.0 * scale;
    let mut cy = panel.bottom() + 6.0 * scale;
    if cy + chip_h > viewport_h {
        cy = panel.top() - chip_h - 6.0 * scale;
    }
    let chip = Rect::from_xywh(center.x - chip_w / 2.0, cy, chip_w, chip_h);

    paint.set_style(PaintStyle::Fill);
    paint.set_color(skia_color(Color::rgba(0, 0, 0, 200)));
    canvas.draw_round_rect(
        chip,
        Radius::SM as f32 * scale,
        Radius::SM as f32 * scale,
        &paint,
    );

    paint.set_color(skia_color(Color::rgb(255, 255, 255)));
    canvas.draw_str(
        &hex,
        (
            chip.left() + pad,
            chip.top() + chip_h * 0.5 + font.size() * 0.36,
        ),
        &font,
        &paint,
    );
}

fn draw_toolbar_placeholder(canvas: &Canvas, w: f32, scene: &OverlayScene) {
    let theme = scene.theme;
    let bar_w = 344.0_f32;
    let bar_h = 44.0_f32;
    let x = (w - bar_w) / 2.0;
    let y = scene.selection.bottom() + 16.0;
    let bar = Rect::from_xywh(x, y, bar_w, bar_h);

    let mut paint = Paint::default();
    paint.set_anti_alias(true);
    paint.set_color(skia_color(theme.surface_raised));
    canvas.draw_round_rect(bar, Radius::MD as f32, Radius::MD as f32, &paint);

    paint.set_style(PaintStyle::Stroke);
    paint.set_stroke_width(1.0);
    paint.set_color(skia_color(theme.border));
    canvas.draw_round_rect(bar, Radius::MD as f32, Radius::MD as f32, &paint);

    // 六个工具位，第二个高亮代表当前工具。
    paint.set_style(PaintStyle::Fill);
    for i in 0..6 {
        let cx = x + 28.0 + i as f32 * 50.0;
        let cy = y + bar_h / 2.0;
        paint.set_color(if i == 1 {
            skia_color(theme.accent)
        } else {
            skia_color(theme.text_secondary)
        });
        canvas.draw_circle((cx, cy), 9.0, &paint);
    }
}

fn skia_color(c: Color) -> skia_safe::Color {
    skia_safe::Color::from_argb(c.a, c.r, c.g, c.b)
}

#[cfg(test)]
mod tests {
    use super::*;
    use fraqon_ui::Theme;

    fn draw(w: u32, h: u32) -> Vec<u32> {
        let renderer = OverlayRenderer::new(w, h);
        let mut buf = vec![0u32; (w * h) as usize];
        renderer.draw_into(&mut buf, &OverlayScene::sample(w, h, Theme::DARK));
        buf
    }

    #[test]
    fn scrim_covers_whole_frame() {
        let (w, h) = (64u32, 48u32);
        let buf = draw(w, h);
        let opaque = buf.iter().filter(|px| (**px >> 24) != 0).count();
        // 选区内部会挖空让用户看到成品，所以不要求 100% 覆盖；
        // 但选区之外必须铺满，四角是最容易暴露漏绘的位置。
        assert!(
            opaque >= buf.len() * 3 / 4,
            "蒙版应覆盖整帧（选区除外），实际非透明像素 {opaque}/{}",
            buf.len()
        );
        for (x, y) in [(0, 0), (w - 1, 0), (0, h - 1), (w - 1, h - 1)] {
            let px = buf[(y * w + x) as usize];
            assert_ne!(px >> 24, 0, "四角 ({x},{y}) 不应漏出透明像素");
        }
    }

    #[test]
    fn toolbar_is_fully_opaque() {
        let (w, h) = (64u32, 48u32);
        let buf = draw(w, h);
        // sample() 的工具栏贴在选区下沿 16pt 处，取它的左端内侧一点。
        let scene = OverlayScene::sample(w, h, Theme::DARK);
        let x = (w as f32 - 344.0) / 2.0 + 8.0;
        let y = scene.selection.bottom() + 16.0 + 22.0;
        let (x, y) = (x.max(0.0) as usize, y.max(0.0) as usize);
        if x < w as usize && y < h as usize {
            assert_eq!(buf[y * w as usize + x] >> 24, 255, "工具栏应为不透明");
        }
    }

    #[test]
    fn zero_size_is_clamped() {
        let renderer = OverlayRenderer::new(0, 0);
        assert_eq!(renderer.size(), (1, 1));
        let mut buf = vec![0u32; 1];
        renderer.draw_into(&mut buf, &OverlayScene::sample(1, 1, Theme::DARK));
    }
}
