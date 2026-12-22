# REA：iShot Pro 2.6.9 逆向分析

> 分析对象：`/Applications/iShot Pro.app`（本机安装副本，App Store 版）
> 分析方式：Bundle 级静态分析 + 关键方法 ARM64 反汇编。读取 `Info.plist`、entitlements、Mach-O 段/类元数据、资源清单、默认偏好、本地化文案；对长截图链路用 `otool -arch arm64 -tvV` 读取了 `MXClipView.scrollWheel:`、`screenShotsAtScrollScreenshots`、`startAutoScroll:` 等方法的机器码。未启动应用、未做网络抓包。
> 结论边界：类名与方法名来自 Objective-C 运行时元数据；长截图的抓帧 API、行签名与重叠匹配来自反汇编指令；涉及“意图”的句子标注为“推断”。

---

## 1. 一句话结论

iShot Pro 是**纯 Objective-C + AppKit/nib 的传统菜单栏应用**，用 111 个自建类把“截图—标注—贴图—录屏—OCR/翻译—带壳—取色—长截图”拼成一条完整流水线；底层同时接了 ScreenCaptureKit、AVFoundation、Vision 和自带 ffmpeg。它没有 Sparkle，更新完全依赖 App Store receipt + iTunes Lookup；界面大量使用 nib，逻辑层不追求现代架构，但**交互细节和模块拆分非常成熟**，比 Fraqon 当前阶段更值得学的是“状态机与工具编排”，不是技术栈。

---

## 2. 样本与 Bundle

| 项 | 值 |
|---|---|
| 版本 | `2.6.9`（build `2026083101`） |
| Bundle ID | `cn.better365.iShotPro` |
| 最低系统 | macOS 10.13 |
| 架构 | Universal 2：`x86_64 + arm64` |
| 签名 | `Apple Mac OS Application Signing`，Team `4K6FWZU8C4` |
| 分发 | Mac App Store：有 `_MASReceipt/receipt`，链接 StoreKit（weak） |
| 沙盒 | 开启；app group `4K6FWZU8C4.group.cn.better365`；用户选择文件读写、网络客户端、摄像头、音频输入 |
| 主二进制 | 4.5 MB universal，纯 ObjC；无 Swift 段、无 `$s` 符号 |
| Bundle 体积 | 约 77 MB（APFS 统计）；`Assets.car` 20 MB；ffmpeg 双架构 34 MB(ARM) + 18 MB(Intel) |
| 第三方框架 | `PTHotKey`、`ShortcutRecorder`，均 universal |
| 登录项 | `Contents/Library/LoginItems/iShotProHelper.app`，628 KB，`LSUIElement` |
| 本地化 | Base / en / zh-Hans / zh-Hant，共 4 套 |
| 资源 | 19 个 nib、29 个 `.strings`、9 张独立 png、2 个提示音 aiff、WebP 头文件与动态库 |
| 进程形态 | `LSUIElement=true`，同时声明 `LSBackgroundOnly=true`；实际表现为菜单栏常驻、无 Dock 图标（后者可能是历史遗留） |

### 值得注意的二进制构成

- 主程序只有 4.5 MB，说明 UI 描述大量外置到 nib，业务逻辑规模可控。
- 没有 Swift，也没有 SwiftUI；界面是 AppKit + Auto Layout/nib 的典型 2019 年风格。
- 没有 Sparkle、没有独立 updater helper；更新是 App Store 通道 + 应用内提示。
- ffmpeg 不是可选下载，而是双架构整套随包：录屏转 GIF、音频转 MP3、视频转码都走它。这会显著推高包体，是 Fraqon 不应直接照搬的部分。

---

## 3. 模块地图

从 `__objc_classlist` 提取到 111 个应用自建类，按职责可归为：

| 模块 | 代表类 | 职责 |
|---|---|---|
| 应用入口 | `AppDelegate`、`Global` | 菜单栏、热键、URL Scheme、延时截图、权限、各功能总调度 |
| 截图覆盖层 | `MXClipScreenManager`、`MXClipWindowController`、`MXClipView` | 每屏一个控制器；覆盖层状态机、框选、吸附、缩放、阴影、长截图、取色 |
| 选区手柄 | `GKResizeableCropOverlayView`、`GKImageCropOverlayView`、`GKCropBorderView` | 8 向手柄、边框、尺寸指示、拖拽/缩放判定 |
| 标注 | `AnnotatedImageController`、`AnnotatedImageView` | 工具条、工具状态、撤销重做、文字/步骤、导出、OCR/长截图入口 |
| 贴图 | `PinWindow`、`PinLibraryController`、`PinLibraryCollectionViewItem` | 置顶窗、缩放/透明度、贴图库、隐藏/恢复 |
| 录屏 | `MXRecordScreenManager`、`MXRecordScreenWindowController`、`SGCaptureSession` | 选区/窗口录制、SCStream、AVAssetWriter、暂停恢复、GIF 转码 |
| 录音 | `RecordAudioController`、`AACAudioCapture`、`LinearPCMAudioCapture`、`ConvertAudioFile` | AAC/LinearPCM 采集、MP3 转码、系统声音驱动 |
| OCR/翻译 | `OCRAndTranslateController`、`Global(startOCR…)` | Vision 识别、结果窗、去换行、符号转换、网页翻译 |
| 带壳截图 | `ScreenshotWithShellController`、`ShellWindowController` | 机型边框选择、内外矩形、自动匹配、保存 |
| 取色 | `ColorPickerImageView`、`ColorNamer`、`Global` | 屏幕放大取色、RGB/HEX/自定义格式、色名 |
| 设置 | `AppPrefsWindowController`、`KeyEventSettingPopoverViewController`、`SRRecorderControlWithTagid` | 分区设置、快捷键录制、路径/格式/画质 |
| 更新/商业化 | `LCAppStoreUpdateKit`、`LCUpdateViewController`、`LCAppExpirationManager`、`LCFreePlanManager` | iTunes 查版本、跳过/强更/到期、免费版限制、交叉推广 |
| 权限 | `LCPermissionWindowController`、`LCPermiss*`、`LCAuthGuideKit` | 屏幕录制/辅助/输入监控/麦克风/摄像头引导与深链 |
| 文件访问 | `AppSandboxFileAccess*` | 沙盒 security-scoped bookmark，保存目录持久授权 |
| 事件/系统 | `MXGlobalMonitor`、`CSFSEventStream`、`LaunchAtLoginController` | 全局事件监听、文件系统事件、开机自启 |

