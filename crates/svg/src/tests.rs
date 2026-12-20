use tiny_skia::{PathSegment, Point, Transform};

use crate::css::Sheet;
use crate::style::{self, Paint, Style};
use crate::value::{self, Aspect, Length, Rgba, Scanner};
use crate::{path, xml};

fn close(a: f32, b: f32) -> bool {
    (a - b).abs() <= 1e-4 * (1.0 + a.abs().max(b.abs()))
}

// ---- 数と長さ

fn all_numbers(text: &str) -> Vec<f32> {
    let mut scanner = Scanner::new(text);
    let mut out = Vec::new();
    while let Some(value) = scanner.next_number() {
        out.push(value);
    }
    out
}

#[test]
fn numbers() {
    assert_eq!(all_numbers("1 2,3 , 4"), [1.0, 2.0, 3.0, 4.0]);
    assert_eq!(all_numbers("1.5.5-2+3"), [1.5, 0.5, -2.0, 3.0]);
    assert_eq!(all_numbers("-.5e1 1E-2 2e+3 5."), [-5.0, 0.01, 2000.0, 5.0]);
    assert_eq!(all_numbers("0.1 123456789012 0.000001"), [0.1, 123456789012.0, 0.000001]);
    assert_eq!(all_numbers("1e"), [1.0]); // e の後に数字がなければ指数ではない
    assert_eq!(all_numbers(". - + e"), []);
    // 大きすぎる数は無限大か 0 になるだけ
    assert!(all_numbers("1e999")[0].is_infinite());
    assert_eq!(all_numbers("1e-999 9999999999999999999999999999999999999999999999999999999e-60").len(), 2);
}

#[test]
fn lengths() {
    let px = |text: &str| value::length(text).map(|length| length.resolve(200.0));
    assert_eq!(px("12"), Some(12.0));
    assert_eq!(px(" 12px "), Some(12.0));
    assert_eq!(px("50%"), Some(100.0));
    assert_eq!(px("2em"), Some(32.0));
    assert_eq!(px("72pt"), Some(96.0));
    assert_eq!(px("1in"), Some(96.0));
    assert_eq!(px("1pc"), Some(16.0));
    assert!(close(px("25.4mm").unwrap(), 96.0));
    assert!(close(px("2.54cm").unwrap(), 96.0));
    assert_eq!(px("-3.5"), Some(-3.5));
    assert_eq!(px("12 px"), None);
    assert_eq!(px("abc"), None);
    assert_eq!(px(""), None);
    assert_eq!(value::length("1e3"), Some(Length::px(1000.0)));
    assert_eq!(value::ratio("50%"), Some(0.5));
    assert_eq!(value::ratio("0.25"), Some(0.25));
    assert_eq!(value::ratio("7"), Some(1.0));
    assert_eq!(value::ratio("-1"), Some(0.0));
    assert_eq!(value::ratio("x"), None);
}

