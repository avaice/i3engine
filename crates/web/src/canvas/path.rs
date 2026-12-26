//! 経路（CanvasPath）と、SVG のパス文字列の読み取り

use alloc::vec::Vec;
use core::f64::consts::{FRAC_PI_2, PI, TAU};

use libm::{acos, atan2, ceil, cos, hypot, sin, sqrt, tan};

use super::raster::{IDENT, Mat, apply, invert};

/// 経路。cmds の形は raster::flatten と同じで、座標は変形したあとのもの
#[derive(Clone, Default)]
pub struct Path {
    pub cmds: Vec<f64>,
    start: (f64, f64),
    last: (f64, f64),
    /// 部分経路がある
    open: bool,
}

/// 楕円弧。角度は x 軸から時計回り
pub struct Arc {
    pub center: (f64, f64),
    pub radius: (f64, f64),
    /// 楕円の傾きの (sin, cos)
    pub rotation: (f64, f64),
    pub from: f64,
    pub to: f64,
    pub ccw: bool,
}

pub const UPRIGHT: (f64, f64) = (0.0, 1.0);

impl Arc {
    // 単位円の点を楕円に写す
    fn at(&self, u: f64, v: f64) -> (f64, f64) {
        let (sr, cr) = self.rotation;
        let (px, py) = (self.radius.0 * u, self.radius.1 * v);
        (self.center.0 + cr * px - sr * py, self.center.1 + sr * px + cr * py)
    }
}

impl Path {
    pub fn clear(&mut self) {
        // 大きな経路のメモリは持ち続けない
        self.cmds.clear();
        self.cmds.shrink_to(1 << 12);
        *self = Path { cmds: core::mem::take(&mut self.cmds), ..Path::default() };
    }

    pub fn move_to(&mut self, m: &Mat, x: f64, y: f64) {
        let p = apply(m, x, y);
        self.cmds.extend_from_slice(&[0.0, p.0, p.1]);
        self.start = p;
        self.last = p;
        self.open = true;
    }

    fn ensure(&mut self, m: &Mat, x: f64, y: f64) {
        if !self.open {
            self.move_to(m, x, y);
        }
    }

    pub fn line_to(&mut self, m: &Mat, x: f64, y: f64) {
        if !self.open {
            return self.move_to(m, x, y);
        }
        let p = apply(m, x, y);
        self.cmds.extend_from_slice(&[1.0, p.0, p.1]);
        self.last = p;
    }

    pub fn close(&mut self) {
        if self.open {
            self.cmds.push(3.0);
            self.last = self.start;
        }
    }

    // 変形したあとの点で曲線を足す
    fn curve(&mut self, a: (f64, f64), b: (f64, f64), p: (f64, f64)) {
        self.cmds.extend_from_slice(&[2.0, a.0, a.1, b.0, b.1, p.0, p.1]);
        self.last = p;
    }

    pub fn cubic_to(&mut self, m: &Mat, [x1, y1, x2, y2, x, y]: [f64; 6]) {
        self.ensure(m, x1, y1);
        self.curve(apply(m, x1, y1), apply(m, x2, y2), apply(m, x, y));
    }

    pub fn quad_to(&mut self, m: &Mat, [cx, cy, x, y]: [f64; 4]) {
        self.ensure(m, cx, cy);
        let (c, p, from) = (apply(m, cx, cy), apply(m, x, y), self.last);
        let toward = |a: (f64, f64)| (a.0 + 2.0 / 3.0 * (c.0 - a.0), a.1 + 2.0 / 3.0 * (c.1 - a.1));
        self.curve(toward(from), toward(p), p);
    }

    pub fn rect(&mut self, m: &Mat, [x, y, w, h]: [f64; 4]) {
        self.move_to(m, x, y);
        self.line_to(m, x + w, y);
        self.line_to(m, x + w, y + h);
        self.line_to(m, x, y + h);
        self.close();
        self.move_to(m, x, y);
    }

    /// 今の点から弧の始点まで直線を引いて、弧を足す
    pub fn arc(&mut self, m: &Mat, arc: &Arc) {
        let (x, y) = arc.at(cos(arc.from % TAU), sin(arc.from % TAU));
        self.line_to(m, x, y);
        self.turn(m, arc);
    }

