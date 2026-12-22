use super::*;
use std::os::fd::{AsFd, AsRawFd};
use std::sync::Condvar;
use std::time::Duration;
use x11rb::connection::Connection;
use x11rb::protocol::Event as X;
use x11rb::protocol::xinput::{self, ConnectionExt as _};
use x11rb::protocol::xkb::{self, ConnectionExt as _};
use x11rb::protocol::xproto::{AtomEnum, ConnectionExt as _, GrabMode, GrabStatus, KeyButMask, Window};
use x11rb::rust_connection::RustConnection;

type Res<T> = Result<T, Box<dyn std::error::Error>>;

#[derive(Default)]
struct Wish {
    on: bool,
    combos: bool,
    quit: bool,
    /// was der Thread gerade hergestellt hat
    active: bool,
}

type Shared = Arc<(Mutex<Wish>, Condvar)>;

pub struct Keys(Shared);

impl Keys {
    /// `window`: X11-Nummer des Sitzungsfensters
    pub fn new(window: u64, sink: Sink) -> Self {
        let shared: Shared = Default::default();
        let mine = shared.clone();
        std::thread::spawn(move || {
            while !lock(&mine.0).quit {
                if let Err(e) = Thread::open(window as Window).and_then(|t| t.run(&mine, &sink)) {
                    eprintln!("Tastatur: {e}");
                }
                lock(&mine.0).active = false;
                std::thread::sleep(Duration::from_millis(500));
            }
        });
        Keys(shared)
    }

    pub fn set(&mut self, on: bool, combos: bool) {
        let mut w = lock(&self.0.0);
        if (w.on, w.combos) != (on, combos) {
            (w.on, w.combos) = (on, combos);
            self.0.1.notify_one();
        }
    }

    pub fn active(&self) -> bool {
        lock(&self.0.0).active
    }
}

impl Drop for Keys {
    fn drop(&mut self) {
        let mut w = lock(&self.0.0);
        (w.on, w.quit) = (false, true);
        self.0.1.notify_one();
    }
}

struct Thread {
    x: RustConnection,
    root: Window,
    window: Window,
    active_window: u32,
    rules: Rules,
    /// Tastatur des ganzen Bildschirms gegriffen
    grabbed: bool,
}

impl Thread {
    fn open(window: Window) -> Res<Self> {
        let (x, screen) = x11rb::connect(None)?;
        let root = x.setup().roots[screen].root;
        let active_window = x.intern_atom(false, b"_NET_ACTIVE_WINDOW")?.reply()?.atom;
        // gehaltene Tasten als wiederholtes Drücken melden, nicht als Loslassen und Drücken
        x.xkb_use_extension(1, 0)?.reply()?;
        let repeat = xkb::PerClientFlag::DETECTABLE_AUTO_REPEAT;
        x.xkb_per_client_flags(xkb::ID::USE_CORE_KBD.into(), repeat, repeat, Default::default(), Default::default(), Default::default())?.reply()?;
        x.xinput_xi_query_version(2, 2)?.reply()?;
        let mask = xinput::EventMask { deviceid: xinput::Device::ALL_MASTER.into(), mask: vec![xinput::XIEventMask::KEY_PRESS | xinput::XIEventMask::KEY_RELEASE] };
        x.xinput_xi_select_events(window, &[mask])?.check()?;
        Ok(Thread { x, root, window, active_window, rules: Rules::default(), grabbed: false })
    }

