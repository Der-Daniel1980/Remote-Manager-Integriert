//! Eingebaute RustDesk-Sitzung (docs/KERN.md): Serverangaben prüfen und das Sitzungsfenster als eigenen Prozess dieses Programms
//! starten (`remote-manager-integriert --session`). Eigener Prozess, damit die Bilddaten einer fremden Gegenstelle nie in dem
//! Prozess ankommen, der den entsperrten Tresor hält – und damit Sitzungen offen bleiben, wenn das Hauptfenster geschlossen wird.
//! Die Angaben, auch ein im Tresor gespeichertes Kennwort, gehen über die Standardeingabe, nie über die Befehlszeile.

use crate::offen::Window;
use crate::rustdesk::Action;
use base64::{Engine, engine::general_purpose::STANDARD as B64};
use std::fs::File;
use std::io::{BufRead, BufReader, Read, Write};
use std::path::Path;
use std::process::{Command, Stdio};
use std::sync::Mutex;
use zeroize::Zeroizing;

/// Schalter, mit dem das Programm als Sitzungsfenster startet
pub const SWITCH: &str = "--session";

/// Name des Sitzungskerns: bestimmt dessen Datenordner (`%APPDATA%\RemoteManagerIntegriert\config`, unter Linux
/// `~/.config/remotemanagerintegriert`), getrennt vom installierten RustDesk
pub const CORE_NAME: &str = "RemoteManagerIntegriert";

/// Eigener RustDesk-Server für eingebaute Sitzungen (steht im Tresor)
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct SessionServer {
    /// ID-Server (hbbs): `name` oder `name:port`
    pub address: String,
    /// Relay-Server (hbbr); leer = der, den der ID-Server nennt
    pub relay: String,
    /// öffentlicher Schlüssel des Servers (Inhalt von `id_ed25519.pub`)
    pub key: String,
    pub always_relay: bool,
}

fn check_host(text: &str, what: &str) -> Result<String, String> {
    let t = text.trim();
    let bad = || format!("{what}: Bitte nur den Namen oder die IP-Adresse angeben, bei Bedarf mit Port, z. B. rustdesk.firma.example:21116.");
    let (host, port) = match t.rsplit_once(':') {
        Some((h, p)) => (h, Some(p)),
        None => (t, None),
    };
    if host.is_empty() || host.len() > 253 || !host.chars().all(|c| c.is_ascii_alphanumeric() || c == '.' || c == '-') || host.starts_with(['-', '.']) {
        return Err(bad());
    }
    if port.is_some_and(|p| p.parse::<u16>().map_or(true, |n| n == 0)) {
        return Err(bad());
    }
    // „name.“ ist derselbe Rechner wie „name“
    let lower = host.trim_end_matches('.').to_ascii_lowercase();
    if lower == "rustdesk.com" || lower.ends_with(".rustdesk.com") {
        return Err(format!("{what}: Die öffentlichen RustDesk-Server werden nicht verwendet – bitte den eigenen Server angeben."));
    }
    Ok(t.to_string())
}

impl SessionServer {
    /// Angaben prüfen und vereinheitlichen; alles leer ist erlaubt (nicht eingerichtet)
    pub fn check(&self) -> Result<SessionServer, String> {
        let (address, relay, key) = (self.address.trim(), self.relay.trim(), self.key.trim());
        if address.is_empty() && relay.is_empty() && key.is_empty() {
            return Ok(SessionServer::default());
        }
        if address.is_empty() {
            return Err("ID-Server: Die Adresse fehlt.".into());
        }
        if key.is_empty() {
            return Err("Schlüssel: Ohne den öffentlichen Schlüssel des Servers lässt sich nicht prüfen, mit wem man verbunden ist. Er steht auf dem Server in der Datei id_ed25519.pub.".into());
        }
        if B64.decode(key).ok().is_none_or(|k| k.len() != 32) {
            return Err("Schlüssel: Das ist kein RustDesk-Schlüssel. Gebraucht wird der Inhalt der Datei id_ed25519.pub (44 Zeichen, meist mit „=“ am Ende).".into());
        }
        Ok(SessionServer {
            address: check_host(address, "ID-Server")?,
            relay: if relay.is_empty() { String::new() } else { check_host(relay, "Relay-Server")? },
            key: key.into(),
            always_relay: self.always_relay,
        })
    }

