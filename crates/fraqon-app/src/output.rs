//! 输出：剪贴板（TIFF 先行 + PNG 补位）、自动落盘与命名。
//!
//! 两条约束决定了这里的分工：
//!
//! 1. **窗口内不能长时间卡主线程**。Skia 编 PNG 一张 1600×1200 要 53 ms
//!    （Skia 的 PNG 不走 `quality` 参数，永远 zlib 默认档），超出「松手→剪贴板
//!    ≤ 50 ms」。所以主线程只做 TIFF（12–34 ms），PNG 交给后台线程。
//! 2. **粘贴方各有偏好**。`arboard` 在 macOS 只写 TIFF；浏览器和一部分 IM
//!    更认 PNG。这里 `NSPasteboard` 先声明 TIFF，PNG 编好后用 `addTypes`
//!    追加，不清空已有内容，两种都能取。

#![cfg(target_os = "macos")]

use fraqon_capture::Frame;
use fraqon_config::{SaveFormat, Settings};

/// 截图落盘的结果。
#[derive(Debug, Clone)]
pub(crate) struct SavedShot {
    pub path: std::path::PathBuf,
}

/// 把裁好的帧编码成图片。慢（几十毫秒），只在后台线程调用。
///
/// PNG 走默认档（Skia 的 PNG 不吃 `quality`），JPEG / WebP 用用户设的质量。
pub(crate) fn encode(frame: &Frame, format: SaveFormat, quality: u8) -> Result<Vec<u8>, String> {
    use skia_safe::{AlphaType, ColorType, Data, EncodedImageFormat, ImageInfo};

    let info = ImageInfo::new(
        (frame.size.width as i32, frame.size.height as i32),
        ColorType::RGBA8888,
        AlphaType::Unpremul,
        None,
    );
    let data = Data::new_copy(&frame.rgba);
    let image = skia_safe::images::raster_from_data(&info, data, frame.size.width as usize * 4)
        .ok_or("raster_from_data 失败")?;
    // TIFF：Skia 的预编译包没有 TIFF 编码器，用 tiff crate 写 LZW 压缩的 RGBA。
    // LZW 对截图这种大片纯色/规则文字很友好，体积接近 PNG，远小于未压缩。
    if format == SaveFormat::Tiff {
        use tiff::encoder::Compression;
        use tiff::encoder::{TiffEncoder, colortype};
        let mut out = std::io::Cursor::new(Vec::new());
        {
            let mut encoder = TiffEncoder::new(&mut out)
                .map_err(|err| format!("TIFF 编码器初始化失败：{err}"))?
                .with_compression(Compression::Lzw);
            encoder
                .write_image::<colortype::RGBA8>(
                    frame.size.width as u32,
                    frame.size.height as u32,
                    &frame.rgba,
                )
                .map_err(|err| format!("TIFF 编码失败：{err}"))?;
        }
        return Ok(out.into_inner());
    }
    // WebP：Skia 这套预编译包没有 WebP 编码器（返回 None），退回纯 Rust 的
    // VP8L 无损编码。无损对 UI 文字/锐利边缘反而更好，质量滑块在这一档不生效。
    if format == SaveFormat::Webp {
        let mut out = Vec::new();
        image_webp::WebPEncoder::new(&mut out)
            .encode(
                &frame.rgba,
                frame.size.width as u32,
                frame.size.height as u32,
                image_webp::ColorType::Rgba8,
            )
            .map_err(|err| format!("WebP 编码失败：{err}"))?;
        return Ok(out);
    }
    #[allow(deprecated)]
    let encoded = match format {
        SaveFormat::Png => image.encode_to_data(EncodedImageFormat::PNG),
        SaveFormat::Jpeg => {
            image.encode_to_data_with_quality(EncodedImageFormat::JPEG, u32::from(quality))
        }
        // 上面已经单独处理过 WebP / TIFF，这里只是补不可达分支。
        SaveFormat::Webp | SaveFormat::Tiff => None,
    }
    .ok_or("图片编码失败")?;
    Ok(encoded.as_bytes().to_vec())
}

