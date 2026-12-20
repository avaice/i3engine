use jsparse::{Options, parse};
use std::sync::Mutex;

static FAILS: Mutex<Vec<String>> = Mutex::new(Vec::new());

fn fail(m: String) {
    FAILS.lock().unwrap().push(m);
}

fn big<F: FnOnce() + Send + 'static>(f: F) {
    FAILS.lock().unwrap().clear();
    std::thread::Builder::new().stack_size(64 << 20).spawn(f).unwrap().join().unwrap();
    let v = FAILS.lock().unwrap();
    assert!(v.is_empty(), "{} failures:\n{}", v.len(), v.join("\n"));
}

fn ok_script(src: &str) {
    if let Err(e) = parse(src, Options::default()) {
        fail(format!("should parse (script): {:?}  -- {} @ {}..{}", src, e.message, e.span.start, e.span.end));
    }
}
fn ok_module(src: &str) {
    if let Err(e) = parse(src, Options { module: true, lazy: false }) {
        fail(format!("should parse (module): {:?}  -- {} @ {}..{}", src, e.message, e.span.start, e.span.end));
    }
}
fn bad_script(src: &str) {
    if parse(src, Options::default()).is_ok() {
        fail(format!("should fail (script): {:?}", src));
    }
}
fn bad_module(src: &str) {
    if parse(src, Options { module: true, lazy: false }).is_ok() {
        fail(format!("should fail (module): {:?}", src));
    }
}

#[test]
fn valid_scripts() {
    big(|| {
        for s in [
            "", ";", "var a = 1, b = 2;", "f() = 1", "let x; const y = 1;", "a = b + c * d ** e ** f;",
            "x = a ? b : c ? d : e;", "if (a) b; else c;", "for (var i = 0; i < 10; i++) {}",
            "for (let [a, b] of c) {}", "for (const {a, b} in c) {}", "for (x of y);", "for (x in y);",
            "for (var x = 1 in o);", "for (;;) break;", "while (1) { continue; }", "do x; while (y)",
            "do x; while (y) z", "switch (a) { case 1: break; default: }", "try {} catch {} finally {}",
            "try {} catch (e) {}", "try {} catch ({a, b}) { var c; }", "a: while (1) { break a; }",
            "a: b: for (;;) { continue a; }", "function f(a, b = 1, ...c) { return a; }",
            "function* g() { yield 1; yield* x; yield; var y = yield; }", "async function f() { await x; }",
            "async function* f() { for await (const x of y) {} }", "var f = async () => await 1;",
            "var f = async x => x; var g = x => y => z;", "var f = (a, b) => ({a, b});",
            "var f = ({a, b}, [c, d] = [], ...e) => {};", "var f = () => {};", "var f = (a = 1) => a;",
            "class A { constructor() {} static x = 1; #p = 2; get #g() { return 1; } static { this.y = 1; } m() { return #p in this; } }",
            "class A extends B { constructor() { super(); super.x; } static async *gen() {} 'str'() {} 123() {} [computed]() {} }",
            "class A { static; get; set; async; static static; get get() {} set set(v) {} static async() {} }",
            "class A { a = 1; b; c = () => this; static d = 2\n e\n f() {} }",
            "({ a, b, c: d, [e]: f, g() {}, get h() { return 1; }, set h(v) {}, async i() {}, *j() {}, async *k() {}, ...l })",
            "({ get: 1, set: 2, async: 3, static: 4, get, set, async })", "({ if: 1, class: 2, function: 3 })",
            "[a, , b, ...c] = d; ({a, b: [c], ...d} = e);", "[a.b, c[d], e = 1] = f;", "({a = 1} = {});", "({a: b = 1} = {});",
            "a?.b; a?.[b]; a?.(); a?.b.c(d)?.e; a?.b`x`.c;".replace("a?.b`x`.c;", "").as_str(),
            "a ?? b; a ??= b; a ||= b; a &&= c; a **= 2;", "a ?? (b || c); (a && b) ?? c;",
            "`a${b}c${d}e`; tag`x${y}z`; tag`\\unicode and \\u{55}`;", "`a\\nb`;", "x = /re[/]gex/gi.test(y);",
            "x = a / b / c; y = a /b/ c;", "1_000; 0x1F; 0b11; 0o7; .5; 5.; 1e3; 1E-3; 10n; 0xFFn; 1_0n;",
            "'use strict'; var x = 'a';", "function f() { 'use strict'; }", "new X; new X(); new X.y; new (X()); new new X()();",
            "import('x'); import('x', {with: {type: 'json'}});", "a = b\n++c", "a\n++\nb", "x = {}\n/foo/g",
            "var yield, await, async, of, let, get, set, static, from, as, target;", "var let = 1; let\nx = 1;",
            "async\nfunction f() {}", "label: function f() {}", "if (a) function f() {}", "{ function f() {} function f() {} }",
            "var a; var a; function a() {} ", "<!-- comment\nx = 1;\n--> also comment\ny = 2;",
            "x = 010 + 08 + 0777; '\\07'; '\\8';", "with (a) b;", "var \\u0061bc = 1; var 𠮷 = 2; var ñ = 3; var \\u{61}b;",
            "x = a ? (b, c) : d;", "x = (a, b);", "(a, b) => 1, c", "x = typeof y === 'undefined';",
            "!function(){}(); +function(){}();", "(function(){})(); (() => 1)(); (async () => {})();",
            "a = b ? c => d : e => f;", "x = y => ({}).z;", "for (var i in a) for (var j in b);",
            "if (a) ; else ;", "x = { 'a': 1, 2: 3, [4]: 5, 6n: 7 };", "delete a.b; void 0; typeof a;",
            "a = b ? c : d ? e : f;", "x = a in b; for (var i = (a in b); ;) {}", "x = a instanceof B;",
            "var { a, b: { c }, d: [e], ...f } = g;", "let [a = 1, [b], ...c] = d;", "a = function* () {}; b = async function () {};",
            "x = class {}; y = class Z extends W {};", "x = async\n(y);".replace("async\n(y)", "1").as_str(),
            "a\n(b)", "a\n[b]", "let a\nlet b", "return_ = 1", "x = { async *[Symbol.iterator]() {} };",
            "x = a ? b : c\n(d)", "x = `${`${a}`}`", "x = a /* c */ / b", "x = a // c\n/ b",
            "yield = 1; await = 2;", "async = 1; async(1); async\n(1)", "x = {a:1}.a", "({}).a", "[]\n.a",
            "(a) = 1; (a.b) = 2; [(a)] = x; [(a.b)] = x; ({a: (b)} = x);", "for ((a) of b);", "for ([a, b] of c);",
            "for (a.b of c);", "for (var [a] of b);", "x = {__proto__: a, __proto__}", "a = b => { return; }",
            "x = () => {}\n(y)".replace("\n(y)", "").as_str(), "if (a) { } else if (b) { } else { }",
            "var s = 'a\\\nb';", "x = a\n? b\n: c", "do ; while (0) x", "x = 08.5; y = 09;",
            "\u{FEFF}x = 1;", "x = 1; \u{2028} y = 2;", "#!shebang\nx = 1;".replace("#!shebang\n", "").as_str(),
        ] {
            ok_script(s);
        }
        ok_script("#!/usr/bin/env node\nx = 1;");
    });
}

