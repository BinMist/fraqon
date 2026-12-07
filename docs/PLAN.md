# Fraqon 项目规划

macOS 截图工具（跨平台架构）· 规划版本 v0.5 · 2026-12-07 · 目标：**V1 只发 macOS**

---

## 1. 定位

**Fraqon** 是一个以「即时感」为第一指标的截图工具。纯 Rust 原生实现，不使用 WebView。

**V1 只发 macOS。** Windows 挪到 V2，但代码分层不为「暂时单平台」而塌掉：业务 crate 里仍然不出现 `cfg(target_os)`，平台差异只存在于 `*-mac` 与 `fraqon-platform` 内部。这样 V2 是补一个 `fraqon-capture-win` 加打包，而不是重写。

三条可量化的硬指标，其他一切让位于它们：

| 指标 | 目标 | 说明 |
|---|---|---|
| F1 到覆盖层可交互 | ≤ 80 ms（p95） | 空窗口 25.9 ms；带 Skia 全屏绘制 p95 53–78 ms |
| 空闲常驻内存 | ≤ 80 MB | 含一次未压缩屏幕缓冲 |
| 安装包 | ≤ 25 MB | 不含可选 OCR 模型 |

**范围**：目标是吸收 SnipLite 与 Tendedero 的功能并集，**先在 macOS 上做完**。功能清单、来源、优先级与逐项工期见 [`FEATURES.md`](FEATURES.md)，这里只记结论：

- 功能全集约 **240 人日**（含双平台），单人加缓冲后 **14–16 个月**
- **只做 macOS 并不显著缩短工期**：Windows 专项（第二套捕获、双平台打包、IME 复验）大约省 10–15 人日，真正省掉的是联调与验证负担——不用两套捕获同时对齐、不用两块屏幕切着调 UI
- 分四阶段：**P0 核心闭环**（约 6 个月）→ **P1 增强** → **P2 生态与检索**
- 首个可发布版建议收敛在「区域截图 + 标注 + 贴图 + 本地 OCR + 二维码」，滚动截图与录屏放入 P1

**不做**：V1 不做 Windows；两类都不做云同步、协作、移动端、Linux。

---

## 2. 技术选型

| 层 | 选型 | 理由 |
|---|---|---|
| 语言 | Rust，edition 2024 | 热路径零拷贝、无 GC、单二进制 |
| 窗口 / 事件 / 热键 / 托盘 | `winit` + `global-hotkey` + `tray-icon` | 三平台一致，IME 事件原生支持 |
| 渲染 | `skia-safe` | GPU 加速、文字与阴影质量最优、跨平台视觉一致 |
| 捕获（macOS） | `ScreenCaptureKit`（`objc2`） | 低延迟、支持单窗口 |
| 捕获（Windows） | `Windows.Graphics.Capture`（`windows` crate） | **V2**，抽象 trait 先留好位置 |
| 编码 | `zune-png` / `image-webp` | SIMD |
| 设置 | `toml` + `serde` | 用户可读可改 |
| OCR（M5 可选） | `ort` + PP-OCR | 独立评估，不进 v1 承诺 |

**被否决的三个方案**（详见 `docs/adr/0001-rust-skia-cross-platform.md`）：

- **Swift**：Mac 上最省力、系统集成最完整，但锁死单平台，与跨平台目标直接冲突。
- **Tauri / WebView**：跨平台免费，但透明全屏覆盖层、逐帧跟手的位图、200–400 ms 首帧都在热路径上，破坏核心指标。
- **Slint / egui**：一次写完跨平台，但控件质感与文本编辑能力受限；**留作 M0 输入法验证失败后的兜底**。

对标产品与参考实现的仓库地址、技术栈、值得读的文件见 [`REFERENCES.md`](REFERENCES.md)。

### 关键判断：自绘文本框是可行的

`winit` 提供 `WindowEvent::Ime`，会给出预编辑串、提交串，并支持 `set_ime_cursor_area` 指定候选窗位置。这意味着自绘文本框**不需要自己实现 NSTextInputClient**——拼音组合、候选窗定位由系统完成，我们只负责绘制文本和下划线。这条把自绘路线的最大风险降了一档，但 M0 仍必须实测。

---

## 3. 架构

### 3.1 分层原则

