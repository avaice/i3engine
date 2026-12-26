// CSS: セレクタ・カスケード・値の自作テスト

use engine::css::*;
use engine::{Document, NodeId, NodeKind, names};

fn doc(html: &str) -> Document {
    engine::parse(html.as_bytes())
}

// id 属性で要素を探す
fn by_id(d: &Document, id: &str) -> NodeId {
    d.descendants(d.root())
        .find(|&n| d.kind(n) == NodeKind::Element && d.attr(n, names::ID) == Some(id))
        .unwrap_or_else(|| panic!("no #{id}"))
}

fn compute(html: &str, css: &str) -> (Document, Styles) {
    let d = doc(html);
    let mut sheets = StyleSheets::with_ua();
    sheets.add(css, Origin::Author, None);
    let s = sheets.compute(&d, &Env::default(), &States::default());
    (d, s)
}

// セレクタに当てはまる要素の id の並び（継承しないプロパティがついたかで判定する）
fn matched(html: &str, selector: &str) -> Vec<String> {
    let d = doc(html);
    let mut sheets = StyleSheets::new();
    sheets.add(&format!("{selector} {{ width: 123px }}"), Origin::Author, None);
    let s = sheets.compute(&d, &Env::default(), &States::default());
    let mut out = Vec::new();
    for n in d.descendants(d.root()) {
        if d.kind(n) != NodeKind::Element {
            continue;
        }
        let Some(st) = s.get(n) else { continue };
        if st.size.width == Len::Px(123 * PX) {
            out.push(d.attr(n, names::ID).unwrap_or("?").to_string());
        }
    }
    out
}

const TREE: &str = r#"<!DOCTYPE html><html id=html><head id=head><title id=title>t</title></head><body id=body class="page dark">
<div id=a class="box first" data-x="hello world" lang="en-US"><p id=a1 class=p>one</p><p id=a2 class="p sel">two</p><span id=a3>three</span><p id=a4 class=p>four</p></div>
<div id=b class=box><ul id=u><li id=l1>1</li><li id=l2 class=x>2</li><li id=l3>3</li><li id=l4 class=x>4</li><li id=l5>5</li></ul></div>
<div id=c><a id=k1 href="https://example.com/a.pdf">x</a><a id=k2>y</a><input id=i1 type=checkbox checked><input id=i2 disabled><input id=i3 type=TEXT required><span id=e></span><span id=ne> </span></div>
<section id=s><h2 id=h>t</h2><div id=s1><div id=s2><em id=s3>deep</em></div></div></section>
</body></html>"#;

#[test]
fn selectors_basic() {
    let m = |s| matched(TREE, s);
    assert_eq!(m("#a2"), ["a2"]);
    assert_eq!(m(".sel"), ["a2"]);
    assert_eq!(m("p.p.sel"), ["a2"]);
    assert_eq!(m("span"), ["a3", "e", "ne"]);
    assert_eq!(m("SPAN#a3"), ["a3"]);
    assert_eq!(m("div > p"), ["a1", "a2", "a4"]);
    assert_eq!(m("#a p + p"), ["a2"]);
    assert_eq!(m("#a p ~ p"), ["a2", "a4"]);
    assert_eq!(m("span + p"), ["a4"]);
    assert_eq!(m("body em"), ["s3"]);
    assert_eq!(m("section > div em"), ["s3"]);
    assert_eq!(m("section > em"), Vec::<String>::new());
    assert_eq!(m("#s div > div > em"), ["s3"]);
    assert_eq!(m("div div em"), ["s3"]);
    assert_eq!(m("h2 ~ div em"), ["s3"]);
    assert_eq!(m("h2 + div > div"), ["s2"]);
    assert_eq!(m("*|em"), ["s3"]);
    assert_eq!(m("#nope, #a1"), ["a1"]);
}

#[test]
fn selectors_attributes() {
    let m = |s| matched(TREE, s);
    assert_eq!(m("[data-x]"), ["a"]);
    assert_eq!(m("[data-x='hello world']"), ["a"]);
    assert_eq!(m("[data-x~=world]"), ["a"]);
    assert_eq!(m("[data-x^=hell]"), ["a"]);
    assert_eq!(m("[data-x$=rld]"), ["a"]);
    assert_eq!(m("[data-x*='lo wo']"), ["a"]);
    assert_eq!(m("[data-x*='LO WO']"), Vec::<String>::new());
    assert_eq!(m("[data-x*='LO WO' i]"), ["a"]);
    assert_eq!(m("[lang|=en]"), ["a"]);
    assert_eq!(m("[href$='.pdf']"), ["k1"]);
    // type の値は HTML では大文字小文字を区別しない
    assert_eq!(m("[type=text]"), ["i3"]);
    assert_eq!(m("[type=text s]"), Vec::<String>::new());
    assert_eq!(m("[class~=first]"), ["a"]);
}

#[test]
fn selectors_pseudo_classes() {
    let m = |s| matched(TREE, s);
    assert_eq!(m(":root"), ["html"]);
    assert_eq!(m("li:first-child"), ["l1"]);
    assert_eq!(m("li:last-child"), ["l5"]);
    assert_eq!(m("li:nth-child(2n+1)"), ["l1", "l3", "l5"]);
    assert_eq!(m("li:nth-child(even)"), ["l2", "l4"]);
    assert_eq!(m("li:nth-child(-n+2)"), ["l1", "l2"]);
    assert_eq!(m("li:nth-last-child(2)"), ["l4"]);
    assert_eq!(m("li:nth-child(2 of .x)"), ["l4"]);
    assert_eq!(m("li:nth-last-child(1 of .x)"), ["l4"]);
    assert_eq!(m("#a :nth-of-type(2)"), ["a2"]);
    assert_eq!(m("#a :first-of-type"), ["a1", "a3"]);
    assert_eq!(m("#a :last-of-type"), ["a3", "a4"]);
    assert_eq!(m("#a :only-of-type"), ["a3"]);
    assert_eq!(m("h2:only-of-type"), ["h"]);
    assert_eq!(m("em:only-child"), ["s3"]);
    assert_eq!(m("span:empty"), ["e"]);
    assert_eq!(m(":link"), ["k1"]);
    assert_eq!(m("a:any-link"), ["k1"]);
    assert_eq!(m("a:visited"), Vec::<String>::new());
    assert_eq!(m(":checked"), ["i1"]);
    assert_eq!(m(":disabled"), ["i2"]);
    assert_eq!(m("input:enabled"), ["i1", "i3"]);
    assert_eq!(m(":required"), ["i3"]);
    assert_eq!(m("input:optional"), ["i1", "i2"]);
    assert_eq!(m("div:lang(en)"), ["a"]);
    assert_eq!(m("p:is(.sel, #a4)"), ["a2", "a4"]);
    assert_eq!(m("p:where(.sel)"), ["a2"]);
    assert_eq!(m("#a p:not(.sel)"), ["a1", "a4"]);
    assert_eq!(m("#a > :not(p)"), ["a3"]);
    assert_eq!(m("div:has(> span)"), ["a", "c"]);
    assert_eq!(m("div:has(em)"), ["s1", "s2"]);
    assert_eq!(m("p:has(+ span)"), ["a2"]);
    assert_eq!(m("p:has(~ span)"), ["a1", "a2"]);
    assert_eq!(m("div:not(:has(*))"), Vec::<String>::new());
    assert_eq!(m("div:is(:has(ul), :has(input))"), ["b", "c"]);
    // 解釈できないセレクタは規則ごと無効。:is() の中では、その 1 つだけ捨てる
    assert_eq!(m("p:unknown-thing, #a1"), Vec::<String>::new());
    assert_eq!(m("p:is(:unknown-thing, #a1)"), ["a1"]);
    assert_eq!(m("p::before"), Vec::<String>::new());
    assert_eq!(m("#a1::-webkit-scrollbar"), Vec::<String>::new());
}

#[test]
fn selectors_states() {
    let d = doc(TREE);
    let mut sheets = StyleSheets::new();
    sheets.add("div:hover { color: red } em:hover { color: blue } :focus { margin-left: 1px } div:focus-within { background-color: red } a:active { color: red }", Origin::Author, None);
    let c = sheets.cascade(&Env::default());
    let em = by_id(&d, "s3");
    let s = c.compute(&d, &States { hover: Some(em), focus: Some(em), ..States::default() });
    // ホバーは祖先にも及ぶ
    assert_eq!(s.get(by_id(&d, "s2")).unwrap().text.color, Color(0xFF0000FF));
    assert_eq!(s.get(em).unwrap().text.color, Color(0x0000FFFF));
    assert_eq!(s.get(em).unwrap().size.margin[3], Len::Px(PX));
    assert_eq!(s.get(by_id(&d, "s2")).unwrap().size.margin[3], Len::ZERO);
    assert_eq!(s.get(by_id(&d, "s1")).unwrap().border.background_color, Color(0xFF0000FF));
    assert_eq!(s.get(by_id(&d, "a")).unwrap().text.color, Color::BLACK);
    let s = c.compute(&d, &States::default());
    assert_eq!(s.get(em).unwrap().text.color, Color::BLACK);
}

