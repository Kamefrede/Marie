# `<layer>` and `<char>`: what the PC does, and what Marie draws

Read from the `title-start` reference trace (`evidence/title-start/recorder/run-1-trace.jsonl`, skip mode), which has
1,228 `<char>` tag events (614 from the script, 614 logged) and their engine-side expansions. The numbers below are
the output of `chars.py` (kept at `~/.cache/marie/evidence/proto-3/chars.py`, SHA-256 `8d4f5bd0…e7e3eab0`; output
`chars.txt`, SHA-256 `0c1db1ce…b1edf0`).

## `<char na dr ex pl tm>`

- The PC expands each `<char>` into two `<layer parent='chara'>` tags: one setting `position` and `center`, then one
  with `type='char'`, `char-src='<na> <ex> <dr>'`, `opacity='1'` and `time` = `tm` in seconds.
- That `time` comes from `0x65ee70` (called at `0x65d9e3` in `0x65d980`): `tm` in ms, else `time` in seconds, else
  0.5 s, the same rule as the clear beside it (`0x65eb30`). The script sends every one of its 5,348 `<char>` calls
  (131,920 in the play walk) with `tm` and none with `time`, so only the `tm` path runs (script-fixes-19, a temporary
  counter in `tools script-sweep`). Marie reads `tm` alone, which covers every call.
- A recorder run's fade looks like no fade: the recorder clock runs x4 (`MARIE_RECORDER_CLOCK_SCALE`, default 4), so
  `tm='350'` lasts 87.5 ms wall, while that run's frames took 137-552 ms. In script-fixes-18's `ma_8_8_d` run, every
  `OL3D` draw of an entrance lands 41-117 ms after its tag, and the frames 140 ms or more after a tag draw the new
  picture at full alpha (script-fixes-19 buckets.txt). The PC does fade a first entrance in.
- The picture is `picture/chara/<na>/<dr>/<ex>.svg`: the same 800x600 wrapper as story pictures, one `<image>` of the
  sibling `.dzi` under `scale(0.5)`.
- `pl` maps to page x: `c` 400, `l` 200, `r` 600 (counts 79, 30, 29); the y is always 600 and the centre is
  `400 600`. An empty `pl` keeps the place (476 of 614). An empty `dr` keeps the dress: all 475 such expansions
  name a dress.
- The script does not wait for `tm`: from the tag to the next script call or native, 614 tags, median 14.9 ms wall,
  p90 51.1, max 61.3 (the clock runs ×4, so `tm='350'` is 87.5 ms wall).

## Script `<layer>`

- 218 of 230 expansions carry no `parent`; 12 use `parent='cutin'`. Attributes seen in the prologue: `id`, `src`,
  `position`, `center`, `scale`, `opacity`, `time`, `rotate`.
- A picture SVG's `<rect>` fills (moving-3, every `.svg` in the archives, 96 rects; list
  `evidence/moving-3/rects.txt`, by path hash). Story pictures (`data/picture/event`, 9 rects): each has a `fill`.
  Two are empty (`dead0`, `dead3`): opaque black, as the PC's (moving-2). Two are the template `{$color}` in one
  file; the exec passes it only `black`. The rest are `black`, `white` or `red`, all read. Screens: the 74 empty
  fills are layout templates in `<defs>` that no `<use>` draws. The 2 rects with no `fill` are `clipPath` shapes.
  The 6 `yellow`/`blue` ones (ours reads neither) are list highlights at opacity 0.5 in a group at 0.5, on
  `config/file` and `extra/movie`; ours builds the movie tab from `extra/cg`. No player reaches `config/file`
  (moving-5): the config's page switch (`0x580e7f`, page `[0x84a240]`) includes `./file.svg` for pages 4 and 5
  (`0x581048`). Only the buttons `tab_save` and `tab_load` (ids 54 and 55, `0x57f4c3`, `0x57f521`) and the
  `tab#prevmenu_btn`/`tab#nextmenu_btn` cycle (75 and 76, `0x5813b0`) set those pages, and `config.svg` holds
  none of them: its tabs are `game`, `text`, `sound` and `voice`. The opener by name (`0x6203a0` ->
  `0x5821c0`) passes pages 0-3 and 6-10 only. On the PC the movie tab opens `cg.svg` again (extra-2), as ours
  does (`extra_screen::GRID_SVG`); no run opened `extra/movie`.
