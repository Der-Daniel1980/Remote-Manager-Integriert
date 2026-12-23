//! Was Claude in einer Sitzung tun kann. Das Hauptprogramm und der Sitzungsprozess lesen den Aufruf mit demselben Code: Das eine prüft
//! die Rechte und schreibt das Protokoll, der andere führt aus.

use super::tasten::{self, Combo, Held};
use super::{Art, Recht};
use serde_json::Value;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Button {
    Left,
    Right,
    Middle,
}

type At = (i32, i32);

#[derive(Clone, Debug, PartialEq)]
pub enum Aktion {
    Screenshot { region: Option<[i32; 4]>, display: Option<usize> },
    Click { at: At, button: Button, count: u8, held: Held },
    Move { at: At },
    Drag { from: At, to: At, button: Button },
    /// Rasten, positiv = nach unten bzw. rechts
    Scroll { at: At, x: i32, y: i32 },
    /// Nur RDP: `Some(true)` nur Tastendrücke, `Some(false)` nur Zeichen ohne Taste, `None` Tasten und für den Rest Zeichen
    Type { text: String, strokes: Option<bool> },
    Keys { keys: Vec<Combo> },
    Wait { seconds: f32 },
    /// Leerer Befehl: nur weiterlesen
    Run { command: String, seconds: f32 },
    List { path: String },
    Download { path: String },
    Upload { name: String, to: String, overwrite: bool },
    /// Laufende Übertragungen
    Transfers,
}

/// Mehr auf einmal ist fast immer ein Versehen
const MAX_TEXT: usize = 10_000;
/// Einzelne Tastendrücke und Zeilen brauchen Zeit; so viele sind sicher vor Ablauf von [`Aktion::patience`] geschickt
pub const MAX_STROKES: usize = 2000;
const MAX_LINES: usize = 500;

fn number(v: &Value, key: &str) -> Result<f64, String> {
    v[key].as_f64().filter(|n| n.is_finite()).ok_or_else(|| format!("Missing or invalid number: {key}"))
}

fn whole(v: &Value, key: &str) -> Result<i32, String> {
    let n = number(v, key)?.round();
    if (0.0..=100_000.0).contains(&n) { Ok(n as i32) } else { Err(format!("{key} is outside the screen")) }
}

fn text(v: &Value, key: &str, max: usize) -> Result<String, String> {
    let t = v[key].as_str().ok_or_else(|| format!("Missing text: {key}"))?;
    if t.chars().count() > max { Err(format!("{key} is too long (at most {max} characters)")) } else { Ok(t.to_string()) }
}

fn button(v: &Value) -> Result<Button, String> {
    match v["button"].as_str() {
        None | Some("left") => Ok(Button::Left),
        Some("right") => Ok(Button::Right),
        Some("middle") => Ok(Button::Middle),
        Some(b) => Err(format!("Unknown button: {b:?}")),
    }
}

