//! Automatische Updates aus den GitHub-Releases (docs/UPDATE.md). Hier: nachsehen, laden, prüfen und bereitlegen. Eingespielt wird erst beim
//! Beenden oder beim nächsten Start, das macht [`einspielen`].
//!
//! Quelle ist fest das eigene Repository. Eine andere Adresse nimmt nur ein Testbau an (Feature `updatetest`).

pub mod einspielen;

use crate::fassung;
use crate::http::{self, Request};
use crate::launch::Notify;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::fs::File;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{Duration, Instant};

pub const REPO: &str = "Der-Daniel1980/Remote-Manager-Integriert";
/// Programme eines Ordners, die zusammengehören. Das Hauptprogramm steht zuletzt: Es wird als Letztes ersetzt.
pub const PROGRAMS: [&str; 3] = ["remote-manager-integriert-ssh", "remote-manager-integriert-cli", MAIN];
pub const MAIN: &str = "remote-manager-integriert";
const SUMS: &str = "SHA256SUMS";
/// Größer wird keine Fassung (0.12.7: 30 MB)
const MOST_BYTES: u64 = 250 * 1024 * 1024;
/// Ruhe nach dem Programmstart
const START_DELAY: Duration = Duration::from_secs(15);
/// Ohne Antwort von GitHub frühestens dann wieder
const RETRY: Duration = Duration::from_secs(3600);

pub fn file_name(program: &str) -> String {
    if cfg!(windows) { format!("{program}.exe") } else { program.into() }
}

/// Name der Datei im Release für dieses System und diese Ausgabe
pub fn asset() -> &'static str {
    match (cfg!(windows), fassung::RUSTDESK) {
        (true, true) => "RemoteManagerIntegriert-Setup.exe",
        (true, false) => "RemoteManagerIntegriert-ohne-RustDesk-Setup.exe",
        (false, true) => "RemoteManagerIntegriert-Linux-x86_64.tar.gz",
        (false, false) => "RemoteManagerIntegriert-ohne-RustDesk-Linux-x86_64.tar.gz",
    }
}

pub fn page() -> String {
    format!("https://github.com/{REPO}/releases/latest")
}

/// Versionsnummer aus genau drei Zahlen; alles mit Zusatz („-rc1“) ist keine
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct Version(pub u32, pub u32, pub u32);

impl Version {
    pub fn parse(s: &str) -> Option<Version> {
        let mut parts = s.split('.').map(|p| (!p.is_empty() && p.len() <= 9 && p.bytes().all(|b| b.is_ascii_digit())).then(|| p.parse().ok()).flatten());
        let v = Version(parts.next()??, parts.next()??, parts.next()??);
        parts.next().is_none().then_some(v)
    }

    pub fn own() -> Version {
        Version::parse(env!("CARGO_PKG_VERSION")).expect("Version in Cargo.toml: drei Zahlen")
    }
}

impl std::fmt::Display for Version {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}.{}.{}", self.0, self.1, self.2)
    }
}

