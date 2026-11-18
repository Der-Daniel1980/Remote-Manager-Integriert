//! Übergabe vom Manager an den SSH-Helfer. Windows: DPAPI-verschlüsselt; Linux: Datei mit 0600 im $XDG_RUNTIME_DIR (tmpfs).
//! Der Helfer liest das Paket und löscht es sofort.

use base64::Engine;
use base64::engine::general_purpose::STANDARD as B64;
use std::io::Write;
use std::path::{Path, PathBuf};
use zeroize::Zeroize;

#[derive(Default, Clone)]
pub struct SshPackage {
    pub title: String,
    pub ssh_exe: String,
    pub args: Vec<String>,
    pub private_key: String,
    pub password: String,
    pub passphrase: String,
    pub auto_fill: bool,
    pub pause_on_error: bool,
    pub created: i64,
    /// Kennwort nur für Abfragen dieses Hosts herausgeben
    pub target_host: String,
}

impl Drop for SshPackage {
    fn drop(&mut self) {
        self.private_key.zeroize();
        self.password.zeroize();
        self.passphrase.zeroize();
    }
}

/// Datei, die nur der eigene Benutzer lesen kann
pub fn write_user_only(path: &Path, content: &[u8]) -> std::io::Result<()> {
    let mut o = std::fs::OpenOptions::new();
    o.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        o.mode(0o600);
    }
    let mut f = o.open(path)?;
    f.write_all(content)?;
    f.sync_all()
}

pub fn wipe_and_delete(path: &Path) {
    if let Ok(meta) = std::fs::metadata(path) {
        if let Ok(mut f) = std::fs::OpenOptions::new().write(true).open(path) {
            let _ = f.write_all(&vec![0u8; meta.len() as usize]);
            let _ = f.sync_all();
        }
        let _ = std::fs::remove_file(path);
    }
}

fn enc(s: &str) -> String {
    B64.encode(s.as_bytes())
}

fn dec(s: &str) -> String {
    String::from_utf8(B64.decode(s.trim()).unwrap_or_default()).unwrap_or_default()
}

impl SshPackage {
    fn serialize(&self) -> String {
        let mut s = String::new();
        for (k, v) in [
            ("title", &self.title),
            ("ssh", &self.ssh_exe),
            ("key", &self.private_key),
            ("pw", &self.password),
            ("pp", &self.passphrase),
            ("target", &self.target_host),
        ] {
            s.push_str(&format!("{k}={}\n", enc(v)));
        }
        s.push_str(&format!("autofill={}\npause={}\ncreated={}\n", self.auto_fill, self.pause_on_error, self.created));
        for a in &self.args {
            s.push_str(&format!("arg={}\n", enc(a)));
        }
        s
    }

    fn deserialize(text: &str) -> SshPackage {
        let mut p = SshPackage::default();
        for line in text.lines() {
            let Some((k, v)) = line.split_once('=') else { continue };
            match k {
                "title" => p.title = dec(v),
                "ssh" => p.ssh_exe = dec(v),
                "key" => p.private_key = dec(v),
                "pw" => p.password = dec(v),
                "pp" => p.passphrase = dec(v),
                "target" => p.target_host = dec(v),
                "autofill" => p.auto_fill = v == "true",
                "pause" => p.pause_on_error = v == "true",
                "created" => p.created = v.parse().unwrap_or(0),
                "arg" => p.args.push(dec(v)),
                _ => {}
            }
        }
        p
    }

    pub fn write(&mut self) -> Result<PathBuf, String> {
        self.created = chrono::Utc::now().timestamp();
        let mut plain = self.serialize().into_bytes();
        #[cfg(windows)]
        let content = crate::platform::protect(&plain, "SshLaunch")?;
        #[cfg(not(windows))]
        let content = plain.clone();
        plain.zeroize();
        let path = crate::paths::secret_dir().join(format!("ssh-{}.rml", crate::model::new_id()));
        write_user_only(&path, &content).map_err(|e| e.to_string())?;
        Ok(path)
    }

