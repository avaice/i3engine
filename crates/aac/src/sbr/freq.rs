//! 周波数帯域の表（4.6.18.3）
use super::parse::Header;
use super::tables::START_OFFSET;
use crate::math::{exp2, log2, nint};

/// 高音域の帯域数の上限
pub const MAX_BANDS: usize = 48;

/// 帯域の境目の列
#[derive(Clone, Copy)]
pub struct Table<const N: usize> {
    v: [u8; N],
    /// 境目の数
    len: usize,
}

impl<const N: usize> Table<N> {
    const EMPTY: Table<N> = Table { v: [0; N], len: 0 };

    fn push(&mut self, x: i32) -> Option<()> {
        *self.v.get_mut(self.len)? = u8::try_from(x).ok()?;
        self.len += 1;
        Some(())
    }
    /// `first` から幅 `widths` を順に足す
    fn accumulate(&mut self, first: i32, widths: &[i32]) -> Option<()> {
        let mut x = first;
        self.push(x)?;
        for &w in widths {
            if w <= 0 {
                return None;
            }
            x += w;
            self.push(x)?;
        }
        Some(())
    }
    fn remove(&mut self, i: usize) {
        self.v.copy_within(i + 1..self.len, i);
        self.len -= 1;
    }
    pub fn edges(&self) -> &[u8] {
        &self.v[..self.len]
    }
    /// 帯域の数
    pub fn bands(&self) -> usize {
        self.len.saturating_sub(1)
    }
    pub fn at(&self, i: usize) -> usize {
        self.v[i] as usize
    }
}

#[derive(Clone, Copy, Default)]
pub struct Patch {
    /// 写す元の最初の帯域
    pub from: usize,
    pub count: usize,
}

#[derive(Clone, Copy)]
pub struct Bands {
    /// 高い分解能・低い分解能の包絡
    pub high: Table<49>,
    pub low: Table<49>,
    pub noise: Table<6>,
    pub limiter: Table<64>,
    /// 高音域の最初の帯域と、帯域の数
    pub kx: usize,
    pub m: usize,
    pub patches: [Patch; 5],
    pub patch_count: usize,
}

impl Bands {
    /// `rate` は SBR の周波数（コアの 2 倍）
    pub fn new(h: &Header, rate: u32) -> Option<Bands> {
        let (master, k0, k2) = master(h, rate)?;
        let xover = h.xover_band as usize;
        if xover >= master.bands() {
            return None;
        }
        let (mut high, mut low) = (Table::EMPTY, Table::EMPTY);
        for &e in &master.edges()[xover..] {
            high.push(e as i32)?;
        }
        let odd = high.bands() & 1;
        low.push(high.at(0) as i32)?;
        for k in 1..=high.bands().div_ceil(2) {
            low.push(high.at(2 * k - odd) as i32)?;
        }
        let kx = high.at(0);
        let m = high.at(high.bands()) - kx;
        if kx > 32 || m > MAX_BANDS || kx + m > 64 {
            return None;
        }

        let nq = nint(h.noise_bands as f64 * log2(k2 as f64 / kx as f64)).max(1) as usize;
        if nq > 5 || nq > low.bands() {
            return None;
        }
        let mut noise = Table::EMPTY;
        let mut i = 0;
        noise.push(kx as i32)?;
        for k in 1..=nq {
            i += (low.bands() - i) / (nq + 1 - k);
            noise.push(low.at(i) as i32)?;
        }

        let (patches, patch_count) = patches(&master, k0 as usize, kx, m, rate)?;
        let limiter = limiter(h, &low, kx, &patches[..patch_count])?;
        Some(Bands { high, low, noise, limiter, kx, m, patches, patch_count })
    }

    pub fn envelope(&self, high: bool) -> &Table<49> {
        if high { &self.high } else { &self.low }
    }
}

/// k0 から k1 までを等比に分けた幅（昇順）
fn geometric(k0: i32, k1: i32, count: usize, out: &mut [i32; 64]) -> Option<&mut [i32]> {
    let v = out.get_mut(..count)?;
    let ratio = log2(k1 as f64 / k0 as f64);
    let edge = |k: usize| nint(k0 as f64 * exp2(ratio * k as f64 / count as f64));
    for (k, v) in v.iter_mut().enumerate() {
        *v = edge(k + 1) - edge(k);
    }
    v.sort_unstable();
    Some(v)
}

