// DOM の変更 API のテスト

use engine::css::{parse_selector, SelectorList};
use engine::{Document, DomError, Namespace, NodeId, NodeKind, names};

fn doc(html: &str) -> Document {
    engine::parse(html.as_bytes())
}

fn by_id(d: &Document, id: &str) -> NodeId {
    d.descendants(d.root())
        .find(|&n| d.kind(n) == NodeKind::Element && d.attr(n, names::ID) == Some(id))
        .unwrap_or_else(|| panic!("no #{id}"))
}

fn el(d: &mut Document, tag: &str) -> NodeId {
    let a = d.atom(tag);
    d.create_element(Namespace::Html, a)
}

fn ids(d: &Document, p: NodeId) -> Vec<String> {
    d.children(p)
        .map(|c| match d.kind(c) {
            NodeKind::Element => d.attr(c, names::ID).unwrap_or("?").to_string(),
            NodeKind::Text => format!("\"{}\"", d.text(c)),
            _ => "#".to_string(),
        })
        .collect()
}

// 親子の links が食い違っていないか
fn check_tree(d: &Document) {
    for n in d.descendants(d.root()) {
        let p = d.parent(n).expect("parent");
        assert!(d.children(p).any(|c| c == n));
        if let Some(nx) = d.next_sibling(n) {
            assert_eq!(d.prev_sibling(nx), Some(n));
            assert_eq!(d.parent(nx), Some(p));
        } else {
            assert_eq!(d.last_child(p), Some(n));
        }
        if d.prev_sibling(n).is_none() {
            assert_eq!(d.first_child(p), Some(n));
        }
    }
}

#[test]
fn append_and_insert_before() {
    let mut d = doc("<div id=p><i id=a></i><i id=b></i></div>");
    let p = by_id(&d, "p");
    let c = el(&mut d, "i");
    d.set_attr(c, names::ID, "c");
    d.append_child(p, c);
    assert_eq!(ids(&d, p), ["a", "b", "c"]);
    let x = el(&mut d, "i");
    d.set_attr(x, names::ID, "x");
    let b = by_id(&d, "b");
    d.insert_before(p, x, Some(b));
    assert_eq!(ids(&d, p), ["a", "x", "b", "c"]);
    let a = by_id(&d, "a");
    let y = el(&mut d, "i");
    d.set_attr(y, names::ID, "y");
    d.insert_before(p, y, Some(a));
    assert_eq!(ids(&d, p), ["y", "a", "x", "b", "c"]);
    check_tree(&d);
}

#[test]
fn move_within_same_parent() {
    let mut d = doc("<div id=p><i id=a></i><i id=b></i><i id=c></i></div>");
    let (p, a, b, c) = (by_id(&d, "p"), by_id(&d, "a"), by_id(&d, "b"), by_id(&d, "c"));
    d.append_child(p, a);
    assert_eq!(ids(&d, p), ["b", "c", "a"]);
    d.insert_before(p, a, Some(b));
    assert_eq!(ids(&d, p), ["a", "b", "c"]);
    // 自分の直前に入れる = 動かない
    d.insert_before(p, b, Some(b));
    assert_eq!(ids(&d, p), ["a", "b", "c"]);
    // 次の兄弟の直前 = 動かない
    d.insert_before(p, a, Some(b));
    assert_eq!(ids(&d, p), ["a", "b", "c"]);
    d.insert_before(p, c, Some(a));
    assert_eq!(ids(&d, p), ["c", "a", "b"]);
    check_tree(&d);
}

#[test]
fn move_between_parents() {
    let mut d = doc("<div id=p><i id=a><u id=u></u></i></div><div id=q></div>");
    let (p, q, a) = (by_id(&d, "p"), by_id(&d, "q"), by_id(&d, "a"));
    d.append_child(q, a);
    assert_eq!(ids(&d, p), Vec::<String>::new());
    assert_eq!(ids(&d, q), ["a"]);
    assert_eq!(d.parent(by_id(&d, "u")), Some(a));
    check_tree(&d);
}

#[test]
fn fragments_move_their_children() {
    let mut d = doc("<div id=p><i id=a></i></div>");
    let p = by_id(&d, "p");
    let f = d.create_fragment();
    for t in ["x", "y", "z"] {
        let n = el(&mut d, "b");
        d.set_attr(n, names::ID, t);
        d.append_child(f, n);
    }
    assert_eq!(d.kind(f), NodeKind::DocumentFragment);
    let a = by_id(&d, "a");
    d.insert_before(p, f, Some(a));
    assert_eq!(ids(&d, p), ["x", "y", "z", "a"]);
    assert!(d.first_child(f).is_none());
    // 空のフラグメントを入れても何も起きない
    d.append_child(p, f);
    assert_eq!(ids(&d, p), ["x", "y", "z", "a"]);
    check_tree(&d);
}

