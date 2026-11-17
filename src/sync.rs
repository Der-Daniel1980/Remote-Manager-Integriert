//! Abgleich mit der Nextcloud (docs/SYNC.md §4.4). Läuft auf einer Kopie des entsperrten Tresors im Hintergrund;
//! die lokale Datei schreibt ausschließlich die Oberfläche (aus dem Ergebnis).
//! Ob sich entfernt etwas geändert hat, entscheidet der Inhalt, nicht der ETag: Nextcloud behält ihn teils bei, wenn zweimal
//! in derselben Sekunde geschrieben wird (dann greift auch If-Match nicht) – darum nach jedem Hochladen nachsehen.

use crate::merge;
use crate::model::VaultData;
use crate::nextcloud::{self, Config, PutResult};
use crate::vault::{Vault, VaultError};
use std::sync::atomic::{AtomicU64, Ordering};

/// Wartezeit vor dem Nachsehen nach dem Hochladen (Tests: 0)
pub static VERIFY_DELAY_MS: AtomicU64 = AtomicU64::new(1000);

pub enum Outcome {
    /// Abgeglichen. `data`: neuer Inhalt aus der Nextcloud (zusammengeführt), falls sich entfernt etwas geändert hat;
    /// `key`: Schlüssel der entfernten Datei (Master-Passwort wurde auf einem anderen Rechner geändert).
    Done { data: Option<VaultData>, key: Option<Vault>, etag: String, uploaded: bool },
    /// Entfernte Datei hat ein anderes Master-Passwort – Oberfläche fragt nach und ruft erneut mit Passwort auf
    NeedPassword,
    Error(String),
}

/// Inhaltlich gleich (Reihenfolge egal)? Verhindert, dass sich zwei Rechner ohne echte Änderung gegenseitig hochladen.
pub fn same_content(a: &VaultData, b: &VaultData) -> bool {
    fn canon(d: &VaultData) -> String {
        let mut c = d.clone();
        c.connections.sort_by(|x, y| x.id.cmp(&y.id));
        c.credentials.sort_by(|x, y| x.id.cmp(&y.id));
        c.folders.sort();
        c.deleted.sort_by(|x, y| x.id.cmp(&y.id));
        for k in &mut c.connections {
            k.options.sort_by(|x, y| x.key.cmp(&y.key));
        }
        c.rdp_defaults.sort_by(|x, y| x.key.cmp(&y.key));
        c.ssh_defaults.sort_by(|x, y| x.key.cmp(&y.key));
        crate::xml::write_vault_data(&c)
    }
    canon(a) == canon(b)
}

pub fn run(local: &Vault, cfg: &Config, app_password: &str, master_password: Option<&str>) -> Outcome {
    match run_inner(local, cfg, app_password, master_password) {
        Ok(o) => o,
        Err(e) => Outcome::Error(e),
    }
}

fn run_inner(local: &Vault, cfg: &Config, pw: &str, master_password: Option<&str>) -> Result<Outcome, String> {
    let mut work = local.snapshot();
    let mut new_key: Option<Vault> = None;
    let mut changed_from_remote: Option<VaultData> = None;
    for _ in 0..3 {
        let if_match = match nextcloud::get(cfg, pw)? {
            None => {
                nextcloud::ensure_folders(cfg, pw)?;
                None
            }
            Some((bytes, etag)) => {
                let text = String::from_utf8(bytes).map_err(|_| "Die Datei in der Nextcloud ist kein Tresor.".to_string())?;
                let mut own_old_key = false;
                let remote = match work.open_foreign(&text) {
                    Ok(Some((d, old))) => {
                        own_old_key = old;
                        Some(d)
                    }
                    // kein eigener Schlüssel passt, aber der ETag ist noch der zuletzt abgeglichene: unser früherer Stand
                    // (Passwort hier in einer früheren Sitzung geändert) → lokalen Stand ohne Nachfragen hochladen
                    Ok(None) if !cfg.etag.is_empty() && etag == cfg.etag => None,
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
                            Err(e) => return Err(e.to_string()),
                        },
                    },
                    Err(VaultError::WrongPassword) => {
                        return Err("Die Datei in der Nextcloud lässt sich nicht entschlüsseln (beschädigt oder manipuliert).".into());
                    }
                    Err(e) => return Err(e.to_string()),
                };
                if let Some(remote) = remote {
                    let merged = merge::merge(&work.data, &remote);
                    if !same_content(&merged, &work.data) {
                        work.data = merged.clone();
                        changed_from_remote = Some(merged.clone());
                    }
                    if !own_old_key && same_content(&merged, &remote) {
                        // Nextcloud hat schon alles – nur übernehmen, nicht hochladen
                        // (mit eigenem altem Schlüssel geöffnet: immer hochladen, damit die Nextcloud das neue Passwort bekommt)
                        return Ok(Outcome::Done { data: changed_from_remote, key: new_key, etag, uploaded: false });
                    }
                }
                Some(etag)
            }
        };
        let text = work.file_text();
        match nextcloud::put(cfg, pw, text.as_bytes(), if_match.as_deref())? {
            PutResult::Ok(etag) => {
                if let Some(etag) = verify(cfg, pw, text.as_bytes(), etag)? {
                    return Ok(Outcome::Done { data: changed_from_remote, key: new_key, etag, uploaded: true });
                }
            }
            PutResult::Conflict => {}
        }
    }
    Err("Die Datei in der Nextcloud wurde mehrfach gleichzeitig geändert – bitte gleich noch einmal abgleichen.".into())
}

/// Nach dem Hochladen nachsehen, ob wirklich unser Stand auf dem Server liegt. None: jemand hat gleichzeitig geschrieben
/// (bei gleichbleibendem ETag schützt If-Match nicht) – dann von vorn; unsere Änderungen sind ja noch in `work`.
fn verify(cfg: &Config, pw: &str, uploaded: &[u8], put_etag: String) -> Result<Option<String>, String> {
    let ms = VERIFY_DELAY_MS.load(Ordering::Relaxed);
    if ms > 0 {
        std::thread::sleep(std::time::Duration::from_millis(ms));
    }
    Ok(match nextcloud::get(cfg, pw)? {
        Some((bytes, etag)) if bytes == uploaded => Some(if etag.is_empty() { put_etag } else { etag }),
        _ => None,
    })
}
