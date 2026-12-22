//! Hauptfenster: Sperrbildschirm, Werkzeugleiste, Ordnerbaum, Verbindungsliste, Statuszeile – und der Abgleich mit
//! Nextcloud und OneDrive im Hintergrund.

use crate::dialogs::*;
use crate::pmui::*;
use crate::widgets::*;
use eframe::egui::{self, RichText};
use egui_extras::{Column, TableBuilder};
use rmcore::launch::{Job, Launcher, Msg};
use rmcore::model::*;
use rmcore::options::Resolved;
use rmcore::remote::Remote;
use rmcore::sync::Outcome as SyncOutcome;
use rmcore::vault::{Vault, VaultError};
use rmcore::pm::{self, Mfa, PmError, Provider};
use rmcore::{nextcloud, onedrive};
use std::collections::{BTreeSet, HashMap, HashSet};
use std::path::PathBuf;
use std::sync::mpsc::{channel, Receiver, Sender};
use std::time::{Duration, Instant};
use zeroize::{Zeroize, Zeroizing};

#[derive(PartialEq)]
enum LockMode {
    Create,
    Unlock,
}

struct LockScreen {
    mode: LockMode,
    pw: String,
    pw2: String,
    remember: bool,
    error: String,
}

/// Abgleichszustand eines Ziels
#[derive(Default)]
struct SyncState {
    busy: bool,
    due: Option<Instant>,
    last: Option<Instant>,
    /// während des laufenden Abgleichs wurde lokal gespeichert
    edits_during: bool,
    status: String,
    error: bool,
}

fn idx(c: Cloud) -> usize {
    c as usize
}

/// Spalten der Liste; die Zahl ist zugleich der Sortierschlüssel
#[derive(Clone, Copy, PartialEq)]
enum Col {
    Name = 0,
    Host = 1,
    Kind = 2,
    Cred = 3,
    Last = 4,
    Notes = 5,
}

impl Col {
    fn title(self) -> &'static str {
        ["Name", "Host", "Typ", "Anmeldung", "Zuletzt verbunden", "Notizen"][self as usize]
    }
}

enum Row<'a> {
    Group { name: String, count: usize },
    Conn(&'a Connection),
}

const ROW_HEIGHT: f32 = 28.0;

pub struct App {
    vault_path: PathBuf,
    vault: Option<Vault>,
    lock: LockScreen,
    search: String,
    focus_search: bool,
    selected: BTreeSet<String>,
    anchor: Option<String>,
    status: String,
    dialogs: Vec<Dialog>,
    launcher: Launcher,
    rx: Receiver<Msg>,
    sort_col: usize,
    sort_desc: bool,
    clipboard: Option<arboard::Clipboard>,
    clear_clipboard_at: Option<(Instant, String)>,
    /// Verbindungen, die nach einer Rückfrage (Windows-Anmeldung) noch gestartet werden sollen
    pending_connect: Vec<(String, Option<Credential>)>,
    /// gewählter Ordner im Baum ("" = alle)
    selected_folder: String,
    /// zugeklappte Ordner im Baum
    collapsed: BTreeSet<String>,
    notify: rmcore::launch::Notify,
    // Abgleich
    nc: Option<nextcloud::Config>,
    od: Option<onedrive::Config>,
    sync: [SyncState; 2],
    /// Laufnummer je Ziel: Sperren, Trennen und Neuverbinden zählen sie hoch – das Ergebnis eines Abgleichs, der davor
    /// gestartet wurde, gehört nicht mehr zum jetzigen Zustand und wird verworfen
    sync_gen: [u64; 2],
    sync_tx: Sender<(Cloud, u64, SyncOutcome)>,
    sync_rx: Receiver<(Cloud, u64, SyncOutcome)>,
    was_focused: bool,
    /// nächster Blick auf die Tresordatei: hat ein anderes Programm (CLI) sie geändert?
    reload_at: Instant,
    /// zuletzt gemeldeter Fehler beim Nachladen (jeder nur einmal)
    reload_error: String,
    look: Look,
    /// Schriftgröße, für die die Mindestgröße des Fensters zuletzt gesetzt wurde
    min_size_zoom: f32,
    frame_theme_refreshed: bool,
    icon: Option<egui::TextureHandle>,
    // Passwortmanager (docs/PASSWORTMANAGER.md)
    /// entsperrte Passwortmanager dieser Sitzung (Bitwarden-Sitzungsschlüssel, Passbolt-Passphrase)
    pm_access: HashMap<Provider, pm::Access>,
    pm_tx: Sender<PmMsg>,
    pm_rx: Receiver<PmMsg>,
    /// Laufnummer: Sperren zählt sie hoch – Ergebnisse davor gestarteter Aufträge werden verworfen
    pm_gen: u64,
    /// Kennung des zuletzt geöffneten Entsperren-Dialogs
    pm_ticket: u64,
    /// in den Einstellungen „merken“ angehakt, aber noch nichts gespeichert → im Entsperren-Dialog vorbelegt
    pm_remember_wish: HashSet<Provider>,
    /// Stand je Passwortmanager: geänderte Einstellungen zählen ihn hoch – ein davor gestarteter Auftrag legt seinen Zugang
    /// dann nicht mehr ab
    pm_epoch: HashMap<Provider, u64>,
    /// Passwortmanager, für die gerade ein Auftrag entsperrt; weitere Wünsche warten darauf, statt parallel zu entsperren
    /// (ein zweites `bw unlock` machte die Sitzung des ersten ungültig)
    pm_unlocking: HashSet<Provider>,
    pm_waiting: HashMap<Provider, Vec<PmOp>>,
}

impl App {
    pub fn new(cc: &eframe::CreationContext<'_>, vault_path: PathBuf) -> Self {
        let (tx, rx) = channel();
        let ctx = cc.egui_ctx.clone();
        let notify: rmcore::launch::Notify = std::sync::Arc::new(move || ctx.request_repaint());
        let (sync_tx, sync_rx) = channel();
        let (pm_tx, pm_rx) = channel();
        let icon = egui::ColorImage::from_rgba_unmultiplied([96, 96], &crate::icon::rgba(96));
        let mut app = App {
            vault_path: vault_path.clone(),
            vault: None,
            lock: LockScreen { mode: LockMode::Unlock, pw: String::new(), pw2: String::new(), remember: false, error: String::new() },
            search: String::new(),
            focus_search: false,
            selected: BTreeSet::new(),
            anchor: None,
            status: String::new(),
            dialogs: Vec::new(),
            launcher: Launcher::new(tx, notify.clone()),
            rx,
            sort_col: 0,
            sort_desc: false,
            clipboard: None,
            clear_clipboard_at: None,
            pending_connect: Vec::new(),
            selected_folder: String::new(),
            collapsed: BTreeSet::new(),
            notify,
            nc: None,
            od: None,
            sync: [SyncState::default(), SyncState::default()],
            sync_gen: [0, 0],
            sync_tx,
            sync_rx,
            was_focused: true,
            reload_at: Instant::now(),
            reload_error: String::new(),
            look: Look::load(),
            min_size_zoom: 1.0,
            frame_theme_refreshed: false,
            icon: Some(cc.egui_ctx.load_texture("app-icon", icon, egui::TextureOptions::LINEAR)),
            pm_access: HashMap::new(),
            pm_tx,
            pm_rx,
            pm_gen: 0,
            pm_ticket: 0,
            pm_remember_wish: HashSet::new(),
            pm_epoch: HashMap::new(),
            pm_unlocking: HashSet::new(),
            pm_waiting: HashMap::new(),
        };
        setup_style(&cc.egui_ctx);
        app.look.apply(&cc.egui_ctx);
        if !Vault::exists(&vault_path) {
            app.lock.mode = LockMode::Create;
        } else if let Some(v) = Vault::try_auto_unlock(&vault_path) {
            app.vault = Some(v);
            app.after_unlock();
        }
        app.lock.remember = rmcore::vault::auto_unlock_enabled(&vault_path);
        app
    }

    fn data(&self) -> &VaultData {
        &self.vault.as_ref().expect("Tresor entsperrt").data
    }

    fn save(&mut self) {
        if let Some(v) = &self.vault {
            if let Err(e) = v.save() {
                self.dialogs.push(Dialog::Message { title: "Speichern fehlgeschlagen".into(), text: e.to_string() });
                return;
            }
            self.mark_pending();
            // Hat das Speichern Änderungen eines anderen Programms mit eingearbeitet, sie gleich auch anzeigen
            self.reload_at = Instant::now();
        }
    }

    /// Änderungen anderer Programme am Tresor übernehmen (docs/AUTOMATION.md §1): alle 2 s und beim Zurückkehren ins
    /// Fenster nachsehen, ob sich die Datei geändert hat, und dann zusammenführen.
    fn reload_tick(&mut self, ctx: &egui::Context) {
        let Some(v) = self.vault.as_mut() else { return };
        let now = Instant::now();
        let back = !self.was_focused && ctx.input(|i| i.viewport().focused.unwrap_or(true));
        if !back && now < self.reload_at {
            ctx.request_repaint_after(self.reload_at - now);
            return;
        }
        self.reload_at = now + Duration::from_secs(2);
        ctx.request_repaint_after(Duration::from_secs(2));
        match v.reload_if_changed() {
            Ok(changed) => {
                self.reload_error.clear();
                if changed {
                    // was von außen kam, muss auch zu den Abgleichszielen
                    self.mark_pending();
                    let ids: BTreeSet<String> = self.data().connections.iter().map(|c| c.id.clone()).collect();
                    self.selected.retain(|id| ids.contains(id));
                }
            }
            Err(VaultError::KeyChanged) => {
                // unter dem alten Schlüssel lässt sich nichts mehr speichern – neu entsperren
                self.pm_forget_all();
                for c in Cloud::ALL {
                    self.reset_sync(c);
                }
                self.vault = None;
                self.dialogs.clear();
                self.selected.clear();
                self.pending_connect.clear();
                self.lock = LockScreen {
                    mode: LockMode::Unlock,
                    pw: String::new(),
                    pw2: String::new(),
                    remember: false,
                    error: "Der Tresor wurde von einem anderen Programm unter ein neues Master-Passwort gestellt – bitte damit entsperren.".into(),
                };
            }
            Err(e) => {
                let text = format!("Tresordatei lässt sich nicht nachladen: {e}");
                if self.reload_error != text {
                    self.status = text.clone();
                    self.reload_error = text;
                    // Ein Teil kann schon übernommen sein (nur das Zurückschreiben schlug fehl) – auch der muss zu den
                    // Abgleichszielen
                    self.mark_pending();
                }
            }
        }
    }

    fn message(&mut self, title: &str, text: impl Into<String>) {
        self.dialogs.push(Dialog::Message { title: title.into(), text: text.into() });
    }

    /// Fehlertext im obersten Dialog anzeigen
    fn dialog_error(&mut self, text: impl Into<String>) {
        if let Some(d) = self.dialogs.last_mut() {
            d.set_error(text.into());
        }
    }

    // ---------------- Abgleich mit Nextcloud / OneDrive ----------------

    fn connected(&self, c: Cloud) -> bool {
        match c {
            Cloud::Nextcloud => self.nc.is_some(),
            Cloud::OneDrive => self.od.is_some(),
        }
    }

    fn after_unlock(&mut self) {
        self.nc = nextcloud::Config::load(&self.vault_path);
        self.od = onedrive::Config::load(&self.vault_path);
        for c in Cloud::ALL {
            self.reset_sync(c);
            self.sync[idx(c)].due = self.connected(c).then(Instant::now);
        }
    }

    /// Abgleichszustand eines Ziels neu beginnen; ein noch laufender Abgleich liefert dann ins Leere
    fn reset_sync(&mut self, c: Cloud) {
        self.sync_gen[idx(c)] += 1;
        self.sync[idx(c)] = SyncState::default();
    }

    /// ETag/Pending des Ziels merken (liegt in dessen Konfigurationsdatei)
    fn remember(&mut self, c: Cloud, etag: Option<String>, pending: bool) {
        let saved = match c {
            Cloud::Nextcloud => self.nc.as_mut().map(|cfg| {
                cfg.etag = etag.unwrap_or_else(|| cfg.etag.clone());
                cfg.pending = pending;
                cfg.save(&self.vault_path)
            }),
            Cloud::OneDrive => self.od.as_mut().map(|cfg| {
                cfg.etag = etag.unwrap_or_else(|| cfg.etag.clone());
                cfg.pending = pending;
                cfg.save(&self.vault_path)
            }),
        };
        if let Some(Err(e)) = saved {
            self.sync[idx(c)].status = format!("Einstellungen lassen sich nicht speichern ({e})");
            self.sync[idx(c)].error = true;
        }
    }

    /// Lokale Änderung: in ~2 s zu allen verbundenen Zielen hochladen
    fn mark_pending(&mut self) {
        for c in Cloud::ALL {
            if self.connected(c) {
                self.remember(c, None, true);
                let s = &mut self.sync[idx(c)];
                s.edits_during |= s.busy;
                s.due = Some(Instant::now() + Duration::from_secs(2));
            }
        }
    }

    /// Startet den Abgleich mit einem Ziel. false: gerade nicht möglich (ein anderer Abgleich läuft noch).
    fn start_sync(&mut self, c: Cloud, master_password: Option<String>) -> bool {
        if self.sync.iter().any(|s| s.busy) {
            return false;
        }
        let Some(v) = self.vault.as_ref() else { return false };
        let snap = v.snapshot();
        let job: Box<dyn FnOnce() -> SyncOutcome + Send> = match c {
            Cloud::Nextcloud => {
                let Some(cfg) = self.nc.clone() else { return false };
                let Some(app_pw) = nextcloud::load_password(&self.vault_path) else {
                    let s = &mut self.sync[idx(c)];
                    s.status = "Nextcloud: App-Passwort fehlt – bitte „Nextcloud verbinden“ erneut ausführen".into();
                    s.error = true;
                    s.due = None;
                    return true;
                };
                Box::new(move || rmcore::sync::run(&snap, &cfg, &app_pw, master_password.as_deref()))
            }
            Cloud::OneDrive => {
                let Some(cfg) = self.od.clone() else { return false };
                let path = self.vault_path.clone();
                // das Zugriffstoken der Direkt-Anmeldung wird im Hintergrund geholt, nicht in der Oberfläche
                Box::new(move || match cfg.target(&path) {
                    Ok(target) => rmcore::sync::run_with(&snap, target.as_ref(), &cfg.etag, master_password.as_deref()),
                    Err(e) => SyncOutcome::Error(e),
                })
            }
        };
        let s = &mut self.sync[idx(c)];
        s.busy = true;
        s.due = None;
        s.edits_during = false;
        s.error = false;
        s.status = "gleiche ab …".into();
        let (tx, notify, generation) = (self.sync_tx.clone(), self.notify.clone(), self.sync_gen[idx(c)]);
        std::thread::spawn(move || {
            let _ = tx.send((c, generation, job()));
            notify();
        });
        true
    }

