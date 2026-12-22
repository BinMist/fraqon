# OCR / 翻译后处理验收

本轮把“文字”页从只有配置骨架推进到运行时真正生效：

- OCR helper 按阅读顺序输出文字，并可在同一次识别里输出二维码 / 条形码内容；
- app 在后台线程按触发时的设置做拼行与标点整理，再把结果送进结果窗和剪贴板；
- 翻译任务使用“翻译目标语言”设置，不再写死 `zh-Hans`，源语言由 NaturalLanguage 自动判断；
- 文字页四个开关 / 下拉均已接到设置动作，`--prefs-tab=text` 可直接打开该页。

## 证据

1. `01-text-settings.png` — 文字页：取消识别换行、整理标点、识别二维码、翻译目标语言。
2. `02-ocr-result-qr.png` — 同一张样例图（中文段落 + 英文单词 + 版本号 + 二维码）的实际结果：段落被拼成一行，二维码单独列出；剪贴板内容一致。
3. `03-ocr-keep-lines.png` — 关闭“取消识别换行”后，同一张图保留原始分行。
4. `04-punct-tidy.png` — `中文 , 测试 !` 实际输出为 `中文，测试！`，`版本 1.2.3 发布` 的小数点没有被误改。
5. `05-language-dropdown.png` — 目标语言下拉展开，共 11 项。
6. `06-language-en.png` — 选择“英语”后的文字页状态。

## 运行记录

关闭拼行时日志为：

```
文字任务选项：拼行=false 整理标点=true 二维码=true 目标=zh-Hans
```

默认拼行时日志为：

```
文字任务选项：拼行=true 整理标点=true 二维码=true 目标=zh-Hans
```

把目标语言设为 `en` 后，翻译任务日志确认参数已传入：

```
翻译目标语言：en (英语)
```

当前这台机器没有安装系统翻译语言包，Translation.framework 返回
`notInstalled`，app 会保留 OCR 原文并提示：

```
翻译语言包没装（目标：英语）：系统设置 → 通用 → 语言与地区
```

这是系统语言包缺失，不是目标语言没有接线。安装对应语言包后即走本机翻译。

## 复现方式

```bash
./scripts/build-tools.sh
./scripts/bundle.sh
open -n dist/Fraqon.app --args --prefs-tab=text
open -n dist/Fraqon.app --args --ocr-file=/path/to/sample.png
```

`--ocr-file` 是验收钩子：把图片复制成临时任务图后走完整的 OCR 队列、后处理、剪贴板与结果窗流程，不会删除原图。
