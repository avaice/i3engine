//! Proxy: [target][handler]。revoke されたら handler（と target）が NULL

use super::function::create_list_from_array_like;
use super::object::{fmt_value, from_property_descriptor, key_text, to_property_descriptor};
use super::{arg, closure, ctor, data, method};
use crate::object::{Desc, R};
use crate::shape::{self, ObjKind};
use crate::value::Value;
use crate::vm::Vm;
use alloc::collections::BTreeSet;
use alloc::format;
use alloc::vec::Vec;

pub fn init(vm: &mut Vm) {
    let c = ctor(vm, "Proxy", 2, proxy_ctor, Value(0));
    vm.intr.proxy_ctor = c;
    method(vm, c, "revocable", 2, revocable);
}

pub(crate) fn create(vm: &mut Vm, target: Value, handler: Value) -> R<Value> {
    if !vm.heap_is_object(target) || !vm.heap_is_object(handler) {
        return Err(vm.type_error("Cannot create proxy with a non-object as target or handler"));
    }
    let mut flags = 0;
    if vm.is_callable(target) {
        flags |= shape::CALLABLE;
        if vm.is_constructor(target) {
            flags |= shape::CONSTRUCTOR;
        }
    }
    let key = (Value::NULL.0, ObjKind::Proxy as u8, 250 + (flags >> 3) as u8);
    let s = match vm.root_shapes.get(&key) {
        Some(&s) => s,
        None => {
            let s = vm.alloc_shape();
            shape::init(&mut vm.heap, s, ObjKind::Proxy, Value::NULL, 0, flags);
            vm.root_shapes.insert(key, s);
            s
        }
    };
    let p = vm.new_object(s);
    vm.set_fixed(p, 0, target);
    vm.set_fixed(p, 1, handler);
    Ok(p)
}

fn proxy_ctor(vm: &mut Vm, this: Value, args: &[Value]) -> R<Value> {
    if this != Value::HOLE {
        return Err(vm.type_error("Constructor Proxy requires 'new'"));
    }
    create(vm, arg(args, 0), arg(args, 1))
}

fn revocable(vm: &mut Vm, _this: Value, args: &[Value]) -> R<Value> {
    let p = create(vm, arg(args, 0), arg(args, 1))?;
    vm.roots.push(p);
    let revoke = closure(vm, "", 0, revoke_fn, p);
    vm.roots.push(revoke);
    let o = vm.new_plain();
    vm.put_str(o, "proxy", p, shape::DEFAULT);
    vm.put_str(o, "revoke", revoke, shape::DEFAULT);
    vm.roots.truncate(vm.roots.len() - 2);
    Ok(o)
}

fn revoke_fn(vm: &mut Vm, _this: Value, _args: &[Value]) -> R<Value> {
    let p = data(vm);
    if vm.heap_is_object(p) && vm.obj_kind(p) == ObjKind::Proxy {
        vm.set_fixed(p, 0, Value::NULL);
        vm.set_fixed(p, 1, Value::NULL);
    }
    Ok(Value::UNDEFINED)
}

// ---- 補助 ----

fn parts(vm: &mut Vm, o: Value, op: &str) -> R<(Value, Value)> {
    let h = vm.fixed(o, 1);
    if h == Value::NULL {
        return Err(vm.type_error(&format!("Cannot perform '{}' on a proxy that has been revoked", op)));
    }
    Ok((vm.fixed(o, 0), h))
}

/// handler のトラップ。なければ UNDEFINED
fn trap(vm: &mut Vm, handler: Value, name: &str) -> R<Value> {
    // 素通しにした WindowProxy（realm.rs の attach_window_proxy）
    if handler == Value::UNDEFINED {
        return Ok(Value::UNDEFINED);
    }
    let k = vm.intern_str(name);
    let f = vm.get(handler, k, handler)?;
    if f.is_nullish() {
        return Ok(Value::UNDEFINED);
    }
    if !vm.is_callable(f) {
        let t = fmt_value(vm, f);
        let h = fmt_value(vm, handler);
        return Err(vm.type_error(&format!("{} returned for property '{}' of object '{}' is not a function", t, name, h)));
    }
    Ok(f)
}

fn fail<T>(vm: &mut Vm, msg: &str) -> R<T> {
    Err(vm.type_error(msg))
}

