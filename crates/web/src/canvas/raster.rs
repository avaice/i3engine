//! 経路の平坦化・塗りの範囲（AA つき）・線の太さ・破線

use alloc::vec::Vec;

use libm::{acos, ceil, cos, fabs, floor, sin, sqrt};

/// アフィン変換 [a, b, c, d, e, f]（x' = a*x + c*y + e、y' = b*x + d*y + f）
pub type Mat = [f64; 6];

pub const IDENT: Mat = [1.0, 0.0, 0.0, 1.0, 0.0, 0.0];

pub fn apply(m: &Mat, x: f64, y: f64) -> (f64, f64) {
    (m[0] * x + m[2] * y + m[4], m[1] * x + m[3] * y + m[5])
}

/// a × b（b を先に掛ける）
pub fn concat(a: &Mat, b: &Mat) -> Mat {
    [a[0] * b[0] + a[2] * b[1], a[1] * b[0] + a[3] * b[1], a[0] * b[2] + a[2] * b[3], a[1] * b[2] + a[3] * b[3], a[0] * b[4] + a[2] * b[5] + a[4], a[1] * b[4] + a[3] * b[5] + a[5]]
}

pub fn invert(m: &Mat) -> Option<Mat> {
    let det = m[0] * m[3] - m[1] * m[2];
    if det == 0.0 || !det.is_finite() {
        return None;
    }
    let (a, b, c, d) = (m[3] / det, -m[1] / det, -m[2] / det, m[0] / det);
    Some([a, b, c, d, -(a * m[4] + c * m[5]), -(b * m[4] + d * m[5])])
}

/// 折れ線の 1 つの部分経路
#[derive(Clone, Default)]
pub struct Sub {
    pub pts: Vec<(f64, f64)>,
    /// 点ごとの由来（線の太さを作るときだけ使う）。0 直線の頂点、1 曲線の途中、2 曲線の終わり。空なら全部 0
    pub kind: Vec<u8>,
    pub closed: bool,
}

impl Sub {
    fn kind_of(&self, i: usize) -> u8 {
        self.kind.get(i).copied().unwrap_or(0)
    }
}

/// 経路（0 M x y / 1 L x y / 2 C x1 y1 x2 y2 x y / 3 Z）を m で動かして折れ線にする
pub fn flatten(path: &[f64], m: &Mat, tol: f64) -> Vec<Sub> {
    let mut subs = Vec::new();
    let mut cur: Option<Sub> = None;
    let mut start = (0.0, 0.0);
    let mut last = (0.0, 0.0);
    let mut i = 0;
    while i < path.len() {
        let cmd = path[i] as i32;
        match cmd {
            0 if i + 2 < path.len() => {
                subs.extend(cur.take());
                start = apply(m, path[i + 1], path[i + 2]);
                last = start;
                cur = Some(Sub { pts: alloc::vec![start], kind: alloc::vec![0], closed: false });
                i += 3;
            }
            1 if i + 2 < path.len() => {
                let p = apply(m, path[i + 1], path[i + 2]);
                let sub = cur.get_or_insert_with(|| Sub { pts: alloc::vec![last], kind: alloc::vec![0], closed: false });
                sub.pts.push(p);
                sub.kind.push(0);
                last = p;
                i += 3;
            }
            2 if i + 6 < path.len() => {
                let c1 = apply(m, path[i + 1], path[i + 2]);
                let c2 = apply(m, path[i + 3], path[i + 4]);
                let p = apply(m, path[i + 5], path[i + 6]);
                let sub = cur.get_or_insert_with(|| Sub { pts: alloc::vec![last], kind: alloc::vec![0], closed: false });
                cubic(&mut sub.pts, last, c1, c2, p, tol);
                let n = sub.pts.len();
                sub.kind.resize(n, 1);
                sub.kind[n - 1] = 2;
                last = p;
                i += 7;
            }
            3 => {
                if let Some(mut s) = cur.take() {
                    s.closed = true;
                    subs.push(s);
                }
                last = start;
                i += 1;
            }
            _ => break,
        }
    }
    subs.extend(cur);
    subs
}

