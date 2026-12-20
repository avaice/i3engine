//! 通常の MP4 の標本表（stbl）。時間は run 長で持ち、メモリを抑える
use crate::reader::Reader;
use crate::{Error, MAX_SAMPLES, Result};
use alloc::vec::Vec;

#[derive(Clone, Copy, Debug)]
struct SttsRun {
    first: u32,
    dts: u64,
    delta: u32,
}

#[derive(Clone, Copy, Debug)]
struct CttsRun {
    first: u32,
    off: i32,
}

/// 標本 1 つの情報（時間はトラックの timescale 単位）
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SampleInfo {
    pub offset: u64,
    pub size: u32,
    pub dts: i64,
    pub pts: i64,
    pub duration: u32,
    pub keyframe: bool,
}

/// 標本表。標本 1 つあたり約 12 バイト
#[derive(Clone, Debug, Default)]
pub struct SampleTable {
    count: u32,
    sizes: Vec<u32>,
    const_size: u32,
    offsets: Vec<u64>,
    stts: Vec<SttsRun>,
    ctts: Vec<CttsRun>,
    /// 同期標本（0 始まり、昇順）。None なら全て同期
    sync: Option<Vec<u32>>,
}

/// 箱の項目数が中身に収まるか確かめる
fn check_entries(n: u32, entry: usize, left: usize) -> Result<usize> {
    let n = n as usize;
    match n.checked_mul(entry) {
        Some(b) if b <= left => Ok(n),
        _ => Err(Error::Malformed("entry count")),
    }
}

/// stbl の中の各箱（stsd 以外）
#[derive(Default)]
pub struct StblBoxes<'a> {
    pub stts: Option<&'a [u8]>,
    pub ctts: Option<&'a [u8]>,
    pub stsc: Option<&'a [u8]>,
    pub stsz: Option<&'a [u8]>,
    pub stco: Option<&'a [u8]>,
    pub co64: Option<&'a [u8]>,
    pub stss: Option<&'a [u8]>,
}

impl SampleTable {
    pub fn len(&self) -> usize {
        self.count as usize
    }
    pub fn is_empty(&self) -> bool {
        self.count == 0
    }

    pub(crate) fn build(b: &StblBoxes) -> Result<SampleTable> {
        let mut t = SampleTable::default();
        // stsz
        let Some(stsz) = b.stsz else { return Ok(t) };
        let mut r = Reader::new(stsz);
        r.full()?;
        let const_size = r.u32()?;
        let count = r.u32()?;
        if count > MAX_SAMPLES {
            return Err(Error::TooLarge);
        }
        if const_size == 0 {
            let n = check_entries(count, 4, r.left())?;
            t.sizes.reserve_exact(n);
            for _ in 0..n {
                t.sizes.push(r.u32()?);
            }
        }
        t.const_size = const_size;
        t.count = count;
        // stts
        let mut r = Reader::new(b.stts.ok_or(Error::Malformed("no stts"))?);
        r.full()?;
        let n = r.u32()?;
        let n = check_entries(n, 8, r.left())?;
        let mut first = 0u64;
        let mut dts = 0u64;
        for _ in 0..n {
            let c = r.u32()?;
            let d = r.u32()?;
            if c == 0 {
                continue;
            }
            if first >= count as u64 {
                break;
            }
            t.stts.push(SttsRun { first: first as u32, dts, delta: d });
            first += c as u64;
            dts = dts.saturating_add(c as u64 * d as u64);
        }
        if first < count as u64 {
            return Err(Error::Malformed("stts short"));
        }
        // ctts
        if let Some(c) = b.ctts {
            let mut r = Reader::new(c);
            r.full()?;
            let n = r.u32()?;
            let n = check_entries(n, 8, r.left())?;
            let mut first = 0u64;
            for _ in 0..n {
                let c = r.u32()?;
                let o = r.i32()?;
                if c == 0 {
                    continue;
                }
                if first >= count as u64 {
                    break;
                }
                // 同じ値が続くなら畳む
                if t.ctts.last().map(|l| l.off) != Some(o) {
                    t.ctts.push(CttsRun { first: first as u32, off: o });
                }
                first += c as u64;
            }
        }
        // stss
        if let Some(s) = b.stss {
            let mut r = Reader::new(s);
            r.full()?;
            let n = r.u32()?;
            let n = check_entries(n, 4, r.left())?;
            let mut v = Vec::with_capacity(n);
            let mut prev = 0u32;
            for _ in 0..n {
                let e = r.u32()?;
                if e == 0 || e <= prev {
                    return Err(Error::Malformed("stss order"));
                }
                prev = e;
                if e <= count {
                    v.push(e - 1);
                }
            }
            t.sync = Some(v);
        }
        // stsc + stco/co64 → 標本ごとの位置
        let mut chunks: Vec<u64> = Vec::new();
        if let Some(c) = b.stco {
            let mut r = Reader::new(c);
            r.full()?;
            let n = r.u32()?;
            let n = check_entries(n, 4, r.left())?;
            chunks.reserve_exact(n);
            for _ in 0..n {
                chunks.push(r.u32()? as u64);
            }
        } else if let Some(c) = b.co64 {
            let mut r = Reader::new(c);
            r.full()?;
            let n = r.u32()?;
            let n = check_entries(n, 8, r.left())?;
            chunks.reserve_exact(n);
            for _ in 0..n {
                chunks.push(r.u64()?);
            }
        } else if count > 0 {
            return Err(Error::Malformed("no stco"));
        }
        let mut stsc: Vec<(u32, u32)> = Vec::new(); // (first_chunk, samples_per_chunk)
        if let Some(c) = b.stsc {
            let mut r = Reader::new(c);
            r.full()?;
            let n = r.u32()?;
            let n = check_entries(n, 12, r.left())?;
            for _ in 0..n {
                let fc = r.u32()?;
                let spc = r.u32()?;
                r.u32()?;
                if fc == 0 || stsc.last().is_some_and(|l| l.0 >= fc) {
                    return Err(Error::Malformed("stsc order"));
                }
                stsc.push((fc, spc));
            }
        } else if count > 0 {
            return Err(Error::Malformed("no stsc"));
        }
        t.offsets.reserve_exact(count as usize);
        let mut si = 0usize; // 現在の stsc 項目
        let mut idx = 0u32;
        for (ci, &co) in chunks.iter().enumerate() {
            if idx >= count {
                break;
            }
            let cn = ci as u32 + 1;
            while si + 1 < stsc.len() && stsc[si + 1].0 <= cn {
                si += 1;
            }
            let spc = stsc.get(si).map(|s| s.1).unwrap_or(0);
            let mut off = co;
            for _ in 0..spc {
                if idx >= count {
                    break;
                }
                t.offsets.push(off);
                off = off.saturating_add(t.size_of(idx as usize) as u64);
                idx += 1;
            }
        }
        if idx < count {
            return Err(Error::Malformed("chunks short"));
        }
        Ok(t)
    }

