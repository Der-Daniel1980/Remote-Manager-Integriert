//! Verbindungen, Zugangsdaten und Ordner aus dem Tresor einer der beiden anderen Fassungen übernehmen (Remote Manager und
//! Remote Manager RustDesk). Deren Datei wird nur gelesen (`Vault::read_remote_manager`); die Programme führen danach getrennte
//! Tresore.

use crate::model::*;
use std::collections::HashSet;
use std::path::PathBuf;

/// Tresore der anderen Fassungen auf diesem Rechner (Name, Datei); die mit RustDesk-Verbindungen zuerst
pub fn found_files() -> Vec<(&'static str, PathBuf)> {
    let Some(dir) = dirs::config_dir() else { return Vec::new() };
    let places = if cfg!(windows) { ["RemoteManagerRustDesk", "RemoteManager"] } else { ["remote-manager-rustdesk", "remote-manager"] };
    ["Remote Manager RustDesk", "Remote Manager"].into_iter().zip(places).map(|(name, place)| (name, dir.join(place).join("vault.rmv"))).filter(|(_, p)| p.is_file()).collect()
}

pub fn default_file() -> Option<PathBuf> {
    found_files().into_iter().next().map(|(_, p)| p)
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Summary {
    pub connections: usize,
    pub credentials: usize,
    /// schon vorhandene Einträge (blieben unverändert)
    pub skipped: usize,
}

impl Summary {
    pub fn text(&self) -> String {
        let mut s = format!("{} Verbindung(en) und {} Zugangsdaten übernommen", self.connections, self.credentials);
        if self.skipped > 0 {
            s += &format!(", {} schon vorhandene ausgelassen", self.skipped);
        }
        s
    }
}

/// Inhalt von `source` in `data` übernehmen. Einträge, die es hier schon gibt (gleiche Kennung aus einer früheren Übernahme),
/// bleiben unverändert. `settings`: auch die Standard-Einstellungen für RDP und SSH.
pub fn take_over(data: &mut VaultData, source: VaultData, settings: bool) -> Summary {
    let mut sum = Summary::default();
    let have: HashSet<String> = data.credentials.iter().map(|c| c.id.clone()).chain(data.connections.iter().map(|c| c.id.clone())).collect();
    // Hier früher gelöschte Einträge kommen auf ausdrücklichen Wunsch zurück; ihre Änderungszeit muss dafür nach der
    // Löschmarke liegen, sonst verschwänden sie beim nächsten Abgleich wieder.
    let stamp = |data: &VaultData, id: &str, modified: &str| match data.deleted.iter().find(|t| t.id == id) {
        Some(t) if ts(&t.when) >= ts(modified) => now_after(&t.when),
        _ => modified.to_string(),
    };

    for mut c in source.credentials {
        if have.contains(&c.id) {
            sum.skipped += 1;
            continue;
        }
        c.modified = stamp(data, &c.id, &c.modified);
        data.credentials.push(c);
        sum.credentials += 1;
    }
    for mut c in source.connections {
        if have.contains(&c.id) {
            sum.skipped += 1;
            continue;
        }
        if !settings && c.credential_id == CRED_DEFAULT {
            // „Standard“ meint die Standard-Anmeldung des anderen Tresors – hier könnte eine andere eingestellt sein
            let def = if c.is_rdp() { &source.default_rdp_credential_id } else { &source.default_ssh_credential_id };
            let here = if c.is_rdp() { &data.default_rdp_credential_id } else { &data.default_ssh_credential_id };
            if def != here {
                c.credential_id = if data.credentials.iter().any(|k| &k.id == def) { def.clone() } else { CRED_NONE.into() };
            }
        }
        c.modified = stamp(data, &c.id, &c.modified);
        data.connections.push(c);
        sum.connections += 1;
    }
    for f in &source.folders {
        data.add_folder(f);
    }
    if settings {
        data.rdp_defaults = source.rdp_defaults;
        data.ssh_defaults = source.ssh_defaults;
        data.default_rdp_credential_id = source.default_rdp_credential_id;
        data.default_ssh_credential_id = source.default_ssh_credential_id;
        data.credential_cleanup = source.credential_cleanup;
        data.rdp_launch_mode = source.rdp_launch_mode;
        if !source.rustdesk_server.is_empty() {
            data.rustdesk_server = source.rustdesk_server;
            data.rustdesk_token = source.rustdesk_token;
            data.rustdesk_allow_http = source.rustdesk_allow_http;
        }
        data.settings_modified = now_after(&data.settings_modified);
        crate::options::upgrade(data);
    }
    data.fix_credential_refs();
    sum
}

#[cfg(test)]
mod tests {
    use super::*;

    fn source() -> (VaultData, String) {
        let mut s = VaultData::default();
        let mut k = Credential::new();
        k.name = "Admin".into();
        s.default_rdp_credential_id = k.id.clone();
        let mut a = Connection::new(RDP);
        a.name = "A".into();
        let mut b = Connection::new(SSH);
        b.name = "B".into();
        let id = k.id.clone();
        s.credentials.push(k);
        s.connections.extend([a, b]);
        s.folders.push("Kunden".into());
        set_setting(&mut s.rdp_defaults, "printers", Some("0"));
        s.rustdesk_server = "https://server.example".into();
        s.rustdesk_token = "T".into();
        (s, id)
    }

    #[test]
    fn connections_keep_their_login() {
        let (s, id) = source();
        let mut d = VaultData::default();
        let mine = Credential::new();
        d.default_rdp_credential_id = mine.id.clone();
        d.default_ssh_credential_id = mine.id.clone();
        d.credentials.push(mine.clone());
        let sum = take_over(&mut d, s.clone(), false);
        assert_eq!(sum, Summary { connections: 2, credentials: 1, skipped: 0 });
        assert_eq!(d.connections[0].credential_id, id, "ausdrücklich die Anmeldung, die dort Standard war");
        assert_eq!(d.connections[1].credential_id, CRED_NONE, "dort gab es keine – die hiesige gilt nicht einfach mit");
        assert_eq!((d.default_rdp_credential_id.as_str(), d.rustdesk_server.as_str()), (mine.id.as_str(), ""));
        assert!(get_setting(&d.rdp_defaults, "printers").is_none() && d.folders == ["Kunden"]);

        // erneut: nichts doppelt, eigene Änderungen bleiben
        d.connections[0].name = "Umbenannt".into();
        assert_eq!(take_over(&mut d, s, false), Summary { connections: 0, credentials: 0, skipped: 3 });
        assert_eq!((d.connections.len(), d.connections[0].name.as_str()), (2, "Umbenannt"));
    }

    #[test]
    fn with_settings_and_after_deletion() {
        let (s, id) = source();
        let mut d = VaultData::default();
        take_over(&mut d, s.clone(), true);
        assert_eq!((d.default_rdp_credential_id.as_str(), d.connections[0].credential_id.as_str()), (id.as_str(), CRED_DEFAULT));
        assert_eq!(get_setting(&d.rdp_defaults, "printers"), Some("0"));
        assert!(!d.settings_modified.is_empty());
        assert_eq!((d.rustdesk_server.as_str(), d.rustdesk_token.as_str()), ("https://server.example", "T"));
        // hier gelöscht, dann noch einmal übernommen: übersteht den nächsten Abgleich
        let gone = d.connections[0].id.clone();
        d.delete_connections(&[gone.clone()]);
        assert_eq!(take_over(&mut d, s, false).connections, 1);
        let merged = crate::merge::merge(&d, &d);
        assert!(merged.connections.iter().any(|c| c.id == gone));
    }
}
