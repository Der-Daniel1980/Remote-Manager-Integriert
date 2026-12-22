//! Nextcloud-Anbindung (docs/SYNC.md §4): Konfiguration je Tresor, App-Passwort im Systemspeicher,
//! WebDAV (GET/PUT/MKCOL/PROPFIND mit ETag) und Login Flow v2. HTTP läuft über `curl` (siehe http.rs).

use crate::remote::Remote;
use crate::secrets::{self, Kind};
use crate::xml;
use std::path::{Path, PathBuf};

pub use crate::http::{open_browser, Request, Resp};
pub use crate::remote::PutResult;

pub const DEFAULT_REMOTE_PATH: &str = "RemoteManagerIntegriert/vault-integriert.rmv";

#[derive(Clone, Debug, Default)]
pub struct Config {
    pub server: String,
    pub user: String,
    pub remote_path: String,
    pub etag: String,
    pub pending: bool,
}

fn config_file(vault: &Path) -> PathBuf {
    let (id, _) = crate::vault::path_id(vault);
    crate::paths::local_dir().join(format!("nextcloud-{id}.xml"))
}

impl Config {
    pub fn load(vault: &Path) -> Option<Config> {
        let text = std::fs::read_to_string(config_file(vault)).ok()?;
        let root = xml::parse(text.trim_start_matches('\u{feff}')).ok()?;
        if root.name != "NextcloudConfig" {
            return None;
        }
        let c = Config {
            server: root.child_text("Server"),
            user: root.child_text("User"),
            remote_path: root.child_text("RemotePath"),
            etag: root.child_text("ETag"),
            pending: root.child_text("Pending").trim() == "true",
        };
        (!c.server.is_empty() && !c.user.is_empty()).then_some(c)
    }

    pub fn save(&self, vault: &Path) -> std::io::Result<()> {
        let text = format!(
            "<?xml version=\"1.0\" encoding=\"utf-8\"?>\r\n<NextcloudConfig>\r\n  <Server>{}</Server>\r\n  <User>{}</User>\r\n  <RemotePath>{}</RemotePath>\r\n  <ETag>{}</ETag>\r\n  <Pending>{}</Pending>\r\n</NextcloudConfig>\r\n",
            xml::escape(&self.server),
            xml::escape(&self.user),
            xml::escape(&self.remote_path),
            xml::escape(&self.etag),
            self.pending
        );
        crate::paths::write_replace(&config_file(vault), &text)
    }

    pub fn remove(vault: &Path) {
        let _ = std::fs::remove_file(config_file(vault));
        clear_password(vault);
    }

    pub fn file_url(&self) -> String {
        let path: Vec<String> = self.remote_path.split('/').filter(|s| !s.is_empty()).map(enc).collect();
        format!("{}/remote.php/dav/files/{}/{}", self.server, enc(&self.user), path.join("/"))
    }
}

/// Nextcloud als Abgleichsziel
pub struct Target<'a> {
    pub cfg: &'a Config,
    pub password: &'a str,
}

impl Remote for Target<'_> {
    fn label(&self) -> &'static str {
        "Nextcloud"
    }

    fn place(&self) -> &'static str {
        "in der Nextcloud"
    }

    fn get(&self) -> Result<Option<(Vec<u8>, String)>, String> {
        get(self.cfg, self.password)
    }

    fn put(&self, data: &[u8], if_match: Option<&str>) -> Result<PutResult, String> {
        put(self.cfg, self.password, data, if_match)
    }

    fn ensure_folders(&self) -> Result<(), String> {
        ensure_folders(self.cfg, self.password)
    }
}

// ---------------- App-Passwort ----------------

pub fn store_password(vault: &Path, pw: &str) -> Result<(), String> {
    secrets::store(vault, Kind::Nextcloud, pw)
}

pub fn load_password(vault: &Path) -> Option<String> {
    secrets::load(vault, Kind::Nextcloud)
}

pub fn clear_password(vault: &Path) {
    secrets::clear(vault, Kind::Nextcloud)
}

// ---------------- HTTP ----------------

