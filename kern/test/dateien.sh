#!/usr/bin/env bash
# Prüft Datei- und Terminalfenster gegen die eigene Gegenstelle (vorher kern/test/server.sh und kern/test/gegenstelle.sh). Verglichen wird,
# was auf der Platte steht: Der Benutzerordner der Gegenstelle ist $RM_TEST/home. Braucht Xvfb, openbox, xdotool, xclip, setxkbmap, ImageMagick.
#   kern/test/dateien.sh <remote-manager-integriert> [files|terminal]     ohne Angabe beides, gleichzeitig auf den Bildschirmen :8 und :6
# Bilder und Protokolle in $RM_TEST_OUT (Vorgabe $RM_TEST/dateien)
set -uo pipefail
for t in Xvfb openbox xdotool xclip import setxkbmap; do command -v "$t" > /dev/null || { echo "$t fehlt" >&2; exit 1; }; done
if [ -z "${2:-}" ]; then
  "$0" "$1" files & A=$!; "$0" "$1" terminal & B=$!
  wait $A; A=$?; wait $B; exit $((A | $?))
fi
P="$(readlink -f "$1")"; D="${RM_TEST:-$HOME/.cache/rm-kern/test}"; O="${RM_TEST_OUT:-$D/dateien}/$2"; G="$D/home"; [ "$2" = files ] && N=8 || N=6; FAILED=0
IP="$(cat "$D/ip")"; KEY="$(cat "$D/srv/id_ed25519.pub")"; export LC_ALL=C.UTF-8 DISPLAY=":$N" LIBGL_ALWAYS_SOFTWARE=1
rm -rf "$O"; mkdir -p "$O/heim"; cd "$O"
trap 'kill $(jobs -p) 2>/dev/null' EXIT
export HOME="$O/heim"; unset XDG_CONFIG_HOME XDG_DATA_HOME WAYLAND_DISPLAY

ok() { if "${@:2}"; then echo "ok      $1"; else echo "FEHLER  $1"; import -window root "$O/fehler-$((++FAILED)).png"; [ $FAILED -lt 3 ] || { echo "abgebrochen"; exit 1; }; fi; }
until_ok() { for _ in $(seq 24); do "$@" && return 0; sleep 0.25; done; return 1; }
# --window rechnet richtig; getwindowgeometry zählt die Titelleiste doppelt
at() { xdotool mousemove --window "$W" "$1" "$2"; sleep 0.15; }
click() { at "$1" "$2"; xdotool click 1; sleep 0.4; }
twice() { at "$1" "$2"; xdotool click --repeat 2 --delay 80 1; sleep 0.8; }
keys() { xdotool key "$@"; sleep 0.4; }
text() { xdotool type --delay 30 -- "$1"; sleep 0.2; }
picture() { import -window root "$O/$1.png"; }
same() { diff -r "$1" "$2" > /dev/null 2>&1; }
gone() { [ ! -e "$1" ]; }
has() { [ "$(cat "$1" 2>/dev/null)" = "$2" ]; }
open() { # Art
  printf '{"kind":"%s","id":"%s","name":"Testgerät","address":"%s","relay":"%s","key":"%s","always_relay":false}' "$1" "${RM_TEST_ID:-700100200}" "$IP" "$IP" "$KEY" > gast.json
  "$P" --session < gast.json > "gast-$1.log" 2>&1 & GUEST=$!
  W=; for _ in $(seq 60); do W="$(xdotool search --name "Remote Manager Integriert" | tail -1)"; [ -n "$W" ] && break; sleep 0.25; done
  [ -n "$W" ] || return 1
  sleep 2; eval "$(xdotool getwindowgeometry --shell "$W" | grep -E "WIDTH|HEIGHT")"
  click $((WIDTH / 2)) $((HEIGHT / 2 - 5)); xdotool type --delay 30 --file - < <(tr -d '\n' < "$D/kennwort"); keys Return; sleep 3; }
