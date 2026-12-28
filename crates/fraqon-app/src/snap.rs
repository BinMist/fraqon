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
    kCGWindowLayer, kCGWindowName, kCGWindowNumber, kCGWindowOwnerName, kCGWindowOwnerPID,
};

/// `kCFNumberDoubleType`：让 CFNumber 自己把整数也转成 double。
const CF_NUMBER_DOUBLE: i32 = 13;

#[link(name = "CoreFoundation", kind = "framework")]
unsafe extern "C" {
    fn CFArrayGetCount(array: *const c_void) -> isize;
    fn CFArrayGetValueAtIndex(array: *const c_void, index: isize) -> *const c_void;
    fn CFDictionaryGetValue(dict: *const c_void, key: *const c_void) -> *const c_void;
    fn CFNumberGetValue(number: *const c_void, kind: i32, out: *mut c_void) -> bool;
    fn CFStringGetLength(string: *const c_void) -> isize;
    fn CFStringGetCString(
        string: *const c_void,
        buffer: *mut std::ffi::c_char,
        buffer_size: isize,
        encoding: u32,
    ) -> bool;
}

/// `kCFStringEncodingUTF8`。
const CF_STRING_UTF8: u32 = 0x0800_0100;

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

/// 从字典里读一个字符串。窗口名可能包含任意语言的标题，统一按 UTF-8 取出。
unsafe fn text(dict: *const c_void, key: &CFString) -> Option<String> {
    // SAFETY: `dict` 来自 CGWindowListCopyWindowInfo，`key` 是静态 CFString。
    let value = unsafe { CFDictionaryGetValue(dict, key_ptr(key)) };
    if value.is_null() {
        return None;
    }
    // SAFETY: 取到的是 CFString；先按 UTF-16 长度保守估一个 UTF-8 缓冲。
    let len = unsafe { CFStringGetLength(value) };
    if len <= 0 {
        return Some(String::new());
    }
    let mut buf = vec![0u8; len as usize * 4 + 4];
    // SAFETY: 缓冲区长度按 UTF-16 最大 4 字节/码元预留，写入不会越界。
    let ok = unsafe {
        CFStringGetCString(
            value,
            buf.as_mut_ptr().cast(),
            buf.len() as isize,
            CF_STRING_UTF8,
        )
    };
    if !ok {
        return None;
    }
    // SAFETY: CFStringGetCString 成功时会写 NUL 结尾的 UTF-8。
    let s = unsafe { std::ffi::CStr::from_ptr(buf.as_ptr().cast()) };
    Some(s.to_string_lossy().into_owned())
}

/// Chromium 等浏览器会为渲染进程挂一个无标题的 Helper 宿主窗口。
/// 它也是 layer 0、不透明且常铺满整屏，却没有任何可识别的应用窗口内容，
/// 不能进入「光标下窗口」候选；否则每个位置都会命中整屏。
fn is_render_host(owner: &str, title: &str) -> bool {
    title.trim().is_empty() && owner.to_ascii_lowercase().contains("helper")
}

/// 一个可命中的窗口：几何、窗口号、所属进程。
///
/// 窗口截图需要窗口号去单独抓内容；长截图需要 PID 定向投递滚轮事件。
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct WindowHit {
    pub rect: Rect<Logical>,
    pub id: u32,
    pub pid: i32,
}

/// 当前屏上所有窗口（全局逻辑点、左上角原点，从前到后）。
///
/// `exclude_pid` 排掉自己：覆盖层本身也是一个大窗口，不排掉会永远吸附自己。
pub(crate) fn window_hits(exclude_pid: i32) -> Vec<WindowHit> {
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
            let Some(pid) = number(dict, kCGWindowOwnerPID).map(|pid| pid as i32) else {
                continue;
            };
            let Some(id) = number(dict, kCGWindowNumber).map(|id| id as u32) else {
                continue;
            };
            // 正常窗口层级是 0；菜单栏、Dock、浮层都不参与吸附。
            if number(dict, kCGWindowLayer).unwrap_or(0.0) != 0.0 {
                continue;
            }
            // 半透明的全屏浮层（别的截图工具、录屏提示）不是「窗口」本身，
            // 让它们参与吸附会选中整屏遮罩，截出来一片灰。
            if number(dict, kCGWindowAlpha).unwrap_or(1.0) < 0.9 {
                continue;
            }
            // Chromium 系的渲染宿主进程名通常带 `Helper`（部分还带 `(Renderer)`），
            // 会挂一个无标题、铺满整屏的窗口，且层级也是 0。它在窗口栈里常压
            // 在所有真实窗口前面，窗口截图就会永远选中「整屏」。这类无标题
            // 的辅助进程窗口不是用户点选的应用窗口，直接跳过。
            let owner = text(dict, kCGWindowOwnerName).unwrap_or_default();
            let title = text(dict, kCGWindowName).unwrap_or_default();
            if is_render_host(&owner, &title) {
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
            out.push(WindowHit {
                rect: Rect::new(x, y, w, h),
                id,
                pid,
            });
        }
    }
    out
}

