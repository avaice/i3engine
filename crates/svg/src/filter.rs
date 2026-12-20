//! filter 要素: 要素を描いた面（乗算済みの RGBA）に、基本の効果を順に掛ける

use alloc::string::String;
use alloc::vec::Vec;

use tiny_skia::{Pixmap, Rect};

use crate::render::{At, Renderer};
use crate::style::{Paint, Style};
use crate::value::{self, Rgba, Unit};

const MAX_PRIMITIVES: usize = 32; // 1 つの filter の効果の数
const MAX_SIGMA: f32 = 400.0; // ぼかしの標準偏差（画素）
const MAX_RADIUS: i32 = 64; // morphology の半径（画素）

/// 領域の中だけの画像。乗算済みの RGBA
#[derive(Clone)]
struct Img {
    w: usize,
    h: usize,
    d: Vec<u8>,
}

impl Img {
    fn new(w: usize, h: usize) -> Img {
        Img { w, h, d: alloc::vec![0; w * h * 4] }
    }
}

fn mul(a: u32, b: u32) -> u8 {
    ((a * b + 127) / 255) as u8
}

/// sRGB と線形の相互の変換表
struct Tables {
    to_linear: [u8; 256],
    to_srgb: [u8; 256],
}

impl Tables {
    fn new() -> Tables {
        let mut t = Tables { to_linear: [0; 256], to_srgb: [0; 256] };
        for i in 0..256 {
            let c = i as f32 / 255.0;
            let l = if c <= 0.04045 { c / 12.92 } else { libm::powf((c + 0.055) / 1.055, 2.4) };
            t.to_linear[i] = (l * 255.0 + 0.5) as u8;
            let s = if c <= 0.0031308 { c * 12.92 } else { 1.055 * libm::powf(c, 1.0 / 2.4) - 0.055 };
            t.to_srgb[i] = (s * 255.0 + 0.5).clamp(0.0, 255.0) as u8;
        }
        t
    }

    // 乗算済みの色を、表で写す
    fn map(&self, img: &mut Img, table: &[u8; 256]) {
        for p in img.d.chunks_exact_mut(4) {
            let a = p[3] as u32;
            if a == 0 {
                continue;
            }
            let alpha = p[3];
            for c in &mut p[..3] {
                let straight = ((*c as u32 * 255 + a / 2) / a).min(255);
                *c = mul(table[straight as usize] as u32, a).min(alpha);
            }
        }
    }
}

// 1 方向の箱ぼかし。窓は [i - left, i + right]、外は 0
fn box_blur(src: &[u8], dst: &mut [u8], w: usize, h: usize, left: usize, right: usize, vertical: bool) {
    let (len, lines, step, line_step) = if vertical { (h, w, w * 4, 4) } else { (w, h, 4, w * 4) };
    let size = (left + right + 1) as u32;
    for line in 0..lines {
        let base = line * line_step;
        for ch in 0..4 {
            let at = |i: usize| base + i * step + ch;
            let mut sum = 0u32;
            for i in 0..right.min(len.saturating_sub(1)) + 1 {
                sum += src[at(i)] as u32;
            }
            for i in 0..len {
                dst[at(i)] = ((sum + size / 2) / size) as u8;
                if i + right + 1 < len {
                    sum += src[at(i + right + 1)] as u32;
                }
                if i >= left {
                    sum -= src[at(i - left)] as u32;
                }
            }
        }
    }
}

// 小さい標準偏差のための、ガウス関数そのものの畳み込み
fn gauss(src: &[u8], dst: &mut [u8], w: usize, h: usize, sigma: f32, vertical: bool) {
    let radius = (sigma * 3.0 + 0.5) as i32 + 1;
    let mut kernel: Vec<f32> = (-radius..=radius).map(|i| libm::expf(-(i * i) as f32 / (2.0 * sigma * sigma))).collect();
    let total: f32 = kernel.iter().sum();
    kernel.iter_mut().for_each(|k| *k /= total);
    let (len, lines, step, line_step) = if vertical { (h, w, w * 4, 4) } else { (w, h, 4, w * 4) };
    for line in 0..lines {
        let base = line * line_step;
        for i in 0..len {
            for ch in 0..4 {
                let mut sum = 0.0;
                for (k, weight) in kernel.iter().enumerate() {
                    let j = i as i32 + k as i32 - radius;
                    if j >= 0 && (j as usize) < len {
                        sum += weight * src[base + j as usize * step + ch] as f32;
                    }
                }
                dst[base + i * step + ch] = (sum + 0.5) as u8;
            }
        }
    }
}

