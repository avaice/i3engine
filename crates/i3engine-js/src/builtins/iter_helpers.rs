//! Iterator 関数と Iterator.prototype のヘルパー（map・filter・take・drop・flatMap・reduce など）
//!
//! ヘルパーのオブジェクトは Iterator 種類（固定フィールド [状態の配列][0][HELPER]）。
//! 状態の配列: [元の反復子][next][関数][数][ジェネレータの状態][内側の反復子][内側の next][種類]

use super::iterator::step_value;
use super::{accessor_key, arg, ctor, iter_result, method};
use crate::object::R;
use crate::shape::{CONFIGURABLE, ObjKind};
use crate::value::Value;
use crate::vm::Vm;

/// Iterator 種類の固定フィールド 2
pub const HELPER: i32 = 16;

pub(super) const S_IT: u32 = 0;
pub(super) const S_NEXT: u32 = 1;
pub(super) const S_FN: u32 = 2;
pub(super) const S_COUNT: u32 = 3;
pub(super) const S_STATE: u32 = 4;
pub(super) const S_INNER: u32 = 5;
const S_INNER_NEXT: u32 = 6;
pub(super) const S_OP: u32 = 7;

const MAP: i32 = 0;
const FILTER: i32 = 1;
const TAKE: i32 = 2;
const DROP: i32 = 3;
const FLAT_MAP: i32 = 4;

pub(super) const START: i32 = 0;
pub(super) const YIELDED: i32 = 1;
pub(super) const RUNNING: i32 = 2;
pub(super) const COMPLETED: i32 = 3;

pub fn init(vm: &mut Vm) {
    let ip = vm.intr.iterator_proto;
    let tag = vm.atoms.sym_to_string_tag;
    let ck = vm.atoms.constructor;

    // Iterator（抽象。prototype と constructor は呼び出し側で結ぶ）
    let c = ctor(vm, "Iterator", 0, iterator_ctor, Value(0));
    vm.intr.iterator_ctor = c;
    let pk = vm.atoms.prototype;
    vm.put(c, pk, ip, 0);
    method(vm, c, "from", 1, iterator_from);
    // constructor と @@toStringTag は、書き換えても自分のプロパティになるだけの accessor
    accessor_key(vm, ip, ck, "constructor", Some(get_constructor), Some(set_constructor));
    accessor_key(vm, ip, tag, "[Symbol.toStringTag]", Some(get_tag), Some(set_tag));

    method(vm, ip, "map", 1, map);
    method(vm, ip, "filter", 1, filter);
    method(vm, ip, "take", 1, take);
    method(vm, ip, "drop", 1, drop);
    method(vm, ip, "flatMap", 1, flat_map);
    method(vm, ip, "reduce", 1, reduce);
    method(vm, ip, "toArray", 0, to_array);
    method(vm, ip, "forEach", 1, for_each);
    method(vm, ip, "some", 1, some);
    method(vm, ip, "every", 1, every);
    method(vm, ip, "find", 1, find);
    super::iter_ext::init(vm);

    // %IteratorHelperPrototype%
    let hp = vm.new_plain_with(ip, 0);
    vm.intr.iterator_helper_proto = hp;
    method(vm, hp, "next", 0, helper_next);
    method(vm, hp, "return", 0, helper_return);
    let n = vm.new_str("Iterator Helper");
    vm.put(hp, tag, n, CONFIGURABLE);

    // %WrapForValidIteratorPrototype%
    let wp = vm.new_plain_with(ip, 0);
    vm.intr.wrap_valid_proto = wp;
    method(vm, wp, "next", 0, wrap_next);
    method(vm, wp, "return", 0, wrap_return);
}

fn iterator_ctor(vm: &mut Vm, this: Value, _args: &[Value]) -> R<Value> {
    let nt = vm.native_new_target;
    if this != Value::HOLE || nt == vm.native_callee {
        return Err(vm.type_error("Abstract class Iterator not directly constructable"));
    }
    let proto = vm.proto_from_ctor(nt, |vm| vm.intr.iterator_proto)?;
    Ok(vm.new_plain_with(proto, 4))
}

