# libmalie.so: what the Android engine expects from its host and its data

This is a static analysis of the Android APK v1.0.6 of Dies irae ~Amantes amentes~.

Every address below is an **ELF virtual address**. Functions are Thumb, so a call target is the address `| 1`. Exported symbols list the `| 1` form. Auto-named functions are written by their ELF address: `FUN_000bf468` is the function at ELF `0xbf468`. A call site inside a function is a plain ELF address too. Every other note in `research/` follows this convention.

## Summary

- The engine is Light's Malie, built as a `NativeActivity` with `android_native_app_glue`. The library is **not stripped**: 6,375 exported functions keep their names.
- Before the game starts, a **startup gate** at `0xbf468` blocks on Google Play billing, a server version check and a server session. The game never starts unless that gate passes.
- Archives are `LIBP` files encrypted with a **CFI** cipher. CFI is a cheap rotate-and-XOR scheme, not Camellia. The 16-byte key is an ASCII string in `.rodata`. The APK's `assets/data.dat` decrypts and unpacks cleanly with it.
- The PC English `data*.dat` files do **not** decrypt with the APK key. They use another CFI variant with per-title keys (`research/pc-data.md`).
- `exec.dat` in the APK stores text as **Shift-JIS** byte strings, not UTF-16. The engine converts Shift-JIS to UCS-2 for rendering through `ccc\jis2ucs.bin`.
- Movies are **WebM** files: VP8 video, Vorbis audio, parsed with libwebm. The engine uploads Y, U and V planes as three textures, and the upload hardcodes a Y stride of 864. That stride implies movies at most 800 px wide.
- Input arrives as Android key and motion events. Key events are rewritten as Win32 virtual-key messages. DPAD, ENTER, BACK, page keys and A–Z are mapped.
- The logical screen is **1024×600**, the off-screen backbuffer is **1280×720**, and that backbuffer is scaled into the window's visible frame.

## Hashes

| File | SHA-256 |
|---|---|
| APK v1.0.6 | `2c46066365583b7eab01cac3155f0a7e562a74e2c90a1d63efbfac2911266b07` |
| `lib/armeabi-v7a/libmalie.so` (3,796,568 B) | `abe830a29c4847e09b2d497664d2915be934c1cfc9238b7b5ed7f480e3809354` |
| `lib/x86/libmalie.so` (5,170,168 B) | `503f5e595f38fb5b935d4a1549b366dbc7d2b2f22ca202f35b3dcd63cea21250` |
| `assets/data.dat` (14,086,144 B) | `c1630c0caca5c4cf5ca0943c57579638f3ab626e50983e9b8c6fff076c60b4b3` |
| `classes.dex` | `ba65c66a052296bb5ba6caeb11f1bd00d34b742f1315e2971accb6c692481884` |

The manifest gives package `jp.gr.light.dcs.googleplay`, versionCode 10 and versionName 1.0.6. It sets minSdk and targetSdk 15, landscape orientation and `android.app.lib_name=malie`. It declares the `LEANBACK_LAUNCHER` category, so Android TV is a target and the touchscreen is optional. That explains the DPAD support. Permissions are external storage, internet, Wi-Fi and network state, wake lock and `com.android.vending.BILLING`.

## Libraries

The library's `NEEDED` entries are `liblog libandroid libEGL libGLESv2 libz libOpenSLES libstdc++ libm libc libdl`. The STL is statically linked.

**Sound.** The engine's sound layer is a DirectSound emulation (`IDirectSound8_CreateSoundBuffer`, `IDirectSoundBuffer_*`). It mixes every sound buffer in software (`mixingPrimaryBuffer` 0xef514) into one primary buffer. `createEngine` (0xefad8) makes the OpenSL ES engine and an output mix. `playPrimarySoundBuffer` (0xefb54) makes the only audio player: source `SL_DATALOCATOR_ANDROIDSIMPLEBUFFERQUEUE` with 4 buffers and 16-bit stereo PCM at 44.1 kHz, sink the output mix. It primes the queue with four 0x800-byte mixes and registers a refill callback (`bqPlayerCallback` itself is empty). There is no URI or file player.

