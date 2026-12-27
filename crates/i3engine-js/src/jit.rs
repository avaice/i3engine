//! バイトコードを 1 命令ずつ x86-64 の機械語にする。
//!
//! 命令の境目での状態はインタプリタと同じ（acc、pc、VM のスタックのレジスタ）で、機械語で扱わない場合は
//! その命令の pc でインタプリタに戻る。インタプリタはその命令を実行してから、続きの機械語に入る。

use crate::codemem::{CodeMemory, Space};
use crate::bytecode::{self, Code, FRESH_LEFT, FRESH_RIGHT, Ic, Op};
use crate::heap::{Heap, Kind, header};
use crate::interp::{Frame, MAX_FRAMES};
use crate::object::ELEM_DICT;
use crate::pile::Pile;
use crate::object::R;
use crate::shape::{self, ObjKind};
use crate::value::Value;
use crate::vm::Vm;
use alloc::sync::Arc;
use alloc::vec::Vec;
use core::mem::offset_of;

/// 呼び出しは 1 回で CALL_WEIGHT、繰り返しは 1 周で 1 を足し、ここまで来たら機械語にする
pub const HOT: u32 = if cfg!(feature = "jit-stress") { 1 } else { 1000 };
pub const CALL_WEIGHT: u32 = 20;
/// 機械語はバイトコードのおよそ何倍か
pub const GROWTH: usize = 20;

/// インタプリタと機械語が受け渡す状態
#[repr(C)]
pub struct Ctx {
    pub vm: *mut Vm,
    pub regs: *mut Value,
    pub ics: *const Ic,
    pub acc: Value,
    pub pc: u32,
    pub this: Value,
    pub env: Value,
    pub func: Value,
    pub ctx_depth: u32,
    /// 例外を投げた
    pub threw: u32,
    pub error: Value,
}

/// どの関数でも同じ機械語。領域の先頭に 1 つだけ置く
pub struct Shared {
    pub space: Arc<Space>,
    /// 領域の先頭からの位置
    common: u32,
    call: u32,
    ret: u32,
    op: u32,
    new_cell: u32,
    helpers: Vec<(usize, u32)>,
}

fn helpers() -> [usize; 11] {
    [
        h_eq as *const () as usize,
        h_get_ic as *const () as usize,
        h_get_index as *const () as usize,
        h_number as *const () as usize,
        h_op as *const () as usize,
        h_return as *const () as usize,
        h_set_ic as *const () as usize,
        h_set_index as *const () as usize,
        h_strict_eq as *const () as usize,
        h_truth as *const () as usize,
        h_typeof as *const () as usize,
    ]
}

/// ラベルの印: 領域の先頭からの位置
const OUTSIDE: u32 = 1 << 31;

impl Shared {
    pub fn new(memory: CodeMemory, heap: &Heap) -> Option<Shared> {
        let space = Space::new(memory)?;
        let starts = heap.starts_ptr();
        let mut j = Jit { a: Asm { buf: Vec::new(), labels: Vec::new(), fixes: Vec::new(), helpers: Vec::new() }, starts, exits: Vec::new(), exit: 0, common: 0, new_cell: 0 };
        // 入口: rdi = Ctx、rsi = 飛び先
        j.a.b(&[0x53, 0x55, 0x41, 0x54, 0x41, 0x55, 0x41, 0x56, 0x41, 0x57, 0x48, 0x83, 0xec, 8]);
        j.a.r(0, true, &[0x8b], CTX, DI);
        j.a.load64(VM, ctx(offset_of!(Ctx, vm)));
        j.a.load64(HEAP, vmf(offset_of!(Vm, heap) + Heap::BASE));
        j.a.load64(REGS, ctx(offset_of!(Ctx, regs)));
        j.a.load64(ICS, ctx(offset_of!(Ctx, ics)));
        j.a.load(ACC, ctx(offset_of!(Ctx, acc)));
        j.a.b(&[0xff, 0xe6]);
        j.common = j.a.label();
        let common = j.common;
        j.a.bind(common);
        j.a.store(ctx(offset_of!(Ctx, pc)), AX);
        j.a.store(ctx(offset_of!(Ctx, acc)), ACC);
        j.a.b(&[0x48, 0x83, 0xc4, 8, 0x41, 0x5f, 0x41, 0x5e, 0x41, 0x5d, 0x41, 0x5c, 0x5d, 0x5b, 0xc3]);
        for f in helpers() {
            let l = j.a.label();
            j.a.bind(l);
            j.a.r(0, true, &[0x8b], DI, CTX);
            j.a.b(&[0x48, 0xb8]);
            j.a.b(&(f as u64).to_le_bytes());
            j.a.b(&[0xff, 0xe0]);
            j.a.helpers.push((f, l));
        }
        j.new_cell = j.a.label();
        let new_cell = j.new_cell;
        j.a.bind(new_cell);
        // スタックを 16 の倍数に合わせる
        j.a.b(&[0x48, 0x83, 0xec, 8]);
        j.cell_stub();
        j.a.b(&[0x48, 0x83, 0xc4, 8, 0xc3]);
        let (call, ret) = (j.a.label(), j.a.label());
        j.a.bind(call);
        j.call_stub();
        j.a.bind(ret);
        j.return_stub();
        let op = j.a.label();
        j.a.bind(op);
        j.op_stub();
        let [common, call, ret, op, new_cell] = [common, call, ret, op, new_cell].map(|l| j.a.labels[l]);
        let helpers = j.a.helpers.iter().map(|&(f, l)| (f, j.a.labels[l])).collect();
        let at = space.place(j.a.buf.len(), |at| j.a.finish(at))?;
        debug_assert!(at == 0);
        Some(Shared { space, common, call, ret, op, new_cell, helpers })
    }
}

/// 機械語から呼ぶときに見る、Code ごとの情報
#[repr(C)]
#[derive(Clone, Copy)]
pub struct Info {
    /// ほかの関数から呼ぶ入口（0 なら Rust を通る）
    entry: usize,
    nregs: u32,
    nparams: u32,
    /// this を変換する（厳格でない）
    sloppy: u32,
    /// 前の GC の後に呼ばれた
    pub used: u32,
    realm: u32,
    _pad: u32,
}
const INFO_SHIFT: u8 = 5;
const FRAME_SHIFT: u8 = 6;
const _: () = assert!(size_of::<Info>() == 1 << INFO_SHIFT && size_of::<Frame>() == 1 << FRAME_SHIFT);
const NO_INFO: Info = Info { entry: 0, nregs: 0, nparams: 0, sloppy: 0, used: 0, realm: 0, _pad: 0 };

impl Vm {
    /// Code を入れ替えたとき。どの番号でも引けるように、表を伸ばしておく
    pub(crate) fn clear_info(&mut self, i: u32) {
        let n = self.codes.len();
        if self.infos.len() < n {
            let mut v = Vec::with_capacity(n * 2);
            v.extend_from_slice(&self.infos);
            v.resize(n * 2, NO_INFO);
            self.infos = Pile::new(v);
        }
        self.infos[i as usize] = NO_INFO;
    }

    pub(crate) fn set_info(&mut self, i: u32) {
        let c = self.codes[i as usize].as_ref().unwrap();
        let Some(jit) = &c.jit else { return };
        let special = c.flags & (bytecode::GENERATOR | bytecode::ASYNC | bytecode::CLASS_CTOR) != 0;
        self.infos[i as usize] = Info {
            entry: if special { 0 } else { jit.base + jit.call_entry },
            nregs: c.nregs as u32,
            nparams: c.nparams as u32,
            sloppy: (c.flags & (bytecode::STRICT | bytecode::ARROW) == 0) as u32,
            used: 1,
            realm: c.realm as u32,
            _pad: 0,
        };
    }
}

pub struct Native {
    space: Arc<Space>,
    /// 領域の先頭からの位置
    at: u32,
    len: u32,
    base: usize,
    call_entry: usize,
    /// pc から機械語の位置を引く
    entries: Vec<u32>,
    /// バイトコードの写し。機械語にした命令を Op::Native に置き換えてある
    steps: Vec<u8>,
    /// steps を元の命令に戻してある所
    opened: Option<usize>,
}

impl Drop for Native {
    fn drop(&mut self) {
        self.space.remove(self.at, self.len as usize);
    }
}

impl Native {
    pub fn steps(&self) -> *const u8 {
        self.steps.as_ptr()
    }

    /// 機械語で済まない pc の命令を、インタプリタが 1 回だけ実行できるようにする
    pub fn step(&mut self, pc: usize, op: u8) {
        if let Some(at) = self.opened.take() {
            self.steps[at] = Op::Native as u8;
        }
        if self.steps[pc] == Op::Native as u8 {
            self.steps[pc] = op;
            self.opened = Some(pc);
        }
    }

    #[inline(always)]
    fn at(&self, pc: u32) -> *const u8 {
        (self.base + unsafe { *self.entries.get_unchecked(pc as usize) } as usize) as *const u8
    }
}

#[inline(always)]
pub fn enter(cx: &mut Ctx, code: &Code, pc: usize) {
    let n = code.jit.as_ref().unwrap();
    unsafe {
        let f: extern "sysv64" fn(*mut Ctx, *const u8) = core::mem::transmute(n.space.base);
        f(cx, n.at(pc as u32));
    }
}

// ---- 機械語から呼ぶ関数 ----

extern "sysv64" fn h_number(cx: &mut Ctx, x: f64) -> u32 {
    unsafe { &mut *cx.vm }.new_number(x).0
}

/// 機械語に返す値。0 は「ここでは読めない」なので、値の 0 は別の印にする
fn found(v: Value) -> u32 {
    if v == Value::smi(0) { u32::MAX } else { v.0 }
}

extern "sysv64" fn h_get_ic(cx: &mut Ctx, obj: Value, ic: u32, key: Value) -> u32 {
    let vm = unsafe { &mut *cx.vm };
    let slot = unsafe { &mut *(cx.ics as *mut Ic).add(ic as usize) };
    if !vm.heap.is_object(obj) {
        if !vm.is_string(obj) {
            return 0;
        }
        if key == vm.atoms.length {
            return found(Value::smi(vm.str_len(obj) as i32));
        }
        return vm.ic_string_method(slot).map_or(0, found);
    }
    let h = vm.heap.r32(obj.off());
    if slot.shape == h {
        if let Some(v) = vm.ic_read(obj, slot) {
            return found(v);
        }
    }
    let (k, e) = vm.prop_cache[Vm::prop_slot(h, key)];
    if k == key.0 && e.shape == h {
        if let Some(v) = vm.ic_read(obj, &e) {
            *slot = e;
            return found(v);
        }
    }
    0
}

extern "sysv64" fn h_set_ic(cx: &mut Ctx, obj: Value, ic: u32, v: Value, key: Value) -> u32 {
    let vm = unsafe { &mut *cx.vm };
    if !vm.heap.is_object(obj) {
        return 0;
    }
    let slot = unsafe { &mut *(cx.ics as *mut Ic).add(ic as usize) };
    let h = vm.heap.r32(obj.off());
    if slot.shape == h {
        let e = *slot;
        return vm.ic_write(obj, &e, v) as u32;
    }
    let (k, e) = vm.set_cache[Vm::prop_slot(h, key)];
    if k == key.0 && e.shape == h && vm.ic_write(obj, &e, v) {
        *slot = e;
        return 1;
    }
    0
}

impl Vm {
    /// シンボルか、キーの形になっている文字列
    fn is_named(&self, key: Value) -> bool {
        key.is_ref() && key.off() >= Value::FIXED_END && {
            let k = self.heap.r32(key.off());
            k & 0xff == header(Kind::Symbol, 0) || k & 0xff <= header(Kind::Str2, 0) && k & 0xff >= header(Kind::Str1, 0) && k >> 8 & 3 == crate::string::INTERNED
        }
    }
}

