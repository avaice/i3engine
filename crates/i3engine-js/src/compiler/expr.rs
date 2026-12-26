//! 式

use super::*;

impl Compiler<'_, '_> {
    pub(crate) fn expr(&mut self, e: &Expr) -> CResult {
        self.expr_named(e, None)
    }

    /// 結果を新しいレジスタに
    pub(crate) fn expr_reg(&mut self, e: &Expr) -> CResult<u16> {
        let r = self.temp();
        self.expr(e)?;
        self.emit(Op::Star, &[r as u32]);
        Ok(r)
    }

    /// name は無名の関数・クラスにつける名前
    pub(crate) fn expr_named(&mut self, e: &Expr, name: Option<&str>) -> CResult {
        match &e.kind {
            ExprKind::Ident(n) => self.load_name(n, e.span.start),
            ExprKind::This => self.load_this(),
            ExprKind::Super => self.err(e.span, "'super' keyword unexpected here"),
            ExprKind::Null => Ok(self.op(Op::LdaNull)),
            ExprKind::Bool(b) => Ok(self.op(if *b { Op::LdaTrue } else { Op::LdaFalse })),
            ExprKind::Num(n) => {
                self.number(*n);
                Ok(())
            }
            ExprKind::BigInt(digits) => {
                let v = crate::builtins::bigint::parse_decimal(self.vm, digits);
                let k = self.konst(v);
                self.emit(Op::LdaConst, &[k]);
                Ok(())
            }
            ExprKind::Str(s) => {
                let k = self.str_const(s);
                self.emit(Op::LdaConst, &[k]);
                Ok(())
            }
            ExprKind::Regex { pattern, flags } => {
                // 早期エラー: 正しくなければここで SyntaxError。コンパイル結果は表に残るので、実行時に使い回す
                let (pv, fv) = (self.vm.intern_str(pattern), self.vm.intern_str(flags));
                if let Err(ex) = crate::builtins::regexp::compile(self.vm, pv, fv) {
                    let t = self.vm.error_text(ex);
                    return self.err(e.span, t.strip_prefix("SyntaxError: ").unwrap_or(&t));
                }
                let p = self.name(pattern);
                let f = self.name(flags);
                self.pos(e.span.start);
                self.emit(Op::CreateRegExp, &[p, f]);
                Ok(())
            }
            ExprKind::Template(t) => self.template(t),
            ExprKind::TaggedTemplate { tag, quasi } => self.tagged_template(tag, quasi, e.span),
            ExprKind::Array(items) => self.array_literal(items),
            ExprKind::Object(props) => self.object_literal(props),
            ExprKind::Function(f) => {
                let code = self.function_code(f, name)?;
                let k = self.konst(code);
                self.emit(Op::CreateClosure, &[k]);
                Ok(())
            }
            ExprKind::Class(c) => self.class(c, name),
            ExprKind::Unary { op, arg } => self.unary(*op, arg, e.span),
            ExprKind::Update { op, prefix, target } => self.update(*op, *prefix, target),
            ExprKind::Binary { op, left, right } => {
                let mark = self.regs;
                // 左がレジスタの変数で、右がそれを書き換えないなら、写さずにそのまま使う
                if let Some(r) = self.local_reg(left) {
                    if !may_assign(right) {
                        self.expr(right)?;
                        self.pos(e.span.start);
                        self.binary(*op, r, fresh_right(right));
                        return Ok(());
                    }
                }
                let l = self.expr_reg(left)?;
                self.expr(right)?;
                self.pos(e.span.start);
                let left = if makes_number(left) { FRESH_LEFT } else { 0 };
                self.binary(*op, l, left | fresh_right(right));
                self.regs = mark;
                Ok(())
            }
            ExprKind::Logical { op, left, right } => {
                self.expr(left)?;
                let end = self.label();
                match op {
                    LogicalOp::And => self.jump(Op::JumpIfFalse, end),
                    LogicalOp::Or => self.jump(Op::JumpIfTrue, end),
                    LogicalOp::Nullish => self.jump(Op::JumpIfNotNullish, end),
                }
                self.expr(right)?;
                self.bind(end);
                Ok(())
            }
            ExprKind::PrivateIn { name: n, right } => {
                let mark = self.regs;
                let key = self.temp();
                let pn = alloc::format!("#{}", n);
                self.load_name(&pn, e.span.start)?;
                self.emit(Op::Star, &[key as u32]);
                self.expr(right)?;
                self.emit(Op::HasPrivate, &[key as u32]);
                self.regs = mark;
                Ok(())
            }
            ExprKind::Assign { op, target, value } => self.assign(*op, target, value, e.span),
            ExprKind::Cond { test, then, otherwise } => {
                let other = self.label();
                let end = self.label();
                self.expr(test)?;
                self.jump(Op::JumpIfFalse, other);
                self.expr_named(then, name)?;
                self.jump(Op::Jump, end);
                self.bind(other);
                self.expr_named(otherwise, name)?;
                self.bind(end);
                Ok(())
            }
            ExprKind::Call { callee, args, optional } => self.call(callee, args, *optional, e.span),
            ExprKind::New { callee, args } => {
                let mark = self.regs;
                let f = self.expr_reg(callee)?;
                if args.iter().any(|a| matches!(a, Element::Spread(_))) {
                    let arr = self.spread_args(args)?;
                    self.pos(e.span.start);
                    self.emit(Op::NewSpread, &[f as u32, arr as u32]);
                } else {
                    let (first, n) = self.args(args)?;
                    self.pos(e.span.start);
                    self.emit(Op::New, &[f as u32, first as u32, n as u32]);
                }
                self.regs = mark;
                Ok(())
            }
            ExprKind::Member { object, prop, optional } => {
                if let ExprKind::Super = object.kind {
                    let mark = self.regs;
                    let key = self.temps(2);
                    self.super_ref(prop, key)?;
                    self.emit(Op::GetSuper, &[key as u32]);
                    self.regs = mark;
                    return Ok(());
                }
                self.expr(object)?;
                if *optional {
                    let end = *self.chain_ends.last().ok_or("optional chain")?;
                    self.jump(Op::JumpIfNullish, end);
                }
                self.member_of_acc(prop, e.span)
            }
            ExprKind::OptionalChain(inner) => {
                let end = self.label();
                let over = self.label();
                self.chain_ends.push(end);
                self.expr(inner)?;
                self.chain_ends.pop();
                self.jump(Op::Jump, over);
                self.bind(end);
                self.op(Op::LdaUndefined);
                self.bind(over);
                Ok(())
            }
            ExprKind::Seq(xs) => {
                for x in xs {
                    self.expr(x)?;
                }
                Ok(())
            }
            ExprKind::Yield { arg, delegate } => {
                if *delegate {
                    return self.yield_star(arg.as_ref().unwrap());
                }
                match arg {
                    Some(a) => self.expr(a)?,
                    None => self.op(Op::LdaUndefined),
                }
                if self.is_async {
                    // async ジェネレータの yield は値を await してから
                    self.emit(Op::Suspend, &[1]);
                }
                self.emit(Op::Suspend, &[0]);
                Ok(())
            }
            ExprKind::Await(arg) => {
                self.has_tla |= self.module_top;
                self.expr(arg)?;
                self.emit(Op::Suspend, &[1]);
                Ok(())
            }
            ExprKind::NewTarget => {
                if self.is_arrow {
                    self.load_name("%newtarget", e.span.start)
                } else {
                    Ok(self.op(Op::LdaNewTarget))
                }
            }
            ExprKind::ImportMeta => Ok(self.op(Op::ImportMeta)),
            ExprKind::Import { source, options, phase } => {
                let mark = self.regs;
                let r = self.temps(1);
                self.expr(source)?;
                self.emit(Op::Star, &[r as u32]);
                match options {
                    Some(o) => self.expr(o)?,
                    None => self.op(Op::LdaUndefined),
                }
                self.emit(Op::ImportCall, &[r as u32, *phase as u32]);
                self.regs = mark;
                Ok(())
            }
        }
    }

    fn number(&mut self, n: f64) {
        let i = n as i32;
        if i as f64 == n && !(n == 0.0 && n.is_sign_negative()) {
            if i == 0 {
                self.op(Op::LdaZero);
            } else {
                self.emit(Op::LdaSmi, &[i as u32]);
            }
        } else {
            let v = self.vm.number(n);
            let k = self.konst(v);
            self.emit(Op::LdaConst, &[k]);
        }
    }

