// Vorlage: kern/uebernehmen.sh legt diese Datei als rustdesk/src/lib.rs ab (dort finden die Quellen ihre Unterordner).
//! Sitzungskern: die steuernde und die annehmende Seite von RustDesk (Version: kern/STAND) als Bibliothek.
//!
//! `kern/rustdesk` enthält die übernommenen Dateien, `kern/ersatz` alles, was sie sonst noch aus RustDesk erwarten. Die Quellen
//! sprechen ihre Umgebung mit `crate::…` an; deshalb stehen hier Module mit denselben Namen. Dienst, Installation,
//! Selbstaktualisierung und die Verbindung zu anderen RustDesk-Prozessen (IPC) fehlen absichtlich: Was es nicht gibt, kann den installierten RustDesk auch nicht beeinflussen.
//!
//! Benutzt werden nur [`viewer`] (andere steuern) und [`host`] (sich steuern lassen), je in einem eigenen Prozess.
#![allow(clippy::all, non_snake_case, mismatched_lifetime_syntaxes, deprecated)]

// ---- unverändert aus RustDesk (Änderungen nur über kern/patches) ----
mod audio_resampler;
mod auth_2fa;
mod client;
mod clipboard;
mod clipboard_file;
mod common;
mod kcp_stream;
mod keyboard;
mod port_forward_mux;
mod rendezvous_mediator;
mod server;
mod trusted_devices;
mod ui_session_interface;
mod update_hash;
mod update_metadata;

// ---- eigener Ersatz ----
#[path = "../../ersatz/extras.rs"]
mod extras;
use extras::*;
#[path = "../../ersatz/hbbs_http.rs"]
mod hbbs_http;
#[path = "../../ersatz/ipc.rs"]
mod ipc;
#[path = "../../ersatz/lang.rs"]
mod lang;
#[path = "../../ersatz/platform.rs"]
mod platform;
#[path = "../../ersatz/port_forward.rs"]
mod port_forward;
#[path = "../../ersatz/privacy_mode.rs"]
mod privacy_mode;
#[path = "../../ersatz/sciter.rs"]
mod sciter_shell;
#[path = "../../ersatz/ui.rs"]
mod ui;
#[path = "../../ersatz/ui_interface.rs"]
mod ui_interface;
#[path = "../../ersatz/version.rs"]
mod version;

// `sciter::Value` in den Quellen meint damit unsere Hülle
extern crate self as sciter;
pub use sciter_shell::Value;

// ebenso `psimple` und `pulse` (Tonausgabe unter Linux)
#[cfg(target_os = "linux")]
extern crate self as psimple;
#[cfg(target_os = "linux")]
extern crate self as pulse;
#[cfg(target_os = "linux")]
#[doc(hidden)]
pub use platform::linux::ton::{sample, stream, Simple};
// und `evdev`
#[cfg(target_os = "linux")]
extern crate self as evdev;
#[cfg(target_os = "linux")]
#[doc(hidden)]
pub use platform::linux::evdev::Key;

// unter Windows ebenso `portable_pty` (Terminal) und `parity_tokio_ipc` (andere Prozesse)
#[cfg(windows)]
extern crate self as portable_pty;
#[cfg(windows)]
extern crate self as parity_tokio_ipc;
#[cfg(windows)]
#[doc(hidden)]
pub use platform::windows::{win, ConnectionClient};

use common::*;
use platform::{clip_cursor, get_cursor, get_cursor_data, get_cursor_pos, get_focused_display, set_cursor_pos};
use rendezvous_mediator::*;
use server::*;
use version::*;

#[path = "../../ersatz/viewer.rs"]
pub mod viewer;
#[path = "../../ersatz/host.rs"]
pub mod host;
