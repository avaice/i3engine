//! SBR の拡張データの読み取り（4.4.2.8）
use super::freq::{Bands, MAX_BANDS};
use super::ps::Ps;
use super::tables as t;
use crate::bits::Bits;
use crate::huff::Table;
use crate::math::exp2_half;
use alloc::boxed::Box;

#[derive(Clone, Copy, PartialEq, Eq)]
pub struct Header {
    pub amp_res: bool,
    pub start_freq: u8,
    pub stop_freq: u8,
    pub xover_band: u8,
    pub freq_scale: u8,
    pub alter_scale: bool,
    pub noise_bands: u8,
    pub limiter_bands: u8,
    pub limiter_gains: u8,
    pub interpol_freq: bool,
    pub smoothing_off: bool,
}

impl Header {
    fn read(br: &mut Bits) -> Header {
        let mut h = Header {
            amp_res: br.bit(),
            start_freq: br.read(4) as u8,
            stop_freq: br.read(4) as u8,
            xover_band: br.read(3) as u8,
            freq_scale: 2,
            alter_scale: true,
            noise_bands: 2,
            limiter_bands: 2,
            limiter_gains: 2,
            interpol_freq: true,
            smoothing_off: true,
        };
        br.skip(2);
        let (extra1, extra2) = (br.bit(), br.bit());
        if extra1 {
            h.freq_scale = br.read(2) as u8;
            h.alter_scale = br.bit();
            h.noise_bands = br.read(2) as u8;
        }
        if extra2 {
            h.limiter_bands = br.read(2) as u8;
            h.limiter_gains = br.read(2) as u8;
            h.interpol_freq = br.bit();
            h.smoothing_off = br.bit();
        }
        h
    }

    /// 帯域の表が同じになる
    fn same_bands(&self, o: &Header) -> bool {
        let key = |h: &Header| (h.start_freq, h.stop_freq, h.xover_band, h.freq_scale, h.alter_scale, h.noise_bands);
        key(self) == key(o)
    }
}

/// 時間の区切り。単位は 2 段（SBR の周波数で 128 標本）
#[derive(Clone, Copy, Default)]
pub struct Grid {
    pub envelopes: usize,
    pub edges: [u8; 6],
    /// 包絡ごとに、高い分解能か
    pub high: [bool; 5],
    pub noises: usize,
    pub noise_edges: [u8; 3],
    /// 立ち上がりのある包絡
    pub attack: Option<usize>,
    amp_res: bool,
}

impl Grid {
    fn read(br: &mut Bits, amp_res: bool) -> Option<Grid> {
        let mut g = Grid { amp_res, ..Grid::default() };
        let class = br.read(2);
        if class == 0 {
            let n = 1usize << br.read(2);
            if n > 4 {
                return None;
            }
            g.envelopes = n;
            g.amp_res &= n > 1;
            g.high[..n].fill(br.bit());
            for (i, e) in g.edges[..=n].iter_mut().enumerate() {
                *e = (16 / n * i) as u8;
            }
            g.set_noise(n / 2);
            return Some(g);
        }
        let (lead_var, trail_var) = (class & 2 != 0, class & 1 != 0);
        let first = if lead_var { br.read(2) } else { 0 };
        let last = 16 + if trail_var { br.read(2) } else { 0 };
        let leads = if lead_var { br.read(2) as usize } else { 0 };
        let trails = if trail_var { br.read(2) as usize } else { 0 };
        let n = leads + trails + 1;
        if n > 5 {
            return None;
        }
        g.envelopes = n;
        g.edges[0] = first as u8;
        g.edges[n] = last as u8;
        for i in 1..=leads {
            g.edges[i] = g.edges[i - 1] + 2 * br.read(2) as u8 + 2;
        }
        for i in 0..trails {
            g.edges[n - 1 - i] = g.edges[n - i].checked_sub(2 * br.read(2) as u8 + 2)?;
        }
        if !g.edges[..=n].is_sorted_by(|a, b| a < b) {
            return None;
        }
        let pointer = br.read(usize::BITS - n.leading_zeros()) as usize;
        if pointer > n + 1 {
            return None;
        }
        for i in 0..n {
            g.high[if lead_var { i } else { n - 1 - i }] = br.bit();
        }
        let middle;
        if trail_var {
            g.attack = (pointer > 0).then(|| n + 1 - pointer);
            middle = if pointer > 1 { n + 1 - pointer } else { n - 1 };
        } else {
            g.attack = (pointer > 1).then(|| pointer - 1);
            middle = match pointer {
                0 => 1,
                1 => n - 1,
                p => p - 1,
            };
        }
        g.set_noise(middle);
        Some(g)
    }

