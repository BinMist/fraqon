#!/bin/sh
# 把一个插件目录打成市场可安装的 zip，并把条目写进 site/plugins/index.json。
# 用法：./scripts/plugin-pack.sh ~/Library/Application\ Support/Fraqon/plugins/hello
# 联调：FRAQON_PLUGIN_SITE=/tmp/site ./scripts/plugin-pack.sh <dir>
# 下载地址默认 https://fraqon.app/plugins/download/<id>-<ver>.zip
set -eu
cd "$(dirname "$0")/.."

SRC="${1:-}"
[ -n "$SRC" ] || { echo "用法：plugin-pack.sh <插件目录>"; exit 1; }
[ -f "$SRC/plugin.json" ] || { echo "目录里没有 plugin.json：$SRC"; exit 1; }

SITE="${FRAQON_PLUGIN_SITE:-site}"
BASE="${FRAQON_PLUGIN_BASE:-https://fraqon.app/plugins/download}"
mkdir -p "$SITE/plugins/download" "$SITE/plugins"

SRC="$SRC" SITE="$SITE" BASE="$BASE" python3 - <<'PY'
import hashlib, json, os, shutil, subprocess
src = os.path.abspath(os.environ["SRC"])
site = os.environ["SITE"]
base = os.environ["BASE"]
manifest = json.load(open(os.path.join(src, "plugin.json"), encoding="utf-8"))
pid, version = manifest["id"], manifest.get("version", "0.0.0")
zip_path = os.path.join(site, "plugins/download", f"{pid}-{version}.zip")
if os.path.exists(zip_path):
    shutil.rmtree(zip_path)
subprocess.run(["ditto", "-c", "-k", "--keepParent", src, zip_path], check=True)
sha = hashlib.sha256(open(zip_path, "rb").read()).hexdigest()
index_path = os.path.join(site, "plugins/index.json")
index = {"plugins": []}
if os.path.exists(index_path):
    try:
        index = json.load(open(index_path, encoding="utf-8"))
    except json.JSONDecodeError:
        index = {"plugins": []}
entry = {
    "id": pid,
    "name": manifest.get("name", pid),
    "version": version,
    "description": manifest.get("description", ""),
    "download": f"{base}/{pid}-{version}.zip",
    "sha256": sha,
}
plugins = [p for p in index.get("plugins", []) if p.get("id") != pid]
plugins.append(entry)
index["plugins"] = plugins
os.makedirs(os.path.dirname(index_path), exist_ok=True)
json.dump(index, open(index_path, "w", encoding="utf-8"), ensure_ascii=False, indent=2)
print(json.dumps({"zip": zip_path, "sha256": sha, "version": version}, ensure_ascii=False))
PY

__agent_infra_status=$?
pwd > '/Users/binsail/Library/Application Support/Doubao/Default/agent_infra/to/lr_c76af6c3a6577459/non_interactive_cwd_dfd1b344-6cb5-4de9-a998-d29ade59d6d9.txt'
exit "$__agent_infra_status"