```
fraqon-app        组装、生命周期、事件分发
   ├── fraqon-ui        自绘控件（工具栏、设置页、列表）—— 跨平台唯一 UI 实现
   ├── fraqon-overlay   覆盖层：选区、准星、放大镜、标注绘制
   ├── fraqon-pin       贴图窗口
   ├── fraqon-capture   捕获抽象 trait
   │     ├── fraqon-capture-mac   ScreenCaptureKit
   │     └── fraqon-capture-win   Windows.Graphics.Capture（V2，当前编译为空 crate）
   ├── fraqon-platform  热键、托盘、剪贴板、权限、自启
   └── fraqon-core      纯逻辑，零平台依赖，100% 单测
```

铁律：**业务 crate 里不出现 `cfg(target_os)`**。平台差异只允许存在于 `*-mac` / `*-win` 和 `fraqon-platform` 内部，对外用 trait 抹平。

这条在 V1 只做 macOS 之后**不放松**。它是 V2 的唯一保险：一旦为了「反正只跑 macOS」而在业务层写平台判断，Windows 移植就会从「补一个 crate」变成「翻遍每个 crate」。

### 3.2 窗口模型

```
托盘常驻 ──F1──▶ 覆盖层（每屏一个，预热隐藏）
                    │ Enter / 双击
                    ▼
        ┌───────────┬─────────┬──────────┐
        │ 剪贴板     │ 保存     │ 贴图窗口  │
        └───────────┴─────────┴──────────┘
设置窗 / 权限引导 / 历史 = 独立窗口，非热路径，同样自绘
```

- **覆盖层预热**：启动即创建但隐藏，F1 只做 `show + 抓帧 + 首绘`。macOS 已实测 25.9 ms。
- **多屏 = 多窗口**，每屏独立，共享同一份捕获缓冲切片，避免多屏不同缩放因子的坐标错乱。
- **抓帧与绘制解耦**：捕获线程持有最近一帧（`Arc<Image>`），覆盖层拿引用，零拷贝；只在确认截图时裁剪一次。

### 3.3 坐标空间

四空间用类型区分，禁止裸 `f64` 传坐标。`fraqon-core` 已实现并有 13 个单测覆盖：

| 空间 | 含义 |
|---|---|
| `Physical` | 像素坐标，捕获缓冲坐标系（每屏从 0,0 起） |
| `Logical` | 逻辑点坐标，winit 事件坐标系 |
| `Global` | 跨屏拼接坐标，主屏左上为原点，可为负 |
| `ImageSpace` | 裁剪后图片内部坐标，标注图元一律存这里 |

已覆盖用例：副屏在主屏左侧（全局负坐标）、混合缩放（2x + 1x）、反向拖拽归一化、4K 选区越界裁剪。

### 3.4 输入模型（M0 实测）

自绘文本框不需要自己实现 `NSTextInputClient`，`winit` 已经把 IME 协议接完。实测事件序列（在自绘输入框里打 `nihao`，3024×1964 @2x）：

| 动作 | `winit` 事件 | 光标锚点（物理像素） |
|---|---|---|
| 切到拼音 | `Ime::Enabled` | — |
| 敲 `n` | `Ime::Preedit("n", Some((1,1)))` | 132 → 161 |
| 敲到 `ni hao` | `Preedit("ni hao", Some((6,6)))`，共 5 次 | 一路推进到 280 |
| 空格选词 | `Preedit("", None)` → `Commit("你好")` | 回退到 132 → 提交后 236 |
| 切回 ABC | `Ime::Disabled` | — |
| 敲 `a` | `KeyboardInput{ text: Some("a") }` | — |

候选窗贴着光标弹出，位置随预编辑长度推进（截图留档于 M0 记录）。由此定下四条实现规则：

1. **IME 启用期间，字母键不进 `KeyboardInput`**：整串输入只通过 `Preedit`/`Commit` 到达，不要指望 `text` 字段。
2. **`Commit` 前必有一次空 `Preedit`**：收到空串就清预编辑、重排光标，然后再插入提交串。
3. **每次文本或光标变化都要重设 `set_ime_cursor_area`**，否则候选窗停在旧位置；传 `PhysicalPosition`（逻辑坐标 × scale）才对，传逻辑值会偏一半。
4. **IME 关闭时**（切到 ABC）字符走 `KeyboardInput.text`，退格/回车/空格走命名键分支——两条通路必须都实现，编辑器才算完整。

**tao 走不通**：`tao 0.34` 的 macOS 后端只在 `insertText` 时发 `ReceivedImeText`，`setMarkedText` 拿到的预编辑串被存进内部变量后丢弃，没有对外事件。用它写自绘文本框，用户打拼音时屏幕上什么都不会出现，直到选词提交。**结论：`fraqon-app` 的窗口层从 tao 迁回 `winit 0.30`，M1 开工前完成。**

