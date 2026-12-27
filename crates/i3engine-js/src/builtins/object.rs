//! Object と Object.prototype、プロパティ記述子まわりの共通の補助

use super::{arg, ctor, method};
use crate::object::{Desc, ELEM_DICT, R};
use crate::shape::{self, ACCESSOR, CONFIGURABLE, DEFAULT, ENUMERABLE, NATIVE, ObjKind};
use crate::value::Value;
use crate::vm::Vm;
use alloc::format;
use alloc::string::String;
use alloc::vec::Vec;

pub fn init(vm: &mut Vm) {
    let op = vm.intr.object_proto;
    let c = ctor(vm, "Object", 1, object_ctor, op);
    vm.intr.object_ctor = c;

    method(vm, c, "assign", 2, assign);
    method(vm, c, "create", 2, create);
    method(vm, c, "defineProperty", 3, define_property);
    method(vm, c, "defineProperties", 2, define_properties);
    method(vm, c, "entries", 1, entries);
    method(vm, c, "freeze", 1, freeze);
    method(vm, c, "fromEntries", 1, from_entries);
    method(vm, c, "getOwnPropertyDescriptor", 2, get_own_property_descriptor);
    method(vm, c, "getOwnPropertyDescriptors", 1, get_own_property_descriptors);
    method(vm, c, "getOwnPropertyNames", 1, get_own_property_names);
    method(vm, c, "getOwnPropertySymbols", 1, get_own_property_symbols);
    method(vm, c, "getPrototypeOf", 1, get_prototype_of);
    method(vm, c, "setPrototypeOf", 2, set_prototype_of);
    method(vm, c, "groupBy", 2, group_by);
    method(vm, c, "hasOwn", 2, has_own_static);
    vm.intr.is_fn = method(vm, c, "is", 2, is);
    method(vm, c, "isExtensible", 1, is_extensible);
    method(vm, c, "isFrozen", 1, is_frozen);
    method(vm, c, "isSealed", 1, is_sealed);
    method(vm, c, "keys", 1, keys);
    method(vm, c, "preventExtensions", 1, prevent_extensions);
    method(vm, c, "seal", 1, seal);
    method(vm, c, "values", 1, values);

    vm.intr.has_own_fn = method(vm, op, "hasOwnProperty", 1, has_own_property);
    method(vm, op, "isPrototypeOf", 1, is_prototype_of);
    method(vm, op, "propertyIsEnumerable", 1, property_is_enumerable);
    method(vm, op, "toString", 0, to_string);
    method(vm, op, "toLocaleString", 0, to_locale_string);
    method(vm, op, "valueOf", 0, value_of);
    method(vm, op, "__defineGetter__", 2, define_getter);
    method(vm, op, "__defineSetter__", 2, define_setter);
    method(vm, op, "__lookupGetter__", 1, lookup_getter);
    method(vm, op, "__lookupSetter__", 1, lookup_setter);

    let g = super::native(vm, "get __proto__", 0, proto_get);
    vm.roots.push(g);
    let s = super::native(vm, "set __proto__", 1, proto_set);
    vm.roots.push(s);
    let a = vm.new_accessor(g, s);
    vm.roots.truncate(vm.roots.len() - 2);
    vm.put_str(op, "__proto__", a, ACCESSOR | CONFIGURABLE);
}

// ---- 共通の補助（reflect.rs・proxy.rs からも使う） ----

/// エラー文用: V8 のように値を短く表す（オブジェクトは #<Ctor>）
pub fn fmt_value(vm: &mut Vm, v: Value) -> String {
    if vm.heap_is_object(v) {
        if vm.is_callable(v) {
            return vm.describe(v);
        }
        return format!("#<{}>", ctor_name(vm, v));
    }
    if vm.is_string(v) {
        return vm.to_rust(v);
    }
    vm.describe(v)
}

fn ctor_name(vm: &mut Vm, o: Value) -> String {
    let ck = vm.atoms.constructor;
    let mut cur = o;
    let mut guard = 0;
    while cur != Value::NULL && guard < 64 {
        if vm.obj_kind(cur) == ObjKind::Proxy {
            break;
        }
        if let Some((loc, attrs)) = vm.find_own(cur, ck) {
            if attrs & ACCESSOR == 0 {
                let f = vm.read_loc(cur, ck, loc);
                if vm.heap_is_object(f) && vm.is_callable(f) {
                    let n = vm.function_name(f);
                    if vm.is_string(n) && vm.str_len(n) > 0 {
                        return vm.to_rust(n);
                    }
                }
            }
            break;
        }
        cur = shape::proto(&vm.heap, vm.shape_of(cur));
        guard += 1;
    }
    String::from("Object")
}

