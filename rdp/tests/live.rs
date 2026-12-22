//! Verbindung zu einem eigenen Testserver (docs/RDP.md). Ohne `RM_RDP_NLA`/`RM_RDP_OHNE` = `host:port` wird übersprungen.
//! Benutzer und Kennwort stehen in `RM_RDP_BENUTZER` und `RM_RDP_KENNWORT` – nur Testdaten.
#![cfg(any(windows, target_os = "linux"))]

use rm_rdp::{Login, Phase, Session, Size};
use std::path::PathBuf;
use std::time::{Duration, Instant};

const SIZE: Size = Size { width: 1024, height: 768, scale: 100 };

fn var(name: &str) -> Option<String> {
    std::env::var(name).ok().filter(|v| !v.is_empty())
}

fn login(password: &str) -> Login {
    Login { user: var("RM_RDP_BENUTZER").expect("RM_RDP_BENUTZER"), password: password.to_string().into(), ..Default::default() }
}

struct Certs(PathBuf);
impl Certs {
    fn new(name: &str) -> Self {
        Certs(std::env::temp_dir().join(format!("rm-rdp-{name}-{}.txt", std::process::id())))
    }
}
impl Drop for Certs {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.0);
    }
}

fn wait(s: &Session, what: &str, ok: impl Fn(&Phase) -> bool) -> Phase {
    let end = Instant::now() + Duration::from_secs(20);
    loop {
        let p = s.phase();
        if ok(&p) {
            return p;
        }
        assert!(Instant::now() < end && !p.ended(), "{what}: {p:?}");
        std::thread::sleep(Duration::from_millis(5));
    }
}

/// Wartet auf ein Bild, das nicht nur schwarz ist
fn picture(s: &Session) {
    let end = Instant::now() + Duration::from_secs(20);
    while !s.take_patches().iter().any(|p| p.pixels.iter().any(|c| c.to_le_bytes()[..3] != [0, 0, 0])) {
        assert!(Instant::now() < end, "kein Bild: {:?}, {:?}", s.phase(), s.screen());
        std::thread::sleep(Duration::from_millis(5));
    }
}

#[test]
fn nla() {
    let Some(host) = var("RM_RDP_NLA") else { return };
    let password = var("RM_RDP_KENNWORT").expect("RM_RDP_KENNWORT");
    let certs = Certs::new("nla");
    let rdp = format!("full address:s:{host}\n");
    let mut s = Session::new(&rdp, login("ganz falsch"), &certs.0, || {}).unwrap();
    s.connect(SIZE);
    // unbekanntes Zertifikat: erst fragen, bevor irgendetwas vom Kennwort hinausgeht
    let p = wait(&s, "Zertifikat", |p| matches!(p, Phase::Certificate { .. }));
    assert!(matches!(&p, Phase::Certificate { changed: false, fingerprint, .. } if fingerprint.len() == 95), "{p:?}");
    s.trust(true).unwrap();
    assert_eq!(s.phase(), Phase::Ready);
    s.connect(SIZE);
    let p = wait(&s, "falsches Kennwort", |p| matches!(p, Phase::Login { .. }));
    assert!(matches!(p, Phase::Login { error: Some(_) }));
    s.set_login(login(&password));
    let start = Instant::now();
    s.connect(SIZE);
    wait(&s, "Anmeldung", |p| *p == Phase::Running);
    picture(&s);
    println!("Bild nach {:?}, {:?}", start.elapsed(), s.screen());
    s.close();
    assert_eq!(s.phase(), Phase::Closed);

    // anderes Zertifikat als gemerkt
    let known = std::fs::read_to_string(&certs.0).unwrap();
    let (h, _) = known.trim().split_once(' ').unwrap();
    std::fs::write(&certs.0, format!("{h} 00:11\n")).unwrap();
    let mut s = Session::new(&rdp, login(&password), &certs.0, || {}).unwrap();
    s.connect(SIZE);
    wait(&s, "geändertes Zertifikat", |p| matches!(p, Phase::Certificate { changed: true, .. }));
    let mut s = Session::new(&format!("{rdp}authentication level:i:1\n"), login(&password), &certs.0, || {}).unwrap();
    s.connect(SIZE);
    let end = Instant::now() + Duration::from_secs(20);
    while !matches!(s.phase(), Phase::Failed(ref t) if t.contains("Zertifikat")) {
        assert!(Instant::now() < end, "{:?}", s.phase());
        std::thread::sleep(Duration::from_millis(5));
    }
}

