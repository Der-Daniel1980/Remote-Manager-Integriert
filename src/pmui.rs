//! Passwortmanager in der Oberfläche (docs/PASSWORTMANAGER.md §5): Einstellungen, Entsperren, Eintrag wählen – und die
//! Aufträge, die im Hintergrund laufen (entsperren, Eintrag holen, Liste laden).

use crate::dialogs::{error_line, escape_pressed, focused_field, modal, Outcome};
use crate::widgets::*;
use eframe::egui::{self, RichText};
use rmcore::model::*;
use rmcore::pm::{self, Access, Config, Entry, Mfa, PmError, Provider};
use std::path::{Path, PathBuf};
use zeroize::{Zeroize, Zeroizing};

/// Wofür der Passwortmanager gebraucht wird
#[derive(Clone)]
pub enum PmOp {
    /// Kennwort holen, dann verbinden
    Connect { conn: Connection, cred: Credential },
    /// Kennwort holen, dann die Sitzung für Claude damit starten
    Ki { session: u64, conn: Connection, cred: Credential },
    /// Kennwort holen, dann in die Zwischenablage
    Copy { cred: Credential },
    /// Liste für „Eintrag wählen“ zu den Zugangsdaten `cred` (`sync`: „Aktualisieren“, Bitwarden vorher abgleichen)
    List { sync: bool, cred: String },
    /// „Verbindung testen“ in den Einstellungen
    Test,
}

impl PmOp {
    pub fn reason(&self, p: Provider) -> String {
        match self {
            PmOp::Connect { conn, .. } => format!("Zum Verbinden mit „{}“ wird das Kennwort aus {} geholt.", conn.name, p.label()),
            PmOp::Ki { conn, .. } => format!("Damit Claude „{}“ bedienen kann, wird das Kennwort aus {} geholt. Claude selbst bekommt es nicht.", conn.name, p.label()),
            PmOp::Copy { .. } => format!("Das Kennwort wird aus {} geholt und in die Zwischenablage gelegt.", p.label()),
            PmOp::List { .. } => format!("Für die Auswahl wird die Liste der Einträge aus {} geladen.", p.label()),
            PmOp::Test => format!("Die Verbindung zu {} wird getestet.", p.label()),
        }
    }
}

// ---------------- Aufträge im Hintergrund ----------------

pub enum PmValue {
    Fetched(pm::Fetched),
    Entries(Vec<Entry>),
}

pub struct PmJob {
    /// Laufnummer: nach dem Sperren gestartete bzw. davor gestartete Aufträge auseinanderhalten
    pub generation: u64,
    /// Entsperren-Dialog, der auf das Ergebnis wartet
    pub ticket: Option<u64>,
    pub provider: Provider,
    pub vault: PathBuf,
    pub cfg: Config,
    /// vorhandener Zugang; sonst wird mit `password` entsperrt
    pub access: Option<Access>,
    pub password: Zeroizing<String>,
    pub code: Zeroizing<String>,
    /// `password` nach Erfolg merken
    pub remember: bool,
    /// `password` ist das gemerkte Geheimnis
    pub from_remembered: bool,
    /// Stand der Einstellungen dieses Passwortmanagers beim Start (siehe `App::pm_epoch`)
    pub epoch: u64,
    pub ops: Vec<PmOp>,
}

pub struct PmDone {
    pub generation: u64,
    pub ticket: Option<u64>,
    pub provider: Provider,
    /// gültiger Zugang zum Aufheben (None = verwerfen)
    pub access: Option<Access>,
    pub results: Vec<(PmOp, Result<PmValue, PmError>)>,
    /// dieses Geheimnis merken
    pub remember: Option<Zeroizing<String>>,
    pub from_remembered: bool,
    pub epoch: u64,
    /// der Auftrag hat selbst entsperrt (neue Bitwarden-Sitzung) – verworfen muss sie mit `bw lock` beendet werden
    pub opened: bool,
}

pub enum PmMsg {
    Done(PmDone),
    BwStatus(Result<pm::BwStatus, PmError>),
    BwLogin(Result<String, String>),
}

