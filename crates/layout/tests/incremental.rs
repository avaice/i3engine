// 差分レイアウト（Layouter）の結果が、同じ文書を最初から並べた結果と同じになること（乱数で DOM を変更する）
use engine::css::{Env, Origin, States, StyleSheets};
use engine::{Document, Namespace, NodeId, NodeKind, names};
use layout::{DisplayList, Entry, FontMetrics, FontSpec, Item, Layouter, Measure, Viewport};

struct Fixed;

impl Measure for Fixed {
    fn metrics(&mut self, f: FontSpec) -> FontMetrics {
        let px = f.px as i32;
        FontMetrics { ascent: px * 48, descent: px * 16, line_gap: 0 }
    }

    fn advance(&mut self, f: FontSpec, c: char) -> i32 {
        f.px as i32 * if (c as u32) < 0x2E80 { 32 + (c as i32 % 7) } else { 64 }
    }

    fn image_size(&mut self, src: &str) -> Option<(u32, u32)> {
        match src {
            "a.png" => Some((40, 30)),
            "c.png" => Some((7, 90)),
            _ => None,
        }
    }
}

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

const TAGS: &[&str] = &[
    "div", "div", "p", "span", "span", "a", "b", "ul", "ol", "li", "li", "table", "tr", "td", "img", "button", "fieldset", "legend", "section", "center",
    "input", "em",
];

const DECLS: &[&str] = &[
    "float: left; width: 40px",
    "float: right",
    "clear: both",
    "position: absolute; top: 3px; left: 5px",
    "position: absolute; right: 4px; bottom: 2px",
    "position: absolute",
    "position: relative; top: 2px; left: 1px",
    "position: fixed; bottom: 0; right: 0; width: 30px",
    "position: relative; z-index: 2",
    "position: absolute; z-index: -1",
    "display: flex",
    "display: flex; align-items: center",
    "display: flex; flex-direction: column; height: 120px; justify-content: space-between",
    "display: flex; flex-wrap: wrap",
    "display: inline-block",
    "display: inline-flex",
    "display: grid; grid-template-columns: 1fr 2fr",
    "display: table",
    "display: table-cell",
    "display: none",
    "display: list-item",
    "display: flow-root",
    "columns: 3; column-gap: 7px; column-rule: 2px solid red",
    "column-count: 2; column-fill: auto; height: 60px",
    "column-width: 40px",
    "column-span: all",
    "break-inside: avoid",
    "display: block",
    "display: inline",
    "overflow: hidden; height: 20px",
    "overflow: auto",
    "margin: 10px 0",
    "margin-top: -5px",
    "margin-bottom: 7px",
    "margin: auto; width: 100px",
    "padding: 3px",
    "padding-top: 0; padding-bottom: 0",
    "border: 1px solid red",
    "border-bottom: 2px solid blue",
    "background-color: #abc",
    "background-color: rgba(0, 0, 0, 0.5)",
    "background-image: url(a.png)",
    "color: green",
    "color: #123456",
    "width: 50%",
    "width: 120px",
    "height: 30px",
    "height: 50%",
    "min-height: 10px",
    "max-width: 200px",
    "opacity: 0",
    "opacity: 0.5",
    "clip-path: inset(5px 10% round 4px)",
    "clip-path: circle(30%)",
    "position: absolute; clip: rect(0, 20px, auto, auto)",
    "mask-image: linear-gradient(red, transparent), url(a.png); mask-size: 20px 10px",
    "text-decoration: underline",
    "white-space: pre",
    "white-space: nowrap",
    "text-align: center",
    "text-align: right",
    "font-size: 20px",
    "line-height: 2",
    "flex: 1",
    "flex-grow: 2",
    "visibility: hidden",
    "list-style-type: decimal",
    "list-style-type: square",
    "list-style-position: inside",
    "list-style: decimal inside",
    "counter-reset: n",
    "counter-increment: n",
    "counter-increment: n 9",
    "counter-set: n 3",
    "background-image: linear-gradient(red, blue)",
    "vertical-align: middle",
    "text-indent: 10px",
    "box-sizing: border-box; padding: 5px; width: 60px",
    "font-weight: bold",
    "word-break: break-all",
    "border-collapse: collapse",
    "writing-mode: vertical-rl",
    "justify-self: center",
    "justify-items: self-end",
    "writing-mode: vertical-lr; height: 90px",
    "writing-mode: horizontal-tb",
    "writing-mode: vertical-rl; text-orientation: upright",
    "writing-mode: vertical-rl; text-combine-upright: all",
    "text-combine-upright: all",
    "writing-mode: sideways-lr",
    "direction: rtl",
    "position: absolute; align-self: center",
    "display: grid; grid-template-rows: 20px auto",
    "grid-column: span 2; display: grid; grid-template: subgrid / subgrid",
];

