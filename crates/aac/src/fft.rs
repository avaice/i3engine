//! 2 の冪の長さの複素 FFT
use crate::math::{PI, sin_cos};
use alloc::vec::Vec;

#[derive(Clone, Copy, Default, Debug)]
pub struct C {
    pub re: f32,
    pub im: f32,
}

impl C {
    pub const ZERO: C = C { re: 0.0, im: 0.0 };

    pub fn new(re: f32, im: f32) -> C {
        C { re, im }
    }
    /// exp(ix)
    pub fn cis(x: f64) -> C {
        let (s, c) = sin_cos(x);
        C { re: c as f32, im: s as f32 }
    }
    pub fn conj(self) -> C {
        C { re: self.re, im: -self.im }
    }
    pub fn scale(self, k: f32) -> C {
        C { re: self.re * k, im: self.im * k }
    }
    pub fn norm(self) -> f32 {
        self.re * self.re + self.im * self.im
    }
}

impl core::ops::Add for C {
    type Output = C;
    #[inline(always)]
    fn add(self, o: C) -> C {
        C { re: self.re + o.re, im: self.im + o.im }
    }
}

impl core::ops::AddAssign for C {
    #[inline(always)]
    fn add_assign(&mut self, o: C) {
        *self = *self + o;
    }
}

impl core::ops::Sub for C {
    type Output = C;
    #[inline(always)]
    fn sub(self, o: C) -> C {
        C { re: self.re - o.re, im: self.im - o.im }
    }
}

impl core::ops::Mul for C {
    type Output = C;
    #[inline(always)]
    fn mul(self, o: C) -> C {
        C { re: self.re * o.re - self.im * o.im, im: self.re * o.im + self.im * o.re }
    }
}

pub struct Fft {
    /// ビット反転
    rev: Vec<u16>,
    /// 回転因子 exp(2πik/n)
    tw: Vec<C>,
}

impl Fft {
    /// `n` は 4 以上
    pub fn new(n: usize) -> Fft {
        let bits = n.trailing_zeros();
        Fft {
            rev: (0..n).map(|i| ((i as u32).reverse_bits() >> (32 - bits)) as u16).collect(),
            tw: (0..n / 2).map(|k| C::cis(2.0 * PI * k as f64 / n as f64)).collect(),
        }
    }

    /// 入力の i 番目を置く場所
    #[inline(always)]
    pub fn place(&self, i: usize) -> usize {
        self.rev[i] as usize
    }

    /// Z[k] = Σ z[i] exp(2πik/n)。`z` は `place` の順に並べておく
    pub fn run(&self, z: &mut [C]) {
        let n = self.rev.len();
        let z = &mut z[..n];
        // 最初の 2 段はまとめて（回転因子が自明）
        for q in z.as_chunks_mut::<4>().0 {
            let (s0, d0) = (q[0] + q[1], q[0] - q[1]);
            let (s1, d1) = (q[2] + q[3], q[2] - q[3]);
            q[0] = s0 + s1;
            q[2] = s0 - s1;
            // d1 · i
            q[1] = C { re: d0.re - d1.im, im: d0.im + d1.re };
            q[3] = C { re: d0.re + d1.im, im: d0.im - d1.re };
        }
        let mut len = 8;
        while len <= n {
            let half = len / 2;
            let step = n / len;
            for blk in z.chunks_exact_mut(len) {
                let (lo, hi) = blk.split_at_mut(half);
                for k in 0..half {
                    let t = hi[k] * self.tw[k * step];
                    let a = lo[k];
                    lo[k] = a + t;
                    hi[k] = a - t;
                }
            }
            len <<= 1;
        }
    }
}
