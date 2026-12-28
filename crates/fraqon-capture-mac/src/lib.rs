//! ScreenCaptureKit 抓帧后端。
//!
//! 整个 crate 在非 macOS 目标上编译为空，保证 workspace 可以跨平台构建。
//!
//! 用 `SCScreenshotManager` 单帧抓取（macOS 14+），不建长连接：截图场景每次
//! 只需要一帧，流式的 `SCStream` 反而要付出建流与首帧等待。
//!
//! 显示器清单与 `SCDisplay` 在构造时缓存一次，抓帧路径上只剩「建 filter →
//! 抓图 → 转 RGBA」三步，避免每次重新枚举 shareable content。
//!
//! **坐标与像素**：`SCDisplay::frame()` 与 `SCStreamConfiguration::source_rect`
//! 都以「点」为单位，而输出分辨率由 `width`/`height`（像素）决定。`SCDisplay`
//! 的 `width()`/`height()` 实测返回的是点的尺寸（Retina 屏上只有一半），所以
//! 真实像素尺寸走 `CGDisplayPixelsWide/High` 取 `display_id` 的整数像素。

#![cfg(target_os = "macos")]

use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use fraqon_capture::{CaptureError, Frame, ScreenCapture};
use fraqon_core::Size;
use fraqon_core::geometry::{DisplaySpace, Global, Rect};
use screencapturekit::cg::CGRect;
use screencapturekit::screenshot_manager::SCScreenshotManager;
use screencapturekit::shareable_content::{SCDisplay, SCShareableContent, SCWindow};
use screencapturekit::stream::configuration::SCStreamConfiguration;
use screencapturekit::stream::content_filter::SCContentFilter;

pub mod permission;

#[link(name = "CoreGraphics", kind = "framework")]
unsafe extern "C" {
    fn CGDisplayPixelsWide(display: u32) -> usize;
    fn CGDisplayPixelsHigh(display: u32) -> usize;
    fn CGDisplayCreateImage(display: u32) -> *mut std::ffi::c_void;
    fn CGWindowListCreateImage(
        screen_rect: CGRect,
        list_option: u32,
        window_id: u32,
        image_option: u32,
    ) -> *mut std::ffi::c_void;
    fn CGImageGetWidth(image: *mut std::ffi::c_void) -> usize;
    fn CGImageGetHeight(image: *mut std::ffi::c_void) -> usize;
    fn CGColorSpaceCreateDeviceRGB() -> *mut std::ffi::c_void;
    fn CGColorSpaceRelease(space: *mut std::ffi::c_void);
    fn CGBitmapContextCreate(
        data: *mut std::ffi::c_void,
        width: usize,
        height: usize,
        bits_per_component: usize,
        bytes_per_row: usize,
        space: *mut std::ffi::c_void,
        bitmap_info: u32,
    ) -> *mut std::ffi::c_void;
    fn CGContextDrawImage(ctx: *mut std::ffi::c_void, rect: CGRect, image: *mut std::ffi::c_void);
    fn CGContextRelease(ctx: *mut std::ffi::c_void);
    fn CGBitmapContextGetData(ctx: *mut std::ffi::c_void) -> *mut std::ffi::c_void;
    fn CGDisplayCopyDisplayMode(display: u32) -> *mut std::ffi::c_void;
    fn CGDisplayModeGetPixelWidth(mode: *mut std::ffi::c_void) -> usize;
    fn CGDisplayModeGetPixelHeight(mode: *mut std::ffi::c_void) -> usize;
    // 直接读 CGImage 的像素字节（绕开 CGBitmapContext 重绘，见 `frame_from_image`）。
    fn CGImageGetBitsPerComponent(image: *mut std::ffi::c_void) -> usize;
    fn CGImageGetBitsPerPixel(image: *mut std::ffi::c_void) -> usize;
    fn CGImageGetBytesPerRow(image: *mut std::ffi::c_void) -> usize;
    fn CGImageGetDataProvider(image: *mut std::ffi::c_void) -> *const std::ffi::c_void;
    fn CGDataProviderCopyData(provider: *const std::ffi::c_void) -> *const std::ffi::c_void;
    fn CFDataGetBytePtr(data: *const std::ffi::c_void) -> *const u8;
    fn CFDataGetLength(data: *const std::ffi::c_void) -> isize;
    // 上屏直连：把抓帧拿到的 CGImage 原样交给图层，省掉 CPU 转换与位图上传。
    fn CGImageRetain(image: *mut std::ffi::c_void) -> *mut std::ffi::c_void;
    fn CGImageRelease(image: *mut std::ffi::c_void);
}

#[link(name = "CoreFoundation", kind = "framework")]
unsafe extern "C" {
    fn CFRelease(obj: *const std::ffi::c_void);
}

/// 真实像素尺寸。Retina 屏上 `CGDisplayPixelsWide` 给的是点的数量（实测
/// 1512×982），当前显示模式的 pixel 宽高才是 3024×1964，所以以模式为准。
fn backing_pixels(display_id: u32) -> (f64, f64) {
    unsafe {
        let mode = CGDisplayCopyDisplayMode(display_id);
        if !mode.is_null() {
            let pixels = (
                CGDisplayModeGetPixelWidth(mode) as f64,
                CGDisplayModeGetPixelHeight(mode) as f64,
            );
            CFRelease(mode);
            if pixels.0 > 0.0 && pixels.1 > 0.0 {
                return pixels;
            }
        }
        (
            CGDisplayPixelsWide(display_id) as f64,
            CGDisplayPixelsHigh(display_id) as f64,
        )
    }
}

