//! 逆変換と残差の加算

#[inline(always)]
fn clip(v: i32) -> u8 {
    v.clamp(0, 255) as u8
}

/// 4x4 の逆変換を行い、`dst` に足す。`c` は行優先で、終わると 0 に戻す
pub fn idct4_add(dst: &mut [u8], off: usize, stride: usize, c: &mut [i32]) {
    let mut t = [0i32; 16];
    for i in 0..4 {
        let d = &c[i * 4..i * 4 + 4];
        let e0 = d[0].wrapping_add(d[2]);
        let e1 = d[0].wrapping_sub(d[2]);
        let e2 = (d[1] >> 1).wrapping_sub(d[3]);
        let e3 = d[1].wrapping_add(d[3] >> 1);
        t[i * 4] = e0.wrapping_add(e3);
        t[i * 4 + 1] = e1.wrapping_add(e2);
        t[i * 4 + 2] = e1.wrapping_sub(e2);
        t[i * 4 + 3] = e0.wrapping_sub(e3);
    }
    for j in 0..4 {
        let g0 = t[j].wrapping_add(t[8 + j]);
        let g1 = t[j].wrapping_sub(t[8 + j]);
        let g2 = (t[4 + j] >> 1).wrapping_sub(t[12 + j]);
        let g3 = t[4 + j].wrapping_add(t[12 + j] >> 1);
        let r = [g0.wrapping_add(g3), g1.wrapping_add(g2), g1.wrapping_sub(g2), g0.wrapping_sub(g3)];
        for i in 0..4 {
            let p = &mut dst[off + i * stride + j];
            *p = clip(*p as i32 + (r[i].wrapping_add(32) >> 6));
        }
    }
    c[..16].fill(0);
}

/// DC だけの 4x4（`dc` は逆変換前の値）
pub fn idct4_dc_add(dst: &mut [u8], off: usize, stride: usize, dc: i32) {
    let v = dc.wrapping_add(32) >> 6;
    for i in 0..4 {
        for p in &mut dst[off + i * stride..off + i * stride + 4] {
            *p = clip(*p as i32 + v);
        }
    }
}

#[inline(always)]
fn idct8_1d(d: [i32; 8]) -> [i32; 8] {
    let a0 = d[0].wrapping_add(d[4]);
    let a4 = d[0].wrapping_sub(d[4]);
    let a2 = (d[2] >> 1).wrapping_sub(d[6]);
    let a6 = d[2].wrapping_add(d[6] >> 1);
    let b0 = a0.wrapping_add(a6);
    let b2 = a4.wrapping_add(a2);
    let b4 = a4.wrapping_sub(a2);
    let b6 = a0.wrapping_sub(a6);
    let a1 = d[5].wrapping_sub(d[3]).wrapping_sub(d[7]).wrapping_sub(d[7] >> 1);
    let a3 = d[1].wrapping_add(d[7]).wrapping_sub(d[3]).wrapping_sub(d[3] >> 1);
    let a5 = d[7].wrapping_sub(d[1]).wrapping_add(d[5]).wrapping_add(d[5] >> 1);
    let a7 = d[3].wrapping_add(d[5]).wrapping_add(d[1]).wrapping_add(d[1] >> 1);
    let b1 = a1.wrapping_add(a7 >> 2);
    let b7 = a7.wrapping_sub(a1 >> 2);
    let b3 = a3.wrapping_add(a5 >> 2);
    let b5 = (a3 >> 2).wrapping_sub(a5);
    [
        b0.wrapping_add(b7),
        b2.wrapping_add(b5),
        b4.wrapping_add(b3),
        b6.wrapping_add(b1),
        b6.wrapping_sub(b1),
        b4.wrapping_sub(b3),
        b2.wrapping_sub(b5),
        b0.wrapping_sub(b7),
    ]
}

/// 8x8 の逆変換を行い、`dst` に足す。`c` は行優先の 64 個で、終わると 0 に戻す
pub fn idct8_add(dst: &mut [u8], off: usize, stride: usize, c: &mut [i32]) {
    let mut t = [0i32; 64];
    for i in 0..8 {
        let r = idct8_1d([c[i * 8], c[i * 8 + 1], c[i * 8 + 2], c[i * 8 + 3], c[i * 8 + 4], c[i * 8 + 5], c[i * 8 + 6], c[i * 8 + 7]]);
        t[i * 8..i * 8 + 8].copy_from_slice(&r);
    }
    for j in 0..8 {
        let r = idct8_1d([t[j], t[8 + j], t[16 + j], t[24 + j], t[32 + j], t[40 + j], t[48 + j], t[56 + j]]);
        for i in 0..8 {
            let p = &mut dst[off + i * stride + j];
            *p = clip(*p as i32 + (r[i].wrapping_add(32) >> 6));
        }
    }
    c[..64].fill(0);
}

