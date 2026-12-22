//! Programmsymbol: Plausibilität und packaging/remote-manager-integriert.png aktuell halten
//! (neu schreiben: RM_WRITE_ICON=1 cargo test --test icon)

#[path = "../src/icon.rs"]
mod icon;

#[test]
fn icon() {
    for size in [16, 32, 256] {
        let px = icon::rgba(size);
        let s = size as usize;
        assert_eq!(px.len(), s * s * 4);
        assert_eq!(px[3], 0, "Ecke durchsichtig");
        assert_eq!(px[(s / 2 * s + s / 2) * 4 + 3], 255, "Mitte deckend");
    }
    assert_eq!(icon::dib(48).len(), 40 + 48 * 48 * 4 + 8 * 48);

    let png = icon::png(256);
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("packaging").join("remote-manager-integriert.png");
    if std::env::var_os("RM_WRITE_ICON").is_some() {
        std::fs::write(&path, &png).unwrap();
    }
    assert!(std::fs::read(&path).unwrap() == png, "packaging/remote-manager-integriert.png ist veraltet – mit RM_WRITE_ICON=1 cargo test --test icon neu schreiben");
}
