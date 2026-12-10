//! 光标下的窗口（macOS）：给选区吸附提供候选。
//!
//! 用 `CGWindowListCopyWindowInfo` 拿当前屏上的窗口描述，只读几何信息，不采集
//! 内容、不要辅助功能权限——和抓帧是同一份屏幕录制授权。
//!
//! 字典读取直接走 CoreFoundation 的 C 接口：`objc2` 的泛型 CFDictionary 在这里
//! 要绕好几层类型参数，而这几个键的取值只有「数字」一种，裸 FFI 更短也更好读。

use std::ffi::c_void;

use fraqon_core::geometry::{Logical, Rect};
use objc2_core_foundation::CFString;
use objc2_core_graphics::{
    CGWindowListCopyWindowInfo, CGWindowListOption, kCGWindowAlpha, kCGWindowBounds,
    kCGWindowLayer, kCGWindowNumber, kCGWindowOwnerPID,
};

/// `kCFNumberDoubleType`：让 CFNumber 自己把整数也转成 double。
const CF_NUMBER_DOUBLE: i32 = 13;

#[link(name = "CoreFoundation", kind = "framework")]
unsafe extern "C" {
    fn CFArrayGetCount(array: *const c_void) -> isize;
    fn CFArrayGetValueAtIndex(array: *const c_void, index: isize) -> *const c_void;
    fn CFDictionaryGetValue(dict: *const c_void, key: *const c_void) -> *const c_void;
    fn CFNumberGetValue(number: *const c_void, kind: i32, out: *mut c_void) -> bool;
}

fn key_ptr(key: &CFString) -> *const c_void {
    (key as *const CFString).cast()
}

/// 从字典里读一个数字。
unsafe fn number(dict: *const c_void, key: &CFString) -> Option<f64> {
    // SAFETY: `dict` 来自 CGWindowListCopyWindowInfo，`key` 是静态 CFString。
    let value = unsafe { CFDictionaryGetValue(dict, key_ptr(key)) };
    if value.is_null() {
        return None;
    }
    let mut out: f64 = 0.0;
    // SAFETY: 出参是本地栈变量，类型与 `CF_NUMBER_DOUBLE` 一致。
    let ok = unsafe { CFNumberGetValue(value, CF_NUMBER_DOUBLE, (&raw mut out).cast()) };
    ok.then_some(out)
}

/// 当前屏上所有窗口的矩形（全局逻辑点、左上角原点，从前到后）。
///
/// `exclude_pid` 排掉自己：覆盖层本身也是一个大窗口，不排掉会永远吸附自己。
pub(crate) fn window_rects(exclude_pid: i32) -> Vec<Rect<Logical>> {
    let options =
        CGWindowListOption::OptionOnScreenOnly | CGWindowListOption::ExcludeDesktopElements;
    let Some(list) = CGWindowListCopyWindowInfo(options, 0) else {
        return Vec::new();
    };
    let array: *const c_void = std::ptr::from_ref::<objc2_core_foundation::CFArray>(&list).cast();

    let mut out = Vec::new();
    // SAFETY: 数组在 `list` 存活期间有效，索引不越界，取到的字典只在本次循环内用。
    unsafe {
        let count = CFArrayGetCount(array);
        for index in 0..count {
            let dict = CFArrayGetValueAtIndex(array, index);
            if dict.is_null() {
                continue;
            }
            if number(dict, kCGWindowOwnerPID).map(|pid| pid as i32) == Some(exclude_pid) {
                continue;
            }
            // 正常窗口层级是 0；菜单栏、Dock、浮层都不参与吸附。
            if number(dict, kCGWindowLayer).unwrap_or(0.0) != 0.0 {
                continue;
            }
            // 半透明的全屏浮层（别的截图工具、录屏提示）不是「窗口」本身，
            // 让它们参与吸附会选中整屏遮罩，截出来一片灰。
            if number(dict, kCGWindowAlpha).unwrap_or(1.0) < 0.9 {
                continue;
            }

            let bounds = CFDictionaryGetValue(dict, key_ptr(kCGWindowBounds));
            if bounds.is_null() {
                continue;
            }
            let x = CFString::from_str("X");
            let y = CFString::from_str("Y");
            let w = CFString::from_str("Width");
            let h = CFString::from_str("Height");
            let (Some(x), Some(y), Some(w), Some(h)) = (
                number(bounds, &x),
                number(bounds, &y),
                number(bounds, &w),
                number(bounds, &h),
            ) else {
                continue;
            };
            if w <= 0.0 || h <= 0.0 {
                continue;
            }
            out.push(Rect::new(x, y, w, h));
        }
    }
    out
}

/// 当前屏上「铺满整屏的半透明/浮层窗口」的窗口号。
///
/// 这类窗口属于别的进程（典型是别的截图工具正开着选区蒙版），SCK 抓屏时
/// 会把它们一起合成进来，导致成品整体发灰。窗口模式下抓帧前把它们排除掉。
pub(crate) fn full_screen_overlay_ids(screen_w: f64, screen_h: f64) -> Vec<u32> {
    let options =
        CGWindowListOption::OptionOnScreenOnly | CGWindowListOption::ExcludeDesktopElements;
    let Some(list) = CGWindowListCopyWindowInfo(options, 0) else {
        return Vec::new();
    };
    let array: *const c_void = std::ptr::from_ref::<objc2_core_foundation::CFArray>(&list).cast();
    let mut out = Vec::new();
    // SAFETY: 同 `window_rects`，只在本函数作用域内读字典。
    unsafe {
        let count = CFArrayGetCount(array);
        for index in 0..count {
            let dict = CFArrayGetValueAtIndex(array, index);
            if dict.is_null() {
                continue;
            }
            let alpha = number(dict, kCGWindowAlpha).unwrap_or(1.0);
            let layer = number(dict, kCGWindowLayer).unwrap_or(0.0);
            if alpha >= 0.9 && layer == 0.0 {
                continue;
            }
            let bounds = CFDictionaryGetValue(dict, key_ptr(kCGWindowBounds));
            if bounds.is_null() {
                continue;
            }
            let x = CFString::from_str("X");
            let y = CFString::from_str("Y");
            let w = CFString::from_str("Width");
            let h = CFString::from_str("Height");
            let (Some(_x), Some(_y), Some(w), Some(h)) = (
                number(bounds, &x),
                number(bounds, &y),
                number(bounds, &w),
                number(bounds, &h),
            ) else {
                continue;
            };
            if w >= screen_w * 0.9 && h >= screen_h * 0.9
                && let Some(id) = number(dict, kCGWindowNumber)
            {
                out.push(id as u32);
            }
        }
    }
    out
}

/// 把全局矩形换算成覆盖层窗口坐标（减去显示器原点）。
pub(crate) fn to_local(rect: Rect<Logical>, origin: (f64, f64)) -> Rect<Logical> {
    rect.translate(-origin.0, -origin.1)
}
