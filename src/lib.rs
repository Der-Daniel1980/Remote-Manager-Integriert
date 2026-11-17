//! Kern des Remote Managers: Tresor, Datenmodell, Optionen und Start von RDP-/SSH-Sitzungen.
//! Das Tresorformat ist kompatibel zur C#-Version, beide können dieselbe Datei öffnen.

pub mod cmdline;
pub mod launch;
pub mod merge;
pub mod model;
pub mod nextcloud;
pub mod mremote;
pub mod options;
pub mod paths;
pub mod platform;
pub mod rdp;
pub mod sshpkg;
pub mod sync;
pub mod vault;
pub mod xml;
