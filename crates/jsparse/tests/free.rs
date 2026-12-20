//! free・uses_this・uses_arguments・has_eval の解析

mod common;

use common::functions;
use jsparse::ast::*;
use jsparse::{Options, parse};

fn sorted(v: &[Name<'_>]) -> Vec<String> {
    let mut v: Vec<String> = v.iter().map(|n| n.to_string()).collect();
    v.sort();
    v
}

fn with<R: Send + 'static>(f: impl FnOnce() -> R + Send + 'static) -> R {
    std::thread::Builder::new().stack_size(64 << 20).spawn(f).unwrap().join().unwrap()
}

/// 関数の free を出現順に返す
fn frees(src: &str, module: bool) -> (Vec<String>, Vec<Vec<String>>) {
    let src = src.to_string();
    with(move || {
        let p = parse(&src, Options { module, lazy: false }).unwrap_or_else(|e| panic!("{}: {} @ {:?}", src, e.message, e.span));
        (sorted(&p.free), functions(&p).iter().map(|f| sorted(&f.free)).collect())
    })
}

fn check(src: &str, program: &[&str], funcs: &[&[&str]]) {
    let (p, f) = frees(src, false);
    assert_eq!(p, program, "program free of {src}");
    let want: Vec<Vec<String>> = funcs.iter().map(|v| v.iter().map(|s| s.to_string()).collect()).collect();
    assert_eq!(f, want, "functions free of {src}");
}

#[test]
fn basic_free() {
    check("function f(a){ return a + b; }", &["b"], &[&["b"]]);
    check("function f(){ var x; function g(){ return x + y; } }", &["y"], &[&["y"], &["x", "y"]]);
    check("function f(){ { let x; x; } x; }", &["x"], &[&["x"]]);
    check("function f(){ try {} catch (e) { e; } e; }", &["e"], &[&["e"]]);
    check("var f = function g(){ g; h; }", &["h"], &[&["h"]]);
    check("class A { m(){ A; B; } }", &["B"], &[&["A", "B"]]);
    check("var f = (a, b = c) => a + b + d;", &["c", "d"], &[&["c", "d"]]);
    check("var f = x => y => x + y + z;", &["z"], &[&["z"], &["x", "z"]]);
    check("function f(){ x; var x; }", &[], &[&[]]);
    check("function f(){ { function g(){} } g(); }", &[], &[&[], &[]]);
    check("function f(a){ function g(a){ a } }", &[], &[&[], &[]]);
    check("function f(){ a; a; b; a; }", &["a", "b"], &[&["a", "b"]]);
    check("function f({a, b: [c]}, d = e){ a + c + d; }", &["e"], &[&["e"]]);
    check("function f(){ return {a, b}; }", &["a", "b"], &[&["a", "b"]]);
    check("function f(){ l: for(;;) break l; }", &[], &[&[]]);
    check("class A { x = y; static { z; } }", &["y", "z"], &[&["y"], &["z"]]);
    check("class A { [k]() {} }", &["k"], &[&[]]);
    check("f((a) => a + b);", &["b", "f"], &[&["b"]]);
    check("for (let i = 0; i < 1; i++) { fns.push(() => i); }", &["fns"], &[&["i"]]);
    check("function f(a, b = a){}", &[], &[&[]]);
    check("class A extends B {}", &["B"], &[]);
    check("var o = { m() { return q; }, get g() { return r; }, set s(v) { w = v; } };", &["q", "r", "w"], &[&["q"], &["r"], &["w"]]);
    check("function f(){ typeof u; }", &["u"], &[&["u"]]);
    check("async x => x + y; async (a, b) => a + c; async function f(){ await d; }", &["c", "d", "y"], &[&["y"], &["c"], &["d"]]);
    check("function* g(){ yield x; }", &["x"], &[&["x"]]);
    check("var a = 1; function f(){ return a; }", &[], &[&["a"]]);
    check("let a; { const b = () => a + b; }", &[], &[&["a", "b"]]);
    check("function f(){ var f2 = function(){ return f2 + f; } }", &[], &[&["f"], &["f", "f2"]]);
    check("(function(){ a; })();", &["a"], &[&["a"]]);
    check("function f(){ new.target; super_; }", &["super_"], &[&["super_"]]);
    check("function f(){ g(); function g(){ h(); } }", &["h"], &[&["h"], &["h"]]);
    check("x = { a: function(){ return a; } }", &["a", "x"], &[&["a"]]);
    check("function f(a){ var a; return a; }", &[], &[&[]]);
    check("function f(){ let a; function g(){ a; } }", &[], &[&[], &["a"]]);
    check("switch (x) { case 1: let a; a; }", &["x"], &[]);
    check("function f(){ switch (1) { case 1: let a; default: a; } return a; }", &["a"], &[&["a"]]);
}

