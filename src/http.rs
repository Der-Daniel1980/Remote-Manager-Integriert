//! HTTP über das Programm `curl` (in Windows 10/11 und jedem Linux vorhanden; nutzt den Zertifikatsspeicher des Systems).
//! Proxy: gesetzte Umgebungsvariablen (`HTTPS_PROXY` …) wie bei curl üblich; sonst unter Windows der Proxy aus den
//! Internetoptionen (PAC-Datei, automatische Suche oder fester Eintrag) – den kennt curl nicht von selbst.
//! Adresse, Kopfzeilen und Zugangsdaten gehen über stdin an curl, nie über die Kommandozeile.

use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

/// Prozentkodierung eines Pfadsegments bzw. Formularwerts
pub fn enc(s: &str) -> String {
    s.bytes()
        .map(|b| match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'.' | b'_' | b'~' => (b as char).to_string(),
            _ => format!("%{b:02X}"),
        })
        .collect()
}

/// Formular `a=1&b=2` mit kodierten Werten
pub fn form(fields: &[(&str, &str)]) -> String {
    fields.iter().map(|(k, v)| format!("{k}={}", enc(v))).collect::<Vec<_>>().join("&")
}

pub struct Resp {
    pub status: u16,
    pub headers: Vec<(String, String)>,
    pub body: Vec<u8>,
}

impl Resp {
    pub fn header(&self, name: &str) -> Option<&str> {
        self.headers.iter().rev().find(|(k, _)| k.eq_ignore_ascii_case(name)).map(|(_, v)| v.as_str())
    }

    pub fn json(&self) -> Option<serde_json::Value> {
        serde_json::from_slice(&self.body).ok()
    }
}

fn curl_exe() -> PathBuf {
    if cfg!(windows) {
        let p = PathBuf::from(std::env::var("SystemRoot").unwrap_or_else(|_| "C:\\Windows".into())).join("System32\\curl.exe");
        if p.exists() {
            return p;
        }
    }
    PathBuf::from("curl")
}

/// Wert für die curl-Konfigurationsdatei (in Anführungszeichen, Steuerzeichen nicht erlaubt)
fn q(s: &str) -> Result<String, String> {
    if s.chars().any(|c| c.is_control()) {
        return Err("Unzulässiges Steuerzeichen in einer Anfrage".into());
    }
    Ok(format!("\"{}\"", s.replace('\\', "\\\\").replace('"', "\\\"")))
}

/// Ausnahmen vom Proxy für curl: immer der eigene Rechner, dazu die aus `no_proxy`/`NO_PROXY`. Die Angabe in der
/// curl-Konfiguration ersetzt die Umgebungsvariable – ohne sie hier zu übernehmen, bliebe sie wirkungslos.
fn no_proxy_list(env: Option<&str>) -> String {
    const LOCAL: &str = "127.0.0.1,localhost";
    match env.map(str::trim) {
        None | Some("") => LOCAL.into(),
        // „*“ (nie einen Proxy benutzen) versteht curl nur als einzigen Eintrag
        Some("*") => "*".into(),
        Some(list) => format!("{LOCAL},{}", list.replace(|c: char| c.is_control(), ",")),
    }
}

pub struct Request<'a> {
    pub method: &'a str,
    pub url: &'a str,
    pub auth: Option<(&'a str, &'a str)>,
    pub headers: Vec<(&'a str, String)>,
    pub body: Option<&'a [u8]>,
    pub form: Option<String>,
    /// Weiterleitungen folgen (nur https) – ausschließlich für Abrufe ohne Anmeldung gedacht
    pub follow_redirects: bool,
    /// Programmkennung statt der üblichen
    pub agent: Option<String>,
    /// Antwort in diese Datei schreiben; `Resp::body` bleibt dann leer
    pub file: Option<&'a Path>,
    pub max_bytes: u64,
    pub max_secs: u32,
    /// nur https, auch wenn die Adresse anderes sagt (http bleibt allein zum eigenen Rechner möglich)
    pub https_only: bool,
}

