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
    l.start(Job { conn: c, cred: Some(cred), opts, cleanup: CLEANUP_ON_EXIT.into(), launch_mode: LAUNCH_DEFAULT_RDP.into(), action: Default::default() });
    match rx.recv_timeout(Duration::from_secs(30)).unwrap() {
        rmcore::launch::Msg::Status(s) => println!("{s}"),
        rmcore::launch::Msg::Error(e) => panic!("{e}"),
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
