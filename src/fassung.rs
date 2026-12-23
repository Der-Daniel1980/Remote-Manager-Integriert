//! Was diese Fassung enthält (Cargo-Features, docs/MODULE.md). Oberfläche und Kommandozeile fragen hier; der RustDesk-Kern, IronRDP und die
//! Sitzungen für Claude hängen in `main.rs` an `cfg(rustdesk_kern)`, `cfg(rdp_kern)` und `cfg(ki_kern)`.
//!
//! Der Tresor ist in allen Fassungen gleich: Auch ohne RustDesk werden dessen Verbindungen und Serverangaben gelesen, abgeglichen und
//! unverändert wieder geschrieben, nur nicht gezeigt.

/// Alles zu RustDesk: Verbindungsart, Geräteliste, Freigabe dieses PCs, installierter Client
pub const RUSTDESK: bool = cfg!(feature = "rustdesk");

/// Claude-Zugriff, sofern dieses Programm Sitzungen ohne Fenster führen kann
pub const CLAUDE: bool = cfg!(ki_kern);

pub const WINDOW_TITLE: &str = if RUSTDESK { "Remote Manager Integriert – RDP, SSH & RustDesk" } else { "Remote Manager Integriert – RDP & SSH" };

/// Zusatz zur Versionsnummer
pub const NAME: &str = if RUSTDESK { "" } else { " (ohne RustDesk)" };

/// Meldung, wenn jemand ohne das Modul danach fragt
pub const NO_RUSTDESK: &str = "Diese Fassung enthält kein RustDesk. Vorhandene RustDesk-Verbindungen bleiben im Tresor erhalten.";
