// インライン svg: 部分木を SVG の文章にして、画像（data: URL）として描く
// CSS で決まった塗りなどは属性に焼き込む（svg クレートは CSS の継承を知らないため）
use alloc::collections::BTreeMap;
use alloc::string::String;
use alloc::vec::Vec;
use core::fmt::Write;

use engine::css::{Color, Display, ONE, PX, Style, SvgPaint, Visibility};
use engine::{AttrNamespace, NodeId, NodeKind, Namespace, names};

use crate::*;

/// 文章の大きさの上限（バイト）
const MAX_TEXT: usize = 8 << 20;
/// 要素の数の上限
const MAX_NODES: u32 = 8000;
/// use などで文書の別の場所から借りる入れ子の上限
const MAX_BORROW: u32 = 6;
/// 同じ中身の svg を探すために覚えておく数
const MAX_DRAWINGS: usize = 8;

struct Out {
    text: String,
    nodes: u32,
    // 部分木の中の id
    defined: Vec<String>,
    // 書いた要素（順に）
    order: Vec<NodeId>,
    // 参照した id
    wanted: Vec<String>,
}

fn escape(out: &mut String, s: &str) {
    // 書き換える字はまれなので、間をまとめて写す
    let mut from = 0;
    for (at, c) in s.bytes().enumerate() {
        let to = match c {
            b'&' => "&amp;",
            b'<' => "&lt;",
            b'>' => "&gt;",
            b'"' => "&quot;",
            _ => continue,
        };
        out.push_str(&s[from..at]);
        out.push_str(to);
        from = at + 1;
    }
    out.push_str(&s[from..]);
}

fn color_text(out: &mut String, c: Color) {
    let (r, g, b, a) = c.rgba();
    if a == 255 {
        let _ = write!(out, "#{r:02x}{g:02x}{b:02x}");
    } else {
        let _ = write!(out, "rgba({r},{g},{b},{:.3})", a as f32 / 255.0);
    }
}

// url(#id) の id を集める
fn scan_urls(s: &str, wanted: &mut Vec<String>) {
    let mut rest = s;
    while let Some(at) = rest.find("url(") {
        rest = &rest[at + 4..];
        let end = rest.find(')').unwrap_or(rest.len());
        let id = rest[..end].trim().trim_matches(['"', '\'']);
        if let Some(id) = id.strip_prefix('#') {
            wanted.push(String::from(id));
        }
    }
}

fn base64(bytes: &[u8]) -> String {
    const T: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut s = String::with_capacity(bytes.len().div_ceil(3) * 4);
    for c in bytes.chunks(3) {
        let n = (c[0] as u32) << 16 | (*c.get(1).unwrap_or(&0) as u32) << 8 | *c.get(2).unwrap_or(&0) as u32;
        for i in 0..4 {
            if i <= c.len() {
                s.push(T[(n >> (18 - 6 * i) & 63) as usize] as char);
            } else {
                s.push('=');
            }
        }
    }
    s
}

/// 文書の中の svg 要素を、w x h（CSS の px）の SVG の文章にする。書いた要素の並びも返す
pub fn svg_markup(doc: &Document, styles: &Styles, measure: &mut dyn Measure, svg: NodeId, w: f32, h: f32) -> Option<(String, Vec<NodeId>)> {
    let counters = Default::default();
    Lay::new(doc, styles, Viewport { width: 1, height: 1, scale: 64 }, measure, &counters).svg_text(svg, w, h).map(|(text, order, _)| (text, order))
}

impl<'a> Lay<'a> {
    // 木（文書か shadow root）ごとの id → 要素（最初に要るときに作る。同じ id は先のものが勝つ）
    fn svg_id_map(&mut self) -> &BTreeMap<(NodeId, &'a str), NodeId> {
        let doc = self.doc;
        self.svg_ids.get_or_insert_with(|| {
            let mut map = BTreeMap::new();
            for tree in core::iter::once(doc.root()).chain(doc.shadow_roots()) {
                for n in doc.descendants(tree) {
                    if doc.kind(n) == NodeKind::Element
                        && let Some(id) = doc.attr(n, names::ID).filter(|id| !id.is_empty())
                    {
                        map.entry((tree, id)).or_insert(n);
                    }
                }
            }
            map
        })
    }

