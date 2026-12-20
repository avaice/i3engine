//! 塗りつぶしの色（単色・グラデーション・パターン）と、合成（globalCompositeOperation）

use libm::{atan2, ceil, floor, sqrt};

use super::raster::{Mat, apply};

pub struct Stop {
    pub at: f32,
    pub rgba: [f32; 4], // 0..1、乗算していない
}

pub enum Kind {
    Solid,
    Linear([f64; 4]),
    Radial([f64; 6]),
    Conic(f64, f64, f64),
    Pattern { w: usize, h: usize, repeat_x: bool, repeat_y: bool, smooth: bool, clamp: bool },
}

pub struct Paint<'a> {
    pub kind: Kind,
    pub inv: Mat, // 画面の座標 → 色の座標
    pub solid: [f32; 4],
    pub stops: alloc::vec::Vec<Stop>,
    pub pixels: &'a [u8],
}

fn premul(c: [f32; 4]) -> [f32; 4] {
    [c[0] * c[3], c[1] * c[3], c[2] * c[3], c[3]]
}

impl<'a> Paint<'a> {
    /// d: [種類, 逆行列 6 個, 種類ごとの値...]
    pub fn parse(d: &[f64], pixels: &'a [u8]) -> Option<Paint<'a>> {
        if d.len() < 7 {
            return None;
        }
        let inv = [d[1], d[2], d[3], d[4], d[5], d[6]];
        let r = &d[7..];
        let mut p = Paint { kind: Kind::Solid, inv, solid: [0.0; 4], stops: alloc::vec::Vec::new(), pixels };
        let stops = |p: &mut Paint, r: &[f64]| {
            let n = r.first().map_or(0, |&n| n as usize);
            for k in 0..n {
                let s = r.get(1 + k * 5..6 + k * 5)?;
                p.stops.push(Stop { at: s[0] as f32, rgba: [s[1] as f32 / 255.0, s[2] as f32 / 255.0, s[3] as f32 / 255.0, s[4] as f32] });
            }
            Some(())
        };
        match d[0] as i32 {
            0 => p.solid = [r.first().copied()? as f32 / 255.0, r.get(1).copied()? as f32 / 255.0, r.get(2).copied()? as f32 / 255.0, r.get(3).copied()? as f32],
            1 => {
                p.kind = Kind::Linear([*r.first()?, *r.get(1)?, *r.get(2)?, *r.get(3)?]);
                stops(&mut p, &r[4..])?;
            }
            2 => {
                p.kind = Kind::Radial([*r.first()?, *r.get(1)?, *r.get(2)?, *r.get(3)?, *r.get(4)?, *r.get(5)?]);
                stops(&mut p, &r[6..])?;
            }
            3 => {
                p.kind = Kind::Conic(*r.first()?, *r.get(1)?, *r.get(2)?);
                stops(&mut p, &r[3..])?;
            }
            4 => {
                let (w, h) = (*r.first()? as usize, *r.get(1)? as usize);
                if w == 0 || h == 0 || pixels.len() < w * h * 4 {
                    return None;
                }
                p.kind = Kind::Pattern { w, h, repeat_x: *r.get(2)? != 0.0, repeat_y: *r.get(3)? != 0.0, smooth: *r.get(4)? != 0.0, clamp: *r.get(5)? != 0.0 };
            }
            _ => return None,
        }
        Some(p)
    }

    /// 乗算済みの色。x・y は画面の座標（画素の中心）
    pub fn at(&self, x: f64, y: f64) -> [f32; 4] {
        match self.kind {
            Kind::Solid => premul(self.solid),
            Kind::Linear([x0, y0, x1, y1]) => {
                let (u, v) = apply(&self.inv, x, y);
                let (dx, dy) = (x1 - x0, y1 - y0);
                let len = dx * dx + dy * dy;
                if len == 0.0 {
                    return [0.0; 4];
                }
                self.ramp(((u - x0) * dx + (v - y0) * dy) / len)
            }
            Kind::Radial([x0, y0, r0, x1, y1, r1]) => {
                let (u, v) = apply(&self.inv, x, y);
                let (cdx, cdy, dr) = (x1 - x0, y1 - y0, r1 - r0);
                let (px, py) = (u - x0, v - y0);
                let a = cdx * cdx + cdy * cdy - dr * dr;
                let b = px * cdx + py * cdy + r0 * dr;
                let c = px * px + py * py - r0 * r0;
                let ok = |w: f64| r0 + w * dr >= 0.0;
                let w = if a == 0.0 {
                    if b == 0.0 {
                        None
                    } else {
                        Some(c / (2.0 * b)).filter(|&w| ok(w))
                    }
                } else {
                    let disc = b * b - a * c;
                    if disc < 0.0 {
                        None
                    } else {
                        let s = sqrt(disc);
                        let (w1, w2) = ((b + s) / a, (b - s) / a);
                        let (hi, lo) = if w1 > w2 { (w1, w2) } else { (w2, w1) };
                        if ok(hi) { Some(hi) } else if ok(lo) { Some(lo) } else { None }
                    }
                };
                match w {
                    Some(w) => self.ramp(w),
                    None => [0.0; 4],
                }
            }
            Kind::Conic(angle, cx, cy) => {
                let (u, v) = apply(&self.inv, x, y);
                let mut t = (atan2(v - cy, u - cx) - angle) / (2.0 * core::f64::consts::PI);
                t -= floor(t);
                self.ramp(t)
            }
            Kind::Pattern { w, h, repeat_x, repeat_y, smooth, clamp } => {
                let (u, v) = apply(&self.inv, x, y);
                self.sample(u, v, w, h, repeat_x, repeat_y, smooth, clamp)
            }
        }
    }

    fn ramp(&self, t: f64) -> [f32; 4] {
        let s = &self.stops;
        let (Some(first), Some(last)) = (s.first(), s.last()) else { return [0.0; 4] };
        let t = if t.is_nan() { 0.0 } else { t } as f32;
        if t <= first.at {
            return premul(first.rgba);
        }
        if t >= last.at {
            return premul(last.rgba);
        }
        for w in s.windows(2) {
            if t >= w[0].at && t < w[1].at {
                let k = (t - w[0].at) / (w[1].at - w[0].at);
                let mut c = [0.0; 4];
                for i in 0..4 {
                    c[i] = w[0].rgba[i] + (w[1].rgba[i] - w[0].rgba[i]) * k;
                }
                return premul(c);
            }
        }
        premul(last.rgba)
    }

    fn texel(&self, ix: i64, iy: i64, w: usize, h: usize, rx: bool, ry: bool, clamp: bool) -> [f32; 4] {
        let (w, h) = (w as i64, h as i64);
        let wrap = |i: i64, n: i64, rep: bool| -> Option<i64> {
            if rep {
                Some(i.rem_euclid(n))
            } else if (0..n).contains(&i) {
                Some(i)
            } else if clamp {
                Some(i.clamp(0, n - 1))
            } else {
                None
            }
        };
        let (Some(x), Some(y)) = (wrap(ix, w, rx), wrap(iy, h, ry)) else { return [0.0; 4] };
        let o = (y * w + x) as usize * 4;
        let p = &self.pixels[o..o + 4];
        let a = f32::from(p[3]) / 255.0;
        [f32::from(p[0]) / 255.0 * a, f32::from(p[1]) / 255.0 * a, f32::from(p[2]) / 255.0 * a, a]
    }

    #[allow(clippy::too_many_arguments)]
    fn sample(&self, u: f64, v: f64, w: usize, h: usize, rx: bool, ry: bool, smooth: bool, clamp: bool) -> [f32; 4] {
        if !smooth {
            return self.texel(floor(u) as i64, floor(v) as i64, w, h, rx, ry, clamp);
        }
        let (fu, fv) = (u - 0.5, v - 0.5);
        let (x0, y0) = (floor(fu), floor(fv));
        let (tx, ty) = ((fu - x0) as f32, (fv - y0) as f32);
        let (x0, y0) = (x0 as i64, y0 as i64);
        let a = self.texel(x0, y0, w, h, rx, ry, clamp);
        let b = self.texel(x0 + 1, y0, w, h, rx, ry, clamp);
        let c = self.texel(x0, y0 + 1, w, h, rx, ry, clamp);
        let d = self.texel(x0 + 1, y0 + 1, w, h, rx, ry, clamp);
        let mut out = [0.0; 4];
        for i in 0..4 {
            let top = a[i] + (b[i] - a[i]) * tx;
            let bot = c[i] + (d[i] - c[i]) * tx;
            out[i] = top + (bot - top) * ty;
        }
        out
    }
}

pub fn pack(c: [f32; 4]) -> u32 {
    let a = c[3];
    if a <= 0.0 {
        return 0;
    }
    let q = |v: f32| (v.clamp(0.0, 1.0) * 255.0 + 0.5) as u32;
    let un = |v: f32| (v / a).clamp(0.0, 1.0);
    q(a) << 24 | q(un(c[0])) << 16 | q(un(c[1])) << 8 | q(un(c[2]))
}

pub fn unpack(p: u32) -> [f32; 4] {
    let a = (p >> 24) as f32 / 255.0;
    [(p >> 16 & 0xFF) as f32 / 255.0 * a, (p >> 8 & 0xFF) as f32 / 255.0 * a, (p & 0xFF) as f32 / 255.0 * a, a]
}

/// globalCompositeOperation の番号 → 演算。src・dst は乗算済み
pub fn composite(s: [f32; 4], d: [f32; 4], op: u8) -> [f32; 4] {
    let (sa, da) = (s[3], d[3]);
    let pd = |fa: f32, fb: f32| [s[0] * fa + d[0] * fb, s[1] * fa + d[1] * fb, s[2] * fa + d[2] * fb, sa * fa + da * fb];
    match op {
        0 => pd(1.0, 1.0 - sa),
        1 => pd(da, 0.0),
        2 => pd(1.0 - da, 0.0),
        3 => pd(da, 1.0 - sa),
        4 => pd(1.0 - da, 1.0),
        5 => pd(0.0, sa),
        6 => pd(0.0, 1.0 - sa),
        7 => pd(1.0 - da, sa),
        8 => {
            let mut o = pd(1.0, 1.0);
            o.iter_mut().for_each(|v| *v = v.min(1.0));
            o
        }
        9 => pd(1.0, 0.0),
        10 => pd(1.0 - da, 1.0 - sa),
        26 => [0.0; 4],
        _ => blend(s, d, op),
    }
}

fn lum(c: [f32; 3]) -> f32 {
    0.3 * c[0] + 0.59 * c[1] + 0.11 * c[2]
}

fn clip_color(c: [f32; 3]) -> [f32; 3] {
    let l = lum(c);
    let n = c[0].min(c[1]).min(c[2]);
    let x = c[0].max(c[1]).max(c[2]);
    let mut o = c;
    if n < 0.0 {
        for v in &mut o {
            *v = l + (*v - l) * l / (l - n);
        }
    }
    if x > 1.0 {
        for v in &mut o {
            *v = l + (*v - l) * (1.0 - l) / (x - l);
        }
    }
    o
}

fn set_lum(c: [f32; 3], l: f32) -> [f32; 3] {
    let d = l - lum(c);
    clip_color([c[0] + d, c[1] + d, c[2] + d])
}

fn sat(c: [f32; 3]) -> f32 {
    c[0].max(c[1]).max(c[2]) - c[0].min(c[1]).min(c[2])
}

fn set_sat(c: [f32; 3], s: f32) -> [f32; 3] {
    let mut idx = [0usize, 1, 2];
    idx.sort_by(|&a, &b| c[a].partial_cmp(&c[b]).unwrap_or(core::cmp::Ordering::Equal));
    let (mn, md, mx) = (idx[0], idx[1], idx[2]);
    let mut o = [0.0; 3];
    if c[mx] > c[mn] {
        o[md] = (c[md] - c[mn]) * s / (c[mx] - c[mn]);
        o[mx] = s;
    }
    o
}

fn blend_channel(op: u8, cb: f32, cs: f32) -> f32 {
    match op {
        11 => cb * cs,
        12 => cb + cs - cb * cs,
        13 => blend_channel(18, cs, cb),
        14 => cb.min(cs),
        15 => cb.max(cs),
        16 => {
            if cb == 0.0 {
                0.0
            } else if cs >= 1.0 {
                1.0
            } else {
                (cb / (1.0 - cs)).min(1.0)
            }
        }
        17 => {
            if cb >= 1.0 {
                1.0
            } else if cs <= 0.0 {
                0.0
            } else {
                1.0 - ((1.0 - cb) / cs).min(1.0)
            }
        }
        18 => {
            if cs <= 0.5 {
                cb * 2.0 * cs
            } else {
                let t = 2.0 * cs - 1.0;
                cb + t - cb * t
            }
        }
        19 => {
            if cs <= 0.5 {
                cb - (1.0 - 2.0 * cs) * cb * (1.0 - cb)
            } else {
                let dd = if cb <= 0.25 { ((16.0 * cb - 12.0) * cb + 4.0) * cb } else { sqrt(f64::from(cb)) as f32 };
                cb + (2.0 * cs - 1.0) * (dd - cb)
            }
        }
        20 => (cb - cs).abs(),
        _ => cb + cs - 2.0 * cb * cs,
    }
}

fn blend(s: [f32; 4], d: [f32; 4], op: u8) -> [f32; 4] {
    let (sa, da) = (s[3], d[3]);
    let ra = sa + da - sa * da;
    if ra <= 0.0 {
        return [0.0; 4];
    }
    let un = |c: [f32; 4]| if c[3] > 0.0 { [c[0] / c[3], c[1] / c[3], c[2] / c[3]] } else { [0.0; 3] };
    let (cs, cb) = (un(s), un(d));
    let b = if op >= 22 {
        match op {
            22 => set_lum(set_sat(cs, sat(cb)), lum(cb)),
            23 => set_lum(set_sat(cb, sat(cs)), lum(cb)),
            24 => set_lum(cs, lum(cb)),
            _ => set_lum(cb, lum(cs)),
        }
    } else {
        [blend_channel(op, cb[0], cs[0]), blend_channel(op, cb[1], cs[1]), blend_channel(op, cb[2], cs[2])]
    };
    let mut o = [0.0; 4];
    for i in 0..3 {
        o[i] = (1.0 - da) * s[i] + (1.0 - sa) * d[i] + sa * da * b[i];
    }
    o[3] = ra;
    o
}

pub fn ceil_i(v: f64) -> i32 {
    ceil(v) as i32
}
