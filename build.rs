//! Bettet das Programmsymbol (src/icon.rs) in die Windows-EXEs ein: Es wird hier gezeichnet und als .res-Datei an den Linker
//! übergeben. lld (GNU-Toolchain mit tools\dlltool-shim, siehe build-windows.cmd) und link.exe (MSVC) lesen .res direkt.

#[path = "src/icon.rs"]
mod icon;

use std::path::PathBuf;

fn main() {
    // Welche Module (Cargo-Features) auf diesem System wirklich dabei sind. Dieselbe Bedingung wie in Cargo.toml
    let var = |k: &str| std::env::var(k).unwrap_or_default();
    let system = var("CARGO_CFG_TARGET_OS") == "windows" || (var("CARGO_CFG_TARGET_OS") == "linux" && var("CARGO_CFG_TARGET_ARCH") == "x86_64");
    let with = |feature: &str| system && std::env::var_os(format!("CARGO_FEATURE_{feature}")).is_some();
    let (rustdesk, rdp) = (with("RUSTDESK"), with("RDP"));
    // ki_kern: Sitzungen ohne Fenster für Claude, mit mindestens einer Art von Gegenstelle
    for (name, on) in [("rustdesk_kern", rustdesk), ("rdp_kern", rdp), ("ki_kern", with("MCP") && (rustdesk || rdp))] {
        println!("cargo:rustc-check-cfg=cfg({name})");
        if on {
            println!("cargo:rustc-cfg={name}");
        }
    }
    println!("cargo:rerun-if-changed=src/icon.rs");
    println!("cargo:rerun-if-env-changed=RM_EMBED_ICON");
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() != Ok("windows") {
        return;
    }
    let flags = std::env::var("CARGO_ENCODED_RUSTFLAGS").unwrap_or_default();
    if std::env::var("CARGO_CFG_TARGET_ENV").as_deref() == Ok("gnu") && !flags.contains("lld") && std::env::var_os("RM_EMBED_ICON").is_none() {
        println!("cargo:warning=Programmsymbol nicht eingebettet: GNU-ld liest keine .res-Dateien – build-windows.cmd oder build-windows-wsl.sh verwenden");
        return;
    }
    let res = PathBuf::from(std::env::var("OUT_DIR").unwrap()).join("icon.res");
    std::fs::write(&res, icon_res()).unwrap();
    println!("cargo:rustc-link-arg-bins={}", res.display());
}

/// .res-Datei: leerer Kopfeintrag, je Größe eine RT_ICON-Ressource (Nr. 1…n), dazu die Gruppe RT_GROUP_ICON Nr. 1
fn icon_res() -> Vec<u8> {
    const RT_ICON: u16 = 3;
    const RT_GROUP_ICON: u16 = 14;
    let mut res = Vec::new();
    entry(&mut res, 0, 0, &[]);
    let mut group = Vec::new();
    for v in [0u16, 1, icon::ICO_SIZES.len() as u16] {
        group.extend(v.to_le_bytes());
    }
    for (n, &size) in icon::ICO_SIZES.iter().enumerate() {
        let id = n as u16 + 1;
        let dib = icon::dib(size);
        let b = if size >= 256 { 0 } else { size as u8 };
        group.extend([b, b, 0, 0]);
        group.extend(1u16.to_le_bytes());
        group.extend(32u16.to_le_bytes());
        group.extend((dib.len() as u32).to_le_bytes());
        group.extend(id.to_le_bytes());
        entry(&mut res, RT_ICON, id, &dib);
    }
    entry(&mut res, RT_GROUP_ICON, 1, &group);
    res
}

/// RESOURCEHEADER mit Typ und Name als Nummer, Sprache neutral; Daten auf 4 Byte aufgefüllt
fn entry(res: &mut Vec<u8>, kind: u16, name: u16, data: &[u8]) {
    res.extend((data.len() as u32).to_le_bytes());
    res.extend(32u32.to_le_bytes());
    for v in [0xFFFF, kind, 0xFFFF, name] {
        res.extend(u16::to_le_bytes(v));
    }
    res.extend(0u32.to_le_bytes());
    res.extend((if kind == 0 { 0u16 } else { 0x1010 }).to_le_bytes()); // MOVEABLE | DISCARDABLE
    res.extend(0u16.to_le_bytes());
    res.extend(0u32.to_le_bytes());
    res.extend(0u32.to_le_bytes());
    res.extend_from_slice(data);
    while res.len() % 4 != 0 {
        res.push(0);
    }
}
