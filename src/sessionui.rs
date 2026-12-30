//! Fenster einer eingebauten RustDesk-Sitzung (eigener Prozess, siehe `rmcore::session`): Bild, Maus, Tastatur, Kennwortabfrage
//! und Meldungen. Alles, was mit der Verbindung zu tun hat, steckt in `rm_kern::viewer`; hier ist nur die Oberfläche.

use crate::anmeldung::{Link, viewport};
use crate::dateien::{self, FileWindow};
use crate::fernbild::{self, BAR_FIRST, Remote, View, ZOOMS, event_loop};
use crate::terminal::{self, TerminalWindow};
use crate::widgets::*;
use eframe::egui::{self, Color32, RichText, TextureOptions};
use rm_kern::viewer::{self, Frame, Phase, Rect, Status, Viewer};
use rmcore::session::{CORE_NAME, Kind, Params};
use std::time::{Duration, Instant};

const START: [f32; 2] = [1280.0, 800.0];
const MIN: [f32; 2] = [640.0, 380.0];

/// Startet das Sitzungsfenster; die Angaben kommen über die Standardeingabe
pub fn run() {
    let Some(params) = Params::read() else {
        rfd::MessageDialog::new()
            .set_title(APP_NAME)
            .set_description("Das Sitzungsfenster wird vom Remote Manager selbst geöffnet: dort eine RustDesk-Verbindung starten.")
            .set_level(rfd::MessageLevel::Info)
            .show();
        return;
    };
    rmcore::session::take_output();
    // vor jedem Zugriff des Kerns auf seine Einstellungen: eigener Name, eigener Ordner, nie der öffentliche Server
    if let Err(e) = viewer::prepare(CORE_NAME) {
        rfd::MessageDialog::new().set_title(APP_NAME).set_description(e).set_level(rfd::MessageLevel::Error).show();
        return;
    }
    let kind = params.kind;
    let (size, min) = match kind {
        Kind::Screen => (START, MIN),
        Kind::Files => (dateien::START, dateien::MIN),
        Kind::Terminal => (terminal::START, terminal::MIN),
    };
    // Nur das Bild braucht X11, weil es die Tastatur übernimmt
    let event_loop_builder = if kind == Kind::Screen { event_loop(false) } else { None };
    let options = eframe::NativeOptions { viewport: viewport(&params, size, min), event_loop_builder, ..Default::default() };
    let result = eframe::run_native("remote-manager-integriert-sitzung", options, Box::new(move |cc| Ok(match kind {
        Kind::Screen => Box::new(SessionWindow::new(cc, params)) as Box<dyn eframe::App>,
        Kind::Files => Box::new(FileWindow::new(cc, params)),
        Kind::Terminal => Box::new(TerminalWindow::new(cc, params)),
    })));
    if let Err(e) = result {
        let hint = if cfg!(target_os = "linux") && kind == Kind::Screen { "\n\nRustDesk-Sitzungen brauchen X11; unter Wayland muss dafür XWayland installiert sein." } else { "" };
        let text = format!("Das Sitzungsfenster konnte nicht geöffnet werden: {e}{hint}");
        rfd::MessageDialog::new().set_title(APP_NAME).set_description(text).set_level(rfd::MessageLevel::Error).show();
    }
}

// ---------------- Rechnen ----------------

fn display_label(number: usize, d: &Rect) -> String {
    format!("Bildschirm {} · {} × {}", number + 1, d.w, d.h)
}

// ---------------- Fenster ----------------

struct SessionWindow {
    link: Link,
    view: View,
    /// Kennung des Mauszeigers, der gerade gezeigt wird
    cursor: Option<String>,
    notice: Option<String>,
    /// Das Gerät schickt Bilder, die größer sind, als die Grafikkarte sie zeigen kann
    too_large: bool,
    /// Ergebnis von „Zwischenablage schicken“: (Text, Fehler?, seit wann)
    told: Option<(String, bool, Instant)>,
}

impl SessionWindow {
    fn new(cc: &eframe::CreationContext<'_>, params: Params) -> Self {
        let ctx = &cc.egui_ctx;
        setup_style(ctx);
        Look::load().apply_to_window(cc);
        // Strg+Plus/Minus gehören der Gegenstelle
        ctx.options_mut(|o| o.zoom_with_keyboard = false);
        SessionWindow { link: Link::new(ctx, params), view: View::new(true), cursor: None, notice: None, too_large: false, told: None }
    }

