//! Verschlüsselter Tresor – Dateiformat identisch zur C#-Version:
//! PBKDF2-HMAC-SHA256 (600.000 Runden) → Hauptschlüssel → HMAC-abgeleitete Schlüssel für AES-256-CBC und HMAC-SHA256.

use crate::model::VaultData;
use crate::{options, paths, platform, xml};
use aes::cipher::{block_padding::Pkcs7, BlockModeDecrypt, BlockModeEncrypt, KeyIvInit};
use base64::Engine;
use base64::engine::general_purpose::STANDARD as B64;
use hmac::{Hmac, KeyInit, Mac};
use sha2::{Digest, Sha256};
use std::path::{Path, PathBuf};
use zeroize::Zeroize;

pub const DEFAULT_ITERATIONS: u32 = 600_000;

#[derive(Debug)]
pub enum VaultError {
    WrongPassword,
    Other(String),
}

impl std::fmt::Display for VaultError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            VaultError::WrongPassword => write!(f, "Das Master-Passwort ist falsch (oder die Tresordatei wurde verändert)."),
            VaultError::Other(s) => write!(f, "{s}"),
        }
    }
}

impl From<String> for VaultError {
    fn from(s: String) -> Self {
        VaultError::Other(s)
    }
}

impl From<std::io::Error> for VaultError {
    fn from(e: std::io::Error) -> Self {
        VaultError::Other(e.to_string())
    }
}

pub struct Vault {
    pub path: PathBuf,
    pub data: VaultData,
    master: [u8; 32],
    salt: Vec<u8>,
    iterations: u32,
    /// Schlüssel (Salt, Runden) von vor einer Passwortänderung in dieser Sitzung – die Nextcloud-Datei kann ihn noch haben
    previous: Option<([u8; 32], Vec<u8>, u32)>,
}

impl Drop for Vault {
    fn drop(&mut self) {
        self.master.zeroize();
        if let Some((k, _, _)) = &mut self.previous {
            k.zeroize();
        }
    }
}

struct VaultFile {
    iterations: u32,
    salt: Vec<u8>,
    iv: Vec<u8>,
    data: Vec<u8>,
    mac: Vec<u8>,
}

pub fn derive(password: &str, salt: &[u8], iterations: u32) -> [u8; 32] {
    let mut key = [0u8; 32];
    pbkdf2::pbkdf2_hmac::<Sha256>(password.as_bytes(), salt, iterations, &mut key);
    key
}

fn hmac(key: &[u8], parts: &[&[u8]]) -> [u8; 32] {
    let mut m = <Hmac<Sha256> as KeyInit>::new_from_slice(key).expect("HMAC-Schlüssel");
    for p in parts {
        m.update(p);
    }
    let mut out = [0u8; 32];
    out.copy_from_slice(&m.finalize().into_bytes());
    out
}

fn split_keys(master: &[u8; 32]) -> ([u8; 32], [u8; 32]) {
    (hmac(master, &[b"RemoteManager vault enc v1"]), hmac(master, &[b"RemoteManager vault mac v1"]))
}

fn compute_mac(mac_key: &[u8], f: &VaultFile) -> [u8; 32] {
    let header = format!("RMV1|{}|{}|{}|", f.iterations, B64.encode(&f.salt), B64.encode(&f.iv));
    hmac(mac_key, &[header.as_bytes(), &f.data])
}

fn fixed_eq(a: &[u8], b: &[u8]) -> bool {
    a.len() == b.len() && a.iter().zip(b).fold(0u8, |acc, (x, y)| acc | (x ^ y)) == 0
}

fn random(n: usize) -> Vec<u8> {
    let mut v = vec![0u8; n];
    rand::fill(&mut v[..]);
    v
}

impl VaultFile {
    fn read(path: &Path) -> Result<VaultFile, VaultError> {
        let text = std::fs::read_to_string(path)?;
        Self::parse(&text)
    }

