//! Array
//!
//! 仕様どおりの汎用版（this が配列でなくてもよい）を土台に、素の密な配列には要素を直接読み書きする速い道を持つ。
//! 速い道の条件は `plain_arr`（Array 種類、要素が辞書でない、拡張可能、length が書き込める）と、
//! 穴を穴のまま扱ってよい `holes_ok`（プロトタイプの鎖に添字の要素がない）。

use super::{arg, method};
use crate::object::{ELEM_DICT, R};
use crate::shape::{self, CONFIGURABLE, NATIVE, ObjKind, WRITABLE};
use crate::value::{SMI_MAX, Value};
use crate::vm::Vm;
use alloc::format;
use alloc::vec::Vec;

const MAX_LEN: u64 = 9007199254740991;

/// Array.fromAsync の本体（async 関数）。最初に呼ばれたときだけ作る
const FROM_ASYNC: &str = r#"(async function (isC, C, items, mapfn, thisArg, SI, SA) {
  'use strict';
  const mapping = mapfn !== undefined;
  if (mapping && typeof mapfn !== 'function') throw new TypeError('Array.fromAsync: mapper is not a function');
  let m = items[SA];
  let sync = false;
  if (m != null && typeof m !== 'function') throw new TypeError('Symbol.asyncIterator is not a function');
  if (m == null) {
    m = items[SI];
    if (m != null && typeof m !== 'function') throw new TypeError('Symbol.iterator is not a function');
    sync = true;
  }
  const def = (A, k, v) => Object.defineProperty(A, k, { value: v, writable: true, enumerable: true, configurable: true });
  if (m != null) {
    const A = isC ? new C() : [];
    const src = sync ? { [SI]() { return m.call(items); } } : { [SA]() { return m.call(items); } };
    let k = 0;
    for await (let v of src) {
      if (mapping) v = await mapfn.call(thisArg, v, k);
      def(A, k, v);
      k++;
    }
    A.length = k;
    return A;
  }
  const o = Object(items);
  const n = +o.length;
  const len = Math.min(Math.max(Math.trunc(n) || 0, 0), 9007199254740991);
  const A = isC ? new C(len) : new Array(len);
  for (let k = 0; k < len; k++) {
    let v = await o[k];
    if (mapping) v = await mapfn.call(thisArg, v, k);
    def(A, k, v);
  }
  A.length = len;
  return A;
})"#;

fn array_from_async(vm: &mut Vm, this: Value, args: &[Value]) -> R<Value> {
    let mut f = vm.intr.from_async_impl;
    if f == Value(0) {
        f = match vm.eval_script(FROM_ASYNC, "Array.fromAsync") {
            Ok(f) => f,
            Err(e) => return Err(vm.type_error(&e)),
        };
        vm.intr.from_async_impl = f;
    }
    let is_c = Value::bool(vm.is_constructor(this));
    let a = |i: usize| args.get(i).copied().unwrap_or(Value::UNDEFINED);
    let (si, sa) = (vm.atoms.sym_iterator, vm.atoms.sym_async_iterator);
    vm.call(f, Value::UNDEFINED, &[is_c, this, a(0), a(1), a(2), si, sa])
}

pub fn init(vm: &mut Vm) {
    let ap = vm.intr.array_proto;
    let c = super::ctor(vm, "Array", 1, array_ctor, ap);
    vm.intr.array_ctor = c;
    let sp = vm.atoms.sym_species;
    super::accessor_key(vm, c, sp, "get [Symbol.species]", Some(species_getter), None);
    method(vm, c, "from", 1, array_from);
    method(vm, c, "fromAsync", 1, array_from_async);
    method(vm, c, "of", 0, array_of);
    method(vm, c, "isArray", 1, is_array_fn);

    method(vm, ap, "at", 1, at);
    method(vm, ap, "concat", 1, concat);
    method(vm, ap, "copyWithin", 2, copy_within);
    method(vm, ap, "every", 1, every);
    method(vm, ap, "fill", 1, fill);
    method(vm, ap, "filter", 1, filter);
    method(vm, ap, "find", 1, find);
    method(vm, ap, "findIndex", 1, find_index);
    method(vm, ap, "findLast", 1, find_last);
    method(vm, ap, "findLastIndex", 1, find_last_index);
    method(vm, ap, "flat", 0, flat);
    method(vm, ap, "flatMap", 1, flat_map);
    method(vm, ap, "forEach", 1, for_each);
    method(vm, ap, "includes", 1, includes);
    method(vm, ap, "indexOf", 1, index_of);
    method(vm, ap, "join", 1, join);
    method(vm, ap, "lastIndexOf", 1, last_index_of);
    method(vm, ap, "map", 1, map);
    method(vm, ap, "pop", 0, pop);
    method(vm, ap, "push", 1, push);
    method(vm, ap, "reduce", 1, reduce);
    method(vm, ap, "reduceRight", 1, reduce_right);
    method(vm, ap, "reverse", 0, reverse);
    method(vm, ap, "shift", 0, shift);
    method(vm, ap, "slice", 2, slice);
    method(vm, ap, "some", 1, some);
    method(vm, ap, "sort", 1, sort);
    method(vm, ap, "splice", 2, splice);
    method(vm, ap, "toLocaleString", 0, to_locale_string);
    method(vm, ap, "toReversed", 0, to_reversed);
    method(vm, ap, "toSorted", 1, to_sorted);
    method(vm, ap, "toSpliced", 2, to_spliced);
    method(vm, ap, "toString", 0, to_string);
    method(vm, ap, "unshift", 1, unshift);
    method(vm, ap, "with", 2, with);

    // Symbol.unscopables
    let u = vm.new_plain_with(Value::NULL, 0);
    vm.roots.push(u);
    for n in [
        "at", "copyWithin", "entries", "fill", "find", "findIndex", "findLast", "findLastIndex", "flat", "flatMap",
        "includes", "keys", "toReversed", "toSorted", "toSpliced", "values",
    ] {
        vm.put_str(u, n, Value::TRUE, shape::DEFAULT);
    }
    vm.roots.pop();
    let uk = vm.atoms.sym_unscopables;
    vm.put(ap, uk, u, CONFIGURABLE);
}

// ---- 補助 ----

fn species_getter(_vm: &mut Vm, this: Value, _args: &[Value]) -> R<Value> {
    Ok(this)
}

fn this_obj(vm: &mut Vm, this: Value, name: &str) -> R<Value> {
    if this.is_nullish() {
        return Err(vm.type_error(&format!("{} called on null or undefined", name)));
    }
    vm.to_object(this)
}

pub fn callback(vm: &mut Vm, f: Value) -> R<Value> {
    if vm.is_callable(f) {
        return Ok(f);
    }
    let d = vm.describe(f);
    Err(vm.type_error(&format!("{} is not a function", d)))
}

/// 添字をプロパティのキーにする
fn key(vm: &mut Vm, k: u64) -> Value {
    if k <= SMI_MAX as u64 {
        Value::smi(k as i32)
    } else {
        let s = format!("{}", k);
        vm.intern_str(&s)
    }
}

/// 添字を値にする
#[inline]
pub fn idx(vm: &mut Vm, k: u64) -> Value {
    if k <= SMI_MAX as u64 { Value::smi(k as i32) } else { vm.number(k as f64) }
}

pub fn len_of(vm: &mut Vm, o: Value) -> R<u64> {
    if vm.obj_kind(o) == ObjKind::Array {
        return Ok(vm.array_length(o) as u64);
    }
    let lk = vm.atoms.length;
    let v = vm.get(o, lk, o)?;
    Ok(vm.to_length(v)? as u64)
}

fn set_len(vm: &mut Vm, o: Value, n: u64) -> R<()> {
    let lk = vm.atoms.length;
    let v = vm.number(n as f64);
    vm.put_value(o, lk, v, true)
}

/// 要素が辞書でない Array
#[inline]
fn dense(vm: &Vm, o: Value) -> bool {
    if vm.obj_kind(o) != ObjKind::Array {
        return false;
    }
    let e = vm.elems(o);
    e.0 == 0 || vm.heap.flags(e) & ELEM_DICT == 0
}