#[test]
fn colors() {
    assert_eq!(value::color("#f80"), Some(Rgba(255, 136, 0, 255)));
    assert_eq!(value::color("#f808"), Some(Rgba(255, 136, 0, 136)));
    assert_eq!(value::color("#1a73e8"), Some(Rgba(0x1A, 0x73, 0xE8, 255)));
    assert_eq!(value::color("#1A73E880"), Some(Rgba(0x1A, 0x73, 0xE8, 0x80)));
    assert_eq!(value::color("#12345"), None);
    assert_eq!(value::color("#ggg"), None);
    assert_eq!(value::color("rgb(255, 0, 128)"), Some(Rgba(255, 0, 128, 255)));
    assert_eq!(value::color("rgb(100%,0%,50%)"), Some(Rgba(255, 0, 128, 255)));
    assert_eq!(value::color("rgb(300,-5,0)"), Some(Rgba(255, 0, 0, 255)));
    assert_eq!(value::color("rgba(0,0,0,.5)"), Some(Rgba(0, 0, 0, 128)));
    assert_eq!(value::color("rgb(10 20 30 / 50%)"), Some(Rgba(10, 20, 30, 128)));
    assert_eq!(value::color("RGB(1,2,3)"), Some(Rgba(1, 2, 3, 255)));
    assert_eq!(value::color("rgb(1,2)"), None);
    assert_eq!(value::color("hsl(120, 100%, 25%)"), Some(Rgba(0, 128, 0, 255)));
    assert_eq!(value::color("hsl(0 100% 50%)"), Some(Rgba(255, 0, 0, 255)));
    assert_eq!(value::color("hsla(240,100%,50%,0.5)"), Some(Rgba(0, 0, 255, 128)));
    assert_eq!(value::color("red"), Some(Rgba(255, 0, 0, 255)));
    assert_eq!(value::color(" RebeccaPurple "), Some(Rgba(0x66, 0x33, 0x99, 255)));
    assert_eq!(value::color("transparent"), Some(Rgba(0, 0, 0, 0)));
    assert_eq!(value::color("nosuchcolor"), None);
    assert_eq!(value::color(""), None);
}

// ---- 変換

fn apply(ts: Transform, x: f32, y: f32) -> (f32, f32) {
    let mut point = Point::from_xy(x, y);
    ts.map_point(&mut point);
    (point.x, point.y)
}

fn maps(text: &str, from: (f32, f32), to: (f32, f32)) {
    let ts = value::transform(text).unwrap_or_else(|| panic!("{text}"));
    let (x, y) = apply(ts, from.0, from.1);
    assert!(close(x, to.0) && close(y, to.1), "{text}: ({x}, {y}) != {to:?}");
}

#[test]
fn transforms() {
    maps("translate(10)", (1.0, 2.0), (11.0, 2.0));
    maps("translate(10,20)", (1.0, 2.0), (11.0, 22.0));
    maps("scale(2)", (1.0, 2.0), (2.0, 4.0));
    maps("scale(2 3)", (1.0, 2.0), (2.0, 6.0));
    maps("rotate(90)", (1.0, 0.0), (0.0, 1.0));
    maps("rotate(90 10 10)", (10.0, 0.0), (20.0, 10.0));
    maps("skewX(45)", (0.0, 1.0), (1.0, 1.0));
    maps("skewY(45)", (1.0, 0.0), (1.0, 1.0));
    maps("matrix(1 2 3 4 5 6)", (1.0, 1.0), (9.0, 12.0));
    // 左から順に掛ける: 先に書いたものが外側
    maps("translate(10,0) scale(2)", (1.0, 1.0), (12.0, 2.0));
    maps("scale(2),translate(10,0)", (1.0, 1.0), (22.0, 2.0));
    maps(" rotate( -90 ) translate(0 5)", (0.0, 0.0), (5.0, 0.0));
    maps("", (1.0, 2.0), (1.0, 2.0));
    for bad in [
        "rotate(", "foo(1)", "scale(1 2 3)", "matrix(1 2 3)", "translate(a)", "10", "scale(1e999)", "rotate(45deg)",
        "translateX(3)", "translate(10px)",
    ] {
        assert!(value::transform(bad).is_none(), "{bad}");
    }
    // CSS の書き方
    let css = |text: &str| value::css_transform(text, 200.0, 100.0).unwrap_or_else(|| panic!("{text}"));
    let (x, y) = apply(css("translate(10px, 20px) rotate(0.25turn)"), 1.0, 0.0);
    assert!(close(x, 10.0) && close(y, 21.0));
    let (x, y) = apply(css("translateX(3px) scaleY(2)"), 1.0, 1.0);
    assert!(close(x, 4.0) && close(y, 2.0));
    let (x, y) = apply(css("translate(50%, 10%)"), 0.0, 0.0);
    assert!(close(x, 100.0) && close(y, 10.0));
    for bad in ["rotate(45)", "translate(10)", "matrix(1 0 0 1 0 0)", "scale(1, 2, 3)", "translate(1px 2px)", "rotate(1deg"] {
        assert!(value::css_transform(bad, 0.0, 0.0).is_none(), "{bad}");
    }
}

