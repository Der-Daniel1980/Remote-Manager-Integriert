//! Nur von Hand, mit Netz: `RM_PROXY_LIVE=https://nc.example.de cargo test --test proxy_live -- --nocapture`
//! Ruft `<adresse>/status.php` so ab wie ein normal gestartetes Programm: ohne Proxy-Umgebungsvariablen – der Proxy kommt
//! dann aus den Windows-Einstellungen (PAC-Datei, automatische Suche oder fester Eintrag). In einem Firmennetz, das nur
//! über einen Proxy hinauslässt, lief das vor dieser Ermittlung direkt in eine Zeitüberschreitung.

use rmcore::http::{self, Request};

#[test]
fn reaches_server_like_a_normal_program() {
    let Ok(base) = std::env::var("RM_PROXY_LIVE") else {
        eprintln!("RM_PROXY_LIVE nicht gesetzt – übersprungen");
        return;
    };
    // SAFETY: einziger Test in diesem Programm, noch keine weiteren Threads
    for v in ["HTTPS_PROXY", "https_proxy", "HTTP_PROXY", "http_proxy", "ALL_PROXY", "all_proxy", "NO_PROXY", "no_proxy"] {
        unsafe { std::env::remove_var(v) };
    }
    let url = format!("{}/status.php", base.trim_end_matches('/'));
    println!("Proxy nach den Systemeinstellungen: {:?}", http::system_proxy_for(&url));
    let started = std::time::Instant::now();
    let r = http::send(&Request::new("GET", &url)).unwrap_or_else(|e| panic!("nicht erreichbar: {e}"));
    println!("HTTP {} nach {:.1} s", r.status, started.elapsed().as_secs_f32());
    assert_eq!(r.status, 200);
    assert!(String::from_utf8_lossy(&r.body).contains("installed"), "Antwort ist kein Nextcloud-Status");
}