fn get_constructor(vm: &mut Vm, _this: Value, _args: &[Value]) -> R<Value> {
    Ok(vm.intr.iterator_ctor)
}

fn get_tag(vm: &mut Vm, _this: Value, _args: &[Value]) -> R<Value> {
    Ok(vm.new_str("Iterator"))
}

/// SetterThatIgnoresPrototypeProperties
fn ignoring_setter(vm: &mut Vm, this: Value, key: Value, v: Value) -> R<Value> {
    if !vm.heap_is_object(this) {
        return Err(vm.type_error("Iterator.prototype setter called on a non-object"));
    }
    if this == vm.intr.iterator_proto {
        return Err(vm.type_error("Cannot assign to this property of Iterator.prototype"));
    }
    if vm.get_own_property(this, key)?.is_none() {
        vm.create_data_property_or_throw(this, key, v)?;
    } else if !vm.set(this, key, v, this)? {
        return Err(vm.type_error("Cannot assign to read only property"));
    }
    Ok(Value::UNDEFINED)
}

fn set_constructor(vm: &mut Vm, this: Value, args: &[Value]) -> R<Value> {
    let k = vm.atoms.constructor;
    ignoring_setter(vm, this, k, arg(args, 0))
}

fn set_tag(vm: &mut Vm, this: Value, args: &[Value]) -> R<Value> {
    let k = vm.atoms.sym_to_string_tag;
    ignoring_setter(vm, this, k, arg(args, 0))
}

// ---- 共通 ----

/// 例外を保ったまま、反復子を閉じる（閉じるときの例外は捨てる）
pub(super) fn close_keep(vm: &mut Vm, it: Value, e: Value) -> Value {
    vm.roots.push(e);
    let _ = vm.iterator_close(it);
    vm.roots.pop();
    e
}

pub(super) fn this_object(vm: &mut Vm, this: Value, what: &str) -> R<Value> {
    if !vm.heap_is_object(this) {
        return Err(vm.type_error(&alloc::format!("Iterator.prototype.{} called on a non-object", what)));
    }
    Ok(this)
}

/// GetIteratorDirect の next
pub(super) fn direct_next(vm: &mut Vm, o: Value) -> R<Value> {
    let nk = vm.atoms.next;
    vm.get(o, nk, o)
}

/// 引数が関数でなければ、反復子を閉じて TypeError
fn callable_arg(vm: &mut Vm, o: Value, f: Value) -> R<()> {
    if vm.is_callable(f) {
        return Ok(());
    }
    let e = vm.type_error("Iterator helper argument is not a function");
    Err(close_keep(vm, o, e))
}

/// take・drop の上限（無限大もある）。不正なら、反復子を閉じて例外
fn limit_arg(vm: &mut Vm, o: Value, v: Value) -> R<f64> {
    let n = match vm.to_number(v) {
        Ok(n) => n,
        Err(e) => return Err(close_keep(vm, o, e)),
    };
    if n.is_nan() {
        let e = vm.range_error("Iterator helper limit must be a number");
        return Err(close_keep(vm, o, e));
    }
    let nv = vm.number(n);
    let n = vm.to_integer_or_infinity(nv)?;
    if n < 0.0 || (n != f64::INFINITY && n > 9007199254740991.0) {
        let e = vm.range_error("Iterator helper limit is out of range");
        return Err(close_keep(vm, o, e));
    }
    Ok(n)
}

