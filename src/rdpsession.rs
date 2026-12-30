//! RDP im eigenen Fenster (docs/RDP.md): Angaben zusammenstellen und das Sitzungsfenster als eigenen Prozess dieses Programms starten
//! (`remote-manager-integriert --rdp-session`), aus denselben Gründen wie bei [`crate::session`]. Hier gehört das Kennwort dazu;
//! es geht wie alles andere über die Standardeingabe, nie über die Befehlszeile oder eine Datei.

use crate::offen::Window;
use crate::model::{Connection, Credential};
use crate::options::{RDP_CLIENT, Resolved};
use crate::rdp;
use std::io::{Read, Write};
use std::path::Path;
use std::process::{Command, Stdio};
use zeroize::Zeroizing;

/// Schalter, mit dem das Programm als RDP-Fenster startet
pub const SWITCH: &str = "--rdp-session";

/// Was das Fenster wissen muss
#[derive(Clone, Default, PartialEq, Eq)]
pub struct Params {
    /// Name der Verbindung für die Titelzeile
    pub name: String,
    /// `.rdp`-Zeilen, wie sie auch mstsc bekäme
    pub rdp: String,
    pub user: String,
    pub password: Zeroizing<String>,
    /// Einstellungen, die dieses Fenster nicht umsetzen kann
    pub note: String,
}

/// Ist IronRDP in diesem Programm enthalten? (Modul `rdp` unter Windows und Linux auf x86_64, siehe build.rs)
pub const fn available() -> bool {
    cfg!(rdp_kern)
}

/// Name des Programms, das zum System gehört
pub const SYSTEM_NAME: &str = if cfg!(windows) { "mstsc" } else { "FreeRDP" };

/// Läuft RDP im eingebauten Fenster? Ja, wenn es so eingestellt ist – oder das Programm des Systems auf diesem Rechner fehlt.
pub fn wanted(o: &Resolved) -> bool {
    wanted_with(o.get(RDP_CLIENT), || system_client().is_some())
}

fn wanted_with(setting: &str, system: impl FnOnce() -> bool) -> bool {
    available() && (setting == "builtin" || !system())
}

/// mstsc bzw. FreeRDP auf diesem Rechner, zur Anzeige; None = fehlt oder lässt sich nicht aufrufen
pub fn system_client() -> Option<String> {
    #[cfg(windows)]
    return Some(crate::launch::mstsc()).filter(|p| p.is_file()).map(|p| p.display().to_string());
    #[cfg(not(windows))]
    crate::launch::find_freerdp().map(|(p, version)| format!("{} (FreeRDP {version})", p.display()))
}

impl Params {
    pub fn new(c: &Connection, cred: Option<&Credential>, o: &Resolved) -> Result<Params, String> {
        if let Some(p) = crate::model::host_problem(&c.host) {
            return Err(p);
        }
        let mut lines = rdp::build_lines(c, cred, o);
        let mut add = |key: &str, value: &str| lines.push(rdp::Line { key: key.into(), kind: "i".into(), value: value.into() });
        match o.get("logon") {
            "remoteguard" => return Err("Remote Credential Guard kann IronRDP nicht. Bitte bei dieser Verbindung ein anderes Anmeldeverfahren wählen oder RDP in den Einstellungen auf mstsc bzw. FreeRDP stellen.".into()),
            "restricted" => add("ironrdp_restricted_admin", "1"),
            _ => {}
        }
        if o.get("admin") == "1" {
            add("administrative session", "1");
        }
        if o.get("nla") == "0" {
            add("enablecredsspsupport", "0");
        }
        let missing: Vec<&str> = [("multimon", "alle Monitore verwenden"), ("camera", "Kameras"), ("location", "Standort"), ("pnp", "Plug-&-Play-Geräte")]
            .into_iter()
            .filter(|(k, _)| o.get(k) == "1")
            .map(|(_, t)| t)
            .collect();
        Ok(Params {
            name: c.name.clone(),
            rdp: lines.iter().map(|l| format!("{}:{}:{}\n", l.key, l.kind, l.value)).collect(),
            user: cred.map(Credential::rdp_user).unwrap_or_default(),
            password: Zeroizing::new(cred.map(|c| c.password.to_string()).unwrap_or_default()),
            note: if missing.is_empty() { String::new() } else { format!("Nicht möglich im eingebauten RDP-Fenster: {}.", missing.join(", ")) },
        })
    }

    pub(crate) fn to_json(&self) -> Zeroizing<String> {
        let v = serde_json::json!({ "name": self.name, "rdp": self.rdp, "user": self.user, "password": self.password.as_str(), "note": self.note });
        Zeroizing::new(v.to_string())
    }

    pub fn from_json(text: &str) -> Option<Params> {
        let v: serde_json::Value = serde_json::from_str(text).ok()?;
        let t = |k: &str| v[k].as_str().unwrap_or_default().to_string();
        let p = Params { name: t("name"), rdp: t("rdp"), user: t("user"), password: Zeroizing::new(t("password")), note: t("note") };
        (!p.rdp.is_empty()).then_some(p)
    }