/// CompletePropertyDescriptor
fn complete(d: &mut Desc) {
    if d.is_accessor() {
        d.get.get_or_insert(Value::UNDEFINED);
        d.set.get_or_insert(Value::UNDEFINED);
    } else {
        d.value.get_or_insert(Value::UNDEFINED);
        d.writable.get_or_insert(false);
    }
    d.enumerable.get_or_insert(false);
    d.configurable.get_or_insert(false);
}

/// IsCompatiblePropertyDescriptor
fn compatible(vm: &mut Vm, extensible: bool, desc: &Desc, cur: Option<&Desc>) -> bool {
    let Some(cur) = cur else { return extensible };
    if cur.configurable == Some(false) {
        if desc.configurable == Some(true) {
            return false;
        }
        if desc.enumerable.is_some() && desc.enumerable != cur.enumerable {
            return false;
        }
        if desc.is_accessor() != cur.is_accessor() && (desc.is_accessor() || desc.is_data()) {
            return false;
        }
        if cur.is_accessor() {
            if desc.get.is_some_and(|g| Some(g) != cur.get) || desc.set.is_some_and(|s| Some(s) != cur.set) {
                return false;
            }
        } else if cur.writable == Some(false) {
            if desc.writable == Some(true) {
                return false;
            }
            if let (Some(v), Some(c)) = (desc.value, cur.value) {
                if !vm.same_value(v, c) {
                    return false;
                }
            }
        }
    }
    true
}

// ---- 内部メソッド ----

pub fn get_own_property(vm: &mut Vm, o: Value, k: Value) -> R<Option<Desc>> {
    let (target, handler) = parts(vm, o, "getOwnPropertyDescriptor")?;
    let t = trap(vm, handler, "getOwnPropertyDescriptor")?;
    if t == Value::UNDEFINED {
        return vm.get_own_property(target, k);
    }
    let kv = vm.key_to_string(k);
    let r = vm.call(t, handler, &[target, kv])?;
    let name = key_text(vm, k);
    let pre = "'getOwnPropertyDescriptor' on proxy: ";
    if !vm.heap_is_object(r) && r != Value::UNDEFINED {
        return fail(vm, &format!("{}trap returned neither object nor undefined for property '{}'", pre, name));
    }
    let target_desc = vm.get_own_property(target, k)?;
    if r == Value::UNDEFINED {
        let Some(td) = target_desc else { return Ok(None) };
        if td.configurable == Some(false) {
            return fail(
                vm,
                &format!("{}trap returned undefined for property '{}' which is non-configurable in the proxy target", pre, name),
            );
        }
        if !vm.is_extensible(target)? {
            return fail(
                vm,
                &format!("{}trap returned undefined for property '{}' which exists in the non-extensible proxy target", pre, name),
            );
        }
        return Ok(None);
    }
    let ext = vm.is_extensible(target)?;
    let mut rd = to_property_descriptor(vm, r)?;
    complete(&mut rd);
    if !compatible(vm, ext, &rd, target_desc.as_ref()) {
        return fail(
            vm,
            &format!("{}trap returned descriptor for property '{}' that is incompatible with the existing property in the proxy target", pre, name),
        );
    }
    if rd.configurable == Some(false) {
        match &target_desc {
            Some(td) if td.configurable == Some(false) => {}
            _ => {
                return fail(
                    vm,
                    &format!("{}trap reported non-configurability for property '{}' which is either non-existent or configurable in the proxy target", pre, name),
                );
            }
        }
        if rd.writable == Some(false) && target_desc.as_ref().is_some_and(|td| td.writable == Some(true)) {
            return fail(
                vm,
                &format!("{}trap reported non-configurable and writable for property '{}' which is non-configurable, non-writable in the proxy target", pre, name),
            );
        }
    }
    Ok(Some(rd))
}

