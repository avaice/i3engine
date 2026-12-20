//! FontFace / document.fonts（js/fonts.js）の下請け。フォントの実体はアプリが持つ

use i3engine_js::builtins::{self, arg};
use i3engine_js::{R, Value, Vm};

use crate::encoding::bytes_of;
use crate::page;

/// N.fontAdd(id, css, bytes) → 使えるか
fn add(vm: &mut Vm, _this: Value, args: &[Value]) -> R<Value> {
    let id = vm.to_number(arg(args, 0))? as u32;
    let css = vm.to_rust(arg(args, 1));
    let Some(bytes) = bytes_of(vm, arg(args, 2)) else { return Ok(Value::FALSE) };
    let bytes: &[u8] = bytes;
    let bytes = bytes.to_vec();
    Ok(Value::bool(page(vm).embedder.font_add(id, &css, &bytes)))
}

fn remove(vm: &mut Vm, _this: Value, args: &[Value]) -> R<Value> {
    let id = vm.to_number(arg(args, 0))? as u32;
    page(vm).embedder.font_remove(id);
    Ok(Value::UNDEFINED)
}

/// N.fontState(family, force)
fn state(vm: &mut Vm, _this: Value, args: &[Value]) -> R<Value> {
    let family = vm.to_rust(arg(args, 0));
    let force = vm.to_boolean(arg(args, 1));
    let s = page(vm).embedder.font_state(&family, force);
    Ok(Value::smi(i32::from(s)))
}

pub(crate) fn natives(vm: &mut Vm, n: Value) {
    builtins::method(vm, n, "fontAdd", 3, add);
    builtins::method(vm, n, "fontRemove", 1, remove);
    builtins::method(vm, n, "fontState", 2, state);
}
