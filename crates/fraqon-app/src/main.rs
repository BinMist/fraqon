//! Fraqon 应用入口。
//!
//! V1 只做 macOS，真实实现放在 [`macos`]，其它平台编译出一个明确提示。
//! 窗口层与渲染都在 `macos` 里：winit 0.30 + Skia 自绘 + softbuffer 呈现。

#![cfg_attr(not(target_os = "macos"), allow(dead_code, unused))]

#[cfg(target_os = "macos")]
mod document;
mod drag;
mod firstmouse;
mod history;
#[cfg(target_os = "macos")]
mod macos;
mod market;

#[cfg(target_os = "macos")]
mod menu;
mod notes;
mod output;
mod panels;
mod pins;
mod plugins;
#[cfg(target_os = "macos")]
mod prefs;
mod present;
mod search;
mod snap;
mod tray;
mod updates;
#[cfg(target_os = "macos")]
mod vibrancy;
#[cfg(target_os = "macos")]
use macos::AppEvent;

#[cfg(target_os = "macos")]
fn main() {
    macos::run();
}

#[cfg(not(target_os = "macos"))]
fn main() {
    eprintln!("Fraqon V1 只支持 macOS，Windows 后端在 V2。");
}