close() { xdotool windowfocus "$W"; keys alt+F4; until_ok ended; }
ended() { ! kill -0 "$GUEST" 2>/dev/null; }

Xvfb "$DISPLAY" -screen 0 1400x950x24 -noreset -nolisten tcp > /dev/null 2>&1 & sleep 1
# mit passender Belegung muss xdotool für „ß“ und „€“ keine Tasten umbelegen; unter Last gingen dabei Zeichen verloren
setxkbmap de
openbox > /dev/null 2>&1 & sleep 0.5

if [ "$2" = files ]; then
rm -rf "$G/geraet" "$G/quelle" "$G/weg"; mkdir -p "$HOME/quelle/unter/leer" "$G/geraet/sub/leer"
echo hallo > "$HOME/quelle/a.txt"; echo ä > "$HOME/quelle/ümlaut ß.txt"; echo x > "$HOME/quelle/.versteckt"; : > "$HOME/quelle/null"
head -c 3000000 /dev/urandom > "$HOME/quelle/unter/gross.bin"
echo vomgeraet > "$G/geraet/r.txt"; head -c 2000000 /dev/urandom > "$G/geraet/sub/r.bin"
ln -s /etc "$G/geraet/sub/verweis"

# ---- Dateien: links dieser PC (x 0–586), rechts das Gerät; erste Zeile y 181, jede weitere 26 tiefer
L=60; R=640; Z1=181; Z2=207; Z3=233
ok "Dateifenster" open files
picture 1-listen
click $L $Z1; click 100 560; ok "Ordner zum Gerät, mit leeren Ordnern und Umlauten" until_ok same "$HOME/quelle" "$G/quelle"
click $R $Z1; click 680 560; rm "$G/geraet/sub/verweis"
ok "Ordner vom Gerät, ohne die Verknüpfung" until_ok same "$G/geraet" "$HOME/geraet"
picture 2-uebertragen
# Nachfrage zum Ersetzen: erst behalten, dann ersetzen
twice $R $Z1; echo neuam > "$G/geraet/r.txt"; sleep 0.5
twice $L $Z1; click $R $Z2; click 680 560; sleep 1; picture 3-ersetzen
keys Escape; sleep 0.5; ok "behalten: Datei bleibt" has "$HOME/geraet/r.txt" vomgeraet
click $R $Z2; click 680 560; sleep 1; click "${RM_TEST_REPLACE_X:-543}" "${RM_TEST_REPLACE_Y:-438}"
ok "ersetzen: Datei ist neu" until_ok has "$HOME/geraet/r.txt" neuam
click $R $Z2; keys F2; keys ctrl+a; text "umbenannt.txt"; keys Return; ok "am Gerät umbenennen" until_ok has "$G/geraet/umbenannt.txt" neuam
click $L $Z2; keys F2; keys ctrl+a; text "hier.txt"; keys Return; ok "hier umbenennen" until_ok has "$HOME/geraet/hier.txt" neuam
sleep 1; click 1118 77; text "neuer ordner"; keys Return; ok "Ordner am Gerät anlegen" until_ok test -d "$G/geraet/neuer ordner"
click 1118 77; text "../weg"; keys Return; sleep 0.5; picture 4-name; ok "Name mit Pfad abgelehnt" gone "$G/weg"; keys Escape
sleep 1; click $R $Z2; keys Delete; sleep 0.4; picture 5-loeschen; keys Escape; ok "ohne Bestätigung wird nichts gelöscht" test -d "$G/geraet/sub"
ln -s "$G/quelle" "$G/geraet/sub/verweis"; mkdir "$G/geraet/sub/voll"; echo x > "$G/geraet/sub/voll/x"
keys Delete; click "${RM_TEST_DELETE_X:-655}" "${RM_TEST_DELETE_Y:-452}"
ok "Ordner am Gerät löschen" until_ok gone "$G/geraet/sub"
ok "was hinter einer Verknüpfung liegt, bleibt" same "$HOME/quelle" "$G/quelle"
picture 6-ende
# Schließen mitten in einer Übertragung: keine halbe Datei bleibt liegen
rm -rf "$G/geraet"; mkdir "$G/geraet"; head -c 900000000 /dev/zero | tr '\0' 'x' > "$G/geraet/riesig.bin"
click $R 77; click 1154 77; sleep 0.6; click $R $Z1; click 680 560
ok "große Datei läuft" until_ok test -s "$HOME/geraet/riesig.bin.download"
xdotool windowfocus "$W"; keys alt+F4; sleep 0.6; picture 6-schliessen; click "${RM_TEST_LEAVE_X:-544}" "${RM_TEST_LEAVE_Y:-435}"
ok "Fenster schließt" until_ok ended
ok "nichts Halbes bleibt liegen" test -z "$(find "$HOME/geraet" -name 'riesig*')"
rm "$G/geraet/riesig.bin"
# Das Gerät hat einen anderen Schlüssel als gemerkt: Trotz Kennwort und Enter keine Verbindung
sed -i "s/^\(eigener-geraeteschluessel = '\)..../\10000/" "$HOME"/.config/*/peers/*.toml
open files; picture 6-schluessel; close
# Den neuen Schlüssel merkt sich das Programm mit der ersten gelungenen Anmeldung
ok "anderer Schlüssel: keine Anmeldung" grep -q "^eigener-geraeteschluessel = '0000" "$HOME"/.config/*/peers/*.toml

fi
# ---- Terminal
if [ "$2" = terminal ]; then
rm -rf "$G/shell"; mkdir -p "$G/shell"
ok "Terminalfenster" open terminal
sleep 1; text 'echo "PID $$" > ~/shell/pid; stty size > ~/shell/size'; keys Return
ok "Shell läuft am Gerät" until_ok grep -qs PID "$G/shell/pid"
ok "Größe kommt an" until_ok grep -qsE '^[2-9][0-9] [0-9]{2,3}$' "$G/shell/size"
xdotool windowsize "$W" 700 480; sleep 1.5; text 'stty size > ~/shell/size2'; keys Return; sleep 1
ok "neue Größe kommt an" test "$(cat "$G/shell/size")" != "$(cat "$G/shell/size2")"
text "printf '\\033[1;31mrot \\033[42mgruen\\033[0m äöü 日本\\n'"; keys Return; text 'cat > ~/shell/tasten'; keys Return; text 'Größe {[]}\~@€'; keys Return; keys ctrl+d
ok "Sonderzeichen" until_ok has "$G/shell/tasten" 'Größe {[]}\~@€'
text 'sleep 60'; keys Return; keys ctrl+c; text 'echo frei > ~/shell/frei'; keys Return; ok "Strg+C bricht ab" until_ok has "$G/shell/frei" frei
printf 'ausgang' | xclip -selection clipboard; text "printf '\\033]52;c;Z2VoZWlt\\007'"; keys Return; sleep 1
ok "Ausgaben ändern die Zwischenablage nicht" test "$(timeout 3 xclip -selection clipboard -o)" = ausgang
printf 'echo eins > ~/shell/paste\necho zwei >> ~/shell/paste\n' | xclip -selection clipboard; keys ctrl+v; sleep 0.6; picture 7-einfuegen
ok "mehrere Zeilen erst nach Nachfrage" gone "$G/shell/paste"; keys Escape; sleep 0.5; ok "abgelehnt bleibt abgelehnt" gone "$G/shell/paste"
printf 'echo eine > ~/shell/paste' | xclip -selection clipboard; keys ctrl+v; keys Return; ok "eine Zeile sofort" until_ok has "$G/shell/paste" eine
picture 8-terminal
text 'exit'; keys Return; sleep 1; picture 9-beendet; ok "Fenster schließt" close
fi
ok "Protokoll ohne Kennwort" test -z "$(grep -lF "$(cat "$D/kennwort")" "$O"/*.log 2>/dev/null)"
[ $FAILED = 0 ]
