#!/usr/bin/env bash
# Builds vita-app and packages it: out/eboot.bin always, out/lang-check.vpk with --vpk.
# Prints each stage's wall time in ms.
set -euo pipefail
cd "$(dirname "$0")/.."
export VITASDK="${VITASDK:-/usr/local/vitasdk}"
export PATH="$VITASDK/bin:$PATH"
title_id=LCHK00001
profile="${PROFILE:-dev}"
dir="$profile"
[[ "$profile" == dev ]] && dir=debug
target=armv7-sony-vita-newlibeabihf
mkdir -p out
ms() { local now=${EPOCHREALTIME/./}; echo $((10#$now / 1000)); }
stage() {
    local name="$1" t0
    shift
    t0=$(ms)
    "$@"
    echo "stage $name $(($(ms) - t0)) ms" >&2
}
# Vita3K's CPU recompiler skips NEON's 64-bit saturating add and subtract (`vqsub.u64` leaves its register unchanged),
# which the Vita's Cortex-A9 runs. LLVM's SLP vectoriser is what pairs scalar u64 maths into them.
emulator_flags=()
[[ "$profile" == vita3k ]] && emulator_flags=(--config "target.$target.rustflags=['-Cno-vectorize-slp']")
stage cargo cargo build -q -p vita-app --profile "$profile" --target "$target" -Zbuild-std=std,panic_abort "${emulator_flags[@]}"
if [[ "$profile" == vita3k ]]; then
    arm-vita-eabi-objdump -d "target/$target/$dir/vita-app.elf" >"target/$target/$dir/vita-app.s"
    if grep -E 'vq(add|sub)\.[us]64' "target/$target/$dir/vita-app.s"; then
        echo "vita-package: the instructions above do nothing in Vita3K" >&2
        exit 1
    fi
fi
stage vita-elf-create vita-elf-create -s "target/$target/$dir/vita-app.elf" out/vita-app.velf >/dev/null
stage vita-make-fself vita-make-fself -s out/vita-app.velf out/eboot.bin >/dev/null
if [[ "${1:-}" == --vpk ]]; then
    # ATTRIBUTE2=12 asks for memory expansion mode 3: 109 MiB more main memory than the 256 MiB default.
    stage vita-mksfoex vita-mksfoex -s TITLE_ID="$title_id" -d ATTRIBUTE2=12 "lang-check" out/param.sfo
    stage vita-pack-vpk vita-pack-vpk -s out/param.sfo -b out/eboot.bin out/lang-check.vpk >/dev/null
fi
