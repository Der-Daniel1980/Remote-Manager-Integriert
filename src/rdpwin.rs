//! Fenster einer eingebauten RDP-Sitzung (eigener Prozess, siehe `rmcore::rdpsession`). Alles, was mit der Verbindung zu tun hat,
//! steckt in `rm_rdp`; Bild, Maus und Vollbildleiste teilt es sich mit dem RustDesk-Fenster (`fernbild`).

use crate::dialogs::{error_line, escape_pressed, focused_field, modal};
use crate::fernbild::{Remote, View, ZOOMS, event_loop, waiting};
use crate::widgets::*;
use eframe::egui::{self, Color32, RichText, TextureOptions};
use rm_kern::viewer::{Button, Modifiers, Mouse, Rect};
use rm_rdp::{Cursor, Login, Phase, Session, Size, keys};
use rmcore::rdpsession::{self, Params};
use std::time::{Duration, Instant};
use zeroize::Zeroize;

const START: [f32; 2] = [1280.0, 800.0];
const MIN: [f32; 2] = [640.0, 380.0];
/// So lange steht ein Hinweis in der Leiste
const NOTE: Duration = Duration::from_secs(12);

/// Startet das Fenster; die Angaben kommen über die Standardeingabe
pub fn run() {
    let message = |text: String, level| {
        rfd::MessageDialog::new().set_title(APP_NAME).set_description(text).set_level(level).show();
    };
    let Some(params) = Params::read() else {
        return message("Das RDP-Fenster wird vom Remote Manager selbst geöffnet: dort eine RDP-Verbindung starten.".into(), rfd::MessageLevel::Info);
    };
    let options = eframe::NativeOptions { viewport: viewport(&params), event_loop_builder: event_loop(false), ..Default::default() };
    let result = eframe::run_native("remote-manager-integriert-rdp", options, Box::new(move |cc| Ok(Box::new(RdpWindow::new(cc, params)))));
    if let Err(e) = result {
        let hint = if cfg!(target_os = "linux") { "\n\nDas eingebaute RDP-Fenster braucht X11; unter Wayland muss dafür XWayland installiert sein." } else { "" };
        message(format!("Das RDP-Fenster konnte nicht geöffnet werden: {e}{hint}"), rfd::MessageLevel::Error);
    }
}

fn viewport(p: &Params) -> egui::ViewportBuilder {
    egui::ViewportBuilder::default()
        .with_title(format!("{} – {APP_NAME}", p.name))
        .with_app_id("remote-manager-integriert")
        .with_inner_size(START)
        .with_min_inner_size(MIN)
        .with_icon(app_icon())
}

/// HWND bzw. X11-Nummer dieses Fensters
fn window_number(cc: &eframe::CreationContext<'_>) -> Option<u64> {
    use raw_window_handle::{HasWindowHandle, RawWindowHandle as R};
    Some(match cc.window_handle().ok()?.as_raw() {
        R::Win32(h) => h.hwnd.get() as u64,
        R::Xlib(h) => h.window as u64,
        R::Xcb(h) => h.window.get().into(),
        _ => return None,
    })
}

struct Far<'a>(&'a mut Session, /* Tastenkombinationen gehören dem Server */ bool);

impl Remote for Far<'_> {
    fn mouse(&mut self, event: Mouse, x: i32, y: i32, _: Modifiers) {
        let b = |b| match b {
            Button::Left => rm_rdp::Button::Left,
            Button::Right => rm_rdp::Button::Right,
            Button::Middle => rm_rdp::Button::Middle,
            Button::Back => rm_rdp::Button::Back,
            Button::Forward => rm_rdp::Button::Forward,
        };
        let e = match event {
            Mouse::Move => rm_rdp::Mouse::Move,
            Mouse::Down(k) => rm_rdp::Mouse::Down(b(k)),
            Mouse::Up(k) => rm_rdp::Mouse::Up(b(k)),
            // egui zählt nach links positiv, RDP nach rechts
            Mouse::Wheel { dx, dy } => rm_rdp::Mouse::Wheel { x: -dx * 120, y: dy * 120 },
        };
        self.0.mouse(e, x, y);
    }
    fn keyboard(&mut self, on: bool) {
        self.0.keyboard(on, self.1);
    }
    fn has_keyboard(&self) -> bool {
        self.0.has_keyboard()
    }
}