const CLASSES: &[&str] = &["c1", "c2", "c3", "c4", "c5", "c6", "c7", "c8"];

fn random_class(r: &mut Rng) -> String {
    let mut s = String::new();
    for c in CLASSES {
        if r.chance(18) {
            if !s.is_empty() {
                s.push(' ');
            }
            s.push_str(c);
        }
    }
    s
}

const WORDS: &[&str] = &["hello", "world", "a", "漢字かな", "x y z", "long-word-here", "  ", "1.", "text text text text", "日本語の文"];

fn random_text(r: &mut Rng) -> String {
    let mut s = String::new();
    for _ in 0..1 + r.below(4) {
        s.push_str(r.pick(WORDS));
        s.push(' ');
    }
    s
}

fn open_tag(r: &mut Rng, tag: &str, out: &mut String) {
    out.push_str(&format!("<{tag}"));
    let cls = random_class(r);
    if !cls.is_empty() {
        out.push_str(&format!(" class=\"{cls}\""));
    }
    if r.chance(8) {
        out.push_str(&format!(" style=\"{}\"", r.pick(DECLS)));
    }
    match tag {
        "a" if r.chance(80) => out.push_str(" href=/x"),
        "img" => {
            out.push_str(&format!(" src={}", r.pick(&["a.png", "b.png", "c.png"])));
            if r.chance(50) {
                out.push_str(" width=30 height=20");
            }
            if r.chance(30) {
                out.push_str(" alt=\"alt text\"");
            }
        }
        "td" if r.chance(20) => out.push_str(" colspan=2"),
        "ol" if r.chance(30) => out.push_str(" start=5"),
        "li" if r.chance(20) => out.push_str(" value=9"),
        "div" if r.chance(5) => out.push_str(" align=center"),
        "input" if r.chance(50) => out.push_str(" value=abc"),
        _ => {}
    }
    out.push('>');
}

fn random_node(r: &mut Rng, depth: usize, out: &mut String, budget: &mut i32) {
    *budget -= 1;
    let tag = *r.pick(TAGS);
    open_tag(r, tag, out);
    if tag == "img" || tag == "input" {
        return;
    }
    if depth < 5 {
        for _ in 0..r.below(5) {
            if *budget <= 0 {
                break;
            }
            if r.chance(35) {
                out.push_str(&random_text(r));
            } else {
                random_node(r, depth + 1, out, budget);
            }
        }
    }
    out.push_str(&format!("</{tag}>"));
}

fn random_html(r: &mut Rng) -> String {
    let mut s = String::from("<!doctype html><html><head></head><body>");
    let mut budget = 20 + r.below(80) as i32;
    while budget > 0 {
        random_node(r, 0, &mut s, &mut budget);
    }
    s.push_str("</body></html>");
    s
}

fn random_css(r: &mut Rng) -> String {
    let sels = [".c1", ".c2", ".c3", ".c4", ".c5", ".c6", ".c7", ".c8", "div.c1", "span.c2", "li", "td", "p", ".c3 > *", ".c4 span"];
    let mut css = String::from("body { margin: 4px; font-size: 16px } ");
    for _ in 0..6 + r.below(14) {
        let sel = *r.pick(&sels);
        let mut body = String::new();
        for _ in 0..1 + r.below(3) {
            body.push_str(r.pick(DECLS));
            body.push(';');
        }
        if r.chance(8) {
            css.push_str(&format!("{sel}::before {{ content: \"b\"; {body} }}\n"));
        } else if r.chance(5) {
            css.push_str(&format!("{sel}::after {{ content: \"aft\"; display: block; {body} }}\n"));
        } else if r.chance(12) {
            let v = *r.pick(&["counter(n)", "counters(n, \".\") \" \"", "counter(list-item, lower-roman)"]);
            css.push_str(&format!("{sel}::before {{ content: {v}; {body} }}\n"));
        } else {
            css.push_str(&format!("{sel} {{ {body} }}\n"));
        }
    }
    css
}

