//! Hauptfenster: Sperrbildschirm, Werkzeugleiste, gruppierte Verbindungsliste, Statuszeile.

use crate::dialogs::*;
use crate::widgets::*;
use eframe::egui::{self, RichText};
use egui_extras::{Column, TableBuilder};
use rmcore::launch::{Job, Launcher, Msg};
use rmcore::model::*;
use rmcore::options::Resolved;
use rmcore::vault::{Vault, VaultError};
use std::collections::BTreeSet;
use std::path::PathBuf;
use std::sync::mpsc::{channel, Receiver, Sender};
use std::time::{Duration, Instant};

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
    notify: rmcore::launch::Notify,
    // Nextcloud-Abgleich
    nc: Option<rmcore::nextcloud::Config>,
    sync_tx: Sender<rmcore::sync::Outcome>,
    sync_rx: Receiver<rmcore::sync::Outcome>,
    sync_busy: bool,
    sync_due: Option<Instant>,
    last_sync: Option<Instant>,
    edits_during_sync: bool,
    sync_status: String,
    was_focused: bool,
    look: Look,
    frame_theme_refreshed: bool,
}

impl App {
    pub fn new(cc: &eframe::CreationContext<'_>, vault_path: PathBuf) -> Self {
        let (tx, rx) = channel();
        let ctx = cc.egui_ctx.clone();
        let notify: rmcore::launch::Notify = std::sync::Arc::new(move || ctx.request_repaint());
        let (sync_tx, sync_rx) = channel();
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
            notify,
            nc: None,
            sync_tx,
            sync_rx,
            sync_busy: false,
            sync_due: None,
            last_sync: None,
            edits_during_sync: false,
            sync_status: String::new(),
            was_focused: true,
            look: Look::load(),
            frame_theme_refreshed: false,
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

    fn save(&mut self) {
        if let Some(v) = &self.vault {
            if let Err(e) = v.save() {
                self.dialogs.push(Dialog::Message { title: "Speichern fehlgeschlagen".into(), text: e.to_string() });
                return;
            }
            self.mark_pending();
        }
    }

    // ---------------- Nextcloud-Abgleich ----------------

    fn after_unlock(&mut self) {
        self.nc = rmcore::nextcloud::Config::load(&self.vault_path);
        if self.nc.is_some() {
            self.sync_due = Some(Instant::now());
        }
    }

    /// Lokale Änderung: in ~2 s hochladen
    fn mark_pending(&mut self) {
        if let Some(cfg) = &mut self.nc {
            cfg.pending = true;
            let _ = cfg.save(&self.vault_path);
            if self.sync_busy {
                self.edits_during_sync = true;
            }
            self.sync_due = Some(Instant::now() + Duration::from_secs(2));
        }
    }

    fn start_sync(&mut self, master_password: Option<String>) {
        let (Some(cfg), Some(v)) = (self.nc.clone(), self.vault.as_ref()) else { return };
        if self.sync_busy {
            return;
        }
        let Some(app_pw) = rmcore::nextcloud::load_password(&self.vault_path) else {
            self.sync_status = "Nextcloud: App-Passwort fehlt – bitte „Nextcloud verbinden“ erneut ausführen".into();
            self.sync_due = None;
            return;
        };
        self.sync_busy = true;
        self.sync_due = None;
        self.edits_during_sync = false;
        self.sync_status = "Nextcloud: gleiche ab …".into();
        let snap = v.snapshot();
        let (tx, notify) = (self.sync_tx.clone(), self.notify.clone());
        std::thread::spawn(move || {
            let o = rmcore::sync::run(&snap, &cfg, &app_pw, master_password.as_deref());
            let _ = tx.send(o);
            notify();
        });
    }

    fn on_sync(&mut self, o: rmcore::sync::Outcome) {
        use rmcore::sync::Outcome as S;
        self.sync_busy = false;
        self.last_sync = Some(Instant::now());
        match o {
            S::Done { data, key, etag, uploaded } => {
                if let Some(v) = self.vault.as_mut() {
                    let new_key = key.is_some();
                    if let Some(k) = key {
                        v.adopt_key(&k);
                    }
                    if let Some(d) = data {
                        v.data = rmcore::merge::merge(&v.data, &d);
                    }
                    let _ = v.save();
                    if new_key && rmcore::vault::auto_unlock_enabled(&self.vault_path) {
                        let _ = v.set_auto_unlock(true);
                    }
                }
                if let Some(cfg) = &mut self.nc {
                    cfg.etag = etag;
                    cfg.pending = self.edits_during_sync;
                    let _ = cfg.save(&self.vault_path);
                }
                if self.edits_during_sync {
                    self.sync_due = Some(Instant::now() + Duration::from_secs(2));
                }
                self.sync_status = format!("Nextcloud: abgeglichen {}{}", chrono::Local::now().format("%H:%M"), if uploaded { " ⬆" } else { "" });
            }
            S::NeedPassword => self.dialogs.push(Dialog::SyncPassword { pw: String::new(), error: String::new() }),
            S::Error(e) => self.sync_status = format!("Nextcloud: {e}"),
        }
    }

    fn sync_tick(&mut self, ctx: &egui::Context) {
        while let Ok(o) = self.sync_rx.try_recv() {
            self.on_sync(o);
        }
        if self.vault.is_none() || self.nc.is_none() {
            return;
        }
        // beim Zurückkehren ins Fenster abgleichen, wenn der letzte Abgleich > 2 min her ist
        let focused = ctx.input(|i| i.viewport().focused.unwrap_or(true));
        if focused && !self.was_focused && self.last_sync.is_none_or(|t| t.elapsed() > Duration::from_secs(120)) && self.sync_due.is_none() {
            self.sync_due = Some(Instant::now());
        }
        self.was_focused = focused;
        if let Some(due) = self.sync_due {
            if Instant::now() >= due {
                if !self.sync_busy && !matches!(self.dialogs.last(), Some(Dialog::SyncPassword { .. })) {
                    self.start_sync(None);
                }
            } else {
                ctx.request_repaint_after(due.saturating_duration_since(Instant::now()));
            }
        }
    }

    /// Verknüpfte Schlüsseldateien in den Tresor holen (beim Nextcloud-Verbinden)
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

    fn message(&mut self, title: &str, text: impl Into<String>) {
        self.dialogs.push(Dialog::Message { title: title.into(), text: text.into() });
    }

    // ---------------- Sperrbildschirm ----------------

    fn lock_screen(&mut self, ui: &mut egui::Ui) {
        egui::CentralPanel::default_margins().show(ui, |ui| {
            ui.vertical_centered(|ui| {
                ui.add_space((ui.available_height() / 2.0 - 170.0).max(10.0));
                ui.set_max_width(460.0);
                let create = self.lock.mode == LockMode::Create;
                ui.heading(if create { "Neuen Tresor anlegen" } else { "Tresor entsperren" });
                ui.add_space(6.0);
                if create {
                    hint(ui, "Alle Verbindungen und Zugangsdaten werden mit diesem Master-Passwort verschlüsselt (AES-256, PBKDF2 mit 600.000 Runden). Ohne das Passwort lassen sich die Daten nicht wiederherstellen.");
                }
                ui.add_space(8.0);
                let r = ui.add(egui::TextEdit::singleline(&mut self.lock.pw).password(true).hint_text("Master-Passwort").desired_width(320.0));
                if !r.has_focus() && ui.memory(|m| m.focused().is_none()) {
                    r.request_focus();
                }
                let mut submit = r.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
                if create {
                    let r2 = ui.add(egui::TextEdit::singleline(&mut self.lock.pw2).password(true).hint_text("Wiederholen").desired_width(320.0));
                    submit = r2.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
                }
                ui.add_space(6.0);
                ui.checkbox(&mut self.lock.remember, if cfg!(windows) { "Auf diesem PC automatisch entsperren (Windows-Konto)" } else { "Automatisch entsperren (KWallet / Secret Service)" });
                hint(ui, "Der Schlüssel wird dann an dein Benutzerkonto gebunden gespeichert. Auf anderen Rechnern bleibt das Master-Passwort nötig.");
                ui.add_space(6.0);
                if ui.button(RichText::new(if create { "Tresor anlegen" } else { "Entsperren" }).strong()).clicked() {
                    submit = true;
                }
                if create {
                    ui.add_space(4.0);
                    if ui.button("Vorhandenen Tresor aus Nextcloud laden …").clicked() {
                        self.dialogs.push(Dialog::NcConnect(Box::new(NcConnect::new(true))));
                    }
                }
                if !self.lock.error.is_empty() {
                    ui.colored_label(err_color(ui), &self.lock.error);
                }
                ui.add_space(10.0);
                hint(ui, &format!("Tresor: {}", self.vault_path.display()));
                ui.add_space(14.0);
                self.look_controls(ui);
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
            ui.label("Darstellung:");
            ui.selectable_value(&mut self.look.theme, egui::ThemePreference::Light, "☀ Hell");
            ui.selectable_value(&mut self.look.theme, egui::ThemePreference::Dark, "🌙 Dunkel");
            ui.selectable_value(&mut self.look.theme, egui::ThemePreference::System, "Wie das System");
        });
        ui.horizontal(|ui| {
            ui.label("Schrift:");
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

    // ---------------- Liste ----------------

    fn filtered(&self) -> Vec<Connection> {
        let d = &self.vault.as_ref().unwrap().data;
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
                    4 => c.last_used.clone(),
                    5 => c.notes.clone(),
                    _ => c.name.clone(),
                }
                .to_lowercase()
            };
            let r = key(a).cmp(&key(b)).then_with(|| a.name.to_lowercase().cmp(&b.name.to_lowercase()));
            if self.sort_desc { r.reverse() } else { r }
        });
        // Ordner: alphabetisch, „Ohne Ordner“ zuletzt
        list.sort_by_key(|c| (c.group.is_empty(), c.group.to_lowercase()));
        list
    }

    fn main_screen(&mut self, ui: &mut egui::Ui) {
        let ctx = ui.ctx().clone();
        egui::Panel::top("toolbar").show(ui, |ui| {
            ui.add_space(4.0);
            ui.horizontal(|ui| self.toolbar(ui));
            ui.add_space(4.0);
        });
        egui::Panel::bottom("status").show(ui, |ui| {
            ui.horizontal(|ui| {
                let d = &self.vault.as_ref().unwrap().data;
                let rdp = d.connections.iter().filter(|c| c.is_rdp()).count();
                let text = if self.status.is_empty() {
                    format!("{} Verbindungen ({} RDP, {} SSH) · {} Zugangsdaten", d.connections.len(), rdp, d.connections.len() - rdp, d.credentials.len())
                } else {
                    self.status.clone()
                };
                ui.label(text);
                if !self.sync_status.is_empty() {
                    ui.separator();
                    let err = !self.sync_status.contains("abgeglichen") && !self.sync_status.contains("gleiche ab");
                    ui.label(RichText::new(&self.sync_status).color(if err { err_color(ui) } else { muted(ui) }));
                }
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    let auto = rmcore::vault::auto_unlock_enabled(&self.vault_path);
                    ui.label(RichText::new(format!("{}Tresor: {}", if auto { "Automatisch entsperrt · " } else { "" }, self.vault_path.display())).small().color(muted(ui)));
                });
            });
        });
        egui::Panel::left("folders").resizable(true).default_size(230.0).show(ui, |ui| {
            egui::ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| self.folder_tree(ui));
        });
        egui::CentralPanel::default_margins().show(ui, |ui| {
            if self.vault.as_ref().unwrap().data.connections.is_empty() {
                ui.centered_and_justified(|ui| {
                    ui.label(RichText::new("Noch keine Verbindungen.\n\nMit „Neu RDP“ / „Neu SSH“ anlegen – oder über „Mehr“ › „Aus mRemoteNG importieren“ übernehmen.").color(muted(ui)));
                });
                return;
            }
            self.table(ui);
        });
        self.shortcuts(&ctx);
    }

    fn folder_tree(&mut self, ui: &mut egui::Ui) {
        let data = &self.vault.as_ref().unwrap().data;
        let folders = data.all_folders();
        let counts: std::collections::HashMap<String, usize> =
            folders.iter().map(|f| (f.clone(), data.connections.iter().filter(|c| in_folder(&normalize_folder(&c.group), f)).count())).collect();
        let total = data.connections.len();
        let mut action: Option<(&'static str, String)> = None;
        ui.add_space(4.0);
        let r = ui.selectable_label(self.selected_folder.is_empty(), RichText::new(format!("Alle Verbindungen ({total})")).strong());
        if r.clicked() {
            self.selected_folder.clear();
        }
        r.context_menu(|ui| {
            if ui.button("Neuer Ordner …").clicked() {
                action = Some(("new", String::new()));
                ui.close();
            }
        });
        fn node(ui: &mut egui::Ui, path: &str, folders: &[String], counts: &std::collections::HashMap<String, usize>, selected: &mut String, action: &mut Option<(&'static str, String)>) {
            let name = path.rsplit(" / ").next().unwrap_or(path);
            let children: Vec<&String> = folders.iter().filter(|f| f.strip_prefix(&format!("{path} / ")).is_some_and(|rest| !rest.contains(" / "))).collect();
            let label = |ui: &mut egui::Ui, selected: &mut String, action: &mut Option<(&'static str, String)>| {
                let r = ui.selectable_label(selected == path, format!("📁 {name} ({})", counts.get(path).copied().unwrap_or(0)));
                if r.clicked() {
                    *selected = path.to_string();
                }
                r.context_menu(|ui| {
                    for (label, act) in [("Neuer Unterordner …", "new"), ("Umbenennen / verschieben …", "rename"), ("Löschen", "delete")] {
                        if ui.button(label).clicked() {
                            *action = Some((act, path.to_string()));
                            ui.close();
                        }
                    }
                });
            };
            if children.is_empty() {
                ui.horizontal(|ui| {
                    ui.add_space(18.0);
                    label(ui, selected, action);
                });
            } else {
                let id = ui.make_persistent_id(("folder", path));
                egui::collapsing_header::CollapsingState::load_with_default_open(ui.ctx(), id, true)
                    .show_header(ui, |ui| label(ui, selected, action))
                    .body(|ui| {
                        for c in children {
                            node(ui, c, folders, counts, selected, action);
                        }
                    });
            }
        }
        for top in folders.iter().filter(|f| !f.contains(" / ")) {
            node(ui, top, &folders, &counts, &mut self.selected_folder, &mut action);
        }
        let without = data.connections.iter().filter(|c| normalize_folder(&c.group).is_empty()).count();
        if without > 0 && !folders.is_empty() {
            ui.add_space(6.0);
            ui.label(RichText::new(format!("Ohne Ordner: {without}")).small().color(muted(ui)));
        }
        match action {
            Some(("new", parent)) => self.dialogs.push(Dialog::Input {
                title: "Neuer Ordner".into(),
                label: if parent.is_empty() { "Name des Ordners (Unterordner mit „/“, z. B. Firma Muster / Domaincontroller):".into() } else { format!("Neuer Unterordner in „{parent}“:") },
                value: String::new(),
                kind: InputKind::NewFolder { parent },
                error: String::new(),
            }),
            Some(("rename", old)) => self.dialogs.push(Dialog::Input {
                title: "Ordner umbenennen / verschieben".into(),
                label: "Neuer vollständiger Pfad (Ebenen mit „/“ trennen):".into(),
                value: old.clone(),
                kind: InputKind::RenameFolder { old },
                error: String::new(),
            }),
            Some(("delete", path)) => {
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
            _ => {}
        }
    }

    fn toolbar(&mut self, ui: &mut egui::Ui) {
        if ui.button(RichText::new("▶ Verbinden").strong()).on_hover_text("Ausgewählte Verbindung(en) öffnen (Enter)").clicked() {
            self.connect_selected(None);
        }
        ui.separator();
        if ui.button("Neu RDP").on_hover_text("Strg+N").clicked() {
            self.new_connection(RDP);
        }
        if ui.button("Neuer Ordner").clicked() {
            let parent = self.selected_folder.clone();
            self.dialogs.push(Dialog::Input {
                title: "Neuer Ordner".into(),
                label: if parent.is_empty() { "Name des Ordners (Unterordner mit „/“, z. B. Firma Muster / Domaincontroller):".into() } else { format!("Neuer Unterordner in „{parent}“:") },
                value: String::new(),
                kind: InputKind::NewFolder { parent },
                error: String::new(),
            });
        }
        if ui.button("Neu SSH").on_hover_text("Strg+Umschalt+N").clicked() {
            self.new_connection(SSH);
        }
        if ui.button("Bearbeiten").on_hover_text("F2").clicked() {
            self.edit_selected();
        }
        if ui.button("Duplizieren").on_hover_text("Strg+D").clicked() {
            self.duplicate_selected();
        }
        if ui.button("Löschen").on_hover_text("Entf").clicked() {
            self.delete_selected();
        }
        ui.separator();
        if ui.button("Zugangsdaten").clicked() {
            let e = CredEditor::new(&self.vault.as_ref().unwrap().data, None, false);
            self.dialogs.push(Dialog::Credentials(Box::new(e)));
        }
        if ui.button("Standard-Einstellungen").clicked() {
            let e = DefaultsEditor::new(&self.vault.as_ref().unwrap().data);
            self.dialogs.push(Dialog::Defaults(Box::new(e)));
        }
        ui.menu_button("Mehr", |ui| {
            if self.nc.is_none() {
                if ui.button("☁ Nextcloud verbinden …").clicked() {
                    self.dialogs.push(Dialog::NcConnect(Box::new(NcConnect::new(false))));
                    ui.close();
                }
            } else {
                if ui.add_enabled(!self.sync_busy, egui::Button::new("☁ Jetzt mit Nextcloud abgleichen")).clicked() {
                    self.start_sync(None);
                    ui.close();
                }
                if ui.button("Nextcloud trennen …").clicked() {
                    self.dialogs.push(Dialog::Confirm {
                        text: "Verbindung zur Nextcloud trennen?\n\nDer Tresor bleibt lokal und in der Nextcloud erhalten; das App-Passwort wird auf diesem Rechner gelöscht.".into(),
                        yes: "Trennen".into(),
                        action: Action::NcDisconnect,
                    });
                    ui.close();
                }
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
                    self.dialogs.push(Dialog::Confirm {
                        text: "Tresor beim Start automatisch über dein Benutzerkonto entsperren?\n\nWer an diesem Rechner als du angemeldet ist, kommt dann ohne Master-Passwort an die Zugangsdaten.".into(),
                        yes: "Ja, aktivieren".into(),
                        action: Action::EnableAutoUnlock,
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
                    "Remote Manager {} (Rust)\n\nVerwaltet RDP- und SSH-Verbindungen und startet echte Sitzungen ({}).\n\nTresor: {}\nVerschlüsselung: AES-256-CBC + HMAC-SHA256, PBKDF2-HMAC-SHA256 (600.000 Runden) – kompatibel zur Windows-Version (C#).",
                    env!("CARGO_PKG_VERSION"),
                    if cfg!(windows) { "mstsc, OpenSSH im Windows Terminal" } else { "FreeRDP, OpenSSH in Konsole" },
                    self.vault_path.display()
                );
                self.message("Info", text);
                ui.close();
            }
        });
        if ui.button("🔒 Sperren").on_hover_text("Strg+L").clicked() {
            self.lock_vault();
        }
        let dark = ui.visuals().dark_mode;
        if ui.button(if dark { "☀" } else { "🌙" }).on_hover_text(if dark { "Helle Darstellung" } else { "Dunkle Darstellung" }).clicked() {
            self.look.theme = if dark { egui::ThemePreference::Light } else { egui::ThemePreference::Dark };
            self.look.apply(ui.ctx());
            self.look.save();
        }
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            let r = ui.add(egui::TextEdit::singleline(&mut self.search).hint_text("Suchen: Name, Host, Ordner …  (Strg+F)").desired_width(260.0));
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
        });
    }

    fn table(&mut self, ui: &mut egui::Ui) {
        let list = self.filtered();
        let data = self.vault.as_ref().unwrap().data.clone();
        let mut clicked: Option<(String, egui::Modifiers)> = None;
        let mut double: Option<String> = None;
        let mut menu_action: Option<(String, &'static str, Option<Credential>)> = None;
        let mut move_to: Option<(String, String)> = None;
        let titles = ["Name", "Host", "Typ", "Anmeldung", "Zuletzt verbunden", "Notizen"];
        let mut sort_click: Option<usize> = None;

        // Zeilen inkl. Ordner-Überschriften
        let mut rows: Vec<Option<&Connection>> = Vec::new();
        let mut group_names: Vec<String> = Vec::new();
        let mut last: Option<String> = None;
        for c in &list {
            if last.as_deref() != Some(c.group.as_str()) {
                rows.push(None);
                group_names.push(if c.group.is_empty() { "Ohne Ordner".into() } else { c.group.clone() });
                last = Some(c.group.clone());
            }
            rows.push(Some(c));
        }
        let mut header_idx: Vec<usize> = Vec::new();
        for (i, r) in rows.iter().enumerate() {
            if r.is_none() {
                header_idx.push(i);
            }
        }

        // Texte in den Zeilen nicht markierbar – sonst fängt der Text Klick und Doppelklick ab (Doppelklick markiert dann ein Wort,
        // statt zu verbinden)
        ui.style_mut().interaction.selectable_labels = false;
        TableBuilder::new(ui)
            .striped(true)
            .sense(egui::Sense::click())
            .resizable(true)
            .cell_layout(egui::Layout::left_to_right(egui::Align::Center))
            .column(Column::initial(230.0).at_least(80.0))
            .column(Column::initial(200.0).at_least(60.0))
            .column(Column::initial(48.0).at_least(40.0))
            .column(Column::initial(230.0).at_least(60.0))
            .column(Column::initial(130.0).at_least(60.0))
            .column(Column::remainder())
            .header(22.0, |mut header| {
                for (i, t) in titles.iter().enumerate() {
                    header.col(|ui| {
                        let arrow = if self.sort_col == i { if self.sort_desc { " ⏷" } else { " ⏶" } } else { "" };
                        if ui.add(egui::Label::new(RichText::new(format!("{t}{arrow}")).strong()).sense(egui::Sense::click())).clicked() {
                            sort_click = Some(i);
                        }
                    });
                }
            })
            .body(|body| {
                body.rows(22.0, rows.len(), |mut row| {
                    let idx = row.index();
                    match rows[idx] {
                        None => {
                            let g = header_idx.iter().position(|&h| h == idx).map(|p| group_names[p].clone()).unwrap_or_default();
                            row.col(|ui| {
                                ui.label(RichText::new(g).strong().color(accent(ui)));
                            });
                            for _ in 0..5 {
                                row.col(|_| {});
                            }
                        }
                        Some(c) => {
                            row.set_selected(self.selected.contains(&c.id));
                            let cred = data.resolve_credential(c);
                            let cred_text = if c.credential_id == CRED_NONE {
                                "(nachfragen)".to_string()
                            } else {
                                match cred {
                                    None => "(keine)".into(),
                                    Some(x) => x.display_name() + if c.credential_id == CRED_DEFAULT { "  · Standard" } else { "" },
                                }
                            };
                            row.col(|ui| {
                                ui.label(&c.name);
                            });
                            row.col(|ui| {
                                ui.label(c.host_display());
                            });
                            row.col(|ui| {
                                let color = kind_color(ui, c.is_rdp());
                                ui.label(RichText::new(&c.kind).strong().color(color));
                            });
                            row.col(|ui| {
                                ui.label(cred_text);
                            });
                            row.col(|ui| {
                                ui.label(c.last_used_display());
                            });
                            row.col(|ui| {
                                ui.label(c.notes.replace('\n', " "));
                            });
                            let resp = row.response();
                            if resp.double_clicked() {
                                double = Some(c.id.clone());
                            } else if resp.clicked() {
                                clicked = Some((c.id.clone(), resp.ctx.input(|i| i.modifiers)));
                            }
                            if resp.secondary_clicked() && !self.selected.contains(&c.id) {
                                clicked = Some((c.id.clone(), egui::Modifiers::NONE));
                            }
                            resp.context_menu(|ui| {
                                if ui.button(RichText::new("Verbinden").strong()).clicked() {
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
                                for (label, act) in [("Bearbeiten …", "edit"), ("Duplizieren", "dup"), ("Löschen", "delete")] {
                                    if ui.button(label).clicked() {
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
        let data = &self.vault.as_ref().unwrap().data;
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
        let now = now_utc();
        let ids: Vec<String> = self.selected.iter().cloned().collect();
        for k in self.vault.as_mut().unwrap().data.connections.iter_mut().filter(|k| ids.contains(&k.id)) {
            k.group = target.clone();
            k.modified = now.clone();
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
        let data = &self.vault.as_ref().unwrap().data;
        let what = if ids.len() == 1 {
            data.connections.iter().find(|c| c.id == ids[0]).map(|c| format!("„{}“", c.name)).unwrap_or_default()
        } else {
            format!("{} Verbindungen", ids.len())
        };
        self.dialogs.push(Dialog::Confirm { text: format!("{what} löschen?\n\nZugangsdaten bleiben erhalten."), yes: "Löschen".into(), action: Action::DeleteConnections(ids) });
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
            let opts = Resolved::new(&v.data, &c);
            #[cfg(windows)]
            {
                let passes = c.is_rdp() && opts.get("logon") == "normal" && cred.as_ref().is_some_and(|x| !x.password.is_empty());
                let target = format!("TERMSRV/{}", c.host.trim());
                if passes {
                    if let Some(existing) = rmcore::platform::cred_read(&target, rmcore::platform::TYPE_DOMAIN_PASSWORD) {
                        match decision.take() {
                            None => {
                                self.dialogs.push(Dialog::WinCredConflict { host: c.host.clone(), user: existing.user });
                                return;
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
            let v = self.vault.as_mut().unwrap();
            if let Some(stored) = v.data.connections.iter_mut().find(|x| x.id == id) {
                stored.touch();
            }
            self.status = format!("Starte {} „{}“ …", c.kind, c.name);
            self.launcher.start(Job { conn: c, cred, opts, cleanup: v.data.credential_cleanup.clone(), launch_mode: v.data.rdp_launch_mode.clone() });
        }
        let _ = decision;
        self.save();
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
        self.clear_pending_clipboard();
        self.save();
        self.vault = None;
        self.dialogs.clear();
        self.selected.clear();
        self.lock = LockScreen { mode: LockMode::Unlock, pw: String::new(), pw2: String::new(), remember: rmcore::vault::auto_unlock_enabled(&self.vault_path), error: String::new() };
    }

    fn shortcuts(&mut self, ctx: &egui::Context) {
        if !self.dialogs.is_empty() {
            return;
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
        if find {
            self.focus_search = true;
        }
        if new_rdp {
            self.new_connection(RDP);
        }
        if new_ssh {
            self.new_connection(SSH);
        }
        if lock {
            self.lock_vault();
            return;
        }
        if typing {
            return;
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
    }

    // ---------------- Dialog-Ergebnisse ----------------

    fn handle(&mut self, out: Outcome) {
        match out {
            Outcome::Keep => {}
            Outcome::Close => {
                self.dialogs.pop();
                self.pending_connect.clear();
            }
            Outcome::SaveConnection { mut conn, is_new, connect } => {
                self.dialogs.pop();
                conn.modified = now_utc();
                let v = self.vault.as_mut().unwrap();
                match v.data.connections.iter_mut().find(|c| c.id == conn.id) {
                    Some(existing) if !is_new => *existing = conn.clone(),
                    _ => v.data.connections.push(conn.clone()),
                }
                self.save();
                self.selected.clear();
                self.selected.insert(conn.id.clone());
                if connect {
                    self.connect_selected(None);
                }
            }
            Outcome::OpenCredentials { select } => {
                let e = CredEditor::new(&self.vault.as_ref().unwrap().data, select.as_deref(), select.is_none() && self.vault.as_ref().unwrap().data.credentials.is_empty());
                self.dialogs.push(Dialog::Credentials(Box::new(e)));
            }
            Outcome::ApplyCredentials { creds, selected } => {
                self.dialogs.pop();
                let v = self.vault.as_mut().unwrap();
                // Änderungszeit nur für tatsächlich geänderte Anmeldungen, Löschmarken für entfernte
                let now = now_utc();
                let mut creds = creds;
                for c in &mut creds {
                    match v.data.credentials.iter().find(|o| o.id == c.id) {
                        Some(old) if old.same_content(c) => c.modified = old.modified.clone(),
                        _ => c.modified = now.clone(),
                    }
                }
                let removed: Vec<String> = v.data.credentials.iter().filter(|o| !creds.iter().any(|c| c.id == o.id)).map(|o| o.id.clone()).collect();
                for id in removed {
                    v.data.tombstone(&id);
                }
                v.data.credentials = creds;
                v.data.fix_credential_refs();
                if let (Some(Dialog::Connection(e)), Some(sel)) = (self.dialogs.last_mut(), selected) {
                    e.conn.credential_id = sel;
                }
                self.save();
            }
            Outcome::ApplyDefaults(e) => {
                self.dialogs.pop();
                let v = self.vault.as_mut().unwrap();
                let changed = v.data.rdp_defaults != e.rdp
                    || v.data.ssh_defaults != e.ssh
                    || v.data.default_rdp_credential_id != e.rdp_cred
                    || v.data.default_ssh_credential_id != e.ssh_cred
                    || v.data.credential_cleanup != e.cleanup
                    || v.data.rdp_launch_mode != e.launch;
                if changed {
                    v.data.settings_modified = now_utc();
                }
                v.data.rdp_defaults = e.rdp.clone();
                v.data.ssh_defaults = e.ssh.clone();
                v.data.default_rdp_credential_id = e.rdp_cred.clone();
                v.data.default_ssh_credential_id = e.ssh_cred.clone();
                v.data.credential_cleanup = e.cleanup.clone();
                v.data.rdp_launch_mode = e.launch.clone();
                self.save();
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
                    if let Some(Dialog::ChangePassword { error, .. }) = self.dialogs.last_mut() {
                        *error = "Das aktuelle Passwort stimmt nicht.".into();
                    }
                    return;
                }
                let r = v.change_password(&new);
                self.dialogs.pop();
                match r {
                    Ok(()) => self.message("Master-Passwort", "Master-Passwort geändert."),
                    Err(e) => self.message("Fehler", e.to_string()),
                }
            }
            Outcome::Confirmed(action) => {
                self.dialogs.pop();
                match action {
                    Action::DeleteConnections(ids) => {
                        let v = self.vault.as_mut().unwrap();
                        v.data.delete_connections(&ids);
                        self.selected.clear();
                        self.save();
                    }
                    Action::NcDisconnect => {
                        rmcore::nextcloud::Config::remove(&self.vault_path);
                        self.nc = None;
                        self.sync_due = None;
                        self.sync_status = "Nextcloud getrennt".into();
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
                let ok = self.vault.as_ref().is_some_and(|v| v.verify_password(&master_password));
                if !ok {
                    if let Some(Dialog::NcConnect(e)) = self.dialogs.last_mut() {
                        e.error = "Das Master-Passwort stimmt nicht.".into();
                    }
                    return;
                }
                if let Err(e) = rmcore::nextcloud::store_password(&self.vault_path, &app_password).and_then(|_| cfg.save(&self.vault_path).map_err(|e| e.to_string())) {
                    if let Some(Dialog::NcConnect(d)) = self.dialogs.last_mut() {
                        d.error = e;
                    }
                    return;
                }
                self.dialogs.pop();
                self.nc = Some(cfg);
                let errors = if import_keys { self.take_all_key_files() } else { Vec::new() };
                self.save();
                self.sync_due = None;
                self.start_sync(None);
                let mut text = "Nextcloud verbunden. Der Tresor wird jetzt abgeglichen (Status unten in der Statuszeile).".to_string();
                if !errors.is_empty() {
                    text += &format!("\n\nNicht übernommene Schlüssel:\n  {}", errors.join("\n  "));
                }
                self.message("Nextcloud", text);
            }
            Outcome::NcDownload { mut cfg, app_password } => {
                match rmcore::nextcloud::get(&cfg, &app_password) {
                    Ok(Some((bytes, etag))) => {
                        let text = String::from_utf8(bytes).unwrap_or_default();
                        match Vault::install_file(&self.vault_path, &text) {
                            Ok(()) => {
                                cfg.etag = etag;
                                cfg.pending = false;
                                let r = rmcore::nextcloud::store_password(&self.vault_path, &app_password).and_then(|_| cfg.save(&self.vault_path).map_err(|e| e.to_string()));
                                self.dialogs.pop();
                                self.lock.mode = LockMode::Unlock;
                                match r {
                                    Ok(()) => self.message("Nextcloud", "Tresor geladen. Bitte jetzt mit dem Master-Passwort entsperren."),
                                    Err(e) => self.message("Nextcloud", format!("Tresor geladen, aber die Verbindung konnte nicht gespeichert werden: {e}")),
                                }
                            }
                            Err(e) => {
                                if let Some(Dialog::NcConnect(d)) = self.dialogs.last_mut() {
                                    d.error = format!("Die Datei ist kein gültiger Tresor: {e}");
                                }
                            }
                        }
                    }
                    Ok(None) => {
                        if let Some(Dialog::NcConnect(d)) = self.dialogs.last_mut() {
                            d.error = "Unter diesem Pfad liegt in der Nextcloud noch kein Tresor.".into();
                        }
                    }
                    Err(e) => {
                        if let Some(Dialog::NcConnect(d)) = self.dialogs.last_mut() {
                            d.error = e;
                        }
                    }
                }
            }
            Outcome::SyncPassword(pw) => {
                self.dialogs.pop();
                self.start_sync(Some(pw));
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
                        self.selected_folder = path;
                    }
                    InputKind::RenameFolder { old } => {
                        let new = normalize_folder(&value);
                        if new.is_empty() {
                            return;
                        }
                        if in_folder(&new, &old) && new != old {
                            if let Some(Dialog::Input { error, .. }) = self.dialogs.last_mut() {
                                *error = "Ein Ordner kann nicht in sich selbst verschoben werden.".into();
                            }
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
        while let Ok(m) = self.rx.try_recv() {
            match m {
                Msg::Status(s) => self.status = s,
                Msg::Error(e) => self.message("Start fehlgeschlagen", e),
            }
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
        self.sync_tick(&ctx);
        if self.vault.is_none() {
            self.lock_screen(ui);
            // Dialoge ohne Tresor (Nextcloud laden, Meldungen)
            if !self.dialogs.is_empty() {
                let path = self.vault_path.display().to_string();
                let out = self.dialogs.last_mut().unwrap().show(&ctx, &VaultData::default(), &path);
                self.handle(out);
            }
            return;
        }
        self.main_screen(ui);
        if !self.dialogs.is_empty() {
            let path = self.vault_path.display().to_string();
            let data = self.vault.as_ref().unwrap().data.clone();
            let out = self.dialogs.last_mut().unwrap().show(&ctx, &data, &path);
            self.handle(out);
        }
        // Kein regelmäßiges Neuzeichnen: Hintergrund-Threads wecken die Oberfläche selbst (Launcher-Notify)
    }

    fn on_exit(&mut self, _gl: Option<&eframe::glow::Context>) {
        self.clear_pending_clipboard();
        self.save();
    }
}
