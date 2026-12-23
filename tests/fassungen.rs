//! Der Tresor ist in allen Fassungen gleich (docs/MODULE.md): Auch ohne RustDesk bleiben dessen Verbindungen und Angaben beim Speichern,
//! Abgleichen, Übernehmen und Sichern unverändert. Läuft in jeder Fassung, immer gegen Wegwerf-Tresore.

use rmcore::fassung;
use rmcore::merge::merge;
use rmcore::model::*;
use rmcore::session::SessionServer;
use rmcore::takeover::take_over;
use rmcore::vault::Vault;
use rmcore::xml::{read_vault_data, write_vault_data};
use serde_json::Value;
use std::path::Path;

const MASTER: &str = "Fassungen-Test-Master-1!";
const KEY: &str = "bnVyIGVpbiBUZXN0=";
/// gespeichertes Kennwort eines RustDesk-Geräts
const SECRET: &str = " Geräte \"Kennwort\" <&> 1 ";

/// Alles, was es zu RustDesk im Tresor gibt
fn full() -> VaultData {
    let mut own = Connection::new(RUSTDESK);
    (own.name, own.host, own.group, own.notes) = ("Werkstatt".into(), "700100200".into(), "Halle/Nord".into(), "Zeile 1\nZeile 2 <&>".into());
    own.credential_id = CRED_NONE.into();
    own.options = vec![Setting { key: "unbekannt von morgen".into(), value: "x=1".into() }];
    own.set_rustdesk_password(KEY, SECRET);
    let mut taken = Connection::new(RUSTDESK);
    (taken.name, taken.host) = ("Empfang".into(), "kiosk@rd.example".into());
    taken.server = Some(ServerCopy { id: "kiosk".into(), guid: "g-1".into(), name: "KIOSK".into(), notes: "vom Server".into() });
    taken.touch();
    let mut rdp = Connection::new(RDP);
    (rdp.name, rdp.host, rdp.group) = ("Server".into(), "srv.example".into(), "Halle/Nord".into());
    VaultData {
        connections: vec![own, rdp, taken],
        folders: vec!["Halle/Nord".into(), "Nur RustDesk".into()],
        settings_modified: now_utc(),
        rustdesk_server: "http://rd.example:21114".into(),
        rustdesk_token: "rapi_nur-ein-test".into(),
        rustdesk_allow_http: true,
        rustdesk_session: SessionServer { address: "rd.example:21116".into(), relay: "relay.example".into(), key: KEY.into(), always_relay: true },
        ..Default::default()
    }
}

/// Alles zu RustDesk als Text, unabhängig von der Reihenfolge der Verbindungen
fn rustdesk_part(d: &VaultData) -> String {
    let mut all: Vec<String> = d.connections.iter().filter(|c| c.is_rustdesk()).map(|c| format!("{c:?}")).collect();
    all.sort();
    assert_eq!(all.len(), 2);
    // steht absichtlich nicht in der Debug-Ausgabe
    assert!(d.connections.iter().filter_map(|c| d.rustdesk_password(c)).eq([SECRET]) && !all.concat().contains("Geräte"));
    let s = &d.rustdesk_session;
    format!("{}\n{:?}", all.join("\n"), (&d.rustdesk_server, &d.rustdesk_token, d.rustdesk_allow_http, d.rustdesk_off, &s.address, &s.relay, &s.key, s.always_relay))
}

fn cli(vault: &Path, args: &[&str]) -> (i32, Value) {
    let mut all = vec!["--vault".to_string(), vault.to_string_lossy().into_owned()];
    all.extend(args.iter().map(|s| s.to_string()));
    let (code, out) = rmcore::cli::run(&all, &mut std::io::empty());
    assert!(!out.contains("Geräte") && !out.contains("Ger\\u") && !out.contains("rustdesk-password"), "{args:?}: {out}");
    (code, serde_json::from_str(&out).unwrap())
}

