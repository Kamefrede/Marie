#!/usr/bin/env bash
# Runs a Vita bench app once in a fresh, headless Vita3K and copies its results out. It is muted unless asked to record.
#
#   tools/vita3k-run.sh ROOT VPK TITLE_ID DATA_DIR [TIMEOUT_S]
#
# ROOT is created fresh: the firmware (os0, vs0, sa0) comes from the seed, the settings file is written here.
# DATA_DIR's files are copied into ux0:data/marie-bench/, with the file `bench` that makes vita-app a benchmark run; links
# are copied as links, and a DATA_DIR whose game.dat or packs.dat is not a link is refused: every run shares the converter's
# folder, 4.7 GB (`tools vita-install` writes it). The run
# ends when the app writes out/done.txt there or after TIMEOUT_S seconds (default 120); the app's outputs,
# ux0:data/marie-bench/out/, are then copied to ROOT/out/.
# MARIE_VITA3K_PLAYER=1: a player's run instead: DATA_DIR's files go into ux0:data/marie/dies-irae/, there is no `bench`
# file, and the run is meant to last until TIMEOUT_S, which then counts as its end.
# MARIE_VITA3K_SEED: a folder holding pref/{os0,vs0,sa0} (default ~/.cache/marie/vita3k-seed).
# VITA3K_APPRUN: the Vita3K binary (default the shared build).
# MARIE_VITA3K_GALLIUM: Mesa's OpenGL driver, d3d12 (default: the host GPU through D3D12, needs Mesa 26.2.6 or newer) or llvmpipe
# (Mesa's CPU rasteriser). The run fails when Vita3K's logged GPU is not the chosen driver, as Mesa falls back to llvmpipe silently.
# MARIE_VITA3K_SAVES: a folder copied into ux0:data/marie/dies-irae/saves/ before the run, as a system file `marie` wrote.
# MARIE_VITA3K_AUDIO=1: record the emulator's mixed output, at full volume, to ROOT/audio.wav through SDL's disk driver. The
# driver paces itself by the clock, not by a sound card, so the file is the samples in order, not a wall-clock record.
set -euo pipefail
(($# >= 4)) || { sed -n 4,18p "$0" >&2; exit 2; }
root="$(realpath -m "$1")" vpk="$(realpath "$2")" title_id="$3" data="$(realpath "$4")" timeout_s="${5:-120}"
seed="${MARIE_VITA3K_SEED:-$HOME/.cache/marie/vita3k-seed}"
vita3k="${VITA3K_APPRUN:-$HOME/.cache/vita-shared/vita3k/build/bin/Release/Vita3K}"
# Xvfb -displayfd fails under WSLg, which owns /tmp/.X11-unix, so the display number is fixed.
display=":${MARIE_DISPLAY:-77}"
gallium="${MARIE_VITA3K_GALLIUM:-d3d12}"
audio_driver=dummy audio_volume=0
[[ "${MARIE_VITA3K_AUDIO:-}" == 1 ]] && audio_driver=disk audio_volume=100
case "$gallium" in
d3d12) gpu_pattern='^GPU = D3D12' ;;
llvmpipe) gpu_pattern='^GPU = llvmpipe' ;;
*) echo "MARIE_VITA3K_GALLIUM must be d3d12 or llvmpipe, not $gallium" >&2; exit 2 ;;
esac

[[ -e "$root" ]] && { echo "$root exists; give a fresh folder" >&2; exit 2; }
for archive in game.dat packs.dat; do
    [[ -e "$data/$archive" && ! -L "$data/$archive" ]] && { echo "$data/$archive is a file; link it instead" >&2; exit 2; }
done
pref="$root/pref"
bench="$pref/ux0/data/marie-bench"
mkdir -p "$pref/ux0/app/$title_id" "$bench" "$root/config/Vita3K" "$root/cache/Vita3K" "$root/data"
cp -a "$seed/pref/os0" "$seed/pref/vs0" "$seed/pref/sa0" "$pref/"
unzip -q "$vpk" -d "$pref/ux0/app/$title_id"
player="$pref/ux0/data/marie/dies-irae"
if [[ "${MARIE_VITA3K_PLAYER:-}" == 1 ]]; then
    mkdir -p "$player"
    cp -a "$data/." "$player/"
