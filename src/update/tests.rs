//! Gegen einen kleinen Server in diesem Prozess; die Programme sind unter Linux Shell-Skripte.

use super::*;
use std::io::{BufRead, BufReader};
use std::net::TcpListener;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

fn temp(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("rm-update-{name}-{}", crate::model::new_id()));
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

/// Antworten je Pfad. `cut`: Die Datei bricht nach der Hälfte ab.
struct Server {
    url: String,
    asked: Arc<Mutex<Vec<String>>>,
    cut: Arc<AtomicBool>,
}

fn serve(files: Vec<(String, u16, Vec<u8>)>) -> Server {
    let l = TcpListener::bind("127.0.0.1:0").unwrap();
    let url = format!("http://127.0.0.1:{}", l.local_addr().unwrap().port());
    let (asked, cut) = (Arc::new(Mutex::new(Vec::new())), Arc::new(AtomicBool::new(false)));
    let (log, half) = (asked.clone(), cut.clone());
    std::thread::spawn(move || {
        for mut s in l.incoming().flatten() {
            let mut head = String::new();
            let mut r = BufReader::new(s.try_clone().unwrap());
            while r.read_line(&mut head).is_ok_and(|n| n > 2) {}
            let path = head.split(' ').nth(1).unwrap_or_default().to_string();
            log.lock().unwrap().push(head);
            let (status, body) = files.iter().find(|(p, ..)| *p == path).map_or((404, &[][..]), |(_, s, b)| (*s, b));
            let _ = write!(s, "HTTP/1.1 {status} X\r\nContent-Length: {}\r\nConnection: close\r\n\r\n", body.len());
            let end = if half.load(Ordering::Relaxed) && path.ends_with(asset()) { body.len() / 2 } else { body.len() };
            let _ = s.write_all(&body[..end]);
        }
    });
    Server { url, asked, cut }
}

fn release(tag: &str, extra: Value) -> Vec<u8> {
    let mut v = json!({ "tag_name": tag, "draft": false, "prerelease": false, "assets": [{ "name": asset(), "state": "uploaded" }, { "name": SUMS, "state": "uploaded" }] });
    for (k, x) in extra.as_object().unwrap() {
        v[k] = x.clone();
    }
    v.to_string().into_bytes()
}

fn hex(bytes: &[u8]) -> String {
    Sha256::digest(bytes).iter().map(|b| format!("{b:02x}")).collect()
}

/// Server mit einem Release `tag`, dessen Datei `body` ist
fn server(tag: &str, body: &[u8], sums: &str) -> Server {
    serve(vec![("/latest".into(), 200, release(tag, json!({}))), (format!("/download/{tag}/{SUMS}"), 200, sums.into()), (format!("/download/{tag}/{}", asset()), 200, body.into())])
}

fn sums(body: &[u8]) -> String {
    format!("{}  andere.exe\n{}  {}\n", "0".repeat(64), hex(body), asset())
}

/// Programmordner mit Version 1.2.3
fn place(root: &Path, url: &str) -> Place {
    let dir = root.join("programm");
    std::fs::create_dir_all(&dir).unwrap();
    for p in PROGRAMS {
        std::fs::write(dir.join(file_name(p)), format!("alt {p}")).unwrap();
    }
    Place { store: root.join("update"), dir, version: Version(1, 2, 3), kind: if cfg!(windows) { Kind::Setup } else { Kind::Archive }, api: format!("{url}/latest"), files: format!("{url}/download") }
}

fn quiet() -> Notify {
    Arc::new(|| {})
}

/// Tritt das in den nächsten Sekunden ein?
fn soon(mut f: impl FnMut() -> bool) -> bool {
    (0..200).any(|_| f() || {
        std::thread::sleep(Duration::from_millis(25));
        false
    })
}

