//! 名前の表（識別子に番号を振る）と、宣言・参照の記録。
//! 参照は 1 本の列に積み、スコープを閉じるときに「そのスコープで宣言された名前」を除いて残りを外へ渡す。
//! 宣言の衝突は、名前ごとの印（どのスコープで宣言したか）と取り消しの記録で調べる。

use crate::ast::Name;
use alloc::borrow::Cow;
use alloc::string::String;
use alloc::vec::Vec;

// 先に登録しておく名前（番号で素早く判定する）
pub const ARGUMENTS: u32 = 0;
pub const EVAL: u32 = 1;
pub const YIELD: u32 = 2;
pub const AWAIT: u32 = 3;
pub const LET: u32 = 4;
#[allow(dead_code)]
pub const STATIC: u32 = 5;
// 6..=11: implements interface package private protected public
pub const SPECIAL_END: u32 = 12;
const SPECIAL: [&str; SPECIAL_END as usize] = [
    "arguments",
    "eval",
    "yield",
    "await",
    "let",
    "static",
    "implements",
    "interface",
    "package",
    "private",
    "protected",
    "public",
];

// 字句スコープでの宣言の種類
pub const LEX_LET: u8 = 1;
pub const LEX_FUNC: u8 = 2;
pub const LEX_CATCH_SIMPLE: u8 = 3;
pub const LEX_CATCH_PATTERN: u8 = 4;

// var 系の宣言の種類
pub const VAR_VAR: u8 = 1;
pub const VAR_PARAM: u8 = 2;

struct Sym<'a> {
    name: Name<'a>,
    hash: u32,
    lex_scope: u32,
    lex_kind: u8,
    var_clock: u32,
    var_fn: u32,
    var_kind: u8,
    decl_stamp: u32,
    free_stamp: u32,
}

struct LexUndo {
    id: u32,
    scope: u32,
    kind: u8,
}

struct VarUndo {
    id: u32,
    clock: u32,
    func: u32,
    kind: u8,
}

/// ブロックなどのスコープ
#[derive(Clone, Copy, Debug)]
pub struct Scope {
    pub serial: u32,
    pub clock: u32,
    lex_start: usize,
    undo_start: usize,
    pub refs_start: usize,
    prev_floor: usize,
    /// 関数の最上位（またはプログラムの最上位）
    pub top: bool,
}

/// 関数ごとの記録の開始位置
#[derive(Clone, Copy, Debug, Default)]
pub struct FnScope {
    var_start: usize,
    var_undo_start: usize,
    /// 関数の最上位スコープの通し番号。この関数の中のスコープはこれ以上になる
    pub serial: u32,
}

pub struct Scopes<'a> {
    syms: Vec<Sym<'a>>,
    table: Vec<u32>,
    pub refs: Vec<u32>,
    var_decls: Vec<u32>,
    lex_decls: Vec<u32>,
    var_undo: Vec<VarUndo>,
    lex_undo: Vec<LexUndo>,
    clock: u32,
    serial: u32,
    stamp: u32,
    /// 現在のスコープの参照の始まり（これより前とは重複を除かない）
    floor: usize,
}

fn hash_str(s: &str) -> u32 {
    let mut h: u64 = 0xcbf29ce484222325;
    for &b in s.as_bytes() {
        h = (h ^ b as u64).wrapping_mul(0x100000001b3);
    }
    (h ^ (h >> 32)) as u32
}

impl<'a> Scopes<'a> {
    pub fn new() -> Self {
        let mut s = Scopes {
            syms: Vec::with_capacity(256),
            table: alloc::vec![0; 512],
            refs: Vec::with_capacity(256),
            var_decls: Vec::new(),
            lex_decls: Vec::new(),
            var_undo: Vec::new(),
            lex_undo: Vec::new(),
            clock: 0,
            serial: 0,
            stamp: 0,
            floor: 0,
        };
        for n in SPECIAL {
            s.intern_str(n);
        }
        s
    }

    fn find(&self, s: &str, h: u32) -> Result<u32, usize> {
        let mask = self.table.len() - 1;
        let mut i = h as usize & mask;
        loop {
            let e = self.table[i];
            if e == 0 {
                return Err(i);
            }
            let sym = &self.syms[e as usize - 1];
            if sym.hash == h && sym.name.as_ref() == s {
                return Ok(e - 1);
            }
            i = (i + 1) & mask;
        }
    }

