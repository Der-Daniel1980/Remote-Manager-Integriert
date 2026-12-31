//! Dialoge (modal): Verbindung, Zugangsdaten, Standard-Einstellungen, mRemoteNG-Import, Nextcloud/OneDrive verbinden,
//! Passwort ändern, Rückfragen. Die Dialoge der Passwortmanager stehen in pmui.rs.

use crate::pmui::{PmNext, PmPicker, PmSettings, PmUnlock};
use crate::rdpui::RdpAsk;
use crate::rdui::{DeviceDlg, TakeoverDlg};
use crate::widgets::*;
use eframe::egui::{self, RichText};
use rmcore::model::*;
use rmcore::onedrive;
use rmcore::options;
use rmcore::pm::{self, Provider};
use rmcore::update::Updater;
use rmcore::{fassung, rdserver, rustdesk};
use std::path::PathBuf;
use std::process::Command;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use zeroize::Zeroizing;

/// Abgleichsziel
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Cloud {
    Nextcloud,
    OneDrive,
}

impl Cloud {
    pub const ALL: [Cloud; 2] = [Cloud::Nextcloud, Cloud::OneDrive];

    pub fn label(self) -> &'static str {
        match self {
            Cloud::Nextcloud => "Nextcloud",
            Cloud::OneDrive => "OneDrive",
        }
    }

    /// „in der Nextcloud“ / „in OneDrive“
    pub fn place(self) -> &'static str {
        match self {
            Cloud::Nextcloud => "in der Nextcloud",
            Cloud::OneDrive => "in OneDrive",
        }
    }
}

pub enum Outcome {
    Keep,
    Close,
    /// `original`: Stand beim Öffnen des Dialogs – nur was der Benutzer demgegenüber geändert hat, wird übernommen
    SaveConnection { conn: Connection, original: Connection, is_new: bool, connect: bool },
    OpenCredentials { select: Option<String> },
    /// `original`: Stand beim Öffnen des Dialogs – nur was der Benutzer demgegenüber geändert hat, wird übernommen
    ApplyCredentials { creds: Vec<Credential>, original: Vec<Credential>, selected: Option<String> },
    ApplyDefaults(Box<DefaultsEditor>),
    Import { path: PathBuf, take_rdp: bool },
    ChangePassword { current: String, new: String },
    Confirmed(Action),
    WinCredChoice { remove: bool },
    /// Zur Verbindung ist schon ein Fenster offen: noch eins, oder das offene nach vorn
    AlreadyOpen { again: bool },
    /// Rückfrage beim Verbinden per RDP beantwortet: Antwort liegt im Dialog selbst (oberster Dialog)
    RdpAnswer,
    /// Nextcloud verbunden (Tresor entsperrt): Master-Passwort wird noch von der App geprüft
    NcConnected { cfg: rmcore::nextcloud::Config, app_password: String, master_password: String, import_keys: bool },
    /// Neuer Rechner: Tresor aus der Nextcloud laden
    NcDownload { cfg: rmcore::nextcloud::Config, app_password: String },
    /// OneDrive verbunden; `refresh_token` nur bei der Direkt-Anmeldung
    OdConnected { cfg: onedrive::Config, refresh_token: Option<String>, master_password: String, import_keys: bool },
    /// Neuer Rechner: Tresor aus OneDrive laden; `access` = Zugriffstoken der Direkt-Anmeldung
    OdDownload { cfg: onedrive::Config, access: Option<String>, refresh_token: Option<String> },
    SyncPassword(Cloud, String),
    InputDone { kind: InputKind, value: String },
    /// Einstellungen der Passwortmanager speichern, danach `PmNext`
    PmSave(Box<PmSettings>, PmNext),
    /// Entsperren-Dialog: Eingaben liegen im Dialog selbst (oberster Dialog)
    PmUnlockSubmit,
    /// Zugangsdaten: „Eintrag wählen …“ für die Zugangsdaten mit dieser Id
    PmPick(Provider, String),
    PmPicked(Provider, String, pm::Entry),
    PmRefresh(Provider, String),
    /// Einstellungen öffnen, Reiter „RustDesk“
    OpenRustDeskSettings,
    /// Geräte vom RustDesk-Server als Verbindungen anlegen
    TakeDevices { devices: Vec<rdserver::Device>, folder: String, subfolders: bool },
    /// Übernommene Verbindungen mit dem gelesenen Stand abgleichen
    RefreshDevices(rdserver::Listing),
    /// Inhalt eines Tresors des Remote Managers übernehmen
    TakeOver { source: Box<VaultData>, settings: bool, create: Option<NewVault> },
}

/// Übernahme auf dem Startbildschirm: Tresor, der dafür erst angelegt wird
pub struct NewVault {
    pub password: Zeroizing<String>,
    /// auf diesem Rechner automatisch entsperren
    pub remember: bool,
}

#[derive(Clone)]
pub enum Action {
    DeleteConnections(Vec<String>),
    DeleteFolder(String),
    EnableAutoUnlock,
    Disconnect(Cloud),
}

pub enum Dialog {
    Message { title: String, text: String },
    Confirm { text: String, action: Action },
    Connection(Box<ConnEditor>),
    Credentials(Box<CredEditor>),
    Defaults(Box<DefaultsEditor>),
    Import(Box<ImportDlg>),
    ChangePassword { current: String, pw: String, pw2: String, error: String },
    #[cfg_attr(not(windows), allow(dead_code))]
    WinCredConflict { host: String, user: String },
    AlreadyOpen { name: String, action: rustdesk::Action },
    RdpAsk(Box<RdpAsk>),
    NcConnect(Box<NcConnect>),
    OdConnect(Box<OdConnect>),
    SyncPassword { cloud: Cloud, pw: String, error: String },
    Input { title: String, label: String, value: String, kind: InputKind, error: String },
    PmSettings(Box<PmSettings>),
    PmUnlock(Box<PmUnlock>),
    PmPicker(Box<PmPicker>),
    Devices(Box<DeviceDlg>),
    Takeover(Box<TakeoverDlg>),
    /// braucht mehr als den Tresor und zeichnet sich in kiui.rs selbst
    Ki(Box<crate::app::KiDialog>),
}

impl Dialog {
    /// Fehlertext im Dialog anzeigen (wenn er einen hat)
    pub fn set_error(&mut self, text: String) {
        match self {
            Dialog::NcConnect(d) => d.error = text,
            Dialog::OdConnect(d) => d.error = text,
            Dialog::ChangePassword { error, .. } | Dialog::SyncPassword { error, .. } | Dialog::Input { error, .. } => *error = text,
            Dialog::PmSettings(d) => d.error = text,
            Dialog::PmUnlock(d) => d.error = text,
            Dialog::Defaults(d) => d.error = text,
            Dialog::RdpAsk(d) => d.error = text,
            Dialog::Takeover(d) => d.error = text,
            _ => {}
        }
    }
}

pub(crate) fn modal<R>(ctx: &egui::Context, id: &str, width: f32, title: &str, body: impl FnOnce(&mut egui::Ui) -> R) -> R {
    let (dark, shadow) = {
        let style = ctx.style_of(ctx.theme());
        (style.visuals.dark_mode, style.visuals.window_shadow)
    };
    let p = if dark { &DARK } else { &LIGHT };
    let frame = egui::Frame::new().fill(p.surface).stroke(egui::Stroke::new(1.0, p.border_strong)).corner_radius(16).inner_margin(egui::Margin::same(22)).shadow(shadow);
    let shown = egui::Modal::new(egui::Id::unique(("rm-dialog", id)))
        .frame(frame)
        .backdrop_color(egui::Color32::from_black_alpha(if dark { 160 } else { 100 }))
        .show(ctx, |ui| {
            // nie breiter als das Fenster (kleines Fenster, große Schrift)
            ui.set_width(width.min(ctx.content_rect().width() - 76.0).max(280.0));
            // Platz bis zur Bildschirmhöhe statt der Dialoghöhe des letzten Bilds (egui-Standard): sonst wachsen
            // Bildlaufbereiche erst nach und nach auf ihre Größe, und was die volle Höhe nutzt, wächst mit jedem Bild
            ui.set_max_height((ctx.content_rect().height() - 88.0).max(160.0));
            ui.label(RichText::new(title).heading().strong()).aid("lblDialogTitle");
            ui.add_space(8.0);
            body(ui)
        });
    set_aid(&shown.response, dialog_aid(id));
    shown.inner
}

/// AutomationId eines Dialogs (docs/AUTOMATION.md §3.1)
fn dialog_aid(id: &str) -> &'static str {
    match id {
        "msg" => "dlgMessage",
        "confirm" => "dlgConfirm",
        "wincred" => "dlgWinCredential",
        "open" => "dlgAlreadyOpen",
        "rdplogin" => "dlgRdpLogin",
        "rdpcert" => "dlgRdpCertificate",
        "rdpnonla" => "dlgRdpNoNla",
        "conn" => "dlgConnection",
        "creds" => "dlgCredentials",
        "defaults" => "dlgDefaults",
        "import" => "dlgImport",
        "nextcloud" => "dlgNextcloud",
        "onedrive" => "dlgOneDrive",
        "syncpw" => "dlgSyncPassword",
        "input" => "dlgInput",
        "chpw" => "dlgChangePassword",
        "pm" => "dlgPasswordManagers",
        "pmunlock" => "dlgPmUnlock",
        "pmpick" => "dlgPmPicker",
        "devices" => "dlgRustDeskDevices",
        "takeover" => "dlgTakeover",
        "claude" => "dlgClaude",
        "ask" => "dlgLogin",
        "insecure" => "dlgInsecure",
        "otherkey" => "dlgOtherKey",
        "winsession" => "dlgWindowsSession",
        "failed" => "dlgFailed",
        "overwrite" => "dlgOverwrite",
        "delete" => "dlgDelete",
        "newfolder" => "dlgNewFolder",
        "rename" => "dlgRename",
        "paste" => "dlgPaste",
        "shell" => "dlgShell",
        _ => "dlgOther",
    }
}

pub(crate) fn escape_pressed(ctx: &egui::Context) -> bool {
    ctx.input(|i| i.key_pressed(egui::Key::Escape))
}

pub(crate) fn error_line(ui: &mut egui::Ui, error: &str) {
    if !error.is_empty() {
        ui.add_space(2.0);
        ui.colored_label(err_color(ui), error);
    }
}

/// Eingabefeld, das den Fokus bekommt, solange nichts anderes ihn hat. Im Bild mit gedrücktem Enter nicht: Sonst meldete
/// `lost_focus()` nichts, und Enter schickte den Dialog nicht ab.
pub(crate) fn focused_field(ui: &mut egui::Ui, edit: egui::TextEdit) -> egui::Response {
    let r = ui.add(edit);
    if !r.has_focus() && ui.memory(|m| m.focused().is_none()) && !ui.input(|i| i.key_pressed(egui::Key::Enter)) {
        r.request_focus();
    }
    r
}

impl Dialog {
    pub fn show(&mut self, ctx: &egui::Context, data: &VaultData, vault_path: &str) -> Outcome {
        match self {
            Dialog::Message { title, text } => modal(ctx, "msg", 480.0, title, |ui| {
                ui.label(text.as_str()).aid("lblMessageText");
                let mut out = Outcome::Keep;
                footer(ui, |ui| {
                    if primary_button(ui, "OK").aid("btnOk").clicked() || ctx.input(|i| i.key_pressed(egui::Key::Enter)) || escape_pressed(ctx) {
                        out = Outcome::Close;
                    }
                });
                out
            }),
            Dialog::Confirm { text, action } => modal(ctx, "confirm", 460.0, APP_NAME, |ui| {
                ui.label(text.as_str()).aid("lblConfirmText");
                let mut out = Outcome::Keep;
                let destructive = matches!(action, Action::DeleteConnections(_) | Action::DeleteFolder(_));
                footer(ui, |ui| {
                    if short_button(ui, "Nein").aid("btnNo").clicked() || escape_pressed(ctx) {
                        out = Outcome::Close;
                    }
                    let r = if destructive { danger_button(ui, "Ja") } else { primary_button(ui, "Ja") };
                    if r.aid("btnYes").clicked() {
                        out = Outcome::Confirmed(action.clone());
                    }
                });
                out
            }),
            Dialog::WinCredConflict { host, user } => modal(ctx, "wincred", 520.0, "Gespeicherte Windows-Anmeldung", |ui| {
                ui.label(format!(
                    "Für „{host}“ ist in Windows bereits eine von mstsc gespeicherte Anmeldung vorhanden (Benutzer: {user}).\n\n\
                     mstsc würde diese evtl. statt der Zugangsdaten aus dem Remote Manager verwenden. Jetzt entfernen?"
                ));
                let mut out = Outcome::Keep;
                footer(ui, |ui| {
                    if ui.button("Abbrechen").clicked() || escape_pressed(ctx) {
                        out = Outcome::Close;
                    }
                    if ui.button("Trotzdem verbinden").clicked() {
                        out = Outcome::WinCredChoice { remove: false };
                    }
                    if primary_button(ui, "Entfernen und verbinden").clicked() {
                        out = Outcome::WinCredChoice { remove: true };
                    }
                });
                out
            }),
            Dialog::AlreadyOpen { name, action } => modal(ctx, "open", 560.0, "Verbindung ist schon offen", |ui| {
                let window = match action {
                    rustdesk::Action::Files => "Dateifenster",
                    rustdesk::Action::Terminal => "Terminalfenster",
                    _ => "Fenster",
                };
                ui.label(format!("Zu „{name}“ ist schon ein {window} offen. Noch eine neue Verbindung aufbauen?")).aid("lblAlreadyOpen");
                let mut out = Outcome::Keep;
                footer(ui, |ui| {
                    if ui.button("Abbrechen").aid("btnCancel").clicked() || escape_pressed(ctx) {
                        out = Outcome::Close;
                    }
                    // fremde Fenster nach vorn holen geht nur unter Windows
                    let new = if cfg!(windows) { ui.button("Neue Verbindung aufbauen") } else { primary_button(ui, "Neue Verbindung aufbauen") };
                    if new.aid("btnConnectAgain").clicked() {
                        out = Outcome::AlreadyOpen { again: true };
                    }
                    if cfg!(windows) && primary_button(ui, "Zum offenen Fenster").aid("btnShowOpen").clicked() {
                        out = Outcome::AlreadyOpen { again: false };
                    }
                });
                out
            }),
            Dialog::RdpAsk(e) => e.show(ctx),
            Dialog::Connection(e) => e.show(ctx, data),
            Dialog::Credentials(e) => e.show(ctx, data),
            Dialog::Defaults(e) => e.show(ctx, data),
            Dialog::Import(e) => e.show(ctx),
            Dialog::NcConnect(e) => e.show(ctx, data),
            Dialog::OdConnect(e) => e.show(ctx, data, vault_path),
            Dialog::PmSettings(e) => e.show(ctx),
            Dialog::PmUnlock(e) => e.show(ctx),
            Dialog::PmPicker(e) => e.show(ctx),
            Dialog::Devices(e) => e.show(ctx, data),
            Dialog::Takeover(e) => e.show(ctx),
            Dialog::Ki(_) => Outcome::Keep,
            Dialog::SyncPassword { cloud, pw, error } => modal(ctx, "syncpw", 460.0, &format!("{} – anderes Master-Passwort", cloud.label()), |ui| {
                ui.label(format!(
                    "Die Datei {} ist mit einem anderen Master-Passwort verschlüsselt (wurde es auf einem anderen Rechner geändert?).\n\nBitte dieses Passwort eingeben – es gilt danach auch hier.",
                    cloud.place()
                ));
                ui.add_space(6.0);
                let r = focused_field(ui, egui::TextEdit::singleline(pw).password(true).desired_width(f32::INFINITY)).secret();
                error_line(ui, error);
                let enter = r.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
                let mut out = Outcome::Keep;
                footer(ui, |ui| {
                    if ui.button("Später").clicked() || escape_pressed(ctx) {
                        out = Outcome::Close;
                    }
                    if primary_button(ui, "Übernehmen").clicked() || enter {
                        out = Outcome::SyncPassword(*cloud, pw.clone());
                    }
                });
                out
            }),
            Dialog::Input { title, label, value, kind, error } => modal(ctx, "input", 440.0, title, |ui| {
                ui.label(label.as_str()).aid("lblInputText");
                let r = focused_field(ui, egui::TextEdit::singleline(value).desired_width(f32::INFINITY)).aid("txtInput");
                error_line(ui, error);
                let enter = r.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
                let mut out = Outcome::Keep;
                footer(ui, |ui| {
                    if ui.button("Abbrechen").aid("btnCancel").clicked() || escape_pressed(ctx) {
                        out = Outcome::Close;
                    }
                    if primary_button(ui, "OK").aid("btnOk").clicked() || enter {
                        out = Outcome::InputDone { kind: kind.clone(), value: value.clone() };
                    }
                });
                out
            }),
            Dialog::ChangePassword { current, pw, pw2, error } => modal(ctx, "chpw", 460.0, "Master-Passwort ändern", |ui| {
                let w = ui.available_width();
                for (label, text) in [("Aktuelles Passwort", &mut *current), ("Neues Passwort (mindestens 8 Zeichen)", &mut *pw), ("Neues Passwort wiederholen", &mut *pw2)] {
                    labeled(ui, label, w, |ui| ui.add(line_edit(text).password(true)).secret());
                }
                hint(ui, &format!("Tresor: {vault_path}"));
                error_line(ui, error);
                let mut out = Outcome::Keep;
                footer(ui, |ui| {
                    if ui.button("Abbrechen").clicked() || escape_pressed(ctx) {
                        out = Outcome::Close;
                    }
                    if primary_button(ui, "Ändern").clicked() {
                        if pw.chars().count() < 8 {
                            *error = "Bitte mindestens 8 Zeichen verwenden.".into();
                        } else if pw != pw2 {
                            *error = "Die beiden Eingaben stimmen nicht überein.".into();
                        } else {
                            out = Outcome::ChangePassword { current: current.clone(), new: pw.clone() };
                        }
                    }
                });
                out
            }),
        }
    }
}

