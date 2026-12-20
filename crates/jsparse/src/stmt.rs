//! 文とモジュールの構文解析

use crate::ast::*;
use crate::lexer::{self, T};
use crate::parser::*;
use crate::scope::*;
use alloc::borrow::Cow;
use alloc::boxed::Box;
use alloc::vec::Vec;

/// パターンの中の束縛名
pub(crate) fn collect_names<'a>(p: &Pattern<'a>, out: &mut Vec<(Name<'a>, Span)>) {
    match &p.kind {
        PatternKind::Ident(n) => out.push((n.clone(), p.span)),
        PatternKind::Expr(_) => {}
        PatternKind::Array { elems, rest } => {
            for e in elems.iter().flatten() {
                collect_names(e, out);
            }
            if let Some(r) = rest {
                collect_names(r, out);
            }
        }
        PatternKind::Object { props, rest } => {
            for pr in props {
                collect_names(&pr.value, out);
            }
            if let Some(r) = rest {
                collect_names(r, out);
            }
        }
        PatternKind::Default { target, .. } => collect_names(target, out),
    }
}

/// 本体の先頭の指令を読んでいる間の状態
pub(crate) struct Prologue {
    pub on: bool,
    pub octal: bool,
}

impl<'a> Parser<'a> {
    /// 関数の本体かプログラムの文の並び（end の手前まで）。先頭の指令（"use strict" など）を見分ける
    pub fn parse_body_stmts(&mut self, end: T, simple: bool) -> R<Vec<Stmt<'a>>> {
        let mut stmts = Vec::new();
        let mut pro = Prologue { on: true, octal: false };
        while self.tok.t != end {
            if self.tok.t == T::Eof {
                return self.unexpected();
            }
            let st = self.body_stmt(&mut pro, simple)?;
            self.push_stmt(&mut stmts, st);
        }
        Ok(stmts)
    }

    /// 本体の文を 1 つ読む
    pub fn body_stmt(&mut self, pro: &mut Prologue, simple: bool) -> R<Stmt<'a>> {
        if !pro.on {
            return self.parse_stmt(true);
        }
        if self.tok.t != T::Str {
            pro.on = false;
            return self.parse_stmt(true);
        }
        let (ts, te) = (self.tok.start, self.tok.end);
        let octal = self.tok.octal;
        let mut st = self.parse_stmt(true)?;
        let is_dir = matches!(&st.kind, StmtKind::Expr(e) if matches!(e.kind, ExprKind::Str(_)) && e.span.start == ts && e.span.end == te);
        if !is_dir {
            pro.on = false;
            return Ok(st);
        }
        pro.octal |= octal;
        if te - ts == 12 && &self.src[ts as usize + 1..te as usize - 1] == "use strict" {
            if pro.octal {
                return self.err("Octal escape sequences are not allowed in strict mode", Span { start: ts, end: te });
            }
            self.use_strict(simple, Span { start: ts, end: te })?;
        }
        if let StmtKind::Expr(Expr { kind: ExprKind::Str(s), .. }) = core::mem::replace(&mut st.kind, StmtKind::Empty) {
            st.kind = StmtKind::Directive(s);
        }
        Ok(st)
    }

    fn use_strict(&mut self, simple: bool, span: Span) -> R<()> {
        if !simple {
            return self.err("Illegal 'use strict' directive in function with non-simple parameter list", span);
        }
        if self.f.strict {
            return Ok(());
        }
        self.f.strict = true;
        if let Some((id, sp)) = self.f.name {
            self.check_id(id, true, sp)?;
        }
        for i in 0..self.sc.var_ids(&self.f.fs).len() {
            let id = self.sc.var_ids(&self.f.fs)[i];
            self.check_id(id, true, span)?;
        }
        if self.f.dup_param {
            return self.err("Duplicate parameter name not allowed in this context", span);
        }
        Ok(())
    }

    pub fn parse_stmt(&mut self, decl: bool) -> R<Stmt<'a>> {
        self.enter_depth()?;
        let r = self.parse_stmt_inner(decl);
        self.depth -= 1;
        r
    }

    fn parse_stmt_inner(&mut self, decl: bool) -> R<Stmt<'a>> {
        let start = self.tok.start;
        let run = core::mem::take(&mut self.label_run);
        let fn_ok = core::mem::take(&mut self.sub_fn_ok);
        if !self.paren_pats.is_empty() {
            self.paren_pats.clear();
        }
        if !self.rest_commas.is_empty() {
            self.rest_commas.clear();
        }
        if self.ts && decl && self.ts_decl()? {
            return Ok(Stmt { kind: StmtKind::Empty, span: self.span_from(start) });
        }
        let kind = match self.tok.t {
            T::LBrace => StmtKind::Block(self.parse_block()?),
            T::Semi => {
                self.bump()?;
                StmtKind::Empty
            }
            T::Var => {
                self.bump()?;
                let d = self.parse_var_decls(VarKind::Var, false, false)?;
                self.consume_semi()?;
                StmtKind::Var(d)
            }
            T::Const => {
                if !decl {
                    return self.err_tok("Lexical declaration cannot appear in a single-statement context");
                }
                self.bump()?;
                let d = self.parse_var_decls(VarKind::Const, false, false)?;
                self.consume_semi()?;
                StmtKind::Var(d)
            }
            T::Function => {
                if decl {
                    self.parse_function_decl(false, false)?
                } else {
                    // if の本体とラベルの本体だけ許される（sloppy のみ）。暗黙のブロックに入る
                    if self.f.strict || !fn_ok {
                        return self.err_tok("Function declaration is not allowed in a single-statement context");
                    }
                    if self.peek()?.t == T::Star {
                        return self.err_tok("Generators can only be declared at the top level or inside a block");
                    }
                    let saved = self.push_scope();
                    let k = self.parse_function_decl(false, false)?;
                    self.pop_scope(saved);
                    k
                }
            }
            T::Class => {
                if !decl {
                    return self.err_tok("Class declaration cannot appear in a single-statement context");
                }
                StmtKind::Class(Box::new(self.parse_class(true, false)?))
            }
            T::At => {
                if !decl {
                    return self.err_tok("Class declaration cannot appear in a single-statement context");
                }
                self.pending_decs = self.parse_decorators()?;
                match self.tok.t {
                    T::Class => StmtKind::Class(Box::new(self.parse_class(true, false)?)),
                    T::Export if self.f.module && self.f.is_program && self.scope.top => self.parse_export()?,
                    _ => return self.unexpected(),
                }
            }
            T::If => self.parse_if()?,
            T::For => self.parse_for(run)?,
            T::While => {
                self.bump()?;
                self.expect(T::LParen)?;
                let test = self.parse_expression(false)?;
                self.expect(T::RParen)?;
                let body = Box::new(self.parse_loop_body(run)?);
                StmtKind::While { test, body }
            }
            T::Do => {
                self.bump()?;
                let body = Box::new(self.parse_loop_body(run)?);
                if self.tok.t != T::While {
                    return self.unexpected();
                }
                self.bump()?;
                self.expect(T::LParen)?;
                let test = self.parse_expression(false)?;
                self.expect(T::RParen)?;
                // do-while の後のセミコロンは、改行がなくても省ける
                self.eat(T::Semi)?;
                StmtKind::DoWhile { body, test }
            }
            T::Return => {
                if !self.f.can_return {
                    return self.err_tok("Illegal return statement");
                }
                self.bump()?;
                let arg = if matches!(self.tok.t, T::Semi | T::RBrace | T::Eof) || self.tok.nl {
                    None
                } else {
                    Some(self.parse_expression(false)?)
                };
                self.consume_semi()?;
                StmtKind::Return(arg)
            }
            T::Break | T::Continue => self.parse_break_continue()?,
            T::Throw => {
                self.bump()?;
                if self.tok.nl {
                    return self.err_tok("Illegal newline after throw");
                }
                let e = self.parse_expression(false)?;
                self.consume_semi()?;
                StmtKind::Throw(e)
            }
            T::Try => self.parse_try()?,
            T::Switch => self.parse_switch()?,
            T::With => {
                if self.f.strict {
                    return self.err_tok("Strict mode code may not include a with statement");
                }
                self.bump()?;
                self.expect(T::LParen)?;
                let object = self.parse_expression(false)?;
                self.expect(T::RParen)?;
                // with の中の名前は実行時に決まるので、eval と同じに扱う
                self.f.has_eval = true;
                self.f.eval_n += 1;
                let body = Box::new(self.parse_stmt(false)?);
                StmtKind::With { object, body }
            }
            T::Debugger => {
                self.bump()?;
                self.consume_semi()?;
                StmtKind::Debugger
            }
            T::Import => {
                let next = self.peek()?;
                if matches!(next.t, T::LParen | T::Dot) {
                    self.parse_expr_stmt(start, run, decl || (run > 0 && fn_ok))?
                } else {
                    if !(decl && self.f.module && self.f.is_program && self.scope.top) {
                        return self.err_tok("Cannot use import statement outside a module");
                    }
                    self.parse_import()?
                }
            }
            T::Export => {
                if !(decl && self.f.module && self.f.is_program && self.scope.top) {
                    return self.err_tok("Unexpected token 'export'");
                }
                self.parse_export()?
            }
            T::Ident => {
                if decl {
                    if let Some(kind) = self.using_decl_start(false)? {
                        return self.parse_using_stmt(start, kind);
                    }
                }
                if self.is_ident("let") {
                    let next = self.peek()?;
                    let is_decl = match next.t {
                        T::LBracket => true,
                        T::LBrace => !next.nl || decl,
                        T::Ident => !next.nl || decl,
                        _ => next.t.is_keyword() && !next.nl && !matches!(next.t, T::In | T::Instanceof),
                    };
                    if is_decl {
                        if !decl {
                            return self.err_tok("Lexical declaration cannot appear in a single-statement context");
                        }
                        self.bump()?;
                        let d = self.parse_var_decls(VarKind::Let, false, false)?;
                        self.consume_semi()?;
                        return Ok(Stmt { kind: StmtKind::Var(d), span: self.span_from(start) });
                    }
                    self.parse_expr_stmt(start, run, decl || (run > 0 && fn_ok))?
                } else if self.is_ident("async") {
                    let next = self.peek()?;
                    if next.t == T::Function && !next.nl {
                        if !decl {
                            return self.err_tok("Async function declaration is not allowed here");
                        }
                        self.parse_function_decl(true, false)?
                    } else {
                        self.parse_expr_stmt(start, run, decl || (run > 0 && fn_ok))?
                    }
                } else {
                    self.parse_expr_stmt(start, run, decl || (run > 0 && fn_ok))?
                }
            }
            _ => self.parse_expr_stmt(start, run, decl || (run > 0 && fn_ok))?,
        };
        Ok(Stmt { kind, span: self.span_from(start) })
    }

    /// 文や for の頭で `using x` / `await using x` を見分ける（`using` の次が同じ行の識別子）
    fn using_decl_start(&mut self, in_for: bool) -> R<Option<VarKind>> {
        if self.is_ident("using") {
            let n = self.peek()?;
            if n.t != T::Ident || n.nl {
                return Ok(None);
            }
            if in_for && self.tok_is_ident(&n, "of") {
                // `for (using of = ...;;)` は宣言、それ以外の `using of` は識別子 using
                let save = self.lx;
                let _ = self.lx.next();
                let t2 = self.lx.next();
                self.lx = save;
                return Ok((t2?.t == T::Eq).then_some(VarKind::Using));
            }
            return Ok(Some(VarKind::Using));
        }
        if self.is_ident("await") && self.f.await_op {
            let save = self.lx;
            let t1 = self.lx.next();
            let t2 = self.lx.next();
            self.lx = save;
            let (t1, t2) = (t1?, t2?);
            if self.tok_is_ident(&t1, "using") && !t1.nl && t2.t == T::Ident && !t2.nl {
                return Ok(Some(VarKind::AwaitUsing));
            }
        }
        Ok(None)
    }

    /// `using x = ...;` と `await using x = ...;`
    fn parse_using_stmt(&mut self, start: u32, kind: VarKind) -> R<Stmt<'a>> {
        if self.f.is_program && self.scope.top && !self.f.module {
            return self.err_tok("using declarations cannot appear at the top level of a script");
        }
        if kind == VarKind::AwaitUsing {
            self.bump()?;
        }
        self.bump()?;
        let d = self.parse_var_decls(kind, false, false)?;
        self.consume_semi()?;
        Ok(Stmt { kind: StmtKind::Var(d), span: self.span_from(start) })
    }

    #[inline(never)]
    fn parse_expr_stmt(&mut self, start: u32, run: usize, decl: bool) -> R<StmtKind<'a>> {
        let refs_before = self.sc.refs.len();
        let is_ident = self.tok.t == T::Ident;
        let args_before = (self.f.uses_arguments, self.f.args_n);
        let e = self.parse_expression(false)?;
        if is_ident && self.tok.t == T::Colon && matches!(e.kind, ExprKind::Ident(_)) && e.span.start == start {
            // ラベル。名前は変数の参照ではない
            self.sc.refs.truncate(refs_before);
            (self.f.uses_arguments, self.f.args_n) = args_before;
            let ExprKind::Ident(name) = e.kind else { unreachable!() };
            let id = self.sc.intern_name(&name);
            let span = e.span;
            self.check_id(id, false, span)?;
            if self.labels[self.f.labels_start..].iter().any(|l| l.id == id) {
                return self.err("Label has already been declared", span);
            }
            self.bump()?;
            self.labels.push(Label { id, is_loop: false });
            self.label_run = run + 1;
            self.sub_fn_ok = decl;
            let body = self.parse_stmt(false);
            self.label_run = 0;
            self.labels.pop();
            return Ok(StmtKind::Labeled { label: Ident { name, span }, body: Box::new(body?) });
        }
        self.consume_semi()?;
        Ok(StmtKind::Expr(e))
    }

    pub fn parse_block(&mut self) -> R<Vec<Stmt<'a>>> {
        self.expect(T::LBrace)?;
        let saved = self.push_scope();
        let mut stmts = Vec::new();
        while self.tok.t != T::RBrace {
            if self.tok.t == T::Eof {
                return self.unexpected();
            }
            let st = self.parse_stmt(true)?;
            self.push_stmt(&mut stmts, st);
        }
        self.pop_scope(saved);
        self.bump()?;
        Ok(stmts)
    }

    #[inline(never)]
    fn parse_if(&mut self) -> R<StmtKind<'a>> {
        self.bump()?;
        self.expect(T::LParen)?;
        let test = self.parse_expression(false)?;
        self.expect(T::RParen)?;
        self.sub_fn_ok = true;
        let then = Box::new(self.parse_stmt(false)?);
        let otherwise = if self.eat(T::Else)? {
            self.sub_fn_ok = true;
            Some(Box::new(self.parse_stmt(false)?))
        } else {
            None
        };
        Ok(StmtKind::If { test, then, otherwise })
    }

    /// ループの本体。直前のラベル（run 個）をループのラベルにする
    fn parse_loop_body(&mut self, run: usize) -> R<Stmt<'a>> {
        let n = self.labels.len();
        for l in &mut self.labels[n - run..] {
            l.is_loop = true;
        }
        self.f.loops += 1;
        self.f.breakables += 1;
        let body = self.parse_stmt(false);
        // エラーで関数の途中から戻ってきたときは f が別のものなので、減らしすぎない
        self.f.loops = self.f.loops.saturating_sub(1);
        self.f.breakables = self.f.breakables.saturating_sub(1);
        body
    }

    #[inline(never)]
    fn parse_break_continue(&mut self) -> R<StmtKind<'a>> {
        let is_break = self.tok.t == T::Break;
        self.bump()?;
        let mut label = None;
        if self.tok.t == T::Ident && !self.tok.nl {
            let tok = self.tok;
            let name = self.name_of(&tok);
            let id = self.sc.intern_name(&name);
            let span = self.tok_span();
            match self.labels[self.f.labels_start..].iter().rev().find(|l| l.id == id) {
                None => return self.err("Undefined label", span),
                Some(l) => {
                    if !is_break && !l.is_loop {
                        return self.err("Illegal continue statement: label does not denote an iteration statement", span);
                    }
                }
            }
            self.bump()?;
            label = Some(Ident { name, span });
        } else if is_break && self.f.breakables == 0 {
            return self.err_tok("Illegal break statement");
        } else if !is_break && self.f.loops == 0 {
            return self.err_tok("Illegal continue statement");
        }
        self.consume_semi()?;
        Ok(if is_break { StmtKind::Break(label) } else { StmtKind::Continue(label) })
    }

    #[inline(never)]
    fn parse_try(&mut self) -> R<StmtKind<'a>> {
        self.bump()?;
        let block = self.parse_block()?;
        let (handler, finalizer) = self.parse_try_tail()?;
        Ok(StmtKind::Try { block, handler, finalizer })
    }

    /// try のブロックの後ろ（catch と finally）
    pub fn parse_try_tail(&mut self) -> R<(Option<Catch<'a>>, Option<Vec<Stmt<'a>>>)> {
        let mut handler = None;
        let mut finalizer = None;
        if self.tok.t == T::Catch {
            let cstart = self.tok.start;
            self.bump()?;
            let saved = self.push_scope();
            let mut param = None;
            if self.eat(T::LParen)? {
                let mark = self.bound.len();
                let p = self.parse_binding_target()?;
                self.ts_annotation()?;
                let simple = matches!(p.kind, PatternKind::Ident(_));
                self.declare_bound(mark, if simple { Declare::CatchSimple } else { Declare::CatchPattern })?;
                self.expect(T::RParen)?;
                param = Some(p);
            }
            // 本体は引数と同じスコープに入れる（引数と同じ名前の let は重複になる）
            self.expect(T::LBrace)?;
            let mut body = Vec::new();
            while self.tok.t != T::RBrace {
                if self.tok.t == T::Eof {
                    return self.unexpected();
                }
                let st = self.parse_stmt(true)?;
                self.push_stmt(&mut body, st);
            }
            self.pop_scope(saved);
            self.bump()?;
            handler = Some(Catch { param, body, span: self.span_from(cstart) });
        }
        if self.tok.t == T::Finally {
            self.bump()?;
            finalizer = Some(self.parse_block()?);
        }
        if handler.is_none() && finalizer.is_none() {
            return self.err_tok("Missing catch or finally after try");
        }
        Ok((handler, finalizer))
    }

    #[inline(never)]
    fn parse_switch(&mut self) -> R<StmtKind<'a>> {
        self.bump()?;
        self.expect(T::LParen)?;
        let discriminant = self.parse_expression(false)?;
        self.expect(T::RParen)?;
        self.expect(T::LBrace)?;
        let saved = self.push_scope();
        self.f.breakables += 1;
        let mut cases = Vec::new();
        let mut has_default = false;
        while self.tok.t != T::RBrace {
            let cstart = self.tok.start;
            let test = match self.tok.t {
                T::Case => {
                    self.bump()?;
                    Some(self.parse_expression(false)?)
                }
                T::Default => {
                    if has_default {
                        return self.err_tok("More than one default clause in switch statement");
                    }
                    has_default = true;
                    self.bump()?;
                    None
                }
                _ => return self.unexpected(),
            };
            self.expect(T::Colon)?;
            let mut body = Vec::new();
            while !matches!(self.tok.t, T::Case | T::Default | T::RBrace) {
                if self.tok.t == T::Eof {
                    return self.unexpected();
                }
                let st = self.parse_stmt(true)?;
                if matches!(&st.kind, StmtKind::Var(v) if matches!(v.kind, VarKind::Using | VarKind::AwaitUsing)) {
                    return self.err("using declarations cannot appear directly in a case clause", st.span);
                }
                self.push_stmt(&mut body, st);
            }
            cases.push(SwitchCase { test, body, span: self.span_from(cstart) });
        }
        self.f.breakables -= 1;
        self.pop_scope(saved);
        self.bump()?;
        Ok(StmtKind::Switch { discriminant, cases })
    }

    /// `var`/`let`/`const` の次から宣言の並びを読む。in_for は for の頭（初期値なしを許す）
    #[inline(never)]
    pub fn parse_var_decls(&mut self, kind: VarKind, no_in: bool, in_for: bool) -> R<VarDecl<'a>> {
        let mut decls = Vec::new();
        loop {
            let dstart = self.tok.start;
            let mark = self.bound.len();
            let target = self.parse_binding_target()?;
            self.ts_binding()?;
            self.declare_bound(mark, if kind == VarKind::Var { Declare::Var } else { Declare::Let })?;
            let using = matches!(kind, VarKind::Using | VarKind::AwaitUsing);
            if using && !matches!(target.kind, PatternKind::Ident(_)) {
                return self.err_tok("using declarations cannot have a destructuring pattern");
            }
            let init = if self.eat(T::Eq)? {
                Some(self.parse_assign(no_in)?)
            } else {
                if !in_for {
                    if kind == VarKind::Const || using {
                        return self.err_tok("Missing initializer in const declaration");
                    }
                    if !matches!(target.kind, PatternKind::Ident(_)) {
                        return self.err_tok("Missing initializer in destructuring declaration");
                    }
                }
                None
            };
            decls.push(Declarator { target, init, span: self.span_from(dstart) });
            if !self.eat(T::Comma)? {
                break;
            }
        }
        Ok(VarDecl { kind, decls })
    }

    #[inline(never)]
    fn parse_for(&mut self, run: usize) -> R<StmtKind<'a>> {
        self.bump()?;
        let mut is_await = false;
        if self.is_ident("await") {
            if !self.f.await_op {
                return self.unexpected();
            }
            is_await = true;
            self.bump()?;
        }
        self.expect(T::LParen)?;
        let saved = self.push_scope();
        let mut init: Option<ForInit<'a>> = None;
        let mut head: Option<ForHead<'a>> = None;
        let decl_kind = match self.tok.t {
            T::Var => Some(VarKind::Var),
            T::Const => Some(VarKind::Const),
            T::Ident if self.is_ident("let") => {
                let next = self.peek()?;
                if matches!(next.t, T::LBracket | T::LBrace | T::Ident) && !(next.t == T::Ident && self.tok_is_ident(&next, "of")) {
                    Some(VarKind::Let)
                } else {
                    None
                }
            }
            _ => self.using_decl_start(true)?,
        };
        if let Some(kind) = decl_kind {
            if kind == VarKind::AwaitUsing {
                self.bump()?;
            }
            self.bump()?;
            let d = self.parse_var_decls(kind, true, true)?;
            if self.tok.t == T::In && matches!(kind, VarKind::Using | VarKind::AwaitUsing) {
                return self.err_tok("using declarations are not allowed in for-in");
            }
            if (self.tok.t == T::In || self.is_ident("of")) && d.decls.len() == 1 {
                let dd = &d.decls[0];
                if dd.init.is_some() {
                    // sloppy の `for (var x = 1 in o)` だけ許す
                    let ok = self.tok.t == T::In && kind == VarKind::Var && !self.f.strict && matches!(dd.target.kind, PatternKind::Ident(_));
                    if !ok {
                        return self.err_tok("for-in/of loop variable declaration may not have an initializer");
                    }
                }
                head = Some(ForHead::Var(d));
            } else {
                for dd in &d.decls {
                    let using = matches!(kind, VarKind::Using | VarKind::AwaitUsing);
                    if dd.init.is_none() && (kind == VarKind::Const || using || !matches!(dd.target.kind, PatternKind::Ident(_))) {
                        return self.err_tok("Missing initializer in declaration");
                    }
                }
                init = Some(ForInit::Var(d));
            }
        } else if self.tok.t != T::Semi {
            let starts_let = self.is_ident("let");
            let starts_async = self.is_ident("async");
            let istart = self.tok.start;
            let saved_cover = core::mem::replace(&mut self.cover_init, 0);
            self.for_head = if is_await { istart } else { u32::MAX };
            let e = self.parse_expression_cover(true)?;
            if self.tok.t == T::In || self.is_ident("of") {
                let is_of = self.tok.t != T::In;
                if is_of && starts_let {
                    return self.err_tok("The left-hand side of a for-of loop may not be 'let'");
                }
                if is_of && starts_async && !is_await && e.span.end - istart == 5 {
                    return self.err_tok("The left-hand side of a for-of loop may not be 'async'");
                }
                self.cover_init = saved_cover;
                head = Some(ForHead::Pattern(self.expr_to_pattern_top(e)?));
            } else {
                if self.cover_init != 0 {
                    return self.err_tok("Invalid shorthand property initializer");
                }
                self.cover_init = saved_cover;
                init = Some(ForInit::Expr(e));
            }
        }
        let kind = if let Some(left) = head {
            let is_of = self.tok.t != T::In;
            self.bump()?;
            let right = if is_of { self.parse_assign(false)? } else { self.parse_expression(false)? };
            self.expect(T::RParen)?;
            let body = Box::new(self.parse_loop_body(run)?);
            if is_of {
                StmtKind::ForOf { left, right, body, is_await }
            } else {
                if is_await {
                    return self.err_tok("Unexpected token");
                }
                StmtKind::ForIn { left, right, body }
            }
        } else {
            if is_await {
                return self.unexpected();
            }
            self.expect(T::Semi)?;
            let test = if self.tok.t == T::Semi { None } else { Some(self.parse_expression(false)?) };
            self.expect(T::Semi)?;
            let update = if self.tok.t == T::RParen { None } else { Some(self.parse_expression(false)?) };
            self.expect(T::RParen)?;
            let body = Box::new(self.parse_loop_body(run)?);
            StmtKind::For { init, test, update, body }
        };
        self.pop_scope(saved);
        Ok(kind)
    }

    // ---- モジュール ----

    fn module_str(&mut self) -> R<Str<'a>> {
        if self.tok.t != T::Str {
            return self.unexpected();
        }
        let s = self.string_value(&self.tok.clone())?;
        self.bump()?;
        Ok(s)
    }

    /// import・export の名前（識別子、予約語、文字列）
    fn module_name(&mut self) -> R<Str<'a>> {
        match self.tok.t {
            T::Str => self.module_str(),
            T::Ident => {
                let n = self.name_of(&self.tok.clone());
                self.bump()?;
                Ok(Str::Utf8(n))
            }
            t if t.is_keyword() => {
                let n = self.name_of(&self.tok.clone());
                self.bump()?;
                Ok(Str::Utf8(n))
            }
            _ => self.unexpected(),
        }
    }

    fn parse_attributes(&mut self) -> R<Vec<(Str<'a>, Str<'a>)>> {
        let mut out = Vec::new();
        if self.tok.t == T::With || (self.is_ident("assert") && !self.tok.nl) {
            self.bump()?;
            self.expect(T::LBrace)?;
            while self.tok.t != T::RBrace {
                let kstart = self.tok.start;
                let k = self.module_name()?;
                if out.iter().any(|(o, _)| *o == k) {
                    return self.err("Duplicate import attribute", Span { start: kstart, end: self.tok.start });
                }
                self.expect(T::Colon)?;
                let v = self.module_str()?;
                out.push((k, v));
                if self.tok.t != T::RBrace {
                    self.expect(T::Comma)?;
                }
            }
            self.bump()?;
        }
        Ok(out)
    }

    fn import_binding(&mut self) -> R<Ident<'a>> {
        if self.tok.t != T::Ident {
            return self.unexpected();
        }
        let tok = self.tok;
        self.check_escaped(&tok)?;
        let id = self.intern_tok(&tok);
        let span = self.tok_span();
        self.check_id(id, true, span)?;
        self.declare_lex(id, LEX_LET, span)?;
        let name = self.sc.name(id).clone();
        self.bump()?;
        Ok(Ident { name, span })
    }

    #[inline(never)]
    fn parse_import(&mut self) -> R<StmtKind<'a>> {
        let start = self.tok.start;
        self.bump()?;
        if self.ts && self.ts_type_only_module_stmt(start, false)? {
            return Ok(StmtKind::Empty);
        }
        let mut specifiers = Vec::new();
        if self.tok.t == T::Str {
            let source = self.module_str()?;
            let attributes = self.parse_attributes()?;
            self.consume_semi()?;
            return Ok(StmtKind::Import(Box::new(ImportDecl { specifiers, source, attributes })));
        }
        let mut more = true;
        // `import source x from "m"`（source phase）。`import source from "m"` は source という名前の default
        let mut phase = false;
        if self.is_ident("source") {
            let save = self.lx;
            let t1 = self.lx.next()?;
            phase = t1.t == T::Ident && (!self.tok_is_ident(&t1, "from") || self.lx.next()?.t != T::Str);
            self.lx = save;
        }
        // `import defer * as ns from "m"`。`import defer from "m"` は defer という名前の default
        let mut defer = false;
        if self.is_ident("defer") {
            let save = self.lx;
            defer = self.lx.next()?.t == T::Star;
            self.lx = save;
        }
        if phase {
            self.bump()?;
            specifiers.push(ImportSpecifier::Source(self.import_binding()?));
            more = false;
        } else if defer {
            self.bump()?;
            self.bump()?;
            if !self.is_ident("as") {
                return self.unexpected();
            }
            self.bump()?;
            specifiers.push(ImportSpecifier::DeferNamespace(self.import_binding()?));
            more = false;
        } else if self.tok.t == T::Ident {
            specifiers.push(ImportSpecifier::Default(self.import_binding()?));
            more = self.eat(T::Comma)?;
        }
        if more {
            if self.tok.t == T::Star {
                self.bump()?;
                if !self.is_ident("as") {
                    return self.unexpected();
                }
                self.bump()?;
                specifiers.push(ImportSpecifier::Namespace(self.import_binding()?));
            } else if self.tok.t == T::LBrace {
                self.bump()?;
                while self.tok.t != T::RBrace {
                    if self.ts && self.ts_type_specifier()? {
                        continue;
                    }
                    let first = self.tok;
                    let imported = self.module_name()?;
                    if self.is_ident("as") {
                        self.bump()?;
                        let local = self.import_binding()?;
                        specifiers.push(ImportSpecifier::Named { imported, local });
                    } else {
                        // `import { a }`: 名前そのものが束縛になる
                        if first.t != T::Ident {
                            return self.unexpected();
                        }
                        self.check_escaped(&first)?;
                        let id = self.intern_tok(&first);
                        let span = Span { start: first.start, end: first.end };
                        self.check_id(id, true, span)?;
                        self.declare_lex(id, LEX_LET, span)?;
                        let local = Ident { name: self.sc.name(id).clone(), span };
                        specifiers.push(ImportSpecifier::Named { imported, local });
                    }
                    if self.tok.t != T::RBrace {
                        self.expect(T::Comma)?;
                    }
                }
                self.bump()?;
            } else {
                return self.unexpected();
            }
        }
        if !self.is_ident("from") {
            return self.unexpected();
        }
        self.bump()?;
        let source = self.module_str()?;
        let attributes = self.parse_attributes()?;
        self.consume_semi()?;
        Ok(StmtKind::Import(Box::new(ImportDecl { specifiers, source, attributes })))
    }

    #[inline(never)]
    fn parse_export(&mut self) -> R<StmtKind<'a>> {
        let start = self.tok.start;
        self.bump()?;
        if self.ts && (self.ts_type_only_module_stmt(start, true)? || self.ts_decl()?) {
            self.erase(start);
            return Ok(StmtKind::Empty);
        }
        if self.tok.t == T::At {
            if !self.pending_decs.is_empty() {
                return self.unexpected();
            }
            self.pending_decs = self.parse_decorators()?;
            if !matches!(self.tok.t, T::Class | T::Default) {
                return self.unexpected();
            }
        }
        if !self.pending_decs.is_empty() && !matches!(self.tok.t, T::Class | T::Default) {
            return self.unexpected();
        }
        let decl = match self.tok.t {
            T::Star => {
                self.bump()?;
                let exported = if self.is_ident("as") {
                    self.bump()?;
                    let sp = self.tok_span();
                    let n = self.module_name()?;
                    self.add_export(&n, sp)?;
                    Some(n)
                } else {
                    None
                };
                if !self.is_ident("from") {
                    return self.unexpected();
                }
                self.bump()?;
                let source = self.module_str()?;
                let attributes = self.parse_attributes()?;
                self.consume_semi()?;
                ExportDecl::All { exported, source, attributes }
            }
            T::LBrace => {
                self.bump()?;
                let mut specifiers = Vec::new();
                let mut locals = Vec::new();
                while self.tok.t != T::RBrace {
                    if self.ts && self.ts_type_specifier()? {
                        continue;
                    }
                    let first = self.tok;
                    let local = self.module_name()?;
                    let exported = if self.is_ident("as") {
                        self.bump()?;
                        let sp = self.tok_span();
                        let n = self.module_name()?;
                        self.add_export(&n, sp)?;
                        n
                    } else {
                        self.add_export(&local, Span { start: first.start, end: first.end })?;
                        local.clone()
                    };
                    locals.push(first);
                    specifiers.push((local, exported));
                    if self.tok.t != T::RBrace {
                        self.expect(T::Comma)?;
                    }
                }
                self.bump()?;
                let mut source = None;
                let mut attributes = Vec::new();
                if self.is_ident("from") {
                    self.bump()?;
                    source = Some(self.module_str()?);
                    attributes = self.parse_attributes()?;
                } else {
                    // 自分のモジュールの名前への参照
                    for t in locals {
                        if t.t != T::Ident {
                            return self.err("Unexpected token in export", Span { start: t.start, end: t.end });
                        }
                        self.reference(&t)?;
                        let id = self.intern_tok(&t);
                        self.export_locals.push((id, Span { start: t.start, end: t.end }));
                    }
                }
                self.consume_semi()?;
                ExportDecl::Named { specifiers, source, attributes }
            }
            T::Default => {
                let dsp = self.tok_span();
                self.bump()?;
                self.add_export(&Str::Utf8(Cow::Borrowed("default")), dsp)?;
                if self.tok.t == T::At {
                    if !self.pending_decs.is_empty() {
                        return self.unexpected();
                    }
                    self.pending_decs = self.parse_decorators()?;
                }
                let dstart = self.tok.start;
                if !self.pending_decs.is_empty() && self.tok.t != T::Class {
                    return self.unexpected();
                }
                if self.tok.t == T::Function {
                    let kind = self.parse_function_decl(false, true)?;
                    ExportDecl::DefaultDecl(Stmt { kind, span: self.span_from(dstart) })
                } else if self.tok.t == T::Class {
                    let c = self.parse_class(true, true)?;
                    ExportDecl::DefaultDecl(Stmt { kind: StmtKind::Class(Box::new(c)), span: self.span_from(dstart) })
                } else if self.is_ident("async") && {
                    let n = self.peek()?;
                    n.t == T::Function && !n.nl
                } {
                    let kind = self.parse_function_decl(true, true)?;
                    ExportDecl::DefaultDecl(Stmt { kind, span: self.span_from(dstart) })
                } else {
                    let e = self.parse_assign(false)?;
                    self.consume_semi()?;
                    ExportDecl::DefaultExpr(e)
                }
            }
            T::Var | T::Const | T::Function | T::Class => {
                let s = self.parse_stmt(true)?;
                self.add_decl_exports(&s)?;
                ExportDecl::Decl(s)
            }
            T::Ident if self.is_ident("let") || self.is_ident("async") => {
                let s = self.parse_stmt(true)?;
                self.add_decl_exports(&s)?;
                ExportDecl::Decl(s)
            }
            _ => return self.unexpected(),
        };
        Ok(StmtKind::Export(Box::new(decl)))
    }

    pub fn prev_span(&self) -> Span {
        Span { start: self.prev_end, end: self.prev_end }
    }

    fn add_export(&mut self, name: &Str<'a>, span: Span) -> R<()> {
        if let Str::Utf8(n) = name {
            self.exports.push((n.clone(), span));
        }
        Ok(())
    }

    fn add_decl_exports(&mut self, s: &Stmt<'a>) -> R<()> {
        let mut names = Vec::new();
        match &s.kind {
            StmtKind::Var(d) => {
                for dd in &d.decls {
                    collect_names(&dd.target, &mut names);
                }
            }
            StmtKind::Function(f) => {
                if let Some(i) = &f.id {
                    names.push((i.name.clone(), i.span));
                }
            }
            StmtKind::Class(c) => {
                if let Some(i) = &c.id {
                    names.push((i.name.clone(), i.span));
                }
            }
            _ => {}
        }
        self.exports.extend(names);
        Ok(())
    }

    /// モジュールの最後に、export の重複と宣言のない名前を調べる
    pub fn check_exports(&mut self) -> R<()> {
        let mut v: Vec<(&str, Span)> = self.exports.iter().map(|(n, s)| (n.as_ref(), *s)).collect();
        v.sort_by(|a, b| a.0.cmp(b.0));
        for w in v.windows(2) {
            if w[0].0 == w[1].0 {
                return self.err("Duplicate export", w[1].1);
            }
        }
        for &(id, span) in &self.export_locals {
            if !self.sc.is_declared_top(id, &self.scope, &self.f.fs) {
                return self.err("Export is not defined in module", span);
            }
        }
        Ok(())
    }

    /// 文字列リテラルのトークンの値（strict での 8 進エスケープを検査する）
    pub fn string_value(&mut self, tok: &lexer::Token) -> R<Str<'a>> {
        if tok.octal && self.f.strict {
            return self.err("Octal escape sequences are not allowed in strict mode", Span { start: tok.start, end: tok.end });
        }
        let raw = &self.text(tok)[1..(tok.end - tok.start) as usize - 1];
        match lexer::cook(raw, false) {
            Some(s) => Ok(s),
            None => self.err("Invalid escape sequence", Span { start: tok.start, end: tok.end }),
        }
    }
}
