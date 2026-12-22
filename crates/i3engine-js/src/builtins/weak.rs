//! WeakMap・WeakSet・WeakRef・FinalizationRegistry
//!
//! 弱い参照の一覧は、weakmap_proto（WeakMap 種類のオブジェクトで、固定フィールド 0 に状態を置く）から
//! たどる。状態は強い Array: [maps][cells][regs][kept 若][kept 古]。
//! - maps/cells/regs は ARRAY_WEAK の Array: [count][項目...]。GC がたどらず、process が死んだ項目を詰める
//! - WeakMap・WeakSet の表は collections.rs の表を ARRAY_WEAK つきで使う（キーも値も GC はたどらない）
//! - WeakRef は Kind::Weak のセル [h][target] を持つ
//! - FinalizationRegistry の固定フィールド: [cleanup][記録]。記録は強い Array [弱い Array, 強い Array]。
//!   弱い Array は [count][target, token]...、強い Array は [count][held]...
//! - KeepDuringJob: deref した対象は kept に積み、GC を 2 回越すまで（JS が動いていなければ 1 回で）生かす

use super::collections::{self, T_COUNT, T_ENTRIES, T_USED};
use super::{arg, ctor, method};
use crate::heap::{ARRAY_WEAK, Kind, header};
use crate::object::R;
use crate::shape::{CONFIGURABLE, ObjKind};
use crate::value::Value;
use crate::vm::Vm;
use alloc::format;
use alloc::vec::Vec;

const S_MAPS: u32 = 0;
const S_CELLS: u32 = 1;
const S_REGS: u32 = 2;
const S_KEPT_NEW: u32 = 3;
const S_KEPT_OLD: u32 = 4;

pub fn init(vm: &mut Vm) {
    let op = vm.intr.object_proto;
    let tag = vm.atoms.sym_to_string_tag;

    // WeakMap（prototype 自身が状態の入れ物）
    let s = vm.root_shape(ObjKind::WeakMap, op, 0);
    let wmp = vm.new_object(s);
    vm.intr.weakmap_proto = wmp;
    let st = vm.alloc_array(5);
    vm.set_fixed(wmp, 0, st);
    for slot in [S_MAPS, S_CELLS, S_REGS] {
        let a = weak_list(vm, 8);
        vm.array_set(st, slot, a);
    }
    for slot in [S_KEPT_NEW, S_KEPT_OLD] {
        let a = vm.alloc_array(9);
        vm.array_set(st, slot, a);
    }
    ctor(vm, "WeakMap", 0, weakmap_ctor, wmp);
    method(vm, wmp, "delete", 1, weakmap_delete);
    method(vm, wmp, "get", 1, weakmap_get);
    method(vm, wmp, "set", 2, weakmap_set);
    method(vm, wmp, "getOrInsert", 2, weakmap_get_or_insert);
    method(vm, wmp, "getOrInsertComputed", 2, weakmap_get_or_insert_computed);
    method(vm, wmp, "has", 1, weakmap_has);
    let n = vm.new_str("WeakMap");
    vm.put(wmp, tag, n, CONFIGURABLE);

    // WeakSet
    let wsp = vm.new_plain_with(op, 0);
    vm.intr.weakset_proto = wsp;
    ctor(vm, "WeakSet", 0, weakset_ctor, wsp);
    method(vm, wsp, "delete", 1, weakset_delete);
    method(vm, wsp, "has", 1, weakset_has);
    method(vm, wsp, "add", 1, weakset_add);
    let n = vm.new_str("WeakSet");
    vm.put(wsp, tag, n, CONFIGURABLE);

    // WeakRef
    let wrp = vm.new_plain_with(op, 0);
    vm.intr.weakref_proto = wrp;
    ctor(vm, "WeakRef", 1, weakref_ctor, wrp);
    method(vm, wrp, "deref", 0, weakref_deref);
    let n = vm.new_str("WeakRef");
    vm.put(wrp, tag, n, CONFIGURABLE);

    // FinalizationRegistry
    let frp = vm.new_plain_with(op, 0);
    vm.intr.finalization_registry_proto = frp;
    ctor(vm, "FinalizationRegistry", 1, registry_ctor, frp);
    method(vm, frp, "register", 2, registry_register);
    method(vm, frp, "unregister", 1, registry_unregister);
    let n = vm.new_str("FinalizationRegistry");
    vm.put(frp, tag, n, CONFIGURABLE);
}

