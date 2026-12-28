//! 覆盖层上屏：自持像素缓冲 + 自持 `CGImage`，直接挂到 `CALayer.contents`。
//!
//! 为什么不用 `softbuffer`（见 `docs/adr/0002-overlay-present-path.md`）：
//! 它的 macOS 后端每次 `present()` 都 `vec![0; w*h]` 新分配一整屏，再通过
//! `CGDataProvider` 挂到图层上。实测每次会话进程 `phys_footprint` 永久 +23.7 MB
//! （3024×1964 一整屏），十次会话线性涨到 491 MB，常驻托盘应用扛不住。
//!
//! 这里的做法是：
//! 1. 像素缓冲只分配一次，随窗口尺寸重建；
//! 2. `CGDataProvider` 直接引用这块缓冲，释放回调留空——内存归 `Presenter` 管；
//! 3. 每帧新建的只是 `CGImage` 头部（KB 级），图层 retains 它，旧的自然释放。
//!
//! 注意：像素写入与 `present()` 必须在同一线程顺序执行（这里都在主线程的
//! `RedrawRequested` 里），否则 Core Animation 可能合成到半帧。

#![cfg(target_os = "macos")]

use std::ffi::c_void;

use objc2::MainThreadMarker;
use objc2::rc::Retained;
use objc2_core_graphics::{
    CGBitmapInfo, CGColor, CGColorRenderingIntent, CGColorSpace, CGDataProvider, CGImage,
    CGImageAlphaInfo, CGImageByteOrderInfo, CGImageComponentInfo, CGImagePixelFormatInfo,
};
use objc2_quartz_core::{
    CABasicAnimation, CALayer, CAMediaTiming, CAMediaTimingFunction, CATransaction,
};
use winit::raw_window_handle::{HasWindowHandle, RawWindowHandle};
use winit::window::Window;

/// 吸附高亮的 12 根细线：4 条边框 + 8 条角刻线。
///
/// 这些线交给合成器移动，不再为悬停窗口往 CPU 画整窗透明补丁。
struct SnapLayers {
    border: [Retained<CALayer>; 4],
    arms: [Retained<CALayer>; 8],
}

/// 一块常驻像素缓冲 + 挂到图层上的能力。
pub(crate) struct Presenter {
    /// 挂在窗口根图层下的子图层。不直接写 view 自己的 layer：
    /// view-controlled layer 的 contents 由 AppKit 管，写进去会被覆盖（softbuffer 也这么做）。
    layer: Retained<CALayer>,
    root: Retained<CALayer>,
    width: u32,
    height: u32,
    /// BGRA8888（小端内存即 BGRX），与 Skia 的 `ColorType::BGRA8888` 对齐。
    buffer: Vec<u32>,
    /// 可选的第二层：截图覆盖层的装饰层。底图留在 `layer` 上不动，
    /// 每次鼠标移动只更新这一层，避免整屏底图反复缩放。
    decor_layer: Option<Retained<CALayer>>,
    decor_buffer: Vec<u32>,
    /// 小区域补丁层：只承载鼠标变化那块的「底图 + 蒙版 + 装饰」。
    patch_layer: Option<Retained<CALayer>>,
    patch_buffer: Vec<u32>,
    patch_size: (u32, u32),
    /// 十字辅助线交给两个 1px 图层的 frame 移动，不再整屏重绘。
    cross_v: Option<Retained<CALayer>>,
    cross_h: Option<Retained<CALayer>>,
    /// 吸附高亮线层；悬停整窗时也不需要整屏补丁。
    snap_layers: Option<SnapLayers>,
    /// 底图与像素尺寸的比值（Retina 上是 2.0），`contentsScale` 用它。
    contents_scale: f64,
}

// SAFETY: `CALayer` 只在主线程使用；`Presenter` 由 App 独占持有，
// 不会跨线程移动（App 本身活在事件循环主线程上）。
unsafe impl Send for Presenter {}

