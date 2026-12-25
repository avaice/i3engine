// 縦に並べる字: 起こす字と倒す字に分け、倒す字は 90 度回した画素の上に描く
use alloc::vec;

use font::{Font, Rect as Clip, Target, UNIT};
use layout::FontSpec;
use layout::Glyphs;

use crate::raster::Bounds;
use crate::{FAR, Faces, draw_text, spacing};

/// 縦に並べるときの字の姿（UAX #50 の Vertical_Orientation）
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Pose {
    /// 起こす
    Upright,
    /// 起こして、右上に寄せる（句読点は大きく、小さいかなは少し）
    Raised(i32),
    /// 1 字の枠の中で倒す（かっこ、長音）
    Laid,
    /// 倒す
    Turned,
}

// 起こす字の範囲
const UPRIGHT: [(u32, u32); 71] = [
    (0xA7, 0xA7), (0xA9, 0xA9), (0xAE, 0xAE), (0xB1, 0xB1), (0xBC, 0xBE), (0xD7, 0xD7), (0xF7, 0xF7), (0x2EA, 0x2EB),
    (0x1100, 0x11FF), (0x1401, 0x167F), (0x18B0, 0x18FF), (0x2016, 0x2016), (0x2020, 0x2021), (0x2030, 0x2031),
    (0x203B, 0x203C), (0x2042, 0x2042), (0x2047, 0x2049), (0x2051, 0x2051), (0x20DD, 0x20E0), (0x20E2, 0x20E4),
    (0x2100, 0x2101), (0x2103, 0x2109), (0x210F, 0x210F), (0x2113, 0x2114), (0x2116, 0x2117), (0x211E, 0x2123),
    (0x2125, 0x2125), (0x2127, 0x2127), (0x2129, 0x2129), (0x212E, 0x212E), (0x2135, 0x213F), (0x2145, 0x214A),
    (0x214C, 0x214D), (0x214F, 0x2189), (0x218C, 0x218F), (0x221E, 0x221E), (0x2234, 0x2235), (0x2300, 0x2307),
    (0x230C, 0x231F), (0x2324, 0x2328), (0x232B, 0x232B), (0x237D, 0x239A), (0x23BE, 0x23CD), (0x23CF, 0x23CF),
    (0x23D1, 0x23DB), (0x23E2, 0x2422), (0x2424, 0x24FF), (0x25A0, 0x2619), (0x2620, 0x2767), (0x2776, 0x2793),
    (0x2B12, 0x2B2F), (0x2B50, 0x2B59), (0x2B97, 0x2B97), (0x2BB8, 0x2BD1), (0x2BD3, 0x2BEB), (0x2BF0, 0x2BFF),
    (0x2E50, 0x2E51), (0x2E80, 0xA4CF), (0xA960, 0xA97F), (0xAC00, 0xD7FF), (0xE000, 0xFAFF), (0xFE10, 0xFE1F),
    (0xFE30, 0xFE48), (0xFE50, 0xFE57), (0xFE5F, 0xFE62), (0xFE67, 0xFE6F), (0xFF01, 0xFF0C), (0xFF0E, 0xFF1B), (0xFF1F, 0xFF60), (0xFFE0, 0xFFE7), (0x1F000, 0x3FFFD),
];

