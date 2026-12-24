//! 低い帯域を写して高音域を作り、包絡に合わせる（4.6.18.6、4.6.18.7）
use super::freq::{Bands, MAX_BANDS};
use super::parse::{ChannelData, Header};
use super::tables::NOISE;
use crate::fft::C;
use crate::math::sqrtf;

/// 1 フレームの段の数
pub const SLOTS: usize = 32;
/// 低音域は、前のフレームの最後のこの段数から持つ
pub const HISTORY: usize = 8;
/// 出力は `HISTORY` よりこれだけ遅い段から始まる
const ADJUST: usize = 2;
/// 高音域は次のフレームにこの段数まで入り込む
pub const OVERLAP: usize = 6;

pub type Low = [[C; 32]; HISTORY + SLOTS];
pub type High = [[C; 64]; SLOTS + OVERLAP];

/// 高音域の状態
pub struct Hf {
    prev_inverse: [u8; 5],
    chirp: [f32; 5],
    /// 前のフレームの最後の包絡で正弦波を足した帯域
    sine: [bool; MAX_BANDS],
    /// 前のフレームの終わりに立ち上がりがあった
    attack_next: bool,
    /// 最後の 4 段の利得と雑音の大きさ
    history: [([f32; MAX_BANDS], [f32; MAX_BANDS]); 4],
    fresh: bool,
    noise_index: usize,
    sine_index: usize,
}

impl Hf {
    pub fn new() -> Hf {
        Hf {
            prev_inverse: [0; 5],
            chirp: [0.0; 5],
            sine: [false; MAX_BANDS],
            attack_next: false,
            history: [([0.0; MAX_BANDS], [0.0; MAX_BANDS]); 4],
            fresh: true,
            noise_index: 0,
            sine_index: 0,
        }
    }

    /// 帯域の表が変わった
    pub fn reset(&mut self) {
        self.fresh = true;
        self.noise_index = 0;
    }

    /// `out` の、包絡のある段の高音域を埋める
    pub fn run(&mut self, h: &Header, b: &Bands, d: &ChannelData, low: &Low, out: &mut High) {
        self.generate(b, d, low, out);
        self.adjust(h, b, d, out);
    }

    fn update_chirp(&mut self, d: &ChannelData, n: usize) {
        for k in 0..n {
            let target = match (self.prev_inverse[k], d.inverse[k]) {
                (1, 0) | (0, 1) => 0.6,
                (_, 0) => 0.0,
                (_, 1) => 0.75,
                (_, 2) => 0.9,
                _ => 0.98,
            };
            let old = self.chirp[k];
            let v = if target < old { 0.75 * target + 0.25 * old } else { 0.90625 * target + 0.09375 * old };
            self.chirp[k] = if v < 0.015625 { 0.0 } else { v };
        }
        self.prev_inverse = d.inverse;
    }

    fn generate(&mut self, b: &Bands, d: &ChannelData, low: &Low, out: &mut High) {
        self.update_chirp(d, b.noise.bands());
        let g = &d.grid;
        let slots = 2 * g.edges[0] as usize..2 * g.edges[g.envelopes] as usize;
        let mut k = b.kx;
        let mut q = 0;
        for p in &b.patches[..b.patch_count] {
            for from in p.from..p.from + p.count {
                if k >= b.kx + b.m {
                    return;
                }
                while k >= b.noise.at(q + 1) {
                    q += 1;
                }
                let bw = self.chirp[q];
                let (a0, a1) = if bw > 0.0 { predictor(low, from) } else { (C::ZERO, C::ZERO) };
                let (a0, a1) = (a0.scale(bw), a1.scale(bw * bw));
                for l in slots.clone() {
                    let i = l + ADJUST;
                    let mut x = low[i][from];
                    if bw > 0.0 {
                        x += a0 * low[i - 1][from] + a1 * low[i - 2][from];
                    }
                    out[l][k] = x;
                }
                k += 1;
            }
        }
        for row in &mut out[slots] {
            row[k..b.kx + b.m].fill(C::ZERO);
        }
    }