#[test]
fn specificity_and_order() {
    let html = "<p id=x class='a b' style='margin-left: 5px'>t</p><p id=y class=a>u</p>";
    let (d, s) = compute(
        html,
        "p { color: red; margin-left: 1px; width: 10px !important }
         .a { color: green }
         .a.b { color: blue }
         #x { color: yellow; width: 20px }
         p#x { width: 30px }
         :where(#x) { color: black }
         .a { color: lime }
         p:is(#x, .zzz) { height: 7px }
         p:not(#nope) { height: 9px }",
    );
    let x = s.get(by_id(&d, "x")).unwrap();
    assert_eq!(x.text.color, Color(0xFFFF00FF));
    assert_eq!(x.size.width, Len::Px(10 * PX), "!important wins");
    assert_eq!(x.size.margin[3], Len::Px(5 * PX), "style attribute wins");
    assert_eq!(x.size.height, Len::Px(9 * PX), ":not(#id) and :is(#id) have ID specificity; later wins");
    let y = s.get(by_id(&d, "y")).unwrap();
    assert_eq!(y.text.color, Color(0x00FF00FF), "same specificity: later rule wins");
    assert_eq!(y.size.margin[3], Len::Px(PX));
}

#[test]
fn inheritance_and_keywords() {
    let (d, s) = compute(
        "<div id=p><span id=c>x</span><span id=i>y</span><span id=u>z</span><a id=r href=x>l</a></div>",
        "#p { color: red; border: 2px solid blue; font-size: 20px; margin-top: 3px }
         #c { }
         #i { border-top-width: inherit; border-top-style: inherit; color: initial; margin-top: inherit }
         #u { color: unset; margin-top: unset; display: unset }
         a { color: green; text-decoration: none; display: block }
         #r { color: revert; display: revert; text-decoration-line: revert }",
    );
    let p = s.get(by_id(&d, "p")).unwrap();
    assert_eq!(p.border.width, [2 * PX; 4]);
    assert_eq!(p.border.color[0], Color(0x0000FFFF));
    let c = s.get(by_id(&d, "c")).unwrap();
    assert_eq!(c.text.color, Color(0xFF0000FF));
    assert_eq!(c.text.font_size, 20 * PX);
    assert_eq!(c.border.width, [0; 4], "border is not inherited");
    let i = s.get(by_id(&d, "i")).unwrap();
    assert_eq!(i.border.width[0], 2 * PX);
    assert_eq!(i.border.style[0], LineStyle::Solid);
    assert_eq!(i.text.color, Color::BLACK);
    assert_eq!(i.size.margin[0], Len::Px(3 * PX));
    let u = s.get(by_id(&d, "u")).unwrap();
    assert_eq!(u.text.color, Color(0xFF0000FF));
    assert_eq!(u.size.margin[0], Len::ZERO);
    assert_eq!(u.boxs.display, Display::Inline);
    // revert は UA のスタイルに戻す
    let r = s.get(by_id(&d, "r")).unwrap();
    assert_eq!(r.text.color, Color(0x0000EEFF));
    assert_eq!(r.boxs.display, Display::Inline);
    assert_eq!(r.boxs.text_decoration_line, UNDERLINE);
}

#[test]
fn layers() {
    let (d, s) = compute(
        "<p id=x class=c>t</p>",
        "@layer base, theme;
         @layer theme { p { color: blue; width: 1px; height: 1px !important } }
         @layer base { #x.c { color: red; width: 2px; height: 2px !important; margin-top: revert-layer } }
         @layer theme { p { margin-top: 4px } }
         p { margin-left: 1px }
         @layer theme { p { margin-left: 9px } }
         @layer base.sub { p { padding-top: 5px } }
         @layer base { p { padding-top: 6px } }
         @layer { p { padding-left: 1px } }
         @layer base { p { padding-left: 2px } }",
    );
    let x = s.get(by_id(&d, "x")).unwrap();
    assert_eq!(x.text.color, Color(0x0000FFFF), "later layer beats specificity");
    assert_eq!(x.size.width, Len::Px(PX));
    assert_eq!(x.size.height, Len::Px(2 * PX), "!important: earlier layer wins");
    assert_eq!(x.size.margin[0], Len::Px(4 * PX));
    assert_eq!(x.size.margin[3], Len::Px(PX), "unlayered beats layered");
    assert_eq!(x.size.padding[0], Len::Px(6 * PX), "a layer's own rules beat its sublayers");
    assert_eq!(x.size.padding[3], Len::Px(PX), "anonymous layer declared after base");
}

#[test]
fn inline_cascade_mixed_winners() {
    let (d, s) = compute(
        "<div style='direction: rtl'><p id=x style='--w: 19px; width: var(--w); margin-right: 4px; margin-inline-start: 13px; color: green !important; padding-top: revert-layer'>x</p></div>",
        "@layer base { p { padding-top: 7px } } p { width: 2px; color: blue !important; padding-top: 9px }",
    );
    let x = s.get(by_id(&d, "x")).unwrap();
    assert_eq!(x.size.width, Len::Px(19 * PX));
    assert_eq!(x.size.margin[1], Len::Px(13 * PX));
    assert_eq!(x.size.margin[3], Len::ZERO);
    assert_eq!(x.size.padding[0], Len::Px(7 * PX));
    assert_eq!(x.text.color, Color(0x008000FF));
}

#[test]
fn custom_properties() {
    let (d, s) = compute(
        "<div id=a><p id=b>t</p><p id=c style='--w: 7px'>u</p><p id=e>v</p></div>",
        ":root { --main: #f00; --gap: 4px; --w: 10px; --loop1: var(--loop2); --loop2: var(--loop1); --chain: var(--gap) }
         #a { color: var(--main); padding: var(--gap) calc(var(--gap) * 2); --w: 20px; --local: var(--undefined, 3px) }
         p { width: var(--w); margin-left: var(--undefined, 5px); margin-right: var(--chain);
             margin-top: var(--loop1, 9px); height: var(--nope); border-top: var(--gap) solid var(--main);
             min-width: var(--local) }
         #e { width: var(--w,); color: var(--main, blue) }",
    );
    let a = s.get(by_id(&d, "a")).unwrap();
    assert_eq!(a.text.color, Color(0xFF0000FF));
    assert_eq!(a.size.padding, [Len::Px(4 * PX), Len::Px(8 * PX), Len::Px(4 * PX), Len::Px(8 * PX)]);
    let b = s.get(by_id(&d, "b")).unwrap();
    assert_eq!(b.size.width, Len::Px(20 * PX), "inherited custom property");
    assert_eq!(b.size.margin[3], Len::Px(5 * PX), "fallback");
    assert_eq!(b.size.margin[1], Len::Px(4 * PX), "custom property referring to another");
    assert_eq!(b.size.margin[0], Len::Px(9 * PX), "a cycle makes the property invalid; fallback is used");
    assert_eq!(b.size.height, Len::Auto, "invalid at computed-value time");
    assert_eq!(b.border.width[0], 4 * PX);
    assert_eq!(b.border.color[0], Color(0xFF0000FF));
    assert_eq!(b.size.min_width, Len::Px(3 * PX));
    assert_eq!(s.get(by_id(&d, "c")).unwrap().size.width, Len::Px(7 * PX), "style attribute");
    assert_eq!(s.get(by_id(&d, "e")).unwrap().text.color, Color(0xFF0000FF));
}

#[test]
fn media_and_supports() {
    let css = "p { width: 1px }
        @media (min-width: 600px) { p { width: 2px } }
        @media screen and (max-width: 500px) { p { width: 3px } }
        @media print { p { width: 4px } }
        @media (prefers-color-scheme: dark) { p { color: white } }
        @media (400px <= width < 800px) and (orientation: landscape) { p { height: 5px } }
        @media not all and (min-width: 600px) { p { margin-top: 6px } }
        @media (min-resolution: 2dppx), (aspect-ratio > 3/1) { p { margin-left: 7px } }
        @supports (display: grid) and (not (display: nonsense)) { p { padding-top: 8px } }
        @supports (frobnicate: 1) or (selector(:has(a))) { p { padding-left: 9px } }
        @supports (display: nonsense) { p { padding-left: 1px } }
        @supports selector(:frob) { p { padding-top: 1px } }
        @media (scripting) { p { margin-right: 10px } }
        @media (scripting: none) { p { padding-right: 11px } }
        @media (unknown-feature: 1) { p { padding-top: 2px } }";
    let d = doc("<p id=x>t</p>");
    let mut sheets = StyleSheets::with_ua();
    sheets.add(css, Origin::Author, None);
    sheets.add("p { margin-bottom: 3px }", Origin::Author, Some("(max-width: 500px)"));
    let x = by_id(&d, "x");
    let wide = sheets.compute(&d, &Env { width: 700, height: 500, ..Env::default() }, &States::default());
    let w = wide.get(x).unwrap();
    assert_eq!(w.size.width, Len::Px(2 * PX));
    assert_eq!(w.size.height, Len::Px(5 * PX));
    assert_eq!(w.text.color, Color::BLACK);
    assert_eq!(w.size.margin[0], Len::Px(16 * PX));
    assert_eq!(w.size.margin[3], Len::ZERO);
    assert_eq!(w.size.padding[0], Len::Px(8 * PX));
    assert_eq!(w.size.padding[3], Len::Px(9 * PX));
    assert_eq!(w.size.margin[2], Len::Px(16 * PX));
    assert_eq!((w.size.margin[1], w.size.padding[1]), (Len::Px(10 * PX), Len::ZERO));
    let narrow = sheets.compute(
        &d,
        &Env { width: 480, height: 800, scale: 128, dark: true, scripting: false, ..Env::default() },
        &States::default(),
    );
    let n = narrow.get(x).unwrap();
    assert_eq!((n.size.margin[1], n.size.padding[1]), (Len::ZERO, Len::Px(11 * PX)));
    assert_eq!(n.size.width, Len::Px(3 * PX));
    assert_eq!(n.size.height, Len::Auto);
    assert_eq!(n.text.color, Color::WHITE);
    assert_eq!(n.size.margin[0], Len::Px(6 * PX));
    assert_eq!(n.size.margin[3], Len::Px(7 * PX));
    assert_eq!(n.size.margin[2], Len::Px(3 * PX));
}

#[test]
fn nesting() {
    let (d, s) = compute(
        "<div id=a class=card><p id=b class=title>t</p><p id=c>u</p></div><p id=d class=title>v</p>",
        ".card { color: red;
            .title { width: 1px }
            & > p { height: 2px }
            > .title { margin-top: 3px }
            &.card { margin-left: 4px }
            p + & { margin-left: 99px }
            @media (min-width: 1px) { padding-top: 5px; .title { padding-left: 6px } }
            margin-right: 7px;
            :is(p, &) { padding-bottom: 8px }
         }
         .title { & { min-width: 9px } }",
    );
    let a = s.get(by_id(&d, "a")).unwrap();
    assert_eq!(a.text.color, Color(0xFF0000FF));
    assert_eq!(a.size.margin[3], Len::Px(4 * PX));
    assert_eq!(a.size.padding[0], Len::Px(5 * PX));
    assert_eq!(a.size.margin[1], Len::Px(7 * PX));
    let b = s.get(by_id(&d, "b")).unwrap();
    assert_eq!(b.size.width, Len::Px(PX));
    assert_eq!(b.size.height, Len::Px(2 * PX));
    assert_eq!(b.size.margin[0], Len::Px(3 * PX));
    assert_eq!(b.size.padding[3], Len::Px(6 * PX));
    assert_eq!(b.size.padding[2], Len::Px(8 * PX));
    assert_eq!(b.size.min_width, Len::Px(9 * PX));
    assert_eq!(s.get(by_id(&d, "c")).unwrap().size.height, Len::Px(2 * PX));
    let dd = s.get(by_id(&d, "d")).unwrap();
    assert_eq!(dd.size.width, Len::Auto);
    // & を中に含むセレクタの前には、& を補わない
    assert_eq!(dd.size.padding[2], Len::Px(8 * PX));
}

#[test]
fn values_lengths() {
    let d = doc("<div id=p><p id=x>t</p></div>");
    let mut sheets = StyleSheets::with_ua();
    sheets.add(
        "html { font-size: 10px } #p { font-size: 2em }
         #x { font-size: 150%; width: 2em; height: 3rem; margin: 1in 12pt 2.54cm 1pc; padding: 10vw 5vh 1vmin 1vmax;
              min-width: calc(100% - 2em); max-width: calc(10px + 2 * 5px); min-height: min(10px, 2em);
              max-height: clamp(1px, 50%, 3em); top: max(10%, 20px); left: calc(1em + 10% / 2);
              text-indent: -0.5em; letter-spacing: .1em; line-height: 1.5; border-radius: 50% 4px / 2px;
              border-width: thin medium thick 0; border-style: solid; opacity: 50%; z-index: -3;
              flex: 2 1 10px; order: 4; aspect-ratio: 16 / 9; gap: 4px 8px }",
        Origin::Author,
        None,
    );
    let s = sheets.compute(&d, &Env { width: 1000, height: 500, ..Env::default() }, &States::default());
    let x = s.get(by_id(&d, "x")).unwrap();
    assert_eq!(x.text.font_size, 30 * PX);
    assert_eq!(x.size.width, Len::Px(60 * PX));
    assert_eq!(x.size.height, Len::Px(30 * PX));
    assert_eq!(x.size.margin, [Len::Px(96 * PX), Len::Px(16 * PX), Len::Px(96 * PX), Len::Px(16 * PX)]);
    assert_eq!(x.size.padding, [Len::Px(100 * PX), Len::Px(25 * PX), Len::Px(5 * PX), Len::Px(10 * PX)]);
    assert_eq!(s.resolve(x.size.min_width, 200 * PX), Some(140 * PX));
    assert_eq!(x.size.max_width, Len::Px(20 * PX));
    assert_eq!(x.size.min_height, Len::Px(10 * PX));
    assert_eq!(s.resolve(x.size.max_height, 100 * PX), Some(50 * PX));
    assert_eq!(s.resolve(x.size.max_height, 1000 * PX), Some(90 * PX));
    assert_eq!(s.resolve(x.size.inset[0], 100 * PX), Some(20 * PX));
    assert_eq!(s.resolve(x.size.inset[0], 1000 * PX), Some(100 * PX));
    assert_eq!(s.resolve(x.size.inset[3], 200 * PX), Some(40 * PX));
    assert_eq!(x.text.text_indent, Len::Px(-15 * PX));
    assert_eq!(x.text.letter_spacing, 3 * PX);
    assert_eq!(x.text.line_height, LineHeight::Number(ONE * 3 / 2));
    assert_eq!(x.border.radius[0], [Len::Percent(50 * ONE), Len::Px(2 * PX)]);
    assert_eq!(x.border.radius[1], [Len::Px(4 * PX), Len::Px(2 * PX)]);
    assert_eq!(x.border.width, [PX, 3 * PX, 5 * PX, 0]);
    assert_eq!(x.boxs.opacity, ONE / 2);
    assert_eq!(x.boxs.z_index, Some(-3));
    assert_eq!((x.flex.grow, x.flex.shrink, x.flex.basis), (2 * ONE, ONE, Len::Px(10 * PX)));
    assert_eq!(x.flex.order, 4);
    assert_eq!(x.boxs.aspect_ratio, AspectRatio { auto: false, ratio: Some((16 * ONE, 9 * ONE)) });
    assert_eq!((x.flex.row_gap, x.flex.column_gap), (Len::Px(4 * PX), Len::Px(8 * PX)));
}

fn color_of(css_value: &str) -> Option<Color> {
    let (d, s) = compute("<p id=x>t</p>", &format!("#x {{ color: rgb(9, 9, 9); color: {css_value} }}"));
    let c = s.get(by_id(&d, "x")).unwrap().text.color;
    (c != Color(0x090909FF)).then_some(c)
}

#[test]
fn values_colors() {
    assert_eq!(color_of("red"), Some(Color(0xFF0000FF)));
    assert_eq!(color_of("RebeccaPurple"), Some(Color(0x663399FF)));
    assert_eq!(color_of("#abc"), Some(Color(0xAABBCCFF)));
    assert_eq!(color_of("#abcd"), Some(Color(0xAABBCCDD)));
    assert_eq!(color_of("#A1B2C3"), Some(Color(0xA1B2C3FF)));
    assert_eq!(color_of("#a1b2c380"), Some(Color(0xA1B2C380)));
    assert_eq!(color_of("rgb(255, 128, 0)"), Some(Color(0xFF8000FF)));
    assert_eq!(color_of("rgba(255, 128, 0, 0.5)"), Some(Color(0xFF800080)));
    assert_eq!(color_of("rgb(100% 50% 0% / 50%)"), Some(Color(0xFF800080)));
    assert_eq!(color_of("rgb(300 -5 0)"), Some(Color(0xFF0000FF)));
    assert_eq!(color_of("hsl(120, 100%, 50%)"), Some(Color(0x00FF00FF)));
    assert_eq!(color_of("hsl(240deg 100% 50% / 0.2)"), Some(Color(0x0000FF33)));
    assert_eq!(color_of("hsl(0.5turn 100% 25%)"), Some(Color(0x008080FF)));
    assert_eq!(color_of("hwb(0 0% 0%)"), Some(Color(0xFF0000FF)));
    assert_eq!(color_of("hwb(0 50% 50%)"), Some(Color(0x808080FF)));
    assert_eq!(color_of("transparent"), Some(Color(0)));
    assert_eq!(color_of("rgb(calc(100 + 55), 0, 0)"), Some(Color(0x9B0000FF)));
    assert_eq!(color_of("#abcde"), None);
    assert_eq!(color_of("rgb(1, 2)"), None);
    assert_eq!(color_of("rgb(1 2, 3)"), None);
    assert_eq!(color_of("notacolor"), None);
    // currentcolor は、その要素の color
    let (d, s) = compute(
        "<p id=x>t</p>",
        "#x { color: #123456; border: 1px solid; background-color: currentColor; text-decoration: underline }",
    );
    let x = s.get(by_id(&d, "x")).unwrap();
    assert_eq!(x.border.color[2], Color(0x123456FF));
    assert_eq!(x.border.background_color, Color(0x123456FF));
    assert_eq!(x.boxs.text_decoration_color, Color(0x123456FF));
}

#[test]
fn shorthands() {
    let (d, s) = compute(
        "<p id=x>t</p><p id=y>u</p><p id=z>v</p>",
        "#x { margin: 1px 2px 3px; padding: 4px 5px; border: dashed red; border-left: 2px dotted;
              background: url(a.png) no-repeat #00f; font: italic bold 12px/2 'Helvetica Neue', Arial, sans-serif;
              overflow: hidden auto; list-style: square inside; text-decoration: underline wavy blue;
              flex-flow: column wrap; place-items: center start; inset: 1px 2px; border-spacing: 3px 4px }
         #y { font: 14px serif; flex: 1; border-radius: 1px 2px 3px 4px; background: none; margin-inline: 3px 4px;
              padding-block: 5px; border-block: 6px solid green; inline-size: 50px; flex: none }
         #z { flex: auto; font: bold; margin: 1px 2px 3px 4px 5px; border: 1px 2px solid; padding: -1px; width: red;
              grid-area: 1 / 2 / span 3 / foo }",
    );
    let x = s.get(by_id(&d, "x")).unwrap();
    assert_eq!(x.size.margin, [Len::Px(PX), Len::Px(2 * PX), Len::Px(3 * PX), Len::Px(2 * PX)]);
    assert_eq!(x.size.padding, [Len::Px(4 * PX), Len::Px(5 * PX), Len::Px(4 * PX), Len::Px(5 * PX)]);
    assert_eq!(x.border.style, [LineStyle::Dashed, LineStyle::Dashed, LineStyle::Dashed, LineStyle::Dotted]);
    assert_eq!(x.border.width, [3 * PX, 3 * PX, 3 * PX, 2 * PX]);
    assert_eq!(x.border.color[0], Color(0xFF0000FF));
    assert_eq!(x.border.color[3], Color::BLACK, "border-left resets the color to currentcolor");
    assert_eq!(x.border.background_color, Color(0x0000FFFF));
    assert_eq!((x.text.font_style, x.text.font_weight, x.text.font_size), (FontStyle::Italic, 700, 12 * PX));
    assert_eq!(x.text.line_height, LineHeight::Number(2 * ONE));
    let fam = s.font_family(x.text.font_family);
    assert_eq!(fam.len(), 3);
    assert!(matches!(fam[0], Family::Named(id) if s.string(id) == "Helvetica Neue"));
    assert!(matches!(fam[1], Family::Named(id) if s.string(id) == "Arial"));
    assert_eq!(fam[2], Family::SansSerif);
    assert_eq!((x.boxs.overflow_x, x.boxs.overflow_y), (Overflow::Hidden, Overflow::Auto));
    assert_eq!(
        (x.text.list_style_type, x.text.list_style_position),
        (ListStyleType::Square, ListStylePosition::Inside)
    );
    assert_eq!(x.boxs.text_decoration_line, UNDERLINE);
    assert_eq!(x.boxs.text_decoration_style, TextDecorationStyle::Wavy);
    assert_eq!(x.boxs.text_decoration_color, Color(0x0000FFFF));
    assert_eq!((x.flex.direction, x.flex.wrap), (FlexDirection::Column, FlexWrap::Wrap));
    assert_eq!((x.flex.align_items, x.flex.justify_items), (Align::Center, Align::Start));
    assert_eq!(x.size.inset, [Len::Px(PX), Len::Px(2 * PX), Len::Px(PX), Len::Px(2 * PX)]);
    assert_eq!(x.text.border_spacing, [3 * PX, 4 * PX]);
    let y = s.get(by_id(&d, "y")).unwrap();
    assert_eq!((y.text.font_size, y.text.font_weight, y.text.line_height), (14 * PX, 400, LineHeight::Normal));
    assert_eq!((y.flex.grow, y.flex.shrink, y.flex.basis), (0, 0, Len::Auto), "flex: none after flex: 1");
    assert_eq!(y.border.radius[2], [Len::Px(3 * PX), Len::Px(3 * PX)]);
    assert_eq!(y.border.background_color, Color::TRANSPARENT);
    assert_eq!((y.size.margin[3], y.size.margin[1]), (Len::Px(3 * PX), Len::Px(4 * PX)));
    assert_eq!((y.size.padding[0], y.size.padding[2]), (Len::Px(5 * PX), Len::Px(5 * PX)));
    assert_eq!(y.border.width, [6 * PX, 0, 6 * PX, 0]);
    assert_eq!(y.size.width, Len::Px(50 * PX));
    // 書式に合わない宣言は捨てる
    let z = s.get(by_id(&d, "z")).unwrap();
    assert_eq!((z.flex.grow, z.flex.shrink, z.flex.basis), (ONE, ONE, Len::Auto));
    assert_eq!(z.text.font_weight, 400);
    assert_eq!(z.size.margin[3], Len::ZERO);
    assert_eq!(z.border.width, [0; 4]);
    assert_eq!(z.size.padding[0], Len::ZERO);
    assert_eq!(z.size.width, Len::Auto);
    assert_eq!(z.grid.row_start, GridLine::Line(1, u32::MAX));
    assert_eq!(z.grid.column_start, GridLine::Line(2, u32::MAX));
    assert_eq!(z.grid.row_end, GridLine::Span(3, u32::MAX));
    assert!(matches!(z.grid.column_end, GridLine::Named(n) if s.string(n) == "foo"));
}

