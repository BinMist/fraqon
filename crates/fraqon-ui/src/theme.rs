//! 设计令牌：间距、圆角、颜色。
//!
//! 所有数值集中在这里，控件不允许写魔法数字。颜色遵循 WCAG AA，
//! 正文对比度 ≥ 7:1、次要文字 ≥ 4.5:1，两套主题都有单测守住。

use std::fmt;

/// 8 位每通道的 sRGB 颜色。
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Color {
    pub r: u8,
    pub g: u8,
    pub b: u8,
    pub a: u8,
}

impl Color {
    pub const fn rgb(r: u8, g: u8, b: u8) -> Self {
        Self { r, g, b, a: 255 }
    }

    pub const fn rgba(r: u8, g: u8, b: u8, a: u8) -> Self {
        Self { r, g, b, a }
    }

    /// 从 `0xRRGGBB` 构造。
    pub const fn from_hex(hex: u32) -> Self {
        Self {
            r: ((hex >> 16) & 0xFF) as u8,
            g: ((hex >> 8) & 0xFF) as u8,
            b: (hex & 0xFF) as u8,
            a: 255,
        }
    }

    /// 只换透明度，保留三通道。
    pub const fn with_alpha(self, a: u8) -> Self {
        Self { a, ..self }
    }

    /// WCAG 2.1 相对亮度，用于对比度计算。
    pub fn relative_luminance(&self) -> f64 {
        fn linearize(channel: u8) -> f64 {
            let c = channel as f64 / 255.0;
            if c <= 0.039_28 {
                c / 12.92
            } else {
                ((c + 0.055) / 1.055).powf(2.4)
            }
        }
        0.2126 * linearize(self.r) + 0.7152 * linearize(self.g) + 0.0722 * linearize(self.b)
    }
}

impl fmt::Display for Color {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "#{:02X}{:02X}{:02X}", self.r, self.g, self.b)
    }
}

/// 两色的 WCAG 对比度，范围 1.0–21.0。
pub fn contrast_ratio(a: Color, b: Color) -> f64 {
    let (la, lb) = (a.relative_luminance(), b.relative_luminance());
    let (hi, lo) = if la >= lb { (la, lb) } else { (lb, la) };
    (hi + 0.05) / (lo + 0.05)
}

/// 间距刻度，单位是逻辑点。
#[derive(Debug)]
pub struct Spacing;

impl Spacing {
    pub const XS: f64 = 4.0;
    pub const SM: f64 = 8.0;
    pub const MD: f64 = 12.0;
    pub const LG: f64 = 16.0;
    pub const XL: f64 = 24.0;
    pub const XXL: f64 = 32.0;
}

/// 圆角刻度。
#[derive(Debug)]
pub struct Radius;

impl Radius {
    pub const SM: f64 = 6.0;
    pub const MD: f64 = 10.0;
    pub const LG: f64 = 14.0;
    /// 胶囊形，实际取高度的一半。
    pub const PILL: f64 = 999.0;
}

/// 一套主题的全部颜色。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Theme {
    pub background: Color,
    pub surface: Color,
    pub surface_raised: Color,
    pub text_primary: Color,
    pub text_secondary: Color,
    pub border: Color,
    pub accent: Color,
    pub on_accent: Color,
}

impl Theme {
    pub const LIGHT: Theme = Theme {
        background: Color::from_hex(0xFFFFFF),
        surface: Color::from_hex(0xF5F5F7),
        surface_raised: Color::from_hex(0xFFFFFF),
        text_primary: Color::from_hex(0x1D1D1F),
        text_secondary: Color::from_hex(0x6E6E73),
        border: Color::from_hex(0xD2D2D7),
        accent: Color::from_hex(0x0071E3),
        on_accent: Color::from_hex(0xFFFFFF),
    };

    pub const DARK: Theme = Theme {
        background: Color::from_hex(0x1C1C1E),
        surface: Color::from_hex(0x2C2C2E),
        surface_raised: Color::from_hex(0x3A3A3C),
        text_primary: Color::from_hex(0xF5F5F7),
        text_secondary: Color::from_hex(0xA1A1A6),
        border: Color::from_hex(0x48484A),
        accent: Color::from_hex(0x0A84FF),
        on_accent: Color::from_hex(0x000000),
    };

    /// 按系统明暗模式选择主题。
    pub const fn by_dark_mode(dark: bool) -> Theme {
        if dark { Theme::DARK } else { Theme::LIGHT }
    }

    /// 毛玻璃版：底层、卡片、凸起层都变半透明，让系统的模糊透上来。
    /// 文字与强调色保持不透明——透过去的桌面不该影响可读性。
    pub const fn translucent(self, alpha: u8) -> Theme {
        Theme {
            background: self.background.with_alpha(alpha),
            surface: self.surface.with_alpha(alpha.saturating_sub(20)),
            surface_raised: self.surface_raised.with_alpha(alpha),
            ..self
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn assert_contrast(fg: Color, bg: Color, minimum: f64, what: &str) {
        let ratio = contrast_ratio(fg, bg);
        assert!(
            ratio >= minimum,
            "{what}: {fg} on {bg} 对比度 {ratio:.2}:1，低于要求的 {minimum}:1"
        );
    }

    #[test]
    fn light_theme_meets_wcag_aa_for_body_text() {
        for theme in [Theme::LIGHT, Theme::DARK] {
            assert_contrast(theme.text_primary, theme.background, 7.0, "正文");
            assert_contrast(theme.text_secondary, theme.background, 4.5, "次要文字");
            assert_contrast(theme.text_primary, theme.surface, 7.0, "正文/卡片");
        }
    }

    #[test]
    fn accent_text_stays_readable_on_accent_fill() {
        for theme in [Theme::LIGHT, Theme::DARK] {
            assert_contrast(theme.on_accent, theme.accent, 4.5, "强调色上的文字");
        }
    }

    #[test]
    fn contrast_ratio_is_symmetric_and_bounded() {
        let white = Color::from_hex(0xFFFFFF);
        let black = Color::from_hex(0x000000);
        assert!((contrast_ratio(white, black) - 21.0).abs() < 0.01);
        assert!((contrast_ratio(black, white) - 21.0).abs() < 0.01);
        assert!((contrast_ratio(white, white) - 1.0).abs() < f64::EPSILON);
    }

    #[test]
    fn hex_round_trips_through_display() {
        let color = Color::from_hex(0x0A84FF);
        assert_eq!(color.to_string(), "#0A84FF");
        assert_eq!(color, Color::rgb(10, 132, 255));
    }
}
