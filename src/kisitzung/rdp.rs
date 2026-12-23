//! RDP-Seite der Sitzung ohne Fenster (Modul `rdp`)

use super::*;
use rm_rdp::keys as rk;

/// Größe des Bildschirms: passt unverkleinert in ein Bild für Claude
const SIZE: rm_rdp::Size = rm_rdp::Size { width: 1280, height: 800, scale: 100 };

const NO_NLA: &str = "Diese Verbindung meldet sich ohne Netzwerkanmeldung (NLA) an. Dann stünde Claude vor dem Anmeldebildschirm des Servers und bräuchte das Kennwort. Das geht im Hintergrund nicht.";

pub struct Rdp {
    session: rm_rdp::Session,
    picture: Picture,
}

pub fn open(p: &rmcore::rdpsession::Params) -> Done<Box<dyn Side>> {
    let login = rm_rdp::Login { user: p.user.clone(), password: p.password.clone(), ..Default::default() };
    let lines = rdp_background(&p.rdp, SIZE.width, SIZE.height);
    if lines.lines().any(|l| l.trim() == "enablecredsspsupport:i:0") {
        return Err(NO_NLA.into());
    }
    let session = rm_rdp::Session::new(&lines, login, &rmcore::rdpsession::certificates(), || {})?;
    let mut r = Rdp { session, picture: Picture::default() };
    r.connect();
    Ok(Box::new(r))
}

impl Rdp {
    fn connect(&mut self) {
        if self.session.phase() == rm_rdp::Phase::Ready {
            self.session.connect(SIZE);
        }
    }

    fn put(&mut self, p: &rm_rdp::Patch) {
        let to = &mut self.picture;
        if to.size != p.full {
            to.size = p.full;
            to.rgba = vec![0; p.full.0 * p.full.1 * 4];
        }
        for (row, line) in p.pixels.chunks_exact(p.area.w).enumerate() {
            let at = ((p.area.y + row) * to.size.0 + p.area.x) * 4;
            for (to, from) in to.rgba[at..at + p.area.w * 4].chunks_exact_mut(4).zip(line) {
                to.copy_from_slice(&from.to_le_bytes());
            }
        }
        to.changed = Some(Instant::now());
    }
}

impl Side for Rdp {
    fn close(&mut self) {
        self.session.close();
    }

    fn picture(&self) -> &Picture {
        &self.picture
    }

    fn tick(&mut self) {
        self.session.tick(SIZE);
        for p in self.session.take_patches() {
            self.put(&p);
        }
        let _ = self.session.take_notes();
    }

    fn state(&mut self) -> Stand {
        use rm_rdp::Phase as P;
        match self.session.phase() {
            P::Login { error } if self.session.gateway_login().is_some() => {
                Stand::Ended(format!("{}Das RD-Gateway verlangt eine eigene Anmeldung. Das geht im Hintergrund nicht.", error.map(|e| format!("{e}\n")).unwrap_or_default()))
            }
            P::Login { error } => Stand::Login { user: self.session.login().user.clone(), error: error.unwrap_or_default() },
            P::Ready | P::Connecting | P::Reconnecting(..) => Stand::Connecting,
            P::Certificate { host, fingerprint, changed, reason } => Stand::Certificate { host, fingerprint, changed, reason },
            P::NoNla => Stand::Ended(NO_NLA.into()),
            P::Running => Stand::Running,
            P::Failed(t) => Stand::Ended(t),
            P::Closed => Stand::Ended("Die Sitzung wurde beendet.".into()),
        }
    }

    fn answer(&mut self, a: Antwort) {
        match a {
            Antwort::Login { user, password } => self.session.set_login(rm_rdp::Login { user, password, ..Default::default() }),
            Antwort::Trust { remember } => {
                let _ = self.session.trust(remember);
            }
            _ => return,
        }
        self.connect();
    }

    fn mouse(&self, act: Act, at: (i32, i32), _: Held) {
        use rm_rdp::{Button as B, Mouse as M};
        let b = |b| match b {
            Button::Left => B::Left,
            Button::Right => B::Right,
            Button::Middle => B::Middle,
        };
        let m = match act {
            Act::Move => M::Move,
            Act::Down(x) => M::Down(b(x)),
            Act::Up(x) => M::Up(b(x)),
            Act::Wheel(x, y) => M::Wheel { x: x * 120, y: -y * 120 },
        };
        self.session.mouse(m, at.0, at.1);
    }

    fn hold(&self, held: Held, down: bool) {
        self.session.hold(&held_codes(held), down);
    }

    fn write(&self, text: &str) {
        self.session.write(text);
    }

