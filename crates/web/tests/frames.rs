//! iframe の中の文書と、外の文書の間のやり取り
use std::cell::RefCell;
use std::rc::Rc;

use i3engine_js::Vm;
use web::agent::Window;
use web::security::{Context, Sandbox};
use web::{Page, frames};

type Posts = Rc<RefCell<Vec<(u32, frames::Packet)>>>;

struct Host(Rc<RefCell<Vec<String>>>, Posts);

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
    fn frame_post(&mut self, to: u32, packet: frames::Packet) {
        self.1.borrow_mut().push((to, packet));
    }
    fn random(&mut self) -> u64 {
        static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);
        NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
    }
    fn session_load(&mut self, origin: &str) -> Vec<(String, String)> {
        self.0.borrow_mut().push(format!("load {origin}"));
        vec![("saved".into(), "0".into())]
    }
    fn session_save(&mut self, origin: &str, items: &[(String, String)]) {
        self.0.borrow_mut().push(format!("save {origin} {items:?}"));
    }
}

fn new_vm() -> Box<Vm> {
    let mut vm = Vm::new(64 << 20);
    vm.gc_stress = std::env::var("JS_GC_STRESS").ok().and_then(|s| s.parse().ok()).unwrap_or(0);
    vm
}

struct Tab {
    vm: Window,
}

struct Log(Rc<RefCell<Vec<String>>>, Posts);

impl Log {
    fn host(&self) -> Host {
        Host(self.0.clone(), self.1.clone())
    }

    // 外と中の間の知らせを配る
    fn deliver(&self, outer: &mut Tab, inner: &mut Tab) {
        for _ in 0..4 {
            let posts = std::mem::take(&mut *self.1.borrow_mut());
            for (to, packet) in posts {
                if to == frames::PARENT {
                    let el = frames::list(&outer.vm)[0];
                    frames::message(&mut outer.vm, Some(Some(el)), &packet);
                } else {
                    frames::message(&mut inner.vm, None, &packet);
                }
            }
            Page::run_timers(&mut outer.vm);
            Page::run_timers(&mut inner.vm);
        }
    }

    fn open(&self, html: &str, url: &str, context: Context) -> Tab {
        Tab { vm: Window::open(new_vm(), engine::parse(html.as_bytes()), Box::new(self.host()), url, context) }
    }

    // outer の最初の iframe の中に開く
    fn inside(&self, outer: &Tab, html: &str, url: &str, context: Context, origins: &[&str]) -> Tab {
        let opener = outer.vm.opener(frames::list(&outer.vm)[0]);
        let vm = Window::open_inside(&opener, || Some(new_vm()), engine::parse(html.as_bytes()), Box::new(self.host()), url, context);
        let mut vm = vm.ok().unwrap();
        let origins: Vec<String> = origins.iter().map(|o| o.to_string()).collect();
        frames::set_parent(&mut vm, "", "", &origins);
        Tab { vm }
    }

    fn take(&self) -> String {
        std::mem::take(&mut *self.0.borrow_mut()).join("\n")
    }
}

impl Tab {
    fn run(&mut self, code: &str) {
        Page::run_script(&mut self.vm, code, "t");
    }
}

const OUTER: &str = "<body><p id=o>outer</p><iframe id=f src=https://example.com/in></iframe></body>";
const INNER: &str = "<title>inner</title><body><p id=a class=x>one</p><p>two</p></body>";
const SITE: &str = "https://example.com";

// Vm は 1 プロセスに同時に 1 つのスレッドからだけ使う前提なので、順に動かす
fn start() -> (std::sync::MutexGuard<'static, ()>, Log) {
    static TURN: std::sync::Mutex<()> = std::sync::Mutex::new(());
    (TURN.lock().unwrap_or_else(|e| e.into_inner()), Log(Default::default(), Default::default()))
}

