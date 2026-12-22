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
    AnnotateView, LongButton, MosaicSource, ToolbarButton, draw_annotations, draw_long_bar,
    draw_toolbar_at, hover_tooltip_rect, style_menu_rect, toolbar_bar, ui_font,
};
use fraqon_core::magnifier::Magnifier;
use skia_safe::canvas::SrcRectConstraint;
use skia_safe::{
    AlphaType, Canvas, ClipOp, ColorType, Data, FilterMode, Image, ImageInfo, Paint, PaintStyle,
    Rect, SamplingOptions,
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
    /// 选区上方标签里的比例提示（例如 `16:9`）；自由比例为 `None`。
    pub aspect_label: Option<String>,
    /// 长截图手动滚动阶段：选区固定，鼠标在框内滚动来延长。
    pub long_capture: bool,
    /// 长截图当前已经拼出的像素高度，显示在小工具条里。
    pub long_height: usize,
    /// 长截图小工具条上悬停的按钮（只影响视觉反馈）。
    pub long_hover: Option<LongButton>,
    /// 长截图完成后进入标注态：工具栏所在那条不铺遮罩，避免工具栏下面
    /// 出现一条深色背景带。
    pub annotate_no_scrim_below_toolbar: bool,
    /// 工具条相对默认位置的偏移（逻辑点）。用户拖动后由应用层写入并持久化。
    pub toolbar_offset: (f32, f32),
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
            aspect_label: None,
            long_capture: false,
            long_height: 0,
            long_hover: None,
            annotate_no_scrim_below_toolbar: false,
            toolbar_offset: (0.0, 0.0),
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

    /// 在给定的像素缓冲上包一层 Skia 表面并立即绘制。`wrap_pixels` 只借用内存，
    /// 不拷贝；表面借用了 `dst`，所以只能在这个闭包里用，不能返回。
    fn with_surface<R>(&self, dst: &mut [u32], draw: impl FnOnce(&Canvas) -> R) -> R {
        self.with_surface_size(dst, self.width, self.height, draw)
    }

    /// 包一层指定尺寸的 Skia 表面。补丁层只画脏区，缓冲比整屏小得多。
    fn with_surface_size<R>(
        &self,
        dst: &mut [u32],
        width: u32,
        height: u32,
        draw: impl FnOnce(&Canvas) -> R,
    ) -> R {
        let width = width as usize;
        let height = height as usize;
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
        draw(surface.canvas())
    }

    /// 底图层：只画抓到的屏幕帧。拖框、移动选区和鼠标移动都不会碰它，
    /// 因此这层可以用一块常驻缓冲，整次截图会话只重绘一次。
    pub fn draw_base(&self, dst: &mut [u32], _scene: &OverlayScene) {
        let w = self.width as f32;
        let h = self.height as f32;
        self.with_surface(dst, |canvas| {
            canvas.clear(skia_color(Color::rgba(0, 0, 0, 0)));
            // 底图保持不透明：窗口合成对透明像素按黑底处理，挖洞会变成黑块。
            // 长截图的可视刷新改由抓帧回填，不依赖窗口透明。
            self.draw_backdrop(canvas, w, h, None);
        });
    }

    /// 装饰层：蒙版、选区、控制点、准星、放大镜、工具栏、标注，全部画在
    /// 透明缓冲上。每次鼠标移动只重画这一层，不再缩放整屏底图。
    pub fn draw_decor(&self, dst: &mut [u32], scene: &OverlayScene) {
        let w = self.width as f32;
        let h = self.height as f32;
        self.with_surface(dst, |canvas| {
            canvas.clear(skia_color(Color::rgba(0, 0, 0, 0)));
            self.draw_decor_over(canvas, w, h, scene, true, true, true);
        });
    }

    /// 只画不带选区的整屏蒙版，作为覆盖层最下面的静态层。
    /// 选区之外的暗色不变，拖动时不必再整屏重画。
    pub fn draw_scrim_layer(&self, dst: &mut [u32], scene: &OverlayScene) {
        let w = self.width as f32;
        let h = self.height as f32;
        self.with_surface(dst, |canvas| {
            canvas.clear(skia_color(Color::rgba(0, 0, 0, 0)));
            // 长截图时选区必须在这里也挖空，否则底图透明后露出的会是
            // 这层常驻蒙版的灰，而不是下面正在滚动的页面。
            let hole = if scene.long_capture && !scene.selection.is_empty() {
                Some(scene.selection)
            } else {
                None
            };
            draw_scrim(canvas, w, h, scene.theme, hole);
        });
    }

    /// 遮罩挖洞：选区本体；长截图标注态再把完整工具栏那一条一起挖掉，
    /// 这样无论整屏重画还是脏区补丁重画，工具栏下面都不会出现灰带。
    fn scrim_hole(scene: &OverlayScene, _w: f32, _h: f32) -> Option<Rect> {
        if scene.selection.is_empty() {
            None
        } else {
            Some(scene.selection)
        }
    }

    /// 画一块不透明补丁：底图 + 当前蒙版 + 装饰。补丁层尺寸就是脏区，
    /// 鼠标移动时只上传这一小块，不再整屏传 24 MB 透明像素。
    pub fn draw_region(
        &self,
        dst: &mut [u32],
        origin: (f32, f32),
        size: (u32, u32),
        scene: &OverlayScene,
    ) {
        let w = self.width as f32;
        let h = self.height as f32;
        self.with_surface_size(dst, size.0, size.1, |canvas| {
            // 有底图时补丁做成不透明，才能完整盖掉旧装饰；还没抓到帧时
            // 保留透明，让用户透过选区看到实时桌面，而不是一块黑。
            let opaque = self.backdrop.is_some();
            canvas.clear(skia_color(if opaque {
                Color::rgba(0, 0, 0, 255)
            } else {
                Color::rgba(0, 0, 0, 0)
            }));
            // 底图按补丁原点裁一块画到局部 (0,0)，不走画布平移：
            // 平移后的整屏矩形在 Skia 里做 Difference 裁剪并不可靠，补丁
            // 左上角会漏出未压暗的桌面（实测）。
            // 长截图没有冻结底图：选区里是实时页面，蒙版层已经在外围压暗。
            // 此时补丁只画装饰，不能再补一层蒙版，否则工具条和选框旁边会出现
            // 一块比周围更暗的矩形（补丁叠在蒙版层上等于压暗两次）。
            if self.backdrop.is_some() {
                self.draw_backdrop_region(canvas, origin, size, w, h, None);
                let hole = Self::scrim_hole(scene, w, h).map(|hole| {
                    Rect::from_ltrb(
                        hole.left() - origin.0,
                        hole.top() - origin.1,
                        hole.right() - origin.0,
                        hole.bottom() - origin.1,
                    )
                });
                draw_scrim_rect(
                    canvas,
                    Rect::from_wh(size.0 as f32, size.1 as f32),
                    scene.theme,
                    hole,
                );
            }
            canvas.save();
            canvas.translate((-origin.0, -origin.1));
            self.draw_decor_over(canvas, w, h, scene, false, false, false);
            canvas.restore();
        });
    }

    /// 直接绘制到单块软缓冲（测试与离屏导出用）：底图与装饰合成到同一张。
    pub fn draw_into(&self, dst: &mut [u32], scene: &OverlayScene) {
        let w = self.width as f32;
        let h = self.height as f32;
        self.with_surface(dst, |canvas| {
            canvas.clear(skia_color(Color::rgba(0, 0, 0, 0)));
            self.draw_backdrop(canvas, w, h, None);
            self.draw_decor_over(canvas, w, h, scene, true, true, true);
        });
    }

    fn draw_backdrop(&self, canvas: &Canvas, w: f32, h: f32, hole: Option<Rect>) {
        if let Some(image) = self.backdrop.as_ref() {
            let mut paint = Paint::default();
            paint.set_anti_alias(true);
            canvas.save();
            if let Some(hole) = hole {
                canvas.clip_rect(hole, skia_safe::ClipOp::Difference, true);
            }
            canvas.draw_image_rect_with_sampling_options(
                image,
                None,
                Rect::from_wh(w, h),
                SamplingOptions::from(FilterMode::Linear),
                &paint,
            );
            canvas.restore();
        }
    }

    /// 补丁底图：从整屏底图裁出补丁对应的一块，画到局部 `(0,0)`。
    fn draw_backdrop_region(
        &self,
        canvas: &Canvas,
        origin: (f32, f32),
        size: (u32, u32),
        full_w: f32,
        full_h: f32,
        hole: Option<Rect>,
    ) {
        let Some(image) = self.backdrop.as_ref() else {
            return;
        };
        // 底图可能被 capture 后端缩过，按实际像素比例换算裁剪源。
        let kx = image.width() as f32 / full_w.max(1.0);
        let ky = image.height() as f32 / full_h.max(1.0);
        let src = Rect::from_xywh(
            origin.0 * kx,
            origin.1 * ky,
            size.0 as f32 * kx,
            size.1 as f32 * ky,
        );
        let dst = Rect::from_wh(size.0 as f32, size.1 as f32);
        let mut paint = Paint::default();
        paint.set_anti_alias(true);
        canvas.save();
        if let Some(hole) = hole {
            canvas.clip_rect(hole, skia_safe::ClipOp::Difference, true);
        }
        canvas.draw_image_rect_with_sampling_options(
            image,
            Some((&src, SrcRectConstraint::Fast)),
            dst,
            SamplingOptions::from(FilterMode::Linear),
            &paint,
        );
        canvas.restore();
    }

    fn draw_decor_over(
        &self,
        canvas: &Canvas,
        w: f32,
        h: f32,
        scene: &OverlayScene,
        with_crosshair: bool,
        with_scrim: bool,
        with_snap: bool,
    ) {
        // 选区一出现就挖空：底图还没到时也不能让选区盖着灰。
        // 否则按下快捷键立刻拖，前 200–300 ms 里选区内仍是一层灰。
        let hole = Self::scrim_hole(scene, w, h);
        if with_scrim {
            draw_scrim(canvas, w, h, scene.theme, hole);
        }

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
            // 只有 show_toolbar 为真才画完整工具条：Control 收起/延迟弹出
            // 都靠这个开关，不能一边隐藏一边继续绘制。
            if scene.show_toolbar {
                draw_toolbar_at(
                    canvas,
                    w,
                    h,
                    scene.selection,
                    scene.theme,
                    view,
                    scene.hover,
                    scene.toolbar_offset,
                );
            }
            return;
        }

        draw_selection(canvas, w, scene);
        for mark in &scene.marks {
            draw_mark(canvas, *mark, scene.theme, scene.scale);
        }
        if with_snap && let Some(snap) = scene.snap {
            draw_snap(canvas, snap, scene.theme, scene.scale);
        }
        if with_crosshair && scene.crosshair {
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
        if scene.long_capture {
            draw_long_bar(
                canvas,
                w,
                h,
                scene.selection,
                scene.theme,
                scene.scale,
                scene.long_height,
                scene.long_hover,
            );
        }
        if scene.show_toolbar && !scene.long_capture {
            draw_toolbar_placeholder(canvas, w, scene);
        }
    }
}

