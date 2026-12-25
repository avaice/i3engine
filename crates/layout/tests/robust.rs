// 壊れた入力・巨大な入力・深い入れ子でも、パニックせずに終わること
use engine::css::{Env, Origin, States, StyleSheets};
use layout::{DisplayList, FontMetrics, FontSpec, Item, Measure, Viewport};

struct Fixed;

impl Measure for Fixed {
    fn metrics(&mut self, f: FontSpec) -> FontMetrics {
        let px = f.px as i32;
        FontMetrics { ascent: px * 48, descent: px * 16, line_gap: 0 }
    }

    fn advance(&mut self, f: FontSpec, c: char) -> i32 {
        f.px as i32 * if (c as u32) < 0x2E80 { 32 } else { 64 }
    }
}

/// でたらめな値を返す
struct Wild(u64);

impl Measure for Wild {
    fn metrics(&mut self, _: FontSpec) -> FontMetrics {
        FontMetrics { ascent: i32::MAX, descent: i32::MIN, line_gap: -5 }
    }

    fn image_size(&mut self, _: &str) -> Option<(u32, u32)> {
        self.0 = self.0.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
        match self.0 >> 61 {
            0 => None,
            1 => Some((0, 0)),
            2 => Some((u32::MAX, u32::MAX)),
            3 => Some((1, u32::MAX)),
            4 => Some((1, 1)),
            _ => Some(((self.0 >> 40) as u32 & 0x3FF, (self.0 >> 20) as u32 & 0x3FF)),
        }
    }

    fn advance(&mut self, _: FontSpec, _: char) -> i32 {
        self.0 = self.0.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
        match self.0 >> 60 {
            0 => i32::MAX,
            1 => i32::MIN,
            2 => -1,
            _ => (self.0 >> 40) as i32 & 0xFFF,
        }
    }
}

fn run(html: &str, css: &str, vp: Viewport, m: &mut (dyn Measure + Send)) -> DisplayList {
    let doc = engine::parse(html.as_bytes());
    let mut sheets = StyleSheets::with_ua();
    sheets.add(css, Origin::Author, None);
    let styles = sheets.compute(&doc, &Env::default(), &States::default());
    // レイアウトだけを、Kingy のスタック（256KB）の 1/4 のスレッドで動かす。
    // 最適化なしのビルドは関数ごとの使用量が多いので広げる
    let size = match std::env::var("LAYOUT_STACK_KB") {
        Ok(v) => v.parse::<usize>().unwrap() << 10,
        Err(_) if cfg!(debug_assertions) => 4 << 20,
        Err(_) => 64 << 10,
    };
    let dl = std::thread::scope(|s| {
        std::thread::Builder::new().stack_size(size).spawn_scoped(s, || layout::layout(&doc, &styles, vp, m)).unwrap().join().unwrap()
    });
    let mut depth = 0i32;
    for e in &dl.entries {
        if let Item::Text { start, len, .. } = e.item {
            assert!(dl.text.get(start as usize..(start + len) as usize).is_some());
        }
        match e.item {
            Item::PushClip { .. } | Item::PushRound { .. } | Item::PushOpacity { .. } => depth += 1,
            Item::PopClip => depth -= 1,
            _ => {}
        }
        assert!(depth >= 0);
    }
    assert_eq!(depth, 0);
    dl
}

const VP: Viewport = Viewport { width: 800, height: 600, scale: 64 };

