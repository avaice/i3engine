//! 文字（text と tspan）。字の形はフォントを持っている側（Type）からもらう

use alloc::string::String;
use alloc::vec;
use alloc::vec::Vec;

use tiny_skia::{FillRule, FilterQuality, Mask, MaskType, Paint as SkPaint, Pattern, PixmapMut, Pixmap, Rect, SpreadMode, Transform};

use crate::path;
use crate::render::{At, Renderer, Source, in_range};
use crate::style::{Anchor, Baseline, Paint, Style};
use crate::value;

const MAX_RUNS: usize = 4096;
const MAX_PX: f32 = 1000.0;

/// 字の指定
#[derive(Clone, Copy, Debug)]
pub struct Font<'a> {
    /// font-family の書き方のまま
    pub family: &'a str,
    pub weight: u16,
    pub italic: bool,
    /// 字の大きさ（画素）
    pub px: u16,
}

/// 文字列の寸法（画素）
#[derive(Clone, Copy, Debug, Default)]
pub struct Extent {
    pub advance: f32,
    pub ascent: f32,
    pub descent: f32,
}

/// 字の形をくれる相手
pub trait Type {
    fn measure(&mut self, font: &Font, text: &str) -> Extent;
    /// 幅 width、高さ height の面 out に、左端を x、基線を y（画素）にして、字の濃さ（0〜255）を書く
    fn draw(&mut self, font: &Font, text: &str, x: i32, y: i32, out: &mut [u8], width: usize, height: usize);
    /// 画素にした写真の置き場。動く SVG を描き直すたびに読み直さないためのもの
    fn pictures(&mut self) -> Option<&mut crate::Pictures> {
        None
    }
}

// 同じ見た目で、続けて並べる文字
struct Run<'d> {
    node: u32, // 文字を持つ要素
    style: Style<'d>,
    text: String,
    /// 置く所の指定（あれば、そこから新しいまとまり）
    x: Option<f32>,
    y: Option<f32>,
    dx: f32,
    dy: f32,
}

// 長さ。em は字の大きさ
fn length(text: &str, em: f32, base: f32) -> Option<f32> {
    let text = text.trim();
    if let Some(n) = text.strip_suffix("em").filter(|n| !n.ends_with('r')) {
        return Some(value::number(n)? * em);
    }
    Some(value::length(text)?.resolve(base))
}

fn lengths(text: Option<&str>, em: f32, base: f32) -> Vec<f32> {
    let Some(text) = text else { return Vec::new() };
    text.split(|c: char| c == ',' || c.is_ascii_whitespace()).filter(|s| !s.is_empty()).map_while(|s| length(s, em, base)).collect()
}

impl<'d> Renderer<'d> {
    /// text 要素を描く
    pub(crate) fn draw_text(&mut self, node: u32, style: &Style<'d>, at: At, canvas: &mut PixmapMut) {
        if self.letters.is_none() {
            self.skipped.text += 1;
            return;
        }
        let runs = self.text_runs(node, style, at);
        let length = self.length(node, "textLength", at.viewport.width).filter(|&l| l > 0.0);
        let on_path = self.doc.children(node).any(|c| self.doc.nodes[c as usize].name == "textPath");
        self.composite(style, at, None, canvas, |this, canvas| {
            this.place_runs(&runs, length, at, canvas);
            if on_path {
                this.text_on_paths(node, style, at, canvas);
            }
        });
    }

