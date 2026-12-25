// 長方形の塗りと、画面の中身の上下の移動
use layout::Rect;

/// 画素の範囲（x1 と y1 は含まない）
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Bounds {
    pub x0: i32,
    pub y0: i32,
    pub x1: i32,
    pub y1: i32,
}

impl Bounds {
    pub const ALL: Bounds = Bounds { x0: i32::MIN, y0: i32::MIN, x1: i32::MAX, y1: i32::MAX };

    pub fn of(rect: Rect) -> Bounds {
        Bounds {
            x0: rect.x,
            y0: rect.y,
            x1: rect.x.saturating_add(rect.w.max(0)),
            y1: rect.y.saturating_add(rect.h.max(0)),
        }
    }

    pub fn rect(self) -> Rect {
        Rect { x: self.x0, y: self.y0, w: self.x1.saturating_sub(self.x0), h: self.y1.saturating_sub(self.y0) }
    }

    pub fn is_empty(self) -> bool {
        self.x0 >= self.x1 || self.y0 >= self.y1
    }

    pub fn and(self, other: Bounds) -> Bounds {
        Bounds {
            x0: self.x0.max(other.x0),
            y0: self.y0.max(other.y0),
            x1: self.x1.min(other.x1),
            y1: self.y1.min(other.y1),
        }
    }

    // 両方を囲む範囲
    pub fn around(self, other: Bounds) -> Bounds {
        Bounds {
            x0: self.x0.min(other.x0),
            y0: self.y0.min(other.y0),
            x1: self.x1.max(other.x1),
            y1: self.y1.max(other.y1),
        }
    }

    pub fn grown(self, by: i32) -> Bounds {
        Bounds {
            x0: self.x0.saturating_sub(by),
            y0: self.y0.saturating_sub(by),
            x1: self.x1.saturating_add(by),
            y1: self.y1.saturating_add(by),
        }
    }

    // (dx, dy) だけ動かして、within からはみ出た分を切り落とす
    pub fn moved(self, dx: i64, dy: i64, within: Bounds) -> Bounds {
        let fit = |at: i32, by: i64, low: i32, high: i32| (at as i64 + by).max(low as i64).min(high as i64) as i32;
        Bounds {
            x0: fit(self.x0, dx, within.x0, within.x1),
            y0: fit(self.y0, dy, within.y0, within.y1),
            x1: fit(self.x1, dx, within.x0, within.x1),
            y1: fit(self.y1, dy, within.y0, within.y1),
        }
    }
}

// 画面に収まっている範囲の、1行ずつ
pub fn rows(pixels: &mut [u32], width: usize, at: Bounds) -> impl Iterator<Item = &mut [u32]> {
    let fits = !at.is_empty() && at.x0 >= 0 && at.y0 >= 0 && at.x1 as usize <= width;
    let (x0, x1) = if fits { (at.x0 as usize, at.x1 as usize) } else { (0, 0) };
    let (y0, y1) = if fits { (at.y0 as usize, at.y1 as usize) } else { (0, 0) };
    let from = y0.saturating_mul(width).min(pixels.len());
    pixels[from..].chunks_exact_mut(width.max(1)).take(y1 - y0).map(move |row| &mut row[x0..x1])
}

/// color（0x00RRGGBB）で塗る
pub fn fill(pixels: &mut [u32], width: usize, at: Bounds, color: u32) {
    for row in rows(pixels, width, at) {
        row.fill(color);
    }
}

// 赤と青を1つの掛け算で混ぜるための並び
const RED_BLUE: u32 = 0xFF_00FF;
const GREEN: u32 = 0x00_FF00;

/// color（0xAARRGGBB）を重ねる。半透明なら下の色と混ぜる
pub fn paint(pixels: &mut [u32], width: usize, at: Bounds, color: u32) {
    let alpha = color >> 24;
    match alpha {
        0 => {}
        255 => fill(pixels, width, at, color & 0xFF_FFFF),
        _ => {
            let weight = alpha + (alpha >> 7); // 0〜256
            let rest = 256 - weight;
            // 0x80 は四捨五入のため。足しても 8bit ずつの枠からあふれない
            let red_blue = (color & RED_BLUE) * weight + 0x80_0080;
            let green = (color & GREEN) * weight + 0x00_8000;
            for row in rows(pixels, width, at) {
                for pixel in row {
                    let under = *pixel;
                    *pixel = ((red_blue + (under & RED_BLUE) * rest) >> 8 & RED_BLUE)
                        | ((green + (under & GREEN) * rest) >> 8 & GREEN);
                }
            }
        }
    }
}

/// color の不透明度に cover（0〜256）を掛けて、under に重ねた色
pub fn blend(under: u32, color: u32, cover: i32) -> u32 {
    let alpha = ((color >> 24) * cover.clamp(0, 256) as u32 + 128) >> 8;
    let weight = alpha + (alpha >> 7);
    let rest = 256 - weight;
    let red_blue = (color & RED_BLUE) * weight + 0x80_0080;
    let green = (color & GREEN) * weight + 0x00_8000;
    ((red_blue + (under & RED_BLUE) * rest) >> 8 & RED_BLUE) | ((green + (under & GREEN) * rest) >> 8 & GREEN)
}