struct RdpWindow {
    name: String,
    session: Result<Session, String>,
    view: View,
    cursor_seen: u64,
    login: Login,
    remember: bool,
    closing: bool,
    /// Vollbild gewünscht, sobald das Fenster steht
    start_fullscreen: bool,
    /// Ab hier darf verbunden werden: vorher ändert sich die Fenstergröße noch
    settled: Option<Instant>,
    room: Size,
    note: Option<(String, Instant)>,
}

impl RdpWindow {
    fn new(cc: &eframe::CreationContext<'_>, params: Params) -> Self {
        let ctx = &cc.egui_ctx;
        setup_style(ctx);
        Look::load().apply_to_window(cc);
        // Strg+Plus/Minus gehören dem Server
        ctx.options_mut(|o| o.zoom_with_keyboard = false);
        let login = Login { user: params.user, password: params.password, ..Default::default() };
        let wake = ctx.clone();
        let mut session = Session::new(&params.rdp, login.clone(), &rdpsession::certificates(), move || wake.request_repaint());
        let start_fullscreen = session.as_ref().is_ok_and(Session::starts_fullscreen);
        let mut note = params.note;
        match (&mut session, window_number(cc)) {
            (Ok(s), Some(w)) => s.keyboard_for(w),
            (Ok(_), None) => note = "Die Tastatur lässt sich in dieser Umgebung nicht übernehmen.".into(),
            _ => {}
        }
        RdpWindow {
            name: params.name,
            session,
            view: View::new(false),
            cursor_seen: 0,
            login,
            remember: true,
            closing: false,
            start_fullscreen,
            settled: None,
            room: Size { width: 1024, height: 768, scale: 100 },
            note: (!note.is_empty()).then(|| (note, Instant::now() + NOTE)),
        }
    }

    fn phase(&self) -> Phase {
        match &self.session {
            Ok(s) => s.phase(),
            Err(e) => Phase::Failed(e.clone()),
        }
    }

    fn take_image(&mut self, ctx: &egui::Context) {
        let Ok(s) = &self.session else { return };
        for p in s.take_patches() {
            let full = egui::vec2(p.full.0 as f32, p.full.1 as f32);
            let whole = (p.area.w, p.area.h) == p.full;
            let pixels: Vec<Color32> = bytemuck::cast_vec(p.pixels);
            let image = egui::ColorImage::new([p.area.w, p.area.h], pixels);
            match &mut self.view.texture {
                Some(t) if whole => t.set(image, TextureOptions::LINEAR),
                Some(t) if self.view.size == full => t.set_partial([p.area.x, p.area.y], image, TextureOptions::LINEAR),
                None if whole => self.view.texture = Some(ctx.load_texture("fernbild", image, TextureOptions::LINEAR)),
                _ => {
                    s.redraw();
                    ctx.request_repaint();
                    return;
                }
            }
            self.view.size = full;
        }
        if let Some(c) = s.cursor(&mut self.cursor_seen) {
            self.view.hidden = c == Cursor::Hidden;
            self.view.cursor = match c {
                Cursor::Image { width, height, hot, rgba } => {
                    let image = egui::ColorImage::from_rgba_premultiplied([width, height], &rgba);
                    Some((ctx.load_texture("fernzeiger", image, TextureOptions::LINEAR), egui::vec2(hot.0 as f32, hot.1 as f32)))
                }
                _ => None,
            };
        }
    }

    fn leave(&mut self) {
        match &mut self.session {
            Ok(s) => self.view.leave(&mut Far(s, false)),
            Err(_) => self.view.over = false,
        }
    }