    pub fn is_set(&self) -> bool {
        !self.address.is_empty() && !self.key.is_empty()
    }
}

/// Was das Fenster mit dem Gerät macht
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Kind {
    /// Bild, Maus und Tastatur
    #[default]
    Screen,
    Files,
    Terminal,
}

impl Kind {
    const ALL: [(Kind, &str); 3] = [(Kind::Screen, "screen"), (Kind::Files, "files"), (Kind::Terminal, "terminal")];

    fn name(self) -> &'static str {
        Self::ALL.iter().find(|k| k.0 == self).map_or("", |k| k.1)
    }
}

/// Was das Sitzungsfenster wissen muss. Absichtlich ohne `Debug`, damit das Kennwort in keiner Ausgabe landet
#[derive(Clone, Default, PartialEq, Eq)]
pub struct Params {
    pub kind: Kind,
    pub id: String,
    /// Name der Verbindung für die Titelzeile
    pub name: String,
    pub server: SessionServer,
    /// im Tresor gespeichertes Kennwort; leer = fragen
    pub password: Zeroizing<String>,
    /// Schlüssel des Geräts, zu dem das Kennwort gehört (Fingerabdruck); leer = im Tresor noch nicht vermerkt
    pub device_key: String,
    /// Im Tresor steht ein Kennwort, das erst auf Nachfrage kommt (Claude-Zugriff)
    pub stored: bool,
}

/// Fingerabdruck, wie ihn der Kern bildet: Hexziffern in Vierergruppen
pub fn is_device_key(key: &str) -> bool {
    (1..=200).contains(&key.len()) && key.chars().all(|c| c.is_ascii_hexdigit() || c == ' ')
}

/// Zeile, mit der das Fenster nach der Anmeldung den Schlüssel des Geräts meldet
fn device_key_line(key: &str) -> String {
    serde_json::json!({ "device-key": key }).to_string()
}

fn device_key_from(line: &str) -> Option<String> {
    let v: serde_json::Value = serde_json::from_str(line).ok()?;
    v["device-key"].as_str().filter(|k| is_device_key(k)).map(str::to_string)
}

/// Leitung vom Sitzungsfenster zum Hauptprogramm
static REPORT: Mutex<Option<File>> = Mutex::new(None);

/// Im Sitzungsfenster, ganz am Anfang: die Standardausgabe für [`report_device_key`] beiseitenehmen und durch „nichts“ ersetzen. Das Fenster
/// überlebt das Hauptprogramm, und danach bräche jedes `println!` einer Bibliothek es mit einem Fehler ab.
pub fn take_output() {
    #[cfg(unix)]
    {
        use std::os::fd::{AsFd, AsRawFd};
        let Ok(copy) = std::io::stdout().as_fd().try_clone_to_owned() else { return };
        *REPORT.lock().unwrap_or_else(|e| e.into_inner()) = Some(copy.into());
        if let Ok(null) = File::options().write(true).open("/dev/null") {
            unsafe { libc::dup2(null.as_raw_fd(), libc::STDOUT_FILENO) };
        }
    }
    #[cfg(windows)]
    {
        use std::os::windows::io::AsHandle;
        use windows_sys::Win32::System::Console::{STD_OUTPUT_HANDLE, SetStdHandle};
        let Ok(copy) = std::io::stdout().as_handle().try_clone_to_owned() else { return };
        *REPORT.lock().unwrap_or_else(|e| e.into_inner()) = Some(copy.into());
        unsafe { SetStdHandle(STD_OUTPUT_HANDLE, std::ptr::null_mut()) };
    }
}

/// Dem Hauptprogramm den Schlüssel nennen. Ist es schon beendet, liest ihn niemand mehr.
pub fn report_device_key(key: &str) {
    if let Some(out) = REPORT.lock().unwrap_or_else(|e| e.into_inner()).as_mut() {
        let _ = out.write_all(format!("{}\n", device_key_line(key)).as_bytes());
    }
}