    fn parse(text: &str) -> Result<VaultFile, VaultError> {
        let root = xml::parse(text.trim_start_matches('\u{feff}'))?;
        if root.name != "RemoteManagerVault" || root.attr("format") != "1" {
            return Err(VaultError::Other("Keine gültige RemoteManager-Tresordatei.".into()));
        }
        let get = |n: &str| -> Result<Vec<u8>, VaultError> {
            let t = root.child_text(n);
            B64.decode(t.trim()).map_err(|_| VaultError::Other(format!("Tresordatei unvollständig ({n})")))
        };
        // Plausibilität: verhindert, dass eine manipulierte Datei das Entsperren minutenlang blockiert
        let iterations: u32 = root.attr("iterations").parse().map_err(|_| VaultError::Other("Tresordatei: Runden fehlen".into()))?;
        if !(100_000..=10_000_000).contains(&iterations) {
            return Err(VaultError::Other("Tresordatei: ungültige Rundenzahl.".into()));
        }
        Ok(VaultFile {
            iterations,
            salt: get("Salt")?,
            iv: get("IV")?,
            data: get("Data")?,
            mac: get("MAC")?,
        })
    }

    fn to_xml(&self) -> String {
        format!(
            "<?xml version=\"1.0\" encoding=\"utf-8\"?>\r\n<RemoteManagerVault format=\"1\" kdf=\"PBKDF2-HMAC-SHA256\" iterations=\"{}\" cipher=\"AES-256-CBC + HMAC-SHA256\">\r\n  <Salt>{}</Salt>\r\n  <IV>{}</IV>\r\n  <Data>{}</Data>\r\n  <MAC>{}</MAC>\r\n</RemoteManagerVault>",
            self.iterations,
            B64.encode(&self.salt),
            B64.encode(&self.iv),
            B64.encode(&self.data),
            B64.encode(&self.mac)
        )
    }
}

impl Vault {
    pub fn exists(path: &Path) -> bool {
        path.exists()
    }

    pub fn create(path: &Path, password: &str) -> Result<Vault, VaultError> {
        let salt = random(16);
        let mut data = VaultData::default();
        options::fill_factory_defaults(&mut data);
        let v = Vault { path: path.to_path_buf(), data, master: derive(password, &salt, DEFAULT_ITERATIONS), salt, iterations: DEFAULT_ITERATIONS, previous: None };
        v.save()?;
        Ok(v)
    }

    pub fn unlock(path: &Path, password: &str) -> Result<Vault, VaultError> {
        let f = VaultFile::read(path)?;
        let key = derive(password, &f.salt, f.iterations);
        let mut v = Self::open_with_key(path, f, key)?;
        // ältere Tresore mit weniger Runden beim Entsperren auf den aktuellen Stand bringen
        if v.iterations < DEFAULT_ITERATIONS {
            v.salt = random(16);
            v.iterations = DEFAULT_ITERATIONS;
            v.master.zeroize();
            v.master = derive(password, &v.salt, v.iterations);
            v.save()?;
        }
        Ok(v)
    }

    fn open_with_key(path: &Path, f: VaultFile, mut key: [u8; 32]) -> Result<Vault, VaultError> {
        let (mut enc, mut mac) = split_keys(&key);
        let expected = compute_mac(&mac, &f);
        mac.zeroize();
        if !fixed_eq(&expected, &f.mac) {
            enc.zeroize();
            key.zeroize();
            return Err(VaultError::WrongPassword);
        }
        let mut plain = cbc::Decryptor::<aes::Aes256>::new(&enc.into(), f.iv.as_slice().try_into().map_err(|_| VaultError::Other("IV ungültig".into()))?)
            .decrypt_padded_vec::<Pkcs7>(&f.data)
            .map_err(|_| VaultError::WrongPassword)?;
        enc.zeroize();
        let text = String::from_utf8_lossy(&plain).to_string();
        plain.zeroize();
        let mut data = xml::read_vault_data(text.trim_start_matches('\u{feff}'))?;
        options::upgrade(&mut data);
        Ok(Vault { path: path.to_path_buf(), data, master: key, salt: f.salt, iterations: f.iterations, previous: None })
    }

