//! 文

use super::pattern::pattern_ident;
use super::*;

impl Compiler<'_, '_> {
    /// 完了値: この文は始めに undefined にする（if・ループ・switch・try）
    fn cptn_reset(&mut self, s: &Stmt) {
        let Some(r) = self.cptn else { return };
        let mut k = &s.kind;
        while let StmtKind::Labeled { body, .. } = k {
            k = &body.kind;
        }
        if matches!(
            k,
            StmtKind::If { .. }
                | StmtKind::While { .. }
                | StmtKind::DoWhile { .. }
                | StmtKind::For { .. }
                | StmtKind::ForIn { .. }
                | StmtKind::ForOf { .. }
                | StmtKind::Switch { .. }
                | StmtKind::Try { .. }
                | StmtKind::With { .. }
        ) {
            self.op(Op::LdaUndefined);
            self.emit(Op::Star, &[r as u32]);
        }
    }

    pub(crate) fn stmt(&mut self, s: &Stmt) -> CResult {
        self.cptn_reset(s);
        match &s.kind {
            StmtKind::Expr(e) => match self.cptn {
                Some(r) => {
                    self.expr(e)?;
                    self.emit(Op::Star, &[r as u32]);
                    Ok(())
                }
                None => self.expr_discard(e),
            },
            StmtKind::Directive(d) => {
                // eval の完了値になる
                if let Some(r) = self.cptn {
                    let k = self.str_const(d);
                    self.emit(Op::LdaConst, &[k]);
                    self.emit(Op::Star, &[r as u32]);
                }
                Ok(())
            }
            StmtKind::Empty => Ok(()),
            StmtKind::Debugger => Ok(self.op(Op::Debugger)),
            StmtKind::Block(b) => self.block(b),
            StmtKind::Var(v) => self.var_decl(v),
            StmtKind::Function(f) => {
                // ブロックの中の関数（Annex B）: ここで関数の var にも写す
                if !self.strict {
                    if let Some(id) = &f.id {
                        if !self.scopes.last().unwrap().function && !f.is_async && !f.is_generator && self.annex_ok.contains(&f.span.start) {
                            self.load_static(&id.name, u32::MAX)?;
                            self.store_var_scope(&id.name)?;
                        }
                    }
                }
                Ok(())
            }
            StmtKind::Class(c) => {
                self.class(c, None)?;
                let n = c.id.as_ref().unwrap().name.to_string();
                self.store_name(&n, s.span.end)?;
                self.set_init_end(&n, s.span.end);
                Ok(())
            }
            StmtKind::If { test, then, otherwise } => {
                let other = self.label();
                self.expr(test)?;
                self.jump(Op::JumpIfFalse, other);
                self.if_branch(then)?;
                if let Some(o) = otherwise {
                    let end = self.label();
                    self.jump(Op::Jump, end);
                    self.bind(other);
                    self.if_branch(o)?;
                    self.bind(end);
                } else {
                    self.bind(other);
                }
                Ok(())
            }
            StmtKind::While { test, body } => {
                let top = self.label();
                let brk = self.label();
                self.bind(top);
                self.expr(test)?;
                self.jump(Op::JumpIfFalse, brk);
                self.loop_body(body, Vec::new(), brk, top)?;
                self.jump(Op::Jump, top);
                self.bind(brk);
                Ok(())
            }
            StmtKind::DoWhile { body, test } => {
                let top = self.label();
                let cont = self.label();
                let brk = self.label();
                self.bind(top);
                self.loop_body(body, Vec::new(), brk, cont)?;
                self.bind(cont);
                self.expr(test)?;
                self.jump(Op::JumpIfTrue, top);
                self.bind(brk);
                Ok(())
            }
            StmtKind::For { .. } | StmtKind::ForIn { .. } | StmtKind::ForOf { .. } => self.loop_stmt(s, Vec::new()),
            StmtKind::Labeled { .. } => {
                let mut labels = Vec::new();
                let mut cur = s;
                while let StmtKind::Labeled { label, body } = &cur.kind {
                    labels.push(label.name.to_string());
                    cur = body;
                }
                match &cur.kind {
                    StmtKind::For { .. } | StmtKind::ForIn { .. } | StmtKind::ForOf { .. } => self.loop_stmt(cur, labels),
                    StmtKind::While { test, body } => {
                        let top = self.label();
                        let brk = self.label();
                        self.bind(top);
                        self.expr(test)?;
                        self.jump(Op::JumpIfFalse, brk);
                        self.loop_body(body, labels, brk, top)?;
                        self.jump(Op::Jump, top);
                        self.bind(brk);
                        Ok(())
                    }
                    StmtKind::DoWhile { body, test } => {
                        let top = self.label();
                        let cont = self.label();
                        let brk = self.label();
                        self.bind(top);
                        self.loop_body(body, labels, brk, cont)?;
                        self.bind(cont);
                        self.expr(test)?;
                        self.jump(Op::JumpIfTrue, top);
                        self.bind(brk);
                        Ok(())
                    }
                    _ => {
                        let brk = self.label();
                        let ctx_depth = self.ctx_depth;
                        self.jumps.push(Jumpable::Loop { labels, brk, cont: None, ctx_depth });
                        self.stmt(cur)?;
                        self.jumps.pop();
                        self.bind(brk);
                        Ok(())
                    }
                }
            }
            StmtKind::Return(e) => {
                match e {
                    Some(e) => {
                        self.expr(e)?;
                        // 非同期ジェネレーターの return 式は Await される
                        if self.is_async && self.is_generator {
                            self.emit(Op::Suspend, &[1]);
                        }
                    }
                    None => self.op(Op::LdaUndefined),
                }
                self.jump_out(JumpTarget::Return)
            }
            StmtKind::Break(label) => {
                let i = self.find_jump(label.as_ref().map(|l| &*l.name), false).ok_or("Illegal break statement")?;
                self.jump_out(JumpTarget::Break(i))
            }
            StmtKind::Continue(label) => {
                let i = self
                    .find_jump(label.as_ref().map(|l| &*l.name), true)
                    .ok_or("Illegal continue statement")?;
                self.jump_out(JumpTarget::Continue(i))
            }
            StmtKind::Throw(e) => {
                self.expr(e)?;
                self.pos(s.span.start);
                self.op(Op::Throw);
                Ok(())
            }
            StmtKind::Try { block, handler, finalizer } => self.try_stmt(block, handler.as_ref(), finalizer.as_deref()),
            StmtKind::Switch { discriminant, cases } => self.switch(discriminant, cases),
            StmtKind::With { .. } if self.strict => self.err(s.span, "Strict mode code may not include a with statement"),
            StmtKind::With { object, body } => {
                let mark = self.regs;
                self.expr(object)?;
                self.pos(s.span.start);
                self.op(Op::ToObject);
                let r = self.temp();
                self.emit(Op::Star, &[r as u32]);
                self.push_scope(false);
                let sc = self.scopes.last_mut().unwrap();
                sc.with = true;
                sc.ctx = true;
                self.emit(Op::PushWith, &[r as u32]);
                self.ctx_depth += 1;
                self.jumps.push(Jumpable::Ctx);
                self.with_open += 1;
                let res = self.stmt(body);
                self.with_open -= 1;
                res?;
                self.pop_scope();
                self.regs = mark;
                Ok(())
            }
            StmtKind::Import(_) | StmtKind::Export(_) if !self.module_top => self.err(s.span, "Cannot use import statement outside a module"),
            StmtKind::Import(_) => Ok(()),
            StmtKind::Export(e) => self.export_stmt(e, s.span.end),
        }
    }

