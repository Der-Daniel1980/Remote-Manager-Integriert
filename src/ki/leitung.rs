//! Leitung zwischen Hauptprogramm und fensterlosem Sitzungsprozess (`--ki-session`, src/kisitzung.rs): JSON-Zeilen über Standardein- und
//! -ausgabe. Kennwörter gehen nur in dieser einen Richtung und nie über die Befehlszeile.

use crate::{rdpsession, session};
use serde_json::{Value, json};
use std::path::PathBuf;
use zeroize::Zeroizing;

/// Gründe für das Ende, die auch Claude erfahren darf: Sie enthalten nichts vom Gerät und helfen weiter. Mit dem Kennwort haben sie nichts zu tun.
pub const FORBIDDEN: &str = "Die Einstellungen von RustDesk am Gerät erlauben das nicht.";
pub const NOBODY: &str = "Am Gerät ist gerade niemand angemeldet. Terminal und Dateien gehen erst, wenn dort ein Benutzer angemeldet ist. Das Bild geht auch so.";

/// Erste Zeile: womit verbinden?
pub enum Start {
    Rdp(rdpsession::Params),
    /// `exchange`: Ordner auf diesem PC, aus dem und in den Dateien übertragen werden dürfen
    RustDesk { params: session::Params, exchange: PathBuf },
}

impl Start {
    pub fn to_line(&self) -> Zeroizing<String> {
        Zeroizing::new(match self {
            Start::Rdp(p) => format!("{{\"rdp\":{}}}", p.to_json().as_str()),
            Start::RustDesk { params, exchange } => format!("{{\"rustdesk\":{},\"exchange\":{}}}", params.to_json().as_str(), json!(exchange.to_string_lossy())),
        })
    }

    pub fn from_line(line: &str) -> Option<Start> {
        let v: Value = serde_json::from_str(line).ok()?;
        if v["rdp"].is_object() {
            return rdpsession::Params::from_json(&Zeroizing::new(v["rdp"].to_string())).map(Start::Rdp);
        }
        let exchange = PathBuf::from(v["exchange"].as_str()?);
        session::Params::from_json(&v["rustdesk"].to_string()).filter(|_| exchange.is_absolute()).map(|params| Start::RustDesk { params, exchange })
    }
}

/// Antwort des Nutzers auf eine Frage der Sitzung ([`Stand`])
pub enum Antwort {
    Password(Zeroizing<String>),
    Code(Zeroizing<String>),
    Choose(u32),
    Trust { remember: bool },
    Login { user: String, password: Zeroizing<String> },
}

pub enum Order {
    Answer(Antwort),
    /// Werkzeugaufruf mit laufender Nummer
    Do { number: u64, tool: String, args: Value },
    /// Der Nutzer sieht zu (oder nicht mehr): Bilder als [`Meldung::Bild`] schicken
    Watch(bool),
}

