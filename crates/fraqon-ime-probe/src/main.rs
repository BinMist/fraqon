//! M0 探针：`winit` 的 IME 预编辑在自绘文本框里是否真的可用。
//!
//! 判定标准有三条，缺一不可：
//! 1. 打拼音时能收到 `Ime::Preedit`，且带光标区间（不是只有提交后的 `Commit`）；
//! 2. 候选窗贴着 `set_ime_cursor_area` 指定的位置弹出；
//! 3. `Ime::Commit` 拿到的是中文，能直接插到自绘文本里。
//!
//! 所有 IME 事件同时写进 `/tmp/fraqon-ime.log`，便于事后核对。
//! 按 Esc 退出。

use std::fs::File;
use std::io::Write;
use std::num::NonZeroU32;
use std::rc::Rc;
use std::time::Instant;

use fraqon_ui::{Color, Radius, Theme};
use skia_safe::{AlphaType, Canvas, ColorType, Font, FontMgr, FontStyle, ImageInfo, Paint, Rect};
use winit::application::ApplicationHandler;
use winit::dpi::{LogicalSize, PhysicalPosition, PhysicalSize};
use winit::event::{ElementState, Ime, WindowEvent};
use winit::event_loop::{ActiveEventLoop, ControlFlow, EventLoop};
use winit::keyboard::{Key, NamedKey};
use winit::window::{Window, WindowAttributes, WindowId};

const LOG_PATH: &str = "/tmp/fraqon-ime.log";
const WIN_W: f64 = 880.0;
const WIN_H: f64 = 440.0;

fn main() {
    let log = File::create(LOG_PATH).expect("无法创建日志文件");
    let event_loop = EventLoop::new().expect("event loop");
    event_loop.set_control_flow(ControlFlow::Wait);
    let mut app = App::new(log);
    event_loop.run_app(&mut app).expect("run_app");
    app.write_log("退出");
}

/// 自绘文本框的全部状态。
#[derive(Debug, Default)]
struct Editor {
    committed: String,
    preedit: String,
    preedit_cursor: Option<(usize, usize)>,
    preedit_events: u32,
    commit_events: u32,
    enabled: bool,
    last_event: String,
    cursor_area: Option<(f64, f64)>,
}

struct App {
    window: Option<Rc<Window>>,
    context: Option<softbuffer::Context<Rc<Window>>>,
    surface: Option<softbuffer::Surface<Rc<Window>, Rc<Window>>>,
    editor: Editor,
    log: File,
    started: Instant,
    font_ui: Font,
    font_text: Font,
    theme: Theme,
}

impl std::fmt::Debug for App {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("App")
            .field("editor", &self.editor)
            .finish_non_exhaustive()
    }
}

impl App {
    fn new(log: File) -> Self {
        let mgr = FontMgr::new();
        let cjk = mgr
            .match_family_style("PingFang SC", FontStyle::normal())
            .or_else(|| mgr.match_family_style("Helvetica", FontStyle::normal()))
            .expect("找不到可用字体");
        Self {
            window: None,
            context: None,
            surface: None,
            editor: Editor::default(),
            log,
            started: Instant::now(),
            font_ui: Font::from_typeface(cjk.clone(), 13.0),
            font_text: Font::from_typeface(cjk, 26.0),
            theme: Theme::DARK,
        }
    }

    fn write_log(&mut self, line: &str) {
        let stamp = self.started.elapsed().as_millis();
        let _ = writeln!(self.log, "+{stamp:>6}ms  {line}");
        let _ = self.log.flush();
    }

    fn request_redraw(&self) {
        if let Some(w) = &self.window {
            w.request_redraw();
        }
    }

    /// 输入框的几何（逻辑坐标），绘制与 IME 锚点都用它，避免两处漂移。
    fn field_rect(&self) -> Rect {
        Rect::from_xywh(48.0, 132.0, WIN_W as f32 - 96.0, 96.0)
    }