#[test]
fn deep_nesting() {
    {
        let css = ".f { display: flex } .g { display: grid } .l { display: grid-lanes } .m { display: grid-lanes; grid-template-rows: auto auto } .s { grid-template: subgrid / subgrid } .i { display: inline-block } .a { position: absolute } .r { float: left }
                   td, div { padding: 1px; margin: 1px }";
        for (open, close) in [
            ("<div>", "</div>"),
            ("<span>", "</span>"),
            ("<div class=f>", "</div>"),
            ("<div class=g>", "</div>"),
            ("<div class=l>", "</div>"),
            ("<div class=m>", "</div>"),
            ("<div class='l s'>", "</div>"),
            ("<div class='m s'>", "</div>"),
            ("<div class=g><div class='g s'>", "</div></div>"),
            ("<div class='g s'>", "</div>"),
            ("<div class=i>", "</div>"),
            ("<div class=a>", "</div>"),
            ("<div class=r>", "</div>"),
            ("<table><tr><td>", "</td></tr></table>"),
            ("<ul><li>", "</li></ul>"),
            ("<div class=f><span class=i><table><tr><td class=g>", "</td></tr></table></span></div>"),
            ("<b><i><a href=x>", "</a></i></b>"),
        ] {
            if std::env::var("LAYOUT_STACK_KB").is_ok() {
                eprintln!("{open}");
            }
            let html = format!("{}x{}", open.repeat(3000), close.repeat(3000));
            run(&html, css, VP, &mut Fixed);
        }
    }
}

#[test]
fn extreme_viewports_and_metrics() {
    let html = "<div class=f><p>hello world</p><table><tr><td>a<td>b</table></div><img width=99999999 height=99999999>";
    let css = ".f { display: flex; width: 99999999px; margin: -99999999px; padding: 1e9px } p { font-size: 1e9px; line-height: 1e9 }";
    for (w, h, s) in [(0, 0, 0), (1, 1, 64), (-5, -5, -5), (i32::MAX, i32::MAX, i32::MAX), (i32::MIN, 0, 128), (800, 600, 6400)] {
        run(html, css, Viewport { width: w, height: h, scale: s }, &mut Fixed);
        run(html, css, Viewport { width: w, height: h, scale: s }, &mut Wild(1));
    }
    run("", "", VP, &mut Fixed);
    run("<html></html>", "html { display: none }", VP, &mut Fixed);
    run("text only", "", VP, &mut Wild(7));
}

struct Rng(u64);

impl Rng {
    fn next(&mut self, n: usize) -> usize {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        (self.0 >> 11) as usize % n
    }

    fn pick<'a>(&mut self, v: &[&'a str]) -> &'a str {
        v[self.next(v.len())]
    }
}

