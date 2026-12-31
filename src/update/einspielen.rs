//! Update einspielen, den ersten Start der neuen Version beobachten und bei einem Fehlschlag zur alten zurück (docs/UPDATE.md §3).
//!
//! Die Arbeit macht ein kurzlebiger Helfer: das Hauptprogramm der *alten* Version, aufgehoben im Ordner „alt“. Er wartet, bis das Fenster zu
//! ist, und endet, sobald die neue Version läuft. Jede Programmdatei wird daneben geschrieben und dann umbenannt, das Hauptprogramm zuletzt.
//! Wo auch immer das abbricht: Unter seinem Namen liegt immer ein vollständiges Programm.

use super::*;
use std::process::{Child, Command, Stdio};

/// `<Schalter> <einspielen|beobachten> <Prozess> <1 = danach starten> [Angaben für den Neustart …]`
pub const SWITCH: &str = "--update-helfer";
/// Start durch den Helfer, der gerade zusieht
pub const STARTED: &str = "--nach-update";
/// Start nach einem verschobenen oder gescheiterten Update: nicht gleich wieder versuchen
pub const SKIP: &str = "--ohne-update";
/// Das Programm nennt nur seine Version (für Bauskripte)
pub const SAY_VERSION: &str = "--version-nennen";
/// Probestart: alles wie sonst, aber ohne sichtbares Fenster, ohne Tresor und ohne Netz. Nennt am Ende seine Version.
pub const PROBE: &str = "--probestart";

pub(super) const MOST_TRIES: u32 = 3;
/// So lange darf die neue Version brauchen, bis ihr Fenster steht
const FIRST_WINDOW: Duration = Duration::from_secs(120);

// ---------------- Im Hauptprogramm ----------------

/// Helfer starten; das Programm muss sich danach beenden. Ok(false): es gibt nichts einzuspielen.
pub(super) fn begin(place: &Place, restart: Option<&[String]>) -> Result<bool, String> {
    let state = place.state();
    if !state.staged.as_ref().is_some_and(|s| usable(place, &state, s.version)) || state.pending.is_some() {
        return Ok(false);
    }
    let helper = place.backup_dir().join(file_name(MAIN));
    // Seit dem Laden kann ein Setup von Hand gelaufen sein: Aufgehoben sein muss, was jetzt installiert ist
    let same = |p: &str| matches!((sha256(&place.program(p)), sha256(&place.backup_dir().join(file_name(p)))), (Ok(a), Ok(b)) if a == b);
    if !PROGRAMS.iter().all(|p| same(p)) {
        let _lock = place.lock(APPLY_LOCK).ok_or("Gerade wird ein Update eingespielt.")?;
        back_up(place).map_err(|e| e.to_string())?;
    }
    let mut cmd = Command::new(helper);
    cmd.args([SWITCH, "einspielen", &std::process::id().to_string(), if restart.is_some() { "1" } else { "0" }]);
    // Der Helfer liegt in einem anderen Ordner; wohin eingespielt wird, erfährt er so
    cmd.env(DIR_VAR, &place.dir).args(restart.map(own_args).unwrap_or_default());
    spawn(&mut cmd).map(|_| true).map_err(|e| e.to_string())
}

const DIR_VAR: &str = "RM_UPDATE_ORDNER";

/// Angaben des Benutzers ohne die eigenen Schalter
fn own_args(args: &[String]) -> Vec<String> {
    args.iter().skip(1).filter(|a| ![STARTED, SKIP].contains(&a.as_str())).cloned().collect()
}

fn spawn(cmd: &mut Command) -> std::io::Result<Child> {
    cmd.stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null());
    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt;
        // endet nicht mit dem Terminal, aus dem das Programm gestartet wurde
        cmd.process_group(0);
    }
    cmd.spawn()
}

/// Ganz am Anfang des Hauptprogramms: Spielt gerade ein Helfer ein, auf ihn warten und dann das – womöglich neue – Programm starten.
/// true: dieses Programm soll enden.
pub fn wait_for_helper(place: &Place, args: &[String]) -> bool {
    let has = |s: &str| args.iter().any(|a| a == s);
    if has(STARTED) || has(SKIP) || !place.held(APPLY_LOCK) {
        return false;
    }
    // vorher merken: unter Linux heißt die eigene Datei nach dem Austausch „… (deleted)“
    let program = place.program(MAIN);
    let end = Instant::now() + FIRST_WINDOW + Duration::from_secs(60);
    while place.held(APPLY_LOCK) && Instant::now() < end {
        std::thread::sleep(Duration::from_millis(200));
    }
    Command::new(program).args(own_args(args)).spawn().is_ok()
}