const WATCH: [&str; 2] = [r#"{"watch":false}"#, r#"{"watch":true}"#];

impl Order {
    pub fn to_line(&self) -> Zeroizing<String> {
        let v = match self {
            Order::Answer(Antwort::Password(p)) => json!({ "password": p.as_str() }),
            Order::Answer(Antwort::Code(c)) => json!({ "code": c.as_str() }),
            Order::Answer(Antwort::Choose(n)) => json!({ "choose": n }),
            Order::Answer(Antwort::Trust { remember }) => json!({ "trust": remember }),
            Order::Answer(Antwort::Login { user, password }) => json!({ "login": password.as_str(), "user": user }),
            Order::Do { number, tool, args } => json!({ "do": number, "tool": tool, "args": args }),
            Order::Watch(on) => return Zeroizing::new(WATCH[usize::from(*on)].into()),
        };
        Zeroizing::new(v.to_string())
    }

    /// Diese Zeile gilt sofort, auch mitten in einem Auftrag; der Leser erkennt sie, ohne andere auszuwerten
    pub fn watch(line: &str) -> Option<bool> {
        WATCH.iter().position(|w| *w == line).map(|n| n == 1)
    }

    pub fn from_line(line: &str) -> Option<Order> {
        if let Some(on) = Self::watch(line) {
            return Some(Order::Watch(on));
        }
        let v: Value = serde_json::from_str(line).ok()?;
        let secret = |k: &str| v[k].as_str().map(|t| Zeroizing::new(t.to_string()));
        if let Some(number) = v["do"].as_u64() {
            return Some(Order::Do { number, tool: v["tool"].as_str()?.into(), args: v["args"].clone() });
        }
        Some(Order::Answer(if let Some(p) = secret("password") {
            Antwort::Password(p)
        } else if let Some(c) = secret("code") {
            Antwort::Code(c)
        } else if let Some(n) = v["choose"].as_u64() {
            Antwort::Choose(n.try_into().ok()?)
        } else if let Some(remember) = v["trust"].as_bool() {
            Antwort::Trust { remember }
        } else {
            Antwort::Login { password: secret("login")?, user: v["user"].as_str()?.into() }
        }))
    }
}

/// Stand der Sitzung
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Stand {
    Connecting,
    /// Fragen, die nur der Nutzer im Hauptfenster beantwortet
    Password { wrong: bool },
    Code { wrong: bool },
    Choose(Vec<(u32, String)>),
    Certificate { host: String, fingerprint: String, changed: bool, reason: String },
    Login { user: String, error: String },
    /// Am Gerät muss jemand zustimmen
    Accept,
    /// Angemeldet, aber noch ohne Bild bzw. Shell
    SignedIn,
    Running,
    Ended(String),
}

impl Stand {
    /// Wartet auf eine Eingabe des Nutzers in diesem Programm
    pub fn asks(&self) -> bool {
        matches!(self, Stand::Password { .. } | Stand::Code { .. } | Stand::Choose(_) | Stand::Certificate { .. } | Stand::Login { .. })
    }

    fn json(&self) -> Value {
        match self {
            Stand::Connecting => json!({ "is": "connecting" }),
            Stand::Password { wrong } => json!({ "is": "password", "wrong": wrong }),
            Stand::Code { wrong } => json!({ "is": "code", "wrong": wrong }),
            Stand::Choose(all) => json!({ "is": "choose", "from": all }),
            Stand::Certificate { host, fingerprint, changed, reason } => json!({ "is": "certificate", "host": host, "fingerprint": fingerprint, "changed": changed, "reason": reason }),
            Stand::Login { user, error } => json!({ "is": "login", "user": user, "error": error }),
            Stand::Accept => json!({ "is": "accept" }),
            Stand::SignedIn => json!({ "is": "signed-in" }),
            Stand::Running => json!({ "is": "running" }),
            Stand::Ended(text) => json!({ "is": "ended", "text": text }),
        }
    }

    fn from(v: &Value) -> Option<Stand> {
        // Namen und Meldungen stammen zum Teil vom Gerät
        let t = |k: &str| super::plain(v[k].as_str().unwrap_or_default(), 600);
        let yes = |k: &str| v[k] == true;
        Some(match v["is"].as_str()? {
            "connecting" => Stand::Connecting,
            "password" => Stand::Password { wrong: yes("wrong") },
            "code" => Stand::Code { wrong: yes("wrong") },
            "choose" => Stand::Choose(v["from"].as_array()?.iter().take(20).filter_map(|e| Some((e[0].as_u64()?.try_into().ok()?, super::plain(e[1].as_str()?, 60)))).collect()),
            "certificate" => Stand::Certificate { host: t("host"), fingerprint: t("fingerprint"), changed: yes("changed"), reason: t("reason") },
            "login" => Stand::Login { user: t("user"), error: t("error") },
            "accept" => Stand::Accept,
            "signed-in" => Stand::SignedIn,
            "running" => Stand::Running,
            "ended" => Stand::Ended(t("text")),
            _ => return None,
        })
    }
}

/// Ergebnis eines Werkzeugs
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Ergebnis {
    pub text: String,
    /// Art (`image/png`) und Bild in Base64
    pub image: Option<(String, String)>,
}

impl Ergebnis {
    pub fn text(text: impl Into<String>) -> Self {
        Ergebnis { text: text.into(), image: None }
    }
}

pub enum Meldung {
    Stand(Stand),
    Reply { number: u64, result: Result<Ergebnis, String> },
    /// Bild für den Nutzer, der zusieht: JPEG in Base64
    Bild(String),
    /// Schlüssel des RustDesk-Geräts (Fingerabdruck), und ob es der aus einer früheren Anmeldung ist. Kommt vor jeder Frage nach dem Kennwort.
    Geraet { key: String, known: bool },
}

impl Meldung {
    pub fn to_line(&self) -> String {
        match self {
            Meldung::Stand(s) => json!({ "state": s.json() }),
            Meldung::Reply { number, result: Ok(e) } => json!({ "reply": number, "text": e.text, "image": e.image }),
            Meldung::Reply { number, result: Err(e) } => json!({ "reply": number, "error": e }),
            Meldung::Bild(data) => json!({ "picture": data }),
            Meldung::Geraet { key, known } => json!({ "device": key, "known": known }),
        }
        .to_string()
    }

    pub fn from_line(line: &str) -> Option<Meldung> {
        let v: Value = serde_json::from_str(line).ok()?;
        if !v["state"].is_null() {
            return Stand::from(&v["state"]).map(Meldung::Stand);
        }
        if let Some(p) = v["picture"].as_str() {
            return Some(Meldung::Bild(p.into()));
        }
        if let Some(k) = v["device"].as_str() {
            return session::is_device_key(k).then(|| Meldung::Geraet { key: k.into(), known: v["known"] == true });
        }
        let number = v["reply"].as_u64()?;
        let result = match v["error"].as_str() {
            Some(e) => Err(e.to_string()),
            None => Ok(Ergebnis { text: v["text"].as_str()?.into(), image: v["image"].as_array().and_then(|i| Some((i.first()?.as_str()?.into(), i.get(1)?.as_str()?.into()))) }),
        };
        Some(Meldung::Reply { number, result })
    }
}

/// Angaben einer RDP-Verbindung für eine Sitzung ohne Fenster: feste Größe, keine Geräte, Laufwerke, Zwischenablage, kein Ton. Wie geprüft
/// und angemeldet wird, bleibt unverändert.
pub fn rdp_background(lines: &str, width: u16, height: u16) -> String {
    const OWN: [&str; 16] = [
        "desktopwidth", "desktopheight", "desktopscalefactor", "dynamic resolution", "smart sizing", "screen mode id", "use multimon", "selectedmonitors", "keyboardhook", "audiomode",
        "audiocapturemode", "videoplaybackmode", "camerastoredirect", "devicestoredirect", "drivestoredirect", "usbdevicestoredirect",
    ];
    let mut out: String = lines
        .lines()
        .filter(|l| {
            let key = l.split(':').next().unwrap_or_default().trim().to_lowercase();
            !key.starts_with("redirect") && !OWN.contains(&key.as_str())
        })
        .map(|l| format!("{l}\n"))
        .collect();
    out += &format!("desktopwidth:i:{width}\ndesktopheight:i:{height}\ndynamic resolution:i:0\nscreen mode id:i:1\naudiomode:i:2\naudiocapturemode:i:0\nredirectclipboard:i:0\n");
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lines_round_trip() {
        for o in [
            Order::Answer(Antwort::Password("a\"ä\n".to_string().into())),
            Order::Answer(Antwort::Code("123".to_string().into())),
            Order::Answer(Antwort::Choose(3)),
            Order::Answer(Antwort::Trust { remember: true }),
            Order::Answer(Antwort::Login { user: "u".into(), password: "p".to_string().into() }),
            Order::Do { number: 7, tool: "click".into(), args: json!({"x": 1, "password": "nur ein Name"}) },
            Order::Watch(true),
            Order::Watch(false),
        ] {
            let line = o.to_line();
            assert!(!line.contains('\n') && *Order::from_line(&line).unwrap().to_line() == *line, "{}", *line);
        }
        for s in [
            Stand::Connecting,
            Stand::SignedIn,
            Stand::Password { wrong: true },
            Stand::Choose(vec![(1, "a".into())]),
            Stand::Certificate { host: "h".into(), fingerprint: "00:11".into(), changed: true, reason: "r".into() },
            Stand::Login { user: "u".into(), error: "e".into() },
            Stand::Running,
            Stand::Ended("x".into()),
        ] {
            assert!(matches!(Meldung::from_line(&Meldung::Stand(s.clone()).to_line()), Some(Meldung::Stand(t)) if t == s));
        }
        let e = Ergebnis { text: "t".into(), image: Some(("image/png".into(), "AA==".into())) };
        assert!(matches!(Meldung::from_line(&Meldung::Reply { number: 3, result: Ok(e.clone()) }.to_line()), Some(Meldung::Reply { number: 3, result: Ok(f) }) if f == e));
        assert!(matches!(Meldung::from_line(&Meldung::Reply { number: 3, result: Err("n".into()) }.to_line()), Some(Meldung::Reply { result: Err(f), .. }) if f == "n"));
        assert!(matches!(Meldung::from_line(&Meldung::Bild("AA==".into()).to_line()), Some(Meldung::Bild(d)) if d == "AA=="));
        assert!(matches!(Meldung::from_line(&Meldung::Geraet { key: "00ff 12ab".into(), known: true }.to_line()), Some(Meldung::Geraet { key, known: true }) if key == "00ff 12ab"));
        assert!(Meldung::from_line(&Meldung::Geraet { key: "kein Schlüssel".into(), known: true }.to_line()).is_none());
        for bad in ["", "x", "{}", "{\"state\":{}}", "{\"reply\":1}"] {
            assert!(Meldung::from_line(bad).is_none() && Order::from_line(bad).is_none() && Start::from_line(bad).is_none(), "{bad}");
        }
    }

    #[test]
    fn nothing_of_this_pc_goes_along() {
        let lines = "full address:s:srv\nauthentication level:i:2\nredirectclipboard:i:1\nDrivesToRedirect:s:*\nredirectprinters:i:1\naudiocapturemode:i:1\ndesktopwidth:i:1920\ngatewayhostname:s:gw\n";
        let out = rdp_background(lines, 1280, 800);
        assert!(out.contains("full address:s:srv\n") && out.contains("authentication level:i:2\n") && out.contains("gatewayhostname:s:gw\n"));
        assert!(!out.contains(":s:*") && !out.contains("redirectprinters") && !out.contains("1920"));
        for (key, count) in [("redirectclipboard:i:0", 1), ("redirectclipboard:i:1", 0), ("audiocapturemode:i:1", 0), ("desktopwidth:i:1280", 1)] {
            assert_eq!(out.matches(key).count(), count, "{key}");
        }
        let p = rdpsession::Params { rdp: out, user: "u".into(), password: "ge\"heim".to_string().into(), ..Default::default() };
        assert!(matches!(Start::from_line(&Start::Rdp(p.clone()).to_line()), Some(Start::Rdp(q)) if q == p));
    }
}