fn elements(d: &Document) -> Vec<NodeId> {
    d.descendants(d.root()).filter(|&n| d.kind(n) == NodeKind::Element).collect()
}

fn mutate(r: &mut Rng, d: &mut Document, log: &mut Vec<String>) {
    let els = elements(d);
    let html = els[0];
    let body = els.iter().copied().find(|&n| d.is_html(n, names::BODY)).unwrap_or(html);
    let head: Vec<NodeId> = els.iter().copied().filter(|&n| d.is_html(n, names::HEAD) || d.parent(n).is_some_and(|p| d.is_html(p, names::HEAD))).collect();
    let inner: Vec<NodeId> = els.iter().copied().filter(|&n| n != html && n != body && !head.contains(&n)).collect();
    let parents: Vec<NodeId> = els.iter().copied().filter(|&n| n != html && !head.contains(&n)).collect();
    let pick_el = |r: &mut Rng| *r.pick(&els);
    let pick_non_root = |r: &mut Rng| if inner.is_empty() { None } else { Some(*r.pick(&inner)) };
    let pick_parent = |r: &mut Rng| *r.pick(&parents);
    match r.below(18) {
        0 | 1 => {
            let e = pick_el(r);
            let v = random_class(r);
            log.push(format!("class {e:?} = {v:?}"));
            d.set_attr(e, names::CLASS, &v);
        }
        2 | 3 => {
            let e = pick_el(r);
            let v = *r.pick(DECLS);
            log.push(format!("style {e:?} = {v:?}"));
            d.set_attr(e, names::STYLE, v);
        }
        4 => {
            let e = pick_el(r);
            log.push(format!("rm style {e:?}"));
            d.remove_attr(e, names::STYLE);
        }
        5 | 6 => {
            let tag = d.atom(r.pick(TAGS));
            let n = d.create_element(Namespace::Html, tag);
            let cls = random_class(r);
            if !cls.is_empty() {
                d.set_attr(n, names::CLASS, &cls);
            }
            if r.chance(60) {
                let t = d.create_text(&random_text(r));
                d.append_child(n, t);
            }
            let p = pick_parent(r);
            let kids: Vec<NodeId> = d.children(p).collect();
            let before = if kids.is_empty() || r.chance(40) { None } else { Some(*r.pick(&kids)) };
            log.push(format!("insert {n:?} into {p:?} before {before:?}"));
            d.insert_before(p, n, before);
        }
        7 => {
            let Some(n) = pick_non_root(r) else { return };
            let p = pick_parent(r);
            let kids: Vec<NodeId> = d.children(p).collect();
            let before = if kids.is_empty() || r.chance(40) { None } else { Some(*r.pick(&kids)) };
            if d.can_insert(p, n, before).is_err() {
                return;
            }
            log.push(format!("move {n:?} into {p:?} before {before:?}"));
            d.insert_before(p, n, before);
        }
        8 => {
            let Some(n) = pick_non_root(r) else { return };
            log.push(format!("remove {n:?}"));
            d.remove(n);
            if r.chance(60) {
                d.free(n);
            }
        }
        9 | 10 => {
            let texts: Vec<NodeId> = d.descendants(d.root()).filter(|&n| d.kind(n) == NodeKind::Text).collect();
            if texts.is_empty() {
                return;
            }
            let t = *r.pick(&texts);
            let v = if r.chance(20) { String::new() } else { random_text(r) };
            log.push(format!("data {t:?} = {v:?}"));
            d.set_data(t, &v);
        }
        11 => {
            let e = pick_parent(r);
            let t = random_text(r);
            log.push(format!("text_content {e:?} = {t:?}"));
            d.set_text_content(e, &t);
        }
        12 | 13 => {
            let p = pick_parent(r);
            let mut s = String::new();
            let mut budget = 1 + r.below(6) as i32;
            while budget > 0 {
                random_node(r, 3, &mut s, &mut budget);
            }
            log.push(format!("fragment into {p:?}: {s}"));
            let f = d.parse_fragment(p, &s);
            let kids: Vec<NodeId> = d.children(p).collect();
            let before = if kids.is_empty() || r.chance(50) { None } else { Some(*r.pick(&kids)) };
            d.insert_before(p, f, before);
        }
        14 => {
            // レイアウトだけに効く属性
            let e = pick_el(r);
            let (name, v) = *r.pick(&[
                (names::HREF, "/y"),
                (names::SRC, "a.png"),
                (names::SRC, "c.png"),
                (names::WIDTH, "50"),
                (names::COLSPAN, "3"),
                (names::START, "7"),
                (names::VALUE, "3"),
                (names::ALIGN, "center"),
                (names::ALT, "words here"),
            ]);
            log.push(format!("attr {e:?} {name:?} = {v}"));
            if r.chance(25) {
                d.remove_attr(e, name);
            } else {
                d.set_attr(e, name, v);
            }
        }
        15 => {
            let Some(n) = pick_non_root(r) else { return };
            let Some(c) = d.clone_node(n, true) else { return };
            let p = pick_parent(r);
            log.push(format!("clone {n:?} -> {c:?} into {p:?}"));
            d.append_child(p, c);
        }
        _ => {
            // 同じ親の中で、兄弟の順番を入れかえる
            let p = pick_parent(r);
            let kids: Vec<NodeId> = d.children(p).collect();
            if kids.len() < 2 {
                return;
            }
            let a = *r.pick(&kids);
            log.push(format!("to front {a:?} in {p:?}"));
            d.insert_before(p, a, Some(kids[0]));
        }
    }
}

