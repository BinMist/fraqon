#!/bin/sh
# 打一个官网可发的 zip，并生成 updates.json（应用内「检查更新」直接读它）。
# 用法：./scripts/release.sh [版本号]   例：./scripts/release.sh 0.1.1
set -eu
cd "$(dirname "$0")/.."

VER="${1:-$(sed -n 's/^version[[:space:]]*=[[:space:]]*"\(.*\)"/\1/p' Cargo.toml | head -1)}"
[ -n "$VER" ] || { echo "读不到版本号，请显式传：./scripts/release.sh 0.1.1"; exit 1; }

export DEVELOPER_DIR=/Library/Developer/CommandLineTools
CARGO_NET_OFFLINE=true cargo build --release -p fraqon-app
./scripts/bundle.sh

mkdir -p site/download
ZIP="site/download/Fraqon-$VER.zip"
rm -f "$ZIP"
ditto -c -k --keepParent dist/Fraqon.app "$ZIP"

SHA=$(shasum -a 256 "$ZIP" | cut -d' ' -f1)
SIZE=$(du -h "$ZIP" | cut -f1 | tr -d ' ')
cat > site/updates.json <<JSON
{
  "version": "$VER",
  "url": "https://fraqon.app/download/Fraqon-$VER.zip",
  "notes": "Fraqon $VER · macOS 14+",
  "sha256": "$SHA"
}
JSON

echo "版本：$VER"
echo "产物：${ZIP}（${SIZE}）"
echo "SHA-256：${SHA}"
echo "清单：site/updates.json"