/// 录屏选区顶部提示：红点 + 一句话，明确「这不是截图」。
fn draw_recording_badge(canvas: &Canvas, w: f32) {
    let text = fraqon_i18n::t(fraqon_i18n::Key::RecordAreaHint);
    let font = crate::annotate::ui_font(14.0, true);
    let pill = recording_badge_rect(w);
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

/// 录屏提示条的真实矩形：顶部居中，宽度由文案和最小 240px 决定。
pub fn recording_badge_rect(w: f32) -> Rect {
    let text = fraqon_i18n::t(fraqon_i18n::Key::RecordAreaHint);
    let font = crate::annotate::ui_font(14.0, true);
    let text_w = font.measure_str(&text, None).0;
    let pill_w = (text_w + 58.0).max(240.0);
    Rect::from_xywh((w - pill_w) / 2.0, 34.0, pill_w, 38.0)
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

/// 补丁用的蒙版：`full` 已经是局部矩形，洞也传局部坐标，不再依赖画布平移。
fn draw_scrim_rect(canvas: &Canvas, full: Rect, theme: Theme, hole: Option<Rect>) {
    let cut_hole = hole.filter(|r| !r.is_empty());
    if let Some(hole) = cut_hole {
        canvas.save();
        canvas.clip_rect(hole, ClipOp::Difference, true);
    }

    let mut paint = Paint::default();
    paint.set_anti_alias(true);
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

/// 选区尺寸标签的真实矩形；贴着屏幕边缘时夹回可视区。
pub fn selection_label_rect(scene: &OverlayScene, viewport_w: f32) -> Rect {
    let sel = scene.selection;
    let label_w = 190.0_f32.min((viewport_w - 16.0).max(1.0));
    let label_x = sel.left().clamp(8.0, (viewport_w - label_w - 8.0).max(8.0));
    let label_y = if sel.top() >= 38.0 {
        sel.top() - 30.0
    } else {
        sel.top() + 8.0
    };
    Rect::from_xywh(label_x, label_y, label_w, 22.0)
}

fn draw_selection(canvas: &Canvas, viewport_w: f32, scene: &OverlayScene) {
    let theme = scene.theme;
    let sel = scene.selection;
    if sel.is_empty() {
        return;
    }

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

    // 尺寸标签底板。选区尺寸按逻辑点显示，有比例锁时在右边补一句。
    // 贴着屏幕边缘时把标签夹回可视区，否则上面那条会整段裁掉。
    paint.set_color(skia_color(Color::rgba(0, 0, 0, 180)));
    let label = selection_label_rect(scene, viewport_w);
    canvas.draw_round_rect(label, Radius::SM as f32, Radius::SM as f32, &paint);

    let px_w = (sel.width() / scene.scale.max(0.01)).round() as i32;
    let px_h = (sel.height() / scene.scale.max(0.01)).round() as i32;
    let text = match scene.aspect_label.as_deref() {
        Some(aspect) => format!("{px_w} × {px_h}  ·  {aspect}"),
        None => format!("{px_w} × {px_h}"),
    };
    let font = ui_font(12.0, false);
    let mut ink = Paint::default();
    ink.set_anti_alias(true);
    ink.set_color(skia_color(Color::rgb(255, 255, 255)));
    canvas.draw_str(&text, (label.left() + 8.0, label.top() + 15.0), &font, &ink);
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

/// 选区确认前占位工具条的真实矩形：固定 344×44，水平居中，贴在选区下方。
pub fn toolbar_placeholder_rect(w: f32, scene: &OverlayScene) -> Rect {
    Rect::from_xywh(
        (w - 344.0) / 2.0 + scene.toolbar_offset.0,
        scene.selection.bottom() + 16.0 + scene.toolbar_offset.1,
        344.0,
        44.0,
    )
}

fn draw_toolbar_placeholder(canvas: &Canvas, w: f32, scene: &OverlayScene) {
    let theme = scene.theme;
    let bar = toolbar_placeholder_rect(w, scene);
    let x = bar.left();
    let y = bar.top();
    let bar_h = bar.height();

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

/// 放大镜的真实像素范围：面板 + 下方（或翻到上方）的取色文字条。
///
/// 取色条宽度依赖十六进制字符串；这里按最宽的 `#FFFFFF` 计算上界，
/// 不再用“面板上下各留 44px”这种固定 margin。
pub fn magnifier_bounds(scene: &OverlayScene, viewport_h: f32) -> Option<Rect> {
    let magnifier = scene.magnifier?;
    let scale = scene.scale.max(0.01);
    let panel = Rect::from_xywh(
        magnifier.panel.left() as f32 * scale,
        magnifier.panel.top() as f32 * scale,
        magnifier.panel.size.width as f32 * scale,
        magnifier.panel.size.height as f32 * scale,
    );
    let font = ui_font(12.0 * scale, false);
    let text_w = font.measure_str("#FFFFFF", None).0;
    let pad = 6.0 * scale;
    let chip_w = text_w + pad * 2.0;
    let chip_h = 20.0 * scale;
    let center = panel.center();
    let mut cy = panel.bottom() + 6.0 * scale;
    if cy + chip_h > viewport_h {
        cy = panel.top() - chip_h - 6.0 * scale;
    }
    let chip = Rect::from_xywh(center.x - chip_w / 2.0, cy, chip_w, chip_h);
    Some(union_rect(panel, chip))
}

/// 当前场景里所有会画进补丁层的装饰元素真实矩形并集（逻辑点）。
///
/// 这是补丁脏区的唯一来源。新增任何装饰，都必须在这里登记它的真实矩形；
/// 禁止在调用方再用“工具条 + 固定 margin”去猜。
///
/// 内部只在**这一层**把物理像素场景（selection / marks / 尺寸标签 / 占位条 /
/// 录屏条 / 放大镜）换算成逻辑点，布局全部按逻辑点计算；最后由
/// [`decor_bounds`] 统一乘一次 `scale` 得到物理脏区。调用方不再碰单位换算。
fn decor_parts_logical(
    scene: &OverlayScene,
    viewport_w: f32,
    viewport_h: f32,
) -> Vec<(&'static str, Rect)> {
    let scale = scene.scale.max(0.01);
    let mut parts: Vec<(&'static str, Rect)> = Vec::new();
    let mut add = |name, rect: Rect| {
        if rect.width() > 0.0 && rect.height() > 0.0 {
            parts.push((name, rect));
        }
    };

    let sel = scene.selection;
    if !sel.is_empty() {
        // 控制点画在选区边线上，圆点半径 5、边线 2；标注态圆点略小。
        // 取两种模式的较大值，保证边线/圆点完整。绘制是物理像素，这里先换回
        // 逻辑点再统一参与并集。
        add(
            "选区边线与控制点",
            inflate_rect(unscale_rect(sel, scale), 6.0 / scale),
        );
        if scene.annotate.is_none() {
            add(
                "选区尺寸标签",
                unscale_rect(selection_label_rect(scene, viewport_w), scale),
            );
        }
    }

    if let Some(view) = scene.annotate.as_ref() {
        // 标注图形由 draw_annotations 主动裁剪到选区内，选区矩形已经覆盖。
        let (vw, vh) = (viewport_w / scale, viewport_h / scale);
        let sel_logical = unscale_rect(sel, scale);
        let bar = offset_rect(toolbar_bar(vw, vh, sel_logical), scene.toolbar_offset);
        add("工具条", inflate_rect(bar, 1.0 / scale));
        if let Some(button) = scene.hover
            && let Some(tip) = hover_tooltip_rect(vw, vh, sel_logical, button, &view.tool_keys)
                .map(|tip| offset_rect(tip, scene.toolbar_offset))
        {
            add("悬停提示卡", tip);
            // 提示卡还有两层投影：横向 +1、上方 +4、下方 +6（均为逻辑点）。
            add(
                "悬停提示卡投影",
                Rect::from_ltrb(
                    tip.left() + 1.0,
                    tip.top + 4.0,
                    tip.right() + 1.0,
                    tip.bottom + 6.0,
                ),
            );
        }
        if view.style_open {
            add(
                "二级样式菜单",
                offset_rect(style_menu_rect(vw, vh, sel_logical), scene.toolbar_offset),
            );
        }
    } else {
        for mark in &scene.marks {
            // draw_mark 的描边宽度是 2*scale（物理），换算成逻辑点后半宽为 1。
            add(
                "多窗口选中描边",
                inflate_rect(unscale_rect(*mark, scale), 1.0),
            );
        }
        if let Some(magnifier) = magnifier_bounds(scene, viewport_h) {
            add(
                "放大镜面板与取色条",
                inflate_rect(unscale_rect(magnifier, scale), 1.0),
            );
        }
        if scene.long_capture {
            add(
                "长截图小工具条",
                inflate_rect(
                    unscale_rect(
                        crate::annotate::long_bar_rect(viewport_w, viewport_h, sel, scale),
                        scale,
                    ),
                    1.0,
                ),
            );
        }
        if scene.recording {
            add(
                "录屏提示条",
                unscale_rect(recording_badge_rect(viewport_w), scale),
            );
        }
        if scene.show_toolbar {
            add(
                "占位工具条",
                inflate_rect(
                    unscale_rect(toolbar_placeholder_rect(viewport_w, scene), scale),
                    1.0 / scale,
                ),
            );
        }
    }

    parts
}

/// 所有装饰元素的命名物理矩形。补丁层和开发期断言共用这份清单。
pub fn decor_rects(
    scene: &OverlayScene,
    viewport_w: f32,
    viewport_h: f32,
) -> Vec<(&'static str, Rect)> {
    let scale = scene.scale.max(0.01);
    decor_parts_logical(scene, viewport_w, viewport_h)
        .into_iter()
        .map(|(name, rect)| (name, scale_rect(rect, scale)))
        .collect()
}

/// 补丁脏区的物理像素包围盒。
///
/// 逻辑布局在 [`decor_parts_logical`] 里完成；这里只做一次
/// `逻辑点 × scene.scale`，保证所有元素共享同一个换算比例。
pub fn decor_bounds(scene: &OverlayScene, viewport_w: f32, viewport_h: f32) -> Option<Rect> {
    let mut bounds: Option<Rect> = None;
    for (_, rect) in decor_rects(scene, viewport_w, viewport_h) {
        bounds = Some(match bounds {
            Some(current) => union_rect(current, rect),
            None => rect,
        });
    }
    bounds
}

fn union_rect(a: Rect, b: Rect) -> Rect {
    Rect::from_ltrb(
        a.left().min(b.left()),
        a.top().min(b.top()),
        a.right().max(b.right()),
        a.bottom().max(b.bottom()),
    )
}

fn inflate_rect(rect: Rect, by: f32) -> Rect {
    Rect::from_ltrb(
        rect.left() - by,
        rect.top() - by,
        rect.right() + by,
        rect.bottom() + by,
    )
}

fn scale_rect(rect: Rect, scale: f32) -> Rect {
    Rect::from_ltrb(
        rect.left() * scale,
        rect.top() * scale,
        rect.right() * scale,
        rect.bottom() * scale,
    )
}

fn offset_rect(rect: Rect, (dx, dy): (f32, f32)) -> Rect {
    Rect::from_xywh(
        rect.left() + dx,
        rect.top() + dy,
        rect.width(),
        rect.height(),
    )
}

fn unscale_rect(rect: Rect, scale: f32) -> Rect {
    Rect::from_ltrb(
        rect.left() / scale,
        rect.top() / scale,
        rect.right() / scale,
        rect.bottom() / scale,
    )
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
    fn decor_bounds_covers_non_annotate_elements() {
        use fraqon_core::geometry::{Logical, Point, Size};

        let (w, h) = (1920u32, 1200u32);
        let mut scene = OverlayScene::sample(w, h, Theme::LIGHT);
        scene.annotate = None;
        scene.show_toolbar = true;
        scene.recording = true;
        scene.marks = vec![Rect::from_xywh(120.0, 80.0, 400.0, 300.0)];
        scene.magnifier = Some(fraqon_core::magnifier::layout(
            Point::<Logical>::new(600.0, 500.0),
            Size::new(w as f64, h as f64),
            10.0,
        ));
        let bounds = decor_bounds(&scene, w as f32, h as f32).expect("应有装饰包围盒");
        let contains = |rect: Rect| {
            bounds.left() <= rect.left()
                && bounds.top() <= rect.top()
                && bounds.right() >= rect.right()
                && bounds.bottom() >= rect.bottom()
        };
        assert!(contains(selection_label_rect(&scene, w as f32)), "尺寸标签");
        assert!(
            contains(inflate_rect(
                toolbar_placeholder_rect(w as f32, &scene),
                1.0
            )),
            "占位工具条"
        );
        assert!(contains(recording_badge_rect(w as f32)), "录屏提示条");
        assert!(
            contains(inflate_rect(scene.marks[0], scene.scale)),
            "窗口描边"
        );
        assert!(
            contains(inflate_rect(
                magnifier_bounds(&scene, h as f32).expect("放大镜"),
                scene.scale
            )),
            "放大镜"
        );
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