// ---- 状態 ----

fn weak_list(vm: &mut Vm, cap: u32) -> Value {
    let a = vm.alloc_array(1 + cap as usize);
    vm.heap.set_flags(a, ARRAY_WEAK);
    a
}

fn state(vm: &Vm) -> Option<Value> {
    let p = vm.intr.weakmap_proto;
    if !p.is_ref() {
        return None;
    }
    let st = vm.fixed(p, 0);
    st.is_ref().then_some(st)
}

fn cnt(vm: &Vm, a: Value) -> u32 {
    vm.array_get(a, 0).as_smi() as u32
}

/// 一覧（先頭が個数の Array）に足す。足りなければ作り直して状態へ入れる
fn list_push(vm: &mut Vm, slot: u32, v: Value) {
    let st = state(vm).unwrap();
    let mut a = vm.array_get(st, slot);
    if cnt(vm, a) + 1 >= vm.array_len(a) {
        let weak = vm.heap.flags(a) & ARRAY_WEAK != 0;
        let newlen = (vm.array_len(a) * 2).max(16);
        let na = vm.alloc_array(newlen as usize);
        if weak {
            vm.heap.set_flags(na, ARRAY_WEAK);
        }
        // 確保で GC が走ると a の中身が詰められる。コピーは確保の後
        a = vm.array_get(st, slot);
        for i in 0..=cnt(vm, a) {
            let x = vm.array_get(a, i);
            vm.array_set(na, i, x);
        }
        vm.array_set(st, slot, na);
        a = na;
    }
    let n = cnt(vm, a);
    vm.array_set(a, 1 + n, v);
    vm.array_set(a, 0, Value::smi(n as i32 + 1));
}

/// KeepDuringJob
fn keep(vm: &mut Vm, v: Value) {
    let st = state(vm).unwrap();
    let a = vm.array_get(st, S_KEPT_NEW);
    let n = cnt(vm, a);
    if n > 0 && vm.array_get(a, n) == v {
        return;
    }
    list_push(vm, S_KEPT_NEW, v);
}

fn can_hold(vm: &mut Vm, v: Value) -> bool {
    vm.heap_is_object(v) || (vm.is_symbol(v) && !super::symbol::is_registered(vm, v))
}

// ---- WeakMap・WeakSet ----

fn new_weak_coll(vm: &mut Vm, kind: ObjKind, proto: Value) -> Value {
    let s = vm.root_shape(kind, proto, 0);
    let o = vm.new_object(s);
    let t = collections::table_new(vm, 4, true);
    vm.set_fixed(o, 0, t);
    list_push(vm, S_MAPS, o);
    o
}

fn recv_map(vm: &mut Vm, this: Value, what: &str) -> R<Value> {
    if vm.heap_is_object(this) && vm.obj_kind(this) == ObjKind::WeakMap && this != vm.intr.weakmap_proto {
        Ok(this)
    } else {
        Err(collections::incompatible(vm, what, this))
    }
}

fn recv_set(vm: &mut Vm, this: Value, what: &str) -> R<Value> {
    if vm.heap_is_object(this) && vm.obj_kind(this) == ObjKind::WeakSet {
        Ok(this)
    } else {
        Err(collections::incompatible(vm, what, this))
    }
}