/// キーを文字列にする（エラー文用）
pub fn key_text(vm: &mut Vm, key: Value) -> String {
    if key.is_smi() {
        return format!("{}", key.as_smi());
    }
    if vm.is_symbol(key) {
        let d = vm.heap.rv(key.off() + 4);
        let d = if d.0 != 0 && vm.is_string(d) { vm.to_rust(d) } else { String::new() };
        return format!("Symbol({})", d);
    }
    vm.to_rust(key)
}

/// IsArray（Proxy は target を見る）
pub fn is_array_deep(vm: &mut Vm, v: Value) -> R<bool> {
    let mut cur = v;
    loop {
        if !vm.heap_is_object(cur) {
            return Ok(false);
        }
        match vm.obj_kind(cur) {
            ObjKind::Array => return Ok(true),
            ObjKind::Proxy => {
                if vm.fixed(cur, 1) == Value::NULL {
                    return Err(vm.type_error("Cannot perform 'IsArray' on a proxy that has been revoked"));
                }
                cur = vm.fixed(cur, 0);
            }
            _ => return Ok(false),
        }
    }
}

/// ToPropertyDescriptor
pub fn to_property_descriptor(vm: &mut Vm, o: Value) -> R<Desc> {
    if !vm.heap_is_object(o) {
        let t = fmt_value(vm, o);
        return Err(vm.type_error(&format!("Property description must be an object: {}", t)));
    }
    let mut d = Desc::default();
    let k = vm.atoms.enumerable;
    if vm.has_property(o, k)? {
        let v = vm.get(o, k, o)?;
        d.enumerable = Some(vm.to_boolean(v));
    }
    let k = vm.atoms.configurable;
    if vm.has_property(o, k)? {
        let v = vm.get(o, k, o)?;
        d.configurable = Some(vm.to_boolean(v));
    }
    let k = vm.atoms.value;
    if vm.has_property(o, k)? {
        d.value = Some(vm.get(o, k, o)?);
    }
    let k = vm.atoms.writable;
    if vm.has_property(o, k)? {
        let v = vm.get(o, k, o)?;
        d.writable = Some(vm.to_boolean(v));
    }
    let k = vm.atoms.get;
    if vm.has_property(o, k)? {
        let g = vm.get(o, k, o)?;
        if g != Value::UNDEFINED && !vm.is_callable(g) {
            let t = fmt_value(vm, g);
            return Err(vm.type_error(&format!("Getter must be a function: {}", t)));
        }
        d.get = Some(g);
    }
    let k = vm.atoms.set;
    if vm.has_property(o, k)? {
        let s = vm.get(o, k, o)?;
        if s != Value::UNDEFINED && !vm.is_callable(s) {
            let t = fmt_value(vm, s);
            return Err(vm.type_error(&format!("Setter must be a function: {}", t)));
        }
        d.set = Some(s);
    }
    if (d.get.is_some() || d.set.is_some()) && (d.value.is_some() || d.writable.is_some()) {
        let t = fmt_value(vm, o);
        return Err(vm.type_error(&format!(
            "Invalid property descriptor. Cannot both specify accessors and a value or writable attribute, {}",
            t
        )));
    }
    Ok(d)
}

/// FromPropertyDescriptor（ある項目だけを持つオブジェクトにする）
pub fn from_property_descriptor(vm: &mut Vm, d: &Desc) -> Value {
    let o = vm.new_plain();
    let a = vm.atoms.value;
    if let Some(v) = d.value {
        vm.put(o, a, v, DEFAULT);
    }
    if let Some(w) = d.writable {
        let k = vm.atoms.writable;
        vm.put(o, k, Value::bool(w), DEFAULT);
    }
    if let Some(g) = d.get {
        let k = vm.atoms.get;
        vm.put(o, k, g, DEFAULT);
    }
    if let Some(s) = d.set {
        let k = vm.atoms.set;
        vm.put(o, k, s, DEFAULT);
    }
    if let Some(e) = d.enumerable {
        let k = vm.atoms.enumerable;
        vm.put(o, k, Value::bool(e), DEFAULT);
    }
    if let Some(c) = d.configurable {
        let k = vm.atoms.configurable;
        vm.put(o, k, Value::bool(c), DEFAULT);
    }
    o
}

