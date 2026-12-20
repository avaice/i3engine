#!/usr/bin/env python3
"""RFC 6386（VP8）の本文から表を抜き出して src/webp/tables.rs を作る
  curl -fsSL https://www.rfc-editor.org/rfc/rfc6386.txt -o target/rfc6386.txt
  python3 tools/vp8-tables.py target/rfc6386.txt
"""
import os
import re
import sys

lines = open(sys.argv[1]).read().split("\n")
# ページの切れ目（フッタとヘッダ）を除く
text = "\n".join(l for l in lines if not re.match(r"^(Bankoski, et al\.|RFC 6386 |\x0c)", l))


def table(start):
    """start で始まる宣言の、初期値の数字の並び"""
    i = text.index(start)
    i = text.index("=", i)
    j = text.index("{", i)
    depth, k = 0, j
    while True:
        if text[k] == "{":
            depth += 1
        elif text[k] == "}":
            depth -= 1
            if depth == 0:
                break
        k += 1
    body = re.sub(r"/\*.*?\*/", "", text[j:k], flags=re.S)
    return [int(x) for x in re.findall(r"\d+", body)]


def nest(values, dims):
    if len(dims) == 1:
        return "[" + ", ".join(map(str, values)) + "]"
    step = len(values) // dims[0]
    return "[" + ", ".join(nest(values[i * step:(i + 1) * step], dims[1:]) for i in range(dims[0])) + "]"


out = ["//! RFC 6386 の表（tools/vp8-tables.py が RFC の本文から作る）\n"]


def emit(comment, name, ty, start, dims):
    values = table(start)
    count = 1
    for d in dims:
        count *= d
    assert len(values) == count, (name, len(values))
    t = ty
    for d in reversed(dims):
        t = f"[{t}; {d}]"
    out.append(f"/// {comment}\npub const {name}: {t} = {nest(values, dims)};\n")


emit("係数の確率を書き換えるかどうかの確率 [種類][帯][文脈][木の節]", "COEFF_UPDATE_PROBS", "u8",
     "const Prob coeff_update_probs [4] [8] [3] [num_dct_tokens-1]", [4, 8, 3, 11])
emit("係数の確率の初期値", "DEFAULT_COEFF_PROBS", "u8",
     "const Prob default_coeff_probs [4] [8] [3] [num_dct_tokens - 1]", [4, 8, 3, 11])
emit("4x4 の予測の種類の確率 [上の種類][左の種類][木の節]", "KF_BMODE_PROBS", "u8",
     "const Prob kf_bmode_prob [num_intra_bmodes] [num_intra_bmodes]\n     [num_intra_bmodes-1] =", [10, 10, 9])
emit("量子化の番号 → DC の刻み", "DC_QLOOKUP", "u8", "static const int dc_qlookup[QINDEX_RANGE]", [128])
emit("量子化の番号 → AC の刻み", "AC_QLOOKUP", "u16", "static const int ac_qlookup[QINDEX_RANGE]", [128])

path = os.path.join(os.path.dirname(__file__), "../src/webp/tables.rs")
open(path, "w").write("\n".join(out))
