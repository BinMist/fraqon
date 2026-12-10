//! 面板的毛玻璃材质：在窗口内容视图底下铺一层 `NSVisualEffectView`。
//!
//! Skia 每帧整窗覆盖，所以「毛玻璃」不是把窗口调透明就行——必须让系统模糊层
//! 待在渲染图层的**下面**，再让 Skia 画出的背景带 alpha，桌面才会从缝隙里透出来。
//!
//! 图层顺序靠 `insertSubview_atIndex(0)`：效果视图插在内容视图的第 0 层，
//! `Presenter` 挂的那个子图层是后加的，天然压在它上面。窗口尺寸变化由
//! `NSViewWidthSizable | NSViewHeightSizable` 自动跟随，不用每帧调 frame。

#![cfg(target_os = "macos")]

use objc2::MainThreadMarker;
use objc2_app_kit::{
    NSAutoresizingMaskOptions, NSColor, NSView, NSVisualEffectBlendingMode, NSVisualEffectMaterial,
    NSVisualEffectState, NSVisualEffectView,
};
use winit::raw_window_handle::{HasWindowHandle, RawWindowHandle};
use winit::window::Window;

/// 铺上模糊层。返回 `None` 表示这个窗口没法加（无窗口句柄 / 不在主线程）。
///
/// 已有的效果视图会被复用：切换材质开关时反复调用不会叠加。
pub(crate) fn install(window: &Window) {
    install_rounded(window, 0.0, 0.0);
}

/// 带圆角与内缩的版本：托盘下拉面板是「卡片 + 圆角」，模糊层必须跟卡片同形，
/// 否则卡片外面会多出一圈方的模糊底。
///
/// `inset` 是四边各缩多少逻辑点；`radius` 为 0 时不做圆角裁切。
pub(crate) fn install_rounded(window: &Window, inset: f32, radius: f32) {
    let Ok(handle) = window.window_handle() else {
        return;
    };
    let RawWindowHandle::AppKit(handle) = handle.as_raw() else {
        return;
    };
    let Some(mtm) = MainThreadMarker::new() else {
        tracing::warn!("材质层：不在主线程，跳过");
        return;
    };

    // SAFETY: `ns_view` 归 winit 所有，调用期间窗口存活；全部操作在主线程。
    unsafe {
        let view = &*handle.ns_view.as_ptr().cast::<NSView>();
        // 已经有一层就不用再加：遍历子视图找同类型的实例。
        for sub in view.subviews().iter() {
            if sub.downcast_ref::<NSVisualEffectView>().is_some() {
                return;
            }
        }

        let effect = NSVisualEffectView::new(mtm);
        effect.setMaterial(NSVisualEffectMaterial::UnderWindowBackground);
        effect.setBlendingMode(NSVisualEffectBlendingMode::BehindWindow);
        // 固定成「激活」外观：面板是浮层，不跟着窗口激活态变暗。
        effect.setState(NSVisualEffectState::Active);
        // 内缩的那一层用绝对坐标：跟着窗口拉伸反而会把圆角拉歪。
        effect.setAutoresizingMask(if inset > 0.0 {
            NSAutoresizingMaskOptions::ViewMinYMargin | NSAutoresizingMaskOptions::ViewMaxXMargin
        } else {
            NSAutoresizingMaskOptions::ViewWidthSizable
                | NSAutoresizingMaskOptions::ViewHeightSizable
        });
        let bounds = view.bounds();
        let frame = if inset > 0.0 {
            objc2_core_foundation::CGRect {
                origin: objc2_core_foundation::CGPoint::new(
                    bounds.origin.x + inset as f64,
                    bounds.origin.y + inset as f64,
                ),
                size: objc2_core_foundation::CGSize::new(
                    (bounds.size.width - inset as f64 * 2.0).max(0.0),
                    (bounds.size.height - inset as f64 * 2.0).max(0.0),
                ),
            }
        } else {
            bounds
        };
        effect.setFrame(frame);
        if radius > 0.0 {
            effect.setWantsLayer(true);
            if let Some(layer) = effect.layer() {
                layer.setCornerRadius(radius as f64);
                layer.setMasksToBounds(true);
            }
        }
        tracing::info!(
            "材质层已挂上：{}×{}",
            view.bounds().size.width,
            view.bounds().size.height
        );
        // 图层顺序：`Presenter` 的图层 zPosition 是 1，模糊层留在默认的 0，
        // 所以不管这层是什么时候加进来的都压在渲染图下面。
        view.addSubview(&effect);
    }
}