#[test]
fn view_boxes() {
    assert_eq!(value::view_box("0 0 24 24"), Some([0.0, 0.0, 24.0, 24.0]));
    assert_eq!(value::view_box("-1,-2,3.5,4"), Some([-1.0, -2.0, 3.5, 4.0]));
    assert_eq!(value::view_box("0 0 24"), None);
    assert_eq!(value::aspect("xMinYMax slice"), Aspect { align: Some((0.0, 1.0)), slice: true });
    assert_eq!(value::aspect("none"), Aspect { align: None, slice: false });
    assert_eq!(value::aspect("bogus"), Aspect::default());

    // 縦長の枠に正方形: meet は中央に置き、slice ははみ出し、none は引き伸ばす
    let view_box = [0.0, 0.0, 10.0, 10.0];
    let meet = value::fit(view_box, Aspect::default(), 100.0, 200.0).unwrap();
    assert_eq!(apply(meet, 0.0, 0.0), (0.0, 50.0));
    assert_eq!(apply(meet, 10.0, 10.0), (100.0, 150.0));
    let slice = value::fit(view_box, value::aspect("xMidYMid slice"), 100.0, 200.0).unwrap();
    assert_eq!(apply(slice, 5.0, 0.0), (50.0, 0.0));
    assert_eq!(apply(slice, 0.0, 10.0), (-50.0, 200.0));
    let none = value::fit(view_box, value::aspect("none"), 100.0, 200.0).unwrap();
    assert_eq!(apply(none, 10.0, 10.0), (100.0, 200.0));
    let min = value::fit([10.0, 10.0, 10.0, 10.0], value::aspect("xMinYMin"), 200.0, 100.0).unwrap();
    assert_eq!(apply(min, 10.0, 10.0), (0.0, 0.0));
    assert!(value::fit([0.0, 0.0, 0.0, 10.0], Aspect::default(), 100.0, 100.0).is_none());
}

// ---- パス

fn segments(text: &str) -> String {
    let Some(path) = path::data(text) else { return String::new() };
    let number = |value: f32| format!("{}", (value * 100.0).round() / 100.0);
    let point = |p: Point| format!("{},{}", number(p.x), number(p.y));
    path.segments()
        .map(|segment| match segment {
            PathSegment::MoveTo(p) => format!("M{}", point(p)),
            PathSegment::LineTo(p) => format!("L{}", point(p)),
            PathSegment::QuadTo(a, p) => format!("Q{} {}", point(a), point(p)),
            PathSegment::CubicTo(a, b, p) => format!("C{} {} {}", point(a), point(b), point(p)),
            PathSegment::Close => "Z".to_string(),
        })
        .collect::<Vec<_>>()
        .join(" ")
}

#[test]
fn path_lines() {
    assert_eq!(segments("M1 2L3 4"), "M1,2 L3,4");
    assert_eq!(segments("M1,2 3,4 5,6"), "M1,2 L3,4 L5,6"); // M に続く座標は L
    assert_eq!(segments("m1 2 3 4 5 6"), "M1,2 L4,6 L9,12"); // m に続く座標は l
    assert_eq!(segments("M10 10h5v5H0V0z"), "M10,10 L15,10 L15,15 L0,15 L0,0 Z");
    assert_eq!(segments("M10-20L-5.5.5"), "M10,-20 L-5.5,0.5");
    assert_eq!(segments("M0 0l1 1l1-1"), "M0,0 L1,1 L2,0");
    assert_eq!(segments("M1e1 2E0L.5.5"), "M10,2 L0.5,0.5");
    // Z の後は部分パスの始点から続く
    assert_eq!(segments("M5 5L9 5 9 9Zl1 1"), "M5,5 L9,5 L9,9 Z M5,5 L6,6");
    assert_eq!(segments("M5 5h4zm1 1h1"), "M5,5 L9,5 Z M6,6 L7,6");
}