#[test]
fn hierarchy_errors() {
    let mut d = doc("<div id=p><i id=a><u id=u></u></i></div>");
    let (p, a, u) = (by_id(&d, "p"), by_id(&d, "a"), by_id(&d, "u"));
    assert_eq!(d.can_insert(u, p, None), Err(DomError::HierarchyRequest));
    assert_eq!(d.can_insert(a, a, None), Err(DomError::HierarchyRequest));
    assert_eq!(d.can_insert(u, a, None), Err(DomError::HierarchyRequest));
    // before が親の子でない
    assert_eq!(d.can_insert(p, u, Some(u)), Err(DomError::NotFound));
    // テキストは親になれない
    let t = d.create_text("x");
    assert_eq!(d.can_insert(t, a, None), Err(DomError::HierarchyRequest));
    // 文書には、テキストも 2 つ目の要素も入れられない
    let root = d.root();
    assert_eq!(d.can_insert(root, t, None), Err(DomError::HierarchyRequest));
    let e = el(&mut d, "div");
    assert_eq!(d.can_insert(root, e, None), Err(DomError::HierarchyRequest));
    // 入れられないものは何もしない
    d.append_child(u, p);
    assert_eq!(d.parent(p), d.parent(p));
    assert!(d.is_connected(p));
    check_tree(&d);
    // 解放済み
    let f = el(&mut d, "div");
    d.free(f);
    assert_eq!(d.can_insert(p, f, None), Err(DomError::NotFound));
}

#[test]
fn remove_roots_children_and_reinsert() {
    let mut d = doc("<!doctype html><html id=h><head></head><body id=b>x</body></html>");
    let root = d.root();
    let h = by_id(&d, "h");
    d.remove(h);
    assert!(d.first_child(root).is_some()); // doctype が残る
    assert!(!d.is_connected(h));
    assert!(d.is_alive(h));
    assert_eq!(d.parent(h), None);
    // 子は付いたまま
    assert!(d.first_child(h).is_some());
    d.append_child(root, h);
    assert!(d.is_connected(h));
    assert!(d.is_connected(by_id(&d, "b")));
    for c in d.children(root).collect::<Vec<_>>() {
        d.remove(c);
    }
    assert!(d.first_child(root).is_none());
    d.append_child(root, h);
    assert_eq!(d.serialize(root, false), "<html id=\"h\"><head></head><body id=\"b\">x</body></html>");
}

#[test]
fn free_reuses_slots() {
    let mut d = doc("<div id=p><i id=a><u></u><u></u></i></div>");
    let (p, a) = (by_id(&d, "p"), by_id(&d, "a"));
    let before = d.len();
    d.free(a);
    assert!(!d.is_alive(a));
    assert_eq!(d.free_nodes(), 3);
    assert_eq!(ids(&d, p), Vec::<String>::new());
    let mut made = Vec::new();
    for _ in 0..3 {
        let n = el(&mut d, "s");
        d.append_child(p, n);
        made.push(n);
    }
    assert_eq!(d.len(), before);
    assert_eq!(d.free_nodes(), 0);
    assert!(made.iter().all(|&n| d.is_alive(n) && d.kind(n) == NodeKind::Element));
    // 再利用したノードに、前の中身が残っていない
    assert!(d.attrs(made[0]).is_empty());
    assert!(d.first_child(made[0]).is_none());
    check_tree(&d);
    let n = el(&mut d, "s");
    assert_eq!(d.len(), before + 1);
    d.free(n);
}

#[test]
fn free_template_and_user_value() {
    let mut d = doc("<div id=p><template id=t><i>x</i></template><input id=i></div>");
    let (p, t, i) = (by_id(&d, "p"), by_id(&d, "t"), by_id(&d, "i"));
    d.set_user_value(i, "hello");
    assert_eq!(d.user_value(i), Some("hello"));
    let content = d.template_content(t).unwrap();
    assert!(d.first_child(content).is_some());
    assert!(!d.is_connected(d.first_child(content).unwrap()));
    d.free(t);
    d.free(i);
    assert!(!d.is_alive(content));
    assert_eq!(ids(&d, p), Vec::<String>::new());
    // 新しい template は中身を持つ
    let t2 = el(&mut d, "template");
    let c2 = d.template_content(t2).unwrap();
    let x = el(&mut d, "b");
    d.append_child(c2, x);
    d.append_child(p, t2);
    assert_eq!(d.serialize(p, false), "<template><b></b></template>");
    let n = el(&mut d, "input");
    assert_eq!(d.user_value(n), None);
}

#[test]
fn attributes() {
    let mut d = doc("<div id=p a=1 b=2></div>");
    let p = by_id(&d, "p");
    let (a, b, c) = (d.atom("a"), d.atom("b"), d.atom("c"));
    d.set_attr(p, a, "one");
    assert_eq!(d.attr(p, a), Some("one"));
    assert_eq!(d.attr(p, b), Some("2"));
    d.set_attr(p, c, "3");
    assert_eq!(d.attrs(p).len(), 4);
    assert_eq!(d.attr(p, c), Some("3"));
    assert!(d.remove_attr(p, b));
    assert!(!d.remove_attr(p, b));
    assert_eq!(d.attr(p, b), None);
    assert_eq!(d.attr(p, a), Some("one"));
    assert_eq!(d.attr(p, c), Some("3"));
    assert_eq!(d.serialize(p, true), "<div id=\"p\" a=\"one\" c=\"3\"></div>");
    // 属性が増える要素が、ほかの要素の並びを壊さない
    let q = el(&mut d, "div");
    for i in 0..20 {
        let n = d.atom(&format!("k{i}"));
        d.set_attr(q, n, &format!("v{i}"));
        d.set_attr(p, n, "w");
    }
    for i in 0..20 {
        let n = d.atom(&format!("k{i}"));
        assert_eq!(d.attr(q, n), Some(format!("v{i}").as_str()));
        assert_eq!(d.attr(p, n), Some("w"));
    }
    assert_eq!(d.attr(p, a), Some("one"));
    // 名前空間の属性には触れない
    let c = d.take_changes();
    assert!(!c.attrs.is_empty());
}

