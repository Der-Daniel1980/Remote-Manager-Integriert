//! remote-manager-ssh: startet ssh im Terminal. Aufruf durch den Remote Manager:  remote-manager-ssh run <paket>
//! - legt einen Schlüssel aus dem Tresor nur für die Dauer der Sitzung als Datei ab (nur für den Benutzer lesbar)
//! - beantwortet Kennwort-/Passphrase-Abfragen über SSH_ASKPASS jeweils höchstens einmal

use base64::Engine;
use base64::engine::general_purpose::STANDARD as B64;
use rmcore::sshpkg::{self, SshPackage};
use std::io::{BufRead, BufReader, Read, Write};
use std::net::TcpListener;
use std::path::PathBuf;
use std::process::Command;
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Arc, OnceLock};

static KEY_FILE: OnceLock<PathBuf> = OnceLock::new();

fn cleanup() {
    if let Some(p) = KEY_FILE.get() {
        sshpkg::wipe_and_delete(p);
    }
}

#[cfg(windows)]
fn install_handlers() {
    use windows_sys::Win32::System::Console::{SetConsoleCtrlHandler, CTRL_BREAK_EVENT, CTRL_C_EVENT};
    unsafe extern "system" fn handler(kind: u32) -> i32 {
        if kind == CTRL_C_EVENT || kind == CTRL_BREAK_EVENT {
            return 1; // ssh reagiert selbst
        }
        cleanup(); // Fenster/Tab geschlossen, Abmelden, Herunterfahren
        0
    }
    unsafe {
        SetConsoleCtrlHandler(Some(handler), 1);
    }
}

#[cfg(unix)]
static KEY_CPATH: OnceLock<std::ffi::CString> = OnceLock::new();

#[cfg(unix)]
fn install_handlers() {
    extern "C" fn on_signal(_: libc::c_int) {
        if let Some(p) = KEY_CPATH.get() {
            unsafe {
                libc::unlink(p.as_ptr());
            }
        }
        unsafe { libc::_exit(1) };
    }
    // Strg+C: eigener leerer Handler statt SIG_IGN – ein ignoriertes Signal würde an ssh vererbt
    extern "C" fn ignore(_: libc::c_int) {}
    unsafe {
        libc::signal(libc::SIGINT, ignore as *const () as libc::sighandler_t);
        libc::signal(libc::SIGHUP, on_signal as *const () as libc::sighandler_t);
        libc::signal(libc::SIGTERM, on_signal as *const () as libc::sighandler_t);
        libc::signal(libc::SIGQUIT, on_signal as *const () as libc::sighandler_t);
        // kein Speicherabbild (Core-Dump) mit Kennwort/Schlüssel
        libc::prctl(libc::PR_SET_DUMPABLE, 0, 0, 0, 0);
    }
}

/// Steuerzeichen entfernen, damit Namen keine Terminal-Steuersequenzen einschleusen können
fn plain(t: &str) -> String {
    t.chars().filter(|c| !c.is_control()).collect()
}

fn set_title(t: &str) {
    print!("\x1b]0;{}\x07", plain(t));
    let _ = std::io::stdout().flush();
}

fn wait_enter() {
    let mut s = String::new();
    let _ = std::io::stdin().read_line(&mut s);
}

/// Vergleich in konstanter Zeit (Token)
fn ct_eq(a: &[u8], b: &[u8]) -> bool {
    a.len() == b.len() && a.iter().zip(b).fold(0u8, |acc, (x, y)| acc | (x ^ y)) == 0
}

