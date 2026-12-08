//! 两个「结果面板」：贴图库网格、OCR/翻译文字窗。
//!
//! 和偏好设置同一套做法：原生窗口（标题栏、红绿灯、拖动都交给系统）+ Skia
//! 画内容。事件只在面板内部转一圈，要动贴图就去问 app 层。

#![cfg(target_os = "macos")]

use std::sync::Arc;

use fraqon_capture::Frame;
use fraqon_overlay::pinlib;
use fraqon_overlay::textview;
use fraqon_ui::Theme;
use skia_safe::{AlphaType, ColorType, Data, Image, ImageInfo};
use skia_safe::image::images;
use winit::dpi::{LogicalSize, PhysicalPosition, PhysicalSize};
use winit::event::{ElementState, MouseButton, MouseScrollDelta, WindowEvent};
use winit::event_loop::ActiveEventLoop;
use winit::keyboard::{Key, ModifiersState};
use winit::window::{Window, WindowLevel};

use crate::present::Presenter;

const LIBRARY_W: f64 = 660.0;
const LIBRARY_H: f64 = 520.0;
const TEXT_W: f64 = 540.0;
const TEXT_H: f64 = 420.0;

pub(crate) enum Kind {
    Library,
    Text { body: String },
}

/// 面板要 app 层替它做的事。没动作就是 `None`。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Action {
    None,
    Close,
    /// 把第 n 张贴图提到最前。
    Raise(usize),
    /// 复制第 n 张贴图到剪贴板。
    Copy(usize),
    /// 删掉第 n 张贴图。
    Delete(usize),
    /// 复制文字窗的全部内容。
    CopyText,
}

pub(crate) struct Panel {
    pub(crate) window: Arc<Window>,
    presenter: Presenter,
    kind: Kind,
    /// 贴图库的缩略图与说明；文字窗为空。
    images: Vec<Image>,
    labels: Vec<String>,
    size: PhysicalSize<u32>,
    scale: f64,
    cursor: PhysicalPosition<f64>,
    pub(crate) hover: Option<usize>,
    hover_button: Option<textview::Button>,
    scroll: f32,
    /// 键盘选中（点过或用方向键移过）的那张。
    pub(crate) selected: Option<usize>,
    modifiers: ModifiersState,
}

impl Panel {
    pub(crate) fn new_library(event_loop: &ActiveEventLoop, items: Vec<(&Frame, String)>) -> Option<Self> {
        let mut panel = Self::new(event_loop, "Fraqon 贴图库", LIBRARY_W, LIBRARY_H, Kind::Library)?;
        panel.set_items(items);
        Some(panel)
    }

    pub(crate) fn new_text(event_loop: &ActiveEventLoop, title: &str, body: String) -> Option<Self> {
        Self::new(event_loop, title, TEXT_W, TEXT_H, Kind::Text { body })
    }

    fn new(
        event_loop: &ActiveEventLoop,
        title: &str,
        w: f64,
        h: f64,
        kind: Kind,
    ) -> Option<Self> {
        let window = Arc::new(
            event_loop
                .create_window(
                    Window::default_attributes()
                        .with_title(title)
                        .with_inner_size(LogicalSize::new(w, h))
                        .with_resizable(false)
                        .with_window_level(WindowLevel::Normal)
                        .with_visible(false),
                )
                .ok()?,
        );
        let scale = window.scale_factor();
        let size = window.inner_size();
        let presenter = Presenter::new(&window, size.width, size.height, scale)?;
        // 贴图窗是 AlwaysOnTop（3），普通窗口会被压在下面，点不到也看不见，
        // 所以面板抬到状态栏那一档——比贴图高，又还在下拉菜单之下。
        raise_level(&window);
        window.set_visible(true);
        focus(&window);
        Some(Self {
            window,
            presenter,
            kind,
            images: Vec::new(),
            labels: Vec::new(),
            size,
            scale,
            cursor: PhysicalPosition::new(0.0, 0.0),
            hover: None,
            hover_button: None,
            scroll: 0.0,
            selected: None,
            modifiers: ModifiersState::empty(),
        })
    }