fn weakmap_ctor(vm: &mut Vm, this: Value, args: &[Value]) -> R<Value> {
    if this != Value::HOLE {
        return Err(vm.type_error("Constructor WeakMap requires 'new'"));
    }
    let nt = vm.native_new_target;
    let proto = vm.proto_from_ctor(nt, |vm| vm.intr.weakmap_proto)?;
    let m = new_weak_coll(vm, ObjKind::WeakMap, proto);
    let it = arg(args, 0);
    if it.is_nullish() {
        return Ok(m);
    }
    let sk = vm.atoms.set;
    let adder = vm.get(m, sk, m)?;
    if !vm.is_callable(adder) {
        let d = collections::describe_plain(vm, adder);
        return Err(vm.type_error(&format!("'{}' returned for property 'set' of object '#<WeakMap>' is not a function", d)));
    }
    collections::iterate(vm, it, &mut |vm, item| {
        if !vm.heap_is_object(item) {
            let d = collections::describe_plain(vm, item);
            return Err(vm.type_error(&format!("Iterator value {} is not an entry object", d)));
        }
        let k0 = vm.index_key(0);
        let k = vm.get(item, k0, item)?;
        vm.roots.push(k);
        let k1 = vm.index_key(1);
        let v = vm.get(item, k1, item);
        vm.roots.pop();
        vm.call(adder, m, &[k, v?])?;
        Ok(())
    })?;
    Ok(m)
}

fn weakmap_get(vm: &mut Vm, this: Value, args: &[Value]) -> R<Value> {
    let m = recv_map(vm, this, "WeakMap.prototype.get")?;
    let key = arg(args, 0);
    if !can_hold(vm, key) {
        return Ok(Value::UNDEFINED);
    }
    let t = vm.fixed(m, 0);
    Ok(match collections::find(vm, t, key) {
        Some((e, _)) => collections::entry_value(vm, t, e),
        None => Value::UNDEFINED,
    })
}

fn weakmap_set(vm: &mut Vm, this: Value, args: &[Value]) -> R<Value> {
    let m = recv_map(vm, this, "WeakMap.prototype.set")?;
    let key = arg(args, 0);
    if !can_hold(vm, key) {
        return Err(vm.type_error("Invalid value used as weak map key"));
    }
    collections::table_set(vm, m, key, arg(args, 1));
    Ok(m)
}

fn weakmap_get_or_insert(vm: &mut Vm, this: Value, args: &[Value]) -> R<Value> {
    let m = recv_map(vm, this, "WeakMap.prototype.getOrInsert")?;
    let key = arg(args, 0);
    if !can_hold(vm, key) {
        return Err(vm.type_error("Invalid value used as weak map key"));
    }
    let t = vm.fixed(m, 0);
    if let Some((e, _)) = collections::find(vm, t, key) {
        return Ok(collections::entry_value(vm, t, e));
    }
    let v = arg(args, 1);
    collections::table_set(vm, m, key, v);
    Ok(v)
}

fn weakmap_get_or_insert_computed(vm: &mut Vm, this: Value, args: &[Value]) -> R<Value> {
    let m = recv_map(vm, this, "WeakMap.prototype.getOrInsertComputed")?;
    let key = arg(args, 0);
    if !can_hold(vm, key) {
        return Err(vm.type_error("Invalid value used as weak map key"));
    }
    let f = arg(args, 1);
    if !vm.is_callable(f) {
        let d = collections::describe_plain(vm, f);
        return Err(vm.type_error(&format!("{} is not a function", d)));
    }
    let t = vm.fixed(m, 0);
    if let Some((e, _)) = collections::find(vm, t, key) {
        return Ok(collections::entry_value(vm, t, e));
    }
    vm.roots.push(m);
    vm.roots.push(key);
    let v = vm.call(f, Value::UNDEFINED, &[key]);
    vm.roots.pop();
    vm.roots.pop();
    let v = v?;
    collections::table_set(vm, m, key, v);
    Ok(v)
}

fn weakmap_has(vm: &mut Vm, this: Value, args: &[Value]) -> R<Value> {
    let m = recv_map(vm, this, "WeakMap.prototype.has")?;
    let key = arg(args, 0);
    if !can_hold(vm, key) {
        return Ok(Value::FALSE);
    }
    let t = vm.fixed(m, 0);
    Ok(Value::bool(collections::find(vm, t, key).is_some()))
}

fn weakmap_delete(vm: &mut Vm, this: Value, args: &[Value]) -> R<Value> {
    let m = recv_map(vm, this, "WeakMap.prototype.delete")?;
    let key = arg(args, 0);
    if !can_hold(vm, key) {
        return Ok(Value::FALSE);
    }
    Ok(Value::bool(collections::table_delete(vm, m, key)))
}