#[test]
fn path_curves() {
    assert_eq!(segments("M0 0C1 2 3 4 5 6"), "M0,0 C1,2 3,4 5,6");
    assert_eq!(segments("M1 1c1 2 3 4 5 6"), "M1,1 C2,3 4,5 6,7");
    // S は直前の制御点を折り返す。直前が曲線でなければ今の点
    assert_eq!(segments("M0 0C0 1 2 1 2 0S4-1 4 0"), "M0,0 C0,1 2,1 2,0 C2,-1 4,-1 4,0");
    assert_eq!(segments("M0 0L2 0S4-1 4 0"), "M0,0 L2,0 C2,0 4,-1 4,0");
    assert_eq!(segments("M0 0Q1 2 3 4"), "M0,0 Q1,2 3,4");
    assert_eq!(segments("M0 0q1 1 2 0t2 0T6 0"), "M0,0 Q1,1 2,0 Q3,-1 4,0 Q5,1 6,0");
    assert_eq!(segments("M0 0L2 0T4 0"), "M0,0 L2,0 Q2,0 4,0");
    assert_eq!(segments("M0 0c1 1 2 1 3 0 1-1 2-1 3 0"), "M0,0 C1,1 2,1 3,0 C4,-1 5,-1 6,0");
}

#[test]
fn path_errors() {
    // 誤りの手前までを描く
    assert_eq!(segments("M1 2L3 4L5"), "M1,2 L3,4");
    assert_eq!(segments("M1 2L3 4 X 5 6"), "M1,2 L3,4");
    assert_eq!(segments("M1 2L3 4Z5 6"), "M1,2 L3,4 Z");
    assert_eq!(segments("L1 2"), ""); // M で始まらない
    assert_eq!(segments("M1 2"), ""); // 点だけ
    assert_eq!(segments(""), "");
    assert_eq!(segments("M 1e999 0 L 1 1"), ""); // 無限大は描かない
}

#[test]
fn path_arcs() {
    // 半円は 2 本のベジェになり、終点は書いた値そのまま
    let half = path::data("M0 0A5 5 0 0 1 10 0").unwrap();
    assert_eq!(half.segments().count(), 3);
    assert_eq!(half.points().last(), Some(&Point::from_xy(10.0, 0.0)));
    // 途中の点は円周の上
    let bounds = half.compute_tight_bounds().unwrap();
    assert!(close(bounds.top(), -5.0) && close(bounds.bottom(), 0.0), "{bounds:?}");
    // 向き（sweep）で反対側を通る
    let other = path::data("M0 0A5 5 0 0 0 10 0").unwrap().compute_tight_bounds().unwrap();
    assert!(close(other.bottom(), 5.0), "{other:?}");
    // 大きい弧
    let large = path::data("M0 0A5 5 0 1 1 5 5").unwrap().compute_tight_bounds().unwrap();
    assert!(close(large.width(), 10.0) && close(large.height(), 10.0), "{large:?}");
    // フラグは続けて書ける
    assert_eq!(segments("M0 0a5 5 0 0110 0"), segments("M0 0a5 5 0 0 1 10 0"));
    assert_eq!(segments("M0 0a5 5 0 01 10 0 5 5 0 1010 0"), segments("M0 0a5 5 0 0 1 10 0a5 5 0 1 0 10 0"));
    // 半径が足りなければ届くまで広げる。半径 0 は直線。同じ点へは何も描かない
    let scaled = path::data("M0 0A1 1 0 0 1 10 0").unwrap().compute_tight_bounds().unwrap();
    assert!(close(scaled.top(), -5.0), "{scaled:?}");
    assert_eq!(segments("M0 0A0 5 0 0 1 10 0"), "M0,0 L10,0");
    assert_eq!(segments("M0 0A5 5 0 0 1 0 0L1 1"), "M0,0 L1,1");
    // 傾いた楕円
    let tilted = path::data("M0 0A10 5 90 0 1 0 20").unwrap().compute_tight_bounds().unwrap();
    assert!(close(tilted.height(), 20.0) && close(tilted.right().max(-tilted.left()), 5.0), "{tilted:?}");
}

