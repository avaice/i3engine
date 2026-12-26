// 角丸: 角ごとに、行ごとの縁の位置（辺からの距離）を整数で求め、縁にかかる画素だけに coverage を掛ける。
// 縁の外側と内側は、画素ごとの三角関数ではなく行の区間で塗る
use alloc::vec::Vec;

use layout::{LineKind, Shape};

use crate::raster::{self, Bounds};

/// coverage の 1.0
const ONE: i32 = 256;
/// 半径の単位（1px = 16）
const UNIT: i32 = layout::RADIUS_UNIT;

/// 画面の上の角丸の長方形。半径は 1/16 px。角は左上・右上・右下・左下の順で (横, 縦)
#[derive(Clone, Copy, Debug)]
pub struct Round {
    pub b: Bounds,
    pub r: [[i32; 2]; 4],
}

// 角の縁。y（辺から 1/16 px）の高さで、辺から縁までの距離（1/256 px）
fn edge(rx: i32, ry: i32, y: i32) -> i32 {
    if ry <= 0 {
        return 0;
    }
    let d = (ry - y.clamp(0, ry)) as i64;
    let arg = (ry as i64) * (ry as i64) - d * d;
    let s = ((arg as u64) << 8).isqrt() as i64;
    (rx as i64 * 16 - s * rx as i64 / ry as i64) as i32
}

// 縁の位置。1 行を縦に 4 つに分けた、それぞれの真ん中での辺からの距離（1/256 px）。外側の辺に近い方から
type Edge = [i32; 4];

// j 行目（辺から数える）の縁
fn corner_row(rx: i32, ry: i32, j: i32) -> Edge {
    [0, 1, 2, 3].map(|k| edge(rx, ry, (j * UNIT + 2 + 4 * k).min(ry)))
}

// 縁を含む、辺から数えた画素の数
fn span(e: Edge) -> i32 {
    (e[0] + ONE - 1) >> 8
}

// 辺から i 番目の画素の coverage（4 つの帯の平均）
fn cover(i: i32, e: Edge) -> i32 {
    e.iter().map(|&x| ((i + 1) * ONE - x).clamp(0, ONE)).sum::<i32>() >> 2
}

fn px16(v: u16) -> i32 {
    v as i32
}

impl Round {
    /// 半径が重ならないよう、辺に収まる割合まで小さくする（CSS Backgrounds 3 の 5.5）
    pub fn new(b: Bounds, radii: [i32; 8]) -> Round {
        let (w, h) = ((b.x1 as i64 - b.x0 as i64).max(0) * UNIT as i64, (b.y1 as i64 - b.y0 as i64).max(0) * UNIT as i64);
        let q = |i: usize| radii[i].max(0) as i64;
        // 辺ごとの 長さ / 半径の和 のうち最小（分数で比べる）
        let mut f = (1i64, 1i64);
        for (len, sum) in [(w, q(0) + q(2)), (h, q(3) + q(5)), (w, q(6) + q(4)), (h, q(1) + q(7))] {
            if sum > len && len * f.1 < f.0 * sum {
                f = (len, sum);
            }
        }
        let s = |i: usize| (q(i) * f.0 / f.1) as i32;
        Round { b, r: [[s(0), s(1)], [s(2), s(3)], [s(4), s(5)], [s(6), s(7)]] }
    }

    pub fn from_shape(b: Bounds, shape: &Shape) -> Round {
        Round::new(b, shape.radii.map(px16))
    }

    // y 行目の左右の縁
    fn row(&self, y: i32) -> (Edge, Edge) {
        let top = y - self.b.y0;
        let bottom = self.b.y1 - 1 - y;
        let pick = |t: [i32; 2], u: [i32; 2]| {
            if top * UNIT < t[1] {
                corner_row(t[0], t[1], top)
            } else if bottom * UNIT < u[1] {
                corner_row(u[0], u[1], bottom)
            } else {
                [0; 4]
            }
        };
        (pick(self.r[0], self.r[3]), pick(self.r[1], self.r[2]))
    }

    /// 角の行を除いた範囲
    pub fn middle(&self) -> Bounds {
        let (top, bottom) = self.corner_rows();
        Bounds { y0: self.b.y0 + top, y1: self.b.y1 - bottom, ..self.b }
    }

