// 変換の行列: 関数の並びから 4x4 を作り、平面への射影（3x3）にする
use alloc::vec::Vec;

use engine::css::{Color, FilterFn, Len, TransformFn};

use crate::display::{Filter, Transform};
use crate::{argb, px_of};

/// 4x4 行列。列ごとに並べる（CSS の matrix3d と同じ）
pub(crate) type M4 = [f32; 16];

pub(crate) const I4: M4 = [1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0];

const PI: f32 = core::f32::consts::PI;

// 正弦（度）。no_std なので自前で、-180〜180 度に直してから級数で求める
pub(crate) fn sin_deg(deg: f32) -> f32 {
    let mut d = deg % 360.0;
    if d > 180.0 {
        d -= 360.0;
    } else if d < -180.0 {
        d += 360.0;
    }
    // sin(180 - x) = sin(x) で -90〜90 度に畳む
    if d > 90.0 {
        d = 180.0 - d;
    } else if d < -90.0 {
        d = -180.0 - d;
    }
    let x = d * (PI / 180.0);
    let x2 = x * x;
    x * (1.0 - x2 / 6.0 * (1.0 - x2 / 20.0 * (1.0 - x2 / 42.0 * (1.0 - x2 / 72.0 * (1.0 - x2 / 110.0)))))
}

pub(crate) fn cos_deg(deg: f32) -> f32 {
    sin_deg(deg + 90.0)
}

fn tan_deg(deg: f32) -> f32 {
    sin_deg(deg) / cos_deg(deg)
}

pub(crate) fn sqrt(v: f32) -> f32 {
    if v <= 0.0 {
        return 0.0;
    }
    let mut x = if v > 1.0 { v } else { 1.0 };
    for _ in 0..24 {
        x = 0.5 * (x + v / x);
    }
    x
}