impl Presenter {
    /// 绑定窗口的图层。`winit` 的 macOS 窗口是 layer-backed 的，取 view 的 layer 即可。
    pub(crate) fn new(
        window: &Window,
        width: u32,
        height: u32,
        contents_scale: f64,
    ) -> Option<Self> {
        let root = window_layer(window)?;
        // 让根图层真正透明：长截图选区要透出下面的实时页面，
        // 根图层若被标成不透明，透明像素会按黑底合成。
        root.setOpaque(false);
        let layer = CALayer::new();
        layer.setOpaque(false);
        layer.setAnchorPoint(objc2_core_foundation::CGPoint::new(0.0, 0.0));
        // 压在任何非渲染子图层（比如毛玻璃材质层）之上；它们用默认的 0。
        layer.setZPosition(1.0);
        layer.setGeometryFlipped(true);
        layer.setContentsScale(contents_scale);
        layer.setFrame(root.bounds());
        root.addSublayer(&layer);
        Some(Self {
            layer,
            root,
            width,
            height,
            buffer: vec![0; (width as usize) * (height as usize)],
            decor_layer: None,
            decor_buffer: Vec::new(),
            patch_layer: None,
            patch_buffer: Vec::new(),
            patch_size: (0, 0),
            cross_v: None,
            cross_h: None,
            snap_layers: None,
            contents_scale,
        })
    }

    /// 给覆盖层加第二层装饰层。底图层保持静态，装饰层每次只画选区框、
    /// 蒙版、工具栏等小内容。
    pub(crate) fn enable_decor(&mut self) {
        if self.decor_layer.is_some() {
            return;
        }
        let layer = CALayer::new();
        layer.setAnchorPoint(objc2_core_foundation::CGPoint::new(0.0, 0.0));
        // 压在底图层之上；毛玻璃材质层 zPosition 仍是 0。
        layer.setZPosition(2.0);
        layer.setGeometryFlipped(true);
        layer.setContentsScale(self.contents_scale);
        layer.setFrame(self.root.bounds());
        self.root.addSublayer(&layer);
        self.decor_buffer = vec![0; (self.width as usize) * (self.height as usize)];
        self.decor_layer = Some(layer);

        let patch = CALayer::new();
        patch.setAnchorPoint(objc2_core_foundation::CGPoint::new(0.0, 0.0));
        patch.setZPosition(3.0);
        patch.setGeometryFlipped(true);
        patch.setContentsScale(self.contents_scale);
        patch.setHidden(true);
        self.root.addSublayer(&patch);
        self.patch_layer = Some(patch);

        let white = CGColor::new_srgb(1.0, 1.0, 1.0, 70.0 / 255.0);
        for (which, vertical) in [(0, true), (1, false)] {
            let line = CALayer::new();
            line.setAnchorPoint(objc2_core_foundation::CGPoint::new(0.0, 0.0));
            line.setZPosition(4.0);
            line.setGeometryFlipped(true);
            line.setContentsScale(self.contents_scale);
            line.setBackgroundColor(Some(&white));
            line.setHidden(true);
            self.root.addSublayer(&line);
            if which == 0 && vertical {
                self.cross_v = Some(line);
            } else {
                self.cross_h = Some(line);
            }
        }

        let line = || {
            let layer = CALayer::new();
            layer.setAnchorPoint(objc2_core_foundation::CGPoint::new(0.0, 0.0));
            layer.setZPosition(2.5);
            layer.setGeometryFlipped(true);
            layer.setHidden(true);
            self.root.addSublayer(&layer);
            layer
        };
        self.snap_layers = Some(SnapLayers {
            border: std::array::from_fn(|_| line()),
            arms: std::array::from_fn(|_| line()),
        });
    }

    /// 装饰层缓冲；调用时自动建层。
    pub(crate) fn decor_buffer_mut(&mut self) -> &mut [u32] {
        self.enable_decor();
        &mut self.decor_buffer
    }

    /// 补丁层缓冲：尺寸就是脏区，返回的切片正好 `w*h`。
    pub(crate) fn patch_buffer_mut(&mut self, width: u32, height: u32) -> &mut [u32] {
        self.enable_decor();
        let len = width as usize * height as usize;
        if self.patch_size != (width, height) || self.patch_buffer.len() != len {
            self.patch_size = (width, height);
            self.patch_buffer.resize(len, 0);
        }
        &mut self.patch_buffer
    }

