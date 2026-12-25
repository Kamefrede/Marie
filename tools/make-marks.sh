#!/usr/bin/env bash
# Draws crates/engine/marks/marks.rgba, the art of the message window's marks (crates/engine/src/marks.rs), with
# ImageMagick. The shapes are our own: no font and no game file goes in.
#
#   tools/make-marks.sh [OUT]
#
# Four cells of 40x20 display pixels, 42 apart: the tab that hangs from the frame's lower edge as its close button's
# does, then what stands on it for the page wait, auto and the skip.
set -euo pipefail
out="${1:-$(dirname "$0")/../crates/engine/marks/marks.rgba}"
scale=8
light='#e6f1e8' dark='#30414dcc'

# glyph X POINTS...: polygons of the glyph in the cell that starts at X, each with a dark edge
glyph() {
    local x="$1" points
    shift
    for points in "$@"; do
        shapes+=" fill $dark stroke $dark stroke-width 1.8 translate $x,0 polygon $points translate -$x,0"
    done
    for points in "$@"; do
        shapes+=" fill $light stroke none translate $x,0 polygon $points translate -$x,0"
    done
}

shapes="fill #5e519d stroke none polygon 0.5,0 39.5,0 20,19.5"
shapes+=" fill none stroke #252c35 stroke-width 1.4 polyline 0.5,-0.5 20,19 39.5,-0.5"
shapes+=" fill none stroke #ccd6cc stroke-width 0.8 polyline 2.1,-0.5 20,17.4 37.9,-0.5"
glyph 42 "15,3.5 25,3.5 20,10"
glyph 84 "16.5,2 16.5,11.5 24.5,6.75"
glyph 126 "12.8,2.5 12.8,11 19.4,6.75" "20.6,2.5 20.6,11 27.2,6.75"
magick -size $((166 * scale))x$((20 * scale)) xc:none -draw "scale $scale,$scale $shapes" \
    -filter box -resize 166x20! -depth 8 "RGBA:$out"
