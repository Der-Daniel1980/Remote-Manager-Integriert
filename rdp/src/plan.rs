//! Aus den `.rdp`-Zeilen, die das Programm auch für mstsc erzeugt, wird die Konfiguration für IronRDP.

use crate::Size;
use ironrdp_client::config::{Config, ConfigBuilder};
use ironrdp_pdu::rdp::capability_sets::MajorPlatformType;
use ironrdp_pdu::rdp::client_info::PerformanceFlags;
use ironrdp_propertyset::PropertySet;
use std::sync::Arc;
use std::time::Duration;
use zeroize::Zeroizing;

/// Unbekanntes Zertifikat: `authentication level` wie bei mstsc
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Unknown {
    Accept,
    Refuse,
    Ask,
}

/// Was sich aus den Zeilen ergibt und nicht IronRDP selbst auswertet
#[derive(Debug)]
pub struct Plan {
    pub props: PropertySet,
    /// `host:port`, so wird das Zertifikat gemerkt
    pub host: String,
    pub user: String,
    pub nla: bool,
    pub unknown: Unknown,
    pub reconnect: bool,
    /// `keyboardhook`: 0 hier, 1 auf dem Server, 2 nur im Vollbild
    pub hook: i64,
    pub fullscreen: bool,
    pub dynamic: bool,
    /// feste Größe der Sitzung statt der des Fensters
    pub fixed: Option<(u16, u16)>,
    pub gateway: Option<String>,
    /// Das Gateway verlangt eine eigene Anmeldung
    pub gateway_login: bool,
}

#[derive(Clone, Default)]
pub struct Login {
    pub user: String,
    pub password: Zeroizing<String>,
    pub gateway_user: String,
    pub gateway_password: Zeroizing<String>,
}

/// `FIRMA\name` → (`name`, `FIRMA`); `name@firma` bleibt, wie es ist
pub fn split_user(user: &str) -> (&str, Option<&str>) {
    match user.trim().split_once('\\') {
        Some((domain, name)) if !domain.is_empty() => (name, Some(domain)),
        Some((_, name)) => (name, None),
        None => (user.trim(), None),
    }
}

impl Plan {
    pub fn parse(rdp: &str) -> Result<Plan, String> {
        let mut props = PropertySet::new();
        // Zeilen, die IronRDP nicht kennt (z. B. „password 51:b:…“), werden übergangen
        let _ = ironrdp_rdpfile::load(&mut props, rdp);
        let int = |k: &str| props.get::<i64>(k);
        let text = |k: &str| props.get::<&str>(k).unwrap_or_default().trim().to_string();
        let address = text("full address");
        if address.is_empty() {
            return Err("Der Rechnername fehlt.".into());
        }
        let bare_v6 = address.matches(':').count() > 1 && !address.starts_with('[');
        let host = if bare_v6 { format!("[{address}]:3389") } else if address.rsplit(']').next().unwrap_or(&address).contains(':') { address.clone() } else { format!("{address}:3389") };
        let gateway = Some(text("gatewayhostname")).filter(|g| !g.is_empty() && matches!(int("gatewayusagemethod"), Some(1 | 2)));
        let fixed = match (int("desktopwidth"), int("desktopheight")) {
            (Some(w @ 200..=8192), Some(h @ 200..=8192)) => Some((w as u16, h as u16)),
            _ => None,
        };
        let plan = Plan {
            host,
            user: text("username"),
            nla: int("enablecredsspsupport") != Some(0),
            unknown: match int("authentication level") {
                Some(0) => Unknown::Accept,
                Some(1) => Unknown::Refuse,
                _ => Unknown::Ask,
            },
            hook: int("keyboardhook").unwrap_or(2),
            fullscreen: int("screen mode id") == Some(2),
            reconnect: int("autoreconnection enabled") != Some(0),
            dynamic: fixed.is_none() && int("dynamic resolution") != Some(0) && int("smart sizing") != Some(1),
            fixed,
            gateway_login: gateway.is_some() && int("promptcredentialonce") == Some(0),
            gateway,
            props,
        };
        Ok(plan)
    }

    fn on(&self, key: &str) -> bool {
        self.props.get::<i64>(key) == Some(1)
    }

