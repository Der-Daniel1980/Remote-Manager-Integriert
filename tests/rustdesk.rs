//! RustDesk: Geräteliste und Adressbücher gegen den Simulator tools/mock_rustdesk.py lesen, übernehmen und erneut abgleichen
//! (Bibliothek und Kommandozeile), dazu der Start des Clients mit einem Platzhalterprogramm, das seine Argumente aufschreibt.
//! Kein Test spricht einen echten Server an oder startet RustDesk. Die Tests mit Simulator brauchen Python; ohne wird
//! übersprungen – auf Entwicklungsrechnern mit RM_REQUIRE_SIM=1 ist das ein Fehler.

use rmcore::model::*;
use rmcore::rdserver::{self, Listing, Server};
use rmcore::rustdesk::{self, Action};
use rmcore::vault::Vault;
use serde_json::Value;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

const TOKEN: &str = "rapi_nur-ein-test";
const BAIT: &str = "Koeder-Kennwort";
const MASTER: &str = "RustDesk-Test-Master-1!";

struct Sim {
    child: Child,
    url: String,
}

impl Drop for Sim {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

impl Sim {
    fn start(port: u16) -> Option<Sim> {
        let script = concat!(env!("CARGO_MANIFEST_DIR"), "/tools/mock_rustdesk.py");
        for py in ["python", "python3"] {
            let Ok(mut child) = Command::new(py).args(["-I", script, &port.to_string()]).stdout(Stdio::null()).stderr(Stdio::null()).spawn() else { continue };
            for _ in 0..100 {
                if std::net::TcpStream::connect(("127.0.0.1", port)).is_ok() {
                    return Some(Sim { child, url: format!("http://127.0.0.1:{port}") });
                }
                std::thread::sleep(Duration::from_millis(50));
            }
            let _ = child.kill();
        }
        assert!(std::env::var_os("RM_REQUIRE_SIM").is_none(), "Simulator lässt sich nicht starten (Python?)");
        eprintln!("übersprungen (kein Python)");
        None
    }

    fn server(&self) -> Server {
        Server { url: self.url.clone(), token: TOKEN.into() }
    }

    fn mode(&self, m: &str) {
        let url = format!("{}/_mode", self.url);
        let mut r = rmcore::http::Request::new("POST", &url);
        r.body = Some(m.as_bytes());
        assert_eq!(rmcore::http::send(&r).expect("Simulator").status, 200);
    }

    /// Alle Aufrufe der API bisher: (Methode, Pfad)
    fn calls(&self) -> Vec<(String, String)> {
        let url = format!("{}/_state", self.url);
        let v = rmcore::http::send(&rmcore::http::Request::new("GET", &url)).unwrap().json().unwrap();
        v["calls"].as_array().unwrap().iter().map(|c| (c[0].as_str().unwrap().to_string(), c[1].as_str().unwrap().to_string())).collect()
    }
}

fn dev<'a>(l: &'a Listing, id: &str) -> &'a rdserver::Device {
    l.devices.iter().find(|d| d.id == id).unwrap_or_else(|| panic!("{id} fehlt"))
}

#[test]
fn reads_everything_and_only_reads() {
    let Some(sim) = Sim::start(18261) else { return };
    let l = rdserver::fetch(&sim.server()).unwrap();
    assert!(l.complete && l.warnings.is_empty(), "{:?}", l.warnings);
    // 7 brauchbare Geräte (eins mit unbrauchbarer ID fällt weg), 1 weiteres im eigenen Adressbuch, 5 Kunden
    assert_eq!(l.devices.len(), 13, "alle Seiten, trotz kleinerer Seiten als gewünscht");
    let d = dev(&l, "100200301");
    assert_eq!((d.name(), d.host_name.as_str(), d.user.as_str(), d.group.as_str(), d.guid.as_str()), ("Empfang", "PC-EMPFANG", "eva", "Zentrale", "dev-01"));
    assert_eq!((d.books.as_slice(), d.tags.as_slice()), (&["Eigenes Adressbuch".to_string()][..], &["wichtig".to_string()][..]));
    assert_eq!(dev(&l, "880001").books, ["Kunden"]);
    assert!(!format!("{l:?}").contains(BAIT), "Kennwörter aus Adressbüchern werden nicht gelesen");

    let calls = sim.calls();
    assert!(calls.iter().all(|(m, _)| m == "GET"), "nur lesende Aufrufe: {calls:?}");
    assert!(calls.iter().all(|(_, p)| !p.contains(TOKEN)), "das Token steht nie in der Adresse");
    let allowed = ["/api/devices?", "/api/ab/personal", "/api/ab/shared/profiles?", "/api/ab/peers?ab="];
    assert!(calls.iter().all(|(_, p)| allowed.iter().any(|a| p.starts_with(a))), "{calls:?}");
}

