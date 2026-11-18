//! Passwortmanager Bitwarden und Passbolt über die Kommandozeilenprogramme der Hersteller (docs/PASSWORTMANAGER.md).
//! Im Tresor steht nur ein Verweis (`Credential::source`/`source_id`); Kennwort bzw. SSH-Schlüssel werden erst beim
//! Verbinden geholt. Geheimnisse gehen nie über die Befehlszeile – nur über die Umgebung des Kindprozesses bzw. stdin.
//! Alle Aufrufe blockieren; die Oberfläche ruft sie in eigenen Threads auf.

use crate::model::{valid_source_id, Credential, SOURCE_BITWARDEN, SOURCE_PASSBOLT};
use crate::secrets::{self, Kind};
use crate::xml;
use serde_json::Value;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};
use zeroize::{Zeroize, Zeroizing};

/// Zeitlimit je Aufruf (§4.2)
pub const DEFAULT_TIMEOUT: Duration = Duration::from_secs(90);

/// Diese Variablen erbt kein Kindprozess (§4.2) – gesetzt wird nur, was der jeweilige Aufruf braucht
const STRIP_ENV: &[&str] = &[
    "RM_MASTER_PASSWORD",
    "RM_BITWARDEN_PASSWORD",
    "RM_PASSBOLT_PASSPHRASE",
    "RM_PASSBOLT_TOTP",
    "BW_SESSION",
    "BW_PASSWORD",
    "RM_BW_PASSWORD",
    "USERPASSWORD",
    "USERPRIVATEKEY",
    "MFATOTPTOKEN",
];

#[derive(Clone, Copy, PartialEq, Eq, Debug, Hash)]
pub enum Provider {
    Bitwarden,
    Passbolt,
}

impl Provider {
    pub const ALL: [Provider; 2] = [Provider::Bitwarden, Provider::Passbolt];

    pub fn label(self) -> &'static str {
        match self {
            Provider::Bitwarden => "Bitwarden",
            Provider::Passbolt => "Passbolt",
        }
    }

    /// Wert von `Credential::source`
    pub fn source(self) -> &'static str {
        match self {
            Provider::Bitwarden => SOURCE_BITWARDEN,
            Provider::Passbolt => SOURCE_PASSBOLT,
        }
    }

    pub fn from_source(s: &str) -> Option<Provider> {
        match s {
            SOURCE_BITWARDEN => Some(Provider::Bitwarden),
            SOURCE_PASSBOLT => Some(Provider::Passbolt),
            _ => None,
        }
    }

    fn exe_names(self) -> &'static [&'static str] {
        match (self, cfg!(windows)) {
            (Provider::Bitwarden, true) => &["bw.exe", "bw.cmd"],
            (Provider::Passbolt, true) => &["passbolt.exe"],
            (Provider::Bitwarden, false) => &["bw"],
            (Provider::Passbolt, false) => &["passbolt"],
        }
    }

    fn file_key(self) -> &'static str {
        match self {
            Provider::Bitwarden => "bitwarden",
            Provider::Passbolt => "passbolt",
        }
    }

    fn root(self) -> &'static str {
        match self {
            Provider::Bitwarden => "BitwardenConfig",
            Provider::Passbolt => "PassboltConfig",
        }
    }

    /// Art des gemerkten Geheimnisses (Master-Passwort bzw. Passphrase)
    pub fn remembered_kind(self) -> Kind {
        match self {
            Provider::Bitwarden => Kind::Bitwarden,
            Provider::Passbolt => Kind::Passbolt,
        }
    }

    /// „Master-Passwort“ bzw. „Passphrase“
    pub fn secret_name(self) -> &'static str {
        match self {
            Provider::Bitwarden => "Master-Passwort",
            Provider::Passbolt => "Passphrase",
        }
    }
}

/// Zweiter Faktor bei Passbolt
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum Mfa {
    #[default]
    None,
    /// Code bei jedem Aufruf abfragen (interactive-totp, Code über stdin)
    Ask,
    /// TOTP-Geheimnis hinterlegt (noninteractive-totp)
    Secret,
}

impl Mfa {
    pub const ALL: [Mfa; 3] = [Mfa::None, Mfa::Ask, Mfa::Secret];

    pub fn key(self) -> &'static str {
        match self {
            Mfa::None => "none",
            Mfa::Ask => "ask",
            Mfa::Secret => "secret",
        }
    }

    pub fn parse(s: &str) -> Mfa {
        match s.trim() {
            "ask" => Mfa::Ask,
            "secret" => Mfa::Secret,
            _ => Mfa::None,
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Mfa::None => "Kein zweiter Faktor",
            Mfa::Ask => "Code bei jedem Zugriff abfragen",
            Mfa::Secret => "TOTP-Geheimnis hinterlegen",
        }
    }
}

// ---------------- lokale Einstellungen (§3) ----------------

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Config {
    /// leer = automatisch suchen (§4.1)
    pub program: String,
    pub server: String,
    /// nur Passbolt
    pub mfa: Mfa,
}

fn config_file(vault: &Path, p: Provider) -> PathBuf {
    let (id, _) = crate::vault::path_id(vault);
    crate::paths::local_dir().join(format!("{}-{id}.xml", p.file_key()))
}

impl Config {
    pub fn load(vault: &Path, p: Provider) -> Config {
        std::fs::read_to_string(config_file(vault, p)).ok().and_then(|t| Config::from_xml(&t, p)).unwrap_or_default()
    }