/// 要素を直接書き換えてよい配列（拡張可能で length が書き込める）
#[inline]
fn plain_arr(vm: &Vm, o: Value) -> bool {
    if !dense(vm, o) {
        return false;
    }
    let s = vm.shape_of(o);
    if s == vm.intr.array_shape {
        return true;
    }
    if shape::flags(&vm.heap, s) & (shape::DICT | shape::NOT_EXTENSIBLE) != 0 {
        return false;
    }
    match shape::lookup(&vm.heap, s, vm.atoms.length) {
        Some((_, attrs)) => attrs & WRITABLE != 0,
        None => false,
    }
}

/// 穴を穴のままコピーしてよい（プロトタイプの鎖に要素がない）
#[inline]
fn holes_ok(vm: &Vm, o: Value) -> bool {
    shape::proto(&vm.heap, vm.shape_of(o)) == vm.intr.array_proto
        && vm.elems(vm.intr.array_proto).0 == 0
        && vm.elems(vm.intr.object_proto).0 == 0
}

#[inline]
fn cap_of(vm: &Vm, o: Value) -> u32 {
    let e = vm.elems(o);
    if e.0 == 0 { 0 } else { vm.array_len(e) }
}

/// 要素の領域を n 個以上にする（穴で埋める）。plain_arr であること
fn ensure_cap(vm: &mut Vm, o: Value, n: u32) {
    let cap = cap_of(vm, o);
    if cap >= n {
        return;
    }
    let want = (cap + cap / 2).max(n);
    let ne = vm.alloc_array(want as usize);
    let e = vm.elems(o);
    for i in 0..cap {
        let x = vm.array_get(e, i);
        vm.array_set(ne, i, x);
    }
    for i in cap..want {
        vm.array_set(ne, i, Value::HOLE);
    }
    vm.heap.wv(o.off() + 8, ne);
}

#[inline]
fn set_array_len(vm: &mut Vm, o: Value, n: u32) {
    let v = vm.number(n as f64);
    vm.set_fixed(o, 0, v);
}

/// o の要素 [from, from+n) を要素の領域の中で動かす（plain_arr、範囲は領域の中）
fn move_elems(vm: &mut Vm, o: Value, from: u32, to: u32, n: u32) {
    if n == 0 {
        return;
    }
    let e = vm.elems(o);
    unsafe {
        let p = vm.heap.ptr(e.off() + 8) as *mut u32;
        core::ptr::copy(p.add(from as usize), p.add(to as usize), n as usize);
    }
}

fn fill_holes(vm: &mut Vm, o: Value, from: u32, to: u32) {
    let e = vm.elems(o);
    for i in from..to {
        vm.array_set(e, i, Value::HOLE);
    }
}

/// 持っている要素を返す。ないとき（穴・範囲外・辞書）は None
#[inline]
fn fast_get(vm: &Vm, o: Value, k: u64) -> Option<Value> {
    if k > u32::MAX as u64 {
        return None;
    }
    let e = vm.elems(o);
    if e.0 == 0 || vm.heap.flags(e) & ELEM_DICT != 0 || k as u32 >= vm.array_len(e) {
        return None;
    }
    let kind = vm.obj_kind(o);
    if kind != ObjKind::Array && kind != ObjKind::Plain {
        return None;
    }
    let v = vm.array_get(e, k as u32);
    if v == Value::HOLE || (kind == ObjKind::Array && k >= vm.array_length(o) as u64) {
        return None;
    }
    Some(v)
}

/// Get（なければ undefined）
#[inline]
pub fn get_at(vm: &mut Vm, o: Value, k: u64) -> R<Value> {
    if let Some(v) = fast_get(vm, o, k) {
        return Ok(v);
    }
    let key = key(vm, k);
    vm.get(o, key, o)
}

/// HasProperty して Get。ないとき None
#[inline]
fn get_opt(vm: &mut Vm, o: Value, k: u64) -> R<Option<Value>> {
    if let Some(v) = fast_get(vm, o, k) {
        return Ok(Some(v));
    }
    let key = key(vm, k);
    if !vm.has_property(o, key)? {
        return Ok(None);
    }
    Ok(Some(vm.get(o, key, o)?))
}

/// Set(O, k, v, true)
fn put_at(vm: &mut Vm, o: Value, k: u64, v: Value) -> R<()> {
    if k <= u32::MAX as u64 && plain_arr(vm, o) {
        let k32 = k as u32;
        let e = vm.elems(o);
        if e.0 != 0 && k32 < vm.array_len(e) && k32 < vm.array_length(o) {
            let cur = vm.array_get(e, k32);
            if cur != Value::HOLE || holes_ok(vm, o) {
                vm.array_set(e, k32, v);
                return Ok(());
            }
        }
    }
    let key = key(vm, k);
    vm.put_value(o, key, v, true)
}

/// CreateDataPropertyOrThrow
fn create_at(vm: &mut Vm, o: Value, k: u64, v: Value) -> R<()> {
    if k < (u32::MAX / 2) as u64 && plain_arr(vm, o) {
        let len = vm.array_length(o) as u64;
        if k < len && k < cap_of(vm, o) as u64 {
            let e = vm.elems(o);
            vm.array_set(e, k as u32, v);
            return Ok(());
        }
        if k == len {
            vm.array_push(o, v);
            return Ok(());
        }
    }
    let key = key(vm, k);
    vm.create_data_property_or_throw(o, key, v)
}

/// DeletePropertyOrThrow
fn del_at(vm: &mut Vm, o: Value, k: u64) -> R<()> {
    if dense(vm, o) && k < cap_of(vm, o) as u64 && vm.array_length(o) as u64 > k {
        let e = vm.elems(o);
        vm.array_set(e, k as u32, Value::HOLE);
        return Ok(());
    }
    let key = key(vm, k);
    if !vm.delete(o, key)? {
        let d = vm.describe(o);
        return Err(vm.type_error(&format!("Cannot delete property '{}' of {}", k, d)));
    }
    Ok(())
}

/// 相対位置（負なら末尾から）を 0..=len に収める
pub fn rel(vm: &mut Vm, v: Value, len: u64, default: u64) -> R<u64> {
    if v == Value::UNDEFINED {
        return Ok(default);
    }
    let n = vm.to_integer_or_infinity(v)?;
    Ok(if n < 0.0 {
        let r = len as f64 + n;
        if r < 0.0 { 0 } else { r as u64 }
    } else if n > len as f64 {
        len
    } else {
        n as u64
    })
}

fn invalid_length(vm: &mut Vm) -> Value {
    vm.range_error("Invalid array length")
}

/// ArrayCreate（proto が 0 なら Array.prototype）
fn array_create(vm: &mut Vm, len: u64, proto: Value) -> R<Value> {
    if len > u32::MAX as u64 {
        return Err(invalid_length(vm));
    }
    let a = if proto.0 == 0 || proto == vm.intr.array_proto {
        if len <= (1 << 20) {
            vm.new_array(len as u32)
        } else {
            let a = vm.new_array(0);
            set_array_len(vm, a, len as u32);
            a
        }
    } else {
        let s = vm.root_shape(ObjKind::Array, proto, 0);
        let lk = vm.atoms.length;
        let s = match shape::find_transition(&vm.heap, s, lk, NATIVE | WRITABLE) {
            Some(c) => c,
            None => vm.new_transition(s, lk, NATIVE | WRITABLE),
        };
        let a = vm.new_object(s);
        vm.set_fixed(a, 0, Value::smi(0));
        if len > 0 {
            if len <= (1 << 20) {
                let e = vm.alloc_array(len as usize);
                for i in 0..len as u32 {
                    vm.array_set(e, i, Value::HOLE);
                }
                vm.heap.wv(a.off() + 8, e);
            }
            set_array_len(vm, a, len as u32);
        }
        a
    };
    Ok(a)
}

/// IsArray（Proxy の中も見る）
pub fn is_array_deep(vm: &mut Vm, v: Value) -> R<bool> {
    let mut v = v;
    loop {
        if !vm.heap_is_object(v) {
            return Ok(false);
        }
        match vm.obj_kind(v) {
            ObjKind::Array => return Ok(true),
            ObjKind::Proxy => {
                let t = vm.fixed(v, 0);
                if !vm.heap_is_object(t) {
                    return Err(vm.type_error("Cannot perform 'IsArray' on a proxy that has been revoked"));
                }
                v = t;
            }
            _ => return Ok(false),
        }
    }
}

