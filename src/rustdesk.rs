//! Start des installierten RustDesk-Clients (docs/RUSTDESK.md §2). Es wird nur das fertige Programm aufgerufen.
//! Auf der Befehlszeile steht ausschließlich die Aktion und die RustDesk-ID, nie ein Kennwort: RustDesk fragt selbst danach
//! oder die Verbindung wird am Zielgerät bestätigt.

use crate::model::{clean_rustdesk_id, rustdesk_id_problem};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

/// Was der Client öffnen soll
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum Action {
    #[default]
    Control,
    Files,
    /// ab Client 1.4.3
    Terminal,
}

impl Action {
    pub fn label(self) -> &'static str {
        match self {
            Action::Control => "Fernsteuerung",
            Action::Files => "Dateiübertragung",
            Action::Terminal => "Terminal",
        }
    }

    fn switch(self) -> &'static str {
        match self {
            Action::Control => "--connect",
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
    let args = args(id, action)?;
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn arguments() {
        assert_eq!(args("123 456 789", Action::Control).unwrap(), ["--connect", "123456789"]);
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
