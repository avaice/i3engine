// 壊れた入力、極端な値、循環でパニックしない・止まること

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

// 対応している機能をひととおり使う文書
const RICH: &str = r##"<?xml version="1.0"?><!DOCTYPE svg [<!ENTITY st "fill:red;"><!ENTITY sh "<rect width='3' height='3'/>">]>
<svg xmlns="http://www.w3.org/2000/svg" xmlns:xlink="http://www.w3.org/1999/xlink" viewBox="0 0 40 40" width="2em">
<style>.a{fill:tomato;stroke:#123} #b > path, g .c{opacity:.5 !important} @media x{a{b:c}}</style>
<defs><linearGradient id="l" x2="1" y2="1"><stop offset="0" stop-color="#ff0"/><stop offset="100%" stop-color="rgb(0,128,255)" stop-opacity=".5"/></linearGradient>
<radialGradient id="r" xlink:href="#l" fx="30%" spreadMethod="reflect" gradientTransform="rotate(30) scale(.5)"/>
<clipPath id="c" clip-path="url(#c2)"><circle cx="20" cy="20" r="15"/><use href="#p"/></clipPath>
<clipPath id="c2" clipPathUnits="objectBoundingBox"><rect width=".8" height=".9"/></clipPath>
<mask id="m"><rect width="40" height="40" fill="url(#l)"/></mask>
<symbol id="s" viewBox="0 0 10 10" preserveAspectRatio="xMinYMax slice"><path id="p" d="M1 1h8v8h-8zM3 3a2 2 0 104 0q1-3 2 0t1 1s1 2 3 1"/></symbol></defs>
<g id="b" class="a" transform="translate(2 3) rotate(10 20 20) skewX(5)" style="&st;stroke-width:1.5px">
<rect x="1" y="2" width="50%" height="1cm" rx="3" fill="url(#l)" stroke-dasharray="3 1 2" stroke-dashoffset="1"/>
<circle cx="20" cy="20" r="25%" fill="url(#r) blue" opacity=".7" stroke="currentColor" stroke-linejoin="round"/>
<ellipse class="c" cx="5" cy="30" rx="4" fill-rule="evenodd" clip-path="url(#c)"/>
<line x2="40" y2="40" stroke="hsl(120,50%,50%)" stroke-linecap="square" mask="url(#m)"/>
<polyline points="1,1 5,9 9,1 13,9" fill="none" stroke="teal" stroke-miterlimit="1"/>&sh;
<g clip-path="url(#c)" mask="url(#m)" opacity=".8"><use xlink:href="#s" x="10" y="10" width="20" height="15"/><polygon points="0 0 9 0 9 9"/></g>
<svg x="20" y="20" width="15" height="15" viewBox="0 0 3 3" overflow="visible"><use href="#p" transform="scale(.3)"/></svg>
<switch><text>t</text><path d="M0 0L40 40" marker-end="url(#x)" filter="url(#f)"/></switch>
</g></svg>"##;

// 開けたら、測って小さく描く
fn exercise(bytes: &[u8]) {
    svg::is_svg(bytes);
    if let Some(image) = svg::Svg::parse(bytes) {
        let (width, height) = image.size();
        assert!((1..=1 << 16).contains(&width) && (1..=1 << 16).contains(&height));
        for (width, height) in [(16, 16), (33, 7)] {
            let (pixels, _) = image.render(width, height, 0x80FF_8040).expect("render");
            assert_eq!(pixels.len(), (width * height) as usize);
        }
    }
}

#[test]
fn rich_document_draws() {
    let (pixels, skipped) = svg::Svg::parse(RICH.as_bytes()).unwrap().render(80, 80, 0xFF00_0000).unwrap();
    assert!(pixels.iter().filter(|&&pixel| pixel >> 24 != 0).count() > 500);
    // switch が選ぶのは text。@media は読まない
    assert_eq!(skipped, svg::Skipped { text: 1, css: 1, ..Default::default() });
}

#[test]
fn truncated() {
    for len in 0..RICH.len() {
        exercise(&RICH.as_bytes()[..len]);
    }
}

#[test]
fn mutated() {
    let mut rng = Rng(0x9E37_79B9_7F4A_7C15);
    let interesting = b"<>/=\"'&;#()%.-,0 e\0\xFF";
    for _ in 0..3000 {
        let mut bytes = RICH.as_bytes().to_vec();
        for _ in 0..1 + rng.below(6) {
            let at = rng.below(bytes.len());
            match rng.below(4) {
                0 => bytes[at] = rng.next() as u8,
                1 => bytes[at] = interesting[rng.below(interesting.len())],
                2 => {
                    bytes.remove(at);
                }
                _ => {
                    // 別の場所の断片を差し込む
                    let from = rng.below(bytes.len());
                    let piece = bytes[from..(from + rng.below(40)).min(bytes.len())].to_vec();
                    bytes.splice(at..at, piece);
                }
            }
        }
        exercise(&bytes);
    }
}

#[test]
fn garbage() {
    let mut rng = Rng(12345);
    for _ in 0..2000 {
        let len = rng.below(300);
        let mut bytes = b"<svg ".to_vec();
        bytes.extend((0..len).map(|_| rng.next() as u8));
        exercise(&bytes);
        exercise(&bytes[5..]);
    }
}

// 要素・属性・値をでたらめに組み合わせた文書
#[test]
fn generated() {
    const ELEMENTS: &[&str] = &[
        "g",
        "svg",
        "path",
        "rect",
        "circle",
        "ellipse",
        "line",
        "polyline",
        "polygon",
        "use",
        "symbol",
        "defs",
        "linearGradient",
        "radialGradient",
        "stop",
        "clipPath",
        "mask",
        "switch",
        "a",
        "style",
        "text",
        "image",
        "bogus",
    ];
    const ATTRS: &[&str] = &[
        "x",
        "y",
        "width",
        "height",
        "rx",
        "ry",
        "cx",
        "cy",
        "r",
        "x1",
        "y1",
        "x2",
        "y2",
        "fx",
        "fy",
        "fr",
        "d",
        "points",
        "fill",
        "stroke",
        "stroke-width",
        "stroke-dasharray",
        "stroke-dashoffset",
        "stroke-linecap",
        "stroke-linejoin",
        "stroke-miterlimit",
        "opacity",
        "fill-opacity",
        "stroke-opacity",
        "transform",
        "gradientTransform",
        "viewBox",
        "preserveAspectRatio",
        "href",
        "xlink:href",
        "clip-path",
        "mask",
        "offset",
        "stop-color",
        "stop-opacity",
        "style",
        "class",
        "display",
        "visibility",
        "color",
        "gradientUnits",
        "clipPathUnits",
        "maskContentUnits",
        "spreadMethod",
        "fill-rule",
        "clip-rule",
        "overflow",
        "id",
    ];
    const VALUES: &[&str] = &[
        "0",
        "1",
        "-1",
        "5",
        "10.5",
        "50%",
        "-50%",
        "1e9",
        "-1e9",
        "1e38",
        "1e39",
        "1e-39",
        "1e999",
        "-1e999",
        "NaN",
        "inf",
        "3em",
        "2cm",
        "",
        " ",
        "none",
        "auto",
        "inherit",
        "currentColor",
        "red",
        "#abc",
        "#12345678",
        "rgb(1,2,3)",
        "rgba(300,-1,1e9,2)",
        "hsl(1e9,200%,-5%)",
        "url(#a)",
        "url(#b) red",
        "url(",
        "url(#a",
        "#a",
        "#b",
        "a",
        "b",
        "M0 0L10 10",
        "M0 0A1e9 1e9 0 1 1 1e-9 0Z",
        "M1e38 1e38L-1e38 -1e38 1e38 -1e38z",
        "M0 0a1 1 0 0 0 1e38 1e38",
        "M0 0C1e30 1e30 -1e30 1e30 0 0",
        "M0 0h1e38h1e38h1e38v1e38",
        "m 5 5 l",
        "M",
        "0 0 10 10",
        "0 0 0 0",
        "0 0 -1 1e39",
        "0,0 5,5 1e38,1e38 -1e38,0",
        "translate(5)",
        "scale(0)",
        "scale(1e38)",
        "scale(1e20) scale(1e20)",
        "rotate(1e9)",
        "matrix(0 0 0 0 0 0)",
        "matrix(1e38 1e38 1e38 1e38 1e38 1e38)",
        "skewX(90)",
        "skewY(1e9)",
        "0.0001",
        "1e-6 1e-6",
        "1e9 1e-9",
        "1 2 3",
        "-1 2",
        "round",
        "square",
        "bevel",
        "evenodd",
        "userSpaceOnUse",
        "objectBoundingBox",
        "reflect",
        "repeat",
        "visible",
        "hidden",
        "xMaxYMin slice",
        "fill:url(#a);stroke:blue;opacity:.5",
        "transform:scale(2) rotate(1turn)",
        "stroke-width:1e38;stroke:red",
        "a b",
    ];
    let mut rng = Rng(0xDEAD_BEEF_CAFE);
    for _ in 0..3000 {
        let mut text = String::from("<svg xmlns='http://www.w3.org/2000/svg'");
        let mut open: Vec<&str> = Vec::new();
        let attrs = |rng: &mut Rng, text: &mut String| {
            for _ in 0..rng.below(6) {
                let (name, value) = (rng.pick(ATTRS), rng.pick(VALUES));
                text.push_str(&format!(" {name}='{value}'"));
            }
        };
        attrs(&mut rng, &mut text);
        text.push('>');
        if rng.below(4) == 0 {
            text.push_str("<style>g, .a b > #a{fill:url(#b);opacity:.3} *{stroke:red;stroke-width:3}</style>");
        }
        for _ in 0..rng.below(25) {
            match rng.below(5) {
                0 if !open.is_empty() => text.push_str(&format!("</{}>", open.pop().unwrap())),
                1 | 2 => {
                    let name = rng.pick(ELEMENTS);
                    text.push_str(&format!("<{name}"));
                    attrs(&mut rng, &mut text);
                    text.push('>');
                    open.push(name);
                }
                _ => {
                    text.push_str(&format!("<{}", rng.pick(ELEMENTS)));
                    attrs(&mut rng, &mut text);
                    text.push_str("/>");
                }
            }
        }
        exercise(text.as_bytes());
    }
}

// tiny-skia に渡す座標の上限の前後で、図形の大きさ・線の幅・倍率を振る
#[test]
fn large_coordinates() {
    let mut rng = Rng(777);
    let sizes = ["1e3", "3e4", "9e5", "1.1e6", "1e7", "1e8", "1e10", "1e20", "3e38"];
    for _ in 0..1500 {
        let value = |rng: &mut Rng| {
            let sign = if rng.below(2) == 0 { "" } else { "-" };
            format!("{sign}{}", rng.pick(&sizes))
        };
        let (a, b, c, d) = (value(&mut rng), value(&mut rng), value(&mut rng), value(&mut rng));
        let width = rng.pick(&["1", "1e3", "9e5", "1e7", "1e10", "1e30"]);
        let join = rng.pick(&["miter", "round", "bevel"]);
        let scale = rng.pick(&["1", "1e-3", "1e3", "1e-6", "1e6", "1e9"]);
        let shape = match rng.below(6) {
            0 => format!("<path d='M{a} {b}L{c} {d} 0 0 5 {a}Z'"),
            1 => format!("<path d='M0 0C{a} {b} {c} {d} 10 10 Q{b} {a} 5 5 A{c} {d} 30 1 0 {a} 3'"),
            2 => format!("<circle cx='{a}' cy='{b}' r='{}'", c.trim_start_matches('-')),
            3 => format!(
                "<rect x='{a}' y='{b}' width='{}' height='{}' rx='{width}'",
                c.trim_start_matches('-'),
                d.trim_start_matches('-')
            ),
            4 => format!("<line x1='{a}' y1='{b}' x2='{c}' y2='{d}'"),
            _ => format!("<polygon points='{a},{b} {c},{d} 0,0 {d},{a}'"),
        };
        let paint = rng.pick(&["fill='red'", "fill='none'", "fill='url(#g)'", "clip-path='url(#c)'"]);
        let dash = rng.pick(&["", "stroke-dasharray='5 3'", "stroke-dasharray='1e5'"]);
        let body = format!(
            "<linearGradient id='g'><stop stop-color='red'/><stop offset='1'/></linearGradient>\
             <clipPath id='c'><circle cx='{b}' r='{}'/></clipPath>\
             <g transform='scale({scale}) translate({d})'>{shape} {paint} {dash} stroke='blue' stroke-width='{width}' stroke-linejoin='{join}'/></g>",
            a.trim_start_matches('-')
        );
        exercise(wrap(&body).as_bytes());
    }
}

fn wrap(body: &str) -> String {
    format!("<svg xmlns='http://www.w3.org/2000/svg' viewBox='0 0 20 20'>{body}</svg>")
}

#[test]
fn cycles() {
    for body in [
        "<g id='a'><use href='#a'/></g>",
        "<use id='a' href='#a'/>",
        "<g id='a'><use href='#b'/></g><g id='b'><use href='#a'/><rect width='5' height='5'/></g>",
        "<symbol id='a'><use href='#a'/><use href='#b'/></symbol><svg id='b'><use href='#a'/></svg><use href='#a'/>",
        "<linearGradient id='a' href='#b'/><linearGradient id='b' href='#a'/><rect width='9' height='9' fill='url(#a)'/>",
        "<linearGradient id='a' href='#a'><stop/></linearGradient><rect width='9' height='9' fill='url(#a)'/>",
        "<clipPath id='a' clip-path='url(#a)'><rect width='9' height='9'/></clipPath><rect width='9' height='9' clip-path='url(#a)'/>",
        "<clipPath id='a' clip-path='url(#b)'><use href='#r'/></clipPath><clipPath id='b' clip-path='url(#a)'><use href='#r'/></clipPath>\
         <rect id='r' width='9' height='9' clip-path='url(#a)'/>",
        "<mask id='a'><rect width='9' height='9' mask='url(#a)' fill='white'/><g mask='url(#a)'><use href='#r'/></g></mask>\
         <rect id='r' width='9' height='9' mask='url(#a)'/>",
        "<mask id='a' mask='url(#a)'><use href='#g'/></mask><g id='g' mask='url(#a)' clip-path='url(#c)'><rect width='9' height='9'/></g>\
         <clipPath id='c'><use href='#g'/></clipPath>",
    ] {
        exercise(wrap(body).as_bytes());
    }
}

#[test]
fn bombs() {
    // use が倍々に増える: 描く要素の数の上限で止まる
    let mut body = String::from("<rect id='u0' width='1' height='1'/>");
    for level in 1..40 {
        body.push_str(&format!("<g id='u{level}'><use href='#u{}'/><use href='#u{}'/></g>", level - 1, level - 1));
    }
    let image = wrap(&body);
    let (_, skipped) = svg::Svg::parse(image.as_bytes()).unwrap().render(8, 8, 0).unwrap();
    assert!(skipped.limit > 0);

    // 実体が倍々に増える
    let mut doctype = String::from("<!DOCTYPE svg [<!ENTITY e0 '<rect width=\"1\" height=\"1\"/>'>");
    for level in 1..30 {
        doctype.push_str(&format!("<!ENTITY e{level} '&e{};&e{};'>", level - 1, level - 1));
    }
    exercise(format!("{doctype}]><svg xmlns='http://www.w3.org/2000/svg' a='&e29;'>&e29;</svg>").as_bytes());

    // 深い入れ子と、閉じていない要素の山
    let deep = format!("{}<rect width='5' height='5'/>{}", "<g opacity='.9'>".repeat(20_000), "</g>".repeat(20_000));
    exercise(wrap(&deep).as_bytes());
    exercise(wrap(&"<g><svg><a>".repeat(50_000)).as_bytes());
    exercise(wrap(&"<rect width='1' height='1'/>".repeat(150_000)).as_bytes());

    // 重ね描きが深い: 上限を超えた分は重ねずに描く
    let layers = format!("{}<rect width='5' height='5'/>{}", "<g opacity='.9'>".repeat(40), "</g>".repeat(40));
    let image = wrap(&layers);
    let (_, skipped) = svg::Svg::parse(image.as_bytes()).unwrap().render(8, 8, 0).unwrap();
    assert!(skipped.limit > 0);

    // 細かすぎる破線、太すぎる線、多すぎる stop
    exercise(wrap("<path d='M0 0H1e7' stroke='red' stroke-dasharray='1e-6'/>").as_bytes());
    exercise(wrap("<path d='M0 0H20' stroke='red' stroke-width='1e30' stroke-linejoin='round'/>").as_bytes());
    let stops = format!(
        "<linearGradient id='g'>{}</linearGradient><rect width='9' height='9' fill='url(#g)'/>",
        "<stop offset='.5'/>".repeat(5000)
    );
    exercise(wrap(&stops).as_bytes());
    let css = format!(
        "<style>{}</style><rect class='a' width='9' height='9'/>",
        ".a .b > c#d, * * * *{fill:red}".repeat(20_000)
    );
    exercise(wrap(&css).as_bytes());
}
