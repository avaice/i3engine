//! 関数・アロー関数・クラス・束縛パターンの構文解析

use crate::ast::*;
use crate::lexer::{self, T};
use crate::parser::*;
use crate::scope::*;
use alloc::boxed::Box;
use alloc::vec::Vec;

/// 短いアロー関数の式・フィールド初期値は、遅延にしても得がないので残す（バイト数）
const SMALL_BODY: u32 = 64;

/// 本体を読んでいる途中の関数
pub(crate) struct FnOpen<'a> {
    start: u32,
    kind: FunctionKind,
    is_async: bool,
    is_gen: bool,
    id: Option<Ident<'a>>,
    saved: Saved,
    context: Context,
    own: Option<u32>,
    params: Vec<Pattern<'a>>,
    rest: Option<Pattern<'a>>,
    pub simple: bool,
}

impl<'a> Parser<'a> {
    // ---- 関数 ----

    /// `function` の次の名前から（宣言）。is_async のときは `async` から始まる
    pub fn parse_function_decl(&mut self, is_async: bool, name_optional: bool) -> R<StmtKind<'a>> {
        let start = self.tok.start;
        if is_async {
            self.bump()?;
        }
        self.bump()?;
        let is_gen = self.eat(T::Star)?;
        let mut id = None;
        if self.tok.t == T::Ident {
            let tok = self.tok;
            self.check_escaped(&tok)?;
            let nid = self.intern_tok(&tok);
            let span = self.tok_span();
            self.check_id(nid, true, span)?;
            if self.scope.top {
                if self.f.module && self.f.is_program {
                    // モジュールの最上位の関数は let と同じ字句宣言
                    self.declare_lex(nid, LEX_LET, span)?;
                } else {
                    self.declare_var(nid, VAR_VAR, span)?;
                }
            } else {
                // sloppy のブロック内では、普通の関数どうしの重複だけ許される
                let plain = !self.f.strict && !is_async && !is_gen;
                self.declare_lex(nid, if plain { LEX_FUNC } else { LEX_LET }, span)?;
                if plain {
                    self.sc.declare_hoisted(nid);
                }
            }
            id = Some(Ident { name: self.sc.name(nid).clone(), span });
            self.bump()?;
        } else if !name_optional {
            return self.unexpected();
        }
        let func = self.function_rest(start, FunctionKind::Normal, is_async, is_gen, id, false)?;
        Ok(StmtKind::Function(Box::new(func)))
    }

    /// 関数式。tok は `function` か `async`
    pub fn parse_function_expr(&mut self) -> R<Expr<'a>> {
        let start = self.tok.start;
        let f = self.function_from_start(true)?;
        Ok(Expr { kind: ExprKind::Function(Box::new(f)), span: self.span_from(start) })
    }

    /// `[async] function [*] [名前]` から本体まで。named_expr は名前を自分で束縛する（式）
    pub fn function_from_start(&mut self, named_expr: bool) -> R<Function<'a>> {
        let open = self.function_head(named_expr)?;
        self.function_tail(open)
    }

    /// `[async] function [*] [名前] (params) {` まで
    pub fn function_head(&mut self, named_expr: bool) -> R<FnOpen<'a>> {
        let start = self.tok.start;
        let is_async = self.is_ident("async");
        if is_async {
            self.bump()?;
        }
        if self.tok.t != T::Function {
            return self.unexpected();
        }
        self.bump()?;
        let is_gen = self.eat(T::Star)?;
        let mut id = None;
        if self.tok.t == T::Ident {
            let tok = self.tok;
            self.check_escaped(&tok)?;
            let nid = self.intern_tok(&tok);
            let span = self.tok_span();
            // 式の名前は、その関数自身の async・generator に従う
            if named_expr {
                let saved = (self.f.await_op, self.f.yield_op, self.f.no_await);
                self.f.await_op = is_async;
                self.f.yield_op = is_gen;
                self.f.no_await = false;
                let r = self.check_id(nid, true, span);
                (self.f.await_op, self.f.yield_op, self.f.no_await) = saved;
                r?;
            } else {
                self.check_id(nid, true, span)?;
            }
            id = Some(Ident { name: self.sc.name(nid).clone(), span });
            self.bump()?;
        }
        self.function_open(start, FunctionKind::Normal, is_async, is_gen, id, named_expr)
    }

    /// 名前のあとの `(params) { body }`
    #[inline(never)]
    pub fn function_rest(
        &mut self,
        start: u32,
        kind: FunctionKind,
        is_async: bool,
        is_gen: bool,
        id: Option<Ident<'a>>,
        named_expr: bool,
    ) -> R<Function<'a>> {
        let open = self.function_open(start, kind, is_async, is_gen, id, named_expr)?;
        self.function_tail(open)
    }

    fn function_tail(&mut self, open: FnOpen<'a>) -> R<Function<'a>> {
        let stmts = self.parse_body_stmts(T::RBrace, open.simple)?;
        self.function_close(open, stmts)
    }

    /// 名前のあとの `(params) {` まで
    pub fn function_open(
        &mut self,
        start: u32,
        kind: FunctionKind,
        is_async: bool,
        is_gen: bool,
        id: Option<Ident<'a>>,
        named_expr: bool,
    ) -> R<FnOpen<'a>> {
        let keep = !self.lazy || start == self.eager_at;
        let saved = self.begin_fn(kind, is_async, is_gen, None, keep, start);
        let context = self.context(named_expr);
        let mut own = None;
        if let Some(i) = &id {
            let nid = self.sc.intern_name(&i.name);
            self.f.name = Some((nid, i.span));
            if named_expr {
                own = Some(nid);
            }
        }
        let (params, rest, simple) = self.parse_params(kind)?;
        match kind {
            FunctionKind::Getter if !params.is_empty() || rest.is_some() => {
                return self.err_tok("Getter must not have any formal parameters");
            }
            FunctionKind::Setter if params.len() != 1 || rest.is_some() => {
                return self.err_tok("Setter must have exactly one formal parameter");
            }
            _ => {}
        }
        self.ts_annotation()?;
        if self.tok.t != T::LBrace {
            return self.unexpected();
        }
        self.bump()?;
        Ok(FnOpen { start, kind, is_async, is_gen, id, saved, context, own, params, rest, simple })
    }

    /// 本体を読み終えて `}` にいる
    pub fn function_close(&mut self, open: FnOpen<'a>, stmts: Vec<Stmt<'a>>) -> R<Function<'a>> {
        self.bump()?;
        let end = self.prev_end;
        let done = self.end_fn(open.saved, open.own);
        let body = if done.kept { Body::Block(stmts) } else { Body::Lazy };
        Ok(Function {
            id: open.id,
            kind: open.kind,
            is_async: open.is_async,
            is_generator: open.is_gen,
            params: open.params,
            rest: open.rest,
            body,
            span: Span { start: open.start, end },
            strict: done.strict,
            simple_params: open.simple,
            free: done.free,
            has_eval: done.has_eval,
            uses_arguments: done.uses_arguments,
            uses_this: done.uses_this,
            context: open.context,
        })
    }

    /// `(a, b = 1, ...rest)` を読み、仮引数を宣言する。(params, rest, simple)
    #[inline(never)]
    pub fn parse_params(&mut self, kind: FunctionKind) -> R<(Vec<Pattern<'a>>, Option<Pattern<'a>>, bool)> {
        self.ts_type_params()?;
        self.expect(T::LParen)?;
        self.f.in_params = true;
        let mark = self.bound.len();
        let mut params = Vec::new();
        let mut rest = None;
        let mut simple = true;
        while self.tok.t != T::RParen {
            if self.tok.t == T::Ellipsis {
                self.bump()?;
                let p = self.parse_binding_target()?;
                self.ts_annotation()?;
                if self.tok.t == T::Eq {
                    return self.err_tok("Rest parameter may not have a default initializer");
                }
                rest = Some(p);
                simple = false;
                if self.tok.t != T::RParen {
                    return self.err_tok("Rest parameter must be last formal parameter");
                }
                break;
            }
            let p = self.parse_binding_element()?;
            if !matches!(p.kind, PatternKind::Ident(_)) {
                simple = false;
            }
            params.push(p);
            if self.tok.t != T::RParen {
                self.expect(T::Comma)?;
            }
        }
        self.bump()?;
        self.f.in_params = false;
        if !simple {
            let end = self.sc.ref_len();
            self.f.param_outer = self.sc.param_outer_refs(&self.scope, end, &self.bound[mark..]);
        }
        self.declare_bound(mark, Declare::Param)?;
        if self.f.dup_param && (self.f.strict || !simple || kind != FunctionKind::Normal) {
            return self.err("Duplicate parameter name not allowed in this context", Span { start: self.prev_end, end: self.prev_end });
        }
        Ok((params, rest, simple))
    }

    // ---- アロー関数 ----

    /// 括弧の中身を読み終えて `=>` が来たとき。items と rest を仮引数に直して本体を読む
    #[inline(never)]
    pub fn arrow_from_cover(
        &mut self,
        start: u32,
        items: Vec<Expr<'a>>,
        rest: Option<Pattern<'a>>,
        marks: Marks,
        is_async: bool,
        eager_at: u32,
    ) -> R<Expr<'a>> {
        let keep = !self.lazy || start == eager_at;
        if self.f.suspend_n != marks.suspend_n {
            return self.err_tok("yield or await expression is not allowed in arrow function parameters");
        }
        let mut params = Vec::with_capacity(items.len());
        let mut simple = rest.is_none();
        for e in items {
            let p = self.expr_to_pattern(e, true)?;
            self.bind_pattern(&p)?;
            if !matches!(p.kind, PatternKind::Ident(_)) {
                simple = false;
            }
            params.push(p);
        }
        let saved = self.begin_fn(FunctionKind::Arrow, is_async, false, Some(marks), keep, start);
        let context = self.context(false);
        if !simple {
            let end = self.sc.ref_len();
            self.f.param_outer = self.sc.param_outer_refs(&self.scope, end, &self.bound[marks.bound..]);
        }
        self.declare_bound(marks.bound, Declare::Param)?;
        if self.f.dup_param {
            return self.err_tok("Duplicate parameter name not allowed in this context");
        }
        let f = self.arrow_body(start, saved, params, rest, simple, is_async, context, keep)?;
        Ok(Expr { kind: ExprKind::Function(Box::new(f)), span: self.span_from(start) })
    }

    /// `x => ...`・`async x => ...`。tok は `=>`。ident は仮引数の名前
    pub fn arrow_from_ident(&mut self, start: u32, ident: Ident<'a>, id: u32, marks: Marks, is_async: bool) -> R<Expr<'a>> {
        let keep = !self.lazy || start == self.eager_at;
        let saved = self.begin_fn(FunctionKind::Arrow, is_async, false, Some(marks), keep, start);
        let context = self.context(false);
        self.declare_var(id, VAR_PARAM, ident.span)?;
        let span = ident.span;
        let params = alloc::vec![Pattern { kind: PatternKind::Ident(ident.name), span }];
        let f = self.arrow_body(start, saved, params, None, true, is_async, context, keep)?;
        Ok(Expr { kind: ExprKind::Function(Box::new(f)), span: self.span_from(start) })
    }

    /// 読み直し用: アロー関数の先頭（`async` か仮引数）から
    pub fn arrow_from_start(&mut self, start: u32, is_async: bool) -> R<Function<'a>> {
        let keep = !self.lazy || start == self.eager_at;
        if is_async {
            if !self.is_ident("async") {
                return self.unexpected();
            }
            self.bump()?;
        }
        let saved = self.begin_fn(FunctionKind::Arrow, is_async, false, None, keep, start);
        let context = self.context(false);
        let (params, rest, simple) = if self.tok.t == T::LParen {
            let params = self.parse_params(FunctionKind::Arrow)?;
            self.ts_annotation()?;
            params
        } else {
            let mark = self.bound.len();
            let p = self.parse_binding_target()?;
            self.declare_bound(mark, Declare::Param)?;
            (alloc::vec![p], None, true)
        };
        self.arrow_body(start, saved, params, rest, simple, is_async, context, keep)
    }

    #[allow(clippy::too_many_arguments)]
    #[inline(never)]
    fn arrow_body(
        &mut self,
        start: u32,
        saved: Saved,
        params: Vec<Pattern<'a>>,
        rest: Option<Pattern<'a>>,
        simple: bool,
        is_async: bool,
        context: Context,
        keep: bool,
    ) -> R<Function<'a>> {
        if self.tok.t != T::Arrow || self.tok.nl {
            return self.unexpected();
        }
        self.bump()?;
        let body;
        if self.tok.t == T::LBrace {
            self.bump()?;
            let stmts = self.parse_body_stmts(T::RBrace, simple)?;
            self.bump()?;
            body = if !self.discard { Body::Block(stmts) } else { Body::Lazy };
        } else {
            let e = self.parse_assign(false)?;
            body = if keep || self.prev_end - start <= SMALL_BODY { Body::Expr(Box::new(e)) } else { Body::Lazy };
        }
        let end = self.prev_end;
        let done = self.end_fn(saved, None);
        Ok(Function {
            id: None,
            kind: FunctionKind::Arrow,
            is_async,
            is_generator: false,
            params,
            rest,
            body,
            span: Span { start, end },
            strict: done.strict,
            simple_params: simple,
            free: done.free,
            has_eval: done.has_eval,
            uses_arguments: done.uses_arguments,
            uses_this: done.uses_this,
            context,
        })
    }

    // ---- メソッド・フィールド ----

    /// 読み直し用: メソッドの先頭（`async`、`*`、`get`、キー）から
    pub fn method_from_start(&mut self, kind: FunctionKind, is_async: bool, is_gen: bool) -> R<Function<'a>> {
        let start = self.tok.start;
        if is_async {
            self.bump()?;
        }
        if is_gen {
            self.expect(T::Star)?;
        }
        if matches!(kind, FunctionKind::Getter | FunctionKind::Setter) {
            self.bump()?;
        }
        // キーは外側の文脈のもの（yield や await の扱いが分からない）。関数のものではないので読み飛ばす
        if self.tok.t == T::LBracket {
            self.skip_computed_key()?;
        } else {
            self.parse_prop_key(true)?;
        }
        self.function_rest(start, kind, is_async, is_gen, None, false)
    }

    /// `[` から対応する `]` までを、トークンだけ数えて読み飛ばす
    fn skip_computed_key(&mut self) -> R<()> {
        let mut depth = 0i32;
        let mut tpl: Vec<i32> = Vec::new();
        let mut prev = T::LBracket;
        loop {
            match self.tok.t {
                T::LBracket | T::LParen | T::LBrace => depth += 1,
                T::RBracket | T::RParen => {
                    depth -= 1;
                    if depth == 0 {
                        return self.bump();
                    }
                }
                T::RBrace => {
                    if tpl.last() == Some(&depth) {
                        self.lx.rescan_template(&mut self.tok)?;
                        if self.tok.t != T::TemplateHead {
                            tpl.pop();
                        }
                        prev = T::Template;
                        self.bump()?;
                        continue;
                    }
                    depth -= 1;
                }
                T::TemplateHead => tpl.push(depth),
                T::Slash | T::SlashEq => {
                    let operand_before = matches!(
                        prev,
                        T::Ident | T::Num | T::Str | T::RParen | T::RBracket | T::RBrace | T::Template | T::This | T::Null | T::True | T::False
                    );
                    if !operand_before {
                        self.lx.rescan_regex(&mut self.tok)?;
                    }
                }
                T::Eof => return self.unexpected(),
                _ => {}
            }
            prev = self.tok.t;
            self.bump()?;
        }
    }

    /// フィールドの初期値。tok は `=`（Function の span はここから始まる）
    #[inline(never)]
    pub fn field_init(&mut self) -> R<Function<'a>> {
        let start = self.tok.start;
        self.bump()?;
        let keep = !self.lazy || start == self.eager_at;
        let saved = self.begin_fn(FunctionKind::Method, false, false, None, keep, start);
        self.f.field_init = true;
        let context = self.context(false);
        let e = self.parse_assign(false)?;
        let end = self.prev_end;
        let done = self.end_fn(saved, None);
        if done.uses_arguments && !done.has_eval {
            return self.err("'arguments' is not allowed in class field initializer", Span { start, end });
        }
        let body = if keep || end - start <= SMALL_BODY { Body::Expr(Box::new(e)) } else { Body::Lazy };
        Ok(self.synthetic(start, end, body, done, context))
    }

    /// `static { ... }`。tok は `{`
    #[inline(never)]
    pub fn static_block(&mut self) -> R<Function<'a>> {
        let start = self.tok.start;
        self.bump()?;
        let keep = !self.lazy || start == self.eager_at;
        let saved = self.begin_fn(FunctionKind::Method, false, false, None, keep, start);
        self.f.can_return = false;
        self.f.no_await = true;
        let context = self.context(false);
        let stmts = self.parse_body_stmts(T::RBrace, true)?;
        self.bump()?;
        let end = self.prev_end;
        let done = self.end_fn(saved, None);
        if done.uses_arguments && !done.has_eval {
            return self.err("'arguments' is not allowed in class static initialization block", Span { start, end });
        }
        let body = if done.kept { Body::Block(stmts) } else { Body::Lazy };
        Ok(self.synthetic(start, end, body, done, context))
    }

    fn synthetic(&self, start: u32, end: u32, body: Body<'a>, done: Done<'a>, context: Context) -> Function<'a> {
        Function {
            id: None,
            kind: FunctionKind::Method,
            is_async: false,
            is_generator: false,
            params: Vec::new(),
            rest: None,
            body,
            span: Span { start, end },
            strict: done.strict,
            simple_params: true,
            free: done.free,
            has_eval: done.has_eval,
            uses_arguments: done.uses_arguments,
            uses_this: done.uses_this,
            context,
        }
    }

    // ---- クラス ----

    #[inline(never)]
    pub fn parse_class(&mut self, is_decl: bool, name_optional: bool) -> R<Class<'a>> {
        let start = self.tok.start;
        let decorators = core::mem::take(&mut self.pending_decs);
        self.bump()?;
        let saved_strict = core::mem::replace(&mut self.f.strict, true);
        let saved_in_class = core::mem::replace(&mut self.f.in_class, true);
        let mut id = None;
        let mut id_sym = None;
        if self.tok.t == T::Ident {
            let tok = self.tok;
            self.check_escaped(&tok)?;
            let nid = self.intern_tok(&tok);
            let span = self.tok_span();
            self.check_id(nid, true, span)?;
            if is_decl {
                self.declare_lex(nid, LEX_LET, span)?;
            }
            id = Some(Ident { name: self.sc.name(nid).clone(), span });
            id_sym = Some((nid, span));
            self.bump()?;
        } else if is_decl && !name_optional {
            return self.unexpected();
        }
        self.ts_type_params()?;
        let scope_saved = self.push_scope();
        if let Some((nid, span)) = id_sym {
            self.declare_lex(nid, LEX_LET, span)?;
        }
        let super_class = if self.eat(T::Extends)? {
            // 継承元は外側の private 環境で読む
            let inner = core::mem::replace(&mut self.f.in_class, saved_in_class);
            let e = self.parse_lhs();
            self.f.in_class = inner;
            Some(e?)
        } else {
            None
        };
        if self.ts && self.tok.t == T::Lt {
            let start = self.tok.start;
            self.ts_type_args()?;
            self.erase(start);
        }
        self.ts_implements()?;
        self.expect(T::LBrace)?;
        self.privs.push(PrivScope { declared: Vec::new(), used: Vec::new() });
        let mut members = Vec::new();
        let mut has_ctor = false;
        while self.tok.t != T::RBrace {
            if self.eat(T::Semi)? {
                continue;
            }
            members.push(self.parse_class_member(super_class.is_some(), &mut has_ctor)?);
        }
        self.bump()?;
        let ps = self.privs.pop().unwrap();
        for (name, span) in ps.used {
            if ps.declared.iter().any(|(n, _)| *n == name) {
                continue;
            }
            match self.privs.last_mut() {
                Some(outer) => outer.used.push((name, span)),
                None => {
                    // 読み直しのときは外側のクラスが見えないので、検査しない
                    if !saved_in_class {
                        return self.err("Private field must be declared in an enclosing class", span);
                    }
                    self.free_privs.push((name, span));
                }
            }
        }
        self.pop_scope(scope_saved);
        self.f.strict = saved_strict;
        self.f.in_class = saved_in_class;
        Ok(Class { id, super_class, members, decorators, span: self.span_from(start) })
    }

    fn declare_private(&mut self, name: &Name<'a>, bits: u8, span: Span) -> R<()> {
        let ps = self.privs.last_mut().unwrap();
        if let Some(e) = ps.declared.iter_mut().find(|(n, _)| n == name) {
            let (old, new) = (e.1 & 7, bits & 7);
            if ((old == 2 && new == 4) || (old == 4 && new == 2)) && (e.1 ^ bits) & 8 == 0 {
                e.1 = 6 | (bits & 8);
                return Ok(());
            }
            return self.err("Identifier has already been declared", span);
        }
        ps.declared.push((name.clone(), bits));
        Ok(())
    }

    #[inline(never)]
    fn parse_class_member(&mut self, derived: bool, has_ctor: &mut bool) -> R<ClassMember<'a>> {
        let mstart = self.tok.start;
        let decorators = if self.tok.t == T::At { self.parse_decorators()? } else { Vec::new() };
        let mut is_static = false;
        if self.ts {
            self.ts_modifiers()?;
        }
        if self.is_ident("static") {
            let next = self.peek()?;
            if next.t == T::LBrace {
                self.bump()?;
                return Ok(ClassMember::StaticBlock(Box::new(self.static_block()?)));
            }
            if !matches!(next.t, T::LParen | T::Eq | T::Semi | T::RBrace) {
                is_static = true;
                self.bump()?;
            }
        }
        if self.ts {
            self.ts_modifiers()?;
        }
        let start = self.tok.start;
        let mut is_async = false;
        let mut is_gen = false;
        let mut mkind = MethodKind::Method;
        if self.is_ident("async") {
            let next = self.peek()?;
            if !matches!(next.t, T::LParen | T::Eq | T::Semi | T::RBrace) && !next.nl {
                is_async = true;
                self.bump()?;
            }
        }
        if self.tok.t == T::Star {
            is_gen = true;
            self.bump()?;
        }
        if !is_async && !is_gen && (self.is_ident("get") || self.is_ident("set")) {
            let next = self.peek()?;
            if starts_prop_name(next.t) {
                mkind = if self.is_ident("get") { MethodKind::Get } else { MethodKind::Set };
                self.bump()?;
            }
        }
        let mut is_accessor = false;
        if !is_async && !is_gen && mkind == MethodKind::Method && self.is_ident("accessor") {
            let next = self.peek()?;
            if !next.nl && starts_prop_name(next.t) {
                is_accessor = true;
                self.bump()?;
            }
        }
        let key_span = self.tok_span();
        let key = self.parse_prop_key(true)?;
        self.ts_member()?;
        let is_ctor_name = match &key {
            PropKey::Name(n) => n == "constructor",
            PropKey::Str(Str::Utf8(n)) => n == "constructor",
            _ => false,
        };
        if is_static && matches!(&key, PropKey::Name(n) | PropKey::Str(Str::Utf8(n)) if n == "prototype") {
            return self.err("Classes may not have a static property named 'prototype'", key_span);
        }
        if let PropKey::Private(n) = &key {
            if n == "constructor" {
                return self.err("Classes may not have a private field named '#constructor'", key_span);
            }
        }
        if self.tok.t == T::LParen && !is_accessor {
            let is_ctor = is_ctor_name && !is_static;
            let fkind = if is_ctor {
                if mkind != MethodKind::Method || is_async || is_gen {
                    return self.err("Class constructor may not be an accessor, generator or async", key_span);
                }
                if *has_ctor {
                    return self.err("A class may only have one constructor", key_span);
                }
                *has_ctor = true;
                if derived { FunctionKind::DerivedConstructor } else { FunctionKind::Constructor }
            } else {
                match mkind {
                    MethodKind::Method => FunctionKind::Method,
                    MethodKind::Get => FunctionKind::Getter,
                    MethodKind::Set => FunctionKind::Setter,
                }
            };
            if let PropKey::Private(n) = &key {
                let bits = match mkind {
                    MethodKind::Method => 1,
                    MethodKind::Get => 2,
                    MethodKind::Set => 4,
                };
                self.declare_private(n, bits | if is_static { 8 } else { 0 }, key_span)?;
            }
            let func = self.function_rest(start, fkind, is_async, is_gen, None, false)?;
            return Ok(ClassMember::Method {
                key,
                kind: mkind,
                is_static,
                func: Box::new(func),
                decorators,
                span: self.span_from(mstart),
            });
        }
        // フィールド
        if mkind != MethodKind::Method || is_async || is_gen {
            return self.unexpected();
        }
        if is_ctor_name {
            return self.err("Classes may not have a field named 'constructor'", key_span);
        }
        if let PropKey::Private(n) = &key {
            self.declare_private(n, 1 | if is_static { 8 } else { 0 }, key_span)?;
        }
        let value = if self.tok.t == T::Eq { Some(Box::new(self.field_init()?)) } else { None };
        self.consume_semi()?;
        Ok(ClassMember::Field { key, is_static, accessor: is_accessor, value, decorators, span: self.span_from(mstart) })
    }

    /// 他のクラスから参照された private 名を記録する
    pub fn use_private(&mut self, name: Name<'a>, span: Span) -> R<()> {
        match self.privs.last_mut() {
            Some(ps) => {
                ps.used.push((name, span));
                Ok(())
            }
            None => {
                if self.f.in_class {
                    self.free_privs.push((name, span));
                    Ok(())
                } else {
                    self.err("Private field must be declared in an enclosing class", span)
                }
            }
        }
    }

    // ---- プロパティのキーと束縛パターン ----

    pub fn parse_prop_key(&mut self, allow_private: bool) -> R<PropKey<'a>> {
        let tok = self.tok;
        Ok(match tok.t {
            T::Ident => {
                let n = self.name_of(&tok);
                self.bump()?;
                PropKey::Name(n)
            }
            T::Str => {
                let s = self.string_value(&tok)?;
                self.bump()?;
                PropKey::Str(s)
            }
            T::Num => {
                if tok.octal && self.f.strict {
                    return self.err_tok("Octal literals are not allowed in strict mode");
                }
                self.bump()?;
                PropKey::Num(tok.num)
            }
            T::BigInt => {
                let d = lexer::bigint_decimal(&self.text(&tok)[..(tok.end - tok.start) as usize - 1]);
                self.bump()?;
                PropKey::BigInt(d)
            }
            T::LBracket => {
                self.bump()?;
                let e = self.parse_assign(false)?;
                self.expect(T::RBracket)?;
                PropKey::Computed(Box::new(e))
            }
            T::Private if allow_private => {
                let n = self.name_of(&tok);
                self.bump()?;
                PropKey::Private(n)
            }
            t if t.is_keyword() => {
                let n = self.name_of(&tok);
                self.bump()?;
                PropKey::Name(n)
            }
            _ => return self.unexpected(),
        })
    }

    fn binding_ident(&mut self) -> R<Pattern<'a>> {
        let tok = self.tok;
        if tok.t != T::Ident {
            return self.unexpected();
        }
        self.check_escaped(&tok)?;
        let id = self.intern_tok(&tok);
        let span = self.tok_span();
        self.check_id(id, true, span)?;
        let name = self.sc.name(id).clone();
        self.bump()?;
        self.bound.push((id, span));
        Ok(Pattern { kind: PatternKind::Ident(name), span })
    }

    /// 束縛の対象（名前・配列・オブジェクト）。名前は self.bound に集める
    pub fn parse_binding_target(&mut self) -> R<Pattern<'a>> {
        let start = self.tok.start;
        match self.tok.t {
            T::Ident => self.binding_ident(),
            T::LBracket => {
                self.bump()?;
                let mut elems = Vec::new();
                let mut rest = None;
                while self.tok.t != T::RBracket {
                    if self.tok.t == T::Comma {
                        self.bump()?;
                        elems.push(None);
                        continue;
                    }
                    if self.tok.t == T::Ellipsis {
                        self.bump()?;
                        rest = Some(Box::new(self.parse_binding_target()?));
                        if self.tok.t != T::RBracket {
                            return self.err_tok("Rest element must be last element");
                        }
                        break;
                    }
                    elems.push(Some(self.parse_binding_element()?));
                    if self.tok.t != T::RBracket {
                        self.expect(T::Comma)?;
                    }
                }
                self.bump()?;
                Ok(Pattern { kind: PatternKind::Array { elems, rest }, span: self.span_from(start) })
            }
            T::LBrace => {
                self.bump()?;
                let mut props = Vec::new();
                let mut rest = None;
                while self.tok.t != T::RBrace {
                    if self.tok.t == T::Ellipsis {
                        self.bump()?;
                        rest = Some(Box::new(self.binding_ident()?));
                        if self.tok.t != T::RBrace {
                            return self.err_tok("Rest element must be last element");
                        }
                        break;
                    }
                    let key_tok = self.tok;
                    let key = self.parse_prop_key(false)?;
                    if self.eat(T::Colon)? {
                        let value = self.parse_binding_element()?;
                        props.push(PatternProp { key, value, shorthand: false });
                    } else {
                        if key_tok.t != T::Ident {
                            return self.unexpected();
                        }
                        self.check_escaped(&key_tok)?;
                        let id = self.intern_tok(&key_tok);
                        let span = Span { start: key_tok.start, end: key_tok.end };
                        self.check_id(id, true, span)?;
                        self.bound.push((id, span));
                        let name = self.sc.name(id).clone();
                        let mut value = Pattern { kind: PatternKind::Ident(name), span };
                        if self.eat(T::Eq)? {
                            let d = self.parse_assign(false)?;
                            value = Pattern {
                                kind: PatternKind::Default { target: Box::new(value), value: Box::new(d) },
                                span: self.span_from(key_tok.start),
                            };
                        }
                        props.push(PatternProp { key, value, shorthand: true });
                    }
                    if self.tok.t != T::RBrace {
                        self.expect(T::Comma)?;
                    }
                }
                self.bump()?;
                Ok(Pattern { kind: PatternKind::Object { props, rest }, span: self.span_from(start) })
            }
            _ => self.unexpected(),
        }
    }

    /// 束縛の対象 + 初期値
    pub fn parse_binding_element(&mut self) -> R<Pattern<'a>> {
        let start = self.tok.start;
        let target = self.parse_binding_target()?;
        self.ts_binding()?;
        if self.eat(T::Eq)? {
            let value = self.parse_assign(false)?;
            return Ok(Pattern {
                kind: PatternKind::Default { target: Box::new(target), value: Box::new(value) },
                span: self.span_from(start),
            });
        }
        Ok(target)
    }

    /// 式から直したパターンが束縛として正しいか調べ、名前を self.bound に集める
    pub fn bind_pattern(&mut self, p: &Pattern<'a>) -> R<()> {
        match &p.kind {
            PatternKind::Ident(n) => {
                let id = self.sc.intern_name(n);
                self.check_id(id, true, p.span)?;
                self.bound.push((id, p.span));
                Ok(())
            }
            PatternKind::Expr(_) => self.err("Invalid destructuring target", p.span),
            PatternKind::Array { elems, rest } => {
                for e in elems.iter().flatten() {
                    self.bind_pattern(e)?;
                }
                if let Some(r) = rest {
                    self.bind_pattern(r)?;
                }
                Ok(())
            }
            PatternKind::Object { props, rest } => {
                for pr in props {
                    self.bind_pattern(&pr.value)?;
                }
                if let Some(r) = rest {
                    self.bind_pattern(r)?;
                }
                Ok(())
            }
            PatternKind::Default { target, .. } => self.bind_pattern(target),
        }
    }
}

/// プロパティ名の最初になれるトークン
fn starts_prop_name(t: T) -> bool {
    matches!(t, T::Ident | T::Str | T::Num | T::BigInt | T::LBracket | T::Private) || t.is_keyword()
}
