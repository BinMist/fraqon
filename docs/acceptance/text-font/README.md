# 标注文字字体验收

## 范围

- 新增「标注文字字体」设置：苹方 / 宋体 / 楷体 / 圆体。
- 字体写在每条文字自身：`Shape::Text` 与 `Shape::Step` 标题都带 `font`，重编辑沿用原字体。
- 新文字取当前设置 `Settings.text_font`；旧文档缺字段时回落苹方。
- 覆盖层预览与导出共用同一绘制函数，字体在 `annotation_font()` 一处映射。

## 证据

- `01-four-fonts.png`：导出路径实际渲染四种字体，字形差异可见。
- `02-setting-pingfang.png`：标注设置页，默认苹方。
- `03-font-dropdown.png`：下拉展开四项：苹方 / 宋体 / 楷体 / 圆体。
- `04-setting-serif.png`：真机点选宋体后，设置页显示宋体，`settings.json` 写入 `"text_font": "serif"`。

## 结果

- 真机点选宋体成功，设置落盘后可回读。
- 验收后已恢复默认苹方，`settings.json` 为 `"text_font": "sans"`。
- `fraqon-config` 23 项、`fraqon-core` 90 项、`fraqon-overlay` 66 项测试全部通过。
- `./scripts/bundle.sh` 成功，`dist/Fraqon.app` 已更新并启动供审查。
