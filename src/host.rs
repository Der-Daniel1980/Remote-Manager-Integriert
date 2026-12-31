//! Diesen PC freigeben (docs/KERN.md): Andere verbinden sich mit einem normalen RustDesk hierher, ohne dass hier eines installiert ist.
//!
//! Drei Prozesse desselben Programms: Das Hauptfenster startet `--host`, solange die Freigabe an ist; der Freigabe-Prozess startet zu
//! jeder Verbindung ein kleines Fenster `--host-window` zum Annehmen, Ablehnen und Trennen. So kommt nichts von außen in den Prozess,
//! der den entsperrten Tresor hält. Sie reden zeilenweise (JSON) über Standardein- und -ausgabe. Endet das Hauptfenster, schließt sich
//! dessen Ende der Leitung, und die Freigabe hört auf.

use crate::session::SessionServer;
use serde_json::{Value, json};
use std::io::{BufRead, BufReader, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::Duration;

/// Schalter für den Freigabe-Prozess
pub const SWITCH: &str = "--host";
/// Schalter für das Fenster zu einer Verbindung
pub const WINDOW_SWITCH: &str = "--host-window";

/// Name des Kerns beim Freigeben, bestimmt dessen Datenordner (eigene ID und eigene Schlüssel). Ein anderer als beim Sitzungsfenster,
/// damit sich die Prozesse nicht gegenseitig die Einstellungen überschreiben.
pub const CORE_NAME: &str = "RemoteManagerIntegriertFreigabe";

/// Meldung des Freigabe-Prozesses
#[derive(Clone, PartialEq, Eq)]
pub enum Event {
    Id(String),
    Password(String),
    Online(bool),
    Peer(Peer),
    Gone(i32),
    Error(String),
}

/// Wer sich verbinden möchte oder verbunden ist; Name und ID nennt die Gegenseite selbst
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Peer {
    pub conn: i32,
    pub id: String,
    pub name: String,
    pub accepted: bool,
}

/// Steuerzeichen und unsichtbare Zeichen, auch solche, die die Schreibrichtung ändern
pub fn hidden(c: char) -> bool {
    c.is_control()
        || matches!(c, '\u{ad}' | '\u{61c}' | '\u{115f}' | '\u{1160}' | '\u{180e}' | '\u{3164}' | '\u{fe00}'..='\u{fe0f}' | '\u{ffa0}' | '\u{e0000}'..='\u{e0fff}')
        || matches!(c, '\u{200b}'..='\u{200f}' | '\u{2028}'..='\u{202e}' | '\u{2060}'..='\u{206f}' | '\u{feff}')
}

/// Text von außen: eine Zeile, begrenzte Länge, keine Steuerzeichen (auch keine, die die Schreibrichtung ändern)
pub fn plain(text: &str) -> String {
    let t: String = text.chars().filter(|c| !hidden(*c)).take(60).collect();
    t.trim().to_string()
}

impl Peer {
    fn json(&self) -> Value {
        json!({ "conn": self.conn, "id": self.id, "name": self.name, "accepted": self.accepted })
    }
    fn from(v: &Value) -> Option<Peer> {
        let t = |k: &str| plain(v[k].as_str().unwrap_or_default());
        Some(Peer { conn: v["conn"].as_i64()?.try_into().ok()?, id: t("id"), name: t("name"), accepted: v["accepted"] == true })
    }
    pub fn to_line(&self) -> String {
        self.json().to_string()
    }
    pub fn from_line(line: &str) -> Option<Peer> {
        Peer::from(&serde_json::from_str(line).ok()?)
    }
    /// Name, sonst die ID
    pub fn title(&self) -> &str {
        [&self.name, &self.id].into_iter().find(|t| !t.is_empty()).map_or("Unbekannt", |t| t)
    }
}

impl Event {
    pub fn to_line(&self) -> String {
        match self {
            Event::Id(v) => json!({ "id": v }),
            Event::Password(v) => json!({ "password": v }),
            Event::Online(v) => json!({ "online": v }),
            Event::Peer(p) => json!({ "peer": p.json() }),
            Event::Gone(v) => json!({ "gone": v }),
            Event::Error(v) => json!({ "error": v }),
        }
        .to_string()
    }
    pub fn from_line(line: &str) -> Option<Event> {
        let v: Value = serde_json::from_str(line).ok()?;
        let (key, v) = v.as_object()?.iter().next()?;
        let text = || v.as_str().map(String::from);
        Some(match key.as_str() {
            "id" => Event::Id(text()?),
            "password" => Event::Password(text()?),
            "online" => Event::Online(v.as_bool()?),
            "peer" => Event::Peer(Peer::from(v)?),
            "gone" => Event::Gone(v.as_i64()?.try_into().ok()?),
            "error" => Event::Error(text()?),
            _ => return None,
        })
    }
}

/// Auftrag an den Freigabe-Prozess (die erste Zeile sind die Serverangaben)
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Order {
    NewPassword,
    Close(i32),
}

impl Order {
    fn to_line(self) -> String {
        match self {
            Order::NewPassword => json!({ "new_password": true }),
            Order::Close(conn) => json!({ "close": conn }),
        }
        .to_string()
    }
    pub fn from_line(line: &str) -> Option<Order> {
        let v: Value = serde_json::from_str(line).ok()?;
        if v["new_password"] == true {
            return Some(Order::NewPassword);
        }
        Some(Order::Close(v["close"].as_i64()?.try_into().ok()?))
    }
}

pub fn server_line(s: &SessionServer) -> String {
    json!({ "address": s.address, "relay": s.relay, "key": s.key }).to_string()
}
pub fn server_from_line(line: &str) -> Option<SessionServer> {
    let v: Value = serde_json::from_str(line).ok()?;
    let t = |k: &str| v[k].as_str().unwrap_or_default().to_string();
    let s = SessionServer { address: t("address"), relay: t("relay"), key: t("key"), always_relay: false }.check().ok()?;
    s.is_set().then_some(s)
}

// ---------------- Schalter ----------------

/// Ein oder aus gilt nur für diesen PC. Im Tresor stünde es falsch: Der wird zwischen mehreren PCs abgeglichen, und dann gäbe jeder
/// davon sich frei.
fn marker(dir: &Path) -> PathBuf {
    dir.join("freigabe-an")
}
pub fn enabled_in(dir: &Path) -> bool {
    marker(dir).is_file()
}
pub fn set_enabled_in(dir: &Path, on: bool) -> std::io::Result<()> {
    if on {
        return std::fs::write(marker(dir), "");
    }
    match std::fs::remove_file(marker(dir)) {
        Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(e),
        _ => Ok(()),
    }
}

// ---------------- Seite des Hauptfensters ----------------

/// Stand der Freigabe
#[derive(Clone, Default)]
pub struct State {
    pub id: String,
    pub password: String,
    pub online: bool,
    pub peers: Vec<Peer>,
    /// Grund, warum es nicht (mehr) läuft
    pub error: String,
    pub ended: bool,
}

impl State {
    fn take(&mut self, e: Event) {
        match e {
            Event::Id(v) => self.id = v,
            Event::Password(v) => self.password = v,
            Event::Online(v) => self.online = v,
            Event::Peer(p) => match self.peers.iter_mut().find(|q| q.conn == p.conn) {
                Some(q) => *q = p,
                None => self.peers.push(p),
            },
            Event::Gone(conn) => self.peers.retain(|p| p.conn != conn),
            Event::Error(v) => self.error = v,
        }
    }
}

/// Laufende Freigabe; mit dem Wert endet auch sie
pub struct Host {
    input: Option<ChildStdin>,
    child: Arc<Mutex<Child>>,
    state: Arc<Mutex<State>>,
    pub server: SessionServer,
}

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

impl Host {
    /// `wake` wird nach jeder Änderung aufgerufen
    pub fn start(server: &SessionServer, wake: impl Fn() + Send + 'static) -> Result<Host, String> {
        Self::start_with(&crate::paths::sibling_exe("remote-manager-integriert"), server, wake)
    }

    pub fn start_with(exe: &Path, server: &SessionServer, wake: impl Fn() + Send + 'static) -> Result<Host, String> {
        if !server.is_set() {
            return Err("Dafür ist noch kein RustDesk-Server eingetragen. Bitte unter „Einstellungen → RustDesk“ ID-Server und Schlüssel angeben.".into());
        }
        let fail = |e: std::io::Error| format!("Die Freigabe konnte nicht gestartet werden: {e}");
        let mut child = Command::new(exe).arg(SWITCH).stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::null()).spawn().map_err(fail)?;
        let (input, output) = (child.stdin.take(), child.stdout.take());
        let state = Arc::new(Mutex::new(State::default()));
        let mut host = Host { input, child: Arc::new(Mutex::new(child)), state: state.clone(), server: server.clone() };
        host.write(&server_line(server)).map_err(fail)?;
        std::thread::spawn(move || {
            for line in BufReader::new(output.expect("Ausgabe umgeleitet")).lines().map_while(Result::ok) {
                if let Some(e) = Event::from_line(&line) {
                    lock(&state).take(e);
                    wake();
                }
            }
            let mut s = lock(&state);
            let error = if s.error.is_empty() { "Die Freigabe ist unerwartet beendet worden.".into() } else { std::mem::take(&mut s.error) };
            *s = State { error, ended: true, ..Default::default() };
            drop(s);
            wake();
        });
        Ok(host)
    }

    fn write(&mut self, line: &str) -> std::io::Result<()> {
        let Some(i) = &mut self.input else { return Ok(()) };
        i.write_all(format!("{line}\n").as_bytes())?;
        i.flush()
    }

    /// Ist der Prozess weg, steht der Grund schon in `state`
    pub fn pid(&self) -> u32 {
        lock(&self.child).id()
    }

    pub fn send(&mut self, order: Order) {
        let _ = self.write(&order.to_line());
    }

    pub fn state(&self) -> State {
        lock(&self.state).clone()
    }
}