    /// Kopie samt Schlüssel für den Abgleich im Hintergrund (Schlüssel wird beim Verwerfen genullt)
    pub fn snapshot(&self) -> Vault {
        Vault {
            path: self.path.clone(),
            data: self.data.clone(),
            master: self.master,
            salt: self.salt.clone(),
            iterations: self.iterations,
            previous: self.previous.clone(),
        }
    }

    /// Schlüssel (Salt, Runden) eines anderen Stands übernehmen – nach Passwortwechsel auf einem anderen Rechner
    pub fn adopt_key(&mut self, other: &Vault) {
        self.master.zeroize();
        self.master = other.master;
        self.salt = other.salt.clone();
        self.iterations = other.iterations;
    }

    pub fn same_key(&self, other: &Vault) -> bool {
        self.salt == other.salt && self.iterations == other.iterations && fixed_eq(&self.master, &other.master)
    }

    /// Fremden Stand (z. B. aus der Nextcloud) mit dem eigenen Schlüssel öffnen.
    /// Ok(None): anderes Salt/andere Runden – dann wird das Master-Passwort gebraucht.
    /// Das bool ist true, wenn die Datei noch den eigenen Schlüssel von vor einer Passwortänderung hat
    /// (dann gilt das neue lokale Passwort weiter und die Datei muss neu hochgeladen werden).
    pub fn open_foreign(&self, text: &str) -> Result<Option<(VaultData, bool)>, VaultError> {
        let f = VaultFile::parse(text)?;
        if f.salt == self.salt && f.iterations == self.iterations {
            return Ok(Some((Self::open_with_key(&self.path, f, self.master)?.data.clone(), false)));
        }
        if let Some((key, salt, iterations)) = &self.previous {
            if f.salt == *salt && f.iterations == *iterations {
                return Ok(Some((Self::open_with_key(&self.path, f, *key)?.data.clone(), true)));
            }
        }
        Ok(None)
    }

    /// Fremden Stand mit einem (anderen) Master-Passwort öffnen
    pub fn open_foreign_with_password(&self, text: &str, password: &str) -> Result<Vault, VaultError> {
        let f = VaultFile::parse(text)?;
        let key = derive(password, &f.salt, f.iterations);
        Self::open_with_key(&self.path, f, key)
    }

    /// Verschlüsselter Dateiinhalt des aktuellen Stands (ohne zu schreiben)
    pub fn file_text(&self) -> String {
        let (mut enc, mut mac_key) = split_keys(&self.master);
        let mut plain = xml::write_vault_data(&self.data).into_bytes();
        let iv = random(16);
        let data = cbc::Encryptor::<aes::Aes256>::new(&enc.into(), iv.as_slice().try_into().unwrap()).encrypt_padded_vec::<Pkcs7>(&plain);
        plain.zeroize();
        enc.zeroize();
        let mut f = VaultFile { iterations: self.iterations, salt: self.salt.clone(), iv, data, mac: Vec::new() };
        f.mac = compute_mac(&mac_key, &f).to_vec();
        mac_key.zeroize();
        f.to_xml()
    }