impl<'a> Request<'a> {
    pub fn new(method: &'a str, url: &'a str) -> Self {
        Request { method, url, auth: None, headers: Vec::new(), body: None, form: None, follow_redirects: false, agent: None, file: None, max_bytes: 64 * 1024 * 1024, max_secs: 120, https_only: false }
    }

    /// Anmeldung mit Zugriffstoken (`Authorization: Bearer …`)
    pub fn bearer(mut self, token: &str) -> Self {
        self.headers.push(("Authorization", format!("Bearer {token}")));
        self
    }
}

/// Fehlertext beginnt mit „nicht erreichbar“ – der Aufrufer setzt den Namen des Dienstes davor.
pub fn send(r: &Request) -> Result<Resp, String> {
    let dir = crate::paths::secret_dir().join(format!("curl-{}", crate::model::new_id()));
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    let res = send_in(r, &dir);
    for f in ["body.in", "body.out", "headers.out"] {
        crate::sshpkg::wipe_and_delete(&dir.join(f));
    }
    let _ = std::fs::remove_dir(&dir);
    res
}

fn send_in(r: &Request, dir: &Path) -> Result<Resp, String> {
    if r.https_only && !r.url.starts_with("https://") && !is_local_http(r.url) {
        return Err("Nur verschlüsselte Adressen (https) sind erlaubt".into());
    }
    let (body_in, head_out) = (dir.join("body.in"), dir.join("headers.out"));
    let body_out = r.file.map_or_else(|| dir.join("body.out"), Path::to_path_buf);
    let mut cfg = String::new();
    cfg += &format!("url = {}\nrequest = {}\n", q(r.url)?, q(r.method)?);
    // globoff: Klammern in Adressen (IPv6, vorab signierte Download-Adressen) wörtlich nehmen
    cfg += "silent\nshow-error\ngloboff\nconnect-timeout = 15\n";
    cfg += &format!("max-time = {}\nmax-filesize = {}\n", r.max_secs, r.max_bytes);
    cfg += if r.https_only && !is_local_http(r.url) { "proto = \"=https\"\ntlsv1.2\n" } else { "proto = \"=https,http\"\n" };
    cfg += &format!("user-agent = {}\n", q(r.agent.as_deref().unwrap_or("RemoteManagerIntegriert"))?);
    if r.max_secs > 120 {
        // lange Übertragung: aufgeben, sobald eine Minute lang fast nichts mehr kommt
        cfg += "speed-limit = 1000\nspeed-time = 60\n";
    }
    // wie curl: die kleingeschriebene Variable hat Vorrang, eine leere zählt nicht
    let no_proxy = ["no_proxy", "NO_PROXY"].iter().find_map(|k| std::env::var(k).ok().filter(|v| !v.is_empty()));
    cfg += &format!("noproxy = {}\n", q(&no_proxy_list(no_proxy.as_deref()))?);
    if cfg!(windows) {
        cfg += "ssl-revoke-best-effort\n";
        let env_proxy = std::env::var_os("HTTPS_PROXY").or_else(|| std::env::var_os("https_proxy")).is_some();
        let system = if env_proxy || is_local_http(r.url) { None } else { system_proxy_for(r.url) };
        if let Some(p) = &system {
            cfg += &format!("proxy = {}\n", q(p)?);
        }
        if env_proxy || system.is_some() {
            // Anmeldung am Firmen-Proxy mit dem Windows-Konto (Negotiate/NTLM), nur falls der Proxy danach fragt
            cfg += "proxy-anyauth\nproxy-user = \":\"\n";
        }
    }
    if r.follow_redirects {
        cfg += "location\nmax-redirs = 5\nproto-redir = \"=https\"\n";
    }
    if let Some((u, p)) = r.auth {
        cfg += &format!("user = {}\n", q(&format!("{u}:{p}"))?);
    }
    for (k, v) in &r.headers {
        cfg += &format!("header = {}\n", q(&format!("{k}: {v}"))?);
    }
    if let Some(b) = r.body {
        crate::sshpkg::write_user_only(&body_in, b).map_err(|e| e.to_string())?;
        cfg += &format!("data-binary = {}\n", q(&format!("@{}", body_in.display()))?);
    }
    if let Some(f) = &r.form {
        cfg += &format!("data = {}\n", q(f)?);
    }
    cfg += &format!("output = {}\ndump-header = {}\nwrite-out = \"%{{http_code}}\"\n", q(&body_out.display().to_string())?, q(&head_out.display().to_string())?);

    let mut cmd = Command::new(curl_exe());
    // -q als erstes Argument: keine .curlrc lesen (dort könnte z. B. „insecure“ die Zertifikatsprüfung abschalten)
    cmd.args(["-q", "-K", "-"]).stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::piped());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(crate::platform::CREATE_NO_WINDOW);
    }
    let mut child = cmd.spawn().map_err(|e| format!("nicht erreichbar: curl konnte nicht gestartet werden ({e})"))?;
    child.stdin.take().unwrap().write_all(cfg.as_bytes()).map_err(|e| e.to_string())?;
    let out = child.wait_with_output().map_err(|e| e.to_string())?;
    let status: u16 = String::from_utf8_lossy(&out.stdout).trim().parse().unwrap_or(0);
    if status == 0 {
        let err = String::from_utf8_lossy(&out.stderr).trim().to_string();
        return Err(if err.is_empty() { "nicht erreichbar".into() } else { format!("nicht erreichbar: {err}") });
    }
    if !out.status.success() {
        // Statuszeile kam an, die Übertragung brach aber ab – ein halber Inhalt ist kein Ergebnis
        let err = String::from_utf8_lossy(&out.stderr).trim().to_string();
        return Err(format!("nicht erreichbar: Übertragung abgebrochen ({err})"));
    }
    // letzter Header-Block (nach evtl. „100 Continue“ / Weiterleitungen)
    let head = std::fs::read_to_string(&head_out).unwrap_or_default();
    let last_block = head.replace("\r\n", "\n").split("\n\n").filter(|b| b.trim_start().starts_with("HTTP/")).last().unwrap_or("").to_string();
    let headers = last_block
        .lines()
        .skip(1)
        .filter_map(|l| l.split_once(':').map(|(k, v)| (k.trim().to_string(), v.trim().to_string())))
        .collect();
    // „max-filesize“ greift bei älteren curl-Fassungen nur, wenn der Server die Größe nennt
    if std::fs::metadata(&body_out).is_ok_and(|m| m.len() > r.max_bytes) {
        return Err("nicht erreichbar: Die Antwort ist zu groß".into());
    }
    let body = if r.file.is_some() { Vec::new() } else { std::fs::read(&body_out).unwrap_or_default() };
    Ok(Resp { status, headers, body })
}

