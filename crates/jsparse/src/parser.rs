//! 構文解析の土台: トークンの扱い、関数の状態、スコープの記録、入口。
//! 文は stmt.rs、式とパターンは expr.rs、関数・クラス・束縛は func.rs。

use crate::ast::*;
use crate::lexer::{self, Lexer, T, Token};
use crate::scope::*;
use crate::{Error, Options};
use alloc::borrow::Cow;
use alloc::format;
use alloc::string::String;
use alloc::vec::Vec;

pub(crate) type R<X> = Result<X, Error>;

/// 再帰で使ってよいスタックの量（バイト）。超えたら Nesting too deep のエラーにする
pub(crate) const STACK_BUDGET: usize = 1 << 20;
/// 入れ子の深さの上限（スタックの量が測れない場合の保険）
pub(crate) const MAX_DEPTH: u32 = 3000;

/// アロー関数かもしれない `(` の手前の状態
#[derive(Clone, Copy, Default)]
pub(crate) struct Marks {
    pub refs: usize,
    pub this_n: u32,
    pub args_n: u32,
    pub eval_n: u32,
    pub suspend_n: u32,
    pub bound: usize,
}

pub(crate) struct FnState {
    pub strict: bool,
    pub module: bool,
    pub is_arrow: bool,
    pub is_program: bool,
    pub await_op: bool,
    /// クラスの static ブロックの中（await を識別子に使えない）
    pub no_await: bool,
    pub yield_op: bool,
    pub new_target: bool,
    pub super_prop: bool,
    pub super_call: bool,
    pub in_class: bool,
    /// クラスのフィールドの初期値の中（アローは外側を引き継ぐ）
    pub field_init: bool,
    pub can_return: bool,
    pub uses_this: bool,
    pub uses_arguments: bool,
    pub has_eval: bool,
    pub this_n: u32,
    pub args_n: u32,
    /// 識別子 `await` を使った回数（async アローの仮引数の検査）
    pub await_n: core::cell::Cell<u32>,
    pub eval_n: u32,
    /// yield・await 式を読んだ数（アロー関数の仮引数に入っていないか調べる）
    pub suspend_n: u32,
    pub in_params: bool,
    /// 単純でない仮引数の式が参照した名前（本体の var に隠されても free に入れる）
    pub param_outer: Vec<u32>,
    pub fs: FnScope,
    pub labels_start: usize,
    pub loops: u32,
    pub breakables: u32,
    pub dup_param: bool,
    /// 関数の名前（"use strict" が後から効くときの検査用）
    pub name: Option<(u32, Span)>,
}

impl FnState {
    pub fn program(module: bool) -> Self {
        FnState {
            strict: module,
            module,
            is_arrow: false,
            is_program: true,
            await_op: module,
            no_await: false,
            yield_op: false,
            new_target: false,
            super_prop: false,
            super_call: false,
            in_class: false,
            field_init: false,
            can_return: false,
            uses_this: false,
            uses_arguments: false,
            has_eval: false,
            this_n: 0,
            args_n: 0,
            await_n: core::cell::Cell::new(0),
            eval_n: 0,
            suspend_n: 0,
            in_params: false,
            param_outer: Vec::new(),
            fs: FnScope::default(),
            labels_start: 0,
            loops: 0,
            breakables: 0,
            dup_param: false,
            name: None,
        }
    }

    fn from_context(c: Context) -> Self {
        let mut f = FnState::program(c.module);
        f.strict = c.strict;
        f.new_target = c.new_target;
        f.super_prop = c.super_property;
        f.super_call = c.super_call;
        f.in_class = c.in_class;
        f.field_init = c.field_init;
        f.await_op = false;
        f.is_program = false;
        f
    }
}

pub(crate) struct Saved {
    f: FnState,
    scope: Scope,
    discard: bool,
    big_from: u32,
}

pub(crate) struct Done<'a> {
    pub free: Vec<Name<'a>>,
    pub uses_this: bool,
    pub uses_arguments: bool,
    pub has_eval: bool,
    pub strict: bool,
    /// 本体の文を残した
    pub kept: bool,
}

/// 遅延パースで残す関数（すぐ呼ばれそうな関数）の本体がこれより長ければ、残すのをやめる（バイト数）
pub const BIG_BODY: u32 = 64 << 10;

pub(crate) struct Label {
    pub id: u32,
    pub is_loop: bool,
}

