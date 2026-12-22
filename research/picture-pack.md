# The Vita picture pack

Pictures ship to the Vita as BC1/BC3 GPU blocks, swizzled for GXM and LZ4-compressed, one pack file per DZI level. The
desktop build's install step (`crates/install`, run today as `tools vita-install`) writes them from the player's PC
archives. The reader is `format::pack`; the engine-side read in `res` comes later.

## Layout, version 2

All fields little-endian. A pack is `<dzi path without .dzi>/<level>.mpk` under the install folder.

| Offset | Size | Field |
|---|---|---|
| 0 | 4 | magic `MPAK` |
| 4 | 2 | version, 2 (version 1 held the DZI's own tiles, one level; a reader refuses it) |
| 6 | 2 | grid columns: the level's width over 252, rounded up |
| 8 | 2 | grid rows: its height over 252, rounded up |
| 10 | 2 | stored tile count N |
| 12 | 2 per slot | grid, row-major: stored tile index, or `0xFFFF` for a tile whose level 0 is all alpha 0 |
| after grid | 20 per tile | tile records, below |
| after records | | the LZ4 blocks, in tile order |

Tile record: width u16, height u16 (pixels), format u8 (1 = BC1, 3 = BC3), 3 zero bytes, offset u32 (from the start of
the file), LZ4 length u32, texture length u32.

- Tiles are `codec::tiles`' cut of the whole level (row 74, design B): grid slot (c, r) shows the level's texels from
  (252 c, 252 r), at most 252 each way, starting 2 texels into its texture; the 2-texel border holds the neighbours'
  texels (the edge texel repeated past the picture). The tile's side is the smallest power of two holding content and
  borders, at least 8. Width and height are level 0's.
- Each tile has two levels: level 0, then the whole level's 2x2 box (each value rounded half up) cut the same way, half
  level 0's size. A tile whose level 0 has any translucent texel is BC3 for both levels; the rest are BC1. Each one-colour
  block gets the flat-colour encoding on both levels.
- Each level's block grid is rounded up to powers of two in each axis, zero padded, swizzled as GXM samples block
  formats: Morton order in block units, y in the lowest bit, over squares of the shorter side. Level 1 follows level 0
  with no gap, where GXM looks for it (art-bench's `mips` step lays its test tiles out the same way; not yet read back on
  hardware).
- Each tile's two levels are one LZ4 block (`lz4_flex::block`, no frame). It inflates to exactly the texture length, which
  the record repeats so a reader can size the buffer before inflating.
- Stored tiles follow in row-major grid order, one per non-empty slot, so the engine reads the whole level in one pass and
  uploads as it goes. Level n of the DZI is joined at the full size halved n times, rounded up; only level 0 is read
  today.

## Encoder setting

texpresso 2.0.2, `ClusterFit`, uniform channel weights. Sample: 210 level-0 tiles, 70 per category (bg, event, chara),
every n-th distinct tile in index order so each sample spans its whole category. PSNR is over RGB, alpha ignored, against
the codec-decoded source; times are one desktop core.

| Setting | Mean PSNR | Min PSNR | Worst channel error (BC1 / BC3) | ms per tile |
|---|---|---|---|---|
| `RangeFit`, perceptual weights | 40.22 | 29.32 | 134 / 187 | 2.5 |
| `ClusterFit`, perceptual weights (texpresso default) | 42.52 | 31.93 | 97 / 113 | 35.8 |
| `ClusterFit`, uniform weights (chosen) | 42.71 | 31.94 | 77 / 113 | 35.1 |
| `IterativeClusterFit`, perceptual weights | 42.52 | 31.93 | 97 / 119 | 43.7 |
| `IterativeClusterFit`, uniform weights | 42.72 | 31.94 | 77 / 113 | 43.7 |

- `IterativeClusterFit` gains nothing measurable over `ClusterFit` for 22 % more time.
- Uniform weights gain 0.2 dB mean and cut BC1's worst error from 97 to 77 at no cost. PSNR weighs the channels
  uniformly, so it favours them by construction; the hardware visual check can still overturn this.
- `RangeFit` is 14x faster but loses 2.3 dB mean and reaches a channel error of 187. It is the candidate if conversion
  ever moves onto the Vita.
- In the sample, 123 of 210 tiles are BC3. Over every 20th picture (4,180 tiles), 67.9 % are BC3. LZ4 keeps 63.8 % of
  BC1 bytes and 20.4 % of BC3 bytes.

## Converter

`tools vita-install [--every <n>] [--picture <dzi>]... [--check] <steam-data-dir> <data4.dat> <out-dir>` mounts `data1`-`data3` and `data4`,
then writes every level of every DZI on all cores. Each pack is written under a temporary name and renamed, so a rerun
skips the packs already present. `manifest.sha256` lists every pack in `sha256sum -c` form. `--check` decodes each pack
(LZ4, unswizzle, BC decode) and compares every slot, byte for byte, with texpresso's own decode of the source tile.

Desktop timing (Ryzen 5 5600, 12 threads): every 20th DZI, 612 packs and 4,180 tiles, in 15.0 s and 66.2 MB. All 66,350
tiles extrapolate to about 4 minutes and 1.05 GB.
