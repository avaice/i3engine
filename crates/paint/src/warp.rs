// 変換した絵を重ねる: 絵（黒地と白地に描いた 2 枚）を、射影で写して画面に混ぜる
use alloc::vec::Vec;

use layout::Blend;

use crate::raster::Bounds;

pub type M4 = [f32; 16];

pub fn mul(a: &M4, b: &M4) -> M4 {
    let mut r = [0.0; 16];
    for c in 0..4 {
        for row in 0..4 {
            let mut s = 0.0;
            for k in 0..4 {
                s += a[k * 4 + row] * b[c * 4 + k];
            }
            r[c * 4 + row] = s;
        }
    }
    r
}

pub fn translate(x: f32, y: f32) -> M4 {
    let mut m = [0.0; 16];
    m[0] = 1.0;
    m[5] = 1.0;
    m[10] = 1.0;
    m[15] = 1.0;
    m[12] = x;
    m[13] = y;
    m
}

/// 消失点 (ox, oy) に視点（距離 d）を置く行列
pub fn perspective(d: f32, ox: f32, oy: f32) -> M4 {
    let mut p = translate(0.0, 0.0);
    p[11] = -1.0 / d;
    mul(&mul(&translate(ox, oy), &p), &translate(-ox, -oy))
}

/// z = 0 の平面の射影（3x3、行ごと）
pub fn project(m: &M4) -> [f32; 9] {
    [m[0], m[4], m[12], m[1], m[5], m[13], m[3], m[7], m[15]]
}

/// 行列式。負なら、裏返しに写る
pub fn det(h: &[f32; 9]) -> f32 {
    h[0] * (h[4] * h[8] - h[5] * h[7]) - h[1] * (h[3] * h[8] - h[5] * h[6]) + h[2] * (h[3] * h[7] - h[4] * h[6])
}

pub fn invert(h: &[f32; 9]) -> Option<[f32; 9]> {
    let [a, b, c, d, e, f, g, hh, i] = *h;
    let det = a * (e * i - f * hh) - b * (d * i - f * g) + c * (d * hh - e * g);
    if !(det.abs() > 1e-12) {
        return None;
    }
    let k = 1.0 / det;
    Some([
        (e * i - f * hh) * k,
        (c * hh - b * i) * k,
        (b * f - c * e) * k,
        (f * g - d * i) * k,
        (a * i - c * g) * k,
        (c * d - a * f) * k,
        (d * hh - e * g) * k,
        (b * g - a * hh) * k,
        (a * e - b * d) * k,
    ])
}

/// 点を写す。w が正でなければ None
pub fn map(h: &[f32; 9], x: f32, y: f32) -> Option<(f32, f32)> {
    let w = h[6] * x + h[7] * y + h[8];
    (w > 1e-9).then(|| ((h[0] * x + h[1] * y + h[2]) / w, (h[3] * x + h[4] * y + h[5]) / w))
}

pub fn floor(v: f32) -> i32 {
    let v = v.clamp(-1.0e9, 1.0e9);
    let i = v as i32;
    if (i as f32) > v { i - 1 } else { i }
}

/// 4 隅を h で写した外接矩形（画素）。写せない隅があれば None
pub fn bounds(h: &[f32; 9], r: Bounds) -> Option<Bounds> {
    let mut b = Bounds { x0: i32::MAX, y0: i32::MAX, x1: i32::MIN, y1: i32::MIN };
    for (x, y) in [(r.x0, r.y0), (r.x1, r.y0), (r.x0, r.y1), (r.x1, r.y1)] {
        let (px, py) = map(h, x as f32, y as f32)?;
        b = Bounds { x0: b.x0.min(floor(px)), y0: b.y0.min(floor(py)), x1: b.x1.max(floor(px) + 2), y1: b.y1.max(floor(py) + 2) };
    }
    Some(b)
}