fn pose(c: char, glyphs: Glyphs) -> Pose {
    match c {
        '、' | '。' | '，' | '．' => return Pose::Raised(38),
        'ぁ' | 'ぃ' | 'ぅ' | 'ぇ' | 'ぉ' | 'っ' | 'ゃ' | 'ゅ' | 'ょ' | 'ゎ' | 'ゕ' | 'ゖ' | 'ァ' | 'ィ' | 'ゥ' | 'ェ' | 'ォ' | 'ッ' | 'ャ' | 'ュ' | 'ョ' | 'ヮ' | 'ヵ' | 'ヶ' | '\u{31F0}'..='\u{31FF}' => {
            return Pose::Raised(7);
        }
        '\u{2329}' | '\u{232A}' | '〈'..='】' | '〔'..='〟' | '〰' | '゠' | 'ー' | '\u{FE59}'..='\u{FE5E}' | '（' | '）' | '：' | '；' | '［' | '］' | '＿' | '｛'..='｠' | '￣' => return Pose::Laid,
        // もとから縦に進む字は、text-orientation: upright でも倒す
        '\u{1800}'..='\u{18AF}' | '\u{A840}'..='\u{A87F}' => return Pose::Turned,
        _ if glyphs == Glyphs::Upright => return Pose::Upright,
        _ => {}
    }
    let c = c as u32;
    let at = UPRIGHT.partition_point(|r| r.1 < c);
    if UPRIGHT.get(at).is_some_and(|r| r.0 <= c) { Pose::Upright } else { Pose::Turned }
}

// 前の字に重ねる字（結合文字、異体字の指定、ZWJ）
fn joins(c: char) -> bool {
    matches!(c, '\u{300}'..='\u{36F}' | '\u{3099}' | '\u{309A}' | '\u{200D}' | '\u{20D0}'..='\u{20FF}' | '\u{FE00}'..='\u{FE0F}' | '\u{1F3FB}'..='\u{1F3FF}' | '\u{E0100}'..='\u{E01EF}')
}

// 先頭の、同じ姿で描く分の長さ（byte）と姿。起こす字は 1 字ずつ
fn piece(text: &str, glyphs: Glyphs) -> Option<(usize, Pose)> {
    let mut chars = text.char_indices();
    let first = pose(chars.next()?.1, glyphs);
    let mut joined = false;
    let end = chars
        .find(|&(_, c)| {
            let own = !joins(c) && !joined;
            joined = c == '\u{200D}';
            own && !(first == Pose::Turned && (c == ' ' || pose(c, glyphs) == Pose::Turned))
        })
        .map_or(text.len(), |(at, _)| at);
    Some((end, first))
}

fn em(spec: FontSpec) -> i32 {
    spec.px as i32 * UNIT
}

impl Faces {
    /// 並びの長さ（字の間を足す）
    pub fn length(&mut self, font: Font, spec: FontSpec, text: &str) -> i32 {
        if spec.glyphs == Glyphs::Along {
            return self.fonts.width_spaced(font, text, spacing(spec));
        }
        if spec.glyphs == Glyphs::Combined {
            return if text.is_empty() { 0 } else { em(spec) };
        }
        let (mut rest, mut sum) = (text, 0i32);
        while let Some((n, pose)) = piece(rest, spec.glyphs) {
            let (now, next) = rest.split_at(n);
            sum = sum.saturating_add(self.step(font, spec, now, pose));
            rest = next;
        }
        sum
    }

    fn step(&self, font: Font, spec: FontSpec, text: &str, pose: Pose) -> i32 {
        match (pose, text.chars().next()) {
            (Pose::Turned, _) => self.fonts.width_spaced(font, text, spacing(spec)),
            // 幅のない字は、縦でも場所を取らない
            (_, Some(c)) if self.fonts.advance(font, c) > 0 => em(spec) + spec.spacing(c),
            _ => 0,
        }
    }

    // 字の枠の真ん中の、基線からの高さ
    fn middle(&self, font: Font, spec: FontSpec) -> i32 {
        let m = self.fonts.metrics(font);
        // 上下の合計が 1em の字は、その真ん中。余白を含む字は、漢字の枠（基線から上へ 0.88em）の真ん中
        if (m.ascent + m.descent - em(spec)).abs() <= UNIT { (m.ascent - m.descent) / 2 } else { em(spec) * 38 / 100 }
    }
}

// 描かれる字の大きさの上限（ページのフォント）
const MAX_PX: u16 = 1000;

