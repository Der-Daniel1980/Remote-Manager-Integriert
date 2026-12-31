//! „Claude-Zugriff“ in der Hauptansicht (docs/CLAUDE-ZUGRIFF.md): Schalter und Freigaben, Rückfragen und die Anzeige laufender Sitzungen.
//! Entschieden wird nur hier, mit einem Klick des Nutzers; die Arbeit macht `rmcore::ki`.
//! Untermodul von app.rs – arbeitet direkt auf dem Zustand des Fensters.

use super::kiblick::Zusehen;
use super::view::{NavIcon, nav_row};
use super::*;
use rmcore::ki::eintrag::{Lage, Orte, Soll};
use rmcore::ki::freigaben::{Freigaben, possible};
use rmcore::ki::hub::{Ansicht, Geraet, Hub, Zustand};
use rmcore::ki::kanal::{Kanal, Ort};
use rmcore::ki::leitung::{Antwort, Stand, Start};
use rmcore::ki::protokoll::Protokoll;
use rmcore::ki::{Art, Recht, mcp};
use std::path::Path;
use std::sync::Arc;

/// So lange sind die Knöpfe einer neuen Frage noch aus: Wer gerade woanders klickt, soll nicht aus Versehen zustimmen
const PAUSE: Duration = Duration::from_millis(1200);

pub(super) struct Ki {
    dir: PathBuf,
    ort: Ort,
    hub: Arc<Hub>,
    rights: Option<Freigaben>,
    kanal: Option<Kanal>,
    /// Eingaben zu den Fragen, je Sitzung
    typed: HashMap<u64, Eingabe>,
    /// zuletzt auf sich aufmerksam gemacht für
    called: Option<(u64, Instant)>,
    /// was der Fenstertitel gerade voranstellt
    titled: &'static str,
    /// offene Fenster „Zusehen“
    watching: Vec<Zusehen>,
    /// Dateien, in denen Claude seine MCP-Server stehen hat
    entries: Orte,
}

#[derive(Default)]
struct Eingabe {
    user: String,
    /// Kennwort oder Code
    secret: Zeroizing<String>,
    /// Kennwort im Tresor speichern
    keep: bool,
    /// Kennwortfeld zeigen, obwohl nur noch ein „Annehmen“ am Gerät fehlt; wer schon tippt, behält es
    by_hand: bool,
    /// Das Feld ist gerade erst auf Wunsch erschienen und bekommt den Fokus
    focus: bool,
    /// gemeinsame Rückfrage: was angehakt ist, und davon das, was nur zum Ansehen bzw. Holen erlaubt wird
    picked: HashSet<u64>,
    less: HashSet<u64>,
    /// Wo die Frage steht und wie viele Zeilen sie hat, und seit wann
    place: Option<((i32, usize), Instant)>,
}

/// So oft sieht der offene Dialog nach, ob der Eintrag in Claude noch stimmt
const LOOK: Duration = Duration::from_secs(3);

/// Was in Seitenleiste, Fragen oder Dialog ausgelöst wurde
enum Act {
    /// Gruppe und was davon erlaubt ist; der Rest ist abgelehnt
    Decide(u64, Vec<(u64, Recht)>),
    Password(u64, Zeroizing<String>, bool),
    Stop(u64),
    Watch(u64),
    Dismiss(u64),
    Answer(u64, Antwort),
}

impl Ki {
    pub(super) fn new(dir: PathBuf, vault: &Path, notify: rmcore::launch::Notify) -> Ki {
        let log = Protokoll::new(dir.join("claude-protokoll.txt"));
        let ort = if cfg!(test) { Ort::within(&dir, &dir, vault) } else { Ort::of(vault) };
        let entries = if cfg!(test) { Orte::within(&dir) } else { Orte::of_user() };
        Ki { dir, ort, hub: Hub::new(log, move || notify()), rights: None, kanal: None, typed: HashMap::new(), called: None, titled: "", watching: Vec::new(), entries }
    }

    fn on(&self) -> bool {
        self.rights.as_ref().is_some_and(Freigaben::on)
    }
}

/// Offene Fragen und laufende Sitzungen
fn wants_user(v: &Ansicht) -> bool {
    v.state == Zustand::Ask || matches!(&v.state, Zustand::Live(l) if l.asks())
}
fn is_open(v: &Ansicht) -> bool {
    !matches!(v.state, Zustand::Ended(_))
}

impl App {
    /// Läuft in jedem Bild, auch gesperrt und minimiert
    pub(super) fn ki_tick(&mut self, ctx: &egui::Context) {
        if !fassung::CLAUDE {
            return;
        }
        match &self.vault {
            Some(v) => {
                let key = v.device_key("claude");
                let rights = self.ki.rights.get_or_insert_with(|| Freigaben::load(Freigaben::file(&self.ki.dir, &self.vault_path), key));
                if let Err(e) = rights.rekey(key) {
                    self.status = format!("Freigaben für Claude lassen sich nicht speichern: {e}");
                }
                let devices = v.data.visible().filter(|c| rights.allows(c)).map(|c| device(&v.data, c)).collect();
                self.ki.hub.set(rights.on(), true, devices);
            }
            None => {
                // Neu geladen wird mit dem nächsten Entsperren
                let on = self.ki.on();
                self.ki.hub.set(on || self.ki.kanal.is_some(), false, vec![]);
                self.ki.rights = None;
                self.ki.typed.clear();
                self.ki.watching.clear();
            }
        }
        // Gesperrt bleibt der Kanal offen, damit Claude den Grund erfährt
        if self.ki.on() && self.ki.kanal.is_none() {
            match Kanal::start(&self.ki.ort, &self.ki.hub) {
                Ok(k) => self.ki.kanal = Some(k),
                Err(e) => {
                    self.ki_switch(false);
                    self.message("Claude-Zugriff", format!("Der Zugang ließ sich nicht öffnen: {e}"));
                }
            }
        } else if self.vault.is_some() && !self.ki.on() {
            self.ki.kanal = None;
        }
        // Beendet, während das Kennwort aus einem Passwortmanager geholt wird: auch danach nicht mehr fragen
        let hub = &self.ki.hub;
        self.dialogs.retain_mut(|d| {
            let Dialog::PmUnlock(u) = d else { return true };
            let before = u.ops.len();
            if !u.busy {
                u.ops.retain(|op| !matches!(op, PmOp::Ki { session, .. } if !hub.preparing(*session)));
            }
            before == u.ops.len() || !u.ops.is_empty()
        });
        for v in self.ki.hub.take_allowed() {
            self.ki_start(&v);
        }
        self.ki_keep();
        let views = self.ki.hub.views();
        self.ki.typed.retain(|id, _| views.iter().any(|v| v.id == *id && wants_user(v)));
        self.ki_attention(ctx, &views);
        if views.iter().any(is_open) {
            // für „seit“ und Zeitabläufe
            ctx.request_repaint_after(Duration::from_secs(1));
        }
    }

