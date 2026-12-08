//! 剪贴板历史：定时轮询 `NSPasteboard` 的 `changeCount`，把新复制的文字 / 图片
//! 收进一份列表，落盘到 `~/Library/Application Support/Fraqon/clipboard/`。
//!
//! 为什么轮询而不是监听：macOS 没有公开的剪贴板变更通知，`changeCount` 是唯一
//! 稳定的信号；0.8 秒一次的整数比较，开销可以忽略。
//!
//! 图片不转码：谁放进剪贴板的是 PNG 或 TIFF，就原样存下来、原样写回去，
//! 少一道解码，也不会因为转码掉画质。

use std::path::PathBuf;

use serde::{Deserialize, Serialize};

/// 最多留多少条。再长翻起来就没人看了，图片还占地方。
pub(crate) const LIMIT: usize = 60;
/// 单张图的最大体积：超过 20 MB 的多半是 PDF 预览或超大截图，不记。
const MAX_IMAGE: usize = 20 * 1024 * 1024;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub(crate) enum Kind {
    Text,
    Image,
}

#[derive(Clone, Debug)]
pub(crate) struct Entry {
    pub(crate) kind: Kind,
    /// 文字内容；图片为空。
    pub(crate) text: String,
    /// 图片字节（PNG / TIFF 原样）。
    pub(crate) bytes: Vec<u8>,
    /// 字节是 PNG（否则按 TIFF 写回）。
    pub(crate) png: bool,
    /// Unix 秒。
    pub(crate) at: i64,
    /// 图片缩略图（最多 128px），只用于列表显示；没有就退回文字徽章。
    pub(crate) thumb: Option<skia_safe::Image>,
}

/// 把图片字节解成一张不超过 `MAX_THUMB` 的缩略图。
fn thumbnail(bytes: &[u8]) -> Option<skia_safe::Image> {
    const MAX_THUMB: f32 = 128.0;
    let image = skia_safe::Image::from_encoded(skia_safe::Data::new_copy(bytes))?;
    let (w, h) = (image.width() as f32, image.height() as f32);
    if w <= 0.0 || h <= 0.0 {
        return None;
    }
    let scale = (MAX_THUMB / w).min(MAX_THUMB / h).min(1.0);
    let tw = (w * scale).round().max(1.0);
    let th = (h * scale).round().max(1.0);
    let mut surface = skia_safe::surfaces::raster_n32_premul((tw as i32, th as i32))?;
    surface.canvas().draw_image_rect(
        &image,
        None,
        skia_safe::Rect::from_wh(tw, th),
        &skia_safe::Paint::default(),
    );
    Some(surface.image_snapshot())
}

impl Entry {
    /// 列表里那一行显示的预览。文字压成单行，太长截断。
    pub(crate) fn preview(&self) -> String {
        match self.kind {
            Kind::Image => {
                let kb = self.bytes.len() / 1024;
                if kb >= 1024 {
                    format!("图片 · {:.1} MB", kb as f64 / 1024.0)
                } else {
                    format!("图片 · {kb} KB")
                }
            }
            Kind::Text => {
                let one_line: String = self
                    .text
                    .split_whitespace()
                    .collect::<Vec<_>>()
                    .join(" ");
                if one_line.chars().count() > 90 {
                    format!("{}…", one_line.chars().take(90).collect::<String>())
                } else {
                    one_line
                }
            }
        }
    }
}

#[derive(Serialize, Deserialize)]
struct Saved {
    kind: Kind,
    #[serde(default)]
    text: String,
    /// 图片文件名（在 `clipboard/` 下）。
    #[serde(default)]
    file: String,
    #[serde(default)]
    png: bool,
    at: i64,
}

pub(crate) struct History {
    pub(crate) entries: Vec<Entry>,
    dir: PathBuf,
    json: PathBuf,
    last_change: isize,
}

impl History {
    pub(crate) fn load() -> Self {
        let dir = history_dir();
        let json = dir.join("clipboard.json");
        let mut history = Self {
            entries: Vec::new(),
            dir,
            json,
            last_change: change_count(),
        };
        let Ok(text) = std::fs::read_to_string(&history.json) else {
            return history;
        };
        let Ok(saved) = serde_json::from_str::<Vec<Saved>>(&text) else {
            tracing::warn!("剪贴板历史读不出来，从空开始");
            return history;
        };
        for item in saved {
            let bytes = if item.kind == Kind::Image && !item.file.is_empty() {
                std::fs::read(history.dir.join(&item.file)).unwrap_or_default()
            } else {
                Vec::new()
            };
            let thumb = if item.kind == Kind::Image && !bytes.is_empty() {
                thumbnail(&bytes)
            } else {
                None
            };
            history.entries.push(Entry {
                kind: item.kind,
                text: item.text,
                thumb,
                bytes,
                png: item.png,
                at: item.at,
            });
        }
        tracing::info!("剪贴板历史：{} 条", history.entries.len());
        history
    }

    /// 轮询一次。返回新记下的那条（没有变化就是 `None`）。
    pub(crate) fn poll(&mut self) -> Option<usize> {
        let count = change_count();
        if count == self.last_change {
            return None;
        }
        self.last_change = count;
        let entry = read_clipboard()?;
        // 同内容已经在列表里：提到最前、刷新时间，不堆重复。
        if let Some(index) = self
            .entries
            .iter()
            .position(|old| old.kind == entry.kind && old.text == entry.text && old.bytes == entry.bytes)
        {
            let mut old = self.entries.remove(index);
            old.at = entry.at;
            self.entries.insert(0, old);
            self.save();
            return Some(0);
        }
        self.entries.insert(0, entry);
        while self.entries.len() > LIMIT {
            if let Some(dropped) = self.entries.pop() {
                self.remove_file_of(&dropped);
            }
        }
        self.save();
        Some(0)
    }

