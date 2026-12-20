//! Map と Set
//!
//! 表（ヒープの Array）: [count][used][cap][hashcap][next][(key, value) × cap][index × hashcap]。
//! - 項目は挿入順に並べる。消した項目は key を HOLE にする（used は減らない）
//! - index は開番地法。0 は空、正は項目番号 + 1、-1 は消した印
//! - 表を作り直したら、古い表の next に新しい表を入れる。反復子は古い表の HOLE を数えて位置を直す
//! - キーは SameValueZero。数は Smi にそろえて（-0 は +0、整数の double は Smi）から比べる
//!
//! 反復子（Iterator 種類）の固定フィールド: [表][項目番号][種類]。種類は Map 4..6、Set 8..10（+0 値、+1 キー、+2 組）。
//! WeakMap・WeakSet（weak.rs）も同じ表を ARRAY_WEAK つきで使う。

use super::{accessor_key, arg, ctor, iter_result, method};
use crate::heap::{ARRAY_WEAK, Kind};
use crate::object::R;
use crate::shape::{CONFIGURABLE, ObjKind, WRITABLE};
use crate::value::Value;
use crate::vm::Vm;
use alloc::format;
use alloc::string::String;

pub const T_COUNT: u32 = 0;
pub const T_USED: u32 = 1;
pub const T_CAP: u32 = 2;
pub const T_HASHCAP: u32 = 3;
pub const T_NEXT: u32 = 4;
pub const T_ENTRIES: u32 = 5;

const MAP_ITER: i32 = 4;
const SET_ITER: i32 = 8;

// ---- 表 ----

#[inline(always)]
fn geti(vm: &Vm, t: Value, i: u32) -> u32 {
    vm.array_get(t, i).as_smi() as u32
}
#[inline(always)]
fn seti(vm: &mut Vm, t: Value, i: u32, n: u32) {
    vm.array_set(t, i, Value::smi(n as i32))
}

pub fn table_new(vm: &mut Vm, cap: u32, weak: bool) -> Value {
    let cap = cap.max(4).next_power_of_two();
    let hashcap = cap * 2;
    let t = vm.alloc_array((T_ENTRIES + 2 * cap + hashcap) as usize);
    seti(vm, t, T_CAP, cap);
    seti(vm, t, T_HASHCAP, hashcap);
    vm.array_set(t, T_NEXT, Value::UNDEFINED);
    if weak {
        vm.heap.set_flags(t, ARRAY_WEAK);
    }
    t
}

#[inline(always)]
fn mix(x: u32) -> u32 {
    let h = x.wrapping_mul(0x9e37_79b1);
    h ^ (h >> 15)
}

const C_ID: u8 = 0;
const C_STR: u8 = 1;
const C_NUM: u8 = 2;
const C_BIG: u8 = 3;

#[inline(always)]
fn class_of(vm: &Vm, key: Value) -> u8 {
    if key.is_smi() {
        return C_ID;
    }
    match vm.heap.kind(key) {
        Kind::Str1 | Kind::Str2 | Kind::Cons => C_STR,
        Kind::Number => C_NUM,
        Kind::BigInt => C_BIG,
        _ => C_ID,
    }
}

pub fn key_hash(vm: &mut Vm, key: Value, class: u8) -> u32 {
    if key.is_smi() {
        return mix(key.0 >> 1);
    }
    match class {
        C_STR => mix(vm.str_hash(key)),
        C_NUM => {
            let f = vm.num(key);
            if f.is_nan() {
                return mix(0x7ff8);
            }
            let b = f.to_bits();
            mix((b >> 32) as u32 ^ (b as u32).wrapping_mul(31))
        }
        C_BIG => {
            let n = vm.heap.r32(key.off() + 4) & 0x7fff_ffff;
            let mut h = vm.heap.r32(key.off() + 4);
            for i in 0..n * 2 {
                h = mix(h ^ vm.heap.r32(key.off() + 8 + 4 * i));
            }
            h
        }
        _ => mix(key.0 >> 3),
    }
}

/// キーをそろえる（-0 は +0、Smi で表せる数は Smi）
#[inline(always)]
pub fn norm(vm: &Vm, key: Value) -> Value {
    if key.is_smi() || vm.heap.kind(key) != Kind::Number {
        return key;
    }
    let f = vm.num(key);
    if f == 0.0 {
        return Value::smi(0);
    }
    let i = f as i32;
    if i as f64 == f {
        if let Some(v) = Value::try_smi(i as i64) {
            return v;
        }
    }
    key
}

#[cold]
fn slow_eq(vm: &mut Vm, k: Value, key: Value, class: u8) -> bool {
    match class {
        C_STR => matches!(vm.heap.kind(k), Kind::Str1 | Kind::Str2 | Kind::Cons) && vm.str_eq(k, key),
        C_NUM => {
            vm.heap.kind(k) == Kind::Number && {
                let (x, y) = (vm.num(k), vm.num(key));
                x == y || (x.is_nan() && y.is_nan())
            }
        }
        _ => vm.heap.kind(k) == Kind::BigInt && vm.strict_eq(k, key),
    }
}

