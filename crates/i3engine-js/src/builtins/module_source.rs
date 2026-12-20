//! %AbstractModuleSource%（source phase imports）。グローバルには置かず、ホストが必要に応じて公開する

use super::{accessor_key, ctor_native};
use crate::object::R;
use crate::value::Value;
use crate::vm::Vm;

/// %AbstractModuleSource% を作って返す（呼ぶたびに新しく作る）
pub fn create(vm: &mut Vm) -> Value {
    let op = vm.intr.object_proto;
    let proto = vm.new_plain_with(op, 2);
    vm.roots.push(proto);
    let c = ctor_native(vm, "AbstractModuleSource", 0, construct, proto);
    vm.roots.push(c);
    let tag = vm.atoms.sym_to_string_tag;
    accessor_key(vm, proto, tag, "get [Symbol.toStringTag]", Some(get_tag), None);
    vm.roots.truncate(vm.roots.len() - 2);
    c
}

fn construct(vm: &mut Vm, _this: Value, _args: &[Value]) -> R<Value> {
    Err(vm.type_error("AbstractModuleSource is not a constructor"))
}

/// [[ModuleSourceClassName]] を持つオブジェクトはまだない
fn get_tag(_vm: &mut Vm, _this: Value, _args: &[Value]) -> R<Value> {
    Ok(Value::UNDEFINED)
}
