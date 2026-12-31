//! Ablageorte, getrennt von denen der beiden anderen Fassungen.
//! Windows: %APPDATA%\RemoteManagerIntegriert, %LOCALAPPDATA%\RemoteManagerIntegriert.
//! Linux: ~/.config/remote-manager-integriert, ~/.local/share/remote-manager-integriert, Laufzeitdaten in $XDG_RUNTIME_DIR (tmpfs).

use std::path::{Path, PathBuf};

/// Ordnername; der Testbau für Updates (docs/UPDATE.md §5) hat eigene Ordner und berührt nichts von einer echten Installation
pub const APP: &str = match (cfg!(windows), cfg!(feature = "updatetest")) {
    (true, false) => "RemoteManagerIntegriert",
    (false, false) => "remote-manager-integriert",
    (true, true) => "RemoteManagerIntegriert-Updatetest",
    (false, true) => "remote-manager-integriert-updatetest",
};

fn ensure(p: PathBuf) -> PathBuf {
    if !p.exists() {
        let _ = std::fs::create_dir_all(&p);
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let _ = std::fs::set_permissions(&p, std::fs::Permissions::from_mode(0o700));
        }
    }
    p
}

/// Tresor und Sicherungen (wird bei Roaming-Profilen mitgenommen)
pub fn data_dir() -> PathBuf {
    ensure(dirs::config_dir().unwrap_or_else(|| PathBuf::from(".")).join(APP))
}

/// Rechnerbezogen: Auto-Entsperren, Fensterzustand
pub fn local_dir() -> PathBuf {
    ensure(dirs::data_local_dir().unwrap_or_else(|| PathBuf::from(".")).join(APP))
}

/// Kurzlebige Startpakete und Schlüsseldateien – nur für den eigenen Benutzer zugänglich
pub fn secret_dir() -> PathBuf {
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        let p = ensure(dirs::runtime_dir().map(|rt| rt.join(APP)).unwrap_or_else(|| local_dir().join("tmp")));
        // Ordner muss uns gehören und darf kein Symlink sein – sonst könnte ein anderer Benutzer Pakete/Schlüssel unterschieben
        let ok = std::fs::symlink_metadata(&p).map(|m| m.is_dir() && !m.file_type().is_symlink() && m.uid() == unsafe { libc::geteuid() }).unwrap_or(false);
        if !ok {
            eprintln!("Unsicherer Ordner {} – nicht verwendet", p.display());
            let fallback = ensure(local_dir().join(format!("tmp-{}", unsafe { libc::geteuid() })));
            crate::platform::restrict_dir_to_user(&fallback);
            return fallback;
        }
        crate::platform::restrict_dir_to_user(&p); // 0700, auch wenn der Ordner schon existierte
        p
    }
    #[cfg(windows)]
    {
        // Rechte einmal je Programmstart setzen
        static RESTRICTED: std::sync::Once = std::sync::Once::new();
        let p = ensure(local_dir().join("tmp"));
        RESTRICTED.call_once(|| crate::platform::restrict_dir_to_user(&p));
        p
    }
}

pub fn default_vault() -> PathBuf {
    data_dir().join("vault.rmv")
}

pub fn absolute(p: &Path) -> PathBuf {
    std::path::absolute(p).unwrap_or_else(|_| p.to_path_buf())
}

/// Netzwerk- oder Gerätepfad (`\\server\…`, `//server/…` und die Mischformen `\/…`, `/\…`, die Windows genauso
/// behandelt)? Solche Pfade aus fremden Dateien werden nie angefasst: schon das Nachsehen meldet den Benutzer am fremden
/// Server an. Auch `\??\UNC\…` führt dorthin.
pub fn is_network_path(path: &str) -> bool {
    let path = path.trim_start().replace('/', "\\");
    path.starts_with("\\\\") || path.starts_with("\\??\\")
}

/// Kleine Einstellungsdatei ersetzen: erst daneben schreiben, dann umbenennen. So bleibt bei einem Abbruch mitten im
/// Schreiben die alte Datei stehen (eine halbe wäre unlesbar – die Verbindung gälte dann als „nicht eingerichtet“).
pub fn write_replace(path: &Path, text: &str) -> std::io::Result<()> {
    let mut tmp = path.to_path_buf().into_os_string();
    tmp.push(".tmp");
    let tmp = PathBuf::from(tmp);
    std::fs::write(&tmp, text)?;
    std::fs::rename(&tmp, path)
}

/// Programm neben der laufenden EXE (z. B. der SSH-Helfer)
pub fn sibling_exe(name: &str) -> PathBuf {
    let exe = std::env::current_exe().unwrap_or_else(|_| PathBuf::from(name));
    let dir = exe.parent().map(Path::to_path_buf).unwrap_or_default();
    let file = if cfg!(windows) { format!("{name}.exe") } else { name.to_string() };
    dir.join(file)
}

#[cfg(test)]
mod tests {
    #[test]
    fn network_paths_in_every_spelling() {
        for path in [r"\\pc\c$\k", "//pc/k", r"\/pc\k", r" \\pc\k", r"\\?\UNC\pc\k", r"\??\UNC\pc\k", "/??/UNC/pc/k"] {
            assert!(super::is_network_path(path), "{path}");
        }
        for path in [r"C:\Benutzer\k", "/home/ich/k", r"\Benutzer\k", "k", ""] {
            assert!(!super::is_network_path(path), "{path}");
        }
    }
}
