//! 窓かけと重ね合わせ
use crate::ics::{EIGHT_SHORT, LONG_START, LONG_STOP};
use crate::imdct::Imdct;
use crate::math::{PI, bessel_i0, sin, sqrt};
use alloc::vec::Vec;

/// 窓の左半分（右半分は逆順）。[sine, KBD]
pub struct Windows {
    long: [Vec<f32>; 2],
    short: [Vec<f32>; 2],
}

fn sine_window(n: usize) -> Vec<f32> {
    (0..n / 2).map(|i| sin(PI / n as f64 * (i as f64 + 0.5)) as f32).collect()
}

fn kbd_window(n: usize, alpha: f64) -> Vec<f32> {
    let h = n / 2;
    let w: Vec<f64> = (0..=h)
        .map(|i| {
            let t = (i as f64 - n as f64 / 4.0) / (n as f64 / 4.0);
            bessel_i0(PI * alpha * sqrt(1.0 - t * t))
        })
        .collect();
    let total: f64 = w.iter().sum();
    let mut acc = 0.0;
    (0..h)
        .map(|i| {
            acc += w[i];
            sqrt(acc / total) as f32
        })
        .collect()
}

impl Windows {
    pub fn new() -> Windows {
        Windows { long: [sine_window(2048), kbd_window(2048, 4.0)], short: [sine_window(256), kbd_window(256, 6.0)] }
    }
}

/// 1 チャンネルの状態
pub struct Channel {
    overlap: [f32; 1024],
    prev_shape: u8,
}

impl Channel {
    pub fn new() -> Channel {
        Channel { overlap: [0.0; 1024], prev_shape: 0 }
    }
    pub fn reset(&mut self) {
        self.overlap.fill(0.0);
        self.prev_shape = 0;
    }
}

pub struct Filterbank {
    long: Imdct,
    short: Imdct,
    win: Windows,
    buf: [f32; 2048],
    sbuf: [f32; 256],
}

impl Filterbank {
    pub fn new() -> Filterbank {
        // 規格どおり 2/N を掛ける（出力は 16 ビットの値の大きさ）
        Filterbank {
            long: Imdct::new(2048, 2.0 / 2048.0),
            short: Imdct::new(256, 2.0 / 256.0),
            win: Windows::new(),
            buf: [0.0; 2048],
            sbuf: [0.0; 256],
        }
    }