    pub fn save(&self, vault: &Path, p: Provider) -> Result<(), String> {
        std::fs::write(config_file(vault, p), self.to_xml(p)).map_err(|e| format!("{}-Einstellungen nicht gespeichert: {e}", p.label()))
    }

    pub fn from_xml(text: &str, p: Provider) -> Option<Config> {
        let root = xml::parse(text.trim_start_matches('\u{feff}')).ok()?;
        if root.name != p.root() {
            return None;
        }
        Some(Config {
            program: root.child_text("Program").trim().to_string(),
            server: root.child_text("Server").trim().to_string(),
            mfa: if p == Provider::Passbolt { Mfa::parse(&root.child_text("Mfa")) } else { Mfa::None },
        })
    }

    pub fn to_xml(&self, p: Provider) -> String {
        let mut s = format!(
            "<?xml version=\"1.0\" encoding=\"utf-8\"?>\n<{}>\n  <Program>{}</Program>\n  <Server>{}</Server>\n",
            p.root(),
            xml::escape(self.program.trim()),
            xml::escape(self.server.trim())
        );
        if p == Provider::Passbolt {
            s.push_str(&format!("  <Mfa>{}</Mfa>\n", self.mfa.key()));
        }
        s.push_str(&format!("</{}>\n", p.root()));
        s
    }
}

/// Server-Adresse: https, http nur für exakt localhost/127.0.0.1 (Tests)
pub fn server_ok(url: &str) -> bool {
    let u = url.trim();
    u.strip_prefix("https://").is_some_and(|rest| !rest.is_empty() && !rest.starts_with('/')) || crate::http::is_local_http(u)
}

/// Gemerktes Master-Passwort bzw. Passphrase (nur mit „auf diesem Rechner merken“)
pub fn remembered(vault: &Path, p: Provider) -> Option<Zeroizing<String>> {
    secrets::load(vault, p.remembered_kind()).filter(|s| !s.is_empty()).map(Zeroizing::new)
}

pub fn remember(vault: &Path, p: Provider, secret: &str) -> Result<(), String> {
    secrets::store(vault, p.remembered_kind(), secret)
}

pub fn forget(vault: &Path, p: Provider) {
    secrets::clear(vault, p.remembered_kind());
}

/// Privater Passbolt-Schlüssel (ASCII-armored) im Systemspeicher
pub fn passbolt_key(vault: &Path) -> Option<Zeroizing<String>> {
    secrets::load(vault, Kind::PassboltKey).filter(|s| !s.is_empty()).map(Zeroizing::new)
}

/// Schlüssel prüfen und speichern; Zeilenenden werden zu `\n`
pub fn store_passbolt_key(vault: &Path, armored: &str) -> Result<(), String> {
    let unified = Zeroizing::new(armored.replace("\r\n", "\n"));
    let text = Zeroizing::new(unified.trim().to_string() + "\n");
    if !text.contains("-----BEGIN PGP PRIVATE KEY BLOCK-----") {
        return Err("Die Datei enthält keinen privaten OpenPGP-Schlüssel („-----BEGIN PGP PRIVATE KEY BLOCK-----“).".into());
    }
    secrets::store(vault, Kind::PassboltKey, &text)
}

pub fn clear_passbolt_key(vault: &Path) {
    secrets::clear(vault, Kind::PassboltKey);
}

pub fn totp_secret(vault: &Path) -> Option<Zeroizing<String>> {
    secrets::load(vault, Kind::PassboltTotp).filter(|s| !s.is_empty()).map(Zeroizing::new)
}

/// TOTP-Geheimnis prüfen: Base32 (Leerzeichen werden entfernt, Kleinbuchstaben groß)
pub fn normalize_totp_secret(secret: &str) -> Result<Zeroizing<String>, String> {
    let compact: Zeroizing<String> = Zeroizing::new(secret.chars().filter(|c| !c.is_whitespace()).collect());
    let s = Zeroizing::new(compact.to_uppercase());
    if s.is_empty() || !s.chars().all(|c| c.is_ascii_uppercase() || ('2'..='7').contains(&c) || c == '=') {
        return Err("Das TOTP-Geheimnis muss im Base32-Format sein (Buchstaben A–Z und Ziffern 2–7).".into());
    }
    Ok(s)
}

pub fn store_totp_secret(vault: &Path, secret: &str) -> Result<(), String> {
    let s = normalize_totp_secret(secret)?;
    secrets::store(vault, Kind::PassboltTotp, &s)
}

pub fn clear_totp_secret(vault: &Path) {
    secrets::clear(vault, Kind::PassboltTotp);
}

// ---------------- Fehler (§4.5) ----------------

#[derive(Clone, Debug, PartialEq)]
pub enum PmError {
    /// Programm nicht gefunden
    NoProgram,
    /// Einstellungen unvollständig (Server, Schlüssel, TOTP-Geheimnis)
    NotConfigured(String),
    /// Bitwarden: noch nicht angemeldet
    NotLoggedIn,
    /// Sitzung abgelaufen bzw. Tresor gesperrt – neu entsperren
    Locked,
    /// Entsperren fehlgeschlagen (falsches Passwort, Schlüssel passt nicht …)
    Unlock(String),
    /// Passbolt: Bestätigungscode nötig oder falsch
    NeedCode,
    NotFound,
    Timeout,
    Other(String),
}

