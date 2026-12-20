//! using / await using: 廃棄の入れ物を作り、抜けるときに逆順で廃棄する
//!
//! using を直接含む文の並びは、入れ物を 1 つ作って try-finally で包む。finally の中で UsingStep が
//! 1 つずつ廃棄し、await が要るときは acc に値を残して止まる。

use super::pattern::pattern_ident;
use super::*;

/// 開いた using の領域
pub(crate) struct UsingRegion {
    stack: u16,
    awaits: bool,
    t: TryOpen,
}

fn is_using(k: VarKind) -> bool {
    matches!(k, VarKind::Using | VarKind::AwaitUsing)
}

/// 並びの直下の using の有無と、await using の有無
pub(crate) fn using_scan(stmts: &[Stmt]) -> (bool, bool) {
    let (mut any, mut awaits) = (false, false);
    for s in stmts {
        if let StmtKind::Var(v) = &s.kind {
            any |= is_using(v.kind);
            awaits |= v.kind == VarKind::AwaitUsing;
        }
    }
    (any, awaits)
}

impl Compiler<'_, '_> {
    /// 文の並びをコンパイルする。using があれば、抜けるときの廃棄で包む
    pub(crate) fn using_region(&mut self, stmts: &[Stmt], body: impl FnOnce(&mut Self) -> CResult) -> CResult {
        let (any, awaits) = using_scan(stmts);
        if !any {
            return body(self);
        }
        let mark = self.regs;
        let stack = self.temp();
        self.emit(Op::UsingNew, &[stack as u32]);
        let r = self.using_enter((stack, awaits));
        body(self)?;
        self.using_close(r)?;
        self.regs = mark;
        Ok(())
    }

    /// for の頭の using: 入れ物を作る（まだ try は開かない）
    pub(crate) fn using_open_for(&mut self, v: &VarDecl) -> Option<(u16, bool)> {
        if !is_using(v.kind) {
            return None;
        }
        let stack = self.temp();
        self.emit(Op::UsingNew, &[stack as u32]);
        Some((stack, v.kind == VarKind::AwaitUsing))
    }

    /// 流しながらコンパイルする並びの using（あれば領域を開く）
    pub(crate) fn using_open_list(&mut self, (any, awaits): (bool, bool)) -> Option<UsingRegion> {
        if !any {
            return None;
        }
        let stack = self.temp();
        self.emit(Op::UsingNew, &[stack as u32]);
        Some(self.using_enter((stack, awaits)))
    }

    pub(crate) fn using_enter(&mut self, (stack, awaits): (u16, bool)) -> UsingRegion {
        let t = self.try_open(true);
        self.using_regs.push(stack);
        UsingRegion { stack, awaits, t }
    }

    pub(crate) fn using_close(&mut self, r: UsingRegion) -> CResult {
        self.using_regs.pop();
        self.try_close_with(r.t, None, None, Some((r.stack, r.awaits)))
    }

    /// acc の値を入れ物に足す
    pub(crate) fn using_add(&mut self, stack: u16, kind: VarKind) {
        let is_await = (kind == VarKind::AwaitUsing) as u32;
        self.has_tla |= is_await != 0 && self.module_top;
        self.emit(Op::UsingAdd, &[stack as u32, is_await]);
    }

    /// `using x = ...;` `await using x = ...;`
    pub(crate) fn using_decl(&mut self, v: &VarDecl) -> CResult {
        let Some(&stack) = self.using_regs.last() else {
            return Err("using declarations are not supported here".to_string());
        };
        for d in v.decls.iter() {
            let mark = self.regs;
            self.expr_named(d.init.as_ref().unwrap(), pattern_ident(&d.target))?;
            let val = self.temp();
            self.emit(Op::Star, &[val as u32]);
            self.using_add(stack, v.kind);
            self.emit(Op::Ldar, &[val as u32]);
            self.bind_pattern(&d.target, Decl::Const)?;
            self.regs = mark;
        }
        Ok(())
    }

    /// finally の中身: 逆順に廃棄する。kind のレジスタは try_open が用意した物
    pub(crate) fn emit_dispose(&mut self, stack: u16, kind: u16, awaits: bool) {
        self.has_tla |= awaits && self.module_top;
        self.emit(Op::UsingBegin, &[stack as u32, kind as u32]);
        let top = self.label();
        let done = self.label();
        self.bind(top);
        self.emit(Op::UsingStep, &[stack as u32, done.0 as u32]);
        if awaits {
            let start = self.pc();
            self.emit(Op::Suspend, &[1]);
            let end = self.pc();
            self.jump(Op::Jump, top);
            let target = self.pc();
            self.emit(Op::UsingError, &[stack as u32]);
            self.jump(Op::Jump, top);
            self.code.handlers.push(Handler { start, end, target, ctx_reg: self.ctx_depth, finally: false });
        } else {
            self.jump(Op::Jump, top);
        }
        self.bind(done);
        self.emit(Op::UsingEnd, &[stack as u32]);
    }
}
