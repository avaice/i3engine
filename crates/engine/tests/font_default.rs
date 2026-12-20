// 等幅だけの font-family は、既定の文字の大きさが 13/16 倍になる
use engine::css::{Env, Origin, States, StyleSheets};
use engine::{names, parse};

#[test]
fn monospace_shrinks_the_default_size() {
    let doc = parse(
        b"<pre id=a><span id=b style='font-family:serif'>x</span><code id=c>x</code></pre><code id=d style='font-family:monospace,monospace'></code>\
          <div style='font-size:20px'><code id=e>x</code><code id=f style='font-size:medium'></code></div><code id=g style='font-size:2em'></code>",
    );
    let mut sheets = StyleSheets::for_doc(&doc);
    sheets.add("", Origin::Author, None);
    let styles = sheets.cascade(&Env::default()).compute_live(&doc, &States::default());
    let size = |id: &str| {
        let n = doc.descendants(doc.root()).find(|&n| doc.attr(n, names::ID) == Some(id)).unwrap();
        styles.get(n).unwrap().text.font_size / 64
    };
    assert_eq!(["a", "b", "c", "d", "e", "f", "g"].map(size), [13, 16, 13, 16, 20, 13, 26]);
}