    /// if の枝。関数宣言（Annex B）はブロックに入っているものとして扱う
    fn if_branch(&mut self, s: &Stmt) -> CResult {
        if matches!(s.kind, StmtKind::Function(_)) {
            return self.block(core::slice::from_ref(s));
        }
        self.stmt(s)
    }

    /// 関数の var の束縛に書く（Annex B）
    fn store_var_scope(&mut self, name: &str) -> CResult {
        let vs = self.var_scope();
        let mut depth = 0u16;
        for (i, s) in self.scopes.iter().enumerate().rev() {
            if i == vs {
                if let Some(b) = s.find(name).map(|i| &s.bindings[i]) {
                    match b.loc {
                        Loc::Reg(r) => self.emit(Op::Star, &[r as u32]),
                        Loc::Ctx(slot) => self.emit(Op::StaCtx, &[depth as u32, slot as u32]),
                    }
                    return Ok(());
                }
                break;
            }
            if s.ctx {
                depth += 1;
            }
        }
        if self.script || self.ev.global_var {
            let k = self.name(name);
            let ic = self.ic();
            self.emit(Op::StaGlobal, &[k, ic]);
        } else if let Some(t) = self.ev.vars_target.clone().filter(|_| self.ev.eval_code) {
            // eval のコードの Annex B の関数: 外側の関数の var の入れ物に
            if let Ref::Ctx { depth, slot, .. } = self.resolve(&t, u32::MAX) {
                let k = self.name(name);
                self.emit(Op::DynDeclare, &[k, depth as u32, slot as u32, 1]);
            }
        }
        Ok(())
    }