/// Vor dem ersten Fenster: unterbrochenes Einspielen in Ordnung bringen, Bereitliegendes einspielen, neue Version beobachten lassen.
/// true: dieses Programm soll enden, der Helfer startet es wieder.
pub fn at_start(place: &Place, args: &[String]) -> bool {
    let has = |s: &str| args.iter().any(|a| a == s);
    let state = place.state();
    if let Some(p) = state.pending.clone() {
        if p.to == place.version && same_dir(&p.dir, &place.dir) {
            // Erster Start der neuen Version. Ohne Helfer (eingespielt beim Beenden) selbst einen zusehen lassen
            if !has(STARTED) {
                let mut cmd = Command::new(place.backup_dir().join(file_name(MAIN)));
                cmd.args([SWITCH, "beobachten", &std::process::id().to_string(), "1"]).args(own_args(args)).env(DIR_VAR, &place.dir);
                let _ = spawn(&mut cmd);
            }
            return false;
        }
        if same_dir(&p.dir, &place.dir) {
            // Mittendrin abgebrochen (Strom weg): Die Hilfsprogramme können schon neu sein, dieses hier ist noch alt
            if let Some(_lock) = place.lock(APPLY_LOCK) {
                if p.from == place.version {
                    let _ = restore(place);
                }
                let _ = place.change(|s| s.pending = None);
            }
        }
    }
    tidy(place);
    let state = place.state();
    let wanted = !state.off && !has(SKIP) && !has(STARTED);
    if !wanted || state.staged.is_none() || !others(place, &[MAIN, SSH]).is_empty() {
        return false;
    }
    begin(place, Some(args)).unwrap_or(false)
}

/// Was von einem früheren Update übrig ist und nicht mehr gebraucht wird
fn tidy(place: &Place) {
    let state = place.state();
    if state.staged.as_ref().is_some_and(|s| s.version <= place.version || state.blocked.contains(&s.version)) && place.change(|s| s.staged = None).is_ok() {
        let _ = std::fs::remove_dir_all(place.staged_dir());
    }
    // abgebrochener Download; die Sperre zeigt, ob gerade ein anderes Fenster lädt
    if place.store.join("neu.teil").exists() && let Some(_lock) = place.lock(LOAD_LOCK) {
        let _ = std::fs::remove_dir_all(place.store.join("neu.teil"));
    }
}

fn same_dir(a: &Path, b: &Path) -> bool {
    a == b || matches!((std::fs::canonicalize(a), std::fs::canonicalize(b)), (Ok(a), Ok(b)) if a == b)
}

const SSH: &str = PROGRAMS[0];

/// Andere laufende Programme aus dem Programmordner, z. B. Sitzungsfenster. Der Claude-Zugriff (cli) zählt nur, wenn danach gefragt wird.
fn others(place: &Place, names: &[&str]) -> Vec<u32> {
    let files: Vec<PathBuf> = names.iter().map(|n| place.program(n)).collect();
    crate::platform::running_programs(&files).into_iter().filter(|p| *p != std::process::id()).collect()
}

/// Läuft gerade ein Fenster oder eine SSH-Sitzung aus diesem Ordner? `except`: Prozesse, die mit dem Hauptfenster enden
pub fn sessions_open(place: &Place, except: &[u32]) -> bool {
    others(place, &[MAIN, SSH]).iter().any(|p| !except.contains(p))
}

/// Erstes Bild der neuen Version ist da. Ergebnis: Hinweis für die Statuszeile.
pub(super) fn confirm(place: &Place) -> Option<String> {
    let state = place.state();
    let fresh = state.pending.as_ref().is_some_and(|p| p.to == place.version && same_dir(&p.dir, &place.dir));
    if fresh {
        // zuerst das Zeichen für den Helfer, der sonst die alte Version zurückholt
        let _ = write_safely(&place.started_file(place.version), b"");
        let _ = place.change(|s| (s.pending, s.staged, s.tries) = (None, None, 0));
        #[cfg(windows)]
        set_registered(place, place.version);
        return Some(format!("Aktualisiert auf Version {}", place.version));
    }
    if state.note.is_empty() {
        return None;
    }
    place.change(|s| std::mem::take(&mut s.note)).ok()
}

// ---------------- Im Helfer ----------------

