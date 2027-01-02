//! blob: のモジュールの Worker: 種類と CSP の確かめ方
use std::cell::RefCell;
use std::rc::Rc;
use std::sync::Arc;
use web::security::{Context, Policies};

struct Host(Rc<RefCell<Vec<String>>>);

impl web::Embedder for Host {
    fn console(&mut self, _level: u8, message: &str) {
        self.0.borrow_mut().push(message.into());
    }
    fn now(&mut self) -> f64 {
        0.0
    }
    fn has_workers(&mut self) -> bool {
        true
    }
    fn worker_start(&mut self, _id: u32, _url: &str, module: bool, _name: &str, source: Option<&str>, _context: &Context) {
        self.0.borrow_mut().push(format!("start {module} {}", source.unwrap_or("-")));
    }
}

fn page(vm: &mut i3engine_js::Vm, out: &Rc<RefCell<Vec<String>>>, url: &str) -> Box<web::Page> {
    let page = web::Page::new(vm, engine::parse(b""), Box::new(Host(out.clone())));
    web::Page::set_url(vm, url);
    page
}

// Vm は 1 プロセスに同時に 1 つの前提なので、順に動かす
#[test]
fn blob_workers() {
    // 始める側: JavaScript の種類でなければ始めずに error
    let out = Rc::new(RefCell::new(Vec::new()));
    {
        let mut vm = i3engine_js::Vm::new(64 << 20);
        let _page = page(&mut vm, &out, "https://example.com/");
        let code = "const go = (type, kind) => { const w = new Worker(URL.createObjectURL(new Blob([kind], { type })), { type: kind }); w.onerror = () => console.log('error', type, kind); };
            go('text/javascript', 'module'); go('', 'module'); go('text/plain', 'module'); go('', 'classic');";
        web::Page::run_script(&mut vm, code, "t");
        web::Page::run_timers(&mut vm);
    }
    assert_eq!(out.take().join("\n"), "start true module\nstart false classic\nerror  module\nerror text/plain module");

    // 中: 根は script-src で断らない。そこからの import は断る
    let mut vm = i3engine_js::Vm::new(64 << 20);
    let url = "blob:https://example.com/0";
    let _page = page(&mut vm, &out, url);
    let headers = [("content-security-policy".into(), "script-src https:; worker-src blob:".into())];
    let csp = Arc::new(Policies::read(&headers, &engine::parse(b""), "https://example.com/"));
    web::Page::set_security(&mut vm, Context { csp, ..Context::default() });
    let source = "console.log('root'); import(URL.createObjectURL(new Blob(['1'], { type: 'text/javascript' }))).then(() => console.log('loaded'), (e) => console.log(e.name));";
    web::workers::enter(&mut vm, "", url, true, Some(source));
    web::Page::run_timers(&mut vm);
    assert_eq!(out.borrow().join("\n"), "root\nTypeError");
}