impl PmError {
    pub fn message(&self, p: Provider) -> String {
        let l = p.label();
        match self {
            PmError::NoProgram => match p {
                Provider::Bitwarden => format!("{l}: Programm nicht gefunden – bitte die Bitwarden CLI (bw) installieren oder den Pfad unter ‚Passwortmanager‘ angeben."),
                Provider::Passbolt => format!("{l}: Programm nicht gefunden – bitte go-passbolt-cli (passbolt) installieren oder den Pfad unter ‚Passwortmanager‘ angeben."),
            },
            PmError::NotConfigured(m) => format!("{l}: noch nicht eingerichtet – {m}"),
            PmError::NotLoggedIn => format!("{l}: nicht angemeldet – bitte unter ‚Passwortmanager‘ einmalig ‚Anmelden …‘."),
            PmError::Locked => format!("{l}: Sitzung abgelaufen – bitte erneut entsperren."),
            PmError::Unlock(m) => format!("{l}: Entsperren fehlgeschlagen: {m}"),
            PmError::NeedCode => format!("{l}: Bestätigungscode (TOTP) nötig oder falsch."),
            PmError::NotFound => format!("{l}: Eintrag nicht gefunden (gelöscht oder kein Zugriff mehr)."),
            PmError::Timeout => format!("{l}: Zeitüberschreitung."),
            PmError::Other(m) => format!("{l}: {m}"),
        }
    }

    /// Muss der Benutzer (erneut) Passwort/Passphrase bzw. Code eingeben?
    pub fn needs_input(&self) -> bool {
        matches!(self, PmError::Locked | PmError::Unlock(_) | PmError::NeedCode)
    }
}

/// Erste nicht leere Zeile ohne „Error: “, höchstens 300 Zeichen
fn first_line(text: &str) -> String {
    let line = text.lines().map(str::trim).find(|l| !l.is_empty()).unwrap_or("");
    let line = line.strip_prefix("Error: ").unwrap_or(line);
    let mut s: String = line.chars().take(300).collect();
    if s.is_empty() {
        s = "unbekannter Fehler".into();
    }
    s
}

fn is_not_found(lower: &str) -> bool {
    lower.contains("not found") || lower.contains("does not exist") || lower.contains("404")
}

fn bw_error(message: &str) -> PmError {
    let l = message.to_lowercase();
    if l.contains("not logged in") {
        PmError::NotLoggedIn
    } else if l.contains("vault is locked") || l.contains("session key is invalid") {
        PmError::Locked
    } else if is_not_found(&l) {
        PmError::NotFound
    } else {
        PmError::Other(first_line(message))
    }
}

/// Nur Fehler der Anmeldung („logging in: …“) sagen etwas über Passphrase, Schlüssel oder Code. Ein Eintrag, dessen
/// Geheimnis sich nicht entschlüsseln lässt („Decrypting Secret Data“), oder ein Netzfehler darf die richtige
/// Passphrase nicht verwerfen.
fn pb_error(stderr: &str) -> PmError {
    let msg = first_line(stderr);
    let l = msg.to_lowercase();
    let login = l.starts_with("logging in") || l.contains("authentication failed");
    if login && (l.contains("mfa") || l.contains("totp")) {
        PmError::NeedCode
    } else if l.contains("authentication failed")
        || (login && ["password", "passphrase", "private key", "decrypt", "unlock", "401"].iter().any(|w| l.contains(w)))
        || l.contains("passphrase")
        || l.contains("unable to unlock")
    {
        PmError::Unlock(msg)
    } else if is_not_found(&l) {
        PmError::NotFound
    } else {
        PmError::Other(msg)
    }
}

// ---------------- Programm finden und aufrufen (§4.1, §4.2) ----------------

pub fn find_program(p: Provider, configured: &str) -> Result<PathBuf, PmError> {
    let c = configured.trim();
    if !c.is_empty() {
        let path = PathBuf::from(c);
        return if path.is_file() { Ok(path) } else { Err(PmError::NoProgram) };
    }
    if let Some(dir) = std::env::current_exe().ok().and_then(|e| e.parent().map(Path::to_path_buf)) {
        for n in p.exe_names() {
            if dir.join(n).is_file() {
                return Ok(dir.join(n));
            }
        }
    }
    if let Some(path) = std::env::var_os("PATH") {
        for n in p.exe_names() {
            // nur absolute Einträge – ein „.“ im PATH würde ein im aktuellen Ordner abgelegtes Programm starten
            for dir in std::env::split_paths(&path).filter(|d| d.is_absolute()) {
                if dir.join(n).is_file() {
                    return Ok(dir.join(n));
                }
            }
        }
    }
    #[cfg(windows)]
    if p == Provider::Bitwarden {
        if let Some(npm) = std::env::var_os("APPDATA").map(|a| PathBuf::from(a).join("npm").join("bw.cmd")) {
            if npm.is_file() {
                return Ok(npm);
            }
        }
    }
    Err(PmError::NoProgram)
}

/// Ein Hersteller-Programm samt Zeitlimit
#[derive(Clone, Debug)]
pub struct Tool {
    pub program: PathBuf,
    pub timeout: Duration,
}

impl Tool {
    pub fn find(p: Provider, cfg: &Config) -> Result<Tool, PmError> {
        Ok(Tool { program: find_program(p, &cfg.program)?, timeout: DEFAULT_TIMEOUT })
    }
}

struct Output {
    code: Option<i32>,
    stdout: Zeroizing<String>,
    stderr: String,
}