fn cubic(out: &mut Vec<(f64, f64)>, p0: (f64, f64), p1: (f64, f64), p2: (f64, f64), p3: (f64, f64), tol: f64) {
    let d1 = (p0.0 - 2.0 * p1.0 + p2.0, p0.1 - 2.0 * p1.1 + p2.1);
    let d2 = (p1.0 - 2.0 * p2.0 + p3.0, p1.1 - 2.0 * p2.1 + p3.1);
    let dd = sqrt((d1.0 * d1.0 + d1.1 * d1.1).max(d2.0 * d2.0 + d2.1 * d2.1));
    let n = if dd.is_finite() { ceil(sqrt(0.75 * dd / tol)).clamp(1.0, 300.0) as usize } else { 1 };
    for k in 1..=n {
        let t = k as f64 / n as f64;
        let u = 1.0 - t;
        let (a, b, c, d) = (u * u * u, 3.0 * u * u * t, 3.0 * u * t * t, t * t * t);
        out.push((a * p0.0 + b * p1.0 + c * p2.0 + d * p3.0, a * p0.1 + b * p1.1 + c * p2.1 + d * p3.1));
    }
}

/// 塗りの濃さ（0〜255）。(x0, y0) が左上の画素
pub struct Mask {
    pub x0: i32,
    pub y0: i32,
    pub w: usize,
    pub h: usize,
    pub a: Vec<u8>,
}

// 負でない数の切り捨てと切り上げ
fn down(x: f64) -> usize {
    x as usize
}

fn up(x: f64) -> usize {
    let n = x as usize;
    n + usize::from((n as f64) < x)
}

// 画素ごとの、左隣からの濃さの差
struct Acc {
    a: Vec<f32>,
    stride: usize,
    /// 行ごとの、書いた列の範囲（両端を含む）
    rows: Vec<(usize, usize)>,
    w: f64,
    h: f64,
}

impl Acc {
    fn line(&mut self, mut p: (f64, f64), mut q: (f64, f64)) {
        if p.1 == q.1 || !(p.0.is_finite() && p.1.is_finite() && q.0.is_finite() && q.1.is_finite()) {
            return;
        }
        let mut dir = 1.0f32;
        if p.1 > q.1 {
            core::mem::swap(&mut p, &mut q);
            dir = -1.0;
        }
        if q.1 <= 0.0 || p.1 >= self.h {
            return;
        }
        // 範囲の中に収まる線分は、切らずに足せる
        if p.1 >= 0.0 && q.1 <= self.h && p.0.min(q.0) >= 0.0 && p.0.max(q.0) <= self.w {
            return self.seg(p.0, p.1, q.0, q.1, dir);
        }
        let dxdy = (q.0 - p.0) / (q.1 - p.1);
        if p.1 < 0.0 {
            p.0 -= p.1 * dxdy;
            p.1 = 0.0;
        }
        if q.1 > self.h {
            q.0 -= (q.1 - self.h) * dxdy;
            q.1 = self.h;
        }
        // x が 0〜w の外にある所は壁に押し付ける（巻き数だけ残す）
        let mut ys = [p.1, q.1, q.1, q.1];
        let mut n = 1;
        if dxdy != 0.0 {
            for edge in [0.0, self.w] {
                let y = p.1 + (edge - p.0) / dxdy;
                if y > p.1 && y < q.1 {
                    ys[n] = y;
                    n += 1;
                }
            }
        }
        ys[n] = q.1;
        let ys = &mut ys[..=n];
        ys.sort_by(|a, b| a.partial_cmp(b).unwrap_or(core::cmp::Ordering::Equal));
        for k in 0..n {
            let (y0, y1) = (ys[k], ys[k + 1]);
            if y1 <= y0 {
                continue;
            }
            let (x0, x1) = (p.0 + (y0 - p.1) * dxdy, p.0 + (y1 - p.1) * dxdy);
            let mid = (x0 + x1) / 2.0;
            let (x0, x1) = if mid <= 0.0 {
                (0.0, 0.0)
            } else if mid >= self.w {
                (self.w, self.w)
            } else {
                (x0.clamp(0.0, self.w), x1.clamp(0.0, self.w))
            };
            self.seg(x0, y0, x1, y1, dir);
        }
    }

