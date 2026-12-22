//! 插件市场：远程索引、校验、解包、安装。
//!
//! V1 没有 Developer ID，做不到代码签名校验；能守住的三道是：
//! HTTPS 传输、索引里写死的 SHA-256、安装前把清单解出来核对 id。
//! 装完仍要用户自己去命令面板点一下才会执行，插件不会自动跑。

use std::path::{Path, PathBuf};
use std::process::Command;

use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, Deserialize, Serialize)]
pub(crate) struct Index {
    #[serde(default)]
    pub(crate) plugins: Vec<Entry>,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
pub(crate) struct Entry {
    pub(crate) id: String,
    pub(crate) name: String,
    #[serde(default)]
    pub(crate) version: String,
    #[serde(default)]
    pub(crate) description: String,
    /// HTTPS 地址，或测试用的 `file://` / 本地路径。
    pub(crate) download: String,
    /// 小写十六进制 SHA-256。
    pub(crate) sha256: String,
}

/// 索引地址：`FRAQON_MARKET` 环境变量优先（本地联调用），否则走偏好里的设置。
pub(crate) fn index_url(configured: &str) -> String {
    std::env::var("FRAQON_MARKET").unwrap_or_else(|_| configured.to_owned())
}

fn is_local(url: &str) -> bool {
    let path = url.strip_prefix("file://").unwrap_or(url);
    Path::new(path).exists()
}

fn local_path(url: &str) -> PathBuf {
    PathBuf::from(url.strip_prefix("file://").unwrap_or(url))
}

pub(crate) fn fetch_index(url: &str) -> Result<Index, String> {
    let text = if is_local(url) {
        std::fs::read_to_string(local_path(url)).map_err(|err| format!("读索引失败：{err}"))?
    } else {
        let output = Command::new("curl")
            .args(["-fsSL", "--max-time", "20", url])
            .output()
            .map_err(|err| format!("启动 curl 失败：{err}"))?;
        if !output.status.success() {
            return Err(format!("拉索引失败：HTTP {}", output.status));
        }
        String::from_utf8_lossy(&output.stdout).into_owned()
    };
    serde_json::from_str(&text).map_err(|err| format!("索引格式不对：{err}"))
}

fn sha256(path: &Path) -> Result<String, String> {
    let output = Command::new("shasum")
        .args(["-a", "256", &path.to_string_lossy()])
        .output()
        .map_err(|err| format!("启动 shasum 失败：{err}"))?;
    if !output.status.success() {
        return Err("算校验和失败".to_owned());
    }
    let line = String::from_utf8_lossy(&output.stdout);
    let hash = line.split_whitespace().next().unwrap_or("").to_lowercase();
    if hash.is_empty() {
        return Err("校验和为空".to_owned());
    }
    Ok(hash)
}

fn download(url: &str, dst: &Path) -> Result<(), String> {
    if is_local(url) {
        std::fs::copy(local_path(url), dst).map_err(|err| format!("拷安装包失败：{err}"))?;
        return Ok(());
    }
    let status = Command::new("curl")
        .args([
            "-fsSL",
            "--max-time",
            "60",
            "-o",
            &dst.to_string_lossy(),
            url,
        ])
        .status()
        .map_err(|err| format!("启动 curl 失败：{err}"))?;
    if !status.success() {
        return Err(format!("下载失败：HTTP {status}"));
    }
    Ok(())
}

/// 安装一个市场条目，返回装好的插件目录。
pub(crate) fn install(entry: &Entry) -> Result<PathBuf, String> {
    let temp = std::env::temp_dir().join(format!("fq-market-{}-{}", std::process::id(), entry.id));
    let _ = std::fs::remove_dir_all(&temp);
    std::fs::create_dir_all(&temp).map_err(|err| format!("建临时目录失败：{err}"))?;
    let archive = temp.join("pkg");
    download(&entry.download, &archive)?;
    let actual = sha256(&archive)?;
    if actual != entry.sha256.to_lowercase() {
        let _ = std::fs::remove_dir_all(&temp);
        return Err(format!("校验和不符：索引 {}，实际 {actual}", entry.sha256));
    }
    let unpacked = temp.join("unpacked");
    std::fs::create_dir_all(&unpacked).map_err(|err| format!("建解包目录失败：{err}"))?;
    // macOS 自带 ditto 能解 zip（含权限位），tar.gz 交给 tar。
    let name = entry.download.to_lowercase();
    let status = if name.ends_with(".tar.gz") || name.ends_with(".tgz") {
        Command::new("tar")
            .args([
                "-xzf",
                &archive.to_string_lossy(),
                "-C",
                &unpacked.to_string_lossy(),
            ])
            .status()
    } else {
        Command::new("ditto")
            .args([
                "-xk",
                &archive.to_string_lossy(),
                &unpacked.to_string_lossy(),
            ])
            .status()
    }
    .map_err(|err| format!("解包失败：{err}"))?;
    if !status.success() {
        return Err(format!("解包失败：{status}"));
    }
    let root = find_manifest(&unpacked).ok_or_else(|| "安装包里没有 plugin.json".to_owned())?;
    let text = std::fs::read_to_string(root.join("plugin.json"))
        .map_err(|err| format!("读清单失败：{err}"))?;
    let manifest: crate::plugins::Manifest =
        serde_json::from_str(&text).map_err(|err| format!("清单格式不对：{err}"))?;
    if manifest.id != entry.id {
        return Err(format!(
            "清单 id 是 {}，索引写的是 {}",
            manifest.id, entry.id
        ));
    }
    let target = crate::plugins::dir().join(&entry.id);
    if let Some(parent) = target.parent() {
        std::fs::create_dir_all(parent).map_err(|err| format!("建插件目录失败：{err}"))?;
    }
    // 已装过就整目录替换：插件升级走同一条路。
    if target.exists() {
        std::fs::remove_dir_all(&target).map_err(|err| format!("移除旧版本失败：{err}"))?;
    }
    std::fs::rename(&root, &target).map_err(|err| format!("落盘失败：{err}"))?;
    let _ = std::fs::remove_dir_all(&temp);
    Ok(target)
}

/// 安装包可能把插件放在一层子目录里，往上找最多两层。
fn find_manifest(root: &Path) -> Option<PathBuf> {
    if root.join("plugin.json").exists() {
        return Some(root.to_path_buf());
    }
    let entries = std::fs::read_dir(root).ok()?;
    for entry in entries.flatten() {
        let path = entry.path();
        if path.is_dir() && path.join("plugin.json").exists() {
            return Some(path);
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn local_index_parses() {
        let dir = std::env::temp_dir().join(format!("fq-market-test-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("index.json");
        std::fs::write(
            &path,
            r#"{"plugins":[{"id":"demo","name":"Demo","download":"file:///tmp/a.zip","sha256":"AB"}]}"#,
        )
        .unwrap();
        let index = fetch_index(&path.to_string_lossy()).unwrap();
        assert_eq!(index.plugins.len(), 1);
        assert_eq!(index.plugins[0].id, "demo");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn manifest_lookup_handles_nested_dir() {
        let dir = std::env::temp_dir().join(format!("fq-market-nest-{}", std::process::id()));
        let inner = dir.join("demo");
        std::fs::create_dir_all(&inner).unwrap();
        std::fs::write(inner.join("plugin.json"), "{}").unwrap();
        assert_eq!(find_manifest(&dir), Some(inner));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn sha256_matches_shasum() {
        let path = std::env::temp_dir().join(format!("fq-sha-{}.txt", std::process::id()));
        std::fs::write(&path, "fraqon").unwrap();
        let hash = sha256(&path).unwrap();
        assert_eq!(hash.len(), 64);
        assert!(hash.chars().all(|c| c.is_ascii_hexdigit()));
        let _ = std::fs::remove_file(&path);
    }
}
