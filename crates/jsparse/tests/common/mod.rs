//! テスト用: 構文木の中の関数をすべて集める
#![allow(dead_code)]

use jsparse::ast::*;
use jsparse::{Options, parse, parse_function};
use std::collections::HashMap;
use std::sync::atomic::{AtomicUsize, Ordering};

static NODES: AtomicUsize = AtomicUsize::new(0);

/// 文・式・パターンの数（大まか）
pub fn count_nodes(p: &Program<'_>) -> usize {
    NODES.store(0, Ordering::Relaxed);
    let _ = functions(p);
    NODES.load(Ordering::Relaxed)
}

pub fn functions<'p, 'a>(p: &'p Program<'a>) -> Vec<&'p Function<'a>> {
    let mut out = Vec::new();
    for s in &p.body {
        stmt(s, &mut out);
    }
    out
}

pub fn functions_in<'p, 'a>(f: &'p Function<'a>) -> Vec<&'p Function<'a>> {
    let mut out = Vec::new();
    func_children(f, &mut out);
    out
}

fn func_children<'p, 'a>(f: &'p Function<'a>, out: &mut Vec<&'p Function<'a>>) {
    for p in &f.params {
        pat(p, out);
    }
    if let Some(r) = &f.rest {
        pat(r, out);
    }
    match &f.body {
        Body::Block(b) => b.iter().for_each(|s| stmt(s, out)),
        Body::Expr(e) => expr(e, out),
        Body::Lazy => {}
    }
}

fn func<'p, 'a>(f: &'p Function<'a>, out: &mut Vec<&'p Function<'a>>) {
    out.push(f);
    func_children(f, out);
}

fn var<'p, 'a>(d: &'p VarDecl<'a>, out: &mut Vec<&'p Function<'a>>) {
    for dd in &d.decls {
        pat(&dd.target, out);
        if let Some(i) = &dd.init {
            expr(i, out);
        }
    }
}

fn stmt<'p, 'a>(s: &'p Stmt<'a>, out: &mut Vec<&'p Function<'a>>) {
    NODES.fetch_add(1, Ordering::Relaxed);
    match &s.kind {
        StmtKind::Expr(e) | StmtKind::Throw(e) => expr(e, out),
        StmtKind::Return(e) => {
            if let Some(e) = e {
                expr(e, out)
            }
        }
        StmtKind::Directive(_) | StmtKind::Empty | StmtKind::Debugger | StmtKind::Break(_) | StmtKind::Continue(_) => {}
        StmtKind::Block(b) => b.iter().for_each(|s| stmt(s, out)),
        StmtKind::Var(d) => var(d, out),
        StmtKind::Function(f) => func(f, out),
        StmtKind::Class(c) => class(c, out),
        StmtKind::If { test, then, otherwise } => {
            expr(test, out);
            stmt(then, out);
            if let Some(o) = otherwise {
                stmt(o, out);
            }
        }
        StmtKind::For { init, test, update, body } => {
            match init {
                Some(ForInit::Var(d)) => var(d, out),
                Some(ForInit::Expr(e)) => expr(e, out),
                None => {}
            }
            if let Some(t) = test {
                expr(t, out);
            }
            if let Some(u) = update {
                expr(u, out);
            }
            stmt(body, out);
        }
        StmtKind::ForIn { left, right, body } | StmtKind::ForOf { left, right, body, .. } => {
            match left {
                ForHead::Var(d) => var(d, out),
                ForHead::Pattern(p) => pat(p, out),
            }
            expr(right, out);
            stmt(body, out);
        }
        StmtKind::While { test, body } | StmtKind::DoWhile { body, test } => {
            expr(test, out);
            stmt(body, out);
        }
        StmtKind::Try { block, handler, finalizer } => {
            block.iter().for_each(|s| stmt(s, out));
            if let Some(h) = handler {
                if let Some(p) = &h.param {
                    pat(p, out);
                }
                h.body.iter().for_each(|s| stmt(s, out));
            }
            if let Some(f) = finalizer {
                f.iter().for_each(|s| stmt(s, out));
            }
        }
        StmtKind::Switch { discriminant, cases } => {
            expr(discriminant, out);
            for c in cases {
                if let Some(t) = &c.test {
                    expr(t, out);
                }
                c.body.iter().for_each(|s| stmt(s, out));
            }
        }
        StmtKind::Labeled { body, .. } => stmt(body, out),
        StmtKind::With { object, body } => {
            expr(object, out);
            stmt(body, out);
        }
        StmtKind::Import(_) => {}
        StmtKind::Export(e) => match &**e {
            ExportDecl::Decl(s) | ExportDecl::DefaultDecl(s) => stmt(s, out),
            ExportDecl::DefaultExpr(e) => expr(e, out),
            _ => {}
        },
    }
}

