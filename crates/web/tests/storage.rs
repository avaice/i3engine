//! 利用者が、サイトに Cookie と localStorage を使わせないと決めたとき
use std::cell::RefCell;
use std::rc::Rc;
use web::security::{Context, Storage};

struct Host(Rc<RefCell<Vec<String>>>);
impl web::Embedder for Host {
    fn console(&mut self, _level: u8, m: &str) {
        self.0.borrow_mut().push(m.to_string());
    }
    fn now(&mut self) -> f64 {
        0.0
    }
    fn cookie_get(&mut self, _url: &str) -> String {
        "a=1".into()
    }
    fn cookie_set(&mut self, _url: &str, cookie: &str) {
        self.0.borrow_mut().push(format!("set {cookie}"));
    }
    fn fetch(&mut self, id: u32, _req: &web::net::NetRequest) {
        self.0.borrow_mut().push(format!("fetch {id}"));
    }
    fn storage_load(&mut self, _origin: &str) -> Vec<(String, String)> {
        vec![("k".into(), "old".into())]
    }
    fn storage_save(&mut self, _origin: &str, items: &[(String, String)]) {
        self.0.borrow_mut().push(format!("save {items:?}"));
    }
}

fn run(storage: Storage, third_party: bool) -> String {
    let out = Rc::new(RefCell::new(Vec::new()));
    let mut vm = i3engine_js::Vm::new(64 << 20);
    let _page = web::Page::new(&mut vm, engine::parse(b""), Box::new(Host(out.clone())));
    web::Page::set_url(&mut vm, "https://example.com/");
    web::Page::set_security(&mut vm, Context { storage, third_party, ..Context::default() });
    let code = "const t = (f) => { try { return f() ? 'ok' : 'no'; } catch (e) { return e.name; } };
        document.cookie = 'b=2';
        console.log(document.cookie, navigator.cookieEnabled, t(() => localStorage), t(() => sessionStorage), t(() => indexedDB.open('x')), t(() => indexedDB.deleteDatabase('x')));
        indexedDB.databases().then((l) => console.log(l.length), (e) => console.log(e.name));
        for (const f of ['estimate', 'persisted', 'persist']) navigator.storage[f]().then(() => console.log('ok'), (e) => console.log(e.name));";
    web::Page::run_script(&mut vm, code, "t");
    web::Page::run_timers(&mut vm);
    out.borrow().join("\n")
}

// Vm は 1 プロセスに同時に 1 つの前提なので、順に動かす
#[test]
fn storage() {
    let on = "set b=2\na=1 true ok ok ok ok\n0\nok\nok\nok";
    let off = " false SecurityError SecurityError SecurityError SecurityError\nSecurityError\nTypeError\nTypeError\nTypeError";
    for (storage, third_party, want) in [
        (Storage::Allowed, false, on),
        (Storage::Allowed, true, on),
        (Storage::FirstParty, false, on),
        (Storage::FirstParty, true, off),
        (Storage::Blocked, false, off),
    ] {
        assert_eq!(run(storage, third_party), want, "{storage:?} {third_party}");
    }

    // Worker には、もともと localStorage がない。スクリプトの応答が届いたあとも同じ
    let out = Rc::new(RefCell::new(Vec::new()));
    let mut vm = i3engine_js::Vm::new(64 << 20);
    let page = web::Page::new(&mut vm, engine::parse(b""), Box::new(Host(out.clone())));
    let url = "https://example.com/w.js";
    web::Page::set_url(&mut vm, url);
    web::Page::set_security(&mut vm, Context { storage: Storage::Blocked, ..Context::default() });
    web::workers::enter(&mut vm, "", url, false, None);
    let id = out.borrow_mut().pop().and_then(|s| s.strip_prefix("fetch ")?.parse().ok()).expect("fetch");
    web::net::net_response(&mut vm, id, 200, "OK", &[("content-type".into(), "text/javascript".into())], url, web::net::Tainting::Basic);
    web::net::net_data(&mut vm, id, b"console.log(typeof localStorage, typeof sessionStorage); try { indexedDB.open('x') } catch (e) { console.log(e.name) }");
    web::net::net_done(&mut vm, id, None);
    web::Page::run_timers(&mut vm);
    assert_eq!(out.borrow().join("\n"), "undefined undefined\nSecurityError");
    drop(page);
    drop(vm);

    // 利用者がデータを消すと空になる。消す前の書き込みは、アプリに書き戻さない
    let out = Rc::new(RefCell::new(Vec::new()));
    let mut vm = i3engine_js::Vm::new(64 << 20);
    let _page = web::Page::new(&mut vm, engine::parse(b""), Box::new(Host(out.clone())));
    web::Page::set_url(&mut vm, "https://example.com/");
    web::Page::run_script(&mut vm, "console.log(localStorage.k); localStorage.k = 'new'; sessionStorage.s = 1", "t");
    web::Page::clear_storage(&mut vm);
    web::Page::flush_storage(&mut vm);
    web::Page::run_script(&mut vm, "console.log(localStorage.length + sessionStorage.length); localStorage.k = 'again'", "t");
    web::Page::flush_storage(&mut vm);
    assert_eq!(out.borrow().join("\n"), "old\n0\nsave [(\"k\", \"again\")]");
}
