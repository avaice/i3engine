//! 64 分割の複素 QMF（4.6.18.4）
use super::tables::QMF_WINDOW;
use crate::fft::{C, Fft};
use crate::math::PI;
use alloc::vec::Vec;

/// DCT-IV: X[k] = Σ x[i] cos(π/N (k + 1/2)(i + 1/2))
struct Dct4 {
    n: usize,
    fft: Fft,
    /// exp(iπ(k + 1/8)/N)
    tw: Vec<C>,
}

impl Dct4 {
    fn new(n: usize) -> Dct4 {
        let tw = (0..n / 2).map(|k| C::cis(PI * (8 * k + 1) as f64 / (8 * n) as f64)).collect();
        Dct4 { n, fft: Fft::new(n / 2), tw }
    }

    fn run(&self, x: impl Fn(usize) -> f32, out: &mut [f32]) {
        let n = self.n;
        let out = &mut out[..n];
        let mut z = [C::ZERO; 32];
        for (i, &w) in self.tw.iter().enumerate() {
            z[self.fft.place(i)] = C::new(x(2 * i), -x(n - 1 - 2 * i)) * w;
        }
        self.fft.run(&mut z);
        for (k, &w) in self.tw.iter().enumerate() {
            let y = z[k] * w;
            out[2 * k] = y.re;
            out[n - 1 - 2 * k] = y.im;
        }
    }
}

/// 32 標本ずつ 32 帯域に分ける
pub struct Analysis {
    dct: Dct4,
    /// 2 exp(-3πi(k + 1/2)/128)
    tw: Vec<C>,
}

/// 分ける側の状態（これまでの標本。後ろほど新しい）
pub struct AnalysisState {
    x: [f32; 288],
}

impl AnalysisState {
    pub fn new() -> AnalysisState {
        AnalysisState { x: [0.0; 288] }
    }
}

impl Analysis {
    pub fn new() -> Analysis {
        let tw = (0..32).map(|k| C::cis(-3.0 * PI * (k as f64 + 0.5) / 128.0).scale(2.0)).collect();
        Analysis { dct: Dct4::new(32), tw }
    }

    /// `pcm` の 32 標本ごとに `out` の 1 段を作る
    pub fn run(&self, st: &mut AnalysisState, pcm: &[f32], out: &mut [[C; 32]]) {
        let mut x = [0f32; 320];
        for (pcm, out) in pcm.as_chunks::<32>().0.iter().zip(out) {
            x[..288].copy_from_slice(&st.x);
            for (x, &v) in x[288..].iter_mut().zip(pcm) {
                // 壊れたフレームの大きすぎる値で、後の計算があふれないようにする（NaN もここで消える）
                #[allow(clippy::manual_clamp)] // clamp は NaN を残す
                let v = v.max(-1e6).min(1e6);
                *x = v;
            }
            st.x.copy_from_slice(&x[32..]);
            let mut u = [0f32; 64];
            for (i, u) in u.iter_mut().enumerate() {
                *u = (0..5).map(|j| x[319 - i - 64 * j] * QMF_WINDOW[2 * (i + 64 * j)]).sum();
            }
            let (mut re, mut im) = ([0f32; 32], [0f32; 32]);
            self.dct.run(|i| u[i] - u[63 - i], &mut re);
            // DST-IV は入力を逆順にした DCT-IV の奇数番目の符号を変えたもの
            self.dct.run(|i| u[31 - i] + u[32 + i], &mut im);
            for (k, o) in out.iter_mut().enumerate() {
                *o = C::new(re[k], if k & 1 == 0 { im[k] } else { -im[k] }) * self.tw[k];
            }
        }
    }
}

/// `bands`（64、出力を半分の周波数にするときは 32）帯域を 1 段ずつ標本に戻す
pub struct Synthesis {
    bands: usize,
    dct: Dct4,
}

