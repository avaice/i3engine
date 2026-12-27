// SVG を画像として使う（スクリプトも外部リソースもなし）。描く大きさで画素にする
use alloc::collections::BTreeMap;
use alloc::string::String;
use alloc::vec;
use alloc::vec::Vec;

use font::UNIT;
use layout::{FontSpec, Intrinsic};

use crate::raster::Bounds;
use crate::{Faces, Image, draw_text};

/// 画素にする大きさの決め
pub struct Plan {
    pub intrinsic: Intrinsic,
    /// 置く所の大きさ（画素）。決まっていなければ画像そのものの大きさ × scale
    pub asked: (u32, u32),
    /// 実際に描く大きさ。画素数の上限で asked より小さくなる
    pub width: u32,
    pub height: u32,
}

fn hints(i: &svg::Intrinsic) -> Intrinsic {
    let dim = |v: Option<f32>| v.map(|v| (v + 0.5) as u32);
    Intrinsic {
        width: dim(i.width),
        height: dim(i.height),
        ratio: i.ratio.map(|(w, h)| {
            // 比は 1/1024 の精度の整数で持つ
            (((w * 1024.0) + 0.5).clamp(1.0, 1.0e9) as u32, ((h * 1024.0) + 0.5).clamp(1.0, 1.0e9) as u32)
        }),
    }
}

/// data: URL に入っている SVG の、大きさの手がかり
fn embedded(src: &str) -> Option<Intrinsic> {
    let url = fetch::Url::parse(src, None).ok()?;
    let bytes = fetch::data_url::decode(&url)?.body;
    // 実体参照は短い中身を大きく展開できるので、並べる間には調べない
    if bytes.windows(8).any(|part| part == b"<!ENTITY") {
        return None;
    }
    svg::is_svg(&bytes).then(|| svg::intrinsic(&bytes, src.split_once('#').map_or("", |p| p.1)))?.as_ref().map(hints)
}

/// 読む前に調べた、data: URL の画像の大きさの手がかり
#[derive(Default)]
pub(crate) struct Embedded(BTreeMap<String, Option<Intrinsic>>);

impl Embedded {
    /// 調べる data: URL の長さと、覚えておく数の上限
    const LONGEST: usize = 8 << 10;
    const MOST: usize = 64;

    /// src の手がかり。画像として読めるまで分からないものは None
    pub(crate) fn get(&mut self, src: &str) -> Option<Intrinsic> {
        if src.len() > Self::LONGEST || !src.starts_with("data:image/svg+xml") {
            return None;
        }
        if let Some(known) = self.0.get(src) {
            return *known;
        }
        if self.0.len() >= Self::MOST {
            return None;
        }
        let found = embedded(src);
        self.0.insert(src.into(), found);
        found
    }

    pub(crate) fn forget(&mut self) {
        self.0.clear();
    }
}

/// bytes の SVG を fit（置く所の大きさの最大）に描く大きさを決める。
/// fit がなければ、画像そのものの大きさ（なければ 300x150 の側から）に scale（1/64 単位）を掛けて、max_width まで
pub fn plan(bytes: &[u8], fragment: &str, fit: Option<(u32, u32)>, scale: u32, max_width: u32) -> Option<Plan> {
    let i = svg::intrinsic(bytes, fragment)?;
    let intrinsic = hints(&i);
    let ratio = i.ratio;
    let (w, h) = match (i.width, i.height, ratio) {
        (Some(w), Some(h), _) => (w, h),
        (Some(w), None, Some((rw, rh))) => (w, w * rh / rw),
        (None, Some(h), Some((rw, rh))) => (h * rw / rh, h),
        (Some(w), None, None) => (w, 150.0),
        (None, Some(h), None) => (300.0, h),
        (None, None, Some((rw, rh))) => (300.0, 300.0 * rh / rw),
        (None, None, None) => (300.0, 150.0),
    };
    let scale = scale.max(1) as f32 / 64.0;
    let (w, h) = (((w * scale + 0.5) as u32).max(1), ((h * scale + 0.5) as u32).max(1));
    let (w, h) = if w > max_width.max(1) {
        (max_width.max(1), ((h as u64 * max_width.max(1) as u64 / w as u64) as u32).max(1))
    } else {
        (w, h)
    };
    let asked = match fit {
        Some((w, h)) => (w.max(1), h.max(1)),
        None => (w, h.min(16384)),
    };
    // 画素数の上限に収まるよう、縦横の比を保って縮める
    let (mut width, mut height) = (asked.0.min(1 << 15), asked.1.min(1 << 15));
    let limit = svg::MAX_PIXELS;
    while width as u64 * height as u64 > limit {
        width = (width as u64 * 15 / 16).max(1) as u32;
        height = (height as u64 * 15 / 16).max(1) as u32;
    }
    Some(Plan { intrinsic, asked, width, height })
}