extern "sysv64" fn h_get_index(cx: &mut Ctx, obj: Value, key: Value) -> u32 {
    let vm = unsafe { &mut *cx.vm };
    let v = if vm.is_named(key) && vm.heap.is_object(obj) {
        // 形とキーで引く表
        let h = vm.heap.r32(obj.off());
        let (at, e) = vm.prop_cache[Vm::prop_slot(h, key)];
        if at == key.0 && e.shape == h { vm.ic_read(obj, &e) } else { None }
    } else {
        vm.fast_get_index(obj, key)
    };
    v.map_or(0, found)
}

extern "sysv64" fn h_set_index(cx: &mut Ctx, obj: Value, key: Value, v: Value) -> u32 {
    cx.acc = v;
    let vm = unsafe { &mut *cx.vm };
    if !vm.is_named(key) || !vm.heap.is_object(obj) {
        return vm.fast_set_index(obj, key, v) as u32;
    }
    let h = vm.heap.r32(obj.off());
    let (at, e) = vm.set_cache[Vm::prop_slot(h, key)];
    (at == key.0 && e.shape == h && vm.ic_write(obj, &e, v)) as u32
}

extern "sysv64" fn h_strict_eq(cx: &mut Ctx, a: Value, b: Value) -> u32 {
    cx.acc = b;
    unsafe { &mut *cx.vm }.strict_eq(a, b) as u32
}

/// 変換のいらない ==。1 なら等しい、0 なら等しくない、2 ならここでは決められない
extern "sysv64" fn h_eq(cx: &mut Ctx, a: Value, b: Value) -> u32 {
    let vm = unsafe { &mut *cx.vm };
    let group = |k: Kind| match k {
        Kind::Str1 | Kind::Str2 | Kind::Cons => 1,
        Kind::Number => 2,
        _ => 0,
    };
    // 真偽値は数にして比べる
    let bit = |v: Value| if v == Value::TRUE || v == Value::FALSE { Value::smi((v == Value::TRUE) as i32) } else { v };
    let (a, acc) = (bit(a), b);
    let b = bit(b);
    let (x, y) = (group(vm.kind_of(a)), group(vm.kind_of(b)));
    if x == 0 || x != y {
        return 2;
    }
    cx.acc = acc;
    vm.strict_eq(a, b) as u32
}

extern "sysv64" fn h_typeof(cx: &mut Ctx, v: Value) -> u32 {
    unsafe { &mut *cx.vm }.typeof_(v).0
}

fn load(cx: &mut Ctx, vm: &mut Vm) -> *const u8 {
    let f = vm.frames.last().unwrap();
    cx.regs = unsafe { vm.stack.as_mut_ptr().add(f.base as usize) };
    cx.this = f.this;
    cx.env = f.env;
    cx.func = f.func;
    cx.ctx_depth = f.ctx_depth as u32;
    let pc = f.pc;
    let c = vm.code(f.code);
    cx.ics = c.ics.as_ptr();
    c.jit.as_ref().unwrap().at(pc)
}

// 機械語を動かしている間、今の Realm は、いちばん上のフレームのコードのもの。別の Realm との行き来はインタプリタに任せる

/// 続けて積めるか。だめならインタプリタに任せる
fn can_push(vm: &Vm, c: &Code, n: usize) -> bool {
    c.realm as u32 == vm.realm
        && !vm.aborting
        && vm.pulse > 0
        && vm.frames.len() < crate::interp::MAX_FRAMES
        && c.jit.is_some()
        && vm.stack.len() + c.nregs as usize + n <= vm.stack.capacity()
}

fn save_caller(cx: &Ctx, vm: &mut Vm, pc: u32) {
    let f = vm.frames.last_mut().unwrap();
    f.pc = pc;
    f.env = cx.env;
    f.ctx_depth = cx.ctx_depth as u16;
    f.this = cx.this;
}

/// 機械語で済まない場合の命令。false なら、インタプリタが cx.pc から続ける
extern "sysv64" fn h_op(cx: &mut Ctx, pc: u32) -> bool {
    let vm = unsafe { &mut *cx.vm };
    let code: *mut Code = vm.code_mut(vm.frames.last().unwrap().code);
    let c = unsafe { &*code };
    let bc = unsafe { c.bytecode.as_ptr().add(pc as usize) };
    let op = Op::from(unsafe { *bc });
    let next = pc + op.size() as u32;
    cx.pc = next;
    if cx.threw != 0 {
        return false;
    }
    save_caller(cx, vm, next);
    match slow(cx, vm, op, unsafe { bc.add(1) }, code, pc) {
        Ok(true) => true,
        Ok(false) => {
            cx.pc = pc;
            false
        }
        Err(e) => {
            cx.threw = 1;
            cx.error = e;
            false
        }
    }
}

fn handled(op: Op) -> bool {
    matches!(
        op,
        Op::PushCtx | Op::PopCtx | Op::CreateMappedArguments | Op::CreateArguments | Op::CreateObject | Op::CreateArray | Op::CreateClosure
            | Op::ArrayPush | Op::ArrayPushHole | Op::ToKeyOf | Op::ToKey | Op::ToNumeric | Op::InstanceOf | Op::Add | Op::Sub | Op::Mul
            | Op::Div | Op::Mod | Op::Exp | Op::BitAnd | Op::BitOr | Op::BitXor | Op::Shl | Op::Shr | Op::UShr | Op::Eq | Op::NotEq
            | Op::Lt | Op::Le | Op::Gt | Op::Ge | Op::GetNamed | Op::GetNamedAcc | Op::SetNamed | Op::DefineNamed | Op::GetKeyed
            | Op::SetKeyed | Op::LdaGlobal | Op::Call | Op::ForInPrepare | Op::ForInNext | Op::ToStringOp
    )
}

fn slow(cx: &mut Ctx, vm: &mut Vm, op: Op, args: *const u8, code: *mut Code, pc: u32) -> R<bool> {
    let c = unsafe { &*code };
    let r16 = |i: usize| unsafe { (args.add(i) as *const u16).read_unaligned() };
    let r32 = |i: usize| unsafe { (args.add(i) as *const u32).read_unaligned() };
    let regs = cx.regs;
    let reg = |i: usize| unsafe { *regs.add(r16(i) as usize) };
    let acc = cx.acc;
    cx.acc = match op {
        Op::PushCtx => {
            let n = r16(0) as u32;
            let e = vm.alloc(8 + 4 * (n as usize + 1), header(Kind::Context, 0));
            vm.heap.w32(e.off() + 4, n + 1);
            vm.array_set(e, 0, cx.env);
            for i in 1..=n {
                vm.array_set(e, i, Value::UNDEFINED);
            }
            cx.env = e;
            cx.ctx_depth += 1;
            acc
        }
        Op::PopCtx => {
            cx.env = vm.array_get(cx.env, 0);
            cx.ctx_depth -= 1;
            acc
        }
        Op::CreateArguments | Op::CreateMappedArguments => {
            let f = *vm.frames.last().unwrap();
            let args = vm.frame_args(&f);
            if op == Op::CreateArguments {
                crate::builtins::function::create_arguments(vm, &args, cx.func)
            } else {
                let slots = vm.array_values(c.consts[r32(0) as usize]);
                vm.create_mapped_arguments(&args, cx.func, cx.env, &slots)
            }
        }
        Op::CreateObject => {
            let n = r16(0) as u32;
            if n <= shape::INLINE_MIN { vm.new_plain() } else { vm.new_plain_with(vm.intr.object_proto, shape::inline_for(n)) }
        }
        Op::CreateArray => {
            let a = vm.new_array(r16(0) as u32);
            vm.set_fixed(a, 0, Value::smi(0));
            a
        }
        Op::CreateClosure => {
            let f = c.consts[r32(0) as usize];
            let home = if vm.code_flags(f) & bytecode::ARROW != 0 && cx.func.0 != 0 { vm.fixed(cx.func, 2) } else { Value::UNDEFINED };
            vm.new_closure(f, cx.env, home)
        }
        Op::ArrayPush | Op::ArrayPushHole => {
            vm.array_push(reg(0), if op == Op::ArrayPush { acc } else { Value::HOLE });
            acc
        }
        Op::ToKeyOf => {
            if reg(0).is_nullish() {
                return Ok(false);
            }
            if acc.is_smi() && acc.as_smi() >= 0 { acc } else { vm.to_key(acc)? }
        }
        Op::ToKey => vm.to_key(acc)?,
        Op::ToNumeric => vm.to_numeric(acc)?,
        Op::InstanceOf => Value::bool(vm.instance_of(reg(0), acc)?),
        Op::Add => vm.add(reg(0), acc)?,
        Op::Sub | Op::Mul | Op::Div | Op::Mod | Op::Exp | Op::BitAnd | Op::BitOr | Op::BitXor | Op::Shl | Op::Shr | Op::UShr => {
            let x = vm.to_numeric(reg(0))?;
            cx.error = x;
            let y = vm.to_numeric(acc)?;
            vm.arith(op, x, y)?
        }
        Op::Eq | Op::NotEq => Value::bool(vm.loose_eq(reg(0), acc)? == (op == Op::Eq)),
        Op::Lt => Value::bool(vm.less_than(reg(0), acc, true)?.unwrap_or(false)),
        Op::Le => Value::bool(vm.less_than(acc, reg(0), false)?.map(|b| !b).unwrap_or(false)),
        Op::Gt => Value::bool(vm.less_than(acc, reg(0), false)?.unwrap_or(false)),
        Op::Ge => Value::bool(vm.less_than(reg(0), acc, true)?.map(|b| !b).unwrap_or(false)),
        Op::ForInPrepare => {
            vm.for_in_prepare(acc, unsafe { regs.add(r16(0) as usize) })?;
            acc
        }
        // 終わりは HOLE
        Op::ForInNext => vm.for_in_next(unsafe { regs.add(r16(0) as usize) })?.unwrap_or(Value::HOLE),
        Op::ToStringOp => vm.to_string(acc)?,
        Op::GetNamed => vm.get_named_slow(reg(0), c.consts[r32(2) as usize], r32(6), code)?,
        Op::GetNamedAcc => vm.get_named_slow(acc, c.consts[r32(0) as usize], r32(4), code)?,
        Op::SetNamed => {
            vm.set_named_slow(reg(0), c.consts[r32(2) as usize], acc, r32(6), code, c.flags & bytecode::STRICT != 0)?;
            acc
        }
        Op::DefineNamed => {
            vm.define_named_slow(reg(0), c.consts[r32(2) as usize], acc, r32(6), code)?;
            acc
        }
        Op::GetKeyed => {
            if reg(0).is_nullish() {
                return Ok(false);
            }
            let key = vm.to_key(acc)?;
            vm.get_by_key(reg(0), key)?
        }
        Op::SetKeyed => {
            if reg(0).is_nullish() {
                return Ok(false);
            }
            let key = vm.to_key(reg(2))?;
            vm.set_by_key(reg(0), key, acc, c.flags & bytecode::STRICT != 0)?;
            acc
        }
        Op::LdaGlobal => match vm.global_get(c.consts[r32(0) as usize], r32(4), code)? {
            Some(v) => v,
            None => return Err(vm.not_defined(c.consts[r32(0) as usize])),
        },
        Op::Call => {
            let (mut f, mut this, mut first, mut n) = (reg(0), reg(2), r16(4) as usize, r16(6) as usize);
            if f == vm.intr.call_fn && n > 0 && vm.is_callable(this) {
                (f, this, first, n) = (this, unsafe { *regs.add(first) }, first + 1, n - 1);
            }
            if vm.heap.is_object(f) && vm.obj_kind(f) == ObjKind::Function || n > 8 {
                return Ok(false);
            }
            let mut buf = [Value::UNDEFINED; 8];
            for (i, b) in buf[..n].iter_mut().enumerate() {
                *b = unsafe { *regs.add(first + i) };
            }
            if vm.heap.is_object(f) && vm.obj_kind(f) == ObjKind::Native && !vm.multi_realm {
                vm.call_native(f, this, &buf[..n])?
            } else {
                vm.call_value(f, this, &buf[..n], pc as usize, code)?
            }
        }
        _ => return Ok(false),
    };
    Ok(true)
}

