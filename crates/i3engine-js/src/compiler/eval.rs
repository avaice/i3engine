//! 直接 eval（呼び出し位置の名前の在りかを控えておき、eval のコードをそこにつないでコンパイルする）

use super::*;
use alloc::sync::Arc;

/// コンパイラが持つ、直接 eval のための状態
#[derive(Default)]
pub(super) struct EvalState {
    /// eval のコードから見える外側の名前の宣言の種類
    pub outer_decl: BTreeMap<String, Decl>,
    /// 今の関数の文脈（eval のコードを読むときに渡す）
    pub context: Context,
    /// 仮引数の式をコンパイルしている
    pub in_params: bool,
    /// 仮引数が作る名前（arguments を含む）
    pub params: Vec<String>,
    /// eval のコードの var の行き先が大域オブジェクト
    pub global_var: bool,
    /// eval のコードの外側で字句宣言されている名前と、var の名前
    pub inherit_lex: Vec<String>,
    pub inherit_own: Vec<String>,
    /// mapped な arguments とつながる仮引数（名前 → 添字）
    pub mapped: BTreeMap<String, u16>,
    /// eval が作る var の入れ物の変数名（内側の関数から順）。入れ物は %vars@関数の位置
    pub dyn_names: Vec<String>,
    /// この関数（または eval のコードの外側の関数）の入れ物の変数名
    pub vars_target: Option<String>,
    /// eval のコードをコンパイルしている
    pub eval_code: bool,
    pub in_with: bool,
    /// 外側の名前に mapped な仮引数がある
    pub outer_mapped: bool,
    /// 代入の前に調べた「入れ物にあったか」のレジスタ（書き込みの直前だけ入る）
    pub skip_flag: Option<u16>,
}

/// 直接 eval の呼び出し位置の記録
pub struct EvalSite {
    pub strict: bool,
    pub context: Context,
    /// var の行き先が大域オブジェクト
    pub global_var: bool,
    pub in_params: bool,
    /// with の中から呼ばれた
    pub in_with: bool,
    /// 見える名前: (名前, 環境の段数, 番号, 宣言の種類)
    pub names: Vec<(String, u16, u32, Decl)>,
    /// var と衝突する字句宣言の名前
    pub lex: Vec<String>,
    /// 関数の var 環境にすでにある名前
    pub own: Vec<String>,
    /// var を作る入れ物の変数名（大域に作るなら None）
    pub vars_target: Option<String>,
    /// 仮引数の式の中なら、仮引数の環境にある名前
    pub params: Vec<String>,
}

pub struct EvalOut {
    pub code: Value,
    /// 大域オブジェクトに作る var と関数の名前
    pub vars: Vec<String>,
    pub funcs: Vec<String>,
}

fn declared(n: &str) -> String {
    alloc::format!("Identifier '{}' has already been declared", n)
}

impl Compiler<'_, '_> {
    /// 名前が mapped な仮引数なら、その添字
    pub(super) fn mapped_index(&self, name: &str) -> Option<u16> {
        if let Some(&idx) = self.ev.mapped.get(name) {
            // いちばん内側の同名の束縛が仮引数のものか
            let si = self.scopes.iter().rposition(|s| s.find(name).is_some())?;
            return (si == self.var_scope()).then_some(idx);
        }
        if self.ev.outer_mapped && !self.scopes.iter().any(|s| s.find(name).is_some()) {
            let &(_, b) = self.outer.get(name)?;
            return (b & MAPPED_BIT != 0).then(|| ((b >> 21) & 0xff) as u16);
        }
        None
    }

    /// 仮引数への代入を arguments に写す（acc の値）
    pub(super) fn sync_param(&mut self, name: &str) {
        let Some(idx) = self.mapped_index(name) else { return };
        // 仮引数と同じ環境にある arguments の入れ物
        let Ref::Ctx { depth: pd, .. } = self.resolve(name, u32::MAX) else { return };
        let mut all = Vec::new();
        self.visible_names(&mut all);
        for n in all.into_iter().filter(|n| n.starts_with("%args@")) {
            if let Ref::Ctx { depth, slot, .. } = self.resolve(&n, u32::MAX) {
                if depth == pd {
                    self.emit(Op::SyncArg, &[depth as u32, slot as u32, idx as u32]);
                    return;
                }
            }
        }
    }