/// ArraySpeciesCreate
fn species_create(vm: &mut Vm, o: Value, len: u64) -> R<Value> {
    if !is_array_deep(vm, o)? {
        return array_create(vm, len, Value(0));
    }
    let ck = vm.atoms.constructor;
    let mut c = vm.get(o, ck, o)?;
    if vm.multi_realm && vm.is_constructor(c) {
        let realm = vm.function_realm(c)?;
        if realm != vm.realm && c == vm.realms[realm as usize].intr.array_ctor {
            c = Value::UNDEFINED;
        }
    }
    if vm.heap_is_object(c) {
        let sk = vm.atoms.sym_species;
        c = vm.get(c, sk, c)?;
        if c == Value::NULL {
            c = Value::UNDEFINED;
        }
    }
    if c == Value::UNDEFINED || c == vm.intr.array_ctor {
        return array_create(vm, len, Value(0));
    }
    if !vm.is_constructor(c) {
        return Err(vm.type_error("object.constructor[Symbol.species] is not a constructor"));
    }
    let lv = idx(vm, len);
    vm.construct(c, &[lv], c)
}

/// 新しく作った素の配列で、長さが n のまま（要素は書き込まれていない）か
fn fresh_plain(vm: &Vm, a: Value, n: u64) -> bool {
    plain_arr(vm, a) && vm.array_length(a) as u64 == n && holes_ok(vm, a)
}

// ---- コンストラクタと静的メソッド ----

fn array_ctor(vm: &mut Vm, this: Value, args: &[Value]) -> R<Value> {
    let proto = if this == Value::HOLE {
        let nt = vm.native_new_target;
        vm.proto_from_ctor(nt, |vm| vm.intr.array_proto)?
    } else {
        vm.intr.array_proto
    };
    if args.len() == 1 {
        let a0 = args[0];
        if vm.is_number(a0) {
            let n = vm.num(a0);
            if n < 0.0 || n != (n as u32) as f64 {
                return Err(invalid_length(vm));
            }
            return array_create(vm, n as u64, proto);
        }
    }
    let a = array_create(vm, 0, proto)?;
    if !args.is_empty() {
        if proto == vm.intr.array_proto {
            return Ok(vm.array_from(args));
        }
        vm.roots.push(a);
        for &v in args {
            vm.array_push(a, v);
        }
        vm.roots.pop();
    }
    Ok(a)
}

fn is_array_fn(vm: &mut Vm, _this: Value, args: &[Value]) -> R<Value> {
    Ok(Value::bool(is_array_deep(vm, arg(args, 0))?))
}

fn array_of(vm: &mut Vm, this: Value, args: &[Value]) -> R<Value> {
    let n = args.len() as u64;
    let a = if vm.is_constructor(this) && this != vm.intr.array_ctor {
        let lv = idx(vm, n);
        vm.construct(this, &[lv], this)?
    } else {
        return Ok(vm.array_from(args));
    };
    vm.roots.push(a);
    let r = (|| {
        for (k, &v) in args.iter().enumerate() {
            create_at(vm, a, k as u64, v)?;
        }
        set_len(vm, a, n)
    })();
    vm.roots.pop();
    r?;
    Ok(a)
}

fn array_from(vm: &mut Vm, this: Value, args: &[Value]) -> R<Value> {
    let items = arg(args, 0);
    let mapfn = arg(args, 1);
    let this_arg = arg(args, 2);
    let mapping = mapfn != Value::UNDEFINED;
    if mapping {
        callback(vm, mapfn)?;
    }
    if items.is_nullish() {
        let d = vm.describe(items);
        return Err(vm.type_error(&format!("{} is not iterable (cannot read property Symbol(Symbol.iterator))", d)));
    }
    let ik = vm.atoms.sym_iterator;
    let using = vm.get_v(items, ik)?;
    let plain_ctor = !vm.is_constructor(this) || this == vm.intr.array_ctor;
    if !using.is_nullish() {
        if !vm.is_callable(using) {
            let d = vm.describe(using);
            return Err(vm.type_error(&format!("{} is not a function", d)));
        }
        let a = if plain_ctor { vm.new_array(0) } else { vm.construct(this, &[], this)? };
        vm.roots.push(a);
        let r = from_iterable(vm, a, items, mapfn, this_arg, mapping);
        vm.roots.pop();
        r?;
        return Ok(a);
    }
    let src = vm.to_object(items)?;
    let len = len_of(vm, src)?;
    let a = if plain_ctor {
        array_create(vm, len, Value(0))?
    } else {
        let lv = idx(vm, len);
        vm.construct(this, &[lv], this)?
    };
    vm.roots.push(a);
    let r = (|| {
        for k in 0..len {
            let v = get_at(vm, src, k)?;
            let v = if mapping {
                let kv = idx(vm, k);
                vm.call(mapfn, this_arg, &[v, kv])?
            } else {
                v
            };
            create_at(vm, a, k, v)?;
        }
        set_len(vm, a, len)
    })();
    vm.roots.pop();
    r?;
    Ok(a)
}

fn from_iterable(vm: &mut Vm, a: Value, items: Value, mapfn: Value, this_arg: Value, mapping: bool) -> R<()> {
    // 速い道: 素の配列で写像なし
    if !mapping && plain_arr(vm, a) && vm.is_array(items) && vm.array_iteration_is_pristine(items) {
        let vals = vm.array_values(items);
        let n = vals.len();
        for (k, v) in vals.into_iter().enumerate() {
            create_at(vm, a, k as u64, v)?;
        }
        return set_len(vm, a, n as u64);
    }
    let (it, next) = vm.get_iterator(items, false)?;
    let base = vm.roots.len();
    vm.roots.push(it);
    vm.roots.push(next);
    let mut k: u64 = 0;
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
            break set_len(vm, a, k);
        }
        let vk = vm.atoms.value;
        let v = match vm.get(res, vk, res) {
            Ok(v) => v,
            Err(e) => break Err(e),
        };
        let step = (|| {
            let v = if mapping {
                let kv = idx(vm, k);
                vm.call(mapfn, this_arg, &[v, kv])?
            } else {
                v
            };
            create_at(vm, a, k, v)
        })();
        if let Err(e) = step {
            let _ = vm.iterator_close(it);
            break Err(e);
        }
        k += 1;
    };
    vm.roots.truncate(base);
    r
}

// ---- 走査系 ----

fn at(vm: &mut Vm, this: Value, args: &[Value]) -> R<Value> {
    let o = this_obj(vm, this, "Array.prototype.at")?;
    let len = len_of(vm, o)?;
    let n = vm.to_integer_or_infinity(arg(args, 0))?;
    let k = if n >= 0.0 { n } else { len as f64 + n };
    if k < 0.0 || k >= len as f64 {
        return Ok(Value::UNDEFINED);
    }
    get_at(vm, o, k as u64)
}

fn for_each(vm: &mut Vm, this: Value, args: &[Value]) -> R<Value> {
    let o = this_obj(vm, this, "Array.prototype.forEach")?;
    let len = len_of(vm, o)?;
    let f = callback(vm, arg(args, 0))?;
    let t = arg(args, 1);
    for k in 0..len {
        if let Some(v) = get_opt(vm, o, k)? {
            let kv = idx(vm, k);
            vm.call(f, t, &[v, kv, o])?;
        }
    }
    Ok(Value::UNDEFINED)
}

fn map(vm: &mut Vm, this: Value, args: &[Value]) -> R<Value> {
    let o = this_obj(vm, this, "Array.prototype.map")?;
    let len = len_of(vm, o)?;
    let f = callback(vm, arg(args, 0))?;
    let t = arg(args, 1);
    let a = species_create(vm, o, len)?;
    vm.roots.push(a);
    let r = (|| {
        for k in 0..len {
            if let Some(v) = get_opt(vm, o, k)? {
                let kv = idx(vm, k);
                let m = vm.call(f, t, &[v, kv, o])?;
                create_at(vm, a, k, m)?;
            }
        }
        Ok(())
    })();
    vm.roots.pop();
    r?;
    Ok(a)
}

fn filter(vm: &mut Vm, this: Value, args: &[Value]) -> R<Value> {
    let o = this_obj(vm, this, "Array.prototype.filter")?;
    let len = len_of(vm, o)?;
    let f = callback(vm, arg(args, 0))?;
    let t = arg(args, 1);
    let a = species_create(vm, o, 0)?;
    vm.roots.push(a);
    let r = (|| {
        let mut to = 0u64;
        for k in 0..len {
            if let Some(v) = get_opt(vm, o, k)? {
                let kv = idx(vm, k);
                let m = vm.call(f, t, &[v, kv, o])?;
                if vm.to_boolean(m) {
                    create_at(vm, a, to, v)?;
                    to += 1;
                }
            }
        }
        Ok(())
    })();
    vm.roots.pop();
    r?;
    Ok(a)
}