#[test]
fn problems_are_explained() {
    let Some(sim) = Sim::start(18262) else { return };
    let wrong = Server { url: sim.url.clone(), token: "rapi_falsch-geheim".into() };
    let e = rdserver::fetch(&wrong).unwrap_err();
    assert!(e.contains("lehnt das API-Token ab") && !e.contains("falsch-geheim"), "{e}");
    assert_eq!(sim.calls().len(), 1, "mit ungültigem Token nicht weiter anklopfen");

    for (mode, devices, warning) in [("ohne-buecher", 7, "Berechtigung"), ("alt", 7, "1.6.5"), ("ohne-geraete", 7, "Geräteliste")] {
        sim.mode(mode);
        let l = rdserver::fetch(&sim.server()).unwrap();
        assert_eq!(l.devices.len(), devices, "{mode}");
        assert!(!l.complete && l.warnings.iter().any(|w| w.contains(warning)), "{mode}: {:?}", l.warnings);
    }
    for (mode, text) in [("fehler200", "Interner Fehler"), ("html", "nicht von der API"), ("umleitung", "leitet auf eine andere")] {
        sim.mode(mode);
        let e = rdserver::fetch(&sim.server()).unwrap_err();
        assert!(e.contains(text), "{mode}: {e}");
        assert!(!e.contains(TOKEN), "{mode}: das Token steht in der Meldung");
    }
    let nobody = Server { url: "http://127.0.0.1:9".into(), token: TOKEN.into() };
    let e = rdserver::fetch(&nobody).unwrap_err();
    assert!(e.contains("RustDesk-Server") && !e.contains(TOKEN), "{e}");
}

#[test]
fn take_and_sync_keep_own_changes() {
    let Some(sim) = Sim::start(18263) else { return };
    let mut data = VaultData::default();
    let l = rdserver::fetch(&sim.server()).unwrap();
    assert_eq!(rdserver::take(&mut data, &l.devices, "RustDesk", true), 13);
    assert_eq!(rdserver::take(&mut data, &l.devices, "Anders", false), 0, "keine Doppelten");
    let at = |d: &VaultData, id: &str| d.connections.iter().find(|c| c.server.as_ref().is_some_and(|s| s.id == id)).cloned().unwrap_or_else(|| panic!("{id}"));
    assert_eq!(at(&data, "100200302").group, "RustDesk / Lager");
    assert_eq!(at(&data, "100200306").group, "RustDesk / Lager-Werkstatt", "„/“ im Gruppennamen ergibt keine weitere Ebene");
    assert_eq!(at(&data, "880001").group, "RustDesk / Kunden");
    let known = rdserver::Known::of(&data);
    assert!(l.devices.iter().all(|d| known.has(d) && rdserver::existing(&data, d).is_some()));

    // eigene Änderungen: Ordner und Name des Lager-PCs, Notiz am Empfang
    for c in data.connections.iter_mut() {
        match c.host.as_str() {
            "100200302" => (c.name, c.group) = ("Mein Lager-PC".into(), "Eigene".into()),
            "100200301" => c.notes = "meine Notiz".into(),
            _ => {}
        }
    }
    sim.mode("umbenannt");
    let l = rdserver::fetch(&sim.server()).unwrap();
    let r = rdserver::refresh(&mut data, &l);
    let lager = at(&data, "900800702");
    assert_eq!((lager.host.as_str(), lager.name.as_str(), lager.group.as_str()), ("900800702", "Mein Lager-PC", "Eigene"), "neue ID kommt an, Eigenes bleibt");
    assert_eq!(at(&data, "100200301").notes, "meine Notiz");
    assert_eq!(at(&data, "100200301").name, "Empfang", "der Name aus dem Adressbuch zählt vor dem Rechnernamen");
    assert_eq!(r.missing, ["KIOSK"], "fehlt auf dem Server, bleibt aber");
    assert_eq!((data.connections.len(), r.updated), (13, 1));
    assert_eq!(rdserver::take(&mut data, &l.devices, "", false), 0, "auch danach nichts doppelt");
    let again = rdserver::refresh(&mut data, &l);
    assert!(!again.changed && again.updated == 0, "ein zweiter Abgleich ändert nichts mehr");
}

fn cli(vault: &Path, args: &[&str]) -> (i32, Value) {
    let mut all = vec!["--vault".to_string(), vault.to_string_lossy().into_owned()];
    all.extend(args.iter().map(|s| s.to_string()));
    let (code, out) = rmcore::cli::run(&all, &mut std::io::empty());
    for secret in [TOKEN, BAIT, MASTER] {
        assert!(!out.contains(secret), "{args:?}: ein Geheimnis steht in der Ausgabe");
    }
    (code, serde_json::from_str(&out).unwrap())
}

