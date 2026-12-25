//! ES モジュール: つなぐ・評価する・名前空間
use i3engine_js::Vm;
use std::collections::BTreeMap;

/// files を読み込んで entry を評価し、globalThis.log を返す（エラーはその文字列）
fn run(files: &[(&str, &str)], entry: &str) -> String {
    let normal = run_with(files, entry, 0);
    // 確保のたびに GC しても同じ（根の漏れを見つける）
    assert_eq!(run_with(files, entry, 1), normal);
    normal
}

fn run_with(files: &[(&str, &str)], entry: &str, gc_stress: u32) -> String {
    let mut vm = Vm::new(32 << 20);
    vm.gc_stress = gc_stress;
    vm.eval_script("globalThis.log = [];", "setup").unwrap();
    let mut ids: BTreeMap<String, u32> = BTreeMap::new();
    let r = load(&mut vm, files, entry, &mut ids).and_then(|id| {
        vm.module_link(id)?;
        vm.module_evaluate(id)
    });
    let log = vm.eval_script("log.join(' ')", "read").unwrap();
    let log = vm.to_rust(log);
    match r {
        Ok(()) => log,
        Err(e) => if log.is_empty() { e } else { format!("{log} | {e}") },
    }
}

fn load(vm: &mut Vm, files: &[(&str, &str)], name: &str, ids: &mut BTreeMap<String, u32>) -> Result<u32, String> {
    if let Some(&id) = ids.get(name) {
        return Ok(id);
    }
    let text = files.iter().find(|(n, _)| *n == name).ok_or(format!("no file {name}"))?.1;
    let id = vm.module_compile(text.to_string(), name)?;
    ids.insert(name.to_string(), id);
    let requests: Vec<String> = vm.module_requests(id).to_vec();
    for (i, r) in requests.iter().enumerate() {
        let dep = load(vm, files, r, ids)?;
        vm.module_set_request(id, i, dep);
    }
    Ok(id)
}

#[test]
fn named_default_and_order() {
    let files = [
        ("main", "import add, { n as count, inc } from 'lib'; log.push('main', add(1, 2), count); inc(); log.push(count);"),
        ("lib", "log.push('lib'); export let n = 0; export function inc() { n++; } export default function (a, b) { return a + b; }"),
    ];
    assert_eq!(run(&files, "main"), "lib main 3 0 1");
}

#[test]
fn live_binding_from_closure() {
    let files = [
        ("main", "import { n, inc } from 'lib'; const read = () => n; inc(); inc(); log.push(read());"),
        ("lib", "export let n = 0; export const inc = () => { n += 1; };"),
    ];
    assert_eq!(run(&files, "main"), "2");
}

#[test]
fn imports_are_constant() {
    let files = [("main", "import { n } from 'lib'; try { n = 1; } catch (e) { log.push(e.constructor.name); }"), ("lib", "export let n = 0;")];
    assert_eq!(run(&files, "main"), "TypeError");
}

#[test]
fn cycle_and_hoisted_functions() {
    let files = [
        ("a", "import { b } from 'b'; export function a() { return 'a'; } log.push('a', b());"),
        ("b", "import { a } from 'a'; export function b() { return 'b' + a(); } log.push('b', a());"),
    ];
    assert_eq!(run(&files, "a"), "b a a ba");
}

#[test]
fn tdz_in_cycle() {
    let files = [
        ("a", "import { x } from 'b'; export let y = 1;"),
        ("b", "import { y } from 'a'; export let x = 1; try { y; } catch (e) { log.push(e.constructor.name); }"),
    ];
    assert_eq!(run(&files, "a"), "ReferenceError");
}

#[test]
fn reexports_and_namespace() {
    let files = [
        ("main", "import * as ns from 'mid'; import { c as cc } from 'mid'; log.push(Object.keys(ns).join(','), ns.a, ns.c, cc, ns.inner.a, String(ns[Symbol.toStringTag]), String(Object.getPrototypeOf(ns)));"),
        ("mid", "export * from 'x'; export { a as c } from 'x'; export * as inner from 'x'; export const b = 2;"),
        ("x", "export const a = 1; export default 9;"),
    ];
    assert_eq!(run(&files, "main"), "a,b,c,inner 1 1 1 1 Module null");
}

