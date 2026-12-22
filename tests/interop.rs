//! Kreuztest mit der C#-Version: Tresordatei hin und zurück und Abgleich „Rust-Rechner“ ↔ „C#-Rechner“ über den
//! Nextcloud-Simulator. Läuft nur mit RM_CSHARP_TOOL=<…\RemoteManager\bin\tests\SyncTool.exe> (siehe tests\SyncTool.cs).
//! Nur Windows: die C#-Version und ihre DPAPI-Dateien gibt es unter Linux nicht.
#![cfg(windows)]

use rmcore::model::*;
use rmcore::nextcloud::{self, Config};
use rmcore::sync::{self, Outcome};
use rmcore::vault::Vault;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::time::Duration;

struct Server(Child);
impl Drop for Server {
    fn drop(&mut self) {
        let _ = self.0.kill();
    }
}

struct Cs {
    tool: String,
    cfg: PathBuf,
    vault: PathBuf,
}

impl Cs {
    /// Befehl des C#-Rechners ausführen; Ausgabe zurück (Exit-Code muss passen)
    fn run(&self, pw: &str, args: &[&str], ok: bool) -> String {
        let out = Command::new(&self.tool).arg(&self.cfg).arg(&self.vault).arg(pw).args(args).output().expect("SyncTool starten");
        let text = String::from_utf8_lossy(&out.stdout).to_string();
        println!("C# {args:?}:\n{text}");
        assert_eq!(out.status.success(), ok, "C# {args:?} → {text}");
        text
    }
}

fn line<'a>(out: &'a str, key: &str) -> &'a str {
    out.lines().find_map(|l| l.strip_prefix(key).map(str::trim)).unwrap_or_else(|| panic!("{key} fehlt in {out}"))
}

fn names(v: &Vault) -> String {
    let mut n: Vec<String> = v.data.connections.iter().map(|c| c.name.clone()).collect();
    n.sort();
    n.join(",")
}

fn apply(v: &mut Vault, cfg: &mut Config, o: Outcome) -> bool {
    match o {
        Outcome::Done { data, key, etag, uploaded } => {
            if let Some(k) = key {
                v.adopt_key(&k);
            }
            if let Some(d) = data {
                v.data = rmcore::merge::merge(&v.data, &d);
            }
            v.save().unwrap();
            cfg.etag = etag;
            cfg.pending = false;
            uploaded
        }
        Outcome::NeedPassword => panic!("unerwartet: Passwort nötig"),
        Outcome::Error(e) => panic!("Abgleich fehlgeschlagen: {e}"),
    }
}

fn add(v: &mut Vault, cfg: &mut Config, name: &str, group: &str) {
    let mut c = Connection::new(SSH);
    c.name = name.into();
    c.host = "h".into();
    c.group = group.into();
    c.touch();
    v.data.connections.push(c);
    v.save().unwrap();
    cfg.pending = true;
}

fn start_server(port: u16) -> Option<Server> {
    let script = concat!(env!("CARGO_MANIFEST_DIR"), "/tools/mock_nextcloud.py");
    for py in ["python", "python3"] {
        if let Ok(child) = Command::new(py).args(["-I", script, &port.to_string(), "--auto-grant"]).stdout(Stdio::null()).stderr(Stdio::null()).spawn() {
            let s = Server(child);
            for _ in 0..50 {
                if std::net::TcpStream::connect(("127.0.0.1", port)).is_ok() {
                    return Some(s);
                }
                std::thread::sleep(Duration::from_millis(100));
            }
            return None;
        }
    }
    None
}

