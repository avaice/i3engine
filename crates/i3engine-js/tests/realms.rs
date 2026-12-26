//! 1 つの Vm の中の、いくつもの Realm（iframe の文書）と GC
use i3engine_js::{Host, Vm};
use std::cell::Cell;
use std::rc::Rc;

struct Quiet;
impl Host for Quiet {
    fn uncaught(&mut self, m: &str) {
        panic!("uncaught {m}");
    }
    fn console(&mut self, _level: u8, _m: &str) {}
}

/// 捨てたことを数える
struct Kept(Rc<Cell<u32>>);
impl Drop for Kept {
    fn drop(&mut self) {
        self.0.set(self.0.get() + 1);
    }
}

fn new_vm() -> Box<Vm> {
    let mut vm = Vm::new(64 << 20);
    vm.gc_stress = std::env::var("JS_GC_STRESS").ok().and_then(|s| s.parse().ok()).unwrap_or(0);
    vm.host = Some(Box::new(Quiet));
    vm
}

/// Realm を作り、外の大域オブジェクトに name で見せる
fn open(vm: &mut Vm, name: &str) -> u32 {
    let realm = vm.create_page_realm().unwrap();
    vm.with_realm(realm, |vm| vm.host = Some(Box::new(Quiet)));
    let inner = vm.realm_global(realm);
    let (key, outer) = (vm.key_from_str(name), vm.global);
    vm.put(outer, key, inner, i3engine_js::shape::WRITABLE | i3engine_js::shape::CONFIGURABLE);
    realm
}

fn text(vm: &mut Vm, src: &str) -> String {
    let v = vm.eval_script(src, "t").unwrap();
    let s = vm.to_string(v).ok().unwrap();
    vm.to_rust(s)
}

fn gcs(vm: &mut Vm) {
    for _ in 0..3 {
        vm.gc();
        vm.run_jobs();
    }
}

// 今の Realm でないものの WeakMap・WeakRef・FinalizationRegistry も、GC で正しく扱う
#[test]
fn weak_collections() {
    let mut vm = new_vm();
    let realm = open(&mut vm, "inner");
    let make = "var map = new WeakMap(), key = {}, chain = {}, ref = new WeakRef(key), freed = 0, registry = new FinalizationRegistry(() => freed++);
        map.set(key, { list: [1, 2, 3] }); map.set(map.get(key), 'next');
        for (let i = 0; i < 300; i++) { map.set({}, { i }); registry.register({ i }, 0); } 0";
    vm.eval_script(make, "t").unwrap();
    vm.eval_script_in(realm, make, "t").unwrap();
    let look = "map.get(key).list.join() + map.get(map.get(key)) + (ref.deref() === key)";
    for _ in 0..3 {
        gcs(&mut vm);
        vm.eval_script("for (let i = 0; i < 20000; i++) ({ i }); 0", "t").unwrap();
        assert_eq!(text(&mut vm, look), "1,2,3nexttrue");
        assert_eq!(text(&mut vm, "WeakMap.prototype.get.call(inner.map, inner.key).list.join() + inner.map.get(inner.map.get(inner.key)) + (inner.ref.deref() === inner.key)"), "1,2,3nexttrue");
    }
    assert_eq!(text(&mut vm, "[freed > 200, inner.freed > 200].join()"), "true,true");
    assert_eq!(text(&mut vm, "[WeakMap, inner.WeakMap].map((C) => { try { WeakMap.prototype.get.call(C.prototype, {}); } catch (e) { return e.name; } }).join()"), "TypeError,TypeError");
}

// 使い終えた Realm は、中のものを持っている間は動き、届かなくなったら捨てる
#[test]
fn retired_realms() {
    let mut vm = new_vm();
    let dropped = Rc::new(Cell::new(0));
    let realm = open(&mut vm, "inner");
    vm.eval_script_in(realm, "var n = 1; function count() { return ++n; } var plain = { a: 1 }; const lexical = 5; let bare = () => lexical; var map = Object.setPrototypeOf(new WeakMap(), null);", "t").unwrap();
    vm.eval_script("var count = inner.count, plain = Object.setPrototypeOf(inner.plain, null), bare = inner.eval('bare'), map = inner.map, key = {}; WeakMap.prototype.set.call(map, key, { v: 7 }); delete globalThis.inner; 0", "t").unwrap();
    vm.retire_realm(realm, Box::new(Kept(dropped.clone())), 0);
    gcs(&mut vm);
    assert_eq!((dropped.get(), vm.realm_count()), (0, 2));
    assert_eq!(text(&mut vm, "count(); [count(), bare(), plain.a].join()"), "3,5,1");

    // 別の Realm が同じ番号を使っても混ざらない
    vm.eval_script("count = bare = null; for (let i = 0; i < 1000; i++) ({ i }); 0", "t").unwrap();
    // スタックに残ったものを消す（JS のレジスタと、GC が保守的に走査する Rust のスタック）
    text(&mut vm, "(function f(n) { return n ? f(n - 1) : 0; })(50)");
    text(&mut vm, "(function f(n) { return n ? [n - 1].map(f)[0] : 0; })(50)");
    gcs(&mut vm);
    if dropped.get() == 0 {
        diagnose(&mut vm, &dropped);
    }
    assert_eq!((dropped.get(), vm.realm_count()), (1, 1));
    let next = open(&mut vm, "inner");
    assert_eq!(next, realm);
    assert_eq!(text(&mut vm, "[typeof inner.n, plain.a, WeakMap.prototype.get.call(map, key).v].join()"), "undefined,1,7");
}

