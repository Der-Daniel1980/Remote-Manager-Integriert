//! Tastatur der Sitzung. Tasten gehen als Scancodes an den Server, der sie mit seiner eigenen Belegung deutet. Weil Fenster
//! Alt+Tab, Alt+F4 oder die Windows-Taste sonst nie zu sehen bekämen, hört ein eigener Haken mit (Windows: WH_KEYBOARD_LL, X11:
//! XGrabKeyboard) – aber nur, solange die Oberfläche es verlangt **und** unser Fenster wirklich vorn ist. Das prüft der Haken
//! bei jeder Taste selbst; sonst gingen in anderen Fenstern getippte Kennwörter an den Server.

use std::collections::BTreeSet;
use std::sync::{Arc, Mutex, MutexGuard};

#[cfg(windows)]
mod windows;
#[cfg(windows)]
use windows as system;
#[cfg(target_os = "linux")]
mod x11;
#[cfg(target_os = "linux")]
use x11 as system;

pub use system::{Keys, layout};

/// Scancode (Satz 1), das obere Byte ist 0xE0 bei erweiterten Tasten
pub type Code = u16;

pub const TAB: Code = 0x0F;
pub const ESC: Code = 0x01;
pub const CTRL: Code = 0x1D;
pub const RCTRL: Code = 0xE01D;
pub const SHIFT: Code = 0x2A;
pub const RSHIFT: Code = 0x36;
pub const ALT: Code = 0x38;
pub const ALTGR: Code = 0xE038;
pub const DEL: Code = 0xE053;
/// Pause ist die einzige Taste mit eigener Kennung (E1 1D 45)
pub const PAUSE: Code = 0xE145;
const WIN: [Code; 2] = [0xE05B, 0xE05C];
/// Feststelltaste, Num, Rollen
const LOCKS: [Code; 3] = [0x3A, 0x45, 0x46];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Event {
    Down(Code),
    Up(Code),
    /// Zeichen ohne Taste (Bildschirmtastatur, Emoji-Auswahl)
    Unicode(u16, bool),
    /// Leuchten beim Übernehmen der Tastatur: (Rollen, Num, Feststell)
    Locks(bool, bool, bool),
    /// Strg+Alt+Pause: Vollbild umschalten, wie bei mstsc
    Fullscreen,
}

pub type Sink = Arc<dyn Fn(&[Event]) + Send + Sync>;

#[derive(Debug, PartialEq, Eq, Default)]
pub struct Verdict {
    pub send: Vec<Event>,
    /// Taste diesem Rechner vorenthalten
    pub swallow: bool,
}

/// Entscheidet je Taste; auf beiden Systemen dieselben Regeln
#[derive(Default)]
pub struct Rules {
    held: BTreeSet<Code>,
    /// Alt+Tab, Windows-Taste usw. gehören dem Server
    pub combos: bool,
}

impl Rules {
    fn has(&self, codes: &[Code]) -> bool {
        codes.iter().any(|c| self.held.contains(c))
    }

    pub fn key(&mut self, code: Code, down: bool) -> Verdict {
        if !down {
            // eine Taste, die schon vor dem Übernehmen gedrückt war, gehört diesem Rechner
            let ours = self.held.remove(&code);
            return Verdict { send: if ours { vec![Event::Up(code)] } else { vec![] }, swallow: ours && self.swallows(code) };
        }
        let (alt, ctrl) = (self.has(&[ALT]), self.has(&[CTRL, RCTRL]));
        if code == PAUSE && alt && ctrl {
            return Verdict { send: vec![Event::Fullscreen], swallow: true };
        }
        let local = WIN.contains(&code) || (code == TAB && alt) || (code == ESC && (alt || ctrl));
        if local && !self.combos {
            return Verdict::default();
        }
        self.held.insert(code);
        Verdict { send: vec![Event::Down(code)], swallow: self.swallows(code) }
    }

    /// Leuchttasten wirken immer auch hier, damit beide Seiten gleich stehen. Umschalttasten muss dieser Rechner sehen, wenn er
    /// Alt+Tab selbst behandeln soll.
    fn swallows(&self, code: Code) -> bool {
        !LOCKS.contains(&code) && (self.combos || ![CTRL, RCTRL, SHIFT, RSHIFT, ALT, ALTGR].contains(&code))
    }

    /// Beim Abgeben der Tastatur: alles loslassen, was beim Server noch gedrückt ist
    pub fn release(&mut self) -> Vec<Event> {
        std::mem::take(&mut self.held).into_iter().map(Event::Up).collect()
    }
}

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

#[cfg(test)]
mod tests {
    use super::*;
    use Event::*;

    fn v(send: &[Event], swallow: bool) -> Verdict {
        Verdict { send: send.to_vec(), swallow }
    }

    #[test]
    fn everything_to_the_server() {
        let mut r = Rules { combos: true, ..Default::default() };
        assert_eq!(r.key(ALT, true), v(&[Down(ALT)], true));
        assert_eq!(r.key(TAB, true), v(&[Down(TAB)], true));
        assert_eq!(r.key(TAB, true), v(&[Down(TAB)], true), "Wiederholung");
        assert_eq!(r.key(TAB, false), v(&[Up(TAB)], true));
        assert_eq!(r.key(WIN[0], true), v(&[Down(WIN[0])], true));
        assert_eq!(r.key(0x3A, true), v(&[Down(0x3A)], false), "Feststelltaste auf beiden Seiten");
        assert_eq!(r.release(), [Up(ALT), Up(0x3A), Up(WIN[0])].into_iter().collect::<Vec<_>>());
        assert!(r.release().is_empty());
    }

    #[test]
    fn combinations_stay_here() {
        let mut r = Rules::default();
        assert_eq!(r.key(ALT, true), v(&[Down(ALT)], false));
        assert_eq!(r.key(TAB, true), v(&[], false));
        assert_eq!(r.key(TAB, false), v(&[], false));
        assert_eq!(r.key(0x3E, true), v(&[Down(0x3E)], true), "Alt+F4 schließt das Fenster auf dem Server, nicht unseres");
        r.key(ALT, false);
        assert_eq!(r.key(TAB, true), v(&[Down(TAB)], true));
        assert_eq!(r.key(WIN[1], true), v(&[], false));
        r.key(CTRL, true);
        assert_eq!(r.key(ESC, true), v(&[], false));
    }

    #[test]
    fn keys_from_before_stay_here() {
        let mut r = Rules { combos: true, ..Default::default() };
        assert_eq!(r.key(0x1C, false), v(&[], false), "Enter vom Anmeldefenster");
    }

    #[test]
    fn fullscreen_key() {
        let mut r = Rules { combos: true, ..Default::default() };
        assert_eq!(r.key(PAUSE, true), v(&[Down(PAUSE)], true));
        r.key(RCTRL, true);
        r.key(ALT, true);
        assert_eq!(r.key(PAUSE, true), v(&[Fullscreen], true));
    }
}