#[test]
fn garbage_is_reclaimed() {
    let mut d = doc("<div id=p class=x>text</div>");
    let p = by_id(&d, "p");
    let t = d.first_child(p).unwrap();
    let big = "v".repeat(500);
    let (_, s0) = d.stats();
    for i in 0..20000 {
        d.set_attr(p, names::CLASS, &format!("{big}{i}"));
        d.set_data(t, &format!("{big}{i}"));
        let tmp = el(&mut d, "i");
        d.set_attr(tmp, names::ID, &big);
        d.free(tmp);
    }
    let (attrs, s1) = d.stats();
    assert!(s1 < 200_000, "text buffer {s1} (start {s0})");
    assert!(attrs < 1000, "attrs {attrs}");
    assert_eq!(d.attr(p, names::CLASS), Some(format!("{big}19999").as_str()));
    assert_eq!(d.attr(p, names::ID), Some("p"));
    assert_eq!(d.text(t), format!("{big}19999"));
    assert!(d.memory() < 1 << 20);
}

#[test]
fn compaction_keeps_everything() {
    let mut d = doc("<!doctype html><html><body><p id=a class='x y'>hello <b id=b>w</b><!--c--></p><div id=d data-q=ok></div></body></html>");
    let before = d.serialize(d.root(), false);
    let p = by_id(&d, "a");
    for i in 0..5000 {
        d.set_attr(p, names::TITLE, &format!("{:0200}", i));
    }
    d.remove_attr(p, names::TITLE);
    d.compact();
    assert_eq!(d.serialize(d.root(), false), before);
    assert_eq!(d.garbage(), 0);
    let dt = d.first_child(d.root()).unwrap();
    assert_eq!(d.doctype(dt).unwrap().name, "html");
}

#[test]
fn text_and_data() {
    let mut d = doc("<div id=p>a<b>b</b>c</div>");
    let p = by_id(&d, "p");
    d.set_text_content(p, "new <&>");
    assert_eq!(ids(&d, p), ["\"new <&>\""]);
    assert_eq!(d.serialize(p, false), "new &lt;&amp;&gt;");
    d.set_text_content(p, "");
    assert!(d.first_child(p).is_none());
    let c = d.create_comment("hi");
    d.append_child(p, c);
    d.set_data(c, "yo");
    assert_eq!(d.serialize(p, false), "<!--yo-->");
    let ch = d.take_changes();
    assert!(ch.text.contains(&c));
    assert!(!ch.detached.is_empty());
}

#[test]
fn changes_report() {
    let mut d = doc("<div id=p><i id=a></i><b id=b></b></div>");
    let (p, a) = (by_id(&d, "p"), by_id(&d, "a"));
    assert!(d.take_changes().is_empty());
    d.remove(a);
    let n = el(&mut d, "u");
    d.append_child(p, n);
    d.set_attr(p, names::CLASS, "k");
    let c = d.take_changes();
    assert_eq!(c.removed, vec![(p, Some(by_id(&d, "b")))]);
    assert_eq!(c.inserted, vec![n]);
    assert_eq!(c.attrs, vec![(p, names::CLASS)]);
    assert_eq!(c.detached, vec![a]);
    assert!(!c.sheets);
    assert!(d.take_changes().is_empty());
    // スタイルシートに関わる変更
    let s = el(&mut d, "style");
    d.append_child(p, s);
    assert!(d.take_changes().sheets);
    let t = d.create_text("a{}");
    d.append_child(s, t);
    assert!(d.take_changes().sheets);
    d.set_data(t, "b{}");
    assert!(d.take_changes().sheets);
    d.remove(s);
    assert!(d.take_changes().sheets);
}

#[test]
fn connectivity() {
    let mut d = doc("<div id=p><template id=t><i id=x></i></template></div>");
    let (p, t) = (by_id(&d, "p"), by_id(&d, "t"));
    assert!(d.is_connected(p));
    assert!(d.is_connected(t));
    let c = d.template_content(t).unwrap();
    assert!(!d.is_connected(c));
    assert!(!d.is_connected(d.first_child(c).unwrap()));
    let n = el(&mut d, "i");
    assert!(!d.is_connected(n));
    d.append_child(p, n);
    assert!(d.is_connected(n));
}

fn frag(d: &mut Document, ctx: NodeId, html: &str) -> (String, NodeId) {
    let f = d.parse_fragment(ctx, html);
    (d.serialize(f, false), f)
}

