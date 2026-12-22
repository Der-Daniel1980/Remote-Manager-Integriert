//! Kleines XML-DOM auf Basis von quick-xml sowie Lesen/Schreiben der Tresordaten im Format von .NET XmlSerializer.

use crate::model::*;
use quick_xml::events::Event;
use quick_xml::Reader;

#[derive(Debug, Default, Clone)]
pub struct Element {
    pub name: String,
    pub attrs: Vec<(String, String)>,
    pub children: Vec<Element>,
    pub text: String,
}

impl Element {
    pub fn attr(&self, name: &str) -> &str {
        self.attrs.iter().find(|(k, _)| k == name).map(|(_, v)| v.as_str()).unwrap_or("")
    }

    pub fn has_attr(&self, name: &str) -> bool {
        self.attrs.iter().any(|(k, _)| k == name)
    }

    pub fn child(&self, name: &str) -> Option<&Element> {
        self.children.iter().find(|c| c.name == name)
    }

    pub fn child_text(&self, name: &str) -> String {
        self.child(name).map(|c| c.text.clone()).unwrap_or_default()
    }

    pub fn children_named<'a>(&'a self, name: &'a str) -> impl Iterator<Item = &'a Element> + 'a {
        self.children.iter().filter(move |c| c.name == name)
    }

    /// Alle Nachfahren mit diesem Namen (Tiefensuche)
    pub fn descendants<'a>(&'a self, name: &str, out: &mut Vec<&'a Element>) {
        for c in &self.children {
            if c.name == name {
                out.push(c);
            }
            c.descendants(name, out);
        }
    }
}

fn local_name(s: &str) -> String {
    match s.rfind(':') {
        Some(i) => s[i + 1..].to_string(),
        None => s.to_string(),
    }
}

/// Parst ein XML-Dokument und liefert das Wurzelelement
pub fn parse(text: &str) -> Result<Element, String> {
    let mut reader = Reader::from_str(text);
    reader.config_mut().trim_text(false);
    let mut stack: Vec<Element> = vec![Element::default()];
    loop {
        match reader.read_event() {
            Ok(Event::Start(e)) => {
                if stack.len() > 64 {
                    return Err("XML zu tief verschachtelt".into());
                }
                stack.push(start_element(&e)?);
            }
            Ok(Event::Empty(e)) => {
                let el = start_element(&e)?;
                stack.last_mut().unwrap().children.push(el);
            }
            Ok(Event::End(_)) => {
                let el = stack.pop().ok_or("XML: unerwartetes Ende")?;
                stack.last_mut().ok_or("XML: unerwartetes Ende")?.children.push(el);
            }
            Ok(Event::Text(t)) => {
                // quick-xml liefert Text ohne Entitäten (die kommen als GeneralRef), Zeilenenden normalisiert
                stack.last_mut().unwrap().text.push_str(&t.xml10_content());
            }
            Ok(Event::GeneralRef(r)) => {
                let ch = match r.resolve_char_ref().map_err(|e| e.to_string())? {
                    Some(c) => c.to_string(),
                    None => match r.xml10_content().as_ref() {
                        "lt" => "<".into(),
                        "gt" => ">".into(),
                        "amp" => "&".into(),
                        "quot" => "\"".into(),
                        "apos" => "'".into(),
                        other => format!("&{other};"),
                    },
                };
                stack.last_mut().unwrap().text.push_str(&ch);
            }
            Ok(Event::CData(t)) => {
                stack.last_mut().unwrap().text.push_str(&t.xml10_content());
            }
            Ok(Event::Eof) => break,
            Ok(_) => {}
            Err(e) => return Err(format!("XML-Fehler an Position {}: {e}", reader.buffer_position())),
        }
    }
    let mut doc = stack.pop().ok_or("XML: leer")?;
    if !stack.is_empty() {
        return Err("XML: unvollständig".into());
    }
    doc.children.pop().ok_or_else(|| "XML: kein Wurzelelement".to_string())
}

