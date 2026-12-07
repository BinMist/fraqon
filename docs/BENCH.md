# Fraqon 性能基准

**本文件是数值的唯一来源。** 其他文档只引用结论，不复制数字。每次改动热路径后重测并按日期追加。

## 目标与实测

| 指标 | 目标 | macOS | Windows | 测量方式 |
|---|---|---|---|---|
| 预热窗口唤醒 → 空窗口首帧 | ≤ 80 ms | **25.9–28.4 ms**（2026-12-07 两次） | 待测 | 探针，`set_visible` 到 `RedrawRequested`，无绘制 |
| 预热窗口唤醒 → 像素上屏（Skia 全屏覆盖层） | ≤ 80 ms | **中位 33–52 ms / p95 53–78 ms**（3024×1964 @2x，20 样本 ×2 轮） | 待测 | 探针，`set_visible` 到 `present()` 返回，含蒙版/选区/工具栏/准星 |
| 窗口预热（创建到可显示） | — | 337.5 ms | 待测 | 同上，仅启动一次计入冷启动 |
| 抓帧（单帧整屏 3024×1964）→ RGBA 就绪 | ≤ 40 ms | **SCK 中位 83.9 / p95 97.9 ms** ❌ | 待测 | 探针 `capture_probe`；旧 CG 对照 43.5 ms，见下 |
| 选区松手 → 剪贴板 | ≤ 50 ms | 待测 | 待测 | 待 M1 |
| 空闲常驻内存 | ≤ 80 MB | 待测 | 待测 | Instruments / VMMap；Windows 用任务管理器 + `GetProcessMemoryInfo` |
| 冷启动到托盘就绪 | ≤ 300 ms | 337 ms（含预热） | 待测 | 进程启动到托盘图标出现 |
| 安装包体积 | ≤ 25 MB | 待测 | 待测 | release 构建后实测 |

## 环境

| 项 | macOS | Windows |
|---|---|---|
| 系统 | 26.6.2（Build 25G83） | 待补 |
| 屏幕 | 内置 3024×1964 @2x | 待补 |
| 工具链 | rustc 1.99.1 | 待补 |

## 记录

### 2026-12-07 · M0 唤醒延迟

- 两次测量 25.9 ms、28.4 ms，预热窗口 `set_visible(true)` + `request_redraw()` 到 `Event::RedrawRequested`。
- 空窗口、无 Skia 绘制，因此这是**上限的乐观值**：加上 Skia 首帧绘制后会上升，M1 前必须用真实覆盖层复测。
- 结论：80 ms 目标有约 2 倍余量，架构可行。
- **后续实测推翻了这条乐观值**：接入真实 Skia 绘制后变为 33–78 ms，见下一条。

### 2026-12-07 · M0 Skia 真实首帧（覆盖层全屏绘制）

绘制内容是代表性覆盖层：全屏蒙版、选区框与 8 个控制点、尺寸标签、十字准星、6 图标工具栏，不是纯色矩形。

| 轮次 | 中位 | p95 | 结论 |
|---|---|---|---|
| 软缓冲 + RGBA8 表面 + `peek_pixels` 逐像素拷贝 | 77.8 ms | 116.9 ms | 不达标 |
| 零拷贝（`wrap_pixels` 直接把呈现缓冲包成 BGRA8888 表面）轮 1 | 33.2 ms | 53.4 ms | 达标 |
| 零拷贝轮 2 | 51.5 ms | 78.3 ms | 达标但余量小 |

分段（零拷贝、达标轮）：唤醒后等待窗口服务器 `RedrawRequested` 约 **14–30 ms**，Skia 光栅 **9–18 ms**，软缓冲 `present()` **0–21 ms**。

结论与风险：

- 逐像素转换那一版的瓶颈是**多出来的全屏拷贝**，改成零拷贝后 p95 从 117 ms 降到 53–78 ms，这一步是质变而不是微调。
- 剩下三块成本里，**窗口服务器唤醒等待（约 20 ms）不受我们控制**，光栅与呈现各占 1/4 到 1/3。
- p95 最好 78.3 ms，离 80 ms 只剩 1.7 ms 余量，**不能算稳过**。M1 要么给覆盖层换 GPU（Skia Metal 后端 + `CAMetalLayer`），要么对静态层做脏区重绘，否则一旦叠加放大镜、标注预览这些每帧变化的内容就会破线。
- 探针复现：`FRAQON_SAMPLES=20 cargo run --release -p fraqon-app`，窗口每轮隐藏 300 ms 再唤醒，20 轮后自动退出并打印中位与 p95。
- Windows 侧未测（无机器），阈值 80 ms 是双平台要求，Windows 的 `Graphics.Capture` 与 DWM 合成路径不同，不能套用 macOS 结论。