impl Aktion {
    /// `None`: Dieses Werkzeug gehört zu keiner Sitzung
    pub fn parse(tool: &str, v: &Value) -> Option<Result<Aktion, String>> {
        let at = || Ok::<At, String>((whole(v, "x")?, whole(v, "y")?));
        let seconds = |preset: f32, max: f32| match &v["seconds"] {
            Value::Null => Ok(preset),
            _ => number(v, "seconds").map(|n| (n as f32).clamp(0.0, max)),
        };
        let make = || -> Result<Aktion, String> {
            Ok(match tool {
                "screenshot" => {
                    let region = match &v["region"] {
                        Value::Null => None,
                        Value::Array(a) if a.len() == 4 => {
                            let mut r = [0; 4];
                            for (to, n) in r.iter_mut().zip(a) {
                                *to = n.as_f64().filter(|n| (0.0..=100_000.0).contains(n)).ok_or("region must be [x, y, width, height]")? as i32;
                            }
                            if r[2] < 1 || r[3] < 1 {
                                return Err("region needs a width and a height".into());
                            }
                            Some(r)
                        }
                        _ => return Err("region must be [x, y, width, height]".into()),
                    };
                    let display = match &v["display"] {
                        Value::Null => None,
                        d => Some(d.as_u64().filter(|n| (1..=64).contains(n)).ok_or("display must be a number starting at 1")? as usize - 1),
                    };
                    Aktion::Screenshot { region, display }
                }
                "click" => {
                    let count = match &v["count"] {
                        Value::Null => 1,
                        c => c.as_u64().filter(|n| (1..=3).contains(n)).ok_or("count must be 1, 2 or 3")? as u8,
                    };
                    Aktion::Click { at: at()?, button: button(v)?, count, held: tasten::held(v["modifiers"].as_str().unwrap_or_default())? }
                }
                "move_mouse" => Aktion::Move { at: at()? },
                "drag" => Aktion::Drag { from: (whole(v, "from_x")?, whole(v, "from_y")?), to: (whole(v, "to_x")?, whole(v, "to_y")?), button: button(v)? },
                "scroll" => {
                    let steps = |key: &str| if v[key].is_null() { Ok(0) } else { number(v, key).map(|n| n.round().clamp(-50.0, 50.0) as i32) };
                    let (x, y) = (steps("right")?, steps("down")?);
                    if (x, y) == (0, 0) {
                        return Err("Give down (positive = down, negative = up) or right.".into());
                    }
                    Aktion::Scroll { at: at()?, x, y }
                }
                "type_text" => {
                    let (text, strokes) = (text(v, "text", MAX_TEXT)?, v["as_key_presses"].as_bool());
                    // Was länger dauert als `patience`, liefe weiter, obwohl Claude schon einen Fehler gemeldet bekam
                    if strokes == Some(true) && text.chars().count() > MAX_STROKES || text.matches(['\n', '\t']).count() > MAX_LINES {
                        return Err(format!("Too long for one call. Send at most {MAX_LINES} line breaks and tabs, and at most {MAX_STROKES} characters with as_key_presses, then go on with the next part."));
                    }
                    Aktion::Type { text, strokes }
                }
                "press_keys" => Aktion::Keys { keys: tasten::parse(&text(v, "keys", 1000)?)? },
                "wait" => Aktion::Wait { seconds: seconds(1.0, 30.0)? },
                "run_command" => {
                    let command = text(v, "command", MAX_TEXT)?;
                    if command.trim_end().contains(['\n', '\r']) {
                        return Err("One line per call, please. Join commands with ; or && if they belong together.".into());
                    }
                    // Die Shell führte sie als Tasten aus: Was dann läuft, wäre ein anderer Befehl als der im Protokoll
                    if command.trim_end().contains(char::is_control) {
                        return Err("The command contains control characters or tabs. Send plain text only; for keys like ctrl+c or tab use press_keys.".into());
                    }
                    Aktion::Run { command: command.trim_end().into(), seconds: seconds(20.0, 45.0)? }
                }
                "list_files" => Aktion::List { path: if v["path"].is_null() { String::new() } else { text(v, "path", 4000)? } },
                "download_file" => Aktion::Download { path: text(v, "path", 4000)? },
                "upload_file" => Aktion::Upload { name: text(v, "name", 1000)?, to: text(v, "to", 4000)?, overwrite: v["overwrite"] == true },
                _ => Aktion::Transfers,
            })
        };
        const TOOLS: [&str; 13] =
            ["screenshot", "click", "move_mouse", "drag", "scroll", "type_text", "press_keys", "wait", "run_command", "list_files", "download_file", "upload_file", "transfers"];
        TOOLS.contains(&tool).then(make)
    }

    /// Zu welcher Art Sitzung gehört das?
    pub fn fits(&self, art: Art) -> bool {
        use Aktion::*;
        match self {
            Keys { .. } => art != Art::Files,
            Run { .. } => art == Art::Terminal,
            List { .. } | Download { .. } | Upload { .. } | Transfers => art == Art::Files,
            _ => art == Art::Screen,
        }
    }

    /// Reicht dafür „Nur ansehen“?
    pub fn needs(&self) -> Recht {
        use Aktion::*;
        match self {
            Screenshot { .. } | Wait { .. } | List { .. } | Download { .. } | Transfers => Recht::View,
            Click { .. } | Move { .. } | Drag { .. } | Scroll { .. } | Type { .. } | Keys { .. } | Run { .. } | Upload { .. } => Recht::Control,
        }
    }

