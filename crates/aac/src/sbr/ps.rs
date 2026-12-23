//! パラメトリックステレオ（8.6.4）。モノラルの帯域から左右を作る
use super::hf::{High, OVERLAP, SLOTS};
use super::ps_tables as t;
use super::tables::Code;
use crate::bits::Bits;
use crate::fft::C;
use crate::huff::Table;
use crate::math::{PI, exp2, log2, sqrt};
use alloc::boxed::Box;
use alloc::vec::Vec;

const MAX_BANDS: usize = 91;
const MAX_PARAMS: usize = 34;
const MAX_ALLPASS: usize = 50;
/// ハイブリッド分割のフィルターの片側の長さ
const HALF: usize = 6;
/// 全域通過フィルターの遅れ
const DELAY: [usize; 3] = [3, 4, 5];
const MAX_DELAY: usize = 14;

/// 左右の強さの差（dB）
const IID: [i8; 15] = [-25, -18, -14, -10, -7, -4, -2, 0, 2, 4, 7, 10, 14, 18, 25];
const IID_FINE: [i8; 31] = [
    -50, -45, -40, -35, -30, -25, -22, -19, -16, -13, -10, -8, -6, -4, -2, 0, 2, 4, 6, 8, 10, 13, 16, 19, 22, 25, 30,
    35, 40, 45, 50,
];
/// 左右の相関と、その逆余弦
const ICC: [f64; 8] = [1.0, 0.937, 0.84118, 0.60092, 0.36764, 0.0, -0.589, -1.0];
const ACOS_ICC: [f64; 8] = [0.0, 0.35685527, 0.57133466, 0.92614472, 1.1943263, PI / 2.0, 2.2006171, PI];

type Params = [i8; MAX_PARAMS];

/// 混ぜる係数 [左の元の音, 右の元の音, 左の残響, 右の残響]
type Mix = [C; 4];

struct Huff {
    /// [細かい刻みか][時間方向か]
    iid: [[Table; 2]; 2],
    icc: [Table; 2],
    ipd: [Table; 2],
    opd: [Table; 2],
}

impl Huff {
    fn new() -> Huff {
        let p = |f: &Code, t: &Code| [f, t].map(|c| Table::build(c.codes.iter().copied(), c.bits));
        Huff {
            iid: [p(&t::IID_DF0, &t::IID_DT0), p(&t::IID_DF1, &t::IID_DT1)],
            icc: p(&t::ICC_DF, &t::ICC_DT),
            ipd: p(&t::IPD_DF, &t::IPD_DT),
            opd: p(&t::OPD_DF, &t::OPD_DT),
        }
    }
}

/// 帯域の分け方ごとの係数
struct Layout {
    /// QMF の低い帯域ごとの (フィルターの係数, 出力先)
    filters: Vec<(Vec<[C; 2 * HALF + 1]>, Vec<u8>)>,
    /// 低い帯域を分けた後の帯域の数
    split: usize,
    bands: usize,
    params: usize,
    /// 帯域 → パラメーター帯域
    map: &'static [u8],
    /// 位相を逆に掛ける帯域
    mirrored: core::ops::Range<usize>,
    allpass: usize,
    long_delay: usize,
    /// 全域通過フィルターの (最初の位相, 各段の位相, 減衰)
    links: Vec<(C, [C; 3], f32)>,
}

