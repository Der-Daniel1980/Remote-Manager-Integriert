//! „Claude-Zugriff“ in der Hauptansicht (docs/CLAUDE-ZUGRIFF.md): Schalter und Freigaben, Rückfragen und die Anzeige laufender Sitzungen.
//! Entschieden wird nur hier, mit einem Klick des Nutzers; die Arbeit macht `rmcore::ki`.
//! Untermodul von app.rs – arbeitet direkt auf dem Zustand des Fensters.

use super::kiblick::Zusehen;
use super::view::{NavIcon, nav_row};
use super::*;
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
    /// Eingaben zu den Fragen, je Sitzung: Benutzer und Kennwort bzw. Code
    typed: HashMap<u64, (String, Zeroizing<String>)>,
    /// zuletzt auf sich aufmerksam gemacht für
    called: Option<(u64, Instant)>,
    /// was der Fenstertitel gerade voranstellt
    titled: &'static str,
    /// offene Fenster „Zusehen“
    watching: Vec<Zusehen>,
}

/// Was in Seitenleiste, Fragen oder Dialog ausgelöst wurde
enum Act {
    Allow(u64, Recht),
    Deny(u64),
    Stop(u64),
    Watch(u64),
    Dismiss(u64),
    Answer(u64, Antwort),
}