    fn take_image(&mut self, ctx: &egui::Context) {
        let Ok(v) = &self.link.viewer else { return };
        if let Some(f) = v.take_frame() {
            let most = ctx.input(|i| i.max_texture_side);
            self.too_large = f.width.max(f.height) > most;
            if !self.too_large && f.width > 0 && f.height > 0 && f.rgba.len() == f.width * f.height * 4 {
                self.view.size = egui::vec2(f.width as f32, f.height as f32);
                let image = color_image(&f);
                match &mut self.view.texture {
                    Some(t) => t.set(image, TextureOptions::LINEAR),
                    None => self.view.texture = Some(ctx.load_texture("fernbild", image, TextureOptions::LINEAR)),
                }
            }
            v.recycle(f);
        }
        if let Some(c) = v.cursor() {
            if self.cursor.as_ref().is_none_or(|id| *id != c.id) && c.width.max(c.height) <= 512 && c.width > 0 && c.height > 0 && c.rgba.len() == c.width * c.height * 4 {
                let image = egui::ColorImage::from_rgba_unmultiplied([c.width, c.height], &c.rgba);
                let t = ctx.load_texture("fernzeiger", image, TextureOptions::LINEAR);
                self.view.cursor = Some((t, egui::vec2(c.hot_x as f32, c.hot_y as f32)));
                self.cursor = Some(c.id.clone());
            }
        }
    }

    fn toolbar(&mut self, ui: &mut egui::Ui, s: &Status) {
        let p = palette(ui);
        // feste Höhe, damit alles auf einer Mittellinie sitzt
        ui.allocate_ui_with_layout(egui::vec2(ui.available_width(), 34.0), egui::Layout::right_to_left(egui::Align::Center), |ui| {
            ui.spacing_mut().item_spacing.x = 8.0;
            let running = s.phase == Phase::Running;
            {
                if danger_button(ui, "Trennen").aid("btnDisconnect").clicked() {
                    self.link.closing = true;
                }
                if self.view.fullscreen {
                    if icon_button(ui, Icon::Window, "Vollbild beenden (F11, solange der Zeiger auf dieser Leiste steht)").aid("btnFullscreen").clicked() {
                        self.set_fullscreen(ui.ctx(), false);
                    }
                    if icon_button(ui, Icon::Minimize, "Minimieren").aid("btnMinimize").clicked() {
                        self.leave();
                        ui.ctx().send_viewport_cmd(egui::ViewportCommand::Minimized(true));
                    }
                } else if icon_button(ui, Icon::Fullscreen, "Vollbild (F11, solange der Zeiger nicht über dem Bild steht)").aid("btnFullscreen").clicked() {
                    self.set_fullscreen(ui.ctx(), true);
                }
                if let Ok(v) = &self.link.viewer {
                    let (on, tip) = clipboard_state(v.clipboard(), s);
                    ui.add_enabled_ui(running && s.may_control && s.may_clipboard, |ui| {
                        let r = icon_toggle(ui, Icon::Clipboard, on, tip).aid("chkClipboard");
                        set_item(&r, on);
                        if r.clicked() {
                            v.set_clipboard(!on);
                        }
                        let tip = "Text der Zwischenablage jetzt ans Gerät schicken – auch ein Kennwort aus einem Passwortmanager, das der laufende Abgleich auslässt";
                        if icon_button(ui, Icon::Key, tip).aid("btnSendClipboard").clicked() {
                            self.told = Some(match v.send_clipboard_text() {
                                Ok(()) => ("Text ist in der Zwischenablage des Geräts.".into(), false, Instant::now()),
                                Err(e) => (e, true, Instant::now()),
                            });
                        }
                    });
                }
                ui.add_enabled_ui(running && s.may_control, |ui| {
                    if ui.button("Strg+Alt+Entf").aid("btnCtrlAltDel").on_hover_text("Tastenkombination an das Gerät schicken").clicked() {
                        if let Ok(v) = &self.link.viewer {
                            v.ctrl_alt_del();
                        }
                    }
                });
                let zoom = egui::ComboBox::from_id_salt("zoom").width(118.0).selected_text(self.view.zoom.label()).show_ui(ui, |ui| {
                    for z in ZOOMS {
                        ui.selectable_value(&mut self.view.zoom, z, z.label());
                    }
                });
                zoom.response.aid("cmbZoom").on_hover_text("Größe des Bildes");
                if running && s.displays.len() > 1 {
                    self.pick_display(ui, s);
                }
                self.link.heading(ui, s);
            }
        });
        if let Some(n) = &s.notice {
            ui.colored_label(p.err, n);
        }
        self.told = self.told.take().filter(|t| t.2.elapsed() < Duration::from_secs(4));
        if let Some((text, bad, _)) = &self.told {
            ui.colored_label(if *bad { p.err } else { p.ok }, text).aid("lblClipboard");
        }
    }