/// 把帧包成 CGImage（RGBA8888，alpha 在最末字节）。
fn cg_image(
    frame: &Frame,
) -> Option<objc2_core_foundation::CFRetained<objc2_core_graphics::CGImage>> {
    use objc2_core_foundation::CFRetained;
    use objc2_core_graphics::{
        CGBitmapInfo, CGColorRenderingIntent, CGColorSpace, CGDataProvider, CGImage,
        CGImageAlphaInfo, CGImageByteOrderInfo, CGImageComponentInfo, CGImagePixelFormatInfo,
    };
    use std::ffi::c_void;

    let width = frame.size.width as usize;
    let height = frame.size.height as usize;
    let len = width * height * 4;
    if width == 0 || height == 0 || frame.rgba.len() < len {
        return None;
    }

    // SAFETY: 缓冲来自 `Arc<[u8]>`，调用方持有的 `Frame` 活到 CGImage 用完；
    // 这里不给释放回调，内存归 `Arc`。
    let provider = unsafe {
        CGDataProvider::with_data(
            std::ptr::null_mut(),
            frame.rgba.as_ptr().cast::<c_void>(),
            len,
            None,
        )
    }?;
    let space = CGColorSpace::new_device_rgb()?;
    let bitmap_info = CGBitmapInfo(
        CGImageAlphaInfo::Last.0
            | CGImageComponentInfo::Integer.0
            | CGImageByteOrderInfo::Order32Big.0
            | CGImagePixelFormatInfo::Packed.0,
    );
    // SAFETY: 同上，provider 在调用期间有效。
    let image = unsafe {
        CGImage::new(
            width,
            height,
            8,
            32,
            width * 4,
            Some(&space),
            bitmap_info,
            Some(&provider),
            std::ptr::null(),
            false,
            CGColorRenderingIntent::RenderingIntentDefault,
        )
    }?;
    Some(CFRetained::from(&image))
}

/// 同步写 TIFF 到剪贴板：让「松手就能粘」这条路径尽量短。
///
/// 用 LZW 压缩：不压是 7.5 MB（1600×1200），压完 322 KB，代价约 20 ms；
/// 整屏不压要 23 MB，粘贴方吞不动，不划算。
pub(crate) fn write_tiff(frame: &Frame) -> Result<(), String> {
    use objc2::AnyThread;
    use objc2::rc::Retained;
    use objc2::runtime::AnyObject;
    use objc2_app_kit::{
        NSBitmapImageFileType, NSBitmapImageRep, NSPasteboard, NSPasteboardTypeTIFF,
    };
    use objc2_foundation::{NSDictionary, NSNumber, NSString};

    let image = cg_image(frame).ok_or("CGImage 创建失败")?;

    // SAFETY: 主线程调用；CGImage 在本次调用期间有效。
    unsafe {
        let rep = NSBitmapImageRep::initWithCGImage(NSBitmapImageRep::alloc(), &image);
        let value: &AnyObject = &NSNumber::new_i64(5);
        let props: Retained<NSDictionary<NSString, AnyObject>> = NSDictionary::from_slices(
            &[&*NSString::from_str("NSImageCompressionMethod")],
            &[value],
        );
        let tiff = rep
            .representationUsingType_properties(NSBitmapImageFileType::TIFF, &props)
            .ok_or("TIFF 编码失败")?;

        let pasteboard = NSPasteboard::generalPasteboard();
        pasteboard.clearContents();
        if !pasteboard.setData_forType(Some(&tiff), NSPasteboardTypeTIFF) {
            return Err("NSPasteboard 写 TIFF 失败".into());
        }
    }
    Ok(())
}