fn new_helper(vm: &mut Vm, o: Value, next: Value, f: Value, count: Value, op: i32) -> Value {
    let st = vm.alloc_array(8);
    for (i, v) in [o, next, f, count, Value::smi(START), Value::UNDEFINED, Value::UNDEFINED, Value::smi(op)].into_iter().enumerate() {
        vm.array_set(st, i as u32, v);
    }
    vm.roots.push(st);
    let proto = vm.intr.iterator_helper_proto;
    let s = vm.root_shape(ObjKind::Iterator, proto, 0);
    let h = vm.new_object(s);
    vm.roots.pop();
    vm.set_fixed(h, 0, st);
    vm.set_fixed(h, 1, Value::smi(0));
    vm.set_fixed(h, 2, Value::smi(HELPER));
    h
}

fn map(vm: &mut Vm, this: Value, args: &[Value]) -> R<Value> {
    let o = this_object(vm, this, "map")?;
    let f = arg(args, 0);
    callable_arg(vm, o, f)?;
    let next = direct_next(vm, o)?;
    Ok(new_helper(vm, o, next, f, Value::smi(0), MAP))
}

fn filter(vm: &mut Vm, this: Value, args: &[Value]) -> R<Value> {
    let o = this_object(vm, this, "filter")?;
    let f = arg(args, 0);
    callable_arg(vm, o, f)?;
    let next = direct_next(vm, o)?;
    Ok(new_helper(vm, o, next, f, Value::smi(0), FILTER))
}

fn flat_map(vm: &mut Vm, this: Value, args: &[Value]) -> R<Value> {
    let o = this_object(vm, this, "flatMap")?;
    let f = arg(args, 0);
    callable_arg(vm, o, f)?;
    let next = direct_next(vm, o)?;
    Ok(new_helper(vm, o, next, f, Value::smi(0), FLAT_MAP))
}

fn take(vm: &mut Vm, this: Value, args: &[Value]) -> R<Value> {
    let o = this_object(vm, this, "take")?;
    let n = limit_arg(vm, o, arg(args, 0))?;
    let next = direct_next(vm, o)?;
    let n = vm.number(n);
    Ok(new_helper(vm, o, next, Value::UNDEFINED, n, TAKE))
}

fn drop(vm: &mut Vm, this: Value, args: &[Value]) -> R<Value> {
    let o = this_object(vm, this, "drop")?;
    let n = limit_arg(vm, o, arg(args, 0))?;
    let next = direct_next(vm, o)?;
    let n = vm.number(n);
    Ok(new_helper(vm, o, next, Value::UNDEFINED, n, DROP))
}

/// IteratorStep: 値は読まない。false は終わり
fn step_done(vm: &mut Vm, it: Value, next: Value) -> R<bool> {
    let res = vm.call(next, it, &[])?;
    if !vm.heap_is_object(res) {
        return Err(vm.type_error("Iterator result is not an object"));
    }
    let dk = vm.atoms.done;
    let done = vm.get(res, dk, res)?;
    Ok(!vm.to_boolean(done))
}

// ---- ヘルパーの next・return ----

/// this がヘルパーなら状態の配列
fn helper_state(vm: &mut Vm, this: Value) -> R<Value> {
    if vm.heap_is_object(this) && vm.obj_kind(this) == ObjKind::Iterator && vm.fixed(this, 2) == Value::smi(HELPER) {
        return Ok(vm.fixed(this, 0));
    }
    Err(vm.type_error("Iterator Helper method called on incompatible receiver"))
}

pub(super) fn set_state(vm: &mut Vm, st: Value, s: i32) {
    vm.array_set(st, S_STATE, Value::smi(s));
}

fn helper_next(vm: &mut Vm, this: Value, _args: &[Value]) -> R<Value> {
    let st = helper_state(vm, this)?;
    match vm.array_get(st, S_STATE).as_smi() {
        RUNNING => return Err(vm.type_error("Generator is already running")),
        COMPLETED => return Ok(iter_result(vm, Value::UNDEFINED, true)),
        _ => {}
    }
    set_state(vm, st, RUNNING);
    match helper_step(vm, st) {
        Ok(Some(v)) => {
            set_state(vm, st, YIELDED);
            Ok(iter_result(vm, v, false))
        }
        Ok(None) => {
            set_state(vm, st, COMPLETED);
            Ok(iter_result(vm, Value::UNDEFINED, true))
        }
        Err(e) => {
            set_state(vm, st, COMPLETED);
            Err(e)
        }
    }
}

