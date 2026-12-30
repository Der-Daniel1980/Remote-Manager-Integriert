//! Start echter Sitzungen: Windows mstsc / Linux FreeRDP für RDP, OpenSSH im Terminal für SSH, der installierte Client
//! für RustDesk.
//! Läuft in Hintergrund-Threads; Meldungen gehen über einen Kanal an die Oberfläche.

use crate::model::{Connection, Credential};
#[cfg(windows)]
use crate::model::{CLEANUP_AFTER_60, CLEANUP_KEEP, LAUNCH_FILE};
use crate::offen::{Open, Window};
use crate::options::Resolved;
use zeroize::Zeroizing;
use crate::sshpkg::SshPackage;
use crate::{cmdline, freerdp, paths, rdp, rdpsession, rustdesk, session};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::process::Command;
#[cfg(not(windows))]
use std::process::Stdio;
use std::sync::mpsc::Sender;
use std::sync::{Arc, Mutex};
use std::time::Duration;

pub enum Msg {
    Status(String),
    Error(String),
    /// Rückfrage; danach mit der Antwort noch einmal starten (nur RDP unter Linux)
    Ask(Box<Ask>),
    /// Ein RustDesk-Fenster ist angemeldet: Schlüssel des Geräts, für das das gespeicherte Kennwort gilt
    DeviceKey(DeviceKey),
}

/// Schlüssel eines Geräts, mit dem die Anmeldung geklappt hat
pub struct DeviceKey {
    /// Verbindung, ID und Server, für die das gilt
    pub connection: String,
    pub host: String,
    pub server: String,
    pub key: String,
}

/// Warum RDP nicht gestartet ist
enum RdpError {
    /// Das Programm des Systems ließ sich nicht aufrufen – IronRDP kann einspringen
    NoProgram(String),
    Other(String),
}

impl From<String> for RdpError {
    fn from(e: String) -> Self {
        RdpError::Other(e)
    }
}

pub struct Ask {
    pub job: Job,
    pub what: freerdp::Question,
}

#[derive(Clone)]
pub struct Job {
    pub conn: Connection,
    pub cred: Option<Credential>,
    pub opts: Resolved,
    pub cleanup: String,
    pub launch_mode: String,
    /// nur RustDesk: Fernsteuerung, Dateiübertragung oder Terminal
    pub action: rustdesk::Action,
    /// Server für die eingebaute RustDesk-Sitzung
    pub session: session::SessionServer,
    /// gespeichertes Kennwort für ein eingebautes RustDesk-Fenster; der installierte Client bekommt nie eins
    pub password: Zeroizing<String>,
    /// Schlüssel des Geräts, zu dem es gehört, falls schon bekannt
    pub device_key: String,
}

/// Weckt die Oberfläche, sobald eine Meldung im Kanal liegt (statt regelmäßig nachzusehen)
pub type Notify = Arc<dyn Fn() + Send + Sync>;

/// Laufende RDP-Sitzungen zu einem Ziel, die sich dessen Eintrag in der Windows-Anmeldeinformationsverwaltung teilen
#[derive(Default)]
#[cfg_attr(not(windows), allow(dead_code))]
struct Sessions {
    count: usize,
}

#[derive(Clone)]
pub struct Launcher {
    tx: Sender<Msg>,
    notify: Notify,
    /// laufende Sitzungen je TERMSRV-Ziel (Windows)
    #[cfg_attr(not(windows), allow(dead_code))]
    active: Arc<Mutex<HashMap<String, Sessions>>>,
    /// offene Fenster je Verbindung
    pub open: Open,
}

#[cfg(windows)]
static DEFAULT_RDP_LOCK: Mutex<()> = Mutex::new(());

pub fn find_in_path(name: &str) -> Option<PathBuf> {
    let path = std::env::var_os("PATH")?;
    // „.“ und andere relative Einträge nicht: Dann entschiede der gerade geöffnete Ordner, welches Programm startet
    for dir in std::env::split_paths(&path).filter(|d| d.is_absolute()) {
        let p = dir.join(name);
        if p.is_file() {
            return Some(p);
        }
        if cfg!(windows) {
            let p = dir.join(format!("{name}.exe"));
            if p.is_file() {
                return Some(p);
            }
        }
    }
    None
}

