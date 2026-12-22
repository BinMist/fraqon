# 输出格式支持 TIFF · 验收记录

日期：2026-12-15
构建：`dist/Fraqon.app`（TIFF 版）

## 结论

已达到要求：

- 设置「输出」页的「图片格式」下拉包含 PNG / JPEG / WebP / TIFF 四项。
- 选择 TIFF 后设置会持久化为 `"format": "tiff"`，质量滑块的说明为仅 JPEG 生效，TIFF 为无损，滑块置灰。
- 用 `Opt+A` 真实截图并确认后，自动保存实际写出了 `.tif` 文件。
- 写出文件为 LZW 压缩的 TIFF，RGBA，可被 macOS `sips`、Pillow 与「预览」正常解码。
- 既有 PNG / JPEG / WebP 逻辑未改动。

## 真机证据

1. `02-format-dropdown.png`：图片格式下拉展开，四项顺序为 PNG、JPEG、WebP、TIFF。
2. `03-format-tiff.png`：选中 TIFF 后的输出设置页，质量滑块已置灰。
3. `06-finder-tiff.png`：访达中实际生成的 `.tif` 文件，大小 136 KB，缩略图可见设置页。
4. `08-final-ui.png`：最终留给审查的输出设置页，格式为 TIFF。

实际生成文件：

```text
/Users/binsail/Pictures/Fraqon/fraqon-20261215-232503.tif
```

## 文件校验

```text
fraqon-20261215-232503.tif:
TIFF image data, little-endian, direntries=14,
height=560, compression=LZW, PhotometricIntepretation=RGB, width=2040

sips:
pixelWidth: 2040
pixelHeight: 560
format: tiff
space: RGB
hasAlpha: yes

Pillow:
RGBA (2040, 560) tiff_lzw
```

样张已复制到 `05-saved-tiff-with-value.tif`，用 `sips` 转 PNG 后内容与截图一致。

## 单元测试

```text
cargo test --release -p fraqon-app --bin fraqon-app tiff_export_is_lzw_tiff_and_decodes
test output::tests::tiff_export_is_lzw_tiff_and_decodes ... ok
1 passed; 0 failed

cargo test --release -p fraqon-config
running 23 tests
test result: ok. 23 passed; 0 failed
```

## 实现要点

- `SaveFormat` 新增 `Tiff`，扩展名为 `.tif`，`is_lossy()` 返回 `false`。
- `output.rs` 使用 `tiff 0.11` 的 `TiffEncoder` + `Compression::Lzw` 写 RGBA8。
- 设置页下拉数量由 `SaveFormat::ALL.len()` 驱动，后续再扩展格式无需手改。
- 八语言文案同步为「PNG / TIFF / WebP 都是无损」。

## 遗留说明

当前为验证方便，应用设置保持为 TIFF，便于打开应用后直接复核。需要恢复 PNG 时在「输出 → 图片格式」切回即可。