/// Host einer Adresse (ohne Benutzer, Port, Klammern)
#[cfg_attr(not(windows), allow(dead_code))]
fn host_of(url: &str) -> String {
    let rest = url.split_once("://").map(|(_, r)| r).unwrap_or(url);
    let authority = rest.split(['/', '?', '#']).next().unwrap_or("");
    let authority = authority.rsplit_once('@').map(|(_, h)| h).unwrap_or(authority);
    let host = if let Some(v6) = authority.strip_prefix('[') { v6.split(']').next().unwrap_or("") } else { authority.split(':').next().unwrap_or("") };
    host.to_lowercase()
}

/// Steht der Host auf der Ausnahmeliste der Internetoptionen? „<local>“ = Namen ohne Punkt, sonst Muster mit „*“,
/// getrennt durch „;“, Leerzeichen oder Zeilenumbruch
pub fn proxy_bypassed(host: &str, list: &str) -> bool {
    fn wild(pat: &str, s: &str) -> bool {
        match pat.split_once('*') {
            None => pat == s,
            Some((head, tail)) => s.starts_with(head) && (0..=s.len() - head.len()).any(|i| s.is_char_boundary(head.len() + i) && wild(tail, &s[head.len() + i..])),
        }
    }
    let host = host.to_lowercase();
    list.split([';', ' ', '\t', '\r', '\n']).map(str::trim).filter(|p| !p.is_empty()).any(|p| {
        let p = p.to_lowercase();
        if p == "<local>" {
            !host.contains('.') && !host.contains(':')
        } else {
            let p = p.split_once("://").map(|(_, r)| r).unwrap_or(&p);
            wild(p, &host)
        }
    })
}