pub fn ssh_exe() -> String {
    if cfg!(windows) {
        let p = PathBuf::from(std::env::var("SystemRoot").unwrap_or_else(|_| "C:\\Windows".into())).join("System32\\OpenSSH\\ssh.exe");
        if p.exists() {
            return p.to_string_lossy().into();
        }
        return "ssh.exe".into();
    }
    "ssh".into()
}

pub fn ssh_keygen_exe() -> String {
    if cfg!(windows) {
        let p = PathBuf::from(std::env::var("SystemRoot").unwrap_or_else(|_| "C:\\Windows".into())).join("System32\\OpenSSH\\ssh-keygen.exe");
        if p.exists() {
            return p.to_string_lossy().into();
        }
        return "ssh-keygen.exe".into();
    }
    "ssh-keygen".into()
}

/// Windows-Remotedesktop
#[cfg(windows)]
pub fn mstsc() -> PathBuf {
    PathBuf::from(std::env::var("SystemRoot").unwrap_or_else(|_| "C:\\Windows".into())).join("System32\\mstsc.exe")
}

/// FreeRDP-Programm und Hauptversion (Linux). Was da ist, sich aber nicht aufrufen lässt, zählt nicht.
pub fn find_freerdp() -> Option<(PathBuf, u32)> {
    for name in ["xfreerdp3", "xfreerdp", "sdl-freerdp3", "sdl-freerdp", "wlfreerdp3", "wlfreerdp"] {
        if let Some(p) = find_in_path(name) {
            let Ok(out) = Command::new(&p).arg("--version").output() else { continue };
            // 126/127: nicht ausführbar bzw. Bibliothek fehlt
            if matches!(out.status.code(), Some(126 | 127)) {
                continue;
            }
            let text = String::from_utf8_lossy(&out.stdout).to_string() + &String::from_utf8_lossy(&out.stderr);
            let major = text
                .split("version ")
                .nth(1)
                .and_then(|r| r.split('.').next())
                .and_then(|m| m.trim().parse().ok())
                .unwrap_or(if name.ends_with('3') { 3 } else { 2 });
            return Some((p, major));
        }
    }
    None
}

#[cfg(windows)]
pub fn windows_terminal() -> Option<PathBuf> {
    let p = dirs::data_local_dir()?.join("Microsoft\\WindowsApps\\wt.exe");
    p.exists().then_some(p)
}

pub fn is_pid_alive(pid: u32) -> bool {
    #[cfg(windows)]
    unsafe {
        use windows_sys::Win32::Foundation::CloseHandle;
        use windows_sys::Win32::System::Threading::{GetExitCodeProcess, OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION};
        let h = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
        if h.is_null() {
            return false;
        }
        let mut code = 0u32;
        let ok = GetExitCodeProcess(h, &mut code);
        CloseHandle(h);
        ok != 0 && code == 259
    }
    #[cfg(not(windows))]
    {
        Path::new(&format!("/proc/{pid}")).exists()
    }
}