impl Layout {
    fn new(wide: bool) -> Layout {
        // 係数は中央の手前までと中央（対称）
        const Q8: [f64; 7] = [
            0.00746082949812,
            0.02270420949825,
            0.04546865930473,
            0.07266113929591,
            0.09885108575264,
            0.11793710567217,
            0.125,
        ];
        const Q2: [f64; 7] = [0.0, 0.01899487526049, 0.0, -0.07293139167538, 0.0, 0.30596630545168, 0.5];
        const Q12: [f64; 7] = [
            0.04081179924692,
            0.03812810994926,
            0.05144908135699,
            0.06399831151592,
            0.07428313801106,
            0.08100347892914,
            0.08333333333333,
        ];
        const Q8_WIDE: [f64; 7] = [
            0.01565675600122,
            0.03752716391991,
            0.05417891378782,
            0.08417044116767,
            0.10307344158036,
            0.12222452249753,
            0.125,
        ];
        const Q4: [f64; 7] =
            [-0.05908211155639, -0.04871498374946, 0.0, 0.07778723915851, 0.16486303567403, 0.23279856662996, 0.25];
        let complex = |g: &[f64; 7], n: usize, first: u8| {
            let f = (0..n).map(|q| filter(g, 2.0 * PI * (q as f64 + 0.5) / n as f64)).collect();
            (f, (first..first + n as u8).collect())
        };
        // 2 分割は実数の係数（正弦の側は打ち消し合って 0）
        let half = |low: u8, high: u8| {
            let f: [[C; 13]; 2] = [0.0, PI].map(|w| filter(&Q2, w).map(|c| C::new(c.re, 0.0)));
            (f.to_vec(), alloc::vec![low, high])
        };
        let (filters, split) = if wide {
            let f = alloc::vec![
                complex(&Q12, 12, 0),
                complex(&Q8_WIDE, 8, 12),
                complex(&Q4, 4, 20),
                complex(&Q4, 4, 24),
                complex(&Q4, 4, 28)
            ];
            (f, 32)
        } else {
            let mut first = complex(&Q8, 8, 0);
            first.1 = alloc::vec![2, 3, 4, 5, 5, 4, 0, 1];
            (alloc::vec![first, half(7, 6), half(8, 9)], 10)
        };
        // 帯域の中心の周波数（QMF の帯域の幅が 1）
        let center = |k: usize| {
            const NARROW: [i8; 10] = [-3, -1, 1, 3, 5, 7, 10, 14, 18, 22];
            const WIDE: [i8; 32] = [
                2, 6, 10, 14, 18, 22, 26, 30, 34, -10, -6, -2, 51, 57, 15, 21, 27, 33, 39, 45, 54, 66, 78, 42, 102, 66,
                78, 90, 102, 114, 126, 90,
            ];
            if k >= split {
                (k - split + filters.len()) as f64 + 0.5
            } else if wide {
                WIDE[k] as f64 / 24.0
            } else {
                NARROW[k] as f64 / 8.0
            }
        };
        let (allpass, cutoff) = if wide { (50, 32) } else { (30, 10) };
        let links = (0..allpass)
            .map(|k| {
                let f = center(k);
                let decay = 1.0 - 0.05 * k.saturating_sub(cutoff) as f32;
                (C::cis(-PI * 0.39 * f), [0.43, 0.75, 0.347].map(|q| C::cis(-PI * q * f)), decay.max(0.0))
            })
            .collect();
        Layout {
            split,
            bands: 64 - filters.len() + split,
            filters,
            params: if wide { 34 } else { 20 },
            map: if wide { &t::BAND_34 } else { &t::BAND_20 },
            mirrored: if wide { 9..14 } else { 0..2 },
            allpass,
            long_delay: if wide { 62 } else { 42 },
            links,
        }
    }
}

fn filter(g: &[f64; 7], w: f64) -> [C; 2 * HALF + 1] {
    core::array::from_fn(|i| {
        let d = i as i32 - HALF as i32;
        C::cis(w * d as f64).scale(g[HALF - d.unsigned_abs() as usize] as f32)
    })
}