/// 字が掛かる範囲（画面の座標）。(x, y) は始まりの基準線、wide は長さ（px）
pub fn reach(spec: FontSpec, (x, y): (i64, i64), wide: i64) -> Bounds {
    let px = spec.px.clamp(12, MAX_PX) as i64;
    let at = |v: i64| v.clamp(i32::MIN as i64 / 2, i32::MAX as i64 / 2) as i32;
    let (up, down) = if spec.glyphs == Glyphs::Along { (px * 3 / 2, px * 3 / 4 + 1) } else { (px * 9 / 8, px * 9 / 8 + 1) };
    match spec.turn {
        1 => Bounds { x0: at(x - down), y0: at(y - px), x1: at(x + up), y1: at(y + wide + px) },
        3 => Bounds { x0: at(x - up), y0: at(y - wide - px), x1: at(x + down), y1: at(y + px) },
        _ => Bounds { x0: at(x - px), y0: at(y - up), x1: at(x + wide + px), y1: at(y + down) },
    }
}

/// 縦に進む字を描く
#[allow(clippy::too_many_arguments)]
pub fn draw(faces: &mut Faces, pixels: &mut [u32], size: (usize, usize), clip: Bounds, (x, y): (i64, i64), spec: FontSpec, color: u32, text: &str) {
    let Some(font) = faces.get(spec) else { return };
    if x.abs() > FAR || y.abs() > FAR {
        return;
    }
    if spec.glyphs == Glyphs::Along {
        turned(faces, pixels, size, clip, (x, y * UNIT as i64), spec, color, text);
        return;
    }
    if spec.glyphs == Glyphs::Combined {
        combined(faces, pixels, size, clip, (x, y), spec, font, color, text);
        return;
    }
    let m = faces.fonts.metrics(font);
    let latin = ((m.ascent - m.descent) / 2 + UNIT / 2).div_euclid(UNIT) as i64;
    let middle = faces.middle(font, spec);
    let (mut rest, mut pen) = (text, y * UNIT as i64);
    while let Some((n, pose)) = piece(rest, spec.glyphs) {
        let (now, next) = rest.split_at(n);
        rest = next;
        let step = faces.step(font, spec, now, pose) as i64;
        let from = pen;
        pen += step;
        let slack = em(spec) as i64;
        if from - slack > clip.y1 as i64 * UNIT as i64 || step == 0 {
            continue;
        }
        if pen + slack < clip.y0 as i64 * UNIT as i64 {
            continue;
        }
        let mut target = Target { pixels: &mut *pixels, width: size.0, height: size.1, stride: size.0, clip: Clip { x0: clip.x0, y0: clip.y0, x1: clip.x1, y1: clip.y1 } };
        let row = |by: i32| (from + (em(spec) / 2 + middle - by) as i64 + UNIT as i64 / 2).div_euclid(UNIT as i64) as i32;
        // 縦書きの字の形を持つフォントなら、それを使う
        let mut chars = now.chars();
        if pose != Pose::Turned
            && let (Some(c), None) = (chars.next(), chars.next())
            && faces.fonts.draw_vertical(&mut target, font, (x * UNIT as i64) as i32, row(0), color & 0xFF_FFFF, c)
        {
            continue;
        }
        match pose {
            Pose::Turned => turned(faces, pixels, size, clip, (x - latin, from), spec, color, now),
            Pose::Laid => {
                let c = now.chars().next().unwrap_or(' ');
                let room = (em(spec) - faces.fonts.advance(font, c)) as i64 / 2;
                turned(faces, pixels, size, clip, (x - ((middle + UNIT / 2) / UNIT) as i64, from + room), spec, color, now);
            }
            Pose::Upright | Pose::Raised(_) => {
                let by = if let Pose::Raised(by) = pose { em(spec) * by / 100 } else { 0 };
                let wide = faces.fonts.width(font, now);
                let left = x * UNIT as i64 - wide as i64 / 2 + by as i64;
                faces.fonts.draw(&mut target, font, left as i32, row(by), color & 0xFF_FFFF, now);
            }
        }
    }
}