fn same(a: &DisplayList, b: &DisplayList) -> Result<(), String> {
    if a.width != b.width || a.height != b.height || a.background != b.background {
        return Err(format!("size {}x{} bg {:x} vs {}x{} bg {:x}", a.width, a.height, a.background, b.width, b.height, b.background));
    }
    if a.text != b.text {
        return Err(format!("text\n{:?}\n{:?}", a.text, b.text));
    }
    if a.sources != b.sources {
        return Err(format!("sources\n{:?}\n{:?}", a.sources, b.sources));
    }
    if a.images != b.images {
        return Err(format!("images {:?} vs {:?}", a.images, b.images));
    }
    if a.entries.len() != b.entries.len() {
        return Err(format!("entries {} vs {}", a.entries.len(), b.entries.len()));
    }
    // グラデーションは、表の番号ではなく中身で比べる
    let show = |l: &DisplayList, e: &Entry| match e.item {
        Item::Gradient { rect, gradient } => format!("{} {} {rect:?} {:?}", e.top, e.bottom, l.gradients[gradient as usize]),
        Item::RRect { rect, color, shape, .. } => format!("{} {} RRect {rect:?} {color:x} {:?}", e.top, e.bottom, l.shapes[shape as usize]),
        Item::RBorder { rect, shape, .. } => format!("{} {} RBorder {rect:?} {:?}", e.top, e.bottom, l.shapes[shape as usize]),
        Item::PushRound { rect, shape } => format!("{} {} PushRound {rect:?} {:?}", e.top, e.bottom, l.shapes[shape as usize]),
        Item::PushOpacity { rect, alpha, transform } => format!("{} {} PushOpacity {rect:?} {alpha} {:?}", e.top, e.bottom, l.transforms.get(transform as usize)),
        _ => format!("{e:?}"),
    };
    for (i, (x, y)) in a.entries.iter().zip(&b.entries).enumerate() {
        let (x, y) = (show(a, x), show(b, y));
        if x != y {
            return Err(format!("entry {i}\n{x}\n{y}"));
        }
    }
    if format!("{:?}", a.links) != format!("{:?}", b.links) {
        return Err(format!("links\n{:?}\n{:?}", a.links, b.links));
    }
    Ok(())
}

const VP: Viewport = Viewport { width: 400, height: 300, scale: 64 };

// 1 つの文書を steps 回書き換えて比べる。(差分で並べた回, 全体に切り替えた回, 写した箱, 並べた箱)
fn run(seed: u64, steps: usize) -> (u32, u32, u64, u64) {
    run_with(seed, steps, "")
}