else
    cp -a "$data/." "$bench/"
    touch "$bench/bench"
fi
if [[ -n "${MARIE_VITA3K_SAVES:-}" ]]; then
    mkdir -p "$pref/ux0/data/marie/dies-irae/saves"
    cp -a "$MARIE_VITA3K_SAVES/." "$pref/ux0/data/marie/dies-irae/saves/"
fi

# Keys from Vita3K's config.h; the rest keep their defaults. Asynchronous compilation is off because Vita3K drops
# every draw whose shader is still compiling (renderer/src/gl/draw.cpp), which blanks a bench's first frames.
# Surface sync is on because without it Vita3K never copies a drawn scene back to the app's memory
# (renderer/src/scene.cpp), so every frame read-back reads the buffer's zeroed start.
cat >"$root/config/Vita3K/config.yml" <<EOF
pref-path: $pref/
backend-renderer: OpenGL
async-pipeline-compilation: false
disable-surface-sync: false
initial-setup: true
show-welcome: false
check-for-updates: false
show-compile-shaders: false
show-live-area-screen: false
audio-volume: $audio_volume
log-level: 2
EOF

Xvfb "$display" -noreset -screen 0 1280x800x24 -nolisten tcp >/dev/null 2>&1 &
xvfb=$!
env -u PULSE_SERVER DISPLAY="$display" SDL_AUDIO_DRIVER="$audio_driver" SDL_AUDIO_DISK_OUTPUT_FILE="$root/audio.raw" GALLIUM_DRIVER="$gallium" \
    XDG_CONFIG_HOME="$root/config" XDG_CACHE_HOME="$root/cache" XDG_DATA_HOME="$root/data" \
    "$vita3k" --frontend sdl -r "$title_id" >"$root/vita3k.log" 2>&1 &
vita3k_pid=$!
trap 'kill -9 "$vita3k_pid" 2>/dev/null || true; kill "$xvfb" 2>/dev/null || true' EXIT

end=$((SECONDS + timeout_s))
outcome=timeout
while ((SECONDS < end)); do
    [[ -f "$bench/out/done.txt" ]] && { outcome=done; break; }
    kill -0 "$vita3k_pid" 2>/dev/null || { outcome=vita3k-exited; break; }
    sleep 0.5
done
[[ "$outcome" == timeout && "${MARIE_VITA3K_PLAYER:-}" == 1 ]] && outcome=done
kill -9 "$vita3k_pid" 2>/dev/null || true
wait "$vita3k_pid" 2>/dev/null || true
if [[ -d "$bench/out" ]]; then cp -a "$bench/out" "$root/out"; else mkdir -p "$root/out"; fi
grep -a -E '\*\*\* TTY: |\[export_sceClibPrintf\]: ' "$root/vita3k.log" >"$root/tty.txt" || true
if [[ "$audio_driver" == disk ]]; then
    # SDL logs the device as "format=F32LE channels=2 freq=48000".
    read -r format channels freq < <(grep -a -o -m1 -E 'format=[A-Z0-9]+ channels=[0-9]+ freq=[0-9]+' "$root/vita3k.log" |
        sed -E 's/format=([A-Z0-9]+) channels=([0-9]+) freq=([0-9]+)/\1 \2 \3/')
    ffmpeg -loglevel error -f "${format,,}" -ac "$channels" -ar "$freq" -i "$root/audio.raw" "$root/audio.wav"
    rm "$root/audio.raw"
    echo "audio $format ${channels}ch ${freq} Hz in $root/audio.wav"
fi
gpu="$(grep -a -o -m1 'GPU = .*' "$root/vita3k.log" || true)"
echo "${gpu:-GPU line missing}"
grep -q -E "$gpu_pattern" <<<"$gpu" || { echo "Vita3K did not render on $gallium" >&2; outcome=wrong-gpu; }
echo "outcome $outcome after $((SECONDS)) s; results in $root/out"
[[ "$outcome" == done ]]