fn blur_axis(img: &mut Img, sigma: f32, vertical: bool) {
    if !(sigma > 0.0) {
        return;
    }
    let sigma = sigma.min(MAX_SIGMA);
    let mut spare = alloc::vec![0u8; img.d.len()];
    let (w, h) = (img.w, img.h);
    if sigma < 2.0 {
        gauss(&img.d, &mut spare, w, h, sigma, vertical);
        img.d.copy_from_slice(&spare);
        return;
    }
    let d = (sigma * 3.0 * 2.506_628_3 / 4.0 + 0.5) as usize;
    let passes: [(usize, usize); 3] = if d % 2 == 1 { [((d - 1) / 2, (d - 1) / 2); 3] } else { [(d / 2, d / 2 - 1), (d / 2 - 1, d / 2), (d / 2, d / 2)] };
    for (left, right) in passes {
        box_blur(&img.d, &mut spare, w, h, left, right, vertical);
        core::mem::swap(&mut img.d, &mut spare);
    }
}

fn blur(img: &mut Img, sx: f32, sy: f32) {
    blur_axis(img, sx, false);
    blur_axis(img, sy, true);
}

fn offset(img: &Img, dx: i32, dy: i32) -> Img {
    let mut out = Img::new(img.w, img.h);
    for y in 0..img.h as i32 {
        let sy = y - dy;
        if sy < 0 || sy >= img.h as i32 {
            continue;
        }
        for x in 0..img.w as i32 {
            let sx = x - dx;
            if sx >= 0 && sx < img.w as i32 {
                let (to, from) = ((y as usize * img.w + x as usize) * 4, (sy as usize * img.w + sx as usize) * 4);
                out.d[to..to + 4].copy_from_slice(&img.d[from..from + 4]);
            }
        }
    }
    out
}

fn over(top: &Img, bottom: &mut Img) {
    for (b, t) in bottom.d.chunks_exact_mut(4).zip(top.d.chunks_exact(4)) {
        let k = 255 - t[3] as u32;
        for i in 0..4 {
            b[i] = (t[i] as u32 + mul(b[i] as u32, k) as u32).min(255) as u8;
        }
    }
}

// 乗算済みの 1 画素を、0〜1 の straight な (r, g, b, a) にする
fn straight(p: &[u8]) -> [f32; 4] {
    let a = p[3] as f32 / 255.0;
    if p[3] == 0 {
        return [0.0; 4];
    }
    [p[0] as f32 / p[3] as f32, p[1] as f32 / p[3] as f32, p[2] as f32 / p[3] as f32, a].map(|v| v.min(1.0))
}

fn put(p: &mut [u8], c: [f32; 4]) {
    let a = c[3].clamp(0.0, 1.0);
    let q = |v: f32| ((v.clamp(0.0, 1.0) * a) * 255.0 + 0.5) as u8;
    p[0] = q(c[0]);
    p[1] = q(c[1]);
    p[2] = q(c[2]);
    p[3] = (a * 255.0 + 0.5) as u8;
}

fn color_matrix(img: &mut Img, m: &[f32; 20]) {
    let mut last = ([0u8; 4], [0u8; 4]);
    for p in img.d.chunks_exact_mut(4) {
        if p[..4] != last.0 {
            let key = [p[0], p[1], p[2], p[3]];
            let c = straight(p);
            let row = |r: usize| m[r * 5] * c[0] + m[r * 5 + 1] * c[1] + m[r * 5 + 2] * c[2] + m[r * 5 + 3] * c[3] + m[r * 5 + 4];
            let mut out = [0u8; 4];
            put(&mut out, [row(0), row(1), row(2), row(3)]);
            last = (key, out);
        }
        p.copy_from_slice(&last.1);
    }
}

