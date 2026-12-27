//! Function、関数の prototype、arguments

use super::{arg, ctor, method};
use crate::bytecode;
use crate::object::{Desc, Loc, R};
use crate::shape::{self, CONFIGURABLE, ObjKind, WRITABLE};
use crate::value::Value;
use crate::vm::Vm;
use alloc::string::String;
use alloc::vec::Vec;

pub fn noop(_vm: &mut Vm, _this: Value, _args: &[Value]) -> R<Value> {
    Ok(Value::UNDEFINED)
}

/// 厳格でない普通の関数か
fn is_legacy_function(vm: &Vm, f: Value) -> bool {
    if !vm.heap_is_object(f) || vm.obj_kind(f) != ObjKind::Function {
        return false;
    }
    let flags = vm.code_flags(vm.fixed(f, 0));
    flags & (bytecode::STRICT | bytecode::ARROW | bytecode::GENERATOR | bytecode::ASYNC | bytecode::METHOD) == 0
}

/// 拡張の f.caller。実行中の呼び出し元が厳格でない普通の関数ならそれ、でなければ null
pub fn legacy_caller(vm: &Vm, f: Value) -> Value {
    let Some(i) = vm.frames.iter().rposition(|fr| fr.func == f) else { return Value::NULL };
    match i.checked_sub(1).map(|j| vm.frames[j].func) {
        Some(c) if is_legacy_function(vm, c) => c,
        _ => Value::NULL,
    }
}

pub fn init(vm: &mut Vm) {
    let g = vm.global;
    let ev = super::native(vm, "eval", 1, eval);
    vm.put_str(g, "eval", ev, crate::shape::WRITABLE | crate::shape::CONFIGURABLE);

    let fp = vm.intr.function_proto;
    let c = ctor(vm, "Function", 1, function_ctor, fp);
    vm.intr.function_ctor = c;
    vm.intr.call_fn = method(vm, fp, "call", 1, call);
    vm.intr.apply_fn = method(vm, fp, "apply", 2, apply);
    method(vm, fp, "bind", 1, bind);
    method(vm, fp, "toString", 0, to_string);
    let k = vm.atoms.sym_has_instance;
    let f = super::native(vm, "[Symbol.hasInstance]", 1, has_instance);
    vm.intr.has_instance_fn = f;
    // 書き込めない。後から属性を変えると辞書になり、call などの IC が効かなくなる
    let _ = vm.define_own(fp, k, Desc::data(f, 0));

    // %ThrowTypeError%。ジェネレータの return の目印にも使う
    let t = super::native(vm, "", 0, throw_type_error);
    vm.intr.throw_type_error = t;
    let lk = vm.atoms.length;
    let nk = vm.atoms.name;
    let z = Value::smi(0);
    let _ = vm.define_own(t, lk, Desc::data(z, 0));
    let e = vm.atoms.empty;
    let _ = vm.define_own(t, nk, Desc::data(e, 0));
    let _ = vm.prevent_extensions(t);
    let acc = vm.new_accessor(t, t);
    vm.intr.throw_type_error_accessor = acc;

    // caller と arguments（どちらも %ThrowTypeError% で投げる）
    for name in ["caller", "arguments"] {
        let k = vm.intern_str(name);
        vm.put(fp, k, acc, shape::ACCESSOR | CONFIGURABLE);
    }

    // arguments の形
    let op = vm.intr.object_proto;
    let s = vm.alloc_shape();
    shape::init(&mut vm.heap, s, ObjKind::Arguments, op, 3, 0);
    let s = key(vm, s, "length", WRITABLE | CONFIGURABLE);
    let s = key(vm, s, "callee", WRITABLE | CONFIGURABLE);
    let it = vm.atoms.sym_iterator;
    let s = match shape::find_transition(&vm.heap, s, it, WRITABLE | CONFIGURABLE) {
        Some(c) => c,
        None => vm.new_transition(s, it, WRITABLE | CONFIGURABLE),
    };
    vm.intr.arguments_shape = s;

    // 厳格な関数の arguments は callee が %ThrowTypeError% のアクセサ
    let s = vm.alloc_shape();
    shape::init(&mut vm.heap, s, ObjKind::Arguments, op, 3, 0);
    let s = key(vm, s, "length", WRITABLE | CONFIGURABLE);
    let s = key(vm, s, "callee", shape::ACCESSOR);
    let s = match shape::find_transition(&vm.heap, s, it, WRITABLE | CONFIGURABLE) {
        Some(c) => c,
        None => vm.new_transition(s, it, WRITABLE | CONFIGURABLE),
    };
    vm.intr.strict_arguments_shape = s;
}

fn key(vm: &mut Vm, s: Value, name: &str, attrs: u32) -> Value {
    let k = vm.intern_str(name);
    vm.new_transition(s, k, attrs)
}

fn throw_type_error(vm: &mut Vm, _this: Value, _args: &[Value]) -> R<Value> {
    Err(vm.type_error("'caller', 'callee', and 'arguments' properties may not be accessed"))
}

