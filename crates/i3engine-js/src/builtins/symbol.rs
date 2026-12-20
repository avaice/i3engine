//! Symbol
//!
//! 登録簿（Symbol.for）は null プロトタイプの辞書オブジェクトで、symbol_ctor の data（固定フィールド 1）に持つ。
//! キーは説明の文字列、値は Symbol

use super::{arg, constant, ctor, method, native};
use crate::object::R;
use crate::shape::{CONFIGURABLE, ObjKind};
use crate::value::Value;
use crate::vm::Vm;

pub fn init(vm: &mut Vm) {
    let op = vm.intr.object_proto;
    let proto = vm.new_plain_with(op, 0);
    vm.intr.symbol_proto = proto;
    let c = ctor(vm, "Symbol", 0, symbol_ctor, proto);
    vm.intr.symbol_ctor = c;

    // 登録簿は Realm をまたいで 1 つ（最初の Realm のものを使う）
    let reg = if vm.realm == 0 {
        let reg = vm.new_plain_with(Value::NULL, 0);
        vm.to_dict(reg);
        reg
    } else {
        vm.fixed(vm.realms[0].intr.symbol_ctor, 1)
    };
    vm.set_fixed(c, 1, reg);

    method(vm, c, "for", 1, symbol_for);
    method(vm, c, "keyFor", 1, symbol_key_for);
    let wk = [
        ("iterator", vm.atoms.sym_iterator),
        ("asyncIterator", vm.atoms.sym_async_iterator),
        ("hasInstance", vm.atoms.sym_has_instance),
        ("toPrimitive", vm.atoms.sym_to_primitive),
        ("toStringTag", vm.atoms.sym_to_string_tag),
        ("species", vm.atoms.sym_species),
        ("isConcatSpreadable", vm.atoms.sym_is_concat_spreadable),
        ("unscopables", vm.atoms.sym_unscopables),
        ("match", vm.atoms.sym_match),
        ("matchAll", vm.atoms.sym_match_all),
        ("replace", vm.atoms.sym_replace),
        ("search", vm.atoms.sym_search),
        ("split", vm.atoms.sym_split),
        ("dispose", vm.atoms.sym_dispose),
        ("asyncDispose", vm.atoms.sym_async_dispose),
        ("metadata", vm.atoms.sym_metadata),
    ];
    for (name, sym) in wk {
        constant(vm, c, name, sym);
    }

    method(vm, proto, "toString", 0, symbol_to_string);
    method(vm, proto, "valueOf", 0, symbol_value_of);
    super::accessor(vm, proto, "description", Some(symbol_description), None);
    let tp = native(vm, "[Symbol.toPrimitive]", 1, symbol_to_primitive);
    let k = vm.atoms.sym_to_primitive;
    vm.put(proto, k, tp, CONFIGURABLE);
    let tag = vm.new_str("Symbol");
    let k = vm.atoms.sym_to_string_tag;
    vm.put(proto, k, tag, CONFIGURABLE);
}

/// Symbol の説明（なければ undefined）
pub fn description(vm: &Vm, sym: Value) -> Value {
    vm.heap.rv(sym.off() + 4)
}

/// "Symbol(説明)"
pub fn descriptive_string(vm: &mut Vm, sym: Value) -> Value {
    let d = description(vm, sym);
    let open = vm.new_str("Symbol(");
    vm.roots.push(open);
    let mut s = open;
    if d != Value::UNDEFINED {
        s = vm.concat(s, d);
    }
    let close = vm.new_str(")");
    let r = vm.concat(s, close);
    vm.roots.pop();
    r
}

fn symbol_ctor(vm: &mut Vm, this: Value, args: &[Value]) -> R<Value> {
    if this == Value::HOLE {
        return Err(vm.type_error("Symbol is not a constructor"));
    }
    let d = arg(args, 0);
    let desc = if d == Value::UNDEFINED { d } else { vm.to_string(d)? };
    Ok(vm.new_symbol(desc))
}

fn symbol_for(vm: &mut Vm, _this: Value, args: &[Value]) -> R<Value> {
    let s = vm.to_string(arg(args, 0))?;
    let reg = vm.fixed(vm.intr.symbol_ctor, 1);
    let key = vm.to_key(s)?;
    let found = vm.get(reg, key, reg)?;
    if found != Value::UNDEFINED {
        return Ok(found);
    }
    let sym = vm.new_symbol(s);
    vm.roots.push(sym);
    vm.put(reg, key, sym, crate::shape::DEFAULT);
    vm.roots.pop();
    Ok(sym)
}

fn symbol_key_for(vm: &mut Vm, _this: Value, args: &[Value]) -> R<Value> {
    let sym = arg(args, 0);
    if !vm.is_symbol(sym) {
        let d = vm.describe(sym);
        return Err(vm.type_error(&alloc::format!("{} is not a symbol", d)));
    }
    let d = description(vm, sym);
    if d == Value::UNDEFINED {
        return Ok(Value::UNDEFINED);
    }
    let reg = vm.fixed(vm.intr.symbol_ctor, 1);
    let key = vm.to_key(d)?;
    let found = vm.get(reg, key, reg)?;
    Ok(if found == sym { d } else { Value::UNDEFINED })
}

/// Symbol.for で登録されたシンボルか
pub fn is_registered(vm: &mut Vm, sym: Value) -> bool {
    let d = description(vm, sym);
    if d == Value::UNDEFINED {
        return false;
    }
    let reg = vm.fixed(vm.intr.symbol_ctor, 1);
    match vm.to_key(d).and_then(|key| vm.get(reg, key, reg)) {
        Ok(found) => found == sym,
        Err(_) => false,
    }
}

fn this_symbol(vm: &mut Vm, this: Value, what: &str) -> R<Value> {
    if vm.is_symbol(this) {
        return Ok(this);
    }
    if vm.heap_is_object(this) && vm.obj_kind(this) == ObjKind::Primitive {
        let p = vm.fixed(this, 0);
        if vm.is_symbol(p) {
            return Ok(p);
        }
    }
    Err(vm.type_error(&alloc::format!("{} requires that 'this' be a Symbol", what)))
}

fn symbol_to_string(vm: &mut Vm, this: Value, _args: &[Value]) -> R<Value> {
    let s = this_symbol(vm, this, "Symbol.prototype.toString")?;
    Ok(descriptive_string(vm, s))
}

fn symbol_value_of(vm: &mut Vm, this: Value, _args: &[Value]) -> R<Value> {
    this_symbol(vm, this, "Symbol.prototype.valueOf")
}

fn symbol_to_primitive(vm: &mut Vm, this: Value, _args: &[Value]) -> R<Value> {
    this_symbol(vm, this, "Symbol.prototype [ @@toPrimitive ]")
}

fn symbol_description(vm: &mut Vm, this: Value, _args: &[Value]) -> R<Value> {
    let s = this_symbol(vm, this, "Symbol.prototype.description")?;
    Ok(description(vm, s))
}
