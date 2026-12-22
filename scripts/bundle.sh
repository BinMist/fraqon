#!/usr/bin/env bash
# 把 release 二进制打成一个可运行的 .app。
#
# 为什么必须有这一步：TCC（录屏权限）是按「有稳定 bundle id 的 app」记账的。
# 直接跑 target/release/fraqon-app 时，系统把它算到终端头上，反复运行会拿到
# 「preflight=true 但 SCShareableContent 报 TCC 拒绝」这种自相矛盾的状态。
set -euo pipefail

cd "$(dirname "$0")/.."
APP="dist/Fraqon.app"

cargo build --release -p fraqon-app

rm -rf "$APP"
mkdir -p "$APP/Contents/MacOS" "$APP/Contents/Resources"
cp packaging/Info.plist "$APP/Contents/Info.plist"
cp packaging/AppIcon.icns "$APP/Contents/Resources/AppIcon.icns"
cp target/release/fraqon-app "$APP/Contents/MacOS/fraqon-app"

# 小工具（OCR / 录音 / 翻译 / 录屏 / 动图）用 Swift 写，先统一编译到
# target/release，再复制进 MacOS 目录。这样直接跑 target/release/fraqon-app
# 和打包后的 app 都能按「和自己同目录」找到 sidecar，不会出现开发版 OCR
# 永远报「找不到 fraqon-ocr」。
./scripts/build-tools.sh
for tool in fraqon-ocr fraqon-rec fraqon-tr fraqon-cap fraqon-cam fraqon-anim fraqon-video; do
    if [ -x "target/release/$tool" ]; then
        cp "target/release/$tool" "$APP/Contents/MacOS/$tool"
    else
        echo "$tool 编译失败（对应功能会不可用）"
    fi
done

# 签名身份优先用 Apple Development：ad-hoc 每次构建 CDHash 都变，TCC 会把
# 更新后的 app 当成新应用，屏幕录制授权虽然开关还亮着、实际会被拒。
SIGN_ID="${FRAQON_SIGN_ID:-}"
if [ -z "$SIGN_ID" ]; then
    SIGN_ID=$(security find-identity -v -p codesigning 2>/dev/null | \
        sed -n 's/.*"\(Apple Development: .*\)"/\1/p' | head -1)
fi
if [ -z "$SIGN_ID" ]; then
    SIGN_ID="-"
    echo "未找到 Apple Development 身份，退回 ad-hoc 签名（TCC 授权会在每次更新后失效）"
fi

# 小工具也要单独签：TCC 按「签名身份」记账，没签的 helper 拿不到录屏权限，
# 表现是 SCShareableContent 返回 0 个显示器。
for tool in fraqon-cap fraqon-cam fraqon-anim fraqon-video fraqon-ocr fraqon-rec fraqon-tr; do
    codesign --force --sign "$SIGN_ID" --timestamp=none "$APP/Contents/MacOS/$tool" >/dev/null 2>&1 || true
done

codesign --force --sign "$SIGN_ID" --timestamp=none "$APP" >/dev/null 2>&1 || \
    echo "codesign 失败（不影响本地运行，但 TCC 授权可能不稳定）"

echo "打包完成：$APP"
echo "运行：open $APP"
