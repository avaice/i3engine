//! 動き補償（輝度 1/4 画素・色差 1/8 画素）と重み付き予測

#[inline(always)]
fn clip8(v: i32) -> u8 {
    v.clamp(0, 255) as u8
}

/// 参照ピクチャの 1 プレーン
#[derive(Clone, Copy)]
pub struct Plane<'a> {
    pub data: &'a [u8],
    pub stride: usize,
    pub w: i32,
    pub h: i32,
}

const OUT_STRIDE: usize = 16;

/// 領域 [x0, x0+bw) x [y0, y0+bh) を座標を丸めながら `buf`（ストライド bs）に写す
fn emulate_edge(buf: &mut [u8], bs: usize, p: Plane, x0: i32, y0: i32, bw: usize, bh: usize) {
    for j in 0..bh {
        let yy = (y0 + j as i32).clamp(0, p.h - 1) as usize;
        let row = &p.data[yy * p.stride..yy * p.stride + p.w as usize];
        for i in 0..bw {
            let xx = (x0 + i as i32).clamp(0, p.w - 1) as usize;
            buf[j * bs + i] = row[xx];
        }
    }
}

#[inline(always)]
fn tap16(a: u8, b: u8, c: u8, d: u8, e: u8, f: u8) -> i16 {
    (a as i16 + f as i16) - 5 * (b as i16 + e as i16) + 20 * (c as i16 + d as i16)
}

#[inline(always)]
fn clip16(v: i16) -> u8 {
    v.clamp(0, 255) as u8
}

fn hpel_h(src: &[u8], base: usize, ss: usize, w: usize, h: usize, dst: &mut [u8]) {
    for y in 0..h {
        let o = base + y * ss - 2;
        let s = &src[o..o + w + 5];
        let (s0, s1, s2, s3, s4, s5) = (&s[..w], &s[1..w + 1], &s[2..w + 2], &s[3..w + 3], &s[4..w + 4], &s[5..w + 5]);
        let d = &mut dst[y * OUT_STRIDE..y * OUT_STRIDE + w];
        for x in 0..w {
            d[x] = clip16((tap16(s0[x], s1[x], s2[x], s3[x], s4[x], s5[x]) + 16) >> 5);
        }
    }
}

fn hpel_v(src: &[u8], base: usize, ss: usize, w: usize, h: usize, dst: &mut [u8]) {
    for y in 0..h {
        let o = base + y * ss;
        let r = |k: usize| &src[o + k * ss - 2 * ss..o + k * ss - 2 * ss + w];
        let (r0, r1, r2, r3, r4, r5) = (r(0), r(1), r(2), r(3), r(4), r(5));
        let d = &mut dst[y * OUT_STRIDE..y * OUT_STRIDE + w];
        for x in 0..w {
            d[x] = clip16((tap16(r0[x], r1[x], r2[x], r3[x], r4[x], r5[x]) + 16) >> 5);
        }
    }
}

fn hpel_hv(src: &[u8], base: usize, ss: usize, w: usize, h: usize, dst: &mut [u8]) {
    // 横方向の 6 タップ（丸める前）を 16 ビットで持つ
    let mut tmp = [0i16; 21 * 16];
    for y in 0..h + 5 {
        let o = base + y * ss - 2 * ss - 2;
        let s = &src[o..o + w + 5];
        let (s0, s1, s2, s3, s4, s5) = (&s[..w], &s[1..w + 1], &s[2..w + 2], &s[3..w + 3], &s[4..w + 4], &s[5..w + 5]);
        let t = &mut tmp[y * 16..y * 16 + w];
        for x in 0..w {
            t[x] = tap16(s0[x], s1[x], s2[x], s3[x], s4[x], s5[x]);
        }
    }
    for y in 0..h {
        let t = |k: usize| &tmp[(y + k) * 16..(y + k) * 16 + w];
        let (t0, t1, t2, t3, t4, t5) = (t(0), t(1), t(2), t(3), t(4), t(5));
        let d = &mut dst[y * OUT_STRIDE..y * OUT_STRIDE + w];
        for x in 0..w {
            let v = t0[x] as i32 + t5[x] as i32 - 5 * (t1[x] as i32 + t4[x] as i32) + 20 * (t2[x] as i32 + t3[x] as i32);
            d[x] = clip8((v + 512) >> 10);
        }
    }
}

fn avg_into(dst: &mut [u8], other: &[u8], w: usize, h: usize) {
    for y in 0..h {
        let d = &mut dst[y * OUT_STRIDE..y * OUT_STRIDE + w];
        let o = &other[y * OUT_STRIDE..y * OUT_STRIDE + w];
        for x in 0..w {
            d[x] = ((d[x] as u16 + o[x] as u16 + 1) >> 1) as u8;
        }
    }
}

fn avg_src(dst: &mut [u8], src: &[u8], base: usize, ss: usize, w: usize, h: usize) {
    for y in 0..h {
        let d = &mut dst[y * OUT_STRIDE..y * OUT_STRIDE + w];
        let o = &src[base + y * ss..base + y * ss + w];
        for x in 0..w {
            d[x] = ((d[x] as u16 + o[x] as u16 + 1) >> 1) as u8;
        }
    }
}

