// 差分更新したスタイルが、全体を計算し直したものと同じになること（乱数で DOM を変更する）

use engine::css::*;
use engine::{Document, NodeId, NodeKind, Namespace, names};

struct Rng(u64);

impl Rng {
    fn next(&mut self) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0
    }
    fn below(&mut self, n: usize) -> usize {
        (self.next() % n as u64) as usize
    }
    fn chance(&mut self, pct: usize) -> bool {
        self.below(100) < pct
    }
    fn pick<'a, T>(&mut self, v: &'a [T]) -> &'a T {
        &v[self.below(v.len())]
    }
}

const TAGS: &[&str] = &["div", "p", "span", "ul", "li", "a", "section", "b"];

fn random_class(r: &mut Rng) -> String {
    let mut s = String::new();
    for c in ["c1", "c2", "c3", "c4", "zz"] {
        if r.chance(30) {
            if !s.is_empty() {
                s.push(' ');
            }
            s.push_str(c);
        }
    }
    s
}

fn random_node(r: &mut Rng, depth: usize, out: &mut String, budget: &mut i32) {
    *budget -= 1;
    let tag = *r.pick(TAGS);
    out.push_str(&format!("<{tag}"));
    let cls = random_class(r);
    if !cls.is_empty() {
        out.push_str(&format!(" class=\"{cls}\""));
    }
    if r.chance(15) {
        out.push_str(&format!(" id=i{}", r.below(6)));
    }
    if r.chance(20) {
        out.push_str(if r.chance(50) { " data-x" } else { " data-x=v" });
    }
    out.push('>');
    if depth < 4 {
        let n = r.below(4);
        for _ in 0..n {
            if *budget <= 0 {
                break;
            }
            if r.chance(25) {
                out.push_str("t");
            } else {
                random_node(r, depth + 1, out, budget);
            }
        }
    }
    out.push_str(&format!("</{tag}>"));
}

fn random_html(r: &mut Rng) -> String {
    let mut s = String::from("<!doctype html><html><head></head><body>");
    let mut budget = 10 + r.below(30) as i32;
    while budget > 0 {
        random_node(r, 0, &mut s, &mut budget);
    }
    s.push_str("</body></html>");
    s
}

const SELECTORS: &[&str] = &[
    "div", "p", "span", "li", "a", "b", ".c1", ".c2", ".c3", ".c4", "#i1", "#i2", "[data-x]", "[data-x=v]",
    "div p", "ul > li", "div > .c1", ".c1 .c2", ".c1 > .c2", ".c1 + .c2", ".c1 ~ .c2", "li + li", "p + p + p",
    ":first-child", ":last-child", ":only-child", ":nth-child(2n+1)", ":nth-child(2)", ":nth-last-child(2)",
    "li:first-child", "li:last-child", ".c1:first-child span", ".c1:nth-child(odd) .c2", "div:first-of-type",
    "p:last-of-type", ":not(.c1)", ".c2:not(.c3)", ":is(.c1, .c2) > .c3", ".c1 + .c2 .c3", ".c1 ~ .c2 span",
    ".c1:hover", ".c1:hover .c2", ":is(.c3:hover, b) .c1", ":not(.c2:focus) > .c4", "div#i1:focus-within a", ".c1:hover + .c2", ":focus-within", "a:hover span", ".c3:empty", "div:empty + p",
    "[data-x] .c1", "[data-x=v] + li", ".c2:nth-child(2 of .c1)", "ul li:nth-child(3n) a", "section > :first-child",
    "body > div", "#i3 span", "#i4 + *", ".c1 *", ".c3 > * + *", ".c4:nth-last-child(1) .c1",
    // :has()
    ".c1:has(.c2)", "div:has(> .c3)", "li:has(+ .c1)", "p:has(~ .c4)", "section:has([data-x=v])",
    ":has(> :first-child.c2)", ".c3:has(:empty)", "div:has(.c1:hover)", "span:not(:has(b))",
    "ul:has(#i2)", ":has(+ p .c2)", ".c4:has(span) > b",
    "body:has(.c2) p", ".c1:has(> .c3) ~ li", "div:has(+ .c4) + .c2 span", ":not(:has(.c1)) > .c2", ":is(ul, div):has([data-x]) b",
    "section:has(.c1:hover) .c3", ".c2:has(:empty) .c1", "p:has(> :last-child.c1) + div", "div:has(:is(.c1, .c2 > b)) .c4", "ul:not(:has(:is(.c1:not([data-x]) ~ *))) b", ".c1:has(:is(.c2 b)) + li",
];

const DECLS: &[&str] = &[
    "color: red", "color: blue", "color: #123456", "margin-left: 5px", "margin-left: 9px", "width: 10px",
    "width: 50%", "display: none", "display: block", "display: inline", "display: flex", "font-size: 20px",
    "font-size: 2em", "font-size: 120%", "background-color: #abcdef", "padding-top: 3px", "text-align: center",
    "color: green !important", "position: absolute", "float: left", "margin-top: 1em", "width: 3rem",
    "width: 2rlh", "height: 1lh", "line-height: 2", "line-height: 30px",
];