    /// Vom Gerät angenommene Kennwörter, bei denen der Nutzer „Im Tresor speichern“ angehakt hat
    fn ki_keep(&mut self) {
        // Zuerst geholt, zuletzt eingetragen: Der Schlüssel gehört zum Kennwort, das vielleicht jetzt erst gespeichert wird
        let keys = self.ki.hub.take_device_keys();
        for m in self.ki.hub.take_keep() {
            let Some(v) = self.vault.as_mut() else { return };
            let key = v.data.rustdesk_session.key.clone();
            // Angenommen hat es das Gerät am Server von eben, nicht an einem inzwischen eingestellten anderen
            if key != m.server {
                continue;
            }
            let Some(c) = v.data.connections.iter_mut().find(|c| c.id == m.device && c.is_rustdesk() && c.host.trim() == m.host) else { continue };
            c.set_rustdesk_password(&key, &m.password);
            c.modified = now_after(&c.modified);
            self.status = format!("Kennwort für „{}“ im Tresor gespeichert", c.name);
            self.save();
        }
        for k in keys {
            self.learn_device_key(k);
        }
    }

    /// Blinken in der Taskleiste, nie nach vorn holen
    fn ki_attention(&mut self, ctx: &egui::Context, views: &[Ansicht]) {
        let ask = views.iter().find(|v| wants_user(v)).map(|v| (v.id, v.since));
        if ask != self.ki.called {
            self.ki.called = ask;
            let focused = ctx.input(|i| i.viewport().focused == Some(true));
            if ask.is_some() && !focused {
                ctx.send_viewport_cmd(egui::ViewportCommand::RequestUserAttention(egui::UserAttentionType::Informational));
            }
        }
        let title = if ask.is_some() {
            "Claude fragt – "
        } else if views.iter().any(is_open) {
            "Claude ist verbunden – "
        } else {
            ""
        };
        if title != self.ki.titled {
            self.ki.titled = title;
            ctx.send_viewport_cmd(egui::ViewportCommand::Title(format!("{title}{WINDOW_TITLE}")));
        }
    }

    fn ki_switch(&mut self, on: bool) {
        if let Some(r) = &mut self.ki.rights {
            if let Err(e) = r.set_on(on) {
                self.message("Claude-Zugriff", format!("Der Schalter ließ sich nicht speichern: {e}"));
            }
        }
    }

    /// Anmeldung zusammenstellen wie beim Verbinden von Hand; Kennwörter aus einem Passwortmanager kommen später ([`App::ki_ready`])
    fn ki_start(&mut self, view: &Ansicht) {
        let Some(v) = &self.vault else { return self.ki.hub.fail(view.id, "Der Tresor wurde gesperrt.") };
        let rights = self.ki.rights.as_ref();
        let Some(c) = v.data.visible().find(|c| c.id == view.device.id && c.host.trim() == view.device.host && rights.is_some_and(|r| r.allows(c))).cloned() else {
            return self.ki.hub.fail(view.id, "Das Gerät ist für Claude nicht mehr freigegeben.");
        };
        if c.is_rustdesk() {
            let kind = match view.art {
                Art::Screen => rmcore::session::Kind::Screen,
                Art::Terminal => rmcore::session::Kind::Terminal,
                Art::Files => rmcore::session::Kind::Files,
            };
            let server = v.data.rustdesk_session.clone();
            if !server.is_set() {
                return self.ki.hub.fail(view.id, "Es ist noch kein eigener RustDesk-Server eingetragen (Einstellungen, RustDesk).");
            }
            let stored = v.data.rustdesk_password(&c);
            let params = rmcore::session::Params {
                kind,
                id: clean_rustdesk_id(&c.host),
                name: c.name.clone(),
                server,
                password: Zeroizing::default(),
                device_key: stored.map_or(String::new(), |_| c.rustdesk_device_key().to_string()),
                stored: stored.is_some(),
            };
            // Nicht mit den Angaben, sondern erst auf die Frage des Geräts und nur von einer Sitzung zugleich
            if let Some(p) = stored {
                self.ki.hub.offer(view.id, Zeroizing::new(p.to_string()));
            }
            return self.ki_attach(view.id, &Start::RustDesk { params, exchange: mcp::exchange_folder() });
        }
        match v.data.resolve_credential(&c).cloned() {
            Some(cr) if cr.is_external() => match Provider::from_source(&cr.source) {
                Some(p) => self.pm_request(p, PmOp::Ki { session: view.id, conn: c, cred: cr }),
                None => self.ki.hub.fail(view.id, &unknown_source(&cr)),
            },
            cred => self.ki_ready(view.id, &c, cred),
        }
    }

