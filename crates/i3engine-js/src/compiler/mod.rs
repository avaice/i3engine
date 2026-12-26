//! 構文木からバイトコードを作る
//!
//! 変数は、中の関数から参照されるもの（Function::free に名前が出るもの）だけ環境（Context）に置き、
//! それ以外はレジスタに置く。中の関数は遅延コンパイルする: 外側をコンパイルする時点で、
//! 中の関数の自由な名前の在りか（環境の段数と番号）を Lazy に記録しておく。

mod eval;
mod expr;
pub mod module;
mod pattern;
mod stmt;
mod using;

pub use eval::{EvalOut, EvalSite, compile_eval};
use crate::bytecode::{self, Code, FRESH_LEFT, FRESH_RIGHT, Handler, Lazy, Op};
use crate::value::Value;
use crate::vm::Vm;
use alloc::boxed::Box;
use alloc::collections::{BTreeMap, BTreeSet};
use alloc::string::{String, ToString};
use alloc::vec::Vec;
use jsparse::ast::*;

pub type CResult<T = ()> = Result<T, String>;

pub const GLOBAL_DEPTH: u16 = u16::MAX;
/// 外側の自由な名前の番号に付く印: 名前の束縛までの間に with 環境がある
pub const WITH_BIT: u32 = 1 << 18;
/// 名前つき関数式の自分の名前（中の関数から見たとき）
pub const FN_NAME_BIT: u32 = 1 << 19;
/// mapped な arguments とつながる仮引数（添字は 21 ビット目から 8 ビット）
pub const MAPPED_BIT: u32 = 1 << 20;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Decl {
    Var,
    Let,
    Const,
    Class,
    Func,
    Param,
    /// 初期値の式を評価している間の仮引数（まだ初期化されていないと ReferenceError）
    ParamTdz,
    Catch,
    /// this・new.target・関数自身（アローのため）
    Pseudo,
    /// 名前つき関数式の自分の名前（書き込みは無視、strict では TypeError）
    FnName,
    /// クラスの私的な名前（#x）
    Private,
    /// import した名前（環境にはつなぐ先のセルを置く。書き込めない）
    Import,
}

