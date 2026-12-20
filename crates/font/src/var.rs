// 可変フォント（fvar・avar・gvar・HVAR と CFF2 の変化量）
use alloc::vec::Vec;

use crate::sfnt::{Table, be16, be32, bei16};

const MAX_REGIONS: usize = 1 << 18; // 壊れたファイルで増えすぎないようにする上限

/// 軸の上の位置（F2Dot14 の -1〜1。軸の順）。空なら既定の形
pub type Coords = [i16];

pub struct Axis {
    pub tag: [u8; 4],
    /// 16.16
    pub min: i32,
    pub default: i32,
    pub max: i32,
}

#[derive(Default)]
pub struct Var {
    pub axes: Vec<Axis>,
    avar: Option<usize>,
    gvar: Option<usize>,
    hvar: Option<usize>,
}

/// ItemVariationStore の 1 つの組の、領域ごとの効き方
pub struct Store {
    pub sets: Vec<Vec<f32>>,
}

fn at14(d: &[u8], at: usize) -> Option<f32> {
    bei16(d, at).map(|v| v as f32 / 16384.0)
}

// 1 つの軸での効き方（0〜1）
fn reach(v: f32, start: f32, peak: f32, end: f32) -> f32 {
    if peak == 0.0 || v == peak || start > peak || peak > end || (start < 0.0 && end > 0.0) {
        return 1.0;
    }
    if v <= start || v >= end {
        return 0.0;
    }
    if v < peak { (v - start) / (peak - start) } else { (end - v) / (end - peak) }
}

impl Store {
    pub fn read(d: &[u8], at: usize, coords: &Coords) -> Option<Store> {
        let list = at + be32(d, at + 2)? as usize;
        let count = be16(d, at + 6)? as usize;
        let axes = be16(d, list)? as usize;
        let regions = be16(d, list + 2)? as usize;
        let mut scale = Vec::with_capacity(regions);
        for r in 0..regions {
            let mut s = 1.0f32;
            for a in 0..axes {
                let p = list + 4 + (r * axes + a) * 6;
                let v = coords.get(a).copied().unwrap_or(0) as f32 / 16384.0;
                s *= reach(v, at14(d, p)?, at14(d, p + 2)?, at14(d, p + 4)?);
            }
            scale.push(s);
        }
        let mut sets = Vec::with_capacity(count);
        let mut total = 0;
        for i in 0..count {
            let p = at + be32(d, at + 8 + i * 4)? as usize;
            let n = be16(d, p + 4)? as usize;
            total += n;
            if total > MAX_REGIONS {
                return None;
            }
            let mut set = Vec::with_capacity(n);
            for k in 0..n {
                set.push(scale.get(be16(d, p + 6 + k * 2)? as usize).copied().unwrap_or(0.0));
            }
            sets.push(set);
        }
        Some(Store { sets })
    }

    pub fn delta(&self, d: &[u8], at: usize, outer: usize, inner: usize) -> Option<f32> {
        let set = self.sets.get(outer)?;
        let p = at + be32(d, at + 8 + outer * 4)? as usize;
        let (items, words) = (be16(d, p)? as usize, be16(d, p + 2)?);
        if inner >= items {
            return None;
        }
        let (long, words) = (words & 0x8000 != 0, (words & 0x7FFF) as usize);
        let n = set.len();
        let (big, small) = if long { (4, 2) } else { (2, 1) };
        let row = words * big + n.checked_sub(words)? * small;
        let mut q = p + 6 + n * 2 + inner * row;
        let mut sum = 0.0;
        for (k, s) in set.iter().enumerate() {
            let size = if k < words { big } else { small };
            let v = match size {
                4 => be32(d, q)? as i32 as f32,
                2 => bei16(d, q)? as f32,
                _ => *d.get(q)? as i8 as f32,
            };
            q += size;
            sum += v * s;
        }
        Some(sum)
    }
}

// 点の番号の並び。None は全部の点
fn points(d: &[u8], p: &mut usize) -> Option<Option<Vec<u16>>> {
    let mut n = *d.get(*p)? as usize;
    *p += 1;
    if n == 0 {
        return Some(None);
    }
    if n & 0x80 != 0 {
        n = (n & 0x7F) << 8 | *d.get(*p)? as usize;
        *p += 1;
    }
    let mut out = Vec::with_capacity(n);
    let mut last = 0u16;
    while out.len() < n {
        let c = *d.get(*p)?;
        *p += 1;
        for _ in 0..(c & 0x7F) + 1 {
            let step = if c & 0x80 != 0 {
                *p += 2;
                be16(d, *p - 2)?
            } else {
                *p += 1;
                *d.get(*p - 1)? as u16
            };
            last = last.wrapping_add(step);
            out.push(last);
        }
    }
    out.truncate(n);
    Some(Some(out))
}

