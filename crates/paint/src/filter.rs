// filter と backdrop-filter: 絵に色の行列・ぼかし・影を順に掛ける
use alloc::vec::Vec;

use layout::Filter;

use crate::raster::{self, Bounds};
use crate::round::{self, Round};
use crate::shadow::{blur_h, blur_v, windows};
use crate::warp::Pair;

/// 出来上がりの 1 画素に、どれだけ離れた画素まで効くか
pub fn reach(ops: &[Filter]) -> i32 {
    let far = |sigma: u32| sigma as i32 * 3 / 16 + 2;
    let sum: i32 = ops
        .iter()
        .map(|op| match *op {
            Filter::Color(_) => 0,
            Filter::Blur(s) => far(s),
            Filter::Shadow { dx, dy, blur, .. } => far(blur) + dx.abs().max(dy.abs()),
            // 領域の広がりは、layout が絵の範囲に入れてある
            Filter::Reference { .. } => 0,
        })
        .sum();
    sum.min(2000)
}

// 1 色の面をぼかす（sigma は 1/16 px）
fn blur(plane: &mut Vec<u8>, spare: &mut Vec<u8>, sums: &mut Vec<u32>, w: usize, h: usize, sigma: u32) {
    for (l, r) in windows(sigma * 2) {
        blur_h(plane, spare, w, l, r, false);
        core::mem::swap(plane, spare);
        blur_v(plane, spare, w, h, l, r, sums, false);
        core::mem::swap(plane, spare);
    }
}

fn byte(v: f32) -> u8 {
    (v * 255.0 + 0.5).clamp(0.0, 255.0) as u8
}

// 面は r g b（乗算済み）と a。opaque なら a はどこも 255（外側も同じとみなして、ぼかさない）
fn run(planes: &mut [Vec<u8>; 4], w: usize, h: usize, ops: &[Filter], text: &str, origin: (i32, i32), mut opaque: bool) {
    let mut spare = alloc::vec![0u8; w * h];
    let mut sums = Vec::new();
    for op in ops {
        opaque &= matches!(op, Filter::Blur(_));
        match *op {
            Filter::Blur(sigma) => {
                for p in planes.iter_mut().take(if opaque { 3 } else { 4 }) {
                    blur(p, &mut spare, &mut sums, w, h, sigma);
                }
            }
            Filter::Color(m) => {
                let mut last = ([0u8; 4], [0u8; 4]);
                for i in 0..w * h {
                    let c = [planes[0][i], planes[1][i], planes[2][i], planes[3][i]];
                    if c != last.0 {
                        let a = c[3] as f32 / 255.0;
                        let k = if c[3] == 0 { 0.0 } else { 1.0 / c[3] as f32 };
                        let v = [c[0] as f32 * k, c[1] as f32 * k, c[2] as f32 * k, a];
                        let row = |r: usize| (m[r * 5] * v[0] + m[r * 5 + 1] * v[1] + m[r * 5 + 2] * v[2] + m[r * 5 + 3] * v[3] + m[r * 5 + 4]).clamp(0.0, 1.0);
                        let a = row(3);
                        last = (c, [byte(row(0) * a), byte(row(1) * a), byte(row(2) * a), byte(a)]);
                    }
                    for (p, v) in planes.iter_mut().zip(last.1) {
                        p[i] = v;
                    }
                }
            }
            Filter::Reference { start, len, bbox, k } => {
                let Some((id, doc)) = text.get(start as usize..(start + len) as usize).and_then(|t| t.split_once('\n')) else { continue };
                // 面は r g b a が別々。交互の並びにして、掛けて戻す
                let mut rgba = Vec::with_capacity(w * h * 4);
                for i in 0..w * h {
                    rgba.extend([planes[0][i], planes[1][i], planes[2][i], planes[3][i]]);
                }
                let bbox = [bbox[0] - origin.0 as f32, bbox[1] - origin.1 as f32, bbox[2], bbox[3]];
                if svg::apply_filter(doc, id, &mut rgba, w as u32, h as u32, bbox, k) {
                    for (i, px) in rgba.chunks_exact(4).enumerate() {
                        for (p, &v) in planes.iter_mut().zip(px) {
                            p[i] = v;
                        }
                    }
                }
            }
            Filter::Shadow { dx, dy, blur: sigma, color } => {
                let mut mask = alloc::vec![0u8; w * h];
                for y in 0..h as i32 {
                    let from = y - dy;
                    if from < 0 || from >= h as i32 {
                        continue;
                    }
                    for x in 0..w as i32 {
                        if x - dx >= 0 && x - dx < w as i32 {
                            mask[y as usize * w + x as usize] = planes[3][from as usize * w + (x - dx) as usize];
                        }
                    }
                }
                blur(&mut mask, &mut spare, &mut sums, w, h, sigma);
                let ca = color >> 24;
                let rgb = [(color >> 16) & 255, (color >> 8) & 255, color & 255];
                for i in 0..w * h {
                    let a = (mask[i] as u32 * ca + 127) / 255;
                    let keep = 255 - planes[3][i] as u32;
                    if a == 0 || keep == 0 {
                        continue;
                    }
                    for (p, c) in planes.iter_mut().zip(rgb.into_iter().chain([255])) {
                        p[i] = (p[i] as u32 + (c * a * keep + 32512) / 65025).min(255) as u8;
                    }
                }
            }
        }
    }
}

