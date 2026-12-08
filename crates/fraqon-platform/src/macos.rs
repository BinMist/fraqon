//! macOS 平台实现：全局热键（Carbon）、屏幕录制权限（TCC）。
//!
//! 为什么用 Carbon 而不是 `CGEventTap`：`RegisterEventHotKey` 不需要辅助功能
//! 权限，且能在后台应用里生效；`CGEventTap` 要用户额外授权「辅助功能」，对
//! 一个截图工具来说是不必要的门槛。Carbon 在这里只是「热键注册」这一小块，
//! 属于长期稳定的私有接口，Apple 至今没有弃用。

use std::ffi::c_void;
use std::sync::{Mutex, OnceLock};

use crate::{
    Hotkey, Key, Modifiers, Permission, PermissionState, PlatformError, SystemIntegration,
};

type OSStatus = i32;

/// `'keyb'`，Carbon 的键盘事件类。
const K_EVENT_CLASS_KEYBOARD: u32 = u32::from_be_bytes(*b"keyb");
/// `kEventHotKeyPressed`。
const K_EVENT_HOTKEY_PRESSED: u32 = 5;
/// `kEventParamDirectObject` = `'----'`。
const K_EVENT_PARAM_DIRECT_OBJECT: u32 = u32::from_be_bytes(*b"----");
/// `typeEventHotKeyID` = `'hkid'`。
const TYPE_EVENT_HOTKEY_ID: u32 = u32::from_be_bytes(*b"hkid");
/// `'FRQN'`。
const HOTKEY_SIGNATURE: u32 = u32::from_be_bytes(*b"FRQN");

const CMD_KEY: u32 = 0x0100;
const SHIFT_KEY: u32 = 0x0200;
const OPTION_KEY: u32 = 0x0800;
const CONTROL_KEY: u32 = 0x1000;

#[repr(C)]
struct EventTypeSpec {
    event_class: u32,
    event_kind: u32,
}

#[repr(C)]
struct EventHotKeyId {
    signature: u32,
    id: u32,
}

type EventHandlerProc = unsafe extern "C" fn(*mut c_void, *mut c_void, *mut c_void) -> OSStatus;

#[link(name = "Carbon", kind = "framework")]
unsafe extern "C" {
    fn GetApplicationEventTarget() -> *mut c_void;
    fn InstallEventHandler(
        target: *mut c_void,
        handler: Option<EventHandlerProc>,
        num_types: usize,
        type_list: *const EventTypeSpec,
        user_data: *mut c_void,
        out_ref: *mut *mut c_void,
    ) -> OSStatus;
    fn RegisterEventHotKey(
        key_code: u32,
        modifiers: u32,
        hotkey_id: EventHotKeyId,
        target: *mut c_void,
        options: u32,
        out_ref: *mut *mut c_void,
    ) -> OSStatus;
    fn UnregisterEventHotKey(hot_key_ref: *mut c_void) -> OSStatus;
    fn GetEventParameter(
        event: *mut c_void,
        name: u32,
        desired_type: u32,
        actual_type: *mut u32,
        buffer_size: usize,
        out_size: *mut usize,
        data: *mut c_void,
    ) -> OSStatus;
}

#[link(name = "CoreGraphics", kind = "framework")]
unsafe extern "C" {
    fn CGPreflightScreenCaptureAccess() -> bool;
    fn CGRequestScreenCaptureAccess() -> bool;
}

/// 热键回调。Carbon 的 handler 是 C 函数指针，拿不到上下文，只能放全局。
/// 参数是注册时给的 `id`——一个进程挂多个热键时靠它区分。
static HOTKEY_CALLBACK: OnceLock<Box<dyn Fn(u32) + Send + Sync>> = OnceLock::new();
/// 已注册的热键引用，进程存活期间不注销（V1 只注册一个，够用）。
static REGISTERED: Mutex<Vec<usize>> = Mutex::new(Vec::new());

