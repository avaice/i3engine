//! 捨てたノードが解放され、文書のノード数が増え続けないこと
//! （Vm は 1 プロセスに同時に 1 つの前提なので、テストは 1 本にまとめて順に動かす）
use std::sync::atomic::{AtomicUsize, Ordering};

/// 捕まらなかった例外の数
static UNCAUGHT: AtomicUsize = AtomicUsize::new(0);

struct Quiet;
impl web::Embedder for Quiet {
    fn console(&mut self, _level: u8, message: &str) {
        if message.contains("Uncaught") {
            UNCAUGHT.fetch_add(1, Ordering::Relaxed);
        }
        println!("{}", message);
    }
    fn now(&mut self) -> f64 {
        0.0
    }
}

fn run(script: &str) -> (usize, usize) {
    let mut vm = i3engine_js::Vm::new(64 << 20);
    let doc = engine::parse(b"<!doctype html><body><div id=a></div>");
    let page = web::Page::new(&mut vm, doc, Box::new(Quiet));
    let before = page.doc.len();
    for _ in 0..50 {
        web::Page::run_script(&mut vm, script, "t");
    }
    web::Page::run_script(&mut vm, "", "t");
    (before, page.doc.len())
}

#[test]
fn dom_free() {
    if std::env::var("ONLY_KEPT").is_err() {
        detached_nodes_are_freed();
        replaced_children_are_freed();
        shadow_trees_are_freed();
    }
    kept_nodes_survive();
    canvases_are_forgotten();
    focus_is_forgotten();
    assert_eq!(UNCAUGHT.load(Ordering::Relaxed), 0, "uncaught exception");
}

fn detached_nodes_are_freed() {
    // ラッパーのある孤児（GC で解放）
    let (before, after) = run("for (var i = 0; i < 2000; i++) { var d = document.createElement('div'); d.appendChild(document.createTextNode('x')); d.x = [i]; }");
    assert!(after < before + 20_000, "wrapped orphans leak: {} -> {}", before, after);
}

fn replaced_children_are_freed() {
    // ラッパーのない孤児（innerHTML の置き換え）
    let (before, after) = run("var a = document.getElementById('a'); for (var i = 0; i < 200; i++) a.innerHTML = '<p>x<b>y</b></p><p>z</p><i></i><u></u>';");
    assert!(after < before + 10_000, "replaced children leak: {} -> {}", before, after);
}

fn shadow_trees_are_freed() {
    // shadow root と中身は host と一緒に解放される
    let (before, after) = run("for (var i = 0; i < 1000; i++) { var d = document.createElement('div'); d.attachShadow({ mode: 'open' }).innerHTML = '<p>x<b>y</b></p><slot></slot>'; d.appendChild(document.createElement('i')); }");
    assert!(after < before + 20_000, "shadow trees leak: {} -> {}", before, after);
}

fn kept_nodes_survive() {
    let mut vm = i3engine_js::Vm::new(64 << 20);
    vm.gc_stress = 1;
    let doc = engine::parse(b"<!doctype html><body>");
    let _page = web::Page::new(&mut vm, doc, Box::new(Quiet));
    web::Page::run_script(
        &mut vm,
        "var keep = document.createElement('div'); keep.innerHTML = '<p id=k>kept</p>'; var deep = keep.firstChild.firstChild; keep = null;
         var qs = (function () { var t = document.createElement('div'); t.innerHTML = '<a>1</a><a>2</a>'; return t.querySelectorAll('a'); })();
         var inShadow = (function () { var h = document.createElement('div'); h.attachShadow({ mode: 'open' }).innerHTML = '<p>in</p>'; return h.shadowRoot.firstChild.firstChild; })();
         var host = document.createElement('div'); host.attachShadow({ mode: 'closed' }).innerHTML = '<b>h</b><slot></slot>'; host.innerHTML = '<i>light</i>';
         var slotted = (function () { var h = document.createElement('div'); h.attachShadow({ mode: 'open' }).innerHTML = '<slot></slot>'; h.innerHTML = '<u>s</u>'; return h.firstChild; })();",
        "t",
    );
    web::Page::run_script(&mut vm, "for (var i = 0; i < 3000; i++) document.createElement('span').textContent = 'junk' + i;", "t");
    web::Page::run_script(
        &mut vm,
        "if (deep.data !== 'kept' || deep.parentNode.id !== 'k' || deep.parentNode.parentNode.tagName !== 'DIV') throw new Error('lost tree');
         if (qs.length !== 2 || qs[1].textContent !== '2' || qs[0].parentNode.childNodes.length !== 2) throw new Error('lost list');
         var r = inShadow.parentNode.parentNode;
         if (inShadow.data !== 'in' || !(r instanceof ShadowRoot) || r.host.shadowRoot !== r) throw new Error('lost shadow');
         if (host.firstChild.textContent !== 'light' || host.firstChild.assignedSlot !== null) throw new Error('lost host');
         if (slotted.assignedSlot.localName !== 'slot' || slotted.assignedSlot.getRootNode().host !== slotted.parentNode) throw new Error('lost slot');
         console.log('ok');",
        "t",
    );
}

fn focus_is_forgotten() {
    // フォーカスのあった要素を外して捨てたあと、その番号を使う要素が元の要素と混ざらない
    run("if (self.last) last.focus(); for (var i = 0; i < 2000; i++) if (!(document.createElement('p') instanceof HTMLParagraphElement)) throw new Error('mixed'); \
        document.body.textContent = ''; last = document.body.appendChild(document.createElement('input')); \
        (function () { var b = document.body.appendChild(document.createElement('button')); b.focus(); b.remove(); })();");
}

fn canvases_are_forgotten() {
    // 解放された canvas の絵は、大きさ 0 で伝わる
    let mut vm = i3engine_js::Vm::new(64 << 20);
    let _page = web::Page::new(&mut vm, engine::parse(b"<!doctype html><body>"), Box::new(Quiet));
    web::Page::run_script(&mut vm, "for (var i = 0; i < 50; i++) document.createElement('canvas').getContext('2d');", "t");
    let made: Vec<_> = web::canvas::take_changes(&mut vm).into_iter().map(|c| c.0).collect();
    assert_eq!(made.len(), 50);
    web::Page::run_script(&mut vm, "", "t");
    vm.gc();
    let gone: Vec<_> = web::canvas::take_changes(&mut vm).into_iter().filter(|c| c.1 == 0).map(|c| c.0).collect();
    assert!(gone.len() > 40 && gone.iter().all(|n| made.contains(n)), "{} canvases freed", gone.len());
}