fn some(vm: &mut Vm, this: Value, args: &[Value]) -> R<Value> {
    let o = this_obj(vm, this, "Array.prototype.some")?;
    let len = len_of(vm, o)?;
    let f = callback(vm, arg(args, 0))?;
    let t = arg(args, 1);
    for k in 0..len {
        if let Some(v) = get_opt(vm, o, k)? {
            let kv = idx(vm, k);
            let m = vm.call(f, t, &[v, kv, o])?;
            if vm.to_boolean(m) {
                return Ok(Value::TRUE);
            }
        }
    }
    Ok(Value::FALSE)
}

fn every(vm: &mut Vm, this: Value, args: &[Value]) -> R<Value> {
    let o = this_obj(vm, this, "Array.prototype.every")?;
    let len = len_of(vm, o)?;
    let f = callback(vm, arg(args, 0))?;
    let t = arg(args, 1);
    for k in 0..len {
        if let Some(v) = get_opt(vm, o, k)? {
            let kv = idx(vm, k);
            let m = vm.call(f, t, &[v, kv, o])?;
            if !vm.to_boolean(m) {
                return Ok(Value::FALSE);
            }
        }
    }
    Ok(Value::TRUE)
}

/// find 系。from_end で後ろから、want_index で添字を返す
fn find_impl(vm: &mut Vm, this: Value, args: &[Value], name: &str, from_end: bool, want_index: bool) -> R<Value> {
    let o = this_obj(vm, this, name)?;
    let len = len_of(vm, o)?;
    let f = callback(vm, arg(args, 0))?;
    let t = arg(args, 1);
    for i in 0..len {
        let k = if from_end { len - 1 - i } else { i };
        let v = get_at(vm, o, k)?;
        let kv = idx(vm, k);
        let m = vm.call(f, t, &[v, kv, o])?;
        if vm.to_boolean(m) {
            return Ok(if want_index { kv } else { v });
        }
    }
    Ok(if want_index { Value::smi(-1) } else { Value::UNDEFINED })
}

fn find(vm: &mut Vm, this: Value, args: &[Value]) -> R<Value> {
    find_impl(vm, this, args, "Array.prototype.find", false, false)
}
fn find_index(vm: &mut Vm, this: Value, args: &[Value]) -> R<Value> {
    find_impl(vm, this, args, "Array.prototype.findIndex", false, true)
}
fn find_last(vm: &mut Vm, this: Value, args: &[Value]) -> R<Value> {
    find_impl(vm, this, args, "Array.prototype.findLast", true, false)
}
fn find_last_index(vm: &mut Vm, this: Value, args: &[Value]) -> R<Value> {
    find_impl(vm, this, args, "Array.prototype.findLastIndex", true, true)
}

fn reduce_impl(vm: &mut Vm, this: Value, args: &[Value], name: &str, right: bool) -> R<Value> {
    let o = this_obj(vm, this, name)?;
    let len = len_of(vm, o)?;
    let f = callback(vm, arg(args, 0))?;
    let mut i = 0u64;
    let mut acc = Value::UNDEFINED;
    let pos = |i: u64| if right { len - 1 - i } else { i };
    if args.len() >= 2 {
        acc = args[1];
    } else {
        let mut found = false;
        while i < len {
            let k = pos(i);
            i += 1;
            if let Some(v) = get_opt(vm, o, k)? {
                acc = v;
                found = true;
                break;
            }
        }
        if !found {
            return Err(vm.type_error("Reduce of empty array with no initial value"));
        }
    }
    while i < len {
        let k = pos(i);
        i += 1;
        if let Some(v) = get_opt(vm, o, k)? {
            let kv = idx(vm, k);
            acc = vm.call(f, Value::UNDEFINED, &[acc, v, kv, o])?;
        }
    }
    Ok(acc)
}

fn reduce(vm: &mut Vm, this: Value, args: &[Value]) -> R<Value> {
    reduce_impl(vm, this, args, "Array.prototype.reduce", false)
}
fn reduce_right(vm: &mut Vm, this: Value, args: &[Value]) -> R<Value> {
    reduce_impl(vm, this, args, "Array.prototype.reduceRight", true)
}

// ---- 検索 ----

/// 密な配列の [from, to) から needle を探す。None は速い道が使えない。zero は SameValueZero（穴は undefined）
fn scan_fast(vm: &mut Vm, o: Value, needle: Value, from: u64, to: u64, zero: bool) -> Option<Option<u64>> {
    if !dense(vm, o) || !holes_ok(vm, o) || vm.array_length(o) > SMI_MAX as u32 {
        return None;
    }
    let e = vm.elems(o);
    let cap = if e.0 == 0 { 0 } else { vm.array_len(e) as u64 };
    let to = to.min(vm.array_length(o) as u64);
    let end = to.min(cap);
    let nan = !needle.is_smi() && vm.is_number(needle) && vm.num(needle).is_nan();
    let mut k = from;
    while k < end {
        let x = vm.array_get(e, k as u32);
        let hit = if x == Value::HOLE {
            zero && needle == Value::UNDEFINED
        } else if x == needle {
            !nan || zero
        } else if x.is_smi() && needle.is_smi() {
            false
        } else if zero {
            vm.same_value_zero(x, needle)
        } else {
            vm.strict_eq(x, needle)
        };
        if hit {
            return Some(Some(k));
        }
        k += 1;
    }
    // 領域の外は穴
    if zero && needle == Value::UNDEFINED && to > end.max(from) {
        return Some(Some(end.max(from)));
    }
    Some(None)
}

fn index_of(vm: &mut Vm, this: Value, args: &[Value]) -> R<Value> {
    let o = this_obj(vm, this, "Array.prototype.indexOf")?;
    let len = len_of(vm, o)?;
    if len == 0 {
        return Ok(Value::smi(-1));
    }
    let n = vm.to_integer_or_infinity(arg(args, 1))?;
    if n >= len as f64 {
        return Ok(Value::smi(-1));
    }
    let from = if n >= 0.0 { n as u64 } else { (len as f64 + n).max(0.0) as u64 };
    let needle = arg(args, 0);
    if let Some(r) = scan_fast(vm, o, needle, from, len, false) {
        return Ok(match r {
            Some(k) => idx(vm, k),
            None => Value::smi(-1),
        });
    }
    for k in from..len {
        if let Some(v) = get_opt(vm, o, k)? {
            if vm.strict_eq(v, needle) {
                return Ok(idx(vm, k));
            }
        }
    }
    Ok(Value::smi(-1))
}

fn includes(vm: &mut Vm, this: Value, args: &[Value]) -> R<Value> {
    let o = this_obj(vm, this, "Array.prototype.includes")?;
    let len = len_of(vm, o)?;
    if len == 0 {
        return Ok(Value::FALSE);
    }
    let n = vm.to_integer_or_infinity(arg(args, 1))?;
    if n >= len as f64 {
        return Ok(Value::FALSE);
    }
    let from = if n >= 0.0 { n as u64 } else { (len as f64 + n).max(0.0) as u64 };
    let needle = arg(args, 0);
    if let Some(r) = scan_fast(vm, o, needle, from, len, true) {
        return Ok(Value::bool(r.is_some()));
    }
    for k in from..len {
        let v = get_at(vm, o, k)?;
        if vm.same_value_zero(v, needle) {
            return Ok(Value::TRUE);
        }
    }
    Ok(Value::FALSE)
}

fn last_index_of(vm: &mut Vm, this: Value, args: &[Value]) -> R<Value> {
    let o = this_obj(vm, this, "Array.prototype.lastIndexOf")?;
    let len = len_of(vm, o)?;
    if len == 0 {
        return Ok(Value::smi(-1));
    }
    let n = if args.len() > 1 { vm.to_integer_or_infinity(args[1])? } else { len as f64 - 1.0 };
    let start = if n >= 0.0 { n.min(len as f64 - 1.0) } else { len as f64 + n };
    if start < 0.0 {
        return Ok(Value::smi(-1));
    }
    let needle = arg(args, 0);
    let mut k = start as u64 + 1;
    while k > 0 {
        k -= 1;
        if let Some(v) = get_opt(vm, o, k)? {
            if vm.strict_eq(v, needle) {
                return Ok(idx(vm, k));
            }
        }
    }
    Ok(Value::smi(-1))
}