    fn text_origin(&self) -> (f32, f32) {
        let field = self.field_rect();
        (field.left() + 18.0, field.top() + 58.0)
    }

    /// 光标在窗口内的逻辑坐标，用于 `set_ime_cursor_area`。
    fn caret_logical(&self) -> (f64, f64) {
        let (x0, baseline) = self.text_origin();
        let paint = Paint::default();
        let committed_w = self
            .font_text
            .measure_str(&self.editor.committed, Some(&paint))
            .0;
        let preedit_prefix = match self.editor.preedit_cursor {
            Some((begin, _)) => {
                let cut = self.editor.preedit.len().min(begin);
                self.font_text
                    .measure_str(&self.editor.preedit[..cut], Some(&paint))
                    .0
            }
            None => 0.0,
        };
        (
            f64::from(x0 + committed_w + preedit_prefix),
            f64::from(baseline - 26.0),
        )
    }

    fn update_ime_cursor_area(&mut self) {
        let Some(window) = &self.window else { return };
        let scale = window.scale_factor();
        let (x, y) = self.caret_logical();
        let pos = PhysicalPosition::new(x * scale, y * scale);
        let size = PhysicalSize::new(2.0 * scale, 30.0 * scale);
        window.set_ime_cursor_area(pos, size);
        self.editor.cursor_area = Some((pos.x, pos.y));
        self.write_log(&format!(
            "set_ime_cursor_area → ({:.0}, {:.0})",
            pos.x, pos.y
        ));
    }

    fn ensure_surface(&mut self, window: Rc<Window>) {
        let context = softbuffer::Context::new(window.clone()).expect("softbuffer context");
        let size = window.inner_size();
        let mut surface = softbuffer::Surface::new(&context, window.clone()).expect("surface");
        surface
            .resize(
                NonZeroU32::new(size.width.max(1)).expect("width"),
                NonZeroU32::new(size.height.max(1)).expect("height"),
            )
            .expect("resize");
        self.surface = Some(surface);
        self.context = Some(context);
    }

    fn paint(&mut self) {
        let Some(window) = self.window.clone() else {
            return;
        };
        // 借用分离：把 surface 暂时取出，绘制期只借用 `self` 的其余字段。
        let Some(mut surface) = self.surface.take() else {
            return;
        };
        let size = window.inner_size();
        let (w, h) = (size.width.max(1), size.height.max(1));
        let scale = window.scale_factor() as f32;

        let mut buffer = surface.buffer_mut().expect("buffer");
        let info = ImageInfo::new(
            (w as i32, h as i32),
            ColorType::BGRA8888,
            AlphaType::Premul,
            None,
        );
        let bytes = unsafe {
            std::slice::from_raw_parts_mut(buffer.as_mut_ptr().cast::<u8>(), buffer.len() * 4)
        };
        let mut sk_surface = skia_safe::surfaces::wrap_pixels(&info, bytes, w as usize * 4, None)
            .expect("wrap_pixels");
        let canvas = sk_surface.canvas();
        self.draw(canvas, scale);
        drop(sk_surface);

        buffer.present().expect("present");
        self.surface = Some(surface);
        let _ = h;
    }

