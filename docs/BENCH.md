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

### 2026-12-07 · M1 最小闭环（抓帧 → 框选 → 剪贴板）

场景：单屏 3024×1964 @2x，release 构建，`.app` 形态运行，模拟鼠标事件完成一次 300×200 点的框选。

| 环节 | 实测 | 目标 | 结论 |
|---|---|---|---|
| 帧到达（建窗 → 帧可用） | 172 / 178 / 205 / 205 / 261 ms；冷启动首帧 519 ms | ≤ 100 ms（p95） | ❌ 慢 1.7–2.6 倍 |
| 松手 → 裁剪 → 剪贴板 | 1.86 / 2.32 / 3.04 ms（600×400 px） | ≤ 50 ms | ✅ 余量充足 |
| PNG 落盘（同尺寸） | < 5 ms | — | ✅ |
| 选区对齐 | 落盘 600×400 px 与同位置 `screencapture` 逐像素差 0 | 误差 0 | ✅ |
| 覆盖层整屏覆盖 | 菜单栏 / Dock 区域亮度比 0.60–0.78（被压暗） | 盖住 | ✅ |

**帧到达为什么比 M0 的 83.9 ms 慢一倍**：M0 是裸二进制里同步量 SCK，M1 是「子线程抓帧 + `EventLoopProxy` 回投 + 主线程事件循环等待」。多出来的时间花在回投落地：主线程没有空闲泵主队列时，SCK 的完成回调被推迟。抓帧本身仍是一次 84 ms 的固定成本。要压到 100 ms 以内，得把 SCK 的管线和 filter 常驻（M2 事项），而不是继续调这里。

六个坑，按踩到的顺序：

1. **主线程同步抓帧 = 死锁**。`SCScreenshotManager::capture_image` 内部用 condvar 等 Swift 完成回调，而回调派发到主队列；主线程正阻塞在等待上，回调永远排不上。日志会停在「枚举显示器」之后，`grab_display` 不返回。
2. **主线程轮询 channel 也不行**。`AboutToWait` 里 `try_recv` + `WaitUntil(now + 8 ms)`，实测 4 秒内被调用 40979 次，主队列被饿死，SCK 回调 30 秒超时。必须让事件循环真正空闲（`ControlFlow::Wait`）。
3. **在事件回调里泵 `CFRunLoop` 会让 winit panic**：`tried to handle event while another event is currently being handled`（`event_handler.rs:135`）。嵌套泵送会把排队的 winit 事件重入进当前回调。AppKit 的模态对话框那套在这里不能照抄。
4. **TCC 记账跟着「有稳定 bundle id 的 app」走**。裸二进制反复重启后会出现 `preflight()` 返回 true、`SCShareableContent::get` 却返回「用户拒绝了应用程序、窗口、显示器捕捉的TCC」的矛盾状态。打成 `.app`（`packaging/Info.plist` + ad-hoc 签名，`scripts/bundle.sh`）后一次通过。
5. **winit 的 borderless fullscreen 不能用**。`with_fullscreen(Borderless)` 会走 macOS 原生全屏，触发 Space 过渡动画；动画期间主队列被占，抓帧直接超时（观察到 519 ms 那一次与一次 10 s+ 的卡死）。正确的做法是保持普通窗口，用 `objc2-app-kit` 把 `NSWindow` 提到 `NSStatusWindowLevel + 1` 并 `setFrame_display(screen.frame())`——否则普通窗口会被系统压到菜单栏下方，抓到的帧整体下沉 32 pt。
6. **`draw_scrim` 里不要把整块画布也 `Difference`**。`clip_rect(full, Difference)` 会把裁剪区剪成空集，蒙版完全不出现，截图看起来「跟没加蒙版一样」——这个症状很容易被误判成「窗口没上屏」。另外 `kCGWindowMemoryUsage` 只有 2368 字节也**不能**用来判断窗口有没有内容（正常出图的窗口同样是这个值）。

复现：`./scripts/bundle.sh && ./dist/Fraqon.app/Contents/MacOS/fraqon-app`（Esc 退出，R 重抓一帧）；诊断探针 `cargo run --release -p fraqon-app --example softbuffer_probe`（窗口上屏最小验证）。

## 2026-12-07 · M2 第一项：全局热键 + 菜单栏常驻

release 构建，`dist/Fraqon.app`（ad-hoc 签名），主屏 3024×1964 @2x。

| 环节 | 实测 | 目标 | 结论 |
|---|---|---|---|
| F1 → 覆盖层可交互 | **8.2 / 8.9 / 11.0 / 13.5 / 14.0 / 19.4 / 20.1 ms** | ≤ 80 ms（p95） | ✅ 余量 4 倍以上 |
| 帧到达（热键 → 帧可用） | 200 / 264 ms（冷）/ 123 / 126 ms（`filter+config` 复用后） | ≤ 100 ms（p95） | ⚠️ 复用后接近，仍需流式预热 |
| 空闲 phys_footprint | **11 MB** | ≤ 80 MB | ✅ |
| 包体积 | 3.3 MB | ≤ 25 MB | ✅ |

### 内存指标踩坑：RSS 不是内存占用

M2 初期看到「每截一次图 RSS 涨 24 MB」（`ps -o rss`），一路怀疑抓帧路径泄漏。逐层排查后确认**量错了指标**：

- 整屏抓帧会把自身那张 IOSurface **只读映射**进本进程，这些页面算进 RSS，但属于 clean / 可回收页。
- `footprint -p <pid>` 的 `phys_footprint` 才是真实占用。连抓 200 帧（`rss_probe`）后：`RSS 788 MB` vs **`phys_footprint 51–52 MB`**，全程不涨。`leaks` 也只报 14 KB。
- 结论：**判内存一律用 `footprint`，不要用 `ps -o rss`**。这条写进 `rss_probe` 的注释里做回归口径。

顺带发现两处真问题：

