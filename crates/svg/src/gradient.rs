//! グラデーションを整数の計算で塗る。tiny-skia のグラデーションは画素ごとに浮動小数点を使い、
//! Kingy（ソフトフロート）では遅い。浮動小数点は、図形ごとに 1 回、係数を作る所でだけ使う

use tiny_skia::{Mask, Point, SpreadMode, Transform};

const RAMP: usize = 512; // 色の表の細かさ
const ONE: i64 = 1 << 16; // 表を引く位置 t の 1.0（16.16 の固定小数）
const FRACTION: u32 = 32; // 画素ごとに足していく値の小数部のビット数

pub enum Shape {
    Linear { start: Point, end: Point },
    Radial { center: Point, radius: f32 }, // 焦点が中心にあるもの
}

pub struct Gradient {
    pub stops: alloc::vec::Vec<(u32, [u8; 4])>, // 位置（0〜65536、昇順）と色（R, G, B, A。乗算前）
    pub shape: Shape,
    pub ts: Transform, // グラデーションの座標 → 図形の座標
    pub mode: SpreadMode,
}

/// 0〜255 どうしの積を 255 で割る（四捨五入）
pub fn div255(value: u32) -> u32 {
    let value = value + 128;
    (value + (value >> 8)) >> 8
}

fn fixed(value: f32) -> i64 {
    (value * (1u64 << FRACTION) as f32) as i64 // 大きすぎる値は端で止まり、NaN は 0 になる
}

impl Gradient {
    /// t = 0〜1 を RAMP 等分した色の表（乗算済み。opacity は 0〜255）
    fn ramp(&self, opacity: u32) -> [[u8; 4]; RAMP] {
        let mut ramp = [[0u8; 4]; RAMP];
        let stops = &self.stops;
        let mut index = 0;
        for (step, out) in ramp.iter_mut().enumerate() {
            let t = (step as u32 * 65536) / (RAMP as u32 - 1);
            while index + 1 < stops.len() && stops[index + 1].0 <= t {
                index += 1;
            }
            let (from, color) = stops[index];
            let mut color = color;
            if t > from && index + 1 < stops.len() {
                // 乗算前の色のまま混ぜる
                let (to, next) = stops[index + 1];
                let weight = ((t - from) as u64 * 256 / (to - from) as u64) as u32;
                for channel in 0..4 {
                    color[channel] =
                        ((color[channel] as u32 * (256 - weight) + next[channel] as u32 * weight + 128) >> 8) as u8;
                }
            }
            let alpha = div255(color[3] as u32 * opacity);
            *out = [
                div255(color[0] as u32 * alpha) as u8,
                div255(color[1] as u32 * alpha) as u8,
                div255(color[2] as u32 * alpha) as u8,
                alpha as u8,
            ];
        }
        ramp
    }

    /// coverage の濃さで、(x0, y0)〜(x1, y1) の範囲の画素を塗る。pixels は乗算済みの RGBA で、幅は width。
    /// ts は図形の座標 → 画素。clip があれば、その濃さも掛ける
    #[allow(clippy::too_many_arguments)]
    pub fn shade(
        &self,
        pixels: &mut [u8],
        width: usize,
        (x0, y0, x1, y1): (usize, usize, usize, usize),
        coverage: &Mask,
        clip: Option<&Mask>,
        ts: Transform,
        opacity: u32,
    ) {
        let Some(inverse) = ts.pre_concat(self.ts).invert() else { return }; // 画素 → グラデーションの座標
        if self.stops.is_empty() || x0 >= x1 {
            return;
        }
        let ramp = self.ramp(opacity);
        // 位置を決める量は x と y の 1 次式なので、係数を固定小数にして、画素ごとには足すだけにする。
        // 線形は t そのもの、放射は中心からの向き（半径を 1 とした x と y）
        let (ax, bx, cx, ay, by, cy);
        match self.shape {
            Shape::Linear { start, end } => {
                let (dx, dy) = (end.x - start.x, end.y - start.y);
                let length = dx * dx + dy * dy;
                ax = fixed((inverse.sx * dx + inverse.ky * dy) / length);
                bx = fixed((inverse.kx * dx + inverse.sy * dy) / length);
                cx = fixed(((inverse.tx - start.x) * dx + (inverse.ty - start.y) * dy) / length);
                (ay, by, cy) = (0, 0, 0);
            }
            Shape::Radial { center, radius } => {
                ax = fixed(inverse.sx / radius);
                bx = fixed(inverse.kx / radius);
                cx = fixed((inverse.tx - center.x) / radius);
                ay = fixed(inverse.ky / radius);
                by = fixed(inverse.sy / radius);
                cy = fixed((inverse.ty - center.y) / radius);
            }
        }
        let radial = matches!(self.shape, Shape::Radial { .. });
        // 画素の中心（+0.5）での値から始める
        let at = |a: i64, b: i64, c: i64, x: usize, y: usize| {
            c.saturating_add(a.saturating_mul(2 * x as i64 + 1) / 2)
                .saturating_add(b.saturating_mul(2 * y as i64 + 1) / 2)
        };
        let shift = FRACTION - 16;
        let limit = 1i64 << 30; // 放射で 2 乗してもあふれない大きさ（半径の 16384 倍）
        let (coverage, clip) = (coverage.data(), clip.map(|clip| clip.data()));
        for y in y0..y1 {
            let (mut u, mut v) = (at(ax, bx, cx, x0, y), at(ay, by, cy, x0, y));
            let row = y * width;
            for x in x0..x1 {
                let (here_u, here_v) = (u, v);
                u = u.saturating_add(ax);
                v = v.saturating_add(ay);
                let mut cover = coverage[row + x] as u32;
                if cover == 0 {
                    continue;
                }
                if let Some(clip) = clip {
                    cover = div255(cover * clip[row + x] as u32);
                    if cover == 0 {
                        continue;
                    }
                }
                let t = if radial {
                    let (u, v) = ((here_u >> shift).clamp(-limit, limit), (here_v >> shift).clamp(-limit, limit));
                    ((u * u + v * v) as u64).isqrt() as i64
                } else {
                    here_u >> shift
                };
                let t = match self.mode {
                    SpreadMode::Pad => t.clamp(0, ONE),
                    SpreadMode::Repeat => t & (ONE - 1),
                    SpreadMode::Reflect => {
                        let folded = t & (2 * ONE - 1);
                        if folded > ONE { 2 * ONE - folded } else { folded }
                    }
                };
                let color = ramp[((t * (RAMP as i64 - 1) + ONE / 2) >> 16) as usize];
                let pixel = &mut pixels[(row + x) * 4..(row + x) * 4 + 4];
                if cover == 255 && color[3] == 255 {
                    pixel.copy_from_slice(&color);
                    continue;
                }
                let keep = 255 - div255(color[3] as u32 * cover);
                for channel in 0..4 {
                    let value = div255(color[channel] as u32 * cover) + div255(pixel[channel] as u32 * keep);
                    pixel[channel] = value.min(255) as u8;
                }
            }
        }
    }
}
