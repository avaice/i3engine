//! 時間がたったら移動する文書（<meta http-equiv=refresh> と Refresh ヘッダー）と、読み込み中のフォームの送信
use std::cell::{Cell, RefCell};
use std::rc::Rc;
use web::security::{Context, Sandbox};

#[derive(Clone, Default)]
struct Host {
    out: Rc<RefCell<Vec<String>>>,
    now: Rc<Cell<f64>>,
}

impl web::Embedder for Host {
    fn console(&mut self, _level: u8, m: &str) {
        self.out.borrow_mut().push(m.to_string());
    }
    fn now(&mut self) -> f64 {
        self.now.get()
    }
    fn navigate(&mut self, url: &str, replace: bool) {
        self.out.borrow_mut().push(format!("{url} {replace}"));
    }
    fn history_go(&mut self, delta: i32) {
        self.out.borrow_mut().push(format!("go {delta}"));
    }
    fn submit_form(&mut self, _doc: &engine::Document, _form: engine::NodeId, _submitter: Option<engine::NodeId>, replace: bool) {
        self.out.borrow_mut().push(format!("submit {replace}"));
    }
}

/// html を開き、seconds 秒の後までに頼まれたこと。after は load の後で動かす
fn open(header: Option<&str>, html: &str, context: Context, after: &str, seconds: f64) -> Vec<String> {
    let host = Host::default();
    let mut vm = i3engine_js::Vm::new(64 << 20);
    let _page = web::Page::new(&mut vm, engine::parse_scripting(html.as_bytes()), Box::new(host.clone()));
    web::Page::set_url(&mut vm, "https://a.test/dir/");
    let entry = |url: &str| web::location::HistoryEntry { url: url.into(), state: String::new(), manual: false };
    web::Page::set_history(&mut vm, 1, &[entry("https://a.test/dir/#1"), entry("https://a.test/dir/")], 1, 0);
    web::Page::set_security(&mut vm, context);
    if let Some(header) = header {
        web::Page::set_refresh(&mut vm, header);
    }
    host.now.set(1000.0);
    web::Page::start(&mut vm);
    if !after.is_empty() {
        web::Page::run_script(&mut vm, after, "after");
    }
    host.now.set(1000.0 + seconds * 1000.0 - 1.0);
    web::Page::run_timers(&mut vm);
    let early: Vec<String> = host.out.borrow().iter().filter(|line| !line.starts_with("submit")).cloned().collect();
    assert!(early.is_empty() || html.contains("<script>"), "{html} {early:?}");
    host.now.set(1000.0 + seconds * 1000.0);
    web::Page::run_timers(&mut vm);
    let out = host.out.take();
    web::Page::run_timers(&mut vm);
    assert!(host.out.take().is_empty(), "{html}"); // 1 回だけ
    out
}

