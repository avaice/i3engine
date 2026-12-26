//! 名前の読み書きと、分割代入

use super::*;
use crate::compiler::expr::RefPlace;

impl Compiler<'_, '_> {
    /// with の環境をまたぐ名前なら、見つけた with オブジェクト（なければ HOLE）を入れたレジスタ
    pub(crate) fn find_with(&mut self, name: &str) -> Option<u16> {
        let limit = self.with_limit(name)?;
        let r = self.temp();
        let k = self.name(name);
        self.emit(Op::WithFind, &[k, limit as u32, r as u32]);
        Some(r)
    }

    /// 名前を acc に読む
    pub(crate) fn load_name(&mut self, name: &str, at: u32) -> CResult {
        let mark = self.regs;
        if let Some(r) = self.find_with(name) {
            let (st, end) = (self.label(), self.label());
            self.emit(Op::JumpIfNoWith, &[r as u32, st.0 as u32]);
            let k = self.name(name);
            self.emit(Op::WithGet, &[r as u32, k]);
            self.jump(Op::Jump, end);
            self.bind(st);
            self.load_static(name, at)?;
            self.bind(end);
            self.regs = mark;
            return Ok(());
        }
        self.load_static(name, at)
    }

    pub(crate) fn load_static(&mut self, name: &str, at: u32) -> CResult {
        if name == "undefined" {
            if let Ref::Global = self.resolve(name, at) {
                self.op(Op::LdaUndefined);
                return Ok(());
            }
        }
        let resolved = self.resolve(name, at);
        let dyn_done = self.dyn_probe(name, Op::DynGet, Self::dyn_limit(&resolved));
        match resolved {
            Ref::Reg { r, check, .. } => {
                if check {
                    let k = self.name(name);
                    self.emit(Op::ThrowIfHole, &[r as u32, k]);
                }
                self.emit(Op::Ldar, &[r as u32]);
            }
            Ref::Ctx { depth, slot, check, .. } => {
                if check {
                    let k = self.name(name);
                    self.emit(Op::LdaCtxChecked, &[depth as u32, slot as u32, k]);
                } else {
                    self.emit(Op::LdaCtx, &[depth as u32, slot as u32]);
                }
            }
            Ref::Import { depth, slot } => {
                let k = self.name(name);
                self.pos(at);
                self.emit(Op::LdaImport, &[depth as u32, slot as u32, k]);
            }
            Ref::Global => {
                let k = self.name(name);
                let ic = self.ic();
                self.pos(at);
                self.emit(Op::LdaGlobal, &[k, ic]);
            }
        }
        if let Some(l) = dyn_done {
            self.bind(l);
        }
        Ok(())
    }

    /// 宣言の初期化（TDZ や const を確かめない）。値は acc
    pub(crate) fn store_name(&mut self, name: &str, _at: u32) -> CResult {
        let resolved = self.resolve(name, u32::MAX);
        // 宣言の初期化は入れ物を調べない（eval の var だけ: eval のコードの var は外側の関数の入れ物へ）
        let lim = if self.script { 0 } else { Self::dyn_limit(&resolved) };
        let dynl = self.dyn_set_probe(name, lim);
        match resolved {
            Ref::Reg { r, .. } => self.emit(Op::Star, &[r as u32]),
            Ref::Ctx { depth, slot, .. } => {
                self.emit(Op::StaCtx, &[depth as u32, slot as u32]);
                self.sync_param(name);
            }
            Ref::Import { .. } => return Err("internal: store to import".to_string()),
            Ref::Global => {
                let k = self.name(name);
                if self.script {
                    // 最上位の let/const の初期化
                    self.emit(Op::DeclareGlobalLex, &[k, 2]);
                } else {
                    let ic = self.ic();
                    self.emit(Op::StaGlobal, &[k, ic]);
                }
            }
        }
        if let Some((l, _)) = dynl {
            self.bind(l);
        }
        Ok(())
    }

    /// 代入（const は TypeError、TDZ を確かめる）。値は acc
    pub(crate) fn assign_name(&mut self, name: &str, at: u32) -> CResult {
        let mark = self.regs;
        if let Some(r) = self.find_with(name) {
            self.assign_dyn(name, at, r)?;
            self.regs = mark;
            return Ok(());
        }
        self.assign_static(name, at)
    }

