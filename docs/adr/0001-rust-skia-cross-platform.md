# ADR 0001 · 采用 Rust + winit + Skia 自绘的跨平台架构

- 状态：**已接受**
- 日期：2026-12-07
- 决策者：项目负责人
- 影响范围：整体架构、UI 层、里程碑

## 背景

Fraqon 是截图工具，两个硬性约束：

1. **跨平台**：v1 需同时支持 macOS 与 Windows。
2. **高性能**：按下 F1 到覆盖层可交互 ≤ 80 ms，空闲常驻 ≤ 80 MB，包体积 ≤ 25 MB。

截图工具的性能压力高度集中在热路径上：全屏透明覆盖层、逐像素放大镜、鼠标移动时逐帧重绘标注预览。这条链路上任何跨进程通信、WebView 合成、位图拷贝都会直接体现在用户手感上。

## 候选方案

| 方案 | 覆盖层 | 冷启动 | 常驻内存 | 包体积 | 系统集成 | 跨平台 |
|---|---|---|---|---|---|---|
| Swift + AppKit | 原生 | 50–100 ms | 30–80 MB | 2–6 MB | 最完整 | ❌ 仅 macOS |
| Tauri 2（Rust + WebView） | WKWebView / WebView2 | 200–400 ms | 80–150 MB | 8–15 MB | 靠 objc2 绑定补 | ✅ |
| Slint / egui | 框架自绘 | ~60 ms | 30–60 MB | 10–20 MB | 弱 | ✅ |
| **Rust + winit + Skia 自绘** | 自绘 | 60–100 ms | 30–80 MB | 8–20 MB | 靠 objc2 / windows 绑定补 | ✅ |

## 决策

采用 **Rust（edition 2024）+ `winit` + `skia-safe` 自绘**，平台能力通过薄绑定层接入：

- 窗口、事件、全局热键、托盘：`winit` / `global-hotkey` / `tray-icon`
- 捕获：macOS 用 `ScreenCaptureKit`，Windows 用 `Windows.Graphics.Capture`，各自实现同一 trait
- 系统能力：`objc2`（macOS）、`windows` crate（Windows），只允许出现在 `*-mac` / `*-win` 与 `fraqon-platform` 内

## 理由

1. **热路径只有一次抓帧与一次绘制**，没有 IPC、没有第二个渲染引擎，与 80 ms 目标相容。
2. **一套 UI 代码两端复用**，这是跨平台目标的本质要求；Swift 直接排除。
3. **`winit` 的 IME 事件让自绘文本框可行**：`WindowEvent::Ime` 提供预编辑串与提交串，`set_ime_cursor_area` 定位候选窗，因此不必自己实现 `NSTextInputClient` 或 Windows 的 IMM32。这条把自绘路线最大的坑填掉了。
4. **Skia 的文字与阴影质量与 Chrome 同源**，能精确还原设计稿，视觉上不输原生。

## 代价（明确接受）

- **控件要自己写**：按钮、开关、下拉、滑块、列表、虚拟滚动、焦点链、无障碍。这是本项目最大的隐性工作量。
- **两套捕获实现**：行为差异由抽象层吸收，不做过度统一。
- **包体积**：Skia 带来 8–15 MB，需要通过特性裁剪控制在 25 MB 内。
- **调试分两套**：UI 侧靠自建调试浮层，性能侧靠 `tracy` / `puffin`。

## 复议条件

满足任一条即重新评估架构：

1. M0 的 IME 验证在任一平台失败，且三天内无法绕过 → 退回 **Slint**，接受控件质感下降。
2. 包体积无法压进 25 MB → 评估关闭 GPU 后端，或改用 `tiny-skia`（纯 CPU，体积小一个量级，但失去硬件加速）。
3. 自绘控件在 M2 结束时仍无法支撑标注工具栏 → 评估把设置页与工具栏降级为平台原生实现（引入两份 UI 代码）。