// Vm は 1 つのプロセスに 1 つずつしか動かせないので、テストは 1 つにまとめる
#[test]
fn refresh() {
    let plain = |html: &str, seconds: f64| open(None, html, Context::default(), "", seconds);
    let go = |url: &str| vec![format!("{url} true")];
    const META: &str = "<meta http-equiv=Refresh content='2; url=next'>";
    assert_eq!(plain(META, 2.0), go("https://a.test/dir/next"));
    assert_eq!(plain("<meta http-equiv=refresh content=0><p>", 0.0), go("https://a.test/dir/"));
    assert_eq!(plain("<base href=/b/><meta http-equiv=refresh content='1;x'><meta http-equiv=refresh content='0;y'>", 1.0), go("https://a.test/b/x"));
    for html in ["<meta http-equiv=refresh content='0;url=javascript:alert(1)'>", "<meta http-equiv=refresh>", "<noscript><meta http-equiv=refresh content='0;x'></noscript>"] {
        assert!(plain(html, 1.0).is_empty(), "{html}");
    }
    // 行き先に効く <base> は、meta より前のもの。ヘッダーには効かない
    assert_eq!(plain("<meta http-equiv=refresh content='1;x'><base href=https://b.test/>", 1.0), go("https://a.test/dir/x"));
    assert_eq!(open(Some("1; x"), "<base href=https://b.test/>", Context::default(), "", 1.0), go("https://a.test/dir/x"));
    // 読み終わる前にスクリプトが移動を始めたら、上書きしない。# だけの移動なら続ける
    let script = |script: &str| open(None, &format!("<meta http-equiv=refresh content='0;x'><form id=f></form><script>{script}</script>"), Context::default(), "", 0.0);
    assert_eq!(script("location.replace('y#z')"), go("https://a.test/dir/y#z"));
    assert_eq!(script("onload = () => location = 'y'"), go("https://a.test/dir/y"));
    assert_eq!(script("f.submit()"), ["submit true"]);
    assert_eq!(script("location.hash = 'z'"), go("https://a.test/dir/x"));
    // 前の文書へ戻るときも。同じ文書の中と、項目のない所へは続ける
    assert_eq!(script("history.go(-2)"), ["go -2"]);
    assert_eq!(script("history.back()"), go("https://a.test/dir/x"));
    assert_eq!(script("history.go(-3)"), ["https://a.test/dir/x true", "go -3"]);
    // ヘッダーが先
    assert_eq!(open(Some("1; url=/header"), META, Context::default(), "", 1.0), go("https://a.test/header"));
    // スクリプトを止めた文書でも移る。sandbox の中では移らない
    assert_eq!(open(None, META, Context { noscript: true, ..Context::default() }, "", 2.0), go("https://a.test/dir/next"));
    assert!(open(None, META, Context { sandbox: Sandbox::parse(""), ..Context::default() }, "", 2.0).is_empty());
    // 後から足す。外しても移る。Shadow DOM の中では効かない
    let add = |to: &str| format!("const box = document.createElement('div'); document.body.append(box); const to = {to}; to.innerHTML = \"<p><meta http-equiv=refresh content='3;z'>\"; to.innerHTML = ''");
    assert_eq!(open(None, "<body>", Context::default(), &add("box"), 3.0), go("https://a.test/dir/z"));
    assert!(open(None, "<body>", Context::default(), &add("box.attachShadow({ mode: 'open' })"), 3.0).is_empty());

    // load イベントが終わるまでに送ったフォームは、履歴を置き換える
    let form = |script: &str, after: &str| open(None, &format!("<form id=f><button id=b></button></form><script>{script}</script>"), Context::default(), after, 0.0);
    for script in ["f.submit()", "f.requestSubmit()", "b.click()", "onload = () => f.submit()"] {
        assert_eq!(form(script, ""), ["submit true"], "{script}");
    }
    assert_eq!(form("", "f.submit()"), ["submit false"]);
    assert_eq!(form("f.target = '_top'; f.submit()", ""), ["submit true"]);
    assert_eq!(form("f.target = '_blank'; f.submit()", ""), ["submit false"]);

    // 待っている間に別の移動が始まったら、やめる
    assert_eq!(open(None, "<meta http-equiv=refresh content='2;x'><form id=f></form><script></script>", Context::default(), "f.submit()", 2.0), ["submit false"]);
    // 移動にならないフォームでは、続ける
    for form in ["<form id=f action=mailto:a@b.test>", "<form id=f action=/x><button id=b formaction=mailto:a@b.test>"] {
        let html = format!("<meta http-equiv=refresh content='2;x'>{form}</form><script></script>");
        let send = if form.contains("id=b") { "b.click()" } else { "f.submit()" };
        assert_eq!(open(None, &html, Context::default(), send, 2.0), ["submit false", "https://a.test/dir/x true"]);
    }

    let load = |html: &str, url: &str| {
        let host = Host::default();
        let mut vm = i3engine_js::Vm::new(64 << 20);
        let page = web::Page::new(&mut vm, engine::parse_scripting(html.as_bytes()), Box::new(host.clone()));
        web::Page::set_url(&mut vm, url);
        web::Page::start(&mut vm);
        (host, vm, page)
    };
    // 無効なものが多くても、長い URL を何度も読まない
    let many = "<meta http-equiv=refresh content='0;javascript:'>".repeat(100_000);
    let long = format!("https://a.test/{}", "a".repeat(1 << 20));
    for base in ["", "<base href=/>", "<base href=''>"] {
        let start = std::time::Instant::now();
        let (_host, vm, _page) = load(&format!("{base}{many}{META}"), &long);
        assert!(start.elapsed().as_secs() < 10, "{base}");
        assert!(web::Page::next_deadline(&vm).is_some_and(|due| due <= 2000.0));
    }
    // 移動が文書を替えずに終わったら、続ける。中止したら、続けない
    let (host, mut vm, _page) = load(META, "https://a.test/dir/");
    web::Page::run_script(&mut vm, "location = '/file'", "after");
    assert_eq!(host.out.take(), ["https://a.test/file false"]);
    host.now.set(3000.0);
    web::Page::run_timers(&mut vm);
    assert!(host.out.take().is_empty());
    web::Page::resume_refresh(&mut vm);
    web::Page::run_timers(&mut vm);
    assert_eq!(host.out.take(), go("https://a.test/dir/next"));
    let (host, mut vm, _page) = load(META, "https://a.test/dir/");
    web::Page::hold_refresh(&mut vm);
    web::Page::cancel_refresh(&mut vm);
    web::Page::resume_refresh(&mut vm);
    host.now.set(3000.0);
    web::Page::run_timers(&mut vm);
    assert!(host.out.take().is_empty());
}