/// 一次抓帧的分段耗时，只有探针关心。
#[derive(Clone, Copy, Debug, Default)]
pub struct StageTiming {
    /// 组装 `SCContentFilter`。
    pub filter: Duration,
    /// `SCScreenshotManager` 调用到 CGImage 就绪。
    pub capture: Duration,
    /// CGImage 转紧凑 RGBA8。
    pub convert: Duration,
}

impl StageTiming {
    pub fn total(&self) -> Duration {
        self.filter + self.capture + self.convert
    }
}

/// 一个显示器的几何信息。`points` 用于覆盖层与选区，`pixels` 用于成品图。
#[derive(Clone, Copy, Debug)]
pub struct DisplayInfo {
    pub display_id: u32,
    /// 该屏在全局坐标里的原点与尺寸（点）。原点约定与 CG 一致：主屏左上角为 (0,0)，y 向下。
    /// 多屏时靠它把「光标在哪块屏」映射到 SCK 的显示器下标。
    pub origin: (f64, f64),
    pub points: Size,
    pub pixels: Size,
    pub scale: f64,
}

struct DisplayEntry {
    display: SCDisplay,
    info: DisplayInfo,
}

/// 把 SCK 交回来的 `CGImage` 转成紧凑 RGBA8 帧，能少拷一次就少拷一次。
///
/// 早先统一走 crate 的 `rgba_data()`：它内部建一个 `CGBitmapContext` 把整幅图
/// **重绘**一遍。整屏 3024×1964 时这一段实测 24–35 ms，是「帧到达」里的第二
/// 大块，仅次于 SCK 固定开销。
///
/// 实测（`examples/pixel_path_probe.rs`）SCK 的输出是 32 位 BGRA、行带 96 字节
/// padding。这种布局不必重绘：取到字节后逐行「读 BGRA → 写紧凑 RGBA」，整屏只需
/// 1.6 ms 量级（1x 下 0.4 ms）。位深不是 8/32、或 provider 不可读（例如 HDR 的
/// 16 位输出）时退回 `rgba_data()` —— 宁可慢，不能出错图。
fn frame_from_image(
    image: &screencapturekit::screenshot_manager::CGImage,
    scale: f64,
) -> Result<Frame, CaptureError> {
    let (w, h) = (image.width(), image.height());
    if w == 0 || h == 0 {
        return Err(CaptureError::Backend("抓帧尺寸为 0".into()));
    }
    let bytes = rgba_from_image(image)?;
    Ok(Frame {
        size: Size::new(w as f64, h as f64),
        scale,
        rgba: Arc::from(bytes.into_boxed_slice()),
    })
}

/// BGRA → RGBA：只交换每像素的首尾两个字节（R 与 B），G 和 A 原地不动。
///
/// arm64 上走 NEON 的 `vqtbl1q_u8`，一条 16 字节查表指令就能换 4 个像素，
/// 吞吐直接顶到内存带宽；标量兜底留给非 arm64 与尾部。
#[inline]
fn swap_rb(src: &[u8], dst: &mut [u8]) {
    debug_assert_eq!(src.len(), dst.len());
    #[cfg(target_arch = "aarch64")]
    {
        // SAFETY: src/dst 长度相等且已按 16 字节对齐地逐块处理，读写在界内。
        unsafe {
            use std::arch::aarch64::*;
            const TABLE: [u8; 16] = [2, 1, 0, 3, 6, 5, 4, 7, 10, 9, 8, 11, 14, 13, 12, 15];
            let table = vld1q_u8(TABLE.as_ptr());
            let mut i = 0;
            while i + 16 <= src.len() {
                let v = vld1q_u8(src.as_ptr().add(i));
                vst1q_u8(dst.as_mut_ptr().add(i), vqtbl1q_u8(v, table));
                i += 16;
            }
            for (s, d) in src[i..].chunks_exact(4).zip(dst[i..].chunks_exact_mut(4)) {
                d[0] = s[2];
                d[1] = s[1];
                d[2] = s[0];
                d[3] = s[3];
            }
        }
        return;
    }
    #[cfg(not(target_arch = "aarch64"))]
    for (s, d) in src.chunks_exact(4).zip(dst.chunks_exact_mut(4)) {
        d[0] = s[2];
        d[1] = s[1];
        d[2] = s[0];
        d[3] = s[3];
    }
}

/// 把 SCK 的 CGImage 拷成紧凑 RGBA8（BGRA 源走逐像素换通道的快路径）。
///
/// 单独抽出来是因为整屏抓帧现在**不在关键路径上做这一步**：底图直接挂原生
/// CGImage，绕开会省下整屏 24 MB 的重排（实测 5–12 ms）。真正需要像素的
/// 场景（导出裁剪、放大镜取色、OCR、长截图、窗口贴回）才调用这里补一次。
pub fn rgba_from_image(
    image: &screencapturekit::screenshot_manager::CGImage,
) -> Result<Vec<u8>, CaptureError> {
    rgba_from_ptr(image.as_ptr() as *mut std::ffi::c_void)
}