unsafe extern "C" fn hotkey_handler(
    _call_ref: *mut c_void,
    event: *mut c_void,
    _user_data: *mut c_void,
) -> OSStatus {
    // 一个事件类型只装一个 handler：id 必须从事件本体里读。
    // （早先在每个热键注册时各装一个 handler、用 user_data 带 id，结果是同一次
    //  按键会把所有 handler 都跑一遍——三次注册就收到三个不同 id，全乱。）
    let mut hotkey_id = EventHotKeyId {
        signature: 0,
        id: 0,
    };
    let size = std::mem::size_of::<EventHotKeyId>();
    // SAFETY: 事件由 Carbon 派发，在本函数内有效；输出缓冲是本栈帧的 hotkey_id。
    let status = unsafe {
        GetEventParameter(
            event,
            K_EVENT_PARAM_DIRECT_OBJECT,
            TYPE_EVENT_HOTKEY_ID,
            std::ptr::null_mut(),
            size,
            std::ptr::null_mut(),
            (&mut hotkey_id as *mut EventHotKeyId).cast::<c_void>(),
        )
    };
    if status != 0 {
        tracing::warn!("读取热键 id 失败：OSStatus {status}");
        return 0;
    }
    if let Some(callback) = HOTKEY_CALLBACK.get() {
        callback(hotkey_id.id);
    }
    0
}

/// 只装一次 handler 的闸门。Carbon 里同类型装多个 handler 会每个都触发。
static HANDLER_INSTALLED: Mutex<bool> = Mutex::new(false);

/// macOS 系统能力入口。
#[derive(Debug, Default)]
pub struct MacSystem;

impl MacSystem {
    pub fn new() -> Self {
        Self
    }

    /// 设置热键按下时的回调。必须在 `register_hotkey` 之前调用。
    ///
    /// 回调在 Carbon 的事件派发里执行（主线程、事件循环内部），所以里面只能做
    /// 投递，不能做重活——直接把 `EventLoopProxy::send_event` 塞进来最合适。
    pub fn set_hotkey_handler<F>(&self, handler: F)
    where
        F: Fn(u32) + Send + Sync + 'static,
    {
        let _ = HOTKEY_CALLBACK.set(Box::new(handler));
    }

    /// 注销已注册的热键。
    ///
    /// 偏好设置里换快捷键时，必须先注销旧的：Carbon 不会自动取代表，同进程里
    /// 留着旧注册，按下旧键照样会触发。注销失败只记日志——最差的结果是旧键
    /// 还能用，但不会让新的注册失败。
    pub fn unregister_hotkeys(&self) {
        let Ok(mut registered) = REGISTERED.lock() else {
            return;
        };
        for raw in registered.drain(..) {
            let reference = raw as *mut c_void;
            // SAFETY: 指针来自 `RegisterEventHotKey` 的出参，只在进程内使用。
            let status = unsafe { UnregisterEventHotKey(reference) };
            if status != 0 {
                tracing::warn!("注销热键失败：OSStatus {status}");
            }
        }
    }

    /// 是否需要屏幕录制权限。用于启动时一次性判断，避免每次截图都弹窗。
    pub fn has_screen_permission() -> bool {
        // SAFETY: 纯查询，无副作用。
        unsafe { CGPreflightScreenCaptureAccess() }
    }
}

impl SystemIntegration for MacSystem {
    fn permission_state(&self, permission: Permission) -> PermissionState {
        match permission {
            Permission::ScreenRecording => {
                // SAFETY: 纯查询。
                if unsafe { CGPreflightScreenCaptureAccess() } {
                    PermissionState::Granted
                } else {
                    PermissionState::Denied
                }
            }
            Permission::Accessibility => PermissionState::Unknown,
        }
    }

    fn request_permission(&self, permission: Permission) -> PermissionState {
        match permission {
            Permission::ScreenRecording => {
                // 这个调用会弹系统对话框；只在主线程调用（本项目的调用点都在 resumed 里）。
                // SAFETY: 无参数、无副作用，返回是否已授权。
                let granted = unsafe { CGRequestScreenCaptureAccess() };
                if granted {
                    PermissionState::Granted
                } else {
                    PermissionState::Denied
                }
            }
            Permission::Accessibility => PermissionState::Unknown,
        }
    }