这套拆分的核心特征：**按“每块屏幕一个截图控制器”和“每个能力一个 Manager”组织，AppDelegate 只做入口和路由**。Fraqon 目前是单 App 状态机 + 多模块，功能已经齐，但入口路由和每屏生命周期可以借鉴这种分层。

---

## 4. 截图链路

### 4.1 覆盖层与状态

`MXClipScreenManager` 持有 `clipWindowControllerArray`，按屏幕创建 `MXClipWindowController`；后者持有 `MXClipView`。`MXClipScreenManager` 暴露的动作几乎就是产品功能表：

`startScreenShots`、`startAnnotation`、`cancelScreenShot`、`scrollScreenShot`、`refreshMosaicDrawRect`、`refreshHighlightDrawRect`、`changeKeyWindowWithScreen:`、`disableTextView`、`startCaptureFromPinAnnotate:`。

`MXClipView` 是重状态机，关键方法名能还原交互：

- 选区：`mousedown:`、`mousedragged:`、`mouseup:`、`refreshContentRectByMove:`、`getNewRectByReSize:resizeposition:`、`_calculateAllNeededHandleSquareRects`、`getPositionOfDragging`。
- 模式：`fullScreenCapture`、`previousScreenshotAreaCapture`、`presetAreaSizeModeScreenShot`、`CaptureFullScreen`、`multiWindowScreenshots`、`onlyClipCurrentWindow`。
- 吸附与窗口：`selectedWindowChanged`、`selectedWindowChanged` 配合 `CGWindowList` 类数据（`SnipUtil cgWindowRectToScreenRect:`）。
- 视觉：`setUpShapeLayer`、`reFreshShapeLayer1/2/3:`、`adjustRadius:`、`checkShadow:`，即选区边框、阴影、圆角用 CoreAnimation layer 叠加，而不是每帧重绘整张底图。
- 长截图：`startAutoScroll:`、`screenShotsAtScrollScreenshots`、`drawScrollView`、`scrollFinished`。
- 取色：`refreshColorPickerImageView`、`scrollViewOfColorPicker`、`colorPickerImageView`。
- 光标：`changeCursorToCreateNew`、`Global hideCursor/showCursor`。
- 提示与尺寸：`indicatorField`、`tipView`、`textFieldOfTipView`、`autoScrollScreenShotButton`。

**可借鉴点**：把“静态底图”和“动态装饰层”分开。iShot 的选区边框/阴影/手柄是 layer，拖动时只动 layer；Fraqon 目前整屏 Skia 重绘约 40 ms/帧，若把选区装饰、光标、放大镜拆成独立缓存层，能明显降延迟。

### 4.2 截图入口（默认快捷键均为 Control + 字母）

从 `DefaultPreferences.plist` 的 `dicOfShortCutKey` 提取到 16 个全局动作：

| 动作 | 默认键 | 说明 |
|---|---|---|
| 区域截图 | `Ctrl+A` | `regionalScreenshotsRecorder` |
| 快速截图 | `Ctrl+Q` | 可能为上次区域/快速模式 |
| 光标下窗口 | `Ctrl+Z` | `screenshotWindowUnderCursorRecorder` |
| 上次区域 | `Ctrl+X` | `screenshotPreviousAreaRecorder` |
| 延时截图 | `Ctrl+D` | `delayScreenshotsRecorder` |
| 带壳截图 | `Ctrl+R` | `screenshotWithShellRecorder` |
| 录屏 | `Ctrl+W` | `recordScreenRecorder` |
| 录音 | `Ctrl+E` | `recordingRecorder` |
| OCR | `Ctrl+O` | `OCRRecorder` |
| 截图翻译 | `Ctrl+T` | `translateRecorder` |
| 打开贴图库 | `Ctrl+F` | `openPinLibraryWindowRecorder` |
| 隐藏/显示全部贴图 | `Ctrl+H` | `hiddenAndShowAllPinWindowRecorder` |
| 贴图（从剪贴板/标注） | `Ctrl+S` | `mapFromPasteRecorder` |
| 预设尺寸截图 | `Ctrl+G` | `presetAreaSizeScreenshotsRecorder` |
| 暂停/继续录屏 | `Ctrl+P` | `pauseScreenRecorder` |
| 录屏时标注 | `Ctrl+B` | `annotateOfScreenRecorder` |

