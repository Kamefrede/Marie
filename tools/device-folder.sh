#!/usr/bin/env bash
# Assembles the Vita data folder for a hardware session from the session's runs.
#
#   tools/device-folder.sh GAME_DIR RUNS_DIR OUT_DIR
#
# GAME_DIR holds the player's data1.dat-data4.dat.
# RUNS_DIR has one folder per run, with any of:
#   load.dat, inputs.txt, play.txt, save.txt, frames.txt, shots.txt, compare.txt, global.dat: vita-app's control files
#   plan.txt, packs/, replay/: art-bench's
#   pictures.txt: every picture the run requests, as `marie` writes it for the same run on the desktop
#
# OUT_DIR gets:
#   common/       pushed once: game.dat, packs.dat, their manifest and the file `bench`, which makes a benchmark run
#   runs/NAME/    each run's control files, pushed before that run by `tools/hw-session.sh stage`
#   pictures.txt  the union of the runs' lists
#   manifest.sha256
#
# VITA_GAME: a game.dat to share between sessions. The converter replaces it unless it is whole and made from GAME_DIR.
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
