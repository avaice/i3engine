// getComputedStyle の値。大きさ・余白・位置は、並べた箱から使用値を求める（CSSOM §9 Resolved Values）
use alloc::format;
use alloc::string::String;
use alloc::vec::Vec;

use engine::css::serialize::{self, number};
use engine::css::{Cascade, Dims, Display, Len, Position, Pseudo, RepeatCount, States, Style, StyleSheets, Styles, Track};
use engine::{Document, NodeId, NodeKind};

use crate::{FontSpec, Layouter, Measure, Rect, Viewport};

/// 擬似要素の名前（:before も ::before も）
fn pseudo_of(name: &str) -> Option<Pseudo> {
    let name = name.trim_start_matches(':');
    [("before", Pseudo::Before), ("after", Pseudo::After), ("marker", Pseudo::Marker), ("first-letter", Pseudo::FirstLetter), ("placeholder", Pseudo::Placeholder), ("backdrop", Pseudo::Backdrop)]
        .into_iter()
        .find(|e| name.eq_ignore_ascii_case(e.0))
        .map(|e| e.1)
}

pub(crate) struct Resolver<'a> {
    pub layouter: &'a Layouter,
    pub doc: &'a Document,
    pub styles: &'a Styles,
    pub viewport: Viewport,
}

// コンテナの大きさに合わせて並べ直す回数の上限
const PASSES: usize = 8;

/// ch・ic を解くための、フォントの寸法を引く口（Cascade::with_dims に渡す）。並べるときと同じフォントで測る
/// scale は 1 CSS px の画素数（1/64 単位）
pub fn font_dims(measure: &mut dyn Measure, scale: i32) -> impl FnMut(&engine::css::FontQuery) -> engine::css::Dims + '_ {
    let scale = scale.max(1) as i64;
    move |q| {
        let px = ((q.size.clamp(0, 1 << 20) as i64 * scale + 2048) >> 12).min(1000) as u16;
        let names: Vec<&str> = q.names.to_vec();
        let family = if names.is_empty() { 0 } else { measure.family(&names) };
        let spec = FontSpec {
            mono: q.mono,
            bold: q.weight >= 600,
            italic: q.italic,
            px,
            weight: q.weight.clamp(1, 1000),
            family,
            vary: 0,
            features: 0,
            synth: 3,
            letter: 0,
            word: 0,
            turn: 0,
            glyphs: Default::default(),
        };
        // 1/64 画素 → 1/64 CSS px
        let mut css = |c: char| (measure.advance(spec, c) as i64 * 4096 / (scale * 64)).clamp(0, 1 << 24) as i32;
        let (ch, ic) = (css('0'), css('水'));
        let (x, cap) = measure.heights(spec);
        let conv = |v: i32| if v > 0 { (v as i64 * 4096 / (scale * 64)).clamp(0, 1 << 24) as i32 } else { -1 };
        Dims { ch, ic, ex: conv(x), cap: conv(cap) }
    }
}

/// 文書を並べる。コンテナの大きさが変わったら、その中のスタイルを計算し直して並べ直す
pub fn layout_styled(layouter: &mut Layouter, cascade: &Cascade, doc: &Document, styles: &mut Styles, states: &States, viewport: Viewport, measure: &mut dyn Measure) {
    layouter.layout(doc, styles, viewport, measure);
    for _ in 0..PASSES {
        if !cascade.sized(styles) || !set_containers(layouter, doc, styles, viewport) {
            break;
        }
        let update = cascade.with_dims(&mut font_dims(&mut *measure, viewport.scale), |c| c.update(styles, doc, states, &Default::default()));
        layouter.mark_update(&update);
        layouter.layout(doc, styles, viewport, measure);
    }
}

/// コンテナ（container-type）の中身の大きさ（1/64 CSS px）を styles に伝える。スタイルを計算し直すことになれば true
fn set_containers(layouter: &Layouter, doc: &Document, styles: &mut Styles, viewport: Viewport) -> bool {
    let nodes = styles.containers(doc);
    let sizes: Vec<_> = {
        let r = Resolver { layouter, doc, styles, viewport };
        let size = |&node: &NodeId| r.inner(node, styles.used(node)?, true).map(|[_, _, w, h]| (node, w, h));
        nodes.iter().filter_map(size).collect()
    };
    styles.set_containers(&sizes)
}

