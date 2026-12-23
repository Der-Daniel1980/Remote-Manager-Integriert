//! Tastenkombinationen in Worten: `ctrl+s`, `alt+f4`, mehrere durch Leerzeichen getrennt (`ctrl+a delete`).

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Held {
    pub ctrl: bool,
    pub alt: bool,
    pub shift: bool,
    pub win: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Key {
    /// Zeichen, klein geschrieben
    Char(char),
    /// eine aus [`NAMES`]
    Named(&'static str),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Combo {
    pub held: Held,
    pub key: Key,
}

pub const NAMES: [&str; 30] = [
    "enter", "tab", "esc", "backspace", "delete", "insert", "space", "home", "end", "pageup", "pagedown", "up", "down", "left", "right", "win", "menu", "printscreen", "f1", "f2",
    "f3", "f4", "f5", "f6", "f7", "f8", "f9", "f10", "f11", "f12",
];

const MOST: usize = 50;

fn named(text: &str) -> Option<&'static str> {
    let text = match text {
        "return" | "eingabe" => "enter",
        "escape" => "esc",
        "del" | "entf" => "delete",
        "ins" => "insert",
        "back" => "backspace",
        "pgup" | "page_up" => "pageup",
        "pgdn" | "pgdown" | "page_down" => "pagedown",
        "arrowup" => "up",
        "arrowdown" => "down",
        "arrowleft" => "left",
        "arrowright" => "right",
        "windows" | "super" | "meta" | "cmd" => "win",
        "apps" | "contextmenu" => "menu",
        "print" => "printscreen",
        t => t,
    };
    NAMES.into_iter().find(|n| *n == text)
}

/// Nur Umschalttasten, für Klicks: `ctrl` oder `ctrl+shift`
pub fn held(text: &str) -> Result<Held, String> {
    let mut held = Held::default();
    for part in text.to_lowercase().split('+').map(str::trim).filter(|p| !p.is_empty()) {
        if !hold(&mut held, part) {
            return Err(format!("Unknown modifier key: {part:?}. Use ctrl, alt, shift or win."));
        }
    }
    Ok(held)
}

fn hold(held: &mut Held, name: &str) -> bool {
    match name {
        "ctrl" | "control" | "strg" => held.ctrl = true,
        "alt" | "option" => held.alt = true,
        "shift" => held.shift = true,
        _ if named(name) == Some("win") => held.win = true,
        _ => return false,
    }
    true
}

fn combo(text: &str) -> Result<Combo, String> {
    let lower = text.to_lowercase();
    // „ctrl++“: Das letzte Plus ist die Taste
    let (front, last) = match lower.strip_suffix('+') {
        Some(front) => (front.strip_suffix('+').unwrap_or(front), "+"),
        None => lower.rsplit_once('+').unwrap_or(("", &lower)),
    };
    let mut chars = last.chars();
    let key = match (named(last), chars.next(), chars.next()) {
        (Some(name), ..) => Key::Named(name),
        (_, Some(c), None) if !c.is_control() => Key::Char(c),
        _ => return Err(format!("Unknown key: {last:?}. Use a single character or one of: {}. Combine with ctrl, alt, shift, win, for example ctrl+shift+s.", NAMES.join(", "))),
    };
    Ok(Combo { held: held(front)?, key })
}

pub fn parse(text: &str) -> Result<Vec<Combo>, String> {
    let all: Vec<Combo> = text.split_whitespace().map(combo).collect::<Result<_, _>>()?;
    match all.len() {
        0 => Err("No keys given.".into()),
        1..=MOST => Ok(all),
        _ => Err(format!("Too many keys in one call (at most {MOST}).")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn combinations() {
        let ctrl = Held { ctrl: true, ..Default::default() };
        assert_eq!(parse("Ctrl+A delete").unwrap(), [Combo { held: ctrl, key: Key::Char('a') }, Combo { held: Held::default(), key: Key::Named("delete") }]);
        assert_eq!(parse("ctrl++").unwrap(), [Combo { held: ctrl, key: Key::Char('+') }]);
        assert_eq!(parse("+").unwrap(), [Combo { held: Held::default(), key: Key::Char('+') }]);
        assert_eq!(parse("win+r").unwrap()[0], Combo { held: Held { win: true, ..Default::default() }, key: Key::Char('r') });
        assert_eq!(parse("win").unwrap()[0].key, Key::Named("win"));
        assert_eq!(parse("ctrl+alt+Del").unwrap()[0], Combo { held: Held { ctrl: true, alt: true, ..Default::default() }, key: Key::Named("delete") });
        for bad in ["", "  ", "ctrl+foo", "hyper+a", "abc", &"a ".repeat(51)] {
            assert!(parse(bad).is_err(), "{bad:?}");
        }
        assert_eq!(held("").unwrap(), Held::default());
        assert!(held("a").is_err());
    }
}