    pub(crate) fn load_this(&mut self) -> CResult {
        // アローと、this を環境に置く派生クラスの constructor は環境から読む
        // （super() の前は穴なので確かめる）
        let from_ctx = self.is_arrow || (self.captured.contains("%this") && !self.script && self.kind == FunctionKind::DerivedConstructor);
        if from_ctx {
            if let Ref::Ctx { depth, slot, .. } = self.resolve("%this", 0) {
                let k = self.name("this");
                self.emit(Op::LdaCtxChecked, &[depth as u32, slot as u32, k]);
                return Ok(());
            }
            if let Ref::Global = self.resolve("%this", 0) {
                // どの関数の中でもない（スクリプトの最上位のアロー関数）: 大域の this
                return Ok(self.op(Op::LdaGlobalThis));
            }
            return self.load_name("%this", 0);
        }
        Ok(self.op(Op::LdaThis))
    }

    /// acc のオブジェクトの prop を読む
    fn member_of_acc(&mut self, prop: &MemberProp, span: Span) -> CResult {
        match prop {
            MemberProp::Name(n) => {
                let k = self.key_const(n);
                let ic = self.ic();
                self.pos(span.start);
                self.emit(Op::GetNamedAcc, &[k, ic]);
            }
            MemberProp::Computed(x) => {
                let mark = self.regs;
                let obj = self.temp();
                self.emit(Op::Star, &[obj as u32]);
                self.expr(x)?;
                let ic = self.ic();
                self.pos(span.start);
                self.emit(Op::GetKeyed, &[obj as u32, ic]);
                self.regs = mark;
            }
            MemberProp::Private(n) => {
                let mark = self.regs;
                let obj = self.temp();
                self.emit(Op::Star, &[obj as u32]);
                let key = self.temp();
                let pn = alloc::format!("#{}", n);
                self.load_name(&pn, span.start)?;
                self.emit(Op::Star, &[key as u32]);
                self.pos(span.start);
                self.emit(Op::GetPrivate, &[obj as u32, key as u32]);
                self.regs = mark;
            }
        }
        Ok(())
    }

    /// super.x / super[x]: this を確かめ、キー（ToPropertyKey の前）を R、親のオブジェクトを R+1 に置く
    pub(crate) fn super_ref(&mut self, prop: &MemberProp, key: u16) -> CResult {
        self.load_this()?;
        match prop {
            MemberProp::Name(n) => {
                let k = self.key_const(n);
                self.emit(Op::LdaConst, &[k]);
            }
            MemberProp::Computed(x) => self.expr(x)?,
            MemberProp::Private(_) => return Err("Unexpected private field".to_string()),
        }
        self.emit(Op::Star, &[key as u32]);
        self.op(Op::GetSuperBase);
        self.emit(Op::Star, &[key as u32 + 1]);
        Ok(())
    }

    /// fresh は、使い捨ての値の側の印（FRESH_LEFT、FRESH_RIGHT）
    pub(crate) fn binary(&mut self, op: BinaryOp, l: u16, fresh: u32) {
        let r = l as u32;
        match op {
            BinaryOp::Add => self.emit(Op::Add, &[r, fresh]),
            BinaryOp::Sub => self.emit(Op::Sub, &[r, fresh]),
            BinaryOp::Mul => self.emit(Op::Mul, &[r, fresh]),
            BinaryOp::Div => self.emit(Op::Div, &[r, fresh]),
            BinaryOp::Mod => self.emit(Op::Mod, &[r, fresh]),
            BinaryOp::Exp => self.emit(Op::Exp, &[r, fresh]),
            BinaryOp::BitAnd => self.emit(Op::BitAnd, &[r, fresh]),
            BinaryOp::BitOr => self.emit(Op::BitOr, &[r, fresh]),
            BinaryOp::BitXor => self.emit(Op::BitXor, &[r, fresh]),
            BinaryOp::Shl => self.emit(Op::Shl, &[r, fresh]),
            BinaryOp::Shr => self.emit(Op::Shr, &[r, fresh]),
            BinaryOp::UShr => self.emit(Op::UShr, &[r, fresh]),
            BinaryOp::Eq => self.emit(Op::Eq, &[r]),
            BinaryOp::NotEq => self.emit(Op::NotEq, &[r]),
            BinaryOp::StrictEq => self.emit(Op::StrictEq, &[r]),
            BinaryOp::StrictNotEq => self.emit(Op::StrictNotEq, &[r]),
            BinaryOp::Lt => self.emit(Op::Lt, &[r]),
            BinaryOp::LtEq => self.emit(Op::Le, &[r]),
            BinaryOp::Gt => self.emit(Op::Gt, &[r]),
            BinaryOp::GtEq => self.emit(Op::Ge, &[r]),
            BinaryOp::In => self.emit(Op::In, &[r]),
            BinaryOp::Instanceof => self.emit(Op::InstanceOf, &[r]),
        }
    }

    fn unary(&mut self, op: UnaryOp, arg: &Expr, span: Span) -> CResult {
        match op {
            UnaryOp::Typeof => {
                if let ExprKind::Ident(n) = &arg.kind {
                    let mark = self.regs;
                    let pre = self.find_with(n);
                    let (st, end) = (self.label(), self.label());
                    if let Some(r) = pre {
                        self.emit(Op::JumpIfNoWith, &[r as u32, st.0 as u32]);
                        let k = self.name(n);
                        self.emit(Op::WithGet, &[r as u32, k]);
                        self.op(Op::Typeof);
                        self.jump(Op::Jump, end);
                        self.bind(st);
                    }
                    if let Ref::Global = self.resolve(n, arg.span.start) {
                        let done = self.dyn_probe(n, Op::DynGet, u16::MAX);
                        let k = self.name(n);
                        let ic = self.ic();
                        self.emit(Op::LdaGlobalTypeof, &[k, ic]);
                        if let Some(l) = done {
                            self.bind(l);
                        }
                        self.op(Op::Typeof);
                    } else {
                        self.load_static(n, arg.span.start)?;
                        self.op(Op::Typeof);
                    }
                    if pre.is_some() {
                        self.bind(end);
                    }
                    self.regs = mark;
                    return Ok(());
                }
                self.expr(arg)?;
                self.op(Op::Typeof);
            }
            UnaryOp::Delete => return self.delete(arg, span),
            UnaryOp::Void => {
                self.expr(arg)?;
                self.op(Op::LdaUndefined);
            }
            UnaryOp::Not => {
                self.expr(arg)?;
                self.op(Op::Not);
            }
            UnaryOp::Minus => {
                if let ExprKind::Num(n) = arg.kind {
                    self.number(-n);
                    return Ok(());
                }
                self.expr(arg)?;
                self.op(Op::Negate);
            }
            UnaryOp::Plus => {
                self.expr(arg)?;
                self.unary_plus();
            }
            UnaryOp::BitNot => {
                self.expr(arg)?;
                self.op(Op::BitNot);
            }
        }
        Ok(())
    }

    /// +x は ToNumber。1 * x と同じ（BigInt なら TypeError）
    fn unary_plus(&mut self) {
        let mark = self.regs;
        let r = self.temp();
        self.emit(Op::Star, &[r as u32]);
        self.emit(Op::LdaSmi, &[1]);
        self.emit(Op::Mul, &[r as u32, 0]);
        self.regs = mark;
    }

    fn delete(&mut self, arg: &Expr, _span: Span) -> CResult {
        let mark = self.regs;
        match &arg.kind {
            ExprKind::Member { object, prop, optional } if !matches!(object.kind, ExprKind::Super) => {
                let obj = self.expr_reg(object)?;
                if *optional {
                    let end = *self.chain_ends.last().ok_or("optional chain")?;
                    self.emit(Op::Ldar, &[obj as u32]);
                    self.jump(Op::JumpIfNullish, end);
                }
                match prop {
                    MemberProp::Name(n) => {
                        let k = self.key_const(n);
                        self.emit(Op::LdaConst, &[k]);
                    }
                    MemberProp::Computed(x) => {
                        self.expr(x)?;
                        self.op(Op::ToKey);
                    }
                    MemberProp::Private(_) => return self.err(arg.span, "Private fields can not be deleted"),
                }
                self.emit(Op::Delete, &[obj as u32]);
            }
            ExprKind::OptionalChain(inner) => {
                let end = self.label();
                let over = self.label();
                self.chain_ends.push(end);
                self.delete(inner, _span)?;
                self.chain_ends.pop();
                self.jump(Op::Jump, over);
                self.bind(end);
                self.op(Op::LdaTrue);
                self.bind(over);
            }
            ExprKind::Ident(n) => {
                let pre = self.find_with(n);
                let (st, end) = (self.label(), self.label());
                if let Some(r) = pre {
                    self.emit(Op::JumpIfNoWith, &[r as u32, st.0 as u32]);
                    let k = self.name(n);
                    self.emit(Op::WithDelete, &[r as u32, k]);
                    self.jump(Op::Jump, end);
                    self.bind(st);
                }
                let resolved = self.resolve(n, arg.span.start);
                let done = self.dyn_probe(n, Op::DynDelete, Self::dyn_limit(&resolved));
                match resolved {
                    Ref::Global => {
                        let k = self.name(n);
                        self.emit(Op::LdaConst, &[k]);
                        self.emit(Op::Delete, &[0xffff]);
                    }
                    _ => self.op(Op::LdaFalse),
                }
                if let Some(l) = done {
                    self.bind(l);
                }
                if pre.is_some() {
                    self.bind(end);
                }
            }
            _ => {
                self.expr(arg)?;
                self.op(Op::LdaTrue);
            }
        }
        self.regs = mark;
        Ok(())
    }

