#!/usr/bin/env bash
# Compiles the Cg shaders open-shacccg refuses with Sony's runtime compiler, run in Vita3K.
#
#   tools/build-shaders-vita3k.sh NAME...    compile crates/vita-app/shaders/NAME.cg into shaders/shacccg/NAME.gxp
#
# NAME ends in _v for a vertex shader, _f for a fragment shader.
# The shaders in PRECISE need exact output bytes, so they compile with fast math and fast precision off.
# MARIE_LIBSHACCCG (required): your own Vita's libshacccg.suprx. It is Sony's code and never enters the repository.
# MARIE_KEEP: when set, the run's folder (Vita3K log, results.jsonl) is kept and printed.
#
set -euo pipefail
(($# >= 1)) || { sed -n 4,10p "$0" >&2; exit 2; }
cd "$(dirname "$0")/.."
suprx="${MARIE_LIBSHACCCG:?set it to the path of your libshacccg.suprx}"
sources=crates/vita-app/shaders
shipped="$sources/shacccg"
PRECISE=(gfx_filtered_f)
work="$(mktemp -d)"
[[ -n "${MARIE_KEEP:-}" ]] && echo "run folder: $work" || trap 'rm -rf "$work"' EXIT

vpk="$(tools/art-bench-package.sh)"
mkdir -p "$work/data"
cp "$suprx" "$work/data/libshacccg.suprx"
for name in "$@"; do
    case "$name" in
    *_v) stage=vertex ;;
    *_f) stage=fragment ;;
    *) echo "$name: name must end in _v or _f" >&2; exit 1 ;;
    esac
    cp "$sources/$name.cg" "$work/data/"
    precise=""
    [[ " ${PRECISE[*]} " == *" $name "* ]] && precise=" precise"
    echo "shacccg libshacccg.suprx $name.cg $stage $name.gxp$precise" >>"$work/data/plan.txt"
done
tools/vita3k-run.sh "$work/vita3k" "$vpk" ARTB00001 "$work/data" 240 || true
cat "$work/vita3k/out/results.jsonl" 2>/dev/null || { echo "no results; Vita3K log:" >&2; tail -20 "$work/vita3k/vita3k.log" >&2; exit 1; }
mkdir -p "$shipped"
status=0
for name in "$@"; do
    if [[ -s "$work/vita3k/out/$name.gxp" ]]; then
        cp "$work/vita3k/out/$name.gxp" "$shipped/$name.gxp"
        echo "$name.gxp $(sha256sum <"$shipped/$name.gxp" | cut -c1-16)"
    else
        echo "$name.gxp was not produced" >&2
        status=1
    fi
done
exit "$status"
