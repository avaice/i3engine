//! tests/pages/net_*.html（fetch・XHR・URL・storage など）を偽のネットワークで動かし、.out と比べる
//! 絞り込み: PAGES=fetch cargo test --test net_pages
use std::cell::RefCell;
use std::rc::Rc;

#[path = "common/fakenet.rs"]
mod fakenet;

#[test]
fn net_pages() {
    let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/pages");
    let filter = std::env::var("PAGES").unwrap_or_default();
    let mut names: Vec<_> = std::fs::read_dir(&dir).unwrap().filter_map(|e| e.ok()).map(|e| e.path()).collect();
    names.sort();
    let mut failed = Vec::new();
    let mut count = 0;
    for p in names {
        let file = p.file_name().unwrap().to_string_lossy().to_string();
        if !file.starts_with("net_") || p.extension().and_then(|e| e.to_str()) != Some("html") || !file.contains(&filter) {
            continue;
        }
        let Ok(expected) = std::fs::read_to_string(p.with_extension("out")) else { continue };
        count += 1;
        let out = Rc::new(RefCell::new(String::new()));
        // 本文を JS の配列に 1 バイトずつ積むような実装なら、数 MB の応答で足りなくなる大きさ
        fakenet::run_page_heap(&std::fs::read(&p).unwrap(), dir.clone(), &file, fakenet::Out::Buf(out.clone()), 10_000.0, 64 << 20);
        let got = out.borrow().clone();
        if got != expected {
            eprintln!("--- {} ---\n{}", file, got);
            failed.push(file);
        }
    }
    assert!(failed.is_empty(), "failed: {:?} (of {})", failed, count);
}
