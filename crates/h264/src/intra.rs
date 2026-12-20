//! イントラ予測。隣接画素はフレームバッファから直接読む（デブロック前の値）

#[inline(always)]
fn clip(v: i32) -> u8 {
    v.clamp(0, 255) as u8
}

/// 4x4 / 8x8 の方向予測。`top[0]` = 左上、`top[1 + x]` = 上（x は 0..2N）、`left[0]` = 左上、`left[1 + y]` = 左
fn pred_dir<const N: usize>(mode: u8, top: &[i32], left: &[i32], dc: Option<i32>, out: &mut [u8], os: usize) {
    let t = |x: i32| top[(x + 1) as usize];
    let l = |y: i32| left[(y + 1) as usize];
    let n = N as i32;
    for y in 0..n {
        for x in 0..n {
            let v: i32 = match mode {
                0 => t(x),
                1 => l(y),
                2 => dc.unwrap_or(128),
                3 => {
                    if x == n - 1 && y == n - 1 {
                        (t(2 * n - 2) + 3 * t(2 * n - 1) + 2) >> 2
                    } else {
                        (t(x + y) + 2 * t(x + y + 1) + t(x + y + 2) + 2) >> 2
                    }
                }
                4 => {
                    if x > y {
                        (t(x - y - 2) + 2 * t(x - y - 1) + t(x - y) + 2) >> 2
                    } else if x < y {
                        (l(y - x - 2) + 2 * l(y - x - 1) + l(y - x) + 2) >> 2
                    } else {
                        (t(0) + 2 * t(-1) + l(0) + 2) >> 2
                    }
                }
                5 => {
                    let z = 2 * x - y;
                    if z >= 0 && z & 1 == 0 {
                        (t(x - (y >> 1) - 1) + t(x - (y >> 1)) + 1) >> 1
                    } else if z >= 0 {
                        (t(x - (y >> 1) - 2) + 2 * t(x - (y >> 1) - 1) + t(x - (y >> 1)) + 2) >> 2
                    } else if z == -1 {
                        (l(0) + 2 * l(-1) + t(0) + 2) >> 2
                    } else {
                        (l(y - 2 * x - 1) + 2 * l(y - 2 * x - 2) + l(y - 2 * x - 3) + 2) >> 2
                    }
                }
                6 => {
                    let z = 2 * y - x;
                    if z >= 0 && z & 1 == 0 {
                        (l(y - (x >> 1) - 1) + l(y - (x >> 1)) + 1) >> 1
                    } else if z >= 0 {
                        (l(y - (x >> 1) - 2) + 2 * l(y - (x >> 1) - 1) + l(y - (x >> 1)) + 2) >> 2
                    } else if z == -1 {
                        (l(0) + 2 * l(-1) + t(0) + 2) >> 2
                    } else {
                        (t(x - 2 * y - 1) + 2 * t(x - 2 * y - 2) + t(x - 2 * y - 3) + 2) >> 2
                    }
                }
                7 => {
                    if y & 1 == 0 {
                        (t(x + (y >> 1)) + t(x + (y >> 1) + 1) + 1) >> 1
                    } else {
                        (t(x + (y >> 1)) + 2 * t(x + (y >> 1) + 1) + t(x + (y >> 1) + 2) + 2) >> 2
                    }
                }
                _ => {
                    let z = x + 2 * y;
                    if z > 2 * n - 3 {
                        l(n - 1)
                    } else if z == 2 * n - 3 {
                        (l(n - 2) + 3 * l(n - 1) + 2) >> 2
                    } else if z & 1 == 0 {
                        (l(y + (x >> 1)) + l(y + (x >> 1) + 1) + 1) >> 1
                    } else {
                        (l(y + (x >> 1)) + 2 * l(y + (x >> 1) + 1) + l(y + (x >> 1) + 2) + 2) >> 2
                    }
                }
            };
            out[y as usize * os + x as usize] = v as u8;
        }
    }
}

/// 利用できる近傍の種類
#[derive(Clone, Copy)]
pub struct Avail {
    pub left: bool,
    pub top: bool,
    pub tl: bool,
    pub tr: bool,
}

/// 4x4 ブロックのイントラ予測（`off` はブロック左上の位置）
pub fn pred4x4(p: &mut [u8], off: usize, stride: usize, mode: u8, a: Avail) {
    let mut top = [128i32; 9];
    let mut left = [128i32; 5];
    if a.top {
        for x in 0..4 {
            top[1 + x] = p[off - stride + x] as i32;
        }
        if a.tr {
            for x in 4..8 {
                top[1 + x] = p[off - stride + x] as i32;
            }
        } else {
            for x in 4..8 {
                top[1 + x] = top[4];
            }
        }
    }
    if a.left {
        for y in 0..4 {
            left[1 + y] = p[off + y * stride - 1] as i32;
        }
    }
    if a.tl {
        top[0] = p[off - stride - 1] as i32;
        left[0] = top[0];
    }
    // 使えない近傍を参照するモードは DC にしておく（壊れたストリーム対策）
    let ok = match mode {
        0 | 3 | 7 => a.top,
        1 | 8 => a.left,
        4..=6 => a.top && a.left && a.tl,
        _ => true,
    };
    let (mode, dc) = if !ok || mode == 2 {
        let dc = match (a.top, a.left) {
            (true, true) => (top[1..5].iter().sum::<i32>() + left[1..5].iter().sum::<i32>() + 4) >> 3,
            (false, true) => (left[1..5].iter().sum::<i32>() + 2) >> 2,
            (true, false) => (top[1..5].iter().sum::<i32>() + 2) >> 2,
            _ => 128,
        };
        (2, Some(dc))
    } else {
        (mode, None)
    };
    pred_dir::<4>(mode, &top, &left, dc, &mut p[off..], stride);
}