/// キーを探す（key は norm 済み）。(項目番号, index の位置)
pub fn find(vm: &mut Vm, t: Value, key: Value) -> Option<(u32, u32)> {
    let cap = geti(vm, t, T_CAP);
    let mask = geti(vm, t, T_HASHCAP) - 1;
    let class = class_of(vm, key);
    let base = T_ENTRIES + 2 * cap;
    let mut i = key_hash(vm, key, class) & mask;
    loop {
        let e = vm.array_get(t, base + i).as_smi();
        if e == 0 {
            return None;
        }
        if e > 0 {
            let k = vm.array_get(t, T_ENTRIES + 2 * (e as u32 - 1));
            if k == key || (class != C_ID && !k.is_smi() && slow_eq(vm, k, key, class)) {
                return Some((e as u32 - 1, i));
            }
        }
        i = (i + 1) & mask;
    }
}

#[inline(always)]
pub fn entry_key(vm: &Vm, t: Value, e: u32) -> Value {
    vm.array_get(t, T_ENTRIES + 2 * e)
}
#[inline(always)]
pub fn entry_value(vm: &Vm, t: Value, e: u32) -> Value {
    vm.array_get(t, T_ENTRIES + 2 * e + 1)
}

/// 空いている所へ入れる（キーがまだないこと、空きがあること）
fn append(vm: &mut Vm, t: Value, key: Value, val: Value) {
    let used = geti(vm, t, T_USED);
    let cap = geti(vm, t, T_CAP);
    let mask = geti(vm, t, T_HASHCAP) - 1;
    vm.array_set(t, T_ENTRIES + 2 * used, key);
    vm.array_set(t, T_ENTRIES + 2 * used + 1, val);
    let class = class_of(vm, key);
    let base = T_ENTRIES + 2 * cap;
    let mut i = key_hash(vm, key, class) & mask;
    while vm.array_get(t, base + i).as_smi() > 0 {
        i = (i + 1) & mask;
    }
    seti(vm, t, base + i, used + 1);
    let count = geti(vm, t, T_COUNT);
    seti(vm, t, T_COUNT, count + 1);
    seti(vm, t, T_USED, used + 1);
}

/// 生きている項目だけを新しい表へ移す。古い表には新しい表を覚えさせる（反復子のため）
fn rebuild(vm: &mut Vm, t: Value, newcap: u32) -> Value {
    let weak = vm.heap.flags(t) & ARRAY_WEAK != 0;
    // 確保で GC が起きうる。移すのは確保の後（弱い表は GC が古い表の死んだキーを消す）
    let nt = table_new(vm, newcap, weak);
    let used = geti(vm, t, T_USED);
    for e in 0..used {
        let k = entry_key(vm, t, e);
        if k != Value::HOLE {
            let v = entry_value(vm, t, e);
            append(vm, nt, k, v);
        }
    }
    vm.array_set(t, T_NEXT, nt);
    nt
}

fn resized_cap(count: u32) -> u32 {
    (count + count / 2 + 1).max(4).next_power_of_two()
}

/// 表に足す・書き換える。作り直したら holder の表を差し替える
pub fn table_set(vm: &mut Vm, holder: Value, key: Value, val: Value) {
    let key = norm(vm, key);
    let mut t = vm.fixed(holder, 0);
    if let Some((e, _)) = find(vm, t, key) {
        vm.array_set(t, T_ENTRIES + 2 * e + 1, val);
        return;
    }
    if geti(vm, t, T_USED) >= geti(vm, t, T_CAP) {
        let (count, cap) = (geti(vm, t, T_COUNT), geti(vm, t, T_CAP));
        let newcap = if count * 4 >= cap * 3 { cap * 2 } else { resized_cap(count) };
        t = rebuild(vm, t, newcap);
        vm.set_fixed(holder, 0, t);
    }
    append(vm, t, key, val);
}

pub fn table_delete(vm: &mut Vm, holder: Value, key: Value) -> bool {
    let key = norm(vm, key);
    let t = vm.fixed(holder, 0);
    let Some((e, slot)) = find(vm, t, key) else { return false };
    let cap = geti(vm, t, T_CAP);
    vm.array_set(t, T_ENTRIES + 2 * e, Value::HOLE);
    vm.array_set(t, T_ENTRIES + 2 * e + 1, Value::UNDEFINED);
    vm.array_set(t, T_ENTRIES + 2 * cap + slot, Value::smi(-1));
    let count = geti(vm, t, T_COUNT) - 1;
    seti(vm, t, T_COUNT, count);
    if cap > 8 && count * 4 < cap {
        let nt = rebuild(vm, t, resized_cap(count));
        vm.set_fixed(holder, 0, nt);
    }
    true
}

pub fn table_clear(vm: &mut Vm, holder: Value) {
    let t = vm.fixed(holder, 0);
    let used = geti(vm, t, T_USED);
    if used == 0 {
        return;
    }
    let weak = vm.heap.flags(t) & ARRAY_WEAK != 0;
    let nt = table_new(vm, 4, weak);
    // 古い表は全部消した形にして、反復子が先頭へ戻れるようにする
    let used = geti(vm, t, T_USED);
    for e in 0..used {
        vm.array_set(t, T_ENTRIES + 2 * e, Value::HOLE);
        vm.array_set(t, T_ENTRIES + 2 * e + 1, Value::UNDEFINED);
    }
    vm.array_set(t, T_NEXT, nt);
    vm.set_fixed(holder, 0, nt);
}