#[test]
fn grid() {
    let (d, s) = compute(
        "<div id=g><p id=i>t</p></div><div id=h></div>",
        "#g { display: grid; grid-template-columns: [full-start] 100px repeat(2, 1fr [mid]) minmax(10px, auto) fit-content(50%) [full-end];
              grid-template-rows: repeat(auto-fill, minmax(2em, 1fr)); grid-auto-rows: min-content 20px;
              grid-auto-flow: column dense;
              grid-template-areas: 'head head' 'side main' '. main'; gap: 1em }
         #i { grid-column: 2 / span 2; grid-row: head; grid-column-end: -1 }
         #h { grid: 'a b' 10px 'c d' / 1fr 2fr; grid-template-columns: subgrid }",
    );
    let g = s.get(by_id(&d, "g")).unwrap();
    assert_eq!(g.boxs.display, Display::Grid);
    let cols = s.tracks(g.grid.template_columns);
    let fr = |n| Track::Size(TrackSize { min: Breadth::Auto, max: Breadth::Fr(n * ONE) });
    assert_eq!(cols.len(), 8);
    assert!(matches!(cols[0], Track::LineName(n) if s.string(n) == "full-start"));
    assert_eq!(
        cols[1],
        Track::Size(TrackSize { min: Breadth::Length(Len::Px(100 * PX)), max: Breadth::Length(Len::Px(100 * PX)) })
    );
    assert_eq!(cols[2], Track::Repeat(RepeatCount::Count(2), 2));
    assert_eq!(cols[3], fr(1));
    assert!(matches!(cols[4], Track::LineName(n) if s.string(n) == "mid"));
    assert_eq!(cols[5], Track::Size(TrackSize { min: Breadth::Length(Len::Px(10 * PX)), max: Breadth::Auto }));
    assert_eq!(
        cols[6],
        Track::Size(TrackSize { min: Breadth::Auto, max: Breadth::FitContent(Len::Percent(50 * ONE)) })
    );
    let rows = s.tracks(g.grid.template_rows);
    assert_eq!(rows[0], Track::Repeat(RepeatCount::AutoFill, 1));
    assert_eq!(rows[1], Track::Size(TrackSize { min: Breadth::Length(Len::Px(32 * PX)), max: Breadth::Fr(ONE) }));
    assert_eq!(s.tracks(g.grid.auto_rows).len(), 2);
    assert_eq!(g.grid.auto_flow, GridAutoFlow::ColumnDense);
    let areas = s.areas(g.grid.template_areas);
    assert_eq!((areas[0].rows, areas[0].columns), ((0, 3), (0, 2)));
    let area = |name: &str| *areas.iter().skip(1).find(|a| s.string(a.name) == name).unwrap();
    assert_eq!((area("head").rows, area("head").columns), ((0, 1), (0, 2)));
    assert_eq!((area("main").rows, area("main").columns), ((1, 3), (1, 2)));
    assert_eq!(g.flex.row_gap, Len::Px(16 * PX));
    let i = s.get(by_id(&d, "i")).unwrap();
    assert_eq!(i.boxs.display, Display::Block, "grid items are blockified");
    assert_eq!(i.grid.column_start, GridLine::Line(2, u32::MAX));
    assert_eq!(i.grid.column_end, GridLine::Line(-1, u32::MAX));
    assert!(matches!((i.grid.row_start, i.grid.row_end), (GridLine::Named(a), GridLine::Named(b)) if a == b));
    let h = s.get(by_id(&d, "h")).unwrap();
    assert_eq!(s.areas(h.grid.template_areas).len(), 5);
    assert_eq!(s.tracks(h.grid.template_rows).len(), 2);
    assert_eq!(s.tracks(h.grid.template_columns).first(), Some(&engine::css::Track::Subgrid));
}

