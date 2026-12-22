//! Fenster einer eingebauten RustDesk-Sitzung (eigener Prozess, siehe `rmcore::session`): Bild, Maus, Tastatur, Kennwortabfrage
//! und Meldungen. Alles, was mit der Verbindung zu tun hat, steckt in `rm_kern::viewer`; hier ist nur die Oberfläche.

use crate::dialogs::{escape_pressed, focused_field, modal};
use crate::fernbild::{BAR_FIRST, Remote, View, ZOOMS, event_loop, waiting};
use crate::widgets::*;
use eframe::egui::{self, Color32, RichText, TextureOptions};
use rm_kern::viewer::{self, Frame, Modifiers, Mouse, Phase, Rect, ServerConfig, Status, Viewer};
use rmcore::session::{CORE_NAME, Params, SessionServer};
use std::time::{Duration, Instant};
use zeroize::Zeroizing;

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
    // vor jedem Zugriff des Kerns auf seine Einstellungen: eigener Name, eigener Ordner, nie der öffentliche Server
    if let Err(e) = viewer::prepare(CORE_NAME) {
        rfd::MessageDialog::new().set_title(APP_NAME).set_description(e).set_level(rfd::MessageLevel::Error).show();
        return;
    }
    let options = eframe::NativeOptions { viewport: viewport(&params), event_loop_builder: event_loop(false), ..Default::default() };
    let result = eframe::run_native("remote-manager-integriert-sitzung", options, Box::new(move |cc| Ok(Box::new(SessionWindow::new(cc, params)))));
    if let Err(e) = result {
        let hint = if cfg!(target_os = "linux") { "\n\nRustDesk-Sitzungen brauchen X11; unter Wayland muss dafür XWayland installiert sein." } else { "" };
        let text = format!("Das Sitzungsfenster konnte nicht geöffnet werden: {e}{hint}");
        rfd::MessageDialog::new().set_title(APP_NAME).set_description(text).set_level(rfd::MessageLevel::Error).show();
    }
}

fn viewport(p: &Params) -> egui::ViewportBuilder {
    egui::ViewportBuilder::default()
        .with_title(title(p))
        .with_app_id("remote-manager-integriert")
        .with_inner_size(START)
        .with_min_inner_size(MIN)
        .with_icon(app_icon())
}

fn title(p: &Params) -> String {
    let id = grouped(&p.id);
    if p.name.is_empty() || p.name == p.id { format!("{id} – {APP_NAME}") } else { format!("{} ({id}) – {APP_NAME}", p.name) }
}

/// 123456789 → „123 456 789“
fn grouped(id: &str) -> String {
    if id.len() < 6 || !id.bytes().all(|b| b.is_ascii_digit()) {
        return id.to_string();
    }
    let first = id.len() % 3;
    let mut out = id[..first].to_string();
    for chunk in id.as_bytes()[first..].chunks(3) {
        if !out.is_empty() {
            out.push(' ');
        }
        out.push_str(std::str::from_utf8(chunk).unwrap_or_default());
    }
    out
}

fn server_config(s: &SessionServer) -> ServerConfig {
    ServerConfig { address: s.address.clone(), relay: s.relay.clone(), key: s.key.clone(), always_relay: s.always_relay }
}

// ---------------- Rechnen ----------------

fn display_label(number: usize, d: &Rect) -> String {
    format!("Bildschirm {} · {} × {}", number + 1, d.w, d.h)
}

/// Kurzer Zustand für die Leiste: (Text, warnen?)
fn state_text(s: &Status) -> (String, bool) {
    let text = match &s.phase {
        Phase::Connecting => "Verbinde …",
        Phase::Password { .. } | Phase::SecondFactor { .. } => "Anmeldung",
        Phase::Insecure { .. } => "nicht verschlüsselt",
        Phase::WaitForAccept => "Wartet auf Zustimmung am Gerät",
        Phase::WaitForImage => "Warte auf das Bild …",
        Phase::Failed { .. } | Phase::Closed => "getrennt",
        Phase::Running => {
            let mut parts = vec![if s.encrypted == Some(true) { "verschlüsselt".to_string() } else { "nicht verschlüsselt".into() }];
            match s.direct {
                Some(true) => parts.push("direkt".into()),
                Some(false) => parts.push("über Relay".into()),
                None => {}
            }
            if let Some(ms) = s.delay_ms {
                parts.push(format!("{ms} ms"));
            }
            if !s.may_control {
                parts.push("nur ansehen".into());
            }
            return (parts.join(" · "), s.encrypted != Some(true));
        }
    };
    (text.into(), matches!(s.phase, Phase::Insecure { .. }))
}