fn weakset_ctor(vm: &mut Vm, this: Value, args: &[Value]) -> R<Value> {
    if this != Value::HOLE {
        return Err(vm.type_error("Constructor WeakSet requires 'new'"));
    }
    let nt = vm.native_new_target;
    let proto = vm.proto_from_ctor(nt, |vm| vm.intr.weakset_proto)?;
    let s = new_weak_coll(vm, ObjKind::WeakSet, proto);
    let it = arg(args, 0);
    if it.is_nullish() {
        return Ok(s);
    }
    let key = vm.intern_str("add");
    let adder = vm.get(s, key, s)?;
    if !vm.is_callable(adder) {
        let d = collections::describe_plain(vm, adder);
        return Err(vm.type_error(&format!("'{}' returned for property 'add' of object '#<WeakSet>' is not a function", d)));
    }
    collections::iterate(vm, it, &mut |vm, v| {
        vm.call(adder, s, &[v])?;
        Ok(())
    })?;
    Ok(s)
}

fn weakset_add(vm: &mut Vm, this: Value, args: &[Value]) -> R<Value> {
    let s = recv_set(vm, this, "WeakSet.prototype.add")?;
    let key = arg(args, 0);
    if !can_hold(vm, key) {
        return Err(vm.type_error("Invalid value used in weak set"));
    }
    let t = vm.fixed(s, 0);
    if collections::find(vm, t, key).is_none() {
        collections::table_set(vm, s, key, Value::UNDEFINED);
    }
    Ok(s)
}

fn weakset_has(vm: &mut Vm, this: Value, args: &[Value]) -> R<Value> {
    let s = recv_set(vm, this, "WeakSet.prototype.has")?;
    let key = arg(args, 0);
    if !can_hold(vm, key) {
        return Ok(Value::FALSE);
    }
    let t = vm.fixed(s, 0);
    Ok(Value::bool(collections::find(vm, t, key).is_some()))
}

fn weakset_delete(vm: &mut Vm, this: Value, args: &[Value]) -> R<Value> {
    let s = recv_set(vm, this, "WeakSet.prototype.delete")?;
    let key = arg(args, 0);
    if !can_hold(vm, key) {
        return Ok(Value::FALSE);
    }
    Ok(Value::bool(collections::table_delete(vm, s, key)))
}

// ---- WeakRef ----

fn weakref_ctor(vm: &mut Vm, this: Value, args: &[Value]) -> R<Value> {
    if this != Value::HOLE {
        return Err(vm.type_error("Constructor WeakRef requires 'new'"));
    }
    let target = arg(args, 0);
    if !can_hold(vm, target) {
        return Err(vm.type_error("WeakRef: invalid target"));
    }
    let nt = vm.native_new_target;
    let proto = vm.proto_from_ctor(nt, |vm| vm.intr.weakref_proto)?;
    let s = vm.root_shape(ObjKind::WeakRef, proto, 0);
    let o = vm.new_object(s);
    let cell = vm.alloc(8, header(Kind::Weak, 0));
    vm.heap.wv(cell.off() + 4, target);
    vm.set_fixed(o, 0, cell);
    list_push(vm, S_CELLS, cell);
    keep(vm, target);
    Ok(o)
}

fn weakref_deref(vm: &mut Vm, this: Value, _args: &[Value]) -> R<Value> {
    if !(vm.heap_is_object(this) && vm.obj_kind(this) == ObjKind::WeakRef) {
        return Err(collections::incompatible(vm, "WeakRef.prototype.deref", this));
    }
    let cell = vm.fixed(this, 0);
    let t = vm.heap.rv(cell.off() + 4);
    if t.is_ref() && t != Value::UNDEFINED {
        keep(vm, t);
    }
    Ok(t)
}

// ---- FinalizationRegistry ----

