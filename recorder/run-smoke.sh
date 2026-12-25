#!/usr/bin/env bash
# Runs the recorder smoke test from WSL: the stub exe loads the proxy version.dll through Windows interop.
# Usage: run-smoke.sh [dir with version.dll and smoke-stub.exe]   (default: next to this script, else the build output)
#
# When the hooks go in too late in pass 1, pass 2 holds the stub's first timeGetTime call until they are in.
set -uo pipefail

here=$(cd "$(dirname "$0")" && pwd)
src=${1:-$here}
[[ -f "$src/version.dll" ]] || src="$here/target/i686-pc-windows-gnu/release"
dest="${MARIE_REFERENCE_DIR:?set it to a folder on a Windows drive}/smoke"
scale=4
sleep_ms=100

mkdir -p "$dest"
cp "$src/version.dll" "$src/smoke-stub.exe" "$dest/" || { echo "FAIL: cannot copy binaries from $src"; exit 1; }

failures=()
check() { # check <description> <command...>
  if "${@:2}"; then echo "  ok   $1"; else echo "  FAIL $1"; failures+=("$1"); fi
}

run_pass() { # run_pass <gate 0|1>
  local gate=$1 out status trace
  rm -f "$dest/trace.jsonl"
  echo "== pass gate=$gate: (cd $dest && MARIE_RECORDER_GATE=$gate MARIE_RECORDER_CLOCK_SCALE=$scale timeout 60 ./smoke-stub.exe)"
  out=$(cd "$dest" && MARIE_RECORDER_GATE=$gate MARIE_RECORDER_CLOCK_SCALE=$scale \
    WSLENV="${WSLENV:+$WSLENV:}MARIE_RECORDER_GATE:MARIE_RECORDER_CLOCK_SCALE" timeout 60 ./smoke-stub.exe 2>&1)
  status=$?
  trace=$(cat "$dest/trace.jsonl" 2>/dev/null)
  echo "-- stdout (exit $status)"; echo "$out"
  echo "-- trace.jsonl"; echo "$trace"
  echo "-- criteria"
  failures=()

  check "stub exits 0" test "$status" -eq 0
  local size
  size=$(sed -n 's/^version_info_size \([0-9]*\).*/\1/p' <<<"$out")
  check "forwarded GetFileVersionInfoSizeW returned a size ($size)" test "${size:-0}" -gt 0
  check "proxy allowed the stub by hash" grep -q '"ev":"attach".*"host":"smoke","allowed":true' <<<"$trace"
  check "timeGetTime import patched" grep -q '"ev":"iat".*"ok":true' <<<"$trace"
  check "hooks installed without error" grep -q '"ev":"hooks_ready","error":null' <<<"$trace"
  [[ $gate == 1 ]] && check "gate released without timeout" grep -q '"ev":"gate","timed_out":false' <<<"$trace"

  local x hooked=0
  for x in 10 20 30 40 50; do
    check "original cdecl still called: $x -> $((x + 1))" grep -qx "cdecl $x -> $((x + 1))" <<<"$out"
    check "original stdcall still called: $x 3 -> $((x * 3))" grep -qx "stdcall $x 3 -> $((x * 3))" <<<"$out"
    grep -q "\"fn\":\"smoke_target_cdecl\",\"args\":\[$x\],\"result\":$((x + 1))}" <<<"$trace" && hooked=$((hooked + 1))
    grep -q "\"fn\":\"smoke_target_stdcall\",\"args\":\[$x,3\],\"result\":$((x * 3))}" <<<"$trace" && hooked=$((hooked + 1))
  done
  local calls
  calls=$(grep -c '"ev":"call"' <<<"$trace")
  check "hooks logged 10 of 10 calls with correct args and results ($hooked matched, $calls call lines)" \
    test "$hooked" -eq 10 -a "$calls" -eq 10

  local delta low=$((sleep_ms * scale * 9 / 10)) high=$((sleep_ms * scale * 3 / 2))
  delta=$(sed -n 's/^sleep_ms [0-9]* time_delta \([0-9]*\)$/\1/p' <<<"$out")
  check "scaled timeGetTime delta $delta within $low..$high (sleep $sleep_ms ms x $scale)" \
    test "${delta:-0}" -ge "$low" -a "${delta:-0}" -le "$high"
  check "trace logged the clock calls" test "$(grep -c '"ev":"time"' <<<"$trace")" -ge 3

  [[ ${#failures[@]} -eq 0 ]]
}

if run_pass 0; then
  echo "PASS (ungated: the hooks were in before the stub's first hooked call)"
  exit 0
fi
echo "pass gate=0 failed: ${failures[*]}"
if run_pass 1; then
  echo "PASS (gated only: the recorder must hold the host until its hooks are in)"
  exit 0
fi
echo "FAIL: ${failures[*]}"
exit 1
