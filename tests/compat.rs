//! Übernahme aus einem echten Tresor des Remote Managers ohne RustDesk. Läuft nur, wenn RM_COMPAT_VAULT und RM_COMPAT_PW
//! gesetzt sind (z. B. ein Test-Tresor, den dessen `tests/make_vault.rs` angelegt hat). Die Datei wird nur gelesen.

use rmcore::takeover;
use rmcore::vault::Vault;

#[test]
fn takes_over_a_remote_manager_vault() {
    let (Ok(path), Ok(pw)) = (std::env::var("RM_COMPAT_VAULT"), std::env::var("RM_COMPAT_PW")) else {
        eprintln!("übersprungen (RM_COMPAT_VAULT/RM_COMPAT_PW nicht gesetzt)");
        return;
    };
    let path = std::path::Path::new(&path);
    let before = (std::fs::read(path).unwrap(), std::fs::metadata(path).unwrap().modified().unwrap(), std::fs::read_dir(path.parent().unwrap()).unwrap().count());
    let source = Vault::read_remote_manager(path, &pw).expect("muss sich lesen lassen");
    assert!(!source.connections.is_empty());
    assert!(Vault::read_remote_manager(path, "falsch").is_err());
    assert!(Vault::unlock(path, &pw).is_err(), "nie als eigener Tresor öffnen – beim Speichern ginge er für den Remote Manager verloren");

    let dir = std::env::temp_dir().join(format!("rm-uebernahme-{}", rmcore::model::new_id()));
    let own = dir.join("vault.rmv");
    let mut v = Vault::create(&own, "Uebernahme-Test-1").unwrap();
    let sum = takeover::take_over(&mut v.data, source.clone(), true);
    println!("{}", sum.text());
    assert_eq!((sum.connections, sum.credentials, sum.skipped), (source.connections.len(), source.credentials.len(), 0));
    v.save().unwrap();
    let again = Vault::unlock(&own, "Uebernahme-Test-1").unwrap();
    assert_eq!(again.data.connections.len(), source.connections.len());
    for c in &source.connections {
        let x = again.data.connections.iter().find(|x| x.id == c.id).unwrap();
        assert_eq!((&x.name, &x.host, &x.kind, &x.credential_id, &x.group), (&c.name, &c.host, &c.kind, &c.credential_id, &c.group));
    }
    let _ = std::fs::remove_dir_all(&dir);
    let after = (std::fs::read(path).unwrap(), std::fs::metadata(path).unwrap().modified().unwrap(), std::fs::read_dir(path.parent().unwrap()).unwrap().count());
    assert!(before == after, "die Datei des Remote Managers darf sich nicht ändern");
}