#[test]
fn ua_stylesheet_and_hints() {
    let (d, s) = compute(
        "<h1 id=h>t</h1><ul id=u><li id=l>x<ul id=u2><li>y</li></ul></li></ul><p id=p hidden>z</p>
         <table id=t width=50% bgcolor=#ff0000 border=2><tr><td id=td align=center valign=top width=40>c</td></tr></table>
         <b id=b>b</b><pre id=pre>p</pre><a id=a href=x>l</a><font id=f color=green size=5>f</font>
         <div id=flex style='display:flex'><span id=fi>i</span></div><span id=abs style='position:absolute; float:left'>a</span>
         <q id=q>quote</q><template><p id=tp>in template</p></template><script id=sc>x</script>",
        "",
    );
    let h = s.get(by_id(&d, "h")).unwrap();
    assert_eq!((h.boxs.display, h.text.font_size, h.text.font_weight), (Display::Block, 32 * PX, 700));
    assert_eq!(h.size.margin[0], Len::Px(2144 * PX / 100));
    let u = s.get(by_id(&d, "u")).unwrap();
    assert_eq!((u.size.padding[3], u.text.list_style_type), (Len::Px(40 * PX), ListStyleType::Disc));
    assert_eq!(s.get(by_id(&d, "l")).unwrap().boxs.display, Display::ListItem);
    let u2 = s.get(by_id(&d, "u2")).unwrap();
    assert_eq!((u2.size.margin[0], u2.text.list_style_type), (Len::ZERO, ListStyleType::Circle));
    assert_eq!(s.get(by_id(&d, "p")).unwrap().boxs.display, Display::None);
    let t = s.get(by_id(&d, "t")).unwrap();
    assert_eq!((t.boxs.display, t.size.width), (Display::Table, Len::Percent(50 * ONE)));
    assert_eq!(t.border.background_color, Color(0xFF0000FF));
    assert_eq!((t.border.width[0], t.border.style[0]), (2 * PX, LineStyle::Outset));
    let td = s.get(by_id(&d, "td")).unwrap();
    assert_eq!(
        (td.boxs.display, td.text.text_align, td.boxs.vertical_align),
        (Display::TableCell, TextAlign::WebkitCenter, VerticalAlign::Top)
    );
    assert_eq!((td.size.width, td.size.padding[0]), (Len::Px(40 * PX), Len::Px(PX)));
    assert_eq!(s.get(by_id(&d, "b")).unwrap().text.font_weight, 700);
    let pre = s.get(by_id(&d, "pre")).unwrap();
    assert_eq!((pre.text.white_space_collapse, pre.text.text_wrap_mode), (WhiteSpaceCollapse::Preserve, TextWrapMode::Nowrap));
    assert_eq!(s.font_family(pre.text.font_family), [Family::Monospace]);
    let a = s.get(by_id(&d, "a")).unwrap();
    assert_eq!(
        (a.text.color, a.boxs.text_decoration_line, a.text.cursor),
        (Color(0x0000EEFF), UNDERLINE, Cursor::Pointer)
    );
    let f = s.get(by_id(&d, "f")).unwrap();
    assert_eq!((f.text.color, f.text.font_size), (Color(0x008000FF), 24 * PX));
    assert_eq!(s.get(by_id(&d, "fi")).unwrap().boxs.display, Display::Block, "flex items are blockified");
    let abs = s.get(by_id(&d, "abs")).unwrap();
    assert_eq!((abs.boxs.display, abs.boxs.float), (Display::Block, Float::None));
    let q = by_id(&d, "q");
    let before = s.pseudo(q, Pseudo::Before).unwrap();
    assert_eq!(s.content(before.boxs.content), [ContentItem::OpenQuote]);
    assert_eq!(s.content(s.pseudo(q, Pseudo::After).unwrap().boxs.content), [ContentItem::CloseQuote]);
    assert!(s.pseudo(by_id(&d, "b"), Pseudo::Before).is_none());
    // display: none の中と template の中は計算しない
    assert!(s.get(by_id(&d, "sc")).is_some());
    let root = d.descendants(d.root()).find(|&n| d.is_html(n, names::HTML)).unwrap();
    assert_eq!(s.get(root).unwrap().boxs.display, Display::Block);
}

