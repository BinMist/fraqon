# Fraqon

截图工具。纯 Rust 原生实现，不使用 WebView，全部界面自绘。

**V1 只发 macOS**；Windows 放进 V2，但代码分层保留（业务 crate 不出现 `cfg(target_os)`），V2 是补平台实现而非重写。

## 状态

M0（骨架与技术验证）进行中。已有覆盖层渲染器与首帧探针，尚无截图功能。

已验证：

- 预热窗口唤醒 25.9 ms（空窗口）；Skia 全屏覆盖层首帧中位 33–52 ms、p95 53–78 ms
- `winit` 的 IME 预编辑在自绘输入框内可用，`tao` 不可用（[`docs/PLAN.md`](docs/PLAN.md) §3.4）
- ScreenCaptureKit 单帧抓屏：整屏 2x 中位 83.9 ms、p95 97.9 ms —— **原 40 ms 指标不成立**，改为「首屏可交互不依赖抓帧 + 帧就绪 ≤ 100 ms」，见 [`docs/BENCH.md`](docs/BENCH.md) 与 [`PLAN.md`](docs/PLAN.md) §3.5

**系统要求：macOS 14+**（`SCScreenshotManager`）。

## 快速开始

```bash
cargo test --workspace          # 单元测试
cargo run --release -p fraqon-app                  # 首帧探针，画一次覆盖层后退出
FRAQON_SAMPLES=20 cargo run --release -p fraqon-app  # 20 轮采样，打印中位与 p95
cargo run -p fraqon-ime-probe                      # IME 探针，打拼音看事件流水，Esc 退出
cargo run --release -p fraqon-capture-mac --example capture_probe      # 抓帧探针（SCK）
cargo run --release -p fraqon-capture-mac --example legacy_cg_probe    # 抓帧对照（旧 CG 接口）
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

MIT
