#!/usr/bin/env bash
# Baut Remote Manager RustDesk unter Linux. Mit „install“ zusätzlich nach ~/.local (Programm, KDE-Startmenü, Symbol).
#   ./build-linux.sh            -> target/release/remote-manager-rustdesk (+ remote-manager-rustdesk-ssh, remote-manager-rustdesk-cli)
#   ./build-linux.sh install    -> zusätzlich ~/.local/bin, ~/.local/share/applications, Symbol
set -euo pipefail
cd "$(dirname "$0")"

if ! command -v cargo >/dev/null; then
    echo "Rust fehlt. Installation (ohne root):  curl --proto '=https' --tlsv1.2 -sSf https://sh.rustup.rs | sh"
    exit 1
fi
if ! command -v cc >/dev/null; then
    echo "C-Linker fehlt (z. B. „sudo apt install build-essential“ bzw. „sudo dnf install gcc“)."
    exit 1
fi

cargo build --release

if [[ "${1:-}" == "install" ]]; then
    install -Dm755 target/release/remote-manager-rustdesk      "$HOME/.local/bin/remote-manager-rustdesk"
    install -Dm755 target/release/remote-manager-rustdesk-ssh  "$HOME/.local/bin/remote-manager-rustdesk-ssh"
    install -Dm755 target/release/remote-manager-rustdesk-cli  "$HOME/.local/bin/remote-manager-rustdesk-cli"
    install -Dm644 packaging/remote-manager-rustdesk.desktop   "$HOME/.local/share/applications/remote-manager-rustdesk.desktop"
    install -Dm644 packaging/remote-manager-rustdesk.png       "$HOME/.local/share/icons/hicolor/256x256/apps/remote-manager-rustdesk.png"
    command -v update-desktop-database >/dev/null && update-desktop-database "$HOME/.local/share/applications" || true
    echo "Installiert: ~/.local/bin/remote-manager-rustdesk (Startmenü: „Remote Manager RustDesk“)."
fi

missing=()
command -v xfreerdp3 >/dev/null || command -v xfreerdp >/dev/null || command -v sdl-freerdp3 >/dev/null || missing+=("FreeRDP (RDP)")
command -v ssh >/dev/null || missing+=("OpenSSH-Client")
command -v konsole >/dev/null || missing+=("Konsole (oder anderes Terminal)")
command -v rustdesk >/dev/null || missing+=("RustDesk (nur für RustDesk-Verbindungen)")
command -v secret-tool >/dev/null || missing+=("secret-tool (nur für „automatisch entsperren“)")
if ((${#missing[@]})); then
    echo
    echo "Zur Laufzeit fehlen noch: ${missing[*]}"
    echo "  Kubuntu/Debian:  sudo apt install freerdp3-x11 openssh-client konsole libsecret-tools"
    echo "  Fedora KDE:      sudo dnf install freerdp openssh-clients konsole libsecret"
    echo "  openSUSE:        sudo zypper install freerdp openssh-clients konsole libsecret-tools"
    echo "  Arch/Manjaro:    sudo pacman -S freerdp openssh konsole libsecret"
fi
