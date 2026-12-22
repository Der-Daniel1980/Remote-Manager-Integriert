//! Alle Sonderzeichen der Oberfläche müssen in den eingebauten Schriften vorhanden sein – sonst erscheint ein leeres Kästchen.

use eframe::egui;

#[test]
fn ui_glyphs() {
    let ctx = egui::Context::default();
    ctx.run_ui(Default::default(), |_| {}).textures_delta.clear(); // ohne Grafikkarte: Schrifttextur bewusst verwerfen
    let mut missing = Vec::new();
    for f in ["src/app.rs", "src/view.rs", "src/pmui.rs", "src/rdui.rs", "src/dialogs.rs", "src/widgets.rs", "src/askpass.rs"] {
        let src = std::fs::read_to_string(std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join(f)).unwrap();
        for line in src.lines().filter(|l| !l.trim_start().starts_with("//")) {
            for ch in line.chars().filter(|c| !c.is_ascii()) {
                let ok = ctx.fonts_mut(|fonts| fonts.has_glyph(&egui::FontId::proportional(14.0), ch));
                if !ok && !missing.contains(&ch) {
                    missing.push(ch);
                }
            }
        }
    }
    assert!(missing.is_empty(), "Zeichen ohne Schrift: {}", missing.iter().map(|c| format!("{c} U+{:04X}", *c as u32)).collect::<Vec<_>>().join(", "));
}