// ---------------- Verbindung ----------------

/// Auswahlkarte für die Art der Verbindung
fn kind_card(ui: &mut egui::Ui, kind: &str, selected: bool, title: &str, sub: &str, width: f32) -> egui::Response {
    let p = palette(ui);
    let (rect, r) = ui.allocate_exact_size(egui::vec2(width, 58.0), egui::Sense::click());
    let fill = if selected { p.select } else if r.hovered() { p.hover } else { p.surface };
    let stroke = if selected || r.has_focus() { egui::Stroke::new(1.5, p.accent_text) } else { egui::Stroke::new(1.0, p.border_strong) };
    ui.painter().rect(rect, 10, fill, stroke, egui::StrokeKind::Inside);
    paint_kind_tile(ui.painter(), egui::Rect::from_center_size(egui::pos2(rect.left() + 31.0, rect.center().y), egui::vec2(36.0, 36.0)), kind, selected, p);
    let x = rect.left() + 58.0;
    ui.painter().text(egui::pos2(x, rect.center().y), egui::Align2::LEFT_BOTTOM, title, egui::FontId::new(14.0, semibold()), p.text);
    ui.painter().text(egui::pos2(x, rect.center().y + 1.0), egui::Align2::LEFT_TOP, sub, egui::FontId::new(12.5, egui::FontFamily::Proportional), p.muted);
    r.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, format!("{title} – {sub}")));
    set_item(&r, selected);
    r
}

pub struct ConnEditor {
    pub conn: Connection,
    /// Stand beim Öffnen: Grundlage dafür, was der Benutzer in diesem Dialog geändert hat
    original: Connection,
    pub is_new: bool,
    tab: u8,
    name_follows_host: bool,
    port: String,
    error: String,
    /// RustDesk-Kennwort im Tresor speichern (`None`: noch nicht aus dem Tresor geholt)
    store_password: Option<bool>,
    /// Server, für den die Angaben zum Kennwort hier gelten
    server_key: String,
    password: Zeroizing<String>,
    show_pw: bool,
}

/// Anzeige in Auswahllisten: Name, dazu SSH-Schlüssel bzw. Passwortmanager
pub fn cred_label(c: &Credential) -> String {
    let mut s = c.display_name();
    if c.is_external() {
        s += &format!("  · {}", c.source_label());
    }
    if c.has_key() {
        s += "  · mit SSH-Schlüssel";
    }
    s
}

pub fn cred_combo(ui: &mut egui::Ui, id: &str, data: &VaultData, kind: &str, value: &mut String, with_default: bool, width: f32) {
    let def = data.find_credential(if kind == RDP { &data.default_rdp_credential_id } else { &data.default_ssh_credential_id });
    let def_text = format!("Standard ({})", def.map(|c| c.display_name()).unwrap_or_else(|| "keine festgelegt".into()));
    let none_text = "Keine – beim Verbinden nachfragen".to_string();
    let label = |v: &str| -> String {
        if with_default && v == CRED_DEFAULT {
            return def_text.clone();
        }
        if v == CRED_NONE || v.is_empty() {
            return none_text.clone();
        }
        data.find_credential(v).map(cred_label).unwrap_or_else(|| none_text.clone())
    };
    let combo = egui::ComboBox::from_id_salt(id).width(width).truncate().selected_text(label(value)).show_ui(ui, |ui| {
        if with_default {
            ui.selectable_value(value, CRED_DEFAULT.to_string(), def_text.clone());
            ui.selectable_value(value, CRED_NONE.to_string(), none_text.clone());
        } else {
            ui.selectable_value(value, String::new(), "Keine (Client fragt nach)");
        }
        let mut list: Vec<&Credential> = data.credentials.iter().collect();
        list.sort_by_key(|c| c.display_name().to_lowercase());
        for c in list {
            ui.selectable_value(value, c.id.clone(), label(&c.id));
        }
    });
    set_aid(&combo.response, if with_default { "cmbConnCredential" } else if kind == RDP { "cmbDefaultCredentialRdp" } else { "cmbDefaultCredentialSsh" });
}

impl ConnEditor {
    pub fn new(conn: Connection, is_new: bool) -> Self {
        let port = if conn.port > 0 { conn.port.to_string() } else { String::new() };
        let follows = is_new && conn.name.is_empty();
        ConnEditor { original: conn.clone(), conn, is_new, tab: 0, name_follows_host: follows, port, error: String::new(), store_password: None, server_key: String::new(), password: Zeroizing::default(), show_pw: false }
    }

    fn show(&mut self, ctx: &egui::Context, data: &VaultData) -> Outcome {
        self.load_password(data);
        let title = if self.is_new { "Neue Verbindung".to_string() } else { format!("Verbindung bearbeiten – {}", self.conn.name) };
        modal(ctx, "conn", 680.0, &title, |ui| {
            // für RustDesk gibt es keine eigenen Einstellungen
            if self.conn.is_rustdesk() {
                self.tab = 0;
            }
            tabs(ui, &mut self.tab, if self.conn.is_rustdesk() { &["Allgemein"] } else { &["Allgemein", "Einstellungen"] });
            let max_h = (ctx.content_rect().height() - 260.0).max(120.0);
            let mut out = Outcome::Keep;
            egui::ScrollArea::vertical().max_height(max_h).auto_shrink([false, true]).show(ui, |ui| {
                if self.tab == 0 {
                    out = self.general(ui, data);
                } else {
                    ui.horizontal(|ui| {
                        hint(ui, "„Standard (…)“ übernimmt den Wert aus den Standard-Einstellungen. Abweichungen sind fett.");
                        if ui.button("Alles auf Standard").clicked() {
                            self.conn.options.retain(|s| options::find(&self.conn.kind, &s.key).is_none());
                        }
                    });
                    let kind = self.conn.kind.clone();
                    let defaults = data.defaults_for(&kind).clone();
                    options_ui(ui, "conn-opt", options::for_kind(&kind), &mut self.conn.options, true, &|k| default_from(&defaults, &kind, k));
                }
            });
            error_line(ui, &self.error);
            footer(ui, |ui| {
                if ui.button("Abbrechen").aid("btnConnCancel").clicked() || escape_pressed(ctx) {
                    out = Outcome::Close;
                }
                if ui.button("Speichern & verbinden").aid("btnConnSaveConnect").clicked() {
                    out = self.validate(data, true);
                }
                if primary_button(ui, "Speichern").aid("btnConnSave").clicked() {
                    out = self.validate(data, false);
                }
            });
            out
        })
    }

    fn load_password(&mut self, data: &VaultData) {
        // Kommt während des Bearbeitens ein anderer Server herein (Abgleich), gilt das Kennwort dort nicht
        if self.store_password.is_none() || self.server_key != data.rustdesk_session.key {
            self.server_key = data.rustdesk_session.key.clone();
            self.password = Zeroizing::new(data.rustdesk_password(&self.conn).unwrap_or_default().to_string());
            self.store_password = Some(!self.password.is_empty());
        }
    }

    /// „Kennwort im Tresor speichern“; anfangs aus
    fn stored_password(&mut self, ui: &mut egui::Ui, data: &VaultData, w: f32) {
        let mut on = self.store_password == Some(true);
        let may = data.rustdesk_session.is_set();
        if ui.add_enabled(may, egui::Checkbox::new(&mut on, "Kennwort im Tresor speichern")).aid("chkStorePassword").changed() {
            self.store_password = Some(on);
            self.password = Zeroizing::default();
        }
        if !may {
            hint(ui, "Das Kennwort wird beim Verbinden abgefragt. Speichern geht, sobald in den Einstellungen unter „RustDesk“ der eigene Server eingetragen ist.");
            return;
        }
        if on {
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 6.0;
                ui.add(line_edit(&mut self.password).password(!self.show_pw).hint_text("Kennwort des Geräts").desired_width(w - 38.0)).secret().aid("txtConnPassword");
                if icon_button(ui, Icon::Eye, if self.show_pw { "Kennwort verbergen" } else { "Kennwort anzeigen" }).aid("btnShowConnPassword").clicked() {
                    self.show_pw = !self.show_pw;
                }
            });
            hint(ui, "Das feste Kennwort des Geräts, verschlüsselt im Tresor und mit ihm abgeglichen. Einmalkennwörter passen hier nicht: Sie gelten nur für eine Verbindung.");
        } else {
            hint(ui, "Das Kennwort wird beim Verbinden abgefragt und nicht gespeichert, oder jemand nimmt die Verbindung am Gerät an.");
        }
    }

    fn general(&mut self, ui: &mut egui::Ui, data: &VaultData) -> Outcome {
        let mut out = Outcome::Keep;
        // rechts Platz für die Bildlaufleiste (kleines Fenster)
        let w = ui.available_width() - 10.0;
        let gap = 12.0;
        let half = (w - gap) / 2.0;
        ui.spacing_mut().item_spacing = egui::vec2(gap, 10.0);
        ui.add_space(2.0);
        let before = self.conn.kind.clone();
        ui.horizontal(|ui| {
            let kinds: Vec<_> = [
                (RDP, "Windows-Rechner", "Remotedesktop (RDP)", "optConnRdp"),
                (SSH, "Linux-Konsole", "SSH", "optConnSsh"),
                (RUSTDESK, "RustDesk-Gerät", "Fernwartung per ID", "optConnRustDesk"),
            ]
            .into_iter()
            .filter(|k| k.0 != RUSTDESK || data.rustdesk())
            .collect();
            let n = kinds.len() as f32;
            for (kind, title, sub, aid) in kinds {
                if kind_card(ui, kind, self.conn.kind == kind, title, sub, (w - (n - 1.0) * gap) / n).aid(aid).clicked() {
                    self.conn.kind = kind.to_string();
                }
            }
        });
        if before != self.conn.kind {
            self.conn.options.clear();
        }
        let rustdesk = self.conn.is_rustdesk();
        ui.horizontal_top(|ui| {
            let (label, hint_text, width) = if rustdesk { ("RustDesk-ID", "z. B. 123 456 789", w) } else { ("Host", "Rechnername oder IP-Adresse", w - gap - 110.0) };
            labeled(ui, label, width, |ui| {
                let r = ui.add(line_edit(&mut self.conn.host).hint_text(hint_text)).aid("txtConnHost");
                if self.is_new && self.conn.host.is_empty() && !r.has_focus() && ui.memory(|m| m.focused().is_none()) {
                    r.request_focus();
                }
                if r.changed() && self.name_follows_host {
                    self.conn.name = self.conn.host.trim().to_string();
                }
                if r.changed() && rustdesk {
                    // Das Kennwort des bisherigen Geräts darf nicht aus Versehen beim neuen landen
                    self.password = Zeroizing::default();
                }
            });
            if !rustdesk {
                labeled(ui, "Port", 110.0, |ui| {
                    ui.add(line_edit(&mut self.port).hint_text(self.conn.default_port().to_string())).aid("txtConnPort");
                });
            }
        });
        ui.horizontal_top(|ui| {
            labeled(ui, "Name in der Liste", half, |ui| {
                if ui.add(line_edit(&mut self.conn.name).hint_text(if rustdesk { "wie die ID" } else { "wie der Host" })).aid("txtConnName").changed() {
                    self.name_follows_host = false;
                }
            });
            labeled(ui, "Ordner", half, |ui| {
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 6.0;
                    ui.add(line_edit(&mut self.conn.group).desired_width(half - 6.0 - button_width(ui, "⏷")).hint_text("z. B. Server / Berlin")).aid("txtConnFolder");
                    ui.menu_button("⏷", |ui| {
                        for g in data.all_folders() {
                            if ui.button(&g).clicked() {
                                self.conn.group = g.clone();
                                ui.close();
                            }
                        }
                    })
                    .response
                    .on_hover_text("Vorhandenen Ordner wählen");
                });
            });
        });
        labeled(ui, "Anmeldung", w, |ui| {
            if rustdesk {
                return self.stored_password(ui, data, w);
            }
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 8.0;
                let kind = self.conn.kind.clone();
                let combo = w - 8.0 - button_width(ui, "Verwalten …");
                cred_combo(ui, "conn-cred", data, &kind, &mut self.conn.credential_id, true, combo);
                if ui.button("Verwalten …").aid("btnConnCredentials").clicked() {
                    let sel = (self.conn.credential_id != CRED_DEFAULT && self.conn.credential_id != CRED_NONE).then(|| self.conn.credential_id.clone());
                    out = Outcome::OpenCredentials { select: sel };
                }
            });
        });
        labeled(ui, "Notizen", w, |ui| {
            ui.add(egui::TextEdit::multiline(&mut self.conn.notes).desired_rows(3).desired_width(f32::INFINITY).margin(egui::Margin::symmetric(10, 6))).aid("txtConnNotes");
        });
        out
    }

    fn validate(&mut self, data: &VaultData, connect: bool) -> Outcome {
        self.load_password(data);
        let rustdesk = self.conn.is_rustdesk();
        self.conn.host = if rustdesk { clean_rustdesk_id(&self.conn.host) } else { self.conn.host.trim().to_string() };
        if let Some(p) = target_problem(&self.conn.kind, &self.conn.host) {
            self.error = p;
            self.tab = 0;
            return Outcome::Keep;
        }
        if rustdesk {
            self.conn.credential_id = CRED_DEFAULT.into();
            let store = self.store_password == Some(true);
            let problem = if !store {
                None
            } else if self.password.is_empty() {
                Some("Bitte das Kennwort eingeben oder den Haken bei „Kennwort im Tresor speichern“ entfernen.")
            } else if self.password.chars().count() > MOST_PASSWORD {
                Some("Das Kennwort ist zu lang.")
            } else if rmcore::session::id_problem(&self.conn.host).is_some() {
                Some("Mit dieser ID öffnet sich der installierte RustDesk-Client. Er bekommt kein Kennwort, daher lässt es sich hier nicht speichern.")
            } else {
                None
            };
            if let Some(p) = problem {
                self.error = p.into();
                return Outcome::Keep;
            }
            // Unverändert bleibt es, wie es ist, auch wenn es zu einem anderen Server gehört als dem gerade eingestellten
            let now = if store { self.password.as_str() } else { "" };
            if data.rustdesk_password(&self.conn).unwrap_or_default() != now {
                self.conn.set_rustdesk_password(&data.rustdesk_session.key, now);
            }
        }
        let p = self.port.trim();
        let port: u16 = if p.is_empty() || rustdesk {
            0
        } else {
            match p.parse::<u16>() {
                Ok(v) if v > 0 => v,
                _ => {
                    self.error = "Der Port muss zwischen 1 und 65535 liegen.".into();
                    self.tab = 0;
                    return Outcome::Keep;
                }
            }
        };
        self.conn.port = if port == self.conn.default_port() { 0 } else { port };
        if self.conn.name.trim().is_empty() {
            self.conn.name = self.conn.host.clone();
        }
        self.conn.group = normalize_folder(&self.conn.group);
        self.conn.check_server_link();
        Outcome::SaveConnection { conn: self.conn.clone(), original: self.original.clone(), is_new: self.is_new, connect }
    }
}