    pub fn wants(&self) -> Wants {
        let drives = self.props.get::<&str>("drivestoredirect").unwrap_or_default().trim().to_string();
        Wants { drives, printers: self.on("redirectprinters"), smartcards: self.on("redirectsmartcards"), ports: self.on("redirectcomports"), clipboard: self.on("redirectclipboard") }
    }

    pub fn config(&self, login: &Login, size: Size, layout: u32, check: Arc<dyn Fn(&[u8], &str, &str) -> bool + Send + Sync>) -> Result<Config, String> {
        let bad = |e: anyhow_text::Text| format!("Die Einstellungen der Verbindung passen nicht: {}", e.0);
        let mut props = self.props.clone();
        if self.gateway.is_some() {
            // Bei mstsc heißt 4 „später fragen“, IronRDP liest es als Smartcard. Die Anmeldung geben wir selbst mit.
            props.insert("gatewaycredentialssource", 1);
        }
        let (user, domain) = split_user(&login.user);
        // Ohne NLA ginge das Kennwort im Klartext an den Server (in TLS, dessen Zertifikat meist niemand prüft). Dann meldet man sich
        // auf dem Bildschirm des Servers an.
        let password = if self.nla { login.password.as_str() } else { "" };
        let mut b = ConfigBuilder::from_property_set(&props)
            .map_err(|e| bad(e.into()))?
            .with_username(user)
            .with_password(password)
            .with_credssp(self.nla)
            // Mit NLA wird TLS ohne NLA gar nicht erst angeboten: ein gefälschter Server könnte sonst darauf ausweichen
            .with_tls(!self.nla || self.on("ironrdp_restricted_admin"))
            .with_autologon(self.nla)
            .with_administrative_session(self.on("administrative session"))
            .with_certificate_validation_callback(check)
            .with_client_name(computer_name())
            .with_client_build(22631)
            .with_client_dir("C:\\Windows\\System32\\mstscax.dll")
            .with_platform(if cfg!(windows) { MajorPlatformType::WINDOWS } else { MajorPlatformType::UNIX })
            .with_keyboard_layout(layout)
            .with_desktop_width(size.width)
            .with_desktop_height(size.height)
            .with_desktop_scale_factor(size.scale)
            .with_performance_flags(performance(self.props.get::<i64>("connection type").unwrap_or(7)))
            .with_graphics_pipeline(true)
            .with_server_pointer(true)
            .with_tcp_connect_attempt_timeout(Duration::from_secs(10))
            .with_connection_timeout(Duration::from_secs(45));
        if let Some(d) = domain {
            b = b.with_domain(d);
        }
        if self.gateway.is_some() {
            let (u, p) = if self.gateway_login { (&login.gateway_user, &login.gateway_password) } else { (&login.user, &login.password) };
            b = b.with_gateway_username(u.trim()).with_gateway_password(p.as_str());
        }
        b.build().map_err(|e| bad(e.into()))
    }
}

/// Lokale Geräte für die Sitzung
#[derive(Clone, Debug, PartialEq)]
pub struct Wants {
    pub drives: String,
    pub printers: bool,
    pub smartcards: bool,
    pub ports: bool,
    pub clipboard: bool,
}

/// anyhow gehört nicht zu unseren Abhängigkeiten; gebraucht wird nur der Text samt Ursachen
mod anyhow_text {
    pub struct Text(pub String);
    impl<E: std::fmt::Display> From<E> for Text {
        fn from(e: E) -> Self {
            Text(format!("{e:#}"))
        }
    }
}

/// Wie mstsc: bei schneller Leitung alles, bei langsamer ohne Hintergrundbild und Animationen
fn performance(connection: i64) -> PerformanceFlags {
    use PerformanceFlags as P;
    match connection {
        1 => P::DISABLE_WALLPAPER | P::DISABLE_FULLWINDOWDRAG | P::DISABLE_MENUANIMATIONS | P::DISABLE_THEMING,
        2 => P::DISABLE_WALLPAPER | P::DISABLE_FULLWINDOWDRAG | P::DISABLE_MENUANIMATIONS,
        3 | 4 => P::DISABLE_WALLPAPER | P::ENABLE_DESKTOP_COMPOSITION,
        _ => P::ENABLE_FONT_SMOOTHING | P::ENABLE_DESKTOP_COMPOSITION,
    }
}

