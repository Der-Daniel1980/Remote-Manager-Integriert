//! Verbindung und Anmeldung einer eingebauten RustDesk-Sitzung, gemeinsam für das Bild (`sessionui`), Dateien (`dateien`) und Terminal
//! (`terminal`): Kennwort, zweiter Faktor, Warnungen, Fehler, Titelzeile. Alles, was mit dem Netz zu tun hat, steckt in `rm_kern::viewer`.

use crate::dialogs::{error_line, escape_pressed, focused_field, modal};
use crate::fernbild::waiting;
use crate::widgets::*;
use eframe::egui::{self, RichText};
use rm_kern::viewer::{self, Phase, ServerConfig, Status, Viewer};
use rmcore::session::{Kind, Params, SessionServer};
use zeroize::Zeroizing;

pub fn viewport(p: &Params, size: [f32; 2], min: [f32; 2]) -> egui::ViewportBuilder {
    egui::ViewportBuilder::default().with_title(title(p)).with_app_id("remote-manager-integriert").with_inner_size(size).with_min_inner_size(min).with_icon(app_icon())
}

fn title(p: &Params) -> String {
    let id = grouped(&p.id);
    let what = match p.kind {
        Kind::Screen => "",
        Kind::Files => "Dateien – ",
        Kind::Terminal => "Terminal – ",
    };
    if p.name.is_empty() || p.name == p.id { format!("{what}{id} – {APP_NAME}") } else { format!("{what}{} ({id}) – {APP_NAME}", p.name) }
}