// ---------------- Zugangsdaten ----------------

pub struct CredEditor {
    pub creds: Vec<Credential>,
    /// Stand beim Öffnen: Grundlage dafür, was der Benutzer in diesem Dialog geändert oder gelöscht hat
    original: Vec<Credential>,
    sel: Option<usize>,
    show_pw: bool,
    msg: String,
    confirm_delete: bool,
}

fn ssh_dir() -> PathBuf {
    let home = dirs::home_dir().unwrap_or_default();
    let d = home.join(".ssh");
    if d.exists() { d } else { home }
}

fn run_tool(exe: &str, args: &[&str]) -> Result<String, String> {
    let mut cmd = Command::new(exe);
    cmd.args(args).stdin(std::process::Stdio::null());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(rmcore::platform::CREATE_NO_WINDOW);
    }
    let out = cmd.output().map_err(|e| format!("{exe}: {e}"))?;
    if out.status.success() {
        Ok(String::from_utf8_lossy(&out.stdout).to_string())
    } else {
        Err(String::from_utf8_lossy(&out.stderr).to_string())
    }
}

fn fingerprint(public_key: &str) -> String {
    use base64::Engine;
    use sha2::Digest;
    let parts: Vec<&str> = public_key.split_whitespace().collect();
    if parts.len() < 2 {
        return String::new();
    }
    let Ok(blob) = base64::engine::general_purpose::STANDARD.decode(parts[1]) else { return parts[0].to_string() };
    let fp = base64::engine::general_purpose::STANDARD_NO_PAD.encode(sha2::Sha256::digest(&blob));
    format!("{}  SHA256:{fp}{}", parts[0], parts.get(2).map(|c| format!("  {c}")).unwrap_or_default())
}

/// Nur für Schlüssel ohne Passphrase: eine Passphrase gehört nie auf die Kommandozeile (unter Linux für alle in /proc sichtbar)
fn derive_public_key(private_key: &str) -> String {
    let tmp = rmcore::paths::secret_dir().join(format!("pub-{}", new_id()));
    if rmcore::sshpkg::write_user_only(&tmp, private_key.as_bytes()).is_err() {
        return String::new();
    }
    let r = run_tool(&rmcore::launch::ssh_keygen_exe(), &["-y", "-P", "", "-f", &tmp.to_string_lossy()]);
    rmcore::sshpkg::wipe_and_delete(&tmp);
    r.map(|s| s.trim().to_string()).unwrap_or_default()
}

impl CredEditor {
    pub fn new(data: &VaultData, select: Option<&str>, start_new: bool) -> Self {
        let mut e = CredEditor { creds: data.credentials.clone(), original: data.credentials.clone(), sel: None, show_pw: false, msg: String::new(), confirm_delete: false };
        e.creds.sort_by_key(|c| c.display_name().to_lowercase());
        e.sel = select.and_then(|id| e.creds.iter().position(|c| c.id == id));
        if start_new || (e.sel.is_none() && e.creds.is_empty()) {
            e.add(Credential { name: "Neue Anmeldung".into(), ..Credential::new() });
        } else if e.sel.is_none() {
            e.sel = Some(0);
        }
        e
    }

    fn add(&mut self, c: Credential) {
        self.creds.push(c);
        self.sel = Some(self.creds.len() - 1);
        self.confirm_delete = false;
    }

    fn show(&mut self, ctx: &egui::Context, data: &VaultData) -> Outcome {
        modal(ctx, "creds", 900.0, "Zugangsdaten", |ui| {
            let max_h = (ctx.content_rect().height() - 250.0).max(120.0);
            let mut out = Outcome::Keep;
            // feste Zeilenhöhe: Bereiche nebeneinander nehmen sonst die ganze verfügbare Höhe ein
            let row = egui::vec2(ui.available_width(), max_h);
            ui.allocate_ui_with_layout(row, egui::Layout::left_to_right(egui::Align::Min), |ui| {
                ui.vertical(|ui| {
                    ui.set_width(250.0);
                    inset(ui).show(ui, |ui| {
                        egui::ScrollArea::vertical().id_salt("cred-list").max_height((max_h - 62.0).max(40.0)).auto_shrink([false, false]).show(ui, |ui| {
                            ui.spacing_mut().item_spacing.y = 2.0;
                            for i in 0..self.creds.len() {
                                let c = &self.creds[i];
                                let name = if c.name.is_empty() { "(ohne Namen)".to_string() } else { c.name.clone() };
                                let mut sub = if c.user_name.is_empty() { "kein Benutzer".to_string() } else { c.rdp_user() };
                                if c.is_external() {
                                    sub = format!("{} · {sub}", c.source_label());
                                }
                                if c.has_key() {
                                    sub += "  · Schlüssel";
                                }
                                if list_row(ui, self.sel == Some(i), &name, &sub).aid(&format!("credItem:{}", c.id)).clicked() {
                                    self.sel = Some(i);
                                    self.show_pw = false;
                                    self.confirm_delete = false;
                                    self.msg.clear();
                                }
                            }
                        });
                    });
                    ui.horizontal(|ui| {
                        ui.spacing_mut().item_spacing.x = 6.0;
                        if icon_text_button(ui, Icon::Plus, "Neu", false, 0.0, 32.0).aid("btnCredNew").clicked() {
                            self.add(Credential { name: "Neue Anmeldung".into(), ..Credential::new() });
                        }
                        if icon_button(ui, Icon::Copy, "Duplizieren").aid("btnCredDuplicate").clicked() {
                            if let Some(i) = self.sel {
                                let mut c = self.creds[i].clone();
                                c.id = new_id();
                                c.name = format!("{} (Kopie)", c.name);
                                self.add(c);
                            }
                        }
                        if icon_button(ui, Icon::Trash, "Löschen").aid("btnCredDelete").clicked() {
                            self.confirm_delete = self.sel.is_some();
                        }
                    });
                });
                ui.add_space(12.0);
                ui.vertical(|ui| {
                    egui::ScrollArea::vertical().id_salt("cred-edit").max_height(max_h).auto_shrink([false, true]).show(ui, |ui| {
                        if let Some(o) = self.editor(ui, data) {
                            out = o;
                        }
                    });
                });
            });
            if self.confirm_delete {
                if let Some(i) = self.sel {
                    let n = data.usage_count(&self.creds[i].id);
                    ui.horizontal(|ui| {
                        let question = format!(
                            "Zugangsdaten „{}“ löschen? {n} Verbindung(en) zugeordnet{}",
                            self.creds[i].display_name(),
                            if n > 0 { " – diese nutzen dann den Standard." } else { "." }
                        );
                        ui.colored_label(err_color(ui), question).aid("lblConfirmText");
                        if danger_button(ui, "Ja").aid("btnYes").clicked() {
                            self.creds.remove(i);
                            self.sel = if self.creds.is_empty() { None } else { Some(i.min(self.creds.len() - 1)) };
                            self.confirm_delete = false;
                        }
                        if short_button(ui, "Nein").aid("btnNo").clicked() {
                            self.confirm_delete = false;
                        }
                    });
                }
            }
            if !self.msg.is_empty() {
                ui.colored_label(accent(ui), &self.msg);
            }
            footer(ui, |ui| {
                if ui.button("Abbrechen").aid("btnCredCancel").clicked() || escape_pressed(ctx) {
                    out = Outcome::Close;
                }
                if primary_button(ui, "Übernehmen").aid("btnCredApply").clicked() {
                    // PASSWORTMANAGER.md §5.2: mit Quelle, aber ohne gewählten Eintrag wird nichts übernommen
                    if let Some(i) = self.creds.iter().position(|c| c.is_external() && !valid_source_id(&c.source_id)) {
                        self.sel = Some(i);
                        self.msg = format!("Zugangsdaten „{}“: bitte einen Eintrag aus {} wählen.", self.creds[i].display_name(), self.creds[i].source_label());
                    } else {
                        for c in self.creds.iter_mut().filter(|c| c.is_external()) {
                            c.password.clear();
                        }
                        out = Outcome::ApplyCredentials { creds: self.creds.clone(), original: self.original.clone(), selected: self.sel.map(|i| self.creds[i].id.clone()) };
                    }
                }
            });
            out
        })
    }

    /// Verweis auf einen Eintrag im Passwortmanager setzen (PASSWORTMANAGER.md §5.2) – bei den Zugangsdaten, für die
    /// „Eintrag wählen“ gedrückt wurde (die Auswahl links kann sich inzwischen geändert haben)
    pub fn link(&mut self, cred_id: &str, p: Provider, e: &pm::Entry) {
        let Some(i) = self.creds.iter().position(|c| c.id == cred_id) else {
            self.msg = "Die Zugangsdaten gibt es nicht mehr – nichts verknüpft.".into();
            return;
        };
        self.sel = Some(i);
        let c = &mut self.creds[i];
        c.source = p.source().to_string();
        c.source_id = e.id.clone();
        if !e.user.is_empty() {
            c.user_name = e.user.clone();
        }
        if c.name.trim().is_empty() || c.name == "Neue Anmeldung" {
            c.name = e.name.clone();
        }
        c.password.clear();
        self.msg = format!("Verknüpft mit „{}“ aus {}.", e.name, p.label());
    }

    fn editor(&mut self, ui: &mut egui::Ui, data: &VaultData) -> Option<Outcome> {
        let Some(i) = self.sel else {
            hint(ui, "Noch keine Zugangsdaten – mit „+ Neu“ anlegen.");
            return None;
        };
        let mut picked: Option<Outcome> = None;
        let mut action: Option<&str> = None;
        // rechts Platz für die Bildlaufleiste
        let w = ui.available_width() - 12.0;
        let gap = 12.0;
        let half = (w - gap) / 2.0;
        ui.spacing_mut().item_spacing = egui::vec2(gap, 10.0);
        {
            let c = &mut self.creds[i];
            labeled(ui, "Bezeichnung", w, |ui| {
                ui.add(line_edit(&mut c.name).hint_text("z. B. Mein Admin-Konto")).aid("txtCredLabel");
            });
            ui.horizontal_top(|ui| {
                labeled(ui, "Benutzername", half, |ui| ui.add(line_edit(&mut c.user_name)).aid("txtCredUser"));
                labeled(ui, "Domäne (nur RDP)", half, |ui| ui.add(line_edit(&mut c.domain)).aid("txtCredDomain"));
            });
            labeled(ui, "Kennwort kommt aus", w, |ui| {
                if segmented(ui, &mut c.source, &[(SOURCE_LOCAL.to_string(), "diesem Tresor", "optCredLocal"), (SOURCE_BITWARDEN.to_string(), "Bitwarden", "optCredBitwarden"), (SOURCE_PASSBOLT.to_string(), "Passbolt", "optCredPassbolt")]) {
                    // anderer Passwortmanager: der alte Verweis passt nicht mehr
                    c.source_id.clear();
                }
            });
            if c.is_external() {
                let p = Provider::from_source(&c.source);
                labeled(ui, "Eintrag", w, |ui| {
                    ui.horizontal_wrapped(|ui| {
                        let text = if c.source_id.is_empty() {
                            "noch keiner gewählt".to_string()
                        } else {
                            let short: String = c.source_id.chars().take(8).collect();
                            let user = if c.user_name.is_empty() { String::new() } else { format!(" · {}", c.user_name) };
                            format!("„{}“{user} · Kennung {short}…", c.name)
                        };
                        let color = if c.source_id.is_empty() { err_color(ui) } else { muted(ui) };
                        ui.colored_label(color, text).aid("lblCredSource");
                        match p {
                            Some(p) => {
                                if ui.button("Eintrag wählen …").aid("btnCredPick").clicked() {
                                    picked = Some(Outcome::PmPick(p, c.id.clone()));
                                }
                            }
                            None => {
                                ui.colored_label(err_color(ui), "Unbekannte Quelle (neuere Version?)");
                            }
                        }
                    });
                    hint(ui, &format!("Das Kennwort wird erst beim Verbinden aus {} geholt.", c.source_label()));
                });
            } else {
                labeled(ui, "Kennwort", w, |ui| {
                    ui.horizontal(|ui| {
                        ui.spacing_mut().item_spacing.x = 6.0;
                        ui.add(line_edit(&mut c.password).password(!self.show_pw).desired_width(w - 38.0)).secret().aid("txtCredPassword");
                        let eye = icon_button(ui, Icon::Eye, if self.show_pw { "Kennwort verbergen" } else { "Kennwort anzeigen" }).aid("chkCredShowPassword");
                        set_item(&eye, self.show_pw);
                        if eye.clicked() {
                            self.show_pw = !self.show_pw;
                        }
                    });
                    hint(ui, "Leer lassen, wenn bei jeder Verbindung nachgefragt werden soll.");
                });
            }
            header(ui, "SSH-Schlüssel");
            if !c.private_key.is_empty() {
                ui.colored_label(ok_color(ui), "Im Tresor gespeichert");
                if !c.public_key.is_empty() {
                    ui.label(RichText::new(fingerprint(&c.public_key)).small().monospace());
                }
            } else if !c.key_file.is_empty() {
                if std::path::Path::new(&c.key_file).exists() {
                    ui.label("Schlüsseldatei wird verwendet");
                } else {
                    ui.colored_label(err_color(ui), "Schlüsseldatei nicht gefunden");
                }
            } else {
                hint(ui, "Kein Schlüssel – die Anmeldung läuft per Kennwort. Ein Schlüssel wird nur für SSH gebraucht.");
            }
            ui.horizontal_wrapped(|ui| {
                ui.spacing_mut().item_spacing = egui::vec2(8.0, 8.0);
                if ui.button("Aus Datei importieren …").aid("btnCredKeyImport").clicked() {
                    action = Some("import");
                }
                if ui.button("Neu erzeugen").aid("btnCredKeyGenerate").on_hover_text("Ed25519-Schlüssel ohne Passphrase, gespeichert im Tresor").clicked() {
                    action = Some("generate");
                }
                // nur zeigen, was gerade möglich ist
                if !c.key_file.is_empty() && c.private_key.is_empty() && ui.button("In den Tresor übernehmen").aid("btnCredKeyTake").on_hover_text("Schlüssel verschlüsselt im Tresor speichern – dann ist er auf allen Rechnern verfügbar").clicked() {
                    action = Some("take");
                }
                if !c.public_key.is_empty() && ui.button("Öffentlichen Schlüssel kopieren").aid("btnCredKeyCopyPublic").clicked() {
                    action = Some("copy");
                }
                if (!c.private_key.is_empty() || !c.key_file.is_empty()) && ui.button("Entfernen").aid("btnCredKeyRemove").clicked() {
                    c.private_key.clear();
                    c.public_key.clear();
                    c.key_file.clear();
                }
            });
            ui.horizontal_top(|ui| {
                labeled(ui, "oder Schlüsseldatei auf diesem Rechner", half, |ui| {
                    ui.horizontal(|ui| {
                        ui.spacing_mut().item_spacing.x = 6.0;
                        ui.add(line_edit(&mut c.key_file).desired_width(half - 6.0 - button_width(ui, "…"))).aid("txtCredKeyFile");
                        if ui.button("…").aid("btnCredKeyBrowse").on_hover_text("Datei wählen").clicked() {
                            if let Some(p) = rfd::FileDialog::new().set_title("Schlüsseldatei wählen").set_directory(ssh_dir()).pick_file() {
                                c.key_file = p.to_string_lossy().to_string();
                            }
                        }
                    });
                });
                labeled(ui, "Passphrase des Schlüssels", half, |ui| ui.add(line_edit(&mut c.key_passphrase).password(true)).secret().aid("txtCredPassphrase"));
            });
            labeled(ui, "Notizen", w, |ui| {
                ui.add(egui::TextEdit::multiline(&mut c.notes).desired_rows(2).desired_width(f32::INFINITY).margin(egui::Margin::symmetric(10, 6))).aid("txtCredNotes");
            });
            let fixed = data.connections.iter().filter(|x| x.credential_id == c.id).count();
            let mut usage = format!("Fest zugeordnet: {fixed} Verbindung(en)");
            if data.default_rdp_credential_id == c.id {
                usage += " · Standard für RDP";
            }
            if data.default_ssh_credential_id == c.id {
                usage += " · Standard für SSH";
            }
            ui.label(RichText::new(usage).small().color(muted(ui))).aid("lblCredAssigned");
        }
        match action {
            Some("import") => self.import_key(i),
            Some("take") => {
                let c = &mut self.creds[i];
                self.msg = match take_key_file(c) {
                    Ok(()) => "Schlüssel in den Tresor übernommen (die Datei bleibt unverändert liegen).".into(),
                    Err(e) => e,
                };
            }
            Some("generate") => self.generate_key(i),
            Some("copy") => {
                let pk = self.creds[i].public_key.clone();
                if pk.is_empty() {
                    self.msg = "Kein öffentlicher Schlüssel vorhanden.".into();
                } else {
                    ui.ctx().copy_text(pk);
                    self.msg = "Öffentlicher Schlüssel kopiert – auf dem Server in ~/.ssh/authorized_keys eintragen.".into();
                }
            }
            _ => {}
        }
        picked
    }

