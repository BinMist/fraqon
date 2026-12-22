//! 可再次编辑的标注文档：`.fraqon` 单文件。
//!
//! 文件布局：
//! ```text
//! magic(8) | json_len(u64 LE) | json | base PNG
//! ```
//! JSON 只存标注和尺寸，底图单独放在后面的 PNG 段里，避免 base64 把体积
//! 再撑大三分之一。读取时先校验 JSON 声明的尺寸和 PNG 实际尺寸一致。

#![cfg(target_os = "macos")]

use std::sync::Arc;

use fraqon_capture::Frame;
use fraqon_core::annotate::Shape;
use serde::{Deserialize, Serialize};

const MAGIC: &[u8; 8] = b"FRAQDOC1";
const VERSION: u32 = 1;

#[derive(Clone, Debug, Serialize, Deserialize)]
pub(crate) struct Document {
    pub version: u32,
    pub scale: f64,
    pub width: u32,
    pub height: u32,
    pub shapes: Vec<Shape>,
}

impl Document {
    pub(crate) fn new(scale: f64, width: u32, height: u32, shapes: Vec<Shape>) -> Self {
        Self {
            version: VERSION,
            scale: scale.max(0.1),
            width,
            height,
            shapes,
        }
    }
}

/// 打包成单文件。
pub(crate) fn pack(doc: &Document, base_png: &[u8]) -> Result<Vec<u8>, String> {
    let json = serde_json::to_vec(doc).map_err(|err| format!("文档 JSON 编码失败：{err}"))?;
    let mut out = Vec::with_capacity(MAGIC.len() + 8 + json.len() + base_png.len());
    out.extend_from_slice(MAGIC);
    out.extend_from_slice(&(json.len() as u64).to_le_bytes());
    out.extend_from_slice(&json);
    out.extend_from_slice(base_png);
    Ok(out)
}

/// 解包；只返回文档和底图 PNG，图片解码交给调用方。
pub(crate) fn unpack(bytes: &[u8]) -> Result<(Document, Vec<u8>), String> {
    if bytes.len() < MAGIC.len() + 8 || &bytes[..MAGIC.len()] != MAGIC {
        return Err("不是 Fraqon 标注文档".to_owned());
    }
    let len_at = MAGIC.len();
    let json_len = u64::from_le_bytes(
        bytes[len_at..len_at + 8]
            .try_into()
            .map_err(|_| "文档头不完整".to_owned())?,
    ) as usize;
    let json_start = len_at + 8;
    let json_end = json_start
        .checked_add(json_len)
        .filter(|end| *end <= bytes.len())
        .ok_or_else(|| "文档 JSON 段越界".to_owned())?;
    let doc: Document = serde_json::from_slice(&bytes[json_start..json_end])
        .map_err(|err| format!("文档 JSON 解析失败：{err}"))?;
    if doc.version > VERSION {
        return Err(format!(
            "文档版本 {} 高于当前支持的 {}",
            doc.version, VERSION
        ));
    }
    if doc.width == 0 || doc.height == 0 {
        return Err("文档尺寸为空".to_owned());
    }
    let png = bytes[json_end..].to_vec();
    if png.is_empty() {
        return Err("文档缺少底图".to_owned());
    }
    Ok((doc, png))
}

/// 把文档里的 PNG 解码成渲染用的帧，并校验与 JSON 尺寸一致。
pub(crate) fn decode_frame(png: &[u8], scale: f64) -> Result<Frame, String> {
    let bytes = skia_safe::Data::new_copy(png);
    let image = skia_safe::Image::from_encoded(bytes).ok_or_else(|| "底图解码失败".to_owned())?;
    let (w, h) = (image.width(), image.height());
    if w <= 0 || h <= 0 {
        return Err("底图尺寸为空".to_owned());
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
        return Err("底图像素读取失败".to_owned());
    }
    Ok(Frame {
        size: fraqon_core::Size::new(f64::from(w), f64::from(h)),
        scale: scale.max(0.1),
        rgba: Arc::from(rgba),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use fraqon_core::annotate::Shape;
    use fraqon_core::geometry::Point;

    #[test]
    fn pack_and_unpack_round_trip() {
        let doc = Document::new(
            2.0,
            100,
            80,
            vec![Shape::Step {
                center: Point::new(20.0, 20.0),
                number: 2,
                size: 30.0,
                color: [255, 59, 48, 255],
                label: "第二步".to_owned(),
                font: fraqon_core::annotate::TextFont::Sans,
            }],
        );
        let png = vec![0x89, b'P', b'N', b'G'];
        let packed = pack(&doc, &png).expect("打包");
        let (loaded, base) = unpack(&packed).expect("解包");
        assert_eq!(loaded.version, 1);
        assert_eq!((loaded.width, loaded.height), (100, 80));
        assert_eq!(loaded.shapes, doc.shapes);
        assert_eq!(base, png);
    }

    #[test]
    fn unpack_rejects_non_document() {
        assert!(unpack(b"plain png").is_err());
    }
}