pub fn get_prototype_of(vm: &mut Vm, o: Value) -> R<Value> {
    let (target, handler) = parts(vm, o, "getPrototypeOf")?;
    let t = trap(vm, handler, "getPrototypeOf")?;
    if t == Value::UNDEFINED {
        return vm.get_prototype_of(target);
    }
    let p = vm.call(t, handler, &[target])?;
    if p != Value::NULL && !vm.heap_is_object(p) {
        return fail(vm, "'getPrototypeOf' on proxy: trap returned neither object nor null");
    }
    if vm.is_extensible(target)? {
        return Ok(p);
    }
    let tp = vm.get_prototype_of(target)?;
    if tp != p {
        return fail(vm, "'getPrototypeOf' on proxy: proxy target is non-extensible but the trap did not return its actual prototype");
    }
    Ok(p)
}

pub fn set_prototype_of(vm: &mut Vm, o: Value, p: Value) -> R<bool> {
    let (target, handler) = parts(vm, o, "setPrototypeOf")?;
    let t = trap(vm, handler, "setPrototypeOf")?;
    if t == Value::UNDEFINED {
        return vm.set_prototype_of(target, p);
    }
    let r = vm.call(t, handler, &[target, p])?;
    if !vm.to_boolean(r) {
        return Ok(false);
    }
    if vm.is_extensible(target)? {
        return Ok(true);
    }
    let tp = vm.get_prototype_of(target)?;
    if tp != p {
        return fail(vm, "'setPrototypeOf' on proxy: trap returned truish for setting a new prototype on the non-extensible proxy target");
    }
    Ok(true)
}

pub fn get(vm: &mut Vm, o: Value, k: Value, receiver: Value) -> R<Value> {
    let (target, handler) = parts(vm, o, "get")?;
    let t = trap(vm, handler, "get")?;
    if t == Value::UNDEFINED {
        return vm.get(target, k, receiver);
    }
    let kv = vm.key_to_string(k);
    let v = vm.call(t, handler, &[target, kv, receiver])?;
    if let Some(td) = vm.get_own_property(target, k)? {
        if td.configurable == Some(false) {
            let name = key_text(vm, k);
            if !td.is_accessor() && td.writable == Some(false) {
                let cur = td.value.unwrap_or(Value::UNDEFINED);
                if !vm.same_value(v, cur) {
                    let (a, b) = (fmt_value(vm, cur), fmt_value(vm, v));
                    return fail(
                        vm,
                        &format!("'get' on proxy: property '{}' is a read-only and non-configurable data property on the proxy target but the proxy did not return its actual value (expected '{}' but got '{}')", name, a, b),
                    );
                }
            } else if td.is_accessor() && td.get == Some(Value::UNDEFINED) && v != Value::UNDEFINED {
                let b = fmt_value(vm, v);
                return fail(
                    vm,
                    &format!("'get' on proxy: property '{}' is a non-configurable accessor property on the proxy target and does not have a getter function, but the trap did not return 'undefined' (got '{}')", name, b),
                );
            }
        }
    }
    Ok(v)
}

pub fn set(vm: &mut Vm, o: Value, k: Value, v: Value, receiver: Value) -> R<bool> {
    let (target, handler) = parts(vm, o, "set")?;
    let t = trap(vm, handler, "set")?;
    if t == Value::UNDEFINED {
        return vm.set(target, k, v, receiver);
    }
    let kv = vm.key_to_string(k);
    let r = vm.call(t, handler, &[target, kv, v, receiver])?;
    if !vm.to_boolean(r) {
        return Ok(false);
    }
    if let Some(td) = vm.get_own_property(target, k)? {
        if td.configurable == Some(false) {
            let name = key_text(vm, k);
            if !td.is_accessor() && td.writable == Some(false) {
                let cur = td.value.unwrap_or(Value::UNDEFINED);
                if !vm.same_value(v, cur) {
                    return fail(
                        vm,
                        &format!("'set' on proxy: trap returned truish for property '{}' which exists in the proxy target as a non-configurable and non-writable data property with a different value", name),
                    );
                }
            } else if td.is_accessor() && td.set == Some(Value::UNDEFINED) {
                return fail(
                    vm,
                    &format!("'set' on proxy: trap returned truish for property '{}' which exists in the proxy target as a non-configurable and non-writable accessor property without a setter", name),
                );
            }
        }
    }
    Ok(true)
}