fn random_css(r: &mut Rng) -> String {
    let mut css = String::new();
    for _ in 0..4 + r.below(12) {
        let sel = *r.pick(SELECTORS);
        let mut body = String::new();
        for _ in 0..1 + r.below(2) {
            body.push_str(r.pick(DECLS));
            body.push(';');
        }
        if r.chance(12) {
            let to = if r.chance(50) { format!("to ({})", r.pick(SELECTORS)) } else { String::new() };
            let inner = *r.pick(&["*", ".c1", ":scope", ":scope > .c2", "& .c3", "span:first-child", ":scope li + li"]);
            css.push_str(&format!("@scope ({sel}) {to} {{ {inner} {{ {body} }} }}\n"));
        } else if r.chance(10) {
            css.push_str(&format!("{sel}::before {{ content: \"x\"; {body} }}\n"));
        } else {
            css.push_str(&format!("{sel} {{ {body} }}\n"));
        }
    }
    css
}

fn same_style(a: Option<Style>, b: Option<Style>) -> bool {
    match (a, b) {
        (None, None) => true,
        (Some(a), Some(b)) => {
            a.text == b.text
                && a.boxs == b.boxs
                && a.size == b.size
                && a.border == b.border
                && a.flex == b.flex
                && a.grid == b.grid
        }
        _ => false,
    }
}

// つながっている全ノード（<template> の中は除く）
fn connected(d: &Document) -> Vec<NodeId> {
    d.including_descendants(d.root()).into_iter().skip(1).collect()
}

fn elements(d: &Document) -> Vec<NodeId> {
    connected(d).into_iter().filter(|&n| d.kind(n) == NodeKind::Element).collect()
}

fn check(d: &Document, inc: &Styles, full: &Styles, ctx: &str) {
    for n in connected(d) {
        let ok = same_style(inc.get(n), full.get(n))
            && same_style(inc.pseudo(n, Pseudo::Before), full.pseudo(n, Pseudo::Before))
            && same_style(inc.pseudo(n, Pseudo::After), full.pseudo(n, Pseudo::After));
        if !ok {
            let (a, b) = (inc.get(n), full.get(n));
            let mut what = String::new();
            if let (Some(a), Some(b)) = (a, b) {
                if a.text != b.text {
                    what.push_str(&format!("text:\n{:?}\n{:?}\n", a.text, b.text));
                }
                if a.boxs != b.boxs {
                    what.push_str(&format!("box:\n{:?}\n{:?}\n", a.boxs, b.boxs));
                }
                if a.size != b.size {
                    what.push_str(&format!("size:\n{:?}\n{:?}\n", a.size, b.size));
                }
                if a.border != b.border {
                    what.push_str(&format!("border:\n{:?}\n{:?}\n", a.border, b.border));
                }
                if a.flex != b.flex {
                    what.push_str(&format!("flex:\n{:?}\n{:?}\n", a.flex, b.flex));
                }
            }
            if let (Some(a), Some(b)) = (inc.pseudo(n, Pseudo::Before), full.pseudo(n, Pseudo::Before)) {
                what.push_str(&format!("pseudo box:\n{:?}\n{:?}\n", a.boxs, b.boxs));
                what.push_str(&format!("pseudo size:\n{:?}\n{:?}\n", a.size, b.size));
                what.push_str(&format!("pseudo text:\n{:?}\n{:?}\n", a.text, b.text));
            }
            what.push_str(&format!(
                "pseudo {} / {} parent {:?}\n",
                inc.pseudo(n, Pseudo::Before).is_some(),
                full.pseudo(n, Pseudo::Before).is_some(),
                d.parent(n)
            ));
            let mut x = Some(n);
            while let Some(y) = x {
                what.push_str(&format!("{y:?} <{}> {} {} / ", if d.kind(y) == NodeKind::Element { d.atoms().name(d.tag(y)) } else { "" }, inc.get(y).is_some(), full.get(y).is_some()));
                x = d.flat_parent(y);
            }
            panic!(
                "{ctx}\nnode {n:?} <{}> {} / {} differs\n{what}\nhtml: {}",
                d.atoms().name(d.tag(n)),
                a.is_some(),
                b.is_some(),
                d.serialize(d.root(), false)
            );
        }
    }
}

// 寸法・配置に関わる違いか（色などだけの違いなら false）
fn layout_differs(a: Option<Style>, b: Option<Style>) -> bool {
    let (Some(a), Some(b)) = (a, b) else { return a.is_some() != b.is_some() };
    let mut t = a.text.clone();
    t.color = b.text.color;
    t.visibility = b.text.visibility;
    t.cursor = b.text.cursor;
    let mut x = a.boxs.clone();
    x.opacity = b.boxs.opacity;
    x.text_decoration_line = b.boxs.text_decoration_line;
    x.text_decoration_style = b.boxs.text_decoration_style;
    x.text_decoration_color = b.boxs.text_decoration_color;
    x.z_index = b.boxs.z_index;
    t != *b.text || x != *b.boxs || a.size != b.size || a.flex != b.flex || a.grid != b.grid || a.border.width != b.border.width
}

