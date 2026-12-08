#!/bin/sh
# 发布一致性巡检：应用版本、站点清单、下载页、更新包内容、插件索引必须互相说得通。
# 用法：SITE=site ./scripts/check-release.sh   （默认 SITE=site）
# release.sh 和 deploy.sh 都会在关键节点调用它，失败即停。
set -eu
cd "$(dirname "$0")/.."
SITE="${SITE:-${FRAQON_SITE_DIR:-site}}"
VER=$(sed -n 's/^version[[:space:]]*=[[:space:]]*"\(.*\)"/\1/p' Cargo.toml | head -1)
SITE="$SITE" VER="$VER" python3 - <<'PY'
import hashlib, json, os, plistlib, sys, zipfile
site, ver = os.environ["SITE"], os.environ["VER"]
errors = []
def fail(msg): errors.append(msg)

updates_path = os.path.join(site, "updates.json")
if not os.path.isfile(updates_path):
    sys.exit(f"缺更新清单：{updates_path}")
data = json.load(open(updates_path, encoding="utf-8"))
if data.get("version") != ver:
    fail(f"updates.json 版本 {data.get('version')} ≠ Cargo {ver}")
zip_name = f"Fraqon-{ver}.zip"
if os.path.basename(data.get("url", "")) != zip_name:
    fail(f"updates.json 下载地址不是 {zip_name}")
app_zip = os.path.join(site, "download", zip_name)
if not os.path.isfile(app_zip):
    fail(f"缺应用包 {app_zip}")
else:
    sha = hashlib.sha256(open(app_zip, "rb").read()).hexdigest()
    if sha != data.get("sha256", "").lower():
        fail(f"应用包 SHA 不一致：清单 {data.get('sha256')}，实际 {sha}")
    try:
        with zipfile.ZipFile(app_zip) as zf:
            infos = [n for n in zf.namelist() if n.endswith("Fraqon.app/Contents/Info.plist")]
            if not infos:
                fail("应用包里没有 Fraqon.app/Contents/Info.plist")
            else:
                meta = plistlib.loads(zf.read(infos[0]))
                if str(meta.get("CFBundleShortVersionString")) != ver:
                    fail(f"应用包 Info.plist 版本 {meta.get('CFBundleShortVersionString')} ≠ {ver}")
    except zipfile.BadZipFile:
        fail("应用包不是合法 zip")

index_html = os.path.join(site, "index.html")
if not os.path.isfile(index_html):
    fail("缺下载页 index.html")
else:
    html = open(index_html, encoding="utf-8").read()
    need = [f"v{ver} · ", f"版本 {ver} · arm64", f"download/{zip_name}"]
    for token in need:
        if token not in html:
            fail(f"index.html 缺版本标记：{token}")

plugin_index = os.path.join(site, "plugins", "index.json")
if os.path.isfile(plugin_index):
    plugins = json.load(open(plugin_index, encoding="utf-8")).get("plugins", [])
    for entry in plugins:
        pid, pver = entry.get("id"), entry.get("version")
        expected = f"{pid}-{pver}.zip"
        if os.path.basename(entry.get("download", "")) != expected:
            fail(f"插件 {pid} 下载地址不是 {expected}")
        path = os.path.join(site, "plugins", "download", expected)
        if not os.path.isfile(path):
            fail(f"插件 {pid} 缺包 {expected}")
            continue
        sha = hashlib.sha256(open(path, "rb").read()).hexdigest()
        if sha != entry.get("sha256", "").lower():
            fail(f"插件 {pid} SHA 不一致")
        try:
            with zipfile.ZipFile(path) as zf:
                names = [n for n in zf.namelist() if n.endswith("plugin.json")]
                if not names:
                    fail(f"插件 {pid} 包里没有 plugin.json")
                    continue
                manifest = json.loads(zf.read(names[0]))
                for key in ("id", "version", "name", "description"):
                    expected_val = manifest.get(key) or ""
                    if key in entry and entry[key] != expected_val:
                        fail(f"插件 {pid} 清单 {key} 不一致：索引 {entry[key]}，包内 {expected_val}")
        except zipfile.BadZipFile:
            fail(f"插件 {pid} 包不是合法 zip")

if errors:
    for err in errors:
        print("✗", err)
    sys.exit(1)
print(f"发布一致性通过：应用 v{ver}，插件 {len(json.load(open(plugin_index, encoding='utf-8')).get('plugins', [])) if os.path.isfile(plugin_index) else 0} 个")
PY
