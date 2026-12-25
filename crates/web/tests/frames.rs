//! iframe の中の文書と、外の文書の間のやり取り
use std::cell::RefCell;
use std::rc::Rc;

use engine::NodeId;
use i3engine_js::Vm;
use web::security::{Context, Sandbox};
use web::{Page, frames};

struct Host(Rc<RefCell<Vec<String>>>);

impl web::Embedder for Host {
    fn console(&mut self, _level: u8, message: &str) {
        self.0.borrow_mut().push(message.to_string());
    }
    fn now(&mut self) -> f64 {
        0.0
    }
    fn alert(&mut self, message: &str) -> Result<(), web::Abort> {
        self.0.borrow_mut().push(format!("alert {message}"));
        if message == "stop" { Err(web::Abort) } else { Ok(()) }
    }
    fn has_frames(&mut self) -> bool {
        true
    }
    fn session_load(&mut self, origin: &str) -> Vec<(String, String)> {
        self.0.borrow_mut().push(format!("load {origin}"));
        vec![("saved".into(), "0".into())]
    }
    fn session_save(&mut self, origin: &str, items: &[(String, String)]) {
        self.0.borrow_mut().push(format!("save {origin} {items:?}"));
    }
}

struct Tab {
    vm: Box<Vm>,
    _page: Box<Page>,
}

struct Log(Rc<RefCell<Vec<String>>>);

impl Log {
    fn open(&self, html: &str, url: &str, context: Context) -> Tab {
        let mut vm = Vm::new(64 << 20);
        let page = Page::new(&mut vm, engine::parse(html.as_bytes()), Box::new(Host(self.0.clone())));
        Page::set_url(&mut vm, url);
        Page::set_security(&mut vm, context);
        Tab { vm, _page: page }
    }

    fn take(&self) -> String {
        std::mem::take(&mut *self.0.borrow_mut()).join("\n")
    }
}

impl Tab {
    fn run(&mut self, code: &str) {
        Page::run_script(&mut self.vm, code, "t");
    }

    fn frame(&mut self) -> NodeId {
        frames::list(&self.vm)[0]
    }

    // この文書の最初の iframe の中に、inner を出す
    fn hold(&mut self, inner: &mut Tab, origins: &[&str]) {
        let el = self.frame();
        // SAFETY: Vm は Box の中にあり、Tab（Vm と Page）はスクリプトの外で捨てる
        let link = unsafe { frames::link(&mut self.vm) };
        let origins: Vec<String> = origins.iter().map(|o| o.to_string()).collect();
        frames::set_parent(&mut inner.vm, "", "", &origins);
        unsafe { frames::connect(&mut inner.vm, &link, el) };
    }
}

const OUTER: &str = "<body><p id=o>outer</p><iframe id=f src=https://example.com/in></iframe></body>";
const INNER: &str = "<title>inner</title><body><p id=a class=x>one</p><p>two</p></body>";
const SITE: &str = "https://example.com";

// Vm は 1 プロセスに同時に 1 つのスレッドからだけ使う前提なので、順に動かす
fn start() -> (std::sync::MutexGuard<'static, ()>, Log) {
    static TURN: std::sync::Mutex<()> = std::sync::Mutex::new(());
    (TURN.lock().unwrap_or_else(|e| e.into_inner()), Log(Default::default()))
}

fn pair(log: &Log) -> (Tab, Tab) {
    let mut outer = log.open(OUTER, "https://example.com/", Context::default());
    let mut inner = log.open(INNER, "https://example.com/in", Context::default());
    outer.hold(&mut inner, &[SITE]);
    (outer, inner)
}

fn check(log: &Log, want: &str) {
    assert_eq!(log.take(), want.trim().lines().map(str::trim).collect::<Vec<_>>().join("\n"));
}