    // 角の行がある範囲（上から数える行数, 下から数える行数）
    fn corner_rows(&self) -> (i32, i32) {
        let n = |a: i32, b: i32| (a.max(b) + UNIT - 1) / UNIT;
        (n(self.r[0][1], self.r[1][1]), n(self.r[3][1], self.r[2][1]))
    }
}

// 1 行ぶんの coverage
pub struct Row {
    x0: i32,
    x1: i32,
    l: Edge,
    nl: i32,
    r: Edge,
    nr: i32,
}

impl Row {
    pub fn of(round: &Round, y: i32) -> Row {
        let (l, r) = round.row(y);
        Row { x0: round.b.x0, x1: round.b.x1, l, nl: span(l), r, nr: span(r) }
    }

    pub fn cover(&self, x: i32) -> i32 {
        if x < self.x0 || x >= self.x1 {
            return 0;
        }
        let mut c = ONE;
        if x - self.x0 < self.nl {
            c = cover(x - self.x0, self.l);
        }
        if self.x1 - 1 - x < self.nr {
            c = c * cover(self.x1 - 1 - x, self.r) >> 8;
        }
        c
    }

    // 全部が coverage 1 の区間
    pub fn solid(&self) -> (i32, i32) {
        let (a, b) = (self.x0 + self.nl, self.x1 - self.nr);
        if a < b { (a, b) } else { (self.x0, self.x0) }
    }
}

fn row_range(b: Bounds, clip: Bounds) -> core::ops::Range<i32> {
    let c = b.and(clip);
    if c.is_empty() { 0..0 } else { c.y0..c.y1 }
}

// 1 行の [a, b)（clip の中）に color を重ねる
fn run(pixels: &mut [u32], width: usize, clip: Bounds, y: i32, a: i32, b: i32, color: u32) {
    let at = Bounds { x0: a, y0: y, x1: b, y1: y + 1 }.and(clip);
    raster::paint(pixels, width, at, color);
}

fn put(pixels: &mut [u32], width: usize, clip: Bounds, x: i32, y: i32, color: u32, cover: i32) {
    if cover <= 0 || x < clip.x0 || x >= clip.x1 || y < clip.y0 || y >= clip.y1 {
        return;
    }
    if let Some(p) = pixels.get_mut(y as usize * width + x as usize) {
        *p = raster::blend(*p, color, cover);
    }
}

/// 角丸の長方形を color（0xAARRGGBB）で塗る
pub fn fill(pixels: &mut [u32], width: usize, round: &Round, clip: Bounds, color: u32) {
    if color >> 24 == 0 {
        return;
    }
    let clip = clip.and(Bounds { x0: 0, y0: 0, x1: width as i32, y1: i32::MAX });
    for y in row_range(round.b, clip) {
        let row = Row::of(round, y);
        let (a, b) = row.solid();
        if a == b {
            for x in row.x0.max(clip.x0)..row.x1.min(clip.x1) {
                put(pixels, width, clip, x, y, color, row.cover(x));
            }
            continue;
        }
        for x in row.x0.max(clip.x0)..a.min(clip.x1) {
            put(pixels, width, clip, x, y, color, row.cover(x));
        }
        run(pixels, width, clip, y, a, b, color);
        for x in b.max(clip.x0)..row.x1.min(clip.x1) {
            put(pixels, width, clip, x, y, color, row.cover(x));
        }
    }
}

// 内側の角丸。widths（上右下左、画素）だけ辺を内側へ寄せる
fn inset(round: &Round, widths: [i32; 4]) -> Option<Round> {
    let b = round.b;
    let ib = Bounds { x0: b.x0 + widths[3], y0: b.y0 + widths[0], x1: b.x1 - widths[1], y1: b.y1 - widths[2] };
    let shrink = |c: [i32; 2], wx: i32, wy: i32| [(c[0] - wx * UNIT).max(0), (c[1] - wy * UNIT).max(0)];
    let r = round.r;
    (!ib.is_empty()).then(|| Round {
        b: ib,
        r: [shrink(r[0], widths[3], widths[0]), shrink(r[1], widths[1], widths[0]), shrink(r[2], widths[1], widths[2]), shrink(r[3], widths[3], widths[2])],
    })
}

