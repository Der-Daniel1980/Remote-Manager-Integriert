//! Import aus mRemoteNG (confCons.xml): Verbindungen, Ordner, Benutzer/Domäne und SSH-Schlüsseldateien.
//! Kennwörter werden bewusst NICHT entschlüsselt – sie werden anschließend unter „Zugangsdaten“ eingetragen.

use crate::model::*;
use crate::options;
use crate::xml::{self, Element};
use std::path::{Path, PathBuf};

#[derive(Default, Debug)]
pub struct ImportResult {
    pub rdp: usize,
    pub ssh: usize,
    pub folders: usize,
    pub credentials_created: usize,
    pub credentials_reused: usize,
    pub duplicates: usize,
    pub without_password: usize,
    pub skipped: Vec<String>,
    pub notes: Vec<String>,
}

impl ImportResult {
    pub fn summary(&self) -> String {
        let mut s = format!("{} Verbindung(en) übernommen ({} RDP, {} SSH)", self.rdp + self.ssh, self.rdp, self.ssh);
        if self.folders > 0 {
            s += &format!(", {} Ordner", self.folders);
        }
        s += &format!(".\n{} Zugangsdaten angelegt", self.credentials_created);
        if self.credentials_reused > 0 {
            s += &format!(", {}× vorhandene wiederverwendet", self.credentials_reused);
        }
        s += ".";
        if self.duplicates > 0 {
            s += &format!("\n{} bereits vorhandene Verbindung(en) übersprungen.", self.duplicates);
        }
        if self.without_password > 0 {
            s += &format!("\n\n{} Verbindung(en) hatten in mRemoteNG ein Kennwort – bitte unter „Zugangsdaten“ eintragen.", self.without_password);
        }
        if !self.skipped.is_empty() {
            s += &format!("\n\nNicht übernommen:\n  {}", self.skipped.join("\n  "));
        }
        if !self.notes.is_empty() {
            s += &format!("\n\nHinweise:\n  {}", self.notes.join("\n  "));
        }
        s
    }
}

pub fn find_default_file() -> Option<PathBuf> {
    let base = dirs::config_dir()?;
    ["mRemoteNG Connection Manager", "mRemoteNG"].iter().map(|d| base.join(d).join("confCons.xml")).find(|p| p.exists())
}

pub struct MRemoteFile {
    root: Element,
    pub count_rdp: usize,
    pub count_ssh: usize,
    pub count_other: usize,
}

impl MRemoteFile {
    pub fn open(path: &Path) -> Result<MRemoteFile, String> {
        let text = std::fs::read_to_string(path).map_err(|e| e.to_string())?;
        let root = xml::parse(text.trim_start_matches('\u{feff}'))?;
        if root.name != "Connections" {
            return Err("Keine mRemoteNG-Verbindungsdatei (confCons.xml).".into());
        }
        if root.attr("FullFileEncryption").eq_ignore_ascii_case("true") {
            return Err("Die Datei ist in mRemoteNG vollständig verschlüsselt. Bitte dort „Gesamte Datei verschlüsseln“ abschalten bzw. ohne Vollverschlüsselung exportieren.".into());
        }
        let mut nodes = Vec::new();
        root.descendants("Node", &mut nodes);
        let (mut r, mut s, mut o) = (0, 0, 0);
        for n in nodes.iter().filter(|n| n.attr("Type") == "Connection") {
            match n.attr("Protocol") {
                "RDP" => r += 1,
                "SSH1" | "SSH2" => s += 1,
                _ => o += 1,
            }
        }
        Ok(MRemoteFile { root, count_rdp: r, count_ssh: s, count_other: o })
    }

    pub fn import_into(&self, d: &mut VaultData, take_rdp_settings: bool) -> ImportResult {
        let mut r = ImportResult::default();
        for n in self.root.children_named("Node") {
            walk(n, "", None, d, take_rdp_settings, &mut r);
        }
        r
    }
}

fn is_true(n: &Element, a: &str) -> bool {
    n.attr(a).eq_ignore_ascii_case("true")
}

