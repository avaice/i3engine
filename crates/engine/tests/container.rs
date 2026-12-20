// @container と、コンテナの大きさの単位
use engine::css::{Env, Origin, States, StyleSheets};
use engine::{NodeId, parse};

#[test]
fn container_queries() {
    let doc = parse(br#"<div id=a><p>x</p></div><div id=b><p>x</p></div>"#);
    let css = "div { container: box / inline-size } p { width: 10cqw } @container box (width >= 300px), (width = 50px) { p { height: 7px } }
        @container other (width > 0) { p { height: 9px } } @container (height > 0) { p { height: 9px } }";
    let mut sheets = StyleSheets::for_doc(&doc);
    sheets.add(css, Origin::Author, None);
    let cascade = sheets.cascade(&Env { width: 200, height: 100, ..Env::default() });
    let mut styles = cascade.compute_live(&doc, &States::default());
    let boxes: Vec<NodeId> = styles.containers(&doc);
    assert_eq!(boxes.len(), 2);
    let mut check = |sizes: [i32; 2], want: [(i32, bool); 2]| {
        let list = [(boxes[0], sizes[0] * 64, 640), (boxes[1], sizes[1] * 64, 640)];
        if styles.set_containers(&list) {
            cascade.update(&mut styles, &doc, &States::default(), &Default::default());
        }
        assert!(!styles.set_containers(&list));
        for (b, (width, tall)) in boxes.iter().zip(want) {
            let p = styles.get(doc.first_child(*b).unwrap()).unwrap();
            assert_eq!(p.size.width, engine::css::Len::Px(width * 64));
            assert_eq!(p.size.height == engine::css::Len::Px(7 * 64), tall);
        }
    };
    check([400, 50], [(40, true), (5, true)]);
    check([400, 100], [(40, true), (10, false)]);
    check([100, 300], [(10, false), (30, true)]);
}