/// Hauptprogramm im Ordner „alt“, aufgerufen mit [`SWITCH`]
pub fn run_helper(local: &Path, args: &[String]) {
    let (Some(job), Some(pid)) = (args.get(2), args.get(3).and_then(|p| p.parse::<u32>().ok())) else { return };
    let Some(dir) = std::env::var_os(DIR_VAR).map(PathBuf::from) else { return };
    let restart = args.get(4).is_some_and(|r| r == "1");
    let rest = args.get(5..).unwrap_or_default();
    let place = Place { kind: kind_of(&dir), dir, ..Place::new(local) };
    match job.as_str() {
        "einspielen" => apply(&place, pid, restart, rest),
        "beobachten" => watch_start(&place, pid, rest),
        _ => {}
    }
}

enum Applied {
    Done(Version),
    /// nichts geändert, später wieder
    Later(String),
    Failed(String),
}

pub(super) fn apply(place: &Place, parent: u32, restart: bool, args: &[String]) {
    let Some(lock) = place.lock_within(APPLY_LOCK, Duration::from_secs(10)) else { return };
    let gone = (0..600).any(|_| exited(parent) || { std::thread::sleep(Duration::from_millis(100)); false });
    if !gone {
        return;
    }
    let start = |switch: &str| {
        let mut cmd = Command::new(place.program(MAIN));
        cmd.args(args).arg(switch).env_remove(DIR_VAR);
        spawn(&mut cmd)
    };
    match apply_files(place) {
        Applied::Done(version) if restart => {
            let child = start(STARTED);
            let result = child.map(|mut c| watch(place, version, &mut || c.try_wait().is_ok_and(|s| s.is_none()), FIRST_WINDOW).inspect_err(|_| {
                let _ = c.kill();
                let _ = c.wait();
            }));
            if !matches!(result, Ok(Ok(()))) {
                undo(place, version);
                drop(lock);
                let _ = start(SKIP);
            }
        }
        Applied::Done(_) => {}
        Applied::Later(note) | Applied::Failed(note) => {
            let _ = place.change(|s| s.note = note);
            drop(lock);
            if restart {
                let _ = start(SKIP);
            }
        }
    }
}

fn apply_files(place: &Place) -> Applied {
    let state = place.state();
    let Some(staged) = state.staged.clone().filter(|s| usable(place, &state, s.version) && state.pending.is_none()) else { return Applied::Later(String::new()) };
    // Was mit dem Hauptfenster endet, braucht dafür einen Augenblick; Sitzungsfenster bleiben
    let free = (0..100).any(|_| others(place, &[MAIN, SSH]).is_empty() || { std::thread::sleep(Duration::from_millis(100)); false });
    if !free {
        return Applied::Later("Update verschoben: Es sind noch Fenster offen.".into());
    }
    let version = staged.version;
    if !staged_ok(place, &staged) {
        let _ = place.change(|s| (s.staged, s.checked) = (None, String::new()));
        let _ = std::fs::remove_dir_all(place.staged_dir());
        return Applied::Failed("Das geladene Update war beschädigt und wurde gelöscht.".into());
    }
    let pending = Pending { from: place.version, to: version, dir: place.dir.clone(), done: false };
    let tries = place.change(|s| {
        s.pending = Some(pending);
        s.tries += 1;
        s.tries
    });
    // Ohne diesen Vermerk gäbe es nach einem Abbruch keinen Rückweg
    let Ok(tries) = tries else { return Applied::Later(String::new()) };
    if let Err(e) = install(place) {
        let _ = restore(place);
        let _ = place.change(|s| {
            s.pending = None;
            if tries >= MOST_TRIES {
                s.blocked.push(version);
            }
        });
        return Applied::Failed(format!("Version {version} ließ sich nicht installieren: {e}"));
    }
    if starts(&place.program(MAIN)) != Some(version) {
        // Startet auch die alte nicht, liegt es nicht an der neuen: Windows fährt gerade herunter, die Sitzung ist abgemeldet …
        if starts(&place.backup_dir().join(file_name(MAIN))) != Some(place.version) {
            let _ = restore(place);
            let _ = place.change(|s| (s.pending, s.tries) = (None, s.tries.saturating_sub(1)));
            #[cfg(windows)]
            set_registered(place, place.version);
            return Applied::Later(String::new());
        }
        undo(place, version);
        return Applied::Failed(place.state().note);
    }
    let _ = place.change(|s| {
        if let Some(p) = &mut s.pending {
            p.done = true;
        }
    });
    Applied::Done(version)
}