#[test]
fn server_without_nla() {
    let Some(host) = var("RM_RDP_OHNE") else { return };
    let certs = Certs::new("ohne");
    let mut s = Session::new(&format!("full address:s:{host}\nauthentication level:i:0\n"), login("geheim"), &certs.0, || {}).unwrap();
    s.connect(SIZE);
    wait(&s, "NLA fehlt", |p| *p == Phase::NoNla);
    s.without_nla();
    s.connect(SIZE);
    wait(&s, "ohne NLA", |p| *p == Phase::Running);
    picture(&s);
}

#[test]
fn nobody_there() {
    let certs = Certs::new("leer");
    // Port 1 auf diesem Rechner: dort läuft nichts
    let mut s = Session::new("full address:s:127.0.0.1:1\n", Login { user: "t".into(), password: "t".to_string().into(), ..Default::default() }, &certs.0, || {}).unwrap();
    s.connect(SIZE);
    let end = Instant::now() + Duration::from_secs(20);
    while !s.phase().ended() {
        assert!(Instant::now() < end, "{:?}", s.phase());
        std::thread::sleep(Duration::from_millis(20));
    }
    assert!(matches!(s.phase(), Phase::Failed(t) if t.contains("nicht erreichbar")));
}

/// Rechenaufwand messen (docs/RDP.md): `RM_RDP_MESSEN=host:port` eines Testservers ohne NLA, auf dem sich ständig etwas ändert
#[test]
#[ignore = "misst nur"]
fn load() {
    let host = var("RM_RDP_MESSEN").expect("RM_RDP_MESSEN");
    let certs = Certs::new("messen");
    let mut s = Session::new(&format!("full address:s:{host}\nenablecredsspsupport:i:0\nauthentication level:i:0\n"), login(""), &certs.0, || {}).unwrap();
    s.connect(SIZE);
    wait(&s, "Verbindung", |p| *p == Phase::Running);
    picture(&s);
    std::thread::sleep(Duration::from_secs(1));
    let (start, before, cpu) = (Instant::now(), s.updates(), cpu_time());
    let (mut taken, mut area, mut spent) = (0, 0, Duration::ZERO);
    while start.elapsed() < Duration::from_secs(10) {
        let t = Instant::now();
        let patches = s.take_patches();
        spent += t.elapsed();
        taken += usize::from(!patches.is_empty());
        area += patches.iter().map(|p| p.pixels.len()).sum::<usize>();
        std::thread::sleep(Duration::from_millis(16));
    }
    let (n, all) = s.updates();
    let mpix = |v: u64| v as f64 / 1e6 / 10.0;
    println!(
        "{:?}: Rechenzeit {:.1} % eines Kerns, {} Änderungen/s mit {:.1} Mio. Bildpunkten/s, davon abgeholt {} Bilder/s mit {:.1} Mio./s in {:.2} % der Zeit",
        s.screen(), (cpu_time() - cpu) * 10.0, (n - before.0) / 10, mpix(all - before.1), taken / 10, mpix(area as u64), spent.as_secs_f64() * 10.0
    );
}

/// verbrauchte Rechenzeit dieses Prozesses in Sekunden (nur Linux)
fn cpu_time() -> f64 {
    let stat = std::fs::read_to_string("/proc/self/stat").unwrap_or_default();
    let ticks: Vec<f64> = stat.rsplit(')').next().unwrap_or_default().split_whitespace().skip(11).take(2).filter_map(|v| v.parse().ok()).collect();
    ticks.iter().sum::<f64>() / 100.0
}