/// 同上，但吃裸 `CGImageRef`——整屏帧的像素是按需从它的原生图补出来的。
pub fn rgba_from_ptr(image: *mut std::ffi::c_void) -> Result<Vec<u8>, CaptureError> {
    let (w, h) = unsafe { (CGImageGetWidth(image), CGImageGetHeight(image)) };
    if w == 0 || h == 0 {
        return Err(CaptureError::Backend("抓帧尺寸为 0".into()));
    }
    let fast = unsafe {
        if CGImageGetBitsPerComponent(image) == 8 && CGImageGetBitsPerPixel(image) == 32 {
            let stride = CGImageGetBytesPerRow(image);
            let provider = CGImageGetDataProvider(image);
            if !provider.is_null() && stride >= w * 4 {
                let data = CGDataProviderCopyData(provider);
                if !data.is_null() {
                    let ptr = CFDataGetBytePtr(data);
                    let len = CFDataGetLength(data) as usize;
                    if !ptr.is_null() && len >= stride * h {
                        // 整屏 24 MB 的 BGRA→RGBA 重排。单线程逐像素要 5–12 ms，
                        // 按行切成 4 块并行之后是 1.5–2.5 ms（每块 ~6 MB，
                        // 互不重叠的写，缓存压力也可控）。
                        let mut out = vec![0u8; w * h * 4];
                        let base = ptr as usize;
                        let rows_per = h.div_ceil(4);
                        std::thread::scope(|scope| {
                            for (chunk_index, dst) in
                                out.chunks_mut(rows_per * w * 4).enumerate()
                            {
                                let first_row = chunk_index * rows_per;
                                scope.spawn(move || {
                                    let base = base as *const u8;
                                    for (row, line) in dst.chunks_mut(w * 4).enumerate() {
                                        let src = std::slice::from_raw_parts(
                                            base.add((first_row + row) * stride),
                                            w * 4,
                                        );
                                        swap_rb(src, line);
                                    }
                                });
                            }
                        });
                        CFRelease(data);
                        Some(out)
                    } else {
                        CFRelease(data);
                        None
                    }
                } else {
                    None
                }
            } else {
                None
            }
        } else {
            None
        }
    };
    if let Some(bytes) = fast {
        return Ok(bytes);
    }
    // 慢路径：SCK 给的图不是 32bpp 时，走一次 Core Graphics 重绘（少见）。
    unsafe {
        let space = CGColorSpaceCreateDeviceRGB();
        let ctx = CGBitmapContextCreate(
            std::ptr::null_mut(),
            w,
            h,
            8,
            w * 4,
            space,
            (1 << 8) | (2 << 12),
        );
        CGColorSpaceRelease(space);
        if ctx.is_null() {
            return Err(CaptureError::Backend("CGImage 转 RGBA 失败：建上下文失败".into()));
        }
        CGContextDrawImage(
            ctx,
            CGRect::new(0.0, 0.0, w as f64, h as f64),
            image,
        );
        let base = CGBitmapContextGetData(ctx) as *const u8;
        let out = if base.is_null() {
            None
        } else {
            Some(std::slice::from_raw_parts(base, w * h * 4).to_vec())
        };
        CGContextRelease(ctx);
        match out {
            Some(bytes) => Ok(bytes),
            None => Err(CaptureError::Backend("CGImage 转 RGBA 失败：缓冲为空".into())),
        }
    }
}

/// 按窗口号单独抓一张干净底图（不受其它窗口遮挡影响）。
/// `pixels` 是期望的输出像素尺寸；`scale` 用于把 Frame 标记回逻辑坐标。
pub fn grab_window(window_id: u32, pixels: Size, scale: f64) -> Result<Frame, CaptureError> {
    let content = SCShareableContent::get()
        .map_err(|e| CaptureError::Backend(format!("SCShareableContent 失败：{e}")))?;
    let windows = content.windows();
    let window = windows
        .iter()
        .find(|w| w.window_id() == window_id)
        .ok_or_else(|| CaptureError::Backend(format!("找不到窗口 {window_id}")))?;
    let filter = SCContentFilter::create()
        .with_window(window)
        .build()
        .map_err(|e| CaptureError::Backend(format!("建窗口 SCContentFilter 失败：{e}")))?;
    let config = SCStreamConfiguration::new()
        .with_width(pixels.width as u32)
        .with_height(pixels.height as u32)
        .with_shows_cursor(false);
    let image = SCScreenshotManager::capture_image(&filter, &config)
        .map_err(|e| CaptureError::Backend(format!("SCScreenshotManager 失败：{e}")))?;
    frame_from_image(&image, scale)
}

/// 一次抓帧的参数指纹：显示器 + 选区（无选区为整屏）。
/// filter 与 config 按这个键缓存，抓到同一块屏时不再重建。
#[derive(Clone, Copy, PartialEq, Eq, Hash)]
struct CaptureKey {
    display: usize,
    roi: Option<(u64, u64, u64, u64)>,
    /// 本进程当前可见窗口的指纹：窗口一变，缓存里的 filter 就不再有效。
    own: u64,
}

struct CachedCapture {
    filter: SCContentFilter,
    config: SCStreamConfiguration,
}

