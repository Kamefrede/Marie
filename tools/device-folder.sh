#!/usr/bin/env bash
# Assembles the Vita data folder for a hardware session from the session's runs.
#
#   tools/device-folder.sh GAME_DIR RUNS_DIR OUT_DIR
#
# GAME_DIR holds the player's data1.dat-data4.dat, which the converter reads. RUNS_DIR has one folder per run; each holds that run's control files
# as vita-app reads them (load.dat, inputs.txt, play.txt, save.txt, frames.txt, shots.txt, compare.txt, global.dat), art-bench's
# plan.txt with its packs/ and replay/ folders, and a
# pictures.txt: every picture the run requests, from `marie`'s pictures.txt of the same run on the desktop (several
# runs' lists may be concatenated).
# OUT_DIR gets:
#   common/    pushed once: the converter's folder (`tools vita-install --pictures`): game.dat, packs.dat with
#              the picture packs and movies for the union of every run's pictures.txt, and their manifest; and the empty file
#              `bench`, which makes vita-app a benchmark run
#   runs/NAME/ each run's control files, pushed before that run by `tools/hw-session.sh stage`, which first moves the previous run's away
#   pictures.txt the union, and manifest.sha256: SHA-256 of every file under common/ and runs/
# game.dat, 2.5 GB, is shared: common/game.dat links to VITA_GAME (default ~/.cache/marie/evidence/vita-game/game.dat),
# which the converter keeps when it is whole and made from GAME_DIR's archives, and replaces with its own otherwise.
# TOOLS: the `tools` binary (default target/release/tools).
set -euo pipefail
(($# == 3)) || { sed -n 4,20p "$0" >&2; exit 2; }
game="$(realpath "$1")" runs="$(realpath "$2")" out="$(realpath -m "$3")"
tools="${TOOLS:-$(dirname "$0")/../target/release/tools}"
vita_game="${VITA_GAME:-$HOME/.cache/marie/evidence/vita-game/game.dat}"
control=(load.dat inputs.txt play.txt save.txt frames.txt shots.txt compare.txt global.dat plan.txt)

for n in 1 2 3 4; do [[ -f "$game/data$n.dat" ]] || { echo "no data$n.dat in $game" >&2; exit 1; }; done
shopt -s nullglob
run_dirs=("$runs"/*/)
((${#run_dirs[@]} > 0)) || { echo "no run folders in $runs" >&2; exit 1; }

mkdir -p "$out/common" "$out/runs"
[[ -f "$vita_game" ]] && ln -sfn "$vita_game" "$out/common/game.dat"
: >"$out/common/bench"
cat "${run_dirs[@]/%/pictures.txt}" | sed '/^$/d' | sort -u >"$out/pictures.txt"
echo "pictures: $(wc -l <"$out/pictures.txt") from ${#run_dirs[@]} runs"
"$tools" vita-install --pictures "$out/pictures.txt" "$game" "$game/data4.dat" "$out/common"

for dir in "${run_dirs[@]}"; do
    name="$(basename "$dir")"
    rm -rf "$out/runs/$name"
    mkdir -p "$out/runs/$name"
    for file in "${control[@]}"; do
        [[ -f "$dir/$file" ]] && cp "$dir/$file" "$out/runs/$name/"
    done
    for folder in packs replay; do
        [[ -d "$dir/$folder" ]] && cp -rL "$dir/$folder" "$out/runs/$name/"
    done
    echo "run $name: $(ls "$out/runs/$name" | tr '\n' ' ')"
done

(cd "$out" && find -L common runs -type f -print0 | sort -z | xargs -0 sha256sum) >"$out/manifest.sha256"
echo "manifest: $(wc -l <"$out/manifest.sha256") files, $(du -shL "$out/common" "$out/runs" | awk '{ print $1 }' | paste -sd+) in common+runs"