/// Zurück zur alten Version; diese hier wird nicht noch einmal versucht
fn undo(place: &Place, version: Version) {
    let back = restore(place);
    let _ = place.change(|s| {
        (s.pending, s.staged, s.tries) = (None, None, 0);
        if !s.blocked.contains(&version) {
            s.blocked.push(version);
        }
        s.note = match &back {
            Ok(()) => format!("Version {version} ließ sich nicht starten. Es läuft wieder {}.", place.version),
            Err(e) => format!("Version {version} ließ sich nicht starten, und die alte Version ließ sich nicht zurückholen: {e}"),
        };
    });
    let _ = std::fs::remove_dir_all(place.staged_dir());
    #[cfg(windows)]
    set_registered(place, place.version);
}

pub(super) fn watch_start(place: &Place, pid: u32, args: &[String]) {
    let Some(lock) = place.lock_within(APPLY_LOCK, Duration::from_secs(10)) else { return };
    let Some(version) = place.state().pending.map(|p| p.to) else { return };
    if watch(place, version, &mut || !exited(pid), FIRST_WINDOW).is_err() {
        end(pid);
        undo(place, version);
        drop(lock);
        let _ = spawn(Command::new(place.program(MAIN)).args(args).arg(SKIP).env_remove(DIR_VAR));
    }
}

/// Wartet auf das erste Fenster der neuen Version. Err: Sie ist vorher zu Ende gegangen oder kommt nicht voran.
pub(super) fn watch(place: &Place, version: Version, alive: &mut dyn FnMut() -> bool, wait: Duration) -> Result<(), ()> {
    let (sign, end) = (place.started_file(version), Instant::now() + wait);
    loop {
        let running = alive();
        // erst danach nachsehen: Es kann sich gleich nach dem Zeichen beendet haben
        if sign.exists() {
            let _ = std::fs::remove_file(sign);
            let _ = std::fs::remove_dir_all(place.staged_dir());
            return Ok(());
        }
        if !running || Instant::now() >= end {
            return Err(());
        }
        std::thread::sleep(Duration::from_millis(100));
    }
}

/// Probestart: Version, die das Programm danach nennt. None: Es startet nicht, stürzt ab oder antwortet nicht.
fn starts(program: &Path) -> Option<Version> {
    let mut cmd = Command::new(program);
    cmd.arg(PROBE).stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::null());
    let mut child = cmd.spawn().ok()?;
    let end = Instant::now() + Duration::from_secs(60);
    while child.try_wait().ok()?.is_none() {
        if Instant::now() >= end {
            let _ = child.kill();
            let _ = child.wait();
            return None;
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    let out = child.wait_with_output().ok()?;
    if !out.status.success() {
        return None;
    }
    Version::parse(String::from_utf8_lossy(&out.stdout).trim())
}

/// Alte Programme zurücklegen, soweit sie sich unterscheiden
fn restore(place: &Place) -> std::io::Result<()> {
    let backup = place.backup_dir();
    let mut result = Ok(());
    for file in PROGRAMS.map(file_name).into_iter().chain(cfg!(windows).then(|| "Uninstall.exe".to_string())) {
        let (from, to) = (backup.join(&file), place.dir.join(&file));
        let same = || Some(sha256(&from).ok()? == sha256(&to).ok()?);
        if !from.is_file() || same() == Some(true) {
            continue;
        }
        if let Err(e) = put(&from, &to) {
            result = Err(e);
        }
    }
    result
}

/// Datei ersetzen: daneben schreiben, auf den Datenträger bringen, umbenennen
fn put(from: &Path, to: &Path) -> std::io::Result<()> {
    let part = with_suffix(to, ".neu");
    std::fs::copy(from, &part)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&part, std::fs::Permissions::from_mode(0o755))?;
    }
    File::options().write(true).open(&part)?.sync_all()?;
    let mut result = std::fs::rename(&part, to);
    // Windows: Virenscanner halten eine eben beendete Datei manchmal noch fest
    for _ in 0..if cfg!(windows) { 30 } else { 0 } {
        if result.is_ok() {
            break;
        }
        std::thread::sleep(Duration::from_millis(100));
        result = std::fs::rename(&part, to);
    }
    if cfg!(windows) && result.is_err() {
        // läuft noch (Claude-Zugriff): Umbenennen geht, das Setup räumt den Rest beim nächsten Mal weg
        let aside = with_suffix(to, &format!(".alt-{}", &crate::model::new_id()[..8]));
        std::fs::rename(to, &aside)?;
        result = std::fs::rename(&part, to);
        if result.is_err() {
            let _ = std::fs::rename(&aside, to);
        }
    }
    if result.is_err() {
        let _ = std::fs::remove_file(&part);
    }
    result
}

