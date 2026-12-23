#!/usr/bin/env bash
# Baut die Windows-Programme unter Linux oder in WSL (Ziel x86_64-pc-windows-gnu), beide Fassungen aus denselben Quellen (docs/MODULE.md):
#   ./build-windows-wsl.sh          -> dist/windows (mit RustDesk) und dist/windows-ohne-rustdesk
#   ./build-windows-wsl.sh mit      -> nur dist/windows
#   ./build-windows-wsl.sh ohne     -> nur dist/windows-ohne-rustdesk
# Werkzeuge und Einstellungen: docs/KERN.md §3. Windows-Installer daraus: build-installer.ps1 (unter Windows)
set -euo pipefail
cd "$(dirname "$0")"
fassungen="${1:-mit ohne}"
[[ "$fassungen" =~ ^(mit|ohne|mit\ ohne)$ ]] || { echo "Aufruf: $0 [mit|ohne]" >&2; exit 2; }
export PATH="$HOME/.cargo/bin:$HOME/.local/bin:$PATH"

export CARGO_BUILD_JOBS="${CARGO_BUILD_JOBS:-8}"
if [[ "$fassungen" == mit* ]]; then
    # C-Bibliotheken des RustDesk-Kerns (Bild und Ton); fertige werden nicht neu gebaut
    export RM_KERN_BAU="${RM_KERN_BAU:-$HOME/.cache/rm-kern}"
    export VCPKG_ROOT="$RM_KERN_BAU"
    JOBS="$CARGO_BUILD_JOBS" kern/native/bauen.sh > /dev/null
    # Quellen der Bibliotheken holen, damit libsodium (fertig im Paket) gefunden wird
    cargo fetch --locked --target x86_64-pc-windows-gnu
    SODIUM_LIB_DIR="$(ls -d "${CARGO_HOME:-$HOME/.cargo}"/registry/src/*/libsodium-sys-*/mingw/win64 | head -1)"
    export SODIUM_LIB_DIR
fi

# Keine Pfade dieses Rechners (Benutzername) in die Programme übernehmen
cargo_home="${CARGO_HOME:-$HOME/.cargo}"
export RUSTFLAGS="--remap-path-prefix=$HOME=/build --remap-path-prefix=$cargo_home=/cargo --remap-path-prefix=$PWD=/remote-manager-integriert"
export CFLAGS_x86_64_pc_windows_gnu="-ffile-prefix-map=$HOME=/build" CXXFLAGS_x86_64_pc_windows_gnu="-ffile-prefix-map=$HOME=/build"
export RM_EMBED_ICON=1 # zig bringt lld mit, das .res-Dateien liest (build.rs)
for f in $fassungen; do
    if [[ "$f" == mit ]]; then
        module=() ziel=dist/windows
    else
        module=(--no-default-features --features rdp,mcp) ziel=dist/windows-ohne-rustdesk
    fi
    cargo-zigbuild zigbuild --release --locked --bins --target x86_64-pc-windows-gnu "${module[@]}"
    out="${CARGO_TARGET_DIR:-target}/x86_64-pc-windows-gnu/release"
    mkdir -p "$ziel"
    cp "$out"/remote-manager-integriert.exe "$out"/remote-manager-integriert-ssh.exe "$out"/remote-manager-integriert-cli.exe "$ziel"/
    # Steckt der RustDesk-Kern genau dort, wo er hingehört?
    tools/kern-pruefen.sh "$f" x86_64-pc-windows-gnu "$ziel"/*.exe
    echo "Fertig: $ziel"
done