/// Erster passender Proxy aus einer WinHTTP-Liste („host:port;…“ oder „http=…;https=…“) als Adresse für curl
pub fn pick_proxy(list: &str, https: bool) -> Option<String> {
    let entries: Vec<&str> = list.split([';', ' ']).map(str::trim).filter(|e| !e.is_empty()).collect();
    let wanted = if https { "https=" } else { "http=" };
    let chosen = entries
        .iter()
        .find_map(|e| e.strip_prefix(wanted))
        .or_else(|| entries.iter().find(|e| !e.contains('=')).copied())
        .or_else(|| entries.iter().find_map(|e| e.strip_prefix("http=")))?;
    let chosen = chosen.trim_start_matches("http://").trim_end_matches('/');
    (!chosen.is_empty() && !chosen.eq_ignore_ascii_case("direct")).then(|| format!("http://{chosen}"))
}

/// Proxy für eine Adresse nach den Windows-Einstellungen (je Host 5 Minuten gemerkt – die PAC-Auswertung kostet Zeit)
#[cfg(windows)]
pub fn system_proxy_for(url: &str) -> Option<String> {
    use std::collections::HashMap;
    use std::sync::Mutex;
    use std::time::{Duration, Instant};
    static CACHE: Mutex<Option<HashMap<String, (Instant, Option<String>)>>> = Mutex::new(None);
    let host = host_of(url);
    if host.is_empty() {
        return None;
    }
    if let Some((at, p)) = CACHE.lock().ok().and_then(|c| c.as_ref().and_then(|m| m.get(&host).cloned())) {
        if at.elapsed() < Duration::from_secs(300) {
            return p;
        }
    }
    let found = crate::platform::system_proxy(url).and_then(|(list, bypass)| if proxy_bypassed(&host, &bypass) { None } else { pick_proxy(&list, url.starts_with("https:")) });
    if let Ok(mut c) = CACHE.lock() {
        c.get_or_insert_with(HashMap::new).insert(host, (Instant::now(), found.clone()));
    }
    found
}

/// Unter Linux gelten die Proxy-Umgebungsvariablen (curl liest sie selbst)
#[cfg(not(windows))]
pub fn system_proxy_for(_url: &str) -> Option<String> {
    None
}

/// Unverschlüsseltes http ist nur zum eigenen Rechner erlaubt (Tests): Host genau „127.0.0.1“ oder „localhost“.
/// Ein bloßer Vergleich des Anfangs ließe auch „http://localhost.fremd.example“ oder „http://localhost:1@fremd.example“ durch.
pub fn is_local_http(url: &str) -> bool {
    let Some(rest) = url.strip_prefix("http://") else { return false };
    let authority = rest.split(['/', '?', '#']).next().unwrap_or("");
    let (host, port) = authority.split_once(':').unwrap_or((authority, ""));
    (host == "127.0.0.1" || host == "localhost") && port.chars().all(|c| c.is_ascii_digit())
}

/// Anmeldeadressen kommen vom Server: nur https, http ausschließlich für localhost
pub fn check_login_url(url: &str) -> Result<(), String> {
    if url.starts_with("https://") || is_local_http(url) { Ok(()) } else { Err("Ungültige Anmeldeadresse".into()) }
}