/// 次の生きている項目へ進む。表が作り直されていれば新しい表と位置に直す。None は終わり
pub fn advance(vm: &Vm, t: &mut Value, idx: &mut u32) -> Option<u32> {
    loop {
        let nx = vm.array_get(*t, T_NEXT);
        if nx == Value::UNDEFINED {
            break;
        }
        let lim = (*idx).min(geti(vm, *t, T_USED));
        let holes = (0..lim).filter(|&e| entry_key(vm, *t, e) == Value::HOLE).count() as u32;
        *idx -= holes;
        *t = nx;
    }
    let used = geti(vm, *t, T_USED);
    while *idx < used {
        if entry_key(vm, *t, *idx) != Value::HOLE {
            return Some(*idx);
        }
        *idx += 1;
    }
    None
}

// ---- 共通の補助 ----

/// iterable を回して値ごとに f を呼ぶ。f が失敗したら反復子を閉じる
pub fn iterate(vm: &mut Vm, iterable: Value, f: &mut dyn FnMut(&mut Vm, Value) -> R<()>) -> R<()> {
    if vm.is_array(iterable) && vm.array_iteration_is_pristine(iterable) {
        let vals = vm.array_values(iterable);
        let n = vm.roots.len();
        vm.roots.extend_from_slice(&vals);
        let mut r = Ok(());
        for v in vals {
            r = f(vm, v);
            if r.is_err() {
                break;
            }
        }
        vm.roots.truncate(n);
        return r;
    }
    let (it, next) = vm.get_iterator(iterable, false)?;
    let n = vm.roots.len();
    vm.roots.push(it);
    vm.roots.push(next);
    let r = loop {
        let res = match vm.call(next, it, &[]) {
            Ok(r) => r,
            Err(e) => break Err(e),
        };
        if !vm.heap_is_object(res) {
            let d = describe_plain(vm, res);
            break Err(vm.type_error(&format!("Iterator result {} is not an object", d)));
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
        let v = match vm.get(res, vk, res) {
            Ok(v) => v,
            Err(e) => break Err(e),
        };
        vm.roots.push(v);
        let r = f(vm, v);
        vm.roots.pop();
        if let Err(e) = r {
            let _ = vm.iterator_close(it);
            break Err(e);
        }
    };
    vm.roots.truncate(n);
    r
}

/// V8 のエラー文での値の書き方（文字列は引用符なし、オブジェクトは #<名前>）
pub fn describe_plain(vm: &mut Vm, v: Value) -> String {
    if vm.heap_is_object(v) {
        if vm.is_array(v) {
            return String::from("[object Array]");
        }
        if vm.is_callable(v) {
            let n = vm.function_name(v);
            let n = if vm.is_string(n) { vm.to_rust(n) } else { String::new() };
            return format!("function {}", n);
        }
        let ck = vm.atoms.constructor;
        if let Ok(c) = vm.get(v, ck, v) {
            if vm.heap_is_object(c) {
                let nk = vm.atoms.name;
                if let Ok(n) = vm.get(c, nk, c) {
                    if vm.is_string(n) && vm.str_len(n) > 0 {
                        return format!("#<{}>", vm.to_rust(n));
                    }
                }
            }
        }
        return String::from("#<Object>");
    }
    if vm.is_symbol(v) {
        let d = vm.fixed_symbol_description(v);
        return format!("Symbol({})", d);
    }
    match vm.to_string(v) {
        Ok(s) => vm.to_rust(s),
        Err(_) => String::from("?"),
    }
}

impl Vm {
    fn fixed_symbol_description(&mut self, s: Value) -> String {
        let d = self.heap.rv(s.off() + 4);
        if self.is_string(d) { self.to_rust(d) } else { String::new() }
    }
}

#[cold]
pub fn incompatible(vm: &mut Vm, what: &str, this: Value) -> Value {
    let d = describe_plain(vm, this);
    vm.type_error(&format!("Method {} called on incompatible receiver {}", what, d))
}

#[inline(always)]
fn recv(vm: &mut Vm, this: Value, kind: ObjKind, what: &str) -> R<Value> {
    if vm.heap_is_object(this) && vm.obj_kind(this) == kind {
        Ok(this)
    } else {
        Err(incompatible(vm, what, this))
    }
}

#[cold]
fn not_function(vm: &mut Vm, v: Value) -> Value {
    let d = if vm.is_string(v) {
        let s = vm.to_rust(v);
        format!("\"{}\"", s)
    } else {
        describe_plain(vm, v)
    };
    vm.type_error(&format!("{} is not a function", d))
}

/// f が組み込みの関数 native のままか
pub fn is_native(vm: &Vm, f: Value, native: crate::vm::NativeFn) -> bool {
    vm.heap_is_object(f)
        && vm.obj_kind(f) == ObjKind::Native
        && vm.natives[vm.native_index_of(f)].f as usize == native as usize
}

fn new_collection(vm: &mut Vm, kind: ObjKind, proto: Value) -> Value {
    let s = vm.root_shape(kind, proto, 0);
    let o = vm.new_object(s);
    let t = table_new(vm, 4, false);
    vm.set_fixed(o, 0, t);
    o
}

// ---- Map ----

pub fn init(vm: &mut Vm) {
    let op = vm.intr.object_proto;
    let tag = vm.atoms.sym_to_string_tag;
    let iter = vm.atoms.sym_iterator;
    let sp = vm.atoms.sym_species;
    let species_key = sp;
    let size_key = vm.intern_str("size");

    // Map
    let mp = vm.new_plain_with(op, 0);
    vm.intr.map_proto = mp;
    let c = ctor(vm, "Map", 0, map_ctor, mp);
    method(vm, c, "groupBy", 2, map_group_by);
    accessor_key(vm, c, species_key, "get [Symbol.species]", Some(species), None);
    method(vm, mp, "get", 1, map_get);
    method(vm, mp, "set", 2, map_set);
    method(vm, mp, "getOrInsert", 2, map_get_or_insert);
    method(vm, mp, "getOrInsertComputed", 2, map_get_or_insert_computed);
    method(vm, mp, "has", 1, map_has);
    method(vm, mp, "delete", 1, map_delete);
    method(vm, mp, "clear", 0, map_clear);
    let entries = method(vm, mp, "entries", 0, map_entries);
    method(vm, mp, "forEach", 1, map_for_each);
    method(vm, mp, "keys", 0, map_keys);
    accessor_key(vm, mp, size_key, "get size", Some(map_size), None);
    method(vm, mp, "values", 0, map_values);
    vm.put(mp, iter, entries, WRITABLE | CONFIGURABLE);
    let n = vm.new_str("Map");
    vm.put(mp, tag, n, CONFIGURABLE);

    let ip = vm.intr.iterator_proto;
    let mip = vm.new_plain_with(ip, 0);
    vm.intr.map_iterator_proto = mip;
    method(vm, mip, "next", 0, map_iter_next);
    let n = vm.new_str("Map Iterator");
    vm.put(mip, tag, n, CONFIGURABLE);

    // Set
    let sp_ = vm.new_plain_with(op, 0);
    vm.intr.set_proto = sp_;
    let c = ctor(vm, "Set", 0, set_ctor, sp_);
    accessor_key(vm, c, species_key, "get [Symbol.species]", Some(species), None);
    method(vm, sp_, "has", 1, set_has);
    method(vm, sp_, "add", 1, set_add);
    method(vm, sp_, "delete", 1, set_delete);
    method(vm, sp_, "clear", 0, set_clear);
    method(vm, sp_, "entries", 0, set_entries);
    method(vm, sp_, "forEach", 1, set_for_each);
    accessor_key(vm, sp_, size_key, "get size", Some(set_size), None);
    let values = method(vm, sp_, "values", 0, set_values);
    vm.put_str(sp_, "keys", values, WRITABLE | CONFIGURABLE);
    vm.put(sp_, iter, values, WRITABLE | CONFIGURABLE);
    method(vm, sp_, "union", 1, set_union);
    method(vm, sp_, "intersection", 1, set_intersection);
    method(vm, sp_, "difference", 1, set_difference);
    method(vm, sp_, "symmetricDifference", 1, set_symmetric_difference);
    method(vm, sp_, "isSubsetOf", 1, set_is_subset_of);
    method(vm, sp_, "isSupersetOf", 1, set_is_superset_of);
    method(vm, sp_, "isDisjointFrom", 1, set_is_disjoint_from);
    let n = vm.new_str("Set");
    vm.put(sp_, tag, n, CONFIGURABLE);

    let sip = vm.new_plain_with(ip, 0);
    vm.intr.set_iterator_proto = sip;
    method(vm, sip, "next", 0, set_iter_next);
    let n = vm.new_str("Set Iterator");
    vm.put(sip, tag, n, CONFIGURABLE);
}

fn species(_vm: &mut Vm, this: Value, _args: &[Value]) -> R<Value> {
    Ok(this)
}

fn map_ctor(vm: &mut Vm, this: Value, args: &[Value]) -> R<Value> {
    if this != Value::HOLE {
        return Err(vm.type_error("Constructor Map requires 'new'"));
    }
    let nt = vm.native_new_target;
    let proto = vm.proto_from_ctor(nt, |vm| vm.intr.map_proto)?;
    let m = new_collection(vm, ObjKind::Map, proto);
    let it = arg(args, 0);
    if it.is_nullish() {
        return Ok(m);
    }
    let sk = vm.atoms.set;
    let adder = vm.get(m, sk, m)?;
    if !vm.is_callable(adder) {
        let d = describe_plain(vm, adder);
        return Err(vm.type_error(&format!("'{}' returned for property 'set' of object '#<Map>' is not a function", d)));
    }
    let fast = is_native(vm, adder, map_set);
    iterate(vm, it, &mut |vm, item| {
        if !vm.heap_is_object(item) {
            let d = describe_plain(vm, item);
            return Err(vm.type_error(&format!("Iterator value {} is not an entry object", d)));
        }
        let k0 = vm.index_key(0);
        let k = vm.get(item, k0, item)?;
        vm.roots.push(k);
        let k1 = vm.index_key(1);
        let v = vm.get(item, k1, item);
        vm.roots.pop();
        let v = v?;
        if fast {
            table_set(vm, m, k, v);
        } else {
            vm.call(adder, m, &[k, v])?;
        }
        Ok(())
    })?;
    Ok(m)
}

fn map_group_by(vm: &mut Vm, _this: Value, args: &[Value]) -> R<Value> {
    let (items, cb) = (arg(args, 0), arg(args, 1));
    if items.is_nullish() {
        let d = describe_plain(vm, items);
        return Err(vm.type_error(&format!("{} is not iterable", d)));
    }
    if !vm.is_callable(cb) {
        return Err(not_function(vm, cb));
    }
    let mp = vm.intr.map_proto;
    let m = new_collection(vm, ObjKind::Map, mp);
    let mut k = 0;
    iterate(vm, items, &mut |vm, v| {
        let key = vm.call(cb, Value::UNDEFINED, &[v, Value::smi(k)])?;
        k += 1;
        let key = norm(vm, key);
        let t = vm.fixed(m, 0);
        let group = match find(vm, t, key) {
            Some((e, _)) => entry_value(vm, t, e),
            None => {
                vm.roots.push(key);
                let a = vm.new_array(0);
                vm.roots.push(a);
                table_set(vm, m, key, a);
                vm.roots.truncate(vm.roots.len() - 2);
                a
            }
        };
        vm.array_push(group, v);
        Ok(())
    })?;
    Ok(m)
}

fn map_get(vm: &mut Vm, this: Value, args: &[Value]) -> R<Value> {
    let m = recv(vm, this, ObjKind::Map, "Map.prototype.get")?;
    let t = vm.fixed(m, 0);
    let key = norm(vm, arg(args, 0));
    Ok(match find(vm, t, key) {
        Some((e, _)) => entry_value(vm, t, e),
        None => Value::UNDEFINED,
    })
}

fn map_set(vm: &mut Vm, this: Value, args: &[Value]) -> R<Value> {
    let m = recv(vm, this, ObjKind::Map, "Map.prototype.set")?;
    table_set(vm, m, arg(args, 0), arg(args, 1));
    Ok(m)
}

fn map_get_or_insert(vm: &mut Vm, this: Value, args: &[Value]) -> R<Value> {
    let m = recv(vm, this, ObjKind::Map, "Map.prototype.getOrInsert")?;
    let t = vm.fixed(m, 0);
    let key = norm(vm, arg(args, 0));
    if let Some((e, _)) = find(vm, t, key) {
        return Ok(entry_value(vm, t, e));
    }
    let v = arg(args, 1);
    table_set(vm, m, key, v);
    Ok(v)
}

fn map_get_or_insert_computed(vm: &mut Vm, this: Value, args: &[Value]) -> R<Value> {
    let m = recv(vm, this, ObjKind::Map, "Map.prototype.getOrInsertComputed")?;
    let f = arg(args, 1);
    if !vm.is_callable(f) {
        return Err(not_function(vm, f));
    }
    let t = vm.fixed(m, 0);
    let key = norm(vm, arg(args, 0));
    if let Some((e, _)) = find(vm, t, key) {
        return Ok(entry_value(vm, t, e));
    }
    vm.roots.push(m);
    vm.roots.push(key);
    let v = vm.call(f, Value::UNDEFINED, &[key]);
    vm.roots.pop();
    vm.roots.pop();
    let v = v?;
    table_set(vm, m, key, v);
    Ok(v)
}

fn map_has(vm: &mut Vm, this: Value, args: &[Value]) -> R<Value> {
    let m = recv(vm, this, ObjKind::Map, "Map.prototype.has")?;
    let t = vm.fixed(m, 0);
    let key = norm(vm, arg(args, 0));
    Ok(Value::bool(find(vm, t, key).is_some()))
}

fn map_delete(vm: &mut Vm, this: Value, args: &[Value]) -> R<Value> {
    let m = recv(vm, this, ObjKind::Map, "Map.prototype.delete")?;
    Ok(Value::bool(table_delete(vm, m, arg(args, 0))))
}

fn map_clear(vm: &mut Vm, this: Value, _args: &[Value]) -> R<Value> {
    let m = recv(vm, this, ObjKind::Map, "Map.prototype.clear")?;
    table_clear(vm, m);
    Ok(Value::UNDEFINED)
}

fn map_size(vm: &mut Vm, this: Value, _args: &[Value]) -> R<Value> {
    let m = recv(vm, this, ObjKind::Map, "get Map.prototype.size")?;
    let t = vm.fixed(m, 0);
    Ok(vm.array_get(t, T_COUNT))
}

fn map_for_each(vm: &mut Vm, this: Value, args: &[Value]) -> R<Value> {
    let m = recv(vm, this, ObjKind::Map, "Map.prototype.forEach")?;
    let cb = arg(args, 0);
    if !vm.is_callable(cb) {
        return Err(not_function(vm, cb));
    }
    let this_arg = arg(args, 1);
    let mut t = vm.fixed(m, 0);
    let mut idx = 0;
    while let Some(e) = advance(vm, &mut t, &mut idx) {
        idx = e + 1;
        let (k, v) = (entry_key(vm, t, e), entry_value(vm, t, e));
        vm.call(cb, this_arg, &[v, k, m])?;
    }
    Ok(Value::UNDEFINED)
}

fn new_iter(vm: &mut Vm, coll: Value, proto: Value, kind: i32) -> Value {
    let t = vm.fixed(coll, 0);
    let s = vm.root_shape(ObjKind::Iterator, proto, 0);
    let it = vm.new_object(s);
    vm.set_fixed(it, 0, t);
    vm.set_fixed(it, 1, Value::smi(0));
    vm.set_fixed(it, 2, Value::smi(kind));
    it
}

fn map_entries(vm: &mut Vm, this: Value, _args: &[Value]) -> R<Value> {
    let m = recv(vm, this, ObjKind::Map, "Map.prototype.entries")?;
    let p = vm.intr.map_iterator_proto;
    Ok(new_iter(vm, m, p, MAP_ITER + 2))
}
fn map_keys(vm: &mut Vm, this: Value, _args: &[Value]) -> R<Value> {
    let m = recv(vm, this, ObjKind::Map, "Map.prototype.keys")?;
    let p = vm.intr.map_iterator_proto;
    Ok(new_iter(vm, m, p, MAP_ITER + 1))
}
fn map_values(vm: &mut Vm, this: Value, _args: &[Value]) -> R<Value> {
    let m = recv(vm, this, ObjKind::Map, "Map.prototype.values")?;
    let p = vm.intr.map_iterator_proto;
    Ok(new_iter(vm, m, p, MAP_ITER))
}

/// 反復子を 1 つ進める。None は終わり
pub fn iter_step(vm: &mut Vm, it: Value, base: i32) -> Option<Value> {
    let mut t = vm.fixed(it, 0);
    if t == Value::UNDEFINED {
        return None;
    }
    let mut idx = vm.fixed(it, 1).as_smi() as u32;
    let kind = vm.fixed(it, 2).as_smi() - base;
    match advance(vm, &mut t, &mut idx) {
        None => {
            vm.set_fixed(it, 0, Value::UNDEFINED);
            None
        }
        Some(e) => {
            vm.set_fixed(it, 0, t);
            vm.set_fixed(it, 1, Value::smi(e as i32 + 1));
            let k = entry_key(vm, t, e);
            Some(match kind {
                1 => k,
                0 if base == MAP_ITER => entry_value(vm, t, e),
                0 => k,
                _ if base == MAP_ITER => {
                    let v = entry_value(vm, t, e);
                    vm.array_from(&[k, v])
                }
                _ => vm.array_from(&[k, k]),
            })
        }
    }
}

fn iter_next(vm: &mut Vm, this: Value, base: i32, what: &str) -> R<Value> {
    if !(vm.heap_is_object(this) && vm.obj_kind(this) == ObjKind::Iterator && {
        let k = vm.fixed(this, 2);
        k.is_smi() && (base..base + 3).contains(&k.as_smi())
    }) {
        return Err(incompatible(vm, what, this));
    }
    match iter_step(vm, this, base) {
        Some(v) => Ok(iter_result(vm, v, false)),
        None => Ok(iter_result(vm, Value::UNDEFINED, true)),
    }
}

fn map_iter_next(vm: &mut Vm, this: Value, _args: &[Value]) -> R<Value> {
    iter_next(vm, this, MAP_ITER, "Map Iterator.prototype.next")
}
fn set_iter_next(vm: &mut Vm, this: Value, _args: &[Value]) -> R<Value> {
    iter_next(vm, this, SET_ITER, "Set Iterator.prototype.next")
}

// ---- Set ----

fn set_ctor(vm: &mut Vm, this: Value, args: &[Value]) -> R<Value> {
    if this != Value::HOLE {
        return Err(vm.type_error("Constructor Set requires 'new'"));
    }
    let nt = vm.native_new_target;
    let proto = vm.proto_from_ctor(nt, |vm| vm.intr.set_proto)?;
    let s = new_collection(vm, ObjKind::Set, proto);
    let it = arg(args, 0);
    if it.is_nullish() {
        return Ok(s);
    }
    let key = vm.intern_str("add");
    let adder = vm.get(s, key, s)?;
    if !vm.is_callable(adder) {
        let d = describe_plain(vm, adder);
        return Err(vm.type_error(&format!("'{}' returned for property 'add' of object '#<Set>' is not a function", d)));
    }
    let fast = is_native(vm, adder, set_add);
    iterate(vm, it, &mut |vm, v| {
        if fast {
            set_insert(vm, s, v);
        } else {
            vm.call(adder, s, &[v])?;
        }
        Ok(())
    })?;
    Ok(s)
}

#[inline]
fn set_insert(vm: &mut Vm, s: Value, v: Value) {
    table_set(vm, s, v, Value::UNDEFINED)
}

fn set_add(vm: &mut Vm, this: Value, args: &[Value]) -> R<Value> {
    let s = recv(vm, this, ObjKind::Set, "Set.prototype.add")?;
    let v = norm(vm, arg(args, 0));
    let t = vm.fixed(s, 0);
    if find(vm, t, v).is_none() {
        set_insert(vm, s, v);
    }
    Ok(s)
}

fn set_has(vm: &mut Vm, this: Value, args: &[Value]) -> R<Value> {
    let s = recv(vm, this, ObjKind::Set, "Set.prototype.has")?;
    let t = vm.fixed(s, 0);
    let key = norm(vm, arg(args, 0));
    Ok(Value::bool(find(vm, t, key).is_some()))
}

fn set_delete(vm: &mut Vm, this: Value, args: &[Value]) -> R<Value> {
    let s = recv(vm, this, ObjKind::Set, "Set.prototype.delete")?;
    Ok(Value::bool(table_delete(vm, s, arg(args, 0))))
}

fn set_clear(vm: &mut Vm, this: Value, _args: &[Value]) -> R<Value> {
    let s = recv(vm, this, ObjKind::Set, "Set.prototype.clear")?;
    table_clear(vm, s);
    Ok(Value::UNDEFINED)
}

fn set_size(vm: &mut Vm, this: Value, _args: &[Value]) -> R<Value> {
    let s = recv(vm, this, ObjKind::Set, "get Set.prototype.size")?;
    let t = vm.fixed(s, 0);
    Ok(vm.array_get(t, T_COUNT))
}

fn set_for_each(vm: &mut Vm, this: Value, args: &[Value]) -> R<Value> {
    let s = recv(vm, this, ObjKind::Set, "Set.prototype.forEach")?;
    let cb = arg(args, 0);
    if !vm.is_callable(cb) {
        return Err(not_function(vm, cb));
    }
    let this_arg = arg(args, 1);
    let mut t = vm.fixed(s, 0);
    let mut idx = 0;
    while let Some(e) = advance(vm, &mut t, &mut idx) {
        idx = e + 1;
        let k = entry_key(vm, t, e);
        vm.call(cb, this_arg, &[k, k, s])?;
    }
    Ok(Value::UNDEFINED)
}

fn set_entries(vm: &mut Vm, this: Value, _args: &[Value]) -> R<Value> {
    let s = recv(vm, this, ObjKind::Set, "Set.prototype.entries")?;
    let p = vm.intr.set_iterator_proto;
    Ok(new_iter(vm, s, p, SET_ITER + 2))
}
fn set_values(vm: &mut Vm, this: Value, _args: &[Value]) -> R<Value> {
    let s = recv(vm, this, ObjKind::Set, "Set.prototype.values")?;
    let p = vm.intr.set_iterator_proto;
    Ok(new_iter(vm, s, p, SET_ITER))
}

// ---- Set のメソッド（union など） ----

/// Set Record: 相手の set-like
struct SetRec {
    obj: Value,
    size: f64,
    has: Value,
    keys: Value,
}

/// GetSetRecord
fn set_record(vm: &mut Vm, obj: Value) -> R<SetRec> {
    if !vm.heap_is_object(obj) {
        return Err(vm.type_error("The argument must be an object"));
    }
    let sk = vm.intern_str("size");
    let raw = vm.get(obj, sk, obj)?;
    let num = vm.to_number(raw)?;
    if num.is_nan() {
        return Err(vm.type_error("The 'size' property must be a number"));
    }
    let nv = vm.number(num);
    let size = vm.to_integer_or_infinity(nv)?;
    if size < 0.0 {
        return Err(vm.range_error("The 'size' property must not be negative"));
    }
    let hk = vm.intern_str("has");
    let has = vm.get(obj, hk, obj)?;
    if !vm.is_callable(has) {
        return Err(vm.type_error("The 'has' property must be a function"));
    }
    let kk = vm.intern_str("keys");
    let keys = vm.get(obj, kk, obj)?;
    if !vm.is_callable(keys) {
        return Err(vm.type_error("The 'keys' property must be a function"));
    }
    Ok(SetRec { obj, size, has, keys })
}

/// 相手の keys() の反復子と next
fn keys_iter(vm: &mut Vm, rec: &SetRec) -> R<(Value, Value)> {
    let it = vm.call(rec.keys, rec.obj, &[])?;
    if !vm.heap_is_object(it) {
        return Err(vm.type_error("The 'keys' method must return an object"));
    }
    let nk = vm.atoms.next;
    let next = vm.get(it, nk, it)?;
    Ok((it, next))
}

fn new_set(vm: &mut Vm) -> Value {
    let p = vm.intr.set_proto;
    new_collection(vm, ObjKind::Set, p)
}

fn set_count(vm: &Vm, s: Value) -> f64 {
    let t = vm.fixed(s, 0);
    vm.array_get(t, T_COUNT).as_smi() as f64
}

fn set_contains(vm: &mut Vm, s: Value, v: Value) -> bool {
    let t = vm.fixed(s, 0);
    let v = norm(vm, v);
    find(vm, t, v).is_some()
}

fn copy_set(vm: &mut Vm, s: Value) -> Value {
    let r = new_set(vm);
    vm.roots.push(r);
    let mut t = vm.fixed(s, 0);
    let mut idx = 0;
    while let Some(e) = advance(vm, &mut t, &mut idx) {
        idx = e + 1;
        let k = entry_key(vm, t, e);
        table_set(vm, r, k, Value::UNDEFINED);
    }
    vm.roots.pop();
    r
}

/// 相手の keys() を最後まで回して、値ごとに f を呼ぶ
fn each_key(vm: &mut Vm, rec: &SetRec, f: &mut dyn FnMut(&mut Vm, Value) -> R<()>) -> R<()> {
    let (it, next) = keys_iter(vm, rec)?;
    vm.roots.extend_from_slice(&[it, next]);
    let res = (|| {
        while let Some(v) = super::iterator::step_value(vm, it, next)? {
            vm.roots.push(v);
            let r = f(vm, v);
            vm.roots.pop();
            r?;
        }
        Ok(())
    })();
    vm.roots.truncate(vm.roots.len() - 2);
    res
}

/// 相手の keys() を回して、f が true を返したら反復子を閉じて true を返す
fn any_key(vm: &mut Vm, rec: &SetRec, f: &mut dyn FnMut(&mut Vm, Value) -> bool) -> R<bool> {
    let (it, next) = keys_iter(vm, rec)?;
    vm.roots.extend_from_slice(&[it, next]);
    let res = (|| {
        while let Some(v) = super::iterator::step_value(vm, it, next)? {
            if f(vm, v) {
                vm.iterator_close(it)?;
                return Ok(true);
            }
        }
        Ok(false)
    })();
    vm.roots.truncate(vm.roots.len() - 2);
    res
}

/// this の要素ごとに相手の has を呼ぶ。f(要素, has の結果) が Some を返したら止める
fn each_has(vm: &mut Vm, s: Value, rec: &SetRec, f: &mut dyn FnMut(&mut Vm, Value, bool) -> Option<bool>) -> R<Option<bool>> {
    let mut t = vm.fixed(s, 0);
    let mut idx = 0;
    while let Some(e) = advance(vm, &mut t, &mut idx) {
        idx = e + 1;
        let k = entry_key(vm, t, e);
        vm.roots.push(k);
        let inn = vm.call(rec.has, rec.obj, &[k]);
        vm.roots.pop();
        let inn = vm.to_boolean(inn?);
        if let Some(b) = f(vm, k, inn) {
            return Ok(Some(b));
        }
    }
    Ok(None)
}

fn set_union(vm: &mut Vm, this: Value, args: &[Value]) -> R<Value> {
    let s = recv(vm, this, ObjKind::Set, "Set.prototype.union")?;
    let rec = set_record(vm, arg(args, 0))?;
    let (it, next) = keys_iter(vm, &rec)?;
    vm.roots.extend_from_slice(&[it, next]);
    let r = copy_set(vm, s);
    vm.roots.push(r);
    let out = loop {
        match super::iterator::step_value(vm, it, next) {
            Ok(Some(v)) => table_set(vm, r, v, Value::UNDEFINED),
            Ok(None) => break Ok(r),
            Err(e) => break Err(e),
        }
    };
    vm.roots.truncate(vm.roots.len() - 3);
    out
}

fn set_intersection(vm: &mut Vm, this: Value, args: &[Value]) -> R<Value> {
    let s = recv(vm, this, ObjKind::Set, "Set.prototype.intersection")?;
    let rec = set_record(vm, arg(args, 0))?;
    let r = new_set(vm);
    vm.roots.push(r);
    let res = if set_count(vm, s) <= rec.size {
        each_has(vm, s, &rec, &mut |vm, k, inn| {
            if inn {
                table_set(vm, r, k, Value::UNDEFINED);
            }
            None
        })
        .map(|_| ())
    } else {
        each_key(vm, &rec, &mut |vm, v| {
            if set_contains(vm, s, v) {
                table_set(vm, r, v, Value::UNDEFINED);
            }
            Ok(())
        })
    };
    vm.roots.pop();
    res.map(|_| r)
}

fn set_difference(vm: &mut Vm, this: Value, args: &[Value]) -> R<Value> {
    let s = recv(vm, this, ObjKind::Set, "Set.prototype.difference")?;
    let rec = set_record(vm, arg(args, 0))?;
    let r = copy_set(vm, s);
    vm.roots.push(r);
    let res = if set_count(vm, s) <= rec.size {
        each_has(vm, s, &rec, &mut |vm, k, inn| {
            if inn {
                table_delete(vm, r, k);
            }
            None
        })
        .map(|_| ())
    } else {
        each_key(vm, &rec, &mut |vm, v| {
            table_delete(vm, r, v);
            Ok(())
        })
    };
    vm.roots.pop();
    res.map(|_| r)
}

fn set_symmetric_difference(vm: &mut Vm, this: Value, args: &[Value]) -> R<Value> {
    let s = recv(vm, this, ObjKind::Set, "Set.prototype.symmetricDifference")?;
    let rec = set_record(vm, arg(args, 0))?;
    let (it, next) = keys_iter(vm, &rec)?;
    vm.roots.extend_from_slice(&[it, next]);
    let r = copy_set(vm, s);
    vm.roots.push(r);
    let out = (|| -> R<Value> {
        while let Some(v) = super::iterator::step_value(vm, it, next)? {
            let in_result = set_contains(vm, r, v);
            if set_contains(vm, s, v) {
                if in_result {
                    table_delete(vm, r, v);
                }
            } else if !in_result {
                table_set(vm, r, v, Value::UNDEFINED);
            }
        }
        Ok(r)
    })();
    vm.roots.truncate(vm.roots.len() - 3);
    out
}

fn set_is_subset_of(vm: &mut Vm, this: Value, args: &[Value]) -> R<Value> {
    let s = recv(vm, this, ObjKind::Set, "Set.prototype.isSubsetOf")?;
    let rec = set_record(vm, arg(args, 0))?;
    if set_count(vm, s) > rec.size {
        return Ok(Value::FALSE);
    }
    let missing = each_has(vm, s, &rec, &mut |_, _, inn| (!inn).then_some(true))?;
    Ok(Value::bool(missing.is_none()))
}

fn set_is_superset_of(vm: &mut Vm, this: Value, args: &[Value]) -> R<Value> {
    let s = recv(vm, this, ObjKind::Set, "Set.prototype.isSupersetOf")?;
    let rec = set_record(vm, arg(args, 0))?;
    if set_count(vm, s) < rec.size {
        return Ok(Value::FALSE);
    }
    let missing = any_key(vm, &rec, &mut |vm, v| !set_contains(vm, s, v))?;
    Ok(Value::bool(!missing))
}

fn set_is_disjoint_from(vm: &mut Vm, this: Value, args: &[Value]) -> R<Value> {
    let s = recv(vm, this, ObjKind::Set, "Set.prototype.isDisjointFrom")?;
    let rec = set_record(vm, arg(args, 0))?;
    let shared = if set_count(vm, s) <= rec.size {
        each_has(vm, s, &rec, &mut |_, _, inn| inn.then_some(true))?.is_some()
    } else {
        any_key(vm, &rec, &mut |vm, v| set_contains(vm, s, v))?
    };
    Ok(Value::bool(!shared))
}