    /// 参照（読み書きする場所）を評価しておく
    pub(crate) fn reference(&mut self, target: &Expr) -> CResult<RefPlace> {
        match &target.kind {
            ExprKind::Ident(n) => match self.find_with(n) {
                Some(r) => Ok(RefPlace::DynName(n.to_string(), target.span.start, r)),
                None => Ok(RefPlace::Name(n.to_string(), target.span.start)),
            },
            ExprKind::Member { object, prop, .. } => {
                if let ExprKind::Super = object.kind {
                    let key = self.temps(2);
                    self.super_ref(prop, key)?;
                    return Ok(RefPlace::Super(key));
                }
                let obj = self.expr_reg(object)?;
                match prop {
                    MemberProp::Name(n) => {
                        let k = self.key_const(n);
                        Ok(RefPlace::Named(obj, k, target.span.start))
                    }
                    MemberProp::Computed(x) => {
                        let key = self.temp();
                        self.expr(x)?;
                        self.emit(Op::Star, &[key as u32]);
                        Ok(RefPlace::Keyed(obj, key, target.span.start))
                    }
                    MemberProp::Private(n) => {
                        let key = self.temp();
                        let pn = alloc::format!("#{}", n);
                        self.load_name(&pn, target.span.start)?;
                        self.emit(Op::Star, &[key as u32]);
                        Ok(RefPlace::Private(obj, key))
                    }
                }
            }
            ExprKind::Call { .. } => {
                // 非 strict の関数呼び出しは、呼んでから ReferenceError
                self.expr(target)?;
                let k = self.name("Invalid left-hand side in assignment");
                self.emit(Op::ThrowError, &[1, k]);
                Ok(RefPlace::Name(String::from("undefined"), target.span.start))
            }
            _ => self.err(target.span, "Invalid left-hand side in assignment"),
        }
    }

    fn reference_of_pattern(&mut self, p: &Pattern) -> CResult<RefPlace> {
        match &p.kind {
            PatternKind::Ident(n) => match self.find_with(n) {
                Some(r) => Ok(RefPlace::DynName(n.to_string(), p.span.start, r)),
                None => Ok(RefPlace::Name(n.to_string(), p.span.start)),
            },
            PatternKind::Expr(e) => self.reference(e),
            _ => self.err(p.span, "Invalid left-hand side in assignment"),
        }
    }

    /// 読んでから書く参照のキーを、一度だけ ToPropertyKey にしておく（基底が null なら先に TypeError）
    fn coerce_key(&mut self, r: &RefPlace) {
        match r {
            RefPlace::Keyed(obj, key, _) => {
                self.emit(Op::Ldar, &[*key as u32]);
                self.emit(Op::ToKeyOf, &[*obj as u32]);
                self.emit(Op::Star, &[*key as u32]);
            }
            RefPlace::Super(key) => {
                self.emit(Op::Ldar, &[*key as u32]);
                self.op(Op::ToKey);
                self.emit(Op::Star, &[*key as u32]);
            }
            _ => {}
        }
    }

    fn read_ref(&mut self, r: &RefPlace) -> CResult {
        match r {
            RefPlace::Name(n, at) => self.load_static(n, *at)?,
            RefPlace::DynName(n, at, r) => {
                let (st, end) = (self.label(), self.label());
                self.emit(Op::JumpIfNoWith, &[*r as u32, st.0 as u32]);
                let k = self.name(n);
                self.emit(Op::WithGet, &[*r as u32, k]);
                self.jump(Op::Jump, end);
                self.bind(st);
                self.load_static(n, *at)?;
                self.bind(end);
            }
            RefPlace::Named(obj, k, at) => {
                let ic = self.ic();
                self.pos(*at);
                self.emit(Op::GetNamed, &[*obj as u32, *k, ic]);
            }
            RefPlace::Keyed(obj, key, at) => {
                self.emit(Op::Ldar, &[*key as u32]);
                let ic = self.ic();
                self.pos(*at);
                self.emit(Op::GetKeyed, &[*obj as u32, ic]);
            }
            RefPlace::Private(obj, key) => {
                self.emit(Op::GetPrivate, &[*obj as u32, *key as u32]);
            }
            RefPlace::Super(key) => {
                self.emit(Op::GetSuper, &[*key as u32]);
            }
        }
        Ok(())
    }

    pub(crate) fn write_ref(&mut self, r: &RefPlace) -> CResult {
        match r {
            RefPlace::Name(n, at) => self.assign_static(n, *at)?,
            RefPlace::DynName(n, at, r) => self.assign_dyn(n, *at, *r)?,
            RefPlace::Named(obj, k, at) => {
                let ic = self.ic();
                self.pos(*at);
                self.emit(Op::SetNamed, &[*obj as u32, *k, ic]);
            }
            RefPlace::Keyed(obj, key, at) => {
                let ic = self.ic();
                self.pos(*at);
                self.emit(Op::SetKeyed, &[*obj as u32, *key as u32, ic]);
            }
            RefPlace::Private(obj, key) => self.emit(Op::SetPrivate, &[*obj as u32, *key as u32]),
            RefPlace::Super(key) => {
                let mark = self.regs;
                let v = self.temp();
                self.emit(Op::Star, &[v as u32]);
                self.emit(Op::SetSuper, &[*key as u32, v as u32]);
                self.emit(Op::Ldar, &[v as u32]);
                self.regs = mark;
            }
        }
        Ok(())
    }

    /// TDZ の検査が要らないレジスタの変数
    pub(crate) fn local_reg(&mut self, e: &Expr) -> Option<u16> {
        if let ExprKind::Ident(n) = &e.kind {
            if let Ref::Reg { r, check: false, decl } = self.resolve(n, e.span.start).with_none(self.with_limit(n)) {
                if decl != Decl::Const && decl != Decl::FnName {
                    return Some(r);
                }
                return Some(r);
            }
        }
        None
    }

    /// 値を使わない式（式文、for の更新）
    pub(crate) fn expr_discard(&mut self, e: &Expr) -> CResult {
        if let ExprKind::Update { op, target, .. } = &e.kind {
            if let ExprKind::Ident(n) = &target.kind {
                if let Ref::Reg { r, check: false, decl } = self.resolve(n, target.span.start).with_none(self.with_limit(n)) {
                    if decl != Decl::Const && decl != Decl::FnName {
                        self.emit(Op::Ldar, &[r as u32]);
                        self.op(if *op == UpdateOp::Inc { Op::Inc } else { Op::Dec });
                        self.emit(Op::Star, &[r as u32]);
                        return Ok(());
                    }
                }
            }
        }
        self.expr(e)
    }

    fn update(&mut self, op: UpdateOp, prefix: bool, target: &Expr) -> CResult {
        let mark = self.regs;
        let r = self.reference(target)?;
        self.coerce_key(&r);
        self.read_ref(&r)?;
        self.op(Op::ToNumeric);
        let old = if prefix {
            None
        } else {
            let o = self.temp();
            self.emit(Op::Star, &[o as u32]);
            Some(o)
        };
        self.op(if op == UpdateOp::Inc { Op::Inc } else { Op::Dec });
        self.write_ref(&r)?;
        if let Some(o) = old {
            self.emit(Op::Ldar, &[o as u32]);
        }
        self.regs = mark;
        Ok(())
    }

