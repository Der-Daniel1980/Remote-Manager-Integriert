//! Betriebssystem-spezifische Funktionen.
//! Windows: DPAPI, Windows-Anmeldeinformationsverwaltung (für mstsc), Ordnerrechte.
//! Linux: Secret Service (KWallet / GNOME Keyring) über `secret-tool` für das automatische Entsperren.

use std::path::{Path, PathBuf};
use std::sync::atomic::AtomicU64;

/// So lange wartet ein Schreiber höchstens auf die Schreibsperre am Tresor (docs/AUTOMATION.md §1: 10 s, dann „busy“).
/// Tests setzen den Wert herunter.
pub static WRITE_LOCK_WAIT_MS: AtomicU64 = AtomicU64::new(10_000);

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
    pub const MARKER: &str = "RemoteManagerIntegriert";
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

    /// Text aus HKEY_LOCAL_MACHINE lesen (64-Bit-Sicht); None = nicht vorhanden
    pub fn registry_text(key: &str, value: &str) -> Option<String> {
        registry_read(windows_sys::Win32::System::Registry::HKEY_LOCAL_MACHINE, key, value)
    }

    fn registry_read(root: windows_sys::Win32::System::Registry::HKEY, key: &str, value: &str) -> Option<String> {
        use windows_sys::Win32::System::Registry::{RegGetValueW, RRF_RT_REG_SZ};
        let (k, v) = (wide(key), wide(value));
        let mut buf = vec![0u16; 1024];
        let mut len = (buf.len() * 2) as u32;
        // SAFETY: Puffer und Länge gehören zusammen; RegGetValueW schließt den Text immer mit 0 ab
        let r = unsafe { RegGetValueW(root, k.as_ptr(), v.as_ptr(), RRF_RT_REG_SZ, null_mut(), buf.as_mut_ptr() as _, &mut len) };
        if r != 0 {
            return None;
        }
        let n = buf.iter().position(|c| *c == 0).unwrap_or(buf.len());
        let s = String::from_utf16_lossy(&buf[..n]).trim().to_string();
        (!s.is_empty()).then_some(s)
    }

    /// Text aus HKEY_CURRENT_USER lesen; None = nicht vorhanden
    pub fn registry_user_text(key: &str, value: &str) -> Option<String> {
        registry_read(windows_sys::Win32::System::Registry::HKEY_CURRENT_USER, key, value)
    }

    /// Text in einem vorhandenen Schlüssel unter HKEY_CURRENT_USER ändern
    pub fn set_registry_user_text(key: &str, value: &str, text: &str) -> bool {
        use windows_sys::Win32::System::Registry::{HKEY_CURRENT_USER, REG_SZ, RegSetKeyValueW};
        let (k, v, t) = (wide(key), wide(value), wide(text));
        // SAFETY: alle Texte enden mit 0, die Länge zählt in Bytes samt der 0
        unsafe { RegSetKeyValueW(HKEY_CURRENT_USER, k.as_ptr(), v.as_ptr(), REG_SZ, t.as_ptr().cast(), (t.len() * 2) as u32) == 0 }
    }

    /// Laufende Prozesse, deren Programm eine dieser Dateien ist
    pub fn running_programs(files: &[std::path::PathBuf]) -> Vec<u32> {
        use windows_sys::Win32::Foundation::{CloseHandle, INVALID_HANDLE_VALUE};
        use windows_sys::Win32::System::Diagnostics::ToolHelp::*;
        use windows_sys::Win32::System::Threading::{OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION, QueryFullProcessImageNameW};
        // Kurznamen und Verweise auflösen; eine fehlende Datei kann nicht laufen
        let files: Vec<std::path::PathBuf> = files.iter().filter_map(|f| std::fs::canonicalize(f).ok()).collect();
        let names: Vec<String> = files.iter().filter_map(|f| Some(f.file_name()?.to_string_lossy().to_lowercase())).collect();
        let mut found = Vec::new();
        // SAFETY: Handles werden geschlossen, Puffer und Längen gehören zusammen
        unsafe {
            let snap = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0);
            if snap == INVALID_HANDLE_VALUE {
                return found;
            }
            let mut e = PROCESSENTRY32W { dwSize: size_of::<PROCESSENTRY32W>() as u32, ..Default::default() };
            let mut more = Process32FirstW(snap, &mut e) != 0;
            while more {
                if names.contains(&from_wide(e.szExeFile.as_ptr()).to_lowercase()) {
                    let h = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, e.th32ProcessID);
                    if !h.is_null() {
                        let mut buf = vec![0u16; 32768];
                        let mut len = buf.len() as u32;
                        if QueryFullProcessImageNameW(h, 0, buf.as_mut_ptr(), &mut len) != 0 {
                            let path = String::from_utf16_lossy(&buf[..len as usize]);
                            if std::fs::canonicalize(path).is_ok_and(|p| files.contains(&p)) {
                                found.push(e.th32ProcessID);
                            }
                        }
                        CloseHandle(h);
                    }
                }
                more = Process32NextW(snap, &mut e) != 0;
            }
            CloseHandle(snap);
        }
        found
    }

    pub fn end_process(pid: u32) {
        use windows_sys::Win32::Foundation::CloseHandle;
        use windows_sys::Win32::System::Threading::{OpenProcess, PROCESS_TERMINATE, TerminateProcess};
        // SAFETY: Handle wird geprüft und geschlossen
        unsafe {
            let h = OpenProcess(PROCESS_TERMINATE, 0, pid);
            if !h.is_null() {
                TerminateProcess(h, 1);
                CloseHandle(h);
            }
        }
    }

    /// DPAPI mit Entropie "RemoteManagerIntegriert|<Zweck>"
    pub fn protect(data: &[u8], purpose: &str) -> Result<Vec<u8>, String> {
        dpapi(data, &format!("RemoteManagerIntegriert|{purpose}"), true)
    }

    pub fn unprotect(data: &[u8], purpose: &str) -> Result<Vec<u8>, String> {
        dpapi(data, &format!("RemoteManagerIntegriert|{purpose}"), false)
    }

    // ---------- Proxy wie in den Windows-Internetoptionen ----------

    /// Proxy-Einstellung des angemeldeten Benutzers (Internetoptionen) und – bei PAC-Datei bzw. automatischer Suche – der
    /// daraus für `url` ermittelte Proxy. Ergebnis im WinHTTP-Format („host:port“, mehrere mit „;“, ggf. „https=…“) samt
    /// Ausnahmeliste; None = direkt bzw. nichts eingestellt. curl selbst kennt nur Umgebungsvariablen – ohne das hier
    /// liefe es in Firmennetzen mit PAC-Datei direkt ins Leere (Zeitüberschreitung).
    pub fn system_proxy(url: &str) -> Option<(String, String)> {
        use windows_sys::Win32::Foundation::GlobalFree;
        use windows_sys::Win32::Networking::WinHttp::*;
        fn take(p: windows_sys::core::PWSTR) -> String {
            if p.is_null() {
                return String::new();
            }
            let mut n = 0;
            // SAFETY: von WinHTTP geliefert, nullterminiert; danach mit GlobalFree freigegeben
            let s = unsafe {
                while *p.add(n) != 0 {
                    n += 1;
                }
                String::from_utf16_lossy(std::slice::from_raw_parts(p, n))
            };
            unsafe { GlobalFree(p as _) };
            s
        }
        let mut ie = WINHTTP_CURRENT_USER_IE_PROXY_CONFIG::default();
        // SAFETY: Struktur ist für den Aufruf vorbereitet; die Zeichenketten gibt take() frei
        if unsafe { WinHttpGetIEProxyConfigForCurrentUser(&mut ie) } == 0 {
            return None;
        }
        let (auto_detect, pac, manual, bypass) = (ie.fAutoDetect != 0, take(ie.lpszAutoConfigUrl), take(ie.lpszProxy), take(ie.lpszProxyBypass));
        if auto_detect || !pac.is_empty() {
            let agent = wide("RemoteManagerIntegriert");
            // SAFETY: einfache WinHTTP-Sitzung nur zum Auswerten der PAC-Datei, unten wieder geschlossen
            let session = unsafe { WinHttpOpen(agent.as_ptr(), WINHTTP_ACCESS_TYPE_NO_PROXY, null(), null(), 0) };
            if !session.is_null() {
                // höchstens wenige Sekunden auf die PAC-Datei warten (außerhalb des Firmennetzes ist sie nicht erreichbar)
                unsafe { WinHttpSetTimeouts(session, 3000, 3000, 3000, 3000) };
                let url_w = wide(url);
                let pac_w = wide(&pac);
                let mut opts = WINHTTP_AUTOPROXY_OPTIONS {
                    dwFlags: if pac.is_empty() { WINHTTP_AUTOPROXY_AUTO_DETECT } else { WINHTTP_AUTOPROXY_CONFIG_URL },
                    dwAutoDetectFlags: if pac.is_empty() { WINHTTP_AUTO_DETECT_TYPE_DHCP | WINHTTP_AUTO_DETECT_TYPE_DNS_A } else { 0 },
                    lpszAutoConfigUrl: if pac.is_empty() { null() } else { pac_w.as_ptr() },
                    lpvReserved: null_mut(),
                    dwReserved: 0,
                    fAutoLogonIfChallenged: 1,
                };
                let mut info = WINHTTP_PROXY_INFO::default();
                // SAFETY: alle Zeiger leben bis nach dem Aufruf; Ergebnis-Zeichenketten gibt take() frei
                let ok = unsafe { WinHttpGetProxyForUrl(session, url_w.as_ptr(), &mut opts, &mut info) } != 0;
                unsafe { WinHttpCloseHandle(session) };
                if ok {
                    let (proxy, bypass) = (take(info.lpszProxy), take(info.lpszProxyBypass));
                    return (info.dwAccessType == WINHTTP_ACCESS_TYPE_NAMED_PROXY && !proxy.is_empty()).then_some((proxy, bypass));
                }
            }
            // PAC nicht erreichbar/auswertbar: wie Windows auf einen fest eingetragenen Proxy zurückfallen
        }
        (!manual.is_empty()).then_some((manual, bypass))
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

    pub fn clear_auto_unlock(vault: &Path) -> Result<(), String> {
        let marker = super::auto_unlock_marker(vault);
        crate::sshpkg::wipe_and_delete(&marker);
        if marker.exists() { Err(format!("Der gespeicherte Schlüssel ließ sich nicht löschen: {}", marker.display())) } else { Ok(()) }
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

    /// Kennung der laufenden Instanz (für den Mutex): 6 Byte SHA-256 des Tresorpfads in Kleinbuchstaben
    pub fn instance_id(vault: &Path) -> String {
        crate::vault::path_id(vault).0[..12].to_string()
    }

    /// Schreibsperre am Tresor für „lesen → zusammenführen → schreiben“, gemeinsam für Fenster und Kommandozeile
    /// (docs/AUTOMATION.md §1): benannter Mutex „Local\RemoteManagerIntegriert-write-<InstanzId>“. Sie gilt, solange der Wert lebt.
    /// Ein Windows-Mutex gehört dem Thread, der ihn belegt hat: derselbe Thread bekäme ihn ein zweites Mal sofort, und
    /// freigeben darf nur er – das Handle (ein Zeiger) verhindert, dass die Sperre in einen anderen Thread wandert.
    pub struct WriteLock(windows_sys::Win32::Foundation::HANDLE);

    /// Name des Mutex der Schreibsperre – Fenster und Kommandozeile müssen denselben benutzen
    pub fn write_lock_name(vault: &Path) -> String {
        format!("Local\\RemoteManagerIntegriert-write-{}", instance_id(vault))
    }

    impl WriteLock {
        /// Wartet höchstens `wait_ms`. Ok(None): die Sperre blieb so lange belegt.
        pub fn acquire(vault: &Path, wait_ms: u64) -> Result<Option<WriteLock>, String> {
            use windows_sys::Win32::Foundation::{CloseHandle, GetLastError, ERROR_ACCESS_DENIED, WAIT_ABANDONED, WAIT_OBJECT_0, WAIT_TIMEOUT};
            use windows_sys::Win32::System::Threading::{CreateMutexW, WaitForSingleObject};
            let name = wide(&write_lock_name(vault));
            let deadline = std::time::Instant::now() + std::time::Duration::from_millis(wait_ms);
            unsafe {
                let mutex = loop {
                    let mutex = CreateMutexW(null(), 0, name.as_ptr());
                    if !mutex.is_null() {
                        break mutex;
                    }
                    let error = GetLastError();
                    // „Zugriff verweigert“: ein Programm mit höheren Rechten hat den Mutex angelegt und hält ihn – das ist
                    // „belegt“, kein Fehler. Warten, bis es fertig ist (der Mutex verschwindet mit seinem letzten Besitzer).
                    if error != ERROR_ACCESS_DENIED {
                        return Err(format!("Schreibsperre am Tresor: {}", std::io::Error::from_raw_os_error(error as i32)));
                    }
                    if std::time::Instant::now() >= deadline {
                        return Ok(None);
                    }
                    std::thread::sleep(std::time::Duration::from_millis(50));
                };
                // 0xFFFFFFFF hieße „unbegrenzt“
                match WaitForSingleObject(mutex, wait_ms.min(0xFFFF_FFFE) as u32) {
                    // WAIT_ABANDONED: der vorige Besitzer wurde beendet, ohne freizugeben – die Sperre gehört jetzt uns.
                    // Eine halb geschriebene Datei kann es dabei nicht geben (geschrieben wird daneben, dann umbenannt).
                    WAIT_OBJECT_0 | WAIT_ABANDONED => Ok(Some(WriteLock(mutex))),
                    WAIT_TIMEOUT => {
                        CloseHandle(mutex);
                        Ok(None)
                    }
                    _ => {
                        let e = std::io::Error::last_os_error();
                        CloseHandle(mutex);
                        Err(format!("Schreibsperre am Tresor: {e}"))
                    }
                }
            }
        }
    }

    impl Drop for WriteLock {
        fn drop(&mut self) {
            use windows_sys::Win32::Foundation::CloseHandle;
            use windows_sys::Win32::System::Threading::ReleaseMutex;
            unsafe {
                ReleaseMutex(self.0);
                CloseHandle(self.0);
            }
        }
    }

    /// Signal „Fenster nach vorn holen“, das ein zweiter Start an die laufende Instanz schickt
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

    /// Einzelinstanz gemeinsam mit der C#-Version: benannter Mutex „Local\RemoteManagerIntegriert-<id>“ und Ereignis
    /// „Local\RemoteManagerIntegriert-activate-<id>“. Ok = wir laufen als Erste (der Mutex bleibt bis Programmende belegt),
    /// Err = eine Instanz läuft schon und wurde gebeten, ihr Fenster nach vorn zu holen.
    pub fn claim_instance(vault: &Path) -> Result<Option<Activation>, ()> {
        use windows_sys::Win32::Foundation::{CloseHandle, GetLastError, ERROR_ACCESS_DENIED, ERROR_ALREADY_EXISTS};
        use windows_sys::Win32::System::Threading::{CreateEventW, CreateMutexW, SetEvent};
        use windows_sys::Win32::UI::WindowsAndMessaging::{AllowSetForegroundWindow, ASFW_ANY};
        let id = instance_id(vault);
        let (mutex_name, event_name) = (wide(&format!("Local\\RemoteManagerIntegriert-{id}")), wide(&format!("Local\\RemoteManagerIntegriert-activate-{id}")));
        unsafe {
            let mutex = CreateMutexW(null(), 1, mutex_name.as_ptr());
            // den Fehlercode sofort lesen – jede weitere Systemfunktion (auch das Freigeben von Speicher) kann ihn ändern
            let error = GetLastError();
            // „Zugriff verweigert“: der Mutex gehört einer Instanz mit höheren Rechten – auch dann läuft schon eine
            let running = if mutex.is_null() { error == ERROR_ACCESS_DENIED } else { error == ERROR_ALREADY_EXISTS };
            let event = CreateEventW(null(), 0, 0, event_name.as_ptr());
            if running {
                // Die laufende Instanz darf ihr Fenster in den Vordergrund holen (sonst blinkt nur die Taskleiste)
                AllowSetForegroundWindow(ASFW_ANY);
                if !event.is_null() {
                    SetEvent(event);
                    CloseHandle(event);
                }
                if !mutex.is_null() {
                    CloseHandle(mutex);
                }
                return Err(());
            }
            Ok((!event.is_null()).then_some(Activation(event)))
        }
    }

    /// Eigenes Hauptfenster (sichtbar, ohne Besitzer, mit Titel – winits Hilfsfenster „Winit Thread Event Target“ gilt auch als
    /// sichtbar, hat aber keinen) wiederherstellen und nach vorn holen; geht auch aus einem anderen Thread
    pub fn raise_own_window() {
        raise_window(std::process::id());
    }

    /// Dasselbe für das Fenster eines anderen Programms. Windows lässt das zu, solange der Benutzer gerade hier geklickt hat.
    pub fn raise_window(of: u32) {
        use windows_sys::Win32::Foundation::{HWND, LPARAM};
        use windows_sys::Win32::UI::WindowsAndMessaging::*;
        unsafe extern "system" fn each(hwnd: HWND, of: LPARAM) -> i32 {
            let mut pid = 0;
            unsafe {
                GetWindowThreadProcessId(hwnd, &mut pid);
                if pid != of as u32 || IsWindowVisible(hwnd) == 0 || !GetWindow(hwnd, GW_OWNER).is_null() || GetWindowTextLengthW(hwnd) == 0 {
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
            EnumWindows(Some(each), of as LPARAM);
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

    /// Laufende Prozesse, deren Programm eine dieser Dateien ist
    pub fn running_programs(files: &[std::path::PathBuf]) -> Vec<u32> {
        use std::os::unix::fs::MetadataExt;
        let id = |p: &Path| std::fs::metadata(p).ok().map(|m| (m.dev(), m.ino()));
        let files: Vec<_> = files.iter().filter_map(|f| id(f)).collect();
        let Ok(all) = std::fs::read_dir("/proc") else { return Vec::new() };
        // Prozesse anderer Benutzer lassen sich nicht nachsehen und zählen nicht
        all.flatten().filter_map(|e| Some((e.file_name().to_str()?.parse().ok()?, id(&e.path().join("exe"))?))).filter(|(_, exe)| files.contains(exe)).map(|(pid, _)| pid).collect()
    }

    pub fn end_process(pid: u32) {
        // SAFETY: einfacher Systemaufruf; 0 und Werte jenseits von i32 meinten mehrere Prozesse
        if let Some(pid) = i32::try_from(pid).ok().filter(|p| *p > 0) {
            unsafe { libc::kill(pid, libc::SIGKILL) };
        }
    }

    /// Schreibsperre am Tresor für „lesen → zusammenführen → schreiben“ (docs/AUTOMATION.md §1): Dateisperre auf
    /// `<lokaler Ordner>/write-<TresorId>.lock`. Sie gilt, solange der Wert lebt. Anders als der Windows-Mutex sperrt sie
    /// auch gegen denselben Thread – wer sie hält, darf sie nicht noch einmal anfordern.
    pub struct WriteLock(std::fs::File);

    impl WriteLock {
        /// Wartet höchstens `wait_ms`. Ok(None): die Sperre blieb so lange belegt.
        pub fn acquire(vault: &Path, wait_ms: u64) -> Result<Option<WriteLock>, String> {
            use std::time::{Duration, Instant};
            let (id, _) = crate::vault::path_id(vault);
            let path = crate::paths::local_dir().join(format!("write-{id}.lock"));
            let file = std::fs::OpenOptions::new()
                .create(true)
                .truncate(false)
                .write(true)
                .open(&path)
                .map_err(|e| format!("Schreibsperre {}: {e}", path.display()))?;
            let end = Instant::now() + Duration::from_millis(wait_ms);
            loop {
                match file.try_lock() {
                    Ok(()) => return Ok(Some(WriteLock(file))),
                    Err(std::fs::TryLockError::WouldBlock) => {}
                    Err(std::fs::TryLockError::Error(e)) => return Err(format!("Schreibsperre {}: {e}", path.display())),
                }
                if Instant::now() >= end {
                    return Ok(None);
                }
                std::thread::sleep(Duration::from_millis(20));
            }
        }
    }

    impl Drop for WriteLock {
        fn drop(&mut self) {
            let _ = self.0.unlock();
        }
    }

    /// Welche `KDE_SESSION_VERSION` `xdg-open` braucht. None: nichts zu ergänzen.
    /// Fehlt sie in einer KDE-Sitzung (Start aus einem Programm, das die Umgebung nicht ganz weitergibt), ruft `xdg-open` das
    /// `kfmclient` aus KDE 3 auf. Das gibt es nicht mehr: Es öffnet sich nichts, und trotzdem meldet `xdg-open` Erfolg.
    fn missing_kde_version(desktop: &str, version: &str, installed: impl Fn(&str) -> bool) -> Option<&'static str> {
        if !version.is_empty() || !desktop.split(':').any(|d| d == "KDE") {
            return None;
        }
        [("kde-open", "6"), ("kde-open5", "5")].into_iter().find(|(program, _)| installed(program)).map(|(_, v)| v)
    }

    /// Datei, Ordner oder Adresse mit dem Standardprogramm öffnen. Wartet höchstens `wait` darauf, ob `xdg-open` einen Fehler meldet;
    /// läuft es dann noch (manche Browser bleiben daran hängen), gilt das als geöffnet.
    pub fn xdg_open(target: &std::ffi::OsStr, wait: std::time::Duration) -> Result<(), String> {
        let env = |name| std::env::var(name).unwrap_or_default();
        let mut cmd = Command::new("xdg-open");
        cmd.arg(target).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null());
        if let Some(v) = missing_kde_version(&env("XDG_CURRENT_DESKTOP"), &env("KDE_SESSION_VERSION"), |p| crate::launch::find_in_path(p).is_some()) {
            cmd.env("KDE_SESSION_VERSION", v).env("KDE_FULL_SESSION", "true");
        }
        let mut child = cmd.spawn().map_err(|e| format!("xdg-open: {e}"))?;
        let end = std::time::Instant::now() + wait;
        loop {
            match child.try_wait() {
                Ok(Some(s)) if s.success() => return Ok(()),
                Ok(Some(s)) => return Err(format!("xdg-open meldet einen Fehler ({s})")),
                Ok(None) if std::time::Instant::now() < end => std::thread::sleep(std::time::Duration::from_millis(50)),
                _ => break,
            }
        }
        // abholen, sobald es endet, sonst bliebe ein Zombie-Prozess
        std::thread::spawn(move || child.wait());
        Ok(())
    }

    #[cfg(test)]
    #[test]
    fn kde_version_for_xdg_open() {
        let plasma6 = |p: &str| p == "kde-open" || p == "kde-open5";
        assert_eq!(missing_kde_version("KDE", "", plasma6), Some("6"));
        assert_eq!(missing_kde_version("ubuntu:KDE", "", |p| p == "kde-open5"), Some("5"));
        // vorhandene Angabe, andere Oberfläche und fehlendes Programm: nichts ändern
        assert_eq!(missing_kde_version("KDE", "6", plasma6), None);
        assert_eq!(missing_kde_version("GNOME", "", plasma6), None);
        assert_eq!(missing_kde_version("", "", plasma6), None);
        assert_eq!(missing_kde_version("KDE", "", |_| false), None);
    }

    pub fn secret_tool_available() -> bool {
        Command::new("secret-tool").arg("--version").stdout(Stdio::null()).stderr(Stdio::null()).status().is_ok()
    }

    pub fn store_auto_unlock(vault: &Path, key: &[u8; 32]) -> Result<(), String> {
        let (id, full) = crate::vault::path_id(vault);
        let mut child = Command::new("secret-tool")
            .args(["store", &format!("--label=Remote Manager Integriert ({full})"), "application", "remote-manager-integriert", "vault", &id])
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
        let out = Command::new("secret-tool").args(["lookup", "application", "remote-manager-integriert", "vault", &id]).output().ok()?;
        if !out.status.success() {
            return None;
        }
        let v = B64.decode(String::from_utf8_lossy(&out.stdout).trim()).ok()?;
        v.as_slice().try_into().ok()
    }

    pub fn clear_auto_unlock(vault: &Path) -> Result<(), String> {
        let marker = super::auto_unlock_marker(vault);
        if !marker.exists() {
            return Ok(());
        }
        let (id, _) = crate::vault::path_id(vault);
        let tool = |action| Command::new("secret-tool").args([action, "application", "remote-manager-integriert", "vault", &id]).output();
        let _ = tool("clear");
        let _ = std::fs::remove_file(marker);
        // „clear“ meldet auch dann einen Fehler, wenn es nichts zu löschen gab. Es zählt, ob der Schlüssel noch da ist
        match tool("lookup") {
            Ok(out) if out.status.success() && !out.stdout.is_empty() => {
                Err("Der Schlüssel steht noch im Kennwortspeicher (KWallet / Secret Service) und ließ sich nicht löschen. Bitte dort von Hand entfernen.".into())
            }
            _ => Ok(()),
        }
    }
}
