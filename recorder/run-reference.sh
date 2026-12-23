#!/usr/bin/env bash
# Runs the reference malie_fabula.exe once under the proxy version.dll and prints trace.jsonl's event counts.
# Usage: run-reference.sh [seconds]   (default 60; the run is killed by PID after that)
# MARIE_RECORDER_HOOKS=0 runs without the inline hooks (no thread suspension); the import hooks stay.
# MARIE_RECORDER_DLL=<path> runs another proxy build, such as the minimal-export control (MARIE_PROXY_EXPORTS=minimal).
# MARIE_RECORDER_INPUT_PLAN=<path> copies that file into the game folder as input-plan.txt: the proxy posts its clicks and
# key presses, at times or on engine events (format in recorder/proxy/src/input.rs). Without it, any earlier input-plan.txt is removed.
# MARIE_RECORDER_ENGINE_LOG=0 leaves the debug log off and its lock alone. With HOOKS=0 and MARIE_RECORDER_CLOCK_SCALE=1
# as well, the proxy writes no engine memory: the exe starts as retail does, and only the import hooks log.
# MARIE_RECORDER_SAVES=<name> runs on a separate save tree, $dest/saves-<name>: the proxy answers the exe's AppData and
# Documents lookups with folders inside it, so the player's own save is neither read nor written. A new tree gets a
# global.dat with g_ex = 1; with MARIE_RECORDER_G_PRO=1 also g_pro = 1, which makes title.nut show the title instead of
# the first-boot prologue. The file goes into both the malie.ini title's save folder and the Acta est Fabula one. An existing tree is kept, so saves made in it carry over to the next run.
# MARIE_RECORDER_BOOT_SAVE=<file> copies a save slot file into $dest/boot/ and passes it as the exe's argument: the exe
# loads it before its main loop starts (0x53eb70 -> loadgame 0x638610), as the load screen would.
# MARIE_RECORDER_TEXT_TIMING=<names> installs only those text-timing hooks: a comma-separated subset of range, fade and
# frame (unset: all three; empty: none). The trace's text_timing event names the pick.
# MARIE_RECORDER_LABEL=<label> plays that script label where title.nut first plays `maliescenario` (after the logo, or
# New Game), through the exe's own playLabel entry (recorder/proxy/src/label.rs).
# MARIE_RECORDER_DRAWLIST=1 (Wine runs) logs the draw list: every Direct3D draw call, every sprite quad and a
# per-Present summary (research/drawlist.md).
# Each run's trace is copied to $MARIE_EVIDENCE (default: this script's directory) as run-<n>-trace.jsonl, and the
# proxy's glyph dumps (game folder glyphs/) as glyphs-<n>/.
#
# MARIE_RECORDER_WINE=1 runs under Wine instead, on an Xvfb screen that never shows: the prefix is
# $MARIE_RECORDER_WINE_ROOT/prefix (made on first use), the game folder $MARIE_RECORDER_WINE_ROOT/fabula (symlinks into
# the Steam install and r18, real files for what the run writes), and WINEDLLOVERRIDES loads the proxy. The root
# defaults to ~/.cache/marie/wine; two runs at once need two roots, since each holds its run's wineserver and trace. Wine draws and times
# frames its own way: research/pc-reference-hooks.md says which Wine traces match the Windows ones.
#
# Run it from a WSL shell that can launch Windows exes. The exe starts through WMI (Win32_Process Create), outside the
# WSL process tree: a WSL-launched exe never loads DLLs from its own folder, so the proxy would not load.
# Inputs: version.dll and tools (the host `tools` binary) next to this script, else the repo's build outputs.
# The game files never enter git: they are copied from the Steam install and ~/.cache/marie/game/r18.
set -euo pipefail