    // 弧だけを足す。今の点は、弧の始点にあること
    fn turn(&mut self, m: &Mat, arc: &Arc) {
        let Arc { from, to, ccw, .. } = *arc;
        let sweep = if ccw {
            if from - to >= TAU {
                -TAU
            } else {
                let sweep = -((from - to) % TAU);
                if sweep > 0.0 { sweep - TAU } else { sweep }
            }
        } else if to - from >= TAU {
            TAU
        } else {
            let sweep = (to - from) % TAU;
            if sweep < 0.0 { sweep + TAU } else { sweep }
        };
        let from = from % TAU;
        let (mut c0, mut s0) = (cos(from), sin(from));
        let n = ceil(sweep.abs() / FRAC_PI_2 - 1e-9).max(1.0);
        let step = sweep / n;
        let k = 4.0 / 3.0 * tan(step / 4.0);
        for i in 1..=n as u32 {
            let t = if f64::from(i) == n { from + sweep } else { from + step * f64::from(i) };
            let (c1, s1) = (cos(t), sin(t));
            let [a, b, p] = [arc.at(c0 - k * s0, s0 + k * c0), arc.at(c1 + k * s1, s1 - k * c1), arc.at(c1, s1)].map(|p| apply(m, p.0, p.1));
            self.curve(a, b, p);
            (c0, s0) = (c1, s1);
        }
    }

    pub fn arc_to(&mut self, m: &Mat, [x1, y1, x2, y2, r]: [f64; 5]) {
        self.ensure(m, x1, y1);
        let Some(back) = invert(m) else { return };
        let (x0, y0) = apply(&back, self.last.0, self.last.1);
        let (ax, ay, bx, by) = (x0 - x1, y0 - y1, x2 - x1, y2 - y1);
        let (la, lb) = (hypot(ax, ay), hypot(bx, by));
        let cross = ax * by - ay * bx;
        if la == 0.0 || lb == 0.0 || r == 0.0 || cross.abs() < 1e-12 * la * lb {
            return self.line_to(m, x1, y1);
        }
        let (ux, uy, vx, vy) = (ax / la, ay / la, bx / lb, by / lb);
        let half = acos((ux * vx + uy * vy).clamp(-1.0, 1.0)) / 2.0;
        let dist = r / tan(half);
        let (t0, t1) = ((x1 + ux * dist, y1 + uy * dist), (x1 + vx * dist, y1 + vy * dist));
        let (mx, my) = (ux + vx, uy + vy);
        let len = hypot(mx, my);
        let far = r / sin(half);
        let center = (x1 + mx / len * far, y1 + my / len * far);
        self.line_to(m, t0.0, t0.1);
        let angle = |p: (f64, f64)| atan2(p.1 - center.1, p.0 - center.0);
        // ここで弧の始点へもう一度線を引くと、誤差だけの長さの線分に継ぎ目が付く
        self.turn(m, &Arc { center, radius: (r, r), rotation: UPRIGHT, from: angle(t0), to: angle(t1), ccw: cross > 0.0 });
    }

    /// radii は左上・右上・右下・左下の (x, y)
    pub fn round_rect(&mut self, m: &Mat, [mut x, mut y, mut w, mut h]: [f64; 4], radii: [(f64, f64); 4]) {
        let [mut ul, mut ur, mut lr, mut ll] = radii;
        if w < 0.0 {
            x += w;
            w = -w;
            core::mem::swap(&mut ul, &mut ur);
            core::mem::swap(&mut ll, &mut lr);
        }
        if h < 0.0 {
            y += h;
            h = -h;
            core::mem::swap(&mut ul, &mut ll);
            core::mem::swap(&mut ur, &mut lr);
        }
        let scale = (w / (ul.0 + ur.0)).min(w / (ll.0 + lr.0)).min(h / (ul.1 + ll.1)).min(h / (ur.1 + lr.1));
        if scale < 1.0 {
            for r in [&mut ul, &mut ur, &mut lr, &mut ll] {
                *r = (r.0 * scale, r.1 * scale);
            }
        }
        let corner = |path: &mut Path, center: (f64, f64), radius: (f64, f64), from: f64| {
            if radius != (0.0, 0.0) {
                path.turn(m, &Arc { center, radius, rotation: UPRIGHT, from, to: from + FRAC_PI_2, ccw: false });
            }
        };
        self.move_to(m, x + ul.0, y);
        self.line_to(m, x + w - ur.0, y);
        corner(self, (x + w - ur.0, y + ur.1), ur, -FRAC_PI_2);
        self.line_to(m, x + w, y + h - lr.1);
        corner(self, (x + w - lr.0, y + h - lr.1), lr, 0.0);
        self.line_to(m, x + ll.0, y + h);
        corner(self, (x + ll.0, y + h - ll.1), ll, FRAC_PI_2);
        self.line_to(m, x, y + ul.1);
        corner(self, (x + ul.0, y + ul.1), ul, PI);
        self.close();
        self.move_to(m, x, y);
    }

