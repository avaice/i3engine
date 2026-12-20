//! 構文木の形と値（字句解析の結果を含む）

use jsparse::ast::*;
use jsparse::{Options, parse};

fn prog(src: &str) -> Program<'_> {
    parse(src, Options::default()).unwrap_or_else(|e| panic!("{src:?}: {} @ {:?}", e.message, e.span))
}

fn module(src: &str) -> Program<'_> {
    parse(src, Options { module: true, lazy: false }).unwrap_or_else(|e| panic!("{src:?}: {} @ {:?}", e.message, e.span))
}

/// 最初の式文の式
fn expr(src: &str) -> ExprKind<'_> {
    let mut p = prog(src);
    match p.body.remove(0).kind {
        StmtKind::Expr(e) => e.kind,
        k => panic!("not an expression statement: {k:?}"),
    }
}

fn num(src: &str) -> f64 {
    match expr(src) {
        ExprKind::Num(n) => n,
        k => panic!("{src}: {k:?}"),
    }
}

fn string(src: &str) -> Str<'static> {
    // 単独の文字列は指令になるので、括弧で包む
    let src: &'static str = Box::leak(format!("({src})").into_boxed_str());
    match expr(src) {
        ExprKind::Str(s) => s,
        k => panic!("{src}: {k:?}"),
    }
}

fn utf8(s: &Str<'_>) -> String {
    match s {
        Str::Utf8(c) => c.to_string(),
        Str::Utf16(v) => panic!("utf16: {v:?}"),
    }
}

#[test]
fn numbers() {
    assert_eq!(num("0x10"), 16.0);
    assert_eq!(num("0XfF"), 255.0);
    assert_eq!(num("1_000"), 1000.0);
    assert_eq!(num("1_0.5_5"), 10.55);
    assert_eq!(num(".5"), 0.5);
    assert_eq!(num("5."), 5.0);
    assert_eq!(num("1e3"), 1000.0);
    assert_eq!(num("1E-3"), 0.001);
    assert_eq!(num("0b101"), 5.0);
    assert_eq!(num("0o17"), 15.0);
    assert_eq!(num("017"), 15.0);
    assert_eq!(num("08"), 8.0);
    assert_eq!(num("09.5"), 9.5);
    assert_eq!(num("0"), 0.0);
    assert_eq!(num("0.1"), 0.1);
    assert_eq!(num("0xFFFFFFFFFFFFFFFF"), 18446744073709551615.0);
    assert_eq!(num("9007199254740993"), 9007199254740992.0);
    assert_eq!(num("123456789012345678901234567890"), 1.2345678901234568e29);
    assert_eq!(num("1e400"), f64::INFINITY);
    assert_eq!(num("0.000001"), 1e-6);
    assert_eq!(num("1.5e+2"), 150.0);
    match expr("1..toString()") {
        ExprKind::Call { callee, .. } => assert!(matches!(callee.kind, ExprKind::Member { .. })),
        k => panic!("{k:?}"),
    }
}

#[test]
fn bigints() {
    for (src, want) in [("10n", "10"), ("0x10n", "16"), ("1_000n", "1000"), ("0b11n", "3"), ("0o17n", "15"), ("0n", "0"),
        ("0xFFFFFFFFFFFFFFFFFFFFn", "1208925819614629174706175"), ("123456789012345678901234567890n", "123456789012345678901234567890")] {
        match expr(src) {
            ExprKind::BigInt(s) => assert_eq!(s, want, "{src}"),
            k => panic!("{src}: {k:?}"),
        }
    }
}

