#!/usr/bin/env bash
# Writes the NOTICES file a release VPK carries: the licence of every piece of code linked into vita-app's eboot.bin.
#
#   tools/vita-notices.sh OUT
#
# Ours (GPL-3.0, with where its source is), each crates.io package `cargo tree` links for the Vita with its own licence files,
# Rust's standard library, and the C libraries from VitaSDK whose texts sit in tools/notices/. Fails when a linked crate
# ships no licence file.
set -euo pipefail
(($# == 1)) || { sed -n 4,5p "$0" >&2; exit 2; }
cd "$(dirname "$0")/.."
out="$1"
target=armv7-sony-vita-newlibeabihf
source_url="${MARIE_SOURCE_URL:?the release script sets the source URL}"
rule() { printf '\n%s\n%s\n\n' "================================================================================" "$1"; }

crates="$(cargo tree -q -p vita-app --target "$target" -e normal --prefix none -f '{p}|{l}' | grep -v ' (/' |
    sed 's/ (\*)$//' | sort -u)"
manifests="$(cargo metadata -q --format-version 1 --filter-platform "$target" |
    jq -r '.packages[] | "\(.name) v\(.version)|\(.manifest_path)"')"
declare -A first
{
    echo "Marie, a Malie engine for the PS Vita. Copyright its authors. Licensed under the GNU General Public License,"
    echo "version 3 (below). Its complete source code is at $source_url"
    echo
    echo "The symphonia packages are under the Mozilla Public License 2.0: their source is the crates.io package named with"
    echo "each, and the exact versions are in Cargo.lock in Marie's source."
    echo
    echo "This program links the code listed after the licence. Each part is under its own licence, given in full."
    rule "Marie: GNU General Public License, version 3"
    cat LICENSE
    rule "Rust standard library (core, alloc, std): MIT OR Apache-2.0, used under MIT"
    cat tools/notices/rust-std-mit.txt
    while IFS='|' read -r crate licence; do
        manifest="$(grep -F "$crate|" <<<"$manifests" | head -1 | cut -d'|' -f2)"
        [[ -n "$manifest" ]] || { echo "vita-notices: no source for $crate" >&2; exit 1; }
        dir="$(dirname "$manifest")"
        mapfile -t texts < <(find "$dir" -maxdepth 1 -type f \( -iname 'licen[cs]e*' -o -iname 'copying*' \
            -o -iname 'unlicense*' -o -iname 'copyright*' \) | sort)
        ((${#texts[@]})) || { echo "vita-notices: $crate ($licence) ships no licence file in $dir" >&2; exit 1; }
        for text in "${texts[@]}"; do
            rule "$crate: $licence ($(basename "$text"))"
            hash="$(sha256sum <"$text" | cut -c1-16)"
            if [[ -n "${first[$hash]:-}" ]]; then
                echo "The same text as under ${first[$hash]} above."
            else
                first[$hash]="$crate ($(basename "$text"))"
                cat "$text"
            fi
        done
    done <<<"$crates"
    rule "FreeType: the FreeType Project License. Portions of this software are copyright (c) The FreeType Project (www.freetype.org). All rights reserved."
    cat tools/notices/freetype.txt
    rule "Literata and Literata Italic (the story text's fonts): SIL Open Font License, version 1.1"
    cat crates/glyph/fonts/Literata-OFL.txt
    rule "zlib: the zlib licence"
    cat tools/notices/zlib.txt
    rule "bzip2 (libbzip2): BSD-style licence"
    cat tools/notices/bzip2.txt
    rule "libpng: the PNG Reference Library License, version 2"
    cat tools/notices/libpng.txt
    rule "libwebp: BSD-3-Clause, and Google's patent grant"
    cat tools/notices/libwebp.txt tools/notices/libwebp-patents.txt
    rule "newlib (VitaSDK's C library): the licences of its parts"
    cat tools/notices/newlib.txt
    rule "pthread-embedded (VitaSDK's threads)"
    cat tools/notices/pthread-embedded.txt
} >"$out"
