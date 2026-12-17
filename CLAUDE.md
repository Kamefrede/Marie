# Dies irae on the PS Vita, and a Malie engine for light's games

## The aim

Our own Malie engine, the engine light built its visual novels on: Dies irae ~Acta est Fabula~ first, then the rest of light's titles.
Native on a retail Vita at its stock clocks (ARM 333 MHz, GPU 111 MHz), at the Vita's own 960x544, locked at 30 fps: every frame within
33.3 ms (60 fps is a bonus where it fits), with a desktop build for development. A gift to the community, so it installs cleanly from the
player's own game files and holds up on every Vita model.

Faithful by default: the visuals, the pacing and the layout stay as light made them. Where a Vita team would have adapted a game to the
handheld, adapt it the same way, with taste, and record why in the commit.

This is a **port**, not an emulator. The spec is what the player sees and does: text, scripted durations, sound, screens, settings, saves.
The original engines (the Android `libmalie.so`, the PC `malie.exe`) are references for that behaviour; their internals are how they got
there, and the product never runs them.

## How we think

- **Scientists.** Every belief is a hypothesis until an experiment settles it, including "this code is needed". Numbers a script produces
  are evidence; a summary of them is not. Point at the script output your claim rests on.
- **Clean slate.** Before any task, ask: starting today, with what we know now, would we build this? Keep what that design would have
  built anyway; rebuild what it would build differently. What existing work cost never counts.
- **The goal sets the budget.** When something misses its budget, change how it is done until it fits. "It cannot fit" needs proof: the
  hard limit it hits, every avenue tried, outside research included.
- **Riskiest first.** Prove the hardest case before building on the design.

## Where things are

- [docs/scoreboard.md](docs/scoreboard.md): per title and subsystem, how much behaviour matches the reference, and each Vita budget. A
  task names the row it moves, or, for tooling, what it unblocks; it updates the scoreboard when it lands.
- [research/vita-port-lessons.md](research/vita-port-lessons.md): what earlier work measured and learned. Read your area's part first.
- `research/`: the formats, script natives and engine behaviour we build to.

## Ground rules

- **Game data stays out of git:** no game text, images, archives, engine binaries or shots of game content in commits, docs or reports.
- **Spoilers:** the owner is a first-time reader. Reports, commits and docs carry labels, ids, offsets, counts and hashes.