fn with_suffix(path: &Path, suffix: &str) -> PathBuf {
    let mut s = path.as_os_str().to_os_string();
    s.push(suffix);
    s.into()
}

/// Windows: das Setup aus dem Release still ausführen, in denselben Ordner. Verknüpfungen bleiben, wie sie sind.
#[cfg(windows)]
fn install(place: &Place) -> Result<(), String> {
    let mut dir = std::ffi::OsString::from("/D=");
    dir.push(&place.dir);
    let mut child = Command::new(place.staged_dir().join(asset())).args(["/S", "/NOSTART", "/NODESKTOP", "/NOSTARTMENU"]).arg(dir).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null()).spawn().map_err(|e| e.to_string())?;
    for _ in 0..3000 {
        match child.try_wait().map_err(|e| e.to_string())? {
            Some(s) if s.success() => return Ok(()),
            Some(s) => return Err(format!("Das Setup meldet einen Fehler ({s}).")),
            None => std::thread::sleep(Duration::from_millis(100)),
        }
    }
    let _ = child.kill();
    let _ = child.wait();
    Err("Das Setup wird nicht fertig.".into())
}

/// Linux: die drei Programme aus dem Archiv holen und ersetzen
#[cfg(not(windows))]
fn install(place: &Place) -> Result<(), String> {
    let out = place.store.join("programme");
    let _ = std::fs::remove_dir_all(&out);
    let result = unpack(&place.staged_dir().join(asset()), &out).and_then(|()| PROGRAMS.iter().try_for_each(|p| put(&out.join(p), &place.program(p)).map_err(|e| e.to_string())));
    let _ = std::fs::remove_dir_all(&out);
    result
}

/// Nur die drei erwarteten Dateien, unter festen Namen: Pfade aus dem Archiv werden verglichen, nie benutzt
#[cfg(not(windows))]
pub(super) fn unpack(archive: &Path, out: &Path) -> Result<(), String> {
    let text = |e: std::io::Error| format!("Das Archiv ist unlesbar: {e}");
    std::fs::create_dir_all(out).map_err(text)?;
    let packed = File::open(archive).map_err(text)?;
    let mut tar = tar::Archive::new(flate2::read::GzDecoder::new(packed).take(4 * MOST_BYTES));
    let mut missing: Vec<&str> = PROGRAMS.to_vec();
    for entry in tar.entries().map_err(text)? {
        let mut entry = entry.map_err(text)?;
        let path = entry.path_bytes().into_owned();
        let Some(i) = missing.iter().position(|p| path == format!("{MAIN}/{p}").as_bytes()) else { continue };
        if entry.header().entry_type() != tar::EntryType::Regular {
            return Err("Das Archiv enthält statt eines Programms etwas anderes.".into());
        }
        let mut f = std::fs::OpenOptions::new().write(true).create_new(true).open(out.join(missing.remove(i))).map_err(text)?;
        std::io::copy(&mut entry, &mut f).map_err(text)?;
    }
    if missing.is_empty() { Ok(()) } else { Err(format!("Im Archiv fehlt {}.", missing.join(", "))) }
}

/// Version unter „Apps“, falls der Eintrag zu diesem Ordner gehört
#[cfg(windows)]
fn set_registered(place: &Place, v: Version) {
    let key = uninstall_key();
    let ours = crate::platform::registry_user_text(&key, "InstallLocation").is_some_and(|d| same_path(Path::new(&d), &place.dir));
    if ours && crate::platform::registry_user_text(&key, "DisplayVersion").is_some_and(|old| old != v.to_string()) {
        crate::platform::set_registry_user_text(&key, "DisplayVersion", &v.to_string());
    }
}

/// Prozess zu Ende? Unter Linux auch, wenn ihn nur noch niemand abgeholt hat
pub(super) fn exited(pid: u32) -> bool {
    #[cfg(not(windows))]
    if let Ok(stat) = std::fs::read_to_string(format!("/proc/{pid}/stat")) {
        return stat.rsplit_once(") ").is_some_and(|(_, rest)| rest.starts_with(['Z', 'X']));
    }
    !crate::launch::is_pid_alive(pid)
}

pub(super) fn end(pid: u32) {
    if exited(pid) {
        return;
    }
    crate::platform::end_process(pid);
    for _ in 0..50 {
        if exited(pid) {
            return;
        }
        std::thread::sleep(Duration::from_millis(100));
    }
}