fn start_element(e: &quick_xml::events::BytesStart) -> Result<Element, String> {
    let mut el = Element { name: local_name(e.name().as_ref()), ..Default::default() };
    for a in e.attributes() {
        let a = a.map_err(|e| e.to_string())?;
        let v = a.normalized_value(quick_xml::XmlVersion::Implicit1_0).map_err(|e| e.to_string())?;
        el.attrs.push((local_name(a.key.as_ref()), v.to_string()));
    }
    Ok(el)
}

/// Wie .NET: Zeilenumbruch und Tabulator als Zeichenreferenz (sonst macht der Parser in Attributen Leerzeichen daraus);
/// in XML 1.0 unzulässige Steuerzeichen werden weggelassen (sonst wäre der Tresor kein gültiges XML mehr).
pub fn escape(s: &str) -> String {
    let mut o = String::with_capacity(s.len());
    for c in s.chars() {
        match c {
            '&' => o.push_str("&amp;"),
            '<' => o.push_str("&lt;"),
            '>' => o.push_str("&gt;"),
            '"' => o.push_str("&quot;"),
            '\r' => o.push_str("&#xD;"),
            '\n' => o.push_str("&#xA;"),
            '\t' => o.push_str("&#x9;"),
            c if (c as u32) < 0x20 || c == '\u{fffe}' || c == '\u{ffff}' => {}
            _ => o.push(c),
        }
    }
    o
}

fn text_el(out: &mut String, name: &str, value: &str) {
    if value.is_empty() {
        out.push_str(&format!("<{name} />"));
    } else {
        out.push_str(&format!("<{name}>{}</{name}>", escape(value)));
    }
}

/// Zeitstempel: leer wird als „nie“ geschrieben (XmlSerializer kann kein leeres DateTime lesen)
fn time_el(out: &mut String, name: &str, value: &str) {
    text_el(out, name, if value.trim().is_empty() { NEVER } else { value });
}

fn settings_el(out: &mut String, name: &str, list: &[Setting]) {
    out.push_str(&format!("<{name}>"));
    for s in list {
        out.push_str(&format!("<Setting Key=\"{}\" Value=\"{}\" />", escape(&s.key), escape(&s.value)));
    }
    out.push_str(&format!("</{name}>"));
}

/// Wurzelelement des Tresorinhalts dieses Programms
pub const DATA_ROOT: &str = "RemoteManagerIntegriertData";
/// Wurzelelement des Tresorinhalts beim Remote Manager ohne RustDesk (nur für die Übernahme gelesen)
pub const REMOTE_MANAGER_DATA_ROOT: &str = "RemoteManagerData";
/// … und beim Remote Manager RustDesk, der den installierten Client startet (nur für die Übernahme gelesen)
pub const REMOTE_MANAGER_RUSTDESK_DATA_ROOT: &str = "RemoteManagerRustDeskData";

