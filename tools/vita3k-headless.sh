#!/usr/bin/env bash
# Drives Marie's VPK in a headless, muted Vita3K on Xvfb, with kubridge loaded (research/test-harness.md).
#
# Copied from p3vita's tools/p3vita/vita3k-headless.sh at 6f7d39a, under its MIT licence:
#
#   Copyright (c) 2026 Raikaru
#
#   Permission is hereby granted, free of charge, to any person obtaining a copy of this software and
#   associated documentation files (the "Software"), to deal in the Software without restriction, including
#   without limitation the rights to use, copy, modify, merge, publish, distribute, sublicense, and/or sell
#   copies of the Software, and to permit persons to whom the Software is furnished to do so, subject to the
#   following conditions:
#
#   The above copyright notice and this permission notice shall be included in all copies or substantial
#   portions of the Software.
#
#   THE SOFTWARE IS PROVIDED "AS IS", WITHOUT WARRANTY OF ANY KIND, EXPRESS OR IMPLIED, INCLUDING BUT NOT
#   LIMITED TO THE WARRANTIES OF MERCHANTABILITY, FITNESS FOR A PARTICULAR PURPOSE AND NONINFRINGEMENT. IN NO
#   EVENT SHALL THE AUTHORS OR COPYRIGHT HOLDERS BE LIABLE FOR ANY CLAIM, DAMAGES OR OTHER LIABILITY, WHETHER
#   IN AN ACTION OF CONTRACT, TORT OR OTHERWISE, ARISING FROM, OUT OF OR IN CONNECTION WITH THE SOFTWARE OR THE
#   USE OR OTHER DEALINGS IN THE SOFTWARE.
#
# Commands:
#   vita3k-headless.sh install VPK                 unpack VPK as the installed app, kubridge under *KERNEL,
#                                                  libshacccg.suprx in ur0:data
#   vita3k-headless.sh data DIR                    symlink DIR's files into ux0:data/marie (the engine root)
#   vita3k-headless.sh env [LINE...]               write ux0:data/marie/env.txt, one NAME=VALUE per LINE
#   vita3k-headless.sh exit [-t SECONDS]           boot on the SDL frontend, wait until the app quits, print its output
#   vita3k-headless.sh start [-f qt|sdl]           boot and leave running. qt (default) waits for the first lit
#                                                  frame and relaunches up to 3 times on a black window. sdl
#                                                  returns once the window exists: it renders reliably but takes no keys
#   vita3k-headless.sh send [-o SHOT_DIR] STEPS    replay STEPS on the running session. Exit 3 when Vita3K exited
#                                                  before or during a step, within half a second
#   vita3k-headless.sh wait-log PATTERN SECONDS [AFTER]
#                                                  wait for a TTY line after TTY line AFTER (default 0) containing
#                                                  PATTERN and print its number. Exit 0 found, 1 timeout,
#                                                  3 Vita3K exited, 4 a "marie-harness: fatal" line appeared first
#   vita3k-headless.sh find-log PATTERN [AFTER]    print the number of the first TTY line after line AFTER containing
#                                                  PATTERN, without waiting. Exit 1 when none does yet
#   vita3k-headless.sh log-line N                  print TTY line N, as numbered by wait-log and find-log
#   vita3k-headless.sh stop                        quit the running session, keep its log as $MARIE_VITA3K/vita3k.log
#                                                  and how Vita3K ended in $MARIE_VITA3K/vita3k.exit. A log over
#                                                  MARIE_LOG_TRIM bytes is trimmed first (see below)
#
# STEPS is one comma-separated string of "wait:<ms>", "key:<button>", "down:<button>", "up:<button>",
# "tap:<x>:<y>", "rtap:<x>:<y>" and "shot:<name>". "key" presses and releases a button; "down" holds it until an
# "up". "tap" touches the front panel at window pixel x:y, "rtap" the rear panel. "key" and "tap" hold until the
# loader prints the engine's dispatch marker (key 0x<vk>, touch down), and fail after 10 s without it.
# A button is a Vita name (cross circle square triangle start select up down left right l1 r1 l2 r2
# l3 r3 ps) or any X keysym passed through to xdotool. Keys need the qt frontend.
#
# Environment: MARIE_TITLE_ID (default: VITA_TITLEID in loader/CMakeLists.txt), MARIE_VITA3K (the Vita3K root:
# pref/, xdg/, session/; default ~/.cache/marie/vita3k), MARIE_VITA3K_SEED (a Vita3K root whose pref/ holds the
# firmware and ux0/tai/kubridge.skprx; default ~/.cache/kbr18-v3k), VITA3K_APPRUN (default the shared Vita3K,
# ~/.cache/vita-shared/vita3k/build/bin/Release/Vita3K), MARIE_DISPLAY (default :98), MARIE_LIBSHACCCG (the
# console's shader compiler, default /mnt/d/Vita/libshacccg.suprx: never commit it), MARIE_RENDER_TIMEOUT (seconds
# the qt window may stay black, default 120: vitaGL compiles its first shaders slowly), VITA3K_GPU (unset: Mesa's
# llvmpipe, the CPU rasteriser; `host`: the host GPU through Mesa's d3d12 driver, still on Xvfb).
#
# A long run writes tens of MB of Vita3K log, nearly all of it per-frame engine debug lines, file probes and
# handled faults (about 65 MB for a 41-minute route, research/playthrough.md). The saved vita3k.log of a run
# over MARIE_LOG_TRIM bytes (default 8388608, set it higher to keep everything) keeps the first 200 and last
# 300 lines, every marie-harness, marie-memory and marie-frames line, every fault line (pc 0x, Unhandled
# access, ExceptionRaised), and each other warning, error or loader line once. The live session log is never
# touched, so wait-log and find-log number their lines as before. A "[log trimmed] N lines" line marks each gap.
#
# A guest fault loop can write millions of lines a minute (issue #121 filled the 9.8 GB home tmpfs with 45 million),
# so the live log has a size limit too: when it passes MARIE_LOG_LIMIT bytes (default 536870912), a guard stops
# Vita3K, `stop` saves the log trimmed as above, and $MARIE_VITA3K/vita3k.flood gains the limit and the first
# error line that repeated 1000 times. $MARIE_VITA3K/vita3k.exit then reads "log flood over N bytes". Vita3K also writes
# every line to $XDG_CACHE_HOME/Vita3K/vita3k.log, a second copy the harness never reads: it is a link to /dev/null.
#
# The app's sceClibPrintf output reaches the Vita3K log at log-level 0, as "*** TTY:" lines or, in the shared
# Vita3K, as "[export_sceClibPrintf]:" lines. `app_output` accepts both.
set -euo pipefail

