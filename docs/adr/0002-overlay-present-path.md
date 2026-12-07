# ADR 0002 · 覆盖层上屏路径：自持 CGImage，而不是 softbuffer 默认 present

- 状态：**已实施（2026-12-07）**
- 日期：2026-12-07
- 关联：ADR 0001（Rust + Skia 自绘）、`docs/BENCH.md` §2026-12-07 M2

## 背景

覆盖层用 `softbuffer` 把 Skia 画好的像素推到窗口。macOS 后端（`softbuffer-0.4/src/backends/cg.rs`）的 `present()` 实现是：

```rust
let buffer: *mut [u32] = Box::into_raw(self.buffer.0.into_boxed_slice()); // 每帧一整屏
CGDataProvider::with_data(..., Some(release))
CGImage::new(..., data_provider, ...)
layer.setContents(Some(image.as_ref()))
```

也就是说**每次上屏都新建一块 `宽×高×4` 的匿名内存**，并通过 `CGDataProvider` 把它挂到 `CALayer.contents` 上。实测在 3024×1964 的屏上，每完成一次截图会话（1–2 次 `present`）进程 `phys_footprint` 就永久 +23.7 MB，十次会话线性涨到 491 MB。`leaks` 报 0 处真实泄漏、`purge_all_caches()` 与 `malloc_zone_pressure_relief()` 均无效——说明这块内存被 Core Animation / 窗口服务侧持有并延迟释放，我们控制不了释放时机。

对常驻托盘应用（一天几十次截图）这是不可接受的：一天下来能吃掉 1 GB 以上。

## 决策

**覆盖层不再依赖 `softbuffer` 的 present 路径**，改为自持一块常驻像素缓冲 + 自持 `CGImage`：

1. 渲染器持有一块 `Vec<u32>`（整屏像素），只分配一次，窗口尺寸变化时才重建。
2. 每帧 Skia 直接画进这块缓冲（`surfaces::wrap_pixels`，零拷贝，M0 已验证）。
3. 用 `objc2-core-graphics` 建一个 `CGImage`，其 `CGDataProvider` 直接引用这块常驻缓冲，`release` 回调为空（内存归我们自己管）。
4. `CATransaction { disableActions = true }` 内 `layer.setContents(image)`；窗口隐藏时把 `contents` 置 `None`。
5. 保留 `softbuffer` 只作为**非 macOS 目标**的临时后端，V2 时 Windows 走 GDI/DirectComposition。

## 备选方案

| 方案 | 优点 | 否决理由 |
|---|---|---|
| 保持 `softbuffer`，忍 +23.7 MB/会话 | 零改动 | 常驻场景一天 >1 GB，用户会当成内存泄漏 |
| 每会话结束重建 `Surface` | 简单 | 增长量不变（每次 present 都新分配） |
| Skia Metal 后端（`skia-safe` + Ganesh/Metal） | 一次解决内存与延迟，后续动画/模糊免费 | 先要建 Metal 上下文与 `MTKView` 生命周期，M2 阶段投入过大；ADR 0001 里本就把它列为「p95 稳不住 60 ms」的应急方案 |
| 自持 `CGImage`（本决策） | 改动集中在一个文件，内存一次性，仍然零拷贝 | 需要自己管 `CGDataProvider` 生命周期与 `backingScale` 的坐标换算 |

## 代价

- 需要自己保证「缓冲写入 → `CGImage` 提交」之间的可见性（同线程顺序执行即够，但要在注释里写明）。
- 窗口 `backingScaleFactor` 与 `SCDisplay` 的像素尺寸要在建窗时对齐并断言，否则 2x 屏上会糊或错位。
- 这是 macOS 专属代码，必须放在 `fraqon-app/src/macos.rs`（或同 crate 的 `present.rs`）里，业务 crate 不感知。

## 实施结果

- 落地在 `crates/fraqon-app/src/present.rs`：常驻 `Vec<u32>` + 每帧新建的 `CGImage` 头（KB 级），
  `CGDataProvider` 的释放回调留空（内存归 `Presenter`）。
- 必须挂在**子图层**上（`root.addSublayer`），直接写 view 自己的 layer 会被 AppKit 覆盖——这一点
  softbuffer 的 macOS 后端也是这么处理的。
- 实测：12 次会话 `phys_footprint` 83 MB → 83 MB（改造前每次会话 +23.7 MB，10 次到 491 MB）。
  会话结束后仍留约 72 MB（帧 24 + Skia 位图 24 + 呈现缓冲 24），属于「不涨但不还」，
  空闲目标 80 MB 差 3 MB，暂接受。

## 验收

- 连续 20 次截图会话，`footprint -p <pid>` 的 `phys_footprint` 不再随会话增长。
- `F1 → 覆盖层可交互` 不回退（当前 8–20 ms）。
- 覆盖层整屏覆盖、菜单栏/Dock 压暗与 M1 一致（亮度比 0.60–0.78）。