#[test]
fn command_line() {
    let Some(sim) = Sim::start(18264) else { return };
    // SAFETY: nur dieser Test liest die Variable
    unsafe { std::env::set_var(rmcore::cli::PASSWORD_ENV, MASTER) };
    let dir = std::env::temp_dir().join(format!("rm-rustdesk-{}", new_id()));
    let path = dir.join("tresor.rmv");
    let mut v = Vault::create(&path, MASTER).unwrap();

    let (code, out) = cli(&path, &["list", "rustdesk"]);
    assert!(code == 1 && out["error"]["message"].as_str().unwrap().contains("nicht eingerichtet"), "{out}");
    v.data.rustdesk_server = sim.url.clone();
    v.data.rustdesk_token = TOKEN.into();
    v.data.settings_modified = now_utc();
    v.save().unwrap();

    let (code, out) = cli(&path, &["add", "connection", "--type", "rustdesk", "--name", "Kiosk", "--host", "100 200 305"]);
    let c = &out["connection"];
    assert_eq!((code, c["type"].as_str(), c["host"].as_str(), &c["port"], &c["fromServer"]), (0, Some("rustdesk"), Some("100200305"), &Value::Null, &Value::Bool(false)));
    let kiosk = c["id"].as_str().unwrap().to_string();
    assert_eq!(cli(&path, &["set", "connection", "Kiosk", "--port", "22"]).0, 2);
    assert_eq!(cli(&path, &["set", "connection", "Kiosk", "--host", "a.example?x"]).0, 2);

    let (_, out) = cli(&path, &["list", "rustdesk", "--search", "lager"]);
    assert_eq!((out["devices"].as_array().unwrap().len(), &out["complete"]), (3, &Value::Bool(true)));
    let (_, out) = cli(&path, &["list", "rustdesk", "--search", "100 200 305"]);
    assert_eq!(out["devices"][0]["connection"], kiosk.as_str(), "von Hand angelegt und trotzdem erkannt");

    let (code, out) = cli(&path, &["import", "rustdesk", "--id", "100 200 302", "--folder", "Büro"]);
    assert_eq!((code, out["connections"][0]["name"].as_str(), out["connections"][0]["folder"].as_str()), (0, Some("PC-LAGER-1"), Some("Büro")));
    assert_eq!(cli(&path, &["import", "rustdesk", "--id", "999999999"]).0, 4);
    let (_, out) = cli(&path, &["import", "rustdesk", "--all", "--folder", "RD", "--subfolders"]);
    assert_eq!((out["connections"].as_array().unwrap().len(), &out["skipped"]), (11, &Value::from(2)));
    let (_, out) = cli(&path, &["import", "rustdesk", "--all"]);
    assert!(out["connections"].as_array().unwrap().is_empty() && out.get("backup").is_none(), "nichts Neues: weder Sicherung noch Schreiben");

    sim.mode("umbenannt");
    let (code, out) = cli(&path, &["sync", "rustdesk"]);
    assert_eq!((code, &out["updated"]), (0, &Value::from(2)), "{out}");
    let (_, out) = cli(&path, &["sync", "rustdesk"]);
    assert!(out["updated"] == 0 && out.get("backup").is_none(), "{out}");
    let (_, out) = cli(&path, &["list", "connections"]);
    let list = out["connections"].as_array().unwrap();
    assert_eq!(list.len(), 13);
    assert!(list.iter().any(|c| c["name"] == "PC-LAGER-1" && c["host"] == "900800702" && c["folder"] == "Büro"));
    assert!(sim.calls().iter().all(|(m, _)| m == "GET"));
    let _ = std::fs::remove_dir_all(&dir);
}

// ---------------- Start des Clients ----------------

/// Platzhalter für RustDesk: schreibt seine Argumente in „aufruf.txt“ neben sich
fn placeholder(dir: &Path) -> PathBuf {
    std::fs::create_dir_all(dir).unwrap();
    if cfg!(windows) {
        let p = dir.join("RustDesk Platzhalter.cmd");
        std::fs::write(&p, "@echo off\r\n> \"%~dp0neu.txt\" echo %*\r\nmove /y \"%~dp0neu.txt\" \"%~dp0aufruf.txt\" >nul\r\n").unwrap();
        return p;
    }
    let p = dir.join("rustdesk platzhalter");
    std::fs::write(&p, "#!/bin/sh\nd=$(dirname \"$0\")\necho \"$*\" > \"$d/neu.txt\"\nmv \"$d/neu.txt\" \"$d/aufruf.txt\"\n").unwrap();
    #[cfg(unix)]
    std::fs::set_permissions(&p, std::os::unix::fs::PermissionsExt::from_mode(0o755)).unwrap();
    p
}

