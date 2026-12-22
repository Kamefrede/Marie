# Ruby: how the PC lays out and draws `07 01 base \n reading \0`

A static read of `malie_fabula.exe` (r18 patch) in `evidence/files-8/exe.dis`. Addresses are VAs, image base `0x400000`. No
story text was read: only codes, counts, addresses and label names.

## Short answers

- **Size.** The reading's tokens are measured and drawn at half the base size: `size / 2`, rounded toward zero (`0x6713a3`–`0x6713ba`).
- **Place across.** Per line, the reading spreads over its base's span on that line. With base width `B`, reading width `R`
  and `n` reading tokens on the line, the gap is `g = max(0, (B − R) / n)` in doubles. The first token starts at
  `base left + g / 2`. Each later token starts `g` after the end of the one before, truncated to whole pixels (`0x672900`–`0x672b76`).
  So a one-token reading is centred, a longer one is spread with half a gap at each end, and a reading wider than its base
  starts at the base's left edge and runs past its right.
- **Place up and down.** The reading's baseline sits at the line's top plus the tallest reading ascent on that line
  (`0x672ad5`–`0x672b29`). It fills the room above the base that every line already has.
- **Line height.** A ruby line does not push the next line down. The line's pitch comes from the base tokens alone
  (`0x6724d0`–`0x672589`: the base loop's ascent and descent make `A + (A + D) / 2 + D`). The reading's metrics only
  set its own baseline.
- **A base broken over two lines.** The breaker splits the reading between the lines in proportion to the base width on
  each (`0x6718d4`–`0x671a4f`): a reading token goes on a line while its share of the reading's width is no more than
  that line's share of the base's width.
- **Colour, edge, italics.** A reading token keeps the base's colour (token `+4`, from `0x892788`) and the style word
  (token `+0xC`, from `0x8927a0`). Layout copies them to the glyph record's `+0x24` and `+0x2C` (`0x672a72`, `0x672a8b`),
  and the same draw loop (`FUN_0062e030`) draws it, so it is edged and slanted as the base is.
- **Reveal.** The reveal walks records by their index in the page's record array, not by `+0x34`: the draw loop
  `0x62e030` compares the record index with the shown range `+0xa4`/`+0xa8` (`0x62e2b1`, `0x62e2c1`) and fades by
  `(index − from) / (to − from)`. Layout appends a line's reading records at the record count `[0x892890]` after that
  line's base records (the ruby loop at `0x672900` runs after the line's base loop ends at `0x6728c7`). So a reading
  shows as the reveal passes the end of its line. Whether the message window's segment ends count reading records was
  not read; ours counts them in text order.
- **Backlog.** The backlog's entries are laid out by the same `RichString_Format` path, so they keep the reading. Static
  reasoning only, not seen on the PC.

## Records

| Store | Writer | Stride | Fields |
|---|---|---|---|
| Ruby tokens `0x899ab8`, count `0x899ab4` | `FUN_00671170` | `0x1C` | `+0` text start, `+4` colour, `+8` size, `+0xC` style, `+0x10` width, `+0x14` ascent, `+0x18` descent |
| Ruby groups `0x8a6ac0`, count `0x8a6abc` | `FUN_00671130` | `0x10` | first reading token, end, first base token, end |
| Ruby spans per line `0x8a0ac0` | the breaker, `0x671a24` | `0x18` | first reading token, end, base left, base right |

## Not read

- Whether the message window's segment ends (`0x522884`) count reading records.
- Vertical text (`0x891f68` set) takes another branch at `0x672aa8`. The game's text is horizontal.

## Counts (data4's exec, `tools text-codes`)

471 readings in 276 messages and 69 labels. The soonest is message 0 of `ma_10_m_10b`. An italic run and a reading both show
soonest in `ma_11_12_l`, by its message 3.

## Atlas (`tools backlog-atlas`, text-forms-2)

Distinct reading characters at half size: at most 38 in one message, 51 in the worst 32 messages in a row. The backlog's
worst window with those readings packs 157 glyphs into its 512 px atlas, rows filled to 69 of 512 (13%).