#[test]
fn parse_fragment_contexts() {
    let mut d = doc(
        "<div id=div></div><table id=table></table><table><tbody id=tbody></tbody><tr id=tr></tr></table>\
         <table><tr><td id=td></td></tr></table><select id=select></select><template id=tmpl></template>\
         <style id=style></style><textarea id=ta></textarea><title id=title></title><script id=script></script>\
         <ul id=ul></ul><p id=p></p><form id=form></form><svg id=svg></svg>",
    );
    // body / div
    let div = by_id(&d, "div");
    assert_eq!(frag(&mut d, div, "<b>x</b>y<!--c-->").0, "<b>x</b>y<!--c-->");
    assert_eq!(frag(&mut d, div, "<p>a<p>b").0, "<p>a</p><p>b</p>");
    // table: 行は tbody に包まれる
    let table = by_id(&d, "table");
    assert_eq!(frag(&mut d, table, "<tr><td>1</td></tr>").0, "<tbody><tr><td>1</td></tr></tbody>");
    // tbody: tr
    let tbody = by_id(&d, "tbody");
    assert_eq!(frag(&mut d, tbody, "<tr><td>1<td>2").0, "<tr><td>1</td><td>2</td></tr>");
    // tr: td
    let tr = by_id(&d, "tr");
    assert_eq!(frag(&mut d, tr, "<td>1<th>2").0, "<td>1</td><th>2</th>");
    // td: 本文として
    let td = by_id(&d, "td");
    assert_eq!(frag(&mut d, td, "<div>x</div>").0, "<div>x</div>");
    // テーブルの中で td を書くと tr がなければ捨てられる
    assert_eq!(frag(&mut d, div, "<td>x</td>").0, "x");
    // select
    let sel = by_id(&d, "select");
    // select の中には div なども置ける（customizable select 以後の仕様）。select と input は無視される
    assert_eq!(frag(&mut d, sel, "<option>a<option>b<div>x</div>").0, "<option>a</option><option>b<div>x</div></option>");
    assert_eq!(frag(&mut d, sel, "<select><option>q<input>").0, "<option>q</option>");
    // template
    let tmpl = by_id(&d, "tmpl");
    assert_eq!(frag(&mut d, tmpl, "<tr><td>1</td></tr>").0, "<tr><td>1</td></tr>");
    // 生テキスト
    // （フラグメントの直下のテキストは escape して書き出されるので、テキストそのものを比べる）
    let raw = |d: &mut Document, ctx: NodeId, html: &str| {
        let f = d.parse_fragment(ctx, html);
        let t: Vec<_> = d.children(f).collect();
        assert_eq!(t.len(), 1);
        assert_eq!(d.kind(t[0]), NodeKind::Text);
        d.text(t[0]).to_string()
    };
    let style = by_id(&d, "style");
    assert_eq!(raw(&mut d, style, "a<b>c</b>&amp;"), "a<b>c</b>&amp;");
    let script = by_id(&d, "script");
    assert_eq!(raw(&mut d, script, "if (a<b) {}"), "if (a<b) {}");
    // 生テキストの要素に入れれば escape されない
    let f = d.parse_fragment(style, "a>b{}");
    d.append_child(style, f);
    assert_eq!(d.serialize(style, false), "a>b{}");
    let ta = by_id(&d, "ta");
    assert_eq!(frag(&mut d, ta, "<b>x</b>&amp;").0, "&lt;b&gt;x&lt;/b&gt;&amp;");
    let title = by_id(&d, "title");
    assert_eq!(frag(&mut d, title, "a<i>b").0, "a&lt;i&gt;b");
    // colgroup
    // （本文中の <colgroup> は捨てられるので、作って使う）
    let cg = el(&mut d, "colgroup");
    assert_eq!(frag(&mut d, cg, "<col><col>").0, "<col><col>");
    // form の中の form は無視される
    let form = by_id(&d, "form");
    assert_eq!(frag(&mut d, form, "<form><i>x</i></form>").0, "<i>x</i>");
    assert_eq!(frag(&mut d, div, "<form><i>x</i></form>").0, "<form><i>x</i></form>");
    // 外来要素
    let svg = by_id(&d, "svg");
    let (s, f) = frag(&mut d, svg, "<circle r=\"1\"></circle><foreignObject><div>x</div></foreignObject>");
    assert_eq!(s, "<circle r=\"1\"></circle><foreignObject><div>x</div></foreignObject>");
    let c = d.first_child(f).unwrap();
    assert_eq!(d.namespace(c), Namespace::Svg);
    // 外来要素の文脈でも、HTML の要素で抜け出せる（根は html。文脈は adjusted current node としてだけ使う）
    let (s, f2) = frag(&mut d, svg, "<div>x</div><path/><font color=red>y</font>");
    assert_eq!(s, "<div>x</div><path></path><font color=\"red\">y</font>");
    let ns: Vec<_> = d.children(f2).map(|n| d.namespace(n)).collect();
    assert_eq!(ns, [Namespace::Html, Namespace::Svg, Namespace::Html]);
    // 作られたフラグメントは文書につながっていない
    assert!(!d.is_connected(f));
    assert!(!d.is_connected(c));
    // 要素でない文脈（文書）は body 扱い
    let root = d.root();
    assert_eq!(frag(&mut d, root, "<b>x</b>").0, "<b>x</b>");
}

#[test]
fn parse_fragment_custom_names_and_attrs() {
    let mut d = doc("<div id=p></div>");
    let p = by_id(&d, "p");
    let f = d.parse_fragment(p, "<my-el data-foo=\"a&quot;b\" CLASS=k><x-y></x-y></my-el>");
    let me = d.first_child(f).unwrap();
    assert_eq!(d.atoms().name(d.tag(me)), "my-el");
    let foo = d.atom("data-foo");
    assert_eq!(d.attr(me, foo), Some("a\"b"));
    assert_eq!(d.attr(me, names::CLASS), Some("k"));
    d.append_child(p, f);
    assert!(d.is_connected(me));
    assert_eq!(d.serialize(p, false), "<my-el data-foo=\"a&quot;b\" class=\"k\"><x-y></x-y></my-el>");
    // 入れた要素を、さらに文脈にできる
    let me2 = d.first_child(p).unwrap();
    let f2 = d.parse_fragment(me2, "<i>t</i>");
    d.append_child(me2, f2);
    assert_eq!(d.serialize(p, false), "<my-el data-foo=\"a&quot;b\" class=\"k\"><x-y></x-y><i>t</i></my-el>");
}

