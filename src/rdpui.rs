//! Rückfragen beim Verbinden per RDP unter Linux: Anmeldung, geändertes Zertifikat, Server ohne NLA (src/freerdp.rs).

use crate::dialogs::{Outcome, error_line, escape_pressed, focused_field, modal};
use crate::widgets::*;
use eframe::egui;
use rmcore::freerdp::Question;
use rmcore::launch::{Ask, Job};
use rmcore::model::Credential;
use zeroize::Zeroizing;

pub struct RdpAsk {
    pub ask: Ask,
    user: String,
    password: Zeroizing<String>,
    pub error: String,
}

impl RdpAsk {
    pub fn new(ask: Ask) -> Self {
        let user = ask.job.cred.as_ref().map(|c| c.rdp_user()).unwrap_or_default();
        let error = match &ask.what {
            Question::Login { error } => error.clone(),
            _ => String::new(),
        };
        RdpAsk { ask, user, password: Default::default(), error }
    }

    /// Verbindung mit der Antwort darauf; Fehler = Text für den Dialog
    pub fn answer(&self) -> Result<Job, String> {
        let mut job = self.ask.job.clone();
        match &self.ask.what {
            Question::Login { .. } => {
                let user = self.user.trim();
                if user.is_empty() || self.password.is_empty() {
                    return Err("Bitte Benutzer und Kennwort eingeben.".into());
                }
                // nur für diesen Start, nichts davon kommt in den Tresor
                job.cred = Some(Credential { user_name: user.into(), password: self.password.to_string(), ..Credential::new() });
            }
            Question::Certificate { store, .. } => {
                let folder = dirs::config_dir().unwrap_or_default().join("freerdp");
                rmcore::freerdp::forget_certificate(store, &folder, &job.conn.host, job.conn.port)?;
            }
            Question::NoNla => job.opts.set("nla", "0"),
        }
        Ok(job)
    }

    pub fn show(&mut self, ctx: &egui::Context) -> Outcome {
        let name = self.ask.job.conn.name.clone();
        let mut out = Outcome::Keep;
        let mut buttons = |ui: &mut egui::Ui, yes: &str, enter: bool| {
            footer(ui, |ui| {
                if ui.button("Abbrechen").aid("btnCancel").clicked() || escape_pressed(ctx) {
                    out = Outcome::Close;
                }
                if primary_button(ui, yes).aid("btnOk").clicked() || enter {
                    out = Outcome::RdpAnswer;
                }
            });
        };
        match &self.ask.what {
            Question::Login { .. } => modal(ctx, "rdplogin", 440.0, &format!("Anmelden an „{name}“"), |ui| {
                let had_user = !self.user.is_empty();
                field_label(ui, "Benutzer");
                let edit = line_edit(&mut self.user).hint_text("Benutzer oder DOMÄNE\\Benutzer");
                let user = if had_user { ui.add(edit) } else { focused_field(ui, edit) }.aid("txtRdpUser");
                ui.add_space(6.0);
                field_label(ui, "Kennwort");
                let edit = line_edit(&mut self.password).password(true);
                let password = if had_user { focused_field(ui, edit) } else { ui.add(edit) }.secret().aid("txtRdpPassword");
                error_line(ui, &self.error);
                ui.add_space(4.0);
                hint(ui, "Gilt nur für diese Verbindung und wird nicht gespeichert.");
                let enter = (user.lost_focus() || password.lost_focus()) && ui.input(|i| i.key_pressed(egui::Key::Enter));
                buttons(ui, "Verbinden", enter);
            }),
            Question::Certificate { fingerprint, .. } => modal(ctx, "rdpcert", 520.0, "Zertifikat des Servers hat sich geändert", |ui| {
                ui.label(format!(
                    "„{name}“ meldet sich mit einem anderen Zertifikat als beim letzten Mal.\n\n\
                     Windows erneuert dieses Zertifikat etwa alle sechs Monate selbst, und nach einer Neuinstallation ist es auch neu. \
                     Es könnte sich aber auch ein fremder Rechner als dieser Server ausgeben. Im Zweifel den Fingerabdruck am Server vergleichen:"
                ))
                .aid("lblRdpText");
                ui.add_space(4.0);
                ui.add(egui::Label::new(egui::RichText::new(fingerprint).monospace().size(12.0)).wrap()).aid("lblRdpFingerprint");
                error_line(ui, &self.error);
                buttons(ui, "Neues Zertifikat annehmen", false);
            }),
            Question::NoNla => modal(ctx, "rdpnonla", 500.0, "Server ohne NLA", |ui| {
                ui.label(format!(
                    "„{name}“ bietet keine Anmeldung auf Netzwerkebene (NLA) an. Das ist zum Beispiel bei Linux-Servern mit xrdp normal.\n\n\
                     Das Kennwort wird deshalb nicht mitgeschickt. Du kannst dich nach dem Verbinden auf dem Anmeldebildschirm des Servers anmelden.\n\n\
                     Damit diese Frage nicht wiederkommt, in den Einstellungen der Verbindung „Anmeldung auf Netzwerkebene (NLA)“ ausschalten."
                ))
                .aid("lblRdpText");
                error_line(ui, &self.error);
                buttons(ui, "Ohne Kennwort verbinden", false);
            }),
        }
        out
    }
}
