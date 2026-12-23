//! Zusammenführen zweier Tresorstände (lokal + Nextcloud) – Regeln siehe docs/SYNC.md §3.

use crate::model::*;
use std::collections::{HashMap, HashSet};

/// Neueste Löschmarke je Id aus beiden Seiten
fn merged_tombstones(a: &[Tombstone], b: &[Tombstone]) -> Vec<Tombstone> {
    let mut map: HashMap<String, Tombstone> = HashMap::new();
    for t in a.iter().chain(b.iter()) {
        match map.get(&t.id) {
            Some(cur) if ts(&cur.when) >= ts(&t.when) => {}
            _ => {
                map.insert(t.id.clone(), t.clone());
            }
        }
    }
    let mut v: Vec<Tombstone> = map.into_values().collect();
    v.sort_by(|x, y| x.id.cmp(&y.id));
    v
}

fn deleted_after(tombs: &[Tombstone], id: &str, modified: &str) -> bool {
    tombs.iter().any(|t| t.id == id && ts(&t.when) >= ts(modified))
}

/// Gemeinsame Logik für Verbindungen und Anmeldungen
fn merge_items<T: Clone>(
    local: &[T],
    remote: &[T],
    tombs: &[Tombstone],
    id: impl Fn(&T) -> &str,
    modified: impl Fn(&T) -> &str,
    combine: impl Fn(&T, &T) -> T,
) -> Vec<T> {
    let remote_by_id: HashMap<&str, &T> = remote.iter().map(|r| (id(r), r)).collect();
    let local_ids: HashSet<&str> = local.iter().map(|l| id(l)).collect();
    let mut out = Vec::new();
    for l in local {
        let item = match remote_by_id.get(id(l)) {
            Some(r) => combine(l, r),
            None => l.clone(),
        };
        if !deleted_after(tombs, id(&item), modified(&item)) {
            out.push(item);
        }
    }
    for r in remote {
        if !local_ids.contains(id(r)) && !deleted_after(tombs, id(r), modified(r)) {
            out.push(r.clone());
        }
    }
    out
}

/// Verweis auf eine Anmeldung bei gleichem Änderungszeitpunkt: Unterscheiden sich die Seiten, hat eine ihn nur auf
/// „Standard“ zurückgesetzt, weil die Anmeldung dort gelöscht war (das ändert `Modified` nicht). Der Verweis der anderen
/// Seite gilt weiter – gibt es die Anmeldung wirklich nicht mehr, setzt ihn `fix_credential_refs` am Ende zurück. Würde
/// jede Seite bei ihrem Stand bleiben, lüden zwei Rechner endlos gegenseitig hoch.
fn keep_ref(win: &mut String, other: &str) {
    if win.as_str() == CRED_DEFAULT && other != CRED_DEFAULT {
        *win = other.to_string();
    }
}