    fn set_noise(&mut self, middle: usize) {
        let n = self.envelopes;
        self.noises = if n > 1 { 2 } else { 1 };
        self.noise_edges[0] = self.edges[0];
        self.noise_edges[1] = self.edges[middle.min(n)];
        self.noise_edges[self.noises] = self.edges[n];
    }
}

/// 1 チャンネルの 1 フレーム分
pub struct ChannelData {
    pub grid: Grid,
    envelope_dt: [bool; 5],
    noise_dt: [bool; 2],
    pub inverse: [u8; 5],
    pub harmonics: [bool; MAX_BANDS],
    /// 量子化された値。0 番目は前のフレームの最後
    env: [[i16; MAX_BANDS]; 6],
    env_high: bool,
    noise: [[i16; 5]; 3],
    /// 前のフレームの値を差分の元にできる
    synced: bool,
    pub energy: [[f32; MAX_BANDS]; 5],
    pub noise_ratio: [[f32; 5]; 2],
}

impl ChannelData {
    pub fn new() -> ChannelData {
        ChannelData {
            grid: Grid::default(),
            envelope_dt: [false; 5],
            noise_dt: [false; 2],
            inverse: [0; 5],
            harmonics: [false; MAX_BANDS],
            env: [[0; MAX_BANDS]; 6],
            env_high: false,
            noise: [[0; 5]; 3],
            synced: false,
            energy: [[0.0; MAX_BANDS]; 5],
            noise_ratio: [[0.0; 5]; 2],
        }
    }

    pub fn lose_sync(&mut self) {
        self.synced = false;
    }

    fn read_dt(&mut self, br: &mut Bits) {
        for i in 0..self.grid.envelopes {
            self.envelope_dt[i] = br.bit();
        }
        for i in 0..self.grid.noises {
            self.noise_dt[i] = br.bit();
        }
    }

    fn read_inverse(&mut self, br: &mut Bits, bands: &Bands) {
        for v in &mut self.inverse[..bands.noise.bands()] {
            *v = br.read(2) as u8;
        }
    }

    fn read_harmonics(&mut self, br: &mut Bits, bands: &Bands) {
        self.harmonics.fill(false);
        if br.bit() {
            for v in &mut self.harmonics[..bands.high.bands()] {
                *v = br.bit();
            }
        }
    }

    /// `balance`: 左右の比（結合した 2 番目のチャンネル）
    fn read_envelope(&mut self, br: &mut Bits, huff: &Huff, bands: &Bands, balance: bool) -> Option<()> {
        let amp = self.grid.amp_res;
        let (time, freq) = &huff.envelope[balance as usize][amp as usize];
        let start_bits = 7 - amp as u32 - balance as u32;
        let step = 1 + balance as i16;
        for e in 0..self.grid.envelopes {
            let high = self.grid.high[e];
            let prev_high = if e == 0 { self.env_high } else { self.grid.high[e - 1] };
            let n = bands.envelope(high).bands();
            let (prev, cur) = self.env.split_at_mut(e + 1);
            let (prev, cur) = (&prev[e], &mut cur[0]);
            if self.envelope_dt[e] {
                let odd = bands.high.bands() & 1;
                for (k, v) in cur[..n].iter_mut().enumerate() {
                    let from = match (high, prev_high) {
                        (false, true) if k > 0 => 2 * k - odd,
                        (true, false) => (k + odd) / 2,
                        _ => k,
                    };
                    *v = prev[from] + step * time.delta(br)?;
                }
            } else {
                let mut x = step * br.read(start_bits) as i16;
                for (k, v) in cur[..n].iter_mut().enumerate() {
                    if k > 0 {
                        x += step * freq.delta(br)?;
                    }
                    *v = x;
                }
            }
            if cur[..n].iter().any(|v| !(0..=127).contains(v)) {
                return None;
            }
        }
        Some(())
    }

