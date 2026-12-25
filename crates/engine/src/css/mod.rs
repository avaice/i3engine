//! CSS: 構文解析、セレクタ、カスケード、計算済みスタイル

mod cascade;
mod color;
mod fontface;
mod complex;
mod math;
mod media;
mod contain;
mod motion;
mod timeline;
mod props;
mod query;
mod registered;
#[rustfmt::skip]
mod props_gen;
mod selector;
pub mod serialize;
mod sheet;
mod style;
pub(crate) mod syntax;
pub(crate) mod token;
mod ua;
pub(crate) mod value;
mod zoom;

pub use color::Interpolation;
pub use cascade::{Cascade, DimsFn, Dims, FontQuery, MotionEvent, MotionEventKind, Scroller, Span, States, Stats, Style, Styles, Timeline, Update};
pub use fontface::{FaceStyle, FontDisplay, FontFaceRule, FontSrc};
pub use media::Env;
pub use props::Unsupported;
pub use query::{SelectorList, parse_selector};
pub use props_gen::Prop;
pub use selector::Pseudo;
pub use sheet::{Descriptor, Import, ImportId, Origin, SheetId, StyleSheets};
pub use style::*;
pub use value::{CalcOp, Color, Len, ONE, PX};

use alloc::string::String;
use alloc::vec::Vec;

use crate::{Document, NodeId, NodeKind, names};

/// 文書が読み込むスタイルシート
#[derive(Clone, Copy, Debug)]
pub enum StyleSource<'a> {
    /// `<link rel=stylesheet>`。href は書かれていたまま（解決して取りに行くのは呼び出し側）
    Link { node: NodeId, href: &'a str, media: Option<&'a str> },
    /// `<style>`。中身は `style_text` で取り出す
    Inline { node: NodeId, media: Option<&'a str> },
}

impl StyleSource<'_> {
    /// `<link>` か `<style>` の要素
    pub fn node(&self) -> NodeId {
        let (StyleSource::Link { node, .. } | StyleSource::Inline { node, .. }) = *self;
        node
    }
}

/// 文書の中の `<link rel=stylesheet>` と `<style>` を、文書順に並べる
pub fn style_sources(doc: &Document) -> Vec<StyleSource<'_>> {
    tree_sources(doc, doc.root())
}

/// 木 1 つ（文書か shadow root）の中の `<link rel=stylesheet>` と `<style>`。
/// このあとに `Document::adopted_sheets` が続く
pub fn tree_sources(doc: &Document, root: NodeId) -> Vec<StyleSource<'_>> {
    let mut out = Vec::new();
    for n in doc.descendants(root) {
        if doc.kind(n) != NodeKind::Element {
            continue;
        }
        let media = doc.attr(n, names::MEDIA);
        if doc.is_html(n, names::LINK) {
            let rel = doc.attr(n, names::REL).unwrap_or("");
            let has = |word: &str| rel.split_ascii_whitespace().any(|w| w.eq_ignore_ascii_case(word));
            if let Some(href) = doc.attr(n, names::HREF)
                && has("stylesheet")
                && !has("alternate")
                && doc.attr(n, names::DISABLED).is_none()
                && !href.is_empty()
            {
                out.push(StyleSource::Link { node: n, href, media });
            }
        } else if doc.is_html(n, names::STYLE) {
            let ty = doc.attr(n, names::TYPE).unwrap_or("");
            if ty.is_empty() || ty.trim().eq_ignore_ascii_case("text/css") {
                out.push(StyleSource::Inline { node: n, media });
            }
        }
    }
    out
}

/// `<style>` 要素の中身（CSSOM で変えられていれば、その規則の文字列）
pub fn style_text(doc: &Document, node: NodeId) -> String {
    let s = style_text_plain(doc, node);
    match doc.sheet_text(node, &s) {
        Some(t) => String::from(t),
        None => s,
    }
}

/// `<style>` 要素のテキストの子をつないだもの
pub(crate) fn style_text_plain(doc: &Document, node: NodeId) -> String {
    let mut s = String::new();
    for c in doc.children(node) {
        if doc.kind(c) == NodeKind::Text {
            s.push_str(doc.text(c));
        }
    }
    s
}

/// CSS の色を 1 つだけ書いた文字列（canvas の fillStyle など）。currentcolor と、色でないものは None
pub fn parse_color(text: &str) -> Option<Color> {
    let mut tk = token::Tokens::new();
    tk.tokenize(text);
    match value::parse_color(text, &tk, 0, tk.toks.len())? {
        value::ColorValue::Rgba(color) => Some(color),
        _ => None,
    }
}