// ---- 追加・削除 ----

fn push(vm: &mut Vm, this: Value, args: &[Value]) -> R<Value> {
    let o = this_obj(vm, this, "Array.prototype.push")?;
    if plain_arr(vm, o) && holes_ok(vm, o) && vm.array_length(o) < u32::MAX / 2 {
        for &v in args {
            vm.array_push(o, v);
        }
        return Ok(vm.fixed(o, 0));
    }
    let len = len_of(vm, o)?;
    let n = args.len() as u64;
    if len + n > MAX_LEN {
        return Err(vm.type_error(&format!(
            "Pushing {} elements on an array-like of length {} is disallowed, as the total surpasses 2**53-1",
            n, len
        )));
    }
    for (i, &v) in args.iter().enumerate() {
        put_at(vm, o, len + i as u64, v)?;
    }
    set_len(vm, o, len + n)?;
    Ok(vm.number((len + n) as f64))
}

fn pop(vm: &mut Vm, this: Value, _args: &[Value]) -> R<Value> {
    let o = this_obj(vm, this, "Array.prototype.pop")?;
    if plain_arr(vm, o) {
        let len = vm.array_length(o);
        if len == 0 {
            return Ok(Value::UNDEFINED);
        }
        let k = len - 1;
        let v = match fast_get(vm, o, k as u64) {
            Some(v) => v,
            None => {
                let key = Value::smi(k as i32);
                vm.get(o, key, o)?
            }
        };
        if !plain_arr(vm, o) {
            // 読む間に配列が変わった
            del_at(vm, o, k as u64)?;
            set_len(vm, o, k as u64)?;
            return Ok(v);
        }
        let e = vm.elems(o);
        if e.0 != 0 && k < vm.array_len(e) {
            vm.array_set(e, k, Value::HOLE);
        }
        set_array_len(vm, o, k);
        return Ok(v);
    }
    let len = len_of(vm, o)?;
    if len == 0 {
        set_len(vm, o, 0)?;
        return Ok(Value::UNDEFINED);
    }
    let v = get_at(vm, o, len - 1)?;
    del_at(vm, o, len - 1)?;
    set_len(vm, o, len - 1)?;
    Ok(v)
}

fn shift(vm: &mut Vm, this: Value, _args: &[Value]) -> R<Value> {
    let o = this_obj(vm, this, "Array.prototype.shift")?;
    if plain_arr(vm, o) && holes_ok(vm, o) {
        let len = vm.array_length(o);
        if len == 0 {
            return Ok(Value::UNDEFINED);
        }
        let first = match fast_get(vm, o, 0) {
            Some(v) => v,
            None => Value::UNDEFINED,
        };
        let n = len.min(cap_of(vm, o));
        move_elems(vm, o, 1, 0, n.saturating_sub(1));
        if n > 0 {
            fill_holes(vm, o, n - 1, n);
        }
        set_array_len(vm, o, len - 1);
        return Ok(first);
    }
    let len = len_of(vm, o)?;
    if len == 0 {
        set_len(vm, o, 0)?;
        return Ok(Value::UNDEFINED);
    }
    let first = get_at(vm, o, 0)?;
    for k in 1..len {
        match get_opt(vm, o, k)? {
            Some(v) => put_at(vm, o, k - 1, v)?,
            None => del_at(vm, o, k - 1)?,
        }
    }
    del_at(vm, o, len - 1)?;
    set_len(vm, o, len - 1)?;
    Ok(first)
}

fn unshift(vm: &mut Vm, this: Value, args: &[Value]) -> R<Value> {
    let o = this_obj(vm, this, "Array.prototype.unshift")?;
    let argc = args.len() as u32;
    if plain_arr(vm, o) && holes_ok(vm, o) {
        let len = vm.array_length(o);
        if (len as u64 + argc as u64) < (u32::MAX / 2) as u64 {
            if argc == 0 {
                return Ok(vm.fixed(o, 0));
            }
            ensure_cap(vm, o, len + argc);
            let n = len.min(cap_of(vm, o));
            move_elems(vm, o, 0, argc, n);
            let e = vm.elems(o);
            for (i, &v) in args.iter().enumerate() {
                vm.array_set(e, i as u32, v);
            }
            set_array_len(vm, o, len + argc);
            return Ok(vm.fixed(o, 0));
        }
    }
    let len = len_of(vm, o)?;
    let n = args.len() as u64;
    if n > 0 {
        if len + n > MAX_LEN {
            return Err(vm.type_error("Invalid array length"));
        }
        let mut k = len;
        while k > 0 {
            let from = k - 1;
            match get_opt(vm, o, from)? {
                Some(v) => put_at(vm, o, from + n, v)?,
                None => del_at(vm, o, from + n)?,
            }
            k -= 1;
        }
        for (j, &v) in args.iter().enumerate() {
            put_at(vm, o, j as u64, v)?;
        }
    }
    set_len(vm, o, len + n)?;
    Ok(vm.number((len + n) as f64))
}

fn slice(vm: &mut Vm, this: Value, args: &[Value]) -> R<Value> {
    let o = this_obj(vm, this, "Array.prototype.slice")?;
    let len = len_of(vm, o)?;
    let k = rel(vm, arg(args, 0), len, 0)?;
    let fin = rel(vm, arg(args, 1), len, len)?;
    let count = fin.saturating_sub(k);
    let a = species_create(vm, o, count)?;
    vm.roots.push(a);
    let r = (|| {
        if count > 0 && fresh_plain(vm, a, count) && plain_arr(vm, o) && holes_ok(vm, o) && cap_of(vm, a) as u64 >= count {
            // 要素を領域ごとコピー
            let src = vm.elems(o);
            let dst = vm.elems(a);
            let scap = cap_of(vm, o) as u64;
            let end = fin.min(scap).min(vm.array_length(o) as u64);
            if k < end {
                let n = (end - k) as usize;
                unsafe {
                    let s = vm.heap.ptr(src.off() + 8) as *const u32;
                    let d = vm.heap.ptr(dst.off() + 8) as *mut u32;
                    core::ptr::copy_nonoverlapping(s.add(k as usize), d, n);
                }
            }
            return Ok(());
        }
        let mut n = 0u64;
        for i in k..fin {
            if let Some(v) = get_opt(vm, o, i)? {
                create_at(vm, a, n, v)?;
            }
            n += 1;
        }
        set_len(vm, a, n)
    })();
    vm.roots.pop();
    r?;
    Ok(a)
}

fn splice(vm: &mut Vm, this: Value, args: &[Value]) -> R<Value> {
    let o = this_obj(vm, this, "Array.prototype.splice")?;
    let len = len_of(vm, o)?;
    let start = rel(vm, arg(args, 0), len, 0)?;
    let items: &[Value] = if args.len() > 2 { &args[2..] } else { &[] };
    let ic = items.len() as u64;
    let dc = if args.is_empty() {
        0
    } else if args.len() == 1 {
        len - start
    } else {
        let n = vm.to_integer_or_infinity(args[1])?;
        (n.max(0.0).min((len - start) as f64)) as u64
    };
    if len + ic - dc > MAX_LEN {
        return Err(vm.type_error("Invalid array length"));
    }
    let a = species_create(vm, o, dc)?;
    vm.roots.push(a);
    let r = splice_body(vm, o, a, len, start, dc, items);
    vm.roots.pop();
    r?;
    Ok(a)
}

