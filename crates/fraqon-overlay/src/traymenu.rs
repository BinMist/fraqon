//! 菜单栏下拉面板的布局、命中与绘制。
//!
//! 为什么不用系统原生菜单：原生 NSMenu 的行高、分隔线、字号全由 AppKit 定，
//! 既改不了间距也放不齐快捷键提示。这里自绘一张卡片（透明窗 + Skia），
//! 视觉对齐参考图：分组之间一条细线、行高 34 pt、快捷键提示右对齐浅灰。

use fraqon_ui::Theme;
use skia_safe::{AlphaType, Canvas, ColorType, ImageInfo, Paint, PaintStyle, RRect, Rect};

use crate::annotate::{latin_font, ui_font};

/// 取某个槽位的显示文案。空组合就不显示提示。
fn keys_slot(keys: &fraqon_config::Hotkeys, slot: fraqon_config::HotkeySlot) -> String {
    let combo = slot.get(keys);
    if combo.is_empty() {
        String::new()
    } else {
        // 面板上走 macOS 的符号写法（⌥S / ⌘⇧Z），比「Opt+S」更像系统菜单。
        combo
            .label()
            .replace("Opt", "⌥")
            .replace("Cmd", "⌘")
            .replace("Ctrl", "⌃")
            .replace("Shift", "⇧")
            .replace('+', "")
    }
}

/// 面板宽度（逻辑点）。刚好放下最长的「截取光标下的窗口」加上提示。
pub const PANEL_W: f32 = 236.0;
/// 面板外留给阴影的边距；窗口比面板大这么多。
pub const OUTER: f32 = 0.0;

const RADIUS: f32 = 10.0;
const PAD_X: f32 = 12.0;
const TOP_PAD: f32 = 6.0;
const BOTTOM_PAD: f32 = 6.0;
const ROW_H: f32 = 26.0;
/// 分组之间多出来的空隙（分隔线画在这段中间）。
const SECTION_GAP: f32 = 10.0;

#[derive(Debug)]
/// 一条菜单项。`id` 就是菜单动作的名字，和托盘事件对得上。
pub struct Entry {
    pub label: String,
    pub hint: Option<String>,
    pub id: &'static str,
    /// 这一条上面要不要画分隔线（第一组除外）。
    pub section: bool,
}

