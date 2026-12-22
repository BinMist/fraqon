#!/usr/bin/env bash
# 把 Swift 小工具编译到 target/release，保证直接跑 target/release/fraqon-app
# 时也能找到 fraqon-ocr / fraqon-tr 等同目录 sidecar。
set -euo pipefail
cd "$(dirname "$0")/.."
OUT="target/release"
mkdir -p "$OUT"
for tool in fraqon-ocr fraqon-rec fraqon-tr fraqon-cap fraqon-cam fraqon-anim fraqon-video; do
    src="tools/$tool.swift"
    if [ ! -f "$src" ]; then
        echo "缺少 $src"
        continue
    fi
    if [ ! -x "$OUT/$tool" ] || [ "$src" -nt "$OUT/$tool" ]; then
        if swiftc -O "$src" -o "$OUT/$tool"; then
            echo "已编译 $OUT/$tool"
        else
            echo "$tool 编译失败（对应功能会不可用）" >&2
        fi
    fi
done