pub(crate) struct PrivScope<'a> {
    /// 名前と種類（1: フィールド・メソッド、2: getter、4: setter）
    pub declared: Vec<(Name<'a>, u8)>,
    pub used: Vec<(Name<'a>, Span)>,
}

pub(crate) struct Parser<'a> {
    pub src: &'a str,
    pub lx: Lexer<'a>,
    pub tok: Token,
    pub prev_end: u32,
    pub lazy: bool,
    pub f: FnState,
    pub sc: Scopes<'a>,
    pub scope: Scope,
    /// `{a = 1}` のような、パターンにならなければ誤りの式があった位置 + 1（0 はなし）
    pub cover_init: u32,
    /// 括弧で囲まれた配列・オブジェクト・代入式の範囲（これらは分割代入の対象にならない）
    pub paren_pats: Vec<(u32, u32)>,
    /// いま読んでいる代入式の最初のトークンの位置（アロー関数を許す位置の判定）
    pub assign_start: u32,
    /// すぐ呼ばれやすい関数式（`(` の直後）の位置。遅延にしない
    pub eager_at: u32,
    /// 読み直している関数の位置。長くても本体を残す
    pub root_at: u32,
    /// いまの関数の本体の文を残さない
    pub discard: bool,
    /// いまの関数が BIG_BODY の対象なら、その始まり（対象でなければ u32::MAX）
    pub big_from: u32,
    pub depth: u32,
    /// 解析を始めたときのスタックの位置
    pub stack_base: usize,
    pub labels: Vec<Label>,
    pub label_run: usize,
    /// 束縛パターンから集めた名前
    pub bound: Vec<(u32, Span)>,
    pub privs: Vec<PrivScope<'a>>,
    /// 読み終えて、次の class に付けるデコレーター
    pub pending_decs: Vec<Expr<'a>>,
    /// for の頭の式の始まり（`for await (async of x)` の async は仮引数でない）
    pub for_head: u32,
    /// 直前の parse_arguments の最後が `...x,` だった
    pub trail_rest: bool,
    /// どのクラスにも宣言のなかった private 名の使用（eval のコードの検査用）
    pub free_privs: Vec<(Name<'a>, Span)>,
    /// 直前の文がラベルつき・if の本体で、関数宣言を許す
    pub sub_fn_ok: bool,
    /// `[...a,]` のように、rest の後ろにコンマがある配列・オブジェクトの位置
    pub rest_commas: Vec<u32>,
    /// export された名前と、export { a } の a
    pub exports: Vec<(Name<'a>, Span)>,
    pub export_locals: Vec<(u32, Span)>,
    /// TypeScript として読む（型を読み飛ばし、その範囲を erased に集める）
    pub ts: bool,
    pub erased: Vec<(u32, u32)>,
    /// 型注釈がつくかもしれない項（括弧の中の項）の位置
    pub ts_item: u32,
    /// 次に pulse を呼ぶまでの仕事の量
    pub pulse: i32,
}

impl<'a> Parser<'a> {
    pub fn new(src: &'a str, module: bool, lazy: bool) -> Self {
        let mut sc = Scopes::new();
        let scope = sc.enter_scope(0, true);
        let mut f = FnState::program(module);
        f.fs = sc.fn_scope(&scope);
        Parser {
            src,
            lx: Lexer::new(src, module),
            tok: Token::EOF,
            prev_end: 0,
            lazy,
            f,
            sc,
            scope,
            cover_init: 0,
            paren_pats: Vec::new(),
            assign_start: u32::MAX,
            eager_at: u32::MAX,
            root_at: u32::MAX,
            discard: false,
            big_from: u32::MAX,
            depth: 0,
            stack_base: 0,
            labels: Vec::new(),
            label_run: 0,
            bound: Vec::new(),
            privs: Vec::new(),
            pending_decs: Vec::new(),
            for_head: u32::MAX,
            trail_rest: false,
            free_privs: Vec::new(),
            sub_fn_ok: false,
            rest_commas: Vec::new(),
            exports: Vec::new(),
            export_locals: Vec::new(),
            ts: false,
            erased: Vec::new(),
            ts_item: u32::MAX,
            pulse: crate::pulse::WORK,
        }
    }

    // ---- エラー ----

    pub fn err<X>(&self, msg: &str, span: Span) -> R<X> {
        Err(Error { message: String::from(msg), span })
    }

    pub fn err_tok<X>(&self, msg: &str) -> R<X> {
        self.err(msg, Span { start: self.tok.start, end: self.tok.end })
    }

    pub fn unexpected<X>(&self) -> R<X> {
        let t = &self.tok;
        let span = Span { start: t.start, end: t.end };
        if t.t == T::Eof {
            return self.err("Unexpected end of input", span);
        }
        let text = &self.src[t.start as usize..t.end as usize];
        let text = if text.len() > 40 { &text[..text.floor_char_boundary(40)] } else { text };
        self.err(&format!("Unexpected token '{}'", text), span)
    }

    // ---- トークン ----

    #[inline]
    pub fn bump(&mut self) -> R<()> {
        self.prev_end = self.tok.end;
        self.tok = self.lx.next()?;
        Ok(())
    }

    #[inline]
    pub fn eat(&mut self, t: T) -> R<bool> {
        if self.tok.t == t {
            self.bump()?;
            Ok(true)
        } else {
            Ok(false)
        }
    }

    #[inline]
    pub fn expect(&mut self, t: T) -> R<()> {
        if self.tok.t == t {
            self.bump()
        } else {
            self.unexpected()
        }
    }

    /// 次のトークンを先読みする（読み位置は進めない）
    pub fn peek(&mut self) -> R<Token> {
        let save = self.lx;
        let r = self.lx.next();
        self.lx = save;
        r
    }

    #[inline]
    pub fn text(&self, tok: &Token) -> &'a str {
        let src = self.src;
        &src[tok.start as usize..tok.end as usize]
    }

    /// エスケープのない識別子トークンが s と等しいか
    #[inline]
    pub fn is_ident(&self, s: &str) -> bool {
        self.tok.t == T::Ident && !self.tok.esc && self.tok.end - self.tok.start == s.len() as u32 && self.text(&self.tok) == s
    }

    pub fn tok_is_ident(&self, tok: &Token, s: &str) -> bool {
        tok.t == T::Ident && !tok.esc && self.text(tok) == s
    }

    pub fn consume_semi(&mut self) -> R<()> {
        match self.tok.t {
            T::Semi => self.bump(),
            T::RBrace | T::Eof => Ok(()),
            _ if self.tok.nl => Ok(()),
            _ => self.unexpected(),
        }
    }

    pub fn span_from(&self, start: u32) -> Span {
        Span { start, end: self.prev_end }
    }

    pub fn tok_span(&self) -> Span {
        Span { start: self.tok.start, end: self.tok.end }
    }

    // ---- 名前 ----

    /// 識別子・予約語・private 名のトークンの名前
    pub fn name_of(&self, tok: &Token) -> Name<'a> {
        let (a, b) = if tok.t == T::Private { (tok.start + 1, tok.end) } else { (tok.start, tok.end) };
        let s = &self.src[a as usize..b as usize];
        if tok.esc { Cow::Owned(lexer::cook_ident(s)) } else { Cow::Borrowed(s) }
    }

    pub fn intern_tok(&mut self, tok: &Token) -> u32 {
        let (a, b) = if tok.t == T::Private { (tok.start + 1, tok.end) } else { (tok.start, tok.end) };
        let src = self.src;
        let s = &src[a as usize..b as usize];
        if tok.esc { self.sc.intern_owned(&lexer::cook_ident(s)) } else { self.sc.intern_str(s) }
    }

    /// 識別子として使えるか（予約語・strict・yield・await）。binding は宣言する側
    pub fn check_id(&self, id: u32, binding: bool, span: Span) -> R<()> {
        if id >= SPECIAL_END {
            return Ok(());
        }
        match id {
            ARGUMENTS | EVAL => {
                if binding && self.f.strict {
                    return self.err("Unexpected eval or arguments in strict mode", span);
                }
            }
            YIELD => {
                if self.f.strict || self.f.yield_op {
                    return self.err("Unexpected 'yield'", span);
                }
            }
            AWAIT => {
                self.f.await_n.set(self.f.await_n.get() + 1);
                if self.f.await_op || self.f.module || self.f.no_await {
                    return self.err("Unexpected 'await'", span);
                }
            }
            _ => {
                if self.f.strict {
                    return self.err("Unexpected strict mode reserved word", span);
                }
            }
        }
        Ok(())
    }

    /// Ident トークンを識別子として使う前の検査（エスケープされた予約語）
    pub fn check_escaped(&self, tok: &Token) -> R<()> {
        if tok.esc && lexer::is_reserved_word(&lexer::cook_ident(self.text(tok))) {
            return self.err("Keyword must not contain escaped characters", Span { start: tok.start, end: tok.end });
        }
        Ok(())
    }

    /// 識別子の参照。検査し、参照を記録して名前を返す
    pub fn reference(&mut self, tok: &Token) -> R<Name<'a>> {
        if tok.esc {
            self.check_escaped(tok)?;
        }
        let id = self.intern_tok(tok);
        self.check_id(id, false, Span { start: tok.start, end: tok.end })?;
        if id == ARGUMENTS {
            self.mark_args();
        } else {
            self.sc.add_ref(id);
        }
        Ok(self.sc.name(id).clone())
    }

    // ---- 関数の状態 ----

    pub fn mark_this(&mut self) {
        self.f.uses_this = true;
        self.f.this_n += 1;
    }

    pub fn mark_args(&mut self) {
        self.f.uses_arguments = true;
        self.f.args_n += 1;
    }

    pub fn mark_eval(&mut self) {
        self.f.has_eval = true;
        self.f.eval_n += 1;
        self.mark_this();
        self.mark_args();
    }

    pub fn marks(&self) -> Marks {
        Marks {
            refs: self.sc.refs.len(),
            this_n: self.f.this_n,
            args_n: self.f.args_n,
            eval_n: self.f.eval_n,
            suspend_n: self.f.suspend_n,
            bound: self.bound.len(),
        }
    }

    /// keep は本体の文を残すか、start は関数の始まり
    pub fn begin_fn(&mut self, kind: FunctionKind, is_async: bool, is_gen: bool, marks: Option<Marks>, keep: bool, start: u32) -> Saved {
        let discard = core::mem::replace(&mut self.discard, !keep);
        let limited = keep && self.lazy && start != self.root_at;
        let big_from = core::mem::replace(&mut self.big_from, if limited { start } else { u32::MAX });
        let p = &self.f;
        let arrow = kind == FunctionKind::Arrow;
        let method = matches!(
            kind,
            FunctionKind::Method | FunctionKind::Getter | FunctionKind::Setter | FunctionKind::Constructor | FunctionKind::DerivedConstructor
        );
        let mut f = FnState {
            strict: p.strict,
            module: p.module,
            is_arrow: arrow,
            is_program: false,
            await_op: is_async,
            no_await: false,
            yield_op: is_gen,
            new_target: if arrow { p.new_target } else { true },
            super_prop: if arrow { p.super_prop } else { method },
            super_call: if arrow { p.super_call } else { kind == FunctionKind::DerivedConstructor },
            in_class: p.in_class,
            field_init: arrow && p.field_init,
            can_return: true,
            uses_this: false,
            uses_arguments: false,
            has_eval: false,
            this_n: 0,
            args_n: 0,
            await_n: core::cell::Cell::new(0),
            eval_n: 0,
            suspend_n: 0,
            in_params: false,
            param_outer: Vec::new(),
            fs: FnScope::default(),
            labels_start: self.labels.len(),
            loops: 0,
            breakables: 0,
            dup_param: false,
            name: None,
        };
        let refs_start = match marks {
            Some(m) => {
                f.uses_this = p.this_n != m.this_n;
                f.uses_arguments = p.args_n != m.args_n;
                f.has_eval = p.eval_n != m.eval_n;
                m.refs
            }
            None => self.sc.refs.len(),
        };
        let scope = self.sc.enter_scope(refs_start, true);
        f.fs = self.sc.fn_scope(&scope);
        Saved { f: core::mem::replace(&mut self.f, f), scope: core::mem::replace(&mut self.scope, scope), discard, big_from }
    }

    pub fn context(&self, named_expr: bool) -> Context {
        let f = &self.f;
        Context {
            strict: f.strict,
            module: f.module,
            new_target: f.new_target,
            super_property: f.super_prop,
            super_call: f.super_call,
            await_op: f.await_op,
            yield_op: f.yield_op,
            in_class: f.in_class,
            field_init: f.field_init,
            named_expr,
        }
    }

    pub fn end_fn(&mut self, saved: Saved, own_name: Option<u32>) -> Done<'a> {
        let mut free = self.sc.exit_function(&self.scope, &self.f.fs, own_name);
        let f = core::mem::replace(&mut self.f, saved.f);
        for id in f.param_outer {
            if Some(id) != own_name {
                self.sc.add_param_outer(id, &mut free);
            }
        }
        self.scope = saved.scope;
        self.labels.truncate(f.labels_start);
        if f.is_arrow {
            if f.uses_this {
                self.mark_this();
            }
            if f.uses_arguments {
                self.mark_args();
            }
        }
        if f.has_eval {
            self.f.has_eval = true;
            self.f.eval_n += 1;
        }
        let kept = !core::mem::replace(&mut self.discard, saved.discard);
        self.big_from = saved.big_from;
        Done { free, uses_this: f.uses_this, uses_arguments: f.uses_arguments, has_eval: f.has_eval, strict: f.strict, kept }
    }

    /// 文の並びに 1 つ足す。残さない関数の中では捨てる
    #[inline]
    pub fn push_stmt(&mut self, stmts: &mut Vec<Stmt<'a>>, s: Stmt<'a>) {
        crate::pulse::spend(&mut self.pulse, 8);
        if self.big_from != u32::MAX && self.prev_end.wrapping_sub(self.big_from) > BIG_BODY {
            self.discard = true;
        }
        if !self.discard {
            stmts.push(s);
        } else if !stmts.is_empty() {
            *stmts = Vec::new();
        }
    }

    // ---- ブロックスコープ ----

    pub fn push_scope(&mut self) -> Scope {
        let new = self.sc.enter_scope(self.sc.refs.len(), false);
        core::mem::replace(&mut self.scope, new)
    }

    pub fn pop_scope(&mut self, saved: Scope) {
        self.sc.exit_block(&self.scope);
        self.scope = saved;
    }

    fn redeclared<X>(&self, id: u32, span: Span) -> R<X> {
        self.err(&format!("Identifier '{}' has already been declared", self.sc.name(id)), span)
    }

    pub fn declare_lex(&mut self, id: u32, kind: u8, span: Span) -> R<()> {
        if !self.sc.declare_lex(id, kind, &self.scope, &self.f.fs, !self.f.strict) {
            return self.redeclared(id, span);
        }
        Ok(())
    }

    pub fn declare_var(&mut self, id: u32, kind: u8, span: Span) -> R<()> {
        match self.sc.declare_var(id, kind, &self.f.fs) {
            Ok(dup) => {
                if dup {
                    self.f.dup_param = true;
                }
                Ok(())
            }
            Err(()) => self.redeclared(id, span),
        }
    }

    /// 束縛パターンから集めた名前（bound[mark..]）を宣言して取り除く
    pub fn declare_bound(&mut self, mark: usize, how: Declare) -> R<()> {
        let mut i = mark;
        while i < self.bound.len() {
            let (id, span) = self.bound[i];
            i += 1;
            match how {
                Declare::Var => self.declare_var(id, VAR_VAR, span)?,
                Declare::Param => self.declare_var(id, VAR_PARAM, span)?,
                Declare::Let => {
                    if id == LET {
                        return self.err("let is disallowed as a lexically bound name", span);
                    }
                    self.declare_lex(id, LEX_LET, span)?
                }
                Declare::CatchSimple => self.declare_lex(id, LEX_CATCH_SIMPLE, span)?,
                Declare::CatchPattern => self.declare_lex(id, LEX_CATCH_PATTERN, span)?,
            }
        }
        self.bound.truncate(mark);
        Ok(())
    }

    /// スタックの位置を記録する（解析の入口で呼ぶ）
    #[inline(never)]
    pub fn set_stack_base(&mut self) {
        let x = 0u8;
        self.stack_base = &x as *const u8 as usize;
    }

    #[inline]
    pub fn enter_depth(&mut self) -> R<()> {
        self.depth += 1;
        let x = 0u8;
        let here = &x as *const u8 as usize;
        if self.depth > MAX_DEPTH || self.stack_base.abs_diff(here) > STACK_BUDGET {
            return self.err_tok("Nesting too deep");
        }
        Ok(())
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Declare {
    Var,
    Param,
    Let,
    CatchSimple,
    CatchPattern,
}

pub(crate) fn parse_program<'a>(src: &'a str, opts: Options) -> Result<Program<'a>, Error> {
    if src.len() >= u32::MAX as usize {
        return Err(Error { message: String::from("Source too large"), span: Span::default() });
    }
    let mut p = Parser::new(src, opts.module, opts.lazy);
    p.set_stack_base();
    p.tok = p.lx.next()?;
    let body = p.parse_body_stmts(T::Eof, true)?;
    if opts.module {
        p.check_exports()?;
    }
    let mut free = p.sc.exit_function(&p.scope, &p.f.fs, None);
    // プログラム直下の arguments はグローバルの参照（Program には uses_arguments がない）
    if p.f.uses_arguments {
        let id = p.sc.intern_str("arguments");
        if !p.sc.is_declared_top(id, &p.scope, &p.f.fs) {
            free.push(p.sc.name(id).clone());
        }
    }
    Ok(Program { body, module: opts.module, strict: p.f.strict, span: Span { start: 0, end: src.len() as u32 }, free })
}