/// DefinePropertyOrThrow
pub fn define_or_throw(vm: &mut Vm, o: Value, key: Value, desc: Desc) -> R<()> {
    if vm.define_own(o, key, desc)? {
        return Ok(());
    }
    let k = key_text(vm, key);
    if vm.obj_kind(o) == ObjKind::Proxy {
        return Err(vm.type_error(&format!("'defineProperty' on proxy: trap returned falsish for property '{}'", k)));
    }
    if !vm.is_extensible(o)? && vm.get_own_property(o, key)?.is_none() {
        return Err(vm.type_error(&format!("Cannot define property {}, object is not extensible", k)));
    }
    Err(vm.type_error(&format!("Cannot redefine property: {}", k)))
}

/// Set(O, P, V, true)
pub fn set_strict(vm: &mut Vm, o: Value, key: Value, v: Value) -> R<()> {
    if vm.set(o, key, v, o)? {
        return Ok(());
    }
    let k = key_text(vm, key);
    if vm.obj_kind(o) == ObjKind::Proxy {
        return Err(vm.type_error(&format!("'set' on proxy: trap returned falsish for property '{}'", k)));
    }
    let t = fmt_value(vm, o);
    Err(vm.type_error(&format!("Cannot assign to read only property '{}' of object '{}'", k, t)))
}

/// 自分のプロパティがあるか
pub fn has_own(vm: &mut Vm, o: Value, key: Value) -> R<bool> {
    match vm.obj_kind(o) {
        ObjKind::Proxy | ObjKind::Primitive | ObjKind::TypedArray => Ok(vm.get_own_property(o, key)?.is_some()),
        ObjKind::Host if vm.is_exotic_host(o) => Ok(vm.get_own_property(o, key)?.is_some()),
        _ => Ok(vm.find_own(o, key).is_some()),
    }
}

/// own_keys の結果（キーの配列）から、JS に見せる配列を作る（添字は文字列に。private は除く）
pub fn keys_to_js(vm: &mut Vm, keys: Value, strings: bool, symbols: bool) -> Value {
    let n = vm.array_len(keys);
    let mut count = 0;
    for i in 0..n {
        let k = vm.array_get(keys, i);
        let sym = vm.is_symbol(k);
        if (sym && symbols && !vm.is_private_symbol(k)) || (!sym && strings) {
            count += 1;
        }
    }
    let out = vm.new_array(count);
    if count == 0 {
        return out;
    }
    let oe = vm.elems(out);
    let mut j = 0;
    for i in 0..n {
        let k = vm.array_get(keys, i);
        let sym = vm.is_symbol(k);
        if sym {
            if !symbols || vm.is_private_symbol(k) {
                continue;
            }
            vm.array_set(oe, j, k);
        } else {
            if !strings {
                continue;
            }
            let s = vm.key_to_string(k);
            vm.array_set(oe, j, s);
        }
        j += 1;
    }
    out
}

/// 反復可能なものを 1 つずつ渡す。f が失敗したら反復子を閉じる
pub fn iterate(vm: &mut Vm, iterable: Value, f: &mut dyn FnMut(&mut Vm, Value) -> R<()>) -> R<()> {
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
            let t = fmt_value(vm, res);
            break Err(vm.type_error(&format!("Iterator result {} is not an object", t)));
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
        let x = match vm.get(res, vk, res) {
            Ok(x) => x,
            Err(e) => break Err(e),
        };
        vm.roots.push(x);
        let r = f(vm, x);
        vm.roots.pop();
        if let Err(e) = r {
            let _ = vm.iterator_close(it);
            break Err(e);
        }
    };
    vm.roots.truncate(n);
    r
}

// ---- Object ----

fn object_ctor(vm: &mut Vm, _this: Value, args: &[Value]) -> R<Value> {
    let nt = vm.native_new_target;
    if nt != Value::UNDEFINED && nt != vm.native_callee {
        return vm.ordinary_create_from(nt, |vm| vm.intr.object_proto);
    }
    let v = arg(args, 0);
    if v.is_nullish() {
        return Ok(vm.new_plain());
    }
    vm.to_object(v)
}

fn require_object_coercible(vm: &mut Vm, v: Value, what: &str) -> R<()> {
    if v.is_nullish() {
        return Err(vm.type_error(&format!("{} called on null or undefined", what)));
    }
    Ok(())
}