// 暗い側・明るい側の色（inset など）
fn shade(c: u32, dark: bool) -> u32 {
    let ch = [c >> 16 & 255, c >> 8 & 255, c & 255].map(|v| v as i32);
    let v = ch[0].max(ch[1]).max(ch[2]);
    // もとが暗ければ、どちらの側も明るくする
    let to = match (dark, v < 48) {
        (true, false) => v - 84,
        (true, true) | (false, false) => v + 84,
        (false, true) => v + 168,
    }
    .clamp(0, 255);
    let ch = ch.map(|x| if v == 0 { to } else { x * to / v } as u32);
    c & 0xFF00_0000 | ch[0] << 16 | ch[1] << 8 | ch[2]
}

/// 枠線（外側 round の中から、widths（上右下左、画素）だけ内側の角丸を除いたもの）。colors と styles は上右下左
pub fn border(pixels: &mut [u32], width: usize, round: &Round, widths: [i32; 4], mut colors: [u32; 4], styles: [LineKind; 4], clip: Bounds) {
    let mut kind = styles;
    for i in 0..4 {
        // 細すぎて分けられない線は、実線と同じ
        if kind[i] == LineKind::Double && widths[i] < 3 || matches!(kind[i], LineKind::Groove | LineKind::Ridge) && widths[i] < 2 {
            kind[i] = LineKind::Solid;
        }
        let first = i == 0 || i == 3;
        match kind[i] {
            LineKind::Inset => (colors[i], kind[i]) = (shade(colors[i], first), LineKind::Solid),
            LineKind::Outset => (colors[i], kind[i]) = (shade(colors[i], !first), LineKind::Solid),
            _ => {}
        }
    }
    let pick = |k: &dyn Fn(LineKind, usize) -> u32| [0, 1, 2, 3].map(|i| k(kind[i], i));
    let corners = (round, widths);
    let inner = inset(round, widths);
    let plain = pick(&|k, i| if k == LineKind::Solid { colors[i] } else { 0 });
    if plain != [0; 4] {
        ring(pixels, width, corners, round, inner.as_ref(), plain, None, clip);
    }
    if kind.contains(&LineKind::Double) {
        let c = pick(&|k, i| if k == LineKind::Double { colors[i] } else { 0 });
        let third = widths.map(|w| (w + 1) / 3);
        ring(pixels, width, corners, round, inset(round, third).as_ref(), c, None, clip);
        if let Some(r) = inset(round, [0, 1, 2, 3].map(|i| widths[i] - third[i])) {
            ring(pixels, width, corners, &r, inner.as_ref(), c, None, clip);
        }
    }
    if kind.iter().any(|k| matches!(k, LineKind::Groove | LineKind::Ridge)) {
        let half = |outer: bool| {
            pick(&|k, i| match k {
                LineKind::Groove => shade(colors[i], (i == 0 || i == 3) == outer),
                LineKind::Ridge => shade(colors[i], (i == 0 || i == 3) != outer),
                _ => 0,
            })
        };
        let mid = inset(round, widths.map(|w| w / 2));
        ring(pixels, width, corners, round, mid.as_ref(), half(true), None, clip);
        if let Some(r) = mid {
            ring(pixels, width, corners, &r, inner.as_ref(), half(false), None, clip);
        }
    }
    if kind.iter().any(|k| matches!(k, LineKind::Dashed | LineKind::Dotted)) {
        let c = pick(&|k, i| if matches!(k, LineKind::Dashed | LineKind::Dotted) { colors[i] } else { 0 });
        let dash = Dash::new(round, widths, kind);
        ring(pixels, width, corners, round, inner.as_ref(), c, Some(&dash), clip);
    }
}

// 破線・点線。辺に沿った位置で塗る所を決める
struct Dash {
    b: Bounds,
    r: [[f32; 2]; 4],
    widths: [i32; 4],
    dotted: [bool; 4],
    // 角丸なら 1 周、そうでなければ辺ごとの (線の長さ, 周期)
    steps: [(f32, f32); 4],
    // 角丸のときの、上右下左の直線と、右上・右下・左下・左上の角の始まる位置
    at: Option<[f32; 8]>,
}