fn registry_ctor(vm: &mut Vm, this: Value, args: &[Value]) -> R<Value> {
    if this != Value::HOLE {
        return Err(vm.type_error("Constructor FinalizationRegistry requires 'new'"));
    }
    let cb = arg(args, 0);
    if !vm.is_callable(cb) {
        return Err(vm.type_error("FinalizationRegistry: cleanup must be callable"));
    }
    let nt = vm.native_new_target;
    let proto = vm.proto_from_ctor(nt, |vm| vm.intr.finalization_registry_proto)?;
    let s = vm.root_shape(ObjKind::FinalizationRegistry, proto, 0);
    let o = vm.new_object(s);
    vm.set_fixed(o, 0, cb);
    let rec = vm.alloc_array(2);
    vm.set_fixed(o, 1, rec);
    let wa = weak_list(vm, 8);
    vm.array_set(rec, 0, wa);
    let sa = vm.alloc_array(5);
    vm.array_set(rec, 1, sa);
    list_push(vm, S_REGS, o);
    Ok(o)
}

fn recv_registry(vm: &mut Vm, this: Value, what: &str) -> R<Value> {
    if vm.heap_is_object(this) && vm.obj_kind(this) == ObjKind::FinalizationRegistry {
        Ok(this)
    } else {
        Err(collections::incompatible(vm, what, this))
    }
}

fn registry_register(vm: &mut Vm, this: Value, args: &[Value]) -> R<Value> {
    let r = recv_registry(vm, this, "FinalizationRegistry.prototype.register")?;
    let (target, held, token) = (arg(args, 0), arg(args, 1), arg(args, 2));
    if !can_hold(vm, target) {
        return Err(vm.type_error("FinalizationRegistry.prototype.register: invalid target"));
    }
    if vm.same_value(target, held) {
        return Err(vm.type_error("FinalizationRegistry.prototype.register: target and holdings must not be same"));
    }
    if !token.is_undefined() && !can_hold(vm, token) {
        let d = collections::describe_plain(vm, token);
        return Err(vm.type_error(&format!("Invalid unregisterToken ('{}')", d)));
    }
    let rec = vm.fixed(r, 1);
    let (wa, sa) = (vm.array_get(rec, 0), vm.array_get(rec, 1));
    if cnt(vm, wa) * 2 + 3 > vm.array_len(wa) {
        let cap = (vm.array_len(sa) * 2).max(8);
        let nw = weak_list(vm, cap * 2);
        let ns = vm.alloc_array(1 + cap as usize);
        // 確保で GC が走ると記録が詰められる。コピーは確保の後
        let (wa, sa) = (vm.array_get(rec, 0), vm.array_get(rec, 1));
        for i in 0..=cnt(vm, wa) * 2 {
            let x = vm.array_get(wa, i);
            vm.array_set(nw, i, x);
        }
        for i in 0..=cnt(vm, sa) {
            let x = vm.array_get(sa, i);
            vm.array_set(ns, i, x);
        }
        vm.array_set(rec, 0, nw);
        vm.array_set(rec, 1, ns);
    }
    let (wa, sa) = (vm.array_get(rec, 0), vm.array_get(rec, 1));
    let n = cnt(vm, wa);
    vm.array_set(wa, 1 + 2 * n, target);
    vm.array_set(wa, 2 + 2 * n, token);
    vm.array_set(wa, 0, Value::smi(n as i32 + 1));
    vm.array_set(sa, 1 + n, held);
    vm.array_set(sa, 0, Value::smi(n as i32 + 1));
    Ok(Value::UNDEFINED)
}

fn registry_unregister(vm: &mut Vm, this: Value, args: &[Value]) -> R<Value> {
    let r = recv_registry(vm, this, "FinalizationRegistry.prototype.unregister")?;
    let token = arg(args, 0);
    if !can_hold(vm, token) {
        let d = collections::describe_plain(vm, token);
        return Err(vm.type_error(&format!("Invalid unregisterToken ('{}')", d)));
    }
    let rec = vm.fixed(r, 1);
    let (wa, sa) = (vm.array_get(rec, 0), vm.array_get(rec, 1));
    let n = cnt(vm, wa);
    let mut k = 0;
    for i in 0..n {
        if vm.array_get(wa, 2 + 2 * i) == token {
            continue;
        }
        if k != i {
            let (t, tk, h) = (vm.array_get(wa, 1 + 2 * i), vm.array_get(wa, 2 + 2 * i), vm.array_get(sa, 1 + i));
            vm.array_set(wa, 1 + 2 * k, t);
            vm.array_set(wa, 2 + 2 * k, tk);
            vm.array_set(sa, 1 + k, h);
        }
        k += 1;
    }
    for i in k..n {
        vm.array_set(wa, 1 + 2 * i, Value::UNDEFINED);
        vm.array_set(wa, 2 + 2 * i, Value::UNDEFINED);
        vm.array_set(sa, 1 + i, Value::UNDEFINED);
    }
    vm.array_set(wa, 0, Value::smi(k as i32));
    vm.array_set(sa, 0, Value::smi(k as i32));
    Ok(Value::bool(k != n))
}