/// a * b
pub(crate) fn mul(a: &M4, b: &M4) -> M4 {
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

pub(crate) fn translate(x: f32, y: f32, z: f32) -> M4 {
    let mut m = I4;
    m[12] = x;
    m[13] = y;
    m[14] = z;
    m
}

/// 1 つの関数の行列。長さは画素（x, y, z）に直したもの
pub(crate) fn of(f: &TransformFn, tx: f32, ty: f32, tz: f32, scale: f32) -> M4 {
    let n = |v: i32| v as f32 / 65536.0;
    match *f {
        TransformFn::Matrix(m) => {
            let mut r = [0.0; 16];
            for (d, s) in r.iter_mut().zip(m) {
                *d = n(s);
            }
            // 平行移動は CSS の px
            r[12] *= scale;
            r[13] *= scale;
            r[14] *= scale;
            r
        }
        TransformFn::Translate { .. } => translate(tx, ty, tz),
        TransformFn::Scale { x, y, z } => {
            let mut m = I4;
            m[0] = n(x);
            m[5] = n(y);
            m[10] = n(z);
            m
        }
        TransformFn::Rotate { x, y, z, deg } => {
            let (x, y, z) = (n(x), n(y), n(z));
            let len = sqrt(x * x + y * y + z * z);
            if len == 0.0 {
                return I4;
            }
            let (x, y, z) = (x / len, y / len, z / len);
            let half = n(deg) / 2.0;
            let (s, c) = (sin_deg(half), cos_deg(half));
            let (sc, sq) = (s * c, s * s);
            [
                1.0 - 2.0 * (y * y + z * z) * sq,
                2.0 * (x * y * sq + z * sc),
                2.0 * (x * z * sq - y * sc),
                0.0,
                2.0 * (x * y * sq - z * sc),
                1.0 - 2.0 * (x * x + z * z) * sq,
                2.0 * (y * z * sq + x * sc),
                0.0,
                2.0 * (x * z * sq + y * sc),
                2.0 * (y * z * sq - x * sc),
                1.0 - 2.0 * (x * x + y * y) * sq,
                0.0,
                0.0,
                0.0,
                0.0,
                1.0,
            ]
        }
        TransformFn::Skew { x, y } => {
            let mut m = I4;
            m[4] = tan_deg(n(x));
            m[1] = tan_deg(n(y));
            m
        }
        TransformFn::Perspective(d) => {
            let mut m = I4;
            if d > 0 {
                m[11] = -64.0 / (d as f32 * scale);
            }
            m
        }
    }
}

/// z = 0 の平面の射影（3x3、行ごと）
pub(crate) fn project(m: &M4) -> [f32; 9] {
    [m[0], m[4], m[12], m[1], m[5], m[13], m[3], m[7], m[15]]
}

/// 点を射影で写す。w が正でなければ None（視点の後ろ）
pub(crate) fn map(h: &[f32; 9], x: f32, y: f32) -> Option<(f32, f32)> {
    let w = h[6] * x + h[7] * y + h[8];
    (w > 1e-6).then(|| ((h[0] * x + h[1] * y + h[2]) / w, (h[3] * x + h[4] * y + h[5]) / w))
}

/// 視点の行列（画素）。原点 (ox, oy) に消失点を置く
pub(crate) fn perspective(d: f32, ox: f32, oy: f32) -> M4 {
    let mut p = I4;
    p[11] = -1.0 / d;
    mul(&mul(&translate(ox, oy, 0.0), &p), &translate(-ox, -oy, 0.0))
}

/// m（ページの座標）を、rect の左上を原点にした座標のものにする
pub(crate) fn relative(m: &M4, rx: f32, ry: f32) -> M4 {
    mul(&mul(&translate(-rx, -ry, 0.0), m), &translate(rx, ry, 0.0))
}

/// 視点を掛けた、rect の左上基準の行列 m で rect（0, 0, w, h）を写した外接矩形（rect の左上から）。写せなければ十分に広い範囲
pub(crate) fn bounds_of(m: &M4, w: f32, h: f32) -> [i32; 4] {
    let p = project(m);
    let mut bounds = [i32::MAX, i32::MAX, i32::MIN, i32::MIN];
    let mut open = false;
    for (x, y) in [(0.0, 0.0), (w, 0.0), (0.0, h), (w, h)] {
        match map(&p, x, y) {
            Some((px, py)) => {
                bounds[0] = bounds[0].min(floor(px));
                bounds[1] = bounds[1].min(floor(py));
                bounds[2] = bounds[2].max(floor(px) + 1);
                bounds[3] = bounds[3].max(floor(py) + 1);
            }
            None => open = true,
        }
    }
    const FAR: i32 = 1 << 20;
    if open || bounds[0] > bounds[2] {
        bounds = [-FAR, -FAR, FAR, FAR];
    }
    bounds
}

/// 変換の性質。Transform の同じ名前のもの（deep は preserve）
#[derive(Clone, Copy, Default)]
pub(crate) struct Flags {
    pub deep: bool,
    pub hidden: bool,
    pub in_persp: bool,
    pub in_space: bool,
}

/// 変換の入れ物（表示リストに入る形）
pub(crate) fn finish(m: M4, persp: [f32; 3], flags: Flags, rect: (i32, i32, i32, i32)) -> Transform {
    let bounds = bounds_of(&m, rect.2 as f32, rect.3 as f32);
    Transform { m, persp, preserve: flags.deep, hidden_back: flags.hidden, in_persp: flags.in_persp, in_space: flags.in_space, filter: (0, 0), blend: engine::css::Blend::Normal, isolate: false, bounds }
}

pub(crate) fn round(v: f32) -> i32 {
    floor(v + 0.5)
}

fn floor(v: f32) -> i32 {
    let v = v.clamp(-1.0e9, 1.0e9);
    let i = v as i32;
    if (i as f32) > v { i - 1 } else { i }
}

/// filter の段を、表示リストに足す。sc は 1/64 px の値に掛ける倍率。戻り値は (始まり, 数) と、絵が広がる幅（左, 上, 右, 下）
pub(crate) fn filters(list: &[FilterFn], current: Color, sc: f32, len: impl Fn(Len) -> i32, refs: &[(u32, Filter, [i32; 4])], out: &mut Vec<Filter>) -> ((u32, u32), [i32; 4]) {
    let start = out.len() as u32;
    let mut grow = [0i32; 4];
    let n = |v: i32| v as f32 / 65536.0;
    let reach = |sigma: f32| (sigma * 3.0) as i32 + 1;
    let diag = |r: f32, g: f32, b: f32, a: f32, add: f32| {
        Filter::Color([r, 0.0, 0.0, 0.0, add, 0.0, g, 0.0, 0.0, add, 0.0, 0.0, b, 0.0, add, 0.0, 0.0, 0.0, a, 0.0])
    };
    let rgb = |m: [f32; 9]| {
        Filter::Color([m[0], m[1], m[2], 0.0, 0.0, m[3], m[4], m[5], 0.0, 0.0, m[6], m[7], m[8], 0.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0])
    };
    for f in list {
        out.push(match *f {
            FilterFn::Blur(v) => {
                let sigma = v as f32 * sc / 64.0;
                grow = grow.map(|g| g + reach(sigma));
                Filter::Blur((sigma * 16.0) as u32)
            }
            FilterFn::Brightness(v) => diag(n(v), n(v), n(v), 1.0, 0.0),
            FilterFn::Contrast(v) => diag(n(v), n(v), n(v), 1.0, 0.5 - 0.5 * n(v)),
            FilterFn::Invert(v) => diag(1.0 - 2.0 * n(v), 1.0 - 2.0 * n(v), 1.0 - 2.0 * n(v), 1.0, n(v)),
            FilterFn::Opacity(v) => diag(1.0, 1.0, 1.0, n(v), 0.0),
            FilterFn::Grayscale(v) => rgb(saturate(1.0 - n(v), [0.2126, 0.7152, 0.0722])),
            FilterFn::Saturate(v) => rgb(saturate(n(v), [0.213, 0.715, 0.072])),
            FilterFn::Sepia(v) => {
                let s = 1.0 - n(v);
                rgb([
                    0.393 + 0.607 * s, 0.769 - 0.769 * s, 0.189 - 0.189 * s,
                    0.349 - 0.349 * s, 0.686 + 0.314 * s, 0.168 - 0.168 * s,
                    0.272 - 0.272 * s, 0.534 - 0.534 * s, 0.131 + 0.869 * s,
                ])
            }
            FilterFn::HueRotate(v) => {
                let (s, c) = (sin_deg(n(v)), cos_deg(n(v)));
                rgb([
                    0.213 + c * 0.787 - s * 0.213, 0.715 - c * 0.715 - s * 0.715, 0.072 - c * 0.072 + s * 0.928,
                    0.213 - c * 0.213 + s * 0.143, 0.715 + c * 0.285 + s * 0.140, 0.072 - c * 0.072 - s * 0.283,
                    0.213 - c * 0.213 - s * 0.787, 0.715 - c * 0.715 + s * 0.715, 0.072 + c * 0.928 + s * 0.072,
                ])
            }
            FilterFn::DropShadow(s) => {
                let (dx, dy) = (px_of(len(s.offset[0])), px_of(len(s.offset[1])));
                // ぼかしの幅は、標準偏差の 2 倍
                let sigma = len(s.blur).max(0) as f32 / 128.0;
                let m = if sigma > 0.0 { reach(sigma) } else { 0 };
                grow = [grow[0] + (m - dx).max(0), grow[1] + (m - dy).max(0), grow[2] + (m + dx).max(0), grow[3] + (m + dy).max(0)];
                Filter::Shadow { dx, dy, blur: (sigma * 16.0) as u32, color: argb(if s.current { current } else { s.color }) }
            }
            FilterFn::Url(u) => match refs.iter().find(|r| r.0 == u) {
                Some(&(_, f, g)) => {
                    grow = [0, 1, 2, 3].map(|i| grow[i] + g[i]);
                    f
                }
                None => continue,
            },
        });
    }
    ((start, out.len() as u32 - start), grow.map(|g| g.min(2000)))
}

fn saturate(s: f32, [r, g, b]: [f32; 3]) -> [f32; 9] {
    [r + (1.0 - r) * s, g - g * s, b - b * s, r - r * s, g + (1.0 - g) * s, b - b * s, r - r * s, g - g * s, b + (1.0 - b) * s]
}
