//! 屏幕捕获抽象层。
//!
//! 业务代码只依赖 [`ScreenCapture`]，不感知平台。真实实现在
//! `fraqon-capture-mac`（ScreenCaptureKit）与 `fraqon-capture-win`
//! （Windows.Graphics.Capture），通过 [`backend::create`] 装配。

use std::sync::Arc;

use fraqon_core::Size;

pub mod backend;

/// 一帧屏幕内容，物理像素、RGBA8、紧凑排列。
#[derive(Clone, Debug)]
pub struct Frame {
    /// 物理像素尺寸，不是逻辑点。
    pub size: Size,
    /// 该屏的 backing scale factor。
    pub scale: f64,
    /// `size.width * size.height * 4` 字节，`Arc` 便于零拷贝共享给渲染层。
    pub rgba: Arc<[u8]>,
}

impl Frame {
    pub fn byte_len(&self) -> usize {
        self.rgba.len()
    }

    pub fn expected_byte_len(&self) -> usize {
        (self.size.width.max(0.0) * self.size.height.max(0.0) * 4.0) as usize
    }

    /// 缓冲长度与声明尺寸是否自洽。抓帧后立刻校验，能挡住绝大多数后端适配 bug。
    pub fn is_consistent(&self) -> bool {
        self.byte_len() == self.expected_byte_len()
    }
}

#[derive(Debug, thiserror::Error)]
pub enum CaptureError {
    #[error("screen recording permission denied")]
    PermissionDenied,
    #[error("display {0} is not available")]
    DisplayUnavailable(usize),
    #[error("capture backend error: {0}")]
    Backend(String),
}

/// 屏幕捕获后端。实现必须可跨线程共享，抓帧发生在独立线程。
pub trait ScreenCapture: Send + Sync {
    /// 当前可捕获的显示器数量。
    fn display_count(&self) -> usize;

    /// 抓取指定显示器当前的一帧。
    fn grab_display(&self, display: usize) -> Result<Frame, CaptureError>;
}

#[cfg(test)]
mod tests {
    use super::*;

    fn frame(w: f64, h: f64, bytes: usize) -> Frame {
        Frame {
            size: Size::new(w, h),
            scale: 2.0,
            rgba: vec![0u8; bytes].into(),
        }
    }

    #[test]
    fn consistent_frame_matches_byte_length() {
        assert!(frame(100.0, 50.0, 100 * 50 * 4).is_consistent());
    }

    #[test]
    fn truncated_frame_is_detected() {
        assert!(!frame(100.0, 50.0, 100 * 50 * 4 - 1).is_consistent());
    }
}
