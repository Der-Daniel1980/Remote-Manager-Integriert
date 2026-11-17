//! Dialoge (modal): Verbindung, Zugangsdaten, Standard-Einstellungen, mRemoteNG-Import, Passwort ändern, Rückfragen.

use crate::widgets::*;
use eframe::egui::{self, RichText};
use rmcore::model::*;
use rmcore::options;
use std::path::PathBuf;
use std::process::Command;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

pub enum Outcome {
    Keep,
    Close,
    SaveConnection { conn: Connection, is_new: bool, connect: bool },
    OpenCredentials { select: Option<String> },
    ApplyCredentials { creds: Vec<Credential>, selected: Option<String> },
    ApplyDefaults(Box<DefaultsEditor>),
    Import { path: PathBuf, take_rdp: bool },
    ChangePassword { current: String, new: String },
    Confirmed(Action),
    WinCredChoice { remove: bool },
    /// Nextcloud verbunden (Tresor entsperrt): Master-Passwort wird noch von der App geprüft
    NcConnected { cfg: rmcore::nextcloud::Config, app_password: String, master_password: String, import_keys: bool },
    /// Neuer Rechner: Tresor aus der Nextcloud laden
    NcDownload { cfg: rmcore::nextcloud::Config, app_password: String },
    SyncPassword(String),
    InputDone { kind: InputKind, value: String },
}

#[derive(Clone)]
pub enum Action {
    DeleteConnections(Vec<String>),
    EnableAutoUnlock,
    NcDisconnect,
}

pub enum Dialog {
    Message { title: String, text: String },
    Confirm { text: String, yes: String, action: Action },
    Connection(Box<ConnEditor>),
    Credentials(Box<CredEditor>),
    Defaults(Box<DefaultsEditor>),
    Import(Box<ImportDlg>),
    ChangePassword { current: String, pw: String, pw2: String, error: String },
    #[cfg_attr(not(windows), allow(dead_code))]
    WinCredConflict { host: String, user: String },
    NcConnect(Box<NcConnect>),
    SyncPassword { pw: String, error: String },
    Input { title: String, label: String, value: String, kind: InputKind, error: String },
}

fn modal<R>(ctx: &egui::Context, id: &str, width: f32, title: &str, body: impl FnOnce(&mut egui::Ui) -> R) -> R {
    egui::Modal::new(egui::Id::unique(("rm-dialog", id)))
        .show(ctx, |ui| {
            ui.set_width(width);
            // Platz bis zur Bildschirmhöhe statt der Dialoghöhe des letzten Bilds (egui-Standard): sonst wachsen
            // Bildlaufbereiche erst nach und nach auf ihre Größe, und was die volle Höhe nutzt, wächst mit jedem Bild
            ui.set_max_height((ctx.content_rect().height() - 48.0).max(200.0));
            ui.heading(title);
            ui.add_space(6.0);
            body(ui)
        })
        .inner
}

fn escape_pressed(ctx: &egui::Context) -> bool {
    ctx.input(|i| i.key_pressed(egui::Key::Escape))
}