fn assign(vm: &mut Vm, _this: Value, args: &[Value]) -> R<Value> {
    let to = vm.to_object(arg(args, 0))?;
    for &src in args.iter().skip(1) {
        if src.is_nullish() {
            continue;
        }
        let from = vm.to_object(src)?;
        let keys = vm.own_keys(from)?;
        for i in 0..vm.array_len(keys) {
            let k = vm.array_get(keys, i);
            if vm.is_private_symbol(k) {
                continue;
            }
            if let Some(d) = vm.get_own_property(from, k)? {
                if d.enumerable == Some(true) {
                    let v = vm.get(from, k, from)?;
                    set_strict(vm, to, k, v)?;
                }
            }
        }
    }
    Ok(to)
}

fn proto_arg(vm: &mut Vm, p: Value) -> R<()> {
    if p != Value::NULL && !vm.heap_is_object(p) {
        let t = fmt_value(vm, p);
        return Err(vm.type_error(&format!("Object prototype may only be an Object or null: {}", t)));
    }
    Ok(())
}

fn create(vm: &mut Vm, _this: Value, args: &[Value]) -> R<Value> {
    let p = arg(args, 0);
    proto_arg(vm, p)?;
    let o = vm.new_plain_with(p, 4);
    let props = arg(args, 1);
    if props != Value::UNDEFINED {
        vm.roots.push(o);
        let r = define_props(vm, o, props);
        vm.roots.pop();
        r?;
    }
    Ok(o)
}

fn define_property(vm: &mut Vm, _this: Value, args: &[Value]) -> R<Value> {
    let o = arg(args, 0);
    if !vm.heap_is_object(o) {
        return Err(vm.type_error("Object.defineProperty called on non-object"));
    }
    let key = vm.to_key(arg(args, 1))?;
    let desc = to_property_descriptor(vm, arg(args, 2))?;
    define_or_throw(vm, o, key, desc)?;
    Ok(o)
}

fn define_props(vm: &mut Vm, o: Value, props: Value) -> R<()> {
    let props = vm.to_object(props)?;
    let keys = vm.own_keys(props)?;
    let mut list: Vec<(Value, Desc)> = Vec::new();
    let base = vm.roots.len();
    let r = (|| -> R<()> {
        for i in 0..vm.array_len(keys) {
            let k = vm.array_get(keys, i);
            if vm.is_private_symbol(k) {
                continue;
            }
            if let Some(d) = vm.get_own_property(props, k)? {
                if d.enumerable == Some(true) {
                    let dobj = vm.get(props, k, props)?;
                    let desc = to_property_descriptor(vm, dobj)?;
                    vm.roots.push(k);
                    for v in [desc.value, desc.get, desc.set].into_iter().flatten() {
                        vm.roots.push(v);
                    }
                    list.push((k, desc));
                }
            }
        }
        for (k, d) in list.iter() {
            define_or_throw(vm, o, *k, *d)?;
        }
        Ok(())
    })();
    vm.roots.truncate(base);
    r
}

fn define_properties(vm: &mut Vm, _this: Value, args: &[Value]) -> R<Value> {
    let o = arg(args, 0);
    if !vm.heap_is_object(o) {
        return Err(vm.type_error("Object.defineProperties called on non-object"));
    }
    define_props(vm, o, arg(args, 1))?;
    Ok(o)
}

// keys / values / entries

const KEYS: u8 = 0;
const VALUES: u8 = 1;
const ENTRIES: u8 = 2;

