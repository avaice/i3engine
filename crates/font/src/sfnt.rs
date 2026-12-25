// sfnt（TrueType のアウトラインフォント）を読む。WOFF 1.0 は sfnt に戻して読む。CFF のアウトラインは読まない
use alloc::borrow::Cow;
use alloc::string::String;
use alloc::vec::Vec;

use crate::color::Color;
use crate::cff::{Cff, Seg};
use crate::{Slant, inflate};
use crate::shape::{Shape, Tables};
use crate::var::{self, Coords, Var};

const MAX_FILE: usize = 64 << 20; // 展開した後の大きさの上限
const MAX_POINTS: usize = 40_000; // 1 つの字の点の数の上限
const MAX_DEPTH: u32 = 8; // 合成グリフの入れ子の上限

pub(crate) fn be16(d: &[u8], at: usize) -> Option<u16> {
    Some(u16::from_be_bytes(d.get(at..at.checked_add(2)?)?.try_into().ok()?))
}

pub(crate) fn be32(d: &[u8], at: usize) -> Option<u32> {
    Some(u32::from_be_bytes(d.get(at..at.checked_add(4)?)?.try_into().ok()?))
}

pub(crate) fn bei16(d: &[u8], at: usize) -> Option<i16> {
    be16(d, at).map(|v| v as i16)
}

#[derive(Clone, Copy, Default)]
pub(crate) struct Table {
    pub at: usize,
    pub len: usize,
}

/// 輪郭の点（フォント単位）
#[derive(Clone, Copy)]
pub struct Point {
    pub x: i32,
    pub y: i32,
    pub on: bool,
}

/// 字の輪郭。ends は各輪郭の最後の点の番号
#[derive(Default)]
pub struct Contours {
    pub points: Vec<Point>,
    pub ends: Vec<usize>,
    /// CFF の輪郭（座標はフォント単位の 64 倍）。points と ends のかわりに使う
    pub segs: Vec<Seg>,
}

#[derive(Clone, Copy)]
enum Cmap {
    None,
    F0(usize),
    F4(usize),
    F6(usize),
    F12(usize),
}

pub struct Sfnt {
    data: Cow<'static, [u8]>, // 共有のもの（カーネルが写したフォント）は借りるだけ
    var: Var,
    glyf: Table,
    loca: Table,
    long_loca: bool,
    cff: Option<Cff>,
    hmtx: Table,
    layout: Tables,
    cmap: Cmap,
    /// 色のついた字
    pub color: Option<Color>,
    pub glyphs: usize,
    hmetrics: usize,
    pub upem: u32,
    /// 縦の寸法（フォント単位）
    pub ascent: i32,
    pub descent: i32,
    pub line_gap: i32,
    pub weight: u16,
    /// OS/2 の sxHeight・sCapHeight（フォント単位。なければ 0）
    pub x_height: i32,
    pub cap_height: i32,
    pub italic: bool,
    pub mono: bool,
    /// family 名（小文字）。name の 1 と 16
    pub families: Vec<String>,
    /// フルネームと PostScript 名（小文字）
    pub names: Vec<String>,
}