    /// 先に見つけておいた with オブジェクト（r）へ、なければ外側の束縛へ代入する。値は acc
    pub(crate) fn assign_dyn(&mut self, name: &str, at: u32, r: u16) -> CResult {
        let (st, end) = (self.label(), self.label());
        self.emit(Op::JumpIfNoWith, &[r as u32, st.0 as u32]);
        let k = self.name(name);
        self.emit(Op::WithPut, &[r as u32, k]);
        self.jump(Op::Jump, end);
        self.bind(st);
        self.assign_static(name, at)?;
        self.bind(end);
        Ok(())
    }

    pub(crate) fn assign_static(&mut self, name: &str, at: u32) -> CResult {
        let r = self.resolve(name, at);
        let decl = match r {
            Ref::Reg { decl, .. } | Ref::Ctx { decl, .. } => Some(decl),
            Ref::Import { .. } => Some(Decl::Import),
            Ref::Global => None,
        };
        if decl == Some(Decl::Import) {
            // 初期化前なら ReferenceError が先
            self.load_static(name, at)?;
            let k = self.name("Assignment to constant variable.");
            self.emit(Op::ThrowError, &[0, k]);
            return Ok(());
        }
        if decl == Some(Decl::Const) || decl == Some(Decl::FnName) {
            if decl == Some(Decl::FnName) && !self.strict {
                return Ok(());
            }
            // TDZ の方が先
            if let Ref::Reg { r, check: true, .. } = r {
                let k = self.name(name);
                self.emit(Op::ThrowIfHole, &[r as u32, k]);
            }
            let k = self.name("Assignment to constant variable.");
            self.emit(Op::ThrowError, &[0, k]);
            return Ok(());
        }
        let dynl = self.dyn_set_probe(name, Self::dyn_limit(&r));
        match r {
            Ref::Reg { r, check, .. } => {
                if check {
                    let k = self.name(name);
                    self.emit(Op::ThrowIfHole, &[r as u32, k]);
                }
                self.emit(Op::Star, &[r as u32]);
            }
            Ref::Ctx { depth, slot, check, .. } => {
                if check {
                    let k = self.name(name);
                    self.emit(Op::StaCtxChecked, &[depth as u32, slot as u32, k]);
                } else {
                    self.emit(Op::StaCtx, &[depth as u32, slot as u32]);
                }
                self.sync_param(name);
            }
            Ref::Import { .. } => unreachable!(),
            Ref::Global => {
                let k = self.name(name);
                let ic = self.ic();
                self.pos(at);
                self.emit(Op::StaGlobal, &[k, ic]);
            }
        }
        if let Some((l, _)) = dynl {
            self.bind(l);
        }
        Ok(())
    }

    /// 宣言の分割代入（acc の値を束縛する）
    pub(crate) fn bind_pattern(&mut self, p: &Pattern, decl: Decl) -> CResult {
        self.pattern(p, Some(decl))
    }

    /// 代入式の分割代入
    pub(crate) fn assign_pattern(&mut self, p: &Pattern) -> CResult {
        self.pattern(p, None)
    }