    /// 只提交脏区。图层 frame 跟着换，旧补丁位置随图层移动自然消失。
    ///
    /// frame 和 contents 必须在**同一个** CATransaction 里提交。分开提交时
    /// Core Animation 会先用新 frame 拉伸旧补丁一帧，拖动选区时看起来就是
    /// 截图内容在闪动/拉丝。
    pub(crate) fn present_patch(&mut self, x: u32, y: u32, width: u32, height: u32) {
        self.enable_decor();
        let scale = self.contents_scale.max(1.0);
        let Some(image) = self.layer_image(&self.patch_buffer, width, height) else {
            return;
        };
        CATransaction::begin();
        CATransaction::setDisableActions(true);
        if let Some(layer) = self.patch_layer.as_ref() {
            layer.setFrame(objc2_core_foundation::CGRect::new(
                objc2_core_foundation::CGPoint::new(x as f64 / scale, y as f64 / scale),
                objc2_core_foundation::CGSize::new(width as f64 / scale, height as f64 / scale),
            ));
            layer.setContentsScale(self.contents_scale);
            // SAFETY: CGImage 是 CALayer.contents 的合法类型；图层会 retain 它，
            // 这里交出去的引用只需要在本次调用期间有效。
            unsafe {
                let obj: &objc2::runtime::AnyObject =
                    objc2_core_foundation::CFRetained::as_ptr(&image)
                        .cast::<objc2::runtime::AnyObject>()
                        .as_ref();
                layer.setContents(Some(obj));
            }
            layer.setHidden(false);
        }
        CATransaction::commit();
    }

    pub(crate) fn hide_patch(&self) {
        if let Some(layer) = self.patch_layer.as_ref() {
            CATransaction::begin();
            CATransaction::setDisableActions(true);
            layer.setHidden(true);
            CATransaction::commit();
        }
    }

    /// 十字线只改两个 1px 图层的 frame，不产生像素上传。
    pub(crate) fn update_crosshair(&self, visible: bool, cursor: (f32, f32), viewport: (u32, u32)) {
        let scale = self.contents_scale.max(1.0);
        CATransaction::begin();
        CATransaction::setDisableActions(true);
        if let Some(v) = self.cross_v.as_ref() {
            v.setHidden(!visible);
            if visible {
                v.setFrame(objc2_core_foundation::CGRect::new(
                    objc2_core_foundation::CGPoint::new(cursor.0 as f64 / scale, 0.0),
                    objc2_core_foundation::CGSize::new(1.0 / scale, viewport.1 as f64 / scale),
                ));
            }
        }
        if let Some(h) = self.cross_h.as_ref() {
            h.setHidden(!visible);
            if visible {
                h.setFrame(objc2_core_foundation::CGRect::new(
                    objc2_core_foundation::CGPoint::new(0.0, cursor.1 as f64 / scale),
                    objc2_core_foundation::CGSize::new(viewport.0 as f64 / scale, 1.0 / scale),
                ));
            }
        }
        CATransaction::commit();
    }

    /// 更新吸附高亮：只改 12 个细线图层的 frame/颜色，不上传像素。
    pub(crate) fn update_snap(&mut self, snap: Option<[u32; 4]>, accent: (u8, u8, u8)) {
        self.enable_decor();
        let Some(layers) = self.snap_layers.as_ref() else {
            return;
        };
        let Some([x, y, w, h]) = snap else {
            CATransaction::begin();
            CATransaction::setDisableActions(true);
            for layer in layers.border.iter().chain(layers.arms.iter()) {
                layer.setHidden(true);
            }
            CATransaction::commit();
            return;
        };
        let scale = self.contents_scale.max(1.0);
        let (l, t) = (x as f64 / scale, y as f64 / scale);
        let (r, b) = ((x + w) as f64 / scale, (y + h) as f64 / scale);
        let border = 2.0;
        let arm_width = 4.0;
        let arm = (f64::from(w.min(h)) * 0.08).clamp(8.0 * scale, 24.0 * scale) / scale;
        let color = CGColor::new_srgb(
            f64::from(accent.0) / 255.0,
            f64::from(accent.1) / 255.0,
            f64::from(accent.2) / 255.0,
            200.0 / 255.0,
        );
        let solid = CGColor::new_srgb(
            f64::from(accent.0) / 255.0,
            f64::from(accent.1) / 255.0,
            f64::from(accent.2) / 255.0,
            1.0,
        );

        let set = |layer: &CALayer, x: f64, y: f64, w: f64, h: f64, color: &CGColor| {
            layer.setHidden(false);
            layer.setBackgroundColor(Some(color));
            layer.setFrame(objc2_core_foundation::CGRect::new(
                objc2_core_foundation::CGPoint::new(x, y),
                objc2_core_foundation::CGSize::new(w, h),
            ));
        };
        CATransaction::begin();
        CATransaction::setDisableActions(true);
        set(
            &layers.border[0],
            l,
            t - border / 2.0,
            r - l,
            border,
            &color,
        );
        set(
            &layers.border[1],
            l,
            b - border / 2.0,
            r - l,
            border,
            &color,
        );
        set(
            &layers.border[2],
            l - border / 2.0,
            t,
            border,
            b - t,
            &color,
        );
        set(
            &layers.border[3],
            r - border / 2.0,
            t,
            border,
            b - t,
            &color,
        );
        let corners = [
            (l, t - arm_width / 2.0, arm, arm_width, true),
            (l - arm_width / 2.0, t, arm_width, arm, false),
            (r - arm, t - arm_width / 2.0, arm, arm_width, true),
            (r - arm_width / 2.0, t, arm_width, arm, false),
            (l, b - arm_width / 2.0, arm, arm_width, true),
            (l - arm_width / 2.0, b - arm, arm_width, arm, false),
            (r - arm, b - arm_width / 2.0, arm, arm_width, true),
            (r - arm_width / 2.0, b - arm, arm_width, arm, false),
        ];
        for (index, (x, y, w, h, _)) in corners.into_iter().enumerate() {
            set(&layers.arms[index], x, y, w, h, &solid);
        }
        CATransaction::commit();
    }

