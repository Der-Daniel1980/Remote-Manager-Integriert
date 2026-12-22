//! Gespeicherte Cloud-Anmeldungen je Tresor (Nextcloud-App-Passwort, OneDrive-Refresh-Token) im Systemspeicher –
//! docs/SYNC.md §4.1 und §6.1: Windows DPAPI (CurrentUser) in `<art>-<TresorId>.bin`, Linux Secret Service (`secret-tool`).

use std::path::Path;

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Kind {
    Nextcloud,
    OneDrive,
    /// gemerktes Master-Passwort von Bitwarden (docs/PASSWORTMANAGER.md §3)
    Bitwarden,
    /// privater OpenPGP-Schlüssel für Passbolt
    PassboltKey,
    /// gemerkte Passphrase des Passbolt-Schlüssels
    Passbolt,
    /// TOTP-Geheimnis für Passbolt (Mfa=secret)
    PassboltTotp,
}

impl Kind {
    /// Dateiname bzw. Attribut im Secret Service
    fn key(self) -> &'static str {
        match self {
            Kind::Nextcloud => "nextcloud",
            Kind::OneDrive => "onedrive",
            Kind::Bitwarden => "bitwarden",
            Kind::PassboltKey => "passbolt-key",
            Kind::Passbolt => "passbolt",
            Kind::PassboltTotp => "passbolt-totp",
        }
    }

    /// Teil der DPAPI-Entropie bzw. der Beschriftung
    fn purpose(self) -> &'static str {
        match self {
            Kind::Nextcloud => "Nextcloud",
            Kind::OneDrive => "OneDrive",
            Kind::Bitwarden => "Bitwarden",
            Kind::PassboltKey => "PassboltKey",
            Kind::Passbolt => "Passbolt",
            Kind::PassboltTotp => "PassboltTotp",
        }
    }
}

#[cfg(windows)]
fn file(vault: &Path, kind: Kind) -> (std::path::PathBuf, String) {
    let (id, full) = crate::vault::path_id(vault);
    (crate::paths::local_dir().join(format!("{}-{id}.bin", kind.key())), format!("{}|{full}", kind.purpose()))
}

#[cfg(windows)]
pub fn store(vault: &Path, kind: Kind, secret: &str) -> Result<(), String> {
    let (path, purpose) = file(vault, kind);
    let enc = crate::platform::protect(secret.as_bytes(), &purpose)?;
    std::fs::write(path, enc).map_err(|e| e.to_string())
}

#[cfg(windows)]
pub fn load(vault: &Path, kind: Kind) -> Option<String> {
    let (path, purpose) = file(vault, kind);
    let enc = std::fs::read(path).ok()?;
    String::from_utf8(crate::platform::unprotect(&enc, &purpose).ok()?).ok()
}

#[cfg(windows)]
pub fn clear(vault: &Path, kind: Kind) {
    crate::sshpkg::wipe_and_delete(&file(vault, kind).0);
}

#[cfg(not(windows))]
pub fn store(vault: &Path, kind: Kind, secret: &str) -> Result<(), String> {
    use std::io::Write;
    use std::process::{Command, Stdio};
    let (id, full) = crate::vault::path_id(vault);
    let mut child = Command::new("secret-tool")
        .args(["store", &format!("--label=Remote Manager Integriert {} ({full})", kind.purpose()), "application", "remote-manager-integriert", kind.key(), &id])
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|_| format!("secret-tool nicht gefunden – bitte „libsecret-tools“ installieren (für die {}-Anmeldung).", kind.purpose()))?;
    child.stdin.take().unwrap().write_all(secret.as_bytes()).map_err(|e| e.to_string())?;
    let out = child.wait_with_output().map_err(|e| e.to_string())?;
    if out.status.success() { Ok(()) } else { Err(format!("Secret Service: {}", String::from_utf8_lossy(&out.stderr))) }
}

#[cfg(not(windows))]
pub fn load(vault: &Path, kind: Kind) -> Option<String> {
    let (id, _) = crate::vault::path_id(vault);
    let out = std::process::Command::new("secret-tool").args(["lookup", "application", "remote-manager-integriert", kind.key(), &id]).output().ok()?;
    out.status.success().then(|| String::from_utf8_lossy(&out.stdout).trim_end_matches('\n').to_string())
}

#[cfg(not(windows))]
pub fn clear(vault: &Path, kind: Kind) {
    let (id, _) = crate::vault::path_id(vault);
    let _ = std::process::Command::new("secret-tool").args(["clear", "application", "remote-manager-integriert", kind.key(), &id]).output();
}
