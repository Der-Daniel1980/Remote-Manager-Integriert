//! RDP: .rdp-Einstellungen für mstsc (Windows) und Parameter für FreeRDP (Linux) aus denselben Optionen.

use crate::model::{Connection, Credential};
use crate::options::Resolved;

pub fn host_port(c: &Connection) -> String {
    let mut host = c.host.trim().to_string();
    if c.port > 0 && c.port != 3389 {
        if host.contains(':') && !host.starts_with('[') {
            host = format!("[{host}]");
        }
        return format!("{host}:{}", c.port);
    }
    host
}

/// Steuerzeichen (z. B. CR/LF aus präparierten Importen) entfernen – sie würden neue .rdp-Zeilen einschleusen
pub fn clean(v: &str) -> String {
    v.chars().filter(|c| !c.is_control()).collect()
}

pub struct Line {
    pub key: String,
    pub kind: String,
    pub value: String,
}

pub fn parse_line(raw: &str) -> Option<Line> {
    let raw = raw.trim();
    let a = raw.find(':')?;
    let rest = &raw[a + 1..];
    let b = rest.find(':')?;
    let kind = rest[..b].trim();
    if !matches!(kind, "s" | "i" | "b") || a == 0 {
        return None;
    }
    Some(Line { key: raw[..a].trim().to_string(), kind: kind.to_string(), value: rest[b + 1..].to_string() })
}

/// Einstellungen im .rdp-Format (ohne Kennwort)
pub fn build_lines(c: &Connection, cred: Option<&Credential>, o: &Resolved) -> Vec<Line> {
    let mut lines: Vec<Line> = Vec::new();
    let mut add = |k: &str, t: &str, v: &str| {
        lines.retain(|l| !l.key.eq_ignore_ascii_case(k));
        lines.push(Line { key: clean(k), kind: t.into(), value: clean(v) });
    };
    add("full address", "s", &host_port(c));
    if o.get("logon") == "normal" {
        if let Some(cr) = cred {
            if !cr.rdp_user().is_empty() {
                add("username", "s", &cr.rdp_user());
            }
        }
    }
    add("screen mode id", "i", o.get("screenmode"));
    if let Some((w, h)) = o.get("resolution").split_once('x') {
        add("desktopwidth", "i", w);
        add("desktopheight", "i", h);
    }
    add("use multimon", "i", o.get("multimon"));
    add("dynamic resolution", "i", o.get("dynres"));
    add("smart sizing", "i", o.get("smartsizing"));
    add("displayconnectionbar", "i", o.get("connbar"));
    add("session bpp", "i", o.get("bpp"));
    add("redirectclipboard", "i", o.get("clipboard"));
    add("redirectprinters", "i", o.get("printers"));
    add("drivestoredirect", "s", match o.get("drives") { "all" => "*", "dynamic" => "DynamicDrives", _ => "" });
    add("redirectsmartcards", "i", o.get("smartcards"));
    add("redirectwebauthn", "i", o.get("webauthn"));
    add("redirectcomports", "i", o.get("comports"));
    add("devicestoredirect", "s", if o.get("pnp") == "1" { "*" } else { "" });
    add("camerastoredirect", "s", if o.get("camera") == "1" { "*" } else { "" });
    add("redirectlocation", "i", o.get("location"));
    add("audiomode", "i", o.get("audio"));
    add("audiocapturemode", "i", o.get("mic"));
    add("keyboardhook", "i", o.get("keyboard"));
    add("administrative session", "i", o.get("admin"));
    add("authentication level", "i", o.get("authlevel"));
    add("prompt for credentials", "i", "0");
    add("autoreconnection enabled", "i", o.get("reconnect"));
    add("connection type", "i", o.get("experience"));
    add("networkautodetect", "i", if o.get("experience") == "7" { "1" } else { "0" });
    add("bandwidthautodetect", "i", "1");
    let gw = o.get("gateway").trim().to_string();
    if !gw.is_empty() {
        add("gatewayhostname", "s", &gw);
        add("gatewayusagemethod", "i", "1");
        add("gatewaycredentialssource", "i", "4");
        add("gatewayprofileusagemethod", "i", "1");
        add("promptcredentialonce", "i", o.get("gatewaycreds"));
    } else {
        add("gatewayhostname", "s", "");
        add("gatewayusagemethod", "i", "4");
        add("gatewayprofileusagemethod", "i", "0");
    }
    for raw in o.get("extra").lines() {
        if let Some(l) = parse_line(raw) {
            add(&l.key, &l.kind, &l.value);
        }
    }
    lines
}

