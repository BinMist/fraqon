#!/usr/bin/env bash
# 用 Gitee OpenAPI 创建发行版并上传附件，免去网页手工操作。
#
# 前提：本机 git credential 里已存 Gitee 的 oauth2 token
#（首次 push 成功后通常就有了）。用法：
#   ./scripts/publish-gitee-release.sh
#   FRAQON_GITEE_REPO=binsail/fraqon ./scripts/publish-gitee-release.sh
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
NOTES="docs/releases/${VERSION}.md"
[[ -f "$ASSET" ]] || { echo "缺发布包 ${ASSET}，先跑 ./scripts/release.sh"; exit 1; }
[[ -f "$DMG" ]] || { echo "缺安装包 ${DMG}，先跑 ./scripts/release.sh"; exit 1; }
[[ -f "$NOTES" ]] || { echo "缺发布说明 ${NOTES}"; exit 1; }

VERSION="$VERSION" ASSETS="$ASSET:$DMG" NOTES="$NOTES" \
FRAQON_GITEE_REPO="${FRAQON_GITEE_REPO:-binsail/fraqon}" python3 - <<'PY'
import json, os, pathlib, subprocess, urllib.error, urllib.parse, urllib.request, uuid

version = os.environ['VERSION']
assets = [pathlib.Path(p) for p in os.environ['ASSETS'].split(':') if p]
notes = pathlib.Path(os.environ['NOTES']).read_text()
repo = os.environ['FRAQON_GITEE_REPO']
tag = f'v{version}'

cred = subprocess.run(
    ['git', 'credential', 'fill'],
    input='protocol=https\nhost=gitee.com\n\n',
    text=True, capture_output=True, check=True,
).stdout
token = dict(line.split('=', 1) for line in cred.splitlines() if '=' in line).get('password', '')
if not token:
    raise SystemExit('git credential 里没有 gitee.com 的凭据，先手动 push 一次')

def api(path, data=None, headers=None, method=None):
    sep = '?' if '?' not in path else '&'
    url = f'https://gitee.com/api/v5/repos/{repo}/{path}{sep}access_token={urllib.parse.quote(token)}'
    req = urllib.request.Request(url, data=data, headers=headers or {}, method=method)
    with urllib.request.urlopen(req, timeout=180) as response:
        return json.load(response)

body = urllib.parse.urlencode({
    'tag_name': tag,
    'name': f'Fraqon {version}',
    'body': notes,
    'target_commitish': 'main',
    'prerelease': 'false',
}).encode()
try:
    release = api('releases', data=body, method='POST')
except urllib.error.HTTPError as exc:
    detail = exc.read().decode(errors='replace')[:400]
    raise SystemExit(f'创建发行版失败：HTTP {exc.code} {detail}')
print(f'发行版已创建：{tag}（id {release.get("id")}）')

for asset in assets:
    boundary = '----fraqon' + uuid.uuid4().hex
    parts = []
    def field(name, value):
        parts.append(f'--{boundary}\r\nContent-Disposition: form-data; name="{name}"\r\n\r\n{value}\r\n'.encode())
    field('access_token', token)
    ctype = 'application/x-apple-diskimage' if asset.suffix == '.dmg' else 'application/zip'
    parts.append(
        f'--{boundary}\r\nContent-Disposition: form-data; name="file"; filename="{asset.name}"\r\n'
        f'Content-Type: {ctype}\r\n\r\n'.encode() + asset.read_bytes() + b'\r\n'
    )
    parts.append(f'--{boundary}--\r\n'.encode())
    try:
        attachment = api(
            f'releases/{release["id"]}/attach_files',
            data=b''.join(parts),
            headers={'Content-Type': f'multipart/form-data; boundary={boundary}'},
            method='POST',
        )
    except urllib.error.HTTPError as exc:
        detail = exc.read().decode(errors='replace')[:400]
        raise SystemExit(f'上传附件失败 {asset.name}：HTTP {exc.code} {detail}')
    print(f'附件已上传：{attachment.get("name")}（{attachment.get("size")} 字节）')
    print(f'下载地址：{attachment.get("browser_download_url") or attachment.get("download_url")}')
PY

echo
echo "线上回读校验："
FRAQON_VERIFY_REMOTE=1 ./scripts/check-gitee-release.sh
echo
echo "提交并推送清单："
echo "  git add updates.json docs/releases Cargo.toml Cargo.lock packaging/Info.plist"
echo "  git commit -m \"发布 v${VERSION}\" && git push"
