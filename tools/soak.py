"""Plays the whole game in Vita3K, a run after another, and keeps the runs that go wrong. `tools/soak.sh` starts it.

    soak.sh [--jobs N] [--seconds S] [--labels FILE]   the long run, or the rest of it; `touch stop` ends it
    soak.sh again NAME                                 plays a kept fault's run again, as again-NAME
    soak.sh status                                     labels covered, runs and faults so far

All it reads and writes is in the soak folder: marie.vpk, labels.txt (the story labels in script order), sys/<mode>/
(a system file each), progress.txt (a line a run, which a restart goes on from) and faults/NAME/ (a fault's outputs,
inputs, seed and last save). A run is in runs/NAME/ while it plays; a clean one's folder is deleted. The modes (skip
held, auto, clicks) take turns, and each covers every label once: a run goes on through the labels that follow its first.
SOAK_KEEP=1 keeps clean runs too. Labels, ids and counts only.
"""

import collections
import csv
import gzip
import json
import os
import random
import re
import shutil
import signal
import struct
import subprocess
import sys
import threading
import time
import zlib
from pathlib import Path

SOAK = Path(os.environ.get("SOAK", Path.home() / ".cache/marie/evidence/soak"))
GAME = Path(os.environ.get("SOAK_GAME", Path.home() / ".cache/marie/evidence/full-install/data/marie/dies-irae"))
SEED = Path.home() / ".cache/marie/vita3k-seed/pref"
VITA3K = Path.home() / ".cache/vita-shared/vita3k/build/bin/Release/Vita3K"
TITLE_ID = "MARIE0001"
PROGRESS = SOAK / "progress.txt"
FPS = 30
MODES = ("skip", "auto", "click")
# A skip passes many labels in a run, auto and clicks a few: skip covers the story, the others a sample of it.
TURNS = ("skip", "skip", "auto", "skip", "skip", "click")
BOOT_S = 120  # The longest a boot may take before its first memory row.
HANG_S = 30
STILL_S = 150  # The longest films last under this.
MOST_BYTES = 2_700_000_000
LEAST_FREE = 3_000_000_000
MOST_HEAP = 70 << 20  # Of the 80 MiB block newlib's heap has (`_newlib_heap_size_user`).
LOCK = threading.Lock()
# The menu bar's buttons at 960x544.
MENU = {"load": (212, 36), "qsave": (281, 36), "qload": (358, 36), "backlog": (634, 36), "config": (727, 36)}
COSTS = ("vm_us", "apply_us", "ahead_us", "draw_us", "stage_us", "dialogs_us", "load_us", "text_us", "typeset_us", "submit_us")


def stamp(folder):
    """The install check's stamp: a run needs no check of 8,000 files, and a planted missing pack gets past it."""
    fnv = 0xCBF29CE484222325
    for byte in (folder / "manifest.sha256").read_bytes():
        fnv = ((fnv ^ byte) * 0x100000001B3) & 0xFFFFFFFFFFFFFFFF
    return f"{fnv:016x} {(folder / 'game.dat').stat().st_size}\n"


def menu_visit(rng, at, first):
    """One visit to a menu screen or a quick save or load, from frame `at`: its lines, and the frame it is over."""
    def button(name, then=()):
        x, y = MENU[name]
        return [(at, "menu"), (at + 20, f"tap {x} {y}"), *[(at + 20 + after, what) for after, what in then]]
    # The first is a quick save, so that every quick load has one.
    kind = "qsave" if first else rng.choice(["menu", "backlog", "qsave", "qload", "config", "hide", "load"])
    if kind == "menu":
        return [(at, "menu"), (at + 40, "cancel")], at + 70
    if kind == "hide":
        return [(at, "hide"), (at + 40, "confirm")], at + 60
    if kind == "backlog":
        steps = [(40 + 8 * n, rng.choice(["pageprev", "back", "back", "pagenext"])) for n in range(12)]
        return button("backlog", [*steps, (170, "cancel")]), at + 230
    if kind == "config":
        steps = [(50 + 12 * n, rng.choice(["forward", "back", "pagenext", "pageprev"])) for n in range(8)]
        return button("config", [*steps, (170, "cancel")]), at + 240
    if kind == "load":
        return button("load", [(60, "pagenext"), (90, "pageprev"), (130, "cancel")]), at + 200
    if kind == "qsave":
        return button("qsave"), at + 90
    # The question's Yes; before a quick save the button is grey and the confirm turns a page.
    return button("qload", [(40, "confirm")]), at + 200