    fn strokes(&self, text: &str) -> Option<Vec<Option<Strokes>>> {
        let layout = rk::layout();
        self.session.caps_off();
        Some(text.chars().map(|c| stroke(c, layout)).collect())
    }

    fn known(&self, c: &Combo) -> Done<Vec<Code>> {
        let plain = c.held == Held::default();
        match scancode(c.key, rk::layout()) {
            Some(code) => Ok(held_codes(c.held).into_iter().chain([code]).collect()),
            // Ein einzelnes Zeichen wie $ geht mit Umschalt oder AltGr, zur Not ganz ohne Taste
            None if plain => Ok(match c.key {
                Key::Char(ch) => stroke(ch, rk::layout()).and_then(|s| <[_; 1]>::try_from(s).ok()).map(|[one]| one).unwrap_or_default(),
                Key::Named(_) => vec![],
            }),
            None => Err(format!("This combination is not available over RDP: {:?}", c.key)),
        }
    }

    fn tap(&self, c: &Combo, codes: &[Code]) {
        match c.key {
            Key::Char(ch) if codes.is_empty() => self.session.write(&ch.to_string()),
            _ => self.press(codes),
        }
    }

    fn press(&self, codes: &[Code]) {
        self.session.press(codes);
    }
}

fn held_codes(h: Held) -> Vec<Code> {
    [(h.ctrl, rk::CTRL), (h.alt, rk::ALT), (h.shift, rk::SHIFT), (h.win, 0xE05B)].iter().filter(|(on, _)| *on).map(|(_, c)| *c).collect()
}

/// Lage der Taste auf der Tastatur. Der Server deutet sie mit der Belegung, die wir ihm bei der Anmeldung genannt haben.
fn scancode(key: Key, layout: u32) -> Option<Code> {
    let c = match key {
        Key::Named(n) => {
            return Some(match n {
                "enter" => 0x1C,
                "tab" => rk::TAB,
                "esc" => rk::ESC,
                "backspace" => 0x0E,
                "space" => 0x39,
                "delete" => rk::DEL,
                "insert" => 0xE052,
                "home" => 0xE047,
                "end" => 0xE04F,
                "pageup" => 0xE049,
                "pagedown" => 0xE051,
                "up" => 0xE048,
                "down" => 0xE050,
                "left" => 0xE04B,
                "right" => 0xE04D,
                "win" => 0xE05B,
                "menu" => 0xE05D,
                "printscreen" => 0xE037,
                "f11" => 0x57,
                "f12" => 0x58,
                f => 0x3A + f.strip_prefix('f')?.parse::<Code>().ok()?,
            });
        }
        Key::Char(c) => c,
    };
    // Ziffernblock: auf jeder Belegung dieselben Zeichen
    if let Some(code) = [('+', 0x4E), ('-', 0x4A), ('*', 0x37), ('/', 0xE035)].iter().find(|(p, _)| *p == c) {
        return Some(code.1);
    }
    if let Some(n) = "1234567890".find(c) {
        return Some(0x02 + n as Code);
    }
    const QWERTY: &str = "qwertyuiop\0\0\0\0asdfghjkl\0\0\0\0\0zxcvbnm";
    const QWERTZ: &str = "qwertzuiop\0\0\0\0asdfghjkl\0\0\0\0\0yxcvbnm";
    const AZERTY: &str = "azertyuiop\0\0\0\0qsdfghjklm\0\0\0\0wxcvbn\0";
    let rows = match (layout & 0x3FF, layout) {
        (_, 0x080C | 0x0813 | 0x040C | 0x140C | 0x180C) => AZERTY,
        // Deutsch, Tschechisch, Ungarisch, Slowakisch, Slowenisch, Kroatisch und die französische Schweiz
        (0x07 | 0x05 | 0x0E | 0x1B | 0x24 | 0x1A, _) | (_, 0x100C) => QWERTZ,
        _ => QWERTY,
    };
    (c != '\0').then(|| rows.find(c)).flatten().map(|n| 0x10 + n as Code)
}