impl Dash {
    fn new(round: &Round, widths: [i32; 4], kind: [LineKind; 4]) -> Dash {
        let b = round.b;
        let r = round.r.map(|c| c.map(|v| v as f32 / UNIT as f32));
        let dotted = kind.map(|k| k == LineKind::Dotted);
        let (w, h) = ((b.x1 - b.x0) as f32, (b.y1 - b.y0) as f32);
        // 線と間を、両端が線になるように（1 周なら、ちょうど閉じるように）合わせる
        let step = |len: f32, t: i32, dotted: bool, closed: bool| {
            let t = t.max(1) as f32;
            let (d, g) = if dotted { (t, t) } else if t >= 3.0 { (2.0 * t, t) } else { (3.0 * t, 2.0 * t) };
            let extra = !closed as i32;
            let n = (((if closed { len } else { len + g }) / (d + g)) as i32).max(1);
            let gap = |n: i32| if n > extra { (len - n as f32 * d) / (n - extra) as f32 } else { len };
            let (a, z) = (gap(n), gap(n + 1));
            (d, d + if z <= 0.0 || (a - g).abs() < (z - g).abs() { a.max(0.0) } else { z })
        };
        let rounded = r.iter().any(|c| c[0] > 0.0 && c[1] > 0.0);
        if !rounded {
            let steps = [0, 1, 2, 3].map(|i| step(if i % 2 == 0 { w } else { h }, widths[i], dotted[i], false));
            return Dash { b, r, widths, dotted, steps, at: None };
        }
        let arc = |c: [f32; 2]| (c[0] + c[1]) * core::f32::consts::FRAC_PI_4;
        let lens = [w - r[0][0] - r[1][0], arc(r[1]), h - r[1][1] - r[2][1], arc(r[2]), w - r[2][0] - r[3][0], arc(r[3]), h - r[3][1] - r[0][1], arc(r[0])];
        let mut at = [0.0; 8];
        let mut sum = 0.0;
        for (a, l) in at.iter_mut().zip(lens) {
            *a = sum;
            sum += l.max(0.0);
        }
        let steps = [0, 1, 2, 3].map(|i| step(sum, widths[i], dotted[i], true));
        Dash { b, r, widths, dotted, steps, at: Some(at) }
    }

    // 画素 (x, y) の、辺 side の線の coverage
    fn cover(&self, x: i32, y: i32, side: usize) -> i32 {
        let (px, py) = ((x - self.b.x0) as f32 + 0.5, (y - self.b.y0) as f32 + 0.5);
        let (w, h) = ((self.b.x1 - self.b.x0) as f32, (self.b.y1 - self.b.y0) as f32);
        // along: 線に沿った位置、depth: 外の縁からの深さ
        let (mut along, mut depth) = match side {
            0 => (px, py),
            1 => (py, w - px),
            2 => (if self.at.is_some() { w - px } else { px }, h - py),
            _ => (if self.at.is_some() { h - py } else { py }, px),
        };
        if let Some(at) = self.at {
            let r = &self.r;
            let corner = match (px < w / 2.0, py < h / 2.0) {
                (true, true) => 0,
                (false, true) => 1,
                (false, false) => 2,
                (true, false) => 3,
            };
            let c = r[corner];
            let dx = if corner == 0 || corner == 3 { c[0] - px } else { px - (w - c[0]) };
            let dy = if corner < 2 { c[1] - py } else { py - (h - c[1]) };
            if dx > 0.0 && dy > 0.0 && c[0] > 0.0 && c[1] > 0.0 {
                let (ux, uy) = (dx / c[0], dy / c[1]);
                // 時計回りに進む向きの角度の割合
                let t = crate::gradient::quarter(if corner % 2 == 0 { (uy, ux) } else { (ux, uy) });
                let mean = (c[0] + c[1]) / 2.0;
                along = at[[7, 1, 3, 5][corner]] + t * mean * core::f32::consts::FRAC_PI_2;
                depth = (1.0 - crate::gradient::root(ux * ux + uy * uy)) * mean;
            } else {
                along += match side {
                    0 => at[0] - r[0][0],
                    1 => at[2] - r[1][1],
                    2 => at[4] - r[2][0],
                    _ => at[6] - r[3][1],
                };
            }
        }
        let (d, period) = self.steps[side];
        if period <= 0.0 {
            return ONE;
        }
        let k = (along / period) as i32 as f32;
        let p = along - k * period;
        let t = self.widths[side] as f32;
        let a = if self.dotted[side] && t > 3.0 {
            // 丸い点。次の点にかかる画素もある
            let q = if p > (d + period) / 2.0 { p - period } else { p } - d / 2.0;
            let e = depth - t / 2.0;
            t / 2.0 - crate::gradient::root(q * q + e * e) + 0.5
        } else {
            (d - p + 0.5).min(1.0).max(p + 0.5 - period)
        };
        (a.clamp(0.0, 1.0) * ONE as f32) as i32
    }
}

