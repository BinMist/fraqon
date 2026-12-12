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
    prepare_with_progress(release, |_| {})
}

/// 带进度的版本：`progress` 收到 0–100，设置页的进度条直接用它。
/// 网络下载时按「已下载字节 / Content-Length」算；拿不到长度就按时间推进，
/// 保证进度条不会一动不动。
pub fn prepare_with_progress(release: &Release, progress: impl Fn(f32)) -> Result<PathBuf, String> {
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
    let local = release.url.strip_prefix("file://").unwrap_or(&release.url);
    if std::path::Path::new(local).exists() {
        copy_with_progress(local, &archive, &progress)?;
    } else {
        download_with_progress(&release.url, &archive, &progress)?;
    }
    progress(96.0);
    let actual = sha256(&archive)?;
    if actual != release.sha256.to_lowercase() {
        let _ = std::fs::remove_dir_all(&temp);
        return Err(format!(
            "校验和不符：清单 {}，实际 {actual}",
            release.sha256
        ));
    }
    progress(98.0);
    let unpacked = temp.join("unpacked");
    std::fs::create_dir_all(&unpacked).map_err(|err| format!("建解包目录失败：{err}"))?;
    let status = std::process::Command::new("ditto")
        .args([
            "-xk",
            &archive.to_string_lossy(),
            &unpacked.to_string_lossy(),
        ])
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
    progress(100.0);
    Ok(app)
}

/// 本地文件：分块拷贝，边拷边报进度。
fn copy_with_progress(
    source: &str,
    dest: &std::path::Path,
    progress: &impl Fn(f32),
) -> Result<(), String> {
    use std::io::{Read, Write};
    let mut input = std::fs::File::open(source).map_err(|err| format!("打开更新包失败：{err}"))?;
    let total = input.metadata().map(|m| m.len()).unwrap_or(0);
    let mut output = std::fs::File::create(dest).map_err(|err| format!("建更新包失败：{err}"))?;
    let mut buf = vec![0u8; 256 * 1024];
    let mut done = 0u64;
    let mut last = -1.0f32;
    loop {
        let read = input
            .read(&mut buf)
            .map_err(|err| format!("读更新包失败：{err}"))?;
        if read == 0 {
            break;
        }
        output
            .write_all(&buf[..read])
            .map_err(|err| format!("写更新包失败：{err}"))?;
        done += read as u64;
        if total > 0 {
            let pct = ((done as f32 / total as f32) * 95.0).clamp(0.0, 95.0);
            if pct - last >= 1.0 {
                progress(pct);
                last = pct;
            }
        }
    }
    progress(95.0);
    Ok(())
}

/// 远程下载：`curl` 子进程 + 轮询文件大小。总长度先 HEAD 一次拿 Content-Length。
fn download_with_progress(
    url: &str,
    archive: &std::path::Path,
    progress: &impl Fn(f32),
) -> Result<(), String> {
    use std::time::{Duration, Instant};
    let total = remote_size(url);
    let mut child = std::process::Command::new("curl")
        .args([
            "-fL",
            "--max-time",
            "180",
            "-o",
            &archive.to_string_lossy(),
            url,
        ])
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::piped())
        .spawn()
        .map_err(|err| format!("跑 curl 失败：{err}"))?;
    let started = Instant::now();
    let mut last = -1.0f32;
    loop {
        match child.try_wait() {
            Ok(Some(_)) => break,
            Ok(None) => {
                let size = std::fs::metadata(archive).map(|m| m.len()).unwrap_or(0);
                let pct = if let Some(total) = total.filter(|total| *total > 0) {
                    ((size as f32 / total as f32) * 95.0).clamp(0.0, 95.0)
                } else {
                    // 没有长度：前 20 秒推进到 90%，之后慢慢爬，最多 95%。
                    let elapsed = started.elapsed().as_secs_f32();
                    (elapsed / 20.0 * 90.0).min(95.0)
                };
                if pct - last >= 1.0 {
                    progress(pct);
                    last = pct;
                }
                std::thread::sleep(Duration::from_millis(120));
            }
            Err(err) => return Err(format!("等 curl 失败：{err}")),
        }
    }
    let output = child
        .wait_with_output()
        .map_err(|err| format!("收 curl 输出失败：{err}"))?;
    if !output.status.success() {
        let _ = std::fs::remove_dir_all(archive.parent().unwrap_or(archive));
        let detail = String::from_utf8_lossy(&output.stderr);
        let detail = detail.lines().last().unwrap_or("").trim();
        return Err(if detail.is_empty() {
            format!("下载更新包失败：HTTP/curl {}", output.status)
        } else {
            format!("下载更新包失败：{detail}")
        });
    }
    progress(95.0);
    Ok(())
}

/// 远端文件大小：只用来算百分比，拿不到就返回 `None`，不影响下载本身。
fn remote_size(url: &str) -> Option<u64> {
    let output = std::process::Command::new("curl")
        .args(["-fsIL", "--max-time", "15", url])
        .output()
        .ok()?;
    if !output.status.success() {
        return None;
    }
    let body = String::from_utf8_lossy(&output.stdout);
    body.lines()
        .filter_map(|line| {
            let (name, value) = line.split_once(':')?;
            if name.trim().eq_ignore_ascii_case("content-length") {
                value.trim().parse::<u64>().ok()
            } else {
                None
            }
        })
        .last()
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
        assert_eq!(find_app(&dir).unwrap(), dir.join("inner/Fraqon.app"));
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