// 黒地と白地の絵から、(乗算済みの色, 不透明度) を取り出す
#[inline]
fn texel(black: &[u32], white: &[u32], i: usize) -> [i32; 4] {
    let (b, w) = (black[i], white[i]);
    let ch = |c: u32, s: u32| ((c >> s) & 255) as i32;
    let diff = (ch(w, 16) - ch(b, 16) + ch(w, 8) - ch(b, 8) + ch(w, 0) - ch(b, 0)) / 3;
    [ch(b, 16), ch(b, 8), ch(b, 0), (255 - diff).clamp(0, 255)]
}

fn clamp(v: i64) -> i32 {
    v.clamp(i32::MIN as i64 / 2, i32::MAX as i64 / 2) as i32
}

// 画素単位の平行移動なら、その量
fn whole_shift(h: &[f32; 9]) -> Option<(i64, i64)> {
    let near = |a: f32, b: f32| (a - b).abs() < 1e-6;
    if h[8].abs() < 1e-9 || !near(h[6] / h[8], 0.0) || !near(h[7] / h[8], 0.0) {
        return None;
    }
    let h = h.map(|v| v / h[8]);
    let (x, y) = (floor(h[2] + 0.5), floor(h[5] + 0.5));
    let fits = near(h[0], 1.0) && near(h[4], 1.0) && near(h[1], 0.0) && near(h[3], 0.0) && (h[2] - x as f32).abs() < 0.004 && (h[5] - y as f32).abs() < 0.004;
    fits.then_some((x as i64, y as i64))
}

// 画面の画素 (px, py) を中心とする 1 画素を、絵（左上から (u, v) の所）が覆う割合
fn inside(h: &[f32; 9], px: f32, py: f32, (u, v): (f32, f32), (w, ht): (f32, f32)) -> f32 {
    let d = h[6] * px + h[7] * py + h[8];
    // 画面で 1 画素進むと、絵の中でどれだけ進むか
    let (x, y) = ((h[0] * px + h[1] * py + h[2]) / d, (h[3] * px + h[4] * py + h[5]) / d);
    let du = ((h[0] - x * h[6]) / d, (h[1] - x * h[7]) / d);
    let dv = ((h[3] - y * h[6]) / d, (h[4] - y * h[7]) / d);
    let (far_u, far_v) = (du.0.abs() + du.1.abs(), dv.0.abs() + dv.1.abs());
    if u.min(w - u) >= far_u && v.min(ht - v) >= far_v {
        return 1.0;
    }
    let len = |(a, b): (f32, f32)| crate::gradient::root(a * a + b * b).max(1e-4);
    let edge = |near: f32, far: f32, step: f32| {
        let part = |v: f32| (v / step + 0.5).clamp(0.0, 1.0);
        (part(near) + part(far) - 1.0).max(0.0)
    };
    edge(u, w - u, len(du)) * edge(v, ht - v, len(dv))
}

// 黒地と白地で同じ行なら、元の絵は不透明。全体の不透明度だけを掛ける。
fn opaque_row(row: &mut [u32], src: &[u32], alpha: u32) {
    if alpha == 0 {
        return;
    }
    if alpha == 255 {
        for (d, &s) in row.iter_mut().zip(src) {
            *d = s & 0xFF_FFFF;
        }
        return;
    }
    for (d, &s) in row.iter_mut().zip(src) {
        let mix = |shift: u32| ((s >> shift & 255) * alpha / 255) + ((*d >> shift & 255) * (255 - alpha) + 127) / 255;
        *d = mix(16) << 16 | mix(8) << 8 | mix(0);
    }
}

// 黒地と白地の絵の 1 画素を重ねる
#[inline]
fn over<const N: usize>(dst: [&mut u32; N], black: u32, white: u32, alpha: u32) {
    let c = texel(&[black], &[white], 0);
    let a = c[3] as u32 * alpha / 255;
    if a == 0 {
        return;
    }
    for d in dst {
        if a == 255 {
            *d = black & 0xFF_FFFF;
            continue;
        }
        let mix = |shift: u32, premul: i32| ((premul as u32 * alpha / 255) + ((*d >> shift & 255) * (255 - a) + 127) / 255).min(255);
        *d = mix(16, c[0]) << 16 | mix(8, c[1]) << 8 | mix(0, c[2]);
    }
}