/// 直接 eval のコードを読む（呼び出し元の文脈を引き継ぐ）
pub(crate) fn parse_eval<'a>(src: &'a str, ctx: Context, privates: &[&str]) -> Result<Program<'a>, Error> {
    if src.len() >= u32::MAX as usize {
        return Err(Error { message: String::from("Source too large"), span: Span::default() });
    }
    let mut p = Parser::new(src, false, true);
    p.f = FnState::from_context(ctx);
    p.f.is_program = true;
    p.f.fs = p.sc.fn_scope(&p.scope);
    p.set_stack_base();
    p.tok = p.lx.next()?;
    let body = p.parse_body_stmts(T::Eof, true)?;
    if p.f.field_init && p.f.uses_arguments && !p.f.has_eval {
        return p.err("'arguments' is not allowed in class field initializer", Span { start: 0, end: src.len() as u32 });
    }
    if let Some((_, span)) = p.free_privs.iter().find(|(n, _)| !privates.iter().any(|q| q.strip_prefix('#') == Some(&**n))) {
        return p.err("Private field must be declared in an enclosing class", *span);
    }
    let free = p.sc.exit_function(&p.scope, &p.f.fs, None);
    Ok(Program { body, module: false, strict: p.f.strict, span: Span { start: 0, end: src.len() as u32 }, free })
}