    /// m で動かした cmds
    pub fn moved(&self, m: &Mat) -> Vec<f64> {
        let mut out = self.cmds.clone();
        let mut i = 0;
        while i < out.len() {
            let points = [1, 1, 3, 0][out[i] as usize];
            for p in out[i + 1..i + 1 + points * 2].chunks_exact_mut(2) {
                (p[0], p[1]) = apply(m, p[0], p[1]);
            }
            i += 1 + points * 2;
        }
        out
    }

    pub fn add(&mut self, other: &Path, m: &Mat) {
        if other.cmds.is_empty() {
            return;
        }
        self.cmds.append(&mut other.moved(m));
        self.start = apply(m, other.start.0, other.start.1);
        self.last = apply(m, other.last.0, other.last.1);
        self.open = other.open;
    }

    /// SVG のパス文字列。文法の誤りがあれば、その手前まで。cmds が limit 個を超えたら None
    pub fn parse(text: &str, limit: usize) -> Option<Path> {
        let mut path = Path::default();
        let mut scan = Scan { text: text.as_bytes(), pos: 0 };
        let (mut cur, mut start, mut ctrl) = ((0.0, 0.0), (0.0, 0.0), (0.0, 0.0));
        let (mut cmd, mut prev) = (0u8, 0u8);
        loop {
            if path.cmds.len() > limit {
                return None;
            }
            scan.space();
            let Some(&byte) = scan.text.get(scan.pos) else { break };
            if byte.is_ascii_alphabetic() {
                cmd = byte;
                scan.pos += 1;
                scan.space();
            } else {
                scan.comma();
                cmd = match cmd {
                    0 | b'Z' | b'z' => break,
                    b'M' => b'L',
                    b'm' => b'l',
                    other => other,
                };
            }
            let kind = cmd.to_ascii_uppercase();
            if prev == 0 && kind != b'M' {
                break;
            }
            let count = match kind {
                b'M' | b'L' | b'T' => 2,
                b'H' | b'V' => 1,
                b'C' => 6,
                b'S' | b'Q' => 4,
                b'A' => 7,
                b'Z' => 0,
                _ => break,
            };
            let mut v = [0.0; 7];
            let complete = v[..count].iter_mut().enumerate().all(|(i, v)| {
                if i > 0 {
                    scan.comma();
                }
                let read = if kind == b'A' && matches!(i, 3 | 4) { scan.flag() } else { scan.number() };
                read.map(|n| *v = n).is_some()
            });
            if !complete {
                break;
            }
            let base = if cmd.is_ascii_lowercase() { cur } else { (0.0, 0.0) };
            let at = |i: usize| (v[i] + base.0, v[i + 1] + base.1);
            // S・T は、直前が同じ種類の曲線なら、その制御点を折り返す
            let mirrored = |same: [u8; 2]| if same.contains(&prev) { (2.0 * cur.0 - ctrl.0, 2.0 * cur.1 - ctrl.1) } else { cur };
            match kind {
                b'M' => {
                    cur = at(0);
                    start = cur;
                    path.move_to(&IDENT, cur.0, cur.1);
                }
                b'L' => {
                    cur = at(0);
                    path.line_to(&IDENT, cur.0, cur.1);
                }
                b'H' => {
                    cur.0 = v[0] + base.0;
                    path.line_to(&IDENT, cur.0, cur.1);
                }
                b'V' => {
                    cur.1 = v[0] + base.1;
                    path.line_to(&IDENT, cur.0, cur.1);
                }
                b'C' | b'S' => {
                    let (first, rest) = if kind == b'C' { (at(0), 2) } else { (mirrored([b'C', b'S']), 0) };
                    ctrl = at(rest);
                    cur = at(rest + 2);
                    path.curve(first, ctrl, cur);
                }
                b'Q' | b'T' => {
                    let (c, rest) = if kind == b'Q' { (at(0), 2) } else { (mirrored([b'Q', b'T']), 0) };
                    ctrl = c;
                    cur = at(rest);
                    path.quad_to(&IDENT, [c.0, c.1, cur.0, cur.1]);
                }
                b'A' => {
                    let to = at(5);
                    path.svg_arc(cur, (v[0], v[1]), v[2], v[3] != 0.0, v[4] != 0.0, to);
                    cur = to;
                }
                _ => {
                    path.close();
                    cur = start;
                }
            }
            prev = kind;
        }
        Some(path)
    }