    fn assign(&mut self, op: AssignOp, target: &Pattern, value: &Expr, span: Span) -> CResult {
        let mark = self.regs;
        match op {
            AssignOp::Assign => match &target.kind {
                PatternKind::Ident(n) => {
                    let early = self.strict
                        && !matches!(value.kind, ExprKind::Ident(_) | ExprKind::This | ExprKind::Null | ExprKind::Bool(_) | ExprKind::Str(_))
                        && matches!(self.resolve(n, target.span.start), Ref::Global);
                    let has = if early {
                        let k = self.name(n);
                        self.emit(Op::GlobalHas, &[k]);
                        let r = self.temp();
                        self.emit(Op::Star, &[r as u32]);
                        Some(r)
                    } else {
                        None
                    };
                    let pre = self.find_with(n);
                    let dflag = self.dyn_pre(n, target.span.start);
                    self.expr_named(value, Some(n))?;
                    if let Some(r) = has {
                        let ok = self.label();
                        let v = self.temp();
                        self.emit(Op::Star, &[v as u32]);
                        self.emit(Op::Ldar, &[r as u32]);
                        self.jump(Op::JumpIfTrue, ok);
                        let k = self.name(&alloc::format!("{} is not defined", n));
                        self.emit(Op::ThrowError, &[1, k]);
                        self.bind(ok);
                        self.emit(Op::Ldar, &[v as u32]);
                    }
                    self.ev.skip_flag = dflag;
                    match pre {
                        Some(r) => self.assign_dyn(n, target.span.start, r)?,
                        None => self.assign_static(n, target.span.start)?,
                    }
                    self.ev.skip_flag = None;
                }
                PatternKind::Expr(e) => {
                    let r = self.reference(e)?;
                    self.expr(value)?;
                    self.write_ref(&r)?;
                }
                _ => {
                    self.expr(value)?;
                    let v = self.temp();
                    self.emit(Op::Star, &[v as u32]);
                    self.assign_pattern(target)?;
                    self.emit(Op::Ldar, &[v as u32]);
                }
            },
            AssignOp::Binary(bop) if matches!(&target.kind, PatternKind::Ident(_)) && !may_assign(value) && {
                let PatternKind::Ident(n) = &target.kind else { unreachable!() };
                self.with_limit(n).is_none() && matches!(self.resolve(n, target.span.start), Ref::Reg { check: false, decl: Decl::Var | Decl::Let | Decl::Param, .. })
            } => {
                let PatternKind::Ident(n) = &target.kind else { unreachable!() };
                let Ref::Reg { r, .. } = self.resolve(n, target.span.start) else { unreachable!() };
                self.expr(value)?;
                self.pos(span.start);
                self.binary(bop, r, fresh_right(value));
                self.emit(Op::Star, &[r as u32]);
            }
            AssignOp::Binary(bop) => {
                let r = self.reference_of_pattern(target)?;
                self.coerce_key(&r);
                let dflag = self.dyn_pre_ref(&r);
                self.read_ref(&r)?;
                let l = self.temp();
                self.emit(Op::Star, &[l as u32]);
                self.expr(value)?;
                self.pos(span.start);
                self.binary(bop, l, fresh_right(value));
                self.ev.skip_flag = dflag;
                self.write_ref(&r)?;
                self.ev.skip_flag = None;
            }
            AssignOp::Logical(lop) => {
                let r = self.reference_of_pattern(target)?;
                self.coerce_key(&r);
                let dflag = self.dyn_pre_ref(&r);
                self.read_ref(&r)?;
                let end = self.label();
                match lop {
                    LogicalOp::And => self.jump(Op::JumpIfFalse, end),
                    LogicalOp::Or => self.jump(Op::JumpIfTrue, end),
                    LogicalOp::Nullish => self.jump(Op::JumpIfNotNullish, end),
                }
                let name = match &r {
                    RefPlace::Name(n, _) | RefPlace::DynName(n, _, _) => Some(n.clone()),
                    _ => None,
                };
                self.expr_named(value, name.as_deref())?;
                self.ev.skip_flag = dflag;
                self.write_ref(&r)?;
                self.ev.skip_flag = None;
                self.bind(end);
            }
        }
        self.regs = mark;
        Ok(())
    }

    // ---- 呼び出し ----

    /// 引数を続いたレジスタに。(最初のレジスタ, 個数)
    pub(crate) fn args(&mut self, args: &[Element]) -> CResult<(u16, u16)> {
        let first = self.temps(args.len() as u16);
        for (i, a) in args.iter().enumerate() {
            let Element::Expr(x) = a else { unreachable!() };
            let save = self.regs;
            self.expr(x)?;
            self.regs = save;
            self.emit(Op::Star, &[first as u32 + i as u32]);
        }
        Ok((first, args.len() as u16))
    }

    /// スプレッドを含む引数を配列に
    pub(crate) fn spread_args(&mut self, args: &[Element]) -> CResult<u16> {
        let arr = self.temp();
        self.emit(Op::CreateArray, &[0]);
        self.emit(Op::Star, &[arr as u32]);
        for a in args {
            let save = self.regs;
            match a {
                Element::Expr(x) => {
                    self.expr(x)?;
                    self.emit(Op::ArrayPush, &[arr as u32]);
                }
                Element::Spread(x) => {
                    self.expr(x)?;
                    self.emit(Op::ArraySpread, &[arr as u32]);
                }
            }
            self.regs = save;
        }
        Ok(arr)
    }

    fn call(&mut self, callee: &Expr, args: &[Element], optional: bool, span: Span) -> CResult {
        let mark = self.regs;
        if let ExprKind::Super = callee.kind {
            // 親の constructor を先に決め、引数を評価してから作る。this の束縛のあとでフィールドを初期化する
            let fr = self.temp();
            if self.is_arrow {
                self.load_name("%func", span.start)?;
            } else {
                self.op(Op::LdaFunction);
            }
            self.emit(Op::Star, &[fr as u32]);
            let cr = self.temp();
            self.emit(Op::GetSuperCtor, &[fr as u32]);
            self.emit(Op::Star, &[cr as u32]);
            let spread = args.iter().any(|a| matches!(a, Element::Spread(_)));
            let (first, n, arr) = if spread {
                (0, 0, self.spread_args(args)?)
            } else {
                let (first, n) = self.args(args)?;
                (first, n, 0)
            };
            let nr = self.temp();
            if self.is_arrow {
                self.load_name("%newtarget", span.start)?;
            } else {
                self.op(Op::LdaNewTarget);
            }
            self.emit(Op::Star, &[nr as u32]);
            self.pos(span.start);
            if spread {
                self.emit(Op::SuperConstructSpread, &[arr as u32, cr as u32, nr as u32]);
            } else {
                self.emit(Op::SuperConstruct, &[first as u32, n as u32, cr as u32, nr as u32]);
            }
            let res = self.temp();
            self.emit(Op::Star, &[res as u32]);
            let in_ctx = self.is_arrow || self.captured.contains("%this");
            if self.is_arrow {
                match self.resolve("%this", 0) {
                    Ref::Ctx { depth, slot, .. } => {
                        self.emit(Op::LdaCtx, &[depth as u32, slot as u32]);
                        self.op(Op::CheckThisUnbound);
                    }
                    _ => return self.err(span, "'super' keyword unexpected here"),
                }
            } else {
                self.op(Op::BindThis);
            }
            if in_ctx {
                self.emit(Op::Ldar, &[res as u32]);
                self.store_name("%this", 0)?;
            }
            self.emit(Op::InitFields, &[fr as u32, res as u32]);
            self.emit(Op::Ldar, &[res as u32]);
            self.regs = mark;
            return Ok(());
        }
        let f = self.temp();
        let this = self.temp();
        match &callee.kind {
            ExprKind::Member { object, prop, optional: opt } => {
                if let ExprKind::Super = object.kind {
                    self.load_this()?;
                    self.emit(Op::Star, &[this as u32]);
                    let key = self.temps(2);
                    self.super_ref(prop, key)?;
                    self.emit(Op::GetSuper, &[key as u32]);
                } else {
                    self.expr(object)?;
                    if *opt {
                        let end = *self.chain_ends.last().ok_or("optional chain")?;
                        self.jump(Op::JumpIfNullish, end);
                    }
                    self.emit(Op::Star, &[this as u32]);
                    self.member_of_acc(prop, callee.span)?;
                }
            }
            ExprKind::OptionalChain(inner) if matches!(inner.kind, ExprKind::Member { .. }) => {
                // (a?.b)() の形: 括弧で切れているので this は a
                let end = self.label();
                let over = self.label();
                self.chain_ends.push(end);
                let ExprKind::Member { object, prop, optional: opt } = &inner.kind else { unreachable!() };
                self.expr(object)?;
                if *opt {
                    self.jump(Op::JumpIfNullish, end);
                }
                self.emit(Op::Star, &[this as u32]);
                self.member_of_acc(prop, inner.span)?;
                self.chain_ends.pop();
                self.jump(Op::Jump, over);
                self.bind(end);
                self.op(Op::LdaUndefined);
                self.bind(over);
            }
            ExprKind::Ident(n) if self.with_limit(n).is_some() => {
                // with 環境で見つかったなら、this はそのオブジェクト
                let limit = self.with_limit(n).unwrap_or(u16::MAX);
                let k = self.name(n);
                self.emit(Op::WithFind, &[k, limit as u32, this as u32]);
                let (st, end) = (self.label(), self.label());
                self.emit(Op::JumpIfNoWith, &[this as u32, st.0 as u32]);
                self.emit(Op::WithGet, &[this as u32, k]);
                self.jump(Op::Jump, end);
                self.bind(st);
                self.op(Op::LdaUndefined);
                self.emit(Op::Star, &[this as u32]);
                self.load_static(n, callee.span.start)?;
                self.bind(end);
            }
            _ => {
                self.expr(callee)?;
                self.emit(Op::Star, &[f as u32]);
                self.op(Op::LdaUndefined);
                self.emit(Op::Star, &[this as u32]);
                self.emit(Op::Ldar, &[f as u32]);
            }
        }
        self.emit(Op::Star, &[f as u32]);
        if optional {
            let end = *self.chain_ends.last().ok_or("optional chain")?;
            self.jump(Op::JumpIfNullish, end);
        }
        let direct_eval = !optional && matches!(&callee.kind, ExprKind::Ident(n) if n == "eval");
        if args.iter().any(|a| matches!(a, Element::Spread(_))) {
            let arr = self.spread_args(args)?;
            self.pos(span.start);
            if direct_eval {
                let site = self.eval_site();
                self.emit(Op::CallEvalSpread, &[f as u32, arr as u32, site]);
            } else {
                self.emit(Op::CallSpread, &[f as u32, this as u32, arr as u32]);
            }
        } else {
            let (first, n) = self.args(args)?;
            self.pos(span.start);
            if direct_eval {
                let site = self.eval_site();
                self.emit(Op::CallEval, &[f as u32, first as u32, n as u32, site]);
            } else {
                self.emit(Op::Call, &[f as u32, this as u32, first as u32, n as u32]);
            }
        }
        self.regs = mark;
        Ok(())
    }