here="$(cd "$(dirname "$0")" && pwd)"
title_id="${MARIE_TITLE_ID:-$(sed -n 's/^set(VITA_TITLEID "\(.*\)")$/\1/p' "$here/../loader/CMakeLists.txt")}"
root="${MARIE_VITA3K:-$HOME/.cache/marie/vita3k}"
seed="${MARIE_VITA3K_SEED:-$HOME/.cache/kbr18-v3k}"
app_run="${VITA3K_APPRUN:-$HOME/.cache/vita-shared/vita3k/build/bin/Release/Vita3K}"
display="${MARIE_DISPLAY:-:98}"
shacccg="${MARIE_LIBSHACCCG:-/mnt/d/Vita/libshacccg.suprx}"
pref="$root/pref"
game_data="$pref/ux0/data/marie"
session="$root/session"
shot_dir="$root/shots"
window_timeout=60
render_timeout="${MARIE_RENDER_TIMEOUT:-120}"
black_relaunches=3
hold_ms=150
dispatch_timeout=10

log() { printf '[vita3k %(%H:%M:%S)T] %s\n' -1 "$*" >&2; }
die() { log "error: $*"; exit 2; }
seconds() { printf '%d.%03d' $(($1 / 1000)) $(($1 % 1000)); }

keysym() {
    case "$1" in
        cross) echo x ;; circle) echo c ;; square) echo z ;; triangle) echo v ;;
        start) echo Return ;; select) echo Shift_R ;;
        up) echo Up ;; down) echo Down ;; left) echo Left ;; right) echo Right ;;
        l1) echo q ;; r1) echo e ;; l2) echo u ;; r2) echo o ;; l3) echo f ;; r3) echo h ;;
        ps) echo p ;;
        *) echo "$1" ;;
    esac
}