pub fn define_own(vm: &mut Vm, o: Value, k: Value, d: Desc) -> R<bool> {
    let (target, handler) = parts(vm, o, "defineProperty")?;
    let t = trap(vm, handler, "defineProperty")?;
    if t == Value::UNDEFINED {
        return vm.define_own(target, k, d);
    }
    let kv = vm.key_to_string(k);
    let dobj = from_property_descriptor(vm, &d);
    let r = vm.call(t, handler, &[target, kv, dobj])?;
    if !vm.to_boolean(r) {
        return Ok(false);
    }
    let td = vm.get_own_property(target, k)?;
    let ext = vm.is_extensible(target)?;
    let name = key_text(vm, k);
    let setting_nonconf = d.configurable == Some(false);
    let pre = "'defineProperty' on proxy: trap returned truish for ";
    match td {
        None => {
            if !ext {
                return fail(vm, &format!("{}adding property '{}'  to the non-extensible proxy target", pre, name));
            }
            if setting_nonconf {
                return fail(
                    vm,
                    &format!("{}defining non-configurable property '{}' which is either non-existent or configurable in the proxy target", pre, name),
                );
            }
        }
        Some(td) => {
            if !compatible(vm, ext, &d, Some(&td)) {
                return fail(
                    vm,
                    &format!("{}adding property '{}'  that is incompatible with the existing property in the proxy target", pre, name),
                );
            }
            if setting_nonconf && td.configurable == Some(true) {
                return fail(
                    vm,
                    &format!("{}defining non-configurable property '{}' which is either non-existent or configurable in the proxy target", pre, name),
                );
            }
            if !td.is_accessor() && td.configurable == Some(false) && td.writable == Some(true) && d.writable == Some(false) {
                return fail(
                    vm,
                    &format!("{}defining non-configurable property '{}' which cannot be non-writable, unless there exists a corresponding non-configurable, non-writable property in the target", pre, name),
                );
            }
        }
    }
    Ok(true)
}

pub fn delete(vm: &mut Vm, o: Value, k: Value) -> R<bool> {
    let (target, handler) = parts(vm, o, "deleteProperty")?;
    let t = trap(vm, handler, "deleteProperty")?;
    if t == Value::UNDEFINED {
        return vm.delete(target, k);
    }
    let kv = vm.key_to_string(k);
    let r = vm.call(t, handler, &[target, kv])?;
    if !vm.to_boolean(r) {
        return Ok(false);
    }
    let Some(td) = vm.get_own_property(target, k)? else { return Ok(true) };
    let name = key_text(vm, k);
    if td.configurable == Some(false) {
        return fail(
            vm,
            &format!("'deleteProperty' on proxy: trap returned truish for property '{}' which is non-configurable in the proxy target", name),
        );
    }
    if !vm.is_extensible(target)? {
        return fail(
            vm,
            &format!("'deleteProperty' on proxy: trap returned truish for property '{}' but the proxy target is non-extensible", name),
        );
    }
    Ok(true)
}

pub fn own_keys(vm: &mut Vm, o: Value) -> R<Value> {
    let (target, handler) = parts(vm, o, "ownKeys")?;
    let t = trap(vm, handler, "ownKeys")?;
    if t == Value::UNDEFINED {
        return vm.own_keys(target);
    }
    let r = vm.call(t, handler, &[target])?;
    let list = create_list_from_array_like(vm, r)?;
    let base = vm.roots.len();
    vm.roots.extend_from_slice(&list);
    let out = vm.alloc_array(list.len());
    for i in 0..list.len() {
        vm.array_set(out, i as u32, Value::UNDEFINED);
    }
    vm.roots.push(out);
    let res = own_keys_check(vm, target, &list, out);
    vm.roots.truncate(base);
    res.map(|_| out)
}

