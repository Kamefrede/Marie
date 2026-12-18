#!/usr/bin/env bash
# Times the edit-build loop after a one-line change in the leaf crate (scene's CLEAR colour), N rounds.
# Each round flips CLEAR's red channel between 51 and 52, then times every stage. Prints one line per stage per
# round: "<round> <stage> <ms>", plus the linker time rustc reports for each binary (-Ztime-passes).
set -euo pipefail
cd "$(dirname "$0")/.."
export VITASDK="${VITASDK:-/usr/local/vitasdk}"
export PATH="$VITASDK/bin:$PATH"
rounds="${1:-3}"
profile="${PROFILE:-dev}"
dir=debug
[[ "$profile" == release ]] && dir=release
vita=armv7-sony-vita-newlibeabihf
ms() { local now=${EPOCHREALTIME/./}; echo $((10#$now / 1000)); }
flip() {
    if grep -q 'CLEAR: Rgba = \[51,' crates/scene/src/lib.rs; then
        sed -i 's/CLEAR: Rgba = \[51,/CLEAR: Rgba = [52,/' crates/scene/src/lib.rs
    else
        sed -i 's/CLEAR: Rgba = \[52,/CLEAR: Rgba = [51,/' crates/scene/src/lib.rs
    fi
}
link_ms() { awk '/link_binary$/ {print $2}' "$1" | tr -d ';' | awk '{s += $1 * 1000} END {printf "%d", s}'; }
timed() {
    local round="$1" name="$2" t0
    shift 2
    t0=$(ms)
    "$@"
    echo "$round $name $(($(ms) - t0))" >&3
}
mkdir -p out
exec 3>&1
cp crates/scene/src/lib.rs out/scene-lib.rs.orig
trap 'cp out/scene-lib.rs.orig crates/scene/src/lib.rs' EXIT
# Warm both targets so round 1 measures an incremental build, not a cold one.
cargo build -q -p desktop --profile "$profile"
cargo build -q -p vita-app --profile "$profile" --target "$vita" -Zbuild-std=std,panic_abort
for round in $(seq "$rounds"); do
    flip
    timed "$round" desktop-cargo cargo rustc -q -p desktop --bin desktop --profile "$profile" -- -Ztime-passes 2>out/desktop-passes.txt
    echo "$round desktop-link $(link_ms out/desktop-passes.txt)"
    timed "$round" desktop-run "target/$dir/desktop" out/desktop.ppm >/dev/null 2>&1
    timed "$round" vita-cargo cargo rustc -q -p vita-app --bin vita-app --profile "$profile" --target "$vita" \
        -Zbuild-std=std,panic_abort -- -Ztime-passes 2>out/vita-passes.txt
    echo "$round vita-link $(link_ms out/vita-passes.txt)"
    timed "$round" vita-elf-create vita-elf-create -s "target/$vita/$dir/vita-app.elf" out/vita-app.velf >/dev/null
    timed "$round" vita-make-fself vita-make-fself -s out/vita-app.velf out/eboot.bin >/dev/null
done
