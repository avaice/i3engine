//! デブロッキングフィルタ（ピクチャ全体を復号した後にかける）
use crate::mb::{K_PCM, MbArrays, chroma_qp};
use crate::pic::Pic;

const ALPHA: [u8; 52] = [
    0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 4, 4, 5, 6, 7, 8, 9, 10, 12, 13, 15, 17, 20, 22, 25, 28, 32, 36, 40, 45, 50, 56, 63,
    71, 80, 90, 101, 113, 127, 144, 162, 182, 203, 226, 255, 255,
];
const BETA: [u8; 52] = [
    0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 2, 2, 2, 3, 3, 3, 3, 4, 4, 4, 6, 6, 7, 7, 8, 8, 9, 9, 10, 10, 11, 11, 12, 12, 13,
    13, 14, 14, 15, 15, 16, 16, 17, 17, 18, 18,
];
const TC0: [[u8; 3]; 52] = [
    [0, 0, 0], [0, 0, 0], [0, 0, 0], [0, 0, 0], [0, 0, 0], [0, 0, 0], [0, 0, 0], [0, 0, 0], [0, 0, 0], [0, 0, 0], [0, 0, 0],
    [0, 0, 0], [0, 0, 0], [0, 0, 0], [0, 0, 0], [0, 0, 0], [0, 0, 0], [0, 0, 1], [0, 0, 1], [0, 0, 1], [0, 0, 1], [0, 1, 1],
    [0, 1, 1], [1, 1, 1], [1, 1, 1], [1, 1, 1], [1, 1, 1], [1, 1, 2], [1, 1, 2], [1, 1, 2], [1, 1, 2], [1, 2, 3], [1, 2, 3],
    [2, 2, 3], [2, 2, 4], [2, 3, 4], [2, 3, 4], [3, 3, 5], [3, 4, 6], [3, 4, 6], [4, 5, 7], [4, 5, 8], [4, 6, 9], [5, 7, 10],
    [6, 8, 11], [6, 8, 13], [7, 10, 14], [8, 11, 16], [9, 12, 18], [10, 13, 20], [11, 15, 23], [13, 17, 25],
];

#[inline(always)]
fn clip(v: i32) -> u8 {
    v.clamp(0, 255) as u8
}

/// 辺をまたぐ 8 画素（p3 p2 p1 p0 q0 q1 q2 q3）の並び 4 本に輝度のフィルタをかける
#[inline(always)]
fn luma_lines(v: &mut [[u8; 8]; 4], bs: u8, a: i32, b: i32, tc0: i32) {
    for l in v.iter_mut() {
        let [p3, p2, p1, p0, q0, q1, q2, q3] = l.map(|x| x as i32);
        if (p0 - q0).abs() >= a || (p1 - p0).abs() >= b || (q1 - q0).abs() >= b {
            continue;
        }
        let ap = (p2 - p0).abs() < b;
        let aq = (q2 - q0).abs() < b;
        if bs < 4 {
            let tc = tc0 + ap as i32 + aq as i32;
            let m = (p0 + q0 + 1) >> 1;
            let np1 = p1 + ((p2 + m - (p1 << 1)) >> 1).clamp(-tc0, tc0);
            let nq1 = q1 + ((q2 + m - (q1 << 1)) >> 1).clamp(-tc0, tc0);
            let delta = ((((q0 - p0) << 2) + (p1 - q1) + 4) >> 3).clamp(-tc, tc);
            l[2] = if ap { np1 } else { p1 } as u8;
            l[5] = if aq { nq1 } else { q1 } as u8;
            l[3] = clip(p0 + delta);
            l[4] = clip(q0 - delta);
        } else {
            let strong = (p0 - q0).abs() < ((a >> 2) + 2);
            if ap && strong {
                l[3] = ((p2 + 2 * p1 + 2 * p0 + 2 * q0 + q1 + 4) >> 3) as u8;
                l[2] = ((p2 + p1 + p0 + q0 + 2) >> 2) as u8;
                l[1] = ((2 * p3 + 3 * p2 + p1 + p0 + q0 + 4) >> 3) as u8;
            } else {
                l[3] = ((2 * p1 + p0 + q1 + 2) >> 2) as u8;
            }
            if aq && strong {
                l[4] = ((p1 + 2 * p0 + 2 * q0 + 2 * q1 + q2 + 4) >> 3) as u8;
                l[5] = ((p0 + q0 + q1 + q2 + 2) >> 2) as u8;
                l[6] = ((2 * q3 + 3 * q2 + q1 + q0 + p0 + 4) >> 3) as u8;
            } else {
                l[4] = ((2 * q1 + q0 + p1 + 2) >> 2) as u8;
            }
        }
    }
}