fn splice_body(vm: &mut Vm, o: Value, a: Value, len: u64, start: u64, dc: u64, items: &[Value]) -> R<()> {
    let ic = items.len() as u64;
    let newlen = len + ic - dc;
    if plain_arr(vm, o) && holes_ok(vm, o) && newlen < (u32::MAX / 2) as u64 && len == vm.array_length(o) as u64 {
        // 削除する要素を a へ
        if dc > 0 {
            if fresh_plain(vm, a, dc) && cap_of(vm, a) as u64 >= dc {
                let scap = cap_of(vm, o) as u64;
                let end = (start + dc).min(scap);
                if start < end {
                    let src = vm.elems(o);
                    let dst = vm.elems(a);
                    unsafe {
                        let s = vm.heap.ptr(src.off() + 8) as *const u32;
                        let d = vm.heap.ptr(dst.off() + 8) as *mut u32;
                        core::ptr::copy_nonoverlapping(s.add(start as usize), d, (end - start) as usize);
                    }
                }
            } else {
                for i in 0..dc {
                    if let Some(v) = get_opt(vm, o, start + i)? {
                        create_at(vm, a, i, v)?;
                    }
                }
                set_len(vm, a, dc)?;
            }
        } else if !fresh_plain(vm, a, 0) {
            set_len(vm, a, 0)?;
        }
        // 呼び出しで o が変わったかもしれない
        if plain_arr(vm, o) && len == vm.array_length(o) as u64 {
            let need = newlen.max(len) as u32;
            ensure_cap(vm, o, need);
            let tail_from = (start + dc) as u32;
            let n = (len as u32).min(cap_of(vm, o));
            if n > tail_from {
                move_elems(vm, o, tail_from, (start + ic) as u32, n - tail_from);
            }
            let e = vm.elems(o);
            for (i, &v) in items.iter().enumerate() {
                vm.array_set(e, start as u32 + i as u32, v);
            }
            if newlen < len {
                fill_holes(vm, o, newlen as u32, (len as u32).min(cap_of(vm, o)));
            }
            set_array_len(vm, o, newlen as u32);
            return Ok(());
        }
        // 変わっていた: 汎用の道へ（a はもう作ってある）
        return splice_generic_rest(vm, o, len, start, dc, items);
    }
    for i in 0..dc {
        if let Some(v) = get_opt(vm, o, start + i)? {
            create_at(vm, a, i, v)?;
        }
    }
    set_len(vm, a, dc)?;
    splice_generic_rest(vm, o, len, start, dc, items)
}

fn splice_generic_rest(vm: &mut Vm, o: Value, len: u64, start: u64, dc: u64, items: &[Value]) -> R<()> {
    let ic = items.len() as u64;
    if ic < dc {
        for k in start..(len - dc) {
            match get_opt(vm, o, k + dc)? {
                Some(v) => put_at(vm, o, k + ic, v)?,
                None => del_at(vm, o, k + ic)?,
            }
        }
        let mut k = len;
        while k > len - dc + ic {
            del_at(vm, o, k - 1)?;
            k -= 1;
        }
    } else if ic > dc {
        let mut k = len - dc;
        while k > start {
            match get_opt(vm, o, k + dc - 1)? {
                Some(v) => put_at(vm, o, k + ic - 1, v)?,
                None => del_at(vm, o, k + ic - 1)?,
            }
            k -= 1;
        }
    }
    for (i, &v) in items.iter().enumerate() {
        put_at(vm, o, start + i as u64, v)?;
    }
    set_len(vm, o, len - dc + ic)
}

fn fill(vm: &mut Vm, this: Value, args: &[Value]) -> R<Value> {
    let o = this_obj(vm, this, "Array.prototype.fill")?;
    let len = len_of(vm, o)?;
    let value = arg(args, 0);
    let k = rel(vm, arg(args, 1), len, 0)?;
    let fin = rel(vm, arg(args, 2), len, len)?;
    if k < fin && plain_arr(vm, o) && holes_ok(vm, o) && fin <= vm.array_length(o) as u64 && fin < (u32::MAX / 2) as u64 {
        ensure_cap(vm, o, fin as u32);
        let e = vm.elems(o);
        for i in k as u32..fin as u32 {
            vm.array_set(e, i, value);
        }
        return Ok(o);
    }
    for i in k..fin {
        put_at(vm, o, i, value)?;
    }
    Ok(o)
}

fn copy_within(vm: &mut Vm, this: Value, args: &[Value]) -> R<Value> {
    let o = this_obj(vm, this, "Array.prototype.copyWithin")?;
    let len = len_of(vm, o)?;
    let to = rel(vm, arg(args, 0), len, 0)?;
    let from = rel(vm, arg(args, 1), len, 0)?;
    let fin = rel(vm, arg(args, 2), len, len)?;
    let count = fin.saturating_sub(from).min(len - to);
    if count == 0 {
        return Ok(o);
    }
    if plain_arr(vm, o) && holes_ok(vm, o) && len == vm.array_length(o) as u64 && len < (u32::MAX / 2) as u64 {
        ensure_cap(vm, o, len as u32);
        move_elems(vm, o, from as u32, to as u32, count as u32);
        return Ok(o);
    }
    let (mut from, mut to, dir): (i64, i64, i64) =
        if from < to && to < from + count { ((from + count - 1) as i64, (to + count - 1) as i64, -1) } else { (from as i64, to as i64, 1) };
    for _ in 0..count {
        match get_opt(vm, o, from as u64)? {
            Some(v) => put_at(vm, o, to as u64, v)?,
            None => del_at(vm, o, to as u64)?,
        }
        from += dir;
        to += dir;
    }
    Ok(o)
}

fn reverse(vm: &mut Vm, this: Value, _args: &[Value]) -> R<Value> {
    let o = this_obj(vm, this, "Array.prototype.reverse")?;
    let len = len_of(vm, o)?;
    if plain_arr(vm, o) && holes_ok(vm, o) && len == vm.array_length(o) as u64 && len < (u32::MAX / 2) as u64 {
        if len > 1 {
            ensure_cap(vm, o, len as u32);
            let e = vm.elems(o);
            unsafe {
                let p = vm.heap.ptr(e.off() + 8) as *mut u32;
                core::slice::from_raw_parts_mut(p, len as usize).reverse();
            }
        }
        return Ok(o);
    }
    let mid = len / 2;
    for lower in 0..mid {
        let upper = len - 1 - lower;
        let lv = get_opt(vm, o, lower)?;
        let uv = get_opt(vm, o, upper)?;
        match (lv, uv) {
            (Some(l), Some(u)) => {
                put_at(vm, o, lower, u)?;
                put_at(vm, o, upper, l)?;
            }
            (None, Some(u)) => {
                put_at(vm, o, lower, u)?;
                del_at(vm, o, upper)?;
            }
            (Some(l), None) => {
                del_at(vm, o, lower)?;
                put_at(vm, o, upper, l)?;
            }
            (None, None) => {}
        }
    }
    Ok(o)
}

// ---- concat・flat ----

fn is_concat_spreadable(vm: &mut Vm, e: Value) -> R<bool> {
    if !vm.heap_is_object(e) {
        return Ok(false);
    }
    let sk = vm.atoms.sym_is_concat_spreadable;
    let s = vm.get(e, sk, e)?;
    if s != Value::UNDEFINED {
        return Ok(vm.to_boolean(s));
    }
    is_array_deep(vm, e)
}

fn concat(vm: &mut Vm, this: Value, args: &[Value]) -> R<Value> {
    let o = this_obj(vm, this, "Array.prototype.concat")?;
    let a = species_create(vm, o, 0)?;
    vm.roots.push(a);
    let r = (|| {
        let mut n = 0u64;
        for i in 0..=args.len() {
            let e = if i == 0 { o } else { args[i - 1] };
            if is_concat_spreadable(vm, e)? {
                let len = len_of(vm, e)?;
                if n + len > MAX_LEN {
                    return Err(vm.type_error("Invalid array length"));
                }
                if len > 0
                    && n == vm.array_length(a) as u64
                    && plain_arr(vm, a)
                    && plain_arr(vm, e)
                    && holes_ok(vm, e)
                    && holes_ok(vm, a)
                    && n + len < (u32::MAX / 2) as u64
                    && len == vm.array_length(e) as u64
                {
                    ensure_cap(vm, a, (n + len) as u32);
                    let scap = cap_of(vm, e) as u64;
                    let m = len.min(scap);
                    if m > 0 {
                        let src = vm.elems(e);
                        let dst = vm.elems(a);
                        unsafe {
                            let s = vm.heap.ptr(src.off() + 8) as *const u32;
                            let d = vm.heap.ptr(dst.off() + 8) as *mut u32;
                            core::ptr::copy(s, d.add(n as usize), m as usize);
                        }
                    }
                    n += len;
                    set_array_len(vm, a, n as u32);
                    continue;
                }
                for k in 0..len {
                    if let Some(v) = get_opt(vm, e, k)? {
                        create_at(vm, a, n, v)?;
                    }
                    n += 1;
                }
            } else {
                if n >= MAX_LEN {
                    return Err(vm.type_error("Invalid array length"));
                }
                create_at(vm, a, n, e)?;
                n += 1;
            }
        }
        set_len(vm, a, n)
    })();
    vm.roots.pop();
    r?;
    Ok(a)
}