    /// Auswahl des Bildschirms: wenige als Knöpfe nebeneinander, viele als Liste
    fn pick_display(&mut self, ui: &mut egui::Ui, s: &Status) {
        let mut wanted = s.current;
        if s.displays.len() <= 4 {
            let names: Vec<(String, String)> = (1..=s.displays.len()).map(|n| (n.to_string(), format!("optDisplay{n}"))).collect();
            // die Leiste wird von rechts nach links gefüllt
            let items: Vec<(usize, &str, &str)> = names.iter().enumerate().rev().map(|(i, (n, aid))| (i, n.as_str(), aid.as_str())).collect();
            segmented(ui, &mut wanted, &items);
            // schmales Fenster: der Platz gehört dem Namen
            if ui.available_width() > 260.0 {
                ui.label(RichText::new("Bildschirm").size(12.5).color(muted(ui)));
            }
        } else {
            let text = s.displays.get(s.current).map(|d| display_label(s.current, d)).unwrap_or_default();
            let list = egui::ComboBox::from_id_salt("bildschirm").width(200.0).selected_text(text).show_ui(ui, |ui| {
                for (i, d) in s.displays.iter().enumerate() {
                    ui.selectable_value(&mut wanted, i, display_label(i, d));
                }
            });
            list.response.aid("cmbDisplay");
        }
        if wanted != s.current {
            self.show_display(wanted);
        }
    }

    fn show_display(&mut self, number: usize) {
        // gehaltene Tasten gehören noch zum vorigen Bildschirm
        self.leave();
        if let Ok(v) = &self.link.viewer {
            v.show_display(number);
        }
    }

    fn set_fullscreen(&mut self, ctx: &egui::Context, on: bool) {
        self.leave();
        self.view.set_fullscreen(ctx, on);
    }

    /// Eingabe loslassen: Tastatur zurück an diesen Rechner, gehaltene Maustasten bei der Gegenstelle lösen
    fn leave(&mut self) {
        match &mut self.link.viewer {
            Ok(v) => self.view.leave(v),
            Err(_) => self.view.over = false,
        }
    }
}

/// (eingeschaltet?, Erklärung) für den Knopf der Zwischenablage
fn clipboard_state(wanted: bool, s: &Status) -> (bool, &'static str) {
    if !s.may_clipboard || !s.may_control {
        (false, "Das Gerät erlaubt keine gemeinsame Zwischenablage.")
    } else if wanted {
        (true, "Gemeinsame Zwischenablage ist an: Was hier oder dort kopiert wird (Text und Bilder, keine Dateien), steht auf beiden Seiten. Klicken zum Ausschalten.")
    } else {
        (false, "Gemeinsame Zwischenablage ist aus. Klicken zum Einschalten.")
    }
}

impl Remote for Viewer {
    fn mouse(&mut self, event: fernbild::Mouse, x: i32, y: i32, m: fernbild::Modifiers) {
        use fernbild::{Button as B, Mouse as M};
        use viewer::{Button, Mouse};
        let b = |b| match b {
            B::Left => Button::Left,
            B::Right => Button::Right,
            B::Middle => Button::Middle,
            B::Back => Button::Back,
            B::Forward => Button::Forward,
        };
        let event = match event {
            M::Move => Mouse::Move,
            M::Down(k) => Mouse::Down(b(k)),
            M::Up(k) => Mouse::Up(b(k)),
            M::Wheel { dx, dy } => Mouse::Wheel { dx, dy },
        };
        Viewer::mouse(self, event, x, y, viewer::Modifiers { alt: m.alt, ctrl: m.ctrl, shift: m.shift });
    }
    fn keyboard(&mut self, on: bool) {
        Viewer::keyboard(self, on);
    }
    fn has_keyboard(&self) -> bool {
        Viewer::has_keyboard(self)
    }
}