    fn insert(&mut self, slot: usize, name: Name<'a>, h: u32) -> u32 {
        let id = self.syms.len() as u32;
        self.syms.push(Sym {
            name,
            hash: h,
            lex_scope: 0,
            lex_kind: 0,
            var_clock: 0,
            var_fn: 0,
            var_kind: 0,
            decl_stamp: 0,
            free_stamp: 0,
        });
        self.table[slot] = id + 1;
        if self.syms.len() * 2 > self.table.len() {
            self.grow();
        }
        id
    }

    fn grow(&mut self) {
        let n = self.table.len() * 2;
        self.table = alloc::vec![0; n];
        let mask = n - 1;
        for (id, sym) in self.syms.iter().enumerate() {
            let mut i = sym.hash as usize & mask;
            while self.table[i] != 0 {
                i = (i + 1) & mask;
            }
            self.table[i] = id as u32 + 1;
        }
    }

    pub fn intern_str(&mut self, s: &'a str) -> u32 {
        let h = hash_str(s);
        match self.find(s, h) {
            Ok(id) => id,
            Err(slot) => self.insert(slot, Cow::Borrowed(s), h),
        }
    }

    pub fn intern_owned(&mut self, s: &str) -> u32 {
        let h = hash_str(s);
        match self.find(s, h) {
            Ok(id) => id,
            Err(slot) => self.insert(slot, Cow::Owned(String::from(s)), h),
        }
    }

    pub fn intern_name(&mut self, n: &Name<'a>) -> u32 {
        match n {
            Cow::Borrowed(s) => self.intern_str(s),
            Cow::Owned(s) => self.intern_owned(s),
        }
    }

    pub fn ref_len(&self) -> usize {
        self.refs.len()
    }

    pub fn name(&self, id: u32) -> &Name<'a> {
        &self.syms[id as usize].name
    }

    #[inline]
    pub fn add_ref(&mut self, id: u32) {
        if self.refs.len() <= self.floor || self.refs.last() != Some(&id) {
            self.refs.push(id);
        }
    }

    pub fn enter_scope(&mut self, refs_start: usize, top: bool) -> Scope {
        self.clock += 1;
        self.serial += 1;
        let prev_floor = core::mem::replace(&mut self.floor, refs_start);
        Scope {
            serial: self.serial,
            clock: self.clock,
            lex_start: self.lex_decls.len(),
            undo_start: self.lex_undo.len(),
            refs_start,
            prev_floor,
            top,
        }
    }

    pub fn fn_scope(&self, sc: &Scope) -> FnScope {
        FnScope { var_start: self.var_decls.len(), var_undo_start: self.var_undo.len(), serial: sc.serial }
    }

    fn restore_lex(&mut self, sc: &Scope) {
        while self.lex_undo.len() > sc.undo_start {
            let u = self.lex_undo.pop().unwrap();
            let s = &mut self.syms[u.id as usize];
            s.lex_scope = u.scope;
            s.lex_kind = u.kind;
        }
        self.lex_decls.truncate(sc.lex_start);
    }

    /// ブロックを閉じる。そのブロックで宣言された名前への参照は外へ渡さない
    pub fn exit_block(&mut self, sc: &Scope) {
        if self.lex_decls.len() > sc.lex_start {
            self.stamp += 1;
            let stamp = self.stamp;
            for &id in &self.lex_decls[sc.lex_start..] {
                self.syms[id as usize].decl_stamp = stamp;
            }
            let mut w = sc.refs_start;
            for r in sc.refs_start..self.refs.len() {
                let id = self.refs[r];
                if self.syms[id as usize].decl_stamp != stamp {
                    self.refs[w] = id;
                    w += 1;
                }
            }
            self.refs.truncate(w);
        }
        self.floor = sc.prev_floor;
        self.restore_lex(sc);
    }

    /// 関数（またはプログラム）を閉じる。宣言されていない名前（重複なし）を返し、参照の列にも残す
    pub fn exit_function(&mut self, sc: &Scope, fs: &FnScope, own_name: Option<u32>) -> Vec<Name<'a>> {
        self.stamp += 1;
        let stamp = self.stamp;
        for &id in &self.var_decls[fs.var_start..] {
            self.syms[id as usize].decl_stamp = stamp;
        }
        for &id in &self.lex_decls[sc.lex_start..] {
            self.syms[id as usize].decl_stamp = stamp;
        }
        if let Some(id) = own_name {
            self.syms[id as usize].decl_stamp = stamp;
        }
        let mut w = sc.refs_start;
        for r in sc.refs_start..self.refs.len() {
            let id = self.refs[r];
            let s = &mut self.syms[id as usize];
            if s.decl_stamp != stamp && s.free_stamp != stamp {
                s.free_stamp = stamp;
                self.refs[w] = id;
                w += 1;
            }
        }
        self.refs.truncate(w);
        let free: Vec<Name<'a>> = self.refs[sc.refs_start..].iter().map(|&id| self.syms[id as usize].name.clone()).collect();
        self.var_decls.truncate(fs.var_start);
        while self.var_undo.len() > fs.var_undo_start {
            let u = self.var_undo.pop().unwrap();
            let s = &mut self.syms[u.id as usize];
            s.var_clock = u.clock;
            s.var_fn = u.func;
            s.var_kind = u.kind;
        }
        self.floor = sc.prev_floor;
        self.restore_lex(sc);
        free
    }

    /// exit_function の直後に呼ぶ。既定値の参照は本体の宣言で隠れない。
    /// 本体の自由変数と同じ印を使い、名前のリストを毎回探さずに済ませる。
    pub fn add_param_outer(&mut self, id: u32, free: &mut Vec<Name<'a>>) {
        let s = &mut self.syms[id as usize];
        if s.free_stamp != self.stamp {
            s.free_stamp = self.stamp;
            free.push(s.name.clone());
            self.add_ref(id);
        }
    }

    /// let/const/class/ブロック内の関数の宣言。重複していれば false
    pub fn declare_lex(&mut self, id: u32, kind: u8, sc: &Scope, fs: &FnScope, sloppy: bool) -> bool {
        let s = &mut self.syms[id as usize];
        if s.lex_scope == sc.serial {
            // 同じスコープ。sloppy ならブロック内の関数どうしの重複は許される
            return sloppy && kind == LEX_FUNC && s.lex_kind == LEX_FUNC;
        }
        if s.var_fn == fs.serial && s.var_clock >= sc.clock {
            return false;
        }
        self.lex_undo.push(LexUndo { id, scope: s.lex_scope, kind: s.lex_kind });
        s.lex_scope = sc.serial;
        s.lex_kind = kind;
        self.lex_decls.push(id);
        true
    }

    /// var・仮引数・関数最上位の関数宣言。Ok(true) は仮引数の重複。Err は let などとの衝突
    pub fn declare_var(&mut self, id: u32, kind: u8, fs: &FnScope) -> Result<bool, ()> {
        let s = &mut self.syms[id as usize];
        if s.lex_scope != 0 && s.lex_scope >= fs.serial && s.lex_kind != LEX_CATCH_SIMPLE {
            return Err(());
        }
        let mut dup = false;
        if s.var_fn == fs.serial {
            dup = kind == VAR_PARAM && s.var_kind == VAR_PARAM;
        } else {
            self.var_undo.push(VarUndo { id, clock: s.var_clock, func: s.var_fn, kind: s.var_kind });
            s.var_fn = fs.serial;
            s.var_kind = kind;
            self.var_decls.push(id);
        }
        s.var_clock = self.clock;
        Ok(dup)
    }

    /// Annex B: ブロック内の関数宣言を関数全体の var としても扱う（衝突は調べない）
    pub fn declare_hoisted(&mut self, id: u32) {
        self.var_decls.push(id);
    }
}

