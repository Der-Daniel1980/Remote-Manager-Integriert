//! Kanal zwischen dem MCP-Prozess und dem laufenden Hauptprogramm, nur auf diesem PC und nur für dasselbe Benutzerkonto; kein Netzwerkport.
//! Windows: Named Pipe mit zufälligem Namen, der in einer Datei im Benutzerordner steht. Linux: Socket im Laufzeitordner des Benutzers.
//!
//! Je Verbindung eine JSON-Zeile hin und eine zurück. Die erste Verbindung eines Programms (`hello`) bleibt offen: Reißt sie ab, enden
//! dessen Sitzungen.

use super::hub::Hub;
use super::leitung::Ergebnis;
use crate::vault;
use serde_json::{Value, json};
use std::io::{self, BufRead, BufReader, Read, Write};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

const MAX_REQUEST: u64 = 256 * 1024;
const MAX_REPLY: u64 = 16 * 1024 * 1024;
const MOST: usize = 48;

/// Wo der Kanal zu finden ist
#[derive(Clone)]
pub struct Ort {
    #[cfg_attr(not(windows), allow(dead_code))]
    file: PathBuf,
    #[cfg_attr(windows, allow(dead_code))]
    socket: PathBuf,
}

impl Ort {
    pub fn of(vault: &Path) -> Ort {
        Self::within(&crate::paths::local_dir(), &crate::paths::secret_dir(), vault)
    }

    pub fn within(local: &Path, secret: &Path, vault: &Path) -> Ort {
        let id = vault::path_id(vault).0;
        Ort { file: local.join(format!("claude-kanal-{id}.txt")), socket: secret.join(format!("claude-{id}.sock")) }
    }
}

/// Lauschender Kanal; mit dem Wert endet er
pub struct Kanal {
    stop: Arc<AtomicBool>,
    ort: Ort,
}

impl Kanal {
    pub fn start(ort: &Ort, hub: &Arc<Hub>) -> io::Result<Kanal> {
        let stop = Arc::new(AtomicBool::new(false));
        let mut listener = system::Listener::new(ort)?;
        let (halt, hub, open) = (stop.clone(), hub.clone(), Arc::new(AtomicUsize::new(0)));
        std::thread::spawn(move || {
            while !halt.load(Ordering::SeqCst) {
                let Ok(conn) = listener.accept() else {
                    std::thread::sleep(std::time::Duration::from_millis(200));
                    continue;
                };
                if halt.load(Ordering::SeqCst) || open.load(Ordering::SeqCst) >= MOST {
                    continue;
                }
                open.fetch_add(1, Ordering::SeqCst);
                let (hub, open) = (hub.clone(), open.clone());
                std::thread::spawn(move || {
                    let _ = serve(&conn, &hub);
                    drop(conn);
                    open.fetch_sub(1, Ordering::SeqCst);
                });
            }
        });
        Ok(Kanal { stop, ort: ort.clone() })
    }
}

impl Drop for Kanal {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::SeqCst);
        // Der Thread wartet auf eine Verbindung: mit einer eigenen wecken
        let _ = system::connect(&self.ort);
        system::clean(&self.ort);
    }
}

fn read_line(from: impl Read, max: u64) -> io::Result<String> {
    let mut line = String::new();
    BufReader::new(from.take(max)).read_line(&mut line)?;
    if line.ends_with('\n') { Ok(line) } else { Err(io::ErrorKind::UnexpectedEof.into()) }
}

fn serve(conn: &system::Conn, hub: &Hub) -> io::Result<()> {
    let v: Value = serde_json::from_str(&read_line(conn.io(), MAX_REQUEST)?)?;
    let say = |v: Value| {
        let mut to = conn.io();
        to.write_all(format!("{v}\n").as_bytes())?;
        conn.finish()
    };
    if let Some(key) = v["hello"].as_str() {
        if !hub.hello(key, v["name"].as_str().unwrap_or_default()) {
            return say(json!({ "error": "refused" }));
        }
        let told = say(json!({ "text": "ok" }));
        if told.is_ok() {
            // bleibt stehen, bis das andere Programm geht
            let _ = conn.io().read(&mut [0; 1]);
        }
        hub.gone(key);
        return told;
    }
    let t = |k: &str| v[k].as_str().unwrap_or_default();
    say(match hub.handle(t("client"), t("tool"), &v["args"]) {
        Ok(e) => json!({ "text": e.text, "image": e.image }),
        Err(e) => json!({ "error": e }),
    })
}