fn run(tool: &Tool, args: &[&str], env: &[(&str, &str)], stdin: Option<&str>) -> Result<Output, PmError> {
    let mut cmd = Command::new(&tool.program);
    cmd.args(args);
    for v in STRIP_ENV {
        cmd.env_remove(v);
    }
    for (k, v) in env {
        cmd.env(k, v);
    }
    cmd.stdin(if stdin.is_some() { Stdio::piped() } else { Stdio::null() }).stdout(Stdio::piped()).stderr(Stdio::piped());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(crate::platform::CREATE_NO_WINDOW);
    }
    let mut child = cmd.spawn().map_err(|e| PmError::Other(format!("Programm lässt sich nicht starten ({e}).")))?;
    if let (Some(text), Some(mut si)) = (stdin, child.stdin.take()) {
        let _ = si.write_all(text.as_bytes());
        // stdin schließen: das Programm soll nach dem Code nichts weiter erwarten
        drop(si);
    }
    let mut so = child.stdout.take();
    let mut se = child.stderr.take();
    let t_out = std::thread::spawn(move || {
        let mut b = Vec::new();
        if let Some(s) = so.as_mut() {
            let _ = s.read_to_end(&mut b);
        }
        b
    });
    let t_err = std::thread::spawn(move || {
        let mut b = Vec::new();
        if let Some(s) = se.as_mut() {
            let _ = s.read_to_end(&mut b);
        }
        b
    });
    let start = Instant::now();
    let status = loop {
        match child.try_wait() {
            Ok(Some(s)) => break s,
            Ok(None) => {}
            Err(e) => return Err(PmError::Other(e.to_string())),
        }
        if start.elapsed() >= tool.timeout {
            kill_tree(&mut child);
            // Die Leser-Threads enden von selbst, sobald alle Prozesse des Baums ihre Ausgabe geschlossen haben – nicht auf sie
            // warten: überlebte ein Enkelprozess, hinge sonst der Aufruf
            return Err(PmError::Timeout);
        }
        std::thread::sleep(Duration::from_millis(15));
    };
    let mut out = t_out.join().unwrap_or_default();
    let err = t_err.join().unwrap_or_default();
    let stdout = Zeroizing::new(String::from_utf8_lossy(&out).into_owned());
    out.zeroize();
    Ok(Output { code: status.code(), stdout, stderr: String::from_utf8_lossy(&err).into_owned() })
}

/// Prozess samt Kindern beenden: hinter `bw.cmd` (npm) läuft das eigentliche Programm als Kind von cmd.exe – nur cmd.exe
/// zu beenden ließe es mit Master-Passwort bzw. Sitzung in der Umgebung weiterlaufen (und an `data.json` schreiben)
fn kill_tree(child: &mut std::process::Child) {
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        let system = std::env::var_os("SystemRoot").map(PathBuf::from).unwrap_or_else(|| PathBuf::from(r"C:\Windows"));
        let _ = Command::new(system.join("System32").join("taskkill.exe"))
            .args(["/T", "/F", "/PID", &child.id().to_string()])
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .creation_flags(crate::platform::CREATE_NO_WINDOW)
            .status();
    }
    let _ = child.kill();
    let _ = child.wait();
}

/// Alle Zeichenketten in einem JSON-Wert überschreiben (Kennwörter aus Listen/Einträgen)
fn wipe(v: &mut Value) {
    match v {
        Value::String(s) => s.zeroize(),
        Value::Array(a) => a.iter_mut().for_each(wipe),
        Value::Object(o) => o.values_mut().for_each(wipe),
        _ => {}
    }
}

/// Zeichenkette unter einem Pfad, Schlüssel ohne Rücksicht auf Groß-/Kleinschreibung
fn text_at(v: &Value, path: &[&str]) -> String {
    let mut cur = v;
    for key in path {
        let next = match cur {
            Value::Object(o) => o.iter().find(|(k, _)| k.eq_ignore_ascii_case(key)).map(|(_, v)| v),
            Value::Array(a) => key.parse::<usize>().ok().and_then(|i| a.get(i)),
            _ => None,
        };
        match next {
            Some(n) => cur = n,
            None => return String::new(),
        }
    }
    cur.as_str().map(str::to_string).unwrap_or_default()
}

// ---------------- Zugang ----------------

/// Zugang zu einem entsperrten Passwortmanager – wird an Hintergrund-Threads weitergereicht
#[derive(Clone)]
pub struct Access {
    pub provider: Provider,
    pub tool: Tool,
    /// Bitwarden: Sitzungsschlüssel; Passbolt: Passphrase
    pub secret: Zeroizing<String>,
    /// Passbolt
    pub server: String,
    pub private_key: Zeroizing<String>,
    pub mfa: Mfa,
    /// Mfa=Secret: TOTP-Geheimnis; Mfa=Ask: Code für genau einen Aufruf (danach `forget_code`)
    pub totp: Zeroizing<String>,
}

impl Access {
    /// Bei Mfa=Ask gilt ein Code nur für einen Aufruf
    pub fn forget_code(&mut self) {
        if self.mfa == Mfa::Ask {
            self.totp.zeroize();
        }
    }

    /// Fehlt für den nächsten Aufruf noch ein Code (Passbolt mit Mfa=Ask)?
    pub fn needs_code(&self) -> bool {
        self.provider == Provider::Passbolt && self.mfa == Mfa::Ask && self.totp.trim().is_empty()
    }
}