pub fn merge(local: &VaultData, remote: &VaultData) -> VaultData {
    let tombs = merged_tombstones(&local.deleted, &remote.deleted);
    let mut out = local.clone();

    out.connections = merge_items(
        &local.connections,
        &remote.connections,
        &tombs,
        |c| &c.id,
        |c| &c.modified,
        |l, r| {
            let (mut win, other) = if ts(&r.modified) > ts(&l.modified) { (r.clone(), l) } else { (l.clone(), r) };
            win.merge_password(other);
            if ts(&r.modified) == ts(&l.modified) {
                keep_ref(&mut win.credential_id, &r.credential_id);
            }
            if ts(&r.last_used) > ts(&win.last_used) {
                win.last_used = r.last_used.clone();
            }
            if ts(&l.last_used) > ts(&win.last_used) {
                win.last_used = l.last_used.clone();
            }
            win
        },
    );
    out.credentials = merge_items(&local.credentials, &remote.credentials, &tombs, |c| &c.id, |c| &c.modified, |l, r| {
        if ts(&r.modified) > ts(&l.modified) { r.clone() } else { l.clone() }
    });

    if ts(&remote.settings_modified) > ts(&local.settings_modified) {
        out.rdp_defaults = remote.rdp_defaults.clone();
        out.ssh_defaults = remote.ssh_defaults.clone();
        out.default_rdp_credential_id = remote.default_rdp_credential_id.clone();
        out.default_ssh_credential_id = remote.default_ssh_credential_id.clone();
        out.credential_cleanup = remote.credential_cleanup.clone();
        out.rdp_launch_mode = remote.rdp_launch_mode.clone();
        out.rustdesk_server = remote.rustdesk_server.clone();
        out.rustdesk_token = remote.rustdesk_token.clone();
        out.rustdesk_allow_http = remote.rustdesk_allow_http;
        out.rustdesk_off = remote.rustdesk_off;
        out.rustdesk_session = remote.rustdesk_session.clone();
        out.settings_modified = remote.settings_modified.clone();
    } else if ts(&remote.settings_modified) == ts(&local.settings_modified) {
        keep_ref(&mut out.default_rdp_credential_id, &remote.default_rdp_credential_id);
        keep_ref(&mut out.default_ssh_credential_id, &remote.default_ssh_credential_id);
    }

    let mut folders: Vec<String> = Vec::new();
    for f in local.folders.iter().chain(remote.folders.iter()) {
        let f = normalize_folder(f);
        if f.is_empty() || folders.contains(&f) {
            continue;
        }
        // Löschmarke folder:<Pfad> gilt, außer der Ordner wurde danach neu angelegt (folder+:<Pfad> neuer)
        let when = |id: String| tombs.iter().find(|t| t.id == id).map(|t| ts(&t.when));
        let deleted = match (when(format!("folder:{f}")), when(format!("folder+:{f}"))) {
            (Some(d), Some(c)) => c <= d,
            (Some(_), None) => true,
            _ => false,
        };
        if !deleted {
            folders.push(f);
        }
    }
    out.folders = folders;
    out.deleted = tombs;
    out.version = local.version.max(remote.version);
    out.fix_credential_refs();
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(s: &str) -> String {
        format!("2026-11-03T{s}.000000Z")
    }

    fn conn(id: &str, name: &str, modified: &str) -> Connection {
        let mut c = Connection::new(RDP);
        c.id = id.into();
        c.name = name.into();
        c.host = "h".into();
        c.modified = at(modified);
        c
    }

    /// Das RustDesk-Kennwort hat einen eigenen Zeitpunkt: Eine spätere Änderung an der Notiz holt ein entferntes nicht zurück
    #[test]
    fn a_removed_password_stays_away() {
        let mut d = VaultData::default();
        d.rustdesk_session.key = "KEY=".into();
        let mut c = conn("x", "Werkstatt", "10:00:00");
        (c.kind, c.host) = (RUSTDESK.into(), "700100200".into());
        c.set_rustdesk_password("KEY=", "altes");
        // so steht es auch in einem Tresor aus 0.12.0: ohne Vermerk
        let mut old = c.clone();
        old.options.truncate(1);
        old.options[0] = c.options.iter().find(|s| s.key == "rustdesk-password").unwrap().clone();
        let with = |c: Connection| VaultData { connections: vec![c], ..d.clone() };
        for before in [c, old] {
            for new in ["", "neues"] {
                let (mut a, mut b) = (before.clone(), before.clone());
                a.set_rustdesk_password("KEY=", new);
                a.modified = at("11:00:00");
                (b.notes, b.modified) = ("nur die Notiz".into(), at("12:00:00"));
                let (a, b) = (with(a), with(b));
                let (m, n) = (merge(&a, &b), merge(&b, &a));
                let x = &m.connections[0];
                assert!(d.rustdesk_password(x).unwrap_or_default() == new && x.notes == "nur die Notiz");
                assert_eq!(m.connections, n.connections, "auf beiden PCs dasselbe");
                assert!(ts(&x.modified) > ts(&at("12:00:00")), "frühere Versionen übernehmen den neueren Eintrag");
                // danach ist Ruhe
                for y in [&a, &b, &m] {
                    assert!(merge(&m, y).connections == m.connections && merge(y, &m).connections == m.connections);
                }
            }
        }
        // Den Schlüssel des Geräts kennt erst ein PC, am anderen wurde danach die Notiz geändert
        let mut a = conn("x", "Werkstatt", "10:00:00");
        (a.kind, a.host) = (RUSTDESK.into(), "700100200".into());
        a.set_rustdesk_password("KEY=", "eins");
        let mut b = a.clone();
        a.set_rustdesk_device_key("00ff");
        a.modified = at("11:00:00");
        (b.notes, b.modified) = ("nur die Notiz".into(), at("12:00:00"));
        let (a, b) = (with(a), with(b));
        let m = merge(&a, &b);
        assert!(m.connections[0].rustdesk_device_key() == "00ff" && m.connections[0].notes == "nur die Notiz" && m.connections == merge(&b, &a).connections);
        assert!(merge(&m, &b).connections == m.connections && merge(&a, &m).connections == m.connections);
        // Zwei PCs haben gleichzeitig verschiedene Schlüssel vermerkt: Es bleibt einer
        let (mut x, mut y) = (b.connections[0].clone(), b.connections[0].clone());
        x.set_rustdesk_device_key("aa");
        y.set_rustdesk_device_key("bb");
        let (x, y) = (with(x), with(y));
        let (m, n) = (merge(&x, &y), merge(&y, &x));
        assert!(m.connections[0].rustdesk_device_key() == "bb" && n.connections[0].rustdesk_device_key() == "bb");
        assert_eq!(merge(&m, &n).connections, merge(&n, &m).connections);
        // Mit 0.12.0 geändert, das den Vermerk nicht nachführt: Es gilt der neuere Eintrag
        let mut a = conn("x", "Werkstatt", "10:00:00");
        (a.kind, a.host) = (RUSTDESK.into(), "700100200".into());
        a.set_rustdesk_password("KEY=", "eins");
        let mut b = a.clone();
        b.options.iter_mut().find(|s| s.key == "rustdesk-password").unwrap().value = "700100200 KEY= zwei".into();
        b.modified = at("11:00:00");
        let m = merge(&with(a), &with(b));
        assert_eq!(d.rustdesk_password(&m.connections[0]), Some("zwei"));
    }

    #[test]
    fn rules() {
        let mut a = VaultData::default();
        let mut b = VaultData::default();
        // neu je Seite
        a.connections.push(conn("a1", "nur A", "10:00:00"));
        b.connections.push(conn("b1", "nur B", "10:00:00"));
        // beidseitig geändert: neuer gewinnt, LastUsed = max
        let mut x_a = conn("x", "alt", "10:00:00");
        x_a.last_used = at("12:00:00");
        let mut x_b = conn("x", "neu", "11:00:00");
        x_b.last_used = at("09:00:00");
        a.connections.push(x_a);
        b.connections.push(x_b);
        // Löschung (11:00) schlägt ältere Änderung (10:00)
        a.connections.push(conn("d1", "gelöscht", "10:00:00"));
        b.deleted.push(Tombstone { id: "d1".into(), when: at("11:00:00") });
        // neuere Änderung (12:00) schlägt ältere Löschung (11:00)
        b.connections.push(conn("d2", "wieder da", "12:00:00"));
        a.deleted.push(Tombstone { id: "d2".into(), when: at("11:00:00") });
        // Einstellungen nach SettingsModified
        a.settings_modified = at("08:00:00");
        a.credential_cleanup = CLEANUP_ON_EXIT.into();
        b.settings_modified = at("09:00:00");
        b.credential_cleanup = CLEANUP_KEEP.into();
        b.rustdesk_off = true;
        // Ordner: Vereinigung minus Löschmarken
        a.folders = vec!["Firma / DC".into(), "Alt".into()];
        b.folders = vec!["Firma / Fileserver".into()];
        b.deleted.push(Tombstone { id: "folder:Alt".into(), when: at("11:00:00") });
        // Verweis auf Anmeldung, die auf der anderen Seite gelöscht wurde
        let mut cred = Credential::new();
        cred.id = "c1".into();
        cred.modified = at("08:00:00");
        a.credentials.push(cred);
        a.connections[0].credential_id = "c1".into();
        b.deleted.push(Tombstone { id: "c1".into(), when: at("09:00:00") });

        let m = merge(&a, &b);
        let name = |id: &str| m.connections.iter().find(|c| c.id == id).map(|c| c.name.clone());
        assert_eq!(name("a1").as_deref(), Some("nur A"));
        assert_eq!(name("b1").as_deref(), Some("nur B"));
        assert_eq!(name("x").as_deref(), Some("neu"));
        assert_eq!(m.connections.iter().find(|c| c.id == "x").unwrap().last_used, at("12:00:00"));
        assert!(name("d1").is_none(), "Löschung gewinnt");
        assert_eq!(name("d2").as_deref(), Some("wieder da"), "neuere Änderung gewinnt");
        assert_eq!(m.credential_cleanup, CLEANUP_KEEP);
        assert!(m.rustdesk_off);
        assert_eq!(m.folders, vec!["Firma / DC".to_string(), "Firma / Fileserver".to_string()]);
        assert!(m.credentials.is_empty());
        assert_eq!(m.connections.iter().find(|c| c.id == "a1").unwrap().credential_id, CRED_DEFAULT, "Verweis repariert");
        // Reihenfolge: lokal zuerst, dann neue von entfernt
        assert_eq!(m.connections.first().unwrap().id, "a1");
        assert_eq!(m.connections.last().unwrap().id, "d2");
    }

    /// B löscht eine Anmeldung, A ändert sie danach noch: Sie bleibt, und beide Rechner müssen sich auf denselben Verweis
    /// einigen (früher blieb B bei „Standard“, und beide luden bei jedem Abgleich erneut hoch).
    #[test]
    fn revived_credential_converges() {
        use crate::sync::same_content;
        let mut base = VaultData { settings_modified: at("08:00:00"), ..Default::default() };
        let mut cred = Credential::new();
        cred.id = "c1".into();
        cred.modified = at("08:00:00");
        base.credentials.push(cred);
        base.connections.push(conn("x", "X", "08:00:00"));
        base.connections[0].credential_id = "c1".into();
        base.default_rdp_credential_id = "c1".into();
        for revived in [true, false] {
            let (mut a, mut b) = (base.clone(), base.clone());
            b.delete_credential("c1");
            if revived {
                a.credentials[0].password = "neu".into();
                a.credentials[0].modified = now_after(&b.deleted[0].when);
            }
            let mut server = b.clone();
            let mut uploads = 0;
            for _ in 0..4 {
                for side in [&mut a, &mut b] {
                    *side = merge(side, &server);
                    if !same_content(side, &server) {
                        server = side.clone();
                        uploads += 1;
                    }
                }
            }
            assert!(same_content(&a, &b), "beide Rechner haben denselben Stand");
            assert_eq!(uploads, usize::from(revived), "höchstens die eine echte Änderung wird hochgeladen");
            let want = if revived { "c1" } else { CRED_DEFAULT };
            assert_eq!(b.connections[0].credential_id, want);
            assert_eq!(b.default_rdp_credential_id, want);
        }
    }

    /// Der letzte Stand stammt von einem Rechner, dessen Uhr vorgeht: Umbenennen, Löschen und Neuanlegen von Ordnern
    /// müssen sich beim Zusammenführen trotzdem durchsetzen.
    #[test]
    fn folder_changes_survive_a_clock_ahead() {
        const AHEAD: &str = "2099-01-01T10:00:00.000000Z";
        let mut base = VaultData::default();
        let mut c = conn("x", "X", "08:00:00");
        c.group = "Alt".into();
        c.modified = AHEAD.into();
        base.connections.push(c);
        base.folders = vec!["Alt".into(), "Leer".into()];
        for f in &base.folders {
            base.deleted.push(Tombstone { id: format!("folder+:{f}"), when: AHEAD.into() });
        }
        let mut a = base.clone();
        a.rename_folder("Alt", "Neu");
        a.delete_folder("Leer").unwrap();
        for m in [merge(&a, &base), merge(&base, &a)] {
            assert_eq!(m.connections[0].group, "Neu");
            assert_eq!(m.all_folders(), vec!["Neu"]);
        }
        let mut again = a.clone();
        again.add_folder("Leer");
        for m in [merge(&again, &a), merge(&a, &again)] {
            assert!(m.folders.contains(&"Leer".to_string()), "nach dem Löschen neu angelegt");
        }
    }

    #[test]
    fn folders() {
        let mut d = VaultData::default();
        let mut c = Connection::new(RDP);
        c.group = "Firma Muster / Domaincontroller".into();
        d.connections.push(c);
        d.add_folder("Firma Muster/  Fileserver ");
        assert_eq!(d.all_folders(), vec!["Firma Muster", "Firma Muster / Domaincontroller", "Firma Muster / Fileserver"]);
        d.rename_folder("Firma Muster", "Kunden / Muster");
        assert_eq!(d.connections[0].group, "Kunden / Muster / Domaincontroller");
        assert!(d.all_folders().contains(&"Kunden / Muster / Fileserver".to_string()));
        assert!(d.deleted.iter().any(|t| t.id == "folder:Firma Muster"));
        assert!(d.delete_folder("Kunden / Muster").is_err(), "nicht leer");
        assert!(d.delete_folder("Kunden / Muster / Fileserver").is_ok());
        assert!(!d.all_folders().contains(&"Kunden / Muster / Fileserver".to_string()));
    }

    #[test]
    fn folder_recreated_after_delete() {
        // A löscht den leeren Ordner, B hat ihn noch → nach dem Abgleich weg
        let mut a = VaultData::default();
        a.add_folder("Leer");
        let mut b = a.clone();
        std::thread::sleep(std::time::Duration::from_millis(2));
        a.delete_folder("Leer").unwrap();
        let m = merge(&b, &a);
        assert!(!m.folders.contains(&"Leer".to_string()), "Löschung setzt sich durch");
        // danach auf B wieder angelegt → bleibt, obwohl A die alte Löschmarke noch hat
        b = m;
        std::thread::sleep(std::time::Duration::from_millis(2));
        b.add_folder("Leer");
        assert!(merge(&a, &b).folders.contains(&"Leer".to_string()));
        assert!(merge(&b, &a).folders.contains(&"Leer".to_string()));
        // und erneut gelöscht → wieder weg
        let mut c = merge(&a, &b);
        std::thread::sleep(std::time::Duration::from_millis(2));
        c.delete_folder("Leer").unwrap();
        assert!(!merge(&b, &c).folders.contains(&"Leer".to_string()));
    }
}
