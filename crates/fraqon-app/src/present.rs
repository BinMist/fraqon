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
    CGBitmapInfo, CGColorRenderingIntent, CGColorSpace, CGDataProvider, CGImage, CGImageAlphaInfo,
    CGImageByteOrderInfo, CGImageComponentInfo, CGImagePixelFormatInfo,
};
use objc2_quartz_core::{
    CABasicAnimation, CALayer, CAMediaTiming, CAMediaTimingFunction, CATransaction,
};
use winit::raw_window_handle::{HasWindowHandle, RawWindowHandle};
use winit::window::Window;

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
        let layer = CALayer::new();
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
            contents_scale,
        })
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
        // 图层 frame 是隐式可动画属性；不关掉会跟窗口 frame 分两拍落地，
        // 看起来就是「框先缩、图后缩」。
        CATransaction::begin();
        CATransaction::setDisableActions(true);
        self.layer.setContentsScale(contents_scale);
        self.layer.setFrame(self.root.bounds());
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

    /// 把当前缓冲提交给图层。
    pub(crate) fn present(&self) {
        let len = self.buffer.len() * std::mem::size_of::<u32>();
        // SAFETY: 缓冲在 `Presenter` 生命周期内恒定且不移动（Vec 只在 resize 时换，
        // resize 会重建 CGImage）；释放回调留空，因为内存由我们自己持有。
        let provider = unsafe {
            CGDataProvider::with_data(
                std::ptr::null_mut(),
                self.buffer.as_ptr().cast::<c_void>(),
                len,
                None,
            )
        };
        let Some(provider) = provider else {
            tracing::error!("CGDataProvider 创建失败");
            return;
        };

        let Some(space) = CGColorSpace::new_device_rgb() else {
            return;
        };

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
                self.width as usize,
                self.height as usize,
                8,
                32,
                self.width as usize * 4,
                Some(&space),
                bitmap_info,
                Some(&provider),
                std::ptr::null(),
                false,
                CGColorRenderingIntent::RenderingIntentDefault,
            )
        };
        let Some(image) = image else {
            tracing::error!("CGImage 创建失败");
            return;
        };

        // 图层默认带 0.25 s 的 contents 淡入动画，必须关掉，否则覆盖层会「闪一下」。
        CATransaction::begin();
        CATransaction::setDisableActions(true);
        // SAFETY: CGImage 是 CALayer.contents 的合法类型；图层会 retain 它，
        // 这里交出去的引用只需要在这次调用期间有效。
        unsafe {
            let obj: &objc2::runtime::AnyObject = objc2_core_foundation::CFRetained::as_ptr(&image)
                .cast::<objc2::runtime::AnyObject>()
                .as_ref();
            self.layer.setContents(Some(obj));
        }
        CATransaction::commit();
    }

    /// 收尾：把图层内容清掉，别让已经销毁的窗口留一张整屏图。
    pub(crate) fn clear(&self) {
        CATransaction::begin();
        CATransaction::setDisableActions(true);
        // SAFETY: contents 只是对象引用，传 None 即清空。
        unsafe { self.layer.setContents(None) };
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
