// CSS: どんな入力でもパニックせず、大きな入力や深い入れ子でも終わること

use std::time::Instant;

use engine::css::*;
use engine::{Document, NodeKind};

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

    fn pick<'a>(&mut self, list: &[&'a str]) -> &'a str {
        list[self.below(list.len())]
    }

    fn pick_byte<'a>(&mut self, list: &'a [u8]) -> &'a u8 {
        &list[self.below(list.len())]
    }
}

// 環境変数 FUZZ で、乱数を使うテストの回数を何倍かにできる
fn rounds(n: usize) -> usize {
    n * std::env::var("FUZZ").ok().and_then(|s| s.parse().ok()).unwrap_or(1)
}

const HTML: &str = r#"<!DOCTYPE html><html lang=en><head><title>t</title><style>p { color: red }</style></head>
<body class="a b" style="margin: 0; color: var(--c, blue)"><div id=x class=a data-k=v><p class="b c">one <a href=u>link</a></p>
<ul><li>1<li class=a>2<li>3</ul><table border=1 width=50%><tr><td bgcolor=red align=center>c<td nowrap></table>
<input type=checkbox checked disabled><svg viewBox="0 0 1 1"><circle r=1 /></svg><span style="width: calc(1px + 2%"></span>
<font color=#123 size=5>f</font><details open><summary>s</summary>d</details></div></body></html>"#;

fn doc() -> Document {
    engine::parse(HTML.as_bytes())
}

// 解析してスタイルを計算し、全要素の結果に触る
fn run(d: &Document, css: &str) -> Styles {
    let mut sheets = StyleSheets::with_ua();
    sheets.add(css, Origin::Author, None);
    // @import は同じ文字列をもう一度読ませる（循環しても止まること）
    let ids: Vec<ImportId> = sheets.imports().map(|i| i.id).take(4).collect();
    for id in ids {
        sheets.add_import(id, css);
    }
    let _ = (sheets.font_faces().count(), sheets.keyframes().count(), sheets.counts(), sheets.memory());
    let mut all = None;
    let envs = [
        Env::default(),
        Env { width: 0, height: 0, scale: 0, dark: true, ..Env::default() },
        Env { width: u32::MAX, height: u32::MAX, scale: u32::MAX, ..Env::default() },
    ];
    for (i, env) in envs.iter().enumerate() {
        let mut states = States::default();
        if i == 1 {
            states.hover = d.descendants(d.root()).find(|&n| d.kind(n) == NodeKind::Element);
            states.focus = d.descendants(d.root()).filter(|&n| d.kind(n) == NodeKind::Element).last();
        }
        let s = sheets.compute(d, env, &states);
        for n in d.descendants(d.root()) {
            if let Some(st) = s.get(n) {
                let _ = s.resolve(st.size.width, 1000);
                let _ = s.resolve(st.size.margin[0], i32::MAX);
                let _ = s.resolve(st.size.height, i32::MIN);
                let _ = (s.font_family(st.text.font_family).len(), s.content(st.boxs.content).len());
                let _ = (s.tracks(st.grid.template_columns).len(), s.areas(st.grid.template_areas).len());
            }
            let _ = (s.pseudo(n, Pseudo::Before).is_some(), s.pseudo(n, Pseudo::After).is_some());
        }
        let _ = (s.stats(), s.memory(), s.unique());
        all = Some(s);
    }
    all.unwrap()
}

