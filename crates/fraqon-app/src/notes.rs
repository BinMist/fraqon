//! 晾衣绳上的手写便签：存在 `~/Library/Application Support/Fraqon/notes.json`。
//!
//! 与剪贴板历史分开：历史会被挤掉、会被清空，便签是用户自己钉在绳上的东西。

use std::path::PathBuf;

use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, Serialize, Deserialize)]
pub(crate) struct Note {
    pub(crate) id: u64,
    pub(crate) text: String,
    /// Unix 秒。
    pub(crate) at: i64,
}

pub(crate) fn path() -> PathBuf {
    let home = std::env::var("HOME").unwrap_or_else(|_| ".".into());
    PathBuf::from(home)
        .join("Library")
        .join("Application Support")
        .join("Fraqon")
        .join("notes.json")
}

pub(crate) fn load() -> Vec<Note> {
    let Ok(text) = std::fs::read_to_string(path()) else {
        return Vec::new();
    };
    serde_json::from_str(&text).unwrap_or_default()
}

pub(crate) fn save(list: &[Note]) {
    let path = path();
    if let Some(dir) = path.parent() {
        let _ = std::fs::create_dir_all(dir);
    }
    if let Ok(text) = serde_json::to_string_pretty(list) {
        if let Err(err) = std::fs::write(&path, text) {
            tracing::warn!("便签写盘失败：{err}");
        }
    }
}
