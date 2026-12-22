//! 取色输出的纯逻辑：色域换算、色名、格式模板。
//!
//! 抓帧缓冲按 sRGB 解释；「原生值」是不做任何换算的原始字节。
//! Display P3 与 Adobe RGB 用标准矩阵换算，便于在没有系统色彩管理的情况下
//! 也能得到稳定、可测试的结果。

use serde::{Deserialize, Serialize};

/// 取色输出使用的色彩空间。
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum ColorSpace {
    /// 抓帧缓冲里的原始字节，不换算。
    #[default]
    Native,
    Srgb,
    DisplayP3,
    AdobeRgb,
}

impl ColorSpace {
    pub const ALL: [Self; 4] = [Self::Native, Self::Srgb, Self::DisplayP3, Self::AdobeRgb];

    pub fn label(self) -> &'static str {
        match self {
            Self::Native => "原生值",
            Self::Srgb => "sRGB",
            Self::DisplayP3 => "Display P3",
            Self::AdobeRgb => "Adobe RGB",
        }
    }

    pub fn identifier(self) -> &'static str {
        match self {
            Self::Native => "native",
            Self::Srgb => "srgb",
            Self::DisplayP3 => "display-p3",
            Self::AdobeRgb => "adobe-rgb",
        }
    }

    /// 把 sRGB 字节换算到该色彩空间，返回编码后的 8 位分量。
    pub fn from_srgb(self, rgb: [u8; 3]) -> [u8; 3] {
        match self {
            Self::Native | Self::Srgb => rgb,
            Self::DisplayP3 => {
                let xyz = srgb_to_xyz(rgb);
                encode_srgb(xyz_to_p3(xyz))
            }
            Self::AdobeRgb => {
                let xyz = srgb_to_xyz(rgb);
                encode_gamma(xyz_to_adobe(xyz), 2.2)
            }
        }
    }
}

/// 取色复制用的预设格式。
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum ColorPreset {
    #[default]
    Hex,
    Rgb,
    Hsl,
    Name,
    Custom,
}

impl ColorPreset {
    pub const ALL: [Self; 5] = [Self::Hex, Self::Rgb, Self::Hsl, Self::Name, Self::Custom];

    pub fn label(self) -> &'static str {
        match self {
            Self::Hex => "HEX",
            Self::Rgb => "RGB",
            Self::Hsl => "HSL",
            Self::Name => "色名",
            Self::Custom => "自定义模板",
        }
    }
}

/// 默认模板：十六进制 + 色名，用户可在设置里改。
pub const DEFAULT_TEMPLATE: &str = "{hex} · {name}";

/// 把一次取色渲染成最终要放进剪贴板的文字。
pub fn render(
    preset: ColorPreset,
    rgb: [u8; 3],
    space: ColorSpace,
    include_name: bool,
    template: &str,
) -> String {
    let converted = space.from_srgb(rgb);
    let hex = hex(converted);
    let name = color_name(rgb);
    let base = match preset {
        ColorPreset::Hex => hex.clone(),
        ColorPreset::Rgb => format!("rgb({}, {}, {})", converted[0], converted[1], converted[2]),
        ColorPreset::Hsl => {
            let (h, s, l) = hsl(converted);
            format!("hsl({h}, {s}%, {l}%)")
        }
        ColorPreset::Name => return name,
        ColorPreset::Custom => {
            let tpl = if template.trim().is_empty() {
                DEFAULT_TEMPLATE
            } else {
                template
            };
            let rendered = expand(tpl, rgb, space);
            if include_name && !tpl.to_lowercase().contains("{name}") {
                return format!("{rendered} · {name}");
            }
            return rendered;
        }
    };
    if include_name && !base.contains(&name) {
        format!("{base} · {name}")
    } else {
        base
    }
}