/// 戻す側の状態
#[derive(Clone)]
pub struct SynthesisState {
    v: [f32; 1280],
    /// 最新の段の位置
    at: usize,
}

impl SynthesisState {
    pub fn new() -> SynthesisState {
        SynthesisState { v: [0.0; 1280], at: 0 }
    }
}

impl Synthesis {
    pub fn new(bands: usize) -> Synthesis {
        Synthesis { bands, dct: Dct4::new(bands) }
    }

    pub fn run(&self, st: &mut SynthesisState, x: &[[C; 64]], out: &mut [f32]) {
        let n = self.bands;
        let (len, step) = (20 * n, 64 / n);
        for (x, out) in x.iter().zip(out.chunks_exact_mut(n)) {
            st.at = (st.at + len - 2 * n) % len;
            let (mut c, mut s) = ([0f32; 64], [0f32; 64]);
            self.dct.run(|k| x[k].re, &mut c);
            self.dct.run(|k| x[n - 1 - k].im, &mut s);
            let v = &mut st.v[st.at..st.at + 2 * n];
            for m in 0..n {
                let s = if m & 1 == 0 { s[m] } else { -s[m] };
                v[m] = (s - c[m]) * (1.0 / 64.0);
                v[2 * n - 1 - m] = (s + c[m]) * (1.0 / 64.0);
            }
            out.fill(0.0);
            for j in 0..5 {
                let a = (st.at + 4 * n * j) % len;
                let b = (st.at + 4 * n * j + 3 * n) % len;
                let (a, b) = (&st.v[a..a + n], &st.v[b..b + n]);
                let (wa, wb) = (&QMF_WINDOW[128 * j..128 * j + 64], &QMF_WINDOW[128 * j + 64..128 * j + 128]);
                for (k, o) in out.iter_mut().enumerate() {
                    *o += a[k] * wa[k * step] + b[k] * wb[k * step];
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dct4_matches_naive() {
        for n in [32, 64] {
            let x: Vec<f32> = (0..n).map(|i| (i as f32 * 1.7).sin() + 0.2).collect();
            let mut y = [0f32; 64];
            Dct4::new(n).run(|i| x[i], &mut y);
            for k in 0..n {
                let want: f64 =
                    (0..n).map(|i| x[i] as f64 * (PI / n as f64 * (k as f64 + 0.5) * (i as f64 + 0.5)).cos()).sum();
                assert!((y[k] as f64 - want).abs() < 1e-4, "{n} {k}: {} {want}", y[k]);
            }
        }
    }

    /// 分けて戻すと、遅れて元の音になる（64 帯域なら周波数が 2 倍）
    #[test]
    fn round_trip() {
        for bands in [64, 32] {
            let signal = |t: f64| 1000.0 * ((t * 0.05).sin() + (t * 2.9).cos());
            let pcm: Vec<f32> = (0..4096).map(|i| signal(i as f64) as f32).collect();
            let mut slots = vec![[C::ZERO; 32]; 128];
            Analysis::new().run(&mut AnalysisState::new(), &pcm, &mut slots);
            let wide: Vec<[C; 64]> =
                slots.iter().map(|s| core::array::from_fn(|k| if k < 32 { s[k] } else { C::ZERO })).collect();
            let mut out = vec![0f32; 128 * bands];
            Synthesis::new(bands).run(&mut SynthesisState::new(), &wide, &mut out);
            let ratio = (bands / 32) as f64;
            let error = |delay: f64| {
                (1000..3000).map(|i| (out[i] as f64 - signal((i as f64 - delay) / ratio)).abs()).fold(0.0, f64::max)
            };
            let best = (0..2800)
                .map(|d| d as f64 / 4.0)
                .map(|d| (error(d), d))
                .fold((f64::MAX, 0.0), |a, b| if b.0 < a.0 { b } else { a });
            println!("{bands}: {best:?}");
            assert!(best.0 < 5.0, "{bands}: {best:?}");
        }
    }
}