const TAGS: &[&str] = &[
    "div", "span", "p", "table", "tr", "td", "th", "tbody", "caption", "ul", "ol", "li", "a href=x", "b", "pre", "h1", "button", "svg",
    "select", "option", "details", "summary", "center", "sup", "label", "textarea",
];
const VOID: &[&str] = &["br", "hr", "img alt=alt", "img width=30 height=20", "input", "input type=checkbox", "wbr", "img width=1e9"];
const WORDS: &[&str] = &["a", "hello", " ", "\n", "日本語の文。", "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa", "&nbsp;", "\t", "x-y", "（括弧）"];
const PROPS: &[(&str, &[&str])] = &[
    (
        "display",
        &[
            "block", "inline", "inline-block", "flex", "inline-flex", "grid", "table", "table-row", "table-cell", "list-item", "none", "contents",
            "flow-root", "inline-table", "table-caption", "table-row-group", "grid-lanes", "inline-grid-lanes",
        ],
    ),
    ("position", &["static", "relative", "absolute", "fixed", "sticky"]),
    ("float", &["left", "right", "none"]),
    ("clear", &["both", "left", "none"]),
    ("width", &["auto", "0", "50%", "100px", "1e9px", "-5px", "min-content", "max-content", "fit-content", "calc(100% - 20px)", "calc(1e9px * 1e9)"]),
    ("height", &["auto", "0", "50%", "30px", "1e9px"]),
    ("min-width", &["0", "50px", "200%", "1e9px"]),
    ("max-width", &["none", "0", "40px", "50%"]),
    ("min-height", &["0", "50px", "1e9px"]),
    ("max-height", &["none", "0", "10px"]),
    ("margin", &["0", "auto", "-20px", "10px 5%", "1e9px", "-1e9px", "0 auto"]),
    ("padding", &["0", "3px", "10%", "1e9px"]),
    ("border", &["none", "1px solid red", "1e9px solid", "3px dotted blue"]),
    ("top", &["auto", "0", "-10px", "50%", "1e9px"]),
    ("left", &["auto", "0", "-10px", "50%"]),
    ("right", &["auto", "0", "10px"]),
    ("bottom", &["auto", "0", "10px", "-1e9px"]),
    ("overflow", &["visible", "hidden", "auto"]),
    ("white-space", &["normal", "nowrap", "pre", "pre-wrap", "pre-line"]),
    ("font-size", &["0", "1px", "16px", "200px", "1e9px"]),
    ("line-height", &["normal", "0", "1.5", "1e9", "3px"]),
    ("text-align", &["left", "center", "right", "justify"]),
    ("vertical-align", &["baseline", "middle", "top", "bottom", "sub", "super", "1e9px", "-50%"]),
    ("flex", &["1", "0 0 auto", "1e9 1e9 0", "none", "0 1 50%"]),
    ("flex-direction", &["row", "column", "row-reverse", "column-reverse"]),
    ("flex-wrap", &["nowrap", "wrap"]),
    ("justify-content", &["center", "space-between", "flex-end", "space-around", "space-evenly"]),
    ("align-items", &["center", "flex-end", "stretch", "baseline"]),
    ("gap", &["0", "10px", "1e9px", "5%"]),
    ("order", &["0", "-1", "99999999"]),
    ("grid-template-columns", &["none", "1fr 1fr", "repeat(3, 1fr)", "repeat(auto-fill, minmax(1px, 1fr))", "100px auto", "repeat(1000, 1e9px)", "subgrid", "repeat(auto-fit, auto)"]),
    ("grid-column", &["auto", "1 / -1", "span 2", "3", "span 99999", "-99999 / 99999"]),
    ("grid-row", &["auto", "1 / 3", "span 2", "99999"]),
    ("grid-lanes-direction", &["normal", "row", "column", "row fill-reverse", "column track-reverse", "fill-reverse track-reverse"]),
    ("grid-lanes-pack", &["normal", "dense"]),
    ("fit-tolerance", &["normal", "infinite", "0", "1e9px", "50%"]),
    ("box-sizing", &["content-box", "border-box"]),
    ("justify-self", &["center", "self-end", "safe right", "unsafe end", "stretch"]),
    ("justify-items", &["center", "self-start"]),
    ("writing-mode", &["horizontal-tb", "vertical-rl", "vertical-lr", "sideways-rl", "sideways-lr"]),
    ("text-orientation", &["mixed", "upright", "sideways"]),
    ("direction", &["ltr", "rtl"]),
    ("aspect-ratio", &["auto", "1 / 2", "1e9 / 1"]),
    ("grid-template-rows", &["none", "subgrid", "repeat(auto-fill, 10px)", "subgrid repeat(auto-fill, [a])"]),
    ("z-index", &["auto", "0", "1", "-1", "99999999", "-99999999"]),
    ("background-image", &["none", "url(a.png)", "url(a.png), url(b.png)", "linear-gradient(red, blue)", "url()"]),
    ("background-size", &["auto", "cover", "contain", "10px", "1px 1px", "50% auto", "1e9px", "0"]),
    ("background-position", &["0 0", "center", "right bottom", "-1e9px 50%", "200% 200%"]),
    ("background-repeat", &["repeat", "no-repeat", "repeat-x", "space", "round"]),
    ("mask-image", &["none", "url(m.svg)", "linear-gradient(red, blue)"]),
    ("mask-size", &["auto", "20px", "contain", "0", "1e9px 1px"]),
    ("mask-repeat", &["repeat", "no-repeat"]),
    ("align-self", &["auto", "stretch", "center", "flex-end"]),
    ("visibility", &["visible", "hidden"]),
    ("opacity", &["1", "0"]),
    ("text-indent", &["0", "2em", "-1e9px"]),
    ("word-break", &["normal", "break-all", "keep-all"]),
    ("overflow-wrap", &["normal", "anywhere"]),
    ("text-transform", &["none", "uppercase", "capitalize"]),
    ("list-style", &["disc", "decimal", "lower-roman inside", "none", "upper-alpha", "disclosure-open"]),
    ("border-collapse", &["separate", "collapse"]),
    ("border-spacing", &["0", "5px", "1e9px"]),
    ("text-decoration", &["none", "underline", "line-through overline"]),
    ("background", &["none", "red", "rgba(0,0,0,0.5)"]),
];