    pub(super) fn ki_ready(&mut self, session: u64, c: &Connection, cred: Option<Credential>) {
        if !self.ki.hub.preparing(session) {
            return;
        }
        let Some(v) = &self.vault else { return self.ki.hub.fail(session, "Der Tresor wurde gesperrt.") };
        match rmcore::rdpsession::Params::new(c, cred.as_ref(), &Resolved::new(&v.data, c)) {
            Ok(p) => self.ki_attach(session, &Start::Rdp(p)),
            Err(e) => self.ki.hub.fail(session, &e),
        }
    }

    fn ki_attach(&self, session: u64, start: &Start) {
        // Tests starten nie eine echte Sitzung
        if !cfg!(test) {
            self.ki.hub.attach(session, start);
        }
    }

    pub(super) fn ki_fail(&mut self, session: u64, reason: &str) {
        self.ki.hub.fail(session, reason);
    }

    /// Sofort beim Sperren, nicht erst mit dem nächsten Bild
    pub(super) fn ki_locked(&mut self) {
        self.ki.hub.set(self.ki.kanal.is_some(), false, vec![]);
        // Sonst ginge das Fenster nach dem Entsperren von selbst wieder auf
        self.ki.watching.clear();
    }

    /// Arbeitet Claude gerade auf einem Gerät?
    pub(super) fn ki_in_use(&self) -> bool {
        self.ki.hub.views().iter().any(is_open)
    }

    pub(super) fn ki_exit(&mut self) {
        self.ki.hub.set(false, false, vec![]);
        self.ki.kanal = None;
    }

    // ---------------- Seitenleiste ----------------

    pub(super) fn ki_row(&mut self, ui: &mut egui::Ui) {
        let open = self.ki.hub.views().iter().filter(|v| is_open(v)).count();
        let r = nav_row(ui, NavIcon::Line(Icon::Eye), 0, None, open > 0, "Claude-Zugriff", (open > 0).then_some(open))
            .resp
            .aid("btnClaude")
            .on_hover_text("Claude ausgewählte Geräte ansehen und bedienen lassen – im Hintergrund und nur nach Rückfrage");
        if r.clicked() {
            self.dialogs.push(Dialog::Ki(Box::default()));
        }
    }

    // ---------------- Fragen und laufende Sitzungen ----------------

    /// Oben im Fenster, kein Dialog: unterbricht nicht, und Enter bestätigt nichts
    pub(super) fn ki_panel(&mut self, ui: &mut egui::Ui) {
        // Hier und nicht im Takt: Gesperrt wird die Hauptansicht nicht gezeichnet, und damit verschwinden auch diese Fenster
        self.ki.watching.retain(Zusehen::is_open);
        for w in &self.ki.watching {
            w.show(ui.ctx(), &self.ki.hub, self.look.window_theme());
        }
        let views = self.ki.hub.views();
        // Von selbst Beendetes noch kurz zeigen, damit der Grund nicht untergeht
        let mut shown: Vec<&Ansicht> = views.iter().filter(|v| is_open(v) || v.since.elapsed() < Duration::from_secs(60)).collect();
        if shown.is_empty() {
            return;
        }
        // Fragen nach oben, Beendetes nach unten; sonst stünde eine Frage bei mehreren Sitzungen erst nach dem Scrollen da
        shown.sort_by_key(|v| (!wants_user(v), !is_open(v)));
        let p = palette(ui);
        let mut act = None;
        egui::Panel::top("claude").show_separator_line(false).frame(egui::Frame::new().fill(p.surface).inner_margin(egui::Margin { left: 16, right: 12, top: 12, bottom: 0 })).show(ui, |ui| {
            // Mindesthöhe, sonst richtet sich die Liste nach dem noch leeren Bereich und zeigt nur einen Streifen
            let height = (ui.ctx().content_rect().height() * 0.5).min(330.0);
            egui::ScrollArea::vertical().max_height(height).min_scrolled_height(height).auto_shrink([false, true]).show(ui, |ui| {
                for v in &shown {
                    // Gemeinsam angefragt: eine Karte für alle, bei der ersten
                    let together: Vec<&Ansicht> = shown.iter().filter(|x| v.state == Zustand::Ask && x.state == Zustand::Ask && x.group == v.group).copied().collect();
                    if together.first().is_some_and(|first| first.id != v.id) {
                        continue;
                    }
                    let edge = if wants_user(v) { accent(ui) } else { p.border_strong };
                    egui::Frame::new().fill(p.band).stroke(egui::Stroke::new(if wants_user(v) { 2.0 } else { 1.0 }, edge)).corner_radius(12).inner_margin(egui::Margin::same(12)).show(ui, |ui| {
                        ui.set_width(ui.available_width());
                        let typed = self.ki.typed.entry(v.id).or_default();
                        ui.push_id(v.id, |ui| act = if together.len() > 1 { ask_together(ui, &together, typed) } else { card(ui, v, typed) }.or(act.take()));
                    });
                    ui.add_space(4.0);
                }
            });
        });
        let hub = self.ki.hub.clone();
        match act {
            Some(Act::Decide(group, allowed)) => hub.decide(group, &allowed),
            Some(Act::Password(id, p, keep)) => {
                self.ki.typed.remove(&id);
                hub.password(id, p, keep);
            }
            Some(Act::Stop(id)) => hub.stop(id),
            Some(Act::Watch(id)) => match (self.ki.watching.iter().find(|w| w.id == id), views.iter().find(|v| v.id == id)) {
                (Some(w), _) => w.to_front(ui.ctx()),
                (None, Some(v)) => {
                    hub.watch(id, true);
                    self.ki.watching.push(Zusehen::new(v));
                    ui.ctx().request_repaint();
                }
                _ => {}
            },
            Some(Act::Dismiss(id)) => hub.dismiss(id),
            Some(Act::Answer(id, a)) => {
                self.ki.typed.remove(&id);
                hub.answer(id, a);
            }
            None => {}
        }
    }

