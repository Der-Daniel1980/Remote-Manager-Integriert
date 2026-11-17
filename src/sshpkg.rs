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