    pub(crate) fn clear(&mut self) {
        let entries = std::mem::take(&mut self.entries);
        for entry in &entries {
            self.remove_file_of(entry);
        }
        self.save();
    }

    pub(crate) fn remove(&mut self, index: usize) {
        if index < self.entries.len() {
            let entry = self.entries.remove(index);
            self.remove_file_of(&entry);
            self.save();
        }
    }

    /// 把第 `index` 条写回系统剪贴板。写完把 changeCount 记下来，
    /// 免得下一轮轮询把「自己刚写进去的」又记一条。
    pub(crate) fn copy_back(&mut self, index: usize) -> Result<(), String> {
        let Some(entry) = self.entries.get(index) else {
            return Err("没有这一条".into());
        };
        match entry.kind {
            Kind::Text => crate::output::write_text(&entry.text)?,
            Kind::Image => crate::output::write_image(&entry.bytes, entry.png)?,
        }
        self.last_change = change_count();
        Ok(())
    }

    fn file_of(&self, entry: &Entry) -> Option<PathBuf> {
        if entry.kind != Kind::Image || entry.bytes.is_empty() {
            return None;
        }
        let ext = if entry.png { "png" } else { "tiff" };
        Some(self.dir.join(format!("clip-{}.{ext}", entry.at)))
    }

    fn remove_file_of(&self, entry: &Entry) {
        if let Some(path) = self.file_of(entry) {
            let _ = std::fs::remove_file(path);
        }
    }

    fn save(&self) {
        if let Err(err) = std::fs::create_dir_all(&self.dir) {
            tracing::warn!("建剪贴板目录失败：{err}");
            return;
        }
        let mut saved = Vec::with_capacity(self.entries.len());
        for entry in &self.entries {
            let mut file = String::new();
            if let Some(path) = self.file_of(entry)
                && std::fs::write(&path, &entry.bytes).is_ok() {
                    file = path
                        .file_name()
                        .map(|n| n.to_string_lossy().into_owned())
                        .unwrap_or_default();
                }
            saved.push(Saved {
                kind: entry.kind,
                text: entry.text.clone(),
                file,
                png: entry.png,
                at: entry.at,
            });
        }
        match serde_json::to_string_pretty(&saved) {
            Ok(text) => {
                let tmp = self.json.with_extension("json.tmp");
                if std::fs::write(&tmp, text).is_ok() {
                    let _ = std::fs::rename(&tmp, &self.json);
                }
            }
            Err(err) => tracing::warn!("剪贴板历史序列化失败：{err}"),
        }
    }
}

fn history_dir() -> PathBuf {
    let home = std::env::var("HOME").unwrap_or_default();
    PathBuf::from(home)
        .join("Library")
        .join("Application Support")
        .join("Fraqon")
        .join("clipboard")
}

fn change_count() -> isize {
    use objc2_app_kit::NSPasteboard;
    // SAFETY: 主线程调用；`generalPasteboard` 是进程级单例。
    NSPasteboard::generalPasteboard().changeCount()
}

/// 读当前剪贴板。图片优先：截图工具通常只放图片，文本型复制不该把图片漏掉。
fn read_clipboard() -> Option<Entry> {
    use objc2_app_kit::{NSPasteboard, NSPasteboardTypePNG, NSPasteboardTypeString, NSPasteboardTypeTIFF};

    // SAFETY: 主线程调用；`NSData` 在本轮内拷成 Vec。
    let (image, png) = unsafe {
        let pasteboard = NSPasteboard::generalPasteboard();
        let mut image = None;
        let mut png = true;
        for ty in [NSPasteboardTypePNG, NSPasteboardTypeTIFF] {
            if let Some(data) = pasteboard.dataForType(ty) {
                if data.length() <= MAX_IMAGE {
                    image = Some(data.to_vec());
                    png = ty == NSPasteboardTypePNG;
                }
                break;
            }
        }
        (image, png)
    };
    if let Some(bytes) = image
        && !bytes.is_empty() {
            let thumb = thumbnail(&bytes);
            return Some(Entry {
                kind: Kind::Image,
                text: String::new(),
                thumb,
                bytes,
                png,
                at: now(),
            });
        }
    let text = unsafe {
        let pasteboard = NSPasteboard::generalPasteboard();
        pasteboard
            .dataForType(NSPasteboardTypeString)
            .map(|data| String::from_utf8_lossy(&data.to_vec()).into_owned())
    }?;
    let trimmed = text.trim();
    if trimmed.is_empty() {
        return None;
    }
    Some(Entry {
        kind: Kind::Text,
        // 太长的文本（整篇代码 / 日志）只留前 8000 字符，落盘和列表都不至于失控。
        text: text.chars().take(8000).collect(),
        thumb: None,
        bytes: Vec::new(),
        png: false,
        at: now(),
    })
}

fn now() -> i64 {
    chrono::Local::now().timestamp()
}

/// 相对时间：刚刚 / N 分钟前 / N 小时前 / 昨天 / MM-DD。
pub(crate) fn when(at: i64) -> String {
    let now = chrono::Local::now().timestamp();
    let diff = (now - at).max(0);
    match diff {
        0..=59 => "刚刚".into(),
        60..=3599 => format!("{} 分钟前", diff / 60),
        3600..=86399 => format!("{} 小时前", diff / 3600),
        86400..=172_799 => "昨天".into(),
        _ => chrono::TimeZone::timestamp_opt(&chrono::Local, at, 0)
            .single()
            .map(|t| t.format("%m-%d").to_string())
            .unwrap_or_default(),
    }
}
