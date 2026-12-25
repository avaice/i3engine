//! WebSocket は、アプリが対応しているときだけページから見える
use std::cell::RefCell;
use std::rc::Rc;

struct Host {
    out: Rc<RefCell<Vec<String>>>,
    sockets: bool,
}
impl web::Embedder for Host {
    fn console(&mut self, _level: u8, m: &str) {
        self.out.borrow_mut().push(m.to_string());
    }
    fn now(&mut self) -> f64 {
        0.0
    }
    fn has_sockets(&mut self) -> bool {
        self.sockets
    }
}

#[test]
fn seen_only_when_supported() {
    for (sockets, expected) in [(true, "true function"), (false, "false undefined")] {
        let out = Rc::new(RefCell::new(Vec::new()));
        let mut vm = i3engine_js::Vm::new(64 << 20);
        let _page = web::Page::new(&mut vm, engine::parse(b"<body>"), Box::new(Host { out: out.clone(), sockets }));
        web::Page::run_script(&mut vm, "console.log('WebSocket' in window, typeof WebSocket)", "test");
        assert_eq!(out.borrow().join("\n"), expected);
    }
}
