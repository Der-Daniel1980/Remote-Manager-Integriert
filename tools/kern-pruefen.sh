#!/usr/bin/env bash
# Enthalten fertige Programme den RustDesk-Kern (mit) oder wirklich nichts davon (ohne)?
#   tools/kern-pruefen.sh <mit|ohne> <Ziel> <Programme …>
# Geprüft werden die Abhängigkeiten, die Cargo für die Fassung einplant, und Zeichenketten in den Programmen.
set -euo pipefail
cd "$(dirname "$0")/.."
fassung="$1" ziel="$2"
shift 2
module=()
[[ "$fassung" == mit ]] || module=(--no-default-features --features rdp,mcp)
kern='^(rm-kern|hbb_common|librustdesk|rustdesk|scrap|enigo|sodiumoxide|libsodium-sys|magnum-opus|alacritty_terminal) v'
plan="$(cargo tree --locked -e normal,build --target "$ziel" --prefix none -f '{p}' "${module[@]}" 2>/dev/null | grep -E "$kern" | sort -u || true)"
# Protokollnamen und Meldungen aus kern/rustdesk und den dazugehörenden C-Bibliotheken
spuren=0
for p in "$@"; do
    n="$(grep -aoiE 'rendezvous_mediator|hbb_common|RendezvousMessage|punch_hole|libsodium|AV1 Codec|rs-ny\.rustdesk|kern/rustdesk' "$p" | sort -u | wc -l || true)"
    echo "  $(basename "$p"): $n Kennzeichen des RustDesk-Kerns"
    spuren=$((spuren + n))
done
# Eine andere Update-Adresse und eigene Testordner gibt es nur in Testbauten (docs/UPDATE.md §5)
if [[ -z "${RM_UPDATETEST_BAU:-}" ]] && grep -aqiE 'RM_UPDATETEST|integriert-updatetest' "$@"; then
    echo "FEHLER: Das ist ein Testbau (Feature updatetest)." >&2
    exit 1
fi
if [[ "$fassung" == mit ]]; then
    [[ -n "$plan" && "$spuren" -gt 0 ]] || { echo "FEHLER: Der RustDesk-Kern fehlt." >&2; exit 1; }
else
    [[ -z "$plan" && "$spuren" == 0 ]] || { echo "FEHLER: Teile des RustDesk-Kerns sind enthalten. $plan" >&2; exit 1; }
fi