def inputs(mode, seed, frames):
    """The run's `inputs.txt`. Each choice is answered within 10 s (auto: 30 s), its option by the seed."""
    rng = random.Random(seed)
    lines = [(90, "skip"), (240, "skip"), (400, "skip")]
    at = 450
    if mode == "skip":
        lines.append((at, "r down"))
    if mode == "auto":
        lines.append((at, "auto"))
    due = at + rng.randrange(300, 900)
    choice = at + 300
    arm = at + 900
    first = True
    while at < frames:
        if at >= due:
            if mode == "skip":
                lines.append((at, "r up"))
            if mode == "auto":
                lines += [(at, "cancel"), (at + 10, "confirm")]
            # The menu opens at a page's wait alone: the page shows whole first.
            visit, at = menu_visit(rng, at + 100, first)
            lines += visit
            first = False
            if mode == "skip":
                lines.append((at, "r down"))
            arm = at if mode == "auto" else arm
            due = at + (rng.randrange(200, 700) if mode == "click" else rng.randrange(900, 2700))
        elif mode == "auto" and at >= arm:
            # The cancel turns auto off, or hides the window when auto was off, which the confirm brings back.
            lines += [(at, "cancel"), (at + 10, "confirm"), (at + 20, "auto")]
            at += 30
            arm = at + 1800
        elif at >= choice:
            lines += [(at + 4 * n, "forward") for n in range(rng.randrange(1, 4))] + [(at + 16, "confirm")]
            if mode == "click":
                lines.append((at + 20, "skip"))
            if mode == "skip":
                # A press outside a choice stops the skip: R again.
                lines += [(at + 20, "r up"), (at + 30, "r down")]
            choice = at + (900 if mode == "auto" else 300)
            at += 36
        elif mode == "click":
            lines.append((at, "confirm"))
            at += 6
        else:
            at += 6
    lines.sort(key=lambda line: line[0])
    return "".join(f"{at} {what}\n" for at, what in lines)


def own_bytes(folder):
    """The bytes under `folder` that are its own: the game's files are links."""
    total = 0
    for base, _, names in os.walk(folder):
        for name in names:
            try:
                stat = os.lstat(os.path.join(base, name))
            except FileNotFoundError:
                continue
            total += stat.st_blocks * 512 if stat.st_nlink == 1 else 0
    return total


def switches(seed):
    """The player's two switches for a run, each pair in turn: the 4:3 mode, and the 18+ scenes off."""
    return bool(seed & 1), bool(seed & 2)


def system_file(mode, seed):
    """The mode's system file with the run's switches in it (`crates/saves/src/system.rs`)."""
    standard, all_ages = switches(seed)
    name = lambda text: struct.pack("<H", len(text)) + text.encode()
    added = {"globals": [name("g_all_ages") + struct.pack("<II", 4, 1)] if all_ages else [],
             "config": [name("AspectRatio") + name("4:3")] if standard else []}
    data = (SOAK / f"sys/{mode}/system.msy").read_bytes()
    at, body = 12, b""
    while at < len(data):
        size, = struct.unpack_from("<H", data, at)
        section = data[at + 2:at + 2 + size].decode()
        length, count = struct.unpack_from("<II", data, at + 2 + size)
        held = data[at + 10 + size:at + 6 + size + length]
        more = added.get(section, [])
        held += b"".join(more)
        body += name(section) + struct.pack("<II", len(held) + 4, count + len(more)) + held
        at += 6 + size + length
    return data[:8] + struct.pack("<I", zlib.crc32(body)) + body