# The firmware and settings come from the seed once; every installed app and its data stay out of it.
make_root() {
    [[ -d "$pref" ]] && return
    [[ -d "$seed/pref/os0" ]] || die "no Vita3K firmware in $seed/pref"
    mkdir -p "$root/xdg"
    rsync -a --exclude "/ux0/app/*" --exclude "/ux0/data/*" "$seed/pref/" "$pref/"
    rsync -a --exclude "/cache/" "$seed/xdg/" "$root/xdg/"
    sed -i "s|^pref-path: .*|pref-path: $pref/|; s|^log-level: .*|log-level: 0|" "$root/xdg/config/Vita3K/config.yml"
    log "made $root from $seed"
}

# Without surface sync Vita3K never writes what the GPU drew back to guest memory, and with async pipeline
# compilation it drops every draw whose host program is still compiling (p3vita's research/probe-readback.md).
sync_draws() {
    local config="$root/xdg/config/Vita3K/config.yml"
    sed -i "s|^disable-surface-sync: .*|disable-surface-sync: false|" "$config"
    if grep -q '^async-pipeline-compilation:' "$config"; then
        sed -i "s|^async-pipeline-compilation: .*|async-pipeline-compilation: false|" "$config"
    else
        echo 'async-pipeline-compilation: false' >>"$config"
    fi
}

install_vpk() {
    local vpk="$1"
    [[ -f "$vpk" ]] || die "no VPK at $vpk"
    [[ -f "$shacccg" ]] || die "no libshacccg.suprx at $shacccg (set MARIE_LIBSHACCCG)"
    make_root
    sync_draws
    [[ -f "$pref/ux0/tai/kubridge.skprx" ]] || die "no kubridge.skprx in $pref/ux0/tai"
    printf '*KERNEL\nux0:tai/kubridge.skprx\n' >"$pref/ux0/tai/config.txt"
    # vitaGL loads the console's Cg compiler from here and stops with a fatal dialog without it.
    mkdir -p "$pref/ur0/data"
    cp -u "$shacccg" "$pref/ur0/data/libshacccg.suprx"
    rm -rf "$pref/ux0/app/$title_id"
    mkdir -p "$pref/ux0/app/$title_id"
    unzip -q "$vpk" -d "$pref/ux0/app/$title_id"
    log "installed $vpk as ux0:app/$title_id, kubridge under *KERNEL"
}

# A full data tree is 4.5 GB, so each file is symlinked, not copied (hard links fail across bind mounts).
# The folders are real, so env.txt and the engine's saves never land in DIR. Every run starts from DIR alone.
install_data() {
    local dir="$1"
    [[ -f "$dir/libmalie.so" ]] || die "no libmalie.so at the top of $dir"
    make_root
    rm -rf "$game_data"
    mkdir -p "$game_data"
    cp -as "$(realpath "$dir")/." "$game_data/"
    log "linked $dir into ux0:data/marie"
}