impl Dialog {
    pub fn show(&mut self, ctx: &egui::Context, data: &VaultData, vault_path: &str) -> Outcome {
        match self {
            Dialog::Message { title, text } => modal(ctx, "msg", 460.0, title, |ui| {
                ui.label(text.as_str());
                ui.add_space(10.0);
                if ui.button("   OK   ").clicked() || ctx.input(|i| i.key_pressed(egui::Key::Enter)) || escape_pressed(ctx) {
                    return Outcome::Close;
                }
                Outcome::Keep
            }),
            Dialog::Confirm { text, yes, action } => modal(ctx, "confirm", 440.0, "Remote Manager", |ui| {
                ui.label(text.as_str());
                ui.add_space(10.0);
                let mut out = Outcome::Keep;
                ui.horizontal(|ui| {
                    if ui.button(yes.as_str()).clicked() {
                        out = Outcome::Confirmed(action.clone());
                    }
                    if ui.button("Abbrechen").clicked() || escape_pressed(ctx) {
                        out = Outcome::Close;
                    }
                });
                out
            }),
            Dialog::WinCredConflict { host, user } => modal(ctx, "wincred", 480.0, "Gespeicherte Windows-Anmeldung", |ui| {
                ui.label(format!(
                    "Für „{host}“ ist in Windows bereits eine von mstsc gespeicherte Anmeldung vorhanden (Benutzer: {user}).\n\n\
                     mstsc würde diese evtl. statt der Zugangsdaten aus dem Remote Manager verwenden. Jetzt entfernen?"
                ));
                ui.add_space(10.0);
                let mut out = Outcome::Keep;
                ui.horizontal(|ui| {
                    if ui.button("Entfernen und verbinden").clicked() {
                        out = Outcome::WinCredChoice { remove: true };
                    }
                    if ui.button("Trotzdem verbinden").clicked() {
                        out = Outcome::WinCredChoice { remove: false };
                    }
                    if ui.button("Abbrechen").clicked() || escape_pressed(ctx) {
                        out = Outcome::Close;
                    }
                });
                out
            }),
            Dialog::Connection(e) => e.show(ctx, data),
            Dialog::Credentials(e) => e.show(ctx, data),
            Dialog::Defaults(e) => e.show(ctx, data),
            Dialog::Import(e) => e.show(ctx),
            Dialog::NcConnect(e) => e.show(ctx, data),
            Dialog::SyncPassword { pw, error } => modal(ctx, "syncpw", 440.0, "Nextcloud – anderes Master-Passwort", |ui| {
                ui.label("Die Datei in der Nextcloud ist mit einem anderen Master-Passwort verschlüsselt (wurde es auf einem anderen Rechner geändert?).\n\nBitte dieses Passwort eingeben – es gilt danach auch hier.");
                ui.add_space(6.0);
                let r = ui.add(egui::TextEdit::singleline(pw).password(true).desired_width(300.0));
                if !r.has_focus() && ui.memory(|m| m.focused().is_none()) {
                    r.request_focus();
                }
                if !error.is_empty() {
                    ui.colored_label(err_color(ui), error.as_str());
                }
                let enter = r.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
                let mut out = Outcome::Keep;
                ui.horizontal(|ui| {
                    if ui.button("Übernehmen").clicked() || enter {
                        out = Outcome::SyncPassword(pw.clone());
                    }
                    if ui.button("Später").clicked() || escape_pressed(ctx) {
                        out = Outcome::Close;
                    }
                });
                out
            }),
            Dialog::Input { title, label, value, kind, error } => modal(ctx, "input", 420.0, title, |ui| {
                ui.label(label.as_str());
                let r = ui.add(egui::TextEdit::singleline(value).desired_width(380.0));
                if !r.has_focus() && ui.memory(|m| m.focused().is_none()) {
                    r.request_focus();
                }
                if !error.is_empty() {
                    ui.colored_label(err_color(ui), error.as_str());
                }
                let enter = r.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
                let mut out = Outcome::Keep;
                ui.horizontal(|ui| {
                    if ui.button("OK").clicked() || enter {
                        out = Outcome::InputDone { kind: kind.clone(), value: value.clone() };
                    }
                    if ui.button("Abbrechen").clicked() || escape_pressed(ctx) {
                        out = Outcome::Close;
                    }
                });
                out
            }),
            Dialog::ChangePassword { current, pw, pw2, error } => modal(ctx, "chpw", 420.0, "Master-Passwort ändern", |ui| {
                egui::Grid::new("chpw-grid").num_columns(2).spacing([12.0, 8.0]).show(ui, |ui| {
                    ui.label("Aktuelles Passwort");
                    ui.add(egui::TextEdit::singleline(current).password(true));
                    ui.end_row();
                    ui.label("Neues Passwort");
                    ui.add(egui::TextEdit::singleline(pw).password(true));
                    ui.end_row();
                    ui.label("Wiederholen");
                    ui.add(egui::TextEdit::singleline(pw2).password(true));
                    ui.end_row();
                });
                hint(ui, &format!("Tresor: {vault_path}"));
                if !error.is_empty() {
                    ui.colored_label(err_color(ui), error.as_str());
                }
                ui.add_space(8.0);
                let mut out = Outcome::Keep;
                ui.horizontal(|ui| {
                    if ui.button("Ändern").clicked() {
                        if pw.chars().count() < 8 {
                            *error = "Bitte mindestens 8 Zeichen verwenden.".into();
                        } else if pw != pw2 {
                            *error = "Die beiden Eingaben stimmen nicht überein.".into();
                        } else {
                            out = Outcome::ChangePassword { current: current.clone(), new: pw.clone() };
                        }
                    }
                    if ui.button("Abbrechen").clicked() || escape_pressed(ctx) {
                        out = Outcome::Close;
                    }
                });
                out
            }),
        }
    }
}

// ---------------- Verbindung ----------------