fn file_roundtrip(tool: &str, dir: &Path) {
    const PW: &str = "Interop-Passwort-1";
    let cs = Cs { tool: tool.into(), cfg: dir.join("cfg-file"), vault: dir.join("file").join("vault.rmv") };
    std::fs::create_dir_all(dir.join("file")).unwrap();

    // C# legt an → Rust liest alle neuen Felder
    cs.run(PW, &["make"], true);
    let mut v = Vault::unlock(&cs.vault, PW).expect("C#-Tresor öffnen");
    let dc = v.data.connections.iter().find(|c| c.name == "CS-DC").expect("CS-DC");
    assert!(dc.group.ends_with(" / Domaincontroller"), "{}", dc.group);
    assert_eq!(dc.notes, "äöü & <x>\nZeile 2");
    assert!(ts(&dc.modified) > i64::MIN, "Connection.Modified gelesen: {:?}", dc.modified);
    assert!(v.data.credentials.iter().all(|c| ts(&c.modified) > i64::MIN), "Credential.Modified gelesen");
    assert!(v.data.credentials.iter().any(|c| c.private_key.starts_with("-----BEGIN OPENSSH PRIVATE KEY-----\n")));
    assert!(ts(&v.data.settings_modified) > i64::MIN, "SettingsModified gelesen");
    assert!(v.data.folders.iter().any(|f| f.ends_with(" / Fileserver")));
    assert!(!v.data.folders.contains(&"Leer".to_string()));
    let ids: Vec<&str> = v.data.deleted.iter().map(|t| t.id.as_str()).collect();
    for id in ["folder:Leer", "folder+:Leer", "geloeschte-id"] {
        assert!(ids.contains(&id), "Löschmarke {id} fehlt: {ids:?}");
    }

    // Rust ergänzt → C# liest
    let mut c = Connection::new(SSH);
    c.name = "Rust-Kompat".into();
    c.host = "rust.example".into();
    c.group = "Kompatibilität / Unter".into();
    c.notes = "Rust äöü & <y>".into();
    c.touch();
    let rust_modified = c.modified.clone();
    v.data.connections.push(c);
    v.data.add_folder("Rust-Ordner");
    v.save().unwrap();
    let out = cs.run(PW, &["check"], true);
    assert_eq!(line(&out, "NAMES"), "CS-DC,Rust-Kompat");
    assert!(line(&out, "FOLDERS").split('|').any(|f| f == "Rust-Ordner"));
    assert!(line(&out, "ALLFOLDERS").split('|').any(|f| f == "Kompatibilität / Unter"));
    let tombs: Vec<&str> = line(&out, "TOMBS").split('|').collect();
    for id in ["folder:Leer", "folder+:Rust-Ordner", "geloeschte-id"] {
        assert!(tombs.contains(&id), "C# kennt Löschmarke {id} nicht: {tombs:?}");
    }
    assert_eq!(line(&out, "RUST"), "Kompatibilität / Unter|Rust äöü & <y>|set");
    assert_eq!(line(&out, "SETTINGS"), "set");
    assert_eq!(line(&out, "KEY"), "True");

    // C# hat zurückgeschrieben → Rust liest wieder, Zeitstempel unverändert
    let v = Vault::unlock(&cs.vault, PW).unwrap();
    assert_eq!(names(&v), "CS-DC,CS-zurueck,Rust-Kompat");
    let rk = v.data.connections.iter().find(|c| c.name == "Rust-Kompat").unwrap();
    assert_eq!(ts(&rk.modified), ts(&rust_modified), "Modified übersteht C#: {} vs {}", rk.modified, rust_modified);
    assert!(v.data.folders.contains(&"Rust-Ordner".to_string()));
    assert!(v.data.deleted.iter().any(|t| t.id == "folder+:Rust-Ordner"));
}