/// 黒地と白地に描いた絵に掛ける
pub fn apply(pair: &mut Pair, w: usize, h: usize, ops: &[Filter], text: &str, origin: (i32, i32)) {
    if ops.is_empty() || w == 0 || h == 0 {
        return;
    }
    let ch = |c: u32, s: u32| (c >> s) & 255;
    let mut planes: [Vec<u8>; 4] = core::array::from_fn(|_| Vec::with_capacity(w * h));
    for (&b, &v) in pair.black.iter().zip(&pair.white) {
        let diff = [16, 8, 0].map(|s| ch(v, s) as i32 - ch(b, s) as i32).iter().sum::<i32>() / 3;
        for (p, s) in planes.iter_mut().zip([16, 8, 0]) {
            p.push(ch(b, s) as u8);
        }
        planes[3].push((255 - diff).clamp(0, 255) as u8);
    }
    run(&mut planes, w, h, ops, text, origin, false);
    for i in 0..w * h {
        let a = planes[3][i] as u32;
        let c = [0, 1, 2].map(|k| (planes[k][i] as u32).min(a));
        let pack = |add: u32| (c[0] + add) << 16 | (c[1] + add) << 8 | (c[2] + add);
        (pair.black[i], pair.white[i]) = (pack(0), pack(255 - a));
    }
}

/// すでに描いた画素の area に掛けて、形 round の中にだけ描き直す
pub fn backdrop(pixels: &mut [u32], width: usize, area: Bounds, ops: &[Filter], round: &Round) {
    if area.is_empty() || ops.is_empty() {
        return;
    }
    let (w, h) = ((area.x1 - area.x0) as usize, (area.y1 - area.y0) as usize);
    let f = shrink(ops);
    let small: Vec<Filter> = ops.iter().map(|op| if let Filter::Blur(sigma) = *op { Filter::Blur(sigma / f as u32) } else { *op }).collect();
    let (sw, sh) = (w.div_ceil(f), h.div_ceil(f));
    // ぼかしが端で暗くならないように、端の画素を外へ延ばす
    let m = reach(&small).min(400) as usize + (f > 1) as usize;
    let (bw, bh) = (sw + 2 * m, sh + 2 * m);
    let mut under = Vec::with_capacity(w * h);
    raster::save(pixels, width, area, &mut under);
    if under.len() != w * h {
        return;
    }
    let tiny = if f > 1 { average(&under, w, h, f) } else { Vec::new() };
    let source = if f > 1 { &tiny } else { &under };
    let mut planes: [Vec<u8>; 4] = core::array::from_fn(|_| Vec::with_capacity(bw * bh));
    for y in 0..bh {
        let row = &source[y.saturating_sub(m).min(sh - 1) * sw..][..sw];
        for (p, s) in planes.iter_mut().zip([16, 8, 0]) {
            let c = |v: u32| (v >> s) as u8;
            p.resize(p.len() + m, c(row[0]));
            p.extend(row.iter().map(|&v| c(v)));
            p.resize(p.len() + m, c(row[sw - 1]));
        }
    }
    planes[3].resize(bw * bh, 255);
    run(&mut planes, bw, bh, &small, "", (0, 0), true);
    let mut saved = Vec::new();
    round::save(pixels, width, round, area, &mut saved);
    let mut lines: [Vec<u8>; 4] = core::array::from_fn(|_| alloc::vec![0u8; w]);
    let mut mixed = Vec::new();
    for (y, row) in raster::rows(pixels, width, area).enumerate() {
        for (line, plane) in lines.iter_mut().zip(&planes) {
            if f > 1 {
                enlarge(plane, bw, m, f, y, &mut mixed, line);
            } else {
                line.copy_from_slice(&plane[(y + m) * bw + m..][..w]);
            }
        }
        for (x, (t, &old)) in row.iter_mut().zip(&under[y * w..]).enumerate() {
            let keep = 255 - lines[3][x] as u32;
            let at = |p: usize, s: u32| (lines[p][x] as u32 + (((old >> s) & 255) * keep + 127) / 255).min(255) << s;
            *t = at(0, 16) | at(1, 8) | at(2, 0);
        }
    }
    round::restore(pixels, width, round, area, &saved);
}