    /// textPath: 字を 1 つずつ、パスに沿って（字の真ん中の接線の向きに）置く
    fn text_on_paths(&mut self, node: u32, style: &Style<'d>, at: At, canvas: &mut PixmapMut) {
        use tiny_skia::PathSegment;
        let doc = self.doc;
        if self.cells.is_some() {
            return;
        }
        let scale = libm::sqrtf((at.ts.sx * at.ts.sy - at.ts.kx * at.ts.ky).abs());
        if !(scale.is_finite() && scale > 0.0) {
            return;
        }
        for child in doc.children(node) {
            if doc.nodes[child as usize].name != "textPath" {
                continue;
            }
            let inner = self.compute(child, style);
            let Some(target) = doc.href(child).and_then(|h| h.trim().strip_prefix('#')).and_then(|id| self.ids.get(id).copied()) else { continue };
            let Some(path) = self.shape(target, doc.nodes[target as usize].name, at.viewport) else { continue };
            // 折れ線にして、そこまでの長さを持つ
            let mut points: Vec<(f32, f32, f32)> = Vec::new();
            let (mut cur, mut start) = ((0.0f32, 0.0f32), (0.0f32, 0.0f32));
            let push = |points: &mut Vec<(f32, f32, f32)>, x: f32, y: f32| {
                let total = points.last().map_or(0.0, |&(px, py, d)| d + libm::hypotf(x - px, y - py));
                if points.len() < 1 << 16 {
                    points.push((x, y, total));
                }
            };
            for seg in path.segments() {
                match seg {
                    PathSegment::MoveTo(p) => {
                        cur = (p.x, p.y);
                        start = cur;
                        if points.is_empty() {
                            push(&mut points, cur.0, cur.1);
                        } else {
                            break; // 最初の部分パスだけ
                        }
                    }
                    PathSegment::LineTo(p) => {
                        push(&mut points, p.x, p.y);
                        cur = (p.x, p.y);
                    }
                    PathSegment::QuadTo(c, p) => {
                        for i in 1..=16 {
                            let t = i as f32 / 16.0;
                            let u = 1.0 - t;
                            push(&mut points, u * u * cur.0 + 2.0 * u * t * c.x + t * t * p.x, u * u * cur.1 + 2.0 * u * t * c.y + t * t * p.y);
                        }
                        cur = (p.x, p.y);
                    }
                    PathSegment::CubicTo(c1, c2, p) => {
                        for i in 1..=24 {
                            let t = i as f32 / 24.0;
                            let u = 1.0 - t;
                            let (a, b, c, d) = (u * u * u, 3.0 * u * u * t, 3.0 * u * t * t, t * t * t);
                            push(&mut points, a * cur.0 + b * c1.x + c * c2.x + d * p.x, a * cur.1 + b * c1.y + c * c2.y + d * p.y);
                        }
                        cur = (p.x, p.y);
                    }
                    PathSegment::Close => {
                        push(&mut points, start.0, start.1);
                        cur = start;
                    }
                }
            }
            let total = points.last().map_or(0.0, |p| p.2);
            if points.len() < 2 || !(total > 0.0) {
                continue;
            }
            let mut runs = Vec::new();
            self.collect_runs(child, &inner, at, &mut runs, 1);
            let px = |s: &Style| (s.font_size * scale + 0.5).clamp(1.0, MAX_PX) as u16;
            // 字ごとの送り幅
            let mut glyphs: Vec<(usize, usize, f32, Extent)> = Vec::new(); // (run, 字の位置, 送り幅, 大きさ)
            for (n, run) in runs.iter().enumerate() {
                let s = &run.style;
                let font = Font { family: s.font_family, weight: s.font_weight, italic: s.italic, px: px(s) };
                let k = s.font_size / font.px as f32;
                for (a, c) in run.text.char_indices() {
                    if glyphs.len() >= MAX_RUNS {
                        break;
                    }
                    let one = &run.text[a..a + c.len_utf8()];
                    let e = self.letters.as_deref_mut().map_or(Extent::default(), |t| t.measure(&font, one));
                    glyphs.push((n, a, e.advance * k + s.letter_spacing, Extent { advance: e.advance * k, ascent: e.ascent * k, descent: e.descent * k }));
                }
            }
            let width: f32 = glyphs.iter().map(|g| g.2).sum();
            let em = inner.font_size;
            let mut offset = doc.attr(child, "startOffset").and_then(|t| length(t, em, total)).unwrap_or(0.0);
            offset -= match runs.first().map_or(inner.anchor, |r| r.style.anchor) {
                Anchor::Start => 0.0,
                Anchor::Middle => width / 2.0,
                Anchor::End => width,
            };
            let mut pen = offset;
            for (n, a, advance, e) in glyphs {
                let run = &runs[n];
                let mid = pen + e.advance / 2.0;
                pen += advance;
                if !(0.0..=total).contains(&mid) {
                    continue;
                }
                // mid の位置の点と向き
                let at_len = points.partition_point(|p| p.2 < mid).clamp(1, points.len() - 1);
                let (p0, p1) = (points[at_len - 1], points[at_len]);
                let span = (p1.2 - p0.2).max(1e-6);
                let t = ((mid - p0.2) / span).clamp(0.0, 1.0);
                let (x, y) = (p0.0 + (p1.0 - p0.0) * t, p0.1 + (p1.1 - p0.1) * t);
                let len = libm::hypotf(p1.0 - p0.0, p1.1 - p0.1);
                if len <= 0.0 {
                    continue;
                }
                let (cos, sin) = ((p1.0 - p0.0) / len, (p1.1 - p0.1) / len);
                let ts = at.ts.pre_translate(x, y).pre_concat(Transform::from_row(cos, sin, -sin, cos, 0.0, 0.0)).pre_translate(-e.advance / 2.0, 0.0);
                let one: String = run.text[a..].chars().next().map(String::from).unwrap_or_default();
                let font_px = px(&run.style);
                self.draw_run(run.node, &run.style, &one, font_px, 0.0, run.dy, e, At { ts, ..at }, canvas);
            }
        }
    }