// WOFF 1.0 を sfnt の並びに戻す
fn unwoff(d: &[u8]) -> Option<Vec<u8>> {
    let flavor = be32(d, 4)?;
    let count = be16(d, 12)? as usize;
    let total = be32(d, 16)? as usize;
    if total > MAX_FILE || count == 0 || count > 64 {
        return None;
    }
    let dir = 12 + count * 16;
    let mut out = alloc::vec![0u8; dir];
    out[0..4].copy_from_slice(&flavor.to_be_bytes());
    out[4..6].copy_from_slice(&(count as u16).to_be_bytes());
    // 二分探索の欄は読み手が使わないので、正しい値を入れておく
    let mut pow = 1usize;
    let mut log = 0u16;
    while pow * 2 <= count {
        pow *= 2;
        log += 1;
    }
    out[6..8].copy_from_slice(&((pow * 16) as u16).to_be_bytes());
    out[8..10].copy_from_slice(&log.to_be_bytes());
    out[10..12].copy_from_slice(&((count * 16 - pow * 16) as u16).to_be_bytes());
    for i in 0..count {
        let e = 44 + i * 20;
        let (offset, comp, orig) = (be32(d, e + 4)? as usize, be32(d, e + 8)? as usize, be32(d, e + 12)? as usize);
        let raw = d.get(offset..offset.checked_add(comp)?)?;
        let body = if comp < orig {
            let b = inflate::zlib(raw, orig)?;
            if b.len() != orig {
                return None;
            }
            b
        } else if comp == orig {
            raw.to_vec()
        } else {
            return None;
        };
        while out.len() % 4 != 0 {
            out.push(0);
        }
        let at = out.len();
        if at + body.len() > MAX_FILE {
            return None;
        }
        out.extend_from_slice(&body);
        let r = 12 + i * 16;
        out[r..r + 4].copy_from_slice(d.get(e..e + 4)?);
        out[r + 4..r + 8].copy_from_slice(d.get(e + 16..e + 20)?);
        out[r + 8..r + 12].copy_from_slice(&(at as u32).to_be_bytes());
        out[r + 12..r + 16].copy_from_slice(&(orig as u32).to_be_bytes());
    }
    Some(out)
}

fn decode_name(raw: &[u8], utf16: bool) -> String {
    if utf16 {
        let units = raw.chunks_exact(2).map(|c| u16::from_be_bytes([c[0], c[1]]));
        char::decode_utf16(units).map(|c| c.unwrap_or('\u{FFFD}')).collect::<String>().to_lowercase()
    } else {
        raw.iter().map(|&b| if b < 128 { (b as char).to_ascii_lowercase() } else { '\u{FFFD}' }).collect()
    }
}

impl Sfnt {
    /// sfnt か WOFF 1.0 を読む。TrueType のアウトラインでなければ None
    pub fn open(file: &[u8]) -> Option<Sfnt> {
        let data = match file.get(..4)? {
            b"wOFF" => unwoff(file)?,
            b"wOF2" => crate::woff2::decode(file)?,
            b"ttcf" => {
                let at = be32(file, 12)? as usize;
                let _ = file.get(at..)?;
                // 先頭のフォントだけ。表の位置はファイルの先頭から測るので、そのまま使う
                return Self::parse(file.to_vec().into(), at);
            }
            _ => {
                if file.len() > MAX_FILE {
                    return None;
                }
                file.to_vec()
            }
        };
        Self::parse(data.into(), 0)
    }

    /// open と同じ。そのまま読める形（sfnt）なら、写さずに file を持つ
    pub fn open_shared(file: Cow<'static, [u8]>) -> Option<Sfnt> {
        match file.get(..4)? {
            b"wOFF" | b"wOF2" => Self::open(&file),
            b"ttcf" => {
                let at = be32(&file, 12)? as usize;
                let _ = file.get(at..)?;
                Self::parse(file, at)
            }
            _ if file.len() > MAX_FILE => None,
            _ => Self::parse(file, 0),
        }
    }

