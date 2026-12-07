//! 捕获后端装配。
//!
//! M0 期间只有占位实现。接真实后端时在这里按目标平台分派：
//!
//! ```ignore
//! #[cfg(target_os = "macos")]
//! { return Box::new(fraqon_capture_mac::MacCapture::new()?); }
//! #[cfg(windows)]
//! { return Box::new(fraqon_capture_win::WinCapture::new()?); }
//! ```

use crate::{CaptureError, Frame, ScreenCapture};

/// 创建当前平台的捕获后端。
pub fn create() -> Box<dyn ScreenCapture> {
    Box::new(Unsupported)
}

/// 占位后端：没有任何显示器，抓帧总是失败。
#[derive(Debug, Default)]
pub struct Unsupported;

impl ScreenCapture for Unsupported {
    fn display_count(&self) -> usize {
        0
    }

    fn grab_display(&self, display: usize) -> Result<Frame, CaptureError> {
        Err(CaptureError::DisplayUnavailable(display))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn placeholder_backend_reports_no_display() {
        let backend = create();
        assert_eq!(backend.display_count(), 0);
        assert!(matches!(
            backend.grab_display(0),
            Err(CaptureError::DisplayUnavailable(0))
        ));
    }
}
