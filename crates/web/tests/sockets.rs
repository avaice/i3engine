//! WebSocket は、アプリが対応しているときだけページから見える
use std::cell::{Cell, RefCell};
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

// Vm は 1 プロセスに同時に 1 つの前提なので、順に動かす
#[test]
fn sockets() {
    seen_only_when_supported();
    pongs_and_failure();
}

fn seen_only_when_supported() {
    for (sockets, expected) in [(true, "true function"), (false, "false undefined")] {
        let out = Rc::new(RefCell::new(Vec::new()));
        let mut vm = i3engine_js::Vm::new(64 << 20);
        let _page = web::Page::new(&mut vm, engine::parse(b"<body>"), Box::new(Host { out: out.clone(), sockets }));
        web::Page::run_script(&mut vm, "console.log('WebSocket' in window, typeof WebSocket)", "test");
        assert_eq!(out.borrow().join("\n"), expected);
    }
}

/// つないだあと、送るように頼まれたものを貯める
struct Wire {
    out: Rc<RefCell<Vec<String>>>,
    sent: Rc<RefCell<Vec<Vec<u8>>>>,
    now: Rc<Cell<f64>>,
}
impl web::Embedder for Wire {
    fn console(&mut self, _level: u8, m: &str) {
        self.out.borrow_mut().push(m.to_string());
    }
    fn now(&mut self) -> f64 {
        self.now.get()
    }
    fn has_sockets(&mut self) -> bool {
        true
    }
    fn socket_open(&mut self, _id: u32, _url: &web::url::Url, _client: &web::security::Client) -> bool {
        true
    }
    fn socket_room(&mut self, _id: u32, len: usize) -> bool {
        len <= 1000
    }
    fn socket_send(&mut self, _id: u32, data: Vec<u8>) {
        self.sent.borrow_mut().push(data);
    }
}

fn connect(vm: &mut i3engine_js::Vm, id: u32, sent: &RefCell<Vec<Vec<u8>>>) {
    web::websocket::opened(vm, id, &[]);
    let request = String::from_utf8(sent.borrow_mut().remove(0)).unwrap();
    web::websocket::sent(vm, id, request.len());
    let key = request.lines().find_map(|line| line.strip_prefix("Sec-WebSocket-Key: ")).unwrap();
    let head = format!("HTTP/1.1 101 x\r\nUpgrade: websocket\r\nConnection: Upgrade\r\nSec-WebSocket-Accept: {}\r\n\r\n", web::websocket::accept(key));
    web::websocket::received(vm, id, head.as_bytes());
}

fn pongs_and_failure() {
    let (out, sent) = (Rc::new(RefCell::new(Vec::new())), Rc::new(RefCell::new(Vec::new())));
    let now = Rc::new(Cell::new(0.0));
    let mut vm = i3engine_js::Vm::new(64 << 20);
    let _page = web::Page::new(&mut vm, engine::parse(b"<body>"), Box::new(Wire { out: out.clone(), sent: sent.clone(), now: now.clone() }));
    web::Page::run_script(&mut vm, "const ws = new WebSocket('ws://a.test/'); for (const type of ['open', 'error', 'close']) ws.addEventListener(type, (event) => console.log(type, event.code))", "test");
    connect(&mut vm, 1, &sent);

    // 前の pong が送られるまでは溜めず、送られたら最後の ping にだけ答える
    web::websocket::received(&mut vm, 1, b"\x89\x01a\x89\x01b\x89\x01c");
    let pong = |data: &[u8]| (data[0], data[6] ^ data[2]);
    assert_eq!(sent.borrow().iter().map(|data| pong(data)).collect::<Vec<_>>(), [(0x8A, b'a')]);
    web::websocket::sent(&mut vm, 1, 3);
    assert_eq!(sent.borrow().len(), 1);
    web::websocket::sent(&mut vm, 1, 4);
    assert_eq!(sent.borrow().iter().map(|data| pong(data)).collect::<Vec<_>>(), [(0x8A, b'a'), (0x8A, b'c')]);

    // 送りきらないうちに次を送り続けても、送った分は bufferedAmount から減る
    sent.borrow_mut().clear();
    web::websocket::sent(&mut vm, 1, 7);
    web::Page::run_script(&mut vm, "ws.send('x'.repeat(100)); ws.send('x'.repeat(100))", "test");
    for _ in 0..200 {
        let n = sent.borrow_mut().remove(0).len();
        web::websocket::sent(&mut vm, 1, n);
        web::Page::run_script(&mut vm, "ws.send('x'.repeat(100)); if (ws.bufferedAmount > 8192) throw ws.bufferedAmount", "test");
    }
    while !sent.borrow().is_empty() {
        let n = sent.borrow_mut().remove(0).len();
        web::websocket::sent(&mut vm, 1, n);
    }
    web::Page::run_script(&mut vm, "console.log(ws.bufferedAmount)", "test");

    // 溜められないものを頼まれたら、そのあとの分も close も渡さず、bufferedAmount には数える。相手が閉じても、失敗で終わる
    web::Page::run_script(&mut vm, "ws.send('x'.repeat(1001)); ws.send('y'); ws.close(); console.log(ws.bufferedAmount)", "test");
    web::websocket::received(&mut vm, 1, b"\x89\x01a\x88\x00");
    assert!(sent.borrow().is_empty());

    web::websocket::failed(&mut vm, 1, "full");
    assert_eq!(out.borrow().join("\n"), "open undefined\n0\n1002\nWebSocket connection to 'ws://a.test/' failed: full\nerror undefined\nclose 1006");

    // アプリが知らせる前に切れても、同じ
    out.borrow_mut().clear();
    web::Page::run_script(&mut vm, "const cut = new WebSocket('ws://a.test/'); for (const type of ['error', 'close']) cut.addEventListener(type, (event) => console.log(type, event.code))", "test");
    connect(&mut vm, 2, &sent);
    web::Page::run_script(&mut vm, "cut.send('x'.repeat(1001))", "test");
    web::websocket::closed(&mut vm, 2, "");
    assert_eq!(out.borrow().join("\n"), "error undefined\nclose 1006");

    // close のあとは、送るのが 10 秒進まないときだけ切る
    out.borrow_mut().clear();
    web::Page::run_script(&mut vm, "const slow = new WebSocket('ws://a.test/'); slow.onclose = (event) => console.log(event.code)", "test");
    connect(&mut vm, 3, &sent);
    web::Page::run_script(&mut vm, "slow.send('x'.repeat(1000)); slow.close()", "test");
    for at in [9e3, 18e3, 27e3] {
        now.set(at);
        web::websocket::sent(&mut vm, 3, 100);
        web::Page::run_timers(&mut vm);
    }
    now.set(36e3);
    web::Page::run_timers(&mut vm);
    assert!(out.borrow().is_empty());
    now.set(38e3);
    web::Page::run_timers(&mut vm);
    assert_eq!(out.borrow().join("\n"), "1006");
}
