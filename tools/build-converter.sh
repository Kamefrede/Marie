#!/usr/bin/env bash
# Builds a release's `marie-converter` for 64-bit Linux; extra arguments go to cargo. tools/build-windows.sh builds Windows'.
set -euo pipefail
cd "$(dirname "$0")/.."
. tools/converter-parts.sh
converter_parts linux
cargo build --release -p converter "$@"
echo "built target/release/marie-converter"
