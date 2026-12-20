#!/usr/bin/env python3
# IANA tz database (tzdata*.tar.gz を展開したフォルダ) から src/builtins/tzdata.rs を作る
# 使い方: python3 -I tools/gen-tzdata.py <tzdata フォルダ> <出力 .rs>
# 事前に tzdata を https://data.iana.org/time-zones/releases/ から取って展開しておく。zic が必要
import os
import struct
import subprocess
import sys
import tempfile

SRC_FILES = ["africa", "antarctica", "asia", "australasia", "europe", "northamerica", "southamerica", "etcetera", "backward"]
# UTC と同一視する名前（ECMA-262: Etc/UTC, Etc/GMT, GMT の primary は UTC）
UTC_GROUP = {"Etc/UTC", "Etc/GMT", "GMT", "UTC"}


def parse_source(src):
    zones, links = set(), {}
    for f in SRC_FILES:
        for line in open(os.path.join(src, f), encoding="utf-8"):
            p = line.split("#")[0].split()
            if len(p) >= 2 and p[0] == "Zone":
                zones.add(p[1])
            elif len(p) >= 3 and p[0] == "Link":
                links[p[2]] = p[1]
    return zones, links


def read_tzif(path):
    d = open(path, "rb").read()
    assert d[:4] == b"TZif"
    ver = d[4]
    isut, isstd, leap, timecnt, typecnt, charcnt = struct.unpack(">6l", d[20:44])
    pos = 44
    if ver >= ord("2"):
        pos += timecnt * 4 + timecnt + typecnt * 6 + charcnt + leap * 8 + isstd + isut
        assert d[pos : pos + 4] == b"TZif"
        isut, isstd, leap, timecnt, typecnt, charcnt = struct.unpack(">6l", d[pos + 20 : pos + 44])
        pos += 44
        tsz = 8
    else:
        tsz = 4
    times = struct.unpack(">%d%s" % (timecnt, "q" if tsz == 8 else "l"), d[pos : pos + timecnt * tsz])
    pos += timecnt * tsz
    idx = list(d[pos : pos + timecnt])
    pos += timecnt
    types = []
    for i in range(typecnt):
        off, dst, ai = struct.unpack(">lBB", d[pos + i * 6 : pos + i * 6 + 6])
        types.append(off)
    pos += typecnt * 6 + charcnt + leap * (tsz + 4) + isstd + isut
    footer = d[pos:].decode().strip("\n") if ver >= ord("2") else ""
    return types, list(times), idx, footer


def varint(n):
    out = bytearray()
    while True:
        b = n & 0x7F
        n >>= 7
        if n:
            out.append(b | 0x80)
        else:
            out.append(b)
            return out


def zigzag(n):
    return (n << 1) if n >= 0 else ((-n << 1) - 1)


def main():
    src, out = sys.argv[1], sys.argv[2]
    version = open(os.path.join(src, "version")).read().strip()
    zones, links = parse_source(src)
    zones.discard("Factory")
    with tempfile.TemporaryDirectory() as tmp:
        subprocess.check_call(["zic", "-b", "slim", "-d", tmp] + [os.path.join(src, f) for f in SRC_FILES])
        # Link の行き先を Zone まで辿る
        def resolve(n):
            while n in links:
                n = links[n]
            return n
        names = {}  # 識別子 -> zone 名
        for z in zones:
            names[z] = z
        for l in links:
            names[l] = resolve(l)
        for n in list(names):
            if n in UTC_GROUP:
                names[n] = "UTC"
        names["UTC"] = "UTC"
        zone_names = sorted(set(names.values()))
        zone_id = {z: i for i, z in enumerate(zone_names)}
        footers = []
        blobs = []
        for z in zone_names:
            path = os.path.join(tmp, "Etc/UTC" if z == "UTC" else z)
            types, times, idx, footer = read_tzif(path)
            if footer not in footers:
                footers.append(footer)
            # オフセットが変わらない遷移は捨てる（最後の遷移は footer のため残す）
            trans = []
            cur = types[0]
            for k, (t, ti) in enumerate(zip(times, idx)):
                off = types[ti]
                if off == cur and k != len(times) - 1:
                    continue
                trans.append((t, off))
                cur = off
            offs = []
            for o in [types[0]] + [o for _, o in trans]:
                if o not in offs:
                    offs.append(o)
            b = bytearray()
            b += varint(footers.index(footer))
            b += varint(len(offs))
            for o in offs:
                b += varint(zigzag(o))
            b += varint(len(trans))
            prev = 0
            for k, (t, o) in enumerate(trans):
                b += varint(zigzag(t - prev) if k == 0 else t - prev)
                b.append(offs.index(o))
                prev = t
            # 先頭の offset は offs[0]（遷移前）
            blobs.append(bytes(b))
        zone_blob = b"".join(blobs)
        zone_off = [0]
        for b in blobs:
            zone_off.append(zone_off[-1] + len(b))
        # 識別子は小文字化したものの順に並べる（二分探索用）
        ids = sorted(names, key=lambda s: s.lower())
        name_blob = "\n".join(ids)
        name_off = [0]
        for s in ids:
            name_off.append(name_off[-1] + len(s) + 1)
        primary_idx = {}
        ids_index = {s: i for i, s in enumerate(ids)}

    def arr(name, ty, vals, per=12):
        lines = ["pub static %s: [%s; %d] = [" % (name, ty, len(vals))]
        for i in range(0, len(vals), per):
            lines.append("    " + ", ".join(str(v) for v in vals[i : i + per]) + ",")
        lines.append("];")
        return "\n".join(lines)

    with open(out, "w") as f:
        f.write("// tools/gen-tzdata.py が作る。手で編集しない（tzdata %s）\n\n" % version)
        f.write('pub const VERSION: &str = "%s";\n\n' % version)
        f.write("// 識別子（ASCII 小文字順、改行区切り）\n")
        f.write("pub static NAMES: &str = %s;\n\n" % ('"' + name_blob.replace("\n", "\\n\\\n") + '"'))
        f.write("// NAMES の各識別子の開始位置（末尾に全長）\n")
        f.write(arr("NAME_OFF", "u16", name_off) + "\n\n")
        f.write("// 識別子ごとの zone 番号\n")
        f.write(arr("NAME_ZONE", "u16", [zone_id[names[s]] for s in ids]) + "\n\n")
        f.write("// zone ごとの primary 識別子（NAMES の番号）\n")
        f.write(arr("ZONE_PRIMARY", "u16", [ids_index[z] for z in zone_names]) + "\n\n")
        f.write("// zone ごとの ZONES 内の開始位置（末尾に全長）\n")
        f.write(arr("ZONE_OFF", "u32", zone_off) + "\n\n")
        f.write("// 遷移後の規則（POSIX TZ 形式、改行区切り）\n")
        f.write("pub static FOOTERS: &str = %s;\n\n" % ('"' + "\\n\\\n".join(footers) + '"'))
        f.write("// zone ごとに: footer 番号, offset 表, 遷移（時刻の差分と offset 番号）\n")
        f.write(arr("ZONES", "u8", list(zone_blob), 24) + "\n")
    print("zones", len(zone_names), "names", len(ids), "blob", len(zone_blob), "names", len(name_blob), "footers", sum(len(x) + 1 for x in footers))


main()