    /// 尺寸变了就重建缓冲（少见，只在窗口重排时发生）。
    pub(crate) fn resize(&mut self, width: u32, height: u32, contents_scale: f64) {
        if width == self.width && height == self.height {
            return;
        }
        self.width = width;
        self.height = height;
        self.contents_scale = contents_scale;
        // 缩放时尺寸每帧都在变：复用容量，别每次重新分配一整块再清零。
        let len = width as usize * height as usize;
        if self.buffer.len() < len {
            self.buffer.reserve(len - self.buffer.len());
        }
        self.buffer.resize(len, 0);
        if self.decor_layer.is_some() {
            self.decor_buffer.resize(len, 0);
        }
        // 图层 frame 是隐式可动画属性；不关掉会跟窗口 frame 分两拍落地，
        // 看起来就是「框先缩、图后缩」。
        CATransaction::begin();
        CATransaction::setDisableActions(true);
        self.layer.setContentsScale(contents_scale);
        self.layer.setFrame(self.root.bounds());
        if let Some(decor) = self.decor_layer.as_ref() {
            decor.setContentsScale(contents_scale);
            decor.setFrame(self.root.bounds());
        }
        for line in [self.cross_v.as_ref(), self.cross_h.as_ref()]
            .into_iter()
            .flatten()
        {
            line.setContentsScale(contents_scale);
            line.setFrame(self.root.bounds());
        }
        CATransaction::commit();
    }

    /// 整层不透明度。贴图窗用它做「半透明贴纸」：一次设置，不用逐像素乘 alpha。
    pub(crate) fn set_opacity(&self, opacity: f32) {
        CATransaction::begin();
        CATransaction::setDisableActions(true);
        self.layer.setOpacity(opacity.clamp(0.0, 1.0));
        CATransaction::commit();
    }

    pub(crate) fn buffer_mut(&mut self) -> &mut [u32] {
        &mut self.buffer
    }

    /// 跟窗口真实几何对齐：图层 frame 必须在摆位之后重新量一次。
    ///
    /// 无边框面板是在创建时就把图层挂上去的，那时 `view.bounds()` 往往还是
    /// 0×0；之后 AppKit 改窗口 frame 不会顺手改子图层 frame，图层就一直
    /// 零尺寸——窗口在、背景在，内容一片空白。
    pub(crate) fn sync(&mut self, width: u32, height: u32, contents_scale: f64) {
        if width != self.width || height != self.height {
            self.resize(width, height, contents_scale);
        }
        let bounds = self.root.bounds();
        CATransaction::begin();
        CATransaction::setDisableActions(true);
        self.layer.setFrame(bounds);
        self.layer.setContentsScale(self.contents_scale);
        self.layer
            .setPosition(objc2_core_foundation::CGPoint::new(0.0, 0.0));
        if let Some(decor) = self.decor_layer.as_ref() {
            decor.setFrame(bounds);
            decor.setContentsScale(self.contents_scale);
            decor.setPosition(objc2_core_foundation::CGPoint::new(0.0, 0.0));
        }
        CATransaction::commit();
    }

