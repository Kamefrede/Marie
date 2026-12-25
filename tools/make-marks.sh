#!/usr/bin/env bash
# Draws crates/engine/marks/marks.rgba, the art of the reader's marks, with ImageMagick. No game file goes in.
#
#
#   tools/make-marks.sh NotoSerif-ExtraCondensedBlack.ttf [OUT]
#
# The font is Noto Serif (SIL Open Font License 1.1), extra condensed and black, from
# https://github.com/notofonts/notofonts.github.io (fonts/NotoSerif/unhinted/ttf).
#
# The cells' places must match the constants in crates/engine/src/marks.rs.
set -euo pipefail
(($# >= 1)) || { sed -n '5,8p' "$0" >&2; exit 2; }
font="$1"
out="${2:-$(dirname "$0")/../crates/engine/marks/marks.rgba}"
tmp=$(mktemp -d "${TMPDIR:-/tmp}/marks.XXXXXX")
trap 'rm -rf "$tmp"' EXIT
s=8
edge='#3a1626'

word() {
    local text="$1" size="$2" gravity="$3" at="$4" name="$5" w=68 h=24
    local place=(-font "$font" -pointsize $((size * s)) -gravity "$gravity")
    magick -size $((w * s * 4 / 3))x$((h * s)) xc:none "${place[@]}" -fill white -annotate "$at" "$text" \
        -resize $((w * s))x$((h * s))! "$tmp/mask.png"
    magick -size $((w * s))x$((4 * s)) xc:'#f7dc7c' \
        -size $((w * s))x$((6 * s)) gradient:'#f7dc7c'-'#e8926a' \
        -size $((w * s))x$((6 * s)) gradient:'#e8926a'-'#d63a68' \
        -size $((w * s))x$((8 * s)) xc:'#d63a68' -append "$tmp/colour.png"
    shade "$w" "$h" "$name"
}

triangle() {
    local w="$1" h="$2"
    magick -size $((w * s))x$((h * s)) xc:none -fill white -draw "scale $s,$s polygon $5" "$tmp/mask.png"
    magick -size $((w * s))x$((h * s)) gradient:"$3"-"$4" "$tmp/colour.png"
    shade "$w" "$h" "$6"
}

shade() {
    local w="$1" h="$2" name="$3"
    magick "$tmp/colour.png" \( "$tmp/mask.png" -alpha extract \) -alpha off -compose CopyOpacity -composite "$tmp/fill.png"
    magick "$tmp/mask.png" -alpha extract -morphology Dilate "Disk:$((s * 7 / 8))" "$tmp/wide.png"
    magick -size $((w * s))x$((h * s)) xc:"$edge" "$tmp/wide.png" -alpha off -compose CopyOpacity -composite "$tmp/edge.png"
    magick "$tmp/wide.png" -blur "0x$s" -evaluate multiply 0.6 "$tmp/soft.png"
    magick -size $((w * s))x$((h * s)) xc:black "$tmp/soft.png" -alpha off -compose CopyOpacity -composite "$tmp/shadow.png"
    magick -size $((w * s))x$((h * s)) xc:none "$tmp/shadow.png" -geometry "+$((s / 2))+$((s / 2))" -compose over -composite \
        "$tmp/edge.png" -geometry +0+0 -composite "$tmp/fill.png" -composite \
        -filter box -resize "${w}x${h}!" "$tmp/$name.png"
}

word 'Auto mode' 17 SouthWest +24+24 auto
word 'Skip mode' 17 SouthEast +16+24 skip
triangle 20 20 '#f6b14c' '#e0486a' '2,9.5 17,2 17,17' left
triangle 20 20 '#f6b14c' '#e0486a' '18,9.5 3,2 3,17' right
triangle 24 16 '#ff1408' '#ffd9a4' '2,2 22,2 12,13.5' down
magick -size $((24 * s))x$((10 * s)) xc:none -draw "scale $s,$s fill #14132a rectangle 1,1 23,9 \
    fill #c4c6c4 rectangle 2,2 22,8 fill #45445e rectangle 3.5,3.5 20.5,6.5" -filter box -resize 24x10! "$tmp/bar.png"
magick "$tmp/auto.png" "$tmp/skip.png" "$tmp/left.png" "$tmp/right.png" "$tmp/down.png" "$tmp/bar.png" \
    -background none -gravity north +append -depth 8 "RGBA:$out"