- A story SVG's clock on the PC falls behind wall time when its frames run long (moving-3, l-061 run, `r_3_3_u`
  4529.0-4532.0). The `<layer>` at 58,813 ms of wall time shows a story SVG that fades in 8 `<use>`s, 33.3 ms
  apart, over 0.267 s (`begin='0'`). The PC's records show use 3 (`00ab84`) first at 59,104 ms, use 5 (`5c391c`) at
  59,278 ms without use 6 (`941762`), and uses 6 and 7 at 59,518 ms. Wall time from one start cannot give these:
  use 3 needs a start before 59,037 ms, and uses 5 and 6 need one after 59,111 ms. Its frames there ran 46-110 ms;
  a clock that moves at most about one frame's time per frame fits. The exe's rule is unread. Ours steps its clock
  33.3 ms a frame at a steady 30 fps, so it shows the uses 33-267 ms before the PC's slow frames do. That is 14 of
  moving-2's 16 early findings (`r_2_2_i` 2501.0 and 2831.0 carry the same SVG's hashes). The PC's lag is a slow
  frame on the Wine host, not a rule ours misses, so ours is unchanged.

## What Marie does (slice 3)

- `<char>` draws the character's picture at its place, fading the new picture in over `tm` above the previous ones,
  which go when the fade ends. The script carries on.
- `<layer>` keeps a story layer per `id`, drawn in the order it was made: of a `parent`, over the `<cg>` picture; of
  none, over the characters (moving-8: the PC's page records at 0 misordered pages on all 119 game-1 entries). Page
  point `center` is drawn at `position`, scaled by `scale` about it; `position`, `scale` and `opacity` tween over
  `time`. A new layer's centre and position default to `0,0`. `rotate` (degrees, the first number of the vector
  reader `0x655960`) tweens with the others and turns the layer clockwise about `center`, after
  `scale` (layer world `0x6565c0`: Translation(-center) * Scaling * RotationZ * Translation(position)).
