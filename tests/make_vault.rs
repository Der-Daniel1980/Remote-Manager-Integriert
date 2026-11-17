//! Hilfe für Messungen: legt mit RM_MAKE_VAULT=<pfad> einen Test-Tresor mit Auto-Entsperren und Beispielverbindungen an.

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
    for i in 0..25 {
        let mut c = Connection::new(if i % 4 == 0 { SSH } else { RDP });
        c.name = format!("Server {i:02}");
        c.host = format!("192.0.2.{}", 10 + i);
        c.group = ["Berlin", "Hamburg", ""][i % 3].to_string();
        v.data.connections.push(c);
    }
    v.save().unwrap();
    v.set_auto_unlock(true).unwrap();
}
