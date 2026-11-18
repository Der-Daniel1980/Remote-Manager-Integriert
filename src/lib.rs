//! Kern des Remote Managers: Tresor, Datenmodell, Optionen und Start von RDP-/SSH-Sitzungen.
//! Das Tresorformat ist kompatibel zur C#-Version, beide können dieselbe Datei öffnen.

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
pub mod secrets;
pub mod sshpkg;
pub mod sync;
pub mod vault;
pub mod xml;
