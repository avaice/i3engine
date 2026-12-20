//! Kingy のブラウザ用の SVG。XML とスタイルを読んで、tiny-skia で画素にする
#![cfg_attr(not(test), no_std)]

extern crate alloc;

mod css;
mod blend;
mod filter;
mod geometry;
mod gradient;
mod path;
mod render;
mod style;
mod text;
mod value;
mod xml;

#[cfg(test)]
mod tests;

use alloc::string::String;
use alloc::vec::Vec;

pub use geometry::{Geometry, path_contains, path_length, path_point, path_stroke_contains};
pub use render::Pictures;
pub use text::{Extent, Font, Type};

/// 出力の画素数の上限
pub const MAX_PIXELS: u64 = 4 << 20;

const MAX_BYTES: usize = 16 << 20;

/// 描かずに読み飛ばしたものの数
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Skipped {
    pub text: u32,
    pub image: u32,
    pub filter: u32,
    pub mask: u32,
    pub pattern: u32,
    pub marker: u32,
    pub animation: u32,
    pub script: u32,
    pub foreign_object: u32,
    pub unknown: u32,   // 知らない要素
    pub css: u32,       // 読めなかったセレクタと @ 規則
    pub reference: u32, // 文書の外への参照と、ない id
    pub limit: u32,     // 上限で省いたもの（循環も）
}

impl Skipped {
    pub fn total(&self) -> u32 {
        self.fields().iter().map(|(_, count)| count).sum()
    }

    /// 名前と数
    pub fn fields(&self) -> [(&'static str, u32); 13] {
        [
            ("text", self.text),
            ("image", self.image),
            ("filter", self.filter),
            ("mask", self.mask),
            ("pattern", self.pattern),
            ("marker", self.marker),
            ("animation", self.animation),
            ("script", self.script),
            ("foreign_object", self.foreign_object),
            ("unknown", self.unknown),
            ("css", self.css),
            ("reference", self.reference),
            ("limit", self.limit),
        ]
    }
}

/// 画像としての内在寸法（px）。None は決まっていない（auto）
#[derive(Clone, Copy, Debug, PartialEq, Default)]
pub struct Intrinsic {
    pub width: Option<f32>,
    pub height: Option<f32>,
    /// 縦横の比 (幅, 高さ)
    pub ratio: Option<(f32, f32)>,
}

/// 読んだ SVG
pub struct Svg<'a> {
    doc: xml::Doc<'a>,
    css: String,
    root: u32,
    view: Option<u32>,
}

/// 先頭が SVG らしいか（BOM、空白、XML 宣言、コメント、DOCTYPE を飛ばして `<svg` で始まる）
pub fn is_svg(bytes: &[u8]) -> bool {
    let mut rest = bytes.strip_prefix(b"\xEF\xBB\xBF").unwrap_or(bytes);
    let skip =
        |rest: &[u8], end: &[u8]| rest.windows(end.len()).position(|window| window == end).map(|at| at + end.len());
    loop {
        rest = rest.trim_ascii_start();
        let next = if rest.starts_with(b"<?") {
            skip(rest, b"?>")
        } else if rest.starts_with(b"<!--") {
            skip(rest, b"-->")
        } else if rest.starts_with(b"<!") {
            // DOCTYPE。[ ] の中の > では終わらない
            let mut depth = 0usize;
            rest.iter()
                .position(|&byte| {
                    depth = match byte {
                        b'[' => depth + 1,
                        b']' => depth.saturating_sub(1),
                        _ => depth,
                    };
                    byte == b'>' && depth == 0
                })
                .map(|at| at + 1)
        } else {
            let name = rest.strip_prefix(b"<svg:svg").or_else(|| rest.strip_prefix(b"<svg"));
            return name
                .is_some_and(|after| matches!(after.first(), None | Some(b' ' | b'\t' | b'\n' | b'\r' | b'>' | b'/')));
        };
        match next {
            Some(next) => rest = &rest[next..],
            None => return false,
        }
    }
}