#[test]
fn pseudo_elements_and_content() {
    let (d, s) = compute(
        "<p id=x class=note data-label=L>t</p><p id=y>u</p>",
        ".note::before { content: 'Note: ' attr(data-label) open-quote; color: red; display: inline-block }
         .note:after { content: \"\\201C\" }
         p::after { color: blue }
         #y::before { content: none }
         p::marker { color: green } p::first-line { color: green } p::selection { color: green }",
    );
    let x = by_id(&d, "x");
    let b = s.pseudo(x, Pseudo::Before).unwrap();
    let items = s.content(b.boxs.content);
    assert_eq!(items.len(), 3);
    assert!(matches!(items[0], ContentItem::Text(t) if s.string(t) == "Note: "));
    assert!(matches!(items[1], ContentItem::Attr(t, None) if s.string(t) == "data-label"));
    assert_eq!(items[2], ContentItem::OpenQuote);
    assert_eq!((b.text.color, b.boxs.display), (Color(0xFF0000FF), Display::InlineBlock));
    let a = s.pseudo(x, Pseudo::After).unwrap();
    assert!(matches!(s.content(a.boxs.content)[0], ContentItem::Text(t) if s.string(t) == "\u{201C}"));
    assert_eq!(a.text.color, Color(0x0000FFFF));
    let y = by_id(&d, "y");
    assert!(s.pseudo(y, Pseudo::Before).is_none());
    assert!(s.pseudo(y, Pseudo::After).is_none(), "no content");
    assert_eq!(s.get(x).unwrap().text.color, Color::BLACK);
}

#[test]
fn imports_and_sources() {
    let d = doc("<html><head><link rel='stylesheet' href='a.css' media='screen'><link rel='alternate stylesheet' href='b.css'>
        <link rel=icon href=i.png><style>p { color: red }</style><style type='text/x-other'>p { color: blue }</style></head>
        <body><p id=x>t</p><style media=print>p { color: green }</style></body></html>");
    let src = style_sources(&d);
    assert_eq!(src.len(), 3);
    assert!(matches!(src[0], StyleSource::Link { href: "a.css", media: Some("screen"), .. }));
    let StyleSource::Inline { node, media: None } = src[1] else { panic!() };
    assert_eq!(style_text(&d, node), "p { color: red }");
    assert!(matches!(src[2], StyleSource::Inline { media: Some("print"), .. }));

    let mut sheets = StyleSheets::with_ua();
    sheets.add(
        "@charset 'utf-8'; @layer base; @import url(one.css) layer(base); @import 'two.css' screen and (min-width: 5000px);
         @import url(\"three.css\") supports(display: grid); @import 'four.css' supports(display: frob);
         p { width: 1px } @import 'late.css';",
        Origin::Author,
        None,
    );
    let urls: Vec<String> = sheets.imports().map(|i| i.url.to_string()).collect();
    assert_eq!(urls, ["one.css", "two.css", "three.css", "four.css"], "@import after other rules is ignored");
    let ids: Vec<ImportId> = sheets.imports().map(|i| i.id).collect();
    sheets.add_import(ids[0], "@import 'nested.css'; p { width: 9px; height: 2px }");
    sheets.add_import(ids[1], "p { margin-top: 3px }");
    sheets.add_import(ids[2], "p { margin-left: 4px; width: 5px }");
    sheets.add_import(ids[3], "p { margin-right: 6px }");
    assert_eq!(sheets.imports().count(), 5);
    assert!(sheets.imports().any(|i| i.url == "nested.css" && !i.loaded));
    let s = sheets.compute(&d, &Env::default(), &States::default());
    let x = s.get(by_id(&d, "x")).unwrap();
    assert_eq!(x.size.width, Len::Px(PX), "the importing sheet's rule comes after imported ones");
    assert_eq!(x.size.height, Len::Px(2 * PX));
    assert_eq!(x.size.margin[0], Len::Px(16 * PX), "import media does not match");
    assert_eq!(x.size.margin[3], Len::Px(4 * PX));
    assert_eq!(x.size.margin[1], Len::ZERO, "import supports() is false");
}

#[test]
fn at_rules_and_recovery() {
    let mut sheets = StyleSheets::new();
    sheets.add(
        "@font-face { font-family: 'My Font'; src: url(a.woff2) format('woff2'); font-weight: 400 700 }
         @keyframes spin { from { transform: none } to { transform: rotate(1turn) } }
         @page :first { margin: 1in } @property --x { syntax: '<length>'; inherits: false; initial-value: 0px }
         @container (min-width: 1px) { p { color: red } } @unknown foo { p { color: red } } @unknown2;
         p { color: blue; transition: all 1s; transform: none; colr: red; color: frob; width: 10 }
         p { color: green !important; ;; } }} q { color: red }
         p { width: 5px",
        Origin::Author,
        None,
    );
    let faces: Vec<Vec<(String, String)>> =
        sheets.font_faces().map(|f| f.map(|d| (d.name.to_string(), d.value.to_string())).collect()).collect();
    assert_eq!(faces.len(), 1);
    assert_eq!(faces[0][0], ("font-family".to_string(), "'My Font'".to_string()));
    assert_eq!(faces[0][1].1, "url(a.woff2) format('woff2')");
    assert_eq!(sheets.keyframes().collect::<Vec<_>>(), ["spin"]);
    let u = sheets.unsupported();
    assert_eq!(u.properties.get("transition"), None);
    assert_eq!(u.properties.get("colr"), Some(&1));
    assert_eq!(u.values.get("color"), Some(&1));
    assert_eq!(u.values.get("width"), Some(&1));
    let (skipped, _) = sheets.skipped();
    assert_eq!(skipped.get("container"), None);
    assert_eq!(skipped.get("page"), Some(&1));
    assert_eq!(skipped.get("unknown"), Some(&1));
    let d = doc("<p id=x>t</p><q id=q>u</q>");
    let s = sheets.compute(&d, &Env::default(), &States::default());
    let x = s.get(by_id(&d, "x")).unwrap();
    assert_eq!(x.text.color, Color(0x008000FF));
    assert_eq!(x.size.width, Len::Px(5 * PX), "unclosed block at the end still counts");
    assert_eq!(s.get(by_id(&d, "q")).unwrap().text.color, Color::BLACK, "the stray brace swallowed the q rule");
}

#[test]
fn sharing_gives_same_results() {
    // 兄弟との共有や結果の使い回しがあっても、1 つずつ計算したのと同じになること
    let mut html = String::from("<ul id=u>");
    for i in 0..40 {
        html.push_str(&format!("<li{}>item <b>x</b><i class=k>y</i></li>", if i % 7 == 0 { " class=s" } else { "" }));
    }
    html.push_str("</ul>");
    let css = "li { color: red } li:nth-child(3n) { color: blue } li.s { margin-left: 2px } li:first-child b { color: green }
               li + li i { font-size: 10px } .k { font-style: normal } li:last-child { padding-top: 3px } b { font-weight: 400 }";
    let (d, s) = compute(&html, css);
    let u = by_id(&d, "u");
    let lis: Vec<NodeId> = d.children(u).collect();
    assert_eq!(lis.len(), 40);
    for (i, &li) in lis.iter().enumerate() {
        let st = s.get(li).unwrap();
        let n = i + 1;
        assert_eq!(st.text.color, if n % 3 == 0 { Color(0x0000FFFF) } else { Color(0xFF0000FF) }, "li {n}");
        assert_eq!(st.size.margin[3], if i % 7 == 0 { Len::Px(2 * PX) } else { Len::ZERO }, "li {n}");
        assert_eq!(st.size.padding[0], if n == 40 { Len::Px(3 * PX) } else { Len::ZERO }, "li {n}");
        let kids: Vec<NodeId> = d.children(li).filter(|&c| d.kind(c) == NodeKind::Element).collect();
        let b = s.get(kids[0]).unwrap();
        assert_eq!(b.text.color, if n == 1 { Color(0x008000FF) } else { st.text.color }, "b in li {n}");
        assert_eq!(b.text.font_weight, 400);
        let it = s.get(kids[1]).unwrap();
        assert_eq!(it.text.font_size, if n == 1 { 16 * PX } else { 10 * PX }, "i in li {n}");
        assert_eq!(it.text.font_style, FontStyle::Normal);
    }
    let st = s.stats();
    assert!(st.shared + st.reused > 60, "{st:?}");
}

// 乱数（xorshift）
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
    fn pick<'a>(&mut self, items: &[&'a str]) -> &'a str {
        items[self.below(items.len())]
    }
}

fn random_compound(r: &mut Rng, out: &mut String) {
    const TAGS: &[&str] = &["div", "p", "span", "a", "li", "ul", "*", "", "", ""];
    const EXTRA: &[&str] = &[
        ".a",
        ".b",
        ".c",
        ".a.b",
        "#x",
        "#y",
        "[href]",
        "[data-k]",
        "[data-k=v1]",
        "[data-k^=v]",
        "[title~=t]",
        ":first-child",
        ":last-child",
        ":only-child",
        ":nth-child(2n+1)",
        ":nth-child(3)",
        ":nth-last-child(2)",
        ":nth-of-type(2)",
        ":first-of-type",
        ":last-of-type",
        ":empty",
        ":not(.a)",
        ":not(p, .b)",
        ":is(.a, p > .b)",
        ":where(ul li, .c)",
        ":has(> .a)",
        ":has(+ p)",
        ":has(span)",
        ":has(~ .a)",
        ":has(~ p span)",
        ":has(.b)",
        ":has(p > .a)",
        ":has(> * > .a)",
        ":has(> span > a > .b)",
        ":has(.c span)",
        ":has(:is(.a, .b))",
        ":has(+ * + .b)",
        ":nth-last-child(2n of .a)",
        ":nth-last-of-type(odd)",
        ":only-of-type",
        ":link",
        ":root",
        ":nth-child(2 of .a)",
        ":lang(en)",
        ":not(:first-child)",
        ":is(div, li):not(:last-child)",
        ":hover",
        ":focus",
        ":not(:hover)",
        ":focus-within",
        "",
        "",
        "",
        "",
    ];
    let tag = r.pick(TAGS);
    out.push_str(tag);
    let n = r.below(3);
    for _ in 0..n {
        out.push_str(r.pick(EXTRA));
    }
    if out.is_empty() || out.ends_with(' ') {
        out.push('*');
    }
}

fn random_css(r: &mut Rng) -> String {
    const DECLS: &[&str] = &[
        "color: red",
        "color: #00f",
        "color: inherit",
        "margin-left: 3px",
        "margin-left: 1em",
        "width: 50%",
        "display: block",
        "display: inline",
        "display: flex",
        "font-size: 1.25em",
        "font-size: 12px",
        "--v: 7px",
        "--v: var(--w, 2px)",
        "--w: 5px",
        "padding-top: var(--v, 3px)",
        "border: 1px solid",
        "border-left-color: currentcolor",
        "font-weight: bold",
        "padding-top: 4px !important",
        "color: green !important",
        "line-height: 1.5",
        "width: calc(100% - var(--v, 1px))",
        "all: unset",
        "color: revert",
        "margin-left: revert-layer",
        "text-decoration: underline",
        "height: 2rem",
    ];
    let mut css = String::new();
    let rules = 8 + r.below(30);
    for _ in 0..rules {
        let layer = r.below(8) == 0;
        if layer {
            css.push_str(r.pick(&["@layer one {", "@layer two {", "@media (min-width: 100px) {"]));
        }
        let parts = 1 + r.below(3);
        for i in 0..parts {
            if i > 0 {
                css.push_str(", ");
            }
            let compounds = 1 + r.below(4);
            for j in 0..compounds {
                if j > 0 {
                    css.push_str(r.pick(&[" ", " ", " > ", " > ", " + ", " ~ "]));
                }
                let mut c = String::new();
                random_compound(r, &mut c);
                css.push_str(&c);
            }
            if r.below(12) == 0 {
                css.push_str(r.pick(&["::before", "::after"]));
            }
        }
        css.push_str(" { ");
        for _ in 0..1 + r.below(3) {
            css.push_str(r.pick(DECLS));
            css.push_str("; ");
        }
        if r.below(6) == 0 {
            css.push_str("content: 'x'; ");
        }
        css.push_str("}\n");
        if layer {
            css.push_str("}\n");
        }
    }
    css
}

