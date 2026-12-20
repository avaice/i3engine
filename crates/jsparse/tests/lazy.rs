//! 遅延パースと読み直し: 遅延で読んで parse_function で読み直した結果が、全部読んだ結果と一致する

mod common;

use common::compare;
use jsparse::{Options, parse};

fn big<F: FnOnce() + Send + 'static>(f: F) {
    std::thread::Builder::new().stack_size(128 << 20).spawn(f).unwrap().join().unwrap();
}

fn run(src: &str, module: bool) {
    let s = src.to_string();
    big(move || {
        if let Err(m) = compare(&s, module) {
            panic!("{s:?}: {m}");
        }
    });
}

#[test]
fn reparse_all_kinds() {
    run(
        "function f(a, b = 1) { return a + b + c; }
         var g = function h() { return h + i; };
         var k = (x, y) => { return x + y + z; };
         var m = async x => { await x; };
         var o = { meth() { return this.p; }, get q() { return r; }, set q(v) { s = v; }, async am() { await t; }, *gm() { yield u; }, async *agm() {}, [key]() { return w; } };
         class C extends D {
           constructor(a) { super(a); this.b = e; }
           static sm() { return f1; }
           get acc() { return g1; }
           set acc(v) { h1 = v; }
           #priv() { return 1; }
           field = () => this.#priv() + i1;
           static sfield = j1 + (() => 2)();
           static { k1(); }
           'str'() {}
           123() {}
           async *[Symbol.iterator]() { yield* l1; }
         }
         function outer() { var inner = function () { return function () { return z1; }; }; return inner; }
         (function () { return iife; })();
         (() => { return iife2; })();
         label: { (function () { return q1; }); }
         async function af() { for await (const x of y) {} }
         function* gf() { const a = yield 1; }
         function strict() { 'use strict'; return () => s1; }
        ",
        false,
    );
}

#[test]
fn reparse_arrow_forms() {
    run("x = a => { return a + b; }; y = async (a, {c, d}, [e], ...f) => { return a + b; }; z = (a = () => { return q; }) => { return a; };", false);
    run("function f() { return (a, b) => { return arguments[0] + this.x + a + b + c; }; }", false);
    run("var f = (a, b) => a + b + c + 'a long expression to make the body not small enough to keep it eagerly ...';", false);
}

#[test]
fn reparse_module() {
    run("import {a} from 'x'; export function f() { return a + b; } export default class { m() { return c; } } export const g = async () => { await import('y'); return import.meta; };", true);
}

#[test]
fn reparse_test262_pass() {
    let base = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("target/testdata/test262-parser-tests/pass");
    if !base.is_dir() {
        eprintln!("skip: run tools/fetch-testdata.sh");
        return;
    }
    let mut files: Vec<_> = std::fs::read_dir(&base).unwrap().map(|e| e.unwrap().path()).collect();
    files.sort();
    let mut srcs = Vec::new();
    for p in files {
        let name = p.file_name().unwrap().to_string_lossy().to_string();
        if let Ok(s) = std::fs::read_to_string(&p) {
            srcs.push((name.clone(), s, name.ends_with(".module.js")));
        }
    }
    big(move || {
        let mut total = 0;
        let mut bad = Vec::new();
        for (name, s, module) in &srcs {
            match compare(s, *module) {
                Ok(n) => total += n,
                Err(m) => bad.push(format!("{name}: {m}")),
            }
        }
        println!("reparsed {} functions from test262 pass/", total);
        assert!(bad.is_empty(), "{} mismatches:\n{}", bad.len(), bad.iter().take(10).cloned().collect::<Vec<_>>().join("\n"));
    });
}
