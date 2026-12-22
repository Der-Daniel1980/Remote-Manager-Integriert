//! Windows-Teil: Tastaturabfragen und feste Antworten zu Sitzungen, Dienst und Systemrechten
pub use super::get_license_from_exe_name;
use std::ptr::null_mut;
use winapi::um::winuser::*;

#[path = "../rustdesk/src/platform/windows/keyboard.rs"]
pub mod keyboard;

pub use super::host::{desktop_changed, try_change_desktop};
use base::message_proto::WindowsSession;
use hbb_common::{bail, ResultType};
use winapi::um::winnt::HANDLE;

pub const EXPLORER_EXE: &str = "explorer.exe";

// Andere Windows-Sitzungen, Anmeldebildschirm und Administrator-Abfragen erreicht nur ein Dienst mit Systemrechten. Den gibt es nicht.
pub fn get_available_sessions(_name: bool) -> Vec<WindowsSession> {
    Vec::new()
}
pub fn get_current_process_session_id() -> Option<u32> {
    None
}
pub fn get_current_session_id(_share_rdp: bool) -> u32 {
    0
}
pub fn is_share_rdp() -> bool {
    false
}
pub fn is_physical_console_session() -> Option<bool> {
    None
}
pub fn is_logon_ui() -> ResultType<bool> {
    Ok(false)
}
/// Fragt Windows gerade nach Administratorrechten? Dann zeigt es einen eigenen Desktop.
pub fn is_process_consent_running() -> ResultType<bool> {
    Ok(desktop_changed())
}
pub fn is_logon_screen() -> bool {
    false
}
pub fn is_win_10_or_greater() -> bool {
    true
}
/// Ersatz für die Bibliothek portable-pty: kein Terminal
pub mod win {
    pub fn check_support() -> Result<(), ()> {
        Err(())
    }
}
/// Ersatz für parity-tokio-ipc: keine Verbindung zu anderen Prozessen
pub struct ConnectionClient;
pub fn send_sas() {}
pub fn try_kill_broker() {}
pub fn try_kill_rustdesk_main_window_process() -> ResultType<()> {
    Ok(())
}
pub fn run_as_user(_arg: Vec<&str>) -> ResultType<Option<std::process::Child>> {
    bail!("nicht enthalten")
}
pub fn get_user_token(_session: u32, _as_user: bool) -> HANDLE {
    null_mut()
}
pub fn get_logon_user_token(_user: &str, _pwd: &str) -> ResultType<HANDLE> {
    bail!("nicht enthalten")
}
pub fn ensure_primary_token(_token: HANDLE) -> ResultType<HANDLE> {
    bail!("nicht enthalten")
}
pub fn is_user_token_admin(_token: HANDLE) -> ResultType<bool> {
    bail!("nicht enthalten")
}

pub fn add_recent_document(_path: &str) {}
pub fn get_pids_with_first_arg_check_session(_name: &str, _arg: &str, _same: bool) -> hbb_common::ResultType<Vec<hbb_common::sysinfo::Pid>> {
    Ok(Vec::new())
}

pub fn get_win_key_state() -> bool {
    unsafe { (GetKeyState(VK_LWIN) | GetKeyState(VK_RWIN)) as u16 & 0x8000 != 0 }
}

// Die drei folgenden Funktionen stammen aus src/platform/windows.rs von RustDesk
pub fn get_char_from_vk(vk: u32) -> Option<char> {
    get_char_from_unicode(get_unicode_from_vk(vk)?)
}

pub fn get_char_from_unicode(unicode: u16) -> Option<char> {
    String::from_utf16(&[unicode]).ok()?.chars().next().filter(|c| !c.is_control())
}

pub fn get_unicode_from_vk(vk: u32) -> Option<u16> {
    const BUF_LEN: i32 = 32;
    let mut buff = [0_u16; BUF_LEN as usize];
    let len = unsafe {
        let thread = GetWindowThreadProcessId(GetForegroundWindow(), null_mut());
        let layout = GetKeyboardLayout(thread);
        let press_state = 129;
        let mut state = [0u8; 256];
        let left = rdev::get_modifier(rdev::Key::ShiftLeft);
        let right = rdev::get_modifier(rdev::Key::ShiftRight);
        if left {
            state[VK_LSHIFT as usize] = press_state;
        }
        if right {
            state[VK_RSHIFT as usize] = press_state;
        }
        if left || right {
            state[VK_SHIFT as usize] = press_state;
        }
        ToUnicodeEx(vk, 0, state.as_ptr(), buff.as_mut_ptr(), BUF_LEN, 0, layout)
    };
    (len == 1).then_some(buff[0])
}

/// Fehlt dem Paket machine-uid beim Bau unter Linux (siehe build.rs). Die Antwort zählt dort nur in 32-Bit-Programmen.
#[cfg(cross_build)]
#[no_mangle]
extern "C" fn MachineUidIsWow64() -> std::ffi::c_int {
    0
}