#[test]
fn strings() {
    assert_eq!(utf8(&string("'abc'")), "abc");
    assert_eq!(utf8(&string(r#""a\nb\t\\\"""#)), "a\nb\t\\\"");
    assert_eq!(utf8(&string(r"'\x41B\u{43}\u{1F600}'")), "ABC😀");
    assert_eq!(utf8(&string(r"'😀'")), "😀");
    assert_eq!(utf8(&string(r"'\101\0\7'")), "A\0\u{7}");
    assert_eq!(utf8(&string("'a\\\nb'")), "ab");
    assert_eq!(utf8(&string("'a\u{2028}b'")), "a\u{2028}b");
    assert_eq!(utf8(&string(r"'\8\9\q'")), "89q");
    assert_eq!(string(r"'\uD800'"), Str::Utf16(vec![0xD800]));
    assert_eq!(string(r"'a\uDC00\uD800'"), Str::Utf16(vec![0x61, 0xDC00, 0xD800]));
    assert!(matches!(string("'plain'"), Str::Utf8(std::borrow::Cow::Borrowed("plain"))));
}

#[test]
fn templates() {
    match expr("`a${b}c${d}e`") {
        ExprKind::Template(t) => {
            assert_eq!(t.quasis.len(), 3);
            assert_eq!(t.exprs.len(), 2);
            assert_eq!(utf8(t.quasis[1].cooked.as_ref().unwrap()), "c");
            assert_eq!(t.quasis[2].raw, "e");
        }
        k => panic!("{k:?}"),
    }
    match expr("tag`\\unicode and \\u{55} \\xz`") {
        ExprKind::TaggedTemplate { quasi, .. } => {
            assert!(quasi.quasis[0].cooked.is_none());
            assert_eq!(quasi.quasis[0].raw, "\\unicode and \\u{55} \\xz");
        }
        k => panic!("{k:?}"),
    }
    match expr("`a\r\nb\rc`") {
        ExprKind::Template(t) => {
            assert_eq!(t.quasis[0].raw, "a\nb\nc");
            assert_eq!(utf8(t.quasis[0].cooked.as_ref().unwrap()), "a\nb\nc");
        }
        k => panic!("{k:?}"),
    }
    match expr("`${`${1}`}`") {
        ExprKind::Template(t) => assert!(matches!(t.exprs[0].kind, ExprKind::Template(_))),
        k => panic!("{k:?}"),
    }
    match expr("`a${ {b: 1}.b }c`") {
        ExprKind::Template(t) => assert_eq!(t.quasis[1].raw, "c"),
        k => panic!("{k:?}"),
    }
    assert!(parse("`\\u`", Options::default()).is_err());
    assert!(parse("`\\01`", Options::default()).is_err());
    assert!(parse("tag`\\01`", Options::default()).is_ok());
}

#[test]
fn regex_and_division() {
    match expr("/ab+c/gi") {
        ExprKind::Regex { pattern, flags } => assert_eq!((pattern.as_ref(), flags.as_ref()), ("ab+c", "gi")),
        k => panic!("{k:?}"),
    }
    match expr("/[/]\\//") {
        ExprKind::Regex { pattern, flags } => assert_eq!((pattern.as_ref(), flags.as_ref()), ("[/]\\/", "")),
        k => panic!("{k:?}"),
    }
    match expr("/=/") {
        ExprKind::Regex { pattern, .. } => assert_eq!(pattern, "="),
        k => panic!("{k:?}"),
    }
    assert!(matches!(expr("a / b / c"), ExprKind::Binary { op: BinaryOp::Div, .. }));
    assert!(matches!(expr("a /= 2"), ExprKind::Assign { .. }));
    assert!(matches!(expr("(a) / 2 / 3"), ExprKind::Binary { op: BinaryOp::Div, .. }));
    assert!(matches!(expr("a++ / 2"), ExprKind::Binary { op: BinaryOp::Div, .. }));
    assert!(matches!(expr("x = {} / 2"), ExprKind::Assign { .. }));
    // 文の先頭の / は正規表現
    let p = prog("{}\n/re/.test(x)");
    assert_eq!(p.body.len(), 2);
    let p = prog("if (a) /re/.test(b)");
    assert_eq!(p.body.len(), 1);
}

#[test]
fn identifiers() {
    match expr("\\u0061bc") {
        ExprKind::Ident(n) => assert_eq!(n, "abc"),
        k => panic!("{k:?}"),
    }
    match expr("ñandú + 𠮷") {
        ExprKind::Binary { left, right, .. } => {
            assert!(matches!(left.kind, ExprKind::Ident(ref n) if n == "ñandú"));
            assert!(matches!(right.kind, ExprKind::Ident(ref n) if n == "𠮷"));
        }
        k => panic!("{k:?}"),
    }
    match expr("a\\u{62}c") {
        ExprKind::Ident(n) => assert_eq!(n, "abc"),
        k => panic!("{k:?}"),
    }
    assert!(matches!(expr("日本語"), ExprKind::Ident(_)));
    assert!(matches!(expr("ᚠ_ᚡ$"), ExprKind::Ident(_)));
    assert!(parse("var a\u{200C}b = 1; var c\u{200D} = 2;", Options::default()).is_ok());
    assert!(parse("var \u{2603};", Options::default()).is_err());
    assert!(parse("var 1a;", Options::default()).is_err());
    assert!(parse("var a\\u0020b;", Options::default()).is_err());
    assert!(parse("var \\u0031;", Options::default()).is_err());
    // エスケープされたプロパティ名は予約語でもよい
    assert!(parse("a.\\u0069f; ({ \\u0069f: 1 })", Options::default()).is_ok());
    // 借用: エスケープがなければソースを指す
    match expr("abc") {
        ExprKind::Ident(std::borrow::Cow::Borrowed(_)) => {}
        k => panic!("{k:?}"),
    }
}

#[test]
fn comments_and_whitespace() {
    assert_eq!(prog("a /* x */ ; // y\n b <!-- z\n c\n--> d\n e").body.len(), 4);
    assert_eq!(prog("a\u{00A0}+\u{FEFF}b\u{2003}\u{3000};").body.len(), 1);
    assert_eq!(prog("a\u{2028}b\u{2029}c").body.len(), 3);
    assert_eq!(prog("a /*\n*/ b").body.len(), 2);
    assert_eq!(prog("a /* no newline */ ; b").body.len(), 2);
    assert!(parse("a /* no newline */ b", Options::default()).is_err());
    assert!(parse("<!-- x", Options { module: true, lazy: false }).is_err());
    assert_eq!(prog("#!/bin/sh\nx").body.len(), 1);
    assert!(parse(" #!/bin/sh\nx", Options::default()).is_err());
}

#[test]
fn asi() {
    assert_eq!(prog("a = 1\nb = 2").body.len(), 2);
    assert_eq!(prog("a\n++b").body.len(), 2);
    assert_eq!(prog("a++\nb").body.len(), 2);
    assert_eq!(prog("return_\n(1)").body.len(), 1);
    assert_eq!(prog("function f(){ return\n1 }").body.len(), 1);
    assert_eq!(prog("var a = 1\nvar b").body.len(), 2);
    assert_eq!(prog("do ; while (0) x").body.len(), 2);
    assert_eq!(prog("if (a) b\nelse c").body.len(), 1);
    assert_eq!(prog("{ a }").body.len(), 1);
    assert_eq!(prog("a\n/b/g").body.len(), 1); // 割り算
    assert_eq!(prog("let a\nlet b").body.len(), 2);
    assert_eq!(prog("a = () => {}\n(b)").body.len(), 2);
    assert_eq!(prog("a\n`x`").body.len(), 1); // タグ付きテンプレート
    assert_eq!(prog("x\n;[1].map(f)").body.len(), 2);
    assert!(parse("a b", Options::default()).is_err());
    assert!(parse("for (;\n)\n;", Options::default()).is_err());
    assert!(parse("throw\nx", Options::default()).is_err());
    assert_eq!(prog("a: while(1) { break\na }").body.len(), 1);
    assert_eq!(prog("while (1) { continue\n}").body.len(), 1);
    assert_eq!(prog("class A { a\nb\n*c(){} }").body.len(), 1);
    assert_eq!(prog("async\nfunction f(){}").body.len(), 2);
    assert_eq!(prog("x = async\n(y)").body.len(), 1);
    assert_eq!(prog("yield\n1").body.len(), 2);
}

#[test]
fn optional_chaining() {
    match expr("a?.b.c") {
        ExprKind::OptionalChain(e) => match e.kind {
            ExprKind::Member { object, optional: false, .. } => assert!(matches!(object.kind, ExprKind::Member { optional: true, .. })),
            k => panic!("{k:?}"),
        },
        k => panic!("{k:?}"),
    }
    assert!(matches!(expr("a?.[0]"), ExprKind::OptionalChain(_)));
    match expr("a?.()") {
        ExprKind::OptionalChain(e) => assert!(matches!(e.kind, ExprKind::Call { optional: true, .. })),
        k => panic!("{k:?}"),
    }
    // 括弧で連鎖を区切る
    match expr("(a?.b).c") {
        ExprKind::Member { object, .. } => assert!(matches!(object.kind, ExprKind::OptionalChain(_))),
        k => panic!("{k:?}"),
    }
    assert!(matches!(expr("a ? .5 : 1"), ExprKind::Cond { .. }));
    assert!(matches!(expr("a?.b?.c"), ExprKind::OptionalChain(_)));
    assert!(parse("a?.b`c`", Options::default()).is_err());
    assert!(parse("a?.b = 1", Options::default()).is_err());
}

#[test]
fn operators() {
    assert!(matches!(expr("a ** b ** c"), ExprKind::Binary { op: BinaryOp::Exp, right, .. } if matches!(right.kind, ExprKind::Binary { op: BinaryOp::Exp, .. })));
    assert!(matches!(expr("a + b * c"), ExprKind::Binary { op: BinaryOp::Add, right, .. } if matches!(right.kind, ExprKind::Binary { op: BinaryOp::Mul, .. })));
    assert!(matches!(expr("a ?? b"), ExprKind::Logical { op: LogicalOp::Nullish, .. }));
    assert!(matches!(expr("a ||= b"), ExprKind::Assign { op: AssignOp::Logical(LogicalOp::Or), .. }));
    assert!(matches!(expr("a >>>= 1"), ExprKind::Assign { op: AssignOp::Binary(BinaryOp::UShr), .. }));
    assert!(matches!(expr("a in b"), ExprKind::Binary { op: BinaryOp::In, .. }));
    assert!(matches!(expr("a, b, c"), ExprKind::Seq(v) if v.len() == 3));
    assert!(matches!(expr("-a ** 2".replace("-a", "(-a)").as_str()), ExprKind::Binary { op: BinaryOp::Exp, .. }));
    assert!(matches!(expr("typeof void delete a.b"), ExprKind::Unary { op: UnaryOp::Typeof, .. }));
    assert!(matches!(expr("a ? b : c ? d : e"), ExprKind::Cond { otherwise, .. } if matches!(otherwise.kind, ExprKind::Cond { .. })));
    assert!(matches!(expr("new a.b(c)"), ExprKind::New { args, .. } if args.len() == 1));
    assert!(matches!(expr("new a().b"), ExprKind::Member { object, .. } if matches!(object.kind, ExprKind::New { .. })));
    assert!(matches!(expr("new new a()()"), ExprKind::New { .. }));
    assert!(matches!(expr("a\n++\nb"), ExprKind::Ident(_)));
    assert!(matches!(expr("a = b = c"), ExprKind::Assign { value, .. } if matches!(value.kind, ExprKind::Assign { .. })));
    assert!(matches!(expr("f(...a, b)"), ExprKind::Call { args, .. } if matches!(args[0], Element::Spread(_))));
    assert!(matches!(expr("[, a, , ...b]"), ExprKind::Array(v) if v.len() == 4 && v[0].is_none() && v[2].is_none()));
}

#[test]
fn patterns() {
    match expr("[a, [b], {c}, ...d] = e") {
        ExprKind::Assign { target, .. } => match target.kind {
            PatternKind::Array { elems, rest } => {
                assert_eq!(elems.len(), 3);
                assert!(matches!(elems[0].as_ref().unwrap().kind, PatternKind::Ident(_)));
                assert!(matches!(elems[1].as_ref().unwrap().kind, PatternKind::Array { .. }));
                assert!(matches!(elems[2].as_ref().unwrap().kind, PatternKind::Object { .. }));
                assert!(rest.is_some());
            }
            k => panic!("{k:?}"),
        },
        k => panic!("{k:?}"),
    }
    match expr("({a = 1, b: c.d = 2, ...e} = f)") {
        ExprKind::Assign { target, .. } => match target.kind {
            PatternKind::Object { props, rest } => {
                assert!(props[0].shorthand && matches!(props[0].value.kind, PatternKind::Default { .. }));
                assert!(matches!(&props[1].value.kind, PatternKind::Default { target, .. } if matches!(target.kind, PatternKind::Expr(_))));
                assert!(rest.is_some());
            }
            k => panic!("{k:?}"),
        },
        k => panic!("{k:?}"),
    }
    let p = prog("var {a, b: [c = 1]} = d; for (const [e, f] of g);");
    assert_eq!(p.body.len(), 2);
}

#[test]
fn directives() {
    let p = prog("'use strict'; 'other'; x; 'not a directive'");
    assert!(p.strict);
    assert!(matches!(p.body[0].kind, StmtKind::Directive(_)));
    assert!(matches!(p.body[1].kind, StmtKind::Directive(_)));
    assert!(matches!(p.body[2].kind, StmtKind::Expr(_)));
    assert!(matches!(p.body[3].kind, StmtKind::Expr(_)));
    let p = prog("('use strict'); x");
    assert!(!p.strict);
    assert!(matches!(p.body[0].kind, StmtKind::Expr(_)));
    let p = prog("'use\\x20strict'; 010");
    assert!(!p.strict);
    let p = prog("function f() { 'use strict'; }");
    assert!(!p.strict);
}

#[test]
fn classes_and_functions() {
    let p = prog("class A extends B { static x = 1; y; #z = 2; static { } constructor() { super(); } get g() { return 1; } static async *[k]() {} }");
    let StmtKind::Class(c) = &p.body[0].kind else { panic!() };
    assert!(c.super_class.is_some());
    assert_eq!(c.members.len(), 7);
    assert!(matches!(&c.members[0], ClassMember::Field { is_static: true, value: Some(_), .. }));
    assert!(matches!(&c.members[1], ClassMember::Field { is_static: false, value: None, .. }));
    assert!(matches!(&c.members[2], ClassMember::Field { key: PropKey::Private(n), .. } if n == "z"));
    assert!(matches!(&c.members[3], ClassMember::StaticBlock(_)));
    assert!(matches!(&c.members[4], ClassMember::Method { func, .. } if func.kind == FunctionKind::DerivedConstructor));
    assert!(matches!(&c.members[5], ClassMember::Method { kind: MethodKind::Get, func, .. } if func.kind == FunctionKind::Getter));
    assert!(matches!(&c.members[6], ClassMember::Method { is_static: true, func, key: PropKey::Computed(_), .. } if func.is_async && func.is_generator));
    let src = "x = { m() {}, get a() { return 1 }, set a(v) {}, async b() {}, *c() {}, async *d() {} }";
    let ExprKind::Assign { value, .. } = expr(src) else { panic!() };
    let ExprKind::Object(props) = value.kind else { panic!() };
    assert_eq!(props.len(), 6);
    // 関数の位置
    let src = "function f(a) { return a; }";
    let p = prog(src);
    let StmtKind::Function(f) = &p.body[0].kind else { panic!() };
    assert_eq!(&src[f.span.start as usize..f.span.end as usize], src);
    assert_eq!(f.id.as_ref().unwrap().name, "f");
    let src = "x = { async *gen(a) { } }";
    let ExprKind::Assign { value, .. } = expr(src) else { panic!() };
    let ExprKind::Object(props) = value.kind else { panic!() };
    let Property::Method { func, .. } = &props[0] else { panic!() };
    assert_eq!(&src[func.span.start as usize..func.span.end as usize], "async *gen(a) { }");
    let src = "x = (a, b) => a + b";
    let ExprKind::Assign { value, .. } = expr(src) else { panic!() };
    let ExprKind::Function(f) = value.kind else { panic!() };
    assert_eq!(f.kind, FunctionKind::Arrow);
    assert_eq!(&src[f.span.start as usize..f.span.end as usize], "(a, b) => a + b");
    assert!(matches!(f.body, Body::Expr(_)));
}

#[test]
fn lazy_bodies() {
    let src = "function f() { return 1; } var g = function() { return 2; }; (function() { return 3; })(); var h = () => { return 4; }; class C { m() { return 5; } }";
    let p = parse(src, Options { module: false, lazy: true }).unwrap();
    let StmtKind::Function(f) = &p.body[0].kind else { panic!() };
    assert!(matches!(f.body, Body::Lazy));
    let StmtKind::Var(d) = &p.body[1].kind else { panic!() };
    let ExprKind::Function(g) = &d.decls[0].init.as_ref().unwrap().kind else { panic!() };
    assert!(matches!(g.body, Body::Lazy));
    // ( の直後の関数式は捨てない
    let StmtKind::Expr(e) = &p.body[2].kind else { panic!() };
    let ExprKind::Call { callee, .. } = &e.kind else { panic!() };
    let ExprKind::Function(iife) = &callee.kind else { panic!() };
    assert!(matches!(iife.body, Body::Block(_)));
    let StmtKind::Var(d) = &p.body[3].kind else { panic!() };
    let ExprKind::Function(h) = &d.decls[0].init.as_ref().unwrap().kind else { panic!() };
    assert!(matches!(h.body, Body::Lazy));
    let StmtKind::Class(c) = &p.body[4].kind else { panic!() };
    let ClassMember::Method { func, .. } = &c.members[0] else { panic!() };
    assert!(matches!(func.body, Body::Lazy));
    // 遅延でも構文エラーは見つける
    assert!(parse("function f() { return +; }", Options { module: false, lazy: true }).is_err());
    assert!(parse("function f() { let a; let a; }", Options { module: false, lazy: true }).is_err());
    assert!(parse("function f() { 'use strict'; with (a) {} }", Options { module: false, lazy: true }).is_err());
}

#[test]
fn modules() {
    let p = module(
        "import d, * as ns from 'a'; import {x, y as z, 'w' as v} from 'b' with {type: 'json'}; import 'c';
         export const e = 1; export default class {} export {x as xx, z}; export * from 'd'; export * as q from 'e'; export {r as dflt} from 'f';",
    );
    assert!(p.strict && p.module);
    let StmtKind::Import(i) = &p.body[0].kind else { panic!() };
    assert_eq!(i.specifiers.len(), 2);
    assert!(matches!(i.specifiers[0], ImportSpecifier::Default(_)));
    assert!(matches!(i.specifiers[1], ImportSpecifier::Namespace(_)));
    let StmtKind::Import(i) = &p.body[1].kind else { panic!() };
    assert_eq!(i.specifiers.len(), 3);
    assert_eq!(i.attributes.len(), 1);
    assert!(matches!(&i.specifiers[2], ImportSpecifier::Named { imported: Str::Utf8(a), local } if a == "w" && local.name == "v"));
    assert!(matches!(&p.body[3].kind, StmtKind::Export(e) if matches!(**e, ExportDecl::Decl(_))));
    assert!(matches!(&p.body[4].kind, StmtKind::Export(e) if matches!(**e, ExportDecl::DefaultDecl(_))));
    assert!(matches!(&p.body[5].kind, StmtKind::Export(e) if matches!(**e, ExportDecl::Named { source: None, .. })));
    assert!(matches!(&p.body[6].kind, StmtKind::Export(e) if matches!(**e, ExportDecl::All { exported: None, .. })));
    assert!(matches!(&p.body[7].kind, StmtKind::Export(e) if matches!(**e, ExportDecl::All { exported: Some(_), .. })));
    let p = module("await foo(); for await (const x of y) {} x = import.meta.url; import('m', { with: { type: 'json' } });");
    assert_eq!(p.body.len(), 4);
    assert!(parse("import.meta", Options::default()).is_err());
    assert!(matches!(expr("import('x')"), ExprKind::Import { options: None, .. }));
}

#[test]
fn annex_b() {
    let p = prog("if (a) function f() {} else function g() {}");
    assert_eq!(p.body.len(), 1);
    assert_eq!(num("010"), 8.0);
    assert!(parse("for (var x = 1 in o);", Options::default()).is_ok());
    assert!(parse("'use strict'; for (var x = 1 in o);", Options::default()).is_err());
    assert!(parse("for (let x = 1 in o);", Options::default()).is_err());
    assert!(parse("for (var [x] = 1 in o);", Options::default()).is_err());
    assert!(parse("<!-- hi\n x --> y\n--> z", Options::default()).is_ok());
    assert!(parse("{ function f() {} function f() {} }", Options::default()).is_ok());
    assert!(parse("'use strict'; { function f() {} function f() {} }", Options::default()).is_err());
    assert!(parse("label: function f() {}", Options::default()).is_ok());
    assert!(parse("'use strict'; label: function f() {}", Options::default()).is_err());
    assert!(parse("var \\u{61}wait; var yield; var let; var static; var implements;", Options::default()).is_ok());
    assert!(parse("'\\07'; '\\8'", Options::default()).is_ok());
}

#[test]
fn error_positions() {
    let e = parse("var a = ;", Options::default()).unwrap_err();
    assert_eq!(e.span.start, 8);
    let e = parse("let a; let a;", Options::default()).unwrap_err();
    assert_eq!(e.span.start, 11);
    assert!(e.message.contains("'a'"));
    let e = parse("x = 'abc", Options::default()).unwrap_err();
    assert!(e.message.contains("Unterminated"));
    let e = parse("a +", Options::default()).unwrap_err();
    assert!(e.message.contains("end of input"));
}