/// Reste früherer Läufe entfernen (Startpakete, Schlüsseldateien, Windows-Anmeldungen ohne laufendes mstsc)
pub fn sweep_leftovers() {
    let dir = paths::secret_dir();
    if let Ok(rd) = std::fs::read_dir(&dir) {
        for e in rd.flatten() {
            let name = e.file_name().to_string_lossy().to_string();
            let old = e.metadata().and_then(|m| m.modified()).map(|t| t.elapsed().unwrap_or_default() > Duration::from_secs(300)).unwrap_or(true);
            if (name.starts_with("ssh-") || name.starts_with("pub-") || name.starts_with("gen-")) && old {
                crate::sshpkg::wipe_and_delete(&e.path());
            }
            // Ordner eines abgebrochenen HTTP-Aufrufs: die Antwort darin kann ein App-Passwort oder Token enthalten
            if name.starts_with("curl-") && old {
                for f in ["body.in", "body.out", "headers.out"] {
                    crate::sshpkg::wipe_and_delete(&e.path().join(f));
                }
                let _ = std::fs::remove_dir(e.path());
            }
            if let Some(rest) = name.strip_prefix("key-") {
                let pid: u32 = rest.split('-').next().and_then(|p| p.parse().ok()).unwrap_or(0);
                if pid == 0 || !is_pid_alive(pid) {
                    crate::sshpkg::wipe_and_delete(&e.path());
                }
            }
        }
    }
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        let running = Command::new("tasklist")
            .args(["/FI", "IMAGENAME eq mstsc.exe", "/NH"])
            .creation_flags(crate::platform::CREATE_NO_WINDOW)
            .output()
            // lässt sich das nicht sicher feststellen (tasklist fehlgeschlagen), gilt mstsc als laufend – sonst würden
            // Anmeldungen laufender Sitzungen entfernt
            .map(|o| !o.status.success() || String::from_utf8_lossy(&o.stdout).to_lowercase().contains("mstsc.exe"))
            .unwrap_or(true);
        if !running {
            for e in crate::platform::cred_enumerate("TERMSRV/*") {
                if e.is_ours() && e.kind == crate::platform::TYPE_GENERIC && e.persist == crate::platform::PERSIST_SESSION {
                    remove_credential(&e.target);
                }
            }
            // Sicherungen, deren Sitzungseintrag schon weg ist (Windows entfernt ihn beim Abmelden)
            for e in crate::platform::cred_enumerate(&format!("{BACKUP_PREFIX}*")) {
                if let Some(target) = e.target.strip_prefix(BACKUP_PREFIX) {
                    restore_backup(target);
                }
            }
            let _ = std::fs::remove_dir_all(paths::local_dir().join("rdp"));
        }
    }
}

impl Launcher {
    pub fn new(tx: Sender<Msg>, notify: Notify) -> Self {
        Launcher { tx, notify, active: Arc::new(Mutex::new(HashMap::new())), open: Open::default() }
    }

    fn send(&self, m: Msg) {
        let _ = self.tx.send(m);
        (self.notify)();
    }

    pub fn start(&self, job: Job) {
        let me = self.clone();
        // schon hier, damit auch ein sofort folgender zweiter Start davon weiß; bei allem anderen endet der Eintrag mit dem Thread
        let window = self.open.enter(&job.conn.id, job.action);
        std::thread::spawn(move || {
            let name = job.conn.name.clone();
            let kind = match job.action {
                rustdesk::Action::Control => job.conn.kind.clone(),
                other => format!("{}-{}", job.conn.kind, other.label()),
            };
            // eingestellt war das Programm des Systems, es läuft aber IronRDP: in der Statuszeile sagen, warum
            let mut instead = String::new();
            let mut builtin = |job: &Job| {
                if job.opts.get(crate::options::RDP_CLIENT) != "builtin" {
                    instead = format!(" mit IronRDP, weil {} hier nicht verfügbar ist", rdpsession::SYSTEM_NAME);
                }
                rdpsession::Params::new(&job.conn, job.cred.as_ref(), &job.opts).and_then(|p| rdpsession::start(&p, window.clone()))
            };
            let res = if job.conn.is_rdp() && rdpsession::wanted(&job.opts) {
                builtin(&job)
            } else if job.conn.is_rdp() {
                #[cfg(not(windows))]
                if rdp::freerdp_needs_login(&job.opts) && !job.cred.as_ref().is_some_and(|c| !c.user_name.is_empty() && !c.password.is_empty()) {
                    me.send(Msg::Status(format!("Anmeldung für „{name}“ eingeben")));
                    return me.send(Msg::Ask(Box::new(Ask { job, what: freerdp::Question::Login { error: String::new() } })));
                }
                match me.start_rdp(job.clone(), window.clone()) {
                    Err(RdpError::NoProgram(_)) if rdpsession::available() => builtin(&job),
                    Err(RdpError::NoProgram(e) | RdpError::Other(e)) => Err(e),
                    Ok(()) => Ok(()),
                }
            } else if job.conn.is_rustdesk() && let Some(kind) = session::kind_for(job.action, &job.conn.host) {
                let params = session::Params { kind, id: job.conn.host.clone(), name: job.conn.name.clone(), server: job.session.clone(), password: job.password.clone(), device_key: job.device_key.clone(), stored: false };
                let (to, connection, host, server) = (me.clone(), job.conn.id.clone(), job.conn.host.clone(), job.session.key.clone());
                session::start(&params, window.clone(), move |key| to.send(Msg::DeviceKey(DeviceKey { connection: connection.clone(), host: host.clone(), server: server.clone(), key })))
            } else if job.conn.is_rustdesk() {
                rustdesk::start(&job.conn.host, job.action)
            } else {
                me.start_ssh(job)
            };
            me.send(match res {
                Ok(()) => Msg::Status(format!("{kind} gestartet{instead}: {name}  ({})", chrono::Local::now().format("%H:%M:%S"))),
                Err(e) => Msg::Error(format!("{kind}-Verbindung „{name}“ konnte nicht gestartet werden:\n\n{e}")),
            });
        });
    }

