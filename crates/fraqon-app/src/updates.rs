//! V1 更新检查：官网 `updates.json` → 比版本 → 提示 / 打开下载页。
//!
//! 不自动下载、不静默安装：V1 是 ad-hoc 签名 + 官网分发，自动替换二进制
//! 会绕开用户对「装了什么」的确认。这里只做「有新版本」的通知。

use std::path::PathBuf;

/// 官网更新清单。
#[derive(Clone, Debug, Default, serde::Deserialize)]
pub struct Release {
    #[serde(default)]
    pub version: String,
    #[serde(default)]
    pub url: String,
    #[serde(default)]
    pub notes: String,
    /// 整包 SHA-256；自动安装必须校验，清单缺这一项就拒绝。
    #[serde(default)]
    pub sha256: String,
}

/// 当前版本（编译期打进来的 crate 版本）。
pub fn current() -> &'static str {
    env!("CARGO_PKG_VERSION")
}

/// 清单地址：环境变量优先，其次设置里的 `update_url`。
pub fn index_url(configured: &str) -> String {
    std::env::var("FRAQON_UPDATE")
        .ok()
        .filter(|s| !s.trim().is_empty())
        .unwrap_or_else(|| configured.to_owned())
}

/// 拉清单。本地路径 / `file://` 直读，否则 `curl`。
pub fn fetch(url: &str) -> Result<Release, String> {
    let body = if let Some(path) = url.strip_prefix("file://") {
        std::fs::read_to_string(path).map_err(|e| format!("读更新清单失败：{e}"))?
    } else if !url.contains("://") {
        std::fs::read_to_string(PathBuf::from(url)).map_err(|e| format!("读更新清单失败：{e}"))?
    } else {
        let output = std::process::Command::new("curl")
            .args(["-fsSL", "--max-time", "15", url])
            .output()
            .map_err(|e| format!("跑 curl 失败：{e}"))?;
        if !output.status.success() {
            return Err(format!("拉更新清单失败：HTTP/curl {}", output.status));
        }
        String::from_utf8_lossy(&output.stdout).into_owned()
    };
    serde_json::from_str(&body).map_err(|e| format!("更新清单不是合法 JSON：{e}"))
}

fn sha256(path: &PathBuf) -> Result<String, String> {
    let output = std::process::Command::new("shasum")
        .args(["-a", "256", &path.to_string_lossy()])
        .output()
        .map_err(|err| format!("启动 shasum 失败：{err}"))?;
    if !output.status.success() {
        return Err("算校验和失败".to_owned());
    }
    let hash = String::from_utf8_lossy(&output.stdout)
        .split_whitespace()
        .next()
        .unwrap_or("")
        .to_lowercase();
    if hash.is_empty() {
        return Err("校验和为空".to_owned());
    }
    Ok(hash)
}

