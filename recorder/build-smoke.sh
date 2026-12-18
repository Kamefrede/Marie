#!/usr/bin/env bash
# Builds the smoke stub, then the proxy with the stub's SHA-256 and target RVAs baked into its allow-list.
# The RVAs come from the stub's symbol table: symbol address minus the PE ImageBase.
set -euo pipefail
cd "$(dirname "$0")"

release=target/i686-pc-windows-gnu/release
stub="$release/smoke-stub.exe"

cargo build --release -p smoke-stub

image_base=$(i686-w64-mingw32-objdump -p "$stub" | awk '$1 == "ImageBase" { print $2 }')
rva() {
  local va
  va=$(i686-w64-mingw32-nm "$stub" | awk -v symbol="$1" '$3 == symbol { print $1 }')
  [[ -n "$va" ]] || { echo "symbol $1 not found in $stub" >&2; exit 1; }
  printf '%x' $((0x$va - 0x$image_base))
}

MARIE_SMOKE_SHA256=$(sha256sum "$stub" | cut -d' ' -f1)
MARIE_SMOKE_CDECL_RVA=$(rva _smoke_target_cdecl)
MARIE_SMOKE_STDCALL_RVA=$(rva _smoke_target_stdcall@8)
export MARIE_SMOKE_SHA256 MARIE_SMOKE_CDECL_RVA MARIE_SMOKE_STDCALL_RVA
cargo build --release -p proxy

echo "stub sha256 $MARIE_SMOKE_SHA256 cdecl rva $MARIE_SMOKE_CDECL_RVA stdcall rva $MARIE_SMOKE_STDCALL_RVA"
echo "built $stub $release/version.dll"