impl Decl {
    fn lexical(self) -> bool {
        matches!(self, Decl::Let | Decl::Const | Decl::Class | Decl::ParamTdz)
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Loc {
    Reg(u16),
    Ctx(u16),
}

#[derive(Clone, Debug)]
struct Binding {
    name: String,
    decl: Decl,
    loc: Loc,
    /// この位置より後の参照は初期化済み（TDZ の検査を省く）
    init_end: u32,
}

/// 名前の数がこれを超えた範囲は、表で引く
const INDEX_MIN: usize = 16;

struct Scope {
    bindings: Vec<Binding>,
    /// 名前から bindings の番号（INDEX_MIN を超えてから作る）
    index: BTreeMap<String, u32>,
    /// この範囲で環境を 1 つ積んだ
    ctx: bool,
    ctx_slots: u16,
    function: bool,
    /// switch の中（宣言を飛び越えられるので TDZ を省かない）
    switch: bool,
    /// with 文の環境（オブジェクト環境。名前の束縛は持たない）
    with: bool,
    reg_base: u16,
}

impl Scope {
    fn find(&self, name: &str) -> Option<usize> {
        if self.bindings.len() > INDEX_MIN {
            return self.index.get(name).map(|&i| i as usize);
        }
        self.bindings.iter().position(|b| b.name == name)
    }

    fn add(&mut self, b: Binding) {
        self.bindings.push(b);
        let n = self.bindings.len();
        let from = if n == INDEX_MIN + 1 { 0 } else { n - 1 };
        if n > INDEX_MIN {
            for i in from..n {
                self.index.entry(self.bindings[i].name.clone()).or_insert(i as u32);
            }
        }
    }
}

/// 大きくなった Vec は倍々に伸ばさない（大きな関数のコンパイル中のメモリを抑える）
#[inline]
fn room<T>(v: &mut Vec<T>, more: usize) {
    if v.len() + more > v.capacity() && v.capacity() * core::mem::size_of::<T>() >= 256 << 10 {
        v.reserve_exact((v.capacity() / 4).max(more));
    }
}

/// 参照の解決結果
#[derive(Clone, Copy, Debug)]
pub enum Ref {
    Reg { r: u16, decl: Decl, check: bool },
    Ctx { depth: u16, slot: u16, decl: Decl, check: bool },
    /// import した名前（環境のセルの先を読む）
    Import { depth: u16, slot: u16 },
    Global,
}

impl Ref {
    /// with 環境をまたぐ名前は、静的な束縛として扱わない
    fn with_none(self, limit: Option<u16>) -> Ref {
        if limit.is_some() { Ref::Global } else { self }
    }
}

#[derive(Clone, Copy)]
pub struct Label(usize);

/// break / continue / return が越えていく物
enum Jumpable {
    Loop { labels: Vec<String>, brk: Label, cont: Option<Label> },
    /// for-of の反復子（抜けるときに閉じる）
    Iter { reg: u16 },
    Finally(Box<FinallyInfo>),
    /// 環境を積んだ（抜けるときに PopCtx）
    Ctx,
}

struct FinallyInfo {
    label: Label,
    kind_reg: u16,
    value_reg: u16,
    /// 越えてきた飛び先（kind = 3 + 番号）。(飛び先の種類, 対象の Jumpable の位置)
    targets: Vec<JumpTarget>,
    ctx_depth: u16,
}

#[derive(Clone, Copy, PartialEq)]
enum JumpTarget {
    Break(usize),
    Continue(usize),
    Return,
}

pub struct Compiler<'s, 'v> {
    vm: &'v mut Vm,
    src: &'s str,
    source: u32,
    code: Code,
    strict: bool,
    scopes: Vec<Scope>,
    regs: u16,
    max_regs: u16,
    labels: Vec<Option<u32>>,
    patches: Vec<(usize, usize)>,
    /// (pc, ソースの位置)。finish で差分の可変長にして Code に移す
    pos_raw: Vec<(u32, u32)>,
    consts: BTreeMap<u32, u32>,
    names: BTreeMap<String, u32>,
    jumps: Vec<Jumpable>,
    /// 後ろへの飛び（ループ）があるか
    has_loop: bool,
    /// acc と同じ値だと分かっているレジスタ
    acc_reg: Option<u32>,
    /// 直前の位置の記録は、出力を省いた命令のもの
    pos_skipped: bool,
    /// 環境の深さ（関数の入口の環境から数えて）
    ctx_depth: u16,
    /// 中の関数から参照される名前（これらは環境に置く）
    captured: BTreeSet<String>,
    captured_all: bool,
    /// 外側の自由な名前の在りか
    outer: BTreeMap<String, (u16, u32)>,
    /// 今 with 文の中にいる数
    with_open: u32,
    /// 外側の with 環境をまたぐ自由な名前がある
    outer_with: bool,
    kind: FunctionKind,
    is_async: bool,
    is_generator: bool,
    is_arrow: bool,
    script: bool,
    /// スクリプトの最上位: 完了値（eval や最後の式の値）を入れるレジスタ
    cptn: Option<u16>,
    /// Annex B で関数の var にも写す関数宣言（関数の位置）
    annex_ok: BTreeSet<u32>,
    /// optional chain の終わり（undefined にして飛ぶ所）
    chain_ends: Vec<Label>,
    /// 見えている私的な名前
    privates: Vec<String>,
    /// モジュールの最上位をコンパイルしている（トップレベル await を断る）
    module_top: bool,
    /// モジュール最上位の await がある
    has_tla: bool,
    /// 直接 eval のための状態
    ev: eval::EvalState,
    /// 開いている using の廃棄の入れ物（レジスタ）
    using_regs: Vec<u16>,
}

impl<'s, 'v> Compiler<'s, 'v> {
    fn new(vm: &'v mut Vm, src: &'s str, source: u32) -> Self {
        Compiler {
            vm,
            src,
            source,
            code: Code::new(),
            strict: false,
            scopes: Vec::new(),
            regs: 0,
            max_regs: 0,
            labels: Vec::new(),
            patches: Vec::new(),
            pos_raw: Vec::new(),
            consts: BTreeMap::new(),
            names: BTreeMap::new(),
            jumps: Vec::new(),
            has_loop: false,
            acc_reg: None,
            pos_skipped: false,
            ctx_depth: 0,
            captured: BTreeSet::new(),
            captured_all: false,
            outer: BTreeMap::new(),
            with_open: 0,
            outer_with: false,
            kind: FunctionKind::Normal,
            is_async: false,
            is_generator: false,
            is_arrow: false,
            script: false,
            cptn: None,
            annex_ok: BTreeSet::new(),
            chain_ends: Vec::new(),
            privates: Vec::new(),
            module_top: false,
            has_tla: false,
            ev: Default::default(),
            using_regs: Vec::new(),
        }
    }

    // ---- 出力 ----

    /// 飛び先や範囲の端になる位置。ここから先は acc の中身を仮定しない
    fn pc(&mut self) -> u32 {
        self.acc_reg = None;
        self.code.bytecode.len() as u32
    }

    pub(crate) fn emit(&mut self, op: Op, args: &[u32]) {
        if matches!(op, Op::Ldar | Op::Star) {
            if self.acc_reg == Some(args[0]) {
                self.pos_skipped = true;
                return;
            }
            self.acc_reg = Some(args[0]);
        } else {
            self.acc_reg = None;
        }
        self.pos_skipped = false;
        let b = &mut self.code.bytecode;
        room(b, 1 + 4 * args.len());
        b.push(op as u8);
        for (c, &a) in bytecode::OP_ARGS[op as usize].bytes().zip(args) {
            match c {
                b'R' | b'N' => b.extend_from_slice(&(a as u16).to_le_bytes()),
                b'B' => b.push(a as u8),
                b'J' => {
                    let at = b.len();
                    b.extend_from_slice(&a.to_le_bytes());
                    // 飛び先は後で埋める（a はラベルの番号）
                    self.patches.push((at, a as usize));
                }
                _ => b.extend_from_slice(&a.to_le_bytes()),
            }
        }
    }

    fn op(&mut self, op: Op) {
        self.emit(op, &[]);
    }

    fn label(&mut self) -> Label {
        self.labels.push(None);
        Label(self.labels.len() - 1)
    }

    fn bind(&mut self, l: Label) {
        self.labels[l.0] = Some(self.pc());
    }

    fn jump(&mut self, op: Op, l: Label) {
        self.has_loop |= self.labels[l.0].is_some();
        match op {
            Op::Jump
            | Op::JumpIfTrue
            | Op::JumpIfFalse
            | Op::JumpIfNullish
            | Op::JumpIfNotNullish
            | Op::JumpIfUndefined
            | Op::JumpIfNotUndefined => self.emit(op, &[l.0 as u32]),
            _ => unreachable!(),
        }
    }

    fn konst(&mut self, v: Value) -> u32 {
        if let Some(&i) = self.consts.get(&v.0) {
            return i;
        }
        let i = self.code.consts.len() as u32;
        room(&mut self.code.consts, 1);
        self.code.consts.push(v);
        self.consts.insert(v.0, i);
        i
    }

    /// intern した名前の定数
    fn name(&mut self, s: &str) -> u32 {
        if let Some(&i) = self.names.get(s) {
            return i;
        }
        let v = self.vm.intern_str(s);
        let i = self.konst(v);
        self.names.insert(s.to_string(), i);
        i
    }

    /// プロパティのキーとしての定数（添字なら Smi）
    fn key_const(&mut self, s: &str) -> u32 {
        let v = self.vm.key_from_str(s);
        self.konst(v)
    }

    fn str_const(&mut self, s: &Str) -> u32 {
        let v = match s {
            Str::Utf8(t) => {
                let v = self.vm.new_str(t);
                self.vm.intern(v)
            }
            Str::Utf16(u) => {
                let v = self.vm.new_str16(u);
                self.vm.intern(v)
            }
        };
        self.konst(v)
    }

    fn ic(&mut self) -> u32 {
        self.code.nics += 1;
        self.code.nics - 1
    }

    fn temp(&mut self) -> u16 {
        let r = self.regs;
        self.regs += 1;
        self.max_regs = self.max_regs.max(self.regs);
        r
    }

    fn temps(&mut self, n: u16) -> u16 {
        let r = self.regs;
        self.regs += n;
        self.max_regs = self.max_regs.max(self.regs);
        r
    }

    fn pos(&mut self, at: u32) {
        let pc = self.code.bytecode.len() as u32;
        if core::mem::take(&mut self.pos_skipped) {
            self.pos_raw.pop_if(|&mut (p, _)| p == pc);
        }
        if self.pos_raw.last().map(|&(p, _)| p) != Some(pc) {
            room(&mut self.pos_raw, 1);
            self.pos_raw.push((pc, at));
        }
    }

    fn err<T>(&self, span: Span, msg: &str) -> CResult<T> {
        Err(alloc::format!("{} ({})", msg, span.start))
    }

    // ---- スコープ ----

    fn push_scope(&mut self, function: bool) {
        self.scopes.push(Scope {
            bindings: Vec::new(),
            index: BTreeMap::new(),
            ctx: false,
            ctx_slots: 0,
            function,
            switch: false,
            with: false,
            reg_base: self.regs,
        });
    }

    /// 宣言を足す。環境に置くかレジスタに置くかを決める
    fn declare(&mut self, name: &str, decl: Decl) -> Loc {
        let captured = self.captured_all || self.captured.contains(name) || decl == Decl::Private;
        let scope_i = if decl == Decl::Var { self.var_scope() } else { self.scopes.len() - 1 };
        if let Some(i) = self.scopes[scope_i].find(name) {
            return self.scopes[scope_i].bindings[i].loc;
        }
        let loc = if captured {
            let s = &mut self.scopes[scope_i];
            s.ctx_slots += 1;
            Loc::Ctx(s.ctx_slots - 1)
        } else {
            let r = self.regs;
            self.regs += 1;
            self.max_regs = self.max_regs.max(self.regs);
            Loc::Reg(r)
        };
        let init_end = if decl.lexical() { u32::MAX } else { 0 };
        self.scopes[scope_i].add(Binding { name: name.to_string(), decl, loc, init_end });
        loc
    }

    fn var_scope(&self) -> usize {
        self.scopes.iter().rposition(|s| s.function).unwrap_or(0)
    }

    /// 宣言を書いた位置（ここより後の参照は初期化済み）
    fn set_init_end(&mut self, name: &str, end: u32) {
        for s in self.scopes.iter_mut().rev() {
            if let Some(i) = s.find(name) {
                let b = &mut s.bindings[i];
                if b.init_end == u32::MAX {
                    b.init_end = end;
                }
                return;
            }
        }
    }

    /// 範囲の宣言をすべて足した後に呼ぶ: 環境が要れば積む
    fn open_scope_ctx(&mut self) {
        let s = self.scopes.last_mut().unwrap();
        if s.ctx_slots > 0 && !s.ctx {
            s.ctx = true;
            let n = s.ctx_slots;
            self.emit(Op::PushCtx, &[n as u32]);
            self.ctx_depth += 1;
            self.jumps.push(Jumpable::Ctx);
        }
    }

    fn pop_scope(&mut self) {
        let s = self.scopes.pop().unwrap();
        if s.ctx {
            self.op(Op::PopCtx);
            self.ctx_depth -= 1;
            if let Some(Jumpable::Ctx) = self.jumps.last() {
                self.jumps.pop();
            }
        }
        self.regs = s.reg_base;
    }

    /// 名前を解決する（at はソースの位置。TDZ の検査を省けるか決める）
    fn resolve(&mut self, name: &str, at: u32) -> Ref {
        let mut depth = 0u16;
        for s in self.scopes.iter().rev() {
            if let Some(b) = s.find(name).map(|i| &s.bindings[i]) {
                let check = b.decl.lexical() && (at < b.init_end || s.switch || b.init_end == u32::MAX && at == 0);
                if let (Decl::Import, Loc::Ctx(slot)) = (b.decl, b.loc) {
                    return Ref::Import { depth, slot };
                }
                return match b.loc {
                    Loc::Reg(r) => Ref::Reg { r, decl: b.decl, check },
                    Loc::Ctx(slot) => {
                        let d = if s.ctx { depth } else { depth };
                        Ref::Ctx { depth: d, slot, decl: b.decl, check }
                    }
                };
            }
            if s.ctx {
                depth += 1;
            }
        }
        if let Some(&(d, binding)) = self.outer.get(name) {
            if d == GLOBAL_DEPTH {
                return Ref::Global;
            }
            let slot = binding as u16;
            if binding & module::IMPORT_BIT != 0 {
                return Ref::Import { depth: depth + d, slot };
            }
            // 外側の let/const は、中の関数からはいつ呼ばれるか分からないので常に検査する
            if let Some(&decl) = self.ev.outer_decl.get(name) {
                return Ref::Ctx { depth: depth + d, slot, decl, check: decl.lexical() };
            }
            if binding & FN_NAME_BIT != 0 {
                return Ref::Ctx { depth: depth + d, slot, decl: Decl::FnName, check: false };
            }
            if binding & module::CONST_BIT != 0 {
                return Ref::Ctx { depth: depth + d, slot, decl: Decl::Const, check: true };
            }
            return Ref::Ctx { depth: depth + d, slot, decl: Decl::Let, check: true };
        }
        Ref::Global
    }

    /// 名前が with 環境をまたいで解決されるなら、束縛までの環境の段数（大域は u16::MAX）
    fn with_limit(&self, name: &str) -> Option<u16> {
        if self.with_open == 0 && !self.outer_with || name.starts_with(['%', '#']) {
            return None;
        }
        let mut depth = 0u16;
        let mut crossed = false;
        for s in self.scopes.iter().rev() {
            if s.with {
                crossed = true;
            } else if s.find(name).is_some() {
                return crossed.then_some(depth);
            }
            if s.ctx {
                depth += 1;
            }
        }
        match self.outer.get(name) {
            Some(&(d, slot)) if crossed || slot & WITH_BIT != 0 => Some(if d == GLOBAL_DEPTH { u16::MAX } else { depth + d }),
            None if crossed || self.ev.in_with => Some(u16::MAX),
            _ => None,
        }
    }

    /// 中の関数を作る位置で、その関数の自由な名前を解決して Lazy にする
    fn lazy_info(&mut self, f: &Function) -> Lazy {
        let mut names: Vec<String> = f.free.iter().map(|n| n.to_string()).collect();
        if f.kind == FunctionKind::Arrow {
            if f.uses_this {
                for p in ["%this", "%newtarget", "%func"] {
                    names.push(p.to_string());
                }
            }
            if f.uses_arguments {
                names.push("arguments".to_string());
            }
        }
        for p in self.privates.clone() {
            names.push(p);
        }
        names.extend(self.ev.dyn_names.iter().cloned());
        if !self.ev.mapped.is_empty() || self.ev.outer_mapped {
            let mut all = Vec::new();
            self.visible_names(&mut all);
            names.extend(all.into_iter().filter(|n| n.starts_with("%args@")));
        }
        if f.has_eval {
            // 直接 eval は、見えるすべての名前を使えるようにする
            self.visible_names(&mut names);
        }
        if self.privates.is_empty() {
            // 私的な名前を持つクラスの中にいないなら何もしない
        }
        let mut free = Vec::new();
        for n in names {
            let r = self.resolve(&n, u32::MAX);
            let mut entry = match r {
                Ref::Ctx { depth, slot, decl, .. } => (depth, u32::from(slot) | match decl { Decl::Const => module::CONST_BIT, Decl::FnName => FN_NAME_BIT, _ => 0 }),
                Ref::Import { depth, slot } => (depth, u32::from(slot) | module::IMPORT_BIT),
                _ => (GLOBAL_DEPTH, 0),
            };
            if self.with_limit(&n).is_some() {
                entry.1 |= WITH_BIT;
            }
            if let (Ref::Ctx { .. }, Some(i)) = (r, self.mapped_index(&n)) {
                entry.1 |= MAPPED_BIT | (i as u32) << 21;
            }
            let v = self.vm.intern_str(&n);
            free.push((v, entry.0, entry.1));
        }
        Lazy {
            free,
            context: f.context,
            kind: f.kind,
            is_async: f.is_async,
            is_generator: f.is_generator,
        }
    }

    // ---- 仕上げ ----

    fn finish(mut self) -> CResult<Code> {
        for &(at, l) in self.patches.iter() {
            let Some(target) = self.labels[l] else { return Err("internal: unbound label".to_string()) };
            self.code.bytecode[at..at + 4].copy_from_slice(&target.to_le_bytes());
        }
        self.code.nregs = self.max_regs;
        self.code.source = self.source;
        self.code.bytecode.shrink_to_fit();
        self.code.consts.shrink_to_fit();
        self.code.positions = bytecode::encode_positions(&self.pos_raw);
        // ループのある関数は、1 度目の呼び出しから IC を使う（大きすぎるものは 2 度目から）
        if self.has_loop && self.code.nics <= 2048 {
            self.code.calls = u8::MAX;
        }
        Ok(self.code)
    }
}

/// 中の関数が参照する名前をすべて集める（関数の本体は降りない。free を使う）
fn collect_captured(stmts: &[Stmt], out: &mut BTreeSet<String>, eval: &mut bool) {
    V { out, eval }.stmts(stmts);
}

fn collect_captured_expr(e: &Expr, out: &mut BTreeSet<String>, eval: &mut bool) {
    V { out, eval }.expr(e);
}

struct V<'x> {
    out: &'x mut BTreeSet<String>,
    eval: &'x mut bool,
}