fn own_keys_check(vm: &mut Vm, target: Value, list: &[Value], out: Value) -> R<()> {
    let mut seen: BTreeSet<u32> = BTreeSet::new();
    for (i, &v) in list.iter().enumerate() {
        if !vm.is_string(v) && !vm.is_symbol(v) {
            let t = fmt_value(vm, v);
            return fail(vm, &format!("{} is not a valid property name", t));
        }
        let key = if vm.is_symbol(v) { v } else { vm.str_key(v) };
        if !seen.insert(key.0) {
            return fail(vm, "'ownKeys' on proxy: trap returned duplicate entries");
        }
        vm.array_set(out, i as u32, key);
    }
    let ext = vm.is_extensible(target)?;
    let tkeys = vm.own_keys(target)?;
    let mut nonconf: Vec<Value> = Vec::new();
    let mut conf: Vec<Value> = Vec::new();
    for i in 0..vm.array_len(tkeys) {
        let k = vm.array_get(tkeys, i);
        match vm.get_own_property(target, k)? {
            Some(d) if d.configurable == Some(false) => nonconf.push(k),
            _ => conf.push(k),
        }
    }
    if ext && nonconf.is_empty() {
        return Ok(());
    }
    for k in nonconf {
        if !seen.remove(&k.0) {
            let name = key_text(vm, k);
            return fail(vm, &format!("'ownKeys' on proxy: trap result did not include '{}'", name));
        }
    }
    if ext {
        return Ok(());
    }
    for k in conf {
        if !seen.remove(&k.0) {
            let name = key_text(vm, k);
            return fail(vm, &format!("'ownKeys' on proxy: trap result did not include '{}'", name));
        }
    }
    if !seen.is_empty() {
        return fail(vm, "'ownKeys' on proxy: trap returned extra keys but proxy target is non-extensible");
    }
    Ok(())
}

pub fn has(vm: &mut Vm, o: Value, k: Value) -> R<bool> {
    let (target, handler) = parts(vm, o, "has")?;
    let t = trap(vm, handler, "has")?;
    if t == Value::UNDEFINED {
        return vm.has_property(target, k);
    }
    let kv = vm.key_to_string(k);
    let r = vm.call(t, handler, &[target, kv])?;
    let b = vm.to_boolean(r);
    if !b {
        if let Some(td) = vm.get_own_property(target, k)? {
            let name = key_text(vm, k);
            if td.configurable == Some(false) {
                return fail(
                    vm,
                    &format!("'has' on proxy: trap returned falsish for property '{}' which exists in the proxy target as non-configurable", name),
                );
            }
            if !vm.is_extensible(target)? {
                return fail(
                    vm,
                    &format!("'has' on proxy: trap returned falsish for property '{}' but the proxy target is not extensible", name),
                );
            }
        }
    }
    Ok(b)
}

pub fn prevent_extensions(vm: &mut Vm, o: Value) -> R<bool> {
    let (target, handler) = parts(vm, o, "preventExtensions")?;
    let t = trap(vm, handler, "preventExtensions")?;
    if t == Value::UNDEFINED {
        return vm.prevent_extensions(target);
    }
    let r = vm.call(t, handler, &[target])?;
    let b = vm.to_boolean(r);
    if b && vm.is_extensible(target)? {
        return fail(vm, "'preventExtensions' on proxy: trap returned truish but the proxy target is extensible");
    }
    Ok(b)
}

pub fn is_extensible(vm: &mut Vm, o: Value) -> R<bool> {
    let (target, handler) = parts(vm, o, "isExtensible")?;
    let t = trap(vm, handler, "isExtensible")?;
    if t == Value::UNDEFINED {
        return vm.is_extensible(target);
    }
    let r = vm.call(t, handler, &[target])?;
    let b = vm.to_boolean(r);
    let actual = vm.is_extensible(target)?;
    if b != actual {
        return fail(
            vm,
            &format!("'isExtensible' on proxy: trap result does not reflect extensibility of proxy target (which is '{}')", actual),
        );
    }
    Ok(b)
}

pub fn call(vm: &mut Vm, f: Value, this: Value, args: &[Value]) -> R<Value> {
    let (target, handler) = parts(vm, f, "apply")?;
    let t = trap(vm, handler, "apply")?;
    if t == Value::UNDEFINED {
        return vm.call(target, this, args);
    }
    let a = vm.array_from(args);
    vm.call(t, handler, &[target, this, a])
}

pub fn construct(vm: &mut Vm, f: Value, args: &[Value], new_target: Value) -> R<Value> {
    let (target, handler) = parts(vm, f, "construct")?;
    let t = trap(vm, handler, "construct")?;
    if t == Value::UNDEFINED {
        return vm.construct(target, args, new_target);
    }
    let a = vm.array_from(args);
    let r = vm.call(t, handler, &[target, a, new_target])?;
    if !vm.heap_is_object(r) {
        return fail(vm, "proxy [[Construct]] must return an object");
    }
    Ok(r)
}