/// 1 つ進める。None は終わり
fn helper_step(vm: &mut Vm, st: Value) -> R<Option<Value>> {
    let (it, next, f) = (vm.array_get(st, S_IT), vm.array_get(st, S_NEXT), vm.array_get(st, S_FN));
    let op = vm.array_get(st, S_OP).as_smi();
    if op >= super::iter_ext::FIRST_OP {
        return super::iter_ext::step(vm, st, op);
    }
    match op {
        MAP | FILTER => loop {
            let Some(v) = step_value(vm, it, next)? else { return Ok(None) };
            let n = vm.array_get(st, S_COUNT);
            vm.roots.push(v);
            let r = vm.call(f, Value::UNDEFINED, &[v, n]);
            vm.roots.pop();
            let r = match r {
                Ok(r) => r,
                Err(e) => return Err(close_keep(vm, it, e)),
            };
            vm.array_set(st, S_COUNT, Value::smi(n.as_smi() + 1));
            if op == MAP {
                return Ok(Some(r));
            }
            if vm.to_boolean(r) {
                return Ok(Some(v));
            }
        },
        TAKE => {
            let remaining = vm.to_number(vm.array_get(st, S_COUNT))?;
            if remaining == 0.0 {
                vm.iterator_close(it)?;
                return Ok(None);
            }
            if remaining != f64::INFINITY {
                let n = vm.number(remaining - 1.0);
                vm.array_set(st, S_COUNT, n);
            }
            step_value(vm, it, next)
        }
        DROP => {
            let mut remaining = vm.to_number(vm.array_get(st, S_COUNT))?;
            while remaining > 0.0 {
                if remaining != f64::INFINITY {
                    remaining -= 1.0;
                    let n = vm.number(remaining);
                    vm.array_set(st, S_COUNT, n);
                }
                if !step_done(vm, it, next)? {
                    return Ok(None);
                }
            }
            vm.array_set(st, S_COUNT, Value::smi(0));
            step_value(vm, it, next)
        }
        _ => loop {
            let inner = vm.array_get(st, S_INNER);
            if inner != Value::UNDEFINED {
                let inext = vm.array_get(st, S_INNER_NEXT);
                match step_value(vm, inner, inext) {
                    Ok(Some(v)) => return Ok(Some(v)),
                    Ok(None) => {
                        vm.array_set(st, S_INNER, Value::UNDEFINED);
                        continue;
                    }
                    Err(e) => return Err(close_keep(vm, it, e)),
                }
            }
            let Some(v) = step_value(vm, it, next)? else { return Ok(None) };
            let n = vm.array_get(st, S_COUNT);
            vm.roots.push(v);
            let r = vm.call(f, Value::UNDEFINED, &[v, n]);
            vm.roots.pop();
            let mapped = match r {
                Ok(r) => r,
                Err(e) => return Err(close_keep(vm, it, e)),
            };
            vm.array_set(st, S_COUNT, Value::smi(n.as_smi() + 1));
            match get_flattenable(vm, mapped, false) {
                Ok((i, inext)) => {
                    vm.array_set(st, S_INNER, i);
                    vm.array_set(st, S_INNER_NEXT, inext);
                }
                Err(e) => return Err(close_keep(vm, it, e)),
            }
        },
    }
}