    impl V<'_> {
        fn func(&mut self, f: &Function) {
            for n in f.free.iter() {
                self.out.insert(n.to_string());
            }
            if f.has_eval {
                *self.eval = true;
            }
            if f.kind == FunctionKind::Arrow {
                if f.uses_this {
                    for p in ["%this", "%newtarget", "%func"] {
                        self.out.insert(p.to_string());
                    }
                }
                if f.uses_arguments {
                    self.out.insert("arguments".to_string());
                }
            }
        }
        fn class(&mut self, c: &Class) {
            if let Some(e) = &c.super_class {
                self.expr(e);
            }
            for d in c.decorators.iter() {
                self.expr(d);
            }
            for m in c.members.iter() {
                match m {
                    ClassMember::Method { key, func, decorators, .. } => {
                        for d in decorators {
                            self.expr(d);
                        }
                        self.key(key);
                        self.func(func);
                    }
                    ClassMember::Field { key, value, decorators, .. } => {
                        for d in decorators {
                            self.expr(d);
                        }
                        self.key(key);
                        if let Some(f) = value {
                            self.func(f);
                        }
                    }
                    ClassMember::StaticBlock(f) => self.func(f),
                }
            }
            // クラスの中のメソッドは、クラスの名前も参照し得る
            if let Some(id) = &c.id {
                self.out.insert(id.name.to_string());
            }
        }
        fn key(&mut self, k: &PropKey) {
            if let PropKey::Computed(e) = k {
                self.expr(e);
            }
        }
        fn stmts(&mut self, s: &[Stmt]) {
            for st in s {
                self.stmt(st);
            }
        }
        fn stmt(&mut self, s: &Stmt) {
            match &s.kind {
                StmtKind::Expr(e) | StmtKind::Throw(e) => self.expr(e),
                StmtKind::Return(e) => {
                    if let Some(e) = e {
                        self.expr(e)
                    }
                }
                StmtKind::Block(b) => self.stmts(b),
                StmtKind::Var(v) => self.var(v),
                StmtKind::Function(f) => self.func(f),
                StmtKind::Class(c) => self.class(c),
                StmtKind::If { test, then, otherwise } => {
                    self.expr(test);
                    self.stmt(then);
                    if let Some(o) = otherwise {
                        self.stmt(o);
                    }
                }
                StmtKind::For { init, test, update, body } => {
                    match init {
                        Some(ForInit::Var(v)) => self.var(v),
                        Some(ForInit::Expr(e)) => self.expr(e),
                        None => {}
                    }
                    if let Some(t) = test {
                        self.expr(t);
                    }
                    if let Some(u) = update {
                        self.expr(u);
                    }
                    self.stmt(body);
                }
                StmtKind::ForIn { left, right, body } | StmtKind::ForOf { left, right, body, .. } => {
                    match left {
                        ForHead::Var(v) => self.var(v),
                        ForHead::Pattern(p) => self.pattern(p),
                    }
                    self.expr(right);
                    self.stmt(body);
                }
                StmtKind::While { test, body } | StmtKind::DoWhile { body, test } => {
                    self.expr(test);
                    self.stmt(body);
                }
                StmtKind::Try { block, handler, finalizer } => {
                    self.stmts(block);
                    if let Some(h) = handler {
                        if let Some(p) = &h.param {
                            self.pattern(p);
                        }
                        self.stmts(&h.body);
                    }
                    if let Some(f) = finalizer {
                        self.stmts(f);
                    }
                }
                StmtKind::Switch { discriminant, cases } => {
                    self.expr(discriminant);
                    for c in cases {
                        if let Some(t) = &c.test {
                            self.expr(t);
                        }
                        self.stmts(&c.body);
                    }
                }
                StmtKind::Labeled { body, .. } => self.stmt(body),
                StmtKind::With { object, body } => {
                    self.expr(object);
                    self.stmt(body);
                    *self.eval = true;
                }
                StmtKind::Export(e) => match &**e {
                    ExportDecl::Decl(s) | ExportDecl::DefaultDecl(s) => self.stmt(s),
                    ExportDecl::DefaultExpr(e) => self.expr(e),
                    _ => {}
                },
                _ => {}
            }
        }
        fn var(&mut self, v: &VarDecl) {
            for d in v.decls.iter() {
                self.pattern(&d.target);
                if let Some(i) = &d.init {
                    self.expr(i);
                }
            }
        }
        fn pattern(&mut self, p: &Pattern) {
            match &p.kind {
                PatternKind::Ident(_) => {}
                PatternKind::Expr(e) => self.expr(e),
                PatternKind::Array { elems, rest } => {
                    for e in elems.iter().flatten() {
                        self.pattern(e);
                    }
                    if let Some(r) = rest {
                        self.pattern(r);
                    }
                }
                PatternKind::Object { props, rest } => {
                    for pp in props {
                        self.key(&pp.key);
                        self.pattern(&pp.value);
                    }
                    if let Some(r) = rest {
                        self.pattern(r);
                    }
                }
                PatternKind::Default { target, value } => {
                    self.pattern(target);
                    self.expr(value);
                }
            }
        }
        fn elems(&mut self, es: &[Element]) {
            for e in es {
                match e {
                    Element::Expr(x) | Element::Spread(x) => self.expr(x),
                }
            }
        }
        fn expr(&mut self, e: &Expr) {
            match &e.kind {
                ExprKind::Function(f) => self.func(f),
                ExprKind::Class(c) => self.class(c),
                ExprKind::Template(t) => {
                    for x in t.exprs.iter() {
                        self.expr(x)
                    }
                }
                ExprKind::TaggedTemplate { tag, quasi } => {
                    self.expr(tag);
                    for x in quasi.exprs.iter() {
                        self.expr(x)
                    }
                }
                ExprKind::Array(items) => {
                    for x in items.iter().flatten() {
                        match x {
                            Element::Expr(x) | Element::Spread(x) => self.expr(x),
                        }
                    }
                }
                ExprKind::Object(props) => {
                    for p in props {
                        match p {
                            Property::Init { key, value, .. } => {
                                self.key(key);
                                self.expr(value);
                            }
                            Property::Method { key, func, .. } => {
                                self.key(key);
                                self.func(func);
                            }
                            Property::Spread(x) => self.expr(x),
                        }
                    }
                }
                ExprKind::Unary { arg, .. } | ExprKind::Await(arg) => self.expr(arg),
                ExprKind::Update { target, .. } => self.expr(target),
                ExprKind::Binary { left, right, .. } | ExprKind::Logical { left, right, .. } => {
                    self.expr(left);
                    self.expr(right);
                }
                ExprKind::PrivateIn { right, .. } => self.expr(right),
                ExprKind::Assign { target, value, .. } => {
                    self.pattern(target);
                    self.expr(value);
                }
                ExprKind::Cond { test, then, otherwise } => {
                    self.expr(test);
                    self.expr(then);
                    self.expr(otherwise);
                }
                ExprKind::Call { callee, args, .. } => {
                    if let ExprKind::Ident(n) = &callee.kind {
                        if n == "eval" {
                            *self.eval = true;
                        }
                    }
                    self.expr(callee);
                    self.elems(args);
                }
                ExprKind::New { callee, args } => {
                    self.expr(callee);
                    self.elems(args);
                }
                ExprKind::Member { object, prop, .. } => {
                    self.expr(object);
                    if let MemberProp::Computed(p) = prop {
                        self.expr(p);
                    }
                }
                ExprKind::OptionalChain(x) => self.expr(x),
                ExprKind::Seq(xs) => {
                    for x in xs {
                        self.expr(x)
                    }
                }
                ExprKind::Yield { arg, .. } => {
                    if let Some(a) = arg {
                        self.expr(a)
                    }
                }
                ExprKind::Import { source, options, .. } => {
                    self.expr(source);
                    if let Some(o) = options {
                        self.expr(o);
                    }
                }
                _ => {}
            }
        }
    }