seconds=${1:-60}
here=$(cd "$(dirname "$0")" && pwd)
evidence=${MARIE_EVIDENCE:-$here}
# A non-login WSL shell may lack the Windows PATH entries; powershell.exe, cmd.exe and taskkill.exe live here.
export PATH="$PATH:/mnt/c/Windows/System32:/mnt/c/Windows/System32/WindowsPowerShell/v1.0"
steam="/mnt/d/Steam/steamapps/common/Dies irae ~Amantes amentes~"
r18="$HOME/.cache/marie/game/r18"
wine=${MARIE_RECORDER_WINE:-0}
if [[ "$wine" == 1 ]]; then
  # Ubuntu's wineserver frees the string secure_getenv("TMPDIR") returns, so with TMPDIR set it aborts at start
  # ("free(): invalid pointer"); unset, it falls back to /tmp.
  unset TMPDIR
  wine_root=${MARIE_RECORDER_WINE_ROOT:-$HOME/.cache/marie/wine}
  export WINEPREFIX="$wine_root/prefix" WINEDEBUG=${WINEDEBUG:--all}
  # Ubuntu installs no wineserver on PATH.
  wineserver=/usr/lib/x86_64-linux-gnu/wine/wineserver
  dest="$wine_root/fabula"
  dest_win="Z:${dest//\//\\}"
else
  dest=/mnt/d/MarieRef/fabula
  dest_win='D:\MarieRef\fabula'
fi
scale=${MARIE_RECORDER_CLOCK_SCALE:-4}
hooks=${MARIE_RECORDER_HOOKS:-1}
engine_log=${MARIE_RECORDER_ENGINE_LOG:-1}

pick() { # pick <file> <fallback>: the copy next to this script, else the build output
  if [[ -f "$here/$1" ]]; then echo "$here/$1"; else echo "$2"; fi
}
dll=${MARIE_RECORDER_DLL:-$(pick version.dll "$here/target/i686-pc-windows-gnu/release/version.dll")}
tools=$(pick tools "$here/../target/debug/tools")
[[ "$wine" != 1 || -x "$wineserver" ]] || { echo "FAIL: missing $wineserver"; exit 1; }
for input in "$dll" "$tools" "$steam/malie.ini" "$r18/malie_fabula.exe" "$r18/data4.dat"; do
  [[ -e "$input" ]] || { echo "FAIL: missing $input"; exit 1; }
done

echo "== copying the install to $dest"
mkdir -p "$dest"
if [[ "$wine" == 1 ]]; then
  # Symlinks: the run only reads the 4.5 GB of game files, and writes its own files next to them.
  cp -rsfu "$steam/." "$dest/"
  ln -sf "$r18/malie_fabula.exe" "$r18/data4.dat" "$dest/"
else
  cp -ru "$steam/." "$dest/"
  cp -u "$r18/malie_fabula.exe" "$r18/data4.dat" "$dest/"
fi
cp "$dll" "$dest/version.dll"
if [[ -n "${MARIE_RECORDER_INPUT_PLAN:-}" ]]; then
  cp "$MARIE_RECORDER_INPUT_PLAN" "$dest/input-plan.txt"
else
  rm -f "$dest/input-plan.txt"
fi
# malie_fabula.exe imports no steam_api.dll, so it needs no steam_appid.txt.

