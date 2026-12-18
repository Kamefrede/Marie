# Scoreboard

What matches the reference and what fits the Vita, per title. A task names the row it moves and updates it when it lands.
Behaviour counts come from trace comparisons against the PC engine; Vita numbers from hardware sessions or the art benchmark.

## Dies irae ~Amantes amentes~

| Subsystem | Behaviour vs reference | Vita measured | Budget |
|---|---|---|---|
| Archives and title profile | none yet | none yet | read within a transition |
| Script interpreter | none yet | none yet | 33.3 ms frame |
| Screens (SVG) | none yet | none yet | 33.3 ms frame |
| Title screen (native Rust) | none yet | none yet | 33.3 ms frame |
| Text and fonts | none yet | none yet | 33.3 ms frame |
| Sound | none yet | none yet | no gaps |
| Saves | none yet | none yet | none set |
| Movies | none yet | none yet | 33.3 ms frame |
| Renderer (GXM) | none yet | none yet | 33.3 ms frame |

## Vita budgets

| Budget | Value | Source |
|---|---|---|
| Frame | 33.3 ms, locked 30 fps (60 where it fits) | CLAUDE.md |
| Scene change | loading hidden inside the transition; fades start on time and play in full | plan, step 1 |
| Memory | not measured yet | hardware session 1 |