    fn import_key(&mut self, i: usize) {
        let Some(path) = rfd::FileDialog::new().set_title("Privaten SSH-Schlüssel importieren").set_directory(ssh_dir()).pick_file() else { return };
        let text = match std::fs::read_to_string(&path) {
            Ok(t) => t,
            Err(e) => {
                self.msg = e.to_string();
                return;
            }
        };
        if text.starts_with("PuTTY-User-Key-File") {
            self.msg = "PuTTY-Schlüssel (.ppk): bitte in PuTTYgen als OpenSSH-Schlüssel exportieren.".into();
            return;
        }
        if !text.contains("PRIVATE KEY-----") {
            self.msg = "Die Datei enthält keinen privaten Schlüssel im OpenSSH-/PEM-Format.".into();
            return;
        }
        let c = &mut self.creds[i];
        c.private_key = text.replace("\r\n", "\n").trim().to_string() + "\n";
        c.key_file.clear();
        let pub_path = PathBuf::from(format!("{}.pub", path.to_string_lossy()));
        c.public_key = std::fs::read_to_string(&pub_path).map(|s| s.trim().to_string()).unwrap_or_else(|_| derive_public_key(&c.private_key));
        self.msg = if text.contains("ENCRYPTED") && c.key_passphrase.is_empty() {
            "Schlüssel importiert. Er ist mit einer Passphrase geschützt – bitte unter „Passphrase“ eintragen.".into()
        } else {
            "Schlüssel importiert und im Tresor gespeichert.".into()
        };
    }

    fn generate_key(&mut self, i: usize) {
        let base = rmcore::paths::secret_dir().join(format!("gen-{}", new_id()));
        let c = &mut self.creds[i];
        let host = std::env::var("COMPUTERNAME").or_else(|_| std::env::var("HOSTNAME")).unwrap_or_else(|_| "pc".into()).to_lowercase();
        let user = if c.user_name.is_empty() { std::env::var("USERNAME").or_else(|_| std::env::var("USER")).unwrap_or_default() } else { c.user_name.clone() };
        let comment = format!("{user}@{host}-remotemanager");
        let r = run_tool(&rmcore::launch::ssh_keygen_exe(), &["-q", "-t", "ed25519", "-N", "", "-C", &comment, "-f", &base.to_string_lossy()]);
        let pub_path = PathBuf::from(format!("{}.pub", base.to_string_lossy()));
        match (r, std::fs::read_to_string(&base), std::fs::read_to_string(&pub_path)) {
            (Ok(_), Ok(key), Ok(pubkey)) => {
                c.private_key = key.replace("\r\n", "\n");
                c.public_key = pubkey.trim().to_string();
                c.key_file.clear();
                c.key_passphrase.clear();
                self.msg = "Neuer Ed25519-Schlüssel erzeugt. „Öffentlichen Schlüssel kopieren“ und auf dem Server eintragen.".into();
            }
            (Err(e), _, _) => self.msg = format!("ssh-keygen ist fehlgeschlagen: {e}"),
            _ => self.msg = "ssh-keygen hat keine Schlüsseldatei erzeugt.".into(),
        }
        rmcore::sshpkg::wipe_and_delete(&base);
        rmcore::sshpkg::wipe_and_delete(&pub_path);
    }
}

// ---------------- Standard-Einstellungen ----------------

#[derive(Clone, PartialEq)]
pub struct DefaultValues {
    pub rdp: Vec<Setting>,
    pub ssh: Vec<Setting>,
    pub rdp_cred: String,
    pub ssh_cred: String,
    pub cleanup: String,
    pub launch: String,
    pub rustdesk_server: String,
    pub rustdesk_token: String,
    pub rustdesk_allow_http: bool,
    pub rustdesk_off: bool,
    pub rustdesk_session: rmcore::session::SessionServer,
}

impl DefaultValues {
    pub fn of(d: &VaultData) -> Self {
        DefaultValues {
            rdp: d.rdp_defaults.clone(),
            ssh: d.ssh_defaults.clone(),
            rdp_cred: d.default_rdp_credential_id.clone(),
            ssh_cred: d.default_ssh_credential_id.clone(),
            cleanup: d.credential_cleanup.clone(),
            launch: d.rdp_launch_mode.clone(),
            rustdesk_server: d.rustdesk_server.clone(),
            rustdesk_token: d.rustdesk_token.clone(),
            rustdesk_allow_http: d.rustdesk_allow_http,
            rustdesk_off: d.rustdesk_off,
            rustdesk_session: d.rustdesk_session.clone(),
        }
    }
}

/// Was die Anmeldung am RustDesk-Server ergab
enum RdStep {
    /// mehrere Anmeldedienste: der Benutzer wählt
    Choose(Vec<String>),
    Done(rdserver::LoginResult),
}

/// Wie sich der Benutzer anmeldet
enum RdHow {
    /// im Browser, wenn schon gewählt mit diesem Anmeldedienst
    Browser(Option<String>),
    Password(String, Zeroizing<String>),
}

/// Anmeldung am RustDesk-Server. Wird sie verworfen (Dialog zu, andere Adresse), endet auch der Hintergrundauftrag.
#[derive(Default)]
struct RdLogin {
    running: Option<Arc<Mutex<Option<Result<RdStep, String>>>>>,
    cancel: Arc<AtomicBool>,
    choices: Vec<String>,
    /// Anmeldung im Browser läuft (sonst mit Kennwort)
    browser: bool,
    url: LoginUrl,
    /// Felder für Benutzername und Kennwort sind aufgeklappt
    form: bool,
    user: String,
    password: Zeroizing<String>,
    /// Ergebnis: Erfolg?, Text
    note: Option<(bool, String)>,
}

impl Drop for RdLogin {
    fn drop(&mut self) {
        self.cancel.store(true, Ordering::SeqCst);
    }
}

impl RdLogin {
    fn start(ctx: &egui::Context, server: String, how: RdHow) -> Self {
        let mut l = RdLogin::default();
        l.browser = matches!(how, RdHow::Browser(_));
        // nach einem Fehlversuch steht der Name noch da, das Kennwort nicht
        if let RdHow::Password(user, _) = &how {
            (l.form, l.user) = (true, user.clone());
        }
        let slot: Arc<Mutex<Option<Result<RdStep, String>>>> = Arc::default();
        l.running = Some(slot.clone());
        let (cancel, url, ctx) = (l.cancel.clone(), l.url.clone(), ctx.clone());
        std::thread::spawn(move || {
            let res = (|| {
                let provider = match how {
                    RdHow::Password(user, password) => return rdserver::login_password(&server, &user, &password).map(RdStep::Done),
                    RdHow::Browser(p) => p,
                };
                let provider = match provider {
                    Some(p) => p,
                    None => {
                        let mut all = rdserver::login_providers(&server)?;
                        match all.len() {
                            0 => return Err("Dieser RustDesk-Server bietet keine Anmeldung im Browser an. Bitte mit Benutzername und Kennwort anmelden.".into()),
                            1 => all.remove(0),
                            _ => return Ok(RdStep::Choose(all)),
                        }
                    }
                };
                let login = rdserver::login_start(&server, &provider)?;
                if cancel.load(Ordering::SeqCst) {
                    return Err("abgebrochen".into());
                }
                open_login_page(&login.url, &url, &ctx)?;
                for _ in 0..300 {
                    std::thread::sleep(std::time::Duration::from_secs(2));
                    if cancel.load(Ordering::SeqCst) {
                        return Err("abgebrochen".into());
                    }
                    if let Some(r) = rdserver::login_poll(&login)? {
                        return Ok(RdStep::Done(r));
                    }
                }
                Err("Keine Anmeldung innerhalb von 10 Minuten.".to_string())
            })();
            *slot.lock().unwrap() = Some(res);
            ctx.request_repaint();
        });
        l
    }

    /// Ergebnis abholen; bei Erfolg das Token
    fn take(&mut self) -> Option<String> {
        let r = self.running.as_ref()?.lock().unwrap().take()?;
        self.running = None;
        match r {
            Ok(RdStep::Choose(c)) => self.choices = c,
            Ok(RdStep::Done(l)) => {
                self.form = false;
                self.note = Some((true, format!("Angemeldet als „{}“. Bitte noch „Übernehmen“ drücken.", l.user)));
                return Some(l.token);
            }
            Err(e) => self.note = Some((false, e)),
        }
        None
    }

    /// Schaltflächen und Zustand. Ergebnis: Anmeldung starten
    fn show(&mut self, ui: &mut egui::Ui, ready: bool, w: f32) -> Option<RdHow> {
        let mut start = None;
        if self.running.is_some() {
            let mut stop = false;
            ui.horizontal(|ui| {
                ui.spinner();
                ui.label(if self.browser { "Bitte im geöffneten Browserfenster anmelden …" } else { "Anmeldung läuft …" });
                stop = ui.button("Abbrechen").aid("btnRustDeskLoginCancel").clicked();
                if self.browser {
                    copy_login_url(ui, &self.url);
                }
            });
            if self.browser {
                error_line(ui, &self.url.lock().unwrap().problem);
                hint(ui, "Der Browser zeigt am Ende nur „OK“. Geht es hier trotzdem nicht weiter, ist dein Konto auf dem Server vermutlich noch nicht freigeschaltet.");
            }
            if stop {
                *self = RdLogin::default();
            }
            return None;
        }
        ui.horizontal_wrapped(|ui| {
            if self.choices.is_empty() {
                if ui.add_enabled(ready, egui::Button::new("Im Browser anmelden")).aid("btnRustDeskLogin").clicked() {
                    start = Some(RdHow::Browser(None));
                }
            } else {
                ui.label("Anmelden mit");
                for c in &self.choices {
                    if ui.button(c.as_str()).aid(&format!("btnRustDeskLogin:{c}")).clicked() {
                        start = Some(RdHow::Browser(Some(c.clone())));
                    }
                }
            }
            if ui.selectable_label(self.form, "Mit Benutzername und Kennwort").aid("btnRustDeskLoginForm").clicked() {
                self.form = !self.form;
            }
        });
        if self.form {
            labeled(ui, "Benutzername", w, |ui| ui.add(line_edit(&mut self.user)).aid("txtRustDeskUser"));
            let field = labeled(ui, "Kennwort", w, |ui| ui.add(line_edit(&mut self.password).password(true)).secret().aid("txtRustDeskPassword"));
            let enter = field.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
            let filled = ready && !self.user.trim().is_empty() && !self.password.is_empty();
            if (ui.add_enabled(filled, egui::Button::new("Anmelden")).aid("btnRustDeskPasswordLogin").clicked() || enter) && filled {
                start = Some(RdHow::Password(self.user.trim().into(), std::mem::take(&mut self.password)));
            }
            hint(ui, "Konto auf dem RustDesk-Server. Das Kennwort wird nur für diese Anmeldung benutzt und nicht gespeichert.");
        }
        if let Some((good, text)) = &self.note {
            ui.colored_label(if *good { ok_color(ui) } else { err_color(ui) }, text).aid("lblRustDeskLogin");
        }
        start
    }
}

pub struct DefaultsEditor {
    tab: u8,
    pub values: DefaultValues,
    /// Stand beim Öffnen – nur wenn der Benutzer etwas geändert hat, wird übernommen
    original: DefaultValues,
    /// Pfad des RustDesk-Clients auf diesem Rechner (nicht im Tresor); leer = automatisch suchen
    pub client: String,
    client_original: String,
    client_found: Option<PathBuf>,
    /// mstsc bzw. FreeRDP auf diesem Rechner
    rdp_system: Option<String>,
    login: RdLogin,
    /// Updates gelten für diesen Rechner und stehen nicht im Tresor
    updater: Option<Updater>,
    auto_update: bool,
    pub error: String,
}

/// Wie viele RustDesk-Verbindungen gerade nicht zu sehen sind
pub fn hidden_text(n: usize) -> String {
    if n == 1 { "Eine RustDesk-Verbindung ist ausgeblendet".into() } else { format!("{n} RustDesk-Verbindungen sind ausgeblendet") }
}

