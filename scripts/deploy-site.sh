#!/usr/bin/env bash
# 把 site/pub（官网单页 + 自持素材）发布到 Cloudflare Pages 项目 fraqon。
#
# 用法：bash scripts/deploy-site.sh
#
# 为什么必须带 --branch main：
#   不带时 wrangler 按当前 git 分支（master）推成「预览部署」，
#   生产域名 fraqon.pages.dev 不会更新，访问主域仍 404。
#
# 为什么二进制不进 Pages：
#   站内直接分发未公证 .dmg 会被 Google 安全浏览按主机名整站标记为危险站。
#   安装包一律走 R2 + Worker 直链（见 scripts/upload-release.sh）。
set -euo pipefail

ROOT="$(cd "$(dirname "$0")/.." && pwd)"
PROJECT="${FRAQON_PAGES_PROJECT:-fraqon}"
DIR="${1:-site/pub}"

cd "$ROOT"

# 站点目录自检：入口与素材必须齐
[ -f "$DIR/index.html" ] || { echo "✗ 缺少 ${DIR}/index.html" >&2; exit 1; }
missing=0
while read -r ref; do
  [ -f "$DIR/$ref" ] || { echo "  ✗ 引用缺失：${ref}" >&2; missing=1; }
done < <(grep -oE 'assets/[A-Za-z0-9_.-]+' "$DIR/index.html" | sort -u)
[ "$missing" = 0 ] || exit 1

echo "→ 发布 ${DIR} → Pages 项目 ${PROJECT} （分支 main）"
wrangler pages deploy "$DIR" --project-name "$PROJECT" --branch main --commit-dirty=true

echo "→ 生产域名：https://${PROJECT}.pages.dev/"