// extra は、乱数で作った指定に足す CSS
fn run_with(seed: u64, steps: usize, extra: &str) -> (u32, u32, u64, u64) {
    let mut r = Rng(seed.wrapping_mul(0x9E37_79B9_7F4A_7C15) | 1);
    let mut points = Rng(r.0);
    for _ in 0..4 {
        r.next();
    }
    let html = random_html(&mut r);
    let css = random_css(&mut r) + extra;
    let mut d = engine::parse(html.as_bytes());
    let mut sheets = StyleSheets::with_ua();
    sheets.add(&css, Origin::Author, None);
    let cascade = sheets.cascade(&Env { width: VP.width as u32, height: VP.height as u32, scale: VP.scale as u32, ..Env::default() });
    let states = States::default();
    let mut styles = cascade.compute_live(&d, &states);
    let mut lay = Layouter::new();
    lay.layout(&d, &styles, VP, &mut Fixed);
    let mut log: Vec<String> = Vec::new();
    let (mut inc, mut full, mut reused, mut laid) = (0, 0, 0, 0);
    for step in 0..steps {
        for _ in 0..1 + r.below(3) {
            mutate(&mut r, &mut d, &mut log);
        }
        let ch = d.take_changes();
        let up = cascade.update(&mut styles, &d, &states, &ch);
        let got = lay.update(&d, &styles, VP, &mut Fixed, &ch, &up).clone();
        let st = lay.stats();
        if st.full {
            full += 1;
        } else {
            inc += 1;
        }
        reused += st.reused as u64;
        laid += st.laid as u64;
        let want = layout::layout(&d, &styles, VP, &mut Fixed);
        if let Err(e) = same(&got, &want) {
            panic!("seed {seed} step {step}: {e}\nhtml: {html}\ncss: {css}\nlog: {log:#?}\nupdate: {up:?}");
        }
        // 位置の問い合わせも、最初から並べたものと同じ
        let mut fresh = Layouter::new();
        fresh.layout(&d, &styles, VP, &mut Fixed);
        for n in elements(&d) {
            assert_eq!(lay.rect(n), fresh.rect(n), "seed {seed} step {step} rect {n:?}\nlog: {log:#?}");
            if fresh.rect(n).is_some() {
                assert_eq!(lay.scroller(n), fresh.scroller(n), "seed {seed} step {step} scroller {n:?}\nlog: {log:#?}");
            }
        }
        for _ in 0..8 {
            let (x, y) = (points.below(420) as i32 - 10, points.below(got.height.max(300) as usize + 20) as i32 - 10);
            assert_eq!(lay.elements_at(&d, &styles, x, y), fresh.elements_at(&d, &styles, x, y), "seed {seed} step {step} at {x}, {y}\nhtml: {html}\ncss: {css}\nlog: {log:#?}");
        }
    }
    (inc, full, reused, laid)
}

#[test]
fn incremental_matches_full_on_random_mutations() {
    let rounds = if cfg!(debug_assertions) { 100 } else { 1500 };
    let rounds = rounds * std::env::var("FUZZ").ok().and_then(|s| s.parse().ok()).unwrap_or(1);
    let (mut inc, mut full, mut reused, mut laid) = (0, 0, 0, 0);
    for seed in 0..rounds {
        let (a, b, c, d) = run(seed, 20);
        inc += a;
        full += b;
        reused += c;
        laid += d;
    }
    eprintln!("差分 {inc} 回、全体 {full} 回。写した箱 {reused}、並べた箱 {laid}");
}

// 変換した箱と追従する箱があっても、位置の問い合わせが変わらない
#[test]
fn moved_boxes_match_full_layout() {
    let extra = ".c1 { transform: translate(30px, 20px) scale(2) } .c2 { position: sticky; top: 5px } .c3 { translate: -20px 40px } .c4 { position: fixed; top: 9px }";
    for seed in 0..if cfg!(debug_assertions) { 30 } else { 300 } {
        run_with(seed, 20, extra);
    }
}

