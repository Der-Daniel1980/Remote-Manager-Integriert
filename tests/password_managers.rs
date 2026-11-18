//! Passwortmanager gegen die Nachbauten tools/mock_bw.py und tools/mock_passbolt.py (docs/PASSWORTMANAGER.md §7).
//! Die Nachbauten brechen mit Exit-Code 9 ab, wenn ein Geheimnis in den Argumenten steht, Pflichtoptionen fehlen oder
//! stdin unerwartet Text enthält – das zeigt sich hier als Fehler. Läuft nur, wenn Python vorhanden ist.

use rmcore::model::*;
use rmcore::pm::{self, Access, Config, Mfa, PmError, Provider, Tool};
use serde_json::{json, Value};
use std::path::{Path, PathBuf};
use std::time::Duration;
use zeroize::Zeroizing;

const LOGIN: &str = "11111111-2222-4333-8444-555555555555";
const SSHKEY: &str = "22222222-2222-4333-8444-555555555555";
const GONE: &str = "33333333-2222-4333-8444-555555555555";
const RES: &str = "aaaaaaaa-bbbb-4ccc-8ddd-eeeeeeeeeeee";
const KEY: &str = "-----BEGIN PGP PRIVATE KEY BLOCK-----\n\nMOCK-KEY-1\n-----END PGP PRIVATE KEY BLOCK-----\n";

fn python() -> Option<PathBuf> {
    for name in ["python", "python3"] {
        if let Some(p) = rmcore::launch::find_in_path(name) {
            if std::process::Command::new(&p).args(["-c", "pass"]).output().is_ok_and(|o| o.status.success()) {
                return Some(p);
            }
        }
    }
    None
}

struct Fixture {
    state: PathBuf,
    tool: Tool,
}

impl Fixture {
    fn new(name: &str, mock: &str, state: Value) -> Option<Fixture> {
        let Some(py) = python() else {
            eprintln!("Python fehlt – Test übersprungen");
            return None;
        };
        let dir = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join("pm").join(name);
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let script = Path::new(env!("CARGO_MANIFEST_DIR")).join("tools").join(mock);
        let state_path = dir.join("state.json");
        std::fs::write(&state_path, state.to_string()).unwrap();
        let var = if mock.contains("bw") { "MOCK_BW_STATE" } else { "MOCK_PB_STATE" };
        // Hülle als „Programm“: setzt die Zustandsdatei nur für diesen Aufruf (Tests laufen parallel)
        #[cfg(windows)]
        let program = {
            let p = dir.join("tool.cmd");
            std::fs::write(&p, format!("@set \"{var}={}\"\r\n@\"{}\" -I \"{}\" %*\r\n", state_path.display(), py.display(), script.display())).unwrap();
            p
        };
        #[cfg(not(windows))]
        let program = {
            use std::os::unix::fs::PermissionsExt;
            let p = dir.join("tool");
            std::fs::write(&p, format!("#!/bin/sh\n{var}='{}' exec '{}' -I '{}' \"$@\"\n", state_path.display(), py.display(), script.display())).unwrap();
            std::fs::set_permissions(&p, std::fs::Permissions::from_mode(0o755)).unwrap();
            p
        };
        Some(Fixture { state: state_path, tool: Tool { program, timeout: Duration::from_secs(30) } })
    }

    fn read(&self) -> Value {
        serde_json::from_str(&std::fs::read_to_string(&self.state).unwrap()).unwrap()
    }

    fn set(&self, key: &str, value: Value) {
        let mut st = self.read();
        st[key] = value;
        std::fs::write(&self.state, st.to_string()).unwrap();
    }

    fn calls(&self) -> Vec<Value> {
        self.read()["calls"].as_array().cloned().unwrap_or_default()
    }

    fn last_env(&self) -> Vec<String> {
        let calls = self.calls();
        calls.last().unwrap()["env"].as_array().unwrap().iter().map(|v| v.as_str().unwrap().to_string()).collect()
    }
}

