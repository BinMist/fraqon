# 参考实现与对标产品

本文件记录研究过、需要长期跟踪的外部项目。每条只写「它是什么、看哪里、能拿走什么」，不做评价性总结。

---

## SnipLite

- 官网 / 仓库：https://github.com/GxDongV/SnipLite
- 平台：Windows 10 2004+（仅）
- 技术栈：C# / .NET 10（`net10.0-windows10.0.19041.0`），WinForms 主体 + WPF 材质（Mica）
- 依赖：Sdcb.SimdPaddleOCR（本地 OCR）、ZXing.Net（二维码）、Interop.UIAutomationClient（UI 元素探测）
- 许可：MIT
- 规模：230 个文件、约 1 MB C#；最新 0.3.34（2026-12-04）；约 140 star
- 分发：Inno Setup 安装包 61.7 MB / 单文件 78.9 MB / portable zip

**值得读的文件**

| 路径 | 内容 |
|---|---|
| `src/SnipLite.ScrollCapture/FrameMatcher.cs`（19.6 KB） | 滚动截图逐帧匹配算法 |
| `src/SnipLite.ScrollCapture/StationaryEdges.cs`（5.5 KB） | 识别滚动中静止的边缘，裁掉重叠区 |
| `src/SnipLite.ScrollCapture/AutoScrollController.cs`（9 KB） | 自动滚动驱动与节奏控制 |
| `src/SnipLite/Plugins/PluginManager.cs`（26 KB）+ `SnipLite.Plugin.Abstractions/PluginContracts.cs` | 插件清单、`AssemblyLoadContext` 隔离加载 |
| `scripts/check-localization.ps1` | 8 语言资源一致性校验，防翻译键漂移 |
| `docs/SIZE_OPTIMIZATION_PLAN.zh-CN.md`、`docs/PACKAGE_SIZE_TARGET.zh-CN.md` | 把包体积当 KPI 跟踪的做法 |

**可借鉴**：滚动截图算法、插件清单格式与隔离加载、本地化校验脚本、体积预算文档的组织方式。
**不借鉴**：`Capture/CaptureForm.cs`（82 KB）把 UI 树、绘制、命中测试、状态机、IO 放在一个类里。

---

## Tendedero

- 官网：https://tendedero.app/
- 仓库：https://github.com/alejandrobujan/tendedero
- 平台：macOS 14 Sonoma+（Apple silicon / Intel）
- 技术栈：Swift（约 402 KB，32 个文件）+ SwiftPM（`Package.swift`，无 Xcode 工程）
- 框架：AppKit（面板与视图）、Carbon（全局热键）、Quartz、Vision（本地 OCR）、ServiceManagement（自启）、Combine
- 许可：MIT（站点声明；GitHub 未识别标准 SPDX）
- 规模：约 3,529 star、308 fork；2026-10-07 上线，仍高频提交
- 分发：`brew install tendedero` + dmg，已签名公证，无账号、无网络、无遥测

**产品形态**：不是截图工具，是「截图后的中转站」。截图或复制的内容自动挂到屏幕顶部的一条"晾衣绳"上，鼠标停靠菜单栏时滑下；点击复制、按住标注、拖进任意 App 或文件夹、`⌃⌥F` 全文检索（Vision OCR）。

**值得读的文件**

| 路径 | 内容 |
|---|---|
| `Sources/Tendedero/Line.swift`（45 KB） | 晾衣绳的布局、滑动、命中测试、拖拽 |
| `Sources/Tendedero/LinePanel.swift`、`LineView.swift`、`PeggedView.swift` | 顶部悬浮面板、自定义视图、单个"衣夹" |
| `Sources/Tendedero/ScreenshotWatcher.swift`（15 KB） | 监听系统截图目录，而非自己截屏 |
| `Sources/Tendedero/ClipboardWatcher.swift`（10 KB） | 剪贴板归类（文本 / 链接 / 图片） |
| `Sources/Tendedero/SearchIndex.swift` + `Vision` | OCR 全文索引与检索 |
| `Sources/Tendedero/HotKey.swift`（9.6 KB） | Carbon `RegisterEventHotKey` 全局热键 |
| `Sources/Tendedero/Markup.swift`、`NoteSheet.swift` | 标注与笔记卡片 |
| `scripts/make-readme-art.swift`（38 KB） | 用代码生成 README 视觉素材 |

**可借鉴**：顶部悬浮面板的层级与跨 Space 处理、剪贴板内容的分类呈现、OCR 索引结构、用脚本生成发行物料。
**不借鉴**：`AppDelegate.swift`（61.8 KB）主类过载；测试仅 `Tests/InboxSettings` 一个目录，验证靠脚本。
