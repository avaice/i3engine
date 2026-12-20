#!/usr/bin/env python3
# src/encoding_gen.rs を作る
#   python3 tools/gen.py   （仕様の index は tools/fetch-testdata.sh で取得しておく）
import json, os

ROOT = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))
SRC = os.path.join(ROOT, "target/testdata/encoding")


def index(name):
    table = {}
    with open(os.path.join(SRC, name)) as f:
        for line in f:
            if line.startswith("#") or not line.strip():
                continue
            pointer, code = line.split("\t")[:2]
            table[int(pointer)] = int(code, 16)
    return table


def array(name, table, start, end, doc):
    # 割り当てのない所は 0
    assert all(0 < c <= 0xFFFF and not 0xD800 <= c <= 0xDFFF for c in table.values())
    cells = [table.get(p, 0) for p in range(start, end)]
    out = [f"/// {doc}", f"pub static {name}: [u16; {len(cells)}] = ["]
    for i in range(0, len(cells), 16):
        out.append("    " + ",".join(f"0x{c:04X}" for c in cells[i : i + 16]) + ",")
    out.append("];")
    return "\n".join(out)


jis0208 = index("index-jis0208.txt")
jis0212 = index("index-jis0212.txt")
w1252 = index("index-windows-1252.txt")

# JIS X 0208 は 8648〜10715 が空（うち 8836〜10715 は Shift_JIS の外字）なので、前後に分けて持つ
MAIN_END, EXT_START, EXT_END = 8648, 10716, 11104
assert not any(MAIN_END <= p < EXT_START or p >= EXT_END for p in jis0208)
JIS0212_START, JIS0212_END = min(jis0212), max(jis0212) + 1
assert all(w1252[p] == 0x80 + p for p in range(32, 128))

with open(os.path.join(SRC, "indexes.json")) as f:
    indexes = json.load(f)


def flat(name, doc, start=0, end=None, plane2=False):
    # null は 0。plane2 なら U+20000 以降を下位 16 ビットだけ持つ（別にビット列を作る）
    cells, bits = [], []
    for c in indexes[name][start:end]:
        c = c or 0
        hi = c > 0xFFFF
        assert not hi or plane2 and c >> 16 == 2
        cells.append(c & 0xFFFF)
        bits.append(hi)
    return cells, bits


def arr(name, cells, doc):
    out = [f"/// {doc}", f"pub static {name}: [u16; {len(cells)}] = ["]
    for i in range(0, len(cells), 16):
        out.append("    " + ",".join(f"0x{c:04X}" for c in cells[i : i + 16]) + ",")
    out.append("];")
    return "\n".join(out)


with open(os.path.join(SRC, "encodings.json")) as f:
    spec = {e["name"].lower(): e["name"] for g in json.load(f) for e in g["encodings"]}
SINGLE = [n for n in indexes if n.startswith(("iso-8859-", "koi8", "windows-", "ibm866", "macintosh", "x-mac")) and n != "windows-1252"]
# ISO-8859-8-I は ISO-8859-8 と同じ表（名前だけ違う）
indexes["iso-8859-8-i"] = indexes["iso-8859-8"]
spec["iso-8859-8-i"] = "ISO-8859-8-I"
SINGLE.append("iso-8859-8-i")
big5, big5_bits = flat("big5", "", plane2=True)
euckr, _ = flat("euc-kr", "")
gb, _ = flat("gb18030", "")
words = [sum(1 << j for j, b in enumerate(big5_bits[i : i + 32]) if b) for i in range(0, len(big5_bits), 32)]
single_out = [
    "/// 1 バイト文字コードの名前（SINGLE_BYTE と同じ順）",
    f"pub static SINGLE_BYTE_NAMES: [&str; {len(SINGLE)}] = [" + ",".join(f'"{spec[n]}"' for n in SINGLE) + "];",
    "",
    "/// 1 バイト文字コードの 0x80〜0xFF → 文字（割り当てなしは 0）",
    f"pub static SINGLE_BYTE: [[u16; 128]; {len(SINGLE)}] = [",
]
for n in SINGLE:
    single_out.append("    [" + ",".join(f"0x{(c or 0):04X}" for c in indexes[n]) + "],")
single_out.append("];")
ranges = indexes["gb18030-ranges"]
big_out = [
    arr("BIG5", big5, "Big5 の番号 → 文字（U+20000 以降は BIG5_PLANE2 が立っていて、下位 16 ビットだけ持つ）"),
    "",
    f"/// BIG5 の番号が U+20000 以降かのビット列",
    f"pub static BIG5_PLANE2: [u32; {len(words)}] = [" + ",".join(f"0x{w:08X}" for w in words) + "];",
    "",
    arr("EUC_KR", euckr, "EUC-KR の番号 → 文字"),
    "",
    arr("GB18030", gb, "GB18030（2 バイト）の番号 → 文字"),
    "",
    f"/// GB18030 の 4 バイトの番号 → 文字の対応の区切り (番号, 文字)",
    f"pub static GB18030_RANGES: [(u32, u32); {len(ranges)}] = [" + ",".join(f"({a},{b})" for a, b in ranges) + "];",
    "",
    *single_out,
]

with open(os.path.join(SRC, "encodings.json")) as f:
    groups = json.load(f)
names, labels = [], []
for group in groups:
    for enc in group["encodings"]:
        for label in enc["labels"]:
            labels.append((label, len(names)))
        names.append(enc["name"])
labels.sort()
text = "".join(label for label, _ in labels)
assert len(text) < 65536 and all(len(label) < 256 for label, _ in labels)

out = [
    "// tools/gen.py が作ったファイル。手で直さない",
    "",
    f"pub const JIS0208_MAIN_END: usize = {MAIN_END};",
    f"pub const JIS0208_EXT_START: usize = {EXT_START};",
    f"pub const JIS0212_START: usize = {JIS0212_START};",
    "",
    array("JIS0208", jis0208, 0, MAIN_END, "JIS X 0208 の番号 → 文字（index-jis0208 の前半）"),
    "",
    array("JIS0208_EXT", jis0208, EXT_START, EXT_END, f"JIS X 0208 の番号 {EXT_START} 以降（IBM 拡張）"),
    "",
    array("JIS0212", jis0212, JIS0212_START, JIS0212_END, f"JIS X 0212 の番号 {JIS0212_START} 以降 → 文字"),
    "",
    array("WINDOWS_1252", w1252, 0, 32, "windows-1252 の 0x80〜0x9F（0xA0 以降はバイトの値がそのまま文字）"),
    "",
    "/// 文字コードの名前（仕様の表の順）",
    f"pub static NAMES: [&str; {len(names)}] = [",
    *[f'    "{name}",' for name in names],
    "];",
    "",
    "/// ラベルを昇順につなげたもの",
    f'pub static LABEL_TEXT: &str = "{text}";',
    "",
    "/// ラベルごとの (LABEL_TEXT 内の位置, 長さ, NAMES の番号)",
    f"pub static LABELS: [(u16, u8, u8); {len(labels)}] = [",
]
pos = 0
row = []
for label, enc in labels:
    row.append(f"({pos},{len(label)},{enc})")
    pos += len(label)
    if len(row) == 12:
        out.append("    " + ",".join(row) + ",")
        row = []
if row:
    out.append("    " + ",".join(row) + ",")
out.append("];")
out.append("")
out.extend(big_out)

with open(os.path.join(ROOT, "src/encoding_gen.rs"), "w") as f:
    f.write("\n".join(out) + "\n")
