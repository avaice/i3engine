//! localStorage / sessionStorage
//!
//! Storage は exotic な Host オブジェクト（tag TAG_STORAGE、固定 1 = 領域の番号 0 local / 1 session）。
//! 中身は Page の Rust 側の表。最初に触れたときにアプリから読み、変更は `Page::flush_storage` で書き戻す。

use alloc::string::String;
use alloc::vec::Vec;

use i3engine_js::builtins::{self, arg};
use i3engine_js::shape::{CONFIGURABLE, ENUMERABLE, WRITABLE};
use i3engine_js::{R, Value, Vm};

use crate::encoding::dom_error;
use crate::exotic::{self, Handlers, HOST_NAMED_DELETER, HOST_NAMED_GETTER, HOST_NAMED_SETTER};
use crate::page;

pub const TAG_STORAGE: i32 = 20;
/// キーと値の UTF-16 の長さの合計の上限（約 5MB）
const QUOTA: usize = 5 * 1024 * 1024;

#[derive(Default)]
pub(crate) struct Stores {
    pub items: [Vec<(String, String)>; 2],
    pub loaded: [bool; 2],
    pub dirty: [bool; 2],
    /// 領域ごとの使用量（UTF-16 の長さの合計）。変わったら None にして数え直す
    pub size: [Option<usize>; 2],
    pub loaded_origin: String,
    /// h_keys が返した名前の文字列を生かしておく配列（エンジンが受け取ったあと GC から守られないため）
    pub keys_hold: Option<Value>,
    /// net::object_url_target が使う JS の関数（Page に場所を足さずにここへ置く）
    pub object_url_lookup: Option<Value>,
}

fn origin(vm: &Vm) -> String {
    crate::security::origin(vm)
}

fn area(vm: &Vm, o: Value) -> Option<usize> {
    if vm.heap_is_object(o) && vm.obj_kind(o) == i3engine_js::shape::ObjKind::Host && vm.fixed(o, 0) == Value::smi(TAG_STORAGE) {
        Some(vm.fixed(o, 1).as_smi() as usize)
    } else {
        None
    }
}

fn this_area(vm: &mut Vm, this: Value) -> R<usize> {
    match area(vm, this) {
        Some(a) => {
            load(vm, a);
            Ok(a)
        }
        None => Err(vm.type_error("Illegal invocation")),
    }
}

fn load(vm: &mut Vm, a: usize) {
    if page(vm).storage.loaded[a] {
        return;
    }
    let o = origin(vm);
    let p = page(vm);
    p.storage.loaded[a] = true;
    if o != "null" {
        p.storage.items[a] = if a == 0 { p.embedder.storage_load(&o) } else { p.embedder.session_load(&o) };
        p.storage.size[a] = None;
        p.storage.loaded_origin = o;
    }
}

fn key_string(vm: &mut Vm, key: Value) -> Option<String> {
    if key.is_smi() {
        return Some(alloc::format!("{}", key.as_smi()));
    }
    if vm.is_string(key) { Some(vm.to_rust(key)) } else { None }
}

fn find(vm: &Vm, a: usize, k: &str) -> Option<usize> {
    page(vm).storage.items[a].iter().position(|(n, _)| n == k)
}

fn used(vm: &Vm, a: usize) -> usize {
    let st = &mut page(vm).storage;
    if let Some(n) = st.size[a] {
        return n;
    }
    let n = st.items[a].iter().map(|(k, v)| k.encode_utf16().count() + v.encode_utf16().count()).sum();
    st.size[a] = Some(n);
    n
}

fn put(vm: &mut Vm, a: usize, k: String, v: String) -> R<()> {
    let i = find(vm, a, &k);
    let old = i.map(|i| page(vm).storage.items[a][i].1.encode_utf16().count()).unwrap_or(0);
    let add = v.encode_utf16().count() + if i.is_none() { k.encode_utf16().count() } else { 0 };
    if used(vm, a) + add > QUOTA + old {
        return Err(dom_error(vm, &alloc::format!("Failed to execute 'setItem' on 'Storage': Setting the value of '{}' exceeded the quota.", k), "QuotaExceededError"));
    }
    let now = used(vm, a);
    let st = &mut page(vm).storage;
    match i {
        Some(i) => {
            if st.items[a][i].1 == v {
                return Ok(());
            }
            st.items[a][i].1 = v;
            st.size[a] = Some(now - old + add);
        }
        None => {
            st.items[a].push((k, v));
            st.size[a] = Some(now + add);
        }
    }
    st.dirty[a] = true;
    Ok(())
}