    fn on_sync(&mut self, c: Cloud, o: SyncOutcome) {
        self.sync[idx(c)].busy = false;
        self.sync[idx(c)].last = Some(Instant::now());
        match o {
            SyncOutcome::Done { data, key, etag, uploaded } => {
                let mut news = false;
                if let Some(v) = self.vault.as_mut() {
                    let new_key = key.is_some();
                    if let Some(k) = key {
                        v.adopt_key(&k);
                        news = true;
                    }
                    if let Some(d) = data {
                        // erneut zusammenführen: seit dem Start des Abgleichs kann lokal weitergearbeitet worden sein
                        v.data = rmcore::merge::merge(&v.data, &d);
                        news = true;
                    }
                    if let Err(e) = v.save() {
                        // ETag/Pending nicht fortschreiben – der nächste Abgleich holt den Stand erneut
                        let s = &mut self.sync[idx(c)];
                        s.status = format!("Tresor lässt sich lokal nicht speichern ({e})");
                        s.error = true;
                        return;
                    }
                    if new_key && rmcore::vault::auto_unlock_enabled(&self.vault_path) {
                        let _ = v.set_auto_unlock(true);
                    }
                }
                let edits = self.sync[idx(c)].edits_during;
                self.remember(c, Some(etag), edits);
                let s = &mut self.sync[idx(c)];
                if edits {
                    s.due = Some(Instant::now() + Duration::from_secs(2));
                }
                if !s.error {
                    s.status = format!("abgeglichen {}{}", chrono::Local::now().format("%H:%M"), if uploaded { " ⬆" } else { "" });
                }
                // Neues von diesem Ziel an das andere weitergeben
                if news {
                    for other in Cloud::ALL {
                        if other != c && self.connected(other) {
                            self.remember(other, None, true);
                            self.sync[idx(other)].due.get_or_insert_with(Instant::now);
                        }
                    }
                }
            }
            SyncOutcome::NeedPassword => self.dialogs.push(Dialog::SyncPassword { cloud: c, pw: String::new(), error: String::new() }),
            SyncOutcome::Error(e) => {
                let s = &mut self.sync[idx(c)];
                s.status = e;
                s.error = true;
            }
        }
    }

    fn sync_tick(&mut self, ctx: &egui::Context) {
        while let Ok((c, generation, o)) = self.sync_rx.try_recv() {
            // Gestartet vor dem Sperren, Trennen oder Neuverbinden: nichts davon übernehmen – weder Schlüssel und Daten
            // noch den ETag (ein ETag ohne den zugehörigen Stand ließe den nächsten Abgleich fremde Änderungen überschreiben)
            if generation == self.sync_gen[idx(c)] && self.vault.is_some() {
                self.on_sync(c, o);
            }
        }
        if self.vault.is_none() {
            return;
        }
        // beim Zurückkehren ins Fenster abgleichen, wenn der letzte Abgleich > 2 min her ist
        let focused = ctx.input(|i| i.viewport().focused.unwrap_or(true));
        let back = focused && !self.was_focused;
        self.was_focused = focused;
        let now = Instant::now();
        for c in Cloud::ALL {
            let connected = self.connected(c);
            let s = &mut self.sync[idx(c)];
            if connected && back && !s.busy && s.due.is_none() && s.last.is_none_or(|t| t.elapsed() > Duration::from_secs(120)) {
                s.due = Some(now);
            }
        }
        // immer nur ein Abgleich zur selben Zeit; nicht, solange nach dem Passwort gefragt wird
        let blocked = self.sync.iter().any(|s| s.busy) || matches!(self.dialogs.last(), Some(Dialog::SyncPassword { .. }));
        let mut wake: Option<Instant> = None;
        for c in Cloud::ALL {
            let Some(due) = self.sync[idx(c)].due.filter(|_| self.connected(c)) else { continue };
            if now < due {
                wake = Some(wake.map_or(due, |w| w.min(due)));
            } else if !blocked && self.start_sync(c, None) {
                break;
            }
        }
        if let Some(due) = wake {
            ctx.request_repaint_after(due.saturating_duration_since(now));
        }
    }

    /// Verknüpfte Schlüsseldateien in den Tresor holen (beim Verbinden mit Nextcloud/OneDrive)
    fn take_all_key_files(&mut self) -> Vec<String> {
        let mut errors = Vec::new();
        if let Some(v) = self.vault.as_mut() {
            for c in v.data.credentials.iter_mut().filter(|c| !c.key_file.is_empty() && c.private_key.is_empty()) {
                if let Err(e) = crate::dialogs::take_key_file(c) {
                    errors.push(format!("{}: {e}", c.display_name()));
                }
            }
        }
        errors
    }

    /// Nach „verbinden“: Ziel merken, Schlüssel übernehmen, speichern und sofort abgleichen
    fn connected_now(&mut self, c: Cloud, import_keys: bool) {
        self.dialogs.pop();
        let errors = if import_keys { self.take_all_key_files() } else { Vec::new() };
        self.reset_sync(c);
        self.save();
        if !self.start_sync(c, None) {
            self.sync[idx(c)].due = Some(Instant::now());
        }
        let mut text = format!("{} verbunden. Der Tresor wird jetzt abgeglichen (Status unten in der Statuszeile).", c.label());
        if !errors.is_empty() {
            text += &format!("\n\nNicht übernommene Schlüssel:\n  {}", errors.join("\n  "));
        }
        self.message(c.label(), text);
    }

    /// Neuer Rechner: geladene Datei als lokalen Tresor ablegen. Der Fehlertext landet im Dialog.
    fn install_downloaded(&mut self, c: Cloud, got: Result<Option<(Vec<u8>, String)>, String>) -> Option<String> {
        let (bytes, etag) = match got {
            Ok(Some(x)) => x,
            Ok(None) => {
                self.dialog_error(format!("Unter diesem Pfad liegt {} noch kein Tresor.", c.place()));
                return None;
            }
            Err(e) => {
                self.dialog_error(e);
                return None;
            }
        };
        if Vault::exists(&self.vault_path) {
            self.dialog_error("Hier liegt inzwischen schon ein Tresor – er wird nicht überschrieben. Bitte das Programm neu starten.");
            return None;
        }
        match Vault::install_file(&self.vault_path, &String::from_utf8(bytes).unwrap_or_default()) {
            Ok(()) => Some(etag),
            Err(e) => {
                self.dialog_error(format!("Die Datei ist kein gültiger Tresor: {e}"));
                None
            }
        }
    }

    fn downloaded(&mut self, c: Cloud, config_saved: Result<(), String>) {
        self.dialogs.pop();
        self.lock.mode = LockMode::Unlock;
        match config_saved {
            Ok(()) => self.message(c.label(), "Tresor geladen. Bitte jetzt mit dem Master-Passwort entsperren."),
            Err(e) => self.message(c.label(), format!("Tresor geladen, aber die Verbindung konnte nicht gespeichert werden: {e}")),
        }
    }

    // ---------------- Sperrbildschirm ----------------

    fn lock_screen(&mut self, ui: &mut egui::Ui) {
        let p = palette(ui);
        egui::CentralPanel::no_frame().frame(egui::Frame::new().fill(p.bg).inner_margin(egui::Margin::same(16))).show(ui, |ui| {
            let create = self.lock.mode == LockMode::Create;
            let inner = (ui.available_width() - 60.0).clamp(240.0, 400.0);
            let estimate = if create { 520.0 } else { 430.0 };
            ui.add_space(((ui.available_height() - estimate) / 2.0).max(0.0));
            ui.vertical_centered(|ui| {
                let mut submit = false;
                card(ui).show(ui, |ui| {
                    ui.set_width(inner);
                    if let Some(icon) = &self.icon {
                        ui.add(egui::Image::from_texture(egui::load::SizedTexture::new(icon.id(), egui::vec2(56.0, 56.0))));
                    }
                    ui.add_space(4.0);
                    ui.label(RichText::new(if create { "Neuen Tresor anlegen" } else { "Tresor entsperren" }).heading());
                    if create {
                        hint(ui, "Alle Verbindungen und Zugangsdaten werden mit diesem Master-Passwort verschlüsselt (AES-256, PBKDF2 mit 600.000 Runden). Ohne das Passwort lassen sich die Daten nicht wiederherstellen.");
                    }
                    ui.add_space(8.0);
                    let r = ui.add(egui::TextEdit::singleline(&mut self.lock.pw).password(true).hint_text("Master-Passwort").desired_width(inner).margin(egui::Margin::symmetric(8, 6)));
                    if !r.has_focus() && ui.memory(|m| m.focused().is_none()) && self.dialogs.is_empty() {
                        r.request_focus();
                    }
                    submit = r.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
                    if create {
                        let r2 = ui.add(egui::TextEdit::singleline(&mut self.lock.pw2).password(true).hint_text("Wiederholen").desired_width(inner).margin(egui::Margin::symmetric(8, 6)));
                        submit = r2.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
                    }
                    ui.add_space(2.0);
                    ui.checkbox(&mut self.lock.remember, if cfg!(windows) { "Auf diesem PC automatisch entsperren" } else { "Automatisch entsperren (KWallet / Secret Service)" });
                    hint(ui, "Der Schlüssel wird dann an dein Benutzerkonto gebunden gespeichert. Auf anderen Rechnern bleibt das Master-Passwort nötig.");
                    if !self.lock.error.is_empty() {
                        ui.colored_label(err_color(ui), &self.lock.error);
                    }
                    ui.add_space(6.0);
                    if primary_button_wide(ui, if create { "Tresor anlegen" } else { "Entsperren" }, inner).clicked() {
                        submit = true;
                    }
                    if create {
                        ui.add_space(6.0);
                        hint(ui, "Schon einen Tresor auf einem anderen Rechner?");
                        ui.horizontal(|ui| {
                            let w = (inner - ui.spacing().item_spacing.x) / 2.0;
                            if ui.add(egui::Button::new("Aus Nextcloud laden …").min_size(egui::vec2(w, 30.0))).clicked() {
                                self.dialogs.push(Dialog::NcConnect(Box::new(NcConnect::new(true))));
                            }
                            if ui.add(egui::Button::new("Aus OneDrive laden …").min_size(egui::vec2(w, 30.0))).clicked() {
                                self.dialogs.push(Dialog::OdConnect(Box::new(OdConnect::new(true, None))));
                            }
                        });
                    }
                });
                ui.add_space(8.0);
                ui.add(egui::Label::new(RichText::new(format!("Tresor: {}", self.vault_path.display())).small().color(muted(ui))).truncate());
                ui.add_space(6.0);
                ui.scope(|ui| {
                    ui.set_max_width(inner + 44.0);
                    self.look_controls(ui);
                });
                if submit {
                    self.submit_lock();
                }
            });
        });
    }

    /// Hell/Dunkel/wie das System und Schriftgröße (Menü „Mehr“ und Sperrbildschirm) – sofort wirksam und gemerkt
    fn look_controls(&mut self, ui: &mut egui::Ui) {
        let before = self.look;
        ui.horizontal(|ui| {
            ui.label(RichText::new("Darstellung").color(muted(ui)));
            ui.selectable_value(&mut self.look.theme, egui::ThemePreference::Light, "Hell");
            ui.selectable_value(&mut self.look.theme, egui::ThemePreference::Dark, "Dunkel");
            ui.selectable_value(&mut self.look.theme, egui::ThemePreference::System, "Wie das System");
        });
        ui.horizontal(|ui| {
            ui.label(RichText::new("Schrift").color(muted(ui)));
            for (zoom, name) in ZOOM_STEPS {
                ui.selectable_value(&mut self.look.zoom, zoom, name);
            }
        });
        if self.look != before {
            self.look.apply(ui.ctx());
            self.look.save();
        }
    }

    fn submit_lock(&mut self) {
        self.lock.error.clear();
        let res = if self.lock.mode == LockMode::Create {
            if Vault::exists(&self.vault_path) {
                // die Datei ist inzwischen da (z. B. Netzlaufwerk wieder verbunden): nie überschreiben
                self.lock.mode = LockMode::Unlock;
                self.lock.pw2.clear();
                self.lock.error = "Unter diesem Pfad liegt bereits ein Tresor – bitte mit seinem Master-Passwort entsperren.".into();
                return;
            }
            if self.lock.pw.chars().count() < 8 {
                self.lock.error = "Bitte mindestens 8 Zeichen verwenden.".into();
                return;
            }
            if self.lock.pw != self.lock.pw2 {
                self.lock.error = "Die beiden Eingaben stimmen nicht überein.".into();
                return;
            }
            Vault::create(&self.vault_path, &self.lock.pw)
        } else {
            Vault::unlock(&self.vault_path, &self.lock.pw)
        };
        match res {
            Ok(v) => {
                if let Err(e) = v.set_auto_unlock(self.lock.remember) {
                    self.message("Automatisch entsperren", e.to_string());
                }
                self.vault = Some(v);
                self.lock.pw.clear();
                self.lock.pw2.clear();
                self.lock.mode = LockMode::Unlock;
                self.after_unlock();
            }
            Err(VaultError::WrongPassword) => {
                self.lock.error = VaultError::WrongPassword.to_string();
                self.lock.pw.clear();
            }
            Err(e) => self.lock.error = e.to_string(),
        }
    }

    // ---------------- Hauptfenster ----------------

    fn filtered(&self) -> Vec<Connection> {
        let d = self.data();
        let terms: Vec<String> = self.search.split_whitespace().map(|t| t.to_lowercase()).collect();
        let mut list: Vec<Connection> = d
            .connections
            .iter()
            // Suche durchsucht alle Ordner, sonst nur den gewählten (inkl. Unterordner)
            .filter(|c| !terms.is_empty() || in_folder(&normalize_folder(&c.group), &self.selected_folder))
            .filter(|c| {
                if terms.is_empty() {
                    return true;
                }
                let cred = d.resolve_credential(c);
                let hay = format!("{} {} {} {} {} {} {}", c.name, c.host, c.group, c.kind, c.notes, cred.map(|x| x.rdp_user()).unwrap_or_default(), cred.map(|x| x.name.clone()).unwrap_or_default()).to_lowercase();
                terms.iter().all(|t| hay.contains(t))
            })
            .cloned()
            .collect();
        let col = self.sort_col;
        list.sort_by(|a, b| {
            let key = |c: &Connection| -> String {
                match col {
                    1 => c.host_display(),
                    2 => c.kind.clone(),
                    3 => d.resolve_credential(c).map(|x| x.display_name()).unwrap_or_default(),
                    5 => c.notes.clone(),
                    _ => c.name.clone(),
                }
                .to_lowercase()
            };
            // „Zuletzt verbunden“ als Zeitpunkt vergleichen, nicht als Text (verschiedene Zeitzonen/Schreibweisen)
            let r = if col == 4 { ts(&a.last_used).cmp(&ts(&b.last_used)) } else { key(a).cmp(&key(b)) };
            let r = r.then_with(|| a.name.to_lowercase().cmp(&b.name.to_lowercase()));
            if self.sort_desc { r.reverse() } else { r }
        });
        // Ordner: alphabetisch, „Ohne Ordner“ zuletzt
        list.sort_by_key(|c| (c.group.is_empty(), c.group.to_lowercase()));
        list
    }