    /// Datei aus einer anderen Quelle (Nextcloud) als lokalen Tresor ablegen – Prüfung erst beim Entsperren
    pub fn install_file(path: &Path, text: &str) -> Result<(), VaultError> {
        VaultFile::parse(text)?;
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir)?;
        }
        let tmp = path.with_extension("rmv.tmp");
        let _ = std::fs::remove_file(&tmp);
        crate::sshpkg::write_user_only(&tmp, text.as_bytes())?;
        std::fs::rename(&tmp, path)?;
        Ok(())
    }

    pub fn save(&self) -> Result<(), VaultError> {
        let text = self.file_text();
        let dir = self.path.parent().map(Path::to_path_buf).unwrap_or_else(|| PathBuf::from("."));
        std::fs::create_dir_all(&dir)?;
        self.daily_backup(&dir);
        let tmp = self.path.with_extension("rmv.tmp");
        let _ = std::fs::remove_file(&tmp);
        // Linux: nur für den Benutzer lesbar (0600), unabhängig von der umask
        crate::sshpkg::write_user_only(&tmp, text.as_bytes())?;
        std::fs::rename(&tmp, &self.path)?;
        Ok(())
    }

    fn backup_dir(&self) -> PathBuf {
        self.path.parent().map(Path::to_path_buf).unwrap_or_else(|| PathBuf::from(".")).join("Sicherungen")
    }

    fn daily_backup(&self, dir: &Path) {
        if !self.path.exists() {
            return;
        }
        let bdir = dir.join("Sicherungen");
        let _ = std::fs::create_dir_all(&bdir);
        #[cfg(unix)]
        crate::platform::restrict_dir_to_user(&bdir);
        let stem = self.path.file_stem().map(|s| s.to_string_lossy().to_string()).unwrap_or_else(|| "vault".into());
        let target = bdir.join(format!("{stem}-{}.rmv", chrono::Local::now().format("%Y-%m-%d")));
        if !target.exists() {
            let _ = std::fs::copy(&self.path, &target);
        }
        if let Ok(rd) = std::fs::read_dir(&bdir) {
            let mut files: Vec<PathBuf> = rd.flatten().map(|e| e.path()).filter(|p| p.extension().is_some_and(|e| e == "rmv")).collect();
            files.sort();
            files.reverse();
            for old in files.into_iter().skip(14) {
                let _ = std::fs::remove_file(old);
            }
        }
    }

    pub fn verify_password(&self, password: &str) -> bool {
        let mut k = derive(password, &self.salt, self.iterations);
        let ok = fixed_eq(&k, &self.master);
        k.zeroize();
        ok
    }

    pub fn change_password(&mut self, new_password: &str) -> Result<(), VaultError> {
        let auto = auto_unlock_enabled(&self.path);
        if let Some((k, _, _)) = &mut self.previous {
            k.zeroize();
        }
        self.previous = Some((self.master, std::mem::take(&mut self.salt), self.iterations));
        self.salt = random(16);
        self.iterations = DEFAULT_ITERATIONS;
        self.master.zeroize();
        self.master = derive(new_password, &self.salt, self.iterations);
        self.save()?;
        if auto {
            self.set_auto_unlock(true)?;
        }
        self.replace_backups();
        Ok(())
    }

    /// Sicherungen mit dem alten Passwort entfernen (wer das Passwort wegen Verdacht ändert, will alte Kopien nicht behalten)
    fn replace_backups(&self) {
        let bdir = self.backup_dir();
        if let Ok(rd) = std::fs::read_dir(&bdir) {
            for e in rd.flatten() {
                if e.path().extension().is_some_and(|x| x == "rmv") {
                    crate::sshpkg::wipe_and_delete(&e.path());
                }
            }
        }
        let stem = self.path.file_stem().map(|s| s.to_string_lossy().to_string()).unwrap_or_else(|| "vault".into());
        let _ = std::fs::copy(&self.path, bdir.join(format!("{stem}-{}.rmv", chrono::Local::now().format("%Y-%m-%d"))));
    }

    // ---------- Automatisch entsperren ----------
    // Windows: DPAPI wie die C#-Version (gleiche Datei, gleiche Entropie). Linux: Secret Service (KWallet/GNOME Keyring) über secret-tool.

    pub fn set_auto_unlock(&self, enabled: bool) -> Result<(), VaultError> {
        if enabled {
            platform::store_auto_unlock(&self.path, &self.master).map_err(VaultError::Other)
        } else {
            platform::clear_auto_unlock(&self.path);
            Ok(())
        }
    }

    pub fn try_auto_unlock(path: &Path) -> Option<Vault> {
        if !path.exists() || !auto_unlock_enabled(path) {
            return None;
        }
        let key = platform::load_auto_unlock(path)?;
        let f = VaultFile::read(path).ok()?;
        Self::open_with_key(path, f, key).ok()
    }
}