/// 辞書でない Plain / Array の速い道。使えなければ None
fn enumerable_fast(vm: &mut Vm, o: Value, mode: u8) -> Option<Value> {
    let kind = vm.obj_kind(o);
    if kind != ObjKind::Plain && kind != ObjKind::Array {
        return None;
    }
    let s = vm.shape_of(o);
    if shape::is_dict(&vm.heap, s) {
        return None;
    }
    let e = vm.elems(o);
    if e.0 != 0 && vm.heap.flags(e) & ELEM_DICT != 0 {
        return None;
    }
    // shape は新しい順。列挙するものだけを集め、出力時に逆順に読む。
    // count は NATIVE（配列の length など）を含まない。
    let mut named = Vec::with_capacity(shape::count(&vm.heap, s) as usize);
    let mut c = s;
    while c.0 != 0 {
        let k = shape::key(&vm.heap, c);
        if k.0 == 0 {
            break;
        }
        let (attrs, slot) = shape::info(&vm.heap, c);
        if attrs & NATIVE == 0 && attrs & ENUMERABLE != 0 && !k.is_smi() && !vm.is_symbol(k) {
            if mode != KEYS && attrs & ACCESSOR != 0 {
                return None;
            }
            named.push((k, slot));
        }
        c = shape::parent(&vm.heap, c);
    }
    let mut limit = 0;
    if e.0 != 0 {
        limit = vm.array_len(e);
        if kind == ObjKind::Array {
            limit = limit.min(vm.array_length(o));
        }
    }
    let mut n_idx = 0;
    for i in 0..limit {
        if vm.array_get(e, i) != Value::HOLE {
            n_idx += 1;
        }
    }
    let total = n_idx + named.len() as u32;
    let out = vm.new_array(total);
    if total == 0 {
        return Some(out);
    }
    let oe = vm.elems(out);
    let mut j = 0;
    for i in 0..limit {
        let v = vm.array_get(e, i);
        if v == Value::HOLE {
            continue;
        }
        let item = match mode {
            KEYS => vm.key_to_string(Value::smi(i as i32)),
            VALUES => v,
            _ => {
                let k = vm.key_to_string(Value::smi(i as i32));
                vm.array_from(&[k, v])
            }
        };
        vm.array_set(oe, j, item);
        j += 1;
    }
    for &(k, slot) in named.iter().rev() {
        let item = match mode {
            KEYS => k,
            _ => {
                let off = vm.slot_offset(o, s, slot);
                let v = vm.heap.rv(off);
                if mode == VALUES { v } else { vm.array_from(&[k, v]) }
            }
        };
        vm.array_set(oe, j, item);
        j += 1;
    }
    Some(out)
}

fn enumerable_own(vm: &mut Vm, v: Value, mode: u8) -> R<Value> {
    let o = vm.to_object(v)?;
    if let Some(r) = enumerable_fast(vm, o, mode) {
        return Ok(r);
    }
    let keys = vm.own_keys(o)?;
    let out = vm.new_array(0);
    for i in 0..vm.array_len(keys) {
        let k = vm.array_get(keys, i);
        if vm.is_symbol(k) {
            continue;
        }
        if let Some(d) = vm.get_own_property(o, k)? {
            if d.enumerable == Some(true) {
                let ks = vm.key_to_string(k);
                let item = if mode == KEYS {
                    ks
                } else {
                    let v = vm.get(o, k, o)?;
                    if mode == VALUES { v } else { vm.array_from(&[ks, v]) }
                };
                vm.array_push(out, item);
            }
        }
    }
    Ok(out)
}

fn keys(vm: &mut Vm, _this: Value, args: &[Value]) -> R<Value> {
    enumerable_own(vm, arg(args, 0), KEYS)
}
fn values(vm: &mut Vm, _this: Value, args: &[Value]) -> R<Value> {
    enumerable_own(vm, arg(args, 0), VALUES)
}
fn entries(vm: &mut Vm, _this: Value, args: &[Value]) -> R<Value> {
    enumerable_own(vm, arg(args, 0), ENTRIES)
}

// 完全性

fn set_integrity(vm: &mut Vm, o: Value, frozen: bool) -> R<()> {
    if !vm.prevent_extensions(o)? {
        return Err(vm.type_error("'preventExtensions' on proxy: trap returned falsish"));
    }
    if frozen && vm.obj_kind(o) == ObjKind::TypedArray && crate::builtins::typed::cannot_freeze(vm, o) {
        return Err(vm.type_error("Cannot freeze array buffer views with elements"));
    }
    let keys = vm.own_keys(o)?;
    for i in 0..vm.array_len(keys) {
        let k = vm.array_get(keys, i);
        let desc = if frozen {
            match vm.get_own_property(o, k)? {
                None => continue,
                Some(cur) if cur.is_accessor() => Desc { configurable: Some(false), ..Desc::default() },
                Some(_) => Desc { configurable: Some(false), writable: Some(false), ..Desc::default() },
            }
        } else {
            Desc { configurable: Some(false), ..Desc::default() }
        };
        define_or_throw(vm, o, k, desc)?;
    }
    Ok(())
}

fn test_integrity(vm: &mut Vm, o: Value, frozen: bool) -> R<bool> {
    if vm.is_extensible(o)? {
        return Ok(false);
    }
    let keys = vm.own_keys(o)?;
    for i in 0..vm.array_len(keys) {
        let k = vm.array_get(keys, i);
        if let Some(d) = vm.get_own_property(o, k)? {
            if d.configurable == Some(true) {
                return Ok(false);
            }
            if frozen && !d.is_accessor() && d.writable == Some(true) {
                return Ok(false);
            }
        }
    }
    Ok(true)
}