impl<'a> Svg<'a> {
    /// 根が svg 要素でなければ None
    pub fn parse(bytes: &'a [u8]) -> Option<Svg<'a>> {
        if bytes.len() > MAX_BYTES {
            return None;
        }
        let bytes = bytes.strip_prefix(b"\xEF\xBB\xBF").unwrap_or(bytes);
        let doc = xml::parse(bytes);
        let root = (!doc.nodes.is_empty() && doc.nodes[0].name == "svg").then_some(0)?;
        let css = css::strip_comments(&doc.css);
        Some(Svg { doc, css, root, view: None })
    }

    /// URL のフラグメント（# のあと）が、view 要素の id なら、その viewBox で見せる
    pub fn with_fragment(mut self, fragment: &str) -> Self {
        let id = fragment.trim();
        self.view = (0..self.doc.nodes.len() as u32)
            .find(|&node| self.doc.nodes[node as usize].name == "view" && !id.is_empty() && self.doc.attr(node, "id") == Some(id));
        self
    }

    /// 画像そのものの大きさ（px）
    pub fn size(&self) -> (u32, u32) {
        let (width, height) = render::size(&self.doc, self.root);
        let round = |value: f32| ((value + 0.5) as u32).clamp(1, 1 << 16);
        (round(width), round(height))
    }

    /// 内在寸法。width・height は % でない長さのときだけ。比は width と height が正ならその比、なければ viewBox の比
    pub fn intrinsic(&self) -> Intrinsic {
        let ((width, height), ratio) = render::intrinsic(&self.doc, self.root, self.view);
        Intrinsic { width, height, ratio }
    }

    /// width x height の画素に描く。1 画素は 0xAARRGGBB（乗算済みでない）。current_color は currentColor の色（0xAARRGGBB）
    pub fn render(&self, width: u32, height: u32, current_color: u32) -> Option<(Vec<u32>, Skipped)> {
        self.render_with(width, height, current_color, None)
    }

    /// render と同じ。文字を letters の字で描く（なければ文字は描かない）
    pub fn render_with<'b>(&'b self, width: u32, height: u32, current_color: u32, letters: Option<&'b mut dyn Type>) -> Option<(Vec<u32>, Skipped)> {
        if width == 0 || height == 0 || width as u64 * height as u64 > MAX_PIXELS {
            return None;
        }
        let mut renderer = render::Renderer::new(&self.doc, &self.css, width, height, current_color);
        renderer.view = self.view;
        renderer.letters = letters;
        let pixels = renderer.render(self.root)?;
        Some((pixels, renderer.skipped))
    }
}

/// 文章 text の filter 要素 id を、乗算済みの RGBA の面（w x h）に掛ける。bbox は面の左上からの画素（x, y, 幅, 高さ）、k は CSS の 1px の画素数。掛けられたら true
pub fn apply_filter(text: &str, id: &str, rgba: &mut [u8], w: u32, h: u32, bbox: [f32; 4], k: f32) -> bool {
    use tiny_skia::{IntSize, Pixmap, Rect, Transform};
    if w == 0 || h == 0 || w as u64 * h as u64 > MAX_PIXELS || !(k > 0.0 && k.is_finite()) || rgba.len() != w as usize * h as usize * 4 {
        return false;
    }
    let Some(svg) = Svg::parse(text.as_bytes()) else { return false };
    let Some(size) = IntSize::from_wh(w, h) else { return false };
    let Some(mut layer) = Pixmap::from_vec(rgba.to_vec(), size) else { return false };
    let mut renderer = render::Renderer::new(&svg.doc, &svg.css, w, h, 0xFF00_0000);
    let at = render::At { ts: Transform::from_scale(k, k), viewport: render::Viewport { x: 0.0, y: 0.0, width: w as f32 / k, height: h as f32 / k }, depth: 1 };
    let bounds = Rect::from_xywh(bbox[0] / k, bbox[1] / k, bbox[2] / k, bbox[3] / k);
    renderer.apply_filter(id, &mut layer, at, bounds);
    rgba.copy_from_slice(layer.data());
    true
}

/// 画像そのものの大きさ（px）。width と height、なければ viewBox、どれもなければ 300x150
pub fn size(bytes: &[u8]) -> Option<(u32, u32)> {
    Some(Svg::parse(bytes)?.size())
}

/// 内在寸法。根が svg 要素でなければ None
pub fn intrinsic(bytes: &[u8], fragment: &str) -> Option<Intrinsic> {
    Some(Svg::parse(bytes)?.with_fragment(fragment).intrinsic())
}

/// width x height の画素に描く。1 画素は 0xAARRGGBB（乗算済みでない）。current_color は currentColor の色（0xAARRGGBB）
pub fn render(bytes: &[u8], width: u32, height: u32, current_color: u32) -> Option<Vec<u32>> {
    render_view(bytes, "", width, height, current_color)
}

/// render と同じ。fragment が view 要素の id なら、その viewBox で見せる
pub fn render_view(bytes: &[u8], fragment: &str, width: u32, height: u32, current_color: u32) -> Option<Vec<u32>> {
    Some(Svg::parse(bytes)?.with_fragment(fragment).render(width, height, current_color)?.0)
}

/// render_view と同じ。文字を letters の字で描く
pub fn render_text(bytes: &[u8], fragment: &str, width: u32, height: u32, current_color: u32, letters: &mut dyn Type) -> Option<Vec<u32>> {
    let svg = Svg::parse(bytes)?.with_fragment(fragment);
    Some(svg.render_with(width, height, current_color, Some(letters))?.0)
}

/// d 属性のパスの中の濃さ（0〜255）を、width × height の面に描く。パスは scale 倍して (x, y) へ動かす
pub fn coverage(d: &str, even_odd: bool, scale: f32, (x, y): (f32, f32), width: u32, height: u32) -> Option<Vec<u8>> {
    use tiny_skia::{FillRule, Mask, Transform};
    let mut mask = Mask::new(width, height)?;
    let ts = Transform::from_row(scale, 0.0, 0.0, scale, x, y);
    if let Some(path) = path::data(d)
        && render::in_range(path.bounds(), 0.0, ts)
    {
        mask.fill_path(&path, if even_odd { FillRule::EvenOdd } else { FillRule::Winding }, true, ts);
    }
    Some(mask.take())
}