1. **`SCScreenshotManager` 每次新建 `SCContentFilter` + `SCStreamConfiguration` 是固定成本大头**（帧到达 200 ms → 126 ms）。已按「显示器 + 选区」做 `filter/config` 单飞缓存（`MacCapture::cache`），命中后 `timing.filter` ≈ 0。
2. **softbuffer 的 macOS 后端每次 `present()` 都新分配一整屏像素缓冲**（`src/backends/cg.rs`：`vec![0; w*h]` → `Box::into_raw` → `CGDataProvider::with_data`），交给 `CALayer.contents`。实测每完成一次截图会话 `phys_footprint` 稳定 +23.7 MB（正好 3024×1964×4），连按 R 重抓每次也 +23.7 MB，10 次会话线性涨到 491 MB。这是常驻进程里必须解掉的问题，`purge_all_caches` / `malloc_zone_pressure_relief` 都无效（不是 Skia 缓存、也不是 malloc 碎片）。修法见 `docs/adr/0002-overlay-present-path.md`。

### 上屏路径改造（ADR 0002）实测

| 项 | 改造前 | 改造后 |
|---|---|---|
| 会话后 `phys_footprint` | 219 → 491 MB（每次 +23.7 MB，线性） | 83 → 83 MB（12 次会话不涨） |
| 冷启空闲 `phys_footprint` | 11 MB | 12 MB |
| F1 → 可交互 | 8–20 ms | 9–20 ms（无回退） |

会话结束后仍留约 72 MB（整屏帧 + Skia 位图 + 呈现缓冲各 24 MB），不涨也不再还，
空闲目标 80 MB 差 3 MB。再往下压要么复用缓冲（收益小），要么等 Metal 后端。

## 2026-12-07 · M2 第 2–4 项（预热 / 多屏 / 输出）

### 抓帧预热：常驻后端 + filter/config 复用

启动即起后台线程建 `MacCapture` 并空抓一帧，把枚举显示器与首次建管线的一次性成本挪到按 F1 之前；之后每次会话复用同一个 `Arc<MacCapture>`。

| 配置 | 帧到达（F1 → 帧可用） |
|---|---|
| 冷启动、每会话重建 | 200 / 264 ms |
| `filter/config` 单飞缓存 | 123 / 126 ms |
| 缓存 + 启动预热 | **89.4 / 90.7 / 91.2 / 97.2 ms** ✅ |

`SCStream` 常驻流没做：稳态唤醒 + 内存开销高于「缓存 + 预热」，收益不覆盖复杂度。

### 多屏

单屏实测会话落在显示器 0，帧到达 79.3 ms；坐标链路是 `NSEvent::mouseLocation`（AppKit 左下原点）→ 翻成左上原点 → 命中 winit monitor →（origin, size, scale）映射 SCK 显示器下标。两个映射单测通过。**双屏 / 混合 DPI 未真机验证**。

### 输出：为什么剪贴板是「先 TIFF 后 PNG」

1. **Skia 编 PNG 一张 1600×1200 固定 53 ms**。`encode_probe` 扫了 quality 100/90/70/50/30/0 六档：耗时全在 35.3–36.1 ms、体积全是 32.8 KB——**PNG 下 `quality` 被忽略**，永远 zlib 默认档。放进主线程就直接顶穿「松手→剪贴板 ≤ 50 ms」。
2. **TIFF 快得多**，但要看压不压：

   | 方案 | 耗时 | 体积（1600×1200） |
   |---|---|---|
   | TIFF 不压缩 | 11.9 ms | 7.50 MB |
   | TIFF LZW | 34.3 ms | 322 KB |

   整屏不压是 23 MB，粘贴方要吞一整个屏幕的裸位图，不划算；取 LZW。

最终链路：主线程写 LZW TIFF（**28.0 / 29.8 / 33.1 ms** ✅）→ 后台线程编 PNG（约 60 ms 后）→ 主线程 `addTypes` 追加 PNG（不清空已有类型）→ 同一线程顺带落盘。

`NSPasteboard` 只在主线程动（`addTypes_owner` / `setData_forType` 都是 AppKit 调用），所以后台只做纯 CPU 的编码和文件 IO，回投用 `EventLoopProxy`。

验证：截完直接 `pb.data(forType:)` 取两种格式落盘比对，`public.png` 243 KB / `public.tiff` 327 KB，两张图内容与颜色一致（CGImage 用 `CGImageAlphaInfo::Last | Order32Big` 组 RGBA8888，没有 R/B 互换）。

## 2026-12-07 · M3 标注

### 绘制与合成

| 项目 | 实测 |
|---|---|
| `compose_export` 1200×800 | 中位 **2.1–2.6 ms**（最好 1.96 / 最差 32.19） |
| `compose_export` 1600×1200 | 中位 **3.9–4.7 ms**（3.81 / 7.86） |
| `compose_export` 3024×1964 | 中位 **12.4–13.5 ms**（11.79 / 34.48） |
| 提交（compose + LZW TIFF + 落盘） | 1200×800 全程 **14.4 ms** 进剪贴板 |
| 拖出编码（PNG，1200×800） | 6–131 KB 视内容而定，与选区复杂度同量级 |

探针：`cargo run --release -p fraqon-app --example annotate_probe`（3 种尺寸 × 7 次取中位）。第一次采样 32 ms 是 Skia surface 首次分配的固定成本，之后稳定。

### 拖拽贴图验证

用 `/tmp/DropProbe.swift` 起的 AppKit 探针窗口（`registerForDraggedTypes([.tiff, .png, .fileURL])`，收到图就把类型与尺寸写 `/tmp/dropprobe.txt`）：

- 600×400pt 选区（含矩形标注）拖到探针窗口 → `types=["public.tiff","NeXT TIFF v4.0 pasteboard type"]`、`image=1200x800` ✅
- 会话结束回调 `op=NSDragOperation(1)`（Copy），覆盖层 `ignoresMouseEvents` 自动恢复 ✅
- 同一次会话里紧接着点「完成」→ `已复制 1200×800（TIFF）14.36 ms` + 落盘 ✅

