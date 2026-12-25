#!/usr/bin/env python3
# fonts/ の、sans.ttf にない字のフォントを作る。使い方: extras.py 元のTTFのディレクトリ（fonttools が要る）
# 元: google/fonts の NotoSansKR・NotoSansThai・NotoSansHebrew・NotoSansArabic・NotoSansSymbols2 を
#     kr・thai・heb・ar・sym2.ttf という名前で置く。emoji.ttf は mozilla/twemoji-colr v0.7.0 のものをそのまま使う
import sys
from pathlib import Path

from fontTools import subset
from fontTools.ttLib import TTFont
from fontTools.varLib import instancer

SRC = Path(sys.argv[1])
OUT = Path(__file__).parent
DROP = ["BASE", "STAT", "vhea", "vmtx", "VORG", "DSIG", "meta", "FFTM", "prep", "gasp", "cvt ", "fpgm", "MATH", "JSTF"]


def make(src, dst, codes, features=()):
    font = TTFont(SRC / src)
    options = subset.Options()
    options.layout_features = list(features)
    options.layout_scripts = ["*"]
    options.hinting = False
    options.name_IDs = [0, 1, 2, 3, 4, 5, 6, 13, 14]
    options.notdef_outline = True
    options.glyph_names = False
    options.drop_tables += DROP
    subsetter = subset.Subsetter(options)
    subsetter.populate(unicodes=codes)
    subsetter.subset(font)
    font.save(OUT / dst)
    font = TTFont(OUT / dst)
    if "fvar" in font:
        axes = {a.axisTag for a in font["fvar"].axes}
        limits = {"wdth": 100, "wght": (400, 400, 700)}
        font = instancer.instantiateVariableFont(font, {k: v for k, v in limits.items() if k in axes})
        font.save(OUT / dst)


def codes(*ranges):
    return [c for a, b in ranges for c in range(a, b + 1)]


MARKS = ["mark", "mkmk"]
make("kr.ttf", "hangul.ttf", codes((0x1100, 0x1112), (0x1161, 0x1175), (0x11A8, 0x11C2), (0x3131, 0x318E), (0xAC00, 0xD7A3)))
make("thai.ttf", "thai.ttf", codes((0xE01, 0xE5B)), MARKS)
make("heb.ttf", "hebrew.ttf", codes((0x591, 0x5F4), (0x20AA, 0x20AA), (0xFB1D, 0xFB4F)), MARKS)
make("ar.ttf", "arabic.ttf", codes((0x600, 0x6FF), (0x750, 0x77F), (0xFB50, 0xFDFF), (0xFE70, 0xFEFC)), MARKS)
have = set(TTFont(OUT / "sans.ttf").getBestCmap())
symbols = codes((0x2190, 0x23FF), (0x2460, 0x27BF), (0x2900, 0x297F), (0x2B00, 0x2BFF))
make("sym2.ttf", "symbols.ttf", [c for c in symbols if c not in have])