    fn main_screen(&mut self, ui: &mut egui::Ui) {
        let ctx = ui.ctx().clone();
        let p = palette(ui);
        let mut lock = false;
        egui::Panel::top("toolbar").frame(egui::Frame::new().fill(p.surface).inner_margin(egui::Margin::symmetric(12, 8))).show(ui, |ui| lock = self.toolbar(ui));
        egui::Panel::bottom("status").frame(egui::Frame::new().fill(p.bg).inner_margin(egui::Margin::symmetric(12, 5))).show(ui, |ui| self.status_bar(ui));
        egui::Panel::left("folders").resizable(true).default_size(236.0).size_range(170.0..=440.0).frame(egui::Frame::new().fill(p.bg).inner_margin(egui::Margin::same(8))).show(ui, |ui| {
            egui::ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| self.folder_tree(ui));
        });
        egui::CentralPanel::no_frame().frame(egui::Frame::new().fill(p.surface).inner_margin(egui::Margin { left: 6, right: 6, top: 2, bottom: 0 })).show(ui, |ui| {
            if self.data().connections.is_empty() {
                self.empty_state(ui);
            } else {
                self.table(ui);
            }
        });
        lock |= self.shortcuts(&ctx);
        // erst jetzt sperren: bis hierher greift die Oberfläche dieses Bilds noch auf den Tresor zu
        if lock {
            self.lock_vault();
        }
    }

    fn empty_state(&mut self, ui: &mut egui::Ui) {
        ui.add_space((ui.available_height() / 2.0 - 90.0).max(8.0));
        ui.vertical_centered(|ui| {
            ui.label(RichText::new("Noch keine Verbindungen").heading());
            ui.label(RichText::new("Lege die erste Verbindung an oder übernimm vorhandene aus mRemoteNG.").color(muted(ui)));
            ui.add_space(10.0);
            if primary_button_wide(ui, "+  Neue RDP-Verbindung", 240.0).clicked() {
                self.new_connection(RDP);
            }
            if ui.add(egui::Button::new("+  Neue SSH-Verbindung").min_size(egui::vec2(240.0, 30.0))).clicked() {
                self.new_connection(SSH);
            }
            if ui.add(egui::Button::new("Aus mRemoteNG importieren …").min_size(egui::vec2(240.0, 30.0))).clicked() {
                self.dialogs.push(Dialog::Import(Box::new(ImportDlg::new())));
            }
        });
    }

    fn new_folder_dialog(&mut self, parent: String) {
        self.dialogs.push(Dialog::Input {
            title: "Neuer Ordner".into(),
            label: if parent.is_empty() { "Name des Ordners (Unterordner mit „/“, z. B. Firma Muster / Domaincontroller):".into() } else { format!("Neuer Unterordner in „{parent}“:") },
            value: String::new(),
            kind: InputKind::NewFolder { parent },
            error: String::new(),
        });
    }

    /// Werkzeugleiste; true = „Sperren“ wurde geklickt
    fn toolbar(&mut self, ui: &mut egui::Ui) -> bool {
        let width = ui.available_width();
        // bei schmalem Fenster (oder großer Schrift) fallen erst seltene Knöpfe weg, dann wandert die Suche in eine zweite Zeile
        let (roomy, medium, search_inline) = (width >= 1100.0, width >= 950.0, width >= 790.0);
        let (any, one) = (!self.selected.is_empty(), self.selected.len() == 1);
        let mut lock = false;
        ui.horizontal(|ui| {
            if primary_button_enabled(ui, any, "▶  Verbinden").aid("btnConnect").on_hover_text("Ausgewählte Verbindung(en) öffnen (Enter oder Doppelklick)").clicked() {
                self.connect_selected(None);
            }
            ui.menu_button("+  Neu", |ui| {
                if ui.add(egui::Button::new("RDP-Verbindung").shortcut_text("Strg+N")).aid("btnNewRdp").clicked() {
                    self.new_connection(RDP);
                    ui.close();
                }
                if ui.add(egui::Button::new("SSH-Verbindung").shortcut_text("Strg+Umschalt+N")).aid("btnNewSsh").clicked() {
                    self.new_connection(SSH);
                    ui.close();
                }
                ui.separator();
                if ui.button("Ordner").aid("btnNewFolder").clicked() {
                    self.new_folder_dialog(self.selected_folder.clone());
                    ui.close();
                }
            })
            .response
            .aid("btnNew");
            if medium {
                if ui.add_enabled(one, egui::Button::new("Bearbeiten")).aid("btnEdit").on_hover_text("F2").clicked() {
                    self.edit_selected();
                }
                if roomy && ui.add_enabled(one, egui::Button::new("Duplizieren")).aid("btnDuplicate").on_hover_text("Strg+D").clicked() {
                    self.duplicate_selected();
                }
                if ui.add_enabled(any, egui::Button::new("Löschen")).aid("btnDelete").on_hover_text("Entf").clicked() {
                    self.delete_selected();
                }
            }
            ui.separator();
            if ui.button("Zugangsdaten").aid("btnCredentials").on_hover_text("Anmeldungen und SSH-Schlüssel verwalten").clicked() {
                let e = CredEditor::new(self.data(), None, false);
                self.dialogs.push(Dialog::Credentials(Box::new(e)));
            }
            if ui.button("Einstellungen").aid("btnDefaults").on_hover_text("Standard-Einstellungen für RDP und SSH").clicked() {
                let e = DefaultsEditor::new(self.data());
                self.dialogs.push(Dialog::Defaults(Box::new(e)));
            }
            ui.menu_button("Mehr  ⏷", |ui| self.more_menu(ui, !medium)).response.aid("btnMore");
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if icon_button(ui, Icon::Lock, "Tresor sperren (Strg+L)").aid("btnLock").clicked() {
                    lock = true;
                }
                let dark = ui.visuals().dark_mode;
                if icon_button(ui, if dark { Icon::Sun } else { Icon::Moon }, if dark { "Helle Darstellung" } else { "Dunkle Darstellung" }).aid("btnTheme").clicked() {
                    self.look.theme = if dark { egui::ThemePreference::Light } else { egui::ThemePreference::Dark };
                    self.look.apply(ui.ctx());
                    self.look.save();
                }
                if search_inline {
                    let w = ui.available_width().clamp(150.0, 320.0);
                    self.search_box(ui, w);
                }
            });
        });
        if !search_inline {
            let w = ui.available_width();
            self.search_box(ui, w);
        }
        lock
    }

    fn search_box(&mut self, ui: &mut egui::Ui, width: f32) {
        let r = search_field(ui, &mut self.search, "Suchen …  (Strg+F)", width).aid("txtSearch");
        if self.focus_search {
            r.request_focus();
            self.focus_search = false;
        }
        if r.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter)) {
            if self.selected.is_empty() {
                if let Some(first) = self.filtered().first() {
                    self.selected.insert(first.id.clone());
                }
            }
            self.connect_selected(None);
        }
        if r.has_focus() && ui.input(|i| i.key_pressed(egui::Key::Escape)) {
            self.search.clear();
        }
    }

    /// Menü „Mehr“; `with_edit`: enthält zusätzlich die Knöpfe, die in der schmalen Werkzeugleiste fehlen
    fn more_menu(&mut self, ui: &mut egui::Ui, with_edit: bool) {
        if with_edit {
            let (any, one) = (!self.selected.is_empty(), self.selected.len() == 1);
            if ui.add_enabled(one, egui::Button::new("Bearbeiten").shortcut_text("F2")).clicked() {
                self.edit_selected();
                ui.close();
            }
            if ui.add_enabled(any, egui::Button::new("Löschen").shortcut_text("Entf")).clicked() {
                self.delete_selected();
                ui.close();
            }
        }
        if ui.add_enabled(self.selected.len() == 1, egui::Button::new("Duplizieren").shortcut_text("Strg+D")).clicked() {
            self.duplicate_selected();
            ui.close();
        }
        ui.separator();
        for c in Cloud::ALL {
            if !self.connected(c) {
                if ui.button(format!("{} verbinden …", c.label())).clicked() {
                    self.dialogs.push(match c {
                        Cloud::Nextcloud => Dialog::NcConnect(Box::new(NcConnect::new(false))),
                        Cloud::OneDrive => Dialog::OdConnect(Box::new(OdConnect::new(false, None))),
                    });
                    ui.close();
                }
                continue;
            }
            let busy = self.sync.iter().any(|s| s.busy);
            let detail = match c {
                Cloud::Nextcloud => self.nc.as_ref().map(|n| format!("{} · {}", n.server, n.remote_path)),
                Cloud::OneDrive => self.od.as_ref().map(|o| o.describe()),
            }
            .unwrap_or_default();
            if ui.add_enabled(!busy, egui::Button::new(format!("Jetzt mit {} abgleichen", c.label()))).on_hover_text(detail).clicked() {
                self.start_sync(c, None);
                ui.close();
            }
            if ui.button(format!("{} trennen …", c.label())).clicked() {
                let what = match c {
                    Cloud::Nextcloud => "Verbindung zur Nextcloud trennen?\n\nDer Tresor bleibt lokal und in der Nextcloud erhalten; das App-Passwort wird auf diesem Rechner gelöscht.",
                    Cloud::OneDrive => "Verbindung zu OneDrive trennen?\n\nDer Tresor bleibt lokal und in OneDrive erhalten; die gespeicherte Anmeldung wird auf diesem Rechner gelöscht.",
                };
                self.dialogs.push(Dialog::Confirm { text: what.into(), action: Action::Disconnect(c) });
                ui.close();
            }
        }
        ui.separator();
        if ui.button("Passwortmanager …").aid("btnPasswordManagers").on_hover_text("Bitwarden und Passbolt einrichten").clicked() {
            let wish = [self.pm_remember_wish.contains(&Provider::Bitwarden), self.pm_remember_wish.contains(&Provider::Passbolt)];
            self.dialogs.push(Dialog::PmSettings(Box::new(PmSettings::new(&self.vault_path, wish))));
            ui.close();
        }
        ui.separator();
        if ui.button("Aus mRemoteNG importieren …").clicked() {
            self.dialogs.push(Dialog::Import(Box::new(ImportDlg::new())));
            ui.close();
        }
        ui.separator();
        if ui.button("Master-Passwort ändern …").clicked() {
            self.dialogs.push(Dialog::ChangePassword { current: String::new(), pw: String::new(), pw2: String::new(), error: String::new() });
            ui.close();
        }
        let mut auto = rmcore::vault::auto_unlock_enabled(&self.vault_path);
        if ui.checkbox(&mut auto, "Automatisch entsperren").changed() {
            if auto {
                self.dialogs.push(Dialog::Confirm { text: "Tresor beim Start automatisch über dein Benutzerkonto entsperren?\n\nWer an diesem Rechner als du angemeldet ist, kommt dann ohne Master-Passwort an die Zugangsdaten.".into(), action: Action::EnableAutoUnlock,
                });
            } else if let Some(v) = &self.vault {
                let _ = v.set_auto_unlock(false);
            }
            ui.close();
        }
        if ui.button("Tresor-Ordner öffnen").clicked() {
            if let Some(dir) = self.vault_path.parent() {
                let _ = if cfg!(windows) { std::process::Command::new("explorer").arg(dir).spawn() } else { std::process::Command::new("xdg-open").arg(dir).spawn() };
            }
            ui.close();
        }
        ui.separator();
        ui.menu_button("Darstellung", |ui| self.look_controls(ui));
        if ui.button("Info").clicked() {
            let text = format!(
                "Remote Manager {} (Rust)\n\nVerwaltet RDP- und SSH-Verbindungen und startet echte Sitzungen ({}).\n\nTresor: {}\nVerschlüsselung: AES-256-CBC + HMAC-SHA256, PBKDF2-HMAC-SHA256 (600.000 Runden) – kompatibel zur Windows-Version (C#).\nAbgleich: Nextcloud (WebDAV) und OneDrive – die Datei liegt dort nur verschlüsselt.",
                env!("CARGO_PKG_VERSION"),
                if cfg!(windows) { "mstsc, OpenSSH im Windows Terminal" } else { "FreeRDP, OpenSSH in Konsole" },
                self.vault_path.display()
            );
            self.message("Info", text);
            ui.close();
        }
    }

    fn status_bar(&mut self, ui: &mut egui::Ui) {
        let p = palette(ui);
        let d = self.data();
        let left = if self.status.is_empty() {
            let rdp = d.connections.iter().filter(|c| c.is_rdp()).count();
            format!("{} Verbindungen ({} RDP, {} SSH)  ·  {} Zugangsdaten", d.connections.len(), rdp, d.connections.len() - rdp, d.credentials.len())
        } else {
            self.status.clone()
        };
        let file = self.vault_path.file_name().map(|f| f.to_string_lossy().to_string()).unwrap_or_default();
        let auto = rmcore::vault::auto_unlock_enabled(&self.vault_path);
        // rechts zuerst: der Text links bekommt den Rest und wird bei Platzmangel gekürzt
        egui::Sides::new().shrink_left().truncate().show(
            ui,
            |ui| {
                ui.label(RichText::new(left).color(p.muted)).aid("lblStatus");
            },
            |ui| {
                ui.label(RichText::new(format!("{}{file}", if auto { "automatisch entsperrt  ·  " } else { "" })).small().color(p.muted))
                    .aid("lblVault")
                    .on_hover_text(format!("Tresor: {}", self.vault_path.display()));
                for c in Cloud::ALL.into_iter().rev() {
                    let s = &self.sync[idx(c)];
                    if !self.connected(c) || s.status.is_empty() {
                        continue;
                    }
                    // Fehlertexte nennen den Dienst meist selbst
                    let full = if s.status.contains(c.label()) { s.status.clone() } else { format!("{}: {}", c.label(), s.status) };
                    let short: String = if full.chars().count() > 72 { full.chars().take(70).collect::<String>() + "…" } else { full.clone() };
                    ui.separator();
                    ui.label(RichText::new(short).small().color(if s.error { p.err } else { p.muted })).aid(if c == Cloud::Nextcloud { "lblSyncNextcloud" } else { "lblSyncOneDrive" }).on_hover_text(full);
                    // Zustand als Punkt: rot = Fehler, blau = läuft, grün = abgeglichen
                    let (dot, _) = ui.allocate_exact_size(egui::vec2(8.0, 8.0), egui::Sense::hover());
                    ui.painter().circle_filled(dot.center(), 3.5, if s.error { p.err } else if s.busy { p.accent_text } else { p.ok });
                }
            },
        );
    }

    fn folder_tree(&mut self, ui: &mut egui::Ui) {
        let data = self.data();
        let folders = data.all_folders();
        let groups: Vec<String> = data.connections.iter().map(|c| normalize_folder(&c.group)).collect();
        let count = |f: &str| groups.iter().filter(|g| in_folder(g, f)).count();
        let total = groups.len();
        let without = groups.iter().filter(|g| g.is_empty()).count();
        // sichtbare Zeilen: (Pfad, Tiefe, hat Unterordner)
        fn collect(path: &str, depth: usize, folders: &[String], collapsed: &BTreeSet<String>, out: &mut Vec<(String, usize, bool)>) {
            let prefix = format!("{path} / ");
            let children: Vec<&String> = folders.iter().filter(|f| f.strip_prefix(&prefix).is_some_and(|rest| !rest.contains(" / "))).collect();
            out.push((path.to_string(), depth, !children.is_empty()));
            if !collapsed.contains(path) {
                for c in children {
                    collect(c, depth + 1, folders, collapsed, out);
                }
            }
        }
        let mut rows = Vec::new();
        for top in folders.iter().filter(|f| !f.contains(" / ")) {
            collect(top, 0, &folders, &self.collapsed, &mut rows);
        }
        let counts: Vec<usize> = rows.iter().map(|(path, _, _)| count(path)).collect();

        let mut action: Option<(&'static str, String)> = None;
        ui.horizontal(|ui| {
            ui.add_space(6.0);
            caption(ui, "Ordner");
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if icon_button(ui, Icon::Plus, "Neuer Ordner").aid("btnTreeNewFolder").clicked() {
                    action = Some(("new", self.selected_folder.clone()));
                }
            });
        });
        ui.spacing_mut().item_spacing.y = 2.0;
        let all = tree_row(ui, 0, None, false, self.selected_folder.is_empty(), "Alle Verbindungen", total);
        set_aid(&all.resp, "treeAll");
        if all.resp.clicked() {
            self.selected_folder.clear();
        }
        all.resp.context_menu(|ui| {
            if ui.button("Neuer Ordner …").clicked() {
                action = Some(("new", String::new()));
                ui.close();
            }
        });
        for ((path, depth, has_children), n) in rows.iter().zip(counts) {
            let name = path.rsplit(" / ").next().unwrap_or(path);
            let open = !self.collapsed.contains(path);
            let row = tree_row(ui, *depth, has_children.then_some(open), true, self.selected_folder == *path, name, n);
            set_aid(&row.resp, &format!("treeFolder:{path}"));
            if row.toggled || (*has_children && row.resp.double_clicked()) {
                if open {
                    self.collapsed.insert(path.clone());
                } else {
                    self.collapsed.remove(path);
                }
            }
            if row.resp.clicked() {
                self.selected_folder = path.clone();
            }
            row.resp.context_menu(|ui| {
                for (label, act) in [("Neuer Unterordner …", "new"), ("Umbenennen / verschieben …", "rename"), ("Löschen", "delete")] {
                    if ui.button(label).clicked() {
                        action = Some((act, path.clone()));
                        ui.close();
                    }
                }
            });
        }
        if without > 0 && !folders.is_empty() {
            ui.add_space(6.0);
            ui.horizontal(|ui| {
                ui.add_space(8.0);
                ui.label(RichText::new(format!("Ohne Ordner: {without}")).small().color(muted(ui)));
            });
        }
        match action {
            Some(("new", parent)) => self.new_folder_dialog(parent),
            Some(("rename", old)) => self.dialogs.push(Dialog::Input {
                title: "Ordner umbenennen / verschieben".into(),
                label: "Neuer vollständiger Pfad (Ebenen mit „/“ trennen):".into(),
                value: old.clone(),
                kind: InputKind::RenameFolder { old },
                error: String::new(),
            }),
            Some(("delete", path)) => {
                let n = count(&path);
                if n > 0 {
                    self.message("Ordner löschen", format!("Der Ordner enthält noch {n} Verbindung(en). Bitte zuerst verschieben oder löschen."));
                } else {
                    self.dialogs.push(Dialog::Confirm { text: format!("Ordner „{path}“ löschen?"), action: Action::DeleteFolder(path) });
                }
            }
            _ => {}
        }
    }

    fn table(&mut self, ui: &mut egui::Ui) {
        let p = palette(ui);
        // In den ersten beiden Bildern stehen Schriftgröße und Fensterbreite noch nicht fest; die Tabelle würde ihre
        // Spaltenbreiten daraus ableiten und behalten.
        if ui.ctx().cumulative_pass_nr() < 2 {
            ui.ctx().request_repaint();
            return;
        }
        let list = self.filtered();
        if list.is_empty() {
            ui.add_space((ui.available_height() / 2.0 - 30.0).max(8.0));
            ui.vertical_centered(|ui| {
                let text = if self.search.trim().is_empty() { "Dieser Ordner ist leer.".to_string() } else { format!("Keine Treffer für „{}“.", self.search.trim()) };
                ui.label(RichText::new(text).color(muted(ui)));
            });
            return;
        }
        let data = self.data().clone();
        let mut clicked: Option<(String, egui::Modifiers)> = None;
        let mut double: Option<String> = None;
        let mut menu_action: Option<(String, &'static str, Option<Credential>)> = None;
        let mut move_to: Option<(String, String)> = None;
        let mut sort_click: Option<usize> = None;

        // Zeilen inkl. Ordner-Überschriften
        let mut rows: Vec<Row> = Vec::new();
        let mut last: Option<&str> = None;
        for c in &list {
            if last != Some(c.group.as_str()) {
                let count = list.iter().filter(|x| x.group == c.group).count();
                rows.push(Row::Group { name: if c.group.is_empty() { "Ohne Ordner".into() } else { c.group.clone() }, count });
                last = Some(c.group.as_str());
            }
            rows.push(Row::Conn(c));
        }

        // Spalten je nach Platz; die letzte füllt den Rest
        let full = ui.max_rect();
        let width = full.width();
        let mut cols = vec![Col::Name, Col::Host, Col::Kind, Col::Cred];
        if width >= 620.0 {
            cols.push(Col::Last);
        }
        if width >= 840.0 {
            cols.push(Col::Notes);
        }
        // Anteile so, dass für die letzte Spalte spürbar Platz bleibt
        let share = if cols.len() == 6 { [0.24, 0.19, 0.19] } else { [0.27, 0.21, 0.22] };
        let initial = |c: Col| match c {
            Col::Name => (width * share[0]).clamp(140.0, 380.0),
            Col::Host => (width * share[1]).clamp(110.0, 320.0),
            Col::Kind => 56.0,
            Col::Cred => (width * share[2]).clamp(120.0, 340.0),
            Col::Last => 120.0,
            Col::Notes => 120.0,
        };

        // Texte in den Zeilen nicht markierbar – sonst fängt der Text Klick und Doppelklick ab (Doppelklick markiert dann ein Wort,
        // statt zu verbinden)
        ui.style_mut().interaction.selectable_labels = false;
        ui.spacing_mut().item_spacing.y = 0.0;
        let small = egui::TextStyle::Small.resolve(ui.style());
        let strong_font = egui::FontId::new(14.0, semibold());
        let mut header_bottom = full.top();
        // Die Tabelle merkt sich ihre Spaltenbreiten. Mit anderer Spaltenzahl oder Schriftgröße beginnt sie neu – sonst
        // stünden die für ein breiteres Fenster berechneten Breiten weiter da und die hinteren Spalten wären abgeschnitten.
        let layout_key = ("verbindungen", cols.len(), (ui.ctx().zoom_factor() * 100.0) as i32);
        let mut table = TableBuilder::new(ui).id_salt(layout_key).striped(false).sense(egui::Sense::click()).resizable(true).cell_layout(egui::Layout::left_to_right(egui::Align::Center));
        for (i, c) in cols.iter().enumerate() {
            let column = if i + 1 == cols.len() { Column::remainder().at_least(60.0) } else { Column::initial(initial(*c)).at_least(if *c == Col::Kind { 52.0 } else { 70.0 }) };
            table = table.column(column.clip(true));
        }
        table
            .header(30.0, |mut header| {
                for c in &cols {
                    let (_, r) = header.col(|ui| {
                        let i = *c as usize;
                        let arrow = if self.sort_col == i { if self.sort_desc { "  ⏷" } else { "  ⏶" } } else { "" };
                        let text = RichText::new(format!("{}{arrow}", c.title())).font(egui::FontId::new(12.5, semibold())).color(p.muted);
                        if ui.add(egui::Label::new(text).truncate().sense(egui::Sense::click())).on_hover_text("Klicken zum Sortieren").clicked() {
                            sort_click = Some(i);
                        }
                    });
                    header_bottom = r.rect.bottom();
                }
            })
            .body(|body| {
                body.rows(ROW_HEIGHT, rows.len(), |mut row| {
                    let index = row.index();
                    match &rows[index] {
                        Row::Group { name, count } => {
                            for i in 0..cols.len() {
                                row.col(|ui| {
                                    if i > 0 {
                                        return;
                                    }
                                    // Band und Text über alle Spalten: mit eigenem Zeichenbereich statt dem der ersten Zelle
                                    let cell = ui.max_rect();
                                    let band = egui::Rect::from_x_y_ranges(full.x_range(), cell.y_range());
                                    let clip = egui::Rect::from_x_y_ranges(full.x_range(), ui.clip_rect().y_range());
                                    let painter = ui.ctx().layer_painter(ui.layer_id()).with_clip_rect(clip);
                                    painter.rect_filled(band.shrink2(egui::vec2(0.0, 2.0)), 6, p.band);
                                    let y = band.center().y;
                                    paint_folder(&painter, egui::Rect::from_center_size(egui::pos2(band.left() + 18.0, y), egui::vec2(16.0, 13.0)), p);
                                    let n = painter.text(egui::pos2(band.right() - 12.0, y), egui::Align2::RIGHT_CENTER, count.to_string(), small.clone(), p.muted);
                                    painter.with_clip_rect(egui::Rect::from_min_max(band.left_top(), egui::pos2(n.left() - 8.0, band.bottom()))).text(
                                        egui::pos2(band.left() + 34.0, y),
                                        egui::Align2::LEFT_CENTER,
                                        name,
                                        strong_font.clone(),
                                        p.text,
                                    );
                                });
                            }
                        }
                        Row::Conn(c) => {
                            row.set_selected(self.selected.contains(&c.id));
                            let cred = data.resolve_credential(c);
                            for col in &cols {
                                row.col(|ui| {
                                    ui.add_space(4.0);
                                    match col {
                                        Col::Name => {
                                            ui.add(egui::Label::new(c.name.as_str()).truncate());
                                        }
                                        Col::Host => {
                                            ui.add(egui::Label::new(c.host_display()).truncate());
                                        }
                                        Col::Kind => {
                                            kind_badge(ui, c.is_rdp());
                                        }
                                        Col::Cred => {
                                            if c.credential_id == CRED_NONE {
                                                ui.add(egui::Label::new(RichText::new("nachfragen").color(p.muted)).truncate());
                                            } else if let Some(x) = cred {
                                                ui.add(egui::Label::new(x.display_name()).truncate());
                                                if c.credential_id == CRED_DEFAULT {
                                                    ui.add(egui::Label::new(RichText::new("Standard").small().color(p.muted)).truncate());
                                                }
                                            } else {
                                                ui.add(egui::Label::new(RichText::new("keine").color(p.muted)).truncate());
                                            }
                                        }
                                        Col::Last => {
                                            let (short, long) = last_used(c);
                                            let r = ui.add(egui::Label::new(RichText::new(short).color(p.muted)).truncate());
                                            if !long.is_empty() {
                                                r.on_hover_text(long);
                                            }
                                        }
                                        Col::Notes => {
                                            ui.add(egui::Label::new(RichText::new(c.notes.replace('\n', " ")).color(p.muted)).truncate());
                                        }
                                    }
                                });
                            }
                            let resp = row.response();
                            let selected = self.selected.contains(&c.id);
                            resp.widget_info(|| {
                                let login = if c.credential_id == CRED_NONE { "nachfragen".to_string() } else { cred.map(|x| x.display_name()).unwrap_or_else(|| "keine".into()) };
                                let folder = if c.group.is_empty() { "–" } else { c.group.as_str() };
                                let text = format!("Name: {}; Ordner: {folder}; Host: {}; Typ: {}; Anmeldung: {login}", c.name, c.host_display(), c.kind);
                                egui::WidgetInfo::labeled(egui::Role::Button, true, text)
                            });
                            set_item(&resp, selected);
                            set_aid(&resp, &format!("connItem:{}", c.id));
                            if resp.double_clicked() {
                                double = Some(c.id.clone());
                            } else if resp.clicked() {
                                clicked = Some((c.id.clone(), resp.ctx.input(|i| i.modifiers)));
                            }
                            if resp.secondary_clicked() && !self.selected.contains(&c.id) {
                                clicked = Some((c.id.clone(), egui::Modifiers::NONE));
                            }
                            resp.context_menu(|ui| {
                                if ui.add(egui::Button::new("▶  Verbinden").shortcut_text("Enter")).clicked() {
                                    menu_action = Some((c.id.clone(), "connect", None));
                                    ui.close();
                                }
                                ui.menu_button("Verbinden mit", |ui| {
                                    let mut creds: Vec<&Credential> = data.credentials.iter().collect();
                                    creds.sort_by_key(|x| x.display_name().to_lowercase());
                                    for cr in creds {
                                        if ui.button(cr.display_name()).clicked() {
                                            menu_action = Some((c.id.clone(), "connect-as", Some(cr.clone())));
                                            ui.close();
                                        }
                                    }
                                    ui.separator();
                                    if ui.button("Ohne gespeicherte Zugangsdaten").clicked() {
                                        menu_action = Some((c.id.clone(), "connect-as", Some(Credential::default())));
                                        ui.close();
                                    }
                                });
                                ui.separator();
                                for (label, key, act) in [("Bearbeiten …", "F2", "edit"), ("Duplizieren", "Strg+D", "dup"), ("Löschen", "Entf", "delete")] {
                                    if ui.add(egui::Button::new(label).shortcut_text(key)).clicked() {
                                        menu_action = Some((c.id.clone(), act, None));
                                        ui.close();
                                    }
                                }
                                ui.separator();
                                ui.menu_button("Kopieren", |ui| {
                                    for (label, act) in [("Host", "copy-host"), ("Benutzername", "copy-user"), ("Kennwort (30 s, nicht im Verlauf)", "copy-pw")] {
                                        if ui.button(label).clicked() {
                                            menu_action = Some((c.id.clone(), act, None));
                                            ui.close();
                                        }
                                    }
                                });
                                ui.menu_button("Verschieben nach", |ui| {
                                    if ui.button("(oberste Ebene)").clicked() {
                                        move_to = Some((c.id.clone(), String::new()));
                                        ui.close();
                                    }
                                    for f in data.all_folders() {
                                        if ui.button(&f).clicked() {
                                            move_to = Some((c.id.clone(), f.clone()));
                                            ui.close();
                                        }
                                    }
                                });
                                if c.is_rdp() && ui.button("Als .rdp-Datei speichern …").clicked() {
                                    menu_action = Some((c.id.clone(), "export", None));
                                    ui.close();
                                }
                            });
                        }
                    }
                });
            });
        ui.painter().hline(full.x_range(), header_bottom, egui::Stroke::new(1.0, p.border));

        if let Some(col) = sort_click {
            if self.sort_col == col {
                self.sort_desc = !self.sort_desc;
            } else {
                self.sort_col = col;
                self.sort_desc = false;
            }
        }
        if let Some((id, mods)) = clicked {
            self.click(&list, &id, mods);
        }
        if let Some(id) = double {
            self.selected.clear();
            self.selected.insert(id);
            self.connect_selected(None);
        }
        if let Some((id, target)) = move_to {
            self.move_selected(&id, &target);
        }
        if let Some((id, act, cred)) = menu_action {
            self.menu(&id, act, cred);
        }
    }

    fn click(&mut self, list: &[Connection], id: &str, mods: egui::Modifiers) {
        if mods.command {
            if !self.selected.remove(id) {
                self.selected.insert(id.to_string());
            }
            self.anchor = Some(id.to_string());
        } else if mods.shift && self.anchor.is_some() {
            let a = list.iter().position(|c| Some(&c.id) == self.anchor.as_ref());
            let b = list.iter().position(|c| c.id == id);
            if let (Some(a), Some(b)) = (a, b) {
                self.selected.clear();
                for c in &list[a.min(b)..=a.max(b)] {
                    self.selected.insert(c.id.clone());
                }
            }
        } else {
            self.selected.clear();
            self.selected.insert(id.to_string());
            self.anchor = Some(id.to_string());
        }
    }

    fn menu(&mut self, id: &str, act: &str, cred: Option<Credential>) {
        if !self.selected.contains(id) {
            self.selected.clear();
            self.selected.insert(id.to_string());
        }
        let data = self.data();
        let Some(c) = data.connections.iter().find(|c| c.id == id).cloned() else { return };
        match act {
            "connect" => self.connect_selected(None),
            "connect-as" => self.connect_selected(Some(cred.unwrap_or_default())),
            "edit" => self.edit_selected(),
            "dup" => self.duplicate_selected(),
            "delete" => self.delete_selected(),
            "copy-host" => self.copy_plain(&c.host),
            "copy-user" => {
                let u = data.resolve_credential(&c).map(|x| if c.is_rdp() { x.rdp_user() } else { x.user_name.clone() }).unwrap_or_default();
                self.copy_plain(&u);
            }
            "copy-pw" => {
                let cred = data.resolve_credential(&c).cloned();
                if let Some(x) = cred.filter(|x| x.is_external()) {
                    match Provider::from_source(&x.source) {
                        Some(p) => self.pm_request(p, PmOp::Copy { cred: x }),
                        None => self.message("Kennwort kopieren", unknown_source(&x)),
                    }
                    return;
                }
                let pw = data.resolve_credential(&c).map(|x| x.password.clone()).unwrap_or_default();
                if pw.is_empty() {
                    self.message("Kennwort kopieren", "Für diese Verbindung ist kein Kennwort hinterlegt.");
                } else {
                    self.copy_secret(&pw);
                }
            }
            "export" => {
                let cred = data.resolve_credential(&c).cloned();
                let lines = rmcore::rdp::build_lines(&c, cred.as_ref(), &Resolved::new(data, &c));
                if let Some(p) = rfd::FileDialog::new().set_title("Als .rdp-Datei speichern").set_file_name(format!("{}.rdp", c.name)).add_filter("Remotedesktop", &["rdp"]).save_file() {
                    match std::fs::write(&p, rmcore::rdp::to_bytes(&lines)) {
                        Ok(()) => self.status = format!("Gespeichert (ohne Kennwort): {}", p.display()),
                        Err(e) => self.message("Speichern fehlgeschlagen", e.to_string()),
                    }
                }
            }
            _ => {}
        }
    }

    /// Ausgewählte Verbindungen (bzw. die angeklickte) in einen Ordner verschieben
    fn move_selected(&mut self, clicked: &str, target: &str) {
        if !self.selected.contains(clicked) {
            self.selected.clear();
            self.selected.insert(clicked.to_string());
        }
        let target = normalize_folder(target);
        let ids: Vec<String> = self.selected.iter().cloned().collect();
        for k in self.vault.as_mut().unwrap().data.connections.iter_mut().filter(|k| ids.contains(&k.id)) {
            k.group = target.clone();
            k.modified = now_after(&k.modified);
        }
        self.save();
    }

    fn copy_plain(&mut self, text: &str) {
        if let Some(cb) = self.clipboard() {
            let _ = cb.set_text(text.to_string());
        }
    }

    fn clipboard(&mut self) -> Option<&mut arboard::Clipboard> {
        if self.clipboard.is_none() {
            self.clipboard = arboard::Clipboard::new().ok();
        }
        self.clipboard.as_mut()
    }

    /// Kennwort in die Zwischenablage: vom Verlauf/Klipper ausgenommen, nach 30 s wieder gelöscht
    fn copy_secret(&mut self, pw: &str) {
        let pw = pw.to_string();
        if let Some(cb) = self.clipboard() {
            #[cfg(windows)]
            let r = {
                use arboard::SetExtWindows;
                cb.set().exclude_from_cloud().exclude_from_history().text(pw.clone())
            };
            #[cfg(target_os = "linux")]
            let r = {
                use arboard::SetExtLinux;
                cb.set().exclude_from_history().text(pw.clone())
            };
            #[cfg(not(any(windows, target_os = "linux")))]
            let r = cb.set_text(pw.clone());
            if r.is_ok() {
                self.clear_clipboard_at = Some((Instant::now() + Duration::from_secs(30), pw));
                self.status = "Kennwort kopiert – wird in 30 Sekunden aus der Zwischenablage entfernt.".into();
            }
        }
    }

    // ---------------- Aktionen ----------------

    fn new_connection(&mut self, kind: &str) {
        let mut c = Connection::new(kind);
        c.group = self.selected_folder.clone();
        self.dialogs.push(Dialog::Connection(Box::new(ConnEditor::new(c, true))));
    }

    fn single_selected(&self) -> Option<Connection> {
        if self.selected.len() != 1 {
            return None;
        }
        let id = self.selected.iter().next()?;
        self.vault.as_ref()?.data.connections.iter().find(|c| &c.id == id).cloned()
    }

    fn edit_selected(&mut self) {
        if let Some(c) = self.single_selected() {
            self.dialogs.push(Dialog::Connection(Box::new(ConnEditor::new(c, false))));
        }
    }

    fn duplicate_selected(&mut self) {
        if let Some(mut c) = self.single_selected() {
            c.id = new_id();
            c.name = format!("{} (Kopie)", c.name);
            c.last_used = NEVER.into();
            c.modified = now_utc();
            self.dialogs.push(Dialog::Connection(Box::new(ConnEditor::new(c, true))));
        }
    }

    fn delete_selected(&mut self) {
        let ids: Vec<String> = self.selected.iter().cloned().collect();
        if ids.is_empty() {
            return;
        }
        let data = self.data();
        let what = if ids.len() == 1 {
            data.connections.iter().find(|c| c.id == ids[0]).map(|c| format!("„{}“", c.name)).unwrap_or_default()
        } else {
            format!("{} Verbindungen", ids.len())
        };
        self.dialogs.push(Dialog::Confirm { text: format!("{what} löschen?\n\nZugangsdaten bleiben erhalten."), action: Action::DeleteConnections(ids) });
    }

    /// override: Some(Credential::default()) = ohne Zugangsdaten
    fn connect_selected(&mut self, override_cred: Option<Credential>) {
        let ids: Vec<String> = self.selected.iter().cloned().collect();
        for id in ids {
            self.pending_connect.push((id, override_cred.clone()));
        }
        self.process_pending(None);
    }

    /// Startet wartende Verbindungen; fragt unter Windows nach, wenn mstsc eine eigene Anmeldung für den Host hat
    fn process_pending(&mut self, decision: Option<bool>) {
        let mut decision = decision;
        let mut started = false;
        while let Some((id, over)) = self.pending_connect.first().cloned() {
            let Some(v) = self.vault.as_mut() else { return };
            let Some(c) = v.data.connections.iter().find(|c| c.id == id).cloned() else {
                self.pending_connect.remove(0);
                continue;
            };
            let cred = match &over {
                Some(o) if o.id.is_empty() => None,
                Some(o) => Some(o.clone()),
                None => v.data.resolve_credential(&c).cloned(),
            };
            // RDP mit Restricted Admin / Remote Credential Guard übergibt kein Kennwort – dann auch keins holen
            let logon_normal = !c.is_rdp() || Resolved::new(&v.data, &c).get("logon") == "normal";
            #[cfg(windows)]
            {
                let passes = c.is_rdp() && logon_normal && cred.as_ref().is_some_and(|x| x.passes_password());
                let target = format!("TERMSRV/{}", c.host.trim());
                if passes {
                    if let Some(existing) = rmcore::platform::cred_read(&target, rmcore::platform::TYPE_DOMAIN_PASSWORD) {
                        match decision.take() {
                            None => {
                                self.dialogs.push(Dialog::WinCredConflict { host: c.host.clone(), user: existing.user });
                                break;
                            }
                            Some(true) => {
                                rmcore::platform::cred_delete(&target, rmcore::platform::TYPE_DOMAIN_PASSWORD);
                            }
                            Some(false) => {}
                        }
                    }
                }
            }
            decision = None;
            self.pending_connect.remove(0);
            // Kennwort aus einem Passwortmanager: erst im Hintergrund holen (ggf. nach dem Entsperren), dann starten
            if let Some(cr) = cred.as_ref().filter(|x| x.is_external() && logon_normal) {
                match Provider::from_source(&cr.source) {
                    Some(p) => self.pm_request(p, PmOp::Connect { conn: c, cred: cr.clone() }),
                    None => self.message("Start fehlgeschlagen", unknown_source(cr)),
                }
                continue;
            }
            self.start_now(c, cred);
            started = true;
        }
        let _ = decision;
        // „Zuletzt verbunden“ festhalten – auch wenn danach noch eine Rückfrage offen ist
        if started {
            self.save();
        }
    }

    /// Verbindung jetzt starten und „Zuletzt verbunden“ setzen (speichern muss der Aufrufer)
    fn start_now(&mut self, c: Connection, cred: Option<Credential>) {
        let Some(v) = self.vault.as_mut() else { return };
        if let Some(stored) = v.data.connections.iter_mut().find(|x| x.id == c.id) {
            stored.touch();
        }
        let opts = Resolved::new(&v.data, &c);
        self.status = format!("Starte {} „{}“ …", c.kind, c.name);
        self.launcher.start(Job { conn: c, cred, opts, cleanup: v.data.credential_cleanup.clone(), launch_mode: v.data.rdp_launch_mode.clone() });
    }

    // ---------------- Passwortmanager (docs/PASSWORTMANAGER.md) ----------------

    /// Etwas aus dem Passwortmanager brauchen: mit vorhandener Sitzung bzw. gemerktem Geheimnis sofort im Hintergrund,
    /// sonst erst der Entsperren-Dialog
    fn pm_request(&mut self, p: Provider, op: PmOp) {
        // es wird gerade entsperrt: mitnehmen, sobald das durch ist
        if self.pm_unlocking.contains(&p) {
            self.pm_waiting.entry(p).or_default().push(op);
            return;
        }
        let cfg = pm::Config::load(&self.vault_path, p);
        let ask_code = p == Provider::Passbolt && cfg.mfa == Mfa::Ask;
        if !ask_code {
            if let Some(a) = self.pm_access.get(&p).cloned() {
                self.pm_spawn(self.pm_job(p, cfg, Some(a), Zeroizing::new(String::new()), false, vec![op], None));
                return;
            }
            if let Some(secret) = pm::remembered(&self.vault_path, p) {
                self.pm_spawn(self.pm_job(p, cfg, None, secret, true, vec![op], None));
                return;
            }
        }
        self.pm_open_unlock(p, vec![op], String::new());
    }

    fn pm_job(&self, p: Provider, cfg: pm::Config, access: Option<pm::Access>, password: Zeroizing<String>, from_remembered: bool, ops: Vec<PmOp>, ticket: Option<u64>) -> PmJob {
        PmJob {
            generation: self.pm_gen,
            ticket,
            provider: p,
            vault: self.vault_path.clone(),
            cfg,
            access,
            password,
            code: Zeroizing::new(String::new()),
            remember: false,
            from_remembered,
            epoch: self.pm_epoch.get(&p).copied().unwrap_or(0),
            ops,
        }
    }

    fn pm_spawn(&mut self, job: PmJob) {
        if job.access.is_none() {
            self.pm_unlocking.insert(job.provider);
        }
        let (tx, notify) = (self.pm_tx.clone(), self.notify.clone());
        if job.ticket.is_none() {
            self.status = format!("Hole Daten aus {} …", job.provider.label());
        }
        std::thread::spawn(move || {
            let done = run_job(job);
            let _ = tx.send(PmMsg::Done(done));
            notify();
        });
    }

    fn pm_open_unlock(&mut self, p: Provider, ops: Vec<PmOp>, error: String) {
        // schon ein Dialog für denselben Passwortmanager offen: Auftrag anhängen
        if let Some(Dialog::PmUnlock(u)) = self.dialogs.last_mut() {
            if u.provider == p && !u.busy {
                u.ops.extend(ops);
                if !error.is_empty() {
                    u.error = error;
                }
                return;
            }
        }
        let cfg = pm::Config::load(&self.vault_path, p);
        let need_password = !self.pm_access.contains_key(&p) && pm::remembered(&self.vault_path, p).is_none();
        self.pm_ticket += 1;
        self.dialogs.push(Dialog::PmUnlock(Box::new(PmUnlock {
            provider: p,
            ops,
            need_password,
            need_code: p == Provider::Passbolt && cfg.mfa == Mfa::Ask,
            password: Zeroizing::new(String::new()),
            code: Zeroizing::new(String::new()),
            remember: self.pm_remember_wish.contains(&p),
            error,
            busy: false,
            ticket: self.pm_ticket,
        })));
    }

    /// „Entsperren“ im Dialog: Auftrag mit den Eingaben starten, der Dialog wartet (busy)
    fn pm_submit_unlock(&mut self) {
        let Some(Dialog::PmUnlock(u)) = self.dialogs.last_mut() else { return };
        let p = u.provider;
        if u.need_password && u.password.is_empty() {
            u.error = format!("Bitte {} eingeben.", if p == Provider::Bitwarden { "das Master-Passwort" } else { "die Passphrase" });
            return;
        }
        if u.need_code && u.code.trim().is_empty() {
            u.error = "Bitte den Bestätigungscode eingeben.".into();
            return;
        }
        u.busy = true;
        u.error.clear();
        let (ops, ticket, code, remember, need_password, typed) = (u.ops.clone(), u.ticket, u.code.clone(), u.need_password && u.remember, u.need_password, u.password.clone());
        let cfg = pm::Config::load(&self.vault_path, p);
        let (access, password, from_remembered) = if need_password {
            (None, typed, false)
        } else if let Some(a) = self.pm_access.get(&p) {
            (Some(a.clone()), Zeroizing::new(String::new()), false)
        } else if let Some(r) = pm::remembered(&self.vault_path, p) {
            (None, r, true)
        } else {
            (None, typed, false)
        };
        let mut job = self.pm_job(p, cfg, access, password, from_remembered, ops, Some(ticket));
        job.code = code;
        job.remember = remember;
        self.pm_spawn(job);
    }

    fn pm_settings_dialog(&mut self) -> Option<&mut PmSettings> {
        self.dialogs.iter_mut().rev().find_map(|d| if let Dialog::PmSettings(s) = d { Some(s.as_mut()) } else { None })
    }

    fn pm_picker_dialog(&mut self, p: Provider) -> Option<&mut PmPicker> {
        self.dialogs.iter_mut().rev().find_map(|d| match d {
            Dialog::PmPicker(x) if x.provider == p => Some(x.as_mut()),
            _ => None,
        })
    }

    /// Wartende Dialoge wieder freigeben (Entsperren abgebrochen)
    fn pm_unbusy(&mut self) {
        for d in self.dialogs.iter_mut() {
            match d {
                Dialog::PmPicker(x) => x.busy = false,
                Dialog::PmSettings(x) => x.busy = false,
                _ => {}
            }
        }
    }

    /// Sitzungen verwerfen (Sperren, geänderte Einstellungen); Bitwarden zusätzlich `bw lock` im Hintergrund
    fn pm_drop(&mut self, p: Provider) {
        *self.pm_epoch.entry(p).or_default() += 1;
        if let Some(a) = self.pm_access.remove(&p) {
            if p == Provider::Bitwarden {
                std::thread::spawn(move || pm::bw_lock(&a.tool, &a.secret));
            }
        }
    }

    fn pm_forget_all(&mut self) {
        self.pm_gen += 1;
        self.pm_unlocking.clear();
        self.pm_waiting.clear();
        for p in Provider::ALL {
            self.pm_drop(p);
        }
    }

    /// Eine verworfene, von einem Auftrag neu geöffnete Bitwarden-Sitzung beenden
    fn pm_discard(p: Provider, opened: bool, access: Option<pm::Access>) {
        if let (Provider::Bitwarden, true, Some(a)) = (p, opened, access) {
            std::thread::spawn(move || pm::bw_lock(&a.tool, &a.secret));
        }
    }

    fn on_pm(&mut self, m: PmMsg) {
        match m {
            PmMsg::Done(d) => self.on_pm_done(d),
            PmMsg::BwStatus(r) => {
                let unlocked = self.pm_access.contains_key(&Provider::Bitwarden);
                if let Some(d) = self.pm_settings_dialog() {
                    d.busy = false;
                    d.bw_status = match r {
                        Ok(st) if st.status != "unauthenticated" && unlocked => format!("{} · in dieser Sitzung entsperrt", st.describe()),
                        Ok(st) => st.describe(),
                        Err(e) => e.message(Provider::Bitwarden),
                    };
                }
            }
            PmMsg::BwLogin(r) => {
                if let Some(d) = self.pm_settings_dialog() {
                    d.busy = false;
                    d.bw_status = match r {
                        Ok(s) | Err(s) => s,
                    };
                }
            }
        }
    }

    fn on_pm_done(&mut self, done: PmDone) {
        let p = done.provider;
        if done.generation != self.pm_gen || self.vault.is_none() {
            Self::pm_discard(p, done.opened, done.access);
            return;
        }
        if done.opened {
            self.pm_unlocking.remove(&p);
        }
        let dialog = done.ticket.and_then(|t| self.dialogs.iter().rposition(|d| matches!(d, Dialog::PmUnlock(u) if u.ticket == t)));
        let cancelled = done.ticket.is_some() && dialog.is_none();
        // Zugang nur ablegen bzw. verwerfen, wenn die Einstellungen seit dem Start gleich geblieben sind
        if done.epoch == self.pm_epoch.get(&p).copied().unwrap_or(0) {
            match done.access {
                Some(a) => {
                    self.pm_access.insert(p, a);
                }
                None => {
                    self.pm_access.remove(&p);
                }
            }
        } else {
            Self::pm_discard(p, done.opened, done.access);
        }
        if let Some(secret) = &done.remember {
            match pm::remember(&self.vault_path, p, secret) {
                Ok(()) => {
                    self.pm_remember_wish.remove(&p);
                }
                Err(e) => self.status = format!("{}: {} nicht gemerkt ({e}).", p.label(), p.secret_name()),
            }
        }
        if self.status.starts_with("Hole Daten aus") {
            self.status.clear();
        }
        let mut retry: Vec<PmOp> = Vec::new();
        let mut retry_error = String::new();
        let mut locked = false;
        for (op, r) in done.results {
            match r {
                Err(e) if e.needs_input() => {
                    // ein gemerktes Passwort, das nicht mehr passt, vergessen – sonst käme jedes Mal erst ein Fehlversuch
                    if done.from_remembered && matches!(e, PmError::Unlock(_)) {
                        pm::forget(&self.vault_path, p);
                    }
                    locked |= e == PmError::Locked;
                    retry_error = e.message(p);
                    retry.push(op);
                }
                _ if cancelled => {}
                Ok(v) => self.pm_apply(p, op, v),
                Err(e) => self.pm_fail(p, op, e),
            }
        }
        // Wünsche, die auf dieses Entsperren gewartet haben
        let waiting = if done.opened { self.pm_waiting.remove(&p).unwrap_or_default() } else { Vec::new() };
        if !waiting.is_empty() {
            match self.pm_access.get(&p).cloned() {
                Some(a) if !a.needs_code() => {
                    let cfg = pm::Config::load(&self.vault_path, p);
                    self.pm_spawn(self.pm_job(p, cfg, Some(a), Zeroizing::new(String::new()), false, waiting, None));
                }
                _ => retry.extend(waiting),
            }
        }
        // Entsperren abgebrochen: auch, was darauf gewartet hat, entfällt
        if cancelled {
            self.pm_unbusy();
            return;
        }
        match dialog {
            Some(i) if retry.is_empty() => {
                self.dialogs.remove(i);
            }
            Some(i) => {
                let need_password = !self.pm_access.contains_key(&p) && pm::remembered(&self.vault_path, p).is_none();
                if let Dialog::PmUnlock(u) = &mut self.dialogs[i] {
                    u.ops = retry;
                    u.busy = false;
                    u.error = retry_error;
                    u.need_password = need_password;
                    u.password.zeroize();
                    u.code.zeroize();
                }
            }
            // abgelaufene Sitzung, aber ein gemerktes Passwort: einfach neu entsperren
            None if locked && !done.from_remembered && pm::remembered(&self.vault_path, p).is_some() && !retry.is_empty() => {
                let cfg = pm::Config::load(&self.vault_path, p);
                let secret = pm::remembered(&self.vault_path, p).unwrap_or_default();
                self.pm_spawn(self.pm_job(p, cfg, None, secret, true, retry, None));
            }
            None if !retry.is_empty() => self.pm_open_unlock(p, retry, retry_error),
            None => {}
        }
    }

    fn pm_apply(&mut self, p: Provider, op: PmOp, v: PmValue) {
        match (op, v) {
            (PmOp::Connect { conn, mut cred }, PmValue::Fetched(f)) => {
                f.apply(&mut cred);
                self.start_now(conn, Some(cred));
                self.save();
            }
            (PmOp::Copy { .. }, PmValue::Fetched(f)) => {
                if f.password.is_empty() {
                    self.message("Kennwort kopieren", format!("Der Eintrag in {} hat kein Kennwort.", p.label()));
                } else {
                    self.copy_secret(&f.password);
                }
            }
            (PmOp::List { sync, cred }, PmValue::Entries(list)) => {
                if let Some(d) = self.pm_picker_dialog(p) {
                    d.entries = list;
                    d.busy = false;
                    d.error.clear();
                } else if !sync && self.dialogs.iter().any(|d| matches!(d, Dialog::Credentials(_))) {
                    // nur öffnen, solange die Zugangsdaten noch offen sind; „Aktualisieren“ eines inzwischen geschlossenen
                    // Auswahlfensters öffnet es nicht wieder
                    self.dialogs.push(Dialog::PmPicker(Box::new(PmPicker::new(p, cred, list))));
                }
            }
            (PmOp::Test, PmValue::Entries(list)) => {
                let text = format!("Verbindung in Ordnung – {} Einträge.", list.len());
                match self.pm_settings_dialog() {
                    Some(d) => {
                        d.busy = false;
                        d.pb_status = text;
                    }
                    None => self.message(p.label(), text),
                }
            }
            _ => {}
        }
    }

    fn pm_fail(&mut self, p: Provider, op: PmOp, e: PmError) {
        let msg = e.message(p);
        match op {
            PmOp::Connect { conn, .. } => self.message("Start fehlgeschlagen", format!("{}-Verbindung „{}“ konnte nicht gestartet werden:\n\n{msg}", conn.kind, conn.name)),
            PmOp::Copy { .. } => self.message("Kennwort kopieren", msg),
            PmOp::List { .. } => match self.pm_picker_dialog(p) {
                Some(d) => {
                    d.busy = false;
                    d.error = msg;
                }
                None => self.message("Eintrag wählen", msg),
            },
            PmOp::Test => match self.pm_settings_dialog() {
                Some(d) => {
                    d.busy = false;
                    d.pb_status = msg;
                }
                None => self.message(p.label(), msg),
            },
        }
    }

    /// Einstellungen der Passwortmanager übernehmen; danach ggf. Status prüfen, anmelden oder testen
    fn pm_save(&mut self, s: PmSettings, next: PmNext) {
        let vault = self.vault_path.clone();
        let mut problems: Vec<String> = Vec::new();
        for (p, cfg) in [(Provider::Bitwarden, &s.bw), (Provider::Passbolt, &s.pb)] {
            if &pm::Config::load(&vault, p) != cfg {
                if let Err(e) = cfg.save(&vault, p) {
                    problems.push(e);
                }
                // geänderte Einstellungen gelten ab dem nächsten Zugriff
                self.pm_drop(p);
            }
        }
        if let Some(k) = &s.pb_key_new {
            match pm::store_passbolt_key(&vault, k) {
                Ok(()) => self.pm_drop(Provider::Passbolt),
                Err(e) => problems.push(e),
            }
        } else if s.pb_key_remove {
            pm::clear_passbolt_key(&vault);
            self.pm_drop(Provider::Passbolt);
        }
        if s.pb.mfa == Mfa::Secret {
            if !s.pb_totp.trim().is_empty() {
                match pm::store_totp_secret(&vault, &s.pb_totp) {
                    Ok(()) => self.pm_drop(Provider::Passbolt),
                    Err(e) => problems.push(e),
                }
            }
        } else if s.pb_totp_stored {
            pm::clear_totp_secret(&vault);
        }
        for (p, want, had) in [(Provider::Bitwarden, s.bw_remember, s.bw_remembered), (Provider::Passbolt, s.pb_remember, s.pb_remembered)] {
            if !want {
                if had {
                    pm::forget(&vault, p);
                }
                self.pm_remember_wish.remove(&p);
            } else if !had {
                self.pm_remember_wish.insert(p);
            }
        }
        let (tx, notify, bw) = (self.pm_tx.clone(), self.notify.clone(), s.bw.clone());
        let Some(d) = self.pm_settings_dialog() else { return };
        if !problems.is_empty() {
            d.error = problems.join("\n");
            return;
        }
        d.after_save(&vault);
        match next {
            PmNext::Close => {
                self.dialogs.pop();
                self.status = "Einstellungen der Passwortmanager gespeichert.".into();
            }
            PmNext::BwStatus => {
                d.busy = true;
                d.bw_status = "Wird geprüft …".into();
                std::thread::spawn(move || {
                    let r = pm::Tool::find(Provider::Bitwarden, &bw).and_then(|t| pm::bw_status(&t));
                    let _ = tx.send(PmMsg::BwStatus(r));
                    notify();
                });
            }
            PmNext::BwLogin => {
                d.busy = true;
                d.bw_status = "Anmeldung wird vorbereitet …".into();
                std::thread::spawn(move || {
                    let p = Provider::Bitwarden;
                    let r = pm::Tool::find(p, &bw).map_err(|e| e.message(p)).and_then(|tool| {
                        let st = pm::bw_prepare_login(&tool, &bw.server).map_err(|e| e.message(p))?;
                        if st.status != "unauthenticated" {
                            return Ok(format!("{} – schon angemeldet (abmelden im Terminal mit „bw logout“).", st.describe()));
                        }
                        pm::open_login_console(&tool)?;
                        Ok("Konsolenfenster geöffnet – dort anmelden, danach „Status prüfen“.".to_string())
                    });
                    let _ = tx.send(PmMsg::BwLogin(r));
                    notify();
                });
            }
            PmNext::PbTest => {
                d.busy = true;
                d.pb_status = "Wird getestet …".into();
                self.pm_request(Provider::Passbolt, PmOp::Test);
            }
        }
    }

    fn clear_pending_clipboard(&mut self) {
        if let Some((_, pw)) = self.clear_clipboard_at.take() {
            if let Some(cb) = self.clipboard() {
                if cb.get_text().ok().as_deref() == Some(pw.as_str()) {
                    let _ = cb.clear();
                }
            }
        }
    }

    fn lock_vault(&mut self) {
        self.pm_forget_all();
        self.clear_pending_clipboard();
        self.save();
        for c in Cloud::ALL {
            self.reset_sync(c);
        }
        self.vault = None;
        self.dialogs.clear();
        self.selected.clear();
        self.pending_connect.clear();
        self.status.clear();
        self.lock = LockScreen { mode: LockMode::Unlock, pw: String::new(), pw2: String::new(), remember: rmcore::vault::auto_unlock_enabled(&self.vault_path), error: String::new() };
    }

    /// Tastenkürzel; true = sperren (Strg+L)
    fn shortcuts(&mut self, ctx: &egui::Context) -> bool {
        if !self.dialogs.is_empty() {
            return false;
        }
        let typing = ctx.memory(|m| m.focused().is_some());
        let (enter, del, f2, find, new_rdp, new_ssh, dup, lock) = ctx.input(|i| {
            let cmd = i.modifiers.command;
            (
                i.key_pressed(egui::Key::Enter),
                i.key_pressed(egui::Key::Delete),
                i.key_pressed(egui::Key::F2),
                cmd && i.key_pressed(egui::Key::F),
                cmd && !i.modifiers.shift && i.key_pressed(egui::Key::N),
                cmd && i.modifiers.shift && i.key_pressed(egui::Key::N),
                cmd && i.key_pressed(egui::Key::D),
                cmd && i.key_pressed(egui::Key::L),
            )
        });
        if lock {
            return true;
        }
        if find {
            self.focus_search = true;
        }
        if new_rdp {
            self.new_connection(RDP);
        }
        if new_ssh {
            self.new_connection(SSH);
        }
        if typing {
            return false;
        }
        if enter {
            self.connect_selected(None);
        }
        if del {
            self.delete_selected();
        }
        if f2 {
            self.edit_selected();
        }
        if dup {
            self.duplicate_selected();
        }
        false
    }

    // ---------------- Dialog-Ergebnisse ----------------

    fn handle(&mut self, out: Outcome) {
        match out {
            Outcome::Keep => {}
            Outcome::Close => {
                let closed = self.dialogs.pop();
                self.pending_connect.clear();
                if matches!(closed, Some(Dialog::PmUnlock(_))) {
                    self.pm_unbusy();
                }
            }
            Outcome::PmSave(settings, next) => self.pm_save(*settings, next),
            Outcome::PmUnlockSubmit => self.pm_submit_unlock(),
            Outcome::PmPick(p, cred) => self.pm_request(p, PmOp::List { sync: false, cred }),
            Outcome::PmRefresh(p, cred) => {
                if let Some(d) = self.pm_picker_dialog(p) {
                    d.busy = true;
                    d.error.clear();
                }
                self.pm_request(p, PmOp::List { sync: true, cred });
            }
            Outcome::PmPicked(p, cred, entry) => {
                self.dialogs.pop();
                let editor = self.dialogs.iter_mut().rev().find_map(|d| if let Dialog::Credentials(e) = d { Some(e) } else { None });
                match editor {
                    Some(e) => e.link(&cred, p, &entry),
                    None => self.status = "Die Zugangsdaten wurden inzwischen geschlossen – nichts verknüpft.".into(),
                }
            }
            Outcome::SaveConnection { mut conn, original, is_new, connect } => {
                self.dialogs.pop();
                let v = self.vault.as_mut().unwrap();
                let mut changed = true;
                match v.data.connections.iter_mut().find(|c| c.id == conn.id) {
                    Some(existing) if !is_new => {
                        // Nur die Felder übernehmen, die der Benutzer im Dialog geändert hat. Während er offen war, kann
                        // die Verbindung von außen geändert worden sein (Abgleich, Kommandozeile) – das bleibt erhalten.
                        macro_rules! take {
                            ($($field:ident),*) => {{
                                let mut any = false;
                                $(if conn.$field != original.$field {
                                    existing.$field = conn.$field.clone();
                                    any = true;
                                })*
                                any
                            }};
                        }
                        changed = take!(name, kind, group, host, port, credential_id, notes, options);
                        if changed {
                            existing.modified = now_after(&existing.modified);
                        }
                    }
                    _ => {
                        conn.modified = now_utc();
                        v.data.connections.push(conn.clone());
                    }
                }
                // die gewählte Anmeldung kann inzwischen gelöscht worden sein
                v.data.fix_credential_refs();
                if changed {
                    self.save();
                }
                self.selected.clear();
                self.selected.insert(conn.id.clone());
                if connect {
                    self.connect_selected(None);
                }
            }
            Outcome::OpenCredentials { select } => {
                let data = self.data();
                let e = CredEditor::new(data, select.as_deref(), select.is_none() && data.credentials.is_empty());
                self.dialogs.push(Dialog::Credentials(Box::new(e)));
            }
            Outcome::ApplyCredentials { creds, original, selected } => {
                self.dialogs.pop();
                let v = self.vault.as_mut().unwrap();
                // Übernommen wird nur, was der Benutzer gegenüber dem Stand beim Öffnen geändert hat. Während der Dialog
                // offen war, kann ein Abgleich Anmeldungen ergänzt oder geändert haben – die bleiben unangetastet
                // (sonst würde „Übernehmen“ sie löschen bzw. mit dem alten Stand überschreiben).
                let now = now_utc();
                let mut changed = false;
                for c in &creds {
                    if original.iter().any(|o| o.id == c.id && o.same_content(c)) {
                        continue;
                    }
                    match v.data.credentials.iter_mut().find(|x| x.id == c.id) {
                        Some(x) => *x = Credential { modified: now_after(&x.modified), ..c.clone() },
                        None => v.data.credentials.push(Credential { modified: now.clone(), ..c.clone() }),
                    }
                    changed = true;
                }
                for o in original.iter().filter(|o| !creds.iter().any(|c| c.id == o.id)) {
                    if v.data.credentials.iter().any(|x| x.id == o.id) {
                        v.data.delete_credential(&o.id);
                        changed = true;
                    }
                }
                v.data.fix_credential_refs();
                let exists = |id: &String| v.data.credentials.iter().any(|x| &x.id == id);
                if let (Some(Dialog::Connection(e)), Some(sel)) = (self.dialogs.last_mut(), selected.filter(exists)) {
                    e.conn.credential_id = sel;
                }
                if changed {
                    self.save();
                }
            }
            Outcome::ApplyDefaults(e) => {
                self.dialogs.pop();
                // wie bei den Zugangsdaten: nur übernehmen, wenn der Benutzer etwas geändert hat
                if e.changed() {
                    let v = self.vault.as_mut().unwrap();
                    let d = e.values;
                    v.data.rdp_defaults = d.rdp;
                    v.data.ssh_defaults = d.ssh;
                    v.data.default_rdp_credential_id = d.rdp_cred;
                    v.data.default_ssh_credential_id = d.ssh_cred;
                    v.data.credential_cleanup = d.cleanup;
                    v.data.rdp_launch_mode = d.launch;
                    v.data.settings_modified = now_after(&v.data.settings_modified);
                    self.save();
                }
            }
            Outcome::Import { path, take_rdp } => {
                self.dialogs.pop();
                match rmcore::mremote::MRemoteFile::open(&path) {
                    Ok(f) => {
                        let r = f.import_into(&mut self.vault.as_mut().unwrap().data, take_rdp);
                        self.save();
                        self.message("Import aus mRemoteNG", r.summary());
                    }
                    Err(e) => self.message("Import fehlgeschlagen", e),
                }
            }
            Outcome::ChangePassword { current, new } => {
                let v = self.vault.as_mut().unwrap();
                if !v.verify_password(&current) {
                    self.dialog_error("Das aktuelle Passwort stimmt nicht.");
                    return;
                }
                let r = v.change_password(&new);
                self.dialogs.pop();
                match r {
                    Ok(()) => {
                        // die Datei bei den Abgleichszielen sofort unter das neue Passwort bringen
                        self.mark_pending();
                        self.message("Master-Passwort", "Master-Passwort geändert.");
                    }
                    Err(e) => self.message("Fehler", e.to_string()),
                }
            }
            Outcome::Confirmed(action) => {
                self.dialogs.pop();
                match action {
                    Action::DeleteConnections(ids) => {
                        self.vault.as_mut().unwrap().data.delete_connections(&ids);
                        self.selected.clear();
                        self.save();
                    }
                    Action::DeleteFolder(path) => {
                        let r = self.vault.as_mut().unwrap().data.delete_folder(&path);
                        match r {
                            Ok(()) => {
                                if in_folder(&self.selected_folder, &path) {
                                    self.selected_folder.clear();
                                }
                                self.save();
                            }
                            Err(e) => self.message("Ordner löschen", e),
                        }
                    }
                    Action::Disconnect(c) => {
                        match c {
                            Cloud::Nextcloud => {
                                nextcloud::Config::remove(&self.vault_path);
                                self.nc = None;
                            }
                            Cloud::OneDrive => {
                                onedrive::Config::remove(&self.vault_path);
                                self.od = None;
                            }
                        }
                        self.reset_sync(c);
                        self.status = format!("{} getrennt", c.label());
                    }
                    Action::EnableAutoUnlock => {
                        if let Some(v) = &self.vault {
                            if let Err(e) = v.set_auto_unlock(true) {
                                self.message("Automatisch entsperren", e.to_string());
                            }
                        }
                    }
                }
            }
            Outcome::NcConnected { cfg, app_password, master_password, import_keys } => {
                if !self.vault.as_ref().is_some_and(|v| v.verify_password(&master_password)) {
                    self.dialog_error("Das Master-Passwort stimmt nicht.");
                    return;
                }
                if let Err(e) = nextcloud::store_password(&self.vault_path, &app_password).and_then(|_| cfg.save(&self.vault_path).map_err(|e| e.to_string())) {
                    self.dialog_error(e);
                    return;
                }
                self.nc = Some(cfg);
                self.connected_now(Cloud::Nextcloud, import_keys);
            }
            Outcome::NcDownload { mut cfg, app_password } => {
                let got = nextcloud::get(&cfg, &app_password);
                if let Some(etag) = self.install_downloaded(Cloud::Nextcloud, got) {
                    cfg.etag = etag;
                    cfg.pending = false;
                    let saved = nextcloud::store_password(&self.vault_path, &app_password).and_then(|_| cfg.save(&self.vault_path).map_err(|e| e.to_string()));
                    self.downloaded(Cloud::Nextcloud, saved);
                }
            }
            Outcome::OdConnected { cfg, refresh_token, master_password, import_keys } => {
                if !self.vault.as_ref().is_some_and(|v| v.verify_password(&master_password)) {
                    self.dialog_error("Das Master-Passwort stimmt nicht.");
                    return;
                }
                let stored = match &refresh_token {
                    Some(t) => onedrive::store_token(&self.vault_path, t),
                    None => Ok(()),
                };
                if let Err(e) = stored.and_then(|_| cfg.save(&self.vault_path).map_err(|e| e.to_string())) {
                    self.dialog_error(e);
                    return;
                }
                self.od = Some(cfg);
                self.connected_now(Cloud::OneDrive, import_keys);
            }
            Outcome::OdDownload { mut cfg, access, refresh_token } => {
                let target: Box<dyn Remote> = match cfg.mode {
                    onedrive::Mode::Folder => Box::new(onedrive::FolderTarget { file: PathBuf::from(&cfg.file), synced: false }),
                    onedrive::Mode::Graph => Box::new(onedrive::GraphTarget::new(&cfg, access.unwrap_or_default())),
                };
                let got = target.get();
                if let Some(etag) = self.install_downloaded(Cloud::OneDrive, got) {
                    cfg.etag = etag;
                    cfg.pending = false;
                    let stored = match &refresh_token {
                        Some(t) => onedrive::store_token(&self.vault_path, t),
                        None => Ok(()),
                    };
                    let saved = stored.and_then(|_| cfg.save(&self.vault_path).map_err(|e| e.to_string()));
                    self.downloaded(Cloud::OneDrive, saved);
                }
            }
            Outcome::SyncPassword(c, pw) => {
                self.dialogs.pop();
                if !self.start_sync(c, Some(pw)) {
                    self.sync[idx(c)].due = Some(Instant::now());
                }
            }
            Outcome::InputDone { kind, value } => {
                let v = self.vault.as_mut().unwrap();
                match kind {
                    InputKind::NewFolder { parent } => {
                        let path = normalize_folder(&if parent.is_empty() { value } else { format!("{parent} / {value}") });
                        if path.is_empty() {
                            return;
                        }
                        v.data.add_folder(&path);
                        self.collapsed.remove(&parent);
                        self.selected_folder = path;
                    }
                    InputKind::RenameFolder { old } => {
                        let new = normalize_folder(&value);
                        if new.is_empty() {
                            return;
                        }
                        if in_folder(&new, &old) && new != old {
                            self.dialog_error("Ein Ordner kann nicht in sich selbst verschoben werden.");
                            return;
                        }
                        v.data.rename_folder(&old, &new);
                        if in_folder(&self.selected_folder, &old) {
                            self.selected_folder = new;
                        }
                    }
                }
                self.dialogs.pop();
                self.save();
            }
            Outcome::WinCredChoice { remove } => {
                self.dialogs.pop();
                self.process_pending(Some(remove));
            }
        }
    }
}

