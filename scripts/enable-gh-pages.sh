#!/usr/bin/env bash
# 启用 / 查询 GitHub Pages（仓库设置里的 Pages 一栏），来源固定为 gh-pages 分支根目录。
#
# 用法：
#   bash scripts/enable-gh-pages.sh          # 启用（幂等：已启用则只打印现状）
#   bash scripts/enable-gh-pages.sh --status # 只看现状
#
# 依赖 gh CLI（已登录）。走 API 而不是网页，好处是可复现、可留证。
set -euo pipefail

REPO="${FRAQON_REPO:-BinMist/fraqon}"
BRANCH="${FRAQON_PAGES_BRANCH:-gh-pages}"
GH="${GH_BIN:-/opt/homebrew/bin/gh}"

if [ "${1:-}" = "--status" ]; then
  "$GH" api "repos/$REPO/pages" --jq '{status,url,html_url,build_type,source}'
  exit 0
fi

if "$GH" api "repos/$REPO/pages" >/dev/null 2>&1; then
  echo "→ Pages 已启用，现状："
  "$GH" api "repos/$REPO/pages" --jq '{status,url,html_url,build_type,source}'
  exit 0
fi

echo "→ 启用 Pages：来源 $BRANCH 分支根目录"
"$GH" api -X POST "repos/$REPO/pages" \
  -f "source[branch]=$BRANCH" -f "source[path]=/" \
  --jq '{status,url,html_url,build_type,source}'

echo "→ 触发一次构建并等待"
"$GH" api -X POST "repos/$REPO/pages/builds" >/dev/null 2>&1 || true

for i in $(seq 1 20); do
  st=$("$GH" api "repos/$REPO/pages" --jq '.status' 2>/dev/null || echo unknown)
  echo "  第 ${i} 次：status=${st}"
  [ "$st" = "built" ] && break
  sleep 10
done