/// Entsperren (falls nötig) und die Aufträge der Reihe nach ausführen – blockiert, läuft in einem eigenen Thread
pub fn run_job(job: PmJob) -> PmDone {
    let PmJob { generation, ticket, provider, vault, cfg, access, password, code, remember, from_remembered, epoch, ops } = job;
    let opened = access.is_none();
    let mut done = PmDone { generation, ticket, provider, access: None, results: Vec::new(), remember: None, from_remembered, epoch, opened };
    let opened = match access {
        Some(a) => Ok(a),
        None => pm::Tool::find(provider, &cfg).and_then(|tool| pm::open(provider, &vault, &cfg, tool, &password, &code)),
    };
    let mut access = match opened {
        Ok(a) => a,
        Err(e) => {
            done.results = ops.into_iter().map(|o| (o, Err(e.clone()))).collect();
            return done;
        }
    };
    if access.mfa == Mfa::Ask && !code.trim().is_empty() {
        access.totp = Zeroizing::new(code.trim().to_string());
    }
    let (mut valid, mut any_ok) = (true, false);
    for op in ops {
        let r = match &op {
            PmOp::Connect { cred, .. } | PmOp::Ki { cred, .. } | PmOp::Copy { cred } => pm::fetch(&access, &cred.source_id).map(PmValue::Fetched),
            PmOp::List { sync, .. } => {
                if *sync && provider == Provider::Bitwarden {
                    let _ = pm::bw_sync(&access.tool, &access.secret);
                }
                pm::list(&access).map(PmValue::Entries)
            }
            PmOp::Test => pm::list(&access).map(PmValue::Entries),
        };
        // bei „Code abfragen“ gilt ein Code nur für einen Aufruf
        access.forget_code();
        match &r {
            Ok(_) => any_ok = true,
            // Code fehlt/falsch: die Anmeldung mit Schlüssel und Passphrase war schon durch – Zugang behalten
            Err(PmError::NeedCode) => {}
            Err(e) if e.needs_input() => valid = false,
            Err(_) => {}
        }
        done.results.push((op, r));
    }
    // Bitwarden hat das Master-Passwort schon beim Entsperren geprüft, Passbolt erst mit dem ersten gelungenen Aufruf
    let checked = provider == Provider::Bitwarden || any_ok;
    if remember && valid && checked && !password.is_empty() {
        done.remember = Some(password);
    }
    done.access = valid.then_some(access);
    done
}

// ---------------- Einstellungen ----------------

/// Was nach dem Speichern der Einstellungen geschehen soll
#[derive(Clone, Copy, PartialEq)]
pub enum PmNext {
    Close,
    BwStatus,
    BwLogin,
    PbTest,
}

#[derive(Clone)]
pub struct PmSettings {
    pub(crate) tab: u8,
    pub bw: Config,
    pub pb: Config,
    pub bw_remember: bool,
    pub pb_remember: bool,
    pub bw_remembered: bool,
    pub pb_remembered: bool,
    pub bw_status: String,
    pub pb_status: String,
    pub busy: bool,
    pub pb_key_stored: bool,
    pub pb_key_new: Option<Zeroizing<String>>,
    pub pb_key_remove: bool,
    pub pb_totp_stored: bool,
    pub pb_totp: Zeroizing<String>,
    pub error: String,
    /// zuletzt geprüfte Programmangabe und was dazu gefunden wurde (je Bitwarden, Passbolt)
    found: [(String, String); 2],
}

impl PmSettings {
    /// `wish`: in dieser Sitzung „merken“ angehakt, aber noch nichts gespeichert (je Bitwarden, Passbolt)
    pub fn new(vault: &Path, wish: [bool; 2]) -> Self {
        let mut s = PmSettings {
            tab: 0,
            bw: Config::load(vault, Provider::Bitwarden),
            pb: Config::load(vault, Provider::Passbolt),
            bw_remember: false,
            pb_remember: false,
            bw_remembered: false,
            pb_remembered: false,
            bw_status: "Noch nicht geprüft – „Status prüfen“.".into(),
            pb_status: String::new(),
            busy: false,
            pb_key_stored: false,
            pb_key_new: None,
            pb_key_remove: false,
            pb_totp_stored: false,
            pb_totp: Zeroizing::new(String::new()),
            error: String::new(),
            found: [(String::from("\u{0}"), String::new()), (String::from("\u{0}"), String::new())],
        };
        s.after_save(vault);
        s.bw_remember = s.bw_remembered || wish[0];
        s.pb_remember = s.pb_remembered || wish[1];
        s
    }

    /// Gespeicherten Stand neu lesen (nach „Speichern“, wenn der Dialog offen bleibt)
    pub fn after_save(&mut self, vault: &Path) {
        self.bw_remembered = pm::remembered(vault, Provider::Bitwarden).is_some();
        self.pb_remembered = pm::remembered(vault, Provider::Passbolt).is_some();
        self.pb_key_stored = pm::passbolt_key(vault).is_some();
        self.pb_totp_stored = pm::totp_secret(vault).is_some();
        self.pb_key_new = None;
        self.pb_key_remove = false;
        self.pb_totp.zeroize();
    }