fn color_image(f: &Frame) -> egui::ColorImage {
    egui::ColorImage::from_rgba_premultiplied([f.width, f.height], &f.rgba)
}

impl eframe::App for SessionWindow {
    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        let ctx = ui.ctx().clone();
        let p = palette(ui);
        self.take_image(&ctx);
        let s = self.link.status();
        // F11 nur, solange die Tasten nicht der Gegenstelle gehören
        if !self.view.over && ctx.input(|i| i.key_pressed(egui::Key::F11)) {
            self.set_fullscreen(&ctx, !self.view.fullscreen);
        }
        if s.notice != self.notice {
            // steht in der Leiste, die im Vollbild sonst eingeklappt wäre
            if s.notice.is_some() {
                self.view.bar_until = self.view.bar_until.max(Instant::now() + 2 * BAR_FIRST);
            }
            self.notice = s.notice.clone();
        }
        if !self.view.fullscreen {
            egui::Panel::top("leiste")
                .frame(egui::Frame::new().fill(p.surface).inner_margin(egui::Margin::symmetric(12, 7)))
                .show(ui, |ui| self.toolbar(ui, &s));
        }
        let running = self.link.ready(&ctx, &s);
        egui::CentralPanel::no_frame().frame(egui::Frame::new().fill(if running { Color32::BLACK } else { p.bg })).show(ui, |ui| {
            if !running {
                self.leave();
                return self.link.wait(ui, &s);
            }
            if self.too_large {
                return drop(ui.centered_and_justified(|ui| ui.label("Der Bildschirm des Geräts ist größer, als dieser Rechner ihn anzeigen kann. Bitte dort eine kleinere Auflösung einstellen.")));
            }
            let Ok(v) = &mut self.link.viewer else { return };
            let known = s.display.w > 0 && s.display.h > 0;
            let (w, h) = if known { (s.display.w, s.display.h) } else { (self.view.size.x as i32, self.view.size.y as i32) };
            let d = fernbild::Rect { x: s.display.x, y: s.display.y, w, h };
            self.view.embedded = s.cursor_embedded;
            self.view.screen(ui, v, d, s.may_control);
        });
        if self.view.fullscreen {
            let mut view = std::mem::replace(&mut self.view, View::new(true));
            view.floating_bar(&ctx, p, !running, |view, ui| {
                std::mem::swap(&mut self.view, view);
                self.toolbar(ui, &s);
                std::mem::swap(&mut self.view, view);
            });
            self.view = view;
        }
        if !self.link.closing {
            if self.link.dialogs(&ctx, &s) {
                (self.view.texture, self.view.cursor, self.cursor) = (None, None, None);
            }
        }
        if self.link.closing {
            self.leave();
            self.link.close();
            ctx.send_viewport_cmd(egui::ViewportCommand::Close);
        } else if running {
            // Verzögerung und Fokus auch ohne neues Bild auffrischen
            ctx.request_repaint_after(Duration::from_millis(1000));
        }
    }

    fn on_exit(&mut self, _gl: Option<&eframe::glow::Context>) {
        self.leave();
        // Drop schließt die Verbindung
        self.link.viewer = Err(String::new());
    }
}

