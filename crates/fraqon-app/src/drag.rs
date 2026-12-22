//! 把裁剪结果直接拖进别的 App。
//!
//! 「拖拽贴图」在别的截图工具里是刚需：截完拖到微信 / 飞书 / 浏览器里，
//! 比「复制 → 切窗口 → 粘贴」少两步。
//!
//! 两个 AppKit 细节绕不开：
//! 1. `NSDraggingSession` 要求一个遵循 `NSDraggingSource` 的对象，`NSView`
//!    自己不符合，所以这里定义一个最小类作为拖拽源。
//! 2. 覆盖层是全屏窗口，压在目标 App 上面。拖拽期间必须让覆盖层
//!    `setIgnoresMouseEvents(true)`，否则落点会被自己吃住、目标 App 收不到
//!    drop。拖拽结束后在 `draggingSession:endedAtPoint:operation:` 里恢复。

use std::cell::RefCell;

use objc2::Message;
use objc2::rc::Retained;
use objc2::runtime::{NSObject, NSObjectProtocol, ProtocolObject};
use objc2::{AnyThread, DefinedClass, MainThreadOnly, define_class, msg_send};
use objc2_app_kit::{
    NSApplication, NSDragOperation, NSDraggingContext, NSDraggingItem, NSDraggingSession,
    NSDraggingSource, NSImage, NSView, NSWindow,
};
use objc2_foundation::{MainThreadMarker, NSArray, NSData, NSPoint, NSRect};

/// 拖拽源的私有状态：结束时回调一次。
pub(crate) struct DragSourceIvars {
    on_end: RefCell<Option<Box<dyn Fn(bool)>>>,
}

define_class!(
    #[unsafe(super(NSObject))]
    #[thread_kind = MainThreadOnly]
    #[name = "FraqonDragSource"]
    #[ivars = DragSourceIvars]
    pub(crate) struct DragSource;

    unsafe impl NSObjectProtocol for DragSource {}

    unsafe impl NSDraggingSource for DragSource {
        #[unsafe(method(draggingSession:sourceOperationMaskForDraggingContext:))]
        fn source_operation_mask(
            &self,
            _session: &NSDraggingSession,
            _context: NSDraggingContext,
        ) -> NSDragOperation {
            NSDragOperation::Copy
        }

        #[unsafe(method(draggingSession:endedAtPoint:operation:))]
        fn session_ended(
            &self,
            _session: &NSDraggingSession,
            _screen_point: NSPoint,
            operation: NSDragOperation,
        ) {
            // 落点是否真的接收了这次拖拽：None 表示用户取消或拖到不接受文件的地方。
            let accepted = operation != NSDragOperation::None;
            tracing::debug!(
                "拖拽结束 op={:?} accepted={accepted} at {:?}",
                operation,
                _screen_point
            );
            if let Some(callback) = self.ivars().on_end.borrow_mut().take() {
                callback(accepted);
            }
        }
    }
);

impl DragSource {
    fn new(mtm: MainThreadMarker, on_end: Box<dyn Fn(bool)>) -> Retained<Self> {
        let this = Self::alloc(mtm).set_ivars(DragSourceIvars {
            on_end: RefCell::new(Some(on_end)),
        });
        unsafe { msg_send![super(this), init] }
    }
}

/// 从 winit 窗口拿 `NSView` / `NSWindow`，起一次拖拽。
///
/// 拖拽期间覆盖层不接收鼠标事件，拖拽结束后自动恢复。
pub(crate) fn begin_from_window(window: &winit::window::Window, png: &[u8]) -> bool {
    use winit::raw_window_handle::{HasWindowHandle, RawWindowHandle};
    let Ok(handle) = window.window_handle() else {
        return false;
    };
    let RawWindowHandle::AppKit(handle) = handle.as_raw() else {
        return false;
    };
    // SAFETY: 句柄由 winit 提供、窗口在拖拽期间一直存活；调用都在主线程。
    let view = unsafe { &*handle.ns_view.as_ptr().cast::<NSView>() };
    let Some(ns_window) = view.window() else {
        return false;
    };
    begin(view, &ns_window, png)
}

