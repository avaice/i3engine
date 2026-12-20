#!/bin/sh
# テスト用 MP4 と基準 YUV を target/testdata/ に作る（macOS 専用）
set -e
cd "$(dirname "$0")/.."
mkdir -p target/testdata target/tools
swiftc -O tools/gen_testdata.swift -o target/tools/gen_testdata
target/tools/gen_testdata target/testdata "$@"