impl<'a> Scopes<'a> {
    /// 最上位のスコープで宣言されているか（export の検査用）
    pub fn is_declared_top(&self, id: u32, sc: &Scope, fs: &FnScope) -> bool {
        let s = &self.syms[id as usize];
        s.var_fn == fs.serial || s.lex_scope == sc.serial
    }

    /// この関数の中で宣言された単純な catch の引数か
    pub fn is_live_catch_param(&self, id: u32, fs: &FnScope) -> bool {
        let s = &self.syms[id as usize];
        s.lex_kind == LEX_CATCH_SIMPLE && s.lex_scope >= fs.serial
    }

    /// 仮引数の式（既定値など）が参照している名前のうち、仮引数そのものではないもの。
    /// 本体の var と同じ名前でも、仮引数の式からは外側の変数が見えるので、free に含める必要がある
    pub fn param_outer_refs(&mut self, sc: &Scope, end: usize, params: &[(u32, crate::ast::Span)]) -> Vec<u32> {
        self.stamp += 1;
        let stamp = self.stamp;
        for &(id, _) in params {
            self.syms[id as usize].decl_stamp = stamp;
        }
        let mut out = Vec::new();
        for &id in &self.refs[sc.refs_start..end.min(self.refs.len())] {
            let s = &mut self.syms[id as usize];
            if s.decl_stamp != stamp && s.free_stamp != stamp {
                s.free_stamp = stamp;
                out.push(id);
            }
        }
        out
    }

    /// 関数に宣言された var 系の名前（仮引数の検査用）
    pub fn var_ids(&self, fs: &FnScope) -> &[u32] {
        &self.var_decls[fs.var_start..]
    }
}
