//! Terminalfenster einer eingebauten RustDesk-Sitzung (eigener Prozess, siehe `rmcore::session`). Die Shell läuft am Gerät; hier werden
//! ihre Ausgaben gedeutet (`alacritty_terminal`), gezeichnet und Tasten in Steuerzeichen übersetzt.
//!
//! Die Ausgaben sind fremde Daten. Deshalb: kein Zugriff auf die Zwischenablage, keine Links, begrenzter Speicher ([`Filter`],
//! [`Screen::feed`]) und Nachfrage, bevor mehrere Zeilen eingefügt werden.

use crate::anmeldung::Link;
use crate::dialogs::{escape_pressed, modal};
use crate::widgets::*;
use alacritty_terminal::event::{Event, EventListener};
use alacritty_terminal::grid::{Dimensions, Scroll};
use alacritty_terminal::index::{Column, Line, Point, Side};
use alacritty_terminal::selection::{Selection, SelectionType};
use alacritty_terminal::term::cell::{Cell, Flags};
use alacritty_terminal::term::{Config, Osc52, Term, TermMode, viewport_to_point};
use alacritty_terminal::vte::ansi::{Color, CursorShape, NamedColor, Processor, Timeout};
use eframe::egui::{self, Color32, FontId, Key, Modifiers, RichText};
use rm_kern::viewer::{Status, Terminal, shown_name};
use rmcore::session::Params;
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::Duration;

pub const START: [f32; 2] = [980.0, 640.0];
pub const MIN: [f32; 2] = [520.0, 320.0];
/// Zeilen zum Zurückblättern
const HISTORY: usize = 5000;
/// Mehr auf einmal ist fast immer ein Versehen
const MAX_PASTE: usize = 1024 * 1024;
const MARGIN: f32 = 8.0;
const FONT_SIZES: std::ops::RangeInclusive<f32> = 8.0..=32.0;

// ---------------- Ausgaben ----------------

/// Nimmt Befehle aus den Ausgaben, die das Fenster nicht befolgen soll: alle „OSC“-Folgen (Zwischenablage, Links, Farbtabelle, Titel).
/// Der Titel wird gekürzt behalten. So gibt es dafür auch keinen Puffer, den eine Gegenstelle beliebig füllen könnte.
#[derive(Default)]
struct Filter {
    state: Osc,
    text: Vec<u8>,
    /// Das letzte Zeichen war einfaches ASCII und darf wiederholt werden
    plain: bool,
}

#[derive(Clone, Copy, Default, PartialEq)]
enum Osc {
    #[default]
    No,
    /// Steuerfolge „ESC [ …“, wird bis zum letzten Zeichen gesammelt
    Csi,
    /// ESC gesehen und noch zurückgehalten
    Escape,
    Inside,
    /// ESC innerhalb: Mit „\“ endet die Folge
    InsideEscape,
}

impl Filter {
    const MAX: usize = 256;
    /// So oft lässt sich ein Zeichen mit einem Befehl höchstens wiederholen – eine sehr breite Zeile
    const MAX_REPEAT: usize = 500;

    /// Übrige Bytes; Titel, falls einer gesetzt wurde
    fn pass(&mut self, bytes: &[u8]) -> (Vec<u8>, Option<String>) {
        let (mut out, mut title) = (Vec::with_capacity(bytes.len() + 1), None);
        for &b in bytes {
            match (self.state, b) {
                (Osc::No, 0x1b) => self.state = Osc::Escape,
                (Osc::No, _) => {
                    if b >= 0x20 {
                        self.plain = b < 0x7f;
                    }
                    out.push(b);
                }
                (Osc::Escape, b'[') => {
                    self.text.clear();
                    self.state = Osc::Csi;
                }
                (Osc::Csi, 0x40..=0x7e) => {
                    self.state = Osc::No;
                    if self.text.len() < Self::MAX && (b != b'b' || self.repeat()) {
                        out.extend(b"\x1b[");
                        out.append(&mut self.text);
                        out.push(b);
                    }
                }
                (Osc::Csi, 0x1b) => self.state = Osc::Escape,
                (Osc::Csi, 0x18 | 0x1a) => self.state = Osc::No,
                (Osc::Csi, 0x20..=0x3f) => {
                    if self.text.len() < Self::MAX {
                        self.text.push(b);
                    }
                }
                (Osc::Csi, 0..=0x1f) => out.push(b),
                // Bytes ab 0x80 beenden im Parser keine Folge. Hier dürfen sie es auch nicht, sonst käme eine unerkannt durch
                (Osc::Csi | Osc::Escape | Osc::InsideEscape, 0x7f..) => {}
                (Osc::Escape, b']') => {
                    self.text.clear();
                    self.state = Osc::Inside;
                }
                (Osc::Escape, 0x1b) => {}
                // Steuerzeichen mitten in einer Folge gelten sofort, die Folge geht danach weiter
                (Osc::Escape, 0..=0x17 | 0x19 | 0x1c..=0x1f) => out.push(b),
                (Osc::Escape, _) => {
                    out.extend([0x1b, b]);
                    self.state = Osc::No;
                }
                (Osc::Inside, 0x07) => title = self.end().or(title),
                (Osc::Inside, 0x18 | 0x1a) => self.state = Osc::No,
                (Osc::Inside, 0x1b) => self.state = Osc::InsideEscape,
                (Osc::Inside, _) => {
                    if self.text.len() < Self::MAX {
                        self.text.push(b);
                    }
                }
                (Osc::InsideEscape, b'\\') => title = self.end().or(title),
                // Neue Folge ohne sauberes Ende der alten
                (Osc::InsideEscape, b']') => {
                    self.text.clear();
                    self.state = Osc::Inside;
                }
                (Osc::InsideEscape, 0x1b) => {}
                (Osc::InsideEscape, _) => {
                    out.extend([0x1b, b]);
                    self.state = Osc::No;
                }
            }
        }
        (out, title)
    }

