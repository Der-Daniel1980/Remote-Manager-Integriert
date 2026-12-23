//! Eigenes Testprogramm: Die Zwischenablage bleibt danach für den ganzen Prozess aus.
use rm_kern::viewer::selbsttest::hintergrund;

#[test]
fn hintergrund() {
    hintergrund::tasten();
    hintergrund::ohne_zwischenablage();
}
