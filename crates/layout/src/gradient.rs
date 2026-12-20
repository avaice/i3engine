// グラデーション（CSS Images 3・4）: 計算値を、置く大きさに合わせて形と停止点の位置にする
use alloc::vec::Vec;

use engine::css::{Color, GradientLine, GradientPart, Len, RadialSize};

use crate::xform::{cos_deg, sin_deg, sqrt};
use crate::*;

/// 停止点の位置の 1（形の線の長さ）
const ONE: i64 = 65536;
/// 中間点の曲線を、停止点いくつで表すか
const HINT_STEPS: i32 = 8;
// 色空間を指定した停止点の間を、いくつに分けるか
const MIX_STEPS: i32 = 24;

fn round(v: f32) -> i32 {
    (if v < 0.0 { v - 0.5 } else { v + 0.5 }) as i32
}

/// 2 を底とする対数（x > 0）
fn log2(x: f32) -> f32 {
    let bits = x.to_bits();
    let e = ((bits >> 23) & 0xFF) as i32 - 127;
    let m = f32::from_bits((bits & 0x007F_FFFF) | 0x3F80_0000); // 1 <= m < 2
    // log2(m) = ln(m) / ln 2、ln(m) = 2 atanh((m - 1) / (m + 1))
    let t = (m - 1.0) / (m + 1.0);
    let t2 = t * t;
    let ln = 2.0 * t * (1.0 + t2 * (1.0 / 3.0 + t2 * (1.0 / 5.0 + t2 * (1.0 / 7.0 + t2 / 9.0))));
    e as f32 + ln * core::f32::consts::LOG2_E
}

/// 2 の x 乗
fn exp2(x: f32) -> f32 {
    let x = x.clamp(-126.0, 126.0);
    let i = if x < 0.0 { x as i32 - 1 } else { x as i32 };
    let f = (x - i as f32) * core::f32::consts::LN_2; // e^f、0 <= f < ln 2
    let ef = 1.0 + f * (1.0 + f / 2.0 * (1.0 + f / 3.0 * (1.0 + f / 4.0 * (1.0 + f / 5.0 * (1.0 + f / 6.0)))));
    f32::from_bits(((i + 127) as u32) << 23) * ef
}

/// 2 色を、乗算済みの sRGB で補う（t は 0〜65536）
pub(crate) fn mix(a: u32, b: u32, t: i64) -> u32 {
    let ch = |c: u32, s: u32| ((c >> s) & 0xFF) as i64;
    let (aa, ba) = (ch(a, 24), ch(b, 24));
    let alpha = aa + (ba - aa) * t / ONE;
    let mut out = (alpha.clamp(0, 255) as u32) << 24;
    if alpha <= 0 {
        return 0;
    }
    for s in [16, 8, 0] {
        let (pa, pb) = (ch(a, s) * aa, ch(b, s) * ba);
        let p = pa + (pb - pa) * t / ONE;
        out |= ((p / alpha).clamp(0, 255) as u32) << s;
    }
    out
}