extern "sysv64" fn h_truth(cx: &mut Ctx, v: Value) -> u32 {
    unsafe { &mut *cx.vm }.to_boolean(v) as u32
}

/// 積んだフレームの機械語の位置。インタプリタに任せるなら null
extern "sysv64" fn h_call(cx: &mut Ctx, args: *const u8, next: u32, ret: usize) -> *const u8 {
    let vm = unsafe { &mut *cx.vm };
    let reg = |i: usize| unsafe { *cx.regs.add((args.add(i) as *const u16).read_unaligned() as usize) };
    let num = |i: usize| unsafe { (args.add(i) as *const u16).read_unaligned() as usize };
    let (mut callee, mut this, first, n) = (reg(0), reg(2), num(4), num(6));
    let mut args = unsafe { core::slice::from_raw_parts(cx.regs.add(first), n) };
    let list;
    if !vm.heap.is_object(callee) {
        return core::ptr::null();
    }
    // f.call(...) と f.apply(...) は、f のフレームを積む
    if vm.obj_kind(callee) == ObjKind::Native && !args.is_empty() {
        if callee == vm.intr.call_fn {
            (callee, this, args) = (this, args[0], &args[1..]);
        } else if callee == vm.intr.apply_fn && n == 2 && vm.heap.is_object(args[1]) {
            let Some(l) = vm.simple_list(args[1]) else { return core::ptr::null() };
            list = l;
            (callee, this, args) = (this, args[0], &list);
        }
    }
    if vm.heap.is_object(callee) && vm.obj_kind(callee) == ObjKind::Native && args.len() <= 8 {
        let mut buf = [Value::UNDEFINED; 8];
        buf[..args.len()].copy_from_slice(args);
        let n = args.len();
        save_caller(cx, vm, next);
        let r = if vm.multi_realm { vm.call(callee, this, &buf[..n]) } else { vm.call_native(callee, this, &buf[..n]) };
        return match r {
            Ok(v) => {
                cx.acc = v;
                ret as *const u8
            }
            Err(e) => {
                cx.threw = 1;
                cx.error = e;
                core::ptr::null()
            }
        };
    }
    if !vm.heap.is_object(callee) || vm.obj_kind(callee) != ObjKind::Function {
        return core::ptr::null();
    }
    let n = args.len();
    let cell = vm.fixed(callee, 0);
    if vm.is_lazy(cell) {
        return core::ptr::null();
    }
    let c = vm.code(cell);
    if c.flags & (bytecode::GENERATOR | bytecode::ASYNC | bytecode::CLASS_CTOR) != 0
        || !can_push(vm, c, n)
        || c.flags & (bytecode::STRICT | bytecode::ARROW) == 0 && !this.is_nullish() && !vm.heap.is_object(this)
    {
        return core::ptr::null();
    }
    save_caller(cx, vm, next);
    let _ = vm.push_frame(callee, cell, this, args, Value::UNDEFINED, false, false);
    vm.frames.last_mut().unwrap().ret = ret;
    cx.acc = Value::UNDEFINED;
    load(cx, vm)
}

extern "sysv64" fn h_new(cx: &mut Ctx, args: *const u8, next: u32, ret: usize) -> *const u8 {
    let vm = unsafe { &mut *cx.vm };
    let num = |i: usize| unsafe { (args.add(i) as *const u16).read_unaligned() as usize };
    let (callee, first, n) = (unsafe { *cx.regs.add(num(0)) }, num(2), num(4));
    if !vm.is_constructor(callee) || vm.obj_kind(callee) != ObjKind::Function {
        return core::ptr::null();
    }
    let cell = vm.fixed(callee, 0);
    if vm.is_lazy(cell) {
        return core::ptr::null();
    }
    let c = vm.code(cell);
    let s = c.this_shape;
    if c.flags & bytecode::DERIVED != 0
        || c.flags & bytecode::CLASS_CTOR != 0 && vm.fixed(callee, 3).0 != 0
        || !can_push(vm, c, n)
        || s.func_shape != vm.heap.r32(callee.off())
        || vm.heap.rv(callee.off() + s.off) != s.proto
    {
        return core::ptr::null();
    }
    let learned = c.this_props != 0;
    save_caller(cx, vm, next);
    let this = vm.new_object(s.shape);
    let args = unsafe { core::slice::from_raw_parts(cx.regs.add(first), n) };
    let _ = vm.push_frame(callee, cell, this, args, callee, true, false);
    if learned {
        vm.frames.last_mut().unwrap().ret = ret;
    }
    cx.acc = Value::UNDEFINED;
    load(cx, vm)
}

extern "sysv64" fn h_return(cx: &mut Ctx, v: Value) -> *const u8 {
    let vm = unsafe { &mut *cx.vm };
    let n = vm.frames.len();
    let f = &vm.frames[n - 1];
    if f.boundary || vm.code(vm.frames[n - 2].code).realm as u32 != vm.realm {
        return core::ptr::null();
    }
    let (base, construct) = (f.base as usize, f.construct);
    let mut result = v;
    if construct {
        let c = vm.code(f.code);
        if c.this_props == 0 {
            return core::ptr::null();
        }
        if !vm.heap.is_object(v) {
            result = cx.this;
            if c.flags & bytecode::DERIVED != 0 || result == Value::HOLE {
                return core::ptr::null();
            }
        }
    }
    if vm.code(vm.frames[n - 2].code).jit.is_none() {
        return core::ptr::null();
    }
    vm.stack.truncate(base);
    vm.frames.pop();
    cx.acc = result;
    load(cx, vm)
}

// ---- 機械語を書く ----

const AX: u8 = 0;
const CX: u8 = 1;
const DX: u8 = 2;
const ACC: u8 = 3;
const REGS: u8 = 5;
const SI: u8 = 6;
const DI: u8 = 7;
const R8: u8 = 8;
const R9: u8 = 9;
const R10: u8 = 10;
const R11: u8 = 11;
const HEAP: u8 = 12;
const CTX: u8 = 13;
const ICS: u8 = 14;
const VM: u8 = 15;

// 条件（jcc の下位 4 ビット）
const O: u8 = 0;
const B: u8 = 2;
const AE: u8 = 3;
const E: u8 = 4;
const NE: u8 = 5;
const BE: u8 = 6;
const A: u8 = 7;
const S: u8 = 8;
const NS: u8 = 9;
const P: u8 = 10;
const L: u8 = 12;
const GE: u8 = 13;
const LE: u8 = 14;
const G: u8 = 15;

/// メモリの場所: base + index * 2^scale + disp
#[derive(Clone, Copy)]
struct M(u8, Option<(u8, u8)>, i32);

/// 印つきの値 v が指すセルの off バイト目
fn cell(v: u8, off: u32) -> M {
    M(HEAP, Some((v, 0)), off as i32 - 1)
}
fn reg(r: u32) -> M {
    M(REGS, None, 4 * r as i32)
}
fn vmf(off: usize) -> M {
    M(VM, None, off as i32)
}
fn ctx(off: usize) -> M {
    M(CTX, None, off as i32)
}

type Label = usize;

struct Asm {
    buf: Vec<u8>,
    labels: Vec<u32>,
    fixes: Vec<(usize, Label)>,
    /// Rust の関数と、それを呼ぶ機械語
    helpers: Vec<(usize, Label)>,
}

impl Asm {
    fn label(&mut self) -> Label {
        self.labels.push(u32::MAX);
        self.labels.len() - 1
    }
    fn bind(&mut self, l: Label) {
        self.labels[l] = self.buf.len() as u32;
    }
    /// 領域の先頭から at バイト目に置く機械語を仕上げる
    fn finish(&mut self, at: u32) -> Vec<u8> {
        for (i, l) in core::mem::take(&mut self.fixes) {
            let to = self.labels[l];
            debug_assert!(to != u32::MAX);
            let to = if to & OUTSIDE != 0 { (to & !OUTSIDE) as i32 - at as i32 } else { to as i32 };
            self.buf[i..i + 4].copy_from_slice(&(to - i as i32 - 4).to_le_bytes());
        }
        core::mem::take(&mut self.buf)
    }
    fn b(&mut self, b: &[u8]) {
        self.buf.extend_from_slice(b);
    }
    fn i32(&mut self, v: i32) {
        self.b(&v.to_le_bytes());
    }
    /// レジスタとメモリの命令。op は 0x0F を含めてよい
    fn m(&mut self, pre: u8, w: bool, op: &[u8], r: u8, m: M) {
        if pre != 0 {
            self.b(&[pre]);
        }
        let (x, idx) = m.1.map_or((0, None), |(i, s)| (i >> 3, Some((i & 7, s))));
        let rex = 0x40 | (w as u8) << 3 | (r >> 3) << 2 | x << 1 | m.0 >> 3;
        if rex != 0x40 {
            self.b(&[rex]);
        }
        self.b(op);
        let small = (-128..128).contains(&m.2);
        let md = if small { 0x40 } else { 0x80 };
        match idx {
            Some((i, s)) => self.b(&[md | (r & 7) << 3 | 4, s << 6 | i << 3 | m.0 & 7]),
            None if m.0 & 7 == 4 => self.b(&[md | (r & 7) << 3 | 4, 0x24]),
            None => self.b(&[md | (r & 7) << 3 | m.0 & 7]),
        }
        if small { self.b(&[m.2 as u8]) } else { self.i32(m.2) }
    }
    /// レジスタどうしの命令
    fn r(&mut self, pre: u8, w: bool, op: &[u8], r: u8, rm: u8) {
        if pre != 0 {
            self.b(&[pre]);
        }
        let rex = 0x40 | (w as u8) << 3 | (r >> 3) << 2 | rm >> 3;
        if rex != 0x40 {
            self.b(&[rex]);
        }
        self.b(op);
        self.b(&[0xc0 | (r & 7) << 3 | rm & 7]);
    }
    fn load(&mut self, d: u8, m: M) {
        self.m(0, false, &[0x8b], d, m);
    }
    fn load64(&mut self, d: u8, m: M) {
        self.m(0, true, &[0x8b], d, m);
    }
    fn store(&mut self, m: M, s: u8) {
        self.m(0, false, &[0x89], s, m);
    }
    fn mov(&mut self, d: u8, s: u8) {
        self.r(0, false, &[0x8b], d, s);
    }
    fn imm(&mut self, d: u8, v: u32) {
        if d >= 8 {
            self.b(&[0x41]);
        }
        self.b(&[0xb8 | d & 7]);
        self.i32(v as i32);
    }
    /// 定数。ページが選べる大きい整数は、実行できるページに書かずに at から読む
    fn konst(&mut self, d: u8, at: &Value) {
        if !at.is_smi() || i16::try_from(at.as_smi()).is_ok() {
            return self.imm(d, at.0);
        }
        self.peek(d, (at as *const Value).cast());
    }
    fn peek(&mut self, d: u8, at: *const u8) {
        self.b(&[0x48 | d >> 3, 0xb8 | d & 7]);
        self.b(&(at as u64).to_le_bytes());
        self.load(d, M(d, None, 0));
    }
    /// n: 0 add、1 or、4 and、5 sub、6 xor、7 cmp
    fn alu(&mut self, n: u8, d: u8, s: u8) {
        self.r(0, false, &[n << 3 | 3], d, s);
    }
    fn alu_imm(&mut self, n: u8, d: u8, v: i32) {
        if (-128..128).contains(&v) {
            self.r(0, false, &[0x83], n, d);
            self.b(&[v as u8]);
        } else {
            self.r(0, false, &[0x81], n, d);
            self.i32(v);
        }
    }
    fn cmp_m(&mut self, d: u8, m: M) {
        self.m(0, false, &[0x3b], d, m);
    }
    fn cmp_m_imm(&mut self, m: M, v: u32) {
        self.m(0, false, &[0x81], 7, m);
        self.i32(v as i32);
    }
    fn cmp8_m_imm(&mut self, m: M, v: u8) {
        self.m(0, false, &[0x80], 7, m);
        self.b(&[v]);
    }
    fn test_m_imm(&mut self, m: M, v: u32) {
        self.m(0, false, &[0xf7], 0, m);
        self.i32(v as i32);
    }
    fn test_imm(&mut self, d: u8, v: u32) {
        self.r(0, false, &[0xf7], 0, d);
        self.i32(v as i32);
    }
    fn test1(&mut self, d: u8) {
        // al, cl, dl, bl だけ
        self.b(&[0xf6, 0xc0 | d, 1]);
    }
    /// n: 4 shl、5 shr、7 sar
    fn shift(&mut self, n: u8, d: u8, k: u8) {
        self.r(0, false, &[0xc1], n, d);
        self.b(&[k]);
    }
    /// 64 ビットのシフト
    fn shl64(&mut self, d: u8, k: u8) {
        self.r(0, true, &[0xc1], 4, d);
        self.b(&[k]);
    }
    fn add64(&mut self, d: u8, m: M) {
        self.m(0, true, &[0x03], d, m);
    }
    fn store64(&mut self, m: M, s: u8) {
        self.m(0, true, &[0x89], s, m);
    }
    fn store_imm(&mut self, m: M, v: u32) {
        self.m(0, false, &[0xc7], 0, m);
        self.i32(v as i32);
    }
    /// ラベルの番地
    fn lea(&mut self, d: u8, l: Label) {
        self.b(&[0x48 | (d >> 3) << 2, 0x8d, (d & 7) << 3 | 5]);
        self.fixes.push((self.buf.len(), l));
        self.i32(0);
    }
    fn jmp(&mut self, l: Label) {
        self.b(&[0xe9]);
        self.fixes.push((self.buf.len(), l));
        self.i32(0);
    }
    fn call_label(&mut self, l: Label) {
        self.b(&[0xe8]);
        self.fixes.push((self.buf.len(), l));
        self.i32(0);
    }
    fn jcc(&mut self, c: u8, l: Label) {
        self.b(&[0x0f, 0x80 | c]);
        self.fixes.push((self.buf.len(), l));
        self.i32(0);
    }
    fn call(&mut self, f: usize) {
        if let Some(&(_, l)) = self.helpers.iter().find(|h| h.0 == f) {
            return self.call_label(l);
        }
        // rdi = ctx、rax = 関数
        self.r(0, true, &[0x8b], DI, CTX);
        self.b(&[0x48, 0xb8]);
        self.b(&(f as u64).to_le_bytes());
        self.b(&[0xff, 0xd0]);
    }
}

