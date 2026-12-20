// 実物のページで、スタイルシートの解析とスタイル計算の速さ・メモリ量を表示する
//   python3 tools/fetch-pages.py && cargo run --release --example cssbench [-- ページ名 [回数]]

use std::time::Instant;

use engine::NodeKind;
use engine::css::{Env, Origin, Pseudo, States, StyleSheets, StyleSource, style_sources, style_text};

fn main() {
    let mut args = std::env::args().skip(1);
    let only = args.next().filter(|a| a != "all");
    let runs: usize = args.next().and_then(|s| s.parse().ok()).unwrap_or(10);
    let verbose = std::env::var("VERBOSE").is_ok();
    let dir = concat!(env!("CARGO_MANIFEST_DIR"), "/target/testdata/pages");
    let Ok(entries) = std::fs::read_dir(dir) else {
        eprintln!("no data (run tools/fetch-pages.py)");
        return;
    };
    let mut names: Vec<String> = entries.flatten().map(|e| e.file_name().to_string_lossy().to_string()).collect();
    names.sort();
    for name in names {
        if only.as_ref().is_some_and(|o| *o != name) {
            continue;
        }
        let Ok(html) = std::fs::read(format!("{dir}/{name}/page.html")) else { continue };
        let doc = engine::parse(&html);
        // 文書が読み込むスタイルシートを、文書順に集める
        let mut css: Vec<(String, Option<String>)> = Vec::new();
        let mut link = 0;
        for src in style_sources(&doc) {
            match src {
                StyleSource::Link { media, .. } => {
                    let text = std::fs::read(format!("{dir}/{name}/{link}.css")).unwrap_or_default();
                    css.push((String::from_utf8_lossy(&text).to_string(), media.map(str::to_string)));
                    link += 1;
                }
                StyleSource::Inline { node, media } => css.push((style_text(&doc, node), media.map(str::to_string))),
            }
        }
        let css_bytes: usize = css.iter().map(|c| c.0.len()).sum();
        let elements = (0..doc.len()).filter(|&i| doc.kind(engine::NodeId::from_index(i)) == NodeKind::Element).count();
        let build = || {
            let mut sheets = StyleSheets::with_ua();
            for (text, media) in &css {
                sheets.add(text, Origin::Author, media.as_deref());
            }
            sheets
        };
        let env = Env { width: 1280, height: 800, ..Env::default() };
        let best = |f: &mut dyn FnMut()| {
            let mut best = f64::MAX;
            for _ in 0..runs {
                let t = Instant::now();
                f();
                best = best.min(t.elapsed().as_secs_f64());
            }
            best
        };
        let parse = best(&mut || {
            std::hint::black_box(build());
        });
        let sheets = build();
        let index = best(&mut || {
            std::hint::black_box(sheets.cascade(&env).rule_count());
        });
        let cascade = sheets.cascade(&env);
        let compute = best(&mut || {
            std::hint::black_box(cascade.compute(&doc, &States::default()).unique());
        });
        let styles = cascade.compute(&doc, &States::default());
        let st = styles.stats();
        let (rules, decls) = sheets.counts();
        let mb = css_bytes as f64 / 1048576.0;
        println!(
            "{name}: html {:.2} MB, {} elements, css {:.0} KB in {} sheets ({} rules, {} declarations, {} imports)",
            html.len() as f64 / 1048576.0,
            elements,
            css_bytes as f64 / 1024.0,
            css.len(),
            rules,
            decls,
            sheets.imports().count(),
        );
        println!(
            "  parse css {:7.2} ms ({:6.1} MB/s)  index {:6.2} ms ({} selectors)  sheets {:.0} KB",
            parse * 1e3,
            mb / parse,
            index * 1e3,
            cascade.rule_count(),
            sheets.memory() as f64 / 1024.0
        );
        println!(
            "  compute   {:7.2} ms ({:5.0} ns/element)  styled {} shared {} reused {} cascaded {}  unique {}  styles {:.0} KB",
            compute * 1e3,
            compute * 1e9 / st.elements.max(1) as f64,
            st.elements,
            st.shared,
            st.reused,
            st.cascaded,
            styles.unique(),
            styles.memory() as f64 / 1024.0
        );
        println!(
            "  selector tests {} (rejected before matching {})  not shareable: sibling {} children {} ancestor {}  shapes {} chains {}",
            st.matched, st.rejected, st.by_sibling, st.by_children, st.by_ancestor, st.shapes, st.chains
        );
        if std::env::var("CHECK").is_ok() {
            // 結果の使い回しをしない計算と、全要素で同じになること
            let plain = cascade.compute_plain(&doc, &States::default());
            let mut diff = 0;
            for i in 0..doc.len() {
                let n = engine::NodeId::from_index(i);
                let same = |a: Option<engine::css::Style>, b: Option<engine::css::Style>| match (a, b) {
                    (None, None) => true,
                    (Some(a), Some(b)) => {
                        a.text == b.text
                            && a.boxs == b.boxs
                            && a.size == b.size
                            && a.border == b.border
                            && a.flex == b.flex
                            && a.grid == b.grid
                    }
                    _ => false,
                };
                let ok = same(styles.get(n), plain.get(n))
                    && same(styles.pseudo(n, Pseudo::Before), plain.pseudo(n, Pseudo::Before))
                    && same(styles.pseudo(n, Pseudo::After), plain.pseudo(n, Pseudo::After));
                if !ok {
                    diff += 1;
                    if diff <= 5 {
                        println!("  DIFF node {i} <{}>", doc.atoms().name(doc.tag(n)));
                    }
                }
            }
            println!("  check: {} nodes differ from the plain computation ({} cascades)", diff, plain.stats().cascaded);
        }
        let u = sheets.unsupported();
        let mut props: Vec<(&String, &u32)> = u.properties.iter().collect();
        props.sort_by(|a, b| b.1.cmp(a.1));
        let total: u32 = props.iter().map(|p| *p.1).sum();
        let top: Vec<String> =
            props.iter().take(if verbose { 200 } else { 12 }).map(|(n, c)| format!("{n} {c}")).collect();
        println!("  unknown properties: {} kinds, {} declarations: {}", props.len(), total, top.join(", "));
        let vals: Vec<String> = u.values.iter().map(|(n, c)| format!("{n} {c}")).collect();
        let (skipped, bad) = sheets.skipped();
        let sk: Vec<String> = skipped.iter().map(|(n, c)| format!("@{n} {c}")).collect();
        println!("  unparsed values: {}", vals.join(", "));
        if verbose {
            for (name, value) in &u.samples {
                println!("    {name}: {value}");
            }
        }
        println!("  skipped rules: {}  invalid selectors: {bad}", sk.join(", "));
    }
}