/// Echte Sitzung gegen einen Testaufbau (docs/KERN.md), ohne Maus und Tastatur dieses Rechners zu benutzen:
/// `RM_SESSION_TEST=<Datei mit den Angaben als JSON>` `RM_SESSION_PW=<Testkennwort>` `RM_SESSION_OUT=<Ordner>`
/// `RM_SESSION_SCRIPT="c:640,400;w:640,400,-3;s:name;1;f;q"` – c klickt, r rechts, w dreht das Rad, d:x,y>x,y zieht, s macht ein
/// Foto, 1/f schaltet 1:1 bzw. Eingepasst, zoom:<Prozent>, m:<Nummer> wechselt den Bildschirm, i nennt die Bildschirme, k:<ms> gibt die Tastatur frei zum Tippen, q trennt. Koordinaten: Bildpunkte der Gegenstelle.
/// voll:1/0 schaltet Vollbild, o:x,y klickt ins Fenster selbst (x ab der Mitte), zw:1/0 schaltet die gemeinsame Zwischenablage, kopie:<Text> kopiert auf
/// diesem Rechner, einf:<Text> prüft, was hier in der Zwischenablage steht. Der vorherige Text der Zwischenablage kommt am Ende zurück.
///  cargo test --bin remote-manager-integriert session_live -- --ignored
#[cfg(test)]
mod live {
    use super::*;
    use crate::fernbild::{Zoom, type_text};
    use std::path::PathBuf;

    struct Live {
        w: SessionWindow,
        pw: Vec<String>,
        script: Vec<String>,
        /// Schritte zeilenweise aus einer wachsenden Datei; das Kennwort gibt dann ein Mensch im Fenster ein
        file: Option<PathBuf>,
        read: usize,
        out: PathBuf,
        next: Instant,
        started: Instant,
        queue: Vec<egui::Event>,
        last_phase: String,
        /// was vor dem Test in der Zwischenablage dieses Rechners stand; kommt am Ende zurück
        before: Option<String>,
        /// Lage des Fernbilds im Fenster
        shot: usize,
    }

    impl Live {
        fn at(&self, ctx: &egui::Context, x: f32, y: f32) -> egui::Pos2 {
            let r = ctx.read_response(egui::Id::unique("fernbild")).map(|r| r.rect).unwrap_or(egui::Rect::ZERO);
            r.min + egui::vec2((x + 0.5) / self.w.view.size.x * r.width(), (y + 0.5) / self.w.view.size.y * r.height())
        }

        fn photo(&mut self, ctx: &egui::Context, name: &str) {
            self.shot += 1;
            let file = self.out.join(format!("{name}.png"));
            ctx.send_viewport_cmd(egui::ViewportCommand::Screenshot(egui::ScreenshotCallback::new(move |img| {
                std::fs::write(&file, crate::icon::encode_png(img.as_raw(), img.size[0] as u32, img.size[1] as u32)).unwrap();
            })));
        }

