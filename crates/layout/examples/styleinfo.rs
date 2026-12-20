// class に語を含む要素の計算済みスタイルを書き出す（調べもの用）
//   cargo run --release --example styleinfo -- <dir> <CSS の幅> <語>
use engine::NodeKind;
use engine::css::*;
fn main() {
    let args: Vec<String> = std::env::args().collect();
    let dir = &args[1];
    let width: u32 = args[2].parse().unwrap();
    let html = std::fs::read(format!("{dir}/page.html")).unwrap();
    let doc = engine::parse(&html);
    let mut sheets = StyleSheets::with_ua();
    let mut n = 0;
    for s in style_sources(&doc) {
        match s {
            StyleSource::Link { media, .. } => {
                if let Ok(css) = std::fs::read(format!("{dir}/{n}.css")) {
                    sheets.add(&String::from_utf8_lossy(&css), Origin::Author, media);
                }
                n += 1;
            }
            StyleSource::Inline { node, media } => {
                sheets.add(&style_text(&doc, node), Origin::Author, media);
            }
        }
    }
    let env = Env { width, height: 800, ..Env::default() };
    let styles = sheets.compute(&doc, &env, &States::default());
    let mut shown = 0;
    for n in doc.descendants(doc.root()) {
        if doc.kind(n) != NodeKind::Element {
            continue;
        }
        let class = doc.attr(n, engine::names::CLASS).unwrap_or("");
        let id = doc.attr(n, engine::names::ID).unwrap_or("");
        if !class.contains(args[3].as_str()) && id != args[3] {
            continue;
        }
        shown += 1;
        if shown > args.get(4).and_then(|v| v.parse().ok()).unwrap_or(3) {
            break;
        }
        let mut path = String::new();
        let mut p = doc.parent(n);
        while let Some(x) = p {
            if doc.kind(x) == NodeKind::Element {
                let d = styles.get(x).map(|s| format!("{:?}", s.boxs.display)).unwrap_or("-".into());
                path = format!("{}.{}[{}] > {}", doc.atoms().name(doc.tag(x)), doc.attr(x, engine::names::CLASS).unwrap_or("").split(' ').next().unwrap_or(""), d, path);
            }
            p = doc.parent(x);
        }
        println!("<{} id={id:?} class={class:?}>\n  path {path}", doc.atoms().name(doc.tag(n)));
        match styles.get(n) {
            None => println!("  (スタイルなし: display none の中)"),
            Some(st) => {
                println!("  {:?} {:?} float {:?} color {:08x} bg {:08x}", st.boxs.display, st.boxs.position, st.boxs.float, st.text.color.0, st.border.background_color.0);
                println!("  {:?}", st.size);
                println!("  {:?}", st.flex);
                println!("  before {} after {} children {}", styles.pseudo(n, Pseudo::Before).is_some(), styles.pseudo(n, Pseudo::After).is_some(), doc.children(n).count());
                for c in doc.children(n) {
                    if doc.kind(c) != NodeKind::Element {
                        continue;
                    }
                    match styles.get(c) {
                        None => println!("    <{}> なし", doc.atoms().name(doc.tag(c))),
                        Some(cs) => println!(
                            "    <{} class={:?}> {:?} {:?} vis {:?} op {} fs {} color {:08x} w {:?} h {:?} ov {:?} flex {}/{}/{:?} before {:?} after {:?}",
                            doc.atoms().name(doc.tag(c)),
                            doc.attr(c, engine::names::CLASS).unwrap_or(""),
                            cs.boxs.display,
                            cs.boxs.position,
                            cs.text.visibility,
                            cs.boxs.opacity,
                            cs.text.font_size / 64,
                            cs.text.color.0,
                            cs.size.width,
                            cs.size.height,
                            cs.boxs.overflow_x,
                            cs.flex.grow,
                            cs.flex.shrink,
                            cs.flex.basis,
                            styles.pseudo(c, Pseudo::Before).map(|p| (p.boxs.display, p.text.visibility, p.size.height)),
                            styles.pseudo(c, Pseudo::After).map(|p| (p.boxs.display, p.text.visibility, p.size.height)),
                        ),
                    }
                }
            }
        }
    }
}
