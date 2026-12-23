//! Start des installierten RustDesk-Clients (docs/RUSTDESK.md §2): auf Wunsch die Fernsteuerung und alles, was die eingebauten
//! Fenster (`session`) nicht können, also Dateien und Terminal zu einer IP-Adresse oder `id@server`; dazu die Frage nach der eigenen
//! ID. Es wird nur das fertige Programm aufgerufen.
//! Auf der Befehlszeile steht ausschließlich die Aktion und die RustDesk-ID, nie ein Kennwort: RustDesk fragt selbst danach
//! oder die Verbindung wird am Zielgerät bestätigt.

use crate::model::{clean_rustdesk_id, rustdesk_id_problem};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

/// Was geöffnet werden soll; welches Programm das macht, sagt `session::kind_for`
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum Action {
    /// Fernsteuerung
    #[default]
    Control,
    /// Fernsteuerung im installierten Client
    Client,
    Files,
    /// im installierten Client ab Version 1.4.3
    Terminal,
}

impl Action {
    pub fn label(self) -> &'static str {
        match self {
            Action::Control | Action::Client => "Fernsteuerung",
            Action::Files => "Dateiübertragung",
            Action::Terminal => "Terminal",
        }
    }

    fn switch(self) -> &'static str {
        match self {
            Action::Control | Action::Client => "--connect",
            Action::Files => "--file-transfer",
            Action::Terminal => "--terminal",
        }
    }
}

/// Argumente für den Client
pub fn args(id: &str, action: Action) -> Result<[String; 2], String> {
    if let Some(p) = rustdesk_id_problem(id) {
        return Err(p);
    }
    Ok([action.switch().into(), clean_rustdesk_id(id)])
}

/// Der eingestellte Pfad gilt nur für diesen Rechner und steht deshalb nicht im Tresor
fn config_file() -> PathBuf {
    crate::paths::local_dir().join("rustdesk-client.txt")
}

/// Selbst eingestellter Pfad des Clients; leer = automatisch suchen
pub fn configured_path() -> String {
    std::fs::read_to_string(config_file()).unwrap_or_default().trim().to_string()
}

pub fn set_configured_path(path: &str) -> std::io::Result<()> {
    let path = path.trim();
    if path.is_empty() {
        return match std::fs::remove_file(config_file()) {
            Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(e),
            _ => Ok(()),
        };
    }
    crate::paths::write_replace(&config_file(), path)
}

/// Übliche Orte des Clients auf diesem Rechner, der wahrscheinlichste zuerst
fn candidates() -> Vec<PathBuf> {
    let mut v: Vec<PathBuf> = Vec::new();
    #[cfg(windows)]
    {
        for (key, value) in [
            ("SOFTWARE\\RustDesk\\InstallState\\RustDesk", "InstallLocation"),
            ("SOFTWARE\\Microsoft\\Windows\\CurrentVersion\\Uninstall\\RustDesk", "InstallLocation"),
            ("SOFTWARE\\WOW6432Node\\Microsoft\\Windows\\CurrentVersion\\Uninstall\\RustDesk", "InstallLocation"),
        ] {
            if let Some(dir) = crate::platform::registry_text(key, value) {
                v.push(PathBuf::from(dir.trim_matches('"')).join("RustDesk.exe"));
            }
        }
        for var in ["ProgramFiles", "ProgramW6432", "ProgramFiles(x86)"] {
            if let Some(dir) = std::env::var_os(var) {
                v.push(PathBuf::from(dir).join("RustDesk").join("RustDesk.exe"));
            }
        }
    }
    #[cfg(not(windows))]
    {
        v.push("/usr/bin/rustdesk".into());
        v.push("/usr/share/rustdesk/rustdesk".into());
    }
    v.extend(crate::launch::find_in_path("rustdesk"));
    #[cfg(not(windows))]
    {
        // Flatpak legt Startprogramme an, die alle Argumente weiterreichen
        const FLATPAK: &str = "flatpak/exports/bin/com.rustdesk.RustDesk";
        v.push(Path::new("/var/lib").join(FLATPAK));
        v.extend(dirs::data_local_dir().map(|d| d.join(FLATPAK)));
    }
    v
}

/// Automatisch gefundener Client
pub fn detect() -> Option<PathBuf> {
    candidates().into_iter().find(|p| p.is_file())
}

/// Client für den Start: der eingestellte Pfad, sonst der gefundene. Ein falsch eingestellter Pfad ist ein Fehler – statt
/// stillschweigend ein anderes Programm zu starten.
pub fn client() -> Result<PathBuf, String> {
    let own = configured_path();
    if own.is_empty() {
        return detect().ok_or_else(|| {
            "Der RustDesk-Client wurde auf diesem Rechner nicht gefunden.\n\n\
             Bitte RustDesk installieren oder unter „Einstellungen → RustDesk“ den Pfad des Programms angeben."
                .to_string()
        });
    }
    check_path(&own)
}

/// Eingestellten Pfad prüfen
pub fn check_path(path: &str) -> Result<PathBuf, String> {
    let p = PathBuf::from(path.trim().trim_matches('"'));
    if p.is_absolute() && p.is_file() {
        return Ok(p);
    }
    Err(format!("Der eingestellte RustDesk-Client wurde nicht gefunden:\n{}\n\nBitte unter „Einstellungen → RustDesk“ den Pfad prüfen oder das Feld leeren (dann wird er gesucht).", p.display()))
}

/// Client starten. Läuft RustDesk schon, übergibt der neue Prozess den Auftrag und endet sofort – sein Rückgabewert sagt
/// deshalb nichts darüber, ob die Verbindung zustande kam.
pub fn start(id: &str, action: Action) -> Result<(), String> {
    start_with(&client()?, id, action)
}