// ジョブや reject が残っていても、捨てた後で動いて壊れない
#[test]
fn retired_with_pending_jobs() {
    let mut vm = new_vm();
    let dropped = Rc::new(Cell::new(0));
    vm.eval_script("var log = [], waiting = [];", "t").unwrap();
    for i in 0..40 {
        let realm = open(&mut vm, "inner");
        vm.eval_script("inner.log = log; inner.waiting = waiting;", "t").unwrap();
        vm.eval_script_in(realm, &format!("Promise.resolve().then(() => log.push({i})); new Promise((done) => {{ if ({i} % 8 === 0) waiting.push(done); }}).then(() => log.push('late {i}')); (async () => {{ await 0; await new Promise(() => {{}}); }})(); class A {{ #x = {i}; get x() {{ return this.#x; }} }} new ShadowRealm().evaluate('globalThis.y = {i}');"), "t").unwrap();
        vm.eval_script("delete globalThis.inner; 0", "t").unwrap();
        vm.retire_realm(realm, Box::new(Kept(dropped.clone())), 0);
        if i % 3 == 0 {
            vm.gc();
        }
        vm.run_jobs();
    }
    gcs(&mut vm);
    assert_eq!(text(&mut vm, "[log.length, log[39]].join()"), "40,39");
    assert!(dropped.get() >= 30, "{}", dropped.get());
    assert!(vm.realm_count() <= 20, "{}", vm.realm_count());
    vm.eval_script("waiting.forEach((done) => done()); waiting = null; 0", "t").unwrap();
    vm.run_jobs();
    assert_eq!(text(&mut vm, "log.slice(40).join()"), "late 0,late 8,late 16,late 24,late 32");
}

// 使い終えた Realm の ShadowRealm も、作っている途中の GC で捨てない
#[test]
fn shadow_realm_of_a_retired_realm() {
    let mut vm = new_vm();
    let realm = open(&mut vm, "inner");
    vm.eval_script("var Shadow = inner.ShadowRealm; delete globalThis.inner; 0", "t").unwrap();
    vm.retire_realm(realm, Box::new(()), 0);
    vm.gc_stress = 1;
    for _ in 0..8 {
        assert_eq!(text(&mut vm, "var shadow = Reflect.construct(Shadow, []); shadow.evaluate('globalThis.z = [1, 2].map((v) => v * 2).join()'); shadow.evaluate('z')"), "2,4");
        assert_eq!(text(&mut vm, "[1].map(() => { class S extends Shadow { x = 1; } return new S(); })[0].evaluate('typeof Array + typeof z')"), "functionundefined");
    }
}

/// 調査用（あとで消す）: 生き残った Realm を指していそうな、スタックの語を出す
#[inline(never)]
fn diagnose(vm: &mut Vm, dropped: &Rc<Cell<u32>>) {
    use i3engine_js::value::Value;
    use std::io::Write;
    let mut err = std::io::stderr();
    let here = 0usize;
    let from = &here as *const usize as usize & !3;
    let words: Vec<(usize, u32)> = (from..vm.stack_base).step_by(4).map(|p| (vm.stack_base - p, unsafe { (p as *const u32).read_volatile() })).collect();
    for (at, w) in words {
        if vm.heap.is_cell(Value(w)) {
            let _ = writeln!(err, "stack -{at}: {w:#x} kind {:?} flags {:#x} head {:#x}", vm.heap.kind(Value(w)), vm.heap.flags(Value(w)), vm.heap.r32(Value(w).off()));
        }
    }
    let _ = writeln!(err, "base {:#x} heap {:#x}", vm.stack_base, vm.heap.used());
    let base = vm.stack_base;
    vm.stack_base = 0;
    vm.gc();
    vm.stack_base = base;
    let _ = writeln!(err, "without stack: dropped {} realms {}", dropped.get(), vm.realm_count());
}
