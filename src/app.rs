//! Hauptfenster: Sperrbildschirm, Werkzeugleiste, Ordnerbaum, Verbindungsliste, Statuszeile – und der Abgleich mit
//! Nextcloud und OneDrive im Hintergrund.

use crate::dialogs::*;
use crate::gruppen::Closed;
use crate::online::{self, Online};
use crate::pmui::*;
use crate::rdpui::RdpAsk;
use crate::rdui::{DeviceDlg, TakeoverDlg};
use crate::widgets::*;
use eframe::egui::{self, RichText};
use rmcore::launch::{Job, Launcher, Msg};
use rmcore::model::*;
use rmcore::options::Resolved;
use rmcore::remote::Remote;
use rmcore::sync::Outcome as SyncOutcome;
use rmcore::vault::{Vault, VaultError};
use rmcore::pm::{self, Mfa, PmError, Provider};
use rmcore::{fassung, nextcloud, onedrive, rdserver, rustdesk, takeover};
use std::collections::{BTreeSet, HashMap, HashSet};
use std::path::PathBuf;
use std::sync::mpsc::{channel, Receiver, Sender};
use std::time::{Duration, Instant};
use zeroize::{Zeroize, Zeroizing};

#[path = "kiblick.rs"]
mod kiblick;
#[path = "kiui.rs"]
mod kiui;
#[path = "share.rs"]
mod share;
#[path = "updateui.rs"]
pub(crate) mod updateui;
#[path = "view.rs"]
mod view;
pub use kiui::KiDialog;
use view::View;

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
    /// Die Datei dort liegt sicher unter dem aktuellen Schlüssel
    key_current: bool,
    /// während des laufenden Abgleichs wurde lokal gespeichert
    edits_during: bool,
    status: String,
    error: bool,
}

fn idx(c: Cloud) -> usize {
    c as usize
}