/// Nur https; http ausschließlich für localhost (Tests). Liefert die Adresse ohne Schrägstrich am Ende.
pub fn check_server(url: &str) -> Result<String, String> {
    let u = url.trim().trim_end_matches('/').to_string();
    if !(u.starts_with("https://") || crate::http::is_local_http(&u)) {
        return Err("Bitte die Nextcloud-Adresse mit https:// angeben.".into());
    }
    if u.chars().any(|c| c.is_whitespace() || c.is_control() || c == '"' || c == '\\') || u.len() < 10 {
        return Err("Die Nextcloud-Adresse ist ungültig.".into());
    }
    Ok(u)
}

fn enc(s: &str) -> String {
    crate::http::enc(s)
}

pub fn send(r: &Request) -> Result<Resp, String> {
    crate::http::send(r).map_err(|e| format!("Nextcloud {e}"))
}

fn http_error(r: &Resp) -> String {
    match r.status {
        401 => "Nextcloud lehnt die Anmeldung ab – bitte „Nextcloud verbinden“ erneut ausführen.".into(),
        403 => "Nextcloud verweigert den Zugriff (HTTP 403).".into(),
        404 => "Pfad in der Nextcloud nicht gefunden (HTTP 404).".into(),
        507 => "Nextcloud-Speicher ist voll (HTTP 507).".into(),
        s => format!("Nextcloud antwortet mit HTTP {s}."),
    }
}

// ---------------- WebDAV ----------------

/// GET: None = Datei existiert noch nicht
pub fn get(cfg: &Config, pw: &str) -> Result<Option<(Vec<u8>, String)>, String> {
    let url = cfg.file_url();
    let mut r = Request::new("GET", &url);
    r.auth = Some((&cfg.user, pw));
    let resp = send(&r)?;
    match resp.status {
        200 => {
            let etag = match resp.header("ETag") {
                Some(e) => e.to_string(),
                None => propfind_etag(cfg, pw)?.unwrap_or_default(),
            };
            Ok(Some((resp.body, etag)))
        }
        404 => Ok(None),
        _ => Err(http_error(&resp)),
    }
}

/// PUT mit If-Match (vorhandener Stand) bzw. If-None-Match: * (neue Datei)
pub fn put(cfg: &Config, pw: &str, data: &[u8], if_match: Option<&str>) -> Result<PutResult, String> {
    let url = cfg.file_url();
    let mut r = Request::new("PUT", &url);
    r.auth = Some((&cfg.user, pw));
    r.body = Some(data);
    r.headers.push(("Content-Type", "application/octet-stream".into()));
    match if_match {
        Some("") => return Err("Nextcloud liefert keinen ETag – ohne ihn wird die Datei nicht überschrieben.".into()),
        Some(e) => r.headers.push(("If-Match", e.to_string())),
        None => r.headers.push(("If-None-Match", "*".into())),
    }
    let resp = send(&r)?;
    match resp.status {
        200 | 201 | 204 => {
            let etag = match resp.header("ETag").or_else(|| resp.header("OC-ETag")) {
                Some(e) => e.to_string(),
                None => propfind_etag(cfg, pw)?.unwrap_or_default(),
            };
            Ok(PutResult::Ok(etag))
        }
        412 => Ok(PutResult::Conflict),
        409 => Err("Ordner in der Nextcloud fehlt (HTTP 409).".into()),
        _ => Err(http_error(&resp)),
    }
}

fn propfind_etag(cfg: &Config, pw: &str) -> Result<Option<String>, String> {
    let url = cfg.file_url();
    let mut r = Request::new("PROPFIND", &url);
    r.auth = Some((&cfg.user, pw));
    r.headers.push(("Depth", "0".into()));
    r.headers.push(("Content-Type", "application/xml".into()));
    let body = b"<?xml version=\"1.0\"?><d:propfind xmlns:d=\"DAV:\"><d:prop><d:getetag/></d:prop></d:propfind>";
    r.body = Some(body);
    let resp = send(&r)?;
    if resp.status != 207 {
        return Ok(None);
    }
    let root = xml::parse(&String::from_utf8_lossy(&resp.body)).map_err(|e| e.to_string())?;
    let mut tags = Vec::new();
    root.descendants("getetag", &mut tags);
    Ok(tags.first().map(|t| t.text.trim().to_string()))
}