    /// 要素 n と子孫を書く。root は svg の根（属性の扱いが違う）、borrowed は文書の別の場所から借りたもの
    fn svg_write(&self, o: &mut Out, n: NodeId, parent: Option<Style<'a>>, root: bool, borrowed: bool) {
        let doc = self.doc;
        if o.nodes >= MAX_NODES || o.text.len() > MAX_TEXT {
            return;
        }
        o.nodes += 1;
        o.order.push(n);
        let atoms = doc.atoms();
        let tag = atoms.name(doc.tag(n));
        let st = self.styles.plain(n);
        // 計算済みスタイルがない（display: none の中）要素は、借りたものでなければ描かない
        if st.is_none() && !root && !borrowed && parent.is_some() {
            return;
        }
        o.text.push('<');
        o.text.push_str(tag);
        // CSS と属性で決まった値。親（なければ初期値）と違うものと、属性のあるものを style 属性の末尾に足す
        let mut css = String::new();
        let mut baked: Vec<&str> = Vec::new();
        // 名前空間のない属性の (名前, 値)
        let plain: Vec<(&str, &str)> = doc.attrs(n).iter().filter(|a| a.ns == AttrNamespace::None).map(|a| (atoms.name(a.name), doc.attr_value(a))).collect();
        if let Some(st) = st {
            let t = st.text;
            let first = engine::css::TextStyle::initial();
            let p = parent.map_or(&first, |p| p.text);
            let mut put = |name: &'static str, differs: bool, v: &dyn Fn(&mut String)| {
                // 線の幅の割合は、図形の大きさで決まる
                if !differs && plain.iter().find(|a| a.0 == name).is_none_or(|a| a.1.contains('%')) {
                    return;
                }
                baked.push(name);
                let _ = write!(css, ";{name}:");
                v(&mut css);
            };
            let paint = |p: SvgPaint| move |s: &mut String| match p {
                SvgPaint::None => s.push_str("none"),
                SvgPaint::Current => s.push_str("currentColor"),
                SvgPaint::Color(c) => color_text(s, c),
                SvgPaint::Url(id) => s.push_str(self.styles.string(id)),
            };
            let ratio = |v: i32| move |s: &mut String| _ = write!(s, "{:.3}", v as f32 / ONE as f32);
            let px = |v: i32| move |s: &mut String| _ = write!(s, "{:.3}", v as f32 / PX as f32);
            let word = |v: &'static str| move |s: &mut String| s.push_str(v);
            put("color", p.color != t.color, &|s| color_text(s, t.color));
            put("fill", p.fill != t.fill, &paint(t.fill));
            put("stroke", p.stroke != t.stroke, &paint(t.stroke));
            put("stroke-width", p.stroke_width != t.stroke_width, &px(t.stroke_width));
            put("fill-opacity", p.fill_opacity != t.fill_opacity, &ratio(t.fill_opacity));
            put("stroke-opacity", p.stroke_opacity != t.stroke_opacity, &ratio(t.stroke_opacity));
            put("stroke-linecap", p.stroke_linecap != t.stroke_linecap, &word(t.stroke_linecap.name()));
            put("stroke-linejoin", p.stroke_linejoin != t.stroke_linejoin, &word(t.stroke_linejoin.name()));
            put("stroke-miterlimit", p.stroke_miterlimit != t.stroke_miterlimit, &ratio(t.stroke_miterlimit));
            put("stroke-dasharray", p.stroke_dasharray != t.stroke_dasharray, &|s| {
                let list = self.styles.dash_array(t.stroke_dasharray);
                if list.is_empty() {
                    s.push_str("none");
                }
                for (i, &(percent, v)) in list.iter().enumerate() {
                    s.push_str(if i == 0 { "" } else { "," });
                    _ = if percent == 1 { write!(s, "{}%", v as f32 / 65536.0) } else { write!(s, "{}", v as f32 / PX as f32) };
                }
            });
            if let Some(v) = len_css(t.stroke_dashoffset) {
                put("stroke-dashoffset", p.stroke_dashoffset != t.stroke_dashoffset, &|s| s.push_str(&v));
            }
            put("fill-rule", p.fill_rule != t.fill_rule, &word(t.fill_rule.name()));
            put("clip-rule", p.clip_rule != t.clip_rule, &word(t.clip_rule.name()));
            put("visibility", p.visibility != t.visibility, &word(if t.visibility == Visibility::Visible { "visible" } else { "hidden" }));
            if matches!(tag, "text" | "tspan" | "textPath") {
                put("text-anchor", p.text_anchor != t.text_anchor, &word(t.text_anchor.name()));
                put("dominant-baseline", p.dominant_baseline != t.dominant_baseline, &word(t.dominant_baseline.name()));
                let whole = tag == "text";
                put("font-size", whole || p.font_size != t.font_size, &px(t.font_size));
                put("font-weight", whole || p.font_weight != t.font_weight, &|s| _ = write!(s, "{}", t.font_weight));
                put("font-style", whole || p.font_style != t.font_style, &word(t.font_style.name()));
                put("letter-spacing", whole || p.letter_spacing != t.letter_spacing, &px(t.letter_spacing));
                put("font-family", whole || p.font_family != t.font_family, &|s| s.push_str(&self.styles.font_family_text(t.font_family)));
            }
            if tag == "stop" {
                put("stop-color", true, &|s| color_text(s, st.boxs.stop_color));
                put("stop-opacity", true, &ratio(st.boxs.stop_opacity));
            }
            if !root {
                put("opacity", st.boxs.opacity != ONE, &ratio(st.boxs.opacity));
                put("display", st.boxs.display == Display::None, &word("none"));
            }
        }
        // 変形も足す（根は HTML の箱なので除く）
        if let (Some(st), false) = (st, root) {
            let b = &st.border;
            for (name, id) in [("transform", b.transform), ("translate", b.translate), ("rotate", b.rotate), ("scale", b.scale)] {
                if id != 0 {
                    let _ = write!(css, ";{name}:");
                    let mut first = true;
                    for f in self.styles.transform_list(id) {
                        if !first {
                            css.push(' ');
                        }
                        first = false;
                        transform_css(&mut css, f, name != "transform");
                    }
                }
            }
            // 変形の基準は、変形があるときだけ要る
            let moved = [b.transform, b.translate, b.rotate, b.scale] != [0; 4];
            if moved || plain.iter().any(|a| matches!(a.0, "transform" | "gradientTransform" | "patternTransform")) {
                let (x, y) = (b.transform_origin[0], b.transform_origin[1]);
                if let (Some(x), Some(y)) = (len_css(x), len_css(y)) {
                    let _ = write!(css, ";transform-origin:{x} {y}");
                }
                let name = match b.transform_box {
                    engine::css::TransformBox::ViewBox => "view-box",
                    engine::css::TransformBox::ContentBox => "content-box",
                    engine::css::TransformBox::BorderBox => "border-box",
                    engine::css::TransformBox::FillBox => "fill-box",
                    engine::css::TransformBox::StrokeBox => "stroke-box",
                };
                let _ = write!(css, ";transform-box:{name}");
            }
        }
        let mut styled = false;
        for a in doc.attrs(n) {
            let (prefix, local) = doc.attr_serialized(a);
            let prefix = match prefix {
                "" if a.ns != AttrNamespace::None && local == "xmlns" => continue, // 根に書いてある
                "" => "",
                "xlink" => "xlink:",
                "xml" => "xml:",
                _ => continue,
            };
            if a.ns == AttrNamespace::None
                && (root && matches!(local, "width" | "height" | "xmlns" | "style" | "opacity" | "transform") || baked.contains(&local))
            {
                continue;
            }
            let mut value = doc.attr_value(a);
            // スタイルのない所（display: none の中から借りたもの）の var() は、代わりの値にする。なければ継承に任せる
            if let Some(rest) = value.trim().strip_prefix("var(") {
                match rest.strip_suffix(')').and_then(|r| r.split_once(',')) {
                    Some((_, fallback)) if !fallback.contains("var(") => value = fallback.trim(),
                    _ => continue,
                }
            }
            let _ = write!(o.text, " {prefix}{local}=\"");
            escape(&mut o.text, value);
            if local == "style" && a.ns == AttrNamespace::None && !css.is_empty() {
                styled = true;
                escape(&mut o.text, &css);
            }
            o.text.push('"');
            if local == "id" && a.ns == AttrNamespace::None {
                o.defined.push(String::from(value));
            } else if local == "href" {
                if let Some(id) = value.trim().strip_prefix('#') {
                    o.wanted.push(String::from(id));
                }
            } else if value.contains("url(") {
                scan_urls(value, &mut o.wanted);
            }
        }
        scan_urls(&css, &mut o.wanted);
        if !css.is_empty() && !styled {
            o.text.push_str(" style=\"");
            escape(&mut o.text, &css[1..]);
            o.text.push('"');
        }
        o.text.push('>');
        let mut c = doc.first_child(n);
        while let Some(k) = c {
            match doc.kind(k) {
                NodeKind::Element if doc.namespace(k) == Namespace::Svg => {
                    self.svg_write(o, k, st, false, borrowed);
                }
                NodeKind::Text => {
                    let t = doc.text(k);
                    if tag == "style" {
                        scan_urls(t, &mut o.wanted);
                    }
                    escape(&mut o.text, t);
                }
                _ => {}
            }
            c = doc.next_sibling(k);
        }
        o.text.push_str("</");
        o.text.push_str(tag);
        o.text.push('>');
    }

    /// svg 要素 node を、w x h（CSS の px）の SVG の文章にする。書いた要素の並び（借りたものは除く）と、ほかの要素を指しているかも返す
    fn svg_text(&mut self, node: NodeId, w: f32, h: f32) -> Option<(String, Vec<NodeId>, bool)> {
        let doc = self.doc;
        let mut o = Out { text: String::new(), nodes: 0, order: Vec::new(), defined: Vec::new(), wanted: Vec::new() };
        self.svg_write(&mut o, node, None, true, false);
        if o.text.is_empty() {
            return None;
        }
        // 開始タグ（`<svg`）の直後に、名前空間と大きさを入れる
        let mut head = String::from(" xmlns=\"http://www.w3.org/2000/svg\" xmlns:xlink=\"http://www.w3.org/1999/xlink\"");
        let _ = write!(head, " width=\"{w:.2}\" height=\"{h:.2}\"");
        if !doc.attrs(node).iter().any(|a| doc.atoms().name(a.name) == "viewBox") {
            let _ = write!(head, " viewBox=\"0 0 {w:.2} {h:.2}\"");
        }
        o.text.insert_str(4, &head);
        let refers = !o.wanted.is_empty();
        // 部分木の外にある参照先（use の先、グラデーションなど）を、末尾の defs に写す
        let mut defs = Out { text: String::new(), nodes: o.nodes, order: Vec::new(), defined: core::mem::take(&mut o.defined), wanted: core::mem::take(&mut o.wanted) };
        let tree = core::iter::successors(Some(node), |&n| doc.parent(n)).last().unwrap_or(node);
        self.svg_borrow(&mut defs, tree, Some(node));
        if !defs.text.is_empty() {
            let end = o.text.rfind("</svg>")?;
            o.text.truncate(end);
            o.text.push_str("<defs>");
            o.text.push_str(&defs.text);
            o.text.push_str("</defs></svg>");
        }
        if o.text.len() > MAX_TEXT {
            return None;
        }
        Some((o.text, o.order, refers))
    }

    /// defs.wanted の id を、tree の中から defs に写す（inside_of の部分木にあるものは、すでに書いてある）
    fn svg_borrow(&mut self, defs: &mut Out, tree: NodeId, inside_of: Option<NodeId>) {
        let doc = self.doc;
        let mut done = 0;
        let mut round = 0;
        while done < defs.wanted.len() && round < MAX_BORROW * 16 {
            let id = defs.wanted[done].clone();
            done += 1;
            round += 1;
            if defs.defined.iter().any(|d| *d == id) {
                continue;
            }
            let Some(target) = self.svg_id_map().get(&(tree, id.as_str())).copied() else { continue };
            if doc.namespace(target) != Namespace::Svg {
                continue;
            }
            let mut inside = false;
            let mut p = Some(target);
            while let Some(q) = p {
                if Some(q) == inside_of {
                    inside = true;
                    break;
                }
                p = doc.parent(q);
            }
            if inside {
                continue;
            }
            defs.defined.push(id);
            // 継承する値は、借りた先（use）から受けるので、元の親と比べて違うものだけ焼く
            let parent = doc.parent(target).and_then(|p| self.styles.plain(p));
            self.svg_write(defs, target, parent, false, true);
        }
    }

    /// 要素 node の clip-path か mask（attr）が文書の #id を指すとき、それを w x h（CSS の px）全体に掛けた黒い面の画像（data: URL）。濃さが切り抜きになる
    pub(crate) fn svg_reference(&mut self, node: NodeId, attr: &str, id: &str, w: f32, h: f32) -> Option<String> {
        let doc = self.doc;
        let tree = core::iter::successors(Some(node), |&n| doc.parent(n)).last().unwrap_or(node);
        let target = self.svg_id_map().get(&(tree, id)).copied()?;
        let expect = if attr == "mask" { "mask" } else { "clipPath" };
        if doc.namespace(target) != Namespace::Svg || doc.atoms().name(doc.tag(target)) != expect {
            return None;
        }
        let mut defs = Out { text: String::new(), nodes: 0, order: Vec::new(), defined: Vec::new(), wanted: alloc::vec![String::from(id)] };
        self.svg_borrow(&mut defs, tree, None);
        if defs.text.is_empty() || defs.text.len() > MAX_TEXT {
            return None;
        }
        let mut text = String::new();
        let _ = write!(text, "<svg xmlns=\"http://www.w3.org/2000/svg\" xmlns:xlink=\"http://www.w3.org/1999/xlink\" width=\"{w:.2}\" height=\"{h:.2}\" viewBox=\"0 0 {w:.2} {h:.2}\"><defs>");
        text.push_str(&defs.text);
        let _ = write!(text, "</defs><rect width=\"{w:.2}\" height=\"{h:.2}\" fill=\"#000\" {attr}=\"url(#");
        escape(&mut text, id);
        text.push_str(")\"/></svg>");
        let mut url = String::from("data:image/svg+xml;base64,");
        url.push_str(&base64(text.as_bytes()));
        Some(url)
    }

    /// filter: url(#id) を、文書の <filter> を掛ける段にする。(url の文字列の番号, 段, 絵が広がる幅（左, 上, 右, 下。画素）)
    /// ink は子の絵の範囲（画素）、reference は箱（1/64 画素）、sc は CSS の 1px の画素数
    pub(crate) fn filter_refs(&mut self, node: NodeId, st: Style<'a>, ink: [i32; 4], reference: Option<[i32; 4]>, sc: f32) -> Vec<(u32, Filter, [i32; 4])> {
        let doc = self.doc;
        let styles = self.styles;
        let mut out = Vec::new();
        for f in styles.filters(st.border.filter) {
            let engine::css::FilterFn::Url(u) = *f else { continue };
            if out.len() >= 4 || out.iter().any(|r: &(u32, Filter, [i32; 4])| r.0 == u) {
                continue;
            }
            let Some(id) = styles.string(u).trim().strip_prefix('#') else { continue };
            let tree = core::iter::successors(Some(node), |&n| doc.parent(n)).last().unwrap_or(node);
            let Some(target) = self.svg_id_map().get(&(tree, id)).copied() else { continue };
            if doc.namespace(target) != Namespace::Svg || doc.atoms().name(doc.tag(target)) != "filter" {
                continue;
            }
            let mut defs = Out { text: String::new(), nodes: 0, order: Vec::new(), defined: Vec::new(), wanted: alloc::vec![String::from(id)] };
            self.svg_borrow(&mut defs, tree, None);
            if defs.text.is_empty() || defs.text.len() > MAX_TEXT || self.out.text.len() > MAX_TEXT * 8 {
                continue;
            }
            let attr = |name: &str| doc.attrs(target).iter().find(|a| a.ns == AttrNamespace::None && doc.atoms().name(a.name) == name).map(|a| doc.attr_value(a));
            // 領域（箱の左上から。画素）。objectBoundingBox なら箱の割合、userSpaceOnUse なら CSS の長さ
            let [bx, by, bw, bh] = match reference {
                Some([x, y, w, h]) => [px_of(x), px_of(y), px_of(w).max(1), px_of(h).max(1)],
                None => [ink[0], ink[1], (ink[2] - ink[0]).max(1), (ink[3] - ink[1]).max(1)],
            };
            let bbox_units = attr("filterUnits") != Some("userSpaceOnUse");
            let num = |name: &str, default: f32| {
                let Some(t) = attr(name) else { return default };
                let t = t.trim();
                match t.strip_suffix('%').map(str::trim).map(str::parse::<f32>) {
                    Some(Ok(v)) => v / 100.0,
                    Some(Err(_)) => default,
                    None => t.trim_end_matches("px").parse::<f32>().unwrap_or(default),
                }
            };
            let (fx, fy, fw, fh) = (num("x", -0.1), num("y", -0.1), num("width", 1.2), num("height", 1.2));
            let (rx, ry, rw, rh) = if bbox_units {
                (bx as f32 + fx * bw as f32, by as f32 + fy * bh as f32, fw * bw as f32, fh * bh as f32)
            } else {
                // 割合は、要素の箱の大きさに対する値とみなす
                let user = |name: &str, v: f32, base: f32| if attr(name).is_some_and(|t| t.trim().ends_with('%')) { v * base } else { v * sc };
                (bx as f32 + user("x", fx, bw as f32), by as f32 + user("y", fy, bh as f32), user("width", fw, bw as f32), user("height", fh, bh as f32))
            };
            let cap = |v: f32| (v.max(0.0) as i32).min(2000);
            let grow = [cap(ink[0] as f32 - rx), cap(ink[1] as f32 - ry), cap(rx + rw - ink[2] as f32), cap(ry + rh - ink[3] as f32)];
            let mut text = String::from(id);
            text.push('\n');
            let _ = write!(text, "<svg xmlns=\"http://www.w3.org/2000/svg\" xmlns:xlink=\"http://www.w3.org/1999/xlink\" width=\"1\" height=\"1\"><defs>");
            text.push_str(&defs.text);
            text.push_str("</defs></svg>");
            let start = self.out.text.len() as u32;
            self.out.text.push_str(&text);
            let origin = (ink[0] - grow[0], ink[1] - grow[1]);
            let filter = Filter::Reference { start, len: text.len() as u32, bbox: [(bx - origin.0) as f32, (by - origin.1) as f32, bw as f32, bh as f32], k: sc };
            out.push((u, filter, grow));
        }
        out
    }

    /// svg_text の画像の番号（場所は data: URL。is_drawing で見分ける）
    pub(crate) fn svg_image(&mut self, node: NodeId, w: f32, h: f32) -> Option<u32> {
        let size = [w, h];
        if let Some(d) = self.drawings.iter().find(|d| d.1 == size && self.same_svg(d.0, node)) {
            return Some(d.2);
        }
        let (text, _, refers) = self.svg_text(node, w, h)?;
        let mut url = String::from("data:image/svg+xml;base64,");
        url.push_str(&base64(text.as_bytes()));
        let id = self.name_id(alloc::borrow::Cow::Owned(url));
        if !refers {
            if self.drawings.len() >= MAX_DRAWINGS {
                self.drawings.remove(0);
            }
            self.drawings.push((node, size, id));
        }
        Some(id)
    }

    /// svg_write が同じ文章を書く要素か
    fn same_svg(&self, a: NodeId, b: NodeId) -> bool {
        let doc = self.doc;
        let (mut x, mut y) = (a, b);
        for _ in 0..MAX_NODES {
            let same = doc.kind(x) == doc.kind(y)
                && match doc.kind(x) {
                    NodeKind::Element => {
                        let (p, q) = (doc.attrs(x), doc.attrs(y));
                        self.styles.same_style(x, y)
                            && doc.namespace(x) == doc.namespace(y)
                            && doc.tag(x) == doc.tag(y)
                            && p.len() == q.len()
                            && p.iter().zip(q).all(|(p, q)| p.ns == q.ns && doc.attr_serialized(p) == doc.attr_serialized(q) && doc.attr_value(p) == doc.attr_value(q))
                    }
                    NodeKind::Text => doc.text(x) == doc.text(y),
                    _ => true,
                };
            if !same {
                return false;
            }
            // 文書順に次へ進む
            let down = (doc.first_child(x), doc.first_child(y));
            let mut next = down;
            while next == (None, None) {
                if x == a || y == b {
                    return x == a && y == b;
                }
                next = (doc.next_sibling(x), doc.next_sibling(y));
                if next == (None, None) {
                    let (Some(p), Some(q)) = (doc.parent(x), doc.parent(y)) else { return false };
                    (x, y) = (p, q);
                }
            }
            let (Some(p), Some(q)) = next else { return false };
            (x, y) = (p, q);
        }
        false
    }

    /// 持ち主のいる文字列の画像を rect（1/64 画素）に描く
    pub(crate) fn image_owned(&mut self, src: String, x: i32, y: i32, w: i32, h: i32) {
        self.picture(alloc::borrow::Cow::Owned(src), x, y, w, h, false);
    }
}