fn random_html(r: &mut Rng) -> String {
    const TAGS: &[&str] = &["div", "div", "p", "span", "span", "a", "ul", "li", "li"];
    const ATTRS: &[&str] = &[
        "",
        "",
        "",
        "",
        " class=a",
        " class=a",
        " class=b",
        " class='a b'",
        " class=c",
        " id=x",
        " id=y",
        " href=u",
        " data-k=v1",
        " data-k=v2",
        " data-k",
        " title='t u'",
        " lang=en",
        " style='color: blue'",
        " data-unused=1",
        " data-unused=2",
        " class=a data-unused=3",
    ];
    let mut html = String::from("<!DOCTYPE html><body>");
    let mut open: Vec<&str> = Vec::new();
    let n = 60 + r.below(200);
    for _ in 0..n {
        match r.below(10) {
            0..=2 if !open.is_empty() => {
                html.push_str(&format!("</{}>", open.pop().unwrap()));
            }
            3 => html.push_str(r.pick(&["text", " ", "<!--c-->"])),
            _ => {
                let tag = r.pick(TAGS);
                // p の中に div を入れると構文解析器が閉じてしまうので、入れ子は span と a と li に寄せる
                html.push_str(&format!("<{tag}{}>", r.pick(ATTRS)));
                if r.below(3) > 0 && open.len() < 12 {
                    open.push(tag);
                } else {
                    html.push_str(&format!("</{tag}>"));
                }
            }
        }
    }
    html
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

#[test]
fn sharing_matches_plain_on_random_documents() {
    // 兄弟との共有・形の同じ要素の使い回し・カスケード結果の使い回しをした計算が、
    // 1 つずつ計算したのと全要素で同じになること
    let mut r = Rng(0x9E37_79B9_7F4A_7C15);
    let mut shared = 0;
    let mut elements = 0;
    // デバッグビルドでは遅いので回数を減らす。環境変数 FUZZ で何倍かにできる
    let rounds = if cfg!(debug_assertions) { 1500 } else { 20000 };
    let rounds = rounds * std::env::var("FUZZ").ok().and_then(|s| s.parse().ok()).unwrap_or(1);
    for round in 0..rounds {
        let html = random_html(&mut r);
        let css = random_css(&mut r);
        let d = doc(&html);
        let mut sheets = StyleSheets::with_ua();
        sheets.add(&css, Origin::Author, None);
        // 状態を持つ要素を適当に選ぶ
        let els: Vec<NodeId> = d.descendants(d.root()).filter(|&n| d.kind(n) == NodeKind::Element).collect();
        let mut states = States::default();
        if round % 2 == 0 {
            states.hover = Some(els[r.below(els.len())]);
            states.focus = Some(els[r.below(els.len())]);
        }
        let cascade = sheets.cascade(&Env::default());
        let fast = cascade.compute(&d, &states);
        let plain = cascade.compute_plain(&d, &states);
        for n in d.descendants(d.root()) {
            let ok = same_style(fast.get(n), plain.get(n))
                && same_style(fast.pseudo(n, Pseudo::Before), plain.pseudo(n, Pseudo::Before))
                && same_style(fast.pseudo(n, Pseudo::After), plain.pseudo(n, Pseudo::After));
            if !ok {
                let (a, b) = (fast.get(n), plain.get(n));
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
                }
                for bit in 0..5 {
                    let alt = cascade.compute_without(&d, &states, 1 << bit);
                    what.push_str(&format!("without {}: {}\n", 1 << bit, same_style(alt.get(n), plain.get(n))));
                }
                let mut path: Vec<String> = Vec::new();
                let mut up = Some(n);
                while let Some(a) = up.filter(|&a| d.kind(a) == NodeKind::Element) {
                    path.push(format!(
                        "{}{:?}",
                        d.atoms().name(d.tag(a)),
                        d.attrs(a).iter().map(|x| d.attr_value(x)).collect::<Vec<_>>()
                    ));
                    up = d.parent(a);
                }
                let _ = std::fs::write(std::env::temp_dir().join("kingy-css-diff.html"), &html);
                let _ = std::fs::write(std::env::temp_dir().join("kingy-css-diff.css"), &css);
                what.push_str(&format!("states: {:?} {:?}\n", states.hover, states.focus));
                panic!(
                    "round {round}: node {n:?} {:?} {path:?} differs ({} / {})\n{what}",
                    d.attrs(n).len(),
                    a.is_some(),
                    b.is_some()
                );
            }
        }
        let st = fast.stats();
        shared += st.shared + st.reused;
        elements += st.elements;
    }
    // 使い回しが実際に起きていること
    assert!(shared * 5 > elements, "shared {shared} of {elements}");
}

#[test]
fn counters_and_newer_values() {
    let (d, s) = compute(
        "<ol id=o><li id=a>x</li></ol><p id=p>t</p><div id=g></div>",
        "#o { counter-reset: item 3 other; list-style-type: my-custom-style }
         #a { counter-increment: item; counter-set: other 7 }
         #a::before { content: counter(item) '. ' counters(item, '-', lower-roman) }
         #p { color: light-dark(#102030, white); border: 1px solid light-dark(red, blue); counter-increment: none }
         #p::before { content: counter(item, bogus()) }
         #g { grid-template-areas: 'a.b' '... .c' }",
    );
    let o = s.get(by_id(&d, "o")).unwrap();
    let reset = s.counters(o.boxs.counter_reset);
    assert_eq!(reset.len(), 2);
    assert_eq!((s.string(reset[0].0), reset[0].1), ("item", 3));
    assert_eq!((s.string(reset[1].0), reset[1].1), ("other", 0));
    // 知らない名前のリスト記号は decimal として扱う
    assert_eq!(o.text.list_style_type, ListStyleType::Decimal);
    let a = by_id(&d, "a");
    let st = s.get(a).unwrap();
    let inc = s.counters(st.boxs.counter_increment);
    assert_eq!((s.string(inc[0].0), inc[0].1), ("item", 1));
    let set = s.counters(st.boxs.counter_set);
    assert_eq!((s.string(set[0].0), set[0].1), ("other", 7));
    let before = s.pseudo(a, Pseudo::Before).unwrap();
    let items = s.content(before.boxs.content);
    assert_eq!(items.len(), 3);
    assert!(matches!(items[0], ContentItem::Counter(n, ListStyleType::Decimal) if s.string(n) == "item"));
    assert!(
        matches!(items[2], ContentItem::Counters(n, sep, ListStyleType::LowerRoman) if s.string(n) == "item" && s.string(sep) == "-")
    );
    // light-dark() は明るい配色の側を使う
    let p = by_id(&d, "p");
    let st = s.get(p).unwrap();
    assert_eq!(st.text.color, Color(0x102030FF));
    assert_eq!(st.border.color[0], Color(0xFF0000FF));
    assert_eq!(st.boxs.counter_increment, 0);
    assert!(s.pseudo(p, Pseudo::Before).is_none(), "invalid counter()");
    // 領域の名前は、空白がなくても . で区切れる
    let g = s.get(by_id(&d, "g")).unwrap();
    let mut names: Vec<&str> = s.areas(g.grid.template_areas).iter().skip(1).map(|a| s.string(a.name)).collect();
    names.sort();
    assert_eq!(names, ["a", "b", "c"]);
}

#[test]
fn custom_property_cycles() {
    // 循環しているものだけが値なしになり、それを参照するだけのものは代わりの値を使う
    let (d, s) = compute(
        "<p id=x>t</p><p id=y>u</p>",
        ":root { --a: var(--b); --b: var(--c) 1px; --c: var(--a); --d: var(--c, 5px); --e: var(--e, 1px); --f: var(--d);
                 --g: var(--h); --h: var(--i); --i: var(--g); --j: var(--h); --k: var(--i) var(--j, x); --i2: var(--k, 6px);
                 --z9: 2px; --z8: var(--z9); --z7: var(--z8); --z6: var(--z7); --z5: var(--z6); }
         #x { width: var(--d); height: var(--e, 7px); margin-top: var(--f); margin-left: var(--a, 8px); padding-top: var(--i2);
              padding-left: var(--z5); }
         #y { --a: 3px; width: var(--b, 9px); --m: var(--n); --n: var(--m); --o: var(--m, 4px); height: var(--o) }",
    );
    let x = s.get(by_id(&d, "x")).unwrap();
    assert_eq!(x.size.width, Len::Px(5 * PX), "--d refers to a cycle member and falls back");
    assert_eq!(x.size.height, Len::Px(7 * PX), "--e refers to itself");
    assert_eq!(x.size.margin[0], Len::Px(5 * PX), "--f refers to --d");
    assert_eq!(x.size.margin[3], Len::Px(8 * PX), "--a is in a cycle");
    assert_eq!(x.size.padding[0], Len::Px(6 * PX), "--k refers to a cycle without a fallback");
    assert_eq!(x.size.padding[3], Len::Px(2 * PX), "a chain declared in reverse order");
    // 継承した値は、その要素で宣言し直さない限り、決まった値のまま（--b は :root で循環して値なし）
    let y = s.get(by_id(&d, "y")).unwrap();
    assert_eq!(y.size.width, Len::Px(9 * PX));
    assert_eq!(y.size.height, Len::Px(4 * PX));
}