    #[cfg(test)]
    pub(super) fn ki_release(&mut self, c: &Connection, on: bool) {
        self.ki.rights.as_mut().unwrap().set(c, on).unwrap();
    }

    // ---------------- Dialog ----------------

    pub(super) fn ki_dialog(&mut self, ctx: &egui::Context) {
        let cli = rmcore::paths::sibling_exe("remote-manager-integriert-cli");
        let vault = (self.vault_path != rmcore::paths::default_vault()).then(|| self.vault_path.clone());
        let soll = Soll::new(&cli, vault.as_deref());
        let Some(Dialog::Ki(d)) = self.dialogs.last_mut() else { return };
        if d.entered.is_none_or(|(at, ..)| at.elapsed() >= LOOK) {
            let (code, app) = soll.as_ref().map_or((Lage::Missing, Lage::Missing), |s| (self.ki.entries.code(s), self.ki.entries.desktop(s)));
            d.entered = Some((Instant::now(), code, app));
        }
        ctx.request_repaint_after(LOOK);
        let (_, in_code, in_app) = d.entered.expect("eben gesetzt");
        let mut filter = std::mem::take(&mut d.filter);
        let (Some(v), Some(rights)) = (&self.vault, &self.ki.rights) else { return };
        let first = d.first.get_or_insert_with(|| v.data.visible().filter(|c| rights.allows(c)).map(|c| c.id.clone()).collect());
        let mut list: Vec<(Connection, bool)> = v.data.visible().filter(|c| possible(c)).map(|c| (c.clone(), rights.allows(c))).collect();
        list.sort_by_key(|(c, _)| (!first.contains(&c.id), c.group.to_lowercase(), c.name.to_lowercase()));
        let (mut on, clients) = (rights.on(), self.ki.hub.clients());
        let (mut close, mut copy, mut enter, mut open_log, mut turned, mut changed) = (false, false, false, false, false, None);
        crate::dialogs::modal(ctx, "claude", 620.0, "Claude-Zugriff", |ui| {
            ui.horizontal(|ui| {
                turned = switch(ui, &mut on, "Zugriff für Claude erlauben").aid("swClaude").changed();
                ui.label("Zugriff für Claude erlauben");
                if on {
                    ui.label(RichText::new(if clients > 0 { "· Claude ist angemeldet" } else { "· Claude ist nicht angemeldet" }).color(muted(ui))).aid("lblClaudeState");
                }
            });
            hint(ui, "Claude kann freigegebene Geräte im Hintergrund ansehen und bedienen, ohne deine Maus, Tastatur oder Zwischenablage. Vor jeder Sitzung wirst du gefragt. Was Claude dort sieht (Bilder, Ausgaben, Dateinamen), geht an Anthropic. Gib nur Geräte frei, bei denen das in Ordnung ist.");
            ui.add_space(8.0);
            field_label(ui, "Freigegebene Geräte");
            search_field(ui, &mut filter, "Geräte suchen", ui.available_width()).aid("txtClaudeFilter");
            ui.add_space(4.0);
            let words: Vec<String> = filter.split_whitespace().map(str::to_lowercase).collect();
            let height = (ui.available_height() - 290.0).clamp(80.0, 300.0);
            egui::ScrollArea::vertical().max_height(height).min_scrolled_height(height).auto_shrink([false, false]).show(ui, |ui| {
                let mut any = false;
                for (c, allowed) in &list {
                    let text = format!("{} {} {}", c.name, c.group, c.host).to_lowercase();
                    if !words.iter().all(|w| text.contains(w)) {
                        continue;
                    }
                    any = true;
                    let mut now = *allowed;
                    ui.horizontal(|ui| {
                        if ui.checkbox(&mut now, &c.name).changed() {
                            changed = Some((c.clone(), now));
                        }
                        let place = if c.group.is_empty() { String::new() } else { format!(" · {}", c.group) };
                        ui.add(egui::Label::new(RichText::new(format!("{} · {}{place}", c.kind, c.host_display())).small().color(muted(ui))).truncate());
                    });
                }
                if !any {
                    ui.label(RichText::new(if list.is_empty() { "Es gibt noch keine RDP- oder RustDesk-Verbindungen." } else { "Nichts gefunden." }).color(muted(ui)));
                }
            });
            hint(ui, "SSH-Verbindungen gibt es hier nicht. Freigaben gelten nur auf diesem PC. Ändert sich die Adresse einer Verbindung, ist ihre Freigabe weg.");
            ui.add_space(8.0);
            field_label(ui, "Eintrag in Claude");
            entry_row(ui, "Claude Code", in_code, "lblClaudeCode", |ui| {
                copy = ui.button("Eintrag für Claude kopieren").aid("btnClaudeCopy").on_hover_text("Befehl, der diesen Zugang einmalig in Claude Code einträgt").clicked();
            });
            entry_row(ui, "Claude-Desktop-App", in_app, "lblClaudeDesktop", |ui| {
                let b = ui.add_enabled(in_app != Lage::Entered, egui::Button::new("In Claude-Desktop-App eintragen")).aid("btnClaudeDesktop");
                enter = b.on_hover_text("Ergänzt diesen Zugang in der Einstellungsdatei der App. Vorher wird sie gesichert, andere Einträge bleiben unverändert").clicked();
            });
            footer(ui, |ui| {
                close = primary_button(ui, "Schließen").aid("btnClose").clicked() || crate::dialogs::escape_pressed(ctx);
                open_log = ui.button("Protokoll öffnen").aid("btnClaudeLog").on_hover_text("Was Claude wann an welchem Gerät getan hat").clicked();
            });
        });
        if let Some(Dialog::Ki(d)) = self.dialogs.last_mut() {
            d.filter = filter;
        }
        if turned {
            self.ki_switch(on);
        }
        if let (Some((c, allowed)), Some(r)) = (changed, &mut self.ki.rights) {
            if let Err(e) = r.set(&c, allowed) {
                self.message("Claude-Zugriff", format!("Die Freigabe ließ sich nicht speichern: {e}"));
            }
        }
        if copy {
            let line = claude_command(&cli, vault.as_ref());
            self.copy_plain(&line);
            self.status = "Befehl kopiert – einmal im Terminal ausführen, dann Claude Code neu starten".into();
        }
        if enter {
            if let Some(Dialog::Ki(d)) = self.dialogs.last_mut() {
                d.entered = None;
            }
            match soll.and_then(|s| self.ki.entries.enter_desktop(&s)) {
                Ok(saved) => {
                    let mut text = "Der Remote Manager ist eingetragen.\n\nBeende jetzt die Claude-Desktop-App komplett und starte sie neu. Das Schließen des Fensters genügt nicht: Sie läuft neben der Uhr weiter und lässt sich dort beenden.".to_string();
                    for p in saved {
                        text += &format!("\n\nSicherung der bisherigen Datei:\n{}", p.display());
                    }
                    self.message("Claude-Desktop-App", text);
                }
                Err(e) => self.message("Claude-Desktop-App", format!("Der Eintrag wurde nicht vorgenommen.\n\n{e}")),
            }
        }
        if open_log {
            let path = self.ki.hub.log_path().to_path_buf();
            if !path.exists() {
                self.message("Protokoll", "Es gibt noch keine Einträge.");
            } else {
                #[cfg(windows)]
                let _ = std::process::Command::new("notepad").arg(path).spawn();
                #[cfg(not(windows))]
                let _ = rmcore::platform::xdg_open(path.as_os_str(), std::time::Duration::ZERO);
            }
        }
        if close {
            self.dialogs.retain(|d| !matches!(d, Dialog::Ki(_)));
        }
    }
}