    fn draw(&self, canvas: &Canvas, s: f32) {
        let theme = self.theme;
        canvas.clear(skia_color(Color::rgb(0x16, 0x17, 0x19)));

        // 标题与提示。
        let mut paint = Paint::default();
        paint.set_anti_alias(true);
        paint.set_color(skia_color(theme.text_primary));
        let mut font = self.font_ui.clone();
        font.set_size(15.0 * s);
        canvas.draw_str(
            "Fraqon · IME 预编辑探针",
            (28.0 * s, 34.0 * s),
            &font,
            &paint,
        );

        paint.set_color(skia_color(theme.text_secondary));
        font.set_size(12.5 * s);
        canvas.draw_str(
            "在这行下面点一下，然后直接用拼音打字：ni hao → 候选窗应贴着光标 → 选词后回车提交。Esc 退出。",
            (28.0 * s, 58.0 * s),
            &font,
            &paint,
        );

        // 输入框。
        let field = self.field_rect();
        let field = Rect::from_ltrb(
            field.left() * s,
            field.top() * s,
            field.right() * s,
            field.bottom() * s,
        );
        let mut bg = Paint::default();
        bg.set_anti_alias(true);
        bg.set_color(skia_color(theme.surface_raised));
        canvas.draw_round_rect(field, Radius::MD as f32 * s, Radius::MD as f32 * s, &bg);

        bg.set_style(skia_safe::PaintStyle::Stroke);
        bg.set_stroke_width(1.5 * s);
        bg.set_color(skia_color(if self.editor.enabled {
            theme.accent
        } else {
            theme.border
        }));
        canvas.draw_round_rect(field, Radius::MD as f32 * s, Radius::MD as f32 * s, &bg);

        // 文本：已提交 + 预编辑。
        let (x0, baseline) = self.text_origin();
        let (x0, baseline) = (x0 * s, baseline * s);
        let mut text_font = self.font_text.clone();
        text_font.set_size(26.0 * s);
        let mut text_paint = Paint::default();
        text_paint.set_anti_alias(true);
        text_paint.set_color(skia_color(theme.text_primary));

        if self.editor.committed.is_empty() && self.editor.preedit.is_empty() {
            text_paint.set_color(skia_color(theme.text_secondary));
            canvas.draw_str(
                "点我，然后打 nihao",
                (x0, baseline),
                &text_font,
                &text_paint,
            );
            text_paint.set_color(skia_color(theme.text_primary));
        } else {
            canvas.draw_str(
                &self.editor.committed,
                (x0, baseline),
                &text_font,
                &text_paint,
            );
        }

        let committed_w = text_font
            .measure_str(&self.editor.committed, Some(&text_paint))
            .0;
        let preedit_x = x0 + committed_w;
        if !self.editor.preedit.is_empty() {
            text_paint.set_color(skia_color(theme.accent));
            canvas.draw_str(
                &self.editor.preedit,
                (preedit_x, baseline),
                &text_font,
                &text_paint,
            );
            let preedit_w = text_font
                .measure_str(&self.editor.preedit, Some(&text_paint))
                .0;
            let mut underline = Paint::default();
            underline.set_anti_alias(true);
            underline.set_color(skia_color(theme.accent));
            underline.set_stroke_width(2.0 * s);
            canvas.draw_line(
                (preedit_x, baseline + 6.0 * s),
                (preedit_x + preedit_w, baseline + 6.0 * s),
                &underline,
            );
        }

        // 光标。
        let (caret_x, _) = self.caret_logical();
        let mut caret = Paint::default();
        caret.set_anti_alias(true);
        caret.set_color(skia_color(theme.accent));
        canvas.draw_rect(
            Rect::from_xywh(
                caret_x as f32 * s,
                (baseline / s - 24.0) * s,
                2.0 * s,
                30.0 * s,
            ),
            &caret,
        );

        // 状态面板。
        let mut line_y = 282.0 * s;
        let mut status = Paint::default();
        status.set_anti_alias(true);
        let mut ui_font = self.font_ui.clone();
        ui_font.set_size(12.5 * s);
        let rows = [
            format!(
                "IME 状态：{}    preedit 事件 {} 次    commit 事件 {} 次",
                if self.editor.enabled {
                    "已启用"
                } else {
                    "未启用"
                },
                self.editor.preedit_events,
                self.editor.commit_events
            ),
            format!("最近事件：{}", self.editor.last_event),
            format!(
                "候选窗锚点：{}",
                match self.editor.cursor_area {
                    Some((x, y)) => format!("({x:.0}, {y:.0}) 物理像素"),
                    None => "尚未设置".to_string(),
                }
            ),
            format!("已提交文本：{:?}", self.editor.committed),
        ];
        for (i, row) in rows.iter().enumerate() {
            status.set_color(skia_color(if i == 0 {
                theme.text_primary
            } else {
                theme.text_secondary
            }));
            canvas.draw_str(row, (28.0 * s, line_y), &ui_font, &status);
            line_y += 24.0 * s;
        }
    }
}

