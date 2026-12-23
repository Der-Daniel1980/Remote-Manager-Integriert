//! Fenster „Zusehen“: zeigt, was Claude in einer laufenden Sitzung gerade sieht. Es benutzt dieselbe Sitzung, nimmt keine Eingaben für das Gerät
//! an und steht nur im Speicher. Offen ist es erst nach einem Klick, und Schließen beendet die Sitzung nicht.
//!
//! Ein eigenes Fenster desselben Programms (egui „deferred viewport“): Es zeichnet sich selbst neu und läuft weiter, während das Hauptfenster
//! minimiert ist.

use super::*;
use rmcore::ki::Art;
use rmcore::ki::hub::{Ansicht, Blick, Hub, Zustand};
use rmcore::ki::leitung::Stand;
use std::sync::{Arc, Mutex, MutexGuard};

/// So oft sieht das Fenster nach etwas Neuem
const EVERY: Duration = Duration::from_millis(200);

pub(super) struct Zusehen {
    pub(super) id: u64,
    device: String,
    art: Art,
    inside: Arc<Mutex<Inhalt>>,
}

#[derive(Default)]
struct Inhalt {
    seen: u64,
    picture: Option<egui::TextureHandle>,
    history: String,
    themed: bool,
    closed: bool,
}

fn lock(m: &Mutex<Inhalt>) -> MutexGuard<'_, Inhalt> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

impl Zusehen {
    pub(super) fn new(v: &Ansicht) -> Zusehen {
        Zusehen { id: v.id, device: v.device.name.clone(), art: v.art, inside: Arc::default() }
    }

    pub(super) fn is_open(&self) -> bool {
        !lock(&self.inside).closed
    }

    fn viewport(&self) -> egui::ViewportId {
        egui::ViewportId::from_hash_of(("claude-zusehen", self.id))
    }

    /// Nur nach einem Klick auf „Zusehen“
    pub(super) fn to_front(&self, ctx: &egui::Context) {
        ctx.send_viewport_cmd_to(self.viewport(), egui::ViewportCommand::Minimized(false));
        ctx.send_viewport_cmd_to(self.viewport(), egui::ViewportCommand::Focus);
    }

    pub(super) fn show(&self, ctx: &egui::Context, hub: &Arc<Hub>, theme: egui::SystemTheme) {
        let size = if self.art == Art::Screen { [1000.0, 680.0] } else { [820.0, 520.0] };
        let builder = egui::ViewportBuilder::default()
            .with_title(format!("Zusehen: Claude auf „{}“ – {APP_NAME}", self.device))
            .with_app_id("remote-manager-integriert")
            .with_inner_size(size)
            .with_min_inner_size([420.0, 260.0])
            .with_icon(app_icon());
        let (id, device, art, inside, hub) = (self.id, self.device.clone(), self.art, self.inside.clone(), hub.clone());
        ctx.show_viewport_deferred(self.viewport(), builder, move |ui, _| {
            let ctx = ui.ctx().clone();
            let mut i = lock(&inside);
            if !std::mem::replace(&mut i.themed, true) {
                ctx.send_viewport_cmd(egui::ViewportCommand::SetTheme(theme));
            }
            if ctx.input(|i| i.viewport().close_requested()) {
                i.closed = true;
            }
            if !i.closed {
                window(ui, &mut i, &hub, id, &device, art);
            }
            if i.closed {
                hub.watch(id, false);
                *i = Inhalt { closed: true, ..Default::default() };
                ctx.request_repaint_of(egui::ViewportId::ROOT);
            }
        });
    }
}