fn computer_name() -> String {
    #[cfg(windows)]
    let name = std::env::var("COMPUTERNAME").unwrap_or_default();
    #[cfg(not(windows))]
    let name = std::fs::read_to_string("/proc/sys/kernel/hostname").unwrap_or_default();
    let name: String = name.trim().split('.').next().unwrap_or_default().chars().take(15).collect();
    if name.is_empty() { "remote-manager".into() } else { name }
}

#[cfg(test)]
mod tests {
    use super::*;

    const BASE: &str = "full address:s:srv.example:3390\r\nusername:s:FIRMA\\adm\r\nauthentication level:i:2\r\n";

    fn login() -> Login {
        Login { user: "FIRMA\\adm".into(), password: Zeroizing::new("geheim".into()), ..Default::default() }
    }

    fn config(rdp: &str) -> Config {
        let size = Size { width: 1280, height: 720, scale: 100 };
        Plan::parse(rdp).unwrap().config(&login(), size, 0x407, Arc::new(|_, _, _| false)).unwrap()
    }

    #[test]
    fn lines_become_a_plan() {
        let p = Plan::parse(BASE).unwrap();
        assert_eq!((p.host.as_str(), p.user.as_str(), p.nla, p.unknown), ("srv.example:3390", "FIRMA\\adm", true, Unknown::Ask));
        assert!(p.dynamic && p.reconnect && p.fixed.is_none() && p.gateway.is_none());
        assert_eq!(Plan::parse("full address:s:srv").unwrap().host, "srv:3389");
        assert_eq!(Plan::parse("full address:s:2001:db8::1").unwrap().host, "[2001:db8::1]:3389");
        assert_eq!(Plan::parse("full address:s:[2001:db8::1]:3390").unwrap().host, "[2001:db8::1]:3390");
        assert!(Plan::parse("").is_err());
        let p = Plan::parse(&format!("{BASE}desktopwidth:i:1920\ndesktopheight:i:1080\nenablecredsspsupport:i:0\nauthentication level:i:1\nautoreconnection enabled:i:0")).unwrap();
        assert_eq!((p.fixed, p.dynamic, p.nla, p.unknown, p.reconnect), (Some((1920, 1080)), false, false, Unknown::Refuse, false));
        assert!(!Plan::parse(&format!("{BASE}smart sizing:i:1")).unwrap().dynamic);
        assert_eq!((p.hook, p.fullscreen), (2, false));
        let p = Plan::parse(&format!("{BASE}keyboardhook:i:1\nscreen mode id:i:2")).unwrap();
        assert_eq!((p.hook, p.fullscreen), (1, true));
        assert!(!config(BASE).administrative_session() && config(&format!("{BASE}administrative session:i:1")).administrative_session());
    }

    #[test]
    fn password_only_with_nla() {
        // das ist die Zusage an den Benutzer: ohne NLA bleibt das Kennwort hier
        let with = config(BASE);
        assert!(format!("{:?}", with.properties()).to_lowercase().find("geheim").is_none(), "nicht in den Einstellungen");
        let c = with.connector();
        assert!(c.enable_credssp && !c.enable_tls && c.autologon);
        let without = config(&format!("{BASE}enablecredsspsupport:i:0"));
        let c = without.connector();
        assert!(!c.enable_credssp && c.enable_tls && !c.autologon);
        assert!(matches!(&c.credentials, ironrdp_connector::Credentials::UsernamePassword { password, .. } if password.is_empty()));
    }

    #[test]
    fn certificates_are_checked() {
        assert_eq!(format!("{:?}", config(BASE).certificate_validation()), "Strict");
    }

    #[test]
    fn gateway() {
        let gw = format!("{BASE}gatewayhostname:s:gw.example\ngatewayusagemethod:i:1\ngatewaycredentialssource:i:4\npromptcredentialonce:i:0");
        let p = Plan::parse(&gw).unwrap();
        assert!(p.gateway_login && p.gateway.as_deref() == Some("gw.example"));
        config(&gw); // 4 würde IronRDP als Smartcard ablehnen
        assert!(Plan::parse(&format!("{BASE}gatewayhostname:s:\ngatewayusagemethod:i:4")).unwrap().gateway.is_none());
    }

    #[test]
    fn users() {
        assert_eq!(split_user("FIRMA\\adm"), ("adm", Some("FIRMA")));
        assert_eq!(split_user(".\\adm"), ("adm", Some(".")));
        assert_eq!(split_user("adm@firma.example "), ("adm@firma.example", None));
    }
}