// 前後の全体計算で違う要素が、update の layout / paint に入っていること
fn check_damage(d: &Document, before: &Styles, after: &Styles, up: &Update, ctx: &str) {
    if up.damage_all {
        return;
    }
    let in_layout = |n: NodeId| {
        let mut x = Some(n);
        while let Some(y) = x {
            if up.layout.binary_search(&y).is_ok() {
                return true;
            }
            x = d.flat_parent(y).or(d.parent(y));
        }
        false
    };
    for n in elements(d) {
        let ps = [Pseudo::Before, Pseudo::After];
        let layout = layout_differs(before.get(n), after.get(n))
            || ps.iter().any(|&p| layout_differs(before.pseudo(n, p), after.pseudo(n, p)));
        let any = !same_style(before.get(n), after.get(n))
            || ps.iter().any(|&p| !same_style(before.pseudo(n, p), after.pseudo(n, p)));
        if layout && !in_layout(n) {
            panic!("{ctx}\nnode {n:?} needs layout\nupdate: {up:?}\nhtml: {}", d.serialize(d.root(), false));
        }
        if any && !in_layout(n) && up.paint.binary_search(&n).is_err() {
            panic!("{ctx}\nnode {n:?} needs paint\nupdate: {up:?}\nhtml: {}", d.serialize(d.root(), false));
        }
    }
}

// id の索引が、たどって探したものと同じ答えを返すこと
fn check_ids(d: &mut Document) {
    for i in 0..6 {
        let id = format!("i{i}");
        let want = d
            .descendants(d.root())
            .find(|&n| d.kind(n) == NodeKind::Element && d.attr(n, names::ID) == Some(id.as_str()));
        let root = d.root();
        assert_eq!(d.element_by_id(root, &id), want, "{id}");
    }
}

fn mutate(r: &mut Rng, d: &mut Document, log: &mut Vec<String>) {
    let els = elements(d);
    let html = els[0];
    let body = els.iter().copied().find(|&n| d.is_html(n, names::BODY)).unwrap_or(html);
    let pick_el = |r: &mut Rng| *r.pick(&els);
    let pick_non_root = |r: &mut Rng| {
        let v: Vec<NodeId> = els.iter().copied().filter(|&n| n != html && n != body && !d.is_html(n, names::HEAD)).collect();
        if v.is_empty() { None } else { Some(*r.pick(&v)) }
    };
    match r.below(17) {
        12 | 13 => {
            // 写して入れる
            let Some(n) = pick_non_root(r) else { return };
            let deep = r.chance(70);
            let c = d.clone_node(n, deep).unwrap();
            if r.chance(50) {
                let v = random_class(r);
                d.set_attr(c, names::CLASS, &v);
            }
            let p = pick_el(r);
            if d.is_html(p, names::HEAD) {
                return;
            }
            log.push(format!("clone {n:?} deep {deep} -> {c:?} into {p:?}"));
            d.append_child(p, c);
        }
        14 => {
            // 置き換える
            let Some(old) = pick_non_root(r) else { return };
            let Some(p) = d.parent(old) else { return };
            let tag = d.atom(r.pick(TAGS));
            let n = d.create_element(Namespace::Html, tag);
            let cls = random_class(r);
            d.set_attr(n, names::CLASS, &cls);
            log.push(format!("replace {old:?} in {p:?} with {n:?}"));
            d.replace_child(p, n, old).unwrap();
        }
        15 => {
            // テキストの書き換え・要素の前に HTML を入れる
            let texts: Vec<NodeId> = connected(d).into_iter().filter(|&n| d.kind(n) == NodeKind::Text).collect();
            if !texts.is_empty() && r.chance(50) {
                let t = *r.pick(&texts);
                let v = if r.chance(30) { "" } else { "xy" };
                log.push(format!("data {t:?} = {v:?}"));
                d.set_data(t, v);
            } else {
                let Some(e) = pick_non_root(r) else { return };
                let Some(p) = d.parent(e) else { return };
                log.push(format!("adjacent html before {e:?}"));
                let f = d.parse_fragment(p, "<span class=c2 id=i2>a</span><li class=c1></li>");
                d.insert_before(p, f, Some(e));
            }
        }
        16 => {
            let e = pick_el(r);
            let a = d.atom("data-x");
            log.push(format!("rm id {e:?}"));
            d.remove_attr(e, names::ID);
            d.remove_attr(e, a);
        }
        0 => {
            let e = pick_el(r);
            let v = random_class(r);
            log.push(format!("class {e:?} = {v:?}"));
            d.set_attr(e, names::CLASS, &v);
        }
        1 => {
            let e = pick_el(r);
            let a = d.atom("data-x");
            if r.chance(40) {
                log.push(format!("rm data-x {e:?}"));
                d.remove_attr(e, a);
            } else {
                let v = if r.chance(50) { "v" } else { "" };
                log.push(format!("data-x {e:?} = {v:?}"));
                d.set_attr(e, a, v);
            }
        }
        2 => {
            let e = pick_el(r);
            let v = *r.pick(DECLS);
            log.push(format!("style {e:?} = {v:?}"));
            d.set_attr(e, names::STYLE, v);
        }
        3 => {
            let e = pick_el(r);
            let v = format!("i{}", r.below(6));
            log.push(format!("id {e:?} = {v}"));
            d.set_attr(e, names::ID, &v);
        }
        4 | 5 => {
            let tag = d.atom(r.pick(TAGS));
            let n = d.create_element(Namespace::Html, tag);
            let cls = random_class(r);
            if !cls.is_empty() {
                d.set_attr(n, names::CLASS, &cls);
            }
            let p = pick_el(r);
            if d.is_html(p, names::HEAD) {
                return;
            }
            let kids: Vec<NodeId> = d.children(p).collect();
            let before = if kids.is_empty() || r.chance(40) { None } else { Some(*r.pick(&kids)) };
            log.push(format!("insert new <{}> {n:?} into {p:?} before {before:?}", d.atoms().name(tag)));
            d.insert_before(p, n, before);
        }
        6 => {
            let Some(n) = pick_non_root(r) else { return };
            let p = pick_el(r);
            if d.is_html(p, names::HEAD) {
                return;
            }
            let kids: Vec<NodeId> = d.children(p).collect();
            let before = if kids.is_empty() || r.chance(40) { None } else { Some(*r.pick(&kids)) };
            log.push(format!("move {n:?} into {p:?} before {before:?}"));
            d.insert_before(p, n, before);
        }
        7 => {
            let Some(n) = pick_non_root(r) else { return };
            log.push(format!("remove {n:?}"));
            d.remove(n);
            if r.chance(60) {
                log.push(format!("free {n:?}"));
                d.free(n);
            }
        }
        8 => {
            let e = pick_el(r);
            if d.is_html(e, names::HEAD) {
                return;
            }
            let t = if r.chance(50) { "" } else { "t" };
            log.push(format!("text_content {e:?} = {t:?}"));
            d.set_text_content(e, t);
        }
        9 => {
            let p = pick_el(r);
            if d.is_html(p, names::HEAD) || d.is_html(p, names::HTML) {
                return;
            }
            let html = "<div class=c1><span class=c2>x</span><b></b></div><p class=\"c3 c4\">t</p>";
            log.push(format!("parse_fragment into {p:?}"));
            let f = d.parse_fragment(p, html);
            d.append_child(p, f);
        }
        10 => {
            // 子の先頭に入れる（:first-child の変化）
            let p = pick_el(r);
            if d.is_html(p, names::HEAD) || d.is_html(p, names::HTML) {
                return;
            }
            let tag = d.atom(r.pick(TAGS));
            let n = d.create_element(Namespace::Html, tag);
            let first = d.first_child(p);
            log.push(format!("prepend {n:?} into {p:?}"));
            d.insert_before(p, n, first);
        }
        _ => {
            // 子をまとめて外す
            let e = pick_el(r);
            if d.is_html(e, names::HEAD) || e == html {
                return;
            }
            log.push(format!("clear children {e:?}"));
            d.set_text_content(e, "");
        }
    }
}

