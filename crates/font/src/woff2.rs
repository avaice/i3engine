// WOFF 2.0 を sfnt に戻す（Brotli の展開、glyf・loca・hmtx の変換の復元）
use alloc::vec;
use alloc::vec::Vec;

use crate::brotli;

const MAX_FILE: usize = 64 << 20;

const KNOWN: [&[u8; 4]; 63] = [
    b"cmap", b"head", b"hhea", b"hmtx", b"maxp", b"name", b"OS/2", b"post", b"cvt ", b"fpgm", b"glyf", b"loca",
    b"prep", b"CFF ", b"VORG", b"EBDT", b"EBLC", b"gasp", b"hdmx", b"kern", b"LTSH", b"PCLT", b"VDMX", b"vhea",
    b"vmtx", b"BASE", b"GDEF", b"GPOS", b"GSUB", b"EBSC", b"JSTF", b"MATH", b"CBDT", b"CBLC", b"COLR", b"CPAL",
    b"SVG ", b"sbix", b"acnt", b"avar", b"bdat", b"bloc", b"bsln", b"cvar", b"fdsc", b"feat", b"fmtx", b"fvar",
    b"gvar", b"hsty", b"just", b"lcar", b"mort", b"morx", b"opbd", b"prop", b"trak", b"Zapf", b"Silf", b"Glat",
    b"Gloc", b"Feat", b"Sill",
];

struct Reader<'a> {
    d: &'a [u8],
    at: usize,
}

impl<'a> Reader<'a> {
    fn u8(&mut self) -> Option<u8> {
        let v = *self.d.get(self.at)?;
        self.at += 1;
        Some(v)
    }
    fn u16(&mut self) -> Option<u16> {
        Some(u16::from_be_bytes([self.u8()?, self.u8()?]))
    }
    fn u32(&mut self) -> Option<u32> {
        Some(u32::from_be_bytes([self.u8()?, self.u8()?, self.u8()?, self.u8()?]))
    }
    fn take(&mut self, n: usize) -> Option<&'a [u8]> {
        let s = self.d.get(self.at..self.at.checked_add(n)?)?;
        self.at += n;
        Some(s)
    }
    // UIntBase128
    fn base128(&mut self) -> Option<u32> {
        let mut v = 0u32;
        for i in 0..5 {
            let b = self.u8()?;
            if i == 0 && b == 0x80 {
                return None;
            }
            if v & 0xFE00_0000 != 0 {
                return None;
            }
            v = (v << 7) | (b & 0x7F) as u32;
            if b & 0x80 == 0 {
                return Some(v);
            }
        }
        None
    }
    // 255UInt16
    fn u255(&mut self) -> Option<u32> {
        Some(match self.u8()? {
            253 => self.u16()? as u32,
            254 => 506 + self.u8()? as u32,
            255 => 253 + self.u8()? as u32,
            b => b as u32,
        })
    }
}

struct Entry {
    tag: [u8; 4],
    orig: usize,
    stored: usize, // 圧縮前（変換後）の大きさ
    transformed: bool,
}

fn be16(d: &[u8], at: usize) -> u16 {
    u16::from_be_bytes([d[at], d[at + 1]])
}