#[test]
fn shapes() {
    assert_eq!(path::rect(1.0, 2.0, 3.0, 4.0, 0.0, 0.0).unwrap().bounds().width(), 3.0);
    assert!(path::rect(0.0, 0.0, 0.0, 4.0, 0.0, 0.0).is_none());
    assert!(path::rect(0.0, 0.0, -1.0, 4.0, 0.0, 0.0).is_none());
    let round = path::rect(0.0, 0.0, 10.0, 10.0, 2.0, 2.0).unwrap();
    assert_eq!(round.segments().filter(|segment| matches!(segment, PathSegment::CubicTo(..))).count(), 4);
    assert!(path::ellipse(0.0, 0.0, 0.0, 1.0).is_none());
    let points = path::points("0,0 10,0 10,10 5", true).unwrap(); // 余った 1 つは捨てる
    assert_eq!(points.segments().count(), 4);
    assert!(path::points("", true).is_none());
}

// ---- XML

fn tree(text: &str) -> String {
    fn walk(doc: &xml::Doc, node: u32, out: &mut String) {
        out.push_str(if doc.nodes[node as usize].name.is_empty() { "?" } else { doc.nodes[node as usize].name });
        for attr in doc.attrs(node) {
            out.push_str(&format!("[{}={}]", attr.name, attr.value));
        }
        if doc.children(node).next().is_some() {
            out.push('(');
            for child in doc.children(node) {
                walk(doc, child, out);
                out.push(' ');
            }
            out.pop();
            out.push(')');
        }
    }
    let doc = xml::parse(text.as_bytes());
    let mut out = String::new();
    if !doc.nodes.is_empty() {
        walk(&doc, 0, &mut out);
    }
    out
}

#[test]
fn xml_basics() {
    assert_eq!(tree("<svg><g><path d='M0 0'/></g><rect/></svg>"), "svg(g(path[d=M0 0]) rect)");
    assert_eq!(tree("<?xml version='1.0'?><!-- c --><!DOCTYPE svg><svg a = \"1\"\n b='2'/>"), "svg[a=1][b=2]");
    assert_eq!(tree("<svg><!-- <g> --><g/><![CDATA[<rect/>]]></svg>"), "svg(g)");
    assert_eq!(tree("<svg t='&lt;&amp;&gt;&quot;&apos;&#65;&#x42;&unknown;&'/>"), "svg[t=<&>\"'AB&unknown;&]");
    assert_eq!(tree("<svg t='&#xD800;&#99999999;'/>"), "svg[t=\u{FFFD}\u{FFFD}]");
    // 名前空間: svg: は SVG、ほかの接頭辞の要素は SVG ではない。属性は名前のまま
    assert_eq!(tree("<svg:svg xlink:href='#a'><svg:g/><x:y><g/></x:y></svg:svg>"), "svg[xlink:href=#a](g ?(g))");
    // 壊れた入力: 閉じ忘れ、合わない閉じタグ、引用符なし、途中で終わる
    assert_eq!(tree("<svg><g><path></g><rect/>"), "svg(g(path) rect)");
    assert_eq!(tree("<svg></g><rect/></svg>"), "svg(rect)");
    assert_eq!(tree("<svg a=1 b><g"), "svg[a=1][b=](g)");
    assert_eq!(tree("<svg a='1"), "svg[a=1]");
    assert_eq!(tree(""), "");
    assert_eq!(tree("<"), "");
}