设置页还有第二套 `dicOfShortCutKeyOver15`，用于 macOS 15 之后的冲突规避；`Global checkAllHotKeyForMacosSequoia` 说明他们处理过 Sequoia 的快捷键抢占问题。

### 4.3 框选内的键盘约定

本地化文案直接给出了产品约定：

- `D` 上次区域，`F` 全屏。
- 数字键锁定比例：`0` 自由、`1` 1:1、`2` 2:3、`3` 3:4、`4` 4:5、`5` 5:7、`6` 9:16、`7` 16:9、`8` 3:2、`9` 4:3。
- `Esc` 或右键退出。
- `R` 复制 RGB，`H` 复制 HEX，`Z` 复制自定义颜色。
- 多窗口模式按住 `Shift` 连续选窗口。
- `Control` 键隐藏/显示工具栏。

这些是“截图工具手感”的关键，不需要复杂架构，但非常值得补齐。Fraqon 已有部分比例/取色，建议对照做成完整键位表。

### 4.4 两种截屏模式

设置里同时存在：

- `Screenshot (Standard Mode)` / 标准模式
- `Screenshot (Performance Mode)` / 性能模式

`Global` 暴露 `screenCaptureOverMacOS15:withSize:`、`captureScreenshot`、`captureCurrentScreenshot:`、`captureWindowWithWindowID:`、`captureScreenhotBelowWindow:onRect:`；链接了 `ScreenCaptureKit`（weak）与旧 Quartz/CoreGraphics。合理推断：**新系统走 ScreenCaptureKit，旧系统或性能模式走 `CGWindowListCreateImage` 一类旧 API**，用两套路径覆盖 10.13–最新系统，并让用户在高负载时选低开销路径。

Fraqon 只走 ScreenCaptureKit。若遇到旧系统/多屏混合 DPI/高帧率场景卡顿，可以补一条 legacy 捕获路径作为降级，而不是把 SCK 当唯一实现。

---

## 5. 标注系统

`AnnotatedImageController` 有 262 个方法，工具栏按钮与动作一一对应：

`squareButtonClick:`、`ellipseButtonClick:`、`lineButtonClick:`、`arrowButtonClick:`、`pencilButtonClick:`、`zoomButtonClick:`、`mosaicButtonClick:`、`textButtonClick:`、`noteButtonClick:`、`highlightButtonClick:`。

配套能力：

- 6 个颜色位 + 1 个自定义色位：`selectColor1…6ButtonClick:`、`userColorSingleBox`。
- 大小/透明度双滑杆：`sliderOfSizeSlide:`、`sliderOfOpacitySlide:`。
- 滚轮调参：`adjustColorOpacityByScrollWheelEvent:`；光标右下角出现数字时滚轮改尺寸。
- 撤销/重做/清空：`undoButton:`、`redoButton:`、`clearButtonClick:`。
- 可拖动工具条：`draggedAllToolBar:`；`Control` 隐藏/显示。
- 工具条内直接挂 OCR、长截图、贴图、保存、复制、取消。
- 每个工具都有 `popUpButton*`，说明工具可展开二级选项（线宽/字体/马赛克粒度等）。
- `AnnotatedImageView` 里对每种图元都有 `drawAll*`、`move*`、`resize*`、`getNewRectOfResizeAllStroke`，说明**标注对象可再次选中、移动、缩放**，不是画完就烧录。
- 文字用原生 `textField`/`NSTextView` 叠加，`textViewDidChange:` 和 `selectTextFont` 处理 IME；这是 ObjC 方案里成本最低的中文输入路径。

### 步骤标注（iShot 叫 Note，中文“步骤标注”）

这是和 Fraqon 最近工作最直接相关的一块：

- `noteButtonClick:`、`noteButtonState`、`popUpButtonNote`、`popUpButtonNoteFont`、`selectNoteFont`。
- `OverlayContentView createStepLabelWithText:` 说明步骤标签是独立 overlay view，不是画进图片。
- 本地化明确：**上下滚轮调节步骤标注的序号**；文本工具和步骤工具时光标是文本光标；滚轮在激活元素上调颜色透明度。
- `Warm Reminder` 还写明：光标是手形拖移光标时，滚轮调透明度；光标右下角有数字时，滚轮调尺寸。

Fraqon 的步骤标注已经支持输入和拖动，下一步最值得补的是：

1. 选中步骤后滚轮改序号，而不是只能删了重加。
2. 步骤标签独立成可选中对象，支持移动、改字号、改颜色。
3. 文本/步骤共用原生输入焦点，避免自绘输入框的 IME 问题。

### 马赛克与高亮