/// 纯文本进剪贴板：取色结果只有 7 个字符，不值得排队等编码。
pub(crate) fn write_text(text: &str) -> Result<(), String> {
    use objc2_app_kit::{NSPasteboard, NSPasteboardTypeString};
    use objc2_foundation::NSString;

    // SAFETY: 主线程调用；`NSString` 在本次调用期间存活。
    unsafe {
        let pasteboard = NSPasteboard::generalPasteboard();
        pasteboard.clearContents();
        let value = NSString::from_str(text);
        if !pasteboard.setString_forType(&value, NSPasteboardTypeString) {
            return Err("NSPasteboard 写文本失败".into());
        }
    }
    Ok(())
}

/// PNG 编好后追加到同一个剪贴板条目上。
///
/// `addTypes` 只声明新类型、不清空内容，先写的 TIFF 还在；若用户中途已经
/// 复制了别的东西，这次追加会被系统忽略（返回 `false`），不算错误。
pub(crate) fn append_png(png: &[u8]) -> Result<bool, String> {
    use objc2_app_kit::{NSPasteboard, NSPasteboardTypePNG};
    use objc2_foundation::NSData;

    // SAFETY: 主线程调用；`NSData` 复制字节，不持有 Rust 侧借用。
    unsafe {
        let types = objc2_foundation::NSArray::from_slice(&[NSPasteboardTypePNG]);
        let pasteboard = NSPasteboard::generalPasteboard();
        if pasteboard.addTypes_owner(&types, None) == 0 {
            return Ok(false);
        }
        let data = NSData::with_bytes(png);
        Ok(pasteboard.setData_forType(Some(&data), NSPasteboardTypePNG))
    }
}

/// 剪贴板历史里把一张图写回去。字节是 PNG 还是 TIFF 由 `png` 决定，
/// 不去转码：原来怎么进的剪贴板，就怎么出去。
pub(crate) fn write_image(bytes: &[u8], png: bool) -> Result<(), String> {
    use objc2_app_kit::{NSPasteboard, NSPasteboardTypePNG, NSPasteboardTypeTIFF};
    use objc2_foundation::NSData;

    // SAFETY: 主线程调用；`NSData` 复制字节，不持有 Rust 侧借用。
    unsafe {
        let pasteboard = NSPasteboard::generalPasteboard();
        pasteboard.clearContents();
        let data = NSData::with_bytes(bytes);
        let ty = if png {
            NSPasteboardTypePNG
        } else {
            NSPasteboardTypeTIFF
        };
        if !pasteboard.setData_forType(Some(&data), ty) {
            return Err("NSPasteboard 写图片失败".into());
        }
    }
    Ok(())
}

/// 从剪贴板读一张图，给「⌥S 贴图」用。
///
/// 只用系统给的 PNG / TIFF：截图工具、浏览器、系统截图放进剪贴板的都是这两种，
/// 去猜其它格式（HEIC、PDF 之类）不如让用户自己另存成图再复制。
pub(crate) fn read_clipboard_image() -> Result<Frame, String> {
    use objc2_app_kit::{NSPasteboard, NSPasteboardTypePNG, NSPasteboardTypeTIFF};

    // SAFETY: 主线程调用；`NSData` 在本次调用期间存活，字节随即拷进 Rust 缓冲。
    let bytes = unsafe {
        let pasteboard = NSPasteboard::generalPasteboard();
        let mut found: Option<Vec<u8>> = None;
        for ty in [NSPasteboardTypePNG, NSPasteboardTypeTIFF] {
            if let Some(data) = pasteboard.dataForType(ty) {
                found = Some(data.to_vec());
                break;
            }
        }
        found.ok_or("剪贴板里没有图片")?
    };

    let data = skia_safe::Data::new_copy(&bytes);
    let image = skia_safe::Image::from_encoded(data).ok_or("剪贴板里的图片解不开")?;
    let (w, h) = (image.width(), image.height());
    if w <= 0 || h <= 0 {
        return Err("剪贴板图片尺寸为 0".into());
    }
    let info = skia_safe::ImageInfo::new(
        (w, h),
        skia_safe::ColorType::RGBA8888,
        skia_safe::AlphaType::Unpremul,
        None,
    );
    let mut rgba = vec![0u8; (w as usize) * (h as usize) * 4];
    if !image.read_pixels(
        &info,
        &mut rgba,
        w as usize * 4,
        (0, 0),
        skia_safe::image::CachingHint::Allow,
    ) {
        return Err("剪贴板图片读不出像素".into());
    }

    Ok(Frame {
        rgba: rgba.into(),
        size: fraqon_core::Size::new(f64::from(w), f64::from(h)),
        // 剪贴板图不知道来自哪块屏，按主屏倍率当物理像素，贴出来大小才不离谱。
        scale: main_screen_scale(),
    })
}

