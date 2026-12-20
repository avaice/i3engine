//! tests/js の下の *.js を実行し、console の出力を同じ名前の *.out と比べる
use i3engine_js::{Host, Vm};
use std::cell::RefCell;
use std::rc::Rc;

struct Capture(Rc<RefCell<String>>);
impl Host for Capture {
    fn uncaught(&mut self, m: &str) {
        let mut s = self.0.borrow_mut();
        s.push_str("Uncaught ");
        s.push_str(m);
        s.push('\n');
    }
    fn console(&mut self, _level: u8, m: &str) {
        let mut s = self.0.borrow_mut();
        s.push_str(m);
        s.push('\n');
    }
}

/// stream は、すべての関数を文 1 つずつ読みながらコンパイルする
pub fn run(src: &str, name: &str, stream: bool) -> String {
    let out = Rc::new(RefCell::new(String::new()));
    let mut vm = Vm::new(64 << 20);
    if std::env::var("JS_DISCARD").is_ok() {
        vm.set_discard(|p, n| unsafe { core::ptr::write_bytes(p, 0, n) });
    }
    vm.gc_stress = std::env::var("JS_GC_STRESS").ok().and_then(|s| s.parse().ok()).unwrap_or(0);
    if stream {
        vm.stream_min = 0;
    }
    vm.host = Some(Box::new(Capture(out.clone())));
    if let Err(e) = vm.eval_script(src, name) {
        let mut s = out.borrow_mut();
        s.push_str("Uncaught ");
        s.push_str(&e);
        s.push('\n');
    }
    out.borrow().clone()
}

fn files(dir: &std::path::Path, out: &mut Vec<std::path::PathBuf>) {
    for e in std::fs::read_dir(dir).unwrap() {
        let p = e.unwrap().path();
        if p.is_dir() {
            files(&p, out);
        } else if p.extension().is_some_and(|x| x == "js") {
            out.push(p);
        }
    }
}

#[test]
fn captures_from_large_scope() {
    use std::fmt::Write as _;

    let mut source = String::from("(function () {\n");
    for index in 0..17_000 {
        writeln!(source, "var v{index:05} = {index};").unwrap();
    }
    source.push_str("function captureAll() {\n");
    for index in 0..17_000 {
        writeln!(source, "v{index:05};").unwrap();
    }
    source.push_str("}\nfunction read() { return [v08300, v16600]; }\n");
    source.push_str("console.log(read().join(','));\n})();");
    assert_eq!(run(&source, "large scope", false), "8300,16600\n");
}

#[test]
fn scripts() {
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/js");
    let filter = std::env::var("JS_TEST").unwrap_or_default();
    let mut list = Vec::new();
    files(&root, &mut list);
    list.sort();
    let mut failed = Vec::new();
    for p in list {
        let name = p.strip_prefix(&root).unwrap().display().to_string();
        if !name.contains(&filter) {
            continue;
        }
        let src = std::fs::read_to_string(&p).unwrap();
        let expected = std::fs::read_to_string(p.with_extension("out")).unwrap_or_default();
        for stream in [false, true] {
            let got = run(&src, &name, stream);
            if got != expected {
                failed.push(format!("== {}{}\n-- expected\n{}-- got\n{}", name, if stream { " (stream)" } else { "" }, expected, got));
            }
        }
    }
    if !failed.is_empty() {
        panic!("{} failed\n{}", failed.len(), failed.join("\n"));
    }
}
