//! Hilfe für Messungen und Bildschirmfotos: legt mit RM_MAKE_VAULT=<pfad> einen Test-Tresor mit Auto-Entsperren und
//! erfundenen Beispieldaten an (Ordner mit Unterordnern, Anmeldungen, Notizen, „Zuletzt verbunden“).

use rmcore::model::*;
use rmcore::vault::Vault;

#[test]
fn make_vault() {
    let Ok(path) = std::env::var("RM_MAKE_VAULT") else {
        return;
    };
    let p = std::path::Path::new(&path);
    let _ = std::fs::remove_file(p);
    let mut v = Vault::create(p, "Messung-Wegwerf-1").unwrap();
    // eigener Testserver (kern/test): „Adresse Schlüssel“
    if let Some((address, key)) = std::env::var("RM_MAKE_VAULT_SERVER").ok().as_deref().and_then(|s| s.split_once(' ')) {
        v.data.rustdesk_session = rmcore::session::SessionServer { address: address.into(), relay: address.into(), key: key.into(), always_relay: false };
    }

    // leerer Tresor für das Bild des ersten Starts
    if std::env::var_os("RM_MAKE_VAULT_EMPTY").is_some() {
        v.set_auto_unlock(true).unwrap();
        return;
    }

    let mut cred = |name: &str, user: &str, domain: &str, key: bool| {
        let mut c = Credential::new();
        c.name = name.into();
        c.user_name = user.into();
        c.domain = domain.into();
        c.password = if key { String::new() } else { "nur-ein-Beispiel".into() };
        c.key_file = if key { "~/.ssh/id_ed25519".into() } else { String::new() };
        let id = c.id.clone();
        v.data.credentials.push(c);
        id
    };
    let admin = cred("Domänen-Admin", "adm.beispiel", "MUSTER", false);
    let user = cred("Mein Konto", "m.mustermann", "MUSTER", false);
    let root = cred("Linux root (Schlüssel)", "root", "", true);
    let kunde = cred("Kunde Nordwind", "support@nordwind.example", "", false);
    v.data.default_rdp_credential_id = user.clone();
    v.data.default_ssh_credential_id = root.clone();

    let rows: [(&str, &str, &str, &str, u16, &str, &str, i64); 19] = [
        ("DC01 – Domänencontroller", RDP, "Zentrale / Server", "dc01.muster.example", 0, &admin, "Active Directory, DNS", 1),
        ("DC02 – Domänencontroller", RDP, "Zentrale / Server", "dc02.muster.example", 0, &admin, "", 26),
        ("FS01 – Dateiserver", RDP, "Zentrale / Server", "fs01.muster.example", 0, "", "Freigaben Abteilungen", 3),
        ("SQL01 – Datenbank", RDP, "Zentrale / Server", "sql01.muster.example", 0, &admin, "Wartungsfenster: sonntags 6–8 Uhr", 50),
        ("PRINT01 – Druckserver", RDP, "Zentrale / Server", "print01.muster.example", 0, "", "", 200),
        ("Terminalserver 1", RDP, "Zentrale / Terminalserver", "ts01.muster.example", 3390, "", "", 0),
        ("Terminalserver 2", RDP, "Zentrale / Terminalserver", "ts02.muster.example", 3390, "", "", 7),
        ("web01 – Webserver", SSH, "Zentrale / Linux", "web01.muster.example", 0, "", "nginx, Zertifikate über certbot", 2),
        ("db01 – PostgreSQL", SSH, "Zentrale / Linux", "db01.muster.example", 0, "", "", 12),
        ("backup01", SSH, "Zentrale / Linux", "192.0.2.40", 2222, "", "Borg-Repository", 90),
        ("Standort Nord – Server", RDP, "Standorte / Nord", "192.0.2.110", 0, &admin, "", 30),
        ("Standort Nord – Firewall", SSH, "Standorte / Nord", "192.0.2.1", 0, "", "nur aus dem Verwaltungsnetz", 400),
        ("Standort Süd – Server", RDP, "Standorte / Süd", "192.0.2.210", 0, &admin, "", 0),
        ("Nordwind – Warenwirtschaft", RDP, "Kunden / Nordwind", "erp.nordwind.example", 0, &kunde, "Ansprechpartner: Herr Beispiel", 5),
        ("Nordwind – Gateway", SSH, "Kunden / Nordwind", "gw.nordwind.example", 0, CRED_NONE, "", 0),
        ("Empfang – Infotafel", RUSTDESK, "Zentrale / Arbeitsplätze", "100200305", 0, "", "startet nachts neu", 4),
        ("Notebook Außendienst", RUSTDESK, "Zentrale / Arbeitsplätze", "123456789", 0, "", "", 28),
        ("Nordwind – Kasse", RUSTDESK, "Kunden / Nordwind", "987654321", 0, "", "", 0),
        ("Testrechner", RDP, "", "192.0.2.77", 0, "", "", 0),
    ];
    for (name, kind, group, host, port, cred, notes, hours_ago) in rows {
        let mut c = Connection::new(kind);
        c.name = name.into();
        c.group = group.into();
        c.host = host.into();
        c.port = port;
        c.credential_id = cred.to_string();
        c.notes = notes.into();
        if hours_ago > 0 {
            c.last_used = (chrono::Local::now() - chrono::Duration::hours(hours_ago)).format("%Y-%m-%dT%H:%M:%S%.6f%:z").to_string();
        }
        v.data.connections.push(c);
    }
    // für Bildschirmfotos der Geräteliste: Simulator tools/mock_rustdesk.py auf diesem Rechner
    if let Ok(url) = std::env::var("RM_MAKE_VAULT_RUSTDESK") {
        assert!(url.starts_with("http://127.0.0.1:"), "nur der Simulator");
        v.data.rustdesk_server = url;
        v.data.rustdesk_token = "rapi_nur-ein-test".into();
    }
    // für eingebaute Sitzungen: Datei mit den Angaben des Testaufbaus (kern/test), wie sie auch das Sitzungsfenster bekommt
    if let Ok(file) = std::env::var("RM_MAKE_VAULT_SESSION") {
        let p = rmcore::session::Params::from_json(&std::fs::read_to_string(file).unwrap()).unwrap();
        let mut c = Connection::new(RUSTDESK);
        c.name = p.name;
        c.host = p.id;
        v.data.rustdesk_session = p.server;
        v.data.connections.push(c);
    }
    // eigener RDP-Testserver auf diesem Rechner: „Port Benutzer Kennwort“
    if let Ok(t) = std::env::var("RM_MAKE_VAULT_RDP") {
        let mut t = t.splitn(3, ' ');
        let mut c = Connection::new(RDP);
        let mut cr = Credential::new();
        c.name = "RDP-Testserver".into();
        c.host = "127.0.0.1".into();
        c.port = t.next().unwrap().parse().unwrap();
        cr.name = "Testkonto".into();
        cr.user_name = t.next().unwrap().into();
        cr.password = t.next().unwrap().into();
        c.credential_id = cr.id.clone();
        v.data.credentials.push(cr);
        v.data.connections.push(c);
    }
    v.data.add_folder("Kunden / Südwind");
    v.save().unwrap();
    v.set_auto_unlock(true).unwrap();
}
