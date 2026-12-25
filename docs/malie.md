# Reading light's Malie games

The facts here are those of the English PC release of Dies irae: `data1.dat` to `data3.dat` (Amantes amentes) and the 18+ patch's
`data4.dat` (Acta est Fabula). Other Malie titles share the design and differ in container, cipher, keys and text encoding.
All integers are little-endian.

## Archives

The PC mounts `data1.dat` to `data9.dat` in order. A later archive replaces a path of an earlier one. Paths ignore case.

A `LIBP` archive is:

| Offset | Field |
|---|---|
| `0x00` | `LIBP` |
| `0x04` | `u32` record count |
| `0x08` | `u32` offset count |
| `0x0C` | `u32` 0 |
| `0x10` | the records, 32 bytes each |
| after them | the offsets, `u32` each |
| next multiple of `0x400` | file data |

A record is a name of `0x16` bytes padded with NUL, `u16` flags at `0x16`, and two `u32` at `0x18` and `0x1C`.
Flags 0 is a directory: the index of its first child, then the child count. Any other value is a file: an index into the
offsets, then the size in bytes. A file starts at `data start + (offset << 10)`. Record 0 is the root. A name can fill 21 bytes.

The archives are encrypted in 16-byte blocks with the CFI cipher, keyed by the block's offset in the archive file. A 32-byte key is
shared by every English archive. A key of four words differs: one opens `data1` to `data3`, another opens `data4`. Older Japanese releases use Camellia
instead. The cipher and its keys are in `crates/format/src/cfi.rs`.

| Path | Holds |
|---|---|
| `data/system/exec.dat` | the compiled script |
| `data/system/malie.ini` | defaults, sound file names, character names |
| `data/picture/{bg,chara,event,mask}/` | story pictures, movies, transition masks |
| `data/screen/` | the system screens, as SVG and pictures |
| `data/bgm/`, `data/se/`, `data/voice/` | Ogg Vorbis sound |
| `data/extra/*.csv` | the lists behind Extra and Story |

## The script, `exec.dat`

A name is a `u32` byte length and its bytes, the ending NUL counted. The length's top bit marks UTF-16LE, else Shift-JIS.
The sections follow each other with no version field:

1. Variables: a `u32` count. Each is a name, `(u32 kind, u32 value)` pairs up to a kind of 0, then `u32` class, reserved, address
   and calling convention. Kind 18 is an array count.
2. `u32`: the size of variable memory.
3. Functions: a count. Each is a name, `u32` id, reserved and code offset.
4. Labels: a count. Each is a name and a `u32` code offset.
5. `VM_DATA`: a size and bytes, the script's UTF-16LE constants.
6. `VM_CODE`: a size and bytecode.
7. Message index: a count, then a `u32` byte offset and byte length each.
8. Messages: a size and UTF-16LE text.

Variable class 0 is a story variable, 3 a global kept across saves, 4 a native. A function with code offset 0 is a native.

### The VM

The stack grows down and holds 32-bit values. Division and ordered comparisons are signed. Jumps take absolute offsets into `VM_CODE`.

| Opcode | Operand | Does |
|---|---|---|
| `00`, `01`, `02` | `u32` | jump, jump if not 0, jump if 0 |
| `03` | `u32` id, `u8` argc | call a native |
| `04` | `u8` id, `u8` argc | call a native |
| `05` | | stop |
| `06`, `07` | | load, store in variable memory. A store leaves its value on the stack |
| `09`, `0A`, `0C` | `u8`, `u16`, `u32` | push an address in `VM_DATA` |
| `0D`, `11` | `u32`, `u8` | push a number |
| `0E`, `0F`, `12` | | pop, push 0, duplicate |
| `13` to `1C` | | negate, add, subtract, multiply, divide, remainder, and, or, xor, not |
| `1D` to `20` | | to 0 or 1, logical and, logical or, logical not |
| `21` to `26` | | `<`, `<=`, `>`, `>=`, `==`, `!=` |
| `27` to `2A` | | shift left, shift right, add 1, subtract 1 |
| `2B`, `30` | | turn an offset into an address of a variable, of the stack frame |
| `2D` | `u32` id | call a script function |
| `2E`, `2F` | | load, store relative to the frame |
| `31` | `u32` | enter a function, with that many bytes of locals |
| `32` | | return. The argument byte count stands after the caller's `2D` |
| `33` | `u8` | return, dropping that many argument bytes |