/// 展开 `{hex}` `{r}` `{g}` `{b}` `{name}` `{space}` 以及四个色域的
/// `{native}` `{srgb}` `{p3}` `{adobe}`。未知占位符原样保留，方便用户发现拼写错误。
pub fn expand(template: &str, rgb: [u8; 3], space: ColorSpace) -> String {
    let selected = space.from_srgb(rgb);
    let name = color_name(rgb);
    let mut out = String::with_capacity(template.len() + 16);
    let mut rest = template;
    while let Some(start) = rest.find('{') {
        out.push_str(&rest[..start]);
        let tail = &rest[start..];
        let Some(end) = tail.find('}') else {
            out.push_str(tail);
            return out;
        };
        let token = &tail[..=end];
        let key = token[1..token.len() - 1].trim().to_lowercase();
        let value = match key.as_str() {
            "hex" => hex(selected),
            "hex_upper" | "hexupper" => hex(selected).to_uppercase(),
            "r" => selected[0].to_string(),
            "g" => selected[1].to_string(),
            "b" => selected[2].to_string(),
            "name" => name.clone(),
            "space" => space.label().to_owned(),
            "native" | "native_hex" => hex(rgb),
            "srgb" | "srgb_hex" => hex(ColorSpace::Srgb.from_srgb(rgb)),
            "p3" | "display_p3" => hex(ColorSpace::DisplayP3.from_srgb(rgb)),
            "adobe" | "adobe_rgb" => hex(ColorSpace::AdobeRgb.from_srgb(rgb)),
            "native_rgb" => rgb_text(rgb),
            "srgb_rgb" => rgb_text(ColorSpace::Srgb.from_srgb(rgb)),
            "p3_rgb" => rgb_text(ColorSpace::DisplayP3.from_srgb(rgb)),
            "adobe_rgb_rgb" => rgb_text(ColorSpace::AdobeRgb.from_srgb(rgb)),
            _ => token.to_owned(),
        };
        out.push_str(&value);
        rest = &tail[end + 1..];
    }
    out.push_str(rest);
    out
}

pub fn hex(rgb: [u8; 3]) -> String {
    format!("#{:02X}{:02X}{:02X}", rgb[0], rgb[1], rgb[2])
}

fn rgb_text(rgb: [u8; 3]) -> String {
    format!("{}, {}, {}", rgb[0], rgb[1], rgb[2])
}

/// 最近色名。误差超过 60 的 RGB 距离返回「自定义色」。
pub fn color_name(rgb: [u8; 3]) -> String {
    let mut best = ("自定义色", u32::MAX);
    for (name, hex_value) in NAMED_COLORS {
        let other = parse_hex(hex_value);
        let dr = i32::from(rgb[0]) - i32::from(other[0]);
        let dg = i32::from(rgb[1]) - i32::from(other[1]);
        let db = i32::from(rgb[2]) - i32::from(other[2]);
        // 人眼对绿更敏感，简单加权比裸欧氏距离更接近直觉。
        let dist = (dr * dr * 2 + dg * dg * 4 + db * db * 3) as u32;
        if dist < best.1 {
            best = (name, dist);
        }
    }
    if best.1 <= 18 * 18 * 9 {
        best.0.to_owned()
    } else if best.1 <= 60 * 60 * 9 {
        format!("接近{}", best.0)
    } else {
        "自定义色".to_owned()
    }
}

fn parse_hex(hex_value: &str) -> [u8; 3] {
    let bytes = hex_value.as_bytes();
    [
        hex_pair(bytes[1], bytes[2]),
        hex_pair(bytes[3], bytes[4]),
        hex_pair(bytes[5], bytes[6]),
    ]
}

fn hex_pair(a: u8, b: u8) -> u8 {
    fn nibble(c: u8) -> u8 {
        match c {
            b'0'..=b'9' => c - b'0',
            b'a'..=b'f' => c - b'a' + 10,
            b'A'..=b'F' => c - b'A' + 10,
            _ => 0,
        }
    }
    nibble(a) * 16 + nibble(b)
}