struct Jit {
    a: Asm,
    /// Heap のセルの先頭の表
    starts: *const u64,
    exits: Vec<(Label, u32)>,
    /// いまの命令の pc で戻る場所
    exit: Label,
    common: Label,
    /// new_cell の本体
    new_cell: Label,
}

impl Jit {
    /// v の数を xmm x に。数でなければ exit へ
    fn num(&mut self, v: u8, x: u8, t: u8, exit: Label) {
        let (r, done) = (self.a.label(), self.a.label());
        self.a.test1(v);
        self.a.jcc(NE, r);
        self.a.mov(t, v);
        self.a.shift(7, t, 1);
        self.a.r(0, false, &[0x0f, 0x57], x, x);
        self.a.r(0xf2, false, &[0x0f, 0x2a], x, t);
        self.a.jmp(done);
        self.a.bind(r);
        self.a.cmp8_m_imm(cell(v, 0), header(Kind::Number, 0) as u8);
        self.a.jcc(NE, exit);
        self.a.m(0xf2, false, &[0x0f, 0x10], x, cell(v, 8));
        self.a.bind(done);
    }

    /// v を ToInt32 して d に（数だけ）
    fn int(&mut self, v: u8, d: u8, exit: Label) {
        let (r, done) = (self.a.label(), self.a.label());
        self.a.test1(v);
        self.a.jcc(NE, r);
        if d != v {
            self.a.mov(d, v);
        }
        self.a.shift(7, d, 1);
        self.a.jmp(done);
        self.a.bind(r);
        self.a.cmp8_m_imm(cell(v, 0), header(Kind::Number, 0) as u8);
        self.a.jcc(NE, exit);
        self.a.m(0xf2, true, &[0x0f, 0x2c], d, cell(v, 8));
        // 表せない値（i64::MIN）なら戻る
        self.a.r(0, true, &[0x83], 7, d);
        self.a.b(&[1]);
        self.a.jcc(O, exit);
        self.a.bind(done);
    }

    /// xmm0 を値にして acc に。fresh の側のセルは使い回す（左は eax、右は acc）
    fn box_num(&mut self, fresh: u32) {
        let (cell_, zero, done) = (self.a.label(), self.a.label(), self.a.label());
        self.a.r(0xf2, false, &[0x0f, 0x2c], CX, 0);
        self.a.r(0, false, &[0x0f, 0x57], 1, 1);
        self.a.r(0xf2, false, &[0x0f, 0x2a], 1, CX);
        self.a.r(0x66, false, &[0x0f, 0x2e], 0, 1);
        self.a.jcc(NE, cell_);
        self.a.jcc(P, cell_);
        self.a.r(0, false, &[0x85], CX, CX);
        self.a.jcc(E, zero);
        self.a.alu(0, CX, CX);
        self.a.jcc(O, cell_);
        self.a.mov(ACC, CX);
        self.a.jmp(done);
        self.a.bind(zero);
        self.a.r(0x66, true, &[0x0f, 0x7e], 0, DX);
        self.a.r(0, true, &[0x85], DX, DX);
        self.a.jcc(NE, cell_);
        self.a.r(0, false, &[0x33], ACC, ACC);
        self.a.jmp(done);
        self.a.bind(cell_);
        for (bit, r) in [(FRESH_LEFT, AX), (FRESH_RIGHT, ACC)] {
            if fresh & bit != 0 {
                let next = self.a.label();
                self.a.test1(r);
                self.a.jcc(E, next);
                self.a.m(0xf2, false, &[0x0f, 0x11], 0, cell(r, 8));
                if r != ACC {
                    self.a.mov(ACC, r);
                }
                self.a.jmp(done);
                self.a.bind(next);
            }
        }
        self.new_cell();
        self.a.bind(done);
    }

    /// xmm0 を新しいセルに
    fn new_cell(&mut self) {
        self.a.call_label(self.new_cell);
    }

    fn cell_stub(&mut self) {
        let (slow, done) = (self.a.label(), self.a.label());
        let heap = |o: usize| vmf(offset_of!(Vm, heap) + o);
        self.a.cmp_m_imm(vmf(offset_of!(Vm, gc_stress)), 0);
        self.a.jcc(NE, slow);
        self.a.load64(DI, heap(Heap::ALLOCATED));
        self.a.m(0, true, &[0x3b], DI, heap(Heap::NEXT_GC));
        self.a.jcc(AE, slow);
        self.a.load64(AX, heap(Heap::CUR));
        self.a.m(0, true, &[0x8d], SI, M(AX, None, 16));
        self.a.m(0, true, &[0x3b], SI, heap(Heap::CUR_END));
        self.a.jcc(A, slow);
        self.a.store64(heap(Heap::CUR), SI);
        self.a.m(0, true, &[0x8d], DI, M(DI, None, 16));
        self.a.store64(heap(Heap::ALLOCATED), DI);
        // starts のビット
        self.a.mov(CX, AX);
        self.a.shift(5, CX, 3);
        self.a.mov(DX, AX);
        self.a.shift(5, DX, 9);
        self.a.imm(DI, 1);
        self.a.r(0, true, &[0xd3], 4, DI);
        self.a.b(&[0x48, 0xbe]);
        self.a.b(&(self.starts as u64).to_le_bytes());
        self.a.m(0, true, &[0x09], DI, M(SI, Some((DX, 3)), 0));
        self.a.store_imm(M(HEAP, Some((AX, 0)), 0), header(Kind::Number, 0));
        self.a.store_imm(M(HEAP, Some((AX, 0)), 4), 0);
        self.a.m(0xf2, false, &[0x0f, 0x11], 0, M(HEAP, Some((AX, 0)), 8));
        self.a.m(0, false, &[0x8d], ACC, M(AX, None, 1));
        self.a.jmp(done);
        self.a.bind(slow);
        self.a.call(h_number as *const () as usize);
        self.a.mov(ACC, AX);
        self.a.bind(done);
    }

    /// ecx の i32 を acc に
    fn box_int(&mut self) {
        let (big, done) = (self.a.label(), self.a.label());
        self.a.mov(DX, CX);
        self.a.alu(0, DX, DX);
        self.a.jcc(O, big);
        self.a.mov(ACC, DX);
        self.a.jmp(done);
        self.a.bind(big);
        self.a.r(0, false, &[0x0f, 0x57], 0, 0);
        self.a.r(0xf2, false, &[0x0f, 0x2a], 0, CX);
        self.new_cell();
        self.a.bind(done);
    }

    fn both_smi(&mut self, other: Label) {
        self.a.mov(CX, AX);
        self.a.alu(1, CX, ACC);
        self.a.test1(CX);
        self.a.jcc(NE, other);
    }

    /// 比較の結果: yes・no のラベルに来る。次が条件分岐ならまとめて飛ぶ
    fn compared(&mut self, yes: Label, no: Label, code: &Code, next: usize) {
        let to = |b: bool| {
            let bc = &code.bytecode;
            let t = |i: usize| u32::from_le_bytes(bc[i..i + 4].try_into().unwrap()) as usize;
            match Op::from(bc[next]) {
                Op::JumpIfFalse => if b { next + 5 } else { t(next + 1) },
                Op::JumpIfTrue => if b { t(next + 1) } else { next + 5 },
                _ => next,
            }
        };
        self.a.bind(yes);
        self.a.imm(ACC, Value::TRUE.0);
        self.a.jmp(to(true));
        self.a.bind(no);
        self.a.imm(ACC, Value::FALSE.0);
        self.a.jmp(to(false));
    }

    fn hole_exit(&mut self, r: u8) {
        self.a.alu_imm(7, r, Value::HOLE.0 as i32);
        let e = self.exit;
        self.a.jcc(E, e);
    }

    fn set_ics(&mut self, code: &Code) {
        self.a.b(&[0x49, 0xbe]);
        self.a.b(&(code.ics.as_ptr() as u64).to_le_bytes());
        self.a.store64(ctx(offset_of!(Ctx, ics)), ICS);
    }