**Statically bundled libraries:**
- libpng 1.6.23
- libVorbis 1.3.5 with libogg
- libvpx v1.3.0-5587-gf4e0eb1, with only the VP8 decoder (`vpx_codec_vp8_dx`)
- libwebm `mkvparser`
- libwebp decoder
- FreeType
- BoringSSL
- a J2K path (`.j2k` is a recognised image extension)

The library also contains a Win32 and Direct3D 9 shim: `CreateFontIndirect`, `PostMessage`, `GetPrivateProfileString`, `IDirect3DDevice9_*` and `D3DX*`, all implemented over GLES2. The engine code still "thinks" in Win32 and D3D9.

**Java side.** Java never calls native code. Native calls methods of `jp.gr.light.MalieActivity` through JNI for the visible window frame, the external storage folder, the keep-screen flag, Play billing, a serial-code dialog, a server version check and the session cookie. The visible frame drives the surface size (`getWindowRect`, refreshed by a Java thread every second).

**Startup gate.** `FUN_000bf468`, called from the game thread entry `FUN_000bf7ec` just before `MalieSystem_setup2`, waits for Play billing, the SKU list and a server session cookie, then downloads the data archives and reloads them. Each loop retries forever. Purchase checks happen later: `inapp_isOwnedItem` (0xc7aec) compares the SKU names: four route SKUs (one per route prefix `ka`, `ke`, `ma`, `re`) plus `complete`. `MalieSystem_isSupporter` (0xbf0c0) takes MD5 of a 64-character supporter string from the server plus the salt `imxftAcCeBsetdul` and compares it to a 16-byte constant. Its callers are `MalieSystem_SetTag` and the title screen.

## Storage and data paths

Engine paths are Windows-style relative paths such as `.\data\…`, resolved against the current directory (`ANativeActivity->internalDataPath` on Android).

**Archives.** `FUN_000b621c` opens six archives at startup with `createLibFromFile`, in this order:

```
.\data\data5.dat  .\data\data4.dat  .\data\data3.dat  .\data.dat  .\data\data2.dat  .\data\data1.dat
```

The six archive handles sit in a table at ELF `0x537714`, after an "opened" flag at `0x537710`. `FileIn_RegisterClass` (0xb6578) fills it at init. `reloadLib` (0xb6448) calls `closeLibs`, which nulls each slot and frees its archive, then refills the slots one by one. Nothing locks the table. Eight `readAheadThread`s (0xb4af4) pop clusters from a queue and open them through `openCluster` (0xb6500), which reads the slot named by the cluster's top byte. So a reload while reads are queued faults on an empty slot.

For each archive, the engine first tries stream class `LFILE_I`, a plain `LIBP` file. It then tries `CFI`, the encrypted form. It accepts the archive when the first four bytes after decryption are `LIBP`. `CACHE_I` then resolves every `.\data\…` path through the opened archives, using a binary search over each directory level.

**Asset fallback.** `_crypto_fopenEx` (0xb3b0c) does `open(path)` first. When that fails, it calls `openAssets` (0xbd84c), which is `AAssetManager_open` followed by `AAsset_openFileDescriptor`. That is how `.\data.dat` becomes `assets/data.dat`. `FileSys_IsExist` (0xa8eb8) tests a path by opening it, so every miss reaches this fallback: the DZI tile path (0x63bf8) tests each tile's `.webp` before its `.png`, a measured 3,132 failed lookups (2,883 + 249, all kinds) per config screen open. The `.webp` share of those is unsettled: one count gives 3,185 `.webp` probes, a commit message about 1,500 (not measured). Each file found in an archive opens the archive file again (`openLibFile`, 0xb5828), about 1,060 opens per config screen open. The archive classes, `LFILE_I` (0xb5740) and `CFI` (`_crypto_fopenEx`), call only `read`, `lseek` and `close` on the fd, and libmalie.so never calls `fdopen`, `mmap` or `fstat`. Header parsers read field by field: the Ogg page reader at 0xf02dc makes nine reads per page.