/// Zeile mit Programm, Stand des Eintrags und Schaltfläche
fn entry_row(ui: &mut egui::Ui, name: &str, state: Lage, aid: &str, button: impl FnOnce(&mut egui::Ui)) {
    let (text, color) = match state {
        Lage::Entered => ("eingetragen", ok_color(ui)),
        Lage::Missing => ("nicht eingetragen", muted(ui)),
        Lage::Other => ("anderer Eintrag vorhanden", err_color(ui)),
        Lage::Broken => ("Datei nicht lesbar", err_color(ui)),
        Lage::Absent => ("nicht gefunden", muted(ui)),
    };
    ui.horizontal(|ui| {
        ui.label(name);
        ui.label(RichText::new(format!("· {text}")).color(color)).aid(aid);
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), button);
    });
}

/// Eintrag in Claude Code, für alle Projekte dieses Benutzers
fn claude_command(cli: &Path, vault: Option<&PathBuf>) -> String {
    // PowerShell und sh verstehen beide einfache Anführungszeichen; darin verdoppelt sie PowerShell, sh setzt sie ab
    let quote = |p: &Path| format!("'{}'", p.to_string_lossy().replace('\'', if cfg!(windows) { "''" } else { "'\\''" }));
    let vault = vault.map(|v| format!("--vault {} ", quote(v))).unwrap_or_default();
    // PowerShell verschluckt ein blankes „--“, in Anführungszeichen kommt es an
    format!("claude mcp add --scope user remote-manager {} {} {vault}mcp", if cfg!(windows) { "'--'" } else { "--" }, quote(cli))
}

fn device(d: &VaultData, c: &Connection) -> Geraet {
    let user = if c.is_rdp() { d.resolve_credential(c).map(|x| x.rdp_user()).unwrap_or_default() } else { String::new() };
    Geraet { id: c.id.clone(), name: c.name.clone(), folder: c.group.clone(), rdp: c.is_rdp(), host: c.host.trim().into(), user, server: if c.is_rustdesk() { d.rustdesk_session.key.clone() } else { String::new() } }
}

/// Sind die Knöpfe dieser Frage schon an? Die Pause beginnt neu, wenn die Frage im Fenster verrutscht oder sich ändert.
fn is_ready(ui: &egui::Ui, v: &Ansicht, rows: usize, typed: &mut Eingabe) -> bool {
    let now = (ui.cursor().top().round() as i32, rows);
    let at = typed.place.filter(|(p, _)| *p == now).map_or_else(Instant::now, |(_, t)| t);
    typed.place = Some((now, at));
    let since = v.since.elapsed().min(at.elapsed());
    if since < PAUSE && wants_user(v) {
        ui.ctx().request_repaint_after(PAUSE - since);
    }
    since >= PAUSE
}

/// Kopf einer Anfrage: Gerät, Konto, Zweck
fn ask_head(ui: &mut egui::Ui, v: &Ansicht, what: &str) {
    let d = &v.device;
    let place = if !d.rdp {
        group_digits(&clean_rustdesk_id(&d.host))
    } else if d.user.is_empty() {
        d.host.clone()
    } else {
        format!("{} als {}", d.host, d.user)
    };
    let title = RichText::new(format!("Claude möchte auf „{}“ zugreifen", d.name)).family(semibold()).size(15.0);
    ui.add(egui::Label::new(title).wrap()).aid("lblClaudeAsk");
    ui.label(format!("{what}{} · {place}", if d.rdp { "RDP" } else { "RustDesk" }));
    ui.add(egui::Label::new(format!("Zweck laut {}: „{}“", v.client, v.purpose)).wrap());
}