write_env() {
    mkdir -p "$game_data"
    if (($# == 0)); then
        rm -f "$game_data/env.txt"
        return
    fi
    printf '%s\n' "$@" >"$game_data/env.txt"
}

kill_pid() {
    local pid="$1" signal="${2:-TERM}"
    kill "-$signal" "$pid" 2>/dev/null || return 0
    for _ in $(seq 50); do
        kill -0 "$pid" 2>/dev/null || return 0
        sleep 0.1
    done
    kill -9 "$pid" 2>/dev/null || true
}

stop_vita3k() {
    # Vita3K ignores SIGTERM.
    [[ -f "$session/vita3k.pid" ]] && kill_pid "$(<"$session/vita3k.pid")" KILL
    return 0
}

# Copies the session log $1 to $2, trimmed when it is over MARIE_LOG_TRIM bytes.
save_log() {
    local from="$1" to="$2" limit="${MARIE_LOG_TRIM:-8388608}"
    local size total
    size=$(stat -c %s "$from")
    if ((size <= limit)); then
        cp "$from" "$to"
        return
    fi
    total=$(wc -l <"$from")
    LC_ALL=C awk -v total="$total" -v head=200 -v tail=300 '
        function flush() { if (gap) printf "[log trimmed] %d lines\n", gap; gap = 0 }
        function once(text) { if (text in seen) return 0; seen[text] = 1; return 1 }
        {
            text = $0
            sub(/^\[[0-9:.]+\] /, "", text)
            keep = NR <= head || NR > total - tail
            if (!keep && text ~ /marie-(harness|memory|frames): /) keep = 1
            if (!keep && text ~ /pc 0x|Unhandled access|ExceptionRaised/) keep = 1
            if (!keep && text ~ /^\|[EWC]\| /) keep = once(text)
            else if (!keep && text ~ /^\|[IT]\| \[export_sceClibPrintf\]: /) keep = text !~ /• debug|ℹ info/ && once(text)
            else if (!keep && text !~ /^\|[A-Z]\| / && text !~ /^$|^Unhandled SIGSEGV at rip/) keep = once(text)
            if (keep) { flush(); print } else gap++
        }
        END { flush() }
    ' "$from" >"$to"
    log "trimmed $from from $size to $(stat -c %s "$to") bytes"
}

stop_session() {
    [[ -d "$session" ]] || return 0
    local ended="stopped by the harness"
    [[ -f "$session/vita3k.pid" ]] && ! vita3k_alive && ended=$(exit_reason)
    stop_vita3k
    if [[ -f "$session/vita3k.flooded" ]]; then
        local limit="${MARIE_LOG_LIMIT:-536870912}"
        ended="log flood over $limit bytes"
        echo "$limit bytes: $(repeated_error "$session/vita3k.log")" >>"$root/vita3k.flood"
    fi
    [[ -f "$session/vita3k.log" ]] && save_log "$session/vita3k.log" "$root/vita3k.log"
    [[ -f "$session/vita3k.pid" ]] && echo "$ended" >"$root/vita3k.exit"
    [[ -f "$session/xvfb.pid" ]] && kill_pid "$(<"$session/xvfb.pid")"
    rm -rf "$session"
}

# Xvfb -displayfd fails under WSLg, which owns /tmp/.X11-unix, so the display number is fixed.
start_xvfb() {
    [[ -d "$pref/ux0/app/$title_id" ]] || die "nothing installed as $title_id, use: $0 install VPK"
    drop_vita3k_file_log
    [[ -e "/tmp/.X${display#:}-lock" ]] && die "display $display is taken"
    mkdir -p "$session"
    # -noreset: by default Xvfb resets its server state each time its last client disconnects. Until
    # Vita3K connects, that client is xset, so its `r off` was undone the moment it exited.
    Xvfb "$display" -noreset -screen 0 1280x800x24 -nolisten tcp >/dev/null 2>&1 &
    echo $! >"$session/xvfb.pid"
    disown
    for _ in $(seq 50); do
        if DISPLAY="$display" timeout 2 xdotool getdisplaygeometry >/dev/null 2>&1; then
            # A held key would otherwise repeat as release-press pairs, which the pad reads as new presses.
            DISPLAY="$display" xset r off
            return 0
        fi
        sleep 0.1
    done
    die "Xvfb did not start on $display"
}

launch() {
    local gpu
    case "${VITA3K_GPU:-}" in
        "") gpu=llvmpipe ;;
        # Mesa's software winsys (all Xvfb offers) also drives d3d12, which renders on the GPU through /dev/dxg.
        host) gpu=d3d12 ;;
        *) die "VITA3K_GPU is unset or host, not ${VITA3K_GPU}" ;;
    esac
    [[ -x "$app_run" ]] || die "no Vita3K at $app_run (set VITA3K_APPRUN)"
    # The subshell outlives Vita3K to keep its exit status: a guest that ended the app, a host crash and a
    # kill each read differently (issue #61).
    (
        env -u PULSE_SERVER DISPLAY="$display" SDL_AUDIODRIVER=dummy GALLIUM_DRIVER="$gpu" \
            XDG_CONFIG_HOME="$root/xdg/config" XDG_DATA_HOME="$root/xdg/data" XDG_CACHE_HOME="$root/xdg/cache" \
            "$app_run" "$@" -r "$title_id" &
        echo $! >"$session/vita3k.pid"
        status=0
        wait $! || status=$?
        echo "$status" >"$session/vita3k.status"
    ) >"$session/vita3k.log" 2>&1 &
    disown
    until [[ -s "$session/vita3k.pid" ]]; do sleep 0.05; done
    guard_log_size &
    disown
}

