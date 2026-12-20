#!/bin/sh
# 見本（target/testdata）を描いて、rsvg-convert の出力と並べた一覧を <出力フォルダ>/sheet-*.png に作る
#   tools/compare.sh <出力フォルダ>
set -eu
cd "$(dirname "$0")/.."
OUT=$1
DATA=target/testdata
cargo build -q --release --example png

run() { # 名前 長い辺 列の数 ファイル...
  name=$1 long=$2 columns=$3
  shift 3
  rm -rf "$OUT/$name" "$OUT/$name-ref"
  target/release/examples/png "$OUT/$name" "$long" "$@" >"$OUT/$name.log"
  grep -E '=|ではない|描けない' "$OUT/$name.log" || true
  python3 tools/compare.py "$OUT/sheet-$name.png" "$OUT/$name" "$(dirname "$1")" "$columns" | tail -1
}

mkdir -p "$OUT"
for group in ooui feather material css; do
  run "$group" 64 8 "$DATA/$group"/*.svg
done
run flags 240 4 "$DATA"/flags/*.svg
run logos 240 4 "$DATA"/logos/*.svg
for group in paths shapes painting pservers struct coords masking styling color render; do
  run "w3c-$group" 320 3 "$DATA/w3c/$group"-*.svg
done