- `mosaicButtonClick:` + `boxSelectMosaic` + `boxMosaic`，说明马赛克有**画笔**与**框选**两种模式；`drawCurrentMosaicStroke`、`changFullImageToMosaicImage` 对应像素化路径。
- `highlightButtonClick:` + `boxSelectHighlight`，高亮是独立工具，滚轮调透明度；不是简单把荧光笔当半透明矩形。
- `zoomButtonClick:` + `boxZoom` 说明还有“放大镜/局部放大”标注工具，Fraqon 目前没有对应能力。

---

## 6. 周边能力

### 6.1 贴图

`PinWindow` 只有 6 个方法，但配合 `CustomView` 完成大部分交互：

- `PinWindow`：`insertText:`、`keyDown:`、`magnifyWithEvent:`（触控板缩放）。
- `CustomView`：`adjustTransparencyOfPinImage:`、`scrollWheel:`（滚轮缩放）、`closePinWindow`、`scaleTextField`、`transparencyTextField`、`mapScrollView`。
- `PinLibraryController`：贴图库网格、按修改时间排序、清空、双击打开。
- 本地化：双击左键关闭贴图；右键标注/编辑；上下滚轮缩放；可固定到单个桌面；可隐藏/显示全部贴图；贴图库最多 N 张。

Fraqon 已有贴图窗与贴图库，建议补“右键直接进入标注”“触控板捏合缩放”“固定到单个 Space”三个细节。

### 6.2 录屏与录音

`SGCaptureSession` 67 个方法，几乎是一套完整的录制内核：

- 采集：`beginRecordScreenWithRect:`、`beginRecordScreenWithWindowID:`、`startCaptureWindow:`、`SCStream` 输出。
- 写入：`AVAssetWriter`、`videoWriterInput`、`audioWriterInput`、`appendVideoSampleBuffer:`、`appendAudioSampleBuffer:`。
- 控制：`pauseAndResumeRecordingAction`、`cancelCaptureSession`、`finishRecording`、`endRecordingComplete:`。
- 时间：`adjustTime:by:`、`timeOffset`，用于暂停后拼接时间轴。
- 转码：`changeMovToGif`、`ffmpegTask`、`captureTemporaryFilePath`、`moveFileTo:`。
- 音频：`updateAudioLevels` 驱动电平表；`AACAudioCapture` / `LinearPCMAudioCapture` 两套；`ConvertAudioFile` 做 MP3。

系统声音不是白拿的：字符串里有 `refreshiShotAggregateDevice`、`refreshiShotMultiOutputDevice`，本地化明确“录制系统声音需要另外安装插件/驱动”。合理推断：它用 aggregate/multi-output device + 自装音频驱动拿系统声，而不是 ScreenCaptureKit 的 audio capture。

录屏工具条（`SGVideoControlsViewController`）暴露的配置：清晰度、格式、帧率、GIF 输出缩放、显示光标、显示鼠标点击、麦克风、摄像头、定时器、剩余时间、Gif 转码。Fraqon 已有录屏，建议优先补“暂停/继续”“显示鼠标点击”“系统声音（或明确说明不支持）”。

### 6.3 OCR 与翻译

`Global` 暴露：

- `startOCRAtScreenRect:`、`startOCRFromImage:`。
- `OCRAndTranslateController`：`setOCRTextViewString:`、`getOCRString`、`removeSpacesButtonClick:`、`convertChineseSymbolsToEnglishButtonClick:`、`translateButtonClick:`、`copyOCRToPaste:`、`copyOCRToPasteAndExit:`。

二进制里能确认 `VNRecognizeTextRequest`、`setRecognitionLanguages:`、`setRecognitionLevel:`、`VNImageRequestHandler`，以及 `en-US` / `zh-Hans`。本地化给出两个模式：

- `固定区域模式`
- `连续识别模式`

还有“识别文本取消换行”“强制英文符号”“窗口置顶”“拷贝后退出”。翻译不是内置 API，而是打开 `fanyi.baidu.com` 或 `translate.google.com` 的 WebView URL。

**对 Fraqon 的启发**：OCR 结果窗不应该是“一次性弹窗”，而应支持固定区域连续识别、保留结果、去换行/符号清洗、拷贝后退出。这些是使用频率最高的细节。

### 6.4 带壳截图

`ScreenshotWithShellController` + `ShellWindowController` + `DefaultPreferences.plist` 的 `arrOfDisplayModelWithShell`。

- 机型模型不是图片模板，而是**数据表**：`Name`、`InsideRect`（屏幕内容区）、`OutsideRect`（外壳总尺寸）、`Radius`、`Offset`、`OriginalScale`、`BuiltIn`、`FullScreen`。
- 内置 MacBook Air 13/2022、MacBook Pro 13/14/15/16、iMac 24/27、Pro Display XDR、iPhone Air/17 Pro Max/16 Pro Max/15 Pro Max/13 Pro Max、iPad Pro M1。
- `autoMatchModels` 按当前屏幕尺寸自动选模型；`selectedShellName` 记住上次选择。
- 本质是“把截图缩放后贴进外壳图的 InsideRect”，不需要复杂 3D。

这是低成本高感知的功能，适合放 P2；Fraqon 现在没有。

### 6.5 取色

`ColorPickerImageView` + `ColorNamer` + 设置项：