/// Tresorinhalt in derselben Struktur wie .NET XmlSerializer, mit eigenem Wurzelelement
pub fn write_vault_data(d: &VaultData) -> String {
    let mut o = String::from("<?xml version=\"1.0\" encoding=\"utf-8\"?>");
    o.push_str(&format!("<{DATA_ROOT} xmlns:xsi=\"http://www.w3.org/2001/XMLSchema-instance\" xmlns:xsd=\"http://www.w3.org/2001/XMLSchema\">"));
    o.push_str(&format!("<Version>{}</Version>", d.version));
    o.push_str("<Credentials>");
    for c in &d.credentials {
        o.push_str("<Credential>");
        text_el(&mut o, "Id", &c.id);
        text_el(&mut o, "Name", &c.name);
        text_el(&mut o, "UserName", &c.user_name);
        text_el(&mut o, "Domain", &c.domain);
        text_el(&mut o, "Password", &c.password);
        text_el(&mut o, "PrivateKey", &c.private_key);
        text_el(&mut o, "PublicKey", &c.public_key);
        text_el(&mut o, "KeyPassphrase", &c.key_passphrase);
        text_el(&mut o, "KeyFile", &c.key_file);
        text_el(&mut o, "Notes", &c.notes);
        time_el(&mut o, "Modified", &c.modified);
        // docs/PASSWORTMANAGER.md §1: am Ende, ältere Versionen ignorieren sie
        text_el(&mut o, "Source", &c.source);
        text_el(&mut o, "SourceId", &c.source_id);
        o.push_str("</Credential>");
    }
    o.push_str("</Credentials><Connections>");
    for c in &d.connections {
        o.push_str("<Connection>");
        text_el(&mut o, "Id", &c.id);
        text_el(&mut o, "Name", &c.name);
        text_el(&mut o, "Type", &c.kind);
        text_el(&mut o, "Group", &c.group);
        text_el(&mut o, "Host", &c.host);
        o.push_str(&format!("<Port>{}</Port>", c.port));
        text_el(&mut o, "CredentialId", &c.credential_id);
        text_el(&mut o, "Notes", &c.notes);
        settings_el(&mut o, "Options", &c.options);
        time_el(&mut o, "LastUsed", &c.last_used);
        time_el(&mut o, "Modified", &c.modified);
        if let Some(s) = &c.server {
            // was der RustDesk-Server beim letzten Abgleich meldete
            o.push_str(&format!("<Server Id=\"{}\" Guid=\"{}\" Name=\"{}\" Notes=\"{}\" />", escape(&s.id), escape(&s.guid), escape(&s.name), escape(&s.notes)));
        }
        o.push_str("</Connection>");
    }
    o.push_str("</Connections>");
    settings_el(&mut o, "RdpDefaults", &d.rdp_defaults);
    settings_el(&mut o, "SshDefaults", &d.ssh_defaults);
    text_el(&mut o, "DefaultRdpCredentialId", &d.default_rdp_credential_id);
    text_el(&mut o, "DefaultSshCredentialId", &d.default_ssh_credential_id);
    text_el(&mut o, "CredentialCleanup", &d.credential_cleanup);
    text_el(&mut o, "RdpLaunchMode", &d.rdp_launch_mode);
    o.push_str("<Folders>");
    for f in &d.folders {
        text_el(&mut o, "Folder", f);
    }
    o.push_str("</Folders><Deleted>");
    // Löschmarken älter als 180 Tage werden nicht mehr geschrieben
    let limit = chrono::Utc::now().timestamp_micros() - 180 * 24 * 3600 * 1_000_000;
    for t in d.deleted.iter().filter(|t| ts(&t.when) >= limit) {
        o.push_str(&format!("<Tombstone Id=\"{}\" When=\"{}\" />", escape(&t.id), escape(&t.when)));
    }
    o.push_str("</Deleted>");
    time_el(&mut o, "SettingsModified", &d.settings_modified);
    text_el(&mut o, "RustDeskServer", &d.rustdesk_server);
    text_el(&mut o, "RustDeskToken", &d.rustdesk_token);
    text_el(&mut o, "RustDeskAllowHttp", if d.rustdesk_allow_http { "1" } else { "" });
    text_el(&mut o, "RustDeskOff", if d.rustdesk_off { "1" } else { "" });
    text_el(&mut o, "RustDeskIdServer", &d.rustdesk_session.address);
    text_el(&mut o, "RustDeskRelayServer", &d.rustdesk_session.relay);
    text_el(&mut o, "RustDeskKey", &d.rustdesk_session.key);
    text_el(&mut o, "RustDeskAlwaysRelay", if d.rustdesk_session.always_relay { "1" } else { "" });
    o.push_str(&format!("</{DATA_ROOT}>"));
    o
}

fn read_settings(e: Option<&Element>) -> Vec<Setting> {
    e.map(|e| e.children_named("Setting").map(|s| Setting { key: s.attr("Key").into(), value: s.attr("Value").into() }).collect())
        .unwrap_or_default()
}

pub fn read_vault_data(text: &str) -> Result<VaultData, String> {
    read_vault_data_as(text, DATA_ROOT)
}

