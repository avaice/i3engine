//! 何度も動く関数を機械語にする（set_code_memory）
#![cfg(all(any(target_arch = "x86", target_arch = "x86_64"), target_os = "linux"))]

use i3engine_js::{CodeMemory, Vm};
use std::cell::Cell;

thread_local! {
    static WRITES: Cell<usize> = const { Cell::new(0) };
    static DISCARDED: Cell<usize> = const { Cell::new(0) };
    static LIVE: Cell<usize> = const { Cell::new(0) };
}

unsafe extern "C" {
    fn mmap(addr: *mut u8, len: usize, prot: i32, flags: i32, fd: i32, off: i64) -> *mut u8;
    fn mprotect(addr: *mut u8, len: usize, prot: i32) -> i32;
    fn munmap(addr: *mut u8, len: usize) -> i32;
    fn madvise(addr: *mut u8, len: usize, advice: i32) -> i32;
}

fn vm(size: usize) -> Box<Vm> {
    // 小数の精度が f64 と同じときだけ、機械語を使う
    #[cfg(target_arch = "x86")]
    unsafe {
        core::arch::asm!("fldcw [{}]", in(reg) &0x027fu16)
    };
    let mut vm = Vm::new(64 << 20);
    vm.set_code_memory(CodeMemory {
        size,
        reserve: |len| {
            LIVE.set(LIVE.get() + 1);
            let p = unsafe { mmap(core::ptr::null_mut(), len, 3, 0x22, -1, 0) };
            (p as isize != -1).then_some(p as usize)
        },
        release: |at, len| {
            LIVE.set(LIVE.get() - 1);
            unsafe { munmap(at as *mut u8, len) == 0 }
        },
        discard: |at, len| {
            DISCARDED.set(DISCARDED.get() + len);
            unsafe { madvise(at as *mut u8, len, 4) == 0 }
        },
        executable: |at, len, on| {
            WRITES.set(WRITES.get() + !on as usize);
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
    let first = WRITES.get();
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
    let full = WRITES.get() - first;
    assert!(full > 1);
    for _ in 0..20 {
        vm.gc();
    }
    assert!(DISCARDED.get() > 0);
    assert_eq!(run(&mut vm, src), expected);
    assert!(WRITES.get() - first > full);
    drop(vm);
    assert_eq!(LIVE.get(), 0);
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
        const o = { 1073741823: 'a', 40000: 'b', 7: 'c' };
        function keys() { const { 1073741823: a, 40000: b, 7: c } = o; class C { static 1000000() {} static 3() {} } return a + b + c + Object.getOwnPropertyNames(C).slice(0, 2); }
        let last;
        for (let i = 0; i < 500; i++) last = values().concat(keys());
        last.join()
    "#;
    assert_eq!(run(&mut vm, src), "0,-1,32767,-32768,32768,-32769,1073741823,-1073741824,1073741824,2147483647,abc3,1000000");
}

// 分岐の長さによらず、正しい所に飛ぶ
#[test]
fn branches_of_any_length() {
    let mut vm = vm(4 << 20);
    let src = r#"
        const wrong = [];
        for (let n = 0; n < 80; n++) {
            const body = 't += 1; '.repeat(n);
            const f = new Function('a', `let t = 0; for (let i = 0; i < 300; i++) { if (a[i & 3]) { ${body} } else { t += 1000; } } for (const x of a) { if (x === null) continue; ${body} } return t;`);
            let last;
            for (let k = 0; k < 6; k++) last = f([1, 0, null, {}]);
            if (last !== 150 * n + 150000 + 3 * n) wrong.push(n + ':' + last);
        }
        wrong.join() || 'ok'
    "#;
    assert_eq!(run(&mut vm, src), "ok");
}

// 番号の大きい Realm の関数を呼んでいる間に GC が動いてもよい
#[test]
fn calls_across_realms() {
    let mut vm = vm(1 << 20);
    vm.eval_script("function call(f, n) { return f(n); } 0", "t").unwrap();
    for _ in 0..60 {
        let realm = vm.create_page_realm().unwrap();
        let src = "function f(n) { let last = 0; for (let i = 0; i < n; i++) last = { i }.i; return last; } for (let i = 0; i < 500; i++) f(0); f";
        let f = vm.eval_script_in(realm, src, "t").unwrap();
        let (key, global) = (vm.key_from_str("f"), vm.global);
        vm.put(global, key, f, i3engine_js::shape::WRITABLE | i3engine_js::shape::CONFIGURABLE);
        vm.eval_script("for (let i = 0; i < 500; i++) call(() => i); 0", "t").unwrap();
        vm.gc_stress = 50;
        assert_eq!(run(&mut vm, "call(f, 100)"), "99");
        vm.gc_stress = 0;
    }
}

// 埋め込む側の関数は、this の Host オブジェクトの Realm で動き、呼び出しの後は元の Realm に戻る
#[test]
fn host_calls_across_realms() {
    use i3engine_js::{Value, builtins, shape};
    fn make(vm: &mut Vm) -> (Value, Value) {
        let proto = vm.new_plain();
        let s = vm.fixed_host_shape(proto, 1, 0);
        let o = vm.new_object(s);
        let tag = vm.host_value(3);
        vm.set_fixed(o, 0, tag);
        let f = builtins::native(vm, "where", 0, |vm, _, _| Ok(Value::smi(vm.current_realm() as i32)));
        (o, f)
    }
    let mut vm = vm(1 << 20);
    vm.gc_enabled = false;
    let outer = vm.current_realm();
    let inner = vm.create_page_realm().unwrap();
    let a = make(&mut vm);
    let b = vm.with_realm(inner, make);
    vm.eval_script("function call(f, o, A) { const r = [f.call(o), o.where()]; return r + ([].constructor === A ? '' : ' leaked'); } 0", "t").unwrap();
    let global = vm.global;
    for (o, realm) in [(a.0, outer), (b.0, inner)] {
        for f in [a.1, b.1] {
            for (name, v) in [("o", o), ("f", f)] {
                vm.put_str(global, name, v, shape::WRITABLE | shape::CONFIGURABLE);
            }
            vm.put_str(o, "where", f, shape::WRITABLE | shape::CONFIGURABLE);
            let src = "{ const seen = new Set(); for (let i = 0; i < 300; i++) seen.add(call(f, o, Array)); [...seen].join('|') }";
            assert_eq!(run(&mut vm, src), format!("{realm},{realm}"));
            assert_eq!(vm.current_realm(), outer);
        }
    }
}

// 機械語が見積もりより長くて置けなかった関数も、場所が空けば機械語にする
#[test]
fn retries_when_room_is_freed() {
    use i3engine_js::Value;
    let mut late = 0;
    for fillers in 0..40 {
        let mut vm = vm(64 << 10);
        vm.eval_script("var kept = []; function fill() { const f = new Function('a', 'let t = 0; ' + 't = t + a; '.repeat(12) + 'return t'); kept.push(f); return f; } 0", "t").unwrap();
        // 小数の計算は、機械語が長くなる
        let heavy = vm.eval_script("var heavy = new Function('a', 'let t = 0.5; ' + 't = t + a; '.repeat(150) + 'return t'); heavy", "t").unwrap();
        let fill = vm.eval_script("fill", "t").unwrap();
        for _ in 0..fillers {
            let f = vm.call(fill, Value::UNDEFINED, &[]).ok().unwrap();
            for _ in 0..60 {
                vm.call(f, Value::UNDEFINED, &[Value::smi(1)]).ok().unwrap();
            }
        }
        let compiles = |vm: &mut Vm| {
            let first = WRITES.get();
            for _ in 0..120 {
                let v = vm.call(heavy, Value::UNDEFINED, &[Value::smi(1)]).ok().unwrap();
                assert_eq!(vm.to_number(v).ok(), Some(150.5));
            }
            WRITES.get() > first
        };
        if compiles(&mut vm) {
            continue;
        }
        vm.eval_script("kept = null; 0", "t").unwrap();
        for _ in 0..20 {
            vm.stack_base = 0;
            vm.gc();
        }
        assert!(compiles(&mut vm), "{fillers}");
        late += 1;
    }
    assert!(late > 0);
}
