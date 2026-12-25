//! 反復子: %IteratorPrototype%、配列と文字列の反復子、ジェネレータ、async ジェネレータ
//!
//! 反復子オブジェクト（Iterator 種類）の固定フィールド: [対象][位置][種類]。
//! 種類 0 値、1 キー、2 組、3 文字列。

use super::{arg, iter_result, method, method_sym};
use crate::interp::{self, Exit, GEN_AWAITING, GEN_COMPLETED, GEN_EXECUTING, GEN_SUSPENDED_START};
use crate::object::R;
use crate::shape::{self, CONFIGURABLE, ObjKind};
use crate::value::Value;
use crate::vm::Vm;
use alloc::vec::Vec;

const VALUES: i32 = 0;
const KEYS: i32 = 1;
const ENTRIES: i32 = 2;
const STRING: i32 = 3;

pub fn init(vm: &mut Vm) {
    let op = vm.intr.object_proto;
    let ip = vm.new_plain_with(op, 0);
    vm.intr.iterator_proto = ip;
    let k = vm.atoms.sym_iterator;
    method_sym(vm, ip, k, "[Symbol.iterator]", 0, return_this);

    let tag = vm.atoms.sym_to_string_tag;
    // 配列の反復子
    let aip = vm.new_plain_with(ip, 0);
    vm.intr.array_iterator_proto = aip;
    method(vm, aip, "next", 0, array_iter_next);
    let n = vm.new_str("Array Iterator");
    vm.put(aip, tag, n, CONFIGURABLE);
    // 文字列の反復子
    let sip = vm.new_plain_with(ip, 0);
    vm.intr.string_iterator_proto = sip;
    method(vm, sip, "next", 0, array_iter_next);
    let n = vm.new_str("String Iterator");
    vm.put(sip, tag, n, CONFIGURABLE);

    // Array.prototype の values・keys・entries と [Symbol.iterator]
    let ap = vm.intr.array_proto;
    let values = method(vm, ap, "values", 0, array_values);
    vm.intr.array_proto_values = values;
    vm.put(ap, k, values, shape::WRITABLE | CONFIGURABLE);
    method(vm, ap, "keys", 0, array_keys);
    method(vm, ap, "entries", 0, array_entries);

    // ジェネレータ
    let fp = vm.intr.function_proto;
    let gfp = vm.new_plain_with(fp, 0);
    vm.intr.generator_function_proto = gfp;
    let gp = vm.new_plain_with(ip, 0);
    vm.intr.generator_proto = gp;
    vm.put_str(gfp, "prototype", gp, CONFIGURABLE);
    let ck = vm.atoms.constructor;
    vm.put(gp, ck, gfp, CONFIGURABLE);
    method(vm, gp, "next", 1, gen_next);
    method(vm, gp, "return", 1, gen_return);
    method(vm, gp, "throw", 1, gen_throw);
    let n = vm.new_str("Generator");
    vm.put(gp, tag, n, CONFIGURABLE);
    let n = vm.new_str("GeneratorFunction");
    vm.put(gfp, tag, n, CONFIGURABLE);
    vm.intr.generator_shape =
        super::function_shape(vm, ObjKind::Function, gfp, shape::CALLABLE, Some(shape::WRITABLE));

    // async 関数
    let afp = vm.new_plain_with(fp, 0);
    vm.intr.async_function_proto = afp;
    let n = vm.new_str("AsyncFunction");
    vm.put(afp, tag, n, CONFIGURABLE);
    vm.intr.async_function_shape = super::function_shape(vm, ObjKind::Function, afp, shape::CALLABLE, None);

    // async ジェネレータ
    let aitp = vm.new_plain_with(op, 0);
    vm.intr.async_iterator_proto = aitp;
    let ak = vm.atoms.sym_async_iterator;
    method_sym(vm, aitp, ak, "[Symbol.asyncIterator]", 0, return_this);
    let agfp = vm.new_plain_with(fp, 0);
    vm.intr.async_generator_function_proto = agfp;
    let agp = vm.new_plain_with(aitp, 0);
    vm.intr.async_generator_proto = agp;
    vm.put_str(agfp, "prototype", agp, CONFIGURABLE);
    vm.put(agp, ck, agfp, CONFIGURABLE);
    let n = vm.new_str("AsyncGeneratorFunction");
    vm.put(agfp, tag, n, CONFIGURABLE);
    method(vm, agp, "next", 1, async_gen_next);
    method(vm, agp, "return", 1, async_gen_return);
    method(vm, agp, "throw", 1, async_gen_throw);
    let n = vm.new_str("AsyncGenerator");
    vm.put(agp, tag, n, CONFIGURABLE);
    vm.intr.async_generator_shape =
        super::function_shape(vm, ObjKind::Function, agfp, shape::CALLABLE, Some(shape::WRITABLE));
    let afsp = vm.new_plain_with(aitp, 0);
    vm.intr.async_from_sync_iterator_proto = afsp;
}

