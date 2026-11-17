//! Doppelklick auf den Text einer Tabellenzeile muss bei der Zeile ankommen (in app.rs: Verbinden). Markierbare Texte
//! (egui-Standard) fangen Klicks selbst ab – darum schaltet die Verbindungsliste sie aus.

use eframe::egui::{self, Event, PointerButton, Pos2, RawInput};
use egui_extras::{Column, TableBuilder};

/// Spielt einen Doppelklick auf den Text der ersten Zeile ab; true, wenn die Zeile ihn gemeldet hat
fn double_click_reaches_row(selectable: bool) -> bool {
    let ctx = egui::Context::default();
    let mut label_rect = egui::Rect::NOTHING;
    let mut double = false;
    let screen = egui::Rect::from_min_size(Pos2::ZERO, egui::vec2(600.0, 300.0));
    let frame = |t: f64, events: Vec<Event>, label_rect: &mut egui::Rect, double: &mut bool| {
        let input = RawInput { screen_rect: Some(screen), time: Some(t), events, ..Default::default() };
        let mut out = ctx.run_ui(input, |ui| {
            ui.style_mut().interaction.selectable_labels = selectable;
            TableBuilder::new(ui).sense(egui::Sense::click()).column(Column::exact(300.0)).body(|body| {
                body.rows(22.0, 1, |mut row| {
                    row.col(|ui| {
                        *label_rect = ui.label("server01 - Fileserver").rect;
                    });
                    *double |= row.response().double_clicked();
                });
            });
        });
        out.textures_delta.clear(); // ohne Grafikkarte: Schrifttextur bewusst verwerfen
    };
    frame(0.0, vec![], &mut label_rect, &mut double);
    let pos = label_rect.center();
    let button = |pressed| Event::PointerButton { pos, button: PointerButton::Primary, pressed, modifiers: Default::default() };
    frame(0.05, vec![Event::PointerMoved(pos)], &mut label_rect, &mut double);
    for (i, pressed) in [true, false, true, false].into_iter().enumerate() {
        frame(0.1 + i as f64 * 0.05, vec![button(pressed)], &mut label_rect, &mut double);
    }
    double
}

#[test]
fn double_click_on_row_text() {
    assert!(!double_click_reaches_row(true), "Annahme zur Ursache: markierbarer Text fängt den Doppelklick ab");
    assert!(double_click_reaches_row(false), "ohne markierbaren Text kommt der Doppelklick bei der Zeile an");
}