    /// Wiederholen (REP): nur einfache Zeichen und nicht beliebig oft. Mit Akzenten füllten wenige Bytes sonst Gigabytes
    fn repeat(&mut self) -> bool {
        let count = std::str::from_utf8(&self.text).ok().and_then(|t| if t.is_empty() { Some(1) } else { t.parse::<usize>().ok() });
        let Some(count) = count.filter(|_| self.plain) else { return false };
        self.text = count.min(Self::MAX_REPEAT).to_string().into_bytes();
        true
    }

    fn end(&mut self) -> Option<String> {
        self.state = Osc::No;
        let text = String::from_utf8_lossy(&self.text);
        let (kind, title) = text.split_once(';')?;
        matches!(kind, "0" | "2").then(|| shown_name(title).chars().take(80).collect())
    }
}

/// „Bild erst zeigen, wenn es fertig ist“ gibt es nicht: Sonst hielte eine Gegenstelle ihre Ausgaben beliebig zurück
#[derive(Default)]
struct Never;

impl Timeout for Never {
    fn set_timeout(&mut self, _: Duration) {}
    fn clear_timeout(&mut self) {}
    fn pending_timeout(&self) -> bool {
        false
    }
}

/// Sammelt, was das Terminal der Shell antworten muss (z. B. die Stelle des Cursors)
#[derive(Clone, Default)]
pub struct Replies(Arc<Mutex<String>>);

impl EventListener for Replies {
    fn send_event(&self, event: Event) {
        if let Event::PtyWrite(text) = event {
            let mut all = lock(&self.0);
            // Wer Tausende Abfragen auf einmal schickt, bekommt nicht Tausende Antworten
            if all.len() + text.len() <= 4096 {
                all.push_str(&text);
            }
        }
    }
}

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Size {
    pub rows: u16,
    pub cols: u16,
}

impl Dimensions for Size {
    fn total_lines(&self) -> usize {
        self.rows.into()
    }
    fn screen_lines(&self) -> usize {
        self.rows.into()
    }
    fn columns(&self) -> usize {
        self.cols.into()
    }
}

#[derive(Clone, Debug, Default, PartialEq)]
pub enum Shell {
    /// Noch nicht gestartet, oder die Antwort fehlt
    #[default]
    Starting,
    Running,
    Ended(i32),
    Failed(String),
}

/// Bildschirm samt Verlauf
pub struct Screen {
    pub term: Term<Replies>,
    parser: Processor<Never>,
    filter: Filter,
    replies: Replies,
    title: String,
    pub shell: Shell,
}

impl Screen {
    pub fn new(size: Size) -> Screen {
        let replies = Replies::default();
        let config = Config { scrolling_history: HISTORY, osc52: Osc52::Disabled, kitty_keyboard: false, ..Default::default() };
        Screen { term: Term::new(config, &size, replies.clone()), parser: Processor::new(), filter: Filter::default(), replies, title: String::new(), shell: Shell::Starting }
    }

    /// Ausgaben verarbeiten; zurück kommt, was an die Shell zu antworten ist
    fn feed(&mut self, bytes: &[u8]) -> String {
        // In Stücken, damit zwischendurch aufgeräumt wird
        for part in bytes.chunks(4096) {
            let (rest, title) = self.filter.pass(part);
            self.title = title.unwrap_or_else(|| std::mem::take(&mut self.title));
            self.parser.advance(&mut self.term, &rest);
            self.drop_piles();
        }
        std::mem::take(&mut *lock(&self.replies.0))
    }

    /// Auf eine Stelle lassen sich beliebig viele Zeichen ohne Breite stapeln (Akzente). Das füllte den Speicher und wäre nicht lesbar.
    fn drop_piles(&mut self) {
        let (rows, cols) = (self.term.screen_lines(), self.term.columns());
        let grid = self.term.grid_mut();
        for row in 0..rows as i32 {
            for col in 0..cols {
                let cell: &mut Cell = &mut grid[Line(row)][Column(col)];
                if cell.zerowidth().is_some_and(|z| z.len() > 8) {
                    cell.extra = None;
                }
            }
        }
    }

    /// Ausgaben stückweise, damit das Fenster zwischendurch an den Bildschirm kommt und bedienbar bleibt
    pub fn output(screen: &Mutex<Screen>, bytes: &[u8]) -> String {
        let mut answer = String::new();
        for (n, part) in bytes.chunks(4096).enumerate() {
            answer += &lock(screen).feed(part);
            if n % 16 == 15 {
                std::thread::sleep(Duration::from_millis(1));
            }
        }
        answer.truncate(4096);
        answer
    }

    pub fn event(&mut self, event: Terminal) {
        match event {
            Terminal::Opened => self.shell = Shell::Running,
            Terminal::Output(bytes) => drop(self.feed(&bytes)),
            Terminal::Closed { exit_code } => self.shell = Shell::Ended(exit_code),
            Terminal::Error(e) => self.shell = Shell::Failed(shown_name(&e).chars().take(400).collect()),
        }
    }
}

// ---------------- Eingaben ----------------

/// Strg+Taste → Steuerzeichen
fn control(key: Key, shift: bool) -> Option<char> {
    let name = key.name();
    if let [c @ b'A'..=b'Z'] = name.as_bytes() {
        return (!shift).then_some((c - b'A' + 1) as char);
    }
    match key {
        Key::Space => Some('\0'),
        Key::OpenBracket => Some('\x1b'),
        Key::Backslash => Some('\x1c'),
        Key::CloseBracket => Some('\x1d'),
        Key::Num6 if shift => Some('\x1e'),
        Key::Minus | Key::Slash => Some('\x1f'),
        _ => None,
    }
}

