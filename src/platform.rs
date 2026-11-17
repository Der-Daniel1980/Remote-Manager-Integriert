//! Betriebssystem-spezifische Funktionen.
//! Windows: DPAPI, Windows-Anmeldeinformationsverwaltung (für mstsc), Ordnerrechte.
//! Linux: Secret Service (KWallet / GNOME Keyring) über `secret-tool` für das automatische Entsperren.

use std::path::{Path, PathBuf};

pub fn auto_unlock_marker(vault: &Path) -> PathBuf {
    let (id, _) = crate::vault::path_id(vault);
    if cfg!(windows) {
        crate::paths::local_dir().join(format!("autounlock-{id}.bin"))
    } else {
        crate::paths::local_dir().join(format!("autounlock-{id}.secret-service"))
    }
}

#[cfg(windows)]
pub use win::*;

#[cfg(not(windows))]
pub use unix::*;

#[cfg(windows)]
mod win {
    use std::os::windows::process::CommandExt;
    use std::path::Path;
    use std::ptr::{null, null_mut};
    use windows_sys::Win32::Foundation::{LocalFree, FILETIME};
    use windows_sys::Win32::Security::Credentials::*;
    use windows_sys::Win32::Security::Cryptography::{CryptProtectData, CryptUnprotectData, CRYPTPROTECT_UI_FORBIDDEN, CRYPT_INTEGER_BLOB};

    pub const CREATE_NO_WINDOW: u32 = 0x0800_0000;
    pub const MARKER: &str = "RemoteManager";
    pub const PERSIST_SESSION: u32 = CRED_PERSIST_SESSION;
    pub const PERSIST_LOCAL_MACHINE: u32 = CRED_PERSIST_LOCAL_MACHINE;
    pub const TYPE_GENERIC: u32 = CRED_TYPE_GENERIC;
    pub const TYPE_DOMAIN_PASSWORD: u32 = CRED_TYPE_DOMAIN_PASSWORD;

    fn wide(s: &str) -> Vec<u16> {
        s.encode_utf16().chain(std::iter::once(0)).collect()
    }

    unsafe fn from_wide(p: *const u16) -> String {
        if p.is_null() {
            return String::new();
        }
        let mut len = 0;
        while unsafe { *p.add(len) } != 0 {
            len += 1;
        }
        String::from_utf16_lossy(unsafe { std::slice::from_raw_parts(p, len) })
    }

    /// Ordner nur für den eigenen Benutzer (OpenSSH verlangt das für Schlüsseldateien)
    pub fn restrict_dir_to_user(p: &Path) {
        let user = format!("{}\\{}", std::env::var("USERDOMAIN").unwrap_or_default(), std::env::var("USERNAME").unwrap_or_default());
        let _ = std::process::Command::new("icacls")
            .arg(p)
            .args(["/inheritance:r", "/grant:r", &format!("{user}:(OI)(CI)F"), "/q"])
            .creation_flags(CREATE_NO_WINDOW)
            .output();
    }

    fn dpapi(data: &[u8], entropy: &str, protect: bool) -> Result<Vec<u8>, String> {
        let ent = entropy.as_bytes();
        let input = CRYPT_INTEGER_BLOB { cbData: data.len() as u32, pbData: data.as_ptr() as *mut u8 };
        let ent_blob = CRYPT_INTEGER_BLOB { cbData: ent.len() as u32, pbData: ent.as_ptr() as *mut u8 };
        let mut out = CRYPT_INTEGER_BLOB { cbData: 0, pbData: null_mut() };
        let ok = unsafe {
            if protect {
                CryptProtectData(&input, null(), &ent_blob, null(), null(), CRYPTPROTECT_UI_FORBIDDEN, &mut out)
            } else {
                CryptUnprotectData(&input, null_mut(), &ent_blob, null(), null(), CRYPTPROTECT_UI_FORBIDDEN, &mut out)
            }
        };
        if ok == 0 {
            return Err(format!("DPAPI fehlgeschlagen ({})", std::io::Error::last_os_error()));
        }
        let v = unsafe { std::slice::from_raw_parts(out.pbData, out.cbData as usize).to_vec() };
        unsafe {
            std::ptr::write_bytes(out.pbData, 0, out.cbData as usize);
            LocalFree(out.pbData as _);
        }
        Ok(v)
    }

