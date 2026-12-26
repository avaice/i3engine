//! 組み込みの JS のコンパイル結果を、ページの間で使い回す（Embedder::code_cache）
//! （順に確かめるので、テストは 1 本にまとめる）
use std::cell::RefCell;
use std::rc::Rc;

struct Host {
    cache: Option<std::sync::Arc<web::CodeCache>>,
    out: Rc<RefCell<String>>,
}

impl web::Embedder for Host {
    fn console(&mut self, _level: u8, message: &str) {
        self.out.borrow_mut().push_str(message);
        self.out.borrow_mut().push('\n');
    }
    fn now(&mut self) -> f64 {
        0.0
    }
    fn code_cache(&mut self) -> Option<std::sync::Arc<web::CodeCache>> {
        self.cache.clone()
    }
}

/// 4 つの JS（js/*.js、domjs の ext・cssom・xpath）のそれぞれを使う
const SCRIPT: &str = r#"
const sheet = new CSSStyleSheet();
sheet.replaceSync('p { color: red }');
const range = document.createRange();
range.selectNodeContents(document.body);
console.log([
  new URL('/a?b=1', 'http://example.com/x').href,
  new TextEncoder().encode('é').length,
  typeof fetch, typeof indexedDB, typeof ReadableStream,
  sheet.cssRules[0].cssText,
  range.toString(),
  new DOMRect(1, 2, 3, 4).right,
  document.evaluate('count(//p)', document, null, XPathResult.NUMBER_TYPE, null).numberValue,
  String(Range.prototype.cloneRange).length,
].join(' | '));
"#;

/// ページを 1 つ作って SCRIPT を動かす。戻りは（console の出力、解析し直しながらコンパイルした関数の数）
fn page(cache: Option<std::sync::Arc<web::CodeCache>>) -> (String, u32) {
    let out = Rc::new(RefCell::new(String::new()));
    let mut vm = i3engine_js::Vm::new(64 << 20);
    let doc = engine::parse_scripting(b"<!doctype html><body><p>one</p><p>two</p>");
    let _page = web::Page::new(&mut vm, doc, Box::new(Host { cache, out: out.clone() }));
    let streamed = vm.streamed;
    web::Page::run_script(&mut vm, SCRIPT, "t");
    let text = out.borrow().clone();
    (text, streamed)
}

#[test]
fn code_cache() {
    let (want, streamed) = page(None);
    assert!(want.contains("http://example.com/a?b=1 | 2 | function | object | function | p { color: red; } | onetwo | 4 | 2 | "), "{}", want);
    assert!(!want.contains("web "), "{}", want);
    // 組み込みの JS は大きいので、そのままだと読み直しながらコンパイルする
    assert!(streamed > 0);

    let cache = std::sync::Arc::new(web::CodeCache::default());
    // 1 つめと 2 つめのページは自分でコンパイルする（2 つめのときに取っておく）
    for _ in 0..2 {
        assert_eq!(page(Some(cache.clone())), (want.clone(), streamed));
    }
    // 3 つめからは取っておいたものを入れるだけ。組み込みの JS のどれかが取り出せなくなったら、ここで分かる
    for _ in 0..2 {
        assert_eq!(page(Some(cache.clone())), (want.clone(), 0));
    }
}