/// Ergebnis einer Zeile im Ordnerbaum
struct TreeRow {
    resp: egui::Response,
    /// Pfeil zum Auf-/Zuklappen wurde angeklickt
    toggled: bool,
}

/// Zeile im Ordnerbaum über die ganze Breite: Pfeil (bei Unterordnern), Symbol, Name, rechts die Anzahl
fn tree_row(ui: &mut egui::Ui, depth: usize, chevron: Option<bool>, folder: bool, selected: bool, name: &str, count: usize) -> TreeRow {
    let p = palette(ui);
    let (rect, resp) = ui.allocate_exact_size(egui::vec2(ui.available_width(), 28.0), egui::Sense::click());
    if selected {
        ui.painter().rect_filled(rect, 6, p.select);
    } else if resp.hovered() {
        ui.painter().rect_filled(rect, 6, p.row_hover);
    }
    let y = rect.center().y;
    let mut x = rect.left() + 4.0 + depth as f32 * 16.0;
    let mut toggled = false;
    if let Some(open) = chevron {
        let hit = egui::Rect::from_center_size(egui::pos2(x + 8.0, y), egui::vec2(18.0, 24.0));
        let r = ui.interact(hit, resp.id.with("auf-zu"), egui::Sense::click());
        paint_chevron(ui.painter(), hit.center(), open, if r.hovered() { p.text } else { p.muted });
        toggled = r.clicked();
    }
    x += 18.0;
    if folder {
        paint_folder(ui.painter(), egui::Rect::from_center_size(egui::pos2(x + 8.0, y), egui::vec2(16.0, 13.0)), p);
    } else {
        // „alle“: drei Zeilen
        for dy in [-4.5, 0.0, 4.5] {
            ui.painter().line_segment([egui::pos2(x + 1.0, y + dy), egui::pos2(x + 15.0, y + dy)], egui::Stroke::new(1.6, if selected { p.accent_text } else { p.muted }));
        }
    }
    x += 24.0;
    let n = ui.painter().text(egui::pos2(rect.right() - 8.0, y), egui::Align2::RIGHT_CENTER, count.to_string(), egui::TextStyle::Small.resolve(ui.style()), p.muted);
    let clip = egui::Rect::from_min_max(egui::pos2(x, rect.top()), egui::pos2(n.left() - 6.0, rect.bottom()));
    let font = egui::TextStyle::Body.resolve(ui.style());
    ui.painter().with_clip_rect(clip).text(egui::pos2(x, y), egui::Align2::LEFT_CENTER, name, font, if selected { p.accent_text } else { p.text });
    resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, format!("{name} ({count})")));
    set_item(&resp, selected);
    TreeRow { resp, toggled }
}