/// Adresse im Standardbrowser öffnen (nur https; http ausschließlich für localhost).
/// Wartet unter Linux bis zu 3 s auf eine Fehlermeldung, deshalb nicht aus der Oberfläche heraus aufrufen.
pub fn open_browser(url: &str) -> Result<(), String> {
    check_login_url(url)?;
    #[cfg(windows)]
    return Command::new("rundll32.exe").args(["url.dll,FileProtocolHandler", url]).spawn().map(|_| ()).map_err(|e| format!("Browser konnte nicht geöffnet werden: {e}"));
    #[cfg(not(windows))]
    crate::platform::xdg_open(url.as_ref(), std::time::Duration::from_secs(3)).map_err(|e| format!("Browser konnte nicht geöffnet werden: {e}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn quoting_and_encoding() {
        assert!(q("a\"b\\c").unwrap() == "\"a\\\"b\\\\c\"" && q("a\nb").is_err());
        assert_eq!(enc("Mein Tresor.rmv"), "Mein%20Tresor.rmv");
        assert_eq!(form(&[("a", "1 2"), ("b", "x&y=z")]), "a=1%202&b=x%26y%3Dz");
        assert!(is_local_http("http://127.0.0.1:18555/x") && is_local_http("http://localhost") && is_local_http("http://localhost:8080?a=1"));
        // Ausnahmen vom Proxy
        assert_eq!(no_proxy_list(None), "127.0.0.1,localhost");
        assert_eq!(no_proxy_list(Some(" ")), "127.0.0.1,localhost");
        assert_eq!(no_proxy_list(Some("cloud.example,.intern.example")), "127.0.0.1,localhost,cloud.example,.intern.example");
        assert_eq!(no_proxy_list(Some("*")), "*");
        // Proxy aus den Windows-Einstellungen
        assert_eq!(pick_proxy("proxy.firma.example:9090", true).as_deref(), Some("http://proxy.firma.example:9090"));
        assert_eq!(pick_proxy("http=p1:80;https=p2:8443", true).as_deref(), Some("http://p2:8443"));
        assert_eq!(pick_proxy("http=p1:80;https=p2:8443", false).as_deref(), Some("http://p1:80"));
        assert_eq!(pick_proxy("ftp=f:21;http=p1:80", true).as_deref(), Some("http://p1:80"));
        assert_eq!(pick_proxy("p1:80; p2:80", true).as_deref(), Some("http://p1:80"));
        assert_eq!(pick_proxy("", true), None);
        assert_eq!(host_of("https://user:pw@NC.Example.de:443/remote.php?x"), "nc.example.de");
        assert_eq!(host_of("https://[fe80::1]:8443/"), "fe80::1");
        assert!(proxy_bypassed("intranet", "<local>") && !proxy_bypassed("nc.example.de", "<local>"));
        assert!(proxy_bypassed("srv.firma.example", "*.firma.example;<local>") && proxy_bypassed("10.1.2.3", "10.*") && !proxy_bypassed("nc.example.de", "*.firma.example;10.*"));
        assert!(proxy_bypassed("graph.microsoft.com", "https://graph.microsoft.com") && proxy_bypassed("a.b", "*"));
        assert!(check_login_url("https://nc.example.de/login").is_ok() && check_login_url("http://127.0.0.1:18555/x").is_ok());
        for bad in ["http://nc.example.de/login", "file:///etc/passwd", "javascript:alert(1)", ""] {
            assert!(check_login_url(bad).is_err() && open_browser(bad).is_err(), "{bad}");
        }
        for bad in ["http://localhost.fremd.example", "http://127.0.0.1.fremd.example/", "http://localhost:1@fremd.example/", "http://localhost@fremd.example", "https://localhost", "http://fremd.example"] {
            assert!(!is_local_http(bad), "{bad}");
        }
    }
}
