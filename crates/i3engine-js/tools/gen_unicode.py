#!/usr/bin/env python3
# src/builtins/normalize_data.rs と case_data.rs を生成する (Unicode 17.0.0 の公式ファイル)。
#   ../regexp/tools/fetch_ucd.sh <フォルダ> && python3 -I tools/gen_unicode.py <フォルダ> src/builtins
import sys
from collections import defaultdict

ucd, outdir = sys.argv[1], sys.argv[2]


def fields(name):
    for line in open(f"{ucd}/{name}", encoding="utf-8"):
        line = line.split("#")[0].strip()
        if line:
            yield [f.strip() for f in line.split(";")]


def cprange(s):
    a, _, b = s.partition("..")
    return int(a, 16), int(b or a, 16)


def rows(items, per, fmt):
    out = []
    for i in range(0, len(items), per):
        out.append("    " + " ".join(fmt(x) + "," for x in items[i:i + per]) + "\n")
    return "".join(out)


ccc, decomp, lower_s, upper_s = {}, {}, {}, {}
first = None
for f in fields("UnicodeData.txt"):
    cp = int(f[0], 16)
    if f[1].endswith(", First>"):
        continue
    if int(f[3]):
        ccc[cp] = int(f[3])
    if f[5]:
        decomp[cp] = f[5]
    if f[12]:
        upper_s[cp] = int(f[12], 16)
    if f[13]:
        lower_s[cp] = int(f[13], 16)

# ---- 正規化 ----
excl = set()
for f in fields("DerivedNormalizationProps.txt"):
    if len(f) == 2 and f[1] == "Full_Composition_Exclusion":
        lo, hi = cprange(f[0])
        excl.update(range(lo, hi + 1))

cr = []
for cp in sorted(ccc):
    if cr and cr[-1][1] + 1 == cp and cr[-1][2] == ccc[cp]:
        cr[-1][1] = cp
    else:
        cr.append([cp, cp, ccc[cp]])

pool, pool_idx, dec, comp = [], {}, [], []
for cp in sorted(decomp):
    d = decomp[cp]
    compat = d.startswith("<")
    seq = tuple(int(x, 16) for x in (d.split(">")[1] if compat else d).split())
    if seq not in pool_idx:
        pool_idx[seq] = len(pool)
        pool += seq
    dec.append((cp, pool_idx[seq], len(seq) | (0x80 if compat else 0)))
    if not compat and len(seq) == 2 and cp not in excl:
        comp.append((seq[0], seq[1], cp))
comp.sort()

o = ["//! Unicode 正規化のデータ (生成物: tools/gen_unicode.py、Unicode 17.0.0)\n\n"]
o.append("#[rustfmt::skip]\npub static CCC: &[(u32, u32, u8)] = &[\n")
o.append(rows(cr, 4, lambda x: "(0x%x, 0x%x, %d)" % tuple(x)))
o.append("];\n\n#[rustfmt::skip]\npub static DECOMP: &[(u32, u16, u8)] = &[\n")
o.append(rows(dec, 4, lambda x: "(0x%x, %d, %d)" % x))
o.append("];\n\n#[rustfmt::skip]\npub static POOL: &[u32] = &[\n")
o.append(rows(pool, 10, lambda x: "0x%x" % x))
o.append("];\n\n#[rustfmt::skip]\npub static COMP: &[(u32, u32, u32)] = &[\n")
o.append(rows(comp, 4, lambda x: "(0x%x, 0x%x, 0x%x)" % x))
o.append("];\n")
open(f"{outdir}/normalize_data.rs", "w").write("".join(o))
print("ccc", len(cr), "decomp", len(dec), "pool", len(pool), "comp", len(comp), file=sys.stderr)

# ---- 大文字・小文字 (SpecialCasing の無条件の写像を優先。言語・文脈つきは除く) ----
sp_lower, sp_upper = {}, {}
for f in fields("SpecialCasing.txt"):
    if len(f) >= 5 and not f[4]:
        cp = int(f[0], 16)
        sp_lower[cp] = [int(x, 16) for x in f[1].split()]
        sp_upper[cp] = [int(x, 16) for x in f[3].split()]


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
                    c_, r_ = ent[i + count]
                    if c_ == c + stride * count and r_ - c_ == delta:
                        count += 1
                    else:
                        break
        out.append((c, delta, count, stride))
        i += count
    return out


def build(simple, special):
    single, multi = {}, []
    for cp in sorted(set(simple) | set(special)):
        m = special.get(cp, [simple.get(cp, cp)])
        if len(m) == 1:
            if m[0] != cp:
                single[cp] = m[0]
        else:
            multi.append((cp, m))
    return runs(single), multi


o = ["//! 大文字・小文字の変換と Cased / Case_Ignorable の表 (生成物: tools/gen_unicode.py、Unicode 17.0.0)\n\n"]
for name, simple, special in (("UPPER", upper_s, sp_upper), ("LOWER", lower_s, sp_lower)):
    r, multi = build(simple, special)
    o.append("#[rustfmt::skip]\npub static %s_RUNS: &[(u32, i32, u16, u16)] = &[\n" % name)
    o.append(rows(r, 4, lambda x: "%r" % (x,)))
    o.append("];\n\n#[rustfmt::skip]\npub static %s_MULTI: &[(u32, [u32; 3])] = &[\n" % name)
    o.append(rows(multi, 3, lambda x: "(0x%x, [%s])" % (x[0], ", ".join("0x%x" % c for c in x[1] + [0] * (3 - len(x[1]))))))
    o.append("];\n\n")
    print(name, len(r), "runs", len(multi), "multi", file=sys.stderr)

props = defaultdict(list)
for f in fields("DerivedCoreProperties.txt"):
    if len(f) == 2:
        props[f[1]].append(cprange(f[0]))
for name, p in (("CASED", "Cased"), ("CASE_IGNORABLE", "Case_Ignorable")):
    v = sorted(props[p])
    m = []
    for a, b in v:
        if m and m[-1][1] + 1 == a:
            m[-1][1] = b
        else:
            m.append([a, b])
    o.append("#[rustfmt::skip]\npub static %s: &[(u32, u32)] = &[\n" % name)
    o.append(rows(m, 6, lambda x: "(0x%x, 0x%x)" % tuple(x)))
    o.append("];\n\n")
    print(name, len(m), file=sys.stderr)
open(f"{outdir}/case_data.rs", "w").write("".join(o).rstrip("\n") + "\n")
