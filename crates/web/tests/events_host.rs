//! ブラウザ側から出すイベント（web::events の fire_*）
use std::cell::{Cell, RefCell};
use std::rc::Rc;
use web::events::{self, KeyInit, MouseInit, Target};

struct Cap {
    out: Rc<RefCell<Vec<String>>>,
    clock: Rc<Cell<f64>>,
}
impl web::Embedder for Cap {
    fn console(&mut self, _level: u8, m: &str) {
        self.out.borrow_mut().push(m.to_string());
    }
    fn now(&mut self) -> f64 {
        self.clock.get()
    }
}

// Vm は 1 プロセスに同時に 1 つの前提なので、順に動かす
#[test]
fn host() {
    host_events();
    replaced_while_pressed();
    held_wheels();
}

// ページがホイールを止めるかもしれない要素
fn held_wheels() {
    let mut vm = i3engine_js::Vm::new(64 << 20);
    let html = br#"<body><div id=a><b id=a1></b></div><div id=b><b id=b1></b></div><div id=c onwheel="1"><b id=c1></b></div><div id=d><b id=d1></b></div><div id=e></div>
<script>
var a = document.getElementById("a"), b = document.getElementById("b"), d = document.getElementById("d"), e = document.getElementById("e");
a.addEventListener("wheel", function () {});
b.addEventListener("wheel", function () {}, { passive: true });
d.onwheel = function () {};
window.addEventListener("wheel", function () {});
document.addEventListener("wheel", function () {});
e.addEventListener("scroll", function () {});
function everywhere() { e.attachShadow({ mode: "open" }).addEventListener("wheel", function () {}); }
</script></body>"#;
    let cap = Cap { out: Rc::new(RefCell::new(Vec::new())), clock: Rc::new(Cell::new(0.0)) };
    let _page = web::Page::new(&mut vm, engine::parse(html), Box::new(cap));
    web::Page::run_inline_scripts(&mut vm);
    let holds = |vm: &i3engine_js::Vm, id: &str| {
        let doc = &web::page(vm).doc;
        let name = doc.atoms().get("id").unwrap();
        let node = doc.descendants(doc.root()).find(|&n| doc.attr(n, name) == Some(id)).unwrap();
        events::may_hold_wheel(web::page(vm), node)
    };
    // window と document に付けたものは、指定しなければ passive になる
    assert_eq!(["a", "a1", "b", "b1", "c1", "d1", "e"].map(|id| holds(&vm, id)), [true, true, false, false, true, true, false]);
    let g = vm.global;
    let k = vm.key_from_str("everywhere");
    let f = vm.get(g, k, g).unwrap();
    vm.call(f, g, &[]).unwrap();
    assert!(holds(&vm, "e"));
}

