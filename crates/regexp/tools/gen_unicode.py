#!/usr/bin/env python3
# src/tables.rs と src/emoji.rs を生成する (Unicode 17.0.0 の公式ファイルのみを使う)。
#   tools/fetch_ucd.sh <フォルダ> && python3 -I tools/gen_unicode.py <フォルダ> src
import re
import sys
from collections import defaultdict

ucd = sys.argv[1]
outdir = sys.argv[2]


def read(name):
    return open(f"{ucd}/{name}", encoding="utf-8").read()


def fields(name):
    for line in read(name).splitlines():
        line = line.split("#")[0].strip()
        if line:
            yield [f.strip() for f in line.split(";")]


def cprange(s):
    a, _, b = s.partition("..")
    return int(a, 16), int(b or a, 16)


def norm(v):
    out = []
    for a, b in sorted(v):
        if out and a <= out[-1][1] + 1:
            out[-1][1] = max(out[-1][1], b)
        else:
            out.append([a, b])
    return [tuple(x) for x in out]


def complement(r):
    out, nxt = [], 0
    for a, b in r:
        if a > nxt:
            out.append((nxt, a - 1))
        nxt = b + 1
    if nxt <= 0x10FFFF:
        out.append((nxt, 0x10FFFF))
    return out


def varint(out, v):
    while True:
        b = v & 0x7F
        v >>= 7
        if v == 0:
            out.append(b)
            return
        out.append(b | 0x80)


# ---- UnicodeData ----
gc_of = {}  # cp -> gc (範囲は展開しない: 区間で持つ)
gc_ranges = defaultdict(list)
mirrored = []
upper_simple = {}
first = None
for f in fields("UnicodeData.txt"):
    cp = int(f[0], 16)
    if f[1].endswith(", First>"):
        first = cp
        continue
    lo = first if f[1].endswith(", Last>") else cp
    first = None
    gc_ranges[f[2]].append((lo, cp))
    if f[9] == "Y":
        mirrored.append((lo, cp))
    if f[12]:
        upper_simple[cp] = int(f[12], 16)

GC = [
    ("Lu", "Uppercase_Letter"), ("Ll", "Lowercase_Letter"), ("Lt", "Titlecase_Letter"),
    ("Lm", "Modifier_Letter"), ("Lo", "Other_Letter"), ("Mn", "Nonspacing_Mark"),
    ("Mc", "Spacing_Mark"), ("Me", "Enclosing_Mark"), ("Nd", "Decimal_Number"),
    ("Nl", "Letter_Number"), ("No", "Other_Number"), ("Pc", "Connector_Punctuation"),
    ("Pd", "Dash_Punctuation"), ("Ps", "Open_Punctuation"), ("Pe", "Close_Punctuation"),
    ("Pi", "Initial_Punctuation"), ("Pf", "Final_Punctuation"), ("Po", "Other_Punctuation"),
    ("Sm", "Math_Symbol"), ("Sc", "Currency_Symbol"), ("Sk", "Modifier_Symbol"),
    ("So", "Other_Symbol"), ("Zs", "Space_Separator"), ("Zl", "Line_Separator"),
    ("Zp", "Paragraph_Separator"), ("Cc", "Control"), ("Cf", "Format"), ("Cs", "Surrogate"),
    ("Co", "Private_Use"), ("Cn", "Unassigned"),
]
gcsets = []
assigned = []
for s, _ in GC:
    r = norm(gc_ranges.get(s, []))
    if s != "Cn":
        assigned += r
    gcsets.append(r)
gcsets[-1] = complement(norm(assigned))

# ---- 二値プロパティ ----
props = defaultdict(list)
for fn in ("PropList.txt", "DerivedCoreProperties.txt", "DerivedNormalizationProps.txt", "emoji/emoji-data.txt"):
    for f in fields(fn):
        if len(f) == 2:
            props[f[1]].append(cprange(f[0]))
props["Bidi_Mirrored"] = mirrored

