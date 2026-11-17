//! `ld.exe` für gcc-lld: leitet an `rust-lld -flavor gnu` weiter (MinGW-Modus über `-m i386pep`).
//! gcc übergibt Startobjekte als nackte Namen (crt2.o, crtbegin.o); GNU-ld sucht sie selbst, lld nicht.
//! Deshalb werden sie über die -L-Pfade aufgelöst. crtbegin.o/crtend.o fehlen in der Rust-Toolchain –
//! bei x86_64 (SEH-Ausnahmebehandlung) sind sie leer und werden weggelassen.

use std::path::{Path, PathBuf};
use std::process::Command;

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let mut lib_dirs: Vec<PathBuf> = Vec::new();
    let mut i = 0;
    while i < args.len() {
        if let Some(d) = args[i].strip_prefix("-L") {
            if d.is_empty() {
                if let Some(n) = args.get(i + 1) {
                    lib_dirs.push(PathBuf::from(n));
                }
            } else {
                lib_dirs.push(PathBuf::from(d));
            }
        }
        i += 1;
    }

    let mut out: Vec<String> = Vec::new();
    for a in args {
        let is_bare_object = a.ends_with(".o") && !a.contains('/') && !a.contains('\\') && !a.starts_with('-');
        if is_bare_object && !Path::new(&a).exists() {
            match lib_dirs.iter().map(|d| d.join(&a)).find(|p| p.exists()) {
                Some(p) => out.push(p.to_string_lossy().to_string()),
                None if a == "crtbegin.o" || a == "crtend.o" => {}
                None => out.push(a),
            }
            continue;
        }
        out.push(a);
    }

    let sysroot = Command::new("rustc").args(["--print", "sysroot"]).output().ok().map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string()).unwrap_or_default();
    let lld = PathBuf::from(sysroot).join("lib").join("rustlib").join("x86_64-pc-windows-gnu").join("bin").join("rust-lld.exe");
    let status = Command::new(&lld).args(["-flavor", "gnu"]).args(&out).status();
    match status {
        Ok(s) => std::process::exit(s.code().unwrap_or(1)),
        Err(e) => {
            eprintln!("ld (lld): {} konnte nicht gestartet werden: {e}", lld.display());
            std::process::exit(1);
        }
    }
}