// iframe の中と外で、出どころが同じなら同じ Storage の中身を使う
#[test]
fn storage() {
    let (_turn, log) = start();
    let (mut outer, mut inner) = pair(&log);
    let mut nested = log.open(INNER, "https://other.test/", Context::default());
    let mut boxed = log.open(INNER, "https://example.com/in", Context { sandbox: Sandbox::parse("allow-scripts"), ..Context::default() });
    outer.hold(&mut nested, &[SITE]);
    outer.hold(&mut boxed, &[SITE]);

    outer.run("sessionStorage.a = 1; localStorage.a = 2");
    inner.run("console.log(Object.keys(sessionStorage), sessionStorage.a, localStorage.a); sessionStorage.a = 3; sessionStorage.b = 4; delete localStorage.a");
    outer.run("console.log(sessionStorage.a, sessionStorage.length, localStorage.a); sessionStorage.removeItem('saved')");
    nested.run("console.log(sessionStorage.a, localStorage.a); sessionStorage.a = 5");
    boxed.run("try { console.log(sessionStorage.a) } catch (e) { console.log(e.name) }");
    for tab in [&mut outer, &mut inner, &mut nested, &mut boxed] {
        Page::flush_storage(&mut tab.vm);
    }
    // 先に読んだ文書がなくなっても、中身は残る
    drop(outer);
    inner.run("console.log(sessionStorage.a); sessionStorage.clear(); console.log(sessionStorage.length)");
    Page::flush_storage(&mut inner.vm);
    check(
        &log,
        r##"
        load https://example.com
        ['saved', 'a'] 1 2
        3 3 undefined
        load https://other.test
        undefined undefined
        SecurityError
        save https://example.com [("a", "3"), ("b", "4")]
        save https://other.test [("saved", "0"), ("a", "5")]
        3
        0
        save https://example.com []
        "##,
    );
}

