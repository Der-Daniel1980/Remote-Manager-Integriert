//! Kern des Remote Managers mit eingebauter RustDesk-Sitzung: Tresor, Datenmodell, Optionen, Start von RDP-, SSH- und
//! RustDesk-Sitzungen, Geräteliste des RustDesk-Servers. Der Tresor hat ein eigenes Format; die der beiden anderen Fassungen
//! werden nur gelesen (`takeover`).

pub mod cli;
pub mod cmdline;
pub mod fassung;
pub mod freerdp;
pub mod host;
pub mod http;
pub mod ki;
pub mod launch;
pub mod merge;
pub mod model;
pub mod nextcloud;
pub mod offen;
pub mod mremote;
pub mod onedrive;
pub mod options;
pub mod paths;
pub mod platform;
pub mod pm;
pub mod rdp;
pub mod remote;
pub mod rdonline;
pub mod rdserver;
pub mod rustdesk;
pub mod secrets;
pub mod rdpsession;
pub mod session;
pub mod sshpkg;
pub mod sync;
pub mod takeover;
pub mod update;
pub mod vault;
pub mod xml;