/// „Zuletzt verbunden“ kurz (heute/gestern mit Uhrzeit, sonst Datum) und ausführlich für den Hinweis
fn last_used(c: &Connection) -> (String, String) {
    let long = c.last_used_display();
    let Ok(t) = chrono::DateTime::parse_from_rfc3339(&c.last_used) else { return (long.clone(), String::new()) };
    if c.last_used.starts_with("0001") {
        return (String::new(), String::new());
    }
    let t = t.with_timezone(&chrono::Local);
    let days = (chrono::Local::now().date_naive() - t.date_naive()).num_days();
    let short = match days {
        0 => format!("heute {}", t.format("%H:%M")),
        1 => format!("gestern {}", t.format("%H:%M")),
        _ => t.format("%d.%m.%Y").to_string(),
    };
    (short, long)
}

impl eframe::App for App {
    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        let ctx = ui.ctx().clone();
        // Windows: Weicht Hell/Dunkel vom System ab, stellt egui den Fensterrahmen beim Start um. Neu gezeichnet wird er dabei nur,
        // wenn das Fenster schon den Fokus hat – beim Start oft noch nicht, dann bleibt die Titelleiste dunkel mit dunklen
        // Knöpfen. Darum einmal nachholen, sobald das Fenster den Fokus hat.
        if cfg!(windows) && !self.frame_theme_refreshed && ctx.input(|i| i.viewport().focused == Some(true)) {
            self.frame_theme_refreshed = true;
            ctx.send_viewport_cmd(egui::ViewportCommand::SetTheme(self.look.window_theme()));
        }
        // Die Mindestgröße des Fensters gilt in Punkten. Nach einem Wechsel der Schriftgröße neu setzen – sonst bliebe das
        // Fenster so klein, dass Dialoge nicht mehr hineinpassen.
        if self.min_size_zoom != ctx.zoom_factor() {
            self.min_size_zoom = ctx.zoom_factor();
            ctx.send_viewport_cmd(egui::ViewportCommand::MinInnerSize(MIN_SIZE.into()));
        }
        while let Ok(m) = self.rx.try_recv() {
            match m {
                Msg::Status(s) => self.status = s,
                Msg::Error(e) => self.message("Start fehlgeschlagen", e),
            }
        }
        while let Ok(m) = self.pm_rx.try_recv() {
            self.on_pm(m);
        }
        if let Some((at, pw)) = self.clear_clipboard_at.clone() {
            if Instant::now() >= at {
                self.clear_clipboard_at = None;
                if let Some(cb) = self.clipboard() {
                    if cb.get_text().ok().as_deref() == Some(pw.as_str()) {
                        let _ = cb.clear();
                    }
                }
                self.status.clear();
            } else {
                // genau einmal zum Ablaufzeitpunkt aufwachen
                ctx.request_repaint_after(at.saturating_duration_since(Instant::now()));
            }
        }
        self.reload_tick(&ctx);
        self.sync_tick(&ctx);
        if self.vault.is_none() {
            self.lock_screen(ui);
            // Dialoge ohne Tresor (Nextcloud/OneDrive laden, Meldungen)
            if !self.dialogs.is_empty() {
                let path = self.vault_path.display().to_string();
                let out = self.dialogs.last_mut().unwrap().show(&ctx, &VaultData::default(), &path);
                self.handle(out);
            }
            return;
        }
        self.main_screen(ui);
        // nach „Sperren“ gibt es in diesem Bild keinen Tresor mehr
        if let (Some(v), false) = (&self.vault, self.dialogs.is_empty()) {
            let path = self.vault_path.display().to_string();
            let data = v.data.clone();
            let out = self.dialogs.last_mut().unwrap().show(&ctx, &data, &path);
            self.handle(out);
        }
        // Kein regelmäßiges Neuzeichnen: Hintergrund-Threads wecken die Oberfläche selbst (Launcher-Notify)
    }

    fn on_exit(&mut self, _gl: Option<&eframe::glow::Context>) {
        self.clear_pending_clipboard();
        self.save();
        // Bitwarden-Sitzung beenden – höchstens 3 s darauf warten
        self.pm_gen += 1;
        if let Some(a) = self.pm_access.remove(&Provider::Bitwarden) {
            let (tx, rx) = channel();
            std::thread::spawn(move || {
                pm::bw_lock(&a.tool, &a.secret);
                let _ = tx.send(());
            });
            let _ = rx.recv_timeout(Duration::from_secs(3));
        }
        self.pm_access.clear();
    }
}

