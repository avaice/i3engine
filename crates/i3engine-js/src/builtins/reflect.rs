//! Reflect

use super::function::create_list_from_array_like;
use super::object::{fmt_value, from_property_descriptor, keys_to_js, to_property_descriptor};
use super::{arg, method};
use crate::object::R;
use crate::shape::CONFIGURABLE;
use crate::value::Value;
use crate::vm::Vm;
use alloc::format;

pub fn init(vm: &mut Vm) {
    let op = vm.intr.object_proto;
    let r = vm.new_plain_with(op, 0);
    let g = vm.global;
    vm.put_str(g, "Reflect", r, crate::shape::WRITABLE | CONFIGURABLE);
    method(vm, r, "apply", 3, apply);
    method(vm, r, "construct", 2, construct);
    method(vm, r, "defineProperty", 3, define_property);
    method(vm, r, "deleteProperty", 2, delete_property);
    method(vm, r, "get", 2, get);
    method(vm, r, "getOwnPropertyDescriptor", 2, get_own_property_descriptor);
    method(vm, r, "getPrototypeOf", 1, get_prototype_of);
    method(vm, r, "has", 2, has);
    method(vm, r, "isExtensible", 1, is_extensible);
    method(vm, r, "ownKeys", 1, own_keys);
    method(vm, r, "preventExtensions", 1, prevent_extensions);
    method(vm, r, "set", 3, set);
    method(vm, r, "setPrototypeOf", 2, set_prototype_of);
    let tag = vm.new_str("Reflect");
    let tk = vm.atoms.sym_to_string_tag;
    vm.put(r, tk, tag, CONFIGURABLE);
}

fn target(vm: &mut Vm, args: &[Value], name: &str) -> R<Value> {
    let t = arg(args, 0);
    if !vm.heap_is_object(t) {
        return Err(vm.type_error(&format!("Reflect.{} called on non-object", name)));
    }
    Ok(t)
}

fn apply(vm: &mut Vm, _this: Value, args: &[Value]) -> R<Value> {
    let f = arg(args, 0);
    if !vm.is_callable(f) {
        let t = fmt_value(vm, f);
        let ty = vm.typeof_(f);
        let ty = vm.to_rust(ty);
        let art = if ty == "object" || ty == "undefined" { "an" } else { "a" };
        return Err(vm.type_error(&format!(
            "Function.prototype.apply was called on {}, which is {} {} and not a function",
            t, art, ty
        )));
    }
    let list = arg(args, 2);
    let items = create_list_from_array_like(vm, list)?;
    let n = vm.roots.len();
    vm.roots.extend_from_slice(&items);
    let r = vm.call(f, arg(args, 1), &items);
    vm.roots.truncate(n);
    r
}

fn construct(vm: &mut Vm, _this: Value, args: &[Value]) -> R<Value> {
    let f = arg(args, 0);
    if !vm.is_constructor(f) {
        let t = fmt_value(vm, f);
        return Err(vm.type_error(&format!("{} is not a constructor", t)));
    }
    let nt = if args.len() > 2 { args[2] } else { f };
    if !vm.is_constructor(nt) {
        let t = fmt_value(vm, nt);
        return Err(vm.type_error(&format!("{} is not a constructor", t)));
    }
    let items = create_list_from_array_like(vm, arg(args, 1))?;
    let n = vm.roots.len();
    vm.roots.extend_from_slice(&items);
    let r = vm.construct(f, &items, nt);
    vm.roots.truncate(n);
    r
}

fn define_property(vm: &mut Vm, _this: Value, args: &[Value]) -> R<Value> {
    let t = target(vm, args, "defineProperty")?;
    let key = vm.to_key(arg(args, 1))?;
    let desc = to_property_descriptor(vm, arg(args, 2))?;
    Ok(Value::bool(vm.define_own(t, key, desc)?))
}

fn delete_property(vm: &mut Vm, _this: Value, args: &[Value]) -> R<Value> {
    let t = target(vm, args, "deleteProperty")?;
    let key = vm.to_key(arg(args, 1))?;
    Ok(Value::bool(vm.delete(t, key)?))
}

fn get(vm: &mut Vm, _this: Value, args: &[Value]) -> R<Value> {
    let t = target(vm, args, "get")?;
    let key = vm.to_key(arg(args, 1))?;
    let recv = if args.len() > 2 { args[2] } else { t };
    vm.get(t, key, recv)
}

fn get_own_property_descriptor(vm: &mut Vm, _this: Value, args: &[Value]) -> R<Value> {
    let t = target(vm, args, "getOwnPropertyDescriptor")?;
    let key = vm.to_key(arg(args, 1))?;
    match vm.get_own_property(t, key)? {
        Some(d) => Ok(from_property_descriptor(vm, &d)),
        None => Ok(Value::UNDEFINED),
    }
}

fn get_prototype_of(vm: &mut Vm, _this: Value, args: &[Value]) -> R<Value> {
    let t = target(vm, args, "getPrototypeOf")?;
    vm.get_prototype_of(t)
}

fn has(vm: &mut Vm, _this: Value, args: &[Value]) -> R<Value> {
    let t = target(vm, args, "has")?;
    let key = vm.to_key(arg(args, 1))?;
    Ok(Value::bool(vm.has_property(t, key)?))
}

fn is_extensible(vm: &mut Vm, _this: Value, args: &[Value]) -> R<Value> {
    let t = target(vm, args, "isExtensible")?;
    Ok(Value::bool(vm.is_extensible(t)?))
}

fn own_keys(vm: &mut Vm, _this: Value, args: &[Value]) -> R<Value> {
    let t = target(vm, args, "ownKeys")?;
    let keys = vm.own_keys(t)?;
    Ok(keys_to_js(vm, keys, true, true))
}

fn prevent_extensions(vm: &mut Vm, _this: Value, args: &[Value]) -> R<Value> {
    let t = target(vm, args, "preventExtensions")?;
    Ok(Value::bool(vm.prevent_extensions(t)?))
}

fn set(vm: &mut Vm, _this: Value, args: &[Value]) -> R<Value> {
    let t = target(vm, args, "set")?;
    let key = vm.to_key(arg(args, 1))?;
    let recv = if args.len() > 3 { args[3] } else { t };
    Ok(Value::bool(vm.set(t, key, arg(args, 2), recv)?))
}

fn set_prototype_of(vm: &mut Vm, _this: Value, args: &[Value]) -> R<Value> {
    let t = target(vm, args, "setPrototypeOf")?;
    let p = arg(args, 1);
    if p != Value::NULL && !vm.heap_is_object(p) {
        let s = fmt_value(vm, p);
        return Err(vm.type_error(&format!("Object prototype may only be an Object or null: {}", s)));
    }
    if t == vm.intr.object_proto && vm.get_prototype_of(t)? != p {
        return Ok(Value::FALSE);
    }
    Ok(Value::bool(vm.set_prototype_of(t, p)?))
}