/// Elternordner von RemotePath anlegen (vorhandene sind kein Fehler)
pub fn ensure_folders(cfg: &Config, pw: &str) -> Result<(), String> {
    let parts: Vec<&str> = cfg.remote_path.split('/').filter(|s| !s.is_empty()).collect();
    let mut path = String::new();
    for p in &parts[..parts.len().saturating_sub(1)] {
        path = if path.is_empty() { enc(p) } else { format!("{path}/{}", enc(p)) };
        let url = format!("{}/remote.php/dav/files/{}/{}", cfg.server, enc(&cfg.user), path);
        let mut r = Request::new("MKCOL", &url);
        r.auth = Some((&cfg.user, pw));
        let resp = send(&r)?;
        if !matches!(resp.status, 201 | 405 | 200) {
            return Err(http_error(&resp));
        }
    }
    Ok(())
}

// ---------------- Login Flow v2 ----------------

#[derive(Clone)]
pub struct LoginStart {
    pub login_url: String,
    pub endpoint: String,
    pub token: String,
}

pub struct LoginResult {
    pub server: String,
    pub user: String,
    pub app_password: String,
}

pub fn login_start(server: &str) -> Result<LoginStart, String> {
    let url = format!("{server}/index.php/login/v2");
    let resp = send(&Request::new("POST", &url))?;
    if resp.status != 200 {
        return Err(format!("Nextcloud-Anmeldung konnte nicht gestartet werden (HTTP {}). Stimmt die Adresse?", resp.status));
    }
    let v: serde_json::Value = serde_json::from_slice(&resp.body).map_err(|_| "Unerwartete Antwort der Nextcloud (kein Login Flow v2).".to_string())?;
    let s = |p: &str| v.pointer(p).and_then(|x| x.as_str()).unwrap_or("").to_string();
    let ls = LoginStart { login_url: s("/login"), endpoint: s("/poll/endpoint"), token: s("/poll/token") };
    // nur Adressen auf derselben Nextcloud öffnen/abfragen
    if ls.token.is_empty() || !same_origin(&ls.login_url, server) || !same_origin(&ls.endpoint, server) {
        return Err("Unerwartete Antwort der Nextcloud (Anmeldeadresse passt nicht zum Server).".into());
    }
    Ok(ls)
}

fn origin(u: &str) -> String {
    let rest = u.split_once("://").unwrap_or(("", u));
    let host = rest.1.split('/').next().unwrap_or("");
    format!("{}://{}", rest.0, host).to_lowercase()
}

fn same_origin(a: &str, b: &str) -> bool {
    !a.is_empty() && origin(a) == origin(b)
}

/// None = noch nicht angemeldet
pub fn login_poll(ls: &LoginStart) -> Result<Option<LoginResult>, String> {
    let mut r = Request::new("POST", &ls.endpoint);
    r.form = Some(format!("token={}", enc(&ls.token)));
    let resp = send(&r)?;
    match resp.status {
        200 => {
            let v: serde_json::Value = serde_json::from_slice(&resp.body).map_err(|e| e.to_string())?;
            let s = |k: &str| v.get(k).and_then(|x| x.as_str()).unwrap_or("").to_string();
            let res = LoginResult { server: check_server(&s("server"))?, user: s("loginName"), app_password: s("appPassword") };
            if res.user.is_empty() || res.app_password.is_empty() {
                return Err("Unvollständige Antwort der Nextcloud.".into());
            }
            Ok(Some(res))
        }
        404 => Ok(None),
        s => Err(format!("Nextcloud-Anmeldung: HTTP {s}")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn urls() {
        let c = Config { server: "https://cloud.example.de".into(), user: "Anna B".into(), remote_path: "RemoteManagerIntegriert/Mein Tresor.rmv".into(), ..Default::default() };
        assert_eq!(c.file_url(), "https://cloud.example.de/remote.php/dav/files/Anna%20B/RemoteManagerIntegriert/Mein%20Tresor.rmv");
        assert!(check_server("http://evil.example").is_err());
        assert!(check_server("http://localhost.evil.example").is_err());
        assert_eq!(check_server("https://cloud.example.de/").unwrap(), "https://cloud.example.de");
        assert!(check_server("http://127.0.0.1:18555").is_ok());
        assert!(same_origin("https://Cloud.example.de/login/v2/flow/x", "https://cloud.example.de"));
        assert!(!same_origin("https://evil.example/x", "https://cloud.example.de"));
    }
}