    /// 重排缩略图（打开时、删掉一张之后）。
    pub(crate) fn set_items(&mut self, items: Vec<(&Frame, String)>) {
        self.images = items
            .iter()
            .filter_map(|(frame, _)| image_of(frame))
            .collect();
        self.labels = items.iter().map(|(_, label)| label.clone()).collect();
        tracing::info!(
            "贴图库缩略图：{} 张转入，{} 张成像",
            items.len(),
            self.images.len()
        );
        self.selected = None;
        self.hover = None;
        self.scroll = 0.0;
    }

    fn logical(&self, position: PhysicalPosition<f64>) -> (f32, f32) {
        (
            (position.x / self.scale) as f32,
            (position.y / self.scale) as f32,
        )
    }

    fn lw(&self) -> f32 {
        self.size.width as f32 / self.scale as f32
    }

    fn lh(&self) -> f32 {
        self.size.height as f32 / self.scale as f32
    }

    pub(crate) fn render(&mut self, theme: Theme) {
        let (w, h) = (self.size.width.max(1), self.size.height.max(1));
        match &self.kind {
            Kind::Library => {
                let items: Vec<pinlib::Item> = self
                    .images
                    .iter()
                    .zip(self.labels.iter())
                    .map(|(image, label)| pinlib::Item {
                        image,
                        label: label.clone(),
                    })
                    .collect();
                let scene = pinlib::Scene {
                    items: &items,
                    hover: self.hover,
                    scroll: self.scroll,
                    theme,
                    scale: self.scale as f32,
                };
                pinlib::render(self.presenter.buffer_mut(), w, h, &scene);
                let max = pinlib::layout(self.lw(), self.lh(), items.len(), 0.0).max_scroll;
                self.scroll = self.scroll.min(max);
            }
            Kind::Text { body } => {
                let scene = textview::Scene {
                    body,
                    scroll: self.scroll,
                    hover: self.hover_button,
                    theme,
                    scale: self.scale as f32,
                };
                textview::render(self.presenter.buffer_mut(), w, h, &scene);
                let max = textview::layout(self.lw(), self.lh(), body).max_scroll;
                self.scroll = self.scroll.min(max);
            }
        }
        self.presenter.present();
    }

    pub(crate) fn event(&mut self, event: &WindowEvent) -> Action {
        match event {
            WindowEvent::CloseRequested => return Action::Close,
            WindowEvent::Resized(size) => {
                self.size = *size;
                self.presenter
                    .resize(size.width.max(1), size.height.max(1), self.scale);
            }
            WindowEvent::ModifiersChanged(modifiers) => {
                self.modifiers = modifiers.state();
            }
            WindowEvent::CursorMoved { position, .. } => {
                self.cursor = *position;
                self.refresh_hover();
            }
            WindowEvent::CursorLeft { .. } => {
                self.hover = None;
                self.hover_button = None;
            }
            WindowEvent::MouseWheel { delta, .. } => {
                let dy = match delta {
                    MouseScrollDelta::LineDelta(_, y) => -*y * 42.0,
                    MouseScrollDelta::PixelDelta(p) => -p.y as f32,
                };
                self.scroll = (self.scroll + dy).max(0.0);
            }
            WindowEvent::MouseInput {
                state: ElementState::Pressed,
                button: MouseButton::Left,
                ..
            } => {
                let action = self.click();
                if action != Action::None {
                    return action;
                }
            }
            WindowEvent::KeyboardInput { event, .. } => {
                if event.state != ElementState::Pressed {
                    return Action::None;
                }
                return self.key(&event.logical_key);
            }
            WindowEvent::RedrawRequested => {}
            _ => {}
        }
        Action::None
    }

    fn refresh_hover(&mut self) {
        let (x, y) = self.logical(self.cursor);
        match &self.kind {
            Kind::Library => {
                let layout = pinlib::layout(self.lw(), self.lh(), self.images.len(), self.scroll);
                self.hover = pinlib::hit(&layout, x, y);
            }
            Kind::Text { body } => {
                let layout = textview::layout(self.lw(), self.lh(), body);
                self.hover_button = textview::hit(&layout, x, y);
            }
        }
    }