    // ---- リテラル ----

    fn template(&mut self, t: &Template) -> CResult {
        let mark = self.regs;
        let first = t.quasis[0].cooked.as_ref().ok_or("Invalid escape in template")?;
        let k = self.str_const(first);
        self.emit(Op::LdaConst, &[k]);
        if t.exprs.is_empty() {
            return Ok(());
        }
        let acc = self.temp();
        self.emit(Op::Star, &[acc as u32]);
        for (i, x) in t.exprs.iter().enumerate() {
            self.expr(x)?;
            self.op(Op::ToStringOp);
            self.emit(Op::Add, &[acc as u32, 0]);
            self.emit(Op::Star, &[acc as u32]);
            let q = t.quasis[i + 1].cooked.as_ref().ok_or("Invalid escape in template")?;
            if !matches!(q, Str::Utf8(s) if s.is_empty()) {
                let k = self.str_const(q);
                self.emit(Op::LdaConst, &[k]);
                self.emit(Op::Add, &[acc as u32, 0]);
                self.emit(Op::Star, &[acc as u32]);
            }
        }
        self.emit(Op::Ldar, &[acc as u32]);
        self.regs = mark;
        Ok(())
    }

    fn tagged_template(&mut self, tag: &Expr, quasi: &Template, span: Span) -> CResult {
        let mark = self.regs;
        // テンプレートオブジェクトはコンパイル時に作る（場所ごとに同じもの）
        let mut cooked = Vec::new();
        let mut raw = Vec::new();
        for q in quasi.quasis.iter() {
            cooked.push(match &q.cooked {
                Some(Str::Utf8(s)) => self.vm.new_str(s),
                Some(Str::Utf16(u)) => self.vm.new_str16(u),
                None => Value::UNDEFINED,
            });
            raw.push(self.vm.new_str(&q.raw));
            self.vm.roots.push(*cooked.last().unwrap());
            self.vm.roots.push(*raw.last().unwrap());
        }
        let obj = crate::builtins::array::template_object(self.vm, &cooked, &raw);
        let n = self.vm.roots.len();
        self.vm.roots.truncate(n - 2 * quasi.quasis.len());
        let k = self.konst(obj);
        let f = self.temp();
        let this = self.temp();
        match &tag.kind {
            ExprKind::Member { object, prop, .. } if !matches!(object.kind, ExprKind::Super) => {
                self.expr(object)?;
                self.emit(Op::Star, &[this as u32]);
                self.member_of_acc(prop, tag.span)?;
            }
            _ => {
                self.expr(tag)?;
                let save = self.regs;
                let tmp = self.temp();
                self.emit(Op::Star, &[tmp as u32]);
                self.op(Op::LdaUndefined);
                self.emit(Op::Star, &[this as u32]);
                self.emit(Op::Ldar, &[tmp as u32]);
                self.regs = save;
            }
        }
        self.emit(Op::Star, &[f as u32]);
        let first = self.temps(1 + quasi.exprs.len() as u16);
        self.emit(Op::LdaConst, &[k]);
        self.emit(Op::Star, &[first as u32]);
        for (i, x) in quasi.exprs.iter().enumerate() {
            let save = self.regs;
            self.expr(x)?;
            self.regs = save;
            self.emit(Op::Star, &[first as u32 + 1 + i as u32]);
        }
        self.pos(span.start);
        self.emit(Op::Call, &[f as u32, this as u32, first as u32, 1 + quasi.exprs.len() as u32]);
        self.regs = mark;
        Ok(())
    }

    fn array_literal(&mut self, items: &[Option<Element>]) -> CResult {
        let mark = self.regs;
        let arr = self.temp();
        self.emit(Op::CreateArray, &[items.len().min(u16::MAX as usize) as u32]);
        self.emit(Op::Star, &[arr as u32]);
        for it in items {
            let save = self.regs;
            match it {
                None => self.emit(Op::ArrayPushHole, &[arr as u32]),
                Some(Element::Expr(x)) => {
                    self.expr(x)?;
                    self.emit(Op::ArrayPush, &[arr as u32]);
                }
                Some(Element::Spread(x)) => {
                    self.expr(x)?;
                    self.emit(Op::ArraySpread, &[arr as u32]);
                }
            }
            self.regs = save;
        }
        self.emit(Op::Ldar, &[arr as u32]);
        self.regs = mark;
        Ok(())
    }

    fn object_literal(&mut self, props: &[Property]) -> CResult {
        let mark = self.regs;
        let obj = self.temp();
        let n = props.len().min(64) as u32;
        self.emit(Op::CreateObject, &[n]);
        self.emit(Op::Star, &[obj as u32]);
        for p in props {
            let save = self.regs;
            match p {
                Property::Init { key, value, shorthand, .. } => match key {
                    PropKey::Computed(k) => {
                        let kr = self.temp();
                        self.expr(k)?;
                        self.op(Op::ToKey);
                        self.emit(Op::Star, &[kr as u32]);
                        self.expr(value)?;
                        if is_anonymous_fn(value) {
                            self.emit(Op::SetFunctionName, &[kr as u32, 0]);
                        }
                        self.emit(Op::DefineField, &[obj as u32, kr as u32]);
                    }
                    PropKey::Name(n) if n == "__proto__" && !shorthand => {
                        self.expr(value)?;
                        self.emit(Op::SetProtoLit, &[obj as u32]);
                    }
                    PropKey::Str(Str::Utf8(s)) if s == "__proto__" => {
                        self.expr(value)?;
                        self.emit(Op::SetProtoLit, &[obj as u32]);
                    }
                    _ => {
                        let k = self.prop_key_const(key);
                        let name = key_name(key);
                        self.expr_named(value, name.as_deref())?;
                        let ic = self.ic();
                        self.emit(Op::DefineNamed, &[obj as u32, k, ic]);
                    }
                },
                Property::Method { key, kind, func, .. } => {
                    let kr = self.temp();
                    let name = match key {
                        PropKey::Computed(k) => {
                            self.expr(k)?;
                            self.op(Op::ToKey);
                            None
                        }
                        _ => {
                            let k = self.prop_key_const(key);
                            self.emit(Op::LdaConst, &[k]);
                            key_name(key).map(|n| accessor_name(kind, n))
                        }
                    };
                    self.emit(Op::Star, &[kr as u32]);
                    let code = self.function_code(func, name.as_deref())?;
                    let k = self.konst(code);
                    self.emit(Op::CreateClosure, &[k]);
                    if name.is_none() {
                        let prefix = match kind {
                            MethodKind::Get => 1,
                            MethodKind::Set => 2,
                            MethodKind::Method => 0,
                        };
                        self.emit(Op::SetFunctionName, &[kr as u32, prefix]);
                    }
                    let op = match kind {
                        MethodKind::Method => Op::DefineMethod,
                        MethodKind::Get => Op::DefineGetter,
                        MethodKind::Set => Op::DefineSetter,
                    };
                    self.emit(op, &[obj as u32, kr as u32, 1]);
                }
                Property::Spread(x) => {
                    self.expr(x)?;
                    self.emit(Op::CopyData, &[obj as u32, 0xffff]);
                }
            }
            self.regs = save;
        }
        self.emit(Op::Ldar, &[obj as u32]);
        self.regs = mark;
        Ok(())
    }