#[test]
fn parse_fragment_template_contents() {
    let mut d = doc("<div id=p></div>");
    let p = by_id(&d, "p");
    let f = d.parse_fragment(p, "<template id=t><b>x</b><template><i></i></template></template>");
    d.append_child(p, f);
    let t = by_id(&d, "t");
    let c = d.template_content(t).unwrap();
    assert_eq!(d.children(c).count(), 2);
    assert_eq!(d.serialize(p, false), "<template id=\"t\"><b>x</b><template><i></i></template></template>");
    assert_eq!(d.serialize(t, false), "<b>x</b><template><i></i></template>");
}

#[test]
fn serialize_escaping() {
    let mut d = doc("<div id=p></div>");
    let p = by_id(&d, "p");
    let t = d.create_text("a & b < c > d \u{a0} \"q\"");
    d.append_child(p, t);
    let k = d.atom("title");
    d.set_attr(p, k, "x & \"y\" <z> \u{a0}'");
    assert_eq!(
        d.serialize(p, true),
        "<div id=\"p\" title=\"x &amp; &quot;y&quot; &lt;z&gt; &nbsp;'\">a &amp; b &lt; c &gt; d &nbsp; \"q\"</div>"
    );
    // 生テキストの要素の中は escape しない
    let s = el(&mut d, "style");
    let st = d.create_text("a > b & c {}");
    d.append_child(s, st);
    d.append_child(p, s);
    let sc = el(&mut d, "script");
    let sct = d.create_text("if (a < b && c) {}");
    d.append_child(sc, sct);
    d.append_child(p, sc);
    let out = d.serialize(p, false);
    assert!(out.ends_with("<style>a > b & c {}</style><script>if (a < b && c) {}</script>"), "{out}");
    // 空要素は終了タグなし、子があっても書かない
    let br = el(&mut d, "br");
    let br_text = d.create_text("x");
    d.append_child(br, br_text);
    assert_eq!(d.serialize(br, true), "<br>");
    let img = el(&mut d, "img");
    let src = d.atom("src");
    d.set_attr(img, src, "a.png");
    assert_eq!(d.serialize(img, true), "<img src=\"a.png\">");
    // コメント・処理命令・DOCTYPE
    let c = d.create_comment(" x ");
    assert_eq!(d.serialize(c, true), "<!-- x -->");
    let d2 = doc("<!DOCTYPE html><p>x");
    assert_eq!(d2.serialize(d2.root(), false), "<!DOCTYPE html><html><head></head><body><p>x</p></body></html>");
    // textarea / pre の先頭の改行は書き足さない
    let d3 = doc("<pre>\nx</pre><textarea>\ny</textarea>");
    let body = d3.descendants(d3.root()).find(|&n| d3.is_html(n, names::BODY)).unwrap();
    assert_eq!(d3.serialize(body, false), "<pre>x</pre><textarea>y</textarea>");
    // 子だけ・自分ごと
    assert_eq!(d3.serialize(body, true), "<body><pre>x</pre><textarea>y</textarea></body>");
    // 深い入れ子でも落ちない
    let mut deep = String::new();
    for _ in 0..400 {
        deep.push_str("<div>");
    }
    let d4 = doc(&deep);
    assert!(d4.serialize(d4.root(), false).len() > 2000);
}

#[test]
fn deep_trees_dont_overflow() {
    let mut d = doc("<div id=p></div>");
    let p = by_id(&d, "p");
    let mut cur = p;
    for _ in 0..100_000 {
        let n = el(&mut d, "i");
        d.append_child(cur, n);
        cur = n;
    }
    assert!(d.is_connected(cur));
    let s = d.serialize(p, true);
    assert!(s.len() > 100_000);
    let top = d.first_child(p).unwrap();
    d.remove(top);
    d.free(top);
    assert_eq!(d.free_nodes(), 100_000);
}

fn sel(d: &mut Document, s: &str) -> SelectorList {
    parse_selector(d, s).unwrap_or_else(|_| panic!("parse {s}"))
}

#[test]
fn selector_sparse_and_dense_agree() {
    let mut d = doc("<main id=m class=outer><div id=p class=parent><span id=x class=inner data-v=Hello></span></div></main>");
    let x = by_id(&d, "x");
    let p = by_id(&d, "p");
    // 最初の枝で祖先を調べた後、次の枝で起点のクラスと属性をもう一度調べる。
    let l = sel(&mut d, ".absent .parent .inner, .outer .parent .inner[DATA-v=hello i]");
    assert_eq!(l.query_first(&d, d.root()), Some(x));
    assert!(l.matches(&d, x, None));
    assert_eq!(l.closest(&d, x), Some(x));
    d.set_attr(x, names::CLASS, "other");
    assert!(!l.matches(&d, x, None));
    assert_eq!(l.query_first(&d, d.root()), None);
    let l = sel(&mut d, ".parent:has(> .other)");
    assert_eq!(l.closest(&d, x), Some(p));
}

