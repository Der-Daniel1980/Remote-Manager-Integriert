//! OneDrive-Abgleich zweier Rechner (docs/SYNC.md §6): erst der Ordner-Weg mit einer gemeinsamen Datei, dann die
//! Direkt-Anmeldung gegen den lokalen Simulator tools/mock_onedrive.py (dieser Teil läuft nur, wenn Python vorhanden ist).

use rmcore::http::{self, Request};
use rmcore::model::*;
use rmcore::onedrive::{self, Config, FolderTarget, GraphTarget, Mode};
use rmcore::remote::{PutResult, Remote};
use rmcore::sync::{self, Outcome};
use rmcore::vault::Vault;
use std::path::Path;
use std::process::{Child, Command, Stdio};
use std::sync::atomic::AtomicBool;
use std::time::Duration;

const CLIENT: &str = "11111111-2222-3333-4444-555555555555";

struct Server(Child);
impl Drop for Server {
    fn drop(&mut self) {
        let _ = self.0.kill();
    }
}

fn start_server(port: u16) -> Option<Server> {
    let script = concat!(env!("CARGO_MANIFEST_DIR"), "/tools/mock_onedrive.py");
    for py in ["python", "python3"] {
        if let Ok(child) = Command::new(py).args(["-I", script, &port.to_string()]).stdout(Stdio::null()).stderr(Stdio::null()).spawn() {
            let mut s = Server(child);
            for _ in 0..50 {
                if !matches!(s.0.try_wait(), Ok(None)) {
                    break; // schon beendet: unter Windows ist „python“ oft nur ein Platzhalter
                }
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

/// Ergebnis wie die Oberfläche übernehmen
fn apply(v: &mut Vault, etag: &mut String, o: Outcome) {
    match o {
        Outcome::Done { data, key, etag: new, .. } => {
            if let Some(k) = key {
                v.adopt_key(&k);
            }
            if let Some(d) = data {
                v.data = rmcore::merge::merge(&v.data, &d);
            }
            v.save().unwrap();
            *etag = new;
        }
        Outcome::NeedPassword => panic!("unerwartet: Passwort nötig"),
        Outcome::Error(e) => panic!("Abgleich fehlgeschlagen: {e}"),
    }
}

fn add(v: &mut Vault, name: &str) -> String {
    let mut c = Connection::new(SSH);
    c.name = name.into();
    c.host = "h".into();
    let id = c.id.clone();
    v.data.connections.push(c);
    v.save().unwrap();
    id
}

fn names(v: &Vault) -> Vec<String> {
    let mut n: Vec<String> = v.data.connections.iter().map(|c| c.name.clone()).collect();
    n.sort();
    n
}

fn has(v: &Vault, name: &str) -> bool {
    v.data.connections.iter().any(|c| c.name == name)
}

/// Steuerbefehl an den Simulator
fn sim(server: &str, path: &str, body: &[u8]) {
    let url = format!("{server}{path}");
    let mut r = Request::new("POST", &url);
    r.body = Some(body);
    assert_eq!(http::send(&r).expect("Simulator").status, 204);
}

/// Spielt den Browser: Anmeldeseite aufrufen und der Umleitung zum lokalen Port folgen. Liefert den Status der letzten Seite.
fn browse(url: &str) -> u16 {
    let first = http::send(&Request::new("GET", url)).expect("Anmeldeseite");
    assert_eq!(first.status, 302, "Anmeldeseite leitet um");
    let to = first.header("Location").expect("Location").to_string();
    http::send(&Request::new("GET", &to)).expect("Umleitung zum Programm").status
}

/// Gemeinsamer Ablauf für beide Wege: A legt an, B ist ein neuer Rechner, beide ändern, löschen, Passwort wechseln
fn two_machines(dir: &Path, tag: &str, remote: &dyn Remote) -> (Vault, Vault, String, String) {
    let (pa, pb) = (dir.join(format!("{tag}-a")).join("vault.rmv"), dir.join(format!("{tag}-b")).join("vault.rmv"));
    let mut a = Vault::create(&pa, "Gemeinsam-12345").unwrap();
    let (mut ea, mut eb) = (String::new(), String::new());
    add(&mut a, "von A");

    // A lädt zuerst hoch (Ordner wird angelegt)
    let o = sync::run_with(&a, remote, &ea, None);
    assert!(matches!(o, Outcome::Done { uploaded: true, .. }), "{tag}: A legt die Datei an");
    apply(&mut a, &mut ea, o);
    assert!(!ea.is_empty(), "{tag}: ETag nach dem Hochladen");

    // B = neuer Rechner: Datei laden und entsperren
    let (bytes, _) = remote.get().unwrap().expect("Datei vorhanden");
    Vault::install_file(&pb, &String::from_utf8(bytes).unwrap()).unwrap();
    let mut b = Vault::unlock(&pb, "Gemeinsam-12345").unwrap();
    let o = sync::run_with(&b, remote, &eb, None);
    assert!(matches!(o, Outcome::Done { uploaded: false, .. }), "{tag}: ohne Änderung kein Hochladen");
    apply(&mut b, &mut eb, o);

    // Beide ändern gleichzeitig → beide Änderungen landen überall
    add(&mut a, "nur A");
    let id_b = add(&mut b, "nur B");
    for _ in 0..2 {
        let o = sync::run_with(&a, remote, &ea, None);
        apply(&mut a, &mut ea, o);
        let o = sync::run_with(&b, remote, &eb, None);
        apply(&mut b, &mut eb, o);
    }
    assert_eq!(names(&a), vec!["nur A", "nur B", "von A"], "{tag}");
    assert_eq!(names(&b), names(&a), "{tag}");
    let o = sync::run_with(&a, remote, &ea, None);
    assert!(matches!(o, Outcome::Done { data: None, uploaded: false, .. }), "{tag}: eingeschwungen – nichts mehr zu tun");

    // Löschen auf A wandert zu B
    a.data.delete_connections(&[id_b]);
    a.save().unwrap();
    let o = sync::run_with(&a, remote, &ea, None);
    apply(&mut a, &mut ea, o);
    let o = sync::run_with(&b, remote, &eb, None);
    apply(&mut b, &mut eb, o);
    assert_eq!(names(&b), vec!["nur A", "von A"], "{tag}: Löschen kommt bei B an");

    // Veralteter ETag bzw. „darf noch nicht existieren“ → Konflikt, nichts wird überschrieben
    assert!(matches!(remote.put(b"x", Some("\"veraltet\"")).unwrap(), PutResult::Conflict), "{tag}");
    assert!(matches!(remote.put(b"x", None).unwrap(), PutResult::Conflict), "{tag}");

    // Passwortwechsel auf B: B lädt hoch, A braucht das neue Passwort und übernimmt den Schlüssel
    b.change_password("Neues-Passwort-678").unwrap();
    let o = sync::run_with(&b, remote, &eb, None);
    assert!(matches!(o, Outcome::Done { uploaded: true, .. }), "{tag}: B lädt mit neuem Passwort hoch");
    apply(&mut b, &mut eb, o);
    assert!(matches!(sync::run_with(&a, remote, &ea, None), Outcome::NeedPassword), "{tag}");
    assert!(matches!(sync::run_with(&a, remote, &ea, Some("falsch-falsch")), Outcome::NeedPassword), "{tag}");
    let o = sync::run_with(&a, remote, &ea, Some("Neues-Passwort-678"));
    apply(&mut a, &mut ea, o);
    assert!(Vault::unlock(&pa, "Neues-Passwort-678").is_ok(), "{tag}: A nutzt jetzt das neue Passwort");
    (a, b, ea, eb)
}

#[test]
fn onedrive_two_machines() {
    // SAFETY: einziger Test in dieser Datei, also kein anderer Thread, der gleichzeitig die Umgebung liest
    unsafe { std::env::set_var("NO_PROXY", "127.0.0.1,localhost") };
    sync::VERIFY_DELAY_MS.store(0, std::sync::atomic::Ordering::Relaxed);
    let dir = std::env::temp_dir().join(format!("rm-onedrive-{}", new_id()));
    std::fs::create_dir_all(&dir).unwrap();

    // ---------- Ordner-Weg (§6.2) ----------
    let file = dir.join("OneDrive").join("RemoteManagerIntegriert").join("vault-integriert.rmv");
    std::fs::create_dir_all(dir.join("OneDrive")).unwrap();
    let folder = FolderTarget { file: file.clone(), synced: false };
    let (a, _b, ea, _) = two_machines(&dir, "ordner", &folder);
    assert!(file.exists() && !dir.join("OneDrive").join("RemoteManagerIntegriert").join("vault-integriert.rmv.tmp").exists());
    assert_eq!(ea, onedrive::content_tag(&std::fs::read(&file).unwrap()), "ETag = SHA-256 des Inhalts");
    // Datei wird von außen ersetzt (OneDrive-Client hat einen fremden Stand geholt): nichts Fremdes wird übernommen
    std::fs::write(&file, b"kein Tresor").unwrap();
    assert!(matches!(sync::run_with(&a, &folder, &ea, None), Outcome::Error(e) if e.contains("im OneDrive-Ordner ist kein gültiger Tresor")));
    assert_eq!(std::fs::read(&file).unwrap(), b"kein Tresor", "die fremde Datei wird nicht überschrieben");

    // ---------- Direkt-Anmeldung (§6.3) ----------
    let port = 18711;
    let Some(_server) = start_server(port) else {
        eprintln!("Direkt-Anmeldung übersprungen: Python/Simulator nicht verfügbar");
        let _ = std::fs::remove_dir_all(dir);
        return;
    };
    let server = format!("http://127.0.0.1:{port}");
    // SAFETY: siehe oben
    unsafe {
        std::env::set_var("RM_ONEDRIVE_LOGIN", &server);
        std::env::set_var("RM_ONEDRIVE_GRAPH", format!("{server}/v1.0"));
    }

    // Abgelehnte Anmeldung: Meldung von Microsoft ohne die technischen Folgezeilen
    let login = onedrive::login_begin(CLIENT, "firma.example").unwrap();
    let url = format!("{}&deny=1", login.url);
    let browser = std::thread::spawn(move || browse(&url));
    let err = login.wait(&AtomicBool::new(false)).err().expect("abgelehnt");
    assert!(err.contains("abgelehnt") && err.contains("AADSTS65004") && !err.contains("Trace ID"), "{err}");
    assert_eq!(browser.join().unwrap(), 200);

    // Abbrechen beendet das Warten
    let login = onedrive::login_begin(CLIENT, "").unwrap();
    assert!(login.url.contains("/common/oauth2/v2.0/authorize?") && login.url.contains("code_challenge_method=S256"));
    assert_eq!(login.wait(&AtomicBool::new(true)).err().as_deref(), Some("abgebrochen"));

    // Anmeldung. Fremde Anfragen an den lokalen Port (falscher state, favicon) beenden sie nicht.
    let login = onedrive::login_begin(CLIENT, "firma.example").unwrap();
    let url = login.url.clone();
    let local = url.split("redirect_uri=").nth(1).and_then(|s| s.split('&').next()).unwrap().replace("%3A", ":").replace("%2F", "/");
    assert!(local.starts_with("http://localhost:"), "{local}");
    let browser = std::thread::spawn(move || {
        let foreign = http::send(&Request::new("GET", &format!("{local}/?code=fremd&state=falsch"))).expect("lokaler Port").status;
        let icon = http::send(&Request::new("GET", &format!("{local}/favicon.ico"))).expect("lokaler Port").status;
        (foreign, icon, browse(&url))
    });
    let tokens = login.wait(&AtomicBool::new(false)).expect("Anmeldung");
    assert_eq!(browser.join().unwrap(), (404, 404, 200));
    assert_eq!(onedrive::account_name(&tokens.access).as_deref(), Some("Test Benutzer"));

    let cfg = Config { mode: Mode::Graph, client_id: CLIENT.into(), tenant: "firma.example".into(), remote_path: "RemoteManagerIntegriert/Test Tresor.rmv".into(), ..Default::default() };
    // Refresh-Token im Systemspeicher: jede Erneuerung liefert ein neues, das sofort gespeichert sein muss
    let token_vault = dir.join("graph-a").join("vault.rmv");
    let stored = onedrive::store_token(&token_vault, &tokens.refresh).is_ok();
    let graph: Box<dyn Remote> = if stored {
        let t = cfg.target(&token_vault).expect("Zugriffstoken über das Refresh-Token");
        assert_ne!(onedrive::load_token(&token_vault).unwrap(), tokens.refresh, "neues Refresh-Token gespeichert");
        assert!(cfg.target(&token_vault).is_ok(), "auch das erneuerte Refresh-Token gilt");
        t
    } else {
        eprintln!("Systemspeicher nicht verfügbar – Token-Erneuerung nicht geprüft");
        Box::new(GraphTarget::new(&cfg, tokens.access.clone()))
    };
    let (mut a, mut b, mut ea, mut eb) = two_machines(&dir, "graph", graph.as_ref());
    let state = String::from_utf8(http::send(&Request::new("GET", &format!("{server}/_state"))).unwrap().body).unwrap();
    assert!(state.contains("RemoteManagerIntegriert/Test Tresor.rmv") && state.contains("\"RemoteManagerIntegriert\""), "{state}");

    // Eigenschaften ohne Download-Adresse: Abruf über :/content
    sim(&server, "/_nourl", b"1");
    add(&mut b, "ohne Download-Adresse");
    let o = sync::run_with(&b, graph.as_ref(), &eb, None);
    apply(&mut b, &mut eb, o);
    let o = sync::run_with(&a, graph.as_ref(), &ea, None);
    assert!(matches!(&o, Outcome::Done { data: Some(_), uploaded: false, .. }));
    apply(&mut a, &mut ea, o);
    assert!(has(&a, "ohne Download-Adresse"));
    sim(&server, "/_nourl", b"0");

    // eTag bleibt beim Überschreiben gleich und ein anderer Rechner schreibt direkt nach As Hochladen:
    // das Nachsehen erkennt es, A führt neu zusammen und lädt erneut hoch
    sim(&server, "/_sticky", b"1");
    add(&mut b, "B-überschreibt");
    let b_file = std::fs::read(dir.join("graph-b").join("vault.rmv")).unwrap();
    sim(&server, "/_inject?path=RemoteManagerIntegriert/Test%20Tresor.rmv", &b_file);
    add(&mut a, "A-überschrieben");
    let o = sync::run_with(&a, graph.as_ref(), &ea, None);
    assert!(matches!(&o, Outcome::Done { data: Some(_), uploaded: true, .. }), "A führt nach dem Überschreiben neu zusammen");
    apply(&mut a, &mut ea, o);
    assert!(has(&a, "A-überschrieben") && has(&a, "B-überschreibt"));
    let o = sync::run_with(&b, graph.as_ref(), &eb, None);
    assert!(matches!(&o, Outcome::Done { uploaded: false, .. }), "B übernimmt nur");
    apply(&mut b, &mut eb, o);
    assert_eq!(names(&a), names(&b));
    sim(&server, "/_sticky", b"0");

    // Ungültiges Zugriffstoken und widerrufene Anmeldung → verständliche Meldung
    let bad = GraphTarget::new(&cfg, "falsch".into());
    assert!(bad.get().err().unwrap().contains("Anmeldung"));
    if stored {
        sim(&server, "/_revoke", b"");
        let e = cfg.target(&token_vault).err().expect("widerrufen");
        assert!(e.contains("erneut ausführen"), "{e}");
        Config::remove(&token_vault);
        assert!(onedrive::load_token(&token_vault).is_none());
    }
    let _ = std::fs::remove_dir_all(dir);
}
