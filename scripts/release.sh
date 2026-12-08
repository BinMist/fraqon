#!/bin/sh
# 打官网可发的 zip，生成 updates.json，并把下载页上的版本 / 体积 / 链接一起刷新。
# 版本号只有一个来源：Cargo.toml。要发新版本先改 Cargo.toml 的 version。
# 用法：./scripts/release.sh [版本号]（传了就必须和 Cargo.toml 一致，防手滑）
# 联调：FRAQON_SITE_DIR=/tmp/site ./scripts/release.sh 只写临时站点目录。
set -eu
cd "$(dirname "$0")/.."

VER=$(sed -n 's/^version[[:space:]]*=[[:space:]]*"\(.*\)"/\1/p' Cargo.toml | head -1)
[ -n "$VER" ] || { echo "Cargo.toml 里读不到 version"; exit 1; }
if [ "$#" -ge 1 ] && [ "$1" != "$VER" ]; then
  echo "版本不一致：参数 ${1}，Cargo.toml ${VER}。请先改 Cargo.toml 再发布。"
  exit 1
fi

SITE="${FRAQON_SITE_DIR:-site}"
export DEVELOPER_DIR=/Library/Developer/CommandLineTools
CARGO_NET_OFFLINE=true cargo build --release -p fraqon-app
./scripts/bundle.sh

BUILT=$(defaults read "$PWD/dist/Fraqon.app/Contents/Info" CFBundleShortVersionString 2>/dev/null || true)
if [ "$BUILT" != "$VER" ]; then
  echo "打包出来的版本是 $BUILT，和 Cargo.toml 的 ${VER} 不一致，停。"
  exit 1
fi

mkdir -p "$SITE/download"
ZIP="$SITE/download/Fraqon-$VER.zip"
rm -f "$ZIP"
ditto -c -k --keepParent dist/Fraqon.app "$ZIP"

SHA=$(shasum -a 256 "$ZIP" | cut -d' ' -f1)
BYTES=$(stat -f%z "$ZIP")
SIZE=$(awk -v b="$BYTES" 'BEGIN { printf "%.1f MB", b / 1048576 }')

cat > "$SITE/updates.json" <<JSON
{
  "version": "$VER",
  "url": "https://fraqon.app/download/Fraqon-$VER.zip",
  "notes": "Fraqon $VER · macOS 14+",
  "sha256": "$SHA"
}
JSON

if [ -f "$SITE/index.html" ]; then
  VER="$VER" SIZE="$SIZE" python3 - "$SITE/index.html" <<'PY'
import os, re, sys
path = sys.argv[1]
text = open(path, encoding="utf-8").read()
ver, size = os.environ["VER"], os.environ["SIZE"]
text = re.sub(r"v\d+\.\d+\.\d+ · [0-9.]+ ?MB", f"v{ver} · {size}", text)
text = re.sub(r"版本 \d+\.\d+\.\d+ · arm64 · [0-9.]+ ?MB", f"版本 {ver} · arm64 · {size}", text)
text = re.sub(r"download/Fraqon-\d+\.\d+\.\d+\.zip", f"download/Fraqon-{ver}.zip", text)
open(path, "w", encoding="utf-8").write(text)
PY
fi

SITE="$SITE" ./scripts/check-release.sh

echo "版本：$VER"
echo "产物：${ZIP}（${SIZE}，${BYTES} 字节）"
echo "SHA-256：${SHA}"
echo "清单：$SITE/updates.json"
