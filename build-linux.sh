#!/usr/bin/env bash
# Baut Remote Manager Integriert unter Linux. Mit „install“ zusätzlich nach ~/.local (Programm, KDE-Startmenü, Symbol).
#   ./build-linux.sh            -> target/release/remote-manager-integriert (+ remote-manager-integriert-ssh, remote-manager-integriert-cli)
#   ./build-linux.sh install    -> zusätzlich ~/.local/bin, ~/.local/share/applications, Symbol
set -euo pipefail
cd "$(dirname "$0")"

if ! command -v cargo >/dev/null; then
    echo "Rust fehlt. Installation (ohne root):  curl --proto '=https' --tlsv1.2 -sSf https://sh.rustup.rs | sh"
    exit 1
fi

# Was zum Bauen fehlt, auf einmal nennen
need=()
command -v cc >/dev/null || need+=("C-Compiler")
if [[ "$(uname -m)" == x86_64 ]]; then # nur dort gibt es die eingebauten Fenster für RustDesk und RDP
    for t in c++ git perl cmake ninja make nasm pkg-config; do command -v "$t" >/dev/null || need+=("$t"); done
    if command -v pkg-config >/dev/null; then
        for p in openssl x11 xi xtst xcb-shm xcb-randr xkbcommon alsa; do pkg-config --exists "$p" || need+=("Entwicklerpaket für $p"); done
    fi
    [[ -n "${LIBCLANG_PATH:-}" ]] || compgen -G "/usr/lib*/libclang*.so*" >/dev/null || compgen -G "/usr/lib/*/libclang*.so*" >/dev/null \
        || compgen -G "/usr/lib*/llvm*/lib*/libclang*.so*" >/dev/null || need+=("libclang")
fi
if ((${#need[@]})); then
    echo "Zum Bauen fehlen: $(printf '%s, ' "${need[@]}" | sed 's/, $//')"
    echo "  Kubuntu/Debian:  sudo apt install build-essential git perl cmake ninja-build nasm pkg-config libclang-dev libssl-dev libx11-dev libxi-dev libxtst-dev libxcb-shm0-dev libxcb-randr0-dev libxkbcommon-dev libasound2-dev"
    echo "  Fedora KDE:      sudo dnf install gcc-c++ git perl cmake ninja-build make nasm pkgconf clang-libs clang-devel openssl-devel libX11-devel libXi-devel libXtst-devel libxcb-devel libxkbcommon-devel alsa-lib-devel"
    echo "  openSUSE:        sudo zypper install gcc-c++ git perl cmake ninja make nasm pkg-config clang-devel libopenssl-devel libX11-devel libXi-devel libXtst-devel libxcb-devel libxkbcommon-devel alsa-devel"
    echo "  Arch/Manjaro:    sudo pacman -S --needed base-devel git perl cmake ninja nasm clang openssl libx11 libxi libxtst libxcb libxkbcommon alsa-lib"
    exit 1
fi

if [[ "$(uname -m)" == x86_64 ]]; then
    # C-Bibliotheken des Sitzungskerns (Bild und Ton); fertige werden nicht neu gebaut
    export RM_KERN_BAU="${RM_KERN_BAU:-$HOME/.cache/rm-kern}"
    export VCPKG_ROOT="$RM_KERN_BAU"
    mkdir -p "$RM_KERN_BAU"
    echo "Baue die Bild- und Tonbibliotheken (nur beim ersten Mal, einige Minuten) …"
    if ! JOBS="${CARGO_BUILD_JOBS:-$(nproc)}" kern/native/bauen.sh linux > "$RM_KERN_BAU/bau.log" 2>&1; then
        tail -20 "$RM_KERN_BAU/bau.log"
        exit 1
    fi
fi

cargo build --release --locked --bins
target="${CARGO_TARGET_DIR:-target}/release"

if [[ "${1:-}" == "install" ]]; then
    install -Dm755 "$target/remote-manager-integriert"      "$HOME/.local/bin/remote-manager-integriert"
    install -Dm755 "$target/remote-manager-integriert-ssh"  "$HOME/.local/bin/remote-manager-integriert-ssh"
    install -Dm755 "$target/remote-manager-integriert-cli"  "$HOME/.local/bin/remote-manager-integriert-cli"
    install -Dm644 packaging/remote-manager-integriert.desktop   "$HOME/.local/share/applications/remote-manager-integriert.desktop"
    install -Dm644 packaging/remote-manager-integriert.png       "$HOME/.local/share/icons/hicolor/256x256/apps/remote-manager-integriert.png"
    install -Dm644 -t "$HOME/.local/share/doc/remote-manager-integriert" LICENSE packaging/licenses/*
    command -v update-desktop-database >/dev/null && update-desktop-database "$HOME/.local/share/applications" || true
    echo "Installiert: ~/.local/bin/remote-manager-integriert (Startmenü: „Remote Manager Integriert“)."
fi

missing=()
command -v xfreerdp3 >/dev/null || command -v xfreerdp >/dev/null || command -v sdl-freerdp3 >/dev/null || [[ "$(uname -m)" == x86_64 ]] || missing+=("FreeRDP (RDP)")
command -v ssh >/dev/null || missing+=("OpenSSH-Client")
command -v konsole >/dev/null || missing+=("Konsole (oder anderes Terminal)")
command -v zenity >/dev/null || command -v kdialog >/dev/null || missing+=("kdialog oder zenity (Rückfragen bei SSH)")
if [[ "${XDG_SESSION_TYPE:-}" == wayland ]] && ! command -v Xwayland >/dev/null; then
    missing+=("XWayland (für RDP- und RustDesk-Fenster unter Wayland)")
fi
command -v secret-tool >/dev/null || missing+=("secret-tool (nur für „automatisch entsperren“)")
if ((${#missing[@]})); then
    echo
    echo "Zur Laufzeit fehlen noch: ${missing[*]}"
    echo "  Kubuntu/Debian:  sudo apt install freerdp3-x11 openssh-client konsole libsecret-tools"
    echo "  Fedora KDE:      sudo dnf install freerdp openssh-clients konsole libsecret"
    echo "  openSUSE:        sudo zypper install freerdp openssh-clients konsole libsecret-tools"
    echo "  Arch/Manjaro:    sudo pacman -S freerdp openssh konsole libsecret"
fi