/// Seite des MCP-Prozesses
pub struct Zugang {
    ort: Ort,
    key: String,
    name: String,
    /// offene Anmeldung
    hello: Option<system::Conn>,
}

const NOBODY: &str = "Remote Manager is not reachable. It has to be running and unlocked, and the user has to switch on \"Claude-Zugriff\" in its side bar.";

impl Zugang {
    pub fn new(ort: Ort, name: &str) -> Zugang {
        Zugang { ort, key: crate::model::new_id(), name: name.into(), hello: None }
    }

    /// Anmelden, falls noch nicht geschehen oder das Hauptprogramm inzwischen neu gestartet ist. Zurück kommt, was für einen Aufruf nötig ist.
    pub fn ready(&mut self) -> Result<Aufruf, String> {
        if self.hello.as_ref().is_some_and(|h| !h.alive()) {
            self.hello = None;
        }
        if self.hello.is_none() {
            let conn = system::connect(&self.ort).map_err(|_| NOBODY)?;
            // Eine neue Kennung: Die alte kann drüben noch einen Moment gelten
            self.key = crate::model::new_id();
            let r = exchange(&conn, &json!({ "hello": self.key, "name": self.name })).map_err(|_| NOBODY)?;
            if r["text"] != "ok" {
                return Err("Remote Manager refused the connection: too many Claude programs at once.".into());
            }
            self.hello = Some(conn);
        }
        Ok(Aufruf { ort: self.ort.clone(), key: self.key.clone() })
    }

    pub fn set_name(&mut self, name: &str) {
        self.name = name.into();
    }
}

pub struct Aufruf {
    ort: Ort,
    key: String,
}

impl Aufruf {
    pub fn call(&self, tool: &str, args: &Value) -> Result<Ergebnis, String> {
        let conn = system::connect(&self.ort).map_err(|_| NOBODY)?;
        let v = exchange(&conn, &json!({ "client": self.key, "tool": tool, "args": args })).map_err(|_| "Remote Manager closed the connection. Check whether it is still running and unlocked.")?;
        match v["error"].as_str() {
            Some(e) => Err(e.into()),
            None => Ok(Ergebnis {
                text: v["text"].as_str().unwrap_or_default().into(),
                image: v["image"].as_array().and_then(|i| Some((i.first()?.as_str()?.into(), i.get(1)?.as_str()?.into()))),
            }),
        }
    }
}

fn exchange(conn: &system::Conn, v: &Value) -> io::Result<Value> {
    conn.io().write_all(format!("{v}\n").as_bytes())?;
    Ok(serde_json::from_str(&read_line(conn.io(), MAX_REPLY)?)?)
}

#[cfg(unix)]
mod system {
    use super::Ort;
    use std::io::{self, Read, Write};
    use std::os::fd::AsRawFd;
    use std::os::unix::fs::PermissionsExt;
    use std::os::unix::net::{UnixListener, UnixStream};

    pub struct Conn(UnixStream);

