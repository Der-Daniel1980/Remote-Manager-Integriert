#!/usr/bin/env bash
# Baut die Windows-Programme unter Linux oder in WSL nach dist/windows (Ziel x86_64-pc-windows-gnu).
# Braucht: rustup target add x86_64-pc-windows-gnu, zig im PATH, cargo install --locked cargo-zigbuild
# Windows-Installer daraus: build-installer.ps1 (unter Windows)
set -euo pipefail
cd "$(dirname "$0")"
export PATH="$HOME/.cargo/bin:$HOME/.local/bin:$PATH"
# Keine Pfade dieses Rechners (Benutzername) in die Programme übernehmen
cargo_home="${CARGO_HOME:-$HOME/.cargo}"
export RUSTFLAGS="--remap-path-prefix=$HOME=/build --remap-path-prefix=$cargo_home=/cargo --remap-path-prefix=$PWD=/remote-manager-rustdesk"
export RM_EMBED_ICON=1 # zig bringt lld mit, das .res-Dateien liest (build.rs)
cargo-zigbuild zigbuild --release --locked --bins --target x86_64-pc-windows-gnu
out="${CARGO_TARGET_DIR:-target}/x86_64-pc-windows-gnu/release"
mkdir -p dist/windows
cp "$out"/remote-manager-rustdesk.exe "$out"/remote-manager-rustdesk-ssh.exe "$out"/remote-manager-rustdesk-cli.exe dist/windows/
echo "Fertig: dist/windows"
