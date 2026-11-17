//! Ersatz für binutils-dlltool beim Bauen unter Windows mit der GNU-Toolchain ohne MinGW-Assembler.
//! rustc ruft für `raw-dylib` (windows-sys ≥ 0.60) `dlltool -d <def> -D <dll> -l <lib> -m <machine> …` auf.
//! Dieser Ersatz erzeugt die Importbibliothek stattdessen mit `lld-link /lib /def:` aus der Rust-Toolchain.
//! Einbinden: RUSTFLAGS="-C dlltool=<pfad>\dlltool-shim.exe" (siehe build-windows.cmd).

use std::path::PathBuf;
use std::process::Command;

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let (mut def, mut dll, mut out, mut machine) = (None, None, None, String::from("x64"));
    let mut i = 0;
    while i < args.len() {
        let next = args.get(i + 1).cloned();
        match args[i].as_str() {
            "-d" | "--input-def" => { def = next; i += 1; }
            "-D" | "--dllname" => { dll = next; i += 1; }
            "-l" | "--output-lib" => { out = next; i += 1; }
            "-m" | "--machine" => {
                machine = match next.as_deref() { Some("i386") => "x86".into(), Some("arm64") | Some("aarch64") => "arm64".into(), _ => "x64".into() };
                i += 1;
            }
            "--temp-prefix" | "-t" => i += 1,
            _ => {}
        }
        i += 1;
    }
    let (Some(def), Some(out)) = (def, out) else {
        eprintln!("dlltool-shim: -d und -l werden benötigt");
        std::process::exit(2);
    };

    // llvm-lib braucht LIBRARY in der .def-Datei
    let mut text = std::fs::read_to_string(&def).unwrap_or_default();
    if !text.trim_start().to_uppercase().starts_with("LIBRARY") {
        if let Some(d) = &dll {
            text = format!("LIBRARY {d}\n{text}");
        }
    }
    let tmp_def = PathBuf::from(format!("{out}.shim.def"));
    std::fs::write(&tmp_def, text).expect("def schreiben");

    let lld = find_lld_link();
    let status = Command::new(&lld)
        .arg("/lib")
        .arg(format!("/def:{}", tmp_def.display()))
        .arg(format!("/out:{out}"))
        .arg(format!("/machine:{machine}"))
        .status();
    let _ = std::fs::remove_file(&tmp_def);
    match status {
        Ok(s) if s.success() => {}
        Ok(s) => std::process::exit(s.code().unwrap_or(1)),
        Err(e) => {
            eprintln!("dlltool-shim: {} konnte nicht gestartet werden: {e}", lld.display());
            std::process::exit(1);
        }
    }
}

fn find_lld_link() -> PathBuf {
    if let Ok(p) = std::env::var("DLLTOOL_SHIM_LLD") {
        return PathBuf::from(p);
    }
    // sysroot der aktiven Toolchain: <sysroot>\lib\rustlib\<host>\bin\gcc-ld\lld-link.exe
    let sysroot = Command::new("rustc").args(["--print", "sysroot"]).output().ok().map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string()).unwrap_or_default();
    let base = PathBuf::from(sysroot).join("lib").join("rustlib");
    for host in ["x86_64-pc-windows-gnu", "x86_64-pc-windows-msvc", "aarch64-pc-windows-gnullvm"] {
        let p = base.join(host).join("bin").join("gcc-ld").join("lld-link.exe");
        if p.exists() {
            return p;
        }
    }
    PathBuf::from("lld-link.exe")
}