    fn run(mut self, shared: &Shared, sink: &Sink) -> Res<()> {
        let mut active = false;
        loop {
            let (on, combos) = {
                let mut w = lock(&shared.0);
                while !active && !w.on && !w.quit {
                    w = shared.1.wait(w).unwrap_or_else(|e| e.into_inner());
                }
                if w.quit {
                    drop(w);
                    self.leave(sink)?;
                    return Ok(());
                }
                (w.on, w.combos)
            };
            let wanted = on && self.in_front()?;
            if active && (!wanted || self.rules.combos != combos) {
                self.leave(sink)?;
                active = false;
            } else if wanted && !active {
                self.rules.combos = combos;
                active = self.enter(sink)?;
            }
            lock(&shared.0).active = active;
            // auf Tasten warten, längstens bis zur nächsten Prüfung, ob unser Fenster noch vorn ist
            let mut fd = libc::pollfd { fd: self.x.stream().as_fd().as_raw_fd(), events: libc::POLLIN, revents: 0 };
            if self.x.poll_for_event()?.map(|e| self.event(e, active, sink)).is_none() {
                unsafe { libc::poll(&mut fd, 1, 15) };
            }
            while let Some(e) = self.x.poll_for_event()? {
                self.event(e, active, sink);
            }
        }
    }

    fn event(&mut self, e: X, active: bool, sink: &Sink) {
        let (key, down) = match e {
            X::KeyPress(k) => (k.detail as u32, true),
            X::KeyRelease(k) => (k.detail as u32, false),
            X::XinputKeyPress(k) => (k.detail, true),
            X::XinputKeyRelease(k) => (k.detail, false),
            _ => return,
        };
        let Some(code) = scancode(key).filter(|_| active) else { return };
        let v = self.rules.key(code, down);
        if !v.send.is_empty() {
            sink(&v.send);
        }
    }

    fn enter(&mut self, sink: &Sink) -> Res<bool> {
        if self.rules.combos {
            let r = self.x.grab_keyboard(false, self.window, x11rb::CURRENT_TIME, GrabMode::ASYNC, GrabMode::ASYNC)?.reply()?;
            if r.status != GrabStatus::SUCCESS {
                return Ok(false);
            }
            self.grabbed = true;
        }
        let m = self.x.query_pointer(self.root)?.reply()?.mask;
        sink(&[Event::Locks(false, m.contains(KeyButMask::MOD2), m.contains(KeyButMask::LOCK))]);
        Ok(true)
    }

    fn leave(&mut self, sink: &Sink) -> Res<()> {
        let held = self.rules.release();
        if !held.is_empty() {
            sink(&held);
        }
        if std::mem::take(&mut self.grabbed) {
            self.x.ungrab_keyboard(x11rb::CURRENT_TIME)?;
            self.x.flush()?;
        }
        Ok(())
    }

    /// Beides muss stimmen: Unter Wayland behält XWayland den Fokus manchmal noch, wenn schon ein anderes Programm vorn ist.
    fn in_front(&self) -> Res<bool> {
        let focus = self.x.get_input_focus()?;
        let active = self.x.get_property(false, self.root, self.active_window, AtomEnum::WINDOW, 0, 1)?;
        let mut w = focus.reply()?.focus;
        // ohne Fenstermanager gibt es die Angabe nicht
        let named = active.reply()?.value32().and_then(|mut v| v.next());
        if named.is_some_and(|a| a != self.window) {
            return Ok(false);
        }
        for _ in 0..4 {
            if w == self.window {
                return Ok(true);
            }
            if w <= 1 || w == self.root {
                break;
            }
            w = self.x.query_tree(w)?.reply()?.parent;
        }
        Ok(false)
    }
}

/// X11-Tastennummer (Linux-Nummer + 8) → Scancode Satz 1
fn scancode(key: u32) -> Option<Code> {
    let k = key.checked_sub(8)?;
    Some(match k {
        1..=88 if k != 84 && k != 85 => k as Code,
        89 => 0x73,
        92 => 0x79,
        93 => 0x70,
        94 => 0x7B,
        96 => 0xE01C,
        97 => RCTRL,
        98 => 0xE035,
        99 => 0xE037,
        100 => ALTGR,
        102 => 0xE047,
        103 => 0xE048,
        104 => 0xE049,
        105 => 0xE04B,
        106 => 0xE04D,
        107 => 0xE04F,
        108 => 0xE050,
        109 => 0xE051,
        110 => 0xE052,
        111 => DEL,
        113 => 0xE020,
        114 => 0xE02E,
        115 => 0xE030,
        119 => PAUSE,
        124 => 0x7D,
        125 => WIN[0],
        126 => WIN[1],
        127 => 0xE05D,
        163 => 0xE019,
        164 => 0xE022,
        165 => 0xE010,
        166 => 0xE024,
        _ => return None,
    })
}