- `<cg>` clears the characters, as its `layerclear parent='chara'` expansion does; story layers stay.
- `<layerclear>` (`0x6586e0`) works in the container its `parent` names (`0x51a750`: `back`, `chara`, `cutin`,
  `front`; any other value, or none, the story layers'). With an `id` it takes the layer of that name there
  (`0x658a30`), and nothing when there is none; without one, every layer there. `time` defaults to 0: at 0 the
  layers go at once (`0x65a810`; bare `0x65a540`), above 0 each leaves through `0x658900`, which reads `mask-src`
  and `wipe-src`. A bare `<layerclear>` therefore leaves the characters and `cutin` layers standing.
- `<layerwait>` holds the script until every running layer and character tween ends (architecture §2.3). This trace
  runs in skip mode, where 54 `<layerwait>` block 0.0-0.2 ms, so normal-pace blocking is still unmeasured.

## How the PC changes a character's picture: the `OL3D` crossfade

Read from `OL3D`'s draw callback in `malie_fabula.exe` (`0x51e250`, chara-fade). An `OL3D` window holds the new
pictures (list at `[obj+0x1c]`) and the old ones (`[obj+0x1c]+0x20`), two capture slots `OL3D_0$` and `OL3D_1$`
(render-target textures), and a progress p (`[obj+0x44]`, 0 to 1). Each frame of a change:

1. R is the union of the old and new pictures' screen rects.
2. `StretchRect` copies R of the current target into both slots: what lies under the characters.
3. The old pictures draw into slot 1, which then draws onto the screen at full alpha. If the old picture has
   `pixelate=true`, the old draws straight onto the screen instead.
4. The new pictures draw into slot 0, which then draws over R with alpha p, or through a rule picture when the
   window has one (`[obj+0x68]`).

The screen shows (1-p) x (under + old) + p x (under + new): a crossfade of the whole area. No character picture is
drawn below full alpha. Where old and new both cover a pixel, the background never shows. Outside a change, the
window draws one side at full alpha.

p is (now - start) / duration in ms, clamped at the end (`0x51eeb0`). A change that starts while one runs ends the
running one first: both start functions (`0x51f2c0`, `0x51f440`) call the finish (`0x51ef80`), which drops the old
list, frees the captures and rule picture, and swaps the new list into the old one. So the second change fades from
the first change's new pictures at full alpha, even when the first was an entrance still at p 0 (chara-fade-2).

### The change through a rule picture (`mask-src`), static read only (script-fixes-29)

Not yet seen on a PC run. With a rule picture, the change's draw (`0x51ed5a`) calls `0x521a20(rule, slot 0, R,
p, 0)`, which calls slot 0 of the rule's vtable (`0x71f384`): `0x5208c0`. With its last argument 0 that calls
`0x512720(slot 0, rule picture, R, p)`; with 1 it would call `0x512ec0`, the scene change's `EFFECT_overlap` draw.
`0x512720` is `0x512ec0`'s sibling (`diff-512720-512ec0.txt` in script-fixes-29's evidence):

- The same TFACTOR byte s: `trunc(|2p - 1| x 255)` of `2p - 1` in single precision, in every colour channel.
- One texture stage where `0x512ec0` has two: the rule's texel m, minus s while `2p - 1 < 0` (`D3DTOP_SUBTRACT`),
  plus s after (`D3DTOP_ADD`). `0x512ec0` takes `255 - m` first and adds s while `2p - 1 < 0`. So the weight is
  w' = `clamp(m - sweep)`, with `sweep` the overlap's signed byte (`scene::sweep`): `255 - w` of the overlap at the
  same p. It is 0 at the start and 1 at the end, and uncovers high rule values first.
- Two draws, as the overlap's: `ZERO`, `INVSRCCOLOR` (the screen times 1 - w'), then `ONE`, `ONE` with stage 1
  `MODULATE` of slot 0 (under plus the new pictures) by w'.

So the screen shows (1 - w') x (under + old) + w' x (under + new) per pixel over R.

What marie draws (script-fixes-30, `scene::Rule`): the three pictures the walks' 79 calls change to are full-picture
and opaque but for one, which has 5,596 of 1,920,000 texels at alpha 225-254. For an opaque new picture the formula is
the old drawn as it stands, then the new by w' over it, so marie uses the overlap's two draws (`Fade` by w', `Sum` of
w' x new) with the sweep negated: they weigh by `255 - a + s` of the slot's alpha a, which gives w' when a is
`255 - m`. A second slot builds that alpha: cleared to opaque white, the mask's red drawn as alpha with alpha blending
leaves `255 - m` in its red, which `RedAsAlpha` with `ReplaceAlpha` then writes into the new picture's slot.

In choice-4's trace, 33 changes follow a char layer with time 0.35 s (one, a `<layerclear>`, 0.5 s). The two
changes without a load stall are linear in the frame's `clock` over the tag's time. Stalled frames do not follow
`clock` yet (chara-fade's fit-all.txt).

## `<charclear>`: a leave

The PC's handler (`0x65ed50`, chara-fade-4) takes `na` (none or empty: every character) and a time from `tm` in ms,
else `time` in seconds, 0.5 s by default. It expands into one `<layerclear parent='chara' id='<na>' ...
time='<t>s'>` per character (`0x65e100`, `0x65d670`), which `OL3D` runs as a change with no new picture: the screen
shows the old at 1 - p. choice-4's one bare `<charclear>` fades its character over 500 ms. Marie keeps the leaving
picture until its time ends, through its own slot, and `<layerwait>` waits for it.

## Not settled

- Draw order among characters (the expansion's third `position` value: `c` 0, `l` 2, `r` 4) and among `cutin` layers.
- The PC's load during a change or leave (marie starts fresh and shows the saved characters at once).

## `<layercamera>` (layer-camera, static read of the reference exe plus one PC trace)

- Dispatch `0x6591f2` -> `0x65a0e0` -> handler `0x657860`. It reads `id`, `type`, `fieldofview`, `position`, `zoom`,
  `rotate`, `time` (the seconds reader `0x655dd0`), `visible`, and `accel`/`transition` (`0x6577b0`, shared with
  `<layer>`). `opacity` and `src`, which 12 of the 101 strings carry, are never read.
- Cameras live in a list (`[0x891184]`, current index `[0x891180]`); `id` picks or makes one and makes it current.
  A new layer takes the current camera (`0x657330` -> `0x6581c0` in the layer handler).
- A camera holds four animators (`+0xc` field of view, default 90 degrees; `+0x34` position xyz; `+0x5c` rotate;
  `+0x84` zoom) of the kind layers use (`0x656af0` sets, `0x6568d0` reads). A set with time above 0 runs from the
  animator's OLD TARGET (not its current value) to the new one; time 0 jumps. Value: curve(t, from, to - from, d),
  t = (now - start) / 1000 clamped to d seconds; start is the first evaluation, held while `[0x88c294]` > 0.
- The default ortho camera (`0x656ca0`, `type` 0) per frame: z = zoom.x, p = position, r = rotate in degrees, all
  at now. Pan correction: p' = from + (p - from) * zE / z per axis, zE the zoom at the position tween's end time.
  World = RotationZ(r) * Translation(p'.x, p'.y, 0); view = LookAtLH from (0,0,-300) to (0,0,0) through that world;
  projection = OrthoLH(800 / z, H / z, 1, 1000), then y flipped. H is 600 when `[0x7e552c]` is 3, else 450.
  So the screen shows an (800 / z) x (H / z) window of the page centred on p', turned by r about its centre:
  the view is the world's inverse, RotationZ(-r) in y-down page units, so r > 0 turns the picture
  counter-clockwise on the display (layer-camera-4, static; no PC run with a turn yet).
  `position='400,300' zoom='1'` is the identity view.
- The `<cg>` macro resets the camera with `<layercamera zoom='1' rotate='0' position='400 300 -300'>` (21 times in
  one trace of `re_10_10_l`).
- Under skip (moving-2, static, read twice; two PC runs, open). Two clocks meet a `<layercamera>`:
  - The animators' clock `0x7e56fc` (`0x50ee10`, read by `0x6568d0` through `0x657330`). The frame loop `0x53e200`
    calls `0x50ef10` once a pass: clock += wall ms since the last pass times 1, times 2 while the skip check `0x5096f0`
    holds, times 4 when `SkipSpeedHigh` (`0x629700`, `[0x88c01c]`) is on too; nothing moves it while `[0x7e56f8]` is set.
    The animator itself holds no skip check.
  - The script tween system. A `<layercamera>` with `time` also builds a tween (`tween_build`, easeOutExpo, the tag's
    length) on one target per run (`0x412b3b0` in l-005, `0x412e130` in l-061). The update `0x642150` sets its now to
    the tween's end while `0x5096f0` holds, so every script tween ends at once under skip.
  - PC runs: `ka_13_13_l` 31177.0 (l-005): the zoom 5 -> 1 tags of 300 ms log on frame 3159; the page's record is frame
    3160, about 16 ms on, and shows zoom 1. `r_3_3_u` 4549.0 (l-061): the 5000 ms zoom's tags log 3,434 ms after the
    page; the picture `8cd230` then narrows 3200 -> 3069 (406 ms), 2744 (748), 2328 (2,040), 1550 (2,096), 1310 (2,728)
    and 1280 px (2,985 ms, wall time of the records). Pages turn 2 to 3 PC frames apart in both, frames 16 ms to 3 s long.
  - So the 300 ms zoom ends within a frame and the 5000 ms one runs about 2.5 to 3 s of wall time, both under the
    skip's page pace. Neither clock above gives both: the animator at x2 needs 150 ms for the first, the tween's skip
    end gives 0 ms for the second. Unread: what the tween's target is, which value the camera draws, and whether
    `0x5096f0` held on l-061's frames 2465-2481 (the proxy's `watch` event logs its inputs).
  - moving-3. The trace's `ms` field is the recorder's scaled `timeGetTime` (`recorder/proxy/src/clock.rs`), not
    `0x7e56fc`, so its x1 rate against the wall says nothing about skip. The camera's view `0x656ca0` reads its
    animators at `0x7e56fc` (`0x657430` passes `0x657330`'s value). `r_3_3_u`'s `8cd230` widths against wall ms
    from the tag: progress 0.24 at 596, 0.45 at 1,080, 0.86 at 2,073, 0.98 at 2,386, 1 at 2,794: a linear 5 s zoom
    on a x2 clock, not easeOutExpo on x1. `ka_13_13_l`: the zoom's tags log at 95,760 ms of wall time, frame 3160
    starts at 95,776, frame 3161 at 95,787, and the page record shows zoom 1 at 95,900. So guess (a), one frame of
    150 ms or more, is refuted. A linear 300 ms zoom on a x2 clock gives about zoom 4.7 on that record. The handler
    `0x657860` calls no skip check (`0x624210`, `0x655dd0`, `0x655960`, `0x65e150`, `0x656af0`, `0x656aa0`,
    `0x6630f0`). The script tween's `end` is `time` x 1000 x 1000 (300 ms gives 300,000), so outside skip it runs
    1,000 times the tag's length. Open: what the script tween's target writes into the camera.
  - The moving pages' `place` faults (moving-1's `class.jsonl`), read from ours' traces
    (`moving-1/o/<entry>/out/trace.jsonl.gz`). With no frame of ours in reach (d 1e9, 18 findings): `3cb18c` (8,
    `ma_13_13_r2` 34076-34077, `re_13_13_p` 35626) under a 5 s `<layercamera>` pan; `6db0bc` and `f2a017`
    (`r_2_2_i` 2882) after 200, 300 and 500 ms ones; `bdd530`, `1ae543` and `36b731` (5, `ma_8_8_c` 15009-15017)
    after 0.5 s `<layer parent='chara'>` moves; white `4cc02a` (3, 3 labels). Near ones: `47b692`
    (`ma_8_8_b` 14932-14933) after a 300 ms camera tween; `0f0991` and `3f4494` (`r_2_2_i2` 2992) after a 200 ms
    zoom and a 200 ms `<layer>` scale. Ours ends each tween at once (pages-9); the PC's records hold the pictures
    between. So the layers' tweens likely share the camera's skip clock. Unchecked on a PC frame: the one with a
    layer move alone (`ma_8_8_c`) settles it.
  - moving-4 measured both. The camera reads its animators on `0x7e56fc`, which runs x2 the wall time under skip,
    and a skipped `<wait>` sets it to the wait's end (`0x50ef80` -> `0x50eee0`). `ka_13_13_l`'s 300 ms zoom ends
    when that clock jumps 508 ms within frame 3208. `r_3_3_u`'s 5 s zoom runs 52 frames (2,241 ms of wall time,
    clock 89,668 to 94,738) with no jump. `ma_8_8_c` reads no animator: `36b731` shows its slide's end on 15009,
    4 frames after the tag. Ours with both rules matches `ka_13_13_l` and `ma_8_8_c` page for page; on `r_3_3_u`
    ours' zoom leads by up to 260 px (4581: 1,280 against 1,540 px wide), its skip spending 111 ms of wall time
    a page against the PC's 86 under Wine. Both lie on one linear zoom on the x2 clock, so ours runs by these rules.
  - White `4cc02a` (`colour:ffffff`) and red `372f24` (`colour:ff0000`) are one cause: the `dead` story SVG's
    animated rects. Every red key (9 labels) is a white key too (11 labels), each at message N's segments and
    N+1's first, with alphas that swing page to page (`ka_10_10_z` 20819: 6 to 24 to 7). Ours' trace at that key plays
    the SVG's `dead` sounds. Both sides sample its animation at different times, as item 3 of moving-3 found for
    the fading SVG.
  - The SVG's clock is wall time, under skip too (moving-5). `0x62f3f0` hands a story SVG `0x6492d0()` =
    `[0x88f6a0]`, which `0x649370` copies from `[0x88f6b4]`. `0x517d06` fills that each frame with `timeGetTime()`
    less the time `0x649310` held it (around loads), plus 66 ms under skip while `[0x88c01c]` or `[0x88f9a0]` is
    set. Hook `svg_time` (PC run `s001`, l-001 from `ka_10_10_z`, `dead` page 20819 in reach, 75 SVGs, 8,379 sets):
    over 2,046 skip frames the clock moved 136,689 ms against the recorder's 136,781, over 1,581 other frames
    18,834 against 18,832. The hold and the lead stayed 0. Each SVG's seconds are that clock less one fixed start.
    So skip's x2 and a skipped wait's jump never reach an SVG. Ours plays it on frame time, the same rule; the
    white and red keys differ by when each side's page samples it (ours' skip pages are slower), not by the clock.
  - What holds the SVG clock (main-36, every caller of `0x649310`): `0x649310(1)` counts a hold up and stores
    `timeGetTime()` at the first; `0x649310(0)` counts it down and adds the held time to `[0x88f6ac]` at the last;
    `0x649370` copies no new time while a hold stands. The holds bracket screen changes only: `0x5094b0`, the switch
    to another screen (it returns before the hold when the screen is already shown; callers `0x53e917` at boot,
    `0x61f72b`, `0x627a11` in the load, `0x64cfb0` a script native to screen `0x12c` or `0x1bd`), `0x61f710` (a
    system `overlap` effect of 300 ms with a screen switch), `0x540770` (a window's message `0x464`) and `0x64aea0`
    (a tag whose argument starts `http://`). No picture or sound load holds it. So within a story run, where no
    screen changes, the SVG clock is wall time, as s001 measured, and ours needs no hold. A load holds it, and ours
    stands a loaded SVG (`StorySvg::stands_at`).
  - The animators' clock `0x7e56fc` (`0x50ef10`, each frame: wall time since the last frame, x2 under skip, x4 with
    `SkipSpeedHigh`) stands while `[0x7e56f8]` is set. Only `0x4fde30` sets it (`0x50ee60`); `0x61eb4c` also clears
    it (`0x50eea0`, in a function that resets the screens; what calls it is unread, harmless: ours' clock never stands). `0x4fde30` holds it around `0x4fdf80` on every 100th message (`[0x7c2f94]` mod 100 = 1; `0x64b56b`
    -> `0x651f20` counts each message), which stores the backlog's jump snapshot (`QJI1`, `0x4fde70`). Ours' frame
    clock never counts that time either, so the rule needs nothing in ours.
  - The step has no cap (`0x50ef10`): wall ms since the last pass (`[0x7e5700]`), times the multiplier the skip
    check gives at that pass. Measured (main-37, PC run `r13f`, `re_13_13_e` 35979-35986, draw list on, so 2,064
    `dl_frame` records at 3 to 10 frames a second): from the first Ctrl hold on, `now` (`0x7e56fc`) moved 37,116 ms
    against 18,558 ms of the frame clock `clock` (`[0x88f6a0]`, the frame's start time): exactly 2.000. Page to page
    it read 1.98 to 2.01 on 27 of 28 steps; the 28th (1.28) straddles the Ctrl press. So every pass under Ctrl
    stepped x2; no pass stepped x1 and the skip check did not flicker. main-36's 0.75 to 1.8x (and 2.7 to 3.1x) were
    a measure's fault: it timed the step by the page record's `drawn_at.t_us`, which the recorder takes up to a
    frame after the pass that stepped the clock, and a frame there lasts 100 to 1,800 ms. On the same run that measure
    reads 0.83 to 3.69. So a clocked PC record must be timed by the animators' clock itself, never by `t_us`.
  - `re_13_13_e`'s pan (main-37, PC run `r13g`, the same run with `tag` events kept): the pan picture `dbe602`'s top
    edge on all 30 PC pages is -276,480 + 1.6384 x (A - A_tag) in 1/256 px, to 1 unit, where A is the page's
    `drawn_at.animators` and A_tag the animators' clock of the frame before the pan's tag (400 page units over
    100,000 ms). Ours (main-36 `r13e`, 397 frames) draws the same line: every frame's top gives an animators' step of
    exactly 1x (37 frames) or 2x (360) its frame time from the same -276,480. So at one animators' time since the
    tag both draw one place; the 27 picture-place findings on that run are where each side's page falls on that
    clock, not the pan. Settled by proof.
- `<layerwait>` (moving-6): `0x659170` sends it to `0x65a160`. With `type='movie'` it waits for a movie. Otherwise,
  with an `id`, it waits for that layer's end (`0x65b920`); without one, for the latest of every layer's end and the
  camera's (`0x657340`: the latest start + duration of the camera's animators). It waits that end less the clock through
  `0x50ed50` -> `0x50ef80`, the `<wait>` call, so a skipped `<layerwait>` sets the animators' clock to that end.
  `0x50ed50`'s other callers: `0x64bbdd` (a tag's `time` in seconds) and `0x64d916` (a native's ms). Ours since
  moving-6: `r_2_2_i` 2883's `6db0bc` and `f2a017` equal the PC's page.
- `re_10_re_10f` 23363 (moving-6, PC run `a080` with `MARIE_RECORDER_ANIMATORS`, skip off on 1,152 of 1,156 reads):
  the bars `bk1`, `bk2` are `<layer src='black'>` with 2 s position tweens (`0,-400` -> `0,-452`). The PC's page shows
  each bar 800x600 page units at the same rect as game-1's skipped page, so it is not a tween's clock. Ours draws them
  800x453.3 with the same centres. Cause: `black` is `data/picture/event/black.svg`, an 800x600 `<svg m:expand>`
  holding one 800x600 `<rect>`. `format::svg::picture` returns only the rect's colour (`Picture::Fill`), and both
  platforms make it `Content::fill`, the whole 960x544 display. The PC draws the rect's 800x600 page units. Not fixed
  yet: the fill needs the rect's size, and where a story layer anchors it (the PC's top edge is the layer's y).
- The window pictures `72b257` and `aac1f3` (moving-6): the PC draws them with vertex alpha 255 and
  `D3DRS_TEXTUREFACTOR` alpha 178, ours with vertex alpha 178 and factor 255. Shown, both are 178 on every paired page
  of `l-052`, `l-067` and `l-080` (1,871). moving-4's and moving-5's `cmp.py` compared the vertex alpha alone: the
  "alpha 77" is 255 - 178 there, not on screen. `page-diff` and `causes.py` already compare the product.
- What reads the animators' clock `0x7e56fc` (moving-5, every call of `0x50ee10` and of `0x657330`, its `jmp`):
  - The `<wait>` timer: `0x50ed80`, `0x50edb0`, `0x50ee60`, `0x50ef80`. Ours ends a skipped wait and moves the
    camera's clock by its rest (camera.rs `hurry`).
  - A character's `OL3D` change: `0x51eeb0`, `0x51f1f0` (its start), `0x522040`, `0x5221c0`. Ours ends a
    character's entrance, change, leave and slide under skip; `ma_8_8_c` equals the PC page for page (moving-4).
  - The animators `0x6568b0` (layers and camera) and the camera's view `0x656b60`, `0x656c00`: the camera runs
    x2 in ours. Ours ends a story layer's tweens under skip (`Story::end_tweens`, pages-5's 25 s fade at its end
    0.3 s after the tag); a layer tween longer than a skipped page that the PC runs at x2 is unmeasured.
  - A layer's picture change: `0x658900` and `0x659db0` set its start `+0x150`; `0x65a160`, `0x65a4b0`,
    `0x65a5a0`, `0x65b920`, `0x657430`, `0x657fc0` read it. Ours ends a change under skip.
  - `0x650150`: a progress over `[+0x274] - [+0x270]` steps, its user unread. Harmless so far: no run differs by it.
  - Not on it: a story SVG (wall time) and a `<shake>` (the tween update), both below.
- A `<shake>` under skip holds the stage at rest, a looping one too (moving-5). Its tweens (`0x5605c0`: `time`,
  `delay`, `transition`) run on the tween update: the frame loop's `0x642440` -> `0x641630` sets the time
  `[0x88f384]` = `timeGetTime()` less the update's start, and `0x642150` sets each tween's now to its end while the
  skip check `0x5096f0` holds. Hook `tweener` (PC run `s005b`, l-005, `ka_13_13_l` 31229-31251): 47 steps under
  skip, the time 28 ms at most, where a pass is 200 ms. So skip's x2 and a skipped wait never matter to a shake.
- A bare `<layer time>` is seconds on the PC (trace of `re_10_10_l`, frame 967: `time='60'` moves the layer on a
  straight line at 0.2959 of its path after 18.32 s, a 60 s tween). These animators never reach `tween_build`.
