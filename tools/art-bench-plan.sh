#!/usr/bin/env bash
# Writes hardware session 1's art-bench plan.txt to standard output.
#
#   tools/art-bench-plan.sh [new] > plan.txt      `new`: only the steps hardware never ran
#
# ux0:data/marie-bench/ must hold data4.dat (from the 18+ patch) and the
# output of `tools bench-prep` for the pictures, the BGM and the movies below (pictures/, audio/, movies/).
set -euo pipefail

archives=r18-patch
bgm=data/bgm/54.ogg
pictures=(data/picture/bg/bg_01a.dzi data/picture/event/01_a.dzi)
decoders=(rust-webp rust-webp-scratch c-webp raw hw-jpeg-q90 hw-jpeg-q95 gpu-bc)

echo "# Hardware session 1: art benchmark plan, written by tools/art-bench-plan.sh."
echo "# Steps in the order that settles most if the session is cut short (docs/hardware-session.md): what hardware never ran"
echo "# first, hw1's repeats after, the likeliest to crash last."
echo "# GXM draw state first: each variant's sceGxmDraw outcome, in seconds, before any step that needs drawing."
echo "draw-probe"
echo "# Row 102, the PC's exact texels: the same tiles in BC1 (today's opaque), BC3 (today's translucent) and swizzled RGBA8,"
echo "# design B's trilinear 1, 2 and 4 layers deep at 960/1600, 120 frames each; then the frame that holds the most picture"
echo "# memory in chapter 1 (frame 20,214, one of the two at 24.4 MiB in picture-softness-6's run: frame-20214.txt, its picture tile quads from marie's"
echo "# draw list) in each format. Pass: rgba8's frame gpu_p99_ms within 33.3 ms with the text page's measured cost added."
echo "# frame-STEP.ppm equal in all three formats (the colours are exact in each), so the RGBA8 swizzle is right."
for format in bc1 bc3 rgba8; do
	for layers in 1 2 4; do
		echo "mips trilinear $layers 120 $format"
	done
	echo "frame frame-20214.txt trilinear $format 120"
done
echo "# Row 102, the exact texels in the background (new): frame-20214.txt drawn in rgba8 at the display's pace, 150 frames"
echo "# alone, then until a picture's level-0 tile files are read from data4.dat, decoded by libwebp on cores 1 and 2 and"
echo "# cut into exact RGBA8 tiles as each tile's sources land (30 s at most); $bgm on a music lane through both. Pass:"
echo "# beside_p99_ms under 50 ms (no frame held a third vblank), beside_vblanks = 2 x beside_frames, 0 underruns, 0 late"
echo "# grains; last_tile_ms is how long a swap to exact texels takes. bg_13a (35 tiles), event 01_a (70)."
for picture in data/picture/bg/bg_13a.dzi data/picture/event/01_a.dzi; do
	echo "exact $archives $picture frame-20214.txt $bgm 150"
done
echo "# Row 17, the character crossfade: a generated full scene, 1 and 3 characters halfway through a crossfade (one capture"
echo "# pass each) against the same characters still, 120 frames each. Pass: 3 fading gpu_p99_ms within 33.3 ms with the"
echo "# text page's measured cost added; the fade's cost is fading minus still at the same count."
for characters in 1 3; do
	echo "crossfade $characters still 120"
	echo "crossfade $characters fading 120"
done

echo "# Row 82, picture filters: the full-screen background plain, through inv and through col, 120 frames each. Pass: each"
echo "# filter's gpu_p99_ms at most 1 ms over plain's (the filter is a few ALU ops per texel)."
for variant in plain inv col; do
	echo "picture $variant 120"
done

