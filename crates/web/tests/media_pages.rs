//! tests/media/*.html（MediaSource で再生）を動かし、.out と比べる。
//! 素材は crates/mp4/target/testdata（crates/mp4/tools/gen_testdata.sh で作る）。なければスキップ
use std::cell::RefCell;
use std::rc::Rc;

#[path = "common/fakenet.rs"]
mod fakenet;

#[test]
fn media_pages() {
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../mp4/target");
    if !root.join("testdata/frag_video_init.mp4").exists() {
        eprintln!("crates/mp4/target/testdata がないのでスキップ");
        return;
    }
    // http://testdata/<名前> を素材の置き場から返す
    unsafe { std::env::set_var("SITE_ROOT", &root) };
    let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/media");
    let mut names: Vec<_> = std::fs::read_dir(&dir).unwrap().filter_map(|e| e.ok()).map(|e| e.path()).collect();
    names.sort();
    let mut failed = Vec::new();
    for p in names {
        if p.extension().and_then(|e| e.to_str()) != Some("html") {
            continue;
        }
        let file = p.file_name().unwrap().to_string_lossy().to_string();
        let Ok(expected) = std::fs::read_to_string(p.with_extension("out")) else { continue };
        let out = Rc::new(RefCell::new(String::new()));
        fakenet::run_page_heap(&std::fs::read(&p).unwrap(), dir.clone(), &file, fakenet::Out::Buf(out.clone()), 30_000.0, 64 << 20);
        let got = out.borrow().clone();
        if got != expected {
            eprintln!("--- {} ---\n{}", file, got);
            failed.push(file);
        }
    }
    assert!(failed.is_empty(), "failed: {:?}", failed);
}
