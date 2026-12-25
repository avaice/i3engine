// 字の並びに応じた置き換え（GSUB の単純な置き換えと合字）と、字の間の調整（GPOS の組と kern 表）
use alloc::boxed::Box;
use alloc::vec::Vec;
use core::cell::Cell;

use crate::sfnt::{Table, be16, be32, bei16};
use crate::var::{self, Coords, Store};

const MAX_LOOKUPS: usize = 256;
const SLOTS: usize = 1 << 10; // 覚えておく組の数
const VACANT: u32 = u32::MAX;

/// 表の位置。ないものは None
#[derive(Clone, Copy, Default)]
pub struct Tables {
    pub gsub: Option<Table>,
    pub gpos: Option<Table>,
    pub gdef: Option<Table>,
    pub kern: Option<Table>,
}

const fn tag(s: &[u8; 4]) -> u32 {
    u32::from_be_bytes(*s)
}

const LIGA: u32 = tag(b"liga");
const CLIG: u32 = tag(b"clig");
const KERN: u32 = tag(b"kern");
const MARK: u32 = tag(b"mark");
const VERT: u32 = tag(b"vert");
const MKMK: u32 = tag(b"mkmk");

// 1 つの lookup の中の表 (種類, 位置)
struct Lookup {
    subs: Vec<(u16, usize)>,
    /// 何番目の形を選ぶか（種類 3 の置き換えで使う）
    alternate: u32,
    /// 字の間を空けるときは使わない（liga と clig）
    optional: bool,
}

/// 1 つのフォントと設定で使う規則
#[derive(Default)]
pub struct Shape {
    subst: Vec<Lookup>,
    pos: Vec<Lookup>,
    /// 印を付ける位置（種類 4 と 6）
    marks: Vec<Lookup>,
    /// kern 表の組の並び (位置, 数)
    kern: Vec<(usize, usize)>,
    /// GDEF の変化量の表と、軸の位置での効き方
    store: Option<(usize, Store)>,
    seen: Box<[Cell<(u32, i16)>]>,
}

/// 並べる途中の字
#[derive(Clone, Copy)]
pub struct Item {
    pub gid: u16,
    /// 置き換わった（送り幅を引き直す）
    pub changed: bool,
    /// 合字にまとめた数（自分を含む）。0 は前の字に入った
    pub count: u16,
    /// 後ろの字との間に足す分（フォント単位）
    pub kern: i32,
    /// 印なら、付く字の番号と、そこからの (右, 上)（フォント単位）
    pub on: Option<(usize, i32, i32)>,
}

// 使う書記体系の、既定の言語の機能 (名前, 表の位置)
fn features(d: &[u8], at: usize) -> Option<Vec<(u32, usize)>> {
    let scripts = at + be16(d, at + 4)? as usize;
    let list = at + be16(d, at + 6)? as usize;
    let n = be16(d, scripts)? as usize;
    let mut best: Option<(u8, usize)> = None;
    for i in 0..n {
        let r = scripts + 2 + i * 6;
        let rank = match &be32(d, r)?.to_be_bytes() {
            b"latn" => 3,
            b"DFLT" => 2,
            _ => 1,
        };
        if best.is_none_or(|b| rank > b.0) {
            best = Some((rank, scripts + be16(d, r + 4)? as usize));
        }
    }
    let script = best?.1;
    let lang = match be16(d, script)? {
        0 => script + be16(d, script + 6)? as usize, // 既定がなければ、最初の言語
        v => script + v as usize,
    };
    let total = be16(d, list)? as usize;
    let mut out = Vec::new();
    let required = be16(d, lang + 2)?;
    let count = be16(d, lang + 4)? as usize;
    for k in core::iter::once(required).chain((0..count).filter_map(|i| be16(d, lang + 6 + i * 2))) {
        if (k as usize) < total {
            let r = list + 2 + k as usize * 6;
            out.push((be32(d, r)?, list + be16(d, r + 4)? as usize));
        }
    }
    Some(out)
}

