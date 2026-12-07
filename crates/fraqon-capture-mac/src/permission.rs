//! 录屏权限（TCC）的查询与申请。
//!
//! 直接用 CoreGraphics 的两个 C 函数：
//! - `CGPreflightScreenCaptureAccess()` 只查询，不弹窗；
//! - `CGRequestScreenCaptureAccess()` 首次调用会弹系统授权框。
//!
//! 这两个函数是判断「能不能抓屏」最轻的手段，比试着抓一帧再看结果稳。

#[link(name = "CoreGraphics", kind = "framework")]
unsafe extern "C" {
    fn CGPreflightScreenCaptureAccess() -> bool;
    fn CGRequestScreenCaptureAccess() -> bool;
}

/// 是否已获得录屏权限。不触发系统弹窗。
pub fn preflight() -> bool {
    unsafe { CGPreflightScreenCaptureAccess() }
}

/// 请求录屏权限。已授权时立即返回 `true`；未授权时弹系统框，并返回当前结论
/// （用户在弹框里点「允许」后需要重启进程才真正生效，这是 TCC 的既有行为）。
pub fn request() -> bool {
    unsafe { CGRequestScreenCaptureAccess() }
}
