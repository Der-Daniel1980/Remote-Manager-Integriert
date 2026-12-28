//! Eingeklappte Ordner der Verbindungsliste. Gemerkt je Rechner und Tresor in `eingeklappt-<Kennung>.txt` im lokalen Ordner, nicht im
//! Tresor: Der Abgleich soll die Ansicht anderer Rechner nicht ändern. Ordnernamen stehen dort nur als Prüfsumme.

use rmcore::model::normalize_folder;
use sha2::{Digest, Sha256};
use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

pub struct Closed {
    file: PathBuf,
    id: String,
    keys: BTreeSet<String>,
}

impl Closed {
    pub fn load(dir: &Path, vault: &Path) -> Closed {
        let (id, _) = rmcore::vault::path_id(vault);
        let file = dir.join(format!("eingeklappt-{id}.txt"));
        let keys = std::fs::read_to_string(&file).unwrap_or_default().lines().map(|l| l.trim().to_string()).filter(|l| !l.is_empty()).collect();
        Closed { file, id, keys }
    }

    fn key(&self, group: &str) -> String {
        let hash = Sha256::digest(format!("{}|{}", self.id, normalize_folder(group)).as_bytes());
        hash[..8].iter().map(|b| format!("{b:02X}")).collect()
    }

    pub fn has(&self, group: &str) -> bool {
        !self.keys.is_empty() && self.keys.contains(&self.key(group))
    }

    /// Ordner ein- oder ausklappen. `all`: die Ordner, die es noch gibt; andere Einträge verfallen
    pub fn set<'a>(&mut self, groups: impl Iterator<Item = &'a str>, closed: bool, all: impl Iterator<Item = &'a str>) {
        let before = self.keys.clone();
        for g in groups {
            let key = self.key(g);
            if closed { self.keys.insert(key) } else { self.keys.remove(&key) };
        }
        if self.keys == before {
            return;
        }
        let known: BTreeSet<String> = all.map(|g| self.key(g)).collect();
        self.keys.retain(|k| known.contains(k));
        // nur die Ansicht: Lässt sie sich nicht merken, gilt sie bis zum Beenden
        let _ = std::fs::write(&self.file, self.keys.iter().map(|k| format!("{k}\n")).collect::<String>());
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn remembered_without_names() {
        let dir = std::env::temp_dir().join(format!("rm-gruppen-{}", rmcore::model::new_id()));
        std::fs::create_dir_all(&dir).unwrap();
        let vault = dir.join("t.rmv");
        let all = || ["Kunden / Nord", "Zentrale", ""].into_iter();
        let mut c = Closed::load(&dir, &vault);
        c.set(["Kunden / Nord", ""].into_iter(), true, all());
        c = Closed::load(&dir, &vault);
        assert_eq!((c.has("Kunden/Nord"), c.has(""), c.has("Zentrale"), c.has("Kunden")), (true, true, false, false));
        let text = std::fs::read_to_string(&c.file).unwrap();
        assert!(text.lines().count() == 2 && text.lines().all(|l| l.len() == 16 && l.chars().all(|c| c.is_ascii_hexdigit())), "{text}");
        // anderer Tresor: eigener Stand
        assert!(!Closed::load(&dir, &dir.join("u.rmv")).has(""));
        // Ordner gibt es nicht mehr: Eintrag verfällt beim nächsten Speichern
        c.set([""].into_iter(), false, ["Zentrale", ""].into_iter());
        assert!(c.keys.is_empty() && Closed::load(&dir, &vault).keys.is_empty());
        let _ = std::fs::remove_dir_all(&dir);
    }
}
