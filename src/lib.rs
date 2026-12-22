//! Kern des Remote Managers mit RustDesk: Tresor, Datenmodell, Optionen, Start von RDP-, SSH- und RustDesk-Sitzungen,
//! Geräteliste des RustDesk-Servers. Der Tresor hat ein eigenes Format; der des Remote Managers ohne RustDesk wird nur
//! gelesen (`takeover`).

pub mod cli;
pub mod cmdline;
pub mod http;
pub mod launch;
pub mod merge;
pub mod model;
pub mod nextcloud;
pub mod mremote;
pub mod onedrive;
pub mod options;
pub mod paths;
pub mod platform;
pub mod pm;
pub mod rdp;
pub mod remote;
pub mod rdserver;
pub mod rustdesk;
pub mod secrets;
pub mod sshpkg;
pub mod sync;
pub mod takeover;
pub mod vault;
pub mod xml;
