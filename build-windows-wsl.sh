#!/usr/bin/env bash
# Baut die Windows-Programme unter Linux oder in WSL nach dist/windows (Ziel x86_64-pc-windows-gnu).
# Werkzeuge und Einstellungen: docs/KERN.md §3. Windows-Installer daraus: build-installer.ps1 (unter Windows)
set -euo pipefail
cd "$(dirname "$0")"
export PATH="$HOME/.cargo/bin:$HOME/.local/bin:$PATH"

# C-Bibliotheken des Sitzungskerns (Bild und Ton); fertige werden nicht neu gebaut
export RM_KERN_BAU="${RM_KERN_BAU:-$HOME/.cache/rm-kern}"
export VCPKG_ROOT="$RM_KERN_BAU"
export CARGO_BUILD_JOBS="${CARGO_BUILD_JOBS:-8}"
JOBS="$CARGO_BUILD_JOBS" kern/native/bauen.sh > /dev/null
# Quellen der Bibliotheken holen, damit libsodium (fertig im Paket) gefunden wird
cargo fetch --locked --target x86_64-pc-windows-gnu
SODIUM_LIB_DIR="$(ls -d "${CARGO_HOME:-$HOME/.cargo}"/registry/src/*/libsodium-sys-*/mingw/win64 | head -1)"
export SODIUM_LIB_DIR

# Keine Pfade dieses Rechners (Benutzername) in die Programme übernehmen
cargo_home="${CARGO_HOME:-$HOME/.cargo}"
export RUSTFLAGS="--remap-path-prefix=$HOME=/build --remap-path-prefix=$cargo_home=/cargo --remap-path-prefix=$PWD=/remote-manager-integriert"
export CFLAGS_x86_64_pc_windows_gnu="-ffile-prefix-map=$HOME=/build" CXXFLAGS_x86_64_pc_windows_gnu="-ffile-prefix-map=$HOME=/build"
export RM_EMBED_ICON=1 # zig bringt lld mit, das .res-Dateien liest (build.rs)
cargo-zigbuild zigbuild --release --locked --bins --target x86_64-pc-windows-gnu
out="${CARGO_TARGET_DIR:-target}/x86_64-pc-windows-gnu/release"
mkdir -p dist/windows
cp "$out"/remote-manager-integriert.exe "$out"/remote-manager-integriert-ssh.exe "$out"/remote-manager-integriert-cli.exe dist/windows/
echo "Fertig: dist/windows"
