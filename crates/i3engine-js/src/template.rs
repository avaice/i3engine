//! コンパイルした結果を Vm から取り出して（export）、別の Vm に入れる（import）
//!
//! 同じスクリプト（ブラウザの組み込みの JS など）を Vm ごとに解析し直さないために使う。
//! 取り出すのは、スクリプトの最上位のコードと、そこから辿れる関数。コンパイル済みの関数はバイトコードごと、
//! まだの関数は記録（LazyRec）のまま持つ。本文（Source）は Vm の間で共有する。

use alloc::boxed::Box;
use alloc::collections::BTreeMap;
use alloc::sync::Arc;
use alloc::vec::Vec;

use crate::bytecode::{self, Code, Handler, LazyRec, Source};
use crate::compiler::EvalSite;
use crate::heap::Kind;
use crate::string::INTERNED;
use crate::{Value, Vm};

/// Vm によらない形にした値（定数表・名前に出てくるもの）
#[derive(Clone, Copy)]
enum Const {
    /// Smi と、ヒープの先頭の決まったセル（undefined など）。どの Vm でも同じ
    Raw(u32),
    Number(f64),
    /// Template::strs の番号
    Str(u32),
    /// Template::funcs の番号
    Func(u32),
}

/// 文字列 1 つ。中身は Template::chars の at から（wide なら UTF-16 を 2 バイトずつ）
struct Str {
    at: u32,
    /// 文字数
    len: u32,
    wide: bool,
    interned: bool,
}

struct Func {
    name: Const,
    /// Template::sources の番号
    source: u32,
    span: (u32, u32),
    flags: u32,
    /// 自由な名前は Template::frees の free_at から free_len 個
    free_at: u32,
    free_len: u16,
    length: u16,
    ctx: u16,
    /// コンパイル済みなら、その中身
    body: Option<Box<Body>>,
}

struct Body {
    bytecode: Box<[u8]>,
    consts: Box<[Const]>,
    nics: u32,
    flushable: bool,
    handlers: Box<[Handler]>,
    nregs: u16,
    nparams: u16,
    positions: Box<[u8]>,
    fields: Const,
    evals: Vec<Arc<EvalSite>>,
}

/// 取り出したコード。どのスレッドの Vm にも、何度でも入れられる
pub struct Template {
    sources: Vec<Arc<Source>>,
    chars: Vec<u8>,
    strs: Vec<Str>,
    /// 自由な名前（名前、段数、番号）
    frees: Vec<(Const, u16, u32)>,
    /// 0 番が最上位
    funcs: Vec<Func>,
    /// Vm::code_texts の範囲（funcs の番号つき）
    texts: Vec<(u32, (u32, u32))>,
}

struct Export<'a> {
    vm: &'a Vm,
    t: Template,
    /// Vm のソースの番号 → sources の番号
    source_at: BTreeMap<u32, u32>,
    /// 文字列のセル → strs の番号
    str_at: BTreeMap<u32, u32>,
    /// 関数のセル → funcs の番号
    func_at: BTreeMap<u32, u32>,
}

