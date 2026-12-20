#!/usr/bin/env python3
"""src/unicode_tables.rs を作る（ID_Start / ID_Continue の範囲表）。使い方: tools/gen-unicode.py [DerivedCoreProperties.txt]"""
import sys, urllib.request, re

URL = "https://www.unicode.org/Public/17.0.0/ucd/DerivedCoreProperties.txt"
if len(sys.argv) > 1:
    text = open(sys.argv[1], encoding="utf-8").read()
else:
    text = urllib.request.urlopen(URL).read().decode("utf-8")

def ranges(prop):
    out = []
    for line in text.splitlines():
        m = re.match(r"^([0-9A-F]+)(?:\.\.([0-9A-F]+))?\s*;\s*" + prop + r"\b", line)
        if m:
            lo = int(m.group(1), 16)
            hi = int(m.group(2), 16) if m.group(2) else lo
            out.append((lo, hi))
    out.sort()
    merged = []
    for lo, hi in out:
        if lo < 0x80:
            if hi < 0x80:
                continue
            lo = 0x80
        if merged and merged[-1][1] + 1 == lo:
            merged[-1] = (merged[-1][0], hi)
        else:
            merged.append((lo, hi))
    return merged

def emit(name, rs):
    s = f"pub static {name}: [(u32, u32); {len(rs)}] = [\n"
    line = "   "
    for lo, hi in rs:
        item = f" (0x{lo:X}, 0x{hi:X}),"
        if len(line) + len(item) > 118:
            s += line + "\n"
            line = "   "
        line += item
    s += line + "\n];\n"
    return s

with open("src/unicode_tables.rs", "w") as f:
    f.write("// tools/gen-unicode.py で生成（ASCII を除く）\n\n")
    f.write(emit("ID_START", ranges("ID_Start")))
    f.write("\n")
    f.write(emit("ID_CONTINUE", ranges("ID_Continue")))