// ---- GC ----

#[inline]
fn marked(vm: &Vm, v: Value) -> bool {
    !v.is_ref() || v.off() < Value::FIXED_END || vm.heap.is_marked(v)
}

/// ephemeron: 生きているキーの値に印をつけて、収まるまで繰り返す。新しく印をつけたら true
pub fn mark_values(vm: &mut Vm, work: &mut Vec<u32>) -> bool {
    let Some(st) = state(vm) else { return false };
    let maps = vm.array_get(st, S_MAPS);
    let mut any = false;
    loop {
        let mut changed = false;
        for i in 0..cnt(vm, maps) {
            let o = vm.array_get(maps, 1 + i);
            if !vm.heap.is_marked(o) || vm.obj_kind(o) != ObjKind::WeakMap {
                continue;
            }
            let t = vm.fixed(o, 0);
            if !t.is_ref() {
                continue;
            }
            for e in 0..vm.array_get(t, T_USED).as_smi() as u32 {
                let k = collections::entry_key(vm, t, e);
                if k == Value::HOLE || !vm.heap.is_marked(k) {
                    continue;
                }
                let v = collections::entry_value(vm, t, e);
                if v.is_ref() && v.off() >= Value::FIXED_END && !vm.heap.is_marked(v) {
                    vm.heap.mark_value(work, v);
                    changed = true;
                }
            }
        }
        if !changed {
            return any;
        }
        any = true;
        vm.drain(work);
    }
}

/// GC の印つけの後: 死んだ参照の後始末
pub fn process(vm: &mut Vm) {
    let Some(st) = state(vm) else { return };
    let maps = vm.array_get(st, S_MAPS);

    // 1. WeakMap・WeakSet: 死んだキーの項目を消す。死んだ入れ物は一覧から外す
    let mut k = 0;
    for i in 0..cnt(vm, maps) {
        let o = vm.array_get(maps, 1 + i);
        if !vm.heap.is_marked(o) {
            continue;
        }
        let t = vm.fixed(o, 0);
        if t.is_ref() {
            purge_table(vm, t);
        }
        vm.array_set(maps, 1 + k, o);
        k += 1;
    }
    finish_list(vm, maps, k);

    // 2. WeakRef: 対象が死んだら空にする。生きている対象のものだけ一覧に残す
    let cells = vm.array_get(st, S_CELLS);
    let mut k = 0;
    for i in 0..cnt(vm, cells) {
        let c = vm.array_get(cells, 1 + i);
        if !vm.heap.is_marked(c) {
            continue;
        }
        let t = vm.heap.rv(c.off() + 4);
        if marked(vm, t) {
            vm.array_set(cells, 1 + k, c);
            k += 1;
        } else {
            vm.heap.wv(c.off() + 4, Value::UNDEFINED);
        }
    }
    finish_list(vm, cells, k);

    // 3. FinalizationRegistry: 対象が死んだ記録は、後始末の関数を呼ぶ仕事にする
    let regs = vm.array_get(st, S_REGS);
    let mut k = 0;
    for i in 0..cnt(vm, regs) {
        let r = vm.array_get(regs, 1 + i);
        if !vm.heap.is_marked(r) {
            continue;
        }
        vm.array_set(regs, 1 + k, r);
        k += 1;
        let cb = vm.fixed(r, 0);
        let rec = vm.fixed(r, 1);
        let (wa, sa) = (vm.array_get(rec, 0), vm.array_get(rec, 1));
        let n = cnt(vm, wa);
        let mut j = 0;
        for e in 0..n {
            let (target, token, held) = (vm.array_get(wa, 1 + 2 * e), vm.array_get(wa, 2 + 2 * e), vm.array_get(sa, 1 + e));
            if !marked(vm, target) {
                vm.jobs.push_back(crate::interp::Job::Call { f: cb, this: Value::UNDEFINED, args: [held, Value::UNDEFINED], argc: 1 });
                continue;
            }
            let token = if marked(vm, token) { token } else { Value::UNDEFINED };
            vm.array_set(wa, 1 + 2 * j, target);
            vm.array_set(wa, 2 + 2 * j, token);
            vm.array_set(sa, 1 + j, held);
            j += 1;
        }
        for e in j..n {
            vm.array_set(wa, 1 + 2 * e, Value::UNDEFINED);
            vm.array_set(wa, 2 + 2 * e, Value::UNDEFINED);
            vm.array_set(sa, 1 + e, Value::UNDEFINED);
        }
        vm.array_set(wa, 0, Value::smi(j as i32));
        vm.array_set(sa, 0, Value::smi(j as i32));
    }
    finish_list(vm, regs, k);

    // 5. KeepDuringJob: 古い方を捨て、新しい方を古い方へ回す（JS が動いていなければ両方捨てる）
    let (young, old) = (vm.array_get(st, S_KEPT_NEW), vm.array_get(st, S_KEPT_OLD));
    for i in 1..vm.array_len(old) {
        vm.array_set(old, i, Value::UNDEFINED);
    }
    vm.array_set(old, 0, Value::smi(0));
    if vm.frames.is_empty() {
        for i in 1..vm.array_len(young) {
            vm.array_set(young, i, Value::UNDEFINED);
        }
        vm.array_set(young, 0, Value::smi(0));
    } else {
        vm.array_set(st, S_KEPT_NEW, old);
        vm.array_set(st, S_KEPT_OLD, young);
    }
}