    impl Conn {
        pub fn io(&self) -> impl Read + Write + '_ {
            &self.0
        }
        pub fn finish(&self) -> io::Result<()> {
            Ok(())
        }
        /// Hat die Gegenseite noch nicht geschlossen?
        pub fn alive(&self) -> bool {
            let mut b = 0u8;
            let n = unsafe { libc::recv(self.0.as_raw_fd(), (&raw mut b).cast(), 1, libc::MSG_PEEK | libc::MSG_DONTWAIT) };
            n < 0 && matches!(io::Error::last_os_error().kind(), io::ErrorKind::WouldBlock | io::ErrorKind::Interrupted)
        }
    }

    /// Nur dasselbe Benutzerkonto. Der Ordner lässt ohnehin niemand anderen hinein.
    fn same_user(s: &UnixStream) -> bool {
        #[cfg(target_os = "linux")]
        {
            let mut c = libc::ucred { pid: 0, uid: u32::MAX, gid: 0 };
            let mut len = size_of::<libc::ucred>() as libc::socklen_t;
            let r = unsafe { libc::getsockopt(s.as_raw_fd(), libc::SOL_SOCKET, libc::SO_PEERCRED, (&raw mut c).cast(), &mut len) };
            r == 0 && c.uid == unsafe { libc::geteuid() }
        }
        #[cfg(not(target_os = "linux"))]
        {
            let _ = s;
            true
        }
    }

    pub struct Listener(UnixListener);

    impl Listener {
        pub fn new(ort: &Ort) -> io::Result<Listener> {
            // Übrig von einem Absturz: Es läuft nur ein Hauptprogramm je Tresor
            clean(ort);
            let l = UnixListener::bind(&ort.socket)?;
            std::fs::set_permissions(&ort.socket, std::fs::Permissions::from_mode(0o600))?;
            Ok(Listener(l))
        }
        pub fn accept(&mut self) -> io::Result<Conn> {
            let (s, _) = self.0.accept()?;
            if same_user(&s) { Ok(Conn(s)) } else { Err(io::ErrorKind::PermissionDenied.into()) }
        }
    }

    pub fn connect(ort: &Ort) -> io::Result<Conn> {
        let s = UnixStream::connect(&ort.socket)?;
        if same_user(&s) { Ok(Conn(s)) } else { Err(io::ErrorKind::PermissionDenied.into()) }
    }

    pub fn clean(ort: &Ort) {
        let _ = std::fs::remove_file(&ort.socket);
    }
}

#[cfg(windows)]
mod system {
    use super::Ort;
    use std::fs::File;
    use std::io::{self, Read, Write};
    use std::os::windows::ffi::OsStrExt;
    use std::os::windows::fs::OpenOptionsExt;
    use std::os::windows::io::{AsRawHandle, FromRawHandle};
    use std::ptr::null_mut;
    use windows_sys::Win32::Foundation::{CloseHandle, ERROR_PIPE_BUSY, ERROR_PIPE_CONNECTED, GetLastError, HANDLE, INVALID_HANDLE_VALUE, LocalFree};
    use windows_sys::Win32::Security::Authorization::{ConvertSidToStringSidW, ConvertStringSecurityDescriptorToSecurityDescriptorW, GetSecurityInfo, SDDL_REVISION_1, SE_KERNEL_OBJECT};
    use windows_sys::Win32::Security::{GetTokenInformation, OWNER_SECURITY_INFORMATION, PSECURITY_DESCRIPTOR, PSID, SECURITY_ATTRIBUTES, TOKEN_QUERY, TOKEN_USER, TokenUser};
    use windows_sys::Win32::Storage::FileSystem::{FILE_FLAG_FIRST_PIPE_INSTANCE, FlushFileBuffers, PIPE_ACCESS_DUPLEX, SECURITY_IDENTIFICATION, SECURITY_SQOS_PRESENT};
    use windows_sys::Win32::System::Pipes::{ConnectNamedPipe, CreateNamedPipeW, PIPE_READMODE_BYTE, PIPE_REJECT_REMOTE_CLIENTS, PIPE_TYPE_BYTE, PIPE_UNLIMITED_INSTANCES, PIPE_WAIT, PeekNamedPipe, WaitNamedPipeW};
    use windows_sys::Win32::System::Threading::{GetCurrentProcess, OpenProcessToken};

    const PREFIX: &str = r"\\.\pipe\RemoteManagerIntegriert-claude-";

    pub struct Conn(File);