impl<'a> Lay<'a> {
    /// グラデーションを、大きさ (w, h)（1/64 画素）の箱に合わせる。(ox, oy) は形をずらす量（箱の左上から rect の左上まで）
    #[inline(never)]
    pub(crate) fn gradient_of(&self, id: u32, w: i32, h: i32, ox: i32, oy: i32, color: Color) -> Option<Gradient> {
        let parts = self.styles.gradient(id);
        let (head, rest) = parts.split_first()?;
        let (wf, hf) = (w as f32, h as f32);
        let at = |p: [Len; 2]| (self.len(p[0], w).unwrap_or(w / 2), self.len(p[1], h).unwrap_or(h / 2));
        // 形と、停止点の位置の基準になる長さ（形の線の長さ）
        let (shape, repeating, length, conic) = match *head {
            GradientPart::Linear { line, repeating } => {
                let (dx, dy) = match line {
                    // 90 度の倍数は、誤差のない向き
                    GradientLine::Angle(deg) if deg % (90 << 16) == 0 => match (deg / (90 << 16)).rem_euclid(4) {
                        0 => (0.0, -1.0),
                        1 => (1.0, 0.0),
                        2 => (0.0, 1.0),
                        _ => (-1.0, 0.0),
                    },
                    GradientLine::Angle(deg) => {
                        let d = deg as f32 / 65536.0;
                        (sin_deg(d), -cos_deg(d))
                    }
                    // 隣り合う 2 つの角を結ぶ線に直交する向き
                    GradientLine::Corner(x, y) => {
                        let (vx, vy) = (x as f32 * hf, y as f32 * wf);
                        let n = sqrt(vx * vx + vy * vy);
                        if n == 0.0 { (0.0, 1.0) } else { (vx / n, vy / n) }
                    }
                };
                let len = (wf * dx).abs() + (hf * dy).abs();
                let (sx, sy) = (wf / 2.0 - dx * len / 2.0, hf / 2.0 - dy * len / 2.0);
                let shape = GradientShape::Linear { x: round(sx) + ox, y: round(sy) + oy, dx: round(dx * len), dy: round(dy * len) };
                (shape, repeating, round(len), false)
            }
            GradientPart::Radial { circle, size, at: pos, repeating } => {
                let (cx, cy) = at(pos);
                let (sx0, sx1) = ((cx as i64).abs(), (w as i64 - cx as i64).abs());
                let (sy0, sy1) = ((cy as i64).abs(), (h as i64 - cy as i64).abs());
                let (near_x, far_x, near_y, far_y) = (sx0.min(sx1), sx0.max(sx1), sy0.min(sy1), sy0.max(sy1));
                let hyp = |x: i64, y: i64| sqrt(x as f32 * x as f32 + y as f32 * y as f32);
                let (rx, ry) = match size {
                    RadialSize::Len([a, b]) => {
                        let rx = self.len(a, w)?;
                        let ry = if circle { rx } else { self.len(b, h)? };
                        (rx as f32, ry as f32)
                    }
                    RadialSize::ClosestSide if circle => (near_x.min(near_y) as f32, near_x.min(near_y) as f32),
                    RadialSize::FarthestSide if circle => (far_x.max(far_y) as f32, far_x.max(far_y) as f32),
                    RadialSize::ClosestSide => (near_x as f32, near_y as f32),
                    RadialSize::FarthestSide => (far_x as f32, far_y as f32),
                    RadialSize::ClosestCorner | RadialSize::FarthestCorner => {
                        let far = size == RadialSize::FarthestCorner;
                        // いちばん近い（遠い）角
                        let corners = [(sx0, sy0), (sx1, sy0), (sx0, sy1), (sx1, sy1)];
                        let pick = |best: (i64, i64), c: (i64, i64)| {
                            let (d, b) = (c.0 * c.0 + c.1 * c.1, best.0 * best.0 + best.1 * best.1);
                            if (d > b) == far && d != b { c } else { best }
                        };
                        let (kx, ky) = corners[1..].iter().fold(corners[0], |b, &c| pick(b, c));
                        if circle {
                            let r = hyp(kx, ky);
                            (r, r)
                        } else {
                            // closest-side（farthest-side）と同じ縦横比で、角を通る楕円
                            let (ax, ay) = if far { (far_x, far_y) } else { (near_x, near_y) };
                            if ax == 0 || ay == 0 {
                                (0.0, 0.0)
                            } else {
                                let ratio = ax as f32 / ay as f32;
                                let rx = hyp(kx, (ky as f32 * ratio) as i64);
                                (rx, rx / ratio)
                            }
                        }
                    }
                };
                let shape = GradientShape::Radial { x: cx + ox, y: cy + oy, rx: round(rx), ry: round(ry) };
                (shape, repeating, round(rx), false)
            }
            GradientPart::Conic { from, at: pos, repeating } => {
                let (cx, cy) = at(pos);
                let from = (from as i64 * ONE / (360 << 16)) as i32;
                (GradientShape::Conic { x: cx + ox, y: cy + oy, from }, repeating, 0, true)
            }
            _ => return None,
        };
        let pos = |l: Len| -> Option<i64> {
            if conic {
                return match l {
                    Len::Percent(p) => Some(p as i64 * ONE / (100 << 16)),
                    _ => None,
                };
            }
            match l {
                Len::Percent(p) => Some(p as i64 * ONE / (100 << 16)),
                _ if length <= 0 => Some(0),
                _ => self.len(l, length).map(|v| v as i64 * ONE / length as i64),
            }
        };
        // 停止点の補正（CSS Images 3 §3.4.3）: 位置のない最初と最後は 0% と 100%、前より小さい位置は前に合わせ、
        // 位置のないものは前後の間に等分に置く
        let mut stops: Vec<(Option<i64>, u32)> = Vec::new();
        let mut hints: Vec<(usize, i64)> = Vec::new(); // (この停止点の前, 位置)
        let mut how = None;
        for p in rest {
            match *p {
                GradientPart::Stop { color: c, current, at } => {
                    let c = argb(if current { color } else { c });
                    stops.push((at.and_then(pos), c));
                }
                GradientPart::Hint(l) => hints.push((stops.len(), pos(l)?)),
                GradientPart::In(m) => how = Some(m),
                _ => return None,
            }
        }
        let n = stops.len();
        if n == 0 {
            return None;
        }
        if stops[0].0.is_none() {
            stops[0].0 = Some(0);
        }
        if stops[n - 1].0.is_none() {
            stops[n - 1].0 = Some(ONE);
        }
        let mut max = i64::MIN;
        for s in stops.iter_mut() {
            if let Some(p) = s.0.as_mut() {
                *p = (*p).max(max);
                max = *p;
            }
        }
        let mut i = 0;
        while i < n {
            if stops[i].0.is_some() {
                i += 1;
                continue;
            }
            let start = i - 1;
            let mut end = i;
            while stops[end].0.is_none() {
                end += 1;
            }
            let (a, b) = (stops[start].0.unwrap_or(0), stops[end].0.unwrap_or(0));
            for k in i..end {
                stops[k].0 = Some(a + (b - a) * (k - start) as i64 / (end - start) as i64);
            }
            i = end;
        }
        let blend = |a: u32, b: u32, t: f32| match how {
            Some(m) => argb(m.mix(Color(a.rotate_left(8)), Color(b.rotate_left(8)), t)),
            None => mix(a, b, (t * ONE as f32) as i64),
        };
        let lim = 1i64 << 30;
        let mut out: Vec<(i32, u32)> = Vec::with_capacity(n + hints.len() * HINT_STEPS as usize);
        for (k, &(p, c)) in stops.iter().enumerate() {
            let p = p.unwrap_or(0).clamp(-lim, lim);
            // 前の停止点との間の中間点: 色の重みは、中間点の割合 h で t^(log 0.5 / log h)
            if k > 0
                && let Some(&(_, hp)) = hints.iter().find(|h| h.0 == k)
            {
                let (pp, pc) = (out.last().map_or(0, |s| s.0 as i64), out.last().map_or(c, |s| s.1));
                let span = p - pp;
                let hp = hp.clamp(-lim, lim);
                if span > 0 {
                    let h = ((hp - pp) as f32 / span as f32).clamp(0.0, 1.0);
                    if h <= 0.0 {
                        out.push((pp as i32, c));
                    } else if h >= 1.0 {
                        out.push((p as i32, pc));
                    } else if (h - 0.5).abs() > 1e-4 {
                        let e = -1.0 / log2(h);
                        for s in 1..HINT_STEPS {
                            let t = s as f32 / HINT_STEPS as f32;
                            let wgt = exp2(e * log2(t));
                            out.push(((pp + (span as f32 * t) as i64) as i32, blend(pc, c, wgt)));
                        }
                    }
                }
            } else if how.is_some()
                && let Some(&(pp, pc)) = out.last()
                && pc != c
                && p > pp as i64
            {
                // sRGB のまっすぐな混ぜ方をつないで近づける。色の変わり方が急な両端に多く置く（色相のある空間は折れ目が等間隔なので等分）
                for s in 1..MIX_STEPS {
                    let t = s as f32 / MIX_STEPS as f32;
                    let t = if how.is_some_and(|m| m.polar()) { t } else { t * t * (3.0 - 2.0 * t) };
                    out.push((pp + ((p - pp as i64) as f32 * t) as i32, blend(pc, c, t)));
                }
            }
            out.push((p as i32, c));
        }
        // 繰り返しで、最初と最後が同じ位置なら、その平均の色 1 つ
        if repeating && out.len() > 1 && out[0].0 >= out[out.len() - 1].0 {
            let total = out.len() as i64;
            let avg = |s: u32| out.iter().map(|o| ((o.1 >> s) & 0xFF) as i64).sum::<i64>() / total;
            let c = (avg(24) as u32) << 24 | (avg(16) as u32) << 16 | (avg(8) as u32) << 8 | avg(0) as u32;
            out = alloc::vec![(0, c)];
        }
        Some(Gradient { shape, repeating, stops: out })
    }
}
