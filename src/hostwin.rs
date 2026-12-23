//! Fenster zu einer eingehenden Verbindung (`--host-window`, siehe `hostrun`): erst die Frage, ob sie erlaubt ist, danach der sichtbare
//! Hinweis, dass jemand diesen PC steuert, mit „Trennen“. Es liegt immer obenauf und nimmt beim Erscheinen nicht den Fokus, damit ein
//! gerade getippter Text nicht aus Versehen etwas annimmt.

use crate::widgets::*;
use eframe::egui::{self, RichText, ViewportCommand};
use rmcore::host::Peer;
use std::io::Write;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

const SIZE: [f32; 2] = [380.0, 210.0];
/// So lange wartet die Frage auf eine Antwort, dann gilt sie als abgelehnt
const PATIENCE: Duration = Duration::from_secs(120);
/// So lange muss der Mauszeiger ruhig im Fenster sein, bevor ein Klick zählt: Sonst galt er dem, was vorher dort war
const SETTLE: Duration = Duration::from_millis(700);

#[derive(Default)]
struct Shared {
    peer: Peer,
    note: String,
}

fn lock(s: &Mutex<Shared>) -> std::sync::MutexGuard<'_, Shared> {
    s.lock().unwrap_or_else(|e| e.into_inner())
}

pub fn run() {
    let mut first = String::new();
    let _ = std::io::stdin().read_line(&mut first);
    let Some(peer) = Peer::from_line(&first) else { return };
    let shared = Arc::new(Mutex::new(Shared { peer, note: String::new() }));
    let viewport = egui::ViewportBuilder::default()
        .with_title(title(&lock(&shared).peer))
        .with_app_id("remote-manager-integriert")
        .with_inner_size(SIZE)
        .with_resizable(false)
        .with_maximize_button(false)
        .with_always_on_top()
        .with_active(false)
        .with_icon(app_icon());
    let options = eframe::NativeOptions { viewport, ..Default::default() };
    let _ = eframe::run_native(
        "remote-manager-integriert-freigabe",
        options,
        Box::new(move |cc| {
            setup_style(&cc.egui_ctx);
            Look::load().apply_to_window(cc);
            let (ctx, state) = (cc.egui_ctx.clone(), shared.clone());
            std::thread::spawn(move || {
                for line in std::io::stdin().lines().map_while(Result::ok) {
                    let mut s = lock(&state);
                    match Peer::from_line(&line) {
                        Some(p) => (s.peer, s.note) = (p, String::new()),
                        None => s.note = serde_json::from_str::<serde_json::Value>(&line).ok().and_then(|v| Some(v["note"].as_str()?.to_string())).unwrap_or_default(),
                    }
                    drop(s);
                    ctx.request_repaint();
                }
                // Verbindung vorbei. Nicht über das Fenster: Minimiert zeichnet es nicht mehr und bekäme es nicht mit
                std::process::exit(0);
            });
            let state = shared.clone();
            std::thread::spawn(move || {
                std::thread::sleep(PATIENCE);
                if !lock(&state).peer.accepted {
                    answer("ablehnen");
                }
            });
            Ok(Box::new(HostWindow { shared, settle: Settle::new(Instant::now()), placed: false }))
        }),
    );
}

fn answer(text: &str) {
    let mut out = std::io::stdout().lock();
    let _ = writeln!(out, "{text}").and_then(|()| out.flush());
}

fn title(p: &Peer) -> String {
    if p.accepted { format!("{} steuert diesen PC", p.title()) } else { "RustDesk-Anfrage".into() }
}

struct HostWindow {
    shared: Arc<Mutex<Shared>>,
    settle: Settle,
    placed: bool,
}

/// Wann zählt ein Klick? Ab dem Erscheinen gerechnet genügt nicht: Liegen zwei Fragen übereinander, steht nach der Antwort auf die obere
/// die untere schon lange da, und ein Doppelklick träfe auch sie.
struct Settle {
    shown: Instant,
    inside: Option<Instant>,
}

impl Settle {
    fn new(now: Instant) -> Settle {
        Settle { shown: now, inside: None }
    }

    /// Rest der Wartezeit. Finger haben keinen Zeiger, der vorher da sein könnte; für sie zählt das Erscheinen
    fn left(&mut self, now: Instant, inside: bool, pressed: bool, touch: bool) -> Duration {
        if !inside {
            self.inside = None;
        } else if self.inside.is_none() || (pressed && now - self.inside.unwrap_or(now) < SETTLE) {
            self.inside = Some(now);
        }
        let from = self.inside.filter(|_| !touch).unwrap_or(self.shown);
        SETTLE.saturating_sub(now - from)
    }
}

impl HostWindow {
    /// Unten rechts, über der Taskleiste
    fn place(&mut self, ctx: &egui::Context) {
        if self.placed {
            return;
        }
        if let Some(m) = ctx.input(|i| i.viewport().monitor_size) {
            self.placed = true;
            if m.x > SIZE[0] && m.y > SIZE[1] {
                ctx.send_viewport_cmd(ViewportCommand::OuterPosition(egui::pos2(m.x - SIZE[0] - 24.0, m.y - SIZE[1] - 96.0)));
            }
        }
    }
}