#[test]
fn xml_entities_and_style() {
    let text = "<!DOCTYPE svg [<!ENTITY st0 'fill:red;'><!ENTITY shape '<rect/><circle/>'>]>\
                <svg><style>.a{x:1}<![CDATA[.b>c{y:2}]]></style><g style='&st0;'>&shape;</g></svg>";
    assert_eq!(tree(text), "svg(style g[style=fill:red;](rect circle))");
    assert_eq!(xml::parse(text.as_bytes()).css, ".a{x:1}.b>c{y:2}");
    // 実体が自分を含んでも、展開は止まる
    let bomb = "<!DOCTYPE svg [<!ENTITY a '<g>&a;&a;</g>'>]><svg>&a;</svg>";
    assert!(xml::parse(bomb.as_bytes()).nodes.len() < 100);
}

// ---- スタイル

fn styles<'d>(doc: &'d xml::Doc<'d>, css: &'d str, id: &str) -> Style<'d> {
    let sheet = Sheet::parse(css);
    let target = (0..doc.nodes.len() as u32).find(|&node| doc.attr(node, "id") == Some(id)).expect("id");
    let mut chain = vec![target];
    while doc.nodes[*chain.last().unwrap() as usize].parent != xml::NONE {
        chain.push(doc.nodes[*chain.last().unwrap() as usize].parent);
    }
    let mut style = Style::root(Rgba(1, 2, 3, 255));
    let mut scratch = Vec::new();
    for &node in chain.iter().rev() {
        style = style::compute(doc, &sheet, node, &style, &mut scratch);
    }
    style
}

fn fill_of(text: &str, id: &str) -> Paint<'static> {
    let doc = xml::parse(text.as_bytes());
    let css = crate::css::strip_comments(&doc.css);
    match styles(&doc, &css, id).fill {
        Paint::None => Paint::None,
        Paint::Current => Paint::Current,
        Paint::Color(color) => Paint::Color(color),
        Paint::Url(..) => panic!("url"),
    }
}

const RED: Paint = Paint::Color(Rgba(255, 0, 0, 255));
const LIME: Paint = Paint::Color(Rgba(0, 255, 0, 255));
const BLUE: Paint = Paint::Color(Rgba(0, 0, 255, 255));

#[test]
fn cascade() {
    // 属性 < <style> の規則 < style 属性
    assert_eq!(fill_of("<svg><rect id='t' fill='red'/></svg>", "t"), RED);
    assert_eq!(fill_of("<svg><style>rect{fill:lime}</style><rect id='t' fill='red'/></svg>", "t"), LIME);
    assert_eq!(
        fill_of("<svg><style>rect{fill:lime}</style><rect id='t' fill='red' style='fill:blue'/></svg>", "t"),
        BLUE
    );
    assert_eq!(
        fill_of("<svg><style>rect{fill:lime !important}</style><rect id='t' style='fill:blue'/></svg>", "t"),
        LIME
    );
    // 詳細度: ID > クラス > 型。同じなら後のもの
    let rules = "<svg><style>/* c */ #t{fill:red} .k{fill:lime} rect{fill:blue} .k{fill:lime}</style>";
    assert_eq!(fill_of(&format!("{rules}<rect id='t' class='j k'/></svg>"), "t"), RED);
    assert_eq!(fill_of(&format!("{rules}<g id='g'><rect id='u' class='k'/></g></svg>"), "u"), LIME);
    assert_eq!(fill_of("<svg><style>rect{fill:red} rect{fill:blue}</style><rect id='t'/></svg>", "t"), BLUE);
    // 読めない値は無視して、前の値のまま
    assert_eq!(fill_of("<svg><rect id='t' fill='red' style='fill:nosuch'/></svg>", "t"), RED);
}