/// `real`: Adresse einer echten Nextcloud (Anmeldung im Browser, Testdatei unter RemoteManager-Test/…); sonst Simulator
fn sync_interop(tool: &str, dir: &Path, real: Option<&str>) {
    const PW: &str = "Interop-Sync-1";
    let port = 18801;
    let mut _sim = None;
    let (server, remote) = match real {
        Some(url) => {
            let server = nextcloud::check_server(url).unwrap();
            // Login Flow auch mit der Rust-Seite anstoßen (nur Start: Antwort und Adressen prüfen, verfällt ungenutzt)
            nextcloud::login_start(&server).expect("Rust: Login Flow v2 starten");
            (server, format!("RemoteManager-Test/lauf-{}/vault.rmv", &new_id()[..8]))
        }
        None => {
            let Some(s) = start_server(port) else {
                eprintln!("übersprungen: Python/Simulator nicht verfügbar");
                return;
            };
            _sim = Some(s);
            (nextcloud::check_server(&format!("http://127.0.0.1:{port}")).unwrap(), "RemoteManager/Interop/vault.rmv".to_string())
        }
    };
    let remote = remote.as_str();

    // Anmeldung über den C#-Rechner B (Login Flow v2); A nimmt dasselbe App-Passwort aus Bs DPAPI-Datei
    // (prüft nebenbei, dass Rust die DPAPI-Daten der C#-Version lesen kann) – es erscheint nirgends im Klartext
    std::fs::create_dir_all(dir.join("a")).unwrap();
    std::fs::create_dir_all(dir.join("b")).unwrap();
    let cs = Cs { tool: tool.into(), cfg: dir.join("cfg-sync"), vault: dir.join("b").join("vault.rmv") };
    // RM_NC_LOGIN_FROM=<konfigordner>|<tresor>: vorhandene Test-Anmeldung eines früheren Laufs übernehmen (kein Browser nötig)
    let out = match std::env::var("RM_NC_LOGIN_FROM").ok().filter(|_| real.is_some()) {
        Some(from) => {
            let (cfg_dir, vault) = from.split_once('|').expect("RM_NC_LOGIN_FROM=<ordner>|<tresor>");
            cs.run(PW, &["adopt-login", cfg_dir, vault, remote], true)
        }
        None => cs.run(PW, &["login", &server, remote, if real.is_some() { "--browser" } else { "" }], true),
    };
    let login = line(&out, "LOGIN");
    let granted = login.split(' ').find_map(|p| p.strip_prefix("server=")).unwrap().to_string();
    let user = login.split_once(" user=").unwrap().1.to_string();
    let (id, full) = rmcore::vault::path_id(&cs.vault);
    let enc = std::fs::read(cs.cfg.join(format!("nextcloud-{id}.bin"))).expect("DPAPI-Datei der C#-Version");
    let app = String::from_utf8(rmcore::platform::unprotect(&enc, &format!("Nextcloud|{full}")).expect("DPAPI aus C# lesen")).unwrap();

    // Rust-Rechner A legt an und lädt hoch
    let mut a = Vault::create(&dir.join("a").join("vault.rmv"), PW).unwrap();
    let mut ca = Config { server: granted, user, remote_path: remote.into(), ..Default::default() };
    add(&mut a, &mut ca, "Rust-1", "Firma Muster / DC");
    add(&mut a, &mut ca, "Rust-weg", "");
    let o = sync::run(&a, &ca, &app, None);
    assert!(apply(&mut a, &mut ca, o), "A: Erst-Upload");

    // C#-Rechner B lädt die Datei, ändert und lädt hoch
    let out = cs.run(PW, &["download"], true);
    assert!(out.contains("OK download Rust-1,Rust-weg"));
    cs.run(PW, &["add", "CS-1", "Firma Muster / Fileserver"], true);
    cs.run(PW, &["delete", "Rust-weg"], true);
    cs.run(PW, &["folder", "Kunde B"], true);
    let out = cs.run(PW, &["sync"], true);
    assert!(out.contains("action=hochgeladen"), "B lädt hoch");

    // A ändert gleichzeitig → Zusammenführen in Rust
    add(&mut a, &mut ca, "Rust-2", "");
    let o = sync::run(&a, &ca, &app, None);
    assert!(apply(&mut a, &mut ca, o), "A: zusammengeführt und hochgeladen");
    assert_eq!(names(&a), "CS-1,Rust-1,Rust-2", "Löschung aus C# kommt an");
    assert!(a.data.all_folders().contains(&"Kunde B".to_string()));
    assert!(a.data.all_folders().contains(&"Firma Muster / Fileserver".to_string()));

    // B übernimmt ohne erneuten Upload; danach ist A unverändert
    let out = cs.run(PW, &["sync"], true);
    assert!(out.contains("action=übernommen") && line(&out, "NAMES") == "CS-1,Rust-1,Rust-2", "B übernimmt Rusts Stand");
    let o = sync::run(&a, &ca, &app, None);
    assert!(matches!(o, Outcome::Done { data: None, uploaded: false, .. }), "kein Ping-Pong");
    apply(&mut a, &mut ca, o);

    // Ordner in C# gelöscht → in Rust weg; in Rust neu angelegt → in C# wieder da
    cs.run(PW, &["rmfolder", "Kunde B"], true);
    cs.run(PW, &["sync"], true);
    let o = sync::run(&a, &ca, &app, None);
    apply(&mut a, &mut ca, o);
    assert!(!a.data.all_folders().contains(&"Kunde B".to_string()), "Löschung des Ordners kommt an");
    std::thread::sleep(Duration::from_millis(5));
    a.data.add_folder("Kunde B");
    a.save().unwrap();
    ca.pending = true;
    let o = sync::run(&a, &ca, &app, None);
    apply(&mut a, &mut ca, o);
    let out = cs.run(PW, &["sync"], true);
    assert!(out.contains("ok=True"));
    let out = cs.run(PW, &["list"], true);
    assert!(line(&out, "ALLFOLDERS").split('|').any(|f| f == "Kunde B"), "neu angelegter Ordner bleibt");

    // Passwortwechsel in Rust → C# fragt einmal nach und übernimmt
    a.change_password("Interop-Neu-22").unwrap();
    ca.pending = true;
    let o = sync::run(&a, &ca, &app, None);
    assert!(apply(&mut a, &mut ca, o));
    let out = cs.run(PW, &["sync"], false);
    assert!(out.contains("prompts=1"), "ohne Passwort: Abbruch nach Nachfrage");
    let out = cs.run(PW, &["sync", "Interop-Neu-22"], true);
    assert!(out.contains("ok=True") && out.contains("prompts=1"));
    cs.run("Interop-Neu-22", &["list"], true);

    // Passwortwechsel in C# → Rust braucht das neue Passwort
    cs.run("Interop-Neu-22", &["passwd", "Interop-CSharp-33"], true);
    cs.run("Interop-CSharp-33", &["add", "CS-nach-Wechsel"], true);
    let out = cs.run("Interop-CSharp-33", &["sync"], true);
    assert!(out.contains("action=hochgeladen"));
    assert!(matches!(sync::run(&a, &ca, &app, None), Outcome::NeedPassword));
    let o = sync::run(&a, &ca, &app, Some("Interop-CSharp-33"));
    apply(&mut a, &mut ca, o);
    assert!(names(&a).contains("CS-nach-Wechsel"));
    assert!(Vault::unlock(&dir.join("a").join("vault.rmv"), "Interop-CSharp-33").is_ok(), "A nutzt das in C# gesetzte Passwort");
}