// shadow の中のスタイルシートのセレクタ
const SHADOW_SELECTORS: &[&str] = &[
    ":host", ":host(.c1)", ":host(:hover)", ":host(.c3:focus) .c2", ":host(.c2) .c1", ":host > div", ":host-context(.c3) span", ":host(:not(.c4)) b",
    "::slotted(*)", "::slotted(.c1)", ".c2 ::slotted(span)", "slot::slotted(.c3)", ".c1 + slot::slotted(div)", ":host(.c1) ::slotted(p)",
    ":not(:host)", "* > *", "slot", "div slot", ":host::part(a)", ":is(:host, .c1)", "::slotted(:first-child)",
    ":host:has(.c1)", ":host(.c2):has(> .c3)", ":host:has(.c1 + .c2)",
];
const PART_SELECTORS: &[&str] = &["div::part(a)", ".c1::part(a)", "::part(b)", ".c2 ::part(a b)", "p::part(x)", "::part(a):hover", "::part(b):first-child"];

// slot の割り当てを決め直す（名前のない slot に、名前のない子を入れる）
fn assign(d: &mut Document) {
    let els = elements(d);
    let detached: Vec<NodeId> = (0..d.len()).map(NodeId::from_index).filter(|&n| d.is_alive(n) && !d.is_connected(n)).collect();
    for h in els.into_iter().chain(detached) {
        if d.kind(h) != NodeKind::Element {
            continue;
        }
        let Some(r) = d.shadow_root(h) else { continue };
        let slot_attr = d.atom("slot");
        let slots: Vec<NodeId> = d.descendants(r).filter(|&n| d.is_html(n, names::SLOT)).collect();
        let mut seen: Vec<String> = Vec::new();
        for s in slots {
            let name = d.attr(s, names::NAME).unwrap_or("").to_string();
            let nodes: Vec<NodeId> = if seen.contains(&name) {
                Vec::new()
            } else {
                d.children(h).filter(|&c| matches!(d.kind(c), NodeKind::Element | NodeKind::Text) && d.attr(c, slot_attr).unwrap_or("") == name).collect()
            };
            seen.push(name);
            d.set_assigned(s, &nodes);
        }
    }
}