/// Reiter „RustDesk“
pub const TAB_RUSTDESK: u8 = 2;

impl DefaultsEditor {
    pub fn new(d: &VaultData) -> Self {
        let client = rustdesk::configured_path();
        DefaultsEditor { tab: 0, values: DefaultValues::of(d), original: DefaultValues::of(d), client_original: client.clone(), client, client_found: if fassung::RUSTDESK { rustdesk::detect() } else { None }, rdp_system: rmcore::rdpsession::system_client(), login: RdLogin::default(), updater: None, auto_update: true, error: String::new() }
    }

    pub fn on_tab(mut self, tab: u8) -> Self {
        self.tab = tab;
        self
    }

    pub fn with_updates(mut self, updater: Updater) -> Self {
        self.auto_update = updater.auto();
        self.updater = Some(updater);
        self
    }

    /// „Automatisch aktualisieren“ umgestellt: neuer Wert
    pub fn auto_changed(&self) -> Option<bool> {
        self.updater.as_ref().filter(|u| u.auto() != self.auto_update).map(|_| self.auto_update)
    }

    /// Nichts geändert, der Dialog darf ohne Rückfrage zugehen
    pub fn untouched(&self) -> bool {
        !self.changed() && !self.client_changed() && self.auto_changed().is_none()
    }

    /// Hat der Benutzer den Pfad des Clients geändert?
    pub fn client_changed(&self) -> bool {
        self.client.trim() != self.client_original
    }

    /// Angaben zu RustDesk prüfen und vereinheitlichen
    fn check_rustdesk(&mut self) -> Result<(), String> {
        let v = &mut self.values;
        if v.rustdesk_off || !fassung::RUSTDESK {
            // die Felder sind nicht zu sehen: nichts Halbfertiges daraus speichern und nicht daran scheitern
            let o = &self.original;
            (v.rustdesk_session, v.rustdesk_server) = (o.rustdesk_session.clone(), o.rustdesk_server.clone());
            (v.rustdesk_token, v.rustdesk_allow_http) = (o.rustdesk_token.clone(), o.rustdesk_allow_http);
            self.client = self.client_original.clone();
            return Ok(());
        }
        v.rustdesk_session = v.rustdesk_session.check()?;
        v.rustdesk_server = v.rustdesk_server.trim().to_string();
        v.rustdesk_token = v.rustdesk_token.trim().to_string();
        if !v.rustdesk_server.is_empty() {
            v.rustdesk_server = rdserver::check_server(&v.rustdesk_server, v.rustdesk_allow_http)?;
        }
        if !v.rustdesk_token.is_empty() {
            v.rustdesk_token = rdserver::check_token(&v.rustdesk_token)?;
        }
        self.client = self.client.trim().trim_matches('"').to_string();
        if self.client_changed() && !self.client.is_empty() {
            rustdesk::check_path(&self.client)?;
        }
        Ok(())
    }

    fn rustdesk_tab(&mut self, ui: &mut egui::Ui, connections: usize, height: f32) {
        let v = &mut self.values;
        let w = ui.available_width() - 10.0;
        ui.add_space(4.0);
        let mut on = !v.rustdesk_off;
        if ui.checkbox(&mut on, RichText::new("RustDesk verwenden").family(semibold())).aid("chkUseRustDesk").changed() {
            v.rustdesk_off = !on;
        }
        if v.rustdesk_off {
            // gleich hoch wie mit allen Feldern: sonst springt der Haken beim Anklicken unter der Maus weg
            ui.set_min_height((height - (ui.cursor().top() - ui.min_rect().top())).max(0.0));
            hint(ui, "Alles zu RustDesk ist ausgeblendet. Verbindungen und Serverangaben bleiben im Tresor und sind nach dem Einschalten wieder da.");
            if connections > 0 {
                hint(ui, &format!("{}.", hidden_text(connections)));
            }
            return;
        }
        if rmcore::session::available() {
            header(ui, "Fernsteuerung im eigenen Fenster");
            hint(ui, "Der eigene RustDesk-Server, bei dem die Geräte angemeldet sind. Die öffentlichen RustDesk-Server werden nie verwendet.");
            let s = &mut v.rustdesk_session;
            labeled(ui, "ID-Server", w, |ui| ui.add(line_edit(&mut s.address).hint_text("rustdesk.firma.example")).aid("txtRustDeskIdServer"));
            labeled(ui, "Relay-Server", w, |ui| ui.add(line_edit(&mut s.relay).hint_text("leer = wie vom ID-Server genannt")).aid("txtRustDeskRelay"));
            labeled(ui, "Öffentlicher Schlüssel des Servers", w, |ui| ui.add(line_edit(&mut s.key).hint_text("Inhalt von id_ed25519.pub")).aid("txtRustDeskKey"));
            ui.checkbox(&mut s.always_relay, "Immer über den Relay-Server verbinden").aid("chkRustDeskRelay");
            hint(ui, "Über denselben Server lässt sich auch dieser PC freigeben: in der Seitenleiste unter „Diesen PC freigeben“.");
        }
        header(ui, "Geräteliste vom Server (API)");
        hint(ui, "Für die Geräteliste und die Adressbücher, mit RustDesk Server Pro oder dem freien sctgdesk-server. Der Remote Manager liest dort nur.");
        labeled(ui, "Adresse", w, |ui| {
            let r = ui.add(line_edit(&mut v.rustdesk_server).hint_text("https://rustdesk.firma.example")).aid("txtRustDeskServer");
            // die Erlaubnis gilt nur für die Adresse, für die sie gegeben wurde
            if r.changed() {
                v.rustdesk_allow_http = false;
                self.login = RdLogin::default();
            }
        });
        if rdserver::is_unencrypted(&v.rustdesk_server) {
            ui.checkbox(&mut v.rustdesk_allow_http, "Unverschlüsselte Verbindung erlauben").aid("chkRustDeskHttp");
            hint(ui, "Token und Geräteliste sind dann unterwegs lesbar – nur im eigenen Netz oder über VPN verwenden.");
        }
        if let Some(token) = self.login.take() {
            v.rustdesk_token = token;
        }
        if let Some(how) = self.login.show(ui, !v.rustdesk_server.trim().is_empty(), w) {
            match rdserver::check_server(&v.rustdesk_server, v.rustdesk_allow_http) {
                Ok(server) => self.login = RdLogin::start(ui.ctx(), server, how),
                Err(e) => self.login.note = Some((false, e)),
            }
        }
        labeled(ui, "API-Token", w, |ui| {
            ui.add(line_edit(&mut v.rustdesk_token).password(true)).secret().aid("txtRustDeskToken");
        });
        hint(ui, "Nach der Anmeldung trägt es sich selbst ein, von Hand ist hier nichts nötig. Nur bei Server Pro geht stattdessen ein Token aus der Web-Konsole („Tokens“, Leserechte genügen). Es liegt nur verschlüsselt im Tresor.");
        header(ui, "RustDesk-Client auf diesem Rechner");
        if rmcore::session::available() {
            hint(ui, "Wird noch für Dateiübertragung und Terminal gebraucht.");
        }
        labeled(ui, "Programm", w, |ui| {
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 8.0;
                let found = self.client_found.as_ref().map(|p| format!("gefunden: {}", p.display())).unwrap_or_else(|| "nicht gefunden – bitte Pfad angeben".into());
                let button = button_width(ui, "Wählen …");
                ui.add(line_edit(&mut self.client).desired_width(w - 8.0 - button).hint_text(found)).aid("txtRustDeskClient");
                if ui.button("Wählen …").clicked() {
                    let dialog = rfd::FileDialog::new().set_title("RustDesk-Programm");
                    if let Some(p) = if cfg!(windows) { dialog.add_filter("Programm", &["exe"]) } else { dialog }.pick_file() {
                        self.client = p.to_string_lossy().to_string();
                    }
                }
            });
        });
        if self.client.trim().is_empty() && self.client_found.is_none() {
            ui.colored_label(err_color(ui), "RustDesk ist auf diesem Rechner nicht installiert oder liegt an einem unüblichen Ort.");
        } else {
            hint(ui, "Leer lassen, um RustDesk automatisch zu suchen. Diese Angabe gilt nur für diesen Rechner.");
        }
    }

    /// Hat der Benutzer in diesem Dialog etwas geändert?
    pub fn changed(&self) -> bool {
        self.values != self.original
    }

    fn show(&mut self, ctx: &egui::Context, data: &VaultData) -> Outcome {
        modal(ctx, "defaults", 780.0, "Standard-Einstellungen", |ui| {
            if fassung::RUSTDESK {
                tabs(ui, &mut self.tab, &["RDP", "SSH", "RustDesk", "Allgemein"]);
            } else {
                // „Allgemein“ behält seine Nummer hinter TAB_RUSTDESK
                let mut tab = self.tab.min(TAB_RUSTDESK);
                tabs(ui, &mut tab, &["RDP", "SSH", "Allgemein"]);
                self.tab = if tab == TAB_RUSTDESK { TAB_RUSTDESK + 1 } else { tab };
            }
            let max_h = (ctx.content_rect().height() - if self.error.is_empty() { 240.0 } else { 300.0 }).max(120.0);
            egui::ScrollArea::vertical().id_salt(self.tab).max_height(max_h).auto_shrink([false, true]).show(ui, |ui| match self.tab {
                TAB_RUSTDESK => self.rustdesk_tab(ui, data.connections.iter().filter(|c| c.is_rustdesk()).count(), max_h),
                0 | 1 => {
                    let v = &mut self.values;
                    let kind = if self.tab == 0 { RDP } else { SSH };
                    if self.tab == 0 && rmcore::rdpsession::available() {
                        header(ui, "Alle RDP-Verbindungen öffnen mit");
                        rdp_client_choice(ui, &mut v.rdp, self.rdp_system.as_deref());
                        hint(ui, options::find(RDP, options::RDP_CLIENT).map(|o| o.desc).unwrap_or_default());
                        header(ui, "Anmeldung");
                    }
                    ui.horizontal(|ui| {
                        ui.label("Standard-Zugangsdaten");
                        let cred = if self.tab == 0 { &mut v.rdp_cred } else { &mut v.ssh_cred };
                        cred_combo(ui, &format!("def-cred-{kind}"), data, kind, cred, false, 380.0);
                    });
                    hint(ui, &format!("Diese Werte gelten für alle {kind}-Verbindungen, die in ihren eigenen Einstellungen „Standard“ verwenden."));
                    if ui.button("Werkseinstellungen laden").clicked() {
                        let factory: Vec<Setting> = options::for_kind(kind).iter().map(|o| Setting { key: o.key.into(), value: o.factory.into() }).collect();
                        if self.tab == 0 { v.rdp = factory } else { v.ssh = factory }
                    }
                    let values = if self.tab == 0 { &mut v.rdp } else { &mut v.ssh };
                    options_ui(ui, &format!("def-{kind}"), options::for_kind(kind), values, false, &|k| options::find(kind, k).map(|o| o.factory.to_string()).unwrap_or_default());
                }
                _ => {
                    let blocked = !self.untouched();
                    if let Some(u) = &self.updater {
                        crate::app::updateui::section(ui, u, &mut self.auto_update, blocked);
                    }
                    let v = &mut self.values;
                    if cfg!(windows) {
                        header(ui, "RDP-Anmeldedaten");
                        egui::ComboBox::from_id_salt("cleanup")
                            .width(480.0)
                            .selected_text(match v.cleanup.as_str() {
                                CLEANUP_AFTER_60 => "60 Sekunden nach dem Start entfernen",
                                CLEANUP_KEEP => "Dauerhaft in der Windows-Anmeldeinformationsverwaltung behalten",
                                _ => "Beim Schließen der RDP-Verbindung wieder entfernen (empfohlen)",
                            })
                            .show_ui(ui, |ui| {
                                ui.selectable_value(&mut v.cleanup, CLEANUP_ON_EXIT.to_string(), "Beim Schließen der RDP-Verbindung wieder entfernen (empfohlen)");
                                ui.selectable_value(&mut v.cleanup, CLEANUP_AFTER_60.to_string(), "60 Sekunden nach dem Start entfernen");
                                ui.selectable_value(&mut v.cleanup, CLEANUP_KEEP.to_string(), "Dauerhaft in der Windows-Anmeldeinformationsverwaltung behalten");
                            });
                        hint(ui, "mstsc liest Kennwörter nur aus der Windows-Anmeldeinformationsverwaltung („TERMSRV/<Host>“, nur für die aktuelle Anmeldung).");
                        header(ui, "RDP-Start");
                        egui::ComboBox::from_id_salt("launch")
                            .width(480.0)
                            .selected_text(if v.launch == LAUNCH_FILE { "mstsc mit .rdp-Datei" } else { "mstsc /v:Host – Einstellungen über Default.rdp (empfohlen)" })
                            .show_ui(ui, |ui| {
                                ui.selectable_value(&mut v.launch, LAUNCH_DEFAULT_RDP.to_string(), "mstsc /v:Host – Einstellungen über Default.rdp (empfohlen)");
                                ui.selectable_value(&mut v.launch, LAUNCH_FILE.to_string(), "mstsc mit .rdp-Datei");
                            });
                        hint(ui, "Windows zeigt bei nicht signierten .rdp-Dateien „Unbekannte Remoteverbindung“ und wählt Zwischenablage, Drucker usw. ab. Mit /v:Host liest mstsc die eigene Default.rdp – ohne Warnung.");
                    } else {
                        header(ui, "Programme");
                        match &self.rdp_system {
                            Some(program) => {
                                ui.label(format!("RDP: {program}"));
                            }
                            None => {
                                if rmcore::rdpsession::available() {
                                    ui.label("RDP: IronRDP (FreeRDP ist nicht verfügbar)");
                                } else {
                                    ui.colored_label(err_color(ui), "FreeRDP nicht gefunden – z. B. „sudo apt install freerdp3-x11“ bzw. „sudo dnf install freerdp“.");
                                }
                            }
                        }
                        ui.label(format!("SSH: {}", rmcore::launch::find_in_path("ssh").map(|p| p.display().to_string()).unwrap_or_else(|| "nicht gefunden".into())));
                        ui.label(format!(
                            "Terminal: {}",
                            ["konsole", "gnome-terminal", "xterm"].iter().find_map(|t| rmcore::launch::find_in_path(t)).map(|p| p.display().to_string()).unwrap_or_else(|| "nicht gefunden".into())
                        ));
                        ui.label(format!("Secret Service (secret-tool): {}", if rmcore::platform::secret_tool_available() { "vorhanden" } else { "fehlt – Paket libsecret-tools" }));
                    }
                }
            });
            error_line(ui, &self.error);
            let mut out = Outcome::Keep;
            footer(ui, |ui| {
                if ui.button("Abbrechen").aid("btnCancel").clicked() || escape_pressed(ctx) {
                    out = Outcome::Close;
                }
                if primary_button(ui, "Übernehmen").aid("btnApply").clicked() {
                    match self.check_rustdesk() {
                        Ok(()) => {
                            out = Outcome::ApplyDefaults(Box::new(DefaultsEditor {
                                tab: 0,
                                values: self.values.clone(),
                                original: self.original.clone(),
                                client: self.client.clone(),
                                client_original: self.client_original.clone(),
                                client_found: None,
                                rdp_system: None,
                                login: RdLogin::default(),
                                updater: self.updater.clone(),
                                auto_update: self.auto_update,
                                error: String::new(),
                            }))
                        }
                        Err(e) => {
                            self.tab = TAB_RUSTDESK;
                            self.error = e;
                        }
                    }
                }
            });
            out
        })
    }
}