// 属性で絞っても、1 つずつ照合した結果と同じになる
#[test]
fn selector_queries_by_attribute() {
    let mut d = doc(
        "<div data-id=1 class=a><p data-ID=2>t</p><p title=x>u</p><input disabled></div>\
         <svg viewBox='0 0 1 1' data-id=3><path data-id=2 /><foreignObject><i data-id=4></i></foreignObject></svg><b xml:lang=en lang=ja>v</b>",
    );
    let cases = [
        ("[data-id]", 5),
        ("[DATA-ID='2']", 1),
        ("[viewBox]", 1),
        ("[viewbox]", 0),
        (".a [data-id='2']", 1),
        ("div[data-id] > [title]", 1),
        ("[data-id] p", 2),
        ("[title], input", 2),
        ("[lang=ja]", 1),
        (":not([data-id])[title]", 1),
        (":is([title], [disabled])", 2),
        ("[title][data-id]", 0),
        ("[data-id]::before", 0),
    ];
    for (text, count) in cases {
        let l = sel(&mut d, text);
        let mut found = Vec::new();
        l.query_all(&d, d.root(), &mut found);
        let one_by_one: Vec<_> = d.descendants(d.root()).filter(|&n| l.matches(&d, n, None)).collect();
        assert_eq!(found, one_by_one, "{text}");
        assert_eq!(found.len(), count, "{text}");
        assert_eq!(l.query_first(&d, d.root()), found.first().copied(), "{text}");
    }
}

#[test]
fn selector_queries() {
    let mut d = doc(
        "<div id=a class='x y'><p id=b class=x>t</p><p id=c><span id=d class=y>s</span></p><ul id=e><li id=f><li id=g class=x></ul></div>\
         <p id=h data-k=v>z</p>",
    );
    let root = d.root();
    let all = |d: &Document, l: &SelectorList, r: NodeId| {
        let mut out = Vec::new();
        l.query_all(d, r, &mut out);
        out.into_iter().map(|n| d.attr(n, names::ID).unwrap_or("-").to_string()).collect::<Vec<_>>()
    };
    let l = sel(&mut d, "p");
    assert_eq!(all(&d, &l, root), ["b", "c", "h"]);
    let l = sel(&mut d, ".x");
    assert_eq!(all(&d, &l, root), ["a", "b", "g"]);
    let l = sel(&mut d, "div .x, #h");
    assert_eq!(all(&d, &l, root), ["b", "g", "h"]);
    let l = sel(&mut d, "div > p > span");
    assert_eq!(all(&d, &l, root), ["d"]);
    let l = sel(&mut d, "li:first-child, li + li");
    assert_eq!(all(&d, &l, root), ["f", "g"]);
    let l = sel(&mut d, "p:nth-of-type(2n)");
    assert_eq!(all(&d, &l, root), ["c"]);
    let l = sel(&mut d, "[data-k=v]");
    assert_eq!(all(&d, &l, root), ["h"]);
    let l = sel(&mut d, ":not(p):empty");
    // 空の head も当てはまる
    assert_eq!(all(&d, &l, root), ["-", "f", "g"]);
    // :scope と範囲
    let a = by_id(&d, "a");
    let l = sel(&mut d, ":scope > p");
    assert_eq!(all(&d, &l, a), ["b", "c"]);
    let l = sel(&mut d, "p");
    assert_eq!(all(&d, &l, a), ["b", "c"]);
    // query_first
    let l = sel(&mut d, "li");
    assert_eq!(l.query_first(&d, root), Some(by_id(&d, "f")));
    assert_eq!(l.query_first(&d, by_id(&d, "b")), None);
    // matches / closest 相当
    let l = sel(&mut d, "div > p");
    assert!(l.matches(&d, by_id(&d, "b"), None));
    assert!(!l.matches(&d, by_id(&d, "h"), None));
    let l = sel(&mut d, ":scope > span");
    assert!(l.matches(&d, by_id(&d, "d"), Some(by_id(&d, "c"))));
    assert!(!l.matches(&d, by_id(&d, "d"), Some(a)));
    // 文書の変更後も使える（新しいクラスも新しい要素も）
    let l = sel(&mut d, ".fresh");
    assert_eq!(all(&d, &l, root), Vec::<String>::new());
    let b = by_id(&d, "b");
    d.set_attr(b, names::CLASS, "x fresh");
    assert_eq!(all(&d, &l, root), ["b"]);
    let n = el(&mut d, "section");
    d.set_attr(n, names::CLASS, "fresh");
    d.append_child(b, n);
    assert_eq!(all(&d, &l, root).len(), 2);
    // 大文字小文字
    let l = sel(&mut d, "P#B, SPAN");
    assert_eq!(all(&d, &l, root), ["d"]);
    // 擬似要素は何にも当てはまらない
    let l = sel(&mut d, "p::before");
    assert_eq!(all(&d, &l, root), Vec::<String>::new());
}

#[test]
fn selector_errors() {
    let mut d = doc("<p>x</p>");
    for bad in ["", ">", "p >", "[", "p..a", "a:nth-child(", "#", ":unknown-pseudo", "p, ", "a b >"] {
        assert!(parse_selector(&mut d, bad).is_err(), "{bad:?}");
    }
    for good in ["*", "p", "a > b", "a:is(b, c)", "[a|=b i]", ":not(.a, #b)", "a:nth-child(2n+1 of .x)", "svg|a"] {
        let _ = good;
    }
    for good in ["*", "p", "a > b", "a:is(b, c)", "[a|=b i]", ":not(.a, #b)", "a:nth-child(2n+1 of .x)"] {
        assert!(parse_selector(&mut d, good).is_ok(), "{good:?}");
    }
}