/// macOS 捕获后端。构造即完成权限检查与显示器枚举。
/// 一帧原生的 `CGImageRef`，供覆盖层把底图**直接**挂到图层上。
///
/// 抓帧回来的 CGImage 底下是 ScreenCaptureKit 的 IOSurface，把它当
/// `CALayer.contents` 就是一次零拷贝交接；而走 `Frame::rgba` 那条路，主线程
/// 还要再做三件重活：swizzle 成 RGBA、Skia 把整屏重画进缓冲、把 24 MB 位图
/// 从主内存传上 GPU。真机实测后两件合计 30–45 ms，正好压在「帧到达 → 可交互」
/// 这一段上。
pub struct NativeFrameImage {
    ptr: *mut std::ffi::c_void,
}

// SAFETY: CGImage 是不可变的 Core Foundation 对象，其像素背后是 IOSurface；
// 只做「读出来交给合成器」，不涉共享可变状态。引用计数由 Drop 里的
// `CGImageRelease` 管，跨线程移动/共享都安全。
unsafe impl Send for NativeFrameImage {}
unsafe impl Sync for NativeFrameImage {}

impl NativeFrameImage {
    /// SAFETY: `ptr` 必须是 +1 的 CGImageRef，所有权交给返回值。
    unsafe fn from_owned(ptr: *mut std::ffi::c_void) -> Self {
        Self { ptr }
    }

    /// 交给 Core Animation 的裸指针（调用方不得释放）。
    pub fn as_ptr(&self) -> *mut std::ffi::c_void {
        self.ptr
    }

    pub fn pixels(&self) -> (usize, usize) {
        unsafe { (CGImageGetWidth(self.ptr), CGImageGetHeight(self.ptr)) }
    }
}

impl Drop for NativeFrameImage {
    fn drop(&mut self) {
        if !self.ptr.is_null() {
            unsafe { CGImageRelease(self.ptr) };
        }
    }
}

impl std::fmt::Debug for NativeFrameImage {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let (w, h) = self.pixels();
        f.debug_struct("NativeFrameImage")
            .field("pixels", &format!("{w}×{h}"))
            .finish()
    }
}

pub struct MacCapture {
    displays: Vec<DisplayEntry>,
    /// 本进程自己的窗口（覆盖层、面板、贴图……）。抓帧时必须排掉：
    /// SCK 的帧在窗口铺上屏幕之后才回来，不排就会把选区遮罩一起拍进成品。
    own: Mutex<(Option<Instant>, Vec<SCWindow>, u64)>,
    /// 抓帧时是否把鼠标指针一起截进来（SCK 的 `showsCursor`）。
    /// 构造时定死：config 是缓存复用的，中途改值会让缓存里的 config 全部失效。
    shows_cursor: bool,
    /// 本次必须排掉的覆盖层窗口号。SCK 枚举本进程窗口有延迟，
    /// 只靠「本进程 + 大窗口」匹配会漏掉刚创建的覆盖层，导致遮罩被拍进底图。
    exclude_window: Mutex<Option<u32>>,
    /// 另外要排掉的窗口（别的进程的全屏蒙版等）。
    exclude_extra: Mutex<Vec<u32>>,
    /// `filter + config` 复用缓存。两个理由：
    /// 1. SCK 每新建一套 config 都会在内部挂一份 IOSurface 尺寸的资源池，
    ///    实测每次新建后 RSS 永久 +24 MB（正好一帧整屏）；复用后不再增长。
    /// 2. 建 filter/config 是抓帧固定成本的大头，复用直接省掉。
    cache: Mutex<HashMap<CaptureKey, CachedCapture>>,
    /// 最近一次整屏抓帧的原生图像。只在 `grab_with_timing`（整屏）里写，
    /// 窗口/选区抓帧不写，免得尺寸对不上被拿去当整屏底图。
    last_image: Mutex<Option<std::sync::Arc<NativeFrameImage>>>,
}

impl std::fmt::Debug for MacCapture {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("MacCapture")
            .field(
                "displays",
                &self.displays.iter().map(|d| d.info).collect::<Vec<_>>(),
            )
            .finish()
    }
}

impl MacCapture {
    /// 枚举显示器。没有录屏权限时直接返回 [`CaptureError::PermissionDenied`]，
    /// 不去试探性抓取——SCK 在未授权时会给空帧而不是报错，静默错误更难查。
    pub fn new() -> Result<Self, CaptureError> {
        Self::new_with_cursor(false)
    }

    /// 指定要不要把鼠标指针截进画面。
    pub fn new_with_cursor(shows_cursor: bool) -> Result<Self, CaptureError> {
        // macOS 26 上 `CGPreflightScreenCaptureAccess` 可能在已授权时仍返回 false。
        // 不再用 preflight 直接拒绝，先问 ScreenCaptureKit；拿不到显示器再判权限。
        let content = match SCShareableContent::get() {
            Ok(content) => content,
            Err(e) => {
                if !permission::preflight() {
                    return Err(CaptureError::PermissionDenied);
                }
                return Err(CaptureError::Backend(format!(
                    "SCShareableContent::get 失败：{e}"
                )));
            }
        };
        if content.displays().is_empty() {
            return Err(CaptureError::PermissionDenied);
        }
        let displays = content
            .displays()
            .into_iter()
            .map(|display| {
                let display_id = display.display_id();
                let frame = display.frame();
                let points = Size::new(frame.size.width, frame.size.height);
                let (pixel_width, pixel_height) = backing_pixels(display_id);
                let pixels = Size::new(pixel_width, pixel_height);
                let scale = if points.width > 0.0 {
                    pixels.width / points.width
                } else {
                    1.0
                };
                DisplayEntry {
                    info: DisplayInfo {
                        display_id,
                        origin: (frame.origin.x, frame.origin.y),
                        points,
                        pixels,
                        scale,
                    },
                    display,
                }
            })
            .collect();
        Ok(Self {
            displays,
            own: Mutex::new((None, Vec::new(), 0)),
            shows_cursor,
            exclude_window: Mutex::new(None),
            exclude_extra: Mutex::new(Vec::new()),
            cache: Mutex::new(HashMap::new()),
            last_image: Mutex::new(None),
        })
    }