fn get_item(vm: &mut Vm, this: Value, args: &[Value]) -> R<Value> {
    let a = this_area(vm, this)?;
    if args.is_empty() {
        return Err(vm.type_error("Failed to execute 'getItem' on 'Storage': 1 argument required, but only 0 present."));
    }
    let k = rs(vm, args[0])?;
    Ok(match find(vm, a, &k) {
        Some(i) => {
            let v = page(vm).storage.items[a][i].1.clone();
            vm.new_str(&v)
        }
        None => Value::NULL,
    })
}

fn set_item(vm: &mut Vm, this: Value, args: &[Value]) -> R<Value> {
    let a = this_area(vm, this)?;
    if args.len() < 2 {
        let n = args.len();
        return Err(vm.type_error(&alloc::format!("Failed to execute 'setItem' on 'Storage': 2 arguments required, but only {} present.", n)));
    }
    let k = rs(vm, args[0])?;
    let v = rs(vm, args[1])?;
    put(vm, a, k, v)?;
    Ok(Value::UNDEFINED)
}

fn remove_item(vm: &mut Vm, this: Value, args: &[Value]) -> R<Value> {
    let a = this_area(vm, this)?;
    if args.is_empty() {
        return Err(vm.type_error("Failed to execute 'removeItem' on 'Storage': 1 argument required, but only 0 present."));
    }
    let k = rs(vm, arg(args, 0))?;
    remove(vm, a, &k);
    Ok(Value::UNDEFINED)
}

fn remove(vm: &mut Vm, a: usize, k: &str) {
    if let Some(i) = find(vm, a, k) {
        let st = &mut page(vm).storage;
        st.items[a].remove(i);
        st.size[a] = None;
        st.dirty[a] = true;
    }
}

fn clear(vm: &mut Vm, this: Value, _args: &[Value]) -> R<Value> {
    let a = this_area(vm, this)?;
    let st = &mut page(vm).storage;
    if !st.items[a].is_empty() {
        st.items[a].clear();
        st.size[a] = Some(0);
        st.dirty[a] = true;
    }
    Ok(Value::UNDEFINED)
}

fn key(vm: &mut Vm, this: Value, args: &[Value]) -> R<Value> {
    let a = this_area(vm, this)?;
    if args.is_empty() {
        return Err(vm.type_error("Failed to execute 'key' on 'Storage': 1 argument required, but only 0 present."));
    }
    let n = vm.to_number(args[0])?;
    // unsigned long（ToUint32）
    let i = if n.is_finite() { (n as i64).rem_euclid(1 << 32) } else { 0 };
    let items = &page(vm).storage.items[a];
    if (i as usize) < items.len() {
        let k = items[i as usize].0.clone();
        return Ok(vm.new_str(&k));
    }
    Ok(Value::NULL)
}

fn length(vm: &mut Vm, this: Value, _args: &[Value]) -> R<Value> {
    let a = this_area(vm, this)?;
    Ok(Value::smi(page(vm).storage.items[a].len() as i32))
}

fn rs(vm: &mut Vm, v: Value) -> R<String> {
    let s = vm.to_string(v)?;
    Ok(vm.to_rust(s))
}

// ---- exotic ----

fn h_get(vm: &mut Vm, o: Value, k: Value) -> R<Option<Value>> {
    let Some(a) = area(vm, o) else { return Ok(None) };
    let Some(ks) = key_string(vm, k) else { return Ok(None) };
    load(vm, a);
    Ok(find(vm, a, &ks).map(|i| {
        let v = page(vm).storage.items[a][i].1.clone();
        vm.new_str(&v)
    }))
}

fn h_set(vm: &mut Vm, o: Value, k: Value, v: Value) -> R<bool> {
    let Some(a) = area(vm, o) else { return Ok(false) };
    let Some(ks) = key_string(vm, k) else { return Ok(false) };
    load(vm, a);
    let vs = rs(vm, v)?;
    put(vm, a, ks, vs)?;
    Ok(true)
}