fn freeze(vm: &mut Vm, _this: Value, args: &[Value]) -> R<Value> {
    let o = arg(args, 0);
    if vm.heap_is_object(o) {
        set_integrity(vm, o, true)?;
    }
    Ok(o)
}
fn seal(vm: &mut Vm, _this: Value, args: &[Value]) -> R<Value> {
    let o = arg(args, 0);
    if vm.heap_is_object(o) {
        set_integrity(vm, o, false)?;
    }
    Ok(o)
}
fn prevent_extensions(vm: &mut Vm, _this: Value, args: &[Value]) -> R<Value> {
    let o = arg(args, 0);
    if vm.heap_is_object(o) && !vm.prevent_extensions(o)? {
        return Err(vm.type_error("'preventExtensions' on proxy: trap returned falsish"));
    }
    Ok(o)
}
fn is_frozen(vm: &mut Vm, _this: Value, args: &[Value]) -> R<Value> {
    let o = arg(args, 0);
    Ok(Value::bool(!vm.heap_is_object(o) || test_integrity(vm, o, true)?))
}
fn is_sealed(vm: &mut Vm, _this: Value, args: &[Value]) -> R<Value> {
    let o = arg(args, 0);
    Ok(Value::bool(!vm.heap_is_object(o) || test_integrity(vm, o, false)?))
}
fn is_extensible(vm: &mut Vm, _this: Value, args: &[Value]) -> R<Value> {
    let o = arg(args, 0);
    Ok(Value::bool(vm.heap_is_object(o) && vm.is_extensible(o)?))
}

fn from_entries(vm: &mut Vm, _this: Value, args: &[Value]) -> R<Value> {
    let it = arg(args, 0);
    if it.is_nullish() {
        let t = fmt_value(vm, it);
        return Err(vm.type_error(&format!("{} is not iterable", t)));
    }
    let obj = vm.new_plain();
    vm.roots.push(obj);
    let r = iterate(vm, it, &mut |vm, item| {
        if !vm.heap_is_object(item) {
            let t = fmt_value(vm, item);
            return Err(vm.type_error(&format!("Iterator value {} is not an entry object", t)));
        }
        let k = vm.get(item, Value::smi(0), item)?;
        let v = vm.get(item, Value::smi(1), item)?;
        let key = vm.to_key(k)?;
        vm.create_data_property_or_throw(obj, key, v)
    });
    vm.roots.pop();
    r.map(|_| obj)
}

fn get_own_property_descriptor(vm: &mut Vm, _this: Value, args: &[Value]) -> R<Value> {
    let o = vm.to_object(arg(args, 0))?;
    let key = vm.to_key(arg(args, 1))?;
    match vm.get_own_property(o, key)? {
        Some(d) => Ok(from_property_descriptor(vm, &d)),
        None => Ok(Value::UNDEFINED),
    }
}

fn get_own_property_descriptors(vm: &mut Vm, _this: Value, args: &[Value]) -> R<Value> {
    let o = vm.to_object(arg(args, 0))?;
    let keys = vm.own_keys(o)?;
    let out = vm.new_plain();
    for i in 0..vm.array_len(keys) {
        let k = vm.array_get(keys, i);
        if vm.is_private_symbol(k) {
            continue;
        }
        if let Some(d) = vm.get_own_property(o, k)? {
            let dobj = from_property_descriptor(vm, &d);
            vm.create_data_property_or_throw(out, k, dobj)?;
        }
    }
    Ok(out)
}

fn get_own_property_names(vm: &mut Vm, _this: Value, args: &[Value]) -> R<Value> {
    let o = vm.to_object(arg(args, 0))?;
    let keys = vm.own_keys(o)?;
    Ok(keys_to_js(vm, keys, true, false))
}

fn get_own_property_symbols(vm: &mut Vm, _this: Value, args: &[Value]) -> R<Value> {
    let o = vm.to_object(arg(args, 0))?;
    let keys = vm.own_keys(o)?;
    Ok(keys_to_js(vm, keys, false, true))
}

fn get_prototype_of(vm: &mut Vm, _this: Value, args: &[Value]) -> R<Value> {
    let v = arg(args, 0);
    if vm.heap_is_object(v) {
        return vm.get_prototype_of(v);
    }
    if v.is_nullish() {
        return Err(vm.type_error("Cannot convert undefined or null to object"));
    }
    vm.proto_for_primitive(v)
}