/// Mehreres auf einmal angefragt: anhaken, was davon erlaubt ist. Anfangs ist nichts angehakt.
fn ask_together(ui: &mut egui::Ui, all: &[&Ansicht], typed: &mut Eingabe) -> Option<Act> {
    let mut act = None;
    let ready = is_ready(ui, all[0], all.len(), typed);
    ask_head(ui, all[0], "");
    let mark = |set: &mut HashSet<u64>, id: u64, on: bool| if on { set.insert(id) } else { set.remove(&id) };
    ui.label("Was davon ist erlaubt?");
    for v in all {
        let (label, aid, less, short) = match v.art {
            Art::Screen => ("Bild, Maus und Tastatur", "chkClaudeScreen", Some(("nur ansehen", "chkClaudeScreenView")), "der echte Bildschirm, gemeinsam mit allen davor"),
            Art::Terminal => ("Terminal", "chkClaudeTerminal", None, "jeder Befehl, den das angemeldete Konto darf"),
            Art::Files => ("Dateien lesen und schreiben", "chkClaudeFiles", Some(("nur vom Gerät holen", "chkClaudeFilesView")), "auf diesem PC nur der Ordner „Claude-Austausch“"),
        };
        // Alles steht von Anfang an da, damit beim Anhaken nichts unter der Maus verrutscht
        ui.horizontal(|ui| {
            let mut on = typed.picked.contains(&v.id);
            if ui.checkbox(&mut on, label).aid(aid).on_hover_text(warning(v)).changed() {
                mark(&mut typed.picked, v.id, on);
            }
            if let Some((text, aid)) = less {
                let mut only = typed.less.contains(&v.id);
                if ui.add_enabled(on, egui::Checkbox::new(&mut only, text)).aid(aid).changed() {
                    mark(&mut typed.less, v.id, only);
                }
            }
            ui.add(egui::Label::new(RichText::new(short).small().color(muted(ui))).truncate()).on_hover_text(warning(v));
        });
    }
    ui.horizontal_wrapped(|ui| {
        let allowed: Vec<(u64, Recht)> = all.iter().filter(|v| typed.picked.contains(&v.id)).map(|v| (v.id, if typed.less.contains(&v.id) { Recht::View } else { Recht::Control })).collect();
        if primary_button_enabled(ui, ready && !allowed.is_empty(), "Ausgewählte erlauben").aid("btnClaudeAllow").clicked() {
            act = Some(Act::Decide(all[0].group, allowed));
        }
        if ui.button("Alles ablehnen").aid("btnClaudeDeny").clicked() {
            act = Some(Act::Decide(all[0].group, vec![]));
        }
    });
    act
}

fn card(ui: &mut egui::Ui, v: &Ansicht, typed: &mut Eingabe) -> Option<Act> {
    let mut act = None;
    let ready = is_ready(ui, v, 1, typed);
    let d = &v.device;
    let id = v.id;
    match &v.state {
        Zustand::Ask => {
            ask_head(ui, v, &format!("{} · ", v.art.label()));
            hint(ui, warning(v));
            ui.horizontal_wrapped(|ui| {
                let all = match v.art {
                    Art::Files => "Lesen und schreiben erlauben",
                    _ => "Erlauben",
                };
                if primary_button_enabled(ui, ready, all).aid("btnClaudeAllow").clicked() {
                    act = Some(Act::Decide(v.group, vec![(id, Recht::Control)]));
                }
                let look = match v.art {
                    Art::Screen => Some("Nur ansehen"),
                    Art::Files => Some("Nur vom Gerät holen"),
                    // Ein Terminal nur zum Ansehen gibt es nicht
                    Art::Terminal => None,
                };
                if look.is_some_and(|t| ui.add_enabled(ready, egui::Button::new(t)).aid("btnClaudeView").clicked()) {
                    act = Some(Act::Decide(v.group, vec![(id, Recht::View)]));
                }
                if ui.button("Ablehnen").aid("btnClaudeDeny").clicked() {
                    act = Some(Act::Decide(v.group, vec![]));
                }
            });
        }
        Zustand::Ended(reason) => {
            ui.horizontal(|ui| {
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if ui.button("Schließen").clicked() {
                        act = Some(Act::Dismiss(id));
                    }
                    ui.with_layout(egui::Layout::left_to_right(egui::Align::Center), |ui| {
                        ui.add(egui::Label::new(RichText::new(format!("Claude auf „{}“ ({}): {reason}", d.name, v.art.label())).color(muted(ui))).wrap());
                    });
                });
            });
        }
        state => {
            let text = match state {
                Zustand::Live(Stand::Running) => match v.right {
                    Recht::Control => format!("Claude bedient „{}“", d.name),
                    Recht::View => format!("Claude sieht „{}“", d.name),
                },
                Zustand::Live(Stand::Accept) => format!("„{}“: Am Gerät muss jemand die Verbindung annehmen ({})", d.name, v.art.short()),
                Zustand::Live(Stand::Password { .. }) if only_accept(v, typed) => format!("„{}“: Am Gerät noch einmal „Annehmen“ klicken", d.name),
                Zustand::Live(l) if l.asks() => format!("„{}“ für Claude verbinden", d.name),
                _ => format!("„{}“ wird für Claude verbunden … ({})", d.name, v.art.label()),
            };
            ui.horizontal(|ui| {
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if danger_button(ui, "Beenden").aid("btnClaudeStop").on_hover_text("Sofort trennen").clicked() {
                        act = Some(Act::Stop(id));
                    }
                    if *state == Zustand::Live(Stand::Running) && ui.button("Zusehen").aid("btnClaudeWatch").on_hover_text("Fenster mit dem, was Claude gerade sieht. Nur ansehen, ohne einzugreifen").clicked() {
                        act = Some(Act::Watch(id));
                    }
                    ui.with_layout(egui::Layout::left_to_right(egui::Align::Center), |ui| {
                        ui.add(egui::Label::new(RichText::new(text).family(semibold())).truncate()).aid("lblClaudeRunning");
                        // Bei mehreren Sitzungen am selben Gerät muss erkennbar sein, welche „Beenden“ trifft
                        if *state == Zustand::Live(Stand::Running) || !v.last.is_empty() {
                            let last = if v.last.is_empty() { String::new() } else { format!(" · {}", v.last) };
                            ui.add(egui::Label::new(RichText::new(format!("· {}{last}", v.art.label())).small().color(muted(ui))).truncate()).aid("lblClaudeLast");
                        }
                    });
                });
            });
            if let Zustand::Live(Stand::Password { wrong }) = state {
                if only_accept(v, typed) {
                    ask_accept(ui, v, typed);
                } else if let Some((p, keep)) = ask_password(ui, *wrong, v, typed) {
                    act = Some(Act::Password(id, p, keep));
                }
            } else if let Zustand::Live(l) = state {
                if let Some(a) = question(ui, l, ready, typed) {
                    act = Some(Act::Answer(id, a));
                }
            }
        }
    }
    act
}