    /// 機械語どうしの呼び出し。
    /// eax 関数、edx this、rsi 引数の先頭、edi 引数の数、ecx 戻る pc、r11 戻る番地、r10 ここで済まないときの番地
    fn call_stub(&mut self) {
        let a = &mut self.a;
        let (slow, ok, global) = (a.label(), a.label(), a.label());
        let stack = |o: usize| vmf(offset_of!(Vm, stack) + o);
        let frames = |o: usize| vmf(offset_of!(Vm, frames) + o);
        let (ptr, len, cap) = (offset_of!(Pile<Value>, ptr), offset_of!(Pile<Value>, len), offset_of!(Pile<Value>, cap));
        let info = |o: usize| M(R8, None, o as i32);
        a.test1(AX);
        a.jcc(E, slow);
        a.load(R8, cell(AX, 0));
        a.test_imm(R8, 1);
        a.jcc(E, slow);
        a.cmp8_m_imm(cell(R8, 24), ObjKind::Function as u8);
        a.jcc(NE, slow);
        a.load(R9, cell(AX, shape::fixed_offset(0)));
        a.load(R8, cell(R9, 4));
        a.r(0, false, &[0x85], R8, R8);
        a.jcc(S, slow);
        a.shl64(R8, INFO_SHIFT);
        a.add64(R8, vmf(offset_of!(Vm, infos) + offset_of!(Pile<Info>, ptr)));
        a.m(0, true, &[0x83], 7, info(offset_of!(Info, entry)));
        a.b(&[0]);
        a.jcc(E, slow);
        a.load(ACC, info(offset_of!(Info, realm)));
        a.cmp_m(ACC, vmf(offset_of!(Vm, realm)));
        a.jcc(NE, slow);
        a.cmp_m_imm(vmf(offset_of!(Vm, pulse)), 0);
        a.jcc(LE, slow);
        a.cmp_m(DI, info(offset_of!(Info, nparams)));
        a.jcc(A, slow);
        a.cmp_m_imm(info(offset_of!(Info, sloppy)), 0);
        a.jcc(E, ok);
        for v in [Value::UNDEFINED, Value::NULL] {
            a.alu_imm(7, DX, v.0 as i32);
            a.jcc(E, global);
        }
        a.test1(DX);
        a.jcc(E, slow);
        a.load(ACC, cell(DX, 0));
        a.test1(ACC);
        a.jcc(E, slow);
        a.jmp(ok);
        a.bind(global);
        a.load(DX, vmf(offset_of!(Vm, intr) + offset_of!(crate::vm::Intrinsics, global_this)));
        a.bind(ok);
        // 書くときに 4 個ずつ書くので、その分の余裕も見る
        a.load(ACC, info(offset_of!(Info, nregs)));
        a.add64(ACC, stack(len));
        a.r(0, true, &[0x83], 0, ACC);
        a.b(&[4]);
        a.m(0, true, &[0x3b], ACC, stack(cap));
        a.jcc(A, slow);
        a.load64(ACC, frames(len));
        a.alu_imm(7, ACC, MAX_FRAMES as i32);
        a.jcc(AE, slow);

        a.m(0, false, &[0x83], 5, vmf(offset_of!(Vm, pulse)));
        a.b(&[1]);
        a.m(0, true, &[0xff], 0, frames(len));
        a.shl64(ACC, FRAME_SHIFT);
        a.add64(ACC, frames(ptr));
        // 呼ぶ側
        let caller = |o: usize| M(ACC, None, o as i32 - (1 << FRAME_SHIFT));
        a.store(caller(offset_of!(Frame, pc)), CX);
        a.load(CX, ctx(offset_of!(Ctx, env)));
        a.store(caller(offset_of!(Frame, env)), CX);
        a.load(CX, ctx(offset_of!(Ctx, ctx_depth)));
        a.m(0x66, false, &[0x89], CX, caller(offset_of!(Frame, ctx_depth)));
        // 呼ばれる側
        let f = |o: usize| M(ACC, None, o as i32);
        a.store(f(offset_of!(Frame, code)), R9);
        a.store(f(offset_of!(Frame, func)), AX);
        a.store(ctx(offset_of!(Ctx, func)), AX);
        a.store(f(offset_of!(Frame, argc)), DI);
        a.store(f(offset_of!(Frame, this)), DX);
        a.store(ctx(offset_of!(Ctx, this)), DX);
        a.load(CX, cell(AX, shape::fixed_offset(1)));
        a.store(f(offset_of!(Frame, env)), CX);
        a.store(ctx(offset_of!(Ctx, env)), CX);
        a.r(0, false, &[0x33], CX, CX);
        a.store(f(offset_of!(Frame, pc)), CX);
        a.store(f(offset_of!(Frame, genr)), CX);
        a.m(0x66, false, &[0x89], CX, f(offset_of!(Frame, ctx_depth)));
        a.m(0x66, false, &[0x89], CX, f(offset_of!(Frame, construct)));
        a.m(0, false, &[0x88], CX, f(offset_of!(Frame, resume_mode)));
        a.store(ctx(offset_of!(Ctx, ctx_depth)), CX);
        a.load(CX, vmf(offset_of!(Vm, realm)));
        a.m(0x66, false, &[0x89], CX, f(offset_of!(Frame, caller_realm)));
        a.store64(f(offset_of!(Frame, ret)), R11);
        a.imm(CX, 1);
        a.store(info(offset_of!(Info, used)), CX);
        a.imm(CX, Value::UNDEFINED.0);
        a.store(f(offset_of!(Frame, new_target)), CX);
        a.store(f(offset_of!(Frame, acc)), CX);
        a.load64(AX, stack(len));
        a.store(f(offset_of!(Frame, base)), AX);
        // レジスタ: 引数を写し、残りを undefined に
        a.load64(REGS, stack(ptr));
        a.m(0, true, &[0x8d], REGS, M(REGS, Some((AX, 2)), 0));
        a.store64(ctx(offset_of!(Ctx, regs)), REGS);
        a.load(R9, info(offset_of!(Info, nregs)));
        a.r(0, true, &[0x03], AX, R9);
        a.store64(stack(len), AX);
        let (copy, copied, fill, filled) = (a.label(), a.label(), a.label(), a.label());
        a.r(0, false, &[0x33], AX, AX);
        a.r(0, false, &[0x85], DI, DI);
        a.jcc(E, copied);
        a.bind(copy);
        a.load(DX, M(SI, Some((AX, 2)), 0));
        a.store(M(REGS, Some((AX, 2)), 0), DX);
        a.alu_imm(0, AX, 1);
        a.alu(7, AX, DI);
        a.jcc(NE, copy);
        a.bind(copied);
        a.r(0x66, false, &[0x0f, 0x6e], 0, CX);
        a.r(0x66, false, &[0x0f, 0x70], 0, 0);
        a.b(&[0]);
        a.bind(fill);
        a.alu(7, AX, R9);
        a.jcc(AE, filled);
        a.m(0, false, &[0x0f, 0x11], 0, M(REGS, Some((AX, 2)), 0));
        a.alu_imm(0, AX, 4);
        a.jmp(fill);
        a.bind(filled);
        a.mov(ACC, CX);
        a.m(0, false, &[0xff], 4, info(offset_of!(Info, entry)));
        a.bind(slow);
        // 途中で使った整数を、GC が見る acc に残さない
        a.imm(ACC, Value::UNDEFINED.0);
        // jmp r10
        a.b(&[0x41, 0xff, 0xe2]);
    }

    /// esi の pc の命令を Rust で実行する。済めば呼んだ所に戻り、そうでなければインタプリタに戻る
    fn op_stub(&mut self) {
        let (ok, common) = (self.a.label(), self.common);
        // スタックを 16 の倍数に合わせる
        self.a.b(&[0x48, 0x83, 0xec, 8]);
        self.a.store(ctx(offset_of!(Ctx, acc)), ACC);
        self.a.call(h_op as *const () as usize);
        self.a.b(&[0x48, 0x83, 0xc4, 8]);
        self.a.load(ACC, ctx(offset_of!(Ctx, acc)));
        // test al, al
        self.a.b(&[0x84, 0xc0]);
        self.a.jcc(NE, ok);
        self.a.b(&[0x48, 0x83, 0xc4, 8]);
        self.a.load(AX, ctx(offset_of!(Ctx, pc)));
        self.a.jmp(common);
        self.a.bind(ok);
        self.a.b(&[0xc3]);
    }

    /// 機械語どうしの戻り。値は acc
    fn return_stub(&mut self) {
        let (slow, ok, this) = (self.a.label(), self.a.label(), self.a.label());
        let a = &mut self.a;
        let frames = |o: usize| vmf(offset_of!(Vm, frames) + o);
        let (ptr, len) = (offset_of!(Pile<Value>, ptr), offset_of!(Pile<Value>, len));
        a.load64(AX, frames(len));
        a.shl64(AX, FRAME_SHIFT);
        a.add64(AX, frames(ptr));
        let f = |o: usize| M(AX, None, o as i32 - (1 << FRAME_SHIFT));
        let g = |o: usize| M(AX, None, o as i32 - (2 << FRAME_SHIFT));
        a.load64(R11, f(offset_of!(Frame, ret)));
        a.r(0, true, &[0x85], R11, R11);
        a.jcc(E, slow);
        a.m(0, false, &[0x0f, 0xb7], CX, f(offset_of!(Frame, caller_realm)));
        a.cmp_m(CX, vmf(offset_of!(Vm, realm)));
        a.jcc(NE, slow);
        a.cmp8_m_imm(f(offset_of!(Frame, construct)), 0);
        a.jcc(E, ok);
        a.test1(ACC);
        a.jcc(E, this);
        a.load(CX, cell(ACC, 0));
        a.test1(CX);
        a.jcc(NE, ok);
        a.bind(this);
        a.load(ACC, ctx(offset_of!(Ctx, this)));
        a.bind(ok);
        a.m(0, true, &[0xff], 1, frames(len));
        a.load(CX, f(offset_of!(Frame, base)));
        a.store64(vmf(offset_of!(Vm, stack) + len), CX);
        a.load(CX, g(offset_of!(Frame, base)));
        a.load64(REGS, vmf(offset_of!(Vm, stack) + ptr));
        a.m(0, true, &[0x8d], REGS, M(REGS, Some((CX, 2)), 0));
        a.store64(ctx(offset_of!(Ctx, regs)), REGS);
        for (from, to) in [(offset_of!(Frame, this), offset_of!(Ctx, this)), (offset_of!(Frame, env), offset_of!(Ctx, env)), (offset_of!(Frame, func), offset_of!(Ctx, func))] {
            a.load(CX, g(from));
            a.store(ctx(to), CX);
        }
        a.m(0, false, &[0x0f, 0xb7], CX, g(offset_of!(Frame, ctx_depth)));
        a.store(ctx(offset_of!(Ctx, ctx_depth)), CX);
        // jmp r11
        a.b(&[0x41, 0xff, 0xe3]);
        a.bind(slow);
        self.a.mov(SI, ACC);
        self.a.call(h_return as *const () as usize);
        self.a.r(0, true, &[0x85], AX, AX);
        let go = self.a.label();
        self.a.jcc(NE, go);
        // ecx は戻る命令の pc
        self.a.load(AX, ctx(offset_of!(Ctx, pc)));
        let common = self.common;
        self.a.jmp(common);
        self.a.bind(go);
        self.jump_loaded();
    }

    fn jump_loaded(&mut self) {
        self.a.load64(REGS, ctx(offset_of!(Ctx, regs)));
        self.a.load64(ICS, ctx(offset_of!(Ctx, ics)));
        self.a.load(ACC, ctx(offset_of!(Ctx, acc)));
        self.a.b(&[0xff, 0xe0]);
    }

    /// 戻り値が 0 なら戻る。そうでなければ、そこへ飛ぶ
    fn go(&mut self) {
        self.a.r(0, true, &[0x85], AX, AX);
        let e = self.exit;
        self.a.jcc(E, e);
        self.jump_loaded();
    }

    /// found() の値を acc に
    fn found(&mut self) {
        self.a.r(0, false, &[0x33], ACC, ACC);
        self.a.alu_imm(7, AX, -1);
        self.a.r(0, false, &[0x0f, 0x45], ACC, AX);
    }

