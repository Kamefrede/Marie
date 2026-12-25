#!/usr/bin/env bash
# Builds `marie.exe` and `marie-converter.exe` for 64-bit Windows with MinGW. Extra arguments go to cargo.
#
# freetype-sys's bundled libpng includes `zlib.h` but passes no path for it, and MinGW ships no zlib. The C compiler
# gets the header of libz-sys, which FreeType already links.
set -euo pipefail
cd "$(dirname "$0")/.."
. tools/converter-parts.sh
converter_parts windows

libz=$(cargo metadata --format-version 1 --locked |
  python3 -c 'import json, sys; print(next(p["manifest_path"] for p in json.load(sys.stdin)["packages"] if p["name"] == "libz-sys"))')
export CFLAGS_x86_64_pc_windows_gnu="-I$(dirname "$libz")/src/zlib"
cargo build --release -p platform-desktop -p converter --target x86_64-pc-windows-gnu "$@"
echo "built target/x86_64-pc-windows-gnu/release/marie.exe and marie-converter.exe"
