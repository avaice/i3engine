//! ブラウザ側が持つ履歴とのやり取り（Page::set_history・traverse_history と Embedder::history_change）
use std::cell::RefCell;
use std::rc::Rc;
use web::location::{HistoryEntry, HistoryStep};

struct Cap {
    out: Rc<RefCell<Vec<String>>>,
    steps: Rc<RefCell<Vec<(HistoryStep, HistoryEntry)>>>,
}
impl web::Embedder for Cap {
    fn console(&mut self, _level: u8, m: &str) {
        self.out.borrow_mut().push(m.to_string());
    }
    fn now(&mut self) -> f64 {
        0.0
    }
    fn history_change(&mut self, step: HistoryStep, entry: &HistoryEntry) {
        self.steps.borrow_mut().push((step, entry.clone()));
    }
    fn history_go(&mut self, delta: i32) {
        self.out.borrow_mut().push(format!("go {delta}"));
    }
}

const SCRIPT: &str = "addEventListener('popstate', (e) => console.log('pop', JSON.stringify(e.state), location.href, e.state === history.state));
addEventListener('hashchange', (e) => console.log('hash', e.oldURL, e.newURL));
console.log(history.length, JSON.stringify(history.state), history.scrollRestoration);";

// エンジンは1つのスレッドで動かす前提なので、1つのテストにまとめる
#[test]
fn history_host() {
    history();
    indicated();
}

fn history() {
    let (out, steps) = (Rc::new(RefCell::new(Vec::new())), Rc::new(RefCell::new(Vec::new())));
    let open = |vm: &mut i3engine_js::Vm| web::Page::new(vm, engine::parse(b"<body>"), Box::new(Cap { out: out.clone(), steps: steps.clone() }));
    let said = || out.borrow_mut().drain(..).collect::<Vec<_>>();

    // 履歴を渡さない文書: 状態を文字にして知らせる
    let states = {
        let mut vm = i3engine_js::Vm::new(64 << 20);
        let _page = open(&mut vm);
        web::Page::set_url(&mut vm, "https://a.test/");
        vm.eval_script(SCRIPT, "t").unwrap();
        vm.eval_script("history.replaceState({ m: new Map([[1, new Date(5)]]) }, ''); history.pushState([1, , 'x'], '', '/b'); history.scrollRestoration = 'manual'; history.pushState(null, '', '#c');", "t").unwrap();
        assert_eq!(said(), ["1 null auto"]);
        assert!(web::Page::traverse_history(&mut vm, -1));
        assert!(!web::Page::traverse_history(&mut vm, 2));
        assert_eq!(said(), [r#"pop [1,null,"x"] https://a.test/b true"#]);
        steps.borrow_mut().drain(..).collect::<Vec<_>>()
    };
    let shape: Vec<_> = states.iter().map(|(step, e)| (*step, e.url.as_str(), e.state.is_empty(), e.manual)).collect();
    assert_eq!(shape, [
        (HistoryStep::Replace, "https://a.test/", false, false),
        (HistoryStep::Push, "https://a.test/b", false, false),
        (HistoryStep::Restoration, "https://a.test/b", true, true),
        (HistoryStep::Push, "https://a.test/b#c", true, true),
        (HistoryStep::Traverse(-1), "https://a.test/b", true, true),
    ]);

    // 読み直した文書に、前の項目を渡す
    let mut vm = i3engine_js::Vm::new(64 << 20);
    let _page = open(&mut vm);
    web::Page::set_url(&mut vm, "https://a.test/b");
    let entries = [states[0].1.clone(), HistoryEntry { manual: true, ..states[1].1.clone() }, states[3].1.clone()];
    web::Page::set_history(&mut vm, 2, &entries, 1, 1);
    vm.eval_script(SCRIPT, "t").unwrap();
    vm.eval_script("console.log(1 in history.state)", "t").unwrap();
    assert!(web::Page::traverse_history(&mut vm, -1));
    vm.eval_script("console.log(history.state.m.get(1).getTime(), history.length, history.scrollRestoration)", "t").unwrap();
    assert!(!web::Page::traverse_history(&mut vm, -1));
    assert!(!web::Page::traverse_history(&mut vm, 3));
    vm.eval_script("history.pushState(1, ''); console.log(history.length)", "t").unwrap();
    assert_eq!(said(), [
        r#"6 [1,null,"x"] manual"#,
        "false",
        r#"pop {"m":{}} https://a.test/ true"#,
        "5 6 auto",
        "4",
    ]);
}

// 移動の行き先: 解析中は履歴で変えた URL に従い、その後は # の移動でだけ変わる
fn indicated() {
    let cap = Cap { out: Default::default(), steps: Default::default() };
    let mut vm = i3engine_js::Vm::new(64 << 20);
    let mut page = web::Page::new(&mut vm, engine::parse(b"<body><p id=a></p><p id=b></p><p id=c></p>"), Box::new(cap));
    web::Page::set_url(&mut vm, "https://a.test/#a");
    let mut target = |vm: &mut i3engine_js::Vm, script: &str| {
        vm.eval_script(script, "t").unwrap();
        web::geometry::update_target(vm);
        let node = web::geometry::target(vm);
        node.and_then(|n| ["a", "b", "c"].into_iter().find(|id| page.doc.element_by_id(page.doc.root(), id) == Some(n)))
    };
    assert_eq!(target(&mut vm, ""), Some("a"));
    assert_eq!(target(&mut vm, "history.replaceState(1, '', '#b')"), Some("b"));
    web::events::fire_dom_content_loaded(&mut vm);
    assert_eq!(target(&mut vm, "history.replaceState(1, '', '#c')"), Some("b"));
    assert_eq!(target(&mut vm, "history.pushState(1, '', '/')"), Some("b"));
    assert_eq!(target(&mut vm, "location.hash = 'c'"), Some("c"));
}