    /// 入れ物の変数名を集める（外側の関数のものも）。function_enter の始めに呼ぶ
    pub(super) fn setup_dyn(&mut self, own: Option<String>) {
        let mut v: Vec<(u32, String)> = Vec::new();
        for k in self.outer.keys() {
            if let Some(n) = k.strip_prefix("%vars@").and_then(|n| n.parse::<u32>().ok()) {
                v.push((n, k.clone()));
            }
        }
        if let Some(o) = own {
            let n = o.strip_prefix("%vars@").and_then(|n| n.parse::<u32>().ok()).unwrap_or(0);
            v.push((n, o.clone()));
            self.ev.vars_target = Some(o);
        }
        v.sort_by(|a, b| b.0.cmp(&a.0));
        self.ev.dyn_names = v.into_iter().map(|(_, n)| n).collect();
    }

    /// 静的な解決先より外側にある入れ物の限界（段数がこれより内側の入れ物だけ調べる）
    pub(super) fn dyn_limit(r: &Ref) -> u16 {
        match r {
            Ref::Ctx { depth, .. } => *depth,
            Ref::Global => u16::MAX,
            _ => 0,
        }
    }

    /// 調べる入れ物（段数が limit より内側のもの）
    fn dyn_targets(&mut self, limit: u16) -> Vec<(u16, u16)> {
        let mut v = Vec::new();
        if limit == 0 {
            return v;
        }
        for n in self.ev.dyn_names.clone() {
            if let Ref::Ctx { depth, slot, .. } = self.resolve(&n, u32::MAX) {
                if depth < limit {
                    v.push((depth, slot));
                }
            }
        }
        v
    }

    /// 入れ物に名前があれば読む（なければ続きへ）。飛び先のラベルを返す
    pub(super) fn dyn_probe(&mut self, name: &str, kind: Op, limit: u16) -> Option<Label> {
        if self.ev.dyn_names.is_empty() {
            return None;
        }
        let t = self.dyn_targets(limit);
        if t.is_empty() {
            return None;
        }
        let done = self.label();
        let k = self.name(name);
        for (depth, slot) in t {
            self.emit(kind, &[k, depth as u32, slot as u32, done.0 as u32]);
        }
        Some(done)
    }

    pub(super) fn dyn_pre_ref(&mut self, r: &super::expr::RefPlace) -> Option<u16> {
        match r {
            super::expr::RefPlace::Name(n, at) => self.dyn_pre(n, *at),
            _ => None,
        }
    }

    /// 右辺を評価する前に、名前が入れ物にあるかを調べて真偽をレジスタに入れる（ResolveBinding）
    pub(super) fn dyn_pre(&mut self, name: &str, at: u32) -> Option<u16> {
        if self.ev.dyn_names.is_empty() {
            return None;
        }
        let limit = Self::dyn_limit(&self.resolve(name, at));
        if self.dyn_targets(limit).is_empty() {
            return None;
        }
        let flag = self.temp();
        let end = self.label();
        self.op(Op::LdaTrue);
        self.emit(Op::Star, &[flag as u32]);
        let hit = self.dyn_probe(name, Op::DynGet, limit)?;
        self.op(Op::LdaFalse);
        self.emit(Op::Star, &[flag as u32]);
        self.bind(hit);
        let _ = end;
        Some(flag)
    }

    /// 入れ物に名前があれば acc の値を書く（なければ続きへ）。(飛び先, 値を退避したレジスタ)
    pub(super) fn dyn_set_probe(&mut self, name: &str, limit: u16) -> Option<(Label, u16)> {
        if self.ev.dyn_names.is_empty() {
            return None;
        }
        let t = self.dyn_targets(limit);
        if t.is_empty() {
            return None;
        }
        let done = self.label();
        let tmp = self.temp();
        self.emit(Op::Star, &[tmp as u32]);
        let k = self.name(name);
        // 先に調べたとき入れ物になかった名前は、あとから入れ物に増えても外側の束縛へ書く
        let miss = self.ev.skip_flag.take().map(|f| {
            let m = self.label();
            self.emit(Op::Ldar, &[f as u32]);
            self.jump(Op::JumpIfFalse, m);
            m
        });
        for (depth, slot) in t {
            self.emit(Op::DynSet, &[k, depth as u32, slot as u32, tmp as u32, done.0 as u32]);
        }
        if let Some(m) = miss {
            self.bind(m);
        }
        self.emit(Op::Ldar, &[tmp as u32]);
        Some((done, tmp))
    }

