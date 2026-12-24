//! 浮窗的「第一下点击直通」。
//!
//! AppKit 对**非活动 App** 的窗口有一条老规矩：落到窗口上的第一下鼠标按下
//! 只用来把 App 激活，事件不会派发给视图 —— 除非被点中的那个视图的
//! `acceptsFirstMouse:` 返回 `YES`。winit 的视图没有实现这条，默认走 NSView 的 `NO`。
//!
//! 贴图窗是「浮在别人窗口上面、点一下就关」的东西，用户的期望显然是点 × 立刻关掉。
//! 少了这条语义，表现就是「点一下没反应、连点两下才关」，拖拽也一样要点两下才抓起来。
//!
//! 注意 AppKit 问的是 **hitTest 命中的那个视图**，不是 contentView。窗口铺了毛玻璃
//! （`NSVisualEffectView` 盖满整窗）时，命中的就是材质层，所以整棵视图树都得换到
//! 「接受第一下点击」的子类上，只换根视图没用。
//!
//! 做法：给视图类现造一个子类（每个原始类一个），只覆写 `acceptsFirstMouse:`，
//! 再把窗口里所有视图换到这个子类上。子类只注册一次，别的窗口不受影响。

use std::ffi::CString;

use objc2::runtime::{AnyClass, AnyObject, Bool, ClassBuilder, Sel};
use objc2_app_kit::NSView;
use winit::raw_window_handle::{HasWindowHandle, RawWindowHandle};
use winit::window::Window;

/// 子类名前缀，拼上原类名。带模块前缀，避免和系统/别的库撞名。
const PREFIX: &str = "FraqonFirstMouse";

/// `acceptsFirstMouse:` 的实现：永远接受。
extern "C-unwind" fn always_accept(_this: &AnyObject, _cmd: Sel, _event: *mut AnyObject) -> Bool {
    Bool::YES
}

/// 让 `window` 收到「App 不在前台时」的第一下点击。
pub(crate) fn install(window: &Window) {
    let Ok(handle) = window.window_handle() else {
        return;
    };
    let RawWindowHandle::AppKit(handle) = handle.as_raw() else {
        return;
    };
    let view = handle.ns_view.as_ptr().cast::<AnyObject>();
    if view.is_null() {
        return;
    }
    // SAFETY: view 是 winit 交给我们的 NSView，窗口存活期间有效，调用都在主线程。
    unsafe { accept_first_mouse_tree(view) };
}

/// 递归：把自己和所有子视图都换到「接受第一下点击」的子类上。
///
/// # Safety
/// `view` 必须是有效的 NSView 指针，且调用发生在主线程。
unsafe fn accept_first_mouse_tree(view: *mut AnyObject) {
    let parent = unsafe { (*view).class() };
    if let Some(cls) = subclass_of(parent) {
        // SAFETY: 换成同一条继承链上的子类，布局与绘制行为不变。
        unsafe { objc2::ffi::object_setClass(view, cls) };
    }
    let view_ref = unsafe { &*view.cast::<NSView>() };
    for sub in unsafe { view_ref.subviews() }.iter() {
        let sub: *mut AnyObject = (&*sub as *const NSView).cast_mut().cast();
        unsafe { accept_first_mouse_tree(sub) };
    }
}

/// 取（或第一次注册）`parent` 的子类。同名类已存在时直接取回来复用。
fn subclass_of(parent: &'static AnyClass) -> Option<&'static AnyClass> {
    let name = CString::new(format!("{PREFIX}{}", parent.name().to_string_lossy())).ok()?;
    if let Some(existing) = AnyClass::get(&name) {
        return Some(existing);
    }
    let mut builder = ClassBuilder::new(&name, parent)?;
    // SAFETY: 签名与 NSView 的 `- (BOOL)acceptsFirstMouse:(NSEvent *)event` 一致。
    unsafe {
        builder.add_method(
            objc2::sel!(acceptsFirstMouse:),
            always_accept as extern "C-unwind" fn(_, _, _) -> _,
        );
    }
    // 注册后的类由运行时持有，进程存活期间一直有效。
    Some(builder.register())
}