    fn parse(data: Cow<'static, [u8]>, base: usize) -> Option<Sfnt> {
        let tag = be32(&data, base)?;
        if tag != 0x0001_0000 && tag != 0x7472_7565 && tag != 0x4F54_544F {
            return None;
        }
        let count = be16(&data, base + 4)? as usize;
        let find = |name: &[u8; 4]| -> Option<Table> {
            for i in 0..count {
                let e = base + 12 + i * 16;
                if data.get(e..e + 4)? == name {
                    let (at, len) = (be32(&data, e + 8)? as usize, be32(&data, e + 12)? as usize);
                    data.get(at..at.checked_add(len)?)?;
                    return Some(Table { at, len });
                }
            }
            None
        };
        let head = find(b"head")?;
        let maxp = find(b"maxp")?;
        let (mut glyf, mut loca, mut cff) = (Table::default(), Table::default(), None);
        if tag == 0x4F54_544F {
            let (t, v2) = match find(b"CFF2") {
                Some(t) => (t, true),
                None => (find(b"CFF ")?, false),
            };
            cff = Some(Cff::open(&data, t.at, t.len, v2)?);
        } else {
            glyf = find(b"glyf")?;
            loca = find(b"loca")?;
        }
        let hhea = find(b"hhea");
        let hmtx = find(b"hmtx").unwrap_or_default();
        let upem = be16(&data, head.at + 18)? as u32;
        if !(16..=16384).contains(&upem) {
            return None;
        }
        let long_loca = bei16(&data, head.at + 50)? != 0;
        let mac_style = be16(&data, head.at + 44)?;
        let glyphs = be16(&data, maxp.at + 4)? as usize;
        let glyphs = match &cff {
            Some(c) => glyphs.min(c.glyphs()),
            None => glyphs,
        };
        let (mut ascent, mut descent, mut line_gap, mut hmetrics) = (0, 0, 0, glyphs);
        if let Some(h) = hhea {
            ascent = bei16(&data, h.at + 4)? as i32;
            descent = -(bei16(&data, h.at + 6)? as i32);
            line_gap = bei16(&data, h.at + 8)? as i32;
            hmetrics = (be16(&data, h.at + 34)? as usize).min(glyphs);
        }
        let (mut x_height, mut cap_height) = (0, 0);
        let (mut weight, mut italic, mut mono) = (if mac_style & 1 != 0 { 700 } else { 400 }, mac_style & 2 != 0, false);
        if let Some(os2) = find(b"OS/2") {
            if os2.len >= 64 {
                weight = be16(&data, os2.at + 4)?.clamp(1, 1000);
                let sel = be16(&data, os2.at + 62)?;
                italic = sel & 1 != 0 || (sel & 512 != 0);
                if be16(&data, os2.at)? >= 2 && os2.len >= 90 {
                    x_height = bei16(&data, os2.at + 86)? as i32;
                    cap_height = bei16(&data, os2.at + 88)? as i32;
                }
                if os2.len >= 78 {
                    let typo = (bei16(&data, os2.at + 68)? as i32, -(bei16(&data, os2.at + 70)? as i32), bei16(&data, os2.at + 72)? as i32);
                    let win = (be16(&data, os2.at + 74)? as i32, be16(&data, os2.at + 76)? as i32, 0);
                    if sel & 128 != 0 || ascent + descent == 0 {
                        // USE_TYPO_METRICS。hhea が空のときも typo を使う
                        let m = if typo.0 + typo.1 != 0 { typo } else { win };
                        (ascent, descent, line_gap) = m;
                    }
                }
            }
        }
        if let Some(post) = find(b"post") {
            mono = be32(&data, post.at + 12)? != 0;
        }
        let mut families = Vec::new();
        let mut names = Vec::new();
        if let Some(name) = find(b"name") {
            let n = be16(&data, name.at + 2)? as usize;
            let store = name.at + be16(&data, name.at + 4)? as usize;
            for i in 0..n.min(512) {
                let r = name.at + 6 + i * 12;
                let (platform, enc, id) = (be16(&data, r)?, be16(&data, r + 2)?, be16(&data, r + 6)?);
                let (len, off) = (be16(&data, r + 8)? as usize, be16(&data, r + 10)? as usize);
                let Some(raw) = data.get(store + off..store + off + len) else { continue };
                let utf16 = platform == 3 || platform == 0;
                if !(utf16 || (platform == 1 && enc == 0)) {
                    continue;
                }
                let s = decode_name(raw, utf16);
                match id {
                    1 | 16 => {
                        if !families.contains(&s) {
                            families.push(s)
                        }
                    }
                    4 | 6 => {
                        if !names.contains(&s) {
                            names.push(s)
                        }
                    }
                    _ => {}
                }
            }
        }
        let cmap = Self::pick_cmap(&data, find(b"cmap"));
        let var = Var::open(&data, find);
        let layout = Tables { gsub: find(b"GSUB"), gpos: find(b"GPOS"), gdef: find(b"GDEF"), kern: find(b"kern") };
        // 版 1 も、先頭は版 0 と同じ並び
        let color = find(b"COLR").zip(find(b"CPAL")).map(|(colr, cpal)| Color { colr, cpal });
        Some(Sfnt {
            glyf,
            loca,
            long_loca,
            cff,
            hmtx,
            layout,
            cmap,
            color,
            glyphs,
            hmetrics,
            upem,
            ascent,
            descent,
            line_gap,
            weight,
            x_height,
            cap_height,
            italic,
            mono,
            families,
            names,
            var,
            data,
        })
    }