    fn set_fullscreen(&mut self, ctx: &egui::Context, on: bool) {
        self.leave();
        self.view.set_fullscreen(ctx, on);
    }

    fn toolbar(&mut self, ui: &mut egui::Ui, phase: &Phase) {
        let p = palette(ui);
        let running = *phase == Phase::Running;
        ui.allocate_ui_with_layout(egui::vec2(ui.available_width(), 34.0), egui::Layout::right_to_left(egui::Align::Center), |ui| {
            ui.spacing_mut().item_spacing.x = 8.0;
            if danger_button(ui, "Trennen").aid("btnDisconnect").on_hover_text("Die Sitzung läuft auf dem Server weiter").clicked() {
                self.closing = true;
            }
            if self.view.fullscreen {
                if icon_button(ui, Icon::Window, "Vollbild beenden (Strg+Alt+Pause)").aid("btnFullscreen").clicked() {
                    self.set_fullscreen(ui.ctx(), false);
                }
                if icon_button(ui, Icon::Minimize, "Minimieren").aid("btnMinimize").clicked() {
                    self.leave();
                    ui.ctx().send_viewport_cmd(egui::ViewportCommand::Minimized(true));
                }
            } else if icon_button(ui, Icon::Fullscreen, "Vollbild (Strg+Alt+Pause)").aid("btnFullscreen").clicked() {
                self.set_fullscreen(ui.ctx(), true);
            }
            ui.add_enabled_ui(running, |ui| {
                if ui.button("Strg+Alt+Entf").aid("btnCtrlAltDel").on_hover_text("Tastenkombination an den Server schicken").clicked() {
                    if let Ok(s) = &self.session {
                        s.press(&[keys::CTRL, keys::ALT, keys::DEL]);
                    }
                }
            });
            let zoom = egui::ComboBox::from_id_salt("zoom").width(118.0).selected_text(self.view.zoom.label()).show_ui(ui, |ui| {
                for z in ZOOMS {
                    ui.selectable_value(&mut self.view.zoom, z, z.label());
                }
            });
            zoom.response.aid("cmbZoom").on_hover_text("Größe des Bildes");
            ui.with_layout(egui::Layout::left_to_right(egui::Align::Center), |ui| {
                let g = fit(ui.painter(), &self.name, egui::FontId::new(15.0, semibold()), p.text, ui.available_width() * 0.55);
                ui.label(g).on_hover_text(self.details());
                let g = fit(ui.painter(), &state_text(phase, self.view.size), egui::FontId::new(12.5, egui::FontFamily::Proportional), p.muted, ui.available_width());
                ui.label(g).aid("lblSessionState");
            });
        });
        if let Some((n, _)) = &self.note {
            ui.colored_label(p.err, n);
        }
    }

    fn details(&self) -> String {
        let host = self.session.as_ref().map(|s| s.host().to_string()).unwrap_or_default();
        format!("Rechner: {host}\nBenutzer: {}\nRDP mit IronRDP {}", self.login.user, rdpsession::core_version())
    }

    fn connect(&mut self, ctx: &egui::Context, phase: &Phase) {
        if *phase != Phase::Ready {
            return;
        }
        let ready = *self.settled.get_or_insert_with(|| Instant::now() + Duration::from_millis(if self.view.fullscreen { 350 } else { 60 }));
        let rest = ready.saturating_duration_since(Instant::now());
        if !rest.is_zero() {
            return ctx.request_repaint_after(rest);
        }
        (self.view.texture, self.view.cursor) = (None, None);
        if let Ok(s) = &mut self.session {
            s.connect(self.room);
        }
        ctx.request_repaint();
    }

