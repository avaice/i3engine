#!/bin/sh
# テスト用 MP4 と基準 YUV を testdata/ に作る（macOS 専用）
set -e
cd "$(dirname "$0")/.."
mkdir -p testdata ../../target/tools
swiftc -O tools/gen_testdata.swift -o ../../target/tools/gen_testdata
../../target/tools/gen_testdata testdata "$@"