fn return_this(_vm: &mut Vm, this: Value, _args: &[Value]) -> R<Value> {
    Ok(this)
}

// ---- 配列と文字列 ----

pub fn new_iterator(vm: &mut Vm, target: Value, kind: i32) -> Value {
    let proto = if kind == STRING { vm.intr.string_iterator_proto } else { vm.intr.array_iterator_proto };
    vm.roots.push(target);
    let s = vm.root_shape(ObjKind::Iterator, proto, 0);
    let it = vm.new_object(s);
    vm.roots.pop();
    vm.set_fixed(it, 0, target);
    vm.set_fixed(it, 1, Value::smi(0));
    vm.set_fixed(it, 2, Value::smi(kind));
    it
}

fn array_values(vm: &mut Vm, this: Value, _args: &[Value]) -> R<Value> {
    let o = vm.to_object(this)?;
    Ok(new_iterator(vm, o, VALUES))
}
fn array_keys(vm: &mut Vm, this: Value, _args: &[Value]) -> R<Value> {
    let o = vm.to_object(this)?;
    Ok(new_iterator(vm, o, KEYS))
}
fn array_entries(vm: &mut Vm, this: Value, _args: &[Value]) -> R<Value> {
    let o = vm.to_object(this)?;
    Ok(new_iterator(vm, o, ENTRIES))
}

pub fn string_iterator(vm: &mut Vm, s: Value) -> Value {
    new_iterator(vm, s, STRING)
}

/// 次の値。None は終わり
fn iter_step(vm: &mut Vm, it: Value) -> R<Option<Value>> {
    let target = vm.fixed(it, 0);
    if target == Value::UNDEFINED {
        return Ok(None);
    }
    let i = vm.fixed(it, 1).as_smi() as u32;
    let kind = vm.fixed(it, 2).as_smi();
    if kind == STRING {
        let len = vm.str_len(target) as u32;
        if i >= len {
            vm.set_fixed(it, 0, Value::UNDEFINED);
            return Ok(None);
        }
        let c = vm.chars(target);
        let a = c.at(i as usize);
        let (end, s) = if (0xd800..0xdc00).contains(&a) && i + 1 < len {
            let b = c.at(i as usize + 1);
            if (0xdc00..0xe000).contains(&b) { (i + 2, None) } else { (i + 1, Some(a)) }
        } else {
            (i + 1, Some(a))
        };
        vm.set_fixed(it, 1, Value::smi(end as i32));
        let v = match s {
            Some(u) => vm.char_string(u),
            None => vm.substring(target, i as usize, end as usize),
        };
        return Ok(Some(v));
    }
    let len = if vm.obj_kind(target) == ObjKind::Array {
        vm.array_length(target)
    } else if vm.obj_kind(target) == ObjKind::TypedArray {
        match super::typed::length_checked(vm, target) {
            Some(n) => n,
            None => return Err(vm.type_error("Cannot perform %ArrayIteratorPrototype%.next on a detached or out-of-bounds typed array")),
        }
    } else {
        let lk = vm.atoms.length;
        let l = vm.get(target, lk, target)?;
        vm.to_length(l)? as u32
    };
    if i >= len {
        vm.set_fixed(it, 0, Value::UNDEFINED);
        return Ok(None);
    }
    vm.set_fixed(it, 1, Value::smi(i as i32 + 1));
    let key = vm.index_key(i);
    match kind {
        KEYS => Ok(Some(Value::smi(i as i32))),
        VALUES => Ok(Some(vm.get(target, key, target)?)),
        _ => {
            let v = vm.get(target, key, target)?;
            let k = Value::smi(i as i32);
            Ok(Some(vm.array_from(&[k, v])))
        }
    }
}

