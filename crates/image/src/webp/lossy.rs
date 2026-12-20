//! WebP の非可逆圧縮（VP8 のキーフレーム）。仕様は RFC 6386。
//! 端の扱いと計算の順は libwebp に合わせてある（同じ画素になる）

use alloc::vec::Vec;

use super::tables::{AC_QLOOKUP, COEFF_UPDATE_PROBS, DC_QLOOKUP, DEFAULT_COEFF_PROBS, KF_BMODE_PROBS};
use crate::{Error, zeroed};

/// 算術符号（確率つきの 1 ビット）を読む
struct Bool<'a> {
    data: &'a [u8],
    pos: usize,
    value: u64,
    /// 区間の幅 - 1（127〜254）
    range: u32,
    /// `value` のうち、上の 8 ビットより下にあるビット数。負なら足りない
    bits: i32,
    /// データの終わりを超えて足した 0 のバイト数
    over: u32,
}

impl<'a> Bool<'a> {
    fn new(data: &'a [u8]) -> Bool<'a> {
        Bool { data, pos: 0, value: 0, range: 254, bits: -8, over: 0 }
    }

    #[cold]
    fn load_slow(&mut self) {
        let byte = match self.data.get(self.pos) {
            Some(&b) => b,
            None => {
                self.over = self.over.saturating_add(1);
                0
            }
        };
        self.pos += 1;
        self.value = self.value << 8 | byte as u64;
        self.bits += 8;
    }

    #[inline(always)]
    fn get(&mut self, prob: u8) -> bool {
        if self.bits < 0 {
            if let Some(next) = self.data.get(self.pos..self.pos + 8) {
                // 7 バイトまとめて足す
                let seven =
                    u64::from_be_bytes([next[0], next[1], next[2], next[3], next[4], next[5], next[6], next[7]]) >> 8;
                self.value = self.value << 56 | seven;
                self.pos += 7;
                self.bits += 56;
            } else {
                self.load_slow();
            }
        }
        let pos = self.bits as u32;
        let split = (self.range * prob as u32) >> 8;
        let bit = (self.value >> pos) as u32 > split;
        let mut range = if bit {
            self.value -= ((split + 1) as u64) << pos;
            self.range - split
        } else {
            split + 1
        };
        // 幅が 128 以上になるまで左へ寄せる
        let shift = 7 ^ (31 - range.leading_zeros());
        range <<= shift;
        self.bits -= shift as i32;
        self.range = range - 1;
        bit
    }

    /// 上位から `n` ビットの数
    fn literal(&mut self, n: u32) -> u32 {
        (0..n).fold(0, |v, _| v << 1 | self.get(128) as u32)
    }

    /// `n` ビットの数と符号
    fn signed(&mut self, n: u32) -> i32 {
        let v = self.literal(n) as i32;
        if self.get(128) { -v } else { v }
    }

    /// 印が立っていれば符号つきの数、なければ 0
    fn optional(&mut self, n: u32) -> i32 {
        if self.get(128) { self.signed(n) } else { 0 }
    }

    /// 木をたどって値を読む。葉は 0 以下（値の符号を反転したもの）
    fn tree(&mut self, tree: &[i8], probs: &[u8]) -> usize {
        let mut i = 0;
        loop {
            let next = tree[i + self.get(probs[i >> 1]) as usize];
            if next <= 0 {
                return (-next) as usize;
            }
            i = next as usize;
        }
    }

    fn truncated(&self) -> bool {
        self.over > 8
    }
}

// 4x4 の予測の種類（RFC の並び）
const B_DC: u8 = 0;
const B_TM: u8 = 1;
const B_VE: u8 = 2;
const B_HE: u8 = 3;
const B_LD: u8 = 4;
const B_RD: u8 = 5;
const B_VR: u8 = 6;
const B_VL: u8 = 7;
const B_HD: u8 = 8;
// 16x16 と色差の予測の種類は、4x4 の最初の 4 つと同じ番号を使う
const DC_PRED: u8 = B_DC;
const TM_PRED: u8 = B_TM;
const V_PRED: u8 = B_VE;
const H_PRED: u8 = B_HE;

#[rustfmt::skip]
const BMODE_TREE: [i8; 18] = [
    -(B_DC as i8), 2,
    -(B_TM as i8), 4,
    -(B_VE as i8), 6,
    8, 12,
    -(B_HE as i8), 10,
    -(B_RD as i8), -(B_VR as i8),
    -(B_LD as i8), 14,
    -(B_VL as i8), 16,
    -(B_HD as i8), -9,
];

/// 係数の位置 → 確率の帯（17 番目は、16 個読み終えたあとに触る番兵）
const BANDS: [u8; 17] = [0, 1, 2, 3, 6, 4, 5, 6, 6, 6, 6, 6, 6, 6, 6, 7, 0];
const ZIGZAG: [u8; 16] = [0, 1, 4, 8, 5, 2, 3, 6, 9, 12, 13, 10, 7, 11, 14, 15];
const CAT3: [u8; 3] = [173, 148, 140];
const CAT4: [u8; 4] = [176, 155, 140, 135];
const CAT5: [u8; 5] = [180, 157, 141, 134, 130];
const CAT6: [u8; 11] = [254, 254, 243, 230, 196, 177, 153, 140, 133, 130, 129];

type Probs = [[[u8; 11]; 3]; 8];

/// 4x4 ブロック 1 つ分の係数を読む。戻り値は「最後の 0 でない係数の位置 + 1」（1 つもなければ `first`）
fn coefficients(br: &mut Bool, probs: &Probs, ctx: usize, dq: [i32; 2], first: usize, out: &mut [i16]) -> usize {
    let mut n = first;
    let mut p = &probs[BANDS[n] as usize][ctx];
    while n < 16 {
        if !br.get(p[0]) {
            return n;
        }
        while !br.get(p[1]) {
            n += 1;
            p = &probs[BANDS[n] as usize][0];
            if n == 16 {
                return 16;
            }
        }
        let next = &probs[BANDS[n + 1] as usize];
        let v;
        if !br.get(p[2]) {
            v = 1;
            p = &next[1];
        } else {
            v = if !br.get(p[3]) {
                if !br.get(p[4]) { 2 } else { 3 + br.get(p[5]) as i32 }
            } else if !br.get(p[6]) {
                if !br.get(p[7]) { 5 + br.get(159) as i32 } else { 7 + 2 * br.get(165) as i32 + br.get(145) as i32 }
            } else {
                let bit1 = br.get(p[8]) as usize;
                let bit0 = br.get(p[9 + bit1]) as usize;
                let cat = 2 * bit1 + bit0;
                let extra: &[u8] = [&CAT3[..], &CAT4, &CAT5, &CAT6][cat];
                let mut v = 0;
                for &prob in extra {
                    v = 2 * v + br.get(prob) as i32;
                }
                v + 3 + (8 << cat)
            };
            p = &next[2];
        }
        let v = if br.get(128) { -v } else { v };
        out[ZIGZAG[n] as usize] = (v * dq[(n > 0) as usize]) as i16;
        n += 1;
    }
    16
}

/// 逆 WHT。16 個の DC を、各ブロックの先頭の係数へ配る
fn wht(input: &[i16; 16], coeffs: &mut [i16]) {
    let mut tmp = [0i32; 16];
    for i in 0..4 {
        let a0 = input[i] as i32 + input[12 + i] as i32;
        let a1 = input[4 + i] as i32 + input[8 + i] as i32;
        let a2 = input[4 + i] as i32 - input[8 + i] as i32;
        let a3 = input[i] as i32 - input[12 + i] as i32;
        tmp[i] = a0 + a1;
        tmp[8 + i] = a0 - a1;
        tmp[4 + i] = a3 + a2;
        tmp[12 + i] = a3 - a2;
    }
    for i in 0..4 {
        let dc = tmp[i * 4] + 3;
        let a0 = dc + tmp[3 + i * 4];
        let a1 = tmp[1 + i * 4] + tmp[2 + i * 4];
        let a2 = tmp[1 + i * 4] - tmp[2 + i * 4];
        let a3 = dc - tmp[3 + i * 4];
        coeffs[i * 64] = ((a0 + a1) >> 3) as i16;
        coeffs[i * 64 + 16] = ((a3 + a2) >> 3) as i16;
        coeffs[i * 64 + 32] = ((a0 - a1) >> 3) as i16;
        coeffs[i * 64 + 48] = ((a3 - a2) >> 3) as i16;
    }
}

// 作業用のバッファ（マクロブロック 1 つと、その上・左の画素）。1 行 32 バイト
const BPS: usize = 32;
const Y_OFF: usize = BPS + 8;
const U_OFF: usize = Y_OFF + BPS * 16 + BPS;
const V_OFF: usize = U_OFF + 16;
const WORK: usize = BPS * 17 + BPS * 9;

#[inline(always)]
fn clip(v: i32) -> u8 {
    v.clamp(0, 255) as u8
}

/// 逆 DCT をして、予測に足す
fn idct(coeffs: &[i16], w: &mut [u8], at: usize) {
    // 壊れたデータでは係数が大きくなるので、積は 64 ビットで計算する
    let mul1 = |a: i32| ((a as i64 * 20091) >> 16) as i32 + a;
    let mul2 = |a: i32| ((a as i64 * 35468) >> 16) as i32;
    let c = |i: usize| coeffs[i] as i32;
    let mut tmp = [0i32; 16];
    for i in 0..4 {
        let a = c(i) + c(8 + i);
        let b = c(i) - c(8 + i);
        let cc = mul2(c(4 + i)) - mul1(c(12 + i));
        let d = mul1(c(4 + i)) + mul2(c(12 + i));
        tmp[i * 4] = a + d;
        tmp[i * 4 + 1] = b + cc;
        tmp[i * 4 + 2] = b - cc;
        tmp[i * 4 + 3] = a - d;
    }
    for i in 0..4 {
        let dc = tmp[i] + 4;
        let a = dc + tmp[8 + i];
        let b = dc - tmp[8 + i];
        let cc = mul2(tmp[4 + i]) - mul1(tmp[12 + i]);
        let d = mul1(tmp[4 + i]) + mul2(tmp[12 + i]);
        let row = &mut w[at + i * BPS..at + i * BPS + 4];
        row[0] = clip(row[0] as i32 + ((a + d) >> 3));
        row[1] = clip(row[1] as i32 + ((b + cc) >> 3));
        row[2] = clip(row[2] as i32 + ((b - cc) >> 3));
        row[3] = clip(row[3] as i32 + ((a - d) >> 3));
    }
}

/// 係数を予測に足す。`nz`: 0 = 係数なし、1 = DC だけ、2 = 全部
fn add_residual(nz: u8, coeffs: &[i16], w: &mut [u8], at: usize) {
    match nz {
        0 => {}
        1 => {
            let dc = (coeffs[0] as i32 + 4) >> 3;
            for row in 0..4 {
                for p in &mut w[at + row * BPS..at + row * BPS + 4] {
                    *p = clip(*p as i32 + dc);
                }
            }
        }
        _ => idct(coeffs, w, at),
    }
}

/// 大きさ `size` の正方形を、上と左の画素から予測する（16x16 と色差）
fn predict_block(w: &mut [u8], at: usize, size: usize, mode: u8, has_top: bool, has_left: bool) {
    let top = at - BPS;
    match mode {
        DC_PRED => {
            let shift = size.trailing_zeros();
            let sum_top: u32 = w[top..top + size].iter().map(|&p| p as u32).sum();
            let sum_left: u32 = (0..size).map(|j| w[at + j * BPS - 1] as u32).sum();
            let dc = match (has_top, has_left) {
                (true, true) => (sum_top + sum_left + size as u32) >> (shift + 1),
                (true, false) => (sum_top + (size as u32 >> 1)) >> shift,
                (false, true) => (sum_left + (size as u32 >> 1)) >> shift,
                (false, false) => 0x80,
            };
            for j in 0..size {
                w[at + j * BPS..at + j * BPS + size].fill(dc as u8);
            }
        }
        TM_PRED => {
            let corner = w[top - 1] as i32;
            for j in 0..size {
                let left = w[at + j * BPS - 1] as i32 - corner;
                for i in 0..size {
                    w[at + j * BPS + i] = clip(w[top + i] as i32 + left);
                }
            }
        }
        V_PRED => {
            for j in 0..size {
                w.copy_within(top..top + size, at + j * BPS);
            }
        }
        _ => {
            for j in 0..size {
                let left = w[at + j * BPS - 1];
                w[at + j * BPS..at + j * BPS + size].fill(left);
            }
        }
    }
}

/// 4x4 の予測
fn predict_4x4(w: &mut [u8], at: usize, mode: u8) {
    let top = at - BPS;
    // X = 左上、A〜H = 上と右上、I〜L = 左
    let t = |i: usize| w[top + i] as u32;
    let l = |j: usize| w[at + j * BPS - 1] as u32;
    let x = w[top - 1] as u32;
    let (a, b, c, d, e, f, g, h) = (t(0), t(1), t(2), t(3), t(4), t(5), t(6), t(7));
    let (i, j, k, ll) = (l(0), l(1), l(2), l(3));
    let avg2 = |a: u32, b: u32| ((a + b + 1) >> 1) as u8;
    let avg3 = |a: u32, b: u32, c: u32| ((a + 2 * b + c + 2) >> 2) as u8;
    // (x, y) の並びで値を置く
    macro_rules! put {
        ($($v:expr => $(($px:expr, $py:expr)),+;)+) => {
            {$({ let v = $v; $(w[at + $px + $py * BPS] = v;)+ })+}
        };
    }
    match mode {
        B_DC => {
            let dc = ((a + b + c + d + i + j + k + ll + 4) >> 3) as u8;
            for row in 0..4 {
                w[at + row * BPS..at + row * BPS + 4].fill(dc);
            }
        }
        B_TM => {
            for (row, left) in [i, j, k, ll].into_iter().enumerate() {
                for (col, above) in [a, b, c, d].into_iter().enumerate() {
                    w[at + row * BPS + col] = clip(above as i32 + left as i32 - x as i32);
                }
            }
        }
        B_VE => {
            let line = [avg3(x, a, b), avg3(a, b, c), avg3(b, c, d), avg3(c, d, e)];
            for row in 0..4 {
                w[at + row * BPS..at + row * BPS + 4].copy_from_slice(&line);
            }
        }
        B_HE => {
            for (row, v) in [avg3(x, i, j), avg3(i, j, k), avg3(j, k, ll), avg3(k, ll, ll)].into_iter().enumerate() {
                w[at + row * BPS..at + row * BPS + 4].fill(v);
            }
        }
        B_LD => put! {
            avg3(a, b, c) => (0, 0);
            avg3(b, c, d) => (1, 0), (0, 1);
            avg3(c, d, e) => (2, 0), (1, 1), (0, 2);
            avg3(d, e, f) => (3, 0), (2, 1), (1, 2), (0, 3);
            avg3(e, f, g) => (3, 1), (2, 2), (1, 3);
            avg3(f, g, h) => (3, 2), (2, 3);
            avg3(g, h, h) => (3, 3);
        },
        B_RD => put! {
            avg3(j, k, ll) => (0, 3);
            avg3(i, j, k) => (1, 3), (0, 2);
            avg3(x, i, j) => (2, 3), (1, 2), (0, 1);
            avg3(a, x, i) => (3, 3), (2, 2), (1, 1), (0, 0);
            avg3(b, a, x) => (3, 2), (2, 1), (1, 0);
            avg3(c, b, a) => (3, 1), (2, 0);
            avg3(d, c, b) => (3, 0);
        },
        B_VR => put! {
            avg2(x, a) => (0, 0), (1, 2);
            avg2(a, b) => (1, 0), (2, 2);
            avg2(b, c) => (2, 0), (3, 2);
            avg2(c, d) => (3, 0);
            avg3(k, j, i) => (0, 3);
            avg3(j, i, x) => (0, 2);
            avg3(i, x, a) => (0, 1), (1, 3);
            avg3(x, a, b) => (1, 1), (2, 3);
            avg3(a, b, c) => (2, 1), (3, 3);
            avg3(b, c, d) => (3, 1);
        },
        B_VL => put! {
            avg2(a, b) => (0, 0);
            avg2(b, c) => (1, 0), (0, 2);
            avg2(c, d) => (2, 0), (1, 2);
            avg2(d, e) => (3, 0), (2, 2);
            avg3(a, b, c) => (0, 1);
            avg3(b, c, d) => (1, 1), (0, 3);
            avg3(c, d, e) => (2, 1), (1, 3);
            avg3(d, e, f) => (3, 1), (2, 3);
            avg3(e, f, g) => (3, 2);
            avg3(f, g, h) => (3, 3);
        },
        B_HD => put! {
            avg2(i, x) => (0, 0), (2, 1);
            avg2(j, i) => (0, 1), (2, 2);
            avg2(k, j) => (0, 2), (2, 3);
            avg2(ll, k) => (0, 3);
            avg3(a, b, c) => (3, 0);
            avg3(x, a, b) => (2, 0);
            avg3(i, x, a) => (1, 0), (3, 1);
            avg3(j, i, x) => (1, 1), (3, 2);
            avg3(k, j, i) => (1, 2), (3, 3);
            avg3(ll, k, j) => (1, 3);
        },
        _ => put! {
            avg2(i, j) => (0, 0);
            avg2(j, k) => (2, 0), (0, 1);
            avg2(k, ll) => (2, 1), (0, 2);
            avg3(i, j, k) => (1, 0);
            avg3(j, k, ll) => (3, 0), (1, 1);
            avg3(k, ll, ll) => (3, 1), (1, 2);
            ll as u8 => (3, 2), (2, 2), (0, 3), (1, 3), (2, 3), (3, 3);
        },
    }
}

/// 量子化の刻み（[DC, AC]）
#[derive(Clone, Copy, Default)]
struct Quant {
    y1: [i32; 2],
    y2: [i32; 2],
    uv: [i32; 2],
}

/// マクロブロックごとのループフィルタの強さ
#[derive(Clone, Copy, Default)]
struct Filter {
    /// 0 ならフィルタをかけない
    limit: u8,
    ilevel: u8,
    hev: u8,
    /// 内側の 4x4 の境界にもかける
    inner: bool,
}

// ループフィルタ。`at` は境界のすぐ先の画素、`step` は境界をまたぐ向きの歩幅

#[inline(always)]
fn px(p: &[u8], at: usize) -> i32 {
    p[at] as i32
}

/// 境界の両側 2 画素の差が小さい
#[inline(always)]
fn needs_filter(p: &[u8], at: usize, step: usize, thresh2: i32) -> bool {
    let (p1, p0, q0, q1) = (px(p, at - 2 * step), px(p, at - step), px(p, at), px(p, at + step));
    4 * (p0 - q0).abs() + (p1 - q1).abs() <= thresh2
}

#[inline(always)]
fn needs_filter2(p: &[u8], at: usize, step: usize, thresh2: i32, ithresh: i32) -> bool {
    let (p3, p2, p1, p0) = (px(p, at - 4 * step), px(p, at - 3 * step), px(p, at - 2 * step), px(p, at - step));
    let (q0, q1, q2, q3) = (px(p, at), px(p, at + step), px(p, at + 2 * step), px(p, at + 3 * step));
    if 4 * (p0 - q0).abs() + (p1 - q1).abs() > thresh2 {
        return false;
    }
    (p3 - p2).abs() <= ithresh
        && (p2 - p1).abs() <= ithresh
        && (p1 - p0).abs() <= ithresh
        && (q3 - q2).abs() <= ithresh
        && (q2 - q1).abs() <= ithresh
        && (q1 - q0).abs() <= ithresh
}

/// 境界の近くに強い変化がある
#[inline(always)]
fn hev(p: &[u8], at: usize, step: usize, thresh: i32) -> bool {
    let (p1, p0, q0, q1) = (px(p, at - 2 * step), px(p, at - step), px(p, at), px(p, at + step));
    (p1 - p0).abs() > thresh || (q1 - q0).abs() > thresh
}

/// 両側 1 画素ずつ直す
#[inline(always)]
fn filter2(p: &mut [u8], at: usize, step: usize) {
    let (p1, p0, q0, q1) = (px(p, at - 2 * step), px(p, at - step), px(p, at), px(p, at + step));
    let a = 3 * (q0 - p0) + (p1 - q1).clamp(-128, 127);
    let a1 = ((a + 4) >> 3).clamp(-16, 15);
    let a2 = ((a + 3) >> 3).clamp(-16, 15);
    p[at - step] = clip(p0 + a2);
    p[at] = clip(q0 - a1);
}

/// 両側 2 画素ずつ直す
#[inline(always)]
fn filter4(p: &mut [u8], at: usize, step: usize) {
    let (p1, p0, q0, q1) = (px(p, at - 2 * step), px(p, at - step), px(p, at), px(p, at + step));
    let a = 3 * (q0 - p0);
    let a1 = ((a + 4) >> 3).clamp(-16, 15);
    let a2 = ((a + 3) >> 3).clamp(-16, 15);
    let a3 = (a1 + 1) >> 1;
    p[at - 2 * step] = clip(p1 + a3);
    p[at - step] = clip(p0 + a2);
    p[at] = clip(q0 - a1);
    p[at + step] = clip(q1 - a3);
}

/// 両側 3 画素ずつ直す
#[inline(always)]
fn filter6(p: &mut [u8], at: usize, step: usize) {
    let (p2, p1, p0) = (px(p, at - 3 * step), px(p, at - 2 * step), px(p, at - step));
    let (q0, q1, q2) = (px(p, at), px(p, at + step), px(p, at + 2 * step));
    let a = (3 * (q0 - p0) + (p1 - q1).clamp(-128, 127)).clamp(-128, 127);
    let a1 = (27 * a + 63) >> 7;
    let a2 = (18 * a + 63) >> 7;
    let a3 = (9 * a + 63) >> 7;
    p[at - 3 * step] = clip(p2 + a3);
    p[at - 2 * step] = clip(p1 + a2);
    p[at - step] = clip(p0 + a1);
    p[at] = clip(q0 - a1);
    p[at + step] = clip(q1 - a2);
    p[at + 2 * step] = clip(q2 - a3);
}

/// 簡易フィルタ。境界に沿って `along` ずつ 16 画素
fn simple_edge(p: &mut [u8], at: usize, step: usize, along: usize, thresh: i32) {
    let thresh2 = 2 * thresh + 1;
    for i in 0..16 {
        if needs_filter(p, at + i * along, step, thresh2) {
            filter2(p, at + i * along, step);
        }
    }
}

/// 境界をまたぐ 8 画素（手前 4、先 4）にフィルタをかける。変えたら true
#[inline(always)]
fn filter_across(v: &mut [u8; 8], thresh2: i32, f: Filter, mb_edge: bool) -> bool {
    if !needs_filter2(v, 4, 1, thresh2, f.ilevel as i32) {
        return false;
    }
    if hev(v, 4, 1, f.hev as i32) {
        filter2(v, 4, 1);
    } else if mb_edge {
        filter6(v, 4, 1);
    } else {
        filter4(v, 4, 1);
    }
    true
}

/// 通常のフィルタを横の境界にかける。`step` は 1 行の長さ、境界に沿って `size` 画素。
/// `mb_edge`: マクロブロックの境界（強くかける）
fn normal_edge(p: &mut [u8], at: usize, step: usize, size: usize, thresh: i32, f: Filter, mb_edge: bool) {
    let thresh2 = 2 * thresh + 1;
    let Some(top) = at.checked_sub(4 * step) else { return };
    // 境界をまたぐ 8 行を手元に写して、列ごとにかける
    let mut rows = [[0u8; 16]; 8];
    for (r, row) in rows.iter_mut().enumerate() {
        row[..size].copy_from_slice(&p[top + r * step..top + r * step + size]);
    }
    for i in 0..size {
        let mut v = [rows[0][i], rows[1][i], rows[2][i], rows[3][i], rows[4][i], rows[5][i], rows[6][i], rows[7][i]];
        if filter_across(&mut v, thresh2, f, mb_edge) {
            for r in 1..7 {
                rows[r][i] = v[r];
            }
        }
    }
    for (r, row) in rows.iter().enumerate().take(7).skip(1) {
        p[top + r * step..top + r * step + size].copy_from_slice(&row[..size]);
    }
}

/// 通常のフィルタを縦の境界にかける。`stride` ごとの `size` 行
fn normal_edge_rows(p: &mut [u8], at: usize, stride: usize, size: usize, thresh: i32, f: Filter, mb_edge: bool) {
    let thresh2 = 2 * thresh + 1;
    for i in 0..size {
        let at = at + i * stride;
        let Some(v) = p.get_mut(at.wrapping_sub(4)..at + 4) else { return };
        let v: &mut [u8; 8] = v.try_into().unwrap();
        filter_across(v, thresh2, f, mb_edge);
    }
}

/// 読み終えた 1 枚（Y・U・V の面。幅と高さは 16 の倍数に切り上げてある）
pub struct Frame {
    pub width: u32,
    pub height: u32,
    pub y: Vec<u8>,
    pub u: Vec<u8>,
    pub v: Vec<u8>,
    pub stride: usize,
    pub uv_stride: usize,
}

/// フレームの先頭（キーフレームの印と大きさ）。戻り値は（幅、高さ、最初の区画の長さ）
fn frame_header(data: &[u8]) -> Result<(u32, u32, usize), Error> {
    let head = data.get(..10).ok_or(Error::Broken)?;
    let tag = head[0] as u32 | (head[1] as u32) << 8 | (head[2] as u32) << 16;
    if head[3..6] != [0x9D, 0x01, 0x2A] {
        return Err(Error::Broken);
    }
    // キーフレームで、表示するフレームであること
    if tag & 1 != 0 || tag >> 1 & 7 > 3 || tag >> 4 & 1 == 0 {
        return Err(Error::Unsupported);
    }
    let width = (head[6] as u32 | (head[7] as u32) << 8) & 0x3FFF;
    let height = (head[8] as u32 | (head[9] as u32) << 8) & 0x3FFF;
    Ok((width, height, (tag >> 5) as usize))
}

pub fn size(data: &[u8]) -> Option<(u32, u32)> {
    frame_header(data).ok().map(|(width, height, _)| (width, height))
}

pub fn decode(data: &[u8]) -> Result<Frame, Error> {
    let (width, height, first_size) = frame_header(data)?;
    if width == 0 || height == 0 {
        return Err(Error::Broken);
    }
    if width as u64 * height as u64 > crate::MAX_PIXELS {
        return Err(Error::TooLarge);
    }
    let rest = &data[10..];
    let first = rest.get(..first_size).ok_or(Error::Broken)?;
    let mut br = Bool::new(first);
    br.get(128); // 色空間
    br.get(128); // 範囲の切り詰め方

    // 区分け（場所ごとに量子化とフィルタの強さを変える）
    let segmented = br.get(128);
    let mut update_map = false;
    let mut absolute = false;
    let mut segment_quant = [0i32; 4];
    let mut segment_filter = [0i32; 4];
    let mut segment_probs = [255u8; 3];
    if segmented {
        update_map = br.get(128);
        if br.get(128) {
            absolute = br.get(128);
            for q in &mut segment_quant {
                *q = br.optional(7);
            }
            for f in &mut segment_filter {
                *f = br.optional(6);
            }
        }
        if update_map {
            for p in &mut segment_probs {
                *p = if br.get(128) { br.literal(8) as u8 } else { 255 };
            }
        }
    }

    // ループフィルタ
    let simple = br.get(128);
    let level = br.literal(6) as i32;
    let sharpness = br.literal(3) as i32;
    let use_lf_delta = br.get(128);
    let mut ref_lf_delta = [0i32; 4];
    let mut mode_lf_delta = [0i32; 4];
    if use_lf_delta && br.get(128) {
        for d in ref_lf_delta.iter_mut().chain(&mut mode_lf_delta) {
            if br.get(128) {
                *d = br.signed(6);
            }
        }
    }
    // 0 = なし、1 = 簡易、2 = 通常
    let filter_type = if level == 0 {
        0
    } else if simple {
        1
    } else {
        2
    };

    // 係数の区画
    let part_count = 1usize << br.literal(2);
    let sizes = rest[first_size..].get(..3 * (part_count - 1)).ok_or(Error::Broken)?;
    let mut part_data = &rest[first_size + sizes.len()..];
    let mut parts: Vec<Bool> = Vec::new();
    for i in 0..part_count {
        let size = match sizes.get(i * 3..i * 3 + 3) {
            Some(s) => (s[0] as usize | (s[1] as usize) << 8 | (s[2] as usize) << 16).min(part_data.len()),
            None => part_data.len(),
        };
        parts.push(Bool::new(&part_data[..size]));
        part_data = &part_data[size..];
    }

    // 量子化
    let base_q = br.literal(7) as i32;
    let (dqy1_dc, dqy2_dc, dqy2_ac, dquv_dc, dquv_ac) =
        (br.optional(4), br.optional(4), br.optional(4), br.optional(4), br.optional(4));
    let mut quants = [Quant::default(); 4];
    for (i, m) in quants.iter_mut().enumerate() {
        let q = if !segmented {
            base_q
        } else if absolute {
            segment_quant[i]
        } else {
            segment_quant[i] + base_q
        };
        let dc = |q: i32, max: i32| DC_QLOOKUP[q.clamp(0, max) as usize] as i32;
        let ac = |q: i32| AC_QLOOKUP[q.clamp(0, 127) as usize] as i32;
        m.y1 = [dc(q + dqy1_dc, 127), ac(q)];
        m.y2 = [dc(q + dqy2_dc, 127) * 2, ((ac(q + dqy2_ac) * 101581) >> 16).max(8)];
        m.uv = [dc(q + dquv_dc, 117), ac(q + dquv_ac)];
    }

    // フィルタの強さ [区分][4x4 の予測か]
    let mut strengths = [[Filter::default(); 2]; 4];
    if filter_type > 0 {
        for (s, pair) in strengths.iter_mut().enumerate() {
            let base = if !segmented {
                level
            } else if absolute {
                segment_filter[s]
            } else {
                segment_filter[s] + level
            };
            for (i4x4, f) in pair.iter_mut().enumerate() {
                let mut level = base;
                if use_lf_delta {
                    level += ref_lf_delta[0];
                    if i4x4 == 1 {
                        level += mode_lf_delta[0];
                    }
                }
                let level = level.clamp(0, 63);
                if level > 0 {
                    let mut ilevel = level;
                    if sharpness > 0 {
                        ilevel >>= if sharpness > 4 { 2 } else { 1 };
                        ilevel = ilevel.min(9 - sharpness);
                    }
                    let ilevel = ilevel.max(1);
                    f.ilevel = ilevel as u8;
                    f.limit = (2 * level + ilevel) as u8;
                    f.hev = if level >= 40 {
                        2
                    } else if level >= 15 {
                        1
                    } else {
                        0
                    };
                }
                f.inner = i4x4 == 1;
            }
        }
    }

    br.get(128); // 確率を次のフレームへ持ち越すか（1 枚だけなので関係ない）
    let mut probs = DEFAULT_COEFF_PROBS;
    for (t, bands) in probs.iter_mut().enumerate() {
        for (b, contexts) in bands.iter_mut().enumerate() {
            for (c, nodes) in contexts.iter_mut().enumerate() {
                for (n, p) in nodes.iter_mut().enumerate() {
                    if br.get(COEFF_UPDATE_PROBS[t][b][c][n]) {
                        *p = br.literal(8) as u8;
                    }
                }
            }
        }
    }
    let skip_prob = if br.get(128) { Some(br.literal(8) as u8) } else { None };
    if br.truncated() {
        return Err(Error::Broken);
    }

    let (mb_w, mb_h) = ((width as usize).div_ceil(16), (height as usize).div_ceil(16));
    let (stride, uv_stride) = (mb_w * 16, mb_w * 8);
    let mut frame = Frame {
        width,
        height,
        y: zeroed(stride * mb_h * 16)?,
        u: zeroed(uv_stride * mb_h * 8)?,
        v: zeroed(uv_stride * mb_h * 8)?,
        stride,
        uv_stride,
    };

    // 上のマクロブロックから引き継ぐもの
    let mut top_modes: Vec<u8> = zeroed(mb_w * 4)?; // 4x4 の予測の種類（下端の 4 つ）
    let mut top_nz: Vec<[u8; 9]> = zeroed(mb_w)?; // 係数があったか（Y 4、U 2、V 2、Y2 1）
    let mut top_y: Vec<u8> = zeroed(mb_w * 16 + 4)?; // フィルタ前の下端の画素
    let mut top_u: Vec<u8> = zeroed(mb_w * 8)?;
    let mut top_v: Vec<u8> = zeroed(mb_w * 8)?;
    let mut filters: Vec<Filter> = zeroed(mb_w)?;
    let mut w = [0u8; WORK];

    for mb_y in 0..mb_h {
        let mut left_modes = [B_DC; 4];
        let mut left_nz = [0u8; 9];
        let part = mb_y & (part_count - 1);
        for mb_x in 0..mb_w {
            // 予測の種類
            let segment = if update_map {
                if !br.get(segment_probs[0]) {
                    br.get(segment_probs[1]) as usize
                } else {
                    2 + br.get(segment_probs[2]) as usize
                }
            } else {
                0
            };
            let skip = skip_prob.is_some_and(|p| br.get(p));
            let i4x4 = !br.get(145);
            let mut modes = [B_DC; 16];
            let above = &mut top_modes[mb_x * 4..mb_x * 4 + 4];
            if !i4x4 {
                let ymode = if br.get(156) {
                    if br.get(128) { TM_PRED } else { H_PRED }
                } else if br.get(163) {
                    V_PRED
                } else {
                    DC_PRED
                };
                modes[0] = ymode;
                above.fill(ymode);
                left_modes.fill(ymode);
            } else {
                for y in 0..4 {
                    let mut left = left_modes[y];
                    for x in 0..4 {
                        let mode = br.tree(&BMODE_TREE, &KF_BMODE_PROBS[above[x] as usize][left as usize]) as u8;
                        modes[y * 4 + x] = mode;
                        above[x] = mode;
                        left = mode;
                    }
                    left_modes[y] = left;
                }
            }
            let uv_mode = if !br.get(142) {
                DC_PRED
            } else if !br.get(114) {
                V_PRED
            } else if br.get(183) {
                TM_PRED
            } else {
                H_PRED
            };

            // 係数。ブロックは Y 16 個、U 4 個、V 4 個の順
            let mut coeffs = [0i16; 24 * 16];
            let mut nz = [0u8; 24];
            let tnz = &mut top_nz[mb_x];
            if skip {
                tnz[..8].fill(0);
                left_nz[..8].fill(0);
                if !i4x4 {
                    (tnz[8], left_nz[8]) = (0, 0);
                }
            } else {
                let tr = &mut parts[part];
                let q = &quants[segment];
                let first = if i4x4 {
                    0
                } else {
                    // 16 個の DC は、まとめて 1 ブロックになっている
                    let mut dc = [0i16; 16];
                    let n = coefficients(tr, &probs[1], (tnz[8] + left_nz[8]) as usize, q.y2, 0, &mut dc);
                    (tnz[8], left_nz[8]) = ((n > 0) as u8, (n > 0) as u8);
                    if n > 1 {
                        wht(&dc, &mut coeffs);
                    } else {
                        let dc0 = ((dc[0] as i32 + 3) >> 3) as i16;
                        for block in coeffs[..256].chunks_exact_mut(16) {
                            block[0] = dc0;
                        }
                    }
                    1
                };
                let y_probs = &probs[if i4x4 { 3 } else { 0 }];
                let mut block = 0;
                // （面の先頭の文脈の位置、1 辺のブロック数、確率、刻み、最初の係数）
                for (base, side, probs, dq, first) in
                    [(0, 4, y_probs, q.y1, first), (4, 2, &probs[2], q.uv, 0), (6, 2, &probs[2], q.uv, 0)]
                {
                    for y in 0..side {
                        let mut left = left_nz[base + y];
                        for x in 0..side {
                            let out = &mut coeffs[block * 16..block * 16 + 16];
                            let n = coefficients(tr, probs, (left + tnz[base + x]) as usize, dq, first, out);
                            left = (n > first) as u8;
                            tnz[base + x] = left;
                            nz[block] = if n > 1 { 2 } else { (out[0] != 0) as u8 };
                            block += 1;
                        }
                        left_nz[base + y] = left;
                    }
                }
            }
            if filter_type > 0 {
                let mut f = strengths[segment][i4x4 as usize];
                f.inner |= nz.iter().any(|&n| n != 0);
                filters[mb_x] = f;
            }

            // 作業用のバッファに、左と上の画素を用意する
            if mb_x > 0 {
                for j in 0..17 {
                    w.copy_within(Y_OFF - BPS + j * BPS + 12..Y_OFF - BPS + j * BPS + 16, Y_OFF - BPS + j * BPS - 4);
                }
                for j in 0..9 {
                    w.copy_within(U_OFF - BPS + j * BPS + 4..U_OFF - BPS + j * BPS + 8, U_OFF - BPS + j * BPS - 4);
                    w.copy_within(V_OFF - BPS + j * BPS + 4..V_OFF - BPS + j * BPS + 8, V_OFF - BPS + j * BPS - 4);
                }
            } else {
                // 画面の左の外は 129、上の外は 127
                for j in 0..16 {
                    w[Y_OFF + j * BPS - 1] = 129;
                }
                for j in 0..8 {
                    w[U_OFF + j * BPS - 1] = 129;
                    w[V_OFF + j * BPS - 1] = 129;
                }
                if mb_y > 0 {
                    (w[Y_OFF - BPS - 1], w[U_OFF - BPS - 1], w[V_OFF - BPS - 1]) = (129, 129, 129);
                } else {
                    w[Y_OFF - BPS - 1..Y_OFF - BPS + 20].fill(127);
                    w[U_OFF - BPS - 1..U_OFF - BPS + 8].fill(127);
                    w[V_OFF - BPS - 1..V_OFF - BPS + 8].fill(127);
                }
            }
            if mb_y > 0 {
                w[Y_OFF - BPS..Y_OFF - BPS + 16].copy_from_slice(&top_y[mb_x * 16..mb_x * 16 + 16]);
                w[U_OFF - BPS..U_OFF - BPS + 8].copy_from_slice(&top_u[mb_x * 8..mb_x * 8 + 8]);
                w[V_OFF - BPS..V_OFF - BPS + 8].copy_from_slice(&top_v[mb_x * 8..mb_x * 8 + 8]);
            }

            // 予測して、係数を足す
            if i4x4 {
                if mb_y > 0 {
                    // 右上の 4 画素。右端のマクロブロックでは、上の行の最後の画素をくり返す
                    let top_right = Y_OFF - BPS + 16;
                    if mb_x + 1 < mb_w {
                        w[top_right..top_right + 4].copy_from_slice(&top_y[mb_x * 16 + 16..mb_x * 16 + 20]);
                    } else {
                        w[top_right..top_right + 4].fill(top_y[mb_x * 16 + 15]);
                    }
                }
                // 2〜4 段目の右端のブロックも、同じ右上の画素を使う
                for row in [3, 7, 11] {
                    w.copy_within(Y_OFF - BPS + 16..Y_OFF - BPS + 20, Y_OFF + row * BPS + 16);
                }
                for n in 0..16 {
                    let at = Y_OFF + (n & 3) * 4 + (n >> 2) * 4 * BPS;
                    predict_4x4(&mut w, at, modes[n]);
                    add_residual(nz[n], &coeffs[n * 16..n * 16 + 16], &mut w, at);
                }
            } else {
                predict_block(&mut w, Y_OFF, 16, modes[0], mb_y > 0, mb_x > 0);
                for n in 0..16 {
                    let at = Y_OFF + (n & 3) * 4 + (n >> 2) * 4 * BPS;
                    add_residual(nz[n], &coeffs[n * 16..n * 16 + 16], &mut w, at);
                }
            }
            for (plane, offset) in [(0, U_OFF), (1, V_OFF)] {
                predict_block(&mut w, offset, 8, uv_mode, mb_y > 0, mb_x > 0);
                for n in 0..4 {
                    let block = 16 + plane * 4 + n;
                    let at = offset + (n & 1) * 4 + (n >> 1) * 4 * BPS;
                    add_residual(nz[block], &coeffs[block * 16..block * 16 + 16], &mut w, at);
                }
            }

            // 下端を次の行の予測用に取っておき（フィルタをかける前の画素）、面へ写す
            top_y[mb_x * 16..mb_x * 16 + 16].copy_from_slice(&w[Y_OFF + 15 * BPS..Y_OFF + 15 * BPS + 16]);
            top_u[mb_x * 8..mb_x * 8 + 8].copy_from_slice(&w[U_OFF + 7 * BPS..U_OFF + 7 * BPS + 8]);
            top_v[mb_x * 8..mb_x * 8 + 8].copy_from_slice(&w[V_OFF + 7 * BPS..V_OFF + 7 * BPS + 8]);
            for j in 0..16 {
                let at = (mb_y * 16 + j) * stride + mb_x * 16;
                frame.y[at..at + 16].copy_from_slice(&w[Y_OFF + j * BPS..Y_OFF + j * BPS + 16]);
            }
            for j in 0..8 {
                let at = (mb_y * 8 + j) * uv_stride + mb_x * 8;
                frame.u[at..at + 8].copy_from_slice(&w[U_OFF + j * BPS..U_OFF + j * BPS + 8]);
                frame.v[at..at + 8].copy_from_slice(&w[V_OFF + j * BPS..V_OFF + j * BPS + 8]);
            }
        }
        if br.truncated() || parts[part].truncated() {
            return Err(Error::Broken);
        }

        // この行にループフィルタをかける（左と上は済んでいる）
        if filter_type > 0 {
            for mb_x in 0..mb_w {
                let f = filters[mb_x];
                if f.limit == 0 {
                    continue;
                }
                let limit = f.limit as i32;
                let y_at = mb_y * 16 * stride + mb_x * 16;
                let uv_at = mb_y * 8 * uv_stride + mb_x * 8;
                if filter_type == 1 {
                    if mb_x > 0 {
                        simple_edge(&mut frame.y, y_at, 1, stride, limit + 4);
                    }
                    if f.inner {
                        for k in 1..4 {
                            simple_edge(&mut frame.y, y_at + k * 4, 1, stride, limit);
                        }
                    }
                    if mb_y > 0 {
                        simple_edge(&mut frame.y, y_at, stride, 1, limit + 4);
                    }
                    if f.inner {
                        for k in 1..4 {
                            simple_edge(&mut frame.y, y_at + k * 4 * stride, stride, 1, limit);
                        }
                    }
                    continue;
                }
                if mb_x > 0 {
                    normal_edge_rows(&mut frame.y, y_at, stride, 16, limit + 4, f, true);
                    normal_edge_rows(&mut frame.u, uv_at, uv_stride, 8, limit + 4, f, true);
                    normal_edge_rows(&mut frame.v, uv_at, uv_stride, 8, limit + 4, f, true);
                }
                if f.inner {
                    for k in 1..4 {
                        normal_edge_rows(&mut frame.y, y_at + k * 4, stride, 16, limit, f, false);
                    }
                    normal_edge_rows(&mut frame.u, uv_at + 4, uv_stride, 8, limit, f, false);
                    normal_edge_rows(&mut frame.v, uv_at + 4, uv_stride, 8, limit, f, false);
                }
                if mb_y > 0 {
                    normal_edge(&mut frame.y, y_at, stride, 16, limit + 4, f, true);
                    normal_edge(&mut frame.u, uv_at, uv_stride, 8, limit + 4, f, true);
                    normal_edge(&mut frame.v, uv_at, uv_stride, 8, limit + 4, f, true);
                }
                if f.inner {
                    for k in 1..4 {
                        normal_edge(&mut frame.y, y_at + k * 4 * stride, stride, 16, limit, f, false);
                    }
                    normal_edge(&mut frame.u, uv_at + 4 * uv_stride, uv_stride, 8, limit, f, false);
                    normal_edge(&mut frame.v, uv_at + 4 * uv_stride, uv_stride, 8, limit, f, false);
                }
            }
        }
    }
    Ok(frame)
}

#[inline(always)]
fn clip8(v: i32) -> u32 {
    if v & !0x3FFF == 0 {
        (v >> 6) as u32
    } else if v < 0 {
        0
    } else {
        255
    }
}

#[inline(always)]
fn rgb(y: u8, u: u32, v: u32) -> u32 {
    let (y, u, v) = ((y as i32 * 19077) >> 8, u as i32, v as i32);
    let r = clip8(y + ((v * 26149) >> 8) - 14234);
    let g = clip8(y - ((u * 6419) >> 8) - ((v * 13320) >> 8) + 8708);
    let b = clip8(y + ((u * 33050) >> 8) - 17685);
    0xFF00_0000 | r << 16 | g << 8 | b
}

impl Frame {
    /// `y` 行目を 0xFFRRGGBB にする。色差は、近い行 9 : 遠い行 3 などの重みで引き伸ばす（libwebp と同じ）
    pub fn row(&self, y: usize, out: &mut [u32]) {
        let width = self.width as usize;
        let chroma_rows = (self.height as usize).div_ceil(2);
        let near = y / 2;
        let far = if y & 1 == 1 { (near + 1).min(chroma_rows - 1) } else { near.saturating_sub(1) };
        let luma = &self.y[y * self.stride..y * self.stride + width];
        let line = |plane: usize, row: usize| {
            let p = if plane == 0 { &self.u } else { &self.v };
            &p[row * self.uv_stride..(row + 1) * self.uv_stride]
        };
        let (nu, nv, fu, fv) = (line(0, near), line(1, near), line(0, far), line(1, far));
        // U と V を 1 つの数に詰めて、まとめて計算する
        let load = |u: &[u8], v: &[u8], i: usize| u[i] as u32 | (v[i] as u32) << 16;
        let (mut n_prev, mut f_prev) = (load(nu, nv, 0), load(fu, fv, 0));
        let edge = |n: u32, f: u32| (3 * n + f + 0x0002_0002) >> 2;
        let uv0 = edge(n_prev, f_prev);
        out[0] = rgb(luma[0], uv0 & 0xFF, uv0 >> 16);
        for x in 1..=(width - 1) >> 1 {
            let (n, f) = (load(nu, nv, x), load(fu, fv, x));
            let sum = n_prev + n + f_prev + f + 0x0008_0008;
            let diag_a = (sum + 2 * (n + f_prev)) >> 3;
            let diag_b = (sum + 2 * (n_prev + f)) >> 3;
            let uv0 = (diag_a + n_prev) >> 1;
            let uv1 = (diag_b + n) >> 1;
            out[2 * x - 1] = rgb(luma[2 * x - 1], uv0 & 0xFF, uv0 >> 16 & 0xFF);
            out[2 * x] = rgb(luma[2 * x], uv1 & 0xFF, uv1 >> 16 & 0xFF);
            (n_prev, f_prev) = (n, f);
        }
        if width & 1 == 0 {
            let uv0 = edge(n_prev, f_prev);
            out[width - 1] = rgb(luma[width - 1], uv0 & 0xFF, uv0 >> 16);
        }
    }
}
