//! スクリプトを止めた文書（security::Context::scripting）
use std::cell::RefCell;
use std::rc::Rc;
use web::net::NetRequest;
use web::security::{Context, Sandbox};

#[derive(Default)]
struct Host {
    out: Rc<RefCell<Vec<String>>>,
}

impl web::Embedder for Host {
    fn console(&mut self, _level: u8, m: &str) {
        self.out.borrow_mut().push(m.to_string());
    }
    fn now(&mut self) -> f64 {
        0.0
    }
    fn fetch(&mut self, _id: u32, req: &NetRequest) {
        self.out.borrow_mut().push(format!("fetch {}", req.url));
    }
}

const PAGE: &str = r#"<!doctype html><link rel=modulepreload href=/preload.js>
<script>console.log('inline')</script><script src=/a.js></script><script src=/b.js async></script><script src=/c.js defer></script>
<script type=module>console.log('module')</script><script type=module src=/d.js></script><script type=text/typescript>console.log('ts')</script>
<body onload="console.log('load')"><svg onload="console.log('svg')"><script>console.log('svg script')</script></svg>
<img src=/lazy.png loading=lazy><picture><source media="(scripting: none)" srcset=/none.png><source media="(scripting)" srcset=/on.png><img src=/else.png></picture>
<p id=p onclick="console.log('click')" onfoo=1>x</p><details id=d><summary id=s>s</summary>x</details>"#;

fn run(html: &str, context: Context) -> Vec<String> {
    let out = Rc::new(RefCell::new(Vec::new()));
    let mut vm = i3engine_js::Vm::new(64 << 20);
    let _page = web::Page::new(&mut vm, engine::parse_scripting(html.as_bytes()), Box::new(Host { out: out.clone() }));
    web::Page::set_url(&mut vm, "https://a.test/");
    web::Page::set_security(&mut vm, context);
    web::Page::start(&mut vm);
    web::Page::run_timers(&mut vm);
    if html != PAGE {
        let out = out.borrow().clone();
        return out;
    }
    // ページの外（同じ出どころの外の文書など）から、要素とスクリプトを足す
    web::Page::run_script(&mut vm, r#"
        p.click(); s.click(); p.setAttribute('onclick', "console.log('changed')"); p.click();
        for (const src of ['', '/e.js']) { const e = document.createElement('script'); if (src) e.src = src; else e.textContent = "console.log('added')"; p.append(e); }
        const q = document.createElement('p'); q.setAttribute('onclick', "console.log('new')"); p.append(q); q.click();
        console.log(typeof p.onclick, d.open, ...['', ': none', ': enabled'].map((v) => matchMedia(`(scripting${v})`).matches));"#, "outside");
    web::Page::run_timers(&mut vm);
    let out = out.borrow().clone();
    out
}

// Vm は 1 つのプロセスに 1 つずつしか動かせないので、テストは 1 つにまとめる
#[test]
fn noscript() {
    stopped();
    csp();
}

fn stopped() {
    for context in [Context { noscript: true, ..Context::default() }, Context { sandbox: Sandbox::parse("allow-same-origin"), ..Context::default() }] {
        // 要素の既定の動作（details の開閉）は動く
        assert_eq!(run(PAGE, context), ["fetch https://a.test/lazy.png", "fetch https://a.test/none.png", "object true false true false"]);
    }
    let on = run(PAGE, Context { sandbox: Sandbox::parse("allow-scripts allow-same-origin"), ..Context::default() });
    for want in ["inline", "fetch https://a.test/a.js", "fetch https://a.test/preload.js", "click", "changed", "added", "fetch https://a.test/e.js", "new", "function true true false true", "fetch https://a.test/on.png"] {
        assert!(on.iter().any(|line| line == want), "{want}: {on:?}");
    }
}

// 文書を開いたあとに決める CSP が、body の onload にも効く
fn csp() {
    let html = "<body onload=\"console.log('load')\">";
    assert_eq!(run(html, Context::default()), ["load"]);
    // 関数を途中で閉じても、文書の決まりが決まる前には動かない
    let html = &html.replace("console.log('load')", "}), console.log('early'), (function () {");
    assert_eq!(run(html, Context { noscript: true, ..Context::default() }), [""; 0]);
    let mut csp = web::security::Policies::default();
    csp.add("script-src 'none'", "https://a.test/", false);
    let out = run(html, Context { csp: std::sync::Arc::new(csp), ..Context::default() });
    assert_eq!(out, ["Refused to execute inline event handler because it violates the document's Content Security Policy."]);
}
