//! SSH_ASKPASS: ssh ruft das Programm mit der Eingabeaufforderung auf. Die Antwort kommt vom SSH-Helfer
//! (lokaler Socket mit Einmal-Token, Kennwort/Passphrase höchstens einmal); sonst fragt ein kleines Fenster.

use base64::Engine;
use base64::engine::general_purpose::STANDARD as B64;
use crate::widgets::Aid;
use eframe::egui;
use std::io::{BufRead, BufReader, Write};
use std::net::TcpStream;
use std::time::Duration;

fn ask_helper(prompt: &str) -> Option<String> {
    let port: u16 = std::env::var("RM_ASKPASS_PORT").ok()?.parse().ok()?;
    let token = std::env::var("RM_ASKPASS_TOKEN").ok()?;
    let mut s = TcpStream::connect_timeout(&([127, 0, 0, 1], port).into(), Duration::from_secs(3)).ok()?;
    s.set_read_timeout(Some(Duration::from_secs(5))).ok()?;
    s.write_all(format!("{token}\n{}\n", B64.encode(prompt)).as_bytes()).ok()?;
    let mut line = String::new();
    BufReader::new(s).read_line(&mut line).ok()?;
    let rest = line.trim().strip_prefix("1 ")?;
    String::from_utf8(B64.decode(rest).ok()?).ok()
}

pub fn run(prompt: &str) -> i32 {
    let answer = ask_helper(prompt).or_else(|| ask_user(prompt));
    match answer {
        Some(a) => {
            let mut out = std::io::stdout();
            let _ = out.write_all(format!("{a}\n").as_bytes());
            let _ = out.flush();
            0
        }
        None => 1,
    }
}

fn ask_user(prompt: &str) -> Option<String> {
    if prompt.to_lowercase().contains("(yes/no") {
        let r = rfd::MessageDialog::new()
            .set_title("SSH – unbekannter Server")
            .set_description(format!("{}\n\nNur mit „Ja“ bestätigen, wenn der Fingerabdruck stimmt.", prompt.trim()))
            .set_level(rfd::MessageLevel::Warning)
            .set_buttons(rfd::MessageButtons::YesNo)
            .show();
        return Some(if r == rfd::MessageDialogResult::Yes { "yes".into() } else { "no".into() });
    }
    let lower = prompt.to_lowercase();
    let secret = ["password", "passphrase", "pin", "kennwort", "passwort", "code", "otp", "token"].iter().any(|w| lower.contains(w));
    let result = std::sync::Arc::new(std::sync::Mutex::new(None::<String>));
    let r2 = result.clone();
    let prompt = prompt.trim().to_string();
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default().with_title("SSH – Eingabe").with_inner_size([440.0, 170.0]).with_always_on_top().with_resizable(false),
        ..Default::default()
    };
    let _ = eframe::run_native(
        "remote-manager-integriert-askpass",
        options,
        Box::new(move |_| Ok(Box::new(Prompt { prompt, secret, value: String::new(), result: r2, focused: false }))),
    );
    result.lock().ok()?.clone()
}

struct Prompt {
    prompt: String,
    secret: bool,
    value: String,
    result: std::sync::Arc<std::sync::Mutex<Option<String>>>,
    focused: bool,
}

impl eframe::App for Prompt {
    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        let ctx = ui.ctx().clone();
        egui::CentralPanel::default_margins().show(ui, |ui| {
            ui.label(&self.prompt);
            ui.add_space(6.0);
            let r = ui.add(egui::TextEdit::singleline(&mut self.value).password(self.secret).desired_width(f32::INFINITY)).secret();
            if !self.focused {
                r.request_focus();
                self.focused = true;
            }
            let enter = r.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
            ui.add_space(8.0);
            ui.horizontal(|ui| {
                if ui.button("OK").clicked() || enter {
                    *self.result.lock().unwrap() = Some(self.value.clone());
                    ctx.send_viewport_cmd(egui::ViewportCommand::Close);
                }
                if ui.button("Abbrechen").clicked() || ui.input(|i| i.key_pressed(egui::Key::Escape)) {
                    ctx.send_viewport_cmd(egui::ViewportCommand::Close);
                }
            });
        });
    }
}