    pub(crate) fn block(&mut self, stmts: &[Stmt]) -> CResult {
        let mut lex = Vec::new();
        lexical_names(stmts, &mut lex);
        let mut funcs = Vec::new();
        for s in stmts {
            if let StmtKind::Function(f) = &s.kind {
                funcs.push(&**f);
            }
        }
        self.block_enter(&lex, &funcs)?;
        self.using_region(stmts, |c| {
            for s in stmts {
                c.stmt(s)?;
            }
            Ok(())
        })?;
        self.pop_scope();
        Ok(())
    }

    /// ブロックの入口: 宣言を置き、関数宣言を作る。出口は pop_scope
    pub(crate) fn block_enter(&mut self, lex: &[(String, Decl)], funcs: &[&Function]) -> CResult {
        self.push_scope(false);
        for (n, d) in lex {
            self.declare(n, *d);
        }
        for f in funcs {
            if let Some(id) = &f.id {
                self.declare(&id.name, Decl::Func);
            }
        }
        self.open_scope_ctx();
        self.init_lexical_holes();
        for f in funcs {
            let Some(id) = &f.id else { continue };
            let code = self.function_code(f, None)?;
            let k = self.konst(code);
            self.emit(Op::CreateClosure, &[k]);
            self.store_name(&id.name, 0)?;
        }
        Ok(())
    }

    fn var_decl(&mut self, v: &VarDecl) -> CResult {
        let decl = match v.kind {
            VarKind::Var => Decl::Var,
            VarKind::Let => Decl::Let,
            VarKind::Const => Decl::Const,
            VarKind::Using | VarKind::AwaitUsing => return self.using_decl(v),
        };
        for d in v.decls.iter() {
            match &d.init {
                Some(init) => {
                    let mark = self.regs;
                    let pre = match &d.target.kind {
                        PatternKind::Ident(n) if decl == Decl::Var => self.find_with(n),
                        _ => None,
                    };
                    self.expr_named(init, pattern_ident(&d.target))?;
                    if decl == Decl::Var {
                        // var はすでにある束縛への代入
                        match &d.target.kind {
                            PatternKind::Ident(n) => match pre {
                                Some(r) => self.assign_dyn(n, d.span.end, r)?,
                                None => self.store_name(n, d.span.end)?,
                            },
                            _ => self.bind_pattern(&d.target, decl)?,
                        }
                        self.regs = mark;
                    } else {
                        self.bind_pattern(&d.target, decl)?;
                    }
                }
                None => {
                    if decl != Decl::Var {
                        self.op(Op::LdaUndefined);
                        self.bind_pattern(&d.target, decl)?;
                    }
                }
            }
        }
        Ok(())
    }

    fn loop_body(&mut self, body: &Stmt, labels: Vec<String>, brk: Label, cont: Label) -> CResult {
        let ctx_depth = self.ctx_depth;
        self.jumps.push(Jumpable::Loop { labels, brk, cont: Some(cont), ctx_depth });
        self.stmt(body)?;
        self.jumps.pop();
        Ok(())
    }