/// 只要矩形列表（给吸附用，不关心窗口号和进程）。
pub(crate) fn window_rects(exclude_pid: i32) -> Vec<Rect<Logical>> {
    window_hits(exclude_pid)
        .into_iter()
        .map(|hit| hit.rect)
        .collect()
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
            if w >= screen_w * 0.9
                && h >= screen_h * 0.9
                && let Some(id) = number(dict, kCGWindowNumber)
            {
                out.push(id as u32);
            }
        }
    }
    out
}

/// 这些进程里是否有浮动窗口（弹出菜单、popover、浮动面板）正挂在屏幕上。
///
/// 决定覆盖层要不要「先上屏」：弹出菜单 / 气泡在前台 App 收到 `resign active`
/// 时会立刻消失，抓帧就拍不到它们了。覆盖层提前上屏后，用户一次点击就会把
/// 焦点抢过来。检测到这类窗口时退回「等帧回来再一次上屏」的旧路径，宁可慢些。
///
/// 判据取窗口层：从 `kCGFloatingWindowLevel (3)` 起算，到 utility (19) 之前为止——
/// 再往上 Dock (20)、菜单栏 (24)、状态项 (25) 是常驻的，不算弹窗。
///
/// 只认传入进程（前台 App）自己的窗口：系统与其它常驻进程也会挂 3–19 层的
/// 小窗口（输入法候选、屏幕录制指示器之类），按全屏扫描判会把每一轮都误判成
/// 「有弹窗」而退回旧路径——实测就是这样，蒙版上屏一次都没走到。
pub(crate) fn floating_popup_present(pids: &[i32]) -> bool {
    let options =
        CGWindowListOption::OptionOnScreenOnly | CGWindowListOption::ExcludeDesktopElements;
    let Some(list) = CGWindowListCopyWindowInfo(options, 0) else {
        return false;
    };
    let array: *const c_void = std::ptr::from_ref::<objc2_core_foundation::CFArray>(&list).cast();
    // SAFETY: 同 `window_rects`，只在本函数作用域内读字典。
    unsafe {
        let count = CFArrayGetCount(array);
        for index in 0..count {
            let dict = CFArrayGetValueAtIndex(array, index);
            if dict.is_null() {
                continue;
            }
            let Some(pid) = number(dict, kCGWindowOwnerPID).map(|pid| pid as i32) else {
                continue;
            };
            if !pids.contains(&pid) {
                continue;
            }
            let layer = number(dict, kCGWindowLayer).unwrap_or(0.0);
            if (3.0..19.0).contains(&layer) && number(dict, kCGWindowAlpha).unwrap_or(1.0) > 0.1 {
                return true;
            }
        }
    }
    false
}

/// 把全局矩形换算成覆盖层窗口坐标（减去显示器原点）。
pub(crate) fn to_local(rect: Rect<Logical>, origin: (f64, f64)) -> Rect<Logical> {
    rect.translate(-origin.0, -origin.1)
}

#[cfg(test)]
mod tests {
    use super::is_render_host;

    #[test]
    fn untitled_browser_helper_windows_are_not_pickable() {
        assert!(is_render_host("Doubao Browser Helper", ""));
        assert!(is_render_host("Google Chrome Helper (Renderer)", "   "));
    }

    #[test]
    fn normal_windows_stay_pickable() {
        assert!(!is_render_host("Feron", ""));
        assert!(!is_render_host("Safari", "Apple 开发者"));
        assert!(!is_render_host("Doubao Browser", "豆包"));
    }
}