# The route-clear gate (research/pc-data.md) builds %APPDATA%\<BRAND>\<TITLE>\save\global.dat. It reads BRAND and
# TITLE from malie.ini [SYSTEM] with GetPrivateProfileStringW, which decodes the CP932 file through the system ANSI
# code page; so the save folder's name depends on that code page. Windows itself resolves the path here.
if [[ "$wine" == 1 ]]; then
  [[ -f "$WINEPREFIX/system.reg" ]] || { echo "== creating the Wine prefix $WINEPREFIX"; xvfb-run -a wineboot -i > /dev/null 2>&1; }
  # The exe faults when it finds no sound device, and a run must never play on the owner's speakers: Wine gets only
  # ALSA, whose default device discards what it is sent. ALSA's own `type null` takes samples about 3.7 times faster
  # than real time, so voices ended early; alsa-clock discards them at the stream's rate. dlopen expands $PLATFORM to
  # the loading process's architecture (i686 for the 32-bit winealsa, x86_64 for a 64-bit one), so both are built.
  clock_src="$here/alsa-clock/pcm_clock.c" clock_dir="$wine_root/alsa-clock"
  mkdir -p "$clock_dir"
  libasound64=/usr/lib/x86_64-linux-gnu/libasound.so.2
  gcc -m32 -O2 -Wall -Wextra -Werror -DPIC -shared -fPIC "$clock_src" -o "$clock_dir/i686.so" -lasound &&
    gcc -O2 -Wall -Wextra -Werror -DPIC -shared -fPIC "$clock_src" -o "$clock_dir/x86_64.so" "$libasound64" &&
    gcc -O2 -Wall -Wextra -Werror "$here/alsa-clock/check.c" -o "$clock_dir/check" "$libasound64" || { echo "FAIL: alsa-clock build"; exit 1; }
  wine reg add 'HKCU\Software\Wine\Drivers' /v Audio /d alsa /f > /dev/null
  printf '</usr/share/alsa/alsa.conf>\npcm_type.marie_clock { lib "%s/$PLATFORM.so" }\npcm.!default { type marie_clock }\nctl.!default { type hw card 0 }\n' \
    "$clock_dir" > "$dest/asound.conf"
  export ALSA_CONFIG_PATH="$dest/asound.conf"
  unset PULSE_SERVER
  "$clock_dir/check" || exit 1
  acp=$(wine reg query 'HKLM\System\CurrentControlSet\Control\Nls\CodePage' /v ACP | tr -d '\r' | awk '$1 == "ACP" { print $3 }')
  mapfile -t fields < <(python3 -I - "$dest/malie.ini" "cp$acp" <<'PY'
import codecs, configparser, sys
# Windows' MultiByteToWideChar maps the code page's five unassigned bytes (0x81, 0x8d, 0x8f, 0x90, 0x9d in 1252) to the
# code points of the same value.
codecs.register_error('same', lambda e: (''.join(map(chr, e.object[e.start:e.end])), e.end))
ini = configparser.ConfigParser(interpolation=None, strict=False)
ini.read_string(open(sys.argv[1], 'rb').read().decode(sys.argv[2], 'same'))
section = next((name for name in ini.sections() if name.upper() == 'SYSTEM'), None)
print('wine')
print(ini.get(section, 'BRAND', fallback='') if section else '')
print(ini.get(section, 'TITLE', fallback='') if section else '')
PY
)
  appdata_win=${fields[0]:-} brand=${fields[1]:-} title=${fields[2]:-}
