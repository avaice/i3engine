//! 式の構文解析と、式からパターンへの変換

use crate::ast::*;
use crate::lexer::{self, T};
use crate::parser::*;
use alloc::borrow::Cow;
use alloc::boxed::Box;
use alloc::vec;
use alloc::vec::Vec;

fn bin_prec(t: T) -> u8 {
    match t {
        T::QQ | T::PipePipe => 1,
        T::AmpAmp => 2,
        T::Pipe => 3,
        T::Caret => 4,
        T::Amp => 5,
        T::EqEq | T::NotEq | T::EqEqEq | T::NotEqEq => 6,
        T::Lt | T::Gt | T::LtEq | T::GtEq | T::Instanceof | T::In => 7,
        T::Shl | T::Shr | T::UShr => 8,
        T::Plus | T::Minus => 9,
        T::Star | T::Slash | T::Percent => 10,
        T::StarStar => 11,
        _ => 0,
    }
}

fn binary_op(t: T) -> BinaryOp {
    match t {
        T::EqEq => BinaryOp::Eq,
        T::NotEq => BinaryOp::NotEq,
        T::EqEqEq => BinaryOp::StrictEq,
        T::NotEqEq => BinaryOp::StrictNotEq,
        T::Lt => BinaryOp::Lt,
        T::LtEq => BinaryOp::LtEq,
        T::Gt => BinaryOp::Gt,
        T::GtEq => BinaryOp::GtEq,
        T::Shl => BinaryOp::Shl,
        T::Shr => BinaryOp::Shr,
        T::UShr => BinaryOp::UShr,
        T::Plus => BinaryOp::Add,
        T::Minus => BinaryOp::Sub,
        T::Star => BinaryOp::Mul,
        T::Slash => BinaryOp::Div,
        T::Percent => BinaryOp::Mod,
        T::StarStar => BinaryOp::Exp,
        T::Pipe => BinaryOp::BitOr,
        T::Caret => BinaryOp::BitXor,
        T::Amp => BinaryOp::BitAnd,
        T::In => BinaryOp::In,
        _ => BinaryOp::Instanceof,
    }
}

fn assign_op(t: T) -> Option<AssignOp> {
    Some(match t {
        T::Eq => AssignOp::Assign,
        T::PlusEq => AssignOp::Binary(BinaryOp::Add),
        T::MinusEq => AssignOp::Binary(BinaryOp::Sub),
        T::StarEq => AssignOp::Binary(BinaryOp::Mul),
        T::SlashEq => AssignOp::Binary(BinaryOp::Div),
        T::PercentEq => AssignOp::Binary(BinaryOp::Mod),
        T::StarStarEq => AssignOp::Binary(BinaryOp::Exp),
        T::ShlEq => AssignOp::Binary(BinaryOp::Shl),
        T::ShrEq => AssignOp::Binary(BinaryOp::Shr),
        T::UShrEq => AssignOp::Binary(BinaryOp::UShr),
        T::AmpEq => AssignOp::Binary(BinaryOp::BitAnd),
        T::PipeEq => AssignOp::Binary(BinaryOp::BitOr),
        T::CaretEq => AssignOp::Binary(BinaryOp::BitXor),
        T::AmpAmpEq => AssignOp::Logical(LogicalOp::And),
        T::PipePipeEq => AssignOp::Logical(LogicalOp::Or),
        T::QQEq => AssignOp::Logical(LogicalOp::Nullish),
        _ => return None,
    })
}

/// 括弧なしのアロー関数（後ろに演算子や呼び出しを続けられない）
fn is_bare_arrow(e: &Expr<'_>, start: u32) -> bool {
    e.span.start == start && matches!(&e.kind, ExprKind::Function(f) if f.kind == FunctionKind::Arrow)
}

impl<'a> Parser<'a> {
    fn mk(&self, kind: ExprKind<'a>, start: u32) -> Expr<'a> {
        Expr { kind, span: Span { start, end: self.prev_end } }
    }

    pub fn parse_expression(&mut self, no_in: bool) -> R<Expr<'a>> {
        let start = self.tok.start;
        let first = self.parse_assign(no_in)?;
        if self.tok.t != T::Comma {
            return Ok(first);
        }
        let mut list = vec![first];
        while self.eat(T::Comma)? {
            list.push(self.parse_assign(no_in)?);
        }
        Ok(self.mk(ExprKind::Seq(list), start))
    }