/// 輝度の動き補償。(x, y) は整数画素の位置、(fx, fy) は 1/4 画素の端数。`out` はストライド 16
pub fn mc_luma(out: &mut [u8], p: Plane, x: i32, y: i32, fx: u8, fy: u8, w: usize, h: usize) {
    let mut buf = [0u8; 24 * 24];
    let (src, base, ss): (&[u8], usize, usize);
    let inside = x >= 2 && y >= 2 && x + w as i32 + 3 <= p.w && y + h as i32 + 3 <= p.h;
    if inside {
        src = p.data;
        ss = p.stride;
        base = y as usize * ss + x as usize;
    } else {
        emulate_edge(&mut buf, 24, p, x - 2, y - 2, w + 5, h + 5);
        src = &buf;
        ss = 24;
        base = 2 * 24 + 2;
    }
    let mut tmp = [0u8; 256];
    match (fx, fy) {
        (0, 0) => {
            for j in 0..h {
                out[j * OUT_STRIDE..j * OUT_STRIDE + w].copy_from_slice(&src[base + j * ss..base + j * ss + w]);
            }
        }
        (_, 0) => {
            hpel_h(src, base, ss, w, h, out);
            if fx == 1 {
                avg_src(out, src, base, ss, w, h);
            } else if fx == 3 {
                avg_src(out, src, base + 1, ss, w, h);
            }
        }
        (0, _) => {
            hpel_v(src, base, ss, w, h, out);
            if fy == 1 {
                avg_src(out, src, base, ss, w, h);
            } else if fy == 3 {
                avg_src(out, src, base + ss, ss, w, h);
            }
        }
        (2, 2) => hpel_hv(src, base, ss, w, h, out),
        (2, _) => {
            hpel_hv(src, base, ss, w, h, out);
            hpel_h(src, if fy == 1 { base } else { base + ss }, ss, w, h, &mut tmp);
            avg_into(out, &tmp, w, h);
        }
        (_, 2) => {
            hpel_hv(src, base, ss, w, h, out);
            hpel_v(src, if fx == 1 { base } else { base + 1 }, ss, w, h, &mut tmp);
            avg_into(out, &tmp, w, h);
        }
        _ => {
            hpel_h(src, if fy == 1 { base } else { base + ss }, ss, w, h, out);
            hpel_v(src, if fx == 1 { base } else { base + 1 }, ss, w, h, &mut tmp);
            avg_into(out, &tmp, w, h);
        }
    }
}

/// 色差の動き補償。(x, y) は整数画素の位置、(fx, fy) は 1/8 画素の端数
pub fn mc_chroma(out: &mut [u8], p: Plane, x: i32, y: i32, fx: i32, fy: i32, w: usize, h: usize) {
    let mut buf = [0u8; 9 * 9];
    let (src, base, ss): (&[u8], usize, usize);
    if x >= 0 && y >= 0 && x + w as i32 + 1 <= p.w && y + h as i32 + 1 <= p.h {
        src = p.data;
        ss = p.stride;
        base = y as usize * ss + x as usize;
    } else {
        emulate_edge(&mut buf, 9, p, x, y, w + 1, h + 1);
        src = &buf;
        ss = 9;
        base = 0;
    }
    let (w00, w01, w10, w11) = (((8 - fx) * (8 - fy)) as u16, (fx * (8 - fy)) as u16, ((8 - fx) * fy) as u16, (fx * fy) as u16);
    for j in 0..h {
        let r0 = &src[base + j * ss..base + j * ss + w + 1];
        let d = &mut out[j * OUT_STRIDE..j * OUT_STRIDE + w];
        if fy == 0 {
            let (a, b) = (&r0[..w], &r0[1..w + 1]);
            for i in 0..w {
                d[i] = ((w00 * a[i] as u16 + w01 * b[i] as u16 + 32) >> 6) as u8;
            }
            continue;
        }
        let r1 = &src[base + (j + 1) * ss..base + (j + 1) * ss + w + 1];
        let (a, b, c, e) = (&r0[..w], &r0[1..w + 1], &r1[..w], &r1[1..w + 1]);
        for i in 0..w {
            d[i] = ((w00 * a[i] as u16 + w01 * b[i] as u16 + w10 * c[i] as u16 + w11 * e[i] as u16 + 32) >> 6) as u8;
        }
    }
}

pub fn put_copy(dst: &mut [u8], off: usize, ds: usize, p: &[u8], w: usize, h: usize) {
    for y in 0..h {
        dst[off + y * ds..off + y * ds + w].copy_from_slice(&p[y * OUT_STRIDE..y * OUT_STRIDE + w]);
    }
}