/// 8x8 ブロックのイントラ予測（参照画素のフィルタ付き）
pub fn pred8x8(p: &mut [u8], off: usize, stride: usize, mode: u8, a: Avail) {
    let mut t = [0i32; 17]; // t[0] = 左上
    let mut l = [0i32; 9];
    let mut ft = [128i32; 17];
    let mut fl = [128i32; 9];
    if a.top {
        for x in 0..8 {
            t[1 + x] = p[off - stride + x] as i32;
        }
        for x in 8..16 {
            t[1 + x] = if a.tr { p[off - stride + x] as i32 } else { t[8] };
        }
    }
    if a.left {
        for y in 0..8 {
            l[1 + y] = p[off + y * stride - 1] as i32;
        }
    }
    if a.tl {
        t[0] = p[off - stride - 1] as i32;
        l[0] = t[0];
    }
    if a.top {
        ft[1] = if a.tl { (t[0] + 2 * t[1] + t[2] + 2) >> 2 } else { (3 * t[1] + t[2] + 2) >> 2 };
        for x in 1..15 {
            ft[1 + x] = (t[x] + 2 * t[1 + x] + t[2 + x] + 2) >> 2;
        }
        ft[16] = (t[15] + 3 * t[16] + 2) >> 2;
    }
    if a.tl {
        ft[0] = match (a.top, a.left) {
            (true, true) => (t[1] + 2 * t[0] + l[1] + 2) >> 2,
            (true, false) => (3 * t[0] + t[1] + 2) >> 2,
            (false, true) => (3 * t[0] + l[1] + 2) >> 2,
            _ => t[0],
        };
        fl[0] = ft[0];
    }
    if a.left {
        fl[1] = if a.tl { (l[0] + 2 * l[1] + l[2] + 2) >> 2 } else { (3 * l[1] + l[2] + 2) >> 2 };
        for y in 1..7 {
            fl[1 + y] = (l[y] + 2 * l[1 + y] + l[2 + y] + 2) >> 2;
        }
        fl[8] = (l[7] + 3 * l[8] + 2) >> 2;
    }
    let ok = match mode {
        0 | 3 | 7 => a.top,
        1 | 8 => a.left,
        4..=6 => a.top && a.left && a.tl,
        _ => true,
    };
    let (mode, dc) = if !ok || mode == 2 {
        let dc = match (a.top, a.left) {
            (true, true) => (ft[1..9].iter().sum::<i32>() + fl[1..9].iter().sum::<i32>() + 8) >> 4,
            (false, true) => (fl[1..9].iter().sum::<i32>() + 4) >> 3,
            (true, false) => (ft[1..9].iter().sum::<i32>() + 4) >> 3,
            _ => 128,
        };
        (2, Some(dc))
    } else {
        (mode, None)
    };
    pred_dir::<8>(mode, &ft, &fl, dc, &mut p[off..], stride);
}

/// 16x16（輝度）のイントラ予測。モード 0 縦、1 横、2 DC、3 平面
pub fn pred16x16(p: &mut [u8], off: usize, stride: usize, mode: u8, a: Avail) {
    pred_block::<16>(p, off, stride, mode, a, false);
}

/// 色差 8x8 のイントラ予測。モード 0 DC、1 横、2 縦、3 平面
pub fn pred_chroma(p: &mut [u8], off: usize, stride: usize, mode: u8, a: Avail) {
    let m = match mode {
        0 => 2,
        1 => 1,
        2 => 0,
        _ => 3,
    };
    pred_block::<8>(p, off, stride, m, a, true);
}