    fn dialogs(&mut self, ctx: &egui::Context, phase: &Phase) {
        let Ok(session) = &mut self.session else {
            if let Phase::Failed(text) = phase {
                self.closing |= failed(ctx, text, false).is_some();
            }
            return;
        };
        match phase {
            Phase::Login { error } => {
                let gateway = session.gateway_login().map(str::to_string);
                let host = session.host().to_string();
                let l = &mut self.login;
                let (ok, cancel) = modal(ctx, "rdplogin", 440.0, "Anmeldung", |ui| {
                    ui.label(RichText::new(format!("{} ({host})", self.name)).color(muted(ui)));
                    let w = ui.available_width();
                    let mut enter = false;
                    let mut field = |ui: &mut egui::Ui, label: &str, text: &mut String, secret: bool, focus: bool, aid: &str| {
                        labeled(ui, label, w, |ui| {
                            let edit = line_edit(text).password(secret);
                            let r = if focus { focused_field(ui, edit) } else { ui.add(edit) }.secret().aid(aid);
                            enter |= r.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
                        });
                    };
                    let known = !l.user.is_empty();
                    field(ui, "Benutzer (auch FIRMA\\name oder name@firma.example)", &mut l.user, false, !known, "txtRdpUser");
                    field(ui, "Kennwort", &mut l.password, true, known, "txtRdpPassword");
                    if let Some(g) = &gateway {
                        field(ui, &format!("Benutzer für das Gateway {g}"), &mut l.gateway_user, false, false, "txtGatewayUser");
                        field(ui, "Kennwort für das Gateway", &mut l.gateway_password, true, false, "txtGatewayPassword");
                    }
                    hint(ui, "Wird nicht gespeichert.");
                    error_line(ui, error.as_deref().unwrap_or_default());
                    let mut out = (enter, false);
                    footer(ui, |ui| {
                        out.1 = ui.button("Abbrechen").aid("btnCancel").clicked() || escape_pressed(ctx);
                        out.0 |= primary_button(ui, "Verbinden").aid("btnLogin").clicked();
                    });
                    out
                });
                let complete = !l.user.trim().is_empty() && !l.password.is_empty() && (gateway.is_none() || (!l.gateway_user.trim().is_empty() && !l.gateway_password.is_empty()));
                if cancel {
                    self.closing = true;
                } else if ok && complete {
                    session.set_login(l.clone());
                    // nach einem falschen Kennwort leer anfangen
                    l.password.zeroize();
                }
            }
            Phase::Certificate { host, fingerprint, changed, reason } => {
                let title = if *changed { "Zertifikat hat sich geändert" } else { "Unbekanntes Zertifikat" };
                let answer = modal(ctx, "rdpcert", 540.0, title, |ui| {
                    if *changed {
                        ui.colored_label(palette(ui).err, format!("„{host}“ weist sich mit einem anderen Zertifikat aus als bisher."));
                        ui.label("Das ist normal, wenn der Rechner neu aufgesetzt oder sein Zertifikat erneuert wurde. Es kann aber auch heißen, dass sich jemand dazwischengeschaltet hat. Im Zweifel abbrechen und nachfragen.");
                    } else {
                        ui.label(format!("Die Echtheit von „{host}“ lässt sich nicht prüfen. Bei Windows-Rechnern ist das üblich, denn sie stellen sich ihr Zertifikat selbst aus."));
                    }
                    ui.add_space(4.0);
                    ui.label(RichText::new("Fingerabdruck (SHA-256)").size(12.5).color(muted(ui)));
                    let (a, b) = fingerprint.split_at(fingerprint.len().min(48));
                    ui.label(RichText::new(format!("{a}\n{b}")).monospace().size(12.0)).on_hover_text(reason);
                    ui.checkbox(&mut self.remember, "Merken und bei diesem Rechner nicht mehr fragen").aid("chkRememberCert");
                    let mut answer = None;
                    footer(ui, |ui| {
                        let mut no = |ui: &mut egui::Ui, main: bool| {
                            let r = if main { primary_button(ui, "Abbrechen") } else { ui.button("Abbrechen") };
                            if r.aid("btnCancel").clicked() || escape_pressed(ctx) {
                                answer = Some(false);
                            }
                        };
                        no(ui, *changed);
                        let r = if *changed { ui.button("Trotzdem verbinden") } else { primary_button(ui, "Verbinden") };
                        if r.aid("btnTrust").clicked() {
                            answer = Some(true);
                        }
                    });
                    answer
                });
                match answer {
                    Some(true) => {
                        if let Err(e) = session.trust(self.remember) {
                            self.note = Some((e, Instant::now() + NOTE));
                        }
                    }
                    Some(false) => self.closing = true,
                    None => {}
                }
            }
            Phase::NoNla => {
                let answer = modal(ctx, "rdpnonla", 500.0, "Server ohne NLA", |ui| {
                    ui.label("Der Server unterstützt keine Anmeldung auf Netzwerkebene (NLA). Das ist zum Beispiel bei Linux mit xrdp so.");
                    hint(ui, "Beim Verbinden ohne NLA wird das gespeicherte Kennwort nicht übergeben. Die Anmeldung erfolgt auf dem Bildschirm des Servers. Bei einem Windows-Rechner, der sonst NLA verwendet, besser abbrechen.");
                    let mut answer = None;
                    footer(ui, |ui| {
                        if ui.button("Abbrechen").aid("btnCancel").clicked() || escape_pressed(ctx) {
                            answer = Some(false);
                        }
                        if primary_button(ui, "Ohne NLA verbinden").aid("btnNoNla").clicked() {
                            answer = Some(true);
                        }
                    });
                    answer
                });
                match answer {
                    Some(true) => session.without_nla(),
                    Some(false) => self.closing = true,
                    None => {}
                }
            }
            Phase::Failed(text) => match failed(ctx, text, true) {
                Some(true) => session.again(),
                Some(false) => self.closing = true,
                None => {}
            },
            Phase::Closed => self.closing = true,
            _ => {}
        }
    }
}

