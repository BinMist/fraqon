//! 平台能力：全局热键、托盘、剪贴板、权限。
//!
//! 这是唯一允许出现 `cfg(target_os)` 的公共 crate；业务 crate 只依赖这里的
//! trait 与数据类型。

use std::fmt;

#[cfg(target_os = "macos")]
mod macos;
#[cfg(target_os = "macos")]
pub use macos::{MacSystem, ax_scroll_at, ax_set_scroll_fraction};

/// 修饰键。`meta` 在 macOS 上是 ⌘、在 Windows 上是 Win 键。
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct Modifiers {
    pub meta: bool,
    pub ctrl: bool,
    pub alt: bool,
    pub shift: bool,
}

impl Modifiers {
    pub const fn none() -> Self {
        Self {
            meta: false,
            ctrl: false,
            alt: false,
            shift: false,
        }
    }

    pub const fn meta() -> Self {
        Self {
            meta: true,
            ctrl: false,
            alt: false,
            shift: false,
        }
    }

    pub const fn ctrl_alt() -> Self {
        Self {
            meta: false,
            ctrl: true,
            alt: true,
            shift: false,
        }
    }

    pub fn is_empty(&self) -> bool {
        !self.meta && !self.ctrl && !self.alt && !self.shift
    }
}

/// 键位。只收录截图工具实际会绑定的键，避免过早引入完整键码表。
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Key {
    Function(u8),
    Char(char),
    Escape,
    Enter,
}

impl fmt::Display for Key {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Key::Function(n) => write!(f, "F{n}"),
            Key::Char(c) => write!(f, "{}", c.to_ascii_uppercase()),
            Key::Escape => f.write_str("Esc"),
            Key::Enter => f.write_str("Enter"),
        }
    }
}

/// 全局热键。渲染文案时按平台习惯展示（macOS 用符号，Windows 用加号）。
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Hotkey {
    pub modifiers: Modifiers,
    pub key: Key,
}

impl Hotkey {
    pub const fn new(modifiers: Modifiers, key: Key) -> Self {
        Self { modifiers, key }
    }

    /// 平台习惯的展示形式。
    pub fn label(&self) -> String {
        #[cfg(target_os = "macos")]
        {
            let mut s = String::new();
            if self.modifiers.ctrl {
                s.push('⌃');
            }
            if self.modifiers.alt {
                s.push('⌥');
            }
            if self.modifiers.shift {
                s.push('⇧');
            }
            if self.modifiers.meta {
                s.push('⌘');
            }
            s.push_str(&self.key.to_string());
            s
        }
        #[cfg(not(target_os = "macos"))]
        {
            let mut parts: Vec<String> = Vec::new();
            if self.modifiers.ctrl {
                parts.push("Ctrl".into());
            }
            if self.modifiers.alt {
                parts.push("Alt".into());
            }
            if self.modifiers.shift {
                parts.push("Shift".into());
            }
            if self.modifiers.meta {
                parts.push("Win".into());
            }
            parts.push(self.key.to_string());
            parts.join("+")
        }
    }
}

impl Default for Hotkey {
    /// 默认截图热键：F1，无修饰键（与 SnipLite 一致，符合用户既有肌肉记忆）。
    fn default() -> Self {
        Self::new(Modifiers::none(), Key::Function(1))
    }
}

/// 系统权限。截图工具强依赖屏幕录制权限，必须显式建模而不是当作错误处理。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Permission {
    /// 屏幕录制（macOS TCC / Windows 隐私设置）。
    ScreenRecording,
    /// 辅助功能，用于窗口与 UI 元素探测。
    Accessibility,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PermissionState {
    Granted,
    Denied,
    /// 尚未询问，或系统无法报告。
    Unknown,
}

#[derive(Debug, thiserror::Error)]
pub enum PlatformError {
    #[error("permission denied: {0:?}")]
    PermissionDenied(Permission),
    #[error("not supported on this platform: {0}")]
    Unsupported(String),
    #[error("platform backend error: {0}")]
    Backend(String),
}

/// 平台能力入口。M0 只定义契约，实现随后按平台补齐。
///
/// 注意：这里刻意保持同步接口以维持对象安全；`request_permission` 在
/// macOS 上会弹系统对话框，调用方应在非 UI 线程上发起。
pub trait SystemIntegration: Send + Sync {
    fn permission_state(&self, permission: Permission) -> PermissionState;
    fn request_permission(&self, permission: Permission) -> PermissionState;
    /// 注册一个全局热键。`id` 由调用方定，按下时原样回传给热键处理器，
    /// 让一个进程能挂多个热键（截图 / 贴图 / 隐藏贴图）。
    fn register_hotkey(&self, hotkey: Hotkey, id: u32) -> Result<(), PlatformError>;
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn empty_modifiers_are_detected() {
        assert!(Modifiers::none().is_empty());
        assert!(!Modifiers::meta().is_empty());
    }

    #[test]
    fn hotkey_label_follows_platform_convention() {
        let hotkey = Hotkey::new(Modifiers::ctrl_alt(), Key::Char('o'));
        let label = hotkey.label();
        if cfg!(target_os = "macos") {
            assert_eq!(label, "⌃⌥O");
        } else {
            assert_eq!(label, "Ctrl+Alt+O");
        }
    }

    #[test]
    fn default_kind_of_hotkey_is_f1() {
        let hotkey = Hotkey::default();
        assert!(hotkey.modifiers.is_empty());
        assert_eq!(hotkey.label(), "F1");
    }

    #[test]
    fn modified_label_ordering_is_stable() {
        let hotkey = Hotkey::new(
            Modifiers {
                meta: true,
                ctrl: true,
                alt: true,
                shift: true,
            },
            Key::Char('s'),
        );
        let label = hotkey.label();
        if cfg!(target_os = "macos") {
            assert_eq!(label, "⌃⌥⇧⌘S");
        } else {
            assert_eq!(label, "Ctrl+Alt+Shift+Win+S");
        }
    }
}