fn mutate_shadow(r: &mut Rng, d: &mut Document, log: &mut Vec<String>) {
    let els: Vec<NodeId> = elements(d).into_iter().filter(|&n| !d.is_html(n, names::HEAD) && !d.is_html(n, names::HTML)).collect();
    if els.is_empty() {
        return;
    }
    let e = *r.pick(&els);
    match r.below(4) {
        0 | 1 => {
            if !d.is_html(e, names::SLOT) && let Some(root) = d.attach_shadow(e) {
                let inner = [
                    "<div class=c1><slot></slot></div><span part='a b' class=c2>t</span>",
                    "<slot name=n><b part=a>x</b></slot><p class='c1 c2'></p><slot></slot>",
                    "<section part=a exportparts='a: x, b'><slot><i class=c3>f</i></slot></section>",
                    "<span class=c4></span>",
                ];
                let html = *r.pick(&inner);
                log.push(format!("attach_shadow {e:?} -> {root:?} {html}"));
                let f = d.parse_fragment(e, html);
                d.append_child(root, f);
            }
        }
        2 => {
            let a = d.atom("slot");
            log.push(format!("slot=n {e:?}"));
            d.set_attr(e, a, "n");
        }
        _ => {
            let (a, v) = (d.atom("part"), *r.pick(&["a", "b", "a x", ""]));
            log.push(format!("part={v} {e:?}"));
            d.set_attr(e, a, v);
        }
    }
}

fn run(seed0: u64, rounds: u64, steps: usize, shadow: bool) -> (usize, usize) {
    let (mut inc_count, mut full_count) = (0, 0);
    for round in 0..rounds {
        let seed = seed0 + round;
        let mut r = Rng(seed.wrapping_mul(0x9E37_79B9_7F4A_7C15) | 1);
        for _ in 0..4 {
            r.next();
        }
        let html = random_html(&mut r);
        let css = random_css(&mut r);
        let mut d = engine::parse(html.as_bytes());
        let mut sheets = StyleSheets::with_ua();
        sheets.add(&css, Origin::Author, None);
        let mut inner = String::new();
        if shadow {
            let outer: String = (0..3).map(|_| format!("{} {{ {} }}\n", r.pick(PART_SELECTORS), r.pick(DECLS))).collect();
            sheets.add(&outer, Origin::Author, None);
            inner = outer;
            // どの shadow root にも同じものを当てる（番号は、できる前に分からないのでまとめて決めておく）
            for _ in 0..8 {
                inner.push_str(&format!("{} {{ {} }}\n", r.pick(SHADOW_SELECTORS), r.pick(DECLS)));
            }
            inner.push_str(&random_css(&mut r));
            let id = sheets.add(&inner, Origin::Author, None);
            sheets.set_scope(id, 1);
            sheets.set_scopes((0..4000).filter(|n| n % 5 != 0).map(|n| (NodeId::from_index(n), 1)));
        }
        let mut cascade = sheets.cascade(&Env::default());
        let mut states = States::default();
        let mut styles = cascade.compute_live(&d, &states);
        let mut prev = cascade.compute(&d, &states);
        let mut extra: Vec<SheetId> = Vec::new();
        let mut log: Vec<String> = Vec::new();
        for step in 0..steps {
            let n = 1 + r.below(3);
            for _ in 0..n {
                mutate(&mut r, &mut d, &mut log);
                if shadow && r.chance(40) {
                    mutate_shadow(&mut r, &mut d, &mut log);
                }
            }
            if shadow {
                assign(&mut d);
            }
            if r.chance(25) {
                let els = elements(&d);
                states.hover = if r.chance(70) { Some(*r.pick(&els)) } else { None };
                states.focus = if r.chance(30) { Some(*r.pick(&els)) } else { None };
                log.push(format!("states {states:?}"));
            }
            let mut changes = d.take_changes();
            if shadow && r.chance(25) {
                // shadow の木に当てるスタイルシートと、その範囲を変える
                if r.chance(60) {
                    let mut css = random_css(&mut r);
                    for _ in 0..2 {
                        css.push_str(&format!("{} {{ {} }}\n", r.pick(SHADOW_SELECTORS), r.pick(DECLS)));
                    }
                    if r.chance(10) {
                        css.push_str("@layer x { * { color: red } }");
                    }
                    let id = sheets.add(&css, Origin::Author, None);
                    let scope = 1 + r.below(3) as u16;
                    sheets.set_scope(id, scope);
                    extra.push(id);
                    log.push(format!("sheet {scope} {css}"));
                } else if let Some(id) = extra.pop() {
                    sheets.remove(id);
                    log.push(format!("remove {id:?}"));
                }
                if r.chance(50) {
                    let k = 2 + r.below(5);
                    sheets.set_scopes((0..4000).filter(|n| n % k != 0).map(|n| (NodeId::from_index(n), 1 + (n / k % 3) as u16)));
                    log.push(format!("scopes {k}"));
                }
                cascade = sheets.cascade(&Env::default());
                changes.sheets = true;
            }
            let up = cascade.update(&mut styles, &d, &states, &changes);
            if up.full {
                full_count += 1;
            } else {
                inc_count += 1;
            }
            let fresh = cascade.compute(&d, &states);
            let ctx = format!("seed {seed} step {step}\ncss:\n{css}\nshadow css:\n{inner}\nlog: {log:#?}\nchanges: {changes:?}\nupdate: {up:?}");
            check(&d, &styles, &fresh, &ctx);
            if step == 0 {
                check(&d, &cascade.compute_plain(&d, &states), &fresh, &ctx);
            }
            check_damage(&d, &prev, &fresh, &up, &ctx);
            check_ids(&mut d);
            prev = fresh;
        }
    }
    (inc_count, full_count)
}