BIN = [
    ("ASCII_Hex_Digit", "AHex"), ("Alphabetic", "Alpha"), ("Bidi_Control", "Bidi_C"),
    ("Bidi_Mirrored", "Bidi_M"), ("Case_Ignorable", "CI"), ("Cased", ""),
    ("Changes_When_Casefolded", "CWCF"), ("Changes_When_Casemapped", "CWCM"),
    ("Changes_When_Lowercased", "CWL"), ("Changes_When_NFKC_Casefolded", "CWKCF"),
    ("Changes_When_Titlecased", "CWT"), ("Changes_When_Uppercased", "CWU"), ("Dash", ""),
    ("Default_Ignorable_Code_Point", "DI"), ("Deprecated", "Dep"), ("Diacritic", "Dia"), ("Emoji", ""),
    ("Emoji_Component", "EComp"), ("Emoji_Modifier", "EMod"), ("Emoji_Modifier_Base", "EBase"),
    ("Emoji_Presentation", "EPres"), ("Extended_Pictographic", "ExtPict"), ("Extender", "Ext"),
    ("Grapheme_Base", "Gr_Base"), ("Grapheme_Extend", "Gr_Ext"), ("Hex_Digit", "Hex"),
    ("IDS_Binary_Operator", "IDSB"), ("IDS_Trinary_Operator", "IDST"), ("ID_Continue", "IDC"),
    ("ID_Start", "IDS"), ("Ideographic", "Ideo"), ("Join_Control", "Join_C"),
    ("Logical_Order_Exception", "LOE"), ("Lowercase", "Lower"), ("Math", ""),
    ("Noncharacter_Code_Point", "NChar"), ("Pattern_Syntax", "Pat_Syn"),
    ("Pattern_White_Space", "Pat_WS"), ("Quotation_Mark", "QMark"), ("Radical", ""),
    ("Regional_Indicator", "RI"), ("Sentence_Terminal", "STerm"), ("Soft_Dotted", "SD"),
    ("Terminal_Punctuation", "Term"), ("Unified_Ideograph", "UIdeo"), ("Uppercase", "Upper"),
    ("Variation_Selector", "VS"), ("White_Space", "space"), ("XID_Continue", "XIDC"),
    ("XID_Start", "XIDS"),
]

# ---- スクリプト ----
sc_names = {}  # 短い名前 -> (長い名前, 別名...)
for f in fields("PropertyValueAliases.txt"):
    if f[0] == "sc":
        sc_names[f[1]] = f[2:]
sc_ranges = defaultdict(list)
sc_of = []  # (lo, hi, 短い名前)
for f in fields("Scripts.txt"):
    lo, hi = cprange(f[0])
    sc_of.append((lo, hi, next(k for k, v in sc_names.items() if v[0] == f[1])))
long_to_short = {v[0]: k for k, v in sc_names.items()}
for lo, hi, s in sc_of:
    sc_ranges[s].append((lo, hi))
sc_ranges["Zzzz"] = complement(norm([r for v in sc_ranges.values() for r in v]))

# Script_Extensions: 記載がなければ Script と同じ
scx_ranges = defaultdict(list)
listed = []
for f in fields("ScriptExtensions.txt"):
    lo, hi = cprange(f[0])
    listed.append((lo, hi))
    for s in f[1].split():
        scx_ranges[s].append((lo, hi))
unlisted = complement(norm(listed))


def intersect(a, b):
    out, i, j = [], 0, 0
    while i < len(a) and j < len(b):
        lo, hi = max(a[i][0], b[j][0]), min(a[i][1], b[j][1])
        if lo <= hi:
            out.append((lo, hi))
        if a[i][1] < b[j][1]:
            i += 1
        else:
            j += 1
    return out


for s, r in list(sc_ranges.items()):
    scx_ranges[s] += intersect(norm(r), unlisted)

# ---- 大文字小文字 ----
# u: simple case folding (C と S) の同値類の最小元へ
cls = defaultdict(set)
for f in fields("CaseFolding.txt"):
    if f[1] in ("C", "S"):
        t = int(f[2], 16)
        cls[t].add(t)
        cls[t].add(int(f[0], 16))
cu = {}
for t, members in cls.items():
    m = min(members)
    for c in members:
        if c != m:
            cu[c] = m
# 非 u: toUppercase が 1 コード単位 (SpecialCasing の無条件の全文字写像を優先)
special = {}
for f in fields("SpecialCasing.txt"):
    if len(f) >= 5 and not f[4]:
        special[int(f[0], 16)] = [int(x, 16) for x in f[3].split()]
cn = {}
for c in range(0x10000):
    u = special.get(c, [upper_simple[c]] if c in upper_simple else [c])
    if len(u) != 1 or u[0] > 0xFFFF or u[0] == c or (c >= 128 and u[0] < 128):
        continue
    cn[c] = u[0]
for u in cn.values():
    assert u not in cn, hex(u)


def runs(m):
    ent = sorted(m.items())
    out, i = [], 0
    while i < len(ent):
        c, r = ent[i]
        delta = r - c
        count, stride = 1, 1
        if i + 1 < len(ent):
            c2, r2 = ent[i + 1]
            st = c2 - c
            if st in (1, 2) and r2 - c2 == delta:
                stride, count = st, 2
                while i + count < len(ent):
                    cn_, rn = ent[i + count]
                    if cn_ == c + stride * count and rn - cn_ == delta:
                        count += 1
                    else:
                        break
        out.append((c, delta, count, stride))
        i += count
    return out


# ---- 書き出し ----
blob = bytearray()
seen = {}