    /// 今見えているすべての名前を足す
    pub(super) fn visible_names(&self, out: &mut Vec<String>) {
        for s in self.scopes.iter() {
            for b in s.bindings.iter() {
                out.push(b.name.clone());
            }
        }
        for k in self.outer.keys() {
            out.push(k.clone());
        }
    }

    /// 直接 eval の呼び出し位置を記録して、その番号を返す
    pub(super) fn eval_site(&mut self) -> u32 {
        let mut all = Vec::new();
        self.visible_names(&mut all);
        let mut seen = BTreeSet::new();
        let mut names = Vec::new();
        for n in all {
            if !seen.insert(n.clone()) {
                continue;
            }
            if let Ref::Ctx { depth, slot, decl, .. } = self.resolve(&n, u32::MAX) {
                let mapped = self.mapped_index(&n).map_or(0, |i| MAPPED_BIT | (i as u32) << 21);
                let slot = slot as u32 | mapped | if self.with_limit(&n).is_some() { WITH_BIT } else { 0 };
                names.push((n, depth, slot, decl));
            }
        }
        let mut lex = self.ev.inherit_lex.clone();
        let mut own = self.ev.inherit_own.clone();
        let vs = self.var_scope();
        for (i, s) in self.scopes.iter().enumerate() {
            for b in s.bindings.iter() {
                if b.decl.lexical() {
                    lex.push(b.name.clone());
                } else if i == vs && matches!(b.decl, Decl::Var | Decl::Param | Decl::Func) {
                    own.push(b.name.clone());
                }
            }
        }
        let mut context = self.ev.context;
        context.strict = self.strict;
        let site = EvalSite {
            strict: self.strict,
            context,
            global_var: self.script || self.ev.global_var,
            in_params: self.ev.in_params,
            in_with: self.with_open > 0 || self.outer_with,
            names,
            lex,
            own,
            vars_target: if self.script || self.ev.global_var { None } else { self.ev.vars_target.clone() },
            params: if self.ev.in_params { self.ev.params.clone() } else { Vec::new() },
        };
        self.code.evals.push(Arc::new(site));
        (self.code.evals.len() - 1) as u32
    }

