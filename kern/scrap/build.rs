//! Bindet die von kern/native/bauen.sh gebauten Bibliotheken ein und erzeugt deren Rust-Schnittstellen.
use std::{env, path::PathBuf};

fn main() {
    println!("cargo:rerun-if-env-changed=RM_KERN_BAU");
    let bau = env::var("RM_KERN_BAU").expect("RM_KERN_BAU fehlt – zuerst kern/native/bauen.sh (docs/KERN.md)");
    let linux = env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("linux");
    let root = PathBuf::from(bau).join("installed").join(if linux { "x64-linux" } else { "x64-windows-static" });
    // Bildschirmaufnahme: Windows über DXGI/GDI, Linux über X11
    println!("cargo:rustc-check-cfg=cfg(dxgi,quartz,x11)");
    println!("cargo:rustc-cfg={}", if linux { "x11" } else { "dxgi" });
    let headers = PathBuf::from(env::var_os("CARGO_MANIFEST_DIR").unwrap()).join("../rustdesk/libs/scrap/src/bindings");
    let out = PathBuf::from(env::var_os("OUT_DIR").unwrap());
    println!("cargo:rustc-link-search=native={}", root.join("lib").display());
    for lib in ["aom", "vpx", "yuv"] {
        println!("cargo:rustc-link-lib=static={lib}");
        println!("cargo:rerun-if-changed={}", root.join("lib").join(format!("lib{lib}.a")).display());
    }
    // Dieselben Auswahlregeln wie in libs/scrap/build.rs von RustDesk
    for (header, file, regex) in
        [("vpx_ffi.h", "vpx_ffi.rs", "^[vV].*"), ("aom_ffi.h", "aom_ffi.rs", "^(aom|AOM|OBU|AV1).*"), ("yuv_ffi.h", "yuv_ffi.rs", ".*")]
    {
        bindgen::builder()
            .header(headers.join(header).to_str().unwrap())
            .allowlist_type(regex)
            .allowlist_var(regex)
            .allowlist_function(regex)
            .rustified_enum(regex)
            .trust_clang_mangling(false)
            .layout_tests(false)
            .generate_comments(false)
            .clang_arg(format!("-I{}", root.join("include").display()))
            .generate()
            .expect(header)
            .write_to_file(out.join(file))
            .unwrap();
    }
}
