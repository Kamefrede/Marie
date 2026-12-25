#!/usr/bin/env bash
# Drives a hardware session on the owner's Vita through vita-agent, from WSL.
#
#   tools/hw-session.sh check                  serve up, server status, console snapshot, ux0 free space, existing bench
#                                              folder and data*.dat, game.dat and packs.dat files (read-only)
#   tools/hw-session.sh push DATA_DIR          copies DATA_DIR's files into ux0:data/marie-bench/, skipping files the
#                                              Vita already holds with the same size and SHA-256, and adds the empty
#                                              file `bench` that makes vita-app a benchmark run (job)
#   tools/hw-session.sh stage RUN_DIR          moves the previous run's control files (inputs.txt, load.dat, ...), and the
#                                              player folder's saves/ and log.txt, into ux0:data/marie-bench/prev/STAMP/,
#                                              then pushes RUN_DIR's files; its saves/ goes to the player folder, where
#                                              every run keeps its saves (job)
#   tools/hw-session.sh install VPK            uploads VPK to ux0:data/marie-bench-pkg/ and installs it (job)
#   tools/hw-session.sh run TITLE_ID TIMEOUT_S launches TITLE_ID (art-bench ARTB*, needing plan.txt, vita-app LCHK*,
#                                              needing game.dat and packs.dat, or the release MARIE0001, needing bench
#                                              too), waits for ux0:data/marie-bench/out/done.txt or TIMEOUT_S, records
#                                              performance samples and events, then pulls the out/ folder, and
#                                              MARIE0001's log.txt and saves/ (job)
#   tools/hw-session.sh status [JOB_DIR]       the newest (or given) job's state and log tail
#   tools/hw-session.sh poweroff               powers the Vita off once no app and no job runs
#
# A job runs detached and returns at once; `status` follows it. One job runs at a time. Nothing on the Vita is deleted:
# a changed input is overwritten (vita-agent keeps the replaced file as a hidden .old copy), and a run first moves the
# previous run's outputs into ux0:data/marie-bench/prev/STAMP/, and stage moves the previous run's control files there.
# Inputs live in ux0:data/marie-bench/ (push), outputs in ux0:data/marie-bench/out/ (the app writes results.jsonl,
# done.txt and frames there). Run touches only out/: it archives and pulls that folder and never moves an input.
# vita-agent has no command that hashes a file already on the Vita, so the PC keeps a ledger of every file it
# uploaded or verified (path, bytes, SHA-256, Vita modification time). A file the ledger does not know but whose size
# matches is downloaded once and hashed.
#
# VITA_AGENT_CONFIG_DIR: the vita-agent config directory (required).
# VITA_AGENT: the launcher (default ~/tools/vita-agent-use/vita-agent).
# MARIE_HW_EVIDENCE: where jobs and pulled results go (default ~/.cache/marie/evidence/hw1).
# MARIE_HW_STATE: the ledger and the measured transfer rate (default ~/.cache/marie/hw-state).
set -euo pipefail

va_bin="${VITA_AGENT:-$HOME/tools/vita-agent-use/vita-agent}"
evidence="${MARIE_HW_EVIDENCE:-$HOME/.cache/marie/evidence/hw1}"
state="${MARIE_HW_STATE:-$HOME/.cache/marie/hw-state}"
ledger="$state/vita-ledger.jsonl"
hashes="$state/local-hashes.tsv"
jobs="$evidence/jobs"
bench=ux0:data/marie-bench
outputs=$bench/out
player=ux0:data/marie/dies-irae
release_title=MARIE0001
pkg_dir=ux0:data/marie-bench-pkg
# Files the apps read from $bench to pick a run's mode; a file left over from an earlier run changes the next one.
control_files=(inputs.txt play.txt save.txt load.dat shots.txt compare.txt plan.txt frames.txt global.dat
    label.txt exact.txt budget.txt grains.txt skips.txt stop.txt dump-copies.txt vita-films.txt)