    fn read_noise(&mut self, br: &mut Bits, huff: &Huff, bands: &Bands, balance: bool) -> Option<()> {
        let (time, freq) = &huff.noise[balance as usize];
        let step = 1 + balance as i16;
        for e in 0..self.grid.noises {
            let (prev, cur) = self.noise.split_at_mut(e + 1);
            let cur = &mut cur[0][..bands.noise.bands()];
            let mut x = 0;
            for (k, v) in cur.iter_mut().enumerate() {
                x = if self.noise_dt[e] {
                    prev[e][k] + step * time.delta(br)?
                } else if k == 0 {
                    step * br.read(5) as i16
                } else {
                    x + step * freq.delta(br)?
                };
                if !(0..=30).contains(&x) {
                    return None;
                }
                *v = x;
            }
        }
        Some(())
    }

    /// 次のフレームの差分の元を残す。前のフレームが要るのになければ false
    fn finish(&mut self) -> bool {
        self.synced |= !self.envelope_dt[0] && !self.noise_dt[0];
        self.env[0] = self.env[self.grid.envelopes];
        self.env_high = self.grid.high[self.grid.envelopes - 1];
        self.noise[0] = self.noise[self.grid.noises];
        self.synced
    }
}

/// 差分のハフマン符号
struct Delta {
    table: Table,
    /// 差分 0 の記号
    zero: i16,
}

impl Delta {
    fn new(c: &t::Code) -> Delta {
        Delta { table: Table::build(c.codes.iter().copied(), c.bits), zero: c.bits.len() as i16 / 2 }
    }
    fn delta(&self, br: &mut Bits) -> Option<i16> {
        Some(self.table.decode(br)? as i16 - self.zero)
    }
}

/// (時間方向, 周波数方向)
type Pair = (Delta, Delta);

pub struct Huff {
    /// [左右の比か][3 dB 刻みか]
    envelope: [[Pair; 2]; 2],
    noise: [Pair; 2],
}

impl Huff {
    pub fn new() -> Huff {
        let p = |a, b| (Delta::new(a), Delta::new(b));
        Huff {
            envelope: [
                [p(&t::T_ENV_15, &t::F_ENV_15), p(&t::T_ENV_30, &t::F_ENV_30)],
                [p(&t::T_ENV_BAL_15, &t::F_ENV_BAL_15), p(&t::T_ENV_BAL_30, &t::F_ENV_BAL_30)],
            ],
            noise: [p(&t::T_NOISE_30, &t::F_ENV_30), p(&t::T_NOISE_BAL_30, &t::F_ENV_BAL_30)],
        }
    }
}

/// SCE か CPE に付いた SBR のデータ
pub struct ElementData {
    pub header: Option<Header>,
    pub bands: Option<Box<Bands>>,
    pub channels: [ChannelData; 2],
    /// 帯域の表が変わった
    pub reset: bool,
}

impl ElementData {
    pub fn new() -> ElementData {
        ElementData { header: None, bands: None, channels: [ChannelData::new(), ChannelData::new()], reset: false }
    }

    pub fn lose_sync(&mut self) {
        self.channels.iter_mut().for_each(ChannelData::lose_sync);
    }

    /// 高音域を作れるなら true。`rate` は SBR の周波数、`ps` はモノラルのときだけ渡す
    pub fn read(
        &mut self,
        br: &mut Bits,
        end: usize,
        huff: &Huff,
        rate: u32,
        stereo: bool,
        ps: Option<&mut Option<Box<Ps>>>,
    ) -> bool {
        self.reset = false;
        let ok = self.read_inner(br, huff, rate, stereo, ps).unwrap_or(false) && br.pos <= end;
        if !ok {
            self.lose_sync();
        }
        ok
    }

