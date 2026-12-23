//! Live-Test unter Windows (nur mit RM_RDP_LIVE=1): startet mstsc gegen 192.0.2.10 (TEST-NET, nicht erreichbar),
//! prüft TERMSRV-Anmeldung und Default.rdp, beendet nur das selbst gestartete mstsc und prüft das Aufräumen.

#[cfg(windows)]
#[test]
fn rdp_live() {
    use rmcore::launch::{Job, Launcher};
    use rmcore::model::*;
    use rmcore::options::{self, Resolved};
    use std::process::Command;
    use std::time::Duration;

    if std::env::var("RM_RDP_LIVE").as_deref() != Ok("1") {
        eprintln!("übersprungen (RM_RDP_LIVE=1 nicht gesetzt)");
        return;
    }
    let pids = || -> Vec<String> {
        let out = Command::new("tasklist").args(["/FI", "IMAGENAME eq mstsc.exe", "/FO", "CSV", "/NH"]).output().unwrap();
        String::from_utf8_lossy(&out.stdout).lines().filter_map(|l| l.split(',').nth(1).map(|p| p.trim_matches('"').to_string())).filter(|p| p.chars().all(|c| c.is_ascii_digit()) && !p.is_empty()).collect()
    };
    let before = pids();
    let docs = dirs::document_dir().unwrap().join("Default.rdp");
    let rdp_before = std::fs::read(&docs).ok();

    let mut d = VaultData::default();
    options::fill_factory_defaults(&mut d);
    set_setting(&mut d.rdp_defaults, "screenmode", Some("1"));
    let mut c = Connection::new(RDP);
    c.name = "Rust-Selbsttest".into();
    c.host = "192.0.2.10".into();
    let cred = Credential { user_name: "selbsttest".into(), domain: "TEST".into(), password: "nur-ein-test".into(), ..Credential::new() };
    let (tx, rx) = std::sync::mpsc::channel();
    let l = Launcher::new(tx, std::sync::Arc::new(|| {}));
    let opts = Resolved::new(&d, &c);
    l.start(Job { conn: c, cred: Some(cred), opts, cleanup: CLEANUP_ON_EXIT.into(), launch_mode: LAUNCH_DEFAULT_RDP.into(), action: Default::default(), session: Default::default(), password: Default::default(), device_key: Default::default() });
    match rx.recv_timeout(Duration::from_secs(30)).unwrap() {
        rmcore::launch::Msg::Status(s) => println!("{s}"),
        rmcore::launch::Msg::Error(e) => panic!("{e}"),
        _ => panic!("unter Windows fragt mstsc selbst"),
    }
    let e = rmcore::platform::cred_read("TERMSRV/192.0.2.10", rmcore::platform::TYPE_GENERIC).expect("TERMSRV-Anmeldung");
    assert_eq!(e.user, "TEST\\selbsttest");
    assert_eq!(e.secret, "nur-ein-test");
    assert_eq!(e.persist, rmcore::platform::PERSIST_SESSION);
    assert_eq!(std::fs::read(&docs).ok(), rdp_before, "Default.rdp muss wiederhergestellt sein");

    let new: Vec<String> = pids().into_iter().filter(|p| !before.contains(p)).collect();
    assert_eq!(new.len(), 1, "genau ein neues mstsc");
    Command::new("taskkill").args(["/PID", &new[0], "/F"]).output().unwrap();
    std::thread::sleep(Duration::from_secs(2));
    assert!(rmcore::platform::cred_read("TERMSRV/192.0.2.10", rmcore::platform::TYPE_GENERIC).is_none(), "Anmeldung nach Ende entfernt");
}

