#!/bin/sh
# テストデータを jsparse/target/testdata に取得する
set -eu
cd "$(dirname "$0")/.."

# 取得元は結果が変わらないようにコミットで固定する
T262=0e808c74fbec780646434cad17bb22dc52461003 # 構文の正誤（tc39/test262-parser-tests）

OUT=target/testdata
mkdir -p "$OUT/test262-parser-tests"

curl -fsSL "https://github.com/tc39/test262-parser-tests/archive/$T262.tar.gz" \
  | tar -xz -C "$OUT/test262-parser-tests" --strip-components=1