# Vita3K's own file sink (spdlog's basic_file_sink in vita3k/util/src/logging.cpp) copies every line to
# $XDG_CACHE_HOME/Vita3K/vita3k.log, and no config key turns it off (archive-log only adds a per-title copy). A
# link to /dev/null takes the copy without a byte of disk.
drop_vita3k_file_log() {
    mkdir -p "$root/xdg/cache/Vita3K"
    ln -sf /dev/null "$root/xdg/cache/Vita3K/vita3k.log"
}

# Stops Vita3K when its live log passes MARIE_LOG_LIMIT bytes and marks the session as flooded.
guard_log_size() {
    local log="$session/vita3k.log" pid size limit="${MARIE_LOG_LIMIT:-536870912}"
    pid=$(<"$session/vita3k.pid")
    while kill -0 "$pid" 2>/dev/null; do
        size=$(stat -c %s "$log" 2>/dev/null) || return 0
        if ((size > limit)); then
            touch "$session/vita3k.flooded"
            kill_pid "$pid" KILL
            return 0
        fi
        sleep 1
    done
}

# Prints the first |E|, |W| or |C| line of the log $1, without its time, that repeats 1000 times.
repeated_error() {
    local line
    line=$(grep -a -E '^\[[0-9:.]+\] \|[EWC]\| ' "$1" | LC_ALL=C awk '
        { sub(/^\[[0-9:.]+\] /, ""); if (++seen[$0] == 1000) { print; exit } }' | LC_ALL=C tr -cd ' -~' | cut -c1-200 || true)
    echo "${line:-no error line repeated 1000 times}"
}

# Prints how a Vita3K that is no longer running ended: its exit code or the signal that killed it.
exit_reason() {
    local status
    for _ in $(seq 20); do
        [[ -s "$session/vita3k.status" ]] && break
        sleep 0.05
    done
    status=$(cat "$session/vita3k.status" 2>/dev/null) || { echo "exit status unknown"; return; }
    if ((status > 128)); then echo "killed by SIG$(kill -l $((status - 128)))"; else echo "exit code $status"; fi
}

tty_prefix='\*\*\* TTY: |\[export_sceClibPrintf\]: '

# Prints the app's own output lines of a Vita3K log.
app_output() {
    grep -a -E "$tty_prefix" "$1" | sed -E "s/.*($tty_prefix)//" || true
}

mean_brightness() {
    DISPLAY="$display" import -window "$1" -colorspace Gray -format '%[fx:int(255*mean)]' info: 2>/dev/null || echo 0
}

# Prints the app window's id. Both frontends title it "<app name> (<title id>)". Exit 1 when Vita3K exits first.
find_window() {
    local started=$SECONDS window=""
    while ((SECONDS - started < window_timeout)); do
        window=$(DISPLAY="$display" xdotool search --name "\\($title_id\\)" 2>/dev/null | head -1 || true)
        [[ -n "$window" ]] && { echo "$window"; return 0; }
        kill -0 "$(<"$session/vita3k.pid")" 2>/dev/null || return 1
        sleep 0.5
    done
    die "no app window after ${window_timeout}s, see $session/vita3k.log"
}

# About half of Qt launches show a black window on which keys never register, while the app runs
# (steinsvita's split-game test). A relaunch on a fresh Xvfb fixes it.
boot_qt() {
    local attempt window shown lit
    for attempt in $(seq "$black_relaunches"); do
        start_xvfb
        launch
        window=$(find_window) || die "Vita3K exited before its window appeared, $(exit_reason), see $root/vita3k.log"
        echo "$window" >"$session/window"
        # A fresh window can flash one non-black frame before the app draws, so require two in a row.
        shown=$SECONDS lit=0
        while ((SECONDS - shown < render_timeout)); do
            if (($(mean_brightness "$window") > 8)); then lit=$((lit + 1)); else lit=0; fi
            if ((lit == 2)); then
                log "first frame after $((SECONDS - shown))s (launch $attempt)"
                return 0
            fi
            sleep 1
        done
        log "window stayed black for ${render_timeout}s (launch $attempt of $black_relaunches)"
        stop_session
    done
    die "window stayed black on $black_relaunches launches"
}

boot_sdl() {
    start_xvfb
    launch --frontend sdl
    # An app that dies before its first frame is a result for wait-log to report, not a failed boot.
    if find_window >"$session/window"; then
        log "sdl window up"
    else
        rm -f "$session/window"
        log "Vita3K exited before its window appeared, $(exit_reason), see $root/vita3k.log"
    fi
}

# The SDL frontend runs the app given by -r and quits with it.
run_to_exit() {
    local limit="$1"
    start_xvfb
    local started=$SECONDS
    launch --frontend sdl
    while kill -0 "$(<"$session/vita3k.pid")" 2>/dev/null; do
        ((SECONDS - started < limit)) || { log "still running after ${limit}s, stopping it"; break; }
        sleep 1
    done
    log "Vita3K ran $((SECONDS - started))s, log at $root/vita3k.log"
    save_log "$session/vita3k.log" "$root/vita3k.log"
    app_output "$root/vita3k.log"
}

vita3k_alive() { kill -0 "$(<"$session/vita3k.pid")" 2>/dev/null; }

# Prints the number of the first app output line after line AFTER that contains PATTERN. Exit 1 when none does.
find_line() {
    local pattern="$1" after="$2"
    [[ -f "$session/vita3k.pid" ]] || die "no running session, use: $0 start"
    app_output "$session/vita3k.log" | LC_ALL=C awk -v after="$after" -v pattern="$pattern" \
        'NR > after && index($0, pattern) { print NR; found = 1; exit } END { exit !found }'
}

wait_log() {
    local pattern="$1" limit="$2" after="$3" started=$SECONDS
    [[ -f "$session/vita3k.pid" ]] || die "no running session, use: $0 start"
    while true; do
        find_line "$pattern" "$after" && return 0
        app_output "$session/vita3k.log" | grep -q -F 'marie-harness: fatal' && return 4
        vita3k_alive || return 3
        ((SECONDS - started < limit)) || return 1
        sleep 1
    done
}

# Vita3K keeps the pad as a level, and the app samples it every 16.7 ms. A press that ends between two samples
# never happened for the app, and under host load the samples can lie further apart than any fixed hold (issue
# #77). So a press is held until the loader prints the dispatch marker MARKER, at least hold_ms and at most
# dispatch_timeout seconds, with the log grown past byte FROM. Exit 1 when the marker never prints, 3 when
# Vita3K exits first.
hold_until_dispatched() {
    local marker="$1" from="$2" started=$SECONDS
    sleep "$(seconds "$hold_ms")"
    until tail -c "+$((from + 1))" "$session/vita3k.log" | grep -a -q -F "marie-harness: $marker"; do
        vita3k_alive || return 3
        ((SECONDS - started < dispatch_timeout)) || { log "$marker not dispatched after ${dispatch_timeout}s"; return 1; }
        sleep 0.05
    done
}

replay() {
    local steps="$1"
    [[ -f "$session/window" ]] || die "no running session, use: $0 start"
    local window
    window=$(<"$session/window")
    export DISPLAY="$display"
    mkdir -p "$shot_dir"
    local step kind arg key from status
    IFS=',' read -ra step_list <<<"$steps"
    for step in "${step_list[@]}"; do
        kind="${step%%:*}"
        arg="${step#*:}"
        vita3k_alive || { log "Vita3K exited before $step"; return 3; }
        case "$kind" in
            wait)
                # A dead Vita3K ends the wait within half a second, not at its end.
                local left="$arg"
                while ((left > 0)); do
                    sleep "$(seconds $((left < 500 ? left : 500)))"
                    left=$((left - 500))
                    vita3k_alive || { log "Vita3K exited during $step"; return 3; }
                done
                ;;
            key)
                key=$(keysym "$arg")
                xdotool windowfocus --sync "$window"
                from=$(stat -c %s "$session/vita3k.log")
                xdotool keydown "$key"
                status=0
                hold_until_dispatched "key " "$from" || status=$?
                xdotool keyup "$key"
                ((status == 0)) || return "$status"
                ;;
            down | up)
                key=$(keysym "$arg")
                xdotool windowfocus --sync "$window"
                xdotool "key$kind" "$key"
                ;;
            tap | rtap)
                # A mouse press on the window. Vita3K takes the left button as a front touch at x:y and the
                # right button as a rear touch. The loader keeps rear touch from the engine, so only a front
                # touch has a dispatch marker to wait for.
                local button=1
                [[ "$kind" == rtap ]] && button=3
                xdotool mousemove --window "$window" "${arg%%:*}" "${arg#*:}"
                from=$(stat -c %s "$session/vita3k.log")
                xdotool mousedown "$button"
                status=0
                if [[ "$kind" == tap ]]; then
                    hold_until_dispatched "touch down" "$from" || status=$?
                else
                    sleep "$(seconds "$hold_ms")"
                fi
                xdotool mouseup "$button"
                ((status == 0)) || return "$status"
                ;;
            shot)
                import -window "$window" "png:$shot_dir/$arg.png" || { vita3k_alive || return 3; return 1; }
                log "shot $shot_dir/$arg.png"
                ;;
            *) die "unknown step: $step" ;;
        esac
    done
}

