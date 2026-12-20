#!/usr/bin/env python3
# 取得したデータから、テストで突き合わせる相手を作る（tools/fetch-testdata.sh から呼ばれる）
#   http/*.expect      生の応答を Python（zlib）で解いた本文
#   inflate/*          圧縮したデータ各種と元データ
#   text/*             日本語のページを各文字コードにしたものと、元の UTF-8
import binascii, os, random, struct, subprocess, sys, zlib

OUT = sys.argv[1]


def write(path, data):
    os.makedirs(os.path.dirname(path), exist_ok=True)
    with open(path, "wb") as f:
        f.write(data)


def read(path):
    with open(path, "rb") as f:
        return f.read()


# ---- HTTP ----


def dechunk(body):
    out, pos = b"", 0
    while True:
        end = body.index(b"\r\n", pos)
        size = int(body[pos:end].split(b";")[0], 16)
        pos = end + 2
        if size == 0:
            return out
        out += body[pos : pos + size]
        pos += size + 2


def http_expect(raw):
    while True:
        head, _, raw = raw.partition(b"\r\n\r\n")
        lines = head.split(b"\r\n")
        if not lines[0].split()[1].startswith(b"1"):
            break
    headers = {}
    for line in lines[1:]:
        name, _, value = line.partition(b":")
        headers[name.strip().lower()] = value.strip().lower()
    body = raw
    if b"chunked" in headers.get(b"transfer-encoding", b""):
        body = dechunk(body)
    elif b"content-length" in headers:
        body = body[: int(headers[b"content-length"])]
    coding = headers.get(b"content-encoding", b"")
    if coding == b"gzip":
        body = zlib.decompress(body, 31)
    elif coding == b"deflate":
        try:
            body = zlib.decompress(body)
        except zlib.error:
            body = zlib.decompress(body, -15)
    return body


for name in sorted(os.listdir(f"{OUT}/http")):
    if name.endswith(".raw"):
        write(f"{OUT}/http/{name[:-4]}.expect", http_expect(read(f"{OUT}/http/{name}")))

# ---- 展開 ----

whatwg = read(f"{OUT}/bench/whatwg.html")
ja = read(f"{OUT}/bench/ja.html")
rnd = random.Random(1)
sources = {
    "empty": b"",
    "one": b"a",
    "short": b"hello, hello, hello, hello!\n",
    "zeros": bytes(1 << 20),
    "random": rnd.randbytes(100_000),
    "html": whatwg[: 3 << 20],
    "ja": ja,
    # 遠い一致（32KB ちょうど手前）と短い繰り返しを混ぜる
    "mixed": b"".join(
        rnd.choice([whatwg[i * 997 % 100_000 :][: rnd.randrange(1, 400)], rnd.randbytes(rnd.randrange(1, 64)), b"ab" * rnd.randrange(1, 200)])
        for i in range(4000)
    ),
}


