// 輪郭を、濃さ 0〜255 の絵にする。2 次ベジェを折れ線にして、縦に細かく切った走査線ごとに nonzero で塗る
use alloc::vec::Vec;

use crate::cff::Seg;
use crate::sfnt::Contours;

const SUB: i32 = 16; // 1 画素の縦を切る数
const FRAC: i64 = 256; // 位置の単位（1/256 px）
const MAX_EDGES: usize = 20_000; // 辺がこれより多い字は作らない
const MAX_PIXELS: usize = 1 << 20; // これより大きな絵は作らない

/// 字の絵。画素 (i, j) は、ペンの位置 (x, 基線の y) から (x + left + i, y - top + j) に置く
pub struct Coverage {
    pub left: i32,
    pub top: i32,
    pub width: usize,
    pub height: usize,
    pub data: Vec<u8>,
}

#[derive(Clone, Copy)]
struct Edge {
    x0: i64,
    y0: i64,
    x1: i64,
    y1: i64,
}

fn isqrt(n: i64) -> i64 {
    let (mut lo, mut hi) = (0i64, 1 << 20);
    while lo < hi {
        let mid = (lo + hi + 1) / 2;
        if mid * mid <= n { lo = mid } else { hi = mid - 1 }
    }
    lo
}

struct Path {
    edges: Vec<Edge>,
    pen: (i64, i64),
}

impl Path {
    fn line(&mut self, to: (i64, i64)) {
        if self.pen != to {
            self.edges.push(Edge { x0: self.pen.0, y0: self.pen.1, x1: to.0, y1: to.1 });
        }
        self.pen = to;
    }

    fn cubic(&mut self, c1: (i64, i64), c2: (i64, i64), to: (i64, i64)) {
        let p0 = self.pen;
        let dev = (p0.0 - 2 * c1.0 + c2.0).abs().max((p0.1 - 2 * c1.1 + c2.1).abs()).max((c1.0 - 2 * c2.0 + to.0).abs()).max((c1.1 - 2 * c2.1 + to.1).abs());
        let n = (isqrt(dev / 12) + 1).min(32);
        for i in 1..n {
            let (t, u) = (i, n - i);
            let (a, b, c, d) = (u * u * u, 3 * u * u * t, 3 * u * t * t, t * t * t);
            let n3 = n * n * n;
            let x = (a * p0.0 + b * c1.0 + c * c2.0 + d * to.0) / n3;
            let y = (a * p0.1 + b * c1.1 + c * c2.1 + d * to.1) / n3;
            self.line((x, y));
        }
        self.line(to);
    }

    fn quad(&mut self, c: (i64, i64), to: (i64, i64)) {
        let p0 = self.pen;
        let dev = (p0.0 - 2 * c.0 + to.0).abs().max((p0.1 - 2 * c.1 + to.1).abs());
        // ずれが 1/16 px 以内になる分割数
        let n = (isqrt(dev / 16) + 1).min(24);
        for i in 1..n {
            let (t, u) = (i, n - i);
            let x = (u * u * p0.0 + 2 * t * u * c.0 + t * t * to.0) / (n * n);
            let y = (u * u * p0.1 + 2 * t * u * c.1 + t * t * to.1) / (n * n);
            self.line((x, y));
        }
        self.line(to);
    }
}

/// 縦を画素に合わせる指定。基線から上は ascent を up 画素に、下は descent を down 画素にする（単位はフォント単位と画素）
#[derive(Clone, Copy)]
pub struct Fit {
    pub ascent: i64,
    pub up: i64,
    pub descent: i64,
    pub down: i64,
}

