// 差分レイアウト（Layouter）の速さを、全体のレイアウトと比べる（合成した 1 万ノードほどの文書）
//   cargo run --release --example relayout [-- 記事の数]
use std::time::Instant;

use engine::css::{Env, Origin, States, StyleSheets};
use engine::{Document, NodeId, NodeKind, names};
use layout::{FontMetrics, FontSpec, Layouter, Measure, Viewport};

struct Fake;

impl Measure for Fake {
    fn metrics(&mut self, f: FontSpec) -> FontMetrics {
        let px = f.px as i32;
        FontMetrics { ascent: px * 58, descent: px * 15, line_gap: 0 }
    }

    fn advance(&mut self, f: FontSpec, c: char) -> i32 {
        let px = f.px as i32;
        if (c as u32) < 0x2E80 { px * (30 + (c as i32 % 9)) } else { px * 64 }
    }

    fn image_size(&mut self, src: &str) -> Option<(u32, u32)> {
        (src == "a.png").then_some((64, 64))
    }
}

fn page(posts: usize) -> String {
    let mut s = String::from(
        "<!doctype html><html><head><title>t</title></head><body class=light><header class=top><nav><a href=/>home</a><a href=/x>x</a></nav></header><main id=feed>",
    );
    for i in 0..posts {
        s.push_str(&format!(
            "<article class=post id=p{i}><div class=head><img class=avatar src=a.png><span class=name>user{i}</span><span class=time>1h</span></div>\
             <p class=body>text text <a href=#>link</a> more text and some longer words to wrap the line {i}</p>\
             <div class=actions><button class=like>like</button><button class=rt>rt</button><button class=reply>re</button></div></article>"
        ));
    }
    s.push_str("</main><footer>f</footer></body></html>");
    s
}

const CSS: &str = "body { margin: 0; font-family: sans-serif; color: #222 }
    header { position: sticky; top: 0; background-color: #fff; padding: 8px }
    nav a { margin-right: 8px }
    main { max-width: 600px; margin: 0 auto }
    .post { display: block; padding: 8px; border-bottom: 1px solid #ccc }
    .post + .post { margin-top: 4px }
    .post:nth-child(odd) { background-color: #fafafa }
    .post .head { display: flex; align-items: center }
    .avatar { width: 32px; height: 32px; margin-right: 8px }
    .name { font-weight: bold } .time { color: #888; margin-left: auto }
    .body a { color: blue }
    .actions { display: flex; opacity: 0.5 } .actions > button { margin-right: 8px }
    footer { padding: 16px }";

fn ms(t: Instant) -> f64 {
    t.elapsed().as_secs_f64() * 1000.0
}

fn main() {
    let posts: usize = std::env::args().nth(1).and_then(|s| s.parse().ok()).unwrap_or(500);
    let mut d = engine::parse(page(posts).as_bytes());
    let mut sheets = StyleSheets::with_ua();
    sheets.add(CSS, Origin::Author, None);
    let vp = Viewport { width: 1280, height: 800, scale: 64 };
    let cascade = sheets.cascade(&Env { width: 1280, height: 800, scale: 64, ..Env::default() });
    let states = States::default();
    let mut styles = cascade.compute_live(&d, &states);

    let full_time = |d: &Document, styles: &engine::css::Styles| {
        let mut best = f64::MAX;
        for _ in 0..5 {
            let t = Instant::now();
            std::hint::black_box(layout::layout(d, styles, vp, &mut Fake));
            best = best.min(ms(t));
        }
        best
    };
    let full = full_time(&d, &styles);
    let list = layout::layout(&d, &styles, vp, &mut Fake);
    println!("ノード {}  表示リスト {} 項目", d.len(), list.entries.len());
    println!("全体のレイアウト (layout::layout)       {full:8.3} ms");

    let mut lay = Layouter::new();
    let mut first = f64::MAX;
    for _ in 0..5 {
        lay.reset();
        let t = Instant::now();
        lay.layout(&d, &styles, vp, &mut Fake);
        first = first.min(ms(t));
    }
    println!("全体のレイアウト (Layouter、記録つき)   {first:8.3} ms");
    let (rec, store) = lay.memory();
    println!(
        "記録 {:.2} MB（箱 {}、ノードあたり {:.0} バイト）  前回の結果 {:.2} MB",
        rec as f64 / 1048576.0,
        lay.boxes(),
        rec as f64 / d.len() as f64,
        store as f64 / 1048576.0
    );

    let mut run = |name: &str, d: &mut Document, f: &mut dyn FnMut(&mut Document, usize)| {
        let rounds = 50;
        let (mut total, mut reused, mut laid) = (0.0, 0u64, 0u64);
        for i in 0..rounds {
            f(d, i);
            let ch = d.take_changes();
            let up = cascade.update(&mut styles, d, &states, &ch);
            let t = Instant::now();
            lay.update(d, &styles, vp, &mut Fake, &ch, &up);
            total += ms(t);
            let s = lay.stats();
            assert!(!s.full);
            reused += s.reused as u64;
            laid += s.laid as u64;
        }
        let avg = total / rounds as f64;
        let full = full_time(d, &styles);
        let want = layout::layout(d, &styles, vp, &mut Fake);
        let same = lay.list().is_some_and(|l| format!("{:?}", l.entries) == format!("{:?}", want.entries) && l.text == want.text);
        println!(
            "{name:28} {avg:8.3} ms（全体 {full:.3} ms の 1/{:.0}）  写した箱 {:.0}  並べた箱 {:.0}  {}",
            full / avg,
            reused as f64 / rounds as f64,
            laid as f64 / rounds as f64,
            if same { "一致" } else { "不一致" }
        );
    };

    let feed = d.descendants(d.root()).find(|&n| d.attr(n, names::ID) == Some("feed")).unwrap_or(d.root());
    let by_class = |d: &Document, c: &str| -> Vec<NodeId> {
        d.descendants(d.root()).filter(|&n| d.kind(n) == NodeKind::Element && d.attr(n, names::CLASS) == Some(c)).collect()
    };
    let bodies = by_class(&d, "body");
    let names_ = by_class(&d, "name");
    let posts_ = by_class(&d, "post");

    run("(a) 末尾に記事を足す", &mut d, &mut |d, i| {
        let f = d.parse_fragment(feed, &format!("<article class=post><div class=head><span class=name>n{i}</span></div><p class=body>t</p></article>"));
        d.append_child(feed, f);
    });
    run("(b) 途中のテキストを変える", &mut d, &mut |d, i| {
        let p = bodies[bodies.len() / 2];
        let t = d.first_child(p).unwrap_or(p);
        d.set_data(t, &format!("changed text {i} "));
    });
    run("(c) 途中の要素の色だけ変える", &mut d, &mut |d, i| {
        let n = names_[names_.len() / 2];
        d.set_attr(n, names::STYLE, if i % 2 == 0 { "color: red" } else { "color: green" });
    });
    run("(d) 先頭の記事の高さを変える", &mut d, &mut |d, i| {
        d.set_attr(posts_[0], names::STYLE, &format!("height: {}px", 100 + i % 7 * 10));
    });
}