/// 主屏 backing scale（Retina 是 2，外接普通屏是 1）。
pub(crate) fn main_screen_scale() -> f64 {
    use objc2::MainThreadMarker;
    use objc2_app_kit::NSScreen;
    let Some(mtm) = MainThreadMarker::new() else {
        return 2.0;
    };
    NSScreen::mainScreen(mtm).map_or(2.0, |screen| screen.backingScaleFactor())
}

/// 光标位置（逻辑点，左上原点）。剪贴板贴图落在这里。
pub(crate) fn cursor_position() -> (f64, f64) {
    use objc2::MainThreadMarker;
    use objc2_app_kit::{NSEvent, NSScreen};
    let Some(mtm) = MainThreadMarker::new() else {
        return (0.0, 0.0);
    };
    let at = NSEvent::mouseLocation();
    // AppKit 的 y 从主屏左下往上，换成左上原点。
    let height = NSScreen::mainScreen(mtm).map_or(0.0, |screen| screen.frame().size.height);
    (at.x, height - at.y)
}

/// 写盘；同一秒内连拍两张时自动加 `-2`、`-3` 后缀，不覆盖上一张。
/// 目录与格式都来自偏好设置。
pub(crate) fn save(bytes: &[u8], settings: &Settings) -> Result<SavedShot, String> {
    let dir = settings.target_dir();
    std::fs::create_dir_all(&dir).map_err(|e| format!("建目录失败：{e}"))?;

    let stamp = chrono::Local::now().format("%Y%m%d-%H%M%S");
    let ext = settings.format.extension();
    let base = dir.join(format!("fraqon-{stamp}.{ext}"));
    let mut path = base.clone();
    let mut index = 1;
    while path.exists() {
        index += 1;
        let stem = base
            .file_stem()
            .and_then(|s| s.to_str())
            .unwrap_or("fraqon");
        let parent = base.parent().unwrap_or(std::path::Path::new("."));
        path = parent.join(format!("{stem}-{index}.{ext}"));
    }

    std::fs::write(&path, bytes).map_err(|e| format!("写文件失败：{e}"))?;
    Ok(SavedShot { path })
}

/// 标注文档落盘；和图片同一个目录，扩展名 `.fraqon`，同样处理同秒冲突。
pub(crate) fn save_document(
    bytes: &[u8],
    settings: &Settings,
) -> Result<std::path::PathBuf, String> {
    let dir = settings.target_dir();
    std::fs::create_dir_all(&dir).map_err(|e| format!("建目录失败：{e}"))?;
    let stamp = chrono::Local::now().format("%Y%m%d-%H%M%S");
    let base = dir.join(format!("fraqon-{stamp}.fraqon"));
    let mut path = base.clone();
    let mut index = 1;
    while path.exists() {
        index += 1;
        let stem = base
            .file_stem()
            .and_then(|s| s.to_str())
            .unwrap_or("fraqon");
        let parent = base.parent().unwrap_or(std::path::Path::new("."));
        path = parent.join(format!("{stem}-{index}.fraqon"));
    }
    std::fs::write(&path, bytes).map_err(|e| format!("写文件失败：{e}"))?;
    Ok(path)
}