#[test]
fn random_documents() {
    {
        let mut rng = Rng(0x9E37_79B9_7F4A_7C15);
        let rounds = std::env::var("LAYOUT_FUZZ").ok().and_then(|v| v.parse().ok()).unwrap_or(600);
        for round in 0..rounds {
            let mut css = String::new();
            for c in 0..12 {
                css.push_str(&format!(".c{c} {{"));
                for _ in 0..rng.next(5) {
                    let (name, values) = PROPS[rng.next(PROPS.len())];
                    css.push_str(&format!("{name}: {};", rng.pick(values)));
                }
                css.push_str("}\n.c0::before { content: 'x' attr(class) }\n");
            }
            let mut html = String::new();
            let mut open: Vec<&str> = Vec::new();
            for _ in 0..rng.next(200) + 5 {
                match rng.next(10) {
                    0..=3 => {
                        let t = rng.pick(TAGS);
                        html.push_str(&format!("<{t} class=c{} colspan={} rowspan={}>", rng.next(12), rng.next(5), rng.next(4)));
                        open.push(t.split(' ').next().unwrap());
                    }
                    4..=5 => {
                        if let Some(t) = open.pop() {
                            html.push_str(&format!("</{t}>"));
                        }
                    }
                    6 => html.push_str(&format!("<{} class=c{}>", rng.pick(VOID), rng.next(12))),
                    _ => html.push_str(rng.pick(WORDS)),
                }
            }
            let vp = match round % 4 {
                0 => VP,
                1 => Viewport { width: 1400, height: 900, scale: 96 },
                2 => Viewport { width: 30, height: 30, scale: 64 },
                _ => Viewport { width: 3000, height: 10, scale: 192 },
            };
            run(&html, &css, vp, &mut Fixed);
            if round % 4 == 0 {
                run(&html, &css, vp, &mut Wild(round));
            }
        }
    }
}

#[test]
fn large_document() {
    // 4 万ノードほど。表・リスト・段落を混ぜる
    let mut html = String::new();
    for i in 0..2000 {
        html.push_str(&format!("<h2>節 {i}</h2><p>これは<b>長い</b>文章の<a href=#{i}>段落</a>です。 some english words follow here.</p>"));
        html.push_str("<ul><li>one<li>two <code>code</code></ul><table><tr><td>a<td>b<tr><td colspan=2>c</table>");
    }
    let t = std::time::Instant::now();
    let dl = run(&html, "td { border: 1px solid gray } table { border-collapse: collapse }", VP, &mut Fixed);
    assert!(dl.entries.len() > 20000);
    assert_eq!(dl.links.len(), 2000);
    assert!(dl.height > 100000);
    // 最適化なしでも数秒はかからない
    assert!(t.elapsed().as_secs() < 5, "{:?}", t.elapsed());
}

#[test]
fn many_floats_and_wide_tables() {
    let mut html = String::new();
    for _ in 0..3000 {
        html.push_str("<div class=l>x</div><div class=r>y</div> text ");
    }
    html.push_str("<table><tr>");
    for _ in 0..3000 {
        html.push_str("<td colspan=7 rowspan=9>z");
    }
    html.push_str("</table>");
    run(&html, ".l { float: left; width: 30px } .r { float: right; width: 45% }", VP, &mut Fixed);
}