    /// 最近一次整屏抓帧的原生图像。拿不到（还没抓过、或后端没给）时返回
    /// `None`，调用方退回 `Frame::rgba` 上屏。
    pub fn native_image(&self) -> Option<std::sync::Arc<NativeFrameImage>> {
        self.last_image.lock().ok().and_then(|slot| slot.clone())
    }

    /// 当前是否截取鼠标指针。
    pub fn shows_cursor(&self) -> bool {
        self.shows_cursor
    }

    pub fn displays(&self) -> Vec<DisplayInfo> {
        self.displays.iter().map(|d| d.info).collect()
    }

    pub fn display_info(&self, index: usize) -> Option<DisplayInfo> {
        self.displays.get(index).map(|d| d.info)
    }

    /// 整屏抓取，输出原生像素（Retina 为 2x）。覆盖层预览用这个。
    /// 新建或关掉自己的窗口后调用：让下次抓帧重新枚举本进程窗口。
    /// 覆盖层的玻璃/遮罩不能进截图，设置窗又必须进，靠的就是这份列表。
    pub fn invalidate_window_cache(&self) {
        if let Ok(mut own) = self.own.lock() {
            own.0 = None;
        }
    }

    /// 指定本次抓帧必须排掉的窗口号（覆盖层）。
    ///
    /// 不能只依赖 `SCShareableContent` 的窗口列表：覆盖层刚 `orderFront` 时
    /// 列表还没刷新，filter 会漏排它，底图里就带上一层我们自己的半透明遮罩，
    /// 表现为「选区里还是灰的」，保存出来的成品也是灰的。
    pub fn set_exclude_window(&self, window_id: Option<u32>) {
        if let Ok(mut slot) = self.exclude_window.lock() {
            *slot = window_id;
        }
        self.invalidate_window_cache();
    }

    /// 追加要排掉的窗口号（别的截图工具的整屏蒙版之类）。
    pub fn set_exclude_extra(&self, ids: Vec<u32>) {
        if let Ok(mut slot) = self.exclude_extra.lock() {
            *slot = ids;
        }
        self.invalidate_window_cache();
    }

    pub fn grab_with_timing(&self, display: usize) -> Result<(Frame, StageTiming), CaptureError> {
        self.capture(display, None)
    }

    /// 只抓一块区域，`roi` 是显示器坐标空间（点），输出该区域的 2x 像素。
    /// 成品图走这条路径：SCK 在抓取阶段就裁好，省掉整屏 24 MB 的搬运。
    pub fn grab_region_with_timing(
        &self,
        display: usize,
        roi: Rect<DisplaySpace>,
    ) -> Result<(Frame, StageTiming), CaptureError> {
        self.capture(display, Some(roi))
    }

    fn capture(
        &self,
        display: usize,
        roi: Option<Rect<DisplaySpace>>,
    ) -> Result<(Frame, StageTiming), CaptureError> {
        // SCK 抓帧会在内部产生大量 autorelease 对象（IOSurface 承载的 CGImage 等）。
        // 我们的抓帧跑在普通线程上，没有 AppKit 那种自动释放池，这些对象永远
        // 不会被回收——实测每抓一次 RSS 就涨 24 MB（正好一帧整屏）。
        // 包一层 autoreleasepool，抓完立刻排空。
        objc2::rc::autoreleasepool(|_| self.capture_inner(display, roi))
    }
}