/// 関数の prototype を作る（初めて読まれたとき）
pub fn materialize_prototype(vm: &mut Vm, f: Value) -> Value {
    let code = vm.fixed(f, 0);
    if vm.multi_realm {
        let realm = vm.code_realm(code);
        return vm.with_realm(realm, |vm| materialize_prototype_in(vm, f));
    }
    materialize_prototype_in(vm, f)
}

fn materialize_prototype_in(vm: &mut Vm, f: Value) -> Value {
    let code = vm.fixed(f, 0);
    let flags = vm.code_flags(code);
    let p = if flags & bytecode::GENERATOR != 0 {
        let gp = if flags & bytecode::ASYNC != 0 { vm.intr.async_generator_proto } else { vm.intr.generator_proto };
        vm.new_plain_with(gp, 0)
    } else {
        let op = vm.intr.object_proto;
        let p = vm.new_plain_with(op, 4);
        let ck = vm.atoms.constructor;
        vm.put(p, ck, f, WRITABLE | CONFIGURABLE);
        p
    };
    let pk = vm.atoms.prototype;
    if let Some((Loc::Field(off) | Loc::Dict(_, off), _)) = vm.find_own(f, pk) {
        vm.heap.wv(off, p);
    }
    p
}

/// arguments オブジェクト（mapped にはしない）
pub fn create_arguments(vm: &mut Vm, args: &[Value], callee: Value) -> Value {
    let strict = vm.code_flags(vm.fixed(callee, 0)) & (bytecode::STRICT | bytecode::NON_SIMPLE) != 0;
    let s = if strict { vm.intr.strict_arguments_shape } else { vm.intr.arguments_shape };
    let callee = if strict { vm.intr.throw_type_error_accessor } else { callee };
    let o = vm.new_object(s);
    vm.roots.push(o);
    if !args.is_empty() {
        let e = vm.alloc_array(args.len());
        for (i, &v) in args.iter().enumerate() {
            vm.array_set(e, i as u32, v);
        }
        vm.heap.wv(o.off() + 8, e);
    }
    // 固定フィールド 2 つの後にスロット 3 つ
    let base = o.off() + shape::fixed_offset(2);
    vm.heap.wv(base, Value::smi(args.len() as i32));
    vm.heap.wv(base + 4, callee);
    let values = vm.intr.array_proto_values;
    vm.heap.wv(base + 8, values);
    vm.roots.pop();
    o
}

fn function_ctor(vm: &mut Vm, _this: Value, args: &[Value]) -> R<Value> {
    create_dynamic_function(vm, args, "function", |vm| vm.intr.function_proto)
}

/// CreateDynamicFunction。new Function(...) と、その仲間（GeneratorFunction など）
pub fn create_dynamic_function(vm: &mut Vm, args: &[Value], kind: &str, fallback: fn(&Vm) -> Value) -> R<Value> {
    if !vm.eval_allowed {
        return Err(vm.eval_error());
    }
    let mut params = String::new();
    let n = args.len();
    for (i, &a) in args.iter().enumerate().take(n.saturating_sub(1)) {
        if i > 0 {
            params.push(',');
        }
        let s = vm.to_string(a)?;
        params.push_str(&vm.to_rust(s));
    }
    let body = if n > 0 { vm.to_string(args[n - 1])? } else { vm.atoms.empty };
    let body = vm.to_rust(body);
    // 引数と本体は別々にも構文として正しくなければならない
    let only_params = alloc::format!("({} anonymous({}\n) {{\n}})", kind, params);
    let only_body = alloc::format!("({} anonymous(\n) {{\n{}\n}})", kind, body);
    let src = alloc::format!("({} anonymous({}\n) {{\n{}\n}})", kind, params, body);
    let mut code = Value::UNDEFINED;
    for text in [&only_params, &only_body, &src] {
        code = vm.compile(text, "anonymous").map_err(|e| {
            let m = e.strip_prefix("SyntaxError: ").unwrap_or(&e).into();
            let m: String = m;
            vm.syntax_error(&m)
        })?;
    }
    vm.roots.push(code);
    let r = vm.run_script(code);
    vm.roots.pop();
    let f = r?;
    let nt = vm.native_new_target;
    vm.roots.push(f);
    let proto = vm.proto_from_ctor(nt, fallback);
    vm.roots.pop();
    let proto = proto?;
    vm.set_prototype_of(f, proto)?;
    Ok(f)
}

fn call(vm: &mut Vm, this: Value, args: &[Value]) -> R<Value> {
    if !vm.is_callable(this) {
        return Err(vm.type_error("Function.prototype.call called on non-function"));
    }
    let t = arg(args, 0);
    let rest = if args.len() > 1 { &args[1..] } else { &[] };
    vm.call(this, t, rest)
}