/// 一覧を k 個にする（後ろは空にする）
fn finish_list(vm: &mut Vm, list: Value, k: u32) {
    for i in k..cnt(vm, list) {
        vm.array_set(list, 1 + i, Value::UNDEFINED);
    }
    vm.array_set(list, 0, Value::smi(k as i32));
}

/// 死んだキーの項目を消し、詰めて index を作り直す
fn purge_table(vm: &mut Vm, t: Value) {
    let used = vm.array_get(t, T_USED).as_smi() as u32;
    let any_dead = (0..used).any(|e| {
        let k = collections::entry_key(vm, t, e);
        k != Value::HOLE && !vm.heap.is_marked(k)
    });
    if !any_dead {
        return;
    }
    let cap = vm.array_get(t, collections::T_CAP).as_smi() as u32;
    let hashcap = vm.array_get(t, collections::T_HASHCAP).as_smi() as u32;
    let mut n = 0;
    for e in 0..used {
        let k = collections::entry_key(vm, t, e);
        if k == Value::HOLE || !vm.heap.is_marked(k) {
            continue;
        }
        let v = collections::entry_value(vm, t, e);
        vm.array_set(t, T_ENTRIES + 2 * n, k);
        vm.array_set(t, T_ENTRIES + 2 * n + 1, v);
        n += 1;
    }
    for e in n..used {
        vm.array_set(t, T_ENTRIES + 2 * e, Value::HOLE);
        vm.array_set(t, T_ENTRIES + 2 * e + 1, Value::UNDEFINED);
    }
    let base = T_ENTRIES + 2 * cap;
    for i in 0..hashcap {
        vm.array_set(t, base + i, Value::smi(0));
    }
    let mask = hashcap - 1;
    for e in 0..n {
        let k = collections::entry_key(vm, t, e);
        let mut i = collections::key_hash(vm, k, 0) & mask;
        while vm.array_get(t, base + i).as_smi() != 0 {
            i = (i + 1) & mask;
        }
        vm.array_set(t, base + i, Value::smi(e as i32 + 1));
    }
    vm.array_set(t, T_COUNT, Value::smi(n as i32));
    vm.array_set(t, T_USED, Value::smi(n as i32));
}