// SVG の文字を、ページと同じフォントで描く
struct Letters<'a> {
    faces: &'a mut Faces,
    used: bool,
}

impl Letters<'_> {
    fn spec(&mut self, font: &svg::Font) -> FontSpec {
        self.used = true;
        let mut names: Vec<String> = Vec::new();
        let mut mono = false;
        for name in font.family.split(',') {
            let name = name.trim().trim_matches(['"', '\'']);
            let lower = name.to_ascii_lowercase();
            mono |= ["mono", "courier", "consolas", "menlo"].iter().any(|m| lower.contains(m));
            if ["serif", "sans-serif", "monospace", "cursive", "fantasy", "system-ui", "math", "emoji", "ui-monospace", "ui-sans-serif"].contains(&lower.as_str()) {
                break;
            }
            if !name.is_empty() {
                names.push(name.into());
            }
        }
        let names: Vec<&str> = names.iter().map(String::as_str).collect();
        let family = if names.is_empty() { 0 } else { self.faces.web.family(&names) };
        FontSpec { mono, bold: font.weight >= 600, italic: font.italic, px: font.px, weight: font.weight, family, vary: 0, features: 0, synth: 3, letter: 0, word: 0, turn: 0, glyphs: Default::default() }
    }
}

impl svg::Type for Letters<'_> {
    fn pictures(&mut self) -> Option<&mut svg::Pictures> {
        Some(&mut self.faces.pictures)
    }

    fn measure(&mut self, font: &svg::Font, text: &str) -> svg::Extent {
        let spec = self.spec(font);
        if spec.family != 0 {
            text.chars().for_each(|c| self.faces.touch(spec, c));
        }
        let Some(face) = self.faces.get(spec) else { return svg::Extent::default() };
        let m = self.faces.fonts.metrics(face);
        let px = |v: i32| v as f32 / UNIT as f32;
        svg::Extent { advance: px(self.faces.width(face, spec, text)), ascent: px(m.ascent), descent: px(m.descent) }
    }

    fn draw(&mut self, font: &svg::Font, text: &str, x: i32, y: i32, out: &mut [u8], width: usize, height: usize) {
        let spec = self.spec(font);
        // 黒い面に白で描いて、明るさを濃さにする
        let mut pixels = vec![0u32; width * height];
        let clip = Bounds { x0: 0, y0: 0, x1: width as i32, y1: height as i32 };
        self.faces.fonts.set_flat(true);
        draw_text(self.faces, &mut pixels, (width, height), clip, x as i64 * font::UNIT as i64, y as i64, spec, 0xFF_FFFF, text);
        self.faces.fonts.set_flat(false);
        for (o, p) in out.iter_mut().zip(&pixels) {
            *o = (p >> 8) as u8;
        }
    }
}

/// plan どおりに描く。current_color は currentColor の色（0xAARRGGBB）。文字があったかどうかも返す
pub(crate) fn render(faces: &mut Faces, bytes: &[u8], fragment: &str, plan: &Plan, current_color: u32) -> Option<(Image, bool)> {
    let mut letters = Letters { faces, used: false };
    let pixels = svg::render_text(bytes, fragment, plan.width, plan.height, current_color, &mut letters)?;
    let natural = (plan.intrinsic.width.unwrap_or(plan.width), plan.intrinsic.height.unwrap_or(plan.height));
    Some((Image { pixels, width: plan.width, height: plan.height, natural, opaque: false }, letters.used))
}

/// SVG の文章を読んで、ページのフォントと一緒に渡す
pub(crate) fn with_svg<T>(faces: &mut Faces, text: &str, ask: impl for<'a> FnOnce(&'a svg::Svg<'a>, &'a mut dyn svg::Type) -> Vec<T>) -> Vec<T> {
    let mut letters = Letters { faces, used: false };
    svg::Svg::parse(text.as_bytes()).map_or_else(Vec::new, |svg| ask(&svg, &mut letters))
}