/// 輝度の 1 区間（4 画素）。`vert` なら縦の辺（左右の画素を見る）
#[inline(always)]
fn luma_seg(d: &mut [u8], o: usize, s: usize, vert: bool, bs: u8, a: i32, b: i32, tc0: i32) {
    let mut v = [[0u8; 8]; 4];
    if vert {
        for (k, l) in v.iter_mut().enumerate() {
            l.copy_from_slice(&d[o + k * s - 4..o + k * s + 4]);
        }
        luma_lines(&mut v, bs, a, b, tc0);
        for (k, l) in v.iter().enumerate() {
            d[o + k * s - 3..o + k * s + 3].copy_from_slice(&l[1..7]);
        }
    } else {
        for j in 0..8 {
            let r = o + j * s - 4 * s;
            let row: [u8; 4] = d[r..r + 4].try_into().unwrap();
            for k in 0..4 {
                v[k][j] = row[k];
            }
        }
        luma_lines(&mut v, bs, a, b, tc0);
        for j in 1..7 {
            let r = o + j * s - 4 * s;
            let row = &mut d[r..r + 4];
            for k in 0..4 {
                row[k] = v[k][j];
            }
        }
    }
}

/// 色差の 1 区間（2 画素）。並びは p1 p0 q0 q1
#[inline(always)]
fn chroma_seg(d: &mut [u8], o: usize, s: usize, vert: bool, bs: u8, a: i32, b: i32, tc0: i32) {
    for k in 0..2 {
        let (i0, st) = if vert { (o + k * s - 2, 1) } else { (o + k - 2 * s, s) };
        let p1 = d[i0] as i32;
        let p0 = d[i0 + st] as i32;
        let q0 = d[i0 + 2 * st] as i32;
        let q1 = d[i0 + 3 * st] as i32;
        if (p0 - q0).abs() < a && (p1 - p0).abs() < b && (q1 - q0).abs() < b {
            if bs < 4 {
                let tc = tc0 + 1;
                let delta = ((((q0 - p0) << 2) + (p1 - q1) + 4) >> 3).clamp(-tc, tc);
                d[i0 + st] = clip(p0 + delta);
                d[i0 + 2 * st] = clip(q0 - delta);
            } else {
                d[i0 + st] = ((2 * p1 + p0 + q1 + 2) >> 2) as u8;
                d[i0 + 2 * st] = ((2 * q1 + q0 + p1 + 2) >> 2) as u8;
            }
        }
    }
}

#[inline(always)]
fn mv_far(a: [i16; 2], b: [i16; 2]) -> bool {
    (a[0] as i32 - b[0] as i32).abs() >= 4 || (a[1] as i32 - b[1] as i32).abs() >= 4
}