    fn get_named(&mut self, ic: u32, e: &Ic, key: &Value) {
        let (slow, done, store) = (self.a.label(), self.a.label(), self.a.label());
        let icm = |o: usize| M(ICS, None, (ic as usize * size_of::<Ic>() + o) as i32);
        self.a.test1(AX);
        let exit = self.exit;
        self.a.jcc(E, exit);
        self.a.load(CX, cell(AX, 0));
        self.a.cmp_m(CX, icm(offset_of!(Ic, shape)));
        self.a.jcc(NE, slow);
        self.a.cmp8_m_imm(icm(offset_of!(Ic, kind)), e.kind);
        self.a.jcc(NE, slow);
        self.a.load(DX, icm(offset_of!(Ic, off)));
        match e.kind {
            0 => {
                self.a.r(0, true, &[0x03], DX, HEAP);
                self.a.load(CX, M(DX, Some((AX, 0)), -1));
                self.a.alu_imm(7, CX, Value::HOLE.0 as i32);
                self.a.jcc(E, exit);
            }
            1 => {
                self.a.load(CX, cell(AX, 4));
                self.a.r(0, true, &[0x03], CX, HEAP);
                self.a.load(CX, M(CX, Some((DX, 2)), 7));
                self.a.alu_imm(7, CX, Value::HOLE.0 as i32);
                self.a.jcc(E, exit);
            }
            2 => {
                self.a.load(SI, icm(offset_of!(Ic, holder)));
                self.a.load(CX, cell(SI, 0));
                self.a.cmp_m(CX, icm(offset_of!(Ic, holder_shape)));
                self.a.jcc(NE, slow);
                if e.mid != 0 {
                    self.a.load(CX, cell(AX, 0));
                    self.a.load(CX, cell(CX, 4));
                    self.a.load(CX, cell(CX, 0));
                    self.a.cmp_m(CX, icm(offset_of!(Ic, mid)));
                    self.a.jcc(NE, slow);
                } else {
                    self.a.cmp_m_imm(icm(offset_of!(Ic, mid)), 0);
                    self.a.jcc(NE, slow);
                }
                let (out, ok) = (self.a.label(), self.a.label());
                self.a.r(0, false, &[0x85], DX, DX);
                self.a.jcc(S, out);
                self.a.r(0, true, &[0x03], DX, HEAP);
                self.a.load(CX, M(DX, Some((SI, 0)), -1));
                self.a.jmp(ok);
                self.a.bind(out);
                self.a.alu_imm(4, DX, 0x7fff_ffff);
                self.a.load(CX, cell(SI, 4));
                self.a.r(0, true, &[0x03], CX, HEAP);
                self.a.load(CX, M(CX, Some((DX, 2)), 7));
                self.a.bind(ok);
                self.a.alu_imm(7, CX, Value::HOLE.0 as i32);
                self.a.jcc(E, exit);
            }
            7 => self.a.load(CX, cell(AX, shape::fixed_offset(0))),
            9 => {
                // 鎖の長さは形で決まるので、いまの IC と同じ長さのときだけ扱う
                if e.holder != 0 {
                    self.a.load(SI, icm(offset_of!(Ic, holder)));
                    self.a.r(0, false, &[0x85], SI, SI);
                    self.a.jcc(E, slow);
                    self.a.load(CX, cell(SI, 0));
                    self.a.cmp_m(CX, icm(offset_of!(Ic, holder_shape)));
                    self.a.jcc(NE, slow);
                } else {
                    self.a.cmp_m_imm(icm(offset_of!(Ic, holder)), 0);
                    self.a.jcc(NE, slow);
                }
                self.a.cmp_m_imm(icm(offset_of!(Ic, mid)), 0);
                if e.mid != 0 {
                    self.a.jcc(E, slow);
                    self.a.load(CX, cell(AX, 0));
                    self.a.load(CX, cell(CX, 4));
                    self.a.load(CX, cell(CX, 0));
                    self.a.cmp_m(CX, icm(offset_of!(Ic, mid)));
                }
                self.a.jcc(NE, slow);
                self.a.imm(CX, Value::UNDEFINED.0);
            }
            _ => self.a.jmp(slow),
        }
        self.a.bind(store);
        self.a.mov(ACC, CX);
        self.a.jmp(done);
        self.a.bind(slow);
        self.a.mov(SI, AX);
        self.a.imm(DX, ic);
        self.a.konst(CX, key);
        self.a.call(h_get_ic as *const () as usize);
        self.a.r(0, false, &[0x85], AX, AX);
        self.a.jcc(E, exit);
        self.found();
        self.a.bind(done);
    }

    fn set_named(&mut self, ic: u32, e: &Ic, key: &Value, guards: *const u32) {
        let (slow, done) = (self.a.label(), self.a.label());
        let icm = |o: usize| M(ICS, None, (ic as usize * size_of::<Ic>() + o) as i32);
        let exit = self.exit;
        self.a.test1(AX);
        self.a.jcc(E, exit);
        self.a.load(CX, cell(AX, 0));
        self.a.cmp_m(CX, icm(offset_of!(Ic, shape)));
        self.a.jcc(NE, slow);
        self.a.cmp8_m_imm(icm(offset_of!(Ic, kind)), e.kind);
        self.a.jcc(NE, slow);
        self.a.load(DX, icm(offset_of!(Ic, off)));
        match e.kind {
            1 => {
                self.a.load(CX, cell(AX, 4));
                self.a.r(0, true, &[0x03], CX, HEAP);
                self.a.store(M(CX, Some((DX, 2)), 7), ACC);
                self.a.jmp(done);
            }
            0 | 3 => {
                if e.kind == 3 {
                    self.a.load(SI, icm(offset_of!(Ic, holder)));
                    self.a.b(&[0x48, 0xb9]);
                    self.a.b(&(guards as u64).to_le_bytes());
                    self.a.load(SI, M(CX, Some((SI, 2)), 0));
                    self.a.cmp_m(SI, icm(offset_of!(Ic, mid)));
                    self.a.jcc(NE, exit);
                    self.a.load(CX, icm(offset_of!(Ic, holder_shape)));
                    self.a.store(cell(AX, 0), CX);
                }
                self.a.r(0, true, &[0x03], DX, HEAP);
                self.a.store(M(DX, Some((AX, 0)), -1), ACC);
                self.a.jmp(done);
            }
            _ => {}
        }
        self.a.bind(slow);
        self.a.mov(SI, AX);
        self.a.imm(DX, ic);
        self.a.mov(CX, ACC);
        self.a.konst(R8, key);
        self.a.call(h_set_ic as *const () as usize);
        self.a.r(0, false, &[0x85], AX, AX);
        self.a.jcc(E, exit);
        self.a.bind(done);
    }

    /// eax のオブジェクトの要素 edx（Smi のキー）の場所を rsi + 7 に。ecx は今の値
    fn element(&mut self, slow: Label) {
        self.a.test1(AX);
        self.a.jcc(E, slow);
        self.a.test_imm(DX, 0x8000_0001);
        self.a.jcc(NE, slow);
        self.a.load(DI, cell(AX, 0));
        self.a.test_imm(DI, 1);
        self.a.jcc(E, slow);
        self.a.load(SI, cell(AX, 8));
        self.a.r(0, false, &[0x85], SI, SI);
        self.a.jcc(E, slow);
        self.a.r(0, true, &[0x03], SI, HEAP);
        self.a.test_m_imm(M(SI, None, -1), ELEM_DICT << 8);
        self.a.jcc(NE, slow);
        self.a.mov(CX, DX);
        self.a.shift(5, CX, 1);
        self.a.cmp_m(CX, M(SI, None, 3));
        self.a.jcc(AE, slow);
        self.a.m(0, true, &[0x8d], SI, M(SI, Some((DX, 1)), 0));
        self.a.load(CX, M(SI, None, 7));
        self.a.alu_imm(7, CX, Value::HOLE.0 as i32);
        self.a.jcc(E, slow);
    }

    /// 真偽の値に: acc を見て yes・no へ
    fn truth(&mut self, yes: Label, no: Label) {
        let r = self.a.label();
        self.a.alu_imm(7, ACC, Value::TRUE.0 as i32);
        self.a.jcc(E, yes);
        self.a.alu_imm(7, ACC, Value::FALSE.0 as i32);
        self.a.jcc(E, no);
        self.a.test1(ACC);
        self.a.jcc(NE, r);
        self.a.r(0, false, &[0x85], ACC, ACC);
        self.a.jcc(NE, yes);
        self.a.jmp(no);
        self.a.bind(r);
        for v in [Value::UNDEFINED, Value::NULL] {
            self.a.alu_imm(7, ACC, v.0 as i32);
            self.a.jcc(E, no);
        }
        let other = self.a.label();
        self.a.load(CX, cell(ACC, 0));
        self.a.test1(CX);
        self.a.jcc(E, other);
        self.a.test_m_imm(cell(CX, 0), shape::HTMLDDA << 8);
        self.a.jcc(E, yes);
        self.a.jmp(no);
        self.a.bind(other);
        self.a.mov(SI, ACC);
        self.a.call(h_truth as *const () as usize);
        self.a.r(0, false, &[0x85], AX, AX);
        self.a.jcc(NE, yes);
        self.a.jmp(no);
    }
}

fn wide(op: Op) -> bool {
    matches!(op, Op::BitAnd | Op::BitOr | Op::BitXor)
}

impl Vm {
    /// 読んでも副作用のない配列か arguments なら、その中身
    fn simple_list(&mut self, o: Value) -> Option<Vec<Value>> {
        if self.is_array(o) {
            return self.has_plain_elements(o).then(|| self.array_values(o));
        }
        if self.obj_kind(o) != ObjKind::Arguments {
            return None;
        }
        let key = self.atoms.length;
        let (loc, attrs) = self.find_own(o, key)?;
        let len = if attrs & shape::ACCESSOR == 0 { self.read_loc(o, key, loc) } else { return None };
        let e = self.elems(o);
        if len == Value::smi(0) {
            return Some(Vec::new());
        }
        if !len.is_smi() || len.as_smi() < 0 || e.0 == 0 || self.heap.flags(e) & ELEM_DICT != 0 || self.array_len(e) < len.as_smi() as u32 {
            return None;
        }
        let list: Vec<Value> = (0..len.as_smi() as u32).map(|i| self.array_get(e, i)).collect();
        (!list.contains(&Value::HOLE)).then_some(list)
    }
}