fn host_events() {
    let html = br#"<body><div id="a"><button id="b">x</button></div>
<script>
var b = document.getElementById("b");
b.addEventListener("click", function (e) { console.log("click", e.clientX, e.clientY, e.button, e.ctrlKey, e.isTrusted, e.detail); Promise.resolve().then(function () { console.log("microtask"); }); });
b.addEventListener("click", function (e) { console.log("click2"); });
document.addEventListener("keydown", function (e) { console.log("keydown", e.key, e.code, e.keyCode, e.shiftKey, e.repeat); e.preventDefault(); });
b.addEventListener("focus", function (e) { console.log("focus", e.relatedTarget, e.bubbles); });
document.addEventListener("focusin", function (e) { console.log("focusin", e.target.id); });
b.addEventListener("input", function (e) { console.log("input", e.data, e.inputType); });
b.addEventListener("pointerdown", function (e) { console.log("pointerdown", e.pointerType, e.pointerId, e.isPrimary); });
document.addEventListener("wheel", function (e) { console.log("wheel", e.deltaY, e.deltaMode, e.defaultPrevented); });
window.addEventListener("unhandledrejection", function (e) { console.log("unhandled", e.reason, e.promise === window.pr); e.preventDefault(); });
window.pr = Promise.resolve();
</script></body>"#;
    let out = Rc::new(RefCell::new(Vec::new()));
    let mut vm = i3engine_js::Vm::new(64 << 20);
    if let Ok(s) = std::env::var("JS_GC_STRESS") {
        vm.gc_stress = s.parse().unwrap_or(0);
    }
    let doc = engine::parse(html);
    let _page = web::Page::new(&mut vm, doc, Box::new(Cap { out: out.clone(), clock: Rc::new(Cell::new(0.0)) }));
    web::Page::run_inline_scripts(&mut vm);
    let b = {
        let g = vm.global;
        let k = vm.key_from_str("b");
        vm.get(g, k, g).unwrap()
    };
    let b = Target::Node(web::binding::node_of(&vm, b).expect("node"));
    let root = web::page(&vm).doc.root();
    assert!(events::has_listener(&mut vm, b, "click"));
    assert!(!events::has_listener(&mut vm, b, "dblclick"));
    let mi = MouseInit { client_x: 5.0, client_y: 6.0, button: 0, ctrl: true, detail: 1, ..Default::default() };
    assert!(events::fire_mouse(&mut vm, b, "click", &mi));
    let ki = KeyInit { key: "a", code: "KeyA", key_code: 65, shift: true, ..Default::default() };
    assert!(!events::fire_key(&mut vm, Target::Node(root), "keydown", &ki));
    events::fire_focus(&mut vm, b, "focus", None);
    events::fire_focus(&mut vm, b, "focusin", None);
    events::fire_input(&mut vm, b, "input", Some("z"), "insertText");
    events::fire_mouse(&mut vm, b, "pointerdown", &mi);
    events::fire_wheel(&mut vm, Target::Node(root), 0.0, 120.0, 0, &mi);
    let pr = {
        let g = vm.global;
        let k = vm.key_from_str("pr");
        vm.get(g, k, g).unwrap()
    };
    let r = vm.new_str("why");
    assert!(!events::fire_unhandled_rejection(&mut vm, pr, r));
    let got = out.borrow().join("\n");
    let want = "click 5 6 0 true true 1\nmicrotask\nclick2\nkeydown a KeyA 65 true false\nfocus null false\nfocusin b\ninput z insertText\npointerdown mouse 1 true\nwheel 120 0 false\nunhandled why true";
    assert_eq!(got, want);
}

// 押している間に要素が差し替わっても、残っている祖先に mouseup まで届く
fn replaced_while_pressed() {
    let html = br#"<body><div id="box"><i></i></div>
<script>
var box = document.getElementById("box"), on = "", log = [];
["pointerdown", "mousedown", "mouseover", "mousemove", "pointerup", "mouseup", "click"].forEach(function (t) {
  box.addEventListener(t, function (e) {
    log.push(t + ":" + e.target.localName);
    if (on.split(" ").includes(t)) box.replaceChildren(document.createElement("i"));
  });
});
</script></body>"#;
    let out = Rc::new(RefCell::new(Vec::new()));
    let mut vm = i3engine_js::Vm::new(64 << 20);
    let _page = web::Page::new(&mut vm, engine::parse(html), Box::new(Cap { out: out.clone(), clock: Rc::new(Cell::new(0.0)) }));
    web::Page::run_inline_scripts(&mut vm);
    let m = web::host::Mods::default();
    let inner = |vm: &i3engine_js::Vm| {
        let doc = &web::page(vm).doc;
        doc.descendants(doc.root()).find(|&n| doc.is_html(n, engine::names::I)).unwrap()
    };
    let mut press = |on: &str| {
        let hit = inner(&vm);
        web::host::pointer_move(&mut vm, Some(hit), 5.0, 5.0, None, &m);
        web::Page::run_script(&mut vm, &format!("on = '{on}'; log = []"), "t");
        web::host::pointer_down(&mut vm, hit, 5.0, 5.0, 0, 1, &m);
        let hit = inner(&vm);
        web::host::pointer_up(&mut vm, hit, 5.0, 5.0, 0, 1, &m);
        web::Page::run_script(&mut vm, "console.log(log.join(' ')); on = ''", "t");
        out.borrow_mut().pop().unwrap()
    };
    assert_eq!(press(""), "pointerdown:i mousedown:i pointerup:i mouseup:i click:i");
    assert_eq!(press("mousedown"), "pointerdown:i mousedown:i mouseover:i pointerup:i mouseup:i");
    assert_eq!(press("mousedown mouseover"), "pointerdown:i mousedown:i mouseover:i pointerup:div mouseup:div");
    assert_eq!(press("pointerdown pointerup"), "pointerdown:i mousedown:div mouseover:i pointerup:i mouseup:div click:div");
}