    /// Für Anzeige und Protokoll. Getipptes kann ein Kennwort sein: davon nur die Länge. Von Befehlen nur den Namen, und nur, wenn er bekannt
    /// ist: Dahinter stehen oft Zugangsdaten, und auf eine Kennwortfrage ist der „Befehl“ selbst das Kennwort.
    pub fn describe(&self) -> String {
        use Aktion::*;
        let name = |b: &Button| match b {
            Button::Left => "",
            Button::Right => " (rechts)",
            Button::Middle => " (Mitte)",
        };
        let short = |t: &str| super::plain(t, 120);
        match self {
            Screenshot { .. } => "Bildschirmfoto".into(),
            Click { at, button, count, .. } => format!("{}{} bei {},{}", ["Klick", "Doppelklick", "Dreifachklick"][(*count as usize).clamp(1, 3) - 1], name(button), at.0, at.1),
            Move { at } => format!("Maus nach {},{}", at.0, at.1),
            Drag { from, to, button } => format!("Ziehen{} von {},{} nach {},{}", name(button), from.0, from.1, to.0, to.1),
            Scroll { at, .. } => format!("Rollen bei {},{}", at.0, at.1),
            Type { text, .. } => format!("Text getippt ({} Zeichen)", text.chars().count()),
            // Einzelne Zeichen könnten zusammen ein Kennwort ergeben
            Keys { keys } => match keys[..] {
                [Combo { key: tasten::Key::Named(n), held }] => format!("Taste {}{n}", prefix(held)),
                [Combo { key: tasten::Key::Char(c), held }] if held.ctrl || held.alt || held.win => format!("Taste {}{c}", prefix(held)),
                _ => format!("Tasten gedrückt ({})", keys.len()),
            },
            Wait { .. } => "Warten".into(),
            Run { command, .. } if command.is_empty() => "Ausgabe gelesen".into(),
            Run { command, .. } => format!("Befehl {} ({} Zeichen)", known_command(command).unwrap_or("…"), command.chars().count()),
            List { path } => format!("Ordner gelesen: {}", if path.is_empty() { "Benutzerordner".into() } else { short(path) }),
            Download { path } => format!("Vom Gerät geholt: {}", short(path)),
            Upload { name, to, overwrite } => format!("Zum Gerät geschickt: {} → {}{}", short(name), short(to), if *overwrite { " (ersetzen erlaubt)" } else { "" }),
            Transfers => "Übertragungen angesehen".into(),
        }
    }

    /// So lange darf der Sitzungsprozess höchstens brauchen
    pub fn patience(&self) -> std::time::Duration {
        std::time::Duration::from_secs_f32(match self {
            Aktion::Wait { seconds } | Aktion::Run { seconds, .. } => seconds + 25.0,
            _ => 75.0,
        })
    }
}

fn known_command(line: &str) -> Option<&str> {
    const NAMES: &str = " apt arp bash cat cd chkdsk chmod chown cls clear cmd copy cp curl date defrag del df dir diskpart dism dnf docker du echo exit \
        find findstr free git gpresult gpupdate grep head hostname icacls id ifconfig ip ipconfig journalctl kill less ll ls lsblk mkdir more mount move mv nano net netsh \
        netstat nltest nslookup ping pnputil powershell ps pwd pwsh qm query quser reg ren restart-computer rm rmdir robocopy route sc schtasks sed sfc shutdown sort ss ssh \
        sudo systemctl systeminfo tail tar taskkill tasklist time top tracert traceroute type uname uptime vim wevtutil whoami winget wmic xcopy yum zypper ";
    const VERBS: &str = " add clear copy disable enable export find format get import install invoke measure move new out read register remove rename reset restart resume select set sort \
        start stop suspend test uninstall unregister update wait where write ";
    let word = line.split_whitespace().next()?;
    let lower = word.to_ascii_lowercase();
    let has = |list: &str, w: &str| list.split_whitespace().any(|n| n == w);
    // PowerShell: Get-Service
    let cmdlet = || lower.split_once('-').is_some_and(|(v, n)| has(VERBS, v) && line.trim() != word && n.len() > 2 && n.chars().all(|c| c.is_ascii_alphabetic()));
    (has(NAMES, lower.trim_end_matches(".exe")) || cmdlet()).then_some(word)
}