fn arithmetic(a: &Img, b: &Img, k: [f32; 4]) -> Img {
    let mut out = Img::new(a.w, a.h);
    for ((o, x), y) in out.d.chunks_exact_mut(4).zip(a.d.chunks_exact(4)).zip(b.d.chunks_exact(4)) {
        let f = |v: u8| v as f32 / 255.0;
        let al = (k[0] * f(x[3]) * f(y[3]) + k[1] * f(x[3]) + k[2] * f(y[3]) + k[3]).clamp(0.0, 1.0);
        for i in 0..3 {
            let v = k[0] * f(x[i]) * f(y[i]) + k[1] * f(x[i]) + k[2] * f(y[i]) + k[3];
            o[i] = (v.clamp(0.0, al) * 255.0 + 0.5) as u8;
        }
        o[3] = (al * 255.0 + 0.5) as u8;
    }
    out
}

fn composite(op: &str, a: &Img, b: &Img) -> Img {
    let mut out = Img::new(a.w, a.h);
    for ((o, x), y) in out.d.chunks_exact_mut(4).zip(a.d.chunks_exact(4)).zip(b.d.chunks_exact(4)) {
        let (xa, ya) = (x[3] as u32, y[3] as u32);
        // 結果 = x * fx + y * fy
        let (fx, fy) = match op {
            "in" => (ya, 0),
            "out" => (255 - ya, 0),
            "atop" => (ya, 255 - xa),
            "xor" => (255 - ya, 255 - xa),
            _ => (255, 255 - xa),
        };
        for i in 0..4 {
            o[i] = (mul(x[i] as u32, fx) as u32 + mul(y[i] as u32, fy) as u32).min(255) as u8;
        }
    }
    out
}

fn blend_channel(mode: &str, cb: f32, cs: f32) -> f32 {
    match mode {
        "multiply" => cb * cs,
        "screen" => cb + cs - cb * cs,
        "darken" => cb.min(cs),
        "lighten" => cb.max(cs),
        "overlay" => blend_channel("hard-light", cs, cb),
        "hard-light" => {
            if cs <= 0.5 { cb * 2.0 * cs } else { cb + (2.0 * cs - 1.0) - cb * (2.0 * cs - 1.0) }
        }
        "color-dodge" => {
            if cb == 0.0 { 0.0 } else if cs >= 1.0 { 1.0 } else { (cb / (1.0 - cs)).min(1.0) }
        }
        "color-burn" => {
            if cb >= 1.0 { 1.0 } else if cs <= 0.0 { 0.0 } else { 1.0 - ((1.0 - cb) / cs).min(1.0) }
        }
        "soft-light" => {
            if cs <= 0.5 {
                cb - (1.0 - 2.0 * cs) * cb * (1.0 - cb)
            } else {
                let d = if cb <= 0.25 { ((16.0 * cb - 12.0) * cb + 4.0) * cb } else { libm::sqrtf(cb) };
                cb + (2.0 * cs - 1.0) * (d - cb)
            }
        }
        "difference" => (cb - cs).abs(),
        "exclusion" => cb + cs - 2.0 * cb * cs,
        _ => cs,
    }
}

// in（上）を in2（下）に混ぜる
fn blend(mode: &str, top: &Img, bottom: &Img) -> Img {
    let mut out = Img::new(top.w, top.h);
    for ((o, s), b) in out.d.chunks_exact_mut(4).zip(top.d.chunks_exact(4)).zip(bottom.d.chunks_exact(4)) {
        let (cs, cb) = (straight(s), straight(b));
        let (a_s, a_b) = (cs[3], cb[3]);
        let ar = a_s + a_b - a_s * a_b;
        let mut r = [0.0f32; 4];
        for i in 0..3 {
            let v = (1.0 - a_b) * a_s * cs[i] + (1.0 - a_s) * a_b * cb[i] + a_s * a_b * blend_channel(mode, cb[i], cs[i]);
            o[i] = (v.clamp(0.0, 1.0) * 255.0 + 0.5) as u8;
            r[i] = v;
        }
        o[3] = (ar * 255.0 + 0.5) as u8;
        let alpha = o[3];
        for c in &mut o[..3] {
            *c = (*c).min(alpha);
        }
    }
    out
}