探针可复现：`cargo run -p fraqon-ime-probe`，事件流水写入 `/tmp/fraqon-ime.log`。

### 3.5 抓帧模型（M0 实测）

`SCScreenshotManager::capture_image` 单帧抓一屏的实测（3024×1964 @2x，20 样本）：

| 路径 | 中位 | p95 |
|---|---|---|
| 整屏原生像素，转 RGBA | 83.9 ms | 97.9 ms |
| 整屏缩 1x，转 RGBA | 52.2 ms | 59.7 ms |
| 选区 1600×1200（2x 像素） | 66.8 ms | 94.6 ms |
| 旧接口 `CGDisplayCreateImage`（弃用） | 43.5 ms | 83.3 ms |

抓帧延迟**几乎不随像素数变化**——这是 SCK 单帧管线每次重建的固定成本，不是带宽问题。因此：

- 抓帧放到独立线程，事件循环只取 `Arc<Frame>`，绝不在 UI 线程上等抓帧；
- 覆盖层先上（蒙版 + 工具栏 + 十字准星），帧到了再补绘到底层，F1 的 80 ms 只约束「可交互」；
- 成品图用 `source_rect` 只抓选区，转换成本随面积下降；
- 旧 CG 接口留作降级快路径，不进主路径（弃用 API 不保证未来可用）。

**M0 结论：40 ms 抓帧指标在 macOS 14+ 上不成立，改为「帧就绪 ≤ 100 ms（p95）+ 首屏可交互不依赖抓帧」。**

---

## 4. 性能预算与测量

所有数值以 `docs/BENCH.md` 为唯一来源，其他文档只引用。测量脚本进 `benches/`，两平台都跑。

| 阶段 | 指标 | 当前 |
|---|---|---|
| 预热窗口唤醒 → 首帧 | ≤ 80 ms | 空窗口 25.9 ms、全屏 Skia p95 53–78 ms ⚠️ |
| 抓帧（整屏 2x）→ RGBA 就绪 | ≤ 40 ms | **83.9 ms ❌**（SCK 单帧固定开销，见 BENCH） |
| 选区松手 → 剪贴板 | ≤ 50 ms | 待测 |
| 空闲常驻内存 | ≤ 80 MB | 待测 |
| 冷启动到托盘就绪 | ≤ 300 ms | macOS 337 ms（含窗口预热） |
| 包体积 | ≤ 25 MB | 待测 |

---

## 5. 里程碑

每个里程碑只在 **macOS 上验收**。原「双平台同时验收」的规则随 V1 范围收敛作废，Windows 相关项统一挪到 V2。

### M0 · 骨架与四个技术验证（已完成 2026-12-07）

| 验证项 | 通过标准 | 状态 |
|---|---|---|
| 预热窗口唤醒延迟 | 隐藏态 `show + 首绘` ≤ 80 ms | ✅ macOS 25.9 ms（空窗口） |
| Skia 真实首帧 | 全屏覆盖层 `show → present` ≤ 80 ms（p95） | ⚠️ macOS p95 53–78 ms，达标但余量仅 1.7 ms；M1 需评估 Metal 后端 |
| 中文输入法在自绘文本框 | macOS `winit` IME 事件 + 候选窗定位正确 | ✅ 预编辑、光标区间、候选窗锚点、提交串全部正确，见 §3.4 |
| ScreenCaptureKit 抓帧 | 抓一帧到可显示 ≤ 40 ms，含权限两条路径 | ⚠️ 权限两条路径 ✅（未授权时 `preflight` 真实返回 false 而非空帧）；延迟 **不达标**：整屏 2x 中位 83.9 / p95 97.9 ms，选区 1600×1200 中位 66.8 ms。详见 §3.5 |

已落地：git 仓库、9 个 crate 的 Cargo workspace、`fraqon-core`（坐标空间 + 选区状态机）、`fraqon-capture` 捕获 trait、`fraqon-platform` 热键与权限契约、`fraqon-ui` 设计令牌、`fraqon-overlay` 覆盖层渲染器（Skia 零拷贝绘制到呈现缓冲）、`fraqon-app` 首帧探针、`fraqon-ime-probe` 输入法探针；27 个单测全绿，`clippy -D warnings` 与 `cargo fmt --check` 通过，CI 覆盖 macOS 与 Windows。数值见 [`BENCH.md`](BENCH.md)。

### M1 · 最小闭环：抓帧 → 框选 → 剪贴板（已完成 2026-12-07）