#[test]
fn nothing_gets_lost_in_the_data() {
    for off in [false, true] {
        let mut d = full();
        d.rustdesk_off = off;
        let before = rustdesk_part(&d);
        assert_eq!(rustdesk_part(&read_vault_data(&write_vault_data(&d)).unwrap()), before);

        // Abgleich mit einem Stand, der nur die RDP-Verbindung geändert hat, in beide Richtungen
        let mut other = d.clone();
        let c = other.connections.iter_mut().find(|c| c.is_rdp()).unwrap();
        (c.name, c.modified) = ("Neuer Name".into(), now_after(&c.modified));
        for m in [merge(&d, &other), merge(&other, &d)] {
            assert_eq!(rustdesk_part(&m), before);
            assert!(m.connections.len() == 3 && m.connections.iter().any(|c| c.name == "Neuer Name"));
        }
        // … und mit einem leeren Tresor
        for m in [merge(&d, &VaultData::default()), merge(&VaultData::default(), &d)] {
            assert_eq!(rustdesk_part(&m), before);
        }
        // Übernahme in einen neuen Tresor
        let mut new = VaultData::default();
        assert_eq!(take_over(&mut new, d.clone(), true).connections, 3);
        let kept: Vec<_> = new.connections.iter().filter(|c| c.is_rustdesk()).map(|c| (&c.host, &c.notes, &c.server, &c.options)).collect();
        assert_eq!(kept, d.connections.iter().filter(|c| c.is_rustdesk()).map(|c| (&c.host, &c.notes, &c.server, &c.options)).collect::<Vec<_>>());
        assert_eq!((&new.rustdesk_server, &new.rustdesk_token, new.rustdesk_allow_http), (&d.rustdesk_server, &d.rustdesk_token, true));
    }
}

/// Dasselbe über die Datei: speichern, mit der Kommandozeile ändern, sichern, neu öffnen
#[test]
fn nothing_gets_lost_in_the_file() {
    let dir = std::env::temp_dir().join(format!("rm-fassungen-{}", new_id()));
    // SAFETY: nur dieser Test liest die Umgebung
    unsafe {
        std::env::set_var(rmcore::cli::PASSWORD_ENV, MASTER);
        #[cfg(unix)]
        std::env::set_var("XDG_DATA_HOME", dir.join("lokal"));
    }
    let path = dir.join("tresor.rmv");
    let mut v = Vault::create(&path, MASTER).unwrap();
    v.data = full();
    let before = rustdesk_part(&v.data);
    v.save().unwrap();
    let now = || rustdesk_part(&Vault::unlock_as_is(&path, MASTER).unwrap().data);
    assert_eq!(now(), before);

    assert_eq!(cli(&path, &["add", "connection", "--type", "ssh", "--name", "Neu", "--host", "neu.example"]).0, 0);
    assert_eq!(cli(&path, &["set", "connection", "Server", "--host", "srv2.example"]).0, 0);
    assert_eq!(cli(&path, &["delete", "connection", "Neu"]).0, 0);
    assert_eq!(now(), before);

    let (code, out) = cli(&path, &["export"]);
    assert_eq!(code, 0, "{out}");
    let copy = std::fs::read_dir(dir.join("Sicherungen")).unwrap().flatten().map(|e| e.path()).max_by_key(|p| p.metadata().unwrap().modified().unwrap()).unwrap();
    assert_eq!(rustdesk_part(&Vault::unlock_as_is(&copy, MASTER).unwrap().data), before);

    let (_, out) = cli(&path, &["list", "connections"]);
    let shown = out["connections"].as_array().unwrap().iter().filter(|c| c["type"] == "rustdesk").count();
    if fassung::RUSTDESK {
        assert_eq!(shown, 2);
    } else {
        // Nicht gezeigt, nicht anzusprechen, nicht versehentlich zu löschen
        assert_eq!(shown, 0);
        let (_, out) = cli(&path, &["gibt es nicht"]);
        let usage = out["error"]["message"].as_str().unwrap().to_lowercase();
        assert!(usage.contains("list connections") && !usage.contains("rustdesk"), "{usage}");
        for args in [
            &["delete", "connection", "Werkstatt"][..],
            &["set", "connection", "Werkstatt", "--name", "x"],
            &["add", "connection", "--type", "rustdesk", "--name", "x", "--host", "123456789"],
            &["list", "rustdesk"],
            &["import", "rustdesk", "--all"],
            &["sync", "rustdesk"],
        ] {
            assert_ne!(cli(&path, args).0, 0, "{args:?}");
        }
    }
    assert_eq!(now(), before);
    std::fs::remove_dir_all(&dir).unwrap();
}