/// 強さの差と相関から決まる係数（回転なしの方式と、残響を直交させる方式）
fn mix_tables() -> [Vec<[f32; 4]>; 2] {
    let ratio = |db: i8| exp2(db as f64 / 20.0 * log2(10.0));
    let c = || IID.iter().chain(&IID_FINE).map(|&db| ratio(db));
    let root2 = core::f64::consts::SQRT_2;
    let mut a = Vec::new();
    let mut b = Vec::new();
    for c in c() {
        let right = root2 / sqrt(1.0 + c * c);
        let left = c * right;
        for (icc, acos) in ICC.into_iter().zip(ACOS_ICC) {
            let alpha = acos / 2.0;
            let beta = alpha * (right - left) / root2;
            let (sl, cl) = crate::math::sin_cos(beta + alpha);
            let (sr, cr) = crate::math::sin_cos(beta - alpha);
            a.push([left * cl, right * cr, left * sl, right * sr].map(|v| v as f32));

            let rho = icc.max(0.05);
            // α = atan2(y, x) / 2（0 から π/2）
            let (x, y) = (c * c - 1.0, 2.0 * c * rho);
            let cos2 = x / sqrt(x * x + y * y);
            let (cos, sin) = (sqrt((1.0 + cos2) / 2.0), sqrt((1.0 - cos2) / 2.0));
            let mu = c + 1.0 / c;
            let mu = sqrt(1.0 + (4.0 * rho * rho - 4.0) / (mu * mu));
            // γ = atan(t)
            let t = sqrt((1.0 - mu) / (1.0 + mu));
            let cg = root2 / sqrt(1.0 + t * t);
            let sg = t * cg;
            b.push([cos * cg, sin * cg, -sin * sg, cos * sg].map(|v| v as f32));
        }
    }
    [a, b]
}

/// 帯域ごとの入力の履歴と、残響を作る状態
struct State {
    low: [[C; 2 * HALF]; 5],
    delay: Vec<[C; MAX_DELAY + SLOTS]>,
    allpass: Vec<[[C; 5 + SLOTS]; 3]>,
    peak: [f32; MAX_PARAMS],
    power: [f32; MAX_PARAMS],
    peak_diff: [f32; MAX_PARAMS],
}

impl State {
    fn new() -> State {
        State {
            low: [[C::ZERO; 2 * HALF]; 5],
            delay: alloc::vec![[C::ZERO; MAX_DELAY + SLOTS]; MAX_BANDS],
            allpass: alloc::vec![[[C::ZERO; 5 + SLOTS]; 3]; MAX_ALLPASS],
            peak: [0.0; MAX_PARAMS],
            power: [0.0; MAX_PARAMS],
            peak_diff: [0.0; MAX_PARAMS],
        }
    }
}

pub struct Ps {
    huff: Huff,
    /// [20 分割, 34 分割]
    layouts: [Layout; 2],
    mixes: [Vec<[f32; 4]>; 2],

    // ヘッダー
    started: bool,
    iid_on: bool,
    iid_mode: u8,
    icc_on: bool,
    icc_mode: u8,
    ext_on: bool,

    // 読み取ったパラメーター
    envelopes: usize,
    /// 区間の終わりの段
    ends: [u8; 5],
    /// 0 番目は前のフレームの最後
    iid: [Params; 6],
    icc: [Params; 6],
    ipd: [Params; 6],
    opd: [Params; 6],
    phase_on: bool,

    wide: bool,
    state: State,
    /// 直前の区間の終わりの係数
    mix: [Mix; MAX_PARAMS],
    /// 前の 2 区間の (ipd, opd)
    phases: [[(i8, i8); 2]; MAX_PARAMS],
    s: Box<[[C; SLOTS]; MAX_BANDS]>,
    d: Box<[[C; SLOTS]; MAX_BANDS]>,
}

/// パラメーターの読み取り方
struct Field {
    count: usize,
    /// 差分 0 の記号
    zero: i8,
    /// 位相（8 で一回り）
    wrap: bool,
    range: core::ops::RangeInclusive<i8>,
}