protected_title=P3VB00001
# No transfer rate has been measured yet; the first upload over 8 MiB replaces this guess in $state/rate.
assumed_rate=1500000
call_limit_s="${MARIE_HW_CALL_LIMIT_S:-250}"

die() { echo "hw-session: $*" >&2; exit 1; }
usage() { sed -n 4,19p "$0" >&2; exit 2; }
note() { echo "[$(date +%H:%M:%S)] $*"; }

# Runs vita-agent and prints only its final JSON line; fails when that line is missing or its status is not ok.
# `fs upload` ends with the native reply itself, which has no status field; vita-agent's exit code already covers it.
va() {
    local out last
    out="$(timeout "$call_limit_s" "$va_bin" "$@")" || {
        echo "vita-agent $1 $2 failed: $(tail -c 600 <<<"$out")" >&2
        return 1
    }
    last="$(grep '^{' <<<"$out" | tail -n 1)"
    jq -e '.status == "ok" or (has("status") | not)' >/dev/null 2>&1 <<<"$last" || {
        echo "vita-agent $1 $2 returned: ${last:-$(tail -c 600 <<<"$out")}" >&2
        return 1
    }
    printf '%s\n' "$last"
}

require_config() {
    [[ -n "${VITA_AGENT_CONFIG_DIR:-}" ]] || die "set VITA_AGENT_CONFIG_DIR to the vita-agent config directory"
    [[ -f "$VITA_AGENT_CONFIG_DIR/config.json" ]] || die "no config.json in $VITA_AGENT_CONFIG_DIR"
    mkdir -p "$evidence" "$state" "$jobs"
    touch "$ledger" "$hashes"
}

require_connected() {
    va server status | jq -e '.result.connected == true' >/dev/null || die "serve is not connected; run check first"
}

require_no_run() {
    local phase
    phase="$(va server status | jq -r '.result.run.phase // "none"')"
    case "$phase" in none | completed | cancelled | failed | connection_lost) ;; *) die "a vita-agent run is $phase" ;; esac
}

require_no_app() {
    local running
    running="$(va app running | jq -r '[.result.entries[].title_id] | join(" ")')"
    [[ -z "$running" ]] || die "apps still running: $running"
}

refuse_protected() {
    [[ "$1" != "$protected_title" ]] || die "$protected_title is off limits"
}

ensure_serve() {
    local lock="$VITA_AGENT_CONFIG_DIR/pc/server/server.lock"
    if ! va server status >/dev/null 2>&1; then
        note "starting vita-agent serve (log: $evidence/serve.log)"
        setsid nohup "$va_bin" serve >>"$evidence/serve.log" 2>&1 </dev/null &
    fi
    for _ in $(seq 60); do
        va server status 2>/dev/null | jq -e '.result.connected == true' >/dev/null && return
        sleep 1
    done
    die "serve is not connected after 60 s; see $evidence/serve.log and server status (lock: $lock)"
}

ux0_free_bytes() {
    va system snapshot | jq -r '[.. | objects | .ux0? | objects | .free_bytes? | select(. != null)] | first // empty'
}

# Entries of one Vita directory as "kind<TAB>name<TAB>bytes<TAB>modified" lines; nothing when it does not exist.
vita_entries() {
    local listing
    listing="$(va fs list "$1" 2>/dev/null)" || return 0
    jq -r '.result.entries[] | [.kind, .name, (.bytes // ""), (.modified // "")] | @tsv' <<<"$listing"
}

vita_exists() { va fs stat "$1" >/dev/null 2>&1; }