### 踩坑记录

1. **工具条画在物理像素、命中测试用逻辑点 → 全点不中。** `view.scale=2` 时按钮落在 2 倍坐标上，日志一路 `命中工具条 None`。修法：`draw_toolbar` 内部统一 `canvas.scale(scale)`，`hit_toolbar` 把视口/选区/鼠标位置都除以 scale，两边共用逻辑点口径。
2. **覆盖层吃掉 drop。** 不改 `setIgnoresMouseEvents` 时，拖到哪儿都是自己接住，探针永远收不到；改成拖拽期间忽略鼠标、`draggingSession:endedAtPoint:operation:` 里恢复后一次通过。
3. **IME 需要 key window。** 只 `set_ime_allowed(true)` 不够，字符进输入上下文但没有 focus client 会被丢掉（日志里只有第一个按键有反应）。补 `makeKeyAndOrderFront` + `NSApp.activate` 后中文正常。
4. **`ProtocolObject::from_ref` 而不是 `from_retained`。** `NSImage` / `DragSource` 转成 `ProtocolObject<dyn ...>` 时用 `from_ref(&*obj)`，`from_retained` 返回的是 `Retained<ProtocolObject<_>>`，类型对不上。

顺带看了一眼渲染正确性：`annotate_probe` 会把三种标注烧进一张 1200×800 的图写到 `/tmp/annotate_probe.png`（蓝框 + 双翼箭头 + 白字带黑底衬「Fraqon 标注」），肉眼核对无误——文字图元在导出路径上不带任何缩放错位。

## 2026-12-07 · M4 贴图窗

### 建窗与重绘

| 项目 | 实测 |
|---|---|
| 钉住 240×180 pt（建窗 + 首帧上屏） | **2.3 ms** |
| 钉住 600×400 pt | **3.7 ms** |
| 钉住 1200×800 pt | **14.1 / 20.9 / 22.1 ms**（3 次） |
| 重绘 480×360 缓冲 | 0.32–0.87 ms |
| 重绘 1200×800 缓冲 | 1.14–1.54 ms |
| 重绘 2400×1600（1200×800 帧放大 1 倍） | 6.65–15.62 ms |
| 重绘 3195×2130（同一帧放大 1.33 倍） | 22.7–86.8 ms（含缓冲重分配的帧偏贵） |
| 三张贴图并存 `phys_footprint` | **26 MB**（冷启 12 MB 基线） |

每次缩放会连着触发两次 `RedrawRequested`：第一次是 `request_inner_size` 后的缓冲重建（贵），第二次是尺寸同步后的重画（便宜）。上表按成对记录，取的是两帧的区间。

### 像素级正确性

钉住前拍一张、钉住后拍一张，取同一块 300×200 点区域（600×400 物理像素）逐像素相减：

- 内区（四周各让 8px，避开描边）：**均值 0.000，p99 0.0，最大 0.0** —— 贴图内容与原屏完全一致，1:1 显示没有重采样误差
- 整块最大差异 165 只出现在最外一圈，就是 `render_pin` 画的那条 1px 描边

### 交互验证

- 滚轮 3 档：500×350 → 约 665×465（1.1³ = 1.331），内容同步放大 ✅
- 拖动：从 (150, 740) 拖到约 (340, 830)，窗口跟手 ✅
- Esc：贴图消失，进程继续待机 ✅
- ⌘C：日志 `贴图已复制到剪贴板（TIFF）` ✅
- 三张不同尺寸贴图同时存在，各自独立描边、互不干扰 ✅

### 踩坑记录

1. **f32 尾差把 1320 变成 1321。** `window_size` 除完再乘 zoom 会带出 0.0001 量级的尾巴，`ceil` 之后缓冲比窗口宽一格像素，右侧出现一条缝。先 `(v * 1000).round() / 1000` 再 `ceil`，缝消失。
2. **贴图窗读不到修饰键。** `App.modifiers` 只在覆盖层的事件里更新，贴图窗的 `ModifiersChanged` 被 `pin_event` 忽略，于是「点贴图 → ⌘C」用的是上一次会话的键盘状态，复制判定失效。`pin_event` 里补一次更新即可。
3. **合成事件走 `kCGHIDEventTap` 会静默失效。** 连续做过多轮自动化之后，HID 注入的 F1 不再触发 Carbon 热键（日志一行都没有，进程 `sample` 显示主线程正常阻塞在 `nextEventMatchingMask`）。改用 `kCGSessionEventTap` 立刻恢复。这是探针脚本的问题，不是应用的问题——真键盘不受影响。
4. **工具条翻到选区上方时别按「下方」的坐标点。** 选区贴底（`bottom + 46 + 12 > 屏高`）时 `toolbar_bar` 会翻到上方，我按固定算式点在下方，日志一路 `工具条命中 None`。命中测试本身是对的，是探针坐标算错——顺带确认了翻转逻辑和 `hit_toolbar` 是同一套几何。

## 2026-12-07 · M5 选区吸附 + 放大镜

### 枚举与绘制

| 项目 | 实测 |
|---|---|
| `CGWindowListCopyWindowInfo` 单次枚举（11 个窗口） | **0.6–1.1 ms**（567 / 597 / 708 / 745 / 1113 µs） |
| 吸附刷新节流 | 40 ms（鼠标 120 Hz，全查没必要） |
| 整屏重绘（底图 + 蒙版 + 吸附高亮 + 放大镜） | **34.7–44.5 ms/帧** |
| 同上，关掉放大镜（临时改一行重编译） | **36.2–42.1 ms/帧** |
| 放大镜增量 | **在噪声内（< 2 ms）**，成本全在整屏底图重绘 |