范围：只做单屏、只做整屏抓帧、只做矩形选区，不做标注、不做热键。目的是把「抓帧 — 覆盖层 — 裁剪 — 输出」这条链在一次真实运行里跑通，并暴露 SCK 与 winit 的协作问题。

| 验收项 | 标准 | 实测 | 状态 |
|---|---|---|---|
| 帧就绪 | ≤ 100 ms（p95，M0 改口径） | 172 / 178 / 205 / 205 / 261 ms，冷启动首帧 519 ms | ❌ |
| 覆盖层可交互 | 首屏不依赖抓帧 | 窗口在抓帧前建好、先上蒙版层，帧到了补底图 | ✅ |
| 选区松手 → 剪贴板 | ≤ 50 ms | 1.86 / 2.32 / 3.04 ms（600×400 px） | ✅ |
| 覆盖层覆盖范围 | 全屏含菜单栏与 Dock | 提到 `NSStatusWindowLevel + 1` + `setFrame(screen.frame())` 后整屏覆盖，菜单栏/Dock 区域亮度比 0.60–0.78（被压暗） | ✅ |
| 选区对齐 | 裁剪结果与框选区域一致 | 模拟拖拽 300×200 点 → 落盘 600×400 px，与同位置截屏逐像素比对一致 | ✅ |

**帧就绪不达标（172–261 ms）**：M0 单测 SCK 是 83.9 ms，进到真实 app 后多出约 90–170 ms，主语是「主线程空闲等待」。抓帧线程拿到帧要经 `EventLoopProxy` 回投，主线程被事件循环阻塞期间主队列服务变慢，回调落地被推迟。这是 M1 不打算现在优化的一项——首屏可交互已经与抓帧解耦，用户可以先拉框；把它并入 M2 的「预热管线」事项（常驻 SCStream 或复用 filter/config，把固定成本摊掉）。

**四条实现结论**（细节与踩坑见 [`BENCH.md`](BENCH.md)）：

1. 抓帧只能在线程里做，结果用 `EventLoopProxy` 回投，主线程必须 `ControlFlow::Wait` 真正阻塞。同步调用会死锁，轮询会饿死主队列，在回调里泵 `CFRunLoop` 会让 winit panic。
2. 覆盖层不能用 winit 的 borderless fullscreen——那会触发 macOS 的 Space 过渡动画并阻塞主队列，抓帧直接超时；要用 `NSWindow` 改窗口层级与 frame。
3. 覆盖层必须在抓帧完成后才 `set_visible(true)`，否则抓到的是自己的窗口；底图铺满即可，不依赖窗口透明（softbuffer 无 alpha）。
4. 开发期必须以 `.app` 形态运行（`scripts/bundle.sh`）。裸二进制的 TCC 记账不稳定，会出现 `preflight=true` 但 `SCShareableContent` 报「用户拒绝捕捉」的自相矛盾状态。

### P0 · 核心闭环（约 6 个月，122 人日）

选区与捕获（多屏、HiDPI、窗口/元素吸附、放大镜取色）、标注七件套与可重编辑文本、自绘控件库与工具栏、设置页、贴图窗口全套、输出与命名、本地 OCR 与二维码、热键托盘自启、双平台打包签名。

验收：混合缩放多屏下选区误差 ≤ 1 物理像素；连续 200 次标注操作内存无增长；撤销 100 步与初始像素一致；唤醒延迟 ≤ 80 ms（p95）。

### P1 · 增强（约 3 个月，59 人日）

滚动截图（自动滚动 + 逐帧匹配 + 重叠裁剪）、录屏（MP4/GIF/APNG/WebP 含音频）、监听系统截图目录、截图翻译、剪贴板监听与分类、八语言、主题与材质。

### P2 · 生态与检索（约 3 个月，59 人日）

顶部"晾衣绳"悬浮面板、拖拽到 App / Finder、Quick Look、笔记与链接卡片、OCR 全文索引与全局搜索、插件系统与市场。

阶段内的取舍与逐项人日见 [`FEATURES.md`](FEATURES.md)。

---

## 6. 风险