/// Meldung nach einem Fehler: `Some(true)` = noch einmal versuchen
fn failed(ctx: &egui::Context, text: &str, can_retry: bool) -> Option<bool> {
    modal(ctx, "rdpfailed", 480.0, "Verbindung getrennt", |ui| {
        ui.label(text);
        let mut answer = None;
        footer(ui, |ui| {
            if ui.button("Schließen").aid("btnClose").clicked() || escape_pressed(ctx) {
                answer = Some(false);
            }
            if can_retry && primary_button(ui, "Erneut verbinden").aid("btnReconnect").clicked() {
                answer = Some(true);
            }
        });
        answer
    })
}

fn state_text(phase: &Phase, size: egui::Vec2) -> String {
    match phase {
        Phase::Login { .. } => "Anmeldung".into(),
        Phase::Ready | Phase::Connecting => "Verbinde …".into(),
        Phase::Certificate { .. } | Phase::NoNla => "Rückfrage".into(),
        Phase::Running => format!("verschlüsselt · {} × {}", size.x, size.y),
        Phase::Reconnecting(..) => "unterbrochen".into(),
        Phase::Failed(_) | Phase::Closed => "getrennt".into(),
    }
}

impl eframe::App for RdpWindow {
    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        let ctx = ui.ctx().clone();
        let p = palette(ui);
        if std::mem::take(&mut self.start_fullscreen) {
            self.set_fullscreen(&ctx, true);
        }
        self.take_image(&ctx);
        let phase = self.phase();
        if self.session.as_ref().is_ok_and(Session::take_fullscreen_key) {
            self.set_fullscreen(&ctx, !self.view.fullscreen);
        }
        if let Ok(s) = &self.session {
            let mut new = s.take_notes();
            if !new.is_empty() {
                new.extend(self.note.take().map(|n| n.0));
                self.note = Some((new.join(" "), Instant::now() + NOTE));
            }
        }
        if let Some((_, until)) = self.note {
            match until.checked_duration_since(Instant::now()) {
                Some(rest) => ctx.request_repaint_after(rest),
                None => self.note = None,
            }
        }
        if !self.view.fullscreen {
            egui::Panel::top("leiste").frame(egui::Frame::new().fill(p.surface).inner_margin(egui::Margin::symmetric(12, 7))).show(ui, |ui| self.toolbar(ui, &phase));
        }
        let running = phase == Phase::Running;
        egui::CentralPanel::no_frame().frame(egui::Frame::new().fill(if running { Color32::BLACK } else { p.bg })).show(ui, |ui| {
            let (room, ppp) = (ui.available_size(), ctx.pixels_per_point());
            // ein Hinweis in der Leiste soll nicht die Auflösung des Servers ändern
            if self.note.is_none() || self.view.fullscreen || !running {
                self.room = Size::fit((room.x * ppp).round(), (room.y * ppp).round(), ppp);
            }
            let Ok(s) = &mut self.session else { return };
            if running {
                let d = Rect { x: 0, y: 0, w: self.view.size.x as i32, h: self.view.size.y as i32 };
                let combos = s.combos_remote(self.view.fullscreen);
                self.view.screen(ui, &mut Far(s, combos), d, true);
            } else {
                self.view.leave(&mut Far(s, false));
                match &phase {
                    Phase::Ready | Phase::Connecting => waiting(ui, &format!("Verbinde mit {} …", s.host())),
                    Phase::Reconnecting(n, of) => waiting(ui, &format!("Verbindung unterbrochen – neuer Versuch {n} von {of} …")),
                    _ => {}
                }
            }
        });
        if self.view.fullscreen {
            let mut view = std::mem::replace(&mut self.view, View::new(false));
            let stay = !running || self.note.is_some();
            view.floating_bar(&ctx, p, stay, |view, ui| {
                std::mem::swap(&mut self.view, view);
                self.toolbar(ui, &phase);
                std::mem::swap(&mut self.view, view);
            });
            self.view = view;
        }
        if !self.closing {
            self.dialogs(&ctx, &phase);
            self.connect(&ctx, &phase);
        }
        if self.closing {
            self.leave();
            if let Ok(s) = &mut self.session {
                s.close();
            }
            ctx.send_viewport_cmd(egui::ViewportCommand::Close);
        } else if let Ok(s) = &mut self.session {
            if let Some(again) = s.tick(self.room) {
                ctx.request_repaint_after(again);
            }
            if running {
                // Fokus auch ohne neues Bild auffrischen
                ctx.request_repaint_after(Duration::from_millis(1000));
            }
        }
    }

    fn on_exit(&mut self, _gl: Option<&eframe::glow::Context>) {
        self.leave();
        // Drop trennt die Verbindung
        self.session = Err(String::new());
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn states() {
        assert_eq!(state_text(&Phase::Running, egui::vec2(1920.0, 1080.0)), "verschlüsselt · 1920 × 1080");
        assert_eq!(state_text(&Phase::Failed("x".into()), egui::Vec2::ZERO), "getrennt");
    }
}