fn pair(log: &Log) -> (Tab, Tab) {
    let outer = log.open(OUTER, "https://example.com/", Context::default());
    let inner = log.inside(&outer, INNER, "https://example.com/in", Context::default(), &[SITE]);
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
    let mut nested = log.inside(&outer, INNER, "https://other.test/", Context::default(), &[SITE]);
    let mut boxed = log.inside(&outer, INNER, "https://example.com/in", Context { sandbox: Sandbox::parse("allow-scripts"), ..Context::default() }, &[SITE]);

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
        let mut inner = log.inside(&outer, INNER, inner_url, context, &["x"]);
        assert!(!outer.vm.shares_vm(&inner.vm));
        // ページが組み込みを差し替えても、判定は変わらない
        outer.run("JSON.parse = () => [0, 'x']; Object.defineProperty(self, 'origin', { value: 'https://other.example' });");
        outer.run(look);
        inner.run(up);
        check(&log, "null\nSecurityError\nSecurityError\nSecurityError\nSecurityError\nread undefined\nSecurityError\nnull\nSecurityError\nSecurityError");
    }
}

// 文書が替わっても、取ってあった前の文書のものは使える
#[test]
fn replaced() {
    let (_turn, log) = start();
    let (mut outer, inner) = pair(&log);
    outer.run(r##"var f = document.querySelector("#f"), old = f.contentDocument.querySelector("#a"); console.log(old.textContent);"##);
    drop(inner);
    outer.run(r##"console.log(f.contentDocument, old.textContent);"##);
    let _next = log.inside(&outer, "<p id=a>next</p>", "https://example.com/next", Context::default(), &[SITE]);
    outer.run(r##"old.textContent += "!"; console.log(old.ownerDocument.title, old.textContent, old.ownerDocument === f.contentDocument, f.contentDocument.querySelector("#a").textContent);"##);
    check(&log, "one\nnull one\ninner one! false next");
}

// 親の親
#[test]
fn nested() {
    let (_turn, log) = start();
    let (mut outer, mut inner) = pair(&log);
    inner.run(r##"document.body.innerHTML = "<iframe></iframe>"; document.querySelector("iframe").src = "https://example.com/deep";"##);
    let mut deep = log.inside(&inner, "<p>deep</p>", "https://example.com/deep", Context::default(), &[SITE, SITE]);
    deep.run(r##"console.log(parent.parent.document.querySelector("#o").textContent, top.document.querySelector("#o").textContent, top !== parent, parent.document.title);"##);
    outer.run(r##"console.log(document.querySelector("#f").contentDocument.querySelector("iframe").contentDocument.body.textContent);"##);
    check(&log, "outer outer true inner\ndeep");
}

// 使わなくなったものは、相手の文書のものも片づく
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
        let mut inner = log.inside(&outer, "<title>inner</title><body><input id=i>", url, Context::default(), &[SITE]);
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
    check(&log, "change\nouter blur o\nouter focus f\ninner focus i\nend\nchanged\nouter settled\nouter settled\ninner settled");
    // リスナーが例外を投げても同じ
    outer.run("onerror = () => { console.log('error'); return true; }; o.focus(); f.addEventListener('focus', () => { Promise.resolve().then(() => console.log('thrown')); throw 1; })");
    inner.run("i.blur()");
    log.take();
    inner.run("i.focus(); console.log('end')");
    check(&log, "outer blur o\nouter focus f\nerror\ninner focus i\nend\nouter settled\nouter settled\nthrown\ninner settled");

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
    let mut middle = log.inside(&outer, html, "https://example.com/in", Context::default(), &[SITE]);
    let mut inner = log.inside(&middle, "<body><input id=i>", "https://example.com/in", Context::default(), &[SITE, SITE]);
    outer.run("f.onfocus = () => alert('stop'); f.onblur = () => {}");
    inner.run("for (;;) { try { i.focus(); } catch { console.log('caught'); } finally { console.log('finally'); } i.blur(); parent.parent.o.focus(); }");
    check(&log, "alert stop");
    outer.run("o.focus(); f.onfocus = () => { f.contentWindow.f.remove(); }");
    middle.run("f.onfocus = () => console.log('focus on a removed frame')");
    inner.run("i.focus()");
    middle.run("console.log(document.activeElement.tagName)");
    check(&log, "BODY");
}

// 外で作ったイベントを、中の要素へ送れる
#[test]
fn events_from_the_parent() {
    let (_turn, log) = start();
    let (mut outer, mut inner) = pair(&log);
    inner.run("document.querySelector('#a').addEventListener('keydown', (e) => { console.log(e.type, e.key, e.isTrusted, e.target.id, e instanceof KeyboardEvent, e instanceof parent.KeyboardEvent); e.preventDefault(); });");
    outer.run(r##"
        const a = document.querySelector("#f").contentDocument.querySelector("#a");
        a.addEventListener("ping", function (e) { console.log(e instanceof CustomEvent, e.detail.x, e.currentTarget === a, this === a, e.composedPath().length); });
        console.log(a.dispatchEvent(new KeyboardEvent("keydown", { key: "Enter", bubbles: true, cancelable: true })));
        console.log(a.dispatchEvent(new CustomEvent("ping", { detail: { x: 1 }, bubbles: true })));
        console.log(document.querySelector("#o").dispatchEvent(new (document.querySelector("#f").contentWindow.Event)("ping")));
        for (const bad of [{}, null, a, Object.create(Event.prototype)]) try { a.dispatchEvent(bad); console.log("sent"); } catch (e) { console.log(e.name); }
    "##);
    check(&log, "keydown Enter false a false true\nfalse\ntrue 1 true true 5\ntrue\ntrue\nTypeError\nTypeError\nTypeError\nTypeError");
}

// 送り主は、呼んだスクリプトの文書になる
#[test]
fn messages() {
    let (_turn, log) = start();
    let (mut outer, mut inner) = pair(&log);
    let listen = "addEventListener('message', (e) => { console.log(document.querySelector('p').id, JSON.stringify(e.data), e.origin, e.source === window, e.source === self.other, e.ports.length, e instanceof MessageEvent, e.data instanceof Object); e.ports[0]?.postMessage('back'); });";
    outer.run(&format!("var other = document.querySelector('#f').contentWindow; {listen}"));
    inner.run(&format!("var other = parent; {listen}"));
    outer.run("var c = new MessageChannel(); c.port1.onmessage = (e) => console.log('port', e.data); other.postMessage({ a: 1 }, '*', [c.port2]); other.postMessage(1, 'https://other.test/x');");
    inner.run("parent.postMessage([2], '/'); parent.other.postMessage({ b: 3 });");
    log.deliver(&mut outer, &mut inner);
    check(&log, "a {\"a\":1} https://example.com false true 1 true true\nFailed to execute 'postMessage' on 'DOMWindow': The target origin provided ('https://other.test') does not match the recipient window's origin ('https://example.com').\no [2] https://example.com false true 0 true true\na {\"b\":3} https://example.com true false 0 true true\nport back");
}

// document や Storage などの特別なオブジェクトも、呼んだ側ではなく持ち主の文書を見る
#[test]
fn exotic_objects() {
    let (_turn, log) = start();
    let (mut outer, inner) = pair(&log);
    outer.run(r##"
        const f = document.querySelector("#f"), w = f.contentWindow, d = w.document, a = d.querySelector("#a");
        a.dataset.k = "v"; a.style.color = "red";
        console.log(a.getAttribute("data-k"), a.style.length, a.style.cssText, "color" in a.style, a.classList[0], a.attributes.id.value, d.all.length === d.querySelectorAll("*").length);
        console.log(document.querySelectorAll("p").length, d.getElementsByTagName("p").length, d.getElementsByTagName("p")[1].textContent, d.forms.length);
        w.localStorage.z = 1; console.log(w.localStorage.z, localStorage.z, Object.keys(w.localStorage).join());
        // メソッドを借りても、this の文書で動く
        console.log(document.querySelector.call(d, "#a") === a, Object.getOwnPropertyDescriptor(Node.prototype, "textContent").get.call(a));
        console.log(d.createElement("p") instanceof w.HTMLElement, d.createElement("p") instanceof HTMLElement);
        for (const mix of [() => document.body.contains(a), () => document.createRange().selectNode(a), () => document.body.appendChild(a), () => a.insertBefore(document.querySelector("#o"), null)])
            try { console.log("mixed", mix()); } catch (e) { console.log(e.name); }
        console.log(a.isConnected, document.querySelector("#o").isConnected, d.body.children.length);
    "##);
    check(
        &log,
        r##"
        v 1 color: red; true x a true
        1 2 two 0
        1 1 z
        true one
        true false
        mixed false
        TypeError
        TypeError
        TypeError
        true true 2
        "##,
    );
    drop(inner);
    outer.run("console.log(a.dataset.k, d.querySelectorAll('p').length);");
    check(&log, "v 2");
}

// ページが組み込みや見えるものを差し替えても、出どころの違う文書には届かない
#[test]
fn tampering() {
    let (_turn, log) = start();
    let mut outer = log.open("<iframe id=f src=https://other.test/></iframe><iframe id=g src=/n></iframe>", "https://example.com/", Context::default());
    let mut other = log.inside(&outer, INNER, "https://other.test/", Context::default(), &[SITE]);
    let friend = outer.vm.opener(frames::list(&outer.vm)[1]);
    let mut friend = Tab { vm: Window::open_inside(&friend, || None, engine::parse(b"<p id=n>near</p>"), Box::new(log.host()), "https://example.com/n", Context::default()).ok().unwrap() };
    frames::set_parent(&mut friend.vm, "", "", &[SITE.to_string()]);
    let look = |who: &str| format!("for (const read of [() => {who}.document, () => {who}.eval('1'), () => {who}.Function('return 1')(), () => {who}.localStorage, () => {who}.location.href, () => {{ {who}.x = 1; }}]) try {{ console.log('read', read()); }} catch (e) {{ console.log(e.name); }}");
    let sealed = "SecurityError\n".repeat(6);
    for tamper in [
        "0",
        "Proxy = function (target) { return target; }; Reflect.get = Reflect.has = Reflect.apply = Object.is = () => true",
        "for (const name of ['origin', 'location', 'parent']) try { Object.defineProperty(self, name, { get: () => ({ origin: 'https://other.test', href: 'https://other.test/' }) }); } catch {}",
        "Object.defineProperty(Node.prototype, 'isConnected', { get: () => true }); String.prototype.split = () => ['allow-same-origin']",
        "Object.hasOwn = () => true",
    ] {
        outer.run(tamper);
        friend.run(tamper);
        other.run(tamper);
        outer.run(&look("document.querySelector('#f').contentWindow"));
        check(&log, &sealed);
        // 出どころが同じ隣の文書からも、違う文書には届かない
        friend.run(&look("top.document.querySelector('#f').contentWindow"));
        check(&log, &sealed);
        other.run(&look("top"));
        check(&log, &sealed);
    }
    // 表の中身を差し替えても、手に入るのはページが自分で返したものだけ
    outer.run("WeakMap.prototype.get = () => ({ document: 'own' }); console.log(document.querySelector('#f').contentWindow.document, document.querySelector('#f').contentDocument);");
    check(&log, "own null");
}

// 片づけた文書の番号を使い回しても、前の文書のものが新しい文書に届かない
#[test]
fn reused() {
    let (_turn, log) = start();
    let (mut outer, inner) = pair(&log);
    outer.run("var f = document.querySelector('#f'), keep = [];");
    drop(inner);
    for i in 0..40 {
        let mut next = log.inside(&outer, &format!("<p id=a>{i}</p>"), "https://example.com/in", Context::default(), &[SITE]);
        next.run("var late = () => document.querySelector('#a').textContent; setTimeout(() => console.log('late'), 0); Promise.resolve().then(() => {});");
        if i % 10 == 0 {
            outer.run("keep.push([f.contentWindow.late, f.contentDocument.querySelector('#a')]);");
        } else {
            outer.run("f.contentWindow.late();");
        }
        drop(next);
        outer.vm.gc();
    }
    outer.run("console.log(keep.map(([late, a]) => late() + a.textContent).join());");
    check(&log, "00,1010,2020,3030");
    assert!(outer.vm.realm_count() <= 7, "{}", outer.vm.realm_count());
}

// eval の許可は、呼んだ側ではなく eval の持ち主の文書で決まる
#[test]
fn eval_policy() {
    let (_turn, log) = start();
    let mut csp = web::security::Policies::default();
    csp.add("script-src 'unsafe-inline'", "https://example.com/in", false);
    let mut outer = log.open(OUTER, "https://example.com/", Context::default());
    let mut inner = log.inside(&outer, INNER, "https://example.com/in", Context { csp: std::sync::Arc::new(csp), ..Context::default() }, &[SITE]);
    let look = "for (const read of [() => eval('1'), () => Function('return 2')(), () => other().eval('3'), () => other().Function('return 4')()]) try { console.log(read()); } catch (e) { console.log(e.name); }";
    outer.run(&format!("var other = () => document.querySelector('#f').contentWindow; {look}"));
    inner.run(&format!("var other = () => parent; {look}"));
    check(&log, "1\n2\nEvalError\nEvalError\nEvalError\nEvalError\n3\n4");
}

// 片づけた文書を、microtask の途中や、その文書のものを使っている途中の GC が捨てても壊れない
#[test]
fn collected_while_running() {
    let (_turn, log) = start();
    let (mut outer, inner) = pair(&log);
    let fill = "const fill = () => { for (let i = 0; i < 300000; i++) ({ i, s: 'x' + i }); };";
    outer.run(&format!("{fill} var f = document.querySelector('#f'), a = f.contentDocument.querySelector('#a'), send = f.contentWindow.EventTarget.prototype.dispatchEvent;"));
    drop(inner);
    // a を持つのは、呼んでいる途中のものだけになる
    outer.run("a.addEventListener('go', (e) => { e = null; a = null; send = null; fill(); fill(); console.log('went'); }); send.call(a, new Event('go')); console.log('back');");
    outer.run("Promise.resolve().then(fill).then(fill).then(() => console.log('settled'));");
    check(&log, "went\nback\nsettled");
    outer.run("fill()");
    outer.vm.gc();
    outer.vm.gc();
    assert_eq!(outer.vm.realm_count(), 1);
}

// 経路のノードの番号は、送った先の文書のものとして読む
#[test]
fn paths_of_events_from_the_parent() {
    let (_turn, log) = start();
    let (mut outer, inner) = pair(&log);
    outer.run(r##"
        const f = document.querySelector("#f"), d = f.contentDocument, a = d.querySelector("#a");
        for (let i = 0; i < 1000; i++) d.body.append(d.createElement("b"));
        const last = d.body.lastChild, ids = (path) => path.map((n) => n === f.contentWindow ? "window" : n === window ? "outer" : n.nodeName).join();
        last.addEventListener("ping", (e) => console.log(ids(e.composedPath()), e.composedPath()[0] === last, e.composedPath() instanceof Array));
        last.dispatchEvent(new Event("ping", { bubbles: true }));
        f.contentWindow.addEventListener("ping", (e) => console.log(ids(e.composedPath())));
        f.contentWindow.dispatchEvent(new Event("ping"));
        // 途中で外の文書へも送る
        a.addEventListener("click", (e) => { console.log(e.offsetX, e.offsetY, e.pageX); document.body.dispatchEvent(new f.contentWindow.Event("ping")); console.log(ids(e.composedPath())); });
        document.body.addEventListener("ping", (e) => console.log(ids(e.composedPath())));
        a.dispatchEvent(new MouseEvent("click", { clientX: 3, clientY: 4 }));
    "##);
    drop(inner);
    outer.run("last.dispatchEvent(new Event('ping', { bubbles: true }))");
    let path = "B,BODY,HTML,#document,window";
    check(&log, &format!("{path} true true\nwindow\n3 4 3\nBODY,HTML,#document,outer\nP,BODY,HTML,#document,window\n{path} true true\n{path}"));
}

// 仕様の組み込み関数は、this が別の文書のものでも、関数自身の Realm で動く
#[test]
fn builtins_keep_their_realm() {
    let (_turn, log) = start();
    let (mut outer, _inner) = pair(&log);
    outer.run(r##"
        const w = document.querySelector("#f").contentWindow, list = w.document.querySelectorAll("p");
        const out = [].slice.call(list);
        console.log(out instanceof Array, out.length, out[0] === list[0], Array.prototype.map.call(list, (p) => p.id) instanceof Array, w.Array.prototype.slice.call(list) instanceof w.Array);
        try { Map.prototype.get.call(list, 1); } catch (e) { console.log(e instanceof TypeError); }
        console.log(Object.prototype.toString.call(list), Object.prototype.hasOwnProperty.call(list, 1), document.querySelector.call(w.document, "#a") === list[0]);
    "##);
    check(&log, "true 2 true true true\ntrue\n[object NodeList] true true");
}

// マイクロタスクの例外と reject は、マイクロタスクを回し始めた文書ではなく、その関数や Promise の文書に知らせる
#[test]
fn errors_of_microtasks() {
    let (_turn, log) = start();
    let (mut outer, mut inner) = pair(&log);
    let listen = |name: &str| format!("addEventListener('error', (e) => {{ console.log('{name} error', e.error); e.preventDefault(); }}); addEventListener('unhandledrejection', (e) => {{ console.log('{name} reject', e.reason); e.preventDefault(); }});");
    outer.run(&listen("outer"));
    inner.run(&listen("inner"));
    inner.run("async function late(v) { await 0; throw v; } function queued(v) { queueMicrotask(() => { throw v; }); } function chained(v) { Promise.resolve().then(() => { throw v; }).then(() => {}); } function plain(v) { Promise.resolve().then(() => { throw v; }); } async function* gen(v) { await 0; throw v; } const thrower = (v) => { throw v; };");
    outer.run("var w = document.querySelector('#f').contentWindow; w.late(1);");
    outer.run("w.queued(2);");
    outer.run("w.chained(3);");
    outer.run("w.plain(4);");
    outer.run("Promise.resolve(5).then(w.eval('thrower'));");
    outer.run("w.gen(6).next();");
    inner.run("parent.queueMicrotask(() => { throw 7; }); parent.Promise.reject(8);");
    outer.run("(async () => { await 0; throw 9; })();");
    let shadow = "new ShadowRealm().evaluate('queueMicrotask(() => { throw 10; }); 0');";
    outer.run(shadow);
    inner.run(shadow);
    check(&log, "inner reject 1\ninner error 2\ninner reject 3\ninner reject 4\nouter reject 5\ninner reject 6\ninner error 7\nouter reject 8\nouter reject 9\nouter error 10\ninner error 10");
}

// iframe の中の canvas は、外のスクリプトからも中のスクリプトからも同じに使える
#[test]
fn canvas_inside() {
    let (_turn, log) = start();
    let (mut outer, mut inner) = pair(&log);
    let draw = r##"
        const draw = (w) => {
            const d = w.document, x = d.body.appendChild(d.createElement("canvas")).getContext("2d"), at = (px, py) => x.getImageData(px, py, 1, 1).data.join();
            const g = x.createLinearGradient(0, 0, 1, 0), m = x.measureText("abc"), p = new w.Path2D("M20 0 h10 v10 h-10 z");
            g.addColorStop(0, "red"); g.addColorStop(1, "red");
            x.fillStyle = g; x.fillRect(0, 0, 10, 10);
            p.rect(40, 0, 10, 10); x.fillStyle = "lime"; x.fill(p);
            console.log(x.fillStyle, at(5, 5), at(25, 5), at(45, 5), at(35, 5), x.isPointInPath(p, 45, 5));
            console.log(m instanceof w.TextMetrics, typeof m.width, m.width === x.measureText("abc").width, x instanceof w.CanvasRenderingContext2D);
            return [x, m];
        };
    "##;
    outer.run(&format!("{draw} const [x, m] = draw(document.querySelector('#f').contentWindow); draw(window);"));
    outer.run("console.log(typeof Object.getOwnPropertyDescriptor(TextMetrics.prototype, 'width').get.call(m));");
    inner.run(&format!("{draw} draw(window); draw(parent);"));
    drop(inner);
    outer.run("x.fillRect(60, 0, 5, 5); console.log(x.getImageData(62, 2, 1, 1).data.join(), typeof m.width);");
    let drawn = "#00ff00 255,0,0,255 0,255,0,255 0,255,0,255 0,0,0,0 true\ntrue number true true";
    check(&log, &format!("{drawn}\n{drawn}\nnumber\n{drawn}\n{drawn}\n0,255,0,255 number"));
}

// 捨てたあとに初めて使っても、crypto の値は決まったものにならない
#[test]
fn random_after_closing() {
    let (_turn, log) = start();
    let mut ids = Vec::new();
    for _ in 0..2 {
        let (mut outer, inner) = pair(&log);
        outer.run("var c = document.querySelector('#f').contentWindow.crypto;");
        drop(inner);
        outer.run("console.log(c.randomUUID())");
        ids.push(log.take());
    }
    assert_eq!(ids[0].len(), 36);
    assert_ne!(ids[0], ids[1]);
}

// 捨てた文書の localStorage を初めて使っても、外の文書の保存データを空のもので置き換えない
#[test]
fn storage_after_closing() {
    let (_turn, log) = start();
    let (mut outer, inner) = pair(&log);
    outer.run("var s = document.querySelector('#f').contentWindow.sessionStorage;");
    drop(inner);
    outer.run("console.log(s.saved); s.lost = 1;");
    outer.run("console.log(sessionStorage.saved, sessionStorage.lost); sessionStorage.kept = 1;");
    Page::flush_storage(&mut outer.vm);
    // 外の文書が先に読んでいれば、捨てたあとも同じ中身を使う
    let inner = log.inside(&outer, INNER, "https://example.com/in", Context::default(), &[SITE]);
    outer.run("s = document.querySelector('#f').contentWindow.sessionStorage;");
    drop(inner);
    outer.run("console.log(s.kept); s.late = 2; console.log(sessionStorage.late);");
    Page::flush_storage(&mut outer.vm);
    check(&log, "undefined\nload https://example.com\n0 undefined\nsave https://example.com [(\"saved\", \"0\"), (\"kept\", \"1\")]\n1\n2\nsave https://example.com [(\"saved\", \"0\"), (\"kept\", \"1\"), (\"late\", \"2\")]");
}

// 外の文書を捨てたあとの Opener は、別の Vm に開く
#[test]
fn opener_of_a_closed_document() {
    let (_turn, log) = start();
    let (outer, inner) = pair(&log);
    let middle = log.inside(&outer, OUTER, "https://example.com/in", Context::default(), &[SITE]);
    let opener = middle.vm.opener(frames::list(&middle.vm)[0]);
    drop(middle);
    let late = Window::open_inside(&opener, || Some(new_vm()), engine::parse(INNER.as_bytes()), Box::new(log.host()), "https://example.com/in", Context::default()).ok().unwrap();
    assert!(inner.vm.shares_vm(&outer.vm) && !late.shares_vm(&outer.vm));
}

// 捨てた文書は、JS がほとんど動かなくても、大きさに応じて早めに解放する
#[test]
fn big_documents_are_freed_early() {
    let (_turn, log) = start();
    for fill in [
        "for (let i = 0; i < 4; i++) { const c = document.body.appendChild(document.createElement('canvas')); c.width = c.height = 1000; c.getContext('2d').fillRect(0, 0, 9, 9); }",
        "var p = new Path2D(); for (let i = 0; i < 400000; i++) p.lineTo(i, i);",
    ] {
        let (mut outer, mut inner) = pair(&log);
        inner.run(fill);
        drop(inner);
        let gcs = outer.vm.heap.gc_count;
        outer.run("document.querySelector('#f').remove(); 0");
        outer.run("({})");
        assert!(outer.vm.heap.gc_count > gcs, "{fill}");
        // その GC では、前に使った値が Rust のスタックに残っていて、生き残ることがある
        outer.vm.stack_base = 0;
        outer.vm.gc();
        assert_eq!(outer.vm.realm_count(), 1, "{fill}");
    }
}