/// 当前菜单内容。预设尺寸随偏好变化，所以每次打开都重新拼一遍。
pub fn entries(keys: &fraqon_config::Hotkeys, recording: bool, paused: bool) -> Vec<Entry> {
    use fraqon_config::HotkeySlot;
    use fraqon_i18n::{Key, t};
    let hint = |slot: HotkeySlot| Some(keys_slot(keys, slot));
    let mut entries = vec![
        Entry {
            label: t(Key::TrayPrefs).into(),
            hint: None,
            id: "prefs",
            section: true,
        },
        Entry {
            label: "打开标注文档…".into(),
            hint: None,
            id: "opendoc",
            section: true,
        },
        Entry {
            label: t(Key::TrayCapture).into(),
            hint: hint(HotkeySlot::Area),
            id: "capture",
            section: true,
        },
        Entry {
            label: t(Key::TrayScroll).into(),
            hint: hint(HotkeySlot::Long),
            id: "long",
            section: false,
        },
        Entry {
            label: t(Key::TrayMulti).into(),
            hint: hint(HotkeySlot::Multi),
            id: "multi",
            section: false,
        },
        Entry {
            label: t(Key::TrayPinClip).into(),
            hint: hint(HotkeySlot::Pin),
            id: "pinclip",
            section: true,
        },
        Entry {
            label: t(Key::TrayDelayFull).into(),
            hint: hint(HotkeySlot::DelayFull),
            id: "delayfull",
            section: false,
        },
        Entry {
            label: t(Key::TrayFrame).into(),
            hint: hint(HotkeySlot::Frame),
            id: "frame",
            section: false,
        },
        Entry {
            label: t(Key::TrayOcr).into(),
            hint: hint(HotkeySlot::Ocr),
            id: "ocr",
            section: false,
        },
        Entry {
            label: t(Key::TrayTranslate).into(),
            hint: hint(HotkeySlot::Translate),
            id: "translate",
            section: false,
        },
        Entry {
            label: if recording {
                t(Key::TrayRecordStop).into()
            } else {
                t(Key::TrayRecord).into()
            },
            hint: hint(HotkeySlot::Record),
            id: "record",
            section: true,
        },
        Entry {
            label: t(Key::TrayRecordArea).into(),
            hint: hint(HotkeySlot::RecordArea),
            id: "recordarea",
            section: false,
        },
        Entry {
            label: t(Key::TrayAudio).into(),
            hint: hint(HotkeySlot::Audio),
            id: "audio",
            section: false,
        },
        Entry {
            label: t(Key::TrayClipboard).into(),
            hint: hint(HotkeySlot::Clipboard),
            id: "clipboard",
            section: false,
        },
        Entry {
            label: t(Key::TrayShelf).into(),
            hint: hint(HotkeySlot::Shelf),
            id: "shelf",
            section: false,
        },
        Entry {
            label: t(Key::TraySearch).into(),
            hint: hint(HotkeySlot::Search),
            id: "search",
            section: false,
        },
        Entry {
            label: t(Key::TrayPalette).into(),
            hint: hint(HotkeySlot::Palette),
            id: "palette",
            section: false,
        },
        Entry {
            label: t(Key::TrayPinLib).into(),
            hint: hint(HotkeySlot::PinLib),
            id: "pinlib",
            section: true,
        },
        Entry {
            label: t(Key::TrayReveal).into(),
            hint: None,
            id: "reveal",
            section: true,
        },
        Entry {
            label: t(Key::TrayQuit).into(),
            hint: None,
            id: "quit",
            section: true,
        },
    ];
    if recording {
        let at = entries
            .iter()
            .position(|entry| entry.id == "recordarea")
            .unwrap_or(entries.len());
        entries.insert(
            at,
            Entry {
                label: if paused {
                    fraqon_i18n::tr("继续录屏").to_owned()
                } else {
                    fraqon_i18n::tr("暂停录屏").to_owned()
                },
                hint: hint(HotkeySlot::RecordPause),
                id: "recordpause",
                section: false,
            },
        );
    }
    entries
}

/// 面板本体高度（不含阴影边距）。
pub fn panel_height(entries: &[Entry]) -> f32 {
    let sections = entries.iter().filter(|e| e.section).count() as f32;
    TOP_PAD + BOTTOM_PAD + ROW_H * entries.len() as f32 + SECTION_GAP * sections
}

/// 整窗尺寸：面板 + 阴影边距。
pub fn window_size(entries: &[Entry]) -> (f32, f32) {
    (PANEL_W + OUTER * 2.0, panel_height(entries) + OUTER * 2.0)
}

/// 每条菜单项在窗口坐标下的矩形（已含阴影边距的平移）。
pub fn rows(entries: &[Entry]) -> Vec<Rect> {
    let mut y = OUTER + TOP_PAD;
    let mut list = Vec::with_capacity(entries.len());
    for entry in entries {
        if entry.section {
            y += SECTION_GAP;
        }
        list.push(Rect::from_xywh(OUTER + 6.0, y, PANEL_W - 12.0, ROW_H));
        y += ROW_H;
    }
    list
}

/// 点在哪条菜单项上。
pub fn hit(entries: &[Entry], x: f32, y: f32) -> Option<&'static str> {
    rows(entries)
        .into_iter()
        .zip(entries)
        .find(|(rect, _)| {
            x >= rect.left() && x <= rect.right() && y >= rect.top() && y <= rect.bottom()
        })
        .map(|(_, entry)| entry.id)
}