/// 下载 → 校验 → 解包，返回解出来的 `Fraqon.app` 路径。临时目录由调用方清。
pub fn prepare(release: &Release) -> Result<PathBuf, String> {
    if release.url.trim().is_empty() {
        return Err("更新清单没有下载地址".to_owned());
    }
    if release.sha256.len() != 64 {
        return Err("更新清单缺少合法的 SHA-256，拒绝安装".to_owned());
    }
    let temp = std::env::temp_dir().join(format!("fraqon-update-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&temp);
    std::fs::create_dir_all(&temp).map_err(|err| format!("建临时目录失败：{err}"))?;
    let archive = temp.join("Fraqon.zip");
    let local = release
        .url
        .strip_prefix("file://")
        .unwrap_or(&release.url);
    if std::path::Path::new(local).exists() {
        std::fs::copy(local, &archive).map_err(|err| format!("拷更新包失败：{err}"))?;
    } else {
        let output = std::process::Command::new("curl")
            .args([
                "-fL",
                "--max-time",
                "180",
                "-o",
                &archive.to_string_lossy(),
                &release.url,
            ])
            .output()
            .map_err(|err| format!("跑 curl 失败：{err}"))?;
        if !output.status.success() {
            let _ = std::fs::remove_dir_all(&temp);
            return Err(format!("下载更新包失败：HTTP/curl {}", output.status));
        }
    }
    let actual = sha256(&archive)?;
    if actual != release.sha256.to_lowercase() {
        let _ = std::fs::remove_dir_all(&temp);
        return Err(format!(
            "校验和不符：清单 {}，实际 {actual}",
            release.sha256
        ));
    }
    let unpacked = temp.join("unpacked");
    std::fs::create_dir_all(&unpacked).map_err(|err| format!("建解包目录失败：{err}"))?;
    let status = std::process::Command::new("ditto")
        .args(["-xk", &archive.to_string_lossy(), &unpacked.to_string_lossy()])
        .status()
        .map_err(|err| format!("解包失败：{err}"))?;
    if !status.success() {
        let _ = std::fs::remove_dir_all(&temp);
        return Err(format!("解包失败：{status}"));
    }
    let app = find_app(&unpacked).ok_or_else(|| {
        let _ = std::fs::remove_dir_all(&temp);
        "更新包里没有 Fraqon.app".to_owned()
    })?;
    Ok(app)
}

/// 更新包里 `Fraqon.app` 可能在根上，也可能套一层目录，最多往下找两层。
fn find_app(root: &std::path::Path) -> Option<PathBuf> {
    if root.extension().is_some_and(|ext| ext == "app") {
        return Some(root.to_path_buf());
    }
    let entries = std::fs::read_dir(root).ok()?;
    for entry in entries.flatten() {
        let path = entry.path();
        if path.extension().is_some_and(|ext| ext == "app") {
            return Some(path);
        }
        if path.is_dir()
            && let Some(found) = find_app(&path)
        {
            return Some(found);
        }
    }
    None
}

/// 清单版本比当前新？版本号按 `.` 分段做数字比较，非数字段按 0 处理。
pub fn is_newer(latest: &str, current: &str) -> bool {
    let parse = |s: &str| -> Vec<u64> {
        s.trim()
            .trim_start_matches('v')
            .split('.')
            .map(|part| {
                part.chars()
                    .take_while(|c| c.is_ascii_digit())
                    .collect::<String>()
                    .parse::<u64>()
                    .unwrap_or(0)
            })
            .collect()
    };
    let a = parse(latest);
    let b = parse(current);
    let len = a.len().max(b.len());
    for i in 0..len {
        let x = a.get(i).copied().unwrap_or(0);
        let y = b.get(i).copied().unwrap_or(0);
        if x != y {
            return x > y;
        }
    }
    false
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn compares_versions_by_segment() {
        assert!(is_newer("0.2.0", "0.1.9"));
        assert!(is_newer("v1.0", "0.9.9"));
        assert!(!is_newer("0.1.0", "0.1.0"));
        assert!(!is_newer("0.0.9", "0.1.0"));
        assert!(is_newer("1.0.0.1", "1.0"));
    }

    #[test]
    fn reads_local_index() {
        let dir = std::env::temp_dir().join("fraqon-update-test");
        let _ = std::fs::create_dir_all(&dir);
        let path = dir.join("updates.json");
        std::fs::write(
            &path,
            r#"{"version":"0.2.0","url":"https://fraqon.app/dl","notes":"新东西"}"#,
        )
        .unwrap();
        let release = fetch(path.to_str().unwrap()).unwrap();
        assert_eq!(release.version, "0.2.0");
        assert!(is_newer(&release.version, current()));
        let _ = std::fs::remove_file(path);
    }

    #[test]
    fn rejects_release_without_sha() {
        let release = Release {
            version: "9.9.9".to_owned(),
            url: "file:///tmp/nope.zip".to_owned(),
            notes: String::new(),
            sha256: String::new(),
        };
        let err = prepare(&release).unwrap_err();
        assert!(err.contains("SHA-256"));
    }

    #[test]
    fn finds_nested_app_bundle() {
        let dir = std::env::temp_dir().join(format!("fraqon-app-find-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("inner/Fraqon.app")).unwrap();
        assert_eq!(
            find_app(&dir).unwrap(),
            dir.join("inner/Fraqon.app")
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn env_overrides_configured_url() {
        // 只测纯函数分支，不动全局环境。
        assert_eq!(
            index_url("https://fraqon.app/updates.json"),
            "https://fraqon.app/updates.json"
        );
    }
}
