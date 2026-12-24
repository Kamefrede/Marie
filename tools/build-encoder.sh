#!/usr/bin/env bash
# Builds the converter's own `ffmpeg` and `ffprobe` from pinned sources: static, with only what `crates/install`'s command
# lines use, for 64-bit Linux and Windows.
#
#   tools/build-encoder.sh [linux] [windows]     (both when none is named)
#
# out/encoder/<rust target>/    ffmpeg.gz and ffprobe.gz: what `MARIE_ENCODER=out/encoder` makes the converter's build embed
# out/encoder/source/           FFmpeg's and x264's exact source archives, this script, the configure lines and the
#                               compilers' versions: the GPL's "complete corresponding source". Attach it to a release.
#
# Needs gcc, nasm, make, pkg-config, curl and, for Windows, MinGW-w64 13 or later. MARIE_DOWNLOADS names a folder that may
# hold the archives already. A target already built by this same script is left as it is.
set -euo pipefail
cd "$(dirname "$0")/.."
root="$PWD"
out="$root/out/encoder"
jobs="${JOBS:-6}"

ffmpeg_version=n9.0.2
ffmpeg_archive=ffmpeg-ffmpeg-$ffmpeg_version.tar.gz
ffmpeg_url=https://github.com/FFmpeg/FFmpeg/archive/$ffmpeg_version.tar.gz
ffmpeg_sha256=6e374ed621e48faa40639307dff48ba6fe574a509977956d2cce9669b7cc27e9
x264_ref=b35605ace3ddf7c1a5d67a2eb553f034aef41d55
x264_archive=videolan-x264-$x264_ref.tar.gz
x264_url=https://code.videolan.org/videolan/x264/-/archive/$x264_ref/x264-$x264_ref.tar.gz
x264_sha256=cd71a7515b0e9a012e1ac9b1f8415bebcaf6fc97d4db32286642ac4c0fbe24f9

# The inputs are the game's WebMs. The outputs are MP4 (H.264, AAC), Ogg (the Vorbis track copied) and raw frames.
parts=(
    --enable-protocol=file,pipe
    --enable-demuxer=matroska
    --enable-parser=vp8,vp9,vorbis
    --enable-decoder=vp8,vp9,vorbis
    --enable-filter=lutyuv,scale,format,null,aresample,aformat,anull
    --enable-encoder=libx264,aac,rawvideo
    --enable-muxer=mp4,ogg,rawvideo
)

fetch() {
    local file="$out/source/$1" url="$2" sha256="$3"
    if [[ ! -f "$file" ]]; then
        if [[ -f "${MARIE_DOWNLOADS:-/nonexistent}/$1" ]]; then
            cp "$MARIE_DOWNLOADS/$1" "$file"
        else
            curl -fL --retry 3 -o "$file.part" "$url"
            mv "$file.part" "$file"
        fi
    fi
    echo "$sha256  $file" | sha256sum -c --quiet
}

# Runs a configure line and keeps it for the source folder.
configure() {
    echo "(cd $(basename "$PWD") && $(printf '%q ' "$@"))" >>"$out/source/configure-$name.txt"
    "$@" >configure.log 2>&1 || { tail -20 configure.log >&2; exit 1; }
}

build() {
    name="$1"
    local target cross="" x264_flags=() ffmpeg_flags=() suffix="" ldflags="-static"
    case "$name" in
    linux) target=x86_64-unknown-linux-gnu ;;
    windows)
        target=x86_64-pc-windows-gnu
        cross=x86_64-w64-mingw32-
        suffix=.exe
        # Without a timestamp the same sources give the same bytes.
        ldflags="-static -Wl,--no-insert-timestamp"
        x264_flags=(--host=x86_64-w64-mingw32 --cross-prefix="$cross")
        ffmpeg_flags=(--enable-cross-compile --cross-prefix="$cross" --arch=x86_64 --target-os=mingw32)
        ;;
    *) echo "build-encoder: $name is neither linux nor windows" >&2; exit 2 ;;
    esac
    local stamp
    stamp="$(cat tools/build-encoder.sh <("${cross}gcc" --version) | sha256sum)"
    if [[ -f "$out/$target/stamp" && "$(<"$out/$target/stamp")" == "$stamp" ]]; then
        echo "$target: already built"
        return
    fi

    local work="$out/work-$name"
    rm -rf "$work"
    mkdir -p "$work/x264" "$work/ffmpeg" "$out/$target"
    tar xf "$out/source/$x264_archive" -C "$work/x264" --strip-components=1
    tar xf "$out/source/$ffmpeg_archive" -C "$work/ffmpeg" --strip-components=1
    "${cross}gcc" --version | head -1 >"$out/source/configure-$name.txt"
    nasm --version >>"$out/source/configure-$name.txt"

    # Both sources ask git for their version, and would find this repository's commit.
    export GIT_CEILING_DIRECTORIES="$work"
    echo "$ffmpeg_version" >"$work/ffmpeg/VERSION"
    cd "$work/x264"
    # The path stays relative: FFmpeg's binaries hold their own configure line.
    configure ./configure --prefix=/ --enable-static --disable-cli --disable-opencl --bit-depth=8 --chroma-format=420 \
        --disable-avs --disable-swscale --disable-lavf --disable-ffms --disable-gpac --disable-lsmash "${x264_flags[@]}"
    make -s -j"$jobs" >make.log 2>&1 || { tail -20 make.log >&2; exit 1; }
    make -s install-lib-static DESTDIR="$work/installed" >>make.log

    cd "$work/ffmpeg"
    export PKG_CONFIG_LIBDIR="$work/installed/lib/pkgconfig" PKG_CONFIG_SYSROOT_DIR="$work/installed"
    unset PKG_CONFIG_PATH
    configure ./configure --prefix=/ --disable-everything --disable-autodetect --disable-doc --disable-debug \
        --disable-network --disable-avdevice --disable-ffplay --enable-gpl --enable-libx264 "${parts[@]}" \
        --pkg-config=pkg-config --pkg-config-flags=--static --extra-ldflags="$ldflags" "${ffmpeg_flags[@]}"
    make -s -j"$jobs" ffmpeg"$suffix" ffprobe"$suffix" >make.log 2>&1 || { tail -20 make.log >&2; exit 1; }
    cd "$root"
    local program
    for program in ffmpeg ffprobe; do
        "${cross}strip" "$work/ffmpeg/$program$suffix"
        gzip -9nc "$work/ffmpeg/$program$suffix" >"$out/$target/$program.gz"
        echo "$target/$program: $(stat -c %s "$work/ffmpeg/$program$suffix") bytes, $(stat -c %s "$out/$target/$program.gz") compressed"
    done
    cp "$work/x264/COPYING" "$out/source/x264-COPYING.txt"
    cp "$work/ffmpeg/COPYING.GPLv2" "$work/ffmpeg/COPYING.LGPLv2.1" "$work/ffmpeg/LICENSE.md" "$out/source/"
    rm -rf "$work"
    echo "$stamp" >"$out/$target/stamp"
}

mkdir -p "$out/source"
fetch "$ffmpeg_archive" "$ffmpeg_url" "$ffmpeg_sha256"
fetch "$x264_archive" "$x264_url" "$x264_sha256"
cp tools/build-encoder.sh "$out/source/"
(($#)) || set -- linux windows
for name in "$@"; do (build "$name"); done