/// Zugang herstellen. Bitwarden: `bw unlock` + `bw sync`. Passbolt: nur Einstellungen prüfen – die Passphrase zeigt sich
/// beim ersten Aufruf (jeder Aufruf meldet sich neu an, bei Mfa=Ask braucht jeder einen frischen Code).
pub fn open(p: Provider, vault: &Path, cfg: &Config, tool: Tool, password: &str, code: &str) -> Result<Access, PmError> {
    if password.is_empty() {
        return Err(PmError::Unlock(format!("{} fehlt.", p.secret_name())));
    }
    match p {
        Provider::Bitwarden => {
            let session = bw_unlock(&tool, password)?;
            // Fehler beim Abgleich sind nur ein Hinweis: bw arbeitet dann mit dem zuletzt geladenen Stand
            let _ = bw_sync(&tool, &session);
            Ok(Access { provider: p, tool, secret: session, server: String::new(), private_key: Zeroizing::new(String::new()), mfa: Mfa::None, totp: Zeroizing::new(String::new()) })
        }
        Provider::Passbolt => {
            if !server_ok(&cfg.server) {
                return Err(PmError::NotConfigured("bitte unter ‚Passwortmanager‘ die Server-Adresse (https://…) angeben.".into()));
            }
            let key = passbolt_key(vault).ok_or_else(|| PmError::NotConfigured("bitte unter ‚Passwortmanager‘ den privaten Schlüssel importieren.".into()))?;
            let totp = match cfg.mfa {
                Mfa::None => Zeroizing::new(String::new()),
                Mfa::Ask => Zeroizing::new(code.trim().to_string()),
                Mfa::Secret => totp_secret(vault).ok_or_else(|| PmError::NotConfigured("bitte unter ‚Passwortmanager‘ das TOTP-Geheimnis hinterlegen.".into()))?,
            };
            Ok(Access { provider: p, tool, secret: Zeroizing::new(password.to_string()), server: cfg.server.trim().trim_end_matches('/').to_string(), private_key: key, mfa: cfg.mfa, totp })
        }
    }
}

/// Eintrag in der Auswahlliste (nie mit Kennwort)
#[derive(Clone, Debug, PartialEq)]
pub struct Entry {
    pub id: String,
    pub name: String,
    pub user: String,
    pub uri: String,
    pub ssh_key: bool,
}

/// Aus dem Passwortmanager geholte Anmeldung – nur für einen Start
#[derive(Default)]
pub struct Fetched {
    pub user: String,
    pub password: Zeroizing<String>,
    pub private_key: Zeroizing<String>,
    pub public_key: String,
}

/// Ohne Geheimnisse (für Testausgaben)
impl std::fmt::Debug for Fetched {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "Fetched {{ user: {:?}, password: {}, private_key: {} }}", self.user, if self.password.is_empty() { "leer" } else { "…" }, if self.private_key.is_empty() { "leer" } else { "…" })
    }
}

impl Fetched {
    /// In die Zugangsdaten einsetzen (§2): Benutzer nur, wenn der Eintrag einen hat; Schlüssel vor lokalem Schlüssel
    pub fn apply(&self, c: &mut Credential) {
        if !self.user.trim().is_empty() {
            c.user_name = self.user.clone();
        }
        c.password = self.password.to_string();
        if !self.private_key.trim().is_empty() {
            c.private_key = self.private_key.replace("\r\n", "\n").trim_end().to_string() + "\n";
            c.public_key = self.public_key.trim().to_string();
            c.key_file.clear();
        }
    }
}

/// Liste der Einträge (Kennwörter werden sofort verworfen), sortiert nach Name
pub fn list(a: &Access) -> Result<Vec<Entry>, PmError> {
    let mut entries = match a.provider {
        Provider::Bitwarden => bw_list(a)?,
        Provider::Passbolt => pb_list(a)?,
    };
    entries.sort_by(|x, y| x.name.to_lowercase().cmp(&y.name.to_lowercase()).then_with(|| x.user.cmp(&y.user)));
    Ok(entries)
}

/// Einen Eintrag holen
pub fn fetch(a: &Access, id: &str) -> Result<Fetched, PmError> {
    if !valid_source_id(id) {
        return Err(PmError::NotFound);
    }
    match a.provider {
        Provider::Bitwarden => bw_fetch(a, id),
        Provider::Passbolt => pb_fetch(a, id),
    }
}

// ---------------- Bitwarden (§4.3) ----------------

/// bw schreibt seinen Zustand in eine Datei (`data.json`) – zwei gleichzeitige Aufrufe (zwei Verbindungen, Abgleich und
/// Abruf) könnten sie sich gegenseitig verderben. Darum nacheinander.
static BW_SERIAL: std::sync::Mutex<()> = std::sync::Mutex::new(());

fn bw_run(tool: &Tool, words: &[&str], session: Option<&str>, extra_env: &[(&str, &str)]) -> Result<Output, PmError> {
    let _one_at_a_time = BW_SERIAL.lock().unwrap_or_else(|e| e.into_inner());
    let mut args: Vec<&str> = words.to_vec();
    args.extend(["--nointeraction", "--response"]);
    let mut env: Vec<(&str, &str)> = vec![("BW_NOINTERACTION", "true")];
    if let Some(s) = session {
        env.push(("BW_SESSION", s));
    }
    env.extend_from_slice(extra_env);
    run(tool, &args, &env, None)
}