impl Export<'_> {
    fn value(&mut self, v: Value) -> Option<Const> {
        if v.is_smi() || v.off() < Value::FIXED_END {
            return Some(Const::Raw(v.0));
        }
        let heap = &self.vm.heap;
        Some(match heap.kind(v) {
            Kind::Number => Const::Number(heap.rf64(v.off() + 8)),
            Kind::Str1 | Kind::Str2 | Kind::Cons => Const::Str(self.string(v)),
            Kind::Code => Const::Func(self.func(v)?),
            // オブジェクト（テンプレートリテラルの配列など）・BigInt などは持ち出さない
            _ => return None,
        })
    }

    fn string(&mut self, s: Value) -> u32 {
        if let Some(&i) = self.str_at.get(&s.0) {
            return i;
        }
        let heap = &self.vm.heap;
        let (kind, len) = (heap.kind(s), heap.r32(s.off() + 4));
        let at = self.t.chars.len() as u32;
        // 連結の途中の文字列（実行時に付けた関数名など）は、つなげた形で持つ
        let wide = match kind {
            Kind::Str1 => {
                self.t.chars.extend_from_slice(heap.bytes(s.off() + 12, len as usize));
                false
            }
            _ => {
                let mut units = Vec::with_capacity(len as usize);
                self.units(s, &mut units);
                let wide = units.iter().any(|&u| u > 255);
                match wide {
                    true => self.t.chars.extend(units.iter().flat_map(|u| u.to_le_bytes())),
                    false => self.t.chars.extend(units.iter().map(|&u| u as u8)),
                }
                wide
            }
        };
        let i = self.t.strs.len() as u32;
        self.t.strs.push(Str { at, len, wide, interned: kind != Kind::Cons && heap.flags(s) & INTERNED != 0 });
        self.str_at.insert(s.0, i);
        i
    }

    /// 文字列の UTF-16 の並び
    fn units(&self, s: Value, out: &mut Vec<u16>) {
        let heap = &self.vm.heap;
        let len = heap.r32(s.off() + 4) as usize;
        match heap.kind(s) {
            Kind::Str1 => out.extend(heap.bytes(s.off() + 12, len).iter().map(|&b| b as u16)),
            Kind::Str2 => out.extend_from_slice(heap.u16s(s.off() + 12, len)),
            _ => {
                // 平らにしたあとは、左が全体で右は空（0）
                self.units(heap.rv(s.off() + 12), out);
                let right = heap.rv(s.off() + 16);
                if right.0 != 0 {
                    self.units(right, out);
                }
            }
        }
    }

    fn source(&mut self, i: u32) -> u32 {
        if let Some(&at) = self.source_at.get(&i) {
            return at;
        }
        let at = self.t.sources.len() as u32;
        self.t.sources.push(self.vm.sources[i as usize].clone());
        self.source_at.insert(i, at);
        at
    }

    #[allow(clippy::too_many_arguments)]
    fn head(&mut self, name: Value, source: u32, span: (u32, u32), flags: u32, length: u16, ctx: u16, free: (u32, u16)) -> Option<Func> {
        let vm = self.vm;
        let mut names = Vec::with_capacity(free.1 as usize);
        for &(n, depth, slot) in &vm.lazy_free[free.0 as usize..free.0 as usize + free.1 as usize] {
            names.push((self.value(n)?, depth, slot));
        }
        let free_at = self.t.frees.len() as u32;
        self.t.frees.extend_from_slice(&names);
        Some(Func { name: self.value(name)?, source: self.source(source), span, flags, free_at, free_len: free.1, length, ctx, body: None })
    }

    fn body(&mut self, c: &Code) -> Option<Box<Body>> {
        let mut consts = Vec::with_capacity(c.consts.len());
        for &v in c.consts.iter() {
            consts.push(self.value(v)?);
        }
        Some(Box::new(Body {
            bytecode: c.bytecode.as_slice().into(),
            consts: consts.into(),
            nics: c.nics,
            flushable: c.flushable,
            handlers: c.handlers.as_slice().into(),
            nregs: c.nregs,
            nparams: c.nparams,
            positions: c.positions.as_slice().into(),
            fields: self.value(c.fields)?,
            evals: c.evals.clone(),
        }))
    }

    fn func(&mut self, cell: Value) -> Option<u32> {
        if let Some(&i) = self.func_at.get(&cell.0) {
            return Some(i);
        }
        // 番号を先に取る（最上位が 0 番になる）。中身は子を取り出したあとで入れる
        let i = self.t.funcs.len();
        self.t.funcs.push(Func { name: Const::Raw(0), source: 0, span: (0, 0), flags: 0, free_at: 0, free_len: 0, length: 0, ctx: 0, body: None });
        self.func_at.insert(cell.0, i as u32);
        let vm = self.vm;
        let f = if vm.is_lazy(cell) {
            let l = vm.lazies[(vm.code_index(cell) & !bytecode::LAZY_BIT) as usize];
            self.head(l.name, l.source, l.span, l.flags, l.length, l.ctx, (l.free_at, l.free_len))?
        } else {
            let c = vm.code(cell);
            let free = (c.free_at, if c.flushable { c.free_len } else { 0 });
            match self.body(c) {
                Some(body) => {
                    let mut f = self.head(c.name, c.source, c.span, c.flags, c.length, c.ctx, free)?;
                    f.body = Some(body);
                    f
                }
                // 持ち出せない定数を持つ関数は、コンパイル前の形にする（入れた先で呼ばれたときにコンパイルする）
                None if c.flushable => {
                    let flags = c.flags & !(bytecode::THIS_IN_CTX | bytecode::HAS_CTX);
                    self.head(c.name, c.source, c.span, flags, c.length, c.ctx, free)?
                }
                None => return None,
            }
        };
        self.t.funcs[i] = f;
        if let Some(&text) = vm.code_texts.get(&cell) {
            self.t.texts.push((i as u32, text));
        }
        Some(i as u32)
    }
}

