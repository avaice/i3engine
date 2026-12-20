#!/bin/bash
# Regenerates MP4 test data into crates/mp4/target/testdata/ (macOS, AVFoundation).
#   plain.mp4, plain_moovfirst.mp4, plain_640x360.mp4  non-fragmented (H.264 + AAC)
#   frag_{init.mp4,seg_NNN.m4s,all.mp4}                HLS-profile fMP4 (A+V)
#   frag_video_*, frag_audio_*                         same, one track per file
#   reference.json                                     AVFoundation view: tracks + per-sample dts/pts/size/sync/sha256
set -euo pipefail
here="$(cd "$(dirname "$0")" && pwd)"
out="$here/../target/testdata"
tmp="$(mktemp -d)"; trap 'rm -rf "$tmp"' EXIT
rm -rf "$out"; mkdir -p "$out"
swiftc -O -suppress-warnings -swift-version 5 "$here/gen_fmp4.swift" -o "$tmp/gen_fmp4"
"$tmp/gen_fmp4" "$out"
find "$out" -name "*.sb-*" -delete
echo "--- $out"
ls -l "$out" | awk 'NR>1{printf "%10d  %s\n",$5,$9}'