/// sfnt の並びにして返す
pub fn decode(file: &[u8]) -> Option<Vec<u8>> {
    let mut r = Reader { d: file, at: 4 };
    let flavor = r.u32()?;
    if flavor == 0x7474_6366 {
        return None; // コレクションは読まない
    }
    r.u32()?; // length
    let count = r.u16()? as usize;
    r.u16()?;
    r.u32()?; // totalSfntSize
    let compressed = r.u32()? as usize;
    r.at = 48;
    if count == 0 || count > 64 {
        return None;
    }
    let mut entries = Vec::with_capacity(count);
    let mut total = 0usize;
    for _ in 0..count {
        let flags = r.u8()?;
        let tag = if flags & 63 == 63 {
            let t = r.take(4)?;
            [t[0], t[1], t[2], t[3]]
        } else {
            *KNOWN[(flags & 63) as usize]
        };
        let version = flags >> 6;
        let orig = r.base128()? as usize;
        let glyf_loca = &tag == b"glyf" || &tag == b"loca";
        let transformed = if glyf_loca { version == 0 } else { version != 0 };
        let stored = if transformed { r.base128()? as usize } else { orig };
        total = total.checked_add(stored)?;
        entries.push(Entry { tag, orig, stored, transformed });
    }
    if total > MAX_FILE {
        return None;
    }
    let data = brotli::decompress(file.get(r.at..r.at.checked_add(compressed)?)?, total)?;
    if data.len() != total {
        return None;
    }
    // 表ごとの中身
    let mut at = 0;
    let mut tables: Vec<([u8; 4], Vec<u8>)> = Vec::new();
    let mut raw: Vec<&[u8]> = Vec::new();
    for e in &entries {
        raw.push(&data[at..at + e.stored]);
        at += e.stored;
    }
    let find = |tag: &[u8; 4]| entries.iter().position(|e| &e.tag == tag);
    let mut index_format = 0u16;
    let mut glyf_out: Option<(Vec<u8>, Vec<u32>)> = None;
    if let Some(gi) = find(b"glyf") {
        if entries[gi].transformed {
            let (g, offsets, fmt) = glyf(raw[gi])?;
            index_format = fmt;
            glyf_out = Some((g, offsets));
        }
    }
    for (i, e) in entries.iter().enumerate() {
        let body: Vec<u8> = match &e.tag {
            b"glyf" if e.transformed => glyf_out.as_ref()?.0.clone(),
            b"loca" if e.transformed => {
                let offsets = &glyf_out.as_ref()?.1;
                let mut l = Vec::with_capacity(offsets.len() * 4);
                for o in offsets {
                    l.extend_from_slice(&o.to_be_bytes());
                }
                l
            }
            b"head" => {
                let mut h = raw[i].to_vec();
                if glyf_out.is_some() && h.len() >= 52 {
                    h[50..52].copy_from_slice(&1u16.to_be_bytes()); // loca は長い形で作る
                }
                h
            }
            b"hmtx" if e.transformed => {
                let hhea = raw[find(b"hhea")?];
                let maxp = raw[find(b"maxp")?];
                let n_hm = be16(hhea.get(..36)?, 34) as usize;
                let n_glyphs = be16(maxp.get(..6)?, 4) as usize;
                hmtx(raw[i], n_hm, n_glyphs, glyf_out.as_ref()?)?
            }
            _ => raw[i].to_vec(),
        };
        let _ = index_format;
        let _ = e.orig;
        tables.push((e.tag, body));
    }
    // sfnt を組む
    tables.sort_by_key(|t| t.0);
    let n = tables.len();
    let mut out = vec![0u8; 12 + n * 16];
    out[0..4].copy_from_slice(&flavor.to_be_bytes());
    out[4..6].copy_from_slice(&(n as u16).to_be_bytes());
    for (i, (tag, body)) in tables.iter().enumerate() {
        while out.len() % 4 != 0 {
            out.push(0);
        }
        let r = 12 + i * 16;
        out[r..r + 4].copy_from_slice(tag);
        let here = out.len() as u32;
        out[r + 8..r + 12].copy_from_slice(&here.to_be_bytes());
        out[r + 12..r + 16].copy_from_slice(&(body.len() as u32).to_be_bytes());
        out.extend_from_slice(body);
    }
    Some(out)
}