def add(r):
    key = tuple(r)
    if key in seen:
        return seen[key]
    off = len(blob)
    varint(blob, len(r))
    prev = 0
    for a, b in r:
        varint(blob, a - prev)
        varint(blob, b - a)
        prev = b + 1
    seen[key] = off
    return off


o = ["// 生成物: tools/gen_unicode.py (Unicode 17.0.0)。手で編集しない。\n\n"]
o.append("pub static GC_BASE: [u32; 30] = %r;\n" % [add(s) for s in gcsets])

gcn = []
for i, (s, l) in enumerate(GC):
    gcn += [(s, 1 << i), (l, 1 << i)]
gcn += [("digit", 1 << 8), ("cntrl", 1 << 25)]
for s, l, a in [("L", "Letter", ""), ("LC", "Cased_Letter", ""), ("M", "Mark", "Combining_Mark"),
                ("N", "Number", ""), ("P", "Punctuation", "punct"), ("S", "Symbol", ""),
                ("Z", "Separator", ""), ("C", "Other", "")]:
    m = 0b111 if s == "LC" else sum(1 << i for i, g in enumerate(GC) if g[0].startswith(s))
    gcn += [(s, m), (l, m)] + ([(a, m)] if a else [])
o.append("pub static GC_NAMES: &[(&str, u32)] = &[\n")
for n, m in gcn:
    o.append('    ("%s", %d),\n' % (n, m))
o.append("];\n\n")

names, offs = [], []
for short, v in sorted(sc_names.items(), key=lambda kv: kv[1][0]):
    sr, xr = norm(sc_ranges.get(short, [])), norm(scx_ranges.get(short, []))
    if not sr and not xr:
        continue
    offs.append((add(sr), add(xr)))
    for n in dict.fromkeys([short] + v):
        names.append((n, len(offs) - 1))
o.append("pub static SCRIPT_NAMES: &[(&str, u16)] = &[\n")
for n, i in names:
    o.append('    ("%s", %d),\n' % (n, i))
o.append("];\npub static SCRIPT_SETS: &[(u32, u32)] = &[\n")
for a, b in offs:
    o.append("    (%d, %d),\n" % (a, b))
o.append("];\n\n")

o.append("pub static BINARY_NAMES: &[(&str, u32)] = &[\n")
for long, short in BIN:
    off = add(norm(props[long]))
    o.append('    ("%s", %d),\n' % (long, off))
    if short:
        o.append('    ("%s", %d),\n' % (short, off))
o.append("];\n\n")

for name, m in (("CANON_U", cu), ("CANON_N", cn)):
    r = runs(m)
    o.append("pub static %s: &[(u32, i32, u16, u16)] = &[\n" % name)
    for x in r:
        o.append("    %r,\n" % (x,))
    o.append("];\n")
    print(name, len(m), "entries", len(r), "runs", file=sys.stderr)
o.append("\npub static BLOB: [u8; %d] = [\n" % len(blob))
for i in range(0, len(blob), 32):
    o.append("    " + "".join("%d," % b for b in blob[i:i + 32]) + "\n")
o.append("];\n")
open(f"{outdir}/tables.rs", "w").write("".join(o))
print("blob", len(blob), file=sys.stderr)

# ---- 絵文字の列 ----
SETS = ["Basic_Emoji", "Emoji_Keycap_Sequence", "RGI_Emoji_Flag_Sequence", "RGI_Emoji_Modifier_Sequence",
        "RGI_Emoji_Tag_Sequence", "RGI_Emoji_ZWJ_Sequence"]
seqs = defaultdict(list)
for fn in ("emoji-sequences.txt", "emoji-zwj-sequences.txt"):
    for f in fields(fn):
        if f[1] not in SETS:
            continue
        if ".." in f[0]:
            lo, hi = cprange(f[0])
            seqs[f[1]] += [[c] for c in range(lo, hi + 1)]
        else:
            seqs[f[1]].append([int(x, 16) for x in f[0].split()])
eb = bytearray()
eoffs = []
for n in SETS:
    eoffs.append(len(eb))
    varint(eb, len(seqs[n]))
    for s in seqs[n]:
        varint(eb, len(s))
        for c in s:
            varint(eb, c)
e = ["// 生成物: tools/gen_unicode.py (Unicode 17.0.0)。手で編集しない。\n\n"]
e.append("pub static EMOJI_OFFS: [u32; %d] = %r;\n" % (len(eoffs), eoffs))
e.append("pub static EMOJI: [u8; %d] = [\n" % len(eb))
for i in range(0, len(eb), 32):
    e.append("    " + ",".join(str(b) for b in eb[i:i + 32]) + ",\n")
e.append("];\n")
open(f"{outdir}/emoji.rs", "w").write("".join(e))
print("emoji", len(eb), file=sys.stderr)