else
cat > "$dest/save-path.ps1" <<'PS'
$ini = [System.IO.File]::ReadAllBytes((Join-Path $PSScriptRoot 'malie.ini'))
$text = [System.Text.Encoding]::Default.GetString($ini)
$section = ''; $values = @{}
foreach ($line in $text -split "`r?`n") {
  $line = $line.Trim()
  if ($line.StartsWith('[')) { $section = $line.Trim('[', ']').ToUpperInvariant(); continue }
  $pair = $line.Split('=', 2)
  if ($section -eq 'SYSTEM' -and $pair.Count -eq 2) { $values[$pair[0].Trim().ToUpperInvariant()] = $pair[1].Trim() }
}
$appdata = [Environment]::GetFolderPath('ApplicationData')
$fields = @($appdata, [System.Text.Encoding]::Default.CodePage, $values['BRAND'], $values['TITLE'])
[Convert]::ToBase64String([System.Text.Encoding]::Unicode.GetBytes($fields -join "`n"))
PS
resolved=$(powershell.exe -NoProfile -ExecutionPolicy Bypass -File "$dest_win\save-path.ps1" | tr -d '\r')
mapfile -t fields < <(printf '%s' "$resolved" | base64 -d | iconv -f UTF-16LE -t UTF-8)
appdata_win=${fields[0]:-} acp=${fields[1]:-} brand=${fields[2]:-} title=${fields[3]:-}
fi
[[ -n "$appdata_win" ]] || { echo "FAIL: the %APPDATA% lookup came back empty"; exit 1; }
[[ -n "$brand" && -n "$title" ]] || { echo "FAIL: malie.ini [SYSTEM] lacks BRAND or TITLE"; exit 1; }
echo "== ANSI code page $acp; BRAND and TITLE decoded through it"
[[ "$acp" == 932 ]] || echo "NOTE: code page $acp is not 932, so the save folder's name is not the full-width-tilde one"
saves=${MARIE_RECORDER_SAVES:-}
# A run on the player's own save tree writes read flags and gallery unlocks into it (it happened once, in a skip-mode run).
[[ -n "$saves" ]] || { echo "FAIL: set MARIE_RECORDER_SAVES=<name>: reference runs never use the player's own save"; exit 1; }
g_pro=${MARIE_RECORDER_G_PRO:-0}
save_root_line=
if [[ -n "$saves" ]]; then
  [[ "$saves" =~ ^[a-z0-9-]+$ ]] || { echo "FAIL: MARIE_RECORDER_SAVES must be lowercase letters, digits and dashes"; exit 1; }
  appdata="$dest/saves-$saves/appdata"
  mkdir -p "$appdata" "$dest/saves-$saves/documents"
  save_root_line="set MARIE_RECORDER_SAVE_ROOT=$dest_win\\saves-$saves"$'\r\n'
  echo "== separate save tree $dest/saves-$saves (the player's own save is not used)"
else
  [[ "$g_pro" == 0 ]] || { echo "FAIL: MARIE_RECORDER_G_PRO needs MARIE_RECORDER_SAVES: g_pro never goes into the player's own save"; exit 1; }
  appdata=$(wslpath "$appdata_win")
fi
save="$appdata/$brand/$title/save/global.dat"
if [[ -e "$save" ]]; then
  echo "== keeping the existing save $save; its flags:"
  python3 -I - "$save" <<'PY' || echo "WARNING: the existing save has no g_ex = 1; malie_fabula.exe will exit at start"
import struct, sys
data = open(sys.argv[1], 'rb').read()
count, at = struct.unpack_from('<I', data)[0], 4
flags = {}
for _ in range(count):
    length = struct.unpack_from('<I', data, at)[0]; at += 4
    raw = data[at:at + (length & 0x7fffffff)]; at += length & 0x7fffffff
    name = raw.decode('utf-16le' if length & 0x80000000 else 'cp932').rstrip('\0')
    size = struct.unpack_from('<I', data, at)[0]; at += 4
    if name in ('g_ex', 'g_pro') and size == 4:
        flags[name] = struct.unpack_from('<I', data, at)[0]
    at += size
print(f"  records {count}, g_ex {flags.get('g_ex')}, g_pro {flags.get('g_pro')}")
sys.exit(0 if flags.get('g_ex') else 1)
PY
else
  flags=()
  [[ "$g_pro" == 1 ]] && flags=(--g-pro)
  echo "== creating $save with g_ex = 1${flags:+ and g_pro = 1}"
  mkdir -p "$(dirname "$save")"
  "$tools" global-save "${flags[@]}" "$save"
fi
# malie_fabula.exe first loads the global.dat under its own built-in title (a UTF-16 literal in the exe), and only
# then the malie.ini one; without this copy the run plays the first-boot prologue even with g_pro set.
fabula_save="$appdata/$brand/Dies irae ~Acta est Fabula~/save/global.dat"
if [[ ! -e "$fabula_save" ]]; then
  echo "== copying the flags to $fabula_save"
  mkdir -p "$(dirname "$fabula_save")"
  cp "$save" "$fabula_save"
fi

