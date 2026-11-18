//! Abgleichsziel (docs/SYNC.md §4 und §6): eine entfernte Datei mit ETag – Nextcloud (WebDAV), ein OneDrive-Ordner
//! oder OneDrive direkt (Microsoft Graph). Der Abgleich in sync.rs kennt nur diese Schnittstelle.

pub enum PutResult {
    /// geschrieben; neuer ETag
    Ok(String),
    /// jemand anderes hat inzwischen gespeichert
    Conflict,
}

pub trait Remote {
    /// Name für Statuszeile und Meldungen: „Nextcloud“ / „OneDrive“
    fn label(&self) -> &'static str;

    /// Ortsangabe für Meldungen: „in der Nextcloud“ / „in OneDrive“
    fn place(&self) -> &'static str;

    /// Datei lesen: Inhalt und ETag; None = existiert noch nicht
    fn get(&self) -> Result<Option<(Vec<u8>, String)>, String>;

    /// Datei schreiben. `if_match`: ETag des vorhandenen Stands; None = die Datei darf noch nicht existieren.
    fn put(&self, data: &[u8], if_match: Option<&str>) -> Result<PutResult, String>;

    /// Elternordner der Datei anlegen (vorhandene sind kein Fehler)
    fn ensure_folders(&self) -> Result<(), String>;

    /// Wartezeit vor dem Nachsehen nach dem Hochladen
    fn verify_delay_ms(&self) -> u64 {
        1000
    }
}
