//! Welche Fenster zu welcher Verbindung gerade offen sind. Gezählt werden die Programme, die der Remote Manager selbst gestartet hat und
//! deren Ende er mitbekommt: eingebaute RustDesk- und RDP-Fenster, mstsc, FreeRDP. SSH-Terminals und der installierte RustDesk-Client gehen
//! in fremden Programmen auf und stehen hier nicht.

use crate::rustdesk::Action;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};

struct Entry {
    number: u64,
    connection: String,
    action: Action,
    /// 0 = das Programm startet gerade
    pid: u32,
}

#[derive(Clone, Default)]
pub struct Open(Arc<Mutex<Vec<Entry>>>);

/// Ein offenes Fenster; mit der letzten Kopie verschwindet es aus der Liste
#[derive(Clone)]
pub struct Window(Arc<Guard>);

struct Guard {
    list: Open,
    number: u64,
}

impl Open {
    fn lock(&self) -> MutexGuard<'_, Vec<Entry>> {
        self.0.lock().unwrap_or_else(|e| e.into_inner())
    }

    pub fn enter(&self, connection: &str, action: Action) -> Window {
        static NEXT: AtomicU64 = AtomicU64::new(1);
        let number = NEXT.fetch_add(1, Ordering::Relaxed);
        self.lock().push(Entry { number, connection: connection.into(), action, pid: 0 });
        Window(Arc::new(Guard { list: self.clone(), number }))
    }

    pub fn is_empty(&self) -> bool {
        self.lock().is_empty()
    }

    /// Programm des zuletzt geöffneten Fensters dieser Art
    pub fn find(&self, connection: &str, action: Action) -> Option<u32> {
        self.lock().iter().rev().find(|e| e.connection == connection && e.action == action).map(|e| e.pid)
    }

    /// Fenster nach vorn holen; false = inzwischen ist keins mehr offen
    pub fn raise(&self, connection: &str, action: Action) -> bool {
        let Some(pid) = self.find(connection, action) else { return false };
        #[cfg(windows)]
        if pid != 0 {
            crate::platform::raise_window(pid);
        }
        let _ = pid;
        true
    }
}

impl Window {
    pub fn started(&self, pid: u32) {
        if let Some(e) = self.0.list.lock().iter_mut().find(|e| e.number == self.0.number) {
            e.pid = pid;
        }
    }
}

impl Drop for Guard {
    fn drop(&mut self) {
        self.list.lock().retain(|e| e.number != self.number);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn windows_come_and_go() {
        let open = Open::default();
        assert!(open.find("a", Action::Control).is_none() && !open.raise("a", Action::Control));
        let first = open.enter("a", Action::Control);
        assert_eq!(open.find("a", Action::Control), Some(0));
        first.started(11);
        let second = open.enter("a", Action::Control);
        second.started(12);
        assert_eq!(open.find("a", Action::Control), Some(12));
        assert!(open.find("a", Action::Files).is_none() && open.find("b", Action::Control).is_none(), "andere Art, andere Verbindung");
        drop(second);
        assert_eq!(open.find("a", Action::Control), Some(11));
        // der Thread, der auf das Ende des Programms wartet, hält seine eigene Kopie
        let waiting = first.clone();
        drop(first);
        assert_eq!(open.find("a", Action::Control), Some(11));
        drop(waiting);
        assert!(open.find("a", Action::Control).is_none());
    }

    /// Ein verkleinertes Fenster eines anderen Programms kommt wieder hoch
    #[cfg(windows)]
    #[test]
    #[ignore = "öffnet kurz ein Fenster"]
    fn raises_the_window_live() {
        use std::time::Duration;
        use windows_sys::Win32::UI::WindowsAndMessaging::{FindWindowW, IsIconic};
        let title = format!("rm-offen-{}", std::process::id());
        let script = format!("Add-Type -A System.Windows.Forms; $f=New-Object Windows.Forms.Form; $f.Text='{title}'; $f.WindowState='Minimized'; $t=New-Object Windows.Forms.Timer; $t.Interval=8000; $t.add_Tick({{$f.Close()}}); $t.Start(); [void]$f.ShowDialog()");
        let mut child = std::process::Command::new("powershell").args(["-NoProfile", "-Command", &script]).stdin(std::process::Stdio::null()).spawn().unwrap();
        let wide: Vec<u16> = title.encode_utf16().chain([0]).collect();
        // SAFETY: nur lesende Aufrufe; der Titel endet mit 0
        let hwnd = (0..300).find_map(|_| { std::thread::sleep(Duration::from_millis(20)); let h = unsafe { FindWindowW(std::ptr::null(), wide.as_ptr()) }; (!h.is_null()).then_some(h) }).expect("Fenster fehlt");
        assert!(unsafe { IsIconic(hwnd) } != 0);
        let open = Open::default();
        let window = open.enter("a", Action::Control);
        window.started(child.id());
        assert!(open.raise("a", Action::Control));
        let up = (0..100).any(|_| { std::thread::sleep(Duration::from_millis(20)); unsafe { IsIconic(hwnd) == 0 } });
        let _ = child.kill();
        let _ = child.wait();
        assert!(up);
    }

    /// Vom Start bis zum Ende eines echten Programms
    #[cfg(unix)]
    #[test]
    fn follows_the_program() {
        use std::os::unix::fs::PermissionsExt;
        use std::time::Duration;
        let dir = std::env::temp_dir().join(format!("rm-offen-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let (exe, stop) = (dir.join("fenster.sh"), dir.join("ende"));
        std::fs::write(&exe, format!("#!/bin/sh\nwhile [ ! -e '{}' ]; do sleep 0.05; done\n", stop.display())).unwrap();
        std::fs::set_permissions(&exe, std::fs::Permissions::from_mode(0o700)).unwrap();
        let open = Open::default();
        let p = crate::rdpsession::Params::from_json(r#"{"rdp":"full address:s:srv.example\n"}"#).unwrap();
        // Gleichzeitig laufende Tests können die eben geschriebene Datei noch offen halten („Text file busy“)
        (0..50).find_map(|_| crate::rdpsession::start_with(&exe, &p, open.enter("a", Action::Control)).ok().or_else(|| { std::thread::sleep(Duration::from_millis(20)); None })).unwrap();
        let pid = open.find("a", Action::Control).unwrap();
        assert!(pid != 0 && crate::launch::is_pid_alive(pid));
        std::fs::write(&stop, "").unwrap();
        assert!((0..200).any(|_| { std::thread::sleep(Duration::from_millis(20)); open.find("a", Action::Control).is_none() }), "Fenster zu, Eintrag noch da");
        // was gar nicht erst startet, gilt nicht als offen
        assert!(crate::rdpsession::start_with(&dir.join("fehlt"), &p, open.enter("a", Action::Control)).is_err());
        assert!(open.find("a", Action::Control).is_none());
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