/// 主となる表と k0、k2
fn master(h: &Header, rate: u32) -> Option<(Table<65>, i32, i32)> {
    let base = match rate {
        ..32000 => 3000.0,
        32000..64000 => 4000.0,
        _ => 5000.0,
    };
    let start_min = nint(base * 128.0 / rate as f64);
    let stop_min = nint(2.0 * base * 128.0 / rate as f64);
    let row = [16000, 22050, 24000, 32000, 64000].iter().position(|&r| rate <= r).unwrap_or(5);
    let k0 = start_min + START_OFFSET[row][h.start_freq as usize] as i32;
    if k0 <= 0 {
        return None;
    }
    let k2 = match h.stop_freq {
        14 => 2 * k0,
        15 => 3 * k0,
        n => {
            let mut buf = [0; 64];
            stop_min + geometric(stop_min, 64, 13, &mut buf)?[..n as usize].iter().sum::<i32>()
        }
    }
    .min(64);
    let span = match rate {
        ..=32000 => 48,
        32001..=44100 => 35,
        _ => 32,
    };
    if k2 <= k0 || k2 - k0 > span {
        return None;
    }

    let mut t = Table::EMPTY;
    if h.freq_scale == 0 {
        let dk = 1 + h.alter_scale as i32;
        let count = if h.alter_scale { 2 * ((k2 - k0 + 2) / 4) } else { 2 * ((k2 - k0) / 2) } as usize;
        if count == 0 {
            return None;
        }
        let mut w = [dk; 64];
        let w = &mut w[..count];
        let mut diff = k2 - k0 - count as i32 * dk;
        let mut k = if diff < 0 { 0 } else { count - 1 };
        while diff != 0 {
            let s = diff.signum();
            *w.get_mut(k)? += s;
            k = if s < 0 { k + 1 } else { k.wrapping_sub(1) };
            diff -= s;
        }
        t.accumulate(k0, w)?;
        return Some((t, k0, k2));
    }

    let per_octave = [12.0, 10.0, 8.0][h.freq_scale as usize - 1];
    let two = k2 as f64 / k0 as f64 > 2.2449;
    let k1 = if two { 2 * k0 } else { k2 };
    let count = |a: i32, b: i32, warp: f64| 2 * nint(per_octave * log2(b as f64 / a as f64) / (2.0 * warp)) as usize;
    let mut buf = [0; 64];
    let w0 = geometric(k0, k1, count(k0, k1, 1.0), &mut buf)?;
    let last = *w0.last()?;
    t.accumulate(k0, w0)?;
    if two {
        let mut buf = [0; 64];
        let w1 = geometric(k1, k2, count(k1, k2, if h.alter_scale { 1.3 } else { 1.0 }), &mut buf)?;
        let n = w1.len().checked_sub(1)?;
        if w1[0] < last {
            // 境目で幅が狭くならないようにする
            let change = (last - w1[0]).min((w1[n] - w1[0]) / 2);
            w1[0] += change;
            w1[n] -= change;
            w1.sort_unstable();
        }
        t.len -= 1;
        t.accumulate(k1, w1)?;
    }
    Some((t, k0, k2))
}

/// 低い帯域のどこを写すか（4.6.18.6.3）
fn patches(master: &Table<65>, k0: usize, kx: usize, m: usize, rate: u32) -> Option<([Patch; 5], usize)> {
    let goal = nint(2.048e6 / rate as f64) as usize;
    let n = master.bands();
    let mut k = if goal < kx + m { master.edges().iter().position(|&e| e as usize >= goal)? } else { n };
    let (mut msb, mut usb) = (k0, kx);
    let mut out = [Patch::default(); 5];
    let mut count = 0;
    // 1 回ごとに必ず進むので、帯域の数より多く回らない
    for _ in 0..=2 * n {
        let mut j = k;
        let (sb, odd) = loop {
            let sb = master.at(j);
            let odd = (sb + k0) & 1;
            if sb + odd < k0 + msb {
                break (sb, odd);
            }
            j = j.checked_sub(1)?;
        };
        let width = sb.saturating_sub(usb);
        if width > 0 {
            let p = out.get_mut(count)?;
            *p = Patch { from: (k0 - odd).checked_sub(width)?, count: width };
            count += 1;
            usb = sb;
            msb = sb;
        } else {
            msb = kx;
        }
        if master.at(k).saturating_sub(sb) < 3 {
            k = n;
        }
        if sb == kx + m {
            if count > 1 && out[count - 1].count < 3 {
                count -= 1;
            }
            return Some((out, count));
        }
    }
    None
}

/// 利得を抑える帯域（4.6.18.3.2.3）
fn limiter(h: &Header, low: &Table<49>, kx: usize, patches: &[Patch]) -> Option<Table<64>> {
    let mut t = Table::EMPTY;
    if h.limiter_bands == 0 {
        t.push(kx as i32)?;
        t.push(low.at(low.bands()) as i32)?;
        return Some(t);
    }
    let per_octave = [1.2, 2.0, 3.0][h.limiter_bands as usize - 1];
    let mut border = [0u8; 6];
    let mut x = kx;
    border[0] = kx as u8;
    for (b, p) in border[1..].iter_mut().zip(patches) {
        x += p.count;
        *b = x as u8;
    }
    // 最後の写しが省かれても、高音域の終わりを境目とする
    border[patches.len()] = low.at(low.bands()) as u8;
    let border = &border[..=patches.len()];
    for &e in low.edges().iter().chain(&border[1..border.len().max(2) - 1]) {
        t.push(e as i32)?;
    }
    t.v[..t.len].sort_unstable();
    let mut k = 1;
    while k < t.len {
        let (a, b) = (t.v[k - 1], t.v[k]);
        if a != b && log2(b as f64 / a as f64) * per_octave >= 0.49 {
            k += 1;
        } else if a == b || !border.contains(&b) {
            t.remove(k);
        } else if !border.contains(&a) {
            t.remove(k - 1);
        } else {
            k += 1;
        }
    }
    Some(t)
}