impl Drop for Host {
    fn drop(&mut self) {
        // Ende der Eingabe heißt: Verbindungen trennen und aufhören. Das dauert einen Moment; wer hängt, wird beendet.
        self.input = None;
        let child = self.child.clone();
        std::thread::spawn(move || {
            for _ in 0..40 {
                if !matches!(lock(&child).try_wait(), Ok(None)) {
                    return;
                }
                std::thread::sleep(Duration::from_millis(100));
            }
            let mut c = lock(&child);
            let _ = c.kill();
            let _ = c.wait();
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn server() -> SessionServer {
        SessionServer { address: "rd.example".into(), key: "AAECAwQFBgcICQoLDA0ODxAREhMUFRYXGBkaGxwdHh8=".into(), ..Default::default() }
    }

    #[test]
    fn lines_round_trip() {
        let peer = Peer { conn: 7, id: "123456789".into(), name: "Pult \"1\" ä".into(), accepted: true };
        for e in [Event::Id("1".into()), Event::Password("a\"b".into()), Event::Online(true), Event::Peer(peer.clone()), Event::Gone(7), Event::Error("x\ny".into())] {
            let line = e.to_line();
            assert!(!line.contains('\n'));
            assert!(Event::from_line(&line) == Some(e), "{line}");
        }
        assert_eq!(Peer::from_line(&peer.to_line()), Some(peer));
        for o in [Order::NewPassword, Order::Close(7)] {
            assert_eq!(Order::from_line(&o.to_line()), Some(o));
        }
        assert_eq!(server_from_line(&server_line(&server())), Some(server()));
        for bad in ["", "x", "{}", "[]", "{\"gone\":\"a\"}", "{\"close\":99999999999}"] {
            assert!(Event::from_line(bad).is_none() && Order::from_line(bad).is_none() && server_from_line(bad).is_none(), "{bad}");
        }
        assert!(server_from_line(&server_line(&SessionServer { address: "rs-ny.rustdesk.com".into(), ..server() })).is_none());
    }

    #[test]
    fn names_from_outside_are_plain() {
        assert_eq!(plain(" a\nb\u{202e}c\u{200b} "), "abc");
        assert_eq!(plain(&"x".repeat(500)).len(), 60);
        assert_eq!(Peer { id: "123".into(), ..Default::default() }.title(), "123");
        assert_eq!(Peer::default().title(), "Unbekannt");
    }

    #[test]
    fn state_follows_the_events() {
        let mut s = State::default();
        let p = Peer { conn: 1, id: "123".into(), ..Default::default() };
        s.take(Event::Peer(p.clone()));
        s.take(Event::Peer(Peer { conn: 2, ..p.clone() }));
        s.take(Event::Peer(Peer { accepted: true, ..p }));
        assert_eq!(s.peers.iter().map(|p| (p.conn, p.accepted)).collect::<Vec<_>>(), [(1, true), (2, false)]);
        s.take(Event::Gone(1));
        assert_eq!(s.peers.len(), 1);
    }

    #[test]
    fn off_until_switched_on() {
        let dir = std::env::temp_dir().join(format!("rm-freigabe-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        assert!(!enabled_in(&dir));
        set_enabled_in(&dir, false).unwrap();
        set_enabled_in(&dir, true).unwrap();
        assert!(enabled_in(&dir));
        set_enabled_in(&dir, false).unwrap();
        assert!(!enabled_in(&dir));
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn needs_a_server() {
        assert!(Host::start(&SessionServer::default(), || ()).err().unwrap().contains("Einstellungen → RustDesk"));
    }

    /// Angaben gehen über die Eingabe, Meldungen kommen an, und mit dem Wert endet der Prozess
    #[cfg(unix)]
    #[test]
    fn talks_to_the_process() {
        use std::os::unix::fs::PermissionsExt;
        let dir = std::env::temp_dir().join(format!("rm-host-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let exe = dir.join("prog");
        let script = format!("#!/bin/sh\nread a; echo \"$1 $a\" > {0}/an\necho '{{\"id\":\"1234567890\"}}'\nread b; echo \"$b\" >> {0}/an\ncat >/dev/null; echo aus >> {0}/an\n", dir.display());
        std::fs::write(&exe, script).unwrap();
        std::fs::set_permissions(&exe, std::fs::Permissions::from_mode(0o700)).unwrap();
        // eben geschriebene Programme lassen sich kurz nicht starten, solange ein anderer Test gerade einen Prozess abspaltet
        let mut host = (0..50).find_map(|_| Host::start_with(&exe, &server(), || ()).ok().or_else(|| { std::thread::sleep(Duration::from_millis(20)); None })).unwrap();
        let wait = |done: &dyn Fn() -> bool| (0..100).any(|_| done() || { std::thread::sleep(Duration::from_millis(50)); false });
        assert!(wait(&|| host.state().id == "1234567890"));
        host.send(Order::Close(3));
        let text = || std::fs::read_to_string(dir.join("an")).unwrap_or_default();
        assert!(wait(&|| text().contains("\"close\":3")));
        assert!(text().starts_with("--host {") && text().contains("rd.example"));
        drop(host);
        assert!(wait(&|| text().ends_with("aus\n")));
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
