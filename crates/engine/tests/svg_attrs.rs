// SVG の属性（presentation attributes）と SVG のプロパティ
use engine::css::{Color, Env, Origin, States, StyleSheets, SvgPaint};
use engine::{names, parse};

#[test]
fn presentation_attributes() {
    let doc = parse(
        br##"<svg id=a fill="var(--c)" stroke-width=2><g id=b stroke="url(#x) red" font-size=20 stroke-dasharray="3 10%"><path id=c fill=none /></g></svg>"##,
    );
    let mut sheets = StyleSheets::for_doc(&doc);
    sheets.add(":root { --c: #010203 } #b { stroke-width: 5px }", Origin::Author, None);
    let cascade = sheets.cascade(&Env::default());
    let styles = cascade.compute_live(&doc, &States::default());
    let text = |id: &str| {
        let n = doc.descendants(doc.root()).find(|&n| doc.attr(n, names::ID) == Some(id)).unwrap();
        styles.get(n).unwrap().text
    };
    assert_eq!(text("a").fill, SvgPaint::Color(Color::from_rgba(1, 2, 3, 255)));
    assert_eq!(text("a").stroke_width, 2 * 64);
    let b = text("b");
    assert_eq!(b.fill, text("a").fill);
    assert_eq!((b.stroke_width, b.font_size), (5 * 64, 20 * 64));
    let SvgPaint::Url(url) = b.stroke else { panic!() };
    assert_eq!(styles.string(url), "url(\"#x\") rgb(255, 0, 0)");
    assert_eq!(styles.dash_array(b.stroke_dasharray), [(0, 3 * 64), (1, 10 << 16)]);
    assert_eq!(text("c").fill, SvgPaint::None);
    assert_eq!(text("c").stroke, b.stroke);
}