/// Startet ein anderer Test im selben Augenblick einen Prozess, hält der kurz die eben geschriebene Datei offen und Linux
/// meldet „Text file busy“ – dann noch einmal
fn start(exe: &Path, id: &str, action: Action) {
    for _ in 0..50 {
        match rustdesk::start_with(exe, id, action) {
            Err(e) if e.contains("os error 26") => std::thread::sleep(Duration::from_millis(40)),
            r => return r.unwrap(),
        }
    }
    panic!("Platzhalter bleibt belegt");
}

fn wait_for_call(dir: &Path) -> String {
    let file = dir.join("aufruf.txt");
    let end = Instant::now() + Duration::from_secs(20);
    while Instant::now() < end {
        if let Ok(s) = std::fs::read_to_string(&file) {
            let _ = std::fs::remove_file(&file);
            return s.replace('"', "").trim().to_string();
        }
        std::thread::sleep(Duration::from_millis(30));
    }
    panic!("der Platzhalter wurde nicht aufgerufen");
}

#[test]
fn client_gets_action_and_id_only() {
    let dir = std::env::temp_dir().join(format!("rm-rustdesk-client-{}", new_id()));
    let exe = placeholder(&dir);
    for (id, action, wanted) in [("123 456 789", Action::Control, "--connect 123456789"), ("123456789", Action::Files, "--file-transfer 123456789"), ("werkstatt-pc", Action::Terminal, "--terminal werkstatt-pc")] {
        start(&exe, id, action);
        assert_eq!(wait_for_call(&dir), wanted);
    }
    assert!(rustdesk::start_with(&exe, "1?password=x", Action::Control).is_err());
    assert!(rustdesk::start_with(&dir.join("fehlt"), "1", Action::Control).unwrap_err().contains("konnte nicht gestartet werden"));
    std::thread::sleep(Duration::from_millis(300));
    assert!(!dir.join("aufruf.txt").exists(), "mit unzulässiger ID darf nichts starten");
    let _ = std::fs::remove_dir_all(&dir);
}

/// Der ganze Weg wie im Fenster: eingestellter Pfad → Launcher → Platzhalter. Unter Windows lässt sich der lokale Ordner
/// nicht umlenken, dort bliebe eine Einstellung auf dem Rechner zurück – deshalb nur unter Linux.
#[cfg(unix)]
#[test]
fn launcher_uses_the_configured_client() {
    use rmcore::launch::{Job, Launcher, Msg};
    let dir = std::env::temp_dir().join(format!("rm-rustdesk-weg-{}", new_id()));
    let exe = placeholder(&dir);
    // SAFETY: kein anderer Test dieser Datei hängt vom lokalen Ordner ab
    unsafe { std::env::set_var("XDG_DATA_HOME", dir.join("lokal")) };
    let start = || {
        let (tx, rx) = std::sync::mpsc::channel();
        let mut c = Connection::new(RUSTDESK);
        (c.name, c.host) = ("Werkstatt".into(), "123456789".into());
        let data = VaultData::default();
        // eine Anmeldung darf auf keinem Weg beim Client landen
        let cred = Credential { user_name: "eva".into(), password: "Geheim-55".into(), ..Credential::new() };
        let opts = rmcore::options::Resolved::new(&data, &c);
        Launcher::new(tx, std::sync::Arc::new(|| {})).start(Job { conn: c, cred: Some(cred), opts, cleanup: data.credential_cleanup.clone(), launch_mode: data.rdp_launch_mode.clone(), action: Action::Files });
        rx.recv_timeout(Duration::from_secs(20)).expect("Rückmeldung")
    };
    rustdesk::set_configured_path("/gibt/es/nicht").unwrap();
    assert!(matches!(start(), Msg::Error(e) if e.contains("nicht gefunden") && e.contains("Einstellungen")));
    rustdesk::set_configured_path(&exe.to_string_lossy()).unwrap();
    assert_eq!(rustdesk::client().unwrap(), exe);
    // siehe `start`: erst weiter, wenn die Datei nicht mehr belegt ist
    std::thread::sleep(Duration::from_millis(500));
    assert!(matches!(start(), Msg::Status(s) if s.contains("Dateiübertragung")));
    assert_eq!(wait_for_call(&dir), "--file-transfer 123456789");
    rustdesk::set_configured_path("").unwrap();
    assert_eq!(rustdesk::configured_path(), "");
    let _ = std::fs::remove_dir_all(&dir);
}
