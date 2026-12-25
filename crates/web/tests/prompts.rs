//! alert・confirm・prompt
use std::cell::RefCell;
use std::rc::Rc;
use web::Abort;
use web::security::{Context, Sandbox};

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
    fn alert(&mut self, message: &str) -> Result<(), Abort> {
        self.out.borrow_mut().push(format!("alert {message:?}"));
        if message == "leave" { Err(Abort) } else { Ok(()) }
    }
    fn confirm(&mut self, message: &str) -> Result<bool, Abort> {
        self.out.borrow_mut().push(format!("confirm {message:?}"));
        if message == "leave" { Err(Abort) } else { Ok(message == "yes") }
    }
    fn prompt(&mut self, message: &str, default: &str) -> Result<Option<String>, Abort> {
        self.out.borrow_mut().push(format!("prompt {message:?} {default:?}"));
        if message == "leave" { Err(Abort) } else { Ok((message != "no").then(|| format!("<{default}>"))) }
    }
}

fn run(context: Context, origins: Option<&[String]>, code: &str) -> String {
    let out = Rc::new(RefCell::new(Vec::new()));
    let mut vm = i3engine_js::Vm::new(64 << 20);
    let _page = web::Page::new(&mut vm, engine::parse(b"<body></body>"), Box::new(Host { out: out.clone() }));
    web::Page::set_url(&mut vm, "https://example.com/");
    web::Page::set_security(&mut vm, context);
    if let Some(origins) = origins {
        web::frames::set_parent(&mut vm, "", "", origins);
    }
    web::Page::run_script(&mut vm, code, "t");
    out.borrow().join("\n")
}

// Vm は 1 プロセスに同時に 1 つの前提なので、順に動かす
#[test]
fn prompts() {
    let got = run(Context::default(), None, r#"
        alert(); alert(undefined); alert("a\r\nb\rc"); alert({ toString() { return "obj"; } });
        console.log(confirm(), confirm(undefined), confirm("yes"));
        console.log(prompt(), prompt("q", "d"), prompt("no"));
        try { alert(Symbol()); } catch (e) { console.log(e.name); }
        console.log(alert.length, confirm.length, prompt.length);
    "#);
    let want = r#"alert ""
alert "undefined"
alert "a\nb\nc"
alert "obj"
confirm ""
confirm ""
confirm "yes"
false false true
prompt "" ""
prompt "q" "d"
prompt "no" ""
<> <d> null
TypeError
0 0 0"#;
    assert_eq!(got, want);

    let code = "alert('x'); console.log(confirm('yes'), prompt('q'));";
    let shown = "alert \"x\"\nconfirm \"yes\"\nprompt \"q\" \"\"\ntrue <>";
    let boxed = |words| Context { sandbox: Sandbox::parse(words), ..Context::default() };
    assert!(!run(boxed("allow-scripts"), None, code).contains("alert \"x\""));
    assert!(run(boxed("allow-scripts"), None, code).ends_with("false null"));
    assert_eq!(run(boxed("allow-scripts allow-modals"), None, code), shown);
    // iframe の中では、一番上と同じ出どころのときだけ出す
    let origins = |top: &str| vec![String::from("https://other.example"), String::from(top)];
    assert_eq!(run(Context::default(), Some(&origins("https://example.com")), code), shown);
    let other = run(Context::default(), Some(&origins("https://other.example")), code);
    assert!(!other.contains("alert \"x\"") && other.ends_with("false null"), "{other}");

    // 打ち切り: catch も finally も後ろの文も動かず、エラーにもならない。ほかのスクリプトは動く
    for (code, want) in [
        ("try { while (!confirm('leave')); } catch { console.log('catch'); } finally { console.log('finally'); } console.log('after');", "confirm \"leave\""),
        ("[1, 2].forEach(() => alert('leave'));", "alert \"leave\""),
        // 例外を受け止める組み込み関数の中
        ("new Promise(() => prompt('leave')).catch(() => console.log('catch')); console.log('after');", "prompt \"leave\" \"\""),
        ("(async () => { try { await 0; confirm('leave'); } finally { console.log('finally'); } })().catch(() => console.log('catch'));", "confirm \"leave\""),
        ("addEventListener('x', () => confirm('leave')); addEventListener('x', () => console.log('second')); dispatchEvent(new Event('x')); console.log('after');", "confirm \"leave\""),
        ("function* g() { try { yield confirm('leave'); } finally { console.log('finally'); } } for (const x of g()) console.log(x);", "confirm \"leave\""),
        // 打ち切りは、ページの reject や例外のプロパティにも渡らない
        ("class P extends Promise { constructor(f) { super((a, b) => f(a, (e) => { console.log('reject'); b(e); })); } } P.resolve(1).then(() => confirm('leave')); new P(() => alert('leave'));", "alert \"leave\"\nconfirm \"leave\""),
        ("const s = new DisposableStack(); s.defer(() => { throw 1; }); s.defer(() => confirm('leave')); s.defer(() => { throw 2; }); try { s.dispose(); } catch (e) { console.log('catch'); }", "confirm \"leave\""),
        ("const s = new AsyncDisposableStack(); s.defer(() => { throw 1; }); s.defer(async () => { await 0; confirm('leave'); }); s.disposeAsync().catch((e) => console.log('catch'));", "confirm \"leave\""),
        ("const s = new AsyncDisposableStack(); s.defer(() => confirm('leave')); s.defer(() => { throw 1; }); s.disposeAsync().catch((e) => console.log('catch'));", "confirm \"leave\""),
        // 残りのマイクロタスクは次の機会に
        ("function f() { queueMicrotask(f); confirm('leave'); } f();", "confirm \"leave\"\nconfirm \"leave\""),
    ] {
        assert_eq!(run(Context::default(), None, code), want, "{code}");
    }
    let next = "addEventListener('error', () => console.log('error')); addEventListener('unhandledrejection', () => console.log('rejection'));
        setTimeout(() => console.log('timer')); Promise.reject(1); (async () => confirm('leave'))();";
    let out = Rc::new(RefCell::new(Vec::new()));
    let mut vm = i3engine_js::Vm::new(64 << 20);
    let _page = web::Page::new(&mut vm, engine::parse(b"<body></body>"), Box::new(Host { out: out.clone() }));
    web::Page::run_script(&mut vm, next, "t");
    web::Page::run_script(&mut vm, "try { null.x } catch { console.log('catch') } finally { console.log('finally') }", "t");
    web::Page::run_script(&mut vm, "Promise.reject(2).catch((e) => console.log('caught ' + e))", "t");
    assert_eq!(out.borrow().join("\n"), "confirm \"leave\"\nrejection\nUncaught (in promise) 1\ncatch\nfinally\ncaught 2");
}
