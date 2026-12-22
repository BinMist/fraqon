# 录屏增强与带壳机型库验收记录

日期：2026-12-15
版本：0.1.13（未升版本号）
包：`dist/Fraqon.app`

## 实现内容

### 带壳机型库

- `fraqon_config::ShellModel` 共 11 项：自动匹配、MacBook Air 13、MacBook Pro 14、MacBook Pro 16、iMac 24、Studio Display、iPhone 15 Pro、iPhone 16 Pro Max、iPhone 17 Pro Max、iPad Pro 11、iPad Pro 13。
- `Auto` 按图片宽高比的对数距离自动挑机型。
- `fraqon-overlay::shell` 按“屏幕宽 = 1000 单位”统一缩放，绘制机身、黑边、刘海 / 灵动岛、摄像头、Home 横条、iMac / Studio 支架、机身投影和浅灰渐变背景；截图按 contain 居中放入屏幕。
- 效果页新增“带壳机型”下拉，调用点改为 `shell::wrap(&cropped, settings.shell_model)`。

本轮修正：初版 MacBook 刘海宽度 150/1000，偏宽；已改为 68/1000 左右。iPhone 灵动岛从 126/1000 改为 286/1000，更接近真机比例。

带壳成品提交后会像长截图一样钉成预览窗，不再只落盘、不给用户看结果。实现方式：`commit_frame` 在套壳后返回成品帧，`commit` 随后调用 `show_result_preview`。

### 录屏增强

- 暂停：`fraqon-cap` 监视 `<out>.pause` 哨兵。暂停时跳过所有帧，恢复后把暂停区间从时间轴裁掉；`finish` 用 `lastOutPts` 收尾。
- 摄像头浮窗：`fraqon-cam` 独立 helper，AVCaptureSession + AVCaptureVideoPreviewLayer，右下角 188pt 圆形浮窗，可拖动，带白边和阴影。
- 点击高亮：同一 helper 为每个屏幕建透明 click-through 浮窗，全局鼠标监听，0.5s 扩散淡出。
- Rust 侧 `Recording` 增加 `pause_file` / `cam_child` / `cam_stop` / `paused`；托盘菜单录制中出现“暂停录屏 / 继续录屏”；新增 `Alt+Shift+P`。
- 设置页截图页新增“录屏摄像头浮窗”“显示鼠标点击”两个开关。

摄像头与点击高亮放在独立进程，是因为 Fraqon 录屏时 SCK filter 会排除本进程窗口；同进程画的浮窗不会被录进成片。

## 验收

### 构建与单测

```text
cargo build --release -p fraqon-app --features dev-assert  通过
cargo test --release -p fraqon-overlay -p fraqon-config  66 通过，0 失败
./scripts/bundle.sh                                       dist/Fraqon.app 打包完成
```

### 带壳渲染

- `01-shell-macbook.png`：MacBook Pro 14 成品，3490×2407，刘海比例已修正。
- `04-shell-actual-before-notch-fix.png`：真实 `--frame` 链路输出，证明运行时链路可用；该图为刘海修正前版本。
- `02-shell-model-dropdown.png`：效果页“带壳机型”下拉，显示“自动匹配”。
- `05-effects-final.png`：最终包启动后的效果页全貌，无外部弹窗遮挡。

### 录屏暂停

自动跑了一次全屏录屏，实际时间轴：

```text
文件 birth=19:42:56  modify=19:43:08   （墙钟约 12s）
成片 duration=10.3667s                 （少约 1.6s）
57.5 fps，3024×1964
```

暂停哨兵持续 1.6s，成片正好少约 1.6s，说明暂停区间已从时间轴剪掉。帧内容全程是静止桌面，因此不能靠相邻帧差异直接看出暂停空洞，这里以时长差作为判据。

### 摄像头浮窗与点击高亮

- helper 已能启动并建立全屏点击浮层，日志 `CLICK_OVERLAY 1 screens`；收到停止哨兵后正常退出。
- 摄像头请求已到达系统，但无人值守验收没有授予相机权限，因此没有截到圆形浮窗画面，也未验证“浮窗被录进成片”。
- 点击涟漪需要真实全局点击；自动化进程没有辅助功能权限，没能制造受控点击，未截到涟漪帧。

这两项需要你在真机上首次录屏时允许相机权限，然后目视确认：浮窗在右下角、能被录进成片；点击时涟漪出现并淡出。

### 设置页开关

- `03-recording-options.png`：录屏系统声音 / 麦克风 / 摄像头浮窗三个开关。“显示鼠标点击”在该页更下方，需要滚动才能看到。

## 已知限制

- 带壳采用 contain，截图比例与机型不一致时会有黑边，不做裁切。
- 相机权限首次会弹系统授权；若拒绝，`fraqon-cam` 不显示浮窗，但录屏本身不受影响。
- 暂停热键默认 `Alt+Shift+P`，可在通用设置改键。