def deflate(data, level, wbits, strategy=zlib.Z_DEFAULT_STRATEGY, flush_every=0):
    c = zlib.compressobj(level, zlib.DEFLATED, wbits, 9, strategy)
    out = b""
    if flush_every:
        for i in range(0, len(data), flush_every):
            out += c.compress(data[i : i + flush_every]) + c.flush(zlib.Z_SYNC_FLUSH if i // flush_every % 2 else zlib.Z_FULL_FLUSH)
    else:
        out += c.compress(data)
    return out + c.flush()


for name, data in sources.items():
    d = f"{OUT}/inflate"
    write(f"{d}/{name}.bin", data)
    for level in (0, 1, 6, 9):
        write(f"{d}/{name}.l{level}.gz", deflate(data, level, 31))
        write(f"{d}/{name}.l{level}.zz", deflate(data, level, 15))
        write(f"{d}/{name}.l{level}.df", deflate(data, level, -15))
    write(f"{d}/{name}.fixed.gz", deflate(data, 6, 31, zlib.Z_FIXED))
    write(f"{d}/{name}.huffman.zz", deflate(data, 6, 15, zlib.Z_HUFFMAN_ONLY))
    write(f"{d}/{name}.rle.df", deflate(data, 6, -15, zlib.Z_RLE))
    write(f"{d}/{name}.w9.zz", deflate(data, 9, 9))
    write(f"{d}/{name}.flush.gz", deflate(data, 6, 31, flush_every=4096))
    # 付加情報をすべて持つ gzip ヘッダ（FEXTRA, FNAME, FCOMMENT, FHCRC）
    head = b"\x1f\x8b\x08\x1e\0\0\0\0\0\x03" + struct.pack("<H", 5) + b"extra" + b"name\0" + b"comment\0"
    head += struct.pack("<H", binascii.crc32(head) & 0xFFFF)
    tail = struct.pack("<II", binascii.crc32(data), len(data) & 0xFFFFFFFF)
    write(f"{d}/{name}.header.gz", head + deflate(data, 6, -15) + tail)
    # Mac の gzip コマンド
    for level in (1, 9):
        write(f"{d}/{name}.cli{level}.gz", subprocess.run(["gzip", f"-{level}", "-c"], input=data, capture_output=True, check=True).stdout)

# ベンチ用: 実物の HTML を gzip したもの
write(f"{OUT}/bench/whatwg.html.gz", deflate(whatwg, 6, 31))
write(f"{OUT}/bench/ja.html.gz", deflate(ja, 6, 31))

# ---- 文字コード ----

# WHATWG の Shift_JIS は Windows の表（cp932）。EUC-JP と ISO-2022-JP も同じ表を使うので、
# cp932 のバイト列から計算で作る（Python の euc_jp は波ダッシュなどの割り当てが違う）
text = ja.decode("utf-8")
sjis_out, euc_out, jis_out, kept = bytearray(), bytearray(), bytearray(), []
jis_mode = b"B"  # いまの ISO-2022-JP の状態: B=ASCII, $=JIS X 0208
for ch in text:
    try:
        b = ch.encode("cp932")
    except UnicodeEncodeError:
        continue
    if len(b) == 1 and b[0] >= 0x80:
        continue  # 半角カナは ISO-2022-JP で扱いが違うので外す
    if len(b) == 2:
        lead, trail = b
        if lead >= 0xF0:
            continue  # 外字と IBM 拡張は EUC-JP にない
        row = (lead - (0x81 if lead < 0xA0 else 0xC1)) * 2 + (0 if trail < 0x9F else 1)
        cell = trail - (0x40 if trail < 0x7F else 0x41) if trail < 0x9F else trail - 0x9F
        if ch.encode("cp932").decode("cp932") != ch:
            continue
        euc_out += bytes([0xA1 + row, 0xA1 + cell])
        if jis_mode != b"$":
            jis_out += b"\x1b$B"
            jis_mode = b"$"
        jis_out += bytes([0x21 + row, 0x21 + cell])
    else:
        euc_out += b
        if jis_mode != b"B":
            jis_out += b"\x1b(B"
            jis_mode = b"B"
        jis_out += b
    sjis_out += b
    kept.append(ch)
if jis_mode != b"B":
    jis_out += b"\x1b(B"
expect = "".join(kept)
write(f"{OUT}/text/ja.utf8", expect.encode("utf-8"))
write(f"{OUT}/text/ja.sjis", bytes(sjis_out))
write(f"{OUT}/text/ja.euc", bytes(euc_out))
write(f"{OUT}/text/ja.jis", bytes(jis_out))
write(f"{OUT}/text/ja.utf16le", expect.encode("utf-16-le"))
write(f"{OUT}/text/ja.utf16be", expect.encode("utf-16-be"))
# iconv でも同じになることを見ておく（EUC-JP は、iconv だと IBM 拡張の行が外字になるので比べない）
got = subprocess.run(["iconv", "-f", "CP932", "-t", "UTF-8"], input=bytes(sjis_out), capture_output=True)
if got.returncode != 0 or got.stdout != expect.encode("utf-8"):
    print("note: iconv -f CP932 differs from Python", file=sys.stderr)