    // 0 <= x <= w、0 <= y <= h、y0 < y1 の線分を足し込む
    fn seg(&mut self, x0: f64, y0: f64, x1: f64, y1: f64, dir: f32) {
        // 1 つの画素に収まる
        let (xi, yi) = (down(x0), down(y0));
        if yi < self.rows.len() && down(x1) == xi && y1 <= (yi + 1) as f64 {
            let d = (y1 - y0) as f32 * dir;
            let part = (0.5 * (x0 + x1) - xi as f64) as f32;
            let row = &mut self.rows[yi];
            *row = (row.0.min(xi), row.1.max(xi + 1));
            let cells = &mut self.a[yi * self.stride + xi..][..2];
            cells[0] += d - d * part;
            cells[1] += d * part;
            return;
        }
        let dxdy = (x1 - x0) / (y1 - y0);
        let mut x = x0;
        let ystart = down(y0);
        let yend = up(y1).min(self.h as usize);
        // 線分が行の一部だけを通るのは、最初と最後の行だけ
        let height = |y: usize| if y > ystart && y + 1 < yend { 1.0 } else { ((y + 1) as f64).min(y1) - (y as f64).max(y0) };
        if dxdy == 0.0 {
            let xi = down(x);
            let part = (x - xi as f64) as f32;
            for y in ystart..yend {
                let d = height(y) as f32 * dir;
                let row = &mut self.rows[y];
                *row = (row.0.min(xi), row.1.max(xi + 1));
                let cells = &mut self.a[y * self.stride + xi..][..2];
                cells[0] += d - d * part;
                cells[1] += d * part;
            }
            return;
        }
        for y in ystart..yend {
            let ls = y * self.stride;
            let dy = height(y);
            if dy <= 0.0 {
                continue;
            }
            let xn = (x + dxdy * dy).clamp(0.0, self.w);
            let d = dy as f32 * dir;
            let (xa, xb) = if x < xn { (x, xn) } else { (xn, x) };
            let (xai, xbi) = (down(xa), up(xb));
            let (xaf, xbc) = (xai as f64, xbi as f64);
            let row = &mut self.rows[y];
            *row = (row.0.min(xai), row.1.max(xbi).max(xai + 1));
            if xbi <= xai + 1 {
                let xmf = (0.5 * (x + xn) - xaf) as f32;
                self.a[ls + xai] += d - d * xmf;
                self.a[ls + xai + 1] += d * xmf;
            } else {
                let s = (1.0 / (xb - xa)) as f32;
                let xaf2 = (xa - xaf) as f32;
                let a0 = 0.5 * s * (1.0 - xaf2) * (1.0 - xaf2);
                let xbf = (xb - xbc + 1.0) as f32;
                let am = 0.5 * s * xbf * xbf;
                self.a[ls + xai] += d * a0;
                if xbi == xai + 2 {
                    self.a[ls + xai + 1] += d * (1.0 - a0 - am);
                } else {
                    let a1 = s * (1.5 - xaf2);
                    self.a[ls + xai + 1] += d * (a1 - a0);
                    for xi in xai + 2..xbi - 1 {
                        self.a[ls + xi] += d * s;
                    }
                    let a2 = a1 + (xbi - xai - 3) as f32 * s;
                    self.a[ls + xbi - 1] += d * (1.0 - a2 - am);
                }
                self.a[ls + xbi] += d * am;
            }
            x = xn;
        }
    }
}