    /// for の頭用。最初の式は `{a = 1}` を許したままにする（呼び出し側が cover_init を調べる）
    pub fn parse_expression_cover(&mut self, no_in: bool) -> R<Expr<'a>> {
        let start = self.tok.start;
        let first = self.parse_assign_inner(no_in, true)?;
        if self.tok.t != T::Comma {
            return Ok(first);
        }
        if self.cover_init != 0 {
            return self.err_tok("Invalid shorthand property initializer");
        }
        let mut list = vec![first];
        while self.eat(T::Comma)? {
            list.push(self.parse_assign(no_in)?);
        }
        Ok(self.mk(ExprKind::Seq(list), start))
    }

    pub fn parse_assign(&mut self, no_in: bool) -> R<Expr<'a>> {
        let saved = core::mem::replace(&mut self.cover_init, 0);
        let e = self.parse_assign_inner(no_in, false)?;
        self.cover_init = saved;
        Ok(e)
    }

    pub fn parse_assign_inner(&mut self, no_in: bool, allow_cover: bool) -> R<Expr<'a>> {
        self.enter_depth()?;
        let r = self.assign_core(no_in, allow_cover);
        self.depth -= 1;
        r
    }

    fn assign_core(&mut self, no_in: bool, allow_cover: bool) -> R<Expr<'a>> {
        let start = self.tok.start;
        self.assign_start = start;
        let ts_item = core::mem::replace(&mut self.ts_item, u32::MAX) == start;
        if self.f.yield_op && self.tok.t == T::Ident && self.is_ident("yield") {
            return self.parse_yield(no_in);
        }
        let before = self.cover_init;
        let left = self.parse_conditional(no_in)?;
        // (a: T, { b }: U = v) => ...
        if ts_item && matches!(left.kind, ExprKind::Ident(_) | ExprKind::Array(_) | ExprKind::Object(_)) {
            self.ts_annotation()?;
        }
        let Some(op) = assign_op(self.tok.t) else {
            if !allow_cover && self.cover_init != 0 {
                return self.err_tok("Invalid shorthand property initializer");
            }
            return Ok(left);
        };
        let target = if op == AssignOp::Assign {
            if matches!(left.kind, ExprKind::Array(_) | ExprKind::Object(_)) {
                self.cover_init = before;
            } else if !allow_cover && self.cover_init != 0 {
                return self.err_tok("Invalid shorthand property initializer");
            }
            if matches!(left.kind, ExprKind::Call { optional: false, .. }) && !self.f.strict {
                self.simple_target(left, true)?
            } else {
                let parenthesized = matches!(left.kind, ExprKind::Ident(_)) && left.span.start != start;
                let p = self.expr_to_pattern(left, false)?;
                match p.kind {
                    // `(a) = function(){}` は関数に名前を付けない
                    PatternKind::Ident(n) if parenthesized => {
                        let span = p.span;
                        Pattern { kind: PatternKind::Expr(Box::new(Expr { kind: ExprKind::Ident(n), span })), span }
                    }
                    kind => Pattern { kind, span: p.span },
                }
            }
        } else {
            self.simple_target(left, !matches!(op, AssignOp::Logical(_)))?
        };
        self.bump()?;
        let value = self.parse_assign(no_in)?;
        Ok(self.mk(ExprKind::Assign { op, target: Box::new(target), value: Box::new(value) }, start))
    }

    #[inline(never)]
    fn parse_yield(&mut self, no_in: bool) -> R<Expr<'a>> {
        let start = self.tok.start;
        if self.f.in_params {
            return self.err_tok("Yield expression not allowed in formal parameter");
        }
        self.f.suspend_n += 1;
        self.bump()?;
        let mut delegate = false;
        let arg = if self.tok.nl || matches!(self.tok.t, T::RParen | T::RBracket | T::RBrace | T::Comma | T::Semi | T::Colon | T::Eof | T::In)
        {
            None
        } else {
            if self.tok.t == T::Star {
                delegate = true;
                self.bump()?;
            }
            Some(Box::new(self.parse_assign(no_in)?))
        };
        Ok(self.mk(ExprKind::Yield { arg, delegate }, start))
    }

    fn parse_conditional(&mut self, no_in: bool) -> R<Expr<'a>> {
        let start = self.tok.start;
        let test = self.parse_binary(0, no_in)?;
        // (a?: T, b?) => ...
        if self.ts && self.tok.t == T::Question && matches!(self.peek()?.t, T::Colon | T::Comma | T::RParen) {
            let at = self.tok.start;
            self.bump()?;
            self.erase(at);
            return Ok(test);
        }
        if self.tok.t != T::Question || is_bare_arrow(&test, start) {
            return Ok(test);
        }
        self.bump()?;
        let then = self.parse_assign(false)?;
        self.expect(T::Colon)?;
        let otherwise = self.parse_assign(no_in)?;
        Ok(self.mk(ExprKind::Cond { test: Box::new(test), then: Box::new(then), otherwise: Box::new(otherwise) }, start))
    }

    fn parse_binary(&mut self, min: u8, no_in: bool) -> R<Expr<'a>> {
        let start = self.tok.start;
        let mut left = if self.tok.t == T::Private { self.parse_private_in(min, no_in)? } else { self.parse_unary()? };
        if is_bare_arrow(&left, start) {
            return Ok(left);
        }
        loop {
            if self.ts && self.tok.t == T::Ident && !self.tok.nl && (self.is_ident("as") || self.is_ident("satisfies")) {
                let at = self.tok.start;
                self.bump()?;
                self.ts_type()?;
                self.erase(at);
                continue;
            }
            let t = self.tok.t;
            let prec = bin_prec(t);
            if prec <= min || (no_in && t == T::In) {
                break;
            }
            if t == T::StarStar && matches!(left.kind, ExprKind::Unary { .. } | ExprKind::Await(_)) && left.span.start == start {
                return self.err_tok("Unary operator used immediately before exponentiation expression");
            }
            self.bump()?;
            let rstart = self.tok.start;
            // ** は右結合
            let right = self.parse_binary(if t == T::StarStar { prec - 1 } else { prec }, no_in)?;
            let kind = match t {
                T::QQ | T::PipePipe | T::AmpAmp => {
                    let op = match t {
                        T::QQ => LogicalOp::Nullish,
                        T::PipePipe => LogicalOp::Or,
                        _ => LogicalOp::And,
                    };
                    let mixes = |e: &Expr<'_>, s: u32| {
                        s == e.span.start
                            && match (&e.kind, op) {
                                (ExprKind::Logical { op: o, .. }, LogicalOp::Nullish) => *o != LogicalOp::Nullish,
                                (ExprKind::Logical { op: LogicalOp::Nullish, .. }, _) => true,
                                _ => false,
                            }
                    };
                    if mixes(&left, start) || mixes(&right, rstart) {
                        return self.err("Cannot mix ?? with || or && without parentheses", right.span);
                    }
                    ExprKind::Logical { op, left: Box::new(left), right: Box::new(right) }
                }
                _ => ExprKind::Binary { op: binary_op(t), left: Box::new(left), right: Box::new(right) },
            };
            left = self.mk(kind, start);
        }
        Ok(left)
    }

    /// `#x in obj`
    #[inline(never)]
    fn parse_private_in(&mut self, min: u8, no_in: bool) -> R<Expr<'a>> {
        let tok = self.tok;
        let span = self.tok_span();
        if min >= 7 {
            return self.unexpected();
        }
        let name = self.name_of(&tok);
        self.bump()?;
        if self.tok.t != T::In || no_in {
            return self.unexpected();
        }
        self.use_private(name.clone(), span)?;
        self.bump()?;
        let right = self.parse_binary(7, no_in)?;
        Ok(self.mk(ExprKind::PrivateIn { name, right: Box::new(right) }, tok.start))
    }

    fn parse_unary(&mut self) -> R<Expr<'a>> {
        let start = self.tok.start;
        let op = match self.tok.t {
            T::Bang => UnaryOp::Not,
            T::Tilde => UnaryOp::BitNot,
            T::Plus => UnaryOp::Plus,
            T::Minus => UnaryOp::Minus,
            T::Typeof => UnaryOp::Typeof,
            T::Void => UnaryOp::Void,
            T::Delete => UnaryOp::Delete,
            T::PlusPlus | T::MinusMinus => {
                let op = if self.tok.t == T::PlusPlus { UpdateOp::Inc } else { UpdateOp::Dec };
                self.bump()?;
                self.enter_depth()?;
                let arg = self.parse_unary();
                self.depth -= 1;
                let arg = arg?;
                self.check_update_target(&arg)?;
                return Ok(self.mk(ExprKind::Update { op, prefix: true, target: Box::new(arg) }, start));
            }
            T::Ident if self.f.await_op && self.is_ident("await") => {
                if self.f.in_params {
                    return self.err_tok("Illegal await-expression in formal parameters of async function");
                }
                self.f.suspend_n += 1;
                self.bump()?;
                self.enter_depth()?;
                let arg = self.parse_unary();
                self.depth -= 1;
                return Ok(self.mk(ExprKind::Await(Box::new(arg?)), start));
            }
            _ => return self.parse_postfix(),
        };
        self.bump()?;
        self.enter_depth()?;
        let arg = self.parse_unary();
        self.depth -= 1;
        let arg = arg?;
        if op == UnaryOp::Delete {
            if self.f.strict && matches!(arg.kind, ExprKind::Ident(_)) {
                return self.err("Delete of an unqualified identifier in strict mode", arg.span);
            }
            let inner = match &arg.kind {
                ExprKind::OptionalChain(e) => &**e,
                _ => &arg,
            };
            if matches!(&inner.kind, ExprKind::Member { prop: MemberProp::Private(_), .. }) {
                return self.err("Private fields can not be deleted", arg.span);
            }
        }
        Ok(self.mk(ExprKind::Unary { op, arg: Box::new(arg) }, start))
    }

    fn check_update_target(&self, e: &Expr<'_>) -> R<()> {
        match &e.kind {
            ExprKind::Ident(n) => {
                if self.f.strict && (n == "eval" || n == "arguments") {
                    return self.err("Unexpected eval or arguments in strict mode", e.span);
                }
                Ok(())
            }
            ExprKind::Member { optional: false, .. } => Ok(()),
            // 関数呼び出しは非 strict なら実行時の ReferenceError（web-compat）
            ExprKind::Call { optional: false, .. } if !self.f.strict => Ok(()),
            _ => self.err("Invalid left-hand side expression in update operation", e.span),
        }
    }

    fn parse_postfix(&mut self) -> R<Expr<'a>> {
        let start = self.tok.start;
        let e = self.parse_lhs()?;
        if matches!(self.tok.t, T::PlusPlus | T::MinusMinus) && !self.tok.nl && !is_bare_arrow(&e, start) {
            let op = if self.tok.t == T::PlusPlus { UpdateOp::Inc } else { UpdateOp::Dec };
            self.check_update_target(&e)?;
            self.bump()?;
            return Ok(self.mk(ExprKind::Update { op, prefix: false, target: Box::new(e) }, start));
        }
        Ok(e)
    }

    pub fn parse_lhs(&mut self) -> R<Expr<'a>> {
        let start = self.tok.start;
        let e = match self.tok.t {
            T::New => self.parse_new()?,
            T::Super => self.parse_super()?,
            T::Import => self.parse_import_expr()?,
            _ => self.parse_primary()?,
        };
        if is_bare_arrow(&e, start) {
            return Ok(e);
        }
        self.parse_chain(e, start, false)
    }

    fn member_name(&mut self) -> R<MemberProp<'a>> {
        let tok = self.tok;
        match tok.t {
            T::Ident => {
                let n = self.name_of(&tok);
                self.bump()?;
                Ok(MemberProp::Name(n))
            }
            T::Private => {
                let n = self.name_of(&tok);
                self.use_private(n.clone(), Span { start: tok.start, end: tok.end })?;
                self.bump()?;
                Ok(MemberProp::Private(n))
            }
            t if t.is_keyword() => {
                let n = self.name_of(&tok);
                self.bump()?;
                Ok(MemberProp::Name(n))
            }
            _ => self.unexpected(),
        }
    }

    /// `@a.b.#c` `@a.b(x)` `@(x)` の並び。tok は最初の `@`
    #[inline(never)]
    pub fn parse_decorators(&mut self) -> R<Vec<Expr<'a>>> {
        let mut list = Vec::new();
        while self.tok.t == T::At {
            self.bump()?;
            let start = self.tok.start;
            if self.tok.t == T::LParen {
                let saved = core::mem::replace(&mut self.assign_start, u32::MAX);
                let e = self.parse_paren();
                self.assign_start = saved;
                list.push(e?);
                continue;
            }
            if self.tok.t != T::Ident {
                return self.unexpected();
            }
            let mut e = self.parse_primary()?;
            while self.tok.t == T::Dot {
                self.bump()?;
                let prop = self.member_name()?;
                e = self.mk(ExprKind::Member { object: Box::new(e), prop, optional: false }, start);
            }
            if self.tok.t == T::LParen {
                let args = self.parse_arguments(false)?;
                e = self.mk(ExprKind::Call { callee: Box::new(e), args, optional: false }, start);
            }
            list.push(e);
        }
        Ok(list)
    }

    /// 呼び出し・メンバー参照・タグ付きテンプレート・optional chaining の並び
    fn parse_chain(&mut self, mut e: Expr<'a>, start: u32, no_call: bool) -> R<Expr<'a>> {
        let mut in_chain = false;
        loop {
            match self.tok.t {
                T::Dot => {
                    self.bump()?;
                    if self.tok.t == T::Private && matches!(e.kind, ExprKind::Super) {
                        return self.err_tok("Unexpected private field");
                    }
                    let prop = self.member_name()?;
                    e = self.mk(ExprKind::Member { object: Box::new(e), prop, optional: false }, start);
                }
                T::LBracket => {
                    self.bump()?;
                    let idx = self.parse_expression(false)?;
                    self.expect(T::RBracket)?;
                    e = self.mk(ExprKind::Member { object: Box::new(e), prop: MemberProp::Computed(Box::new(idx)), optional: false }, start);
                }
                T::LParen if !no_call => {
                    let is_async = !in_chain
                        && start == self.assign_start
                        && !self.tok.nl
                        && matches!(&e.kind, ExprKind::Ident(n) if n == "async")
                        && e.span.end - e.span.start == 5
                        && self.src.as_bytes()[e.span.start as usize] == b'a';
                    if is_async {
                        let mut marks = self.marks();
                        let eager = self.eager_at;
                        let outer = core::mem::replace(&mut self.cover_init, 0);
                        let awaits = self.f.await_n.get();
                        let args = self.parse_arguments(true)?;
                        let trail_rest = self.trail_rest;
                        self.ts_arrow_return();
                        if self.tok.t == T::Arrow && !self.tok.nl {
                            if self.f.await_n.get() != awaits {
                                return self.err_tok("Unexpected 'await' in async arrow function parameters");
                            }
                            if trail_rest {
                                return self.err_tok("Rest parameter must be last formal parameter");
                            }
                            self.cover_init = outer;
                            // `async` は変数の参照ではなかった
                            let aid = self.sc.intern_str("async");
                            if marks.refs > 0 && self.sc.refs[marks.refs - 1] == aid {
                                self.sc.refs.remove(marks.refs - 1);
                                marks.refs -= 1;
                            }
                            let mut items = Vec::new();
                            let mut rest = None;
                            let n = args.len();
                            for (i, a) in args.into_iter().enumerate() {
                                match a {
                                    Element::Expr(x) => items.push(x),
                                    Element::Spread(x) => {
                                        if i + 1 != n {
                                            return self.err("Rest parameter must be last formal parameter", x.span);
                                        }
                                        let p = self.expr_to_pattern(x, false)?;
                                        self.bind_pattern(&p)?;
                                        rest = Some(p);
                                    }
                                }
                            }
                            return self.arrow_from_cover(start, items, rest, marks, true, eager);
                        }
                        if self.cover_init != 0 {
                            return self.err_tok("Invalid shorthand property initializer");
                        }
                        self.cover_init = outer;
                        e = self.mk(ExprKind::Call { callee: Box::new(e), args, optional: false }, start);
                        continue;
                    }
                    let args = self.parse_arguments(false)?;
                    if !in_chain && matches!(&e.kind, ExprKind::Ident(n) if n == "eval") {
                        self.mark_eval();
                    }
                    e = self.mk(ExprKind::Call { callee: Box::new(e), args, optional: false }, start);
                }
                // x!
                T::Bang if self.ts && !self.tok.nl => {
                    let at = self.tok.start;
                    self.bump()?;
                    self.erase(at);
                }
                // f<T>(x)
                T::Lt if self.ts => {
                    if !self.ts_call_args() {
                        break;
                    }
                }
                T::Template | T::TemplateHead => {
                    if in_chain {
                        return self.err_tok("Invalid tagged template on optional chain");
                    }
                    let quasi = self.parse_template(true)?;
                    e = self.mk(ExprKind::TaggedTemplate { tag: Box::new(e), quasi }, start);
                }
                T::QDot if !no_call => {
                    in_chain = true;
                    self.bump()?;
                    match self.tok.t {
                        T::LParen => {
                            let args = self.parse_arguments(false)?;
                            e = self.mk(ExprKind::Call { callee: Box::new(e), args, optional: true }, start);
                        }
                        T::LBracket => {
                            self.bump()?;
                            let idx = self.parse_expression(false)?;
                            self.expect(T::RBracket)?;
                            e = self.mk(
                                ExprKind::Member { object: Box::new(e), prop: MemberProp::Computed(Box::new(idx)), optional: true },
                                start,
                            );
                        }
                        T::Template | T::TemplateHead => return self.err_tok("Invalid tagged template on optional chain"),
                        _ => {
                            let prop = self.member_name()?;
                            e = self.mk(ExprKind::Member { object: Box::new(e), prop, optional: true }, start);
                        }
                    }
                }
                _ => break,
            }
        }
        if in_chain {
            e = self.mk(ExprKind::OptionalChain(Box::new(e)), start);
        }
        Ok(e)
    }

    /// `(` から `)` まで。cover のときは `{a = 1}` を許したままにする
    #[inline(never)]
    fn parse_arguments(&mut self, cover: bool) -> R<Vec<Element<'a>>> {
        self.bump()?;
        let mut args = Vec::new();
        let mut trail = false;
        while self.tok.t != T::RParen {
            trail = false;
            if cover && self.ts {
                self.ts_item = if self.tok.t == T::Ellipsis { self.peek()?.start } else { self.tok.start };
            }
            if self.tok.t == T::Ellipsis {
                self.bump()?;
                let e = if cover { self.parse_assign_inner(false, true)? } else { self.parse_assign(false)? };
                args.push(Element::Spread(e));
            } else {
                let e = if cover { self.parse_assign_inner(false, true)? } else { self.parse_assign(false)? };
                args.push(Element::Expr(e));
            }
            if self.tok.t != T::RParen {
                self.expect(T::Comma)?;
                trail = self.tok.t == T::RParen && matches!(args.last(), Some(Element::Spread(_)));
            }
        }
        self.bump()?;
        self.trail_rest = trail;
        Ok(args)
    }

    #[inline(never)]
    fn parse_new(&mut self) -> R<Expr<'a>> {
        let start = self.tok.start;
        self.bump()?;
        if self.tok.t == T::Dot {
            self.bump()?;
            if !self.is_ident("target") {
                return self.unexpected();
            }
            if !self.f.new_target {
                return self.err_tok("new.target expression is not allowed here");
            }
            self.bump()?;
            self.mark_this();
            return Ok(self.mk(ExprKind::NewTarget, start));
        }
        let cstart = self.tok.start;
        self.enter_depth()?;
        let callee0 = match self.tok.t {
            T::New => self.parse_new(),
            T::Super => match self.peek()?.t {
                T::Dot | T::LBracket => self.parse_super(),
                _ => self.err_tok("'super' keyword unexpected here"),
            },
            T::Import => {
                // `new import.meta` は書ける。import(...) と import.source/defer(...) は new にできない
                if self.peek()?.t != T::Dot {
                    return self.err_tok("Cannot use new with import");
                }
                let e = self.parse_import_expr()?;
                if !matches!(e.kind, ExprKind::ImportMeta) {
                    return self.err_tok("Cannot use new with import");
                }
                Ok(e)
            }
            _ => self.parse_primary(),
        };
        let callee0 = callee0?;
        let callee = self.parse_chain(callee0, cstart, true);
        self.depth -= 1;
        let callee = callee?;
        if self.tok.t == T::QDot {
            return self.err_tok("Invalid optional chain from new expression");
        }
        let args = if self.tok.t == T::LParen { self.parse_arguments(false)? } else { Vec::new() };
        Ok(self.mk(ExprKind::New { callee: Box::new(callee), args }, start))
    }

    #[inline(never)]
    fn parse_super(&mut self) -> R<Expr<'a>> {
        let start = self.tok.start;
        let ok = match self.peek()?.t {
            T::LParen => self.f.super_call,
            T::Dot | T::LBracket => self.f.super_prop,
            _ => false,
        };
        if !ok {
            return self.err_tok("'super' keyword unexpected here");
        }
        self.bump()?;
        self.mark_this();
        Ok(self.mk(ExprKind::Super, start))
    }

    #[inline(never)]
    fn parse_import_expr(&mut self) -> R<Expr<'a>> {
        let start = self.tok.start;
        self.bump()?;
        match self.tok.t {
            T::Dot => {
                self.bump()?;
                if self.is_ident("meta") && self.f.module {
                    self.bump()?;
                    return Ok(self.mk(ExprKind::ImportMeta, start));
                }
                let phase = if self.is_ident("source") {
                    1
                } else if self.is_ident("defer") {
                    2
                } else {
                    return self.unexpected();
                };
                self.bump()?;
                if self.tok.t != T::LParen {
                    return self.unexpected();
                }
                self.parse_import_call(start, phase)
            }
            T::LParen => self.parse_import_call(start, 0),
            _ => self.unexpected(),
        }
    }

    /// `import(...)`・`import.source(...)`・`import.defer(...)`。現在のトークンは `(`
    fn parse_import_call(&mut self, start: u32, phase: u8) -> R<Expr<'a>> {
        self.bump()?;
        let source = Box::new(self.parse_assign(false)?);
        let mut options = None;
        if self.eat(T::Comma)? && self.tok.t != T::RParen {
            options = Some(Box::new(self.parse_assign(false)?));
            self.eat(T::Comma)?;
        }
        self.expect(T::RParen)?;
        Ok(self.mk(ExprKind::Import { source, options, phase }, start))
    }

    fn parse_primary(&mut self) -> R<Expr<'a>> {
        let tok = self.tok;
        let start = tok.start;
        match tok.t {
            T::Ident => self.primary_ident(),
            T::Num => {
                if tok.octal && self.f.strict {
                    return self.err_tok("Octal literals are not allowed in strict mode");
                }
                self.bump()?;
                Ok(self.mk(ExprKind::Num(tok.num), start))
            }
            T::Str => {
                let s = self.string_value(&tok)?;
                self.bump()?;
                Ok(self.mk(ExprKind::Str(s), start))
            }
            T::BigInt => {
                let d = lexer::bigint_decimal(&self.text(&tok)[..(tok.end - tok.start) as usize - 1]);
                self.bump()?;
                Ok(self.mk(ExprKind::BigInt(d), start))
            }
            T::Template | T::TemplateHead => {
                let t = self.parse_template(false)?;
                Ok(self.mk(ExprKind::Template(t), start))
            }
            T::This => {
                self.bump()?;
                self.mark_this();
                Ok(self.mk(ExprKind::This, start))
            }
            T::Null => {
                self.bump()?;
                Ok(self.mk(ExprKind::Null, start))
            }
            T::True | T::False => {
                self.bump()?;
                Ok(self.mk(ExprKind::Bool(tok.t == T::True), start))
            }
            T::LParen => self.parse_paren(),
            T::LBracket => self.parse_array(),
            T::LBrace => self.parse_object(),
            T::Function => self.parse_function_expr(),
            T::Class => {
                let c = self.parse_class(false, true)?;
                Ok(self.mk(ExprKind::Class(Box::new(c)), start))
            }
            T::At => {
                self.pending_decs = self.parse_decorators()?;
                if self.tok.t != T::Class {
                    return self.unexpected();
                }
                let c = self.parse_class(false, true)?;
                Ok(self.mk(ExprKind::Class(Box::new(c)), start))
            }
            T::Slash | T::SlashEq => {
                self.lx.rescan_regex(&mut self.tok)?;
                let tok = self.tok;
                let src = self.src;
                let pattern = Cow::Borrowed(&src[start as usize + 1..tok.aux as usize]);
                let flags = Cow::Borrowed(&src[tok.aux as usize + 1..tok.end as usize]);
                let mut seen = 0u32;
                for c in flags.bytes() {
                    let bit = match c {
                        b'd' => 1,
                        b'g' => 2,
                        b'i' => 4,
                        b'm' => 8,
                        b's' => 16,
                        b'u' => 32,
                        b'v' => 64,
                        b'y' => 128,
                        _ => 0,
                    };
                    if bit == 0 || seen & bit != 0 || (bit | seen) & 96 == 96 {
                        return self.err("Invalid regular expression flags", Span { start: tok.aux, end: tok.end });
                    }
                    seen |= bit;
                }
                self.bump()?;
                Ok(self.mk(ExprKind::Regex { pattern, flags }, start))
            }
            _ => self.unexpected(),
        }
    }

    #[inline(never)]
    fn primary_ident(&mut self) -> R<Expr<'a>> {
        let tok = self.tok;
        let start = tok.start;
        let at_assign_start = start == self.assign_start;
        if tok.end - tok.start == 5 && !tok.esc && self.text(&tok) == "async" {
            let next = self.peek()?;
            if next.t == T::Function && !next.nl {
                return self.parse_function_expr();
            }
            if next.t == T::Ident
                && !next.nl
                && at_assign_start
                && !(start == self.for_head && self.tok_is_ident(&next, "of"))
            {
                // async x => ...
                let marks = self.marks();
                self.bump()?;
                let ptok = self.tok;
                self.check_escaped(&ptok)?;
                let id = self.intern_tok(&ptok);
                let span = self.tok_span();
                self.check_id(id, true, span)?;
                let name = self.sc.name(id).clone();
                self.bump()?;
                if self.tok.t != T::Arrow || self.tok.nl {
                    return self.unexpected();
                }
                return self.arrow_from_ident(start, Ident { name, span }, id, marks, true);
            }
        }
        let refs_before = self.sc.refs.len();
        let name = self.reference(&tok)?;
        self.bump()?;
        if self.tok.t == T::Arrow && !self.tok.nl && at_assign_start {
            self.sc.refs.truncate(refs_before);
            let mut marks = self.marks();
            marks.refs = refs_before;
            let id = self.sc.intern_name(&name);
            let span = Span { start, end: tok.end };
            self.check_id(id, true, span)?;
            return self.arrow_from_ident(start, Ident { name, span }, id, marks, false);
        }
        Ok(Expr { kind: ExprKind::Ident(name), span: Span { start, end: tok.end } })
    }

    /// `(` から。式、またはアロー関数の仮引数
    #[inline(never)]
    fn parse_paren(&mut self) -> R<Expr<'a>> {
        let start = self.tok.start;
        let arrow_ok = start == self.assign_start;
        let marks = self.marks();
        let prev_eager = self.eager_at;
        self.bump()?;
        self.eager_at = self.tok.start;
        let outer = core::mem::replace(&mut self.cover_init, 0);
        let mut items = Vec::new();
        let mut rest = None;
        let mut trailing = false;
        let mut paren_item = false;
        while self.tok.t != T::RParen {
            if self.tok.t == T::Ellipsis {
                self.bump()?;
                let p = self.parse_binding_target()?;
                self.ts_annotation()?;
                if self.tok.t != T::RParen {
                    return self.err_tok("Rest parameter must be last formal parameter");
                }
                rest = Some(p);
                break;
            }
            let istart = self.tok.start;
            if self.ts {
                self.ts_item = istart;
            }
            let item = self.parse_assign_inner(false, true)?;
            // 括弧で囲まれた項は、アロー関数の仮引数になれない
            paren_item |= item.span.start != istart;
            items.push(item);
            if self.tok.t == T::RParen {
                break;
            }
            self.expect(T::Comma)?;
            if self.tok.t == T::RParen {
                trailing = true;
            }
        }
        self.bump()?;
        if arrow_ok {
            self.ts_arrow_return();
        }
        if self.tok.t == T::Arrow && !self.tok.nl && arrow_ok {
            if paren_item {
                return self.err_tok("Invalid destructuring target in arrow function parameters");
            }
            self.cover_init = outer;
            return self.arrow_from_cover(start, items, rest, marks, false, prev_eager);
        }
        if items.is_empty() || rest.is_some() || trailing {
            return self.unexpected();
        }
        if self.cover_init != 0 {
            return self.err_tok("Invalid shorthand property initializer");
        }
        self.cover_init = outer;
        if items.len() == 1 {
            let e = items.pop().unwrap();
            if matches!(e.kind, ExprKind::Array(_) | ExprKind::Object(_) | ExprKind::Assign { .. }) {
                self.paren_pats.push((e.span.start, e.span.end));
            }
            return Ok(e);
        }
        let span = Span { start: items[0].span.start, end: items[items.len() - 1].span.end };
        Ok(Expr { kind: ExprKind::Seq(items), span })
    }

    #[inline(never)]
    fn parse_array(&mut self) -> R<Expr<'a>> {
        let start = self.tok.start;
        self.bump()?;
        let mut elems = Vec::new();
        while self.tok.t != T::RBracket {
            crate::pulse::spend(&mut self.pulse, 1);
            if self.tok.t == T::Comma {
                self.bump()?;
                elems.push(None);
                continue;
            }
            if self.tok.t == T::Ellipsis {
                self.bump()?;
                elems.push(Some(Element::Spread(self.parse_assign_inner(false, true)?)));
                if self.tok.t == T::Comma && self.peek()?.t == T::RBracket {
                    self.rest_commas.push(start);
                }
            } else {
                elems.push(Some(Element::Expr(self.parse_assign_inner(false, true)?)));
            }
            if self.tok.t != T::RBracket {
                self.expect(T::Comma)?;
            }
        }
        self.bump()?;
        Ok(self.mk(ExprKind::Array(elems), start))
    }

    #[inline(never)]
    fn parse_object(&mut self) -> R<Expr<'a>> {
        let start = self.tok.start;
        self.bump()?;
        let mut props = Vec::new();
        let mut protos = 0;
        while self.tok.t != T::RBrace {
            crate::pulse::spend(&mut self.pulse, 1);
            let p = self.parse_property()?;
            match &p {
                Property::Init { key: PropKey::Name(n) | PropKey::Str(Str::Utf8(n)), shorthand: false, .. } if n == "__proto__" => {
                    protos += 1;
                    // パターンになるなら重複してよい。cover_init と同じ扱い
                    if protos == 2 && self.cover_init == 0 {
                        self.cover_init = start + 1;
                    }
                }
                Property::Spread(_) => {
                    if self.tok.t == T::Comma && self.peek()?.t == T::RBrace {
                        self.rest_commas.push(start);
                    }
                }
                _ => {}
            }
            props.push(p);
            if self.tok.t != T::RBrace {
                self.expect(T::Comma)?;
            }
        }
        self.bump()?;
        Ok(self.mk(ExprKind::Object(props), start))
    }

    #[inline(never)]
    fn parse_property(&mut self) -> R<Property<'a>> {
        let pstart = self.tok.start;
        if self.tok.t == T::Ellipsis {
            self.bump()?;
            return Ok(Property::Spread(self.parse_assign_inner(false, true)?));
        }
        let mut is_async = false;
        let mut is_gen = false;
        let mut mkind = MethodKind::Method;
        let plain = |t: T| matches!(t, T::Comma | T::Colon | T::LParen | T::RBrace | T::Eq);
        if self.is_ident("async") {
            let next = self.peek()?;
            if !plain(next.t) && !next.nl {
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
            if !plain(next.t) {
                mkind = if self.is_ident("get") { MethodKind::Get } else { MethodKind::Set };
                self.bump()?;
            }
        }
        let key_tok = self.tok;
        let key = self.parse_prop_key(false)?;
        self.ts_type_params()?;
        if self.tok.t == T::LParen {
            let fkind = match mkind {
                MethodKind::Method => FunctionKind::Method,
                MethodKind::Get => FunctionKind::Getter,
                MethodKind::Set => FunctionKind::Setter,
            };
            let func = self.function_rest(pstart, fkind, is_async, is_gen, None, false)?;
            return Ok(Property::Method { key, kind: mkind, func: Box::new(func), span: self.span_from(pstart) });
        }
        if is_async || is_gen || mkind != MethodKind::Method {
            return self.unexpected();
        }
        if self.eat(T::Colon)? {
            let value = self.parse_assign_inner(false, true)?;
            return Ok(Property::Init { key, value, shorthand: false, span: self.span_from(pstart) });
        }
        // 省略形 `{ a }`、`{ a = 1 }`（後者は分割代入のときだけ正しい）
        if key_tok.t != T::Ident {
            return self.unexpected();
        }
        let name = {
            // key を読み終えているので、トークンを渡して参照を記録する
            self.reference(&key_tok)?
        };
        let kspan = Span { start: key_tok.start, end: key_tok.end };
        let mut value = Expr { kind: ExprKind::Ident(name.clone()), span: kspan };
        if self.tok.t == T::Eq {
            self.check_assign_ident(&name, kspan)?;
            if self.cover_init == 0 {
                self.cover_init = key_tok.start + 1;
            }
            self.bump()?;
            let d = self.parse_assign(false)?;
            let target = Pattern { kind: PatternKind::Ident(name), span: kspan };
            value = self.mk(ExprKind::Assign { op: AssignOp::Assign, target: Box::new(target), value: Box::new(d) }, key_tok.start);
        }
        Ok(Property::Init { key, value, shorthand: true, span: self.span_from(pstart) })
    }

    #[inline(never)]
    pub fn parse_template(&mut self, tagged: bool) -> R<Template<'a>> {
        let mut quasis = Vec::new();
        let mut exprs = Vec::new();
        loop {
            let tok = self.tok;
            let raw_end = if tok.t == T::Template { tok.end - 1 } else { tok.end - 2 };
            let src = self.src;
            let raw: &'a str = &src[tok.start as usize + 1..raw_end as usize];
            let cooked = if tok.octal { None } else { lexer::cook(raw, true) };
            let span = Span { start: tok.start + 1, end: raw_end };
            if cooked.is_none() && !tagged {
                return self.err("Invalid escape sequence in template", span);
            }
            quasis.push(TemplatePart { cooked, raw: lexer::raw_template(raw), span });
            self.bump()?;
            if tok.t == T::Template {
                break;
            }
            exprs.push(self.parse_expression(false)?);
            if self.tok.t != T::RBrace {
                return self.unexpected();
            }
            self.lx.rescan_template(&mut self.tok)?;
        }
        Ok(Template { quasis, exprs })
    }

    // ---- 式からパターンへ ----

    fn check_assign_ident(&self, n: &Name<'a>, span: Span) -> R<()> {
        if self.f.strict && (n == "eval" || n == "arguments") {
            return self.err("Unexpected eval or arguments in strict mode", span);
        }
        Ok(())
    }

    fn check_not_paren(&self, span: Span) -> R<()> {
        if self.paren_pats.iter().any(|&(s, e)| s == span.start && e == span.end) {
            return self.err("Invalid destructuring assignment target", span);
        }
        Ok(())
    }

    /// 複合代入の左辺（名前かメンバー）
    fn simple_target(&mut self, e: Expr<'a>, allow_call: bool) -> R<Pattern<'a>> {
        let span = e.span;
        match &e.kind {
            ExprKind::Ident(n) => {
                self.check_assign_ident(n, span)?;
                let ExprKind::Ident(n) = e.kind else { unreachable!() };
                Ok(Pattern { kind: PatternKind::Ident(n), span })
            }
            ExprKind::Member { optional: false, .. } => Ok(Pattern { kind: PatternKind::Expr(Box::new(e)), span }),
            ExprKind::Call { optional: false, .. } if allow_call && !self.f.strict => {
                Ok(Pattern { kind: PatternKind::Expr(Box::new(e)), span })
            }
            _ => self.err("Invalid left-hand side in assignment", span),
        }
    }

    pub fn expr_to_pattern_top(&mut self, e: Expr<'a>) -> R<Pattern<'a>> {
        if matches!(e.kind, ExprKind::Call { optional: false, .. }) && !self.f.strict {
            let span = e.span;
            return Ok(Pattern { kind: PatternKind::Expr(Box::new(e)), span });
        }
        self.expr_to_pattern(e, false)
    }

    /// 式（分割代入の左辺や仮引数として読んだもの）をパターンにする。allow_default は `a = 1` の形を許す
    pub fn expr_to_pattern(&mut self, e: Expr<'a>, allow_default: bool) -> R<Pattern<'a>> {
        let span = e.span;
        if matches!(e.kind, ExprKind::Member { optional: false, .. }) {
            return Ok(Pattern { kind: PatternKind::Expr(Box::new(e)), span });
        }
        let kind = match e.kind {
            ExprKind::Ident(n) => {
                self.check_assign_ident(&n, span)?;
                PatternKind::Ident(n)
            }
            ExprKind::Array(elems) => {
                self.check_not_paren(span)?;
                if self.rest_commas.contains(&span.start) {
                    return self.err("Rest element must be last element", span);
                }
                let n = elems.len();
                let mut out = Vec::with_capacity(n);
                let mut rest = None;
                for (i, el) in elems.into_iter().enumerate() {
                    match el {
                        None => out.push(None),
                        Some(Element::Expr(x)) => out.push(Some(self.expr_to_pattern(x, true)?)),
                        Some(Element::Spread(x)) => {
                            if i + 1 != n {
                                return self.err("Rest element must be last element", x.span);
                            }
                            rest = Some(Box::new(self.expr_to_pattern(x, false)?));
                        }
                    }
                }
                PatternKind::Array { elems: out, rest }
            }
            ExprKind::Object(props) => {
                self.check_not_paren(span)?;
                if self.rest_commas.contains(&span.start) {
                    return self.err("Rest element must be last element", span);
                }
                let n = props.len();
                let mut out = Vec::with_capacity(n);
                let mut rest = None;
                for (i, p) in props.into_iter().enumerate() {
                    match p {
                        Property::Init { key, value, shorthand, .. } => {
                            out.push(PatternProp { key, value: self.expr_to_pattern(value, true)?, shorthand });
                        }
                        Property::Spread(x) => {
                            if i + 1 != n {
                                return self.err("Rest element must be last element", x.span);
                            }
                            let p = self.expr_to_pattern(x, false)?;
                            if !matches!(p.kind, PatternKind::Ident(_) | PatternKind::Expr(_)) {
                                return self.err("`...` must be followed by an assignable reference in assignment contexts", p.span);
                            }
                            rest = Some(Box::new(p));
                        }
                        Property::Method { span, .. } => return self.err("Invalid destructuring assignment target", span),
                    }
                }
                PatternKind::Object { props: out, rest }
            }
            ExprKind::Assign { op: AssignOp::Assign, target, value } if allow_default => {
                self.check_not_paren(span)?;
                PatternKind::Default { target, value }
            }
            _ => return self.err("Invalid left-hand side in assignment", span),
        };
        Ok(Pattern { kind, span })
    }
}