/// code（スクリプトの最上位のコード）と、そこから辿れる関数を取り出す。持ち出せない値があれば None
pub fn export(vm: &Vm, code: Value) -> Option<Template> {
    let t = Template { sources: Vec::new(), chars: Vec::new(), strs: Vec::new(), frees: Vec::new(), funcs: Vec::new(), texts: Vec::new() };
    let mut ex = Export { vm, t, source_at: BTreeMap::new(), str_at: BTreeMap::new(), func_at: BTreeMap::new() };
    ex.func(code)?;
    // 中身の入らなかった関数（持ち出せない定数のあった関数の子）は、どこからも指されない
    let mut t = ex.t;
    t.chars.shrink_to_fit();
    t.strs.shrink_to_fit();
    t.frees.shrink_to_fit();
    t.funcs.shrink_to_fit();
    t.texts.shrink_to_fit();
    Some(t)
}

struct Import<'a> {
    t: &'a Template,
    /// sources の 0 番が入った、Vm のソースの番号
    source_base: u32,
    /// strs の番号 → 作った文字列（まだなら 0）
    strs: Vec<Value>,
    /// funcs の番号 → 作ったセル（まだなら 0）
    cells: Vec<Value>,
}

impl Import<'_> {
    fn value(&mut self, vm: &mut Vm, c: Const) -> Value {
        match c {
            Const::Raw(bits) => Value(bits),
            Const::Number(n) => vm.number(n),
            Const::Str(i) => self.string(vm, i),
            Const::Func(i) => self.func(vm, i),
        }
    }

    fn string(&mut self, vm: &mut Vm, i: u32) -> Value {
        if self.strs[i as usize].0 != 0 {
            return self.strs[i as usize];
        }
        let s = &self.t.strs[i as usize];
        let (at, len) = (s.at as usize, s.len as usize);
        let v = if s.wide {
            let v = vm.alloc_str2(len);
            for (o, b) in vm.heap.u16s_mut(v.off() + 12, len).iter_mut().zip(self.t.chars[at..at + 2 * len].chunks_exact(2)) {
                *o = u16::from_le_bytes([b[0], b[1]]);
            }
            v
        } else {
            vm.new_latin1(&self.t.chars[at..at + len])
        };
        let v = if s.interned { vm.intern(v) } else { v };
        self.strs[i as usize] = v;
        v
    }

    fn func(&mut self, vm: &mut Vm, i: u32) -> Value {
        if self.cells[i as usize].0 != 0 {
            return self.cells[i as usize];
        }
        let t = self.t;
        let f = &t.funcs[i as usize];
        let name = self.value(vm, f.name);
        let mut free = Vec::with_capacity(f.free_len as usize);
        for &(n, depth, slot) in &t.frees[f.free_at as usize..f.free_at as usize + f.free_len as usize] {
            free.push((self.value(vm, n), depth, slot));
        }
        let (free_at, free_len) = vm.push_lazy_free(&free);
        let source = self.source_base + f.source;
        let cell = match &f.body {
            None => vm.add_lazy(LazyRec { cell: Value(0), name, source, span: f.span, flags: f.flags, free_at, length: f.length, free_len, ctx: f.ctx, realm: vm.realm as u16 }),
            Some(b) => {
                let mut code = Code::new();
                code.bytecode = b.bytecode.to_vec();
                code.consts = Vec::with_capacity(b.consts.len());
                for &c in b.consts.iter() {
                    let v = self.value(vm, c);
                    code.consts.push(v);
                }
                code.nics = b.nics;
                code.flushable = b.flushable;
                (code.free_at, code.free_len, code.ctx) = (free_at, free_len, f.ctx);
                code.handlers = b.handlers.to_vec();
                (code.nregs, code.nparams, code.flags, code.length) = (b.nregs, b.nparams, f.flags, f.length);
                code.name = name;
                (code.source, code.span) = (source, f.span);
                code.positions = b.positions.to_vec();
                code.fields = self.value(vm, b.fields);
                code.evals = b.evals.clone();
                vm.add_code(Box::new(code))
            }
        };
        self.cells[i as usize] = cell;
        cell
    }
}

/// 取り出したコードを vm に入れて、最上位のコード（Code のセル）を返す。Vm::compile の結果と同じに使える
pub fn import(vm: &mut Vm, t: &Template) -> Value {
    let gc = core::mem::replace(&mut vm.gc_enabled, false);
    let source_base = vm.sources.len() as u32;
    vm.sources.extend(t.sources.iter().cloned());
    let mut im = Import { t, source_base, strs: alloc::vec![Value(0); t.strs.len()], cells: alloc::vec![Value(0); t.funcs.len()] };
    let code = im.func(vm, 0);
    for &(i, text) in t.texts.iter() {
        // 最上位から辿れない関数（取り出しを途中でやめたもの）は作っていない
        if im.cells[i as usize].0 != 0 {
            vm.code_texts.insert(im.cells[i as usize], text);
        }
    }
    vm.gc_enabled = gc;
    code
}