    fn pick_cmap(data: &[u8], table: Option<Table>) -> Cmap {
        let Some(t) = table else { return Cmap::None };
        let n = be16(data, t.at + 2).unwrap_or(0) as usize;
        let mut best = (0u32, Cmap::None);
        for i in 0..n.min(64) {
            let r = t.at + 4 + i * 8;
            let (Some(platform), Some(enc), Some(off)) = (be16(data, r), be16(data, r + 2), be32(data, r + 4)) else {
                continue;
            };
            let at = t.at + off as usize;
            let rank = match (platform, enc) {
                (3, 10) | (0, 4) | (0, 6) => 4,
                (3, 1) => 3,
                (0, _) => 2,
                (1, 0) => 1,
                _ => 0,
            };
            if rank <= best.0 {
                continue;
            }
            let sub = match be16(data, at) {
                Some(0) => Cmap::F0(at),
                Some(4) => Cmap::F4(at),
                Some(6) => Cmap::F6(at),
                Some(12) => Cmap::F12(at),
                _ => continue,
            };
            best = (rank, sub);
        }
        best.1
    }

    /// 中身を捨てる（番号は残り、字はなくなる）
    pub fn release(&mut self) {
        self.data = Cow::Borrowed(&[]);
        self.glyphs = 0;
        self.hmetrics = 0;
        self.cmap = Cmap::None;
        self.cff = None;
        self.var = Var::default();
    }

    pub fn bytes(&self) -> usize {
        match &self.data {
            Cow::Owned(data) => data.len(),
            Cow::Borrowed(_) => 0,
        }
    }

    /// 字の番号。ない字は 0
    pub fn glyph_id(&self, c: char) -> u16 {
        let cp = c as u32;
        let d = &self.data;
        let id = match self.cmap {
            Cmap::None => 0,
            Cmap::F0(at) => d.get(at + 6 + cp as usize).filter(|_| cp < 256).copied().unwrap_or(0) as u32,
            Cmap::F6(at) => {
                let first = be16(d, at + 6).unwrap_or(0) as u32;
                let n = be16(d, at + 8).unwrap_or(0) as u32;
                if cp >= first && cp < first + n { be16(d, at + 10 + (cp - first) as usize * 2).unwrap_or(0) as u32 } else { 0 }
            }
            Cmap::F4(at) => self.f4(at, cp),
            Cmap::F12(at) => {
                let (mut lo, mut hi) = (0usize, be32(d, at + 12).unwrap_or(0) as usize);
                let mut found = 0;
                while lo < hi {
                    let mid = (lo + hi) / 2;
                    let g = at + 16 + mid * 12;
                    let (Some(s), Some(e), Some(gid)) = (be32(d, g), be32(d, g + 4), be32(d, g + 8)) else { break };
                    if cp < s {
                        hi = mid;
                    } else if cp > e {
                        lo = mid + 1;
                    } else {
                        found = gid + (cp - s);
                        break;
                    }
                }
                found
            }
        };
        if (id as usize) < self.glyphs { id as u16 } else { 0 }
    }

