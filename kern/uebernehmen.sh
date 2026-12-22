#!/usr/bin/env bash
# Übernimmt die benötigten Dateien aus den RustDesk-Quellen nach kern/rustdesk und spielt kern/patches ein.
# Aufruf: kern/uebernehmen.sh [Ordner mit RustDesk-Klon inkl. Submodulen]
# Ohne Angabe wird der Stand aus kern/STAND von GitHub geholt. Ablauf für eine neue RustDesk-Version: docs/KERN.md
set -euo pipefail
cd "$(dirname "$0")"
VERSION="$(sed -n 's/^version=//p' STAND | tr -d '\r')"
COMMIT="$(sed -n 's/^commit=//p' STAND | tr -d '\r')"
Q="${1:-}"
if [ -z "$Q" ]; then
  Q="${RM_KERN_BAU:-$HOME/.cache/rm-kern}/rustdesk-$VERSION"
  if [ ! -d "$Q/.git" ]; then
    mkdir -p "$(dirname "$Q")"
    git clone -q --depth 1 --branch "$VERSION" --recurse-submodules --shallow-submodules https://github.com/rustdesk/rustdesk "$Q"
  fi
fi
Q="$(cd "$Q" && pwd)"
IST="$(git -C "$Q" rev-parse HEAD)"
[ "$IST" = "$COMMIT" ] || { echo "Der Klon steht auf $IST, in kern/STAND steht $COMMIT ($VERSION)" >&2; exit 1; }
rm -rf rustdesk; mkdir rustdesk
fehlt=0
while read -r pfad; do
  pfad="${pfad%$'\r'}"
  case "$pfad" in ''|'#'*) continue;; esac
  if [ ! -e "$Q/$pfad" ]; then echo "Gibt es in $VERSION nicht mehr: $pfad (kern/dateien.txt anpassen)" >&2; fehlt=1; continue; fi
  mkdir -p "rustdesk/$(dirname "$pfad")"
  cp -r "$Q/$pfad" "rustdesk/$pfad"
done < dateien.txt
[ "$fehlt" = 0 ] || exit 1
find rustdesk -name '.git*' -prune -exec rm -rf {} +
for p in patches/*.patch; do
  [ -e "$p" ] || continue
  patch -s -p1 -d rustdesk < "$p" || { echo "Patch passt nicht mehr: $p (docs/KERN.md)" >&2; exit 1; }
done
cp wurzel.rs rustdesk/src/lib.rs
echo "RustDesk $VERSION ($COMMIT) übernommen."