// 大きなぼかしは、縮めた絵に掛けてから広げても見た目が変わらない。縮める倍率（縮めないなら 1）
fn shrink(ops: &[Filter]) -> usize {
    let mut least = u32::MAX;
    for op in ops {
        match *op {
            Filter::Blur(sigma) => least = least.min(sigma / 16),
            Filter::Color(_) => {}
            _ => return 1,
        }
    }
    match least {
        u32::MAX | 0..6 => 1,
        6..12 => 2,
        12..24 => 4,
        _ => 8,
    }
}

// f×f 画素ずつの平均
fn average(pixels: &[u32], w: usize, h: usize, f: usize) -> Vec<u32> {
    let sw = w.div_ceil(f);
    let mut out = Vec::with_capacity(sw * h.div_ceil(f));
    let mut sums = alloc::vec![[0u32; 3]; sw];
    for rows in pixels.chunks(w * f) {
        sums.fill([0; 3]);
        for row in rows.chunks_exact(w) {
            for (sum, cell) in sums.iter_mut().zip(row.chunks(f)) {
                for &p in cell {
                    sum[0] += (p >> 16) & 255;
                    sum[1] += (p >> 8) & 255;
                    sum[2] += p & 255;
                }
            }
        }
        let tall = rows.len() / w;
        out.extend(sums.iter().enumerate().map(|(x, sum)| {
            let n = (tall * f.min(w - x * f)) as u32;
            let c = sum.map(|v| (v + n / 2) / n);
            c[0] << 16 | c[1] << 8 | c[2]
        }));
    }
    out
}

// 縮めた面（1 行 bw、外側に m ずつの余白）から、元の大きさの y 行目を、間をつないで作る
fn enlarge(plane: &[u8], bw: usize, m: usize, f: usize, y: usize, mixed: &mut Vec<u16>, out: &mut [u8]) {
    // 画素の中心を合わせる。(手前の位置, 次の割合 / 2f)
    let place = |v: usize| {
        let p = 2 * v + 1 + (2 * m - 1) * f;
        (p / (2 * f), (p % (2 * f)) as u32)
    };
    let unit = 2 * f as u32;
    let (top, down) = place(y);
    let (a, b) = (&plane[top * bw..][..bw], &plane[(top + 1) * bw..][..bw]);
    mixed.clear();
    mixed.extend(a.iter().zip(b).map(|(&a, &b)| (a as u32 * (unit - down) + b as u32 * down) as u16));
    for (x, o) in out.iter_mut().enumerate() {
        let (left, right) = place(x);
        let v = mixed[left] as u32 * (unit - right) + mixed[left + 1] as u32 * right;
        *o = ((v + unit * unit / 2) / (unit * unit)) as u8;
    }
}