fn deltas(d: &[u8], p: &mut usize, n: usize) -> Option<Vec<i16>> {
    let mut out = Vec::with_capacity(n);
    while out.len() < n {
        let c = *d.get(*p)?;
        *p += 1;
        for _ in 0..(c & 0x3F) + 1 {
            out.push(if c & 0x80 != 0 {
                0
            } else if c & 0x40 != 0 {
                *p += 2;
                bei16(d, *p - 2)?
            } else {
                *p += 1;
                *d.get(*p - 1)? as i8 as i16
            });
        }
    }
    out.truncate(n);
    Some(out)
}

// 動きの決まっていない点を、輪郭の前後の決まっている点から補う（1 つの軸）
fn fill(orig: &[i32], moved: &mut [f32], set: &[bool], first: usize, last: usize) {
    let Some(start) = (first..=last).find(|&i| set[i]) else { return };
    let next = |i: usize| if i == last { first } else { i + 1 };
    let mut a = start;
    loop {
        let mut b = next(a);
        while !set[b] {
            b = next(b);
        }
        let (oa, ob) = (orig[a], orig[b]);
        let (da, db) = (moved[a], moved[b]);
        let mut i = next(a);
        while i != b {
            let o = orig[i];
            let (lo, hi, dlo, dhi) = if oa <= ob { (oa, ob, da, db) } else { (ob, oa, db, da) };
            moved[i] = if oa == ob {
                if da == db { da } else { 0.0 }
            } else if o <= lo {
                dlo
            } else if o >= hi {
                dhi
            } else {
                dlo + (dhi - dlo) * (o - lo) as f32 / (hi - lo) as f32
            };
            i = next(i);
        }
        a = b;
        if a == start {
            return;
        }
    }
}

impl Var {
    pub(crate) fn open(d: &[u8], find: impl Fn(&[u8; 4]) -> Option<Table>) -> Var {
        let mut var = Var::default();
        let Some(fvar) = find(b"fvar") else { return var };
        let read = || -> Option<Vec<Axis>> {
            let at = fvar.at + be16(d, fvar.at + 4)? as usize;
            let (n, size) = (be16(d, fvar.at + 8)? as usize, be16(d, fvar.at + 10)? as usize);
            (0..n.min(64))
                .map(|i| {
                    let p = at + i * size;
                    let v = |k: usize| be32(d, p + k).map(|v| v as i32);
                    Some(Axis { tag: d.get(p..p + 4)?.try_into().ok()?, min: v(4)?, default: v(8)?, max: v(12)? })
                })
                .collect()
        };
        var.axes = read().unwrap_or_default();
        var.avar = find(b"avar").map(|t| t.at);
        var.gvar = find(b"gvar").map(|t| t.at);
        var.hvar = find(b"HVAR").map(|t| t.at);
        var
    }

    /// 軸の値（16.16）から位置を決める。指定のない軸は既定。すべて既定なら空
    pub fn coords(&self, d: &[u8], want: impl Fn(&Axis) -> Option<i32>) -> Vec<i16> {
        let mut map = self.avar.map(|at| at + 8);
        let mut out: Vec<i16> = Vec::with_capacity(self.axes.len());
        for a in &self.axes {
            let v = want(a).unwrap_or(a.default).clamp(a.min.min(a.default), a.max.max(a.default)) as i64;
            let (d0, lo, hi) = (a.default as i64, a.min as i64, a.max as i64);
            let mut n = if v < d0 && d0 > lo {
                -((d0 - v) * 16384 / (d0 - lo))
            } else if v > d0 && hi > d0 {
                (v - d0) * 16384 / (hi - d0)
            } else {
                0
            };
            if let Some(p) = map {
                let count = be16(d, p).unwrap_or(0) as usize;
                let pair = |i: usize| Some((bei16(d, p + 2 + i * 4)? as i64, bei16(d, p + 4 + i * 4)? as i64));
                for i in 1..count {
                    let (Some((f0, t0)), Some((f1, t1))) = (pair(i - 1), pair(i)) else { break };
                    if n >= f0 && n <= f1 {
                        n = if f1 > f0 { t0 + (t1 - t0) * (n - f0) / (f1 - f0) } else { t0 };
                        break;
                    }
                }
                map = Some(p + 2 + count * 4);
            }
            out.push(n.clamp(-16384, 16384) as i16);
        }
        if out.iter().all(|&v| v == 0) {
            out.clear();
        }
        out
    }