fn srgb_to_linear(c: u8) -> f64 {
    let s = f64::from(c) / 255.0;
    if s <= 0.04045 {
        s / 12.92
    } else {
        ((s + 0.055) / 1.055).powf(2.4)
    }
}

fn srgb_from_linear(v: f64) -> f64 {
    let v = v.clamp(0.0, 1.0);
    if v <= 0.0031308 {
        v * 12.92
    } else {
        1.055 * v.powf(1.0 / 2.4) - 0.055
    }
}

fn clamp_u8(v: f64) -> u8 {
    (v.clamp(0.0, 1.0) * 255.0).round() as u8
}

fn encode_srgb(rgb: [f64; 3]) -> [u8; 3] {
    [
        clamp_u8(srgb_from_linear(rgb[0])),
        clamp_u8(srgb_from_linear(rgb[1])),
        clamp_u8(srgb_from_linear(rgb[2])),
    ]
}

fn encode_gamma(rgb: [f64; 3], gamma: f64) -> [u8; 3] {
    [
        clamp_u8(rgb[0].clamp(0.0, 1.0).powf(1.0 / gamma)),
        clamp_u8(rgb[1].clamp(0.0, 1.0).powf(1.0 / gamma)),
        clamp_u8(rgb[2].clamp(0.0, 1.0).powf(1.0 / gamma)),
    ]
}

fn srgb_to_xyz(rgb: [u8; 3]) -> [f64; 3] {
    let r = srgb_to_linear(rgb[0]);
    let g = srgb_to_linear(rgb[1]);
    let b = srgb_to_linear(rgb[2]);
    [
        0.412_456_4 * r + 0.357_576_1 * g + 0.180_437_5 * b,
        0.212_672_9 * r + 0.715_152_2 * g + 0.072_175_0 * b,
        0.019_333_9 * r + 0.119_192_0 * g + 0.950_304_1 * b,
    ]
}

fn xyz_to_p3(xyz: [f64; 3]) -> [f64; 3] {
    [
        2.493_497 * xyz[0] - 0.931_384 * xyz[1] - 0.402_711 * xyz[2],
        -0.829_489 * xyz[0] + 1.762_664 * xyz[1] + 0.023_625 * xyz[2],
        0.035_846 * xyz[0] - 0.076_172 * xyz[1] + 0.956_884 * xyz[2],
    ]
}

fn xyz_to_adobe(xyz: [f64; 3]) -> [f64; 3] {
    [
        2.041_369 * xyz[0] - 0.564_947 * xyz[1] - 0.344_694 * xyz[2],
        -0.969_266 * xyz[0] + 1.876_011 * xyz[1] + 0.041_556 * xyz[2],
        0.013_447 * xyz[0] - 0.118_390 * xyz[1] + 1.015_410 * xyz[2],
    ]
}

/// HSL：H 0–360，S/L 0–100。
pub fn hsl(rgb: [u8; 3]) -> (u16, u8, u8) {
    let r = f64::from(rgb[0]) / 255.0;
    let g = f64::from(rgb[1]) / 255.0;
    let b = f64::from(rgb[2]) / 255.0;
    let max = r.max(g).max(b);
    let min = r.min(g).min(b);
    let l = (max + min) / 2.0;
    if (max - min).abs() < f64::EPSILON {
        return (0, 0, (l * 100.0).round() as u8);
    }
    let d = max - min;
    let s = if l > 0.5 {
        d / (2.0 - max - min)
    } else {
        d / (max + min)
    };
    let h = if (max - r).abs() < f64::EPSILON {
        (g - b) / d + if g < b { 6.0 } else { 0.0 }
    } else if (max - g).abs() < f64::EPSILON {
        (b - r) / d + 2.0
    } else {
        (r - g) / d + 4.0
    };
    (
        ((h / 6.0) * 360.0).round().rem_euclid(360.0) as u16,
        (s * 100.0).round() as u8,
        (l * 100.0).round() as u8,
    )
}