// 画像が後から読める。どれも同じ字で並べる
struct Arriving(Vec<&'static str>);

impl Measure for Arriving {
    fn metrics(&mut self, f: FontSpec) -> FontMetrics {
        Fixed.metrics(f)
    }

    fn advance(&mut self, f: FontSpec, c: char) -> i32 {
        Fixed.advance(f, c)
    }

    fn image_size(&mut self, src: &str) -> Option<(u32, u32)> {
        self.0.contains(&src).then_some((20 + src.as_bytes()[0] as u32 % 5 * 9, 70))
    }
}

#[test]
fn arriving_images_match_full_layout() {
    const IMAGES: [&str; 4] = ["a.png", "b.png", "c.png", "d.png"];
    let uses = [
        "background-image: url(d.png)",
        "border: 6px solid; border-image: url(d.png) 5",
        "display: list-item; margin-left: 30px; list-style-image: url(d.png)",
        "mask-image: url(d.png)",
        "background: url(d.png) 0 0 / auto 9px",
        "width: min-content",
        "display: grid; grid-template-columns: auto auto",
        "display: inline-flex",
    ];
    let rounds = if cfg!(debug_assertions) { 100 } else { 1500 };
    for seed in 0..rounds {
        let mut r = Rng((seed + 77u64).wrapping_mul(0x9E37_79B9_7F4A_7C15) | 1);
        let html = random_html(&mut r);
        let mut css = random_css(&mut r);
        for i in 1..=8 {
            if r.chance(40) {
                css.push_str(&format!(".c{i} {{ {} }}\n.c{i}::after {{ content: {} }}\n", r.pick(&uses), r.pick(&["url(d.png)", "none"])));
            }
        }
        let mut d = engine::parse(html.as_bytes());
        let mut sheets = StyleSheets::with_ua();
        sheets.add(&css, Origin::Author, None);
        let cascade = sheets.cascade(&Env { width: VP.width as u32, height: VP.height as u32, scale: VP.scale as u32, ..Env::default() });
        let states = States::default();
        let mut styles = cascade.compute_live(&d, &states);
        let mut lay = Layouter::new();
        let mut images = Arriving(Vec::new());
        lay.layout(&d, &styles, VP, &mut images);
        let mut left = IMAGES.to_vec();
        let mut log = Vec::new();
        while !left.is_empty() {
            // 間に文書も変える
            if r.chance(50) {
                mutate(&mut r, &mut d, &mut log);
                let ch = d.take_changes();
                let up = cascade.update(&mut styles, &d, &states, &ch);
                lay.update(&d, &styles, VP, &mut images, &ch, &up);
            }
            let src = left.swap_remove(r.below(left.len()));
            images.0.push(src);
            lay.image_ready(src);
            let got = lay.layout(&d, &styles, VP, &mut images).clone();
            assert!(!lay.stats().full);
            let want = layout::layout(&d, &styles, VP, &mut images);
            if let Err(e) = same(&got, &want) {
                panic!("seed {seed} {src}: {e}\nhtml: {html}\ncss: {css}\nlog: {log:#?}");
            }
        }
    }
}

#[test]
fn rect_of_boxes() {
    let html = "<html><body><div id=a style=\"margin: 10px; height: 20px; width: 30px\"></div>\
                <div style=\"position: relative; top: 5px\"><p id=b style=\"margin: 0; padding: 2px\">x</p></div><span id=c>s</span></body></html>";
    let d = engine::parse(html.as_bytes());
    let mut sheets = StyleSheets::with_ua();
    sheets.add("body { margin: 0; font-size: 16px; line-height: 16px }", Origin::Author, None);
    let styles = sheets.compute(&d, &Env { width: 400, height: 300, ..Env::default() }, &States::default());
    let mut lay = Layouter::new();
    lay.layout(&d, &styles, VP, &mut Fixed);
    let id = |s: &str| d.descendants(d.root()).find(|&n| d.attr(n, names::ID) == Some(s)).unwrap();
    assert_eq!(lay.rect(id("a")), Some(layout::Rect { x: 10, y: 10, w: 30, h: 20 }));
    assert_eq!(lay.rect(id("b")), Some(layout::Rect { x: 0, y: 45, w: 400, h: 20 }));
    assert_eq!(lay.rect(id("c")), None);
    // 行内の要素は、行ごとの箱を持つ
    let c = lay.inline_rects(&d, id("c"));
    assert_eq!(c.len(), 1);
    assert_eq!((c[0].x, c[0].w > 0, c[0].h > 0), (0, true, true));
    assert_eq!(lay.bounds(&d, id("c")), Some(c[0]));
    assert_eq!(lay.element_at(&d, &styles, c[0].x, c[0].y + 8), Some(id("c")));
}

// 1 つの要素だけを並べ直しても、全体を並べたものと同じ
fn remarked(html: &str, css: &str) {
    let d = engine::parse(html.as_bytes());
    let mut sheets = StyleSheets::with_ua();
    sheets.add(css, Origin::Author, None);
    let cascade = sheets.cascade(&Env { width: VP.width as u32, height: VP.height as u32, scale: VP.scale as u32, ..Env::default() });
    let styles = cascade.compute_live(&d, &States::default());
    let want = layout::layout(&d, &styles, VP, &mut Fixed);
    for n in elements(&d) {
        let mut lay = Layouter::new();
        lay.layout(&d, &styles, VP, &mut Fixed);
        lay.mark(n);
        if let Err(e) = same(lay.layout(&d, &styles, VP, &mut Fixed), &want) {
            panic!("{n:?}: {e}");
        }
    }
}

// 割合の高さがある箱を写しても、表のセルは高さが決まってから並べ直す
#[test]
fn percent_height_in_cells() {
    remarked(
        "<!doctype html><html><head></head><body><ol class='c2 c3' start=5><div class=c3 align=center><ol class='c2 c5'><p></p></ol>\
         <button class=c4></button></div></ol><b class='c2 c5'><center class=c8><b class=c3>long-word-here </b>\
         <div class=c1>日本語の文    hello </div></center></b></body></html>",
        "p { height: 50%; margin: 10px 0 } .c2 { display: table-cell }",
    );
}

// 段で分けたマスクは、段ごとに層の数が変わる
#[test]
fn masks_in_columns() {
    remarked(
        "<!doctype html><div class='c m'><li><legend class='i m'></legend></li></div>",
        ".c { column-count: 2; column-fill: auto; height: 60px } .i::after, .c::after { content: url(c.png) }\
         .m { mask-image: linear-gradient(red, transparent), url(a.png); mask-size: 20px 10px; height: 30px;\
         display: list-item; margin-left: 30px; list-style-image: url(c.png) }",
    );
}

// スタイルシートの増減も、変わった要素だけを並べ直して、全体を並べたものと同じ
#[test]
fn stylesheet_changes_match_full_layout() {
    let rounds = if cfg!(debug_assertions) { 100 } else { 1000 };
    for seed in 0..rounds {
        let mut r = Rng((seed + 991u64).wrapping_mul(0x9E37_79B9_7F4A_7C15) | 1);
        let d = engine::parse(random_html(&mut r).as_bytes());
        let mut sheets = StyleSheets::with_ua();
        sheets.add(&random_css(&mut r), Origin::Author, None);
        let env = Env { width: VP.width as u32, height: VP.height as u32, scale: VP.scale as u32, ..Env::default() };
        let states = States::default();
        let mut styles = sheets.cascade(&env).compute_live(&d, &states);
        let mut lay = Layouter::new();
        lay.layout(&d, &styles, VP, &mut Fixed);
        let mut added = Vec::new();
        for _ in 0..6 {
            if added.is_empty() || r.chance(60) {
                added.push(sheets.add(&random_css(&mut r), Origin::Author, None));
            } else {
                sheets.remove(added.swap_remove(r.below(added.len())));
            }
            let ch = engine::Changes { sheets: true, ..Default::default() };
            let up = sheets.cascade(&env).update(&mut styles, &d, &states, &ch);
            assert!(!up.damage_all);
            let got = lay.update(&d, &styles, VP, &mut Fixed, &ch, &up).clone();
            if let Err(e) = same(&got, &layout::layout(&d, &styles, VP, &mut Fixed)) {
                panic!("seed {seed}: {e}");
            }
        }
    }
}

// 無名の項目からはみ出した行も、動かした後の場所でページの高さに数える
#[test]
fn overflowing_text_in_grid() {
    let d = engine::parse("<!doctype html><section><p></p>text text text text text text text text text text text text</section>".as_bytes());
    let mut sheets = StyleSheets::with_ua();
    sheets.add("body { margin: 0 } section { display: grid; height: 10px; width: 90px; opacity: 0 } p { height: 100px; margin: 0 }", Origin::Author, None);
    let styles = sheets.compute(&d, &Env { width: 400, height: 300, ..Env::default() }, &States::default());
    let mut lay = Layouter::new();
    let height = lay.layout(&d, &styles, VP, &mut Fixed).height;
    assert!(height > 130, "{height}");
}

// grid-lanes の指定。乱数の列が変わらないように、ほかの指定とは分ける
const LANES: &[&str] = &[
    "display: grid-lanes; grid-template-columns: 60px auto; gap: 4px",
    "display: grid-lanes; grid-template-rows: auto 30px; grid-lanes-pack: dense; justify-items: stretch",
    "display: grid-lanes; grid-template-columns: repeat(auto-fill, auto); grid-lanes-direction: column fill-reverse track-reverse",
    "display: grid-lanes; grid-template: subgrid / subgrid; align-self: end",
];

#[test]
fn grid_lanes_matches_full_layout() {
    for seed in 0..120 {
        let decl = LANES[seed % LANES.len()];
        run_with(seed as u64, 8, &format!(".c1 {{ {decl} }} .c2 .c3 {{ {} }}", LANES[(seed / 4) % LANES.len()]));
    }
}
