#!/bin/sh
# tc39/test262 の一部を target/testdata/test262 に取ってくる（版は固定）
set -eu
cd "$(dirname "$0")/.."

TEST262=a0d14da652463c0e3f2c8503d0f164a39ba6787d

OUT=target/testdata/test262
if [ ! -d "$OUT/.git" ]; then
  mkdir -p "$OUT"
  git -C "$OUT" init -q
  git -C "$OUT" remote add origin https://github.com/tc39/test262.git
fi
git -C "$OUT" sparse-checkout set --no-cone /harness/ /test/built-ins/ /test/language/ /test/annexB/
git -C "$OUT" fetch -q --depth 1 --filter=blob:none origin "$TEST262"
git -C "$OUT" checkout -q FETCH_HEAD