    // ---------------- RDP: Windows ----------------

    #[cfg(windows)]
    fn start_rdp(&self, job: Job, window: Window) -> Result<(), RdpError> {
        use crate::platform::*;
        use std::os::windows::process::CommandExt;
        let c = &job.conn;
        if let Some(p) = crate::model::host_problem(&c.host) {
            return Err(p.into());
        }
        let o = &job.opts;
        let target = format!("TERMSRV/{}", c.host.trim());
        let passes = o.get("logon") == "normal" && job.cred.as_ref().is_some_and(|cr| !cr.password.is_empty());
        let keep = job.cleanup == CLEANUP_KEEP;
        let track = passes && !keep;
        if passes {
            let cr = job.cred.as_ref().unwrap();
            // Schreiben und Zählen unter derselben Sperre wie das spätere Entfernen: sonst könnte eine gerade endende
            // Sitzung den Eintrag löschen, den diese neue eben geschrieben hat.
            let mut map = self.active.lock().unwrap_or_else(|e| e.into_inner());
            if track {
                back_up_credential(&target)?;
            }
            cred_write(&target, &cr.rdp_user(), &cr.password, if keep { PERSIST_LOCAL_MACHINE } else { PERSIST_SESSION }, MARKER)?;
            if track {
                map.entry(target.clone()).or_default().count += 1;
            }
        }
        // Scheitert der Start danach, den Eintrag wieder freigeben – ein Kennwort soll keinen fehlgeschlagenen Start überleben
        let give_up = |e: String| -> String {
            if track {
                release(&self.active, &target);
            }
            e
        };
        let lines = rdp::build_lines(c, job.cred.as_ref(), o);
        let switches = rdp::mstsc_switches(o);
        let mstsc = mstsc();

        let mut temp_file = None;
        let child = if job.launch_mode == LAUNCH_FILE {
            let safe: String = c.name.chars().map(|ch| if "\\/:*?\"<>|".contains(ch) { '_' } else { ch }).collect();
            let dir = paths::local_dir().join("rdp").join(&crate::model::new_id()[..8]);
            std::fs::create_dir_all(&dir).map_err(|e| give_up(e.to_string()))?;
            let file = dir.join(format!("{}.rdp", if safe.trim().is_empty() { "Verbindung" } else { safe.trim() }));
            std::fs::write(&file, rdp::to_bytes(&lines)).map_err(|e| give_up(e.to_string()))?;
            temp_file = Some(file.clone());
            Command::new(&mstsc).arg(&file).args(&switches).creation_flags(0).spawn()
        } else {
            start_via_default_rdp(&mstsc, c, &lines, &switches)
        };
        let mut child = match child {
            Ok(ch) => ch,
            Err(e) => return Err(RdpError::NoProgram(give_up(format!("mstsc konnte nicht gestartet werden: {e}")))),
        };

        window.started(child.id());
        let active = self.active.clone();
        let after60 = job.cleanup == CLEANUP_AFTER_60;
        std::thread::spawn(move || {
            if track && after60 {
                std::thread::sleep(Duration::from_secs(60));
                release(&active, &target);
                let _ = child.wait();
            } else {
                let _ = child.wait();
                if track {
                    release(&active, &target);
                }
            }
            if let Some(f) = temp_file {
                let _ = std::fs::remove_file(&f);
                let _ = f.parent().map(std::fs::remove_dir);
            }
            drop(window);
        });
        Ok(())
    }