impl Resolver<'_> {
    /// 画素 → 1/64 CSS px
    fn css(&self, px: i32) -> i32 {
        (px as i64 * 64 * 64 / self.viewport.scale.max(1) as i64) as i32
    }

    /// 枠の外側（1/64 CSS px）
    pub(crate) fn rect(&self, node: NodeId) -> Option<[i32; 4]> {
        let Rect { x, y, w, h } = self.layouter.rect(node)?;
        Some([self.css(x), self.css(y), self.css(w), self.css(h)])
    }

    /// 枠の内側。pad なら詰め物の内側
    pub(crate) fn inner(&self, node: NodeId, style: Style<'_>, pad: bool) -> Option<[i32; 4]> {
        let [x, y, w, h] = self.rect(node)?;
        let mut e = style.border.width;
        if pad {
            let base = self.parent(node).1;
            for (e, p) in e.iter_mut().zip(style.size.padding) {
                *e += self.styles.resolve(p, base).unwrap_or(0);
            }
        }
        Some([x + e[3], y + e[0], (w - e[1] - e[3]).max(0), (h - e[0] - e[2]).max(0)])
    }

    // 要素 node の箱の中の、行の長さ。ルートの中は、ページ全体の向き（body の writing-mode）で並ぶ
    fn line(&self, node: NodeId, s: Style<'_>, [_, _, w, h]: [i32; 4]) -> i32 {
        let root = self.doc.parent(node) == Some(self.doc.root());
        if if root { self.layouter.sideways() } else { s.text.writing_mode.axes().vertical() } { h } else { w }
    }

    // 画面と、行の長さ
    fn screen(&self) -> ([i32; 4], i32) {
        let (w, h) = (self.css(self.viewport.width), self.css(self.viewport.height));
        ([0, 0, w, h], if self.layouter.sideways() { h } else { w })
    }

    /// 親の中身の箱と、行の長さ（余白の割合の基準）
    fn parent(&self, node: NodeId) -> ([i32; 4], i32) {
        let mut at = self.doc.flat_parent(node);
        while let Some(a) = at {
            if self.doc.kind(a) == NodeKind::Element
                && let Some(s) = self.styles.used(a)
                && let Some(r) = self.inner(a, s, true)
            {
                return (r, self.line(a, s, r));
            }
            at = self.doc.flat_parent(a);
        }
        self.screen()
    }

    /// 位置を決めた要素の包含ブロックと、行の長さ
    fn containing(&self, node: NodeId, fixed: bool) -> ([i32; 4], i32) {
        let mut at = self.doc.flat_parent(node);
        while let Some(a) = at {
            if let Some(s) = self.styles.used(a)
                && (s.border.transform != 0 || !fixed && s.boxs.position != Position::Static)
                && let Some(r) = self.inner(a, s, false)
            {
                return (r, self.line(a, s, r));
            }
            at = self.doc.flat_parent(a);
        }
        self.screen()
    }

    // grid の子か
    fn in_grid(&self, node: NodeId, st: Style) -> bool {
        let mut at = self.doc.flat_parent(node);
        while at.and_then(|a| self.styles.used(a)).is_some_and(|p| p.boxs.display == Display::Contents) {
            at = at.and_then(|a| self.doc.flat_parent(a));
        }
        matches!(st.boxs.position, Position::Static | Position::Relative | Position::Sticky)
            && !crate::Lay::independent(st)
            && at.and_then(|a| self.styles.used(a)).is_some_and(|p| p.boxs.display.is_grid())
    }

    /// 並べた格子のトラック。線の名前も付ける
    fn tracks(&self, id: u32, sizes: &[i32]) -> String {
        let list = self.styles.tracks(id);
        let sub = list.first() == Some(&Track::Subgrid);
        let mut names: Vec<Vec<&str>> = alloc::vec![Vec::new(); sizes.len() + 1];
        // 展開したあとの、トラックか（subgrid なら）線の数
        let count = |list: &[Track]| {
            let (mut sum, mut times, mut left) = (0, 1, 0);
            for t in list {
                match *t {
                    Track::Repeat(RepeatCount::Count(n), len) => (times, left) = (n as usize, len + 1),
                    Track::Size(_) if !sub => sum += if left > 0 { times } else { 1 },
                    Track::Line if sub => sum += if left > 0 { times } else { 1 },
                    _ => {}
                }
                left = left.saturating_sub(1);
            }
            sum
        };
        let mut line = 0;
        let mut i = 0;
        while i < list.len() {
            let (times, body) = match list[i] {
                Track::Repeat(n, len) => {
                    let body = &list[i + 1..(i + 1 + len as usize).min(list.len())];
                    let rest = count(&list[..i]) + count(&list[i + 1 + body.len()..]);
                    let times = match n {
                        RepeatCount::Count(n) => n as usize,
                        _ => (sizes.len() + usize::from(sub)).saturating_sub(rest) / count(body).max(1),
                    };
                    i += body.len();
                    (times, body)
                }
                _ => (1, &list[i..=i]),
            };
            i += 1;
            for _ in 0..times {
                for t in body {
                    match *t {
                        Track::LineName(n) => names.get_mut(line - usize::from(sub && line > 0)).map(|l| l.push(self.styles.string(n))).unwrap_or(()),
                        Track::Size(_) | Track::Line => line += 1,
                        _ => {}
                    }
                }
                if line > sizes.len() + 1 {
                    break;
                }
            }
        }
        let mut out = String::from(if sub { "subgrid" } else { "" });
        for (i, names) in names.iter().enumerate() {
            let size = sizes.get(i).filter(|_| !sub).map(|&v| serialize::px((v as i64 * 64 / self.viewport.scale.max(1) as i64) as i32));
            let names = (sub || !names.is_empty()).then(|| format!("[{}]", names.join(" ")));
            for part in [names, size].into_iter().flatten() {
                if !out.is_empty() {
                    out.push(' ');
                }
                out.push_str(&part);
            }
        }
        out
    }

    fn used(&self, node: NodeId, name: &str) -> Option<String> {
        let st = self.styles.used(node)?;
        // zoom で伸ばす前の長さで返す
        let zoom = self.styles.zoom(node);
        let plain = |v: i32| if zoom == engine::css::ONE { v } else { ((v as i64) * engine::css::ONE as i64 / zoom as i64) as i32 };
        let px = |v: i32| Some(serialize::px(plain(v)));
        let side = || ["top", "right", "bottom", "left"].iter().position(|s| name.ends_with(s));
        let rect = self.rect(node);
        match name {
            "width" | "height" => {
                let r = rect.filter(|_| !st.boxs.display.is_inline() || self.doc.first_child(node).is_none())?;
                let (i, specified) = if name == "width" { (2, st.size.width) } else { (3, st.size.height) };
                let border_box = st.boxs.box_sizing == engine::css::BoxSizing::BorderBox;
                let v = if border_box { r[i] } else { self.inner(node, st, true)?[i] };
                // 箱は画素にそろえてあるので、指定とほぼ同じなら指定のほうが正確
                match specified {
                    Len::Px(s) if (s - v).abs() < 64 => px(s),
                    _ => px(v),
                }
            }
            "grid-template-columns" | "grid-template-rows" if st.boxs.display.is_grid() => {
                let (axis, id) = if name.ends_with('s') && name.contains("col") { (0, st.grid.template_columns) } else { (1, st.grid.template_rows) };
                // 親が grid でなければ、subgrid は none になる（CSS Grid 2 §9）
                if self.styles.tracks(id).first() == Some(&Track::Subgrid) && !self.in_grid(node, st) {
                    return Some("none".into());
                }
                let sizes = &self.layouter.grids.get(&(node.index() as u32))?[axis];
                (!sizes.is_empty()).then(|| self.tracks(id, &sizes.iter().map(|&v| plain(v)).collect::<Vec<_>>()))
            }
            "margin-top" | "margin-right" | "margin-bottom" | "margin-left" => {
                let r = rect?;
                let (p, line) = self.parent(node);
                let i = side()?;
                match self.styles.resolve(st.size.margin[i], line) {
                    Some(v) => px(v),
                    None if st.boxs.position != Position::Static => px(0),
                    None if i == 3 => px((r[0] - p[0]).max(0)),
                    None if i == 1 => px((p[0] + p[2] - r[0] - r[2]).max(0)),
                    None => px(0),
                }
            }
            "padding-top" | "padding-right" | "padding-bottom" | "padding-left" => {
                rect?;
                px(self.styles.resolve(st.size.padding[side()?], self.parent(node).1)?)
            }
            "top" | "right" | "bottom" | "left" => {
                let r = rect?;
                let i = side()?;
                let across = i % 2 == 1;
                match st.boxs.position {
                    Position::Static => None,
                    p @ (Position::Absolute | Position::Fixed) => {
                        let (cb, line) = self.containing(node, p == Position::Fixed);
                        if let Some(v) = self.styles.resolve(st.size.inset[i], if across { cb[2] } else { cb[3] }) {
                            return px(v);
                        }
                        let m = self.styles.resolve(st.size.margin[i], line).unwrap_or(0);
                        px(match i {
                            0 => r[1] - cb[1],
                            1 => cb[0] + cb[2] - r[0] - r[2],
                            2 => cb[1] + cb[3] - r[1] - r[3],
                            _ => r[0] - cb[0],
                        } - m)
                    }
                    _ => {
                        let (p, _) = self.parent(node);
                        let at = |i: usize| self.styles.resolve(st.size.inset[i], if across { p[2] } else { p[3] });
                        px(at(i).or_else(|| at((i + 2) % 4).map(|v| -v)).unwrap_or(0))
                    }
                }
            }
            "transform-origin" | "perspective-origin" => {
                let r = rect?;
                let at = if name == "transform-origin" { st.border.transform_origin } else { st.border.perspective_origin };
                let [x, y] = [0, 1].map(|i| self.styles.resolve(at[i], r[2 + i]).unwrap_or(r[2 + i] / 2));
                let z = if name == "transform-origin" && st.border.origin_z != 0 { format!(" {}", serialize::px(plain(st.border.origin_z))) } else { String::new() };
                Some(format!("{} {}{z}", serialize::px(plain(x)), serialize::px(plain(y))))
            }
            _ => None,
        }
    }

    /// transform の値（matrix() か matrix3d()）
    fn transform(&self, node: NodeId, st: Style<'_>) -> String {
        use engine::css::TransformFn;
        let list = self.styles.transform_list(st.border.transform);
        if list.is_empty() {
            return "none".into();
        }
        let zoom = self.styles.zoom(node) as i64;
        let size = self.rect(node).unwrap_or_default().map(|v| (v as i64 * engine::css::ONE as i64 / zoom) as i32);
        let at = |l: Len, base: i32| self.styles.resolve(l, base).unwrap_or(0) as f32 / 64.0;
        let mut m = crate::xform::I4;
        for f in list {
            let (x, y, z) = match *f {
                TransformFn::Translate { x, y, z } => (at(x, size[2]), at(y, size[3]), z as f32 / 64.0),
                TransformFn::Perspective(d) => (0.0, 0.0, d as f32 / 64.0),
                _ => (0.0, 0.0, 0.0),
            };
            m = crate::xform::mul(&m, &crate::xform::of(f, x, y, z, 1.0));
        }
        let text = |i: &usize| number(m[*i] as f64);
        let flat = [2, 3, 6, 7, 8, 9, 11, 14].iter().all(|&i| m[i] == 0.0) && m[10] == 1.0 && m[15] == 1.0;
        let all: [usize; 16] = core::array::from_fn(|i| i);
        let (name, at): (&str, &[usize]) = if flat { ("matrix", &[0, 1, 4, 5, 12, 13]) } else { ("matrix3d", &all) };
        format!("{name}({})", at.iter().map(text).collect::<alloc::vec::Vec<_>>().join(", "))
    }
}

