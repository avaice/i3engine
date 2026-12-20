#!/bin/sh
# テストとベンチのデータを fetch/target/testdata に取得する
set -eu
cd "$(dirname "$0")/.."

# 取得元は結果が変わらないようにコミットで固定する
WPT=8746bafe086e036b5e5be028ac200e4a595ef3d0
HTML5LIB=c5495c539ca8a79c3c5107f5f14010bcff9a35d5
ENCODING=7d2e3e08e11f57ba1b080390b490d53648c6f69c # whatwg/encoding（変換表の元）

OUT=target/testdata
mkdir -p "$OUT/wpt" "$OUT/prescan" "$OUT/encoding" "$OUT/http" "$OUT/bench"

get() { [ -f "$2" ] || curl -fsSL "$1" -o "$2"; }

for path in url/resources/urltestdata.json url/resources/percent-encoding.json \
  encoding/iso-2022-jp-decoder.any.js encoding/textdecoder-utf16-surrogates.any.js \
  encoding/textdecoder-fatal.any.js encoding/resources/encodings.js \
  fetch/data-urls/resources/data-urls.json fetch/data-urls/resources/base64.json \
  mimesniff/mime-types/resources/mime-types.json; do
  get "https://raw.githubusercontent.com/web-platform-tests/wpt/$WPT/$path" "$OUT/wpt/$(basename "$path")"
done

for name in tests1 tests2 test-yahoo-jp; do
  get "https://raw.githubusercontent.com/html5lib/html5lib-tests/$HTML5LIB/encoding/$name.dat" "$OUT/prescan/$name.dat"
done

get "https://raw.githubusercontent.com/whatwg/encoding/$ENCODING/indexes.json" "$OUT/encoding/indexes.json"
for name in encodings.json index-jis0208.txt index-jis0212.txt index-windows-1252.txt; do
  get "https://raw.githubusercontent.com/whatwg/encoding/$ENCODING/$name" "$OUT/encoding/$name"
done

# 実在のサーバーの生の応答（--raw: chunked も gzip も解かない）と、curl が解いた本文。
# 2 回の取得で中身が変わるページもあるので、同じ応答から Python で解いた本文（.expect）も作る
raw() {
  [ -f "$OUT/http/$1.raw" ] || curl -sS --raw -i --http1.1 -H 'Accept-Encoding: gzip, deflate' -A 'Kingy/0.1' "$2" -o "$OUT/http/$1.raw"
  [ -f "$OUT/http/$1.curl" ] || curl -sS --compressed --http1.1 -A 'Kingy/0.1' "$2" -o "$OUT/http/$1.curl"
}
raw example https://example.com/
raw w3 https://www.w3.org/
raw w3-tr https://www.w3.org/TR/
raw wikipedia-ja https://ja.wikipedia.org/wiki/%E6%97%A5%E6%9C%AC
raw iij http://ftp.iij.ad.jp/pub/
raw aozora https://www.aozora.gr.jp/cards/000148/files/789_14547.html
raw redirect http://www.w3.org/
raw whatwg-url https://url.spec.whatwg.org/

# ベンチ用: WHATWG HTML 仕様の単一ページ版と、日本語の大きなページ
get https://html.spec.whatwg.org/ "$OUT/bench/whatwg.html"
get https://ja.wikipedia.org/wiki/%E6%97%A5%E6%9C%AC "$OUT/bench/ja.html"

python3 tools/testdata.py "$OUT"