    /// 从上方 `distance` 点处滑入：直接给内容图层挂 Core Animation。
    ///
    /// 以前是在 `RedrawRequested` 里逐帧重画整窗，位移靠 CPU 算；窗口铺满
    /// 屏宽时每帧都要重画几 MB 透明像素，掉帧就体现成「下落一顿一顿」。
    /// 图层位移交给合成器后，滑入期间不需要再出 CPU 帧，稳定跟住刷新率。
    pub(crate) fn slide_in_from_top(&self, distance: f64, duration: f64) {
        // 用 transform 而不是 position：每帧 `sync` 会重设 position，
        // 动画挂在 transform 上就不会被鼠标移动触发的重绘打断。
        let key_path = objc2_foundation::NSString::from_str("transform.translation.y");
        let anim = CABasicAnimation::animationWithKeyPath(Some(&key_path));
        let from = objc2_foundation::NSNumber::numberWithDouble(-distance);
        let to = objc2_foundation::NSNumber::numberWithDouble(0.0);
        // SAFETY: 两个值都是 `NSNumber`，与图层位移的期望类型一致。
        unsafe {
            anim.setFromValue(Some(&from));
            anim.setToValue(Some(&to));
        }
        anim.setDuration(duration);
        // 与原来的「先快后慢」对齐：起步快、尾部缓。
        anim.setTimingFunction(Some(&CAMediaTimingFunction::functionWithControlPoints(
            0.16, 1.0, 0.3, 1.0,
        )));
        let key = objc2_foundation::NSString::from_str("fraqon-shelf-slide");
        self.layer.addAnimation_forKey(&anim, Some(&key));
    }

    /// 把当前缓冲提交给底图层。覆盖层之外的面板也走这里。
    pub(crate) fn present(&self) {
        self.present_layer(&self.layer, &self.buffer);
    }

    /// 底图缓冲的像素尺寸（物理像素）。
    pub(crate) fn base_size(&self) -> (u32, u32) {
        (self.width, self.height)
    }

    /// 直接把原生 CGImage 挂成底图层内容。
    ///
    /// 走这条路的整屏图底下是 IOSurface，合成器可以零拷贝取用；作为对照，
    /// 走 `present()` 那条路是「Skia 把 24 MB 重画进 CPU 缓冲 + 主线程把位图
    /// 传上 GPU」，真机上后者要 25–30 ms。
    ///
    /// # Safety 前提
    /// `image` 必须是本次会话仍然有效的 `CGImageRef`；图层会 retain 它，
    /// 调用方随后释放自己那份是安全的。
    pub(crate) fn present_base_native(&self, image: *mut std::ffi::c_void) {
        if image.is_null() {
            return;
        }
        // SAFETY: 见函数文档；CGImageRef 与 AnyObject 布局一致，`contents`
        // 接受 CF 对象引用。
        let obj: &objc2::runtime::AnyObject =
            unsafe { &*image.cast::<objc2::runtime::AnyObject>() };
        CATransaction::begin();
        CATransaction::setDisableActions(true);
        // SAFETY: contents 是 CGImage 的合法位置，图层会 retain。
        unsafe { self.layer.setContents(Some(obj)) };
        let t_commit = std::time::Instant::now();
        CATransaction::commit();
        tracing::debug!("原生底图上屏：commit {} µs", t_commit.elapsed().as_micros());
    }

    /// 提交装饰层。底图层内容保持不变，合成器把两层叠在一起。
    pub(crate) fn present_decor(&self) {
        let Some(layer) = self.decor_layer.as_ref() else {
            return;
        };
        self.present_layer(layer, &self.decor_buffer);
    }

    fn present_layer(&self, layer: &CALayer, buffer: &[u32]) {
        self.present_layer_image(layer, buffer, self.width, self.height);
    }