    /// Wie C# ProtectedData mit Entropie "RemoteManager|<Zweck>"
    pub fn protect(data: &[u8], purpose: &str) -> Result<Vec<u8>, String> {
        dpapi(data, &format!("RemoteManager|{purpose}"), true)
    }

    pub fn unprotect(data: &[u8], purpose: &str) -> Result<Vec<u8>, String> {
        dpapi(data, &format!("RemoteManager|{purpose}"), false)
    }

    pub fn store_auto_unlock(vault: &Path, key: &[u8; 32]) -> Result<(), String> {
        let (_, full) = crate::vault::path_id(vault);
        let enc = protect(key, &format!("AutoUnlock|{full}"))?;
        std::fs::write(super::auto_unlock_marker(vault), enc).map_err(|e| e.to_string())
    }

    pub fn load_auto_unlock(vault: &Path) -> Option<[u8; 32]> {
        let (_, full) = crate::vault::path_id(vault);
        let enc = std::fs::read(super::auto_unlock_marker(vault)).ok()?;
        let v = unprotect(&enc, &format!("AutoUnlock|{full}")).ok()?;
        v.as_slice().try_into().ok()
    }

    pub fn clear_auto_unlock(vault: &Path) {
        crate::sshpkg::wipe_and_delete(&super::auto_unlock_marker(vault));
    }

    // ---------- Windows-Anmeldeinformationsverwaltung ----------

    #[derive(Clone, Debug)]
    pub struct CredEntry {
        pub target: String,
        pub kind: u32,
        pub user: String,
        pub comment: String,
        pub secret: String,
        pub persist: u32,
    }

    impl CredEntry {
        pub fn is_ours(&self) -> bool {
            self.comment == MARKER
        }
    }

    pub fn cred_write(target: &str, user: &str, password: &str, persist: u32, comment: &str) -> Result<(), String> {
        let mut blob: Vec<u8> = password.encode_utf16().flat_map(|c| c.to_le_bytes()).collect();
        let mut t = wide(target);
        let mut u = wide(user);
        let mut c = wide(comment);
        let cred = CREDENTIALW {
            Flags: 0,
            Type: CRED_TYPE_GENERIC,
            TargetName: t.as_mut_ptr(),
            Comment: c.as_mut_ptr(),
            LastWritten: FILETIME { dwLowDateTime: 0, dwHighDateTime: 0 },
            CredentialBlobSize: blob.len() as u32,
            CredentialBlob: blob.as_mut_ptr(),
            Persist: persist,
            AttributeCount: 0,
            Attributes: null_mut(),
            TargetAlias: null_mut(),
            UserName: u.as_mut_ptr(),
        };
        let ok = unsafe { CredWriteW(&cred, 0) };
        blob.iter_mut().for_each(|b| *b = 0);
        if ok == 0 { Err(format!("CredWrite: {}", std::io::Error::last_os_error())) } else { Ok(()) }
    }

    unsafe fn entry(p: *const CREDENTIALW) -> CredEntry {
        let c = unsafe { &*p };
        let secret = if c.CredentialBlob.is_null() || c.CredentialBlobSize == 0 {
            String::new()
        } else {
            let words = unsafe { std::slice::from_raw_parts(c.CredentialBlob as *const u16, c.CredentialBlobSize as usize / 2) };
            String::from_utf16_lossy(words)
        };
        CredEntry {
            target: unsafe { from_wide(c.TargetName) },
            kind: c.Type,
            user: unsafe { from_wide(c.UserName) },
            comment: unsafe { from_wide(c.Comment) },
            secret,
            persist: c.Persist,
        }
    }

