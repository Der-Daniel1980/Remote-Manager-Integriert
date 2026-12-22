#!/usr/bin/env bash
# Baut die C-Bibliotheken des Kerns (Bild: aom, libvpx, libyuv; Ton: opus) statisch.
#   kern/native/bauen.sh          für Windows (x86_64-pc-windows-gnu, mit zig)
#   kern/native/bauen.sh linux    für diesen Linux-Rechner (x86_64, mit dem Compiler des Systems)
# Versionen wie in res/vcpkg der RustDesk-Version in kern/STAND. Gebrauchte Werkzeuge: docs/KERN.md.
# Ergebnis: $RM_KERN_BAU/installed/{x64-windows-static,x64-linux}/{lib,include} – der Aufbau, den der Kern von vcpkg erwartet.
set -euo pipefail
B="${RM_KERN_BAU:-$HOME/.cache/rm-kern}"
SRC="$B/quellen"
J="${JOBS:-$(nproc)}"
ZIEL="${1:-windows}"
case "$ZIEL" in
windows) OUT="$B/installed/x64-windows-static"; N=""; WERKZEUG="zig" ;;
linux)
  OUT="$B/installed/x64-linux"; N="linux-"; WERKZEUG="cc c++ ar ranlib"
  [ "$(uname -m)" = x86_64 ] || { echo "Den Sitzungskern gibt es unter Linux nur für x86_64." >&2; exit 1; } ;;
*) echo "Unbekanntes Ziel: $ZIEL (windows oder linux)" >&2; exit 1 ;;
esac
mkdir -p "$OUT/lib" "$OUT/include" "$SRC" "$B/bin"

for t in git perl cmake ninja make nasm $WERKZEUG; do command -v "$t" >/dev/null || { echo "Es fehlt: $t (docs/KERN.md)" >&2; exit 1; }; done

if [ "$ZIEL" = linux ]; then
  CC=cc; CXX=c++; AR=ar; PIC=1; VPX_ZIEL=x86_64-linux-gcc; VPX_MEHR=--enable-pic
  export CFLAGS="-O2 -fPIC -ffile-prefix-map=$HOME=/build" CXXFLAGS="-O2 -fPIC -ffile-prefix-map=$HOME=/build"
  CMAKE_ZIEL=(-DCMAKE_POSITION_INDEPENDENT_CODE=ON)
else
ZIG="$(command -v zig)"
FLAGS="-target x86_64-windows-gnu -O2 -fno-sanitize=undefined -ffile-prefix-map=$HOME=/build"
printf '#!/bin/sh\nexec "%s" cc %s "$@"\n' "$ZIG" "$FLAGS" > "$B/bin/w64-cc"
printf '#!/bin/sh\nexec "%s" c++ %s "$@"\n' "$ZIG" "$FLAGS" > "$B/bin/w64-c++"
printf '#!/bin/sh\nexec "%s" ar "$@"\n' "$ZIG" > "$B/bin/w64-ar"
printf '#!/bin/sh\nexec "%s" ranlib "$@"\n' "$ZIG" > "$B/bin/w64-ranlib"
printf '#!/bin/sh\nexit 0\n' > "$B/bin/w64-strip"
chmod +x "$B"/bin/w64-*
cat > "$B/windows.cmake" <<T
set(CMAKE_SYSTEM_NAME Windows)
set(CMAKE_SYSTEM_PROCESSOR x86_64)
set(CMAKE_C_COMPILER $B/bin/w64-cc)
set(CMAKE_CXX_COMPILER $B/bin/w64-c++)
set(CMAKE_AR $B/bin/w64-ar)
set(CMAKE_RANLIB $B/bin/w64-ranlib)
set(CMAKE_ASM_NASM_COMPILER $(command -v nasm))
set(CMAKE_TRY_COMPILE_TARGET_TYPE STATIC_LIBRARY)
T
CC="$B/bin/w64-cc"; CXX="$B/bin/w64-c++"; AR="$B/bin/w64-ar"; PIC=0; VPX_ZIEL=x86_64-win64-gcc; VPX_MEHR=
export STRIP="$B/bin/w64-strip"
CMAKE_ZIEL=(-DCMAKE_TOOLCHAIN_FILE="$B/windows.cmake")
fi

# holen <name> <adresse> <commit>: genau diesen Stand, sonst Abbruch
holen() {
  local d="$SRC/$1"
  if [ "$(git -C "$d" rev-parse HEAD 2>/dev/null)" != "$3" ]; then
    rm -rf "$d"; git init -q "$d"; git -C "$d" remote add origin "$2"
    git -C "$d" fetch -q --depth 1 origin "$3"; git -C "$d" checkout -q FETCH_HEAD
  fi
  [ "$(git -C "$d" rev-parse HEAD)" = "$3" ] || { echo "$1: falscher Stand" >&2; exit 1; }
}
fertig() { [ -f "$B/.fertig-${N}$1-$2" ]; }