fn morphology(img: &Img, rx: i32, ry: i32, dilate: bool) -> Img {
    let pass = |src: &Img, r: i32, vertical: bool| {
        let mut out = Img::new(src.w, src.h);
        let (w, h) = (src.w as i32, src.h as i32);
        for y in 0..h {
            for x in 0..w {
                let mut m = [if dilate { 0u8 } else { 255u8 }; 4];
                for k in -r..=r {
                    let (sx, sy) = if vertical { (x, y + k) } else { (x + k, y) };
                    let p = if sx < 0 || sy < 0 || sx >= w || sy >= h {
                        [0u8; 4]
                    } else {
                        let i = (sy as usize * src.w + sx as usize) * 4;
                        [src.d[i], src.d[i + 1], src.d[i + 2], src.d[i + 3]]
                    };
                    for c in 0..4 {
                        m[c] = if dilate { m[c].max(p[c]) } else { m[c].min(p[c]) };
                    }
                }
                let i = (y as usize * src.w + x as usize) * 4;
                out.d[i..i + 4].copy_from_slice(&m);
            }
        }
        out
    };
    let a = if rx > 0 { pass(img, rx, false) } else { img.clone() };
    if ry > 0 { pass(&a, ry, true) } else { a }
}

// feComponentTransfer の 1 本の関数を 256 段の表にする
fn transfer_table(node: u32, r: &Renderer) -> Option<[u8; 256]> {
    let doc = r.doc;
    let kind = doc.attr(node, "type")?;
    let num = |name: &str, default: f32| doc.attr(node, name).and_then(value::number).unwrap_or(default);
    let mut values = [0.0f32; 64];
    let count = doc.attr(node, "tableValues").map_or(0, |t| value::numbers(t, &mut values));
    let mut table = [0u8; 256];
    for (i, out) in table.iter_mut().enumerate() {
        let c = i as f32 / 255.0;
        let v = match kind {
            "identity" => c,
            "table" if count > 0 => {
                let n = count - 1;
                if n == 0 {
                    values[0]
                } else {
                    let k = ((c * n as f32) as usize).min(n - 1);
                    values[k] + (c - k as f32 / n as f32) * n as f32 * (values[k + 1] - values[k])
                }
            }
            "discrete" if count > 0 => values[((c * count as f32) as usize).min(count - 1)],
            "linear" => num("slope", 1.0) * c + num("intercept", 0.0),
            "gamma" => num("amplitude", 1.0) * libm::powf(c, num("exponent", 1.0)) + num("offset", 0.0),
            _ => c,
        };
        *out = (v.clamp(0.0, 1.0) * 255.0 + 0.5) as u8;
    }
    Some(table)
}

fn transfer(img: &mut Img, tables: &[Option<[u8; 256]>; 4]) {
    for p in img.d.chunks_exact_mut(4) {
        let c = straight(p);
        let f = |i: usize| match &tables[i] {
            Some(t) => t[(c[i] * 255.0 + 0.5) as usize] as f32 / 255.0,
            None => c[i],
        };
        put(p, [f(0), f(1), f(2), f(3)]);
    }
}

impl<'d> Renderer<'d> {
    // 色の指定（currentColor を含む）。flood-opacity を掛ける
    fn flood_color(&self, style: &Style<'d>) -> Rgba {
        let c = match style.flood {
            Paint::Color(c) => c,
            Paint::Current => style.color,
            _ => Rgba::BLACK,
        };
        Rgba(c.0, c.1, c.2, (c.3 as f32 * style.flood_opacity.clamp(0.0, 1.0) + 0.5) as u8)
    }

    fn flood_image(&self, w: usize, h: usize, c: Rgba) -> Img {
        let mut img = Img::new(w, h);
        let a = c.3 as u32;
        let px = [mul(c.0 as u32, a), mul(c.1 as u32, a), mul(c.2 as u32, a), c.3];
        for p in img.d.chunks_exact_mut(4) {
            p.copy_from_slice(&px);
        }
        img
    }