    fn click(&mut self) -> Action {
        let (x, y) = self.logical(self.cursor);
        match &self.kind {
            Kind::Library => {
                let layout = pinlib::layout(self.lw(), self.lh(), self.images.len(), self.scroll);
                let Some(index) = pinlib::hit(&layout, x, y) else {
                    self.selected = None;
                    return Action::None;
                };
                self.selected = Some(index);
                if self.modifiers.super_key() {
                    return Action::Copy(index);
                }
                // 单击就把这张提到前面，然后收起面板——用户点它是为了看它。
                Action::Raise(index)
            }
            Kind::Text { body } => {
                let layout = textview::layout(self.lw(), self.lh(), body);
                match textview::hit(&layout, x, y) {
                    Some(textview::Button::CopyAll) => Action::CopyText,
                    Some(textview::Button::Close) => Action::Close,
                    None => Action::None,
                }
            }
        }
    }

    fn key(&mut self, key: &Key) -> Action {
        match key {
            Key::Named(winit::keyboard::NamedKey::Escape) => return Action::Close,
            Key::Named(winit::keyboard::NamedKey::Delete)
            | Key::Named(winit::keyboard::NamedKey::Backspace) => {
                if let (Kind::Library, Some(index)) = (&self.kind, self.selected.or(self.hover)) {
                    return Action::Delete(index);
                }
            }
            Key::Character(text) => {
                let text = text.to_lowercase();
                if self.modifiers.super_key() && text == "c" {
                    return match &self.kind {
                        Kind::Text { .. } => Action::CopyText,
                        Kind::Library => self
                            .selected
                            .or(self.hover)
                            .map_or(Action::None, Action::Copy),
                    };
                }
                if self.modifiers.super_key() && text == "w" {
                    return Action::Close;
                }
            }
            _ => {}
        }
        Action::None
    }

    pub(crate) fn body(&self) -> Option<&str> {
        match &self.kind {
            Kind::Text { body } => Some(body),
            Kind::Library => None,
        }
    }

    pub(crate) fn redraw(&self) {
        self.window.request_redraw();
    }
}

impl Drop for Panel {
    fn drop(&mut self) {
        self.window.set_visible(false);
        skia_safe::graphics::purge_all_caches();
    }
}

/// `Frame` 的 RGBA → Skia `Image`。
///
/// 贴图库里每张图只留一份像素（`Data::new_copy` 复制一次），缩略图靠 Skia
/// 的采样在绘制时缩放，比在这里手写重采样省事。
fn image_of(frame: &Frame) -> Option<Image> {
    if !frame.is_consistent() || frame.size.width < 1.0 || frame.size.height < 1.0 {
        return None;
    }
    let info = ImageInfo::new(
        (frame.size.width as i32, frame.size.height as i32),
        ColorType::RGBA8888,
        AlphaType::Unpremul,
        None,
    );
    let pixels = Data::new_copy(&frame.rgba);
    images::raster_from_data(&info, pixels, frame.size.width as usize * 4)
}

fn raise_level(window: &Window) {
    use objc2::MainThreadMarker;
    use objc2_app_kit::{NSStatusWindowLevel, NSView};
    use winit::raw_window_handle::{HasWindowHandle, RawWindowHandle};

    let Ok(handle) = window.window_handle() else {
        return;
    };
    let RawWindowHandle::AppKit(handle) = handle.as_raw() else {
        return;
    };
    let Some(_mtm) = MainThreadMarker::new() else {
        return;
    };
    // SAFETY: 主线程，窗口存活。
    unsafe {
        let view = &*handle.ns_view.as_ptr().cast::<NSView>();
        if let Some(ns_window) = view.window() {
            ns_window.setLevel(NSStatusWindowLevel);
        }
    }
}

fn focus(window: &Window) {
    use objc2::MainThreadMarker;
    use objc2_app_kit::{NSApplication, NSView};
    use winit::raw_window_handle::{HasWindowHandle, RawWindowHandle};

    let Ok(handle) = window.window_handle() else {
        return;
    };
    let RawWindowHandle::AppKit(handle) = handle.as_raw() else {
        return;
    };
    let Some(mtm) = MainThreadMarker::new() else {
        return;
    };
    // SAFETY: 主线程，窗口存活。
    unsafe {
        let view = &*handle.ns_view.as_ptr().cast::<NSView>();
        if let Some(ns_window) = view.window() {
            ns_window.makeKeyAndOrderFront(None);
        }
        NSApplication::sharedApplication(mtm).activate();
    }
}
