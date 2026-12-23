//! Welche Verbindungen Claude benutzen darf. Gilt nur für diesen PC und diesen Tresor und ist mit einem Schlüssel aus dem Tresor
//! unterschrieben: Ein anderes Programm kann die Datei löschen, aber nichts freigeben, solange es den Tresor nicht öffnen kann. Eine
//! Freigabe gilt für Art, Adresse und Port der Verbindung; zeigt sie später woanders hin, ist sie weg.

use crate::model::{Connection, clean_rustdesk_id};
use crate::{paths, rdpsession, session, vault};
use serde_json::{Value, json};
use std::path::{Path, PathBuf};

#[derive(Clone, Debug, PartialEq, Eq)]
struct Entry {
    id: String,
    kind: String,
    host: String,
    port: u16,
}

impl Entry {
    fn of(c: &Connection) -> Entry {
        Entry { id: c.id.clone(), kind: c.kind.clone(), host: c.host.trim().to_string(), port: c.port }
    }
}

pub struct Freigaben {
    path: PathBuf,
    key: [u8; 32],
    on: bool,
    list: Vec<Entry>,
}

/// Geht das mit dieser Verbindung überhaupt? SSH nicht: Dafür gibt es keinen Prozess ohne Fenster.
pub fn possible(c: &Connection) -> bool {
    (rdpsession::available() && c.is_rdp() && !c.host.trim().is_empty()) || (session::available() && c.is_rustdesk() && session::id_problem(&clean_rustdesk_id(&c.host)).is_none())
}

impl Freigaben {
    pub fn file(dir: &Path, vault: &Path) -> PathBuf {
        dir.join(format!("claude-freigaben-{}.json", vault::path_id(vault).0))
    }

    /// Fehlt die Datei oder stimmt die Unterschrift nicht, ist alles aus
    pub fn load(path: PathBuf, key: [u8; 32]) -> Freigaben {
        let (on, list) = std::fs::read_to_string(&path).ok().and_then(|t| Self::parse(&t, &key)).unwrap_or_default();
        Freigaben { path, key, on, list }
    }

    fn parse(text: &str, key: &[u8; 32]) -> Option<(bool, Vec<Entry>)> {
        let v: Value = serde_json::from_str(text).ok()?;
        let body = v["body"].as_str()?;
        if !vault::mac_fits(key, body.as_bytes(), v["mac"].as_str()?) {
            return None;
        }
        let b: Value = serde_json::from_str(body).ok()?;
        let list = b["devices"].as_array()?.iter().filter_map(|e| {
            let t = |k: &str| e[k].as_str().map(str::to_string);
            Some(Entry { id: t("id")?, kind: t("kind")?, host: t("host")?, port: e["port"].as_u64()?.try_into().ok()? })
        });
        Some((b["on"] == true, list.collect()))
    }

    fn save(&self) -> std::io::Result<()> {
        let devices: Vec<Value> = self.list.iter().map(|e| json!({ "id": e.id, "kind": e.kind, "host": e.host, "port": e.port })).collect();
        let body = json!({ "on": self.on, "devices": devices }).to_string();
        let mac = vault::mac_of(&self.key, body.as_bytes());
        paths::write_replace(&self.path, &json!({ "body": body, "mac": mac }).to_string())
    }

    pub fn on(&self) -> bool {
        self.on
    }

    pub fn set_on(&mut self, on: bool) -> std::io::Result<()> {
        self.on = on;
        self.save()
    }

    pub fn allows(&self, c: &Connection) -> bool {
        possible(c) && self.list.contains(&Entry::of(c))
    }

    pub fn set(&mut self, c: &Connection, allowed: bool) -> std::io::Result<()> {
        self.list.retain(|e| e.id != c.id);
        if allowed && possible(c) {
            self.list.push(Entry::of(c));
        }
        self.save()
    }

    /// Nach einem neuen Master-Passwort neu unterschreiben
    pub fn rekey(&mut self, key: [u8; 32]) -> std::io::Result<()> {
        if key == self.key {
            return Ok(());
        }
        self.key = key;
        if self.path.exists() { self.save() } else { Ok(()) }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{RDP, RUSTDESK, SSH};

    #[test]
    fn only_signed_entries_count() {
        if !rdpsession::available() {
            return;
        }
        let path = std::env::temp_dir().join(format!("rm-freigaben-{}.json", crate::model::new_id()));
        let conn = |kind: &str, host: &str| {
            let mut c = Connection::new(kind);
            c.host = host.into();
            c
        };
        let (a, b, ssh, ip) = (conn(RDP, "srv.example"), conn(RUSTDESK, "700100200"), conn(SSH, "srv.example"), conn(RUSTDESK, "10.0.0.1"));
        let mut f = Freigaben::load(path.clone(), [1; 32]);
        assert!(!f.on() && !f.allows(&a), "anfangs ist alles aus");
        f.set_on(true).unwrap();
        for c in [&a, &ssh, &ip] {
            f.set(c, true).unwrap();
        }
        assert!(f.allows(&a) && !f.allows(&b) && !f.allows(&ssh) && !f.allows(&ip));
        let g = Freigaben::load(path.clone(), [1; 32]);
        assert!(g.on() && g.allows(&a));
        // zeigt die Verbindung woanders hin, gilt die Freigabe nicht mehr
        assert!(!g.allows(&Connection { host: "anderer.example".into(), ..a.clone() }) && !g.allows(&Connection { port: a.port + 1, ..a.clone() }));
        // fremder Schlüssel oder von Hand geändert
        assert!(!Freigaben::load(path.clone(), [2; 32]).on());
        let text = std::fs::read_to_string(&path).unwrap();
        std::fs::write(&path, text.replace("srv.example", "bad.example")).unwrap();
        assert!(!Freigaben::load(path.clone(), [1; 32]).on());
        std::fs::write(&path, &text).unwrap();
        f.rekey([3; 32]).unwrap();
        assert!(Freigaben::load(path.clone(), [3; 32]).allows(&a) && !Freigaben::load(path.clone(), [1; 32]).on());
        f.set(&a, false).unwrap();
        assert!(!Freigaben::load(path.clone(), [3; 32]).allows(&a));
        std::fs::remove_file(path).unwrap();
    }
}