    fn found_text(&mut self, p: Provider) -> String {
        let i = if p == Provider::Bitwarden { 0 } else { 1 };
        let configured = if p == Provider::Bitwarden { self.bw.program.clone() } else { self.pb.program.clone() };
        if self.found[i].0 != configured {
            let text = match pm::find_program(p, &configured) {
                Ok(path) if configured.trim().is_empty() => format!("Gefunden: {}", path.display()),
                Ok(_) => "Programm vorhanden.".into(),
                Err(_) if configured.trim().is_empty() => match p {
                    Provider::Bitwarden => "Nicht gefunden – Bitwarden CLI installieren (bw.exe neben den Remote Manager, in den PATH oder per npm) oder Pfad angeben.".into(),
                    Provider::Passbolt => "Nicht gefunden – go-passbolt-cli installieren (passbolt.exe neben den Remote Manager oder in den PATH) oder Pfad angeben.".into(),
                },
                Err(_) => "Diese Datei gibt es nicht.".into(),
            };
            self.found[i] = (configured, text);
        }
        self.found[i].1.clone()
    }

    fn validate(&mut self) -> bool {
        for (p, server) in [(Provider::Bitwarden, &self.bw.server), (Provider::Passbolt, &self.pb.server)] {
            if !server.trim().is_empty() && !pm::server_ok(server) {
                self.error = format!("{}: Die Server-Adresse muss mit https:// beginnen.", p.label());
                self.tab = if p == Provider::Bitwarden { 0 } else { 1 };
                return false;
            }
        }
        if self.pb.mfa == Mfa::Secret && !self.pb_totp.trim().is_empty() {
            if let Err(e) = pm::normalize_totp_secret(&self.pb_totp) {
                self.error = format!("Passbolt: {e}");
                self.tab = 1;
                return false;
            }
        }
        self.error.clear();
        true
    }

    fn submit(&mut self, next: PmNext) -> Outcome {
        if self.validate() { Outcome::PmSave(Box::new(self.clone()), next) } else { Outcome::Keep }
    }

    fn program_row(&mut self, ui: &mut egui::Ui, p: Provider, field: f32) {
        let (id_txt, id_btn) = if p == Provider::Bitwarden { ("txtBwProgram", "btnBwBrowse") } else { ("txtPbProgram", "btnPbBrowse") };
        ui.label("Programm");
        ui.vertical(|ui| {
            ui.horizontal(|ui| {
                let cfg = if p == Provider::Bitwarden { &mut self.bw } else { &mut self.pb };
                ui.add(egui::TextEdit::singleline(&mut cfg.program).desired_width(field - 46.0).hint_text("leer = automatisch suchen")).aid(id_txt);
                if ui.button("…").aid(id_btn).on_hover_text("Programm wählen").clicked() {
                    let mut dlg = rfd::FileDialog::new().set_title(format!("{}-Programm wählen", p.label()));
                    if cfg!(windows) {
                        dlg = dlg.add_filter("Programm", &["exe", "cmd"]);
                    }
                    if let Some(path) = dlg.pick_file() {
                        cfg.program = path.to_string_lossy().to_string();
                    }
                }
            });
            let found = self.found_text(p);
            hint(ui, &found);
        });
        ui.end_row();
    }