// outer の中から inner を除いた輪を塗る。色は辺ごと（0 の辺は塗らない）で、角は枠線全体（whole の外の角から内の角）の対角線で分ける
#[allow(clippy::too_many_arguments)]
fn ring(pixels: &mut [u32], width: usize, whole: (&Round, [i32; 4]), outer: &Round, inner: Option<&Round>, colors: [u32; 4], dash: Option<&Dash>, clip: Bounds) {
    let clip = clip.and(Bounds { x0: 0, y0: 0, x1: width as i32, y1: i32::MAX });
    let (b, widths) = (whole.0.b, whole.1);
    let uniform = dash.is_none() && colors.iter().all(|&c| c == colors[0]);
    let (w, h) = (b.x1 - b.x0, b.y1 - b.y0);
    // 点（1/4 画素の単位）のある辺
    let side_at = |qx: i32, qy: i32| -> usize {
        // 辺からの距離の、太さに対する割合が小さい方
        let d = [qy, 4 * w - qx, 4 * h - qy, qx];
        (0..4).filter(|&i| widths[i] > 0).min_by(|&i, &k| (d[i] as i64 * widths[k] as i64).cmp(&(d[k] as i64 * widths[i] as i64))).unwrap_or(0)
    };
    let dot = |pixels: &mut [u32], x: i32, y: i32, cover: i32| {
        if uniform {
            return put(pixels, width, clip, x, y, colors[0], cover);
        }
        let (px, py) = (4 * (x - b.x0), 4 * (y - b.y0));
        let dashed = |side: usize, cover: i32| dash.map_or(cover, |d| cover * d.cover(x, y, side) >> 8);
        // 継ぎ目の画素は、縦横 2 つずつの点で見て混ぜる
        let s = [side_at(px + 1, py + 1), side_at(px + 3, py + 1), side_at(px + 1, py + 3), side_at(px + 3, py + 3)];
        if s.iter().all(|&i| colors[i] == colors[s[0]]) {
            let side = if dash.is_some() { side_at(px + 2, py + 2) } else { s[0] };
            return put(pixels, width, clip, x, y, colors[s[0]], dashed(side, cover));
        }
        let mut later = s.iter().filter(|&&i| colors[i] != 0).count() as i32;
        for i in s.into_iter().filter(|&i| colors[i] != 0) {
            // 後から重ねる分に隠れても、4 分の 1 ずつ残る濃さ
            later -= 1;
            put(pixels, width, clip, x, y, colors[i], dashed(i, cover) / (4 - later));
        }
    };
    let b = outer.b;
    for y in row_range(b, clip) {
        let out = Row::of(outer, y);
        let inn = inner.filter(|i| y >= i.b.y0 && y < i.b.y1).map(|i| Row::of(i, y));
        let cover = |x: i32| {
            let o = out.cover(x);
            match &inn {
                Some(i) => o * (ONE - i.cover(x)) >> 8,
                None => o,
            }
        };
        // 輪になる区間 [a, b) と、その中で coverage が 1 の区間
        let (so, eo) = out.solid();
        let mut parts = [(0, 0, 0, 0); 2];
        let n = match &inn {
            Some(i) if i.x0 + i.nl <= i.x1 - i.nr => {
                parts[0] = (out.x0, i.x0 + i.nl, so, i.x0.max(so));
                parts[1] = (i.x1 - i.nr, out.x1, i.x1.min(eo), eo);
                2
            }
            Some(_) => {
                parts[0] = (out.x0, out.x1, 0, 0);
                1
            }
            None => {
                parts[0] = (out.x0, out.x1, so, eo);
                1
            }
        };
        for &(a, e, sa, sb) in &parts[..n] {
            let (a, e) = (a.max(clip.x0), e.min(clip.x1));
            let mut x = a;
            while x < e {
                if uniform && x >= sa && x < sb {
                    // coverage が 1 の続き
                    let to = sb.min(e);
                    run(pixels, width, clip, y, x, to, colors[0]);
                    x = to;
                } else {
                    dot(pixels, x, y, cover(x));
                    x += 1;
                }
            }
        }
    }
}