    /// eval のコードの本体
    fn eval_body(&mut self, stmts: &[Stmt], site: &EvalSite, strict: bool, out: &mut EvalOut) -> CResult {
        self.strict = strict;
        self.kind = FunctionKind::Arrow;
        self.is_arrow = true;
        self.code.flags = bytecode::ARROW | if strict { bytecode::STRICT } else { 0 };
        for (n, d, s, decl) in site.names.iter() {
            self.outer_with |= *s & WITH_BIT != 0;
            self.ev.outer_mapped |= *s & MAPPED_BIT != 0;
            self.outer.insert(n.clone(), (*d, *s));
            self.ev.outer_decl.insert(n.clone(), *decl);
            if n.starts_with('#') {
                self.privates.push(n.clone());
            }
        }
        self.ev.context = site.context;
        self.ev.context.strict = strict;
        self.ev.eval_code = true;
        self.outer_with |= site.in_with;
        self.ev.in_with = site.in_with;
        self.setup_dyn(None);
        if !strict {
            self.ev.vars_target = site.vars_target.clone();
        }
        let global = site.global_var && !strict;
        if !strict {
            self.ev.inherit_lex = site.lex.clone();
            self.ev.inherit_own = site.own.clone();
            self.ev.global_var = site.global_var;
        }
        let mut eval = false;
        let mut cap = BTreeSet::new();
        collect_captured(stmts, &mut cap, &mut eval);
        self.captured = cap;
        self.captured_all = eval;
        self.push_scope(true);
        let result = self.temp();
        self.op(Op::LdaUndefined);
        self.emit(Op::Star, &[result as u32]);
        self.cptn = Some(result);

        let mut dyn_target: Option<(u16, u16)> = None;
        let mut vars: Vec<(String, u32)> = Vec::new();
        var_names(stmts, &mut vars);
        let funcs: Vec<&Function> = stmts
            .iter()
            .filter_map(|s| if let StmtKind::Function(f) = &s.kind { Some(&**f) } else { None })
            .collect();
        let fnames: Vec<String> = funcs.iter().filter_map(|f| f.id.as_ref().map(|i| i.name.to_string())).collect();
        if !strict {
            for n in vars.iter().map(|(n, _)| n).chain(fnames.iter()) {
                if site.lex.contains(n) || site.in_params && site.params.contains(n) {
                    return Err(declared(n));
                }
            }
            let mut annex = Vec::new();
            annex_b_functions(stmts, true, &mut Vec::new(), &mut annex);
            for (n, at) in annex {
                if site.lex.contains(&n) || site.in_params && site.params.contains(&n) {
                    continue;
                }
                self.annex_ok.insert(at);
                vars.push((n, 0));
            }
        }
        let mut var_list: Vec<String> = Vec::new();
        for (n, _) in vars.iter() {
            if !var_list.contains(n) && !fnames.contains(n) {
                var_list.push(n.clone());
            }
        }
        if global {
            for n in var_list.iter() {
                let k = self.name(n);
                self.emit(Op::DeclareGlobalVar, &[k, 2]);
            }
            out.vars = var_list;
            out.funcs = fnames.clone();
        } else if let (false, Some(t)) = (strict, site.vars_target.as_ref()) {
            // 関数の var の入れ物に作る
            if let Ref::Ctx { depth, slot, .. } = self.resolve(t, u32::MAX) {
                for n in var_list.iter().filter(|n| !site.own.contains(n)) {
                    let k = self.name(n);
                    self.emit(Op::DynDeclare, &[k, depth as u32, slot as u32, 0]);
                }
                dyn_target = Some((depth, slot));
            }
        } else {
            for n in var_list.iter().chain(fnames.iter()) {
                if strict || !site.own.contains(n) {
                    self.declare(n, Decl::Var);
                }
            }
        }
        let mut lex = Vec::new();
        lexical_names(stmts, &mut lex);
        for (n, d) in lex {
            self.declare(&n, d);
        }
        self.open_scope_ctx();
        self.init_lexical_holes();
        for func in funcs {
            let code = self.function_code(func, None)?;
            let k = self.konst(code);
            self.emit(Op::CreateClosure, &[k]);
            let n = func.id.as_ref().unwrap().name.to_string();
            if global {
                let k = self.name(&n);
                self.emit(Op::DeclareGlobalVar, &[k, 3]);
            } else if let Some((depth, slot)) = dyn_target.filter(|_| !site.own.contains(&n)) {
                let k = self.name(&n);
                self.emit(Op::DynDeclare, &[k, depth as u32, slot as u32, 1]);
            } else {
                self.store_name(&n, 0)?;
            }
        }
        for s in stmts {
            if let StmtKind::Function(_) = &s.kind {
                continue;
            }
            self.stmt(s)?;
        }
        self.emit(Op::Ldar, &[result as u32]);
        self.op(Op::Return);
        Ok(())
    }
}

/// eval のコードをコンパイルする（SyntaxError のメッセージを返す）
pub fn compile_eval(vm: &mut Vm, text: String, name: &str, site: &EvalSite) -> Result<EvalOut, String> {
    let src = Arc::new(bytecode::Source::new(text, String::from(name)));
    let gc = core::mem::replace(&mut vm.gc_enabled, false);
    let r = compile_eval_inner(vm, &src, site);
    vm.gc_enabled = gc;
    r
}

fn compile_eval_inner(vm: &mut Vm, src: &Arc<bytecode::Source>, site: &EvalSite) -> Result<EvalOut, String> {
    let text = src.text.as_str();
    let mut ctx = site.context;
    ctx.strict = site.strict;
    ctx.module = false;
    ctx.await_op = false;
    ctx.yield_op = false;
    let privates: Vec<&str> = site.names.iter().filter(|n| n.0.starts_with('#')).map(|n| n.0.as_str()).collect();
    let program = jsparse::parse_eval(text, ctx, &privates).map_err(|e| e.message)?;
    let source = vm.sources.len() as u32;
    vm.sources.push(src.clone());
    let mut c = Compiler::new(vm, text, source);
    c.code.span = (program.span.start, program.span.end);
    let mut out = EvalOut { code: Value(0), vars: Vec::new(), funcs: Vec::new() };
    c.eval_body(&program.body, site, program.strict, &mut out)?;
    let code = c.finish()?;
    out.code = vm.add_code(Box::new(code));
    Ok(out)
}
