//! Tests des Sitzungskerns. Sie stehen im Kern selbst (`kern/ersatz/viewer.rs`), weil sie nicht öffentliche Teile prüfen, und werden hier nur
//! aufgerufen: `cargo test` für die Bibliothek ginge nicht, RustDesks eigene Tests brauchen Dateien, die nicht übernommen sind.
use rm_kern::viewer::selbsttest;

#[test]
fn eigener_name_und_ordner() {
    selbsttest::eigener_name_und_ordner();
}

#[test]
fn meldungen() {
    selbsttest::meldungen();
}

#[test]
fn bild_wird_rgba() {
    selbsttest::bild_wird_rgba();
}

#[test]
fn zwischenablage() {
    selbsttest::zwischenablage();
}

#[test]
fn bildschirme() {
    selbsttest::bildschirme();
}
