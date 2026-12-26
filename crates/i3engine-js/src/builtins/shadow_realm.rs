//! ShadowRealm: 別の Realm でスクリプトを評価する。値は関数だけが境界をまたげる（wrapped function exotic object）

use super::{arg, closure, ctor, method};
use crate::builtins::promise::{self, Cap};
use crate::object::R;
use crate::shape::{CONFIGURABLE, ObjKind};
use crate::value::Value;
use crate::vm::Vm;
use alloc::string::String;

pub fn init(vm: &mut Vm) {
    let op = vm.intr.object_proto;
    let proto = vm.new_plain_with(op, 0);
    vm.intr.shadow_realm_proto = proto;
    ctor(vm, "ShadowRealm", 0, shadow_realm_ctor, proto);
    method(vm, proto, "evaluate", 1, evaluate);
    method(vm, proto, "importValue", 2, import_value);
    let tag = vm.atoms.sym_to_string_tag;
    let n = vm.new_str("ShadowRealm");
    vm.put(proto, tag, n, CONFIGURABLE);
}

fn shadow_realm_ctor(vm: &mut Vm, this: Value, _args: &[Value]) -> R<Value> {
    if this != Value::HOLE {
        return Err(vm.type_error("Constructor ShadowRealm requires 'new'"));
    }
    let nt = vm.native_new_target;
    let proto = vm.proto_from_ctor(nt, |vm| vm.intr.shadow_realm_proto)?;
    let realm = vm.create_realm();
    vm.roots.push(proto);
    // 使い終えた文書の中では、o に番号を入れるまで、どこからも届かない Realm として GC に捨てられる
    let o = vm.with_pinned(&[realm], |vm| {
        let s = vm.root_shape(ObjKind::ShadowRealm, proto, 0);
        let o = vm.new_object(s);
        vm.set_fixed(o, 0, Value::smi(realm as i32));
        o
    });
    vm.roots.pop();
    Ok(o)
}

/// this の ShadowRealm が持つ Realm の番号
fn this_realm(vm: &mut Vm, this: Value) -> R<u32> {
    if vm.heap_is_object(this) && vm.obj_kind(this) == ObjKind::ShadowRealm {
        return Ok(vm.fixed(this, 0).as_smi() as u32);
    }
    Err(vm.type_error("Method called on incompatible receiver, expected a ShadowRealm"))
}

fn evaluate(vm: &mut Vm, this: Value, args: &[Value]) -> R<Value> {
    let eval_realm = this_realm(vm, this)?;
    let src = arg(args, 0);
    if !vm.is_string(src) {
        return Err(vm.type_error("ShadowRealm.prototype.evaluate requires a string"));
    }
    if !vm.eval_allowed {
        return Err(vm.eval_error());
    }
    let text = vm.to_rust(src);
    let caller = vm.realm;
    let code = match vm.with_realm(eval_realm, |vm| vm.compile(&text, "ShadowRealm")) {
        Ok(c) => c,
        Err(e) => {
            let m: String = e.strip_prefix("SyntaxError: ").unwrap_or(&e).into();
            return Err(vm.syntax_error(&m));
        }
    };
    vm.roots.push(code);
    let r = vm.run_script(code);
    vm.roots.pop();
    match r {
        Ok(v) => get_wrapped_value(vm, caller, v),
        Err(e) => {
            let text = vm.error_text(e);
            Err(vm.type_error(&alloc::format!("ShadowRealm evaluation threw: {}", text)))
        }
    }
}

/// GetWrappedValue: 関数は realm の wrapped function にし、他のオブジェクトは TypeError
pub fn get_wrapped_value(vm: &mut Vm, realm: u32, v: Value) -> R<Value> {
    if !vm.heap_is_object(v) {
        return Ok(v);
    }
    if !vm.is_callable(v) {
        return Err(vm.type_error("Cannot pass a non-callable object across a ShadowRealm boundary"));
    }
    wrapped_function_create(vm, realm, v)
}

/// WrappedFunctionCreate
fn wrapped_function_create(vm: &mut Vm, realm: u32, target: Value) -> R<Value> {
    let fproto = if realm == vm.realm { vm.intr.function_proto } else { vm.realms[realm as usize].intr.function_proto };
    vm.roots.push(target);
    let s = vm.root_shape(ObjKind::Wrapped, fproto, 2);
    let w = vm.new_object(s);
    vm.set_fixed(w, 0, target);
    vm.set_fixed(w, 1, Value::smi(realm as i32));
    vm.roots.push(w);
    let r = copy_name_and_length(vm, w, target);
    vm.roots.truncate(vm.roots.len() - 2);
    match r {
        Ok(()) => Ok(w),
        Err(_) => Err(vm.type_error("Cannot wrap the function across a ShadowRealm boundary")),
    }
}