impl Ps {
    pub fn new() -> Ps {
        let zero = alloc::vec![[C::ZERO; SLOTS]; MAX_BANDS].into_boxed_slice();
        let zero: Box<[[C; SLOTS]; MAX_BANDS]> = zero.try_into().unwrap_or_else(|_| unreachable!());
        Ps {
            huff: Huff::new(),
            layouts: [Layout::new(false), Layout::new(true)],
            mixes: mix_tables(),
            started: false,
            iid_on: false,
            iid_mode: 0,
            icc_on: false,
            icc_mode: 0,
            ext_on: false,
            envelopes: 0,
            ends: [0; 5],
            iid: [[0; MAX_PARAMS]; 6],
            icc: [[0; MAX_PARAMS]; 6],
            ipd: [[0; MAX_PARAMS]; 6],
            opd: [[0; MAX_PARAMS]; 6],
            phase_on: false,
            wide: false,
            state: State::new(),
            mix: [[C::ZERO; 4]; MAX_PARAMS],
            phases: [[(0, 0); 2]; MAX_PARAMS],
            s: zero.clone(),
            d: zero,
        }
    }

    /// 音の状態を消す（シークのあと）
    pub fn reset(&mut self) {
        self.state = State::new();
        self.mix = [[C::ZERO; 4]; MAX_PARAMS];
        self.phases = [[(0, 0); 2]; MAX_PARAMS];
    }

    /// `end` ビット目までの ps_data を読む。壊れていたら、次のヘッダーまで左右を同じにする
    pub fn read(&mut self, br: &mut Bits, end: usize) {
        if self.read_inner(br, end).is_none() || br.pos > end {
            self.started = false;
            self.envelopes = 0;
        }
    }

    fn read_inner(&mut self, br: &mut Bits, end: usize) -> Option<()> {
        if br.bit() {
            let old_mode = self.iid_mode;
            self.iid_on = br.bit();
            if self.iid_on {
                self.iid_mode = br.read(3) as u8;
            }
            if (self.iid_mode >= 3) != (old_mode >= 3) {
                // 刻みが変わると前の値は使えない
                self.iid[0].fill(0);
            }
            self.icc_on = br.bit();
            if self.icc_on {
                self.icc_mode = br.read(3) as u8;
            }
            if self.iid_mode > 5 || self.icc_mode > 5 {
                return None;
            }
            self.ext_on = br.bit();
            self.started = true;
        }
        if !self.started {
            return Some(());
        }
        let variable = br.bit();
        let n = br.read(2) as usize;
        let n = if variable { n + 1 } else { [0, 1, 2, 4][n] };
        self.envelopes = n;
        let mut last = 0;
        for i in 0..n {
            let e = if variable { br.read(5) as u8 + 1 } else { (SLOTS * (i + 1) / n) as u8 };
            if e <= last {
                return None;
            }
            self.ends[i] = e;
            last = e;
        }

        let sizes = [10, 20, 34];
        let fine = self.iid_mode >= 3;
        let count = sizes[self.iid_mode as usize % 3];
        let max = if fine { 15 } else { 7 };
        let f = Field { count, zero: 2 * max, wrap: false, range: -max..=max };
        read_params(br, &self.huff.iid[fine as usize], &mut self.iid, n, self.iid_on.then_some(&f))?;
        let f = Field { count: sizes[self.icc_mode as usize % 3], zero: 7, wrap: false, range: 0..=7 };
        read_params(br, &self.huff.icc, &mut self.icc, n, self.icc_on.then_some(&f))?;

        self.phase_on = false;
        if self.ext_on {
            let mut left = br.read(4) as usize;
            if left == 15 {
                left += br.read(8) as usize;
            }
            let stop = (br.pos + 8 * left).min(end);
            if left > 0 && br.read(2) == 0 && br.bit() {
                self.phase_on = true;
                let f = Field { count: [5, 11, 17][self.iid_mode as usize % 3], zero: 0, wrap: true, range: 0..=7 };
                // 区間ごとに ipd と opd が交互に並ぶ
                for e in 0..n {
                    read_envelope(br, &self.huff.ipd, &mut self.ipd, e, &f)?;
                    read_envelope(br, &self.huff.opd, &mut self.opd, e, &f)?;
                }
            }
            if br.pos > stop {
                return None;
            }
        }
        if !self.phase_on {
            self.ipd = [[0; MAX_PARAMS]; 6];
            self.opd = [[0; MAX_PARAMS]; 6];
        }
        Some(())
    }