/// Inhalt; gibt die Antwort zurück, wenn ein Knopf gedrückt wurde
fn content(ui: &mut egui::Ui, peer: &Peer, note: &str, ready: bool) -> Option<&'static str> {
    let mut out = None;
    ui.label(RichText::new(if peer.accepted { "Dieser PC wird gerade ferngesteuert von" } else { "Darf sich dieses Gerät verbinden?" }).color(muted(ui)));
    ui.add_space(2.0);
    ui.add(egui::Label::new(RichText::new(peer.title()).family(semibold()).size(18.0)).truncate()).aid("lblHostPeer");
    if !peer.id.is_empty() {
        ui.label(format!("ID {}", rmcore::model::group_digits(&peer.id))).aid("lblHostPeerId");
    }
    ui.add_space(4.0);
    if !note.is_empty() {
        ui.colored_label(err_color(ui), note);
    } else if peer.accepted {
        hint(ui, "Sieht den Bildschirm, bedient Maus und Tastatur und teilt kopierten Text.");
    } else {
        hint(ui, "Name und ID nennt die Gegenseite selbst. Nur annehmen, wenn du diese Verbindung erwartest.");
    }
    ui.with_layout(egui::Layout::right_to_left(egui::Align::Max), |ui| {
        if peer.accepted {
            if danger_button(ui, "Trennen").aid("btnHostClose").clicked() {
                out = Some("trennen");
            }
            return;
        }
        if primary_button_enabled(ui, ready, "Annehmen").aid("btnHostAccept").clicked() {
            out = Some("annehmen");
        }
        if ui.add_enabled(ready, egui::Button::new("Ablehnen")).aid("btnHostReject").clicked() {
            out = Some("ablehnen");
        }
    });
    out
}

impl eframe::App for HostWindow {
    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        let ctx = ui.ctx().clone();
        self.place(&ctx);
        let (peer, note) = {
            let s = lock(&self.shared);
            (s.peer.clone(), s.note.clone())
        };
        ctx.send_viewport_cmd(ViewportCommand::Title(title(&peer)));
        let (inside, pressed, touch) = ctx.input(|i| (i.pointer.has_pointer(), i.pointer.any_pressed(), i.any_touches()));
        let left = self.settle.left(Instant::now(), inside, pressed, touch);
        let ready = left.is_zero();
        if !ready {
            ctx.request_repaint_after(left);
        }
        let frame = egui::Frame::new().fill(ui.visuals().panel_fill).inner_margin(16);
        if let Some(a) = egui::CentralPanel::default().frame(frame).show(ui, |ui| content(ui, &peer, &note, ready)).inner {
            answer(a);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use eframe::egui::{Event, Modifiers, PointerButton, Pos2, RawInput, Rect, vec2};

    /// Einmal zeichnen, die Mitte eines Knopfs finden, darauf klicken
    fn press(peer: &Peer, ready: bool, wanted: &str) -> Option<&'static str> {
        let ctx = egui::Context::default();
        setup_style(&ctx);
        let mut answer = None;
        let mut at: Option<Pos2> = None;
        for step in 0..5 {
            let mut input = RawInput { screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(SIZE[0], SIZE[1]))), ..Default::default() };
            if let (Some(p), 2 | 3) = (at, step) {
                input.events = vec![Event::PointerMoved(p), Event::PointerButton { pos: p, button: PointerButton::Primary, pressed: step == 2, modifiers: Modifiers::NONE }];
            }
            let mut out = ctx.run_ui(input, |ui| {
                egui::CentralPanel::default().show(ui, |ui| answer = answer.or(content(ui, peer, "", ready)));
            });
            out.textures_delta.clear();
            for s in &out.shapes {
                if let egui::Shape::Text(t) = &s.shape {
                    if t.galley.text() == wanted {
                        at = Some(t.pos + t.galley.size() / 2.0);
                    }
                    assert!(t.pos.x + t.galley.size().x <= SIZE[0] + 0.5 && t.pos.y + t.galley.size().y <= SIZE[1] + 0.5, "ragt hinaus: {}", t.galley.text());
                }
            }
        }
        at.and(answer)
    }

    #[test]
    fn a_click_counts_only_after_a_quiet_moment() {
        let start = Instant::now();
        let at = |ms| start + Duration::from_millis(ms);
        let mut s = Settle::new(start);
        assert!(!s.left(at(100), false, false, false).is_zero(), "gerade erschienen");
        assert!(s.left(at(5000), false, false, false).is_zero());
        assert!(!s.left(at(5010), true, true, false).is_zero(), "der Klick kommt mit dem Zeiger, das Fenster lag darunter");
        assert!(!s.left(at(5500), true, true, false).is_zero(), "zu früh geklickt: von vorn");
        assert!(!s.left(at(5800), true, false, false).is_zero());
        assert!(s.left(at(6300), true, true, false).is_zero(), "nach der Ruhe zählt er");
        assert!(s.left(at(9000), true, true, true).is_zero(), "Finger");
    }

    #[test]
    fn asks_first_then_offers_to_disconnect() {
        let mut p = Peer { conn: 1, id: "123456789".into(), name: "W".repeat(60), accepted: false };
        assert_eq!(press(&p, true, "Annehmen"), Some("annehmen"));
        assert_eq!(press(&p, true, "Ablehnen"), Some("ablehnen"));
        assert_eq!(press(&p, true, "Trennen"), None);
        assert_eq!(press(&p, false, "Annehmen"), None, "Klicks direkt nach dem Erscheinen zählen nicht");
        p.accepted = true;
        assert_eq!(press(&p, true, "Trennen"), Some("trennen"));
        assert_eq!(press(&p, true, "Annehmen"), None);
        assert!(title(&p).ends_with("steuert diesen PC"));
    }
}