    fn f4(&self, at: usize, cp: u32) -> u32 {
        if cp > 0xFFFF {
            return 0;
        }
        let d = &self.data;
        let segs = be16(d, at + 6).unwrap_or(0) as usize / 2;
        let ends = at + 14;
        let starts = ends + segs * 2 + 2;
        let deltas = starts + segs * 2;
        let ranges = deltas + segs * 2;
        let (mut lo, mut hi) = (0usize, segs);
        while lo < hi {
            let mid = (lo + hi) / 2;
            let end = be16(d, ends + mid * 2).unwrap_or(0xFFFF) as u32;
            if cp > end {
                lo = mid + 1;
            } else {
                hi = mid;
            }
        }
        if lo >= segs {
            return 0;
        }
        let start = be16(d, starts + lo * 2).unwrap_or(0xFFFF) as u32;
        if cp < start {
            return 0;
        }
        let delta = be16(d, deltas + lo * 2).unwrap_or(0) as u32;
        let range = be16(d, ranges + lo * 2).unwrap_or(0) as usize;
        if range == 0 {
            return (cp + delta) & 0xFFFF;
        }
        let g = ranges + lo * 2 + range + (cp - start) as usize * 2;
        match be16(d, g) {
            Some(0) | None => 0,
            Some(v) => (v as u32 + delta) & 0xFFFF,
        }
    }

    /// 合字と字の間の規則
    pub fn shape(&self, coords: &Coords, settings: &[(u32, i32)]) -> Shape {
        Shape::new(&self.data, &self.layout, coords, settings)
    }

    /// 縦書きの字の形の規則
    pub fn vertical(&self) -> Shape {
        Shape::vertical(&self.data, &self.layout)
    }

    pub fn data(&self) -> &[u8] {
        &self.data
    }

    /// 太さの軸の範囲
    pub fn weights(&self) -> Option<(u16, u16)> {
        let a = self.var.axes.iter().find(|a| &a.tag == b"wght")?;
        Some(((a.min >> 16).clamp(1, 1000) as u16, (a.max >> 16).clamp(1, 1000) as u16))
    }

    /// 太さ・字の大きさ（px）・斜体から、軸の位置を決める。settings は直接の指定（軸の名前, 16.16 の値）
    pub fn coords(&self, weight: u16, px: u32, slant: Slant, settings: &[(u32, i32)]) -> Vec<i16> {
        self.var.coords(&self.data, |a| match &a.tag {
            tag if settings.iter().any(|s| s.0 == u32::from_be_bytes(*tag)) => settings.iter().find(|s| s.0 == u32::from_be_bytes(*tag)).map(|s| s.1),
            b"wght" => Some((weight as i32) << 16),
            b"opsz" => Some((px.min(2000) as i32) << 16),
            b"ital" if slant == Slant::Italic => Some(1 << 16),
            b"slnt" if slant == Slant::Oblique || slant == Slant::Italic && !self.var.axes.iter().any(|a| &a.tag == b"ital") => Some(-14 << 16),
            _ => None,
        })
    }

    /// 軸の位置 coords での送り幅（フォント単位）
    pub fn advance_at(&self, gid: u16, coords: &Coords) -> u32 {
        let base = self.advance(gid);
        if coords.is_empty() {
            return base;
        }
        let delta = self.var.advance(&self.data, gid as usize, coords).or_else(|| {
            let (at, _) = self.glyph_range(gid as usize)?;
            let n = self.parts(at)?;
            let [x, _] = self.var.glyph(&self.data, gid as usize, n, None, coords)?;
            Some(x[n + 1] - x[n])
        });
        (base as i32 + var::round(delta.unwrap_or(0.0))).max(0) as u32
    }

