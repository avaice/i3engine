//! 文書をまたいで残る sessionStorage
use std::cell::RefCell;
use std::collections::BTreeMap;
use std::rc::Rc;

type Items = Vec<(String, String)>;

#[derive(Clone, Default)]
struct Host {
    session: Rc<RefCell<BTreeMap<String, Items>>>,
    out: Rc<RefCell<Vec<String>>>,
}
impl web::Embedder for Host {
    fn console(&mut self, _level: u8, m: &str) {
        self.out.borrow_mut().push(m.to_string());
    }
    fn now(&mut self) -> f64 {
        0.0
    }
    fn session_load(&mut self, origin: &str) -> Items {
        self.session.borrow().get(origin).cloned().unwrap_or_default()
    }
    fn session_save(&mut self, origin: &str, items: &[(String, String)]) {
        self.session.borrow_mut().insert(origin.into(), items.to_vec());
    }
    fn storage_save(&mut self, _origin: &str, _items: &[(String, String)]) {
        panic!("localStorage は変えていない");
    }
}

// Vm は 1 プロセスに同時に 1 つの前提なので、順に動かす
#[test]
fn session() {
    let host = Host::default();
    for (url, code, want) in [
        ("https://a.test/1", "sessionStorage.k = 1; sessionStorage.gone = 2; delete sessionStorage.gone; console.log(sessionStorage.length)", "1"),
        ("https://a.test/2", "console.log(sessionStorage.k, localStorage.k); sessionStorage.setItem('k', 'v')", "1 undefined"),
        ("https://b.test/", "console.log(sessionStorage.length)", "0"),
        ("https://a.test/3", "console.log(sessionStorage.k); sessionStorage.clear()", "v"),
        ("https://a.test/4", "console.log(sessionStorage.length)", "0"),
    ] {
        let mut vm = i3engine_js::Vm::new(64 << 20);
        let _page = web::Page::new(&mut vm, engine::parse(b""), Box::new(host.clone()));
        web::Page::set_url(&mut vm, url);
        web::Page::run_script(&mut vm, code, "t");
        web::Page::flush_storage(&mut vm);
        assert_eq!(host.out.take(), [want], "{url}");
    }
}
