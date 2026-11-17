//! Kompatibilität mit dem Tresor der C#-Version. Läuft nur, wenn RM_COMPAT_VAULT und RM_COMPAT_PW gesetzt sind:
//! öffnet den Tresor, prüft den Inhalt, ergänzt eine Verbindung „Rust-Kompat“ und speichert.

use rmcore::model::*;
use rmcore::vault::Vault;

#[test]
fn open_and_extend_csharp_vault() {
    let (Ok(path), Ok(pw)) = (std::env::var("RM_COMPAT_VAULT"), std::env::var("RM_COMPAT_PW")) else {
        eprintln!("übersprungen (RM_COMPAT_VAULT/RM_COMPAT_PW nicht gesetzt)");
        return;
    };
    let mut v = Vault::unlock(std::path::Path::new(&path), &pw).expect("C#-Tresor muss sich öffnen lassen");
    println!("Verbindungen: {}, Zugangsdaten: {}", v.data.connections.len(), v.data.credentials.len());
    assert!(!v.data.connections.is_empty());
    assert!(v.data.rdp_defaults.iter().any(|s| s.key == "clipboard"));
    for c in &v.data.connections {
        assert!(c.kind == RDP || c.kind == SSH, "Typ {}", c.kind);
        println!("  {:<4} {:<38} {:<32} {}", c.kind, c.name, c.host_display(), c.last_used_display());
    }
    let key_creds = v.data.credentials.iter().filter(|c| !c.private_key.is_empty()).count();
    println!("Zugangsdaten mit Schlüssel im Tresor: {key_creds}");
    for c in v.data.credentials.iter().filter(|c| !c.private_key.is_empty()) {
        assert!(c.private_key.starts_with("-----BEGIN OPENSSH PRIVATE KEY-----\n"), "Schlüssel mit LF-Zeilenenden");
    }
    v.data.connections.retain(|c| c.name != "Rust-Kompat");
    let mut c = Connection::new(SSH);
    c.name = "Rust-Kompat".into();
    c.host = "rust.example".into();
    c.group = "Kompatibilität".into();
    c.notes = "Mit Umlauten äöü & <Sonderzeichen>".into();
    set_setting(&mut c.options, "keepalive", Some("60"));
    c.touch();
    v.data.connections.push(c);
    v.save().expect("speichern");
    let again = Vault::unlock(std::path::Path::new(&path), &pw).unwrap();
    assert!(again.data.connections.iter().any(|c| c.name == "Rust-Kompat" && c.notes.contains("äöü & <")));
}