#[test]
fn incremental_matches_full_on_random_mutations() {
    let rounds = if cfg!(debug_assertions) { 300 } else { 3000 };
    let rounds = rounds * std::env::var("FUZZ").ok().and_then(|s| s.parse().ok()).unwrap_or(1);
    let seed: u64 = std::env::var("SEED").ok().and_then(|s| s.parse().ok()).unwrap_or(1);
    let (inc, full) = run(seed, rounds, 25, false);
    eprintln!("incremental {inc} full {full}");
    assert!(inc > full * 3, "incremental {inc} full {full}");
}

#[test]
fn incremental_matches_full_with_shadow_trees() {
    let rounds = if cfg!(debug_assertions) { 100 } else { 1500 };
    let rounds = rounds * std::env::var("FUZZ").ok().and_then(|s| s.parse().ok()).unwrap_or(1);
    let seed: u64 = std::env::var("SEED").ok().and_then(|s| s.parse().ok()).unwrap_or(1);
    let (inc, full) = run(seed, rounds, 20, true);
    eprintln!("shadow: incremental {inc} full {full}");
}

fn by_id(d: &Document, id: &str) -> NodeId {
    d.descendants(d.root()).find(|&n| d.kind(n) == NodeKind::Element && d.attr(n, names::ID) == Some(id)).unwrap()
}

fn list_page(n: usize) -> String {
    let mut s = String::from("<!doctype html><html><body><ul id=list>");
    for i in 0..n {
        s.push_str(&format!("<li id=l{i}><b class=t>x</b><span class=k>y</span></li>"));
    }
    s.push_str("</ul></body></html>");
    s
}

#[test]
fn damage_kinds_and_precision() {
    let mut d = engine::parse(list_page(300).as_bytes());
    let mut sheets = StyleSheets::with_ua();
    sheets.add(
        ".on { color: red } .wide { width: 10px } li:has(.mark) { background-color: blue } .k { display: block } body:has(.open) .t { color: red } ul:has(> .mark) b { color: red }",
        Origin::Author,
        None,
    );
    let cascade = sheets.cascade(&Env::default());
    let states = States::default();
    let mut styles = cascade.compute_live(&d, &states);
    let (b, k) = (d.first_child(by_id(&d, "l100")).unwrap(), d.last_child(by_id(&d, "l100")).unwrap());
    // 色だけ: 描き直しだけ
    d.set_attr(b, names::CLASS, "t on");
    let ch = d.take_changes();
    let up = cascade.update(&mut styles, &d, &states, &ch);
    assert!(!up.full && up.layout.is_empty(), "{up:?}");
    assert_eq!(up.paint, vec![b]);
    assert!(up.elements <= 2, "{up:?}");
    // 幅: レイアウト
    d.set_attr(k, names::CLASS, "k wide");
    let ch = d.take_changes();
    let up = cascade.update(&mut styles, &d, &states, &ch);
    assert_eq!(up.layout, vec![k]);
    // テキスト: 親のレイアウト
    let t = d.first_child(b).unwrap();
    d.set_data(t, "longer");
    let ch = d.take_changes();
    let up = cascade.update(&mut styles, &d, &states, &ch);
    assert_eq!((up.layout.clone(), up.elements), (vec![b], 0));
    // 右端の :has(): 祖先だけを計算し直す
    d.set_attr(k, names::CLASS, "k mark");
    let ch = d.take_changes();
    let up = cascade.update(&mut styles, &d, &states, &ch);
    assert!(!up.full && up.elements < 10, "{up:?}");
    let li = by_id(&d, "l100");
    assert_eq!(up.paint, vec![li]);
    assert_eq!(up.layout, vec![k]); // .wide が外れた
    let fresh = cascade.compute(&d, &states);
    check(&d, &styles, &fresh, "has");
    // 途中の :has(): 結果が変わったときだけ、頼っている要素を計算し直す
    let up = {
        d.set_attr(li, names::CLASS, "open");
        let ch = d.take_changes();
        cascade.update(&mut styles, &d, &states, &ch)
    };
    assert_eq!(up.paint.len(), 299); // l100 の .t はもう赤い
    d.set_attr(by_id(&d, "l7"), names::CLASS, "open");
    let ch = d.take_changes();
    let up = cascade.update(&mut styles, &d, &states, &ch);
    assert!(!up.full && up.elements < 10 && up.paint.is_empty(), "{up:?}");
    check(&d, &styles, &cascade.compute(&d, &states), "has in context");
}

