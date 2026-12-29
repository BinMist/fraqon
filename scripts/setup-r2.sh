#!/usr/bin/env bash
# 一次性初始化：创建 R2 bucket（fraqon-dl）、建 workers.dev 子域、部署下载 Worker。
#
# 用法：bash scripts/setup-r2.sh
#
# 前置：R2 已在 Cloudflare Dashboard 启用
#   https://dash.cloudflare.com/?to=/:account/r2
#   （需绑定支付方式；免费额度 10 GB 存储，出站流量不计费）
set -euo pipefail

ROOT="$(cd "$(dirname "$0")/.." && pwd)"
BUCKET="${FRAQON_BUCKET:-fraqon-dl}"
SUBDOMAIN="${FRAQON_WORKERS_SUBDOMAIN:-fraqon}"
BASE="${FRAQON_DL_BASE:-https://fraqon-dl.fraqon.workers.dev}"

cd "$ROOT"

echo "→ 检查 R2 状态"
if ! out=$(wrangler r2 bucket list 2>&1); then
  echo "$out" >&2
  if grep -q "10042" <<<"$out"; then
    cat >&2 <<'MSG'

✗ R2 还没启用，先开通再执行本脚本：
  https://dash.cloudflare.com/?to=/:account/r2
MSG
    exit 2
  fi
  exit 1
fi

if grep -q "$BUCKET" <<<"$out"; then
  echo "  bucket 已存在：$BUCKET"
else
  echo "  创建 bucket：$BUCKET"
  wrangler r2 bucket create "$BUCKET"
fi

echo "→ 确认 workers.dev 子域：$SUBDOMAIN"
TOKEN=$(grep -o 'oauth_token = "[^"]*"' "$HOME/Library/Preferences/.wrangler/config/default.toml" | cut -d'"' -f2)
ACC=$(wrangler whoami 2>/dev/null | grep -oE '[0-9a-f]{32}' | head -1)
cur=$(curl -s -H "Authorization: Bearer $TOKEN" \
  "https://api.cloudflare.com/client/v4/accounts/${ACC}/workers/subdomain")
now=$(python3 -c 'import json,sys;d=json.load(sys.stdin);print((d.get("result") or {}).get("subdomain",""))' <<<"$cur")
if [ "$now" = "$SUBDOMAIN" ]; then
  echo "  已就绪：${SUBDOMAIN}.workers.dev"
else
  echo "  设置子域 ${SUBDOMAIN}.workers.dev（原值：${now:-无}）"
  curl -s -X PUT -H "Authorization: Bearer $TOKEN" -H "content-type: application/json" \
    "https://api.cloudflare.com/client/v4/accounts/${ACC}/workers/subdomain" \
    --data "{\"subdomain\":\"${SUBDOMAIN}\"}" | head -c 300
  echo
fi

echo "→ 部署 Worker（fraqon-dl）"
bash "$ROOT/scripts/deploy-dl.sh"