/// px の大きさ・斜体の傾き skew（1/256）で輪郭を絵にする。upem はフォント単位の em
/// bold が正なら、輪郭を全体で bold（1/256 px）だけ太らせる（合成の太字）
pub fn fill(contours: &Contours, upem: u32, px: u32, skew: i64, fit: Option<Fit>, bold: i64) -> Option<Coverage> {
    // CFF の座標は 64 倍で持っている
    let div: i64 = if contours.segs.is_empty() { 1 } else { 64 };
    let scale = |v: i64| v * px as i64 * FRAC / (upem as i64 * div);
    // 上下を整数画素の ascent・descent に合わせる（グリッドフィット）。ない指定なら、ただの拡大
    let tall = |y: i64| match fit {
        Some(f) if y >= 0 && f.ascent > 0 => y * f.up * FRAC / (f.ascent * div),
        Some(f) if y < 0 && f.descent > 0 => y * f.down * FRAC / (f.descent * div),
        _ => scale(y),
    };
    // y は下向きにする。斜体は x に y の一部を足す
    let pt = |i: usize| {
        let p = contours.points[i];
        let (x, y) = (p.x as i64, p.y as i64);
        (scale(x + y * skew / 256), -tall(y))
    };
    let mut path = Path { edges: Vec::new(), pen: (0, 0) };
    let mut start = 0usize;
    let mut first = (0i64, 0i64);
    let to_px = |x: i32, y: i32| (scale(x as i64 + y as i64 * skew / 256), -tall(y as i64));
    for seg in &contours.segs {
        match *seg {
            Seg::Move(x, y) => {
                path.line(first);
                first = to_px(x, y);
                path.pen = first;
            }
            Seg::Line(x, y) => path.line(to_px(x, y)),
            Seg::Cubic(c) => path.cubic(to_px(c[0], c[1]), to_px(c[2], c[3]), to_px(c[4], c[5])),
            Seg::Close => path.line(first),
        }
    }
    if !contours.segs.is_empty() {
        path.line(first);
    }
    for &end in &contours.ends {
        if end < start || end >= contours.points.len() {
            return None;
        }
        let n = end - start + 1;
        if n >= 2 {
            let pts: Vec<((i64, i64), bool)> = (start..=end).map(|i| (pt(i), contours.points[i].on)).collect();
            // off 点が続く所には、間の中点に on 点があるものとする
            let mut v: Vec<((i64, i64), bool)> = Vec::with_capacity(n * 2);
            for i in 0..n {
                let (p, on) = pts[i];
                let (q, q_on) = pts[(i + 1) % n];
                v.push((p, on));
                if !on && !q_on {
                    v.push((((p.0 + q.0) / 2, (p.1 + q.1) / 2), true));
                }
            }
            let first = v.iter().position(|p| p.1)?;
            v.rotate_left(first);
            path.pen = v[0].0;
            let mut ctrl: Option<(i64, i64)> = None;
            for &(p, on) in &v[1..] {
                if on {
                    match ctrl.take() {
                        Some(c) => path.quad(c, p),
                        None => path.line(p),
                    }
                } else {
                    ctrl = Some(p);
                }
            }
            match ctrl {
                Some(c) => path.quad(c, v[0].0),
                None => path.line(v[0].0),
            }
        }
        start = end + 1;
    }
    let edges = path.edges;
    if edges.len() > MAX_EDGES {
        return None;
    }
    if edges.is_empty() {
        return Some(Coverage { left: 0, top: 0, width: 0, height: 0, data: Vec::new() });
    }
    let (mut x_min, mut x_max, mut y_min, mut y_max) = (i64::MAX, i64::MIN, i64::MAX, i64::MIN);
    for e in &edges {
        x_min = x_min.min(e.x0.min(e.x1));
        x_max = x_max.max(e.x0.max(e.x1));
        y_min = y_min.min(e.y0.min(e.y1));
        y_max = y_max.max(e.y0.max(e.y1));
    }
    let half = bold / 2;
    let (x_min, x_max, y_min, y_max) = (x_min - half, x_max + half, y_min - half, y_max + half);
    let (left, right) = (x_min.div_euclid(FRAC), (x_max + FRAC - 1).div_euclid(FRAC));
    let (top_row, bottom) = (y_min.div_euclid(FRAC), (y_max + FRAC - 1).div_euclid(FRAC));
    let (width, height) = ((right - left).max(0) as usize, (bottom - top_row).max(0) as usize);
    if width == 0 || height == 0 || width.checked_mul(height)? > MAX_PIXELS {
        return Some(Coverage { left: 0, top: 0, width: 0, height: 0, data: Vec::new() });
    }
    let mut data = alloc::vec![0u8; width * height];
    let mut acc = alloc::vec![0u32; width];
    let mut cross: Vec<(i64, i32)> = Vec::new();
    let mut spans: Vec<(i64, i64)> = Vec::new();
    let offsets: &[i64] = if bold > 0 { &[-1, 0, 1] } else { &[0] };
    // 上から下へ向けた辺（上端, 下端, 向き, 元の辺）。横の辺は走査線と交わらない
    let sloped: Vec<(i64, i64, i32, &Edge)> = edges
        .iter()
        .filter(|e| e.y0 != e.y1)
        .map(|e| if e.y0 < e.y1 { (e.y0, e.y1, 1, e) } else { (e.y1, e.y0, -1, e) })
        .collect();
    let mut near: Vec<(i64, i64, i32, &Edge)> = Vec::new();
    let reach = if bold > 0 { half.abs() } else { 0 };
    for row in 0..height {
        acc.fill(0);
        // この行の走査線に届く辺だけを見る
        let row_top = (top_row + row as i64) * FRAC;
        let (lo, hi) = (row_top + FRAC / (2 * SUB as i64) - reach, row_top + (2 * SUB as i64 - 1) * FRAC / (2 * SUB as i64) + reach);
        near.clear();
        near.extend(sloped.iter().filter(|e| e.0 <= hi && e.1 > lo));
        for k in 0..SUB {
            let base = (top_row + row as i64) * FRAC + (2 * k as i64 + 1) * FRAC / (2 * SUB as i64);
            spans.clear();
            for &o in offsets {
                let ys = base + o * half;
                cross.clear();
                for &(ya, yb, dir, e) in &near {
                    if ys < ya || ys >= yb {
                        continue;
                    }
                    let x = e.x0 + (ys - e.y0) * (e.x1 - e.x0) / (e.y1 - e.y0);
                    cross.push((x, dir));
                }
                cross.sort_unstable();
                let mut wind = 0;
                let mut from = 0i64;
                for &(x, dir) in &cross {
                    if wind == 0 {
                        from = x;
                    }
                    wind += dir;
                    if wind == 0 {
                        spans.push((from - half - left * FRAC, x + half - left * FRAC));
                    }
                }
            }
            // 重なる区間はまとめてから足す
            spans.sort_unstable();
            let mut cur: Option<(i64, i64)> = None;
            for &(a, b) in &spans {
                match cur {
                    Some((ca, cb)) if a <= cb => cur = Some((ca, cb.max(b))),
                    Some((ca, cb)) => {
                        span(&mut acc, ca, cb);
                        cur = Some((a, b));
                    }
                    None => cur = Some((a, b)),
                }
            }
            if let Some((ca, cb)) = cur {
                span(&mut acc, ca, cb);
            }
        }
        for (i, &a) in acc.iter().enumerate() {
            data[row * width + i] = ((a as u64 * 255 + (128 * SUB) as u64) / (256 * SUB as u64)).min(255) as u8;
        }
    }
    Some(Coverage { left: left as i32, top: (-top_row) as i32, width, height, data })
}

// [a, b)（1/256 px）の横幅を acc に足す
fn span(acc: &mut [u32], a: i64, b: i64) {
    let (a, b) = (a.max(0), b.min(acc.len() as i64 * FRAC));
    if b <= a {
        return;
    }
    let (pa, pb) = ((a / FRAC) as usize, ((b - 1) / FRAC) as usize);
    if pa == pb {
        acc[pa] += (b - a) as u32;
        return;
    }
    acc[pa] += ((pa as i64 + 1) * FRAC - a) as u32;
    for v in &mut acc[pa + 1..pb] {
        *v += FRAC as u32;
    }
    acc[pb] += (b - pb as i64 * FRAC) as u32;
}