// 縮める前の並びの長さの上限（1em の何倍か）。これより長い並びは、読めない細さになる
const LONGEST: i32 = 64;
// 縮める前の並びを、一度に描く幅（画素）
const STRIP: u64 = 512;

/// 縦中横。(x, y) を上の辺の真ん中とする 1em の枠に、横に並べて描く。入りきらなければ、幅を枠まで縮める
#[allow(clippy::too_many_arguments)]
fn combined(faces: &mut Faces, pixels: &mut [u32], size: (usize, usize), clip: Bounds, (x, y): (i64, i64), spec: FontSpec, font: Font, color: u32, text: &str) {
    let m = faces.fonts.metrics(font);
    let row = y as i32 + ((em(spec) + m.ascent - m.descent) / 2 + UNIT / 2).div_euclid(UNIT);
    let wide = faces.fonts.width(font, text);
    let area = Clip { x0: clip.x0, y0: clip.y0, x1: clip.x1, y1: clip.y1 };
    if wide <= em(spec) {
        let mut target = Target { pixels, width: size.0, height: size.1, stride: size.0, clip: area };
        faces.fonts.draw(&mut target, font, x as i32 * UNIT - wide / 2, row, color & 0xFF_FFFF, text);
        return;
    }
    let px = spec.px as i32;
    let screen = Bounds { x0: 0, y0: 0, x1: size.0 as i32, y1: size.1 as i32 };
    let left = x as i32 - px / 2;
    let seen = Bounds { x0: left, y0: row - px * 3 / 2, x1: left + px, y1: row + px * 3 / 4 + 1 }.and(clip).and(screen);
    if seen.is_empty() {
        return;
    }
    let (n, wide) = if wide > em(spec) * LONGEST { faces.fonts.fit(font, text, em(spec) * LONGEST) } else { (text.len(), wide) };
    let text = text.get(..n).unwrap_or("");
    // もとの幅で黒と白の上に描き、違いから濃さを求めて、横に平均する。画面の 1 画素は、もとの w / px 画素
    let (w, h) = (((wide + UNIT - 1) / UNIT).max(1) as u64, (seen.y1 - seen.y0) as usize);
    let px = px as u64;
    // 使うメモリが増えすぎないよう、横に区切って描く
    let step = (STRIP * px / w).max(1) as usize;
    let mut plates = [vec![], vec![]];
    for from in (seen.x0..seen.x1).step_by(step) {
        let to = seen.x1.min(from + step as i32);
        let (first, last) = ((from - left) as u64 * w / px, ((to - left) as u64 * w).div_ceil(px).min(w));
        let wide = (last - first) as usize;
        for (plate, back) in plates.iter_mut().zip([0u32, 0xFF_FFFF]) {
            plate.clear();
            plate.resize(wide * h, back);
            let mut target = Target { pixels: plate, width: wide, height: h, stride: wide, clip: Clip { x0: 0, y0: 0, x1: wide as i32, y1: h as i32 } };
            faces.fonts.draw(&mut target, font, -(first as i32) * UNIT, row - seen.y0, color & 0xFF_FFFF, text);
        }
        let [black, white] = &plates;
        for sx in from..to {
            let i = (sx - left) as u64;
            // 端の画素は、掛かる分だけ数える
            let (from, to) = (i * w, (i + 1) * w);
            for t in 0..h {
                let (mut ink, mut gone) = ([0u64; 3], [0u64; 3]);
                for s in from / px..to.div_ceil(px).min(w) {
                    let part = to.min((s + 1) * px) - from.max(s * px);
                    let at = t * wide + (s - first) as usize;
                    for k in 0..3 {
                        let (b, f) = ((black[at] >> (8 * k) & 255) as u64, (white[at] >> (8 * k) & 255) as u64);
                        ink[k] += part * b;
                        gone[k] += part * f.saturating_sub(b);
                    }
                }
                let Some(p) = pixels.get_mut((seen.y0 as usize + t) * size.0 + sx as usize) else { continue };
                let mut out = *p & 0xFF00_0000;
                for k in 0..3 {
                    let under = (*p >> (8 * k) & 255) as u64;
                    let v = (ink[k] * 255 + under * gone[k] + w * 255 / 2) / (w * 255);
                    out |= (v.min(255) as u32) << (8 * k);
                }
                *p = out;
            }
        }
    }
}