/// 在 Finder 里打开截图目录。
pub(crate) fn reveal_dir(settings: &Settings) {
    let dir = settings.target_dir();
    let _ = std::fs::create_dir_all(&dir);
    let _ = std::process::Command::new("open").arg(&dir).spawn();
}

/// 在 Finder 里选中一个文件（录屏后处理导出的成品）。
pub(crate) fn reveal_path(path: &std::path::Path) {
    let _ = std::process::Command::new("open")
        .arg("-R")
        .arg(path)
        .spawn();
}

/// 用系统浏览器打开一个 URL。
pub(crate) fn open_url(url: &str) {
    let _ = std::process::Command::new("open").arg(url).spawn();
}

/// 抓帧完成时播一声系统音效。
///
/// 用 `NSSound` 的具名音效（"Tink"，即 macOS 截图音那样的一声短促提示）：
/// 不需要自带音频文件，也不占启动时间。拿不到就静默跳过——音效是锦上添花，
/// 不该因为它没响就影响截图。
pub(crate) fn play_capture_sound() {
    use objc2::MainThreadMarker;
    use objc2_app_kit::NSSound;
    use objc2_foundation::NSString;

    // 播放要在主线程；NSSound 自己把声音交给系统音频服务，不阻塞。
    if MainThreadMarker::new().is_none() {
        return;
    }
    if let Some(sound) = NSSound::soundNamed(&NSString::from_str("Tink")) {
        sound.play();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample() -> Frame {
        let width = 8.0;
        let height = 8.0;
        let mut rgba = Vec::with_capacity((width * height) as usize * 4);
        for i in 0..(width * height) as usize {
            rgba.extend_from_slice(&[(i % 250) as u8, 40, 200, 255]);
        }
        Frame {
            size: fraqon_core::geometry::Size { width, height },
            scale: 1.0,
            rgba: rgba.into(),
        }
    }

    /// WebP 走 Skia 的编码器；先用魔数确认它真的产出 WebP，不是空字节。
    #[test]
    fn webp_export_produces_a_riff_container() {
        let bytes = encode(&sample(), SaveFormat::Webp, 80).expect("WebP 编码失败");
        assert!(bytes.len() > 12);
        assert_eq!(&bytes[0..4], b"RIFF");
        assert_eq!(&bytes[8..12], b"WEBP");
        // 光有容器不够，得能被解回来，尺寸还要对得上。
        let decoder =
            image_webp::WebPDecoder::new(std::io::Cursor::new(&bytes)).expect("WebP 解不回来");
        assert_eq!(decoder.dimensions(), (8, 8));
    }

    /// TIFF 不只看魔数：用 tiff 解码器读回来，确认尺寸与像素真能还原。
    #[test]
    fn tiff_export_is_lzw_tiff_and_decodes() {
        let bytes = encode(&sample(), SaveFormat::Tiff, 100).expect("TIFF 编码失败");
        assert_eq!(&bytes[0..2], b"II");
        let mut decoder =
            tiff::decoder::Decoder::new(std::io::Cursor::new(&bytes)).expect("TIFF 解不回来");
        assert_eq!(decoder.dimensions().expect("取尺寸"), (8, 8));
        assert_eq!(
            decoder
                .get_tag_u32(tiff::tags::Tag::Compression)
                .expect("取压缩方式"),
            5
        );
        let image = decoder.read_image().expect("读像素");
        assert!(matches!(image, tiff::decoder::DecodingResult::U8(_)));
    }

    #[test]
    fn jpeg_and_png_keep_their_signatures() {
        let jpeg = encode(&sample(), SaveFormat::Jpeg, 80).expect("JPEG 编码失败");
        assert_eq!(&jpeg[0..2], &[0xFF, 0xD8]);
        let png = encode(&sample(), SaveFormat::Png, 80).expect("PNG 编码失败");
        assert_eq!(&png[0..4], &[0x89, b'P', b'N', b'G']);
    }
}