/// Sondertasten, wie xterm sie schickt; gewöhnliche Zeichen kommen als Text
pub fn key_text(key: Key, m: Modifiers, mode: TermMode) -> Option<String> {
    if m.ctrl && !m.alt && let Some(c) = control(key, m.shift) {
        return Some(c.into());
    }
    let extra = 1 + m.shift as u8 + 2 * m.alt as u8 + 4 * m.ctrl as u8;
    let esc = if m.alt { "\x1b" } else { "" };
    let letter = |c: char| {
        if extra > 1 {
            format!("\x1b[1;{extra}{c}")
        } else if mode.contains(TermMode::APP_CURSOR) || matches!(c, 'P'..='S') {
            format!("\x1bO{c}")
        } else {
            format!("\x1b[{c}")
        }
    };
    let number = |n: u8| if extra > 1 { format!("\x1b[{n};{extra}~") } else { format!("\x1b[{n}~") };
    Some(match key {
        Key::Enter => format!("{esc}\r"),
        Key::Backspace => format!("{esc}{}", if m.ctrl { '\x08' } else { '\x7f' }),
        Key::Tab if m.shift => "\x1b[Z".into(),
        Key::Tab if !m.ctrl => format!("{esc}\t"),
        Key::Escape => format!("{esc}\x1b"),
        Key::ArrowUp => letter('A'),
        Key::ArrowDown => letter('B'),
        Key::ArrowRight => letter('C'),
        Key::ArrowLeft => letter('D'),
        Key::Home => letter('H'),
        Key::End => letter('F'),
        Key::Insert => number(2),
        Key::Delete => number(3),
        Key::PageUp => number(5),
        Key::PageDown => number(6),
        Key::F1 => letter('P'),
        Key::F2 => letter('Q'),
        Key::F3 => letter('R'),
        Key::F4 => letter('S'),
        Key::F5 => number(15),
        Key::F6 => number(17),
        Key::F7 => number(18),
        Key::F8 => number(19),
        Key::F9 => number(20),
        Key::F10 => number(21),
        Key::F11 => number(23),
        Key::F12 => number(24),
        _ => return None,
    })
}

/// Eingefügter Text ohne Steuerzeichen: Darin könnten Tastendrücke stecken, die man beim Kopieren nicht sieht (z. B. das Ende der
/// Klammer, mit der Shells Eingefügtes erkennen)
fn pasted(text: &str) -> String {
    text.replace("\r\n", "\n").replace('\r', "\n").chars().filter(|c| !c.is_control() || matches!(c, '\n' | '\t')).collect()
}

/// So kommt der Text bei der Shell an
fn paste_text(text: &str, mode: TermMode) -> String {
    let keys = pasted(text).replace('\n', "\r");
    if mode.contains(TermMode::BRACKETED_PASTE) { format!("\x1b[200~{keys}\x1b[201~") } else { keys }
}

// ---------------- Farben ----------------

const BACK: Color32 = Color32::from_rgb(18, 20, 27);
const FRONT: Color32 = Color32::from_rgb(222, 226, 236);
const SELECTED: Color32 = Color32::from_rgb(62, 78, 128);
const BASIC: [(u8, u8, u8); 16] = [
    (58, 62, 76),
    (240, 98, 98),
    (110, 204, 122),
    (226, 190, 98),
    (110, 158, 250),
    (204, 134, 240),
    (92, 204, 212),
    (206, 210, 222),
    (124, 130, 150),
    (255, 138, 138),
    (146, 230, 156),
    (246, 214, 132),
    (150, 188, 255),
    (224, 168, 252),
    (134, 230, 236),
    (250, 251, 255),
];

fn indexed(n: u8) -> Color32 {
    match n {
        0..16 => Color32::from_rgb(BASIC[n as usize].0, BASIC[n as usize].1, BASIC[n as usize].2),
        16..232 => {
            let n = n - 16;
            let part = |v: u8| if v == 0 { 0 } else { 55 + 40 * v };
            Color32::from_rgb(part(n / 36), part(n / 6 % 6), part(n % 6))
        }
        _ => Color32::from_gray(8 + 10 * (n - 232)),
    }
}

fn color(c: Color) -> Color32 {
    let named = |n: NamedColor| match n as usize {
        i @ 0..16 => indexed(i as u8),
        i if i == NamedColor::Background as usize => BACK,
        i if (NamedColor::DimBlack as usize..=NamedColor::DimWhite as usize).contains(&i) => indexed((i - NamedColor::DimBlack as usize) as u8).gamma_multiply(0.7),
        _ => FRONT,
    };
    match c {
        Color::Named(n) => named(n),
        Color::Indexed(n) => indexed(n),
        Color::Spec(rgb) => Color32::from_rgb(rgb.r, rgb.g, rgb.b),
    }
}

/// (Schrift, Grund) einer Zelle
fn colors(cell: &Cell) -> (Color32, Color32) {
    let bright = match cell.fg {
        // Fett heißt seit jeher auch heller
        Color::Named(n) if cell.flags.contains(Flags::BOLD) && (n as usize) < 8 => Color::Named(n.to_bright()),
        c => c,
    };
    let (mut fg, mut bg) = (color(bright), color(cell.bg));
    if cell.flags.contains(Flags::INVERSE) {
        std::mem::swap(&mut fg, &mut bg);
    }
    if cell.flags.contains(Flags::DIM) {
        fg = fg.lerp_to_gamma(bg, 0.35);
    }
    if cell.flags.contains(Flags::HIDDEN) {
        fg = bg;
    }
    (fg, bg)
}

// ---------------- Fenster ----------------