    fn svg_arc(&mut self, from: (f64, f64), radius: (f64, f64), degrees: f64, large: bool, sweep: bool, to: (f64, f64)) {
        if from == to {
            return;
        }
        let (mut rx, mut ry) = (radius.0.abs(), radius.1.abs());
        if rx == 0.0 || ry == 0.0 {
            return self.line_to(&IDENT, to.0, to.1);
        }
        let phi = degrees * PI / 180.0;
        let (s, c) = (sin(phi), cos(phi));
        let (dx, dy) = ((from.0 - to.0) / 2.0, (from.1 - to.1) / 2.0);
        let (x, y) = (c * dx + s * dy, c * dy - s * dx);
        let lambda = x * x / (rx * rx) + y * y / (ry * ry);
        if lambda > 1.0 {
            rx *= sqrt(lambda);
            ry *= sqrt(lambda);
        }
        let den = rx * rx * y * y + ry * ry * x * x;
        let co = sqrt(((rx * rx * ry * ry - den) / den).max(0.0));
        let co = if large == sweep { -co } else { co };
        let (cx, cy) = (co * rx * y / ry, -co * ry * x / rx);
        let center = (c * cx - s * cy + (from.0 + to.0) / 2.0, s * cx + c * cy + (from.1 + to.1) / 2.0);
        let (u, v) = (((x - cx) / rx, (y - cy) / ry), ((-x - cx) / rx, (-y - cy) / ry));
        let start = atan2(u.1, u.0);
        let mut turn = atan2(u.0 * v.1 - u.1 * v.0, u.0 * v.0 + u.1 * v.1);
        if !sweep && turn > 0.0 {
            turn -= TAU;
        } else if sweep && turn < 0.0 {
            turn += TAU;
        }
        self.arc(&IDENT, &Arc { center, radius: (rx, ry), rotation: (s, c), from: start, to: start + turn, ccw: !sweep });
    }
}

struct Scan<'a> {
    text: &'a [u8],
    pos: usize,
}

impl Scan<'_> {
    fn space(&mut self) {
        while self.text.get(self.pos).is_some_and(u8::is_ascii_whitespace) {
            self.pos += 1;
        }
    }

    // 空白と、多くて 1 つのカンマ
    fn comma(&mut self) {
        self.space();
        if self.text.get(self.pos) == Some(&b',') {
            self.pos += 1;
            self.space();
        }
    }

    fn flag(&mut self) -> Option<f64> {
        let digit = self.text.get(self.pos).filter(|b| matches!(b, b'0' | b'1'))?;
        self.pos += 1;
        Some(f64::from(digit - b'0'))
    }

    fn digits(&self, mut at: usize) -> usize {
        while self.text.get(at).is_some_and(u8::is_ascii_digit) {
            at += 1;
        }
        at
    }

    fn number(&mut self) -> Option<f64> {
        let sign = |at: usize| at + usize::from(matches!(self.text.get(at), Some(b'+' | b'-')));
        let begin = sign(self.pos);
        let mut end = self.digits(begin);
        let mut any = end > begin;
        if self.text.get(end) == Some(&b'.') {
            let frac = self.digits(end + 1);
            // "1." の点は数に含める
            any |= frac > end + 1;
            end = frac;
        }
        if !any {
            return None;
        }
        if matches!(self.text.get(end), Some(b'e' | b'E')) {
            let exp = sign(end + 1);
            let stop = self.digits(exp);
            if stop > exp {
                end = stop;
            }
        }
        let n = core::str::from_utf8(&self.text[self.pos..end]).ok()?.parse::<f64>().ok()?;
        self.pos = end;
        n.is_finite().then_some(n)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn svg_paths() {
        let parse = |text| Path::parse(text, 1000).unwrap().cmds;
        assert_eq!(parse("M1 2L3,4z"), [0.0, 1.0, 2.0, 1.0, 3.0, 4.0, 3.0]);
        assert_eq!(parse("m1-2 1.5.5"), [0.0, 1.0, -2.0, 1.0, 2.5, -1.5]);
        assert_eq!(parse(" M 1 2 L\n3 , 4 5 6 h 1 Z "), parse("M1 2L3 4 5 6h1z"));
        assert_eq!(parse("M 0 0 A 5 5 0 0 1 10 0").len(), parse("M0 0A5 5 0 0 1 10 0").len());
        assert_eq!(parse("M1 2 L 3 4 5 x"), [0.0, 1.0, 2.0, 1.0, 3.0, 4.0]);
        assert_eq!(parse("M ,1 2"), [0.0; 0]);
        assert_eq!(parse("L1 2"), [0.0; 0]);
        assert_eq!(parse("M0 0C1 1 2 2 3 3S5 5 6 6")[10..14], [2.0, 4.0, 4.0, 5.0][..]);
        // フラグは区切らずに書ける
        assert_eq!(parse("M0 0a5 5 0 0110 0"), parse("M0 0a5 5 0 0 1 10 0"));
        assert!(Path::parse("M0 0h1h1", 6).is_none());
    }
}