/// try_open から try_close へ渡す物
pub(crate) struct TryOpen {
    mark: u16,
    /// finally があるとき: 種類を入れるレジスタ（値はその次）と、finally の入口
    fin: Option<(u16, Label)>,
    start: u32,
}

/// 流しながらコンパイルする関数の、文の並び 1 つ（本体か try のブロック）の直下の宣言
#[derive(Default)]
struct StreamBlock<'a> {
    lex: Vec<(String, Decl)>,
    funcs: Vec<Box<Function<'a>>>,
    finally: bool,
    /// 直下の using と await using の有無
    using: (bool, bool),
}

/// 本体をコンパイルする前に集めておく物
#[derive(Default)]
struct BodyInfo {
    /// 中の関数が参照する名前
    captured: BTreeSet<String>,
    eval: bool,
    vars: Vec<(String, u32)>,
    /// sloppy のブロックの中の関数宣言（Annex B）
    annex: Vec<(String, u32)>,
}

/// let/const/using の宣言の種類
pub(crate) fn lex_decl(k: VarKind) -> Decl {
    match k {
        VarKind::Let => Decl::Let,
        _ => Decl::Const,
    }
}

/// 文の並びの直下にある let/const/class
fn lexical_names(stmts: &[Stmt], out: &mut Vec<(String, Decl)>) {
    for s in stmts {
        match &s.kind {
            StmtKind::Var(v) if v.kind != VarKind::Var => {
                let decl = lex_decl(v.kind);
                for d in v.decls.iter() {
                    pattern_names(&d.target, &mut |n, _| out.push((n.to_string(), decl)));
                }
            }
            StmtKind::Class(c) => {
                if let Some(id) = &c.id {
                    out.push((id.name.to_string(), Decl::Class));
                }
            }
            StmtKind::Export(e) => {
                if let ExportDecl::Decl(s) = &**e {
                    lexical_names(core::slice::from_ref(s), out);
                }
            }
            _ => {}
        }
    }
}

/// 宣言の集め方（巻き上げ）
fn var_names(stmts: &[Stmt], out: &mut Vec<(String, u32)>) {
    fn pat(p: &Pattern, out: &mut Vec<(String, u32)>) {
        pattern_names(p, &mut |n, at| out.push((n.to_string(), at)));
    }
    fn stmt(s: &Stmt, out: &mut Vec<(String, u32)>) {
        match &s.kind {
            StmtKind::Var(v) if v.kind == VarKind::Var => {
                for d in v.decls.iter() {
                    pat(&d.target, out);
                }
            }
            StmtKind::Block(b) => var_names(b, out),
            StmtKind::If { then, otherwise, .. } => {
                stmt(then, out);
                if let Some(o) = otherwise {
                    stmt(o, out);
                }
            }
            StmtKind::For { init, body, .. } => {
                if let Some(ForInit::Var(v)) = init {
                    if v.kind == VarKind::Var {
                        for d in v.decls.iter() {
                            pat(&d.target, out);
                        }
                    }
                }
                stmt(body, out);
            }
            StmtKind::ForIn { left, body, .. } | StmtKind::ForOf { left, body, .. } => {
                if let ForHead::Var(v) = left {
                    if v.kind == VarKind::Var {
                        for d in v.decls.iter() {
                            pat(&d.target, out);
                        }
                    }
                }
                stmt(body, out);
            }
            StmtKind::While { body, .. } | StmtKind::DoWhile { body, .. } | StmtKind::Labeled { body, .. } => {
                stmt(body, out)
            }
            StmtKind::With { body, .. } => stmt(body, out),
            StmtKind::Try { block, handler, finalizer } => {
                var_names(block, out);
                if let Some(h) = handler {
                    var_names(&h.body, out);
                }
                if let Some(f) = finalizer {
                    var_names(f, out);
                }
            }
            StmtKind::Switch { cases, .. } => {
                for c in cases {
                    var_names(&c.body, out);
                }
            }
            StmtKind::Export(e) => {
                if let ExportDecl::Decl(s) = &**e {
                    stmt(s, out);
                }
            }
            _ => {}
        }
    }
    for s in stmts {
        stmt(s, out);
    }
}

/// ブロックの直下の宣言の名前（let/const/class と関数）
fn block_lexicals(stmts: &[Stmt], out: &mut Vec<String>) {
    let mut v = Vec::new();
    lexical_names(stmts, &mut v);
    out.extend(v.into_iter().map(|(n, _)| n));
    for s in stmts {
        if let StmtKind::Function(f) = &s.kind {
            if let Some(id) = &f.id {
                out.push(id.name.to_string());
            }
        }
    }
}

/// sloppy のブロックの中の関数宣言（Annex B: 関数の var にもなる）。
/// 外側のブロックなどの let/const/class・関数と名前がぶつかるもの（var に置き換えると構文エラーになるもの）は除く。
/// ctx は外側のブロックの宣言の名前。out は (名前, 関数の位置)
fn annex_b_functions(stmts: &[Stmt], top: bool, ctx: &mut Vec<String>, out: &mut Vec<(String, u32)>) {
    let base = ctx.len();
    if top {
        let mut v = Vec::new();
        lexical_names(stmts, &mut v);
        ctx.extend(v.into_iter().map(|(n, _)| n));
    } else {
        block_lexicals(stmts, ctx);
    }
    for s in stmts {
        annex_b_stmt(s, top, base, ctx, out);
    }
    ctx.truncate(base);
}