pub struct TerminalWindow {
    link: Link,
    screen: Arc<Mutex<Screen>>,
    size: Size,
    /// Größe, die das Gerät kennt
    told: Option<Size>,
    font: f32,
    /// Bruchteile von Zeilen beim Rollen
    wheel: f32,
    /// Text, der auf ein Ja wartet
    paste: Option<String>,
    notice: Option<&'static str>,
    connected: bool,
}

impl TerminalWindow {
    pub fn new(cc: &eframe::CreationContext<'_>, params: Params) -> Self {
        let ctx = &cc.egui_ctx;
        setup_style(ctx);
        Look::load().apply_to_window(cc);
        // Strg+Plus/Minus ändert hier die Schrift des Terminals
        ctx.options_mut(|o| o.zoom_with_keyboard = false);
        let link = Link::new(ctx, params);
        let size = Size { rows: 24, cols: 80 };
        TerminalWindow { link, screen: Arc::new(Mutex::new(Screen::new(size))), size, told: None, font: 14.0, wheel: 0.0, paste: None, notice: None, connected: false }
    }

    /// Shell starten, mit leerem Bildschirm
    fn open(&mut self) {
        let Ok(v) = &self.link.viewer else { return };
        // Ein eigener Bildschirm je Shell: Späte Ausgaben der alten landen nicht mehr hier
        self.screen = Arc::new(Mutex::new(Screen::new(self.size)));
        let (screen, write) = (self.screen.clone(), v.terminal_writer());
        v.set_terminal(Arc::new(move |event| {
            if let Terminal::Output(bytes) = event {
                let answer = Screen::output(&screen, &bytes);
                if !answer.is_empty() {
                    write(answer);
                }
            } else {
                lock(&screen).event(event);
            }
        }));
        v.open_terminal(self.size.rows, self.size.cols);
        self.told = Some(self.size);
        self.notice = None;
    }

    /// Tasten und Eingefügtes an die Shell
    fn send(&self, text: String) {
        let mut s = lock(&self.screen);
        if s.shell != Shell::Running {
            return;
        }
        s.term.selection = None;
        s.term.scroll_display(Scroll::Bottom);
        drop(s);
        if let Ok(v) = &self.link.viewer {
            v.terminal_input(text);
        }
    }

    fn copy(&self, ctx: &egui::Context) -> bool {
        let mut s = lock(&self.screen);
        let text = s.term.selection_to_string().filter(|t| !t.is_empty());
        s.term.selection = None;
        drop(s);
        let any = text.is_some();
        if let Some(t) = text {
            ctx.copy_text(t);
        }
        any
    }

    fn paste(&mut self, text: &str) {
        let text = pasted(text);
        if text.len() > MAX_PASTE {
            self.notice = Some("Der Text ist zum Einfügen zu lang (mehr als 1 MB).");
        } else if text.contains('\n') {
            self.paste = Some(text);
        } else if !text.is_empty() {
            self.paste_now(&text);
        }
    }

    fn paste_now(&self, text: &str) {
        let mode = *lock(&self.screen).term.mode();
        self.send(paste_text(text, mode));
    }

    fn paste_clipboard(&mut self) {
        match arboard::Clipboard::new().and_then(|mut c| c.get_text()) {
            Ok(t) => self.paste(&t),
            Err(_) => self.notice = Some("In der Zwischenablage ist kein Text."),
        }
    }

    fn keys(&mut self, ctx: &egui::Context) {
        let events = ctx.input(|i| i.events.clone());
        let alt = ctx.input(|i| i.modifiers.alt);
        for e in events {
            match e {
                egui::Event::Text(t) | egui::Event::Ime(egui::ImeEvent::Commit(t)) => self.send(if alt { format!("\x1b{t}") } else { t }),
                egui::Event::Copy => {
                    if !self.copy(ctx) {
                        self.send("\x03".into());
                    }
                }
                egui::Event::Cut => self.send("\x18".into()),
                egui::Event::Paste(t) => self.paste(&t),
                egui::Event::Key { key, pressed: true, modifiers: m, .. } => self.key(ctx, key, m),
                _ => {}
            }
            // Was nach dem Einfügen noch in der Schlange steht, gilt der Nachfrage und nicht der Shell
            if self.paste.is_some() {
                break;
            }
        }
    }

    fn key(&mut self, ctx: &egui::Context, key: Key, m: Modifiers) {
        let page = self.size.rows.max(2) as i32 - 1;
        match key {
            Key::C if m.ctrl && m.shift => drop(self.copy(ctx)),
            Key::V if m.ctrl && m.shift => self.paste_clipboard(),
            Key::Insert if m.shift => self.paste_clipboard(),
            Key::PageUp if m.shift => lock(&self.screen).term.scroll_display(Scroll::Delta(page)),
            Key::PageDown if m.shift => lock(&self.screen).term.scroll_display(Scroll::Delta(-page)),
            Key::Plus | Key::Equals if m.ctrl => self.zoom(1.0),
            Key::Minus if m.ctrl && !m.shift => self.zoom(-1.0),
            Key::Num0 if m.ctrl => self.font = 14.0,
            _ => {
                let mode = *lock(&self.screen).term.mode();
                if let Some(t) = key_text(key, m, mode) {
                    self.send(t);
                }
            }
        }
    }

    fn zoom(&mut self, by: f32) {
        self.font = (self.font + by).clamp(*FONT_SIZES.start(), *FONT_SIZES.end());
    }