### 2026-12-07 · M0 ScreenCaptureKit 抓帧

后端 `screencapturekit 12.0.1`（启用 `macos_14_0`，走 `SCScreenshotManager::capture_image` 单帧），显示器清单在构造时缓存一次，抓帧路径只剩「建 filter → 抓 CGImage → 转 RGBA」。

| 场景 | 帧尺寸 | capture（抓 CGImage） | convert（转 RGBA） | 中位总计 | p95 |
|---|---|---|---|---|---|
| 整屏原生像素 | 3024×1964 · 23.8 MB | 41–58 ms | 23–35 ms | **83.9 ms** | **97.9 ms** |
| 整屏缩到 1x | 1512×982 · 5.9 MB | 42–50 ms | 5–10 ms | 52.2 ms | 59.7 ms |
| 选区 800×600 点 @2x | 1600×1200 · 7.7 MB | 45–77 ms | 8–19 ms | 66.8 ms | 94.6 ms |
| 对照：`CGDisplayCreateImage` 整屏 | 3024×1964 | 17–22 ms | 21–26 ms | 43.5 ms | 83.3 ms |

结论：

- **40 ms 目标不达成**，而且不是差一点：整屏 2x 的 p95 是目标的两倍多。1x 整屏（52 ms）也没进线。
- 瓶颈是 SCK 单帧的**固定开销**：region 从 3024×1964 缩到 1600×1200，capture 只从 ~48 ms 降到 ~50 ms 量级内波动，几乎不随像素数变化。`SCScreenshotManager` 每次都新建管线并等一帧新鲜画面，这笔钱省不掉。
- convert 与像素数线性相关（23.8 MB → 24–35 ms），这部分可控：成品图只抓选区，就只剩 8–19 ms。
- 旧 CG 接口 `CGDisplayCreateImage` 快一倍（43.5 ms），但它在 macOS 14 起被弃用，且 p95 同样差（83.3 ms，抖动来自首次与偶发系统负载）。作为**降级快路径**保留，不做主路径。

由此定下的三条：

1. **指标改口径**：F1（热键 → 覆盖层可交互 ≤ 80 ms）不再包含「画面已就绪」。覆盖层先上蒙版与工具栏（M0 已测 33–52 ms），抓到的帧到了再补绘到蒙版下层。用户感知的是「立刻能开始拉框」，不是「立刻看到截图」。
2. **抓帧挪到独立线程**：抓帧 80 ms 不能压在事件循环上，否则拉框会卡。捕获线程持有最近一帧（`Arc<[u8]>`），覆盖层拿引用；只有确认截图时才裁一次。
3. **成品图只抓选区**：`SCStreamConfiguration.source_rect` + 选区像素尺寸，capture 阶段就裁好，避免整屏 23.8 MB 的搬运。

复现：`cargo run --release -p fraqon-capture-mac --example capture_probe`（`FRAQON_SAMPLES` 控制样本数），对照 `--example legacy_cg_probe`。

两个已修正的坑，写下来避免重犯：

- `CGDisplayPixelsWide/High` 在 HiDPI 模式下返回的是**点的数量**（1512×982），不是 3024×1964。真实像素要读当前显示模式（`CGDisplayCopyDisplayMode` + `CGDisplayModeGetPixelWidth`）。最初按错的尺寸抓，PNG 存下来只有 1512×982，等于自己把 Retina 降成 1x。
- `screencapturekit` 的 `screenshot_manager` 模块被 `macos_14_0` feature 门控，不开 feature 编译期就找不到；Swift 静态库按 12.3 编译，部署目标低于 14 时链接失败，且只装 Command Line Tools 时缺 `libswiftCompatibility56` 的搜索路径，需在 `.cargo/config.toml` 里补 `-L`。