        fn step(&mut self, ctx: &egui::Context) {
            let s = self.w.link.status();
            let phase = format!("{:?}", s.phase);
            if phase != self.last_phase {
                println!("{:>6} ms  {phase}  verschlüsselt={:?} direkt={:?}", self.started.elapsed().as_millis(), s.encrypted, s.direct);
                self.last_phase = phase;
                self.next = Instant::now() + Duration::from_millis(700);
            }
            if Instant::now() < self.next || !self.queue.is_empty() {
                return;
            }
            self.next = Instant::now() + Duration::from_millis(500);
            if matches!(s.phase, Phase::Password { .. }) {
                if self.w.link.password.is_empty() && !self.pw.is_empty() {
                    *self.w.link.password = self.pw.remove(0);
                    self.photo(ctx, &format!("kennwort-{}", self.pw.len()));
                } else if self.file.is_none() && !self.w.link.password.is_empty() {
                    let e = |pressed| egui::Event::Key { key: egui::Key::Enter, physical_key: None, pressed, repeat: false, modifiers: Default::default() };
                    self.queue.extend([e(true), e(false)]);
                }
                return;
            }
            let ended = s.phase.ended();
            if s.phase != Phase::Running && !ended {
                return;
            }
            if let Some(text) = self.file.as_ref().and_then(|f| std::fs::read_to_string(f).ok()) {
                let done = text.rfind('\n').map_or(0, |i| i + 1);
                self.script.extend(text.get(self.read..done).unwrap_or_default().lines().filter(|l| !l.is_empty()).map(str::to_string));
                self.read = self.read.max(done);
            }
            let Some(cmd) = (!self.script.is_empty()).then(|| self.script.remove(0)) else { return };
            println!("{:>6} ms  > {cmd}", self.started.elapsed().as_millis());
            let (kind, rest) = cmd.split_once(':').unwrap_or((&cmd, ""));
            let n: Vec<f32> = rest.split([',', '>']).filter_map(|v| v.parse().ok()).collect();
            let press = |pos, button, pressed| egui::Event::PointerButton { pos, button, pressed, modifiers: Default::default() };
            match kind {
                "c" | "r" => {
                    let (p, b) = (self.at(ctx, n[0], n[1]), if kind == "c" { egui::PointerButton::Primary } else { egui::PointerButton::Secondary });
                    self.queue.extend([egui::Event::PointerMoved(p), egui::Event::PointerMoved(p), press(p, b, true), press(p, b, false)]);
                }
                "d" => {
                    let (a, b) = (self.at(ctx, n[0], n[1]), self.at(ctx, n[2], n[3]));
                    self.queue.extend([egui::Event::PointerMoved(a), egui::Event::PointerMoved(a), press(a, egui::PointerButton::Primary, true)]);
                    self.queue.extend((1..=8).map(|i| egui::Event::PointerMoved(a + (b - a) * (i as f32 / 8.0))));
                    self.queue.push(press(b, egui::PointerButton::Primary, false));
                }
                "w" => {
                    let p = self.at(ctx, n[0], n[1]);
                    self.queue.extend([egui::Event::PointerMoved(p), egui::Event::PointerMoved(p)]);
                    self.queue.push(egui::Event::MouseWheel { unit: egui::MouseWheelUnit::Line, delta: egui::vec2(0.0, n[2]), phase: egui::TouchPhase::Move, source: egui::MouseWheelSource::Unknown, modifiers: Default::default() });
                }
                "s" => self.photo(ctx, rest),
                "1" => self.w.view.zoom = Zoom::Percent(100),
                "f" => self.w.view.zoom = Zoom::Fit,
                "zoom" => self.w.view.zoom = Zoom::Percent(n[0] as u16),
                "m" => self.w.show_display(n[0] as usize - 1),
                "i" => println!("           Bildschirm {} von {:?}, Hinweis: {:?}", s.current + 1, s.displays, s.notice),
                "e" => self.next = Instant::now() + Duration::from_millis(n[0] as u64),
                "re" => {
                    if let Ok(v) = &mut self.w.link.viewer {
                        v.reconnect(false);
                    }
                }
                "z" => ctx.send_viewport_cmd(egui::ViewportCommand::InnerSize(egui::vec2(n[0], n[1]))),
                "k" => {
                    let has = self.w.link.viewer.as_ref().is_ok_and(|v| v.has_keyboard());
                    println!("           Tastatur bei der Sitzung: {has}, über dem Bild: {}", self.w.view.over);
                }
                // echte Tastendrücke – nur, wenn unser Fenster wirklich vorn ist und die Sitzung die Tastatur hat
                "front" => ctx.send_viewport_cmd(egui::ViewportCommand::Focus),
                "t" => {
                    let has = self.w.link.viewer.as_ref().is_ok_and(|v| v.has_keyboard());
                    println!("           tippen, Tastatur bei der Sitzung: {has}");
                    if has {
                        std::thread::spawn({
                            let text = rest.to_string();
                            move || type_text(&text)
                        });
                        self.next = Instant::now() + Duration::from_millis(400 + 60 * rest.len() as u64);
                    }
                }
                "voll" => self.w.set_fullscreen(ctx, rest == "1"),
                // Klick auf eine Stelle des Fensters (Punkte): x von der Mitte aus, y von oben
                "o" => {
                    let p = egui::pos2(ctx.content_rect().center().x + n[0], n[1]);
                    self.queue.extend([egui::Event::PointerMoved(p), egui::Event::PointerMoved(p), press(p, egui::PointerButton::Primary, true), press(p, egui::PointerButton::Primary, false)]);
                }
                "zw" => {
                    if let Ok(v) = &self.w.link.viewer {
                        v.set_clipboard(rest == "1");
                        println!("           Zwischenablage: {}, erlaubt: {}", v.clipboard(), s.may_clipboard);
                    }
                }
                // Text hier kopieren bzw. nachsehen, was angekommen ist (nur Testtexte)
                "kopie" => {
                    let mut c = arboard::Clipboard::new().unwrap();
                    if self.before.is_none() {
                        self.before = Some(c.get_text().expect("nur mit Text (oder nichts) in der Zwischenablage testen"));
                    }
                    c.set_text(rest).unwrap();
                }
                "einf" => println!("           hier steht: {:?}", arboard::Clipboard::new().unwrap().get_text().map(|t| t.contains(rest))),
                "q" => self.w.link.closing = true,
                _ => panic!("{cmd}"),
            }
        }
    }