    fn toolbar(&mut self, ui: &mut egui::Ui, s: &Status) {
        let p = palette(ui);
        ui.allocate_ui_with_layout(egui::vec2(ui.available_width(), 34.0), egui::Layout::right_to_left(egui::Align::Center), |ui| {
            if danger_button(ui, "Trennen").aid("btnDisconnect").clicked() {
                self.link.closing = true;
            }
            ui.add_enabled_ui(lock(&self.screen).shell == Shell::Running && self.connected, |ui| {
                if icon_button(ui, Icon::Clipboard, "Einfügen (Strg+V)").aid("btnPaste").clicked() {
                    self.paste_clipboard();
                }
            });
            if icon_button(ui, Icon::Copy, "Auswahl kopieren (Strg+C)").aid("btnCopy").clicked() {
                self.copy(ui.ctx());
            }
            self.link.heading(ui, s);
        });
        if let Some(n) = self.notice {
            ui.colored_label(p.err, n).aid("lblNotice");
        }
    }

    fn screen_ui(&mut self, ui: &mut egui::Ui) {
        let font = FontId::monospace(self.font);
        // Auf ganze Bildpunkte gerundet, sonst blieben Fugen zwischen den Zellen
        let ppp = ui.ctx().pixels_per_point();
        let round = |v: f32| (v * ppp).round().max(1.0) / ppp;
        let cell = ui.ctx().fonts_mut(|f| egui::vec2(round(f.glyph_width(&font, 'M')), round(f.row_height(&font))));
        let (rect, r) = ui.allocate_exact_size(ui.available_size(), egui::Sense::click_and_drag());
        let r = r.aid("paneTerminal");
        let room = rect.shrink(MARGIN);
        let count = |v: f32, max: f32| (v / 1.0).floor().clamp(2.0, max) as u16;
        self.size = Size { rows: count(room.height() / cell.y, 300.0), cols: count(room.width() / cell.x, 500.0) };
        if self.told.is_none() {
            self.open();
        }
        if self.told != Some(self.size) {
            lock(&self.screen).term.resize(self.size);
            // Beim Ziehen am Rand nicht jede Zwischengröße schicken
            if !ui.input(|i| i.pointer.any_down()) && let Ok(v) = &self.link.viewer {
                v.resize_terminal(self.size.rows, self.size.cols);
                self.told = Some(self.size);
            }
        }
        if self.paste.is_none() && (r.clicked() || ui.memory(|m| m.focused().is_none())) {
            r.request_focus();
        }
        if r.has_focus() && self.paste.is_none() {
            let all = egui::EventFilter { tab: true, horizontal_arrows: true, vertical_arrows: true, escape: true };
            ui.memory_mut(|m| m.set_focus_lock_filter(r.id, all));
            self.keys(&ui.ctx().clone());
        }
        self.mouse(ui, &r, room, cell);
        let s = lock(&self.screen);
        let cursor = paint(ui, &s.term, rect, room, cell, &font, r.has_focus() && s.shell == Shell::Running);
        r.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Unknown, true, "Terminal"));
        if r.has_focus() {
            let should_interrupt_composition = false;
            ui.output_mut(|o| o.ime = Some(egui::output::IMEOutput { purpose: egui::IMEPurpose::Terminal, rect, cursor_rect: cursor, should_interrupt_composition }));
        }
    }

    fn mouse(&mut self, ui: &egui::Ui, r: &egui::Response, room: egui::Rect, cell: egui::Vec2) {
        let mut s = lock(&self.screen);
        if let Some(pos) = r.interact_pointer_pos() {
            let at = (pos - room.min) / cell;
            let row = (at.y.max(0.0) as usize).min(self.size.rows as usize - 1);
            let col = (at.x.max(0.0) as usize).min(self.size.cols as usize - 1);
            let point = viewport_to_point(s.term.grid().display_offset(), Point::new(row, Column(col)));
            let side = if at.x.fract() < 0.5 { Side::Left } else { Side::Right };
            let kind = if r.triple_clicked() { Some(SelectionType::Lines) } else if r.double_clicked() { Some(SelectionType::Semantic) } else { None };
            if let Some(kind) = kind {
                s.term.selection = Some(Selection::new(kind, point, side));
            } else if r.drag_started_by(egui::PointerButton::Primary) {
                s.term.selection = Some(Selection::new(SelectionType::Simple, point, side));
            } else if r.dragged_by(egui::PointerButton::Primary) {
                if let Some(sel) = &mut s.term.selection {
                    sel.update(point, side);
                }
                // Über den Rand hinaus gezogen: weiterblättern
                let over = if pos.y < room.top() { 1 } else if pos.y > room.bottom() { -1 } else { 0 };
                if over != 0 {
                    s.term.scroll_display(Scroll::Delta(over));
                    ui.ctx().request_repaint();
                }
            } else if r.clicked() {
                s.term.selection = None;
            }
        }
        let selected = s.term.selection.as_ref().is_some_and(|x| !x.is_empty());
        let mode = *s.term.mode();
        drop(s);
        let mut lines = 0;
        if r.contains_pointer() {
            for e in ui.input(|i| i.events.clone()) {
                if let egui::Event::MouseWheel { unit, delta, modifiers, .. } = e {
                    if modifiers.ctrl {
                        self.zoom(delta.y.signum());
                        continue;
                    }
                    self.wheel += match unit {
                        egui::MouseWheelUnit::Line => delta.y * 3.0,
                        egui::MouseWheelUnit::Point => delta.y / cell.y,
                        egui::MouseWheelUnit::Page => delta.y * self.size.rows as f32,
                    }
                    .clamp(-300.0, 300.0);
                }
            }
            lines = self.wheel.trunc() as i32;
            self.wheel -= lines as f32;
        }
        if lines != 0 {
            if mode.contains(TermMode::ALT_SCREEN) {
                // Programme wie less und vim haben keinen Verlauf; das Rad wirkt dort wie die Pfeiltasten
                let key = if lines > 0 { Key::ArrowUp } else { Key::ArrowDown };
                self.send(key_text(key, Modifiers::NONE, mode).unwrap_or_default().repeat(lines.unsigned_abs() as usize));
            } else {
                lock(&self.screen).term.scroll_display(Scroll::Delta(lines));
            }
        }
        r.context_menu(|ui| {
            if ui.add_enabled(selected, egui::Button::new("Kopieren").shortcut_text("Strg+C")).clicked() {
                self.copy(ui.ctx());
            }
            if ui.add(egui::Button::new("Einfügen").shortcut_text("Strg+V")).clicked() {
                self.paste_clipboard();
            }
            ui.separator();
            if ui.button("Alles auswählen").clicked() {
                let mut s = lock(&self.screen);
                let (top, bottom, last) = (s.term.topmost_line(), s.term.bottommost_line(), s.term.last_column());
                let mut all = Selection::new(SelectionType::Simple, Point::new(top, Column(0)), Side::Left);
                all.update(Point::new(bottom, last), Side::Right);
                s.term.selection = Some(all);
            }
        });
    }

    fn dialogs(&mut self, ctx: &egui::Context) {
        if let Some(text) = &self.paste {
            let answer = paste_dialog(ctx, text);
            if let Some(yes) = answer {
                let text = self.paste.take().unwrap_or_default();
                if yes {
                    self.paste_now(&text);
                }
            }
            return;
        }
        let shell = lock(&self.screen).shell.clone();
        let (title, text) = match &shell {
            Shell::Ended(0) => ("Shell beendet", "Die Shell am Gerät wurde beendet.".to_string()),
            Shell::Ended(code) => ("Shell beendet", format!("Die Shell am Gerät wurde beendet (Rückgabewert {code}).")),
            Shell::Failed(e) => ("Terminal nicht möglich", format!("Meldung des Geräts: {e}")),
            _ => return,
        };
        let answer = modal(ctx, "shell", 440.0, title, |ui| {
            ui.label(text).aid("lblMessageText");
            let mut answer = None;
            footer(ui, |ui| {
                if ui.button("Schließen").aid("btnClose").clicked() || escape_pressed(ctx) {
                    answer = Some(false);
                }
                if primary_button(ui, "Neue Shell").aid("btnNewShell").clicked() {
                    answer = Some(true);
                }
            });
            answer
        });
        match answer {
            Some(true) => self.open(),
            Some(false) => self.link.closing = true,
            None => {}
        }
    }
}