    pub fn read_and_delete(path: &Path) -> Result<SshPackage, String> {
        let content = std::fs::read(path).map_err(|e| format!("Startpaket nicht lesbar: {e}"))?;
        wipe_and_delete(path);
        #[cfg(windows)]
        let mut plain = crate::platform::unprotect(&content, "SshLaunch")?;
        #[cfg(not(windows))]
        let mut plain = content;
        let p = SshPackage::deserialize(&String::from_utf8_lossy(&plain));
        plain.zeroize();
        if (chrono::Utc::now().timestamp() - p.created).abs() > 300 {
            return Err("Startpaket ist abgelaufen.".into());
        }
        Ok(p)
    }
}

/// Wonach ssh über SSH_ASKPASS fragt – soweit wir darauf antworten dürfen
#[derive(Debug, PartialEq, Clone, Copy)]
pub enum Asked {
    Nothing,
    Password,
    Passphrase,
}

/// Ordnet eine Abfrage von ssh ein. Eigene Abfragen von ssh lauten „benutzer@host's password:“ und
/// „Enter passphrase for key '…':“. Abfragen, die ein Server schickt (keyboard-interactive), stellt ssh
/// „(benutzer@host) “ voran – der Text dahinter stammt vom Server, also womöglich von einer Zwischenstation, die damit
/// Kennwort oder Passphrase des Ziels erfragen will. Darum zählt der Host nur an den Stellen, die ssh selbst schreibt,
/// und er muss genau stimmen (nicht nur als Anfang: „srv1“ ist nicht „srv10“).
pub fn asked(prompt: &str, target_host: &str) -> Asked {
    let p = prompt.trim().to_lowercase();
    let host = target_host.trim().to_lowercase();
    let is_target = |who: &str| !host.is_empty() && who.rsplit_once('@').is_some_and(|(_, h)| h == host);
    // Ja/Nein-Abfragen (Hostschlüssel) nie mit einem Geheimnis beantworten
    if p.contains("yes/no") {
        return Asked::Nothing;
    }
    if let Some(rest) = p.strip_prefix('(') {
        // vom Server: das Kennwort nur dem Zielhost, die Passphrase des Schlüssels keinem Server
        let Some((who, text)) = rest.split_once(") ") else { return Asked::Nothing };
        let wants_password = ["password", "passwort", "kennwort"].iter().any(|w| text.contains(w));
        return if is_target(who) && wants_password && !text.contains("passphrase") { Asked::Password } else { Asked::Nothing };
    }
    if let Some(who) = p.strip_suffix("'s password:") {
        return if is_target(who) { Asked::Password } else { Asked::Nothing };
    }
    if p.starts_with("enter passphrase") {
        return Asked::Passphrase;
    }
    Asked::Nothing
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn askpass_prompts() {
        // ssh selbst
        assert_eq!(asked("admin@srv1's password: ", "srv1"), Asked::Password);
        assert_eq!(asked("Admin@SRV1.Firma.example's password:", "srv1.firma.example"), Asked::Password);
        assert_eq!(asked("Enter passphrase for key 'C:/Users/x/key-1-ab': ", "srv1"), Asked::Passphrase);
        assert_eq!(asked("Enter passphrase: ", ""), Asked::Passphrase);
        // anderer Host – auch wenn der Zielname nur der Anfang ist
        assert_eq!(asked("admin@srv10's password: ", "srv1"), Asked::Nothing);
        assert_eq!(asked("admin@jump's password: ", "srv1"), Asked::Nothing);
        assert_eq!(asked("admin@srv1's password: ", ""), Asked::Nothing);
        // vom Server geschickt (keyboard-interactive): nur der Zielhost bekommt das Kennwort
        assert_eq!(asked("(admin@srv1) Password: ", "srv1"), Asked::Password);
        assert_eq!(asked("(admin@jump) x@srv1 password: ", "srv1"), Asked::Nothing);
        assert_eq!(asked("(admin@jump) Enter passphrase: ", "srv1"), Asked::Nothing);
        assert_eq!(asked("(admin@srv1) Enter passphrase for key: ", "srv1"), Asked::Nothing);
        // Hostschlüssel und Unbekanntes
        assert_eq!(asked("Are you sure you want to continue connecting (yes/no/[fingerprint])? ", "srv1"), Asked::Nothing);
        assert_eq!(asked("Password: ", "srv1"), Asked::Nothing);
    }
}
