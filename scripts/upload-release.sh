#!/usr/bin/env bash
# 把 dist/release 里的 0.1.x 产物推到 Cloudflare R2（bucket: fraqon-dl），
# 并生成 Worker 根路径读取的发布索引 releases.json。
#
# 用法：bash scripts/upload-release.sh [产物目录，默认 dist/release]
# 可用环境变量覆盖：FRAQON_BUCKET / FRAQON_DL_BASE / FRAQON_VERSION / FRAQON_DATE
#
# 上传内容：
#   Fraqon-<ver>-arm64.dmg / .dmg.sha256   → bucket 根目录（文件名不变）
#   Fraqon-<ver>-arm64.zip / .zip.sha256   → bucket 根目录
#   releases.json                          → 自动生成的发布索引（官网/工具读取）
set -euo pipefail

cd "$(dirname "$0")/.."
DIR="${1:-dist/release}"
BUCKET="${FRAQON_BUCKET:-fraqon-dl}"
BASE="${FRAQON_DL_BASE:-https://fraqon-dl.fraqon.workers.dev}"
DATE="${FRAQON_DATE:-$(date +%F)}"

[ -d "$DIR" ] || { echo "目录不存在：${DIR}" >&2; exit 1; }

if ! out=$(wrangler r2 bucket list 2>&1); then
  echo "$out" >&2
  grep -q "10042" <<<"$out" && echo "✗ R2 未启用：https://dash.cloudflare.com/?to=/:account/r2" >&2
  exit 2
fi
grep -q "$BUCKET" <<<"$out" || { echo "✗ bucket 不存在：${BUCKET}（先跑 bash scripts/setup-r2.sh）" >&2; exit 2; }

shopt -s nullglob
files=("$DIR"/Fraqon-*-arm64.dmg "$DIR"/Fraqon-*-arm64.dmg.sha256 \
       "$DIR"/Fraqon-*-arm64.zip "$DIR"/Fraqon-*-arm64.zip.sha256)
[ ${#files[@]} -eq 0 ] && { echo "${DIR} 里没有 Fraqon-*-arm64 产物" >&2; exit 1; }

dmg=""; zip=""
for f in "${files[@]}"; do
  case "$f" in *.dmg) dmg="$f" ;; *.zip) zip="$f" ;; esac
done

VERSION="${FRAQON_VERSION:-}"
if [ -n "$dmg" ] && [ -z "$VERSION" ]; then
  name="$(basename "$dmg")"          # Fraqon-0.1.20-arm64.dmg
  v="${name#Fraqon-}"; VERSION="${v%%-*}"
fi

echo "→ bucket: ${BUCKET}（${DIR}）"
for f in "${files[@]}"; do
  name="$(basename "$f")"
  size=$(stat -f%z "$f")
  sha=$(shasum -a 256 "$f" | awk '{print $1}')
  printf '  %-44s %10s bytes  sha256=%s\n' "$name" "$size" "$sha"
  wrangler r2 object put "$BUCKET/$name" --file "$f" \
    --content-type application/octet-stream --remote >/dev/null
done

# ---- 生成 releases.json ----
if [ -n "$dmg" ]; then
  dname="$(basename "$dmg")"
  dsize=$(stat -f%z "$dmg"); dsha=$(shasum -a 256 "$dmg" | awk '{print $1}')
  zname=""; zsize=0; zsha=""
  if [ -n "$zip" ]; then
    zname="$(basename "$zip")"; zsize=$(stat -f%z "$zip"); zsha=$(shasum -a 256 "$zip" | awk '{print $1}')
  fi
  tmp="$(mktemp -t fraqon-releases)"
  python3 - "$tmp" "$VERSION" "$DATE" "$BASE" "$dname" "$dsize" "$dsha" "$zname" "$zsize" "$zsha" <<'PY'
import json, sys
out, version, date, base, dname, dsize, dsha, zname, zsize, zsha = sys.argv[1:11]
data = {
    "app": "Fraqon",
    "version": version,
    "date": date,
    "arch": "arm64",
    "dmg": {"url": f"{base}/{dname}", "bytes": int(dsize), "sha256": dsha},
    "updates": {"url": f"{base}/{zname}", "bytes": int(zsize), "sha256": zsha} if zname else None,
}
with open(out, "w", encoding="utf-8") as f:
    json.dump(data, f, ensure_ascii=False, indent=2)
    f.write("\n")
PY
  wrangler r2 object put "$BUCKET/releases.json" --file "$tmp" \
    --content-type application/json --remote >/dev/null
  rm -f "$tmp"
  echo "  releases.json → ${BASE}/releases.json"
  echo "✓ 直链：${BASE}/${dname}"
fi