/// Antwortet auf SSH_ASKPASS-Anfragen (lokal, mit Token); Kennwort und Passphrase je höchstens einmal
fn start_askpass_server(password: String, passphrase: String, target_host: String) -> std::io::Result<(u16, String)> {
    let listener = TcpListener::bind(("127.0.0.1", 0))?;
    let port = listener.local_addr()?.port();
    let mut tok = [0u8; 24];
    rand::fill(&mut tok);
    let token = B64.encode(tok);
    let t2 = token.clone();
    let pw_uses = Arc::new(AtomicU32::new(0));
    let pp_uses = Arc::new(AtomicU32::new(0));
    std::thread::spawn(move || {
        for stream in listener.incoming().flatten() {
            // Schutz gegen hängende oder übergroße Anfragen anderer Prozesse auf dem Loopback-Port
            let _ = stream.set_read_timeout(Some(std::time::Duration::from_secs(3)));
            let mut reader = BufReader::new(match stream.try_clone() {
                Ok(s) => s,
                Err(_) => continue,
            })
            .take(8192);
            let (mut tline, mut pline) = (String::new(), String::new());
            if reader.read_line(&mut tline).is_err() || reader.read_line(&mut pline).is_err() {
                continue;
            }
            let prompt = String::from_utf8(B64.decode(pline.trim()).unwrap_or_default()).unwrap_or_default().to_lowercase();
            let mut answer: Option<&str> = None;
            // Ja/Nein-Abfragen (Hostschlüssel) nie mit einem Geheimnis beantworten
            if ct_eq(tline.trim().as_bytes(), t2.as_bytes()) && !prompt.contains("yes/no") {
                if prompt.contains("passphrase") {
                    if !passphrase.is_empty() && pp_uses.fetch_add(1, Ordering::SeqCst) == 0 {
                        answer = Some(&passphrase);
                    }
                } else if prompt.contains("password") || prompt.contains("passwort") || prompt.contains("kennwort") {
                    // ssh nennt den Host („user@host's password:“) – nur für den Zielhost antworten, nie für Zwischenstationen
                    let other_host = prompt.contains('@') && !target_host.is_empty() && !prompt.contains(&format!("@{target_host}"));
                    if !other_host && !password.is_empty() && pw_uses.fetch_add(1, Ordering::SeqCst) == 0 {
                        answer = Some(&password);
                    }
                }
            }
            let reply = match answer {
                Some(a) => format!("1 {}\n", B64.encode(a)),
                None => "0\n".into(),
            };
            let mut s = stream;
            let _ = s.write_all(reply.as_bytes());
        }
    });
    Ok((port, token))
}

fn run(pkg_path: &str) -> i32 {
    let pkg = match SshPackage::read_and_delete(std::path::Path::new(pkg_path)) {
        Ok(p) => p,
        Err(e) => {
            eprintln!("Startpaket konnte nicht gelesen werden: {e}");
            wait_enter();
            return 1;
        }
    };
    set_title(&format!("{} – SSH", pkg.title));
    install_handlers();

    let mut args = pkg.args.clone();
    let mut shown = pkg.args.clone();
    if !pkg.private_key.is_empty() {
        let path = rmcore::paths::secret_dir().join(format!("key-{}-{}", std::process::id(), rmcore::model::new_id()));
        let text = pkg.private_key.replace("\r\n", "\n").trim().to_string() + "\n";
        if let Err(e) = sshpkg::write_user_only(&path, text.as_bytes()) {
            eprintln!("Schlüsseldatei konnte nicht angelegt werden: {e}");
            wait_enter();
            return 1;
        }
        #[cfg(unix)]
        {
            let _ = KEY_CPATH.set(std::ffi::CString::new(path.to_string_lossy().as_bytes()).unwrap_or_default());
        }
        args.splice(0..0, ["-i".to_string(), path.to_string_lossy().to_string()]);
        shown.splice(0..0, ["-i".to_string(), "<Schlüssel aus dem Tresor>".to_string()]);
        let _ = KEY_FILE.set(path);
    }

    let mut cmd = Command::new(&pkg.ssh_exe);
    cmd.args(&args);
    let secrets = pkg.auto_fill && (!pkg.password.is_empty() || !pkg.passphrase.is_empty());
    if secrets {
        match start_askpass_server(pkg.password.clone(), pkg.passphrase.clone(), pkg.target_host.to_lowercase()) {
            Ok((port, token)) => {
                cmd.env("SSH_ASKPASS", rmcore::paths::sibling_exe("remote-manager"))
                    .env("SSH_ASKPASS_REQUIRE", "force")
                    .env("RM_ASKPASS_PORT", port.to_string())
                    .env("RM_ASKPASS_TOKEN", token);
            }
            Err(e) => eprintln!("Automatische Kennworteingabe nicht verfügbar: {e}"),
        }
    }
    println!("\x1b[90mRemote Manager · {}\nssh {}\x1b[0m", plain(&pkg.title), plain(&rmcore::cmdline::join(&shown)));

    let code = match cmd.status() {
        Ok(s) => s.code().unwrap_or(1),
        Err(e) => {
            eprintln!("ssh konnte nicht gestartet werden ({}): {e}", pkg.ssh_exe);
            1
        }
    };
    cleanup();
    if code != 0 && pkg.pause_on_error {
        println!("\nVerbindung beendet (Code {code}). Enter drücken zum Schließen …");
        wait_enter();
    }
    code
}

fn main() {
    let args: Vec<String> = std::env::args().collect();
    if args.len() >= 3 && args[1] == "run" {
        std::process::exit(run(&args[2]));
    }
    eprintln!("remote-manager-ssh wird vom Remote Manager gestartet und ist nicht zum direkten Aufruf gedacht.");
    std::process::exit(2);
}