pub fn put_avg(dst: &mut [u8], off: usize, ds: usize, p0: &[u8], p1: &[u8], w: usize, h: usize) {
    for y in 0..h {
        let d = &mut dst[off + y * ds..off + y * ds + w];
        let a = &p0[y * OUT_STRIDE..y * OUT_STRIDE + w];
        let b = &p1[y * OUT_STRIDE..y * OUT_STRIDE + w];
        for x in 0..w {
            d[x] = ((a[x] as u16 + b[x] as u16 + 1) >> 1) as u8;
        }
    }
}

/// 単方向の明示的な重み付き予測
pub fn put_weight(dst: &mut [u8], off: usize, ds: usize, p: &[u8], w: usize, h: usize, logwd: u32, wt: i32, o: i32) {
    for y in 0..h {
        for x in 0..w {
            let v = p[y * OUT_STRIDE + x] as i32 * wt;
            let v = if logwd >= 1 { ((v + (1 << (logwd - 1))) >> logwd) + o } else { v + o };
            dst[off + y * ds + x] = clip8(v);
        }
    }
}

/// 双方向の重み付き予測
#[allow(clippy::too_many_arguments)]
pub fn put_weight_bi(
    dst: &mut [u8],
    off: usize,
    ds: usize,
    p0: &[u8],
    p1: &[u8],
    w: usize,
    h: usize,
    logwd: u32,
    w0: i32,
    w1: i32,
    o: i32,
) {
    for y in 0..h {
        for x in 0..w {
            let i = y * OUT_STRIDE + x;
            let v = (p0[i] as i32 * w0 + p1[i] as i32 * w1 + (1 << logwd)) >> (logwd + 1);
            dst[off + y * ds + x] = clip8(v + o);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use alloc::vec::Vec;

    fn test_plane() -> Vec<u8> {
        (0..64 * 64).map(|i| ((i * 7 + (i / 64) * 13) % 251) as u8).collect()
    }

    #[test]
    fn fullpel_copy() {
        let d = test_plane();
        let p = Plane { data: &d, stride: 64, w: 64, h: 64 };
        let mut out = [0u8; 256];
        mc_luma(&mut out, p, 10, 10, 0, 0, 8, 8);
        for y in 0..8 {
            for x in 0..8 {
                assert_eq!(out[y * 16 + x], d[(10 + y) * 64 + 10 + x]);
            }
        }
    }

    #[test]
    fn edge_emulation_matches_inside() {
        // 範囲外の参照は、境界をのばした画像を読むのと同じ
        let d = test_plane();
        let p = Plane { data: &d, stride: 64, w: 64, h: 64 };
        // 大きな画像に境界を足して比べる
        let pad = 40usize;
        let mut big = alloc::vec![0u8; (64 + 2 * pad) * (64 + 2 * pad)];
        for y in 0..64 + 2 * pad {
            for x in 0..64 + 2 * pad {
                let sy = (y as i32 - pad as i32).clamp(0, 63) as usize;
                let sx = (x as i32 - pad as i32).clamp(0, 63) as usize;
                big[y * (64 + 2 * pad) + x] = d[sy * 64 + sx];
            }
        }
        let bp = Plane { data: &big, stride: 64 + 2 * pad, w: 64 + 2 * pad as i32, h: 64 + 2 * pad as i32 };
        for &(x, y) in &[(-10, -7), (60, 62), (-3, 30), (58, -4), (20, 20)] {
            for fx in 0..4 {
                for fy in 0..4 {
                    for &(w, h) in &[(16usize, 16usize), (8, 8), (4, 4), (8, 16), (16, 8)] {
                        let mut a = [0u8; 256];
                        let mut b = [0u8; 256];
                        mc_luma(&mut a, p, x, y, fx, fy, w, h);
                        mc_luma(&mut b, bp, x + pad as i32, y + pad as i32, fx, fy, w, h);
                        assert_eq!(a, b, "{x} {y} {fx} {fy} {w}x{h}");
                    }
                }
            }
        }
    }

    #[test]
    fn halfpel_flat() {
        let d = alloc::vec![90u8; 64 * 64];
        let p = Plane { data: &d, stride: 64, w: 64, h: 64 };
        for fx in 0..4 {
            for fy in 0..4 {
                let mut out = [0u8; 256];
                mc_luma(&mut out, p, 20, 20, fx, fy, 16, 16);
                assert!(out.iter().take(16).all(|&v| v == 90));
            }
        }
        let mut out = [0u8; 256];
        mc_chroma(&mut out, p, 5, 5, 3, 5, 8, 8);
        assert!(out[..8].iter().all(|&v| v == 90));
    }

    #[test]
    fn weights() {
        let p0 = [100u8; 256];
        let p1 = [50u8; 256];
        let mut d = alloc::vec![0u8; 16 * 16];
        put_avg(&mut d, 0, 16, &p0, &p1, 4, 4);
        assert_eq!(d[0], 75);
        // 重み 2^logWD ならば平均と同じ
        put_weight_bi(&mut d, 0, 16, &p0, &p1, 4, 4, 5, 32, 32, 0);
        assert_eq!(d[0], 75);
        put_weight(&mut d, 0, 16, &p0, 4, 4, 5, 32, 0);
        assert_eq!(d[0], 100);
    }
}
