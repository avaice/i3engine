#!/usr/bin/env python3
# ベンチの比較相手: Python に入っている zlib で同じデータを展開・変換する
import os, sys, time, zlib

ROOT = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))


def best(run):
    t = 1e9
    end = time.time() + 1
    while time.time() < end:
        s = time.perf_counter()
        run()
        t = min(t, time.perf_counter() - s)
    return t


print("zlib", zlib.ZLIB_RUNTIME_VERSION)
for name in ("whatwg.html", "ja.html"):
    gz = open(f"{ROOT}/target/testdata/bench/{name}.gz", "rb").read()
    size = len(zlib.decompress(gz, 31))
    print(f"{name}.gz gzip        {size / 1048576 / best(lambda: zlib.decompress(gz, 31)):8.1f} MB/s")
    raw = gz[10:-8]
    print(f"{name}.gz raw deflate {size / 1048576 / best(lambda: zlib.decompress(raw, -15)):8.1f} MB/s")
for name, codec in (("ja.sjis", "cp932"), ("ja.euc", "euc_jp"), ("ja.jis", "iso2022_jp"), ("ja.utf8", "utf-8")):
    data = open(f"{ROOT}/target/testdata/text/{name}", "rb").read()
    print(f"{name} decode + encode utf-8 {len(data) / 1048576 / best(lambda: data.decode(codec, 'replace').encode('utf-8')):8.1f} MB/s")