/// 把一个落盘文件拖出去（Finder 认文件 URL，比拖 NSImage 稳得多）。
///
/// 从某个 winit 窗口发起；`path` 已经写好，拖拽期间由系统读取。
pub(crate) fn begin_file_from_window(
    window: &winit::window::Window,
    path: &std::path::Path,
    on_end: Box<dyn Fn(bool)>,
) -> bool {
    use winit::raw_window_handle::{HasWindowHandle, RawWindowHandle};
    let Ok(handle) = window.window_handle() else {
        return false;
    };
    let RawWindowHandle::AppKit(handle) = handle.as_raw() else {
        return false;
    };
    // SAFETY: 句柄由 winit 提供、窗口在拖拽期间一直存活；调用都在主线程。
    let view = unsafe { &*handle.ns_view.as_ptr().cast::<NSView>() };
    let Some(ns_window) = view.window() else {
        return false;
    };
    begin_file(view, &ns_window, path, on_end)
}

/// 用文件 URL 起一次拖拽会话。语义同 [`begin`]：必须在一次真实鼠标事件里调用。
pub(crate) fn begin_file(
    view: &NSView,
    window: &NSWindow,
    path: &std::path::Path,
    on_end: Box<dyn Fn(bool)>,
) -> bool {
    use objc2_foundation::NSString;
    use objc2_foundation::NSURL;

    let Some(mtm) = MainThreadMarker::new() else {
        return false;
    };
    let url = NSURL::fileURLWithPath(&NSString::from_str(&path.to_string_lossy()));
    let writer: &ProtocolObject<dyn objc2_app_kit::NSPasteboardWriting> =
        ProtocolObject::from_ref(&*url);
    let item = NSDraggingItem::initWithPasteboardWriter(NSDraggingItem::alloc(), writer);
    // 拖拽图像用一个文件图标大小的空框，系统会自己画文件缩略图。
    item.setDraggingFrame(NSRect::new(
        NSPoint::new(0.0, 0.0),
        objc2_foundation::NSSize::new(64.0, 64.0),
    ));
    let items = NSArray::from_retained_slice(&[item]);

    let Some(event) = NSApplication::sharedApplication(mtm).currentEvent() else {
        return false;
    };
    window.setIgnoresMouseEvents(true);
    let restore: Retained<NSWindow> = window.retain();
    let source = DragSource::new(
        mtm,
        Box::new(move |accepted| {
            restore.setIgnoresMouseEvents(false);
            on_end(accepted);
        }),
    );
    let source_obj: &ProtocolObject<dyn NSDraggingSource> = ProtocolObject::from_ref(&*source);
    let session = view.beginDraggingSessionWithItems_event_source(&items, &event, source_obj);
    std::mem::forget(session);
    true
}

/// 用 PNG 起一次拖拽会话。
///
/// 返回 `false` 表示没起起来（比如当前没有鼠标事件——拖拽必须由一次真实的
/// 按下驱动）。
pub(crate) fn begin(view: &NSView, window: &NSWindow, png: &[u8]) -> bool {
    let Some(mtm) = MainThreadMarker::new() else {
        return false;
    };
    let data = NSData::with_bytes(png);
    let Some(image) = NSImage::initWithData(NSImage::alloc(), &data) else {
        return false;
    };

    let writer: &ProtocolObject<dyn objc2_app_kit::NSPasteboardWriting> =
        ProtocolObject::from_ref(&*image);
    let item = NSDraggingItem::initWithPasteboardWriter(NSDraggingItem::alloc(), writer);
    item.setDraggingFrame(NSRect::new(NSPoint::new(0.0, 0.0), image.size()));
    let items = NSArray::from_retained_slice(&[item]);

    // 拖拽必须挂在一个真实的鼠标事件上，否则 AppKit 直接忽略。
    let Some(event) = NSApplication::sharedApplication(mtm).currentEvent() else {
        return false;
    };

    // 覆盖层让出鼠标：否则全屏窗口自己吃掉 drop，目标 App 永远收不到。
    window.setIgnoresMouseEvents(true);
    let restore: Retained<NSWindow> = window.retain();
    let source = DragSource::new(
        mtm,
        Box::new(move |_accepted| restore.setIgnoresMouseEvents(false)),
    );
    let source_obj: &ProtocolObject<dyn NSDraggingSource> = ProtocolObject::from_ref(&*source);
    let session = view.beginDraggingSessionWithItems_event_source(&items, &event, source_obj);
    // 会话对象生命周期由 AppKit 管到拖拽结束，别在这里释放。
    std::mem::forget(session);
    true
}