def prepare(root, label, mode, seed, seconds, plant):
    """Vita3K's folder for a run, the game linked in; returns the bench folder."""
    pref = root / "pref"
    bench = pref / "ux0/data/marie-bench"
    saves = pref / "ux0/data/marie/dies-irae/saves"
    for folder in (pref / f"ux0/app/{TITLE_ID}", bench.parent, saves, root / "config/Vita3K", root / "cache/Vita3K", root / "data"):
        folder.mkdir(parents=True)
    for part in ("os0", "vs0", "sa0"):
        subprocess.run(["cp", "-a", SEED / part, pref], check=True)
    subprocess.run(["unzip", "-q", SOAK / "marie.vpk", "-d", pref / f"ux0/app/{TITLE_ID}"], check=True)
    subprocess.run(["cp", "-al", GAME, bench], check=True)
    for old in ("install-checked.txt", "log.txt", "saves"):
        stray = bench / old
        shutil.rmtree(stray) if stray.is_dir() else stray.unlink(missing_ok=True)
    (bench / "install-checked.txt").write_text(stamp(bench))
    (bench / "out").mkdir()
    for name, text in {
        "bench": "", "play.txt": "", "exact.txt": "on\n", "label.txt": f"{label}\n",
        "frames.txt": f"{seconds * FPS}\n", "inputs.txt": inputs(mode, seed, seconds * FPS),
    }.items():
        (bench / name).write_text(text)
    for missing in plant:
        (bench / missing).unlink()  # The run's link alone.
    (saves / "system.msy").write_bytes(system_file(mode, seed))
    (root / "run.json").write_text(json.dumps({"label": label, "mode": mode, "seed": seed, "seconds": seconds, "plant": plant}))
    (root / "config/Vita3K/config.yml").write_text(
        f"pref-path: {pref}/\nbackend-renderer: OpenGL\nasync-pipeline-compilation: false\ndisable-surface-sync: false\n"
        "initial-setup: true\nshow-welcome: false\ncheck-for-updates: false\nshow-compile-shaders: false\n"
        "show-live-area-screen: false\naudio-volume: 0\nlog-level: 2\n")
    (root / "cache/Vita3K/vita3k.log").symlink_to("/dev/null")
    return bench


class Trace:
    """What the run's trace adds as it grows: the labels entered, the messages shown, whether it is back at the title."""

    def __init__(self, path):
        self.path, self.at = path, 0
        self.labels, self.messages, self.last, self.moved, self.title = [], 0, None, time.monotonic(), False

    def read(self):
        try:
            with open(self.path, "rb") as file:
                file.seek(self.at)
                new = file.read()
        except FileNotFoundError:
            return
        whole = new[:new.rfind(b"\n") + 1]
        self.at += len(whole)
        for line in whole.splitlines():
            if self.title:
                return  # What the next inputs start from the title is not the run's.
            if b'"k":"label"' in line:
                name = json.loads(line)["name"]
                # `main@title` before the story is the first boot's.
                self.title |= name == "main@title" and self.messages > 0
                self.labels.append(name)
            elif b'"k":"msg"' in line:
                event = json.loads(line)
                index = event.get("index", event.get("id", event["seq"]))
                self.messages += 1
                if index != self.last:
                    self.last, self.moved = index, time.monotonic()