    fn loop_stmt(&mut self, s: &Stmt, labels: Vec<String>) -> CResult {
        match &s.kind {
            StmtKind::For { init, test, update, body } => {
                let mark = self.regs;
                self.push_scope(false);
                let mut lexical = false;
                if let Some(ForInit::Var(v)) = init {
                    if v.kind != VarKind::Var {
                        lexical = true;
                        let decl = lex_decl(v.kind);
                        for d in v.decls.iter() {
                            let mut names = Vec::new();
                            pattern_names(&d.target, &mut |n, _| names.push(n.to_string()));
                            for n in names {
                                self.declare(&n, decl);
                            }
                        }
                    }
                }
                self.open_scope_ctx();
                self.init_lexical_holes();
                let using = match init {
                    Some(ForInit::Var(v)) => self.using_open_for(v),
                    _ => None,
                };
                let using = using.map(|u| self.using_enter(u));
                let per_iteration = lexical && self.scopes.last().unwrap().ctx;
                match init {
                    Some(ForInit::Var(v)) => self.var_decl(v)?,
                    Some(ForInit::Expr(e)) => self.expr(e)?,
                    None => {}
                }
                if per_iteration {
                    self.op(Op::CloneCtx);
                }
                let top = self.label();
                let cont = self.label();
                let brk = self.label();
                self.bind(top);
                if let Some(t) = test {
                    self.expr(t)?;
                    self.jump(Op::JumpIfFalse, brk);
                }
                self.loop_body(body, labels, brk, cont)?;
                self.bind(cont);
                if per_iteration {
                    self.op(Op::CloneCtx);
                }
                if let Some(u) = update {
                    self.expr_discard(u)?;
                }
                self.jump(Op::Jump, top);
                self.bind(brk);
                if let Some(u) = using {
                    self.using_close(u)?;
                }
                self.pop_scope();
                self.regs = mark;
                Ok(())
            }
            StmtKind::ForIn { left, right, body } => {
                let mark = self.regs;
                let state = self.temps(3);
                // for (var x = 1 in o)
                if let ForHead::Var(v) = left {
                    if let Some(init) = &v.decls[0].init {
                        self.expr(init)?;
                        self.bind_pattern(&v.decls[0].target, Decl::Var)?;
                    }
                }
                self.for_head_tdz(left, right)?;
                let top = self.label();
                let brk = self.label();
                let over = self.label();
                self.jump(Op::JumpIfNullish, over);
                self.emit(Op::ForInPrepare, &[state as u32]);
                self.bind(top);
                self.emit(Op::ForInNext, &[state as u32, brk.0 as u32]);
                self.for_body(left, body, labels, brk, top)?;
                self.jump(Op::Jump, top);
                self.bind(brk);
                self.bind(over);
                self.regs = mark;
                Ok(())
            }
            StmtKind::ForOf { left, right, body, is_await } => {
                self.has_tla |= *is_await && self.module_top;
                let mark = self.regs;
                let it = self.temps(2);
                self.for_head_tdz(left, right)?;
                self.emit(Op::GetIterator, &[it as u32, *is_await as u32]);
                let top = self.label();
                let brk = self.label();
                self.jumps.push(Jumpable::Iter { reg: it });
                self.bind(top);
                if *is_await {
                    // 非同期の反復: next() の結果を await してから
                    self.emit(Op::IteratorNext, &[it as u32]);
                    self.emit(Op::Suspend, &[1]);
                    self.emit(Op::IteratorResult, &[brk.0 as u32]);
                } else {
                    self.emit(Op::IteratorStep, &[it as u32, brk.0 as u32]);
                }
                // next の例外は閉じない。ここから先（束縛と本体）だけ閉じる
                let start = self.pc();
                self.for_of_body(left, body, labels, it, brk, top)?;
                self.jump(Op::Jump, top);
                let end = self.pc();
                self.jumps.pop();
                // 例外が出たら反復子を閉じて投げ直す
                let after = self.label();
                self.jump(Op::Jump, after);
                let handler = self.pc();
                let ex = self.temp();
                self.emit(Op::Star, &[ex as u32]);
                self.emit(Op::IteratorAbort, &[it as u32, ex as u32, 0xFFFF]);
                self.code.handlers.push(Handler {
                    start,
                    end,
                    target: handler,
                    ctx_reg: self.ctx_depth,
                    finally: true,
                });
                self.bind(brk);
                self.bind(after);
                self.regs = mark;
                Ok(())
            }
            _ => unreachable!(),
        }
    }