    /// `x` を左にし、右を `right` に作る
    pub fn run(&mut self, x: &mut High, right: &mut High) {
        if !self.started {
            right[..SLOTS].copy_from_slice(&x[..SLOTS]);
            return;
        }
        let wide = (self.iid_on && self.iid_mode % 3 == 2) || (self.icc_on && self.icc_mode % 3 == 2);
        if wide != self.wide {
            self.wide = wide;
            self.switch();
        }
        self.analyze(x);
        self.decorrelate();
        self.mix();
        self.synthesize(x, right);
        // 次のフレームの差分の元
        for p in [&mut self.iid, &mut self.icc, &mut self.ipd, &mut self.opd] {
            p[0] = p[self.envelopes];
        }
        self.envelopes = 0;
    }

    /// 帯域の分け方が変わった。係数だけ引き継ぐ
    fn switch(&mut self) {
        let old = self.mix;
        let phases = self.phases;
        for k in 0..MAX_PARAMS {
            let from = if self.wide { to_narrow(k) } else { to_wide(k) };
            self.mix[k] = old[from];
            self.phases[k] = phases[from];
        }
        self.state = State { low: self.state.low, ..State::new() };
    }

    /// 低い帯域をさらに細かく分ける
    fn analyze(&mut self, x: &High) {
        let l = &self.layouts[self.wide as usize];
        self.s[..l.split].fill([C::ZERO; SLOTS]);
        for (q, (filters, places)) in l.filters.iter().enumerate() {
            let mut buf = [C::ZERO; HALF + SLOTS + OVERLAP];
            buf[..HALF].copy_from_slice(&self.state.low[q][..HALF]);
            for (b, row) in buf[HALF..].iter_mut().zip(x) {
                *b = row[q];
            }
            for (f, &place) in filters.iter().zip(places) {
                for (w, out) in buf.windows(2 * HALF + 1).zip(&mut self.s[place as usize]) {
                    // 新しい標本ほど小さい番号の係数を掛ける
                    for (&x, &c) in w.iter().rev().zip(f) {
                        *out += x * c;
                    }
                }
            }
            self.state.low[q][..HALF].copy_from_slice(&buf[SLOTS..SLOTS + HALF]);
        }
        for (k, s) in self.s[l.split..l.bands].iter_mut().enumerate() {
            for (s, row) in s.iter_mut().zip(x) {
                *s = row[k + l.filters.len()];
            }
        }
    }

    fn synthesize(&self, left: &mut High, right: &mut High) {
        let l = &self.layouts[self.wide as usize];
        for (out, s) in [(left, &self.s), (right, &self.d)] {
            for (n, row) in out[..SLOTS].iter_mut().enumerate() {
                let mut from = 0;
                for (q, (_, places)) in l.filters.iter().enumerate() {
                    let end = *places.iter().max().unwrap_or(&0) as usize + 1;
                    row[q] = C::ZERO;
                    for s in &s[from..end] {
                        row[q] += s[n];
                    }
                    from = end;
                }
                for (x, s) in row[l.filters.len()..].iter_mut().zip(&s[l.split..l.bands]) {
                    *x = s[n];
                }
            }
        }
    }