pub fn auto_unlock_enabled(path: &Path) -> bool {
    platform::auto_unlock_marker(path).exists()
}

/// Kennung des Tresors wie in der C#-Version: SHA-256 des vollständigen Pfads in Kleinbuchstaben, 8 Bytes als Hex
pub fn path_id(path: &Path) -> (String, String) {
    let full = paths::absolute(path).to_string_lossy().to_lowercase();
    let hash = Sha256::digest(full.as_bytes());
    let id: String = hash[..8].iter().map(|b| format!("{b:02X}")).collect();
    (id, full)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Gleiche Instanz-Kennung wie die C#-Version (Program.cs), sonst sperren sich die beiden nicht gegenseitig
    #[cfg(windows)]
    #[test]
    fn instance_id_like_csharp() {
        assert_eq!(crate::platform::instance_id(Path::new(r"C:\Test\Tresor Ä.rmv")), "26934A893F57");
    }

    #[test]
    fn create_unlock_tamper() {
        let dir = std::env::temp_dir().join(format!("rm-test-{}", crate::model::new_id()));
        std::fs::create_dir_all(&dir).unwrap();
        let p = dir.join("t.rmv");
        let mut v = Vault::create(&p, "richtig-123").unwrap();
        let mut c = crate::model::Credential::new();
        c.password = "Gëheim!\"<>&".into();
        v.data.credentials.push(c);
        v.save().unwrap();
        assert!(!std::fs::read_to_string(&p).unwrap().contains("Gëheim"));
        assert!(matches!(Vault::unlock(&p, "falsch"), Err(VaultError::WrongPassword)));
        let v2 = Vault::unlock(&p, "richtig-123").unwrap();
        assert_eq!(v2.data.credentials[0].password, "Gëheim!\"<>&");
        let text = std::fs::read_to_string(&p).unwrap();
        let i = text.find("<Data>").unwrap() + 10;
        let mut b = text.into_bytes();
        b[i] = if b[i] == b'A' { b'B' } else { b'A' };
        let t2 = dir.join("x.rmv");
        std::fs::write(&t2, b).unwrap();
        assert!(matches!(Vault::unlock(&t2, "richtig-123"), Err(VaultError::WrongPassword)));

        // unplausible Rundenzahl
        let t3 = dir.join("runden.rmv");
        std::fs::write(&t3, "<RemoteManagerVault format=\"1\" iterations=\"4000000000\"><Salt>AA==</Salt><IV>AA==</IV><Data>AA==</Data><MAC>AA==</MAC></RemoteManagerVault>").unwrap();
        assert!(matches!(Vault::unlock(&t3, "egal"), Err(VaultError::Other(_))));

        // Passwortwechsel ersetzt alte Sicherungen
        let mut v3 = Vault::unlock(&p, "richtig-123").unwrap();
        std::fs::create_dir_all(dir.join("Sicherungen")).unwrap();
        std::fs::copy(&p, dir.join("Sicherungen").join("t-2026-01-01.rmv")).unwrap();
        v3.change_password("neues-Passwort-2").unwrap();
        let backups: Vec<_> = std::fs::read_dir(dir.join("Sicherungen")).unwrap().flatten().map(|e| e.path()).collect();
        assert_eq!(backups.len(), 1);
        assert!(Vault::unlock(&backups[0], "neues-Passwort-2").is_ok());
        let _ = std::fs::remove_dir_all(dir);
    }
}
