//! Gemerkte Serverzertifikate: eine Zeile je Rechner, `host:port SHA-256`. Gefragt wird nur bei Zertifikaten, die das
//! Betriebssystem nicht selbst für gültig hält – also bei fast jedem Windows-Rechner, denn die stellen sich ihres selbst aus.

use sha2::{Digest, Sha256};
use std::path::{Path, PathBuf};

pub fn fingerprint(der: &[u8]) -> String {
    Sha256::digest(der).iter().map(|b| format!("{b:02x}")).collect::<Vec<_>>().join(":")
}

pub struct Store(PathBuf);

#[derive(Debug, PartialEq)]
pub enum Known {
    Same,
    New,
    Changed,
}

impl Store {
    pub fn new(file: &Path) -> Self {
        Store(file.into())
    }

    fn lines(&self) -> Vec<(String, String)> {
        let text = std::fs::read_to_string(&self.0).unwrap_or_default();
        text.lines().filter_map(|l| l.trim().split_once(' ')).map(|(h, f)| (h.to_string(), f.trim().to_string())).collect()
    }

    pub fn check(&self, host: &str, fingerprint: &str) -> Known {
        let host = host.to_lowercase();
        match self.lines().iter().find(|(h, _)| *h == host) {
            None => Known::New,
            Some((_, f)) if f == fingerprint => Known::Same,
            Some(_) => Known::Changed,
        }
    }

    pub fn remember(&self, host: &str, fingerprint: &str) -> std::io::Result<()> {
        let host = host.to_lowercase();
        let mut lines = self.lines();
        lines.retain(|(h, _)| *h != host);
        lines.push((host, fingerprint.into()));
        if let Some(dir) = self.0.parent() {
            std::fs::create_dir_all(dir)?;
        }
        // erst daneben schreiben, dann ersetzen: zwei Sitzungsfenster gleichzeitig sollen keine halbe Datei hinterlassen
        let new = self.0.with_extension(format!("{}.neu", std::process::id()));
        std::fs::write(&new, lines.iter().map(|(h, f)| format!("{h} {f}\n")).collect::<String>())?;
        std::fs::rename(&new, &self.0)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn remembers_per_host() {
        let file = std::env::temp_dir().join(format!("rm-zert-{}", std::process::id())).join("z.txt");
        let s = Store::new(&file);
        assert_eq!(s.check("srv.example:3389", "aa"), Known::New);
        s.remember("SRV.example:3389", "aa").unwrap();
        s.remember("[2001:db8::1]:3390", "cc").unwrap();
        assert_eq!(s.check("srv.example:3389", "aa"), Known::Same);
        assert_eq!(s.check("srv.example:3389", "bb"), Known::Changed);
        assert_eq!(s.check("srv.example:3390", "aa"), Known::New);
        s.remember("srv.example:3389", "bb").unwrap();
        assert_eq!(s.check("srv.example:3389", "bb"), Known::Same);
        assert_eq!(s.check("[2001:db8::1]:3390", "cc"), Known::Same);
        std::fs::remove_dir_all(file.parent().unwrap()).unwrap();
    }

    #[test]
    fn fingerprint_format() {
        assert!(fingerprint(b"").starts_with("e3:b0:c4:42:") && fingerprint(b"").len() == 95);
    }
}