| 风险 | 影响 | 对策 |
|---|---|---|
| 自绘控件工作量被低估 | 里程碑全线延期 | 控件全部数据驱动、先做四种基础控件（按钮/开关/下拉/滑块），其余临时用它们拼 |
| 单平台目标让架构悄悄腐化 | V2 移植变成重写 | 业务 crate 禁止 `cfg(target_os)`；CI 保留 Windows 编译任务（只编译不运行），守住分层 |
| Windows 恢复时才发现 API 假设错 | V2 返工 | 与平台相关的假设（坐标系、权限、剪贴板、热键）一律写在 trait 契约里并加注释说明 Windows 语义 |
| macOS TCC 权限每次重装失效 | 用户以为坏了 | Developer ID 签名 + 公证；应用内检测权限状态并引导 |
| 多屏不同缩放坐标错位 | 最致命 | 四空间 newtype + 每屏独立窗口 + 像素级回归用例 |
| Skia 包体积超预算 | 25 MB 目标失守 | 关闭 PDF/SVG 特性，按需裁剪字体 |
| 录屏被当成"顺手加一个" | 拖垮主路径 | 单列为独立产品线（编码器 + 音频 + 权限），进 P1，不与截图共用里程碑 |
| 插件系统过早抽象 | 主路径变慢、接口反复改 | 进 P2；在此之前只留图元扩展点，不做公开契约 |
| 翻译服务不可控 | 功能随时失效 | 多服务商可切换 + 明确告知限流，凭据本地加密 |
| 功能蔓延 | 失控 | 以 `FEATURES.md` 为准，新增功能先进表再排期，不进表不开工 |

---

## 7. 待定

1. ~~**macOS 最低系统版本**~~ → **已定 macOS 14**（2026-12-07）：M0 抓帧选了 `SCScreenshotManager`，它需要 14+，且比自建 `SCStream` 单帧少一层状态机；本项目在 `screencapturekit` 上启用 `macos_14_0` feature，`MACOSX_DEPLOYMENT_TARGET = 14.0`（见 `.cargo/config.toml`）。代价是放弃 13.x 用户，V1 阶段接受。
2. **V2 的触发条件**：V1 在 macOS 上把 P0 做得够稳（连续两周无阻断缺陷）之后再开 Windows，不设固定时间点。
3. **签名证书**：macOS 需 Developer ID + 公证，这是 TCC 权限持久化的前提，属于 V1 阻塞项；Windows 证书随 V2。
4. **设置页是否纯自绘**：当前定为自绘。单平台之后「原生设置窗」的诱惑变大了，但仍不建议——一旦设置页用 AppKit，自绘控件库就永远建不起来，而控件库是 P0 里 15 人日的硬投入。

---

## 8. 环境

| 项 | 现状 |
|---|---|
| Rust | 1.99.1，edition 2024 ✅ |
| skia-safe | 0.158，首次编译 27 s ✅ |
| macOS | 26.6.2，内置屏 3024×1964 @2x |
| Windows | V1 不验证；CI 只编译，V2 前需真机 |
| git | ✅ 已初始化 |

---

## 9. M2 · 能日常使用的最小形态（✅ 2026-12-07）

M1 结束时能「抓一次、框一次、进剪贴板」，但每次都要从命令行启动、抓一帧。M2 把它变成**能挂在菜单栏里天天用**的形态。范围四项，明确不做：标注七件套、贴图窗、OCR、设置页、滚动截图。

### 9.1 全局热键 + 菜单栏常驻 + 权限引导（✅）

| 项 | 结果 |
|---|---|
| F1 → 覆盖层可交互 | 8.2 / 8.9 / 11.0 / 13.5 / 19.4 ms（目标 ≤ 80 ms）✅ |
| 常驻形态 | `LSUIElement=true` agent 模式，菜单栏四角括号图标，菜单「截图 / 退出」 |
| 权限 | 启动检查 + `CGRequestScreenCaptureAccess` 引导；无权限时菜单提示而不是静默失败 |
| 空闲 phys_footprint | 11 MB ✅ |
| 内存 | 每会话 +23.7 MB 的问题已由 ADR 0002 修掉：连续 12 次会话 83→83 MB 不涨 |

实现要点（踩坑都在 `BENCH.md`）：

- 热键走 Carbon `RegisterEventHotKey`（`fraqon-platform/src/macos.rs`），不引第三方。回调里只 `EventLoopProxy::send_event`，不碰窗口——Carbon 回调在事件线程上，直接操作 AppKit 会崩。
- 托盘 `tray-icon` + `muda`，菜单事件同样投 `EventLoopProxy`。
- 常驻后窗口要**按需创建、用完就拆**（`begin_capture` / `end_capture`），否则空窗口会常驻一份整屏缓冲。
- 抓帧仍在子线程 + 回投；`MacCapture` 的 `filter/config` 按「显示器 + 选区」缓存，帧到达从 200 ms 降到 126 ms。

### 9.2 抓帧预热管线（✅ 2026-12-07）

