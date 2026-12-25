#!/usr/bin/env bash
# Builds a release's `marie-converter` for 64-bit Linux. Extra arguments go to cargo.
set -euo pipefail
cd "$(dirname "$0")/.."
. tools/converter-parts.sh
converter_parts linux
cargo build --release -p converter "$@"
echo "built target/release/marie-converter"
