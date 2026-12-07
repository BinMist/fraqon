//! macOS 捕获后端（ScreenCaptureKit）。
//!
//! 整个 crate 在非 macOS 目标上编译为空，保证 workspace 可以跨平台构建。
//!
//! TODO(M0)：接 `SCStream` + `SCContentFilter`，单帧抓取走
//! `SCScreenshotManager.captureImage`，失败时区分「未授权」与「显示器不可用」。

#![cfg(target_os = "macos")]

use fraqon_capture::{CaptureError, Frame, ScreenCapture};

/// ScreenCaptureKit 后端。
#[derive(Debug, Default)]
pub struct MacCapture;

impl MacCapture {
    pub fn new() -> Self {
        Self
    }
}

impl ScreenCapture for MacCapture {
    fn display_count(&self) -> usize {
        // TODO(M0)：从 CGGetActiveDisplayList 读取。
        0
    }

    fn grab_display(&self, display: usize) -> Result<Frame, CaptureError> {
        // TODO(M0)：实现真实抓帧。
        Err(CaptureError::DisplayUnavailable(display))
    }
}