fn bw_state() -> Value {
    json!({
        "server": null, "email": "privat@example.org", "logged_in": true, "password": "Master-Ä-1", "session": null,
        "items": [
            {"id": LOGIN, "type": 1, "name": "Heimserver", "deletedDate": null,
             "login": {"username": "anna", "password": "Kennwort-Ü-1", "uris": [{"uri": "ssh://nas.home"}]}},
            {"id": SSHKEY, "type": 5, "name": "Ed25519 privat", "deletedDate": null,
             "sshKey": {"privateKey": "-----BEGIN OPENSSH PRIVATE KEY-----\nAAAA\n-----END OPENSSH PRIVATE KEY-----", "publicKey": "ssh-ed25519 AAAA privat", "keyFingerprint": "SHA256:abc"}},
            {"id": GONE, "type": 1, "name": "Gelöscht", "deletedDate": "2026-11-01T00:00:00Z", "login": {"username": "x", "password": "Weg-1"}},
            {"id": "44444444-2222-4333-8444-555555555555", "type": 3, "name": "Karte"}
        ]
    })
}

#[test]
fn bitwarden() {
    let Some(f) = Fixture::new("bw", "mock_bw.py", bw_state()) else { return };
    // Geheimnisse des Aufrufers dürfen nicht an das Kindprogramm vererbt werden (§4.2)
    unsafe {
        std::env::set_var("RM_MASTER_PASSWORD", "geerbt-1");
        std::env::set_var("RM_BITWARDEN_PASSWORD", "geerbt-2");
    }
    let st = pm::bw_status(&f.tool).unwrap();
    assert_eq!((st.status.as_str(), st.email.as_str()), ("locked", "privat@example.org"));
    assert_eq!(st.describe(), "Angemeldet als privat@example.org");
    let cfg = Config::default();
    let vault = Path::new("C:/nicht/benutzt.rmv");

    match pm::open(Provider::Bitwarden, vault, &cfg, f.tool.clone(), "falsch", "") {
        Err(PmError::Unlock(m)) => assert!(m.contains("Invalid master password"), "{m}"),
        Err(e) => panic!("falsches Passwort: {e:?}"),
        Ok(_) => panic!("falsches Passwort angenommen"),
    }
    let a = pm::open(Provider::Bitwarden, vault, &cfg, f.tool.clone(), "Master-Ä-1", "").unwrap();
    let calls = f.calls();
    let unlock = calls.iter().find(|c| c["args"][0] == "unlock").unwrap();
    assert!(unlock["env"].as_array().unwrap().contains(&json!("RM_BW_PASSWORD")), "Master-Passwort über die Umgebung");
    assert!(calls.iter().any(|c| c["args"][0] == "sync"), "nach dem Entsperren abgleichen");

    let list = pm::list(&a).unwrap();
    assert_eq!(list.len(), 2, "gelöschte Elemente und Karten fehlen: {list:?}");
    assert_eq!((list[0].name.as_str(), list[0].ssh_key), ("Ed25519 privat", true));
    assert_eq!((list[1].id.as_str(), list[1].user.as_str(), list[1].uri.as_str()), (LOGIN, "anna", "ssh://nas.home"));
    let env = f.last_env();
    assert!(env.contains(&"BW_SESSION".to_string()) && !env.iter().any(|e| e.starts_with("RM_")), "Umgebung: {env:?}");

    let got = pm::fetch(&a, LOGIN).unwrap();
    assert_eq!((got.user.as_str(), got.password.as_str()), ("anna", "Kennwort-Ü-1"));
    let mut cred = Credential { user_name: "alt".into(), domain: "FIRMA".into(), source: SOURCE_BITWARDEN.into(), source_id: LOGIN.into(), ..Credential::new() };
    got.apply(&mut cred);
    assert_eq!((cred.user_name.as_str(), cred.password.as_str(), cred.domain.as_str()), ("anna", "Kennwort-Ü-1", "FIRMA"));
    let key = pm::fetch(&a, SSHKEY).unwrap();
    assert!(key.private_key.contains("OPENSSH PRIVATE KEY") && key.password.is_empty() && key.public_key == "ssh-ed25519 AAAA privat");

    assert_eq!(pm::fetch(&a, GONE).err(), Some(PmError::NotFound));
    let before = f.calls().len();
    assert_eq!(pm::fetch(&a, "--help").err(), Some(PmError::NotFound));
    assert_eq!(f.calls().len(), before, "ungültige Kennung erreicht das Programm nicht");

    // Sitzung anderswo beendet → gesperrt
    f.set("session", Value::Null);
    let e = pm::fetch(&a, LOGIN).unwrap_err();
    assert_eq!(e, PmError::Locked);
    assert!(e.needs_input());
    assert_eq!(e.message(Provider::Bitwarden), "Bitwarden: Sitzung abgelaufen – bitte erneut entsperren.");

    let a = pm::open(Provider::Bitwarden, vault, &cfg, f.tool.clone(), "Master-Ä-1", "").unwrap();
    pm::bw_lock(&f.tool, &a.secret);
    assert!(f.read()["session"].is_null(), "bw lock beendet die Sitzung");

    // nie ein Geheimnis in den Argumenten, immer ohne Rückfragen (sonst Exit 9 im Nachbau)
    for c in f.calls() {
        let args: Vec<&str> = c["args"].as_array().unwrap().iter().map(|v| v.as_str().unwrap()).collect();
        assert!(args.contains(&"--nointeraction") && args.contains(&"--response"), "{args:?}");
        assert!(!args.iter().any(|a| a.contains("Master-Ä-1") || a.contains("Kennwort-Ü-1")), "{args:?}");
        let env: Vec<&str> = c["env"].as_array().unwrap().iter().map(|v| v.as_str().unwrap()).collect();
        assert!(!env.contains(&"RM_MASTER_PASSWORD") && !env.contains(&"RM_BITWARDEN_PASSWORD"), "geerbt: {env:?}");
    }
}

