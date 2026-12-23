//! Schnittstelle für unsere Oberfläche: eine Sitzung öffnen, Zustand und Bild abholen, Maus und Tastatur schicken.
//!
//! Nur diese Datei kennt beide Seiten. Ändert RustDesk seine internen Schnittstellen, wird hier angepasst – das Programm selbst
//! sieht nur, was hier `pub` ist (docs/KERN.md). Dateien und Terminal stehen in `viewer_dateien.rs` und `viewer_terminal.rs`.
use crate::client::{Data, Interface, QualityStatus};
use crate::ui_session_interface::{InvokeUiSession, Session};
use base::message_proto::{CursorData, CursorPosition, DisplayInfo, FileEntry, PeerInfo, ReadEmptyDirsResponse, SwitchDisplay, TerminalResponse, WindowsSession};
use hbb_common::config::{self, Config};
use hbb_common::log;
use hbb_common::rendezvous_proto::ConnType;
use hbb_common::tokio::sync::mpsc::UnboundedSender;
use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, RwLock};
use std::time::{Duration, Instant};

#[path = "viewer_dateien.rs"]
mod dateien;
#[path = "viewer_hintergrund.rs"]
mod hintergrund;
#[path = "viewer_terminal.rs"]
mod terminal;
pub use hintergrund::{Held, Key};
pub use dateien::{create_local_dir, delete_local, name_problem, read_local_dir, rename_local, same_name, shown_name, Entry, EntryKind, Job, JobKind, JobState, Listing, Paths, Question};
pub use terminal::{Terminal, TerminalSink};

/// Version der übernommenen RustDesk-Quellen
pub const CORE_VERSION: &str = crate::version::VERSION;

/// Steht anstelle des öffentlichen RustDesk-Servers, solange keiner eingetragen ist (`.invalid` gibt es nirgends, RFC 2606).
const NO_SERVER: &str = "kein-server.invalid";

/// Unter diesem Namen steht der Schlüssel eines Geräts in dessen Einstellungen
const KEY: &str = "eigener-geraeteschluessel";

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

// ---------- Einrichtung ----------

/// Vor allem anderen aufrufen: legt Programmname und damit Datenordner des Kerns fest (`%APPDATA%\<app>\config`,
/// unter Linux `~/.config/<app in Kleinbuchstaben>`).
/// Der Name „RustDesk“ wird abgelehnt – sonst läse und schriebe der Kern die Einstellungen des installierten Programms.
pub fn prepare(app: &str) -> Result<(), String> {
    static DONE: Mutex<Option<String>> = Mutex::new(None);
    let mut done = lock(&DONE);
    if let Some(name) = done.as_deref() {
        return if name == app { Ok(()) } else { Err(format!("Der Sitzungskern läuft schon als „{name}“.")) };
    }
    let plain = !app.is_empty() && app.chars().all(|c| c.is_ascii_alphanumeric());
    if !plain || app.to_lowercase().contains("rustdesk") {
        return Err(format!("„{app}“ ist als Name für den Sitzungskern nicht erlaubt."));
    }
    *config::APP_NAME.write().unwrap() = app.to_string();
    // Das Fenster läuft unter Linux immer über X11 (ersatz/linux.rs); sonst fragte der Kern bei jeder Gelegenheit `loginctl`
    #[cfg(target_os = "linux")]
    std::env::set_var("RUSTDESK_FORCED_DISPLAY_SERVER", "x11");
    // ohne eigenen Server nie den öffentlichen nehmen
    *config::PROD_RENDEZVOUS_SERVER.write().unwrap() = NO_SERVER.into();
    // Wege, für die der Kern fremde Server im Internet befragt
    let mut local = config::OVERWRITE_LOCAL_SETTINGS.write().unwrap();
    for k in [base::config::keys::OPTION_ENABLE_WEBRTC, base::config::keys::OPTION_ENABLE_IPV6_PUNCH, base::config::keys::OPTION_ENABLE_UDP_PUNCH] {
        local.insert(k.into(), "N".into());
    }
    drop(local);
    // erster Zugriff auf die Einstellungen: erst jetzt steht der Ordner fest
    let dir = Config::path("");
    if !dir.components().any(|c| c.as_os_str().eq_ignore_ascii_case(app)) {
        return Err(format!("Der Sitzungskern hat einen unerwarteten Datenordner: {}", dir.display()));
    }
    *done = Some(app.to_string());
    Ok(())
}

/// Ordner mit den Einstellungen des Kerns
pub fn data_dir() -> std::path::PathBuf {
    Config::path("")
}

/// Eigener RustDesk-Server. Bleibt nur im Speicher: Der Kern schreibt diese Angaben nicht in seine Dateien.
#[derive(Clone, Default, PartialEq, Eq)]
pub struct ServerConfig {
    /// ID-Server (hbbs), `name` oder `name:port`
    pub address: String,
    /// Relay-Server (hbbr); leer = der vom ID-Server genannte
    pub relay: String,
    /// öffentlicher Schlüssel des Servers (Inhalt von `id_ed25519.pub`)
    pub key: String,
    /// immer über den Relay-Server verbinden
    pub always_relay: bool,
}

/// Gilt für alle Sitzungen, die danach geöffnet werden.
pub fn set_server(server: &ServerConfig) {
    let mut s = config::OVERWRITE_SETTINGS.write().unwrap();
    for (name, value) in [
        ("custom-rendezvous-server", server.address.trim()),
        ("relay-server", server.relay.trim()),
        ("key", server.key.trim()),
        ("api-server", ""),
    ] {
        s.insert(name.into(), value.into());
    }
}

/// Nicht erlaubte IDs: Der Kern versteht auch `id@server` (fremder Server) und IP-Adressen (Verbindung ohne Server).
fn id_problem(id: &str) -> Option<String> {
    let ok = (3..=32).contains(&id.len()) && id.chars().all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-');
    (!ok).then(|| "Das ist keine gültige RustDesk-ID.".to_string())
}

// ---------- Zustand ----------

/// Was die Verbindung kann. Die Gegenstelle prüft jede Art für sich; mehr als das Verlangte lässt sie nicht zu.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Kind {
    #[default]
    Screen,
    Files,
    Terminal,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Phase {
    Connecting,
    /// Kennwort der Gegenstelle nötig
    Password { wrong: bool },
    /// Code der Zwei-Faktor-Anmeldung nötig
    SecondFactor { wrong: bool },
    /// Die Verbindung wäre nicht verschlüsselt: fortfahren? `known`: Bisher war sie es bei diesem Gerät, dann geht es nicht weiter.
    Insecure { text: String, known: bool },
    /// Am Zielgerät muss jemand zustimmen
    WaitForAccept,
    /// Am Gerät sind mehrere Benutzer angemeldet: Welche Sitzung ([`Status::sessions`])?
    ChooseSession,
    /// Angemeldet, das erste Bild fehlt noch
    WaitForImage,
    Running,
    /// Beendet; `relay` = ein Versuch über den Relay-Server könnte helfen
    Failed { title: String, text: String, relay: bool },
    Closed,
}