pub fn start_with(exe: &Path, id: &str, action: Action) -> Result<(), String> {
    run(exe, &args(id, action)?)
}

fn run(exe: &Path, args: &[String]) -> Result<(), String> {
    let mut cmd = Command::new(exe);
    cmd.args(args).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null());
    if let Some(dir) = exe.parent().filter(|d| d.is_dir()) {
        cmd.current_dir(dir);
    }
    let mut child = cmd.spawn().map_err(|e| format!("{} konnte nicht gestartet werden: {e}", exe.display()))?;
    // abholen, sonst bliebe unter Linux ein beendeter Prozess stehen
    std::thread::spawn(move || {
        let _ = child.wait();
    });
    Ok(())
}

/// Hauptfenster des installierten RustDesk öffnen
pub fn open() -> Result<(), String> {
    run(&client()?, &[])
}

/// Eigene ID dieses Rechners, wie sie das installierte RustDesk mit `--get-id` ausgibt
pub fn own_id() -> Result<String, String> {
    own_id_from(&client()?, Duration::from_secs(10))
}

pub fn own_id_from(exe: &Path, patience: Duration) -> Result<String, String> {
    let fail = |e: std::io::Error| format!("RustDesk konnte nicht nach der ID gefragt werden: {e}");
    let mut cmd = Command::new(exe);
    cmd.arg("--get-id").stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::null());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(crate::platform::CREATE_NO_WINDOW);
    }
    let mut child = cmd.spawn().map_err(fail)?;
    let (tx, rx) = std::sync::mpsc::channel();
    if let Some(out) = child.stdout.take() {
        std::thread::spawn(move || {
            use std::io::Read;
            let mut text = Vec::new();
            let _ = out.take(64 * 1024).read_to_end(&mut text);
            let _ = tx.send(String::from_utf8_lossy(&text).into_owned());
        });
    }
    let end = Instant::now() + patience;
    while child.try_wait().map_err(fail)?.is_none() {
        if Instant::now() >= end {
            let _ = child.kill();
            let _ = child.wait();
            return Err("RustDesk hat auf die Frage nach der ID nicht geantwortet.".into());
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    let text = rx.recv_timeout(Duration::from_secs(1)).unwrap_or_default();
    parse_own_id(&text).ok_or_else(|| "RustDesk hat noch keine ID. Bitte RustDesk einmal öffnen und kurz warten.".into())
}

/// Die ID steht allein in einer Zeile; davor könnten Meldungen stehen
fn parse_own_id(out: &str) -> Option<String> {
    let line = out.lines().map(str::trim).rfind(|l| !l.is_empty())?;
    (line.len() >= 6 && line.chars().all(|c| c.is_ascii_alphanumeric() || "-_".contains(c)) && rustdesk_id_problem(line).is_none()).then(|| line.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn own_id_is_one_clean_line() {
        assert_eq!(parse_own_id("123456789\r\n").as_deref(), Some("123456789"));
        assert_eq!(parse_own_id("Hinweis: irgendwas\nmein-pc_1\n\n").as_deref(), Some("mein-pc_1"));
        for bad in ["", "\n", "kein Wort allein", "--id", "12", "123456?password=x"] {
            assert_eq!(parse_own_id(bad), None, "{bad}");
        }
    }

    /// Gegen Platzhalter, nie gegen das installierte RustDesk
    #[cfg(unix)]
    #[test]
    fn own_id_from_a_program() {
        use std::os::unix::fs::PermissionsExt;
        let dir = std::env::temp_dir().join(format!("rm-id-{}", crate::model::new_id()));
        std::fs::create_dir_all(&dir).unwrap();
        let ask = |name: &str, body: &str| {
            let p = dir.join(name);
            std::fs::write(&p, format!("#!/bin/sh\n{body}\n")).unwrap();
            std::fs::set_permissions(&p, std::fs::Permissions::from_mode(0o755)).unwrap();
            own_id_from(&p, Duration::from_secs(1))
        };
        assert_eq!(ask("gut", "[ \"$*\" = --get-id ] && echo 987654321").unwrap(), "987654321");
        assert!(ask("leer", "echo").unwrap_err().contains("noch keine ID"));
        let start = Instant::now();
        assert!(ask("haengt", "exec sleep 20").unwrap_err().contains("nicht geantwortet"));
        assert!(start.elapsed() < Duration::from_secs(5));
        assert!(own_id_from(&dir.join("fehlt"), Duration::from_secs(1)).is_err());
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn arguments() {
        assert_eq!(args("123 456 789", Action::Control).unwrap(), ["--connect", "123456789"]);
        assert_eq!(args("123456789", Action::Client).unwrap(), ["--connect", "123456789"]);
        assert_eq!(args(" mein-pc ", Action::Files).unwrap(), ["--file-transfer", "mein-pc"]);
        assert_eq!(args("123456789", Action::Terminal).unwrap(), ["--terminal", "123456789"]);
        assert!(args("--password", Action::Control).is_err() && args("1?password=x", Action::Control).is_err() && args("", Action::Files).is_err());
    }

    #[test]
    fn wrong_path_is_an_error() {
        assert!(check_path("rustdesk").is_err(), "nur vollständige Pfade");
        let e = check_path(if cfg!(windows) { "C:\\gibt\\es\\nicht\\RustDesk.exe" } else { "/gibt/es/nicht/rustdesk" }).unwrap_err();
        assert!(e.contains("Einstellungen → RustDesk"), "{e}");
        let me = std::env::current_exe().unwrap();
        assert_eq!(check_path(&format!("\"{}\"", me.display())).unwrap(), me);
    }
}
