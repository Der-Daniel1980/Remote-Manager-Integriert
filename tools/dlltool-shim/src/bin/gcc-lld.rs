//! Linker-Ersatz für die GNU-Toolchain: ruft den mitgelieferten gcc-Treiber auf, aber mit `-B<dir>`,
//! in dem `ld.exe` eine Kopie von LLVMs `ld.lld` ist (lld erkennt den MinGW-Modus an `-m i386pep`).
//! Grund: GNU-ld verträgt die von `dlltool-shim` erzeugten LLVM-Importbibliotheken nicht, wenn mehrere Crates
//! dieselbe DLL importieren. Einbinden: RUSTFLAGS="-C linker=<pfad>\gcc-lld.exe" (siehe build-windows.cmd).

use std::path::PathBuf;
use std::process::Command;

fn main() {
    let sysroot = Command::new("rustc").args(["--print", "sysroot"]).output().ok().map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string()).unwrap_or_default();
    let bin = PathBuf::from(sysroot).join("lib").join("rustlib").join("x86_64-pc-windows-gnu").join("bin");
    let gcc = bin.join("self-contained").join("x86_64-w64-mingw32-gcc.exe");

    // Verzeichnis neben dieser EXE mit ld.exe = Weiterleitung an rust-lld (bin/ld.rs)
    let exe = std::env::current_exe().expect("eigener Pfad");
    let dir = exe.parent().unwrap().join("lld-as-ld");
    let ld = dir.join("ld.exe");
    if !ld.exists() {
        // Cargo linkt parallel: über eine eigene Zwischendatei kopieren, sonst blockieren sich die Aufrufe gegenseitig
        std::fs::create_dir_all(&dir).expect("Ordner lld-as-ld");
        let tmp = dir.join(format!("ld-{}.tmp", std::process::id()));
        if std::fs::copy(exe.parent().unwrap().join("ld.exe"), &tmp).is_ok() && std::fs::rename(&tmp, &ld).is_err() {
            let _ = std::fs::remove_file(&tmp);
        }
        assert!(ld.exists(), "ld.exe nach {} kopieren fehlgeschlagen", dir.display());
    }

    let mut b = dir.to_string_lossy().to_string();
    if !b.ends_with('\\') {
        b.push('\\');
    }
    // lld kennt die impliziten Suchpfade von GNU-ld nicht -> MinGW-Bibliotheken der Toolchain explizit angeben
    let libs = bin.parent().unwrap().join("lib").join("self-contained");
    let status = Command::new(&gcc).arg(format!("-B{b}")).args(std::env::args().skip(1)).arg(format!("-L{}", libs.display())).status();
    match status {
        Ok(s) => std::process::exit(s.code().unwrap_or(1)),
        Err(e) => {
            eprintln!("gcc-lld: {} konnte nicht gestartet werden: {e}", gcc.display());
            std::process::exit(1);
        }
    }
}