**Downloaded archives.** `data1-5.dat` are downloaded files. `request()` (0xc2d34) walks the server's `data[]` list and stores each file under `data/`. It checks each file's size and MD5 and resumes partial downloads.

**Other paths:**
- Scenario: `.\data\system\exec.dat`, loaded by `MalieSystem_setup2` (0x85b0c) and then `MalieSystem_ExecScenario`.
- Configuration: `.\data\system\malie.ini`, read by `MalieSystem_GetProfileString` and `MalieSystem_GetProfileInt`.
- `.\as.ini`, `.\data\system\nameconv.csv`, `.\data\system\systemvoice.csv` and `.\data\system\code.csv`.
- Character-set tables: `.\data\ccc\ucs2jis.bin` and `.\data\ccc\jis2ucs.bin`, read by `ms_initCType`.
- Font: `.\data\font\TsukuGoPro-M.otf`, loaded through FreeType by `initFont` at 0xbff98.
- Media roots: `.\data\movie\`, `.\data\bgm\`, `.\data\se\`, `.\data\voice\`, `.\data\env\` and `.\data\picture\{bg,chara,face,event,mask,effect}\`.
- Saves: `savedata/save%03d.dat`, `system.dat`, `read.dat` and `global.dat`.
- Unused paths: `/sdcard/malie/data/` (`ms_getDataPath`) has no callers. `savedata0:` appears inside the `CACHE` code, which looks like a leftover from a Vita or PS4 build of the engine.

## Archive and encryption format

### LIBP container

All integers are little-endian.

```
0x00  char  magic[4] = "LIBP"
0x04  u32   entry_count
0x08  u32   offset_count
0x0C  u32   0
0x10  entry[entry_count], each 0x20 bytes:
        0x00 char  name[0x16]   NUL-padded ASCII, sorted case-insensitively within a directory
        0x16 u16   is_file      0 = directory, nonzero = file
        0x18 u32   dir: first child index / file: index into offset table
        0x1C u32   dir: child count       / file: size in bytes
