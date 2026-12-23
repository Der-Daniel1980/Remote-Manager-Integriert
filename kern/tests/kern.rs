//! Tests des Sitzungskerns. Sie stehen im Kern selbst (`kern/ersatz/viewer*.rs`), weil sie nicht öffentliche Teile prüfen, und werden hier nur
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

#[test]
fn meldungen_des_geraets() {
    selbsttest::meldungen_des_geraets();
}

#[test]
fn anderer_schluessel() {
    selbsttest::anderer_schluessel();
    selbsttest::schluessel_erst_entscheiden();
}

#[test]
fn zwischenablage_grenzen() {
    selbsttest::zwischenablage_grenzen();
}

#[test]
fn anmeldung_je_art() {
    selbsttest::anmeldung_je_art();
}

#[test]
fn dateien() {
    use selbsttest::dateien::*;
    pfade();
    leere_ordner_bleiben_im_ziel();
    loeschen_der_reihe_nach();
    mehr_als_angekuendigt();
    rueckfragen();
    platz();
    ende_heisst_ende();
    #[cfg(unix)]
    ausgelassenes_wird_gezaehlt();
    dieser_pc();
}

#[test]
fn terminal() {
    selbsttest::terminal::ausgaben();
}