注意第三行：整屏重绘 ~40 ms 从 M3 起就有，不是 M5 引入的。25 fps 拖框可用，但放大镜跟随会有轻微滞后；根治要脏矩形重绘或底图/蒙版分层，单列到 M6 之后。

### 触发链路

| 项目 | 实测 |
|---|---|
| 触发 → 首帧可交互 | **19.5 ms**（另一次 51.8 / 77.3 ms，冷启首轮偏慢） |
| 帧到达 | 95.0 / 102.4 / 206.8 ms（206.8 那次是冷启第一轮） |

### 交互验证

- 悬停设置面板：高亮框吸住**前台**窗口的整块矩形，四角刻线清晰 ✅
- 点击：`选区确认 1400×900，进入标注态`，工具条 9 键正常 ✅
- `C` 键：`取色 #FFFFFF 已复制`，`pbpaste` → `#FFFFFF` ✅
- 放大镜面板：灰色网格 + 主题色中心框 + `#RRGGBB` chip（截图 `/tmp/m5-snap4.png`、`/tmp/m5-edit.png`）

### 踩坑记录

1. **「面积最小」会吸到被遮挡的窗口。** 光标在 Cutra 设置面板上，吸出来的是垫在下面、完全看不见的文本编辑窗口（它面积更小）。改成按合成顺序取第一个命中，单测 `frontmost_wins_over_smaller_occluded_window` 钉住。
2. **白色网格在白色背景上等于没画。** 网格原来是 `rgba(255,255,255,28)`，白底窗口上完全不可见；换成中性灰 `rgba(140,140,140,110)`。中心框也从白色 1pt 改成主题色 1.5pt，任何底色都能看见。
3. **`objc2` 的 `CFDictionary`/`CFArray` 泛型在 CGWindow 这条路上 trait 打不通。** `ConcreteType` 未实现、`list.get()` 要 `Type` 约束，试了几轮没进展，最后改纯 C FFI：`CFArrayGetValueAtIndex` + `CFDictionaryGetValue` + `CFNumberGetValue`（`CF_NUMBER_DOUBLE = 13`），键用 `CFString::from_str("X")` 现造。
4. **合成事件的鼠标与键盘走的不是同一条路。** 这台机器上：键盘必须走 `kCGSessionEventTap`/`kCGAnnotatedSessionEventTap`（HID tap 连续自动化后静默失效，且 F1 有时干脆投不进 Carbon 热键）；**鼠标点击反而只有 `kCGHIDEventTap` 有效**，annotated tap 的合成点击覆盖层收不到（日志一行不加，光标位置却是对的）。为了不被这条卡住，应用加了 `FRAQON_AUTOCAPTURE=<ms>` 启动即抓帧的钩子，脚本只依赖鼠标 + 这个钩子就能跑完「吸附 → 点击 → 取色」。
5. **贴底工具条翻转后再核对一次坐标。** 这次选区 1400×900 顶到 y=46，工具条翻到选区上方（y≈14），按「下方」坐标点击会命中不到按钮。

## 2026-12-08 · M6 偏好设置

### 首开耗时

| 阶段 | 实测 |
|---|---|
| 建 NSWindow（`create_window`） | **62.7 ms** |
| 全尺寸内容重排（`setStyleMask` + 标题栏透明 + 隐藏标题） | **24.3 ms** |
| `Presenter::new`（挂 CALayer） | **< 0.1 ms** |
| 首次绘制 + 上屏（含 Skia 首次加载中文字形） | **40.8 ms** |
| 合计（冷启后第一次打开） | **197.3 ms** |
| 已打开时再点菜单 | `makeKeyAndOrderFront` + 重绘，**< 1 ms** |

三次独立冷启测量：229.6 / 243.2 / 217.6 ms（含 `setup()` 的其他开销），内部拆解稳定在 62 / 24 / 41 ms 三段。同样的包连开第二次（窗口缓存、字体缓存都热）：建窗 33.3 ms、重排 7.4 ms、绘制 25.5 ms，合计 **76.2 ms**——冷启那次多出来的主要是 AppKit 与字体的首次加载。

### 视觉验证

- 离屏探针 `prefs_probe`（五页签 × 明暗 = 10 张）先定视觉，再上真机；暗色下行间发丝线从 `alpha 80` 提到 `120` 才看得见。
- 真机窗口（`screencapture -l<windowid>` 单窗抓取，避免把桌面其他内容拍进来）：通用 / 输出 / 关于 / 深色输出四张，标题栏、红绿灯、分段选中态、滑杆与置灰态、链接行对齐全部正常。
- 交互：点「浅色」→ 主题即时切换且 `settings.json` 里 `theme` 变为 `light`；点侧栏「输出」→ 页签切换；`Esc` 关窗。

### 踩坑记录

1. **Accessory 激活策略让窗口永远是「非活动」外观。** `LSUIElement` 形态下窗口收得到点击、`makeKeyAndOrderFront` 也返回成功，但标题栏与红绿灯一直是灰的，键盘焦点也不进来。开窗时 `setActivationPolicy(Regular)` + `activate()`，关窗降回 `Accessory`，红绿灯立刻变彩色（截图对比 `/tmp/m6-prefs1.png` 与 `/tmp/m6-tab-about.png`）。
2. **合成点击在这台机器上被别的应用抢走。** 屏幕上同时有豆包、Chrome、OrbStack 菜单栏应用在活动，`CGWarpMouseCursorPosition` + HID 点击有时落到别的窗口上：一次把「深色」点成了 Chrome 的前台切换，一次把先前的菜单点开又吞掉第一次点击。结论：验证交互用 `screencapture -l<windowid>` 看结果 + `settings.json` 看副作用，别指望坐标绝对可靠；需要确定性时用 `--prefs-tab=` 直接开窗。
3. **`NSOpenPanel::runModal()` 卡住整个事件循环。** 目录选择期间热键不响应、覆盖层不能开。模态面板本身合理，但调用方要知道这段时间主循环是停的。
4. **`Cargo.toml` 加 `NSOpenPanel` 还不够。** `NSURL` 在 `objc2-foundation` 里是独立 feature，漏加会得到「`NSURL` 未定义」而不是「方法不存在」，排查时要先看 feature 列表。

