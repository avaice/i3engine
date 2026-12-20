// border-image: 画像を 9 つに切って、枠の 8 つの場所（と fill なら中）に置く
use alloc::borrow::Cow;
use alloc::vec::Vec;

use engine::css::{BiRepeat, BiVal, Image, Len};

use crate::*;

/// 1 辺に並べる絵の数の上限
const MAX_TILES: usize = 128;

/// 切り分けの元の画像
enum Source<'a> {
    Url(&'a str),
    Gradient(u32),
}

impl<'a> Lay<'a> {
    /// 使える border-image-source か（使えるなら、通常の枠線は描かない）
    pub(crate) fn border_image_ready(&mut self, st: Style<'a>) -> bool {
        self.border_image_source(st).is_some()
    }

    // (元の画像, 画像の大きさ（画像の画素。グラデーションは None）)
    fn border_image_source(&mut self, st: Style<'a>) -> Option<(Source<'a>, Option<(f32, f32)>)> {
        let id = st.border.border_image_source;
        if id == 0 {
            return None;
        }
        match *self.styles.images(id).first()? {
            Image::Gradient(g) => Some((Source::Gradient(g), None)),
            Image::Url(u) => {
                let src = self.styles.string(u).trim();
                if src.is_empty() {
                    return None;
                }
                let i = self.m.image_intrinsic(src)?;
                match (i.width, i.height) {
                    (Some(w), Some(h)) if w > 0 && h > 0 => Some((Source::Url(src), Some((w as f32, h as f32)))),
                    _ => None,
                }
            }
            Image::None => None,
        }
    }

