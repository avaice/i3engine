//! tests/pages/*.html を動かして、console の出力が同名の .out と同じか調べる
//! 絞り込み: PAGES=events cargo test --test pages
use std::cell::{Cell, RefCell};
use std::rc::Rc;

struct Capture {
    clock: Rc<Cell<f64>>,
    out: Rc<RefCell<String>>,
    /// スクロール位置（ノードの番号。usize::MAX はビューポート）
    scroll: Vec<(usize, f64, f64)>,
}

/// 決まった値の箱: data-box="x y 幅 高さ [ボーダー はみ出した幅 高さ pos]"（ビューポート基準。pos は static / relative / fixed）
fn test_box(doc: &engine::Document, n: engine::NodeId) -> Option<web::geometry::LayoutBox> {
    let a = doc.atoms().get("data-box")?;
    let v: Vec<&str> = doc.attr(n, a)?.split_whitespace().collect();
    let f = |i: usize| v.get(i).and_then(|s| s.parse::<f64>().ok()).unwrap_or(0.0);
    let (w, h, b) = (f(2), f(3), f(4));
    let pos = v.get(7).copied().unwrap_or("static");
    Some(web::geometry::LayoutBox {
        x: f(0),
        y: f(1),
        width: w,
        height: h,
        border_top: b,
        border_left: b,
        client_width: w - 2.0 * b,
        client_height: h - 2.0 * b,
        scroll_width: f(5).max(w - 2.0 * b),
        scroll_height: f(6).max(h - 2.0 * b),
        positioned: pos != "static",
        fixed: pos == "fixed",
        ..Default::default()
    })
}

impl web::Embedder for Capture {
    fn console(&mut self, level: u8, message: &str) {
        let mut o = self.out.borrow_mut();
        match level {
            0 => o.push_str(message),
            1 => o.push_str(&format!("[warn] {}", message)),
            _ => o.push_str(&format!("[error] {}", message)),
        }
        o.push('\n');
    }
    fn now(&mut self) -> f64 {
        self.clock.get()
    }
    fn environment(&mut self) -> web::location::Environment {
        let (x, y) = self.scroll_position_of(usize::MAX);
        web::location::Environment { scroll_x: x, scroll_y: y, ..Default::default() }
    }
    fn layout_box(&mut self, doc: &engine::Document, node: engine::NodeId) -> Option<web::geometry::LayoutBox> {
        let b = test_box(doc, node)?;
        // 要素のスクロールは箱を動かさないことにし、ビューポートのスクロールだけ引く
        let (sx, sy) = self.scroll_position_of(usize::MAX);
        Some(web::geometry::LayoutBox { x: b.x - sx, y: b.y - sy, ..b })
    }
    fn computed_style(&mut self, doc: &engine::Document, node: engine::NodeId, pseudo: &str, name: &str) -> String {
        match name {
            "display" if test_box(doc, node).is_none() => "none".into(),
            "display" => "block".into(),
            "color" if pseudo.is_empty() => "rgb(0, 0, 0)".into(),
            "margin-top" | "margin-right" | "margin-bottom" | "margin-left" => "0px".into(),
            _ => String::new(),
        }
    }
    fn scroll_position(&mut self, _doc: &engine::Document, node: Option<engine::NodeId>) -> (f64, f64) {
        self.scroll_position_of(node.map_or(usize::MAX, |n| n.index()))
    }
    fn scroll_to(&mut self, _doc: &engine::Document, node: Option<engine::NodeId>, x: f64, y: f64, _smooth: bool) -> (f64, f64) {
        let k = node.map_or(usize::MAX, |n| n.index());
        self.scroll.retain(|e| e.0 != k);
        self.scroll.push((k, x.max(0.0), y.max(0.0)));
        (0.0, 0.0)
    }
    fn hit_test(&mut self, doc: &engine::Document, x: f64, y: f64) -> Vec<engine::NodeId> {
        let (sx, sy) = self.scroll_position_of(usize::MAX);
        let (x, y) = (x + sx, y + sy);
        let mut hits: Vec<_> = doc.descendants(doc.root()).filter(|&n| test_box(doc, n).is_some_and(|b| x >= b.x && y >= b.y && x < b.x + b.width && y < b.y + b.height)).collect();
        hits.reverse();
        hits
    }
    fn submit_form(&mut self, doc: &engine::Document, form: engine::NodeId, submitter: Option<engine::NodeId>, _replace: bool) {
        let id = |n: engine::NodeId| doc.attr(n, engine::names::ID).unwrap_or("").to_string();
        self.console(0, &format!("[submit_form] {} {}", id(form), submitter.map(id).unwrap_or_default()));
    }
}

impl Capture {
    fn scroll_position_of(&self, k: usize) -> (f64, f64) {
        self.scroll.iter().find(|e| e.0 == k).map_or((0.0, 0.0), |e| (e.1, e.2))
    }
}

fn run(html: &[u8]) -> String {
    let limit = 10_000.0;
    let clock = Rc::new(Cell::new(0.0));
    let out = Rc::new(RefCell::new(String::new()));
    let mut vm = i3engine_js::Vm::new(256 << 20);
    if let Ok(s) = std::env::var("JS_GC_STRESS") {
        vm.gc_stress = s.parse().unwrap_or(0);
    }
    if let Some(n) = std::env::var("JS_STREAM_MIN").ok().and_then(|s| s.parse().ok()) {
        vm.stream_min = n;
    }
    let doc = engine::parse_scripting(html);
    let _page = web::Page::new(&mut vm, doc, Box::new(Capture { clock: clock.clone(), out: out.clone(), scroll: Vec::new() }));
    web::Page::run_inline_scripts(&mut vm);
    web::events::fire_dom_content_loaded(&mut vm);
    web::events::fire_load(&mut vm);
    while clock.get() < limit {
        web::Page::run_animation_frames(&mut vm);
        web::Page::run_timers(&mut vm);
        match web::Page::next_deadline(&vm) {
            Some(t) => clock.set(t.max(clock.get() + 1.0).min(limit)),
            None => break,
        }
    }
    let s = out.borrow().clone();
    s
}

#[test]
fn pages() {
    let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/pages");
    let filter = std::env::var("PAGES").unwrap_or_default();
    let mut names: Vec<_> = std::fs::read_dir(&dir).unwrap().filter_map(|e| e.ok()).map(|e| e.path()).collect();
    names.sort();
    let mut failed = Vec::new();
    let mut count = 0;
    for p in names {
        if p.extension().and_then(|e| e.to_str()) != Some("html") || p.file_name().unwrap().to_string_lossy().starts_with("net_") {
            continue;
        }
        let name = p.file_stem().unwrap().to_string_lossy().to_string();
        if !name.contains(&filter) {
            continue;
        }
        let Ok(expected) = std::fs::read_to_string(p.with_extension("out")) else { continue };
        count += 1;
        let got = run(&std::fs::read(&p).unwrap());
        if got != expected {
            eprintln!("--- {} ---\n{}", name, got);
            failed.push(name);
        }
    }
    assert!(failed.is_empty(), "failed: {:?} (of {})", failed, count);
}