## 2026-12-08 · M7 标注补齐

### 合成开销（七种形状 + 马赛克）

`annotate_probe` 的样张固定为「矩形 + 箭头 + 文字 + 椭圆 + 正弦画笔 + 荧光笔 + 230×160 马赛克」，马赛克从帧里现取像素。

| 选区 | M3 三件套（中位） | M7 七件套（中位） | 最差 |
|---|---|---|---|
| 1200×800 | 2.59 ms | **2.99 ms** | 5.95 ms |
| 1600×1200 | 5.58 ms | **7.69 ms** | 14.41 ms |
| 3024×1964 | 20.36 ms | **20.91 ms** | 34.05 ms |

马赛克本身的开销可以忽略：9pt 块在 2x 屏上等于 18px，230×160 的马赛克约 26×18=468 次 `draw_rect`，整屏级选区也只有几千次。真正涨的是荧光笔（16pt 粗的折线，抗锯齿覆盖面大得多）。

### 工具条宽度

9 → 13 键后条宽 438 → **514 pt**；1382pt 宽的 13 寸屏居中后左右各余 434pt，1280pt 外接屏也还够。

### 视觉与交互验证

- 离屏样张 `/tmp/annotate_probe.png`：七种形状同图，椭圆归一化、画笔曲线平滑、荧光笔半透明黄、马赛克把背景切块。逐像素量过马赛克块宽：**18 个物理像素连续同色**（9pt @2x），块间无缝。
- 真机 `screencapture -l<winid>`：13 键工具条居中在选区下方；点 `4` 画椭圆、点 `5` 拖直线、点 `6` 出两道黄高亮、点 `7` 在正文上拉一块马赛克——文字被切成方块，命中/高亮态正常（`/tmp/m7-draw.png`、`/tmp/m7-msaic4-crop.png`）。
- 导出路径：提交后落盘的 PNG 里马赛克同样生效，`MosaicSource` 走 `origin=(0,0)`、`ppp=frame.scale`。

### 踩坑记录

1. **合成拖拽的 `mouseUp` 落在工具条上就会当成点按钮。** 测试脚本的拖拽终点一次落在「贴图」上，直接把选区钉成了贴图窗；另一次落在「完成」附近，提前提交并写盘。脚本坐标要避开工具条那条 46pt 高的横带。
2. **白色区域上的马赛克看起来「什么都没画」。** 马赛克取的是块中心像素，一整片白底自然还是白的；要判断它到底有没有生效，得压在文字/纹理上，或者直接量同一行上的连续同色长度。
3. **`screencapture -l` 要认准窗口号。** 托盘应用还有一个 500×500 的辅助窗，用它的 id 抓会拿到一张 1000×1000 的空白图，误判成「没上屏」。

## 2026-12-08 · M8 贴图控件

### 渲染开销

悬停时多画两个 20pt 圆按钮 + 两条对角线（约 40 个绘制指令），`render()` 全量重绘仍然在 **1.6–4.4 ms**（1200×900 缓冲）。悬停状态变化才重绘，鼠标在图上划动不会每帧重画。

### 真机验证

- 悬停右上角：`◐` 与 `×` 两个按钮浮出，悬停的那个底衬由 `alpha 180` 提到 `235`（`/tmp/m8-hover.png`）。
- 连点透明度按钮：1.0 → 0.8 → 0.6 → 0.4，画面逐档变淡，全屏截图里能透过贴图看到下面窗口的内容（`/tmp/m8-op40.png`、`/tmp/m8-full-s.png`）。
- 点 `×`：窗口从 `CGWindowList` 里消失，进程与托盘不受影响。
- 重绘日志：`贴图重绘 1200×900 4.43 / 2.36 / 1.63 ms`，与 M4 的 2.3–22 ms 区间一致。

### 踩坑记录

1. **透明窗口不是「把 alpha 写进像素」就完事。** `Presenter` 的位图信息是 `NoneSkipFirst`（忽略 alpha 通道），逐像素半透明根本不会生效；而且窗口本身不透明时，图层透明度只会跟窗口底色混。正解是 `with_transparent(true)` + `CALayer.setOpacity`，一个像素都不用改。
2. **按下事件不带坐标。** `MouseInput` 里没有 `position`，命中按钮必须记住上一次 `CursorMoved` 的位置；忘了这一步会表现为「点按钮变成了拖窗」。
3. **窄贴图上按钮会互相打架。** 宽度接近 60pt 时两个按钮挤在一起，命中区重叠；按宽度直接砍成「只有关闭」比硬挤更可靠。

## 2026-12-08 · M9 工具栏悬停提示

提示卡只在 `hover` 变化时额外绘制（阴影 2 次 `draw_round_rect` + 卡片 + 发丝边 + 两行文字约 60 条指令），总重绘耗时仍在既有区间内，没有引入新的帧预算项。

### 真机验证

- 鼠标停在「矩形」按钮上：按钮上方 10pt 浮出「矩形工具 / 快捷键 1」卡片，尺寸 92×58 pt，阴影与发丝边在白色选区内容上清晰可辨（`/tmp/m9-tip3.png`）。
- 实测卡片中心与按钮中心像素级重合（物理 959.5 / 959.5）。

### 踩坑记录

1. **选区会被窗口吸附改写，工具条位置不能手算。** 上一轮按「拖 300,150→900,600 所以条在 343..857」取点，实际落空。正确做法是从截图里量条的真实像素范围（本例逻辑宽 598pt = 7×34 + 2×34 + 4×52 + 12×6 + 12），再换算按钮中心。
2. **白底截图上看不见白卡片。** 只画 `surface_raised` 底时，卡片压在白色内容区里等于隐形，必须补 1pt 边。