/// 折れ線（すべて閉じているものとして）の塗りの濃さ。bounds は (x0, y0, x1, y1) で、それより外は作らない
pub fn rasterize(subs: &[Sub], evenodd: bool, bounds: (i32, i32, i32, i32)) -> Option<Mask> {
    let (mut minx, mut miny, mut maxx, mut maxy) = (f64::MAX, f64::MAX, f64::MIN, f64::MIN);
    for s in subs {
        if s.pts.len() < 2 {
            continue;
        }
        for &(x, y) in &s.pts {
            if !(x.is_finite() && y.is_finite()) {
                return None;
            }
            minx = minx.min(x);
            maxx = maxx.max(x);
            miny = miny.min(y);
            maxy = maxy.max(y);
        }
    }
    if minx > maxx {
        return None;
    }
    let x0 = (floor(minx.max(bounds.0 as f64)) as i32).max(bounds.0);
    let y0 = (floor(miny.max(bounds.1 as f64)) as i32).max(bounds.1);
    let x1 = (ceil(maxx.min(bounds.2 as f64)) as i32).min(bounds.2);
    let y1 = (ceil(maxy.min(bounds.3 as f64)) as i32).min(bounds.3);
    if x0 >= x1 || y0 >= y1 {
        return None;
    }
    let (w, h) = ((x1 - x0) as usize, (y1 - y0) as usize);
    let stride = w + 2;
    let mut acc = Acc { a: alloc::vec![0.0; stride * h + 2], stride, rows: alloc::vec![(usize::MAX, 0); h], w: w as f64, h: h as f64 };
    let (ox, oy) = (x0 as f64, y0 as f64);
    for s in subs {
        let n = s.pts.len();
        if n < 2 {
            continue;
        }
        for i in 0..n {
            let p = s.pts[i];
            let q = s.pts[(i + 1) % n];
            acc.line((p.0 - ox, p.1 - oy), (q.0 - ox, q.1 - oy));
        }
    }
    let cover = |sum: f32| {
        let t = sum.abs();
        let v = if evenodd {
            let m = t - 2.0 * down(f64::from(t) / 2.0) as f32;
            if m > 1.0 { 2.0 - m } else { m }
        } else {
            t.min(1.0)
        };
        (v * 255.0 + 0.5) as u8
    };
    let mut a = alloc::vec![0u8; w * h];
    for (y, &(from, to)) in acc.rows.iter().enumerate().filter(|(_, row)| row.0 <= row.1) {
        let (cells, out) = (&acc.a[y * stride..][..w], &mut a[y * w..][..w]);
        let (mut sum, mut v) = (0.0f32, 0u8);
        let mut x = from;
        while x <= to && x < w {
            // 差のない所は、濃さが変わらない
            if let Some(chunk) = cells[x..].first_chunk::<8>() {
                if chunk.iter().fold(0, |bits, c| bits | c.to_bits()) << 1 == 0 {
                    out[x..x + 8].fill(v);
                    x += 8;
                    continue;
                }
            }
            for x in x..(x + 8).min(w) {
                if cells[x] != 0.0 {
                    sum += cells[x];
                    v = cover(sum);
                }
                out[x] = v;
            }
            x += 8;
        }
        if x < w {
            out[x..].fill(v);
        }
    }
    Some(Mask { x0, y0, w, h, a })
}

/// 点が塗りの中にあるか（巻き数）
pub fn contains(subs: &[Sub], evenodd: bool, x: f64, y: f64) -> bool {
    let mut wind = 0i32;
    for s in subs {
        let n = s.pts.len();
        if n < 2 {
            continue;
        }
        for i in 0..n {
            let (p, q) = (s.pts[i], s.pts[(i + 1) % n]);
            // 辺の上の点は中に数える
            let (dx, dy) = (q.0 - p.0, q.1 - p.1);
            let cross = dx * (y - p.1) - dy * (x - p.0);
            if cross.abs() <= 1e-9 * (dx.abs() + dy.abs()).max(1.0) && x >= p.0.min(q.0) - 1e-9 && x <= p.0.max(q.0) + 1e-9 && y >= p.1.min(q.1) - 1e-9 && y <= p.1.max(q.1) + 1e-9 {
                return true;
            }
            if (p.1 <= y) != (q.1 <= y) {
                let t = (y - p.1) / (q.1 - p.1);
                if x < p.0 + t * (q.0 - p.0) {
                    wind += if q.1 > p.1 { 1 } else { -1 };
                }
            }
        }
    }
    if evenodd { wind & 1 != 0 } else { wind != 0 }
}