    pub fn show(&mut self, ctx: &egui::Context) -> Outcome {
        modal(ctx, "pm", 720.0, "Passwortmanager", |ui| {
            tabs(ui, &mut self.tab, &["Bitwarden", "Passbolt"]);
            let mut out = Outcome::Keep;
            let field = (ui.available_width() - 170.0).clamp(220.0, 480.0);
            let max_h = (ctx.content_rect().height() - 260.0).max(120.0);
            egui::ScrollArea::vertical().max_height(max_h).auto_shrink([false, true]).show(ui, |ui| {
                if self.tab == 0 {
                    hint(ui, "Privater Tresor über die Bitwarden CLI (auch Vaultwarden). Zugangsdaten verweisen auf einen Eintrag – das Kennwort kommt erst beim Verbinden.");
                    ui.add_space(4.0);
                    egui::Grid::new("pm-bw").num_columns(2).spacing([14.0, 9.0]).show(ui, |ui| {
                        self.program_row(ui, Provider::Bitwarden, field);
                        ui.label("Server");
                        ui.vertical(|ui| {
                            ui.add(egui::TextEdit::singleline(&mut self.bw.server).desired_width(field).hint_text("leer = bitwarden.com")).aid("txtBwServer");
                            hint(ui, "z. B. https://vault.bitwarden.eu oder der eigene Server – wird beim Anmelden gesetzt.");
                        });
                        ui.end_row();
                        ui.label("Status");
                        ui.horizontal_wrapped(|ui| {
                            ui.label(RichText::new(&self.bw_status).color(muted(ui))).aid("lblBwStatus");
                            if ui.add_enabled(!self.busy, egui::Button::new("Status prüfen")).aid("btnBwStatus").clicked() {
                                out = self.submit(PmNext::BwStatus);
                            }
                        });
                        ui.end_row();
                        ui.label("");
                        ui.vertical(|ui| {
                            if ui.add_enabled(!self.busy, egui::Button::new("Anmelden …")).aid("btnBwLogin").clicked() {
                                out = self.submit(PmNext::BwLogin);
                            }
                            hint(ui, "Einmal je Rechner: öffnet ein Konsolenfenster mit „bw login“ (E-Mail, Master-Passwort, ggf. Code).");
                        });
                        ui.end_row();
                    });
                    ui.add_space(6.0);
                    ui.checkbox(&mut self.bw_remember, "Master-Passwort auf diesem Rechner merken").aid("chkBwRemember");
                    hint(ui, if self.bw_remember && !self.bw_remembered {
                        "Wird beim nächsten Entsperren gespeichert (Windows-Benutzerkonto bzw. Schlüsselbund). Wer hier als du angemeldet ist, kommt dann ohne Master-Passwort an deinen Bitwarden-Tresor."
                    } else {
                        "Sonst fragt der Remote Manager einmal je Sitzung danach."
                    });
                } else {
                    hint(ui, "Firmen-Passbolt über go-passbolt-cli. Jeder Zugriff meldet sich mit deinem privaten Schlüssel neu an.");
                    ui.add_space(4.0);
                    egui::Grid::new("pm-pb").num_columns(2).spacing([14.0, 9.0]).show(ui, |ui| {
                        self.program_row(ui, Provider::Passbolt, field);
                        ui.label("Server");
                        ui.add(egui::TextEdit::singleline(&mut self.pb.server).desired_width(field).hint_text("https://passbolt.firma.de")).aid("txtPbServer");
                        ui.end_row();
                        ui.label("Schlüssel");
                        ui.vertical(|ui| {
                            let (text, ok) = if self.pb_key_new.is_some() {
                                ("Neu importiert – wird beim Speichern übernommen", true)
                            } else if self.pb_key_remove {
                                ("Wird beim Speichern entfernt", false)
                            } else if self.pb_key_stored {
                                ("Hinterlegt (verschlüsselt im Systemspeicher dieses Rechners)", true)
                            } else {
                                ("Fehlt", false)
                            };
                            let color = if ok { ok_color(ui) } else { err_color(ui) };
                            ui.colored_label(color, text).aid("lblPbKey");
                            ui.horizontal(|ui| {
                                if ui.button("Schlüssel importieren …").aid("btnPbKeyImport").clicked() {
                                    self.import_key();
                                }
                                if ui.add_enabled(self.pb_key_stored || self.pb_key_new.is_some(), egui::Button::new("Entfernen")).aid("btnPbKeyRemove").clicked() {
                                    self.pb_key_new = None;
                                    self.pb_key_remove = self.pb_key_stored;
                                }
                            });
                            hint(ui, "Privater Schlüssel aus dem Wiederherstellungs-Kit von Passbolt (passbolt-recovery-kit.asc).");
                        });
                        ui.end_row();
                        ui.label("Zweiter Faktor");
                        ui.vertical(|ui| {
                            let combo = egui::ComboBox::from_id_salt("pm-mfa").width(field).selected_text(self.pb.mfa.label()).show_ui(ui, |ui| {
                                for m in Mfa::ALL {
                                    ui.selectable_value(&mut self.pb.mfa, m, m.label());
                                }
                            });
                            set_aid(&combo.response, "cmbPbMfa");
                            if self.pb.mfa == Mfa::Secret {
                                ui.add(egui::TextEdit::singleline(&mut *self.pb_totp).password(true).desired_width(field).hint_text(if self.pb_totp_stored { "hinterlegt – leer lassen, um es zu behalten" } else { "TOTP-Geheimnis (Base32)" })).secret().aid("txtPbTotp");
                                hint(ui, "Das Geheimnis aus der Einrichtung der Authenticator-App. Damit erzeugt der Remote Manager die Codes selbst.");
                            } else if self.pb.mfa == Mfa::Ask {
                                hint(ui, "Bei jedem Zugriff (Verbinden, Kennwort kopieren, Liste) fragt der Remote Manager nach dem aktuellen Code.");
                            }
                        });
                        ui.end_row();
                    });
                    ui.add_space(6.0);
                    ui.checkbox(&mut self.pb_remember, "Passphrase auf diesem Rechner merken").aid("chkPbRemember");
                    if self.pb_remember && !self.pb_remembered {
                        hint(ui, "Wird beim nächsten erfolgreichen Zugriff gespeichert.");
                    }
                    ui.add_space(4.0);
                    ui.horizontal_wrapped(|ui| {
                        if ui.add_enabled(!self.busy, egui::Button::new("Verbindung testen")).aid("btnPbTest").clicked() {
                            out = self.submit(PmNext::PbTest);
                        }
                        ui.label(RichText::new(&self.pb_status).color(muted(ui))).aid("lblPbStatus");
                    });
                }
            });
            error_line(ui, &self.error);
            footer(ui, |ui| {
                if ui.button("Abbrechen").aid("btnPmCancel").clicked() || escape_pressed(ctx) {
                    out = Outcome::Close;
                }
                if primary_button(ui, "Speichern").aid("btnPmSave").clicked() {
                    out = self.submit(PmNext::Close);
                }
            });
            out
        })
    }