#[test]
fn namespace_is_frozen_view() {
    let files = [
        ("main", "import * as ns from 'x'; 'use strict'; log.push(Reflect.set(ns, 'a', 2), Reflect.deleteProperty(ns, 'a'), Reflect.defineProperty(ns, 'a', { value: 1 }), Reflect.defineProperty(ns, 'a', { value: 3 }), Object.isExtensible(ns), JSON.stringify(Object.getOwnPropertyDescriptor(ns, 'a')), 'a' in ns, 'z' in ns); try { ns.a = 5; } catch (e) { log.push(e.constructor.name); }"),
        ("x", "export let a = 1;"),
    ];
    assert_eq!(run(&files, "main"), "false false true false false {\"value\":1,\"writable\":true,\"enumerable\":true,\"configurable\":false} true false TypeError");
}

#[test]
fn default_names() {
    let files = [
        ("main", "import f from 'f'; import C from 'c'; import e from 'e'; log.push(f.name, C.name, e.name);"),
        ("f", "export default function () {}"),
        ("c", "export default class {}"),
        ("e", "export default () => {};"),
    ];
    assert_eq!(run(&files, "main"), "default default default");
}

#[test]
fn module_semantics() {
    let files = [("main", "log.push(typeof this, (function () { return typeof this; })()); var v = 1; log.push(typeof globalThis.v);")];
    assert_eq!(run(&files, "main"), "undefined undefined undefined");
}

/// 属性の意味を決めるのは埋め込む側なので、書かれたとおりに渡す
#[test]
fn attributes_reach_host() {
    let mut vm = Vm::new(32 << 20);
    let id = vm.module_compile("import x from 'x' with { type: 'json' }; import 'y';".to_string(), "main").unwrap();
    assert_eq!(vm.module_requests(id), ["x", "y"]);
    assert_eq!(vm.module_request_attributes(id, 0), [("type".to_string(), "json".to_string())]);
    assert!(vm.module_request_attributes(id, 1).is_empty());
}

#[test]
fn errors() {
    let missing = run(&[("main", "import { nope } from 'x';"), ("x", "export const a = 1;")], "main");
    assert!(missing.starts_with("SyntaxError: The requested module 'x' does not provide an export named 'nope'"), "{missing}");
    let ambiguous = run(
        &[("main", "import { a } from 'm';"), ("m", "export * from 'x'; export * from 'y';"), ("x", "export const a = 1;"), ("y", "export const a = 2;")],
        "main",
    );
    assert!(ambiguous.contains("conflicting star exports"), "{ambiguous}");
    let undeclared = run(&[("main", "export { zz };")], "main");
    assert!(undeclared.starts_with("SyntaxError"), "{undeclared}");
    let duplicate = run(&[("main", "export const a = 1; export { a };")], "main");
    assert!(duplicate.starts_with("SyntaxError"), "{duplicate}");
    let thrown = run(&[("main", "import 'x'; log.push('no');"), ("x", "throw new Error('boom');")], "main");
    assert_eq!(thrown, "Error: boom");
}

#[test]
fn import_meta_is_per_module() {
    let files = [("main", "import.meta.url = 'u'; const f = () => import.meta; log.push(f() === import.meta, import.meta.url, String(Object.getPrototypeOf(import.meta)));")];
    assert_eq!(run(&files, "main"), "true u null");
}

#[test]
fn top_level_await() {
    let files = [
        ("main", "import 'a'; import 'b'; log.push('main');"),
        ("a", "log.push('a1'); await null; log.push('a2');"),
        ("b", "log.push('b');"),
    ];
    // a の待ちのあいだ b は先に進む
    assert_eq!(run(&files, "main"), "a1 b a2 main");
    let thrown = run(&[("main", "import 'a'; log.push('no');"), ("a", "await 0; throw new Error('late');")], "main");
    assert_eq!(thrown, "Error: late");
}