fn paste_dialog(ctx: &egui::Context, text: &str) -> Option<bool> {
    let lines = text.lines().count();
    modal(ctx, "paste", 560.0, "Mehrere Zeilen einfügen?", |ui| {
        ui.label(if lines == 1 { "Der Text endet mit einem Zeilenumbruch. Die Shell führt ihn sofort aus.".into() } else { format!("Der Text hat {lines} Zeilen. Die Shell führt womöglich jede davon sofort aus.") });
        inset(ui).show(ui, |ui| {
            ui.set_width(ui.available_width());
            egui::ScrollArea::vertical().max_height(240.0).show(ui, |ui| {
                for line in text.lines().take(200) {
                    ui.label(RichText::new(shown_name(&line.replace('\t', "    "))).monospace());
                }
                if lines > 200 {
                    ui.label(RichText::new(format!("… und {} weitere Zeilen", lines - 200)).color(muted(ui)));
                }
            });
        });
        let mut answer = None;
        footer(ui, |ui| {
            if primary_button(ui, "Abbrechen").aid("btnCancel").clicked() || escape_pressed(ctx) {
                answer = Some(false);
            }
            if ui.button("Einfügen").aid("btnConfirmPaste").clicked() {
                answer = Some(true);
            }
        });
        answer
    })
}

/// Zeichnet den sichtbaren Ausschnitt; gibt die Stelle des Cursors zurück
fn paint(ui: &egui::Ui, term: &Term<Replies>, all: egui::Rect, room: egui::Rect, cell: egui::Vec2, font: &FontId, active: bool) -> egui::Rect {
    let painter = ui.painter().with_clip_rect(all.intersect(ui.clip_rect()));
    painter.rect_filled(all, 0, BACK);
    let content = term.renderable_content();
    let offset = content.display_offset as i32;
    let place = |point: Point| room.min + egui::vec2(point.column.0 as f32 * cell.x, (point.line.0 + offset) as f32 * cell.y);
    let mut run = Run::default();
    let selection = content.selection;
    for i in content.display_iter {
        let c = i.cell;
        if c.flags.intersects(Flags::WIDE_CHAR_SPACER | Flags::LEADING_WIDE_CHAR_SPACER) {
            continue;
        }
        let at = place(i.point);
        let wide = if c.flags.contains(Flags::WIDE_CHAR) { 2.0 } else { 1.0 };
        let rect = egui::Rect::from_min_size(at, egui::vec2(cell.x * wide, cell.y));
        let (fg, mut bg) = colors(c);
        if selection.is_some_and(|s| s.contains(i.point)) {
            bg = SELECTED;
        }
        if bg != BACK {
            painter.rect_filled(rect, 0, bg);
        }
        let style = (fg, c.flags & (Flags::ITALIC | Flags::ALL_UNDERLINES | Flags::STRIKEOUT));
        // ASCII passt genau ins Raster und wird am Stück gesetzt; alles andere einzeln, damit nichts verrutscht
        let plain = c.c.is_ascii() && c.zerowidth().is_none();
        if !plain || run.style != style || run.next != (i.point.line.0, i.point.column.0) {
            run.flush(&painter, font, cell);
        }
        if run.text.is_empty() {
            (run.at, run.style) = (at, style);
        }
        run.text.push(if c.c.is_control() { ' ' } else { c.c });
        run.text.extend(c.zerowidth().into_iter().flatten());
        run.next = (i.point.line.0, i.point.column.0 + 1);
        if !plain {
            run.flush(&painter, font, cell);
        }
    }
    run.flush(&painter, font, cell);
    let cursor = egui::Rect::from_min_size(place(content.cursor.point), cell);
    if offset == 0 || cursor.max.y <= room.bottom() + 1.0 {
        let under = &term.grid()[content.cursor.point];
        match content.cursor.shape {
            CursorShape::Hidden => {}
            _ if !active => drop(painter.rect_stroke(cursor, 0, egui::Stroke::new(1.0, FRONT), egui::StrokeKind::Inside)),
            CursorShape::Underline => drop(painter.rect_filled(cursor.with_min_y(cursor.max.y - 2.0), 0, FRONT)),
            CursorShape::Beam => drop(painter.rect_filled(cursor.with_max_x(cursor.min.x + 2.0), 0, FRONT)),
            _ => {
                painter.rect_filled(cursor, 0, FRONT);
                if !under.c.is_control() {
                    painter.text(cursor.min, egui::Align2::LEFT_TOP, under.c, font.clone(), BACK);
                }
            }
        }
    }
    // Wo man im Verlauf steht
    let history = term.grid().history_size();
    if history > 0 && offset > 0 {
        let whole = history as f32 + term.screen_lines() as f32;
        let height = (all.height() * term.screen_lines() as f32 / whole).max(24.0);
        let top = all.top() + (all.height() - height) * (history as f32 - offset as f32) / history as f32;
        painter.rect_filled(egui::Rect::from_min_size(egui::pos2(all.right() - 7.0, top), egui::vec2(5.0, height)), 3, Color32::from_gray(120));
    }
    cursor
}