/// Schaufenster für Bildschirmfotos: startet das echte Fenster mit einem Test-Tresor, öffnet auf Wunsch einen Dialog und
/// Zugangsdaten mit einer Quelle, die diese Version nicht kennt (neuere Version)
fn unknown_source(c: &Credential) -> String {
    format!("Die Zugangsdaten „{}“ verweisen auf eine unbekannte Quelle („{}“) – vermutlich von einer neueren Version des Remote Managers.", c.display_name(), c.source)
}

/// spielt Mausklicks ein – ohne die Maus des Benutzers zu bewegen und ohne seine Darstellungseinstellung zu ändern.
/// `RM_GALLERY=<tresor> [RM_GALLERY_THEME=hell|dunkel] [RM_GALLERY_ZOOM=1.3] [RM_GALLERY_DIALOG=…] [RM_GALLERY_CLICKS="x,y;rx,y"]
///  cargo test --bin remote-manager gallery -- --ignored`
#[cfg(test)]
mod gallery {
    use super::*;

    struct Gallery {
        app: App,
        /// (Bild, Ereignisse) – der Reihe nach eingespielt
        script: Vec<(u64, Vec<egui::Event>)>,
        frame: u64,
    }

    impl eframe::App for Gallery {
        fn ui(&mut self, ui: &mut egui::Ui, frame: &mut eframe::Frame) {
            self.frame += 1;
            self.app.ui(ui, frame);
            if self.script.last().is_some_and(|(at, _)| *at >= self.frame) {
                ui.ctx().request_repaint();
            }
        }