fn key<'p, 'a>(k: &'p PropKey<'a>, out: &mut Vec<&'p Function<'a>>) {
    if let PropKey::Computed(e) = k {
        expr(e, out);
    }
}

fn class<'p, 'a>(c: &'p Class<'a>, out: &mut Vec<&'p Function<'a>>) {
    if let Some(s) = &c.super_class {
        expr(s, out);
    }
    for m in &c.members {
        match m {
            ClassMember::Method { key: k, func: f, .. } => {
                key(k, out);
                func(f, out);
            }
            ClassMember::Field { key: k, value, .. } => {
                key(k, out);
                if let Some(v) = value {
                    func(v, out);
                }
            }
            ClassMember::StaticBlock(f) => func(f, out),
        }
    }
}

fn pat<'p, 'a>(p: &'p Pattern<'a>, out: &mut Vec<&'p Function<'a>>) {
    NODES.fetch_add(1, Ordering::Relaxed);
    match &p.kind {
        PatternKind::Ident(_) => {}
        PatternKind::Expr(e) => expr(e, out),
        PatternKind::Array { elems, rest } => {
            elems.iter().flatten().for_each(|e| pat(e, out));
            if let Some(r) = rest {
                pat(r, out);
            }
        }
        PatternKind::Object { props, rest } => {
            for pr in props {
                key(&pr.key, out);
                pat(&pr.value, out);
            }
            if let Some(r) = rest {
                pat(r, out);
            }
        }
        PatternKind::Default { target, value } => {
            pat(target, out);
            expr(value, out);
        }
    }
}

fn elem<'p, 'a>(e: &'p Element<'a>, out: &mut Vec<&'p Function<'a>>) {
    match e {
        Element::Expr(e) | Element::Spread(e) => expr(e, out),
    }
}

fn template<'p, 'a>(t: &'p Template<'a>, out: &mut Vec<&'p Function<'a>>) {
    t.exprs.iter().for_each(|e| expr(e, out));
}

pub fn expr<'p, 'a>(e: &'p Expr<'a>, out: &mut Vec<&'p Function<'a>>) {
    NODES.fetch_add(1, Ordering::Relaxed);
    match &e.kind {
        ExprKind::Ident(_)
        | ExprKind::This
        | ExprKind::Super
        | ExprKind::Null
        | ExprKind::Bool(_)
        | ExprKind::Num(_)
        | ExprKind::BigInt(_)
        | ExprKind::Str(_)
        | ExprKind::Regex { .. }
        | ExprKind::NewTarget
        | ExprKind::ImportMeta => {}
        ExprKind::Template(t) => template(t, out),
        ExprKind::TaggedTemplate { tag, quasi } => {
            expr(tag, out);
            template(quasi, out);
        }
        ExprKind::Array(a) => a.iter().flatten().for_each(|e| elem(e, out)),
        ExprKind::Object(props) => {
            for p in props {
                match p {
                    Property::Init { key: k, value, .. } => {
                        key(k, out);
                        expr(value, out);
                    }
                    Property::Method { key: k, func: f, .. } => {
                        key(k, out);
                        func(f, out);
                    }
                    Property::Spread(e) => expr(e, out),
                }
            }
        }
        ExprKind::Function(f) => func(f, out),
        ExprKind::Class(c) => class(c, out),
        ExprKind::Unary { arg, .. } => expr(arg, out),
        ExprKind::Update { target, .. } => expr(target, out),
        ExprKind::Binary { left, right, .. } | ExprKind::Logical { left, right, .. } => {
            expr(left, out);
            expr(right, out);
        }
        ExprKind::PrivateIn { right, .. } => expr(right, out),
        ExprKind::Assign { target, value, .. } => {
            pat(target, out);
            expr(value, out);
        }
        ExprKind::Cond { test, then, otherwise } => {
            expr(test, out);
            expr(then, out);
            expr(otherwise, out);
        }
        ExprKind::Call { callee, args, .. } | ExprKind::New { callee, args } => {
            expr(callee, out);
            args.iter().for_each(|a| elem(a, out));
        }
        ExprKind::Member { object, prop, .. } => {
            expr(object, out);
            if let MemberProp::Computed(e) = prop {
                expr(e, out);
            }
        }
        ExprKind::OptionalChain(e) | ExprKind::Await(e) => expr(e, out),
        ExprKind::Seq(v) => v.iter().for_each(|e| expr(e, out)),
        ExprKind::Yield { arg, .. } => {
            if let Some(a) = arg {
                expr(a, out);
            }
        }
        ExprKind::Import { source, options, .. } => {
            expr(source, out);
            if let Some(o) = options {
                expr(o, out);
            }
        }
    }
}