/// Antwort von `--response`: Ok(data) bzw. Err(Meldung)
fn bw_result(out: &Output) -> Result<Value, String> {
    let text = out.stdout.trim();
    if let Ok(mut v) = serde_json::from_str::<Value>(text) {
        if let Some(ok) = v.get("success").and_then(Value::as_bool) {
            if ok {
                return Ok(v.get_mut("data").map(Value::take).unwrap_or(Value::Null));
            }
            let msg = v.get("message").and_then(Value::as_str).unwrap_or("").to_string();
            return Err(if msg.is_empty() { first_line(&out.stderr) } else { msg });
        }
        if out.code == Some(0) {
            return Ok(v);
        }
        wipe(&mut v);
    }
    if out.code == Some(0) {
        return Ok(Value::String(text.to_string()));
    }
    Err(if out.stderr.trim().is_empty() { first_line(text) } else { first_line(&out.stderr) })
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct BwStatus {
    /// unauthenticated | locked | unlocked
    pub status: String,
    pub email: String,
    pub server: String,
}

impl BwStatus {
    pub fn describe(&self) -> String {
        match self.status.as_str() {
            "unauthenticated" => "Nicht angemeldet".into(),
            "locked" | "unlocked" => {
                let srv = if self.server.is_empty() { String::new() } else { format!(" · {}", self.server) };
                format!("Angemeldet als {}{srv}", if self.email.is_empty() { "?" } else { &self.email })
            }
            other => other.to_string(),
        }
    }
}

pub fn bw_status(tool: &Tool) -> Result<BwStatus, PmError> {
    let out = bw_run(tool, &["status"], None, &[])?;
    let data = bw_result(&out).map_err(|m| bw_error(&m))?;
    let t = data.get("template").filter(|t| t.is_object()).unwrap_or(&data);
    Ok(BwStatus { status: text_at(t, &["status"]), email: text_at(t, &["userEmail"]), server: text_at(t, &["serverUrl"]) })
}

pub fn bw_unlock(tool: &Tool, password: &str) -> Result<Zeroizing<String>, PmError> {
    let out = bw_run(tool, &["unlock", "--passwordenv", "RM_BW_PASSWORD"], None, &[("RM_BW_PASSWORD", password)])?;
    match bw_result(&out) {
        Ok(mut data) => {
            let key = match &data {
                Value::String(s) => s.trim().to_string(),
                v => text_at(v, &["raw"]),
            };
            wipe(&mut data);
            if key.is_empty() {
                Err(PmError::Unlock("keine Sitzung erhalten".into()))
            } else {
                Ok(Zeroizing::new(key))
            }
        }
        Err(m) => match bw_error(&m) {
            PmError::NotLoggedIn => Err(PmError::NotLoggedIn),
            _ => Err(PmError::Unlock(first_line(&m))),
        },
    }
}

pub fn bw_sync(tool: &Tool, session: &str) -> Result<(), PmError> {
    let out = bw_run(tool, &["sync"], Some(session), &[])?;
    bw_result(&out).map(|_| ()).map_err(|m| bw_error(&m))
}

/// Sitzung beenden (Fehler egal)
pub fn bw_lock(tool: &Tool, session: &str) {
    let _ = bw_run(tool, &["lock"], Some(session), &[]);
}

/// Server vor dem Anmelden setzen (nur wenn nicht angemeldet und abweichend)
pub fn bw_prepare_login(tool: &Tool, server: &str) -> Result<BwStatus, PmError> {
    let st = bw_status(tool)?;
    let want = server.trim().trim_end_matches('/');
    if want.is_empty() || st.status != "unauthenticated" || st.server.trim_end_matches('/').eq_ignore_ascii_case(want) {
        return Ok(st);
    }
    if !server_ok(want) {
        return Err(PmError::Other("Die Server-Adresse muss mit https:// beginnen.".into()));
    }
    let out = bw_run(tool, &["config", "server", want], None, &[])?;
    bw_result(&out).map_err(|m| bw_error(&m))?;
    bw_status(tool)
}

/// Konsolenfenster mit `bw login` öffnen – dort tippt der Benutzer E-Mail, Passwort und ggf. Code (§4.3)
pub fn open_login_console(tool: &Tool) -> Result<(), String> {
    let prog = tool.program.to_string_lossy().to_string();
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        if prog.chars().any(|c| "\"%^&|<>!".contains(c)) {
            return Err("Der Programmpfad enthält Zeichen, die im Konsolenfenster nicht sicher sind (\" % ^ & | < > !).".into());
        }
        const CREATE_NEW_CONSOLE: u32 = 0x10;
        let mut cmd = Command::new("cmd.exe");
        cmd.raw_arg(format!("/d /v:off /k \"\"{prog}\" login\""));
        for v in STRIP_ENV {
            cmd.env_remove(v);
        }
        cmd.creation_flags(CREATE_NEW_CONSOLE).spawn().map(|_| ()).map_err(|e| format!("Konsolenfenster: {e}"))
    }
    #[cfg(not(windows))]
    {
        let tries: Vec<(&str, Vec<&str>)> = vec![
            ("konsole", vec!["--hold", "-e", &prog, "login"]),
            ("x-terminal-emulator", vec!["-e", &prog, "login"]),
            ("gnome-terminal", vec!["--", &prog, "login"]),
            ("xterm", vec!["-hold", "-e", &prog, "login"]),
        ];
        for (exe, args) in tries {
            if let Some(path) = crate::launch::find_in_path(exe) {
                let mut cmd = Command::new(path);
                cmd.args(&args).stdin(Stdio::null());
                for v in STRIP_ENV {
                    cmd.env_remove(v);
                }
                let mut child = cmd.spawn().map_err(|e| format!("{exe}: {e}"))?;
                std::thread::spawn(move || {
                    let _ = child.wait();
                });
                return Ok(());
            }
        }
        Err("Kein Terminalprogramm gefunden (konsole, x-terminal-emulator, gnome-terminal, xterm).".into())
    }
}

