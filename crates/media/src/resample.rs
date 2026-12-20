//! ステレオ i16 の周波数変換（4 点のエルミート補間、整数演算）。比が 1 ならそのまま通す
use alloc::collections::VecDeque;
use alloc::vec::Vec;

/// 出力の周波数（Kingy の音声出力は 48kHz 固定）
pub const OUT_RATE: u32 = 48_000;

pub struct Resampler {
    /// 入力。先頭は 1 つ前の標本（補間の左端）
    inp: VecDeque<[i16; 2]>,
    /// inp[0] の通し番号
    base: u64,
    /// 次に出す位置（通し番号、32.32 固定小数点）
    pos: u64,
}

impl Default for Resampler {
    fn default() -> Self {
        Self::new()
    }
}

/// 入力の周波数と再生速度から、出力 1 標本あたりの進み（32.32）
pub fn step(in_rate: u32, rate: f64) -> u64 {
    let r = if rate.is_finite() && rate > 0.0 { rate } else { 1.0 };
    let s = in_rate as f64 * r / OUT_RATE as f64;
    let v = s * 4294967296.0;
    if (v - 4294967296.0).abs() < 0.5 { 1 << 32 } else { (v as u64).clamp(1 << 24, 64 << 32) }
}

impl Resampler {
    pub fn new() -> Self {
        Resampler { inp: VecDeque::new(), base: 0, pos: 0 }
    }

    /// 入れた標本を捨てて、通し番号 0 から始め直す
    pub fn reset(&mut self) {
        self.inp.clear();
        self.base = 0;
        self.pos = 0;
    }

    pub fn push(&mut self, s: [i16; 2]) {
        if self.inp.is_empty() && self.base == 0 {
            // 左端の代わりに最初の標本を複製する（位置 1 から読む）
            self.inp.push_back(s);
            self.pos = 1 << 32;
            self.base = 0;
        }
        self.inp.push_back(s);
    }

    /// これまでに入れた標本の数（複製した左端を除く）
    pub fn pushed(&self) -> u64 {
        (self.base + self.inp.len() as u64).saturating_sub(1)
    }

    /// 次に出す標本の入力上の位置（通し番号、32.32。複製した左端を除く）
    pub fn position(&self) -> u64 {
        self.pos.saturating_sub(1 << 32)
    }

    /// 最後まで出せるよう、末尾を 2 標本延ばす
    pub fn pad_end(&mut self) {
        if let Some(&l) = self.inp.back() {
            self.inp.push_back(l);
            self.inp.push_back(l);
        }
    }

    /// 最大 `max` 標本（ステレオ）を `out` に足す。出した数を返す
    pub fn run(&mut self, out: &mut Vec<i16>, max: usize, step: u64) -> usize {
        let mut n = 0;
        while n < max {
            let i = (self.pos >> 32) - self.base;
            if i < 1 || i as usize + 2 >= self.inp.len() {
                break;
            }
            let i = i as usize;
            let f = ((self.pos >> 16) & 0xffff) as i64;
            for c in 0..2 {
                let xm1 = self.inp[i - 1][c] as i64;
                let x0 = self.inp[i][c] as i64;
                if f == 0 {
                    out.push(x0 as i16);
                    continue;
                }
                let x1 = self.inp[i + 1][c] as i64;
                let x2 = self.inp[i + 2][c] as i64;
                // 2 倍した係数
                let c1 = x1 - xm1;
                let c2 = 2 * xm1 - 5 * x0 + 4 * x1 - x2;
                let c3 = (x2 - xm1) + 3 * (x0 - x1);
                let t = ((((c3 * f) >> 16) + c2) * f) >> 16;
                let y = x0 + (((t + c1) * f + (1 << 16)) >> 17);
                out.push(y.clamp(-32768, 32767) as i16);
            }
            self.pos += step;
            n += 1;
        }
        // 使い終わった入力を捨てる（左端を 1 つ残す）
        let i = ((self.pos >> 32) - self.base) as usize;
        if i > 1 {
            let k = (i - 1).min(self.inp.len());
            self.inp.drain(..k);
            self.base += k as u64;
        }
        n
    }
}

/// 一括で変換する（テスト・確認用）。入力はインターリーブのステレオ
pub fn resample(input: &[i16], in_rate: u32, rate: f64) -> Vec<i16> {
    let mut r = Resampler::new();
    let mut out = Vec::new();
    for s in input.as_chunks::<2>().0 {
        r.push(*s);
    }
    r.pad_end();
    let st = step(in_rate, rate);
    while r.run(&mut out, 4096, st) > 0 {}
    out
}