#[test]
fn background_and_mask_images() {
    let (d, s) = compute(
        "<i id=a></i><i id=b></i><i id=c></i><i id=e></i><i id=f></i><i id=g style='background: red'></i><i id=h></i>",
        r#"#a { background-color: currentColor; color: blue; mask-size: calc(max(1.25em, 20px)); mask-repeat: no-repeat;
               -webkit-mask-image: url("data:image/svg+xml;utf8,<svg xmlns='http://www.w3.org/2000/svg'/>");
               mask-image: url('icon.svg'); mask-position: center }
           #b { background: url(a.png) no-repeat right 10px top 5px / 50% auto,
                linear-gradient(to right, red 0%, blue) left / cover repeat-x #abc }
           #c { background-image: url(x.png), none; background-position: 10px 20%, right bottom; background-size: contain;
                background-repeat: space round }
           #e { background: url(x.png); background: none }
           #f { mask: url(m.svg) center / contain no-repeat; -webkit-mask: url(w.svg) 50% 50% / 16px 16px }
           #g { background-image: url(g.png) }
           #h { -webkit-mask-image: url("data:image/svg+xml;utf8,<svg xmlns='http://www.w3.org/2000/svg'/>");
                background: url(bad.png) nonsense; background-image: element(#x); background-position: left left }"#,
    );
    let border = |id: &str| s.get(by_id(&d, id)).unwrap().border;
    let url = |i: Image| match i {
        Image::Url(t) => s.string(t).to_string(),
        other => panic!("{other:?}"),
    };
    let center = Len::Percent(50 * ONE);

    // Wikipedia のアイコンの書き方: 背景色 + マスク画像
    let a = border("a");
    assert_eq!(a.background_color, Color(0x0000FFFF));
    assert_eq!(a.background_image, 0);
    assert_eq!(s.images(a.mask_image).len(), 1);
    let m = s.mask_layer(a, 0).unwrap();
    assert_eq!(url(m.image), "icon.svg", "the prefixed name is the same property; the later declaration wins");
    assert_eq!(m.size, ImageSize::Size([Len::Px(20 * PX), Len::Auto]));
    assert_eq!(m.repeat, [ImageRepeat::NoRepeat; 2]);
    assert_eq!(m.position, [center, center]);
    assert!(s.mask_layer(a, 1).is_none());

    // 一括指定: 2 層と色
    let b = border("b");
    assert_eq!(b.background_color, Color(0xAABBCCFF));
    assert_eq!(s.images(b.background_image).len(), 2);
    let l0 = s.background_layer(b, 0).unwrap();
    assert_eq!(url(l0.image), "a.png");
    assert_eq!(l0.repeat, [ImageRepeat::NoRepeat; 2]);
    assert_eq!(s.resolve(l0.position[0], 200 * PX), Some(190 * PX), "right 10px");
    assert_eq!(l0.position[1], Len::Px(5 * PX));
    assert_eq!(l0.size, ImageSize::Size([Len::Percent(50 * ONE), Len::Auto]));
    let l1 = s.background_layer(b, 1).unwrap();
    let Image::Gradient(g) = l1.image else { panic!("gradient") };
    assert!(matches!(
        s.gradient(g),
        [
            GradientPart::Linear { line: GradientLine::Angle(a), repeating: false },
            GradientPart::Stop { color: Color(0xFF0000FF), current: false, at: Some(Len::Percent(0)) },
            GradientPart::Stop { color: Color(0x0000FFFF), current: false, at: None },
        ] if *a == 90 * ONE
    ));
    assert_eq!(l1.position, [Len::Percent(0), center]);
    assert_eq!(l1.size, ImageSize::Cover);
    assert_eq!(l1.repeat, [ImageRepeat::Repeat, ImageRepeat::NoRepeat]);

    // 個別指定: 画像より少ない並びは繰り返して使う
    let c = border("c");
    assert!(matches!(s.images(c.background_image), [Image::Url(_), Image::None]));
    let l0 = s.background_layer(c, 0).unwrap();
    assert_eq!(l0.position, [Len::Px(10 * PX), Len::Percent(20 * ONE)]);
    assert_eq!((l0.size, l0.repeat), (ImageSize::Contain, [ImageRepeat::Space, ImageRepeat::Round]));
    let l1 = s.background_layer(c, 1).unwrap();
    assert_eq!(l1.position, [Len::Percent(100 * ONE); 2]);
    assert_eq!(l1.size, ImageSize::Contain);

    assert_eq!(border("e").background_image, 0, "background: none");
    let f = border("f");
    let m = s.mask_layer(f, 0).unwrap();
    assert_eq!(url(m.image), "w.svg");
    assert_eq!(m.position, [center, center]);
    assert_eq!(m.size, ImageSize::Size([Len::Px(16 * PX); 2]));
    assert_eq!(m.repeat, [ImageRepeat::Repeat; 2], "the shorthand resets what it omits");
    let g = border("g");
    assert_eq!(
        (g.background_image, g.background_color),
        (0, Color(0xFF0000FF)),
        "the style attribute resets the image"
    );

    // data: URL はそのまま取り出せる。解釈できない宣言は捨てる
    let h = border("h");
    assert_eq!(
        url(s.mask_layer(h, 0).unwrap().image),
        "data:image/svg+xml;utf8,<svg xmlns='http://www.w3.org/2000/svg'/>"
    );
    assert_eq!((h.background_image, h.background_position), (0, [0, 0]));
}

// トークンを何度かに分けて読む長いスタイルシートでも、@namespace などの状態が続く
#[test]
fn long_sheet_keeps_state_across_chunks() {
    let mut css = String::from("@namespace h url(http://www.w3.org/1999/xhtml);\n");
    for i in 0..20000 {
        css.push_str(&format!(".z{i}{{color:red}}\n"));
    }
    css.push_str("@import url(late.css);\nh|div { width: 123px }\n#a { height: 7px }");
    let mut sheets = StyleSheets::new();
    sheets.add(&css, Origin::Author, None);
    assert_eq!(sheets.imports().count(), 0); // 規則のあとの @import は無効
    let d = doc("<div id=a></div>");
    let s = sheets.compute(&d, &Env::default(), &States::default());
    let st = s.get(by_id(&d, "a")).unwrap();
    assert_eq!(st.size.width, Len::Px(123 * PX));
    assert_eq!(st.size.height, Len::Px(7 * PX));
}

// 途中に足す・外すと、文書順のとおりに重なる
#[test]
fn sheets_insert_and_remove_keep_order() {
    let d = doc("<div id=a></div>");
    let width = |sheets: &StyleSheets| match sheets.compute(&d, &Env::default(), &States::default()).get(by_id(&d, "a")).unwrap().size.width {
        Len::Px(w) => w / PX,
        _ => -1,
    };
    let mut sheets = StyleSheets::new();
    let first = sheets.add("div { width: 1px }", Origin::Author, None);
    let last = sheets.add("div { width: 3px }", Origin::Author, None);
    assert_eq!(width(&sheets), 3);
    let mid = sheets.insert(Some(last), "div { width: 2px }", Origin::Author, None);
    assert_eq!(width(&sheets), 3);
    assert!(sheets.remove(last));
    assert_eq!(width(&sheets), 2);
    let again = sheets.insert(Some(mid), "div { width: 4px }", Origin::Author, None);
    assert_eq!(width(&sheets), 2);
    assert!(sheets.remove(mid));
    assert_eq!(width(&sheets), 4);
    assert!(sheets.remove(again) && sheets.remove(first));
    assert_eq!(sheets.removed_rules(), 4);
}

#[test]
fn font_face_rules() {
    use engine::css::{FaceStyle, FontSrc};
    let mut sheets = StyleSheets::new();
    sheets.add(
        "@font-face { font-family: 'My Font'; src: local(\"Foo Bar\"), url(a.woff2) format('woff2'), url(\"b,c.ttf\") format(truetype) tech(variations);
             font-weight: 400 700; font-style: oblique 10deg; unicode-range: U+26, U+0-7F, U+4??, U+110000 }
         @font-face { font-family: Plain Name; src: url(x) }
         @font-face { font-family: nosrc }
         @font-face { src: url(y) }",
        Origin::Author,
        None,
    );
    let rules = sheets.font_face_rules();
    assert_eq!(rules.len(), 2);
    assert_eq!(rules[0].family, "my font");
    assert_eq!(rules[0].weight, (400, 700));
    assert_eq!(rules[0].style, FaceStyle::Oblique);
    assert_eq!(rules[0].ranges, [(0x26, 0x26), (0, 0x7F), (0x400, 0x4FF)]);
    assert_eq!(rules[0].src[0], FontSrc::Local("foo bar".into()));
    assert_eq!(rules[0].src[1], FontSrc::Url { url: "a.woff2".into(), format: Some("woff2".into()) });
    assert_eq!(rules[0].src[2], FontSrc::Url { url: "b,c.ttf".into(), format: Some("truetype".into()) });
    assert_eq!(rules[1].family, "plain name");
    assert_eq!(rules[1].weight, (0, 0));
}

#[test]
fn font_face_comments() {
    use engine::css::FontSrc;
    let mut sheets = StyleSheets::new();
    sheets.add(
        "@font-face { font-family: /* a */ 'icons'; src: url(a.eot) format('embedded-opentype'), /* IE, */
            url(b/*c.woff2) format('woff2') /* b */, url('d/*e*/f.woff') /* c */ format('woff'); font-weight: /* d */ 700 }",
        Origin::Author,
        None,
    );
    let rules = sheets.font_face_rules();
    assert_eq!(rules[0].family, "icons");
    assert_eq!(rules[0].weight, (700, 700));
    let src = |url: &str, format: &str| FontSrc::Url { url: url.into(), format: Some(format.into()) };
    assert_eq!(rules[0].src, [src("a.eot", "embedded-opentype"), src("b/*c.woff2", "woff2"), src("d/*e*/f.woff", "woff")]);
}

#[test]
fn gradients() {
    let cases = [
        "linear-gradient(to right, red, transparent)",
        "linear-gradient(45deg, red 10px, 30%, blue 50% 60%)",
        "linear-gradient(to top left, red, blue)",
        "-webkit-linear-gradient(top, red, blue)",
        "-webkit-linear-gradient(0deg, red, blue)",
        "radial-gradient(circle 20px at left top, red, blue)",
        "radial-gradient(farthest-side ellipse, red, blue)",
        "radial-gradient(10px 20%, red, 40%, currentColor)",
        "repeating-conic-gradient(from 90deg at 25% 50%, red 0 25%, blue 0.5turn)",
        // 正しくないもの
        "linear-gradient()",
        "linear-gradient(to middle, red, blue)",
        "linear-gradient(red, 10px, 20px, blue)",
        "linear-gradient(red, blue, 10px)",
        "radial-gradient(circle 10% 20%, red, blue)",
        "radial-gradient(cover, red, blue)",
        // 色の名前から始まるもの
        "radial-gradient(red, blue)",
    ];
    let html: String = (0..cases.len()).map(|i| format!("<i id=g{i}></i>")).collect();
    let css: String = cases.iter().enumerate().map(|(i, c)| format!("#g{i} {{ background-image: {c} }}\n")).collect();
    let (d, s) = compute(&html, &css);
    let parts = |i: usize| {
        let b = s.get(by_id(&d, &format!("g{i}"))).unwrap().border;
        match s.background_layer(b, 0).map(|l| l.image) {
            Some(Image::Gradient(g)) => s.gradient(g).to_vec(),
            _ => Vec::new(),
        }
    };
    let stop = |c: u32, at: Option<Len>| GradientPart::Stop { color: Color(c), current: false, at };
    let pct = |p: i32| Some(Len::Percent(p * ONE));
    assert_eq!(parts(0), [GradientPart::Linear { line: GradientLine::Angle(90 * ONE), repeating: false }, stop(0xFF0000FF, None), stop(0, None)]);
    assert_eq!(
        parts(1),
        [
            GradientPart::Linear { line: GradientLine::Angle(45 * ONE), repeating: false },
            stop(0xFF0000FF, Some(Len::Px(10 * PX))),
            GradientPart::Hint(Len::Percent(30 * ONE)),
            stop(0x0000FFFF, pct(50)),
            stop(0x0000FFFF, pct(60)),
        ]
    );
    assert_eq!(parts(2)[0], GradientPart::Linear { line: GradientLine::Corner(-1, -1), repeating: false });
    assert_eq!(parts(3)[0], GradientPart::Linear { line: GradientLine::Angle(180 * ONE), repeating: false }, "the legacy side is the start");
    assert_eq!(parts(4)[0], GradientPart::Linear { line: GradientLine::Angle(90 * ONE), repeating: false }, "legacy angles are polar");
    assert_eq!(
        parts(5)[0],
        GradientPart::Radial { circle: true, size: RadialSize::Len([Len::Px(20 * PX); 2]), at: [Len::Percent(0), Len::Percent(0)], repeating: false }
    );
    assert_eq!(parts(6)[0], GradientPart::Radial { circle: false, size: RadialSize::FarthestSide, at: [Len::Percent(50 * ONE); 2], repeating: false });
    let p7 = parts(7);
    assert_eq!(p7[0], GradientPart::Radial { circle: false, size: RadialSize::Len([Len::Px(10 * PX), Len::Percent(20 * ONE)]), at: [Len::Percent(50 * ONE); 2], repeating: false });
    assert!(matches!(p7[3], GradientPart::Stop { current: true, at: None, .. }));
    assert_eq!(
        parts(8),
        [
            GradientPart::Conic { from: 90 * ONE, at: [Len::Percent(25 * ONE), Len::Percent(50 * ONE)], repeating: true },
            stop(0xFF0000FF, pct(0)),
            stop(0xFF0000FF, pct(25)),
            stop(0x0000FFFF, pct(50)),
        ]
    );
    assert_eq!(
        parts(15),
        [
            GradientPart::Radial { circle: false, size: RadialSize::FarthestCorner, at: [Len::Percent(50 * ONE); 2], repeating: false },
            stop(0xFF0000FF, None),
            stop(0x0000FFFF, None),
        ]
    );
    for i in 9..15 {
        assert!(parts(i).is_empty(), "{} is invalid", cases[i]);
    }
}