const PIECES: &[&str] = &[
    "a",
    "div",
    "p",
    "*",
    ".a",
    ".b",
    "#x",
    "[data-k]",
    "[data-k=v i]",
    "[data-k|='v']",
    "[a|b~=c s]",
    ":hover",
    ":not(",
    ":is(",
    ":where(",
    ":has(",
    ":nth-child(",
    "2n+1",
    "-n + 3 of .a",
    "even",
    ":nth-last-of-type(",
    ":first-child",
    ":root",
    ":empty",
    "::before",
    "::after",
    "::marker",
    ":lang(en)",
    ":dir(rtl)",
    "&",
    "& &",
    ">",
    "+",
    "~",
    "||",
    ",",
    " ",
    "\n",
    "{",
    "}",
    "{",
    "}",
    "(",
    ")",
    "[",
    "]",
    ";",
    ":",
    "!important",
    "! important",
    "color",
    "width",
    "margin",
    "border",
    "font",
    "background",
    "grid",
    "grid-template",
    "grid-area",
    "flex",
    "content",
    "--v",
    "--w",
    "all",
    "display",
    "transition",
    "red",
    "#12",
    "#12345678",
    "rgb(",
    "rgba(1 2 3 / 50%)",
    "hsl(120deg 50% 50%)",
    "hwb(",
    "light-dark(",
    "currentcolor",
    "inherit",
    "initial",
    "unset",
    "revert",
    "revert-layer",
    "calc(",
    "min(",
    "max(",
    "clamp(",
    "var(",
    "var(--v",
    "var(--w,",
    "env(",
    "attr(",
    "counter(",
    "url(",
    "url(x)",
    "url('",
    "1px",
    "2em",
    "3rem",
    "50%",
    "1.5",
    "-0",
    "+.5e3",
    "1e999px",
    "99999999999999999999px",
    "1fr",
    "10vw",
    "0x",
    "1/2",
    "/",
    "*",
    "-",
    "+",
    "repeat(",
    "minmax(",
    "auto-fill",
    "fit-content(",
    "span 2",
    "'str'",
    "\"str",
    "'a\nb'",
    "/* c */",
    "/*",
    "*/",
    "\\",
    "\\41 ",
    "\\0",
    "\\110000 ",
    "\u{0}",
    "\u{FFFD}",
    "é",
    "@media",
    "@media (min-width: 1px)",
    "@media not all and (",
    "@supports",
    "@supports (display: grid)",
    "@supports not (",
    "@layer",
    "@layer a.b, c",
    "@import",
    "@import url(x) layer(l) supports(",
    "@font-face",
    "@keyframes k",
    "@container",
    "@scope",
    "@page",
    "@namespace svg url(x)",
    "@charset \"x\";",
    "@",
    "@unknown",
    "from",
    "to",
    "50%",
    "<!--",
    "-->",
    "U+26",
    "u+0-7F",
    "screen",
    "print",
    "and",
    "not",
    "or",
    "only",
    "(width >= 600px)",
    "(400px < width <= 700px)",
    "(orientation: portrait)",
    "(prefers-color-scheme: dark)",
    "solid",
    "none",
    "block",
    "flex",
    "bold",
    "italic",
    "12px/1.5 serif",
    "'a' 'b'",
    "\"a . b\"",
    "[l1 l2]",
    "!",
    "=",
    "$=",
    "^=",
    "*=",
    "|",
];

fn soup(rng: &mut Rng, len: usize) -> String {
    let mut s = String::new();
    for _ in 0..len {
        s.push_str(rng.pick(PIECES));
        if rng.below(3) == 0 {
            s.push(' ');
        }
    }
    s
}

#[test]
fn random_css_soup() {
    let d = doc();
    let mut rng = Rng(0x1234_5678_9ABC_DEF1);
    for _ in 0..rounds(6000) {
        let len = 1 + rng.below(60);
        run(&d, &soup(&mut rng, len));
    }
}

#[test]
fn random_bytes() {
    let d = doc();
    let mut rng = Rng(0xDEAD_BEEF_CAFE_F00D);
    for _ in 0..rounds(4000) {
        let len = rng.below(200);
        let bytes: Vec<u8> = (0..len)
            .map(|_| match rng.below(4) {
                0 => rng.next() as u8,
                1 => *rng.pick_byte(b"{}()[];:,.#@!&>+~*/\\'\"-% \n"),
                _ => b' ' + (rng.next() % 95) as u8,
            })
            .collect();
        run(&d, &String::from_utf8_lossy(&bytes));
    }
}

