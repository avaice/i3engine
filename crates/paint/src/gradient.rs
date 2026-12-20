// グラデーションを画素ごとに塗る
use layout::{Gradient, GradientShape};

use crate::raster::{self, Bounds};

/// 停止点の位置の 1
const ONE: i64 = 65536;

/// 2 色を、乗算済みの sRGB で補う（t は 0〜65536）
fn mix(a: u32, b: u32, t: i64) -> u32 {
    let ch = |c: u32, s: u32| ((c >> s) & 0xFF) as i64;
    let (aa, ba) = (ch(a, 24), ch(b, 24));
    // 両端が不透明なら、除数は常に 255。負の差も 0 へ丸める。
    // 最大の積 255 * 255 * 65536 は u32 に収まる。
    if aa == 255 && ba == 255 {
        let mut out = 0xFF00_0000;
        for s in [16, 8, 0] {
            let (a, b) = ((a >> s) & 255, (b >> s) & 255);
            let delta = a.abs_diff(b) * 255 * t as u32 >> 16;
            let value = if b < a { a * 255 - delta } else { a * 255 + delta };
            out |= (value / 255) << s;
        }
        return out;
    }
    let alpha = aa + (ba - aa) * t / ONE;
    if alpha <= 0 {
        return 0;
    }
    let mut out = (alpha.min(255) as u32) << 24;
    for s in [16, 8, 0] {
        let (pa, pb) = (ch(a, s) * aa, ch(b, s) * ba);
        out |= (((pa + (pb - pa) * t / ONE) / alpha).clamp(0, 255) as u32) << s;
    }
    out
}

/// 角度（1 周 = 65536。上から時計回り）。(x, y) は中心からのずれ（y は下向き）
fn turn(x: f32, y: f32) -> i64 {
    if x == 0.0 && y == 0.0 {
        return 0;
    }
    // 上向きを 0 として時計回り: atan2(x, -y)
    let (ax, ay) = (x.abs(), y.abs());
    let (a, swap) = if ax > ay { (ay / ax, true) } else { (ax / ay, false) };
    // atan(a)（0 <= a <= 1）を 1 周に対する割合で
    let a2 = a * a;
    let at = a * (0.999_866 + a2 * (-0.330_299_5 + a2 * (0.180_141 + a2 * (-0.085_133 + a2 * 0.020_835_1))));
    let mut r = if swap { core::f32::consts::FRAC_PI_2 - at } else { at }; // 縦の軸からの角度（0〜π/2）
    if y > 0.0 {
        r = core::f32::consts::PI - r;
    }
    if x < 0.0 {
        r = 2.0 * core::f32::consts::PI - r;
    }
    (r * (ONE as f32 / (2.0 * core::f32::consts::PI))) as i64
}

/// 直角の中の角度（0〜1）。(向かいの辺, 隣の辺)
pub fn quarter((x, y): (f32, f32)) -> f32 {
    turn(x, -y) as f32 / (ONE / 4) as f32
}

/// 平方根（1/65536 まで）
pub fn root(v: f32) -> f32 {
    isqrt((v.max(0.0) as f64 * 4_294_967_296.0) as u64) as f32 / 65536.0
}

fn isqrt(v: u64) -> u64 {
    if v < 2 {
        return v;
    }
    let mut x = (v as f64).sqrt_approx();
    // ニュートン法で整える
    while x * x > v {
        x -= 1;
    }
    while (x + 1) * (x + 1) <= v {
        x += 1;
    }
    x
}

trait SqrtApprox {
    fn sqrt_approx(self) -> u64;
}

impl SqrtApprox for f64 {
    // no_std なので、指数を半分にした値から始めてニュートン法で求める
    fn sqrt_approx(self) -> u64 {
        let bits = self.to_bits();
        let mut x = f64::from_bits((bits >> 1) + (0x3FF << 51));
        for _ in 0..4 {
            x = 0.5 * (x + self / x);
        }
        x as u64
    }
}