/// 把面板画进 BGRA 呈现缓冲。
#[allow(clippy::too_many_arguments)]
pub fn render(
    dst: &mut [u32],
    width: u32,
    height: u32,
    entries: &[Entry],
    theme: Theme,
    scale: f32,
    hover: Option<usize>,
) {
    debug_assert_eq!(dst.len(), width as usize * height as usize);

    let info = ImageInfo::new(
        (width as i32, height as i32),
        ColorType::BGRA8888,
        AlphaType::Premul,
        None,
    );
    // SAFETY: `u32` 无填充、对齐高于 `u8`，按字节视图重解释安全；长度固定。
    let bytes =
        unsafe { std::slice::from_raw_parts_mut(dst.as_mut_ptr().cast::<u8>(), dst.len() * 4) };
    let Some(mut surface) =
        skia_safe::surfaces::wrap_pixels(&info, bytes, width as usize * 4, None)
    else {
        return;
    };

    let canvas = surface.canvas();
    canvas.scale((scale, scale));
    canvas.clear(skia_safe::Color::TRANSPARENT);

    let panel = Rect::from_xywh(OUTER, OUTER, PANEL_W, panel_height(entries));
    let rrect = RRect::new_rect_xy(panel, RADIUS, RADIUS);

    // 不做投影：窗口本身透明、无边框，卡片直接铺满窗口，边缘干净。

    // 2. 面板底色 + 细边。
    let mut fill = Paint::default();
    fill.set_anti_alias(true);
    fill.set_style(PaintStyle::Fill);
    // 菜单栏面板要比侧边卡片更「实」：材质层本身偏灰，底色再透就会被压暗。
    // 这里把底色收到接近不透明，仍保留一层极轻的材质感。
    let alpha = theme.surface.a.max(248);
    // 浅色下再向白色提一点，贴近系统菜单；深色保持原样，不要发灰。
    let lift = |c: u8| {
        if theme.surface.r > 180 {
            u8::try_from((u16::from(c) * 3 + 255) / 4).unwrap_or(c)
        } else {
            c
        }
    };
    fill.set_color(skia_safe::Color::from_argb(
        alpha,
        lift(theme.surface.r),
        lift(theme.surface.g),
        lift(theme.surface.b),
    ));
    canvas.draw_rrect(rrect, &fill);

    let mut edge = Paint::default();
    edge.set_anti_alias(true);
    edge.set_style(PaintStyle::Stroke);
    edge.set_stroke_width(1.0);
    edge.set_color(skia_safe::Color::from_argb(
        90,
        theme.border.r,
        theme.border.g,
        theme.border.b,
    ));
    canvas.draw_rrect(rrect, &edge);

    // 3. 分隔线 + 每一行。
    let mut divider = Paint::default();
    divider.set_anti_alias(true);
    divider.set_color(skia_safe::Color::from_argb(
        70,
        theme.border.r,
        theme.border.g,
        theme.border.b,
    ));

    let row_rects = rows(entries);
    for (index, (entry, rect)) in entries.iter().zip(&row_rects).enumerate() {
        if entry.section {
            let y = rect.top() - SECTION_GAP * 0.5;
            canvas.draw_line((OUTER + PAD_X, y), (OUTER + PANEL_W - PAD_X, y), &divider);
        }
        if hover == Some(index) {
            let mut hot = Paint::default();
            hot.set_anti_alias(true);
            hot.set_style(PaintStyle::Fill);
            hot.set_color(skia_safe::Color::from_argb(
                255,
                theme.surface_raised.r,
                theme.surface_raised.g,
                theme.surface_raised.b,
            ));
            canvas.draw_rrect(RRect::new_rect_xy(*rect, 7.0, 7.0), &hot);
        }
        text(
            canvas,
            &entry.label,
            rect.left() + 8.0,
            rect.top() + ROW_H * 0.5 + 4.5,
            13.0,
            theme.text_primary,
        );
        if let Some(hint) = &entry.hint {
            let font = latin_font(12.0);
            let (width, _) = font.measure_str(hint, None);
            let mut paint = Paint::default();
            paint.set_anti_alias(true);
            paint.set_color(skia_safe::Color::from_argb(
                200,
                theme.text_secondary.r,
                theme.text_secondary.g,
                theme.text_secondary.b,
            ));
            canvas.draw_str(
                hint,
                (rect.right() - 10.0 - width, rect.top() + ROW_H * 0.5 + 4.5),
                &font,
                &paint,
            );
        }
    }
}

fn text(canvas: &Canvas, value: &str, x: f32, baseline: f32, size: f32, color: fraqon_ui::Color) {
    let font = ui_font(size, false);
    let mut paint = Paint::default();
    paint.set_anti_alias(true);
    paint.set_color(skia_safe::Color::from_argb(255, color.r, color.g, color.b));
    canvas.draw_str(value, (x, baseline), &font, &paint);
}