pub(crate) fn strip_types(src: &str, module: bool) -> Result<String, Error> {
    if src.len() >= u32::MAX as usize {
        return Err(Error { message: String::from("Source too large"), span: Span::default() });
    }
    let mut p = Parser::new(src, module, true);
    p.ts = true;
    p.set_stack_base();
    p.tok = p.lx.next()?;
    p.parse_body_stmts(T::Eof, true)?;
    let mut out = src.as_bytes().to_vec();
    for &(start, end) in &p.erased {
        for b in &mut out[start as usize..end as usize] {
            if !matches!(*b, b'\n' | b'\r') {
                *b = b' ';
            }
        }
    }
    // 消すのはトークンの並びなので、文字の途中で切れることはない
    Ok(String::from_utf8(out).unwrap_or_default())
}

/// stub の関数を読み直す準備をした Parser（tok は関数の最初のトークン）
pub(crate) fn reader<'a>(src: &'a str, stub: &Function<'_>) -> R<Parser<'a>> {
    let c = stub.context;
    let mut p = Parser::new(src, c.module, true);
    p.f = FnState::from_context(c);
    p.f.fs = p.sc.fn_scope(&p.scope);
    p.lx.pos = stub.span.start as usize;
    p.tok = p.lx.next()?;
    p.eager_at = p.tok.start;
    p.root_at = p.tok.start;
    Ok(p)
}

pub(crate) fn parse_function<'a>(src: &'a str, stub: &Function<'_>, lazy: bool) -> R<Function<'a>> {
    if src.len() >= u32::MAX as usize {
        return Err(Error { message: String::from("Source too large"), span: Span::default() });
    }
    let c = stub.context;
    let mut p = reader(src, stub)?;
    p.lazy = lazy;
    p.set_stack_base();
    let start = p.tok.start;
    let kind = stub.kind;
    if kind == FunctionKind::Arrow {
        return p.arrow_from_start(start, stub.is_async);
    }
    if kind == FunctionKind::Normal {
        return p.function_from_start(c.named_expr);
    }
    // メソッド類。= で始まればフィールドの初期値、{ で始まれば static ブロック
    match p.tok.t {
        T::Eq => p.field_init(),
        T::LBrace => p.static_block(),
        _ => p.method_from_start(stub.kind, stub.is_async, stub.is_generator),
    }
}