    /// layer（出力と同じ大きさの面）に、filter 要素 id の効果を掛ける。bounds は要素の外接矩形（要素の座標）
    pub(crate) fn apply_filter(&mut self, id: &str, layer: &mut Pixmap, at: At, bounds: Option<Rect>) {
        let doc = self.doc;
        let Some(&node) = self.ids.get(id) else {
            self.skipped.reference += 1;
            return;
        };
        if doc.nodes[node as usize].name != "filter" {
            self.skipped.reference += 1;
            return;
        }
        // href でつなぐ先からは、子と属性を借りる（ここでは子のあるほうを使う）
        let mut source = node;
        for _ in 0..4 {
            if doc.children(source).any(|c| crate::render::is_primitive(doc.nodes[c as usize].name)) {
                break;
            }
            match doc.href(source).and_then(|h| h.trim().strip_prefix('#')).and_then(|id| self.ids.get(id).copied()) {
                Some(next) if doc.nodes[next as usize].name == "filter" => source = next,
                _ => break,
            }
        }
        let attr = |name: &str| doc.attr(node, name).or_else(|| doc.attr(source, name));
        let (cw, ch) = (layer.width() as f32, layer.height() as f32);
        let ts = at.ts;
        let bbox_units = attr("filterUnits") != Some("userSpaceOnUse");
        let prim_bbox = attr("primitiveUnits") == Some("objectBoundingBox");
        // 領域（要素の座標）
        let region = match (bbox_units, bounds) {
            (true, Some(b)) => {
                let f = |name: &str, default: f32| {
                    attr(name).and_then(value::length).map_or(default, |l| if l.unit == Unit::Percent { l.value / 100.0 } else { l.value })
                };
                let (x, y, w, h) = (f("x", -0.1), f("y", -0.1), f("width", 1.2), f("height", 1.2));
                Rect::from_xywh(b.x() + x * b.width(), b.y() + y * b.height(), w * b.width(), h * b.height())
            }
            (true, None) => None,
            (false, _) => {
                let v = at.viewport;
                // 割合は、ビューポートの左上から測る
                let f = |name: &str, base: f32, origin: f32, default: f32| match attr(name).and_then(value::length) {
                    Some(l) if l.unit == Unit::Px => l.value,
                    Some(l) => origin + l.resolve(base),
                    None => origin + default * base,
                };
                Rect::from_xywh(f("x", v.width, v.x, -0.1), f("y", v.height, v.y, -0.1), f("width", v.width, 0.0, 1.2), f("height", v.height, 0.0, 1.2))
            }
        };
        let corners = |r: Rect| {
            let mut p = [tiny_skia::Point::from_xy(r.left(), r.top()), tiny_skia::Point::from_xy(r.right(), r.top()), tiny_skia::Point::from_xy(r.left(), r.bottom()), tiny_skia::Point::from_xy(r.right(), r.bottom())];
            ts.map_points(&mut p);
            let xs = p.map(|q| q.x);
            let ys = p.map(|q| q.y);
            [xs.iter().cloned().fold(f32::MAX, f32::min), ys.iter().cloned().fold(f32::MAX, f32::min), xs.iter().cloned().fold(f32::MIN, f32::max), ys.iter().cloned().fold(f32::MIN, f32::max)]
        };
        let device = match region {
            Some(r) => corners(r),
            None => [0.0, 0.0, cw, ch],
        };
        if !device.iter().all(|v| v.is_finite()) {
            return;
        }
        let x0 = (libm::floorf(device[0]).max(0.0)) as usize;
        let y0 = (libm::floorf(device[1]).max(0.0)) as usize;
        let x1 = (libm::ceilf(device[2]).min(cw)).max(0.0) as usize;
        let y1 = (libm::ceilf(device[3]).min(ch)).max(0.0) as usize;
        let ready = x1 > x0 && y1 > y0;
        if !ready {
            layer.fill(tiny_skia::Color::TRANSPARENT);
            return;
        }
        let (w, h) = (x1 - x0, y1 - y0);
        // 要素の座標の長さ 1 が、画素のいくつか
        let unit_x = libm::hypotf(ts.sx, ts.ky);
        let unit_y = libm::hypotf(ts.kx, ts.sy);
        let (bw, bh) = bounds.map_or((1.0, 1.0), |b| (b.width(), b.height()));
        let (kx, ky) = if prim_bbox { (unit_x * bw, unit_y * bh) } else { (unit_x, unit_y) };

        // 入力の面を切り出す
        let mut source_graphic = Img::new(w, h);
        let data = layer.data();
        let stride = layer.width() as usize * 4;
        for row in 0..h {
            let from = (y0 + row) * stride + x0 * 4;
            source_graphic.d[row * w * 4..(row + 1) * w * 4].copy_from_slice(&data[from..from + w * 4]);
        }
        let tables = Tables::new();
        let mut results: Vec<(String, Img)> = Vec::new();
        let mut last: Option<usize> = None;
        let mut count = 0;
        for prim in doc.children(source) {
            let name = doc.nodes[prim as usize].name;
            if !crate::render::is_primitive(name) {
                continue;
            }
            count += 1;
            if count > MAX_PRIMITIVES {
                self.skipped.limit += 1;
                break;
            }
            let style = self.inherited_style(prim);
            let pick = |key: &str, results: &[(String, Img)], last: Option<usize>| -> Img {
                match doc.attr(prim, key).map(str::trim) {
                    Some("SourceGraphic") => source_graphic.clone(),
                    Some("SourceAlpha") => {
                        let mut img = source_graphic.clone();
                        for p in img.d.chunks_exact_mut(4) {
                            p[0] = 0;
                            p[1] = 0;
                            p[2] = 0;
                        }
                        img
                    }
                    Some("BackgroundImage" | "BackgroundAlpha" | "FillPaint" | "StrokePaint") => Img::new(w, h),
                    Some(n) if results.iter().any(|(r, _)| r == n) => results.iter().rev().find(|(r, _)| r == n).map(|(_, i)| i.clone()).unwrap_or_else(|| Img::new(w, h)),
                    _ => match last {
                        Some(i) => results[i].1.clone(),
                        None => source_graphic.clone(),
                    },
                }
            };
            let num = |name: &str, default: f32| doc.attr(prim, name).and_then(value::number).unwrap_or(default);
            let pair = |name: &str, default: [f32; 2]| {
                let mut v = [0.0f32; 2];
                match doc.attr(prim, name).map_or(0, |t| value::numbers(t, &mut v)) {
                    0 => default,
                    1 => [v[0], v[0]],
                    _ => v,
                }
            };
            let linear = style.linear;
            let mut input = pick("in", &results, last);
            let mut out = match name {
                "feGaussianBlur" => {
                    let [sx, sy] = pair("stdDeviation", [0.0, 0.0]);
                    // 負の値は 0 と同じ（その軸はぼかさない）
                    let (sx, sy) = (sx.max(0.0), sy.max(0.0));
                    if sx == 0.0 && sy == 0.0 {
                        input
                    } else {
                        if linear {
                            tables.map(&mut input, &tables.to_linear);
                        }
                        blur(&mut input, sx * kx, sy * ky);
                        if linear {
                            tables.map(&mut input, &tables.to_srgb);
                        }
                        input
                    }
                }
                "feOffset" => offset(&input, libm::roundf(num("dx", 0.0) * kx) as i32, libm::roundf(num("dy", 0.0) * ky) as i32),
                "feFlood" => self.flood_image(w, h, self.flood_color(&style)),
                "feMerge" => {
                    let mut out = Img::new(w, h);
                    let nodes: Vec<u32> = doc.children(prim).filter(|&c| doc.nodes[c as usize].name == "feMergeNode").take(MAX_PRIMITIVES).collect();
                    if linear {
                        tables.map(&mut out, &tables.to_linear);
                    }
                    for n in nodes {
                        let key = doc.attr(n, "in").map(str::trim);
                        let mut img = match key {
                            Some("SourceGraphic") => source_graphic.clone(),
                            Some("SourceAlpha") => {
                                let mut img = source_graphic.clone();
                                img.d.chunks_exact_mut(4).for_each(|p| p[..3].fill(0));
                                img
                            }
                            Some(k) if results.iter().any(|(r, _)| r == k) => results.iter().rev().find(|(r, _)| r == k).map(|(_, i)| i.clone()).unwrap_or_else(|| Img::new(w, h)),
                            Some("BackgroundImage" | "BackgroundAlpha" | "FillPaint" | "StrokePaint") => Img::new(w, h),
                            _ => match last {
                                Some(i) => results[i].1.clone(),
                                None => source_graphic.clone(),
                            },
                        };
                        if linear {
                            tables.map(&mut img, &tables.to_linear);
                        }
                        over(&img, &mut out);
                    }
                    if linear {
                        tables.map(&mut out, &tables.to_srgb);
                    }
                    out
                }
                "feColorMatrix" => {
                    let mut m = [0.0f32; 20];
                    let mut v = [0.0f32; 20];
                    let n = doc.attr(prim, "values").map_or(0, |t| value::numbers(t, &mut v));
                    let identity = [1.0, 0.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0];
                    m.copy_from_slice(&identity);
                    match doc.attr(prim, "type").map(str::trim).unwrap_or("matrix") {
                        "matrix" if n == 20 => m = v,
                        "saturate" => {
                            let s = if n >= 1 { v[0] } else { 1.0 };
                            m = [
                                0.213 + 0.787 * s, 0.715 - 0.715 * s, 0.072 - 0.072 * s, 0.0, 0.0,
                                0.213 - 0.213 * s, 0.715 + 0.285 * s, 0.072 - 0.072 * s, 0.0, 0.0,
                                0.213 - 0.213 * s, 0.715 - 0.715 * s, 0.072 + 0.928 * s, 0.0, 0.0,
                                0.0, 0.0, 0.0, 1.0, 0.0,
                            ];
                        }
                        "hueRotate" => {
                            let a = if n >= 1 { v[0] } else { 0.0 } * core::f32::consts::PI / 180.0;
                            let (s, c) = (libm::sinf(a), libm::cosf(a));
                            m = [
                                0.213 + c * 0.787 - s * 0.213, 0.715 - c * 0.715 - s * 0.715, 0.072 - c * 0.072 + s * 0.928, 0.0, 0.0,
                                0.213 - c * 0.213 + s * 0.143, 0.715 + c * 0.285 + s * 0.140, 0.072 - c * 0.072 - s * 0.283, 0.0, 0.0,
                                0.213 - c * 0.213 - s * 0.787, 0.715 - c * 0.715 + s * 0.715, 0.072 + c * 0.928 + s * 0.072, 0.0, 0.0,
                                0.0, 0.0, 0.0, 1.0, 0.0,
                            ];
                        }
                        "luminanceToAlpha" => {
                            m = [0.0; 20];
                            m[15] = 0.2125;
                            m[16] = 0.7154;
                            m[17] = 0.0721;
                        }
                        _ => {}
                    }
                    if linear {
                        tables.map(&mut input, &tables.to_linear);
                    }
                    color_matrix(&mut input, &m);
                    if linear {
                        tables.map(&mut input, &tables.to_srgb);
                    }
                    input
                }
                "feComponentTransfer" => {
                    let mut t: [Option<[u8; 256]>; 4] = [None; 4];
                    for f in doc.children(prim) {
                        let slot = match doc.nodes[f as usize].name {
                            "feFuncR" => 0,
                            "feFuncG" => 1,
                            "feFuncB" => 2,
                            "feFuncA" => 3,
                            _ => continue,
                        };
                        t[slot] = transfer_table(f, self);
                    }
                    if linear {
                        tables.map(&mut input, &tables.to_linear);
                    }
                    transfer(&mut input, &t);
                    if linear {
                        tables.map(&mut input, &tables.to_srgb);
                    }
                    input
                }
                "feComposite" | "feBlend" => {
                    let mut second = pick("in2", &results, last);
                    if linear {
                        tables.map(&mut input, &tables.to_linear);
                        tables.map(&mut second, &tables.to_linear);
                    }
                    let mut out = if name == "feBlend" {
                        blend(doc.attr(prim, "mode").map_or("normal", str::trim), &input, &second)
                    } else {
                        let op = doc.attr(prim, "operator").map_or("over", str::trim);
                        if op == "arithmetic" {
                            arithmetic(&input, &second, [num("k1", 0.0), num("k2", 0.0), num("k3", 0.0), num("k4", 0.0)])
                        } else {
                            composite(op, &input, &second)
                        }
                    };
                    if linear {
                        tables.map(&mut out, &tables.to_srgb);
                    }
                    out
                }
                "feDropShadow" => {
                    let [sx, sy] = pair("stdDeviation", [2.0, 2.0]);
                    let (dx, dy) = (libm::roundf(num("dx", 2.0) * kx) as i32, libm::roundf(num("dy", 2.0) * ky) as i32);
                    let mut shadow = offset(&input, dx, dy);
                    if linear {
                        tables.map(&mut shadow, &tables.to_linear);
                    }
                    blur(&mut shadow, sx.max(0.0) * kx, sy.max(0.0) * ky);
                    if linear {
                        tables.map(&mut shadow, &tables.to_srgb);
                    }
                    // 影の形に、色を塗る
                    let c = self.flood_color(&style);
                    for p in shadow.d.chunks_exact_mut(4) {
                        let a = mul(p[3] as u32, c.3 as u32) as u32;
                        p.copy_from_slice(&[mul(c.0 as u32, a), mul(c.1 as u32, a), mul(c.2 as u32, a), a as u8]);
                    }
                    over(&input, &mut shadow);
                    shadow
                }
                "feMorphology" => {
                    let [rx, ry] = pair("radius", [0.0, 0.0]);
                    let (rx, ry) = (((rx * kx) as i32).min(MAX_RADIUS), ((ry * ky) as i32).min(MAX_RADIUS));
                    if rx <= 0 && ry <= 0 {
                        input
                    } else {
                        morphology(&input, rx.max(0), ry.max(0), doc.attr(prim, "operator").map(str::trim) == Some("dilate"))
                    }
                }
                _ => {
                    // 描けない効果は、入力をそのまま通す
                    self.skipped.filter += 1;
                    input
                }
            };
            // 効果の領域（x, y, width, height のどれかがあるときだけ）
            if ["x", "y", "width", "height"].iter().any(|k| doc.attr(prim, k).is_some())
                && let Some(r) = region
            {
                let part = |name: &str, base: f32, whole: f32, origin: f32| match doc.attr(prim, name).and_then(value::length) {
                    None => None,
                    Some(l) if prim_bbox => Some(origin + if l.unit == Unit::Percent { l.value / 100.0 } else { l.value } * whole),
                    Some(l) => Some(l.resolve(base)),
                };
                let (bx, by) = bounds.map_or((0.0, 0.0), |b| (b.x(), b.y()));
                let v = at.viewport;
                let sx = part("x", v.width, bw, bx).unwrap_or(r.left());
                let sy = part("y", v.height, bh, by).unwrap_or(r.top());
                let sw = if prim_bbox {
                    doc.attr(prim, "width").and_then(value::length).map(|l| if l.unit == Unit::Percent { l.value / 100.0 } else { l.value } * bw)
                } else {
                    doc.attr(prim, "width").and_then(value::length).map(|l| l.resolve(v.width))
                }
                .unwrap_or(r.width());
                let sh = if prim_bbox {
                    doc.attr(prim, "height").and_then(value::length).map(|l| if l.unit == Unit::Percent { l.value / 100.0 } else { l.value } * bh)
                } else {
                    doc.attr(prim, "height").and_then(value::length).map(|l| l.resolve(v.height))
                }
                .unwrap_or(r.height());
                if let Some(sub) = Rect::from_xywh(sx, sy, sw, sh) {
                    let d = corners(sub);
                    let (cx0, cy0) = (libm::roundf(d[0]) as i64 - x0 as i64, libm::roundf(d[1]) as i64 - y0 as i64);
                    let (cx1, cy1) = (libm::roundf(d[2]) as i64 - x0 as i64, libm::roundf(d[3]) as i64 - y0 as i64);
                    for y in 0..h as i64 {
                        for x in 0..w as i64 {
                            if x < cx0 || x >= cx1 || y < cy0 || y >= cy1 {
                                let i = (y as usize * w + x as usize) * 4;
                                out.d[i..i + 4].fill(0);
                            }
                        }
                    }
                } else {
                    out.d.fill(0);
                }
            }
            let key = doc.attr(prim, "result").map(str::trim).unwrap_or("");
            // 名のない結果は、次の効果が受け取るだけなので、前のものは捨てる
            if let Some(i) = last
                && results[i].0.is_empty()
            {
                results.remove(i);
            }
            if results.len() >= 8 {
                results.remove(0);
            }
            results.push((String::from(key), out));
            last = Some(results.len() - 1);
        }
        // 効果がなければ透明にする。あれば領域の中に最後の結果を戻す
        layer.fill(tiny_skia::Color::TRANSPARENT);
        let Some(i) = last else { return };
        let result = &results[i].1;
        let stride = layer.width() as usize * 4;
        let data = layer.data_mut();
        for row in 0..h {
            let to = (y0 + row) * stride + x0 * 4;
            data[to..to + w * 4].copy_from_slice(&result.d[row * w * 4..(row + 1) * w * 4]);
        }
    }
}