/// 给无边框窗的内容视图切圆角：面板是整窗 Skia 绘制，圆角只能在外层裁。
/// 窗口本身已经是非不透明 + 透明底，裁掉的四角直接透出桌面。
pub(crate) fn round_corners(window: &Window, radius: f32) {
    let Ok(handle) = window.window_handle() else {
        return;
    };
    let RawWindowHandle::AppKit(handle) = handle.as_raw() else {
        return;
    };
    if MainThreadMarker::new().is_none() {
        return;
    }
    // SAFETY: 窗口归 winit 所有，调用期间存活；在主线程。
    unsafe {
        let view = &*handle.ns_view.as_ptr().cast::<NSView>();
        view.setWantsLayer(true);
        if let Some(layer) = view.layer() {
            layer.setCornerRadius(radius as f64);
            layer.setMasksToBounds(true);
            // 系统浮层那种柔和投影；窗口本身透明，阴影只能挂在图层上。
            layer.setShadowColor(Some(&NSColor::blackColor().CGColor()));
            layer.setShadowOpacity(0.16);
            layer.setShadowRadius(20.0);
            layer.setShadowOffset(objc2_core_foundation::CGSize::new(0.0, -6.0));
        }
        if let Some(ns_window) = view.window() {
            ns_window.setOpaque(false);
            ns_window.setHasShadow(true);
        }
    }
}

/// 关掉整个窗口图层和 AppKit 的投影。
/// `round_corners` 给普通面板挂了一层柔和图层阴影；晾衣绳整窗透明，
/// 这层阴影会沿着每张卡片的 alpha 轮廓各画一圈，看起来像卡片自带阴影。
pub(crate) fn clear_shadow(window: &Window) {
    let Ok(handle) = window.window_handle() else {
        return;
    };
    let RawWindowHandle::AppKit(handle) = handle.as_raw() else {
        return;
    };
    if MainThreadMarker::new().is_none() {
        return;
    }
    // SAFETY: 窗口归 winit 所有，调用期间存活；在主线程。
    unsafe {
        let view = &*handle.ns_view.as_ptr().cast::<NSView>();
        if let Some(layer) = view.layer() {
            layer.setShadowOpacity(0.0);
            layer.setShadowRadius(0.0);
            layer.setShadowOffset(objc2_core_foundation::CGSize::new(0.0, 0.0));
        }
        if let Some(ns_window) = view.window() {
            ns_window.setHasShadow(false);
        }
    }
}

/// 让窗口底子透明：Skia 画的半透明背景才能透到下面的材质层。
pub(crate) fn clear_background(window: &Window) {
    let Ok(handle) = window.window_handle() else {
        return;
    };
    let RawWindowHandle::AppKit(handle) = handle.as_raw() else {
        return;
    };
    if MainThreadMarker::new().is_none() {
        return;
    }
    // SAFETY: 窗口归 winit 所有，调用期间存活；都在主线程。
    unsafe {
        let view = &*handle.ns_view.as_ptr().cast::<NSView>();
        if let Some(ns_window) = view.window() {
            ns_window.setOpaque(false);
            ns_window.setBackgroundColor(Some(&NSColor::clearColor()));
            // 内容视图连同它的每一层祖先图层都清底：无边框窗的白底是
            // NSThemeFrame 那一层画出来的，只清 contentView 不够。
            view.setWantsLayer(true);
            let clear = NSColor::clearColor().CGColor();
            let mut layer = view.layer();
            while let Some(current) = layer {
                current.setOpaque(false);
                current.setBackgroundColor(Some(&clear));
                layer = unsafe { current.superlayer() };
            }
            // 边框之外的 NSThemeFrame 是另一个图层树，白底往往画在它上面。
            if let Some(parent) = view.superview() {
                parent.setWantsLayer(true);
                if let Some(layer) = parent.layer() {
                    layer.setOpaque(false);
                    layer.setBackgroundColor(Some(&clear));
                }
            }
            // 无边框透明窗靠 view 自己的图层透出桌面：图层底色不清，
            // AppKit 会拿窗口色当底，看起来就是一整块白。
            view.setWantsLayer(true);
            if let Some(layer) = view.layer() {
                layer.setOpaque(false);
            }
        }
    }
}

/// 拆掉模糊层。`NSVisualEffectView` 是本模块创建的，可以安全移除。
pub(crate) fn remove(window: &Window) {
    let Ok(handle) = window.window_handle() else {
        return;
    };
    let RawWindowHandle::AppKit(handle) = handle.as_raw() else {
        return;
    };
    if MainThreadMarker::new().is_none() {
        return;
    }
    // SAFETY: 同上；只移除自己加的那一层。
    unsafe {
        let view = &*handle.ns_view.as_ptr().cast::<NSView>();
        for sub in view.subviews().iter() {
            if sub.downcast_ref::<NSVisualEffectView>().is_some() {
                sub.removeFromSuperview();
                break;
            }
        }
    }
}