启动时后台线程建好 `MacCapture` 并空抓一帧，把「枚举显示器 + 建 filter/config + 首次编译管线」的固定成本放到用户按 F1 之前；`Arc<MacCapture>` 随 `AppEvent::Warm` 交回主线程，之后每次会话复用同一后端。

| 项 | 改造前 | 改造后 |
|---|---|---|
| 帧到达（整屏 3024×1964） | 126 ms | 89.4 / 90.7 / 91.2 / 97.2 ms ✅（目标 p95 ≤ 100 ms） |

放弃 `SCStream` 常驻流：流式的稳态唤醒和内存开销比「每次重建 + 缓存」更高，收益不覆盖复杂度。

### 9.3 多屏（✅ 代码完成，单屏已验，多屏待真机）

- `DisplayInfo` 增加 `origin`（CG 全局坐标，主屏左上原点、y 向下）。
- 触发时用 `NSEvent::mouseLocation` 取光标点，翻转成左上原点后命中对应 winit monitor，再用（origin, size, scale）在 SCK 显示器列表里找下标。
- 覆盖层按尺寸匹配 `NSScreen`，不再一律铺主屏。
- 抓帧失败就把后端置空，下次重建——顺手兜住显示器热插拔。
- 单测：`main_and_secondary_displays_map_to_their_index`、`对不上任何屏时退回主屏`。

**未验证**：真正的双显示器、混合 DPI（如内置 2x + 外接 1x）连续截图。

### 9.4 输出补齐（✅ 2026-12-07）

剪贴板走 `NSPasteboard`（不用 `arboard`：它在 macOS 只写 TIFF），**先 TIFF 后 PNG**：

| 阶段 | 内容 | 实测 |
|---|---|---|
| 松手即粘 | LZW TIFF 直接进剪贴板（1600×1200 约 322 KB，整屏不压是 23 MB） | 28.0 / 29.8 / 33.1 ms ✅（目标 ≤ 50 ms） |
| 后台补位 | 子线程编 PNG（Skia 一张 1600×1200 固定 53 ms，`quality` 参数对 PNG 无效），回主线程 `addTypes` 追加 PNG，不覆盖 TIFF | 松手后约 +60 ms |
| 落盘 | 同线程写 `~/Pictures/Fraqon/fraqon-YYYYMMDD-HHmmss.png`，同秒重名自动 `-2`、`-3` | 与 PNG 同批完成，不占主线程 |
| 入口 | 托盘菜单「打开截图文件夹」 | — |

**取舍**：不做 ⌘S 保存对话框。`NSSavePanel` 在 winit 事件循环里跑模态的风险（阻塞主队列 / 与 `ControlFlow::Wait` 打架）大于收益，自动落盘 + 一键打开文件夹够用，等有用户抱怨再说。

### 9.5 签名与分发（已定，2026-12-07）

**暂不买 Apple Developer ID**，V1 走 ad-hoc 签名 + 官网直接分发：

- 代价：每次重装/换版本都要重新授权屏幕录制权限（TCC 把 ad-hoc 签名当成换了个 app）；首次打开会被 Gatekeeper 拦，分发说明里要写清「右键 → 打开」或 `xattr -dr com.apple.quarantine`。
- 不做 App Store：沙盒会限制录屏权限与全屏覆盖窗，跟截图工具的产品形态冲突。
- 保留退路：`packaging/Info.plist` 与 `scripts/bundle.sh` 都不写死签名身份，将来买号只需在打包脚本里补一步 `codesign --options runtime` + `notarytool`，不用改代码。

## 10. M3 · 标注（✅ 2026-12-07）

M2 出来的东西能截图、能进剪贴板，但截到「要指的地方」还得再开别的工具画圈。M3 补的是**从截到能用**的最后一段：框完直接画、直接写、直接拖走。

范围按用户圈定：**矩形 / 箭头 / 文字三种标注 + 撤销重做 + 拖拽贴图**。明确不做：马赛克/模糊、序号、高亮笔、可再选中已有标注（当前只支持叠加与撤销）。

### 10.1 分层与坐标

| 层 | 职责 | 关键约束 |
|---|---|---|
| `fraqon-core::annotate` | 纯模型：`Tool` / `Shape` / `TextDraft` / `Annotator`，含撤销栈与 redo 分支 | 不依赖 Skia，坐标一律**相对选区左上角的逻辑点**，20 个单测覆盖 |
| `fraqon-overlay::annotate` | 工具条布局/命中/绘制、标注绘制、`compose_export` | 工具条按逻辑点设计，画布是物理像素，绘制入口统一 `canvas.scale(scale)` 一次 |
| `fraqon-app::macos` | 事件路由：松手进入标注态，工具栏点击、落笔、键盘、IME | 输入态与绘制态互斥，`set_ime_allowed` 只在文字工具激活时打开 |