pub struct Stroke {
    pub width: f64,
    pub cap: u8,
    pub join: u8,
    pub miter: f64,
    pub dash: Vec<f64>,
    pub offset: f64,
}

fn circle(c: (f64, f64), r: f64, tol: f64) -> Sub {
    let n = if r > tol { ceil(core::f64::consts::PI / acos(1.0 - tol / r)).clamp(8.0, 200.0) as usize } else { 8 };
    let mut pts = Vec::with_capacity(n);
    for k in 0..n {
        let t = k as f64 / n as f64 * 2.0 * core::f64::consts::PI;
        pts.push((c.0 + r * cos(t), c.1 + r * sin(t)));
    }
    Sub { pts, kind: Vec::new(), closed: true }
}

fn poly(pts: &[(f64, f64)]) -> Sub {
    Sub { pts: pts.to_vec(), kind: Vec::new(), closed: true }
}

fn dashed(subs: &[Sub], st: &Stroke) -> Vec<Sub> {
    let total: f64 = st.dash.iter().sum();
    let mut out = Vec::new();
    let mut budget = 200_000;
    for s in subs {
        let mut pts = s.pts.clone();
        let mut kinds: Vec<u8> = (0..pts.len()).map(|i| s.kind_of(i)).collect();
        if s.closed && pts.len() > 1 {
            pts.push(pts[0]);
            kinds.push(0);
        }
        if pts.len() < 2 {
            continue;
        }
        let n = st.dash.len();
        let mut idx = 0;
        let mut off = st.offset % total;
        if off < 0.0 {
            off += total;
        }
        while off >= st.dash[idx] && !(off == 0.0 && st.dash[idx] == 0.0) {
            off -= st.dash[idx];
            idx = (idx + 1) % n;
        }
        let mut rem = st.dash[idx] - off;
        let mut on = idx % 2 == 0;
        let mut cur = Sub::default();
        if on {
            cur.pts.push(pts[0]);
            cur.kind.push(0);
        }
        for (j, w) in pts.windows(2).enumerate() {
            let (p, q) = (w[0], w[1]);
            let len = sqrt((q.0 - p.0) * (q.0 - p.0) + (q.1 - p.1) * (q.1 - p.1));
            let mut pos = 0.0;
            while pos < len {
                budget -= 1;
                if budget == 0 {
                    return out;
                }
                let t = rem.min(len - pos);
                pos += t;
                rem -= t;
                let end = pos >= len;
                let at = if end { q } else { (p.0 + (q.0 - p.0) * pos / len, p.1 + (q.1 - p.1) * pos / len) };
                let kind = if end { kinds[j + 1] } else { 0 };
                if on {
                    cur.pts.push(at);
                    cur.kind.push(kind);
                }
                if rem <= 1e-12 {
                    if on {
                        out.push(core::mem::take(&mut cur));
                    } else {
                        cur.pts.push(at);
                        cur.kind.push(0);
                    }
                    on = !on;
                    idx = (idx + 1) % n;
                    rem = st.dash[idx];
                }
            }
        }
        if on && cur.pts.len() > 1 {
            out.push(cur);
        }
    }
    out
}