/// 123456789 → „123 456 789“
pub fn grouped(id: &str) -> String {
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

/// Kurzer Zustand für die Leiste: (Text, warnen?)
pub fn state_text(s: &Status) -> (String, bool) {
    let text = match &s.phase {
        Phase::Connecting => "Verbinde …",
        Phase::Password { .. } | Phase::SecondFactor { .. } | Phase::ChooseSession => "Anmeldung",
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

/// Im Tresor gespeichertes Kennwort. Es geht genau einmal von selbst an das Gerät; passt es nicht, wird gefragt (RustDesk sperrt nach
/// mehreren Fehlversuchen).
#[derive(Default)]
struct Stored {
    password: Zeroizing<String>,
    sent: bool,
    /// Es gab eines, auch wenn es inzwischen verschickt oder verworfen ist
    given: bool,
}

impl Stored {
    fn new(password: Zeroizing<String>) -> Self {
        Stored { given: !password.is_empty(), password, sent: false }
    }

    /// Fragt das Gerät jetzt danach, und darf es hinaus? Nur verschlüsselt und nie an ein Gerät mit einem anderen Schlüssel
    fn wanted(&mut self, s: &Status) -> bool {
        if s.key_changed || s.encrypted == Some(false) {
            self.password = Zeroizing::default();
        }
        s.phase == (Phase::Password { wrong: false }) && s.encrypted == Some(true) && !self.password.is_empty()
    }

    /// Jetzt schicken? `known`: Das Gerät ist bekannt, oder der Nutzer hat gerade zugestimmt
    fn take(&mut self, s: &Status, known: bool) -> Option<Zeroizing<String>> {
        if !self.wanted(s) || !known {
            return None;
        }
        self.sent = true;
        Some(std::mem::take(&mut self.password))
    }
}

/// So lange (Sekunden) muss nach dem Annehmen am Gerät hier Ruhe sein: ohne und mit angefangenem Kennwort
const QUIET: f64 = 0.5;
const QUIET_TYPED: f64 = 2.0;

/// Tippt oder klickt hier gerade jemand?
fn typing(e: &egui::Event) -> bool {
    use egui::Event::*;
    matches!(e, Key { .. } | Text(_) | Paste(_) | Ime(_) | PointerButton { .. })
}

/// Verbindung eines Fensters samt den Fragen, die dazugehören
pub struct Link {
    pub params: Params,
    pub viewer: Result<Viewer, String>,
    pub password: Zeroizing<String>,
    code: Zeroizing<String>,
    stored: Stored,
    /// Kennwort oder Code gefragt und noch nicht abgeschickt
    asked: bool,
    /// Am Gerät angenommen, während hier gefragt wurde: weiter ab dieser Zeit (egui), jede Eingabe schiebt sie hinaus
    hold: Option<f64>,
    pub closing: bool,
    /// Um den Schlüssel des Geräts hat sich [`Link::ready`] gekümmert
    remembered: bool,
    /// In dieser Verbindung ging ein Kennwort an das Gerät
    trusted: bool,
}

impl Link {
    pub fn new(ctx: &egui::Context, mut params: Params) -> Self {
        let stored = Stored::new(std::mem::take(&mut params.password));
        viewer::set_server(&server_config(&params.server));
        let kind = match params.kind {
            Kind::Screen => viewer::Kind::Screen,
            Kind::Files => viewer::Kind::Files,
            Kind::Terminal => viewer::Kind::Terminal,
        };
        let wake = ctx.clone();
        let viewer = Viewer::connect(kind, &params.id, params.server.always_relay, &params.device_key, move || wake.request_repaint());
        Link { params, viewer, password: Zeroizing::new(String::new()), code: Zeroizing::new(String::new()), stored, asked: false, hold: None, closing: false, remembered: false, trusted: false }
    }

    pub fn status(&self) -> Status {
        match &self.viewer {
            Ok(v) => v.status(),
            Err(e) => Status { phase: Phase::Failed { title: "Verbindung nicht möglich".into(), text: e.clone(), relay: false }, ..Default::default() },
        }
    }

    /// Angemeldet, und der Schlüssel des Geräts ist der bekannte
    pub fn ready(&mut self, ctx: &egui::Context, s: &Status) -> bool {
        let (now, busy) = ctx.input(|i| (i.time, i.events.iter().any(typing)));
        if self.asked && !matches!(s.phase, Phase::Password { .. } | Phase::SecondFactor { .. }) {
            // Am Gerät angenommen, während hier vielleicht noch getippt wird: Der Rest des Kennworts darf nicht in der Shell landen
            let typed = busy || !self.password.is_empty() || !self.code.is_empty();
            (self.asked, self.hold) = (false, Some(now + if typed { QUIET_TYPED } else { QUIET }));
            self.password = Zeroizing::new(String::new());
            self.code = Zeroizing::new(String::new());
        }
        if let Some(until) = self.hold {
            let until = if busy { until.max(now + QUIET_TYPED) } else { until };
            self.hold = (now < until).then_some(until);
            if self.hold.is_some() {
                ctx.request_repaint_after(std::time::Duration::from_secs_f64(until - now));
            }
        }
        let ready = s.phase == Phase::Running && !s.key_changed && self.hold.is_none();
        if ready && !self.remembered && let Ok(v) = &self.viewer {
            // Nimmt ein noch unbekanntes Gerät die Verbindung an, ohne nach dem gespeicherten Kennwort zu fragen, bekäme es das sonst beim
            // nächsten Mal ungefragt
            if !self.stored.given || self.trusted || v.key_known() {
                v.remember_key();
                if self.stored.given && s.encrypted == Some(true) {
                    rmcore::session::report_device_key(&v.key_fingerprints().1);
                }
            }
            self.remembered = true;
        }
        ready
    }

    /// Name und Zustand in der Leiste, von links nach rechts
    pub fn heading(&self, ui: &mut egui::Ui, s: &Status) {
        let p = palette(ui);
        ui.with_layout(egui::Layout::left_to_right(egui::Align::Center), |ui| {
            let name = if self.params.name.is_empty() { grouped(&self.params.id) } else { self.params.name.clone() };
            let g = fit(ui.painter(), &name, egui::FontId::new(15.0, semibold()), p.text, ui.available_width() * 0.55);
            ui.label(g).on_hover_text(details(&self.params, s));
            let (text, warn) = state_text(s);
            let small = egui::FontId::new(12.5, egui::FontFamily::Proportional);
            let g = fit(ui.painter(), &text, small, if warn { p.err } else { p.muted }, ui.available_width());
            ui.label(g).aid("lblSessionState");
        });
    }

    pub fn wait(&self, ui: &mut egui::Ui, s: &Status) {
        match s.phase {
            Phase::Connecting => waiting(ui, &format!("Verbinde mit {} …", grouped(&self.params.id))),
            Phase::WaitForAccept => waiting(ui, "Bitte die Verbindung am Gerät annehmen."),
            Phase::WaitForImage | Phase::Running if self.hold.is_some() => waiting(ui, "Am Gerät angenommen – gleich geht es weiter …"),
            Phase::WaitForImage => waiting(ui, "Angemeldet – warte auf das Bild …"),
            _ => {}
        }
    }

    /// Fragen und Fehler anzeigen; true = es wird neu verbunden
    pub fn dialogs(&mut self, ctx: &egui::Context, s: &Status) -> bool {
        let known = self.viewer.as_ref().is_ok_and(Viewer::key_known);
        if let (Some(pw), Ok(v)) = (self.stored.take(s, known), &self.viewer) {
            v.login(&pw);
            self.trusted = true;
            return false;
        }
        if s.key_changed && !s.phase.ended() {
            self.other_key(ctx);
            return false;
        }
        if self.stored.wanted(s) {
            self.new_device(ctx, s);
            return false;
        }
        match &s.phase {
            Phase::Password { wrong } => {
                let ok = self.ask(ctx, "Kennwort", "Kennwort des Geräts", if !wrong {
                    ""
                } else if self.stored.sent {
                    "Das im Tresor gespeicherte Kennwort ist falsch. Ändern lässt es sich unter „Verbindung bearbeiten“."
                } else {
                    "Das Kennwort ist falsch."
                }, true);
                self.asked = !ok || self.password.is_empty();
                if !self.asked {
                    let pw = Zeroizing::new(std::mem::take(&mut *self.password));
                    self.stored.sent = false;
                    if let Ok(v) = &self.viewer {
                        v.login(&pw);
                        self.trusted = true;
                    }
                }
            }
            Phase::SecondFactor { wrong } => {
                let ok = self.ask(ctx, "Zwei-Faktor-Anmeldung", "Code aus der Authenticator-App", if *wrong { "Der Code ist falsch." } else { "" }, false);
                self.asked = !ok || self.code.trim().is_empty();
                if !self.asked {
                    let code = Zeroizing::new(std::mem::take(&mut *self.code));
                    if let Ok(v) = &self.viewer {
                        v.send_code(&code);
                    }
                }
            }
            Phase::ChooseSession => self.choose_session(ctx, s),
            Phase::Insecure { text, known } => self.insecure(ctx, text, *known),
            Phase::Failed { title, text, relay } => return self.failed(ctx, title, text, *relay),
            Phase::Closed => self.closing = true,
            _ => {}
        }
        false
    }

    fn insecure(&mut self, ctx: &egui::Context, text: &str, known: bool) {
        // Dateien und eine Shell gehen nie offen durchs Netz; das Bild nur, wenn der Nutzer es ausdrücklich will
        let may = self.params.kind == Kind::Screen && !known;
        let answer = modal(ctx, "insecure", 460.0, "Verbindung nicht verschlüsselt", |ui| {
            ui.label(text);
            hint(ui, if may {
                "Kennwort, Bild und Eingaben wären unterwegs lesbar. Im Zweifel abbrechen und Schlüssel und Server prüfen."
            } else if known {
                "Bisher war die Verbindung zu diesem Gerät verschlüsselt. Womöglich greift unterwegs jemand ein, daher geht es hier nicht weiter."
            } else {
                "Dateien und Terminal gibt es nur verschlüsselt. Bitte Schlüssel und Server prüfen."
            });
            let mut answer = None;
            footer(ui, |ui| {
                if primary_button(ui, "Abbrechen").aid("btnCancel").clicked() || escape_pressed(ctx) {
                    answer = Some(false);
                }
                if may && ui.button("Trotzdem verbinden").aid("btnInsecure").clicked() {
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

    /// Gespeichertes Kennwort für ein Gerät, mit dem noch niemand verbunden war: erst nach Zustimmung
    fn new_device(&mut self, ctx: &egui::Context, s: &Status) {
        let key = self.viewer.as_ref().map(|v| v.key_fingerprints().1).unwrap_or_default();
        let answer = modal(ctx, "newdevice", 480.0, "Gerät noch nicht bekannt", |ui| {
            ui.label(format!("Das Gerät {} ist hier noch nicht bekannt. Soll das gespeicherte Kennwort dorthin geschickt werden?", grouped(&self.params.id)));
            hint(ui, "Den Fingerabdruck zeigt RustDesk am Gerät unter „Über“. Ist es dort ein anderer, meldet sich ein fremdes Gerät: Dann abbrechen. Gefragt wird nur beim ersten Mal.");
            field_label(ui, "Fingerabdruck");
            ui.add(egui::Label::new(RichText::new(&key).monospace().size(12.0)).wrap()).aid("lblNewKey");
            let mut answer = None;
            footer(ui, |ui| {
                if ui.button("Abbrechen").aid("btnCancel").clicked() || escape_pressed(ctx) {
                    answer = Some(false);
                }
                if primary_button(ui, "Kennwort schicken").aid("btnSendPassword").clicked() {
                    answer = Some(true);
                }
            });
            answer
        });
        // Nimmt inzwischen jemand am Gerät an, darf ein Klick auf diese Frage nicht mehr dort landen
        self.asked = answer.is_none();
        match (answer, &self.viewer) {
            (Some(true), Ok(v)) => {
                if let Some(pw) = self.stored.take(s, true) {
                    v.login(&pw);
                    self.trusted = true;
                }
            }
            (Some(_), _) => self.closing = true,
            _ => {}
        }
    }

    fn other_key(&mut self, ctx: &egui::Context) {
        let (old, new) = self.viewer.as_ref().map(Viewer::key_fingerprints).unwrap_or_default();
        let answer = modal(ctx, "otherkey", 480.0, "Das Gerät hat einen anderen Schlüssel", |ui| {
            ui.label(format!("Unter der ID {} meldet sich ein Gerät mit einem anderen Schlüssel als bei der letzten Anmeldung.", grouped(&self.params.id)));
            hint(ui, "Das ist normal, wenn RustDesk dort neu installiert oder das Gerät ersetzt wurde. Sonst gibt sich womöglich ein fremdes Gerät dafür aus: Dann abbrechen. Den Fingerabdruck zeigt RustDesk am Gerät unter „Über“.");
            for (label, key, aid) in [("Bisher", &old, "lblOldKey"), ("Jetzt", &new, "lblNewKey")] {
                field_label(ui, label);
                ui.add(egui::Label::new(RichText::new(key).monospace().size(12.0)).wrap()).aid(aid);
            }
            let mut answer = None;
            footer(ui, |ui| {
                if primary_button(ui, "Abbrechen").aid("btnCancel").clicked() || escape_pressed(ctx) {
                    answer = Some(false);
                }
                if ui.button("Neuem Schlüssel vertrauen").aid("btnTrustKey").clicked() {
                    answer = Some(true);
                }
            });
            answer
        });
        match (answer, &self.viewer) {
            (Some(true), Ok(v)) => v.accept_key(),
            (Some(_), _) => self.closing = true,
            _ => {}
        }
    }

    fn choose_session(&mut self, ctx: &egui::Context, s: &Status) {
        let (chosen, cancel) = modal(ctx, "winsession", 420.0, "Welche Windows-Sitzung?", |ui| {
            ui.label("Am Gerät sind mehrere Benutzer angemeldet.");
            let mut chosen = None;
            egui::ScrollArea::vertical().max_height(260.0).show(ui, |ui| {
                for (number, name) in &s.sessions {
                    if list_row(ui, false, &viewer::shown_name(name), "").aid(&format!("optSession{number}")).clicked() {
                        chosen = Some(*number);
                    }
                }
            });
            let mut cancel = false;
            footer(ui, |ui| cancel = ui.button("Abbrechen").aid("btnCancel").clicked() || escape_pressed(ctx));
            (chosen, cancel)
        });
        if let (Some(n), Ok(v)) = (chosen, &self.viewer) {
            v.choose_session(n);
        }
        self.closing |= cancel;
    }

    fn failed(&mut self, ctx: &egui::Context, title: &str, text: &str, relay: bool) -> bool {
        let can_retry = self.viewer.is_ok();
        let answer = modal(ctx, "failed", 480.0, title, |ui| {
            ui.label(text);
            let mut answer = None;
            footer(ui, |ui| {
                if ui.button("Schließen").aid("btnClose").clicked() || escape_pressed(ctx) {
                    answer = Some((false, false));
                }
                if can_retry && relay && ui.button("Über Relay versuchen").aid("btnRelay").clicked() {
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
                (self.remembered, self.hold, self.asked, self.trusted) = (false, None, false, false);
                return true;
            }
            (Some(_), _) => self.closing = true,
            _ => {}
        }
        false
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
                let r = focused_field(ui, line_edit(field).password(secret)).aid(if secret { "txtRemotePassword" } else { "txtRemoteCode" }).secret();
                enter = r.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
            });
            if secret {
                hint(ui, "Gilt nur für dieses Fenster. Dauerhaft speichern lässt es sich unter „Verbindung bearbeiten“. Wer am Gerät sitzt, kann die Verbindung auch dort annehmen.");
            }
            error_line(ui, error);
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

    pub fn close(&mut self) {
        if let Ok(v) = &mut self.viewer {
            v.close();
        }
    }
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
    fn title_says_what_the_window_does() {
        let mut p = Params { id: "123456789".into(), name: "Kasse".into(), ..Default::default() };
        assert_eq!(title(&p), format!("Kasse (123 456 789) – {APP_NAME}"));
        p.kind = Kind::Files;
        assert_eq!(title(&p), format!("Dateien – Kasse (123 456 789) – {APP_NAME}"));
        (p.kind, p.name) = (Kind::Terminal, String::new());
        assert_eq!(title(&p), format!("Terminal – 123 456 789 – {APP_NAME}"));
    }

    #[test]
    fn stored_password_is_sent_once() {
        let new = || Stored::new("geheim".to_string().into());
        let ask = Status { phase: Phase::Password { wrong: false }, encrypted: Some(true), ..Default::default() };
        let mut s = new();
        assert!(s.take(&Status { phase: Phase::Connecting, ..ask.clone() }, true).is_none());
        assert!(s.take(&Status { encrypted: None, ..ask.clone() }, true).is_none(), "noch unklar, ob verschlüsselt");
        assert!(s.take(&ask, false).is_none() && s.wanted(&ask), "unbekanntes Gerät: erst fragen");
        assert_eq!(s.take(&ask, true).unwrap().as_str(), "geheim");
        assert!(s.sent && s.given && !s.wanted(&ask) && s.take(&ask, true).is_none(), "auch nach erneutem Verbinden nicht noch einmal");
        assert!(new().take(&Status { phase: Phase::Password { wrong: true }, ..ask.clone() }, true).is_none());
        // anderer Geräteschlüssel oder unverschlüsselt: gar nicht mehr, auch wenn der Nutzer danach zustimmt
        for bad in [Status { key_changed: true, ..ask.clone() }, Status { encrypted: Some(false), ..ask.clone() }] {
            let mut s = new();
            assert!(s.take(&bad, true).is_none() && !s.wanted(&bad) && s.take(&ask, true).is_none());
        }
    }

    /// Unbekanntes Gerät: Das gespeicherte Kennwort bleibt hier, bis der Nutzer zustimmt
    #[test]
    fn asks_before_a_new_device_gets_the_password() {
        let ctx = egui::Context::default();
        setup_style(&ctx);
        let p = Params { id: "123456789".into(), ..Default::default() };
        let mut link = Link {
            params: p,
            viewer: Err("ohne Kern".into()),
            password: Zeroizing::default(),
            code: Zeroizing::default(),
            stored: Stored::new("geheim".to_string().into()),
            asked: false,
            hold: None,
            closing: false,
            remembered: false,
            trusted: false,
        };
        let ask = Status { phase: Phase::Password { wrong: false }, encrypted: Some(true), ..Default::default() };
        let mut frame = |link: &mut Link, events: Vec<egui::Event>| {
            let input = egui::RawInput { screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(900.0, 700.0))), events, focused: true, ..Default::default() };
            let mut out = ctx.run_ui(input, |ui| {
                link.dialogs(ui.ctx(), &ask);
            });
            out.textures_delta.clear();
            let mut texts = String::new();
            fn collect(s: &egui::Shape, to: &mut String) {
                match s {
                    egui::Shape::Text(t) => *to += &format!("{}\n", t.galley.text()),
                    egui::Shape::Vec(v) => v.iter().for_each(|s| collect(s, to)),
                    _ => {}
                }
            }
            out.shapes.iter().for_each(|s| collect(&s.shape, &mut texts));
            texts
        };
        let mut seen = String::new();
        for _ in 0..4 {
            seen = frame(&mut link, vec![]);
        }
        assert!(seen.contains("123 456 789 ist hier noch nicht bekannt") && seen.contains("Kennwort schicken") && !seen.contains("geheim"), "{seen}");
        assert!(link.asked && !link.trusted && !link.stored.sent && !link.closing);
        // Enter stimmt nicht zu, Esc bricht ab
        let press = |key| vec![egui::Event::Key { key, physical_key: None, pressed: true, repeat: false, modifiers: egui::Modifiers::NONE }];
        frame(&mut link, press(egui::Key::Enter));
        assert!(!link.trusted && !link.stored.sent && !link.closing);
        frame(&mut link, press(egui::Key::Escape));
        assert!(link.closing && !link.stored.sent);
    }

    /// Am Gerät angenommen, während hier das Kennwort gefragt ist: von selbst weiter, aber nicht mitten im Tippen
    #[test]
    fn accepted_at_the_device_goes_on_by_itself() {
        let ctx = egui::Context::default();
        let new = |password: &str| Link {
            params: Params { id: "123456789".into(), ..Default::default() },
            viewer: Err("ohne Kern".into()),
            password: password.to_string().into(),
            code: Zeroizing::default(),
            stored: Stored::default(),
            asked: true,
            hold: None,
            closing: false,
            remembered: false,
            trusted: false,
        };
        let at = |link: &mut Link, phase: Phase, time: f64, events: Vec<egui::Event>| {
            let s = Status { phase, encrypted: Some(true), ..Default::default() };
            let mut ready = false;
            let mut out = ctx.run_ui(egui::RawInput { time: Some(time), events, focused: true, ..Default::default() }, |ui| {
                ready = link.ready(ui.ctx(), &s);
                link.dialogs(ui.ctx(), &s);
            });
            out.textures_delta.clear();
            ready
        };
        let key = || vec![egui::Event::Text("x".into())];

        let mut link = new("");
        assert!(!at(&mut link, Phase::Password { wrong: false }, 1.0, vec![]) && link.asked && link.hold.is_none());
        assert!(!at(&mut link, Phase::WaitForImage, 2.0, vec![]) && !at(&mut link, Phase::Running, 2.3, vec![]));
        assert!(at(&mut link, Phase::Running, 2.6, vec![]) && at(&mut link, Phase::Running, 2.7, key()), "danach zählt Tippen nicht mehr");

        let mut link = new("gehe");
        assert!(!at(&mut link, Phase::Running, 10.0, vec![]) && link.password.is_empty(), "angefangenes Kennwort ist weg");
        assert!(!at(&mut link, Phase::Running, 11.9, key()) && !at(&mut link, Phase::Running, 13.8, vec![]), "Tippen schiebt es hinaus");
        assert!(at(&mut link, Phase::Running, 14.0, vec![]) && !link.closing);

        let mut link = new("");
        link.asked = false;
        assert!(at(&mut link, Phase::Running, 20.0, vec![]), "ohne Frage sofort");
    }

    #[test]
    fn state_is_honest() {
        let mut s = Status { phase: Phase::Running, encrypted: Some(true), direct: Some(false), delay_ms: Some(12), ..Default::default() };
        assert_eq!(state_text(&s), ("verschlüsselt · über Relay · 12 ms".into(), false));
        s.encrypted = None;
        assert!(state_text(&s).1, "unbekannt gilt als nicht verschlüsselt");
    }
}
