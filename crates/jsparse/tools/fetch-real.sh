#!/bin/sh
# 実物の JS（YouTube の player と desktop 系）を target/testdata/real に取得する。URL は変わるので、HTML から探す
set -eu
cd "$(dirname "$0")/.."

OUT=target/testdata/real
mkdir -p "$OUT"
UA="Mozilla/5.0 (X11; Linux x86_64; rv:120.0) Gecko/20100101 Firefox/120.0"

curl -fsSL -A "$UA" -H "Accept-Language: en-US" https://www.youtube.com/ -o "$OUT/youtube.html"

# base.js と desktop_polymer 系を優先し、その他の desktop/ のスクリプトも取る
grep -oE '/s/(player|desktop)/[A-Za-z0-9_./-]+\.js' "$OUT/youtube.html" | sort -u | while read -r path; do
  name=$(echo "$path" | sed 's|^/s/||; s|/|_|g')
  curl -fsSL -A "$UA" "https://www.youtube.com$path" -o "$OUT/$name" || rm -f "$OUT/$name"
done
rm -f "$OUT/youtube.html"
ls -l "$OUT"