pub struct App {
    vault_path: PathBuf,
    vault: Option<Vault>,
    lock: LockScreen,
    search: String,
    focus_search: bool,
    selected: BTreeSet<String>,
    anchor: Option<String>,
    /// zuletzt angesprochene Zeile (Ausgangspunkt der Pfeiltasten)
    cursor: Option<String>,
    /// Zeile, die im nächsten Bild sichtbar sein soll
    scroll_to: Option<String>,
    status: String,
    dialogs: Vec<Dialog>,
    launcher: Launcher,
    rx: Receiver<Msg>,
    sort_col: usize,
    sort_desc: bool,
    clipboard: Option<arboard::Clipboard>,
    clear_clipboard_at: Option<(Instant, String)>,
    /// Verbindungen, die nach einer Rückfrage (schon offen, Windows-Anmeldung) noch gestartet werden sollen
    pending_connect: Vec<Pending>,
    view: View,
    /// gewählter Ordner im Baum ("" = alle)
    selected_folder: String,
    /// zugeklappte Ordner im Baum
    collapsed: BTreeSet<String>,
    /// eingeklappte Ordner in der Liste
    closed: Closed,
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
    /// mstsc bzw. FreeRDP auf diesem Rechner; neu festgestellt, sobald die Auswahl aufgeht
    rdp_system: Option<String>,
    share: share::Share,
    online: Online,
    ki: kiui::Ki,
    update: updateui::Update,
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
    /// `args`: Angaben, mit denen das Programm gestartet wurde (für den Neustart nach einem Update)
    pub fn new(cc: &eframe::CreationContext<'_>, vault_path: PathBuf, updater: rmcore::update::Updater, args: Vec<String>) -> Self {
        let (tx, rx) = channel();
        let ctx = cc.egui_ctx.clone();
        let notify: rmcore::launch::Notify = std::sync::Arc::new(move || ctx.request_repaint());
        let app_notify = notify.clone();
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
            cursor: None,
            scroll_to: None,
            status: String::new(),
            dialogs: Vec::new(),
            launcher: Launcher::new(tx, notify.clone()),
            rx,
            sort_col: 0,
            sort_desc: false,
            clipboard: None,
            clear_clipboard_at: None,
            pending_connect: Vec::new(),
            view: View::Folder,
            selected_folder: String::new(),
            collapsed: BTreeSet::new(),
            closed: Closed::load(&if cfg!(test) { vault_path.parent().map(PathBuf::from).unwrap_or_default() } else { rmcore::paths::local_dir() }, &vault_path),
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
            rdp_system: rmcore::rdpsession::system_client(),
            // im Test neben dem Test-Tresor statt in den Einstellungen dieses Rechners
            share: share::Share::new(if cfg!(test) { vault_path.parent().map(PathBuf::from).unwrap_or_default() } else { rmcore::paths::local_dir() }),
            online: Online::default(),
            ki: kiui::Ki::new(if cfg!(test) { vault_path.parent().map(PathBuf::from).unwrap_or_default() } else { rmcore::paths::local_dir() }, &vault_path, app_notify),
            update: updateui::Update::new(updater, args),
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
        app.look.apply_to_window(cc);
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
                self.message("Speichern fehlgeschlagen", e.to_string());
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
                self.ki_locked();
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
                    if new_key {
                        self.sync.iter_mut().for_each(|s| s.key_current = false);
                        if rmcore::vault::auto_unlock_enabled(&self.vault_path) {
                            let _ = v.set_auto_unlock(true);
                        }
                    }
                    self.sync[idx(c)].key_current = true;
                    let (nc, od) = (self.nc.is_some(), self.od.is_some());
                    if Cloud::ALL.iter().all(|c| self.sync[idx(*c)].key_current || !(match c { Cloud::Nextcloud => nc, Cloud::OneDrive => od })) {
                        v.forget_previous();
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

    /// Neuer Rechner: geladene Datei als lokalen Tresor ablegen. Der Fehlertext landet im Dialog. Ist es ein Tresor des Remote
    /// Managers einer anderen Fassung, geht es mit der Übernahme daraus weiter; `file` nennt ihn dort.
    fn install_downloaded(&mut self, c: Cloud, file: &str, got: Result<Option<(Vec<u8>, String)>, String>) -> Option<String> {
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
        let text = String::from_utf8(bytes).unwrap_or_default();
        if Vault::is_remote_manager_text(&text) {
            self.dialogs.pop();
            self.dialogs.push(Dialog::Takeover(Box::new(TakeoverDlg::downloaded(format!("{}: {file}", c.label()), text, self.lock.remember))));
            return None;
        }
        match Vault::install_file(&self.vault_path, &text) {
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
            let estimate = if create { 690.0 } else { 500.0 };
            let top = ((ui.available_height() - estimate) / 2.0).max(0.0);
            // kleines Fenster: der Startbildschirm lässt sich rollen
            egui::ScrollArea::vertical().auto_shrink(false).show(ui, |ui| ui.vertical_centered(|ui| {
                ui.add_space(top);
                let mut submit = false;
                card(ui).show(ui, |ui| {
                    ui.set_width(inner);
                    if let Some(icon) = &self.icon {
                        let side = if create { 52.0 } else { 76.0 };
                        ui.add(egui::Image::from_texture(egui::load::SizedTexture::new(icon.id(), egui::vec2(side, side))));
                    }
                    ui.add_space(4.0);
                    ui.label(RichText::new(if create { "Neuen Tresor anlegen" } else { "Tresor entsperren" }).heading());
                    if create {
                        hint(ui, "Verschlüsselt alle Verbindungen und Zugangsdaten (AES-256). Ohne dieses Passwort lassen sie sich nicht wiederherstellen.");
                    }
                    ui.add_space(8.0);
                    let edit = egui::TextEdit::singleline(&mut self.lock.pw).password(true).hint_text("Master-Passwort").desired_width(inner).margin(egui::Margin::symmetric(12, 9));
                    let r = if self.dialogs.is_empty() { focused_field(ui, edit) } else { ui.add(edit) }.secret();
                    submit = r.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
                    if create {
                        let r2 = ui.add(egui::TextEdit::singleline(&mut self.lock.pw2).password(true).hint_text("Wiederholen").desired_width(inner).margin(egui::Margin::symmetric(12, 9))).secret();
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
                        hint(ui, "Bisher eine andere Fassung des Remote Managers benutzt?");
                        if ui.add(egui::Button::new("Aus Remote Manager übernehmen …").min_size(egui::vec2(inner, 34.0))).aid("btnTakeoverOpen").clicked() {
                            self.dialogs.push(Dialog::Takeover(Box::new(TakeoverDlg::for_new_vault(takeover::default_file(), self.lock.remember))));
                        }
                        ui.add_space(4.0);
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
            }));
        });
    }

    /// Hell/Dunkel/wie das System und Schriftgröße (Menü „Mehr“ und Sperrbildschirm) – sofort wirksam und gemerkt
    fn look_controls(&mut self, ui: &mut egui::Ui) {
        let before = self.look;
        let row = |ui: &mut egui::Ui, label: &str, add: &mut dyn FnMut(&mut egui::Ui)| {
            let size = egui::vec2(ui.available_width(), 34.0);
            ui.allocate_ui_with_layout(size, egui::Layout::left_to_right(egui::Align::Center), |ui| {
                let (r, _) = ui.allocate_exact_size(egui::vec2(82.0, 34.0), egui::Sense::hover());
                ui.painter().text(r.left_center(), egui::Align2::LEFT_CENTER, label, egui::FontId::proportional(13.5), muted(ui));
                add(ui);
            });
        };
        row(ui, "Farben", &mut |ui| {
            segmented(ui, &mut self.look.theme, &[(egui::ThemePreference::Light, "Hell", ""), (egui::ThemePreference::Dark, "Dunkel", ""), (egui::ThemePreference::System, if cfg!(windows) { "Wie Windows" } else { "Wie das System" }, "")]);
        });
        row(ui, "Schrift", &mut |ui| {
            segmented(ui, &mut self.look.zoom, &ZOOM_STEPS.map(|(zoom, name)| (zoom, name, "")));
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
            Ok(v) => self.opened(v, self.lock.remember),
            Err(VaultError::WrongPassword) => {
                self.lock.error = VaultError::WrongPassword.to_string();
                self.lock.pw.clear();
            }
            Err(e) => self.lock.error = e.to_string(),
        }
    }

    /// Entsperrter oder neu angelegter Tresor: ab hier das Hauptfenster
    fn opened(&mut self, v: Vault, remember: bool) {
        if let Err(e) = v.set_auto_unlock(remember) {
            self.message("Automatisch entsperren", e.to_string());
        }
        self.vault = Some(v);
        self.lock.pw.clear();
        self.lock.pw2.clear();
        self.lock.error.clear();
        self.lock.mode = LockMode::Unlock;
        self.after_unlock();
    }

    // ---------------- Hauptfenster ----------------

    /// Menü „Mehr“
    fn more_menu(&mut self, ui: &mut egui::Ui) {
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
        if ui.button("Aus Remote Manager übernehmen …").aid("btnTakeoverOpen").on_hover_text("Tresor einer anderen Fassung des Remote Managers lesen").clicked() {
            self.open_takeover();
            ui.close();
        }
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
                #[cfg(windows)]
                let _ = std::process::Command::new("explorer").arg(dir).spawn();
                #[cfg(not(windows))]
                let _ = rmcore::platform::xdg_open(dir.as_os_str(), std::time::Duration::ZERO);
            }
            ui.close();
        }
        ui.separator();
        ui.menu_button("Darstellung", |ui| self.look_controls(ui));
        if ui.button("Info").clicked() {
            let hidden = self.data().connections.iter().filter(|c| c.is_rustdesk()).count();
            let (kinds, parts, others) = if fassung::RUSTDESK {
                let parts = format!("Die Fernsteuerung enthält Quellcode von RustDesk {} (Purslane Ltd., AGPL-3.0), das eingebaute RDP-Fenster nutzt", rmcore::session::core_version());
                ("RDP-, SSH- und RustDesk-Verbindungen", parts, "RustDesk oder Devolutions")
            } else {
                ("RDP- und SSH-Verbindungen", "Das eingebaute RDP-Fenster nutzt".to_string(), "Devolutions")
            };
            let kept = if fassung::RUSTDESK || hidden == 0 { String::new() } else { format!("\n\n{}: Diese Fassung enthält kein RustDesk, im Tresor bleiben sie unverändert erhalten.", crate::dialogs::hidden_text(hidden)) };
            let text = format!(
                "{APP_NAME} {}{}\n\nVerwaltet {kinds} und startet echte Sitzungen ({}).{kept}\n\nFreie Software unter der AGPL-3.0, ohne Gewähr. {parts} IronRDP {} (Devolutions Inc., MIT/Apache-2.0). Eigenständiges Programm, kein Produkt von {others}.\nLizenztext und Quellen: siehe README und Ordner „licenses“ im Programmordner.\n\nTresor: {}\nVerschlüsselung: AES-256-CBC + HMAC-SHA256, PBKDF2-HMAC-SHA256 (600.000 Runden).\nAbgleich: Nextcloud (WebDAV) und OneDrive – die Datei liegt dort nur verschlüsselt.",
                env!("CARGO_PKG_VERSION"),
                fassung::NAME,
                if cfg!(windows) { "mstsc, OpenSSH im Windows Terminal" } else { "FreeRDP, OpenSSH in Konsole" },
                rmcore::rdpsession::core_version(),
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
            let n = |kind: &str| d.connections.iter().filter(|c| c.kind == kind).count();
            let rustdesk = if d.rustdesk() { format!("  ·  {} RustDesk", n(RUSTDESK)) } else { String::new() };
            format!("{} RDP  ·  {} SSH{rustdesk}  ·  {} Zugangsdaten", n(RDP), n(SSH), d.credentials.len())
        } else {
            self.status.clone()
        };
        let file = self.vault_path.file_name().map(|f| f.to_string_lossy().to_string()).unwrap_or_default();
        let auto = rmcore::vault::auto_unlock_enabled(&self.vault_path);
        // rechts zuerst: der Text links bekommt den Rest und wird bei Platzmangel gekürzt
        egui::Sides::new().shrink_left().truncate().show(
            ui,
            |ui| {
                ui.label(RichText::new(left).small().color(if self.status.is_empty() { p.muted } else { p.text })).aid("lblStatus");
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
                self.update_link(ui);
            },
        );
    }

    fn click(&mut self, list: &[Connection], id: &str, mods: egui::Modifiers) {
        self.cursor = Some(id.to_string());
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
            "client" => self.start_selected(None, rustdesk::Action::Client),
            "files" => self.start_selected(None, rustdesk::Action::Files),
            "terminal" => self.start_selected(None, rustdesk::Action::Terminal),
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
                let stored = if c.is_rustdesk() { data.rustdesk_password(&c) } else { data.resolve_credential(&c).map(|x| x.password.as_str()) };
                let pw = Zeroizing::new(stored.unwrap_or_default().to_string());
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
        // schon dort: nichts ändern (kein neuer Änderungszeitpunkt, kein Abgleich)
        if !self.data().connections.iter().any(|k| ids.contains(&k.id) && normalize_folder(&k.group) != target) {
            return;
        }
        for k in self.vault.as_mut().unwrap().data.connections.iter_mut().filter(|k| ids.contains(&k.id)) {
            if normalize_folder(&k.group) == target {
                continue;
            }
            k.group = target.clone();
            k.modified = now_after(&k.modified);
        }
        self.save();
        self.close_groups(std::slice::from_ref(&target), false);
        let what = if ids.len() == 1 { "Verbindung".to_string() } else { format!("{} Verbindungen", ids.len()) };
        self.status = if target.is_empty() { format!("{what} aus dem Ordner genommen") } else { format!("{what} nach „{target}“ verschoben") };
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

    /// Online-Anzeige auffrischen, auch für die offene Geräteliste des Servers
    fn online_tick(&mut self, ctx: &egui::Context) {
        let list = self.dialogs.iter_mut().find_map(|d| if let Dialog::Devices(d) = d { Some(d) } else { None });
        self.online.tick(ctx, self.vault.as_ref().map(|v| &v.data), list.iter().flat_map(|d| d.ids()));
        if let Some(d) = list {
            d.states = self.online.all();
        }
    }

    /// Geräteliste vom RustDesk-Server; ist er eingerichtet, wird sie gleich geholt
    fn open_devices(&mut self, ctx: &egui::Context) {
        let mut d = DeviceDlg::new();
        d.load(ctx, self.data());
        self.dialogs.push(Dialog::Devices(Box::new(d)));
    }

    fn open_takeover(&mut self) {
        let d = self.data();
        let empty = d.connections.is_empty() && d.credentials.is_empty();
        self.dialogs.push(Dialog::Takeover(Box::new(TakeoverDlg::new(empty, takeover::default_file()))));
    }

    fn open_defaults(&mut self, tab: u8) {
        let e = DefaultsEditor::new(self.data()).on_tab(tab).with_updates(self.update.updater.clone());
        self.dialogs.push(Dialog::Defaults(Box::new(e)));
    }

    /// Meldung im offenen Dialog der Geräteliste
    fn device_note(&mut self, text: String) {
        match self.dialogs.last_mut() {
            Some(Dialog::Devices(d)) => d.note = text,
            _ => self.status = text,
        }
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
            // die Kopie gehört dem Benutzer; dem Server folgt nur das Original
            c.server = None;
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
        self.start_selected(override_cred, rustdesk::Action::Control);
    }

    /// `action`: was RustDesk öffnen soll; Dateiübertragung und Terminal gibt es nur dort, andere Verbindungen bleiben aus
    fn start_selected(&mut self, override_cred: Option<Credential>, action: rustdesk::Action) {
        let ids: Vec<String> = self.data().visible().filter(|c| self.selected.contains(&c.id) && (action == rustdesk::Action::Control || c.is_rustdesk())).map(|c| c.id.clone()).collect();
        for id in ids {
            self.pending_connect.push(Pending { id, cred: override_cred.clone(), action, again: false });
        }
        self.process_pending(None);
    }

    /// Startet wartende Verbindungen; fragt nach, wenn eine schon offen ist oder (Windows) mstsc eine eigene Anmeldung für den Host hat
    fn process_pending(&mut self, decision: Option<bool>) {
        let mut decision = decision;
        let mut started = false;
        while let Some(Pending { id, cred: over, action, again }) = self.pending_connect.first().cloned() {
            let Some(v) = self.vault.as_mut() else { return };
            let Some(c) = v.data.visible().find(|c| c.id == id).cloned() else {
                self.pending_connect.remove(0);
                continue;
            };
            // mehrere SSH-Terminals nebeneinander sind üblich
            if !again && (c.is_rdp() || c.is_rustdesk()) && self.launcher.open.find(&c.id, action).is_some() {
                self.dialogs.push(Dialog::AlreadyOpen { name: c.name.clone(), action });
                break;
            }
            let cred = match &over {
                _ if c.is_rustdesk() => None,
                Some(o) if o.id.is_empty() => None,
                Some(o) => Some(o.clone()),
                None => v.data.resolve_credential(&c).cloned(),
            };
            // RDP mit Restricted Admin / Remote Credential Guard übergibt kein Kennwort – dann auch keins holen
            // (FreeRDP und das eingebaute Fenster brauchen es auch für Restricted Admin)
            let opts = Resolved::new(&v.data, &c);
            let builtin = c.is_rdp() && rmcore::rdpsession::wanted(&opts);
            let logon_normal = !c.is_rdp() || if cfg!(windows) && !builtin { opts.get("logon") == "normal" } else { rmcore::rdp::freerdp_needs_login(&opts) };
            #[cfg(windows)]
            {
                let passes = c.is_rdp() && !builtin && logon_normal && cred.as_ref().is_some_and(|x| x.passes_password());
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
            self.start_now(c, cred, action);
            started = true;
        }
        let _ = decision;
        // „Zuletzt verbunden“ festhalten – auch wenn danach noch eine Rückfrage offen ist
        if started {
            self.save();
        }
    }

    /// Verbindung jetzt starten und „Zuletzt verbunden“ setzen (speichern muss der Aufrufer)
    fn start_now(&mut self, c: Connection, cred: Option<Credential>, action: rustdesk::Action) {
        let Some(v) = self.vault.as_mut() else { return };
        if let Some(stored) = v.data.connections.iter_mut().find(|x| x.id == c.id) {
            stored.touch();
        }
        let opts = Resolved::new(&v.data, &c);
        let password = Zeroizing::new(v.data.rustdesk_password(&c).unwrap_or_default().to_string());
        // Ohne Kennwort für den eingestellten Server gilt, was dieser PC sich gemerkt hat
        let device_key = if password.is_empty() { String::new() } else { c.rustdesk_device_key().to_string() };
        self.status = format!("Starte {} „{}“ …", c.kind, c.name);
        self.launcher.start(Job { conn: c, cred, opts, cleanup: v.data.credential_cleanup.clone(), launch_mode: v.data.rdp_launch_mode.clone(), action, session: v.data.rustdesk_session.clone(), password, device_key });
    }

    /// Schlüssel des Geräts zum gespeicherten Kennwort vermerken. Auf jedem anderen PC geht es dann nur noch an dieses Gerät.
    fn learn_device_key(&mut self, k: rmcore::launch::DeviceKey) {
        let Some(v) = self.vault.as_mut().filter(|v| v.data.rustdesk_session.key == k.server) else { return };
        let Some(at) = v.data.connections.iter().position(|c| c.id == k.connection && clean_rustdesk_id(&c.host) == clean_rustdesk_id(&k.host)) else { return };
        if v.data.rustdesk_password(&v.data.connections[at]).is_none() || v.data.connections[at].rustdesk_device_key() == k.key {
            return;
        }
        let c = &mut v.data.connections[at];
        c.set_rustdesk_device_key(&k.key);
        // Verbinden ist keine Bearbeitung: Was anderswo geändert und noch nicht abgeglichen wurde, geht vor
        c.modified = just_after(&c.modified);
        self.save();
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
                self.start_now(conn, Some(cred), rustdesk::Action::Control);
                self.save();
            }
            (PmOp::Ki { session, conn, mut cred }, PmValue::Fetched(f)) => {
                f.apply(&mut cred);
                self.ki_ready(session, &conn, Some(cred));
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
            PmOp::Ki { session, .. } => self.ki_fail(session, &msg),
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
        self.ki_locked();
        self.pm_forget_all();
        self.clear_pending_clipboard();
        let unsaved = self.vault.as_ref().and_then(|v| v.save().err());
        if unsaved.is_none() {
            self.mark_pending();
        }
        for c in Cloud::ALL {
            self.reset_sync(c);
        }
        self.vault = None;
        self.dialogs.clear();
        if let Some(e) = unsaved {
            self.message("Speichern fehlgeschlagen", format!("Der Tresor ist gesperrt, aber die letzten Änderungen ließen sich nicht speichern:\n\n{e}"));
        }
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
        if typing || egui::Popup::is_any_open(ctx) {
            return false;
        }
        // Lostippen: der Text geht in die Suche
        let typed: String = ctx.input(|i| {
            if i.modifiers.command || i.modifiers.alt {
                return String::new();
            }
            i.events.iter().filter_map(|e| if let egui::Event::Text(t) = e { Some(t.as_str()) } else { None }).collect()
        });
        if !typed.trim().is_empty() {
            self.search.push_str(typed.trim_start());
            self.focus_search = true;
            ctx.request_repaint();
            return false;
        }
        let (step, extend, all, esc) = ctx.input(|i| {
            let step = [(egui::Key::ArrowDown, 1), (egui::Key::ArrowUp, -1), (egui::Key::PageDown, 8), (egui::Key::PageUp, -8), (egui::Key::Home, isize::MIN + 1), (egui::Key::End, isize::MAX)]
                .iter()
                .find(|(k, _)| i.key_pressed(*k))
                .map(|(_, s)| *s);
            (step, i.modifiers.shift, i.modifiers.command && i.key_pressed(egui::Key::A), i.key_pressed(egui::Key::Escape))
        });
        if let Some(step) = step {
            self.step_selection(step, extend);
        }
        if all {
            self.selected = self.open_rows().into_iter().map(|c| c.id).collect();
        }
        if esc {
            if self.search.is_empty() {
                self.selected.clear();
            }
            self.search.clear();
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

    /// Obersten Dialog zeichnen und beantworten
    fn show_dialog(&mut self, ctx: &egui::Context) {
        // nach „Sperren“ gibt es in diesem Bild keinen Tresor mehr
        if let (Some(v), Some(dialog)) = (&self.vault, self.dialogs.last_mut()) {
            let out = dialog.show(ctx, &v.data, &self.vault_path.display().to_string());
            self.handle(out);
        }
    }

    fn handle(&mut self, out: Outcome) {
        match out {
            Outcome::Keep => {}
            Outcome::Close => {
                let closed = self.dialogs.pop();
                self.pending_connect.clear();
                if let Some(Dialog::PmUnlock(u)) = &closed {
                    for op in &u.ops {
                        if let PmOp::Ki { session, .. } = op {
                            self.ki_fail(*session, "Das Kennwort wurde nicht freigegeben.");
                        }
                    }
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
                        if conn.kind != original.kind || conn.host != original.host {
                            existing.check_server_link();
                        }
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
                self.close_groups(&[conn.group.clone()], false);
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
                if e.client_changed() {
                    if let Err(err) = rustdesk::set_configured_path(&e.client) {
                        self.dialog_error(format!("Der Pfad des RustDesk-Clients lässt sich nicht speichern: {err}"));
                        return;
                    }
                }
                if let Some(on) = e.auto_changed() {
                    if let Err(err) = self.update.updater.set_auto(on) {
                        self.dialog_error(err);
                        return;
                    }
                }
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
                    v.data.rustdesk_server = d.rustdesk_server;
                    v.data.rustdesk_token = d.rustdesk_token;
                    v.data.rustdesk_allow_http = d.rustdesk_allow_http;
                    v.data.rustdesk_off = d.rustdesk_off;
                    v.data.rustdesk_session = d.rustdesk_session;
                    v.data.settings_modified = now_after(&v.data.settings_modified);
                    self.save();
                }
            }
            Outcome::OpenRustDeskSettings => {
                self.open_defaults(TAB_RUSTDESK);
            }
            Outcome::TakeDevices { devices, folder, subfolders } => {
                let n = rdserver::take(&mut self.vault.as_mut().unwrap().data, &devices, &folder, subfolders);
                if n > 0 {
                    self.save();
                }
                self.device_note(format!("{n} Gerät(e) als Verbindung übernommen."));
            }
            Outcome::RefreshDevices(listing) => {
                let r = rdserver::refresh(&mut self.vault.as_mut().unwrap().data, &listing);
                if r.changed {
                    self.save();
                }
                self.device_note(if r.updated == 0 { "Abgeglichen – alles aktuell.".into() } else { format!("Abgeglichen – {} Verbindung(en) aufgefrischt.", r.updated) });
                if !r.missing.is_empty() {
                    let names: Vec<String> = r.missing.iter().take(12).map(|n| format!("•  {n}")).collect();
                    let more = if r.missing.len() > 12 { format!("\n… und {} weitere", r.missing.len() - 12) } else { String::new() };
                    self.message("Nicht mehr auf dem Server", format!("Diese übernommenen Verbindungen nennt der RustDesk-Server nicht mehr. Sie bleiben erhalten:\n\n{}{more}", names.join("\n")));
                }
            }
            Outcome::TakeOver { source, settings, create } => {
                let mut text = String::new();
                if let Some(new) = create {
                    // Startbildschirm: legt nur an, wenn dort noch immer kein Tresor liegt
                    let v = match Vault::create(&self.vault_path, &new.password) {
                        Ok(v) => v,
                        Err(e) => {
                            self.dialog_error(e.to_string());
                            return;
                        }
                    };
                    self.dialogs.pop();
                    self.opened(v, new.remember);
                    text = "\n\nDer neue Tresor hat dasselbe Master-Passwort wie der bisherige und liegt bisher nur auf diesem Rechner. Für den Abgleich mit anderen Rechnern im Menü „Mehr“ Nextcloud oder OneDrive verbinden.".into();
                } else {
                    self.dialogs.pop();
                }
                let sum = takeover::take_over(&mut self.vault.as_mut().unwrap().data, *source, settings);
                self.save();
                self.message("Aus Remote Manager übernehmen", format!("{}.{text}", sum.text()));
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
                        self.sync.iter_mut().for_each(|s| s.key_current = false);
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
                if let Some(etag) = self.install_downloaded(Cloud::Nextcloud, &cfg.remote_path, got) {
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
                if let Some(etag) = self.install_downloaded(Cloud::OneDrive, if cfg.mode == onedrive::Mode::Folder { &cfg.file } else { &cfg.remote_path }, got) {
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
                        self.view = View::Folder;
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
            Outcome::RdpAnswer => {
                let Some(Dialog::RdpAsk(d)) = self.dialogs.last() else { return };
                match d.answer() {
                    Ok(job) => {
                        self.dialogs.pop();
                        self.status = format!("Starte {} „{}“ …", job.conn.kind, job.conn.name);
                        self.launcher.start(job);
                    }
                    Err(e) => self.dialog_error(e),
                }
            }
            Outcome::AlreadyOpen { again } => {
                self.dialogs.pop();
                let Some(first) = self.pending_connect.first_mut() else { return };
                // Ist das Fenster inzwischen zu, wird doch neu verbunden
                first.again = again || !self.launcher.open.raise(&first.id, first.action);
                if !first.again {
                    self.pending_connect.remove(0);
                }
                self.process_pending(None);
            }
            Outcome::WinCredChoice { remove } => {
                self.dialogs.pop();
                self.process_pending(Some(remove));
            }
        }
    }
}

/// Verbindung, die gestartet werden soll
#[derive(Clone)]
struct Pending {
    id: String,
    /// siehe [`App::connect_selected`]
    cred: Option<Credential>,
    action: rustdesk::Action,
    /// auch wenn dazu schon ein Fenster offen ist
    again: bool,
}

/// „Zuletzt verbunden“ kurz (heute/gestern mit Uhrzeit, sonst Datum) und ausführlich für den Hinweis
fn last_used(c: &Connection) -> (String, String) {
    let long = c.last_used_display();
    let Ok(t) = chrono::DateTime::parse_from_rfc3339(&c.last_used) else { return (long.clone(), String::new()) };
    if c.last_used.starts_with("0001") {
        return (String::new(), String::new());
    }
    (online::short_time(t.with_timezone(&chrono::Local)), long)
}

impl eframe::App for App {
    /// Läuft auch bei minimiertem Fenster weiter – die Zwischenablage muss auch dann geleert werden
    fn logic(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        while let Ok(m) = self.rx.try_recv() {
            match m {
                Msg::Status(s) => self.status = s,
                Msg::Error(e) => self.message("Start fehlgeschlagen", e),
                // inzwischen gesperrt: nichts mehr über dem Sperrbildschirm fragen
                Msg::Ask(_) if self.vault.is_none() => {}
                Msg::DeviceKey(k) => self.learn_device_key(k),
                Msg::Ask(ask) => self.dialogs.push(Dialog::RdpAsk(Box::new(RdpAsk::new(*ask)))),
            }
        }
        while let Ok(m) = self.pm_rx.try_recv() {
            self.on_pm(m);
        }
        if let Some((at, _)) = &self.clear_clipboard_at {
            let left = at.saturating_duration_since(Instant::now());
            if left.is_zero() {
                self.clear_pending_clipboard();
                self.status.clear();
            } else {
                // genau einmal zum Ablaufzeitpunkt aufwachen
                ctx.request_repaint_after(left);
            }
        }
        self.reload_tick(ctx);
        self.sync_tick(ctx);
        self.share_tick(ctx);
        self.online_tick(ctx);
        self.ki_tick(ctx);
        self.update_tick(ctx);
    }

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
        self.update_confirm();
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
        self.update_note();
        self.main_screen(ui);
        if self.vault.is_some() && matches!(self.dialogs.last(), Some(Dialog::Ki(_))) {
            return self.ki_dialog(&ctx);
        }
        self.show_dialog(&ctx);
        // Kein regelmäßiges Neuzeichnen: Hintergrund-Threads wecken die Oberfläche selbst (Launcher-Notify)
    }

    fn on_exit(&mut self, _gl: Option<&eframe::glow::Context>) {
        // vor `ki_exit`: danach sähe es aus, als hätte Claude nichts offen
        self.update_exit();
        self.clear_pending_clipboard();
        self.ki_exit();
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
    format!("Die Zugangsdaten „{}“ verweisen auf eine unbekannte Quelle („{}“) – vermutlich von einer neueren Version dieses Programms.", c.display_name(), c.source)
}

/// spielt Mausklicks ein – ohne die Maus des Benutzers zu bewegen und ohne seine Darstellungseinstellung zu ändern.
/// `RM_GALLERY=<tresor> [RM_GALLERY_THEME=hell|dunkel] [RM_GALLERY_ZOOM=1.3] [RM_GALLERY_DIALOG=…] [RM_GALLERY_CLICKS="x,y;rx,y;t:Text;D:x,y>x,y"]
/// [RM_GALLERY_SIZE=900x560] [RM_GALLERY_OUT=<bild.png>: Foto schreiben und beenden]
///  cargo test --bin remote-manager-integriert gallery -- --ignored`
#[cfg(test)]
mod gallery {
    use super::*;

    struct Gallery {
        app: App,
        /// (Bild, Ereignisse) – der Reihe nach eingespielt
        script: Vec<(u64, Vec<egui::Event>)>,
        frame: u64,
        /// Bildschirmfoto hierhin schreiben und danach beenden (`RM_GALLERY_OUT`)
        out: Option<PathBuf>,
    }

    impl eframe::App for Gallery {
        fn ui(&mut self, ui: &mut egui::Ui, frame: &mut eframe::Frame) {
            self.frame += 1;
            self.app.logic(ui.ctx(), frame);
            self.app.ui(ui, frame);
            let last = self.script.last().map(|(at, _)| *at).unwrap_or(0);
            if last >= self.frame || self.out.is_some() {
                ui.ctx().request_repaint();
            }
            let Some(out) = &self.out else { return };
            if self.frame == last + 40 {
                let out = out.clone();
                ui.ctx().send_viewport_cmd(egui::ViewportCommand::Screenshot(egui::ScreenshotCallback::new(move |img| {
                    std::fs::write(&out, crate::icon::encode_png(img.as_raw(), img.size[0] as u32, img.size[1] as u32)).unwrap();
                    // sofort beenden: on_exit würde den Test-Tresor speichern
                    std::process::exit(0);
                })));
            }
        }

        fn raw_input_hook(&mut self, _ctx: &egui::Context, raw: &mut egui::RawInput) {
            // Tasten gelten nur im Fenster mit Fokus – für das Foto so tun, als hätte es ihn
            raw.focused |= !self.script.is_empty();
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
            // „t:Text“ tippt, „d:x,y>x,y“ zieht (ohne loszulassen), „D:x,y>x,y“ zieht und lässt los, „k:ArrowDown“ drückt eine Taste
            if let Some((kind @ ("t" | "d" | "D" | "k"), rest)) = part.split_once(':') {
                match kind {
                    "t" => script.push((frame, vec![egui::Event::Text(rest.into())])),
                    "k" => {
                        let key = egui::Key::from_name(rest).expect("Taste");
                        let event = |pressed| egui::Event::Key { key, physical_key: None, pressed, repeat: false, modifiers: Default::default() };
                        script.push((frame, vec![event(true)]));
                        script.push((frame + 1, vec![event(false)]));
                    }
                    _ => {
                        let at = |s: &str| s.split_once(',').map(|(x, y)| egui::pos2(x.parse().unwrap(), y.parse().unwrap())).expect("x,y");
                        let (a, b) = rest.split_once('>').map(|(a, b)| (at(a), at(b))).expect("x,y>x,y");
                        let press = |pos, pressed| egui::Event::PointerButton { pos, button: egui::PointerButton::Primary, pressed, modifiers: Default::default() };
                        script.push((frame, vec![egui::Event::PointerMoved(a)]));
                        script.push((frame + 2, vec![press(a, true)]));
                        script.push((frame + 5, vec![egui::Event::PointerMoved(a + (b - a) * 0.5)]));
                        script.push((frame + 8, vec![egui::Event::PointerMoved(b)]));
                        if kind == "D" {
                            script.push((frame + 11, vec![press(b, false)]));
                        }
                    }
                }
                frame += 24;
                continue;
            }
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
        let size = if size.len() == 2 { [size[0], size[1]] } else { START_SIZE };
        let options = eframe::NativeOptions {
            viewport: egui::ViewportBuilder::default().with_title(WINDOW_TITLE).with_inner_size(size).with_icon(app_icon()),
            event_loop_builder: Some(Box::new(|builder| {
                #[cfg(windows)]
                {
                    use winit::platform::windows::EventLoopBuilderExtWindows;
                    builder.with_any_thread(true);
                }
                #[cfg(target_os = "linux")]
                {
                    use winit::platform::x11::EventLoopBuilderExtX11;
                    builder.with_any_thread(true);
                }
            })),
            ..Default::default()
        };
        let _ = eframe::run_native(
            "remote-manager-integriert-gallery",
            options,
            Box::new(move |cc| {
                let updater = rmcore::update::Updater::new(&PathBuf::from(&vault).with_file_name("lokal"), false);
                let ready = var("RM_GALLERY_UPDATE");
                if let Some(v) = rmcore::update::Version::parse(&ready) {
                    updater.show(rmcore::update::View::Ready(v));
                }
                let mut app = App::new(cc, PathBuf::from(vault), updater.clone(), Vec::new());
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
                    // „100200301,100200302=5“: das erste online, das zweite zuletzt vor 5 Stunden, „=“ ohne Zahl: nie gesehen
                    let online = var("RM_GALLERY_ONLINE");
                    let online: Vec<(&str, Option<&str>)> = online.split(',').filter(|s| !s.is_empty()).map(|s| s.split_once('=').map_or((s, None), |(id, h)| (id, Some(h)))).collect();
                    let hours: Vec<(&str, i64)> = online.iter().filter_map(|(id, h)| Some((*id, h.as_ref()?.parse().ok()?))).collect();
                    app.online = Online::with(&data, &online.iter().map(|(id, h)| (*id, h.is_none())).collect::<Vec<_>>(), &hours);
                    let mut states: Vec<(Cloud, String)> = Vec::new();
                    match dialog.as_str() {
                        "conn" => app.dialogs.push(Dialog::Connection(Box::new(ConnEditor::new(first.clone().unwrap_or_else(|| Connection::new(RDP)), false)))),
                        "creds" => app.dialogs.push(Dialog::Credentials(Box::new(CredEditor::new(&data, None, false)))),
                        "connrd" => {
                            let c = data.connections.iter().find(|c| c.is_rustdesk()).cloned().unwrap_or_else(|| Connection::new(RUSTDESK));
                            app.dialogs.push(Dialog::Connection(Box::new(ConnEditor::new(c, false))));
                        }
                        "rustdesk" => app.dialogs.push(Dialog::Defaults(Box::new(DefaultsEditor::new(&data).on_tab(TAB_RUSTDESK)))),
                        // fragt den im Test-Tresor eingetragenen Server (Simulator auf diesem Rechner)
                        "devices" => app.open_devices(&cc.egui_ctx),
                        "takeover" => app.dialogs.push(Dialog::Takeover(Box::new(TakeoverDlg::new(true, Some("C:/Demo/RemoteManager/vault.rmv".into()))))),
                        "defaults" => app.dialogs.push(Dialog::Defaults(Box::new(DefaultsEditor::new(&data)))),
                        "updates" => app.open_defaults(TAB_RUSTDESK + 1),
                        "claude" => app.dialogs.push(Dialog::Ki(Box::default())),
                        "onedrive" => app.dialogs.push(Dialog::OdConnect(Box::new(OdConnect::new(false, None)))),
                        "nextcloud" => app.dialogs.push(Dialog::NcConnect(Box::new(NcConnect::new(false)))),
                        "confirm" => app.dialogs.push(Dialog::Confirm { text: "„DC01 – Domänencontroller“ löschen?\n\nZugangsdaten bleiben erhalten.".into(), action: Action::DeleteConnections(Vec::new()) }),
                        "offen" => app.dialogs.push(Dialog::AlreadyOpen { name: "DC01 – Domänencontroller".into(), action: rustdesk::Action::Control }),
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
                            Cloud::Nextcloud => app.nc = Some(nextcloud::Config { server: "https://cloud.example".into(), user: "demo".into(), remote_path: "RemoteManagerIntegriert/vault-integriert.rmv".into(), ..Default::default() }),
                            Cloud::OneDrive => {
                                let file = app.vault_path.with_file_name("onedrive-demo.rmv").display().to_string();
                                app.od = Some(onedrive::Config { file, ..Default::default() });
                            }
                        }
                        app.sync[idx(cloud)] = SyncState { status: text, last: Some(Instant::now()), ..Default::default() };
                    }
                } else if dialog == "takeover" {
                    app.dialogs.push(Dialog::Takeover(Box::new(TakeoverDlg::for_new_vault(Some("C:/Demo/RemoteManager/vault.rmv".into()), true))));
                } else if dialog == "takeovernc" {
                    app.dialogs.push(Dialog::Takeover(Box::new(TakeoverDlg::downloaded("Nextcloud: RemoteManager/vault.rmv".into(), String::new(), true))));
                } else if dialog == "onedrive" {
                    app.dialogs.push(Dialog::OdConnect(Box::new(OdConnect::new(true, None))));
                }
                Ok(Box::new(Gallery { app, script, frame: 0, out: std::env::var_os("RM_GALLERY_OUT").map(PathBuf::from) }))
            }),
        );
    }
}