fn helper_return(vm: &mut Vm, this: Value, _args: &[Value]) -> R<Value> {
    let st = helper_state(vm, this)?;
    if vm.array_get(st, S_OP).as_smi() == super::iter_ext::ZIP {
        return super::iter_ext::zip_return(vm, st);
    }
    let it = vm.array_get(st, S_IT);
    match vm.array_get(st, S_STATE).as_smi() {
        RUNNING => return Err(vm.type_error("Generator is already running")),
        COMPLETED => return Ok(iter_result(vm, Value::UNDEFINED, true)),
        START => {
            set_state(vm, st, COMPLETED);
            vm.iterator_close(it)?;
        }
        _ => {
            // 閉じている間はジェネレータが実行中
            set_state(vm, st, RUNNING);
            let inner = vm.array_get(st, S_INNER);
            let mut r = Ok(());
            if inner != Value::UNDEFINED {
                vm.array_set(st, S_INNER, Value::UNDEFINED);
                if let Err(e) = vm.iterator_close(inner) {
                    r = Err(close_keep(vm, it, e));
                }
            }
            if r.is_ok() {
                r = vm.iterator_close(it);
            }
            set_state(vm, st, COMPLETED);
            r?;
        }
    }
    Ok(iter_result(vm, Value::UNDEFINED, true))
}

/// GetIteratorFlattenable。文字列を反復するか（flatMap では許さない）
pub(super) fn get_flattenable(vm: &mut Vm, v: Value, strings: bool) -> R<(Value, Value)> {
    if !vm.heap_is_object(v) && !(strings && vm.is_string(v)) {
        return Err(vm.type_error("Value is not an object"));
    }
    let ik = vm.atoms.sym_iterator;
    let m = super::string::get_method(vm, v, ik)?;
    let it = if m == Value::UNDEFINED { v } else { vm.call(m, v, &[])? };
    if !vm.heap_is_object(it) {
        return Err(vm.type_error("Iterator is not an object"));
    }
    let next = direct_next(vm, it)?;
    Ok((it, next))
}

// ---- 先に全部読むもの ----

fn reduce(vm: &mut Vm, this: Value, args: &[Value]) -> R<Value> {
    let o = this_object(vm, this, "reduce")?;
    let f = arg(args, 0);
    callable_arg(vm, o, f)?;
    let next = direct_next(vm, o)?;
    let (mut acc, mut n): (Value, i32) = if args.len() >= 2 {
        (args[1], 0)
    } else {
        match step_value(vm, o, next)? {
            Some(v) => (v, 1),
            None => return Err(vm.type_error("Reduce of empty iterator with no initial value")),
        }
    };
    let base = vm.roots.len();
    vm.roots.push(acc);
    loop {
        let Some(v) = step_value(vm, o, next)? else { break };
        vm.roots.push(v);
        let r = vm.call(f, Value::UNDEFINED, &[acc, v, Value::smi(n)]);
        match r {
            Ok(r) => acc = r,
            Err(e) => {
                vm.roots.truncate(base);
                return Err(close_keep(vm, o, e));
            }
        }
        vm.roots.truncate(base);
        vm.roots.push(acc);
        n += 1;
    }
    vm.roots.truncate(base);
    Ok(acc)
}

fn to_array(vm: &mut Vm, this: Value, _args: &[Value]) -> R<Value> {
    let o = this_object(vm, this, "toArray")?;
    let next = direct_next(vm, o)?;
    let out = vm.new_array(0);
    vm.roots.push(out);
    let r = loop {
        match step_value(vm, o, next) {
            Ok(Some(v)) => vm.array_push(out, v),
            Ok(None) => break Ok(out),
            Err(e) => break Err(e),
        }
    };
    vm.roots.pop();
    r
}