fn flatten_into(
    vm: &mut Vm,
    target: Value,
    source: Value,
    source_len: u64,
    start: u64,
    depth: f64,
    mapper: Option<(Value, Value)>,
) -> R<u64> {
    let mut ti = start;
    for si in 0..source_len {
        let Some(mut el) = get_opt(vm, source, si)? else { continue };
        if let Some((f, t)) = mapper {
            let sv = idx(vm, si);
            el = vm.call(f, t, &[el, sv, source])?;
        }
        if depth > 0.0 && is_array_deep(vm, el)? {
            let l = len_of(vm, el)?;
            ti = flatten_into(vm, target, el, l, ti, depth - 1.0, None)?;
        } else {
            if ti >= MAX_LEN {
                return Err(vm.type_error("Invalid array length"));
            }
            create_at(vm, target, ti, el)?;
            ti += 1;
        }
    }
    Ok(ti)
}

fn flat(vm: &mut Vm, this: Value, args: &[Value]) -> R<Value> {
    let o = this_obj(vm, this, "Array.prototype.flat")?;
    let len = len_of(vm, o)?;
    let d = arg(args, 0);
    let depth = if d == Value::UNDEFINED { 1.0 } else { vm.to_integer_or_infinity(d)?.max(0.0) };
    let a = species_create(vm, o, 0)?;
    vm.roots.push(a);
    let r = flatten_into(vm, a, o, len, 0, depth, None);
    vm.roots.pop();
    r?;
    Ok(a)
}

fn flat_map(vm: &mut Vm, this: Value, args: &[Value]) -> R<Value> {
    let o = this_obj(vm, this, "Array.prototype.flatMap")?;
    let len = len_of(vm, o)?;
    let f = arg(args, 0);
    if !vm.is_callable(f) {
        return Err(vm.type_error("flatMap mapper function is not callable"));
    }
    let a = species_create(vm, o, 0)?;
    vm.roots.push(a);
    let r = flatten_into(vm, a, o, len, 0, 1.0, Some((f, arg(args, 1))));
    vm.roots.pop();
    r?;
    Ok(a)
}

// ---- join ----

fn join_enter(vm: &mut Vm, o: Value) -> bool {
    let r = &vm.roots;
    let mut i = 0;
    while i + 1 < r.len() {
        if r[i] == o && r[i + 1] == Value::HOLE {
            return false;
        }
        i += 1;
    }
    vm.roots.push(o);
    vm.roots.push(Value::HOLE);
    true
}

// Empty and single-unit separators need no allocation. Longer separators
// remain owned while join can invoke getters and user-defined conversions.
pub(super) enum JoinSeparator {
    Empty,
    Unit(u16),
    Many(Vec<u16>),
}

impl JoinSeparator {
    pub(super) fn from_value(vm: &mut Vm, value: Value) -> R<Self> {
        if value == Value::UNDEFINED {
            return Ok(Self::Unit(b',' as u16));
        }
        let string = vm.to_string(value)?;
        let chars = vm.chars(string);
        Ok(match chars.len() {
            0 => Self::Empty,
            1 => Self::Unit(chars.at(0)),
            _ => Self::Many(chars.to_vec()),
        })
    }

    pub(super) fn as_slice(&self) -> &[u16] {
        match self {
            Self::Empty => &[],
            Self::Unit(unit) => core::slice::from_ref(unit),
            Self::Many(units) => units,
        }
    }
}

pub fn push_chars(vm: &mut Vm, buf: &mut Vec<u16>, s: Value) {
    match vm.chars(s) {
        crate::string::Chars::Latin1(b) => buf.extend(b.iter().map(|&c| c as u16)),
        crate::string::Chars::Utf16(u) => buf.extend_from_slice(u),
    }
}

pub fn push_smi(buf: &mut Vec<u16>, n: i32) {
    let mut tmp = [0u8; 12];
    let mut i = tmp.len();
    let neg = n < 0;
    let mut m = n.unsigned_abs();
    loop {
        i -= 1;
        tmp[i] = b'0' + (m % 10) as u8;
        m /= 10;
        if m == 0 {
            break;
        }
    }
    if neg {
        buf.push(b'-' as u16);
    }
    buf.extend(tmp[i..].iter().map(|&c| c as u16));
}

fn join_impl(vm: &mut Vm, o: Value, len: u64, sep: &[u16], locale: Option<[Value; 2]>) -> R<Value> {
    let mut buf: Vec<u16> = Vec::new();
    let lk = if locale.is_some() { vm.intern_str("toLocaleString") } else { Value::UNDEFINED };
    for k in 0..len {
        if k > 0 {
            buf.extend_from_slice(sep);
        }
        let v = get_at(vm, o, k)?;
        if v.is_nullish() {
            continue;
        }
        if v.is_smi() && locale.is_none() {
            push_smi(&mut buf, v.as_smi());
            continue;
        }
        let s = if let Some(la) = locale {
            let f = vm.get_v(v, lk)?;
            let r = vm.call(f, v, &la)?;
            vm.to_string(r)?
        } else {
            vm.to_string(v)?
        };
        push_chars(vm, &mut buf, s);
    }
    Ok(vm.new_str16(&buf))
}

fn join_common(vm: &mut Vm, o: Value, len: u64, sep: &[u16], locale: Option<[Value; 2]>) -> R<Value> {
    if !join_enter(vm, o) {
        return Ok(vm.atoms.empty);
    }
    let r = join_impl(vm, o, len, sep, locale);
    let n = vm.roots.len();
    vm.roots.truncate(n - 2);
    r
}

fn join(vm: &mut Vm, this: Value, args: &[Value]) -> R<Value> {
    let o = this_obj(vm, this, "Array.prototype.join")?;
    let len = len_of(vm, o)?;
    let s = arg(args, 0);
    let sep = JoinSeparator::from_value(vm, s)?;
    join_common(vm, o, len, sep.as_slice(), None)
}

fn to_locale_string(vm: &mut Vm, this: Value, args: &[Value]) -> R<Value> {
    let o = this_obj(vm, this, "Array.prototype.toLocaleString")?;
    let len = len_of(vm, o)?;
    join_common(vm, o, len, &[b',' as u16], Some([arg(args, 0), arg(args, 1)]))
}

pub fn to_string(vm: &mut Vm, this: Value, _args: &[Value]) -> R<Value> {
    let o = this_obj(vm, this, "Array.prototype.toString")?;
    let jk = vm.atoms.join;
    let f = vm.get(o, jk, o)?;
    if vm.is_callable(f) {
        return vm.call(f, o, &[]);
    }
    crate::builtins::object::to_string(vm, o, &[])
}

// ---- 並べ替え ----

/// 安定な併合整列。gt(a, b) は a が b より後ろに来るべきとき true
pub fn merge_sort<T: Copy>(
    vm: &mut Vm,
    v: &mut Vec<T>,
    gt: &mut dyn FnMut(&mut Vm, T, T) -> R<bool>,
) -> R<()> {
    let n = v.len();
    if n < 2 {
        return Ok(());
    }
    const RUN: usize = 8;
    let mut i = 0;
    while i < n {
        let end = (i + RUN).min(n);
        for j in i + 1..end {
            let x = v[j];
            let mut p = j;
            while p > i && gt(vm, v[p - 1], x)? {
                v[p] = v[p - 1];
                p -= 1;
            }
            v[p] = x;
        }
        i = end;
    }
    // 1 ランなら挿入整列で完了。併合用の作業領域は不要。
    if n <= RUN {
        return Ok(());
    }
    let mut a = core::mem::take(v);
    let mut b = a.clone();
    let mut width = RUN;
    while width < n {
        let mut lo = 0;
        while lo < n {
            let mid = (lo + width).min(n);
            let hi = (lo + 2 * width).min(n);
            let (mut i, mut j, mut k) = (lo, mid, lo);
            // すでに整列済みなら複写だけ
            if mid < hi && !gt(vm, a[mid - 1], a[mid])? {
                b[lo..hi].copy_from_slice(&a[lo..hi]);
                lo = hi;
                continue;
            }
            while i < mid && j < hi {
                if gt(vm, a[i], a[j])? {
                    b[k] = a[j];
                    j += 1;
                } else {
                    b[k] = a[i];
                    i += 1;
                }
                k += 1;
            }
            while i < mid {
                b[k] = a[i];
                i += 1;
                k += 1;
            }
            while j < hi {
                b[k] = a[j];
                j += 1;
                k += 1;
            }
            lo = hi;
        }
        core::mem::swap(&mut a, &mut b);
        width *= 2;
    }
    *v = a;
    Ok(())
}