// ---------------- Fenster ----------------

struct SessionWindow {
    params: Params,
    viewer: Result<Viewer, String>,
    view: View,
    /// Kennung des Mauszeigers, der gerade gezeigt wird
    cursor: Option<String>,
    password: Zeroizing<String>,
    code: Zeroizing<String>,
    closing: bool,
    notice: Option<String>,
}

impl SessionWindow {
    fn new(cc: &eframe::CreationContext<'_>, params: Params) -> Self {
        let ctx = &cc.egui_ctx;
        setup_style(ctx);
        Look::load().apply_to_window(cc);
        // Strg+Plus/Minus gehören der Gegenstelle
        ctx.options_mut(|o| o.zoom_with_keyboard = false);
        viewer::set_server(&server_config(&params.server));
        let wake = ctx.clone();
        let viewer = Viewer::connect(&params.id, params.server.always_relay, move || wake.request_repaint());
        SessionWindow {
            params,
            viewer,
            view: View::new(true),
            cursor: None,
            password: Zeroizing::new(String::new()),
            code: Zeroizing::new(String::new()),
            closing: false,
            notice: None,
        }
    }

    fn status(&self) -> Status {
        match &self.viewer {
            Ok(v) => v.status(),
            Err(e) => Status { phase: Phase::Failed { title: "Verbindung nicht möglich".into(), text: e.clone(), relay: false }, ..Default::default() },
        }
    }

