# PC data inventory: English data1–3 and the 18+ patch data4

All four Acta est Fabula routes are present in the PC release. The 18+ patch is a complete second game mode, not a delta. The research notes call the `data4` edition Acta est Fabula. Whether its script is the 2017 Japanese Acta est Fabula HD script is not established.

## Short answers

- **Routes:** every route is in `data3.dat`. The `ka_7`–`ka_13`, `ma_7`–`ma_13`, `ke_8`–`ke_13` and `re_8`–`re_13` routes all exist as scene labels, in both `data3` and `data4`.
- **exec.dat:** one compiled Malie VM script per edition, stored plain inside the archive (no zlib, no extra cipher). Names and text are UTF-16LE. `data3` holds the Amantes amentes script, `data4` holds a full Acta est Fabula 18+ script. A `data/system/patch.dat` in the 18+ game folder is never loaded (below).
- **Media:** pictures are DZI tile sets of 256×256 WebP tiles plus SVG wrappers. Screen UI tiles are PNG. Audio is Ogg Vorbis. Movies are WebM, VP8 video at 800×600 (some 800×450) and 30 fps, with Vorbis audio. Nothing is MPEG-1.
- **18+ CG aspect:** 4:3. The `data4` event CGs are 1600×1200. The PC release's CGs in `data1` are 16:9 at 1600×906.
- **Route-clear gate:** it lives in `malie_fabula.exe`, not in the script. The exe reads the Amantes amentes global save and refuses to start unless that save has `g_ex` set.
- **English text:** all story text is in `data/system/exec.dat` (string table). `data3` has the Amantes amentes text, `data4` has the Acta est Fabula text. UI strings are in `data/system/translation.csv`.

## Inputs

| File | Bytes | Entries | Payload | Key |
|---|---|---|---|---|
| `data1.dat` | 2,011,270,144 | 69,519 | 1,971.6 MB | Dies irae ~Amantes amentes~ |
| `data2.dat` | 1,430,323,200 | 20,434 | 1,419.1 MB | Dies irae ~Amantes amentes~ |
| `data3.dat` | 58,967,040 | 4,032 | 56.4 MB | Dies irae ~Amantes amentes~ |
| `data4.dat` (r18 patch) | 1,126,522,880 | 58,701 | 1,087.5 MB | Dies irae ~Acta est Fabula~ |

"Entries" counts files. The index also holds directory records: 82,346 records in `data1`, 6,798 in `data3` and 69,293 in `data4`.

The Steam install read on 2026-12-18 has a newer `data3`: 84,934,656 bytes, 7,525 records, 4,681 files. Its `data1`, `data2` and `data4` record counts match the table (`data2` holds 20,467 records and 20,435 offset-table slots). `crates/format`'s real-data test prints these counts.

SHA-256:

- `data1.dat` `2efe8aa9ffd16e23a6b80a098946079fa6e124f16c4264657685097238d576a2`
- `data2.dat` `d900b788306d1f7016fdaa592d3839e0e0845529435b1e8d73931e9d3f17ab39`
- `data3.dat` `fea45cef0195997c6ecbec1de39f7567f4d95956aca7a7d43ca7ea1d36e11e8e`
- `data4.dat` `16a001365e7ae6d98bc30838ef3727ac4da600aa5ec5f573c8475ef8a7d92c63`
- `malie_fabula.exe` `7f8dd40212289f08f05efe180b3c5138329980c82fe049ed7eba57d5b1732cf1`

## Archive format and keys

- **Container:** Malie `LIBP`. All integers are little-endian.
  - Header, 16 bytes: `LIBP`, `u32` record count, `u32` offset count, `u32` 0.
  - Records, 32 bytes each: `name[0x16]` NUL-padded ASCII, `u16` flags at `0x16`, `u32` at `0x18`, `u32` at `0x1C`. A directory has flags 0, and its two words are the first child's record index and the child count. A file has flags 1, and its words are an index into the offset table and the size in bytes.
  - Record 0 is the root, with an empty name. Children are sorted case-insensitively within a directory.
  - Then the `u32` offset table. Data starts at the next 0x400 boundary after it. A file's position is `data_base + (offset_table[i] << 10)`.
