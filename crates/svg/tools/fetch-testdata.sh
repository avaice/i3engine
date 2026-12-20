#!/bin/sh
# テストと見比べ用の SVG を svg/target/testdata に取得する
set -eu
cd "$(dirname "$0")/.."

# 取得元は結果が変わらないようにタグで固定する
OOUI=v0.51.2
FEATHER=v4.29.0
MATERIAL=4.0.0
FLAGS=v7.2.3
W3C=20110816

OUT=target/testdata
mkdir -p "$OUT/ooui" "$OUT/feather" "$OUT/material" "$OUT/flags" "$OUT/w3c" "$OUT/logos" "$OUT/css"

get() { [ -s "$2" ] || curl -fsSL -A 'Kingy/0.1' "$1" -o "$2" || echo "取得できない: $1"; }

for name in add alert bell bellOutline bookmark calendar camera check clock close download edit ellipsis eye globe \
  heart help-ltr history home image info language link lock menu search settings star trash userAvatar upload expand \
  collapse logo-Wikipedia logo-Wikimedia-Commons logo-Wikidata logo-MediaWiki logo-CC; do
  get "https://raw.githubusercontent.com/wikimedia/oojs-ui/$OOUI/src/themes/wikimediaui/images/icons/$name.svg" "$OUT/ooui/$name.svg"
done

for name in activity airplay alert-circle archive bell bookmark camera check-circle cloud coffee compass cpu download \
  edit eye feather github globe heart home image link lock mail map-pin menu search settings star trash-2 user wifi zap; do
  get "https://raw.githubusercontent.com/feathericons/feather/$FEATHER/icons/$name.svg" "$OUT/feather/$name.svg"
done

for path in action/home action/search action/settings action/favorite action/delete action/account_circle \
  action/shopping_cart action/info action/lock action/visibility navigation/menu navigation/close navigation/arrow_back \
  navigation/expand_more content/add content/content_copy communication/email image/photo_camera social/share \
  toggle/star av/play_arrow maps/place file/cloud editor/format_bold alert/warning hardware/keyboard; do
  get "https://raw.githubusercontent.com/google/material-design-icons/$MATERIAL/src/$path/materialicons/24px.svg" \
    "$OUT/material/$(basename "$path").svg"
done

for name in jp us gb fr de it br kr cn in ca au mx es se ch za ar tr sa np gr pt; do
  get "https://raw.githubusercontent.com/lipis/flag-icons/$FLAGS/flags/4x3/$name.svg" "$OUT/flags/$name.svg"
done

for name in paths-data-01-t paths-data-02-t paths-data-03-f paths-data-04-t paths-data-05-t paths-data-06-t \
  paths-data-07-t paths-data-08-t paths-data-09-t paths-data-10-t paths-data-12-t paths-data-13-t paths-data-14-t \
  paths-data-15-t paths-data-16-t paths-data-17-f paths-data-18-f paths-data-19-f paths-data-20-f \
  shapes-rect-01-t shapes-rect-02-t shapes-circle-01-t shapes-ellipse-01-t shapes-line-01-t shapes-polygon-01-t \
  shapes-polyline-01-t painting-fill-01-t painting-fill-02-t painting-fill-03-t painting-fill-04-t painting-fill-05-b \
  painting-stroke-01-t painting-stroke-02-t painting-stroke-03-t painting-stroke-04-t painting-stroke-05-t \
  painting-stroke-06-t painting-stroke-07-t painting-stroke-08-t painting-stroke-09-t \
  pservers-grad-01-b pservers-grad-02-b pservers-grad-03-b pservers-grad-04-b pservers-grad-05-b pservers-grad-06-b \
  pservers-grad-07-b pservers-grad-08-b pservers-grad-09-b pservers-grad-10-b pservers-grad-11-b pservers-grad-12-b \
  pservers-grad-13-b pservers-grad-14-b pservers-grad-15-b pservers-grad-16-b pservers-grad-17-b pservers-grad-18-b \
  struct-use-01-t struct-use-03-t struct-use-05-b struct-group-01-t struct-group-02-b struct-symbol-01-b \
  struct-svg-03-f struct-defs-01-t struct-frag-02-t struct-frag-03-t struct-frag-04-t \
  coords-trans-01-b coords-trans-02-t coords-trans-03-t coords-trans-04-t coords-trans-05-t coords-trans-06-t \
  coords-viewattr-01-b coords-viewattr-02-b coords-viewattr-03-b coords-units-01-b coords-units-02-b coords-units-03-b \
  masking-path-01-b masking-path-02-b masking-path-03-b masking-path-04-b masking-path-05-f masking-opacity-01-b \
  styling-css-01-b styling-css-02-b styling-css-03-b styling-css-04-f styling-css-05-b styling-css-06-b \
  styling-inherit-01-b styling-pres-01-t color-prop-01-b color-prop-02-f color-prop-03-t render-groups-01-b \
  render-groups-03-t render-elems-01-t render-elems-02-t render-elems-03-t; do
  get "https://www.w3.org/Graphics/SVG/Test/$W3C/svg/$name.svg" "$OUT/w3c/$name.svg"
done

# ロゴ。Commons のファイル名から本体へ転送してもらう
for name in Wikipedia-logo-v2 Wikimedia-logo Commons-logo Wikidata-logo MediaWiki-2020-icon Python-logo-notext \
  Firefox_logo,_2019 Instagram_logo_2016 Ghostscript_Tiger Rust_programming_language_black_logo \
  Octicons-mark-github 'Google_Chrome_icon_(February_2022)' Git-logo SVG_Logo Tux HTML5_logo_and_wordmark \
  Wiktionary-logo Wikivoyage-Logo-v3-icon Wikibooks-logo Wikiquote-logo; do
  url=$(printf '%s' "$name" | sed 's/,/%2C/g; s/(/%28/g; s/)/%29/g')
  get "https://commons.wikimedia.org/wiki/Special:FilePath/$url.svg" "$OUT/logos/$name.svg"
done
for name in wikipedia-wordmark-en wikipedia-tagline-en wikipedia-wordmark-ja wikipedia-tagline-ja; do
  get "https://en.wikipedia.org/static/images/mobile/copyright/$name.svg" "$OUT/logos/$name.svg"
done

# Wikipedia のページの CSS に data: URL で入っているアイコン
get 'https://en.wikipedia.org/w/load.php?lang=en&modules=skins.vector.icons%7Cskins.vector.styles%7Cext.cite.styles%7Cmediawiki.ui.icon&only=styles&skin=vector-2022' \
  "$OUT/css/vector.css"
python3 -I tools/css-icons.py "$OUT/css/vector.css" "$OUT/css"
while read -r url; do
  name=$(printf '%s' "$url" | sed 's/.*image=\([A-Za-z0-9-]*\).*/\1/')
  get "$url" "$OUT/css/$name.svg"
done <"$OUT/css/urls.txt"