    // ---------------- RDP: Linux (FreeRDP) ----------------

    #[cfg(not(windows))]
    fn start_rdp(&self, job: Job, window: Window) -> Result<(), RdpError> {
        use std::io::{BufRead, Write};
        let c = &job.conn;
        if let Some(p) = crate::model::host_problem(&c.host) {
            return Err(p.into());
        }
        let (exe, major) = find_freerdp().ok_or_else(|| RdpError::NoProgram("FreeRDP wurde nicht gefunden. Bitte installieren, z. B.\n  sudo apt install freerdp3-x11   (Debian/Ubuntu/Kubuntu)\n  sudo dnf install freerdp        (Fedora)\n  sudo pacman -S freerdp          (Arch)".into()))?;
        let pw = job.cred.as_ref().map(|cr| cr.password.clone()).unwrap_or_default();
        let with_pw = rdp::freerdp_needs_login(&job.opts);
        let args = rdp::freerdp_args(c, job.cred.as_ref(), &job.opts, major, with_pw);
        let mut child = Command::new(&exe)
            .args(&args)
            .stdin(Stdio::piped())
            .stdout(Stdio::null())
            .stderr(Stdio::piped())
            .spawn()
            .map_err(|e| RdpError::NoProgram(format!("{} konnte nicht gestartet werden: {e}", exe.display())))?;
        if let Some(mut stdin) = child.stdin.take() {
            if with_pw {
                let _ = stdin.write_all(format!("{pw}\n").as_bytes());
            }
        }
        window.started(child.id());
        let me = self.clone();
        std::thread::spawn(move || {
            let started = std::time::Instant::now();
            // eine Sitzung kann Tage laufen: nur die letzten Zeilen aufheben
            let mut last = std::collections::VecDeque::new();
            if let Some(e) = child.stderr.take() {
                for line in std::io::BufReader::new(e).split(b'\n').map_while(Result::ok) {
                    if last.len() == 60 {
                        last.pop_front();
                    }
                    let line = String::from_utf8_lossy(&line).into_owned();
                    let give_up = started.elapsed() < Duration::from_secs(20) && freerdp::microphone_failed(&line);
                    last.push_back(line);
                    if give_up {
                        let _ = child.kill();
                        break;
                    }
                }
            }
            let code = child.wait().ok().and_then(|s| s.code());
            drop(window);
            let err = Vec::from(last).join("\n");
            let how = freerdp::Started { nla: with_pw, tofu: job.opts.get("authlevel") == "2", seconds: started.elapsed().as_secs() };
            match freerdp::end(code, &err, &how) {
                freerdp::End::Quiet => {}
                freerdp::End::Ask(what) => me.send(Msg::Ask(Box::new(Ask { job, what }))),
                freerdp::End::Error(e) => me.send(Msg::Error(format!("RDP-Verbindung „{}“:\n\n{e}", job.conn.name))),
            }
        });
        Ok(())
    }

    // ---------------- SSH ----------------