#[test]
fn param_scope() {
    // 仮引数の式からは、本体の var や let に隠されない外側の変数が見える
    check(r"var g = function f(a = f, b = x, c = \u0078, d = y) { let x; return y; };", &["x", "y"], &[&["x", "y"]]);
    check("var g = (a = x, b = y, c = x) => { var x; return y; };", &["x", "y"], &[&["x", "y"]]);
    check("function f(a = b) { var b; }", &["b"], &[&["b"]]);
    check("function f(a, c = a) { var a; }", &[], &[&[]]);
    check("var g = (a = b) => { let b; };", &["b"], &[&["b"]]);
    check("function f({a} = {}, b = a) { return a + b; }", &[], &[&[]]);
    check("function f(a = () => b) { var b; }", &["b"], &[&["b"], &["b"]]);
    check("function f(a) { var b; return a + b; }", &[], &[&[]]);
}

#[test]
fn class_scopes() {
    check("var C = class D { m(){ return D; } };", &[], &[&["D"]]);
    check("class A { static x = A; }", &[], &[&["A"]]);
    check("class A { static { A; } }", &[], &[&["A"]]);
    check("function f(){ class A {} return A; }", &[], &[&[]]);
    check("class A { #p = 1; m(){ return this.#p; } }", &[], &[&[], &[]]);
}

#[test]
fn modules() {
    let (p, f) = frees("import {a} from 'x'; import b from 'y'; import * as c from 'z'; function f(){ a; b; c; d; } export {f};", true);
    assert_eq!(p, ["d"]);
    assert_eq!(f, vec![vec!["a", "b", "c", "d"]]);
    let (p, _) = frees("export const x = 1; export default function(){}; export { y as z };".replace("export { y as z };", "var y; export { y as z };").as_str(), true);
    assert!(p.is_empty());
}

fn flags(src: &str) -> Vec<(bool, bool, bool)> {
    let src = src.to_string();
    with(move || {
        let p = parse(&src, Options::default()).unwrap();
        functions(&p).iter().map(|f| (f.uses_this, f.uses_arguments, f.has_eval)).collect()
    })
}

#[test]
fn flags_this_arguments_eval() {
    assert_eq!(flags("function f(){ return arguments; }"), [(false, true, false)]);
    assert_eq!(flags("function f(){ return () => arguments; }"), [(false, true, false), (false, true, false)]);
    assert_eq!(flags("function f(){ return () => this; }"), [(true, false, false), (true, false, false)]);
    assert_eq!(flags("function f(){ return function(){ this; }; }"), [(false, false, false), (true, false, false)]);
    assert_eq!(flags("function f(){ return function(){ arguments; }; }"), [(false, false, false), (false, true, false)]);
    assert_eq!(flags("(a = this) => a"), [(true, false, false)]);
    assert_eq!(flags("function f(){ return (a = arguments) => a; }"), [(false, true, false), (false, true, false)]);
    assert_eq!(flags("function f(){ eval('x'); }")[0].2, true);
    assert_eq!(flags("function f(){ function g(){ eval('1') } }"), [(false, false, true), (true, true, true)]);
    assert_eq!(flags("function f(){ g(eval); }")[0].2, false);
    assert_eq!(flags("function f(){ new.target }")[0].0, true);
    assert_eq!(flags("class A extends B { constructor(){ super(); } }")[0].0, true);
    assert_eq!(flags("class A { m(){ return super.x; } }")[0].0, true);
    assert_eq!(flags("class A { x = this.y; }")[0].0, true);
    assert_eq!(flags("function f(){ with (o) { x; } }")[0].2, true);
    assert_eq!(flags("function f(){ return async () => { await this; }; }")[0].0, true);
}

#[test]
fn context_and_strict() {
    let p = parse("function f(){ 'use strict'; function g(){} } function h(){}", Options::default()).unwrap();
    let fs = functions(&p);
    assert!(fs[0].strict && fs[1].strict && !fs[2].strict);
    assert!(!fs[0].context.strict && fs[1].context.strict);
    let p = parse("class A extends B { constructor(a, ...b){} m(a = 1){} static async *x(){} get y(){return 1} }", Options::default()).unwrap();
    let fs = functions(&p);
    assert_eq!(fs[0].kind, FunctionKind::DerivedConstructor);
    assert!(fs[0].context.super_call && fs[0].context.super_property && fs[0].context.in_class && fs[0].strict);
    assert!(fs[0].simple_params == false && fs[1].simple_params == false);
    assert_eq!(fs[2].kind, FunctionKind::Method);
    assert!(fs[2].is_async && fs[2].is_generator && fs[2].context.await_op && fs[2].context.yield_op);
    assert_eq!(fs[3].kind, FunctionKind::Getter);
    let p = parse("x = async () => 1; function* g(){} function h(a, b){}", Options::default()).unwrap();
    let fs = functions(&p);
    assert!(fs[0].context.await_op && fs[1].context.yield_op && fs[2].simple_params);
    let p = parse("export default 1", Options { module: true, lazy: false }).unwrap();
    assert!(p.strict && p.module);
}