/// 常见中文色名。不求全，覆盖截图取色最常遇到的色相即可。
const NAMED_COLORS: [(&str, &str); 32] = [
    ("黑色", "#000000"),
    ("白色", "#FFFFFF"),
    ("灰色", "#808080"),
    ("浅灰", "#D3D3D3"),
    ("石板灰", "#708090"),
    ("银色", "#C0C0C0"),
    ("红色", "#FF0000"),
    ("深红", "#8B0000"),
    ("玫瑰红", "#FF007F"),
    ("珊瑚", "#FF7F50"),
    ("橙色", "#FFA500"),
    ("琥珀", "#FFBF00"),
    ("黄色", "#FFFF00"),
    ("金色", "#FFD700"),
    ("柠檬黄", "#FFF44F"),
    ("青柠", "#BFFF00"),
    ("绿色", "#00FF00"),
    ("翠绿", "#00C853"),
    ("深绿", "#008000"),
    ("薄荷", "#98FF98"),
    ("橄榄", "#808000"),
    ("青色", "#00FFFF"),
    ("水鸭蓝", "#008080"),
    ("天蓝", "#87CEEB"),
    ("蓝色", "#0000FF"),
    ("深蓝", "#00008B"),
    ("海军蓝", "#000080"),
    ("靛蓝", "#4B0082"),
    ("紫色", "#800080"),
    ("薰衣草", "#E6E6FA"),
    ("粉色", "#FFC0CB"),
    ("棕色", "#8B4513"),
];

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn native_and_srgb_keep_raw_bytes() {
        assert_eq!(ColorSpace::Native.from_srgb([12, 34, 56]), [12, 34, 56]);
        assert_eq!(ColorSpace::Srgb.from_srgb([12, 34, 56]), [12, 34, 56]);
    }

    #[test]
    fn p3_red_encodes_to_wider_gamut_values() {
        let p3 = ColorSpace::DisplayP3.from_srgb([255, 0, 0]);
        assert_eq!(p3, [234, 51, 35]);
    }

    #[test]
    fn adobe_red_differs_from_srgb() {
        let adobe = ColorSpace::AdobeRgb.from_srgb([255, 0, 0]);
        assert_eq!(adobe, [219, 0, 0]);
    }

    #[test]
    fn names_exact_and_near() {
        assert_eq!(color_name([255, 0, 0]), "红色");
        assert_eq!(color_name([135, 206, 235]), "天蓝");
        assert!(color_name([250, 3, 2]).contains("红"));
    }

    #[test]
    fn template_expands_all_spaces() {
        let out = expand(
            "{hex} | {srgb} | {p3} | {adobe} | {native} | {name}",
            [255, 0, 0],
            ColorSpace::Srgb,
        );
        assert!(out.starts_with("#FF0000 | #FF0000 |"));
        assert!(out.ends_with("红色"));
    }

    #[test]
    fn render_presets_and_name_suffix() {
        assert_eq!(
            render(ColorPreset::Hex, [255, 0, 0], ColorSpace::Srgb, false, ""),
            "#FF0000"
        );
        assert_eq!(
            render(ColorPreset::Hex, [255, 0, 0], ColorSpace::Srgb, true, ""),
            "#FF0000 · 红色"
        );
        assert_eq!(
            render(ColorPreset::Rgb, [0, 128, 255], ColorSpace::Srgb, false, ""),
            "rgb(0, 128, 255)"
        );
        assert_eq!(
            render(ColorPreset::Hsl, [255, 0, 0], ColorSpace::Srgb, false, ""),
            "hsl(0, 100%, 50%)"
        );
        assert_eq!(
            render(ColorPreset::Name, [255, 0, 0], ColorSpace::Srgb, false, ""),
            "红色"
        );
        assert_eq!(
            render(
                ColorPreset::Custom,
                [255, 0, 0],
                ColorSpace::Srgb,
                true,
                "{hex} / {r},{g},{b}"
            ),
            "#FF0000 / 255,0,0 · 红色"
        );
    }
}