    fn start_ssh(&self, job: Job) -> Result<(), String> {
        let c = &job.conn;
        if let Some(p) = crate::model::host_problem(&c.host) {
            return Err(p);
        }
        let helper = paths::sibling_exe("remote-manager-integriert-ssh");
        if !helper.exists() {
            return Err(format!("{} fehlt neben dem Programm.", helper.display()));
        }
        let o = &job.opts;
        let mut pkg = SshPackage::default();
        pkg.title = c.name.clone();
        pkg.ssh_exe = ssh_exe();
        pkg.auto_fill = o.get("autofill") == "1";
        pkg.pause_on_error = o.get("keeppause") == "1";
        let a = &mut pkg.args;
        if c.port > 0 && c.port != 22 {
            a.extend(["-p".into(), c.port.to_string()]);
        }
        if let Some(cr) = &job.cred {
            if !cr.user_name.is_empty() {
                a.extend(["-l".into(), cr.user_name.clone()]);
            }
            if !cr.private_key.is_empty() {
                pkg.private_key = cr.private_key.clone();
                a.extend(["-o".into(), "IdentitiesOnly=yes".into()]);
            } else if !cr.key_file.is_empty() {
                a.extend(["-i".into(), cr.key_file.clone(), "-o".into(), "IdentitiesOnly=yes".into()]);
            }
            if pkg.auto_fill {
                pkg.password = cr.password.clone();
                pkg.passphrase = cr.key_passphrase.clone();
            }
        }
        let hk = match o.get("hostkey") {
            "accept-new" => "accept-new",
            "no" => "no",
            _ => "ask",
        };
        a.extend(["-o".into(), format!("StrictHostKeyChecking={hk}")]);
        let ka = o.get("keepalive");
        if !ka.is_empty() && ka != "0" {
            a.extend(["-o".into(), format!("ServerAliveInterval={ka}")]);
        }
        for (k, flag) in [("compression", "-C"), ("agentfwd", "-A"), ("x11", "-X")] {
            if o.get(k) == "1" {
                a.push(flag.into());
            }
        }
        let jump = o.get("jump").trim();
        if !jump.is_empty() {
            if let Some(p) = crate::model::jump_problem(jump) {
                return Err(p);
            }
            a.extend(["-J".into(), jump.into()]);
        }
        // Über Jump-Host/ProxyCommand könnte ein Zwischenserver nach dem Kennwort fragen → dann nicht automatisch eingeben
        if !jump.is_empty() || o.get("extra").to_lowercase().contains("proxy") {
            pkg.password.clear();
        }
        pkg.target_host = c.host.trim().to_string();
        for raw in o.get("forwards").lines() {
            let parts = cmdline::split(raw);
            if parts.is_empty() {
                continue;
            }
            let kind = parts[0].trim_start_matches('-').to_uppercase();
            if ["L", "R", "D"].contains(&kind.as_str()) && parts.len() >= 2 {
                a.extend([format!("-{kind}"), parts[1].clone()]);
            }
        }
        a.extend(cmdline::split(o.get("extra")));
        let cmd = o.get("command").trim().to_string();
        if !cmd.is_empty() {
            a.push("-t".into());
        }
        a.push("--".into()); // Ende der Optionen (zusätzlich zur Hostprüfung)
        a.push(c.host.trim().into());
        if !cmd.is_empty() {
            a.push(cmd);
        }

        let pkg_path = pkg.write()?;
        let title = c.name.replace(';', ",");
        let res = open_terminal(&helper, &pkg_path, &title, o.get("terminal"));
        if let Err(e) = res {
            crate::sshpkg::wipe_and_delete(&pkg_path);
            return Err(e);
        }
        std::thread::spawn(move || {
            std::thread::sleep(Duration::from_secs(120));
            crate::sshpkg::wipe_and_delete(&pkg_path);
        });
        Ok(())
    }
}

#[cfg(windows)]
fn start_via_default_rdp(mstsc: &Path, c: &Connection, lines: &[rdp::Line], switches: &[String]) -> std::io::Result<std::process::Child> {
    use std::io::Write;
    let _guard = DEFAULT_RDP_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let docs = dirs::document_dir().unwrap_or_else(|| PathBuf::from("."));
    std::fs::create_dir_all(&docs)?;
    let path = docs.join("Default.rdp");
    let previous = std::fs::read(&path).ok();
    let original = paths::data_dir().join("Default.rdp.original");
    if let Some(p) = &previous {
        if !original.exists() {
            let _ = std::fs::write(&original, p);
        }
    }
    let ours = rdp::to_bytes(lines);
    let write = |content: &[u8]| -> std::io::Result<()> {
        // nicht kürzend öffnen: CREATE_ALWAYS scheitert bei versteckten Dateien
        let mut f = std::fs::OpenOptions::new().write(true).create(true).truncate(false).open(&path)?;
        f.set_len(0)?;
        f.write_all(content)
    };
    write(&ours)?;
    let mut args = vec![format!("/v:{}", rdp::host_port(c))];
    args.extend(switches.iter().cloned());
    let child = Command::new(mstsc).args(&args).spawn();
    if let Ok(ch) = &child {
        crate::platform::wait_for_input_idle(ch, 15000);
        std::thread::sleep(Duration::from_millis(1500));
    }
    // vorherigen Stand zurückschreiben, sofern mstsc die Datei nicht inzwischen selbst geändert hat
    if std::fs::read(&path).ok().as_deref() == Some(&ours[..]) {
        match &previous {
            Some(p) => {
                let _ = write(p);
            }
            None => {
                let _ = std::fs::remove_file(&path);
            }
        }
    }
    child
}