/// 値の並びを整列する（undefined は最後）。比較関数は undefined なら文字列比較
pub fn sort_values(vm: &mut Vm, vals: &mut Vec<Value>, cmp: Value) -> R<()> {
    let base = vm.roots.len();
    for &v in vals.iter() {
        vm.roots.push(v);
    }
    let mut undef = 0usize;
    vals.retain(|&v| {
        if v == Value::UNDEFINED {
            undef += 1;
            false
        } else {
            true
        }
    });
    let r = if cmp == Value::UNDEFINED {
        sort_default(vm, vals)
    } else {
        merge_sort(vm, vals, &mut |vm, a, b| {
            let r = vm.call(cmp, Value::UNDEFINED, &[a, b])?;
            let n = if r.is_smi() { r.as_smi() as f64 } else { vm.to_number(r)? };
            Ok(n > 0.0)
        })
    };
    vm.roots.truncate(base);
    r?;
    for _ in 0..undef {
        vals.push(Value::UNDEFINED);
    }
    Ok(())
}

fn sort_default(vm: &mut Vm, vals: &mut Vec<Value>) -> R<()> {
    let base = vm.roots.len();
    let mut keyed: Vec<(Value, Value)> = Vec::with_capacity(vals.len());
    let mut r = Ok(());
    for &v in vals.iter() {
        match vm.to_string(v) {
            Ok(s) => {
                vm.roots.push(s);
                keyed.push((s, v));
            }
            Err(e) => {
                r = Err(e);
                break;
            }
        }
    }
    if r.is_ok() {
        // 長さと最初の文字が違えば早く決まる。文字列の比較は確保しない
        r = merge_sort(vm, &mut keyed, &mut |vm, a, b| Ok(vm.str_cmp(a.0, b.0) == core::cmp::Ordering::Greater));
    }
    vm.roots.truncate(base);
    r?;
    for (i, k) in keyed.iter().enumerate() {
        vals[i] = k.1;
    }
    Ok(())
}

fn check_cmp(vm: &mut Vm, cmp: Value) -> R<()> {
    if cmp != Value::UNDEFINED && !vm.is_callable(cmp) {
        return Err(vm.type_error("The comparison function must be either a function or undefined"));
    }
    Ok(())
}

fn sort(vm: &mut Vm, this: Value, args: &[Value]) -> R<Value> {
    let cmp = arg(args, 0);
    check_cmp(vm, cmp)?;
    let o = this_obj(vm, this, "Array.prototype.sort")?;
    let len = len_of(vm, o)?;
    let mut vals: Vec<Value> = Vec::new();
    let base = vm.roots.len();
    for k in 0..len {
        if let Some(v) = get_opt(vm, o, k)? {
            vm.roots.push(v);
            vals.push(v);
        }
    }
    vm.roots.truncate(base);
    sort_values(vm, &mut vals, cmp)?;
    let base = vm.roots.len();
    for &v in vals.iter() {
        vm.roots.push(v);
    }
    let n = vals.len() as u64;
    let r = (|| {
        for (i, &v) in vals.iter().enumerate() {
            put_at(vm, o, i as u64, v)?;
        }
        for k in n..len {
            del_at(vm, o, k)?;
        }
        Ok(())
    })();
    vm.roots.truncate(base);
    r?;
    Ok(o)
}

// ---- 変更しない版 ----

fn to_reversed(vm: &mut Vm, this: Value, _args: &[Value]) -> R<Value> {
    let o = this_obj(vm, this, "Array.prototype.toReversed")?;
    let len = len_of(vm, o)?;
    let a = array_create(vm, len, Value(0))?;
    vm.roots.push(a);
    let r = (|| {
        for k in 0..len {
            let v = get_at(vm, o, len - 1 - k)?;
            create_at(vm, a, k, v)?;
        }
        Ok(())
    })();
    vm.roots.pop();
    r?;
    Ok(a)
}

fn to_sorted(vm: &mut Vm, this: Value, args: &[Value]) -> R<Value> {
    let cmp = arg(args, 0);
    check_cmp(vm, cmp)?;
    let o = this_obj(vm, this, "Array.prototype.toSorted")?;
    let len = len_of(vm, o)?;
    let a = array_create(vm, len, Value(0))?;
    vm.roots.push(a);
    let r = (|| {
        let mut vals: Vec<Value> = Vec::with_capacity(len as usize);
        let base = vm.roots.len();
        for k in 0..len {
            let v = get_at(vm, o, k)?;
            vm.roots.push(v);
            vals.push(v);
        }
        let r = sort_values(vm, &mut vals, cmp);
        if r.is_ok() {
            for (i, &v) in vals.iter().enumerate() {
                create_at(vm, a, i as u64, v)?;
            }
        }
        vm.roots.truncate(base);
        r
    })();
    vm.roots.pop();
    r?;
    Ok(a)
}

fn to_spliced(vm: &mut Vm, this: Value, args: &[Value]) -> R<Value> {
    let o = this_obj(vm, this, "Array.prototype.toSpliced")?;
    let len = len_of(vm, o)?;
    let start = rel(vm, arg(args, 0), len, 0)?;
    let items: &[Value] = if args.len() > 2 { &args[2..] } else { &[] };
    let skip = if args.is_empty() {
        0
    } else if args.len() == 1 {
        len - start
    } else {
        let n = vm.to_integer_or_infinity(args[1])?;
        n.max(0.0).min((len - start) as f64) as u64
    };
    let newlen = len + items.len() as u64 - skip;
    if newlen > MAX_LEN {
        return Err(vm.type_error("Invalid array length"));
    }
    let a = array_create(vm, newlen, Value(0))?;
    vm.roots.push(a);
    let r = (|| {
        let mut i = 0u64;
        for k in 0..start {
            let v = get_at(vm, o, k)?;
            create_at(vm, a, i, v)?;
            i += 1;
        }
        for &v in items {
            create_at(vm, a, i, v)?;
            i += 1;
        }
        for k in start + skip..len {
            let v = get_at(vm, o, k)?;
            create_at(vm, a, i, v)?;
            i += 1;
        }
        Ok(())
    })();
    vm.roots.pop();
    r?;
    Ok(a)
}

fn with(vm: &mut Vm, this: Value, args: &[Value]) -> R<Value> {
    let o = this_obj(vm, this, "Array.prototype.with")?;
    let len = len_of(vm, o)?;
    let rel_i = vm.to_integer_or_infinity(arg(args, 0))?;
    let actual = if rel_i >= 0.0 { rel_i } else { len as f64 + rel_i };
    if actual >= len as f64 || actual < 0.0 {
        let s = vm.to_rust_string(arg(args, 0))?;
        return Err(vm.range_error(&format!("Invalid index : {}", s)));
    }
    let a = array_create(vm, len, Value(0))?;
    vm.roots.push(a);
    let r = (|| {
        for k in 0..len {
            let v = if k == actual as u64 { arg(args, 1) } else { get_at(vm, o, k)? };
            create_at(vm, a, k, v)?;
        }
        Ok(())
    })();
    vm.roots.pop();
    r?;
    Ok(a)
}

// ---- タグつきテンプレート ----

/// タグつきテンプレートの文字列の配列（凍結して raw をつける）
pub fn template_object(vm: &mut Vm, cooked: &[Value], raw: &[Value]) -> Value {
    let r = vm.array_from(raw);
    vm.roots.push(r);
    let c = vm.array_from(cooked);
    vm.roots.push(c);
    let rk = vm.atoms.raw;
    vm.put(c, rk, r, 0);
    for o in [r, c] {
        let _ = vm.prevent_extensions(o);
        // すべて書き込めず変えられなく
        let n = vm.array_length(o);
        for i in 0..n {
            let _ = vm.define_own(o, Value::smi(i as i32), crate::object::Desc { writable: Some(false), configurable: Some(false), ..Default::default() });
        }
        let lk = vm.atoms.length;
        let _ = vm.define_own(o, lk, crate::object::Desc { writable: Some(false), ..Default::default() });
    }
    vm.roots.truncate(vm.roots.len() - 2);
    c
}