/// Iterator 種類のオブジェクトは Map/Set の反復子とも共用なので、種類の番号でも確かめる
fn is_array_or_string_iter(vm: &Vm, v: Value) -> bool {
    vm.heap_is_object(v) && vm.obj_kind(v) == ObjKind::Iterator && {
        let k = vm.fixed(v, 2);
        k.is_smi() && (0..=3).contains(&k.as_smi())
    }
}

fn array_iter_next(vm: &mut Vm, this: Value, _args: &[Value]) -> R<Value> {
    if !is_array_or_string_iter(vm, this) {
        return Err(vm.type_error("next method called on incompatible receiver"));
    }
    match iter_step(vm, this)? {
        Some(v) => Ok(iter_result(vm, v, false)),
        None => Ok(iter_result(vm, Value::UNDEFINED, true)),
    }
}

/// for-of の速い道（next を呼ばずに進める）。Some(None) は終わり。対応しなければ None
pub fn array_iter_step(vm: &mut Vm, it: Value) -> Option<Option<Value>> {
    if !is_array_or_string_iter(vm, it) {
        return None;
    }
    let target = vm.fixed(it, 0);
    if target != Value::UNDEFINED && vm.fixed(it, 2).as_smi() == VALUES && vm.obj_kind(target) == ObjKind::Array {
        let i = vm.fixed(it, 1).as_smi() as u32;
        if i >= vm.array_length(target) {
            vm.set_fixed(it, 0, Value::UNDEFINED);
            return Some(None);
        }
        let e = vm.elems(target);
        if e.0 != 0 && vm.heap.flags(e) & crate::object::ELEM_DICT == 0 && i < vm.array_len(e) {
            let v = vm.array_get(e, i);
            if v != Value::HOLE {
                vm.set_fixed(it, 1, Value::smi(i as i32 + 1));
                return Some(Some(v));
            }
        }
    }
    // 文字列は JS のコードを呼ばずに進められる。ほかは next を呼ぶ
    if target != Value::UNDEFINED && vm.fixed(it, 2).as_smi() == STRING { iter_step(vm, it).ok() } else { None }
}

/// 組み込みの配列・文字列の反復子の next か
#[inline]
pub fn is_array_iter_next(vm: &Vm, f: Value) -> bool {
    vm.heap_is_object(f) && vm.obj_kind(f) == ObjKind::Native && {
        let i = vm.native_index_of(f);
        vm.natives[i].f as *const () as usize == array_iter_next as *const () as usize
    }
}

/// %ArrayIteratorPrototype%.next が元のまま
pub fn array_iterator_next_pristine(vm: &mut Vm) -> bool {
    let aip = vm.intr.array_iterator_proto;
    let nk = vm.atoms.next;
    match vm.find_own(aip, nk) {
        Some((loc, attrs)) if attrs & shape::ACCESSOR == 0 => {
            let v = vm.read_loc(aip, nk, loc);
            is_array_iter_next(vm, v)
        }
        _ => false,
    }
}

/// IteratorStepValue。None は終わり
pub fn step_value(vm: &mut Vm, it: Value, next: Value) -> R<Option<Value>> {
    let res = vm.call(next, it, &[])?;
    if !vm.heap_is_object(res) {
        return Err(vm.type_error("Iterator result is not an object"));
    }
    let dk = vm.atoms.done;
    let done = vm.get(res, dk, res)?;
    if vm.to_boolean(done) {
        return Ok(None);
    }
    let vk = vm.atoms.value;
    Ok(Some(vm.get(res, vk, res)?))
}

/// 反復可能なものを Vec にする（呼び出し側は結果を roots に積むこと）
pub fn iterable_to_list(vm: &mut Vm, v: Value) -> R<Vec<Value>> {
    if vm.is_array(v) && vm.array_iteration_is_pristine(v) {
        return Ok(vm.array_values(v));
    }
    let (it, next) = vm.get_iterator(v, false)?;
    collect_iter(vm, it, next)
}

