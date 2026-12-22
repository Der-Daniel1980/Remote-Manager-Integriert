//! machine-uid baut seinen C-Teil nur, wenn auf Windows gebaut wird; beim Bau unter Linux liefert ersatz/windows.rs die Funktion.
fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    println!("cargo:rerun-if-changed=STAND");
    println!("cargo:rustc-check-cfg=cfg(cross_build)");
    if !std::env::var("HOST").unwrap_or_default().contains("windows") {
        println!("cargo:rustc-cfg=cross_build");
    }
    // Version der RustDesk-Quellen: steht nur in kern/STAND
    let stand = std::fs::read_to_string("STAND").expect("kern/STAND");
    let version = stand.lines().find_map(|l| l.trim().strip_prefix("version=")).expect("version= in kern/STAND");
    println!("cargo:rustc-env=RM_KERN_VERSION={version}");
}