// 使う機能の lookup を、番号の順に集める。want は機能の値（0 なら使わない）。kinds は読める種類、ext は拡張の種類
fn lookups(d: &[u8], at: usize, want: impl Fn(u32) -> u32, kinds: &[u16], ext: u16) -> Option<Vec<Lookup>> {
    let list = at + be16(d, at + 8)? as usize;
    let total = be16(d, list)? as usize;
    let mut on: Vec<(u16, u32, bool)> = Vec::new();
    for (name, f) in features(d, at)? {
        let value = want(name);
        if value == 0 {
            continue;
        }
        for i in 0..be16(d, f + 2)? as usize {
            let k = be16(d, f + 4 + i * 2)?;
            let optional = matches!(name, LIGA | CLIG);
            match on.iter_mut().find(|o| o.0 == k) {
                Some(o) => o.2 &= optional,
                None => on.push((k, value, optional)),
            }
        }
    }
    on.sort_unstable_by_key(|o| o.0);
    on.truncate(MAX_LOOKUPS);
    let mut out = Vec::new();
    for (k, alternate, optional) in on {
        if k as usize >= total {
            continue;
        }
        let l = list + be16(d, list + 2 + k as usize * 2)? as usize;
        let kind = be16(d, l)?;
        let mut subs = Vec::new();
        for i in 0..be16(d, l + 4)? as usize {
            let mut sub = l + be16(d, l + 6 + i * 2)? as usize;
            let mut kind = kind;
            if kind == ext {
                kind = be16(d, sub + 2)?;
                sub += be32(d, sub + 4)? as usize;
            }
            if kinds.contains(&kind) {
                subs.push((kind, sub));
            }
        }
        if !subs.is_empty() {
            out.push(Lookup { subs, alternate, optional });
        }
    }
    Some(out)
}

// coverage の中の番号
fn covered(d: &[u8], at: usize, gid: u16) -> Option<usize> {
    let (format, n) = (be16(d, at)?, be16(d, at + 2)? as usize);
    let (mut lo, mut hi) = (0, n);
    while lo < hi {
        let mid = (lo + hi) / 2;
        if format == 1 {
            let g = be16(d, at + 4 + mid * 2)?;
            if g == gid {
                return Some(mid);
            }
            if g < gid { lo = mid + 1 } else { hi = mid }
        } else {
            let r = at + 4 + mid * 6;
            let (a, b) = (be16(d, r)?, be16(d, r + 2)?);
            if gid < a {
                hi = mid
            } else if gid > b {
                lo = mid + 1
            } else {
                return Some(be16(d, r + 4)? as usize + (gid - a) as usize);
            }
        }
    }
    None
}

// 字の組分け。載っていない字は 0
fn class(d: &[u8], at: usize, gid: u16) -> Option<usize> {
    if be16(d, at)? == 1 {
        let (first, n) = (be16(d, at + 2)?, be16(d, at + 4)?);
        let i = gid.wrapping_sub(first);
        return Some(if gid >= first && i < n { be16(d, at + 6 + i as usize * 2)? as usize } else { 0 });
    }
    let (mut lo, mut hi) = (0, be16(d, at + 2)? as usize);
    while lo < hi {
        let mid = (lo + hi) / 2;
        let r = at + 4 + mid * 6;
        if gid < be16(d, r)? {
            hi = mid
        } else if gid > be16(d, r + 2)? {
            lo = mid + 1
        } else {
            return Some(be16(d, r + 4)? as usize);
        }
    }
    Some(0)
}

impl Shape {
    /// settings は機能の指定（名前, 値）。後ろのものが勝つ
    pub fn new(d: &[u8], t: &Tables, coords: &Coords, settings: &[(u32, i32)]) -> Shape {
        let set = |name: u32, default: u32| settings.iter().rev().find(|s| s.0 == name).map_or(default, |s| s.1.max(0) as u32);
        let on = |name: u32| set(name, matches!(&name.to_be_bytes(), b"ccmp" | b"rlig" | b"liga" | b"clig") as u32);
        let subst = t.gsub.and_then(|t| lookups(d, t.at, on, &[1, 3, 4], 7)).unwrap_or_default();
        let (mut pos, mut kern) = (Vec::new(), Vec::new());
        if set(KERN, 1) != 0 {
            pos = t.gpos.and_then(|t| lookups(d, t.at, |name| (name == KERN) as u32, &[2], 9)).unwrap_or_default();
            if pos.is_empty() {
                kern = t.kern.and_then(|t| old_kern(d, t.at)).unwrap_or_default();
            }
        }
        let marks = t.gpos.and_then(|t| lookups(d, t.at, |name| matches!(name, MARK | MKMK) as u32, &[4, 6], 9)).unwrap_or_default();
        let store = if pos.is_empty() || coords.is_empty() {
            None
        } else {
            t.gdef.and_then(|t| {
                let at = t.at + be32(d, t.at + 14).filter(|&v| v != 0 && be16(d, t.at + 2).is_some_and(|minor| minor >= 3))? as usize;
                Some((at, Store::read(d, at, coords)?))
            })
        };
        let n = if pos.is_empty() && kern.is_empty() { 0 } else { SLOTS };
        Shape { subst, pos, marks, kern, store, seen: (0..n).map(|_| Cell::new((VACANT, 0))).collect() }
    }