// ---------------- mRemoteNG-Import ----------------

pub struct ImportDlg {
    path: String,
    take_rdp: bool,
    checked: String,
    preview: Result<String, String>,
}

impl ImportDlg {
    pub fn new() -> Self {
        let path = rmcore::mremote::find_default_file().map(|p| p.to_string_lossy().to_string()).unwrap_or_default();
        ImportDlg { path, take_rdp: false, checked: "\u{0}".into(), preview: Err(String::new()) }
    }

    fn show(&mut self, ctx: &egui::Context) -> Outcome {
        if self.checked != self.path {
            self.checked = self.path.clone();
            self.preview = if self.path.trim().is_empty() {
                Err("Datei auswählen (mRemoteNG speichert sie unter %APPDATA%\\mRemoteNG Connection Manager\\confCons.xml).".into())
            } else {
                rmcore::mremote::MRemoteFile::open(std::path::Path::new(self.path.trim())).map(|f| {
                    format!(
                        "{} übernehmbare Verbindungen gefunden ({} RDP, {} SSH){}.",
                        f.count_rdp + f.count_ssh,
                        f.count_rdp,
                        f.count_ssh,
                        if f.count_other > 0 { format!(" · {} andere werden ausgelassen", f.count_other) } else { String::new() }
                    )
                })
            };
        }
        modal(ctx, "import", 660.0, "Aus mRemoteNG importieren", |ui| {
            ui.horizontal(|ui| {
                ui.label("Verbindungsdatei");
                ui.add(egui::TextEdit::singleline(&mut self.path).desired_width((ui.available_width() - 60.0).max(120.0)));
                if ui.button("…").on_hover_text("Datei wählen").clicked() {
                    if let Some(p) = rfd::FileDialog::new().set_title("mRemoteNG-Verbindungsdatei").add_filter("mRemoteNG", &["xml"]).pick_file() {
                        self.path = p.to_string_lossy().to_string();
                    }
                }
            });
            match &self.preview {
                Ok(t) => {
                    ui.colored_label(ok_color(ui), t);
                }
                Err(e) => {
                    ui.colored_label(err_color(ui), e);
                }
            }
            ui.add_space(6.0);
            ui.checkbox(&mut self.take_rdp, "RDP-Umleitungen und Anzeige aus mRemoteNG übernehmen");
            hint(
                ui,
                "Ohne Häkchen gelten für alle importierten Verbindungen deine Standard-Einstellungen (Zwischenablage, Drucker …). \
                 Port, Ordner, Beschreibung, Gateway, Konsolensitzung und SSH-Schlüssel werden immer übernommen. \
                 Kennwörter werden nicht übernommen – Benutzer/Domäne werden je Anmeldung einmal angelegt. \
                 Vorhandene Verbindungen (gleicher Name, Host, Port) werden übersprungen.",
            );
            let mut out = Outcome::Keep;
            footer(ui, |ui| {
                if ui.button("Abbrechen").clicked() || escape_pressed(ctx) {
                    out = Outcome::Close;
                }
                if primary_button_enabled(ui, self.preview.is_ok(), "Importieren").clicked() {
                    out = Outcome::Import { path: PathBuf::from(self.path.trim()), take_rdp: self.take_rdp };
                }
            });
            out
        })
    }
}

// ---------------- Eingabe / Schlüsseldatei ----------------

#[derive(Clone)]
pub enum InputKind {
    NewFolder { parent: String },
    RenameFolder { old: String },
}

/// Schlüsseldatei in den Tresor übernehmen (docs/SYNC.md §5)
pub fn take_key_file(c: &mut Credential) -> Result<(), String> {
    let path = c.key_file.clone();
    if rmcore::paths::is_network_path(&path) {
        return Err("Schlüsseldateien im Netzwerk werden nicht übernommen.".into());
    }
    let text = std::fs::read_to_string(&path).map_err(|e| format!("{path}: {e}"))?;
    if text.starts_with("PuTTY-User-Key-File") {
        return Err("PuTTY-Schlüssel (.ppk): bitte in PuTTYgen als OpenSSH-Schlüssel exportieren.".into());
    }
    if !text.contains("PRIVATE KEY-----") {
        return Err(format!("{path} enthält keinen privaten Schlüssel im OpenSSH-/PEM-Format."));
    }
    c.private_key = text.replace("\r\n", "\n").trim().to_string() + "\n";
    c.public_key = std::fs::read_to_string(format!("{path}.pub")).map(|s| s.trim().to_string()).unwrap_or_default();
    c.key_file.clear();
    c.modified = now_after(&c.modified);
    Ok(())
}

/// Hinweis zum Master-Passwort und Angebot, verknüpfte Schlüssel zu übernehmen (beim Verbinden mit Nextcloud/OneDrive)
fn confirm_master(ui: &mut egui::Ui, data: &VaultData, master_password: &str, import_keys: &mut bool, where_to: &str) {
    if !master_password.is_empty() && master_password.chars().count() < 12 {
        ui.colored_label(
            err_color(ui),
            format!("Empfehlung: Das Master-Passwort hat weniger als 12 Zeichen. Da die Datei künftig {where_to} liegt, bitte danach unter „Mehr“ › „Master-Passwort ändern“ ein längeres wählen."),
        );
    }
    let n = data.credentials.iter().filter(|c| !c.key_file.is_empty() && c.private_key.is_empty()).count();
    if n > 0 {
        ui.checkbox(import_keys, format!("{n} verknüpfte Schlüsseldatei(en) in den Tresor übernehmen (dann auf allen Rechnern verfügbar)"));
    }
}

/// Anmeldeseite eines laufenden Hintergrundauftrags
#[derive(Default)]
struct LoginPage {
    /// None, solange der Server sie noch nicht genannt hat
    url: Option<String>,
    /// warum sich der Browser nicht öffnen ließ
    problem: String,
}

type LoginUrl = Arc<Mutex<LoginPage>>;

/// Anmeldeseite im Browser öffnen. Klappt das nicht, geht die Anmeldung trotzdem weiter: Der Dialog zeigt den Grund und bietet die Adresse
/// zum Kopieren an. Ein Fehler ist nur eine unzulässige Adresse.
fn open_login_page(url: &str, page: &LoginUrl, ctx: &egui::Context) -> Result<(), String> {
    rmcore::http::check_login_url(url)?;
    page.lock().unwrap().url = Some(url.into());
    ctx.request_repaint();
    if let Err(e) = rmcore::http::open_browser(url) {
        page.lock().unwrap().problem = format!("{e}. Bitte die Adresse kopieren und selbst im Browser öffnen.");
        ctx.request_repaint();
    }
    Ok(())
}

/// Ausweg, wenn sich kein Browser öffnet
fn copy_login_url(ui: &mut egui::Ui, page: &LoginUrl) {
    let url = page.lock().unwrap().url.clone();
    if ui.add_enabled(url.is_some(), egui::Button::new("Adresse kopieren")).aid("btnCopyLoginUrl").on_hover_text("Kein Browserfenster? Adresse kopieren und selbst im Browser einfügen").clicked() {
        ui.ctx().copy_text(url.unwrap_or_default());
    }
}

// ---------------- Nextcloud verbinden / laden ----------------

enum LoginState {
    Idle,
    Waiting,
    Done(rmcore::nextcloud::LoginResult),
}

pub struct NcConnect {
    /// true: neuer Rechner (Tresor laden), false: vorhandenen Tresor verbinden
    download: bool,
    server: String,
    remote_path: String,
    master_password: String,
    import_keys: bool,
    pub error: String,
    state: LoginState,
    url: LoginUrl,
    result: Arc<Mutex<Option<Result<rmcore::nextcloud::LoginResult, String>>>>,
    cancel: Arc<AtomicBool>,
}

impl Drop for NcConnect {
    fn drop(&mut self) {
        self.cancel.store(true, Ordering::SeqCst);
    }
}

impl NcConnect {
    pub fn new(download: bool) -> Self {
        NcConnect {
            download,
            server: "https://".into(),
            remote_path: rmcore::nextcloud::DEFAULT_REMOTE_PATH.into(),
            master_password: String::new(),
            import_keys: true,
            error: String::new(),
            state: LoginState::Idle,
            url: LoginUrl::default(),
            result: Arc::new(Mutex::new(None)),
            cancel: Arc::new(AtomicBool::new(false)),
        }
    }

    fn start_login(&mut self, ctx: &egui::Context) {
        let server = match rmcore::nextcloud::check_server(&self.server) {
            Ok(s) => s,
            Err(e) => {
                self.error = e;
                return;
            }
        };
        self.server = server.clone();
        self.error.clear();
        self.state = LoginState::Waiting;
        // Jede Anmeldung bekommt ihr eigenes Abbruchzeichen und Ergebnisfach – ein abgebrochener früherer Versuch
        // kann so weder weiterlaufen noch sein Ergebnis in einen neuen Versuch schreiben
        self.cancel.store(true, Ordering::SeqCst);
        self.cancel = Arc::new(AtomicBool::new(false));
        self.result = Arc::new(Mutex::new(None));
        self.url = LoginUrl::default();
        let (result, cancel, url, ctx) = (self.result.clone(), self.cancel.clone(), self.url.clone(), ctx.clone());
        std::thread::spawn(move || {
            let res = (|| -> Result<rmcore::nextcloud::LoginResult, String> {
                let ls = rmcore::nextcloud::login_start(&server)?;
                open_login_page(&ls.login_url, &url, &ctx)?;
                for _ in 0..300 {
                    if cancel.load(Ordering::SeqCst) {
                        return Err("abgebrochen".into());
                    }
                    if let Some(r) = rmcore::nextcloud::login_poll(&ls)? {
                        return Ok(r);
                    }
                    std::thread::sleep(std::time::Duration::from_secs(2));
                }
                Err("Keine Anmeldung innerhalb von 10 Minuten.".into())
            })();
            *result.lock().unwrap() = Some(res);
            ctx.request_repaint();
        });
    }

    fn show(&mut self, ctx: &egui::Context, data: &VaultData) -> Outcome {
        if let LoginState::Waiting = self.state {
            if let Some(r) = self.result.lock().unwrap().take() {
                match r {
                    Ok(l) => self.state = LoginState::Done(l),
                    Err(e) => {
                        self.state = LoginState::Idle;
                        if e != "abgebrochen" {
                            self.error = e;
                        }
                    }
                }
            }
        }
        let title = if self.download { "Tresor aus Nextcloud laden" } else { "Nextcloud verbinden" };
        modal(ctx, "nextcloud", 580.0, title, |ui| {
            let mut out = Outcome::Keep;
            match &self.state {
                LoginState::Idle => {
                    hint(ui, "Der Tresor liegt dort nur verschlüsselt (Ende-zu-Ende mit deinem Master-Passwort). Die Anmeldung erfolgt im Browser; Nextcloud erzeugt dafür ein eigenes App-Passwort.");
                    ui.add_space(6.0);
                    ui.horizontal(|ui| {
                        ui.label("Nextcloud-Adresse");
                        ui.add(egui::TextEdit::singleline(&mut self.server).desired_width((ui.available_width() - 8.0).max(120.0)).hint_text("https://cloud.firma.de"));
                    });
                    error_line(ui, &self.error);
                    let mut login = false;
                    footer(ui, |ui| {
                        if ui.button("Abbrechen").clicked() || escape_pressed(ctx) {
                            out = Outcome::Close;
                        }
                        login = primary_button(ui, "Im Browser anmelden").clicked();
                    });
                    if login {
                        self.start_login(ctx);
                    }
                }
                LoginState::Waiting => {
                    ui.horizontal(|ui| {
                        ui.spinner();
                        ui.label("Bitte im geöffneten Browserfenster bei der Nextcloud anmelden und den Zugriff erlauben …");
                    });
                    error_line(ui, &self.url.lock().unwrap().problem);
                    let mut cancel = false;
                    footer(ui, |ui| {
                        cancel = ui.button("Abbrechen").clicked();
                        copy_login_url(ui, &self.url);
                    });
                    if cancel {
                        self.cancel.store(true, Ordering::SeqCst);
                        self.state = LoginState::Idle;
                    }
                }
                LoginState::Done(l) => {
                    ui.colored_label(ok_color(ui), format!("Angemeldet als „{}“ bei {}", l.user, l.server));
                    ui.add_space(6.0);
                    egui::Grid::new("nc-grid").num_columns(2).spacing([12.0, 8.0]).show(ui, |ui| {
                        ui.label("Datei in der Nextcloud");
                        ui.add(egui::TextEdit::singleline(&mut self.remote_path).desired_width(320.0));
                        ui.end_row();
                        if !self.download {
                            ui.label("Master-Passwort bestätigen");
                            ui.add(egui::TextEdit::singleline(&mut self.master_password).password(true).desired_width(260.0)).secret();
                            ui.end_row();
                        }
                    });
                    if !self.download {
                        confirm_master(ui, data, &self.master_password, &mut self.import_keys, "auf einem fremden Server");
                    } else {
                        hint(ui, "Die Datei wird heruntergeladen und anschließend mit dem Master-Passwort entsperrt.");
                    }
                    error_line(ui, &self.error);
                    let mut go = false;
                    footer(ui, |ui| {
                        if ui.button("Abbrechen").clicked() || escape_pressed(ctx) {
                            out = Outcome::Close;
                        }
                        go = primary_button(ui, if self.download { "Laden" } else { "Verbinden" }).clicked();
                    });
                    if go {
                        let path = self.remote_path.trim().trim_matches('/').to_string();
                        if path.is_empty() || path.contains("..") || path.chars().any(|c| c.is_control()) {
                            self.error = "Bitte einen gültigen Dateipfad angeben, z. B. RemoteManagerIntegriert/vault-integriert.rmv".into();
                        } else {
                            let cfg = rmcore::nextcloud::Config { server: l.server.clone(), user: l.user.clone(), remote_path: path, etag: String::new(), pending: false };
                            out = if self.download {
                                Outcome::NcDownload { cfg, app_password: l.app_password.clone() }
                            } else {
                                Outcome::NcConnected { cfg, app_password: l.app_password.clone(), master_password: self.master_password.clone(), import_keys: self.import_keys }
                            };
                        }
                    }
                }
            }
            out
        })
    }
}

// ---------------- OneDrive verbinden / laden ----------------

/// Ergebnis der Microsoft-Anmeldung: Token und Anzeigename des Kontos
type OdLoginResult = Result<(onedrive::Tokens, String), String>;

enum OdLogin {
    Idle,
    Waiting,
    Done { tokens: onedrive::Tokens, account: String },
}

pub struct OdConnect {
    /// true: neuer Rechner (Tresor laden), false: vorhandenen Tresor verbinden
    download: bool,
    mode: onedrive::Mode,
    file: String,
    client_id: String,
    tenant: String,
    remote_path: String,
    master_password: String,
    import_keys: bool,
    pub error: String,
    login: OdLogin,
    url: LoginUrl,
    result: Arc<Mutex<Option<OdLoginResult>>>,
    cancel: Arc<AtomicBool>,
}

impl Drop for OdConnect {
    fn drop(&mut self) {
        self.cancel.store(true, Ordering::SeqCst);
    }
}

