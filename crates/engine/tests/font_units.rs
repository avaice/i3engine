// ch・ic は、渡されたフォントの寸法で解く。渡さなければ em の半分と 1em
use engine::css::{Dims, Env, FontQuery, Origin, States, StyleSheets};
use engine::{names, parse};

const HTML: &[u8] = b"<div id=a style='width:10ch;font-size:20px'></div><div id=b style='width:calc(2ch + 1px);font-size:20px;font-weight:700'></div>\
    <div id=c style='font-size:2ch;width:5px'></div><div id=d style='height:1ic;font-size:20px'></div><div id=e style='height:calc(5ex + 1cap);font-size:20px'></div>";

fn px(doc: &engine::Document, styles: &engine::css::Styles, id: &str, f: impl Fn(engine::css::Style) -> engine::css::Len) -> i32 {
    let n = doc.descendants(doc.root()).find(|&n| doc.attr(n, names::ID) == Some(id)).unwrap();
    match f(styles.get(n).unwrap()) {
        engine::css::Len::Px(v) => v / 64,
        _ => -1,
    }
}

#[test]
fn ch_and_ic_use_the_font_dims() {
    let doc = parse(HTML);
    let sheets = StyleSheets::for_doc(&doc);
    let c = sheets.cascade(&Env::default());
    let plain = c.compute_live(&doc, &States::default());
    assert!(!plain.uses_font_units());
    assert_eq!(px(&doc, &plain, "a", |s| s.size.width), 100);
    let mut hook = |q: &FontQuery| {
        let ch = q.size * if q.weight >= 600 { 8 } else { 6 } / 10;
        Dims { ch, ic: q.size, ex: q.size * 4 / 10, cap: q.size * 7 / 10 }
    };
    let fonts = c.with_dims(&mut hook, |c| c.compute_live(&doc, &States::default()));
    assert!(fonts.uses_font_units());
    assert_eq!(px(&doc, &fonts, "a", |s| s.size.width), 120);
    assert_eq!(px(&doc, &fonts, "b", |s| s.size.width), 33);
    assert_eq!(px(&doc, &fonts, "d", |s| s.size.height), 20);
    assert_eq!(px(&doc, &fonts, "e", |s| s.size.height), 5 * 8 + 14);
    assert_eq!(px(&doc, &plain, "e", |s| s.size.height), 5 * 10 + 14);
}