    fn take_image(&mut self, ctx: &egui::Context) {
        let Ok(v) = &self.viewer else { return };
        if let Some(f) = v.take_frame() {
            if f.width > 0 && f.height > 0 && f.rgba.len() == f.width * f.height * 4 {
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
            if self.cursor.as_ref().is_none_or(|id| *id != c.id) && c.width > 0 && c.height > 0 && c.rgba.len() == c.width * c.height * 4 {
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
                    self.closing = true;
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
                if let Ok(v) = &self.viewer {
                    let (on, tip) = clipboard_state(v.clipboard(), s);
                    ui.add_enabled_ui(running && s.may_control && s.may_clipboard, |ui| {
                        let r = icon_toggle(ui, Icon::Clipboard, on, tip).aid("chkClipboard");
                        set_item(&r, on);
                        if r.clicked() {
                            v.set_clipboard(!on);
                        }
                    });
                }
                ui.add_enabled_ui(running && s.may_control, |ui| {
                    if ui.button("Strg+Alt+Entf").aid("btnCtrlAltDel").on_hover_text("Tastenkombination an das Gerät schicken").clicked() {
                        if let Ok(v) = &self.viewer {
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
                let (text, warn) = state_text(s);
                ui.with_layout(egui::Layout::left_to_right(egui::Align::Center), |ui| {
                    let name = if self.params.name.is_empty() { grouped(&self.params.id) } else { self.params.name.clone() };
                    let room = ui.available_width();
                    let strong = egui::FontId::new(15.0, semibold());
                    let g = fit(ui.painter(), &name, strong, p.text, room * 0.55);
                    ui.label(g).on_hover_text(details(&self.params, s));
                    let small = egui::FontId::new(12.5, egui::FontFamily::Proportional);
                    let g = fit(ui.painter(), &text, small, if warn { p.err } else { p.muted }, ui.available_width());
                    ui.label(g).aid("lblSessionState");
                });
            }
        });
        if let Some(n) = &s.notice {
            ui.colored_label(p.err, n);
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
        if let Ok(v) = &self.viewer {
            v.show_display(number);
        }
    }

    fn set_fullscreen(&mut self, ctx: &egui::Context, on: bool) {
        self.leave();
        self.view.set_fullscreen(ctx, on);
    }

    /// Eingabe loslassen: Tastatur zurück an diesen Rechner, gehaltene Maustasten bei der Gegenstelle lösen
    fn leave(&mut self) {
        match &mut self.viewer {
            Ok(v) => self.view.leave(v),
            Err(_) => self.view.over = false,
        }
    }

    fn dialogs(&mut self, ctx: &egui::Context, s: &Status) {
        match &s.phase {
            Phase::Password { wrong } => {
                let ok = self.ask(ctx, "Kennwort", "Kennwort des Geräts", if *wrong { "Das Kennwort ist falsch." } else { "" }, true);
                if ok && !self.password.is_empty() {
                    let pw = std::mem::take(&mut *self.password);
                    let pw = Zeroizing::new(pw);
                    if let Ok(v) = &self.viewer {
                        v.login(&pw);
                    }
                }
            }
            Phase::SecondFactor { wrong } => {
                let ok = self.ask(ctx, "Zwei-Faktor-Anmeldung", "Code aus der Authenticator-App", if *wrong { "Der Code ist falsch." } else { "" }, false);
                if ok && !self.code.trim().is_empty() {
                    let code = Zeroizing::new(std::mem::take(&mut *self.code));
                    if let Ok(v) = &self.viewer {
                        v.send_code(&code);
                    }
                }
            }
            Phase::Insecure { text } => {
                let answer = modal(ctx, "insecure", 460.0, "Verbindung nicht verschlüsselt", |ui| {
                    ui.label(text);
                    hint(ui, "Kennwort, Bild und Eingaben wären unterwegs lesbar. Im Zweifel abbrechen und Schlüssel und Server prüfen.");
                    let mut answer = None;
                    footer(ui, |ui| {
                        if primary_button(ui, "Abbrechen").aid("btnCancel").clicked() || escape_pressed(ctx) {
                            answer = Some(false);
                        }
                        if ui.button("Trotzdem verbinden").aid("btnInsecure").clicked() {
                            answer = Some(true);
                        }
                    });
                    answer
                });
                if let (Some(yes), Ok(v)) = (answer, &self.viewer) {
                    v.accept_insecure(yes);
                    self.closing |= !yes;
                }
            }
            Phase::Failed { title, text, relay } => {
                let can_retry = self.viewer.is_ok();
                let answer = modal(ctx, "failed", 480.0, title, |ui| {
                    ui.label(text);
                    let mut answer = None;
                    footer(ui, |ui| {
                        if ui.button("Schließen").aid("btnClose").clicked() || escape_pressed(ctx) {
                            answer = Some((false, false));
                        }
                        if can_retry && *relay && ui.button("Über Relay versuchen").aid("btnRelay").clicked() {
                            answer = Some((true, true));
                        }
                        if can_retry && primary_button(ui, "Erneut verbinden").aid("btnReconnect").clicked() {
                            answer = Some((true, false));
                        }
                    });
                    answer
                });
                match (answer, &mut self.viewer) {
                    (Some((true, via_relay)), Ok(v)) => {
                        v.reconnect(via_relay || self.params.server.always_relay);
                        (self.view.texture, self.view.cursor, self.cursor) = (None, None, None);
                    }
                    (Some(_), _) => self.closing = true,
                    _ => {}
                }
            }
            Phase::Closed => self.closing = true,
            _ => {}
        }
    }

    /// Frage nach Kennwort oder Code; true = abschicken
    fn ask(&mut self, ctx: &egui::Context, title: &str, label: &str, error: &str, secret: bool) -> bool {
        let field = if secret { &mut self.password } else { &mut self.code };
        let name = if self.params.name.is_empty() { grouped(&self.params.id) } else { format!("{} ({})", self.params.name, grouped(&self.params.id)) };
        let (ok, cancel) = modal(ctx, "ask", 420.0, title, |ui| {
            ui.label(RichText::new(name).color(muted(ui)));
            let w = ui.available_width();
            let mut enter = false;
            labeled(ui, label, w, |ui| {
                let r = focused_field(ui, line_edit(field).password(secret)).aid(if secret { "txtRemotePassword" } else { "txtRemoteCode" });
                enter = r.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
            });
            if secret {
                hint(ui, "Wird nicht gespeichert. Wer am Gerät sitzt, kann die Verbindung auch dort annehmen.");
            }
            crate::dialogs::error_line(ui, error);
            let mut out = (enter, false);
            footer(ui, |ui| {
                out.1 = ui.button("Abbrechen").aid("btnCancel").clicked() || escape_pressed(ctx);
                out.0 |= primary_button(ui, "Verbinden").aid("btnLogin").clicked();
            });
            out
        });
        self.closing |= cancel;
        ok && !cancel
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
    fn mouse(&mut self, event: Mouse, x: i32, y: i32, m: Modifiers) {
        Viewer::mouse(self, event, x, y, m);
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

fn details(p: &Params, s: &Status) -> String {
    let mut lines = vec![format!("RustDesk-ID: {}", grouped(&p.id))];
    let mut add = |k: &str, v: &str| {
        if !v.is_empty() {
            lines.push(format!("{k}: {v}"));
        }
    };
    add("Rechner", &s.host);
    add("Benutzer", &s.user);
    add("System", &s.platform);
    add("RustDesk dort", &s.version);
    add("Bildformat", s.codec.as_deref().unwrap_or_default());
    if s.display.w > 0 {
        add("Bildschirm", &format!("{} × {}", s.display.w, s.display.h));
    }
    lines.join("\n")
}

impl eframe::App for SessionWindow {
    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        let ctx = ui.ctx().clone();
        let p = palette(ui);
        self.take_image(&ctx);
        let s = self.status();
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
        let running = s.phase == Phase::Running;
        egui::CentralPanel::no_frame().frame(egui::Frame::new().fill(if running { Color32::BLACK } else { p.bg })).show(ui, |ui| match &s.phase {
            Phase::Running => {
                let Ok(v) = &mut self.viewer else { return };
                let d = if s.display.w > 0 && s.display.h > 0 { s.display } else { Rect { w: self.view.size.x as i32, h: self.view.size.y as i32, ..s.display } };
                self.view.embedded = s.cursor_embedded;
                self.view.screen(ui, v, d, s.may_control);
            }
            other => {
                self.leave();
                match other {
                    Phase::Connecting => waiting(ui, &format!("Verbinde mit {} …", grouped(&self.params.id))),
                    Phase::WaitForAccept => waiting(ui, "Bitte die Verbindung am Gerät annehmen."),
                    Phase::WaitForImage => waiting(ui, "Angemeldet – warte auf das Bild …"),
                    _ => {}
                }
            }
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
        if !self.closing {
            self.dialogs(&ctx, &s);
        }
        if self.closing {
            self.leave();
            if let Ok(v) = &mut self.viewer {
                v.close();
            }
            ctx.send_viewport_cmd(egui::ViewportCommand::Close);
        } else if running {
            // Verzögerung und Fokus auch ohne neues Bild auffrischen
            ctx.request_repaint_after(Duration::from_millis(1000));
        }
    }

    fn on_exit(&mut self, _gl: Option<&eframe::glow::Context>) {
        self.leave();
        // Drop schließt die Verbindung
        self.viewer = Err(String::new());
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ids_are_grouped() {
        assert_eq!(grouped("123456789"), "123 456 789");
        assert_eq!(grouped("1234567890"), "1 234 567 890");
        assert_eq!(grouped("werkstatt"), "werkstatt");
        assert_eq!(grouped("1234"), "1234");
    }

    #[test]
    fn state_is_honest() {
        let mut s = Status { phase: Phase::Running, encrypted: Some(true), direct: Some(false), delay_ms: Some(12), ..Default::default() };
        assert_eq!(state_text(&s), ("verschlüsselt · über Relay · 12 ms".into(), false));
        s.encrypted = None;
        assert!(state_text(&s).1, "unbekannt gilt als nicht verschlüsselt");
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
            let s = self.w.status();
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
                if self.w.password.is_empty() && !self.pw.is_empty() {
                    *self.w.password = self.pw.remove(0);
                    self.photo(ctx, &format!("kennwort-{}", self.pw.len()));
                } else if self.file.is_none() && !self.w.password.is_empty() {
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
                    if let Ok(v) = &mut self.w.viewer {
                        v.reconnect(false);
                    }
                }
                "z" => ctx.send_viewport_cmd(egui::ViewportCommand::InnerSize(egui::vec2(n[0], n[1]))),
                "k" => {
                    let has = self.w.viewer.as_ref().is_ok_and(|v| v.has_keyboard());
                    println!("           Tastatur bei der Sitzung: {has}, über dem Bild: {}", self.w.view.over);
                }
                // echte Tastendrücke – nur, wenn unser Fenster wirklich vorn ist und die Sitzung die Tastatur hat
                "front" => ctx.send_viewport_cmd(egui::ViewportCommand::Focus),
                "t" => {
                    let has = self.w.viewer.as_ref().is_ok_and(|v| v.has_keyboard());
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
                    if let Ok(v) = &self.w.viewer {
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
                "q" => self.w.closing = true,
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
                self.w.closing = true;
            }
        }

        fn raw_input_hook(&mut self, ctx: &egui::Context, raw: &mut egui::RawInput) {
            // was an Tasten bei uns statt bei der Gegenstelle ankommt, soll auffallen; nie, solange ein Kennwort getippt werden kann
            let running = self.w.status().phase == Phase::Running;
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
            viewport: viewport(&params),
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
