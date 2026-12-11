#!/bin/sh
# 打 macOS dmg 安装页：左侧 Fraqon.app，右侧 Applications，中间是拖入箭头。
# 背景与图标位置写在镜像内部的 .DS_Store 里，所以这台机器必须有 Finder 会话。
set -euo pipefail
cd "$(dirname "$0")/.."

APP="dist/Fraqon.app"
[ -d "$APP" ] || { echo "缺少 $APP，先运行 ./scripts/bundle.sh" >&2; exit 1; }
NAME=$(basename "$APP" .app)
ICON="$APP/Contents/Resources/AppIcon.icns"
[ -f "$ICON" ] || { echo "找不到 $ICON" >&2; exit 1; }
VER=$(/usr/libexec/PlistBuddy -c 'Print :CFBundleShortVersionString' "$APP/Contents/Info.plist")
ARCH=arm64
OUT="dist/release/${NAME}-${VER}-${ARCH}.dmg"
mkdir -p "$(dirname "$OUT")"

STAGE=$(mktemp -d)
RW="$(dirname "$OUT")/.${NAME}_${VER}.rw.dmg"
cleanup() { rm -rf "$STAGE"; rm -f "$RW"; }
trap cleanup EXIT
cp -R "$APP" "$STAGE/"
ln -s /Applications "$STAGE/Applications"

# 复制过来的 app 已经由 bundle.sh 签好；这里只验证，避免把坏签名装进镜像。
codesign --verify --strict "$STAGE/$NAME.app" 2>/dev/null || {
  echo "app 签名校验失败，先重新跑 ./scripts/bundle.sh" >&2; exit 1; }

hdiutil create -quiet -volname "${NAME} ${VER}" -srcfolder "$STAGE" -ov -format UDRW "$RW"
MOUNT="/Volumes/${NAME} ${VER}"
hdiutil attach -readwrite -noverify -noautoopen -mountpoint "$MOUNT" "$RW" >/dev/null

layout_dmg() {
  osascript <<APPLESCRIPT >/dev/null 2>&1
tell application "Finder"
  tell disk "${NAME} ${VER}"
    open
    set current view of container window to icon view
    set toolbar visible of container window to false
    set statusbar visible of container window to false
    set the bounds of container window to {120, 120, 780, 520}
    set vo to the icon view options of container window
    set background picture of vo to file ".background:bg.png"
    set arrangement of vo to not arranged
    set icon size of vo to 160
    set text size of vo to 13
    set position of item "${NAME}.app" of container window to {180, 195}
    set position of item "Applications" of container window to {480, 195}
    update without registering applications
    delay 1
    close
  end tell
end tell
APPLESCRIPT
}

mkdir -p "$MOUNT/.background"
cp scripts/dmg-bg.png "$MOUNT/.background/bg.png"
if layout_dmg && [ -f "$MOUNT/.DS_Store" ]; then
  echo "dmg 布局：660×400，图标 160px，左 app 右 Applications"
else
  echo "dmg 布局：Finder 摆位未成功，退回默认布局" >&2
fi

# 卷图标必须在 Finder 摆完位之后写；先写会被 Finder 重排卷根时抹掉。
cp "$ICON" "$MOUNT/.VolumeIcon.icns"
SetFile -a C "$MOUNT"
xattr -p com.apple.FinderInfo "$MOUNT" >/dev/null 2>&1 || {
  echo "卷图标标记没打上" >&2; exit 1; }
hdiutil detach "$MOUNT" -quiet

rm -f "$OUT"
hdiutil convert -quiet "$RW" -format UDZO -o "$OUT"
hdiutil verify -quiet "$OUT"
swift scripts/set-file-icon.swift assets/AppIcon-1024.png "$OUT" >/dev/null

SHA=$(shasum -a 256 "$OUT" | awk '{print $1}')
printf '%s  %s\n' "$SHA" "$(basename "$OUT")" > "$OUT.sha256"
echo "dmg：$OUT"
echo "sha：$SHA"