/// 各要素に f を呼ぶ共通の部分。on(結果, 値) が Some を返したら、閉じてそれを返す
fn each(vm: &mut Vm, this: Value, args: &[Value], what: &str, on: fn(&mut Vm, Value, Value) -> Option<Value>, end: Value) -> R<Value> {
    let o = this_object(vm, this, what)?;
    let f = arg(args, 0);
    callable_arg(vm, o, f)?;
    let next = direct_next(vm, o)?;
    let mut n = 0;
    loop {
        let Some(v) = step_value(vm, o, next)? else { return Ok(end) };
        vm.roots.push(v);
        let r = vm.call(f, Value::UNDEFINED, &[v, Value::smi(n)]);
        vm.roots.pop();
        let r = match r {
            Ok(r) => r,
            Err(e) => return Err(close_keep(vm, o, e)),
        };
        if let Some(out) = on(vm, r, v) {
            vm.roots.push(out);
            let c = vm.iterator_close(o);
            vm.roots.pop();
            c?;
            return Ok(out);
        }
        n += 1;
    }
}

fn for_each(vm: &mut Vm, this: Value, args: &[Value]) -> R<Value> {
    each(vm, this, args, "forEach", |_, _, _| None, Value::UNDEFINED)
}

fn some(vm: &mut Vm, this: Value, args: &[Value]) -> R<Value> {
    each(vm, this, args, "some", |vm, r, _| vm.to_boolean(r).then_some(Value::TRUE), Value::FALSE)
}

fn every(vm: &mut Vm, this: Value, args: &[Value]) -> R<Value> {
    each(vm, this, args, "every", |vm, r, _| (!vm.to_boolean(r)).then_some(Value::FALSE), Value::TRUE)
}

fn find(vm: &mut Vm, this: Value, args: &[Value]) -> R<Value> {
    each(vm, this, args, "find", |vm, r, v| vm.to_boolean(r).then_some(v), Value::UNDEFINED)
}

// ---- Iterator.from ----

fn iterator_from(vm: &mut Vm, _this: Value, args: &[Value]) -> R<Value> {
    let (it, next) = get_flattenable(vm, arg(args, 0), true)?;
    let ic = vm.intr.iterator_ctor;
    if vm.ordinary_has_instance(ic, it)? {
        return Ok(it);
    }
    let rec = vm.alloc_array(2);
    vm.array_set(rec, 0, it);
    vm.array_set(rec, 1, next);
    vm.roots.push(rec);
    let w = wrapper(vm, rec);
    vm.roots.pop();
    Ok(w)
}

/// %WrapForValidIteratorPrototype% のオブジェクト: 状態 [反復子, next] は Iterator 種類の固定フィールド 0
fn wrapper(vm: &mut Vm, rec: Value) -> Value {
    vm.roots.push(rec);
    let proto = vm.intr.wrap_valid_proto;
    let s = vm.root_shape(ObjKind::Iterator, proto, 0);
    let w = vm.new_object(s);
    vm.roots.pop();
    vm.set_fixed(w, 0, rec);
    vm.set_fixed(w, 1, Value::smi(0));
    vm.set_fixed(w, 2, Value::smi(WRAP));
    w
}

pub const WRAP: i32 = 17;

fn wrap_state(vm: &mut Vm, this: Value) -> R<Value> {
    if vm.heap_is_object(this) && vm.obj_kind(this) == ObjKind::Iterator && vm.fixed(this, 2) == Value::smi(WRAP) {
        return Ok(vm.fixed(this, 0));
    }
    Err(vm.type_error("method called on incompatible receiver"))
}

fn wrap_next(vm: &mut Vm, this: Value, _args: &[Value]) -> R<Value> {
    let rec = wrap_state(vm, this)?;
    let (it, next) = (vm.array_get(rec, 0), vm.array_get(rec, 1));
    vm.call(next, it, &[])
}

fn wrap_return(vm: &mut Vm, this: Value, _args: &[Value]) -> R<Value> {
    let rec = wrap_state(vm, this)?;
    let it = vm.array_get(rec, 0);
    let rk = vm.atoms.return_;
    let m = super::string::get_method(vm, it, rk)?;
    if m == Value::UNDEFINED {
        return Ok(iter_result(vm, Value::UNDEFINED, true));
    }
    vm.call(m, it, &[])
}
