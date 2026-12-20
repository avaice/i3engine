#!/usr/bin/env python3
"""描いた PNG と rsvg-convert の出力を並べた一覧を作り、違いの大きい順に表示する

  tools/compare.py <一覧.png> <描いた PNG のフォルダ> <元の SVG のフォルダ> [列の数]

一覧の 1 マスは、左が描いたもの、右が rsvg-convert（白地に重ねる）。マスの並びは表示の順。
rsvg-convert の出力は <描いた PNG のフォルダ>-ref に置く
"""
import struct
import subprocess
import sys
import zlib
from pathlib import Path


def read_png(path):
    data = Path(path).read_bytes()
    pos, idat, palette, trns = 8, b"", None, None
    while pos < len(data):
        (length,), kind = struct.unpack(">I", data[pos : pos + 4]), data[pos + 4 : pos + 8]
        body = data[pos + 8 : pos + 8 + length]
        if kind == b"IHDR":
            width, height, depth, color, _, _, interlace = struct.unpack(">IIBBBBB", body)
        elif kind == b"IDAT":
            idat += body
        elif kind == b"PLTE":
            palette = body
        elif kind == b"tRNS":
            trns = body
        pos += 12 + length
    assert depth == 8 and interlace == 0, path
    channels = {0: 1, 2: 3, 3: 1, 4: 2, 6: 4}[color]
    raw = zlib.decompress(idat)
    stride = width * channels
    rows, prev = [], bytearray(stride)
    for y in range(height):
        kind = raw[y * (stride + 1)]
        line = bytearray(raw[y * (stride + 1) + 1 : (y + 1) * (stride + 1)])
        if kind == 1:
            for i in range(channels, stride):
                line[i] = (line[i] + line[i - channels]) & 255
        elif kind == 2:
            for i in range(stride):
                line[i] = (line[i] + prev[i]) & 255
        elif kind == 3:
            for i in range(stride):
                left = line[i - channels] if i >= channels else 0
                line[i] = (line[i] + ((left + prev[i]) >> 1)) & 255
        elif kind == 4:
            for i in range(stride):
                a = line[i - channels] if i >= channels else 0
                b, c = prev[i], prev[i - channels] if i >= channels else 0
                p = a + b - c
                pa, pb, pc = abs(p - a), abs(p - b), abs(p - c)
                line[i] = (line[i] + (a if pa <= pb and pa <= pc else b if pb <= pc else c)) & 255
        rows.append(line)
        prev = line
    # 白地に重ねた RGB にする
    out = []
    for line in rows:
        row = bytearray()
        for x in range(width):
            px = line[x * channels : (x + 1) * channels]
            if color == 6:
                r, g, b, a = px
            elif color == 2:
                r, g, b, a = px[0], px[1], px[2], 255
            elif color == 0:
                r = g = b = px[0]
                a = 255
            elif color == 4:
                r = g = b = px[0]
                a = px[1]
            else:
                r, g, b = palette[px[0] * 3 : px[0] * 3 + 3]
                a = trns[px[0]] if trns and px[0] < len(trns) else 255
            row += bytes(((c * a + 255 * (255 - a)) // 255) for c in (r, g, b))
        out.append(row)
    return width, height, out


def write_png(path, width, height, rows):
    def chunk(kind, body):
        return struct.pack(">I", len(body)) + kind + body + struct.pack(">I", zlib.crc32(kind + body))

    raw = b"".join(b"\0" + bytes(row) for row in rows)
    Path(path).write_bytes(
        b"\x89PNG\r\n\x1a\n"
        + chunk(b"IHDR", struct.pack(">IIBBBBB", width, height, 8, 2, 0, 0, 0))
        + chunk(b"IDAT", zlib.compress(raw, 6))
        + chunk(b"IEND", b"")
    )


def main():
    sheet, ours_dir, svg_dir = sys.argv[1], Path(sys.argv[2]), Path(sys.argv[3])
    columns = int(sys.argv[4]) if len(sys.argv) > 4 else 4
    ref_dir = ours_dir.parent / (ours_dir.name + "-ref")
    ref_dir.mkdir(exist_ok=True)
    cells = []
    for ours_path in sorted(ours_dir.glob("*.png")):
        ref_path = ref_dir / ours_path.name
        ow, oh, ours = read_png(ours_path)
        source = svg_dir / (ours_path.stem + ".svg")
        command = ["rsvg-convert", "-w", str(ow), "-h", str(oh), str(source), "-o", str(ref_path)]
        if subprocess.run(command, capture_output=True).returncode != 0:
            print(f"{ours_path.stem}: rsvg-convert が描けない")
            continue
        rw, rh, ref = read_png(ref_path)
        w, h = min(ow, rw), min(oh, rh)
        diff = sum(abs(a - b) for y in range(h) for a, b in zip(ours[y][: w * 3], ref[y][: w * 3])) / (w * h * 3)
        cells.append((diff, ours_path.stem, (ow, oh, ours), (rw, rh, ref), (ow, oh) != (rw, rh)))
    if not cells:
        sys.exit("比べるものがない")
    cell_w = max(max(c[2][0], c[3][0]) for c in cells)
    cell_h = max(max(c[2][1], c[3][1]) for c in cells)
    gap = 6
    tile_w, tile_h = cell_w * 2 + gap * 2, cell_h + gap
    rows_count = (len(cells) + columns - 1) // columns
    width, height = tile_w * columns, tile_h * rows_count
    canvas = [bytearray(b"\xd0" * (width * 3)) for _ in range(height)]
    for index, (diff, name, ours, ref, _) in enumerate(cells):
        x0, y0 = (index % columns) * tile_w, (index // columns) * tile_h
        for offset, (w, h, rows) in ((0, ours), (cell_w + gap // 2, ref)):
            for y in range(h):
                start = (x0 + offset) * 3
                canvas[y0 + y][start : start + w * 3] = rows[y]
    write_png(sheet, width, height, canvas)
    for index, (diff, name, ours, ref, mismatch) in enumerate(cells):
        note = f" 大きさが違う {ours[0]}x{ours[1]} / {ref[0]}x{ref[1]}" if mismatch else ""
        print(f"{index // columns + 1}行{index % columns + 1}列 {name}: 差 {diff:.2f}{note}")
    worst = sorted(cells, reverse=True)[:10]
    print("差の大きい順:", ", ".join(f"{name} {diff:.1f}" for diff, name, *_ in worst))


main()