    /// 縦書きの字の形（vert）だけの規則
    pub fn vertical(d: &[u8], t: &Tables) -> Shape {
        let subst = t.gsub.and_then(|t| lookups(d, t.at, |name| (name == VERT) as u32, &[1], 7)).unwrap_or_default();
        Shape { subst, ..Shape::default() }
    }

    /// 何もしないか
    pub fn is_empty(&self) -> bool {
        self.subst.is_empty() && self.seen.is_empty()
    }

    /// 印を付ける位置を持つか
    pub fn has_marks(&self) -> bool {
        !self.marks.is_empty()
    }

    // 印の i 番目を、手前の字に付ける
    fn attach(&self, d: &[u8], items: &[Item], i: usize) -> Option<(usize, i32, i32)> {
        let mut found = None;
        for &(kind, at) in self.marks.iter().flat_map(|l| &l.subs) {
            let marks = at + be16(d, at + 2)? as usize;
            let Some(mark) = covered(d, marks, items[i].gid) else { continue };
            // 種類 4 は手前の印でない字、6 はすぐ前の印に付く
            let on = (0..i).rev().filter(|&k| items[k].count != 0).find(|&k| kind == 6 || covered(d, marks, items[k].gid).is_none());
            let Some((k, base)) = on.and_then(|k| Some((k, covered(d, at + be16(d, at + 4)? as usize, items[k].gid)?))) else { continue };
            let classes = be16(d, at + 6)? as usize;
            let (list, bases) = (at + be16(d, at + 8)? as usize, at + be16(d, at + 10)? as usize);
            let r = list + 2 + mark * 4;
            let (class, anchor) = (be16(d, r)? as usize, list + be16(d, r + 2)? as usize);
            let to = be16(d, bases + 2 + (base * classes + class) * 2)? as usize;
            if class >= classes || to == 0 {
                continue;
            }
            let point = |at: usize| Some((bei16(d, at + 2)? as i32, bei16(d, at + 4)? as i32));
            let (m, b) = (point(anchor)?, point(bases + to)?);
            // 後ろの規則が勝つ
            found = Some((k, b.0 - m.0, b.1 - m.1));
        }
        found
    }

    /// 字の並びを置き換えて、間を決める。spaced なら、省いてよい合字は使わない。marks なら、印の位置も決める
    pub fn run(&self, d: &[u8], items: &mut [Item], spaced: bool, marks: bool) {
        for l in &self.subst {
            if l.optional && spaced {
                continue;
            }
            let mut i = 0;
            while i < items.len() {
                if items[i].count != 0 {
                    for &(kind, at) in &l.subs {
                        if subst(d, kind, at, l.alternate, items, i).is_some() {
                            break;
                        }
                    }
                }
                i += 1;
            }
        }
        if marks && self.has_marks() {
            for i in 1..items.len() {
                if items[i].count != 0 {
                    items[i].on = self.attach(d, items, i);
                }
            }
        }
        if self.seen.is_empty() {
            return;
        }
        let mut prev: Option<usize> = None;
        for i in 0..items.len() {
            if items[i].count == 0 {
                continue;
            }
            if let Some(p) = prev {
                items[p].kern = self.pair(d, items[p].gid, items[i].gid);
            }
            prev = Some(i);
        }
    }

    fn pair(&self, d: &[u8], a: u16, b: u16) -> i32 {
        let key = (a as u32) << 16 | b as u32;
        let slot = &self.seen[(a as usize * 31 ^ b as usize) % SLOTS];
        let (known, v) = slot.get();
        if known == key {
            return v as i32;
        }
        let mut sum = 0i32;
        for l in &self.pos {
            // 先に当てはまった表だけが効く
            if let Some(v) = l.subs.iter().find_map(|&(_, at)| self.pair_in(d, at, a, b)) {
                sum = sum.saturating_add(v);
            }
        }
        for &(at, n) in &self.kern {
            let (mut lo, mut hi) = (0, n);
            while lo < hi {
                let mid = (lo + hi) / 2;
                let Some(k) = be32(d, at + mid * 6) else { break };
                if k == key {
                    sum = sum.saturating_add(bei16(d, at + mid * 6 + 4).unwrap_or(0) as i32);
                    break;
                }
                if k < key { lo = mid + 1 } else { hi = mid }
            }
        }
        let v = sum.clamp(i16::MIN as i32, i16::MAX as i32) as i16;
        if key != VACANT {
            slot.set((key, v));
        }
        v as i32
    }

