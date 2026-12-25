//! window.open と target=_blank
use std::cell::RefCell;
use std::rc::Rc;
use web::input::Mods;
use web::security::{Context, Sandbox};

struct Host {
    out: Rc<RefCell<Vec<String>>>,
    windows: bool,
}
impl web::Embedder for Host {
    fn console(&mut self, level: u8, m: &str) {
        if level != 1 {
            self.out.borrow_mut().push(m.to_string());
        }
    }
    fn now(&mut self) -> f64 {
        0.0
    }
    fn navigate(&mut self, url: &str, _replace: bool) {
        self.out.borrow_mut().push(format!("here {url}"));
    }
    fn has_windows(&mut self) -> bool {
        self.windows
    }
    fn open_window(&mut self, url: &str, referrer: bool) {
        self.out.borrow_mut().push(format!("window {url} {referrer}"));
    }
}

const PAGE: &str = "<body><a id=a href=/a target=_blank>a</a><a id=b href=/b target=x rel='nofollow NoReferrer'>b</a><a id=c href=mailto:a@b target=_blank>c</a>";

// clicked なら、利用者が要素 a を押したときに code を動かす
fn run(windows: bool, sandbox: Option<&str>, clicked: bool, code: &str) -> String {
    let out = Rc::new(RefCell::new(Vec::new()));
    let mut vm = i3engine_js::Vm::new(64 << 20);
    let mut page = web::Page::new(&mut vm, engine::parse(PAGE.as_bytes()), Box::new(Host { out: out.clone(), windows }));
    web::Page::set_url(&mut vm, "https://example.com/");
    if let Some(words) = sandbox {
        web::Page::set_security(&mut vm, Context { sandbox: Sandbox::parse(words), ..Context::default() });
    }
    if clicked {
        web::Page::run_script(&mut vm, &format!("a.addEventListener('mousedown', () => {{ {code} }}, {{ once: true }})"), "t");
        let a = page.doc.element_by_id(page.doc.root(), "a").unwrap();
        web::input::pointer_down(&mut vm, a, 1.0, 1.0, 0, 1, &Mods::default());
    } else {
        web::Page::run_script(&mut vm, code, "t");
    }
    web::Page::run_timers(&mut vm);
    out.borrow().join("\n")
}

// Vm は 1 プロセスに同時に 1 つの前提なので、順に動かす
#[test]
fn popups() {
    for (clicked, code, want) in [
        // 利用者の操作 1 回につき 1 つ
        (true, "open('/x', '')", "window https://example.com/x true"),
        (false, "console.log(open('/x'))", "null"),
        (true, "console.log(open('/x').closed, open('/y'))", "window https://example.com/x true\nfalse null"),
        (true, "const w = open('/x', 'name', 'width=300,height=200'); setTimeout(() => console.log(w.closed))", "window https://example.com/x true\ntrue"),
        (true, "console.log(open('/x', '_blank', 'noopener'))", "window https://example.com/x true\nnull"),
        (true, "console.log(open('/x', '_blank', 'width=9, noreferrer=1'))", "window https://example.com/x false\nnull"),
        (true, "console.log(open('/x', '_blank', 'noopener=0') !== null)", "window https://example.com/x true\ntrue"),
        // 空のウィンドウは、行き先が決まったら 1 回だけ開く
        (true, "const w = open(); w.document.write('...'); w.opener = null; w.location = '/x'; w.location.href = '/y'; console.log(open('/z'))", "window https://example.com/x true\nnull"),
        (true, "const w = open('about:blank'); w.close(); w.location.replace('/x'); console.log(w.closed)", "true"),
        // 開けるのは http と https だけ
        (true, "console.log(open('javascript:1'), open('data:text/html,x'), open('file:///a'), open('/x') !== null)", "window https://example.com/x true\nnull null null true"),
        (false, "try { open('http://[') } catch (e) { console.log(e.name) }", "SyntaxError"),
        // 今の場所
        (false, "console.log(open('/x', '_self') === window, open('', '_top') === window)", "here https://example.com/x\ntrue true"),
        // リンク。スクリプトの click() は、利用者の操作が要る
        (false, "a.click()", ""),
        (true, "a.click(); a.click()", "window https://example.com/a true"),
        (true, "b.click()", "window https://example.com/b false"),
        (false, "c.click()", "here mailto:a@b"),
    ] {
        assert_eq!(run(true, None, clicked, code), want, "{code}");
    }
    // 開けないアプリ
    assert_eq!(run(false, None, true, "console.log(open('/x')); a.click()"), "null\nhere https://example.com/a");
    // sandbox
    let code = "console.log(open('/x') !== null); a.click()";
    assert_eq!(run(true, Some("allow-scripts"), true, code), "false");
    assert_eq!(run(true, Some("allow-scripts allow-popups"), true, code), "false");
    assert_eq!(run(true, Some("allow-scripts allow-popups allow-popups-to-escape-sandbox"), true, code), "window https://example.com/x true\ntrue");
}