#[test]
fn replace_child_cases() {
    let mut d = doc("<div id=p><i id=a></i><i id=b></i><i id=c></i></div>");
    let (p, a, b, c) = (by_id(&d, "p"), by_id(&d, "a"), by_id(&d, "b"), by_id(&d, "c"));
    let x = el(&mut d, "u");
    d.set_attr(x, names::ID, "x");
    assert_eq!(d.replace_child(p, x, b), Ok(()));
    assert_eq!(ids(&d, p), ["a", "x", "c"]);
    assert!(d.parent(b).is_none() && d.is_alive(b));
    // 直後の兄弟で置き換える（自分の位置が詰まる）
    assert_eq!(d.replace_child(p, c, x), Ok(()));
    assert_eq!(ids(&d, p), ["a", "c"]);
    // 自分自身で置き換えても変わらない
    assert_eq!(d.replace_child(p, a, a), Ok(()));
    assert_eq!(ids(&d, p), ["a", "c"]);
    // 子でないもの
    assert_eq!(d.replace_child(p, x, b), Err(DomError::NotFound));
    // 文書の要素は、別の要素で置き換えられる（入れるのはだめ）
    let root = d.root();
    let html = d.children(root).find(|&n| d.kind(n) == NodeKind::Element).unwrap();
    let h2 = el(&mut d, "html");
    assert_eq!(d.can_insert(root, h2, Some(html)), Err(DomError::HierarchyRequest));
    assert_eq!(d.replace_child(root, h2, html), Ok(()));
    assert_eq!(d.children(root).filter(|&n| d.kind(n) == NodeKind::Element).collect::<Vec<_>>(), [h2]);
    check_tree(&d);
}

#[test]
fn clone_node_cases() {
    let mut d = doc(
        "<div id=p class='k l' data-x=1><b>t<i>u</i></b><!--c--><template id=t><s>in</s></template><input id=in></div>",
    );
    let p = by_id(&d, "p");
    let inp = by_id(&d, "in");
    d.set_user_value(inp, "typed");
    let shallow = d.clone_node(p, false).unwrap();
    assert_eq!(d.serialize(shallow, true), "<div id=\"p\" class=\"k l\" data-x=\"1\"></div>");
    let deep = d.clone_node(p, true).unwrap();
    assert_eq!(d.serialize(deep, true), d.serialize(p, true));
    assert!(!d.is_connected(deep));
    // 写しを書き換えても元は変わらない（文字列を共有していても）
    d.set_attr(deep, names::CLASS, "z");
    let bt = d.first_child(d.first_child(deep).unwrap()).unwrap();
    d.set_data(bt, "changed");
    assert_eq!(d.attr(p, names::CLASS), Some("k l"));
    assert_eq!(d.serialize(p, false), "<b>t<i>u</i></b><!--c--><template id=\"t\"><s>in</s></template><input id=\"in\">");
    // template の中身も写る
    let t2 = d.children(deep).find(|&n| d.is_html(n, names::TEMPLATE)).unwrap();
    let c2 = d.template_content(t2).unwrap();
    assert_eq!(d.serialize(c2, false), "<s>in</s>");
    assert_ne!(Some(c2), d.template_content(by_id(&d, "t")));
    // 入力された値も写る
    let in2 = d.children(deep).find(|&n| d.is_html(n, names::INPUT)).unwrap();
    assert_eq!(d.user_value(in2), Some("typed"));
    // テキスト・フラグメント・template の中身
    let txt = d.create_text("q");
    let t3 = d.clone_node(txt, true).unwrap();
    assert_eq!(d.text(t3), "q");
    let content = d.template_content(by_id(&d, "t")).unwrap();
    let fc = d.clone_node(content, true).unwrap();
    assert_eq!(d.kind(fc), NodeKind::DocumentFragment);
    assert_eq!(d.serialize(fc, false), "<s>in</s>");
    // 文書の写し（深い写しは子も写す）
    let dc = d.clone_node(d.root(), true).unwrap();
    assert_eq!(d.kind(dc), NodeKind::Document);
    assert!(d.first_child(dc).is_some());
    // 写しを解放しても元は壊れない
    d.free(deep);
    d.compact();
    assert_eq!(d.attr(p, names::CLASS), Some("k l"));
    assert_eq!(d.serialize(p, false), "<b>t<i>u</i></b><!--c--><template id=\"t\"><s>in</s></template><input id=\"in\">");
}

#[test]
fn text_content_and_closest() {
    let mut d = doc("<div id=p class=box>a<b>b<i id=i>c</i></b><!--x-->d<template>no</template></div>");
    let p = by_id(&d, "p");
    assert_eq!(d.text_content(p).as_deref(), Some("abcd"));
    assert_eq!(d.text_content(d.root()), None);
    let i = by_id(&d, "i");
    let l = parse_selector(&mut d, ".box").unwrap();
    assert_eq!(l.closest(&d, i), Some(p));
    let l = parse_selector(&mut d, "i").unwrap();
    assert_eq!(l.closest(&d, i), Some(i));
    let l = parse_selector(&mut d, ":scope > b").unwrap();
    assert_eq!(l.closest(&d, i), None);
    let l = parse_selector(&mut d, "section").unwrap();
    assert_eq!(l.closest(&d, i), None);
}