pub fn compile(vm: &Vm, code: &Code) -> Option<Native> {
    let bc = &code.bytecode;
    if code.ics.is_empty() && code.nics != 0 || bc.len() > 60000 {
        return None;
    }
    let shared = vm.jit.as_ref()?;
    let mut j = Jit { a: Asm { buf: Vec::with_capacity(bc.len() * 24), labels: alloc::vec![u32::MAX; bc.len() + 1], fixes: Vec::new(), helpers: Vec::new() }, starts: vm.heap.starts_ptr(), exits: Vec::new(), exit: 0, common: 0, new_cell: 0 };
    let mut entries = alloc::vec![0; bc.len() + 1];
    let mut steps = bc.to_vec();
    let mut outside = |at: u32| {
        j.a.labels.push(OUTSIDE | at);
        j.a.labels.len() - 1
    };
    let [common, call, ret, op_stub, new_cell] = [shared.common, shared.call, shared.ret, shared.op, shared.new_cell].map(&mut outside);
    let helpers = shared.helpers.iter().map(|&(f, at)| (f, outside(at))).collect();
    j.new_cell = new_cell;
    j.a.helpers = helpers;
    j.common = common;
    let call_entry = j.a.buf.len();
    j.set_ics(code);
    j.a.jmp(0);

    let r16 = |i: usize| u16::from_le_bytes(bc[i..i + 2].try_into().unwrap()) as u32;
    let r32 = |i: usize| u32::from_le_bytes(bc[i..i + 4].try_into().unwrap());
    let mut pc = 0;
    while pc < bc.len() {
        let op = Op::from(bc[pc]);
        let at = pc + 1;
        let next = pc + op.size();
        j.a.bind(pc);
        entries[pc] = j.a.buf.len() as u32;
        steps[pc] = Op::Native as u8;
        j.exit = j.a.label();
        let exit = j.exit;
        j.exits.push((exit, pc as u32));
        let konst = match op {
            Op::LdaUndefined => Some(Value::UNDEFINED),
            Op::LdaNull => Some(Value::NULL),
            Op::LdaTrue => Some(Value::TRUE),
            Op::LdaFalse => Some(Value::FALSE),
            Op::LdaHole => Some(Value::HOLE),
            Op::LdaZero => Some(Value::smi(0)),
            Op::LdaSmi => Value::try_smi(r32(at) as i32 as i64),
            _ => None,
        };
        match op {
            Op::LdaConst => j.a.konst(ACC, &code.consts[r32(at) as usize]),
            Op::LdaSmi if konst.is_some_and(|v| i16::try_from(v.as_smi()).is_err()) => {
                j.a.peek(ACC, unsafe { bc.as_ptr().add(at) });
                j.a.alu(0, ACC, ACC);
            }
            _ if konst.is_some() => j.a.imm(ACC, konst.unwrap().0),
            Op::Ldar => j.a.load(ACC, reg(r16(at))),
            Op::Star => j.a.store(reg(r16(at)), ACC),
            Op::Mov => {
                j.a.load(AX, reg(r16(at)));
                j.a.store(reg(r16(at + 2)), AX);
            }
            Op::LdaThis => {
                j.a.load(AX, ctx(offset_of!(Ctx, this)));
                j.hole_exit(AX);
                j.a.mov(ACC, AX);
            }
            Op::LdaFunction => j.a.load(ACC, ctx(offset_of!(Ctx, func))),
            Op::LdaGlobal | Op::StaGlobal => {
                let write = op == Op::StaGlobal;
                let ic = r32(at + 4) as usize;
                let icm = |o: usize| M(ICS, None, (ic * size_of::<Ic>() + o) as i32);
                j.a.load(AX, vmf(offset_of!(Vm, global)));
                j.a.cmp_m(AX, icm(offset_of!(Ic, shape)));
                j.a.jcc(NE, exit);
                let kind = code.ics[ic].kind;
                j.a.cmp8_m_imm(icm(offset_of!(Ic, kind)), kind);
                j.a.jcc(NE, exit);
                j.a.load(DX, icm(offset_of!(Ic, off)));
                let m = match kind {
                    4 => {
                        j.a.load(AX, vmf(offset_of!(Vm, global_lex_values)));
                        j.a.r(0, true, &[0x03], AX, HEAP);
                        M(AX, Some((DX, 2)), 7)
                    }
                    5 => {
                        j.a.load(AX, cell(AX, 4));
                        j.a.cmp_m(AX, icm(offset_of!(Ic, holder)));
                        j.a.jcc(NE, exit);
                        j.a.r(0, true, &[0x03], AX, HEAP);
                        j.a.r(0, true, &[0x03], AX, DX);
                        j.a.cmp_m_imm(M(AX, None, -1), code.consts[r32(at) as usize].0);
                        j.a.jcc(NE, exit);
                        j.a.test_m_imm(M(AX, None, 7), shape::ACCESSOR << 1);
                        j.a.jcc(NE, exit);
                        if write {
                            j.a.test_m_imm(M(AX, None, 7), shape::WRITABLE << 1);
                            j.a.jcc(E, exit);
                        }
                        M(AX, None, 3)
                    }
                    _ => {
                        j.a.jmp(exit);
                        M(AX, None, 0)
                    }
                };
                j.a.load(CX, m);
                j.hole_exit(CX);
                if write { j.a.store(m, ACC) } else { j.a.mov(ACC, CX) }
            }
            Op::LdaCtx | Op::LdaCtxChecked | Op::StaCtx | Op::StaCtxChecked => {
                let (depth, slot) = (r16(at), r16(at + 2));
                j.a.load(AX, ctx(offset_of!(Ctx, env)));
                for _ in 0..depth {
                    j.a.load(AX, cell(AX, 8));
                }
                let m = cell(AX, 8 + 4 * (slot + 1));
                match op {
                    Op::LdaCtx => j.a.load(ACC, m),
                    Op::LdaCtxChecked => {
                        j.a.load(CX, m);
                        j.hole_exit(CX);
                        j.a.mov(ACC, CX);
                    }
                    Op::StaCtx => j.a.store(m, ACC),
                    _ => {
                        j.a.cmp_m_imm(m, Value::HOLE.0);
                        j.a.jcc(E, exit);
                        j.a.store(m, ACC);
                    }
                }
            }
            Op::ThrowIfHole => {
                j.a.cmp_m_imm(reg(r16(at)), Value::HOLE.0);
                j.a.jcc(E, exit);
            }
            Op::GetNamed => {
                j.a.load(AX, reg(r16(at)));
                let ic = r32(at + 6);
                j.get_named(ic, code.ic(ic), &code.consts[r32(at + 2) as usize]);
            }
            Op::GetNamedAcc => {
                j.a.mov(AX, ACC);
                let ic = r32(at + 4);
                j.get_named(ic, code.ic(ic), &code.consts[r32(at) as usize]);
            }
            Op::SetNamed | Op::DefineNamed => {
                j.a.load(AX, reg(r16(at)));
                let ic = r32(at + 6);
                // 定義は、プロトタイプを見る書き込みの表を使わない
                let key = if op == Op::SetNamed { &code.consts[r32(at + 2) as usize] } else { &Value(0) };
                j.set_named(ic, code.ic(ic), key, vm.guards.as_ptr());
            }
            Op::GetKeyed => {
                let (slow, done, ok) = (j.a.label(), j.a.label(), j.a.label());
                j.a.load(AX, reg(r16(at)));
                j.a.mov(DX, ACC);
                j.element(slow);
                j.a.cmp8_m_imm(cell(DI, 24), ObjKind::Array as u8);
                j.a.jcc(NE, ok);
                j.a.cmp_m(DX, cell(AX, shape::fixed_offset(0)));
                j.a.jcc(AE, slow);
                j.a.bind(ok);
                j.a.mov(ACC, CX);
                j.a.jmp(done);
                j.a.bind(slow);
                j.a.mov(SI, AX);
                j.a.mov(DX, ACC);
                j.a.call(h_get_index as *const () as usize);
                j.a.r(0, false, &[0x85], AX, AX);
                j.a.jcc(E, exit);
                j.found();
                j.a.bind(done);
            }
            Op::SetKeyed => {
                let (slow, done, ok) = (j.a.label(), j.a.label(), j.a.label());
                j.a.load(AX, reg(r16(at)));
                j.a.load(DX, reg(r16(at + 2)));
                j.element(slow);
                j.a.cmp8_m_imm(cell(DI, 24), ObjKind::Array as u8);
                j.a.jcc(B, ok);
                j.a.jcc(NE, slow);
                j.a.cmp_m(DX, cell(AX, shape::fixed_offset(0)));
                j.a.jcc(AE, slow);
                j.a.bind(ok);
                j.a.store(M(SI, None, 7), ACC);
                j.a.jmp(done);
                j.a.bind(slow);
                j.a.mov(SI, AX);
                j.a.mov(CX, ACC);
                j.a.call(h_set_index as *const () as usize);
                j.a.r(0, false, &[0x85], AX, AX);
                j.a.jcc(E, exit);
                j.a.bind(done);
            }
            Op::Add | Op::Sub | Op::Mul | Op::Div => {
                let fresh = bc[at + 2] as u32;
                let (float, done) = (j.a.label(), j.a.label());
                j.a.load(AX, reg(r16(at)));
                if op != Op::Div {
                    j.both_smi(float);
                    j.a.mov(CX, AX);
                    match op {
                        Op::Add => j.a.alu(0, CX, ACC),
                        Op::Sub => j.a.alu(5, CX, ACC),
                        _ => {
                            let ok = j.a.label();
                            j.a.shift(7, CX, 1);
                            j.a.r(0, false, &[0x0f, 0xaf], CX, ACC);
                            j.a.jcc(O, float);
                            j.a.r(0, false, &[0x85], CX, CX);
                            j.a.jcc(NE, ok);
                            j.a.mov(DX, AX);
                            j.a.alu(1, DX, ACC);
                            j.a.jcc(S, float);
                            j.a.bind(ok);
                        }
                    }
                    if op != Op::Mul {
                        j.a.jcc(O, float);
                    }
                    j.a.mov(ACC, CX);
                    j.a.jmp(done);
                    j.a.bind(float);
                }
                j.num(AX, 0, CX, exit);
                j.num(ACC, 1, CX, exit);
                let o = match op {
                    Op::Add => 0x58,
                    Op::Sub => 0x5c,
                    Op::Mul => 0x59,
                    _ => 0x5e,
                };
                j.a.r(0xf2, false, &[0x0f, o], 0, 1);
                j.box_num(fresh);
                j.a.bind(done);
            }
            Op::Mod => {
                j.a.load(AX, reg(r16(at)));
                j.both_smi(exit);
                j.a.mov(CX, ACC);
                j.a.shift(7, CX, 1);
                j.a.r(0, false, &[0x85], CX, CX);
                j.a.jcc(LE, exit);
                j.a.shift(7, AX, 1);
                j.a.r(0, false, &[0x85], AX, AX);
                j.a.jcc(S, exit);
                j.a.b(&[0x99]);
                j.a.r(0, false, &[0xf7], 7, CX);
                j.a.mov(ACC, DX);
                j.a.alu(0, ACC, ACC);
            }
            Op::BitAnd | Op::BitOr | Op::BitXor | Op::Shl | Op::Shr | Op::UShr => {
                let (slow, done) = (j.a.label(), j.a.label());
                j.a.load(AX, reg(r16(at)));
                if wide(op) {
                    let n = match op {
                        Op::BitAnd => 4,
                        Op::BitOr => 1,
                        _ => 6,
                    };
                    j.both_smi(slow);
                    j.a.alu(n, ACC, AX);
                    j.a.jmp(done);
                    j.a.bind(slow);
                    j.int(AX, CX, exit);
                    j.int(ACC, DX, exit);
                    j.a.alu(n, CX, DX);
                    j.box_int();
                } else {
                    j.int(AX, DX, exit);
                    j.int(ACC, CX, exit);
                    let n = match op {
                        Op::Shl => 4,
                        Op::Shr => 7,
                        _ => 5,
                    };
                    j.a.r(0, false, &[0xd3], n, DX);
                    j.a.mov(CX, DX);
                    if op == Op::UShr {
                        let ok = j.a.label();
                        j.a.r(0, false, &[0x85], CX, CX);
                        j.a.jcc(NS, ok);
                        j.a.r(0, false, &[0x0f, 0x57], 0, 0);
                        j.a.r(0xf2, true, &[0x0f, 0x2a], 0, CX);
                        j.new_cell();
                        j.a.jmp(done);
                        j.a.bind(ok);
                    }
                    j.box_int();
                }
                j.a.bind(done);
            }
            Op::Inc | Op::Dec => {
                let (float, done) = (j.a.label(), j.a.label());
                j.a.test1(ACC);
                j.a.jcc(NE, float);
                j.a.mov(CX, ACC);
                j.a.alu_imm(if op == Op::Inc { 0 } else { 5 }, CX, 2);
                j.a.jcc(O, float);
                j.a.mov(ACC, CX);
                j.a.jmp(done);
                j.a.bind(float);
                j.num(ACC, 0, CX, exit);
                j.a.imm(CX, if op == Op::Inc { 1 } else { -1i32 as u32 });
                j.a.r(0xf2, false, &[0x0f, 0x2a], 1, CX);
                j.a.r(0xf2, false, &[0x0f, 0x58], 0, 1);
                j.box_num(0);
                j.a.bind(done);
            }
            Op::Negate => {
                let (float, done) = (j.a.label(), j.a.label());
                j.a.test1(ACC);
                j.a.jcc(NE, float);
                j.a.mov(CX, ACC);
                j.a.r(0, false, &[0xf7], 3, CX);
                j.a.jcc(O, float);
                j.a.jcc(E, float);
                j.a.mov(ACC, CX);
                j.a.jmp(done);
                j.a.bind(float);
                j.num(ACC, 1, CX, exit);
                j.a.imm(CX, 0x8000_0000);
                j.a.r(0, true, &[0xc1], 4, CX);
                j.a.b(&[32]);
                j.a.r(0x66, true, &[0x0f, 0x6e], 0, CX);
                j.a.r(0x66, false, &[0x0f, 0x57], 0, 1);
                j.box_num(0);
                j.a.bind(done);
            }
            Op::BitNot => {
                j.int(ACC, CX, exit);
                j.a.r(0, false, &[0xf7], 2, CX);
                j.box_int();
            }
            Op::Not => {
                let (yes, no) = (j.a.label(), j.a.label());
                j.truth(yes, no);
                j.compared(no, yes, code, next);
            }
            Op::Typeof => {
                j.a.mov(SI, ACC);
                j.a.call(h_typeof as *const () as usize);
                j.a.mov(ACC, AX);
            }
            Op::ToNumeric => {
                let ok = j.a.label();
                j.a.test1(ACC);
                j.a.jcc(E, ok);
                j.a.cmp8_m_imm(cell(ACC, 0), header(Kind::Number, 0) as u8);
                j.a.jcc(NE, exit);
                j.a.bind(ok);
            }
            Op::ToKey => {
                j.a.test_imm(ACC, 0x8000_0001);
                j.a.jcc(NE, exit);
            }
            Op::Lt | Op::Le | Op::Gt | Op::Ge => {
                let (float, yes, no) = (j.a.label(), j.a.label(), j.a.label());
                j.a.load(AX, reg(r16(at)));
                j.both_smi(float);
                j.a.alu(7, AX, ACC);
                j.a.jcc(
                    match op {
                        Op::Lt => L,
                        Op::Le => LE,
                        Op::Gt => G,
                        _ => GE,
                    },
                    yes,
                );
                j.a.jmp(no);
                j.a.bind(float);
                j.num(AX, 0, CX, exit);
                j.num(ACC, 1, CX, exit);
                let (x, y, c) = match op {
                    Op::Lt => (1, 0, A),
                    Op::Le => (1, 0, AE),
                    Op::Gt => (0, 1, A),
                    _ => (0, 1, AE),
                };
                j.a.r(0x66, false, &[0x0f, 0x2e], x, y);
                j.a.jcc(c, yes);
                j.a.jmp(no);
                j.compared(yes, no, code, next);
            }
            Op::StrictEq | Op::StrictNotEq | Op::Eq | Op::NotEq => {
                let (yes, no, other) = (j.a.label(), j.a.label(), j.a.label());
                j.a.load(AX, reg(r16(at)));
                j.both_smi(other);
                j.a.alu(7, AX, ACC);
                j.a.jcc(E, yes);
                j.a.jmp(no);
                j.a.bind(other);
                if matches!(op, Op::StrictEq | Op::StrictNotEq) {
                    // オブジェクトか undefined などなら、同じ値かどうかだけ
                    for r in [AX, ACC] {
                        let (skip, same) = (j.a.label(), j.a.label());
                        j.a.test1(r);
                        j.a.jcc(E, skip);
                        j.a.load(CX, cell(r, 0));
                        j.a.test1(CX);
                        j.a.jcc(NE, same);
                        j.a.alu_imm(7, r, Value::FIXED_END as i32);
                        j.a.jcc(AE, skip);
                        j.a.bind(same);
                        j.a.alu(7, AX, ACC);
                        j.a.jcc(E, yes);
                        j.a.jmp(no);
                        j.a.bind(skip);
                    }
                    j.a.mov(SI, AX);
                    j.a.mov(DX, ACC);
                    j.a.call(h_strict_eq as *const () as usize);
                    j.a.r(0, false, &[0x85], AX, AX);
                    j.a.jcc(NE, yes);
                    j.a.jmp(no);
                } else {
                    // null・undefined との比較
                    for (r, o) in [(AX, ACC), (ACC, AX)] {
                        let (skip, nullish) = (j.a.label(), j.a.label());
                        j.a.alu_imm(7, r, Value::UNDEFINED.0 as i32);
                        j.a.jcc(E, nullish);
                        j.a.alu_imm(7, r, Value::NULL.0 as i32);
                        j.a.jcc(NE, skip);
                        j.a.bind(nullish);
                        j.a.test1(o);
                        j.a.jcc(E, no);
                        j.a.alu_imm(7, o, Value::NULL.0 as i32);
                        j.a.jcc(BE, yes);
                        j.a.load(CX, cell(o, 0));
                        j.a.test1(CX);
                        j.a.jcc(E, no);
                        j.a.test_m_imm(cell(CX, 0), shape::HTMLDDA << 8);
                        j.a.jcc(E, no);
                        j.a.jmp(yes);
                        j.a.bind(skip);
                    }
                    // オブジェクトどうし
                    let other = j.a.label();
                    for r in [AX, ACC] {
                        j.a.test1(r);
                        j.a.jcc(E, other);
                        j.a.load(CX, cell(r, 0));
                        j.a.test1(CX);
                        j.a.jcc(E, other);
                    }
                    j.a.alu(7, AX, ACC);
                    j.a.jcc(E, yes);
                    j.a.jmp(no);
                    j.a.bind(other);
                    j.a.mov(SI, AX);
                    j.a.mov(DX, ACC);
                    j.a.call(h_eq as *const () as usize);
                    j.a.alu_imm(7, AX, 1);
                    j.a.jcc(E, yes);
                    j.a.jcc(B, no);
                    j.a.jmp(exit);
                }
                if matches!(op, Op::StrictEq | Op::Eq) {
                    j.compared(yes, no, code, next)
                } else {
                    j.compared(no, yes, code, next)
                }
            }
            Op::Jump => {
                let to = r32(at) as usize;
                if to < next {
                    // 仕事の量を数え、尽きたらインタプリタで
                    j.a.cmp_m_imm(vmf(offset_of!(Vm, pulse)), 0);
                    j.a.jcc(LE, exit);
                    j.a.m(0, false, &[0x83], 5, vmf(offset_of!(Vm, pulse)));
                    j.a.b(&[1]);
                }
                j.a.jmp(to);
            }
            Op::JumpIfTrue | Op::JumpIfFalse => {
                let (yes, no) = (r32(at) as usize, next);
                if op == Op::JumpIfTrue { j.truth(yes, no) } else { j.truth(no, yes) }
            }
            Op::JumpIfNullish | Op::JumpIfNotNullish => {
                let (yes, no) = if op == Op::JumpIfNullish { (r32(at) as usize, next) } else { (next, r32(at) as usize) };
                j.a.alu_imm(7, ACC, Value::UNDEFINED.0 as i32);
                j.a.jcc(E, yes);
                j.a.alu_imm(7, ACC, Value::NULL.0 as i32);
                j.a.jcc(E, yes);
                j.a.jmp(no);
            }
            Op::JumpIfUndefined | Op::JumpIfNotUndefined => {
                j.a.alu_imm(7, ACC, Value::UNDEFINED.0 as i32);
                j.a.jcc(if op == Op::JumpIfUndefined { E } else { NE }, r32(at) as usize);
            }
            Op::Call | Op::New => {
                let (ret, slow) = (j.a.label(), j.a.label());
                if op == Op::Call {
                    j.a.load(AX, reg(r16(at)));
                    j.a.load(DX, reg(r16(at + 2)));
                    j.a.m(0, true, &[0x8d], SI, reg(r16(at + 4)));
                    j.a.imm(DI, r16(at + 6));
                    j.a.imm(CX, next as u32);
                    j.a.lea(R11, ret);
                    j.a.lea(R10, slow);
                    j.a.jmp(call);
                }
                j.a.bind(slow);
                j.a.b(&[0x48, 0xbe]);
                j.a.b(&(unsafe { bc.as_ptr().add(at) } as u64).to_le_bytes());
                j.a.imm(DX, next as u32);
                j.a.lea(CX, ret);
                j.a.call(if op == Op::Call { h_call as *const () as usize } else { h_new as *const () as usize });
                j.go();
                j.a.bind(ret);
                j.set_ics(code);
            }
            Op::Return => {
                j.a.imm(CX, pc as u32);
                j.a.store(ctx(offset_of!(Ctx, pc)), CX);
                j.a.jmp(ret);
            }
            Op::PopCtx => {
                j.a.load(AX, ctx(offset_of!(Ctx, env)));
                j.a.load(AX, cell(AX, 8));
                j.a.store(ctx(offset_of!(Ctx, env)), AX);
                j.a.m(0, false, &[0xff], 1, ctx(offset_of!(Ctx, ctx_depth)));
            }
            Op::ToKeyOf => {
                j.a.load(AX, reg(r16(at)));
                j.a.alu_imm(7, AX, Value::UNDEFINED.0 as i32);
                j.a.jcc(E, exit);
                j.a.alu_imm(7, AX, Value::NULL.0 as i32);
                j.a.jcc(E, exit);
                j.a.test_imm(ACC, 0x8000_0001);
                j.a.jcc(NE, exit);
            }
            Op::ArrayPush | Op::ArrayPushHole => {
                j.a.load(AX, reg(r16(at)));
                j.a.load(CX, cell(AX, 8));
                j.a.load(DX, cell(AX, shape::fixed_offset(0)));
                j.a.r(0, false, &[0x85], CX, CX);
                j.a.jcc(E, exit);
                j.a.test1(DX);
                j.a.jcc(NE, exit);
                j.a.r(0, true, &[0x03], CX, HEAP);
                j.a.test_m_imm(M(CX, None, -1), ELEM_DICT << 8);
                j.a.jcc(NE, exit);
                j.a.mov(SI, DX);
                j.a.shift(5, SI, 1);
                j.a.cmp_m(SI, M(CX, None, 3));
                j.a.jcc(AE, exit);
                let m = M(CX, Some((DX, 1)), 7);
                if op == Op::ArrayPush { j.a.store(m, ACC) } else { j.a.store_imm(m, Value::HOLE.0) }
                j.a.alu_imm(0, DX, 2);
                j.a.store(cell(AX, shape::fixed_offset(0)), DX);
            }
            Op::ForInNext => {
                j.a.imm(SI, pc as u32);
                j.a.call_label(op_stub);
                j.a.alu_imm(7, ACC, Value::HOLE.0 as i32);
                j.a.jcc(NE, next);
                j.a.imm(ACC, Value::UNDEFINED.0);
                j.a.jmp(r32(at + 2) as usize);
            }
            Op::EndFinally => {
                j.a.load(AX, reg(r16(at)));
                j.a.alu_imm(7, AX, Value::smi(1).0 as i32);
                j.a.jcc(E, exit);
            }
            Op::RequireCoercible => {
                j.a.alu_imm(7, ACC, Value::UNDEFINED.0 as i32);
                j.a.jcc(E, exit);
                j.a.alu_imm(7, ACC, Value::NULL.0 as i32);
                j.a.jcc(E, exit);
            }
            Op::Nop => {}
            _ if handled(op) => j.a.jmp(exit),
            _ => {
                j.a.jmp(exit);
                steps[pc] = bc[pc];
            }
        }
        pc = next;
    }
    for (l, pc) in core::mem::take(&mut j.exits) {
        j.a.bind(l);
        let op = Op::from(bc[pc as usize]);
        if handled(op) {
            j.a.imm(SI, pc);
            j.a.call_label(op_stub);
            j.a.jmp(pc as usize + op.size());
            continue;
        }
        j.a.imm(AX, pc);
        j.a.jmp(common);
    }
    let len = j.a.buf.len();
    let at = shared.space.place(len, |at| j.a.finish(at))?;
    Some(Native { space: shared.space.clone(), at, len: len as u32, base: shared.space.base + at as usize, call_entry, entries, steps, opened: None })
}