/// Echte Sitzung gegen einen eigenen Testserver (docs/RDP.md), ohne Maus und Tastatur dieses Rechners zu benutzen:
/// `RM_RDPWIN_TEST=<Datei mit den Angaben als JSON>` `RM_RDPWIN_PW=<Testkennwort>` `RM_RDPWIN_OUT=<Ordner>` `RM_RDPWIN_SCRIPT="bis:Running;s:bild;q"`
/// Schritte: bis:<Phase> wartet, s:<Name> Foto, ja nimmt Zertifikat bzw. fehlende NLA an, pw gibt das Testkennwort ein, enter,
/// c/r:x,y klickt beim Server, w:x,y,n dreht das Rad, o:x,y klickt ins Fenster (x ab der Mitte), t:<Text> tippt, k nennt den Stand der Tastatur,
/// voll:1/0, z:b,h Fenstergröße, i nennt Größen und Änderungen, e:<ms> wartet, kopie:/einf:<Text> Zwischenablage hier, q trennt.
///  cargo test --bin remote-manager-integriert rdpwin_live -- --ignored
#[cfg(test)]
mod live {
    use super::*;
    use crate::fernbild::type_text;
    use std::path::PathBuf;

    struct Live {
        w: RdpWindow,
        pw: String,
        script: Vec<String>,
        out: PathBuf,
        next: Instant,
        started: Instant,
        queue: Vec<egui::Event>,
        last: Phase,
        frames: u32,
        ticks: Instant,
        before: Option<String>,
    }