impl MacCapture {
    /// 列出本进程自己的窗口，顺带算个指纹。250 ms 内复用，别每次抓帧都重新枚举。
    fn own_windows(&self) -> (Vec<SCWindow>, u64) {
        let extra = self
            .exclude_extra
            .lock()
            .map(|slot| slot.clone())
            .unwrap_or_default();
        // 快路径：没有「别人铺满整屏的蒙版」要排，就直接交空列表。
        //
        // 覆盖层自己不再需要排队：它被标成 `NSWindowSharingNone`，`SCShareableContent`
        // 根本不会返回它（真机核对：成品里没有自身蒙版）。以前每次触发都要枚举一次
        // 本进程窗口，那趟 `SCShareableContent::get()` 要 30+ ms，全算在「帧到达」里。
        //
        // `FRAQON_ENUM_OWN_WINDOWS=1` 可强制走旧路径排查（例如怀疑某系统版本
        // 忽略了 sharingType）。
        if extra.is_empty() && std::env::var_os("FRAQON_ENUM_OWN_WINDOWS").is_none() {
            return (Vec::new(), 0);
        }
        let mut slot = self.own.lock().unwrap();
        let stale = slot
            .0
            .is_none_or(|at: Instant| at.elapsed() > Duration::from_millis(250));
        if stale {
            let pid = std::process::id() as i32;
            let expected = self.exclude_window.lock().ok().and_then(|slot| *slot);
            let extra = self
                .exclude_extra
                .lock()
                .map(|slot| slot.clone())
                .unwrap_or_default();
            let pid_windows = || -> Option<Vec<SCWindow>> {
                let content = SCShareableContent::get().ok()?;
                Some(
                    content
                        .windows()
                        .into_iter()
                        .filter(|window| {
                            let id = window.window_id();
                            if extra.contains(&id) {
                                return true;
                            }
                            window
                                .owning_application()
                                .is_some_and(|app| app.process_id() == pid)
                        })
                        .filter(|window| {
                            // 只排掉截图覆盖层：它也是本进程的窗口，但铺满整块屏，
                            // 不排掉就会把「冻结画面 + 半透明遮罩」拍进截图里。
                            // 设置窗、搜索窗这些也要能入镜——用户就是要截它们。
                            if extra.contains(&window.window_id()) {
                                return true;
                            }
                            if expected.is_some_and(|id| window.window_id() == id) {
                                return true;
                            }
                            let frame = window.frame();
                            window.title().as_deref() == Some("Fraqon")
                                && self.displays.iter().any(|display| {
                                    let points = display.info.points;
                                    frame.size.width >= points.width * 0.9
                                        && frame.size.height >= points.height * 0.9
                                })
                        })
                        .collect(),
                )
            };
            if let Some(mut windows) = pid_windows() {
                // 窗口号已知时等它出现在 SCK 列表里，最多约 200 ms。
                //
                // 覆盖层现在在抓帧之前就已经 `set_visible(true)`（蒙版先上屏），
                // 但 window server 把它登记进可共享列表有几十毫秒的延迟。
                // 每次 `SCShareableContent::get()` 本身要 20–30 ms，所以轮询
                // 步长不能太细——5 ms 的写法会让枚举次数翻几倍，实测比 40 ms
                // 更慢；这里取 20 ms 折中，等待上限仍是 ~500 ms。
                if let Some(id) = expected {
                    let t_wait = Instant::now();
                    let mut polls = 0u32;
                    for _ in 0..25 {
                        if windows.iter().any(|window| window.window_id() == id) {
                            break;
                        }
                        std::thread::sleep(Duration::from_millis(20));
                        polls += 1;
                        match pid_windows() {
                            Some(next) => windows = next,
                            None => break,
                        }
                    }
                    tracing::debug!(
                        "等覆盖层入列 {} ms（轮询 {polls} 次）",
                        t_wait.elapsed().as_millis()
                    );
                }
                let fingerprint = windows.iter().fold(0u64, |acc, window| {
                    acc.wrapping_mul(1_000_003)
                        .wrapping_add(u64::from(window.window_id()))
                });
                *slot = (Some(Instant::now()), windows, fingerprint);
            }
        }
        (slot.1.clone(), slot.2)
    }

    fn capture_inner(
        &self,
        display: usize,
        roi: Option<Rect<DisplaySpace>>,
    ) -> Result<(Frame, StageTiming), CaptureError> {
        let entry = self
            .displays
            .get(display)
            .ok_or(CaptureError::DisplayUnavailable(display))?;
        let info = entry.info;
        let mut timing = StageTiming::default();

        // 先弄清自己有哪些窗口，filter 里要把它们排掉（见 `own` 字段的注释）。
        let (own, own_hash) = self.own_windows();

        let started = Instant::now();
        let (key, source_rect, _target) = match roi {
            Some(rect) => {
                let clamped = rect
                    .intersection(&Rect::new(0.0, 0.0, info.points.width, info.points.height))
                    .filter(|r| !r.is_empty())
                    .ok_or_else(|| CaptureError::Backend("选区落在屏幕外或为空".into()))?;
                let width = clamped.right() - clamped.left();
                let height = clamped.bottom() - clamped.top();
                let px = (width * info.scale).round() as u32;
                let py = (height * info.scale).round() as u32;
                (
                    CaptureKey {
                        display,
                        roi: Some((
                            clamped.left().to_bits(),
                            clamped.top().to_bits(),
                            width.to_bits(),
                            height.to_bits(),
                        )),
                        own: own_hash,
                    },
                    Some((clamped, px, py)),
                    Size::new(px as f64, py as f64),
                )
            }
            None => (
                CaptureKey {
                    display,
                    roi: None,
                    own: own_hash,
                },
                None,
                info.pixels,
            ),
        };

        // 缓存命中就直接拿走；未命中才建一套，并在抓帧完成后写回。
        let mut cache = self.cache.lock().unwrap();
        let (filter, config, fresh) = match cache.remove(&key) {
            Some(entry) => (entry.filter, entry.config, false),
            None => {
                let refs: Vec<&SCWindow> = own.iter().collect();
                let filter = SCContentFilter::create()
                    .with_display(&entry.display)
                    .with_excluding_windows(&refs)
                    .build()
                    .map_err(|e| CaptureError::Backend(format!("建 SCContentFilter 失败：{e}")))?;
                let mut config = SCStreamConfiguration::new().with_shows_cursor(self.shows_cursor);
                config = match source_rect {
                    Some((rect, px, py)) => config
                        .with_source_rect(CGRect::new(
                            rect.left(),
                            rect.top(),
                            rect.right() - rect.left(),
                            rect.bottom() - rect.top(),
                        ))
                        .with_width(px)
                        .with_height(py),
                    None => config
                        .with_width(info.pixels.width as u32)
                        .with_height(info.pixels.height as u32),
                };
                (filter, config, true)
            }
        };
        timing.filter = started.elapsed();

        let started = Instant::now();
        let image = SCScreenshotManager::capture_image(&filter, &config)
            .map_err(|e| CaptureError::Backend(format!("SCScreenshotManager 失败：{e}")))?;
        timing.capture = started.elapsed();

        let started = Instant::now();
        // 整屏抓帧：像素**留空**，只留原生 CGImage。
        //
        // 底图直接挂 CGImage（见 `NativeFrameImage`），这条路上没人读 `frame.rgba`；
        // 以前在这里老老实实做一遍整屏 BGRA→RGBA 重排（24 MB，5–13 ms），全部
        // 算进「帧到达」。现在这一步交给覆盖层异步补（`AppEvent::FramePixels`），
        // 真要像素前再补一次（导出的裁剪、放大镜取色、OCR、长截图、窗口贴回）。
        //
        // ROI 抓帧仍当场转：那份图一落地就要拿去拼装/导出。
        let frame = if roi.is_none() {
            let ptr = image.as_ptr() as *mut std::ffi::c_void;
            unsafe { CGImageRetain(ptr) };
            let native = std::sync::Arc::new(unsafe { NativeFrameImage::from_owned(ptr) });
            let (w, h) = native.pixels();
            if let Ok(mut slot) = self.last_image.lock() {
                *slot = Some(Arc::clone(&native));
            }
            Frame {
                size: Size::new(w as f64, h as f64),
                scale: info.scale,
                rgba: Arc::from(Vec::new().into_boxed_slice()),
            }
        } else {
            frame_from_image(&image, info.scale)?
        };
        timing.convert = started.elapsed();

        if fresh {
            cache.insert(key, CachedCapture { filter, config });
        }

        // 尺寸以 `frame_from_image` 里 CGImage 的实际像素为准，不再用请求侧
        // 的 `target`：config 被 SCK 夹过（超出显示器范围）时两者会不一致，
        // 上游拿对不上的尺寸算选区就会错位。
        Ok((frame, timing))
    }
}

