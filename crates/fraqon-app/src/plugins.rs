//! 插件：清单扫描 + 隔离执行。
//!
//! 一个插件就是一个文件夹：`~/Library/Application Support/Fraqon/plugins/<id>/`
//! 里面放 `plugin.json` 和它自己的可执行文件。Fraqon 只读清单、起子进程，
//! 不把插件代码加载进自己的进程——插件崩了也不会带走主程序。

use std::path::{Path, PathBuf};
use std::process::Command;

use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, Serialize, Deserialize)]
pub(crate) struct Manifest {
    pub(crate) id: String,
    pub(crate) name: String,
    #[serde(default)]
    pub(crate) version: String,
    #[serde(default)]
    pub(crate) description: String,
    /// 相对插件目录的可执行文件；也可以写绝对路径。
    pub(crate) exec: String,
    #[serde(default)]
    pub(crate) commands: Vec<CommandSpec>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub(crate) struct CommandSpec {
    pub(crate) id: String,
    pub(crate) title: String,
    #[serde(default)]
    pub(crate) args: Vec<String>,
}

#[derive(Clone, Debug)]
pub(crate) struct Plugin {
    pub(crate) dir: PathBuf,
    pub(crate) manifest: Manifest,
}

pub(crate) fn dir() -> PathBuf {
    let home = std::env::var("HOME").unwrap_or_else(|_| ".".into());
    PathBuf::from(home)
        .join("Library")
        .join("Application Support")
        .join("Fraqon")
        .join("plugins")
}

/// 扫一遍插件目录。清单读不懂、id 重复、可执行文件不在的都跳过并记一条日志。
pub(crate) fn scan() -> Vec<Plugin> {
    let root = dir();
    let mut out: Vec<Plugin> = Vec::new();
    let Ok(entries) = std::fs::read_dir(&root) else {
        return out;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        if !path.is_dir() {
            continue;
        }
        let manifest_path = path.join("plugin.json");
        let Ok(text) = std::fs::read_to_string(&manifest_path) else {
            continue;
        };
        let manifest: Manifest = match serde_json::from_str(&text) {
            Ok(manifest) => manifest,
            Err(err) => {
                tracing::warn!("插件 {} 清单解析失败：{err}", path.display());
                continue;
            }
        };
        if manifest.id.trim().is_empty() || manifest.name.trim().is_empty() {
            tracing::warn!("插件 {} 缺 id / name，跳过", path.display());
            continue;
        }
        if out.iter().any(|plugin| plugin.manifest.id == manifest.id) {
            tracing::warn!("插件 id 重复：{}", manifest.id);
            continue;
        }
        let exec = if Path::new(&manifest.exec).is_absolute() {
            PathBuf::from(&manifest.exec)
        } else {
            path.join(&manifest.exec)
        };
        if !exec.exists() {
            tracing::warn!(
                "插件 {} 的可执行文件不存在：{}",
                manifest.id,
                exec.display()
            );
            continue;
        }
        out.push(Plugin {
            dir: path,
            manifest,
        });
    }
    out.sort_by(|a, b| a.manifest.name.cmp(&b.manifest.name));
    out
}

/// 按停用清单过滤：只留下启用的插件。
pub(crate) fn enabled(all: Vec<Plugin>, disabled: &[String]) -> Vec<Plugin> {
    all.into_iter()
        .filter(|plugin| !disabled.iter().any(|id| id == &plugin.manifest.id))
        .collect()
}

/// 起一个子进程跑插件的某条命令。返回 stdout（stderr 第二元）。
pub(crate) fn run(plugin: &Plugin, command_id: &str) -> Result<(String, String), String> {
    let spec = plugin
        .manifest
        .commands
        .iter()
        .find(|command| command.id == command_id)
        .ok_or_else(|| format!("插件 {} 没有命令 {command_id}", plugin.manifest.id))?;
    let exec = if Path::new(&plugin.manifest.exec).is_absolute() {
        PathBuf::from(&plugin.manifest.exec)
    } else {
        plugin.dir.join(&plugin.manifest.exec)
    };
    let mut cmd = Command::new(&exec);
    cmd.args(&spec.args)
        .current_dir(&plugin.dir)
        // 给插件一点上下文：数据目录、版本、它自己的 id。
        .env("FRAQON_PLUGIN_ID", &plugin.manifest.id)
        .env("FRAQON_PLUGIN_DIR", &plugin.dir)
        .env(
            "FRAQON_DATA_DIR",
            crate::search::path().parent().unwrap_or(Path::new(".")),
        );
    let output = cmd.output().map_err(|err| format!("启动插件失败：{err}"))?;
    let stdout = String::from_utf8_lossy(&output.stdout).trim().to_owned();
    let stderr = String::from_utf8_lossy(&output.stderr).trim().to_owned();
    if output.status.success() {
        Ok((stdout, stderr))
    } else {
        Err(if stderr.is_empty() {
            format!("插件退出码 {}", output.status)
        } else {
            stderr
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn manifest_parses_with_defaults() {
        let text = r#"{"id":"demo","name":"Demo","exec":"run.sh","commands":[{"id":"hello","title":"打招呼"}]}"#;
        let manifest: Manifest = serde_json::from_str(text).unwrap();
        assert_eq!(manifest.id, "demo");
        assert!(manifest.version.is_empty());
        assert_eq!(manifest.commands.len(), 1);
        assert!(manifest.commands[0].args.is_empty());
    }

    #[test]
    fn disabled_plugins_are_filtered_out() {
        let plugin = |id: &str| Plugin {
            dir: PathBuf::from("/tmp"),
            manifest: Manifest {
                id: id.to_owned(),
                name: id.to_owned(),
                version: String::new(),
                description: String::new(),
                exec: "run.sh".to_owned(),
                commands: Vec::new(),
            },
        };
        let all = vec![plugin("a"), plugin("b")];
        let kept = enabled(all.clone(), &["b".to_owned()]);
        assert_eq!(kept.len(), 1);
        assert_eq!(kept[0].manifest.id, "a");
        assert_eq!(enabled(all, &[]).len(), 2);
    }

    #[test]
    fn runs_a_real_script_in_isolation() {
        use std::os::unix::fs::PermissionsExt;
        let dir = std::env::temp_dir().join(format!("fq-plugin-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let script = dir.join("run.sh");
        std::fs::write(&script, "#!/bin/sh\necho hello-from-plugin\n").unwrap();
        std::fs::set_permissions(&script, std::fs::Permissions::from_mode(0o755)).unwrap();
        let manifest: Manifest = serde_json::from_str(
            r#"{"id":"t","name":"T","exec":"run.sh","commands":[{"id":"hi","title":"Hi"}]}"#,
        )
        .unwrap();
        let plugin = Plugin {
            dir: dir.clone(),
            manifest,
        };
        let (out, _) = run(&plugin, "hi").unwrap();
        assert_eq!(out, "hello-from-plugin");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn command_lookup_rejects_unknown() {
        let manifest: Manifest =
            serde_json::from_str(r#"{"id":"demo","name":"Demo","exec":"run.sh","commands":[]}"#)
                .unwrap();
        let plugin = Plugin {
            dir: PathBuf::from("/tmp"),
            manifest,
        };
        assert!(run(&plugin, "nope").is_err());
    }
}
