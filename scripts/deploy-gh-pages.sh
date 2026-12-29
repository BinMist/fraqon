#!/usr/bin/env bash
# 把 site/pub（官网单页 + 自持素材）发布到 GitHub Pages 的 gh-pages 分支。
#
# 用法：bash scripts/deploy-gh-pages.sh
#
# 站点地址：https://binmist.github.io/fraqon/
#   → 这是「项目页」，URL 带仓库名前缀 /fraqon/，
#     所以站内所有资源引用必须是相对路径（assets/...），不能写 /assets/...
#   → 脚本会先自检绝对路径引用，命中就直接退出。
#
# 为什么单独一个分支而不是 /docs 目录：
#   发布产物与源码同库不同枝，源码仓的 git log 不被静态文件刷屏；
#   gh-pages 分支可随时整枝重写（--force），没有历史包袱。
#
# 二进制不放这里：GitHub Pages 同样属于共享静态主机（binmist.github.io），
# 站内直发未公证 dmg 会被 Google 安全浏览按主机名标记。
# 安装包统一走 GitHub Releases 直链。
set -euo pipefail

ROOT="$(cd "$(dirname "$0")/.." && pwd)"
SRC="${1:-$ROOT/site/pub}"
REMOTE="${FRAQON_PAGES_REMOTE:-github}"
BRANCH="${FRAQON_PAGES_BRANCH:-gh-pages}"
MSG="${FRAQON_PAGES_MSG:-site: 发布 $(date +%F\ %H:%M)}"

cd "$ROOT"

# 1. 自检：入口 + 素材齐、无绝对路径引用
[ -f "$SRC/index.html" ] || { echo "✗ 缺少 $SRC/index.html" >&2; exit 1; }

miss=0
while read -r ref; do
  [ -f "$SRC/$ref" ] || { echo "  ✗ 素材缺失：$ref" >&2; miss=1; }
done < <(grep -oE 'assets/[A-Za-z0-9_.-]+' "$SRC/index.html" | sort -u)
[ "$miss" = 0 ] || exit 1

abs=$(grep -oE '(src|href)="/[^"]*"' "$SRC/index.html" | sort -u || true)
if [ -n "$abs" ]; then
  echo "✗ 发现绝对路径引用，会破坏 /fraqon/ 子路径：" >&2
  echo "$abs" >&2
  exit 1
fi

url="$(git remote get-url "$REMOTE")"

# 2. 组装临时发布目录（.nojekyll 必须有：否则下划线开头的文件会被 Jekyll 丢掉）
tmp="$(mktemp -d)"
trap 'rm -rf "$tmp"' EXIT
cp -R "$SRC"/. "$tmp"/
touch "$tmp/.nojekyll"

echo "→ 发布目录：$tmp"
( cd "$tmp" && find . -type f | sed 's|^\./||' | sort | while read -r f; do
    printf '  %8s B  %s\n' "$(wc -c <"$f" | tr -d ' ')" "$f"
  done )

# 3. 整枝重写 gh-pages
( cd "$tmp"
  git init -q
  git checkout -q -b "$BRANCH"
  git add -A
  git -c user.name="$(git -C "$ROOT" config user.name)" \
      -c user.email="$(git -C "$ROOT" config user.email)" \
      commit -qm "$MSG"
  echo "→ 推送到 $REMOTE $BRANCH"
  git push --force "$url" "$BRANCH"
)

echo "→ 站点地址：https://binmist.github.io/fraqon/"
echo "  （首次发布需先在仓库启用 Pages，见 scripts/enable-gh-pages.sh）"
