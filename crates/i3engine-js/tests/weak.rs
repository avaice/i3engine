//! WeakMap・WeakSet・WeakRef・FinalizationRegistry と GC。
//! 保守的なスタックの走査で偶然生き残るものがあるので、「消えるべきもの」は多めに作って割合で確かめる。
use i3engine_js::builtins::collections::T_COUNT;
use i3engine_js::{Host, Vm};

struct Quiet;
impl Host for Quiet {
    fn uncaught(&mut self, m: &str) {
        panic!("uncaught {}", m);
    }
    fn console(&mut self, _level: u8, _m: &str) {}
}

fn new_vm() -> Box<Vm> {
    let mut vm = Vm::new(64 << 20);
    vm.host = Some(Box::new(Quiet));
    vm
}

fn run(vm: &mut Vm, src: &str) -> f64 {
    let v = vm.eval_script(src, "weak.rs").unwrap();
    vm.num(v)
}

/// 表の項目の数（WeakMap・WeakSet の名前を指定）
fn count(vm: &mut Vm, name: &str) -> i32 {
    let o = vm.eval_script(name, "weak.rs").unwrap();
    let t = vm.fixed(o, 0);
    vm.array_get(t, T_COUNT).as_smi()
}

fn gcs(vm: &mut Vm) {
    for _ in 0..3 {
        vm.gc();
    }
}

#[test]
fn weakmap_dead_keys_are_removed() {
    let mut vm = new_vm();
    run(&mut vm, "globalThis.wm = new WeakMap(); globalThis.keep = {}; wm.set(keep, 'live');\
        (function () { for (let i = 0; i < 200; i++) wm.set({}, { i }) })(); 0");
    assert_eq!(count(&mut vm, "wm"), 201);
    gcs(&mut vm);
    let n = count(&mut vm, "wm");
    assert!(n >= 1 && n <= 40, "left {}", n);
    assert_eq!(run(&mut vm, "wm.get(keep) === 'live' ? 1 : 0"), 1.0);
    assert_eq!(run(&mut vm, "wm.has(keep) ? 1 : 0"), 1.0);
    // 消えた後も使える（表を作り直す数を入れる）
    run(&mut vm, "(function () { for (let i = 0; i < 500; i++) wm.set({}, i) })(); 0");
    gcs(&mut vm);
    assert_eq!(run(&mut vm, "wm.get(keep) === 'live' ? 1 : 0"), 1.0);
    assert!(count(&mut vm, "wm") <= 60);
}

#[test]
fn weakset_dead_keys_are_removed() {
    let mut vm = new_vm();
    run(&mut vm, "globalThis.ws = new WeakSet(); globalThis.keep = {}; ws.add(keep);\
        (function () { for (let i = 0; i < 200; i++) ws.add({}) })(); 0");
    assert_eq!(count(&mut vm, "ws"), 201);
    gcs(&mut vm);
    assert!(count(&mut vm, "ws") <= 40);
    assert_eq!(run(&mut vm, "ws.has(keep) ? 1 : 0"), 1.0);
}

#[test]
fn value_lives_only_while_key_lives() {
    let mut vm = new_vm();
    // 値は WeakMap からしか指されない。WeakRef で生死を見る
    run(&mut vm, "globalThis.wm = new WeakMap(); globalThis.keys = []; globalThis.refs = [];\
        (function () { for (let i = 0; i < 50; i++) { const k = {}; const v = { i }; keys[i] = k; wm.set(k, v); refs[i] = new WeakRef(v) } })(); 0");
    gcs(&mut vm);
    // キーが生きている間は、値は全部残る
    assert_eq!(run(&mut vm, "(function () { let c = 0; for (let i = 0; i < 50; i++) if (refs[i].deref() && refs[i].deref().i === i) c++; return c })()"), 50.0);
    assert_eq!(run(&mut vm, "(function () { let c = 0; for (let i = 0; i < 50; i++) if (wm.get(keys[i]).i === i) c++; return c })()"), 50.0);
    // キーを手放すと、値も消える
    run(&mut vm, "keys = null; 0");
    gcs(&mut vm);
    let dead = run(&mut vm, "(function () { let c = 0; for (let i = 0; i < 50; i++) if (refs[i].deref() === undefined) c++; return c })()");
    assert!(dead >= 25.0, "dead {}", dead);
}

#[test]
fn ephemeron_chain() {
    let mut vm = new_vm();
    // k0 -> k1 -> ... -> k9。k0 だけが外から指される。残りは前のキーの値としてだけ生きる
    run(&mut vm, "globalThis.wm = new WeakMap(); globalThis.head = {}; globalThis.tail = null;\
        (function () { let k = head; for (let i = 0; i < 9; i++) { const n = { i }; wm.set(k, n); k = n } tail = new WeakRef(k) })(); 0");
    gcs(&mut vm);
    assert_eq!(count(&mut vm, "wm"), 9);
    assert_eq!(run(&mut vm, "(function () { let k = head, c = 0; while (wm.has(k)) { k = wm.get(k); c++ } return c })()"), 9.0);
    assert_eq!(run(&mut vm, "tail.deref() !== undefined ? 1 : 0"), 1.0);
    // 先頭を手放すと、連鎖が全部消える
    run(&mut vm, "head = null; 0");
    gcs(&mut vm);
    let n = count(&mut vm, "wm");
    assert!(n <= 4, "left {}", n);
}