    fn read_inner(
        &mut self,
        br: &mut Bits,
        huff: &Huff,
        rate: u32,
        stereo: bool,
        ps: Option<&mut Option<Box<Ps>>>,
    ) -> Option<bool> {
        if br.bit() {
            let h = Header::read(br);
            if self.bands.is_none() || !self.header.is_some_and(|old| old.same_bands(&h)) {
                self.reset = true;
                self.lose_sync();
            }
            if self.reset || !self.header.is_some_and(|old| old.limiter_bands == h.limiter_bands) {
                self.bands = Bands::new(&h, rate).map(Box::new);
            }
            self.header = Some(h);
        }
        let amp_res = self.header?.amp_res;
        let bands = self.bands.as_deref()?;
        let [a, b] = &mut self.channels;
        if br.bit() {
            br.skip(if stereo { 8 } else { 4 });
        }
        let mut coupled = false;
        if !stereo {
            a.grid = Grid::read(br, amp_res)?;
            a.read_dt(br);
            a.read_inverse(br, bands);
            a.read_envelope(br, huff, bands, false)?;
            a.read_noise(br, huff, bands, false)?;
            a.read_harmonics(br, bands);
        } else {
            coupled = br.bit();
            a.grid = Grid::read(br, amp_res)?;
            b.grid = if coupled { a.grid } else { Grid::read(br, amp_res)? };
            a.read_dt(br);
            b.read_dt(br);
            a.read_inverse(br, bands);
            if coupled {
                b.inverse = a.inverse;
                a.read_envelope(br, huff, bands, false)?;
                a.read_noise(br, huff, bands, false)?;
                b.read_envelope(br, huff, bands, true)?;
                b.read_noise(br, huff, bands, true)?;
            } else {
                b.read_inverse(br, bands);
                a.read_envelope(br, huff, bands, false)?;
                b.read_envelope(br, huff, bands, false)?;
                a.read_noise(br, huff, bands, false)?;
                b.read_noise(br, huff, bands, false)?;
            }
            a.read_harmonics(br, bands);
            b.read_harmonics(br, bands);
        }
        if coupled {
            dequantize_coupled(a, b);
        } else {
            dequantize(a);
            if stereo {
                dequantize(b);
            }
        }
        let mut ok = a.finish();
        if stereo {
            ok &= b.finish();
        }
        if br.bit() {
            let mut n = br.read(4) as usize;
            if n == 15 {
                n += br.read(8) as usize;
            }
            let end = br.pos + 8 * n;
            // 拡張 2 がパラメトリックステレオ。ほかの拡張はない
            if n > 0
                && br.read(2) == 2
                && let Some(ps) = ps
            {
                ps.get_or_insert_with(|| Box::new(Ps::new())).read(br, end);
            }
        }
        Some(ok)
    }
}

/// 2^(n/2)。壊れた流れで後の計算があふれないように抑える（正しい流れでは 2^71 以下）
fn energy(n: i32) -> f32 {
    exp2_half(n.min(142))
}

fn dequantize(c: &mut ChannelData) {
    let step = if c.grid.amp_res { 2 } else { 1 };
    for (q, e) in c.env[1..].iter().zip(&mut c.energy).take(c.grid.envelopes) {
        for (&q, e) in q.iter().zip(e) {
            *e = energy(12 + q as i32 * step);
        }
    }
    for (q, r) in c.noise[1..].iter().zip(&mut c.noise_ratio).take(c.grid.noises) {
        for (&q, r) in q.iter().zip(r) {
            *r = exp2_half(2 * (6 - q as i32));
        }
    }
}

/// 左右の合計と比から、左と右を作る
fn dequantize_coupled(a: &mut ChannelData, b: &mut ChannelData) {
    let step = if a.grid.amp_res { 2 } else { 1 };
    let center = 24 / step;
    for i in 0..a.grid.envelopes {
        for k in 0..MAX_BANDS {
            let sum = energy(14 + a.env[i + 1][k] as i32 * step);
            let d = (b.env[i + 1][k] as i32 - center) * step;
            a.energy[i][k] = sum / (1.0 + exp2_half(-d));
            b.energy[i][k] = sum / (1.0 + exp2_half(d));
        }
    }
    for i in 0..a.grid.noises {
        for k in 0..5 {
            let sum = exp2_half(2 * (7 - a.noise[i + 1][k] as i32));
            let d = 2 * (b.noise[i + 1][k] as i32 - 12);
            a.noise_ratio[i][k] = sum / (1.0 + exp2_half(-d));
            b.noise_ratio[i][k] = sum / (1.0 + exp2_half(d));
        }
    }
}