    /// 元の音と相関のない音を `d` に作る
    fn decorrelate(&mut self) {
        /// exp(-遅れ / 7)
        const A: [f32; 3] = [0.65143905753106, 0.56471812200776, 0.48954165955695];
        let l = &self.layouts[self.wide as usize];
        let st = &mut self.state;

        // 急に大きくなった音の残響は抑える
        let mut duck = [[0f32; SLOTS]; MAX_PARAMS];
        for (s, &p) in self.s[..l.bands].iter().zip(l.map) {
            for (d, x) in duck[p as usize].iter_mut().zip(s) {
                *d += x.norm();
            }
        }
        for (p, row) in duck[..l.params].iter_mut().enumerate() {
            for v in row {
                let power = *v;
                st.peak[p] = (0.765_928_34 * st.peak[p]).max(power);
                st.power[p] += 0.25 * (power - st.power[p]);
                st.peak_diff[p] += 0.25 * (st.peak[p] - power - st.peak_diff[p]);
                let limit = 1.5 * st.peak_diff[p];
                *v = if limit > st.power[p] { st.power[p] / limit } else { 1.0 };
            }
        }

        for k in 0..l.bands {
            let duck = &duck[l.map[k] as usize];
            let delay = &mut st.delay[k];
            delay[MAX_DELAY..].copy_from_slice(&self.s[k]);
            let out = &mut self.d[k];
            if k < l.allpass {
                let (first, turns, decay) = &l.links[k];
                let ap = &mut st.allpass[k];
                for n in 0..SLOTS {
                    let mut x = delay[MAX_DELAY + n - 2] * *first;
                    for m in 0..3 {
                        let g = A[m] * decay;
                        let y = ap[m][5 + n - DELAY[m]] * turns[m] - x.scale(g);
                        ap[m][5 + n] = x + y.scale(g);
                        x = y;
                    }
                    out[n] = x.scale(duck[n]);
                }
                for a in ap {
                    a.copy_within(SLOTS.., 0);
                }
            } else {
                let from = MAX_DELAY - if k < l.long_delay { 14 } else { 1 };
                for n in 0..SLOTS {
                    out[n] = delay[from + n].scale(duck[n]);
                }
            }
            delay.copy_within(SLOTS.., 0);
        }
    }

    /// 元の音 `s` と残響 `d` を混ぜて、左右にする
    fn mix(&mut self) {
        let l = &self.layouts[self.wide as usize];
        // 区間がないか、途中で終わるときは、最後の値のまま終わりまで続ける
        let mut n = self.envelopes;
        if n == 0 || (self.ends[n - 1] as usize) < SLOTS {
            for p in [&mut self.iid, &mut self.icc, &mut self.ipd, &mut self.opd] {
                p[n + 1] = p[n];
            }
            self.ends[n] = SLOTS as u8;
            n += 1;
            self.envelopes = n;
        }
        let iid_size = if self.iid_on { self.iid_mode % 3 } else { 1 };
        let icc_size = if self.icc_on { self.icc_mode % 3 } else { 1 };
        let table = &self.mixes[(self.icc_mode >= 3) as usize];
        let iid_zero = if self.iid_mode >= 3 { IID.len() as i8 + 15 } else { 7 };
        let phase_bands = if self.wide { 17 } else { 11 };
        let mut start = 0;
        for e in 1..=n {
            let end = self.ends[e - 1] as usize;
            let mut next = [[C::ZERO; 4]; MAX_PARAMS];
            for (p, next) in next[..l.params].iter_mut().enumerate() {
                let iid = pick(&self.iid[e], iid_size, self.wide, p);
                let icc = pick(&self.icc[e], icc_size, self.wide, p);
                *next = table[(iid + iid_zero) as usize * 8 + icc as usize].map(|v| C::new(v, 0.0));
                if self.phase_on && p < phase_bands {
                    let now = (
                        pick(&self.ipd[e], iid_size, self.wide, p) & 7,
                        pick(&self.opd[e], iid_size, self.wide, p) & 7,
                    );
                    let old = &mut self.phases[p];
                    let smooth = |f: fn((i8, i8)) -> i8| {
                        let v = turn(f(old[0])).scale(0.25) + turn(f(old[1])).scale(0.5) + turn(f(now));
                        v.scale(1.0 / crate::math::sqrtf(v.norm()))
                    };
                    let (ipd, opd) = (smooth(|p| p.0), smooth(|p| p.1));
                    *old = [old[1], now];
                    let right = opd * ipd.conj();
                    *next = [next[0] * opd, next[1] * right, next[2] * opd, next[3] * right];
                } else {
                    self.phases[p] = [(0, 0); 2];
                }
            }
            let step = 1.0 / (end - start).max(1) as f32;
            for k in 0..l.bands {
                let p = l.map[k] as usize;
                let mut h = self.mix[p];
                let mut dh: Mix = core::array::from_fn(|i| (next[p][i] - h[i]).scale(step));
                if l.mirrored.contains(&k) {
                    h = h.map(C::conj);
                    dh = dh.map(C::conj);
                }
                for (s, d) in self.s[k][start..end].iter_mut().zip(&mut self.d[k][start..end]) {
                    for (h, dh) in h.iter_mut().zip(&dh) {
                        *h += *dh;
                    }
                    let (a, b) = (*s, *d);
                    *s = a * h[0] + b * h[2];
                    *d = a * h[1] + b * h[3];
                }
            }
            self.mix = next;
            start = end;
        }
    }
}

