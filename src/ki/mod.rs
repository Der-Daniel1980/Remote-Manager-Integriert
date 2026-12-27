//! Zugriff für Claude (docs/CLAUDE-ZUGRIFF.md): Entfernte PCs über das Model Context Protocol ansehen und bedienen, im Hintergrund und nur mit
//! Zustimmung des Nutzers.
//!
//! Drei Prozesse: Claude startet `remote-manager-integriert-cli mcp` ([`mcp`]); der hält keine Geheimnisse und reicht jeden Aufruf über einen
//! Kanal, den nur dasselbe Benutzerkonto öffnen kann ([`kanal`]), an das laufende Hauptprogramm. Dort prüft [`hub`] Freigabe und Zustimmung und
//! startet je Sitzung einen Prozess ohne Fenster ([`leitung`]).

pub mod aktion;
pub mod eintrag;
pub mod freigaben;
pub mod hub;
pub mod kanal;
pub mod leitung;
pub mod mcp;
pub mod protokoll;
pub mod tasten;

/// Schalter für den Sitzungsprozess
pub const SWITCH: &str = "--ki-session";

/// Was in der Sitzung geht
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Art {
    Screen,
    Terminal,
    Files,
}

impl Art {
    pub const ALL: [Art; 3] = [Art::Screen, Art::Terminal, Art::Files];
    /// Name in den Werkzeugen
    pub fn name(self) -> &'static str {
        match self {
            Art::Screen => "screen",
            Art::Terminal => "terminal",
            Art::Files => "files",
        }
    }
    pub fn label(self) -> &'static str {
        match self {
            Art::Screen => "Bild, Maus und Tastatur",
            Art::Terminal => "Terminal",
            Art::Files => "Dateien",
        }
    }
    /// Kurz, für Aufzählungen
    pub fn short(self) -> &'static str {
        match self {
            Art::Screen => "Bild",
            _ => self.label(),
        }
    }
}

/// Was der Nutzer erlaubt hat
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Recht {
    View,
    Control,
}

/// Text aus fremder Hand (Claude, Geräte): eine Zeile, begrenzt, ohne Steuerzeichen und ohne solche, die die Leserichtung ändern
pub fn plain(text: &str, max: usize) -> String {
    let one: String = text.chars().map(|c| if c.is_whitespace() { ' ' } else { c }).filter(|c| !crate::host::hidden(*c)).take(max).collect();
    one.trim().to_string()
}
