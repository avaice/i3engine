//! 時刻（マイクロ秒の整数）と時間の区間の一覧
use alloc::vec::Vec;

/// 1 秒（マイクロ秒）
pub const SEC: i64 = 1_000_000;
/// 無限大の代わり
pub const INF: i64 = i64::MAX / 4;

/// トラックの時間単位 → マイクロ秒（切り捨て。同じ値は常に同じ結果になる）
pub fn ticks_to_us(t: i64, timescale: u32) -> i64 {
    if timescale == 0 {
        return 0;
    }
    let v = (t as i128 * SEC as i128).div_euclid(timescale as i128);
    v.clamp(-INF as i128, INF as i128) as i64
}

/// 秒（f64）→ マイクロ秒。NaN は 0、無限大は ±INF
pub fn secs_to_us(s: f64) -> i64 {
    if s.is_nan() {
        return 0;
    }
    let v = s * SEC as f64;
    if v >= INF as f64 {
        INF
    } else if v <= -(INF as f64) {
        -INF
    } else {
        crate::math::round(v) as i64
    }
}

/// マイクロ秒 → 秒（INF は無限大）
pub fn us_to_secs(u: i64) -> f64 {
    if u >= INF {
        f64::INFINITY
    } else if u <= -INF {
        f64::NEG_INFINITY
    } else {
        u as f64 / SEC as f64
    }
}

/// 重ならない時間の区間 [start, end) の一覧（昇順）
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct TimeRanges {
    r: Vec<(i64, i64)>,
}

impl TimeRanges {
    pub fn new() -> Self {
        TimeRanges { r: Vec::new() }
    }
    pub fn len(&self) -> usize {
        self.r.len()
    }
    pub fn is_empty(&self) -> bool {
        self.r.is_empty()
    }
    /// i 番目の区間（マイクロ秒）
    pub fn get(&self, i: usize) -> Option<(i64, i64)> {
        self.r.get(i).copied()
    }
    pub fn iter(&self) -> impl Iterator<Item = (i64, i64)> + '_ {
        self.r.iter().copied()
    }
    /// TimeRanges.start(i)（秒）
    pub fn start(&self, i: usize) -> Option<f64> {
        self.r.get(i).map(|r| us_to_secs(r.0))
    }
    /// TimeRanges.end(i)（秒）
    pub fn end(&self, i: usize) -> Option<f64> {
        self.r.get(i).map(|r| us_to_secs(r.1))
    }
    pub fn first_start(&self) -> Option<i64> {
        self.r.first().map(|r| r.0)
    }
    pub fn last_end(&self) -> Option<i64> {
        self.r.last().map(|r| r.1)
    }

    /// 区間を足す。隙間が `tol` 以下なら 1 つにつなぐ
    pub fn add(&mut self, start: i64, end: i64, tol: i64) {
        if end <= start {
            return;
        }
        // 後ろに足すことが多い
        if let Some(last) = self.r.last_mut() {
            if start >= last.0 && start <= last.1 + tol {
                last.1 = last.1.max(end);
                return;
            }
            if start > last.1 + tol {
                self.r.push((start, end));
                return;
            }
        } else {
            self.r.push((start, end));
            return;
        }
        let mut s = start;
        let mut e = end;
        let mut out = Vec::with_capacity(self.r.len() + 1);
        let mut placed = false;
        for &(a, b) in &self.r {
            if b + tol < s {
                out.push((a, b));
            } else if e + tol < a {
                if !placed {
                    out.push((s, e));
                    placed = true;
                }
                out.push((a, b));
            } else {
                s = s.min(a);
                e = e.max(b);
            }
        }
        if !placed {
            out.push((s, e));
        }
        self.r = out;
    }

    /// 共通部分
    pub fn intersect(&self, o: &TimeRanges) -> TimeRanges {
        let mut out = Vec::new();
        let (mut i, mut j) = (0, 0);
        while i < self.r.len() && j < o.r.len() {
            let (a0, a1) = self.r[i];
            let (b0, b1) = o.r[j];
            let s = a0.max(b0);
            let e = a1.min(b1);
            if s < e {
                out.push((s, e));
            }
            if a1 < b1 {
                i += 1;
            } else {
                j += 1;
            }
        }
        TimeRanges { r: out }
    }

    /// 最後の区間の終わりを `end` まで延ばす（endOfStream のあと）
    pub fn extend_last(&mut self, end: i64) {
        if let Some(l) = self.r.last_mut() {
            l.1 = l.1.max(end);
        }
    }

    /// t を含む区間
    pub fn find(&self, t: i64) -> Option<(i64, i64)> {
        self.r.iter().copied().find(|&(a, b)| a <= t && t < b)
    }

    /// t より後に始まる最初の区間
    pub fn next_after(&self, t: i64) -> Option<(i64, i64)> {
        self.r.iter().copied().find(|&(a, _)| a > t)
    }
}