    pub fn cred_read(target: &str, kind: u32) -> Option<CredEntry> {
        let t = wide(target);
        let mut p: *mut CREDENTIALW = null_mut();
        if unsafe { CredReadW(t.as_ptr(), kind, 0, &mut p) } == 0 {
            return None;
        }
        let e = unsafe { entry(p) };
        unsafe { CredFree(p as _) };
        Some(e)
    }

    pub fn cred_delete(target: &str, kind: u32) -> bool {
        let t = wide(target);
        unsafe { CredDeleteW(t.as_ptr(), kind, 0) != 0 }
    }

    pub fn cred_enumerate(filter: &str) -> Vec<CredEntry> {
        let f = wide(filter);
        let mut count = 0u32;
        let mut arr: *mut *mut CREDENTIALW = null_mut();
        if unsafe { CredEnumerateW(f.as_ptr(), 0, &mut count, &mut arr) } == 0 {
            return Vec::new();
        }
        let list = (0..count as usize).map(|i| unsafe { entry(*arr.add(i)) }).collect();
        unsafe { CredFree(arr as _) };
        list
    }

    /// Secret Service gibt es nur unter Linux
    pub fn secret_tool_available() -> bool {
        false
    }

    pub fn wait_for_input_idle(child: &std::process::Child, ms: u32) {
        use std::os::windows::io::AsRawHandle;
        unsafe {
            windows_sys::Win32::System::Threading::WaitForInputIdle(child.as_raw_handle() as _, ms);
        }
    }

    /// Kennung der laufenden Instanz wie in der C#-Version (Program.cs): 6 Byte SHA-256 des Tresorpfads in Kleinbuchstaben
    pub fn instance_id(vault: &Path) -> String {
        crate::vault::path_id(vault).0[..12].to_string()
    }

    /// Signal „Fenster nach vorn holen“, das ein zweiter Start (C# oder Rust) an die laufende Instanz schickt
    pub struct Activation(windows_sys::Win32::Foundation::HANDLE);

    // SAFETY: ein Ereignis-Handle darf von jedem Thread aus benutzt werden
    unsafe impl Send for Activation {}

    impl Activation {
        /// Wartet auf das nächste Signal; false, wenn das Warten nicht möglich ist
        pub fn wait(&self) -> bool {
            use windows_sys::Win32::Foundation::WAIT_OBJECT_0;
            use windows_sys::Win32::System::Threading::{WaitForSingleObject, INFINITE};
            unsafe { WaitForSingleObject(self.0, INFINITE) == WAIT_OBJECT_0 }
        }
    }

    /// Einzelinstanz gemeinsam mit der C#-Version: benannter Mutex „Local\RemoteManager-<id>“ und Ereignis
    /// „Local\RemoteManager-activate-<id>“. Ok = wir laufen als Erste (der Mutex bleibt bis Programmende belegt),
    /// Err = eine Instanz läuft schon und wurde gebeten, ihr Fenster nach vorn zu holen.
    pub fn claim_instance(vault: &Path) -> Result<Option<Activation>, ()> {
        use windows_sys::Win32::Foundation::{CloseHandle, GetLastError, ERROR_ALREADY_EXISTS};
        use windows_sys::Win32::System::Threading::{CreateEventW, CreateMutexW, SetEvent};
        use windows_sys::Win32::UI::WindowsAndMessaging::{AllowSetForegroundWindow, ASFW_ANY};
        let id = instance_id(vault);
        unsafe {
            let mutex = CreateMutexW(null(), 1, wide(&format!("Local\\RemoteManager-{id}")).as_ptr());
            let running = !mutex.is_null() && GetLastError() == ERROR_ALREADY_EXISTS;
            let event = CreateEventW(null(), 0, 0, wide(&format!("Local\\RemoteManager-activate-{id}")).as_ptr());
            if running {
                // Die laufende Instanz darf ihr Fenster in den Vordergrund holen (sonst blinkt nur die Taskleiste)
                AllowSetForegroundWindow(ASFW_ANY);
                if !event.is_null() {
                    SetEvent(event);
                    CloseHandle(event);
                }
                CloseHandle(mutex);
                return Err(());
            }
            Ok((!event.is_null()).then_some(Activation(event)))
        }
    }

