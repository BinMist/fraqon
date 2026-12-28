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
    Link,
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
    /// 这条内容的来源应用（记不到就是 None）。
    pub(crate) source: Option<Source>,
}

/// 复制动作发生时在前台的那个应用。
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Source {
    pub(crate) bundle: String,
    pub(crate) name: String,
}

/// 把图片字节解成一张不超过 `MAX_THUMB` 的缩略图。
fn thumbnail(bytes: &[u8]) -> Option<skia_safe::Image> {
    const MAX_THUMB: f32 = 128.0;
    preview_image(bytes, MAX_THUMB)
}

/// 按最长边缩到 `max` 像素的预览图。晾衣绳要高清，给的是 2× 卡片尺寸。
pub(crate) fn preview_image(bytes: &[u8], max: f32) -> Option<skia_safe::Image> {
    let image = skia_safe::Image::from_encoded(skia_safe::Data::new_copy(bytes))?;
    let (w, h) = (image.width() as f32, image.height() as f32);
    if w <= 0.0 || h <= 0.0 {
        return None;
    }
    let scale = (max / w).min(max / h).min(1.0);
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
                fraqon_i18n::image_size(kb)
            }
            Kind::Link => {
                // 链接行去掉协议头，只留辨认用的主体（域名 + 路径）。
                let body = self
                    .text
                    .trim()
                    .trim_start_matches("https://")
                    .trim_start_matches("http://");
                let one_line: String = body.split_whitespace().collect::<Vec<_>>().join(" ");
                if one_line.chars().count() > 80 {
                    format!("{}…", one_line.chars().take(80).collect::<String>())
                } else {
                    one_line
                }
            }
            Kind::Text => {
                let one_line: String = self.text.split_whitespace().collect::<Vec<_>>().join(" ");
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
    /// 来源应用的 bundle id 与显示名；旧的记录没有这两项。
    #[serde(default)]
    bundle: String,
    #[serde(default)]
    app: String,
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
                source: if item.bundle.is_empty() {
                    None
                } else {
                    Some(Source {
                        bundle: item.bundle,
                        name: item.app,
                    })
                },
            });
        }
        history.sweep_orphans();
        tracing::info!("剪贴板历史：{} 条", history.entries.len());
        history
    }

    /// 删掉目录里没有记录引用的 `clip-*` 文件。
    ///
    /// 历史里只有 60 条，但目录可能因为旧版本的「改时间戳不删旧文件」攒下成百上千个
    /// 孤儿文件（实测 192 个里 182 个是孤儿、合计 290 MB）。启动时扫一遍，自愈。
    fn sweep_orphans(&self) {
        let Ok(read) = std::fs::read_dir(&self.dir) else {
            return;
        };
        let live: std::collections::HashSet<String> = self
            .entries
            .iter()
            .filter_map(|entry| self.file_of(entry))
            .filter_map(|path| path.file_name().map(|n| n.to_string_lossy().into_owned()))
            .collect();
        let mut removed = 0usize;
        for item in read.flatten() {
            let name = item.file_name().to_string_lossy().into_owned();
            if !name.starts_with("clip-") || live.contains(&name) {
                continue;
            }
            if std::fs::remove_file(item.path()).is_ok() {
                removed += 1;
            }
        }
        if removed > 0 {
            tracing::info!("剪贴板目录：清掉 {removed} 个没被引用的旧文件");
        }
    }

    /// 轮询一次。返回新记下的那条（没有变化就是 `None`）。
    ///
    /// 被排除的应用、以及关掉的类型（文字/图片）在这里直接丢掉，
    /// 连列表都不进，等同于「从没看见」。
    pub(crate) fn poll(&mut self, settings: &fraqon_config::Settings) -> Option<usize> {
        let count = change_count();
        if count == self.last_change {
            return None;
        }
        self.last_change = count;
        let mut entry = read_clipboard()?;
        if !settings.clip_text && entry.kind != Kind::Image {
            return None;
        }
        if !settings.clip_image && entry.kind == Kind::Image {
            return None;
        }
        let source = frontmost_app();
        if let Some(src) = &source
            && settings
                .clip_exclude
                .iter()
                .any(|excluded| excluded.bundle == src.bundle)
        {
            tracing::debug!("剪贴板：{} 在排除名单里，跳过", src.name);
            return None;
        }
        entry.source = source;
        // 同内容已经在列表里：提到最前、刷新时间，不堆重复。
        if let Some(index) = self.entries.iter().position(|old| {
            old.kind == entry.kind && old.text == entry.text && old.bytes == entry.bytes
        }) {
            let mut old = self.entries.remove(index);
            old.at = entry.at;
            if entry.source.is_some() {
                old.source = entry.source;
            }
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
        self.prune(settings.clip_keep_hours);
        self.save();
        Some(0)
    }

    /// 丢掉超过 `hours` 小时的记录，连同图片文件一起清掉。
    /// 返回真正删掉的条数。`hours` 为 0 表示不按时间清理。
    pub(crate) fn prune(&mut self, hours: u32) -> usize {
        if hours == 0 {
            return 0;
        }
        let cutoff = now() - hours as i64 * 3600;
        let mut kept = Vec::with_capacity(self.entries.len());
        let mut dropped = Vec::new();
        for entry in std::mem::take(&mut self.entries) {
            if entry.at >= cutoff {
                kept.push(entry);
            } else {
                dropped.push(entry);
            }
        }
        self.entries = kept;
        for entry in &dropped {
            self.remove_file_of(entry);
        }
        if !dropped.is_empty() {
            tracing::info!("剪贴板：清理 {} 条超过 {} 小时的记录", dropped.len(), hours);
            self.save();
        }
        dropped.len()
    }

    /// 把磁盘上的一张图收进历史（系统截图目录的自动收录用它）。
    // `encode_to_data` 的新版要 GPU context；这里的图永远是 CPU 解码出来的，
    // 传 None context 反而更直白，压制这条迁移提示。
    #[allow(deprecated)]
    /// 返回 `true` 表示真的加了一条；重复、过大、解不开的都算没加。
    pub(crate) fn import_image(
        &mut self,
        path: &std::path::Path,
        label: String,
        keep_hours: u32,
    ) -> bool {
        let Ok(bytes) = std::fs::read(path) else {
            return false;
        };
        if bytes.is_empty() || bytes.len() > MAX_IMAGE {
            return false;
        }
        let ext = path
            .extension()
            .and_then(|e| e.to_str())
            .unwrap_or("")
            .to_ascii_lowercase();
        let (bytes, png) = match ext.as_str() {
            "png" => (bytes, true),
            "tif" | "tiff" => (bytes, false),
            // 其它格式（jpg / heic）统一转成 PNG，写回剪贴板时才不会认错类型。
            _ => {
                let Some(image) = skia_safe::Image::from_encoded(skia_safe::Data::new_copy(&bytes))
                else {
                    return false;
                };
                let Some(data) = image.encode_to_data(skia_safe::EncodedImageFormat::PNG) else {
                    return false;
                };
                (data.as_bytes().to_vec(), true)
            }
        };
        // 同一张图（内容一致）已经在列表里就只提到最前。
        //
        // 提到最前会改 `at`，而落盘文件名是按 `at` 拼的 —— 不先把旧文件删掉，
        // 每重复复制一次同一张图就在剪贴板目录里留一个孤儿文件（实测攒到 180 多个、290 MB）。
        if let Some(index) = self
            .entries
            .iter()
            .position(|old| old.kind == Kind::Image && old.bytes == bytes)
        {
            let mut old = self.entries.remove(index);
            let stale = self.file_of(&old);
            old.at = now();
            self.entries.insert(0, old);
            self.save();
            if let Some(stale) = stale {
                let _ = std::fs::remove_file(stale);
            }
            return true;
        }
        let thumb = thumbnail(&bytes);
        self.entries.insert(
            0,
            Entry {
                kind: Kind::Image,
                text: label,
                thumb,
                bytes,
                png,
                at: now(),
                source: None,
            },
        );
        while self.entries.len() > LIMIT {
            if let Some(dropped) = self.entries.pop() {
                self.remove_file_of(&dropped);
            }
        }
        self.prune(keep_hours);
        self.save();
        true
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
            Kind::Text | Kind::Link => crate::output::write_text(&entry.text)?,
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
                && std::fs::write(&path, &entry.bytes).is_ok()
            {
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
                bundle: entry
                    .source
                    .as_ref()
                    .map(|s| s.bundle.clone())
                    .unwrap_or_default(),
                app: entry
                    .source
                    .as_ref()
                    .map(|s| s.name.clone())
                    .unwrap_or_default(),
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

/// 现在前台是哪个应用。剪贴板轮询在主线程上跑，直接问 NSWorkspace。
fn frontmost_app() -> Option<Source> {
    use objc2_app_kit::NSWorkspace;
    let workspace = NSWorkspace::sharedWorkspace();
    let app = workspace.frontmostApplication()?;
    let bundle = app.bundleIdentifier()?.to_string();
    // Fraqon 自己写回剪贴板的内容不记来源，免得把自己也列进排除名单。
    if bundle == "app.fraqon.dev" {
        return None;
    }
    let name = app
        .localizedName()
        .map(|name| name.to_string())
        .unwrap_or_else(|| bundle.clone());
    Some(Source { bundle, name })
}

fn change_count() -> isize {
    use objc2_app_kit::NSPasteboard;
    // SAFETY: 主线程调用；`generalPasteboard` 是进程级单例。
    NSPasteboard::generalPasteboard().changeCount()
}

/// 读当前剪贴板。图片优先：截图工具通常只放图片，文本型复制不该把图片漏掉。
fn read_clipboard() -> Option<Entry> {
    use objc2_app_kit::{
        NSPasteboard, NSPasteboardTypePNG, NSPasteboardTypeString, NSPasteboardTypeTIFF,
    };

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
        && !bytes.is_empty()
    {
        let thumb = thumbnail(&bytes);
        return Some(Entry {
            kind: Kind::Image,
            text: String::new(),
            thumb,
            bytes,
            png,
            at: now(),
            source: None,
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
        kind: if is_link(trimmed) {
            Kind::Link
        } else {
            Kind::Text
        },
        // 太长的文本（整篇代码 / 日志）只留前 8000 字符，落盘和列表都不至于失控。
        text: text.chars().take(8000).collect(),
        thumb: None,
        bytes: Vec::new(),
        png: false,
        at: now(),
        source: None,
    })
}

/// 一眼能认出的网址：scheme + 一个带点的域名，或者 `mailto:`。
/// 只做粗筛——误判成链接也只是换了个图标，文字照样能复制。
fn is_link(text: &str) -> bool {
    if text.chars().any(char::is_whitespace) || text.len() > 2048 {
        return false;
    }
    let rest = if let Some(rest) = text.strip_prefix("https://") {
        rest
    } else if let Some(rest) = text.strip_prefix("http://") {
        rest
    } else {
        return text.starts_with("mailto:");
    };
    let host = rest.split(['/', '?', '#']).next().unwrap_or("");
    host.contains('.') && !host.starts_with('.')
}

fn now() -> i64 {
    chrono::Local::now().timestamp()
}

/// 相对时间：刚刚 / N 分钟前 / N 小时前 / 昨天 / MM-DD。
pub(crate) fn when(at: i64) -> String {
    let now = chrono::Local::now().timestamp();
    let diff = (now - at).max(0);
    match diff {
        0..=59 => fraqon_i18n::t(fraqon_i18n::Key::ClipJustNow).into(),
        60..=3599 => fraqon_i18n::minutes_ago(diff / 60),
        3600..=86399 => fraqon_i18n::hours_ago(diff / 3600),
        86400..=172_799 => fraqon_i18n::t(fraqon_i18n::Key::ClipYesterday).into(),
        _ => chrono::TimeZone::timestamp_opt(&chrono::Local, at, 0)
            .single()
            .map(|t| t.format("%m-%d").to_string())
            .unwrap_or_default(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn prune_drops_only_expired_entries() {
        let dir = std::env::temp_dir().join(format!("fraqon-prune-{}", now()));
        let json = dir.join("clipboard.json");
        let entry = |text: &str, at: i64| Entry {
            kind: Kind::Text,
            text: text.into(),
            bytes: Vec::new(),
            png: false,
            at,
            thumb: None,
            source: None,
        };
        let mut history = History {
            entries: vec![
                entry("fresh", now() - 60),
                entry("edge", now() - 8 * 3600 + 5),
                entry("old", now() - 8 * 3600 - 5),
            ],
            dir,
            json,
            last_change: 0,
        };
        assert_eq!(history.prune(8), 1);
        assert_eq!(
            history
                .entries
                .iter()
                .map(|e| e.text.as_str())
                .collect::<Vec<_>>(),
            ["fresh", "edge"]
        );
    }
}
