//! コードポイント集合 (範囲の列) と、実行時の高速な判定用クラス。

use alloc::vec::Vec;

pub const MAX_CP: u32 = 0x10FFFF;

/// 昇順・非重複・非隣接の範囲 (両端含む) の集合
#[derive(Clone, Default, Debug, PartialEq, Eq)]
pub struct CharSet {
    pub r: Vec<(u32, u32)>,
}

impl CharSet {
    pub fn new() -> Self {
        CharSet { r: Vec::new() }
    }

    pub fn from_ranges(v: &[(u32, u32)]) -> Self {
        let mut s = CharSet { r: v.to_vec() };
        s.normalize();
        s
    }

    pub fn single(c: u32) -> Self {
        CharSet { r: alloc::vec![(c, c)] }
    }

    /// 末尾に追加する (normalize するまで不変条件は崩れる)
    pub fn push(&mut self, a: u32, b: u32) {
        self.r.push((a, b));
    }

    pub fn normalize(&mut self) {
        if self.r.len() < 2 {
            return;
        }
        self.r.sort_unstable();
        let mut w = 0;
        for i in 1..self.r.len() {
            let (a, b) = self.r[i];
            if a <= self.r[w].1.saturating_add(1) {
                if b > self.r[w].1 {
                    self.r[w].1 = b;
                }
            } else {
                w += 1;
                self.r[w] = (a, b);
            }
        }
        self.r.truncate(w + 1);
    }

    pub fn union(&mut self, o: &CharSet) {
        self.r.extend_from_slice(&o.r);
        self.normalize();
    }

    pub fn contains(&self, c: u32) -> bool {
        let r = &self.r;
        let (mut lo, mut hi) = (0, r.len());
        while lo < hi {
            let m = (lo + hi) / 2;
            if c < r[m].0 {
                hi = m;
            } else if c > r[m].1 {
                lo = m + 1;
            } else {
                return true;
            }
        }
        false
    }

    pub fn invert(&self) -> CharSet {
        let mut out = Vec::with_capacity(self.r.len() + 1);
        let mut next = 0u32;
        for &(a, b) in &self.r {
            if a > next {
                out.push((next, a - 1));
            }
            next = b + 1;
        }
        if next <= MAX_CP {
            out.push((next, MAX_CP));
        }
        CharSet { r: out }
    }

    pub fn intersect(&self, o: &CharSet) -> CharSet {
        let mut out = Vec::new();
        let (mut i, mut j) = (0, 0);
        while i < self.r.len() && j < o.r.len() {
            let (a1, b1) = self.r[i];
            let (a2, b2) = o.r[j];
            let a = a1.max(a2);
            let b = b1.min(b2);
            if a <= b {
                out.push((a, b));
            }
            if b1 < b2 {
                i += 1;
            } else {
                j += 1;
            }
        }
        CharSet { r: out }
    }

    pub fn subtract(&self, o: &CharSet) -> CharSet {
        self.intersect(&o.invert())
    }

    pub fn is_empty(&self) -> bool {
        self.r.is_empty()
    }

    pub fn is_full(&self) -> bool {
        self.r.len() == 1 && self.r[0] == (0, MAX_CP)
    }
}

/// 実行時の判定用。128 未満はビットマップ、それ以上は二分探索
#[derive(Debug)]
pub struct Class {
    bits: [u32; 4],
    hi: Vec<(u32, u32)>,
}

impl Class {
    pub fn new(s: &CharSet) -> Class {
        let mut bits = [0u32; 4];
        let mut hi = Vec::new();
        for &(a, b) in &s.r {
            if a < 128 {
                for c in a..=b.min(127) {
                    bits[(c >> 5) as usize] |= 1 << (c & 31);
                }
            }
            if b >= 128 {
                hi.push((a.max(128), b));
            }
        }
        Class { bits, hi }
    }

    #[inline(always)]
    pub fn has(&self, c: u32) -> bool {
        if c < 128 {
            return self.bits[(c >> 5) as usize] >> (c & 31) & 1 != 0;
        }
        self.has_hi(c)
    }

    fn has_hi(&self, c: u32) -> bool {
        let r = &self.hi;
        let (mut lo, mut hi) = (0, r.len());
        while lo < hi {
            let m = (lo + hi) / 2;
            if c < r[m].0 {
                hi = m;
            } else if c > r[m].1 {
                lo = m + 1;
            } else {
                return true;
            }
        }
        false
    }
}