    impl Conn {
        pub fn io(&self) -> impl Read + Write + '_ {
            &self.0
        }
        /// Erst schließen, wenn die Gegenseite alles gelesen hat
        pub fn finish(&self) -> io::Result<()> {
            if unsafe { FlushFileBuffers(self.0.as_raw_handle()) } == 0 { Err(io::Error::last_os_error()) } else { Ok(()) }
        }
        pub fn alive(&self) -> bool {
            unsafe { PeekNamedPipe(self.0.as_raw_handle(), null_mut(), 0, null_mut(), null_mut(), null_mut()) != 0 }
        }
    }

    fn wide(s: &str) -> Vec<u16> {
        std::ffi::OsStr::new(s).encode_wide().chain([0]).collect()
    }

    /// `sid` muss gültig sein
    unsafe fn sid_text(sid: PSID) -> io::Result<String> {
        unsafe {
            let mut text = null_mut();
            if ConvertSidToStringSidW(sid, &mut text) == 0 {
                return Err(io::Error::last_os_error());
            }
            let n = (0..).take_while(|i| *text.add(*i) != 0).count();
            let sid = String::from_utf16_lossy(std::slice::from_raw_parts(text, n));
            LocalFree(text.cast());
            Ok(sid)
        }
    }

    /// Wem die Leitung gehört. Ein anderes Konto kann sich hier nicht als dieses ausgeben.
    fn owner(pipe: &File) -> io::Result<String> {
        unsafe {
            let (mut sid, mut sd) = (null_mut(), null_mut());
            let r = GetSecurityInfo(pipe.as_raw_handle(), SE_KERNEL_OBJECT, OWNER_SECURITY_INFORMATION, &mut sid, null_mut(), null_mut(), null_mut(), &mut sd);
            if r != 0 {
                return Err(io::Error::from_raw_os_error(r as i32));
            }
            let text = sid_text(sid);
            LocalFree(sd);
            text
        }
    }

    /// SID des eigenen Benutzerkontos
    fn own_sid() -> io::Result<String> {
        unsafe {
            let mut token: HANDLE = null_mut();
            if OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut token) == 0 {
                return Err(io::Error::last_os_error());
            }
            // u64: TOKEN_USER braucht die Ausrichtung eines Zeigers
            let (mut buf, mut len) = ([0u64; 32], 0);
            let ok = GetTokenInformation(token, TokenUser, buf.as_mut_ptr().cast(), size_of_val(&buf) as u32, &mut len);
            CloseHandle(token);
            if ok == 0 {
                return Err(io::Error::last_os_error());
            }
            sid_text((*buf.as_ptr().cast::<TOKEN_USER>()).User.Sid)
        }
    }

    pub struct Listener {
        name: Vec<u16>,
        security: PSECURITY_DESCRIPTOR,
        /// nächster Anschluss; es gibt immer einen, damit niemand den Namen übernehmen kann
        next: Option<File>,
    }
    // Der Zeiger gehört nur diesem Wert
    unsafe impl Send for Listener {}

    impl Drop for Listener {
        fn drop(&mut self) {
            unsafe { LocalFree(self.security) };
        }
    }

    impl Listener {
        pub fn new(ort: &Ort) -> io::Result<Listener> {
            let name = format!("{PREFIX}{}", crate::model::new_id());
            let mut security = null_mut();
            // Zugriff nur für dieses Benutzerkonto, nichts geerbt
            let me = own_sid()?;
            let sddl = wide(&format!("O:{me}D:P(A;;GA;;;{me})"));
            if unsafe { ConvertStringSecurityDescriptorToSecurityDescriptorW(sddl.as_ptr(), SDDL_REVISION_1, &mut security, null_mut()) } == 0 {
                return Err(io::Error::last_os_error());
            }
            let mut l = Listener { name: wide(&name), security, next: None };
            l.next = Some(l.instance(FILE_FLAG_FIRST_PIPE_INSTANCE)?);
            crate::paths::write_replace(&ort.file, &name)?;
            Ok(l)
        }

        fn instance(&self, extra: u32) -> io::Result<File> {
            let sa = SECURITY_ATTRIBUTES { nLength: size_of::<SECURITY_ATTRIBUTES>() as u32, lpSecurityDescriptor: self.security, bInheritHandle: 0 };
            let mode = PIPE_TYPE_BYTE | PIPE_READMODE_BYTE | PIPE_WAIT | PIPE_REJECT_REMOTE_CLIENTS;
            let h = unsafe { CreateNamedPipeW(self.name.as_ptr(), PIPE_ACCESS_DUPLEX | extra, mode, PIPE_UNLIMITED_INSTANCES, 65536, 65536, 0, &sa) };
            if h == INVALID_HANDLE_VALUE { Err(io::Error::last_os_error()) } else { Ok(unsafe { File::from_raw_handle(h) }) }
        }

        pub fn accept(&mut self) -> io::Result<Conn> {
            let pipe = match self.next.take() {
                Some(p) => p,
                None => self.instance(0)?,
            };
            let ok = unsafe { ConnectNamedPipe(pipe.as_raw_handle(), null_mut()) != 0 || GetLastError() == ERROR_PIPE_CONNECTED };
            let error = io::Error::last_os_error();
            self.next = self.instance(0).ok();
            if ok { Ok(Conn(pipe)) } else { Err(error) }
        }
    }

    pub fn connect(ort: &Ort) -> io::Result<Conn> {
        let name = std::fs::read_to_string(&ort.file)?;
        if !name.starts_with(PREFIX) {
            return Err(io::ErrorKind::InvalidData.into());
        }
        for _ in 0..20 {
            // Die Gegenseite darf uns erkennen, aber nicht in unserem Namen handeln
            match std::fs::OpenOptions::new().read(true).write(true).security_qos_flags(SECURITY_SQOS_PRESENT | SECURITY_IDENTIFICATION).open(&name) {
                // Nach einem Absturz könnte ein anderes Konto den alten Namen benutzen
                Ok(f) => return if owner(&f)? == own_sid()? { Ok(Conn(f)) } else { Err(io::ErrorKind::PermissionDenied.into()) },
                Err(e) if e.raw_os_error() == Some(ERROR_PIPE_BUSY as i32) => unsafe {
                    WaitNamedPipeW(wide(&name).as_ptr(), 500);
                },
                Err(e) => return Err(e),
            }
        }
        Err(io::ErrorKind::TimedOut.into())
    }

    pub fn clean(ort: &Ort) {
        let _ = std::fs::remove_file(&ort.file);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ki::hub::tests::{device, hub};
    use std::time::Duration;

    #[test]
    fn calls_reach_the_hub() {
        let dir = std::env::temp_dir().join(format!("rm-kanal-{}", crate::model::new_id()));
        std::fs::create_dir_all(&dir).unwrap();
        let ort = Ort::within(&dir, &dir, Path::new("test.rmv"));
        let (h, _) = hub("kanal");
        let mut z = Zugang::new(ort.clone(), "claude-code");
        assert!(z.ready().is_err_and(|e| e == NOBODY));
        let k = Kanal::start(&ort, &h).unwrap();
        // ausgeschaltet
        assert!(z.ready().unwrap().call("list_connections", &json!({})).unwrap_err().contains("switched off"));
        h.set(true, true, vec![device("a", true)]);
        // mehrere gleichzeitig, auch große
        std::thread::scope(|s| {
            for _ in 0..8 {
                let a = z.ready().unwrap();
                s.spawn(move || assert!(a.call("list_connections", &json!({"x": "ä".repeat(50_000)})).unwrap().text.contains("Gerät a")));
            }
        });
        assert_eq!(h.clients(), 1);
        // Wer nur eine Kennung errät oder keine hat, kommt nicht weiter
        let foreign = Aufruf { ort: ort.clone(), key: crate::model::new_id() };
        assert!(foreign.call("list_connections", &json!({})).unwrap_err().contains("Not connected"));
        // Unsinn stört nicht
        system::connect(&ort).unwrap().io().write_all(b"x\n").unwrap();
        drop(system::connect(&ort).unwrap());
        assert!(z.ready().unwrap().call("list_connections", &json!({})).is_ok());
        // Geht das Programm, ist es abgemeldet
        drop(z);
        for _ in 0..200 {
            if h.clients() == 0 {
                break;
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        assert_eq!(h.clients(), 0);
        drop(k);
        std::thread::sleep(Duration::from_millis(50));
        assert!(system::connect(&ort).is_err(), "der Kanal ist zu");
        // Neustart des Hauptprogramms: meldet sich von selbst neu an
        let k = Kanal::start(&ort, &h).unwrap();
        assert!(Zugang::new(ort.clone(), "x").ready().is_ok());
        drop(k);
        std::fs::remove_dir_all(dir).unwrap();
    }
}
