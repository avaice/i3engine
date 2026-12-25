//! window.open と target=_blank
use std::cell::RefCell;
use std::rc::Rc;
use web::input::Mods;
use web::security::{Context, Sandbox};

struct Host {
    out: Rc<RefCell<Vec<String>>>,
    windows: bool,
    allowed: bool,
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
    fn allows_windows(&mut self) -> bool {
        self.allowed
    }
    fn open_in_place(&mut self, url: &str, referrer: bool) {
        self.out.borrow_mut().push(format!("in place {url} {referrer}"));
    }
}

const PAGE: &str = "<body><a id=a href=/a target=_blank>a</a><a id=b href=/b target=x rel='nofollow NoReferrer'>b</a><a id=c href=mailto:a@b target=_blank>c</a><label id=l for=o>l</label><a href=/o target=_blank><output id=o>o</output></a>";

// 利用者が要素 a を clicks 回押すたびに、code を動かす（0 なら、操作なしで 1 回動かす）
fn run(windows: bool, allowed: bool, sandbox: Option<&str>, clicks: usize, code: &str) -> String {
    let out = Rc::new(RefCell::new(Vec::new()));
    let mut vm = i3engine_js::Vm::new(64 << 20);
    let mut page = web::Page::new(&mut vm, engine::parse(PAGE.as_bytes()), Box::new(Host { out: out.clone(), windows, allowed }));
    web::Page::set_url(&mut vm, "https://example.com/");
    if let Some(words) = sandbox {
        web::Page::set_security(&mut vm, Context { sandbox: Sandbox::parse(words), ..Context::default() });
    }
    if clicks > 0 {
        web::Page::run_script(&mut vm, &format!("a.addEventListener('mousedown', () => {{ {code} }})"), "t");
        let a = page.doc.element_by_id(page.doc.root(), "a").unwrap();
        for _ in 0..clicks {
            web::input::pointer_down(&mut vm, a, 1.0, 1.0, 0, 1, &Mods::default());
        }
    } else {
        web::Page::run_script(&mut vm, code, "t");
    }
    web::Page::run_timers(&mut vm);
    out.borrow().join("\n")
}

// 利用者が要素 id を押して離したあと、code を動かす
fn press(allowed: bool, id: &str, code: &str) -> String {
    let out = Rc::new(RefCell::new(Vec::new()));
    let mut vm = i3engine_js::Vm::new(64 << 20);
    let mut page = web::Page::new(&mut vm, engine::parse(PAGE.as_bytes()), Box::new(Host { out: out.clone(), windows: true, allowed }));
    web::Page::set_url(&mut vm, "https://example.com/");
    let node = page.doc.element_by_id(page.doc.root(), id).unwrap();
    web::input::pointer_down(&mut vm, node, 1.0, 1.0, 0, 1, &Mods::default());
    web::input::pointer_up(&mut vm, node, 1.0, 1.0, 0, 1, &Mods::default());
    web::Page::run_script(&mut vm, code, "t");
    web::Page::run_timers(&mut vm);
    out.borrow().join("\n")
}

// Vm は 1 プロセスに同時に 1 つの前提なので、順に動かす
#[test]
fn popups() {
    for (clicks, code, want) in [
        // 利用者の操作 1 回につき 1 つ
        (1, "open('/x', '')", "window https://example.com/x true"),
        (0, "console.log(open('/x'))", "null"),
        (1, "console.log(open('/x').closed, open('/y'))", "window https://example.com/x true\nfalse null"),
        (1, "const w = open('/x', 'name', 'width=300,height=200'); setTimeout(() => console.log(w.closed))", "window https://example.com/x true\ntrue"),
        (1, "console.log(open('/x', '_blank', 'noopener'))", "window https://example.com/x true\nnull"),
        (1, "console.log(open('/x', '_blank', 'width=9, noreferrer=1'))", "window https://example.com/x false\nnull"),
        (1, "console.log(open('/x', '_blank', 'noopener=0') !== null)", "window https://example.com/x true\ntrue"),
        // 空のウィンドウは、行き先が決まったら 1 回だけ開く
        (1, "const w = open(); w.document.write('...'); w.opener = null; w.location = '/x'; w.location.href = '/y'; console.log(open('/z'))", "window https://example.com/x true\nnull"),
        (1, "const w = open('about:blank'); w.close(); w.location.replace('/x'); console.log(w.closed)", "true"),
        // ためておいて、あとで一度に開くことはできない
        (3, "(globalThis.all ??= []).push(open()); if (all.length === 3) setTimeout(() => all.forEach((w, i) => { w.location = '/' + i; }))", "window https://example.com/0 true"),
        // 開けるのは http と https だけ
        (1, "console.log(open('javascript:1'), open('data:text/html,x'), open('file:///a'), open('/x') !== null)", "window https://example.com/x true\nnull null null true"),
        (0, "try { open('http://[') } catch (e) { console.log(e.name) }", "SyntaxError"),
        // 今の場所
        (0, "console.log(open('/x', '_self') === window, open('', '_top') === window)", "here https://example.com/x\ntrue true"),
        // リンク。スクリプトの click() は、利用者の操作が要る
        (0, "a.click()", ""),
        (1, "a.click(); a.click()", "window https://example.com/a true"),
        (1, "b.click()", "window https://example.com/b false"),
        (0, "c.click()", "here mailto:a@b"),
        // ラベルを通しても同じ
        (0, "l.click()", ""),
        (1, "l.click(); l.click()", "window https://example.com/o true"),
    ] {
        assert_eq!(run(true, true, None, clicks, code), want, "{code}");
    }
    // 利用者がリンクかラベルを押したら、その操作でほかのウィンドウは開けない
    for (id, want) in [("a", "window https://example.com/a true\nnull"), ("l", "window https://example.com/o true\nnull")] {
        assert_eq!(press(true, id, "setTimeout(() => console.log(open('/x')))"), want, "{id}");
    }
    // 開けないアプリ
    assert_eq!(run(false, true, None, 1, "console.log(open('/x')); a.click()"), "null\nhere https://example.com/a");
    // 利用者が断っている。リンクは、利用者が押したときだけ同じ場所で開く
    for (clicks, code, want) in [(1, "console.log(open('/x'))", "null"), (1, "a.click()", ""), (0, "a.click()", ""), (1, "l.click()", "")] {
        assert_eq!(run(true, false, None, clicks, code), want, "{code}");
    }
    for (id, want) in [("a", "in place https://example.com/a true"), ("b", "in place https://example.com/b false"), ("l", "in place https://example.com/o true")] {
        assert_eq!(press(false, id, ""), want, "{id}");
    }
    // sandbox
    let code = "console.log(open('/x') !== null); a.click()";
    assert_eq!(run(true, true, Some("allow-scripts"), 1, code), "false");
    assert_eq!(run(true, true, Some("allow-scripts allow-popups"), 1, code), "false");
    assert_eq!(run(true, true, Some("allow-scripts allow-popups allow-popups-to-escape-sandbox"), 1, code), "window https://example.com/x true\ntrue");
}