impl Params {
    pub(crate) fn to_json(&self) -> Zeroizing<String> {
        let s = &self.server;
        let v = serde_json::json!({
            "kind": self.kind.name(), "id": self.id, "name": self.name, "address": s.address, "relay": s.relay, "key": s.key, "always_relay": s.always_relay,
            "password": self.password.as_str(), "device_key": self.device_key, "stored": self.stored
        });
        Zeroizing::new(v.to_string())
    }

    pub fn from_json(text: &str) -> Option<Params> {
        let v: serde_json::Value = serde_json::from_str(text).ok()?;
        let t = |k: &str| v[k].as_str().unwrap_or_default().to_string();
        let server = SessionServer { address: t("address"), relay: t("relay"), key: t("key"), always_relay: v["always_relay"] == true }.check().ok()?;
        // unbekannte Art: lieber gar kein Fenster als das falsche
        let kind = if v["kind"].is_null() { Kind::Screen } else { Kind::ALL.iter().find(|k| v["kind"] == k.1)?.0 };
        let p = Params { kind, id: t("id"), name: t("name"), server, password: Zeroizing::new(t("password")), device_key: t("device_key"), stored: v["stored"] == true };
        (p.server.is_set() && id_problem(&p.id).is_none() && (p.device_key.is_empty() || is_device_key(&p.device_key))).then_some(p)
    }

    /// Im Sitzungsprozess: Angaben von der Standardeingabe
    pub fn read() -> Option<Params> {
        let mut text = Zeroizing::new(String::new());
        std::io::stdin().take(64 * 1024).read_to_string(&mut text).ok()?;
        Self::from_json(&text)
    }
}

/// Der Tresor erlaubt auch IP-Adressen und `id@server` (für den installierten Client). Eingebaute Sitzungen gehen nur über den
/// eigenen Server.
pub fn id_problem(id: &str) -> Option<String> {
    let ok = (3..=32).contains(&id.len()) && id.chars().all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-') && !id.starts_with('-');
    (!ok).then(|| {
        format!("Mit „{id}“ geht keine eingebaute Sitzung: Sie braucht die RustDesk-ID (IP-Adressen und „ID@Server“ werden nicht unterstützt).\n\nÜber das Menü der Verbindung lässt sich der installierte RustDesk-Client verwenden.")
    })
}

/// Fenster dieses Programms für `action`; None = der installierte Client ist zuständig. Dateien und Terminal zu einer IP-Adresse oder
/// `id@server` gehen weiter dort, die Fernsteuerung meldet stattdessen, was fehlt.
pub fn kind_for(action: Action, host: &str) -> Option<Kind> {
    let kind = match action {
        Action::Control => return available().then_some(Kind::Screen),
        Action::Client => return None,
        Action::Files => Kind::Files,
        Action::Terminal => Kind::Terminal,
    };
    (available() && id_problem(host).is_none()).then_some(kind)
}

/// Version der eingebauten RustDesk-Quellen (steht nur in kern/STAND)
pub fn core_version() -> &'static str {
    include_str!("../kern/STAND").lines().find_map(|l| l.trim().strip_prefix("version=")).unwrap_or("?")
}

/// Ist der RustDesk-Kern in diesem Programm enthalten? (Modul `rustdesk` unter Windows und Linux auf x86_64, siehe build.rs)
pub const fn available() -> bool {
    cfg!(rustdesk_kern)
}

/// Sitzungsfenster öffnen. `learned` bekommt den Schlüssel des Geräts, sobald die Anmeldung geklappt hat (nur, wenn ein Kennwort mitging);
/// `window` gilt als offen, bis das Fenster zu ist
pub fn start(p: &Params, window: Window, learned: impl Fn(String) + Send + 'static) -> Result<(), String> {
    start_with(&crate::paths::sibling_exe("remote-manager-integriert"), p, window, learned)
}