    /// 字 gid の点（輪郭の点か合成の部品と、末尾に寸法の 4 点）の動き。
    /// shape は輪郭の点の元の座標と、輪郭ごとの終わり（合成なら None）
    pub fn glyph(&self, d: &[u8], gid: usize, n: usize, shape: Option<([&[i32]; 2], &[usize])>, coords: &Coords) -> Option<[Vec<f32>; 2]> {
        let at = self.gvar?;
        let axes = be16(d, at + 4)? as usize;
        let shared = at + be32(d, at + 8)? as usize;
        let glyphs = be16(d, at + 12)? as usize;
        if gid >= glyphs || axes != self.axes.len() {
            return None;
        }
        let long = be16(d, at + 14)? & 1 != 0;
        let offset = |i: usize| if long { be32(d, at + 20 + i * 4).map(|v| v as usize) } else { be16(d, at + 20 + i * 2).map(|v| v as usize * 2) };
        let base = at + be32(d, at + 16)? as usize;
        let (from, to) = (base + offset(gid)?, base + offset(gid + 1)?);
        if to <= from {
            return None;
        }
        let d = d.get(..to)?;
        let count = be16(d, from)?;
        let mut data = from + be16(d, from + 2)? as usize;
        let common = if count & 0x8000 != 0 { Some(points(d, &mut data)?) } else { None };
        let mut head = from + 4;
        let total = n + 4;
        let mut out = [alloc::vec![0.0f32; total], alloc::vec![0.0f32; total]];
        for _ in 0..count & 0xFFF {
            let (size, index) = (be16(d, head)? as usize, be16(d, head + 2)?);
            head += 4;
            let peak = if index & 0x8000 != 0 {
                head += axes * 2;
                head - axes * 2
            } else {
                shared + (index & 0xFFF) as usize * axes * 2
            };
            let middle = (index & 0x4000 != 0).then_some(head);
            if middle.is_some() {
                head += axes * 4;
            }
            let start = data;
            data += size;
            let mut scale = 1.0f32;
            for a in 0..axes {
                let v = coords.get(a).copied().unwrap_or(0) as f32 / 16384.0;
                let p = at14(d, peak + a * 2)?;
                let (lo, hi) = match middle {
                    Some(m) => (at14(d, m + a * 2)?, at14(d, m + (axes + a) * 2)?),
                    None => (p.min(0.0), p.max(0.0)),
                };
                // 端を含まない既定の領域では、山より外は効かない
                scale *= if middle.is_none() && p != 0.0 && v != p {
                    if v / p <= 0.0 || v / p > 1.0 { 0.0 } else { v / p }
                } else {
                    reach(v, lo, p, hi)
                };
            }
            if scale == 0.0 {
                continue;
            }
            let mut p = start;
            let own = if index & 0x2000 != 0 { Some(points(d, &mut p)?) } else { None };
            let list = own.as_ref().or(common.as_ref()).and_then(|l| l.as_ref());
            let k = list.map_or(total, |l| l.len());
            let moves = [deltas(d, &mut p, k)?, deltas(d, &mut p, k)?];
            let Some(list) = list else {
                for (o, m) in out.iter_mut().zip(&moves) {
                    for (o, m) in o.iter_mut().zip(m) {
                        *o += *m as f32 * scale;
                    }
                }
                continue;
            };
            let mut set = alloc::vec![false; total];
            for &i in list {
                if let Some(s) = set.get_mut(i as usize) {
                    *s = true;
                }
            }
            for (axis, m) in moves.iter().enumerate() {
                let mut moved = alloc::vec![0.0f32; total];
                for (&i, &m) in list.iter().zip(m) {
                    if let Some(v) = moved.get_mut(i as usize) {
                        *v = m as f32;
                    }
                }
                if let Some((orig, ends)) = &shape {
                    let mut first = 0;
                    for &e in ends.iter() {
                        if e >= first && e < n {
                            fill(orig[axis], &mut moved, &set, first, e);
                        }
                        first = e + 1;
                    }
                }
                for (o, v) in out[axis].iter_mut().zip(moved) {
                    *o += v * scale;
                }
            }
        }
        Some(out)
    }

    /// 送り幅の動き。HVAR がなければ None
    pub fn advance(&self, d: &[u8], gid: usize, coords: &Coords) -> Option<f32> {
        let at = self.hvar?;
        let store = at + be32(d, at + 4)? as usize;
        let map = be32(d, at + 8)? as usize;
        let (outer, inner) = if map == 0 {
            (0, gid)
        } else {
            let p = at + map;
            let (format, entry) = (*d.get(p)?, *d.get(p + 1)?);
            let (count, body) = if format == 0 { (be16(d, p + 2)? as usize, p + 4) } else { (be32(d, p + 2)? as usize, p + 6) };
            let i = gid.min(count.checked_sub(1)?);
            let size = (entry >> 4 & 3) as usize + 1;
            let v = d.get(body + i * size..body + (i + 1) * size)?.iter().fold(0usize, |v, &b| v << 8 | b as usize);
            let bits = (entry & 15) as usize + 1;
            (v >> bits, v & ((1 << bits) - 1))
        };
        Some(Store::read(d, store, coords)?.delta(d, store, outer, inner).unwrap_or(0.0))
    }
}

pub fn round(v: f32) -> i32 {
    let i = (if v < 0.0 { v - 0.5 } else { v + 0.5 }) as i32;
    i.clamp(-1 << 20, 1 << 20)
}