fn inherited(n: &Element, parent: Option<&Element>, a: &str) -> String {
    match parent {
        Some(p) if is_true(n, &format!("Inherit{a}")) => p.attr(a).to_string(),
        _ => n.attr(a).to_string(),
    }
}

fn set_if_different(d: &VaultData, c: &mut Connection, key: &str, value: &str) {
    let def = options::default_value(d, &c.kind, key);
    set_setting(&mut c.options, key, if def != value { Some(value) } else { None });
}

fn walk(n: &Element, folder: &str, parent: Option<&Element>, d: &mut VaultData, take: bool, r: &mut ImportResult) {
    let name = n.attr("Name").to_string();
    if n.attr("Type") == "Container" {
        r.folders += 1;
        let sub = if folder.is_empty() { name } else { format!("{folder} / {name}") };
        for ch in n.children_named("Node") {
            walk(ch, &sub, Some(n), d, take, r);
        }
        return;
    }
    if n.attr("Type") != "Connection" {
        return;
    }
    let proto = n.attr("Protocol");
    let kind = match proto {
        "RDP" => RDP,
        "SSH1" | "SSH2" => SSH,
        _ => {
            r.skipped.push(format!("{name} ({proto})"));
            return;
        }
    };
    let mut c = Connection::new(kind);
    // Importierte Verbindungen nutzen nie automatisch die Standard-Zugangsdaten (Host könnte fremd sein)
    c.credential_id = CRED_NONE.into();
    c.name = crate::rdp::clean(&name);
    c.group = normalize_folder(folder);
    c.host = n.attr("Hostname").trim().to_string();
    c.notes = n.attr("Descr").to_string();
    if let Ok(p) = n.attr("Port").parse::<u16>() {
        if p != c.default_port() {
            c.port = p;
        }
    }
    if let Some(p) = host_problem(&c.host) {
        r.skipped.push(format!("{name} ({p})"));
        return;
    }
    if d.connections.iter().any(|x| x.kind == c.kind && x.name == c.name && x.host.eq_ignore_ascii_case(&c.host) && x.port == c.port) {
        r.duplicates += 1;
        return;
    }

    let user = inherited(n, parent, "Username");
    let domain = if kind == RDP { inherited(n, parent, "Domain") } else { String::new() };
    let mut key_file: Option<String> = None;
    if kind == SSH {
        // SSHOptions sind PuTTY-Parameter aus einer evtl. fremden Datei: nur bekannte, harmlose Schalter übernehmen,
        // niemals frei an ssh weiterreichen (sonst z. B. -oProxyCommand=… → Befehlsausführung beim Verbinden)
        let opts = crate::cmdline::split(n.attr("SSHOptions"));
        let mut ignored = Vec::new();
        let mut i = 0;
        while i < opts.len() {
            match opts[i].as_str() {
                "-i" if i + 1 < opts.len() => {
                    let k = &opts[i + 1];
                    // UNC-/Gerätepfade nie anfassen (Windows würde sich am fremden Server anmelden → NTLM-Hash)
                    if crate::paths::is_network_path(k) {
                        r.notes.push(format!("{name}: Schlüsselpfad im Netzwerk ({k}) nicht übernommen."));
                    } else {
                        key_file = Some(k.clone());
                    }
                    i += 1;
                }
                // Weiterleitungen geben dem Server Zugriff auf diesen PC. Das entscheidet nicht eine Datei, sondern der Benutzer
                "-A" => r.notes.push(format!("{name}: Agent-Weiterleitung (-A) nicht übernommen, bitte bei Bedarf in der Verbindung einschalten.")),
                "-X" => r.notes.push(format!("{name}: X11-Weiterleitung (-X) nicht übernommen, bitte bei Bedarf in der Verbindung einschalten.")),
                "-C" => set_if_different(d, &mut c, "compression", "1"),
                other => ignored.push(other.to_string()),
            }
            i += 1;
        }
        if !ignored.is_empty() {
            r.notes.push(format!("{name}: SSH-Optionen nicht übernommen (bitte bei Bedarf prüfen und selbst eintragen): {}", ignored.join(" ")));
        }
        if let Some(k) = key_file.clone() {
            if k.to_lowercase().ends_with(".ppk") {
                let openssh = &k[..k.len() - 4];
                if Path::new(openssh).exists() {
                    key_file = Some(openssh.to_string());
                } else {
                    r.notes.push(format!("{name}: PuTTY-Schlüssel {k} – bitte in PuTTYgen als OpenSSH-Schlüssel exportieren und unter „Zugangsdaten“ eintragen."));
                    key_file = None;
                }
            }
        }
    }
    if !user.is_empty() || key_file.is_some() {
        let id = find_or_create_credential(d, &user, &domain, key_file.as_deref(), r);
        let cred = d.find_credential(&id).cloned();
        c.credential_id = id;
        if key_file.is_none() && !n.attr("Password").is_empty() && cred.is_some_and(|cr| cr.password.is_empty()) {
            r.without_password += 1;
        }
    }

    if kind == RDP {
        if is_true(n, "ConnectToConsole") || is_true(n, "UseConsoleSession") {
            set_if_different(d, &mut c, "admin", "1");
        }
        if is_true(n, "UseRCG") {
            set_if_different(d, &mut c, "logon", "remoteguard");
        } else if is_true(n, "UseRestrictedAdmin") {
            set_if_different(d, &mut c, "logon", "restricted");
        }
        let gw = n.attr("RDGatewayHostname").trim();
        if matches!(n.attr("RDGatewayUsageMethod"), "Always" | "Detect") && !gw.is_empty() && host_problem(gw).is_none() {
            set_if_different(d, &mut c, "gateway", gw);
            r.notes.push(format!("{name}: RD-Gateway „{gw}“ übernommen – bitte prüfen, ob das Gateway vertrauenswürdig ist."));
        }
        if take {
            take_rdp_settings(n, d, &mut c);
        }
    }
    d.connections.push(c);
    if kind == RDP { r.rdp += 1 } else { r.ssh += 1 }
}