#[test]
fn same_origin() {
    let (_turn, log) = start();
    let (mut outer, mut inner) = pair(&log);

    inner.run("var shared = { n: 1, list: [1, 2, 3], add(k) { return this.n += k; } }; function twice(f) { return f(f(2)); } var Box = class { constructor(v) { this.v = v; } };");
    outer.run(
        r##"
        const f = document.querySelector("#f"), d = f.contentDocument, w = f.contentWindow;
        console.log(d.title, d.querySelectorAll("p").length, d.querySelector("#a").textContent, d.body.children[1].textContent);
        console.log(d === f.contentDocument, d === w.document, d.querySelector("#a") === d.getElementById("a"), d.defaultView === w, w.window === w);
        console.log(w.parent === window, w.top === window, w.frameElement === f, w.location.href);
        console.log([...d.querySelectorAll("p")].map((p) => p.textContent).join());
        console.log(w.shared.add(4), w.shared.n, w.shared.list.map((v) => v * 2).join(), Array.isArray(w.shared.list), Object.keys(w.shared).join());
        console.log(w.twice((v) => v * 10), typeof w.twice, new w.Box(7).v, new w.Box(1) instanceof w.Box);
        console.log("shared" in w, "nothing" in w, w.nothing, Object.hasOwn(w.shared, "n"), JSON.stringify(w.shared));
        w.made = { text: "from outer", self: window };
        d.querySelector("#a").classList.add("y");
        d.body.insertAdjacentHTML("beforeend", "<b>new</b>");
        d.querySelector("#a").id = "z";
        delete w.shared.n;
        console.log(d.querySelector("#z").className, d.body.lastChild.outerHTML, w.shared.n);
        try { d.querySelector("["); } catch (e) { console.log(e.name, e instanceof w.DOMException, e instanceof DOMException); }
        try { w.shared.list.at.call(null); } catch (e) { console.log(e.name); }
    "##,
    );
    check(
        &log,
        r##"
        inner 2 one two
        true true true true true
        true true true https://example.com/in
        one,two
        5 5 2,4,6 true n,list,add
        200 function 7 true
        true false undefined true {"n":5,"list":[1,2,3]}
        x y <b>new</b> undefined
        SyntaxError true false
        TypeError
        "##,
    );

    inner.run(
        r##"
        console.log(made.text, made.self === parent, parent.document.querySelector("#o").textContent, frameElement.id, frameElement === parent.document.querySelector("iframe"));
        parent.document.querySelector("#o").textContent = "changed";
        parent.document.querySelector("#o").addEventListener("ping", (e) => console.log("inner heard", e.type, e.detail, e.target.id));
    "##,
    );
    outer.run(r##"const o = document.querySelector("#o"); console.log(o.textContent); o.dispatchEvent(new CustomEvent("ping", { detail: 3 }));"##);
    check(&log, "from outer true outer f true\nchanged\ninner heard ping 3 o");
}

#[test]
fn microtasks() {
    let (_turn, log) = start();
    let (mut outer, mut inner) = pair(&log);
    inner.run("var later = (v) => new Promise((done) => Promise.resolve().then(() => done(v + 1)));");
    outer.run(r##"const w = document.querySelector("#f").contentWindow; (async () => { console.log("got", await w.later(1)); console.log("got", await w.later(5)); })(); console.log("first");"##);
    check(&log, "first\ngot 2\ngot 6");
}

#[test]
fn deep_calls() {
    let (_turn, log) = start();
    let (mut outer, mut inner) = pair(&log);
    inner.run("var back = (n) => parent.ping(n + 1);");
    outer.run(r##"function ping(n) { return document.querySelector("#f").contentWindow.back(n); } try { ping(0); } catch (e) { console.log(e.name); }"##);
    check(&log, "RangeError");
}

// 相手の中で打ち切られたら、呼んだ側も catch や finally を通らずに終わる
#[test]
fn aborts() {
    let (_turn, log) = start();
    let (mut outer, mut inner) = pair(&log);
    outer.run(r##"
        var w = document.querySelector("#f").contentWindow;
        function relay() { try { w.alert("stop"); } catch { console.log("caught"); } finally { console.log("finally"); } }
        try { for (;;) relay(); } catch { console.log("caught"); }
        console.log("went on");
    "##);
    check(&log, "alert stop");
    // 外 → 中 → 外 → 中
    inner.run("var bounce = () => { try { parent.relay(); } catch { console.log('caught'); } console.log('went on'); };");
    outer.run("try { w.bounce(); } catch { console.log('caught'); } console.log('went on');");
    check(&log, "alert stop");
    // 次のスクリプトは動く
    outer.run("w.alert('hi'); console.log('next');");
    check(&log, "alert hi\nnext");
}

// 打ち切られた microtask の残りは、相手の中のものも含めて、同じ checkpoint では回さない
#[test]
fn aborts_microtasks() {
    let (_turn, log) = start();
    let (mut outer, mut inner) = pair(&log);
    outer.run(r##"var w = document.querySelector("#f").contentWindow; w.document; for (let i = 0; i < 3; i++) Promise.resolve().then(() => { w.alert("stop"); console.log("went on"); });"##);
    check(&log, "alert stop");
    outer.run("");
    check(&log, "alert stop");
    outer.run("");
    check(&log, "alert stop");
    outer.run("");
    check(&log, "");
    inner.run("var queue = () => { for (let i = 0; i < 3; i++) Promise.resolve().then(() => alert('stop')); };");
    outer.run("w.queue();");
    check(&log, "alert stop");
}

// 出どころが違う文書や、出どころを持たない文書には触れない
#[test]
fn other_origins() {
    let (_turn, log) = start();
    let look = r##"
        const f = document.querySelector("#f"), w = f.contentWindow;
        console.log(f.contentDocument);
        for (const read of [() => w.document, () => w.location.href, () => { w.x = 1; }, () => "x" in w, () => Object.getOwnPropertyDescriptor(w, "document"), () => { delete w.x; }])
            try { console.log("read", read()); } catch (e) { console.log(e.name); }
    "##;
    let up = r##"console.log(frameElement); for (const read of [() => parent.document, () => top.document]) try { console.log("read", read()); } catch (e) { console.log(e.name); }"##;
    let opaque = || Context { sandbox: Sandbox::parse("allow-scripts"), ..Context::default() };
    for (outer_url, inner_url, context) in [("https://example.com/", "https://other.example/in", Context::default()), ("https://example.com/", "http://example.com/in", Context::default()), ("https://example.com/", "https://example.com/in", opaque()), ("file:///a", "file:///b", Context::default())] {
        let mut outer = log.open(OUTER, outer_url, Context::default());
        let mut inner = log.open(INNER, inner_url, context);
        outer.hold(&mut inner, &["x"]);
        // ページが組み込みを差し替えても、判定は変わらない
        outer.run("JSON.parse = () => [0, 'x']; Object.defineProperty(self, 'origin', { value: 'https://other.example' });");
        outer.run(look);
        inner.run(up);
        check(&log, "null\nSecurityError\nSecurityError\nSecurityError\nSecurityError\nread undefined\nSecurityError\nnull\nSecurityError\nSecurityError");
    }
}

// 文書が替わったら、前の文書のものには触れない
#[test]
fn replaced() {
    let (_turn, log) = start();
    let (mut outer, inner) = pair(&log);
    outer.run(r##"var f = document.querySelector("#f"), old = f.contentDocument.querySelector("#a"); console.log(old.textContent);"##);
    drop(inner);
    outer.run(r##"console.log(f.contentDocument); try { old.textContent; } catch (e) { console.log(e.name); }"##);
    let mut next = log.open("<p id=a>next</p>", "https://example.com/next", Context::default());
    outer.hold(&mut next, &[SITE]);
    outer.run(r##"try { old.textContent; } catch (e) { console.log(e.name); } console.log(f.contentDocument.querySelector("#a").textContent);"##);
    check(&log, "one\nnull\nInvalidStateError\nInvalidStateError\nnext");
}

// 親の親
#[test]
fn nested() {
    let (_turn, log) = start();
    let (mut outer, mut inner) = pair(&log);
    inner.run(r##"document.body.innerHTML = "<iframe></iframe>"; document.querySelector("iframe").src = "https://example.com/deep";"##);
    let mut deep = log.open("<p>deep</p>", "https://example.com/deep", Context::default());
    inner.hold(&mut deep, &[SITE, SITE]);
    deep.run(r##"console.log(parent.parent.document.querySelector("#o").textContent, top.document.querySelector("#o").textContent, top !== parent, parent.document.title);"##);
    outer.run(r##"console.log(document.querySelector("#f").contentDocument.querySelector("iframe").contentDocument.body.textContent);"##);
    check(&log, "outer outer true inner\ndeep");
}

// 使わなくなったものは、相手の側でも離す
#[test]
fn released() {
    let (_turn, log) = start();
    let (mut outer, mut inner) = pair(&log);
    inner.run("var made = 0, freed = 0; const watch = new FinalizationRegistry(() => freed++); function make() { const o = { big: 'x'.repeat(1000) }; watch.register(o, 0); made++; return o; }");
    outer.run(r##"var w = document.querySelector("#f").contentWindow; for (let i = 0; i < 2000; i++) w.make();"##);
    for _ in 0..3 {
        outer.vm.gc();
        Page::run_timers(&mut outer.vm);
        outer.run("0");
        inner.vm.gc();
        Page::run_timers(&mut inner.vm);
        inner.run("0");
    }
    inner.run("console.log(made, freed > 1900);");
    check(&log, "2000 true");
}

// 中の要素に focus() すると、外の文書のフォーカスは iframe に移る。出どころの違う文書からは移せない
#[test]
fn focus_moves_through_frames() {
    let (_turn, log) = start();
    let watch = "for (const type of ['focus', 'blur']) document.addEventListener(type, (e) => { console.log(document.title, type, e.target.id); Promise.resolve().then(() => console.log(document.title, 'settled')); }, true);";
    let open = |url: &str| {
        let mut outer = log.open("<title>outer</title><body><input id=o><iframe id=f src=/in></iframe>", "https://example.com/", Context::default());
        let mut inner = log.open("<title>inner</title><body><input id=i>", url, Context::default());
        outer.hold(&mut inner, &[SITE]);
        outer.run(watch);
        inner.run(watch);
        (outer, inner)
    };
    let (mut outer, mut inner) = open("https://example.com/in");
    outer.run("o.focus(); f.contentDocument.getElementById('i').focus(); console.log(document.activeElement.id, f.contentDocument.activeElement.id)");
    check(&log, "outer focus o\nouter blur o\nouter focus f\ninner focus i\nf i\nouter settled\nouter settled\nouter settled\ninner settled");
    // 中の要素にフォーカスが残っていても、外のフォーカスは戻ってくる
    outer.run("o.focus()");
    log.take();
    inner.run("i.focus()");
    check(&log, "outer blur o\nouter focus f\nouter settled\nouter settled");
    // 途中で外されたら、移さない
    outer.run("o.focus(); i = f.contentDocument.getElementById('i'); i.blur(); f.onfocus = () => i.remove()");
    log.take();
    inner.run("i.focus(); console.log(document.activeElement.tagName)");
    check(&log, "outer blur o\nouter focus f\nBODY\nouter settled\nouter settled");

    // 打った字の change も、途中で microtask を動かさない
    let (mut outer, mut inner) = open("https://example.com/in");
    outer.run("o.focus(); o.onchange = () => { console.log('change'); Promise.resolve().then(() => console.log('changed')); }");
    let o = Page::focused(&outer.vm).unwrap();
    web::host::typed(&mut outer.vm, o, Some("a"), "insertText", (1, 1, false));
    log.take();
    inner.run("i.focus(); console.log('end')");
    check(&log, "change\nouter blur o\nouter focus f\ninner focus i\nend\ninner settled\nchanged\nouter settled\nouter settled");
    // リスナーが例外を投げても同じ
    outer.run("onerror = () => { console.log('error'); return true; }; o.focus(); f.addEventListener('focus', () => { Promise.resolve().then(() => console.log('thrown')); throw 1; })");
    inner.run("i.blur()");
    log.take();
    inner.run("i.focus(); console.log('end')");
    check(&log, "outer blur o\nouter focus f\nerror\ninner focus i\nend\ninner settled\nouter settled\nouter settled\nthrown");

    let (mut outer, mut inner) = open("https://other.example/in");
    outer.run("o.focus()");
    log.take();
    inner.run("i.focus()");
    outer.run("console.log(document.activeElement.id)");
    check(&log, "inner focus i\ninner settled\no");
}

// 外の文書のリスナーが打ち切られたら、focus() を呼んだ側も打ち切る。途中で外れた iframe には移さない
#[test]
fn focus_stops_with_the_outer_page() {
    let (_turn, log) = start();
    let html = "<body><input id=o><iframe id=f src=/in></iframe>";
    let mut outer = log.open(html, "https://example.com/", Context::default());
    let mut middle = log.open(html, "https://example.com/in", Context::default());
    let mut inner = log.open("<body><input id=i>", "https://example.com/in", Context::default());
    outer.hold(&mut middle, &[SITE]);
    middle.hold(&mut inner, &[SITE, SITE]);
    outer.run("f.onfocus = () => alert('stop'); f.onblur = () => {}");
    inner.run("for (;;) { try { i.focus(); } catch { console.log('caught'); } finally { console.log('finally'); } i.blur(); parent.parent.o.focus(); }");
    check(&log, "alert stop");
    outer.run("o.focus(); f.onfocus = () => { f.contentWindow.f.remove(); }");
    middle.run("f.onfocus = () => console.log('focus on a removed frame')");
    inner.run("i.focus()");
    middle.run("console.log(document.activeElement.tagName)");
    check(&log, "BODY");
}