## M10 文字可重编辑

| 项 | 结果 |
|---|---|
| `cargo test --workspace` | 101 通过（core 41 / overlay 26 / config 10 / ui 7 / pin 6 / 其它 11） |
| `clippy --all-targets` | 零告警 |
| 文字底衬/命中一致性 | `text_metrics` / `text_bounds` / `text_hit` 同源 |
| 编辑后撤销 | 回退到原文案，重做回到新版（单测） |
| 离屏样张 | `examples/text_probe` → `/tmp/text_probe.png` |
| 真机 | 点中文字进编辑态、光标出现；键盘注入受限于前台窗口，未跑通自动打字 |

注：本轮构建环境遇到 App Store 正在安装 Xcode 导致 `cc` 要求接受 Xcode 许可（`sudo xcodebuild -license accept`），改用 `DEVELOPER_DIR=/Library/Developer/CommandLineTools` 打包绕开，工具链本身无需改动。

## M11 截图选项与成品效果

| 项 | 结果 |
|---|---|
| `cargo test --workspace` | 110 通过（config 13 / core 41 / overlay 34 / ui 7 / pin 6 / 其它 9） |
| `clippy --all-targets` | 零告警 |
| 成品装饰耗时（480×300@2x，圆角 12 + 阴影 28） | 3.1 ms |
| 成品尺寸变化 | `w+2×(1.5×shadow+2)`，随 `Frame.size` 一起走，落盘正确 |
| 设置页离屏样张 | `examples/prefs_probe` → `/tmp/prefs-*-{light,dark}.png` |
| 真机 | `FRAQON_AUTOPREFS=2` 截图确认「效果」页签布局与置灰态 |
| 截取光标 | `showsCursor` 随偏好重建后端，未做真机逐项比对 |

## M12 标注页：工具键位可改

| 项 | 结果 |
|---|---|
| `cargo test --workspace` | 113 通过（config 15 / core 41 / overlay 34 / ui 7 / pin 6 / 其它 10） |
| `clippy --all-targets` | 零告警 |
| 改键往返 | 点键帽 → 按 `9`，矩形键位 `1 → 9`，`settings.json` 同步落盘 |
| 标注页行数 / 行高 | 14 行；普通 25 pt、按钮行 30 pt、默认工具行 48 pt，卡片不压底部说明 |
| 离屏样张 | `examples/prefs_probe` 的「标注」页（明暗各一张） |
| 未知项 | 「恢复默认键位」按钮的命中未在真机点通（坐标换算受限），逻辑由 `apply_prefs_item` 覆盖 |

## M13 贴图设置页：三个热键 + 默认外观

| 项 | 结果 |
|---|---|
| `cargo test --workspace` | 114 通过（config 16 / core 41 / overlay 33 / ui 7 / pin 6 / 其它 11） |
| `clippy --all-targets` | 零告警 |
| 全局热键 | F1 / ⌥S / ⌥H 三条同时注册成功，日志逐条确认 |
| ⌥S → 贴图 | 692×698 的剪贴板 PNG 在光标处建窗，端到端约 0.4 s（含解码） |
| ⌥H 切换 | 隐藏/显示各一次，日志计数正确 |
| 双击关闭 | 0.45 s 内两次点中心即关窗 |
| 设置页 | 7 页签；「贴图」页 8 行，卡片不压底部说明 |
| 离屏样张 | `examples/prefs_probe` 的「贴图」页（明暗各一张） |
| 已知限制 | 设置页坐标换算需 +12 pt 偏移才能点中（沿用 M11/M12 的脚本经验） |

## 品牌 logo 落地

| 项 | 结果 |
|---|---|
| `AppIcon.icns` | 16/32/128/256/512 + @2x 共 10 张，450 KB |
| 包体积 | 3.9 MB → 5.1 MB（icns 与两张横向 logo 内嵌） |
| 菜单栏图标 | 32 × 28 的 2x 位图（图形 28 × 24），按 2 像素/点声明 → 16 × 14 pt；Retina 上 1:1 贴像素 |
| 侧栏 logo | 22 pt 高（宽 68 pt），明暗两版自动切换 |
| 真机 | 菜单栏、Finder 图标、设置窗侧栏三处均已换成新 logo |

## 设置页行距

| 项 | 结果 |
|---|---|
| 窗口 | 800 × **660**（原 556） |
| 标注页行高 | 32 pt（原 25），键帽 26 pt（原 22） |
| 贴图页行高 | 44 pt；键帽行 50 pt；重置行 36 pt |
| 卡片底边 | 标注页 620，仍在「底部说明」之上 |
| `cargo test --workspace` | 114 通过 |

## 覆盖层闪黑

| 项 | 结果 |
|---|---|
| 修复前 | 触发后出现 2 帧纯黑（`(1,4,7)`，约 40 ms），在抓帧等待期内 |
| 修复后 | 242.8 → 163.9 直接切换，无黑帧 |
| 触发 → 上屏 | 42 ms（黑屏版）→ 约 230 ms（含抓帧 + 整帧绘制） |

## M14 截图模式（延时 / 窗口）

| 项 | 结果 |
|---|---|
| 延时 3 秒 | 触发 → 开工 3.3 s，期间不建窗 |
| 光标下窗口 | 命中 960 × 720 @ (276, 91)，直接进标注态 |
| 测试 | 118 通过 |

## 装饰层补丁（2026-12-13）

