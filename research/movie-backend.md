# The engine's movie layer and its WebM player

How the Android `libmalie.so` (v1.0.6) plays movies, from a static read of the library and of the PC movies in `data1.dat`, `data3.dat` and the 18+ `data4.dat`. This is the contract a replacement player must meet.

Addresses are **ELF virtual addresses**, as in `research/libmalie.md`. Exports carry the Thumb bit (`| 1`).

## Short answers

1. **Contract.** The C API has more than the obvious six functions. `Movie3DLayer` calls `WebmPlayer_open(path, loop)`, `_play`, `_stop`, `_update`, `_render(player, dstRect, srcRect)`, `_isComplete`, `_getSize` and `_close`. Two more functions read the engine's private player list and must be replaced too: `Webm_isWaiting` (the main loop skips drawing while it returns 1) and `Webm_getSize` (opens the file to size the full-screen layout). `_update` only sets the movie volume. Frames are uploaded on a decoder thread, not in `_update`. Looping is the `loop` argument of `open`. Completion is polled through `_isComplete`, and the layer sends notify `0x66` when a non-looping movie completes.
2. **Audio volume.** Volume comes from the engine's **movie** track (`MalieSystem_Config_SoundTrack_getVolume(5)`, the `movie` config key) as linear gain `v / 100`, which equals the engine's DirectSound curve.
3. **Alpha movies.** None exist. All 200 movies (109 in `data1`, 90 in `data4`, 1 in `data3`) are 800×600 or 800×450. No SVG or script in `data3` or `data4` uses `<m:movie type="mask">`. The engine's mask path still works with a double-width frame (it splits the frame by the pixel width `_getSize` returns), but nothing exercises it. Every movie fits under 720 lines.
4. **Silent movies.** 32 movies have no audio. The engine never completes a non-looping silent movie, see [Silent movies](#silent-movies).
5. **Scene call.** `MALIE_MOVIE(name, flag)` is a script function that sends message `0xF0` to the `malie` frame layer. Every call in the 18+ `exec.dat` passes flag `0`.

## Evidence

### The `WebmPlayer` C API as the engine uses it

Exported functions (`nm -D`), with their callers from cross-references:

| Function | ELF address | Caller(s) | What it does |
|---|---|---|---|
| `WebmPlayer_open(const char *path, int loop)` | `0xb16a0` | `Movie3DLayer_Open` `0x7a988` | Starts the 8-thread pool once (`WebmPlayer_init` `0xafd1c`), allocates a `0x338`-byte `WebmPlayer`, adds it to a global `std::vector`, queues the demux job. Returns the player or NULL. `loop` comes from layer field `+0x24` (`Movie3DLayer_SetLoop`). |
| `WebmPlayer_play(p)` | `0xafe32` | `Movie3DLayer_Play` | Sets state `+0x48 = 2`. The layer then starts its timer (`Frame3DLayer_SetTimer(layer, 0)`). |
| `WebmPlayer_stop(p)` | `0xafe4e` | `Movie3DLayer_Stop` | Sets state `1`, but only once demux has started (`+0x4c == 3`). |
| `WebmPlayer_update(p)` | `0xafdf0` | layer timer callback `0x7a95c`, and `App_gameUpdate` with `p = NULL` | Calls `WebmPlayer::updateTexture` (`0xaf810`), which despite its name only sets the DirectSound volume from movie track 5. NULL is a no-op. |
| `WebmPlayer_render(p, RECTF *dst, RECTF *src)` | `0xafea4` | layer draw callback `0x7a84c` | Draws two triangles with `YUVShader` under the current world-view-projection matrix (`getWVPTransform`). `dst` is in layer units. `src` is in **movie pixels**, divided by the texture size (864 × height) to get texture coordinates. |
| `WebmPlayer_isComplete(p)` | `0xafe70` | layer timer callback, `Movie3DLayer_isPlay` | True when the stream, video and audio thread flags (`+0x50`, `+0x54`, `+0x58`) are all `2` (finished). |
| `WebmPlayer_getSize(p, int out[2])` | `0xafe00` | layer draw callback | Width and height of the video track (`+0x20`, `+0x24`), or 0×0. |
| `WebmPlayer_close(p)` | `0xb0108` | `Movie3DLayer_Close` | Removes the player from the vector, sets state `4`, drops a reference. The worker threads free it when the last reference goes. |
| `Webm_isWaiting()` | `0xafff8` | `App_UpdateScreen` `0xa5df8`, `MalieSystem_Capture` `0x850b8` | Returns 1 while any open player has decoded no frame yet (`+0x60 == 0`). `App_UpdateScreen` then skips `App_gameUpdate`, and `MalieSystem_Capture` spins on it. |
| `Webm_getSize(path, int out[2])` | `0xafec4` | `SVG_CreateFromMovie` `0xf214c`, `SVG_CreateFromMovie2` `0xf229c` | Parses the WebM header through `StreamIO_Open` and returns the video track size. The SVG builders use it for `<m:movie x='0' y='(600-h)/2' width=w height=h>`. Returns 0 when the file does not parse. |

Unused exports: `WebmPlayer_getFrameIndex`, `_getFrameTime` and `_isRendering` have no callers. `Movie3DLayer_Pause`, `_Seek`, `_GetPlayTime`, `_GetMovieTime` and `_GetState` are empty stubs that return 0, so the engine never pauses, seeks or asks for time.

**When `render` runs versus `update`.** `update` runs from the layer's timer callback on the UI thread, once per timer tick. The same callback then checks completion:

```c
// 0x7a95c, decompiled
WebmPlayer_update(layer->player);
if (layer->loop == 0 && WebmPlayer_isComplete(layer->player))
    Frame3DLayer_SendNotify(layer->owner, layer->id, 0x66, 0);
```

`render` runs from the layer's draw callback inside `Frame3DLayer_renderEx`, on the render thread, under `beginContext`. Both run on the engine's game thread in practice, but they come from different callbacks, so a player must not assume an order.

**Draw callback and the mask type** (`0x7a84c`). The callback sets the layer's blend state and reads `_getSize`. With `type == 0` it renders once, `src = {0, 0, w, h}`. With `type == 1` (`Movie3DLayer_setType`, set when an SVG `type` equals `mask`) it renders twice:

1. `src = {w/2, 0, w, h}` with `SRCBLEND = ZERO`, `DESTBLEND = INVSRCCOLOR`. The right half darkens the background.
2. `src = {0, 0, w/2, h}` with `SRCBLEND = ONE`, `DESTBLEND = ONE`. The left half is added on top.

So a mask movie is a double-width frame with premultiplied colour on the left and its matte on the right. A player needs nothing special: it must accept `src` in movie pixels and honour the D3D blend states the engine already set.

**Threads.** `WebmPlayer_init` starts 8 pool threads. Each open queues four jobs through `FUN_000b0db0`: `vpxThread` (`0xb0e30`, demux with libwebm), `videoThread` (`0xb04b8`), `audioThread` (`0xb0324`) and `streamThread` (`0xb01f0`). The audio thread drives a millisecond clock at `+0x64` from decoded samples. Without audio, `streamThread` advances that clock by wall time. `videoThread` decodes VP8 and calls `YUVTexture::updateTexture` (`0x10c36c`), which calls `glTexSubImage2D` three times under `beginContext`. Every loop calls `pauseUIThread`, which blocks while the app is paused.

**Looping.** When `loop` is set, `vpxThread` restarts the cluster walk and offsets timestamps by the segment duration. Otherwise it waits until both packet queues drain and sets state `1`.

### How frames reach the screen

`YUVTexture::init` (`0x10c31c`) makes three `GL_LUMINANCE` textures: Y at 864 × h, U and V at 432 × h/2. `updateTexture` ignores libvpx's stride, which is why movies must be at most 800 px wide (`research/libmalie.md`). The fragment shader in `.rodata` is:

```glsl
yuv.x = texture2D(SamplerY, otexcoord).r;
yuv.y = texture2D(SamplerU, otexcoord).r - 0.5;
yuv.z = texture2D(SamplerV, otexcoord).r - 0.5;
rgb = mat3(1, 1, 1,  0, -.18732, 1.8556,  1.57481, -.46813, 0) * yuv;
```

Those are **BT.709** coefficients, applied without a 16–235 range expansion.

### Audio volume

`WebmPlayer::updateTexture` (`0xaf810`) computes the DirectSound volume as `2000 * log10(v / 100)` hundredths of a dB, or `-10000` at 0, with `v = MalieSystem_Config_SoundTrack_getVolume(5)` clamped to 0–100. That is linear gain `v / 100`. Track 5 is the `movie` key in `MalieSystem_Config_getValue` (call at `0x8dbd2`, strings `movie` and `moviemute` map to 5). The engine ignores `moviemute`.

### Movie inventory

From `ffprobe` on every extracted WebM:

| Archive | Movies | 800×600 | 800×450 | No audio |
|---|---|---|---|---|
| `data1` | 109 | 83 | 26 | 18 |
| `data3` | 1 (`screen/config/preview.webm`) | 1 | 0 | 0 |
| `data4` | 90 | 90 | 0 | 14 |

All are VP8 at 30 fps with Vorbis at 44.1 kHz stereo when audio exists. Total running time is 69.5 minutes and total size 1,276,705,011 bytes. The longest is `mv_01` at 276 s. No movie is wider than 800, taller than 600, or double-width. Silent movies: `mv_07 mv_09 mv_11 mv_12 mv_204 mv_208 mv_25 mv_29 mv_32 mv_33 mv_35 mv_36 mv_38 mv_39 mv_40 mv_41 mv_54 mv_55` in `data1`, the same list minus `mv_29 mv_33 mv_35 mv_36` in `data4`.

No file in `data3` or `data4` contains `m:movie`. The only `mask` strings are image masks (`mask-src`) and `extra/cg.csv`. The engine builds `<m:movie ... loop='%s'/>` itself (format string in `.rodata`) without a `type`.

### File naming and the path probe

`MalieSystem_GetMoviePath` (`0x98b3c`) tries `.\data\movie\<name>` with `svg`, `png`, `webm` (`FUN_000987ac`), then the product default folders and the `EVENT` content path with `webm` only (`FUN_00098814`). `MalieSystem_GetMoviePath2` (`0x98b14`) tries `.\data\picture\event\<name>.webm`. `j2k` is not probed for movies. Every candidate goes through `FileSys_IsExist`, which sees archive entries.

### Loop flag per caller (PC exe)

`libmalie.so` is not on this machine, so `SVG_CreateFromMovie` `0xf214c` was not read. The PC exe (`malie_fabula.exe`, r18) builds the same
`<m:movie id='movie' x='0' y='%d' ... loop='%s'/>` string at `0x666bd0` (string `0x76b1d0`), writing `true` when its loop argument is
non-zero and an empty string otherwise. It has three callers through `0x665ec0` and `0x665f10`:

| Caller | What it opens | Loop |
|---|---|---|
| `0x638240`, picture loader by extension (`png`, `j2k`, `jpeg`, `bmp`, `jpg`, `ani`, `webm`) | a picture name that resolves to `.webm`, as `<cg src=mv_11>` does | 1, always (`push 0x1` at `0x6383dd`) |
| `0x51d700`, `<param src-type='movie' src= loop=>` | a layer with a movie source | the `loop` attribute equals `true` (`wcscmp` at `0x51d830`) |
| `0x56fca3`, movie playback after an `mpg`/`webm` extension test | the movie mode | 0 |

So a picture that is a movie loops: a `<cg>` movie never holds its last frame, it restarts. Not read: whether the restart is seamless
(the Android `vpxThread` offsets timestamps by the segment duration, which is).

### Silent movies

**The engine never completes a silent movie.** `vpxThread` queues the audio job only when it finds an audio track. Without it, the audio flag `+0x58` stays `0`, and `WebmPlayer_isComplete` requires it to be `2`. So on Android a non-looping silent movie never sends notify `0x66` and `Movie3DLayer_isPlay` stays true. Either those 32 movies only play looped or cancellable (the engine has `<layerwait ... type='movie' cancel='%s'>`), or the Android build has a bug there. How the script ends them (loop, cancel or never) needs a bytecode trace of `MALIE_MOVIE` and `<layerwait>`.

### Observed engine behaviour

Every item below comes from harness scenarios in Vita3K, running the firmware's SceAvPlayer behind the project's own movie backend. None was repeated on hardware. The builds are recorded only as the issue each run belonged to.

- **Stop before play.** The engine calls `WebmPlayer_stop` right after `open`, before `play`. The engine's own player ignores it, because `stop` checks the demux state first. Source: issue #35's movie scenario (`~/.cache/marie/evidence/35/`), fixed in 4f6f645.
- **A failed open hangs the wait.** `Movie3DLayer_isPlay` is `!WebmPlayer_isComplete(player)`, and `isComplete(NULL)` returns 0. So when `open` returns NULL, `<layerwait type='movie'>` never ends. Source: a forced failed open in issue #35's movie scenario.
- **Short movies.** The first label with a short movie is `r_1_1_c` (`title1`, 9.015 s, 270 frames, audio). After the movie, `r_1_1_c` opens its message frame. `r_1_1b_c` reaches the silent `mv_07` only after input. Source: issue #35's movie scenario.
- **Two movies at once.** `ma_13_13_r2` opens `mv_55`, then opens `mv_54` while `mv_55` still plays, within 70 ms. `mv_54` is an SVG image whose source is a movie (`svg set : …\event\mv_54.webm`). Source: run R3 and `movie-overlap.scenario`, issue #127 (`~/.cache/marie/evidence/127/`), merged as ac8c55e.
- **`mv_54` loops.** It opens with `loop 1` and lasts 1.67 s (50 frames, 389,488 bytes). Source: issue #137 (`~/.cache/marie/evidence/137/`).
- **Skip stops movies mid-play.** With skip on, the engine calls `stop` and `close` on a playing movie, with no completion first. Source: a full-suite run of `playthrough-rea-gate` (`~/.cache/marie/evidence/rea-gate-inv/`) and `movie-skip.scenario`.