/// color（0xAARRGGBB）を under（0x00RRGGBB）に重ねた色
pub fn over(color: u32, under: u32) -> u32 {
    let mut pixel = [under & 0xFF_FFFF];
    paint(&mut pixel, 1, Bounds { x0: 0, y0: 0, x1: 1, y1: 1 }, color);
    pixel[0]
}

/// area の中身を、左へ by.0、上へ by.1（負なら逆へ）ずらす。どちらかは 0。空いた所は元のまま残る
pub fn shift(pixels: &mut [u32], width: usize, area: Bounds, (across, by): (i32, i32)) {
    let fits = !area.is_empty() && area.x0 >= 0 && area.y0 >= 0 && area.x1 as usize <= width;
    let rows = (area.y1 as i64 - area.y0 as i64) - (by as i64).abs();
    if !fits || rows <= 0 || (across, by) == (0, 0) || (area.y1 as usize).saturating_mul(width) > pixels.len() {
        return;
    }
    let (x0, x1, y0) = (area.x0 as usize, area.x1 as usize, area.y0 as usize);
    if across != 0 {
        let step = across.unsigned_abs() as usize;
        if step < x1 - x0 {
            for y in y0..area.y1 as usize {
                let (from, to) = if across > 0 { (x0 + step, x0) } else { (x0, x0 + step) };
                pixels.copy_within(y * width + from..y * width + from + (x1 - x0 - step), y * width + to);
            }
        }
        return;
    }
    let (rows, step) = (rows as usize, by.unsigned_abs() as usize);
    if x0 == 0 && x1 == width {
        // 幅いっぱいなら、まとめて1回で動かす
        let (from, to) = if by > 0 { (y0 + step, y0) } else { (y0, y0 + step) };
        pixels.copy_within(from * width..(from + rows) * width, to * width);
        return;
    }
    for i in 0..rows {
        // 読む行を上書きしない順に進む
        let (from, to) = if by > 0 { (y0 + step + i, y0 + i) } else { (y0 + rows - 1 - i, y0 + rows - 1 - i + step) };
        pixels.copy_within(from * width + x0..from * width + x1, to * width + x0);
    }
}

/// at の画素を saved に写す（行ごとに続けて）。範囲が画面に収まらなければ何も写さない
pub fn save(pixels: &[u32], width: usize, at: Bounds, saved: &mut alloc::vec::Vec<u32>) {
    if at.is_empty() || at.x0 < 0 || at.y0 < 0 || at.x1 as usize > width {
        return;
    }
    for y in at.y0 as usize..at.y1 as usize {
        let from = y * width;
        match pixels.get(from + at.x0 as usize..from + at.x1 as usize) {
            Some(row) => saved.extend_from_slice(row),
            None => return,
        }
    }
}

/// at の画素（緑が字の濃さ 0〜255）を、濃さの分だけ over から under へ混ぜた色にする
pub fn keep(pixels: &mut [u32], width: usize, at: Bounds, under: &[u32], over: &[u32]) {
    if at.is_empty() || at.x0 < 0 || at.y0 < 0 || at.x1 as usize > width {
        return;
    }
    let n = (at.x1 - at.x0) as usize;
    for (i, y) in (at.y0 as usize..at.y1 as usize).enumerate() {
        let from = y * width + at.x0 as usize;
        let (Some(row), Some(u), Some(o)) = (pixels.get_mut(from..from + n), under.get(i * n..(i + 1) * n), over.get(i * n..(i + 1) * n)) else { return };
        for ((p, &u), &o) in row.iter_mut().zip(u).zip(o) {
            let w = (*p >> 8 & 0xFF) as i32;
            let w = w + (w >> 7);
            let mixed = |s: u32| {
                let (a, b) = ((u >> s & 0xFF) as i32, (o >> s & 0xFF) as i32);
                (a + ((b - a) * w + 128 >> 8)) as u32 & 0xFF
            };
            *p = mixed(16) << 16 | mixed(8) << 8 | mixed(0);
        }
    }
}

/// save した画素 saved と今の画素を、alpha（0〜255）の割合で混ぜる（今の側が alpha）
pub fn mix(pixels: &mut [u32], width: usize, at: Bounds, saved: &[u32], alpha: u32) {
    if at.is_empty() || at.x0 < 0 || at.y0 < 0 || at.x1 as usize > width {
        return;
    }
    let weight = alpha + (alpha >> 7);
    let rest = 256 - weight;
    let n = (at.x1 - at.x0) as usize;
    for (i, y) in (at.y0 as usize..at.y1 as usize).enumerate() {
        let from = y * width + at.x0 as usize;
        let (Some(row), Some(old)) = (pixels.get_mut(from..from + n), saved.get(i * n..(i + 1) * n)) else { return };
        for (p, &o) in row.iter_mut().zip(old) {
            let red_blue = ((*p & RED_BLUE) * weight + (o & RED_BLUE) * rest + 0x80_0080) >> 8 & RED_BLUE;
            let green = ((*p & GREEN) * weight + (o & GREEN) * rest + 0x00_8000) >> 8 & GREEN;
            *p = red_blue | green;
        }
    }
}