/// Zeichen gleicher Farbe und Art hintereinander
struct Run {
    text: String,
    at: egui::Pos2,
    style: (Color32, Flags),
    /// (Zeile, Spalte), an der es weiterginge
    next: (i32, usize),
}

impl Default for Run {
    fn default() -> Self {
        Run { text: String::new(), at: egui::Pos2::ZERO, style: (FRONT, Flags::empty()), next: (0, 0) }
    }
}

impl Run {
    fn flush(&mut self, painter: &egui::Painter, font: &FontId, cell: egui::Vec2) {
        let text = std::mem::take(&mut self.text);
        let (color, flags) = self.style;
        let line = egui::Stroke::new(1.0, color);
        let underline = if flags.intersects(Flags::ALL_UNDERLINES) { line } else { egui::Stroke::NONE };
        let strikethrough = if flags.contains(Flags::STRIKEOUT) { line } else { egui::Stroke::NONE };
        if text.is_empty() || text.trim().is_empty() && flags.is_empty() {
            return;
        }
        let width = font_width(painter, font);
        let format = egui::TextFormat { font_id: font.clone(), color, italics: flags.contains(Flags::ITALIC), underline, strikethrough, extra_letter_spacing: cell.x - width, ..Default::default() };
        let mut job = egui::text::LayoutJob::single_section(text, format);
        job.wrap.max_width = f32::INFINITY;
        job.break_on_newline = false;
        painter.galley(self.at, painter.layout_job(job), color);
    }
}

fn font_width(painter: &egui::Painter, font: &FontId) -> f32 {
    painter.ctx().fonts_mut(|f| f.glyph_width(font, 'M'))
}