fn find_or_create_credential(d: &mut VaultData, user: &str, domain: &str, key_file: Option<&str>, r: &mut ImportResult) -> String {
    if let Some(e) = d.credentials.iter().find(|x| {
        x.password.is_empty()
            && x.user_name.eq_ignore_ascii_case(user)
            && x.domain.eq_ignore_ascii_case(domain)
            && match key_file {
                None => !x.has_key(),
                Some(k) => x.key_file.eq_ignore_ascii_case(k),
            }
    }) {
        r.credentials_reused += 1;
        return e.id.clone();
    }
    let mut cred = Credential { user_name: crate::rdp::clean(user), domain: crate::rdp::clean(domain), key_file: key_file.unwrap_or("").into(), ..Credential::new() };
    let mut base = if cred.rdp_user().is_empty() { "Anmeldung".to_string() } else { cred.rdp_user() };
    if key_file.is_some() {
        base += " (Schlüssel)";
    }
    let mut candidate = base.clone();
    let mut i = 2;
    while d.credentials.iter().any(|x| x.name == candidate) {
        candidate = format!("{base} ({i})");
        i += 1;
    }
    cred.name = candidate;
    let id = cred.id.clone();
    d.credentials.push(cred);
    r.credentials_created += 1;
    id
}

fn take_rdp_settings(n: &Element, d: &VaultData, c: &mut Connection) {
    for (attr, key) in [("RedirectClipboard", "clipboard"), ("RedirectPrinters", "printers"), ("RedirectSmartCards", "smartcards"), ("RedirectPorts", "comports"), ("RedirectAudioCapture", "mic")] {
        if n.has_attr(attr) {
            set_if_different(d, c, key, if is_true(n, attr) { "1" } else { "0" });
        }
    }
    let drives = n.attr("RedirectDiskDrives");
    if !drives.is_empty() {
        set_if_different(d, c, "drives", if drives == "None" || drives.eq_ignore_ascii_case("false") { "none" } else { "all" });
    }
    match n.attr("RedirectSound") {
        "BringToThisComputer" => set_if_different(d, c, "audio", "0"),
        "LeaveAtRemoteComputer" => set_if_different(d, c, "audio", "1"),
        "DoNotPlay" => set_if_different(d, c, "audio", "2"),
        _ => {}
    }
    let res = n.attr("Resolution");
    if res == "Fullscreen" {
        set_if_different(d, c, "screenmode", "2");
    } else if let Some(wh) = res.strip_prefix("Res") {
        set_if_different(d, c, "screenmode", "1");
        if options::find(RDP, "resolution").is_some_and(|o| o.values.contains(&wh)) {
            set_if_different(d, c, "resolution", wh);
        }
    } else if res == "SmartSize" {
        set_if_different(d, c, "smartsizing", "1");
    }
    match n.attr("RDPAuthenticationLevel") {
        // „NoAuth“ (ohne Warnung verbinden) wird bewusst NICHT übernommen – ein Import darf die Zertifikatsprüfung nie abschwächen
        "AuthRequired" => set_if_different(d, c, "authlevel", "1"),
        "WarnOnFailedAuth" => set_if_different(d, c, "authlevel", "2"),
        _ => {}
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn import_is_defensive() {
        let dir = std::env::temp_dir().join(format!("rm-import-{}", new_id()));
        std::fs::create_dir_all(&dir).unwrap();
        let f = dir.join("confCons.xml");
        std::fs::write(&f, concat!(
            "<?xml version=\"1.0\"?><mrng:Connections xmlns:mrng=\"http://mremoteng.org\" ConfVersion=\"2.8\">",
            "<Node Name=\"S\" Type=\"Connection\" Protocol=\"SSH2\" Hostname=\"srv\" Port=\"22\" Username=\"admin\" SSHOptions=\"-A -oProxyCommand=calc -i \\\\evil\\s\\k\" />",
            "<Node Name=\"NoUser\" Type=\"Connection\" Protocol=\"RDP\" Hostname=\"rdp1\" Port=\"3389\" RDPAuthenticationLevel=\"NoAuth\" />",
            "<Node Name=\"Evil\" Type=\"Connection\" Protocol=\"SSH2\" Hostname=\"-oProxyCommand=calc\" Port=\"22\" />",
            "<Node Name=\"Inj\" Type=\"Connection\" Protocol=\"RDP\" Hostname=\"srv&#13;&#10;drivestoredirect:s:*\" Port=\"3389\" />",
            "</mrng:Connections>")).unwrap();
        let mut d = VaultData::default();
        options::fill_factory_defaults(&mut d);
        // vorhandene Anmeldung MIT Kennwort darf nicht wiederverwendet werden
        d.credentials.push(Credential { user_name: "admin".into(), password: "geheim".into(), ..Credential::new() });
        let r = MRemoteFile::open(&f).unwrap().import_into(&mut d, true);
        let s = d.connections.iter().find(|c| c.name == "S").unwrap();
        assert!(get_setting(&s.options, "extra").is_none(), "keine freien ssh-Optionen");
        assert!(get_setting(&s.options, "agentfwd").is_none(), "Weiterleitung schaltet nur der Benutzer ein");
        assert!(r.notes.iter().any(|n| n.contains("Agent-Weiterleitung")));
        let cred = d.resolve_credential(s).unwrap();
        assert!(cred.password.is_empty() && cred.key_file.is_empty(), "kein vorhandenes Kennwort, kein UNC-Schlüssel");
        let nu = d.connections.iter().find(|c| c.name == "NoUser").unwrap();
        assert_eq!(nu.credential_id, CRED_NONE, "ohne Benutzer: nachfragen statt Standard");
        assert!(get_setting(&nu.options, "authlevel").is_none(), "NoAuth nicht übernommen");
        assert!(!d.connections.iter().any(|c| c.name == "Evil" || c.name == "Inj"), "ungültige Hosts übersprungen");
        assert_eq!(r.skipped.len(), 2);
        let _ = std::fs::remove_dir_all(dir);
    }
}