/// Intra16x16 の輝度 DC の逆アダマール変換（`c` は行優先 4x4）
pub fn luma_dc_hadamard(c: &mut [i32; 16]) {
    let mut t = [0i32; 16];
    for i in 0..4 {
        let (a, b, cc, d) = (c[i * 4], c[i * 4 + 1], c[i * 4 + 2], c[i * 4 + 3]);
        t[i * 4] = a.wrapping_add(b).wrapping_add(cc).wrapping_add(d);
        t[i * 4 + 1] = a.wrapping_add(b).wrapping_sub(cc).wrapping_sub(d);
        t[i * 4 + 2] = a.wrapping_sub(b).wrapping_sub(cc).wrapping_add(d);
        t[i * 4 + 3] = a.wrapping_sub(b).wrapping_add(cc).wrapping_sub(d);
    }
    for j in 0..4 {
        let (a, b, cc, d) = (t[j], t[4 + j], t[8 + j], t[12 + j]);
        c[j] = a.wrapping_add(b).wrapping_add(cc).wrapping_add(d);
        c[4 + j] = a.wrapping_add(b).wrapping_sub(cc).wrapping_sub(d);
        c[8 + j] = a.wrapping_sub(b).wrapping_sub(cc).wrapping_add(d);
        c[12 + j] = a.wrapping_sub(b).wrapping_add(cc).wrapping_sub(d);
    }
}

/// 色差 DC の 2x2 逆変換
pub fn chroma_dc_hadamard(c: &mut [i32; 4]) {
    let (a, b, cc, d) = (c[0], c[1], c[2], c[3]);
    c[0] = a.wrapping_add(b).wrapping_add(cc).wrapping_add(d);
    c[1] = a.wrapping_sub(b).wrapping_add(cc).wrapping_sub(d);
    c[2] = a.wrapping_add(b).wrapping_sub(cc).wrapping_sub(d);
    c[3] = a.wrapping_sub(b).wrapping_sub(cc).wrapping_add(d);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dc_only_matches_full() {
        for dc in [-500, -33, 0, 31, 64, 1000] {
            let mut a = [128u8; 16];
            let mut b = [128u8; 16];
            let mut c = [0i32; 16];
            c[0] = dc;
            idct4_add(&mut a, 0, 4, &mut c);
            idct4_dc_add(&mut b, 0, 4, dc);
            assert_eq!(a, b);
        }
    }

    #[test]
    fn idct4_known() {
        // 規格の式を手で展開した値と比べる（c[0][1]=64 のみ）
        let mut p = [100u8; 16];
        let mut c = [0i32; 16];
        c[1] = 64;
        idct4_add(&mut p, 0, 4, &mut c);
        // 行方向: [0,64,0,0] → e0=0,e1=0,e2=32,e3=64 → [64,32,-32,-64]
        // 列方向は全行同じ（先頭行のみ非 0 なので g=値そのまま）
        let row = [64, 32, -32, -64];
        for i in 0..4 {
            for j in 0..4 {
                assert_eq!(p[i * 4 + j] as i32, (100 + ((row[j] + 32) >> 6)).clamp(0, 255), "{i}{j}");
            }
        }
        assert_eq!(c, [0; 16]);
    }

    #[test]
    fn idct8_dc() {
        let mut p = [10u8; 64];
        let mut c = [0i32; 64];
        c[0] = 64 * 5;
        idct8_add(&mut p, 0, 8, &mut c);
        assert!(p.iter().all(|&v| v == 15));
    }

    #[test]
    fn hadamard() {
        let mut c = [0i32; 16];
        c[0] = 16;
        luma_dc_hadamard(&mut c);
        assert!(c.iter().all(|&v| v == 16));
        let mut d = [1, 2, 3, 4];
        chroma_dc_hadamard(&mut d);
        assert_eq!(d, [10, -2, -4, 0]);
    }
}