- **Name length:** a name can fill 21 bytes, with byte `0x15` left as the NUL. `data3` holds 2 names of 21 characters (for example `cheffect_normal_n.dzi`) and `data4` holds 6. A reader that stops at 20 bytes truncates them.
- **Flag 2:** one file record in `data2` (`v_ze0008.ogg`) carries flags 2 instead of 1. Its meaning was not traced.
- **Cipher:** the CFI scheme, not Camellia. It works on 16-byte blocks, keyed by the block's file offset `p`. The Camellia key tables known for Malie belong to the older Japanese releases and fail on these files.
- **Keys:** all English Dies irae archives share one 32-byte byte key and differ in a 4-word rotate key. `data1`–`data3` open with the Amantes amentes rotate key. `data4` opens with the Acta est Fabula one.
- **Exe keys:** the Amantes amentes `malie.exe` contains only the Amantes amentes rotate key as code immediates. `malie_fabula.exe` contains both. Both exes mount `.\data1.dat` through `.\data9.dat` in order, so a later archive overrides an earlier path.
- **Override:** `data4` overrides 41,031 paths from `data1`–`data3` and adds 17,670 new ones. The new paths are mostly event CGs, character sprites, backgrounds, 18+ voice lines and a second title screen.

The keys and the block decrypt:

```
byte key K[32] = a4 a7 a6 a1 a0 a3 a2 ac af ae a9 a8 ab aa b4 b7
                 b6 b1 b0 b3 b2 bc bf be b9 b8 bb ba a1 a9 b1 b9
rotate key R, Amantes amentes  = 0x39653542 0x76706367 0x69454462 0x71334334
rotate key R, Acta est Fabula  = 0x36433567 0x68357567 0x6e416278 0x44657969

decrypt the block at file offset p (p a multiple of 16):
  every byte but block[0] is XORed with block[0]
  k(d) = K[((p >> 4) + d) & 31] ^ 0xA5
  w0..w3 = the block as four u32
  w0 = rotr(w0 ^ rotr(R0, k(0)), k(12))
  w1 = rotl(w1 ^ rotl(R1, k(3)), k(15))
  w2 = rotr(w2 ^ rotr(R2, k(6)), k(18))
  w3 = rotl(w3 ^ rotl(R3, k(9)), k(21))
```

Rotation counts are taken modulo 32. Two more rotate keys exist for other editions: Amantes amentes HD (`0x247a6575 0x28373932 0x3a366773 0x32387666`) and its 4:3 resolution patch (`0x57783837 0x45342464 0x6a7a6755 0x74394064`). They do not open these files.

## Archive contents

| Archive | Contents |
|---|---|
| `data1` | `bgm/` (51 Ogg), `se/` (230 Ogg), `picture/{bg,chara,event,mask}` (DZI + WebP tiles, 109 WebM movies), voice `al`–`ma` (part) |
| `data2` | rest of `voice/` (`ma`–`ze`) |
| `data3` | `system/exec.dat` (15.5 MB), `system/*.csv`, `system/se/`, `screen/*` (UI as SVG + DZI + PNG, Squirrel `title.nut`), `extra/*.csv`, `font/` (AnticCezannePro, TsukuGoPro-M), `shader/*.fx`, `ccc/` (JIS⇄UCS tables) |
| `data4` | its own `system/exec.dat` (13.8 MB) and `system/malie.ini`, `extra/*.csv` with `scene.csv`, `picture/{bg,chara,event}` at 4:3, 90 WebM movies (89 under `picture/event` plus `screen/config/preview.webm`), 2 BGM, 1 env sound, 18+ voice lines, `screen/{as,award,data,title.new,title.old}` |