/// base: この文の並びより外の宣言の数（ctx[..base] が外側の分）
fn annex_b_stmt(s: &Stmt, top: bool, base: usize, ctx: &mut Vec<String>, out: &mut Vec<(String, u32)>) {
    match &s.kind {
        StmtKind::Function(f) if !top => {
            if let Some(id) = &f.id {
                if !f.is_async && !f.is_generator && !ctx[..base].iter().any(|n| **n == *id.name) {
                    out.push((id.name.to_string(), f.span.start));
                }
            }
        }
        StmtKind::Block(b) => annex_b_functions(b, false, ctx, out),
        StmtKind::If { then, otherwise, .. } => {
            annex_b_functions(core::slice::from_ref(then), false, ctx, out);
            if let Some(o) = otherwise {
                annex_b_functions(core::slice::from_ref(o), false, ctx, out);
            }
        }
        StmtKind::Labeled { body, .. } => annex_b_stmt(body, top, base, ctx, out),
        StmtKind::Try { block, handler, finalizer } => {
            annex_b_functions(block, false, ctx, out);
            if let Some(h) = handler {
                // 単純な catch 引数は var と重なってよい（B.3.4）。分割代入は重ならない
                let n = ctx.len();
                if let Some(p) = &h.param {
                    if !matches!(p.kind, PatternKind::Ident(_)) {
                        pattern_names(p, &mut |name, _| ctx.push(name.to_string()));
                    }
                }
                annex_b_functions(&h.body, false, ctx, out);
                ctx.truncate(n);
            }
            if let Some(f) = finalizer {
                annex_b_functions(f, false, ctx, out);
            }
        }
        StmtKind::Switch { cases, .. } => {
            let n = ctx.len();
            for c in cases {
                block_lexicals(&c.body, ctx);
            }
            let inner = ctx.len();
            for c in cases {
                for s in c.body.iter() {
                    annex_b_stmt(s, false, n, ctx, out);
                }
            }
            debug_assert!(ctx.len() == inner);
            ctx.truncate(n);
        }
        StmtKind::For { init, body, .. } => {
            let n = ctx.len();
            if let Some(ForInit::Var(v)) = init {
                if v.kind != VarKind::Var {
                    for d in v.decls.iter() {
                        pattern_names(&d.target, &mut |name, _| ctx.push(name.to_string()));
                    }
                }
            }
            annex_b_functions(core::slice::from_ref(body), false, ctx, out);
            ctx.truncate(n);
        }
        StmtKind::ForIn { left, body, .. } | StmtKind::ForOf { left, body, .. } => {
            let n = ctx.len();
            if let ForHead::Var(v) = left {
                if v.kind != VarKind::Var {
                    for d in v.decls.iter() {
                        pattern_names(&d.target, &mut |name, _| ctx.push(name.to_string()));
                    }
                }
            }
            annex_b_functions(core::slice::from_ref(body), false, ctx, out);
            ctx.truncate(n);
        }
        StmtKind::While { body, .. } | StmtKind::DoWhile { body, .. } => annex_b_functions(core::slice::from_ref(body), false, ctx, out),
        _ => {}
    }
}

pub fn pattern_names(p: &Pattern, f: &mut impl FnMut(&str, u32)) {
    match &p.kind {
        PatternKind::Ident(n) => f(n, p.span.end),
        PatternKind::Expr(_) => {}
        PatternKind::Array { elems, rest } => {
            for e in elems.iter().flatten() {
                pattern_names(e, f);
            }
            if let Some(r) = rest {
                pattern_names(r, f);
            }
        }
        PatternKind::Object { props, rest } => {
            for pp in props {
                pattern_names(&pp.value, f);
            }
            if let Some(r) = rest {
                pattern_names(r, f);
            }
        }
        PatternKind::Default { target, .. } => pattern_names(target, f),
    }
}

// ---- 入口 ----

/// スクリプトをコンパイルして、最上位のコード（Code のセル）を返す
pub fn compile_script(vm: &mut Vm, src: &alloc::sync::Arc<bytecode::Source>) -> Result<Value, (String, u32)> {
    let text = src.text.as_str();
    let program = jsparse::parse(text, jsparse::Options { module: false, lazy: true })
        .map_err(|e| (e.message, e.span.start))?;
    let source = vm.sources.len() as u32;
    vm.sources.push(src.clone());
    let mut c = Compiler::new(vm, text, source);
    c.script = true;
    c.strict = program.strict;
    c.code.flags = bytecode::SCRIPT | if program.strict { bytecode::STRICT } else { 0 };
    c.code.span = (program.span.start, program.span.end);
    c.script_body(&program.body).map_err(|e| (e, 0))?;
    let code = c.finish().map_err(|e| (e, 0))?;
    Ok(vm.add_code(Box::new(code)))
}

/// 遅延した関数をコンパイルする（呼ばれる直前）
pub fn compile_lazy(vm: &mut Vm, cell: Value) -> Result<(), String> {
    let rec = *vm.lazies.get((vm.code_index(cell) & !bytecode::LAZY_BIT) as usize).unwrap();
    let (source, span, name, flags, length, fields) = (rec.source, rec.span, rec.name, rec.flags, rec.length, Value(0));
    let lazy = Lazy {
        free: vm.lazy_free[rec.free_at as usize..rec.free_at as usize + rec.free_len as usize].to_vec(),
        context: rec.context(),
        kind: rec.kind(),
        is_async: flags & bytecode::ASYNC != 0,
        is_generator: flags & bytecode::GENERATOR != 0,
    };
    let src = vm.sources[source as usize].clone();
    let stub = Function {
        id: None,
        kind: lazy.kind,
        is_async: lazy.is_async,
        is_generator: lazy.is_generator,
        params: Vec::new(),
        rest: None,
        body: Body::Lazy,
        span: Span { start: span.0, end: span.1 },
        strict: lazy.context.strict,
        simple_params: true,
        free: Vec::new(),
        has_eval: false,
        uses_arguments: false,
        uses_this: false,
        context: lazy.context,
    };
    // 大きな関数は構文木を持たずに、文を 1 つずつ読んでコンパイルする
    let stream = lazy.kind == FunctionKind::Normal && span.1 - span.0 > vm.stream_min;
    vm.streamed += stream as u32;
    let parsed = if stream { scan_stream(&src.text, &stub) } else { jsparse::parse_function(&src.text, &stub).map(|f| (f, BodyInfo::default(), Vec::new())) };
    let (f, info, blocks) = match parsed {
        Ok(x) => x,
        Err(e) => return Err(e.message),
    };
    let mut c = Compiler::new(vm, &src.text, source);
    for &(n, d, s) in lazy.free.iter() {
        let name = c.vm.to_rust(n);
        c.outer_with |= s & WITH_BIT != 0;
        c.ev.outer_mapped |= s & MAPPED_BIT != 0;
        c.outer.insert(name, (d, s));
    }
    c.privates = lazy.free.iter().map(|&(n, _, _)| n).filter_map(|n| {
        let s = c.vm.to_rust(n);
        s.starts_with('#').then_some(s)
    }).collect();
    c.code.name = name;
    c.code.flags = flags;
    c.code.length = length;
    c.code.fields = fields;
    c.code.span = span;
    if stream {
        c.stream_body(&f, &stub, info, &blocks)?;
    } else {
        c.function_body(&f)?;
    }
    let mut code = c.finish()?;
    code.flushable = true;
    (code.free_at, code.free_len, code.ctx) = (rec.free_at, rec.free_len, rec.ctx);
    vm.release_lazy(cell);
    vm.install_code(cell, Box::new(code));
    Ok(())
}