/// y 行目の coverage（箱の外は 0）
pub fn row_span(round: &Round, y: i32) -> Row {
    if y < round.b.y0 || y >= round.b.y1 {
        return Row { x0: 0, x1: 0, l: [0; 4], nl: 0, r: [0; 4], nr: 0 };
    }
    Row::of(round, y)
}

/// y 行目の [x0, x1) の coverage（0〜256）を f に渡す（箱の外は 0）
pub fn row_cover(round: &Round, y: i32, x0: i32, x1: i32, mut f: impl FnMut(i32, i32)) {
    let row = row_span(round, y);
    let (a, b) = row.solid();
    for x in x0.max(row.x0)..x1.min(row.x1) {
        f(x, if x >= a && x < b { ONE } else { row.cover(x) });
    }
}

// 切り抜きの角で、外側と縁にかかる画素の区間 (y, 左端, 右端, 縁, 右の角か) を順に渡す
fn edge_spans(round: &Round, clip: Bounds, mut f: impl FnMut(i32, i32, i32, Edge, bool)) {
    let (top, bottom) = round.corner_rows();
    let b = round.b;
    let mut each = |y: i32| {
        if y < clip.y0 || y >= clip.y1 {
            return;
        }
        let row = Row::of(round, y);
        if row.nl > 0 {
            let (a, e) = (row.x0.max(clip.x0), (row.x0 + row.nl).min(row.x1).min(clip.x1));
            if a < e {
                f(y, a, e, row.l, false);
            }
        }
        if row.nr > 0 {
            let (a, e) = ((row.x1 - row.nr).max(row.x0).max(clip.x0), row.x1.min(clip.x1));
            if a < e {
                f(y, a, e, row.r, true);
            }
        }
    };
    let split = (b.y0.saturating_add(top)).min(b.y1);
    for y in b.y0..split {
        each(y);
    }
    for y in (b.y1.saturating_sub(bottom)).max(split)..b.y1 {
        each(y);
    }
}

/// 角の外側になりうる画素を saved に写す（clip は描く範囲）
pub fn save(pixels: &[u32], width: usize, round: &Round, clip: Bounds, saved: &mut Vec<u32>) {
    let clip = clip.and(Bounds { x0: 0, y0: 0, x1: width as i32, y1: i32::MAX });
    edge_spans(round, clip, |y, a, e, _, _| {
        let at = y as usize * width;
        match pixels.get(at + a as usize..at + e as usize) {
            Some(s) => saved.extend_from_slice(s),
            None => saved.extend(core::iter::repeat_n(0, (e - a) as usize)),
        }
    });
}

/// save した画素と今の画素を、角の coverage で混ぜる（中身を角丸で切り抜いたことになる）。使った数を返す
pub fn restore(pixels: &mut [u32], width: usize, round: &Round, clip: Bounds, saved: &[u32]) -> usize {
    let clip = clip.and(Bounds { x0: 0, y0: 0, x1: width as i32, y1: i32::MAX });
    let mut used = 0;
    let b = round.b;
    edge_spans(round, clip, |y, a, e, edge, right| {
        let at = y as usize * width;
        for x in a..e {
            let old = saved.get(used).copied().unwrap_or(0);
            used += 1;
            let i = if right { b.x1 - 1 - x } else { x - b.x0 };
            if let Some(p) = pixels.get_mut(at + x as usize) {
                *p = raster::blend(old, *p | 0xFF00_0000, cover(i, edge));
            }
        }
    });
    used
}

#[cfg(test)]
mod tests {
    use super::*;
    use alloc::vec;

    fn circle(size: i32) -> Round {
        Round::new(Bounds { x0: 2, y0: 2, x1: 2 + size, y1: 2 + size }, [size * UNIT / 2; 8])
    }