/// Tasten, die nacheinander dieses Zeichen ergeben, jeweils samt Umschalttasten. Außer Deutsch wird die amerikanische Belegung angenommen, sofern sie eingestellt ist.
fn stroke(c: char, layout: u32) -> Option<Strokes> {
    // je Taste: Scancode, ohne, mit Umschalt, mit AltGr
    const DE: &str = "02 1!  03 2\"² 04 3§³ 05 4$  06 5%  07 6&  08 7/{ 09 8([ 0A 9)] 0B 0=} 0C ß?\\ 1A üÜ  1B +*~ 27 öÖ  28 äÄ  2B #'  56 <>| 33 ,;  34 .:  35 -_  10 qQ@ 12 eE€ 32 mMµ 29  ° ";
    // Tote Tasten: Das Zeichen erscheint erst mit der Leertaste danach
    const DE_DEAD: [(char, &[Code]); 3] = [('^', &[0x29]), ('´', &[0x0D]), ('`', &[rk::SHIFT, 0x0D])];
    const US: &str = "02 1!  03 2@  04 3#  05 4$  06 5%  07 6^  08 7&  09 8*  0A 9(  0B 0)  0C -_  0D =+  1A [{  1B ]}  27 ;:  28 '\"  29 `~  2B \\|  33 ,<  34 .>  35 /?";
    match c {
        '\n' => return Some(vec![vec![0x1C]]),
        '\t' => return Some(vec![vec![rk::TAB]]),
        ' ' => return Some(vec![vec![0x39]]),
        _ => {}
    }
    if let (0x407 | 0xC07, Some((_, codes))) = (layout, DE_DEAD.iter().find(|(d, _)| *d == c)) {
        return Some(vec![codes.to_vec(), vec![0x39]]);
    }
    let table = match layout {
        0x407 | 0xC07 => DE,
        0x409 => US,
        _ => return None,
    };
    let chars: Vec<char> = table.chars().collect();
    for key in chars.chunks(7) {
        if let Some(n) = key[3..].iter().take(3).position(|k| *k == c && c != ' ') {
            let code = Code::from_str_radix(&key[..2].iter().collect::<String>(), 16).ok()?;
            return Some(vec![[&[][..], &[rk::SHIFT], &[rk::ALTGR]][n].iter().copied().chain([code]).collect()]);
        }
    }
    let low = c.to_ascii_lowercase();
    let code = low.is_ascii_lowercase().then(|| scancode(Key::Char(low), layout)).flatten()?;
    Some(vec![if c == low { vec![code] } else { vec![rk::SHIFT, code] }])
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keys_for_rdp() {
        let c = |c| Key::Char(c);
        assert_eq!((scancode(c('z'), 0x407), scancode(c('y'), 0x407), scancode(c('z'), 0x409)), (Some(0x15), Some(0x2C), Some(0x2C)));
        assert_eq!((scancode(c('a'), 0x40C), scancode(c('a'), 0x409), scancode(c('m'), 0x40C)), (Some(0x10), Some(0x1E), Some(0x27)));
        assert_eq!((scancode(c('s'), 0x407), scancode(c('l'), 0x407), scancode(c('m'), 0x407), scancode(c('p'), 0x407)), (Some(0x1F), Some(0x26), Some(0x32), Some(0x19)));
        assert_eq!((scancode(c('1'), 0x407), scancode(c('0'), 0x407), scancode(c('+'), 0x407)), (Some(2), Some(0x0B), Some(0x4E)));
        assert_eq!((scancode(c('ß'), 0x407), scancode(c('\0'), 0x407)), (None, None));
        for name in rmcore::ki::tasten::NAMES {
            assert!(scancode(Key::Named(name), 0x407).is_some(), "{name}");
        }
        let one = |c, layout| stroke(c, layout).map(|s| <[_; 1]>::try_from(s).unwrap()[0].clone());
        assert_eq!((one('@', 0x407), one('@', 0x409)), (Some(vec![rk::ALTGR, 0x10]), Some(vec![rk::SHIFT, 0x03])));
        assert_eq!((one('Z', 0x407), one('\\', 0x407), one('ß', 0x407), one('Ü', 0x407)), (Some(vec![rk::SHIFT, 0x15]), Some(vec![rk::ALTGR, 0x0C]), Some(vec![0x0C]), Some(vec![rk::SHIFT, 0x1A])));
        assert_eq!((one('ß', 0x409), one('a', 0x40C), one('-', 0x407), one('-', 0x409), one('°', 0x407)), (None, None, Some(vec![0x35]), Some(vec![0x0C]), Some(vec![rk::SHIFT, 0x29])));
        assert_eq!((stroke('`', 0x407), one('`', 0x409)), (Some(vec![vec![rk::SHIFT, 0x0D], vec![0x39]]), Some(vec![0x29])));
        // Was auf einer Tastatur mit deutscher und amerikanischer Belegung steht
        for layout in [0x407, 0x409] {
            for c in '!'..='~' {
                assert!(stroke(c, layout).is_some(), "{c} {layout:x}");
            }
        }
        assert_eq!((scancode(Key::Named("f1"), 0), scancode(Key::Named("f10"), 0)), (Some(0x3B), Some(0x44)));
        assert_eq!(held_codes(Held { ctrl: true, win: true, ..Default::default() }), [rk::CTRL, 0xE05B]);
    }
}