    // 字の点の数（合成なら部品の数）
    fn parts(&self, at: usize) -> Option<usize> {
        let d = &self.data;
        let contours = bei16(d, at)?;
        if contours >= 0 {
            return if contours == 0 { Some(0) } else { Some(be16(d, at + 10 + (contours as usize - 1) * 2)? as usize + 1) };
        }
        let (mut p, mut n) = (at + 10, 0);
        loop {
            let flags = be16(d, p)?;
            n += 1;
            p += 4 + if flags & 1 != 0 { 4 } else { 2 };
            p += if flags & 8 != 0 { 2 } else if flags & 0x40 != 0 { 4 } else if flags & 0x80 != 0 { 8 } else { 0 };
            if flags & 0x20 == 0 || n > 4096 {
                return Some(n);
            }
        }
    }

    /// 送り幅（フォント単位）
    pub fn advance(&self, gid: u16) -> u32 {
        let n = self.hmetrics;
        if n == 0 || self.hmtx.len < 4 {
            return self.upem / 2;
        }
        let i = (gid as usize).min(n - 1);
        be16(&self.data, self.hmtx.at + i * 4).unwrap_or(0) as u32
    }

    fn glyph_range(&self, gid: usize) -> Option<(usize, usize)> {
        if gid >= self.glyphs {
            return None;
        }
        let at = |i: usize| -> Option<usize> {
            if self.long_loca {
                be32(&self.data, self.loca.at + i * 4).map(|v| v as usize)
            } else {
                be16(&self.data, self.loca.at + i * 2).map(|v| v as usize * 2)
            }
        };
        let (a, b) = (at(gid)?, at(gid + 1)?);
        (b > a && b <= self.glyf.len).then_some((self.glyf.at + a, self.glyf.at + b))
    }

    /// 字の輪郭を out の後ろに足す。変換は x' = (xx*x + yx*y)/16384 + dx、y' = (xy*x + yy*y)/16384 + dy
    /// coords は可変フォントの軸の位置
    pub fn outline(&self, gid: u16, coords: &Coords, out: &mut Contours) {
        if let Some(cff) = &self.cff {
            if cff.outline(&self.data, gid as usize, coords, &mut out.segs).is_none() {
                out.segs.clear();
            }
            return;
        }
        self.add_glyph(gid as usize, coords, [16384, 0, 0, 16384], (0, 0), out, 0);
    }