impl eframe::App for TerminalWindow {
    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        let ctx = ui.ctx().clone();
        let p = palette(ui);
        let s = self.link.status();
        let ready = self.link.ready(&ctx, &s);
        if !ready {
            // Nach dem Wiederverbinden gibt es eine neue Shell
            self.told = None;
            self.paste = None;
        }
        self.connected = ready;
        egui::Panel::top("leiste").frame(egui::Frame::new().fill(p.surface).inner_margin(egui::Margin::symmetric(12, 7))).show(ui, |ui| self.toolbar(ui, &s));
        let title = lock(&self.screen).title.clone();
        if ready && !title.is_empty() {
            // Den Titel setzt die Shell; im Fenstertitel stünde er wie unser eigener
            egui::Panel::bottom("titel").frame(egui::Frame::new().fill(p.surface).inner_margin(egui::Margin::symmetric(12, 4))).show(ui, |ui| {
                ui.add(egui::Label::new(RichText::new(format!("Shell: {title}")).size(12.5).color(p.muted)).truncate()).aid("lblShellTitle");
            });
        }
        egui::CentralPanel::no_frame().frame(egui::Frame::new().fill(if ready { BACK } else { p.bg })).show(ui, |ui| if ready { self.screen_ui(ui) } else { self.link.wait(ui, &s) });
        if !self.link.closing {
            self.link.dialogs(&ctx, &s);
            if ready {
                self.dialogs(&ctx);
            }
        }
        if self.link.closing {
            self.link.close();
            ctx.send_viewport_cmd(egui::ViewportCommand::Close);
        } else if ready {
            ctx.request_repaint_after(Duration::from_millis(1000));
        }
    }

    fn on_exit(&mut self, _gl: Option<&eframe::glow::Context>) {
        // Drop schließt die Verbindung
        self.link.viewer = Err(String::new());
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn screen(rows: u16, cols: u16) -> Screen {
        Screen::new(Size { rows, cols })
    }

    fn line(s: &Screen, row: i32) -> String {
        let last = s.term.last_column();
        s.term.bounds_to_string(Point::new(Line(row), Column(0)), Point::new(Line(row), last)).trim_end().to_string()
    }

    #[test]
    fn output_is_interpreted() {
        let mut s = screen(5, 20);
        assert_eq!(s.feed("eins\r\n\x1b[31mrot\x1b[0m\x1b[4;3Hda äöü".as_bytes()), "");
        assert_eq!((line(&s, 0), line(&s, 1), line(&s, 3)), ("eins".into(), "rot".into(), "  da äöü".into()));
        assert_eq!(colors(&s.term.grid()[Point::new(Line(1), Column(0))]).0, indexed(1));
        assert_eq!(s.feed(b"\x1b[6n"), "\x1b[4;9R", "Frage nach der Stelle des Cursors");
    }

    #[test]
    fn the_device_cannot_touch_clipboard_links_or_colours() {
        let mut s = screen(5, 40);
        let answer = s.feed(b"a\x1b]52;c;Z2VoZWlt\x07b\x1b]52;c;?\x07c\x1b]8;;https://x.example\x1b\\d\x1b]8;;\x1b\\e\x1b]4;1;?\x07\x1b]10;?\x07f");
        assert_eq!((line(&s, 0), answer), ("abcdef".into(), String::new()));
        assert!(s.term.grid()[Point::new(Line(0), Column(3))].hyperlink().is_none());
        // auch zerstückelt und mit eingestreuten Steuerzeichen
        for b in b"\x1b\x00]52;c;Z2VoZWlt\x1b\\g" {
            s.feed(&[*b]);
        }
        assert_eq!(line(&s, 0), "abcdefg");
        // Bytes ab 0x80 beenden im Parser keine Folge, dürfen also auch den Filter nicht täuschen
        s.feed(b"\x1b\x80]52;c;Z2VoZWlt\x07h\x1b[\x80\x1b]52;c;Z2VoZWlt\x07i");
        assert_eq!(line(&s, 0), "abcdefghi");
    }

    #[test]
    fn title_is_short_and_clean() {
        let mut s = screen(5, 40);
        s.feed(format!("\x1b]0;{}\u{202e}x\x07", "ä").as_bytes());
        assert_eq!(s.title, "ä\u{fffd}x");
        s.feed(format!("\x1b]2;{}\x07ok", "y".repeat(5000)).as_bytes());
        assert_eq!((s.title.len(), line(&s, 0)), (80, "ok".into()));
    }

    #[test]
    fn memory_stays_bounded() {
        let mut s = screen(5, 40);
        s.feed(&b"\x1b]0;".iter().copied().chain(std::iter::repeat_n(b'x', 1_000_000)).collect::<Vec<_>>());
        assert!(s.filter.text.len() <= Filter::MAX);
        s.feed(b"\x07a");
        s.feed("\u{301}".repeat(100_000).as_bytes());
        assert!(s.term.grid()[Point::new(Line(0), Column(0))].zerowidth().is_none_or(|z| z.len() <= 8));
        s.feed("zeile\r\n".repeat(HISTORY * 3).as_bytes());
        assert_eq!(s.term.grid().history_size(), HISTORY);
        assert!(s.feed(&b"\x1b[6n".repeat(10_000)).len() <= 4096 * 40);
        // Wiederholen: nie Akzente, und nie beliebig viele
        let mut s = screen(5, 40);
        s.feed("x\u{301}\x1b[65535b".as_bytes());
        assert_eq!(s.term.grid()[Point::new(Line(0), Column(1))].c, ' ');
        s.feed(b"\x1b[2J\x1b[Hy\x1b[65535b");
        assert!(s.term.grid().history_size() <= Filter::MAX_REPEAT / 40);
        s.feed(b"\x1b[2J\x1b[Hz\x1b[3b.");
        assert_eq!(line(&s, 0), "zzzz.");
        // „warte mit dem Zeichnen“ hält nichts zurück
        s.feed(b"\x1b[2J\x1b[H\x1b[?2026hda");
        assert_eq!(line(&s, 0), "da");
    }

    #[test]
    fn keys_like_xterm() {
        let k = |key, m, mode| key_text(key, m, mode).unwrap_or_default();
        let none = TermMode::empty();
        assert_eq!(k(Key::ArrowUp, Modifiers::NONE, none), "\x1b[A");
        assert_eq!(k(Key::ArrowUp, Modifiers::NONE, TermMode::APP_CURSOR), "\x1bOA");
        assert_eq!(k(Key::ArrowRight, Modifiers::CTRL, TermMode::APP_CURSOR), "\x1b[1;5C");
        assert_eq!(k(Key::D, Modifiers::CTRL, none), "\x04");
        assert_eq!(k(Key::Enter, Modifiers::NONE, none), "\r");
        assert_eq!(k(Key::Tab, Modifiers::SHIFT, none), "\x1b[Z");
        assert_eq!(k(Key::F1, Modifiers::NONE, none), "\x1bOP");
        assert_eq!(k(Key::F5, Modifiers::NONE, none), "\x1b[15~");
        assert_eq!(k(Key::Delete, Modifiers::NONE, none), "\x1b[3~");
        assert_eq!(key_text(Key::A, Modifiers::NONE, none), None, "Buchstaben kommen als Text");
    }

    #[test]
    fn pasted_text_cannot_press_keys() {
        assert_eq!(pasted("a\x1b[201~b\u{9b}c\r\nd\te\x03"), "a[201~bc\nd\te");
        assert_eq!(paste_text("a\nb", TermMode::empty()), "a\rb");
        assert_eq!(paste_text("a\x1b[201~\nb", TermMode::BRACKETED_PASTE), "\x1b[200~a[201~\rb\x1b[201~");
    }

    #[test]
    fn errors_and_end_are_kept() {
        let mut s = screen(5, 20);
        s.event(Terminal::Opened);
        assert_eq!(s.shell, Shell::Running);
        s.event(Terminal::Closed { exit_code: 3 });
        assert_eq!(s.shell, Shell::Ended(3));
        s.event(Terminal::Error("x\u{202e}".repeat(1000)));
        assert!(matches!(&s.shell, Shell::Failed(e) if e.chars().count() == 400 && !e.contains('\u{202e}')));
    }
}
