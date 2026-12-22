//! `NO_PROXY` gilt auch neben den festen Ausnahmen: Der Aufruf geht direkt zum Ziel, obwohl ein (toter) Proxy gesetzt ist.

use rmcore::http::{self, Request};
use std::io::{Read, Write};
use std::net::TcpListener;

#[test]
fn no_proxy_is_respected() {
    // 127.0.0.2 ist der eigene Rechner, steht aber nicht unter den festen Ausnahmen
    let Ok(listener) = TcpListener::bind("127.0.0.2:0") else {
        eprintln!("übersprungen: 127.0.0.2 nicht verfügbar");
        return;
    };
    let url = format!("http://{}/", listener.local_addr().unwrap());
    std::thread::spawn(move || {
        for mut s in listener.incoming().flatten() {
            let _ = s.read(&mut [0; 4096]);
            let _ = s.write_all(b"HTTP/1.1 204 No Content\r\nConnection: close\r\n\r\n");
        }
    });
    // SAFETY: einziger Test in dieser Datei, also kein anderer Thread, der gleichzeitig die Umgebung liest
    unsafe {
        for k in ["http_proxy", "HTTPS_PROXY"] {
            std::env::set_var(k, "http://127.0.0.1:9");
        }
        std::env::remove_var("no_proxy");
        std::env::remove_var("NO_PROXY");
    }
    assert!(http::send(&Request::new("GET", &url)).is_err(), "ohne Ausnahme über den toten Proxy");
    // SAFETY: siehe oben
    unsafe { std::env::set_var("NO_PROXY", "cloud.example,127.0.0.2") };
    assert_eq!(http::send(&Request::new("GET", &url)).expect("direkt").status, 204);
}