/// Unter diesem Namen (davor gestellt) liegt der eigene Eintrag des Benutzers, solange unserer an seiner Stelle steht –
/// ebenfalls in der Windows-Anmeldeinformationsverwaltung. Nur im Speicher gemerkt, wäre er verloren, wenn der Remote
/// Manager vor der RDP-Sitzung beendet wird.
#[cfg(windows)]
const BACKUP_PREFIX: &str = "RemoteManagerIntegriert-Sicherung:";

/// Vor dem Überschreiben: den eigenen Eintrag des Benutzers sichern. Steht dort unserer (oder nichts), bleibt eine
/// Sicherung aus einer früheren Sitzung unangetastet.
#[cfg(windows)]
fn back_up_credential(target: &str) -> Result<(), String> {
    use crate::platform::*;
    match cred_read(target, TYPE_GENERIC).filter(|e| !e.is_ours()) {
        Some(e) => cred_write(&format!("{BACKUP_PREFIX}{target}"), &e.user, &e.secret, e.persist, &e.comment)
            .map_err(|e| format!("Die in Windows gespeicherte Anmeldung für diesen Host lässt sich nicht sichern ({e}).")),
        None => Ok(()),
    }
}

/// Unseren Eintrag entfernen und den des Benutzers wiederherstellen, falls es einen gab
#[cfg(windows)]
fn remove_credential(target: &str) {
    use crate::platform::*;
    if cred_read(target, TYPE_GENERIC).is_some_and(|e| e.is_ours()) {
        cred_delete(target, TYPE_GENERIC);
    }
    restore_backup(target);
}

/// Sicherung zurückschreiben. Steht am Ziel inzwischen ein anderer Eintrag, gilt der – die Sicherung ist dann überholt.
#[cfg(windows)]
fn restore_backup(target: &str) {
    use crate::platform::*;
    let backup = format!("{BACKUP_PREFIX}{target}");
    let Some(b) = cred_read(&backup, TYPE_GENERIC) else { return };
    if cred_read(target, TYPE_GENERIC).is_some() || cred_write(target, &b.user, &b.secret, b.persist, &b.comment).is_ok() {
        cred_delete(&backup, TYPE_GENERIC);
    }
}

#[cfg(windows)]
fn release(active: &Arc<Mutex<HashMap<String, Sessions>>>, target: &str) {
    let mut map = active.lock().unwrap_or_else(|e| e.into_inner());
    let Some(s) = map.get_mut(target) else { return };
    s.count = s.count.saturating_sub(1);
    if s.count == 0 {
        map.remove(target);
        remove_credential(target);
    }
}

#[cfg(windows)]
fn open_terminal(helper: &Path, pkg: &Path, title: &str, mode: &str) -> Result<(), String> {
    use std::os::windows::process::CommandExt;
    let helper_s = helper.to_string_lossy().to_string();
    let pkg_s = pkg.to_string_lossy().to_string();
    if mode != "console" {
        if let Some(wt) = windows_terminal() {
            let w = if mode == "wt-window" { "new" } else { "RemoteManagerIntegriert" };
            let args = format!(
                "-w {w} new-tab --title {} --suppressApplicationTitle -- {} run {}",
                cmdline::quote(title),
                cmdline::quote(&helper_s),
                cmdline::quote(&pkg_s)
            );
            return Command::new(wt).raw_arg(args).spawn().map(|_| ()).map_err(|e| format!("Windows Terminal: {e}"));
        }
    }
    const CREATE_NEW_CONSOLE: u32 = 0x10;
    Command::new(helper).args(["run", &pkg_s]).creation_flags(CREATE_NEW_CONSOLE).spawn().map(|_| ()).map_err(|e| e.to_string())
}

