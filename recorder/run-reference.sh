#!/usr/bin/env bash
# Runs the reference malie_fabula.exe once under the proxy version.dll and prints trace.jsonl's event counts.
# Usage: run-reference.sh [seconds]   (default 60; the run is killed by PID after that)
#
# Run it from a WSL shell that can launch Windows exes. The exe starts through WMI (Win32_Process Create), outside the
# WSL process tree: a WSL-launched exe never loads DLLs from its own folder, so the proxy would not load.
# Inputs: version.dll and tools (the host `tools` binary) next to this script, else the repo's build outputs.
# The game files never enter git: they are copied from the Steam install and ~/.cache/marie/game/r18.
set -euo pipefail

seconds=${1:-60}
here=$(cd "$(dirname "$0")" && pwd)
steam="/mnt/d/Steam/steamapps/common/Dies irae ~Amantes amentes~"
r18="$HOME/.cache/marie/game/r18"
dest=/mnt/d/MarieRef/fabula
dest_win='D:\MarieRef\fabula'
scale=${MARIE_RECORDER_CLOCK_SCALE:-4}

pick() { # pick <file> <fallback>: the copy next to this script, else the build output
  if [[ -f "$here/$1" ]]; then echo "$here/$1"; else echo "$2"; fi
}
dll=$(pick version.dll "$here/target/i686-pc-windows-gnu/release/version.dll")
tools=$(pick tools "$here/../target/debug/tools")
for input in "$dll" "$tools" "$steam/malie.ini" "$r18/malie_fabula.exe" "$r18/data4.dat"; do
  [[ -e "$input" ]] || { echo "FAIL: missing $input"; exit 1; }
done

echo "== copying the install to $dest"
mkdir -p "$dest"
cp -ru "$steam/." "$dest/"
cp -u "$r18/malie_fabula.exe" "$r18/data4.dat" "$dest/"
cp "$dll" "$dest/version.dll"
# malie_fabula.exe imports no steam_api.dll, so it needs no steam_appid.txt.

# The route-clear gate reads %APPDATA%\light\<TITLE>\save\global.dat, TITLE from the install's malie.ini [SYSTEM].
title=$(python3 -I - "$dest/malie.ini" <<'PY'
import sys
raw = open(sys.argv[1], 'rb').read()
text = raw.decode('utf-16') if raw[:2] in (b'\xff\xfe', b'\xfe\xff') else raw.decode('cp932')
section = None
for line in text.splitlines():
    line = line.strip()
    if line.startswith('['):
        section = line.strip('[]').upper()
    elif section == 'SYSTEM' and line.upper().startswith('TITLE='):
        print(line.split('=', 1)[1].strip())
        break
PY
)
[[ -n "$title" ]] || { echo "FAIL: no [SYSTEM] TITLE in $dest/malie.ini"; exit 1; }
appdata=$(wslpath "$(powershell.exe -NoProfile -Command '[Environment]::GetFolderPath("ApplicationData")' | tr -d '\r')")
save="$appdata/light/$title/save/global.dat"
if [[ -e "$save" ]]; then
  echo "== keeping the existing save $save"
  python3 -I - "$save" <<'PY' || echo "WARNING: the existing save has no g_ex = 1; malie_fabula.exe will exit at start"
import struct, sys
data = open(sys.argv[1], 'rb').read()
count, at = struct.unpack_from('<I', data)[0], 4
for _ in range(count):
    length = struct.unpack_from('<I', data, at)[0]; at += 4
    raw = data[at:at + (length & 0x7fffffff)]; at += length & 0x7fffffff
    name = raw.decode('utf-16le' if length & 0x80000000 else 'cp932').rstrip('\0')
    size = struct.unpack_from('<I', data, at)[0]; at += 4
    if name == 'g_ex' and size == 4 and struct.unpack_from('<I', data, at)[0] != 0:
        sys.exit(0)
    at += size
sys.exit(1)
PY
else
  echo "== creating $save with g_ex = 1"
  mkdir -p "$(dirname "$save")"
  "$tools" global-save "$save"
fi

printf '@echo off\r\ncd /d %s\r\nset MARIE_RECORDER_GATE=1\r\nset MARIE_RECORDER_CLOCK_SCALE=%s\r\nmalie_fabula.exe\r\n' \
  "$dest_win" "$scale" > "$dest/run-reference.cmd"
rm -f "$dest/trace.jsonl"

echo "== launching through WMI for $seconds s"
pid=$(powershell.exe -NoProfile -Command "(Invoke-CimMethod -ClassName Win32_Process -MethodName Create -Arguments @{CommandLine='cmd.exe /c \"$dest_win\\run-reference.cmd\"'; CurrentDirectory='$dest_win'}).ProcessId" | tr -d '\r')
[[ "$pid" =~ ^[0-9]+$ ]] || { echo "FAIL: WMI launch returned '$pid'"; exit 1; }
echo "cmd.exe PID $pid"
sleep "$seconds"
taskkill.exe /PID "$pid" /T /F || echo "(the process tree had already exited)"

trace="$dest/trace.jsonl"
[[ -f "$trace" ]] || { echo "FAIL: no $trace: the proxy did not load"; exit 1; }
echo "== trace.jsonl: $(wc -l < "$trace") lines, events per kind"
grep -o '"ev":"[a-z_]*"' "$trace" | sort | uniq -c | sort -rn
echo "== setup events"
grep -E '"ev":"(attach|iat|hooks_ready|gate|error)"' "$trace"