impl Ki {
    pub(super) fn new(dir: PathBuf, vault: &Path, notify: rmcore::launch::Notify) -> Ki {
        let log = Protokoll::new(dir.join("claude-protokoll.txt"));
        let ort = if cfg!(test) { Ort::within(&dir, &dir, vault) } else { Ort::of(vault) };
        Ki { dir, ort, hub: Hub::new(log, move || notify()), rights: None, kanal: None, typed: HashMap::new(), called: None, titled: "", watching: Vec::new() }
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
        let views = self.ki.hub.views();
        self.ki.typed.retain(|id, _| views.iter().any(|v| v.id == *id && wants_user(v)));
        self.ki_attention(ctx, &views);
        if views.iter().any(is_open) {
            // für „seit“ und Zeitabläufe
            ctx.request_repaint_after(Duration::from_secs(1));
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
            let params = rmcore::session::Params { kind, id: clean_rustdesk_id(&c.host), name: c.name.clone(), server };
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
        let shown: Vec<&Ansicht> = views.iter().filter(|v| is_open(v) || v.since.elapsed() < Duration::from_secs(60)).collect();
        if shown.is_empty() {
            return;
        }
        let p = palette(ui);
        let mut act = None;
        egui::Panel::top("claude").show_separator_line(false).frame(egui::Frame::new().fill(p.surface).inner_margin(egui::Margin { left: 16, right: 12, top: 12, bottom: 0 })).show(ui, |ui| {
            // Mindesthöhe, sonst richtet sich die Liste nach dem noch leeren Bereich und zeigt nur einen Streifen
            let height = (ui.ctx().content_rect().height() * 0.5).min(330.0);
            egui::ScrollArea::vertical().max_height(height).min_scrolled_height(height).auto_shrink([false, true]).show(ui, |ui| {
                for v in shown {
                    let edge = if wants_user(v) { accent(ui) } else { p.border_strong };
                    egui::Frame::new().fill(p.band).stroke(egui::Stroke::new(if wants_user(v) { 2.0 } else { 1.0 }, edge)).corner_radius(12).inner_margin(egui::Margin::same(12)).show(ui, |ui| {
                        ui.set_width(ui.available_width());
                        ui.push_id(v.id, |ui| act = card(ui, v, self.ki.typed.entry(v.id).or_default()).or(act.take()));
                    });
                    ui.add_space(4.0);
                }
            });
        });
        let hub = self.ki.hub.clone();
        match act {
            Some(Act::Allow(id, right)) => hub.allow(id, right),
            Some(Act::Deny(id)) => hub.deny(id),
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
        let Some(Dialog::Ki(d)) = self.dialogs.last_mut() else { return };
        let mut filter = std::mem::take(&mut d.filter);
        let (Some(v), Some(rights)) = (&self.vault, &self.ki.rights) else { return };
        let first = d.first.get_or_insert_with(|| v.data.visible().filter(|c| rights.allows(c)).map(|c| c.id.clone()).collect());
        let mut list: Vec<(Connection, bool)> = v.data.visible().filter(|c| possible(c)).map(|c| (c.clone(), rights.allows(c))).collect();
        list.sort_by_key(|(c, _)| (!first.contains(&c.id), c.group.to_lowercase(), c.name.to_lowercase()));
        let (mut on, clients) = (rights.on(), self.ki.hub.clients());
        let (mut close, mut copy, mut open_log, mut turned, mut changed) = (false, false, false, false, None);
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
            let height = (ui.available_height() - 190.0).clamp(80.0, 300.0);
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
            footer(ui, |ui| {
                close = primary_button(ui, "Schließen").aid("btnClose").clicked() || crate::dialogs::escape_pressed(ctx);
                open_log = ui.button("Protokoll öffnen").aid("btnClaudeLog").on_hover_text("Was Claude wann an welchem Gerät getan hat").clicked();
                copy = ui.button("Eintrag für Claude kopieren").aid("btnClaudeCopy").on_hover_text("Befehl, der diesen Zugang einmalig in Claude Code einträgt").clicked();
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
            let line = claude_command(&rmcore::paths::sibling_exe("remote-manager-integriert-cli"), (self.vault_path != rmcore::paths::default_vault()).then_some(&self.vault_path));
            self.copy_plain(&line);
            self.status = "Befehl kopiert – einmal im Terminal ausführen, dann Claude Code neu starten".into();
        }
        if open_log {
            let path = self.ki.hub.log_path().to_path_buf();
            if !path.exists() {
                self.message("Protokoll", "Es gibt noch keine Einträge.");
            } else {
                let _ = std::process::Command::new(if cfg!(windows) { "notepad" } else { "xdg-open" }).arg(path).spawn();
            }
        }
        if close {
            self.dialogs.retain(|d| !matches!(d, Dialog::Ki(_)));
        }
    }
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
    Geraet { id: c.id.clone(), name: c.name.clone(), folder: c.group.clone(), rdp: c.is_rdp(), host: c.host.trim().into(), user }
}

fn card(ui: &mut egui::Ui, v: &Ansicht, typed: &mut (String, Zeroizing<String>)) -> Option<Act> {
    let mut act = None;
    let ready = v.since.elapsed() >= PAUSE;
    if !ready && wants_user(v) {
        ui.ctx().request_repaint_after(PAUSE - v.since.elapsed());
    }
    let d = &v.device;
    let place = if !d.rdp {
        group_digits(&clean_rustdesk_id(&d.host))
    } else if d.user.is_empty() {
        d.host.clone()
    } else {
        format!("{} als {}", d.host, d.user)
    };
    let title = |ui: &mut egui::Ui, text: String| ui.add(egui::Label::new(RichText::new(text).family(semibold()).size(15.0)).wrap());
    let id = v.id;
    match &v.state {
        Zustand::Ask => {
            title(ui, format!("Claude möchte auf „{}“ zugreifen", d.name)).aid("lblClaudeAsk");
            ui.label(format!("{} · {} · {place}", v.art.label(), if d.rdp { "RDP" } else { "RustDesk" }));
            ui.add(egui::Label::new(format!("Zweck laut {}: „{}“", v.client, v.purpose)).wrap());
            hint(ui, warning(v));
            ui.horizontal_wrapped(|ui| {
                let all = match v.art {
                    Art::Files => "Lesen und schreiben erlauben",
                    _ => "Erlauben",
                };
                if primary_button_enabled(ui, ready, all).aid("btnClaudeAllow").clicked() {
                    act = Some(Act::Allow(id, Recht::Control));
                }
                let look = match v.art {
                    Art::Screen => Some("Nur ansehen"),
                    Art::Files => Some("Nur vom Gerät holen"),
                    // Ein Terminal nur zum Ansehen gibt es nicht
                    Art::Terminal => None,
                };
                if look.is_some_and(|t| ui.add_enabled(ready, egui::Button::new(t)).aid("btnClaudeView").clicked()) {
                    act = Some(Act::Allow(id, Recht::View));
                }
                if ui.button("Ablehnen").aid("btnClaudeDeny").clicked() {
                    act = Some(Act::Deny(id));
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
                        ui.add(egui::Label::new(RichText::new(format!("Claude auf „{}“: {reason}", d.name)).color(muted(ui))).wrap());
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
                Zustand::Live(Stand::Accept) => format!("„{}“: Am Gerät muss jemand die Verbindung annehmen", d.name),
                Zustand::Live(l) if l.asks() => format!("„{}“ für Claude verbinden", d.name),
                _ => format!("„{}“ wird für Claude verbunden …", d.name),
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
                        if !v.last.is_empty() {
                            ui.add(egui::Label::new(RichText::new(format!("· {} · {}", v.art.label(), v.last)).small().color(muted(ui))).truncate()).aid("lblClaudeLast");
                        }
                    });
                });
            });
            if let Zustand::Live(l) = state {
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

/// Was die Verbindung wissen will. Claude erfährt nur, dass gefragt wird.
fn question(ui: &mut egui::Ui, l: &Stand, ready: bool, typed: &mut (String, Zeroizing<String>)) -> Option<Antwort> {
    let mut out = None;
    let field = |ui: &mut egui::Ui, text: &mut Zeroizing<String>, hint: &str, hidden: bool| {
        let r = ui.add(egui::TextEdit::singleline(&mut **text).password(hidden).hint_text(hint).desired_width(230.0)).secret();
        // Verbraucht, sonst startete dasselbe Enter die in der Liste gewählte Verbindung
        r.lost_focus() && ui.input_mut(|i| i.consume_key(egui::Modifiers::NONE, egui::Key::Enter))
    };
    match l {
        Stand::Password { wrong } => {
            ui.label("Kennwort des RustDesk-Geräts (Claude bekommt es nicht zu sehen):");
            if *wrong {
                ui.colored_label(err_color(ui), "Das Kennwort stimmt nicht.");
            }
            ui.horizontal(|ui| {
                let enter = field(ui, &mut typed.1, "Kennwort", true);
                if (primary_button(ui, "Verbinden").aid("btnClaudePassword").clicked() || enter) && !typed.1.is_empty() {
                    out = Some(Antwort::Password(std::mem::take(&mut typed.1)));
                }
            });
        }
        Stand::Code { wrong } => {
            ui.label("Das Gerät verlangt einen Code für die Zwei-Faktor-Anmeldung:");
            if *wrong {
                ui.colored_label(err_color(ui), "Der Code stimmt nicht.");
            }
            ui.horizontal(|ui| {
                let enter = field(ui, &mut typed.1, "Code", false);
                if (primary_button(ui, "Weiter").clicked() || enter) && !typed.1.is_empty() {
                    out = Some(Antwort::Code(std::mem::take(&mut typed.1)));
                }
            });
        }
        Stand::Login { user, error } => {
            if typed.0.is_empty() {
                typed.0 = user.clone();
            }
            ui.label("Anmeldung am Server (Claude bekommt sie nicht zu sehen):");
            if !error.is_empty() {
                ui.colored_label(err_color(ui), error);
            }
            ui.horizontal_wrapped(|ui| {
                ui.add(egui::TextEdit::singleline(&mut typed.0).hint_text("Benutzer").desired_width(200.0));
                let enter = field(ui, &mut typed.1, "Kennwort", true);
                if (primary_button(ui, "Anmelden").clicked() || enter) && !typed.0.is_empty() && !typed.1.is_empty() {
                    out = Some(Antwort::Login { user: typed.0.clone(), password: std::mem::take(&mut typed.1) });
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
    #[test]
    fn line_for_claude() {
        use std::path::{Path, PathBuf};
        let line = super::claude_command(Path::new("/opt/a b/cli"), Some(&PathBuf::from("/t/o'x.rmv")));
        if cfg!(windows) {
            assert_eq!(line, "claude mcp add --scope user remote-manager '--' '/opt/a b/cli' --vault '/t/o''x.rmv' mcp");
        } else {
            assert_eq!(line, r"claude mcp add --scope user remote-manager -- '/opt/a b/cli' --vault '/t/o'\''x.rmv' mcp");
        }
    }
}