    fn adjust(&mut self, h: &Header, b: &Bands, d: &ChannelData, x: &mut High) {
        const SMOOTH: [f32; 5] =
            [0.33333333333333, 0.30150283239582, 0.21816949906249, 0.11516383427084, 0.03183050093751];
        let (g, m) = (&d.grid, b.m);
        let limit = [0.70795, 1.0, 1.41254, 1e10][h.limiter_gains as usize];
        for e in 0..g.envelopes {
            let slots = 2 * g.edges[e] as usize..2 * g.edges[e + 1] as usize;
            let bands = b.envelope(g.high[e]);
            let noise_env = (g.noises == 2 && g.edges[e] >= g.noise_edges[1]) as usize;
            let attack = g.attack == Some(e) || (e == 0 && self.attack_next);

            // 正弦波を足す帯域（高い分解能の帯域の中央）
            let mut sine = [false; MAX_BANDS];
            for (i, w) in b.high.edges().windows(2).enumerate() {
                let c = (w[0] as usize + w[1] as usize) / 2 - b.kx;
                sine[c] = d.harmonics[i] && (g.attack.is_none_or(|a| e >= a) || self.sine[c]);
            }

            // 目標の大きさと今の大きさ
            let mut target = [0f32; MAX_BANDS];
            let mut now = [0f32; MAX_BANDS];
            let mut gain = [0f32; MAX_BANDS];
            let mut noise = [0f32; MAX_BANDS];
            let mut tone = [0f32; MAX_BANDS];
            for row in &x[slots.clone()] {
                for (n, x) in now[..m].iter_mut().zip(&row[b.kx..]) {
                    *n += x.norm();
                }
            }
            let per_slot = 1.0 / slots.len() as f32;
            now[..m].iter_mut().for_each(|n| *n *= per_slot);
            let mut nb = 0;
            for (i, w) in bands.edges().windows(2).enumerate() {
                let (lo, hi) = (w[0] as usize - b.kx, w[1] as usize - b.kx);
                if !h.interpol_freq {
                    let mean = now[lo..hi].iter().sum::<f32>() / (hi - lo) as f32;
                    now[lo..hi].fill(mean);
                }
                let has_sine = sine[lo..hi].contains(&true);
                let energy = d.energy[e][i];
                for k in lo..hi {
                    while k + b.kx >= b.noise.at(nb + 1) {
                        nb += 1;
                    }
                    let q = d.noise_ratio[noise_env][nb];
                    let part = energy / (1.0 + q);
                    target[k] = energy;
                    noise[k] = sqrtf(part * q);
                    tone[k] = if sine[k] { sqrtf(part) } else { 0.0 };
                    gain[k] = sqrtf(
                        match (has_sine, attack) {
                            (true, _) => part * q,
                            (false, true) => energy,
                            (false, false) => part,
                        } / (1.0 + now[k]),
                    );
                }
            }

            // 利得を抑え、減った分を補う
            for w in b.limiter.edges().windows(2) {
                let r = w[0] as usize - b.kx..w[1] as usize - b.kx;
                let want = 1e-12 + target[r.clone()].iter().sum::<f32>();
                let have = 1e-12 + now[r.clone()].iter().sum::<f32>();
                let max = (limit * sqrtf(want / have)).min(1e5);
                let mut got = 1e-12;
                for k in r.clone() {
                    if gain[k] > max {
                        noise[k] *= max / gain[k];
                        gain[k] = max;
                    }
                    got += now[k] * gain[k] * gain[k] + tone[k] * tone[k];
                    if tone[k] == 0.0 && !attack {
                        got += noise[k] * noise[k];
                    }
                }
                let boost = sqrtf(want / got).min(1.584_893_2);
                for k in r {
                    gain[k] *= boost;
                    noise[k] *= boost;
                    tone[k] *= boost;
                }
            }

            if self.fresh {
                self.history.fill((gain, noise));
                self.fresh = false;
            }
            for l in slots {
                let (mut gs, mut ns) = (gain, noise);
                if !h.smoothing_off && !attack {
                    for k in 0..m {
                        gs[k] *= SMOOTH[0];
                        ns[k] *= SMOOTH[0];
                    }
                    for (s, (hg, hn)) in SMOOTH[1..].iter().zip(&self.history) {
                        for k in 0..m {
                            gs[k] += s * hg[k];
                            ns[k] += s * hn[k];
                        }
                    }
                }
                self.history.copy_within(0..3, 1);
                self.history[0] = (gain, noise);
                // 段ごとに 90 度ずつ回る。虚部の符号は帯域ごとに変わる
                let (re, im) = [(1.0, 0.0), (0.0, 1.0), (-1.0, 0.0), (0.0, -1.0)][self.sine_index];
                for (k, x) in x[l][b.kx..b.kx + m].iter_mut().enumerate() {
                    self.noise_index = (self.noise_index + 1) & 511;
                    let mut y = x.scale(gs[k]);
                    if tone[k] != 0.0 {
                        let sign = if (k + b.kx) & 1 == 0 { 1.0 } else { -1.0 };
                        y += C::new(tone[k] * re, tone[k] * im * sign);
                    } else if !attack {
                        let [vr, vi] = NOISE[self.noise_index];
                        y += C::new(ns[k] * vr, ns[k] * vi);
                    }
                    *x = y;
                }
                self.sine_index = (self.sine_index + 1) & 3;
            }
            self.sine_last(e + 1 == g.envelopes, &sine);
        }
        self.attack_next = g.attack == Some(g.envelopes);
    }

    fn sine_last(&mut self, last: bool, sine: &[bool; MAX_BANDS]) {
        if last {
            self.sine = *sine;
        }
    }
}

/// 帯域 `k` の 2 次の線形予測の係数（共分散法）
fn predictor(low: &Low, k: usize) -> (C, C) {
    let (mut p01, mut p02, mut p12) = (C::ZERO, C::ZERO, C::ZERO);
    let (mut p11, mut p22) = (0f32, 0f32);
    for w in low.windows(3) {
        let (x2, x1, x0) = (w[0][k], w[1][k], w[2][k]);
        p01 += x0 * x1.conj();
        p02 += x0 * x2.conj();
        p12 += x1 * x2.conj();
        p11 += x1.norm();
        p22 += x2.norm();
    }
    let det = p22 * p11 - p12.norm() * (1.0 / (1.0 + 1e-6));
    let a1 = if det == 0.0 { C::ZERO } else { (p01 * p12 - p02.scale(p11)).scale(1.0 / det) };
    let a0 = if p11 == 0.0 { C::ZERO } else { (p01 + a1 * p12.conj()).scale(-1.0 / p11) };
    if a0.norm() < 16.0 && a1.norm() < 16.0 { (a0, a1) } else { (C::ZERO, C::ZERO) }
}