fn pred_block<const N: usize>(p: &mut [u8], off: usize, stride: usize, mode: u8, a: Avail, chroma: bool) {
    let n = N;
    let mode = match mode {
        0 if !a.top => 2,
        1 if !a.left => 2,
        3 if !(a.top && a.left && a.tl) => 2,
        m => m,
    };
    match mode {
        0 => {
            for y in 0..n {
                p.copy_within(off - stride..off - stride + n, off + y * stride);
            }
        }
        1 => {
            for y in 0..n {
                let v = p[off + y * stride - 1];
                p[off + y * stride..off + y * stride + n].fill(v);
            }
        }
        3 => {
            let half = n as i32 / 2;
            let px = |x: i32, y: i32| p[(off as isize + y as isize * stride as isize + x as isize) as usize] as i32;
            let (mut h, mut v) = (0i32, 0i32);
            for i in 0..half {
                h += (i + 1) * (px(half + i, -1) - px(half - 2 - i, -1));
                v += (i + 1) * (px(-1, half + i) - px(-1, half - 2 - i));
            }
            let aa = 16 * (px(-1, n as i32 - 1) + px(n as i32 - 1, -1));
            let (b, c) = if chroma { ((34 * h + 32) >> 6, (34 * v + 32) >> 6) } else { ((5 * h + 32) >> 6, (5 * v + 32) >> 6) };
            for y in 0..n as i32 {
                for x in 0..n as i32 {
                    p[off + y as usize * stride + x as usize] = clip((aa + b * (x - (half - 1)) + c * (y - (half - 1)) + 16) >> 5);
                }
            }
        }
        _ => {
            if chroma {
                // 4x4 ごとに DC を決める
                let mut st = [0i32; 2];
                let mut sl = [0i32; 2];
                for k in 0..2 {
                    if a.top {
                        st[k] = (0..4).map(|i| p[off - stride + k * 4 + i] as i32).sum();
                    }
                    if a.left {
                        sl[k] = (0..4).map(|i| p[off + (k * 4 + i) * stride - 1] as i32).sum();
                    }
                }
                for by in 0..2 {
                    for bx in 0..2 {
                        let (x0, y0) = (bx * 4, by * 4);
                        let (t, l) = (st[bx], sl[by]);
                        let dc = if bx == by {
                            match (a.top, a.left) {
                                (true, true) => (t + l + 4) >> 3,
                                (false, true) => (l + 2) >> 2,
                                (true, false) => (t + 2) >> 2,
                                _ => 128,
                            }
                        } else if bx == 1 {
                            if a.top { (t + 2) >> 2 } else if a.left { (l + 2) >> 2 } else { 128 }
                        } else if a.left {
                            (l + 2) >> 2
                        } else if a.top {
                            (t + 2) >> 2
                        } else {
                            128
                        };
                        for y in 0..4 {
                            let o = off + (y0 + y) * stride + x0;
                            p[o..o + 4].fill(dc as u8);
                        }
                    }
                }
            } else {
                let st: i32 = if a.top { (0..n).map(|i| p[off - stride + i] as i32).sum() } else { 0 };
                let sl: i32 = if a.left { (0..n).map(|i| p[off + i * stride - 1] as i32).sum() } else { 0 };
                let dc = match (a.top, a.left) {
                    (true, true) => (st + sl + 16) >> 5,
                    (true, false) => (st + 8) >> 4,
                    (false, true) => (sl + 8) >> 4,
                    _ => 128,
                };
                for y in 0..n {
                    p[off + y * stride..off + y * stride + n].fill(dc as u8);
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn plane() -> alloc::vec::Vec<u8> {
        // 16x16 の平面。上の行・左の列だけ意味のある値
        let mut p = alloc::vec![0u8; 16 * 16];
        for i in 0..16 {
            p[i] = (10 + i * 3) as u8; // 上
            p[i * 16] = (200 - i * 5) as u8; // 左
        }
        p
    }

    #[test]
    fn vertical_horizontal_dc() {
        let mut p = plane();
        let a = Avail { left: true, top: true, tl: true, tr: true };
        pred4x4(&mut p, 16 + 1, 16, 0, a);
        for y in 0..4 {
            for x in 0..4 {
                assert_eq!(p[(1 + y) * 16 + 1 + x], (10 + (1 + x) * 3) as u8);
            }
        }
        pred4x4(&mut p, 16 + 1, 16, 1, a);
        for y in 0..4 {
            assert_eq!(p[(1 + y) * 16 + 2], (200 - (1 + y) * 5) as u8);
        }
        let mut p = plane();
        pred4x4(&mut p, 16 + 1, 16, 2, a);
        let t: i32 = (1..5).map(|x| 10 + x * 3).sum();
        let l: i32 = (1..5).map(|y| 200 - y * 5).sum();
        assert_eq!(p[16 + 1] as i32, (t + l + 4) >> 3);
    }

    #[test]
    fn dc_no_neighbors_is_128() {
        let mut p = alloc::vec![0u8; 16 * 16];
        pred16x16(&mut p, 0, 16, 2, Avail { left: false, top: false, tl: false, tr: false });
        assert!(p[..16].iter().all(|&v| v == 128));
    }

    #[test]
    fn plane_flat() {
        // 平らな近傍からは平らな予測
        let mut p = alloc::vec![77u8; 32 * 32];
        let a = Avail { left: true, top: true, tl: true, tr: false };
        pred16x16(&mut p, 32 + 1, 32, 3, a);
        assert!(p[32 + 1..32 + 17].iter().all(|&v| v == 77));
        pred_chroma(&mut p, 32 + 1, 32, 3, a);
        assert!(p[32 + 1..32 + 9].iter().all(|&v| v == 77));
    }

    #[test]
    fn dir8_runs() {
        let mut p = plane();
        let a = Avail { left: true, top: true, tl: true, tr: true };
        for m in 0..9 {
            pred8x8(&mut p, 16 + 1, 16, m, a);
        }
    }
}