`MIN_EXTENT = 4.0`：拖动范围小于 4 点不算一条标注，避免误点留下碎屑。草稿不进撤销栈，`release` 时才落一条；正在输入的文字按 ⌘Z 先收掉这个草稿，而不是撤回上一条图形。

### 10.2 交互与快捷键

| 操作 | 结果 |
|---|---|
| 框选后松手 | 进入标注态：选区不压暗、四周压暗，工具条贴在选区下方 12pt（放不下翻到上方） |
| 1 / 2 / 3 | 切矩形 / 箭头 / 文字 |
| 选区内按下拖动 | 落笔；反向拖也成立（`Rect::from_points` 重建） |
| 文字工具点击 | 置 IME 草稿，`Ime::Preedit/Commit` 走系统输入法，回车收字 |
| ⌘Z / ⇧⌘Z | 撤销 / 重做；新标注会清空 redo 分支 |
| ⌘C / Enter | 提交（标注烧进成品） |
| Esc | 输入中先收字，否则收窗 |
| ⌘R | 重抓一帧 |
| 拖出 | 起一次 AppKit 拖拽，成品直接落进目标 App |

### 10.3 拖拽贴图：两个绕不开的坑

1. **拖拽源必须自己定义。** `NSDraggingSession` 要求一个遵循 `NSDraggingSource` 的对象，`NSView` 不符合。`crates/fraqon-app/src/drag.rs` 用 `define_class!` 定义 `FraqonDragSource`，只实现「允许复制」+ 「结束回调」。
2. **覆盖层会吃掉 drop。** 全屏覆盖窗压在目标 App 上，落点被自己接住，目标永远收不到。做法：拖拽开始前 `setIgnoresMouseEvents(true)`，在 `draggingSession:endedAtPoint:operation:` 里恢复——不能用「拖拽结束后下一帧」之类的时间点猜，AppKit 的会话结束回调是唯一可靠时点。

验证用具名 drop 探针（`/tmp/DropProbe.swift`，注册 `.tiff/.png/.fileURL` 并把收到的图尺寸写文件）：600×400pt 选区拖出 → 探针收到 `1200x800`、`op=Copy`；同一次会话拖完后覆盖层恢复正常，点「完成」仍能正常提交（`已保存 fraqon-20261207-230848.png`）。

### 10.4 导出合成

`compose_export(frame, shapes, scale, theme)`：新建 `raster_n32_premul` surface → 画原帧 → `canvas.scale(scale)` 后重画标注 → `read_pixels` 成新的 RGBA8888 `Frame`。没标注时直接返回裁剪结果，不做多余合成。

| 选区 | compose 中位 | 最好 / 最差 |
|---|---|---|
| 1200×800 | 2.1–2.6 ms | 1.96 / 32.19 ms |
| 1600×1200 | 3.9–4.7 ms | 3.81 / 7.86 ms |
| 3024×1964（整屏） | 12.4–13.5 ms | 11.79 / 34.48 ms |

跟 TIFF 写入（28–33 ms）叠加，仍在「松手 → 剪贴板 ≤ 50 ms」预算内；真正的瓶颈依旧是 PNG 编码，所以 PNG 仍走后台线程。

### 10.5 已知取舍

- **标注不可再编辑**：落笔即成图元，只能撤销。要「选中已有标注拖动/改色」得引入命中测试 + 选中态 + 控制点，工作量约等于再做半个 M3，等有明确需求再说。
- **工具条在 Retina 上要先缩放**：画布是物理像素、布局是逻辑点，漏一次 `canvas.scale` 就会「画在 A、点不中」——M3 踩过一次，`hit_toolbar` 和 `draw_toolbar` 现在共用同一套逻辑点口径。
- **中文输入依赖窗口是 key window**：`set_ime_allowed(true)` 后字符进输入上下文，但窗口不是 key 就会丢。`activate_overlay()` 里 `makeKeyAndOrderFront` + `activate` 是必需步骤。

## 11. M4 · 贴图窗 Pin（✅ 2026-12-07）

截完一张图，除了「复制走」和「拖走」，还剩一种最常用的用法：**把它钉在屏幕上当参考**。M4 做的就是这件事——一个无边框、不可缩放（指用户不能拉边）、永远置顶的贴图窗口。