/// 線の輪郭（部分ごとに凸に近い塗りの集まり。向きはそろっていない）。tol は経路と同じ座標系での許容差
pub fn stroke(subs: &[Sub], st: &Stroke, tol: f64) -> Vec<Sub> {
    let owned;
    let subs = if st.dash.is_empty() {
        subs
    } else {
        owned = dashed(subs, st);
        &owned[..]
    };
    let hw = st.width / 2.0;
    let mut out = Vec::new();
    for s in subs {
        let mut pts: Vec<(f64, f64)> = Vec::with_capacity(s.pts.len());
        let mut kinds: Vec<u8> = Vec::with_capacity(s.pts.len());
        for (i, &p) in s.pts.iter().enumerate() {
            if pts.last().is_none_or(|&l| l != p) {
                pts.push(p);
                kinds.push(s.kind_of(i));
            } else if let Some(k) = kinds.last_mut() {
                *k = s.kind_of(i).max(*k);
            }
        }
        let closed = s.closed;
        if closed && pts.len() > 1 && pts[0] == pts[pts.len() - 1] {
            pts.pop();
            kinds.pop();
        }
        if pts.is_empty() || (pts.len() == 1 && !s.closed && s.pts.len() < 2) {
            continue;
        }
        if pts.len() == 1 {
            // 長さ 0 の線は描かない
            continue;
        }
        let n = pts.len();
        let segs = if closed { n } else { n - 1 };
        let mut dirs = Vec::with_capacity(segs);
        for i in 0..segs {
            let (p, q) = (pts[i], pts[(i + 1) % n]);
            let (dx, dy) = (q.0 - p.0, q.1 - p.1);
            let l = sqrt(dx * dx + dy * dy);
            dirs.push((dx / l, dy / l));
        }
        let kind = |i: usize| kinds[i % n];
        // 曲線の途中の頂点は、前後の線分で角を共有して継ぎ目なくつなぐ
        let smooth = |i: usize| -> Option<(f64, f64)> {
            if kind(i) != 1 || !(closed || (i > 0 && i < n - 1)) {
                return None;
            }
            let d0 = dirs[(i + segs - 1) % segs];
            let d1 = dirs[i % segs];
            let dot = d0.0 * d1.0 + d0.1 * d1.1;
            (dot > 0.0).then(|| {
                let k = hw / (1.0 + dot);
                (-(d0.1 + d1.1) * k, (d0.0 + d1.0) * k)
            })
        };
        // 曲線の端の接線を、隣りの弦との向きの変わりの半分だけ回して求める
        let rot = |d: (f64, f64), a: (f64, f64), b: (f64, f64), sign: f64| -> (f64, f64) {
            let dot = a.0 * b.0 + a.1 * b.1;
            let cross = a.0 * b.1 - a.1 * b.0;
            let c = sqrt(((1.0 + dot) / 2.0).max(0.0));
            let sn = sign * sqrt(((1.0 - dot) / 2.0).max(0.0)) * if cross < 0.0 { -1.0 } else { 1.0 };
            (d.0 * c - d.1 * sn, d.0 * sn + d.1 * c)
        };
        let end_tan = |i: usize| -> (f64, f64) {
            let d = dirs[i];
            if kind(i + 1) == 2 && i >= 1 && kind(i) == 1 && dirs[i - 1].0 * d.0 + dirs[i - 1].1 * d.1 > 0.0 { rot(d, dirs[i - 1], d, 1.0) } else { d }
        };
        let start_tan = |i: usize| -> (f64, f64) {
            let d = dirs[i];
            if kind(i) != 1 && kind(i + 1) == 1 && i + 1 < segs && d.0 * dirs[i + 1].0 + d.1 * dirs[i + 1].1 > 0.0 { rot(d, d, dirs[i + 1], -1.0) } else { d }
        };
        let normal = |d: (f64, f64)| (-d.1 * hw, d.0 * hw);
        // 継ぎ目なくつながる四角形は、1 つの帯にまとめる（間の辺は、足しても打ち消し合う）
        let (mut left, mut right, mut positive) = (Vec::new(), Vec::new(), false);
        for i in 0..segs {
            let (p, q) = (pts[i], pts[(i + 1) % n]);
            let a = smooth(i).unwrap_or_else(|| normal(start_tan(i)));
            let b = smooth((i + 1) % n).unwrap_or_else(|| normal(end_tan(i)));
            let quad = [(p.0 + a.0, p.1 + a.1), (q.0 + b.0, q.1 + b.1), (q.0 - b.0, q.1 - b.1), (p.0 - a.0, p.1 - a.1)];
            // 太い線の急な曲がりでは、四角形が裏返る
            let sign = area(&quad) >= 0.0;
            if i == 0 || smooth(i).is_none() || sign != positive {
                strip(&mut out, &mut left, &mut right);
                left.push(quad[0]);
                right.push(quad[3]);
                positive = sign;
            }
            left.push(quad[1]);
            right.push(quad[2]);
        }
        strip(&mut out, &mut left, &mut right);
        let joins = if closed { 0..n } else { 1..n - 1 };
        for i in joins {
            if smooth(i).is_some() {
                continue;
            }
            let d0 = dirs[(i + segs - 1) % segs];
            let d1 = dirs[i % segs];
            join(&mut out, pts[i], d0, d1, st, hw, tol);
        }
        if !closed {
            let (d0, d1) = (start_tan(0), end_tan(segs - 1));
            for (p, d) in [(pts[0], (-d0.0, -d0.1)), (pts[n - 1], d1)] {
                match st.cap {
                    1 => out.push(circle(p, hw, tol)),
                    2 => {
                        let (nx, ny) = (-d.1 * hw, d.0 * hw);
                        let (ex, ey) = (d.0 * hw, d.1 * hw);
                        out.push(poly(&[(p.0 + nx, p.1 + ny), (p.0 + nx + ex, p.1 + ny + ey), (p.0 - nx + ex, p.1 - ny + ey), (p.0 - nx, p.1 - ny)]));
                    }
                    _ => {}
                }
            }
        }
    }
    out
}