/// 動きの違いによる bS（0 か 1）。`p`, `q` は (MB, 4x4 ブロック)
#[inline]
fn mv_bs(pic: &Pic, p: (usize, usize), q: (usize, usize)) -> u8 {
    let r8 = |b: usize| (b >> 3) * 2 + ((b & 3) >> 1);
    let (pa, pb) = (p.0, p.1);
    let (qa, qb) = (q.0, q.1);
    let rp = [pic.ref_id[0][pa][r8(pb)], pic.ref_id[1][pa][r8(pb)]];
    let rq = [pic.ref_id[0][qa][r8(qb)], pic.ref_id[1][qa][r8(qb)]];
    let mp = [pic.mv[0][pa][pb], pic.mv[1][pa][pb]];
    let mq = [pic.mv[0][qa][qb], pic.mv[1][qa][qb]];
    if rp == rq && mp == mq {
        return 0;
    }
    let np = (rp[0] >= 0) as u8 + (rp[1] >= 0) as u8;
    let nq = (rq[0] >= 0) as u8 + (rq[1] >= 0) as u8;
    if np != nq {
        return 1;
    }
    if np == 1 {
        let (r0, m0) = if rp[0] >= 0 { (rp[0], mp[0]) } else { (rp[1], mp[1]) };
        let (r1, m1) = if rq[0] >= 0 { (rq[0], mq[0]) } else { (rq[1], mq[1]) };
        return (r0 != r1 || mv_far(m0, m1)) as u8;
    }
    if np == 0 {
        return 0;
    }
    let same_set = (rp[0] == rq[0] && rp[1] == rq[1]) || (rp[0] == rq[1] && rp[1] == rq[0]);
    if !same_set {
        return 1;
    }
    if rp[0] != rp[1] {
        if rp[0] == rq[0] {
            (mv_far(mp[0], mq[0]) || mv_far(mp[1], mq[1])) as u8
        } else {
            (mv_far(mp[0], mq[1]) || mv_far(mp[1], mq[0])) as u8
        }
    } else {
        ((mv_far(mp[0], mq[0]) || mv_far(mp[1], mq[1])) && (mv_far(mp[0], mq[1]) || mv_far(mp[1], mq[0]))) as u8
    }
}

/// MB の 4x4 ブロックごとの係数の有無（8x8 変換なら 8x8 単位にまとめる）
#[inline]
fn nz_mask(ma: &MbArrays, a: usize) -> u16 {
    let n = &ma.nnz[a];
    let mut m = 0u16;
    for (i, &v) in n[..16].iter().enumerate() {
        if v != 0 {
            m |= 1 << i;
        }
    }
    if ma.flags[a] & 1 != 0 {
        let mut o = 0u16;
        for q in 0..4 {
            let bits = 0x33u16 << ((q & 1) * 2 + (q >> 1) * 8);
            if m & bits != 0 {
                o |= bits;
            }
        }
        m = o;
    }
    m
}