/// at（画面の上の rect）に、clip の中だけ描く
pub fn paint(pixels: &mut [u32], width: usize, at: Bounds, clip: Bounds, g: &Gradient) {
    let area = at.and(clip);
    let stops = &g.stops;
    if area.is_empty() || stops.is_empty() {
        return;
    }
    let (first, last) = (stops[0].0 as i64, stops[stops.len() - 1].0 as i64);
    if stops.len() == 1 || (!g.repeating && first == last && stops.iter().all(|s| s.1 == stops[0].1)) {
        raster::paint(pixels, width, area, stops[if stops.len() == 1 { 0 } else { stops.len() - 1 }].1);
        return;
    }
    let period = last - first;
    // 位置 t の色。k は前に見つけた区間（近い画素は近い区間にあるので、そこから探す）
    let mut k = 0usize;
    let mut color_at = |mut t: i64| -> u32 {
        if g.repeating && period > 0 {
            t = first + (t - first).rem_euclid(period);
        }
        if t <= first {
            k = 0;
            return stops[0].1;
        }
        if t >= last {
            return stops[stops.len() - 1].1;
        }
        // stops[k].0 <= t < stops[k + 1].0 となる k
        k = k.min(stops.len() - 2);
        while k > 0 && stops[k].0 as i64 > t {
            k -= 1;
        }
        while k + 2 < stops.len() && stops[k + 1].0 as i64 <= t {
            k += 1;
        }
        let (a, b) = (stops[k], stops[k + 1]);
        let span = b.0 as i64 - a.0 as i64;
        if span <= 0 {
            return b.1;
        }
        mix(a.1, b.1, (t - a.0 as i64) * ONE / span)
    };
    // 縦の線形グラデーションは、同じ行の全画素が同じ色。
    // 除算の丸めが変わらないよう、一般の場合と同じ式で位置を求める。
    if let GradientShape::Linear { y, dx: 0, dy, .. } = g.shape {
        let dy = dy as i64;
        let len2 = dy * dy;
        for (row, screen_y) in raster::rows(pixels, width, area).zip(area.y0..) {
            let py = (screen_y - at.y0) as i64 * 64 + 32;
            let t = if len2 == 0 { last } else { (py - y as i64) * dy * ONE / len2 };
            let line = Bounds { x0: 0, y0: 0, x1: row.len() as i32, y1: 1 };
            raster::paint(row, line.x1 as usize, line, color_at(t));
        }
        return;
    }
    // 横の線形グラデーションは背景が透けないときだけ、描いた先頭行を使い回せる。
    let reuse = matches!(g.shape, GradientShape::Linear { dy: 0, .. })
        && area.y1 > area.y0 + 1 && stops.iter().all(|s| s.1 >> 24 == 255);
    let mut first_row: Option<&[u32]> = None;
    for (row, y) in raster::rows(pixels, width, area).zip(area.y0..) {
        if let Some(src) = first_row {
            row.copy_from_slice(src);
            continue;
        }
        // 画素の中心の、rect の左上からの位置（1/64 画素）
        let py = ((y - at.y0) as i64) * 64 + 32;
        for (pixel, x) in row.iter_mut().zip(area.x0..) {
            let px = ((x - at.x0) as i64) * 64 + 32;
            let t = match g.shape {
                GradientShape::Linear { x, y, dx, dy } => {
                    let len2 = dx as i64 * dx as i64 + dy as i64 * dy as i64;
                    if len2 == 0 {
                        last
                    } else {
                        ((px - x as i64) * dx as i64 + (py - y as i64) * dy as i64) * ONE / len2
                    }
                }
                GradientShape::Radial { x, y, rx, ry } => {
                    if rx <= 0 || ry <= 0 {
                        // 大きさのない形: 中身はすべて外側（最後の色）
                        last.max(ONE) + 1
                    } else {
                        let u = ((px - x as i64) * ONE / rx as i64).clamp(-(1 << 30), 1 << 30);
                        let v = ((py - y as i64) * ONE / ry as i64).clamp(-(1 << 30), 1 << 30);
                        isqrt((u * u + v * v) as u64) as i64
                    }
                }
                GradientShape::Conic { x, y, from } => {
                    (turn((px - x as i64) as f32, (py - y as i64) as f32) - from as i64).rem_euclid(ONE)
                }
            };
            let c = color_at(t);
            *pixel = match c >> 24 {
                0 => *pixel,
                255 => c & 0xFF_FFFF,
                _ => raster::blend(*pixel, c, 256),
            };
        }
        if reuse {
            first_row = Some(row);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn opaque_rounding() {
        // 差が負なら、乗算済みの色の差を 0 へ切り捨ててから 255 で割る。
        assert_eq!(mix(0xFF01_0000, 0xFF00_0100, 1), 0xFF01_0000);
        assert_eq!(mix(0xFFFF_0000, 0xFF00_FF00, ONE), 0xFF00_FF00);
        assert_eq!(mix(0xFFFF_0000, 0xFF00_FF00, ONE / 2), 0xFF7F_7F00);
    }

    #[test]
    fn clipped_axis_gradients() {
        let area = Bounds { x0: 0, y0: 0, x1: 3, y1: 3 };
        let clip = Bounds { x0: 1, y0: 1, ..area };
        let mut pixels = [0; 9];
        let mut g = Gradient {
            shape: GradientShape::Linear { x: 160, y: 0, dx: -128, dy: 0 },
            repeating: false,
            stops: alloc::vec![(0, 0xFF00_0000), (65536, 0xFFFF_FFFF)],
        };
        paint(&mut pixels, 3, area, clip, &g);
        assert_eq!(pixels, [0, 0, 0, 0, 0x7F7F7F, 0, 0, 0x7F7F7F, 0]);

        // 同じ行でも、半透明の色は背景によって結果が違う。
        g.shape = GradientShape::Linear { x: 0, y: 32, dx: 0, dy: 128 };
        g.stops[0].1 = 0x8000_0000;
        g.stops[1].1 = 0x80FF_FFFF;
        paint(&mut pixels, 3, area, clip, &g);
        assert_eq!(pixels, [0, 0, 0, 0, 0x7F7F7F, 0x404040, 0, 0xC0C0C0, 0x808080]);
    }
}