fn join(out: &mut Vec<Sub>, v: (f64, f64), d0: (f64, f64), d1: (f64, f64), st: &Stroke, hw: f64, tol: f64) {
    let cross = d0.0 * d1.1 - d0.1 * d1.0;
    let dot = d0.0 * d1.0 + d0.1 * d1.1;
    if fabs(cross) < 1e-12 && dot > 0.0 {
        return;
    }
    let sgn = if cross > 0.0 { 1.0 } else { -1.0 };
    let o0 = (d0.1 * sgn * hw, -d0.0 * sgn * hw);
    let o1 = (d1.1 * sgn * hw, -d1.0 * sgn * hw);
    let bevel = |out: &mut Vec<Sub>| out.push(poly(&[v, (v.0 + o0.0, v.1 + o0.1), (v.0 + o1.0, v.1 + o1.1)]));
    match st.join {
        1 => {
            // 外側のすき間が許容差より小さければ面取りで足りる
            let sagitta = hw * (1.0 - sqrt(((1.0 + dot) / 2.0).max(0.0)));
            if sagitta < tol {
                bevel(out);
            } else {
                out.push(circle(v, hw, tol));
            }
        }
        0 if 1.0 + dot > 1e-9 && sqrt(2.0 / (1.0 + dot)) <= st.miter => {
            let k = 1.0 / (1.0 + dot);
            let tip = (v.0 + (o0.0 + o1.0) * k, v.1 + (o0.1 + o1.1) * k);
            out.push(poly(&[v, (v.0 + o0.0, v.1 + o0.1), tip, (v.0 + o1.0, v.1 + o1.1)]));
        }
        _ => bevel(out),
    }
}

// 帯の左右の端から、1 つの部分経路を作る
fn strip(out: &mut Vec<Sub>, left: &mut Vec<(f64, f64)>, right: &mut Vec<(f64, f64)>) {
    if !left.is_empty() {
        let mut pts = core::mem::take(left);
        pts.extend(right.drain(..).rev());
        out.push(Sub { pts, kind: Vec::new(), closed: true });
    }
}

// 符号つきの面積の 2 倍
fn area(pts: &[(f64, f64)]) -> f64 {
    let Some(mut p) = pts.last().copied() else { return 0.0 };
    let mut sum = 0.0;
    for &q in pts {
        sum += p.0 * q.1 - q.0 * p.1;
        p = q;
    }
    sum
}

/// 向きを正にそろえる
pub fn orient(subs: &mut [Sub]) {
    for s in subs {
        if area(&s.pts) < 0.0 {
            s.pts.reverse();
        }
    }
}