/// すでに取り出した Symbol.iterator のメソッドで Vec にする
pub fn iterable_to_list_with(vm: &mut Vm, v: Value, method: Value) -> R<Vec<Value>> {
    let it = vm.call(method, v, &[])?;
    if !vm.heap_is_object(it) {
        return Err(vm.type_error("Result of the Symbol.iterator method is not an object"));
    }
    let nk = vm.atoms.next;
    let next = vm.get(it, nk, it)?;
    collect_iter(vm, it, next)
}

fn collect_iter(vm: &mut Vm, it: Value, next: Value) -> R<Vec<Value>> {
    let n = vm.roots.len();
    vm.roots.push(it);
    vm.roots.push(next);
    let mut out = Vec::new();
    let r = loop {
        let res = match vm.call(next, it, &[]) {
            Ok(r) => r,
            Err(e) => break Err(e),
        };
        if !vm.heap_is_object(res) {
            break Err(vm.type_error("Iterator result is not an object"));
        }
        let dk = vm.atoms.done;
        let done = match vm.get(res, dk, res) {
            Ok(d) => d,
            Err(e) => break Err(e),
        };
        if vm.to_boolean(done) {
            break Ok(());
        }
        let vk = vm.atoms.value;
        match vm.get(res, vk, res) {
            Ok(x) => {
                vm.roots.push(x);
                out.push(x);
            }
            Err(e) => break Err(e),
        }
    };
    vm.roots.truncate(n);
    r.map(|_| out)
}

// ---- ジェネレータ ----

fn gen_resume(vm: &mut Vm, this: Value, mode: u8, v: Value) -> R<Value> {
    if !vm.heap_is_object(this) || vm.obj_kind(this) != ObjKind::Generator || vm.fixed(this, 2).0 != 0 {
        return Err(vm.type_error("next method called on incompatible receiver"));
    }
    let state = vm.fixed(this, 0).as_smi();
    if state == GEN_EXECUTING {
        return Err(vm.type_error("Generator is already running"));
    }
    if state == GEN_COMPLETED || (state == GEN_SUSPENDED_START && mode != interp::RESUME_NEXT) {
        vm.set_fixed(this, 0, Value::smi(GEN_COMPLETED));
        return match mode {
            interp::RESUME_THROW => Err(v),
            interp::RESUME_RETURN => Ok(iter_result(vm, v, true)),
            _ => Ok(iter_result(vm, Value::UNDEFINED, true)),
        };
    }
    vm.yield_raw = false;
    match vm.resume(this, mode, v)? {
        Exit::Suspend(y) => {
            if core::mem::take(&mut vm.yield_raw) {
                Ok(y)
            } else {
                Ok(iter_result(vm, y, false))
            }
        }
        Exit::Return(r) => {
            vm.set_fixed(this, 0, Value::smi(GEN_COMPLETED));
            Ok(iter_result(vm, r, true))
        }
    }
}

fn gen_next(vm: &mut Vm, this: Value, args: &[Value]) -> R<Value> {
    gen_resume(vm, this, interp::RESUME_NEXT, arg(args, 0))
}
fn gen_return(vm: &mut Vm, this: Value, args: &[Value]) -> R<Value> {
    gen_resume(vm, this, interp::RESUME_RETURN, arg(args, 0))
}
fn gen_throw(vm: &mut Vm, this: Value, args: &[Value]) -> R<Value> {
    gen_resume(vm, this, interp::RESUME_THROW, arg(args, 0))
}

// ---- async ジェネレータ ----
// 固定フィールド 2 は要求の配列。要求は Array [mode, value, promise]

fn async_gen_enqueue(vm: &mut Vm, this: Value, mode: u8, v: Value) -> R<Value> {
    let p = super::promise::new_promise(vm);
    if !vm.heap_is_object(this) || vm.obj_kind(this) != ObjKind::AsyncGenerator {
        let e = vm.type_error("AsyncGenerator method called on incompatible receiver");
        super::promise::reject_promise(vm, p, e);
        return Ok(p);
    }
    vm.roots.push(p);
    let req = vm.alloc_array(3);
    vm.array_set(req, 0, Value::smi(mode as i32));
    vm.array_set(req, 1, v);
    vm.array_set(req, 2, p);
    vm.roots.push(req);
    let q = vm.fixed(this, 2);
    vm.array_push(q, req);
    let state = vm.fixed(this, 0).as_smi();
    if state != GEN_EXECUTING && state != GEN_AWAITING {
        async_gen_resume_next(vm, this);
    }
    vm.roots.truncate(vm.roots.len() - 2);
    Ok(p)
}

