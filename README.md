# Fraqon

[![CI](https://github.com/BinMist/fraqon/actions/workflows/ci.yml/badge.svg)](https://github.com/BinMist/fraqon/actions/workflows/ci.yml)
[![License: MIT](https://img.shields.io/badge/license-MIT-blue.svg)](LICENSE)

**简体中文** · [English](README.en.md)

![Fraqon 覆盖层：拖出选区、放大镜定位像素、底部标注工具栏](docs/assets/readme/overlay.png)

**一台 macOS 上的截图工具，纯 Rust + Skia 自绘，没有 WebView、没有 Electron。**
截图、标注、贴图、OCR、滚动长截图、录屏、剪贴板历史都在一个二进制里，安装包 3.2 MB。

要求 macOS 14+、Apple Silicon。目前是 Apple Development 稳定签名（未公证），首次打开需在 Finder 里右键选「打开」。

## 装它做什么

| 能力 | 一句话 |
| --- | --- |
| 截图 | 区域 / 窗口 / 多窗口 / 延时 / 固定区域，上次选区 `⌥2` 一键复现 |
| 标注 | 矩形、椭圆、箭头、画笔、荧光笔、马赛克、文字（可再编辑）、序号步骤、局部放大 |
| 滚动长截图 | 框选区域固定，只在框内滚动，拼成一张长图 |
| 贴图 | 截完 `⌥S` 钉在屏幕上，可拖、缩放、调透明度，连贴自动错开 |
| OCR / 翻译 | 本地 Vision 识别，结果窗可连续识别、固定区域复用选区 |
| 录屏 | 选区录制、暂停、麦克风、摄像头浮窗、点击高亮 |
| 取色 | 屏幕取色，八种格式模板、多色彩空间 |
| 剪贴板历史 | 图文混排历史、置顶、写回系统剪贴板 |

![标注工具栏：矩形、椭圆、文字、箭头、画笔、荧光笔、马赛克、局部放大、步骤序号、撤销、拖动、导出、贴图、OCR、确认、取消](docs/assets/readme/toolbar.png)

## 安装

**方式一：Homebrew（推荐）**

```bash
brew trust binmist/fraqon                       # Homebrew 5 对第三方 tap 需要先信任
brew install --cask binmist/fraqon/fraqon
```

cask 会自动去掉隔离属性，装完直接打开即可，不需要右键。更新用 `brew upgrade --cask fraqon`。

**方式二：手动装**

1. 下 `Fraqon-<版本>-arm64.dmg` → 打开 → 把 Fraqon 拖进「应用程序」
2. 首次打开：Finder 里右键 Fraqon →「打开」（未公证，双击会被拦一次）
3. 授予「屏幕录制」与「辅助功能」权限，然后按 `⌥A` 截图

默认热键：`⌥A` 区域截图、`⌥Q` 窗口截图、`⌥O` OCR、`⌥S` 贴图、`⌥W` 录屏、`⌥F` 贴图库。全部可在设置里改。

## 为什么是自己写的

同类工具要么闭源收费，要么用 Electron/WebView 套壳，覆盖层首帧和输入延迟都被拖慢。Fraqon 的覆盖层是自己拿 Skia 画到 `CALayer` 上（见 [ADR 0001](docs/adr/0001-rust-skia-cross-platform.md)）：全屏首帧中位 33–52 ms、p95 53–78 ms，预热唤醒 25.9 ms，指标与口径都写在 [`docs/BENCH.md`](docs/BENCH.md)。

![偏好设置 • 效果：带壳机型、面板材质、阴影、圆角，下方是成品预览](docs/assets/readme/settings-effects.png)

## 开源与分发

- 源码主仓：[github.com/BinMist/fraqon](https://github.com/BinMist/fraqon)（MIT）
- 国内镜像：[gitee.com/binsail/fraqon](https://gitee.com/binsail/fraqon)
- 欢迎提 Issue / PR；构建方式见下方「从源码构建」

## 下载

没有独立官网，安装包同时发在 GitHub Releases 与 Gitee Releases，两边的包字节一致（比对 `.sha256` 即可）。

- GitHub 下载页：[github.com/BinMist/fraqon/releases](https://github.com/BinMist/fraqon/releases)（海外推荐）
- Gitee 下载页：[gitee.com/binsail/fraqon/releases](https://gitee.com/binsail/fraqon/releases)（国内推荐，自动更新的清单也挂在这里）
- 新安装：`Fraqon-<版本>-arm64.dmg`，打开后把 Fraqon 拖进「应用程序」
- 自动更新：`Fraqon-<版本>-arm64.zip`
- 更新清单：[updates.json](https://gitee.com/binsail/fraqon/raw/main/updates.json)
- 发布步骤见 [docs/RELEASE.md](docs/RELEASE.md)

**V1 只发 macOS**；Windows 放进 V2，但代码分层保留（业务 crate 不出现 `cfg(target_os)`），V2 是补平台实现而非重写。

## 状态

V1 的 macOS 功能面已经齐了：截图、标注、贴图、OCR、翻译、滚动长截图、录屏、剪贴板历史、晾衣绳、便签、全局搜索、命令面板与插件市场。当前版本通过 Gitee Releases 分发，更新检查读取仓库里的 `updates.json`。

关键性能结论：

- 预热窗口唤醒 25.9 ms（空窗口）；Skia 全屏覆盖层首帧中位 33–52 ms、p95 53–78 ms
- `winit` 的 IME 预编辑在自绘输入框内可用，`tao` 不可用（[`docs/PLAN.md`](docs/PLAN.md) §3.4）
- ScreenCaptureKit 单帧抓屏：整屏 2x 中位 83.9 ms、p95 97.9 ms —— **原 40 ms 指标不成立**，改为「首屏可交互不依赖抓帧 + 帧就绪 ≤ 100 ms」，见 [`docs/BENCH.md`](docs/BENCH.md) 与 [`PLAN.md`](docs/PLAN.md) §3.5

**系统要求：macOS 14+**（`SCScreenshotManager`）。

开发期必须以 `.app` 形态运行：直接跑 `target/release/fraqon-app` 时 TCC（录屏权限）记账不稳定，会出现「preflight 为 true 但抓帧被拒」的假故障。

## 快速开始

```bash
cargo test --workspace          # 单元测试
./scripts/bundle.sh && ./dist/Fraqon.app/Contents/MacOS/fraqon-app   # 跑截图闭环（Esc 退出，R 重抓一帧）
cargo run --release -p fraqon-app --example overlay_probe  # 首帧探针
cargo run --release -p fraqon-app --example softbuffer_probe  # 窗口上屏最小验证
cargo run -p fraqon-ime-probe                      # IME 探针，打拼音看事件流水，Esc 退出
cargo run --release -p fraqon-capture-mac --example capture_probe      # 抓帧探针（SCK）
cargo run --release -p fraqon-capture-mac --example legacy_cg_probe    # 抓帧对照（旧 CG 接口）
```

## 从源码构建

需要 macOS 14+（Apple Silicon）、Xcode Command Line Tools 与 Rust 1.90+（`rust-toolchain.toml` 里已钉好版本，装了 rustup 会自动切换）。

```bash
git clone https://github.com/BinMist/fraqon.git
cd fraqon
./scripts/bundle.sh          # 编译二进制 + Swift 小工具，产出 dist/Fraqon.app
open dist/Fraqon.app
```

首次构建会拉 Skia 预编译包（`skia-safe`），需要网络通 `release-assets.githubusercontent.com`；国内网络不通时请走代理。

**所有构建和测试都要带 `--release`**：不带会走 Skia 源码编译，单次十几分钟，还容易在 SSL 上下文中失败。

```bash
cargo test --release --workspace
```

## 结构

| 目录 | 职责 |
|---|---|
| `crates/fraqon-core` | 坐标空间、选区状态机。零依赖、零平台代码、可完全单测 |
| `crates/fraqon-capture` | 屏幕捕获抽象，平台实现通过 trait 注入 |
| `crates/fraqon-capture-mac` | ScreenCaptureKit 实现 |
| `crates/fraqon-capture-win` | Windows.Graphics.Capture 实现 |
| `crates/fraqon-platform` | 热键、托盘、剪贴板、权限。唯一允许出现 `cfg(target_os)` 的公共 crate |
| `crates/fraqon-ui` | 设计令牌与自绘控件 |
| `crates/fraqon-overlay` | 覆盖层：选区、准星、放大镜、标注 |
| `crates/fraqon-pin` | 贴图窗口 |
| `crates/fraqon-app` | 组装与生命周期 |

## 文档

- [规划](docs/PLAN.md)
- [功能矩阵与工期](docs/FEATURES.md)
- [性能基准](docs/BENCH.md)
- [参考实现](docs/REFERENCES.md)
- [架构决策 0001](docs/adr/0001-rust-skia-cross-platform.md)

## 许可

MIT，见 [LICENSE](LICENSE)。仓库里的 Swift 小工具（OCR、翻译、录音、截图、摄像头）同样按 MIT 分发，调用的是系统框架，不随包分发第三方二进制。
