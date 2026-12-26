//! GeneratorFunction・AsyncFunction・AsyncGeneratorFunction コンストラクタ

use super::function::create_dynamic_function;
use super::native_index;
use crate::object::R;
use crate::shape::CONFIGURABLE;
use crate::value::Value;
use crate::vm::{NativeFn, Vm};

fn generator_function(vm: &mut Vm, _this: Value, args: &[Value]) -> R<Value> {
    create_dynamic_function(vm, args, "function*", |vm| vm.intr.generator_function_proto)
}

fn async_function(vm: &mut Vm, _this: Value, args: &[Value]) -> R<Value> {
    create_dynamic_function(vm, args, "async function", |vm| vm.intr.async_function_proto)
}

fn async_generator_function(vm: &mut Vm, _this: Value, args: &[Value]) -> R<Value> {
    create_dynamic_function(vm, args, "async function*", |vm| vm.intr.async_generator_function_proto)
}

/// グローバルに置かないコンストラクタ
fn make(vm: &mut Vm, name: &'static str, f: NativeFn, proto: Value) {
    let i = native_index(vm, name, 1, f, false);
    let s = vm.intr.ctor_native_shape;
    let c = vm.new_object(s);
    let v = vm.native_value(i);
    vm.set_fixed(c, 0, v);
    let pk = vm.atoms.prototype;
    vm.put(c, pk, proto, 0);
    let ck = vm.atoms.constructor;
    vm.put(proto, ck, c, CONFIGURABLE);
    let fc = vm.intr.function_ctor;
    let _ = vm.set_prototype_of(c, fc);
}

pub fn init(vm: &mut Vm) {
    let p = vm.intr.generator_function_proto;
    make(vm, "GeneratorFunction", generator_function, p);
    let p = vm.intr.async_function_proto;
    make(vm, "AsyncFunction", async_function, p);
    let p = vm.intr.async_generator_function_proto;
    make(vm, "AsyncGeneratorFunction", async_generator_function, p);
}
