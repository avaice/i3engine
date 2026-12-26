//! Host オブジェクトの名前つき・添字つきプロパティ（WebIDL の named/indexed getter）
//!
//! vm.host_hooks は 1 つだけなので、ここが唯一の HostHooks を入れ、
//! オブジェクトの tag（固定フィールド 0）ごとの `Handlers` に振り分ける。
//! 使う側は `register(tag, handlers)` を init で呼び、オブジェクトは `vm.exotic_shape` で作る。

use alloc::vec::Vec;

use i3engine_js::shape::ObjKind;
use i3engine_js::vm::HostHooks;
pub use i3engine_js::vm::{HOST_OVERRIDE_BUILTINS, HOST_PROTO_NAMES, HOST_INDEXED_GETTER, HOST_NAMED_DELETER, HOST_NAMED_GETTER, HOST_NAMED_SETTER, HOST_UNENUMERABLE_NAMES};
use i3engine_js::{R, Value, Vm};

use crate::page;

#[derive(Clone, Copy)]
pub struct Handlers {
    pub get: fn(&mut Vm, Value, Value) -> R<Option<Value>>,
    pub set: fn(&mut Vm, Value, Value, Value) -> R<bool>,
    pub delete: fn(&mut Vm, Value, Value) -> R<Option<bool>>,
    pub keys: fn(&mut Vm, Value, &mut Vec<Value>) -> R<()>,
    pub caps: fn(&mut Vm, Value) -> u16,
}

/// (tag, ハンドラ)。数個なので線形探索
pub(crate) type Table = Vec<(i32, Handlers)>;

pub fn register(vm: &Vm, tag: i32, h: Handlers) {
    let table = &mut page(vm).exotics;
    table.retain(|e| e.0 != tag);
    table.push((tag, h));
}

fn find(vm: &Vm, o: Value) -> Option<Handlers> {
    if !vm.heap_is_object(o) || vm.obj_kind(o) != ObjKind::Host {
        return None;
    }
    let t = vm.host_tag(o)?;
    page(vm).exotics.iter().find(|e| e.0 == t).map(|e| e.1)
}

/// o の中身を持つ Realm で f をする
fn inside<T>(vm: &mut Vm, o: Value, f: impl FnOnce(&mut Vm) -> T) -> T {
    match vm.host_realm(o) {
        Some(realm) if realm != vm.current_realm() => vm.with_realm(realm, f),
        _ => f(vm),
    }
}

fn get(vm: &mut Vm, o: Value, k: Value) -> R<Option<Value>> {
    inside(vm, o, |vm| match find(vm, o) {
        Some(h) => (h.get)(vm, o, k),
        None => Ok(None),
    })
}
fn set(vm: &mut Vm, o: Value, k: Value, v: Value) -> R<bool> {
    inside(vm, o, |vm| match find(vm, o) {
        Some(h) => (h.set)(vm, o, k, v),
        None => Ok(false),
    })
}
fn delete(vm: &mut Vm, o: Value, k: Value) -> R<Option<bool>> {
    inside(vm, o, |vm| match find(vm, o) {
        Some(h) => (h.delete)(vm, o, k),
        None => Ok(None),
    })
}
fn keys(vm: &mut Vm, o: Value, out: &mut Vec<Value>) -> R<()> {
    inside(vm, o, |vm| match find(vm, o) {
        Some(h) => (h.keys)(vm, o, out),
        None => Ok(()),
    })
}

fn caps(vm: &mut Vm, o: Value) -> u16 {
    inside(vm, o, |vm| match find(vm, o) {
        Some(h) => (h.caps)(vm, o),
        None => 0,
    })
}

/// 呼び出せるのは document.all だけ
fn call(vm: &mut Vm, o: Value, _: Value, args: &[Value]) -> R<Value> {
    inside(vm, o, |vm| crate::lists::all_call(vm, o, args))
}

pub(crate) fn install(vm: &mut Vm) {
    vm.host_hooks = Some(HostHooks { get, set, delete, keys, caps, call });
}
