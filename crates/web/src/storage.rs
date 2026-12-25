//! localStorage / sessionStorage
//!
//! Storage は exotic な Host オブジェクト（tag TAG_STORAGE、固定 1 = 領域の番号 0 local / 1 session）。
//! 中身は Page の Rust 側の表。最初に触れたときにアプリから読み、変更は `Page::flush_storage` で書き戻す。
//! iframe でつながった、出どころの同じ文書は、同じ表を使う。

use alloc::rc::{Rc, Weak};
use alloc::string::String;
use alloc::vec::Vec;
use core::cell::{RefCell, RefMut};

use i3engine_js::builtins::{self, arg};
use i3engine_js::shape::{CONFIGURABLE, ENUMERABLE, WRITABLE};
use i3engine_js::{R, Value, Vm};

use crate::encoding::dom_error;
use crate::exotic::{self, Handlers, HOST_NAMED_DELETER, HOST_NAMED_GETTER, HOST_NAMED_SETTER};
use crate::page;

pub const TAG_STORAGE: i32 = 20;
/// キーと値の UTF-16 の長さの合計の上限（約 5MB）
const QUOTA: usize = 5 * 1024 * 1024;

/// 1 つの領域の中身
#[derive(Default)]
pub(crate) struct Area {
    items: Vec<(String, String)>,
    dirty: bool,
    /// 使用量（UTF-16 の長さの合計）。変わったら None にして数え直す
    size: Option<usize>,
}

/// iframe でつながった文書が使っている領域（番号、出どころ）
type Shelf = Rc<RefCell<Vec<(usize, String, Weak<RefCell<Area>>)>>>;

#[derive(Default)]
pub(crate) struct Stores {
    areas: [Option<Rc<RefCell<Area>>>; 2],
    pub(crate) shelf: Shelf,
    loaded_origin: String,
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
    if page(vm).storage.areas[a].is_some() {
        return;
    }
    let o = origin(vm);
    let p = page(vm);
    if o == "null" {
        p.storage.areas[a] = Some(Rc::default());
        return;
    }
    let shelf = p.storage.shelf.clone();
    let mut shelf = shelf.borrow_mut();
    shelf.retain(|(_, _, area)| area.strong_count() > 0);
    let shared = shelf.iter().find(|(b, origin, _)| *b == a && *origin == o).and_then(|(_, _, area)| area.upgrade());
    let found = shared.unwrap_or_else(|| {
        let items = if a == 0 { p.embedder.storage_load(&o) } else { p.embedder.session_load(&o) };
        let area = Rc::new(RefCell::new(Area { items, ..Area::default() }));
        shelf.push((a, o.clone(), Rc::downgrade(&area)));
        area
    });
    p.storage.areas[a] = Some(found);
    p.storage.loaded_origin = o;
}

/// 領域の中身。load のあとで使い、JS を動かす前に手放す
fn contents(vm: &Vm, a: usize) -> RefMut<'_, Area> {
    page(vm).storage.areas[a].as_ref().expect("load の前").borrow_mut()
}

fn key_string(vm: &mut Vm, key: Value) -> Option<String> {
    if key.is_smi() {
        return Some(alloc::format!("{}", key.as_smi()));
    }
    if vm.is_string(key) { Some(vm.to_rust(key)) } else { None }
}

impl Area {
    fn find(&self, k: &str) -> Option<usize> {
        self.items.iter().position(|(n, _)| n == k)
    }

    fn get(&self, k: &str) -> Option<String> {
        self.find(k).map(|i| self.items[i].1.clone())
    }

    fn used(&mut self) -> usize {
        let items = &self.items;
        *self.size.get_or_insert_with(|| items.iter().map(|(k, v)| k.encode_utf16().count() + v.encode_utf16().count()).sum())
    }

    /// 上限を超えるなら、変えずに false
    fn put(&mut self, k: &str, v: String) -> bool {
        let i = self.find(k);
        let old = i.map_or(0, |i| self.items[i].1.encode_utf16().count());
        let add = v.encode_utf16().count() + if i.is_none() { k.encode_utf16().count() } else { 0 };
        let now = self.used();
        if now + add > QUOTA + old {
            return false;
        }
        match i {
            Some(i) if self.items[i].1 == v => return true,
            Some(i) => self.items[i].1 = v,
            None => self.items.push((k.into(), v)),
        }
        self.size = Some(now - old + add);
        self.dirty = true;
        true
    }
}

fn put(vm: &mut Vm, a: usize, k: String, v: String) -> R<()> {
    let ok = contents(vm, a).put(&k, v);
    if ok {
        return Ok(());
    }
    Err(dom_error(vm, &alloc::format!("Failed to execute 'setItem' on 'Storage': Setting the value of '{}' exceeded the quota.", k), "QuotaExceededError"))
}

fn get_item(vm: &mut Vm, this: Value, args: &[Value]) -> R<Value> {
    let a = this_area(vm, this)?;
    if args.is_empty() {
        return Err(vm.type_error("Failed to execute 'getItem' on 'Storage': 1 argument required, but only 0 present."));
    }
    let k = rs(vm, args[0])?;
    let v = contents(vm, a).get(&k);
    Ok(v.map_or(Value::NULL, |v| vm.new_str(&v)))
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
    let mut area = contents(vm, a);
    if let Some(i) = area.find(k) {
        area.items.remove(i);
        area.size = None;
        area.dirty = true;
    }
}

fn clear(vm: &mut Vm, this: Value, _args: &[Value]) -> R<Value> {
    let a = this_area(vm, this)?;
    let mut area = contents(vm, a);
    if !area.items.is_empty() {
        *area = Area { dirty: true, ..Area::default() };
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
    let k = contents(vm, a).items.get(i as usize).map(|(k, _)| k.clone());
    Ok(k.map_or(Value::NULL, |k| vm.new_str(&k)))
}

fn length(vm: &mut Vm, this: Value, _args: &[Value]) -> R<Value> {
    let a = this_area(vm, this)?;
    let n = contents(vm, a).items.len();
    Ok(Value::smi(n as i32))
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
    let v = contents(vm, a).get(&ks);
    Ok(v.map(|v| vm.new_str(&v)))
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
    let names: Vec<String> = contents(vm, a).items.iter().map(|(k, _)| k.clone()).collect();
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
            let Some(area) = &p.storage.areas[a] else { continue };
            let mut area = area.borrow_mut();
            if !core::mem::take(&mut area.dirty) || p.storage.loaded_origin.is_empty() {
                continue;
            }
            let (origin, items) = (&p.storage.loaded_origin, &area.items);
            if a == 0 {
                p.embedder.storage_save(origin, items);
            } else {
                p.embedder.session_save(origin, items);
            }
        }
    }
}