    impl Live {
        fn say(&self, text: String) {
            println!("{:>6} ms  {text}", self.started.elapsed().as_millis());
        }

        fn click(&mut self, p: egui::Pos2, button: egui::PointerButton) {
            let press = |pressed| egui::Event::PointerButton { pos: p, button, pressed, modifiers: Default::default() };
            self.queue.extend([egui::Event::PointerMoved(p), egui::Event::PointerMoved(p), press(true), press(false)]);
        }

        fn step(&mut self, ctx: &egui::Context) {
            let phase = self.w.phase();
            if phase != self.last {
                self.say(format!("{phase:?}"));
                self.last = phase.clone();
            }
            if Instant::now() < self.next || !self.queue.is_empty() || self.script.is_empty() {
                return;
            }
            if let Some(p) = self.script[0].strip_prefix("bis:") {
                if !format!("{phase:?}").starts_with(p) {
                    if self.next.elapsed() > Duration::from_secs(12) {
                        self.say(format!("{p} kam nicht, Stand: {phase:?}, offen: {}", self.script.len()));
                        self.w.closing = true;
                    }
                    return;
                }
            }
            let cmd = self.script.remove(0);
            self.next = Instant::now() + Duration::from_millis(400);
            self.say(format!("> {cmd}"));
            let (kind, rest) = cmd.split_once(':').unwrap_or((&cmd, ""));
            let n: Vec<f32> = rest.split(',').filter_map(|v| v.parse().ok()).collect();
            let at = |x: f32, y: f32| {
                let r = ctx.read_response(egui::Id::unique("fernbild")).map(|r| r.rect).unwrap_or(egui::Rect::ZERO);
                r.min + egui::vec2((x + 0.5) / self.w.view.size.x * r.width(), (y + 0.5) / self.w.view.size.y * r.height())
            };
            match kind {
                "bis" => {}
                "s" => {
                    let file = self.out.join(format!("{rest}.png"));
                    ctx.send_viewport_cmd(egui::ViewportCommand::Screenshot(egui::ScreenshotCallback::new(move |img| {
                        std::fs::write(&file, crate::icon::encode_png(img.as_raw(), img.size[0] as u32, img.size[1] as u32)).unwrap();
                    })));
                }
                "ja" => {
                    if let Ok(s) = &mut self.w.session {
                        if phase == Phase::NoNla { s.without_nla() } else { s.trust(true).unwrap() }
                    }
                }
                "pw" => *self.w.login.password = self.pw.clone(),
                "enter" => {
                    let e = |pressed| egui::Event::Key { key: egui::Key::Enter, physical_key: None, pressed, repeat: false, modifiers: Default::default() };
                    self.queue.extend([e(true), e(false)]);
                }
                "c" => self.click(at(n[0], n[1]), egui::PointerButton::Primary),
                "r" => self.click(at(n[0], n[1]), egui::PointerButton::Secondary),
                "o" => self.click(egui::pos2(ctx.content_rect().center().x + n[0], n[1]), egui::PointerButton::Primary),
                "w" => {
                    let p = at(n[0], n[1]);
                    self.queue.extend([egui::Event::PointerMoved(p), egui::Event::PointerMoved(p)]);
                    self.queue.push(egui::Event::MouseWheel { unit: egui::MouseWheelUnit::Line, delta: egui::vec2(0.0, n[2]), phase: egui::TouchPhase::Move, source: egui::MouseWheelSource::Unknown, modifiers: Default::default() });
                }
                "k" => {
                    let has = self.w.session.as_ref().is_ok_and(Session::has_keyboard);
                    println!("           Tastatur beim Server: {has}, gewünscht: {}, Zeiger über dem Bild: {}", self.w.view.typing, self.w.view.over);
                }
                "front" => ctx.send_viewport_cmd(egui::ViewportCommand::Focus),
                "t" => {
                    let has = self.w.session.as_ref().is_ok_and(Session::has_keyboard);
                    println!("           tippen, Tastatur beim Server: {has}");
                    if has {
                        let text = rest.to_string();
                        std::thread::spawn(move || type_text(&text));
                        self.next = Instant::now() + Duration::from_millis(500 + 60 * rest.len() as u64);
                    }
                }
                "voll" => self.w.set_fullscreen(ctx, rest == "1"),
                "z" => ctx.send_viewport_cmd(egui::ViewportCommand::InnerSize(egui::vec2(n[0], n[1]))),
                "i" => {
                    let updates = self.w.session.as_ref().map(Session::updates).unwrap_or_default();
                    println!("           Bild {:?}, Platz {:?}, Vollbild {}, Änderungen {updates:?}, Bilder je Sekunde {:.0}, Hinweis {:?}", self.w.view.size, self.w.room, self.w.view.fullscreen, self.frames as f32 / self.ticks.elapsed().as_secs_f32(), self.w.note.as_ref().map(|n| &n.0));
                    (self.frames, self.ticks) = (0, Instant::now());
                }
                "e" => self.next = Instant::now() + Duration::from_millis(n[0] as u64),
                "kopie" => {
                    let mut c = arboard::Clipboard::new().unwrap();
                    if self.before.is_none() {
                        self.before = Some(c.get_text().unwrap_or_default());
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
            self.frames += 1;
            self.w.ui(ui, frame);
            self.step(&ctx);
            if self.script.is_empty() && self.queue.is_empty() && Instant::now() > self.next {
                self.w.closing = true;
            }
            ctx.request_repaint_after(Duration::from_millis(15));
            if self.started.elapsed() > Duration::from_secs(55) {
                println!("Zeit abgelaufen bei {:?}", self.script);
                self.w.closing = true;
            }
        }

        fn raw_input_hook(&mut self, ctx: &egui::Context, raw: &mut egui::RawInput) {
            // was an Tasten hier statt beim Server ankommt, soll auffallen
            if self.w.phase() == Phase::Running {
                for e in raw.events.iter().filter(|e| matches!(e, egui::Event::Key { .. } | egui::Event::Text(_))) {
                    println!("{:>6} ms  hier angekommen: {e:?}", self.started.elapsed().as_millis());
                }
            }
            raw.events.retain(|e| !matches!(e, egui::Event::PointerMoved(_) | egui::Event::PointerGone | egui::Event::PointerButton { .. }));
            if std::env::var_os("RM_SESSION_REAL").is_none() {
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
    #[ignore = "öffnet ein Fenster und braucht den Testserver aus docs/RDP.md"]
    fn rdpwin_live() {
        let var = |k: &str| std::env::var(k).unwrap_or_default();
        let Some(mut params) = Params::from_json(&std::fs::read_to_string(var("RM_RDPWIN_TEST")).unwrap_or_default()) else { panic!("RM_RDPWIN_TEST fehlt") };
        if std::env::var_os("RM_RDPWIN_GLEICH").is_some() {
            *params.password = var("RM_RDPWIN_PW");
        }
        let options = eframe::NativeOptions { viewport: viewport(&params), event_loop_builder: event_loop(true), ..Default::default() };
        let script = var("RM_RDPWIN_SCRIPT").split(';').filter(|s| !s.is_empty()).map(str::to_string).collect();
        let (pw, out, now) = (var("RM_RDPWIN_PW"), PathBuf::from(var("RM_RDPWIN_OUT")), Instant::now());
        eframe::run_native(
            "remote-manager-integriert-rdptest",
            options,
            Box::new(move |cc| Ok(Box::new(Live { w: RdpWindow::new(cc, params), pw, script, out, next: now, started: now, queue: Vec::new(), last: Phase::Closed, frames: 0, ticks: now, before: None }))),
        )
        .unwrap();
        println!("Ende nach {} ms", now.elapsed().as_millis());
    }
}