/// Wie dieses Programm auf den Rechner kam und damit, ob es sich selbst erneuern kann
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Kind {
    /// Windows, mit dem Setup installiert
    Setup,
    /// Linux, aus dem tar.gz oder mit build-linux.sh in einen eigenen Ordner gelegt
    Archive,
    /// nur auf die neue Version hinweisen, mit Begründung
    Hint(&'static str),
}

/// Woher und wohin. Tests setzen eigene Werte ein.
#[derive(Clone, Debug)]
pub struct Place {
    /// Ablage für Updates, getrennt von Tresor und Einstellungen
    pub store: PathBuf,
    /// Ordner der Programme
    pub dir: PathBuf,
    pub version: Version,
    pub kind: Kind,
    /// Adresse der Abfrage und Anfang der Download-Adressen
    pub api: String,
    pub files: String,
}

impl Place {
    /// `local`: Ordner für Angaben, die nur für diesen Rechner gelten
    pub fn new(local: &Path) -> Place {
        let dir = std::env::current_exe().ok().and_then(|p| p.parent().map(Path::to_path_buf)).unwrap_or_default();
        let (mut api, mut files) = (format!("https://api.github.com/repos/{REPO}/releases/latest"), format!("https://github.com/{REPO}/releases/download"));
        if cfg!(feature = "updatetest") {
            if let Some(url) = std::env::var("RM_UPDATETEST_URL").ok().filter(|u| http::is_local_http(u)) {
                (api, files) = (format!("{url}/latest"), format!("{url}/download"));
            }
        }
        Place { store: local.join("update"), kind: kind_of(&dir), dir, version: Version::own(), api, files }
    }

    fn state_file(&self) -> PathBuf {
        self.store.join("stand.json")
    }

    fn staged_dir(&self) -> PathBuf {
        self.store.join("neu")
    }

    /// Alte Version samt Helfer; bleibt bis zum nächsten Update liegen
    fn backup_dir(&self) -> PathBuf {
        self.store.join("alt")
    }

    /// Diese Datei legt die neue Version an, sobald ihr Fenster da ist
    fn started_file(&self, v: Version) -> PathBuf {
        self.store.join(format!("gestartet-{v}"))
    }

    fn program(&self, name: &str) -> PathBuf {
        self.dir.join(file_name(name))
    }

    fn lock(&self, name: &str) -> Option<File> {
        std::fs::create_dir_all(&self.store).ok()?;
        let f = std::fs::OpenOptions::new().create(true).truncate(false).write(true).open(self.store.join(name)).ok()?;
        f.try_lock().is_ok().then_some(f)
    }

    /// Hält gerade ein anderes Programm diese Sperre?
    fn held(&self, name: &str) -> bool {
        let file = std::fs::OpenOptions::new().write(true).open(self.store.join(name));
        file.is_ok_and(|f| matches!(f.try_lock(), Err(std::fs::TryLockError::WouldBlock)))
    }

    fn lock_within(&self, name: &str, wait: Duration) -> Option<File> {
        let end = Instant::now() + wait;
        loop {
            if let Some(f) = self.lock(name) {
                return Some(f);
            }
            if Instant::now() >= end {
                return None;
            }
            std::thread::sleep(Duration::from_millis(100));
        }
    }

    pub fn state(&self) -> State {
        std::fs::read(self.state_file()).ok().and_then(|b| serde_json::from_slice(&b).ok()).map(|v| State::from_json(&v)).unwrap_or_default()
    }

    /// Stand ändern. Mehrere Fenster und der Helfer schreiben ihn, deshalb unter einer kurzen Sperre.
    fn change<R>(&self, f: impl FnOnce(&mut State) -> R) -> Result<R, String> {
        let _lock = self.lock_within(STATE_LOCK, Duration::from_secs(5)).ok_or("Die Angaben zu Updates lassen sich gerade nicht schreiben.")?;
        let mut s = self.state();
        let before = s.clone();
        let r = f(&mut s);
        if s != before {
            write_safely(&self.state_file(), s.to_json().to_string().as_bytes()).map_err(|e| format!("Die Angaben zu Updates lassen sich nicht speichern: {e}"))?;
        }
        Ok(r)
    }
}

const STATE_LOCK: &str = "stand.lock";
/// Nur ein Programm lädt
const LOAD_LOCK: &str = "laden.lock";
/// Nur ein Helfer spielt ein; neu gestartete Fenster warten so lange
const APPLY_LOCK: &str = "einspielen.lock";

/// Daneben schreiben, auf den Datenträger bringen, umbenennen: Auch nach einem Stromausfall steht hier die alte oder die neue Datei
fn write_safely(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    let tmp = path.with_extension("tmp");
    let mut f = File::create(&tmp)?;
    f.write_all(bytes)?;
    f.sync_all()?;
    drop(f);
    std::fs::rename(&tmp, path)
}

fn kind_of(dir: &Path) -> Kind {
    const BY_HAND: &str = if cfg!(windows) { "Dieses Programm wurde nicht mit dem Setup installiert. Bitte von Hand aktualisieren." } else { "Dieses Programm läuft aus einem Bauordner. Bitte von Hand aktualisieren." };
    // aus dem Bauordner gestartet
    if dir.join("deps").is_dir() || !PROGRAMS.iter().all(|p| dir.join(file_name(p)).is_file()) {
        return Kind::Hint(BY_HAND);
    }
    #[cfg(windows)]
    if !crate::platform::registry_user_text(&uninstall_key(), "InstallLocation").is_some_and(|d| same_path(Path::new(&d), dir)) {
        return Kind::Hint(BY_HAND);
    }
    #[cfg(not(windows))]
    {
        // Ort der Paketverwaltung; dort schreibt nur sie
        if dir.starts_with("/usr") && !dir.starts_with("/usr/local") || dir.starts_with("/nix") || dir.starts_with("/app") || dir.starts_with("/snap") {
            return Kind::Hint("Dieses Programm kommt aus einem Paket. Bitte über die Paketverwaltung aktualisieren.");
        }
        if !cfg!(target_arch = "x86_64") {
            return Kind::Hint("Für diesen Prozessor gibt es kein fertiges Programm. Bitte selbst bauen.");
        }
    }
    let probe = dir.join(format!(".rm-schreibprobe-{}", std::process::id()));
    let writable = File::create(&probe).is_ok();
    let _ = std::fs::remove_file(&probe);
    if !writable {
        return Kind::Hint("Der Programmordner ist schreibgeschützt. Bitte von Hand aktualisieren.");
    }
    if cfg!(windows) { Kind::Setup } else { Kind::Archive }
}

/// Eintrag des Setups unter „Apps“ (packaging/windows/Setup.cs)
#[cfg(windows)]
fn uninstall_key() -> String {
    format!("Software\\Microsoft\\Windows\\CurrentVersion\\Uninstall\\{}", crate::paths::APP)
}

#[cfg(windows)]
fn same_path(a: &Path, b: &Path) -> bool {
    match (std::fs::canonicalize(a), std::fs::canonicalize(b)) {
        (Ok(a), Ok(b)) => a == b,
        _ => false,
    }
}

// ---------------- Stand auf diesem Rechner ----------------

/// Geladenes und geprüftes Update
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Staged {
    pub version: Version,
    pub sha256: String,
}

/// Begonnenes Einspielen
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Pending {
    pub from: Version,
    pub to: Version,
    pub dir: PathBuf,
    /// Alle Dateien liegen, die neue Version hat ihr Fenster aber noch nicht gezeigt
    pub done: bool,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct State {
    /// „Automatisch aktualisieren“ ausgeschaltet
    pub off: bool,
    /// Tag der letzten Antwort von GitHub, z. B. „2026-12-31“
    pub checked: String,
    pub staged: Option<Staged>,
    pub pending: Option<Pending>,
    /// angefangene Versuche mit der bereitgelegten Version
    pub tries: u32,
    /// Versionen, die nicht gestartet sind
    pub blocked: Vec<Version>,
    /// einmal zu zeigender Hinweis
    pub note: String,
}

impl State {
    fn from_json(v: &Value) -> State {
        let text = |v: &Value, k: &str| v[k].as_str().unwrap_or_default().to_string();
        let version = |v: &Value, k: &str| v[k].as_str().and_then(Version::parse);
        let staged = |v: &Value| Some(Staged { version: version(v, "version")?, sha256: text(v, "sha256") });
        let pending = |v: &Value| Some(Pending { from: version(v, "from")?, to: version(v, "to")?, dir: text(v, "dir").into(), done: v["done"].as_bool()? });
        State {
            off: v["off"].as_bool().unwrap_or(false),
            checked: text(v, "checked"),
            staged: staged(&v["staged"]),
            pending: pending(&v["pending"]),
            tries: v["tries"].as_u64().unwrap_or(0) as u32,
            blocked: v["blocked"].as_array().map(|a| a.iter().filter_map(|v| Version::parse(v.as_str()?)).collect()).unwrap_or_default(),
            note: text(v, "note"),
        }
    }

    fn to_json(&self) -> Value {
        json!({
            "off": self.off,
            "checked": self.checked,
            "staged": self.staged.as_ref().map(|s| json!({ "version": s.version.to_string(), "sha256": s.sha256 })),
            "pending": self.pending.as_ref().map(|p| json!({ "from": p.from.to_string(), "to": p.to.to_string(), "dir": p.dir.to_string_lossy(), "done": p.done })),
            "tries": self.tries,
            "blocked": self.blocked.iter().map(Version::to_string).collect::<Vec<_>>(),
            "note": self.note,
        })
    }
}

// ---------------- Nachsehen und laden ----------------

#[derive(Clone, Debug, PartialEq, Eq)]
struct Found {
    version: Version,
    tag: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
enum Problem {
    /// keine Antwort: später noch einmal
    Offline(String),
    Other(String),
}

fn request<'a>(place: &Place, url: &'a str) -> Request<'a> {
    let mut r = Request::new("GET", url);
    r.agent = Some(format!("RemoteManagerIntegriert/{}", place.version));
    r.https_only = true;
    r.follow_redirects = true;
    r
}

/// Was das neueste Release enthält. None: es ist nicht neuer als dieses Programm.
fn latest(place: &Place) -> Result<Option<Found>, Problem> {
    let mut r = request(place, &place.api);
    r.headers.push(("Accept", "application/vnd.github+json".into()));
    (r.max_bytes, r.max_secs) = (4 * 1024 * 1024, 30);
    let a = http::send(&r).map_err(Problem::Offline)?;
    match a.status {
        200 => {}
        404 => return Ok(None),
        s => return Err(Problem::Other(format!("GitHub antwortet mit Fehler {s}. Bitte später noch einmal versuchen."))),
    }
    let v = a.json().ok_or_else(|| Problem::Other("Die Antwort von GitHub ist unverständlich.".into()))?;
    read_release(&v, place.version)
}

fn read_release(v: &Value, own: Version) -> Result<Option<Found>, Problem> {
    if v["draft"].as_bool() != Some(false) || v["prerelease"].as_bool() != Some(false) {
        return Ok(None);
    }
    let tag = v["tag_name"].as_str().unwrap_or_default();
    let Some(version) = tag.strip_prefix('v').and_then(Version::parse).filter(|v| *v > own) else { return Ok(None) };
    let has = |name: &str| v["assets"].as_array().is_some_and(|a| a.iter().any(|a| a["name"].as_str() == Some(name) && a["state"].as_str() == Some("uploaded")));
    if !has(asset()) || !has(SUMS) {
        return Err(Problem::Other(format!("Das Release {version} enthält keine passende Datei für diesen Rechner.")));
    }
    Ok(Some(Found { version, tag: format!("v{version}") })).map(|f| f.filter(|f| f.tag == tag))
}

/// Prüfsumme der Datei `name`. Steht sie nicht genau einmal da, gilt keine.
fn sum_for(text: &str, name: &str) -> Option<String> {
    let mut found = text.lines().filter_map(|l| {
        let (sum, file) = l.trim_end().split_once(' ')?;
        (file.trim_start().trim_start_matches('*') == name).then(|| sum.to_ascii_lowercase())
    });
    let sum = found.next().filter(|s| s.len() == 64 && s.bytes().all(|b| b.is_ascii_hexdigit()))?;
    found.next().is_none().then_some(sum)
}

pub fn sha256(path: &Path) -> std::io::Result<String> {
    let mut f = File::open(path)?;
    let mut h = Sha256::new();
    let mut buf = vec![0u8; 1 << 16];
    loop {
        match f.read(&mut buf)? {
            0 => return Ok(h.finalize().iter().map(|b| format!("{b:02x}")).collect()),
            n => h.update(&buf[..n]),
        }
    }
}

/// Laden, prüfen, bereitlegen und die jetzige Version aufheben. Bei jedem Fehler bleibt nichts davon liegen.
fn load(place: &Place, found: &Found) -> Result<(), Problem> {
    let _lock = place.lock(LOAD_LOCK).ok_or_else(|| Problem::Offline("Ein anderes Fenster des Remote Managers lädt das Update schon.".into()))?;
    let known = place.state();
    if known.staged.as_ref().is_some_and(|s| s.version == found.version && staged_ok(place, s)) {
        return Ok(());
    }
    let part = place.store.join("neu.teil");
    let result = load_into(place, found, &part);
    if result.is_err() {
        let _ = std::fs::remove_dir_all(&part);
    }
    result
}

fn load_into(place: &Place, found: &Found, part: &Path) -> Result<(), Problem> {
    let io = |e: std::io::Error| Problem::Other(format!("Das Update lässt sich nicht speichern: {e}"));
    let _ = std::fs::remove_dir_all(part);
    std::fs::create_dir_all(part).map_err(io)?;

    let url = format!("{}/{}/{SUMS}", place.files, found.tag);
    let mut r = request(place, &url);
    (r.max_bytes, r.max_secs) = (64 * 1024, 30);
    let a = http::send(&r).map_err(Problem::Offline)?;
    let missing = || Problem::Other(format!("Zu Version {} fehlt die Prüfsumme. Sie wird nicht installiert.", found.version));
    if a.status != 200 {
        return Err(missing());
    }
    let expected = sum_for(&String::from_utf8_lossy(&a.body), asset()).ok_or_else(missing)?;

    let file = part.join(asset());
    let url = format!("{}/{}/{}", place.files, found.tag, asset());
    let mut r = request(place, &url);
    (r.file, r.max_bytes, r.max_secs) = (Some(file.as_path()), MOST_BYTES, 3600);
    let a = http::send(&r).map_err(Problem::Offline)?;
    if a.status != 200 {
        return Err(Problem::Other(format!("Version {} lässt sich nicht laden (Fehler {}).", found.version, a.status)));
    }
    if sha256(&file).map_err(io)? != expected {
        return Err(Problem::Other(format!("Die Prüfsumme von Version {} stimmt nicht. Sie wird nicht installiert.", found.version)));
    }
    File::options().write(true).open(&file).and_then(|f| f.sync_all()).map_err(io)?;

    // Ab hier wird getauscht, was der Helfer braucht: nicht, während er arbeitet
    let _lock = place.lock(APPLY_LOCK).ok_or_else(|| Problem::Offline("Gerade wird ein Update eingespielt.".into()))?;
    back_up(place).map_err(io)?;
    place.change(|s| s.staged = None).map_err(Problem::Other)?;
    let _ = std::fs::remove_dir_all(place.staged_dir());
    std::fs::rename(part, place.staged_dir()).map_err(io)?;
    place
        .change(|s| {
            s.staged = Some(Staged { version: found.version, sha256: expected });
            s.tries = 0;
        })
        .map_err(Problem::Other)
}

/// Programme der laufenden Version aufheben; daraus läuft auch der Helfer
fn back_up(place: &Place) -> std::io::Result<()> {
    let (part, dir) = (place.store.join("alt.teil"), place.backup_dir());
    let _ = std::fs::remove_dir_all(&part);
    std::fs::create_dir_all(&part)?;
    for name in PROGRAMS {
        let to = part.join(file_name(name));
        std::fs::copy(place.program(name), &to)?;
        File::options().write(true).open(&to)?.sync_all()?;
    }
    let uninstall = place.dir.join("Uninstall.exe");
    if uninstall.is_file() {
        std::fs::copy(uninstall, part.join("Uninstall.exe"))?;
    }
    if dir.exists() {
        std::fs::remove_dir_all(&dir)?;
    }
    std::fs::rename(&part, &dir)
}

/// Liegt das Update noch da, wie es geprüft wurde?
fn staged_ok(place: &Place, s: &Staged) -> bool {
    sha256(&place.staged_dir().join(asset())).is_ok_and(|sum| sum == s.sha256) && place.backup_dir().join(file_name(MAIN)).is_file()
}

// ---------------- Für die Oberfläche ----------------

/// Was in den Einstellungen und der Statuszeile steht
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum View {
    /// seit dem Start noch nicht nachgesehen
    Idle,
    Checking,
    Current,
    /// gefunden, aber nicht geladen („Automatisch aktualisieren“ ist aus)
    Available(Version),
    Loading(Version),
    Ready(Version),
    /// neue Version, die von Hand installiert werden muss
    ByHand(Version, &'static str),
    Failed(String),
}

struct Inner {
    view: View,
    auto: bool,
    busy: bool,
    next: Option<Instant>,
    found: Option<Found>,
    /// nach dem Laden gleich einspielen
    now: bool,
    note: String,
}

#[derive(Clone)]
pub struct Updater {
    place: Arc<Place>,
    inner: Arc<Mutex<Inner>>,
}


impl Updater {
    /// `online`: von selbst nachsehen (Tests der Oberfläche tun das nicht)
    pub fn new(local: &Path, online: bool) -> Updater {
        Updater::at(Place::new(local), online)
    }

    pub fn at(place: Place, online: bool) -> Updater {
        let state = place.state();
        let ready = state.staged.as_ref().filter(|s| usable(&place, &state, s.version)).map(|s| s.version);
        let view = ready.map_or(View::Idle, View::Ready);
        let inner = Inner { view, auto: !state.off, busy: false, next: online.then(|| Instant::now() + START_DELAY), found: None, now: false, note: String::new() };
        Updater { place: Arc::new(place), inner: Arc::new(Mutex::new(inner)) }
    }

    fn lock(&self) -> MutexGuard<'_, Inner> {
        self.inner.lock().unwrap_or_else(|e| e.into_inner())
    }

    pub fn place(&self) -> &Place {
        &self.place
    }

    pub fn view(&self) -> View {
        self.lock().view.clone()
    }

    /// Nur für Bildschirmfotos und Tests der Oberfläche
    pub fn show(&self, view: View) {
        self.lock().view = view;
    }

    pub fn auto(&self) -> bool {
        self.lock().auto
    }

    pub fn set_auto(&self, on: bool) -> Result<(), String> {
        self.place.change(|s| s.off = !on)?;
        let mut i = self.lock();
        if on && !i.auto && i.next.is_some() {
            i.next = Some(Instant::now());
        }
        i.auto = on;
        Ok(())
    }

    /// In jedem Bild aufrufen. Ergebnis: Dauer bis zum nächsten nötigen Aufruf.
    pub fn tick(&self, notify: &Notify) -> Option<Duration> {
        let mut i = self.lock();
        let next = i.next?;
        let left = next.saturating_duration_since(Instant::now());
        if !left.is_zero() || i.busy {
            return Some(left.max(Duration::from_secs(1)));
        }
        i.next = Some(Instant::now() + RETRY);
        let auto = i.auto;
        drop(i);
        // „höchstens einmal täglich“ gilt auch über Neustarts hinweg
        if auto && self.place.state().checked != today() {
            self.look(false, notify);
        }
        Some(RETRY)
    }

    /// „Jetzt suchen“
    pub fn search(&self, notify: &Notify) {
        self.look(true, notify);
    }

    /// Update holen und danach gleich einspielen
    pub fn fetch_now(&self, notify: &Notify) {
        let mut i = self.lock();
        i.now = true;
        let Some(found) = i.found.clone().filter(|_| !i.busy) else { return };
        i.busy = true;
        drop(i);
        self.spawn(notify, move |me| me.get(&found, true));
    }

    fn look(&self, by_hand: bool, notify: &Notify) {
        let mut i = self.lock();
        if i.busy {
            return;
        }
        i.busy = true;
        if by_hand {
            i.view = View::Checking;
        }
        drop(i);
        self.spawn(notify, move |me| me.check(by_hand));
    }

    fn spawn(&self, notify: &Notify, work: impl FnOnce(&Updater) + Send + 'static) {
        let (me, notify) = (self.clone(), notify.clone());
        std::thread::spawn(move || {
            work(&me);
            me.lock().busy = false;
            notify();
        });
    }

    /// Ansicht, wenn nichts Neues zu melden ist
    fn resting(&self, otherwise: View) -> View {
        let state = self.place.state();
        state.staged.as_ref().filter(|s| usable(&self.place, &state, s.version)).map_or(otherwise, |s| View::Ready(s.version))
    }

    fn check(&self, by_hand: bool) {
        let found = latest(&self.place);
        if !matches!(found, Err(Problem::Offline(_))) {
            let _ = self.place.change(|s| s.checked = today());
        }
        let view = match found {
            Ok(None) => self.resting(View::Current),
            Ok(Some(f)) if self.place.state().blocked.contains(&f.version) => View::Failed(format!("Version {} ließ sich auf diesem Rechner nicht starten und wird übersprungen.", f.version)),
            Ok(Some(f)) => {
                self.lock().found = Some(f.clone());
                match self.place.kind {
                    Kind::Hint(why) => View::ByHand(f.version, why),
                    _ if self.auto() => return self.get(&f, by_hand),
                    _ => View::Available(f.version),
                }
            }
            // im Hintergrund bleibt es still
            Err(Problem::Offline(_)) if !by_hand => self.resting(View::Idle),
            Err(Problem::Offline(e)) => View::Failed(format!("GitHub ist {e}")),
            Err(Problem::Other(e)) => View::Failed(e),
        };
        self.lock().view = view;
    }

    fn get(&self, f: &Found, by_hand: bool) {
        self.lock().view = View::Loading(f.version);
        let view = match load(&self.place, f) {
            Ok(()) => View::Ready(f.version),
            Err(Problem::Offline(_)) if !by_hand => {
                // morgen wäre spät: beim nächsten Versuch wieder fragen
                let _ = self.place.change(|s| s.checked.clear());
                self.resting(View::Idle)
            }
            Err(Problem::Offline(e)) => View::Failed(format!("Laden nicht möglich: {e}")),
            Err(Problem::Other(e)) => View::Failed(e),
        };
        let mut i = self.lock();
        i.now &= matches!(view, View::Ready(_));
        i.view = view;
    }

    /// Soll jetzt gleich eingespielt werden? (einmal)
    pub fn take_now(&self) -> bool {
        let mut i = self.lock();
        let ready = i.now && !i.busy && matches!(i.view, View::Ready(_));
        i.now &= !ready;
        ready
    }

    /// Einmaliger Hinweis („Aktualisiert auf Version …“)
    pub fn take_note(&self) -> Option<String> {
        let note = std::mem::take(&mut self.lock().note);
        (!note.is_empty()).then_some(note)
    }

    /// Das Fenster steht: Eine frisch eingespielte Version gilt ab jetzt als gelungen
    pub fn confirm(&self) {
        if let Some(note) = einspielen::confirm(&self.place) {
            self.lock().note = note;
        }
    }

    /// Bereitliegendes Update einspielen lassen, sobald dieses Programm zu Ende ist. `restart`: danach wieder starten, mit diesen Angaben.
    /// Ok(false): es liegt nichts bereit.
    pub fn apply(&self, restart: Option<&[String]>) -> Result<bool, String> {
        if restart.is_none() && !self.auto() {
            return Ok(false);
        }
        einspielen::begin(&self.place, restart)
    }
}

fn today() -> String {
    chrono::Local::now().format("%Y-%m-%d").to_string()
}

/// Darf diese bereitgelegte Version auf die laufende folgen?
fn usable(place: &Place, state: &State, v: Version) -> bool {
    v > place.version && state.tries < einspielen::MOST_TRIES && !state.blocked.contains(&v) && !matches!(place.kind, Kind::Hint(_)) && place.staged_dir().join(asset()).is_file()
}

#[cfg(test)]
#[path = "update/tests.rs"]
mod tests;