    /// for-in / for-of の右辺（左辺の let の TDZ の中で評価する）
    fn for_head_tdz(&mut self, left: &ForHead, right: &Expr) -> CResult {
        let lexical = matches!(left, ForHead::Var(v) if v.kind != VarKind::Var);
        if lexical {
            self.push_scope(false);
            if let ForHead::Var(v) = left {
                let decl = lex_decl(v.kind);
                let mut names = Vec::new();
                pattern_names(&v.decls[0].target, &mut |n, _| names.push(n.to_string()));
                for n in names {
                    self.declare(&n, decl);
                }
            }
            self.open_scope_ctx();
            self.init_lexical_holes();
            let save = self.regs;
            self.expr(right)?;
            self.regs = save;
            let s = self.scopes.pop().unwrap();
            if s.ctx {
                self.op(Op::PopCtx);
                self.ctx_depth -= 1;
                self.jumps.pop();
            }
            self.regs = s.reg_base;
        } else {
            self.expr(right)?;
        }
        Ok(())
    }

    /// 1 周分: acc の値を左辺に束縛して本体
    fn for_body(&mut self, left: &ForHead, body: &Stmt, labels: Vec<String>, brk: Label, cont: Label) -> CResult {
        let ctx_depth = self.ctx_depth;
        // Loop を先に積む（break / continue で 1 周分の環境を降ろすため）
        self.jumps.push(Jumpable::Loop { labels, brk, cont: Some(cont), ctx_depth });
        match left {
            ForHead::Var(v) if v.kind != VarKind::Var => {
                let val = self.temp();
                self.emit(Op::Star, &[val as u32]);
                self.push_scope(false);
                let decl = lex_decl(v.kind);
                let mut names = Vec::new();
                pattern_names(&v.decls[0].target, &mut |n, _| names.push(n.to_string()));
                for n in names {
                    self.declare(&n, decl);
                }
                self.open_scope_ctx();
                self.emit(Op::Ldar, &[val as u32]);
                self.bind_pattern(&v.decls[0].target, decl)?;
                match self.using_open_for(v) {
                    Some(u) => {
                        self.emit(Op::Ldar, &[val as u32]);
                        self.using_add(u.0, v.kind);
                        let u = self.using_enter(u);
                        self.stmt(body)?;
                        self.using_close(u)?;
                    }
                    None => self.stmt(body)?,
                }
                self.pop_scope();
            }
            ForHead::Var(v) => {
                self.bind_pattern(&v.decls[0].target, Decl::Var)?;
                self.stmt(body)?;
            }
            ForHead::Pattern(p) => {
                self.assign_pattern(p)?;
                self.stmt(body)?;
            }
        }
        self.jumps.pop();
        Ok(())
    }

    fn for_of_body(
        &mut self,
        left: &ForHead,
        body: &Stmt,
        labels: Vec<String>,
        it: u16,
        brk: Label,
        cont: Label,
    ) -> CResult {
        // break はこの Loop を目指すが、Iter はその下にあるので越えない。break 用の出口で閉じる
        let close = self.label();
        let _ = it;
        self.for_body(left, body, labels, close, cont)?;
        let skip = self.label();
        self.jump(Op::Jump, skip);
        self.bind(close);
        self.emit(Op::IteratorClose, &[it as u32]);
        self.jump(Op::Jump, brk);
        self.bind(skip);
        Ok(())
    }

    fn find_jump(&self, label: Option<&str>, cont: bool) -> Option<usize> {
        for (i, j) in self.jumps.iter().enumerate().rev() {
            if let Jumpable::Loop { labels, cont: c, .. } = j {
                match label {
                    Some(l) => {
                        if labels.iter().any(|x| x == l) {
                            if cont && c.is_none() {
                                return None;
                            }
                            return Some(i);
                        }
                    }
                    None => {
                        if !cont || c.is_some() {
                            // ラベルのない break は switch とループだけ（ラベルつきの文は除く）
                            if !cont && c.is_none() && !labels.is_empty() {
                                continue;
                            }
                            return Some(i);
                        }
                    }
                }
            }
        }
        None
    }