then  u32 offset[offset_count]             file start, in 0x800-byte sectors
```

The index length is `0x10 + 0x20*entry_count + 4*offset_count`. Let `index_sectors = ceil(index_len / 0x800)`. A file then starts at byte `(offset[i] + index_sectors) * 0x800`.

Entry 0 is the root, with an empty name. That makes the file name limit 21 characters plus a NUL. The PC archives use the same record (`research/pc-data.md`, "Archive format and keys") and do hold 21-character names.

The PC archives use 1 KiB offset units and a 0x400-aligned data start. The APK engine uses 0x800-byte sectors (`createLibFromFile`, `getLibSector`, `loadSectors`). A plain `LIBP` file is also accepted through `LFILE_I`, so the archives can be unencrypted.

### CFI cipher

The cipher is in `_crypto_fopenEx` 0xb3b0c, `_func0001` to `_func0006` (0xb3c10 to 0xb3e16), the block decrypt `FUN_000b3a5c` and the block encrypt `FUN_000b39c4`. It works on 16-byte blocks, keyed by the block's file offset `p`. In `p`, the asset offset is already subtracted.

```
k[0..3]  = key as four little-endian u32
r        = ((p >> 4) & 15) + 16
t        = T[(p >> 4) & 31]
T        = {1,2,3,4,5,6,7,9,10,11,12,13,14,15,17,18,19,20,21,22,23,25,26,27,28,29,30,31,4,12,20,28}
plain[0] = rotr(k0, t) ^ rotl(c0, r)
plain[1] = rotl(k1, t) ^ rotr(c1, r)
plain[2] = rotr(k2, t) ^ rotl(c2, r)
plain[3] = rotl(k3, t) ^ rotr(c3, r)
```

- **Key:** the 16 ASCII bytes `ap+s)4u86wzj(uaz`, at ELF `.rodata` 0x32e0af. `_func0001` passes it to `_crypto_fopenEx`.
- **Rotation table `T`:** at ELF 0x3399ac.
- **Weakness:** the cipher is a plain XOR keystream. Zero plaintext leaks the key directly, and the key is visible at `assets/data.dat` offset 0x74.
- **Not Camellia:** none of the Camellia tables known for Malie decrypts this file, including the Dies irae one.
- **PC data:** the PC archives use a different CFI variant, with a byte-XOR step and a per-title rotate key (`research/pc-data.md`, "Archive format and keys"). The APK key does not decrypt them.

## What `assets/data.dat` contains

The file is CFI-encrypted `LIBP` with 60 entries. It is the bootstrap bundle the app needs before any download. The game text is not reproduced here.

- `data\ccc\jis2ucs.bin` and `ucs2jis.bin`, 128 KiB each: Shift-JIS↔UCS-2 tables.
- `data\font\tsukugopro-m.otf`, 4.47 MB: an OpenType CFF font (`OTTO`).
- `data\screen\messagebox\*`: buy, error, progress and yes/no dialogs as SVG and PNG.
- `data\screen\title\*`: the title SVG, PNG and DZI tile sets with `.webp` tiles.
- `data\system\code.csv`: a Shift-JIS character remap table.
- `data\system\malie.ini`, 896 B, Shift-JIS. It sets `TRIAL=true`, `Prologue=501`, `FontSize=20` and the character codes, plus `[SOUNDDEFAULTVOLUME]`. It has **no** `ScreenWidth` or `ScreenHeight` keys and no `Mpeg1VideoDecoder`.
- `data\system\exec.dat`, 8,126,168 B: the compiled scenario. The bootstrap therefore carries the full scenario bytecode, while art, voice and movies arrive in the downloaded archives.

## Text encoding the engine expects

**Shift-JIS, not UTF-16.** In the APK's `exec.dat`, Japanese punctuation appears tens of thousands of times as Shift-JIS bytes and almost never as UTF-16LE. Script identifiers (`MALIE…`, `v_ka…`) are plain ASCII.

The engine side matches. `ms_initCType` loads the two `ccc` tables, and `convSJIS2UCS2` (0xa89a0) and `convUCS2SJIS` (0xa8974) wrap them. `string_utf8tosjis` (0xc5908) and `string_sjistoutf8` exist, along with `sjis_jis` and `jis_sjis`. `malie.ini` and `code.csv` are Shift-JIS too.

The PC `exec.dat` stores text as UTF-16LE instead (`research/pc-data.md`).

## Movie playback

**Path lookup.** `MalieSystem_GetMoviePath` (0x98b3c) tries `.\data\movie\<name>` first. It then tries the product default folders and the `[…]` content paths from `as.ini`. The probe at 0x987ac tries `svg`, `png` and `webm` on `.\data\movie\<name>`. The probe at 0x98814 tries only `webm` on the other folders. Neither probes `j2k` (`research/movie-backend.md`).

**Container.** WebM. `WebmPlayer::vpxThread` (0xb0e30) opens the file through `StreamIO_Open` (archive-aware), wraps it in `MkvStream`, then parses it with `mkvparser::EBMLHeader` and `mkvparser::Segment`.

**Video.** VP8 only:
- `vpxStart` (0xaf99c) calls `vpx_codec_dec_init_ver(…, vpx_codec_vp8_dx_algo, …)`.
- `vpxDecode` (0xafa38) calls `vpx_codec_decode`, then `vpx_codec_get_frame`, then `YUVTexture::updateTexture`.
- `YUVTexture::init` (0x10c31c) hardcodes the texture widths: **864** for Y and 432 for U and V. Heights come from the track.
- `updateTexture` (0x10c36c) uploads `img->planes[0..2]` with `glTexSubImage2D(GL_LUMINANCE)` and ignores `img->stride`. It works only when libvpx's stride equals 864, which is the aligned width plus a 2×32 border. So **movies must be at most 800 px wide**, after rounding up to a multiple of 16.
- The fragment shader in `YUVShader` does the YUV→RGB conversion.

**Audio.** Vorbis inside the WebM. `createSoundBuffer(16-bit, channels, 44100)` feeds OpenSL ES. There are three threads: stream, audio and video.

**Alpha movies.** `Movie3DLayer_setType(1)` is set when the SVG `type` option equals `mask`. The layer then draws the frame's right half as alpha and the left half as colour, so alpha movies are side-by-side, double width. See `FUN_0007a84c`.

**Layout.** A movie is a `Movie3DLayer` (class `MOVIE3D`) whose destination rectangle comes from an SVG `<m:movie x y width height loop type>` element (`SVGMMovieLayer_CreateFromSVGMMovie` 0xf50a0). There are two layouts:
- **Scenario background movies.** The tag handler `FUN_0009e888`, called from `MalieSystem_SetTag`, uses the hardcoded template `<layer id="bg" parent="back" src="<param src-type='movie' src='%s' width='1024' height='600' loop='%s' noreg='true'>">`. This template is the "1024×600 movie layer".
- **Full-screen movies** from the movie gallery and `.webm` system movies. `SVG_CreateFromMovie2` (0xf229c) builds an SVG at screen size with `<m:movie x='0' y='(600-h)/2' width=w height=h>`. That letterboxes the movie vertically in the 600-pixel-high screen.

## Transition masks
The Android engine draws the script's `<cg … mask='<name>'>` transitions in code and never reads `picture/mask/*.png`.

- **Named masks.** `loadAlphaMask` (0x6d6c4) logs `i mask <name>` and compares the name, case-insensitively, against `center1`–`center8`, `cross`, `crossl`, `lrp`, `mask1`–`mask8`, `mask05`, `dan5`–`dan8`, `rotate1`, `rotate2` and `wo`. Each one builds its alpha mesh from the screen size.
- **Image masks.** Only four names are images: `uzu`, `moya`, `nami` and `noise`, preloaded by `pspLoadAlphaMaskImages` (0x6e26c). Their path comes from `MalieSystem_GetMaskPath` (0x98b08), a stub that returns 0 with an empty path. So the four `System_LoadDIB` calls return NULL at boot. No script names them.
- **Short aliases.** `pspLoadAlphaMaskImages` also maps PSP-era names to the table: `c1`→`center1`, `m1`→`mask1`, `d5`→`dan5`, `r1`→`rotate1`, `door1`→`center5`, `down`→`mask3`, `eye1`→`center7` and others.
- **EffectScreen path.** `System_TakeScreen` loads a mask image through `EffectScreen_LoadMask` only when `MalieSystem_GetMaskPath` returns non-zero, so never.
- **Script use.** The 18+ script, with the Amantes amentes extras spliced in, names 20 of the table's masks. `cross` appears twice, both in `r_2_2_l`, and logs `i mask cross` with no file load. Seven names are typos the table lacks: `masuk7`, `mask03`, `masi4`, `cennter1`, `mack1`, `mack4` and `mask`. The PC data has no file by those names either.

### Unknown mask names

Both engines draw a plain crossfade for a mask name they cannot resolve.

- **Android.** `<cg … mask=…>` reaches the overlap effect's message 0x464 handler (0x6c2e8). The handler clears the global mask name at 0x39f9b4, then calls `loadAlphaMask`. For an unknown name, the alias map built by `pspLoadAlphaMaskImages` has no entry, every `stricmp` fails, and the image-mask map lookup (0x6dcd4) misses. `loadAlphaMask` then returns 0, so the handler skips the `strcpy` and the global name stays empty. `effect_OnDraw` tests that name at 0x6c1f4. When it is empty, the draw is a plain alpha fade by `1 - progress`, not `X_DrawAlphaMask_Inv`. The alias map holds no typo.
- **PC 18+ exe (`malie_fabula.exe`, VAs).** The overlap effect's init (0x5469d0) resolves the name through 0x64a0d0. That function tries `data\picture\mask\<name>` with five extensions (0x64a440), then two more search roots, and has no fallback. A miss leaves the path empty, and the resource loader 0x5345c0 returns NULL. The draw at 0x546880 takes its plain-fade branch (0x546970) whenever the mask resource is NULL or lost. The exe holds no string for any of the typos.
- **Sites.** The 10 tags across 9 labels: `masuk7` in `r_0_1_pro`, `mask03` in `r_we_r_we_a`, `masi4` in `r_ver_tr00`, `cennter1` in `r_ver_tr08`, `mack1` in `ka_9_ka_9a` and `ke_9_ke_9a`, `mack4` in `ke_13_ke_13n`, and `mask` twice in `ma_9_9_h` and once in `re_10_10_l`.

The one greyscale PNG in the data, `picture/mask/cross.png` (`data4`, 800×600, 8-bit, colour type 0), is therefore never decoded, although `PNG_new_DIB_fromFile` would reject it: colour type 0 returns NULL. Every other mask PNG is colour type 2, 3 or 6 (`research/pc-data.md`, "Images").

## Input

`ms_engine_handle_input` (0x7b108) is the glue's `onInputEvent`. It turns every Android event into a Win32-style message via `PostMessage`.

**Key events.** `AKeyEvent_getAction` 0 or 1 becomes `WM_KEYDOWN` or `WM_KEYUP` (`0x100` or `0x101`), with a virtual-key code:

| Android keycode | VK posted |
|---|---|
| `KEYCODE_BACK` (4) | `VK_ESCAPE` 0x1B |
| `DPAD_UP` (19) / `DOWN` (20) / `LEFT` (21) / `RIGHT` (22) | `VK_UP` 0x26 / `VK_DOWN` 0x28 / `VK_LEFT` 0x25 / `VK_RIGHT` 0x27 |
| `DPAD_CENTER` (23), `ENTER` (66) | `VK_RETURN` 0x0D |
| `PAGE_UP` (92) / `PAGE_DOWN` (93) | `VK_PRIOR` 0x21 / `VK_NEXT` 0x22 |
| `MEDIA_PLAY_PAUSE` (85) | `VK_MEDIA_PLAY_PAUSE` 0xB3 |
| `A`–`Z` (29–54) | `'A'`–`'Z'` 0x41–0x5A |

Mapped keys return 1 (consumed), so BACK does not close the activity. Every other keycode returns 0. Gamepad buttons such as `BUTTON_A` are **not** mapped.

**Motion events.** The engine reads up to 10 pointers. The masked action selects a message from a table:

| Android action | Message posted |
|---|---|
| DOWN, POINTER_DOWN | `WM_LBUTTONDOWN` 0x201 |
| UP, POINTER_UP | `WM_LBUTTONUP` 0x202 |
| MOVE | `WM_MOUSEMOVE` 0x200 |
| CANCEL | 0x20F |

For each pointer, the engine posts `PostMessage(0, msg, pointerId, (x/scale) | (y/scale) << 16)`, where `scale = getScreenScale()` (0xba1a0) equals `visibleFrameWidth / 1280`. Coordinates are therefore in backbuffer pixels. The touch layer then runs `onTouchDown`, `onTouchMove` and `onTouchUp` (0x7ad44, 0x7b010, 0x7aed0) with `Frame3DLayer_HitTest` on up to 10 touch slots.

The `Direct_X_Input_GetInputPad` and `Direct_X_Input_GetDeviceState` stubs are empty.

## Render size and GL surface

**EGL setup.** `initContext` (0xba4cc) calls `eglGetDisplay(EGL_DEFAULT_DISPLAY)` then `eglChooseConfig` with these attributes:
- `EGL_RENDERABLE_TYPE=ES2`
- `EGL_SURFACE_TYPE=WINDOW`
- `R=G=B=8`
- no depth, stencil or alpha

It then creates the context with `EGL_CONTEXT_CLIENT_VERSION=2`. `shareGLContext` gives the engine's load threads a shared context.

**Window surface.** On `APP_CMD_INIT_WINDOW`, `initSurface` (0xba3f4) runs these steps:

1. Reads the visible display frame through JNI.
2. Calls `ANativeWindow_setBuffersGeometry(win, frameW, frameH, WINDOW_FORMAT_RGBX_8888)`.
3. Calls `eglCreateWindowSurface`.
4. Hardcodes three sizes:
   - **screen** (`X_getScreenSize`, which `MalieSystem_GetScreenWidth` and `MalieSystem_GetScreenHeight` return) = **1024×600**, at bss 0x53b914.
   - **backbuffer** (`X_getBackBufferSize`) = **1280×720**, at bss 0x53b904.
   - **window** = `ANativeWindow_getWidth` × `getHeight`, at bss 0x53b90c.

The debug log prints `screenSize`, `windowSize` and `backbufferSize` after `initFramebuffer`. `updateBuffersGeometry` (0xba298) re-applies the geometry when the visible frame changes, checking at most every 100 ms.

**Each frame.** `App_gameUpdate` (0xbf224) runs these steps:

1. Renders the whole layer tree (`Frame3DLayer_renderEx`) into a 1280×720 render-target texture. `FUN_000bf7ec` creates that texture with `IDirect3DDevice9_CreateTexture`, which sets up an FBO.
2. Binds FBO 0.
3. Sets the viewport to the visible frame.
4. Draws the texture as a quad scaled by `frameW/1280`, so the aspect ratio holds when the frame is 16:9.
5. Calls `swapBuffers` (0xba760).

## XML module globals and threads

The XML module keeps its scratch state in one `.bss` block at ELF `0x8f095c`. No word of it is reachable from two threads at once in a way that changes a result.

- **`+0x14`, the id search result.** The visitor at `0x10535c` stores the tag whose `id` matches there and stops the walk. Only two functions clear the word, walk with that visitor and read it back: `XML_FindIDEx` (`0x106580`) and `XMLTag_FindID` (`0x106484`).
- **`XML_FindIDEx` is dead code.** It has no call, no PLT slot, no relocation and no stored address in the library.
- **`XMLTag_FindID` uses the word only without an id hash.** It looks the id up in the document's hash table (`XML + 8`) and walks with the global only when that table is null. `SVGLayer_setXML` (`0x101190`) builds the table with `XML_UpdateIDHash` right after printing `svg set`, before `SVGObject_CreateFromXMLTag`. Every caller of `XMLTag_FindID` passes a tag of an SVG layer's document, so the table always exists. `HashTable_Find` (`0xa9044`) only reads.
- **`+0x4`, `+0x8`, `+0xc`, the text buffer of `XMLTag_GetText` (`0x1060d0`).** Same pattern, and also dead: no caller.
- **`+0x10`, the parser's debug indent.** `XMLTag_AddTag` and `XMLTag_Dump` add and subtract it without a lock. Only the no-op `dummy` printer reads it, so a lost update costs nothing.
- **`+0x18`, the document being parsed.** `XML_CreateFromStreamIO` writes it, and nothing reads it.

Screen SVGs load on one thread. `SVGLayer_loadThread` (`0x7e944`) pushes a load item onto a vector under a mutex and waits in `App_waitEventLoop`, and the single `SVGLayer_loadThreadProc` thread runs the queue.

**A latent sibling: the path data lexer.** `SVGPathSegList_AddData` (`0x103210`) parses a `d` attribute through a global cursor at `0x8f0940` with no lock. `SVGTransformList_CreateFromData` (`0x1020b8`) and the colour and clock parsers hold `enterSVGToken`/`leaveSVGToken` for their lexer at `0x8f0930`. The path lexer is safe only because one thread loads SVGs. `<path>` and `<animateMotion>` reach it, and no shipped screen was seen to call it.

## Engine threads

The engine starts its threads through `pthread_create` and `ms_beginThread` (0xc3744). These are the start routines, as ELF addresses:

| Thread | Created in | Start routine |
|---|---|---|
| Glue (runs `android_main`) | `ANativeActivity_onCreate` | 0x632ac |
| Game thread | `android_main` | 0xbf7ec |
| Scenario load / `system.dat` read | `MalieSystem_ExecScenario` | 0x90724 / 0x90700 |
| Resource load, eight threads (DIB, DZI, sound and text resources) | `ResourceCache_beginLoadThread` | 0xb35ac |
| Archive read-ahead, eight threads | `CacheIn_RegisterClass` | 0xb4af4 |
| SVG load / OL3DLayer load / DZI load | `SVGLayer_initThread` / `OL3DLayer_beginLoadThread` / `DZI_beginLoadThread` | 0x7e490 / 0xa11bc / 0x648bc |
| Sound | `initSound` / `SoundMixer_Open` / `initSoundThraed` | 0xef1cc / 0xf11cc / 0xf1524 |
| Movie / VP8 | `WebmPlayer_init` / `vp8_decoder_create_threads` | 0xb15c8 / 0x2aacbc |
| HTTP | `request` / `request_patch` | 0xc1c70 / 0xc2884 |
| VP8 encoder, unused / unnamed | `vp8cx_create_encoder_threads` / 0x27c420 | 0x2fdda0, 0x2fdd2c / 0x27c360 |

The scenario load thread only loads `exec.dat`. `MalieSystem_SetSystemFunc` registers the script natives, and the game thread runs them.

## Resource flags and the load queue

A resource (`tagResource`) keeps its class record at `+0x10`, its loaded data at `+0x14`, its reference count at `+0x18` and a flag word at `+0x1c`. The class record holds the class name at `+0` and a recursive mutex at `+0x24`. The flags are error (1), loading (2), enabled (4), queued for a load thread (8), kept (0x10) and cancelled (0x100).

`Resource_Restore` is `Resource_RestoreEx(res, 1)` (0xb2828). With no data and loading clear, it sets loading under the class mutex, calls the class's load method and clears 0x10a at the end. When loading is already set, the call with 1 polls the bit every millisecond, printing `Resource_isLoading` each time, and the call with 0, which the load threads make, prints once and returns. Eight load threads take resources from a `std::vector<tagResource*>` at ELF `0x53750c + 0x38`, behind the mutex at `0x53750c`. Each load thread starts at 0xb35ac, a loop that calls `runResourceCache` (0xb3460). The eight read-ahead threads at 0xb4af4 are a separate pool.

The writers of the flag word and their locks, from a sweep of every store to `+0x1c` after an OR or a BIC:

| Writer | Change | Lock in the engine |
|---|---|---|
| `Resource_RestoreEx` | sets 2, sets 1 or 4, clears 0x10a | class mutex |
| `Resource_Lost` (0xb2726) | clears 4 | class mutex |
| `ResourceCache_add` (0xb36f4) | sets 8 | load queue mutex |
| `ResourceCache_cancel` (0xb340c) | sets 0x100 | load queue mutex |
| `Resource_keep` (0xb301c) | sets 0x10 | none |
| `ResourceCashe_clearQueue` (0xb3334) | clears 8 | load queue mutex, after `ResourceCache_endLoadThread` joins the threads |

The three in the middle can race `Resource_RestoreEx`. A stale store brings loading back only when the writer's load saw loading set and a load thread cleared it before the store. The next `Resource_Restore` of that resource then polls for good. The class record keeps its name inline (`TEXTURE`, `TextTex2`), not as a pointer.

**The race is unreachable in the file screens.** Each writer sits next to its own restore on one thread. `ResourceCache_add` checks loading and queued (0xb3712, 0xb371a) just before its load. `Resource_keep`'s callers register a texture, keep it, then restore it (0xa1484 to 0xa14a0). `ResourceCache_cancel` serves the CG screen only (0xe4128).

**The class mutex and the GL context.** Both are recursive, and the engine takes them in both orders. Class mutex, then context: the TEXTURE class's free method (0xca3e4) wraps `IDirect3DTexture9_Release` in `beginContext`, and runs under the class mutex from `Resource_Release` (through 0xb2468 or the class hash table) and from `Resource_RestoreEx` (call site 0xb28ec), when a load finishes for a resource another thread loaded meanwhile. Context, then class mutex: `App_gameUpdate` holds the context through its draw walk, which registers, restores and releases textures (0xb27d8, 0xb2bf2, 0xb2d7e and 0xb2526 lock the TEXTURE class mutex on the render thread with the context held), and `DZI_delete` (0x6475c) and `DZI_optimize` (0x6432c, called from `DZI_update`) release tiles inside `beginContext`. A DZI load thread that loses a restore race frees a texture under the class mutex and then waits for the context.

## Open question

- How the four route SKUs plus `complete` and `TRIAL=true` gate content. `inapp_isOwnedItem` callers and `MalieSystem_SetTag` are the place to start.