#[test]
fn stylesheet_insert_and_remove() {
    let mut d = engine::parse(list_page(20).as_bytes());
    let mut sheets = StyleSheets::with_ua();
    let a = sheets.add(".t { color: red }", Origin::Author, None);
    let states = States::default();
    let mut styles = sheets.cascade(&Env::default()).compute_live(&d, &states);
    let b = d.first_child(by_id(&d, "l3")).unwrap();
    let red = styles.get(b).unwrap().text.color;
    // 前に入れたシートは負ける。後ろに入れたシートは勝つ
    sheets.insert(Some(a), ".t { color: blue }", Origin::Author, None);
    let c = sheets.cascade(&Env::default());
    let mut ch = d.take_changes();
    ch.sheets = true;
    let up = c.update(&mut styles, &d, &states, &ch);
    assert!(up.full && !up.damage_all && up.layout.is_empty() && up.paint.is_empty(), "{up:?}");
    assert_eq!(styles.get(b).unwrap().text.color, red);
    let late = sheets.insert(None, ".t { color: blue }", Origin::Author, None);
    let c = sheets.cascade(&Env::default());
    let up = c.update(&mut styles, &d, &states, &ch);
    assert_ne!(styles.get(b).unwrap().text.color, red);
    assert_eq!(up.paint.len(), 20, "{up:?}");
    assert!(sheets.remove(late));
    assert!(!sheets.remove(late));
    let c = sheets.cascade(&Env::default());
    c.update(&mut styles, &d, &states, &ch);
    assert_eq!(styles.get(b).unwrap().text.color, red);
    assert!(sheets.removed_rules() > 0);
    let fresh = c.compute(&d, &states);
    check(&d, &styles, &fresh, "sheets");
}

#[test]
fn root_units_survive_partial_updates() {
    let mut d = engine::parse(b"<!doctype html><html><body><input id=a><input id=b></body></html>");
    let mut sheets = StyleSheets::with_ua();
    sheets.add("html { font-size: 20px; line-height: 2 } input:focus { padding-top: 1rlh; margin-top: 1rem }", Origin::Author, None);
    let cascade = sheets.cascade(&Env::default());
    let mut states = States::default();
    let mut styles = cascade.compute_live(&d, &states);
    for id in ["a", "b", "a"] {
        states.focus = Some(by_id(&d, id));
        let ch = d.take_changes();
        let up = cascade.update(&mut styles, &d, &states, &ch);
        assert!(!up.full, "{up:?}");
        check(&d, &styles, &cascade.compute(&d, &states), id);
    }
}

#[test]
fn many_state_selectors() {
    // 覚えておく数の上限を超えても、当てはまり方の変化を見落とさない
    let mut css: String = (0..3000).map(|i| format!(".k{i}:hover:focus b {{ color: red }}\n")).collect();
    css.push_str("#l2:hover b { color: blue } #l3:focus + li { color: green }");
    let mut d = engine::parse(list_page(6).as_bytes());
    let mut sheets = StyleSheets::with_ua();
    sheets.add(&css, Origin::Author, None);
    let cascade = sheets.cascade(&Env::default());
    let mut states = States::default();
    let mut styles = cascade.compute_live(&d, &states);
    for id in ["l2", "l3", "l1", "l3"] {
        (states.hover, states.focus) = (Some(by_id(&d, id)), Some(by_id(&d, id)));
        let ch = d.take_changes();
        cascade.update(&mut styles, &d, &states, &ch);
        check(&d, &styles, &cascade.compute(&d, &states), id);
    }
}

#[test]
fn shadow_sheets_update_only_their_trees() {
    let mut d = engine::parse(list_page(200).as_bytes());
    let mut sheets = StyleSheets::with_ua();
    sheets.add(".t { color: red }", Origin::Author, None);
    let states = States::default();
    let mut styles = sheets.cascade(&Env::default()).compute_live(&d, &states);
    let li = by_id(&d, "l7");
    let root = d.attach_shadow(li).unwrap();
    let inner = d.parse_fragment(li, "<p class=fresh>x</p>");
    d.append_child(root, inner);
    let p = d.first_child(root).unwrap();
    let add = |sheets: &mut StyleSheets, css: &str| {
        let id = sheets.add(css, Origin::Author, None);
        sheets.set_scope(id, 1);
        id
    };
    let mut update = |sheets: &StyleSheets, d: &mut Document| {
        let mut ch = d.take_changes();
        ch.sheets = true;
        let c = sheets.cascade(&Env::default());
        let up = c.update(&mut styles, d, &states, &ch);
        check(d, &styles, &c.compute(d, &states), "shadow sheets");
        (up.full, up.elements, styles.get(p).unwrap().size.width)
    };
    update(&sheets, &mut d);
    // 足す。前のスタイルシートになかったクラスにも当てはまる
    let id = add(&mut sheets, ".fresh { width: 7px }");
    sheets.set_scopes([(root, 1)]);
    let (full, elements, width) = update(&sheets, &mut d);
    assert!(!full && elements < 10, "{elements}");
    // 外す
    sheets.remove(id);
    let (full, elements, without) = update(&sheets, &mut d);
    assert!(!full && elements < 10 && without != width, "{elements}");
    // レイヤーの順は全体で決まる
    add(&mut sheets, "@layer a { .fresh { width: 8px } }");
    assert!(update(&sheets, &mut d).0);
}