boot_arg=
rm -rf "$dest/boot"
if [[ -n "${MARIE_RECORDER_BOOT_SAVE:-}" ]]; then
  boot_name=$(basename "$MARIE_RECORDER_BOOT_SAVE")
  # 0x53eac0 skips -mce and any argument whose extension is cfg; it copies the rest into a MAX_PATH buffer unchecked.
  [[ "${boot_name##*.}" != cfg && "$boot_name" =~ ^[A-Za-z0-9._-]+$ ]] || { echo "FAIL: boot save name '$boot_name' must be plain ASCII and not end in .cfg"; exit 1; }
  [[ -f "$MARIE_RECORDER_BOOT_SAVE" ]] || { echo "FAIL: missing $MARIE_RECORDER_BOOT_SAVE"; exit 1; }
  mkdir -p "$dest/boot"
  cp "$MARIE_RECORDER_BOOT_SAVE" "$dest/boot/$boot_name"
  boot_arg=" \"$dest_win\\boot\\$boot_name\""
  echo "== booting from save $boot_name ($(sha256sum < "$MARIE_RECORDER_BOOT_SAVE" | cut -c1-16))"
fi

timing_line=
if [[ -n "${MARIE_RECORDER_TEXT_TIMING+set}" ]]; then
  [[ "$MARIE_RECORDER_TEXT_TIMING" =~ ^[a-z,]*$ ]] || { echo "FAIL: MARIE_RECORDER_TEXT_TIMING is a comma-separated subset of range, fade and frame"; exit 1; }
  # cmd's `set NAME=` with nothing after it deletes the variable, so an empty pick is passed as a lone comma.
  timing_line="set MARIE_RECORDER_TEXT_TIMING=${MARIE_RECORDER_TEXT_TIMING:-,}"$'\r\n'
  echo "== text-timing hooks: ${MARIE_RECORDER_TEXT_TIMING:-none}"
fi

label_line=
if [[ -n "${MARIE_RECORDER_LABEL:-}" ]]; then
  [[ "$MARIE_RECORDER_LABEL" =~ ^[A-Za-z0-9_]+$ ]] || { echo "FAIL: MARIE_RECORDER_LABEL is a plain script label"; exit 1; }
  label_line="set MARIE_RECORDER_LABEL=$MARIE_RECORDER_LABEL"$'\r\n'
  echo "== starting the story at label $MARIE_RECORDER_LABEL"
fi

printf '@echo off\r\ncd /d %s\r\nset MARIE_RECORDER_GATE=1\r\nset MARIE_RECORDER_CLOCK_SCALE=%s\r\nset MARIE_RECORDER_HOOKS=%s\r\nset MARIE_RECORDER_ENGINE_LOG=%s\r\n%s%s%smalie_fabula.exe%s\r\n' \
  "$dest_win" "$scale" "$hooks" "$engine_log" "$save_root_line" "$timing_line" "$label_line" "$boot_arg" > "$dest/run-reference.cmd"
rm -f "$dest/trace.jsonl"
rm -rf "$dest/glyphs"

if [[ "$wine" == 1 ]]; then
  # The exe's single-instance lock (named semaphore LIGHT_TAP) lives in this prefix's wineserver, so ending the
  # server also ends any earlier run's copy.
  # A wineserver left by the code-page query above has a desktop without a display, so the game's windows would fail.
  "$wineserver" -k 2> /dev/null || true
  "$wineserver" -w
  echo "== launching under Wine on an Xvfb screen for $seconds s"
  run_env=(MARIE_RECORDER_GATE=1 MARIE_RECORDER_CLOCK_SCALE="$scale" MARIE_RECORDER_HOOKS="$hooks" MARIE_RECORDER_ENGINE_LOG="$engine_log")
  [[ "${MARIE_RECORDER_DRAWLIST:-0}" == 1 ]] && run_env+=(MARIE_RECORDER_DRAWLIST=1)
  [[ -n "$saves" ]] && run_env+=(MARIE_RECORDER_SAVE_ROOT="$dest_win\\saves-$saves")
  [[ -n "${MARIE_RECORDER_TEXT_TIMING+set}" ]] && run_env+=(MARIE_RECORDER_TEXT_TIMING="${MARIE_RECORDER_TEXT_TIMING:-,}")
  [[ -n "${MARIE_RECORDER_LABEL:-}" ]] && run_env+=(MARIE_RECORDER_LABEL="$MARIE_RECORDER_LABEL")
  boot=()
  [[ -n "${boot_name:-}" ]] && boot=("$dest_win\\boot\\$boot_name")
  (cd "$dest" && env "${run_env[@]}" WINEDLLOVERRIDES=version=n,b timeout "$seconds" \
    xvfb-run -a -s '-screen 0 1920x1080x24' wine malie_fabula.exe "${boot[@]}" > "$dest/wine.log" 2>&1) || true
  "$wineserver" -k 2> /dev/null || true
  "$wineserver" -w
  echo "== wine.log: last 5 lines"
  tail -n 5 "$dest/wine.log"