impl ApplicationHandler for App {
    fn resumed(&mut self, event_loop: &ActiveEventLoop) {
        if self.window.is_some() {
            return;
        }
        let attrs = WindowAttributes::default()
            .with_title("Fraqon IME 探针")
            .with_inner_size(LogicalSize::new(WIN_W, WIN_H))
            .with_resizable(false);
        let window = Rc::new(event_loop.create_window(attrs).expect("create window"));
        window.set_ime_allowed(true);
        window.focus_window();
        self.window = Some(window.clone());
        self.ensure_surface(window);
        self.editor.enabled = true;
        self.write_log("窗口就绪，set_ime_allowed(true)");
        self.update_ime_cursor_area();
        self.request_redraw();
    }

    fn window_event(&mut self, event_loop: &ActiveEventLoop, _id: WindowId, event: WindowEvent) {
        match event {
            WindowEvent::Ime(ime) => {
                match &ime {
                    Ime::Enabled => {
                        self.editor.enabled = true;
                        self.editor.last_event = "Enabled".to_string();
                        self.write_log("ime enabled");
                    }
                    Ime::Disabled => {
                        self.editor.enabled = false;
                        self.editor.last_event = "Disabled".to_string();
                        self.write_log("ime disabled");
                    }
                    Ime::Preedit(text, cursor) => {
                        self.editor.preedit_events += 1;
                        self.editor.preedit = text.clone();
                        self.editor.preedit_cursor = *cursor;
                        self.editor.last_event = format!(
                            "Preedit {:?} cursor={cursor:?}",
                            text.escape_debug().to_string()
                        );
                        self.write_log(&format!(
                            "PREEDIT #{:<2} text={:?} cursor={cursor:?}",
                            self.editor.preedit_events,
                            text.escape_debug().to_string()
                        ));
                        self.update_ime_cursor_area();
                    }
                    Ime::Commit(text) => {
                        self.editor.commit_events += 1;
                        self.editor.preedit.clear();
                        self.editor.preedit_cursor = None;
                        self.editor.committed.push_str(text);
                        self.editor.last_event =
                            format!("Commit {:?}", text.escape_debug().to_string());
                        self.write_log(&format!(
                            "COMMIT  #{:<2} text={:?}",
                            self.editor.commit_events,
                            text.escape_debug().to_string()
                        ));
                        self.update_ime_cursor_area();
                    }
                }
                self.request_redraw();
            }
            WindowEvent::KeyboardInput { event, .. } => {
                if event.state == ElementState::Pressed {
                    self.write_log(&format!(
                        "KEY   {:?} text={:?} repeat={} preedit={:?}",
                        event.logical_key,
                        event.text.as_ref().map(|t| t.escape_debug().to_string()),
                        event.repeat,
                        self.editor.preedit.escape_debug().to_string()
                    ));
                    match &event.logical_key {
                        Key::Named(NamedKey::Escape) => {
                            self.write_log("Esc 退出");
                            event_loop.exit();
                        }
                        Key::Named(NamedKey::Backspace) => {
                            self.editor.committed.pop();
                            self.update_ime_cursor_area();
                            self.request_redraw();
                        }
                        // 空格优先交给 IME 选词；只有没有预编辑时才当普通空格。
                        Key::Named(NamedKey::Space) if self.editor.preedit.is_empty() => {
                            self.editor.committed.push(' ');
                            self.update_ime_cursor_area();
                            self.request_redraw();
                        }
                        _ => {}
                    }
                }
            }
            WindowEvent::RedrawRequested => self.paint(),
            WindowEvent::CloseRequested => event_loop.exit(),
            _ => {}
        }
    }
}

fn skia_color(c: Color) -> skia_safe::Color {
    skia_safe::Color::from_argb(c.a, c.r, c.g, c.b)
}
