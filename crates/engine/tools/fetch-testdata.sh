#!/bin/sh
# テストとベンチのデータを engine/target/testdata に取得する
set -eu
cd "$(dirname "$0")/.."

# 取得元は結果が変わらないようにコミットで固定する
HTML5LIB=c5495c539ca8a79c3c5107f5f14010bcff9a35d5 # トークナイザ（html5lib-tests）
WPT=8746bafe086e036b5e5be028ac200e4a595ef3d0      # ツリー構築（html5lib-tests から WPT へ移管された）
CSS=203ce36bffd617db7f118c551e32794561fb273d      # CSS の構文と色（css-parsing-tests）

OUT=target/testdata
mkdir -p "$OUT/tokenizer" "$OUT/tree-construction" "$OUT/spec" "$OUT/css-parsing"

curl -fsSL "https://github.com/SimonSapin/css-parsing-tests/archive/$CSS.tar.gz" \
  | tar -xz -C "$OUT/css-parsing" --strip-components=1

curl -fsSL "https://github.com/html5lib/html5lib-tests/archive/$HTML5LIB.tar.gz" \
  | tar -xz -C "$OUT/tokenizer" --strip-components=2 "html5lib-tests-$HTML5LIB/tokenizer"

for name in adoption01 adoption02 blocks comments01 doctype01 domjs-unsafe entities01 entities02 \
  foreign-fragment html5test-com inbody01 isindex main-element math menuitem-element \
  namespace-sensitivity noscript01 pending-spec-changes-plain-text-unsafe pending-spec-changes \
  plain-text-unsafe processing-instructions quirks01 ruby scriptdata01 scripted_adoption01 \
  scripted_ark scripted_foster01 scripted_webkit01 search-element svg tables01 template \
  tests1 tests2 tests3 tests4 tests5 tests6 tests7 tests8 tests9 tests10 tests11 tests12 tests14 \
  tests15 tests16 tests17 tests18 tests19 tests20 tests21 tests22 tests23 tests24 tests25 tests26 \
  tests_innerHTML_1 tricky01 void-in-phrasing webkit01 webkit02; do
  curl -fsSL "https://raw.githubusercontent.com/web-platform-tests/wpt/$WPT/html/syntax/parsing/resources/$name.dat" \
    -o "$OUT/tree-construction/$name.dat"
done

# ベンチ用: WHATWG HTML 仕様の単一ページ版と、名前付き文字参照の表
[ -f "$OUT/spec/whatwg.html" ] || curl -fsSL https://html.spec.whatwg.org/ -o "$OUT/spec/whatwg.html"
[ -f "$OUT/spec/entities.json" ] || curl -fsSL https://html.spec.whatwg.org/entities.json -o "$OUT/spec/entities.json"