/// Wartet auf das Ende der Hintergrundarbeit
fn settled(u: &Updater) -> View {
    for _ in 0..600 {
        if !u.lock().busy {
            return u.view();
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    panic!("wird nicht fertig: {:?}", u.view());
}

#[test]
fn versions_compare_as_numbers() {
    let v = |s| Version::parse(s).unwrap();
    assert!(v("0.10.0") > v("0.9.9") && v("1.0.0") > v("0.99.99") && v("0.12.10") > v("0.12.9"));
    for bad in ["", "1", "1.2", "1.2.3.4", "1.2.x", "1.2.3-rc1", "v1.2.3", "1..3", "+1.2.3", " 1.2.3", "1.2.9999999999"] {
        assert!(Version::parse(bad).is_none(), "{bad}");
    }
    Version::own();
}

#[test]
fn only_a_newer_complete_release_counts() {
    let own = Version(1, 2, 3);
    let read = |tag: &str, extra: Value| read_release(&serde_json::from_slice(&release(tag, extra)).unwrap(), own);
    assert_eq!(read("v1.2.10", json!({})).unwrap().unwrap().version, Version(1, 2, 10));
    for tag in ["v1.2.3", "v1.2.2", "v0.99.0", "1.2.4", "v1.2.4-rc1", "v01.2.4", "neu", ""] {
        assert_eq!(read(tag, json!({})), Ok(None), "{tag}");
    }
    assert_eq!(read("v2.0.0", json!({ "prerelease": true })), Ok(None));
    assert_eq!(read("v2.0.0", json!({ "draft": true })), Ok(None));
    assert_eq!(read("v2.0.0", json!({ "prerelease": null })), Ok(None));
    assert!(read("v2.0.0", json!({ "assets": [{ "name": asset(), "state": "uploaded" }] })).is_err(), "ohne Prüfsummen");
    assert!(read("v2.0.0", json!({ "assets": [{ "name": "Anderes.exe", "state": "uploaded" }, { "name": SUMS, "state": "uploaded" }] })).is_err());
}

#[test]
fn checksums_must_be_unique() {
    let sum = "ab".repeat(32);
    assert_eq!(sum_for(&format!("{sum}  a.exe\r\n{sum} *b.exe\n"), "b.exe"), Some(sum.clone()));
    assert_eq!(sum_for(&format!("{sum}  a.exe\n"), "b.exe"), None);
    assert_eq!(sum_for(&format!("{sum}  xb.exe\n"), "b.exe"), None);
    assert_eq!(sum_for(&format!("{sum}  b.exe\n{sum}  b.exe\n"), "b.exe"), None);
    assert_eq!(sum_for("abc  b.exe\n", "b.exe"), None);
}

#[test]
fn state_survives() {
    let root = temp("stand");
    let p = place(&root, "http://127.0.0.1:9");
    let s = State {
        off: true,
        checked: "2026-12-31".into(),
        staged: Some(Staged { version: Version(1, 3, 0), sha256: "ab".into() }),
        pending: Some(Pending { from: Version(1, 2, 3), to: Version(1, 3, 0), dir: "ä b".into(), done: true }),
        tries: 2,
        blocked: vec![Version(1, 2, 9)],
        note: "Hinweis".into(),
    };
    p.change(|x| *x = s.clone()).unwrap();
    assert_eq!(p.state(), s);
    std::fs::write(p.state_file(), "{ kaputt").unwrap();
    assert_eq!(p.state(), State::default());
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn finds_loads_and_checks() {
    let body = vec![7u8; 300_000];
    let s = server("v1.3.0", &body, &sums(&body));
    let root = temp("laden");
    let p = place(&root, &s.url);
    let u = Updater::at(p.clone(), false);
    u.search(&quiet());
    assert_eq!(settled(&u), View::Ready(Version(1, 3, 0)));
    let state = p.state();
    assert!(staged_ok(&p, state.staged.as_ref().unwrap()) && state.checked == today());
    assert_eq!(std::fs::read(p.backup_dir().join(file_name(MAIN))).unwrap(), b"alt remote-manager-integriert", "alte Version aufgehoben");
    let asked = s.asked.lock().unwrap().clone();
    assert_eq!(asked.len(), 3, "{asked:?}");
    assert!(asked.iter().all(|h| h.contains("RemoteManagerIntegriert/1.2.3")), "{asked:?}");
    // nichts über den Benutzer: nur diese Kopfzeilen
    for line in asked.iter().flat_map(|h| h.lines().skip(1)).filter(|l| !l.is_empty()) {
        assert!(["host:", "user-agent:", "accept:"].iter().any(|k| line.to_lowercase().starts_with(k)), "{line}");
    }
    // nach dem Neustart des Programms liegt es noch bereit; dieselbe Version wird nicht noch einmal geladen
    let u = Updater::at(p.clone(), false);
    assert_eq!(u.view(), View::Ready(Version(1, 3, 0)));
    u.search(&quiet());
    assert_eq!(settled(&u), View::Ready(Version(1, 3, 0)));
    assert_eq!(s.asked.lock().unwrap().len(), 4);
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn same_or_older_version_changes_nothing() {
    for tag in ["v1.2.3", "v1.2.2", "v0.13.0"] {
        let s = server(tag, b"x", &sums(b"x"));
        let root = temp("alt");
        let p = place(&root, &s.url);
        let u = Updater::at(p.clone(), false);
        u.search(&quiet());
        assert_eq!(settled(&u), View::Current, "{tag}");
        assert!(p.state().staged.is_none() && !p.staged_dir().exists() && s.asked.lock().unwrap().len() == 1);
        std::fs::remove_dir_all(root).unwrap();
    }
}

#[test]
fn nothing_stays_after_a_bad_download() {
    let body = vec![7u8; 300_000];
    let wrong = format!("{}  {}\n", "1".repeat(64), asset());
    let cases = [(wrong.as_str(), false, "Prüfsumme"), ("", false, "fehlt die Prüfsumme"), (&sums(&body), true, "abgebrochen")];
    for (text, cut, expected) in cases {
        let s = server("v1.3.0", &body, text);
        s.cut.store(cut, Ordering::Relaxed);
        let root = temp("kaputt");
        let p = place(&root, &s.url);
        let u = Updater::at(p.clone(), false);
        u.search(&quiet());
        let View::Failed(e) = settled(&u) else { panic!("{expected}: {:?}", u.view()) };
        assert!(e.contains(expected), "{e}");
        assert!(p.state().staged.is_none() && !p.staged_dir().exists() && !p.store.join("neu.teil").exists());
        assert!(!einspielen::begin(&p, None).unwrap());
        std::fs::remove_dir_all(root).unwrap();
    }
}

#[test]
fn offline_stays_quiet_in_the_background() {
    let root = temp("offline");
    let p = place(&root, "http://127.0.0.1:9");
    let u = Updater::at(p.clone(), true);
    assert!(u.tick(&quiet()).unwrap() > Duration::from_secs(5), "nicht gleich beim Start");
    u.lock().next = Some(Instant::now());
    u.tick(&quiet());
    assert_eq!(settled(&u), View::Idle);
    assert_eq!(p.state().checked, "", "ohne Antwort später noch einmal");
    u.search(&quiet());
    assert!(matches!(settled(&u), View::Failed(e) if e.starts_with("GitHub ist nicht erreichbar")));
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn asks_once_a_day_and_only_if_wanted() {
    let s = server("v1.2.3", b"x", "");
    let root = temp("taeglich");
    let p = place(&root, &s.url);
    let asked = || s.asked.lock().unwrap().len();
    let due = |u: &Updater| {
        u.lock().next = Some(Instant::now());
        u.tick(&quiet());
        settled(u);
    };
    let u = Updater::at(p.clone(), true);
    due(&u);
    due(&u);
    due(&Updater::at(p.clone(), true));
    assert_eq!(asked(), 1);
    p.change(|s| s.checked = "2020-01-01".into()).unwrap();
    due(&u);
    assert_eq!(asked(), 2, "am nächsten Tag wieder");
    p.change(|s| s.checked = "2020-01-01".into()).unwrap();
    u.set_auto(false).unwrap();
    due(&u);
    due(&Updater::at(p.clone(), true));
    assert_eq!(asked(), 2, "ausgeschaltet");
    u.search(&quiet());
    settled(&u);
    assert_eq!(asked(), 3, "von Hand geht immer");
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn without_automatic_updates_the_button_loads() {
    let body = b"neu".to_vec();
    let s = server("v1.3.0", &body, &sums(&body));
    let root = temp("knopf");
    let p = place(&root, &s.url);
    let u = Updater::at(p.clone(), false);
    u.set_auto(false).unwrap();
    u.search(&quiet());
    assert_eq!(settled(&u), View::Available(Version(1, 3, 0)));
    assert!(p.state().staged.is_none() && !u.take_now());
    u.fetch_now(&quiet());
    assert_eq!(settled(&u), View::Ready(Version(1, 3, 0)));
    assert!(u.take_now() && !u.take_now(), "genau einmal");
    assert!(!u.apply(None).unwrap(), "beim Beenden nur, wenn eingeschaltet");
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn a_packaged_program_only_gets_a_hint() {
    let s = server("v1.3.0", b"x", &sums(b"x"));
    let root = temp("paket");
    let p = Place { kind: Kind::Hint("Paket"), ..place(&root, &s.url) };
    let u = Updater::at(p.clone(), false);
    u.search(&quiet());
    assert_eq!(settled(&u), View::ByHand(Version(1, 3, 0), "Paket"));
    assert_eq!(s.asked.lock().unwrap().len(), 1, "nichts geladen");
    std::fs::remove_dir_all(root).unwrap();
    // dieses Testprogramm liegt im Bauordner
    assert!(matches!(Place::new(&std::env::temp_dir()).kind, Kind::Hint(_)));
}

#[test]
fn only_one_program_loads() {
    let body = b"neu".to_vec();
    let s = server("v1.3.0", &body, &sums(&body));
    let root = temp("doppelt");
    let p = place(&root, &s.url);
    let lock = p.lock(LOAD_LOCK).unwrap();
    assert!(p.lock(LOAD_LOCK).is_none() && p.held(LOAD_LOCK));
    let found = latest(&p).unwrap().unwrap();
    assert!(matches!(load(&p, &found), Err(Problem::Offline(_))));
    drop(lock);
    // ein Prozess, den ein anderer Test gerade startet, hält die geerbte Datei noch einen Augenblick
    assert!(soon(|| !p.held(LOAD_LOCK)));
    let done = AtomicUsize::new(0);
    std::thread::scope(|t| {
        for _ in 0..4 {
            t.spawn(|| done.fetch_add(usize::from(load(&p, &found).is_ok()), Ordering::Relaxed));
        }
    });
    assert!(done.into_inner() >= 1 && p.state().staged.is_some());
    std::fs::remove_dir_all(root).unwrap();
}

/// Die Adressen im fertigen Programm stehen fest
#[cfg(not(feature = "updatetest"))]
#[test]
fn the_source_is_fixed() {
    let p = Place::new(&std::env::temp_dir());
    assert_eq!(p.api, "https://api.github.com/repos/Der-Daniel1980/Remote-Manager-Integriert/releases/latest");
    assert_eq!(p.files, "https://github.com/Der-Daniel1980/Remote-Manager-Integriert/releases/download");
    let mut r = request(&p, "http://github.com/x");
    assert!(http::send(&r).is_err_and(|e| e.contains("https")), "nie unverschlüsselt");
    r.url = &p.api;
    assert!(r.https_only && r.follow_redirects && r.auth.is_none());
}

/// Einspielen und Rückweg mit Skripten statt Programmen
#[cfg(target_os = "linux")]
mod linux {
    use super::*;
    use std::os::unix::fs::PermissionsExt;

    /// `version`: was das Programm nennt; `body`: was es sonst tut
    fn script(version: &str, body: &str) -> Vec<u8> {
        format!("#!/bin/sh\n[ \"$1\" = --probestart ] && {{ echo {version}; exit 0; }}\n{body}\n").into_bytes()
    }

    fn archive(entries: &[(&str, tar::EntryType, &[u8])]) -> Vec<u8> {
        let mut t = tar::Builder::new(flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::fast()));
        for (path, kind, data) in entries {
            let mut h = tar::Header::new_gnu();
            // ungeprüft eintragen: auch Pfade, die das Paket selbst ablehnen würde
            h.as_gnu_mut().unwrap().name[..path.len()].copy_from_slice(path.as_bytes());
            h.set_entry_type(*kind);
            h.set_size(data.len() as u64);
            h.set_mode(0o600);
            if *kind == tar::EntryType::Symlink {
                h.set_link_name("/etc/passwd").unwrap();
            }
            h.set_cksum();
            t.append(&h, *data).unwrap();
        }
        t.into_inner().unwrap().finish().unwrap()
    }

    const FILE: tar::EntryType = tar::EntryType::Regular;

    fn good(main: &[u8]) -> Vec<u8> {
        archive(&[
            ("remote-manager-integriert/README.md", FILE, b"text"),
            ("remote-manager-integriert/remote-manager-integriert", FILE, main),
            ("remote-manager-integriert/remote-manager-integriert-ssh", FILE, b"neu ssh"),
            ("remote-manager-integriert/remote-manager-integriert-cli", FILE, b"neu cli"),
        ])
    }

    struct Setting {
        root: PathBuf,
        place: Place,
        old: Vec<u8>,
        _server: Server,
    }

    /// Version 1.2.3 installiert, 1.3.0 mit diesem Hauptprogramm liegt geprüft bereit
    fn ready(name: &str, main: &[u8]) -> Setting {
        let body = good(main);
        let server = server("v1.3.0", &body, &sums(&body));
        let root = temp(name);
        let place = place(&root, &server.url);
        let old = script("1.2.3", &format!("echo \"$@\" >> {}/alt-gestartet", root.display()));
        std::fs::write(place.program(MAIN), &old).unwrap();
        std::fs::set_permissions(place.program(MAIN), std::fs::Permissions::from_mode(0o755)).unwrap();
        // Nutzerdaten gleich daneben
        std::fs::create_dir_all(root.join("programm/daten")).unwrap();
        std::fs::write(root.join("programm/daten/vault.rmv"), "geheim").unwrap();
        load(&place, &latest(&place).unwrap().unwrap()).unwrap();
        Setting { root, place, old, _server: server }
    }

    impl Setting {
        fn main(&self) -> Vec<u8> {
            std::fs::read(self.place.program(MAIN)).unwrap()
        }

        /// Aufgerufen wie vom Helfer; das alte Programm ist schon zu Ende
        fn apply(&self, restart: bool) {
            let mut child = Command::new("true").spawn().unwrap();
            child.wait().unwrap();
            einspielen::apply(&self.place, child.id(), restart, &["--vault".into(), "a b".into()]);
        }

        fn old_is_back(&self) {
            assert_eq!(self.main(), self.old);
            assert_eq!(std::fs::read(self.place.program(PROGRAMS[0])).unwrap(), b"alt remote-manager-integriert-ssh");
            let s = self.place.state();
            assert!(s.pending.is_none(), "{s:?}");
            self.data_untouched();
        }

        /// Die alte Version wurde wieder gestartet, mit genau diesen Angaben
        fn old_runs(&self, args: &str) -> bool {
            soon(|| std::fs::read_to_string(self.root.join("alt-gestartet")).is_ok_and(|t| t == args))
        }

        fn data_untouched(&self) {
            assert_eq!(std::fs::read(self.root.join("programm/daten/vault.rmv")).unwrap(), b"geheim");
            let names: Vec<_> = std::fs::read_dir(&self.place.dir).unwrap().flatten().map(|e| e.file_name().into_string().unwrap()).collect();
            assert_eq!(names.len(), 4, "keine Reste: {names:?}");
        }

        fn end(self) {
            std::fs::remove_dir_all(self.root).unwrap();
        }
    }

    use std::process::Command;

    /// So meldet sich die neue Version: Sie legt das Zeichen an, das sonst `confirm` schreibt
    fn starts(root_name: &str) -> String {
        format!("echo \"$@\" > \"$(dirname \"$0\")/../{root_name}\"; : > \"$(dirname \"$0\")/../update/gestartet-1.3.0\"")
    }

    #[test]
    fn replaces_and_restarts() {
        let s = ready("neu", &script("1.3.0", &starts("neu-gestartet")));
        s.apply(true);
        assert_ne!(s.main(), s.old);
        assert_eq!(std::fs::read(s.place.program(PROGRAMS[1])).unwrap(), b"neu cli");
        for p in PROGRAMS {
            assert_eq!(std::fs::metadata(s.place.program(p)).unwrap().permissions().mode() & 0o777, 0o755);
        }
        assert_eq!(std::fs::read_to_string(s.root.join("neu-gestartet")).unwrap(), "--vault a b --nach-update\n");
        assert!(!s.place.staged_dir().exists() && s.place.backup_dir().join(MAIN).exists());
        s.data_untouched();
        // die neue Version bestätigt und zeigt genau einmal den Hinweis
        let new = Place { version: Version(1, 3, 0), ..s.place.clone() };
        assert_eq!(einspielen::confirm(&new).as_deref(), Some("Aktualisiert auf Version 1.3.0"));
        assert_eq!(einspielen::confirm(&new), None);
        let state = s.place.state();
        assert!(state.pending.is_none() && state.staged.is_none() && state.blocked.is_empty());
        s.end();
    }

    #[test]
    fn goes_back_if_the_new_version_does_not_run() {
        // stürzt sofort ab, nennt die falsche Version, ist gar kein Programm
        for (i, main) in [script("1.3.0", "exit 0"), b"#!/bin/sh\nexit 3\n".to_vec(), script("1.2.3", ""), b"\x7fELF kaputt".to_vec()].iter().enumerate() {
            let s = ready(&format!("zurueck{i}"), main);
            s.apply(true);
            s.old_is_back();
            let state = s.place.state();
            assert_eq!(state.blocked, [Version(1, 3, 0)], "{i}");
            assert!(state.staged.is_none() && state.note.contains("ließ sich nicht starten") && state.note.contains("1.2.3"), "{}", state.note);
            // die alte Version läuft wieder, mit den Angaben des Benutzers
            assert!(s.old_runs("--vault a b --ohne-update\n"), "{i}");
            // und versucht diese Version nicht noch einmal
            let u = Updater::at(s.place.clone(), false);
            u.search(&quiet());
            assert!(matches!(settled(&u), View::Failed(e) if e.contains("übersprungen")));
            assert!(s.place.state().staged.is_none() && !einspielen::begin(&s.place, None).unwrap());
            u.confirm();
            assert!(u.take_note().is_some_and(|n| n.contains("1.3.0")) && s.place.state().note.is_empty());
            s.end();
        }
    }

    /// Windows fährt herunter, die Sitzung ist abgemeldet: Dann startet auch die alte Version nicht, und die neue ist nicht schuld
    #[test]
    fn a_dying_session_blocks_nothing() {
        let s = ready("abmelden", b"#!/bin/sh\nexit 3\n");
        let helper = s.place.backup_dir().join(MAIN);
        let broken = String::from_utf8(s.old.clone()).unwrap().replace("exit 0", "exit 4");
        std::fs::write(&helper, &broken).unwrap();
        s.apply(false);
        let state = s.place.state();
        assert!(state.blocked.is_empty() && state.staged.is_some() && state.pending.is_none() && state.tries == 0 && state.note.is_empty(), "{state:?}");
        assert_eq!(s.main(), broken.as_bytes(), "aus der Sicherung zurückgelegt");
        s.end();
    }

    #[test]
    fn first_start_after_updating_on_exit_is_watched() {
        let s = ready("beenden", &script("1.3.0", "sleep 0.3; exit 1"));
        s.apply(false);
        assert!(s.place.state().pending.is_some_and(|p| p.done));
        assert!(!s.root.join("alt-gestartet").exists(), "beim Beenden startet nichts");
        // beim nächsten Start sieht der Helfer zu; das Programm endet ohne Fenster
        let mut child = Command::new(s.place.program(MAIN)).spawn().unwrap();
        einspielen::watch_start(&s.place, child.id(), &[]);
        child.wait().unwrap();
        s.old_is_back();
        assert_eq!(s.place.state().blocked, [Version(1, 3, 0)]);
        assert!(s.old_runs("--ohne-update\n"));
        s.end();
    }

    #[test]
    fn a_hanging_version_is_ended() {
        let mut child = Command::new("sleep").arg("60").spawn().unwrap();
        let root = temp("haengt");
        let p = place(&root, "http://127.0.0.1:9");
        let pid = child.id();
        assert!(einspielen::watch(&p, Version(1, 3, 0), &mut || !einspielen::exited(pid), Duration::from_millis(300)).is_err());
        einspielen::end(pid);
        assert!(einspielen::exited(pid), "auch bevor ihn jemand abholt");
        child.wait().unwrap();
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn waits_for_open_sessions() {
        let s = ready("offen", &script("1.3.0", ""));
        // ein echtes Programm unter dem Namen des SSH-Helfers
        std::fs::copy("/bin/sleep", s.place.program(PROGRAMS[0])).unwrap();
        let mut session = (0..50).find_map(|_| Command::new(s.place.program(PROGRAMS[0])).arg("60").spawn().ok().or_else(|| { std::thread::sleep(Duration::from_millis(20)); None })).unwrap();
        assert!(einspielen::sessions_open(&s.place, &[]) && !einspielen::sessions_open(&s.place, &[session.id()]));
        s.apply(false);
        assert_eq!(s.main(), s.old);
        let state = s.place.state();
        assert!(state.staged.is_some() && state.pending.is_none() && state.tries == 0 && state.note.contains("verschoben"), "{state:?}");
        session.kill().unwrap();
        session.wait().unwrap();
        s.apply(false);
        assert_ne!(s.main(), s.old);
        s.end();
    }

    #[test]
    fn a_changed_file_is_not_installed() {
        let s = ready("vertauscht", &script("1.3.0", ""));
        std::fs::write(s.place.staged_dir().join(asset()), good(b"fremd")).unwrap();
        s.apply(false);
        s.old_is_back();
        assert!(s.place.state().staged.is_none() && !s.place.staged_dir().exists());
        s.end();
    }

    #[test]
    fn a_read_only_folder_only_gets_a_hint() {
        let root = temp("schreibschutz");
        let p = place(&root, "http://127.0.0.1:9");
        assert_eq!(kind_of(&p.dir), Kind::Archive);
        let mode = |m| std::fs::set_permissions(&p.dir, std::fs::Permissions::from_mode(m)).unwrap();
        mode(0o555);
        // root darf trotzdem schreiben
        if unsafe { libc::geteuid() } != 0 {
            assert!(matches!(kind_of(&p.dir), Kind::Hint(why) if why.contains("schreibgeschützt")));
        }
        mode(0o755);
        assert!(matches!(kind_of(Path::new("/usr/bin")), Kind::Hint(_)));
        std::fs::remove_dir_all(root).unwrap();
    }

    /// Zwischen Laden und Einspielen wurde von Hand etwas anderes installiert: Der Rückweg führt dorthin
    #[test]
    fn keeps_what_is_installed_now() {
        let s = ready("vonhand", &script("1.3.0", ""));
        let mut now = s.old.clone();
        now.extend(b"# von Hand\n");
        std::fs::write(s.place.program(MAIN), &now).unwrap();
        assert!(einspielen::begin(&s.place, None).unwrap());
        assert_eq!(std::fs::read(s.place.backup_dir().join(MAIN)).unwrap(), now);
        assert!(s.old_runs(&format!("--update-helfer einspielen {} 0\n", std::process::id())), "Helfer ist die aufgehobene Version");
        s.end();
    }

    /// Strom weg: Vermerk steht, ein Hilfsprogramm ist schon neu, das Hauptprogramm noch alt
    #[test]
    fn an_interrupted_update_is_put_right() {
        let s = ready("strom", &script("1.3.0", ""));
        s.place.change(|x| {
            x.off = true;
            x.pending = Some(Pending { from: Version(1, 2, 3), to: Version(1, 3, 0), dir: s.place.dir.clone(), done: false });
        }).unwrap();
        std::fs::write(s.place.program(PROGRAMS[0]), "neu ssh").unwrap();
        assert!(!einspielen::at_start(&s.place, &["programm".into()]));
        s.old_is_back();
        assert!(s.place.state().staged.is_some(), "später noch einmal");
        s.end();
    }

    /// Nach jedem Schritt des Austauschs abgebrochen, ist jede Datei vollständig alt oder vollständig neu
    #[test]
    fn every_file_is_always_whole() {
        let main = script("1.3.0", &format!("# {}", "x".repeat(4_000_000)));
        let s = ready("ganz", &main);
        let stop = AtomicBool::new(false);
        std::thread::scope(|t| {
            let looks = t.spawn(|| {
                let mut n = 0;
                while !stop.load(Ordering::Relaxed) {
                    let now = std::fs::read(s.place.program(MAIN)).expect("Programm fehlt");
                    assert!(now == s.old || now == main, "halbe Datei");
                    n += 1;
                }
                n
            });
            s.apply(false);
            stop.store(true, Ordering::Relaxed);
            assert!(looks.join().unwrap() > 3);
        });
        assert_eq!(s.main(), main);
        s.end();
    }

    #[test]
    fn unpacks_only_the_three_programs() {
        let root = temp("archiv");
        let full: Vec<(&str, tar::EntryType, &[u8])> = vec![
            ("remote-manager-integriert/remote-manager-integriert", FILE, b"m"),
            ("remote-manager-integriert/remote-manager-integriert-ssh", FILE, b"s"),
            ("remote-manager-integriert/remote-manager-integriert-cli", FILE, b"c"),
        ];
        let run = |name: &str, entries: &[(&str, tar::EntryType, &[u8])]| {
            let (file, out) = (root.join(format!("{name}.tar.gz")), root.join(name).join("ziel"));
            std::fs::write(&file, archive(entries)).unwrap();
            (einspielen::unpack(&file, &out), std::fs::read_dir(&out).unwrap().count(), std::fs::read_dir(root.join(name)).unwrap().count())
        };
        let mut evil = full.clone();
        evil.extend([("../../boese", FILE, &b"x"[..]), ("/tmp/rm-update-boese", FILE, b"x"), ("remote-manager-integriert/../../boese2", FILE, b"x")]);
        assert_eq!(run("boese", &evil), (Ok(()), 3, 1));
        assert!(!root.join("boese2").exists() && !Path::new("/tmp/rm-update-boese").exists());
        assert!(run("fehlt", &full[..2]).0.unwrap_err().contains("fehlt"));
        let mut link = full.clone();
        link[1] = ("remote-manager-integriert/remote-manager-integriert-ssh", tar::EntryType::Symlink, b"");
        assert!(run("verweis", &link).0.is_err());
        std::fs::write(root.join("x.tar.gz"), "kein Archiv").unwrap();
        assert!(einspielen::unpack(&root.join("x.tar.gz"), &root.join("x")).is_err());
        std::fs::remove_dir_all(root).unwrap();
    }
}