    fn pair_in(&self, d: &[u8], at: usize, a: u16, b: u16) -> Option<i32> {
        let index = covered(d, at + be16(d, at + 2)? as usize, a)?;
        let (f1, f2) = (be16(d, at + 4)?, be16(d, at + 6)?);
        let (s1, s2) = (f1.count_ones() as usize * 2, f2.count_ones() as usize * 2);
        if be16(d, at)? == 1 {
            if index >= be16(d, at + 8)? as usize {
                return None;
            }
            let set = at + be16(d, at + 10 + index * 2)? as usize;
            let (mut lo, mut hi) = (0, be16(d, set)? as usize);
            while lo < hi {
                let mid = (lo + hi) / 2;
                let r = set + 2 + mid * (2 + s1 + s2);
                let g = be16(d, r)?;
                if g == b {
                    return self.value(d, r + 2, f1, set);
                }
                if g < b { lo = mid + 1 } else { hi = mid }
            }
            return None;
        }
        let (c1, c2) = (class(d, at + be16(d, at + 8)? as usize, a)?, class(d, at + be16(d, at + 10)? as usize, b)?);
        let (n1, n2) = (be16(d, at + 12)? as usize, be16(d, at + 14)? as usize);
        if c1 >= n1 || c2 >= n2 {
            return None;
        }
        self.value(d, at + 16 + (c1 * n2 + c2) * (s1 + s2), f1, at)
    }

    // 送り幅に足す分
    fn value(&self, d: &[u8], at: usize, format: u16, base: usize) -> Option<i32> {
        let field = |bit: u16| at + (format & (bit - 1)).count_ones() as usize * 2;
        let mut v = if format & 4 != 0 { bei16(d, field(4))? as i32 } else { 0 };
        if format & 0x40 != 0
            && let Some((store_at, store)) = &self.store
        {
            let p = be16(d, field(0x40))? as usize;
            if p != 0 && be16(d, base + p + 4)? == 0x8000 {
                let delta = store.delta(d, *store_at, be16(d, base + p)? as usize, be16(d, base + p + 2)? as usize);
                v += var::round(delta.unwrap_or(0.0));
            }
        }
        Some(v)
    }
}

// items[i] から始まる並びを置き換える。当てはまらなければ None
fn subst(d: &[u8], kind: u16, at: usize, alternate: u32, items: &mut [Item], i: usize) -> Option<()> {
    let gid = items[i].gid;
    let index = covered(d, at + be16(d, at + 2)? as usize, gid)?;
    let to = match kind {
        1 if be16(d, at)? == 1 => gid.wrapping_add(be16(d, at + 4)?),
        1 if index < be16(d, at + 4)? as usize => be16(d, at + 6 + index * 2)?,
        3 if index < be16(d, at + 4)? as usize => {
            let set = at + be16(d, at + 6 + index * 2)? as usize;
            let k = alternate.checked_sub(1)? as usize;
            if k >= be16(d, set)? as usize {
                return None;
            }
            be16(d, set + 2 + k * 2)?
        }
        4 if index < be16(d, at + 4)? as usize => {
            let set = at + be16(d, at + 6 + index * 2)? as usize;
            for k in 0..be16(d, set)? as usize {
                let l = set + be16(d, set + 2 + k * 2)? as usize;
                let (to, n) = (be16(d, l)?, be16(d, l + 2)? as usize);
                // 残りの字が、この順に続くか
                let (mut j, mut matched) = (i, 1);
                while matched < n {
                    j += 1;
                    while items.get(j).is_some_and(|s| s.count == 0) {
                        j += 1;
                    }
                    if items.get(j).is_none_or(|s| Some(s.gid) != be16(d, l + 4 + (matched - 1) * 2)) {
                        break;
                    }
                    matched += 1;
                }
                if matched == n && n > 0 {
                    for s in &mut items[i + 1..=j] {
                        s.count = 0;
                    }
                    let rest = items[j + 1..].iter().position(|s| s.count != 0).unwrap_or(items.len() - j - 1);
                    items[i] = Item { gid: to, changed: true, count: (j + 1 + rest - i) as u16, kern: 0, on: None };
                    return Some(());
                }
            }
            return None;
        }
        _ => return None,
    };
    items[i].gid = to;
    items[i].changed = true;
    Some(())
}

// kern 表の、横書きの組の並び
fn old_kern(d: &[u8], at: usize) -> Option<Vec<(usize, usize)>> {
    if be16(d, at)? != 0 {
        return None;
    }
    let mut out = Vec::new();
    let mut p = at + 4;
    for _ in 0..be16(d, at + 2)?.min(16) {
        let (len, coverage) = (be16(d, p + 2)? as usize, be16(d, p + 4)?);
        if coverage & 0xFF07 == 1 {
            out.push((p + 14, be16(d, p + 6)? as usize));
        }
        p += len.max(6);
    }
    Some(out)
}
