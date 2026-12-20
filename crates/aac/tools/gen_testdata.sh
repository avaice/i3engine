#!/bin/bash
# テスト用の AAC と、afconvert が復号した PCM を crates/aac/target/testdata/ に作る（macOS）
#   NAME.aac（ADTS）・NAME.m4a・NAME.ref.wav（m4a を afconvert で 16bit に復号したもの）
#   he_*: HE-AAC（SBR・PS）。frag_audio_all・plain.ref.wav: crates/mp4 のテストデータの復号（あれば）
set -euo pipefail
here="$(cd "$(dirname "$0")" && pwd)"
out="$here/../target/testdata"
src="$out/src"
rm -rf "$out"; mkdir -p "$src"
python3 "$here/gen_signals.py" "$src"
enc() { # 名前 原音 ビットレート
    afconvert -f adts -d aac -b "$3" "$src/$2.wav" "$out/$1.aac"
    afconvert -f m4af -d aac -b "$3" "$src/$2.wav" "$out/$1.m4a"
    afconvert -f WAVE -d LEI16 "$out/$1.m4a" "$out/$1.ref.wav"
}
enc music44_st_128 music44_st 128000
enc music48_st_160 music48_st 160000
enc music44_st_48 music44_st 48000
enc music44_mono_64 music44_mono 64000
enc music48_mono_96 music48_mono 96000
enc sweep44_mono_64 sweep44_mono 64000
enc sweep48_mono_48 sweep48_mono 48000
enc sweep44_st_96 sweep44_st 96000
enc sweep48_st_256 sweep48_st 256000
enc noise44_st_32 noise44_st 32000
enc noise44_st_64 noise44_st 64000
afconvert -f adts -d aach -b 64000 "$src/music44_st.wav" "$out/he_music44_st.aac"
afconvert -f m4af -d aach -b 64000 "$src/music44_st.wav" "$out/he_music44_st.m4a"
afconvert -f m4af -d aacp -b 32000 "$src/music44_st.wav" "$out/he2_music44_st.m4a"
afconvert -f WAVE -d LEI16 "$out/he_music44_st.m4a" "$out/he_music44_st.ref.wav"
mp4="$here/../../mp4/target/testdata"
for f in frag_audio_all plain; do
    if [ -f "$mp4/$f.mp4" ]; then afconvert -f WAVE -d LEI16 "$mp4/$f.mp4" "$out/$f.ref.wav"; fi
done
ls -l "$out" | awk 'NR>1 && $1 !~ /^d/ {printf "%10d  %s\n",$5,$9}'