fn prefix(h: Held) -> String {
    [(h.ctrl, "Strg+"), (h.alt, "Alt+"), (h.shift, "Umschalt+"), (h.win, "Win+")].iter().filter(|(on, _)| *on).map(|(_, t)| *t).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn a(tool: &str, v: Value) -> Result<Aktion, String> {
        Aktion::parse(tool, &v).expect("Werkzeug")
    }

    #[test]
    fn calls_are_checked() {
        assert_eq!(a("click", json!({"x": 5.4, "y": 6})).unwrap(), Aktion::Click { at: (5, 6), button: Button::Left, count: 1, held: Held::default() });
        assert!(a("click", json!({"x": 5})).is_err() && a("click", json!({"x": -5, "y": 1})).is_err() && a("click", json!({"x": 5, "y": 1, "count": 9})).is_err());
        assert!(a("click", json!({"x": "5", "y": 1})).is_err() && a("click", json!({"x": 5, "y": 1, "button": "x"})).is_err());
        assert_eq!(a("screenshot", json!({})).unwrap(), Aktion::Screenshot { region: None, display: None });
        assert!(a("screenshot", json!({"region": [1, 2, 3]})).is_err() && a("screenshot", json!({"region": [1, 2, 0, 5]})).is_err() && a("screenshot", json!({"display": 0})).is_err());
        assert_eq!(a("wait", json!({"seconds": 999})).unwrap(), Aktion::Wait { seconds: 30.0 });
        assert!(a("scroll", json!({"x": 1, "y": 1})).is_err());
        assert!(a("run_command", json!({"command": "a\nb"})).is_err() && a("run_command", json!({"command": "a\n"})).is_ok());
        for c in ["\u{15}", "\u{f}", "\u{3}", "\u{1b}[A", "\t", "\u{7f}", "\u{9b}"] {
            assert!(a("run_command", json!({"command": format!("ls {c}shutdown")})).unwrap_err().contains("press_keys"), "{c:?}");
        }
        assert!(a("run_command", json!({"command": "echo Grüße „ä“ | sort"})).is_ok());
        assert!(a("type_text", json!({"text": "x".repeat(10_001)})).is_err());
        assert!(a("type_text", json!({"text": "x".repeat(3000)})).is_ok() && a("type_text", json!({"text": "x".repeat(3000), "as_key_presses": true})).is_err());
        assert!(a("type_text", json!({"text": "a\n".repeat(501)})).is_err());
        for (v, strokes) in [(json!({"text": "a"}), None), (json!({"text": "a", "as_key_presses": true}), Some(true)), (json!({"text": "a", "as_key_presses": false}), Some(false))] {
            assert_eq!(a("type_text", v).unwrap(), Aktion::Type { text: "a".into(), strokes });
        }
        assert!(Aktion::parse("open_session", &json!({})).is_none() && Aktion::parse("allow", &json!({})).is_none());
    }

    #[test]
    fn looking_is_not_touching() {
        for tool in ["screenshot", "wait"] {
            assert_eq!(a(tool, json!({})).unwrap().needs(), Recht::View);
        }
        let at = json!({"x": 1, "y": 1, "down": 1, "from_x": 1, "from_y": 1, "to_x": 1, "to_y": 1, "text": "a", "keys": "a", "command": "", "name": "a", "to": "b"});
        for tool in ["click", "move_mouse", "drag", "scroll", "type_text", "press_keys", "run_command", "upload_file"] {
            assert_eq!(a(tool, at.clone()).unwrap().needs(), Recht::Control, "{tool}");
        }
        assert!(a("run_command", at.clone()).unwrap().fits(Art::Terminal) && !a("run_command", at.clone()).unwrap().fits(Art::Screen));
        assert!(!a("click", at.clone()).unwrap().fits(Art::Files) && !a("press_keys", at).unwrap().fits(Art::Files));
    }

    /// Was im Protokoll steht, darf kein Kennwort verraten
    #[test]
    fn no_secrets_in_the_log() {
        let secret = "Geheim-1";
        for (tool, v) in [
            ("type_text", json!({"text": secret})),
            ("run_command", json!({"command": format!("net use x: {secret}")})),
            ("run_command", json!({"command": format!("PW={secret} ./a")})),
            ("run_command", json!({"command": secret})),
            ("run_command", json!({"command": "set-geheim"})),
            ("run_command", json!({"command": "geheim mit Leerzeichen"})),
            ("press_keys", json!({"keys": "g e h e i m"})),
            ("press_keys", json!({"keys": "g"})),
        ] {
            let d = a(tool, v).unwrap().describe();
            assert!(!d.contains("eheim") && !d.ends_with(" g"), "{d}");
        }
        assert_eq!(a("press_keys", json!({"keys": "ctrl+s"})).unwrap().describe(), "Taste Strg+s");
        assert_eq!(a("run_command", json!({"command": "ipconfig /all"})).unwrap().describe(), "Befehl ipconfig (13 Zeichen)");
        assert_eq!(a("run_command", json!({"command": "Get-Service spooler"})).unwrap().describe(), "Befehl Get-Service (19 Zeichen)");
    }
}