/// src が、文書の中の svg から作った画像の場所か
pub fn is_drawing(src: &str) -> bool {
    src.starts_with("data:image/svg+xml;base64,PHN2ZyB4bWxucz0i") && !src.contains('#')
}

// 長さの CSS の書き方。calc() は書けない
fn len_css(len: engine::css::Len) -> Option<String> {
    use engine::css::Len;
    match len {
        Len::Px(v) => Some(alloc::format!("{}px", v as f32 / 64.0)),
        Len::Percent(v) => Some(alloc::format!("{}%", v as f32 / 65536.0)),
        _ => None,
    }
}

// 変換の関数 1 つの CSS の書き方。individual は translate などのプロパティの値（関数名なし）
fn transform_css(out: &mut String, f: &engine::css::TransformFn, individual: bool) {
    use engine::css::TransformFn::*;
    let n = |v: i32| v as f32 / 65536.0;
    let l = |len| len_css(len).unwrap_or_else(|| String::from("0px"));
    let _ = match *f {
        Matrix(m) => write!(out, "matrix({},{},{},{},{},{})", n(m[0]), n(m[1]), n(m[4]), n(m[5]), n(m[12]), n(m[13])),
        Translate { x, y, .. } if individual => write!(out, "{} {}", l(x), l(y)),
        Translate { x, y, .. } => write!(out, "translate({},{})", l(x), l(y)),
        Scale { x, y, .. } if individual => write!(out, "{} {}", n(x), n(y)),
        Scale { x, y, .. } => write!(out, "scale({},{})", n(x), n(y)),
        Rotate { deg, .. } if individual => write!(out, "{}deg", n(deg)),
        Rotate { deg, .. } => write!(out, "rotate({}deg)", n(deg)),
        Skew { x, y } => write!(out, "skew({}deg,{}deg)", n(x), n(y)),
        Perspective(_) => Ok(()),
    };
}