    fn pattern(&mut self, p: &Pattern, decl: Option<Decl>) -> CResult {
        match &p.kind {
            PatternKind::Ident(n) => {
                if decl == Some(Decl::Var) && self.with_limit(n).is_some() {
                    self.assign_name(n, p.span.start)
                } else if decl.is_some() {
                    self.store_name(n, p.span.end)?;
                    if decl.is_some_and(|d| d.lexical()) {
                        self.set_init_end(n, p.span.end);
                    }
                    Ok(())
                } else {
                    self.assign_name(n, p.span.start)
                }
            }
            PatternKind::Expr(e) => self.assign_to_expr(e),
            PatternKind::Default { target, value } => {
                let done = self.label();
                self.jump(Op::JumpIfNotUndefined, done);
                self.expr_named(value, pattern_ident(target))?;
                self.bind(done);
                self.pattern(target, decl)
            }
            PatternKind::Array { elems, rest } => {
                let mark = self.regs;
                let it = self.temps(2);
                let done = self.temp();
                self.emit(Op::GetIterator, &[it as u32, 0]);
                self.op(Op::LdaFalse);
                self.emit(Op::Star, &[done as u32]);
                // IteratorStep 自体は閉じない。それ以外の例外は反復子を閉じる
                let mut segs: Vec<(u32, u32)> = Vec::new();
                let mut seg = self.pc();
                for e in elems.iter() {
                    let pre = match e {
                        Some(e) if decl.is_none() => self.pre_ref(e)?,
                        _ => None,
                    };
                    let have = self.label();
                    self.op(Op::LdaUndefined);
                    self.emit(Op::Ldar, &[done as u32]);
                    let undef = self.label();
                    self.jump(Op::JumpIfTrue, undef);
                    let exhausted = self.label();
                    segs.push((seg, self.pc()));
                    self.emit(Op::IteratorStep, &[it as u32, exhausted.0 as u32]);
                    seg = self.pc();
                    self.jump(Op::Jump, have);
                    self.bind(exhausted);
                    self.op(Op::LdaTrue);
                    self.emit(Op::Star, &[done as u32]);
                    self.bind(undef);
                    self.op(Op::LdaUndefined);
                    self.bind(have);
                    if let Some(e) = e {
                        self.element(e, decl, pre)?;
                    }
                }
                if let Some(r) = rest {
                    let pre = if decl.is_none() { self.pre_ref(r)? } else { None };
                    let arr = self.temp();
                    self.emit(Op::CreateArray, &[0]);
                    self.emit(Op::Star, &[arr as u32]);
                    let end = self.label();
                    self.emit(Op::Ldar, &[done as u32]);
                    self.jump(Op::JumpIfTrue, end);
                    let top = self.label();
                    self.bind(top);
                    let exhausted = self.label();
                    segs.push((seg, self.pc()));
                    self.emit(Op::IteratorStep, &[it as u32, exhausted.0 as u32]);
                    seg = self.pc();
                    self.emit(Op::ArrayPush, &[arr as u32]);
                    self.jump(Op::Jump, top);
                    self.bind(exhausted);
                    self.op(Op::LdaTrue);
                    self.emit(Op::Star, &[done as u32]);
                    self.bind(end);
                    self.emit(Op::Ldar, &[arr as u32]);
                    self.element(r, decl, pre)?;
                }
                segs.push((seg, self.pc()));
                let closed = self.label();
                self.emit(Op::Ldar, &[done as u32]);
                self.jump(Op::JumpIfTrue, closed);
                self.emit(Op::IteratorClose, &[it as u32]);
                self.bind(closed);
                // 例外: 反復子が終わっていなければ、例外を保ったまま閉じる
                let after = self.label();
                self.jump(Op::Jump, after);
                let handler = self.pc();
                let ex = self.temp();
                self.emit(Op::Star, &[ex as u32]);
                self.emit(Op::IteratorAbort, &[it as u32, ex as u32, done as u32]);
                for (start, end) in segs {
                    if start < end {
                        self.code.handlers.push(Handler {
                            start,
                            end,
                            target: handler,
                            ctx_reg: self.ctx_depth,
                            finally: true,
                        });
                    }
                }
                self.bind(after);
                self.regs = mark;
                Ok(())
            }
            PatternKind::Object { props, rest } => {
                let mark = self.regs;
                self.op(Op::RequireCoercible);
                let obj = self.temp();
                self.emit(Op::Star, &[obj as u32]);
                let keys = if rest.is_some() {
                    let k = self.temp();
                    self.emit(Op::CreateArray, &[0]);
                    self.emit(Op::Star, &[k as u32]);
                    Some(k)
                } else {
                    None
                };
                for pp in props.iter() {
                    let pre;
                    match &pp.key {
                        PropKey::Computed(e) => {
                            let kr = self.temp();
                            self.expr(e)?;
                            self.op(Op::ToKey);
                            self.emit(Op::Star, &[kr as u32]);
                            if let Some(ks) = keys {
                                self.emit(Op::ArrayPush, &[ks as u32]);
                            }
                            pre = if decl.is_none() { self.pre_ref(&pp.value)? } else { None };
                            self.emit(Op::Ldar, &[kr as u32]);
                            let ic = self.ic();
                            self.emit(Op::GetKeyed, &[obj as u32, ic]);
                        }
                        key => {
                            let k = self.prop_key_const(key);
                            if let Some(ks) = keys {
                                self.emit(Op::LdaConst, &[k]);
                                self.emit(Op::ArrayPush, &[ks as u32]);
                            }
                            pre = if decl.is_none() { self.pre_ref(&pp.value)? } else { None };
                            let ic = self.ic();
                            self.pos(p.span.start);
                            self.emit(Op::GetNamed, &[obj as u32, k, ic]);
                        }
                    }
                    self.element(&pp.value, decl, pre)?;
                }
                if let (Some(r), Some(ks)) = (rest, keys) {
                    let target = self.temp();
                    self.emit(Op::CreateObject, &[0]);
                    self.emit(Op::Star, &[target as u32]);
                    let pre = if decl.is_none() { self.pre_ref(r)? } else { None };
                    self.emit(Op::Ldar, &[obj as u32]);
                    self.emit(Op::CopyData, &[target as u32, ks as u32]);
                    self.emit(Op::Ldar, &[target as u32]);
                    self.element(r, decl, pre)?;
                }
                self.regs = mark;
                Ok(())
            }
        }
    }