pub fn mstsc_switches(o: &Resolved) -> Vec<String> {
    let mut s = Vec::new();
    if o.get("admin") == "1" {
        s.push("/admin".into());
    }
    match o.get("logon") {
        "restricted" => s.push("/restrictedAdmin".into()),
        "remoteguard" => s.push("/remoteGuard".into()),
        _ => {}
    }
    s
}

/// UTF-16 LE mit BOM, wie mstsc selbst schreibt
pub fn to_bytes(lines: &[Line]) -> Vec<u8> {
    let text: String = lines.iter().map(|l| format!("{}:{}:{}\r\n", l.key, l.kind, l.value)).collect();
    let mut b = vec![0xFF, 0xFE];
    for u in text.encode_utf16() {
        b.extend_from_slice(&u.to_le_bytes());
    }
    b
}

/// Braucht FreeRDP Benutzer und Kennwort zum Verbinden? Remote Credential Guard nimmt das Kerberos-Ticket, und ohne NLA
/// meldet man sich erst auf dem Bildschirm des Servers an. Restricted Admin meldet sich auch mit dem Kennwort an, gibt es
/// aber nicht an den Server weiter.
pub fn freerdp_needs_login(o: &Resolved) -> bool {
    o.get("logon") != "remoteguard" && o.get("nla") != "0"
}