def play(root, bench, display):
    """Plays a prepared run to its end; returns how it ended and its trace."""
    env = {key: value for key, value in os.environ.items() if key not in ("PULSE_SERVER", "WAYLAND_DISPLAY")}
    env.update(DISPLAY=f":{display}", SDL_AUDIO_DRIVER="dummy", GALLIUM_DRIVER="d3d12", XDG_CONFIG_HOME=f"{root}/config",
               XDG_CACHE_HOME=f"{root}/cache", XDG_DATA_HOME=f"{root}/data")
    log = root / "vita3k.log"
    trace = Trace(bench / "out/trace.jsonl")
    limit = json.loads((root / "run.json").read_text())["seconds"] + BOOT_S
    xvfb = subprocess.Popen(["Xvfb", f":{display}", "-noreset", "-screen", "0", "1280x800x24", "-nolisten", "tcp"],
                            stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
    emulator = None
    try:
        time.sleep(1)
        with open(log, "wb") as out:
            emulator = subprocess.Popen(["nice", "-n", "10", VITA3K, "--frontend", "sdl", "-r", TITLE_ID], env=env, stdout=out,
                                        stderr=subprocess.STDOUT, start_new_session=True)
        start = grown = time.monotonic()
        rows, asked, end = 0, None, None
        while end is None:
            time.sleep(1)
            now = time.monotonic()
            trace.read()
            memory = bench / "out/memory.csv"
            # A busy machine can take 30 s over the 100 frames between two memory rows: the trace grows between them.
            size = sum(each.stat().st_size for each in (memory, bench / "out/trace.jsonl") if each.exists())
            if size != rows:
                rows, grown = size, now
            if (bench / "out/done.txt").exists():
                panicked = (bench / "out/panic.txt").exists()
                end = "panic" if panicked else asked or "limit"
            elif emulator.poll() is not None:
                end = "crash"
            elif b"Game closed" in log.read_bytes()[-200_000:]:
                end = "game-closed"
            elif now - grown > (HANG_S if trace.labels else BOOT_S):
                end = "hang"
            elif now - start > limit:
                end = "slow"  # The clock steps passed frames undrawn, so a run this late has stopped keeping up.
            elif asked is None and (trace.title or now - max(trace.moved, start) > STILL_S or (SOAK / "stop").exists()):
                asked = "title" if trace.title else "stopped" if (SOAK / "stop").exists() else "stands-still"
                (bench / "stop.txt").touch()
        trace.read()
        return end, trace
    finally:
        if emulator and emulator.poll() is None:
            os.killpg(emulator.pid, signal.SIGKILL)
        if emulator:
            emulator.wait()
        xvfb.terminate()
        xvfb.wait()


def rows(path):
    if not path.exists():
        return []
    with open(path, errors="replace", newline="") as file:
        return [row for row in csv.DictReader(file) if all(value not in (None, "") for value in row.values())]


def measure(root, bench):
    """The run's numbers from its outputs, and what makes it a fault."""
    out, found, faults = bench / "out", collections.OrderedDict(), []
    frames, memory = rows(out / "frames.csv"), rows(out / "memory.csv")
    changes = (out / "changes.txt").read_text(errors="replace") if (out / "changes.txt").exists() else ""
    log = root / "pref/ux0/data/marie/dies-irae/log.txt"
    lines = log.read_text(errors="replace").splitlines() if log.exists() else []
    whole = (root / "vita3k.log").read_text(errors="replace")
    found["frames"] = len(frames)  # A load sets the frame column back to its save's.
    asked = [int(at) for at in re.findall(r"^(\d+) menu$", (bench / "inputs.txt").read_text(), re.M)]
    opened = {int(at) for at in re.findall(r"thumbnail asked at frame (\d+)", whole)}
    found["menus"] = f"{sum(at in opened for at in asked)}/{sum(at <= int(found['frames']) for at in asked)}"
    saves = root / "pref/ux0/data/marie/dies-irae/saves"
    found["saves"] = len(list(saves.glob("*.msv")))
    found["log"] = len(lines)
    missing = re.findall(r"^missing at .*", changes, re.M)
    # A run that starts at a label lacks the dress an earlier label sets.
    found["undressed"] = sum(line.endswith("no dress yet") for line in missing)
    # The script misnames a few characters: the PC draws nobody there either.
    found["misnamed"] = sum(line.endswith("is not in the archives") and "/chara/" in line for line in missing)
    found["missing"] = len(missing) - found["undressed"] - found["misnamed"]
    # Without a clean end changes.txt has no such lines.
    found["late"] = len(re.findall(r"^late ", changes, re.M)) if "marie: end ok" in whole else "-"
    # Pictures that stood on screen over 60 frames as their BC packs.
    found["still_inexact"] = len(re.findall(r"^still, no exact copy: ", changes, re.M)) if "marie: end ok" in whole else "-"
    peak = lambda column: max((int(row[column]) for row in memory if row[column].isdigit()), default=0)
    found["refused"] = f"{peak('tex_failed')}/{peak('tex_main_refused')}"
    dry = ",".join(f"{row['channel']}@{row['frame']}" for row in rows(out / "underruns.csv")[:3])
    found["underruns"] = (frames[-1]["underruns"] if frames else "0") + (f"({dry})" if dry else "")
    slow = collections.Counter()
    worst = (0, 0, "")
    for before, row in zip(frames, frames[1:]):
        gap = int(row["at_us"]) - int(before["at_us"])
        if gap <= 100_000 or int(row["frame"]) < 10:
            continue
        cost, cause = max((int(before[name]), name[:-3]) for name in COSTS)
        cause = cause if cost * 2 > gap else "outside"
        slow[cause] += 1
        worst = max(worst, (gap, int(before["frame"]), cause))
    found["over100ms"] = f"{sum(slow.values())}({','.join(f'{cause}:{count}' for cause, count in slow.most_common(3))})"
    found["worst"] = f"{worst[0] // 1000}ms@{worst[1]}:{worst[2]}" if worst[0] else "-"
    mib = lambda count: f"{count / 2**20:.1f}"
    found["heap"] = mib(peak("heap_arena"))
    # The largest block the heap could still give, at its least; a package from before heap-1 has no such column.
    free_blocks = [int(row["heap_free_block_low"]) for row in memory if "heap_free_block_low" in row]
    found["free_block"] = mib(min(free_blocks)) if free_blocks else "-"
    found["textures"] = mib(peak("tex_main_peak") + peak("tex_cdram_peak"))
    # A texture the GPU could still read: the renderer waits it out, but our count of finished frames was wrong.
    if "freed while drawn" in whole:
        faults.append("early-free")
    if lines:
        faults.append("log")
    if found["missing"]:
        faults.append("missing")
    if found["still_inexact"] not in ("-", 0):
        faults.append("inexact")
    if peak("tex_failed"):
        faults.append("refused")
    if peak("heap_arena") > MOST_HEAP:
        faults.append("heap")
    return found, faults, lines


def keep(root, bench, name):
    """Moves what a fault needs to faults/NAME: outputs, inputs, seed, saves and logs."""
    to = SOAK / "faults" / name
    shutil.rmtree(to, ignore_errors=True)
    to.mkdir(parents=True)
    for file in [root / "run.json", bench / "inputs.txt", root / "pref/ux0/data/marie/dies-irae/log.txt", *(bench / "out").iterdir()]:
        if file.exists() and file.suffix not in (".jsonl",):
            shutil.copy(file, to)
    for file in (bench / "out/trace.jsonl", root / "vita3k.log"):
        if file.exists():
            with open(file, "rb") as source, gzip.open(to / f"{file.name}.gz", "wb") as target:
                shutil.copyfileobj(source, target)
    shutil.copytree(root / "pref/ux0/data/marie/dies-irae/saves", to / "saves")


def run(name, label, mode, seed, seconds, plant, slot):
    """Plays one run, writes its line, and deletes its folder or keeps its fault."""
    root = SOAK / "runs" / name
    shutil.rmtree(root, ignore_errors=True)
    began = time.monotonic()
    bench = prepare(root, label, mode, seed, seconds, plant)
    end, trace = play(root, bench, 300 + slot)
    found, faults, lines = measure(root, bench)
    if end not in ("limit", "title", "stopped"):
        faults.insert(0, end)
    if label not in trace.labels and end != "stopped":
        faults.append("label-not-reached")
    verdict = "FAULT " + "+".join(faults) if faults else "clean"
    entered = [each for each in dict.fromkeys(trace.labels) if each != "main" and "@" not in each]
    numbers = " ".join(f"{key}={value}" for key, value in found.items())
    if faults or os.environ.get("SOAK_KEEP"):
        keep(root, bench, name)
    standard, all_ages = switches(seed)
    shape = f"{'4:3' if standard else '16:9'},{'off' if all_ages else 'on'}"
    line = (f"{name} {time.strftime('%d-%H:%M')} {mode} seed={seed} label={label} end={end} {verdict} switches={shape} s={time.monotonic() - began:.0f} "
            f"messages={trace.messages} last={trace.last} {numbers} entered={','.join(entered)}")
    with LOCK, open(PROGRESS, "a") as file:
        file.write(line + "\n")
    print(line[:300], *lines[:3], sep="\n  ", flush=True)
    shutil.rmtree(root)
    return end


def done():
    """The labels each mode covered, and how many runs there were, from progress.txt."""
    covered, count = {mode: set() for mode in MODES}, 0
    if PROGRESS.exists():
        for line in PROGRESS.read_text().splitlines():
            if line.startswith("again-"):
                continue
            count = max(count, int(re.match(r"run-(\d+)", line)[1]) + 1)
            entered = line.rsplit(" entered=", 1)[1].split(",")
            # The run was cut in its last label, unless it came to the title.
            whole = entered if " end=title " in line else entered[:-1]
            mine = covered[line.split()[2]]
            mine.update(whole)
            if " end=stopped " not in line:
                mine.add(re.search(r" label=(\S+)", line)[1])
    return covered, count


def worker(slot, jobs, labels, seconds, state, plants):
    while not (SOAK / "stop").exists():
        with LOCK:
            covered, count = done()
            number = state["next"] = max(state["next"], count)
            turns = [TURNS[(number + turn) % len(TURNS)] for turn in range(len(TURNS))]
            lefts = {mode: [each for each in labels if each not in covered[mode] | state["playing"]] for mode in turns}
            mode = next((mode for mode in turns if lefts[mode]), None)
            if mode is None:
                return
            left = lefts[mode]
            if own_bytes(SOAK) > MOST_BYTES or shutil.disk_usage(SOAK).free < LEAST_FREE:
                print("stopped: the soak folder or the disk is full", flush=True)
                return
            # Each worker goes on from its own part of the script, so two do not play the same chain.
            order = labels[len(labels) * slot // jobs:] + labels[:len(labels) * slot // jobs]
            label = next(each for each in order if each in left)
            state["next"] += 1
            state["playing"].add(label)
        try:
            run(f"run-{number:04}", label, mode, number, seconds, plants.get(label, []), slot)
        finally:
            with LOCK:
                state["playing"].discard(label)


def main(args):
    if args[:1] == ["status"]:
        covered, count = done()
        labels = (SOAK / "labels.txt").read_text().split()
        lines = PROGRESS.read_text().splitlines() if PROGRESS.exists() else []
        faults = [line.split(" s=")[0] for line in lines if "FAULT" in line]
        played = ", ".join(f"{mode} {sum(each in covered[mode] for each in labels)}" for mode in MODES)
        print(f"of {len(labels)} labels: {played}; {count} runs, {len(faults)} faults", *faults[-20:], sep="\n")
        return
    if args[:1] == ["again"]:
        spec = json.loads((SOAK / "faults" / args[1] / "run.json").read_text())
        run(f"again-{args[1]}", spec["label"], spec["mode"], spec["seed"], spec["seconds"], spec["plant"], 9)
        return
    options = dict(zip(args[::2], args[1::2]))
    jobs, seconds = int(options.get("--jobs", 2)), int(options.get("--seconds", 600))
    labels, plants = [], {}
    for line in Path(options.get("--labels", SOAK / "labels.txt")).read_text().splitlines():
        label, *plant = line.split()  # A label's line may name files its run goes without.
        labels.append(label)
        plants[label] = plant
    shutil.rmtree(SOAK / "runs", ignore_errors=True)
    state = {"next": 0, "playing": set()}
    workers = [threading.Thread(target=worker, args=(slot, jobs, labels, seconds, state, plants)) for slot in range(jobs)]
    for each in workers:
        each.start()
    for each in workers:
        each.join()
    main(["status"])


main(sys.argv[1:])