    fn register_hotkey(&self, hotkey: Hotkey, id: u32) -> Result<(), PlatformError> {
        let Some(key_code) = virtual_keycode(hotkey.key) else {
            return Err(PlatformError::Unsupported(format!(
                "键位 {} 还没有对应的虚拟键码",
                hotkey.key
            )));
        };

        // SAFETY: Carbon 的老接口，全部参数都是值传递或指向本栈帧的指针；
        // 返回的引用只在进程内使用且不主动注销。
        unsafe {
            let target = GetApplicationEventTarget();
            if target.is_null() {
                return Err(PlatformError::Backend(
                    "拿不到 Carbon 应用事件目标（NSApplication 还没起来？）".into(),
                ));
            }

            let already = HANDLER_INSTALLED.lock().map(|flag| *flag).unwrap_or(true);
            if !already {
                let specs = [EventTypeSpec {
                    event_class: K_EVENT_CLASS_KEYBOARD,
                    event_kind: K_EVENT_HOTKEY_PRESSED,
                }];
                let mut handler_ref: *mut c_void = std::ptr::null_mut();
                let status = InstallEventHandler(
                    target,
                    Some(hotkey_handler),
                    specs.len(),
                    specs.as_ptr(),
                    std::ptr::null_mut(),
                    &mut handler_ref,
                );
                if status != 0 {
                    return Err(PlatformError::Backend(format!(
                        "InstallEventHandler 失败：{status}"
                    )));
                }
                if let Ok(mut flag) = HANDLER_INSTALLED.lock() {
                    *flag = true;
                }
            }

            let mut hotkey_ref: *mut c_void = std::ptr::null_mut();
            let status = RegisterEventHotKey(
                key_code,
                carbon_modifiers(hotkey.modifiers),
                EventHotKeyId {
                    signature: HOTKEY_SIGNATURE,
                    id,
                },
                target,
                0,
                &mut hotkey_ref,
            );
            if status != 0 {
                // -9878 = eventHotKeyExistsErr，多半是别的 App 占了这个组合。
                return Err(PlatformError::Backend(format!(
                    "注册热键 {} 失败：OSStatus {status}",
                    hotkey.label()
                )));
            }
            REGISTERED
                .lock()
                .map_err(|_| PlatformError::Backend("热键表被毒化".into()))?
                .push(hotkey_ref as usize);
        }
        Ok(())
    }
}

fn carbon_modifiers(modifiers: Modifiers) -> u32 {
    let mut out = 0;
    if modifiers.meta {
        out |= CMD_KEY;
    }
    if modifiers.shift {
        out |= SHIFT_KEY;
    }
    if modifiers.alt {
        out |= OPTION_KEY;
    }
    if modifiers.ctrl {
        out |= CONTROL_KEY;
    }
    out
}

/// 虚拟键码表。只覆盖 `Key` 里出现的键，够用即止。
fn virtual_keycode(key: Key) -> Option<u32> {
    Some(match key {
        Key::Function(n) => match n {
            1 => 0x7A,
            2 => 0x78,
            3 => 0x63,
            4 => 0x76,
            5 => 0x60,
            6 => 0x61,
            7 => 0x62,
            8 => 0x64,
            9 => 0x65,
            10 => 0x6D,
            11 => 0x67,
            12 => 0x6F,
            _ => return None,
        },
        Key::Escape => 0x35,
        Key::Enter => 0x24,
        Key::Char(c) => match c.to_ascii_lowercase() {
            'a' => 0x00,
            'b' => 0x0B,
            'c' => 0x08,
            'd' => 0x02,
            'e' => 0x0E,
            'f' => 0x03,
            'g' => 0x05,
            'h' => 0x04,
            'i' => 0x22,
            'j' => 0x26,
            'k' => 0x28,
            'l' => 0x25,
            'm' => 0x2E,
            'n' => 0x2D,
            'o' => 0x1F,
            'p' => 0x23,
            'q' => 0x0C,
            'r' => 0x0F,
            's' => 0x01,
            't' => 0x11,
            'u' => 0x20,
            'v' => 0x09,
            'w' => 0x0D,
            'x' => 0x07,
            'y' => 0x10,
            'z' => 0x06,
            '0' => 0x1D,
            '1' => 0x12,
            '2' => 0x13,
            '3' => 0x14,
            '4' => 0x15,
            '5' => 0x17,
            '6' => 0x16,
            '7' => 0x1A,
            '8' => 0x1C,
            '9' => 0x19,
            _ => return None,
        },
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn modifiers_map_to_carbon_masks() {
        assert_eq!(carbon_modifiers(Modifiers::none()), 0);
        assert_eq!(carbon_modifiers(Modifiers::meta()), CMD_KEY);
        assert_eq!(
            carbon_modifiers(Modifiers {
                meta: true,
                shift: true,
                alt: true,
                ctrl: true,
            }),
            CMD_KEY | SHIFT_KEY | OPTION_KEY | CONTROL_KEY
        );
    }

    #[test]
    fn f1_and_letters_have_keycodes() {
        assert_eq!(virtual_keycode(Key::Function(1)), Some(0x7A));
        assert_eq!(virtual_keycode(Key::Char('f')), Some(0x03));
        assert_eq!(virtual_keycode(Key::Function(42)), None);
    }
}
