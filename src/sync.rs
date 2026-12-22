//! Abgleich mit einem Ziel – Nextcloud oder OneDrive (docs/SYNC.md §4.4 und §6). Läuft auf einer Kopie des entsperrten
//! Tresors im Hintergrund; die lokale Datei schreibt ausschließlich die Oberfläche (aus dem Ergebnis).
//! Ob sich entfernt etwas geändert hat, entscheidet der Inhalt, nicht der ETag: Nextcloud behält ihn teils bei, wenn zweimal
//! in derselben Sekunde geschrieben wird (dann greift auch If-Match nicht) – darum nach jedem Hochladen nachsehen.

use crate::merge;
use crate::model::VaultData;
use crate::nextcloud::Config;
use crate::remote::{PutResult, Remote};
use crate::vault::{Vault, VaultError};
use std::sync::atomic::{AtomicU64, Ordering};

/// Wartezeit vor dem Nachsehen nach dem Hochladen (Tests: 0)
pub static VERIFY_DELAY_MS: AtomicU64 = AtomicU64::new(1000);

pub enum Outcome {
    /// Abgeglichen. `data`: neuer Inhalt vom Ziel (zusammengeführt), falls sich entfernt etwas geändert hat;
    /// `key`: Schlüssel der entfernten Datei (Master-Passwort wurde auf einem anderen Rechner geändert).
    Done { data: Option<VaultData>, key: Option<Vault>, etag: String, uploaded: bool },
    /// Entfernte Datei hat ein anderes Master-Passwort – Oberfläche fragt nach und ruft erneut mit Passwort auf
    NeedPassword,
    Error(String),
}

/// Inhaltlich gleich (Reihenfolge egal)? Verhindert, dass sich zwei Rechner ohne echte Änderung gegenseitig hochladen.
pub fn same_content(a: &VaultData, b: &VaultData) -> bool {
    /// Zeitstempel in einer festen Schreibweise: C# und Rust schreiben denselben Zeitpunkt verschieden (Nachkommastellen,
    /// Zeitzone). Als Text verglichen gälte das als Änderung – und jeder Abgleich lüde erneut hoch.
    fn stamp(s: &mut String) {
        let t = crate::model::ts(s);
        *s = match chrono::DateTime::from_timestamp_micros(t) {
            Some(d) if t != i64::MIN => d.format("%Y-%m-%dT%H:%M:%S%.6fZ").to_string(),
            _ => crate::model::NEVER.to_string(),
        };
    }
    /// Zeilenenden vereinheitlichen (XML liest „CR LF“ je nach Schreiber als „LF“ zurück)
    fn lines(s: &mut String) {
        if s.contains('\r') {
            *s = s.replace("\r\n", "\n").replace('\r', "\n");
        }
    }
    fn canon(d: &VaultData) -> String {
        let mut c = d.clone();
        c.connections.sort_by(|x, y| x.id.cmp(&y.id));
        c.credentials.sort_by(|x, y| x.id.cmp(&y.id));
        c.folders.sort();
        c.deleted.sort_by(|x, y| x.id.cmp(&y.id));
        for k in &mut c.connections {
            k.options.sort_by(|x, y| x.key.cmp(&y.key));
            stamp(&mut k.last_used);
            stamp(&mut k.modified);
            lines(&mut k.notes);
            if let Some(s) = &mut k.server {
                lines(&mut s.notes);
            }
        }
        for k in &mut c.credentials {
            stamp(&mut k.modified);
            lines(&mut k.notes);
        }
        for t in &mut c.deleted {
            stamp(&mut t.when);
        }
        stamp(&mut c.settings_modified);
        c.rdp_defaults.sort_by(|x, y| x.key.cmp(&y.key));
        c.ssh_defaults.sort_by(|x, y| x.key.cmp(&y.key));
        crate::xml::write_vault_data(&c)
    }
    use zeroize::Zeroize;
    let (mut x, mut y) = (canon(a), canon(b));
    let same = x == y;
    // die Vergleichstexte enthalten den ganzen Tresor im Klartext
    x.zeroize();
    y.zeroize();
    same
}

/// Abgleich mit der Nextcloud
pub fn run(local: &Vault, cfg: &Config, app_password: &str, master_password: Option<&str>) -> Outcome {
    run_with(local, &crate::nextcloud::Target { cfg, password: app_password }, &cfg.etag, master_password)
}

/// Abgleich mit einem beliebigen Ziel. `last_etag`: ETag des zuletzt abgeglichenen Stands (leer = nie).
pub fn run_with(local: &Vault, remote: &dyn Remote, last_etag: &str, master_password: Option<&str>) -> Outcome {
    match run_inner(local, remote, last_etag, master_password) {
        Ok(o) => o,
        Err(e) => Outcome::Error(e),
    }
}