#[test]
fn selectors() {
    let doc = "<g class='a'><g id='m'><rect id='t' class='x y'/></g></g><rect id='o' class='x'/></svg>";
    let fill = |css: &str, id: &str| fill_of(&format!("<svg><style>{css}</style>{doc}"), id);
    let black = Paint::Color(Rgba::BLACK);
    assert_eq!(fill(".a rect{fill:red}", "t"), RED); // 子孫
    assert_eq!(fill(".a rect{fill:red}", "o"), black);
    assert_eq!(fill(".a > rect{fill:red}", "t"), black); // 子
    assert_eq!(fill("#m>rect{fill:red}", "t"), RED);
    assert_eq!(fill("svg .a g rect.x.y{fill:red}", "t"), RED);
    assert_eq!(fill("rect.x.z{fill:red}", "t"), black);
    assert_eq!(fill("circle, rect.y, path{fill:red}", "t"), RED); // 並び
    assert_eq!(fill("*{fill:red}", "t"), RED);
    assert_eq!(fill("g#m *{fill:red}", "o"), black);
    // 知らない書き方の規則は使わないが、後ろの規則は読む
    assert_eq!(fill("rect:hover{fill:red} rect[x]{fill:red} @media print{rect{fill:red}} .y{fill:lime}", "t"), LIME);
    assert_eq!(fill("@import url(a.css); .y{fill:lime}", "t"), LIME);
}

#[test]
fn inheritance() {
    let text = "<svg fill='red' opacity='.5' stroke-width='3' color='lime'>\
                <g id='g' fill='currentColor' visibility='hidden'><rect id='a'/><rect id='b' fill='inherit' opacity='inherit'/>\
                <rect id='c' color='blue' visibility='visible' display='none'/></g><rect id='d'/></svg>";
    let doc = xml::parse(text.as_bytes());
    let style = |id: &str| styles(&doc, "", id);
    // 継承する: fill、stroke-width、color、visibility。継承しない: opacity、display
    assert_eq!(style("d").fill, RED);
    assert_eq!(style("d").stroke_width, Length::px(3.0));
    assert_eq!(style("d").opacity, 1.0);
    assert_eq!(style("g").opacity, 1.0);
    assert_eq!(style("a").fill, Paint::Current);
    assert_eq!(style("a").color, Rgba(0, 255, 0, 255));
    assert!(!style("a").visible && style("c").visible);
    assert!(style("a").display && !style("c").display);
    assert_eq!(style("c").color, Rgba(0, 0, 255, 255));
    assert_eq!(style("b").fill, Paint::Current);
    // 何も書いていなければ初期値。currentColor の色は外から渡したもの
    let plain = xml::parse(b"<svg id='s'/>");
    let root = styles(&plain, "", "s");
    assert_eq!((root.fill, root.stroke, root.color), (Paint::Color(Rgba::BLACK), Paint::None, Rgba(1, 2, 3, 255)));
}

#[test]
fn geometry_of_elements() {
    let svg = br##"<svg width="200" height="100" viewBox="0 0 100 50"><defs><rect id="r" width="4" height="6"/></defs><g transform="translate(10 5)"><rect x="1" y="2" width="10" height="20" transform="scale(2)"/><circle cx="50" cy="10" r="5" fill="none" stroke="red" stroke-width="2"/></g><use href="#r" x="80" y="30"/></svg>"##;
    let svg = crate::Svg::parse(svg).unwrap();
    let all = svg.geometry(None);
    let near = |a: [f32; 4], b: [f32; 4]| assert!(a.iter().zip(b).all(|(a, b)| (a - b).abs() < 0.02), "{a:?} {b:?}");
    // svg, defs, rect, g, rect, circle, use
    assert_eq!(all.len(), 7);
    near(all[3].unwrap().bbox.unwrap(), [2.0, 4.0, 53.0, 40.0]);
    near(all[4].unwrap().bbox.unwrap(), [1.0, 2.0, 10.0, 20.0]);
    assert_eq!(all[4].unwrap().ctm, [4.0, 0.0, 0.0, 4.0, 20.0, 10.0]);
    near(all[6].unwrap().bbox.unwrap(), [80.0, 30.0, 4.0, 6.0]);
    near(all[0].unwrap().bbox.unwrap(), [12.0, 9.0, 72.0, 40.0]);
    assert_eq!(svg.hits(30.0, 30.0, None), [4]);
    assert_eq!(svg.hits(120.0, 30.0, None), []); // 円の中は塗っていない
    assert_eq!(svg.hits(120.0, 40.0, None), [5]);
    assert_eq!(svg.hits(164.0, 66.0, None), [6]);
    assert!((crate::path_length("M0 0h10v10") - 20.0).abs() < 0.01);
    assert_eq!(crate::path_point("M0 0h10v10", 15.0), (10.0, 5.0));
}