    fn sum(pixels: &[u32]) -> f64 {
        pixels.iter().map(|&p| (p & 0xFF) as f64 / 255.0).sum()
    }

    // 円の面積に近く、4 つの角が対称
    #[test]
    fn circle_area_and_symmetry() {
        for size in [8, 15, 32, 100] {
            let (w, h) = (size as usize + 4, size as usize + 4);
            let mut px = vec![0u32; w * h];
            let all = Bounds { x0: 0, y0: 0, x1: w as i32, y1: h as i32 };
            fill(&mut px, w, &circle(size), all, 0xFF00_00FF);
            let area = core::f64::consts::PI * (size as f64 / 2.0).powi(2);
            assert!((sum(&px) - area).abs() < area * 0.01, "size {size}: {} vs {area}", sum(&px));
            for y in 0..h {
                for x in 0..w {
                    let (a, b) = (px[y * w + x] & 0xFF, px[y * w + (w - 1 - x)] & 0xFF);
                    assert_eq!(a, b, "size {size} at {x},{y}");
                }
            }
            assert_eq!(px[2 * w + 2], 0);
            assert_eq!(px[(2 + size as usize / 2) * w + 2 + size as usize / 2], 0xFF);
        }
    }

    // 隣り合う半径が辺を超えるときは、収まるまで縮める
    #[test]
    fn overlapping_radii_scale_down() {
        let r = Round::new(Bounds { x0: 0, y0: 0, x1: 10, y1: 100 }, [160 * 4; 8]);
        assert_eq!(r.r[0][0] + r.r[1][0], 10 * UNIT);
        assert_eq!(r.r[0][1], r.r[0][0]);
    }

    // 枠線は外の円と内の円の間。内側は塗らない
    #[test]
    fn ring_leaves_the_inside() {
        let (w, h) = (36usize, 36usize);
        let mut px = vec![0u32; w * h];
        let all = Bounds { x0: 0, y0: 0, x1: w as i32, y1: h as i32 };
        border(&mut px, w, &circle(32), [3; 4], [0xFF00_00FF; 4], [LineKind::Solid; 4], all);
        assert_eq!(px[18 * w + 18], 0);
        assert_eq!(px[18 * w + 3] & 0xFF, 0xFF);
        let outer = core::f64::consts::PI * 16.0 * 16.0;
        let inner = core::f64::consts::PI * 13.0 * 13.0;
        assert!((sum(&px) - (outer - inner)).abs() < outer * 0.01);
    }

    // 切り抜き: 角の外は元に戻り、中は変わらない
    #[test]
    fn restore_clips_the_corners() {
        let (w, h) = (36usize, 36usize);
        let mut px = vec![0x0010_2030u32; w * h];
        let all = Bounds { x0: 0, y0: 0, x1: w as i32, y1: h as i32 };
        let round = circle(32);
        let mut saved = Vec::new();
        save(&px, w, &round, all, &mut saved);
        raster::fill(&mut px, w, round.b, 0x00FF_FFFF);
        let used = restore(&mut px, w, &round, all, &saved);
        assert_eq!(used, saved.len());
        assert_eq!(px[2 * w + 2], 0x0010_2030);
        assert_eq!(px[18 * w + 18], 0x00FF_FFFF);
        assert_eq!(px[0], 0x0010_2030);
    }

    // 組にした塗りの不透明度は、重なる色の合計ではなく 1 枚の絵としての不透明度になる
    #[test]
    fn group_opacity_blends_once() {
        let (w, h) = (8usize, 4usize);
        let mut px = vec![0x00FF_FFFFu32; w * h];
        let at = Bounds { x0: 0, y0: 0, x1: w as i32, y1: h as i32 };
        let mut saved = Vec::new();
        raster::save(&px, w, at, &mut saved);
        raster::fill(&mut px, w, at, 0x0000_0000); // 組の中身: 黒の上に別の黒
        raster::fill(&mut px, w, Bounds { x0: 2, y0: 0, x1: 4, y1: 4 }, 0x0000_0000);
        raster::mix(&mut px, w, at, &saved, 128);
        // 白と黒の半々（個別に 0.5 ずつ重ねた 0.25 の明るさにはならない）
        assert!(px.iter().all(|&p| (p & 0xFF) == 127 || (p & 0xFF) == 128));
    }
}