#[test]
fn ephemeron_cycle_and_self_reference() {
    let mut vm = new_vm();
    // 値がキー自身や WeakMap を指していても、キーが死ねば消える
    run(&mut vm, "globalThis.wm = new WeakMap(); globalThis.refs = [];\
        (function () { for (let i = 0; i < 60; i++) { const k = {}; wm.set(k, { k, wm }); refs[i] = new WeakRef(k) } })(); 0");
    gcs(&mut vm);
    assert!(count(&mut vm, "wm") <= 30);
    let dead = run(&mut vm, "(function () { let c = 0; for (let i = 0; i < 60; i++) if (refs[i].deref() === undefined) c++; return c })()");
    assert!(dead >= 30.0, "dead {}", dead);
}

#[test]
fn weakmap_inside_weakmap_value() {
    let mut vm = new_vm();
    // 内側の WeakMap は外側の値としてだけ生きている。内側のキーは外から指される
    run(&mut vm, "globalThis.outer = new WeakMap(); globalThis.k1 = {}; globalThis.k2 = {};\
        (function () { const inner = new WeakMap(); inner.set(k2, 'deep'); outer.set(k1, inner) })(); 0");
    gcs(&mut vm);
    assert_eq!(run(&mut vm, "outer.get(k1).get(k2) === 'deep' ? 1 : 0"), 1.0);
}

#[test]
fn weakref_clears() {
    let mut vm = new_vm();
    run(&mut vm, "globalThis.keep = {}; globalThis.krefs = new WeakRef(keep); globalThis.refs = [];\
        (function () { for (let i = 0; i < 50; i++) refs[i] = new WeakRef({ i }) })(); 0");
    gcs(&mut vm);
    assert_eq!(run(&mut vm, "krefs.deref() === keep ? 1 : 0"), 1.0);
    let dead = run(&mut vm, "(function () { let c = 0; for (let i = 0; i < 50; i++) if (refs[i].deref() === undefined) c++; return c })()");
    assert!(dead >= 25.0, "dead {}", dead);
}

#[test]
fn finalization_registry_callbacks() {
    let mut vm = new_vm();
    run(&mut vm, "globalThis.log = []; globalThis.sum = 0; globalThis.calls = 0;\
        globalThis.reg = new FinalizationRegistry(h => { calls++; sum += h });\
        globalThis.keep = {}; reg.register(keep, 100000);\
        globalThis.tok = {};\
        (function () { for (let i = 1; i <= 50; i++) reg.register({}, i) })(); 0");
    gcs(&mut vm);
    vm.run_jobs();
    let calls = run(&mut vm, "calls");
    let sum = run(&mut vm, "sum");
    assert!(calls >= 25.0 && calls <= 50.0, "calls {}", calls);
    assert!(sum < 100000.0, "keep's callback must not run: {}", sum);
    // 登録を外したものは呼ばれない
    run(&mut vm, "(function () { const o = {}; reg.register(o, 1000000, tok); reg.unregister(tok) })(); 0");
    gcs(&mut vm);
    vm.run_jobs();
    assert!(run(&mut vm, "sum") < 1000000.0);
    // 生きていれば何度 GC しても呼ばれない
    let before = run(&mut vm, "calls");
    gcs(&mut vm);
    vm.run_jobs();
    assert_eq!(run(&mut vm, "calls"), before);
    assert_eq!(run(&mut vm, "keep && 1"), 1.0);
}

#[test]
fn gc_during_weakmap_growth() {
    // GC を何度も挟みながら、表の作り直しを繰り返しても壊れない
    let mut vm = Vm::new(16 << 20);
    vm.host = Some(Box::new(Quiet));
    run(&mut vm, "globalThis.wm = new WeakMap(); globalThis.live = [];\
        for (let i = 0; i < 20000; i++) { const k = {}; wm.set(k, [i]); if (i % 100 === 0) live[live.length] = k } 0");
    gcs(&mut vm);
    assert_eq!(run(&mut vm, "(function () { let c = 0; for (let i = 0; i < live.length; i++) if (wm.get(live[i])[0] === i * 100) c++; return c })()"), 200.0);
}

#[test]
fn map_survives_gc() {
    let mut vm = Vm::new(8 << 20);
    vm.host = Some(Box::new(Quiet));
    run(&mut vm, "globalThis.m = new Map(); globalThis.s = new Set();\
        for (let i = 0; i < 30000; i++) { m.set('k' + (i % 3000), { i }); s.add('s' + (i % 2000)); if (i % 7 === 0) m.delete('k' + (i % 100)) } 0");
    gcs(&mut vm);
    assert_eq!(run(&mut vm, "s.size"), 2000.0);
    assert_eq!(run(&mut vm, "(function () { let c = 0; for (const [k, v] of m) if ('k' + (v.i % 3000) === k) c++; return c === m.size ? 1 : 0 })()"), 1.0);
}
