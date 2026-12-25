#!/usr/bin/env bash
# Runs a Vita bench app once in a fresh, headless Vita3K and copies its results out.
#
#   tools/vita3k-run.sh ROOT VPK TITLE_ID DATA_DIR [TIMEOUT_S]
#
# ROOT is created fresh. DATA_DIR's files are copied into ux0:data/marie-bench/.
# Its game.dat and packs.dat must be links.
# The run ends when the app writes out/done.txt or after TIMEOUT_S seconds (default 120).
# ux0:data/marie-bench/out/ is then copied to ROOT/out/.
# MARIE_VITA3K_PLAYER=1: a player's run until TIMEOUT_S.
# DATA_DIR then goes into ux0:data/marie/dies-irae/.
# MARIE_VITA3K_SEED: a folder holding pref/{os0,vs0,sa0}.
# VITA3K_APPRUN: the Vita3K binary.
# MARIE_VITA3K_GALLIUM: Mesa's OpenGL driver, d3d12 (default, needs Mesa 26.2.6 or newer) or llvmpipe.
# Mesa falls back to llvmpipe silently, so the run fails when Vita3K logs another GPU.
# MARIE_VITA3K_SAVES: a folder copied into ux0:data/marie/dies-irae/saves/ before the run.
# MARIE_VITA3K_AUDIO=1: record the emulator's output to ROOT/audio.wav through SDL's disk driver.
# The file holds the samples in order. The driver keeps no wall-clock time.
#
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

# Vita3K drops every draw whose shader is still compiling, so asynchronous compilation is off. Without surface sync it
# never copies a drawn scene back to the app's memory, and frame read-backs come out zeroed.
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