fn warning(v: &Ansicht) -> &'static str {
    match (v.device.rdp, v.art) {
        (true, _) => "Claude meldet sich mit dem gespeicherten Konto an. Ist dort schon jemand mit diesem Konto angemeldet, übernimmt Claude dessen Sitzung.",
        (_, Art::Screen) => "Claude sieht und bedient den echten Bildschirm des Geräts. Wer davor sitzt, sieht zu, und beide teilen sich Maus und Tastatur.",
        (_, Art::Terminal) => "Claude kann dort jeden Befehl ausführen, den das angemeldete Konto darf.",
        (_, Art::Files) => "Übertragen wird nur aus dem und in den Ordner „Claude-Austausch“ in deinem Benutzerordner. „Schreiben“ erlaubt Claude, Dateien auf dem Gerät anzulegen und zu ersetzen.",
    }
}

/// Eingabefeld für ein Geheimnis, auf Wunsch gleich mit dem Fokus; `true`: mit Enter abgeschickt
fn field(ui: &mut egui::Ui, text: &mut Zeroizing<String>, hint: &str, hidden: bool, focus: bool) -> bool {
    let r = ui.add(egui::TextEdit::singleline(&mut **text).password(hidden).hint_text(hint).desired_width(230.0)).secret();
    if focus {
        r.request_focus();
    }
    // Verbraucht, sonst startete dasselbe Enter die in der Liste gewählte Verbindung
    r.lost_focus() && ui.input_mut(|i| i.consume_key(egui::Modifiers::NONE, egui::Key::Enter))
}

/// Fehlt nur noch das „Annehmen“ für eine weitere Art? Dann keine große Frage nach dem Kennwort. Wer es gerade tippt, dem wird das Feld nicht
/// weggenommen: Der Rest landete sonst lesbar in der Suche.
fn only_accept(v: &Ansicht, typed: &mut Eingabe) -> bool {
    typed.by_hand |= !typed.secret.is_empty();
    v.clicked && !typed.by_hand
}

/// „Bild, Terminal und Dateien“
fn arts(all: &[Art]) -> String {
    let names: Vec<&str> = all.iter().map(|a| a.short()).collect();
    match names.split_last() {
        Some((last, first)) if !first.is_empty() => format!("{} und {last}", first.join(", ")),
        _ => names.concat(),
    }
}

/// Eine Art ist am Gerät schon angenommen, andere warten dort noch
fn ask_accept(ui: &mut egui::Ui, v: &Ansicht, typed: &mut Eingabe) {
    ui.add(egui::Label::new(format!("Noch nicht angenommen: {}", arts(&v.missing))).wrap()).aid("lblClaudeAccept");
    hint(ui, "Jede Art ist am Gerät eine eigene Verbindung. Bitte dort im RustDesk-Fenster auch hierfür auf „Annehmen“ (je nach Fassung „Akzeptieren“) klicken.");
    if ui.button("Stattdessen Kennwort eingeben").aid("btnClaudeTypePassword").clicked() {
        (typed.by_hand, typed.focus) = (true, true);
    }
}

/// Kennwort und ob es gespeichert werden soll
fn ask_password(ui: &mut egui::Ui, wrong: bool, v: &Ansicht, typed: &mut Eingabe) -> Option<(Zeroizing<String>, bool)> {
    let (mut out, note) = (None, v.note);
    ui.label("Kennwort des RustDesk-Geräts (Claude bekommt es nicht zu sehen):");
    hint(ui, "Oder am Gerät im RustDesk-Fenster auf „Annehmen“ (je nach Fassung „Akzeptieren“) klicken, dann geht es ohne Kennwort.");
    if v.missing.len() > 1 || v.clicked {
        hint(ui, &format!("Jede Art wird dort einzeln angenommen. Noch offen: {}", arts(&v.missing)));
    }
    if !note.is_empty() || wrong {
        ui.add(egui::Label::new(RichText::new(if note.is_empty() { "Das Kennwort stimmt nicht." } else { note }).color(err_color(ui))).wrap());
    }
    if note == rmcore::ki::hub::UNKNOWN {
        ui.add(egui::Label::new(RichText::new(format!("Fingerabdruck: {}", v.device_key)).monospace().size(12.0)).wrap()).aid("lblClaudeKey").on_hover_text("RustDesk zeigt ihn am Gerät unter „Über“. Ist es dort ein anderer, meldet sich ein fremdes Gerät.");
    }
    ui.horizontal(|ui| {
        let enter = field(ui, &mut typed.secret, "Kennwort", true, std::mem::take(&mut typed.focus));
        if (primary_button(ui, "Verbinden").aid("btnClaudePassword").clicked() || enter) && !typed.secret.is_empty() {
            out = Some((std::mem::take(&mut typed.secret), typed.keep));
        }
    });
    ui.checkbox(&mut typed.keep, "Im Tresor speichern").aid("chkClaudeKeep").on_hover_text("Verschlüsselt, sobald das Gerät es angenommen hat. Nur beim festen Kennwort sinnvoll, ein Einmalkennwort gilt nur für eine Verbindung.");
    hint(ui, "Gilt für alles, was du gerade zusammen erlaubt hast. Ohne Haken bleibt es nur im Speicher, bis alles verbunden ist.");
    out
}

