//! Updates in der Oberfläche: Abschnitt in den Einstellungen, Hinweis in der Statuszeile, „Jetzt aktualisieren“ und Einspielen beim Beenden.
//! Untermodul von app.rs – arbeitet direkt auf dem Zustand des Fensters. Die Arbeit macht `rmcore::update`.

use super::*;
use rmcore::update::{self, Kind, Updater, View as State, einspielen};

/// Wie lange „Aktualisiert auf Version …“ in der Statuszeile steht
const NOTE_TIME: Duration = Duration::from_secs(20);

pub(super) struct Update {
    pub(super) updater: Updater,
    /// Angaben, mit denen das Programm gestartet wurde
    args: Vec<String>,
    confirmed: bool,
    /// gezeigter Hinweis und wann er wieder verschwindet
    note: Option<(String, Instant)>,
    /// Der Helfer wartet schon auf das Ende dieses Programms
    leaving: bool,
}

impl Update {
    pub(super) fn new(updater: Updater, args: Vec<String>) -> Update {
        Update { updater, args, confirmed: false, note: None, leaving: false }
    }
}

impl App {
    pub(super) fn update_tick(&mut self, ctx: &egui::Context) {
        if let Some(next) = self.update.updater.tick(&self.notify) {
            ctx.request_repaint_after(next);
        }
        if let Some((text, until)) = &self.update.note {
            let left = until.saturating_duration_since(Instant::now());
            if !left.is_zero() {
                ctx.request_repaint_after(left);
            } else {
                if self.status == *text {
                    self.status.clear();
                }
                self.update.note = None;
            }
        }
        // Eingaben gehen vor: nicht neu starten, solange ein Dialog offen ist oder ein Abgleich läuft
        let idle = self.dialogs.iter().all(|d| matches!(d, Dialog::Defaults(e) if e.untouched())) && !self.sync.iter().any(|s| s.busy) && self.pm_unlocking.is_empty();
        if idle && !self.update.leaving && self.update.updater.take_now() {
            self.update_restart(ctx);
        }
    }

    /// Im ersten Bild: Das Fenster steht, eine frisch eingespielte Version gilt damit als gelungen
    pub(super) fn update_confirm(&mut self) {
        if !self.update.confirmed {
            self.update.confirmed = true;
            self.update.updater.confirm();
        }
    }

    /// Hinweis erst zeigen, wenn es die Statuszeile gibt (nicht hinter dem Sperrbildschirm)
    pub(super) fn update_note(&mut self) {
        if let Some(text) = self.update.updater.take_note() {
            self.status = text.clone();
            self.update.note = Some((text, Instant::now() + NOTE_TIME));
        }
    }

    /// Was gerade gegen das Einspielen spricht
    fn update_blocker(&self) -> Option<&'static str> {
        if self.share.in_use() {
            return Some("Gerade ist jemand mit diesem PC verbunden.");
        }
        if self.ki_in_use() {
            return Some("Claude arbeitet gerade auf einem Gerät.");
        }
        let ends_with_us: Vec<u32> = self.share.pid().into_iter().collect();
        if !self.launcher.open.is_empty() || einspielen::sessions_open(self.update.updater.place(), &ends_with_us) {
            return Some("Es sind noch Verbindungen offen.");
        }
        None
    }

    fn update_restart(&mut self, ctx: &egui::Context) {
        if let Some(why) = self.update_blocker() {
            return self.message("Noch nicht aktualisiert", format!("{why}\n\nBitte zuerst schließen und dann noch einmal auf „Jetzt aktualisieren“ klicken."));
        }
        match self.update.updater.apply(Some(&self.update.args)) {
            Ok(true) => {
                self.update.leaving = true;
                ctx.send_viewport_cmd(egui::ViewportCommand::Close);
            }
            Ok(false) => self.message("Nicht aktualisiert", "Das geladene Update liegt nicht mehr bereit. Bitte in den Einstellungen unter „Allgemein“ noch einmal suchen."),
            Err(e) => self.message("Nicht aktualisiert", format!("Das Update ließ sich nicht starten: {e}")),
        }
    }

    /// Beim Beenden still einspielen, wenn nichts mehr offen ist
    pub(super) fn update_exit(&self) {
        if !self.update.leaving && self.update_blocker().is_none() {
            let _ = self.update.updater.apply(None);
        }
    }

    /// Rechts in der Statuszeile
    pub(super) fn update_link(&self, ui: &mut egui::Ui) {
        let (text, hint) = match self.update.updater.view() {
            State::Ready(v) => (format!("Version {v} bereit – jetzt aktualisieren"), "Startet den Remote Manager kurz neu. Sonst geschieht das beim nächsten Beenden."),
            State::Available(v) => (format!("Version {v} verfügbar – jetzt aktualisieren"), "Lädt die neue Version und startet den Remote Manager danach neu"),
            State::ByHand(v, why) => (format!("Version {v} verfügbar"), why),
            _ => return,
        };
        ui.separator();
        if ui.link(RichText::new(text).small()).aid("lnkUpdate").on_hover_text(hint).clicked() {
            press(&self.update.updater, ui.ctx());
        }
    }
}