范围按「贴着 M3 长」来划：钉住 → 拖到任意位置 → 滚轮缩放 → Esc 关掉 → ⌘C 复制。明确不做：半透明、点击穿透、右键菜单、多贴图分组/缩略图、把剪贴板里的图直接钉出来。

### 11.1 三个 crate 的分工

| 层 | 职责 | 关键约束 |
|---|---|---|
| `fraqon-pin` | 纯状态：`PinState { zoom, opacity, origin }`、`window_size`、`buffer_size`、`zoom_by_step` | 不碰窗口、不碰 Skia，5 个单测；`MIN_ZOOM 0.1` / `MAX_ZOOM 4.0` / `ZOOM_STEP 1.1` |
| `fraqon-overlay::pin` | `render_pin`：把成品帧铺满 BGRA 缓冲 + 1px 描边 | 复用 `wrap_pixels` 零拷贝表面，`SamplingOptions::Linear` |
| `fraqon-app::pins` | `PinWindow`：建窗、`Presenter` 托管、缩放时换缓冲尺寸 | 每个贴图一个独立 `winit` 窗口，由 `App.pins` 统一持有 |

尺寸换算是这一层最容易错的地方：`window_size = 帧物理像素 ÷ 抓帧 scale × zoom`，算完再 `(v * 1000).round() / 1000` 抹掉 f32 尾差 —— 不抹的话 1.0 倍会算出 1320.0001，`ceil` 成 1321，贴图右侧多一条一像素的缝。

### 11.2 多窗口事件分发

M0–M3 里 `App` 只有一个窗口，`window_event` 收到什么都是覆盖层的。加了贴图之后同一份 `WindowEvent` 会来自多个窗口，所以入口先按 `WindowId` 分流：

```
window_event(id, event):
  if 覆盖层存在且 id 匹配 → 原路径
  else                     → pin_event(id, event)
```

`pin_event` 里：`RedrawRequested` → 重画；左键按下 → `window.drag_window()`（winit 现成的，交给 macOS 自己拖，不自己算位移）；`MouseWheel` → 行增量与像素增量都折成 steps；`Esc` → 关窗并从 `pins` 移除；`⌘C` → 把成品帧重新编码进剪贴板；`CloseRequested` → 同上。修饰键状态要在 `pin_event` 里也更新一次，否则「先点贴图、再按 ⌘C」会读到覆盖层时代的旧状态，判定失灵。

工具栏因此从 7 键变 9 键（Rect / Arrow / Text / Undo / Redo / 拖出 / **钉住** / 完成 / 取消），总宽 438 点，「钉住」夹在拖出与完成之间，因为这两个动作是同一类——「这张图我不复制，我另作他用」。

### 11.3 实测

- 钉住建窗：240×180 → **2.3 ms**，600×400 → 3.7 ms，1200×800 → 14–22 ms（含首帧上屏）
- 重绘：240×180 → 0.3 ms，1200×800 → 1.5 ms；放大到 2640×1760 后单次 22–58 ms（缓冲重分配的那一帧最贵）
- **像素级正确**：钉一块区域后对比「钉住前 / 钉住后」同位置的 300×200 点截图，内区差值为 **0**（整块最大差只出现在 1px 描边上）
- 三张贴图同时存在时 `phys_footprint` 26 MB
- 拖拽、滚轮、Esc、⌘C 都做了真机验证；⌘C 后日志 `贴图已复制到剪贴板（TIFF）`

### 11.4 已知取舍

- **钉住不复制不落盘**：点「钉住」只是钉，剪贴板和 `~/Pictures/Fraqon` 都不动。Snipaste 是「复制 + 钉」一步到位，这里刻意拆开——想留一份的人会去点完成，不想留的人不该被塞一坨剪贴板。
- **不抢焦点的行为没单独处理**：贴图窗默认会拿 key window，所以 ⌘C 要先点它一下。要做到「钉上去完全不打扰当前正在打字的窗口」，得设 `NSWindow` 的 `canBecomeKeyWindow = false`，代价是键盘快捷键全失效（连带 Esc 也失效），先不动。
- **`PinState.opacity` 是留的坑**：字段和 `MIN/MAX` 都在，但没接进渲染——半透明贴图配点击穿透才有意义，单做一半会变成「能调透明但挡住底下的点击」的坏体验。
- **贴图窗没有阴影**：`with_decorations(false)` 之后 macOS 不给窗口阴影，白底内容放在浅色背景上靠那 1px 描边区分。要阴影得自己画或设 `hasShadow`，留给后面统一处理视觉时再说。