else
# The exe's single-instance lock (named semaphore LIGHT_TAP) makes a second copy exit silently at start.
running=$(tasklist.exe /FO CSV /NH | tr -d '\r' | grep -iE '^"malie[^"]*\.exe"' || true)
if [[ -n "$running" ]]; then
  echo "FAIL: a Malie exe is already running and holds the single-instance lock; close it first:"
  echo "$running"
  exit 1
fi

echo "== launching through WMI for $seconds s"
pid=$(powershell.exe -NoProfile -Command "(Invoke-CimMethod -ClassName Win32_Process -MethodName Create -Arguments @{CommandLine='cmd.exe /c \"$dest_win\\run-reference.cmd\"'; CurrentDirectory='$dest_win'}).ProcessId" | tr -d '\r')
[[ "$pid" =~ ^[0-9]+$ ]] || { echo "FAIL: WMI launch returned '$pid'"; exit 1; }
echo "cmd.exe PID $pid"
sleep "$seconds"
taskkill.exe /PID "$pid" /T /F || echo "(the process tree had already exited)"
fi

trace="$dest/trace.jsonl"
[[ -f "$trace" ]] || { echo "FAIL: no $trace: the proxy did not load"; exit 1; }
if plan_error=$(grep -m1 '"ev":"input_plan".*"error":' "$trace"); then
  echo "FAIL: the input plan was refused and the run ended: $plan_error"
  exit 1
