//! スレッドごとの Vm を同時に動かす。別のスレッドから止める
use i3engine_js::Vm;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

const WORK: &str = r#"
    let s = "";
    for (let i = 0; i < 300; i++) {
        const d = new Date(2024, i % 12, 1 + i % 28, i % 24);
        s += d.getTime() + d.toString() + d.toLocaleDateString();
    }
    for (const x of new Intl.Segmenter("ja", { granularity: "word" }).segment("漢字とかな and words."))
        s += x.segment + "|";
    let h = 0;
    for (let i = 0; i < s.length; i++) h = (h * 31 + s.charCodeAt(i)) % 1000003;
    h
"#;

fn work() -> i32 {
    let mut vm = Vm::new(16 << 20);
    vm.eval_script(WORK, "work.js").unwrap().as_smi()
}

#[test]
fn many_vms() {
    i3engine_js::builtins::tz::set_default("America/New_York");
    let got: Vec<i32> = std::thread::scope(|s| {
        let all: Vec<_> = (0..8).map(|_| s.spawn(work)).collect();
        all.into_iter().map(|t| t.join().unwrap()).collect()
    });
    assert_eq!(got, vec![work(); 8]);
}

#[test]
fn stop_from_another_thread() {
    for src in [
        "for (;;);",
        "for (;;) try { for (;;); } catch {} finally { continue }",
        "(function f() { for (;;) [1].map(() => 1) })()",
        "function g() { Promise.resolve().then(g) } g()",
        "[1, 2].sort(() => { for (;;); })",
    ] {
        let stop = Arc::new(AtomicBool::new(false));
        std::thread::scope(|s| {
            s.spawn(|| {
                let mut vm = Vm::new(16 << 20);
                vm.stop = Some(stop.clone());
                let _ = vm.eval_script(src, "loop.js");
                vm.run_jobs();
            });
            std::thread::sleep(Duration::from_millis(50));
            stop.store(true, Ordering::Relaxed);
        });
    }
}