// 変換した hmtx を、ふつうの hmtx にする
fn hmtx(d: &[u8], n_hm: usize, n_glyphs: usize, glyf: &(Vec<u8>, Vec<u32>)) -> Option<Vec<u8>> {
    let mut r = Reader { d, at: 0 };
    let flags = r.u8()?;
    if n_hm == 0 || n_hm > n_glyphs {
        return None;
    }
    let mut adv = Vec::with_capacity(n_hm);
    for _ in 0..n_hm {
        adv.push(r.u16()?);
    }
    // 字の xMin（空の字は 0）
    let x_min = |g: usize| -> i16 {
        let (a, b) = (glyf.1[g] as usize, glyf.1[g + 1] as usize);
        if b > a && b <= glyf.0.len() { i16::from_be_bytes([glyf.0[a + 2], glyf.0[a + 3]]) } else { 0 }
    };
    let mut lsb = Vec::with_capacity(n_glyphs);
    for g in 0..n_hm {
        lsb.push(if flags & 1 != 0 { x_min(g) } else { r.u16()? as i16 });
    }
    for g in n_hm..n_glyphs {
        lsb.push(if flags & 2 != 0 { x_min(g) } else { r.u16()? as i16 });
    }
    let mut out = Vec::with_capacity(n_hm * 4 + (n_glyphs - n_hm) * 2);
    for g in 0..n_glyphs {
        if g < n_hm {
            out.extend_from_slice(&adv[g].to_be_bytes());
        }
        out.extend_from_slice(&lsb[g].to_be_bytes());
    }
    Some(out)
}