fn queue_head(vm: &mut Vm, g: Value) -> Option<Value> {
    let q = vm.fixed(g, 2);
    if vm.array_length(q) == 0 {
        return None;
    }
    let e = vm.elems(q);
    Some(vm.array_get(e, 0))
}

fn queue_shift(vm: &mut Vm, g: Value) -> Option<Value> {
    let q = vm.fixed(g, 2);
    let n = vm.array_length(q);
    if n == 0 {
        return None;
    }
    let e = vm.elems(q);
    let head = vm.array_get(e, 0);
    for i in 1..n {
        let x = vm.array_get(e, i);
        vm.array_set(e, i - 1, x);
    }
    vm.array_set(e, n - 1, Value::HOLE);
    let l = Value::smi(n as i32 - 1);
    vm.set_fixed(q, 0, l);
    Some(head)
}

/// 先頭の要求を決める
fn settle_head(vm: &mut Vm, g: Value, r: R<(Value, bool)>) {
    let Some(req) = queue_shift(vm, g) else { return };
    let p = vm.array_get(req, 2);
    vm.roots.push(req);
    match r {
        Ok((v, done)) => {
            let o = iter_result(vm, v, done);
            super::promise::fulfill_promise(vm, p, o);
        }
        Err(e) => super::promise::reject_promise(vm, p, e),
    }
    vm.roots.pop();
}

fn async_gen_resume_next(vm: &mut Vm, g: Value) {
    loop {
        let state = vm.fixed(g, 0).as_smi();
        if state == GEN_EXECUTING || state == GEN_AWAITING {
            return;
        }
        let Some(req) = queue_head(vm, g) else { return };
        let mode = vm.array_get(req, 0).as_smi() as u8;
        let v = vm.array_get(req, 1);
        if state == GEN_SUSPENDED_START && mode != interp::RESUME_NEXT {
            vm.set_fixed(g, 0, Value::smi(GEN_COMPLETED));
        }
        if vm.fixed(g, 0).as_smi() == GEN_COMPLETED {
            match mode {
                interp::RESUME_THROW => settle_head(vm, g, Err(v)),
                interp::RESUME_RETURN => settle_head(vm, g, Ok((v, true))),
                _ => settle_head(vm, g, Ok((Value::UNDEFINED, true))),
            }
            continue;
        }
        let r = vm.resume(g, mode, v);
        async_gen_step_done(vm, g, r);
        return;
    }
}

/// 再開した結果: yield なら先頭の要求を決めて次へ、await なら待つ
pub fn async_gen_step_done(vm: &mut Vm, g: Value, r: R<Exit>) {
    match r {
        Ok(Exit::Suspend(v)) => {
            if vm.fixed(g, 0).as_smi() == GEN_AWAITING {
                return;
            }
            settle_head(vm, g, Ok((v, false)));
        }
        Ok(Exit::Return(v)) => {
            vm.set_fixed(g, 0, Value::smi(GEN_COMPLETED));
            settle_head(vm, g, Ok((v, true)));
        }
        Err(e) => {
            vm.set_fixed(g, 0, Value::smi(GEN_COMPLETED));
            settle_head(vm, g, Err(e));
        }
    }
    async_gen_resume_next(vm, g);
}

fn async_gen_next(vm: &mut Vm, this: Value, args: &[Value]) -> R<Value> {
    async_gen_enqueue(vm, this, interp::RESUME_NEXT, arg(args, 0))
}
fn async_gen_return(vm: &mut Vm, this: Value, args: &[Value]) -> R<Value> {
    async_gen_enqueue(vm, this, interp::RESUME_RETURN, arg(args, 0))
}
fn async_gen_throw(vm: &mut Vm, this: Value, args: &[Value]) -> R<Value> {
    async_gen_enqueue(vm, this, interp::RESUME_THROW, arg(args, 0))
}