echo "# Row 74, the PC's picture softening: today's bilinear, design B (stored box level, trilinear) and design C (five"
echo "# taps in the shader), a full-screen 1600x1200 BC1 picture 1, 2 and 4 layers deep at 960/1600, 120 frames each."
echo "# levels: B's sampler over a red level 0 and a green level 1. Pass: frame-STEP.ppm green near 188 (LOD 0.737)"
echo "# and no other colour, so the hardware reads level 1 where the pack stores it; all red = no level 1 read."
echo "# B passes when its 4-layer gpu_p99_ms stays within 33.3 ms and adds at most 1 ms per layer over bilinear's."
echo "# C passes on the same bound for its taps; between two passing designs, the lower 4-layer gpu_p50_ms wins."
echo "mips levels 1 30"
for variant in bilinear trilinear taps; do
	for layers in 1 2 4; do
		echo "mips $variant $layers 120"
	done
done

echo "# BC1 decode: a generated 256x256 BC1 texture (art_bench::bc1: every ordered endpoint pair of each channel, both"
echo "# modes, every index) drawn 1:1 with point sampling; frame-STEP.ppm's top-left 256x256 is the GPU's decode of"
echo "# each texel. Compare it per texel with install::level's four decoders (texpresso truncates (2a+b)/3, exact rounds"
echo "# it, NVIDIA's interp_5_nv/interp_6_nv, AMD's interp_5_6_amd). Outcomes:"
echo "# - one decoder matches every texel: that is the Vita's rounding. install::level::flat_colour's worst-of-four"
echo "#   error model may keep the Vita's decode alone, and the desktop's texpresso decode matches the Vita only if"
echo "#   texpresso is that decoder;"
echo "# - none matches: the texels that differ give the Vita's own rule, which joins flat_colour's decoders;"
echo "# - three-colour index 3 not black: the transparent texel's alpha is not 0 in this blend, so the packs' BC1"
echo "#   tiles must avoid that mode (texpresso never writes it for opaque tiles; check it does not)."
echo "bc1 2"

echo "# Rows 46 and 77, the audio thread: CPU ms of one 512-frame mixer grain (11.6 ms of sound) with the decoding that feeds"
echo "# it, $bgm on every lane, 2000 grains each: one music lane, then a track fading under a new one, a voice and four"
echo "# one-shots. Pass: total_mean_ms within 2.9 ms (a quarter of the grain; decoding shares core 1 with loading) and"
echo "# mix_p99_ms within 1.16 ms (a tenth: the mixer thread must answer sceAudioOut every grain); 0 underruns."
echo "grain $archives $bgm music 2000"
echo "grain $archives $bgm full 2000"

[[ "${1:-}" == new ]] && exit 0

echo "# Card reads: positioned reads of each chunk size from data4.dat."
for chunk in 65536 262144 1048576; do
	echo "read data4.dat $chunk 33554432"
done

echo "# Thread placement: cores 0, 1, 2, the system's fourth, all three, any."
for mask in 0x10000 0x20000 0x40000 0x80000 0x70000 0; do
	echo "thread $mask 160"
done

echo "# sceJpeg memory placements on one tile, before the hw-jpeg scene steps need them."
echo "jpeg-probe pictures/bg_01a/0/00.q90.jpg"

echo "# Scene changes: one background and one event picture at levels 0 and 1, each decoder, alone and behind $bgm."
for picture in "${pictures[@]}"; do
	for level in 0 1; do
		for decoder in "${decoders[@]}"; do
			echo "scene $archives $picture $level $decoder"
			echo "scene $archives $picture $level $decoder $bgm"
		done
	done
done

echo "# Movies through SceAvPlayer: with AAC, silent with a silent AAC track, then video only, the likeliest to crash."
echo "movie movies/title1.mp4 10"
echo "movie movies/mv_07.silent-aac.mp4 11"
echo "movie movies/mv_07.mp4 11"

echo "# Audio last: a crash here keeps every step above. symphonia last of all."
echo "audio audio/54.aac sceaudiodec-aac"
echo "audio audio/54.mp3 sceaudiodec-mp3"
echo "audio $bgm symphonia"
