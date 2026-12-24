#!/usr/bin/env bash
# Builds the desktop's `marie.exe` and the player's `marie-converter.exe` for 64-bit Windows with the MinGW linker; extra
# arguments go to cargo. The converter carries what tools/converter-parts.sh names.
#
# freetype-sys's bundled libpng includes `zlib.h` but passes no path for it. libz-sys, already in the tree for FreeType,
# builds and links its own zlib statically on `pc-windows-gnu`, so its header is the one handed to the C compiler here:
# MinGW ships no zlib of its own, and this keeps the build to crates the lock file already holds.
set -euo pipefail
cd "$(dirname "$0")/.."
. tools/converter-parts.sh
converter_parts windows

libz=$(cargo metadata --format-version 1 --locked |
  python3 -c 'import json, sys; print(next(p["manifest_path"] for p in json.load(sys.stdin)["packages"] if p["name"] == "libz-sys"))')
export CFLAGS_x86_64_pc_windows_gnu="-I$(dirname "$libz")/src/zlib"
cargo build --release -p platform-desktop -p converter --target x86_64-pc-windows-gnu "$@"
echo "built target/x86_64-pc-windows-gnu/release/marie.exe and marie-converter.exe"