#[test]
fn csharp_interop() {
    let Ok(tool) = std::env::var("RM_CSHARP_TOOL") else {
        eprintln!("übersprungen (RM_CSHARP_TOOL nicht gesetzt)");
        return;
    };
    // SAFETY: nur in diesem Testprozess; der Simulator läuft lokal ohne Proxy
    unsafe { std::env::set_var("NO_PROXY", "127.0.0.1,localhost") };
    let dir = std::env::temp_dir().join(format!("rm-interop-{}", new_id()));
    std::fs::create_dir_all(&dir).unwrap();
    let real = std::env::var("RM_NC_REAL").ok();
    if real.is_none() {
        sync::VERIFY_DELAY_MS.store(0, std::sync::atomic::Ordering::Relaxed);
    }
    if real.is_none() {
        file_roundtrip(&tool, &dir);
        onedrive_folder_interop(&tool, &dir);
    }
    sync_interop(&tool, &dir, real.as_deref());
    let _ = std::fs::remove_dir_all(&dir);
}

/// OneDrive-Ordner-Weg (docs/SYNC.md §6.2): „Rust-Rechner“ und „C#-Rechner“ gleichen über dieselbe Datei in einem
/// (hier nur gedachten) OneDrive-Ordner ab – ohne Netz.
fn onedrive_folder_interop(tool: &str, dir: &Path) {
    use rmcore::onedrive::FolderTarget;
    const PW: &str = "Interop-OneDrive-1";
    let base = dir.join("onedrive");
    let file = base.join("OneDrive").join("RemoteManager").join("vault.rmv");
    std::fs::create_dir_all(base.join("OneDrive")).unwrap();
    let target = FolderTarget { file: file.clone(), synced: false };
    let f = file.to_string_lossy().to_string();
    let sync_rust = |v: &mut Vault, etag: &mut String| -> (bool, bool) {
        match sync::run_with(v, &target, etag, None) {
            Outcome::Done { data, key, etag: new, uploaded } => {
                assert!(key.is_none());
                let news = data.is_some();
                if let Some(d) = data {
                    v.data = rmcore::merge::merge(&v.data, &d);
                }
                v.save().unwrap();
                *etag = new;
                (news, uploaded)
            }
            Outcome::NeedPassword => panic!("unerwartet: Passwort nötig"),
            Outcome::Error(e) => panic!("Abgleich fehlgeschlagen: {e}"),
        }
    };
    let add = |v: &mut Vault, name: &str| {
        let mut c = Connection::new(RDP);
        c.name = name.into();
        c.host = "h".into();
        c.touch();
        v.data.connections.push(c);
        v.save().unwrap();
    };

    // Rust legt den Tresor an und die Datei im Ordner
    let mut rust = Vault::create(&base.join("rust").join("vault.rmv"), PW).unwrap();
    let mut etag = String::new();
    add(&mut rust, "von Rust");
    assert_eq!(sync_rust(&mut rust, &mut etag), (false, true), "Rust legt die Datei an");
    assert_eq!(etag, rmcore::onedrive::content_tag(&std::fs::read(&file).unwrap()));

    // C# = neuer Rechner: Datei übernehmen, etwas anlegen, abgleichen
    let cs = Cs { tool: tool.to_string(), cfg: base.join("cs-cfg"), vault: base.join("cs").join("vault.rmv") };
    std::fs::create_dir_all(&cs.cfg).unwrap();
    std::fs::create_dir_all(base.join("cs")).unwrap();
    cs.run(PW, &["oddownload", &f], true);
    cs.run(PW, &["add", "von CSharp", "Firma / Server"], true);
    let out = cs.run(PW, &["odsync", &f], true);
    assert_eq!(line(&out, "NAMES"), "von CSharp,von Rust");

    // Rust übernimmt die Verbindung der C#-Seite – und lädt danach nicht erneut hoch, obwohl C# Zeitstempel anders schreibt
    assert_eq!(sync_rust(&mut rust, &mut etag), (true, false), "Rust übernimmt nur");
    assert_eq!(names(&rust), "von CSharp,von Rust");
    assert_eq!(sync_rust(&mut rust, &mut etag), (false, false), "kein Ping-Pong");

    // Rust ändert und löscht; C# übernimmt beides und hat danach nichts hochzuladen
    add(&mut rust, "zweite von Rust");
    let gone = rust.data.connections.iter().find(|c| c.name == "von Rust").unwrap().id.clone();
    rust.data.delete_connections(&[gone]);
    rust.save().unwrap();
    assert_eq!(sync_rust(&mut rust, &mut etag), (false, true));
    let out = cs.run(PW, &["odsync", &f], true);
    assert_eq!(line(&out, "NAMES"), "von CSharp,zweite von Rust");
    assert_eq!(sync_rust(&mut rust, &mut etag), (false, false), "nach dem Abgleich der C#-Seite ist nichts mehr zu tun");
}
