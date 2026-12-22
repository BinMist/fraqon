# 发布流程（Gitee Releases）

Fraqon 没有独立官网。下载页、更新清单和插件索引都挂在同一个 Gitee 仓库：

- 下载页：`https://gitee.com/binsail/fraqon/releases`
- 更新清单：`https://gitee.com/binsail/fraqon/raw/main/updates.json`
- 插件索引：`https://gitee.com/binsail/fraqon/raw/main/plugins/index.json`

默认分支必须是 `main`，否则应用里的默认地址会 404。

## 首次发布

1. 在 Gitee 新建公开仓库 `binsail/fraqon`，不要勾选自动初始化。
2. 本地接上远端并推送 `main`：

   ```bash
   git remote add origin https://gitee.com/binsail/fraqon.git
   git push -u origin main
   ```

3. 出发布包：

   ```bash
   ./scripts/release.sh
   ```

   产物在 `dist/release/`，同时会生成根目录的 `updates.json`。

4. 在 Gitee 仓库「发行版」里新建 `v0.1.0`：

   - 标题：`Fraqon 0.1.0`
   - 正文：粘贴 `docs/releases/0.1.0.md`
   - 附件：上传 `dist/release/Fraqon-0.1.0-arm64.zip`，以及同名 `.dmg` 安装页
   - 不要勾「预览版本」

5. 上传完成后核对匿名下载：

   ```bash
   FRAQON_VERIFY_REMOTE=1 ./scripts/check-gitee-release.sh
   ```

6. 确认下载地址能拿到正确包后，再提交清单并推送：

   ```bash
   git add updates.json plugins/index.json docs/releases
   git commit -m "发布 v0.1.0"
   git push
   ```

顺序不能反：先有附件，再把 `updates.json` 指向它；否则已经装了旧版的用户会检查到一个 404 地址。

## 后续版本

1. 改 `Cargo.toml` 的 `workspace.package.version`，同步 `packaging/Info.plist` 的 `CFBundleShortVersionString`。
2. 写 `docs/releases/<版本>.md`。
3. `./scripts/release.sh`。
4. 新建 `v<版本>` 发行版，上传 zip 与 dmg；dmg 只给第一次安装，zip 给自动更新。
5. `FRAQON_VERIFY_REMOTE=1 ./scripts/check-gitee-release.sh`。
6. 提交 `updates.json` 并推送。

## GitHub 镜像发布

同一份包同时发到 GitHub Releases，给海外用户和 `brew`/直链下载用。包必须与 Gitee 侧字节一致，所以**不要单独重新打包**，直接用 `dist/release/` 里的同一批文件：

```bash
gh release create v0.1.13 -R BinMist/fraqon \
  --title "Fraqon 0.1.13" \
  --notes-file docs/releases/0.1.13.md \
  dist/release/Fraqon-0.1.13-arm64.dmg \
  dist/release/Fraqon-0.1.13-arm64.zip \
  dist/release/Fraqon-0.1.13-arm64.zip.sha256 \
  dist/release/Fraqon-0.1.13-arm64.dmg.sha256
```

- GitHub 只做**安装包镜像**；自动更新清单 `updates.json` 仍只托管在 Gitee，应用内的更新检查也只读这一份，避免出现两个版本的「最新版」。
- 直链格式：`https://github.com/BinMist/fraqon/releases/download/v<版本>/Fraqon-<版本>-arm64.dmg`。
- 两边一致性用 sha256 自查：`curl -L <GitHub 直链> | shasum -a 256` 与 `dist/release/*.sha256` 比对。
- `github.com` 在国内常被阻断，`git push` / 上传附件需要走代理（本机为 `127.0.0.1:7897`）。

## 用户安装说明

1. 从发行版页下载 `Fraqon-<版本>-arm64.dmg` 并双击打开。
2. 在安装窗口里把 Fraqon 拖进右侧「应用程序」。
3. 首次打开若提示「无法验证开发者」，在 Finder 里右键 `Fraqon.app` →「打开」。
4. 首次截图时按系统提示授予「屏幕与系统音频录制」权限；授权后重启 Fraqon。

## 约束

- 单附件上限 100 MB，当前包远低于此。
- 当前用 Apple Development 稳定签名（Team ID `MCJL6VLRBQ`），未做 Developer ID 公证，仍不能双击直开；这是 V1 的既定取舍。
- 构建机需有可用的 Apple Development 身份；没有时 `bundle.sh` 会退回 ad-hoc 并提示，TCC 授权会随版本失效。
- 自动更新只接受 zip 附件；`updates.json` 的 `url` 必须是直接下载地址，不能填发行版页面。
- DMG 用 `scripts/make-dmg.sh` 生成，依赖 Finder 摆位；没有 GUI 会话时会退回默认布局。
- `/Applications` 只保留一份 Fraqon；`Fraqon 2.app` 这类副本会被系统当成另一个应用记账权限。
- 插件包用 `scripts/plugin-pack.sh` 生成，下载地址需指向 Gitee Release 附件，索引提交到 `plugins/index.json`。