/// ピクチャ全体にデブロッキングフィルタをかける
pub fn deblock_picture(pic: &mut Pic, ma: &MbArrays) {
    let (w, h) = (ma.w, ma.h);
    let ys = w * 16;
    let cs = w * 8;
    for mby in 0..h {
        for mbx in 0..w {
            let a = mby * w + mbx;
            let sl = ma.slice[a];
            if sl == 0xFFFF {
                continue;
            }
            let Some(&sd) = ma.sdb.get(sl as usize) else { continue };
            if sd.idc == 1 {
                continue;
            }
            let ok = |n: usize| ma.slice[n] != 0xFFFF && (sd.idc != 2 || ma.slice[n] == sl);
            let left = mbx > 0 && ok(a - 1);
            let top = mby > 0 && ok(a - w);
            let intra = ma.kind[a] <= K_PCM;
            let t8 = ma.flags[a] & 1 != 0;
            let nzq = nz_mask(ma, a);
            // bS[向き][辺][区間]
            let mut bs = [[[0u8; 4]; 4]; 2];
            for dir in 0..2 {
                let (nb, avail) = if dir == 0 { (a.wrapping_sub(1), left) } else { (a.wrapping_sub(w), top) };
                let uniform = ma.flags[a] & (2 << dir) != 0;
                for e in 0..4 {
                    if e == 0 && !avail {
                        continue;
                    }
                    if t8 && e & 1 != 0 {
                        continue;
                    }
                    let (pa, nzp, pintra) = if e == 0 { (nb, nz_mask(ma, nb), ma.kind[nb] <= K_PCM) } else { (a, nzq, intra) };
                    for s in 0..4 {
                        // q 側のブロックと p 側のブロック
                        let (qb, pb) = if dir == 0 {
                            (s * 4 + e, if e == 0 { s * 4 + 3 } else { s * 4 + e - 1 })
                        } else {
                            (e * 4 + s, if e == 0 { 12 + s } else { (e - 1) * 4 + s })
                        };
                        bs[dir][e][s] = if intra || pintra {
                            if e == 0 { 4 } else { 3 }
                        } else if (nzq >> qb) & 1 != 0 || (nzp >> pb) & 1 != 0 {
                            2
                        } else if e != 0 && uniform {
                            0
                        } else {
                            mv_bs(pic, (pa, pb), (a, qb))
                        };
                    }
                }
            }
            let qp = ma.qp[a] as i32;
            let cqp = [chroma_qp(qp, sd.cqp[0] as i32), chroma_qp(qp, sd.cqp[1] as i32)];
            for dir in 0..2 {
                let nb = if dir == 0 { a.wrapping_sub(1) } else { a.wrapping_sub(w) };
                for e in 0..4 {
                    let b = bs[dir][e];
                    if b == [0; 4] {
                        continue;
                    }
                    // 輝度
                    let qpp = if e == 0 { ma.qp[nb] as i32 } else { qp };
                    let qav = (qpp + qp + 1) >> 1;
                    let ia = (qav + sd.alpha as i32).clamp(0, 51) as usize;
                    let ib = (qav + sd.beta as i32).clamp(0, 51) as usize;
                    let (al, be) = (ALPHA[ia] as i32, BETA[ib] as i32);
                    if al != 0 && be != 0 {
                        for s in 0..4 {
                            if b[s] == 0 {
                                continue;
                            }
                            let tc0 = if b[s] < 4 { TC0[ia][b[s] as usize - 1] as i32 } else { 0 };
                            if dir == 0 {
                                let o = (mby * 16 + s * 4) * ys + mbx * 16 + e * 4;
                                luma_seg(&mut pic.y, o, ys, true, b[s], al, be, tc0);
                            } else {
                                let o = (mby * 16 + e * 4) * ys + mbx * 16 + s * 4;
                                luma_seg(&mut pic.y, o, ys, false, b[s], al, be, tc0);
                            }
                        }
                    }
                    // 色差（輝度の辺 0 と 8 に対応）
                    if e & 1 != 0 {
                        continue;
                    }
                    for c in 0..2 {
                        let off = sd.cqp[c] as i32;
                        let qpp = if e == 0 { chroma_qp(ma.qp[nb] as i32, off) } else { cqp[c] };
                        let qav = (qpp + cqp[c] + 1) >> 1;
                        let ia = (qav + sd.alpha as i32).clamp(0, 51) as usize;
                        let ib = (qav + sd.beta as i32).clamp(0, 51) as usize;
                        let (al, be) = (ALPHA[ia] as i32, BETA[ib] as i32);
                        if al == 0 || be == 0 {
                            continue;
                        }
                        let d = if c == 0 { &mut pic.u } else { &mut pic.v };
                        for s in 0..4 {
                            if b[s] == 0 {
                                continue;
                            }
                            let tc0 = if b[s] < 4 { TC0[ia][b[s] as usize - 1] as i32 } else { 0 };
                            if dir == 0 {
                                let o = (mby * 8 + s * 2) * cs + mbx * 8 + e * 2;
                                chroma_seg(d, o, cs, true, b[s], al, be, tc0);
                            } else {
                                let o = (mby * 8 + e * 2) * cs + mbx * 8 + s * 2;
                                chroma_seg(d, o, cs, false, b[s], al, be, tc0);
                            }
                        }
                    }
                }
            }
        }
    }
}
