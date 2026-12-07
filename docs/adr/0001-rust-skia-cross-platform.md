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

## 范围调整（2026-12-07）

**V1 只发 macOS**，Windows 推迟到 V2。技术栈不变，理由：

1. **不回退 Swift**。单平台之后 Swift 确实更省力（系统集成几乎零成本），但 M0 基线与 9 个 crate 已经落地，回退等于推倒重来；更重要的是自绘控件库与捕获抽象一旦绑进 AppKit，V2 就只能重写。
2. **跨平台分层保留**。「业务 crate 不出现 `cfg(target_os)`」这条铁律继续执行，CI 保留 Windows 编译任务——只编译不运行，用编译期守住分层。
3. **代价**：V1 阶段会持续为「看不见的第二个平台」支付设计成本（trait 抽象、平台语义注释），大约占总工时的 5–10%。这笔钱买的是 V2 的可选性，认。

如果 V2 最终不做，这笔抽象成本就是沉没成本——这一点在立项时已经明确接受。

## 窗口层实现修正（2026-12-07）

`fraqon-app` 最初接线时用了 `tao 0.34`（winit 的 Tauri 分支），M0 验证时发现它的 macOS 后端**不转发 IME 预编辑串**：`setMarkedText` 收到的组合串只存进内部变量，对外只发 `ReceivedImeText`（提交串）。自绘文本框靠它写不出来。

`winit 0.30` 的 `WindowEvent::Ime` 完整（`Enabled` / `Preedit(String, Option<(usize, usize)>)` / `Commit` / `Disabled`），已用探针实测通过。**决定：窗口层统一用 `winit 0.30`，`fraqon-app` 在 M1 开工前从 tao 迁回 winit**，此后的窗口、事件、IME 一律以 winit 为准。

## 实测补充（2026-12-07）

覆盖层全屏绘制用 CPU 软缓冲呈现，macOS 3024×1964 @2x 实测中位 33–52 ms、p95 53–78 ms（见 [`../BENCH.md`](../BENCH.md)）。峰值只比 80 ms 阈值低 1.7 ms，**余量不足以承载放大镜与标注预览等每帧变化的内容**。

因此追加第 4 条复议条件：

4. M1 结束前若覆盖层 p95 无法稳定低于 60 ms → 覆盖层切换为 Skia Metal 后端渲染到 `CAMetalLayer`（Windows 对应 D3D12），并保留 CPU 路径作为降级方案。

## 抓帧后端实测（2026-12-07）

M0 第四项验证了 macOS 抓帧，结论对架构有两处影响。

**数据**（3024×1964 @2x，见 [`../BENCH.md`](../BENCH.md)）：`SCScreenshotManager` 单帧整屏转 RGBA 中位 83.9 ms、p95 97.9 ms；缩到 1x 是 52 ms；只抓 1600×1200 选区也要 66.8 ms；弃用的 `CGDisplayCreateImage` 是 43.5 ms。

**结论一：抓帧延迟由 SCK 的固定管线成本主导，不随像素数变化。** 所以「抓帧 → 可显示 ≤ 40 ms」这个指标在 macOS 14+ 上不成立，改口径为「帧就绪 ≤ 100 ms（p95）」，并把 F1 的 80 ms 明确限定为「覆盖层可交互、不依赖帧就绪」——先上蒙版与工具栏，帧到了补绘到底层。这是产品设计层面的调整，不是把指标改松：用户要的是按下热键立刻能拉框。

**结论二：macOS 最低版本定为 14。** 选 `SCScreenshotManager`（14+）而不是自建 `SCStream` 单帧（12.3+），换到的是少一层状态机与更少的自建并发代码。`screencapturekit` 启用 `macos_14_0` feature，部署目标 14.0。放弃 13.x 用户在 V1 阶段接受，V2 若要放宽再补 `SCStream` 路径。

**遗留**：旧 CG 接口快一倍但已弃用，只作为降级快路径登记，不进主路径；若后续实测 SCK 在更长周期内出现更差抖动，可考虑在用户设置里开放「兼容抓帧模式」。

## 追加：抓帧与事件循环的协作方式（2026-12-07，M1）

**决定**：抓帧固定在独立线程执行，结果经 `EventLoopProxy<AppEvent>` 回投主线程；主线程事件循环用 `ControlFlow::Wait` 真正阻塞；覆盖层窗口不进 macOS 原生全屏，改用 `NSWindow` 提升到 `NSStatusWindowLevel + 1` 并 `setFrame` 到整屏。

**理由**：`SCScreenshotManager` 的完成回调依赖主队列，与 winit 的事件循环天然争用主线程。可选项逐个实测后只剩这一条：

| 方案 | 结果 |
|---|---|
| 主线程同步调用 | 死锁（回调排不上主队列） |
| 主线程轮询 channel | 主队列饿死，30 s 超时 |
| 子线程 + `EventLoopProxy` | ✅ 帧能到（172–261 ms） |
| 子线程 + 主线程嵌套泵 `CFRunLoop` | ❌ winit panic（事件重入） |
| winit borderless fullscreen 覆盖菜单栏 | ❌ Space 过渡阻塞主队列，抓帧超时 |

**代价**：帧到达比裸二进制慢约 90–170 ms（回投落地延迟）。已知且接受：首屏可交互与抓帧解耦；要压到 100 ms 以内，走 M2 的常驻管线（复用 filter/config 或常驻 `SCStream`），不再在这条路径上继续调。

**开发期约束**：必须以 `.app` 形态运行（`scripts/bundle.sh`），否则 TCC 授权不稳定。