vita_mkdir_p() {
    local path="$1" prefix="${1%%/*}" rest="${1#*/}" part
    [[ "$path" == */* ]] || return 0
    IFS=/ read -ra parts <<<"$rest"
    for part in "${parts[@]}"; do
        prefix="$prefix/$part"
        vita_exists "$prefix" || va fs mkdir "$prefix" >/dev/null
    done
}

ledger_has() {
    local path="$1" bytes="$2" modified="$3" sha="${4:-}"
    jq -e -s --arg p "$path" --arg b "$bytes" --arg m "$modified" --arg s "$sha" \
        'map(select(.path == $p)) | last | . != null and .bytes == $b and .modified == $m and ($s == "" or .sha256 == $s)' \
        "$ledger" >/dev/null
}

# Records PATH with SHA256, taking its size and modification time from the parent's listing, as every comparison does.
ledger_add() {
    local path="$1" sha="$2" kind name bytes modified
    while IFS=$'\t' read -r kind name bytes modified; do
        [[ "$kind" != directory && "${path%/*}/$name" == "$path" ]] || continue
        jq -c -n --arg p "$path" --arg s "$sha" --arg b "$bytes" --arg m "$modified" \
            '{path: $p, sha256: $s, bytes: $b, modified: $m}' >>"$ledger"
        return
    done < <(vita_entries "${path%/*}")
    die "$path is not in its folder's listing after the transfer"
}

local_sha256() {
    local file key cached sum
    file="$(realpath "$1")"
    key="$file|$(stat -c '%s|%Y' "$file")"
    cached="$(awk -F '\t' -v k="$key" '$1 == k { s = $2 } END { print s }' "$hashes")"
    [[ -n "$cached" ]] && { echo "$cached"; return; }
    sum="$(sha256sum "$file" | cut -d ' ' -f 1)"
    printf '%s\t%s\n' "$key" "$sum" >>"$hashes"
    echo "$sum"
}

transfer_rate() {
    [[ -s "$state/rate" ]] && cat "$state/rate" || echo "$assumed_rate"
}

seconds_for() { echo $(($1 / $(transfer_rate) + 1)); }

# Uploads SRC to the Vita path DEST and records it in the ledger; OVERWRITE is yes or no.
upload() {
    local src="$1" dest="$2" overwrite="$3" sha bytes started elapsed flags=()
    sha="$(local_sha256 "$src")"
    bytes="$(stat -L -c %s "$src")"
    [[ "$overwrite" == yes ]] && flags=(--overwrite --yes)
    note "upload $dest ($bytes B, about $(seconds_for "$bytes") s)"
    started=$SECONDS
    va fs upload "${flags[@]}" "$(realpath "$src")" "$dest" |
        jq -e '.code == 0 and .complete == true and .verified == true' >/dev/null ||
        die "upload of $dest not confirmed complete and verified"
    elapsed=$((SECONDS - started))
    ((bytes > 8388608 && elapsed > 0)) && echo $((bytes / elapsed)) >"$state/rate"
    ledger_add "$dest" "$sha"
    note "uploaded $dest in $elapsed s"
}

# Hashes a Vita file the ledger does not know by downloading it; prints its SHA-256.
vita_sha256() {
    local tmp="$state/verify.tmp" sum
    rm -f "$tmp"
    va fs download "$1" "$tmp" >/dev/null || die "download of $1 for hashing failed"
    sum="$(sha256sum "$tmp" | cut -d ' ' -f 1)"
    rm -f "$tmp"
    echo "$sum"
}

job_push() {
    local data="$1" rel src dest dir name kind bytes modified local_bytes sha remote
    local -A remote_bytes=() remote_modified=() listed=()
    cd "$data"
    mapfile -t files < <(find -L . -type f -printf '%P\n' | sort)
    vita_mkdir_p "$bench"
    for rel in "${files[@]}"; do
        dest="$bench/$rel"
        dir="${dest%/*}"
        if [[ -z "${listed[$dir]:-}" ]]; then
            listed[$dir]=1
            while IFS=$'\t' read -r kind name bytes modified; do
                [[ "$kind" == directory ]] && continue
                remote_bytes["$dir/$name"]="$bytes"
                remote_modified["$dir/$name"]="$modified"
            done < <(vita_entries "$dir")
        fi
        src="$data/$rel"
        local_bytes="$(stat -L -c %s "$src")"
        remote="${remote_bytes[$dest]:-}"
        if [[ -z "$remote" ]]; then
            vita_mkdir_p "$dir"
            upload "$src" "$dest" no
            continue
        fi
        sha="$(local_sha256 "$src")"
        if [[ "$remote" == "$local_bytes" ]] && ledger_has "$dest" "$remote" "${remote_modified[$dest]}" "$sha"; then
            note "skip $dest (ledger: same size and SHA-256)"
            continue
        fi
        if [[ "$remote" == "$local_bytes" ]] && ! ledger_has "$dest" "$remote" "${remote_modified[$dest]}"; then
            note "hash $dest on the Vita by download ($remote B, about $(seconds_for "$remote") s)"
            if [[ "$(vita_sha256 "$dest")" == "$sha" ]]; then
                ledger_add "$dest" "$sha"
                note "skip $dest (downloaded copy matches SHA-256)"
                continue
            fi
        fi
        note "$dest differs from $rel; overwriting (the replaced copy stays hidden on ux0 and keeps using space)"
        upload "$src" "$dest" yes
    done
    if ! vita_exists "$bench/bench"; then
        printf 1 >"$state/bench"  # vita-agent drops an empty file.
        upload "$state/bench" "$bench/bench" no
    fi
    note "push complete: ${#files[@]} files in $bench"
}

cmd_push() {
    local data="${1:?DATA_DIR}" total=0 count=0 free need bytes
    [[ -d "$data" ]] || die "$data is not a directory"
    data="$(realpath "$data")"
    require_config
    require_connected
    while read -r bytes; do total=$((total + bytes)); count=$((count + 1)); done < <(find -L "$data" -type f -printf '%s\n')
    free="$(ux0_free_bytes)"
    echo "push: $count files, $total B in $data"
    echo "worst case (nothing on the Vita yet): about $(seconds_for "$total") s at $(transfer_rate) B/s" \
        "($([[ -s "$state/rate" ]] && echo measured || echo assumed, not measured))"
    echo "ux0 free: ${free:-unknown} B"
    need=$((total + 268435456))
    [[ -z "$free" ]] || ((free >= need)) || echo "warning: ux0 may run short if every file is uploaded (needs $need B with a 256 MiB margin); files already present are skipped"
    start_job push "$data"
}

job_install() {
    local vpk="$1" title="$2" sha dest op result
    sha="$(local_sha256 "$vpk")"
    dest="$pkg_dir/$(basename "${vpk%.*}")-${sha:0:12}.vpk"
    vita_mkdir_p "$pkg_dir"
    if vita_exists "$dest"; then note "$dest already on the Vita"; else upload "$vpk" "$dest" no; fi
    op="$(od -An -N16 -tx1 /dev/urandom | tr -d ' \n')"
    echo "$op" >"$job_dir/install-operation-id"
    note "install $dest as $title (operation $op)"
    va app install --yes --no-wait --operation-id "$op" "$dest" >"$job_dir/install-start.json"
    while :; do
        result="$(va app install-status "$op")"
        jq -e '.result.running == true' >/dev/null <<<"$result" || break
        sleep 5
    done
    echo "$result" >"$job_dir/install-result.json"
    jq -e --arg t "$title" '.result.installed == true and (.result.code // 0) == 0 and .result.title_id == $t' \
        >/dev/null <<<"$result" || die "install not confirmed: $result"
    note "installed $title"
}

cmd_install() {
    local vpk="${1:?VPK}" title
    [[ -f "$vpk" && "$vpk" == *.vpk ]] || die "$vpk is not a .vpk file"
    vpk="$(realpath "$vpk")"
    title="$(unzip -p "$vpk" sce_sys/param.sfo | python3 -c '
import struct, sys
sfo = sys.stdin.buffer.read()
keys, values, count = struct.unpack_from("<III", sfo, 8)
for i in range(count):
    key_off, _, length, _, value_off = struct.unpack_from("<HHIII", sfo, 20 + 16 * i)
    key = sfo[keys + key_off:sfo.index(b"\0", keys + key_off)]
    if key == b"TITLE_ID":
        print(sfo[values + value_off:values + value_off + length].rstrip(b"\0").decode())
')"
    [[ "$title" =~ ^[A-Z0-9]{9}$ ]] || die "no TITLE_ID in $vpk's param.sfo"
    refuse_protected "$title"
    require_config
    require_connected
    require_no_run
    echo "install: $vpk ($title, $(stat -c %s "$vpk") B)"
    start_job install "$vpk" "$title"
}

job_stage() {
    local run_dir="$1" stamp kind name bytes modified moved=0
    local -A control=()
    stamp="$(date +%Y%m%d-%H%M%S)"
    for name in "${control_files[@]}"; do control[$name]=1; done
    while IFS=$'\t' read -r kind name bytes modified; do
        [[ "$kind" != directory && -n "${control[$name]:-}" ]] || continue
        ((moved++)) || vita_mkdir_p "$bench/prev/$stamp"
        va fs move "$bench/$name" "$bench/prev/$stamp/$name" >/dev/null
        note "moved earlier control file $name to prev/$stamp/"
    done < <(vita_entries "$bench")
    for name in saves log.txt; do
        vita_exists "$player/$name" || continue
        vita_mkdir_p "$bench/prev/$stamp"
        va fs move "$player/$name" "$bench/prev/$stamp/$name" >/dev/null
        note "moved the player folder's $name to prev/$stamp/"
    done
    if vita_exists "$bench/saves"; then
        vita_mkdir_p "$bench/prev/$stamp"
        va fs move "$bench/saves" "$bench/prev/$stamp/unused-saves" >/dev/null
        note "moved an earlier stage's saves to prev/$stamp/unused-saves"
    fi
    note "staging $run_dir"
    # vita-agent takes a finished upload of the same source and destination as done, even once the file has gone.
    cp -rL "$run_dir" "$job_dir/staged"
    job_push "$job_dir/staged"
    if [[ -d "$run_dir/saves" ]]; then
        vita_mkdir_p "$player"
        va fs move "$bench/saves" "$player/saves" >/dev/null
        note "saves/ is in $player"
    fi
}

cmd_stage() {
    local run_dir="${1:?RUN_DIR}"
    [[ -d "$run_dir" ]] || die "$run_dir is not a directory"
    run_dir="$(realpath "$run_dir")"
    require_config
    require_connected
    require_no_run
    require_no_app
    echo "stage: $run_dir ($(find -L "$run_dir" -type f | wc -l) files)"
    start_job stage "$run_dir"
}

# Moves every file the previous run left in out/ into prev/STAMP/.
archive_outputs() {
    local stamp="$1" kind name bytes modified moved=0
    vita_exists "$outputs" || return 0
    while IFS=$'\t' read -r kind name bytes modified; do
        [[ "$kind" == directory ]] && continue
        ((moved++)) || vita_mkdir_p "$bench/prev/$stamp"
        va fs move "$outputs/$name" "$bench/prev/$stamp/$name" >/dev/null
        note "moved earlier output $name to prev/$stamp/"
    done < <(vita_entries "$outputs")
}

# Downloads every file under DIR, mirroring the layout under OUT.
pull() {
    local dir="$1" out="$2" kind name bytes modified
    mkdir -p "$out"
    while IFS=$'\t' read -r kind name bytes modified; do
        if [[ "$kind" == directory ]]; then
            pull "$dir/$name" "$out/$name"
            continue
        fi
        va fs download "$dir/$name" "$out/$name" >/dev/null || note "download of $dir/$name failed"
        note "pulled $dir/$name ($bytes B)"
    done < <(vita_entries "$dir")
}

job_run() {
    local title="$1" timeout_s="$2" stamp run_id cursor deadline reply phase
    stamp="$(date +%Y%m%d-%H%M%S)"
    archive_outputs "$stamp"
    jq -n --arg t "$title" --argjson s "$timeout_s" --arg p "$outputs/done.txt" '{
        title_id: $t, timeout_s: $s, performance_interval_ms: 1000, close_on_completion: true,
        completion: {log: {path: $p, literal: "done"}}}' >"$job_dir/run.json"
    cursor="$(va server events --limit 1 | jq -r '.result.latest')"
    reply="$(va run start "$job_dir/run.json")"
    echo "$reply" >"$job_dir/run-start.json"
    run_id="$(jq -r '.result.run_id' <<<"$reply")"
    note "run $run_id started: $title, timeout $timeout_s s"
    deadline=$((SECONDS + timeout_s + 180))
    while ((SECONDS < deadline)); do
        reply="$(va server events --after "$cursor" --wait 30 --limit 1024)" || { sleep 5; continue; }
        jq -c '.result.events[]' <<<"$reply" >>"$job_dir/events.jsonl"
        jq -e '.result.lost > 0' >/dev/null <<<"$reply" && note "events lost after $cursor: $(jq -c '.result | {lost, journal}' <<<"$reply")"
        cursor="$(jq -r '.result.next' <<<"$reply")"
        jq -c 'select(.type // "" | test("^(coredump\\.|dialog\\.error|connection\\.|events\\.overflow|performance\\.overflow|run\\.)"))' \
            <(jq -c '.result.events[]' <<<"$reply") || true
        jq -e --arg r "$run_id" '[.result.events[] | select(.type == "run.finished" and .run_id == $r)] | length > 0' \
            >/dev/null <<<"$reply" && break
    done
    va run status >"$job_dir/run-status.json" || true
    phase="$(jq -r '.result.phase // "unknown"' "$job_dir/run-status.json" 2>/dev/null || echo unknown)"
    note "run phase: $phase"
    jq -c 'select(.type == "performance.sample")' "$job_dir/events.jsonl" >"$job_dir/performance.jsonl" || true
    jq -r 'select(.type == "tty.data") | .text // empty' "$job_dir/events.jsonl" >"$job_dir/tty.txt" || true
    if vita_exists "$outputs"; then pull "$outputs" "$job_dir/marie-bench/out"; else note "no out/ folder on the Vita"; fi
    if [[ "$title" == "$release_title" ]]; then
        if vita_exists "$player/log.txt"; then
            va fs download "$player/log.txt" "$job_dir/log.txt" >/dev/null || note "download of log.txt failed"
            note "the game wrote log.txt: a player would have seen an error"
        fi
        if vita_exists "$player/saves"; then pull "$player/saves" "$job_dir/saves"; fi
    fi
    [[ -f "$job_dir/marie-bench/out/done.txt" ]] || note "no done.txt pulled"
    [[ "$phase" == completed ]] || die "run ended as $phase; see run-status.json and events.jsonl"
}

cmd_run() {
    local title="${1:?TITLE_ID}" timeout_s="${2:?TIMEOUT_S}" needed file
    [[ "$title" =~ ^[A-Z0-9]{9}$ ]] || die "TITLE_ID must be 9 uppercase letters or digits"
    [[ "$timeout_s" =~ ^[0-9]+$ ]] && ((timeout_s >= 1 && timeout_s <= 3600)) || die "TIMEOUT_S must be 1..3600"
    refuse_protected "$title"
    require_config
    require_connected
    require_no_run
    require_no_app
    case "$title" in
    ARTB*) needed=(plan.txt) ;;
    LCHK*) needed=(game.dat packs.dat) ;;
    "$release_title") needed=(bench game.dat packs.dat) ;;
    *) die "$title is neither art-bench (ARTB*), vita-app (LCHK*) nor the release ($release_title)" ;;
    esac
    for file in "${needed[@]}"; do
        vita_exists "$bench/$file" || die "$bench/$file is missing; push the inputs first"
    done
    start_job "run-$title" "$title" "$timeout_s"
}

cmd_check() {
    local out snapshot kind name bytes modified dir
    require_config
    ensure_serve
    out="$evidence/check-$(date +%Y%m%d-%H%M%S)"
    mkdir -p "$out"
    va server status >"$out/server-status.json"
    jq -r '.result | "server: connected \(.connected), error \(.connection_error // "none"), unresolved \(.unresolved // [] | length)"' "$out/server-status.json"
    snapshot="$(va system snapshot)"
    echo "$snapshot" >"$out/snapshot.json"
    va system capabilities >"$out/capabilities.json" || true
    echo "ux0 free: $(ux0_free_bytes || echo unknown) B"
    echo "running apps: $(va app running | jq -r '[.result.entries[].title_id] | join(" ") | if . == "" then "none" else . end')"
    if vita_exists "$bench"; then
        echo "$bench exists:"
        vita_entries "$bench" | tee "$out/marie-bench.tsv" | awk -F '\t' '{ print "  " $1 " " $2 " " $3 " B" }'
    else
        echo "$bench does not exist"
    fi
    echo "data*.dat, game.dat and packs.dat on ux0 (ux0:, ux0:data and its subfolders, one level):"
    for dir in ux0: ux0:data $(vita_entries ux0:data | awk -F '\t' '$1 == "directory" { print "ux0:data/" $2 }'); do
        while IFS=$'\t' read -r kind name bytes modified; do
            [[ "$kind" != directory && ("${name,,}" == data*.dat || "${name,,}" == game.dat || "${name,,}" == packs.dat) ]] && printf '  %s/%s %s B %s\n' "${dir%/}" "$name" "$bytes" "$modified"
        done < <(vita_entries "$dir")
    done | tee "$out/data-dat.txt"
    echo "saved to $out"
}

cmd_poweroff() {
    require_config
    require_connected
    [[ -z "$(running_job)" ]] || die "job $(running_job) is still running"
    require_no_run
    require_no_app
    local reply
    reply="$(timeout "$call_limit_s" "$va_bin" system poweroff | grep '^{' | tail -n 1)" || true
    echo "$reply" >"$evidence/poweroff-$(date +%Y%m%d-%H%M%S).json"
    jq -e '.status == "accepted" and .result.power == "off_after_response"' >/dev/null 2>&1 <<<"$reply" ||
        die "poweroff not accepted: ${reply:-no reply}"
    echo "poweroff accepted; the Vita needs its power button to start again"
}

running_job() {
    local dir
    for dir in "$jobs"/*/; do
        [[ -f "$dir/pid" && "$(cat "$dir/status" 2>/dev/null)" == running ]] || continue
        kill -0 "$(cat "$dir/pid")" 2>/dev/null && { echo "${dir%/}"; return; }
    done
}

start_job() {
    local name="$1" dir
    shift
    [[ -z "$(running_job)" ]] || die "job $(running_job) is still running"
    dir="$jobs/$(date +%Y%m%d-%H%M%S.%N)-$name"
    mkdir -p "$dir"
    echo running >"$dir/status"
    setsid nohup "$0" _job "$dir" "$name" "$@" >"$dir/log" 2>&1 </dev/null &
    echo $! >"$dir/pid"
    echo "job started: $dir"
    echo "follow it with: $0 status $dir"
}

run_job() {
    job_dir="$1"
    local kind="${2%%-*}"
    shift 2
    trap 'code=$?; [[ $code == 0 ]] && echo done >"$job_dir/status" || echo "failed (exit $code)" >"$job_dir/status"' EXIT
    call_limit_s=0
    "job_$kind" "$@"
}

cmd_status() {
    local dir="${1:-}"
    [[ -n "$dir" ]] || dir="$(ls -1d "$jobs"/*/ 2>/dev/null | tail -n 1)"
    [[ -n "$dir" && -d "$dir" ]] || die "no job yet"
    dir="${dir%/}"
    echo "$dir: $(cat "$dir/status")"
    tail -n 20 "$dir/log"
}

case "${1:-}" in
check) cmd_check ;;
push) shift; cmd_push "$@" ;;
stage) shift; cmd_stage "$@" ;;
install) shift; cmd_install "$@" ;;
run) shift; cmd_run "$@" ;;
status) shift; cmd_status "$@" ;;
poweroff) cmd_poweroff ;;
_job) shift; run_job "$@" ;;
*) usage ;;
esac