/// Tresorinhalt mit diesem Wurzelelement lesen
pub fn read_vault_data_as(text: &str, root_name: &str) -> Result<VaultData, String> {
    let root = parse(text)?;
    if root.name != root_name {
        return Err("Unbekannter Tresorinhalt".into());
    }
    let mut d = VaultData {
        version: root.child_text("Version").trim().parse().unwrap_or(1),
        rdp_defaults: read_settings(root.child("RdpDefaults")),
        ssh_defaults: read_settings(root.child("SshDefaults")),
        default_rdp_credential_id: root.child_text("DefaultRdpCredentialId"),
        default_ssh_credential_id: root.child_text("DefaultSshCredentialId"),
        credential_cleanup: root.child_text("CredentialCleanup"),
        rdp_launch_mode: root.child_text("RdpLaunchMode"),
        folders: root.child("Folders").map(|f| f.children_named("Folder").map(|e| e.text.clone()).filter(|t| !t.trim().is_empty()).collect()).unwrap_or_default(),
        deleted: root
            .child("Deleted")
            .map(|f| f.children_named("Tombstone").map(|e| Tombstone { id: e.attr("Id").into(), when: e.attr("When").into() }).collect())
            .unwrap_or_default(),
        settings_modified: root.child_text("SettingsModified"),
        rustdesk_server: root.child_text("RustDeskServer"),
        rustdesk_token: root.child_text("RustDeskToken"),
        rustdesk_allow_http: root.child_text("RustDeskAllowHttp").trim() == "1",
        rustdesk_off: root.child_text("RustDeskOff").trim() == "1",
        rustdesk_session: crate::session::SessionServer {
            address: root.child_text("RustDeskIdServer"),
            relay: root.child_text("RustDeskRelayServer"),
            key: root.child_text("RustDeskKey"),
            always_relay: root.child_text("RustDeskAlwaysRelay").trim() == "1",
        },
        ..Default::default()
    };
    if let Some(list) = root.child("Credentials") {
        for c in list.children_named("Credential") {
            d.credentials.push(Credential {
                id: c.child_text("Id"),
                name: c.child_text("Name"),
                user_name: c.child_text("UserName"),
                domain: c.child_text("Domain"),
                password: c.child_text("Password"),
                private_key: c.child_text("PrivateKey"),
                public_key: c.child_text("PublicKey"),
                key_passphrase: c.child_text("KeyPassphrase"),
                key_file: c.child_text("KeyFile"),
                notes: c.child_text("Notes"),
                modified: c.child_text("Modified"),
                source: c.child_text("Source").trim().to_string(),
                source_id: c.child_text("SourceId").trim().to_string(),
            });
        }
    }
    if let Some(list) = root.child("Connections") {
        for c in list.children_named("Connection") {
            d.connections.push(Connection {
                id: c.child_text("Id"),
                name: c.child_text("Name"),
                kind: c.child_text("Type"),
                group: c.child_text("Group"),
                host: c.child_text("Host"),
                port: c.child_text("Port").trim().parse().unwrap_or(0),
                credential_id: c.child_text("CredentialId"),
                notes: c.child_text("Notes"),
                options: read_settings(c.child("Options")),
                last_used: { let t = c.child_text("LastUsed"); if t.is_empty() { NEVER.into() } else { t } },
                modified: c.child_text("Modified"),
                server: c.child("Server").map(|s| ServerCopy { id: s.attr("Id").into(), guid: s.attr("Guid").into(), name: s.attr("Name").into(), notes: s.attr("Notes").into() }),
            });
        }
    }
    if d.credential_cleanup.is_empty() {
        d.credential_cleanup = CLEANUP_ON_EXIT.into();
    }
    if d.rdp_launch_mode.is_empty() {
        d.rdp_launch_mode = LAUNCH_DEFAULT_RDP.into();
    }
    Ok(d)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn roundtrip() {
        let mut d = VaultData::default();
        let mut c = Credential::new();
        c.name = "Ädmin <x> & \"y\"".into();
        c.password = "  pw mit Leerzeichen  ".into();
        c.private_key = "-----BEGIN-----\nAAAA\n-----END-----\n".into();
        d.credentials.push(c);
        let mut ext = Credential::new();
        ext.source = SOURCE_PASSBOLT.into();
        ext.source_id = "aaaaaaaa-bbbb-4ccc-8ddd-eeeeeeeeeeee".into();
        d.credentials.push(ext);
        let mut k = Connection::new(RDP);
        k.host = "srv".into();
        k.port = 3390;
        set_setting(&mut k.options, "printers", Some("0"));
        set_setting(&mut k.options, "extra", Some("disable wallpaper:i:1\nredirectclipboard:i:0\tx"));
        d.connections.push(k);
        let x = write_vault_data(&d);
        let r = read_vault_data(&x).unwrap();
        assert_eq!(r.credentials[0].name, "Ädmin <x> & \"y\"");
        assert_eq!(r.credentials[0].password, "  pw mit Leerzeichen  ");
        assert_eq!(r.credentials[0].private_key, "-----BEGIN-----\nAAAA\n-----END-----\n");
        assert_eq!((r.credentials[0].source.as_str(), r.credentials[0].source_id.as_str()), ("", ""));
        assert_eq!((r.credentials[1].source.as_str(), r.credentials[1].source_id.as_str()), (SOURCE_PASSBOLT, "aaaaaaaa-bbbb-4ccc-8ddd-eeeeeeeeeeee"));
        assert!(r.credentials[1].same_content(&d.credentials[1]) && !r.credentials[1].same_content(&Credential { source: String::new(), ..d.credentials[1].clone() }));
        assert_eq!(r.connections[0].port, 3390);
        assert_eq!(get_setting(&r.connections[0].options, "printers"), Some("0"));
        assert_eq!(r.connections[0].last_used, NEVER);
        assert_eq!(get_setting(&r.connections[0].options, "extra"), Some("disable wallpaper:i:1\nredirectclipboard:i:0\tx"), "mehrzeilige Attribute");
        assert!(!r.connections[0].modified.is_empty() && ts(&r.connections[0].modified) > 0, "Modified");
        let mut d2 = r.clone();
        d2.folders = vec!["Firma Muster / Domaincontroller".into()];
        d2.tombstone("abc");
        d2.settings_modified = now_utc();
        let r2 = read_vault_data(&write_vault_data(&d2)).unwrap();
        assert_eq!(r2.folders, d2.folders);
        assert_eq!(r2.deleted, d2.deleted);
        assert_eq!(r2.settings_modified, d2.settings_modified);
        // RustDesk: Herkunft der Verbindung, Serveradresse, Token
        assert!(r2.connections[0].server.is_none() && r2.rustdesk_token.is_empty() && !r2.rustdesk_allow_http);
        let mut k = Connection::new(RUSTDESK);
        k.host = "123456789".into();
        k.server = Some(ServerCopy { id: "123456789".into(), guid: "g-1".into(), name: "PC <1>".into(), notes: "Zeile 1\nZeile \"2\"".into() });
        d2.connections.push(k.clone());
        (d2.rustdesk_server, d2.rustdesk_token, d2.rustdesk_allow_http) = ("https://rd.example".into(), "rapi_&<x>".into(), true);
        assert_eq!(r2.rustdesk_session, Default::default());
        assert!(!r2.rustdesk_off, "ohne Angabe eingeschaltet");
        d2.rustdesk_off = true;
        d2.rustdesk_session = crate::session::SessionServer { address: "rd.example:21116".into(), relay: "relay.example".into(), key: "a&b=".into(), always_relay: true };
        let r3 = read_vault_data(&write_vault_data(&d2)).unwrap();
        assert_eq!(r3.connections[1].server, k.server);
        assert_eq!(r3.rustdesk_session, d2.rustdesk_session);
        assert!(r3.rustdesk_off);
        assert_eq!((r3.rustdesk_server.as_str(), r3.rustdesk_token.as_str(), r3.rustdesk_allow_http), ("https://rd.example", "rapi_&<x>", true));
        let deep = "<a>".repeat(200) + &"</a>".repeat(200);
        assert!(parse(&deep).is_err(), "Tiefenbegrenzung");
    }
}