        fn raw_input_hook(&mut self, _ctx: &egui::Context, raw: &mut egui::RawInput) {
            for (at, events) in &self.script {
                if *at == self.frame + 1 {
                    raw.events.extend(events.iter().cloned());
                }
            }
        }
    }

    fn clicks(spec: &str) -> Vec<(u64, Vec<egui::Event>)> {
        let mut script = Vec::new();
        let mut frame = 20;
        for part in spec.split(';').map(str::trim).filter(|s| !s.is_empty()) {
            let (button, coords) = match part.strip_prefix('r') {
                Some(rest) => (egui::PointerButton::Secondary, rest),
                None => (egui::PointerButton::Primary, part),
            };
            let Some((x, y)) = coords.split_once(',') else { continue };
            let pos = egui::pos2(x.trim().parse().unwrap_or(0.0), y.trim().parse().unwrap_or(0.0));
            let press = |pressed| egui::Event::PointerButton { pos, button, pressed, modifiers: Default::default() };
            script.push((frame, vec![egui::Event::PointerMoved(pos)]));
            script.push((frame + 3, vec![press(true)]));
            script.push((frame + 6, vec![press(false)]));
            script.push((frame + 9, vec![egui::Event::PointerMoved(pos + egui::vec2(1.0, 1.0))]));
            frame += 24;
        }
        script
    }