/// Tastaturbelegung dieses Rechners als Windows-Nummer, damit der Server dieselbe wählt
pub fn layout() -> u32 {
    let from_x = || -> Res<Option<u32>> {
        let (x, screen) = x11rb::connect(None)?;
        let root = x.setup().roots[screen].root;
        let atom = x.intern_atom(false, b"_XKB_RULES_NAMES")?.reply()?.atom;
        let v = x.get_property(false, root, atom, AtomEnum::STRING, 0, 256)?.reply()?.value;
        let parts: Vec<String> = v.split(|b| *b == 0).map(|p| String::from_utf8_lossy(p).into_owned()).collect();
        let first = |i: usize| parts.get(i).and_then(|p| p.split(',').next()).unwrap_or_default().to_string();
        Ok(windows_layout(&first(2), &first(3)))
    };
    from_x().ok().flatten().or_else(|| windows_layout(&locale(), "")).unwrap_or(0x409)
}

fn locale() -> String {
    let set = |k: &str| std::env::var(k).ok().filter(|v| !v.is_empty());
    let l = set("LC_ALL").or_else(|| set("LC_CTYPE")).or_else(|| set("LANG")).unwrap_or_default();
    l.split(['.', '@']).next().and_then(|l| l.split('_').next_back()).unwrap_or_default().to_lowercase()
}

fn windows_layout(name: &str, variant: &str) -> Option<u32> {
    Some(match (name, variant) {
        ("de" | "at", _) => 0x407,
        ("ch", "fr") => 0x100C,
        ("ch", _) => 0x807,
        ("us", "intl" | "altgr-intl") => 0x20409,
        ("us", "dvorak") => 0x10409,
        ("us", _) => 0x409,
        ("gb" | "uk", _) => 0x809,
        ("fr", _) => 0x40C,
        ("be", _) => 0x80C,
        ("nl", _) => 0x413,
        ("es", _) => 0x40A,
        ("latam", _) => 0x80A,
        ("it", _) => 0x410,
        ("pt", _) => 0x816,
        ("br", _) => 0x416,
        ("dk", _) => 0x406,
        ("no", _) => 0x414,
        ("se", _) => 0x41D,
        ("fi", _) => 0x40B,
        ("pl", _) => 0x415,
        ("cz", _) => 0x405,
        ("sk", _) => 0x41B,
        ("hu", _) => 0x40E,
        ("si", _) => 0x424,
        ("hr", _) => 0x41A,
        ("ro", _) => 0x418,
        ("tr", _) => 0x41F,
        ("gr", _) => 0x408,
        ("ru", _) => 0x419,
        ("ua", _) => 0x422,
        ("jp", _) => 0x411,
        ("ca", _) => 0x1009,
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keys_are_mapped() {
        assert_eq!(scancode(24), Some(0x10), "q");
        assert_eq!(scancode(36), Some(0x1C), "Enter");
        assert_eq!(scancode(94), Some(0x56), "< neben Umschalt");
        assert_eq!(scancode(108), Some(ALTGR));
        assert_eq!(scancode(119), Some(DEL));
        assert_eq!(scancode(127), Some(PAUSE));
        assert_eq!(scancode(133), Some(WIN[0]));
        assert_eq!((scancode(3), scancode(255)), (None, None));
    }

    #[test]
    fn layouts() {
        assert_eq!(windows_layout("de", "nodeadkeys"), Some(0x407));
        assert_eq!(windows_layout("ch", "fr"), Some(0x100C));
        assert_eq!(windows_layout("xx", ""), None);
    }
}
