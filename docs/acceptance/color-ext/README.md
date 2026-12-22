# 取色扩展验收（色名 / 模板 / sRGB·P3·Adobe RGB·原生值）

日期：2026-12-15
应用：`dist/Fraqon.app`（0.1.13 本地构建）
样例：纯红图 `#FF0000`，光标放在图中央。

## 交付内容

- 设置页「截图」新增四行：
  - 取色色彩空间：原生值 / sRGB / Display P3 / Adobe RGB
  - 取色格式：HEX / RGB / HSL / 色名 / 自定义模板
  - 同时输出色名
  - 自定义格式模板（显示当前模板，右侧「编辑…」）
- 新增 `T` 键：按设置里的取色格式输出。原有 `H/C`（HEX）、`R`（rgb）、`Z`（十进制）保留，并同样遵循所选色彩空间与色名开关。
- 色彩空间换算在 `fraqon-core/src/color.rs`：抓帧缓冲按 sRGB 解释，P3 / Adobe RGB 用标准矩阵换算；原生值不换算。
- 色名使用 32 个中文色名做加权 RGB 最近邻；距离过远时显示「接近X / 自定义色」。
- 自定义模板占位符：`{hex}`、`{hex_upper}`、`{r}`、`{g}`、`{b}`、`{name}`、`{space}`、`{native}`、`{srgb}`、`{p3}`、`{adobe}` 及对应 `*_rgb` 十进制形式。
- 模板编辑使用原生 `NSAlert + NSTextField`，保存后立即写入设置。

## 真机操作

1. 打开 `/tmp/fq/color-test/red.png`，让纯红图落在屏幕左侧。
2. 光标放在红色区域中央（屏幕点约 `450,350`）。
3. `Option+1` 唤起截图覆盖层。
4. 按 `T`，读取 `pbpaste`。

部分配置通过临时改写 `~/Library/Application Support/Fraqon/settings.json` 后重启应用完成，测试结束已恢复原设置（`color_space=Native`、`color_preset=Hex`、`color_include_name=false`），原始备份在 `/tmp/fq/color-test/settings.backup.json`。

## 剪贴板实测结果

| 场景 | 配置 | `pbpaste` |
| --- | --- | --- |
| 原生值 HEX | Native / Hex / 不输出色名 | `#FF0000` |
| sRGB + 色名 | Srgb / Hex / 输出色名 | `#FF0000 · 红色` |
| Display P3 自定义模板 | DisplayP3 / Custom / `{hex} · {name} · {space}` | `#EA3323 · 红色 · Display P3` |
| Adobe RGB 自定义模板 | AdobeRgb / Custom / `{hex} · {name} · {space} · {adobe}` | `#DB0000 · 红色 · Adobe RGB · #DB0000` |
| HSL | Srgb / Hsl | `hsl(0, 100%, 50%)` |
| 色名 | Srgb / Name | `红色` |
| R 键 | Srgb / Hex | `rgb(255, 0, 0)` |
| Z 键 | Srgb / Hex | `255, 0, 0` |

红色在 P3 中不能保持 255 红通道，`#FF0000` 换算到 P3 得到 `#EA3323`，符合 P3 色域更宽、sRGB 红点落在 P3 内部的预期；Adobe RGB 为 `#DB0000`。

## 实测中发现并修复的问题

第一次 P3 实测输出 `#D74532`，比理论值 `#EA3323` 明显偏灰。原因是 `copy_cursor_color` 先换算了一次色彩空间，`render()` 内部又换算了一次，等于把 P3 数值当 sRGB 再转 P3。已改为把原始 sRGB 交给 `render()`，仅十进制输出在调用方换算；复测得到 `#EA3323`。

## 单测

```text
cargo test --release -p fraqon-core color:: -p fraqon-overlay -p fraqon-config
color::        6 passed
fraqon-overlay 66 passed
fraqon-config  23 passed
```

## 截图

- `01-capture-page.png`：截图设置页顶部，取色键位说明与新增行。
- `02-settings-p3-custom.png`：Display P3 + 自定义模板 + 输出色名 + 当前模板 `{hex} · {name} · {space} · P3 {p3}`。
- `03-template-editor.png`：点击「编辑…」弹出的原生模板编辑窗。
- `04-overlay-sample.png`：纯红图上的截图覆盖层，光标位于取色点。
- `05-clipboard-results.png`：八组真机 `pbpaste` 结果。

## 已知边界

- 当前抓帧管线把 `SCScreenshotManager` 返回的 RGBA 字节按 sRGB 解释，因此「原生值」与「sRGB」在这条管线上数值相同；原生值的含义是“不额外换算的抓帧字节”。
- 模板里 `{adobe}` 是十六进制，`{adobe_rgb}` 是十进制；命名在后续可以再收敛，但不影响当前输出。
- `Option+1` 覆盖层是基于屏幕抓帧的静态图；P3 / Adobe 换算的是抓帧里读到的 sRGB 字节，不是系统级色彩匹配。