// 対応している書き方をひととおり含むスタイルシート
const EVERYTHING: &str = r#"@charset "utf-8"; @import url("a.css") layer(base) supports(display: grid) screen and (min-width: 100px);
@import 'b.css'; @namespace svg url(http://www.w3.org/2000/svg); @layer base, theme.dark;
:root { --c: #f00; --gap: calc(1rem + 2px); --stack: "A B", serif; --x: var(--y, var(--c)); --loop: var(--loop); }
html, body { margin: 0; font: italic bold 12px/1.5 var(--stack); color: var(--c, rgb(0 0 0 / 50%)); }
div#x.a[data-k^="v" i]:not(.z, :hover) > p.b ~ ul li:nth-child(2n+1 of .a)::before { content: "\201C" attr(data-k) counter(c, lower-roman); }
p:is(.b, .c):where(:first-child, :last-child):has(> a[href$=u]) { border: 1px solid currentcolor; border-radius: 4px 8px / 50%; }
a:link:hover, a:any-link:focus-within, input:checked:disabled, :root:lang(en) { text-decoration: underline wavy red; opacity: .5 }
.grid { display: grid; grid-template: [a] "h h" 40px [b] "m s" 1fr / minmax(100px, 1fr) repeat(auto-fill, 20px); grid-area: 1 / 2 / span 3 / end;
  gap: 4px var(--gap); grid-auto-flow: row dense; grid-template-columns: repeat(2, [x] 1fr) fit-content(30%) subgrid; }
.flex { display: flex; flex: 1 1 0%; flex-flow: row-reverse wrap; align-items: center; justify-content: space-between; order: -1 }
.box { width: clamp(10px, 50% - 2em, 100vw); height: min(10vh, 20vmin, 3ex); margin: -1px auto 0 2ch; inset: 0 auto; aspect-ratio: 16 / 9;
  padding: max(1px, 2%) !important; z-index: 2; position: absolute; float: left; clear: both; box-sizing: border-box; overflow: hidden auto;
  background: url(x.png) no-repeat center / cover, hsl(120deg 50% 50% / .5); color: light-dark(hwb(0 0% 0%), #12345678); all: unset; }
@media screen and (min-width: 600px) and (prefers-color-scheme: dark), print and (400px <= width < 900px), not (hover) {
  @supports (display: grid) and (not (color: nope(1))) { .a { color: revert-layer; & .b { margin: 1em; } &:hover { top: 1px } .c & { left: 0 }
    @media (orientation: landscape) { width: 1px; } bottom: 2px; } }
}
@layer theme { @layer dark { .a { color: blue !important } } .b { color: inherit } }
@font-face { font-family: "X"; src: url(x.woff2) format("woff2"); unicode-range: U+0-7F; }
@keyframes spin { from { transform: rotate(0) } 50.5% { opacity: 0 } to { transform: rotate(360deg) } }
@container (min-width: 1px) { .a { color: red } } @page :first { margin: 1in } @property --p { syntax: "<length>"; inherits: false; initial-value: 0px }
@scope (.a) to (.b) { p { color: red } } @unknown foo { bar } .ok { COLOR: RED; -webkit-box-sizing: border-box; word-wrap: break-word;
  counter-reset: a 1 b; list-style: square inside; white-space: pre-wrap; vertical-align: -2px; line-height: 120%; letter-spacing: .1em;
  text-align: center; text-indent: 2em; text-transform: uppercase; visibility: hidden; cursor: pointer; table-layout: fixed;
  border-collapse: collapse; border-spacing: 1px 2px; font-family: -apple-system, "Segoe UI", sans-serif; font-size: larger; }
<!-- .cdo { color: red } --> .bad { color: ; width: 1px 2px; height: calc(1px +); margin: 1px 2px 3px 4px 5px; } .after { color: green }
"#;

#[test]
fn truncated_at_every_position() {
    let d = doc();
    for end in 0..=EVERYTHING.len() {
        if EVERYTHING.is_char_boundary(end) {
            run(&d, &EVERYTHING[..end]);
        }
    }
    // 全体を読ませたときは、最後の規則まで生きていること
    let mut sheets = StyleSheets::new();
    sheets.add(EVERYTHING, Origin::Author, None);
    let d = engine::parse(b"<p class=after id=x>t</p>");
    let s = sheets.compute(&d, &Env::default(), &States::default());
    let p = d
        .descendants(d.root())
        .find(|&n| d.kind(n) == NodeKind::Element && d.attr(n, engine::names::ID) == Some("x"))
        .unwrap();
    assert_eq!(s.get(p).unwrap().text.color, Color(0x008000FF));
}

#[test]
fn mutated_stylesheet() {
    // 正しいスタイルシートを少し壊したもの
    let d = doc();
    let mut rng = Rng(0x0BAD_5EED_0BAD_5EED);
    let src = EVERYTHING.as_bytes();
    for _ in 0..rounds(3000) {
        let mut bytes = src.to_vec();
        for _ in 0..1 + rng.below(6) {
            let at = rng.below(bytes.len());
            match rng.below(4) {
                0 => {
                    bytes.remove(at);
                }
                1 => bytes.insert(at, *rng.pick_byte(b"{}()[];:,'\"\\/*@&")),
                2 => bytes[at] = rng.next() as u8,
                _ => {
                    let to = (at + rng.below(40)).min(bytes.len());
                    let piece: Vec<u8> = bytes[at..to].to_vec();
                    let dest = rng.below(bytes.len());
                    bytes.splice(dest..dest, piece);
                }
            }
        }
        run(&d, &String::from_utf8_lossy(&bytes));
    }
}

#[test]
fn extreme_numbers() {
    // 大きすぎる数・0 での割り算・入れ子で膨らむ相対単位でも、計算があふれないこと
    let nested = "<div class=a style='font-size: 1000em; width: 1000em'>".repeat(40) + "<p>t</p>";
    let html = format!(
        "<body><table width=99999999999999999999 border=4000000000 height=2147483647%><tr><td width=2147483647 height=-5>x</table>
         <font size=999999999>f</font><font size=-999999999>g</font><img width=4294967295 height=1e9>{nested}</body>"
    );
    let d = engine::parse(html.as_bytes());
    let big = [
        "1e30",
        "-1e30",
        "99999999999999999999999999999",
        "2147483647",
        "-2147483648",
        "4294967296",
        "1e-30",
        "0",
        "-0",
        "0.0000001",
    ];
    let units = [
        "", "px", "em", "rem", "%", "vw", "vh", "vmin", "vmax", "ch", "ex", "pt", "pc", "in", "cm", "mm", "q", "fr",
        "deg", "rad", "turn", "grad", "s", "ms", "dpi", "dpcm", "dppx", "x",
    ];
    let props = [
        "width",
        "height",
        "min-width",
        "max-height",
        "margin",
        "padding",
        "border-width",
        "border-radius",
        "top",
        "inset",
        "font-size",
        "line-height",
        "letter-spacing",
        "word-spacing",
        "text-indent",
        "z-index",
        "opacity",
        "flex",
        "flex-grow",
        "flex-shrink",
        "flex-basis",
        "order",
        "gap",
        "font-weight",
        "aspect-ratio",
        "grid-template-columns",
        "grid-auto-rows",
        "grid-row",
        "grid-column",
        "grid-area",
        "border-spacing",
        "vertical-align",
        "font",
        "border",
        "outline-width",
        "tab-size",
        "counter-reset",
        "counter-increment",
        "--v",
    ];
    let mut css = String::new();
    for p in props {
        for b in big {
            for u in units {
                css.push_str(&format!(
                    ".a {{ {p}: {b}{u} }} p {{ {p}: {b}{u} {b}{u} }} div {{ {p}: calc({b}{u} * {b}) }}
"
                ));
            }
        }
    }
    for b in big {
        css.push_str(&format!(
            "p {{ color: rgb({b} {b} {b} / {b}); background: hsl({b}deg {b}% {b}% / {b}%); border-color: hwb({b}turn {b}% {b}%);
               color: rgba({b}%, {b}%, {b}%, {b}); color: hsla({b}rad, {b}%, {b}%, {b}); width: calc({b}px / 0); height: calc(1px / {b});
               margin: calc({b}px * {b} * {b} * {b}); padding: calc(({b}px + {b}%) * {b}); top: min({b}px, {b}%, {b}em); left: clamp({b}px, {b}%, {b}vw);
               font-size: calc({b}em * {b}); line-height: calc({b} * {b}); z-index: calc({b} * {b}); flex: calc({b} / {b}) {b} {b}px;
               aspect-ratio: {b} / {b}; grid-template-columns: repeat({b}, {b}px) minmax({b}px, {b}fr) fit-content({b}%);
               grid-row: {b} / span {b}; font: {b}px/{b} serif; width: calc({b}% + {b}px - {b}em / {b}); }}
             @media (min-width: {b}px) and (max-height: {b}em) and (aspect-ratio: {b} / {b}) and (resolution: {b}dppx) and (width > {b}cm) {{ p {{ top: 1px }} }}
             p:nth-child({b}n + {b}) {{ left: 1px }} p:nth-last-child(-{b}n - {b}) {{ left: 2px }} p:nth-of-type({b}) {{ left: 3px }}
"
        ));
    }
    let s = run(&d, &css);
    // 長さを解決するときの基準が極端でもあふれないこと
    for n in d.descendants(d.root()) {
        if let Some(st) = s.get(n) {
            for base in [0, 1, -1, i32::MAX, i32::MIN] {
                for len in [
                    st.size.width,
                    st.size.height,
                    st.size.margin[0],
                    st.size.padding[0],
                    st.size.inset[0],
                    st.flex.basis,
                ] {
                    let _ = s.resolve(len, base);
                }
            }
        }
    }
}

// 時間を計って、上限を超えたら失敗にする（デバッグビルドでも通る程度の上限）
fn timed(name: &str, limit_ms: u128, f: impl FnOnce()) {
    let t = Instant::now();
    f();
    let ms = t.elapsed().as_millis();
    eprintln!("{name:44} {ms:6} ms");
    assert!(ms < limit_ms, "{name}: {ms} ms");
}

#[test]
fn hostile_stylesheets() {
    let d = doc();
    let n = 100_000;
    let cases: Vec<(&str, String)> = vec![
        ("open braces", "a{".repeat(n)),
        ("open parens", "a{width:".to_string() + &"(".repeat(n)),
        ("open brackets", "[".repeat(n)),
        ("mixed brackets", "{([".repeat(n / 3)),
        ("close brackets", "}])".repeat(n / 3)),
        ("nested rules", ".a { & .b { color: red; ".repeat(n / 20) + &"}}".repeat(n / 20)),
        ("nested rules without &", "p { div { ".repeat(n / 10)),
        ("nested media", "@media screen { ".repeat(n / 10) + "p { color: red }"),
        ("nested supports", "@supports (display: grid) { ".repeat(n / 20) + "p { color: red }"),
        ("nested layers", "@layer a { ".repeat(n / 10) + "p { color: red }"),
        ("long layer name", format!("@layer {}x {{ p {{ color: red }} }}", "a.".repeat(n))),
        ("many layers", (0..70000).map(|i| format!("@layer l{i} {{ p {{ color: red }} }}")).collect()),
        ("many nested layers", (0..300).map(|i| format!("@layer {}l{i} {{ p {{ color: red }} }}", "a.".repeat(i))).collect()),
        ("nested :not", format!("{}p{} {{ color: red }}", ":not(".repeat(n), ")".repeat(n))),
        ("nested :is", format!("{}p{} {{ color: red }}", ":is(".repeat(50), ")".repeat(50))),
        ("nested :has", format!("{}p{} {{ color: red }}", ":has(".repeat(50), ")".repeat(50))),
        ("long descendant selector", "div ".repeat(n) + "p { color: red }"),
        ("long child selector", "* > ".repeat(n) + "p { color: red }"),
        ("long sibling selector", "* ~ ".repeat(n) + "p { color: red }"),
        ("long compound", ".a".repeat(n) + " { color: red }"),
        ("many selectors", "p,".repeat(n) + "p { color: red }"),
        ("many attribute selectors", "[data-k*=v]".repeat(n / 10) + " { color: red }"),
        ("many rules", "p{color:red}".repeat(n)),
        ("many declarations", format!("p {{ {} }}", "color:red;".repeat(n))),
        ("many unknown declarations", format!("p {{ {} }}", (0..n).map(|i| format!("x{i}:1;")).collect::<String>())),
        ("many custom properties", format!(":root {{ {} }} p {{ width: var(--v77) }}", (0..n).map(|i| format!("--v{i}:{i}px;")).collect::<String>())),
        ("same custom property", format!(":root {{ {} }}", "--v:1px;".repeat(n))),
        ("var chain", format!(":root {{ {} --v0: 1px }} p {{ width: var(--v{}) }}", (1..5000).map(|i| format!("--v{i}:var(--v{});", i - 1)).collect::<String>(), 4999)),
        ("var cycle", format!(":root {{ {} --v0: var(--v999) }} p {{ width: var(--v5) }}", (1..1000).map(|i| format!("--v{i}:var(--v{});", i - 1)).collect::<String>())),
        ("var doubling", format!(":root {{ --v0: xxxxxxxxxxxxxxxx; {} }} p {{ font-family: var(--v40) }}", (1..=40).map(|i| format!("--v{i}:var(--v{0}) var(--v{0});", i - 1)).collect::<String>())),
        ("var fallback nesting", format!("p {{ width: {}1px{} }}", "var(--none,".repeat(n / 10), ")".repeat(n / 10))),
        ("nested calc", format!("p {{ width: calc({}1px{}) }}", "(".repeat(n), ")".repeat(n))),
        ("long calc", format!("p {{ width: calc(1px{}) }}", " + 1px".repeat(n))),
        ("nested min", format!("p {{ width: {}1px{} }}", "min(".repeat(n / 10), ")".repeat(n / 10))),
        ("long value", format!("p {{ width: {} }}", "1px ".repeat(n))),
        ("long font family", format!("p {{ font-family: {} x }}", "a,".repeat(n))),
        ("long grid template", format!("p {{ grid-template-columns: {} }}", "1fr ".repeat(n))),
        ("huge repeat", "p { grid-template-columns: repeat(100000000, 1px 2px) }".to_string()),
        ("nested repeat", format!("p {{ grid-template-columns: {}1px{} }}", "repeat(9, ".repeat(100), ")".repeat(100))),
        ("long grid areas", format!("p {{ grid-template-areas: \"{}\" }}", "a ".repeat(n))),
        ("many grid area rows", format!("p {{ grid-template-areas: {} }}", "\"a b\" ".repeat(n))),
        ("long content", format!("p::before {{ content: {} }}", "'x' ".repeat(n))),
        ("long counter list", format!("p {{ counter-reset: {} }}", "c 1 ".repeat(n))),
        ("long string", format!("p {{ content: '{}' }}", "x".repeat(n * 10))),
        ("long identifier", format!("{} {{ color: red }}", "x".repeat(n * 10))),
        ("long escape run", "\\".repeat(n)),
        ("long number", format!("p {{ width: {}px; height: 1e{}px; top: 0.{}1px }}", "9".repeat(n), "9".repeat(n), "0".repeat(n))),
        ("unterminated comment", "/*".repeat(n)),
        ("unterminated string", "p { content: '".to_string() + &"x".repeat(n)),
        ("unterminated url", "p { background: url(".to_string() + &"x".repeat(n)),
        ("many imports", "@import 'x.css';".repeat(n / 10)),
        ("long media query", format!("@media {} {{ p {{ color: red }} }}", "(min-width: 1px) and ".repeat(n / 10) + "(min-width: 1px)")),
        ("nested media conditions", format!("@media {}(min-width: 1px){} {{ p {{ color: red }} }}", "(not ".repeat(n / 10), ")".repeat(n / 10))),
        ("many keyframes", "@keyframes k { from { top: 0 } to { top: 1px } }".repeat(n / 10)),
        ("many font faces", "@font-face { font-family: x; src: url(x) }".repeat(n / 10)),
        ("nth of nesting", format!("{}p{} {{ color: red }}", ":nth-child(1 of ".repeat(50), ")".repeat(50))),
        ("huge An+B", "p:nth-child(99999999999999999999n + 99999999999999999999) { color: red } p:nth-child(-2147483648n - 2147483648) { top: 0 }".to_string()),
    ];
    // 1 つがパニックしても残りを回し、最後にまとめて報告する
    let mut failed = Vec::new();
    for (name, css) in &cases {
        let result = std::panic::catch_unwind(|| {
            timed(name, 20_000, || {
                run(&d, css);
            })
        });
        if result.is_err() {
            failed.push(*name);
        }
    }
    assert!(failed.is_empty(), "{failed:?}");
}

#[test]
fn hostile_documents() {
    // 文書の形とセレクタの組み合わせで、照合が長くかかりそうなもの
    let deep = 20_000;
    let wide = 30_000;
    let nested: String = "<div class=a>".repeat(deep) + "<p class=x>t</p>";
    let siblings: String = "<ul>".to_string() + &"<li class=a>x</li>".repeat(wide) + "<li class=z>z</li></ul>";
    let inline: String = (0..wide)
        .map(|i| format!("<p style='--n{i}: {i}px; width: var(--n{i}); color: #{:06x}'>x</p>", i * 37))
        .collect();
    let nested = engine::parse(nested.as_bytes());
    let siblings = engine::parse(siblings.as_bytes());
    let inline = engine::parse(inline.as_bytes());
    let cases: Vec<(&str, &Document, String)> = vec![
        ("deep: descendant chain", &nested, "div ".repeat(40) + "p { color: red } " + &"div ".repeat(40) + ".none { color: red }"),
        ("deep: child chain", &nested, "div > ".repeat(40) + "p { color: red }"),
        ("deep: backtracking", &nested, ".a .a .a .a .a .a .a .a .a .a .a > .b > .a p { color: red }".repeat(50)),
        ("deep: :has", &nested, "div:has(.none) { color: red } div:has(> div > p) { top: 0 }".to_string()),
        ("deep: :not(:has)", &nested, ":not(:has(.none)) { color: red }".to_string()),
        ("deep: inherit and em", &nested, "div { font-size: 1.01em; width: 50%; --v: var(--v, 1px) 1px; margin: var(--v) }".to_string()),
        ("deep: nth", &nested, "div:nth-child(odd) div:nth-last-child(1) p { color: red }".to_string()),
        ("wide: nth-child", &siblings, "li:nth-child(odd) { color: red } li:nth-child(3n+1 of .a) { top: 0 }".to_string()),
        ("wide: nth-last-child", &siblings, "li:nth-last-child(odd) { color: red } li:nth-last-of-type(2) { top: 0 }".to_string()),
        ("wide: later sibling", &siblings, ".none ~ li { color: red } li ~ li ~ li ~ .z { top: 0 }".to_string()),
        ("wide: next sibling chain", &siblings, "li + ".repeat(60) + "li { color: red }"),
        ("wide: :has siblings", &siblings, "li:has(~ .none) { color: red } li:has(+ .z) { top: 0 } ul:has(.none) { left: 0 } li:has(~ .z) { right: 0 }".to_string()),
        ("wide: only/first/last of type", &siblings, "li:only-of-type, li:first-of-type, li:last-of-type { color: red }".to_string()),
        ("wide: :not(sibling list)", &siblings, "li:not(.none ~ li, .none + li) { color: red }".to_string()),
        ("wide: sibling chains", &siblings, "li ~ li + li ~ .none ~ li { color: red } .a ~ .a ~ .a ~ .a ~ .none + .z { top: 0 }".to_string()),
        ("wide: distinct inline styles", &inline, "p { height: var(--n5, 1px) }".to_string()),
    ];
    for (name, d, css) in &cases {
        timed(name, 30_000, || {
            run(d, css);
        });
    }
}