`data4`'s `malie.ini` sets `TITLE=Dies irae ~Acta est Fabula~` and `PRODUCT=DFX`. The root `malie.ini` of the PC release says `Dies irae ～Amantes amentes～` and `PRODUCT=DST`. Both set `ScreenWidth=1024`, `ScreenHeight=600` and an empty `Mpeg1VideoDecoder=`, which is a leftover key.

### File sizes

Sizes from the `data1` and `data2` indices (`data/` paths):

| Group | Files | Mean | Median | Max | Over 64 KiB |
|---|---|---|---|---|---|
| `bgm/*.ogg` | 51 | 3,089,243 B | 2,912,255 B | 6,023,447 B | 51 |
| `picture/**/tex/*.webp` (picture tiles) | 52,427 | 7,311 B | 6,342 B | 53,508 B | 0 |
| `voice/**/*.ogg` | 29,998 | 68,718 B | 47,407 B | 2,280,351 B | 11,047 |

## Routes

Scene labels in `exec.dat` show the structure without reading any text.

| Route | data3 (Amantes amentes) | data4 (Acta est Fabula 18+) |
|---|---|---|
| Common | `r_0`–`r_6`, `r_ru` | same, plus `r_3v2` |
| `ka` (Act I) | `ka_7`–`ka_13` | same |
| `ma` (Act I) | `ma_7`–`ma_13` | same |
| `ke` (Act II) | `ke_8`–`ke_13` | same |
| `re` (Act II) | `re_8`–`re_13`, plus `re_13_2` | `re_8`–`re_13` only |
| Extras | `r_we`, `r_mor`, `r_ver`, `ma_ed`, `re_ed` | none |
| 18+ scenes | none | 14 (`extra/scene.csv`, labels `*_hNN`) |

Supporting evidence:

- Voice tags in the text cover every route's heroine: `v_ka` 2,104, `v_ma` 1,043, `v_ke` 3,264 and `v_re` 1,997 in `data3`.
- `extra/movie.csv` in `data3` lists chapter title movies for all four routes (`title7_k`…`title13_k`, `title9_ke`…, `title7_m`…, `title8_re`…).
- The `data3` script holds about 967,000 English words. The `data4` script holds about 868,000.

So `data4` is the 18+ Acta est Fabula script. It adds the 18+ scenes and drops the Amantes amentes additions: the five extra stories in `extra/story.csv` and the `re_13_2` branch.

## exec.dat

Both files have the same layout. Every count and size is a little-endian `u32`. Names are length-prefixed UTF-16LE, with the top bit of the length set.

1. Variable table: count, then name, a zero-terminated chain of `(flag, u32)` pairs, and 4 `u32`s per variable.
2. One unexplained `u32` (`0x5e8` in data3, `0x5c8` in data4).
3. Function table: count, then name and 3 `u32`s (id, reserved, code offset).
4. Label table: count, then name and code offset.
5. VM_DATA: size and bytes (UTF-16LE constants such as tags and file names).
6. VM_CODE: size and bytecode.
7. String index: count, then `(offset, length)` pairs.
8. String table: size and UTF-16LE message text, with inline control codes (`0x07 0x01` ruby, `0x07 0x08` voice, `0x07 0x04` and `0x07 0x06` line and page control).

| | data3 | data4 |
|---|---|---|
| File size | 15,452,166 | 13,814,427 |
| Variables | 215 | 207 |
| Functions | 107 | 107 |
| Labels | 924 | 816 |
| VM_DATA | 1,325,808 | 1,114,470 |
| VM_CODE | 2,576,280 | 2,318,685 |
| Strings | 39,945 (11.2 MB) | 36,526 (10.0 MB) |
| Trailing bytes | 0 | 0 |