#[test]
fn bitwarden_login_and_errors() {
    let mut st = bw_state();
    st["logged_in"] = json!(false);
    let Some(f) = Fixture::new("bw-login", "mock_bw.py", st) else { return };
    let vault = Path::new("C:/nicht/benutzt.rmv");
    assert_eq!(pm::open(Provider::Bitwarden, vault, &Config::default(), f.tool.clone(), "Master-Ä-1", "").err(), Some(PmError::NotLoggedIn));
    let st = pm::bw_prepare_login(&f.tool, "https://vault.bitwarden.eu/").unwrap();
    assert_eq!((st.status.as_str(), st.server.as_str()), ("unauthenticated", "https://vault.bitwarden.eu"));
    let n = f.calls().len();
    pm::bw_prepare_login(&f.tool, "https://vault.bitwarden.eu").unwrap();
    assert_eq!(f.calls().len(), n + 1, "gleicher Server: nur Status, kein erneutes Setzen");
    assert!(pm::bw_prepare_login(&f.tool, "http://vault.example").is_err(), "nur https");
    assert_eq!(pm::open(Provider::Bitwarden, vault, &Config::default(), f.tool.clone(), "", "").err(), Some(PmError::Unlock("Master-Passwort fehlt.".into())));

    // Zeitlimit
    f.set("sleep", json!(4));
    let slow = Tool { program: f.tool.program.clone(), timeout: Duration::from_millis(1500) };
    assert_eq!(pm::bw_status(&slow).err(), Some(PmError::Timeout));
    // Programm fehlt
    let missing = Config { program: "C:/gibt/es/nicht/bw.exe".into(), ..Default::default() };
    assert_eq!(Tool::find(Provider::Bitwarden, &missing).err(), Some(PmError::NoProgram));
    assert!(PmError::NoProgram.message(Provider::Passbolt).starts_with("Passbolt: Programm nicht gefunden – bitte go-passbolt-cli (passbolt)"));
}

fn pb_state(mfa: &str) -> Value {
    json!({
        "server": "https://passbolt.test", "key_marker": "MOCK-KEY-1", "passphrase": "Phrase-ß-1", "mfa": mfa,
        "code": "123456", "totp_secret": "JBSWY3DPEHPK3PXP",
        "resources": [
            {"id": RES, "name": "DC01 Admin", "username": "FIRMA\\admin", "uri": "rdp://dc01", "password": "Pb-Kennwort-1"},
            {"id": "bbbbbbbb-bbbb-4ccc-8ddd-eeeeeeeeeeee", "name": "Altsystem", "username": "", "uri": "", "password": "Pb-Kennwort-2"}
        ]
    })
}

