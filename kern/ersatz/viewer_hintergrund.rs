//! Sitzung ohne Fenster (src/kisitzung.rs): Eingaben kommen als Auftrag, nicht von der Tastatur dieses PCs. Hier wird deshalb kein
//! Tastaturhaken eingerichtet, nicht nach gedrückten Umschalttasten gesehen und die Zwischenablage dieses PCs nicht angefasst.
use super::{Kind, Mouse, Viewer, Wake};
use base::message_proto::{key_event, ControlKey, KeyEvent, KeyboardMode};
use std::sync::Arc;

/// Umschalttasten einer Tastenkombination
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Held {
    pub alt: bool,
    pub ctrl: bool,
    pub shift: bool,
    /// Windows- bzw. Befehlstaste
    pub win: bool,
}

/// Taste einer Kombination
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Key<'a> {
    /// Zeichen, das die Taste ohne Umschalttaste schreibt
    Char(char),
    /// Name wie in [`control`]
    Named(&'a str),
}

fn control(name: &str) -> Option<ControlKey> {
    use ControlKey::*;
    Some(match name {
        "enter" => Return,
        "tab" => Tab,
        "esc" => Escape,
        "backspace" => Backspace,
        "delete" => Delete,
        "insert" => Insert,
        "space" => Space,
        "home" => Home,
        "end" => End,
        "pageup" => PageUp,
        "pagedown" => PageDown,
        "up" => UpArrow,
        "down" => DownArrow,
        "left" => LeftArrow,
        "right" => RightArrow,
        "win" => Meta,
        "menu" => Apps,
        "printscreen" => Snapshot,
        "f1" => F1,
        "f2" => F2,
        "f3" => F3,
        "f4" => F4,
        "f5" => F5,
        "f6" => F6,
        "f7" => F7,
        "f8" => F8,
        "f9" => F9,
        "f10" => F10,
        "f11" => F11,
        "f12" => F12,
        _ => return None,
    })
}

fn event(key: Key, held: Held) -> Option<KeyEvent> {
    let mut e = KeyEvent { press: true, mode: KeyboardMode::Legacy.into(), ..Default::default() };
    match key {
        Key::Char(c) => e.set_chr(c as u32),
        Key::Named(name) => e.set_control_key(control(name)?),
    }
    for (on, key) in [(held.alt, ControlKey::Alt), (held.shift, ControlKey::Shift), (held.ctrl, ControlKey::Control), (held.win, ControlKey::Meta)] {
        if on {
            e.modifiers.push(key.into());
        }
    }
    Some(e)
}

impl Viewer {
    /// Wie [`Viewer::connect`], aber ohne Tastaturhaken und – für den ganzen Prozess – ohne Zwischenablage
    pub fn connect_background(kind: Kind, id: &str, always_relay: bool, key: &str, wake: impl Fn() + Send + Sync + 'static) -> Result<Self, String> {
        crate::extras::ablage::off();
        let wake: Wake = Arc::new(wake);
        Self::open(kind, id, always_relay, key, wake, false)
    }

    /// Maus; Koordinaten wie bei [`Viewer::mouse`]. Nur die genannten Umschalttasten zählen.
    pub fn pointer(&self, event: Mouse, x: i32, y: i32, held: Held) {
        let (mask, x, y) = super::mouse_mask(event, x, y);
        crate::client::send_mouse(mask, x, y, held.alt, held.ctrl, held.shift, held.win, &self.session);
    }

    /// Text schreiben, unabhängig von der Tastaturbelegung. Zeilenumbrüche und Tabulatoren besser mit [`Viewer::tap`].
    pub fn write(&self, text: &str) {
        let mut e = KeyEvent::new();
        e.set_seq(text.to_owned());
        self.session.send_key_event(&e);
    }

    /// Taste oder Kombination drücken und loslassen; `false`: Die Taste gibt es nicht
    pub fn tap(&self, key: Key, held: Held) -> bool {
        let e = event(key, held);
        if let Some(e) = &e {
            self.session.send_key_event(e);
        }
        e.is_some()
    }
}

#[cfg(feature = "selbsttest")]
#[doc(hidden)]
pub mod selbsttest {
    use super::*;

    pub fn tasten() {
        let e = event(Key::Char('s'), Held { ctrl: true, shift: true, ..Default::default() }).unwrap();
        assert!(e.press && !e.down && e.union == Some(key_event::Union::Chr('s' as u32)));
        assert_eq!(e.modifiers.iter().map(|m| m.enum_value().unwrap()).collect::<Vec<_>>(), [ControlKey::Shift, ControlKey::Control]);
        assert!(event(Key::Named("f12"), Held::default()).is_some() && event(Key::Named("quatsch"), Held::default()).is_none());
    }

    /// Danach gibt es in diesem Prozess keine Zwischenablage mehr – deshalb ein eigener Testlauf (kern/tests/hintergrund.rs)
    pub fn ohne_zwischenablage() {
        crate::extras::ablage::off();
        assert!(crate::clipboard::ClipboardContext::new().is_err());
        let (tx, _rx) = std::sync::mpsc::channel();
        assert!(crate::clipboard::clipboard_listener::subscribe("test".into(), tx).is_err());
        let s = crate::ui_session_interface::Session::<super::super::Screen>::default();
        assert!(s.get_toggle_option("disable-clipboard".into()) && !s.is_text_clipboard_required());
    }
}
