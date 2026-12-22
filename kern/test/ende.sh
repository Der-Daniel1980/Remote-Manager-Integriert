#!/usr/bin/env bash
# Beendet Server und Gegenstelle des Testaufbaus (nur die selbst gestarteten Prozesse).
D="${RM_TEST:-$HOME/.cache/rm-kern/test}"
for n in gegenstelle hbbs hbbr; do
  [ -f "$D/pid-$n" ] || continue
  kill -- "-$(cat "$D/pid-$n")" 2>/dev/null; rm -f "$D/pid-$n"
done
exit 0