fn window(ui: &mut egui::Ui, i: &mut Inhalt, hub: &Hub, id: u64, device: &str, art: Art) {
    match hub.glance(id, i.seen) {
        Blick::Same => {}
        Blick::Nothing => (i.seen, i.picture, i.history) = (0, None, String::new()),
        Blick::Picture(n, data) => {
            i.seen = n;
            if let Some(image) = picture(&data) {
                match &mut i.picture {
                    Some(t) => t.set(image, egui::TextureOptions::LINEAR),
                    None => i.picture = Some(ui.ctx().load_texture("claude-zusehen", image, egui::TextureOptions::LINEAR)),
                }
            }
        }
        Blick::History(n, text) => (i.seen, i.history) = (n, text),
    }
    let view = hub.views().into_iter().find(|v| v.id == id);
    let ended = match view.as_ref().map(|v| &v.state) {
        Some(Zustand::Ended(reason)) => Some(reason.clone()),
        Some(_) => None,
        None => Some(String::new()),
    };
    if ended.is_none() {
        ui.ctx().request_repaint_after(EVERY);
    }
    let p = palette(ui);
    egui::Panel::top("leiste").frame(egui::Frame::new().fill(p.surface).inner_margin(egui::Margin::symmetric(12, 7))).show(ui, |ui| {
        ui.horizontal(|ui| {
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if ended.is_none() {
                    if danger_button(ui, "Beenden").aid("btnWatchStop").on_hover_text("Sitzung sofort trennen").clicked() {
                        hub.stop(id);
                        (i.seen, i.picture, i.history) = (0, None, String::new());
                    }
                } else if ui.button("Schließen").aid("btnWatchClose").clicked() {
                    i.closed = true;
                }
                ui.with_layout(egui::Layout::left_to_right(egui::Align::Center), |ui| {
                    ui.add(egui::Label::new(RichText::new(format!("Claude auf „{device}“")).family(semibold())).truncate());
                    let last = view.as_ref().map(|v| v.last.as_str()).filter(|l| ended.is_none() && !l.is_empty()).map(|l| format!(" · {l}")).unwrap_or_default();
                    ui.add(egui::Label::new(RichText::new(format!("· nur ansehen{last}")).small().color(muted(ui))).truncate()).aid("lblWatchLast");
                });
            });
        });
    });
    egui::CentralPanel::no_frame().frame(egui::Frame::new().fill(p.bg).inner_margin(if i.picture.is_some() { 0 } else { 12 })).show(ui, |ui| {
        let middle = |ui: &mut egui::Ui, text: String| {
            ui.centered_and_justified(|ui| ui.add(egui::Label::new(RichText::new(text).color(muted(ui))).wrap()).aid("lblWatchState"));
        };
        if let Some(reason) = ended {
            middle(ui, if reason.is_empty() { "Die Sitzung ist beendet.".into() } else { format!("Die Sitzung ist beendet: {reason}") });
        } else if view.is_some_and(|v| v.state != Zustand::Live(Stand::Running)) {
            middle(ui, "Die Verbindung wird gerade wiederhergestellt …".into());
        } else if let Some(t) = &i.picture {
            ui.centered_and_justified(|ui| ui.add(egui::Image::new(t).fit_to_fraction(egui::Vec2::splat(1.0)).alt_text("Bildschirm, den Claude sieht")).aid("imgWatch"));
        } else if art == Art::Screen {
            middle(ui, "Warten auf das erste Bild …".into());
        } else if i.history.is_empty() {
            middle(ui, "Claude hat in dieser Sitzung noch nichts getan.".into());
        } else {
            egui::ScrollArea::both().auto_shrink([false, false]).stick_to_bottom(true).show(ui, |ui| {
                ui.add(egui::Label::new(RichText::new(&i.history).monospace()).extend()).aid("txtWatchHistory");
            });
        }
    });
}

#[cfg(ki_kern)]
fn picture(data: &str) -> Option<egui::ColorImage> {
    crate::kibild::unpack(data).map(|(size, rgb)| egui::ColorImage::from_rgb(size, &rgb))
}
#[cfg(not(ki_kern))]
fn picture(_: &str) -> Option<egui::ColorImage> {
    None
}