    /// 枠の画像を、箱 r（枠の外側）に置く。bw は枠の太さ
    pub(crate) fn border_image(&mut self, st: Style<'a>, r: [i32; 4], bw: &[i32; 4]) {
        if self.mute != 0 {
            return;
        }
        let Some((source, natural)) = self.border_image_source(st) else {
            // 大きさが読めるまで待つ
            if let Some(&Image::Url(u)) = self.styles.images(st.border.border_image_source).first() {
                let src = self.styles.string(u).trim();
                if !src.is_empty() {
                    self.image_size_needed(src, r[1], r[3]);
                }
            }
            return;
        };
        let b = st.border;
        let styles = self.styles;
        let unit = self.scale as f32;
        let big = LIM as f32;
        // 枠の画像の領域: 枠の外側から outset だけ広げる
        let outset = {
            let list = styles.border_image_list(b.border_image_outset);
            [0, 1, 2, 3].map(|i| match list.get(i) {
                Some(&BiVal::Number(n)) => (bw[i] as f32 * n as f32 / 65536.0) as i32,
                Some(&BiVal::Length(l)) => self.len(l, 0).unwrap_or(0).max(0),
                _ => 0,
            })
        };
        let area = [r[0] - outset[3], r[1] - outset[0], r[2] + outset[1] + outset[3], r[3] + outset[0] + outset[2]];
        let (aw, ah) = (area[2].max(0), area[3].max(0));
        if aw == 0 || ah == 0 {
            return;
        }
        // 画像の画素の大きさ。グラデーションは領域の大きさ
        let (iw, ih) = natural.unwrap_or((aw as f32 / unit, ah as f32 / unit));
        // 切る位置（画像の画素）。上右下左
        let slice = {
            let list = styles.border_image_list(b.border_image_slice);
            let dim = [ih, iw, ih, iw];
            [0, 1, 2, 3].map(|i| {
                let v = match list.get(i) {
                    Some(&BiVal::Number(n)) => n as f32 / 65536.0,
                    Some(&BiVal::Length(Len::Percent(p))) => p as f32 / 65536.0 * dim[i] / 100.0,
                    _ => dim[i],
                };
                v.clamp(0.0, dim[i])
            })
        };
        let fill = styles.border_image_list(b.border_image_slice).contains(&BiVal::Fill);
        // 置く太さ（レイアウトの単位）。上右下左
        let mut wd = {
            let list = styles.border_image_list(b.border_image_width);
            let base = [ah, aw, ah, aw];
            [0, 1, 2, 3].map(|i| match list.get(i) {
                None => bw[i] as f32,
                Some(&BiVal::Number(n)) => bw[i] as f32 * n as f32 / 65536.0,
                Some(&BiVal::Length(l)) => self.len(l, base[i]).unwrap_or(0).max(0) as f32,
                Some(&BiVal::Auto) => slice[i] * unit,
                Some(&BiVal::Fill) => 0.0,
            })
        };
        // 向かい合う太さの和が領域より大きければ、4 つとも同じ割合で縮める
        let mut k = 1.0f32;
        if wd[1] + wd[3] > aw as f32 {
            k = k.min(aw as f32 / (wd[1] + wd[3]));
        }
        if wd[0] + wd[2] > ah as f32 {
            k = k.min(ah as f32 / (wd[0] + wd[2]));
        }
        wd = wd.map(|v| v * k);
        let (x0, y0) = (area[0] as f32, area[1] as f32);
        let xs = [x0, x0 + wd[3], x0 + aw as f32 - wd[1], x0 + aw as f32];
        let ys = [y0, y0 + wd[0], y0 + ah as f32 - wd[2], y0 + ah as f32];
        let sxs = [0.0, slice[3], iw - slice[1], iw];
        let sys = [0.0, slice[0], ih - slice[2], ih];
        let repeat = b.border_image_repeat;
        let pixelated = crate::image::pixelated(st);
        for row in 0..3 {
            for col in 0..3 {
                if row == 1 && col == 1 && !fill {
                    continue;
                }
                let dest = [xs[col], ys[row], xs[col + 1] - xs[col], ys[row + 1] - ys[row]];
                let src = [sxs[col], sys[row], sxs[col + 1] - sxs[col], sys[row + 1] - sys[row]];
                if dest[2] <= 0.5 || dest[3] <= 0.5 || src[2] <= 0.0 || src[3] <= 0.0 || dest.iter().any(|v| v.abs() > big) {
                    continue;
                }
                // 画像の画素が、置く場所のいくつぶんか。端は太さに合わせ、中は隣の辺に合わせる
                let fx = match col {
                    1 if row != 1 => dest[3] / src[3],
                    1 => if wd[0] > 0.0 && slice[0] > 0.0 { wd[0] / slice[0] } else { dest[2] / src[2] },
                    _ => dest[2] / src[2],
                };
                let fy = match row {
                    1 if col != 1 => dest[2] / src[2],
                    1 => if wd[3] > 0.0 && slice[3] > 0.0 { wd[3] / slice[3] } else { dest[3] / src[3] },
                    _ => dest[3] / src[3],
                };
                // 端は、太さの方向にだけ伸ばし、沿う方向は縦横比を保つ
                let (fx, fy) = match (row, col) {
                    (0 | 2, 1) => (dest[3] / src[3], dest[3] / src[3]),
                    (1, 0 | 2) => (dest[2] / src[2], dest[2] / src[2]),
                    _ => (fx, fy),
                };
                let tiles_x = tiles(if col == 1 { repeat[0] } else { BiRepeat::Stretch }, dest[0], dest[2], src[2] * fx);
                let tiles_y = tiles(if row == 1 { repeat[1] } else { BiRepeat::Stretch }, dest[1], dest[3], src[3] * fy);
                for &(ty, th) in &tiles_y {
                    for &(tx, tw) in &tiles_x {
                        if tw <= 0.0 || th <= 0.0 {
                            continue;
                        }
                        // 画像全体を置く矩形と、切り抜き（置いた絵と領域の共通部分）
                        let (kx, ky) = (tw / src[2], th / src[3]);
                        let whole = [tx - src[0] * kx, ty - src[1] * ky, iw * kx, ih * ky];
                        let (cx0, cy0) = (tx.max(dest[0]), ty.max(dest[1]));
                        let (cx1, cy1) = ((tx + tw).min(dest[0] + dest[2]), (ty + th).min(dest[1] + dest[3]));
                        if cx1 <= cx0 || cy1 <= cy0 || whole.iter().any(|v| v.abs() > big) {
                            continue;
                        }
                        let w = whole.map(rnd);
                        let clip = [rnd(cx0), rnd(cy0), rnd(cx1 - cx0), rnd(cy1 - cy0)];
                        match source {
                            Source::Url(src) => {
                                let c = Self::px_rect(clip[0], clip[1], clip[2], clip[3]);
                                self.out.entries.push(Entry { top: c.y, bottom: c.y + c.h, item: Item::PushClip { rect: c } });
                                self.picture(Cow::Borrowed(src), w[0], w[1], w[2].max(1), w[3].max(1), pixelated);
                                self.out.entries.push(Entry { top: c.y, bottom: c.y + c.h, item: Item::PopClip });
                            }
                            Source::Gradient(g) => {
                                // 画像（領域の大きさ）の上のグラデーションを、切り出した部分が置き場所に写るのに合わせて作り直す
                                let Some(base) = self.gradient_of(g, aw, ah, 0, 0, st.text.color) else { continue };
                                let rect = Self::px_rect(clip[0], clip[1], clip[2], clip[3]);
                                let (fx, fy) = (kx / unit, ky / unit);
                                // 画像の座標（1/64 画素）から、rect の左上からの座標へ
                                let to = |qx: f32, qy: f32| ((qx - src[0] * unit) * fx + tx - rect.x as f32 * 64.0, (qy - src[1] * unit) * fy + ty - rect.y as f32 * 64.0);
                                let shape = match base.shape {
                                    GradientShape::Linear { x, y, dx, dy } => {
                                        let (ax, ay) = (dx as f32 / fx, dy as f32 / fy);
                                        let n = (dx as f32 * dx as f32 + dy as f32 * dy as f32).max(1e-6);
                                        // t = a · p + b（p は rect の左上から）
                                        let (ax, ay) = (ax / n, ay / n);
                                        let (px, py) = to(x as f32, y as f32);
                                        let m = (ax * ax + ay * ay).max(1e-12);
                                        let b = -(ax * px + ay * py);
                                        let (sx, sy) = (-b * ax / m, -b * ay / m);
                                        GradientShape::Linear { x: rnd(sx), y: rnd(sy), dx: rnd(ax / m), dy: rnd(ay / m) }
                                    }
                                    GradientShape::Radial { x, y, rx, ry } => {
                                        let (px, py) = to(x as f32, y as f32);
                                        GradientShape::Radial { x: rnd(px), y: rnd(py), rx: rnd(rx as f32 * fx), ry: rnd(ry as f32 * fy) }
                                    }
                                    GradientShape::Conic { x, y, from } => {
                                        let (px, py) = to(x as f32, y as f32);
                                        GradientShape::Conic { x: rnd(px), y: rnd(py), from }
                                    }
                                };
                                let gradient = crate::push_gradient(&mut self.out.gradients, &Gradient { shape, ..base });
                                self.out.entries.push(Entry { top: rect.y, bottom: rect.y + rect.h, item: Item::Gradient { rect, gradient } });
                            }
                        }
                    }
                }
            }
        }
    }
}

