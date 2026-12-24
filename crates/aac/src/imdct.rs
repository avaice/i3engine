//! IMDCT（N/4 点の複素 FFT を使う）
use crate::fft::{C, Fft};
use crate::math::{PI, sin_cos};
use alloc::vec::Vec;

pub struct Imdct {
    /// 出力の長さ N
    n: usize,
    tcos: Vec<f32>,
    tsin: Vec<f32>,
    fft: Fft,
    z: Vec<C>,
}

impl Imdct {
    /// x[n] = scale · Σ X[k] cos(2π/N (n + n0)(k + 1/2))、n0 = (N/2 + 1)/2
    pub fn new(n: usize, scale: f64) -> Imdct {
        let n4 = n / 4;
        let s = libm_sqrt(scale);
        let mut tcos = Vec::with_capacity(n4);
        let mut tsin = Vec::with_capacity(n4);
        for i in 0..n4 {
            let (sn, cs) = sin_cos(2.0 * PI * (i as f64 + 0.125) / n as f64);
            tcos.push((-cs * s) as f32);
            tsin.push((-sn * s) as f32);
        }
        Imdct { n, tcos, tsin, fft: Fft::new(n4), z: alloc::vec![C::default(); n4] }
    }

    /// `input`（N/2 個）から `out`（N 個）を作る
    pub fn run(&mut self, input: &[f32], out: &mut [f32]) {
        let n = self.n;
        let (n2, n4, n8) = (n / 2, n / 4, n / 8);
        let input = &input[..n2];
        let out = &mut out[..n];
        // 前の回転
        for k in 0..n4 {
            let a = input[n2 - 1 - 2 * k];
            let b = input[2 * k];
            let (c, s) = (self.tcos[k], self.tsin[k]);
            self.z[self.fft.place(k)] = C { re: a * c - b * s, im: a * s + b * c };
        }
        self.fft.run(&mut self.z);
        // 後の回転（符号を反転して）。中央の N/2 個（n = N/4 .. 3N/4）ができる
        let mid = &mut out[n4..n4 + n2];
        for k in 0..n8 {
            let i0 = n8 - k - 1;
            let i1 = n8 + k;
            let (z0, z1) = (self.z[i0], self.z[i1]);
            let r0 = z0.re * self.tcos[i0] - z0.im * self.tsin[i0];
            let im1 = -(z0.im * self.tcos[i0] + z0.re * self.tsin[i0]);
            let r1 = z1.re * self.tcos[i1] - z1.im * self.tsin[i1];
            let im0 = -(z1.im * self.tcos[i1] + z1.re * self.tsin[i1]);
            mid[2 * i0] = r0;
            mid[2 * i0 + 1] = im0;
            mid[2 * i1] = r1;
            mid[2 * i1 + 1] = im1;
        }
        // 対称性で残りを埋める
        for k in 0..n4 {
            out[k] = -out[n2 - 1 - k];
            out[n - 1 - k] = out[n2 + k];
        }
    }
}

fn libm_sqrt(x: f64) -> f64 {
    crate::math::sqrt(x)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn naive(x: &[f32], n: usize) -> Vec<f64> {
        let n0 = (n as f64 / 2.0 + 1.0) / 2.0;
        (0..n)
            .map(|i| {
                x.iter()
                    .enumerate()
                    .map(|(k, &v)| {
                        v as f64 * (2.0 * std::f64::consts::PI / n as f64 * (i as f64 + n0) * (k as f64 + 0.5)).cos()
                    })
                    .sum()
            })
            .collect()
    }

    #[test]
    fn matches_naive() {
        for n in [256usize, 2048] {
            let mut st = 12345u32;
            let x: Vec<f32> = (0..n / 2)
                .map(|_| {
                    st = st.wrapping_mul(1664525).wrapping_add(1013904223);
                    (st >> 8) as f32 / (1u32 << 24) as f32 - 0.5
                })
                .collect();
            let mut m = Imdct::new(n, 1.0);
            let mut out = vec![0f32; n];
            m.run(&x, &mut out);
            let r = naive(&x, n);
            let err = out.iter().zip(&r).map(|(a, b)| (*a as f64 - b).abs()).fold(0.0, f64::max);
            let peak = r.iter().map(|v| v.abs()).fold(0.0, f64::max);
            println!("n={n} err={err} peak={peak} first={} vs {}", out[0], r[0]);
            assert!(err < peak * 1e-5, "n={n} err={err}");
        }
    }
}