/// 流しながらコンパイルする関数を 1 度読み通して、宣言と、中の関数が参照する名前を集める
fn scan_stream<'a>(src: &'a str, stub: &Function) -> Result<(Function<'a>, BodyInfo, Vec<StreamBlock<'a>>), jsparse::Error> {
    let mut st = jsparse::stream_function(src, stub)?;
    let mut info = BodyInfo::default();
    let mut blocks = alloc::vec![StreamBlock::default()];
    // 開いている並びの番号（0 は本体）
    let mut open = alloc::vec![0usize];
    loop {
        let s = match st.next()? {
            jsparse::Item::Stmt(s) => s,
            jsparse::Item::TryStart => {
                open.push(blocks.len());
                blocks.push(StreamBlock::default());
                continue;
            }
            jsparse::Item::TryEnd { handler, finalizer } => {
                let at = open.pop().unwrap();
                blocks[at].finally = finalizer.is_some();
                // catch と finally の中身は、空の try の文として数える
                Stmt { kind: StmtKind::Try { block: Vec::new(), handler, finalizer }, span: Span::default() }
            }
            jsparse::Item::End(f) => return Ok((f, info, blocks)),
        };
        let one = core::slice::from_ref(&s);
        let at = *open.last().unwrap();
        let top = at == 0 && !matches!(s.kind, StmtKind::Try { .. });
        collect_captured(one, &mut info.captured, &mut info.eval);
        var_names(one, &mut info.vars);
        annex_b_functions(one, top, &mut Vec::new(), &mut info.annex);
        lexical_names(one, &mut blocks[at].lex);
        let u = using::using_scan(one);
        blocks[at].using = (blocks[at].using.0 | u.0, blocks[at].using.1 | u.1);
        if let StmtKind::Function(f) = s.kind {
            blocks[at].funcs.push(f);
        }
    }
}

impl Compiler<'_, '_> {
    /// 大きな関数の本体: もう一度読みながら、文を 1 つずつコンパイルする
    fn stream_body(&mut self, f: &Function, stub: &Function, mut info: BodyInfo, blocks: &[StreamBlock]) -> CResult {
        if f.strict {
            info.annex.clear();
        }
        let funcs: Vec<&Function> = blocks[0].funcs.iter().map(|f| &**f).collect();
        self.function_enter(f, info, &blocks[0].lex, &funcs)?;
        let mut st = jsparse::stream_function(self.src, stub).map_err(|e| e.message)?;
        let mut next = 1;
        let mut open: Vec<TryOpen> = Vec::new();
        let mut regions: Vec<Option<using::UsingRegion>> = Vec::new();
        let body_region = self.using_open_list(blocks[0].using);
        loop {
            match st.next().map_err(|e| e.message)? {
                jsparse::Item::Stmt(s) => {
                    // 本体の直下の関数宣言は入口で作ってある
                    if open.is_empty() && matches!(s.kind, StmtKind::Function(_)) {
                        continue;
                    }
                    self.stmt(&s)?;
                }
                jsparse::Item::TryStart => {
                    let b = &blocks[next];
                    next += 1;
                    let t = self.try_open(b.finally);
                    let funcs: Vec<&Function> = b.funcs.iter().map(|f| &**f).collect();
                    self.block_enter(&b.lex, &funcs)?;
                    regions.push(self.using_open_list(b.using));
                    open.push(t);
                }
                jsparse::Item::TryEnd { handler, finalizer } => {
                    if let Some(r) = regions.pop().unwrap() {
                        self.using_close(r)?;
                    }
                    self.pop_scope();
                    let t = open.pop().unwrap();
                    self.try_close(t, handler.as_ref(), finalizer.as_deref())?;
                }
                jsparse::Item::End(_) => break,
            }
        }
        if let Some(r) = body_region {
            self.using_close(r)?;
        }
        self.op(Op::LdaUndefined);
        self.op(Op::Return);
        Ok(())
    }

    /// 中の関数の Code を作る（本体があればすぐコンパイルし、なければ遅延）
    fn function_code(&mut self, f: &Function, name: Option<&str>) -> CResult<Value> {
        let mut flags = 0;
        if f.strict {
            flags |= bytecode::STRICT;
        }
        match f.kind {
            FunctionKind::Arrow => flags |= bytecode::ARROW,
            FunctionKind::Method => flags |= bytecode::METHOD,
            FunctionKind::Getter => flags |= bytecode::METHOD | bytecode::GETTER,
            FunctionKind::Setter => flags |= bytecode::METHOD | bytecode::SETTER,
            FunctionKind::Constructor => flags |= bytecode::CLASS_CTOR | bytecode::CONSTRUCTABLE | bytecode::METHOD,
            FunctionKind::DerivedConstructor => {
                flags |= bytecode::CLASS_CTOR | bytecode::DERIVED | bytecode::CONSTRUCTABLE | bytecode::METHOD
            }
            FunctionKind::Normal => {
                if !f.is_async && !f.is_generator {
                    flags |= bytecode::CONSTRUCTABLE;
                }
            }
        }
        if f.is_async {
            flags |= bytecode::ASYNC;
        }
        if f.is_generator {
            flags |= bytecode::GENERATOR;
        }
        if !f.simple_params {
            flags |= bytecode::NON_SIMPLE;
        }
        let lazy = self.lazy_info(f);
        let mut code = Code::new();
        code.flags = flags;
        code.source = self.source;
        code.span = (f.span.start, f.span.end);
        code.length = expected_args(f);
        let n = match (name, &f.id) {
            (_, Some(id)) if f.kind != FunctionKind::Method || name.is_none() => id.name.to_string(),
            (Some(n), _) => n.to_string(),
            _ => String::new(),
        };
        code.name = self.vm.intern_str(&n);
        let eager = !matches!(f.body, Body::Lazy);
        if !eager {
            // コンパイルは呼ばれるときまで、小さな記録だけ持つ
            let (free_at, free_len) = self.vm.push_lazy_free(&lazy.free);
            return Ok(self.vm.add_lazy(bytecode::LazyRec {
                cell: Value(0),
                name: code.name,
                source: code.source,
                span: code.span,
                flags,
                free_at,
                length: code.length,
                free_len,
                ctx: bytecode::LazyRec::pack_ctx(&lazy.context, lazy.kind),
                realm: self.vm.realm as u16,
            }));
        }
        // その場でコンパイルする
        let src = self.src;
        let mut c = Compiler::new(self.vm, src, self.source);
        for &(n, d, s) in lazy.free.iter() {
            let name = c.vm.to_rust(n);
            c.outer_with |= s & WITH_BIT != 0;
        c.ev.outer_mapped |= s & MAPPED_BIT != 0;
        c.outer.insert(name, (d, s));
        }
        c.privates = self.privates.clone();
        c.code = code;
        c.function_body(f)?;
        let code = c.finish()?;
        Ok(self.vm.add_code(Box::new(code)))
    }

    /// 関数の本体（仮引数の束縛から）
    fn function_body(&mut self, f: &Function) -> CResult {
        let empty: Vec<Stmt> = Vec::new();
        let (stmts, expr_body): (&[Stmt], Option<&Expr>) = match &f.body {
            Body::Block(b) => (b, None),
            Body::Expr(e) => (&empty, Some(e)),
            Body::Lazy => return Err("internal: lazy body".to_string()),
        };
        let mut info = BodyInfo::default();
        collect_captured(stmts, &mut info.captured, &mut info.eval);
        if let Some(e) = expr_body {
            collect_captured_expr(e, &mut info.captured, &mut info.eval);
        }
        var_names(stmts, &mut info.vars);
        if !f.strict {
            annex_b_functions(stmts, true, &mut Vec::new(), &mut info.annex);
        }
        let mut lex = Vec::new();
        lexical_names(stmts, &mut lex);
        let mut funcs: Vec<&Function> = Vec::new();
        for s in stmts {
            if let StmtKind::Function(func) = &s.kind {
                funcs.push(func);
            }
        }
        self.function_enter(f, info, &lex, &funcs)?;
        if let Some(e) = expr_body {
            if f.kind == FunctionKind::Method {
                // フィールドの初期値: 無名の関数・クラスにフィールド名がつく
                let n = self.vm.to_rust(self.code.name);
                self.expr_named(e, Some(&n))?;
            } else {
                self.expr(e)?;
            }
            self.op(Op::Return);
        } else {
            self.using_region(stmts, |c| c.stmts_hoisted(stmts))?;
            self.refresh_this(0)?;
            self.op(Op::LdaUndefined);
            self.op(Op::Return);
        }
        Ok(())
    }

    /// 派生クラスの constructor を終える前に、環境の this（アローの super() で束縛されたかもしれない）をフレームに写す
    pub(crate) fn refresh_this(&mut self, popped: u16) -> CResult {
        if self.kind == FunctionKind::DerivedConstructor && !self.is_arrow && self.captured.contains("%this") {
            if let Ref::Ctx { depth, slot, .. } = self.resolve("%this", 0) {
                self.emit(Op::LdaCtx, &[depth.saturating_sub(popped) as u32, slot as u32]);
                self.op(Op::RefreshThis);
            }
        }
        Ok(())
    }

