#!/usr/bin/env bash
# Builds vita-app and packages it. Prints each stage's wall time in ms.
#
#   tools/vita-package.sh              out/eboot.bin, PROFILE (default dev)
#   tools/vita-package.sh --vpk        and out/lang-check.vpk, the development package (title id LCHK00001)
#   tools/vita-package.sh --release    out/eboot.bin and out/$release_id.vpk: the release profile, the release title and id,
#                                      the workspace's version in param.sfo, and NOTICES (tools/notices.sh)
set -euo pipefail
cd "$(dirname "$0")/.."
export VITASDK="${VITASDK:-/usr/local/vitasdk}"
export PATH="$VITASDK/bin:$PATH"

# The release's name on the home screen, its title id (nine upper-case letters or digits, outside the retail PCS range;
# installing a VPK replaces the app of the same id) and where its source is.
release_title="Dies irae"
release_id=MARIE0001
export MARIE_SOURCE_URL=https://github.com/Kamefrede/Marie

mode="${1:-}"
title=lang-check
title_id=LCHK00001
profile="${PROFILE:-dev}"
if [[ "$mode" == --release ]]; then
    title="$release_title"
    title_id="$release_id"
    # PROFILE=vita3k makes the same package for a run in Vita3K.
    profile="${PROFILE:-release}"
fi
mkdir -p out
. tools/vita-cargo.sh
ms() { local now=${EPOCHREALTIME/./}; echo $((10#$now / 1000)); }
stage() {
    local name="$1" t0
    shift
    t0=$(ms)
    "$@"
    echo "stage $name $(($(ms) - t0)) ms" >&2
}
stage cargo vita_cargo vita-app "$profile"
stage vita-elf-create vita-elf-create -s "$elf" out/vita-app.velf >/dev/null
stage vita-make-fself vita-make-fself -s out/vita-app.velf out/eboot.bin >/dev/null
# ATTRIBUTE2=12 asks for memory expansion mode 3: 109 MiB more main memory than the 256 MiB default.
case "$mode" in
--vpk)
    stage vita-mksfoex vita-mksfoex -s TITLE_ID="$title_id" -d ATTRIBUTE2=12 "$title" out/param.sfo
    stage vita-pack-vpk vita-pack-vpk -s out/param.sfo -b out/eboot.bin out/lang-check.vpk >/dev/null
    ;;
--release)
    # param.sfo's APP_VER is XX.YY: the workspace's major and minor version.
    version="$(cargo metadata -q --no-deps --format-version 1 | jq -r '.packages[] | select(.name == "vita-app") | .version')"
    IFS=. read -r major minor _ <<<"$version"
    app_ver="$(printf '%02d.%02d' "$major" "$minor")"
    stage notices tools/notices.sh vita out/NOTICES
    stage vita-mksfoex vita-mksfoex -s TITLE_ID="$title_id" -s APP_VER="$app_ver" -d ATTRIBUTE2=12 "$title" out/param.sfo
    stage vita-pack-vpk vita-pack-vpk -s out/param.sfo -b out/eboot.bin -a out/NOTICES=NOTICES "out/$title_id.vpk" >/dev/null
    echo "out/$title_id.vpk: $title $title_id $app_ver, $(stat -c %s "out/$title_id.vpk") bytes" >&2
    ;;
esac