fn run_inner(local: &Vault, remote: &dyn Remote, last_etag: &str, master_password: Option<&str>) -> Result<Outcome, String> {
    let mut work = local.snapshot();
    let mut new_key: Option<Vault> = None;
    let mut changed_from_remote: Option<VaultData> = None;
    for _ in 0..3 {
        let if_match = match remote.get()? {
            None => {
                remote.ensure_folders()?;
                None
            }
            Some((bytes, etag)) => {
                let text = String::from_utf8(bytes).map_err(|_| format!("Die Datei {} ist kein Tresor.", remote.place()))?;
                let mut own_old_key = false;
                let theirs = match work.open_foreign(&text) {
                    Ok(Some((d, old))) => {
                        own_old_key = old;
                        Some(d)
                    }
                    // kein eigener Schlüssel passt, aber der ETag ist noch der zuletzt abgeglichene: unser früherer Stand
                    // (Passwort hier in einer früheren Sitzung geändert) → lokalen Stand ohne Nachfragen hochladen
                    Ok(None) if !last_etag.is_empty() && etag == last_etag => None,
                    Ok(None) => match master_password {
                        None => return Ok(Outcome::NeedPassword),
                        Some(p) => match work.open_foreign_with_password(&text, p) {
                            Ok(v) => {
                                work.adopt_key(&v);
                                let d = v.data.clone();
                                new_key = Some(v);
                                Some(d)
                            }
                            Err(VaultError::WrongPassword) => return Ok(Outcome::NeedPassword),
                            Err(e) => return Err(format!("Die Datei {} ist kein gültiger Tresor ({e})", remote.place())),
                        },
                    },
                    Err(VaultError::WrongPassword) => {
                        return Err(format!("Die Datei {} lässt sich nicht entschlüsseln (beschädigt oder manipuliert).", remote.place()));
                    }
                    Err(e) => return Err(format!("Die Datei {} ist kein gültiger Tresor ({e})", remote.place())),
                };
                if let Some(theirs) = theirs {
                    let merged = merge::merge(&work.data, &theirs);
                    if !same_content(&merged, &work.data) {
                        work.data = merged.clone();
                        changed_from_remote = Some(merged.clone());
                    }
                    if !own_old_key && same_content(&merged, &theirs) {
                        // das Ziel hat schon alles – nur übernehmen, nicht hochladen
                        // (mit eigenem altem Schlüssel geöffnet: immer hochladen, damit das Ziel das neue Passwort bekommt)
                        return Ok(Outcome::Done { data: changed_from_remote, key: new_key, etag, uploaded: false });
                    }
                }
                Some(etag)
            }
        };
        let text = work.file_text();
        match remote.put(text.as_bytes(), if_match.as_deref())? {
            PutResult::Ok(etag) => {
                if let Some(etag) = verify(remote, text.as_bytes(), etag)? {
                    return Ok(Outcome::Done { data: changed_from_remote, key: new_key, etag, uploaded: true });
                }
            }
            PutResult::Conflict => {}
        }
    }
    Err(format!("Die Datei {} wurde mehrfach gleichzeitig geändert – bitte gleich noch einmal abgleichen.", remote.place()))
}

/// Nach dem Hochladen nachsehen, ob wirklich unser Stand auf dem Server liegt. None: jemand hat gleichzeitig geschrieben
/// (bei gleichbleibendem ETag schützt If-Match nicht) – dann von vorn; unsere Änderungen sind ja noch in `work`.
fn verify(remote: &dyn Remote, uploaded: &[u8], put_etag: String) -> Result<Option<String>, String> {
    let ms = VERIFY_DELAY_MS.load(Ordering::Relaxed).min(remote.verify_delay_ms());
    if ms > 0 {
        std::thread::sleep(std::time::Duration::from_millis(ms));
    }
    Ok(match remote.get()? {
        Some((bytes, etag)) if bytes == uploaded => Some(if etag.is_empty() { put_etag } else { etag }),
        _ => None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::*;

    /// Derselbe Zeitpunkt in der Schreibweise der C#-Version (weniger Nachkommastellen, andere Zeitzone) und andere
    /// Zeilenenden sind keine inhaltliche Änderung – sonst lädt jeder Abgleich erneut hoch.
    #[test]
    fn other_spelling_is_no_change() {
        let mut a = VaultData::default();
        let mut c = Connection::new(SSH);
        c.last_used = "2026-11-03T10:00:00.123450+01:00".into();
        c.modified = "2026-11-03T09:00:00.000000Z".into();
        c.notes = "eins\r\nzwei".into();
        a.connections.push(c);
        a.settings_modified = "2026-11-01T08:00:00.0000000Z".into();
        let mut b = a.clone();
        b.connections[0].last_used = "2026-11-03T09:00:00.12345Z".into();
        b.connections[0].modified = "2026-11-03T09:00:00Z".into();
        b.connections[0].notes = "eins\nzwei".into();
        b.settings_modified = "2026-11-01T09:00:00+01:00".into();
        assert!(same_content(&a, &b));

        // echte Unterschiede bleiben Unterschiede
        b.connections[0].last_used = "2026-11-03T09:00:01Z".into();
        assert!(!same_content(&a, &b));
        let mut deleted = a.clone();
        deleted.tombstone("irgendeine-id");
        assert!(!same_content(&a, &deleted));
        let mut renamed = a.clone();
        renamed.connections[0].name = "anders".into();
        assert!(!same_content(&a, &renamed));
    }
}