    /// text 要素の中の字の箱。文字を持つ要素と（左, 上, 右, 下）
    pub(crate) fn text_cells(&mut self, node: u32, style: &Style<'d>, at: At) -> Vec<(u32, [f32; 4])> {
        let runs = self.text_runs(node, style, at);
        let length = self.length(node, "textLength", at.viewport.width).filter(|&l| l > 0.0);
        self.cells = Some(Vec::new());
        if let Some(mut canvas) = Pixmap::new(1, 1) {
            self.place_runs(&runs, length, at, &mut canvas.as_mut());
        }
        self.cells.take().unwrap_or_default()
    }

    fn text_runs(&mut self, node: u32, style: &Style<'d>, at: At) -> Vec<Run<'d>> {
        let mut runs = Vec::new();
        self.collect_runs(node, style, at, &mut runs, 0);
        // 最後の空白は出さない
        if let Some(last) = runs.last_mut()
            && !last.style.preserve
        {
            last.text.truncate(last.text.trim_end_matches(' ').len());
        }
        runs
    }

    fn collect_runs(&mut self, node: u32, style: &Style<'d>, at: At, runs: &mut Vec<Run<'d>>, depth: u32) {
        let doc = self.doc;
        let em = style.font_size;
        let mut xs = lengths(doc.attr(node, "x"), em, at.viewport.width);
        let mut ys = lengths(doc.attr(node, "y"), em, at.viewport.height);
        let mut dxs = lengths(doc.attr(node, "dx"), em, at.viewport.width);
        let mut dys = lengths(doc.attr(node, "dy"), em, at.viewport.height);
        if depth == 0 {
            // 最初の場所は、指定がなければ 0, 0
            for list in [&mut xs, &mut ys] {
                if list.is_empty() {
                    list.push(0.0);
                }
            }
        }
        for list in [&mut xs, &mut ys, &mut dxs, &mut dys] {
            list.truncate(MAX_RUNS);
        }
        // この要素の何文字目か
        let mut index = 0;
        for child in doc.children(node) {
            let name = doc.nodes[child as usize].name;
            if name == "tspan" && depth < 16 {
                let inner = self.compute(child, style);
                if inner.display {
                    let from = runs.len();
                    self.collect_runs(child, &inner, at, runs, depth + 1);
                    // 親の位置の指定は、子の最初の文字に効く
                    if let Some(first) = runs.get_mut(from)
                        && index == 0
                    {
                        first.x = first.x.or(xs.first().copied());
                        first.y = first.y.or(ys.first().copied());
                        first.dx += dxs.first().copied().unwrap_or(0.0);
                        first.dy += dys.first().copied().unwrap_or(0.0);
                        index = 1;
                    }
                }
                continue;
            }
            if name != "#text" {
                continue;
            }
            let Some(raw) = doc.attr(child, "#text") else { continue };
            let mut text = String::new();
            let mut space = !style.preserve && runs.last().is_none_or(|r| r.text.ends_with(' '));
            for c in raw.chars() {
                let blank = matches!(c, ' ' | '\t' | '\n' | '\r');
                if blank && !style.preserve {
                    if !space {
                        text.push(' ');
                    }
                    space = true;
                    continue;
                }
                text.push(if blank { ' ' } else { c });
                space = false;
            }
            // 1 文字ずつ位置が決まっている所までは、1 文字ずつ分ける
            let listed = xs.len().max(ys.len()).max(dxs.len()).max(dys.len());
            let mut rest = text.as_str();
            while !rest.is_empty() && runs.len() < MAX_RUNS {
                let one = index + 1 < listed;
                let cut = if one { rest.chars().next().map_or(0, char::len_utf8) } else { rest.len() };
                let get = |list: &[f32]| list.get(index).copied();
                runs.push(Run {
                    node,
                    style: *style,
                    text: rest[..cut].into(),
                    x: get(&xs),
                    y: get(&ys),
                    dx: get(&dxs).unwrap_or(0.0),
                    dy: get(&dys).unwrap_or(0.0),
                });
                rest = &rest[cut..];
                index += 1;
            }
        }
    }

    fn place_runs(&mut self, runs: &[Run<'d>], length: Option<f32>, at: At, canvas: &mut PixmapMut) {
        // 画素の大きさで字を作る。倍率は面積から
        let scale = libm::sqrtf((at.ts.sx * at.ts.sy - at.ts.kx * at.ts.ky).abs());
        if !(scale.is_finite() && scale > 0.0) {
            return;
        }
        let px = |style: &Style| (style.font_size * scale + 0.5).clamp(1.0, MAX_PX) as u16;
        let mut sizes: Vec<Extent> = Vec::with_capacity(runs.len());
        for run in runs {
            let s = &run.style;
            let px = px(s);
            let font = Font { family: s.font_family, weight: s.font_weight, italic: s.italic, px };
            let k = s.font_size / px as f32;
            let e = self.letters.as_deref_mut().map_or(Extent::default(), |t| t.measure(&font, &run.text));
            let n = run.text.chars().count() as f32;
            sizes.push(Extent { advance: e.advance * k + s.letter_spacing * n, ascent: e.ascent * k, descent: e.descent * k });
        }
        // textLength は、字の間に分ける
        let count: usize = runs.iter().map(|r| r.text.chars().count()).sum();
        let natural: f32 = sizes.iter().map(|e| e.advance).sum();
        let extra = length.filter(|_| count > 1).map_or(0.0, |l| (l - natural) / (count - 1) as f32);
        if extra != 0.0 {
            for (run, e) in runs.iter().zip(&mut sizes) {
                e.advance += extra * run.text.chars().count() as f32;
            }
        }
        let (mut x, mut y) = (0.0, 0.0);
        let mut i = 0;
        while i < runs.len() {
            let mut end = i + 1;
            while end < runs.len() && runs[end].x.is_none() && runs[end].y.is_none() {
                end += 1;
            }
            x = runs[i].x.unwrap_or(x);
            y = runs[i].y.unwrap_or(y);
            let total: f32 = (i..end).map(|j| sizes[j].advance + runs[j].dx).sum();
            x -= match runs[i].style.anchor {
                Anchor::Start => 0.0,
                Anchor::Middle => total / 2.0,
                Anchor::End => total,
            };
            for j in i..end {
                let (run, e) = (&runs[j], sizes[j]);
                x += run.dx;
                y += run.dy;
                let down = match run.style.baseline {
                    Baseline::Alphabetic => 0.0,
                    Baseline::Middle => run.style.font_size * 0.26,
                    Baseline::Central => (e.ascent - e.descent) / 2.0,
                    Baseline::Hanging => e.ascent * 0.8,
                    Baseline::Top => e.ascent,
                    Baseline::Bottom => -e.descent,
                };
                let spacing = run.style.letter_spacing + extra;
                if spacing == 0.0 {
                    self.draw_run(run.node, &run.style, &run.text, px(&run.style), x, y + down, e, at, canvas);
                } else {
                    let mut pen = x;
                    for (a, c) in run.text.char_indices() {
                        let one = &run.text[a..a + c.len_utf8()];
                        let s = &run.style;
                        let font = Font { family: s.font_family, weight: s.font_weight, italic: s.italic, px: px(s) };
                        let w = self.letters.as_deref_mut().map_or(0.0, |t| t.measure(&font, one).advance) * s.font_size / font.px as f32;
                        self.draw_run(run.node, s, one, font.px, pen, y + down, Extent { advance: w, ..e }, at, canvas);
                        pen += w + spacing;
                    }
                }
                x += e.advance;
            }
            i = end;
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn draw_run(&mut self, node: u32, style: &Style<'d>, text: &str, px: u16, x: f32, y: f32, e: Extent, at: At, canvas: &mut PixmapMut) {
        if let Some(cells) = &mut self.cells {
            cells.push((node, [x, y - e.ascent, x + e.advance, y + e.descent]));
            return;
        }
        if !style.visible || text.trim().is_empty() {
            return;
        }
        let k = style.font_size / px as f32;
        // 線（色だけ）の半分の太さ（字の絵の画素）
        let line = match style.stroke {
            Paint::Color(_) | Paint::Current => (style.stroke_width.resolve(at.viewport.diagonal()) / k / 2.0).clamp(0.0, 24.0),
            _ => 0.0,
        };
        // 整数の画素に切り上げて、足りない分は縁の広がりを薄めて合わせる
        let share = if line > 0.0 { line / libm::ceilf(line) } else { 0.0 };
        let line = if line > 0.0 { libm::ceilf(line) as i32 } else { 0 };
        // 字の絵は送り幅と行の高さから少しはみ出す
        let pad = px as i32 / 3 + 2 + line;
        let (above, below) = ((e.ascent / k) as i32 + pad, (e.descent / k) as i32 + pad);
        let (width, height) = ((e.advance / k) as i32 + pad * 2, above + below);
        let area = width as i64 * height as i64;
        let bounds = Rect::from_xywh(x, y - e.ascent, e.advance.max(0.01), (e.ascent + e.descent).max(0.01));
        let Some(bounds) = bounds.filter(|&b| area > 0 && area <= crate::MAX_PIXELS as i64 && in_range(b, 0.0, at.ts)) else { return };
        let mut ink = vec![0u8; area as usize];
        let font = Font { family: style.font_family, weight: style.font_weight, italic: style.italic, px };
        if let Some(t) = self.letters.as_deref_mut() {
            t.draw(&font, text, pad, above, &mut ink, width as usize, height as usize);
        }
        // 字の面の 1 画素が、出力の 1 画素にちょうど重なるなら、ずらさずに置く
        let mut ts = at.ts.pre_translate(x, y).pre_scale(k, k);
        let exact = (ts.sx - 1.0).abs() < 0.04 && (ts.sy - 1.0).abs() < 0.04 && ts.kx == 0.0 && ts.ky == 0.0;
        if exact {
            ts = Transform::from_translate(libm::roundf(ts.tx), libm::roundf(ts.ty));
        }
        let quality = if exact { FilterQuality::Nearest } else { FilterQuality::Bilinear };
        let ts = ts.pre_translate(-pad as f32, -above as f32);
        let Some(rect) = path::rect(0.0, 0.0, width as f32, height as f32, 0.0, 0.0) else { return };
        // 1 色の濃さの面を、色のついた絵にして置く
        let paint_ink = |canvas: &mut PixmapMut, plane: &[u8], c: value::Rgba, opacity: f32| {
            let Some(mut tile) = Pixmap::new(width as u32, height as u32) else { return };
            let a = c.3 as u32;
            for (out, &v) in tile.data_mut().chunks_exact_mut(4).zip(plane) {
                let alpha = v as u32 * a / 255;
                for (o, ch) in out.iter_mut().zip([c.0 as u32, c.1 as u32, c.2 as u32, 255]) {
                    *o = (ch * alpha / 255) as u8;
                }
            }
            let shader = Pattern::new(tile.as_ref(), SpreadMode::Pad, quality, opacity, Transform::identity());
            canvas.fill_path(&rect, &SkPaint { shader, anti_alias: false, ..SkPaint::default() }, FillRule::Winding, ts, None);
        };
        let solid = match style.fill {
            Paint::None => None,
            Paint::Color(c) => Some(c),
            Paint::Current => Some(style.color),
            Paint::Url(..) => None,
        };
        let opacity = style.fill_opacity.clamp(0.0, 1.0);
        if let Some(c) = solid {
            paint_ink(canvas, &ink, c, opacity);
        } else if !matches!(style.fill, Paint::None) {
            // グラデーションと模様は、字の形のマスクを通して塗る
            let Some(mut tile) = Pixmap::new(width as u32, height as u32) else { return };
            for (out, &v) in tile.data_mut().chunks_exact_mut(4).zip(&ink) {
                out.copy_from_slice(&[v, v, v, v]);
            }
            let Some(mut layer) = Pixmap::new(self.width, self.height) else { return };
            let shader = Pattern::new(tile.as_ref(), SpreadMode::Pad, quality, 1.0, Transform::identity());
            layer.as_mut().fill_path(&rect, &SkPaint { shader, anti_alias: false, ..SkPaint::default() }, FillRule::Winding, ts, None);
            let mask = Mask::from_pixmap(layer.as_ref(), MaskType::Alpha);
            if let Some(area) = path::rect(bounds.x() - e.ascent, bounds.y(), bounds.width() + e.ascent * 2.0, bounds.height(), 0.0, 0.0) {
                match self.source(style.fill, opacity, style.color, bounds, at) {
                    Some(Source::Shader(shader)) => {
                        canvas.fill_path(&area, &SkPaint { shader, ..SkPaint::default() }, FillRule::Winding, at.ts, Some(&mask));
                    }
                    Some(Source::Tile(tile, ts, opacity)) => {
                        let shader = Pattern::new(tile.as_ref(), SpreadMode::Repeat, FilterQuality::Bilinear, opacity, ts);
                        canvas.fill_path(&area, &SkPaint { shader, ..SkPaint::default() }, FillRule::Winding, at.ts, Some(&mask));
                    }
                    Some(Source::Ramp(gradient, opacity)) => self.shade(canvas, &area, FillRule::Winding, at.ts, Some(&mask), &gradient, opacity),
                    None => {}
                }
            }
        }
        // 線は、字の縁の両側に太さの半分ずつ（塗りの上に重ねる）
        if line > 0 {
            let color = match style.stroke {
                Paint::Current => style.color,
                Paint::Color(c) => c,
                _ => value::Rgba::BLACK,
            };
            let (w, h) = (width as usize, height as usize);
            let grown = morph(&ink, w, h, line as usize, true);
            let shrunk = morph(&ink, w, h, line as usize, false);
            let band: Vec<u8> = ink
                .iter()
                .zip(grown.iter().zip(&shrunk))
                .map(|(&i, (&g, &s))| {
                    let (i, g, s) = (i as f32, g as f32, s as f32);
                    let (outer, inner) = (i + (g - i) * share, i - (i - s) * share);
                    (outer * (255.0 - inner) / 255.0 + 0.5) as u8
                })
                .collect();
            paint_ink(canvas, &band, color, style.stroke_opacity.clamp(0.0, 1.0));
        }
    }
}

// 濃さの面を r 画素ぶん太らせる（dilate）か細らせる（erode）。縦横に分けて、最大か最小を取る
fn morph(src: &[u8], w: usize, h: usize, r: usize, dilate: bool) -> Vec<u8> {
    let pick = |a: u8, b: u8| if dilate { a.max(b) } else { a.min(b) };
    let mut mid = src.to_vec();
    for y in 0..h {
        for x in 0..w {
            let mut v = src[y * w + x];
            for d in 1..=r {
                let (l, rt) = (x.checked_sub(d), (x + d < w).then_some(x + d));
                v = pick(v, l.map_or(0, |l| src[y * w + l]));
                v = pick(v, rt.map_or(0, |q| src[y * w + q]));
            }
            mid[y * w + x] = v;
        }
    }
    let mut out = mid.clone();
    for y in 0..h {
        for x in 0..w {
            let mut v = mid[y * w + x];
            for d in 1..=r {
                let (u, dn) = (y.checked_sub(d), (y + d < h).then_some(y + d));
                v = pick(v, u.map_or(0, |u| mid[u * w + x]));
                v = pick(v, dn.map_or(0, |q| mid[q * w + x]));
            }
            out[y * w + x] = v;
        }
    }
    out
}