- 色域：`sRGB` / `P3` / `Adobe RGB` / 普通 RGB；`显示原生值` 开关。
- 复制：`R` RGB、`H` HEX、`Z` 自定义格式。
- 自定义格式模板：`[NSColor colorWithRed:_R/255.0 green:_G/255.0 blue:_B/255.0 alpha:1.0];`，应用自动替换 `_R/_G/_B`。
- `ColorNamer` 内置大量 CSS/传统色名（514 行本地化里大半是色名），用于显示“这是什么颜色”。
- 设置里还有 `colorSpaceOfPickColor`、`genericRGBProfile`、`customizePickColorString`。

Fraqon 已支持取色，建议补“自定义颜色代码模板”和“色名显示”，这两项对设计师/开发者很实用。

### 6.6 长截图（滚动截图）

本节用 REA 7.1.0 + Hopper 复核过：`rea analyze` 打开 `iShot Pro`（arm64 slice，12908 个过程、7439 个字符串），再用 `rea decompile` 直接读取 `-[MXClipView scrollWheel:]`、`-[MXClipView scrollFinished]`、`-[MXClipView startAutoScroll:]` 的伪代码。官方交互说明见 iShot 教学页：框选后点长截图按钮或按 `S`，用触控板/滚轮上下滚动，或点选区中央的“自动滚轮”；结束后 `O` OCR、空格保存、回车复制。（[iShot 长截图教学](https://www.better365.cn/ishot/scrollscreenshot.html)）

#### 参与对象

| 对象 | 职责 |
|---|---|
| `MXClipScreenManager` | 多屏会话总控，转发 `scrollScreenShot`，统一开始/取消/进入标注 |
| `MXClipWindowController` | 每屏一个，持有 `clipView`、`eventMonitor`、`eventMonitorGlobal`、`lastWindowRect`、`lastWindowNumber`、`currentWindowNumber` |
| `MXClipView` | 处理滚轮、抓帧、逐行/逐列签名、重叠匹配与预览 |
| `AnnotatedImageController` | 接收拼好的长图，进入标注态 |

`lastWindowRect` / `lastWindowNumber` / `currentWindowNumber` 说明长截图会话在开始时就锁定了“截哪个窗口、窗口在哪”。后续每帧都按这个窗口号抓，覆盖层、选框、工具条从源头上不会进入成品。

#### 滚轮：会话自己收，再把事件转给目标窗口

`-[MXClipView scrollWheel:]`（`0x10002b7e8`）的 REA 伪代码关键步骤：

1. `NSScreen currentScreenForMouseLocation` 取当前鼠标所在屏；
2. 比较 `[self window].screen.frame` 与鼠标屏，不一致直接不处理；
3. `[event deltaY]` 读滚动增量，累加到全局 `float_1001ebba8`；
4. 若 `autoScrollScreenShotButton` 可用且 `|delta| != 0.5`，把按钮 `setEnabled:NO` 并 `removeFromSuperview`，即“用户一开始手动滚，自动滚轮按钮就消失”；
5. 当 `deltaY < 0`：先调 `screenShotsAtScrollScreenshots` 抓一帧，再 `invalidate` 旧 `NSTimer`，用 `scheduledTimerWithTimeInterval:target:self selector:@selector(scrollFinished)` 重新注册防抖；
6. 方法最后调 `[global handleMouseEvent:event]`，把原始滚轮事件继续交给目标窗口处理。

第 6 步是关键：**覆盖层只监听，不截断滚动链路**。它拿到事件后仍把事件转发出去，所以下面的网页/列表会正常滚动；同时会话按增量触发抓帧。Fraqon 现在是覆盖层把事件吃掉又没有转发，页面自然一动不动。

#### 抓帧：按窗口抓，每帧裁到选区

`-[MXClipView screenShotsAtScrollScreenshots]` 的伪代码显示：

- 先做屏匹配，再调 `CGWindowListCreateImage`，option 使用 `8`（含指定窗口）或 `4`（指定窗口下方），并把窗口号作为参数；
- `CGImageGetWidth` / `CGImageGetHeight` 拿像素尺寸；
- `CGImageGetDataProvider` → `CGDataProviderCopyData` → `CFDataGetBytePtr` 直接读像素；
- 用 `NSImage cutImageToRect:` 把帧裁到选区矩形；
- 结果写入全局 `NSImageView` / 全局图像变量，供下一帧比较和 `drawScrollView` 重绘。

因此选框、遮罩、工具条不会出现在长图里，也不需要把覆盖层“挖透明洞”。

#### 拼接：先整帧比较，再做逐列/逐行签名匹配

REA 伪代码比“简单按位移拼”复杂得多，核心是三层：

1. **整帧相同直接丢弃**：把当前帧每行切成 `NSData` 放进 `NSMutableArray`，用 `[currentRows isEqualToArray:previousRows]` 比较；完全相同就 `CFRelease` 当前帧，不参与拼接。
2. **构造内容签名**：对像素按行/列生成整数签名，权重包含常量 `0.3` 与另外两个浮点常量；签名用 `NSNumber numberWithInt:` 存进二维数组。
3. **重叠区搜索**：用 `Global sameArr:to:` 做行比较、`Global sameArrColumn:to:` 做列比较；再用 `Global getSameColorValueInArrColumn:from:withUp:` 处理同色区域的上下边界，确定新帧与旧图的重叠高度。全局变量记录上一次匹配位置，连续多帧匹配一致才认为稳定。

伪代码里还有 `[NSImage cutImageToRect:]` 把匹配后的新行裁出来，追加到全局长图，并调用 `drawScrollView` 刷新预览。也就是说：**它比较的是“这一行/这一列内容是否和上一帧相同”，不是“滚轮 delta 等于多少像素”**。所以惯性滚动、变速滚动不会错位；代价是每帧要读全图字节并做大量数组比较，图越大越慢。

伪代码里出现的 `com.tencent.qq` 分支是特殊兼容逻辑，说明作者针对某些滚动实现异常的应用做过单独处理，不是通用算法的一部分。

#### 结束：反向滚动触发 + 定时器防抖

`-[MXClipView scrollFinished]` 的 REA 伪代码只有一句：

```
[self screenShotsAtScrollScreenshots];
return;
```

也就是“收尾 = 再抓最后一帧”。真正的结束判定在 `scrollWheel:` 里：`deltaY < 0` 时抓帧并重置 `NSTimer`；定时器到点后调 `scrollFinished`。因此用户停止滚动一小段时间，或反向滚一下，长截图就自动结束，不需要再点“确认才开始截”。

#### 自动滚轮：合成 HID 滚轮事件

`-[MXClipView startAutoScroll:]` 的 REA 伪代码：

1. `AXIsProcessTrustedWithOptions(@{kAXTrustedCheckOptionPrompt:@NO})` 检查辅助功能权限；
2. 有权限时把按钮标题改成 `"Stop Scroll"`，设置 `byte_1001ebb78 = 1`，并执行 `[window setIgnoresMouseEvents:YES]`；
3. 没权限时发 `cancelScreenShot` 通知并弹辅助功能授权提示。

真正发滚轮事件的是 `sub_10001c78c`，REA 反编译结果为：

```
CGEventCreateScrollWheelEvent(NULL, kCGScrollEventUnitLine, 1, delta);
CGEventPost(kCGHIDEventTap, event);
CFRelease(event);
```

`kCGHIDEventTap = 0`，事件直接投到 HID 层。配合 `setIgnoresMouseEvents:YES`，覆盖层不再拦截鼠标，合成滚轮就能落到下面的目标窗口。这是“自动滚轮”能滚动的完整链路。

#### 交付与限制

拼好后交给 `AnnotatedImageController`，工具条从长截图短工具条切回完整标注工具条；标注窗的 `scrollWheel:` 此时用于浏览长图/调透明度，不再抓帧。抓帧态和标注态是两个 controller 阶段，不是同一个工具条换按钮，所以不会闪烁、不会双工具条。

官方明确列出失败条件：框选区域必须全部可滚动（含标题栏/固定边缘会失败）；区域内不能有动图、视频、动画；不能明显左右滚动；Mos 等滚轮增强工具会干扰，建议改用触控板。这些正是“内容匹配”算法的边界：固定区域产生永远匹配不上的行，动态内容让签名每帧都变，横向位移破坏同一列假设。

#### 对 Fraqon 的直接结论

| 环节 | iShot | Fraqon 现状 | 后果 |
|---|---|---|---|
| 滚轮 | 覆盖层监听后 `handleMouseEvent:` 转发；自动滚动用 `CGEventPost` + `ignoresMouseEvents` | 覆盖层接收滚轮但不转发 | 页面不滚动，只截首屏 |
| 抓帧 | 锁定窗口号，`CGWindowListCreateImage` 按窗口抓，再 `cutImageToRect` | 整屏抓或每帧猜窗口 | 易把覆盖层截进去 |
| 拼接 | 整帧去重 + 行/列签名 + `sameArrColumn` 重叠搜索 | 按滚动量或简单拼接 | 惯性/变速滚动错位 |
| 收尾 | 反向滚动抓帧 + `NSTimer` 防抖 | 依赖按钮或固定次数 | 确认/取消易失效 |

要修必须同时做四件事：

1. 会话开始时锁定目标窗口号和窗口矩形；
2. 覆盖层监听滚轮后把原始事件转发给目标窗口，不能只 `set_cursor_hittest(false)`；
3. 每帧按窗口抓帧并裁到选区；
4. 用整帧去重 + 行/列签名做重叠匹配，只追加新行，并用 `NSTimer` 防抖收口。

## 7. 设置与偏好

`DefaultPreferences.plist` 有 **93 个顶层键**，覆盖：

- 截图：格式、路径、同时保存到剪贴板、截图声、延时、预设尺寸、是否截取光标、标准/性能模式。
- 标注：字体、颜色索引、默认透明度、圆角、阴影、工具快捷键。
- 贴图：默认透明度、圆角、双击关闭、按钮显示、贴图库上限。
- 录屏：格式、帧率、GIF 帧率/缩放、分辨率、画质、系统声音、麦克风、摄像头、显示光标/点击、完成动作。
- 取色：色域、自定义格式、复制键。
- 系统：开机自启、隐藏菜单栏图标、保存路径、权限入口。
- 快捷键：16 个全局动作 + 标注内快捷键。
- 商业化：免费版限制、到期、更新。

设置页用 `AppPrefsWindowController` 左栏 table + 右侧分区，`KeyEventSettingPopoverViewController` + `ShortcutRecorder` 做快捷键录制。`SettingsWindowLocator updatePositionWithSettingsFrame:visibleFrame:` 处理多屏定位。

---

## 8. 更新与商业化

### 更新

`LCAppStoreUpdateKit` 的方法链很完整：

`checkForUpdatesInBackground` → `checkForUpdates:` / `checkForUpdatesWithPrompt:` → `requestServerForUpdateWayWithUrl:currentVersion:appStoreVersion:updateInfo:` → `showNewVersion:info:` / `showCurrentVersionIsLatestAlert` / `showForceUpdateAlert` / `showDateExpiredAlert` / `showOSVersionExpiredAlert`。

- 版本查询：`http://itunes.apple.com/lookup?id=%@&country=%@&entity=desktopSoftware`，跳转 `https://apps.apple.com/cn/app/id%@`。
- 没有 Sparkle；应用内只负责“发现新版本/强更/到期”的弹窗，真正更新走 App Store。
- `LCUpdateViewController` 有 `skipBtn`、`cancelBtn`、`updateBtn`、`badgeView`，支持“跳过此版本”。
- `LCAppExpirationManager` 还按日期和系统版本判断“必须更新才能继续用”。

**对比 Fraqon**：Fraqon 已经按你的要求改成“行内提示 + 立即更新/跳过 + 进度条”，比 iShot 的模态窗更轻。iShot 值得借鉴的是**强更/到期/系统不兼容三类状态的分级文案**，而不是弹窗形式。

### 商业化

- `LCFreePlanManager`、`BuyFromAppStoreController`、`BuyNotFromAppStoreController`、`LCAppExpirationManager`。
- `FreeAppsViewController`、`YLAppRating`、`ReviewPrompt`：交叉推广、评分提示。
- `AESEncryptUtil`：可能用于授权/到期数据混淆（未反汇编，无法确认具体用途）。

这些与 Fraqon 的独立分发模式不兼容，不建议引入。

---

## 9. 权限与安全

- 沙盒开启；文件访问走 `AppSandboxFileAccess` 的 security-scoped bookmark，保存目录能跨重启保持授权。
- `LCPermissionWindowController` + `LCAuthGuideKit` 统一处理屏幕录制、辅助功能、输入监控、麦克风、摄像头；`openScreenCaptureSetting` 直接深链系统设置。
- 输入监控用于全局热键/按键事件；辅助功能用于窗口/元素操作。
- `NSAllowsArbitraryLoads=true`，因为翻译 WebView 要打开第三方站点；这与“全站 HTTPS”最佳实践冲突，Fraqon 不应照搬。
- 签名是 MAS 渠道签名，没有 hardened runtime 标志；Fraqon 用 Apple Development + 官网分发，权限持久性策略不同。

---

## 10. 与 Fraqon 对照

| 能力 | iShot Pro | Fraqon（按 docs/FEATURES 与当前代码） | 结论 |
|---|---|---|---|
| 区域/窗口/多窗口/全屏 | 完整，Shift 多选，D 上次区域，F 全屏 | 已有窗口吸附、多窗口、上次区域 | 补键位表与预设比例 |
| 标准/性能双模式 | 有，旧 API + SCK 双路径 | 只有 SCK | 可补 legacy 降级 |
| 截取光标 | 有开关 | 未见 | 低成本高感知，建议补 |
| 选区装饰层 | CoreAnimation layer 分离 | Skia 整屏重绘 | 可拆缓存层降延迟 |
| 标注工具 | 矩形/椭圆/线/箭头/画笔/放大镜/马赛克/文本/步骤/高亮 | 已有大部分；无放大镜；有步骤 | 补放大镜、马赛克框选 |
| 标注再编辑 | 移动/缩放/改色/改字号 | 文本可重编辑；图元多数一次性 | 逐步补齐 |
| 步骤标注 | 独立 overlay，滚轮改序号 | 已支持输入/拖动 | 补滚轮序号、字号/颜色 |
| 长截图 | 自动滚动 + 教程 + 错误提示 | 已有 | 补检测提示 |
| 贴图 | 置顶/缩放/透明度/贴图库/多桌面 | 已有贴图与贴图库 | 补右键标注、捏合缩放 |
| 录屏 | SCK + AVAssetWriter + 暂停 + 系统声驱动 + GIF | 已有录屏、裁剪压缩、帧率 | 补暂停、鼠标点击、系统声 |
| OCR | Vision + 固定/连续模式 + 清洗 + 翻译 | 已有 OCR 结果窗 | 补连续识别与清洗 |
| 带壳截图 | 14 个机型数据模板 | 无 | P2 可做 |
| 取色 | 4 色域 + 自定义模板 + 色名 | 已有取色 | 补模板/色名 |
| 更新 | App Store Lookup + 强更/到期弹窗 | 行内提示 + 进度条 | Fraqon 形式更优，补状态分级 |
| 架构 | ObjC + nib + 111 类 | Rust + Skia + 自绘 | 不迁移技术栈，只学拆分 |

---

## 11. 建议的借鉴清单

### P0：手感与稳定性，立即可做

1. **补“截取光标”开关**：iShot 有 `enableCaptureCursor` / `kShowCursorKey`；Fraqon 当前没有。截图里带不带鼠标指针是高频需求。
2. **补齐框选键位表**：数字比例、`D` 上次区域、`F` 全屏、`R/H/Z` 取色复制、`Control` 隐藏工具栏。Fraqon 已有部分，建议做成一张可查表并写进设置页。
3. **拆选区装饰层**：把边框、阴影、手柄、光标、放大镜从整屏 Skia 重绘中拆出，单独缓存；拖动时只更新装饰层。这是当前 40 ms/帧成本最直接的优化方向。
4. **步骤标注增强**：选中步骤后滚轮改序号；步骤标签支持改字号/颜色；保持文本输入焦点稳定。
5. **OCR 结果窗增强**：连续识别模式、固定区域模式、去换行、强制英文符号、拷贝后退出。Fraqon 的结果窗目前偏一次性。

### P1：能力补齐

6. **放大镜标注工具**：iShot 有 `zoomButtonClick` / `boxZoom`；截图教程里很常用。
7. **马赛克双模式**：画笔 + 框选；高亮独立透明度。Fraqon 已有马赛克/高亮，补框选模式即可。
8. **贴图交互**：右键直接标注、触控板捏合缩放、固定到单个 Space。
9. **录屏暂停/继续 + 显示鼠标点击**：iShot 的 `pauseAndResumeRecordingAction` 与 `showMouseClickOfRecordScreen` 是录屏体验分水岭。
10. **取色自定义模板 + 色名**：直接复用 iShot 的 `_R/_G/_B` 模板思路，成本很低。

### P2：差异化

11. **带壳截图**：用“机型数据表 + InsideRect/OutsideRect”实现，不要做 3D；先做 MacBook 与 iPhone 各 2–3 个模型。
12. **标准/性能双模式**：如果 SCK 在旧系统或多屏混合 DPI 下不稳定，补 legacy 捕获降级；不要为了“统一”牺牲兼容性。
13. **强更/到期状态分级**：Fraqon 的更新行可以保留，但文案区分“普通更新/必须更新/系统不兼容/版本过期”。

### 不建议照搬

- **ObjC + nib 架构**：Fraqon 的 Rust + Skia 自绘更可控，nib 的可维护性和多语言成本都高。
- **双架构整套 ffmpeg**：iShot 为兼容 Intel 把 52 MB 动态库塞进包；Fraqon 只发 macOS，优先用 AVFoundation/系统转码，GIF 再按需带单架构工具。
- **App Store 沙盒 + 强更弹窗**：Fraqon 是官网/Gitee 分发，直接更新包更简单；不要引入 MAS receipt/到期逻辑。
- **翻译走第三方网页**：隐私与稳定性都不可控；Fraqon 若做翻译，走可配置 API 更合适。
- **交叉推广/评分弹窗**：与 Fraqon 的独立产品调性不符。

---

## 12. 关键证据索引

| 主题 | 证据 |
|---|---|
| 版本/架构/签名 | `Contents/Info.plist`、`codesign -dv`、`lipo -archs` |
| 沙盒/权限 | `codesign -d --entitlements :-` |
| 纯 ObjC | `otool -l` 无 `__swift` 段；`nm` 无 `$s` 符号 |
| 111 个自建类 | `otool -arch arm64 -oV` 的 `__objc_classlist` |
| 截图/标注方法 | `MXClipView`、`AnnotatedImageController`、`AnnotatedImageView` 的 method list |
| 16 个全局快捷键 | `Resources/DefaultPreferences.plist` 的 `dicOfShortCutKey` |
| 93 个设置键 | 同上，顶层键统计 |
| OCR 用 Vision | 二进制字符串 `VNRecognizeTextRequest`、`setRecognitionLanguages:`、`setRecognitionLevel:` |
| 更新走 App Store | `LCAppStoreUpdateKit` 方法 + `itunes.apple.com/lookup` 字符串 + `_MASReceipt` |
| 录屏内核 | `SGCaptureSession`、`AVAssetWriter`、`ffmpegTask`、`refreshiShotAggregateDevice` |
| 带壳数据 | `arrOfDisplayModelWithShell` 的 `InsideRect`/`OutsideRect`/`Radius` |
| 本地化功能名 | `zh-Hans.lproj/Localizable.strings`、`Preferences.strings`、`OCRAndTranslate.strings` |

---

## 13. 未验证项

- 未启动应用，未验证实际 UI 与上述方法名的一一对应；例如 `zoomButtonClick` 是“放大镜标注”还是“缩放视图”，从命名与 `boxZoom` 判断更像前者，但未做运行时确认。
- 长截图链路已反汇编到抓帧与行签名级别，但未做运行时 trace：`scrollFinished` 的尾调用目标、定时器具体延迟、行签名比较用到的具体 `NSArray` 选择器，仍是从指令序列推断，未逐条验证。
- 未反汇编 `SGCaptureSession`，无法确认录屏时间轴补偿细节、性能模式具体走哪条 API。
- 未抓包，无法确认 `requestServerForUpdateWayWithUrl:` 的服务端 XML 结构与强更策略。
- 未分析 `AESEncryptUtil` 的具体用途，不能断言它只用于授权。