/// Was die Verbindung wissen will. Claude erfährt nur, dass gefragt wird.
fn question(ui: &mut egui::Ui, l: &Stand, ready: bool, typed: &mut Eingabe) -> Option<Antwort> {
    let mut out = None;
    match l {
        Stand::Code { wrong } => {
            ui.label("Das Gerät verlangt einen Code für die Zwei-Faktor-Anmeldung:");
            if *wrong {
                ui.colored_label(err_color(ui), "Der Code stimmt nicht.");
            }
            ui.horizontal(|ui| {
                let enter = field(ui, &mut typed.secret, "Code", false, false);
                if (primary_button(ui, "Weiter").clicked() || enter) && !typed.secret.is_empty() {
                    out = Some(Antwort::Code(std::mem::take(&mut typed.secret)));
                }
            });
        }
        Stand::Login { user, error } => {
            if typed.user.is_empty() {
                typed.user = user.clone();
            }
            ui.label("Anmeldung am Server (Claude bekommt sie nicht zu sehen):");
            if !error.is_empty() {
                ui.colored_label(err_color(ui), error);
            }
            ui.horizontal_wrapped(|ui| {
                ui.add(egui::TextEdit::singleline(&mut typed.user).hint_text("Benutzer").desired_width(200.0));
                let enter = field(ui, &mut typed.secret, "Kennwort", true, false);
                if (primary_button(ui, "Anmelden").clicked() || enter) && !typed.user.is_empty() && !typed.secret.is_empty() {
                    out = Some(Antwort::Login { user: typed.user.clone(), password: std::mem::take(&mut typed.secret) });
                }
            });
        }
        Stand::Choose(all) => {
            ui.label("Welche Windows-Sitzung soll Claude benutzen?");
            ui.horizontal_wrapped(|ui| {
                for (n, name) in all {
                    if ui.add_enabled(ready, egui::Button::new(name)).clicked() {
                        out = Some(Antwort::Choose(*n));
                    }
                }
            });
        }
        Stand::Certificate { host, fingerprint, changed, reason } => {
            if *changed {
                ui.colored_label(err_color(ui), format!("Achtung: „{host}“ zeigt ein anderes Zertifikat als bisher. Jemand könnte sich dazwischengeschaltet haben."));
            } else {
                ui.label(format!("Das Zertifikat von „{host}“ lässt sich nicht prüfen."));
            }
            hint(ui, reason);
            ui.add(egui::Label::new(RichText::new(format!("SHA-256: {fingerprint}")).monospace().small()).wrap());
            ui.horizontal_wrapped(|ui| {
                if ui.add_enabled(ready, egui::Button::new("Nur diesmal vertrauen")).aid("btnClaudeTrustOnce").clicked() {
                    out = Some(Antwort::Trust { remember: false });
                }
                let keep = if *changed { "Neues Zertifikat merken" } else { "Vertrauen und merken" };
                if ui.add_enabled(ready, egui::Button::new(keep)).aid("btnClaudeTrust").clicked() {
                    out = Some(Antwort::Trust { remember: true });
                }
            });
        }
        _ => {}
    }
    out
}

/// Zustand des Dialogs
#[derive(Default)]
pub struct KiDialog {
    filter: String,
    /// beim Öffnen freigegeben: steht oben, und beim Anklicken springt nichts unter der Maus weg
    first: Option<HashSet<String>>,
    /// zuletzt nachgesehen: Eintrag in Claude Code und in der Desktop-App
    entered: Option<(Instant, Lage, Lage)>,
}

#[cfg(test)]
impl Ki {
    pub(super) fn hub(&self) -> &Arc<Hub> {
        &self.hub
    }
    pub(super) fn watching(&self) -> usize {
        self.watching.len()
    }
    pub(super) fn listens(&self) -> bool {
        self.kanal.is_some()
    }
    pub(super) fn allows(&self, c: &Connection) -> bool {
        self.rights.as_ref().is_some_and(|r| r.on() && r.allows(c))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Nimmt am Gerät jemand eine andere Art an, während hier schon getippt wird, bleibt das Feld
    #[test]
    fn a_half_typed_password_keeps_its_field() {
        let mut v = Ansicht {
            id: 1,
            group: 1,
            client: String::new(),
            device: Geraet::default(),
            art: Art::Screen,
            purpose: String::new(),
            right: Recht::Control,
            state: Zustand::Live(Stand::Password { wrong: false }),
            last: String::new(),
            since: Instant::now(),
            note: "",
            missing: vec![Art::Screen],
            clicked: false,
            device_key: String::new(),
        };
        let (mut idle, mut typing) = (Eingabe::default(), Eingabe { secret: "ge".to_string().into(), ..Default::default() });
        assert!(!only_accept(&v, &mut idle) && !only_accept(&v, &mut typing));
        v.clicked = true;
        assert!(only_accept(&v, &mut idle) && !only_accept(&v, &mut typing));
        typing.secret.clear();
        assert!(!only_accept(&v, &mut typing), "auch nicht, wenn er noch einmal von vorn anfängt");
        assert_eq!((arts(&[Art::Files]), arts(&Art::ALL)), ("Dateien".into(), "Bild, Terminal und Dateien".into()));
    }

    #[test]
    fn line_for_claude() {
        let line = claude_command(Path::new("/opt/a b/cli"), Some(&PathBuf::from("/t/o'x.rmv")));
        if cfg!(windows) {
            assert_eq!(line, "claude mcp add --scope user remote-manager '--' '/opt/a b/cli' --vault '/t/o''x.rmv' mcp");
        } else {
            assert_eq!(line, r"claude mcp add --scope user remote-manager -- '/opt/a b/cli' --vault '/t/o'\''x.rmv' mcp");
        }
    }
}