    /// `coef` の 1024 係数から 1024 標本を `out` に作る
    pub fn run(&mut self, ch: &mut Channel, seq: u8, shape: u8, coef: &[f32; 1024], out: &mut [f32]) {
        let out = &mut out[..1024];
        let prev = ch.prev_shape as usize;
        let cur = shape as usize & 1;
        let (ll, ls) = (&self.win.long, &self.win.short);
        if seq == EIGHT_SHORT {
            let b = &mut self.buf;
            b.fill(0.0);
            for w in 0..8 {
                self.short.run(&coef[w * 128..w * 128 + 128], &mut self.sbuf);
                let lw = &ls[if w == 0 { prev } else { cur }];
                let rw = &ls[cur];
                let o = 448 + w * 128;
                for i in 0..128 {
                    b[o + i] += self.sbuf[i] * lw[i];
                    b[o + 128 + i] += self.sbuf[128 + i] * rw[127 - i];
                }
            }
            for i in 0..1024 {
                out[i] = ch.overlap[i] + b[i];
            }
            ch.overlap.copy_from_slice(&b[1024..]);
        } else {
            let b = &mut self.buf;
            self.long.run(coef, b);
            if seq == LONG_STOP {
                let lw = &ls[prev];
                out[..448].copy_from_slice(&ch.overlap[..448]);
                for i in 0..128 {
                    out[448 + i] = ch.overlap[448 + i] + b[448 + i] * lw[i];
                }
                for i in 576..1024 {
                    out[i] = ch.overlap[i] + b[i];
                }
            } else {
                let lw = &ll[prev];
                for i in 0..1024 {
                    out[i] = ch.overlap[i] + b[i] * lw[i];
                }
            }
            if seq == LONG_START {
                let rw = &ls[cur];
                ch.overlap[..448].copy_from_slice(&b[1024..1472]);
                for i in 0..128 {
                    ch.overlap[448 + i] = b[1472 + i] * rw[127 - i];
                }
                ch.overlap[576..].fill(0.0);
            } else {
                let rw = &ll[cur];
                for i in 0..1024 {
                    ch.overlap[i] = b[1024 + i] * rw[1023 - i];
                }
            }
        }
        ch.prev_shape = cur as u8;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    const ONLY_LONG: u8 = 0;

    /// 復号側と同じ窓（2048 点）。短い窓のときは 8 個 × 256 点
    fn window(fb: &Filterbank, seq: u8, shape: usize, prev: usize) -> Vec<Vec<f64>> {
        let (ll, ls) = (&fb.win.long, &fb.win.short);
        let mut w = vec![0f64; 2048];
        match seq {
            EIGHT_SHORT => {
                return (0..8)
                    .map(|b| {
                        let l = &ls[if b == 0 { prev } else { shape }];
                        (0..256).map(|i| if i < 128 { l[i] as f64 } else { ls[shape][255 - i] as f64 }).collect()
                    })
                    .collect();
            }
            LONG_STOP => {
                for i in 0..128 {
                    w[448 + i] = ls[prev][i] as f64;
                }
                w[576..1024].fill(1.0);
            }
            _ => {
                for i in 0..1024 {
                    w[i] = ll[prev][i] as f64;
                }
            }
        }
        if seq == LONG_START {
            w[1024..1472].fill(1.0);
            for i in 0..128 {
                w[1472 + i] = ls[shape][127 - i] as f64;
            }
        } else {
            for i in 0..1024 {
                w[1024 + i] = ll[shape][1023 - i] as f64;
            }
        }
        vec![w]
    }

    /// X[k] = 2 Σ z[n] cos(2π/N (n + n0)(k + 1/2))
    fn mdct(z: &[f64]) -> Vec<f32> {
        let n = z.len();
        let n0 = (n as f64 / 2.0 + 1.0) / 2.0;
        (0..n / 2)
            .map(|k| {
                2.0 * z
                    .iter()
                    .enumerate()
                    .map(|(i, v)| {
                        v * (2.0 * std::f64::consts::PI / n as f64 * (i as f64 + n0) * (k as f64 + 0.5)).cos()
                    })
                    .sum::<f64>()
            })
            .map(|v| v as f32)
            .collect()
    }

    /// 窓の種類・形を切り替えながら MDCT → 復号で元に戻ること（KBD と切り替えの検査）
    #[test]
    fn perfect_reconstruction() {
        let seqs = [
            ONLY_LONG,
            LONG_START,
            EIGHT_SHORT,
            EIGHT_SHORT,
            LONG_STOP,
            ONLY_LONG,
            LONG_START,
            EIGHT_SHORT,
            LONG_STOP,
            LONG_START,
            LONG_STOP,
            ONLY_LONG,
        ];
        let shapes = [1usize, 0, 1, 0, 0, 1, 1, 1, 0, 1, 1, 0];
        let frames = seqs.len();
        let mut st = 7u32;
        let sig: Vec<f64> = (0..(frames + 1) * 1024)
            .map(|_| {
                st = st.wrapping_mul(1664525).wrapping_add(1013904223);
                ((st >> 8) as f64 / (1u32 << 24) as f64 - 0.5) * 20000.0
            })
            .collect();
        let mut fb = Filterbank::new();
        let mut ch = Channel::new();
        let mut prev = 0;
        let mut max_err = 0f64;
        for f in 0..frames {
            let x = &sig[f * 1024..f * 1024 + 2048];
            let ws = window(&fb, seqs[f], shapes[f], prev);
            let mut coef = [0f32; 1024];
            if seqs[f] == EIGHT_SHORT {
                for (b, w) in ws.iter().enumerate() {
                    let z: Vec<f64> = (0..256).map(|i| x[448 + b * 128 + i] * w[i]).collect();
                    coef[b * 128..b * 128 + 128].copy_from_slice(&mdct(&z));
                }
            } else {
                let z: Vec<f64> = (0..2048).map(|i| x[i] * ws[0][i]).collect();
                coef.copy_from_slice(&mdct(&z));
            }
            let mut out = [0f32; 1024];
            fb.run(&mut ch, seqs[f], shapes[f] as u8, &coef, &mut out);
            prev = shapes[f];
            if f > 0 {
                for i in 0..1024 {
                    max_err = max_err.max((out[i] as f64 - x[i]).abs());
                }
            }
        }
        println!("max_err {max_err}");
        assert!(max_err < 0.05, "{max_err}");
    }
}