fn bw_list(a: &Access) -> Result<Vec<Entry>, PmError> {
    let out = bw_run(&a.tool, &["list", "items"], Some(&a.secret), &[])?;
    let mut data = bw_result(&out).map_err(|m| bw_error(&m))?;
    let mut entries = Vec::new();
    {
        let items = match &data {
            Value::Array(a) => Some(a),
            v => v.get("data").and_then(Value::as_array),
        };
        for it in items.into_iter().flatten() {
            let id = text_at(it, &["id"]);
            let deleted = it.get("deletedDate").is_some_and(|d| !d.is_null());
            let kind = it.get("type").and_then(Value::as_i64).unwrap_or(0);
            if deleted || !(kind == 1 || kind == 5) || !valid_source_id(&id) {
                continue;
            }
            let ssh = kind == 5;
            entries.push(Entry {
                id,
                name: text_at(it, &["name"]),
                user: if ssh { String::new() } else { text_at(it, &["login", "username"]) },
                uri: if ssh { text_at(it, &["sshKey", "keyFingerprint"]) } else { text_at(it, &["login", "uris", "0", "uri"]) },
                ssh_key: ssh,
            });
        }
    }
    wipe(&mut data);
    Ok(entries)
}

fn bw_fetch(a: &Access, id: &str) -> Result<Fetched, PmError> {
    let out = bw_run(&a.tool, &["get", "item", id], Some(&a.secret), &[])?;
    let mut data = bw_result(&out).map_err(|m| bw_error(&m))?;
    let f = Fetched {
        user: text_at(&data, &["login", "username"]),
        password: Zeroizing::new(text_at(&data, &["login", "password"])),
        private_key: Zeroizing::new(text_at(&data, &["sshKey", "privateKey"])),
        public_key: text_at(&data, &["sshKey", "publicKey"]),
    };
    wipe(&mut data);
    Ok(f)
}

// ---------------- Passbolt (§4.4) ----------------

fn pb_run(a: &Access, args: &[&str]) -> Result<Output, PmError> {
    let mode = match a.mfa {
        Mfa::None => "none",
        Mfa::Ask => "interactive-totp",
        Mfa::Secret => "noninteractive-totp",
    };
    let mut env: Vec<(&str, &str)> = vec![("SERVERADDRESS", &a.server), ("USERPRIVATEKEY", &a.private_key), ("USERPASSWORD", &a.secret), ("MFAMODE", mode)];
    if a.mfa == Mfa::Secret {
        env.push(("MFATOTPTOKEN", &a.totp));
    }
    let code = (a.mfa == Mfa::Ask).then(|| Zeroizing::new(format!("{}\n", a.totp.trim())));
    if a.mfa == Mfa::Ask && a.totp.trim().is_empty() {
        return Err(PmError::NeedCode);
    }
    let out = run(&a.tool, args, &env, code.as_deref().map(|s| s.as_str()))?;
    if out.code != Some(0) {
        return Err(match (pb_error(if out.stderr.trim().is_empty() { &out.stdout } else { &out.stderr }), a.mfa) {
            (PmError::NeedCode, Mfa::None) => PmError::NotConfigured("der Server verlangt einen Bestätigungscode – bitte unter ‚Passwortmanager‘ den zweiten Faktor einstellen.".into()),
            (PmError::NeedCode, Mfa::Secret) => PmError::Other("Der erzeugte Bestätigungscode wurde abgelehnt – bitte das TOTP-Geheimnis und die Uhrzeit dieses Rechners prüfen.".into()),
            (e, _) => e,
        });
    }
    Ok(out)
}

/// JSON ab dem ersten `[` bzw. `{` (davor können Leerzeilen der Code-Abfrage stehen)
fn pb_json(out: &Output) -> Result<Value, PmError> {
    let text = out.stdout.as_str();
    let start = text.find(['[', '{']).ok_or_else(|| PmError::Other("unerwartete Antwort (kein JSON).".into()))?;
    serde_json::from_str(&text[start..]).map_err(|_| PmError::Other("unerwartete Antwort (kein JSON).".into()))
}

fn pb_list(a: &Access) -> Result<Vec<Entry>, PmError> {
    let out = pb_run(a, &["list", "resource", "--column", "id", "--column", "name", "--column", "username", "--column", "uri", "-j"])?;
    let mut data = pb_json(&out)?;
    let mut entries = Vec::new();
    if let Some(rows) = data.as_array() {
        for r in rows {
            let id = text_at(r, &["id"]);
            if !valid_source_id(&id) {
                continue;
            }
            entries.push(Entry { id, name: text_at(r, &["name"]), user: text_at(r, &["username"]), uri: text_at(r, &["uri"]), ssh_key: false });
        }
    } else {
        return Err(PmError::Other("unerwartete Antwort (keine Liste).".into()));
    }
    wipe(&mut data);
    Ok(entries)
}