/// Verbindet unter Linux mit dem echten FreeRDP zu einem eigenen Testserver, genau so, wie es das Programm tut (docs/RDP-LINUX.md):
/// `RM_RDP_TEST=<rechner:port>`, `RM_RDP_USER`, `RM_RDP_DOMAIN`, `RM_RDP_PW` (nur Testkennwörter), `RM_RDP_OPTIONS="screenmode=1;printers=0"`,
/// `RM_RDP_SECONDS`. Rückfragen beantwortet `RM_RDP_ANSWER="login=Benutzer=Kennwort;cert;nonla"`, jede höchstens einmal. Meldungen des Programms werden ausgegeben; ob ein Bild da ist, sieht man auf dem Testbildschirm.
#[cfg(target_os = "linux")]
#[test]
#[ignore = "braucht FreeRDP und einen eigenen Testserver"]
fn rdp_linux_live() {
    use rmcore::freerdp::{Question, forget_certificate};
    use rmcore::launch::{Job, Launcher, Msg};
    use rmcore::model::*;
    use rmcore::options::{self, Resolved};
    use std::time::{Duration, Instant};

    let var = |k: &str| std::env::var(k).unwrap_or_default();
    let target = var("RM_RDP_TEST");
    let (host, port) = target.rsplit_once(':').expect("RM_RDP_TEST=rechner:port");
    let mut d = VaultData::default();
    options::fill_factory_defaults(&mut d);
    let mut c = Connection::new(RDP);
    (c.name, c.host, c.port) = ("Testrechner".into(), host.into(), port.parse().unwrap());
    for (k, v) in var("RM_RDP_OPTIONS").split(';').filter_map(|p| p.split_once('=')) {
        set_setting(&mut c.options, k, Some(v));
    }
    let cred = Credential { user_name: var("RM_RDP_USER"), domain: var("RM_RDP_DOMAIN"), password: var("RM_RDP_PW"), ..Credential::new() };
    let (tx, rx) = std::sync::mpsc::channel();
    let l = Launcher::new(tx, std::sync::Arc::new(|| {}));
    let opts = Resolved::new(&d, &c);
    let start = Instant::now();
    l.start(Job { conn: c, cred: Some(cred), opts, cleanup: CLEANUP_ON_EXIT.into(), launch_mode: LAUNCH_DEFAULT_RDP.into(), action: Default::default(), session: Default::default(), password: Default::default(), device_key: Default::default() });
    let mut answers: Vec<String> = var("RM_RDP_ANSWER").split(';').map(String::from).collect();
    let time = Duration::from_secs(var("RM_RDP_SECONDS").parse().unwrap_or(8));
    while let Ok(m) = rx.recv_timeout(time.saturating_sub(start.elapsed())) {
        match m {
            Msg::Status(s) => println!("{:>5} ms  Status: {s}", start.elapsed().as_millis()),
            Msg::Error(e) => println!("{:>5} ms  Fehler: {e}", start.elapsed().as_millis()),
            Msg::DeviceKey(_) => unreachable!("nur RustDesk"),
            Msg::Ask(ask) => {
                println!("{:>5} ms  Frage: {:?}", start.elapsed().as_millis(), ask.what);
                let kind = match &ask.what {
                    Question::Login { .. } => "login",
                    Question::Certificate { .. } => "cert",
                    Question::NoNla => "nonla",
                };
                let Some(i) = answers.iter().position(|a| a.split('=').next() == Some(kind)) else { continue };
                let answer = answers.remove(i);
                let mut job = ask.job;
                match &ask.what {
                    Question::Login { .. } => {
                        let mut p = answer.splitn(3, '=').skip(1);
                        job.cred = Some(Credential { user_name: p.next().unwrap().into(), password: p.next().unwrap().into(), ..Credential::new() });
                    }
                    Question::Certificate { store, .. } => forget_certificate(store, &dirs::config_dir().unwrap().join("freerdp"), &job.conn.host, job.conn.port).unwrap(),
                    Question::NoNla => job.opts.set("nla", "0"),
                }
                l.start(job);
            }
        }
    }
}

/// Hilfe für die Prüfung des ganzen Fensters unter Linux (docs/RDP-LINUX.md): legt einen neuen Tresor mit Testverbindungen an.
/// `RM_TEST_VAULT=<neue Datei>`, `RM_MASTER_PASSWORD`, `RM_TEST_CONNECTIONS="rdp|Name|Rechner|Port|Benutzer|Kennwort;ssh|…;rustdesk|Name|ID"`,
/// `RM_SESSION_TEST=<sitzung.json>` für den RustDesk-Server.
#[cfg(target_os = "linux")]
#[test]
#[ignore = "nur zum Vorbereiten einer Prüfung von Hand"]
fn linux_test_vault() {
    use rmcore::model::*;
    let var = |k: &str| std::env::var(k).unwrap_or_default();
    let path = std::path::PathBuf::from(var("RM_TEST_VAULT"));
    assert!(!path.as_os_str().is_empty() && !path.exists(), "RM_TEST_VAULT muss eine neue Datei sein");
    let mut v = rmcore::vault::Vault::create(&path, &var("RM_MASTER_PASSWORD")).unwrap();
    for line in var("RM_TEST_CONNECTIONS").split(';') {
        let p: Vec<&str> = line.split('|').collect();
        let mut c = Connection::new(match p[0] {
            "rdp" => RDP,
            "ssh" => SSH,
            _ => RUSTDESK,
        });
        (c.name, c.host, c.credential_id) = (p[1].into(), p[2].into(), CRED_NONE.into());
        c.port = p.get(3).and_then(|x| x.parse().ok()).unwrap_or(0);
        if let (Some(user), Some(password)) = (p.get(4), p.get(5)) {
            let cred = Credential { name: p[1].into(), user_name: user.to_string(), password: password.to_string(), ..Credential::new() };
            c.credential_id = cred.id.clone();
            v.data.credentials.push(cred);
        }
        for (key, value) in p.iter().skip(6).filter_map(|x| x.split_once('=')) {
            // womit RDP geöffnet wird, gilt für alle Verbindungen
            let target = if key == rmcore::options::RDP_CLIENT { &mut v.data.rdp_defaults } else { &mut c.options };
            set_setting(target, key, Some(value));
        }
        v.data.connections.push(c);
    }
    if let Ok(text) = std::fs::read_to_string(var("RM_SESSION_TEST")) {
        let j: serde_json::Value = serde_json::from_str(&text).unwrap();
        let s = |k: &str| j[k].as_str().unwrap_or_default().to_string();
        let r = &mut v.data.rustdesk_session;
        (r.address, r.relay, r.key) = (s("address"), s("relay"), s("key"));
    }
    v.save().unwrap();
}
