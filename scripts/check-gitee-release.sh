#!/usr/bin/env bash
# 发布一致性巡检：本地 zip、根目录 updates.json、Info.plist 版本、插件索引。
#
# 用法：
#   ./scripts/check-gitee-release.sh
#   FRAQON_VERIFY_REMOTE=1 ./scripts/check-gitee-release.sh   # 额外匿名回读 Gitee 附件
set -euo pipefail
cd "$(dirname "$0")/.."

VERSION="$(python3 - <<'PY'
import pathlib
for line in pathlib.Path('Cargo.toml').read_text().splitlines():
    line = line.strip()
    if line.startswith('version = '):
        print(line.split('"')[1])
        break
PY
)"
ASSET="dist/release/Fraqon-${VERSION}-arm64.zip"
DMG="dist/release/Fraqon-${VERSION}-arm64.dmg"

python3 - "$VERSION" "$ASSET" "$DMG" <<'PY'
import hashlib, json, os, plistlib, sys, zipfile
version, asset, dmg = sys.argv[1:4]
errors = []
def fail(msg): errors.append(msg)

if not os.path.isfile('updates.json'):
    sys.exit('缺 updates.json，先跑 ./scripts/release.sh')
data = json.load(open('updates.json', encoding='utf-8'))
if data.get('version') != version:
    fail(f'updates.json 版本 {data.get("version")} ≠ Cargo {version}')
if os.path.basename(data.get('url', '')) != os.path.basename(asset):
    fail(f'updates.json 下载地址不是 {os.path.basename(asset)}')
if len(data.get('sha256', '')) != 64:
    fail('updates.json 缺 64 位 SHA-256')

if not os.path.isfile(asset):
    fail(f'缺发布包 {asset}')
else:
    sha = hashlib.sha256(open(asset, 'rb').read()).hexdigest()
    if sha != data.get('sha256', '').lower():
        fail(f'发布包 SHA 不一致：清单 {data.get("sha256")}，实际 {sha}')
    try:
        with zipfile.ZipFile(asset) as zf:
            infos = [n for n in zf.namelist() if n.endswith('Fraqon.app/Contents/Info.plist')]
            if not infos:
                fail('发布包里没有 Fraqon.app/Contents/Info.plist')
            else:
                meta = plistlib.loads(zf.read(infos[0]))
                if str(meta.get('CFBundleShortVersionString')) != version:
                    fail(f'包内版本 {meta.get("CFBundleShortVersionString")} ≠ {version}')
    except zipfile.BadZipFile:
        fail('发布包不是合法 zip')

if not os.path.isfile(dmg):
    fail(f'缺安装页 {dmg}')
else:
    sha = hashlib.sha256(open(dmg, 'rb').read()).hexdigest()
    sha_file = dmg + '.sha256'
    if os.path.isfile(sha_file):
        expected = open(sha_file).read().split()[0].lower()
        if sha != expected:
            fail(f'dmg SHA 与 .sha256 不一致：{expected} ≠ {sha}')
    print(f'dmg：{os.path.getsize(dmg) / 1048576:.1f} MB，SHA {sha[:12]}…')

index = 'plugins/index.json'
if not os.path.isfile(index):
    fail('缺 plugins/index.json')
else:
    try:
        json.load(open(index, encoding='utf-8'))
    except json.JSONDecodeError as exc:
        fail(f'plugins/index.json 不是合法 JSON：{exc}')

if errors:
    for err in errors:
        print('✗', err)
    sys.exit(1)
print(f'本地发布一致性通过：v{version}，{(os.path.getsize(asset) / 1048576):.1f} MB')
PY

if [[ "${FRAQON_VERIFY_REMOTE:-}" == "1" ]]; then
    URL="$(python3 -c 'import json;print(json.load(open("updates.json"))["url"])')"
    EXPECT="$(python3 -c 'import json;print(json.load(open("updates.json"))["sha256"])')"
    TMP="$(mktemp -d)"
    trap 'rm -rf "$TMP"' EXIT
    echo "匿名回读：$URL"
    curl -fL --max-time 300 "$URL" -o "$TMP/pkg.zip"
    ACTUAL="$(shasum -a 256 "$TMP/pkg.zip" | cut -d' ' -f1)"
    [[ "$ACTUAL" == "$EXPECT" ]] || { echo "✗ 线上包 SHA 不一致：$ACTUAL"; exit 1; }
    echo "✓ 线上包 SHA 一致：${ACTUAL%????????}…"
fi