fn pb_fetch(a: &Access, id: &str) -> Result<Fetched, PmError> {
    let out = pb_run(a, &["get", "resource", "--id", id, "-j"])?;
    let mut data = pb_json(&out)?;
    let f = Fetched {
        user: text_at(&data, &["username"]),
        password: Zeroizing::new(text_at(&data, &["password"])),
        private_key: Zeroizing::new(String::new()),
        public_key: String::new(),
    };
    wipe(&mut data);
    Ok(f)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn out(code: i32, stdout: &str, stderr: &str) -> Output {
        Output { code: Some(code), stdout: Zeroizing::new(stdout.into()), stderr: stderr.into() }
    }

    #[test]
    fn bitwarden_answers() {
        assert_eq!(bw_result(&out(0, r#"{"success":true,"data":{"raw":"abc"}}"#, "")).unwrap()["raw"], "abc");
        assert_eq!(bw_result(&out(1, r#"{"success":false,"message":"Invalid master password."}"#, "")), Err("Invalid master password.".into()));
        assert_eq!(bw_result(&out(0, "rohschluessel", "")).unwrap(), Value::String("rohschluessel".into()));
        assert_eq!(bw_result(&out(1, "", "You are not logged in.")), Err("You are not logged in.".into()));
        assert_eq!(bw_error("You are not logged in."), PmError::NotLoggedIn);
        assert_eq!(bw_error("Vault is locked."), PmError::Locked);
        assert_eq!(bw_error("Not found."), PmError::NotFound);
        assert_eq!(bw_error("Syncing failed: x\nmehr"), PmError::Other("Syncing failed: x".into()));
    }

    #[test]
    fn passbolt_answers() {
        assert_eq!(pb_error("Error: logging in: failed MFA Challenge 3 times\n"), PmError::NeedCode);
        assert!(matches!(pb_error("Error: getting resource: Decrypting Secret Data: openpgp: incorrect key"), PmError::Other(_)), "richtige Passphrase, Eintrag nicht entschlüsselbar");
        assert!(matches!(pb_error("Error: logging in: Do Request: dial tcp: lookup x: no such host"), PmError::Other(_)), "Netzfehler");
        assert!(matches!(pb_error("Error: logging in: unable to unlock private key"), PmError::Unlock(_)));
        assert!(matches!(pb_error("Error: listing resources: resource name mfa-totp-server"), PmError::Other(_)), "„mfa“ außerhalb der Anmeldung");
        assert_eq!(pb_error("Error: logging in: authentication failed, check your private key and password"), PmError::Unlock("logging in: authentication failed, check your private key and password".into()));
        assert_eq!(pb_error("Error: getting resource: The resource does not exist."), PmError::NotFound);
        assert!(matches!(pb_error("Error: dial tcp: no such host"), PmError::Other(_)));
        let v = pb_json(&out(0, "\n\n[ {\"ID\": \"a-1\", \"Name\": \"x\"} ]", "")).unwrap();
        assert_eq!(text_at(&v, &["0", "id"]), "a-1", "Schlüssel ohne Rücksicht auf Groß-/Kleinschreibung");
    }

    #[test]
    fn config_roundtrip() {
        let c = Config { program: r"C:\Tools\bw <neu>.exe".into(), server: "https://vault.bitwarden.eu".into(), mfa: Mfa::None };
        assert_eq!(Config::from_xml(&c.to_xml(Provider::Bitwarden), Provider::Bitwarden), Some(c.clone()));
        assert_eq!(Config::from_xml(&c.to_xml(Provider::Bitwarden), Provider::Passbolt), None);
        let p = Config { program: String::new(), server: "https://pb.firma.de".into(), mfa: Mfa::Ask };
        assert_eq!(Config::from_xml(&p.to_xml(Provider::Passbolt), Provider::Passbolt), Some(p));
        assert_eq!(Config::from_xml("<PassboltConfig><Mfa>quatsch</Mfa></PassboltConfig>", Provider::Passbolt).unwrap().mfa, Mfa::None);
    }

    #[test]
    fn servers_and_ids() {
        assert!(server_ok("https://passbolt.firma.de") && server_ok("http://localhost:8080") && server_ok("http://127.0.0.1"));
        assert!(!server_ok("http://passbolt.firma.de") && !server_ok("https://") && !server_ok("ftp://x") && !server_ok("http://localhost.fremd.example"));
        assert!(valid_source_id("11111111-2222-4333-8444-555555555555") && !valid_source_id("") && !valid_source_id("a b") && !valid_source_id("--help"));
        assert!(!valid_source_id(&"a".repeat(65)) && !valid_source_id("x;calc"));
    }

    #[test]
    fn fetched_into_credential() {
        let mut c = Credential { user_name: "lokal".into(), key_file: "C:\\k".into(), ..Credential::new() };
        Fetched { user: String::new(), password: Zeroizing::new("pw".into()), ..Default::default() }.apply(&mut c);
        assert_eq!((c.user_name.as_str(), c.password.as_str(), c.key_file.as_str()), ("lokal", "pw", "C:\\k"));
        Fetched { user: "eintrag".into(), private_key: Zeroizing::new("-----BEGIN OPENSSH PRIVATE KEY-----\r\nX\r\n-----END OPENSSH PRIVATE KEY-----".into()), public_key: "ssh-ed25519 AAAA".into(), ..Default::default() }.apply(&mut c);
        assert_eq!(c.user_name, "eintrag");
        assert!(c.private_key.ends_with("-----\n") && !c.private_key.contains('\r') && c.key_file.is_empty());
    }
}