| 项 | 结果 |
|---|---|
| 场景 | 3024 × 1964，740 × 400 点选区（1480 × 800 物理像素），标注态，120 次 8 ms 鼠标移动 |
| 旧方案 | 每帧整屏装饰缓冲：p50 **29.97 ms**，p95 **65.13 ms** |
| 新方案 | 静态整屏蒙版 + 局部不透明补丁 + 两个 1px 十字线图层：p50 **9.87 ms**，p95 **10.54 ms**，最慢 18.9 ms |
| 补丁尺寸 | 1660 × 1040（选区外扩 90 / 90 / 90 / 150） |
| 光栅 / 呈现 | 约 3.5 ms / 6.3 ms |
| 备注 | 补丁底图与蒙版改为局部坐标绘制；整屏平移后做 Difference 裁剪会漏压左上角 |

## 悬停吸附高亮图层（2026-12-13）

| 项 | 结果 |
|---|---|
| 问题 | 无选区悬停窗口时，snap 高亮把补丁区扩到近整屏，重绘回到 20–30 ms |
| 方案 | snap 拆成 4 条边框 + 8 条角刻线 CALayer，只改 frame/背景色；补丁不再包含 snap |
| 场景 A | 无选区，120 次 8 ms 鼠标移动（同一窗口）：p50 **0.05 ms**，p95 **0.19 ms**，最慢 0.87 ms |
| 场景 B | 无选区，两个窗口间每 80 ms 来回切换 100 次（含 50 次 12 图层重排）：p50 **0.03 ms**，p95 **0.10 ms**，最慢 0.62 ms |
| 场景 C | 400 × 300 点选区标注态回归：p50 **5.66 ms**，p95 **10.09 ms** |
| 备注 | 首次上屏整屏绘制约 31 ms 不计入悬停；图层颜色随主题 accent 同步更新 |

## 2026-12-28 · 蒙版先上屏 + 直读 CGImage 像素（0.1.17）

两条改动都冲着「按下快捷键到能拖框」这一段，BENCH 里第一次把**真实链路**（而不是探针口径）压到 140 ms 以内。

### 1. 蒙版先上屏，不再等抓帧

| 项 | 改造前 | 改造后 |
|---|---|---|
| 触发 → 整屏变暗（首次可见） | 200–220 ms（等帧回来才 `set_visible`） | **13–28 ms** |
| 触发 → 帧到达 | 123–126 ms | **87–91 ms** |
| 触发 → 可交互（激活完成） | 207–220 ms | **134–138 ms** |

做法：建窗、画好暗蒙后立刻 `set_visible(true)`（**不** activate），底图层留空；帧回来再补冻结画面并激活。两点必须守住：

- 不提前 activate：前台 App 收到 `resign active` 会让弹出菜单/气泡先消失，冻结帧里就拍不到。
- 抓帧不能拍到自己：`request_capture` 已经把覆盖层窗口号显式交给 `set_exclude_window`，不依赖 SCK 的窗口枚举时序。实测成品无自身蒙版（区域与窗口两种模式都核对过）。

例外：前台 App 自己挂着浮动窗口（layer 3–19 的菜单 / popover）时退回旧路径，避免提前上屏的一次点击把菜单点没。判据必须**限定为前台 App 的 pid**——第一版按全屏扫描判，误把系统常驻的 3 层窗口当成弹窗，导致每一轮都退回旧路径（日志里一次「蒙版先上屏」都没有）。

### 2. 直读 `CGImage` 像素，绕开 `CGBitmapContext` 重绘

`rgba_data()` 内部把整幅图重绘一遍。实测 SCK 输出是 **32 位 BGRA、bytesPerRow 有 96 字节 padding**，可以直接取 provider 字节、逐行「读 BGRA → 写紧凑 RGBA」。

| 路径 | 1x 1512×982 | 整屏 3024×1964 |
|---|---|---|
| A `rgba_data()`（CGBitmapContext 重绘） | 4.65 ms | 24–35 ms |
| B provider 取字节 + 行拷贝 + swizzle | 0.40 ms | **3.1–5.8 ms** |

整屏抓帧总计（`capture_probe`）：**83.9 ms → 40–50 ms**（中位 40.3，p95 49.8）。位深不是 8/32 或 provider 不可读时自动退回 `rgba_data()`。中心像素与 A 路径逐字节一致（`examples/pixel_path_probe.rs` 内置断言）。

### 3. 排除窗口的等待步长

覆盖层提前上屏后，抓帧端必须等它出现在 SCK 的窗口列表里才能排掉，这段等待算在「帧到达」内。每次 `SCShareableContent::get()` 本身 20–30 ms，所以：

| 步长 | 结果 |
|---|---|
| 40 ms（原） | 帧到达 104–121 ms（多睡的时间白算） |
| 5 ms | **更差**（枚举次数翻倍，121 ms+） |
| 20 ms（现） | 87–91 ms |

真正的解是让覆盖层窗口对象常驻复用（SCWindow 句柄可缓存、连窗口登记都省掉），留待下一轮。

### 未做

- 「可交互」仍含帧到达后的 `Data::new_copy`（23.8 MB）+ Skia 建图 + `present` 约 45 ms，搬到后台线程还能再省几毫秒。
- Skia Metal 后端（p95 余量问题）与 loupe/标注预览的每帧成本，等上面几项稳定后再碰。

## 2026-12-28 · 底图原生直挂 + 窗口图并行（0.1.18）

上一轮把「帧到达」压到 87–91 ms，但**帧到达 → 可交互**这一段还有 45–55 ms，全压在底图上屏上。拆开看，这段时间分三块：

| 环节 | 耗时 | 为什么这么贵 |
|---|---|---|
| `set_backdrop` → `Data::new_copy` + `raster_from_data` | 0.7–1.2 ms | 24 MB 拷进 Skia 的 `Data` |
| `draw_base`（Skia 把整屏底图画进缓冲） | 6.3–16.8 ms | `draw_image_rect` 带双线性滤波，等于整屏重采样 |
| `present()`（建 CGImage + `CATransaction::commit`） | **20–31 ms** | `commit` 同步把 24 MB 位图传上 GPU（建图只要 10 µs，全卡在 commit） |