fn apply(vm: &mut Vm, this: Value, args: &[Value]) -> R<Value> {
    if !vm.is_callable(this) {
        return Err(vm.type_error("Function.prototype.apply called on non-function"));
    }
    let t = arg(args, 0);
    let list = arg(args, 1);
    if list.is_nullish() {
        return vm.call(this, t, &[]);
    }
    let items = create_list_from_array_like(vm, list)?;
    let n = vm.roots.len();
    vm.roots.extend_from_slice(&items);
    let r = vm.call(this, t, &items);
    vm.roots.truncate(n);
    r
}

pub fn create_list_from_array_like(vm: &mut Vm, o: Value) -> R<Vec<Value>> {
    if !vm.heap_is_object(o) {
        return Err(vm.type_error("CreateListFromArrayLike called on non-object"));
    }
    if vm.is_array(o) && vm.has_plain_elements(o) {
        return Ok(vm.array_values(o));
    }
    let lk = vm.atoms.length;
    let len = vm.get(o, lk, o)?;
    let len = vm.to_length(len)? as u32;
    let mut out = Vec::with_capacity(len as usize);
    for i in 0..len {
        let k = vm.index_key(i);
        out.push(vm.get(o, k, o)?);
    }
    Ok(out)
}

fn bind(vm: &mut Vm, this: Value, args: &[Value]) -> R<Value> {
    if !vm.is_callable(this) {
        return Err(vm.type_error("Bind must be called on a function"));
    }
    let proto = vm.get_prototype_of(this)?;
    let flags = shape::CALLABLE | if vm.is_constructor(this) { shape::CONSTRUCTOR } else { 0 };
    let key = (proto.0, ObjKind::Bound as u8, 254u8 ^ flags as u8);
    let s = match vm.root_shapes.get(&key) {
        Some(&s) => s,
        None => {
            let s = vm.alloc_shape();
            shape::init(&mut vm.heap, s, ObjKind::Bound, proto, 2, flags);
            vm.root_shapes.insert(key, s);
            s
        }
    };
    let b = vm.new_object(s);
    vm.roots.push(b);
    vm.set_fixed(b, 0, this);
    vm.set_fixed(b, 1, arg(args, 0));
    if args.len() > 1 {
        let a = vm.alloc_array(args.len() - 1);
        for (i, &v) in args[1..].iter().enumerate() {
            vm.array_set(a, i as u32, v);
        }
        vm.set_fixed(b, 2, a);
    } else {
        vm.set_fixed(b, 2, Value(0));
    }
    // length と name
    let lk = vm.atoms.length;
    let mut len = 0.0;
    if vm.get_own_property(this, lk)?.is_some() {
        let l = vm.get(this, lk, this)?;
        if vm.is_number(l) {
            let l = vm.num(l);
            len = if l == f64::INFINITY {
                f64::INFINITY
            } else if l.is_finite() {
                (libm::trunc(l) - (args.len().saturating_sub(1)) as f64).max(0.0)
            } else {
                0.0
            };
        }
    }
    let lv = vm.number(len);
    vm.put(b, lk, lv, CONFIGURABLE);
    let nk = vm.atoms.name;
    let n = vm.get(this, nk, this)?;
    let n = if vm.is_string(n) { n } else { vm.atoms.empty };
    let pre = vm.new_str("bound ");
    let name = vm.concat(pre, n);
    vm.put(b, nk, name, CONFIGURABLE);
    vm.roots.pop();
    Ok(b)
}

fn to_string(vm: &mut Vm, this: Value, _args: &[Value]) -> R<Value> {
    if !vm.is_callable(this) {
        return Err(vm.type_error("Function.prototype.toString requires that 'this' be a Function"));
    }
    if vm.obj_kind(this) == ObjKind::Function {
        let code = vm.fixed(this, 0);
        let (source, span) = vm.code_span(code);
        let (a, b) = vm.code_texts.get(&code).copied().unwrap_or(span);
        let src = vm.sources[source as usize].clone();
        let text = src.text.get(a as usize..b as usize).unwrap_or("function () { [native code] }");
        return Ok(vm.new_str(text));
    }
    let nk = vm.atoms.name;
    let n = vm.get(this, nk, this)?;
    let n = if vm.is_string(n) { vm.to_rust(n) } else { String::new() };
    // IdentifierName にならない名前（$& など）は NativeFunction の文法に合わないので省く
    let ident = n.chars().next().is_some_and(|c| c.is_alphabetic() || c == '$' || c == '_')
        && n.chars().all(|c| c.is_alphanumeric() || c == '$' || c == '_');
    let n = if ident { n } else { String::new() };
    let s = alloc::format!("function {}() {{ [native code] }}", n);
    Ok(vm.new_str(&s))
}

fn has_instance(vm: &mut Vm, this: Value, args: &[Value]) -> R<Value> {
    Ok(Value::bool(vm.ordinary_has_instance(this, arg(args, 0))?))
}

pub(crate) fn eval(vm: &mut Vm, _this: Value, args: &[Value]) -> R<Value> {
    vm.indirect_eval(arg(args, 0))
}