impl OdConnect {
    /// `previous`: bisherige Verbindung dieses Tresors – ihre Angaben werden vorbelegt
    pub fn new(download: bool, previous: Option<&onedrive::Config>) -> Self {
        let default_file = onedrive::default_folder_file().map(|p| p.display().to_string()).unwrap_or_default();
        OdConnect {
            download,
            mode: previous.map(|c| c.mode).unwrap_or_default(),
            file: previous.map(|c| c.file.clone()).filter(|f| !f.is_empty()).unwrap_or(default_file),
            client_id: previous.map(|c| c.client_id.clone()).unwrap_or_default(),
            tenant: previous.map(|c| c.tenant.clone()).unwrap_or_default(),
            remote_path: previous.map(|c| c.remote_path.clone()).filter(|p| !p.is_empty()).unwrap_or_else(|| onedrive::DEFAULT_REMOTE_PATH.into()),
            master_password: String::new(),
            import_keys: true,
            error: String::new(),
            login: OdLogin::Idle,
            url: LoginUrl::default(),
            result: Arc::new(Mutex::new(None)),
            cancel: Arc::new(AtomicBool::new(false)),
        }
    }

    fn start_login(&mut self, ctx: &egui::Context) {
        self.error.clear();
        let login = match onedrive::login_begin(&self.client_id, &self.tenant) {
            Ok(l) => l,
            Err(e) => {
                self.error = e;
                return;
            }
        };
        self.login = OdLogin::Waiting;
        self.url = LoginUrl::default();
        self.cancel.store(true, Ordering::SeqCst);
        self.cancel = Arc::new(AtomicBool::new(false));
        self.result = Arc::new(Mutex::new(None));
        let (result, cancel, url, ctx) = (self.result.clone(), self.cancel.clone(), self.url.clone(), ctx.clone());
        std::thread::spawn(move || {
            let res = open_login_page(&login.url, &url, &ctx).and_then(|_| login.wait(&cancel)).map(|t| {
                let account = onedrive::account_name(&t.access).unwrap_or_default();
                (t, account)
            });
            *result.lock().unwrap() = Some(res);
            ctx.request_repaint();
        });
    }

    fn show(&mut self, ctx: &egui::Context, data: &VaultData, vault_path: &str) -> Outcome {
        if let OdLogin::Waiting = self.login {
            if let Some(r) = self.result.lock().unwrap().take() {
                match r {
                    Ok((tokens, account)) => self.login = OdLogin::Done { tokens, account },
                    Err(e) => {
                        self.login = OdLogin::Idle;
                        if e != "abgebrochen" {
                            self.error = e;
                        }
                    }
                }
            }
        }
        let title = if self.download { "Tresor aus OneDrive laden" } else { "OneDrive verbinden" };
        modal(ctx, "onedrive", 640.0, title, |ui| {
            let mut out = Outcome::Keep;
            if let OdLogin::Waiting = self.login {
                ui.horizontal(|ui| {
                    ui.spinner();
                    ui.label("Bitte im geöffneten Browserfenster bei Microsoft anmelden und den Zugriff erlauben …");
                });
                error_line(ui, &self.url.lock().unwrap().problem);
                let mut cancel = false;
                footer(ui, |ui| {
                    cancel = ui.button("Abbrechen").clicked();
                    copy_login_url(ui, &self.url);
                });
                if cancel {
                    self.cancel.store(true, Ordering::SeqCst);
                    self.login = OdLogin::Idle;
                }
                return out;
            }
            let signed_in = matches!(self.login, OdLogin::Done { .. });
            hint(ui, "Der Tresor liegt in OneDrive nur verschlüsselt (Ende-zu-Ende mit deinem Master-Passwort).");
            ui.add_space(4.0);
            if !signed_in {
                ui.radio_value(&mut self.mode, onedrive::Mode::Folder, "OneDrive-Ordner auf diesem Rechner");
                ui.indent("od-ordner", |ui| hint(ui, "Der OneDrive-Client überträgt die Datei. Keine Anmeldung im Programm nötig."));
                ui.radio_value(&mut self.mode, onedrive::Mode::Graph, "Direkt mit Microsoft-Anmeldung");
                ui.indent("od-direkt", |ui| hint(ui, "Das Programm lädt selbst hoch und herunter – auch ohne OneDrive-Client, z. B. unter Linux. Braucht eine App-Registrierung in Microsoft Entra."));
                ui.add_space(6.0);
            }
            let field = (ui.available_width() - 220.0).max(160.0);
            match (self.mode, &self.login) {
                (onedrive::Mode::Folder, _) => {
                    egui::Grid::new("od-folder").num_columns(2).spacing([12.0, 8.0]).show(ui, |ui| {
                        ui.label("Datei im OneDrive-Ordner");
                        ui.horizontal(|ui| {
                            ui.add(egui::TextEdit::singleline(&mut self.file).desired_width(field - 46.0).hint_text("…/OneDrive/RemoteManagerIntegriert/vault-integriert.rmv"));
                            if ui.button("…").on_hover_text("Datei wählen").clicked() {
                                let mut dlg = rfd::FileDialog::new().set_title("Abgleichsdatei im OneDrive-Ordner").add_filter("Tresor", &["rmv"]).set_file_name("vault.rmv");
                                if let Some(root) = onedrive::onedrive_root() {
                                    dlg = dlg.set_directory(root);
                                }
                                let picked = if self.download { dlg.pick_file() } else { dlg.save_file() };
                                if let Some(p) = picked {
                                    self.file = p.display().to_string();
                                }
                            }
                        });
                        ui.end_row();
                    });
                    if onedrive::onedrive_root().is_none() {
                        hint(ui, "Auf diesem Rechner wurde kein OneDrive-Ordner gefunden – bitte eine Datei in dem Ordner angeben, den dein OneDrive-Client synchronisiert.");
                    }
                }
                (onedrive::Mode::Graph, OdLogin::Done { account, .. }) => {
                    ui.colored_label(ok_color(ui), if account.is_empty() { "Bei Microsoft angemeldet".to_string() } else { format!("Angemeldet als „{account}“") });
                    ui.add_space(4.0);
                    egui::Grid::new("od-graph-path").num_columns(2).spacing([12.0, 8.0]).show(ui, |ui| {
                        ui.label("Datei in OneDrive");
                        ui.add(egui::TextEdit::singleline(&mut self.remote_path).desired_width(field));
                        ui.end_row();
                    });
                }
                (onedrive::Mode::Graph, _) => {
                    egui::Grid::new("od-graph").num_columns(2).spacing([12.0, 8.0]).show(ui, |ui| {
                        ui.label("Anwendungs-ID");
                        ui.add(egui::TextEdit::singleline(&mut self.client_id).desired_width(field).hint_text("00000000-0000-0000-0000-000000000000"));
                        ui.end_row();
                        ui.label("Mandant");
                        ui.add(egui::TextEdit::singleline(&mut self.tenant).desired_width(field).hint_text("firma.de oder Verzeichnis-ID (leer = common)"));
                        ui.end_row();
                    });
                    hint(
                        ui,
                        "App-Registrierung (einmalig, in Microsoft Entra unter „App-Registrierungen“): Plattform „Mobilgerät- und Desktopanwendungen“ mit Umleitungs-URI http://localhost, \
                         delegierte Microsoft-Graph-Berechtigungen Files.ReadWrite und offline_access. Die Anwendungs-ID steht danach unter „Übersicht“.",
                    );
                }
            }
            let ready = self.mode == onedrive::Mode::Folder || signed_in;
            if ready {
                if self.download {
                    hint(ui, "Die Datei wird übernommen und anschließend mit dem Master-Passwort entsperrt.");
                } else {
                    egui::Grid::new("od-master").num_columns(2).spacing([12.0, 8.0]).show(ui, |ui| {
                        ui.label("Master-Passwort bestätigen");
                        ui.add(egui::TextEdit::singleline(&mut self.master_password).password(true).desired_width(260.0)).secret();
                        ui.end_row();
                    });
                    confirm_master(ui, data, &self.master_password, &mut self.import_keys, "in der Cloud");
                }
            }
            error_line(ui, &self.error);
            let (mut go, mut login) = (false, false);
            footer(ui, |ui| {
                if ui.button("Abbrechen").clicked() || escape_pressed(ctx) {
                    out = Outcome::Close;
                }
                if ready {
                    go = primary_button(ui, if self.download { "Laden" } else { "Verbinden" }).clicked();
                } else {
                    login = primary_button(ui, "Bei Microsoft anmelden").clicked();
                }
            });
            if login {
                self.start_login(ctx);
            }
            if go {
                self.error.clear();
                match self.config(vault_path) {
                    Ok((cfg, tokens)) => {
                        let (access, refresh_token) = match tokens {
                            Some(t) => (Some(t.0), Some(t.1)),
                            None => (None, None),
                        };
                        out = if self.download {
                            Outcome::OdDownload { cfg, access, refresh_token }
                        } else {
                            Outcome::OdConnected { cfg, refresh_token, master_password: self.master_password.clone(), import_keys: self.import_keys }
                        };
                    }
                    Err(e) => self.error = e,
                }
            }
            out
        })
    }

    /// Eingaben prüfen; liefert die Konfiguration und bei der Direkt-Anmeldung (Zugriffstoken, Refresh-Token)
    fn config(&self, vault_path: &str) -> Result<(onedrive::Config, Option<(String, String)>), String> {
        match (self.mode, &self.login) {
            (onedrive::Mode::Folder, _) => {
                let file = onedrive::check_folder_file(std::path::Path::new(vault_path), &self.file)?;
                if self.download && !file.is_file() {
                    return Err(format!("{} gibt es nicht.", file.display()));
                }
                Ok((onedrive::Config { mode: onedrive::Mode::Folder, file: file.display().to_string(), ..Default::default() }, None))
            }
            (onedrive::Mode::Graph, OdLogin::Done { tokens, account }) => {
                if tokens.refresh.is_empty() {
                    return Err("Microsoft hat keine dauerhafte Anmeldung erteilt – fehlt der App-Registrierung die Berechtigung offline_access?".into());
                }
                let cfg = onedrive::Config {
                    mode: onedrive::Mode::Graph,
                    client_id: onedrive::check_client_id(&self.client_id)?,
                    tenant: onedrive::check_tenant(&self.tenant)?,
                    account: account.clone(),
                    remote_path: onedrive::check_remote_path(&self.remote_path)?,
                    ..Default::default()
                };
                Ok((cfg, Some((tokens.access.clone(), tokens.refresh.clone()))))
            }
            _ => Err("Bitte zuerst bei Microsoft anmelden.".into()),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Zeichnet einen Dialog ohne Bildschirm über mehrere Bilder; liefert seine Fläche nach jedem Bild
    fn frames(screen: egui::Vec2, zoom: f32, id: &str, dialog: &mut Dialog, data: &VaultData) -> Vec<egui::Rect> {
        let ctx = egui::Context::default();
        crate::widgets::setup_style(&ctx);
        ctx.set_zoom_factor(zoom);
        let area = egui::Id::unique(("rm-dialog", id));
        let mut rects = Vec::new();
        for i in 0..40 {
            let input = egui::RawInput {
                // wie egui-winit: Bildschirm in Punkten = Pixel / Zoom
                screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, screen / zoom)),
                time: Some(i as f64 / 60.0),
                ..Default::default()
            };
            let mut out = ctx.run_ui(input, |ui| {
                let _ = dialog.show(ui.ctx(), data, "");
            });
            out.textures_delta.clear();
            rects.push(ctx.memory(|m| m.area_rect(area)).expect("Dialog wurde nicht gezeichnet"));
        }
        rects
    }

    fn sample_data() -> VaultData {
        let mut data = VaultData::default();
        for n in 0..12 {
            data.credentials.push(Credential { name: format!("Anmeldung {n}"), user_name: format!("benutzer{n}"), password: "x".into(), ..Credential::new() });
        }
        let mut c = Connection::new(RDP);
        c.name = "Server".into();
        c.host = "server.example".into();
        data.connections.push(c);
        data
    }