There is no version field. The layout matches regomne's chinesize `MalieVM` reader except for one thing: the string index comes before the string table. Both files have the same function count and table shapes, so one reader covers both scripts. The opcode set matches chinesize's `Malie_VMParse.cpp`. The scripts were not disassembled in full here.

The merged index of the 18+ game folder does hold a `data/system/patch.dat`, which names 14 movies no script tag does (movies-4), but `malie_fabula.exe` has no such name in it, so it never loads it. It probes `.\data\system\append.dat`, which is absent.

## Images

- **Format:** each picture is a `.dzi` text file plus `.svg` and `tex/<name>/<level>/NN.<ext>` tiles. The `.dzi` holds `DZI`, the full size as `w,h`, the level count, then per level its tile grid as `cols,rows` followed by the tile paths. Three levels: full, half and quarter.
- **Tile formats:** tiles under `picture/` are 256×256 lossy WebP with alpha (52,427 in `data1`, 44,903 in `data4`). Tiles under `screen/` are PNG (3,252 in `data3`, 4,083 in `data4`). The only WebP screen tiles are 22 under `screen/messageframe/tex/`, in both `data3` and `data4`.
- **Logical scale:** the `.svg` wrappers draw the DZI at `scale(0.5)`, so a 1600×1200 CG is an 800×600 image in layout units. A `data1` event CG wrapper declares a 400×300 root and places the 1600×906 image at y 144.
- **PC release (`data1`):** backgrounds and event CGs are 1600×906 (16:9). Sprites vary in size.
- **18+ (`data4`):** backgrounds are 1600×1200 (133 of 137) and event CGs are 1600×1200 (539 of the non-18+ ones and 59 of 60 `h*`). The 18+ CGs are 4:3.
- **Framing:** every `data4` picture has a `.tf` sidecar with two lines, for example `16:9,translate(0 48)` and `4:3,scale(1.000000) translate(0 0)`. It tells the engine how to frame the 4:3 picture on a 16:9 screen, so the 18+ mode has both a 16:9 crop and a 4:3 layout. The exe also has a "screen aspect ratio" menu entry.
- **`.tf` operations:** a survey of all 1,660 `.tf` files `data3` and `data4` serve found `translate(x y)`, `scale(s)`, non-uniform `scale(sx sy)` (37 files, all on the 4:3 line) and lists of up to four operations, such as a zoom about a point. One `data4` event picture's 16:9 line is `position(x y z)` alone; what it does is not traced.
- **UI:** PNG plus DZI under `screen/`, laid out by SVG (`640×360` or `960×540` logical) and Squirrel scripts (`title.nut`, with `screenSize` 1280×720, and 1920×1080 in `title.new`). Thumbnails are 256×144 PNG, and the 18+ gallery thumbnails are 128×96 PNG.
- **Masks:** `picture/mask/*.png` are 8-bit PNGs of mixed colour type and size. `data1` holds 39: 640×480 (6), 800×600 (22), 1024×600 (7) and 1024×576 (4), as palette (colour type 3, 27 files), RGB (type 2, 9) and RGBA (type 6, 3). `data4` holds 21: 640×480 (6) and 800×600 (15), as palette (8), RGB (12) and one greyscale (type 0), `cross.png`.

## Audio and movies

- **BGM:** Ogg Vorbis, 44.1 kHz stereo, 128 kbit/s.
- **Voice:** Ogg Vorbis, 44.1 kHz mono, about 120 kbit/s. There are 31,548 voice files, plus 2 WAVs under `voice/ka`.
- **Sound effects:** Ogg Vorbis, 44.1 kHz mono. System sounds are 22.05 kHz mono.
- **Movies:** WebM, VP8 `yuv420p`, 30 fps, Vorbis audio, muxed by Lavf55.9.100. `data1` has 109 (83 at 800×600 with square pixels and a 4:3 display aspect, 26 at 800×450). `data4` has 89 under `picture/event`, all 800×600, plus the config preview (90 in all). Running time is about 42 minutes in `data1` and 27 minutes in `data4`. The opening `mv_01` runs 276 s at about 2 Mbit/s.
- **Silent movies:** 18 in `data1` and 14 in `data4` have no audio track.