/// SetPrototypeOf を投げる形で（失敗の理由を V8 の文言で）
fn set_proto_or_throw(vm: &mut Vm, o: Value, p: Value) -> R<()> {
    if o == vm.intr.object_proto && vm.get_prototype_of(o)? != p {
        return Err(vm.type_error("Immutable prototype object 'Object.prototype' cannot have their prototype set"));
    }
    if vm.set_prototype_of(o, p)? {
        return Ok(());
    }
    if vm.obj_kind(o) == ObjKind::Proxy {
        return Err(vm.type_error("'setPrototypeOf' on proxy: trap returned falsish for property 'undefined'"));
    }
    if !vm.is_extensible(o)? {
        let t = fmt_value(vm, o);
        return Err(vm.type_error(&format!("{} is not extensible", t)));
    }
    Err(vm.type_error("Cyclic __proto__ value"))
}

fn set_prototype_of(vm: &mut Vm, _this: Value, args: &[Value]) -> R<Value> {
    let o = arg(args, 0);
    require_object_coercible(vm, o, "Object.setPrototypeOf")?;
    let p = arg(args, 1);
    proto_arg(vm, p)?;
    if vm.heap_is_object(o) {
        set_proto_or_throw(vm, o, p)?;
    }
    Ok(o)
}

fn group_by(vm: &mut Vm, _this: Value, args: &[Value]) -> R<Value> {
    let items = arg(args, 0);
    let cb = arg(args, 1);
    if items.is_nullish() {
        let t = fmt_value(vm, items);
        return Err(vm.type_error(&format!("{} is not iterable", t)));
    }
    if !vm.is_callable(cb) {
        let t = fmt_value(vm, cb);
        return Err(vm.type_error(&format!("{} is not a function", t)));
    }
    let obj = vm.new_plain_with(Value::NULL, 4);
    vm.roots.push(obj);
    let mut idx = 0;
    let r = iterate(vm, items, &mut |vm, item| {
        let k = vm.call(cb, Value::UNDEFINED, &[item, Value::smi(idx)])?;
        idx += 1;
        let key = vm.to_key(k)?;
        let cur = vm.get(obj, key, obj)?;
        if cur == Value::UNDEFINED {
            let a = vm.array_from(&[item]);
            vm.create_data_property_or_throw(obj, key, a)
        } else {
            vm.array_push(cur, item);
            Ok(())
        }
    });
    vm.roots.pop();
    r.map(|_| obj)
}

fn has_own_static(vm: &mut Vm, _this: Value, args: &[Value]) -> R<Value> {
    let o = vm.to_object(arg(args, 0))?;
    let key = vm.to_key(arg(args, 1))?;
    Ok(Value::bool(has_own(vm, o, key)?))
}

fn is(vm: &mut Vm, _this: Value, args: &[Value]) -> R<Value> {
    Ok(Value::bool(vm.same_value(arg(args, 0), arg(args, 1))))
}

// ---- Object.prototype ----

fn has_own_property(vm: &mut Vm, this: Value, args: &[Value]) -> R<Value> {
    let key = vm.to_key(arg(args, 0))?;
    let o = vm.to_object(this)?;
    Ok(Value::bool(has_own(vm, o, key)?))
}

fn is_prototype_of(vm: &mut Vm, this: Value, args: &[Value]) -> R<Value> {
    let mut v = arg(args, 0);
    if !vm.heap_is_object(v) {
        return Ok(Value::FALSE);
    }
    let o = vm.to_object(this)?;
    loop {
        v = vm.get_prototype_of(v)?;
        if v == Value::NULL {
            return Ok(Value::FALSE);
        }
        if v == o {
            return Ok(Value::TRUE);
        }
    }
}

fn property_is_enumerable(vm: &mut Vm, this: Value, args: &[Value]) -> R<Value> {
    let key = vm.to_key(arg(args, 0))?;
    let o = vm.to_object(this)?;
    Ok(Value::bool(matches!(vm.get_own_property(o, key)?, Some(d) if d.enumerable == Some(true))))
}