    /// Eigenes Hauptfenster (sichtbar, ohne Besitzer, mit Titel – winits Hilfsfenster „Winit Thread Event Target“ gilt auch als
    /// sichtbar, hat aber keinen) wiederherstellen und nach vorn holen; geht auch aus einem anderen Thread
    pub fn raise_own_window() {
        use windows_sys::Win32::Foundation::{HWND, LPARAM};
        use windows_sys::Win32::System::Threading::GetCurrentProcessId;
        use windows_sys::Win32::UI::WindowsAndMessaging::*;
        unsafe extern "system" fn each(hwnd: HWND, _: LPARAM) -> i32 {
            let mut pid = 0;
            unsafe {
                GetWindowThreadProcessId(hwnd, &mut pid);
                if pid != GetCurrentProcessId() || IsWindowVisible(hwnd) == 0 || !GetWindow(hwnd, GW_OWNER).is_null() || GetWindowTextLengthW(hwnd) == 0 {
                    return 1;
                }
                if IsIconic(hwnd) != 0 {
                    ShowWindowAsync(hwnd, SW_RESTORE);
                }
                SetForegroundWindow(hwnd);
            }
            0
        }
        unsafe {
            EnumWindows(Some(each), 0);
        }
    }
}

#[cfg(not(windows))]
mod unix {
    use base64::Engine;
    use base64::engine::general_purpose::STANDARD as B64;
    use std::io::Write;
    use std::path::Path;
    use std::process::{Command, Stdio};

    pub fn restrict_dir_to_user(p: &Path) {
        use std::os::unix::fs::PermissionsExt;
        let _ = std::fs::set_permissions(p, std::fs::Permissions::from_mode(0o700));
    }

    pub fn secret_tool_available() -> bool {
        Command::new("secret-tool").arg("--version").stdout(Stdio::null()).stderr(Stdio::null()).status().is_ok()
    }

    pub fn store_auto_unlock(vault: &Path, key: &[u8; 32]) -> Result<(), String> {
        let (id, full) = crate::vault::path_id(vault);
        let mut child = Command::new("secret-tool")
            .args(["store", &format!("--label=Remote Manager ({full})"), "application", "remote-manager", "vault", &id])
            .stdin(Stdio::piped())
            .stdout(Stdio::null())
            .stderr(Stdio::piped())
            .spawn()
            .map_err(|_| "secret-tool nicht gefunden – bitte das Paket „libsecret-tools“ (bzw. „libsecret“) installieren.".to_string())?;
        child.stdin.take().unwrap().write_all(B64.encode(key).as_bytes()).map_err(|e| e.to_string())?;
        let out = child.wait_with_output().map_err(|e| e.to_string())?;
        if !out.status.success() {
            return Err(format!("Secret Service: {}", String::from_utf8_lossy(&out.stderr)));
        }
        std::fs::write(super::auto_unlock_marker(vault), b"secret-service").map_err(|e| e.to_string())
    }

    pub fn load_auto_unlock(vault: &Path) -> Option<[u8; 32]> {
        let (id, _) = crate::vault::path_id(vault);
        let out = Command::new("secret-tool").args(["lookup", "application", "remote-manager", "vault", &id]).output().ok()?;
        if !out.status.success() {
            return None;
        }
        let v = B64.decode(String::from_utf8_lossy(&out.stdout).trim()).ok()?;
        v.as_slice().try_into().ok()
    }

    pub fn clear_auto_unlock(vault: &Path) {
        let (id, _) = crate::vault::path_id(vault);
        let _ = Command::new("secret-tool").args(["clear", "application", "remote-manager", "vault", &id]).output();
        let _ = std::fs::remove_file(super::auto_unlock_marker(vault));
    }
}