/// CopyNameAndLength
fn copy_name_and_length(vm: &mut Vm, f: Value, target: Value) -> R<()> {
    let lk = vm.atoms.length;
    let mut l = 0.0;
    if vm.get_own_property(target, lk)?.is_some() {
        let tl = vm.get(target, lk, target)?;
        if vm.is_number(tl) {
            let n = vm.num(tl);
            l = if n == f64::INFINITY {
                n
            } else if n == f64::NEG_INFINITY {
                0.0
            } else {
                vm.to_integer_or_infinity(tl)?.max(0.0)
            };
        }
    }
    let lv = vm.number(l);
    vm.put(f, lk, lv, CONFIGURABLE);
    let nk = vm.atoms.name;
    let n = vm.get(target, nk, target)?;
    let n = if vm.is_string(n) { n } else { vm.atoms.empty };
    vm.put(f, nk, n, CONFIGURABLE);
    Ok(())
}

/// wrapped function の [[Call]]。現在の Realm は wrapped function の Realm（呼ぶ側）
pub fn call_wrapped(vm: &mut Vm, f: Value, this: Value, args: &[Value]) -> R<Value> {
    let target = vm.fixed(f, 0);
    let caller = vm.fixed(f, 1).as_smi() as u32;
    vm.switch_realm(caller);
    let target_realm = vm.function_realm(target)?;
    let mark = vm.roots.len();
    for &a in args {
        match get_wrapped_value(vm, target_realm, a) {
            Ok(w) => vm.roots.push(w),
            Err(e) => {
                vm.roots.truncate(mark);
                return Err(e);
            }
        }
    }
    let wrapped_this = match get_wrapped_value(vm, target_realm, this) {
        Ok(w) => w,
        Err(e) => {
            vm.roots.truncate(mark);
            return Err(e);
        }
    };
    vm.roots.push(wrapped_this);
    let wrapped_args = vm.roots[mark..vm.roots.len() - 1].to_vec();
    let r = vm.call(target, wrapped_this, &wrapped_args);
    vm.roots.truncate(mark);
    match r {
        Ok(v) => get_wrapped_value(vm, caller, v),
        Err(_) => Err(vm.type_error("Wrapped function threw an exception")),
    }
}

fn import_value(vm: &mut Vm, this: Value, args: &[Value]) -> R<Value> {
    let eval_realm = this_realm(vm, this)?;
    let spec = vm.to_string(arg(args, 0))?;
    let export_name = arg(args, 1);
    if !vm.is_string(export_name) {
        return Err(vm.type_error("exportName must be a string"));
    }
    vm.roots.push(spec);
    // 呼び出し元のスクリプトからの相対で解く
    let source = vm.frames.last().map(|f| vm.code_span(f.code).0).unwrap_or(0);
    let inner = vm.with_realm(eval_realm, |vm| vm.import_call(spec, Value::UNDEFINED, source, 0));
    vm.roots.pop();
    let inner = inner?;
    vm.roots.push(inner);
    let result = promise::new_promise(vm);
    vm.roots.push(result);
    let on_ful = closure(vm, "", 1, import_fulfilled, export_name);
    vm.roots.push(on_ful);
    let on_rej = closure(vm, "", 1, import_rejected, Value::UNDEFINED);
    let cap = Cap { promise: result, resolve: Value::UNDEFINED, reject: Value::UNDEFINED };
    promise::perform_then(vm, inner, on_ful, on_rej, Some(cap));
    vm.roots.truncate(vm.roots.len() - 3);
    Ok(result)
}

fn import_fulfilled(vm: &mut Vm, _this: Value, args: &[Value]) -> R<Value> {
    let exports = arg(args, 0);
    let name = super::data(vm);
    let key = vm.to_key(name)?;
    if vm.get_own_property(exports, key)?.is_none() {
        return Err(vm.type_error("The module does not export the requested name"));
    }
    let v = vm.get(exports, key, exports)?;
    let realm = vm.realm;
    get_wrapped_value(vm, realm, v)
}

fn import_rejected(vm: &mut Vm, _this: Value, _args: &[Value]) -> R<Value> {
    Err(vm.type_error("Failed to import the module"))
}