pub fn to_string(vm: &mut Vm, this: Value, _args: &[Value]) -> R<Value> {
    if this == Value::UNDEFINED {
        return Ok(vm.new_str("[object Undefined]"));
    }
    if this == Value::NULL {
        return Ok(vm.new_str("[object Null]"));
    }
    let o = vm.to_object(this)?;
    let builtin = if is_array_deep(vm, o)? {
        "Array"
    } else {
        match vm.obj_kind(o) {
            ObjKind::Arguments => "Arguments",
            _ if vm.is_callable(o) => "Function",
            ObjKind::Error => "Error",
            ObjKind::Date => "Date",
            ObjKind::RegExp => "RegExp",
            ObjKind::Primitive => {
                let p = vm.fixed(o, 0);
                if p == Value::TRUE || p == Value::FALSE {
                    "Boolean"
                } else if vm.is_number(p) {
                    "Number"
                } else if vm.is_string(p) {
                    "String"
                } else {
                    "Object"
                }
            }
            _ => "Object",
        }
    };
    let tk = vm.atoms.sym_to_string_tag;
    let tag = vm.get(o, tk, o)?;
    if vm.is_string(tag) {
        let t = vm.to_rust(tag);
        return Ok(vm.new_str(&format!("[object {}]", t)));
    }
    Ok(vm.new_str(&format!("[object {}]", builtin)))
}

fn to_locale_string(vm: &mut Vm, this: Value, _args: &[Value]) -> R<Value> {
    if this.is_nullish() {
        let w = if this == Value::NULL { "null" } else { "undefined" };
        return Err(vm.type_error(&format!("Cannot read properties of {} (reading 'toString')", w)));
    }
    let k = vm.atoms.to_string;
    let f = vm.get_v(this, k)?;
    if !vm.is_callable(f) {
        let t = fmt_value(vm, f);
        return Err(vm.type_error(&format!("{} is not a function", t)));
    }
    vm.call(f, this, &[])
}

fn value_of(vm: &mut Vm, this: Value, _args: &[Value]) -> R<Value> {
    vm.to_object(this)
}

fn proto_get(vm: &mut Vm, this: Value, _args: &[Value]) -> R<Value> {
    if this.is_nullish() {
        return Err(vm.type_error("Cannot convert undefined or null to object"));
    }
    if vm.heap_is_object(this) {
        return vm.get_prototype_of(this);
    }
    vm.proto_for_primitive(this)
}

fn proto_set(vm: &mut Vm, this: Value, args: &[Value]) -> R<Value> {
    require_object_coercible(vm, this, "Object.prototype.__proto__")?;
    let p = arg(args, 0);
    if (p != Value::NULL && !vm.heap_is_object(p)) || !vm.heap_is_object(this) {
        return Ok(Value::UNDEFINED);
    }
    set_proto_or_throw(vm, this, p)?;
    Ok(Value::UNDEFINED)
}

fn define_accessor(vm: &mut Vm, this: Value, args: &[Value], getter: bool) -> R<Value> {
    let o = vm.to_object(this)?;
    let f = arg(args, 1);
    if !vm.is_callable(f) {
        let n = if getter { "__defineGetter__" } else { "__defineSetter__" };
        return Err(vm.type_error(&format!("Object.prototype.{}: Expecting function", n)));
    }
    let key = vm.to_key(arg(args, 0))?;
    let mut d = Desc { enumerable: Some(true), configurable: Some(true), ..Desc::default() };
    if getter {
        d.get = Some(f);
    } else {
        d.set = Some(f);
    }
    define_or_throw(vm, o, key, d)?;
    Ok(Value::UNDEFINED)
}

fn define_getter(vm: &mut Vm, this: Value, args: &[Value]) -> R<Value> {
    define_accessor(vm, this, args, true)
}
fn define_setter(vm: &mut Vm, this: Value, args: &[Value]) -> R<Value> {
    define_accessor(vm, this, args, false)
}

fn lookup_accessor(vm: &mut Vm, this: Value, args: &[Value], getter: bool) -> R<Value> {
    let mut o = vm.to_object(this)?;
    let key = vm.to_key(arg(args, 0))?;
    loop {
        if let Some(d) = vm.get_own_property(o, key)? {
            if d.is_accessor() {
                return Ok((if getter { d.get } else { d.set }).unwrap_or(Value::UNDEFINED));
            }
            return Ok(Value::UNDEFINED);
        }
        o = vm.get_prototype_of(o)?;
        if o == Value::NULL {
            return Ok(Value::UNDEFINED);
        }
    }
}

fn lookup_getter(vm: &mut Vm, this: Value, args: &[Value]) -> R<Value> {
    lookup_accessor(vm, this, args, true)
}
fn lookup_setter(vm: &mut Vm, this: Value, args: &[Value]) -> R<Value> {
    lookup_accessor(vm, this, args, false)
}