    /// break / continue / return。越える物の後始末をする
    fn jump_out(&mut self, target: JumpTarget) -> CResult {
        let stop = match target {
            JumpTarget::Break(i) | JumpTarget::Continue(i) => i + 1,
            JumpTarget::Return => 0,
        };
        let mark = self.regs;
        let saved = if target == JumpTarget::Return {
            let r = self.temp();
            self.emit(Op::Star, &[r as u32]);
            self.refresh_this(0)?;
            Some(r)
        } else {
            None
        };
        let mut popped = 0u16;
        let mut i = self.jumps.len();
        while i > stop {
            i -= 1;
            match &mut self.jumps[i] {
                Jumpable::Ctx => {
                    self.op(Op::PopCtx);
                    popped += 1;
                }
                Jumpable::Iter { reg } => {
                    let r = *reg;
                    self.emit(Op::IteratorClose, &[r as u32]);
                    // return() の中で super() されたかもしれない
                    if target == JumpTarget::Return {
                        self.refresh_this(popped)?;
                    }
                }
                Jumpable::Loop { .. } => {}
                Jumpable::Finally(info) => {
                    let t = match info.targets.iter().position(|x| *x == target) {
                        Some(t) => t,
                        None => {
                            info.targets.push(target);
                            info.targets.len() - 1
                        }
                    };
                    let (kind, value, label) = (info.kind_reg, info.value_reg, info.label);
                    if let Some(r) = saved {
                        self.emit(Op::Ldar, &[r as u32]);
                        self.emit(Op::Star, &[value as u32]);
                    }
                    self.emit(Op::LdaSmi, &[3 + t as u32]);
                    self.emit(Op::Star, &[kind as u32]);
                    self.jump(Op::Jump, label);
                    self.regs = mark;
                    return Ok(());
                }
            }
        }
        match target {
            JumpTarget::Return => {
                self.emit(Op::Ldar, &[saved.unwrap() as u32]);
                self.op(Op::Return);
            }
            JumpTarget::Break(i) => {
                let Jumpable::Loop { brk, .. } = &self.jumps[i] else { unreachable!() };
                let l = *brk;
                self.jump(Op::Jump, l);
            }
            JumpTarget::Continue(i) => {
                let Jumpable::Loop { cont, .. } = &self.jumps[i] else { unreachable!() };
                let l = cont.unwrap();
                self.jump(Op::Jump, l);
            }
        }
        self.regs = mark;
        Ok(())
    }

    fn try_stmt(&mut self, block: &[Stmt], handler: Option<&Catch>, finalizer: Option<&[Stmt]>) -> CResult {
        let t = self.try_open(finalizer.is_some());
        self.block(block)?;
        self.try_close(t, handler, finalizer)
    }

    /// try のブロックの手前。finally があるかは先に要る
    pub(crate) fn try_open(&mut self, finally: bool) -> TryOpen {
        let mark = self.regs;
        let mut fin = None;
        if finally {
            let kind = self.temps(2);
            let label = self.label();
            self.op(Op::LdaZero);
            self.emit(Op::Star, &[kind as u32]);
            self.jumps.push(Jumpable::Finally(Box::new(FinallyInfo {
                label,
                kind_reg: kind,
                value_reg: kind + 1,
                targets: Vec::new(),
                ctx_depth: self.ctx_depth,
            })));
            fin = Some((kind, label));
        }
        TryOpen { mark, fin, start: self.pc() }
    }

    /// try のブロックの後ろ（catch と finally）
    pub(crate) fn try_close(&mut self, t: TryOpen, handler: Option<&Catch>, finalizer: Option<&[Stmt]>) -> CResult {
        self.try_close_with(t, handler, finalizer, None)
    }

    /// using: Some((入れ物のレジスタ, await があるか)) なら finally の中身は廃棄になる
    pub(crate) fn try_close_with(
        &mut self,
        t: TryOpen,
        handler: Option<&Catch>,
        finalizer: Option<&[Stmt]>,
        using: Option<(u16, bool)>,
    ) -> CResult {
        if let Some(h) = handler {
            self.catch(t.start, h)?;
        }
        let (Some((kind, label)), true) = (t.fin, finalizer.is_some() || using.is_some()) else { return Ok(()) };
        let value = kind + 1;
        let end = self.pc();
        let Some(Jumpable::Finally(info)) = self.jumps.pop() else { unreachable!() };
        self.jump(Op::Jump, label);
        let target = self.pc();
        self.emit(Op::Star, &[value as u32]);
        self.emit(Op::LdaSmi, &[1]);
        self.emit(Op::Star, &[kind as u32]);
        self.code.handlers.push(Handler { start: t.start, end, target, ctx_reg: info.ctx_depth, finally: true });
        self.bind(label);
        // finally が普通に終わったときの値は捨てる
        let kept = self.cptn.map(|r| {
            let tmp = self.temp();
            self.emit(Op::Ldar, &[r as u32]);
            self.emit(Op::Star, &[tmp as u32]);
            (r, tmp)
        });
        match using {
            Some((stack, awaits)) => self.emit_dispose(stack, kind, awaits),
            None => self.block(finalizer.unwrap())?,
        }
        if let Some((r, tmp)) = kept {
            self.emit(Op::Ldar, &[tmp as u32]);
            self.emit(Op::Star, &[r as u32]);
        }
        self.emit(Op::EndFinally, &[kind as u32]);
        // 越えてきた飛び出しを続ける
        for (i, tgt) in info.targets.iter().enumerate() {
            let next = self.label();
            let save = self.regs;
            let tmp = self.temp();
            self.emit(Op::LdaSmi, &[3 + i as u32]);
            self.emit(Op::Star, &[tmp as u32]);
            self.emit(Op::Ldar, &[kind as u32]);
            self.emit(Op::StrictEq, &[tmp as u32]);
            self.jump(Op::JumpIfFalse, next);
            if *tgt == JumpTarget::Return {
                self.emit(Op::Ldar, &[value as u32]);
            }
            self.jump_out(*tgt)?;
            self.bind(next);
            self.regs = save;
        }
        self.regs = t.mark;
        Ok(())
    }