fi
mkdir -p "$evidence"
n=1
while [[ -e "$evidence/run-$n-trace.jsonl" ]]; do n=$((n + 1)); done
cp "$trace" "$evidence/run-$n-trace.jsonl"
echo "== trace.jsonl: $(wc -l < "$trace") lines, copied to $evidence/run-$n-trace.jsonl; events per kind"
grep -o '"ev":"[a-z_]*"' "$trace" | sort | uniq -c | sort -rn
echo "== setup, gate, thread, critical-section, exit and fault events (failed imports only)"
grep -E '"ev":"(attach|engine_log|fault_handler|semaphore|hooks_commit|hooks_ready|hooks_skipped|gate|thread|cs_enter_bad|exit|fault|error)"' "$trace" || true
grep '"ev":"iat"' "$trace" | grep '"ok":false' || true
echo "== input plan and each injected input"
grep -E '"ev":"(input_plan|input|input_state)"' "$trace" || true
echo "== input triggers: events matched per plan line (fired, then past max), and the first five firings"
grep '"ev":"input_trigger"' "$trace" | grep -oE '"line":[0-9]+|"fires":(true|false)' | paste -d' ' - - | sort | uniq -c || true
grep '"ev":"input_trigger"' "$trace" | head -5 || true
grep '"ev":"iat"' "$trace" | grep 'USER32' || true
echo "== save folders, the boot save's load line, cancel state, and the watched flags when they change"
grep '"ev":"save_folder"' "$trace" || true
grep '"ev":"iat"' "$trace" | grep 'SHELL32' || true
grep -E '"text":"(loadgame : |enable cancel|disable cancel)' "$trace" | sed -E 's/("text":"loadgame : )[^"]*/\1<path>/' || true
grep '"ev":"watch"' "$trace" | awk -F'"ev":"watch",' '$2 != last { print; last = $2 }' || true
echo "== tags: count per source and kind (tag text stays out of this output)"
grep '"ev":"tag"' "$trace" | grep -oE '"source":"[a-z]*","text":"<[A-Za-z:_]*' | sed 's/"text":"</kind /' | sort | uniq -c || true
echo "== script calls and natives: count per name"
grep -E '"ev":"(script_call|native)"' "$trace" | grep -oE '"ev":"[a-z_]*".*"name":"[^"]*"' | sed -E 's/"ev":"([a-z_]*)".*"name":"([^"]*)"/\1 \2/' | sort | uniq -c | sort -rn || true
echo "== choices: each choice shown (message 117) and each System_GetResult return, in order"
grep -E '"ev":"native(_ret)?"' "$trace" | awk '
  /"name":"FrameLayer_SendMessage","args":\[[0-9]+,117,/ { match($0, /"t_us":[0-9]+/); print "choice shown at " substr($0, RSTART + 7, RLENGTH - 7) " us"; shown++ }
  /"ev":"native",/ { getresult = ($0 ~ /"name":"System_GetResult"/) }
  /"ev":"native_ret"/ && getresult { match($0, /"value":[0-9]+/); print "  System_GetResult returned " substr($0, RSTART + 8, RLENGTH - 8) }
  END { print "choices shown: " shown + 0 }' || true
echo "== engine log: first lines and repeat counts"
echo "log lines: $(grep -c '"ev":"log"' "$trace" || true); log_repeat events: $(grep -c '"ev":"log_repeat"' "$trace" || true)"
echo "== archive I/O: the mount summary, then each archive's last io_file summary"
grep '"ev":"io_mount"' "$trace" || true
grep '"ev":"io_file"' "$trace" | awk -F'"path":' '{ split($2, rest, ","); last[rest[1]] = $0 } END { for (path in last) print last[path] }' || true
echo "== glyph capture: faces, then glyphs per face, size, load flags and render mode (no code points printed)"
grep -E '"ev":"(glyph_capture|glyph_face)"' "$trace" || true
grep '"ev":"glyph"' "$trace" | grep -oE '"family":"[^"]*","style":"[^"]*".*"y_ppem":[0-9]+,"load_flags":-?[0-9]+,"render_mode":[0-9]+' \
  | sed -E 's/"code_point":[0-9]+,"index":[0-9]+,//' | sort | uniq -c || true
if [[ -d "$dest/glyphs" ]]; then
  rm -rf "$evidence/glyphs-$n"
  cp -r "$dest/glyphs" "$evidence/glyphs-$n"
  echo "glyph files: $(find "$dest/glyphs" -name '*.pgm' | wc -l), copied to $evidence/glyphs-$n (font data: keep out of git)"
fi
echo "== failed opens, then the last 5 opens"
grep '"ev":"open"' "$trace" | grep '"ok":false' || echo "(none)"
grep '"ev":"open"' "$trace" | tail -n 5 || true
echo "== display: windows, display-mode changes, Direct3D calls, devices and probes"
grep -E '"ev":"(desktop|window|display_settings|d3d_create|d3d_call|d3d_device|driver_load|probe_windows|probe_create|d3d_probe)"' "$trace" || true
echo "== VERSION.dll: what resolves to the proxy, and every module importing from it"
grep -E '"ev":"(version_dll|version_imports|dll_watch)"' "$trace" || true
echo "== modules per snapshot, then DLL loads and unloads during CreateDevice"
grep '"ev":"module"' "$trace" | grep -o '"when":"[a-z_]*"' | sort | uniq -c || true
grep '"ev":"module"' "$trace" | grep '"when":"first_create_device"' | grep -o '"path":"[^"]*"' || true
grep '"ev":"dll_load"' "$trace" || true