- A function of calling convention 1 has one more byte after its `2D`. A disassembler that misses that byte loses its place.
- `08` stands once in each script and no run reaches it. Read it without an operand, or the code after it decodes wrongly.
- A native's first argument is the one pushed last. Its result takes the arguments' place.

### The shape of a story

`main` opens the title. New Game sets the variable `f` to 1, Prologue to 0, and both start the label `maliescenario` with an empty stack.
A scenario ends with message 1000, which never returns: `main` goes on after its last message 157, and `System_GetResult` gives it 1.

A page is one message: `_ms_message`, then `_ms_out` and `_ms_pause` for each segment, `_ms_page` in place of the last pause, and `_ms_clear`.
These are script functions, so a page waits inside a call. Labels named `$L` are the compiler's own.

## Natives

Nearly everything goes through two of them: `tag`, which takes a tag string, and `FrameLayer_SendMessage`, which takes a layer, a code
and two arguments. `System_GetResult` returns a choice's pick. `qj_flag` returns its argument: the PC records each value
to replay the same branches in a quick jump.

| Message | Does |
|---|---|
| 104, 105 | text speed, font size |
| 106 | wait |
| 115, 116, 117 | open a choice, add an option, show it. Bit 16 of an option's word says it can be picked |
| 140, 141 | start music track `n`, stop the music over a time in ms |
| 142 | play a voice |
| 143, 182 | play sound effect `n`, set whether it loops |
| 157, 1000 | the title point, the scenario's end |
| 158 to 162 | character, slot, curve and time of a slide, then run it |
| 172, 173 | the speaker's name, the text's place in the window |
| 190, 191 | the filter of pictures, of characters |
| 220 to 224 | page wait, click pause, clear, reveal a segment, append a message |
| 230, 231, 232 | name a tag, add an attribute, run it |
| 240 | play a full-screen movie |
| 250 | enter a label |

A track that already plays goes on when message 140 names it again. Voices start on message 142, never on the names inside the text.

## Tags

| Tag | Attributes |
|---|---|
| `cg` | `src`, `mask`, `wipe`, `time` |
| `char` | `na` character, `dr` dress, `ex` expression, `pl` place, `tm` |
| `charclear` | `na`, `tm` or `time` |
| `layer` | `id`, `parent`, `src`, `char-src`, `mask-src`, `position`, `center`, `scale`, `rotate`, `opacity`, `time`, `accel` |
| `layerclear` | `id`, `parent`, `time` |
| `layerwait` | `id`, `parent`. Waits for that layer's last move, and not at all when there is no such layer |
| `layercamera` | `position`, `zoom`, `rotate`, `time`, `accel` |
| `imgblk` | none. The changes up to `</imgblk>` show as one crossfade |
| `ef`, `shake` | `src` |
| `se`, `sestop`, `sound` | `src`, `volume`, `loop`, `time`, `fade-time` |
| `wait`, `movie`, `msgframe`, `message`, `scene` | `time`, `src`, `src` and `visibility`, `color`, `caption` |

- `tm` is in milliseconds. A `time` without a unit is in seconds, and `ms` or `s` may follow it.
- `cg` without a time takes 1 s, and `charclear` 0.5 s.
- `cg` holds the script until its change ends. `layer` starts its move and returns.
- The scripts misspell some attributes and mask names. The PC ignores such an attribute, and draws a plain crossfade for such a mask.

## Layers

The story's page is 800x600 units. A 16:9 screen shows its middle 450 rows. The system screens use 1024x576.

