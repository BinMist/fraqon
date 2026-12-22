//! OCR 全文索引：`~/Library/Application Support/Fraqon/search.json`。
//!
//! 只存「识别出来的文字 + 时间」，图本身不进来——真要那张图，剪贴板历史里还有。
//! 数据量在几千条以内，线性扫一遍比引一个倒排索引省事，也够快。

use std::path::PathBuf;

use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, Serialize, Deserialize)]
pub(crate) struct Entry {
    pub(crate) id: u64,
    pub(crate) text: String,
    /// Unix 秒。
    pub(crate) at: i64,
}

/// 索引最多留这么多条，再老的就丢掉，免得文件无限长。
const KEEP: usize = 3000;

pub(crate) fn path() -> PathBuf {
    let home = std::env::var("HOME").unwrap_or_else(|_| ".".into());
    PathBuf::from(home)
        .join("Library")
        .join("Application Support")
        .join("Fraqon")
        .join("search.json")
}

pub(crate) fn load() -> Vec<Entry> {
    let Ok(text) = std::fs::read_to_string(path()) else {
        return Vec::new();
    };
    serde_json::from_str(&text).unwrap_or_default()
}

pub(crate) fn save(list: &[Entry]) {
    let path = path();
    if let Some(dir) = path.parent() {
        let _ = std::fs::create_dir_all(dir);
    }
    if let Ok(text) = serde_json::to_string_pretty(list) {
        if let Err(err) = std::fs::write(&path, text) {
            tracing::warn!("搜索索引写盘失败：{err}");
        }
    }
}

/// 记一条新识别出来的文字（空串不算）。
pub(crate) fn add(list: &mut Vec<Entry>, text: &str) {
    let body = text.trim();
    if body.is_empty() {
        return;
    }
    let at = chrono::Local::now().timestamp();
    let id = (at as u64) * 1000 + list.last().map_or(0, |entry| entry.id % 1000 + 1) % 1000;
    list.push(Entry {
        id,
        text: body.to_owned(),
        at,
    });
    // 新的排前面，方便搜索窗口按「最近」取。
    list.sort_by_key(|entry| std::cmp::Reverse(entry.at));
    list.truncate(KEEP);
    save(list);
}

/// 匹配：所有词都出现才算命中（AND），命中次数多的排前面。
pub(crate) fn query<'a>(list: &'a [Entry], needle: &str) -> Vec<&'a Entry> {
    let words: Vec<String> = needle
        .to_lowercase()
        .split_whitespace()
        .map(str::to_owned)
        .collect();
    if words.is_empty() {
        return list.iter().collect();
    }
    let mut hits: Vec<(usize, &Entry)> = list
        .iter()
        .filter_map(|entry| {
            let hay = entry.text.to_lowercase();
            let mut score = 0;
            for word in &words {
                if !hay.contains(word) {
                    return None;
                }
                score += hay.matches(word.as_str()).count().min(20);
            }
            Some((score, entry))
        })
        .collect();
    hits.sort_by(|a, b| b.0.cmp(&a.0).then(b.1.at.cmp(&a.1.at)));
    hits.into_iter().map(|(_, entry)| entry).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn entry(id: u64, text: &str, at: i64) -> Entry {
        Entry {
            id,
            text: text.into(),
            at,
        }
    }

    #[test]
    fn all_words_must_match() {
        let list = vec![entry(1, "报销 发票 三月", 10), entry(2, "报销 单", 20)];
        let hits = query(&list, "报销 发票");
        assert_eq!(hits.len(), 1);
        assert_eq!(hits[0].id, 1);
    }

    #[test]
    fn empty_query_returns_everything() {
        let list = vec![entry(1, "a", 1), entry(2, "b", 2)];
        assert_eq!(query(&list, "  ").len(), 2);
    }

    #[test]
    fn frequent_matches_rank_first() {
        let list = vec![entry(1, "词 词 词 别的", 1), entry(2, "词 别的", 9)];
        let hits = query(&list, "词");
        assert_eq!(hits[0].id, 1);
    }
}
