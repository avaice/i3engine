//! コンパイルした結果を取り出して別の Vm に入れても、同じに動く（template::export / import）
use i3engine_js::{Host, Value, Vm, template};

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

/// ブラウザの組み込みの JS と同じ形（全体が 1 つの関数）。probe(0) は最初の Vm でも呼び、probe(1) は入れた先で初めて呼ぶ
const SRC: &str = r#"(function (N) {
  'use strict';
  const tag = (s, ...v) => s.raw.join('|') + v.join(',');
  // テンプレートの配列は取り出せないので、この関数だけは入れた先でコンパイルし直す
  function tagged() { return tag`a${1}b${2}c`; }
  class A {
    #p = 1.5;
    static s = 'st';
    x = -0;
    get p() { return this.#p; }
    m(a = 2) { return a * this.#p; }
  }
  class B extends A {
    constructor() { super(); this.y = 'π∑'; }
    m(a) { return super.m(a) + 1; }
  }
  function* gen() { yield 1; yield 2; }
  const later = function namedLater(q) {
    try { null.x; } catch (e) { return e instanceof TypeError ? q + 0.25 : -1; }
  };
  const sloppy = new Function('a', 'arguments[0] = 9; return a;');
  return function probe(k) {
    if (k === 0) {
      const b = new B();
      return [b.p, b.m(4), Object.is(b.x, -0), b.y, A.s, [...gen()].join(), 1e21, 0xffffffff, tagged(),
        /a+b/gi.source, String(A).length, String(B.prototype.m), N.v, sloppy(1)].join(';');
    }
    return [later(3), later.name, (() => eval('k + 40'))(), String(later).length, new A().m()].join(';');
  };
})"#;

/// code を実行して probe を作り、probe(k) の結果を文字列で返す
fn probe(vm: &mut Vm, code: Value, ks: &[i32]) -> Vec<String> {
    vm.roots.push(code);
    let n = vm.eval_script("({ v: 7 })", "n").unwrap();
    vm.roots.push(n);
    let f = vm.run_script(code).unwrap_or_else(|_| panic!("run"));
    vm.roots.push(f);
    let p = vm.call(f, Value::UNDEFINED, &[n]).unwrap_or_else(|_| panic!("call"));
    vm.roots.push(p);
    let out = ks
        .iter()
        .map(|&k| {
            let v = vm.call(p, Value::UNDEFINED, &[Value::smi(k)]).unwrap_or_else(|_| panic!("probe({})", k));
            vm.to_rust(v)
        })
        .collect();
    vm.roots.truncate(vm.roots.len() - 4);
    out
}

#[test]
fn imported_code_runs_the_same() {
    // そのまま動かした結果
    let mut plain = new_vm();
    let code = plain.compile(SRC, "t.js").unwrap();
    let want = probe(&mut plain, code, &[0, 1]);
    assert_eq!(want[0], "1.5;7;true;π∑;st;1,2;1e+21;4294967295;a|b|c1,2;a+b;".to_string() + &want[0][want[0].find(";a+b;").unwrap() + 5..]);

    // 最初の Vm では probe(0) まで動かしてから取り出す
    let mut first = new_vm();
    let code = first.compile(SRC, "t.js").unwrap();
    first.roots.push(code);
    assert_eq!(probe(&mut first, code, &[0]), want[..1]);
    let t = template::export(&first, code).expect("export");
    drop(first);

    // 入れた先で同じ結果になる。同じものを 2 回入れてもよい
    for _ in 0..2 {
        let mut vm = new_vm();
        let code = template::import(&mut vm, &t);
        assert_eq!(probe(&mut vm, code, &[0, 1]), want);
        // バイトコードを捨てさせてから（GC を何度も越える）もう一度
        vm.roots.push(code);
        for _ in 0..12 {
            vm.gc();
        }
        assert_eq!(probe(&mut vm, code, &[1, 0]), [want[1].clone(), want[0].clone()]);
    }
}

/// f（全体の関数）を呼んで probe を作る
fn make_probe(vm: &mut Vm, code: Value) -> Value {
    vm.roots.push(code);
    let n = vm.eval_script("({ v: 7 })", "n").unwrap();
    vm.roots.push(n);
    let f = vm.run_script(code).unwrap_or_else(|_| panic!("run"));
    vm.roots.push(f);
    let p = vm.call(f, Value::UNDEFINED, &[n]).unwrap_or_else(|_| panic!("call"));
    vm.roots.truncate(vm.roots.len() - 3);
    p
}

#[test]
fn compiled_functions_come_compiled() {
    // そのままなら、probe は呼ばれるまでコンパイルされない
    let mut first = new_vm();
    let code = first.compile(SRC, "t.js").unwrap();
    first.roots.push(code);
    let p = make_probe(&mut first, code);
    first.roots.push(p);
    assert!(first.is_lazy(first.fixed(p, 0)));
    // 呼んでから取り出すと、入れた先では最初からコンパイル済み
    first.call(p, Value::UNDEFINED, &[Value::smi(0)]).unwrap_or_else(|_| panic!("probe"));
    assert!(!first.is_lazy(first.fixed(p, 0)));
    let t = template::export(&first, code).expect("export");
    let mut vm = new_vm();
    let code = template::import(&mut vm, &t);
    let p = make_probe(&mut vm, code);
    assert!(!vm.is_lazy(vm.fixed(p, 0)));
}