    fn import_key(&mut self) {
        let Some(path) = rfd::FileDialog::new().set_title("Privaten Passbolt-Schlüssel importieren").add_filter("OpenPGP-Schlüssel", &["asc", "txt", "key", "gpg"]).add_filter("Alle Dateien", &["*"]).pick_file() else { return };
        match std::fs::read_to_string(&path) {
            Ok(text) if text.contains("-----BEGIN PGP PRIVATE KEY BLOCK-----") => {
                self.pb_key_new = Some(Zeroizing::new(text));
                self.pb_key_remove = false;
                self.error.clear();
            }
            Ok(mut text) => {
                text.zeroize();
                self.error = "Die Datei enthält keinen privaten OpenPGP-Schlüssel („-----BEGIN PGP PRIVATE KEY BLOCK-----“).".into();
            }
            Err(e) => self.error = format!("Datei nicht lesbar: {e}"),
        }
    }
}

// ---------------- Entsperren ----------------

pub struct PmUnlock {
    pub provider: Provider,
    pub ops: Vec<PmOp>,
    pub need_password: bool,
    pub need_code: bool,
    pub password: Zeroizing<String>,
    pub code: Zeroizing<String>,
    pub remember: bool,
    pub error: String,
    pub busy: bool,
    pub ticket: u64,
}

impl PmUnlock {
    pub fn show(&mut self, ctx: &egui::Context) -> Outcome {
        let p = self.provider;
        modal(ctx, "pmunlock", 470.0, &format!("{} entsperren", p.label()), |ui| {
            let reason = self.ops.first().map(|o| o.reason(p)).unwrap_or_default();
            ui.label(reason).aid("lblPmReason");
            if self.ops.len() > 1 {
                hint(ui, &format!("(und {} weitere Aufträge)", self.ops.len() - 1));
            }
            ui.add_space(6.0);
            let mut enter = false;
            if self.need_password {
                ui.label(p.secret_name());
                let r = focused_field(ui, egui::TextEdit::singleline(&mut *self.password).password(true).desired_width(f32::INFINITY)).secret().aid("txtPmPassword");
                enter |= r.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
            }
            if self.need_code {
                ui.label("Bestätigungscode (TOTP)");
                let edit = egui::TextEdit::singleline(&mut *self.code).desired_width(140.0).hint_text("6 Ziffern");
                let r = if self.need_password { ui.add(edit) } else { focused_field(ui, edit) }.aid("txtPmCode");
                enter |= r.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
            }
            if self.need_password {
                ui.checkbox(&mut self.remember, format!("{} auf diesem Rechner merken", p.secret_name())).aid("chkPmRemember");
            }
            if !self.error.is_empty() {
                ui.add_space(2.0);
                ui.colored_label(err_color(ui), &self.error).aid("lblPmError");
            }
            let mut out = Outcome::Keep;
            footer(ui, |ui| {
                if ui.button("Abbrechen").aid("btnCancel").clicked() || escape_pressed(ctx) {
                    out = Outcome::Close;
                }
                let text = if self.busy { "Bitte warten …" } else { "Entsperren" };
                if (primary_button_enabled(ui, !self.busy, text).aid("btnOk").clicked() || enter) && !self.busy {
                    out = Outcome::PmUnlockSubmit;
                }
            });
            out
        })
    }
}