impl Phase {
    /// Sitzung vorbei (erneutes Verbinden möglich)?
    pub fn ended(&self) -> bool {
        matches!(self, Phase::Failed { .. } | Phase::Closed)
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Rect {
    pub x: i32,
    pub y: i32,
    pub w: i32,
    pub h: i32,
}

#[derive(Clone, Debug)]
pub struct Status {
    pub phase: Phase,
    /// Meldung neben dem Bild (z. B. Benutzerkontensteuerung wartet)
    pub notice: Option<String>,
    pub host: String,
    pub user: String,
    pub platform: String,
    pub version: String,
    /// Windows-Sitzungen am Gerät, falls es mehrere sind: Nummer und Name
    pub sessions: Vec<(u32, String)>,
    /// Gezeigter Bildschirm in den Koordinaten der Gegenstelle
    pub display: Rect,
    /// Alle Bildschirme der Gegenstelle und die Nummer des gezeigten
    pub displays: Vec<Rect>,
    pub current: usize,
    /// Der Mauszeiger ist schon im Bild enthalten
    pub cursor_embedded: bool,
    pub encrypted: Option<bool>,
    /// Der Schlüssel des Geräts ist ein anderer als bei der letzten Anmeldung ([`Viewer::accept_key`])
    pub key_changed: bool,
    pub direct: Option<bool>,
    /// Die Gegenstelle erlaubt Maus und Tastatur
    pub may_control: bool,
    /// Die Gegenstelle erlaubt die gemeinsame Zwischenablage
    pub may_clipboard: bool,
    pub delay_ms: Option<i32>,
    pub fps: Option<i32>,
    pub codec: Option<String>,
}

impl Default for Status {
    fn default() -> Self {
        Self {
            phase: Phase::Connecting,
            notice: None,
            host: String::new(),
            user: String::new(),
            platform: String::new(),
            version: String::new(),
            sessions: Vec::new(),
            display: Rect::default(),
            displays: Vec::new(),
            current: 0,
            cursor_embedded: false,
            encrypted: None,
            key_changed: false,
            direct: None,
            may_control: true,
            may_clipboard: true,
            delay_ms: None,
            fps: None,
            codec: None,
        }
    }
}

/// Ein Bild, 4 Byte je Punkt (R, G, B, A)
#[derive(Default)]
pub struct Frame {
    pub width: usize,
    pub height: usize,
    pub rgba: Vec<u8>,
}

pub struct Cursor {
    pub id: String,
    pub hot_x: i32,
    pub hot_y: i32,
    pub width: usize,
    pub height: usize,
    pub rgba: Vec<u8>,
}

type Wake = Arc<dyn Fn() + Send + Sync>;

#[derive(Default)]
struct Shared {
    status: Mutex<Status>,
    /// neuestes noch nicht abgeholtes Bild
    frame: Mutex<Option<Frame>>,
    /// zurückgegebener Puffer: spart bei jedem Bild das Anlegen mehrerer Megabyte
    spare: Mutex<Vec<u8>>,
    /// Bild kam seit dem letzten Verbindungsaufbau an
    shown: AtomicBool,
    cursors: Mutex<HashMap<String, Arc<Cursor>>>,
    cursor: Mutex<Option<Arc<Cursor>>>,
    cursor_pos: Mutex<Option<(i32, i32)>>,
    wake: RwLock<Option<Wake>>,
    /// Kanal zur laufenden Verbindung (`Session::sender`), damit Rückmeldungen gleich den nächsten Schritt anstoßen können
    sender: RwLock<Option<Arc<RwLock<Option<UnboundedSender<Data>>>>>>,
    /// Schlüssel (Fingerabdruck) des Geräts: der gemerkte und der jetzige
    keys: Mutex<(String, String)>,
    /// Der gemerkte Schlüssel stammt aus einer früheren Anmeldung oder aus dem Tresor, nicht erst aus dieser Verbindung
    proven: AtomicBool,
    files: Mutex<dateien::Files>,
    terminal: RwLock<Option<TerminalSink>>,
}

impl Shared {
    fn send(&self, data: Data) {
        let channel = self.sender.read().unwrap().clone();
        if let Some(sender) = channel.and_then(|c| c.read().unwrap().clone()) {
            sender.send(data).ok();
        }
    }
}

/// Unsere Seite von `InvokeUiSession`: merkt sich, was der Kern meldet, und weckt die Oberfläche.
#[derive(Clone, Default)]
pub struct Screen {
    s: Arc<Shared>,
}

impl Screen {
    fn wake(&self) {
        if let Some(w) = self.s.wake.read().unwrap().as_ref() {
            w();
        }
    }

    fn change(&self, f: impl FnOnce(&mut Status)) {
        f(&mut lock(&self.s.status));
        self.wake();
    }

    /// Verbindung zu Ende: Aufträge laufen nicht weiter
    fn ended(&self) {
        lock(&self.s.files).disconnected();
    }

    fn expect_key(&self, key: &str) {
        lock(&self.s.keys).0 = key.into();
        self.s.proven.store(!key.is_empty(), Ordering::SeqCst);
    }

    fn key_known(&self) -> bool {
        let keys = lock(&self.s.keys);
        self.s.proven.load(Ordering::SeqCst) && !keys.1.is_empty() && keys.0 == keys.1
    }

    fn reset(&self) {
        self.ended();
        self.s.shown.store(false, Ordering::SeqCst);
        *lock(&self.s.frame) = None;
        *lock(&self.s.cursor) = None;
        *lock(&self.s.cursor_pos) = None;
        lock(&self.s.cursors).clear();
        self.change(|s| *s = Status::default());
    }
}

impl Screen {
    /// Meldung, die das Gerät selbst schickt. Sie darf keine Eingabe eines Kennworts auslösen und muss als seine erkennbar bleiben.
    fn peer_message(&self, msgtype: &str, title: &str, text: &str) {
        let short: String = text.chars().filter(|c| !c.is_control() || *c == '\n').take(400).collect();
        let known = explain(&short);
        let text = if known == short.trim() { format!("Meldung des Geräts: {known}") } else { known };
        let ends = msgtype.contains("error") && !msgtype.starts_with("custom-") || msgtype.starts_with("restarting");
        self.change(|s| {
            if ends {
                let title = if explain(title) == title { "Meldung des Geräts".into() } else { explain(title) };
                (s.notice, s.phase) = (None, Phase::Failed { title, text, relay: false });
            } else {
                s.notice = Some(text);
            }
        });
        if ends {
            self.ended();
            // Der Kern würde sonst weiter annehmen, was das Gerät schickt, obwohl hier „beendet“ steht
            self.s.send(Data::Close);
        }
    }
}

fn timed_out(text: &str) -> bool {
    text.contains("Timeout") || text.contains("deadline has elapsed")
}

/// Zeit abgelaufen oder abgewiesen, bevor überhaupt eine Verbindung stand: Gemeint ist der Server, der Kern sagt das nicht dazu.
fn no_server(text: &str) -> bool {
    timed_out(text) || text.starts_with("Failed to connect to ")
}

const NO_ANSWER: &str = "Der RustDesk-Server antwortet nicht. Bitte Adresse, Netzwerk und Firewall prüfen.";

/// Ein Windows-Gerät lehnt Terminal und Dateien ab, solange dort niemand angemeldet ist, noch vor der Frage nach dem Kennwort.
pub const NOBODY: &str = "Am Gerät ist gerade niemand angemeldet. Terminal und Dateien gehen erst, wenn dort ein Benutzer angemeldet ist. Das Bild geht auch so; darüber kann man sich dort anmelden.";

pub const FORBIDDEN: &str = "Das ist in den Einstellungen von RustDesk am Gerät nicht erlaubt.";

/// Meldungen des Kerns, die Nutzer am ehesten sehen, in unseren Worten; alles andere übersetzt RustDesks eigene Liste.
fn explain(text: &str) -> String {
    let t = text.trim();
    let own = if t.contains("ID does not exist") {
        "Diese ID kennt der Server nicht. Bitte die ID prüfen und ob das Gerät denselben Server verwendet."
    } else if t.contains("Remote desktop is offline") {
        "Das Gerät ist zurzeit nicht am Server angemeldet. Ist es eingeschaltet und läuft RustDesk dort?"
    } else if t.contains("Key mismatch") || t.contains("key mismatch") {
        "Der Schlüssel passt nicht zum Server. Bitte den öffentlichen Schlüssel in den Einstellungen prüfen."
    } else if t.contains("Failed to connect to rendezvous server") || t.contains("Rendezvous server") {
        "Der RustDesk-Server ist nicht erreichbar. Bitte Adresse, Netzwerk und Firewall prüfen."
    } else if t.contains("Failed to connect via rendezvous server") {
        "Der Server ist erreichbar, das Gerät hat aber nicht geantwortet. Ist es eingeschaltet und läuft RustDesk dort?"
    } else if t.contains("Failed to connect to relay server") || t.contains("Failed to connect via relay server") {
        "Der Relay-Server ist nicht erreichbar. Bitte Adresse, Netzwerk und Firewall prüfen."
    } else if t.contains("Reset by the peer") || t.contains("Connection reset") {
        "Die Gegenstelle hat die Verbindung getrennt."
    } else if timed_out(t) {
        "Die Gegenstelle antwortet nicht mehr."
    } else if t.contains("Closed manually by the peer") {
        "Die Sitzung wurde an der Gegenstelle beendet."
    } else if t.contains("No active console user") {
        NOBODY
    } else if t.contains("No permission of terminal") || t.contains("No permission of file transfer") {
        FORBIDDEN
    } else if t.contains("emote terminal is not supported") {
        "Das Gerät bietet kein Terminal an. Nötig ist dort RustDesk 1.4.1 oder neuer, und das Terminal muss erlaubt sein."
    } else if t.contains("more data than announced") {
        "Das Gerät hat weit mehr geschickt als angekündigt. Die Übertragung wurde abgebrochen."
    } else if t.contains("hidden characters in file name") {
        "Eine Datei darin trägt unsichtbare Zeichen im Namen, mit denen sich die echte Dateiendung verbergen lässt. Es wurde nichts übertragen."
    } else if t.contains("incomplete download") {
        "Nicht alles ist angekommen. Bitte noch einmal übertragen."
    } else if t.contains("invalid Windows download file name") {
        "Eine Datei darin hat einen Namen, den Windows nicht erlaubt. Die Übertragung wurde abgebrochen."
    } else if t.contains("No displays") {
        "An der Gegenstelle gibt es keinen Bildschirm, der übertragen werden kann."
    } else if t.contains("Too many wrong") || t.contains("Please try 1 minute later") {
        "Zu viele falsche Kennwörter. Die Gegenstelle nimmt für kurze Zeit keine Anmeldung an."
    } else {
        ""
    };
    if !own.is_empty() {
        return own.into();
    }
    crate::client::translate(t.to_string()).replace("<br>", "\n")
}

/// Hinweis einer Gegenstelle mit Wayland; kommt vor dem ersten Bild
const CHOOSE_SCREEN: &str = "Please Select the screen to be shared(Operate on the peer side).";

fn set_displays(s: &mut Status, displays: &[DisplayInfo]) {
    s.displays = displays.iter().map(|d| Rect { x: d.x, y: d.y, w: d.width, h: d.height }).collect();
    // der gezeigte Bildschirm wurde abgezogen
    if s.current >= s.displays.len() {
        s.current = 0;
    }
}

impl InvokeUiSession for Screen {
    fn on_rgba(&self, display: usize, rgba: &mut scrap::ImageRgb) {
        // beim Umschalten kommen noch Bilder des vorigen Bildschirms an
        if display != lock(&self.s.status).current {
            return;
        }
        if rgba.w == 0 || rgba.h == 0 || rgba.raw.len() < rgba.w * rgba.h * 4 {
            return;
        }
        if !matches!(rgba.fmt, scrap::ImageFormat::ABGR) {
            // Der Kern beginnt mit BGRA. Ab dem nächsten Bild liefert er gleich RGBA, dieses eine wird hier getauscht.
            for p in rgba.raw.chunks_exact_mut(4) {
                p.swap(0, 2);
            }
            rgba.fmt = scrap::ImageFormat::ABGR;
        }
        let mut raw = std::mem::take(&mut *lock(&self.s.spare));
        std::mem::swap(&mut raw, &mut rgba.raw);
        raw.truncate(rgba.w * rgba.h * 4);
        let old = lock(&self.s.frame).replace(Frame { width: rgba.w, height: rgba.h, rgba: raw });
        if let Some(old) = old {
            *lock(&self.s.spare) = old.rgba;
        }
        if !self.s.shown.swap(true, Ordering::SeqCst) {
            let mut s = lock(&self.s.status);
            s.phase = Phase::Running;
            // Wayland: Am Gerät wurde der Bildschirm ausgewählt
            if s.notice.as_deref() == Some(explain(CHOOSE_SCREEN).as_str()) {
                s.notice = None;
            }
        }
        self.wake();
    }

    fn msgbox(&self, msgtype: &str, title: &str, text: &str, _link: &str, _retry: bool) {
        // „peer-“ steht vor Meldungen, die das Gerät schickt (kern/patches/04)
        if let Some(msgtype) = msgtype.strip_prefix("peer-") {
            return self.peer_message(msgtype, title, text);
        }
        let shown = self.s.shown.load(Ordering::SeqCst);
        let known = !lock(&self.s.keys).0.is_empty();
        self.change(|s| match msgtype {
            "input-password" => s.phase = Phase::Password { wrong: false },
            "re-input-password" => s.phase = Phase::Password { wrong: true },
            "input-2fa" => s.phase = Phase::SecondFactor { wrong: title != crate::client::REQUIRE_2FA },
            "wait-remote-accept-nook" => s.phase = Phase::WaitForAccept,
            "success" => {
                if !shown {
                    s.phase = Phase::WaitForImage;
                }
            }
            t if t.starts_with("insecure-connection") => s.phase = Phase::Insecure { text: explain(text), known },
            t if t.starts_with("custom-") || t.contains("uac") || t.contains("elevat") => s.notice = Some(explain(text)),
            t if t.contains("error") || t.starts_with("relay-hint") || t.starts_with("restarting") => {
                s.notice = None;
                let text = if s.encrypted.is_none() && no_server(text) { NO_ANSWER.into() } else { explain(text) };
                s.phase = Phase::Failed { title: explain(title), text, relay: t.starts_with("relay-hint") };
            }
            _ => s.notice = Some(explain(text)),
        });
        if lock(&self.s.status).phase.ended() {
            self.ended();
        }
    }

    fn cancel_msgbox(&self, _tag: &str) {
        self.change(|s| s.notice = None);
    }

    fn set_peer_info(&self, pi: &PeerInfo) {
        self.change(|s| {
            let short = |t: &str| shown_name(t).chars().take(80).collect::<String>();
            (s.host, s.user) = (short(&pi.hostname), short(&pi.username));
            (s.platform, s.version) = (short(&pi.platform), short(&pi.version));
            set_displays(s, &pi.displays);
            s.current = (pi.current_display.max(0) as usize).min(s.displays.len().saturating_sub(1));
        });
    }

    fn set_displays(&self, displays: &Vec<DisplayInfo>) {
        self.change(|s| set_displays(s, displays));
    }

    fn set_display(&self, x: i32, y: i32, w: i32, h: i32, cursor_embedded: bool, _scale: f64) {
        self.change(|s| {
            s.display = Rect { x, y, w, h };
            s.cursor_embedded = cursor_embedded;
        });
    }

    fn switch_display(&self, d: &SwitchDisplay) {
        self.change(|s| {
            s.current = d.display.max(0) as usize;
            s.display = Rect { x: d.x, y: d.y, w: d.width, h: d.height };
            if let Some(known) = s.displays.get_mut(d.display.max(0) as usize) {
                *known = s.display;
            }
            s.cursor_embedded = d.cursor_embedded;
        });
    }

    fn set_permission(&self, name: &str, value: bool) {
        match name {
            "keyboard" => self.change(|s| s.may_control = value),
            "clipboard" => self.change(|s| s.may_clipboard = value),
            _ => {}
        }
    }

    fn set_fingerprint(&self, fingerprint: String) {
        let mut keys = lock(&self.s.keys);
        // Auch vor der ersten Anmeldung gilt: Beim erneuten Verbinden muss es noch dasselbe Gerät sein
        if keys.0.is_empty() {
            keys.0 = std::mem::take(&mut keys.1);
        }
        keys.1 = fingerprint;
        // ohne Verschlüsselung gibt es keinen; danach fragt schon Phase::Insecure
        let changed = !keys.1.is_empty() && !keys.0.is_empty() && keys.0 != keys.1;
        drop(keys);
        self.change(|s| s.key_changed = changed);
    }

    fn key_undecided(&self) -> bool {
        lock(&self.s.status).key_changed
    }

    fn set_connection_type(&self, is_secured: bool, direct: bool, _stream_type: &str) {
        self.change(|s| {
            s.encrypted = Some(is_secured);
            s.direct = Some(direct);
        });
    }

    fn update_quality_status(&self, qs: QualityStatus) {
        // ohne wecken: Die Angaben erscheinen mit dem nächsten Bild
        let mut s = lock(&self.s.status);
        if qs.delay.is_some() {
            s.delay_ms = qs.delay;
        }
        if let Some(fps) = qs.fps.values().next() {
            s.fps = Some(*fps);
        }
        if let Some(c) = qs.codec_format {
            s.codec = Some(format!("{c:?}"));
        }
    }

    fn set_cursor_data(&self, cd: CursorData) {
        let c = Arc::new(Cursor {
            id: cd.id.to_string(),
            hot_x: cd.hotx,
            hot_y: cd.hoty,
            width: cd.width as usize,
            height: cd.height as usize,
            rgba: cd.colors.to_vec(),
        });
        let mut all = lock(&self.s.cursors);
        if all.len() >= 512 {
            all.clear();
        }
        all.insert(c.id.clone(), c.clone());
        drop(all);
        *lock(&self.s.cursor) = Some(c);
        self.wake();
    }

    fn set_cursor_id(&self, id: String) {
        if let Some(c) = lock(&self.s.cursors).get(&id).cloned() {
            *lock(&self.s.cursor) = Some(c);
        }
        self.wake();
    }

    fn set_cursor_position(&self, cp: CursorPosition) {
        *lock(&self.s.cursor_pos) = Some((cp.x, cp.y));
        self.wake();
    }

    /// Angemeldet. Dateien und Terminal warten auf kein Bild; eine nötige Auswahl der Windows-Sitzung meldet der Kern erst danach.
    fn on_connected(&self, conn_type: ConnType) {
        if matches!(conn_type, ConnType::FILE_TRANSFER | ConnType::TERMINAL) {
            self.change(|s| s.phase = Phase::Running);
        }
    }

    fn set_multiple_windows_session(&self, sessions: Vec<WindowsSession>) {
        self.change(|s| {
            s.sessions = sessions.into_iter().map(|w| (w.sid, w.name)).collect();
            s.phase = Phase::ChooseSession;
        });
    }

    fn update_folder_files(&self, id: i32, entries: &Vec<FileEntry>, path: String, _is_local: bool, _only_count: bool) {
        self.folder(id, entries, path);
    }
    fn update_empty_dirs(&self, res: ReadEmptyDirsResponse) {
        self.empty_dirs(&res);
    }
    fn job_progress(&self, id: i32, _file_num: i32, speed: f64, finished_size: f64) {
        self.progress(id, speed, finished_size);
    }
    fn job_done(&self, id: i32, _file_num: i32) {
        self.finished(id, None);
    }
    fn job_error(&self, id: i32, err: String, _file_num: i32) {
        self.finished(id, Some(err));
    }
    fn override_file_confirm(&self, id: i32, file_num: i32, to: String, is_upload: bool, is_identical: bool) {
        self.exists(id, file_num, to, is_upload, is_identical);
    }
    fn handle_terminal_response(&self, response: TerminalResponse) {
        self.terminal(response);
    }

    // ---- gibt es hier nicht: Ton, Drucken, Aufnahme, Seitenwechsel, Fortsetzen früherer Übertragungen ----
    fn set_platform_additions(&self, _data: &str) {}
    fn update_privacy_mode(&self) {}
    fn close_success(&self) {}
    fn clear_all_jobs(&self) {}
    fn new_message(&self, _msg: String) {}
    fn update_transfer_list(&self) {}
    fn load_last_job(&self, _cnt: i32, _job_json: &str, _auto_start: bool) {}
    fn confirm_delete_files(&self, _id: i32, _i: i32, _name: String) {}
    fn update_block_input_state(&self, _on: bool) {}
    fn adapt_size(&self) {}
    fn switch_back(&self, _id: &str) {}
    fn portable_service_running(&self, _running: bool) {}
    fn on_voice_call_started(&self) {}
    fn on_voice_call_closed(&self, _reason: &str) {}
    fn on_voice_call_waiting(&self) {}
    fn on_voice_call_incoming(&self) {}
    fn get_rgba(&self, _display: usize) -> *const u8 {
        std::ptr::null()
    }
    fn next_rgba(&self, _display: usize) {}
    fn set_current_display(&self, _disp_idx: i32) {}
    fn update_record_status(&self, _start: bool) {}
    fn printer_request(&self, _id: i32, _path: String) {}
    fn handle_screenshot_resp(&self, _sid: String, _msg: String) {}
}

// ---------- Sitzung ----------

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Button {
    Left,
    Right,
    Middle,
    Back,
    Forward,
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Mouse {
    Move,
    Down(Button),
    Up(Button),
    /// Rasten des Mausrads (positiv = nach oben / nach links wie bei RustDesk)
    Wheel { dx: i32, dy: i32 },
}

/// Gedrückte Umschalttasten für Mausereignisse
#[derive(Clone, Copy, Default)]
pub struct Modifiers {
    pub alt: bool,
    pub ctrl: bool,
    pub shift: bool,
}

/// Mausereignis, wie der Kern es verschickt: Art und Taste, dazu Stelle oder Rasten
fn mouse_mask(event: Mouse, x: i32, y: i32) -> (i32, i32, i32) {
    let button = |b: Button| match b {
        Button::Left => 1,
        Button::Right => 2,
        Button::Middle => 4,
        Button::Back => 8,
        Button::Forward => 16,
    };
    match event {
        Mouse::Move => (0, x, y),
        Mouse::Down(b) => (1 | button(b) << 3, x, y),
        Mouse::Up(b) => (2 | button(b) << 3, x, y),
        Mouse::Wheel { dx, dy } => (3, dx, dy),
    }
}

pub struct Viewer {
    session: Session<Screen>,
    kind: Kind,
    id: String,
    keys: bool,
}

impl Viewer {
    /// Verbindung öffnen. `key`: Schlüssel, den das Gerät haben muss (Fingerabdruck, leer = der auf diesem PC gemerkte). `wake` wird aus Threads
    /// des Kerns gerufen, sobald sich etwas geändert hat.
    pub fn connect(kind: Kind, id: &str, always_relay: bool, key: &str, wake: impl Fn() + Send + Sync + 'static) -> Result<Self, String> {
        Self::open(kind, id, always_relay, key, Arc::new(wake), true)
    }

    /// `keyboard`: den Tastaturhaken einrichten
    fn open(kind: Kind, id: &str, always_relay: bool, key: &str, wake: Wake, keyboard: bool) -> Result<Self, String> {
        if config::PROD_RENDEZVOUS_SERVER.read().unwrap().as_str() != NO_SERVER {
            return Err("Der Sitzungskern ist nicht eingerichtet.".into());
        }
        if Config::get_option("custom-rendezvous-server").is_empty() || Config::get_option("key").is_empty() {
            return Err("Es ist noch kein eigener RustDesk-Server mit Schlüssel eingetragen.".into());
        }
        if let Some(p) = id_problem(id) {
            return Err(p);
        }
        let session: Session<Screen> = Session {
            server_keyboard_enabled: Arc::new(RwLock::new(true)),
            server_file_transfer_enabled: Arc::new(RwLock::new(true)),
            server_clipboard_enabled: Arc::new(RwLock::new(true)),
            ..Default::default()
        };
        *session.ui_handler.s.wake.write().unwrap() = Some(wake.clone());
        *session.ui_handler.s.sender.write().unwrap() = Some(session.sender.clone());
        let conn_type = match kind {
            Kind::Screen => ConnType::DEFAULT_CONN,
            Kind::Files => ConnType::FILE_TRANSFER,
            Kind::Terminal => ConnType::TERMINAL,
        };
        if kind == Kind::Screen && keyboard {
            grab::prepare(wake);
        }
        {
            let mut lc = session.lc.write().unwrap();
            // Der Kern merkt sich je Gerät, dass er über Relay gehen soll, und täte das auch noch, wenn es hier längst abgeschaltet ist
            let mut known = config::PeerConfig::load(id);
            if known.options.remove("force-always-relay").is_some() {
                known.store(id);
            }
            session.ui_handler.expect_key(if key.is_empty() { known.options.get(KEY).map_or("", String::as_str) } else { key });
            lc.initialize(id.to_string(), conn_type, None, always_relay, None, None, None, "");
            // Ton und Dateien über die Zwischenablage gibt es noch nicht: der Gegenstelle gleich bei der Anmeldung sagen.
            // „disable-clipboard“ bleibt, wie es für dieses Gerät zuletzt gewählt war (Vorgabe: gemeinsam).
            for (option, wanted) in [("disable-audio", true), (config::keys::OPTION_ENABLE_FILE_COPY_PASTE, false)] {
                if kind == Kind::Screen && lc.get_toggle_option(option) != wanted {
                    lc.toggle_option(option.into());
                }
            }
        }
        session.reconnect(false);
        Ok(Self { session, kind, id: id.to_string(), keys: false })
    }

    pub fn id(&self) -> &str {
        &self.id
    }

    fn shared(&self) -> &Shared {
        &self.session.ui_handler.s
    }

    pub fn status(&self) -> Status {
        lock(&self.shared().status).clone()
    }

    /// Neuestes Bild, falls seit dem letzten Aufruf eines kam. Den Puffer danach mit [`Self::recycle`] zurückgeben.
    pub fn take_frame(&self) -> Option<Frame> {
        lock(&self.shared().frame).take()
    }

    pub fn recycle(&self, frame: Frame) {
        let mut spare = lock(&self.shared().spare);
        if spare.capacity() < frame.rgba.capacity() {
            *spare = frame.rgba;
        }
    }

    pub fn cursor(&self) -> Option<Arc<Cursor>> {
        lock(&self.shared().cursor).clone()
    }

    /// Zeiger der Gegenstelle, wenn er dort bewegt wurde
    pub fn cursor_pos(&self) -> Option<(i32, i32)> {
        *lock(&self.shared().cursor_pos)
    }

    /// Fingerabdrücke des Geräteschlüssels: der gemerkte und der jetzige
    pub fn key_fingerprints(&self) -> (String, String) {
        lock(&self.shared().keys).clone()
    }

    /// Ist es das Gerät, mit dem man schon früher verbunden war? Nur dann darf ein gespeichertes Kennwort von selbst hinaus.
    pub fn key_known(&self) -> bool {
        self.session.ui_handler.key_known()
    }

    /// Der andere Schlüssel ([`Status::key_changed`]) gehört zum Gerät. Bis dahin wartet die Verbindung.
    pub fn accept_key(&self) {
        let mut keys = lock(&self.shared().keys);
        keys.0 = keys.1.clone();
        drop(keys);
        // Das Kennwort der letzten Anmeldung galt dem alten Gerät: neu fragen statt von selbst schicken
        self.session.lc.write().unwrap().forget_password();
        self.session.ui_handler.change(|s| s.key_changed = false);
        self.session.continue_insecure_connection(true);
    }

    /// Schlüssel des Geräts merken. Ruft die Oberfläche, sobald die Anmeldung geklappt hat ([`Phase::Running`]).
    pub fn remember_key(&self) {
        let mut keys = lock(&self.shared().keys);
        let mut lc = self.session.lc.write().unwrap();
        if !keys.1.is_empty() && !lock(&self.shared().status).key_changed && lc.get_option(KEY) != keys.1 {
            lc.set_option(KEY.into(), keys.1.clone());
            keys.0 = keys.1.clone();
        }
        if !keys.1.is_empty() && keys.0 == keys.1 {
            self.shared().proven.store(true, Ordering::SeqCst);
        }
    }

    /// Kennwort schicken. Es wird nur mit dem Zufallswert der Gegenstelle gehasht übertragen und nirgends gespeichert.
    pub fn login(&self, password: &str) {
        if lock(&self.shared().status).key_changed {
            return;
        }
        self.session.ui_handler.change(|s| s.phase = Phase::Connecting);
        self.session.login(String::new(), String::new(), password.to_string(), false);
    }

    pub fn send_code(&self, code: &str) {
        self.session.ui_handler.change(|s| s.phase = Phase::Connecting);
        self.session.send2fa(code.trim().to_string(), false);
    }

    /// Antwort auf [`Phase::Insecure`]
    pub fn accept_insecure(&self, yes: bool) {
        let yes = yes && lock(&self.shared().keys).0.is_empty();
        self.session.ui_handler.change(|s| s.phase = if yes { Phase::Connecting } else { Phase::Closed });
        self.session.continue_insecure_connection(yes);
    }

    /// Antwort auf [`Phase::ChooseSession`]. Bei einer anderen als der jetzigen trennt das Gerät und erwartet eine neue Verbindung.
    pub fn choose_session(&self, number: u32) {
        let phase = if self.kind == Kind::Screen { Phase::WaitForImage } else { Phase::Running };
        self.session.ui_handler.change(|s| s.phase = phase);
        self.session.send_selected_session_id(number.to_string());
    }

    pub fn reconnect(&mut self, relay: bool) {
        self.keyboard(false);
        self.session.ui_handler.reset();
        // die Gegenstelle nennt nach der Anmeldung nur, was sie verbietet
        for allowed in [&self.session.server_keyboard_enabled, &self.session.server_clipboard_enabled, &self.session.server_file_transfer_enabled] {
            *allowed.write().unwrap() = true;
        }
        // Der Kern startet das Mitlesen der Zwischenablage nur, wenn es nicht schon läuft. Endet die alte Verbindung erst nach dem Aufbau der
        // neuen, liefe es weiter – mit dem Kanal der alten, und Kopiertes käme nie an. (Name: Client::CLIENT_CLIPBOARD_NAME)
        crate::clipboard::clipboard_listener::unsubscribe("client-clipboard");
        self.session.reconnect(relay);
    }

    pub fn close(&mut self) {
        self.keyboard(false);
        if self.kind == Kind::Terminal {
            self.end_terminal();
        }
        self.session.close();
        self.session.ui_handler.ended();
        self.session.ui_handler.change(|s| s.phase = Phase::Closed);
    }

    /// Anderen Bildschirm der Gegenstelle zeigen (Nummer in [`Status::displays`])
    pub fn show_display(&self, number: usize) {
        let mut known = false;
        self.session.ui_handler.change(|s| {
            if let Some(d) = s.displays.get(number) {
                (s.display, s.current, known) = (*d, number, true);
            }
        });
        if known {
            self.session.switch_display(number as i32);
        }
    }

    /// Koordinaten der Gegenstelle ([`Status::display`] enthält den Ursprung)
    pub fn mouse(&self, event: Mouse, x: i32, y: i32, m: Modifiers) {
        let (mask, x, y) = mouse_mask(event, x, y);
        self.session.send_mouse(mask, x, y, m.alt, m.ctrl, m.shift, false);
    }

    /// Tastatur an die Gegenstelle geben (auch Windows-Taste und Alt+Tab) oder wieder freigeben. Nur einschalten, während
    /// unser Fenster vorn ist; ein Wächter gibt sie frei, sobald ein anderes Fenster nach vorn kommt.
    pub fn keyboard(&mut self, on: bool) {
        let ours = grab::active(self.session_number());
        if on == ours && on == self.keys {
            return;
        }
        // Unabhängig davon, was die Oberfläche glaubt: nie, wenn ein fremdes Fenster vorn ist. Und erst, wenn der Haken sitzt –
        // vorher gingen Alt+F4 und andere Tasten an unser Fenster statt an die Gegenstelle.
        if on && !(grab::ready() && grab::front_is_ours()) {
            return;
        }
        if on {
            grab::take(self.session.clone(), self.session_number());
        } else if ours {
            grab::release(&self.session, self.session_number());
        }
        self.keys = on;
    }

    /// Hat diese Sitzung gerade die Tastatur?
    pub fn has_keyboard(&self) -> bool {
        grab::active(self.session_number())
    }

    fn session_number(&self) -> u64 {
        self.session.lc.read().unwrap().session_id
    }

    /// Ist die gemeinsame Zwischenablage (Text und Bilder, keine Dateien) für dieses Gerät eingeschaltet?
    pub fn clipboard(&self) -> bool {
        !self.session.get_toggle_option("disable-clipboard".into())
    }

    /// Gemeinsame Zwischenablage ein- oder ausschalten; der Kern merkt es sich je Gerät. Beim Einschalten geht der jetzige Inhalt
    /// gleich mit – beim Verbinden dagegen nicht.
    pub fn set_clipboard(&self, on: bool) {
        if on == self.clipboard() {
            return;
        }
        self.session.toggle_option("disable-clipboard".into());
        if !on || !self.session.is_text_clipboard_required() {
            return;
        }
        let Some(peer) = self.session.lc.read().unwrap().peer_info.clone() else { return };
        let session = self.session.clone();
        // Windows lässt die Zwischenablage manchmal warten – nicht im Zeichen-Thread
        std::thread::spawn(move || {
            if let Some(msg) = crate::clipboard::get_current_clipboard_msg(&peer.version, &peer.platform, crate::clipboard::ClipboardSide::Client) {
                if session.is_text_clipboard_required() {
                    session.send(Data::Message(msg));
                }
            }
        });
    }

    /// Text aus der Zwischenablage schicken, auch wenn er als geheim gekennzeichnet ist – das lässt der laufende Abgleich aus.
    /// Nur auf ausdrücklichen Wunsch rufen.
    pub fn send_clipboard_text(&self) -> Result<(), String> {
        let text = arboard::Clipboard::new().and_then(|mut c| c.get_text()).map_err(|_| "In der Zwischenablage ist kein Text.".to_string())?;
        if !self.session.is_text_clipboard_required() {
            return Err("Die gemeinsame Zwischenablage ist aus oder am Gerät nicht erlaubt.".into());
        }
        let mut msg = base::message_proto::Message::new();
        msg.set_clipboard(base::message_proto::Clipboard { content: text.into_bytes().into(), ..Default::default() });
        self.session.send(Data::Message(msg));
        Ok(())
    }

    pub fn ctrl_alt_del(&self) {
        self.session.ctrl_alt_del();
    }

    pub fn refresh(&self) {
        self.session.refresh_video(0);
    }
}

impl Drop for Viewer {
    fn drop(&mut self) {
        self.close();
        // Endet danach gleich das Programm, bliebe sonst eine halbe Datei liegen
        let ended = || self.session.sender.read().unwrap().as_ref().is_none_or(|s| s.is_closed());
        for _ in 0..100 {
            if self.kind == Kind::Screen || ended() {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        let mut cur = lock(&crate::ui::CUR_SESSION);
        let number = self.session_number();
        if cur.as_ref().is_some_and(|c| c.lc.read().unwrap().session_id == number) {
            *cur = None;
        }
        drop(cur);
        // Der Kern legt für „zuletzt verwendet“ eine leere Datei <ID>.<Programm> im Temp-Ordner an; die brauchen wir nicht
        let name = std::env::temp_dir().join(&self.id).with_extension(crate::get_app_name().to_lowercase());
        let _ = std::fs::remove_file(name);
    }
}

/// Wer die Tastatur gerade hat. Der Haken des Kerns gilt für den ganzen Rechner: Bliebe er an, während ein anderes Fenster vorn
/// ist, gingen dort getippte Kennwörter an die Gegenstelle. Deshalb prüft ein eigener Thread laufend das vordere Fenster.
mod grab {
    use super::*;

    static OWNER: Mutex<Option<u64>> = Mutex::new(None);
    static READY: AtomicBool = AtomicBool::new(false);

    pub fn ready() -> bool {
        READY.load(Ordering::SeqCst)
    }

    /// Haken schon beim Verbinden einrichten: In den ersten Sekunden nach dem Programmstart gehen unter Windows 11 vereinzelt noch Tasten
    /// an ihm vorbei (gemessen, Ursache unbekannt). Er lässt alles durch, bis eine Sitzung die Tastatur bekommt.
    pub fn prepare(wake: Wake) {
        crate::keyboard::client::start_grab_loop();
        std::thread::spawn(move || {
            let begin = Instant::now();
            // nicht im Zeichen-Thread fragen: rdev hält seine Sperre, während Windows den Haken einrichtet
            while !rdev::is_grabbed() {
                if begin.elapsed() > Duration::from_secs(30) {
                    log::error!("Tastaturhaken nicht eingerichtet");
                    return;
                }
                std::thread::sleep(Duration::from_millis(10));
            }
            log::info!("Tastaturhaken nach {} ms", begin.elapsed().as_millis());
            READY.store(true, Ordering::SeqCst);
            wake();
        });
    }

    pub fn active(number: u64) -> bool {
        *lock(&OWNER) == Some(number)
    }

    pub fn release(session: &Session<Screen>, number: u64) {
        let mut owner = lock(&OWNER);
        if *owner == Some(number) {
            *owner = None;
            #[cfg(not(target_os = "linux"))]
            session.leave(session.get_keyboard_mode());
            #[cfg(target_os = "linux")]
            x11::apply(session);
        }
    }

    /// Tastatur übernehmen; vorher hat [`front_is_ours`] zugestimmt
    pub fn take(session: Session<Screen>, number: u64) {
        #[cfg(not(target_os = "linux"))]
        {
            *lock(&crate::ui::CUR_SESSION) = Some(session.clone());
            session.enter(session.get_keyboard_mode());
        }
        watch(session, number);
    }

    #[cfg(windows)]
    fn front() -> usize {
        unsafe { winapi::um::winuser::GetForegroundWindow() as usize }
    }
    #[cfg(target_os = "linux")]
    use x11::front;
    #[cfg(target_os = "linux")]
    pub use x11::front_is_ours;

    #[cfg(windows)]
    pub fn front_is_ours() -> bool {
        let mut pid = 0;
        unsafe { winapi::um::winuser::GetWindowThreadProcessId(front() as _, &mut pid) };
        pid == std::process::id()
    }

    fn watch(session: Session<Screen>, number: u64) {
        let window = front();
        *lock(&OWNER) = Some(number);
        #[cfg(target_os = "linux")]
        x11::apply(&session);
        std::thread::spawn(move || {
            while active(number) {
                if front() != window {
                    release(&session, number);
                    session.ui_handler.wake();
                    return;
                }
                std::thread::sleep(Duration::from_millis(15));
            }
        });
    }

    /// Unter X11 greift der Kern die Tastatur des ganzen Bildschirms (`XGrabKeyboard`) und braucht für jeden Wechsel etwa 100 ms, die
    /// ersten 300 ms nach dem Übernehmen gibt er sie gar nicht wieder her. Beides darf weder das Zeichnen aufhalten noch dazu führen,
    /// dass Tasten für ein anderes Fenster an die Gegenstelle gehen. Deshalb stellt ein eigener Thread den gewünschten Zustand her.
    #[cfg(target_os = "linux")]
    mod x11 {
        use super::*;
        use std::sync::Condvar;
        use x11rb::connection::Connection;
        use x11rb::protocol::xproto::{AtomEnum, ConnectionExt, Window};
        use x11rb::rust_connection::RustConnection;

        static CHANGED: Condvar = Condvar::new();
        static WAITING: Mutex<Option<Session<Screen>>> = Mutex::new(None);

        /// Den Zustand aus `OWNER` herstellen lassen
        pub fn apply(session: &Session<Screen>) {
            static WORKER: std::sync::Once = std::sync::Once::new();
            WORKER.call_once(|| {
                std::thread::spawn(work);
            });
            *lock(&WAITING) = Some(session.clone());
            CHANGED.notify_one();
        }

        fn work() {
            let mut taken: Option<(u64, Instant)> = None;
            loop {
                let session = {
                    let mut waiting = lock(&WAITING);
                    loop {
                        match waiting.take() {
                            Some(s) => break s,
                            None => waiting = CHANGED.wait(waiting).unwrap_or_else(|e| e.into_inner()),
                        }
                    }
                };
                let number = session.lc.read().unwrap().session_id;
                let wanted = active(number);
                match taken {
                    None if wanted => {
                        *lock(&crate::ui::CUR_SESSION) = Some(session.clone());
                        session.enter(session.get_keyboard_mode());
                        taken = Some((number, Instant::now()));
                    }
                    Some((n, since)) if n == number && !wanted => {
                        // zuerst die Tastatur zurückgeben, dann aufräumen: gedrückte Tasten auch drüben loslassen
                        rdev::disable_grab();
                        std::thread::sleep(Duration::from_millis(320).saturating_sub(since.elapsed()));
                        session.leave(session.get_keyboard_mode());
                        // Der Kern hört auch danach auf Tasten, die kein Fenster haben will; ohne Sitzung landen sie nirgends
                        *lock(&crate::ui::CUR_SESSION) = None;
                        taken = None;
                    }
                    _ => {}
                }
                // hat sich der Wunsch inzwischen geändert?
                if active(number) != taken.is_some_and(|(n, _)| n == number) {
                    apply(&session);
                }
            }
        }

        struct Screens {
            x: RustConnection,
            root: Window,
            active: u32,
            pid: u32,
        }

        fn open() -> Option<Screens> {
            let (x, screen) = x11rb::connect(None).ok()?;
            let root = x.setup().roots.get(screen)?.root;
            let atom = |name: &[u8]| Some(x.intern_atom(false, name).ok()?.reply().ok()?.atom);
            let (active, pid) = (atom(b"_NET_ACTIVE_WINDOW")?, atom(b"_NET_WM_PID")?);
            Some(Screens { x, root, active, pid })
        }

        impl Screens {
            fn number(&self, window: Window, property: u32, kind: AtomEnum) -> Option<u32> {
                self.x.get_property(false, window, property, kind, 0, 1).ok()?.reply().ok()?.value32()?.next()
            }
            /// Fenster mit der Tastatur; 0 = keines (unter Wayland auch: ein Fenster, das nicht über X11 läuft)
            fn focus(&self) -> Option<Window> {
                let focus = self.x.get_input_focus().ok()?.reply().ok()?.focus;
                Some(if focus <= 1 || focus == self.root { 0 } else { focus })
            }
            /// Gehört das Fenster oder eines, in dem es steckt, diesem Prozess?
            fn ours(&self, mut window: Window) -> bool {
                for _ in 0..16 {
                    if window == 0 || window == self.root {
                        return false;
                    }
                    if let Some(pid) = self.number(window, self.pid, AtomEnum::CARDINAL) {
                        return pid == std::process::id();
                    }
                    let Some(tree) = self.x.query_tree(window).ok().and_then(|c| c.reply().ok()) else { return false };
                    window = tree.parent;
                }
                false
            }
        }

        fn ask<T>(what: impl Fn(&Screens) -> Option<T>) -> Option<T> {
            static OPEN: Mutex<Option<Screens>> = Mutex::new(None);
            let mut open_now = lock(&OPEN);
            if open_now.is_none() {
                *open_now = open();
            }
            let answer = what(open_now.as_ref()?);
            if answer.is_none() {
                *open_now = None; // Verbindung verloren? beim nächsten Mal neu
            }
            answer
        }

        /// Fenster mit der Tastatur und das, das der Fenstermanager als aktiv nennt. Ohne Antwort 0: dann gilt keines als unseres.
        pub fn front() -> usize {
            ask(|s| {
                let active = s.number(s.root, s.active, AtomEnum::WINDOW).unwrap_or(0);
                Some((s.focus()? as usize) << 32 | active as usize)
            })
            .unwrap_or(0)
        }

        pub fn front_is_ours() -> bool {
            ask(|s| Some(s.ours(s.focus()?))).unwrap_or(false)
        }
    }
}

/// Aufgerufen von kern/tests/kern.rs
#[cfg(feature = "selbsttest")]
#[doc(hidden)]
pub mod selbsttest {
    use super::*;

    pub use super::dateien::selbsttest as dateien;
    pub use super::hintergrund::selbsttest as hintergrund;
    pub use super::terminal::selbsttest as terminal;

    /// Dateien und Terminal warten auf kein Bild; bei mehreren angemeldeten Benutzern wird vorher gefragt
    pub fn anmeldung_je_art() {
        for (kind, phase) in [(ConnType::DEFAULT_CONN, Phase::Connecting), (ConnType::FILE_TRANSFER, Phase::Running), (ConnType::TERMINAL, Phase::Running)] {
            let v = Screen::default();
            v.on_connected(kind);
            assert_eq!(lock(&v.s.status).phase, phase);
            v.set_multiple_windows_session(vec![WindowsSession { sid: 3, name: "RDP: test".into(), ..Default::default() }]);
            let s = lock(&v.s.status).clone();
            assert_eq!((s.phase, s.sessions), (Phase::ChooseSession, vec![(3, "RDP: test".to_string())]));
        }
    }

    /// Das Gerät kann keine Kennworteingabe auslösen, und was es schreibt, ist als seine Meldung erkennbar
    pub fn meldungen_des_geraets() {
        let v = Screen::default();
        v.on_connected(ConnType::TERMINAL);
        for kind in ["input-password", "re-input-password", "input-2fa", "insecure-connection", "success"] {
            v.msgbox(&format!("peer-{kind}"), "Titel", "Bitte Kennwort eingeben", "", false);
            let s = lock(&v.s.status).clone();
            assert_eq!((s.phase, s.notice.as_deref()), (Phase::Running, Some("Meldung des Geräts: Bitte Kennwort eingeben")), "{kind}");
        }
        v.msgbox("peer-error", "Titel", &"x".repeat(9999), "", false);
        let Phase::Failed { title, text, .. } = lock(&v.s.status).phase.clone() else { panic!() };
        assert!(title == "Meldung des Geräts" && text.len() < 500);
    }

    pub fn anderer_schluessel() {
        let v = Screen::default();
        let changed = |f: &str| {
            v.set_fingerprint(f.into());
            lock(&v.s.status).key_changed
        };
        assert!(!changed("aa"), "beim ersten Mal gibt es nichts zu vergleichen");
        lock(&v.s.keys).0 = "aa".into();
        assert!(!changed("aa") && changed("bb") && !changed(""));
        // Bisher verschlüsselt: „Trotzdem verbinden“ gibt es dann nicht
        v.msgbox("insecure-connection-nocancel-hasclose", "", "", "", false);
        assert!(matches!(lock(&v.s.status).phase, Phase::Insecure { known: true, .. }));
        // Vor der ersten Anmeldung: Auch beim erneuten Verbinden muss es dasselbe Gerät sein
        let v = Screen::default();
        v.set_fingerprint("aa".into());
        v.reset();
        v.set_fingerprint("bb".into());
        assert!(v.key_undecided());
        // Bekannt ist ein Gerät erst nach einer Anmeldung, nicht schon durch erneutes Verbinden
        let v = Screen::default();
        v.expect_key("");
        for _ in 0..2 {
            v.set_fingerprint("aa".into());
            assert!(!v.key_known() && !v.key_undecided());
            v.reset();
        }
        let v = Screen::default();
        v.expect_key("aa");
        assert!(!v.key_known(), "noch nicht verbunden: der Schlüssel dieser Verbindung steht noch aus");
        v.set_fingerprint("aa".into());
        assert!(v.key_known());
        v.set_fingerprint("bb".into());
        assert!(!v.key_known() && v.key_undecided());
        v.set_fingerprint("".into());
        assert!(!v.key_known(), "unverschlüsselt");
    }

    /// Solange die Frage nach dem Schlüssel offen ist, wird vom Gerät nichts gelesen; nur die Antwort des Nutzers beendet das Warten
    pub fn schluessel_erst_entscheiden() {
        let wait = |sent: Vec<Data>| {
            let (tx, mut rx) = hbb_common::tokio::sync::mpsc::unbounded_channel();
            sent.into_iter().for_each(|d| drop(tx.send(d)));
            drop(tx);
            hbb_common::tokio::runtime::Builder::new_current_thread().build().unwrap().block_on(crate::extras::key_confirmed(&mut rx))
        };
        assert!(wait(vec![Data::NewVoiceCall, Data::ContinueInsecureConnection]));
        assert!(!wait(vec![Data::Close, Data::ContinueInsecureConnection]) && !wait(vec![Data::RejectInsecureConnection]) && !wait(vec![]));
    }

    /// Kennwörter aus Passwortverwaltungen laufen nicht mit, und die Gegenseite bestimmt keine fremden Formate
    pub fn zwischenablage_grenzen() {
        use crate::clipboard::ClipboardSide::{Client, Host};
        use crate::extras::ablage::{acceptable, secret};
        use arboard::ClipboardData::{Special, Text};
        use base::message_proto::{Clipboard, ClipboardFormat as F};
        let s = |name: &str, data: &[u8]| Special((name.to_string(), data.to_vec()));
        assert!(secret(&[s("x-kde-passwordManagerHint", b"secret")]));
        assert!(secret(&[s("ExcludeClipboardContentFromMonitorProcessing", b"")]) && secret(&[s("CanIncludeInClipboardHistory", &[0; 4])]));
        assert!(!secret(&[]) && !secret(&[Text("secret".into())]) && !secret(&[s("CanIncludeInClipboardHistory", &[1, 0, 0, 0])]));
        let c = |format: F, name: &str| Clipboard { format: format.into(), special_name: name.into(), ..Default::default() };
        assert!(acceptable(&c(F::Text, ""), Host) && acceptable(&c(F::Text, ""), Client));
        assert!(acceptable(&c(F::ImagePng, ""), Client) && !acceptable(&c(F::ImagePng, ""), Host) && !acceptable(&c(F::Html, ""), Host));
        assert!(acceptable(&c(F::Special, "XML Spreadsheet"), Client));
        assert!(!acceptable(&c(F::Special, "x-special/gnome-copied-files"), Client) && !acceptable(&c(F::Special, "XML Spreadsheet"), Host));
    }

    pub fn eigener_name_und_ordner() {
        assert!(prepare("RustDesk").is_err());
        assert!(prepare("rustdesk").is_err());
        assert!(prepare("a\\b").is_err());
        prepare("RmKernTest").unwrap();
        prepare("RmKernTest").unwrap();
        assert!(prepare("Anders").is_err());
        assert_eq!(crate::get_app_name(), "RmKernTest");
        let dir = data_dir().to_string_lossy().to_lowercase();
        assert!(dir.contains("rmkerntest") && !dir.contains("rustdesk"), "{dir}");

        // ohne Server geht nichts, und nie zum öffentlichen
        assert!(Config::get_rendezvous_server().starts_with(NO_SERVER));
        assert!(Config::get_rendezvous_servers().iter().all(|s| s == NO_SERVER));
        assert!(Viewer::connect(Kind::Files, "123456789", false, "", || {}).is_err());

        set_server(&ServerConfig { address: "127.0.0.1:9".into(), key: "x".into(), ..Default::default() });
        assert_eq!(Config::get_rendezvous_server(), "127.0.0.1:9");
        for id in ["", "12", "123456789@public", "9@host?key=x", "10.0.0.1", "123 456", "123456789/r"] {
            assert!(Viewer::connect(Kind::Screen, id, false, "", || {}).is_err(), "{id}");
        }
    }

    pub fn meldungen() {
        assert!(explain("ID does not exist").contains("kennt der Server nicht"));
        assert!(explain("Remote desktop is offline").contains("nicht am Server angemeldet"));
        assert_eq!(explain("No active console user logged on, please connect and logon first."), NOBODY);
        assert_eq!(explain("No permission of terminal"), FORBIDDEN);
        assert_eq!(explain("etwas ganz anderes"), "etwas ganz anderes");
        assert!(explain("Failed to connect via rendezvous server: Please try later").contains("nicht geantwortet"));
        assert!(no_server("Failed to connect to 192.0.2.1:21116: abgelehnt: Please try later") && no_server("deadline has elapsed"));
        assert!(!no_server("ID does not exist") && !no_server("Failed to connect via rendezvous server"));
    }

    pub fn bild_wird_rgba() {
        let v = Screen::default();
        let mut img = scrap::ImageRgb::new(scrap::ImageFormat::ARGB, 1);
        (img.w, img.h, img.raw) = (1, 2, vec![1, 2, 3, 255, 4, 5, 6, 255]);
        v.on_rgba(0, &mut img);
        let f = lock(&v.s.frame).take().unwrap();
        assert_eq!((f.width, f.height, f.rgba), (1, 2, vec![3, 2, 1, 255, 6, 5, 4, 255]));
        assert_eq!(lock(&v.s.status).phase, Phase::Running);
        (img.w, img.h, img.raw) = (1, 1, vec![9, 8, 7, 255]);
        v.on_rgba(0, &mut img);
        assert_eq!(lock(&v.s.frame).take().unwrap().rgba, vec![9, 8, 7, 255]);
        // ein anderer Bildschirm als der gezeigte
        v.on_rgba(1, &mut img);
        assert!(lock(&v.s.frame).is_none());
    }

    pub fn zwischenablage() {
        let v = Screen::default();
        assert!(lock(&v.s.status).may_clipboard);
        v.set_permission("clipboard", false);
        let s = lock(&v.s.status).clone();
        assert!(!s.may_clipboard && s.may_control);
        // Dateien gehen nie über die Zwischenablage, auch wenn der Kern es einschalten will
        ::clipboard::ContextSend::enable(true);
        assert!(!::clipboard::ContextSend::is_enabled());
    }

    pub fn bildschirme() {
        let v = Screen::default();
        let d = |x, width, height| DisplayInfo { x, width, height, ..Default::default() };
        v.set_peer_info(&PeerInfo { displays: vec![d(0, 1920, 1080), d(1920, 1280, 720)], current_display: 1, ..Default::default() });
        let s = lock(&v.s.status).clone();
        assert_eq!((s.current, s.displays.len(), s.displays[1]), (1, 2, Rect { x: 1920, y: 0, w: 1280, h: 720 }));
        v.switch_display(&SwitchDisplay { display: 0, width: 1600, height: 900, ..Default::default() });
        let s = lock(&v.s.status).clone();
        assert_eq!((s.current, s.display, s.displays[0]), (0, Rect { x: 0, y: 0, w: 1600, h: 900 }, Rect { x: 0, y: 0, w: 1600, h: 900 }));
        // abgezogen: nicht auf einem Bildschirm stehen bleiben, den es nicht mehr gibt
        v.switch_display(&SwitchDisplay { display: 1, ..Default::default() });
        v.set_displays(&vec![d(0, 1920, 1080)]);
        assert_eq!(lock(&v.s.status).current, 0);
        // der Hinweis zur Auswahl verschwindet mit dem ersten Bild, andere bleiben
        for (text, stays) in [(CHOOSE_SCREEN, false), ("Etwas anderes", true)] {
            let v = Screen::default();
            v.msgbox("nook-nocancel-hasclose", "Prompt", text, "", false);
            assert!(lock(&v.s.status).notice.is_some());
            let mut img = scrap::ImageRgb::new(scrap::ImageFormat::ABGR, 1);
            (img.w, img.h, img.raw) = (1, 1, vec![0; 4]);
            v.on_rgba(0, &mut img);
            assert_eq!(lock(&v.s.status).notice.is_some(), stays, "{text}");
        }
    }
}