/// free などの比較用に整えた文字列
pub fn summary(f: &Function<'_>) -> String {
    let mut free: Vec<String> = f.free.iter().map(|n| n.to_string()).collect();
    free.sort();
    format!(
        "{:?} async={} gen={} span={}..{} strict={} simple={} eval={} args={} this={} ctx={:?} free={:?}",
        f.kind, f.is_async, f.is_generator, f.span.start, f.span.end, f.strict, f.simple_params, f.has_eval, f.uses_arguments, f.uses_this, f.context, free
    )
}

/// 一致しなければ理由を返す
pub fn compare(src: &str, module: bool) -> Result<usize, String> {
    let full = match parse(src, Options { module, lazy: false }) {
        Ok(p) => p,
        Err(_) => return Ok(0), // 通らないソースは対象外
    };
    let lazy = parse(src, Options { module, lazy: true }).map_err(|e| format!("lazy parse failed: {}", e.message))?;
    if sorted(&full.free) != sorted(&lazy.free) || full.strict != lazy.strict {
        return Err("program free/strict differ".into());
    }
    let mut want: HashMap<(u32, u32, u8), String> = HashMap::new();
    for f in functions(&full) {
        want.insert((f.span.start, f.span.end, f.kind as u8), summary(f));
    }
    let mut n = 0;
    let mut queue: Vec<Function<'_>> = Vec::new();
    // 最上位の関数
    let mut stack: Vec<&Function<'_>> = functions(&lazy);
    let mut owned: Vec<Function<'_>> = Vec::new();
    loop {
        while let Some(f) = stack.pop() {
            check_one(f, &want)?;
            n += 1;
            if matches!(f.body, Body::Lazy) {
                let g = parse_function(src, f).map_err(|e| format!("reparse failed at {}: {} @ {:?}", f.span.start, e.message, e.span))?;
                check_one(&g, &want).map_err(|m| format!("reparsed: {m}"))?;
                if matches!(g.body, Body::Lazy) {
                    return Err("reparse gave Lazy".into());
                }
                queue.push(g);
            }
        }
        // 読み直した関数の中の関数
        match queue.pop() {
            Some(g) => {
                owned.push(g);
                let g: &Function<'_> = owned.last().unwrap();
                // owned は伸びるので、借用の寿命のために中身を一度集めて即処理する
                let inner = functions_in(g);
                let ptrs: Vec<*const Function<'_>> = inner.iter().map(|f| *f as *const _).collect();
                for p in ptrs {
                    // SAFETY: owned の要素は Vec の中の Box ではないが、この後 owned を伸ばさずに処理を済ませる
                    stack.push(unsafe { &*p });
                }
                // 処理: stack を空にしてから次へ（owned が再配置されないよう、capacity を確保済みにしておく）
                while let Some(f) = stack.pop() {
                    check_one(f, &want)?;
                    n += 1;
                    if matches!(f.body, Body::Lazy) {
                        let g2 = parse_function(src, f).map_err(|e| format!("reparse failed at {}: {} @ {:?}", f.span.start, e.message, e.span))?;
                        check_one(&g2, &want).map_err(|m| format!("reparsed: {m}"))?;
                        queue.push(g2);
                    }
                }
            }
            None => break,
        }
    }
    Ok(n)
}

fn sorted(v: &[Name<'_>]) -> Vec<String> {
    let mut v: Vec<String> = v.iter().map(|n| n.to_string()).collect();
    v.sort();
    v
}

fn check_one(f: &Function<'_>, want: &HashMap<(u32, u32, u8), String>) -> Result<(), String> {
    let key = (f.span.start, f.span.end, f.kind as u8);
    match want.get(&key) {
        None => Err(format!("function {:?} not in full parse", key)),
        Some(w) => {
            let got = summary(f);
            if *w != got { Err(format!("differ at {:?}\n  full: {}\n  lazy: {}", key, w, got)) } else { Ok(()) }
        }
    }
}