The `malie.ini` MPEG-1 key is dead: the engine plays WebM/VP8 through its own decoder.

## Route-clear gate

The gate lives in `malie_fabula.exe`, in the function at VA `0x0053f1e0`. Startup (`0x0053e630`) calls it before showing the window. When it returns 0, the exe goes straight to shutdown.

The function works like this:

1. It reads `[SYSTEM] TITLE` from the install's root `.\malie.ini`.
2. When the title is not one of `Dies irae ～Amantes amentes～` (CP932), `Dies irae ~Amantes amentes~` or the full-width UTF-16 form, it returns 0.
3. It joins `%APPDATA%`, `BRAND` (`light`), `TITLE` and `save\global.dat` into a path. That is the Amantes amentes global save.
4. It walks the save's records (count, then name, size and value) and returns the value of the 4-byte record `g_ex`. A missing file or record returns 0.

`g_ex` is the Amantes amentes flag that also unlocks the title screen's Extra button (`title.nut` greys out `extra` until `getFlag("g_ex")`). In plain terms, the 18+ mode starts only after the Amantes amentes Extra menu is unlocked. Which script event sets `g_ex` was not traced.

Other gates found on the way, none of them blocking on PC:

- **Route purchase:** the route dialog (`route\route.svg`, six buttons `newgame_chk`, `marie_chk`, `kasumi_chk`, `kei_chk`, `rea_chk` and `close_btn`; `screen/route/` also holds unused `trial` and `buy` art) asks an ownership function (`0x005218e0`) about `complete` and the four route SKUs (`ka`, `ke`, `ma`, `re`). On PC that function is a stub that returns 1. This is the Japanese per-route sale.
- **Script flags:** `data4`'s `title.nut` uses `g_pro` (prologue seen) and `g_ex` (Extra menu). The script compiler pre-declares `g_ex`, `g_buy`, `g_pro`, `s_scene`, `s_trial` and `g_hint` as global flags.

## The two PC exes

A static read with `objdump` (headers, sections and imports only). Nothing was run.

| | `malie_fabula.exe` (18+ patch) | `malie.exe` (Steam release) |
|---|---|---|
| SHA-256 | `7f8dd40212289f08f05efe180b3c5138329980c82fe049ed7eba57d5b1732cf1` | `cfdaa598422245a36b2333f1e923c8e808412d0360c86ef83d914adf4d6ea926` |
| PE timestamp | 2017-12-26 | 2025-01-03 |
| Sections | `.text .rdata .data .rodata _RDATA .rsrc` | the same plus `.bind` (the SteamStub DRM wrapper) |
| `steam_api.dll` import | none | yes |
| Script | `data4`'s `exec.dat`, gated on `g_ex` ("Route-clear gate") | not checked |

Both are 32-bit PE files at image base `0x400000`. Both mount the archives in order ("Archive format and keys"), so with `data4.dat` present, `data4`'s `exec.dat` overrides `data3`'s and is the only script `malie_fabula.exe` runs.

## Official English text

- **Story text:** `data/system/exec.dat` string table, UTF-16LE. `data3` holds Amantes amentes and `data4` the 18+ Acta est Fabula script.
- **UI:** `data/system/translation.csv` (Japanese to English pairs, CP932), `data/screen/**` SVG and PNG labels, and `title.nut`.
- **Glossary:** there is no separate glossary file. The exe still knows `.\data\screen\wiki\wiki.txt`, but no archive ships it. The ruby tags (`0x07 0x01 base \n reading \0`) in `exec.dat` are the only term list. `data3` holds 483 ruby tags with 277 unique pairs, and `data4` holds 471 with 282.