pub fn start_with(exe: &Path, p: &Params, window: Window, learned: impl Fn(String) + Send + 'static) -> Result<(), String> {
    if let Some(e) = id_problem(&p.id) {
        return Err(e);
    }
    if !p.server.is_set() {
        return Err("Für eingebaute Sitzungen ist noch kein RustDesk-Server eingetragen.\n\nBitte unter „Einstellungen → RustDesk“ ID-Server und Schlüssel angeben.".into());
    }
    let fail = |e: std::io::Error| format!("Das Sitzungsfenster konnte nicht gestartet werden: {e}");
    let mut child = Command::new(exe).arg(SWITCH).stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::null()).spawn().map_err(fail)?;
    let sent = child.stdin.take().map(|mut s| s.write_all(p.to_json().as_bytes()));
    if let Some(Err(e)) = sent {
        let _ = child.kill();
        return Err(fail(e));
    }
    window.started(child.id());
    let output = child.stdout.take();
    std::thread::spawn(move || {
        if let Some(o) = output {
            listen(BufReader::new(o), learned);
        }
        let _ = child.wait();
        drop(window);
    });
    Ok(())
}

/// Meldungen eines Fensters bis zu seinem Ende. Überlanges wird stückweise verworfen: Es verarbeitet Daten eines fremden Geräts.
fn listen(mut from: impl BufRead, learned: impl Fn(String)) {
    let mut line = Vec::new();
    loop {
        line.clear();
        match (&mut from).take(1024).read_until(b'\n', &mut line) {
            Ok(n) if n > 0 => {}
            _ => return,
        }
        if let Some(key) = std::str::from_utf8(&line).ok().and_then(device_key_from) {
            learned(key);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const KEY: &str = "AAECAwQFBgcICQoLDA0ODxAREhMUFRYXGBkaGxwdHh8=";

    fn server(address: &str, relay: &str, key: &str) -> SessionServer {
        SessionServer { address: address.into(), relay: relay.into(), key: key.into(), always_relay: false }
    }

    #[test]
    fn server_is_checked() {
        assert_eq!(server(" ", "", "").check().unwrap(), SessionServer::default());
        assert_eq!(server(" rd.example ", " rd.example:21117 ", &format!(" {KEY}\n")).check().unwrap(), server("rd.example", "rd.example:21117", KEY));
        assert!(server("192.0.2.1:21116", "", KEY).check().unwrap().is_set());
        for (a, r, k, wanted) in [
            ("", "", KEY, "Adresse fehlt"),
            ("rd.example", "", "", "öffentlichen Schlüssel"),
            ("rd.example", "", "abc", "kein RustDesk-Schlüssel"),
            ("https://rd.example", "", KEY, "ID-Server"),
            ("rd.example:0", "", KEY, "ID-Server"),
            ("rd.example", "a b", KEY, "Relay-Server"),
            ("rs-ny.rustdesk.com", "", KEY, "öffentlichen RustDesk-Server"),
            ("RustDesk.com:21116", "", KEY, "öffentlichen RustDesk-Server"),
            ("rs-ny.rustdesk.com.", "", KEY, "öffentlichen RustDesk-Server"),
            ("rd.example", "rustdesk.com.:21117", KEY, "öffentlichen RustDesk-Server"),
        ] {
            let e = server(a, r, k).check().unwrap_err();
            assert!(e.contains(wanted), "{a} {r}: {e}");
        }
    }

    #[test]
    fn params_round_trip() {
        let mut s = server("rd.example", "", KEY);
        s.always_relay = true;
        let p = Params { kind: Kind::Screen, id: "123456789".into(), name: "Kasse „1“ \\ \"x\"".into(), server: s, password: " \"ä\\ ".to_string().into(), device_key: "00ff 12ab".into(), stored: true };
        for (kind, _) in Kind::ALL {
            let p = Params { kind, ..p.clone() };
            assert!(Params::from_json(&p.to_json()).unwrap() == p);
        }
        assert!(Params::from_json(&p.to_json().replace("\"kind\":\"screen\",", "")).unwrap() == p);
        assert!(Params::from_json(&p.to_json().replace("\"screen\"", "\"tunnel\"")).is_none());
        for id in ["", "12", "1@public", "10.0.0.1", "-abc", "123456789/r"] {
            assert!(Params::from_json(&Params { id: id.into(), ..p.clone() }.to_json()).is_none(), "{id}");
        }
        assert!(Params::from_json(&Params { server: SessionServer::default(), ..p }.to_json()).is_none());
        assert!(Params::from_json(&Params { device_key: "x\ny".into(), server: server("rd.example", "", KEY), id: "123456789".into(), ..Default::default() }.to_json()).is_none());
        assert!(Params::from_json("{}").is_none() && Params::from_json("x").is_none());
    }

    #[cfg(rustdesk_kern)]
    #[test]
    fn own_windows_wherever_possible() {
        assert_eq!(kind_for(Action::Control, "123456789"), Some(Kind::Screen));
        assert_eq!(kind_for(Action::Files, "123456789"), Some(Kind::Files));
        assert_eq!(kind_for(Action::Terminal, "werkstatt-1"), Some(Kind::Terminal));
        for host in ["10.0.0.1", "123456789@rd.example"] {
            assert_eq!((kind_for(Action::Files, host), kind_for(Action::Terminal, host)), (None, None), "{host}");
            assert_eq!(kind_for(Action::Control, host), Some(Kind::Screen), "sagt dann, was fehlt");
        }
        assert_eq!(kind_for(Action::Client, "123456789"), None, "ausdrücklich der installierte Client");
    }

    #[test]
    fn core_version_is_known() {
        assert!(core_version().split('.').count() >= 3 && core_version().starts_with(|c: char| c.is_ascii_digit()), "{}", core_version());
    }

    #[test]
    fn windows_report_only_keys() {
        let told = std::cell::RefCell::new(Vec::new());
        let text = format!("{}\nirgendwas\n{}\n{}\n{}\n", device_key_line("00ff 12ab"), device_key_line("kein Schlüssel"), "x".repeat(5000), device_key_line("aa"));
        listen(text.as_bytes(), |k| told.borrow_mut().push(k));
        assert_eq!(*told.borrow(), ["00ff 12ab", "aa"]);
    }

    /// Der Weg vom Fenster zurück, mit diesem Testprogramm als Fenster
    #[test]
    fn windows_report_through_their_own_pipe() {
        const ROLE: &str = "RM_TEST_FENSTER";
        if std::env::var_os(ROLE).is_some() {
            take_output();
            println!("Ausgabe einer Bibliothek");
            report_device_key("00ff 12ab");
            // bis das „Hauptprogramm“ weg ist; danach darf nichts mehr abbrechen
            let _ = std::io::stdin().read(&mut [0]);
            println!("Ausgabe einer Bibliothek");
            return report_device_key("00ff 12ab");
        }
        let mut child = Command::new(std::env::current_exe().unwrap())
            .args(["--exact", "session::tests::windows_report_through_their_own_pipe", "--nocapture"])
            .env(ROLE, "1")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .unwrap();
        let mut out = BufReader::new(child.stdout.take().unwrap());
        let mut seen = String::new();
        while !seen.contains("device-key") {
            assert!(out.read_line(&mut seen).unwrap() > 0, "{seen}");
        }
        assert!(!seen.contains("Bibliothek"), "{seen}");
        assert_eq!(seen.lines().last().and_then(device_key_from).as_deref(), Some("00ff 12ab"));
        drop(out);
        drop(child.stdin.take());
        assert!(child.wait().unwrap().success());
    }

    #[test]
    fn start_needs_a_server() {
        let p = Params { id: "123456789".into(), ..Default::default() };
        assert!(start(&p, crate::offen::Open::default().enter("", Action::Control), |_| {}).unwrap_err().contains("Einstellungen → RustDesk"));
        let p = Params { id: "10.0.0.1".into(), server: server("rd.example", "", KEY), ..Default::default() };
        assert!(start(&p, crate::offen::Open::default().enter("", Action::Control), |_| {}).unwrap_err().contains("installierte RustDesk-Client"));
    }
}
