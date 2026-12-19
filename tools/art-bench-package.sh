#!/usr/bin/env bash
# Builds the art benchmark and packages it as out/art-bench.vpk (title ARTB00001).
# MARIE_FEATURES: art-bench cargo features, e.g. precise-mask (default none).
# MARIE_NO_DEFAULT_FEATURES=1 drops the default features: lz4_flex then builds its unsafe decoder.
set -euo pipefail
cd "$(dirname "$0")/.."
export VITASDK="${VITASDK:-/usr/local/vitasdk}"
export PATH="$VITASDK/bin:$PATH"
profile="${PROFILE:-release}"
dir=debug
[[ "$profile" == release ]] && dir=release
target=armv7-sony-vita-newlibeabihf
mkdir -p out
no_default=()
[[ "${MARIE_NO_DEFAULT_FEATURES:-}" == 1 ]] && no_default=(--no-default-features)
cargo build -q -p art-bench "${no_default[@]}" --features "${MARIE_FEATURES:-}" --profile "$profile" --target "$target" -Zbuild-std=std,panic_abort
vita-elf-create -s "target/$target/$dir/art-bench.elf" out/art-bench.velf >/dev/null
vita-make-fself -s out/art-bench.velf out/art-bench-eboot.bin >/dev/null
vita-mksfoex -s TITLE_ID=ARTB00001 art-bench out/art-bench.sfo
vita-pack-vpk -s out/art-bench.sfo -b out/art-bench-eboot.bin out/art-bench.vpk >/dev/null
echo out/art-bench.vpk