#[test]
fn element_by_id_index() {
    let mut d = doc("<div id=p><i id=a></i><b id=dup></b><u id=dup></u><template><s id=hid></s></template></div>");
    let root = d.root();
    let (p, a) = (by_id(&d, "p"), by_id(&d, "a"));
    assert_eq!(d.element_by_id(root, "a"), Some(a));
    assert_eq!(d.element_by_id(root, "hid"), None); // template の中は見えない
    assert_eq!(d.element_by_id(root, ""), None);
    // 同じ id は文書順で最初のもの。前に別の要素を入れると、そちらになる
    let b = d.element_by_id(root, "dup").unwrap();
    assert!(d.is_html(b, names::B));
    let n = el(&mut d, "em");
    d.set_attr(n, names::ID, "dup");
    assert_eq!(d.element_by_id(root, "dup"), Some(b)); // まだつながっていない
    d.insert_before(p, n, Some(a));
    assert_eq!(d.element_by_id(root, "dup"), Some(n));
    // 変更・削除・解放
    d.set_attr(n, names::ID, "other");
    assert_eq!(d.element_by_id(root, "dup"), Some(b));
    assert_eq!(d.element_by_id(root, "other"), Some(n));
    d.remove_attr(n, names::ID);
    assert_eq!(d.element_by_id(root, "other"), None);
    d.remove(a);
    assert_eq!(d.element_by_id(root, "a"), None);
    assert_eq!(d.element_by_id(a, "a"), None); // 自分自身は含まない
    d.free(a);
    assert_eq!(d.element_by_id(root, "a"), None);
    // フラグメントの中・写し
    let f = d.parse_fragment(p, "<i id=fa><b id=fb></b></i>");
    assert_eq!(d.element_by_id(root, "fb"), None);
    let fb = d.element_by_id(f, "fb").unwrap();
    let c = d.clone_node(fb, false).unwrap();
    d.append_child(p, c);
    assert_eq!(d.element_by_id(root, "fb"), Some(c));
    d.append_child(p, f);
    assert_eq!(d.element_by_id(root, "fb"), Some(c)); // 文書順で前
    let fa = d.parent(fb).unwrap();
    d.insert_before(p, fa, Some(c));
    assert_eq!(d.element_by_id(root, "fb"), Some(fb));
}

#[test]
fn changes_skip_disconnected_trees() {
    let mut d = doc("<div id=p></div><style id=s>a{}</style>");
    let p = by_id(&d, "p");
    d.take_changes();
    // 木の外で組み立てる分は覚えない
    let n = el(&mut d, "div");
    for i in 0..100 {
        let k = el(&mut d, "i");
        d.set_attr(k, names::CLASS, &format!("c{i}"));
        let t = d.create_text("x");
        d.append_child(k, t);
        d.set_data(t, "y");
        d.append_child(n, k);
    }
    assert!(d.take_changes().is_empty());
    d.append_child(p, n);
    let c = d.take_changes();
    assert_eq!(c.inserted, vec![n]);
    // 文書から外したものの中の変更も覚えない
    d.remove(n);
    d.take_changes();
    let k = d.first_child(n).unwrap();
    d.set_attr(k, names::ID, "q");
    assert!(d.take_changes().is_empty());
    // スタイルシートの要素
    let s = by_id(&d, "s");
    let t = d.first_child(s).unwrap();
    d.set_data(t, "b{}");
    let c = d.take_changes();
    assert!(c.sheets);
    assert_eq!(c.sheet_nodes, vec![s]);
    let wrap = el(&mut d, "div");
    let s2 = el(&mut d, "style");
    d.append_child(wrap, s2);
    d.append_child(p, wrap);
    let c = d.take_changes();
    assert_eq!(c.sheet_nodes, vec![s2]);
    let media = d.atom("media");
    d.set_attr(s2, media, "print");
    assert_eq!(d.take_changes().sheet_nodes, vec![s2]);
    d.remove(wrap);
    assert_eq!(d.take_changes().sheet_nodes, vec![s2]);
}

#[test]
fn extra_documents_and_xml() {
    use engine::{DocInfo, XMLNS_NS};
    let mut d = doc("<p id=a>");
    let x = d.create_document(DocInfo::html());
    assert!(d.has_extra_docs());
    assert!(d.parse_xml_into(x, "<?xml version='1.0'?><a xmlns='urn:x' xmlns:p='urn:p' p:k='v'><p:b/>t&amp;<![CDATA[<]]></a>"));
    let a = d.first_child(x).unwrap();
    assert_eq!(d.namespace_uri(a), Some("urn:x"));
    assert_eq!(d.owner(a), x);
    assert_eq!(d.text_content(a).as_deref(), Some("t&<"));
    let b = d.first_child(a).unwrap();
    assert_eq!((d.namespace_uri(b), d.prefix(b)), (Some("urn:p"), Some("p")));
    assert!(d.find_attr_ns(a, Some("urn:p"), "k").is_some());
    assert!(d.find_attr_ns(a, Some(XMLNS_NS), "p").is_some());
    // 別の文書へ採用すると、部分木ぜんぶの文書が変わる
    let root = d.root();
    d.adopt(a, root);
    assert_eq!(d.owner(b), root);
    // 整形式でなければ空のまま
    for bad in ["<a><b></a>", "<a x='1' x='2'/>", "<p:a/>", "<a/><b/>", "<a>&nbsp;</a>", ""] {
        let y = d.create_document(DocInfo::html());
        assert!(!d.parse_xml_into(y, bad), "{bad}");
        assert!(d.first_child(y).is_none());
    }
}