// 文書と、c1 の中の shadow root。スタイルシートを変えて update した結果を、全体の計算と比べ、全体を計算し直したかを返す
struct ShadowPage {
    doc: Document,
    sheets: StyleSheets,
    styles: Styles,
    root: NodeId,
}

impl ShadowPage {
    fn new(html: &str, outer: &str, inner: &str) -> ShadowPage {
        let mut doc = engine::parse(html.as_bytes());
        let host = by_id(&doc, "host");
        let root = doc.attach_shadow(host).unwrap();
        let f = doc.parse_fragment(host, inner);
        doc.append_child(root, f);
        let mut sheets = StyleSheets::with_ua();
        sheets.add(outer, Origin::Author, None);
        doc.take_changes();
        let styles = sheets.cascade(&Env::default()).compute_live(&doc, &States::default());
        ShadowPage { doc, sheets, styles, root }
    }

    fn add(&mut self, scope: u16, css: &str) -> SheetId {
        let id = self.sheets.add(css, Origin::Author, None);
        self.sheets.set_scope(id, scope);
        id
    }

    fn update(&mut self, ctx: &str) -> bool {
        let mut ch = self.doc.take_changes();
        ch.sheets = true;
        let c = self.sheets.cascade(&Env::default());
        let up = c.update(&mut self.styles, &self.doc, &States::default(), &ch);
        check(&self.doc, &self.styles, &c.compute(&self.doc, &States::default()), ctx);
        up.full
    }
}

#[test]
fn shadow_sheets_declaring_inline_custom_properties() {
    let mut p = ShadowPage::new("<!doctype html><div style='--w: 40px'><div id=host></div></div>", "", "<p>x</p>");
    let x = p.doc.first_child(p.root).unwrap();
    p.add(1, "p { width: var(--w) } .none { --w: 3px }");
    p.sheets.set_scopes([(p.root, 1)]);
    let mut ch = p.doc.take_changes();
    ch.sheets = true;
    let c = p.sheets.cascade(&Env::default());
    c.update(&mut p.styles, &p.doc, &States::default(), &ch);
    // カスタムプロパティの並びの番号は計算ごとに違うので、使った値だけを比べる
    let width = |s: &Styles| s.get(x).unwrap().size.width;
    assert_eq!(width(&p.styles), width(&c.compute(&p.doc, &States::default())));
}

#[test]
fn moving_an_implicit_scope() {
    let html = "<!doctype html><div id=a><style id=s></style><b>x</b></div><div id=b><b>y</b></div><div id=host></div>";
    let mut p = ShadowPage::new(html, "", "<p>x</p>");
    let (style, to) = (by_id(&p.doc, "s"), by_id(&p.doc, "b"));
    let id = p.add(0, "@scope { b { width: 5px } }");
    p.sheets.set_owner(id, style);
    p.update("scope");
    p.doc.append_child(to, style);
    p.update("moved scope");
}

#[test]
fn swapping_shadow_sheets_with_keyframes() {
    let mut p = ShadowPage::new("<!doctype html><div id=host></div>", "", "<p>x</p>");
    p.add(1, "@keyframes k { to { top: 1px } }");
    p.add(2, "@keyframes k { to { top: 2px } }");
    p.add(3, "p { top: 3px }");
    p.add(4, "p { top: 4px }");
    for (scope, full) in [(1, true), (2, true), (3, true), (4, false)] {
        p.sheets.set_scopes([(p.root, scope)]);
        assert_eq!(p.update("swap"), full, "{scope}");
    }
}

#[test]
fn nested_hosts_sharing_a_sheet() {
    // host の子に host を重ねる。slot のあるものと、表示されないもの
    for slot in ["<slot></slot><p>x</p>", "<p>x</p>"] {
        let mut p = ShadowPage::new("<!doctype html><div id=host></div>", "", slot);
        let mut roots = vec![p.root];
        let mut host = by_id(&p.doc, "host");
        for _ in 0..200 {
            let f = p.doc.parse_fragment(host, "<div></div>");
            p.doc.append_child(host, f);
            host = p.doc.first_child(host).unwrap();
            let root = p.doc.attach_shadow(host).unwrap();
            let f = p.doc.parse_fragment(host, slot);
            p.doc.append_child(root, f);
            roots.push(root);
        }
        assign(&mut p.doc);
        p.update("nest");
        for width in [1, 2] {
            p.add(1, &format!("p {{ width: {width}px }} ::slotted(div) {{ height: {width}px }}"));
            p.sheets.set_scopes(roots.iter().map(|&r| (r, 1)));
            assert!(!p.update("nested hosts"));
        }
    }
}