/// Parameter für FreeRDP (xfreerdp 2.x und 3.x). Das Kennwort wird NICHT hier übergeben, sondern per /from-stdin.
pub fn freerdp_args(c: &Connection, cred: Option<&Credential>, o: &Resolved, major: u32, with_password: bool) -> Vec<String> {
    let v3 = major >= 3;
    let mut a: Vec<String> = vec![format!("/v:{}", host_port(c))];
    if o.get("logon") != "remoteguard" {
        if let Some(cr) = cred {
            let user = &cr.user_name;
            if !user.is_empty() {
                a.push(format!("/u:{}", clean(user)));
            }
            if !cr.domain.is_empty() && !user.contains('\\') && !user.contains('@') {
                a.push(format!("/d:{}", clean(&cr.domain)));
            }
        }
        if o.get("nla") == "0" {
            // leeres Kennwort: FreeRDP fragt sonst im Terminal danach, das es hier nicht gibt
            a.extend(["/sec:tls".into(), "/p:".into()]);
        } else if with_password {
            a.push("/from-stdin:force".into());
            // Kennwort nur über NLA/CredSSP senden – nie im Klartext an einen Server ohne NLA (MITM)
            a.push("/sec:nla".into());
        }
    }
    match o.get("logon") {
        "restricted" => a.push("/restricted-admin".into()),
        "remoteguard" if v3 => a.push("/remoteGuard".into()),
        _ => {}
    }
    a.push(if o.get("clipboard") == "1" { "+clipboard".into() } else { "-clipboard".into() });
    if o.get("printers") == "1" {
        a.push("/printer".into());
    }
    match o.get("drives") {
        "all" => a.push("/drives".into()),
        "dynamic" => a.push("/drive:hotplug,*".into()),
        _ => {}
    }
    if o.get("smartcards") == "1" {
        a.push("/smartcard".into());
    }
    match o.get("audio") {
        "0" => a.push("/sound".into()),
        "1" => a.push("/audio-mode:1".into()),
        _ => a.push("/audio-mode:2".into()),
    }
    if o.get("mic") == "1" {
        a.push("/microphone".into());
    }
    if o.get("keyboard") == "0" {
        a.push("-grab-keyboard".into());
    }
    let fullscreen = o.get("screenmode") == "2";
    if fullscreen {
        a.push("/f".into());
        if o.get("connbar") == "1" {
            a.push("/floatbar:sticky:off,default:visible,show:fullscreen".into());
        }
    }
    if let Some((w, h)) = o.get("resolution").split_once('x') {
        a.push(format!("/size:{w}x{h}"));
    }
    if o.get("multimon") == "1" {
        a.push("/multimon".into());
    }
    // FreeRDP kann nur eines von beiden und startet sonst gar nicht; Skalieren muss man selbst einschalten, also gilt das
    if o.get("dynres") == "1" && !fullscreen && o.get("smartsizing") != "1" {
        a.push("/dynamic-resolution".into());
    }
    if o.get("smartsizing") == "1" {
        a.push("/smart-sizing".into());
    }
    a.push(format!("/bpp:{}", o.get("bpp")));
    if o.get("admin") == "1" {
        a.push("/admin".into());
    }
    match o.get("authlevel") {
        "0" => a.push(if v3 { "/cert:ignore".into() } else { "/cert-ignore".into() }),
        "2" => a.push(if v3 { "/cert:tofu".into() } else { "/cert-tofu".into() }),
        _ => {}
    }
    if o.get("reconnect") == "1" {
        a.push("+auto-reconnect".into());
    }
    a.push(
        match o.get("experience") {
            "6" => "/network:lan",
            "4" => "/network:broadband-high",
            "2" => "/network:broadband-low",
            "1" => "/network:modem",
            _ => "/network:auto",
        }
        .into(),
    );
    let gw = o.get("gateway").trim();
    if !gw.is_empty() {
        let gw = clean(gw);
        a.push(if v3 { format!("/gateway:g:{gw}") } else { format!("/g:{gw}") });
    }
    a.push(format!("/title:{}", clean(&c.name)));
    a.extend(crate::cmdline::split(o.get("freerdpextra")));
    a
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::*;
    use crate::options;

    fn setup() -> (VaultData, Connection, Credential) {
        let mut d = VaultData::default();
        options::fill_factory_defaults(&mut d);
        let mut c = Connection::new(RDP);
        c.host = "srv1.firma.local".into();
        c.port = 3390;
        c.name = "S".into();
        let cr = Credential { user_name: "adm".into(), domain: "FIRMA".into(), password: "x".into(), ..Credential::new() };
        (d, c, cr)
    }

    #[test]
    fn rdp_lines() {
        let (mut d, mut c, cr) = setup();
        let text = String::from_utf16_lossy(&to_bytes(&build_lines(&c, Some(&cr), &Resolved::new(&d, &c))).chunks(2).skip(1).map(|b| u16::from_le_bytes([b[0], b[1]])).collect::<Vec<_>>());
        assert!(text.contains("full address:s:srv1.firma.local:3390\r\n"));
        assert!(text.contains("username:s:FIRMA\\adm"));
        assert!(text.contains("redirectclipboard:i:1") && text.contains("redirectprinters:i:1"));
        assert!(!text.contains("password"));
        set_setting(&mut d.rdp_defaults, "printers", Some("0"));
        set_setting(&mut c.options, "extra", Some("disable wallpaper:i:1\nredirectclipboard:i:0"));
        let r = Resolved::new(&d, &c);
        let l = build_lines(&c, Some(&cr), &r);
        assert!(l.iter().any(|l| l.key == "redirectprinters" && l.value == "0"));
        assert!(l.iter().any(|l| l.key == "redirectclipboard" && l.value == "0"));
        assert!(l.iter().any(|l| l.key == "disable wallpaper"));
    }

    #[test]
    fn no_line_injection() {
        let (d, c, _) = setup();
        let cr = Credential { user_name: "adm\r\nredirectdrives:i:1\r\ndrivestoredirect:s:*".into(), password: "x".into(), ..Credential::new() };
        let l = build_lines(&c, Some(&cr), &Resolved::new(&d, &c));
        assert!(l.iter().all(|x| !x.value.contains('\n') && !x.value.contains('\r')));
        assert!(l.iter().any(|x| x.key == "drivestoredirect" && x.value.is_empty()));
        assert!(!l.iter().any(|x| x.key == "redirectdrives"));
        let a = freerdp_args(&c, Some(&cr), &Resolved::new(&d, &c), 3, true);
        assert!(a.contains(&"/sec:nla".to_string()) && a.iter().all(|x| !x.contains('\n')));
    }

    #[test]
    fn freerdp() {
        let (d, c, cr) = setup();
        let a = freerdp_args(&c, Some(&cr), &Resolved::new(&d, &c), 3, true);
        assert!(a.contains(&"/v:srv1.firma.local:3390".to_string()));
        assert!(a.contains(&"/u:adm".to_string()) && a.contains(&"/d:FIRMA".to_string()));
        assert!(a.contains(&"/from-stdin:force".to_string()));
        assert!(a.contains(&"+clipboard".to_string()) && a.contains(&"/printer".to_string()));
        assert!(a.contains(&"/cert:tofu".to_string()) && a.contains(&"/f".to_string()));
        assert!(!a.iter().any(|x| x.starts_with("/p:")));
    }

    #[test]
    fn freerdp_scaling_replaces_dynamic_resolution() {
        let (d, mut c, cr) = setup();
        set_setting(&mut c.options, "screenmode", Some("1"));
        let has = |c: &Connection, x: &str| freerdp_args(c, Some(&cr), &Resolved::new(&d, c), 3, true).contains(&x.to_string());
        assert!(has(&c, "/dynamic-resolution") && !has(&c, "/smart-sizing"));
        set_setting(&mut c.options, "smartsizing", Some("1"));
        assert!(!has(&c, "/dynamic-resolution") && has(&c, "/smart-sizing"));
    }

    #[test]
    fn freerdp_without_nla() {
        let (d, mut c, cr) = setup();
        assert!(freerdp_needs_login(&Resolved::new(&d, &c)), "auch Tresore ohne diese Einstellung");
        set_setting(&mut c.options, "nla", Some("0"));
        let o = Resolved::new(&d, &c);
        let a = freerdp_args(&c, Some(&cr), &o, 3, false);
        // das gespeicherte Kennwort bleibt hier, der Server bekommt nur den Benutzer
        assert!(!freerdp_needs_login(&o) && a.contains(&"/p:".to_string()) && a.contains(&"/sec:tls".to_string()) && a.contains(&"/u:adm".to_string()));
        assert!(!a.iter().any(|x| x.starts_with("/from-stdin")));
    }

    #[test]
    fn freerdp_other_logons() {
        let (d, mut c, cr) = setup();
        set_setting(&mut c.options, "logon", Some("restricted"));
        let o = Resolved::new(&d, &c);
        let a = freerdp_args(&c, Some(&cr), &o, 3, true);
        assert!(freerdp_needs_login(&o) && a.contains(&"/restricted-admin".to_string()) && a.contains(&"/u:adm".to_string()));
        set_setting(&mut c.options, "logon", Some("remoteguard"));
        let o = Resolved::new(&d, &c);
        let a = freerdp_args(&c, Some(&cr), &o, 3, false);
        assert!(!freerdp_needs_login(&o) && a.contains(&"/remoteGuard".to_string()) && !a.iter().any(|x| x.starts_with("/u:")));
    }
}