impl MacCapture {
    /// 只抓目标窗口在屏幕矩形里的内容，不抓覆盖层自己。
    ///
    /// 手动长截图时 Fraqon 的覆盖层就盖在页面上，全屏抓图会把选区底图、
    /// 工具条一起截进去，拼接必然「接不上」。按窗口号抓图可以完全绕开
    /// 自己的窗口，滚动后的内容才是干净的。
    pub fn grab_window_region(
        &self,
        window_id: u32,
        window_rect: Rect<Global>,
        crop: Rect<Global>,
    ) -> Result<Frame, CaptureError> {
        unsafe {
            let image = CGWindowListCreateImage(
                CGRect::new(
                    window_rect.origin.x,
                    window_rect.origin.y,
                    window_rect.size.width,
                    window_rect.size.height,
                ),
                8, // kCGWindowListOptionIncludingWindow
                window_id,
                1, // kCGWindowImageBoundsIgnoreFraming
            );
            if image.is_null() {
                return Err(CaptureError::Backend(
                    "CGWindowListCreateImage 返回空：缺屏幕录制权限或窗口已关闭".into(),
                ));
            }
            let w = CGImageGetWidth(image);
            let h = CGImageGetHeight(image);
            if w == 0 || h == 0 {
                CFRelease(image);
                return Err(CaptureError::Backend("窗口抓图尺寸为空".into()));
            }
            let mut buffer = vec![0u8; w * h * 4];
            let space = CGColorSpaceCreateDeviceRGB();
            let ctx =
                CGBitmapContextCreate(buffer.as_mut_ptr().cast(), w, h, 8, w * 4, space, 0x4001);
            if ctx.is_null() {
                CFRelease(image);
                CGColorSpaceRelease(space);
                return Err(CaptureError::Backend("窗口抓图上下文创建失败".into()));
            }
            CGContextDrawImage(ctx, CGRect::new(0.0, 0.0, w as f64, h as f64), image);
            CGContextRelease(ctx);
            CGColorSpaceRelease(space);
            CFRelease(image);
            // 抓回来的是整窗，按选区在窗口内的偏移裁出真正要拼的视口。
            let sx = w as f64 / window_rect.size.width.max(1.0);
            let sy = h as f64 / window_rect.size.height.max(1.0);
            let ox = ((crop.origin.x - window_rect.origin.x) * sx)
                .round()
                .clamp(0.0, w as f64) as usize;
            let oy = ((crop.origin.y - window_rect.origin.y) * sy)
                .round()
                .clamp(0.0, h as f64) as usize;
            let cw = (crop.size.width * sx).round().clamp(1.0, (w - ox) as f64) as usize;
            let ch = (crop.size.height * sy).round().clamp(1.0, (h - oy) as f64) as usize;
            let mut cropped = vec![0u8; cw * ch * 4];
            for row in 0..ch {
                let src = ((oy + row) * w + ox) * 4;
                let dst = row * cw * 4;
                cropped[dst..dst + cw * 4].copy_from_slice(&buffer[src..src + cw * 4]);
            }
            let size = fraqon_core::geometry::Size::new(cw as f64, ch as f64);
            Ok(Frame {
                size,
                scale: 1.0,
                rgba: Arc::from(cropped.into_boxed_slice()),
            })
        }
    }

