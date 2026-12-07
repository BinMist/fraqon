//! Windows 捕获后端（Windows.Graphics.Capture + D3D11）。
//!
//! 整个 crate 在非 Windows 目标上编译为空，保证 workspace 可以跨平台构建。
//!
//! TODO(M0)：`GraphicsCaptureItem` + `Direct3D11CaptureFramePool`，
//! 把 GPU 纹理读回时复用 staging texture，避免每帧分配。

#![cfg(windows)]

use fraqon_capture::{CaptureError, Frame, ScreenCapture};

/// Windows.Graphics.Capture 后端。
#[derive(Debug, Default)]
pub struct WinCapture;

impl WinCapture {
    pub fn new() -> Self {
        Self
    }
}

impl ScreenCapture for WinCapture {
    fn display_count(&self) -> usize {
        // TODO(M0)：枚举 HMONITOR。
        0
    }

    fn grab_display(&self, display: usize) -> Result<Frame, CaptureError> {
        // TODO(M0)：实现真实抓帧。
        Err(CaptureError::DisplayUnavailable(display))
    }
}