    #[test]
    #[ignore = "öffnet ein Fenster – nur für Bildschirmfotos"]
    fn gallery() {
        let Ok(vault) = std::env::var("RM_GALLERY") else { return };
        let var = |k: &str| std::env::var(k).unwrap_or_default();
        let (theme, zoom, dialog, script) = (var("RM_GALLERY_THEME"), var("RM_GALLERY_ZOOM"), var("RM_GALLERY_DIALOG"), clicks(&var("RM_GALLERY_CLICKS")));
        let size: Vec<f32> = var("RM_GALLERY_SIZE").split('x').filter_map(|v| v.parse().ok()).collect();
        let size = if size.len() == 2 { [size[0], size[1]] } else { [1120.0, 700.0] };
        let options = eframe::NativeOptions {
            viewport: egui::ViewportBuilder::default().with_title("Remote Manager – RDP & SSH").with_inner_size(size).with_icon(app_icon()),
            event_loop_builder: Some(Box::new(|builder| {
                #[cfg(windows)]
                {
                    use winit::platform::windows::EventLoopBuilderExtWindows;
                    builder.with_any_thread(true);
                }
                #[cfg(not(windows))]
                let _ = builder;
            })),
            ..Default::default()
        };
        let _ = eframe::run_native(
            "remote-manager-gallery",
            options,
            Box::new(move |cc| {
                let mut app = App::new(cc, PathBuf::from(vault));
                app.look.theme = match theme.as_str() {
                    "hell" => egui::ThemePreference::Light,
                    "dunkel" => egui::ThemePreference::Dark,
                    _ => app.look.theme,
                };
                app.look.zoom = zoom.parse().unwrap_or(1.0);
                app.look.apply(&cc.egui_ctx);
                if let Some(v) = &app.vault {
                    let data = v.data.clone();
                    let first = data.connections.iter().find(|c| c.is_rdp()).cloned();
                    let demo = |cloud: Cloud, text: &str| (cloud, text.to_string());
                    let mut states: Vec<(Cloud, String)> = Vec::new();
                    match dialog.as_str() {
                        "conn" => app.dialogs.push(Dialog::Connection(Box::new(ConnEditor::new(first.clone().unwrap_or_else(|| Connection::new(RDP)), false)))),
                        "creds" => app.dialogs.push(Dialog::Credentials(Box::new(CredEditor::new(&data, None, false)))),
                        "defaults" => app.dialogs.push(Dialog::Defaults(Box::new(DefaultsEditor::new(&data)))),
                        "onedrive" => app.dialogs.push(Dialog::OdConnect(Box::new(OdConnect::new(false, None)))),
                        "nextcloud" => app.dialogs.push(Dialog::NcConnect(Box::new(NcConnect::new(false)))),
                        "confirm" => app.dialogs.push(Dialog::Confirm { text: "„DC01 – Domänencontroller“ löschen?\n\nZugangsdaten bleiben erhalten.".into(), action: Action::DeleteConnections(Vec::new()) }),
                        "synced" => states = vec![demo(Cloud::Nextcloud, "abgeglichen 12:04"), demo(Cloud::OneDrive, "abgeglichen 12:04 ⬆")],
                        // Passwortmanager – nur Anzeige, kein Aufruf von bw/passbolt
                        "pm" | "pmpb" => {
                            let mut s = PmSettings::new(&app.vault_path, [false, false]);
                            if dialog == "pmpb" {
                                s.tab = 1;
                                s.pb.server = "https://passbolt.firma.de".into();
                                s.pb.mfa = Mfa::Ask;
                                s.pb_status = "Verbindung in Ordnung – 42 Einträge.".into();
                            } else {
                                s.bw.server = "https://vault.bitwarden.eu".into();
                                s.bw_status = "Angemeldet als privat@example.org · https://vault.bitwarden.eu".into();
                            }
                            app.dialogs.push(Dialog::PmSettings(Box::new(s)));
                        }
                        "pmunlock" => {
                            let conn = first.clone().unwrap_or_else(|| Connection::new(RDP));
                            app.dialogs.push(Dialog::PmUnlock(Box::new(PmUnlock {
                                provider: Provider::Passbolt,
                                ops: vec![PmOp::Connect { conn, cred: Credential::new() }],
                                need_password: true,
                                need_code: true,
                                password: Zeroizing::new(String::new()),
                                code: Zeroizing::new(String::new()),
                                remember: false,
                                error: String::new(),
                                busy: false,
                                ticket: 1,
                            })));
                        }
                        "pmpick" | "credspm" => {
                            let mut d = data.clone();
                            let cred = Credential { name: "Heimserver".into(), user_name: "anna".into(), source: SOURCE_BITWARDEN.into(), source_id: "4f1c2d3e-0000-4000-8000-000000000001".into(), ..Credential::new() };
                            let id = cred.id.clone();
                            d.credentials.push(cred);
                            app.dialogs.push(Dialog::Credentials(Box::new(CredEditor::new(&d, Some(&id), false))));
                            if dialog == "pmpick" {
                                let e = |id: &str, name: &str, user: &str, uri: &str, ssh: bool| pm::Entry { id: id.into(), name: name.into(), user: user.into(), uri: uri.into(), ssh_key: ssh };
                                let entries = vec![
                                    e("4f1c2d3e-0000-4000-8000-000000000003", "Ed25519 privat", "", "SHA256:q2Kc…", true),
                                    e("4f1c2d3e-0000-4000-8000-000000000001", "Heimserver", "anna", "ssh://nas.home", false),
                                    e("4f1c2d3e-0000-4000-8000-000000000002", "Router", "admin", "https://192.168.178.1", false),
                                    e("4f1c2d3e-0000-4000-8000-000000000004", "Synology DSM", "anna", "https://nas.home:5001", false),
                                ];
                                app.dialogs.push(Dialog::PmPicker(Box::new(PmPicker::new(Provider::Bitwarden, id.clone(), entries))));
                            }
                        }
                        _ => {}
                    }
                    if let Some(c) = &first {
                        app.selected.insert(c.id.clone());
                    }
                    // nur Anzeige: so sieht die Statuszeile mit verbundenen Zielen aus (nichts wird abgeglichen)
                    for (cloud, text) in states {
                        match cloud {
                            Cloud::Nextcloud => app.nc = Some(nextcloud::Config { server: "https://cloud.example".into(), user: "demo".into(), remote_path: "RemoteManager/vault.rmv".into(), ..Default::default() }),
                            Cloud::OneDrive => {
                                let file = app.vault_path.with_file_name("onedrive-demo.rmv").display().to_string();
                                app.od = Some(onedrive::Config { file, ..Default::default() });
                            }
                        }
                        app.sync[idx(cloud)] = SyncState { status: text, last: Some(Instant::now()), ..Default::default() };
                    }
                } else if dialog == "onedrive" {
                    app.dialogs.push(Dialog::OdConnect(Box::new(OdConnect::new(true, None))));
                }
                Ok(Box::new(Gallery { app, script, frame: 0 }))
            }),
        );
    }
}