    // ---- クラス ----

    /// デコレーターの式を順に評価した配列（レジスタ）
    fn decorator_array(&mut self, decs: &[Expr]) -> CResult<u16> {
        self.emit(Op::CreateArray, &[0]);
        let arr = self.temp();
        self.emit(Op::Star, &[arr as u32]);
        for d in decs {
            self.expr(d)?;
            self.emit(Op::ArrayPush, &[arr as u32]);
        }
        Ok(arr)
    }

    /// 配列を作って、レジスタの値を順に入れる（None は undefined、Err は即値）
    fn deco_args(&mut self, items: &[Result<u16, i32>]) -> u16 {
        self.emit(Op::CreateArray, &[0]);
        let arr = self.temp();
        self.emit(Op::Star, &[arr as u32]);
        for it in items {
            match it {
                Ok(r) => self.emit(Op::Ldar, &[*r as u32]),
                Err(i) => self.emit(Op::LdaSmi, &[*i as u32]),
            };
            self.emit(Op::ArrayPush, &[arr as u32]);
        }
        arr
    }

    pub(crate) fn class(&mut self, c: &Class, name: Option<&str>) -> CResult {
        let mark = self.regs;
        let member_decs = |m: &ClassMember| match m {
            ClassMember::Method { decorators, .. } | ClassMember::Field { decorators, .. } => !decorators.is_empty(),
            ClassMember::StaticBlock(_) => false,
        };
        let has_decs = !c.decorators.is_empty() || c.members.iter().any(member_decs);
        let decorated = has_decs || c.members.iter().any(|m| matches!(m, ClassMember::Field { accessor: true, .. }));
        // クラスのデコレーターは、クラスの名前が見えない外側で評価する
        let cdecs = if c.decorators.is_empty() { 0 } else { self.decorator_array(&c.decorators)? };
        self.push_scope(false);
        let class_name = c.id.as_ref().map(|i| i.name.to_string()).or(name.map(|n| n.to_string()));
        if let Some(id) = &c.id {
            self.declare(&id.name, Decl::Const);
        }
        // 私的な名前
        let mut privates: Vec<String> = Vec::new();
        for m in c.members.iter() {
            let key = match m {
                ClassMember::Method { key, .. } | ClassMember::Field { key, .. } => key,
                ClassMember::StaticBlock(_) => continue,
            };
            if let PropKey::Private(n) = key {
                let pn = alloc::format!("#{}", n);
                if !privates.contains(&pn) {
                    privates.push(pn);
                }
            }
        }
        for p in privates.iter() {
            self.declare(p, Decl::Private);
        }
        // 計算されたフィールドのキー
        let mut field_keys = 0;
        for m in c.members.iter() {
            if let ClassMember::Field { key: PropKey::Computed(_), .. } = m {
                let n = alloc::format!("%fieldkey{}", field_keys);
                self.declare(&n, Decl::Private);
                field_keys += 1;
            }
        }
        self.open_scope_ctx();
        let saved_privates = self.privates.clone();
        self.privates.extend(privates.iter().cloned());
        for p in privates.iter() {
            let k = self.name(p);
            self.emit(Op::NewPrivateName, &[k]);
            self.store_name(p, 0)?;
        }
        if let Some(id) = &c.id {
            self.op(Op::LdaHole);
            self.store_name(&id.name, 0)?;
        }
        let sup = self.temps(2);
        let proto = sup + 1;
        match &c.super_class {
            Some(s) => self.expr(s)?,
            None => self.op(Op::LdaHole),
        }
        self.emit(Op::Star, &[sup as u32]);
        // デコレーターの状態（st, metadata, 静的な要素の列）
        let (st, meta, sfields) = if decorated {
            let st = self.temp();
            self.emit(Op::Deco, &[crate::decorators::DECO_STATE as u32, 0]);
            self.emit(Op::Star, &[st as u32]);
            let meta = self.temp();
            if has_decs {
                let a = self.deco_args(&[Ok(sup)]);
                self.emit(Op::Deco, &[crate::decorators::DECO_META as u32, a as u32]);
            } else {
                self.op(Op::LdaUndefined);
            }
            self.emit(Op::Star, &[meta as u32]);
            self.emit(Op::CreateArray, &[0]);
            let sf = self.temp();
            self.emit(Op::Star, &[sf as u32]);
            (st, meta, sf)
        } else {
            (0, 0, 0)
        };
        // 後でまとめて適用する要素: (種類, デコレーターの配列, キー, 値, フラグ, 追加先, 列)
        let mut deferred: Vec<(i32, u16, u16, u16, i32, u16, u16)> = Vec::new();
        // constructor
        let ctor = c.members.iter().find_map(|m| match m {
            ClassMember::Method { func, .. }
                if matches!(func.kind, FunctionKind::Constructor | FunctionKind::DerivedConstructor) =>
            {
                Some(func)
            }
            _ => None,
        });
        let cname = class_name.clone().unwrap_or_default();
        let code = match ctor {
            Some(f) => self.function_code(f, Some(&cname))?,
            None => self.default_ctor(c.super_class.is_some(), &cname, c.span)?,
        };
        self.vm.code_texts.insert(code, (c.span.start, c.span.end)); // toString はクラス全体
        let k = self.konst(code);
        self.emit(Op::CreateClosure, &[k]);
        self.emit(Op::CreateClass, &[sup as u32]);
        let ctor_reg = self.temp();
        self.emit(Op::Star, &[ctor_reg as u32]);
        // メソッドとフィールド
        let fields = self.temp();
        let has_instance_fields = decorated
            || c.members.iter().any(|m| {
                matches!(m, ClassMember::Field { is_static: false, .. })
                    || matches!(m, ClassMember::Method { key: PropKey::Private(_), is_static: false, .. })
            });
        if has_instance_fields {
            self.emit(Op::CreateArray, &[0]);
            self.emit(Op::Star, &[fields as u32]);
        }
        // 私的なインスタンスメソッド・アクセサは入れ物に定義し、インスタンスごとに付ける（brand）
        let private_instance: Vec<String> = {
            let mut v: Vec<String> = Vec::new();
            for m in c.members.iter() {
                if let ClassMember::Method { key: PropKey::Private(n), is_static: false, .. } = m {
                    let pn = alloc::format!("#{}", n);
                    if !v.contains(&pn) {
                        v.push(pn);
                    }
                }
            }
            v
        };
        let holder = self.temp();
        if !private_instance.is_empty() {
            self.emit(Op::CreateObject, &[0]);
            self.emit(Op::Star, &[holder as u32]);
        }
        let mut statics: Vec<(u16, Option<u16>, &ClassMember)> = Vec::new();
        let mut fk = 0;
        for m in c.members.iter() {
            let save = self.regs;
            match m {
                ClassMember::Method { key, kind, is_static, func, decorators, .. } => {
                    if matches!(func.kind, FunctionKind::Constructor | FunctionKind::DerivedConstructor) {
                        continue;
                    }
                    let private_inst = !*is_static && matches!(key, PropKey::Private(_));
                    let target = if *is_static {
                        ctor_reg
                    } else if private_inst {
                        holder
                    } else {
                        proto
                    };
                    let dreg = if decorators.is_empty() { 0 } else { self.decorator_array(decorators)? };
                    let kr = self.temp();
                    let name = self.class_key(key)?.map(|n| accessor_name(kind, n));
                    self.emit(Op::Star, &[kr as u32]);
                    let code = self.function_code(func, name.as_deref())?;
                    let k = self.konst(code);
                    self.emit(Op::CreateClosure, &[k]);
                    if name.is_none() {
                        let prefix = match kind {
                            MethodKind::Get => 1,
                            MethodKind::Set => 2,
                            MethodKind::Method => 0,
                        };
                        self.emit(Op::SetFunctionName, &[kr as u32, prefix]);
                    }
                    if !decorators.is_empty() {
                        self.emit(Op::SetHome, &[if private_inst { proto } else { target } as u32]);
                        let vr = self.temp();
                        self.emit(Op::Star, &[vr as u32]);
                        let k = match kind {
                            MethodKind::Method => 0,
                            MethodKind::Get => 1,
                            MethodKind::Set => 2,
                        };
                        let flags = *is_static as i32 | matches!(key, PropKey::Private(_)) as i32 * 2;
                        deferred.push((k, dreg, kr, vr, flags, target, 0));
                        continue;
                    }
                    let op = match kind {
                        MethodKind::Method => Op::DefineMethod,
                        MethodKind::Get => Op::DefineGetter,
                        MethodKind::Set => Op::DefineSetter,
                    };
                    if private_inst {
                        self.emit(Op::SetHome, &[proto as u32]);
                    }
                    self.emit(op, &[target as u32, kr as u32, if private_inst { 2 } else { 0 }]);
                }
                ClassMember::Field { key, is_static, accessor, value, decorators, .. } if decorated => {
                    let dreg = self.decorator_array(decorators)?;
                    let kr = self.temp();
                    let fname = match key {
                        PropKey::Computed(e) => {
                            self.expr(e)?;
                            self.op(Op::ToKey);
                            self.emit(Op::Star, &[kr as u32]);
                            None
                        }
                        _ => {
                            let n = self.class_key(key)?;
                            self.emit(Op::Star, &[kr as u32]);
                            n
                        }
                    };
                    let vr = self.temp();
                    match value {
                        Some(f) => {
                            let code = self.function_code(f, fname.as_deref())?;
                            let k = self.konst(code);
                            self.emit(Op::CreateClosure, &[k]);
                            self.emit(Op::SetHome, &[if *is_static { ctor_reg } else { proto } as u32]);
                        }
                        None => self.op(Op::LdaUndefined),
                    }
                    self.emit(Op::Star, &[vr as u32]);
                    let flags = *is_static as i32 | matches!(key, PropKey::Private(_)) as i32 * 2;
                    let list = if *is_static { sfields } else { fields };
                    deferred.push((if *accessor { 4 } else { 3 }, dreg, kr, vr, flags, if *is_static { ctor_reg } else { proto }, list));
                    continue;
                }
                ClassMember::StaticBlock(f) if decorated => {
                    let kr = self.temp();
                    self.op(Op::LdaUndefined);
                    self.emit(Op::Star, &[kr as u32]);
                    let vr = self.temp();
                    let code = self.function_code(f, Some(""))?;
                    let k = self.konst(code);
                    self.emit(Op::CreateClosure, &[k]);
                    self.emit(Op::SetHome, &[ctor_reg as u32]);
                    self.emit(Op::Star, &[vr as u32]);
                    deferred.push((5, kr, kr, vr, 1, ctor_reg, sfields));
                    continue;
                }
                ClassMember::Field { key, is_static, accessor, value, decorators, .. } if decorated => {
                    let dreg = self.decorator_array(decorators)?;
                    let kr = self.temp();
                    let fname = match key {
                        PropKey::Computed(e) => {
                            self.expr(e)?;
                            self.op(Op::ToKey);
                            self.emit(Op::Star, &[kr as u32]);
                            None
                        }
                        _ => {
                            let n = self.class_key(key)?;
                            self.emit(Op::Star, &[kr as u32]);
                            n
                        }
                    };
                    let vr = self.temp();
                    match value {
                        Some(f) => {
                            let code = self.function_code(f, fname.as_deref())?;
                            let k = self.konst(code);
                            self.emit(Op::CreateClosure, &[k]);
                            self.emit(Op::SetHome, &[if *is_static { ctor_reg } else { proto } as u32]);
                        }
                        None => self.op(Op::LdaUndefined),
                    }
                    self.emit(Op::Star, &[vr as u32]);
                    let flags = *is_static as i32 | matches!(key, PropKey::Private(_)) as i32 * 2;
                    let list = if *is_static { sfields } else { fields };
                    deferred.push((if *accessor { 4 } else { 3 }, dreg, kr, vr, flags, if *is_static { ctor_reg } else { proto }, list));
                    continue;
                }
                ClassMember::StaticBlock(f) if decorated => {
                    let kr = self.temp();
                    self.op(Op::LdaUndefined);
                    self.emit(Op::Star, &[kr as u32]);
                    let vr = self.temp();
                    let code = self.function_code(f, Some(""))?;
                    let k = self.konst(code);
                    self.emit(Op::CreateClosure, &[k]);
                    self.emit(Op::SetHome, &[ctor_reg as u32]);
                    self.emit(Op::Star, &[vr as u32]);
                    deferred.push((5, kr, kr, vr, 1, ctor_reg, sfields));
                    continue;
                }
                ClassMember::Field { key, is_static, value, .. } => {
                    // キーは今評価する
                    let kname = match key {
                        PropKey::Computed(e) => {
                            self.expr(e)?;
                            self.op(Op::ToKey);
                            let n = alloc::format!("%fieldkey{}", fk);
                            fk += 1;
                            self.store_name(&n, 0)?;
                            n
                        }
                        _ => String::new(),
                    };
                    let load_key = |me: &mut Self| -> CResult<Option<String>> {
                        if !kname.is_empty() {
                            me.load_name(&kname, 0)?;
                            Ok(None)
                        } else {
                            me.class_key(key)
                        }
                    };
                    if *is_static {
                        let kr = self.temp();
                        let fname = load_key(self)?;
                        self.emit(Op::Star, &[kr as u32]);
                        let fr = match value {
                            Some(f) => {
                                let r = self.temp();
                                let code = self.function_code(f, fname.as_deref())?;
                                let k = self.konst(code);
                                self.emit(Op::CreateClosure, &[k]);
                                self.emit(Op::SetHome, &[ctor_reg as u32]);
                                self.emit(Op::Star, &[r as u32]);
                                Some(r)
                            }
                            None => None,
                        };
                        // 静的なものは後で順に評価する（レジスタは確保したまま）
                        statics.push((kr, fr, m));
                        continue;
                    }
                    let fname = load_key(self)?;
                    self.emit(Op::ArrayPush, &[fields as u32]);
                    match value {
                        Some(f) => {
                            let code = self.function_code(f, fname.as_deref())?;
                            let k = self.konst(code);
                            self.emit(Op::CreateClosure, &[k]);
                            self.emit(Op::SetHome, &[proto as u32]);
                        }
                        None => self.op(Op::LdaUndefined),
                    }
                    self.emit(Op::ArrayPush, &[fields as u32]);
                    self.op(Op::LdaZero);
                    self.emit(Op::ArrayPush, &[fields as u32]);
                }
                ClassMember::StaticBlock(f) => {
                    let r = self.temp();
                    let code = self.function_code(f, Some(""))?;
                    let k = self.konst(code);
                    self.emit(Op::CreateClosure, &[k]);
                    self.emit(Op::SetHome, &[ctor_reg as u32]);
                    self.emit(Op::Star, &[r as u32]);
                    statics.push((0xffff, Some(r), m));
                    continue;
                }
            }
            self.regs = save;
        }
        for (kind, dreg, kr, vr, flags, target, list) in core::mem::take(&mut deferred) {
            let a = self.deco_args(&[Err(kind), Ok(dreg), Ok(kr), Ok(vr), Err(flags), Ok(meta), Ok(target), Ok(list), Ok(st)]);
            self.emit(Op::Deco, &[crate::decorators::DECO_ELEMENT as u32, a as u32]);
        }
        for p in private_instance.iter() {
            let kr = self.temp();
            self.load_name(p, 0)?;
            self.emit(Op::Star, &[kr as u32]);
            self.emit(Op::PushPrivateMember, &[holder as u32, kr as u32, fields as u32]);
        }
        if decorated {
            let a = self.deco_args(&[Ok(ctor_reg), Ok(fields), Ok(st), Ok(meta)]);
            self.emit(Op::Deco, &[crate::decorators::DECO_FINISH as u32, a as u32]);
        } else if has_instance_fields {
            self.emit(Op::SetClassFields, &[ctor_reg as u32, fields as u32]);
        }
        if let Some(id) = &c.id {
            self.emit(Op::Ldar, &[ctor_reg as u32]);
            self.store_name(&id.name, 0)?;
            self.set_init_end(&id.name, 0);
        }
        // クラスのデコレーターを適用して、静的な要素を実行する
        let mut final_ctor = ctor_reg;
        if decorated {
            if !c.decorators.is_empty() {
                let nm = self.temp();
                match &class_name {
                    Some(n) => {
                        let k = self.name(n);
                        self.emit(Op::LdaConst, &[k]);
                    }
                    None => self.op(Op::LdaUndefined),
                }
                self.emit(Op::Star, &[nm as u32]);
                let a = self.deco_args(&[Ok(ctor_reg), Ok(cdecs), Ok(meta), Ok(st), Ok(nm)]);
                self.emit(Op::Deco, &[crate::decorators::DECO_CLASS as u32, a as u32]);
                final_ctor = self.temp();
                self.emit(Op::Star, &[final_ctor as u32]);
            }
            let a = self.deco_args(&[Ok(ctor_reg), Ok(final_ctor), Ok(st), Ok(sfields)]);
            self.emit(Op::Deco, &[crate::decorators::DECO_RUN as u32, a as u32]);
        }
        // 静的フィールドと static ブロック
        for (kr, fr, m) in statics {
            let save = self.regs;
            match m {
                ClassMember::Field { key, .. } => {
                    match fr {
                        Some(f) => {
                            let first = self.temp();
                            self.emit(Op::Call, &[f as u32, ctor_reg as u32, first as u32, 0]);
                        }
                        None => self.op(Op::LdaUndefined),
                    }
                    if let PropKey::Private(_) = key {
                        self.emit(Op::DefinePrivate, &[ctor_reg as u32, kr as u32]);
                    } else {
                        self.emit(Op::DefineField, &[ctor_reg as u32, kr as u32]);
                    }
                }
                _ => {
                    let first = self.temp();
                    self.emit(Op::Call, &[fr.unwrap() as u32, ctor_reg as u32, first as u32, 0]);
                }
            }
            self.regs = save;
        }
        if !decorated {
            self.emit(Op::Ldar, &[ctor_reg as u32]);
        }
        self.privates = saved_privates;
        self.pop_scope();
        self.regs = mark;
        Ok(())
    }

