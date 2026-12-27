//! 何度も動く関数を機械語にする（set_code_memory）
#![cfg(all(target_arch = "x86_64", target_os = "linux"))]

use i3engine_js::{CodeMemory, Vm};
use std::sync::atomic::{AtomicUsize, Ordering::Relaxed};

static WRITES: AtomicUsize = AtomicUsize::new(0);
static DISCARDED: AtomicUsize = AtomicUsize::new(0);
static LIVE: AtomicUsize = AtomicUsize::new(0);

unsafe extern "C" {
    fn mmap(addr: *mut u8, len: usize, prot: i32, flags: i32, fd: i32, off: i64) -> *mut u8;
    fn mprotect(addr: *mut u8, len: usize, prot: i32) -> i32;
    fn munmap(addr: *mut u8, len: usize) -> i32;
    fn madvise(addr: *mut u8, len: usize, advice: i32) -> i32;
}

fn vm(size: usize) -> Box<Vm> {
    let mut vm = Vm::new(64 << 20);
    vm.set_code_memory(CodeMemory {
        size,
        reserve: |len| {
            LIVE.fetch_add(1, Relaxed);
            let p = unsafe { mmap(core::ptr::null_mut(), len, 3, 0x22, -1, 0) };
            (p as isize != -1).then_some(p as usize)
        },
        release: |at, len| {
            LIVE.fetch_sub(1, Relaxed);
            unsafe { munmap(at as *mut u8, len) == 0 }
        },
        discard: |at, len| {
            DISCARDED.fetch_add(len, Relaxed);
            unsafe { madvise(at as *mut u8, len, 4) == 0 }
        },
        executable: |at, len, on| {
            WRITES.fetch_add(!on as usize, Relaxed);
            unsafe { mprotect(at as *mut u8, len, if on { 5 } else { 3 }) == 0 }
        },
    });
    vm
}

fn run(vm: &mut Vm, src: &str) -> String {
    let v = vm.eval_script(src, "t").unwrap();
    let v = vm.to_string(v).unwrap();
    vm.to_rust(v).to_string()
}

// 領域がいっぱいになっても続けられ、使わなくなった関数の場所を、次の関数が使う
#[test]
fn fills_and_reuses() {
    let mut vm = vm(64 << 10);
    let first = WRITES.load(Relaxed);
    let src = r#"
        var sum = 0;
        for (let n = 0; n < 200; n++) {
            const f = new Function('a', 'let t = 0; for (let i = 0; i < 1500; i++) t += (a + i) % ' + (n + 2) + '; return t');
            sum += f(n);
        }
        sum
    "#;
    let expected = (0..200u64).map(|n| (0..1500).map(|i| (n + i) % (n + 2)).sum::<u64>()).sum::<u64>().to_string();
    assert_eq!(run(&mut vm, src), expected);
    let full = WRITES.load(Relaxed) - first;
    assert!(full > 1);
    for _ in 0..20 {
        vm.gc();
    }
    assert!(DISCARDED.load(Relaxed) > 0);
    assert_eq!(run(&mut vm, src), expected);
    assert!(WRITES.load(Relaxed) - first > full);
    drop(vm);
    assert_eq!(LIVE.load(Relaxed), 0);
}

// 予約できなければ、機械語にせずに動く
#[test]
fn without_memory() {
    let mut vm = Vm::new(16 << 20);
    vm.set_code_memory(CodeMemory { size: 1 << 20, reserve: |_| None, release: |_, _| false, discard: |_, _| false, executable: |_, _, _| false });
    assert_eq!(run(&mut vm, "let t = 0; for (let i = 0; i < 5000; i++) t += i; t"), "12497500");
}

// 機械語で済まない命令も、1 回だけ実行する
#[test]
fn global_lookup_runs_once() {
    let mut vm = vm(1 << 20);
    let src = r#"
        let traps = 0, thrown = 0;
        Object.setPrototypeOf(globalThis, new Proxy({}, { has(t, k) { traps += k === 'missing'; return false; } }));
        function read() { return missing; }
        for (let i = 0; i < 500; i++) {
            try { read(); } catch (e) { thrown += e instanceof ReferenceError && e.message === 'missing is not defined'; }
        }
        traps + ' ' + thrown
    "#;
    assert_eq!(run(&mut vm, src), "500 500");
}

// 書いた整数がそのままの値になる
#[test]
fn integers() {
    let mut vm = vm(1 << 20);
    let src = r#"
        function values() { return [0, -1, 32767, -32768, 32768, -32769, 1073741823, -1073741824, 1073741824, 2147483647]; }
        let last;
        for (let i = 0; i < 500; i++) last = values();
        last.join()
    "#;
    assert_eq!(run(&mut vm, src), "0,-1,32767,-32768,32768,-32769,1073741823,-1073741824,1073741824,2147483647");
}