// ---------------- Eintrag wählen ----------------

pub struct PmPicker {
    pub provider: Provider,
    /// Zugangsdaten, für die gewählt wird
    pub cred: String,
    pub entries: Vec<Entry>,
    search: String,
    sel: Option<String>,
    pub busy: bool,
    pub error: String,
}

impl PmPicker {
    pub fn new(provider: Provider, cred: String, entries: Vec<Entry>) -> Self {
        PmPicker { provider, cred, entries, search: String::new(), sel: None, busy: false, error: String::new() }
    }

    pub fn show(&mut self, ctx: &egui::Context) -> Outcome {
        let p = self.provider;
        modal(ctx, "pmpick", 660.0, &format!("Eintrag aus {} wählen", p.label()), |ui| {
            let w = ui.available_width();
            search_field(ui, &mut self.search, "Suchen (Name, Benutzer, Adresse) …", w).aid("txtPmSearch");
            ui.add_space(6.0);
            let wanted = self.search.trim().to_lowercase();
            let list: Vec<&Entry> = self
                .entries
                .iter()
                .filter(|e| wanted.is_empty() || e.name.to_lowercase().contains(&wanted) || e.user.to_lowercase().contains(&wanted) || e.uri.to_lowercase().contains(&wanted))
                .collect();
            let mut out = Outcome::Keep;
            let max_h = (ctx.content_rect().height() - 300.0).max(120.0);
            inset(ui).show(ui, |ui| {
                egui::ScrollArea::vertical().id_salt("pm-list").max_height(max_h).auto_shrink([false, false]).show(ui, |ui| {
                    ui.spacing_mut().item_spacing.y = 2.0;
                    if self.busy {
                        hint(ui, "Wird geladen …");
                    } else if list.is_empty() {
                        hint(ui, if self.entries.is_empty() { "Keine Einträge." } else { "Kein Eintrag passt zur Suche." });
                    }
                    for e in &list {
                        let mut sub: Vec<String> = Vec::new();
                        if e.ssh_key {
                            sub.push("SSH-Schlüssel".into());
                        }
                        if !e.user.is_empty() {
                            sub.push(e.user.clone());
                        }
                        if !e.uri.is_empty() {
                            sub.push(e.uri.clone());
                        }
                        let name = if e.name.is_empty() { "(ohne Namen)" } else { e.name.as_str() };
                        let r = list_row(ui, self.sel.as_deref() == Some(e.id.as_str()), name, &sub.join("  ·  ")).aid(&format!("pmItem:{}", e.id));
                        if r.clicked() {
                            self.sel = Some(e.id.clone());
                        }
                        if r.double_clicked() {
                            out = Outcome::PmPicked(p, self.cred.clone(), (*e).clone());
                        }
                    }
                });
            });
            if !self.error.is_empty() {
                ui.add_space(2.0);
                ui.colored_label(err_color(ui), &self.error).aid("lblPmError");
            }
            footer(ui, |ui| {
                // wie in den anderen Dialogen: „Abbrechen“ ganz rechts, links daneben der Hauptknopf
                if ui.button("Abbrechen").aid("btnCancel").clicked() || escape_pressed(ctx) {
                    out = Outcome::Close;
                }
                let chosen = self.sel.as_ref().and_then(|id| self.entries.iter().find(|e| &e.id == id)).cloned();
                if primary_button_enabled(ui, chosen.is_some(), "Übernehmen").aid("btnOk").clicked() {
                    if let Some(e) = chosen {
                        out = Outcome::PmPicked(p, self.cred.clone(), e);
                    }
                }
                ui.with_layout(egui::Layout::left_to_right(egui::Align::Center), |ui| {
                    if ui.add_enabled(!self.busy, egui::Button::new("Aktualisieren")).aid("btnPmRefresh").clicked() {
                        out = Outcome::PmRefresh(p, self.cred.clone());
                    }
                    hint(ui, &format!("{} Einträge", self.entries.len()));
                });
            });
            out
        })
    }
}