    /// Im Sitzungsprozess: Angaben von der Standardeingabe
    pub fn read() -> Option<Params> {
        let mut text = Zeroizing::new(String::new());
        std::io::stdin().take(256 * 1024).read_to_string(&mut text).ok()?;
        Self::from_json(&text)
    }
}

/// Datei mit den gemerkten Serverzertifikaten
pub fn certificates() -> std::path::PathBuf {
    crate::paths::local_dir().join("rdp-zertifikate.txt")
}

/// `window`: gilt als offen, bis das Fenster zu ist
pub fn start(p: &Params, window: Window) -> Result<(), String> {
    start_with(&crate::paths::sibling_exe("remote-manager-integriert"), p, window)
}

pub fn start_with(exe: &Path, p: &Params, window: Window) -> Result<(), String> {
    let fail = |e: std::io::Error| format!("Das RDP-Fenster konnte nicht gestartet werden: {e}");
    let mut child = Command::new(exe).arg(SWITCH).env_remove("SSLKEYLOGFILE").stdin(Stdio::piped()).stdout(Stdio::null()).stderr(Stdio::null()).spawn().map_err(fail)?;
    let sent = child.stdin.take().map(|mut s| s.write_all(p.to_json().as_bytes()));
    if let Some(Err(e)) = sent {
        let _ = child.kill();
        return Err(fail(e));
    }
    window.started(child.id());
    std::thread::spawn(move || {
        let _ = child.wait();
        drop(window);
    });
    Ok(())
}

/// Version von IronRDP (steht nur in rdp/Cargo.toml)
pub fn core_version() -> &'static str {
    include_str!("../rdp/Cargo.toml").split("ironrdp-client = { version = \"=").nth(1).and_then(|r| r.split('"').next()).unwrap_or("?")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::VaultData;

    fn setup(options: &[(&str, &str)]) -> Result<Params, String> {
        let mut d = VaultData::default();
        crate::options::fill_factory_defaults(&mut d);
        let c = Connection { name: "Testserver „1“".into(), host: "srv.example".into(), ..Connection::new(crate::model::RDP) };
        let cr = Credential { user_name: "adm".into(), domain: "FIRMA".into(), password: "ge\\heim\"ä".into(), ..Credential::new() };
        let mut o = Resolved::new(&d, &c);
        options.iter().for_each(|(k, v)| o.set(k, v));
        Params::new(&c, Some(&cr), &o)
    }

    #[test]
    fn password_only_on_the_pipe() {
        let p = setup(&[]).unwrap();
        assert!(p.rdp.contains("full address:s:srv.example") && !p.rdp.contains("heim"));
        assert_eq!((p.user.as_str(), p.password.as_str()), ("FIRMA\\adm", "ge\\heim\"ä"));
        assert!(Params::from_json(&p.to_json()).unwrap() == p);
        assert!(Params::from_json("{}").is_none() && Params::from_json("x").is_none());
    }

    #[test]
    fn options() {
        let p = setup(&[("nla", "0"), ("camera", "1"), ("logon", "restricted"), ("admin", "1")]).unwrap();
        assert!(p.rdp.contains("enablecredsspsupport:i:0\n") && p.rdp.contains("ironrdp_restricted_admin:i:1\n") && p.rdp.contains("administrative session:i:1\n"));
        assert!(p.note.contains("Kameras") && !p.note.contains("Monitore"));
        assert!(!setup(&[]).unwrap().rdp.contains("credssp"));
        assert!(setup(&[("logon", "remoteguard")]).err().unwrap().contains("Remote Credential Guard"));
    }

    /// Eine Einstellung für alle: Abweichungen an einer Verbindung (aus älteren Fassungen) zählen nicht
    #[test]
    fn one_choice_for_all_connections() {
        let mut d = VaultData::default();
        crate::options::fill_factory_defaults(&mut d);
        let mut c = Connection::new(crate::model::RDP);
        crate::model::set_setting(&mut c.options, RDP_CLIENT, Some("builtin"));
        assert_eq!(Resolved::new(&d, &c).get(RDP_CLIENT), "system");
        crate::model::set_setting(&mut d.rdp_defaults, RDP_CLIENT, Some("builtin"));
        crate::model::set_setting(&mut c.options, RDP_CLIENT, Some("system"));
        let o = Resolved::new(&d, &c);
        assert_eq!(o.get(RDP_CLIENT), "builtin");
        assert_eq!(wanted(&o), available());
    }

    #[test]
    fn missing_system_client_falls_back() {
        let can = available();
        assert!(!wanted_with("system", || true));
        assert_eq!(wanted_with("system", || false), can);
        assert_eq!(wanted_with("builtin", || true), can);
        // unbekannter Wert aus einer neueren Fassung: Programm des Systems
        assert!(!wanted_with("anderes", || true));
        #[cfg(windows)]
        assert!(system_client().is_some_and(|p| p.to_lowercase().ends_with("mstsc.exe")));
    }

    #[test]
    fn version() {
        assert_eq!(core_version().split('.').count(), 3, "{}", core_version());
    }
}