    /// Ein Dialog muss gleich nach dem Öffnen seine Größe haben, darf nicht von Bild zu Bild wachsen und muss ganz auf den
    /// Bildschirm passen – sonst rutschen Titel und Knöpfe aus dem Bild (so geschehen bei „Zugangsdaten“: leeres weißes
    /// Feld über die ganze Höhe). Geprüft auch im Startfenster, im kleinsten Fenster und mit großer Schrift.
    fn dialogs_keep_their_size_and_fit_on_screen(screen: egui::Vec2, zoom: f32) {
        let data = sample_data();
        let empty = VaultData::default();
        let mut conn_settings = ConnEditor::new(data.connections[0].clone(), false);
        conn_settings.tab = 1;
        let mut ssh_defaults = DefaultsEditor::new(&data);
        ssh_defaults.tab = 1;
        let mut general_defaults = DefaultsEditor::new(&data);
        general_defaults.tab = 3;
        let mut general_defaults = general_defaults.with_updates(Updater::new(&std::env::temp_dir().join("rm-gibt-es-nicht"), false));
        general_defaults.auto_update = false;
        let mut with_server = data.clone();
        with_server.rustdesk_server = "http://rustdesk.example:21114".into();
        with_server.rustdesk_token = "x".into();
        let mut rustdesk_defaults = DefaultsEditor::new(&with_server).on_tab(TAB_RUSTDESK);
        rustdesk_defaults.error = "Die Adresse beginnt mit http:// – Token und Geräteliste gingen unverschlüsselt durchs Netz. Bitte eine https-Adresse verwenden oder „Unverschlüsselte Verbindung erlauben“ ankreuzen (nur im eigenen Netz oder über VPN).".into();
        let mut login_form = DefaultsEditor::new(&with_server).on_tab(TAB_RUSTDESK);
        login_form.login.form = true;
        login_form.login.note = Some((false, "Benutzername oder Kennwort ist falsch, oder das Konto ist nicht freigeschaltet.".into()));
        // läuft, ohne je fertig zu werden
        let mut login_waits = DefaultsEditor::new(&with_server).on_tab(TAB_RUSTDESK);
        (login_waits.login.running, login_waits.login.browser) = (Some(Default::default()), true);
        let mut login_choice = DefaultsEditor::new(&with_server).on_tab(TAB_RUSTDESK);
        login_choice.login.choices = (1..=5).map(|i| format!("anmeldedienst-{i}")).collect();
        let mut without = with_server.clone();
        without.rustdesk_off = true;
        // halbfertige Angaben in ausgeblendeten Feldern werden weder gespeichert noch bemängelt
        let mut off = DefaultsEditor::new(&with_server).on_tab(TAB_RUSTDESK);
        (off.values.rustdesk_off, off.values.rustdesk_server) = (true, "kaputt".into());
        assert!(off.check_rustdesk().is_ok() && off.values.rustdesk_server == with_server.rustdesk_server && off.changed());
        let devices: Vec<rdserver::Device> = (0..60)
            .map(|i| rdserver::Device { id: format!("{}", 100_000_000 + i), alias: format!("Gerät {i}"), host_name: format!("PC-{i:03}"), user: "eva".into(), group: "Büro".into(), ..Default::default() })
            .collect();
        let listing = rdserver::Listing { devices, warnings: vec!["Adressbücher: Dem API-Token fehlt die Berechtigung (Lesen).".into()], complete: false };
        let mut import = ImportDlg::new();
        import.path.clear(); // nie die echte mRemoteNG-Datei lesen
        let mut od_graph = OdConnect::new(false, None);
        od_graph.mode = onedrive::Mode::Graph;
        let mut od_signed_in = OdConnect::new(false, None);
        od_signed_in.mode = onedrive::Mode::Graph;
        od_signed_in.login = OdLogin::Done { tokens: onedrive::Tokens { access: "a".into(), refresh: "r".into() }, account: "Test Benutzer".into() };
        // Passwortmanager: nie die echten Einstellungen dieses Rechners lesen
        let nowhere = std::path::Path::new("C:/gibt/es/nicht/test.rmv");
        let mut pm_passbolt = crate::pmui::PmSettings::new(nowhere, [false, false]);
        pm_passbolt.tab = 1;
        pm_passbolt.pb.mfa = pm::Mfa::Secret;
        pm_passbolt.pb_status = "Verbindung in Ordnung – 12 Einträge.".into();
        let pm_unlock = crate::pmui::PmUnlock {
            provider: Provider::Passbolt,
            ops: vec![crate::pmui::PmOp::Connect { conn: data.connections[0].clone(), cred: Credential::new() }],
            need_password: true,
            need_code: true,
            password: Default::default(),
            code: Default::default(),
            remember: false,
            error: "Passbolt: Entsperren fehlgeschlagen: logging in: authentication failed, check your private key and password".into(),
            busy: false,
            ticket: 1,
        };
        let entries: Vec<pm::Entry> = (0..40)
            .map(|i| pm::Entry { id: format!("{i:08}-0000-4000-8000-000000000000"), name: format!("Server {i}"), user: "admin".into(), uri: "rdp://srv".into(), ssh_key: i % 7 == 0 })
            .collect();
        let mut with_pm = data.clone();
        with_pm.credentials.insert(0, Credential { name: "Privat NAS".into(), user_name: "anna".into(), source: SOURCE_BITWARDEN.into(), source_id: "11111111-2222-4333-8444-555555555555".into(), ..Credential::new() });
        let pm_cred = CredEditor::new(&with_pm, Some(&with_pm.credentials[0].id.clone()), false);
        let rdp_ask = |what: rmcore::freerdp::Question| {
            let conn = data.connections[0].clone();
            let opts = options::Resolved::new(&data, &conn);
            let job = rmcore::launch::Job { conn, cred: None, opts, cleanup: String::new(), launch_mode: String::new(), action: Default::default(), session: Default::default(), password: Default::default(), device_key: Default::default() };
            Dialog::RdpAsk(Box::new(RdpAsk::new(rmcore::launch::Ask { job, what })))
        };
        let changed = rmcore::freerdp::Question::Certificate { fingerprint: vec!["a8"; 32].join(":"), store: PathBuf::new() };
        let mut cases: Vec<(&str, &str, Dialog, &VaultData)> = vec![
            ("RDP-Anmeldung", "rdplogin", rdp_ask(rmcore::freerdp::Question::Login { error: "Benutzername oder Kennwort ist falsch.".into() }), &data),
            ("RDP-Zertifikat", "rdpcert", rdp_ask(changed), &data),
            ("RDP ohne NLA", "rdpnonla", rdp_ask(rmcore::freerdp::Question::NoNla), &data),
            ("Passwortmanager Bitwarden", "pm", Dialog::PmSettings(Box::new(crate::pmui::PmSettings::new(nowhere, [true, false]))), &data),
            ("Passwortmanager Passbolt", "pm", Dialog::PmSettings(Box::new(pm_passbolt)), &data),
            ("Passwortmanager entsperren", "pmunlock", Dialog::PmUnlock(Box::new(pm_unlock)), &data),
            ("Eintrag wählen", "pmpick", Dialog::PmPicker(Box::new(crate::pmui::PmPicker::new(Provider::Bitwarden, String::new(), entries))), &data),
            ("Zugangsdaten aus Bitwarden", "creds", Dialog::Credentials(Box::new(pm_cred)), &with_pm),
            ("Zugangsdaten", "creds", Dialog::Credentials(Box::new(CredEditor::new(&data, None, false))), &data),
            ("Zugangsdaten (leer)", "creds", Dialog::Credentials(Box::new(CredEditor::new(&empty, None, false))), &empty),
            ("Verbindung", "conn", Dialog::Connection(Box::new(ConnEditor::new(Connection::new(RDP), true))), &data),
            ("Verbindung SSH", "conn", Dialog::Connection(Box::new(ConnEditor::new(Connection::new(SSH), true))), &data),
            ("Verbindung Einstellungen", "conn", Dialog::Connection(Box::new(conn_settings)), &data),
            ("Standard RDP", "defaults", Dialog::Defaults(Box::new(DefaultsEditor::new(&data))), &data),
            ("Standard SSH", "defaults", Dialog::Defaults(Box::new(ssh_defaults)), &data),
            ("Verbindung RustDesk", "conn", Dialog::Connection(Box::new(ConnEditor::new(Connection::new(RUSTDESK), true))), &data),
            ("Standard RustDesk", "defaults", Dialog::Defaults(Box::new(rustdesk_defaults)), &with_server),
            ("Anmeldung mit Kennwort", "defaults", Dialog::Defaults(Box::new(login_form)), &with_server),
            ("Anmeldung im Browser läuft", "defaults", Dialog::Defaults(Box::new(login_waits)), &with_server),
            ("Anmeldedienst wählen", "defaults", Dialog::Defaults(Box::new(login_choice)), &with_server),
            ("Standard ohne RustDesk", "defaults", Dialog::Defaults(Box::new(DefaultsEditor::new(&without).on_tab(TAB_RUSTDESK))), &without),
            ("Verbindung ohne RustDesk", "conn", Dialog::Connection(Box::new(ConnEditor::new(Connection::new(SSH), true))), &without),
            ("RustDesk-Geräte", "devices", Dialog::Devices(Box::new(DeviceDlg::with(Ok(listing)))), &with_server),
            ("RustDesk-Geräte Fehler", "devices", Dialog::Devices(Box::new(DeviceDlg::with(Err("Der RustDesk-Server lehnt das API-Token ab (ungültig oder abgelaufen).".into())))), &with_server),
            ("RustDesk-Geräte ohne Server", "devices", Dialog::Devices(Box::new(DeviceDlg::new())), &data),
            ("Übernahme", "takeover", Dialog::Takeover(Box::new(TakeoverDlg::new(true, Some("C:/gibt/es/nicht/vault.rmv".into())))), &data),
            ("Übernahme beim Start", "takeover", Dialog::Takeover(Box::new(TakeoverDlg::for_new_vault(Some("C:/gibt/es/nicht/vault.rmv".into()), true))), &empty),
            ("Übernahme aus der Nextcloud", "takeover", Dialog::Takeover(Box::new(TakeoverDlg::downloaded("Nextcloud: RemoteManager/vault.rmv".into(), String::new(), true))), &empty),
            ("Standard Allgemein", "defaults", Dialog::Defaults(Box::new(general_defaults)), &data),
            ("Import", "import", Dialog::Import(Box::new(import)), &data),
            ("Nextcloud", "nextcloud", Dialog::NcConnect(Box::new(NcConnect::new(false))), &data),
            ("OneDrive Ordner", "onedrive", Dialog::OdConnect(Box::new(OdConnect::new(false, None))), &data),
            ("OneDrive laden", "onedrive", Dialog::OdConnect(Box::new(OdConnect::new(true, None))), &data),
            ("OneDrive direkt", "onedrive", Dialog::OdConnect(Box::new(od_graph)), &data),
            ("OneDrive angemeldet", "onedrive", Dialog::OdConnect(Box::new(od_signed_in)), &data),
            ("Passwort", "chpw", Dialog::ChangePassword { current: String::new(), pw: String::new(), pw2: String::new(), error: String::new() }, &data),
            ("Anderes Passwort", "syncpw", Dialog::SyncPassword { cloud: Cloud::OneDrive, pw: String::new(), error: String::new() }, &data),
            ("Rückfrage", "confirm", Dialog::Confirm { text: "Löschen?".into(), action: Action::DeleteConnections(Vec::new()) }, &data),
            ("Schon offen", "open", Dialog::AlreadyOpen { name: "Werkstatt".into(), action: rustdesk::Action::Files }, &data),
            ("Eingabe", "input", Dialog::Input { title: "Neuer Ordner".into(), label: "Name".into(), value: String::new(), kind: InputKind::NewFolder { parent: String::new() }, error: String::new() }, &data),
            ("Meldung", "msg", Dialog::Message { title: "Titel".into(), text: "Text".into() }, &data),
        ];
        let mut problems = Vec::new();
        for (name, id, dialog, data) in cases.iter_mut() {
            let rects = frames(screen, zoom, id, dialog, data);
            // egui zeichnet nur bei Bedarf neu (beim Öffnen etwa 5 Bilder Einblenden) – danach muss die Größe stehen
            let (settled, last) = (rects[3], rects[rects.len() - 1]);
            let visible = egui::Rect::from_min_size(egui::Pos2::ZERO, screen / zoom);
            if (settled.height() - last.height()).abs() > 1.0 {
                problems.push(format!("{name} ({screen:?}, Zoom {zoom}): wächst weiter – Höhe {:.0} -> {:.0}", settled.height(), last.height()));
            } else if !visible.expand(0.5).contains_rect(last) {
                problems.push(format!("{name} ({screen:?}, Zoom {zoom}): ragt aus dem Bildschirm – {last:?}"));
            }
        }
        assert!(problems.is_empty(), "{}", problems.join("\n"));
    }

    /// Tippen und Enter schickt eine Eingabe ab (das Feld hat von allein den Fokus)
    /// Anmeldung am RustDesk-Server mit allem, was dazugehört, gegen einen Testserver auf diesem Rechner (siehe `free_server_live` in tests/rustdesk.rs).
    /// Es öffnet sich der Standardbrowser.
    /// RustDesk-Kennwort: gespeichert nur auf Wunsch, und ein anderes Gerät bekommt es nie
    #[test]
    fn stores_a_rustdesk_password_only_on_request() {
        let mut data = VaultData::default();
        data.rustdesk_session = rmcore::session::SessionServer { address: "rd.example".into(), key: "KEY=".into(), ..Default::default() };
        let mut c = Connection::new(RUSTDESK);
        (c.name, c.host) = ("Werkstatt".into(), "123456789".into());
        let edit = |data: &VaultData, c: &Connection, f: &dyn Fn(&mut ConnEditor)| {
            let mut e = ConnEditor::new(c.clone(), false);
            e.load_password(data);
            f(&mut e);
            match e.validate(data, false) {
                Outcome::SaveConnection { conn, .. } => Ok(conn),
                _ => Err(e.error),
            }
        };
        let c = edit(&data, &c, &|_| {}).unwrap();
        assert!(c.options.is_empty(), "anfangs nicht gespeichert");
        assert!(edit(&data, &c, &|e| e.store_password = Some(true)).unwrap_err().contains("Kennwort eingeben"));
        let c = edit(&data, &c, &|e| (e.store_password, e.password) = (Some(true), "geheim".to_string().into())).unwrap();
        assert_eq!(data.rustdesk_password(&c), Some("geheim"));
        // nur umbenannt: bleibt
        let same = edit(&data, &c, &|e| e.conn.name = "Anders".into()).unwrap();
        assert_eq!(same.options, c.options);
        // Art hin und zurück: gilt weiter, was im Fenster steht
        let back = edit(&data, &c, &|e| e.conn.options.clear()).unwrap();
        assert_eq!(data.rustdesk_password(&back), Some("geheim"));
        // andere ID, Haken weg, andere Art: entfernt
        for f in [
            &(|e: &mut ConnEditor| (e.conn.host, e.store_password) = ("987654321".into(), Some(false))) as &dyn Fn(&mut ConnEditor),
            &|e| e.store_password = Some(false),
            &|e| e.conn.kind = SSH.into(),
        ] {
            let gone = edit(&data, &c, f).unwrap();
            assert!(data.rustdesk_password(&gone).is_none() && !gone.options.iter().any(|s| s.value.contains("geheim")));
        }
        // Geräte, die der installierte Client öffnet, bekommen keins
        assert!(edit(&data, &c, &|e| e.conn.host = "10.0.0.1".into()).unwrap_err().contains("installierte"));
        // während des Bearbeitens kommt ein anderer Server herein: nicht an ihn binden
        let mut e = ConnEditor::new(c.clone(), false);
        e.load_password(&data);
        let mut other = data.clone();
        other.rustdesk_session.key = "ANDERER=".into();
        assert!(matches!(e.validate(&other, false), Outcome::SaveConnection { conn, .. } if conn.options == c.options));
        // ein anderer Server ist eingestellt: weder anzeigen noch still wegwerfen
        data.rustdesk_session.key = "ANDERER=".into();
        assert!(data.rustdesk_password(&c).is_none());
        assert_eq!(edit(&data, &c, &|e| e.conn.name = "Anders".into()).unwrap().options, c.options);
    }

    #[test]
    #[ignore]
    fn rustdesk_login_live() {
        let url = rdserver::check_server(&std::env::var("RM_SCTG").expect("RM_SCTG"), false).unwrap();
        assert!(rmcore::http::is_local_http(&url), "nur ein Testserver auf diesem Rechner");
        let mut login = RdLogin::start(&egui::Context::default(), url, RdHow::Browser(None));
        for _ in 0..100 {
            if let Some(token) = login.take() {
                assert!(!token.is_empty() && login.running.is_none() && login.note.as_ref().is_some_and(|n| n.0));
                return;
            }
            std::thread::sleep(std::time::Duration::from_millis(100));
        }
        panic!("nicht angemeldet: {:?}", login.note);
    }

    #[test]
    fn enter_submits_input() {
        let ctx = egui::Context::default();
        let data = VaultData::default();
        let mut d = Dialog::Input { title: "Neuer Ordner".into(), label: "Name".into(), value: String::new(), kind: InputKind::NewFolder { parent: String::new() }, error: String::new() };
        let key = |pressed| egui::Event::Key { key: egui::Key::Enter, physical_key: None, pressed, repeat: false, modifiers: Default::default() };
        let mut sent = 0;
        for (i, events) in [vec![], vec![], vec![egui::Event::Text("Lager".into())], vec![key(true)], vec![key(false)]].into_iter().enumerate() {
            let input = egui::RawInput { screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(900.0, 560.0))), time: Some(i as f64 * 0.1), events, focused: true, ..Default::default() };
            let mut out = ctx.run_ui(input, |ui| {
                if !matches!(d.show(ui.ctx(), &data, ""), Outcome::Keep) {
                    sent += 1;
                }
            });
            out.textures_delta.clear();
        }
        assert_eq!(sent, 1);
        assert!(matches!(d, Dialog::Input { value, .. } if value == "Lager"));
    }

    // je Bildschirm ein Test, damit sie nebeneinander laufen
    #[test]
    fn dialogs_fit_notebook() {
        dialogs_keep_their_size_and_fit_on_screen(egui::vec2(1366.0, 768.0), 1.0);
    }

    #[test]
    fn dialogs_fit_full_hd() {
        dialogs_keep_their_size_and_fit_on_screen(egui::vec2(1920.0, 1040.0), 1.0);
    }

    #[test]
    fn dialogs_fit_full_hd_large_font() {
        dialogs_keep_their_size_and_fit_on_screen(egui::vec2(1920.0, 1040.0), 1.3);
    }

    // Startfenster und kleinstes Fenster: die Mindestgröße gilt in Punkten, also unabhängig von der Schriftgröße
    #[test]
    fn dialogs_fit_start_window() {
        dialogs_keep_their_size_and_fit_on_screen(crate::widgets::START_SIZE.into(), 1.0);
    }

    #[test]
    fn dialogs_fit_smallest_window() {
        dialogs_keep_their_size_and_fit_on_screen(crate::widgets::MIN_SIZE.into(), 1.0);
    }
}