### 1. 底图直接挂原生 `CGImage`

抓帧回来的 CGImage 底下是 ScreenCaptureKit 的 IOSurface。把它原样当 `CALayer.contents`，合成器零拷贝取用，上面三块全消失：

| 项 | 缓冲路径 | 原生直挂 |
|---|---|---|
| 底图上屏总计 | 33–45 ms | **2.3–4.5 ms**（热态 3 µs–3 ms） |
| 帧到达 → 可交互（区域模式） | 45–55 ms | **4.6–8.4 ms** |

落地点：`fraqon-capture-mac` 新增 `NativeFrameImage`（+1 持有的 `CGImageRef`，`Drop` 里 `CGImageRelease`），`MacCapture::last_image` 只在整屏抓帧时写（ROI 抓帧尺寸对不上整屏底图，不写）；`Presenter::present_base_native` 直接 `setContents`。

两条必须守住的约束：

- **尺寸必须等于底图缓冲像素**（`NativeFrameImage::pixels()` 与 `Presenter::base_size()` 逐字节比对），否则退回缓冲路径——不对就整屏错位。
- **底图被局部像素换过就不能用原生图**（窗口模式贴了干净窗口进来）。`backdrop_patched` 标记这件事，`replace_window_backdrop` 里置位。

iOSurface 不会被 SCK 回收复用：CGImage 持有它对 IOSurface 的引用，池子只能另开一块。

### 2. 窗口模式：窗口图与整屏帧并行抓

窗口模式一直有个串行等待：整屏帧回来之后才去抓「光标下那块窗口的干净内容」（75.5 ms），因为要等 `window_hit_under_cursor`。实际上命中窗口在触发那一刻就能算出来（`CGWindowListCopyWindowInfo` 只读几何），所以改成两条线程同时发：

| 项 | 串行 | 并行 |
|---|---|---|
| 触发 → 可交互（窗口模式） | 236–242 ms | **181–196 ms** |
| 帧到达 → 可交互 | 98–114 ms | **38–41 ms** |

结果按窗口号对齐：`AppEvent::WindowClean` 带回窗口号，帧到达时重新命中的窗口号一致才采用，不一致就现抓（原路径完全保留）。

顺手把「干净窗口贴回底图」的逐像素 alpha 判断改成**整行快路径**：整行不透明就一次 `memcpy`。窗口图只有圆角那几个像素带 alpha，所以 2560×1704 下省掉几百万次分支判断。

### 现状（真实链路，真机 1512×982 @2x）

| 模式 | 触发 → 可见 | 触发 → 帧到达 | 触发 → 可交互 |
|---|---|---|---|
| 区域（⌥A） | 13–24 ms | 107–149 ms | **126–150 ms** |
| 窗口（⌥Q） | 15–23 ms | 131–136 ms | **181–196 ms** |

剩下的全部在「帧到达」之前，也就是 SCK 那一趟（含 `SCShareableContent` 枚举 + `SCScreenshotManager` 抓 3024×1964）。要继续压只有两条路：覆盖层窗口对象常驻复用（连窗口登记都省），或改用常驻 SCStream 拿最新帧。

### 显示正确性核对

原生直挂会不会被合成器插值糊掉？用边缘梯度验：覆盖层截图的梯度 / 干净桌面梯度 = 0.548–0.564，与蒙版系数 0.553 一致，说明是 1:1 像素对映，没有额外重采样。

## 2026-12-28 · 覆盖层隐身 + 省枚举 + 权限缓存 + 抓帧前置并行（0.1.19）

上一节之后还剩三笔固定成本，都在抓帧线程里，和 SCK 的合成时间叠在一起：

| 段 | 实测 | 处理 |
|---|---|---|
| `CGPreflightScreenCaptureAccess` 权限检查 | 9.6–13.1 ms | 缓存 30 s（`screen_permission_cached`）。权限中途被撤销时，最迟半分钟重新发现；缓存未过期就撤了，抓帧本身也会返回权限错误 |
| `own_windows()` 每轮 `SCShareableContent::get()` | 30–36 ms | 覆盖层改设 `NSWindowSharingType::None`（`hide_window_from_capture`），SCK 根本看不到它，于是整段枚举可以跳过，`exclude_window` 只作兜底 |
| 抓帧要等蒙版上屏之后才发起 | 12–27 ms | 把 `request_capture()` 提到 `paint()`/`set_visible()` 之前，抓帧与画蒙版/提交图层并行 |

第三项依赖前一项：覆盖层在抓帧发起时**还没显示**，SCK 本来也拍不到它，再加上 sharingType=None 的隐身，先后顺序不再影响正确性。成品核对：区域模式 700×700 成品全画幅 `(29,35,43)` 单值（叠加蒙版会掉到 ~13），窗口模式 2400×1808 无灰蒙。

### 效果（真实链路，真机 1512×982 @2x，5 轮）

| 项 | 0.1.18 | 0.1.19 |
|---|---|---|
| 抓帧线程起于（触发起算） | 12–16 ms | **5.3–7.3 ms** |
| 触发 → 蒙版可见 | 13–24 ms | **12.5–15.5 ms** |
| 触发 → 帧到达 | 65–107 ms | **68.6–100 ms**（中位 ≈ 69） |
| 触发 → 可交互 | 84–150 ms | **81–112 ms**（中位 ≈ 87） |

剩下的大头全是 `SCScreenshotManager` 的 `capture` 本身（58–85 ms，整屏 3024×1964 合成），再往下只有常驻 `SCStream`（已被否），或窗口对象常驻复用（省的是登记而非合成）。`convert` 5.4–11.8 ms 是整屏 BGRA→RGBA swizzle，底图已走原生 CGImage 不再需要它，改成按需转换还能再省这一笔。

窗口模式本轮只做了正确性回归（帧到达 168.6 ms / 可交互 329.3 ms，帧后 145 ms 在等干净窗口图）。