    /// 関数の入口: 宣言を置き、仮引数を受け取り、関数宣言を作る
    fn function_enter(&mut self, f: &Function, info: BodyInfo, lex: &[(String, Decl)], funcs: &[&Function]) -> CResult {
        self.strict = f.strict;
        self.kind = f.kind;
        self.is_async = f.is_async;
        self.is_generator = f.is_generator;
        self.is_arrow = f.kind == FunctionKind::Arrow;
        // 中の関数が参照する名前
        let BodyInfo { captured: mut cap, mut eval, vars, annex } = info;
        eval |= f.has_eval;
        self.ev.context = f.context;
        if f.has_eval && !self.is_arrow {
            cap.insert("%this".to_string());
        }
        // mapped な arguments: 仮引数は環境に置く（仮引数がなければ、つなぐものがない）
        let mapped_args = f.uses_arguments && !f.strict && f.simple_params && !f.params.is_empty() && f.kind != FunctionKind::Arrow;
        self.ev.mapped.clear();
        if mapped_args {
            for p in f.params.iter() {
                pattern_names(p, &mut |n, _| {
                    cap.insert(n.to_string());
                });
            }
            cap.insert(alloc::format!("%args@{}", f.span.start));
        }
        for p in f.params.iter().chain(f.rest.iter()) {
            collect_captured_pattern(p, &mut cap, &mut eval);
        }
        self.captured = cap;
        self.captured_all = eval;

        self.code.nparams = f.params.len() as u16;
        // 仮引数はレジスタ 0.. に入ってくる
        self.regs = f.params.len() as u16;
        self.max_regs = self.regs;
        self.push_scope(true);
        let own_vars = (!f.strict && f.has_eval).then(|| alloc::format!("%vars@{}", f.span.start));
        self.setup_dyn(own_vars.clone());
        if let Some(n) = own_vars {
            self.declare(&n, Decl::Pseudo);
        }
        let uses_this_ctx = !self.is_arrow && self.captured.contains("%this");
        if uses_this_ctx {
            self.declare("%this", Decl::Pseudo);
            self.declare("%newtarget", Decl::Pseudo);
            self.declare("%func", Decl::Pseudo);
            self.code.flags |= bytecode::THIS_IN_CTX;
        }
        // 仮引数
        let simple = f.simple_params;
        // 仮引数に式がある: 仮引数と本体の var は別の環境（FunctionDeclarationInstantiation の 28 番）
        let sep = has_param_expressions(f);
        let mut param_names: Vec<(String, u32)> = Vec::new();
        for p in f.params.iter().chain(f.rest.iter()) {
            pattern_names(p, &mut |n, at| param_names.push((n.to_string(), at)));
        }
        let uses_arguments = f.uses_arguments
            && !self.is_arrow
            && !param_names.iter().any(|(n, _)| n == "arguments");
        // Annex B: 仮引数・arguments オブジェクト・最上位の let/const/class と名前がぶつかる関数は var にしない
        let mut names = Vec::new();
        if !self.strict {
            for (n, at) in annex {
                if !param_names.iter().any(|(p, _)| *p == n)
                    && !lex.iter().any(|(l, _)| *l == n)
                    && !(n == "arguments" && uses_arguments)
                {
                    self.annex_ok.insert(at);
                    names.push(n);
                }
            }
        }
        let annex = names;
        if simple {
            // 捕まらない仮引数は入ってきたレジスタのまま使う
            for (i, (n, _)) in param_names.iter().enumerate() {
                let captured = self.captured_all || self.captured.contains(n.as_str());
                let is_rest = i >= f.params.len();
                if captured || is_rest {
                    self.declare(n, Decl::Param);
                    continue;
                }
                let s = self.scopes.last_mut().unwrap();
                match s.find(n) {
                    Some(at) => s.bindings[at].loc = Loc::Reg(i as u16),
                    None => s.add(Binding {
                        name: n.clone(),
                        decl: Decl::Param,
                        loc: Loc::Reg(i as u16),
                        init_end: 0,
                    }),
                }
            }
        } else {
            let d = if sep { Decl::ParamTdz } else { Decl::Param };
            for (n, _) in param_names.iter() {
                self.declare(n, d);
            }
        }
        if uses_arguments {
            self.declare("arguments", Decl::Var);
            if mapped_args {
                self.declare(&alloc::format!("%args@{}", f.span.start), Decl::Pseudo);
            }
        }
        if !sep {
            self.declare_body(&vars, funcs, &annex, lex, &param_names);
        }
        // 名前つき関数式は自分の名前を見る（他の宣言が優先）
        let mut fn_name = None;
        if f.context.named_expr {
            if let Some(id) = &f.id {
                let n = id.name.to_string();
                if self.scopes.last().unwrap().find(&n).is_none() {
                    self.declare(&n, Decl::FnName);
                    fn_name = Some(n);
                }
            }
        }
        self.open_scope_ctx();
        if self.scopes.last().unwrap().ctx {
            self.code.flags |= bytecode::HAS_CTX;
        }
        if uses_this_ctx {
            // 派生クラスの constructor の this は super() まで穴
            let this = if self.kind == FunctionKind::DerivedConstructor { Op::LdaHole } else { Op::LdaThis };
            for (n, op) in [("%this", this), ("%newtarget", Op::LdaNewTarget), ("%func", Op::LdaFunction)] {
                self.op(op);
                self.store_name(n, 0)?;
            }
        }
        if let Some(n) = &fn_name {
            self.op(Op::LdaFunction);
            self.store_name(n, 0)?;
        }
        if sep {
            self.init_lexical_holes();
        }
        if uses_arguments && !simple {
            self.op(Op::CreateArguments);
            self.store_name("arguments", 0)?;
        }
        // 仮引数を環境に写す・分割代入する
        if simple {
            for (i, (n, _)) in param_names.iter().enumerate() {
                if let Ref::Ctx { .. } = self.resolve(n, u32::MAX) {
                    self.emit(Op::Ldar, &[i as u32]);
                    self.store_name(n, 0)?;
                }
            }
        } else {
            if f.has_eval {
                self.ev.in_params = true;
                self.ev.params = param_names.iter().map(|(n, _)| n.clone()).collect();
                if !self.is_arrow {
                    self.ev.params.push("arguments".to_string());
                }
            }
            for (i, p) in f.params.iter().enumerate() {
                self.emit(Op::Ldar, &[i as u32]);
                self.bind_pattern(p, if sep { Decl::ParamTdz } else { Decl::Param })?;
            }
            if let Some(r) = &f.rest {
                self.emit(Op::CreateRest, &[f.params.len() as u32]);
                self.bind_pattern(r, if sep { Decl::ParamTdz } else { Decl::Param })?;
            }
            self.ev.in_params = false;
            if sep {
                for b in self.scopes.last_mut().unwrap().bindings.iter_mut() {
                    if b.decl == Decl::ParamTdz {
                        b.decl = Decl::Param;
                        b.init_end = 0;
                    }
                }
            }
        }
        if simple {
            if let Some(r) = &f.rest {
                self.emit(Op::CreateRest, &[f.params.len() as u32]);
                self.bind_pattern(r, Decl::Param)?;
            }
        }
        if sep {
            // 本体の var は別の環境に。同名の仮引数・arguments は初期値を写す
            self.push_scope(true);
            self.declare_body(&vars, funcs, &annex, lex, &[]);
            self.open_scope_ctx();
            if self.scopes.last().unwrap().ctx {
                self.code.flags |= bytecode::HAS_CTX;
            }
            let outer = self.scopes.len() - 2;
            for (n, _) in vars.iter() {
                let from_param = param_names.iter().any(|(p, _)| p == n) || n == "arguments" && uses_arguments;
                if from_param {
                    self.load_scope_binding(outer, n);
                    self.store_name(n, 0)?;
                }
            }
        }
        if uses_arguments && simple {
            if mapped_args {
                let mut vals = Vec::new();
                let mut mapped = BTreeMap::new();
                for (i, (n, _)) in param_names.iter().enumerate() {
                    let last = !param_names[i + 1..].iter().any(|(m, _)| m == n);
                    match (last, self.resolve(n, u32::MAX)) {
                        (true, Ref::Ctx { slot, .. }) => {
                            vals.push(Value::smi(slot as i32));
                            if i < 256 {
                                mapped.insert(n.clone(), i as u16);
                            }
                        }
                        _ => vals.push(Value::smi(-1)),
                    }
                }
                let arr = self.vm.array_from(&vals);
                let k = self.konst(arr);
                self.emit(Op::CreateMappedArguments, &[k]);
                self.store_name(&alloc::format!("%args@{}", f.span.start), 0)?;
                self.ev.mapped = mapped;
            } else {
                self.op(Op::CreateArguments);
            }
            self.store_name("arguments", 0)?;
        }
        // var を undefined に（レジスタは 0 で始まるので）
        for (n, _) in vars.iter() {
            if param_names.iter().any(|(p, _)| p == n) || n == "arguments" && uses_arguments {
                continue;
            }
            if let Ref::Reg { r, .. } = self.resolve(n, u32::MAX) {
                self.op(Op::LdaUndefined);
                self.emit(Op::Star, &[r as u32]);
            }
        }
        if !self.strict {
            for n in annex.iter() {
                if n == "arguments" && uses_arguments {
                    continue;
                }
                if let Ref::Reg { r, .. } = self.resolve(n, u32::MAX) {
                    self.op(Op::LdaUndefined);
                    self.emit(Op::Star, &[r as u32]);
                }
            }
        }
        self.init_lexical_holes();
        for func in funcs {
            let code = self.function_code(func, None)?;
            let k = self.konst(code);
            self.emit(Op::CreateClosure, &[k]);
            let n = func.id.as_ref().unwrap().name.to_string();
            self.store_name(&n, 0)?;
        }
        if self.is_generator || self.is_async && self.is_generator {
            self.emit(Op::Suspend, &[2]);
        }
        Ok(())
    }