/// „Jetzt aktualisieren“, bei Installation von Hand die Seite mit der neuen Version
fn press(u: &Updater, ctx: &egui::Context) {
    if matches!(u.view(), State::ByHand(..)) {
        std::thread::spawn(|| rmcore::http::open_browser(&update::page()));
    } else {
        u.fetch_now(&wake(ctx));
    }
}

fn wake(ctx: &egui::Context) -> rmcore::launch::Notify {
    let ctx = ctx.clone();
    std::sync::Arc::new(move || ctx.request_repaint())
}

/// Abschnitt „Updates“ in den Einstellungen. `blocked`: Der Dialog enthält Änderungen, die ein Neustart verwerfen würde.
pub(crate) fn section(ui: &mut egui::Ui, u: &Updater, auto: &mut bool, blocked: bool) {
    header(ui, "Updates");
    ui.label(format!("Installiert ist Version {}{}", env!("CARGO_PKG_VERSION"), fassung::NAME)).aid("lblVersion");
    ui.checkbox(auto, "Automatisch aktualisieren").aid("chkAutoUpdate");
    hint(ui, "Sieht höchstens einmal täglich bei GitHub nach und lädt eine neue Version im Hintergrund. Eingespielt wird sie erst beim Beenden, nie während einer Verbindung. Der Schalter gilt nur für diesen Rechner.");
    let view = u.view();
    let busy = matches!(view, State::Checking | State::Loading(_));
    let (text, error) = match &view {
        State::Idle => (String::new(), false),
        State::Checking => ("Suche nach einer neuen Version …".into(), false),
        State::Current => ("Du hast die neueste Version.".into(), false),
        State::Available(v) => (format!("Version {v} ist verfügbar."), false),
        State::Loading(v) => (format!("Version {v} wird geladen und geprüft …"), false),
        State::Ready(v) => (format!("Version {v} ist geladen und geprüft."), false),
        State::ByHand(v, _) => (format!("Version {v} ist verfügbar."), false),
        State::Failed(e) => (e.clone(), true),
    };
    ui.horizontal(|ui| {
        if ui.add_enabled(!busy, egui::Button::new("Jetzt suchen")).aid("btnSearchUpdate").clicked() {
            u.search(&wake(ui.ctx()));
        }
        let button = match &view {
            State::Ready(_) | State::Available(_) => "Jetzt aktualisieren",
            State::ByHand(..) => "Seite öffnen",
            _ => return,
        };
        let r = ui.add_enabled(!blocked, egui::Button::new(button)).aid("btnUpdateNow").on_disabled_hover_text("Bitte zuerst die Änderungen in diesem Fenster übernehmen");
        if r.clicked() {
            press(u, ui.ctx());
        }
    });
    if !text.is_empty() {
        ui.label(if error { RichText::new(text).color(err_color(ui)) } else { RichText::new(text) }).aid("lblUpdate");
    }
    if let Kind::Hint(why) = &u.place().kind {
        hint(ui, why);
    }
}
