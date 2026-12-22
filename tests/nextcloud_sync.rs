//! Abgleich zweier Rechner (Tresor-Kopien A und B) über den lokalen Nextcloud-Simulator tools/mock_nextcloud.py.
//! Läuft nur, wenn Python vorhanden ist (sonst übersprungen).

use rmcore::model::*;
use rmcore::nextcloud::{self, Config};
use rmcore::sync::{self, Outcome};
use rmcore::vault::Vault;
use std::process::{Child, Command, Stdio};
use std::time::Duration;

struct Server(Child);
impl Drop for Server {
    fn drop(&mut self) {
        let _ = self.0.kill();
    }
}

fn start_server(port: u16) -> Option<Server> {
    let script = concat!(env!("CARGO_MANIFEST_DIR"), "/tools/mock_nextcloud.py");
    for py in ["python", "python3"] {
        if let Ok(child) = Command::new(py).args(["-I", script, &port.to_string(), "--auto-grant"]).stdout(Stdio::null()).stderr(Stdio::null()).spawn() {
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
fn apply(v: &mut Vault, cfg: &mut Config, o: Outcome) {
    match o {
        Outcome::Done { data, key, etag, .. } => {
            if let Some(k) = key {
                v.adopt_key(&k);
            }
            if let Some(d) = data {
                v.data = rmcore::merge::merge(&v.data, &d);
            }
            v.save().unwrap();
            cfg.etag = etag;
            cfg.pending = false;
        }
        Outcome::NeedPassword => panic!("unerwartet: Passwort nötig"),
        Outcome::Error(e) => panic!("Abgleich fehlgeschlagen: {e}"),
    }
}

fn add(v: &mut Vault, cfg: &mut Config, name: &str) -> String {
    let mut c = Connection::new(SSH);
    c.name = name.into();
    c.host = "h".into();
    let id = c.id.clone();
    v.data.connections.push(c);
    v.save().unwrap();
    cfg.pending = true;
    id
}

/// Steuerbefehl an den Simulator (/_sticky, /_inject)
fn sim(server: &str, path: &str, body: &[u8]) {
    let url = format!("{server}{path}");
    let mut r = nextcloud::Request::new("POST", &url);
    r.body = Some(body);
    assert_eq!(nextcloud::send(&r).expect("Simulator").status, 204);
}

fn names(v: &Vault) -> Vec<String> {
    let mut n: Vec<String> = v.data.connections.iter().map(|c| c.name.clone()).collect();
    n.sort();
    n
}

#[test]
fn two_machines() {
    // SAFETY: nur in diesem Testprozess; der Simulator läuft lokal ohne Proxy
    unsafe { std::env::set_var("NO_PROXY", "127.0.0.1,localhost") };
    // Simulator überschreibt (für den Test) sofort – Warten vor dem Nachsehen unnötig
    sync::VERIFY_DELAY_MS.store(0, std::sync::atomic::Ordering::Relaxed);
    let port = 18701;
    let Some(_server) = start_server(port) else {
        eprintln!("übersprungen: Python/Simulator nicht verfügbar");
        return;
    };
    let server = nextcloud::check_server(&format!("http://127.0.0.1:{port}")).unwrap();

    // Login Flow v2 (Simulator erteilt die Anmeldung nach dem ersten Poll)
    let ls = nextcloud::login_start(&server).unwrap();
    let mut login = None;
    for _ in 0..10 {
        if let Some(l) = nextcloud::login_poll(&ls).unwrap() {
            login = Some(l);
            break;
        }
        std::thread::sleep(Duration::from_millis(200));
    }
    let login = login.expect("Login Flow");
    assert_eq!(login.user, "test");
    let pw = login.app_password.clone();

    let dir = std::env::temp_dir().join(format!("rm-sync-{}", new_id()));
    std::fs::create_dir_all(dir.join("a")).unwrap();
    std::fs::create_dir_all(dir.join("b")).unwrap();
    let mut a = Vault::create(&dir.join("a").join("vault.rmv"), "Gemeinsam-12345").unwrap();
    let base = Config { server: login.server.clone(), user: login.user.clone(), remote_path: "RemoteManagerIntegriert/Test Tresor.rmv".into(), ..Default::default() };
    let (mut ca, mut cb) = (base.clone(), base.clone());

    // A lädt zuerst hoch (Ordner wird angelegt)
    let o = sync::run(&a, &ca, &pw, None);
    assert!(matches!(o, Outcome::Done { uploaded: true, .. }));
    apply(&mut a, &mut ca, o);

    // B = neuer Rechner: Datei aus der Nextcloud laden und entsperren
    let (bytes, _) = nextcloud::get(&cb, &pw).unwrap().unwrap();
    Vault::install_file(&dir.join("b").join("vault.rmv"), &String::from_utf8(bytes).unwrap()).unwrap();
    let mut b = Vault::unlock(&dir.join("b").join("vault.rmv"), "Gemeinsam-12345").unwrap();
    let o = sync::run(&b, &cb, &pw, None);
    apply(&mut b, &mut cb, o);

    // Ohne Änderung: kein Hochladen (kein gegenseitiges Aktualisieren)
    let o = sync::run(&a, &ca, &pw, None);
    assert!(matches!(o, Outcome::Done { uploaded: false, .. }));
    apply(&mut a, &mut ca, o);

    // Beide ändern gleichzeitig → beide Änderungen landen überall
    add(&mut a, &mut ca, "nur A");
    let id_b = add(&mut b, &mut cb, "nur B");
    let o = sync::run(&a, &ca, &pw, None);
    apply(&mut a, &mut ca, o);
    let o = sync::run(&b, &cb, &pw, None);
    apply(&mut b, &mut cb, o);
    let o = sync::run(&a, &ca, &pw, None);
    apply(&mut a, &mut ca, o);
    assert_eq!(names(&a), vec!["nur A", "nur B"]);
    assert_eq!(names(&b), vec!["nur A", "nur B"]);

    // Löschen auf A wandert zu B
    a.data.delete_connections(&[id_b]);
    a.save().unwrap();
    ca.pending = true;
    let o = sync::run(&a, &ca, &pw, None);
    apply(&mut a, &mut ca, o);
    let o = sync::run(&b, &cb, &pw, None);
    apply(&mut b, &mut cb, o);
    assert_eq!(names(&b), vec!["nur A"]);

    // Veralteter ETag → 412
    let stale = nextcloud::put(&cb, &pw, b"x", Some("\"veraltet\"")).unwrap();
    assert!(matches!(stale, nextcloud::PutResult::Conflict));

    // Ordner wandern mit
    a.data.add_folder("Firma Muster / Fileserver");
    a.save().unwrap();
    ca.pending = true;
    let o = sync::run(&a, &ca, &pw, None);
    apply(&mut a, &mut ca, o);
    let o = sync::run(&b, &cb, &pw, None);
    apply(&mut b, &mut cb, o);
    assert!(b.data.all_folders().contains(&"Firma Muster / Fileserver".to_string()));

    // Nextcloud, die den ETag bei schnellen Schreibvorgängen beibehält (so bei NC 34 gesehen): Änderung am Inhalt erkennen
    sim(&server, "/_sticky", b"1");
    add(&mut a, &mut ca, "A-schnell");
    let o = sync::run(&a, &ca, &pw, None);
    apply(&mut a, &mut ca, o);
    add(&mut b, &mut cb, "B-schnell");
    let o = sync::run(&b, &cb, &pw, None);
    assert!(matches!(&o, Outcome::Done { data: Some(_), uploaded: true, .. }), "B erkennt As Änderung trotz gleichem ETag");
    apply(&mut b, &mut cb, o);
    let o = sync::run(&a, &ca, &pw, None);
    assert!(matches!(&o, Outcome::Done { data: Some(_), uploaded: false, .. }), "A übernimmt trotz gleichem ETag");
    apply(&mut a, &mut ca, o);
    assert_eq!(names(&a), names(&b));
    assert!(names(&a).contains(&"A-schnell".to_string()) && names(&a).contains(&"B-schnell".to_string()));

    // Direkt nach As Hochladen überschreibt ein anderer Rechner (If-Match greift bei gleichem ETag nicht):
    // Nachsehen erkennt es, A führt neu zusammen und lädt erneut hoch
    add(&mut b, &mut cb, "B-überschreibt");
    let b_file = std::fs::read(dir.join("b").join("vault.rmv")).unwrap();
    sim(&server, &format!("/_inject?path={}", ca.remote_path.replace(' ', "%20")), &b_file);
    add(&mut a, &mut ca, "A-überschrieben");
    let o = sync::run(&a, &ca, &pw, None);
    assert!(matches!(&o, Outcome::Done { data: Some(_), uploaded: true, .. }), "A führt nach dem Überschreiben neu zusammen");
    apply(&mut a, &mut ca, o);
    assert!(names(&a).contains(&"A-überschrieben".to_string()) && names(&a).contains(&"B-überschreibt".to_string()));
    let o = sync::run(&b, &cb, &pw, None);
    assert!(matches!(&o, Outcome::Done { uploaded: false, .. }), "B übernimmt nur");
    apply(&mut b, &mut cb, o);
    assert_eq!(names(&a), names(&b));
    sim(&server, "/_sticky", b"0");

    // Passwortwechsel auf B: B lädt hoch, A braucht das neue Passwort und übernimmt den Schlüssel
    b.change_password("Neues-Passwort-678").unwrap();
    cb.pending = true;
    let o = sync::run(&b, &cb, &pw, None);
    apply(&mut b, &mut cb, o);
    assert!(matches!(sync::run(&a, &ca, &pw, None), Outcome::NeedPassword));
    assert!(matches!(sync::run(&a, &ca, &pw, Some("falsch-falsch")), Outcome::NeedPassword));
    let o = sync::run(&a, &ca, &pw, Some("Neues-Passwort-678"));
    apply(&mut a, &mut ca, o);
    assert!(Vault::unlock(&dir.join("a").join("vault.rmv"), "Neues-Passwort-678").is_ok(), "A nutzt jetzt das neue Passwort");

    // Eigener Passwortwechsel auf A, während B mit dem bisherigen Schlüssel hochlädt: A fragt nicht nach,
    // behält sein neues Passwort und lädt damit hoch; B übernimmt es danach
    a.change_password("A-eigenes-Passwort-9").unwrap();
    ca.pending = true;
    add(&mut b, &mut cb, "B nach Wechsel");
    let o = sync::run(&b, &cb, &pw, None);
    apply(&mut b, &mut cb, o);
    let o = sync::run(&a, &ca, &pw, None);
    assert!(matches!(&o, Outcome::Done { key: None, uploaded: true, .. }), "A lädt mit neuem Passwort hoch");
    apply(&mut a, &mut ca, o);
    assert!(names(&a).contains(&"B nach Wechsel".to_string()));
    assert!(Vault::unlock(&dir.join("a").join("vault.rmv"), "A-eigenes-Passwort-9").is_ok(), "A behält sein Passwort");
    assert!(matches!(sync::run(&b, &cb, &pw, None), Outcome::NeedPassword));
    let o = sync::run(&b, &cb, &pw, Some("A-eigenes-Passwort-9"));
    apply(&mut b, &mut cb, o);
    assert_eq!(names(&a), names(&b));

    // Passwort auf A geändert, Programm vor dem Hochladen beendet (alter Schlüssel nicht mehr im Speicher):
    // die Datei ist noch unser letzter Stand (gleicher ETag) → ohne Nachfragen mit neuem Passwort hochladen
    a.change_password("A-viertes-Passwort-4").unwrap();
    ca.pending = true;
    let mut a = Vault::unlock(&dir.join("a").join("vault.rmv"), "A-viertes-Passwort-4").unwrap();
    let o = sync::run(&a, &ca, &pw, None);
    assert!(matches!(&o, Outcome::Done { key: None, uploaded: true, .. }), "nach Neustart: kein Nachfragen, Upload mit neuem Passwort");
    apply(&mut a, &mut ca, o);
    assert!(matches!(sync::run(&b, &cb, &pw, None), Outcome::NeedPassword));
    let o = sync::run(&b, &cb, &pw, Some("A-viertes-Passwort-4"));
    apply(&mut b, &mut cb, o);
    assert_eq!(names(&a), names(&b));

    // Falsches App-Passwort → verständlicher Fehler
    assert!(matches!(sync::run(&a, &ca, "falsch", None), Outcome::Error(e) if e.contains("Anmeldung")));
    let _ = std::fs::remove_dir_all(dir);
}