    impl eframe::App for Live {
        fn ui(&mut self, ui: &mut egui::Ui, frame: &mut eframe::Frame) {
            let ctx = ui.ctx().clone();
            self.w.ui(ui, frame);
            self.step(&ctx);
            ctx.request_repaint_after(Duration::from_millis(15));
            if self.started.elapsed() > Duration::from_secs(if self.file.is_some() { 1200 } else { 55 }) {
                println!("Zeit abgelaufen");
                self.w.link.closing = true;
            }
        }

        fn raw_input_hook(&mut self, ctx: &egui::Context, raw: &mut egui::RawInput) {
            // was an Tasten bei uns statt bei der Gegenstelle ankommt, soll auffallen; nie, solange ein Kennwort getippt werden kann
            let running = self.w.link.status().phase == Phase::Running;
            for e in &raw.events {
                if running && matches!(e, egui::Event::Key { .. } | egui::Event::Text(_) | egui::Event::WindowFocused(_)) {
                    println!("{:>6} ms  hier angekommen: {e:?}", self.started.elapsed().as_millis());
                }
            }
            if raw.viewports.values().any(|v| v.close_requested()) {
                println!("{:>6} ms  Fenster soll schließen", self.started.elapsed().as_millis());
            }
            // echte Maus ausblenden
            raw.events.retain(|e| (self.file.is_some() && !running) || !matches!(e, egui::Event::PointerMoved(_) | egui::Event::PointerGone | egui::Event::PointerButton { .. }));
            if std::env::var_os("RM_SESSION_REAL").is_none() {
                // so tun, als hätte das Fenster den Fokus
                raw.focused = true;
                if let Some(v) = raw.viewports.get_mut(&ctx.viewport_id()) {
                    v.focused = Some(true);
                }
                raw.events.retain(|e| !matches!(e, egui::Event::WindowFocused(_)));
            }
            if !self.queue.is_empty() {
                raw.events.push(self.queue.remove(0));
            }
        }

        fn on_exit(&mut self, gl: Option<&eframe::glow::Context>) {
            self.w.on_exit(gl);
            if let Some(t) = self.before.take() {
                let _ = arboard::Clipboard::new().and_then(|mut c| c.set_text(t));
            }
        }
    }

    #[test]
    #[ignore = "öffnet ein Fenster und braucht den Testaufbau aus docs/KERN.md"]
    fn session_live() {
        let var = |k: &str| std::env::var(k).unwrap_or_default();
        let Some(params) = Params::from_json(&std::fs::read_to_string(var("RM_SESSION_TEST")).unwrap_or_default()) else { panic!("RM_SESSION_TEST fehlt") };
        viewer::prepare("RemoteManagerIntegriertTest").unwrap();
        let options = eframe::NativeOptions {
            viewport: viewport(&params, START, MIN),
            event_loop_builder: event_loop(true),
            ..Default::default()
        };
        let split = |t: String, c: char| t.split(c).filter(|s| !s.is_empty()).map(str::to_string).collect::<Vec<_>>();
        let (pw, script, out) = (split(var("RM_SESSION_PW"), '\n'), split(var("RM_SESSION_SCRIPT"), ';'), PathBuf::from(var("RM_SESSION_OUT")));
        let file = std::env::var_os("RM_SESSION_SCRIPT_FILE").map(PathBuf::from);
        let now = Instant::now();
        eframe::run_native(
            "remote-manager-integriert-sitzungstest",
            options,
            Box::new(move |cc| Ok(Box::new(Live { w: SessionWindow::new(cc, params), pw, script, file, read: 0, out, next: now, started: now, queue: Vec::new(), last_phase: String::new(), before: None, shot: 0 }))),
        )
        .unwrap();
        println!("Ende nach {} ms", now.elapsed().as_millis());
    }
}
