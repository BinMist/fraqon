#!/bin/sh
# 把 site/ 发到静态托管，然后回读 updates.json 与实际 zip 的 SHA 做闭环校验。
#
# 用法：
#   FRAQON_DEPLOY_TARGET=/tmp/fraqon-site ./scripts/deploy.sh           本地目录
#   FRAQON_DEPLOY_TARGET=user@host:/srv/fraqon ./scripts/deploy.sh      rsync 远端
#   FRAQON_DEPLOY_URL=https://fraqon.app ./scripts/deploy.sh            额外做线上回读
#   ./scripts/deploy.sh --check                                         只校验、不上传
set -eu
cd "$(dirname "$0")/.."

TARGET="${FRAQON_DEPLOY_TARGET:-}"
CHECK_ONLY=0
[ "${1:-}" = "--check" ] || [ "$#" -eq 0 ] || { echo "用法：deploy.sh [--check]"; exit 1; }
[ "${1:-}" = "--check" ] && CHECK_ONLY=1

[ -f site/updates.json ] || { echo "缺 site/updates.json，先跑 ./scripts/release.sh"; exit 1; }
VER=$(python3 -c 'import json;print(json.load(open("site/updates.json"))["version"])')
SHA=$(python3 -c 'import json;print(json.load(open("site/updates.json"))["sha256"])')
ZIP="site/download/Fraqon-$VER.zip"
[ -f "$ZIP" ] || { echo "缺更新包 ${ZIP}，先跑 ./scripts/release.sh"; exit 1; }
LOCAL_SHA=$(shasum -a 256 "$ZIP" | cut -d' ' -f1)
if [ "$LOCAL_SHA" != "$SHA" ]; then
  echo "清单里的 SHA 和本地包不一致：清单 ${SHA}，本地 ${LOCAL_SHA}"
  exit 1
fi

if [ "$CHECK_ONLY" -eq 0 ]; then
  [ -n "$TARGET" ] || { echo "没设 FRAQON_DEPLOY_TARGET，无法上传"; exit 1; }
  case "$TARGET" in
    /*)
      mkdir -p "$TARGET/download"
      rsync -a site/ "$TARGET/"
      ;;
    *:*)
      rsync -az site/ "$TARGET/"
      ;;
    *)
      echo "目标格式不认识：$TARGET（本地用绝对路径，远端用 user@host:/path）"
      exit 1
      ;;
  esac
  echo "已上传：$TARGET"
fi

# 回读校验：优先线上 URL；没设就直接校验部署目录里的文件。
BASE="${FRAQON_DEPLOY_URL:-}"
if [ -z "$BASE" ] && [ "$CHECK_ONLY" -eq 0 ]; then
  case "$TARGET" in
    /*) BASE="$TARGET" ;;
    *) echo "远端上传后请设 FRAQON_DEPLOY_URL 做线上回读校验"; BASE="" ;;
  esac
fi

if [ -n "$BASE" ]; then
  TMP=$(mktemp -d)
  trap 'rm -rf "$TMP"' EXIT
  URL="$BASE/updates.json"
  case "$BASE" in
    http*) curl -fsSL --max-time 20 "$URL" -o "$TMP/updates.json" ;;
    *) cp "$BASE/updates.json" "$TMP/updates.json" ;;
  esac
  REMOTE_VER=$(python3 -c 'import json,sys;print(json.load(open(sys.argv[1]))["version"])' "$TMP/updates.json")
  REMOTE_SHA=$(python3 -c 'import json,sys;print(json.load(open(sys.argv[1]))["sha256"])' "$TMP/updates.json")
  if [ "$REMOTE_VER" != "$VER" ] || [ "$REMOTE_SHA" != "$SHA" ]; then
    echo "线上清单不一致：版本 ${REMOTE_VER} / SHA ${REMOTE_SHA}"
    exit 1
  fi
  ZIP_URL="$BASE/download/Fraqon-$VER.zip"
  case "$BASE" in
    http*) curl -fsSL --max-time 120 "$ZIP_URL" -o "$TMP/pkg.zip" ;;
    *) cp "$BASE/download/Fraqon-$VER.zip" "$TMP/pkg.zip" ;;
  esac
  GOT_SHA=$(shasum -a 256 "$TMP/pkg.zip" | cut -d' ' -f1)
  if [ "$GOT_SHA" != "$SHA" ]; then
    echo "回读的包 SHA 不一致：清单 ${SHA}，下载 ${GOT_SHA}"
    exit 1
  fi
  echo "回读校验通过：v$VER · SHA ${SHA%????????}…"
fi

echo "发布就绪：v${VER}（${ZIP}）"