fn pb_access(f: &Fixture, mfa: Mfa, pass: &str, totp: &str) -> Access {
    Access {
        provider: Provider::Passbolt,
        tool: f.tool.clone(),
        secret: Zeroizing::new(pass.into()),
        server: "https://passbolt.test".into(),
        private_key: Zeroizing::new(KEY.into()),
        mfa,
        totp: Zeroizing::new(totp.into()),
    }
}

#[test]
fn passbolt_without_mfa() {
    let Some(f) = Fixture::new("pb-none", "mock_passbolt.py", pb_state("none")) else { return };
    let a = pb_access(&f, Mfa::None, "Phrase-ß-1", "");
    let list = pm::list(&a).unwrap();
    assert_eq!(list.iter().map(|e| e.name.as_str()).collect::<Vec<_>>(), ["Altsystem", "DC01 Admin"]);
    assert_eq!((list[1].user.as_str(), list[1].uri.as_str()), ("FIRMA\\admin", "rdp://dc01"));
    let got = pm::fetch(&a, RES).unwrap();
    assert_eq!((got.user.as_str(), got.password.as_str()), ("FIRMA\\admin", "Pb-Kennwort-1"));
    let calls = f.calls();
    let last = calls.last().unwrap();
    assert_eq!(last["mfamode"], "none");
    assert_eq!(last["stdin"], 0, "ohne Code bleibt stdin leer");
    let env = f.last_env();
    assert!(env.contains(&"USERPASSWORD".to_string()) && env.contains(&"USERPRIVATEKEY".to_string()) && !env.contains(&"MFATOTPTOKEN".to_string()));
    assert_eq!(pm::fetch(&a, "cccccccc-bbbb-4ccc-8ddd-eeeeeeeeeeee").err(), Some(PmError::NotFound));
    match pm::list(&pb_access(&f, Mfa::None, "falsch", "")) {
        Err(e @ PmError::Unlock(_)) => assert!(e.needs_input() && e.message(Provider::Passbolt).starts_with("Passbolt: Entsperren fehlgeschlagen: logging in: authentication failed")),
        other => panic!("falsche Passphrase: {:?}", other.err()),
    }
    let mut wrong_server = pb_access(&f, Mfa::None, "Phrase-ß-1", "");
    wrong_server.server = "https://anderer.test".into();
    assert!(matches!(pm::list(&wrong_server), Err(PmError::Other(_))));
    for c in f.calls() {
        let args = c["args"].to_string();
        assert!(!args.contains("Phrase-ß-1") && !args.contains("MOCK-KEY-1") && !args.contains("Pb-Kennwort"), "{args}");
    }
}

#[test]
fn passbolt_with_totp() {
    let Some(f) = Fixture::new("pb-totp", "mock_passbolt.py", pb_state("totp")) else { return };
    // Code abfragen: geht über stdin, gilt für genau einen Aufruf
    let mut a = pb_access(&f, Mfa::Ask, "Phrase-ß-1", "123456");
    assert_eq!(pm::fetch(&a, RES).unwrap().password.as_str(), "Pb-Kennwort-1");
    let calls = f.calls();
    assert_eq!((calls.last().unwrap()["mfamode"].as_str(), calls.last().unwrap()["stdin"].as_i64()), (Some("interactive-totp"), Some(7)));
    a.forget_code();
    assert!(a.needs_code());
    let n = f.calls().len();
    assert_eq!(pm::fetch(&a, RES).err(), Some(PmError::NeedCode));
    assert_eq!(f.calls().len(), n, "ohne Code kein Aufruf");
    assert_eq!(pm::fetch(&pb_access(&f, Mfa::Ask, "Phrase-ß-1", "654321"), RES).err(), Some(PmError::NeedCode));
    // Geheimnis hinterlegt
    let s = pb_access(&f, Mfa::Secret, "Phrase-ß-1", "JBSWY3DPEHPK3PXP");
    assert_eq!(pm::list(&s).unwrap().len(), 2);
    assert!(f.last_env().contains(&"MFATOTPTOKEN".to_string()));
    // Server verlangt einen Code, eingestellt ist keiner: ein Einstellungsfehler, kein Dialog ohne Codefeld
    match pm::list(&pb_access(&f, Mfa::None, "Phrase-ß-1", "")) {
        Err(e @ PmError::NotConfigured(_)) => assert!(!e.needs_input() && e.message(Provider::Passbolt).contains("zweiten Faktor")),
        other => panic!("{:?}", other.err()),
    }
    // hinterlegtes Geheimnis passt nicht
    assert!(matches!(pm::list(&pb_access(&f, Mfa::Secret, "Phrase-ß-1", "AAAAAAAAAAAAAAAA")), Err(PmError::Other(m)) if m.contains("TOTP-Geheimnis")));
}

