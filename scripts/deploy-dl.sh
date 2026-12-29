#!/usr/bin/env bash
# 部署下载 Worker 到 Cloudflare（workers.dev 子域 fraqon → fraqon-dl.fraqon.workers.dev）。
#
# 用法：bash scripts/deploy-dl.sh
# 前置：R2 已启用且 bucket fraqon-dl 存在（bash scripts/setup-r2.sh）
set -euo pipefail

ROOT="$(cd "$(dirname "$0")/.." && pwd)"
BASE="${FRAQON_DL_BASE:-https://fraqon-dl.fraqon.workers.dev}"

cd "$ROOT/infra/downloads-worker"

echo "→ 部署 Worker：$(grep -E '^name' wrangler.toml)"
wrangler deploy

echo "→ 健康检查 $BASE/healthz"
for i in 1 2 3 4 5; do
  code=$(curl -s -o /tmp/fraqon-healthz.json -w "%{http_code}" "$BASE/healthz" || true)
  if [ "$code" = "200" ]; then
    echo "  $(tr -d '\n' < /tmp/fraqon-healthz.json)"
    echo "✓ Worker 就绪：$BASE"
    exit 0
  fi
  echo "  第 ${i} 次探测：HTTP ${code}，等 3s 重试"
  sleep 3
done

echo "✗ Worker 健康检查失败（${BASE}/healthz）" >&2
exit 1