    #[allow(clippy::too_many_arguments)]
    fn add_glyph(&self, gid: usize, coords: &Coords, m: [i32; 4], delta: (i32, i32), out: &mut Contours, depth: u32) -> Option<()> {
        let (at, end) = self.glyph_range(gid)?;
        let d = &self.data[..end];
        let contours = bei16(d, at)?;
        let tf = |x: i32, y: i32| -> (i32, i32) {
            (
                ((m[0] as i64 * x as i64 + m[2] as i64 * y as i64) >> 14) as i32 + delta.0,
                ((m[1] as i64 * x as i64 + m[3] as i64 * y as i64) >> 14) as i32 + delta.1,
            )
        };
        if contours >= 0 {
            let n = contours as usize;
            let mut p = at + 10;
            let first_end = out.points.len();
            let mut last = 0usize;
            let mut ends = Vec::new();
            for i in 0..n {
                let e = be16(d, p + i * 2)? as usize;
                if e + 1 < last {
                    return None;
                }
                last = e + 1;
                ends.push(first_end + e);
            }
            let npts = if n == 0 { 0 } else { last };
            if out.points.len() + npts > MAX_POINTS {
                return None;
            }
            p += n * 2;
            let ilen = be16(d, p)? as usize;
            p += 2 + ilen;
            let mut flags = Vec::with_capacity(npts);
            while flags.len() < npts {
                let f = *d.get(p)?;
                p += 1;
                flags.push(f);
                if f & 8 != 0 {
                    let r = *d.get(p)?;
                    p += 1;
                    for _ in 0..r {
                        if flags.len() >= npts {
                            break;
                        }
                        flags.push(f);
                    }
                }
            }
            let mut xs = Vec::with_capacity(npts);
            let mut v = 0i32;
            for &f in &flags {
                if f & 2 != 0 {
                    let b = *d.get(p)? as i32;
                    p += 1;
                    v += if f & 16 != 0 { b } else { -b };
                } else if f & 16 == 0 {
                    v += bei16(d, p)? as i32;
                    p += 2;
                }
                xs.push(v);
            }
            v = 0;
            let mut ys = Vec::with_capacity(npts);
            for &f in &flags {
                if f & 4 != 0 {
                    let b = *d.get(p)? as i32;
                    p += 1;
                    v += if f & 32 != 0 { b } else { -b };
                } else if f & 32 == 0 {
                    v += bei16(d, p)? as i32;
                    p += 2;
                }
                ys.push(v);
            }
            if !coords.is_empty() {
                let own: Vec<usize> = ends.iter().map(|e| e - first_end).collect();
                if let Some([dx, dy]) = self.var.glyph(&self.data, gid, npts, Some(([&xs, &ys], &own)), coords) {
                    // 左端の寸法点が原点
                    let left = dx[npts];
                    for i in 0..npts {
                        xs[i] += var::round(dx[i] - left);
                        ys[i] += var::round(dy[i]);
                    }
                }
            }
            for (i, &f) in flags.iter().enumerate() {
                let (x, y) = tf(xs[i], ys[i]);
                out.points.push(Point { x, y, on: f & 1 != 0 });
            }
            out.ends.extend(ends);
            Some(())
        } else {
            if depth >= MAX_DEPTH {
                return None;
            }
            let moved = if coords.is_empty() { None } else { self.parts(at).and_then(|n| self.var.glyph(&self.data, gid, n, None, coords)) };
            let mut p = at + 10;
            let mut part = 0;
            loop {
                let flags = be16(d, p)?;
                let comp = be16(d, p + 2)? as usize;
                p += 4;
                let (a, b);
                if flags & 1 != 0 {
                    a = bei16(d, p)? as i32;
                    b = bei16(d, p + 2)? as i32;
                    p += 4;
                } else {
                    a = *d.get(p)? as i8 as i32;
                    b = *d.get(p + 1)? as i8 as i32;
                    p += 2;
                }
                let f = |at: usize| bei16(d, at).map(|v| v as i32);
                let mut cm = [16384, 0, 0, 16384];
                if flags & 8 != 0 {
                    cm[0] = f(p)?;
                    cm[3] = cm[0];
                    p += 2;
                } else if flags & 0x40 != 0 {
                    cm[0] = f(p)?;
                    cm[3] = f(p + 2)?;
                    p += 4;
                } else if flags & 0x80 != 0 {
                    cm[0] = f(p)?;
                    cm[1] = f(p + 2)?;
                    cm[2] = f(p + 4)?;
                    cm[3] = f(p + 6)?;
                    p += 8;
                }
                // 点を合わせる指定（ARGS_ARE_XY_VALUES でないもの）は動かさない
                let (mut dx, mut dy) = if flags & 2 != 0 { (a, b) } else { (0, 0) };
                if let Some([mx, my]) = moved.as_ref().filter(|_| flags & 2 != 0) {
                    let left = mx[mx.len() - 4];
                    dx += var::round(mx.get(part).copied().unwrap_or(0.0) - left);
                    dy += var::round(my.get(part).copied().unwrap_or(0.0));
                }
                part += 1;
                // 子の変換 × 親の変換。cm は行列 [xx, xy, yx, yy]
                let mul = |p: [i32; 4], c: [i32; 4]| -> [i32; 4] {
                    let f = |a: i32, b: i32, c2: i32, d2: i32| ((a as i64 * b as i64 + c2 as i64 * d2 as i64) >> 14) as i32;
                    [f(p[0], c[0], p[2], c[1]), f(p[1], c[0], p[3], c[1]), f(p[0], c[2], p[2], c[3]), f(p[1], c[2], p[3], c[3])]
                };
                let total = mul(m, cm);
                let (ox, oy) = tf(dx, dy);
                self.add_glyph(comp, coords, total, (ox, oy), out, depth + 1);
                if flags & 0x20 == 0 {
                    break;
                }
            }
            Some(())
        }
    }
}
