#!/bin/sh
# Unicode 17.0.0 の公式ファイルを <フォルダ> に取得する。使い方: tools/fetch_ucd.sh <フォルダ>
set -e
d=${1:?folder}
mkdir -p "$d/emoji" "$d/extracted"
b=https://www.unicode.org/Public/17.0.0
for f in UnicodeData.txt PropList.txt DerivedCoreProperties.txt Scripts.txt ScriptExtensions.txt \
  DerivedNormalizationProps.txt CompositionExclusions.txt CaseFolding.txt SpecialCasing.txt PropertyValueAliases.txt \
  emoji/emoji-data.txt; do
  curl -sfo "$d/$f" "$b/ucd/$f"
done
for f in emoji-sequences.txt emoji-zwj-sequences.txt; do
  curl -sfo "$d/$f" "$b/emoji/$f"
done