// 変換した glyf を、glyf と loca（長い形の位置）にする。最後の値は indexFormat
fn glyf(d: &[u8]) -> Option<(Vec<u8>, Vec<u32>, u16)> {
    let mut r = Reader { d, at: 0 };
    r.u16()?;
    let option = r.u16()?;
    let n_glyphs = r.u16()? as usize;
    let index_format = r.u16()?;
    let mut sizes = [0usize; 7];
    for s in sizes.iter_mut() {
        *s = r.u32()? as usize;
    }
    let mut take = |n: usize| r.take(n);
    let mut contours = Reader { d: take(sizes[0])?, at: 0 };
    let mut points = Reader { d: take(sizes[1])?, at: 0 };
    let mut flags = Reader { d: take(sizes[2])?, at: 0 };
    let mut glyph = Reader { d: take(sizes[3])?, at: 0 };
    let mut composite = Reader { d: take(sizes[4])?, at: 0 };
    let bbox_all = take(sizes[5])?;
    let mut instr = Reader { d: take(sizes[6])?, at: 0 };
    let _ = option;
    let bitmap_len = 4 * n_glyphs.div_ceil(32);
    let bitmap = bbox_all.get(..bitmap_len)?;
    let mut bbox = Reader { d: bbox_all, at: bitmap_len };
    let mut out: Vec<u8> = Vec::new();
    let mut offsets = Vec::with_capacity(n_glyphs + 1);
    for g in 0..n_glyphs {
        offsets.push(out.len() as u32);
        let n = contours.u16()? as i16;
        let has_bbox = bitmap[g >> 3] & (0x80 >> (g & 7)) != 0;
        if n == 0 {
            if has_bbox {
                return None;
            }
            continue;
        }
        if n < 0 {
            if !has_bbox {
                return None;
            }
            out.extend_from_slice(&(-1i16).to_be_bytes());
            out.extend_from_slice(bbox.take(8)?);
            // 部品
            let mut have_instr = false;
            loop {
                let start = composite.at;
                let f = composite.u16()?;
                composite.u16()?;
                composite.take(if f & 1 != 0 { 4 } else { 2 })?;
                if f & 8 != 0 {
                    composite.take(2)?;
                } else if f & 0x40 != 0 {
                    composite.take(4)?;
                } else if f & 0x80 != 0 {
                    composite.take(8)?;
                }
                have_instr |= f & 0x100 != 0;
                out.extend_from_slice(&composite.d[start..composite.at]);
                if f & 0x20 == 0 {
                    break;
                }
            }
            if have_instr {
                let len = glyph.u255()? as usize;
                instr.take(len)?;
                out.extend_from_slice(&0u16.to_be_bytes());
            }
        } else {
            let n = n as usize;
            let mut ends = Vec::with_capacity(n);
            let mut total = 0usize;
            for _ in 0..n {
                total += points.u255()? as usize;
                ends.push(total.checked_sub(1)? as u16);
            }
            if total > 60_000 {
                return None;
            }
            let fl = flags.take(total)?;
            let mut pts: Vec<(i32, i32, bool)> = Vec::with_capacity(total);
            let (mut x, mut y) = (0i32, 0i32);
            for &f in fl {
                let on = f & 0x80 == 0;
                let f = (f & 0x7F) as i32;
                let sign = |flag: i32, v: i32| if flag & 1 != 0 { v } else { -v };
                let (dx, dy);
                if f < 10 {
                    let b = glyph.u8()? as i32;
                    (dx, dy) = (0, sign(f, ((f & 14) << 7) + b));
                } else if f < 20 {
                    let b = glyph.u8()? as i32;
                    (dx, dy) = (sign(f, (((f - 10) & 14) << 7) + b), 0);
                } else if f < 84 {
                    let b0 = f - 20;
                    let b1 = glyph.u8()? as i32;
                    (dx, dy) = (sign(f, 1 + (b0 & 0x30) + (b1 >> 4)), sign(f >> 1, 1 + ((b0 & 0x0c) << 2) + (b1 & 15)));
                } else if f < 120 {
                    let b0 = f - 84;
                    let (a, b) = (glyph.u8()? as i32, glyph.u8()? as i32);
                    (dx, dy) = (sign(f, 1 + ((b0 / 12) << 8) + a), sign(f >> 1, 1 + (((b0 % 12) >> 2) << 8) + b));
                } else if f < 124 {
                    let (a, b, c) = (glyph.u8()? as i32, glyph.u8()? as i32, glyph.u8()? as i32);
                    (dx, dy) = (sign(f, (a << 4) + (b >> 4)), sign(f >> 1, ((b & 15) << 8) + c));
                } else {
                    let (a, b, c, e) = (glyph.u8()? as i32, glyph.u8()? as i32, glyph.u8()? as i32, glyph.u8()? as i32);
                    (dx, dy) = (sign(f, (a << 8) + b), sign(f >> 1, (c << 8) + e));
                }
                x += dx;
                y += dy;
                pts.push((x, y, on));
            }
            let ilen = glyph.u255()? as usize;
            instr.take(ilen)?;
            out.extend_from_slice(&(n as i16).to_be_bytes());
            if has_bbox {
                out.extend_from_slice(bbox.take(8)?);
            } else {
                let (mut x0, mut y0, mut x1, mut y1) = (i32::MAX, i32::MAX, i32::MIN, i32::MIN);
                for &(px, py, _) in &pts {
                    x0 = x0.min(px);
                    x1 = x1.max(px);
                    y0 = y0.min(py);
                    y1 = y1.max(py);
                }
                for v in [x0, y0, x1, y1] {
                    out.extend_from_slice(&(v as i16).to_be_bytes());
                }
            }
            for e in &ends {
                out.extend_from_slice(&e.to_be_bytes());
            }
            out.extend_from_slice(&0u16.to_be_bytes());
            for &(_, _, on) in &pts {
                out.push(on as u8);
            }
            let mut prev = 0;
            for &(px, _, _) in &pts {
                out.extend_from_slice(&((px - prev) as i16).to_be_bytes());
                prev = px;
            }
            prev = 0;
            for &(_, py, _) in &pts {
                out.extend_from_slice(&((py - prev) as i16).to_be_bytes());
                prev = py;
            }
        }
        while out.len() % 4 != 0 {
            out.push(0);
        }
    }
    offsets.push(out.len() as u32);
    Some((out, offsets, index_format))
}