#[test]
fn background_origin_and_clip() {
    let (d, s) = compute(
        "<i id=a></i><i id=b></i><i id=c></i><i id=e></i><i id=f></i>",
        r#"#a { background: url(a.png) content-box }
           #b { background: url(a.png) padding-box content-box, url(b.png) text }
           #c { background-image: url(c.png), url(d.png); background-clip: text, padding-box; background-origin: border-box; -webkit-background-clip: content-box }
           #e { background-origin: text; background-clip: nonsense; background-image: url(x.png), url(y.png) }
           #f { background-image: none, none; background-clip: padding-box, content-box, border-box }"#,
    );
    let layer = |id: &str, i: usize| s.background_layer(&s.get(by_id(&d, id)).unwrap().border, i).unwrap();
    // 箱が 1 つなら、origin と clip の両方
    assert_eq!((layer("a", 0).origin, layer("a", 0).clip), (BoxArea::ContentBox, BoxArea::ContentBox));
    // 2 つなら origin, clip の順。text は clip だけ（origin は初期値）
    assert_eq!((layer("b", 0).origin, layer("b", 0).clip), (BoxArea::PaddingBox, BoxArea::ContentBox));
    assert_eq!((layer("b", 1).origin, layer("b", 1).clip), (BoxArea::PaddingBox, BoxArea::Text));
    // 別名は同じプロパティ。origin に text は書けない
    // 別名が後ろなので、それが勝つ。1 つだけの並びは、全部の層に使う
    assert_eq!((layer("c", 1).origin, layer("c", 1).clip), (BoxArea::BorderBox, BoxArea::ContentBox));
    let e = layer("e", 1);
    assert_eq!((e.origin, e.clip), (BoxArea::PaddingBox, BoxArea::BorderBox));
    // 背景色は、いちばん奥の層の clip で切る（none の層も数える）
    let f = s.get(by_id(&d, "f")).unwrap().border;
    assert_eq!(s.background_color_clip(&f), BoxArea::ContentBox);
}

#[test]
fn shadow_trees() {
    let mut d = engine::parse(b"<!doctype html><body><x-a id=h class=k><b id=l class=s>t</b><i id=n slot=none>u</i></x-a><p id=p class=c>");
    let h = by_id(&d, "h");
    let root = d.attach_shadow(h).unwrap();
    let f = d.parse_fragment(h, "<div class=c id=w><slot></slot></div><span part='lab other'>v</span><em class=d></em>");
    d.append_child(root, f);
    let w = d.first_child(root).unwrap();
    let slot = d.first_child(w).unwrap();
    let part = d.next_sibling(w).unwrap();
    let em = d.next_sibling(part).unwrap();
    let l = by_id(&d, "l");
    d.set_assigned(slot, &[l]);
    let mut sheets = StyleSheets::with_ua();
    sheets.add(
        "x-a { width: 1px } .c { height: 7px } b { margin-top: 3px } x-a::part(lab) { width: 4px } x-a div { width: 99px }
         span { height: 99px } x-a::part(nope) { width: 98px }",
        Origin::Author,
        None,
    );
    let inner = sheets.add(
        ":host { width: 2px; height: 3px; color: red; padding-top: 1px !important } :host(.k) { margin-left: 5px } :host(.z) { margin-left: 6px }
         :host .c { width: 8px } ::slotted(b) { margin-top: 1px; margin-left: 2px } .c ::slotted(.s) { margin-right: 4px } :host ::slotted(*) { margin-bottom: 6px }
         b { margin-left: 77px } span { width: 5px; height: 5px } * { padding-left: 9px } :host-context(body) .d { height: 11px }",
        Origin::Author,
        None,
    );
    sheets.set_scope(inner, 1);
    sheets.set_scopes([(root, 1)]);
    let s = sheets.compute(&d, &Env::default(), &States::default());
    let px = |n: i32| Len::Px(n * PX);
    let get = |n| s.get(n).unwrap();
    assert_eq!((get(h).size.width, get(h).size.height), (px(1), px(3)), "outer rules beat :host");
    assert_eq!((get(h).size.margin[3], get(h).size.padding[0], get(h).size.padding[3]), (px(5), px(1), px(0)));
    assert_eq!((get(w).size.width, get(w).size.height), (px(8), Len::Auto), "document rules stay out");
    assert_eq!(get(w).size.padding[3], px(9));
    assert_eq!((get(l).size.margin[0], get(l).size.margin[3], get(l).size.margin[1]), (px(3), px(2), px(4)));
    assert_eq!(get(l).size.margin[2], px(6), "::slotted(*) alone is a compound");
    assert_eq!(get(l).text.color, get(h).text.color, "inherits through the flat tree");
    assert_eq!((get(part).size.width, get(part).size.height), (px(4), px(5)));
    assert_eq!(get(em).size.height, px(11));
    assert!(s.get(by_id(&d, "n")).is_none(), "unassigned children are not rendered");
    assert_eq!(get(by_id(&d, "p")).size.height, px(7));
    assert_eq!(get(by_id(&d, "p")).size.padding[3], px(0));
}

#[test]
fn registered_properties() {
    let (d, s) = compute(
        "<div id=a><div id=b></div></div><div id=c></div><div id=e><div id=f></div></div>",
        r#"@property --w { syntax: "<length>"; inherits: false; initial-value: 4px }
           @property --i { syntax: "<length> | auto"; inherits: true; initial-value: 7px }
           @property --bad { syntax: "<length>"; inherits: true; initial-value: 1em }
           div { width: var(--w); height: var(--i); margin-left: var(--bad, 9px) }
           #a { --w: 10px; --i: 20px } #c { --w: red; --i: nope } #e { --w: 3px; --i: auto } #f { --w: inherit; --i: initial }"#,
    );
    let px = |n: i32| Len::Px(n * PX);
    let size = |id: &str| s.get(by_id(&d, id)).unwrap().size;
    assert_eq!((size("a").width, size("a").height), (px(10), px(20)));
    assert_eq!((size("b").width, size("b").height), (px(4), px(20)), "only --i inherits");
    assert_eq!((size("c").width, size("c").height), (px(4), px(7)), "invalid at computed-value time");
    assert_eq!((size("e").width, size("e").height), (px(3), Len::Auto));
    assert_eq!((size("f").width, size("f").height), (px(3), px(7)));
    assert_eq!(size("a").margin[3], px(9), "the initial value depends on the font");
}

#[test]
fn color_spaces_and_math() {
    let cases = [
        ("oklch(62.3% 0.214 259.815)", 0x2B7FFFFF),
        ("lab(50% 40 59.5)", 0xBF5700FF),
        ("color(display-p3 1 1 1 / 50%)", 0xFFFFFF80),
        ("color-mix(in srgb, red 25%, blue)", 0x4000BFFF),
        ("color-mix(in srgb, currentcolor 50%, transparent)", 0x00800080),
        ("rgb(from red calc(r / 5) g 40 / alpha)", 0x330028FF),
        ("hsl(from red calc(h + 120) s l)", 0x00FF00FF),
    ];
    for (text, want) in cases {
        let (d, s) = compute("<div id=a></div>", &format!("div {{ color: green; background: {text} }}"));
        assert_eq!(s.get(by_id(&d, "a")).unwrap().border.background_color, Color(want), "{text}");
    }
    let cases = [
        ("calc(100px * sin(30deg))", 50),
        ("calc(pow(2, 5) * 1px + abs(-3px))", 35),
        ("round(up, 83px, 20px)", 100),
        ("calc(10px * round(2.5))", 30),
        ("mod(-7px, 5px)", 3),
        ("hypot(3px, 4px)", 5),
        ("calc(1px + env(safe-area-inset-top, 9px))", 1),
        ("calc(1px + env(unknown, 9px))", 10),
        ("clamp(none, 12px, 8px)", 8),
    ];
    for (text, want) in cases {
        let (d, s) = compute("<div id=a></div>", &format!("div {{ width: {text} }}"));
        assert_eq!(s.get(by_id(&d, "a")).unwrap().size.width, Len::Px(want * PX), "{text}");
    }
}

// 引用符のない名前の中の \\ も戻す
#[test]
fn font_face_family_escapes() {
    let doc = engine::parse(b"");
    let mut sheets = StyleSheets::for_doc(&doc);
    sheets.add("@font-face { font-family: Font   Awesome\\ 7 \\46 ree; src: url(a) }", Origin::Author, None);
    assert_eq!(sheets.font_face_rules()[0].family, "font awesome 7 free");
}

#[test]
fn inline_block_boundaries() {
    let (d, s) = compute(
        r#"<!doctype html>
        <div id=a style="width:11px!important; width:12px; width:13px!important; width:14px"></div>
        <img id=b width=21 style="width:invalid!important">
        <div id=c style="width:31px!important"></div>
        <div id=d style="--w:41px; width:var(--w); width:invalid"></div>"#,
        "",
    );
    for (id, width) in [("a", 13), ("b", 21), ("c", 31), ("d", 41)] {
        assert_eq!(s.get(by_id(&d, id)).unwrap().size.width, Len::Px(width * PX), "{id}");
    }
}

#[test]
fn tag_list_selector_keys_do_not_leak_between_entries() {
    let (d, s) = compute(
        "<!doctype html><a id=a></a><b id=b></b><i id=i></i><div id=d class=x></div>",
        ":is(a,b) { width:11px } :is(i) { width:22px } .x { width:33px }",
    );
    for (id, width) in [("a", 11), ("b", 11), ("i", 22), ("d", 33)] {
        assert_eq!(s.get(by_id(&d, id)).unwrap().size.width, Len::Px(width * PX), "{id}");
    }
}