// 横に並べた字を、進む向き（spec.turn）に倒して描く。y は 1/64 px。下の画素を回して写し、その上に描いて戻す
#[allow(clippy::too_many_arguments)]
fn turned(faces: &mut Faces, pixels: &mut [u32], (width, height): (usize, usize), clip: Bounds, (x, y): (i64, i64), spec: FontSpec, color: u32, text: &str) {
    let flat = FontSpec { turn: 0, glyphs: Glyphs::Along, ..spec };
    let Some(font) = faces.get(flat) else { return };
    let unit = UNIT as i64;
    let wide = (faces.length(font, flat, text) as i64 + unit - 1).div_euclid(unit);
    let screen = Bounds { x0: 0, y0: 0, x1: width as i32, y1: height as i32 };
    let row = y.div_euclid(unit);
    let up = spec.turn == 3;
    let area = reach(FontSpec { glyphs: Glyphs::Along, ..spec }, (x, row), wide + 1).and(clip).and(screen);
    if area.is_empty() {
        return;
    }
    // 回した画素の (s, t) は、下へ進むなら画面の (x1 - 1 - t, y0 + s)、上へ進むなら (x0 + t, y1 - 1 - s)
    let (w, h) = ((area.y1 - area.y0) as usize, (area.x1 - area.x0) as usize);
    let place = |s: usize, t: usize| {
        let (px, py) = if up { (area.x0 as usize + t, area.y1 as usize - 1 - s) } else { (area.x1 as usize - 1 - t, area.y0 as usize + s) };
        py * width + px
    };
    let mut canvas = vec![0u32; w * h];
    for (t, line) in canvas.chunks_exact_mut(w).enumerate() {
        for (s, p) in line.iter_mut().enumerate() {
            *p = pixels.get(place(s, t)).copied().unwrap_or(0);
        }
    }
    let (pen, base) = if up { (area.y1 as i64 * unit - y, x - area.x0 as i64) } else { (y - area.y0 as i64 * unit, area.x1 as i64 - x) };
    let all = Bounds { x0: 0, y0: 0, x1: w as i32, y1: h as i32 };
    draw_text(faces, &mut canvas, (w, h), all, pen, base, flat, color, text);
    for (t, line) in canvas.chunks_exact(w).enumerate() {
        for (s, &p) in line.iter().enumerate() {
            if let Some(out) = pixels.get_mut(place(s, t)) {
                *out = p;
            }
        }
    }
}

#[test]
fn poses() {
    assert!(UPRIGHT.windows(2).all(|w| w[0].1 < w[1].0));
    let of = |s: &str, glyphs| {
        let (mut rest, mut out) = (s, alloc::vec::Vec::new());
        while let Some((n, pose)) = piece(rest, glyphs) {
            out.push((alloc::string::String::from(&rest[..n]), pose));
            rest = &rest[n..];
        }
        out
    };
    let list = of("漢か\u{3099}ab c、「1ッ", Glyphs::Mixed);
    let want = [("漢", Pose::Upright), ("か\u{3099}", Pose::Upright), ("ab c", Pose::Turned), ("、", Pose::Raised(38)), ("「", Pose::Laid), ("1", Pose::Turned), ("ッ", Pose::Raised(7))];
    assert!(list.iter().map(|(s, p)| (s.as_str(), *p)).eq(want));
    assert_eq!(of("ab", Glyphs::Upright).len(), 2);
}
