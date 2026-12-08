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
SITE="${FRAQON_SITE_DIR:-site}"
CHECK_ONLY=0
[ "${1:-}" = "--check" ] || [ "$#" -eq 0 ] || { echo "用法：deploy.sh [--check]"; exit 1; }
[ "${1:-}" = "--check" ] && CHECK_ONLY=1

[ -f "$SITE/updates.json" ] || { echo "缺 ${SITE}/updates.json，先跑 ./scripts/release.sh"; exit 1; }
VER=$(SITE="$SITE" python3 -c 'import os,json;print(json.load(open(os.environ["SITE"]+"/updates.json"))["version"])')
SHA=$(SITE="$SITE" python3 -c 'import os,json;print(json.load(open(os.environ["SITE"]+"/updates.json"))["sha256"])')
ZIP="$SITE/download/Fraqon-$VER.zip"
[ -f "$ZIP" ] || { echo "缺更新包 ${ZIP}，先跑 ./scripts/release.sh"; exit 1; }
LOCAL_SHA=$(shasum -a 256 "$ZIP" | cut -d' ' -f1)
if [ "$LOCAL_SHA" != "$SHA" ]; then
  echo "清单里的 SHA 和本地包不一致：清单 ${SHA}，本地 ${LOCAL_SHA}"
  exit 1
fi

SITE="$SITE" ./scripts/check-release.sh || { echo "发布一致性巡检未过，停止部署"; exit 1; }

if [ -f "$SITE/plugins/index.json" ]; then
  python3 - "$SITE/plugins/index.json" "$SITE/plugins/download" <<'PY'
import hashlib, json, os, sys
index_path, download = sys.argv[1], sys.argv[2]
data = json.load(open(index_path, encoding="utf-8"))
plugins = data.get("plugins", [])
for entry in plugins:
    name = os.path.basename(entry.get("download", "").split("?")[0])
    path = os.path.join(download, name)
    if not name or not os.path.isfile(path):
        sys.exit(f"插件索引缺包：{entry.get('id')} · {name}")
    sha = hashlib.sha256(open(path, "rb").read()).hexdigest()
    if sha != entry.get("sha256", "").lower():
        sys.exit(f"插件包 SHA 不一致：{entry.get('id')} 清单 {entry.get('sha256')}，实际 {sha}")
print(f"插件索引校验通过：{len(plugins)} 个条目")
PY
fi

if [ "$CHECK_ONLY" -eq 0 ]; then
  [ -n "$TARGET" ] || { echo "没设 FRAQON_DEPLOY_TARGET，无法上传"; exit 1; }
  case "$TARGET" in
    /*)
      mkdir -p "$TARGET/download"
      rsync -a "$SITE/" "$TARGET/"
      ;;
    *:*)
      rsync -az "$SITE/" "$TARGET/"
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
  if [ -f "$SITE/plugins/index.json" ]; then
    case "$BASE" in
      http*) curl -fsSL --max-time 20 "$BASE/plugins/index.json" -o "$TMP/plugins.json" ;;
      *) cp "$BASE/plugins/index.json" "$TMP/plugins.json" ;;
    esac
    python3 - "$SITE/plugins/index.json" "$TMP/plugins.json" <<'PY'
import json, sys
local = json.load(open(sys.argv[1], encoding="utf-8")).get("plugins", [])
remote = json.load(open(sys.argv[2], encoding="utf-8")).get("plugins", [])
def keys(items):
    return {p.get("id"): (p.get("version"), p.get("sha256")) for p in items}
if keys(local) != keys(remote):
    sys.exit("线上插件索引与本地不一致")
print(f"线上插件索引一致：{len(remote)} 个条目")
PY
  fi
  echo "回读校验通过：v$VER · SHA ${SHA%????????}…"
fi

echo "发布就绪：v${VER}（${ZIP}）"