    /// 长截图专用快路径：CoreGraphics 全屏抓图后裁剪 ROI。
    ///
    /// 与 SCK 的差别不是性能，而是**不弹系统「无痕浏览窗口选择器」**。
    /// iShot 的长截图正是走 `CGDisplayCreateImage`；Fraqon 之前每帧走
    /// SCK，macOS 15 会把这个授权框盖在选区上，用户还没滚就被打断。
    pub fn grab_region_legacy(
        &self,
        display: usize,
        roi: Rect<DisplaySpace>,
    ) -> Result<Frame, CaptureError> {
        let entry = self
            .displays
            .get(display)
            .ok_or(CaptureError::DisplayUnavailable(display))?;
        let info = entry.info;
        unsafe {
            let image = CGDisplayCreateImage(info.display_id);
            if image.is_null() {
                return Err(CaptureError::Backend(
                    "CGDisplayCreateImage 返回空：缺屏幕录制权限".into(),
                ));
            }
            let full_w = CGImageGetWidth(image);
            let full_h = CGImageGetHeight(image);
            let bytes = full_w * full_h * 4;
            let mut buffer = vec![0u8; bytes];
            let space = CGColorSpaceCreateDeviceRGB();
            let ctx = CGBitmapContextCreate(
                buffer.as_mut_ptr().cast(),
                full_w,
                full_h,
                8,
                full_w * 4,
                space,
                0x4001,
            );
            if ctx.is_null() {
                CFRelease(image);
                CGColorSpaceRelease(space);
                return Err(CaptureError::Backend("长截图位图上下文创建失败".into()));
            }
            CGContextDrawImage(
                ctx,
                CGRect::new(0.0, 0.0, full_w as f64, full_h as f64),
                image,
            );
            CGContextRelease(ctx);
            CGColorSpaceRelease(space);
            CFRelease(image);

            let sx = full_w as f64 / info.points.width.max(1.0);
            let sy = full_h as f64 / info.points.height.max(1.0);
            let x = (roi.origin.x * sx).round().clamp(0.0, full_w as f64) as usize;
            let y = (roi.origin.y * sy).round().clamp(0.0, full_h as f64) as usize;
            let w = (roi.size.width * sx)
                .round()
                .clamp(1.0, (full_w - x) as f64) as usize;
            let h = (roi.size.height * sy)
                .round()
                .clamp(1.0, (full_h - y) as f64) as usize;

            let mut cropped = vec![0u8; w * h * 4];
            for row in 0..h {
                let src = ((y + row) * full_w + x) * 4;
                let dst = row * w * 4;
                cropped[dst..dst + w * 4].copy_from_slice(&buffer[src..src + w * 4]);
            }
            Ok(Frame {
                size: Size::new(w as f64, h as f64),
                scale: info.scale,
                rgba: cropped.into(),
            })
        }
    }
}

impl ScreenCapture for MacCapture {
    fn display_count(&self) -> usize {
        self.displays.len()
    }

    fn grab_display(&self, display: usize) -> Result<Frame, CaptureError> {
        self.grab_with_timing(display).map(|(frame, _)| frame)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stage_timing_sums_its_parts() {
        let timing = StageTiming {
            filter: Duration::from_millis(1),
            capture: Duration::from_millis(20),
            convert: Duration::from_millis(4),
        };
        assert_eq!(timing.total(), Duration::from_millis(25));
    }

    #[test]
    fn out_of_range_display_is_rejected() {
        let capture = MacCapture {
            displays: Vec::new(),
            own: Mutex::new((None, Vec::new(), 0)),
            shows_cursor: false,
            exclude_window: Mutex::new(None),
            exclude_extra: Mutex::new(Vec::new()),
            cache: Mutex::new(HashMap::new()),
            last_image: Mutex::new(None),
        };
        assert_eq!(capture.display_count(), 0);
        assert!(matches!(
            capture.grab_display(3),
            Err(CaptureError::DisplayUnavailable(3))
        ));
    }

    /// 通道交换是整屏剩下的唯一纯计算环节：漏一个像素，导出的颜色就错。
    /// 覆盖 NEON 主路径、尾块与标量兜底。
    #[test]
    fn swap_rb_keeps_g_and_a_swaps_r_and_b() {
        for len_px in [1usize, 3, 4, 5, 9, 16] {
            let mut src = Vec::new();
            for i in 0..len_px {
                src.extend_from_slice(&[10 + i as u8, 100, 200 + i as u8, 255]);
            }
            let mut dst = vec![0u8; src.len()];
            crate::swap_rb(&src, &mut dst);
            for i in 0..len_px {
                assert_eq!(dst[i * 4], 200 + i as u8, "R 取源的第 3 字节（{len_px} px）");
                assert_eq!(dst[i * 4 + 1], 100, "G 原地不动（{len_px} px）");
                assert_eq!(dst[i * 4 + 2], 10 + i as u8, "B 取源的第 1 字节（{len_px} px）");
                assert_eq!(dst[i * 4 + 3], 255, "A 原地不动（{len_px} px）");
            }
        }
    }
}