    /// start からここまでを try のブロックとして、catch を書く
    fn catch(&mut self, start: u32, h: &Catch) -> CResult {
        let end = self.pc();
        let after = self.label();
        self.jump(Op::Jump, after);
        let target = self.pc();
        self.code.handlers.push(Handler { start, end, target, ctx_reg: self.ctx_depth, finally: false });
        self.push_scope(false);
        let ex = self.temp();
        self.emit(Op::Star, &[ex as u32]);
        if let Some(p) = &h.param {
            let mut names = Vec::new();
            pattern_names(p, &mut |n, _| names.push(n.to_string()));
            for n in names {
                self.declare(&n, Decl::Catch);
            }
        }
        self.open_scope_ctx();
        if let Some(p) = &h.param {
            self.emit(Op::Ldar, &[ex as u32]);
            self.bind_pattern(p, Decl::Catch)?;
        }
        if let Some(r) = self.cptn {
            self.op(Op::LdaUndefined);
            self.emit(Op::Star, &[r as u32]);
        }
        self.block(&h.body)?;
        self.pop_scope();
        self.bind(after);
        Ok(())
    }

    fn switch(&mut self, disc: &Expr, cases: &[SwitchCase]) -> CResult {
        let mark = self.regs;
        let d = self.expr_reg(disc)?;
        self.push_scope(false);
        self.scopes.last_mut().unwrap().switch = true;
        let mut funcs = Vec::new();
        for c in cases {
            self.declare_lexical(&c.body);
            for s in c.body.iter() {
                if let StmtKind::Function(f) = &s.kind {
                    if let Some(id) = &f.id {
                        self.declare(&id.name, Decl::Func);
                        funcs.push(&**f);
                    }
                }
            }
        }
        self.open_scope_ctx();
        self.init_lexical_holes();
        for f in funcs {
            let code = self.function_code(f, None)?;
            let k = self.konst(code);
            self.emit(Op::CreateClosure, &[k]);
            self.store_name(&f.id.as_ref().unwrap().name, 0)?;
        }
        let brk = self.label();
        let labels: Vec<Label> = cases.iter().map(|_| self.label()).collect();
        let mut default = None;
        for (i, c) in cases.iter().enumerate() {
            match &c.test {
                Some(t) => {
                    let save = self.regs;
                    self.expr(t)?;
                    self.emit(Op::StrictEq, &[d as u32]);
                    self.jump(Op::JumpIfTrue, labels[i]);
                    self.regs = save;
                }
                None => default = Some(i),
            }
        }
        match default {
            Some(i) => self.jump(Op::Jump, labels[i]),
            None => self.jump(Op::Jump, brk),
        }
        let ctx_depth = self.ctx_depth;
        self.jumps.push(Jumpable::Loop { labels: Vec::new(), brk, cont: None, ctx_depth });
        for (i, c) in cases.iter().enumerate() {
            self.bind(labels[i]);
            for s in c.body.iter() {
                self.stmt(s)?;
            }
        }
        self.jumps.pop();
        self.bind(brk);
        self.pop_scope();
        self.regs = mark;
        Ok(())
    }
}
