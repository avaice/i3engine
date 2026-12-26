//! 解析や実行の途中で、埋め込む側に戻る（pulse）
use i3engine_js::{Vm, pulse};
use std::sync::atomic::{AtomicU32, Ordering};

static BEATS: AtomicU32 = AtomicU32::new(0);

fn beat() {
    BEATS.fetch_add(1, Ordering::Relaxed);
}

fn count(vm: &mut Vm, src: &str) -> u32 {
    BEATS.store(0, Ordering::Relaxed);
    vm.eval_script(src, "pulse.js").unwrap();
    BEATS.load(Ordering::Relaxed)
}

// 口はプロセスに 1 つなので、まとめて試す
#[test]
fn beats_while_working() {
    let mut vm = Vm::new(64 << 20);
    pulse::set(Some(beat));
    assert_eq!(count(&mut vm, "1 + 1"), 0);
    // 繰り返し、関数の呼び出し、組み込み関数、解析
    assert!(count(&mut vm, "for (let i = 0; i < 100000; i++);") >= 20);
    assert!(count(&mut vm, "{ let i = 0; do { i++ } while (i < 100000) }") >= 20);
    assert!(count(&mut vm, "{ let i = 0; a: do { i++ } while (i < 100000) }") >= 20);
    assert!(count(&mut vm, "(function f(n) { return n < 2 ? n : f(n - 1) + f(n - 2) })(22)") >= 5);
    assert!(count(&mut vm, "Array.from({ length: 20000 }, Math.abs)") >= 20);
    assert!(count(&mut vm, &"var a = 1;\n".repeat(10000)) >= 10);
    assert!(count(&mut vm, &format!("var a = [{}]", "1,".repeat(50000))) >= 10);
    assert!(count(&mut vm, &format!("var a = {{{}}}", "a:1,".repeat(50000))) >= 10);
    pulse::set(None);
    assert_eq!(count(&mut vm, "for (let i = 0; i < 100000; i++);"), 0);
}