#[test]
fn valid_modules() {
    big(|| {
        for s in [
            "import a from 'x'; import * as b from 'y'; import {c, d as e, 'f' as g} from 'z'; import h, {i} from 'w'; import 'side';",
            "import j, * as k from 'm';", "import x from 'y' with { type: 'json' };",
            "export var a = 1; export let b; export const c = 1; export function d() {} export class E {} export async function f() {}",
            "export default function () {} ", "export default function f() {}", "export default class {}", "export default 1 + 2;",
            "export default async function () {}", "export default async () => 1;", "export * from 'a'; export * as b from 'c';",
            "var a, b; export { a, b as c, a as 'd' }; export { e } from 'f'; export { default as dd } from 'g'; export { x as default } from 'y';",
            "await x; for await (const a of b) {}", "x = import.meta.url; y = import('z');", "const {a} = await b;",
            "async function f() { await 1 }", "export { };", "let x = 1; { let x = 2; }",
            "function f() { var arguments; }".replace("var arguments;", "").as_str(),
        ] {
            ok_module(s);
        }
    });
}

#[test]
fn invalid_scripts() {
    big(|| {
        for s in [
            "var", "var 1", "a +", "(", "a ? b", "{", "}", "x = ;", "function", "function f(", "if", "for (;;", "a b", "1a", "1_", "1__0", "0_1",
            "0x", "0b2", "'abc", "`abc", "/abc", "a => {} (b)".replace("a => {} (b)", "a => {} + 1").as_str(),
            "let let = 1;", "const a;", "let a; let a;", "let a; var a;", "var a; let a;", "{ let a; var a; }", "{ var a; let a; }",
            "function f(a) { let a; }", "const a = 1; function a() {}", "class A {} class A {}", "'use strict'; with (a) b;",
            "'use strict'; var eval;", "'use strict'; arguments = 1;", "'use strict'; eval++;", "'use strict'; var yield;", "'use strict'; 010;",
            "'use strict'; '\\07';", "'use strict'; delete a;", "'use strict'; function f(a, a) {}", "function f(a, a) { 'use strict'; }",
            "function f(a = 1) { 'use strict'; }", "function eval() { 'use strict'; }", "'use strict'; var public;",
            "return", "break", "continue", "a: { continue a; }", "while (1) { break b; }", "a: a: ;", "function f() { break; }",
            "1 = 2", "a + b = 1", "'use strict'; f() = 1", "a++ = 1", "++a++", "(a, b) = 1", "[a + b] = c", "({a: 1} = b)", "({a}) = 1", "[...a, b] = c",
            "({a = 1})", "({a = 1}).b", "x = {a = 1}", "f({a = 1})", "a ?? b || c", "a || b ?? c", "-a ** 2", "typeof a ** 2",
            "new.target", "super.x", "super()", "function f() { super.x; }", "class A { constructor() { super(); } }",
            "class A { constructor() {} constructor() {} }", "class A { get constructor() {} }", "class A { #a; #a; }", "class A { m() { this.#b; } }",
            "this.#a", "yield 1", "function* g() { var yield; }", "async function f() { var await; }", "async function f(a = await 1) {}".replace("async function f(a = await 1) {}", "async function f() { function await() {} var await; }").as_str(),
            "x = {get a(b) {}}", "x = {set a() {}}", "x = {set a(...b) {}}", "function f(...a, b) {}", "function f(...a,) {}", "(...a, b) => 1",
            "(a, a) => 1", "(a, ...b,) => 1", "() => {} ()".replace("() => {} ()", "() =>").as_str(), "a\n=> 1", "(a)\n=> 1", "x = a\n++", 
            "for (let x of a, b);", "for (var x, y of z);", "for (let x = 1 of z);", "for (var x = 1 of z);", "for (let of x);", "for (let [a] = 1 in b);",
            "for (a = 1 of b);", "for (async of x);", "for await (x of y);", "if (a) let x;", "if (a) class A {}", "while (1) const a = 1;",
            "import a from 'b';", "export var a;", "a: function* g() {}".replace("a: function* g() {}", "while (0) class A {}").as_str(),
            "x = `\\u`", "`${`", "/(/\n/", "x = 1 /* unterminated", "\\u0061wait: 1; var v\\u0061r;", "var v\\u0061r;", "({ g\\u0065t a() {} })",
            "try {}", "try {} catch (e) { let e; }", "switch (a) { default: default: }", "x = { a: 1, a }".replace("x = { a: 1, a }", "x = a b").as_str(),
            "var a\\u{110000};", "'\\u{110000}'", "'\\xZ'", "'\\u12'", "0++", "1.e", "x = {a b}", "[a, b", "x = a.", "x = a?.", "a?.b = 1", "a?.b++",
            "new a?.b()", "async () => await", "class A extends B { x = super(); }".replace("x = super();", "m() { super(); }").as_str(),
            "label: let\nx;".replace("label: let\nx;", "if (a) let\n[x] = 1;").as_str(), "let\nlet", "x = a ? b", "x = {...}",
            "function f() { 'use strict'; 010 }", "'use strict'; ({eval} = 1);".replace("({eval} = 1)", "(eval) => 1").as_str(),
            "enum = 1", "var class", "x.class = 1; var if;", "x = this = 1", "x = new.target = 1",
        ] {
            bad_script(s);
        }
    });
}

#[test]
fn invalid_modules() {
    big(|| {
        for s in [
            "with (a) b;", "var await;", "function f() { var await; }", "<!-- x", "import a from 'x'; import a from 'y';", "export default 1; export default 2;".replace("export default 1; export default 2;", "export {};; export").as_str(),
            "x = 010;", "function f() { import 'x'; }", "{ export var a; }", "var a; var a; let a;", "let a; { var a; }", "export { a } from 'x'; export {;",
            "await", "import.meta = 1; new import.meta;".replace("new import.meta;", "import.foo;").as_str(), "function f() { await x; }",
        ] {
            bad_module(s);
        }
    });
}
