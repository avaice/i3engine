//! 空きのページを返すフック（0 で埋め直すだけのホスト版）
use i3engine_js::Vm;
use std::sync::Mutex;

static CALLS: Mutex<Vec<(usize, usize)>> = Mutex::new(Vec::new());

fn hook(p: *mut u8, n: usize) {
    CALLS.lock().unwrap().push((p as usize, n));
    // DONTNEED と同じ: 次に読むと 0
    unsafe { core::ptr::write_bytes(p, 0, n) };
}

#[test]
fn discards_freed_pages() {
    let mut vm = Vm::new(256 << 20);
    vm.set_discard(hook);
    let src = r#"
        let keep = [];
        for (let i = 0; i < 50; i++) keep.push({ i, s: 'k' + i });
        let junk = [];
        for (let i = 0; i < 3000; i++) junk.push(new Array(2000).fill(i));
        for (let i = 0; i < 20000; i++) junk.push({ a: i, b: [i] });
        junk = null;
        function churn() { let j = []; for (let i = 0; i < 3000; i++) j.push(new Array(2000).fill(i)); return j.length; }
        churn(); churn();
    "#;
    vm.eval_script(src, "t").unwrap();
    vm.gc();
    let n = vm.discarded_bytes();
    assert!(n > (8 << 20), "discarded {n}");
    for &(p, len) in CALLS.lock().unwrap().iter() {
        assert!(p % 4096 == 0 && len % 4096 == 0 && len >= 4096);
    }
    // 返したあとも使える
    let v = vm
        .eval_script("let t = 0; for (let i = 0; i < 3000; i++) t += new Array(2000).fill(1).length; t + keep.length + keep[49].s.length", "t2")
        .unwrap();
    let v = vm.to_string(v).unwrap();
    assert_eq!(vm.to_rust(v), "6000053");
    vm.gc();
}