fn h_delete(vm: &mut Vm, o: Value, k: Value) -> R<Option<bool>> {
    let Some(a) = area(vm, o) else { return Ok(None) };
    let Some(ks) = key_string(vm, k) else { return Ok(None) };
    load(vm, a);
    remove(vm, a, &ks);
    Ok(Some(true))
}

fn h_keys(vm: &mut Vm, o: Value, out: &mut Vec<Value>) -> R<()> {
    let Some(a) = area(vm, o) else { return Ok(()) };
    load(vm, a);
    let names: Vec<String> = page(vm).storage.items[a].iter().map(|(k, _)| k.clone()).collect();
    let hold = page(vm).storage.keys_hold.unwrap_or(Value::UNDEFINED);
    if hold != Value::UNDEFINED {
        let len = vm.atoms.length;
        vm.set(hold, len, Value::smi(0), hold)?;
    }
    for n in names {
        let idx = n.parse::<u32>().ok().filter(|i| alloc::format!("{}", i) == n && *i < (1 << 30));
        out.push(match idx {
            Some(i) => Value::smi(i as i32),
            None => {
                let s = vm.new_str(&n);
                if hold != Value::UNDEFINED {
                    vm.roots.push(s);
                    vm.array_push(hold, s);
                    vm.roots.pop();
                }
                s
            }
        });
    }
    Ok(())
}

fn illegal(vm: &mut Vm, _this: Value, _args: &[Value]) -> R<Value> {
    Err(vm.type_error("Illegal constructor"))
}

pub(crate) fn init(vm: &mut Vm) {
    exotic::register(TAG_STORAGE, Handlers { get: h_get, set: h_set, delete: h_delete, keys: h_keys, caps: |_, _| HOST_NAMED_GETTER | HOST_NAMED_SETTER | HOST_NAMED_DELETER });
    let hold = vm.new_array(0);
    vm.persistent.push(hold);
    page(vm).storage.keys_hold = Some(hold);
    let proto = vm.new_plain();
    vm.mark_prototype(proto);
    vm.persistent.push(proto);
    let c = builtins::ctor(vm, "Storage", 0, illegal, proto);
    let _ = c;
    builtins::method(vm, proto, "getItem", 1, get_item);
    builtins::method(vm, proto, "setItem", 2, set_item);
    builtins::method(vm, proto, "removeItem", 1, remove_item);
    builtins::method(vm, proto, "clear", 0, clear);
    builtins::method(vm, proto, "key", 1, key);
    builtins::accessor(vm, proto, "length", Some(length), None);
    let tag = vm.atoms.sym_to_string_tag;
    let n = vm.intern_str("Storage");
    vm.put(proto, tag, n, CONFIGURABLE);
    let shape = vm.exotic_shape(proto, 2);
    let g = vm.global;
    for (i, name) in ["localStorage", "sessionStorage"].iter().enumerate() {
        let o = vm.new_object(shape);
        vm.set_fixed(o, 0, Value::smi(TAG_STORAGE));
        vm.set_fixed(o, 1, Value::smi(i as i32));
        vm.put_str(g, name, o, WRITABLE | CONFIGURABLE | ENUMERABLE);
    }
}

impl crate::Page {
    /// localStorage と sessionStorage を空にする（利用者がサイトのデータを消したとき。アプリには書き戻さない）
    pub fn clear_storage(vm: &mut Vm) {
        let st = &mut page(vm).storage;
        for a in 0..2 {
            st.items[a].clear();
            (st.loaded[a], st.dirty[a], st.size[a]) = (true, false, Some(0));
        }
    }

    /// 変更があった localStorage と sessionStorage をアプリに書き戻す（アプリが適当な間隔で呼ぶ）
    pub fn flush_storage(vm: &mut Vm) {
        let p = page(vm);
        for a in 0..2 {
            if !core::mem::take(&mut p.storage.dirty[a]) || p.storage.loaded_origin.is_empty() {
                continue;
            }
            let (origin, items) = (&p.storage.loaded_origin, &p.storage.items[a]);
            if a == 0 {
                p.embedder.storage_save(origin, items);
            } else {
                p.embedder.session_save(origin, items);
            }
        }
    }
}