    /// クラスのメンバーのキーを acc に。名前が決まっていればそれを返す
    fn class_key(&mut self, key: &PropKey) -> CResult<Option<String>> {
        match key {
            PropKey::Computed(e) => {
                self.expr(e)?;
                self.op(Op::ToKey);
                Ok(None)
            }
            PropKey::Private(n) => {
                let pn = alloc::format!("#{}", n);
                self.load_name(&pn, 0)?;
                Ok(Some(pn))
            }
            _ => {
                let k = self.prop_key_const(key);
                self.emit(Op::LdaConst, &[k]);
                Ok(key_name(key))
            }
        }
    }

    /// 書かれていない constructor
    fn default_ctor(&mut self, derived: bool, name: &str, span: Span) -> CResult<Value> {
        let mut code = Code::new();
        code.flags = bytecode::CLASS_CTOR | bytecode::CONSTRUCTABLE | bytecode::METHOD | bytecode::STRICT;
        if derived {
            code.flags |= bytecode::DERIVED;
            let b = &mut code.bytecode;
            b.push(Op::CreateRest as u8);
            b.extend_from_slice(&0u16.to_le_bytes());
            b.push(Op::Star as u8);
            b.extend_from_slice(&0u16.to_le_bytes());
            b.push(Op::SuperCallSpread as u8);
            b.extend_from_slice(&0u16.to_le_bytes());
            code.nregs = 1;
        }
        code.bytecode.push(Op::LdaUndefined as u8);
        code.bytecode.push(Op::Return as u8);
        code.name = self.vm.intern_str(name);
        code.source = self.source;
        code.span = (span.start, span.end);
        Ok(self.vm.add_code(Box::new(code)))
    }