    /// 本体の var・関数・最上位の let/const/class を宣言する
    fn declare_body(
        &mut self,
        vars: &[(String, u32)],
        funcs: &[&Function],
        annex: &[String],
        lex: &[(String, Decl)],
        param_names: &[(String, u32)],
    ) {
        for (n, _) in vars.iter() {
            if !param_names.iter().any(|(p, _)| p == n) {
                self.declare(n, Decl::Var);
            }
        }
        for func in funcs.iter() {
            if let Some(id) = &func.id {
                self.declare(&id.name, Decl::Var);
            }
        }
        if !self.strict {
            for n in annex.iter() {
                if !param_names.iter().any(|(p, _)| p == n) {
                    self.declare(n, Decl::Var);
                }
            }
        }
        for (n, d) in lex {
            self.declare(n, *d);
        }
    }

    /// 外側の範囲（si 番）の束縛を acc に読む（内側の同名の束縛を飛ばす）
    fn load_scope_binding(&mut self, si: usize, name: &str) {
        let s = &self.scopes[si];
        let Some(b) = s.find(name).map(|i| s.bindings[i].clone()) else { return };
        let depth = self.scopes[si + 1..].iter().filter(|s| s.ctx).count() as u32;
        match b.loc {
            Loc::Reg(r) => self.emit(Op::Ldar, &[r as u32]),
            Loc::Ctx(slot) => self.emit(Op::LdaCtx, &[depth, slot as u32]),
        }
    }

    /// スクリプトの最上位
    fn script_body(&mut self, stmts: &[Stmt]) -> CResult {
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
        let mut vars = Vec::new();
        var_names(stmts, &mut vars);
        if !self.strict {
            let mut annex = Vec::new();
            annex_b_functions(stmts, true, &mut Vec::new(), &mut annex);
            for (n, at) in annex {
                self.annex_ok.insert(at);
                vars.push((n, 0));
            }
        }
        // GlobalDeclarationInstantiation: 何も作る前に、宣言できるかを確かめる
        let mut lex_names = Vec::new();
        for s in stmts {
            match &s.kind {
                StmtKind::Var(v) if v.kind != VarKind::Var => {
                    for d in v.decls.iter() {
                        pattern_names(&d.target, &mut |n, _| lex_names.push(n.to_string()));
                    }
                }
                StmtKind::Class(c) => {
                    if let Some(id) = &c.id {
                        lex_names.push(id.name.to_string());
                    }
                }
                _ => {}
            }
        }
        let fn_names: Vec<String> = stmts
            .iter()
            .filter_map(|s| if let StmtKind::Function(f) = &s.kind { f.id.as_ref().map(|i| i.name.to_string()) } else { None })
            .collect();
        let plain_vars: Vec<&String> = vars.iter().map(|(n, _)| n).filter(|n| !fn_names.contains(n)).collect();
        for (mode, names) in [
            (0, lex_names.iter().collect::<Vec<_>>()),
            (1, fn_names.iter().chain(plain_vars.iter().copied()).collect()),
            (2, fn_names.iter().rev().collect()),
            (3, plain_vars.clone()),
        ] {
            for n in names {
                let k = self.name(n);
                self.emit(Op::GlobalDeclCheck, &[k, mode]);
            }
        }
        for (n, _) in vars.iter() {
            let k = self.name(n);
            self.emit(Op::DeclareGlobalVar, &[k, 0]);
        }
        // 最上位の let/const/class はスクリプトの間で共有する表に
        for s in stmts {
            match &s.kind {
                StmtKind::Var(v) if v.kind != VarKind::Var => {
                    for d in v.decls.iter() {
                        let mut names = Vec::new();
                        pattern_names(&d.target, &mut |n, _| names.push(n.to_string()));
                        for n in names {
                            let k = self.name(&n);
                            self.emit(Op::DeclareGlobalLex, &[k, (v.kind == VarKind::Const) as u32]);
                        }
                    }
                }
                StmtKind::Class(c) => {
                    if let Some(id) = &c.id {
                        let k = self.name(&id.name);
                        self.emit(Op::DeclareGlobalLex, &[k, 0]);
                    }
                }
                _ => {}
            }
        }
        for s in stmts {
            if let StmtKind::Function(func) = &s.kind {
                let code = self.function_code(func, None)?;
                let k = self.konst(code);
                self.emit(Op::CreateClosure, &[k]);
                let n = self.name(&func.id.as_ref().unwrap().name);
                self.emit(Op::DeclareGlobalVar, &[n, 1]);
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

    /// ブロックの let/const/class を足す
    fn declare_lexical(&mut self, stmts: &[Stmt]) {
        let mut lex = Vec::new();
        lexical_names(stmts, &mut lex);
        for (n, d) in lex {
            self.declare(&n, d);
        }
    }

    /// let/const/class のレジスタを HOLE に（TDZ）
    fn init_lexical_holes(&mut self) {
        let s = self.scopes.last().unwrap();
        let mut regs = Vec::new();
        let mut slots = Vec::new();
        for b in s.bindings.iter() {
            if b.decl.lexical() {
                match b.loc {
                    Loc::Reg(r) => regs.push(r),
                    Loc::Ctx(slot) => slots.push(slot),
                }
            }
        }
        for r in regs {
            self.op(Op::LdaHole);
            self.emit(Op::Star, &[r as u32]);
        }
        for slot in slots {
            self.op(Op::LdaHole);
            self.emit(Op::StaCtx, &[0, slot as u32]);
        }
    }

    /// ブロックの文: 関数宣言を先に作ってから順に
    fn stmts_hoisted(&mut self, stmts: &[Stmt]) -> CResult {
        for s in stmts {
            if let StmtKind::Function(_) = &s.kind {
                continue;
            }
            self.stmt(s)?;
        }
        Ok(())
    }
}

fn collect_captured_pattern(p: &Pattern, out: &mut BTreeSet<String>, eval: &mut bool) {
    // 既定値の式の中の関数も環境を参照し得る
    match &p.kind {
        PatternKind::Default { target, value } => {
            collect_captured_expr(value, out, eval);
            collect_captured_pattern(target, out, eval);
        }
        PatternKind::Array { elems, rest } => {
            for e in elems.iter().flatten() {
                collect_captured_pattern(e, out, eval);
            }
            if let Some(r) = rest {
                collect_captured_pattern(r, out, eval);
            }
        }
        PatternKind::Object { props, rest } => {
            for pp in props {
                if let PropKey::Computed(k) = &pp.key {
                    collect_captured_expr(k, out, eval);
                }
                collect_captured_pattern(&pp.value, out, eval);
            }
            if let Some(r) = rest {
                collect_captured_pattern(r, out, eval);
            }
        }
        _ => {}
    }
}

/// Function.prototype.length: 既定値や rest より前の引数の数
/// 仮引数に初期値か計算されたキーがある
fn has_param_expressions(f: &Function) -> bool {
    fn pat(p: &Pattern) -> bool {
        match &p.kind {
            PatternKind::Default { .. } => true,
            PatternKind::Array { elems, rest } => elems.iter().flatten().any(pat) || rest.as_ref().is_some_and(|r| pat(r)),
            PatternKind::Object { props, rest } => {
                props.iter().any(|pp| matches!(pp.key, PropKey::Computed(_)) || pat(&pp.value))
                    || rest.as_ref().is_some_and(|r| pat(r))
            }
            _ => false,
        }
    }
    !f.simple_params && f.params.iter().chain(f.rest.iter()).any(pat)
}

fn expected_args(f: &Function) -> u16 {
    let mut n = 0;
    for p in f.params.iter() {
        if let PatternKind::Default { .. } = p.kind {
            break;
        }
        n += 1;
    }
    n
}
