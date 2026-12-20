// DOM を書き換えたときのスタイルの差分更新の速さを、全体の計算と比べる（合成した 1 万ノードほどの文書）
//   cargo run --release --example restyle [-- 記事の数]

use std::time::Instant;

use engine::css::{Env, Origin, SelectorList, States, StyleSheets, Styles, parse_selector};
use engine::{Document, NodeId, NodeKind, names};

fn page(posts: usize) -> String {
    let mut s = String::from(
        "<!doctype html><html><head><title>t</title></head><body class=light><header class=top><nav><a href=/>home</a><a href=/x>x</a></nav></header><main id=feed>",
    );
    for i in 0..posts {
        s.push_str(&format!(
            "<article class=post id=p{i} data-i={i}><div class=head><img class=avatar src=a.png><span class=name>user{i}</span><span class=time>1h</span></div>\
             <p class=body>text text <a href=#>link</a> more text</p><div class=actions><button class=like>like</button><button class=rt>rt</button><button class=reply>re</button></div></article>"
        ));
    }
    s.push_str("</main><footer>f</footer></body></html>");
    s
}

fn css() -> String {
    let mut s = String::from(
        "body { margin: 0; font-family: sans-serif; color: #222 }
        .dark .post { background-color: #000; color: #eee }
        .post { display: block; padding: 8px; border-bottom: 1px solid #ccc }
        .post + .post { margin-top: 4px }
        .post:nth-child(odd) { background-color: #fafafa }
        .post:hover .actions { opacity: 1 }
        .post .head { display: flex; align-items: center }
        .avatar { width: 32px; height: 32px; border-radius: 16px }
        .name { font-weight: bold } .time { color: #888 }
        .body a { color: blue } .body a:hover { text-decoration: underline }
        .actions { display: flex; opacity: 0.5 } .actions > button { margin-right: 8px }
        .like.on { color: red } .post:has(.like.on) { border-left: 3px solid red }
        main > article:first-child { margin-top: 0 } footer { padding: 16px }
        ",
    );
    // 使われないクラスの規則（実際のページのように、規則の多くは当てはまらない）
    for i in 0..300 {
        s.push_str(&format!(".u{i} .v{i} {{ color: #{:06x} }} .w{i}:hover > .x{i} {{ margin: {}px }}\n", i * 997, i % 9));
    }
    s
}

fn by_class(d: &Document, class: &str) -> Vec<NodeId> {
    d.descendants(d.root()).filter(|&n| d.kind(n) == NodeKind::Element && d.attr(n, names::CLASS) == Some(class)).collect()
}

fn ms(t: Instant) -> f64 {
    t.elapsed().as_secs_f64() * 1000.0
}

fn main() {
    let posts: usize = std::env::args().nth(1).and_then(|s| s.parse().ok()).unwrap_or(500);
    let mut d = engine::parse(page(posts).as_bytes());
    let mut sheets = StyleSheets::with_ua();
    sheets.add(&css(), Origin::Author, None);
    let cascade = sheets.cascade(&Env { width: 1280, height: 800, ..Env::default() });
    let mut states = States::default();
    println!("nodes {}  rules {}", d.len(), cascade.rule_count());

    let mut full = f64::MAX;
    for _ in 0..5 {
        let t = Instant::now();
        std::hint::black_box(cascade.compute_live(&d, &states));
        full = full.min(ms(t));
    }
    println!("全体の計算 (compute_live)            {full:8.3} ms");
    let mut styles = cascade.compute_live(&d, &states);

    let run = |name: &str, styles: &mut Styles, d: &mut Document, states: &States, f: &mut dyn FnMut(&mut Document, usize)| {
        let rounds = 50;
        let (mut total, mut els, mut lay, mut paint, mut fulls) = (0.0, 0, 0, 0, 0);
        for i in 0..rounds {
            f(d, i);
            let ch = d.take_changes();
            let t = Instant::now();
            let up = cascade.update(styles, d, states, &ch);
            total += ms(t);
            els += up.elements;
            lay += up.layout.len();
            paint += up.paint.len();
            fulls += up.full as usize;
        }
        let r = rounds as f64;
        println!(
            "{name:34} {:8.3} ms  計算した要素 {:6.0}  layout {:5.1} paint {:5.1}  全体 {fulls}/{rounds}",
            total / r,
            els as f64 / r,
            lay as f64 / r,
            paint as f64 / r
        );
    };

    let likes = by_class(&d, "like");
    run("1 要素の class（.like → .like.on）", &mut styles, &mut d, &states, &mut |d, i| {
        let n = likes[(i * 7) % likes.len()];
        let v = if d.attr(n, names::CLASS) == Some("like") { "like on" } else { "like" };
        d.set_attr(n, names::CLASS, v);
    });
    let names_ = by_class(&d, "name");
    run("1 要素の class（効かないクラス）", &mut styles, &mut d, &states, &mut |d, i| {
        let n = names_[(i * 7) % names_.len()];
        d.set_attr(n, names::CLASS, if i % 2 == 0 { "name zz" } else { "name" });
    });
    let texts: Vec<NodeId> = d.descendants(d.root()).filter(|&n| d.kind(n) == NodeKind::Text).collect();
    run("テキストの書き換え", &mut styles, &mut d, &states, &mut |d, i| {
        let t = texts[(i * 13) % texts.len()];
        d.set_data(t, &format!("x{i}"));
    });
    let feed = d.descendants(d.root()).find(|&n| d.attr(n, names::ID) == Some("feed")).unwrap();
    run("記事を末尾に足す（innerHTML 相当）", &mut styles, &mut d, &states, &mut |d, i| {
        let f = d.parse_fragment(
            feed,
            &format!("<article class=post><div class=head><span class=name>n{i}</span></div><p class=body>t</p></article>"),
        );
        d.append_child(feed, f);
    });
    run("先頭の記事を外す", &mut styles, &mut d, &states, &mut |d, _| {
        let first = d.children(feed).find(|&c| d.kind(c) == NodeKind::Element).unwrap();
        d.remove(first);
        d.free(first);
    });
    let posts_ = by_class(&d, "post");
    let mut states2 = states;
    {
        let mut total = 0.0;
        let mut els = 0;
        for i in 0..50 {
            states2.hover = Some(posts_[(i * 3) % posts_.len()]);
            let t = Instant::now();
            let up = cascade.update(&mut styles, &d, &states2, &engine::Changes::default());
            total += ms(t);
            els += up.elements;
        }
        println!("{:34} {:8.3} ms  計算した要素 {:6.0}", ":hover を別の記事へ", total / 50.0, els as f64 / 50.0);
    }
    states = states2;
    let body = d.descendants(d.root()).find(|&n| d.is_html(n, names::BODY)).unwrap();
    run("body の class（.dark .post）", &mut styles, &mut d, &states, &mut |d, i| {
        d.set_attr(body, names::CLASS, if i % 2 == 0 { "dark" } else { "light" });
    });

    // 検索
    let q = |d: &mut Document, s: &str| -> SelectorList { parse_selector(d, s).unwrap() };
    let l = q(&mut d, ".post .like");
    let t = Instant::now();
    let mut out = Vec::new();
    for _ in 0..20 {
        out.clear();
        l.query_all(&d, d.root(), &mut out);
    }
    println!("querySelectorAll('.post .like')     {:8.3} ms  ({} 件)", ms(t) / 20.0, out.len());
    let l = q(&mut d, "#p250 .name");
    let t = Instant::now();
    for _ in 0..20 {
        std::hint::black_box(l.query_first(&d, d.root()));
    }
    println!("querySelector('#p250 .name')        {:8.3} ms", ms(t) / 20.0);
    let root = d.root();
    let t = Instant::now();
    std::hint::black_box(d.element_by_id(root, "p1"));
    println!("getElementById（索引を作る初回）    {:8.3} ms", ms(t));
    let t = Instant::now();
    for i in 0..1000 {
        std::hint::black_box(d.element_by_id(root, &format!("p{}", i % posts)));
    }
    println!("getElementById（2 回目以降）        {:8.4} ms", ms(t) / 1000.0);
}