    // ---- yield* ----

    fn yield_star(&mut self, arg: &Expr) -> CResult {
        let mark = self.regs;
        let st = self.temps(4);
        self.expr(arg)?;
        self.emit(Op::GetIterator, &[st as u32, self.is_async as u32]);
        self.op(Op::LdaUndefined);
        self.emit(Op::Star, &[st as u32 + 2]);
        self.op(Op::LdaZero);
        self.emit(Op::Star, &[st as u32 + 3]);
        let top = self.label();
        let done = self.label();
        self.bind(top);
        if self.is_async {
            // 内側の結果は await してから調べる
            self.emit(Op::YieldStarCall, &[st as u32]);
            self.emit(Op::Suspend, &[1]);
            self.emit(Op::YieldStarCheck, &[st as u32, done.0 as u32, top.0 as u32]);
        } else {
            self.emit(Op::YieldStar, &[st as u32, done.0 as u32]);
        }
        self.emit(Op::Suspend, &[3]);
        self.emit(Op::Star, &[st as u32 + 2]);
        self.emit(Op::ResumeKind, &[st as u32 + 3]);
        self.jump(Op::Jump, top);
        self.bind(done);
        self.regs = mark;
        Ok(())
    }
}

pub(crate) enum RefPlace {
    Name(String, u32),
    /// with の環境をまたぐ名前（見つけた with オブジェクトのレジスタ）
    DynName(String, u32, u16),
    Named(u16, u32, u32),
    Keyed(u16, u16, u32),
    Private(u16, u16),
    Super(u16),
}

/// getter・setter の関数名（"get x" / "set x"）
fn accessor_name(kind: &MethodKind, n: String) -> String {
    match kind {
        MethodKind::Get => alloc::format!("get {}", n),
        MethodKind::Set => alloc::format!("set {}", n),
        MethodKind::Method => n,
    }
}

pub(crate) fn key_name(key: &PropKey) -> Option<String> {
    match key {
        PropKey::Name(n) => Some(n.to_string()),
        PropKey::Str(Str::Utf8(s)) => Some(s.to_string()),
        PropKey::Num(n) => {
            let mut s = String::new();
            crate::string::number_to_string(*n, &mut s);
            Some(s)
        }
        _ => None,
    }
}

fn is_anonymous_fn(e: &Expr) -> bool {
    match &e.kind {
        ExprKind::Function(f) => f.id.is_none(),
        ExprKind::Class(c) => c.id.is_none(),
        _ => false,
    }
}


/// 値が Number のセルなら、必ずその場で作ったもの（ほかから指されていない）になる式か
fn makes_number(e: &Expr) -> bool {
    use BinaryOp::*;
    matches!(&e.kind, ExprKind::Binary { op: Add | Sub | Mul | Div | Mod | Exp | BitAnd | BitOr | BitXor | Shl | Shr | UShr, .. })
}

fn fresh_right(e: &Expr) -> u32 {
    if makes_number(e) { FRESH_RIGHT } else { 0 }
}

/// 式がレジスタの変数に代入しうるか（控えめに: 分からなければ true）
pub(crate) fn may_assign(e: &Expr) -> bool {
    match &e.kind {
        ExprKind::Ident(_)
        | ExprKind::This
        | ExprKind::Null
        | ExprKind::Bool(_)
        | ExprKind::Num(_)
        | ExprKind::Str(_)
        | ExprKind::BigInt(_)
        | ExprKind::Function(_)
        | ExprKind::Regex { .. } => false,
        ExprKind::Template(t) => t.exprs.iter().any(may_assign),
        ExprKind::Unary { op, arg } => *op == UnaryOp::Delete || may_assign(arg),
        ExprKind::Binary { left, right, .. } | ExprKind::Logical { left, right, .. } => {
            may_assign(left) || may_assign(right)
        }
        ExprKind::Member { object, prop, .. } => {
            may_assign(object) || matches!(prop, MemberProp::Computed(k) if may_assign(k))
        }
        ExprKind::Call { callee, args, .. } | ExprKind::New { callee, args } => {
            may_assign(callee)
                || args.iter().any(|a| match a {
                    Element::Expr(x) | Element::Spread(x) => may_assign(x),
                })
        }
        ExprKind::Cond { test, then, otherwise } => may_assign(test) || may_assign(then) || may_assign(otherwise),
        ExprKind::OptionalChain(x) => may_assign(x),
        ExprKind::Array(items) => items.iter().flatten().any(|a| match a {
            Element::Expr(x) | Element::Spread(x) => may_assign(x),
        }),
        _ => true,
    }
}