command="${1:-}"
[[ -n "$command" ]] && shift
limit=300
frontend=qt
while getopts 'f:o:t:' opt; do
    case "$opt" in
        f) frontend="$OPTARG" ;;
        o) shot_dir=$(realpath -m "$OPTARG") ;;
        t) limit="$OPTARG" ;;
        *) die "bad option" ;;
    esac
done
shift $((OPTIND - 1))

case "$command" in
    install)
        (($# == 1)) || die "usage: $0 install VPK"
        install_vpk "$1"
        ;;
    data)
        (($# == 1)) || die "usage: $0 data DIR"
        install_data "$1"
        ;;
    env) write_env "$@" ;;
    exit)
        [[ -d "$session" ]] && die "a session is already running, use: $0 stop"
        trap stop_session EXIT
        run_to_exit "$limit"
        ;;
    start)
        [[ -d "$session" ]] && die "a session is already running, use: $0 stop"
        trap stop_session EXIT
        case "$frontend" in
            qt) boot_qt ;;
            sdl) boot_sdl ;;
            *) die "frontend is qt or sdl, not $frontend" ;;
        esac
        trap - EXIT
        log "running on $display, log at $session/vita3k.log"
        ;;
    send)
        (($# == 1)) || die "usage: $0 send [-o SHOT_DIR] STEPS"
        replay "$1"
        ;;
    wait-log)
        (($# == 2 || $# == 3)) || die "usage: $0 wait-log PATTERN SECONDS [AFTER]"
        wait_log "$1" "$2" "${3:-0}"
        ;;
    find-log)
        (($# == 1 || $# == 2)) || die "usage: $0 find-log PATTERN [AFTER]"
        find_line "$1" "${2:-0}"
        ;;
    log-line)
        (($# == 1)) || die "usage: $0 log-line N"
        app_output "$session/vita3k.log" | sed -n "$1{p;q}"
        ;;
    stop) stop_session ;;
    *) die "usage: $0 install|data|env|exit|start|send|wait-log|find-log|log-line|stop (see the header of $0)" ;;
esac