/// 要素（pseudo が空でなければその擬似要素）の、プロパティの値。分からないものは空
#[allow(clippy::too_many_arguments)]
pub fn computed_style(
    layouter: &Layouter,
    doc: &Document,
    styles: &Styles,
    sheets: &StyleSheets,
    viewport: Viewport,
    node: NodeId,
    pseudo: &str,
    name: &str,
) -> String {
    let which = pseudo_of(pseudo);
    if which.is_none() && pseudo.starts_with(':') {
        return String::new();
    }
    let style = match which {
        Some(p) => styles.pseudo(node, p),
        None => styles.get(node),
    }
    .or_else(|| styles.hidden(node, which));
    let Some(st) = style else {
        return match (name, which) {
            ("content", Some(Pseudo::Before | Pseudo::After)) => "none".into(),
            _ => String::new(),
        };
    };
    if name.starts_with("--") {
        return styles.custom_property(st.text, sheets, name);
    }
    let r = Resolver { layouter, doc, styles, viewport };
    if which.is_none()
        && let Some(v) = r.used(node, name)
    {
        return v;
    }
    match name {
        "transform" => r.transform(node, st),
        "border-spacing" => format!("{} {}", serialize::px(st.text.border_spacing[0]), serialize::px(st.text.border_spacing[1])),
        _ => styles.serialize(st, name).unwrap_or_else(|| serialize::initial_text(name).into()),
    }
}