    /// 代入の分割の対象が a.b / a[b] なら、値を取り出す前に参照を評価しておく
    fn pre_ref(&mut self, p: &Pattern) -> CResult<Option<RefPlace>> {
        let mut p = p;
        while let PatternKind::Default { target, .. } = &p.kind {
            p = target;
        }
        match &p.kind {
            PatternKind::Expr(e) if matches!(e.kind, ExprKind::Member { .. }) => Ok(Some(self.reference(e)?)),
            _ => Ok(None),
        }
    }

    /// 取り出した値（acc）を対象に入れる。pre は評価済みの参照
    fn element(&mut self, p: &Pattern, decl: Option<Decl>, pre: Option<RefPlace>) -> CResult {
        let Some(r) = pre else { return self.pattern(p, decl) };
        match &p.kind {
            PatternKind::Default { target, value } => {
                let done = self.label();
                self.jump(Op::JumpIfNotUndefined, done);
                self.expr_named(value, pattern_ident(target))?;
                self.bind(done);
                self.element(target, decl, Some(r))
            }
            _ => self.write_ref(&r),
        }
    }

    /// acc の値を a.b / a[b] に代入する
    fn assign_to_expr(&mut self, e: &Expr) -> CResult {
        let mark = self.regs;
        if let ExprKind::Call { .. } = e.kind {
            self.expr(e)?;
            let k = self.name("Invalid left-hand side in assignment");
            self.emit(Op::ThrowError, &[1, k]);
            return Ok(());
        }
        let val = self.temp();
        self.emit(Op::Star, &[val as u32]);
        match &e.kind {
            ExprKind::Member { object, prop, .. } => {
                if let ExprKind::Super = object.kind {
                    let key = self.temps(2);
                    self.super_ref(prop, key)?;
                    self.emit(Op::Ldar, &[val as u32]);
                    self.emit(Op::SetSuper, &[key as u32, val as u32]);
                    self.regs = mark;
                    return Ok(());
                }
                let obj = self.temp();
                self.expr(object)?;
                self.emit(Op::Star, &[obj as u32]);
                match prop {
                    MemberProp::Name(n) => {
                        let k = self.key_const(n);
                        let ic = self.ic();
                        self.emit(Op::Ldar, &[val as u32]);
                        self.pos(e.span.start);
                        self.emit(Op::SetNamed, &[obj as u32, k, ic]);
                    }
                    MemberProp::Computed(x) => {
                        let key = self.temp();
                        self.expr(x)?;
                        self.emit(Op::Star, &[key as u32]);
                        self.emit(Op::Ldar, &[val as u32]);
                        let ic = self.ic();
                        self.pos(e.span.start);
                        self.emit(Op::SetKeyed, &[obj as u32, key as u32, ic]);
                    }
                    MemberProp::Private(n) => {
                        let key = self.temp();
                        let name = alloc::format!("#{}", n);
                        self.load_name(&name, e.span.start)?;
                        self.emit(Op::Star, &[key as u32]);
                        self.emit(Op::Ldar, &[val as u32]);
                        self.emit(Op::SetPrivate, &[obj as u32, key as u32]);
                    }
                }
            }
            _ => return self.err(e.span, "Invalid assignment target"),
        }
        self.regs = mark;
        Ok(())
    }

    /// 文字列・数のキーの定数（計算するキーは除く）
    pub(crate) fn prop_key_const(&mut self, key: &PropKey) -> u32 {
        match key {
            PropKey::Name(n) => self.key_const(n),
            PropKey::Str(s) => {
                let k = self.str_const(s);
                let v = self.code.consts[k as usize];
                let v = self.vm.str_key(v);
                self.konst(v)
            }
            PropKey::Num(n) => {
                let mut s = String::new();
                crate::string::number_to_string(*n, &mut s);
                self.key_const(&s)
            }
            PropKey::BigInt(b) => self.key_const(b),
            PropKey::Computed(_) | PropKey::Private(_) => unreachable!(),
        }
    }
}

/// 既定値の関数に名前をつけるため（`a = function(){}` の a）
pub(crate) fn pattern_ident<'a>(p: &'a Pattern) -> Option<&'a str> {
    match &p.kind {
        PatternKind::Ident(n) => Some(n),
        _ => None,
    }
}