- A character's picture is `picture/chara/<na>/<dr>/<ex>`. An empty `dr` or `pl` keeps the last one. Places are x -400, 200, 400, 600 and 1200
  for `lo`, `l`, `c`, `r` and `ro`, at y 600.
- A character's change is a crossfade of the whole area: the scene with the old picture fades into the scene with the new one.
  No picture is drawn half transparent over the background.
- A change that starts during another ends the first at once.
- The camera's default is `position='400,300' zoom='1'`. It shows an 800/zoom wide window of the page. A turn above 0 is counter-clockwise.
- A camera move starts from the last move's target, even when that move still runs.
- A `use` in an SVG is placed by its `transform` alone. A missing `#id` draws nothing.

A transition with a mask weighs each pixel of the old picture by `clamp(255 - m + s, 0, 255) / 255`, with `m` the mask's byte. At progress `p`, `s` is
`trunc(|2p - 1| * 255)`, positive in the first half and negative in the second. High mask values uncover first.

## Text

| Code | Means |
|---|---|
| `07 01 base 0A reading 00` | ruby |
| `07 04`, `0A` | new line |
| `07 06` | click pause |
| `07 08 name 00`, `07 09` | a voice starts, ends |
| `07 0F`, `07 10` | italics on, off |
| `06 n` | the picture `screen/char/<n>.png` as a letter |

- The text relies on word wrap. A line breaks between words and after a hyphen, and the space at the break may hang past the edge.
- The font is AnticCezanne Pro M from the archives, with no kerning. Italics are the upright glyph slanted by 15 degrees about its own lowest row.
- A ruby reading is half the size and spreads over its base. It does not move the next line.
- An inline picture is white on black: its green channel is the letter's coverage.

## Pictures

A picture is an `.svg` or a `.dzi`, and the `.svg` is looked up first. Most of these wrap one `.dzi` at `scale(0.5)`; a few are drawings with `<animate>`.

A `.dzi` is text with CRLF lines: `DZI`, `width,height`, the number of levels, then for each level `columns,rows` and a line of tile names for each row.
Tiles are 256x256. A name `picture\level\NN` is the file `tex/picture/level/NN` beside the `.dzi`, as `.webp` for story pictures and `.png` for
most screens. A name may repeat, and an empty name is a transparent tile.

A `.tf` beside a picture frames it for each screen shape, one line each, such as `16:9,translate(0 48)`. Its list applies right to left.

Masks are PNG files of any size, with a palette, RGB, RGBA or grey.

Filters change a picture's stored colour bytes and leave its alpha:

- `inv n` inverts and `col name n` tints through the CSS colour, both by `n` percent.
- `blur n` is a Gaussian of `4 * trunc(n) + 1` taps, in which transparent texels add no colour.
- An empty string clears the filter. A filter also changes the pictures already on screen, at once.

## Sound and movies

Music is 44.1 kHz stereo, voices and effects 44.1 kHz mono. The keys of `[SYSTEMSE]` in `malie.ini` name the screens' sounds. A key without a file is silent.

Movies are WebM with VP8 at 30 frames a second, 800x600 or 800x450, and some have no sound track. A movie named by `cg` loops. One from message 240 plays once.
A click does not end it: only a skip that may pass it does.

## PC files that shape behaviour

- `global.dat` holds the class 3 variables: a `u32` count, then each name as in `exec.dat`, a `u32` size and the value.
  `g_pro` is set once the prologue was seen. `g_ex` unlocks Extra, and the 18+ program does not start without it.
- `cgmode.dat` holds the pictures and movies seen: a `u32` code, a `u32` count, then each name and a `u32` 0 or 1.
- `read.dat` holds one page count for each label, so a page of a branch not taken can count as read.
- A slot file starts with `RGMH`, a version and the offset and length of its state. Its thumbnail is a 213x160 BMP at the end.
- Settings are strings in the registry. Marie keeps their names and values in its own system file.

Without a voice, auto mode waits `15 * letters + 10 * (3 * (100 - speed) + 100)` ms from the page wait. With one, the page turns when the voice ends.
The backlog keeps 32 pages.
