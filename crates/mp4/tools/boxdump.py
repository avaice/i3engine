#!/usr/bin/env python3
"""Print MP4 box tree: boxdump.py file [maxdepth]"""
import struct, sys
CONT = {b'moov', b'trak', b'mdia', b'minf', b'stbl', b'edts', b'mvex', b'moof', b'traf', b'dinf', b'udta'}
def walk(d, s, e, depth, maxd):
    while s + 8 <= e:
        n, t = struct.unpack('>I4s', d[s:s+8]); h = 8
        if n == 1: n = struct.unpack('>Q', d[s+8:s+16])[0]; h = 16
        elif n == 0: n = e - s
        extra = ''
        if t == b'trun':
            fl = struct.unpack('>I', d[s+h:s+h+4])[0] & 0xffffff
            extra = f' flags={fl:#x} count={struct.unpack(">I", d[s+h+4:s+h+8])[0]}'
        if t == b'tfhd':
            extra = f' flags={struct.unpack(">I", d[s+h:s+h+4])[0] & 0xffffff:#x}'
        print('  ' * depth + f'{t.decode("latin1")} {n}{extra}')
        if t in CONT and depth < maxd: walk(d, s + h, s + n, depth + 1, maxd)
        s += n
d = open(sys.argv[1], 'rb').read()
walk(d, 0, len(d), 0, int(sys.argv[2]) if len(sys.argv) > 2 else 9)