/// 絵（原点が origin、大きさ size）を、inverse（画面のページ座標 → 絵のページ座標）で引いて、dest に重ねる。
/// twin は、pixels が黒地の絵のときの、白地の絵。offset は、ページの座標に足すと画面の座標になる量。alpha は全体の不透明度（0〜255）
#[allow(clippy::too_many_arguments)]
pub fn composite(
    pixels: &mut [u32],
    mut twin: Option<&mut [u32]>,
    width: usize,
    dest: Bounds,
    offset: (i64, i64),
    inverse: &[f32; 9],
    black: &[u32],
    white: &[u32],
    origin: (i32, i32),
    size: (usize, usize),
    alpha: u32,
    blend: Blend,
) {
    if dest.is_empty() || dest.x0 < 0 || dest.y0 < 0 || dest.x1 as usize > width || size.0 == 0 || size.1 == 0 {
        return;
    }
    let (sw, sh) = (size.0 as i32, size.1 as i32);
    if blend == Blend::Normal && let Some(by) = whole_shift(inverse) {
        // 画素にぴったり合うので、補間せずに重ねる
        let (ox, oy) = (offset.0 - by.0 + origin.0 as i64, offset.1 - by.1 + origin.1 as i64);
        for y in dest.y0.max(clamp(oy))..dest.y1.min(clamp(oy + sh as i64)) {
            let (x0, x1) = (dest.x0.max(clamp(ox)), dest.x1.min(clamp(ox + sw as i64)));
            if x0 >= x1 {
                return;
            }
            let range = y as usize * width + x0 as usize..y as usize * width + x1 as usize;
            let from = (y as i64 - oy) as usize * size.0 + (x0 as i64 - ox) as usize;
            let from = from..from + range.len();
            let (Some(b), Some(w)) = (black.get(from.clone()), white.get(from)) else { return };
            let Some(row) = pixels.get_mut(range.clone()) else { return };
            let other = twin.as_mut().and_then(|t| t.get_mut(range));
            if b.last() == w.last() && b == w {
                opaque_row(row, b, alpha);
                if let Some(other) = other {
                    opaque_row(other, b, alpha);
                }
                continue;
            }
            match other {
                Some(other) => row.iter_mut().zip(other).zip(b.iter().zip(w)).for_each(|((d, o), (&b, &w))| over([d, o], b, w, alpha)),
                None => row.iter_mut().zip(b.iter().zip(w)).for_each(|(d, (&b, &w))| over([d], b, w, alpha)),
            }
        }
        return;
    }
    for y in dest.y0..dest.y1 {
        let range = y as usize * width..(y as usize + 1) * width;
        let Some(row) = pixels.get_mut(range.clone()) else { return };
        let mut other = twin.as_mut().and_then(|t| t.get_mut(range));
        for x in dest.x0..dest.x1 {
            let (px, py) = ((x as i64 - offset.0) as f32 + 0.5, (y as i64 - offset.1) as f32 + 0.5);
            let Some((u, v)) = map(inverse, px, py) else { continue };
            let (u, v) = (u - origin.0 as f32 - 0.5, v - origin.1 as f32 - 0.5);
            let (x0, y0) = (floor(u), floor(v));
            let (mut fx, mut fy) = (u - x0 as f32, v - y0 as f32);
            // 画素にぴったり合うときは補間しない
            if fx < 0.004 {
                fx = 0.0;
            } else if fx > 0.996 {
                fx = 1.0;
            }
            if fy < 0.004 {
                fy = 0.0;
            } else if fy > 0.996 {
                fy = 1.0;
            }
            if x0 < -1 || y0 < -1 || x0 >= sw || y0 >= sh {
                continue;
            }
            // 絵の縁は、外の透明と混ぜずに、画素を覆う割合で薄くする
            let cover = inside(inverse, px, py, (u + 0.5, v + 0.5), (sw as f32, sh as f32));
            if cover <= 0.0 {
                continue;
            }
            let at = |xx: i32, yy: i32| texel(black, white, yy.clamp(0, sh - 1) as usize * size.0 + xx.clamp(0, sw - 1) as usize);
            let (w00, w10, w01, w11) = ((1.0 - fx) * (1.0 - fy), fx * (1.0 - fy), (1.0 - fx) * fy, fx * fy);
            let mut sum = [0.0f32; 4];
            let samples = [(at(x0, y0), w00), (at(x0 + 1, y0), w10), (at(x0, y0 + 1), w01), (at(x0 + 1, y0 + 1), w11)];
            for (s, w) in samples {
                if w > 0.0 {
                    for k in 0..4 {
                        sum[k] += s[k] as f32 * w;
                    }
                }
            }
            let c = sum.map(|v| (v * cover + 0.5) as i32);
            let a = c[3].clamp(0, 255) as u32 * alpha / 255;
            if a == 0 {
                continue;
            }
            let x = x as usize;
            if blend != Blend::Normal {
                let unit = |v: u32| v as f32 / 255.0;
                let over = |v: i32| unit((v.clamp(0, 255) as u32 * alpha / 255).min(a));
                // 下の画素の不透明度は、黒地と白地の差から
                let under = match other.as_ref() {
                    Some(other) => texel(row, other, x).map(|v| unit(v as u32)),
                    None => [unit(row[x] >> 16 & 255), unit(row[x] >> 8 & 255), unit(row[x] & 255), 1.0],
                };
                let out = crate::blend::over(blend, under, [over(c[0]), over(c[1]), over(c[2]), unit(a)]);
                let pack = |add: f32| [out[0], out[1], out[2]].iter().fold(0, |p, v| p << 8 | ((v + add) * 255.0 + 0.5).clamp(0.0, 255.0) as u32);
                row[x] = pack(0.0);
                if let Some(other) = other.as_mut() {
                    other[x] = pack(1.0 - out[3]);
                }
                continue;
            }
            let keep = 255 - a;
            let put = |dst: &mut u32| {
                let mix = |shift: u32, premul: i32| -> u32 {
                    let under = (*dst >> shift) & 255;
                    let over = (premul.clamp(0, 255) as u32 * alpha / 255).min(255);
                    (over + (under * keep + 127) / 255).min(255)
                };
                *dst = mix(16, c[0]) << 16 | mix(8, c[1]) << 8 | mix(0, c[2]);
            };
            put(&mut row[x]);
            if let Some(other) = other.as_mut() {
                put(&mut other[x]);
            }
        }
    }
}

/// 絵を描く下地（黒と白の 2 枚）
pub struct Pair {
    pub black: Vec<u32>,
    pub white: Vec<u32>,
}

impl Pair {
    pub fn new(w: usize, h: usize) -> Option<Pair> {
        let n = w.checked_mul(h)?;
        let mut black = Vec::new();
        let mut white = Vec::new();
        black.try_reserve_exact(n).ok()?;
        white.try_reserve_exact(n).ok()?;
        black.resize(n, 0);
        white.resize(n, 0xFF_FFFF);
        Some(Pair { black, white })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn opaque_rows_match_individual_pixels() {
        let src = [0x0031_92FF, 0xFF00_0080, 0x00FF_FFFF, 0, 0x00FF_0001];
        for alpha in 0..=255 {
            let mut dst = [0x00E1_8301, 0x007F_80FF, 0, 0xFF00_FFFF, 0x0011_2020];
            let mut expected = dst;
            for (d, &s) in expected.iter_mut().zip(&src) {
                over([d], s, s, alpha);
            }
            opaque_row(&mut dst, &src, alpha);
            assert_eq!(dst, expected);
        }
    }
}
