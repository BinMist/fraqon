//! OCR 文本的轻量后处理：拼行、标点整理，以及和二维码内容的拆分。
//!
//! 这一步不碰语言模型：只按字符类别做确定性清理，速度快、可单测，
//! 也不会把用户原文改得面目全非。

/// 二维码在 OCR helper 输出里的行首标记。
pub const QR_PREFIX: &str = "QRCODE\t";

/// 把 helper 的原始输出拆成「普通文字」和「二维码内容」。
/// helper 没开二维码时不会出现标记行，两个返回值里第二个为空。
pub fn split_qr_output(raw: &str) -> (String, Vec<String>) {
    let mut text = String::new();
    let mut qr = Vec::new();
    for line in raw.lines() {
        if let Some(payload) = line.strip_prefix(QR_PREFIX) {
            let payload = payload.trim();
            if !payload.is_empty() && !qr.iter().any(|seen| seen == payload) {
                qr.push(payload.to_owned());
            }
        } else {
            if !text.is_empty() {
                text.push('\n');
            }
            text.push_str(line);
        }
    }
    (text, qr)
}

/// OCR 结果的收尾：按开关拼行、整理标点。
pub fn finish_ocr(text: &str, join_lines: bool, tidy_punct: bool) -> String {
    let mut out = if join_lines {
        join_ocr_lines(text)
    } else {
        text.lines()
            .map(str::trim_end)
            .collect::<Vec<_>>()
            .join("\n")
    };
    if tidy_punct {
        out = tidy_ocr_punct(&out);
    }
    out.trim().to_owned()
}

/// 把 Vision 一行一条的结果拼回自然段：
/// - 中文边界直接相连；
/// - 英文单词之间补一个空格；
/// - `exam-\nple` 这种断词把连字符吞掉。
fn join_ocr_lines(text: &str) -> String {
    let mut out = String::new();
    for raw in text.lines() {
        let line = raw.trim();
        if line.is_empty() {
            continue;
        }
        if out.is_empty() {
            out.push_str(line);
            continue;
        }
        if out.ends_with('-')
            && line.chars().next().is_some_and(|c| c.is_ascii_lowercase())
            && out
                .chars()
                .rev()
                .nth(1)
                .is_some_and(|c| c.is_ascii_alphanumeric())
        {
            out.pop();
            out.push_str(line);
            continue;
        }
        let prev = out.chars().next_back().unwrap_or(' ');
        let next = line.chars().next().unwrap_or(' ');
        if needs_space(prev, next) {
            out.push(' ');
        }
        out.push_str(line);
    }
    out
}

fn needs_space(prev: char, next: char) -> bool {
    if prev.is_whitespace() || next.is_whitespace() {
        return false;
    }
    // 中文、日文、韩文和全角标点之间不塞空格。
    if is_wide(prev) || is_wide(next) {
        return false;
    }
    if is_punct(next) || is_punct(prev) {
        return false;
    }
    true
}

fn is_wide(c: char) -> bool {
    matches!(
        c as u32,
        0x2E80..=0x9FFF | 0xAC00..=0xD7AF | 0xF900..=0xFAFF | 0xFF00..=0xFFEF
    )
}

fn is_cjk(c: char) -> bool {
    matches!(c as u32, 0x3400..=0x4DBF | 0x4E00..=0x9FFF | 0xF900..=0xFAFF)
}

fn is_punct(c: char) -> bool {
    matches!(
        c,
        ',' | '.' | '!' | '?' | ':' | ';' | '、' | '，' | '。' | '！' | '？' | '：' | '；'
    )
}

fn tidy_ocr_punct(text: &str) -> String {
    let mut chars: Vec<char> = text.chars().collect();

    // 全角/半角标点先按中文语境归一，再把标点前的空格清掉。
    for i in 0..chars.len() {
        let c = chars[i];
        // 标点前后可能先有空格：按最近的非空白字符判断语言环境。
        let prev = chars[..i]
            .iter()
            .rev()
            .find(|c| !c.is_whitespace())
            .copied();
        let next = chars[i + 1..].iter().find(|c| !c.is_whitespace()).copied();
        let near_cjk = prev.is_some_and(is_cjk) || next.is_some_and(is_cjk);
        if near_cjk {
            chars[i] = match c {
                ',' => '，',
                '.' if !next.is_some_and(|n| n.is_ascii_digit()) => '。',
                '!' => '！',
                '?' => '？',
                ':' => '：',
                ';' => '；',
                '(' => '（',
                ')' => '）',
                _ => c,
            };
        }
    }

    // 连续三个点统一成中文省略号，连续 `--` 统一成破折号。
    let mut normalized = String::with_capacity(chars.len());
    let mut i = 0;
    while i < chars.len() {
        if chars[i] == '.' && chars.get(i + 1) == Some(&'.') && chars.get(i + 2) == Some(&'.') {
            while chars.get(i) == Some(&'.') {
                i += 1;
            }
            normalized.push('…');
            normalized.push('…');
            continue;
        }
        if chars[i] == '-' && chars.get(i + 1) == Some(&'-') {
            while chars.get(i) == Some(&'-') {
                i += 1;
            }
            normalized.push('—');
            normalized.push('—');
            continue;
        }
        normalized.push(chars[i]);
        i += 1;
    }

    let mut out = String::with_capacity(normalized.len());
    let mut pending_space = false;
    for c in normalized.chars() {
        if c == ' ' || c == '\t' {
            if !pending_space {
                pending_space = true;
            }
            continue;
        }
        if pending_space {
            let prev = out.chars().next_back();
            let tight = prev.is_some_and(|p| {
                (is_wide(p) && (is_wide(c) || is_punct(c)))
                    || is_punct(p)
                    || matches!(p, '(' | '（' | '[' | '【')
            }) || matches!(
                c,
                ')' | '）'
                    | ']'
                    | '】'
                    | ','
                    | '.'
                    | '!'
                    | '?'
                    | ':'
                    | ';'
                    | '、'
                    | '，'
                    | '。'
                    | '！'
                    | '？'
                    | '：'
                    | '；'
            );
            if !tight && !out.is_empty() {
                out.push(' ');
            }
            pending_space = false;
        }
        out.push(c);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn joins_chinese_lines_without_spaces() {
        assert_eq!(finish_ocr("第一行\n第二行", true, false), "第一行第二行");
    }

    #[test]
    fn joins_english_words_with_spaces() {
        assert_eq!(finish_ocr("Hello\nworld", true, false), "Hello world");
    }

    #[test]
    fn joins_hyphenated_words() {
        assert_eq!(finish_ocr("exam-\nple", true, false), "example");
    }

    #[test]
    fn keeps_lines_when_join_is_off() {
        assert_eq!(finish_ocr("第一行\n第二行", false, false), "第一行\n第二行");
    }

    #[test]
    fn tidies_chinese_punctuation_and_spaces() {
        assert_eq!(finish_ocr("中文 , 测试 !", false, true), "中文，测试！");
        assert_eq!(finish_ocr("中文  。", false, true), "中文。");
    }

    #[test]
    fn leaves_version_numbers_alone() {
        assert_eq!(
            finish_ocr("版本 1.2.3 发布", false, true),
            "版本 1.2.3 发布"
        );
    }

    #[test]
    fn splits_qr_payloads_from_text() {
        let (text, qr) =
            split_qr_output("扫码登录\nQRCODE\thttps://example.com\nQRCODE\thttps://example.com");
        assert_eq!(text, "扫码登录");
        assert_eq!(qr, vec!["https://example.com"]);
    }
}