// 1 方向に並べる場所（始まり, 長さ）。tile は 1 枚の自然な長さ
fn tiles(mode: BiRepeat, start: f32, len: f32, tile: f32) -> Vec<(f32, f32)> {
    if !(tile > 0.0) || mode == BiRepeat::Stretch {
        return alloc::vec![(start, len)];
    }
    let mut out = Vec::new();
    match mode {
        BiRepeat::Repeat => {
            let n = (libm_ceil(len / tile) as usize).clamp(1, MAX_TILES);
            let first = start + (len - n as f32 * tile) / 2.0;
            out.extend((0..n).map(|i| (first + i as f32 * tile, tile)));
        }
        BiRepeat::Round => {
            let n = (((len / tile) + 0.5) as usize).clamp(1, MAX_TILES);
            let each = len / n as f32;
            out.extend((0..n).map(|i| (start + i as f32 * each, each)));
        }
        _ => {
            let n = ((len / tile) as usize).min(MAX_TILES);
            if n == 1 {
                out.push((start + (len - tile) / 2.0, tile));
            } else if n > 1 {
                let gap = (len - n as f32 * tile) / (n - 1) as f32;
                out.extend((0..n).map(|i| (start + i as f32 * (tile + gap), tile)));
            }
        }
    }
    out
}

fn libm_ceil(v: f32) -> f32 {
    let i = v as i64 as f32;
    if i < v { i + 1.0 } else { i }
}

// 四捨五入（no_std）
fn rnd(v: f32) -> i32 {
    (if v < 0.0 { v - 0.5 } else { v + 0.5 }) as i32
}
