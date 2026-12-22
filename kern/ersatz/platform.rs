//! Ersatz für `platform/`: nur, was beide Seiten einer Sitzung brauchen. Insbesondere keine Installation, keine Dienste, keine Registrierung.
use hbb_common::{bail, ResultType};

pub const SET_FOREGROUND_WINDOW: &str = "SET_FOREGROUND_WINDOW";

pub fn is_root() -> bool {
    false
}
/// Dieses Programm richtet keinen RustDesk-Dienst ein. Davon hängen im Kern auch Gerätesuche im Netz und Selbstaktualisierung ab.
pub fn is_installed() -> bool {
    false
}
pub fn installing_service() -> bool {
    false
}
/// Läuft nur, solange jemand angemeldet ist
pub fn is_prelogin() -> bool {
    false
}
pub fn is_locked() -> bool {
    #[cfg(windows)]
    return host::desktop_changed();
    #[cfg(not(windows))]
    false
}
pub fn block_input(_on: bool) -> (bool, String) {
    (false, "nicht enthalten".into())
}
/// Nie zuerst die Auflösung ändern, wenn sie schon stimmt (wie im Original)
pub fn change_resolution(name: &str, width: usize, height: usize) -> ResultType<()> {
    let now = host::current_resolution(name)?;
    if (now.width as usize, now.height as usize) == (width, height) {
        return Ok(());
    }
    host::change_resolution_directly(name, width, height)
}

/// Bildschirmhintergrund ausblenden: gibt es nicht (Einstellung dazu fest aus)
pub struct WallPaperRemover;
impl WallPaperRemover {
    pub fn new() -> ResultType<Self> {
        bail!("nicht enthalten")
    }
    pub fn support() -> bool {
        false
    }
}

/// Hält den PC wach, solange jemand verbunden ist
pub struct WakeLock(#[cfg(windows)] u32);
pub fn get_wakelock(display: bool) -> WakeLock {
    WakeLock::new(display)
}
#[cfg(windows)]
impl WakeLock {
    fn new(display: bool) -> Self {
        use winapi::um::winnt::*;
        let mut lock = Self(ES_CONTINUOUS | ES_SYSTEM_REQUIRED);
        lock.set_display(display).ok();
        lock
    }
    pub fn set_display(&mut self, display: bool) -> ResultType<()> {
        use winapi::um::{winbase::SetThreadExecutionState, winnt::ES_DISPLAY_REQUIRED};
        self.0 = if display { self.0 | ES_DISPLAY_REQUIRED } else { self.0 & !ES_DISPLAY_REQUIRED };
        unsafe { SetThreadExecutionState(self.0) };
        Ok(())
    }
}
#[cfg(windows)]
impl Drop for WakeLock {
    fn drop(&mut self) {
        unsafe { winapi::um::winbase::SetThreadExecutionState(winapi::um::winnt::ES_CONTINUOUS) };
    }
}
#[cfg(not(windows))]
impl WakeLock {
    fn new(_display: bool) -> Self {
        Self()
    }
    pub fn set_display(&mut self, _display: bool) -> ResultType<()> {
        Ok(())
    }
}

pub fn is_xfce() -> bool {
    false
}
pub fn get_active_username() -> String {
    std::env::var(if cfg!(windows) { "USERNAME" } else { "USER" }).unwrap_or_default()
}
/// Das Original liest Server und Schlüssel aus dem Namen der EXE. Hier zählen nur die Einstellungen.
pub struct License {
    pub key: String,
    pub host: String,
    pub api: String,
    pub relay: String,
}
pub fn get_license_from_exe_name() -> ResultType<License> {
    bail!("nicht enthalten")
}
pub fn send_raw_data_to_printer(_printer: Option<String>, _data: Vec<u8>) -> ResultType<()> {
    bail!("Drucken ist nicht enthalten")
}

#[cfg(windows)]
#[path = "host_windows.rs"]
pub mod host;
#[cfg(target_os = "linux")]
#[path = "host_linux.rs"]
pub mod host;
pub use host::*;

#[cfg(windows)]
#[path = "windows.rs"]
pub mod windows;
#[cfg(windows)]
pub use windows::*;

#[cfg(target_os = "linux")]
#[path = "linux.rs"]
pub mod linux;
#[cfg(target_os = "linux")]
pub use linux::*;