/// exp(iπn/4)
fn turn(n: i8) -> C {
    const R: f32 = core::f32::consts::FRAC_1_SQRT_2;
    let (re, im) =
        [(1.0, 0.0), (R, R), (0.0, 1.0), (-R, R), (-1.0, 0.0), (-R, -R), (0.0, -1.0), (R, -R)][n as usize & 7];
    C::new(re, im)
}

/// 34 分割の帯域に当たる 20 分割の帯域（2 つにまたがるときは小さいほう）
fn to_narrow(p: usize) -> usize {
    const MAP: [u8; 34] = [
        0, 0, 1, 2, 2, 3, 4, 4, 5, 5, 6, 7, 8, 8, 9, 9, 10, 11, 12, 13, 14, 14, 15, 15, 16, 16, 17, 17, 18, 18, 18, 18,
        19, 19,
    ];
    MAP[p] as usize
}

/// 20 分割の帯域に当たる 34 分割の帯域
fn to_wide(p: usize) -> usize {
    (0..MAX_PARAMS).position(|k| to_narrow(k) >= p).unwrap_or(MAX_PARAMS - 1)
}

/// `size`（0: 10 分割、1: 20 分割、2: 34 分割）で送られた値から、帯域 `p` の値を取り出す
fn pick(v: &Params, size: u8, wide: bool, p: usize) -> i8 {
    let narrow = |p: usize| v[if size == 0 { p / 2 } else { p }];
    if !wide {
        return narrow(p);
    }
    if size == 2 {
        return v[p];
    }
    match p {
        1 | 4 => (narrow(to_narrow(p)) + narrow(to_narrow(p) + 1)) / 2,
        _ => narrow(to_narrow(p)),
    }
}

/// 区間ごとの差分の向きと値を読む
fn read_params(
    br: &mut Bits,
    huff: &[Table; 2],
    v: &mut [Params; 6],
    envelopes: usize,
    f: Option<&Field>,
) -> Option<()> {
    let Some(f) = f else {
        *v = [[0; MAX_PARAMS]; 6];
        return Some(());
    };
    (0..envelopes).try_for_each(|e| read_envelope(br, huff, v, e, f))
}

fn read_envelope(br: &mut Bits, huff: &[Table; 2], v: &mut [Params; 6], e: usize, f: &Field) -> Option<()> {
    let time = br.bit();
    let (prev, cur) = v.split_at_mut(e + 1);
    let cur = &mut cur[0];
    cur.fill(0);
    let mut last = 0;
    for (cur, &prev) in cur[..f.count].iter_mut().zip(&prev[e]) {
        let x = if time { prev } else { last } + huff[time as usize].decode(br)? as i8 - f.zero;
        last = if f.wrap { x & 7 } else { x };
        if !f.range.contains(&last) {
            return None;
        }
        *cur = last;
    }
    Some(())
}
