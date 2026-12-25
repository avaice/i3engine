//! alert・confirm・prompt
use std::cell::RefCell;
use std::rc::Rc;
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
    fn alert(&mut self, message: &str) {
        self.out.borrow_mut().push(format!("alert {message:?}"));
    }
    fn confirm(&mut self, message: &str) -> bool {
        self.out.borrow_mut().push(format!("confirm {message:?}"));
        message == "yes"
    }
    fn prompt(&mut self, message: &str, default: &str) -> Option<String> {
        self.out.borrow_mut().push(format!("prompt {message:?} {default:?}"));
        (message != "no").then(|| format!("<{default}>"))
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
}