AOM=03087864cf4bea6abb0d28f95cf7843511413d8f   # 3.14.1
YUV=0faf8dd0e004520a61a603a4d2996d5ecc80dc3f   # 1857
VPX=d168454ecd099805c675d4a98c66f4891373302a   # v1.15.2
OPUS=ddbe48383984d56acd9e1ab6a090c54ca6b735a6  # v1.5.2

if ! fertig aom $AOM; then
  holen aom https://aomedia.googlesource.com/aom $AOM
  rm -rf "$B/bau-${N}aom"
  cmake -S "$SRC/aom" -B "$B/bau-${N}aom" -G Ninja "${CMAKE_ZIEL[@]}" -DCMAKE_BUILD_TYPE=Release \
    -DENABLE_DOCS=OFF -DENABLE_EXAMPLES=OFF -DENABLE_TESTDATA=OFF -DENABLE_TESTS=OFF -DENABLE_TOOLS=OFF \
    -DENABLE_NASM=ON -DCONFIG_PIC=$PIC -DCMAKE_INSTALL_PREFIX="$OUT"
  cmake --build "$B/bau-${N}aom" -j "$J" --target aom
  cp "$B/bau-${N}aom/libaom.a" "$OUT/lib/"; mkdir -p "$OUT/include/aom"; cp "$SRC"/aom/aom/*.h "$OUT/include/aom/"
  touch "$B/.fertig-${N}aom-$AOM"
fi
if ! fertig yuv $YUV; then
  holen libyuv https://chromium.googlesource.com/libyuv/libyuv $YUV
  rm -rf "$B/bau-${N}yuv"; mkdir -p "$B/bau-${N}yuv"
  # nur die Umrechnungen; ohne MJPEG entfällt libjpeg
  ( cd "$B/bau-${N}yuv"; ls "$SRC"/libyuv/source/*.cc | xargs -P "$J" -n 1 "$CXX" -c ${CXXFLAGS:-} -fno-exceptions -fno-rtti -I"$SRC/libyuv/include"
    rm -f libyuv.a; "$AR" rcs libyuv.a ./*.o* )
  cp "$B/bau-${N}yuv/libyuv.a" "$OUT/lib/"; cp -r "$SRC"/libyuv/include/. "$OUT/include/"
  touch "$B/.fertig-${N}yuv-$YUV"
fi
if ! fertig vpx $VPX; then
  holen libvpx https://github.com/webmproject/libvpx $VPX
  rm -rf "$B/bau-${N}vpx"; mkdir -p "$B/bau-${N}vpx"
  ( cd "$B/bau-${N}vpx"
    CC="$CC" CXX="$CXX" LD="$CC" AR="$AR" AS=nasm \
      "$SRC/libvpx/configure" --target=$VPX_ZIEL --prefix="$OUT" --as=nasm --disable-examples --disable-tools --disable-docs \
      --disable-unit-tests --enable-static --disable-shared --enable-vp9-highbitdepth --disable-dependency-tracking $VPX_MEHR
    make -j "$J" libvpx.a
    make install >/dev/null )
  touch "$B/.fertig-${N}vpx-$VPX"
fi
if ! fertig opus $OPUS; then
  holen opus https://github.com/xiph/opus $OPUS
  rm -rf "$B/bau-${N}opus"
  cmake -S "$SRC/opus" -B "$B/bau-${N}opus" -G Ninja "${CMAKE_ZIEL[@]}" -DCMAKE_BUILD_TYPE=Release \
    -DPACKAGE_VERSION=1.5.2 -DOPUS_STACK_PROTECTOR=OFF -DOPUS_FORTIFY_SOURCE=OFF -DOPUS_BUILD_PROGRAMS=OFF -DOPUS_BUILD_TESTING=OFF \
    -DOPUS_INSTALL_PKG_CONFIG_MODULE=OFF -DOPUS_INSTALL_CMAKE_CONFIG_MODULE=OFF -DCMAKE_INSTALL_PREFIX="$OUT"
  cmake --build "$B/bau-${N}opus" -j "$J"
  cp "$B/bau-${N}opus/libopus.a" "$OUT/lib/"; mkdir -p "$OUT/include/opus"; cp "$SRC"/opus/include/*.h "$OUT/include/opus/"
  touch "$B/.fertig-${N}opus-$OPUS"
fi
ls -la "$OUT/lib"