    fn layer_image(
        &self,
        buffer: &[u32],
        width: u32,
        height: u32,
    ) -> Option<objc2_core_foundation::CFRetained<CGImage>> {
        let len = buffer.len() * std::mem::size_of::<u32>();
        // SAFETY: 缓冲在 `Presenter` 生命周期内恒定且不移动（Vec 只在 resize 时换，
        // resize 会重建 CGImage）；释放回调留空，因为内存由我们自己持有。
        let provider = unsafe {
            CGDataProvider::with_data(
                std::ptr::null_mut(),
                buffer.as_ptr().cast::<c_void>(),
                len,
                None,
            )
        };
        let provider = provider?;

        let space = CGColorSpace::new_device_rgb()?;

        // BGRA8888（小端序内存里是 B,G,R,A）+ premultiplied first。
        // 这里必须带 alpha：截图本身是不透明的，但贴图和下拉面板有透明区域，
        // 用 `NoneSkipFirst` 会让透明像素按黑底上屏，圆角外就是一块黑方块。
        let bitmap_info = CGBitmapInfo(
            CGImageAlphaInfo::PremultipliedFirst.0
                | CGImageComponentInfo::Integer.0
                | CGImageByteOrderInfo::Order32Little.0
                | CGImagePixelFormatInfo::Packed.0,
        );

        // SAFETY: provider 指向的缓冲在本次提交期间有效；`CGImage::new` 会 retain provider。
        let image = unsafe {
            CGImage::new(
                width as usize,
                height as usize,
                8,
                32,
                width as usize * 4,
                Some(&space),
                bitmap_info,
                Some(&provider),
                std::ptr::null(),
                false,
                CGColorRenderingIntent::RenderingIntentDefault,
            )
        };
        let image = image?;

        Some(image)
    }

    fn present_layer_image(&self, layer: &CALayer, buffer: &[u32], width: u32, height: u32) {
        let t_image = std::time::Instant::now();
        let Some(image) = self.layer_image(buffer, width, height) else {
            tracing::error!("补丁图层 CGImage 创建失败");
            return;
        };
        let build = t_image.elapsed();

        // 图层默认带 0.25 s 的 contents 淡入动画，必须关掉，否则覆盖层会「闪一下」。
        CATransaction::begin();
        CATransaction::setDisableActions(true);
        // SAFETY: CGImage 是 CALayer.contents 的合法类型；图层会 retain 它，
        // 这里交出去的引用只需要在这次调用期间有效。
        unsafe {
            let obj: &objc2::runtime::AnyObject = objc2_core_foundation::CFRetained::as_ptr(&image)
                .cast::<objc2::runtime::AnyObject>()
                .as_ref();
            layer.setContents(Some(obj));
        }
        let t_commit = std::time::Instant::now();
        CATransaction::commit();
        tracing::debug!(
            "图层上屏 {}×{}：建图 {} µs，commit {} µs",
            width,
            height,
            build.as_micros(),
            t_commit.elapsed().as_micros()
        );
    }

    /// 收尾：把图层内容清掉，别让已经销毁的窗口留一张整屏图。
    pub(crate) fn clear(&self) {
        CATransaction::begin();
        CATransaction::setDisableActions(true);
        // SAFETY: contents 只是对象引用，传 None 即清空。
        unsafe {
            self.layer.setContents(None);
            if let Some(decor) = self.decor_layer.as_ref() {
                decor.setContents(None);
            }
            if let Some(patch) = self.patch_layer.as_ref() {
                patch.setContents(None);
            }
            if let Some(v) = self.cross_v.as_ref() {
                v.setContents(None);
            }
            if let Some(h) = self.cross_h.as_ref() {
                h.setContents(None);
            }
        }
        CATransaction::commit();
    }
}

fn window_layer(window: &Window) -> Option<Retained<CALayer>> {
    let handle = window.window_handle().ok()?;
    let RawWindowHandle::AppKit(handle) = handle.as_raw() else {
        return None;
    };
    let _mtm = MainThreadMarker::new()?;
    // SAFETY: ns_view 由 winit 提供，窗口在本调用期间存活；AppKit 调用都在主线程。
    unsafe {
        let view = &*handle.ns_view.as_ptr().cast::<objc2_app_kit::NSView>();
        view.setWantsLayer(true);
        let layer = view.layer();
        match layer.as_ref() {
            Some(layer) => tracing::debug!(
                "图层就绪 {:?}，opaque={}",
                layer.bounds().size,
                layer.isOpaque()
            ),
            None => tracing::error!("view.layer() 为 None，覆盖层无法上屏"),
        }
        layer
    }
}