#[cfg(not(windows))]
fn open_terminal(helper: &Path, pkg: &Path, title: &str, mode: &str) -> Result<(), String> {
    let h = helper.to_string_lossy().to_string();
    let p = pkg.to_string_lossy().to_string();
    let mut tries: Vec<(String, Vec<String>)> = Vec::new();
    if mode != "console" {
        let mut a = vec![];
        if mode == "wt-tab" {
            a.push("--new-tab".to_string());
        }
        a.extend(["-p".into(), format!("tabtitle={title}"), "-e".into(), h.clone(), "run".into(), p.clone()]);
        tries.push(("konsole".into(), a));
    }
    tries.push(("x-terminal-emulator".into(), vec!["-T".into(), title.into(), "-e".into(), h.clone(), "run".into(), p.clone()]));
    tries.push(("gnome-terminal".into(), vec!["--title".into(), title.into(), "--".into(), h.clone(), "run".into(), p.clone()]));
    tries.push(("xfce4-terminal".into(), vec!["-T".into(), title.into(), "-x".into(), h.clone(), "run".into(), p.clone()]));
    tries.push(("konsole".into(), vec!["-e".into(), h.clone(), "run".into(), p.clone()]));
    tries.push(("xterm".into(), vec!["-T".into(), title.into(), "-e".into(), h.clone(), "run".into(), p.clone()]));
    for (exe, args) in tries {
        if let Some(path) = find_in_path(&exe) {
            // auf das Ende warten (in einem eigenen Thread), sonst bleibt je Start ein beendeter Prozess als Zombie stehen
            return Command::new(path)
                .args(&args)
                .stdin(Stdio::null())
                .spawn()
                .map(|mut child| {
                    std::thread::spawn(move || {
                        let _ = child.wait();
                    });
                })
                .map_err(|e| format!("{exe}: {e}"));
        }
    }
    Err("Kein Terminalprogramm gefunden (konsole, gnome-terminal, xterm …).".into())
}

#[cfg(all(test, windows))]
mod tests {
    use super::*;
    use crate::platform::*;

    /// Der eigene Windows-Eintrag des Benutzers übersteht eine Sitzung, auch wenn der Remote Manager vorher beendet wird.
    /// Benutzt nur einen eigenen, erfundenen Hostnamen.
    #[test]
    fn users_own_credential_survives() {
        let target = format!("TERMSRV/rm-test-{}.invalid", crate::model::new_id());
        let backup = format!("{BACKUP_PREFIX}{target}");
        let read = || cred_read(&target, TYPE_GENERIC).map(|e| (e.user.clone(), e.secret.clone(), e.persist, e.comment.clone()));
        let ours = || {
            back_up_credential(&target).unwrap();
            cred_write(&target, "rm", "von uns", PERSIST_SESSION, MARKER).unwrap();
        };
        let own = Some(("ich".to_string(), "meins".to_string(), PERSIST_LOCAL_MACHINE, "Notiz".to_string()));

        // kein eigener Eintrag: danach ist nichts übrig
        ours();
        remove_credential(&target);
        assert!(read().is_none() && cred_read(&backup, TYPE_GENERIC).is_none());

        // eigener Eintrag, zwei Starts nacheinander (dazwischen könnte das Programm beendet worden sein)
        cred_write(&target, "ich", "meins", PERSIST_LOCAL_MACHINE, "Notiz").unwrap();
        ours();
        ours();
        assert_eq!(read().unwrap().1, "von uns");
        remove_credential(&target);
        assert_eq!(read(), own);
        assert!(cred_read(&backup, TYPE_GENERIC).is_none(), "Sicherung aufgeräumt");

        // Windows hat unseren Sitzungseintrag beim Abmelden entfernt
        ours();
        cred_delete(&target, TYPE_GENERIC);
        restore_backup(&target);
        assert_eq!(read(), own);

        // der Benutzer hat inzwischen selbst einen neuen gespeichert: der bleibt
        ours();
        cred_write(&target, "ich", "neu", PERSIST_LOCAL_MACHINE, "").unwrap();
        remove_credential(&target);
        assert_eq!(read().unwrap().1, "neu");
        assert!(cred_read(&backup, TYPE_GENERIC).is_none());
        cred_delete(&target, TYPE_GENERIC);
    }
}