pub struct ConnEditor {
    pub conn: Connection,
    pub is_new: bool,
    tab: u8,
    name_follows_host: bool,
    port: String,
    error: String,
}

pub fn cred_combo(ui: &mut egui::Ui, id: &str, data: &VaultData, kind: &str, value: &mut String, with_default: bool) {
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
        data.find_credential(v).map(|c| c.display_name() + if c.has_key() { "  · mit SSH-Schlüssel" } else { "" }).unwrap_or_else(|| none_text.clone())
    };
    egui::ComboBox::from_id_salt(id).width(380.0).selected_text(label(value)).show_ui(ui, |ui| {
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
}

impl ConnEditor {
    pub fn new(conn: Connection, is_new: bool) -> Self {
        let port = if conn.port > 0 { conn.port.to_string() } else { String::new() };
        let follows = is_new && conn.name.is_empty();
        ConnEditor { conn, is_new, tab: 0, name_follows_host: follows, port, error: String::new() }
    }

    fn show(&mut self, ctx: &egui::Context, data: &VaultData) -> Outcome {
        let title = if self.is_new { "Neue Verbindung".to_string() } else { format!("Verbindung bearbeiten – {}", self.conn.name) };
        modal(ctx, "conn", 760.0, &title, |ui| {
            ui.horizontal(|ui| {
                ui.selectable_value(&mut self.tab, 0, "Allgemein");
                ui.selectable_value(&mut self.tab, 1, "Einstellungen");
            });
            ui.separator();
            let max_h = (ctx.content_rect().height() - 220.0).max(240.0);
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
            if !self.error.is_empty() {
                ui.colored_label(err_color(ui), &self.error);
            }
            ui.separator();
            ui.horizontal(|ui| {
                if ui.button(RichText::new("Speichern").strong()).clicked() {
                    out = self.validate(false);
                }
                if ui.button("Speichern & verbinden").clicked() {
                    out = self.validate(true);
                }
                if ui.button("Abbrechen").clicked() || escape_pressed(ctx) {
                    out = Outcome::Close;
                }
            });
            out
        })
    }

    fn general(&mut self, ui: &mut egui::Ui, data: &VaultData) -> Outcome {
        let mut out = Outcome::Keep;
        egui::Grid::new("conn-grid").num_columns(2).spacing([14.0, 8.0]).show(ui, |ui| {
            ui.label("Typ");
            let before = self.conn.kind.clone();
            egui::ComboBox::from_id_salt("conn-type").selected_text(if self.conn.is_rdp() { "RDP (Remotedesktop)" } else { "SSH" }).show_ui(ui, |ui| {
                ui.selectable_value(&mut self.conn.kind, RDP.to_string(), "RDP (Remotedesktop)");
                ui.selectable_value(&mut self.conn.kind, SSH.to_string(), "SSH");
            });
            if before != self.conn.kind {
                self.conn.options.clear();
            }
            ui.end_row();
            ui.label("Name");
            if ui.add(egui::TextEdit::singleline(&mut self.conn.name).desired_width(420.0)).changed() {
                self.name_follows_host = false;
            }
            ui.end_row();
            ui.label("Host");
            ui.vertical(|ui| {
                let r = ui.add(egui::TextEdit::singleline(&mut self.conn.host).desired_width(420.0).hint_text("Rechnername, FQDN oder IP-Adresse"));
                if self.is_new && self.conn.host.is_empty() && !r.has_focus() && ui.memory(|m| m.focused().is_none()) {
                    r.request_focus();
                }
                if r.changed() && self.name_follows_host {
                    self.conn.name = self.conn.host.trim().to_string();
                }
            });
            ui.end_row();
            ui.label("Port");
            ui.add(egui::TextEdit::singleline(&mut self.port).desired_width(90.0).hint_text(self.conn.default_port().to_string()));
            ui.end_row();
            ui.label("Ordner");
            ui.horizontal(|ui| {
                ui.add(egui::TextEdit::singleline(&mut self.conn.group).desired_width(380.0).hint_text("z. B. Server / Berlin"));
                ui.menu_button("⏷", |ui| {
                    for g in data.all_folders() {
                        if ui.button(&g).clicked() {
                            self.conn.group = g.clone();
                            ui.close();
                        }
                    }
                });
            });
            ui.end_row();
            ui.label("Zugangsdaten");
            ui.horizontal(|ui| {
                let kind = self.conn.kind.clone();
                cred_combo(ui, "conn-cred", data, &kind, &mut self.conn.credential_id, true);
                if ui.button("Zugangsdaten …").clicked() {
                    let sel = (self.conn.credential_id != CRED_DEFAULT && self.conn.credential_id != CRED_NONE).then(|| self.conn.credential_id.clone());
                    out = Outcome::OpenCredentials { select: sel };
                }
            });
            ui.end_row();
            ui.label("");
            hint(ui, "„Standard“ nimmt die in den Standard-Einstellungen hinterlegte Anmeldung.");
            ui.end_row();
            ui.label("Notizen");
            ui.add(egui::TextEdit::multiline(&mut self.conn.notes).desired_rows(4).desired_width(f32::INFINITY));
            ui.end_row();
        });
        out
    }

    fn validate(&mut self, connect: bool) -> Outcome {
        self.conn.host = self.conn.host.trim().to_string();
        if let Some(p) = host_problem(&self.conn.host) {
            self.error = p;
            self.tab = 0;
            return Outcome::Keep;
        }
        let p = self.port.trim();
        let port: u16 = if p.is_empty() {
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
        Outcome::SaveConnection { conn: self.conn.clone(), is_new: self.is_new, connect }
    }
}

// ---------------- Zugangsdaten ----------------

pub struct CredEditor {
    pub creds: Vec<Credential>,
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
        let mut e = CredEditor { creds: data.credentials.clone(), sel: None, show_pw: false, msg: String::new(), confirm_delete: false };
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
            let max_h = (ctx.content_rect().height() - 200.0).max(300.0);
            let mut out = Outcome::Keep;
            // feste Zeilenhöhe: der senkrechte Trennstrich nimmt sonst die ganze verfügbare Höhe ein
            let row = egui::vec2(ui.available_width(), max_h);
            ui.allocate_ui_with_layout(row, egui::Layout::left_to_right(egui::Align::Min), |ui| {
                ui.vertical(|ui| {
                    ui.set_width(250.0);
                    egui::ScrollArea::vertical().id_salt("cred-list").max_height(max_h - 40.0).auto_shrink([false, false]).show(ui, |ui| {
                        for i in 0..self.creds.len() {
                            if ui.selectable_label(self.sel == Some(i), self.creds[i].display_name()).clicked() {
                                self.sel = Some(i);
                                self.show_pw = false;
                                self.confirm_delete = false;
                                self.msg.clear();
                            }
                        }
                    });
                    ui.horizontal(|ui| {
                        if ui.button("Neu").clicked() {
                            self.add(Credential { name: "Neue Anmeldung".into(), ..Credential::new() });
                        }
                        if ui.button("Duplizieren").clicked() {
                            if let Some(i) = self.sel {
                                let mut c = self.creds[i].clone();
                                c.id = new_id();
                                c.name = format!("{} (Kopie)", c.name);
                                self.add(c);
                            }
                        }
                        if ui.button("Löschen").clicked() && self.sel.is_some() {
                            self.confirm_delete = true;
                        }
                    });
                });
                ui.separator();
                ui.vertical(|ui| {
                    egui::ScrollArea::vertical().id_salt("cred-edit").max_height(max_h).auto_shrink([false, true]).show(ui, |ui| self.editor(ui, data));
                });
            });
            if self.confirm_delete {
                if let Some(i) = self.sel {
                    let n = data.usage_count(&self.creds[i].id);
                    ui.horizontal(|ui| {
                        ui.colored_label(err_color(ui), format!("„{}“ löschen?{}", self.creds[i].display_name(), if n > 0 { format!(" Wird von {n} Verbindung(en) genutzt – diese nutzen dann den Standard.") } else { String::new() }));
                        if ui.button("Ja, löschen").clicked() {
                            self.creds.remove(i);
                            self.sel = if self.creds.is_empty() { None } else { Some(i.min(self.creds.len() - 1)) };
                            self.confirm_delete = false;
                        }
                        if ui.button("Nein").clicked() {
                            self.confirm_delete = false;
                        }
                    });
                }
            }
            if !self.msg.is_empty() {
                ui.colored_label(accent(ui), &self.msg);
            }
            ui.separator();
            ui.horizontal(|ui| {
                if ui.button(RichText::new("Übernehmen").strong()).clicked() {
                    out = Outcome::ApplyCredentials { creds: self.creds.clone(), selected: self.sel.map(|i| self.creds[i].id.clone()) };
                }
                if ui.button("Abbrechen").clicked() || escape_pressed(ctx) {
                    out = Outcome::Close;
                }
            });
            out
        })
    }

    fn editor(&mut self, ui: &mut egui::Ui, data: &VaultData) {
        let Some(i) = self.sel else {
            hint(ui, "Noch keine Zugangsdaten – mit „Neu“ anlegen.");
            return;
        };
        let mut action: Option<&str> = None;
        {
            let c = &mut self.creds[i];
            header(ui, "Anmeldung");
            egui::Grid::new("cred-grid").num_columns(2).spacing([14.0, 8.0]).show(ui, |ui| {
                ui.label("Bezeichnung");
                ui.add(egui::TextEdit::singleline(&mut c.name).desired_width(380.0));
                ui.end_row();
                ui.label("Benutzername");
                ui.add(egui::TextEdit::singleline(&mut c.user_name).desired_width(380.0));
                ui.end_row();
                ui.label("Domäne (nur RDP)");
                ui.add(egui::TextEdit::singleline(&mut c.domain).desired_width(380.0));
                ui.end_row();
                ui.label("Kennwort");
                ui.horizontal(|ui| {
                    ui.add(egui::TextEdit::singleline(&mut c.password).password(!self.show_pw).desired_width(300.0));
                    ui.checkbox(&mut self.show_pw, "anzeigen");
                });
                ui.end_row();
                ui.label("");
                hint(ui, "Leer lassen, wenn bei jeder Verbindung nachgefragt werden soll.");
                ui.end_row();
            });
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
                hint(ui, "Kein Schlüssel (Anmeldung per Kennwort)");
            }
            ui.horizontal(|ui| {
                if ui.button("Aus Datei importieren …").clicked() {
                    action = Some("import");
                }
                if ui.button("Neu erzeugen (Ed25519)").clicked() {
                    action = Some("generate");
                }
                if ui.button("Öffentlichen Schlüssel kopieren").clicked() {
                    action = Some("copy");
                }
                if !c.key_file.is_empty() && c.private_key.is_empty() && ui.button("In den Tresor übernehmen").on_hover_text("Schlüssel verschlüsselt im Tresor speichern – dann ist er auf allen Rechnern verfügbar").clicked() {
                    action = Some("take");
                }
                if ui.button("Entfernen").clicked() {
                    c.private_key.clear();
                    c.public_key.clear();
                    c.key_file.clear();
                }
            });
            egui::Grid::new("cred-key-grid").num_columns(2).spacing([14.0, 8.0]).show(ui, |ui| {
                ui.label("oder Schlüsseldatei");
                ui.horizontal(|ui| {
                    ui.add(egui::TextEdit::singleline(&mut c.key_file).desired_width(330.0));
                    if ui.button("…").clicked() {
                        if let Some(p) = rfd::FileDialog::new().set_title("Schlüsseldatei wählen").set_directory(ssh_dir()).pick_file() {
                            c.key_file = p.to_string_lossy().to_string();
                        }
                    }
                });
                ui.end_row();
                ui.label("Passphrase");
                ui.add(egui::TextEdit::singleline(&mut c.key_passphrase).password(true).desired_width(300.0));
                ui.end_row();
            });
            hint(ui, "Importierte Schlüssel liegen verschlüsselt im Tresor; eine Schlüsseldatei wird nur referenziert.");
            header(ui, "Sonstiges");
            ui.add(egui::TextEdit::multiline(&mut c.notes).desired_rows(3).desired_width(f32::INFINITY).hint_text("Notizen"));
            let fixed = data.connections.iter().filter(|x| x.credential_id == c.id).count();
            let mut usage = format!("Fest zugeordnet: {fixed} Verbindung(en)");
            if data.default_rdp_credential_id == c.id {
                usage += " · Standard für RDP";
            }
            if data.default_ssh_credential_id == c.id {
                usage += " · Standard für SSH";
            }
            hint(ui, &usage);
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

pub struct DefaultsEditor {
    tab: u8,
    pub rdp: Vec<Setting>,
    pub ssh: Vec<Setting>,
    pub rdp_cred: String,
    pub ssh_cred: String,
    pub cleanup: String,
    pub launch: String,
}

impl DefaultsEditor {
    pub fn new(d: &VaultData) -> Self {
        DefaultsEditor {
            tab: 0,
            rdp: d.rdp_defaults.clone(),
            ssh: d.ssh_defaults.clone(),
            rdp_cred: d.default_rdp_credential_id.clone(),
            ssh_cred: d.default_ssh_credential_id.clone(),
            cleanup: d.credential_cleanup.clone(),
            launch: d.rdp_launch_mode.clone(),
        }
    }

    fn show(&mut self, ctx: &egui::Context, data: &VaultData) -> Outcome {
        modal(ctx, "defaults", 780.0, "Standard-Einstellungen", |ui| {
            ui.horizontal(|ui| {
                ui.selectable_value(&mut self.tab, 0, "RDP");
                ui.selectable_value(&mut self.tab, 1, "SSH");
                ui.selectable_value(&mut self.tab, 2, "Allgemein");
            });
            ui.separator();
            let max_h = (ctx.content_rect().height() - 200.0).max(260.0);
            egui::ScrollArea::vertical().max_height(max_h).auto_shrink([false, true]).show(ui, |ui| match self.tab {
                0 | 1 => {
                    let kind = if self.tab == 0 { RDP } else { SSH };
                    ui.horizontal(|ui| {
                        ui.label("Standard-Zugangsdaten");
                        let v = if self.tab == 0 { &mut self.rdp_cred } else { &mut self.ssh_cred };
                        cred_combo(ui, &format!("def-cred-{kind}"), data, kind, v, false);
                    });
                    hint(ui, &format!("Diese Werte gelten für alle {kind}-Verbindungen, die in ihren eigenen Einstellungen „Standard“ verwenden."));
                    if ui.button("Werkseinstellungen laden").clicked() {
                        let factory: Vec<Setting> = options::for_kind(kind).iter().map(|o| Setting { key: o.key.into(), value: o.factory.into() }).collect();
                        if self.tab == 0 { self.rdp = factory } else { self.ssh = factory }
                    }
                    let values = if self.tab == 0 { &mut self.rdp } else { &mut self.ssh };
                    options_ui(ui, &format!("def-{kind}"), options::for_kind(kind), values, false, &|k| options::find(kind, k).map(|o| o.factory.to_string()).unwrap_or_default());
                }
                _ => {
                    if cfg!(windows) {
                        header(ui, "RDP-Anmeldedaten");
                        egui::ComboBox::from_id_salt("cleanup")
                            .width(460.0)
                            .selected_text(match self.cleanup.as_str() {
                                CLEANUP_AFTER_60 => "60 Sekunden nach dem Start entfernen",
                                CLEANUP_KEEP => "Dauerhaft in der Windows-Anmeldeinformationsverwaltung behalten",
                                _ => "Beim Schließen der RDP-Verbindung wieder entfernen (empfohlen)",
                            })
                            .show_ui(ui, |ui| {
                                ui.selectable_value(&mut self.cleanup, CLEANUP_ON_EXIT.to_string(), "Beim Schließen der RDP-Verbindung wieder entfernen (empfohlen)");
                                ui.selectable_value(&mut self.cleanup, CLEANUP_AFTER_60.to_string(), "60 Sekunden nach dem Start entfernen");
                                ui.selectable_value(&mut self.cleanup, CLEANUP_KEEP.to_string(), "Dauerhaft in der Windows-Anmeldeinformationsverwaltung behalten");
                            });
                        hint(ui, "mstsc liest Kennwörter nur aus der Windows-Anmeldeinformationsverwaltung („TERMSRV/<Host>“, nur für die aktuelle Anmeldung).");
                        header(ui, "RDP-Start");
                        egui::ComboBox::from_id_salt("launch")
                            .width(460.0)
                            .selected_text(if self.launch == LAUNCH_FILE { "mstsc mit .rdp-Datei" } else { "mstsc /v:Host – Einstellungen über Default.rdp (empfohlen)" })
                            .show_ui(ui, |ui| {
                                ui.selectable_value(&mut self.launch, LAUNCH_DEFAULT_RDP.to_string(), "mstsc /v:Host – Einstellungen über Default.rdp (empfohlen)");
                                ui.selectable_value(&mut self.launch, LAUNCH_FILE.to_string(), "mstsc mit .rdp-Datei");
                            });
                        hint(ui, "Windows zeigt bei nicht signierten .rdp-Dateien „Unbekannte Remoteverbindung“ und wählt Zwischenablage, Drucker usw. ab. Mit /v:Host liest mstsc die eigene Default.rdp – ohne Warnung.");
                    } else {
                        header(ui, "Programme");
                        match rmcore::launch::freerdp() {
                            Some((p, v)) => {
                                ui.label(format!("RDP: {} (FreeRDP {v})", p.display()));
                            }
                            None => {
                                ui.colored_label(err_color(ui), "FreeRDP nicht gefunden – z. B. „sudo apt install freerdp3-x11“ bzw. „sudo dnf install freerdp“.");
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
            ui.separator();
            let mut out = Outcome::Keep;
            ui.horizontal(|ui| {
                if ui.button(RichText::new("Übernehmen").strong()).clicked() {
                    out = Outcome::ApplyDefaults(Box::new(DefaultsEditor { tab: 0, ..self.clone_values() }));
                }
                if ui.button("Abbrechen").clicked() || escape_pressed(ctx) {
                    out = Outcome::Close;
                }
            });
            out
        })
    }

    fn clone_values(&self) -> DefaultsEditor {
        DefaultsEditor {
            tab: self.tab,
            rdp: self.rdp.clone(),
            ssh: self.ssh.clone(),
            rdp_cred: self.rdp_cred.clone(),
            ssh_cred: self.ssh_cred.clone(),
            cleanup: self.cleanup.clone(),
            launch: self.launch.clone(),
        }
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
        modal(ctx, "import", 640.0, "Aus mRemoteNG importieren", |ui| {
            ui.horizontal(|ui| {
                ui.label("Verbindungsdatei");
                ui.add(egui::TextEdit::singleline(&mut self.path).desired_width(440.0));
                if ui.button("…").clicked() {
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
            ui.separator();
            let mut out = Outcome::Keep;
            ui.horizontal(|ui| {
                if ui.add_enabled(self.preview.is_ok(), egui::Button::new(RichText::new("Importieren").strong())).clicked() {
                    out = Outcome::Import { path: PathBuf::from(self.path.trim()), take_rdp: self.take_rdp };
                }
                if ui.button("Abbrechen").clicked() || escape_pressed(ctx) {
                    out = Outcome::Close;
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
    if path.starts_with("\\\\") || path.starts_with("//") {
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
    c.modified = now_utc();
    Ok(())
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
        self.cancel.store(false, Ordering::SeqCst);
        let (result, cancel, ctx) = (self.result.clone(), self.cancel.clone(), ctx.clone());
        std::thread::spawn(move || {
            let res = (|| -> Result<rmcore::nextcloud::LoginResult, String> {
                let ls = rmcore::nextcloud::login_start(&server)?;
                rmcore::nextcloud::open_browser(&ls.login_url)?;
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
        modal(ctx, "nextcloud", 560.0, title, |ui| {
            let mut out = Outcome::Keep;
            match &self.state {
                LoginState::Idle => {
                    hint(ui, "Der Tresor liegt dort nur verschlüsselt (Ende-zu-Ende mit deinem Master-Passwort). Die Anmeldung erfolgt im Browser; Nextcloud erzeugt dafür ein eigenes App-Passwort.");
                    ui.add_space(6.0);
                    ui.horizontal(|ui| {
                        ui.label("Nextcloud-Adresse");
                        ui.add(egui::TextEdit::singleline(&mut self.server).desired_width(360.0).hint_text("https://cloud.firma.de"));
                    });
                    if !self.error.is_empty() {
                        ui.colored_label(err_color(ui), &self.error);
                    }
                    ui.separator();
                    ui.horizontal(|ui| {
                        if ui.button(RichText::new("Im Browser anmelden").strong()).clicked() {
                            self.start_login(ctx);
                        }
                        if ui.button("Abbrechen").clicked() || escape_pressed(ctx) {
                            out = Outcome::Close;
                        }
                    });
                }
                LoginState::Waiting => {
                    ui.horizontal(|ui| {
                        ui.spinner();
                        ui.label("Bitte im geöffneten Browserfenster bei der Nextcloud anmelden und den Zugriff erlauben …");
                    });
                    ui.separator();
                    if ui.button("Abbrechen").clicked() {
                        self.cancel.store(true, Ordering::SeqCst);
                        self.state = LoginState::Idle;
                    }
                }
                LoginState::Done(l) => {
                    ui.colored_label(ok_color(ui), format!("Angemeldet als „{}“ bei {}", l.user, l.server));
                    ui.add_space(6.0);
                    egui::Grid::new("nc-grid").num_columns(2).spacing([12.0, 8.0]).show(ui, |ui| {
                        ui.label("Datei in der Nextcloud");
                        ui.add(egui::TextEdit::singleline(&mut self.remote_path).desired_width(340.0));
                        ui.end_row();
                        if !self.download {
                            ui.label("Master-Passwort bestätigen");
                            ui.add(egui::TextEdit::singleline(&mut self.master_password).password(true).desired_width(260.0));
                            ui.end_row();
                        }
                    });
                    if !self.download {
                        if !self.master_password.is_empty() && self.master_password.chars().count() < 12 {
                            ui.colored_label(err_color(ui), "Empfehlung: Das Master-Passwort hat weniger als 12 Zeichen. Da die Datei künftig auf einem fremden Server liegt, bitte danach unter „Mehr“ › „Master-Passwort ändern“ ein längeres wählen.");
                        }
                        let n = data.credentials.iter().filter(|c| !c.key_file.is_empty() && c.private_key.is_empty()).count();
                        if n > 0 {
                            ui.checkbox(&mut self.import_keys, format!("{n} verknüpfte Schlüsseldatei(en) in den Tresor übernehmen (dann auf allen Rechnern verfügbar)"));
                        }
                    } else {
                        hint(ui, "Die Datei wird heruntergeladen und anschließend mit dem Master-Passwort entsperrt.");
                    }
                    if !self.error.is_empty() {
                        ui.colored_label(err_color(ui), &self.error);
                    }
                    ui.separator();
                    ui.horizontal(|ui| {
                        let label = if self.download { "Laden" } else { "Verbinden" };
                        if ui.button(RichText::new(label).strong()).clicked() {
                            let path = self.remote_path.trim().trim_matches('/').to_string();
                            if path.is_empty() || path.contains("..") || path.chars().any(|c| c.is_control()) {
                                self.error = "Bitte einen gültigen Dateipfad angeben, z. B. RemoteManager/vault.rmv".into();
                            } else {
                                let cfg = rmcore::nextcloud::Config { server: l.server.clone(), user: l.user.clone(), remote_path: path, etag: String::new(), pending: false };
                                out = if self.download {
                                    Outcome::NcDownload { cfg, app_password: l.app_password.clone() }
                                } else {
                                    Outcome::NcConnected { cfg, app_password: l.app_password.clone(), master_password: self.master_password.clone(), import_keys: self.import_keys }
                                };
                            }
                        }
                        if ui.button("Abbrechen").clicked() || escape_pressed(ctx) {
                            out = Outcome::Close;
                        }
                    });
                }
            }
            out
        })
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
    /// Feld über die ganze Höhe).
    #[test]
    fn dialogs_keep_their_size_and_fit_on_screen() {
        let data = sample_data();
        let empty = VaultData::default();
        let mut conn_settings = ConnEditor::new(data.connections[0].clone(), false);
        conn_settings.tab = 1;
        let mut ssh_defaults = DefaultsEditor::new(&data);
        ssh_defaults.tab = 1;
        let mut general_defaults = DefaultsEditor::new(&data);
        general_defaults.tab = 2;
        let mut import = ImportDlg::new();
        import.path.clear(); // nie die echte mRemoteNG-Datei lesen
        let mut cases: Vec<(&str, &str, Dialog, &VaultData)> = vec![
            ("Zugangsdaten", "creds", Dialog::Credentials(Box::new(CredEditor::new(&data, None, false))), &data),
            ("Zugangsdaten (leer)", "creds", Dialog::Credentials(Box::new(CredEditor::new(&empty, None, false))), &empty),
            ("Verbindung", "conn", Dialog::Connection(Box::new(ConnEditor::new(Connection::new(RDP), true))), &data),
            ("Verbindung SSH", "conn", Dialog::Connection(Box::new(ConnEditor::new(Connection::new(SSH), true))), &data),
            ("Verbindung Einstellungen", "conn", Dialog::Connection(Box::new(conn_settings)), &data),
            ("Standard RDP", "defaults", Dialog::Defaults(Box::new(DefaultsEditor::new(&data))), &data),
            ("Standard SSH", "defaults", Dialog::Defaults(Box::new(ssh_defaults)), &data),
            ("Standard Allgemein", "defaults", Dialog::Defaults(Box::new(general_defaults)), &data),
            ("Import", "import", Dialog::Import(Box::new(import)), &data),
            ("Nextcloud", "nextcloud", Dialog::NcConnect(Box::new(NcConnect::new(false))), &data),
            ("Passwort", "chpw", Dialog::ChangePassword { current: String::new(), pw: String::new(), pw2: String::new(), error: String::new() }, &data),
            ("Meldung", "msg", Dialog::Message { title: "Titel".into(), text: "Text".into() }, &data),
        ];
        let mut problems = Vec::new();
        for (screen, zoom) in [(egui::vec2(1366.0, 768.0), 1.0), (egui::vec2(1920.0, 1040.0), 1.0), (egui::vec2(1920.0, 1040.0), 1.3)] {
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
        }
        assert!(problems.is_empty(), "{}", problems.join("\n"));
    }
}