    fn size_of(&self, i: usize) -> u32 {
        if self.const_size != 0 { self.const_size } else { self.sizes.get(i).copied().unwrap_or(0) }
    }

    fn stts_run(&self, i: u32) -> &SttsRun {
        let k = self.stts.partition_point(|r| r.first <= i);
        &self.stts[k.saturating_sub(1)]
    }

    pub fn dts(&self, i: usize) -> Option<i64> {
        if i >= self.len() {
            return None;
        }
        let r = self.stts_run(i as u32);
        Some(r.dts.saturating_add((i as u64 - r.first as u64) * r.delta as u64) as i64)
    }

    fn cts_off(&self, i: usize) -> i32 {
        if self.ctts.is_empty() {
            return 0;
        }
        let k = self.ctts.partition_point(|r| r.first <= i as u32);
        if k == 0 { 0 } else { self.ctts[k - 1].off }
    }

    pub fn is_keyframe(&self, i: usize) -> bool {
        match &self.sync {
            None => true,
            Some(v) => v.binary_search(&(i as u32)).is_ok(),
        }
    }

    pub fn info(&self, i: usize) -> Option<SampleInfo> {
        let dts = self.dts(i)?;
        Some(SampleInfo {
            offset: self.offsets[i],
            size: self.size_of(i),
            dts,
            pts: dts.wrapping_add(self.cts_off(i) as i64),
            duration: self.stts_run(i as u32).delta,
            keyframe: self.is_keyframe(i),
        })
    }

    fn pts(&self, i: usize) -> i64 {
        self.dts(i).unwrap_or(0).wrapping_add(self.cts_off(i) as i64)
    }

    /// 提示時刻 `pts` 以前で最後の同期標本の番号。`pts` が最初の同期標本より前なら最初のもの
    pub fn seek_keyframe(&self, pts: i64) -> Option<usize> {
        if self.is_empty() {
            return None;
        }
        match &self.sync {
            None => {
                let k = partition(self.len(), |i| self.pts(i) <= pts);
                Some(k.saturating_sub(1))
            }
            Some(v) => {
                if v.is_empty() {
                    return None;
                }
                let k = partition(v.len(), |j| self.pts(v[j] as usize) <= pts);
                Some(v[k.saturating_sub(1)] as usize)
            }
        }
    }

    /// 復号時刻 `dts` 以前で最後の標本の番号
    pub fn find_by_dts(&self, dts: i64) -> Option<usize> {
        if self.is_empty() || dts < 0 {
            return None;
        }
        let t = dts as u64;
        let k = self.stts.partition_point(|r| r.dts <= t);
        let r = &self.stts[k.saturating_sub(1)];
        let i = if r.delta == 0 { r.first as u64 } else { r.first as u64 + (t - r.dts) / r.delta as u64 };
        Some((i as usize).min(self.len() - 1))
    }
}

fn partition(n: usize, mut pred: impl FnMut(usize) -> bool) -> usize {
    let (mut lo, mut hi) = (0, n);
    while lo < hi {
        let mid = (lo + hi) / 2;
        if pred(mid) { lo = mid + 1 } else { hi = mid }
    }
    lo
}
