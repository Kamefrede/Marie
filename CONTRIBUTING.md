# Contributing to Marie

[docs/engine.md](docs/engine.md) says how Marie is built, [docs/malie.md](docs/malie.md) how light's games store their data.

## Rules

- No game files, game text, screenshots or Sony code in the repository, in issues or in pull requests.
- No spoilers. Name a scene by its script label or message number.
- A change of behaviour comes with a test. Tests use made-up scripts and pictures.
- Say in the commit why, when Marie departs from the PC game on purpose.

## Setup

Rust comes through [rustup](https://rustup.rs): `rust-toolchain.toml` picks the nightly toolchain. On Linux, install a C compiler,
pkg-config and ALSA's headers (`libasound2-dev` on Debian and Ubuntu). For the Vita, install [VitaSDK](https://vitasdk.org) in
`/usr/local/vitasdk`, or set `VITASDK` to its folder. The scripts also need lld and jq.

## On a PC

GAME is a game folder with `data1.dat` to `data4.dat`.

    cargo run -p platform-desktop -- --window GAME          play in a window
    cargo run -p platform-desktop -- GAME/data4.dat OUT 600 run 600 frames without a window, trace and pictures in OUT

`marie --help` lists the other options. The head of `crates/platform-desktop/src/main.rs` explains them.

## Tests and lints

    cargo fmt --all
    cargo test -p res
    cargo clippy -p res

Name each crate you changed. Before a pull request, run both without `-p`. Every lint is an error.
Some text tests skip themselves unless `MARIE_GLYPH_FONT` names the game's font:

    cargo run -p tools -- extract GAME data/font/anticcezannepro.otf font.otf

Tests marked `ignored` need game files and name the variable to set. The Vita's crates have their own command:

    PATH=/usr/local/vitasdk/bin:$PATH cargo clippy -p vita-app -p platform-vita \
      --target armv7-sony-vita-newlibeabihf -Zbuild-std=std,panic_abort -- -D warnings

## The Vita package

    tools/vita-package.sh --vpk        out/lang-check.vpk, a debug build with its own title id
    tools/vita-package.sh --release    out/MARIE0001.vpk, the build players get

[Vita3K](https://vita3k.org) needs a build with `PROFILE=vita3k`. Never ship that build. The run needs Xvfb and unzip:

    PROFILE=vita3k tools/vita-package.sh --release
    MARIE_VITA3K_PLAYER=1 VITA3K_APPRUN=VITA3K MARIE_VITA3K_SEED=SEED \
      tools/vita3k-run.sh RUN out/MARIE0001.vpk MARIE0001 DATA 120

VITA3K is the emulator's program. SEED holds the firmware in `pref/os0`, `pref/vs0` and `pref/sa0`. DATA holds the converter's
`manifest.sha256` and links to its `game.dat` and `packs.dat`. RUN is a new folder for the log and saves. Outside WSL, set
`MARIE_VITA3K_GALLIUM=llvmpipe`. Measure speed on a Vita only.

## Shaders and the font

The Cg sources are in `crates/vita-app/shaders`, with the compiled files beside them. Compile a source again when you change it.

- `quad_v` and `quad_f`: `tools/build-shaders.sh` builds [open-shacccg](https://github.com/frangarcj/open-shacccg) and compiles
  them. It needs CMake and Ninja. `--check` compares with the files in the repository.
- `gfx_*` and `mips_*`: open-shacccg refuses these. `MARIE_LIBSHACCCG=FILE tools/build-shaders-vita3k.sh NAME...` compiles them
  in Vita3K with `libshacccg.suprx` from your own Vita. Set `VITA3K_APPRUN` and `MARIE_VITA3K_SEED` as above.

`crates/glyph/fonts` holds Literata 3.103 from Google Fonts, cut to weight 400 and the optical size of 24 pixels at 220 per inch:

    fonttools varLib.instancer Literata.ttf opsz=7.8545 wght=400 --static -o Literata-24.ttf
    fonttools varLib.instancer Literata-Italic.ttf opsz=7.8545 wght=400 --static -o Literata-Italic-24.ttf

## The converter and a release

A converter for players carries FFmpeg, the licences and the VPK, so build the VPK first. FFmpeg needs nasm, make and curl.
Windows needs MinGW-w64 13 or later and `rustup target add x86_64-pc-windows-gnu`.

1. Set the version in `Cargo.toml` and run `tools/vita-package.sh --release`.
2. `tools/build-converter.sh` writes `target/release/marie-converter`.
3. `tools/build-windows.sh` writes `marie-converter.exe` in `target/x86_64-pc-windows-gnu/release`.
4. Publish both converters with the files in `out/encoder/source`, the source of the FFmpeg they carry.
