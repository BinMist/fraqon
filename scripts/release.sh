#!/usr/bin/env bash
# 打一个可上传到 Gitee Releases 的发布包，并生成仓库根目录的 updates.json。
#
# 产物：
#   dist/release/Fraqon-<版本>-arm64.zip
#   dist/release/Fraqon-<版本>-arm64.zip.sha256
#   updates.json          → Gitee raw/main/updates.json 的源文件
#   plugins/index.json    → 不存在时补一个空索引，避免市场拉取 404
#
# 用法：
#   ./scripts/release.sh                 # 完整打包 .app 后再出发布包
#   ./scripts/release.sh --skip-build    # 复用现有 dist/Fraqon.app
#   FRAQON_GITEE_REPO=binsail/fraqon ./scripts/release.sh
#
# 上传顺序见 docs/RELEASE.md：先发 Release 并上传 zip，再提交 updates.json。
set -euo pipefail

cd "$(dirname "$0")/.."
ROOT="$(pwd)"
REPO="${FRAQON_GITEE_REPO:-binsail/fraqon}"
VERSION="$(python3 - <<'PY'
import pathlib
for line in pathlib.Path('Cargo.toml').read_text().splitlines():
    line = line.strip()
    if line.startswith('version = '):
        print(line.split('"')[1])
        break
PY
)"
[ -n "$VERSION" ] || { echo "Cargo.toml 里读不到 version"; exit 1; }

TAG="v${VERSION}"
ASSET="Fraqon-${VERSION}-arm64.zip"
BASE="https://gitee.com/${REPO}/releases/download/${TAG}"
OUT="dist/release"

if [[ "${1:-}" != "--skip-build" ]]; then
    export DEVELOPER_DIR=/Library/Developer/CommandLineTools
    ./scripts/bundle.sh
fi

[[ -d dist/Fraqon.app ]] || { echo "缺少 dist/Fraqon.app，先运行 ./scripts/bundle.sh" >&2; exit 1; }

BUILT="$(defaults read "$ROOT/dist/Fraqon.app/Contents/Info" CFBundleShortVersionString 2>/dev/null || true)"
[[ "$BUILT" == "$VERSION" ]] || {
    echo "打包版本 ${BUILT:-空} 与 Cargo.toml 的 ${VERSION} 不一致，停。" >&2
    exit 1
}

mkdir -p "$OUT"
rm -f "$OUT/$ASSET" "${OUT}/${ASSET}.sha256"
# --keepParent：解压出来就是 Fraqon.app，不会把 Contents 散在根目录。
ditto -c -k --sequesterRsrc --keepParent dist/Fraqon.app "$OUT/$ASSET"
shasum -a 256 "$OUT/$ASSET" > "${OUT}/${ASSET}.sha256"

NOTES_FILE="docs/releases/${VERSION}.md"
if [[ -f "$NOTES_FILE" ]]; then
    NOTES="$(cat "$NOTES_FILE")"
else
    NOTES="Fraqon ${VERSION} · macOS 14+"
fi

python3 - "$VERSION" "$BASE/$ASSET" "${OUT}/${ASSET}.sha256" "$NOTES" <<'PY'
import json, pathlib, sys
version, url, sha_file, notes = sys.argv[1:5]
sha = pathlib.Path(sha_file).read_text().split()[0].lower()
pathlib.Path('updates.json').write_text(json.dumps({
    'version': version,
    'url': url,
    'notes': notes.strip(),
    'sha256': sha,
}, ensure_ascii=False, indent=2) + '\n')
pathlib.Path('plugins').mkdir(exist_ok=True)
index = pathlib.Path('plugins/index.json')
if not index.exists():
    index.write_text('{\n  "plugins": []\n}\n')
print(f'updates.json：{version}')
print(f'下载地址：{url}')
print(f'SHA-256：{sha}')
PY

BYTES="$(stat -f%z "$OUT/$ASSET")"
SIZE="$(awk -v b="$BYTES" 'BEGIN { printf "%.1f MB", b / 1048576 }')"
echo
echo "发布包：${OUT}/${ASSET}（${SIZE}）"
echo "校验值：${OUT}/${ASSET}.sha256"

if [[ "${FRAQON_SKIP_DMG:-0}" != "1" ]]; then
    ./scripts/make-dmg.sh
    DMG="${OUT}/Fraqon-${VERSION}-arm64.dmg"
    [[ -f "$DMG" ]] || { echo "dmg 没生成：$DMG" >&2; exit 1; }
fi

echo
echo "下一步："
echo "  1. Gitee 仓库 ${REPO} → 发行版 → 新建 ${TAG}，上传 $OUT/$ASSET"
echo "     （同时上传 ${OUT}/Fraqon-${VERSION}-arm64.dmg 作为安装页）"
echo "  2. 正文用 $NOTES_FILE 的内容"
echo "  3. 上传后运行 ./scripts/check-gitee-release.sh 核对匿名下载与 SHA"
echo "  4. git add updates.json plugins/index.json && git commit && git push"