// ---- filter

fn rendered(svg: &str) -> Vec<u32> {
    crate::Svg::parse(svg.as_bytes()).and_then(|s| s.render(40, 40, 0xFF00_0000)).map(|(p, _)| p).unwrap_or_default()
}

#[test]
fn filters_change_the_picture() {
    let head = "<svg xmlns='http://www.w3.org/2000/svg' width='40' height='40'><defs>";
    let body = "</defs><rect x='10' y='10' width='20' height='20' fill='#0000ff' filter='url(#f)'/></svg>";
    // ぼかすと、図形の外に色がにじむ
    let blurred = rendered(&format!("{head}<filter id='f'><feGaussianBlur stdDeviation='3'/></filter>{body}"));
    assert_ne!(blurred[8 * 40 + 20] >> 24, 0);
    assert!(blurred[20 * 40 + 20] >> 24 > 200);
    // 色の行列で、青が赤になる
    let red = rendered(&format!("{head}<filter id='f' color-interpolation-filters='sRGB'><feColorMatrix values='0 0 1 0 0  0 1 0 0 0  1 0 0 0 0  0 0 0 1 0'/></filter>{body}"));
    assert_eq!(red[20 * 40 + 20] & 0xFF_FFFF, 0xFF_0000);
    // 効果のない filter は、何も描かない。ない参照は、効果なしと同じ
    assert_eq!(rendered(&format!("{head}<filter id='f'/>{body}"))[20 * 40 + 20] >> 24, 0);
    assert_eq!(rendered(&format!("{head}{body}"))[20 * 40 + 20] & 0xFF_FFFF, 0x00_00FF);
}

#[test]
fn blend_modes_mix_with_the_backdrop() {
    let svg = |style: &str| {
        rendered(&format!(
            "<svg xmlns='http://www.w3.org/2000/svg' width='10' height='10'><rect width='10' height='10' fill='#808080'/><rect width='10' height='10' fill='#808080' style='{style}'/></svg>"
        ))[55]
            & 0xFF_FFFF
    };
    // 同じ灰色どうし: 乗算は暗く、screen は明るくなり、isolation は混ぜる相手を変えない
    assert_eq!(svg("mix-blend-mode:multiply"), 0x40_4040);
    assert!(svg("mix-blend-mode:screen") > 0xBF_BFBF);
    assert_eq!(svg("mix-blend-mode:plus-lighter"), 0xFF_FFFF);
    assert_eq!(svg("isolation:isolate"), 0x80_8080);
}

#[test]
fn image_element_draws_a_data_url() {
    // 1x1 の赤い PNG
    let png = "iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAIAAACQd1PeAAAADElEQVR4nGP4z8AAAAMBAQDJ/pLvAAAAAElFTkSuQmCC";
    let svg = |extra: &str| rendered(&format!("<svg xmlns='http://www.w3.org/2000/svg' width='40' height='40'><image href='data:image/png;base64,{png}' x='10' y='10' width='20' height='20' {extra}/></svg>"));
    let out = svg("");
    assert_eq!(out[20 * 40 + 20] & 0xFF_FFFF, 0xFF_0000);
    assert_eq!(out[40 + 1] >> 24, 0);
    // 壊れた画像は描かず、数える
    assert_eq!(rendered("<svg xmlns='http://www.w3.org/2000/svg' width='40' height='40'><image href='data:image/png;base64,AAAA' width='40' height='40'/></svg>")[5] >> 24, 0);
}