/// Zeitüberschreitung beendet auch das Programm hinter der .cmd-Hülle (sonst liefe es mit Geheimnissen in der Umgebung weiter)
#[cfg(windows)]
#[test]
fn timeout_kills_the_whole_tree() {
    let Some(f) = Fixture::new("bw-tree", "mock_bw.py", bw_state()) else { return };
    f.set("sleep", json!(4));
    let slow = Tool { program: f.tool.program.clone(), timeout: Duration::from_millis(1500) };
    let started = std::time::Instant::now();
    assert_eq!(pm::bw_status(&slow).err(), Some(PmError::Timeout));
    assert!(started.elapsed() < Duration::from_secs(4), "kehrt nach dem Zeitlimit zurück");
    // überlebte der Python-Prozess hinter bw.cmd, vermerkte er nach seiner Pause „woke“
    std::thread::sleep(Duration::from_secs(5));
    assert!(f.read().get("woke").is_none(), "das Programm hinter der .cmd-Hülle lief nach der Zeitüberschreitung weiter");
}

/// Einrichten über den Systemspeicher (Windows DPAPI) – unter Linux bräuchte das den Secret Service
#[cfg(windows)]
#[test]
fn passbolt_open_checks_settings() {
    let Some(f) = Fixture::new("pb-open", "mock_passbolt.py", pb_state("none")) else { return };
    let vault = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join("pm").join("pb-open").join("vault.rmv");
    pm::clear_passbolt_key(&vault);
    pm::clear_totp_secret(&vault);
    let mut cfg = Config { program: f.tool.program.to_string_lossy().into(), server: "http://passbolt.test".into(), mfa: Mfa::None };
    let open = |cfg: &Config| pm::open(Provider::Passbolt, &vault, cfg, f.tool.clone(), "Phrase-ß-1", "");
    assert!(matches!(open(&cfg), Err(PmError::NotConfigured(m)) if m.contains("Server-Adresse")));
    cfg.server = "https://passbolt.test/".into();
    assert!(matches!(open(&cfg), Err(PmError::NotConfigured(m)) if m.contains("privaten Schlüssel")));
    assert!(pm::store_passbolt_key(&vault, "kein Schlüssel").is_err());
    pm::store_passbolt_key(&vault, &KEY.replace('\n', "\r\n")).unwrap();
    let a = open(&cfg).unwrap();
    assert_eq!(a.server, "https://passbolt.test");
    assert_eq!(pm::list(&a).unwrap().len(), 2, "Schlüssel aus dem Systemspeicher passt");
    cfg.mfa = Mfa::Secret;
    assert!(matches!(open(&cfg), Err(PmError::NotConfigured(m)) if m.contains("TOTP-Geheimnis")));
    assert!(pm::store_totp_secret(&vault, "kein base32!").is_err());
    pm::store_totp_secret(&vault, "jbsw y3dp ehpk 3pxp").unwrap();
    assert_eq!(pm::totp_secret(&vault).unwrap().as_str(), "JBSWY3DPEHPK3PXP");
    pm::clear_passbolt_key(&vault);
    pm::clear_totp_secret(&vault);
    assert!(pm::passbolt_key(&vault).is_none());
}
