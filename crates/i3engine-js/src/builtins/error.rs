//! Error とその仲間

use super::{arg, ctor, method};
use crate::object::R;
use crate::shape::{CONFIGURABLE, ObjKind, WRITABLE};
use crate::value::Value;
use crate::vm::Vm;
use alloc::string::String;

impl Vm {
    pub fn make_error(&mut self, proto: Value, msg: &str) -> Value {
        let s = self.root_shape(ObjKind::Error, proto, 2);
        let e = self.new_object(s);
        self.roots.push(e);
        let m = self.new_str(msg);
        let mk = self.atoms.message;
        self.put(e, mk, m, WRITABLE | CONFIGURABLE);
        self.add_stack(e);
        self.roots.pop();
        e
    }

    pub fn type_error(&mut self, msg: &str) -> Value {
        let p = self.intr.type_error_proto;
        self.make_error(p, msg)
    }
    pub fn range_error(&mut self, msg: &str) -> Value {
        let p = self.intr.range_error_proto;
        self.make_error(p, msg)
    }
    pub fn reference_error(&mut self, msg: &str) -> Value {
        let p = self.intr.reference_error_proto;
        self.make_error(p, msg)
    }
    /// eval_allowed でないときに、文字をコードにしようとした
    pub fn eval_error(&mut self) -> Value {
        let p = self.intr.eval_error_proto;
        self.make_error(p, "Evaluating a string as JavaScript violates the document's Content Security Policy.")
    }
    pub fn syntax_error(&mut self, msg: &str) -> Value {
        let p = self.intr.syntax_error_proto;
        self.make_error(p, msg)
    }

    /// stack（どこで作られたか）の材料を控える: [見出し, (関数名, ソースの番号, 行, 桁)...]。
    /// 文字列にするのは読まれたとき（stack_text）
    pub(crate) fn add_stack(&mut self, e: Value) {
        let head = self.error_text(e);
        let head = self.new_str(&head);
        self.roots.push(head);
        let count = self.frames.len().min(10);
        let list = self.alloc_array(1 + 4 * count);
        self.roots.pop();
        self.array_set(list, 0, head);
        for i in 0..count {
            let f = &self.frames[self.frames.len() - 1 - i];
            let c = self.code(f.code);
            let (line, col) = self.sources[c.source as usize].line_col(c.position(f.pc.saturating_sub(1)) as usize);
            let name = if c.name.0 != 0 && self.is_string(c.name) { c.name } else { Value::UNDEFINED };
            let smi = |n: usize| Value::smi(n.min(crate::value::SMI_MAX as usize) as i32);
            let cells = [name, smi(c.source as usize), smi(line), smi(col)];
            for (k, v) in cells.into_iter().enumerate() {
                self.array_set(list, (1 + 4 * i + k) as u32, v);
            }
        }
        self.set_fixed(e, 0, list);
    }

    /// stack の文字列。控えた材料から初めて読まれたときに作る
    fn stack_text(&mut self, e: Value) -> Value {
        let list = self.fixed(e, 0);
        if !list.is_ref() || self.heap.kind(list) != crate::heap::Kind::Array {
            return list;
        }
        let mut s = self.to_rust(self.array_get(list, 0));
        for at in (1..self.array_len(list)).step_by(4) {
            let name = self.array_get(list, at);
            let name = if name == Value::UNDEFINED { String::new() } else { self.to_rust(name) };
            let name = if name.is_empty() { "<anonymous>" } else { &name };
            let [source, line, col] = [1, 2, 3].map(|k| self.array_get(list, at + k).as_smi());
            s.push_str(&alloc::format!("\n    at {} ({}:{}:{})", name, self.sources[source as usize].name, line, col));
        }
        let text = self.new_str(&s);
        self.set_fixed(e, 0, text);
        text
    }

    /// 例外を人が読む文字列にする（"TypeError: ..."）
    pub fn error_text(&mut self, e: Value) -> String {
        if Self::is_abort(e) {
            return String::new();
        }
        if self.heap_is_object(e) && self.obj_kind(e) == ObjKind::Error {
            let nk = self.atoms.name;
            let mk = self.atoms.message;
            let name = self.get(e, nk, e).ok().filter(|v| self.is_string(*v));
            let msg = self.get(e, mk, e).ok().filter(|v| self.is_string(*v));
            let name = name.map(|n| self.to_rust(n)).unwrap_or_else(|| String::from("Error"));
            let msg = msg.map(|m| self.to_rust(m)).unwrap_or_default();
            if msg.is_empty() {
                return name;
            }
            return alloc::format!("{}: {}", name, msg);
        }
        let gc = self.gc_enabled;
        match self.to_string(e) {
            Ok(s) => {
                self.gc_enabled = gc;
                self.to_rust(s)
            }
            Err(_) => self.describe(e),
        }
    }
}

pub fn init(vm: &mut Vm) {
    let op = vm.intr.object_proto;
    let ep = vm.new_plain_with(op, 4);
    vm.intr.error_proto = ep;
    let error_ctor = ctor(vm, "Error", 1, error_ctor, ep);
    let n = vm.new_str("Error");
    vm.put_str(ep, "name", n, WRITABLE | CONFIGURABLE);
    let e = vm.atoms.empty;
    vm.put_str(ep, "message", e, WRITABLE | CONFIGURABLE);
    method(vm, ep, "toString", 0, error_to_string);
    super::method(vm, error_ctor, "captureStackTrace", 1, capture_stack_trace);
    super::method(vm, error_ctor, "isError", 1, is_error);
    let g = super::native(vm, "get stack", 0, stack_get);
    vm.roots.push(g);
    let st = super::native(vm, "set stack", 1, stack_set);
    vm.roots.push(st);
    let a = vm.new_accessor(g, st);
    vm.roots.truncate(vm.roots.len() - 2);
    let sk = vm.atoms.stack;
    vm.put(ep, sk, a, crate::shape::ACCESSOR | CONFIGURABLE);
    let limit = Value::smi(10);
    vm.put_str(error_ctor, "stackTraceLimit", limit, crate::shape::DEFAULT);

    macro_rules! sub {
        ($field:ident, $name:expr, $f:ident, $len:expr) => {{
            let p = vm.new_plain_with(ep, 4);
            vm.intr.$field = p;
            let c = ctor(vm, $name, $len, $f, p);
            vm.set_prototype_of(c, error_ctor).ok();
            let n = vm.new_str($name);
            vm.put_str(p, "name", n, WRITABLE | CONFIGURABLE);
            let e = vm.atoms.empty;
            vm.put_str(p, "message", e, WRITABLE | CONFIGURABLE);
        }};
    }
    sub!(eval_error_proto, "EvalError", eval_error, 1);
    sub!(range_error_proto, "RangeError", range_error, 1);
    sub!(reference_error_proto, "ReferenceError", reference_error, 1);
    sub!(syntax_error_proto, "SyntaxError", syntax_error, 1);
    sub!(type_error_proto, "TypeError", type_error, 1);
    sub!(uri_error_proto, "URIError", uri_error, 1);
    sub!(aggregate_error_proto, "AggregateError", aggregate_error, 2);
}

fn construct_error(vm: &mut Vm, fallback: fn(&Vm) -> Value, args: &[Value]) -> R<Value> {
    let nt = if vm.native_new_target == Value::UNDEFINED { vm.native_callee } else { vm.native_new_target };
    let proto = vm.proto_from_ctor(nt, fallback)?;
    let s = vm.root_shape(ObjKind::Error, proto, 2);
    let e = vm.new_object(s);
    vm.roots.push(e);
    let msg = arg(args, 0);
    if msg != Value::UNDEFINED {
        let m = vm.to_string(msg)?;
        let mk = vm.atoms.message;
        vm.put(e, mk, m, WRITABLE | CONFIGURABLE);
    }
    let opts = arg(args, 1);
    if vm.heap_is_object(opts) {
        let ck = vm.atoms.cause;
        if vm.has_property(opts, ck)? {
            let c = vm.get(opts, ck, opts)?;
            vm.put(e, ck, c, WRITABLE | CONFIGURABLE);
        }
    }
    vm.add_stack(e);
    vm.roots.pop();
    Ok(e)
}

macro_rules! error_fn {
    ($f:ident, $field:ident) => {
        fn $f(vm: &mut Vm, _this: Value, args: &[Value]) -> R<Value> {
            construct_error(vm, |vm| vm.intr.$field, args)
        }
    };
}
error_fn!(error_ctor, error_proto);
error_fn!(eval_error, eval_error_proto);
error_fn!(range_error, range_error_proto);
error_fn!(reference_error, reference_error_proto);
error_fn!(syntax_error, syntax_error_proto);
error_fn!(type_error, type_error_proto);
error_fn!(uri_error, uri_error_proto);

fn aggregate_error(vm: &mut Vm, _this: Value, args: &[Value]) -> R<Value> {
    let e = construct_error(vm, |vm| vm.intr.aggregate_error_proto, &args[args.len().min(1)..])?;
    vm.roots.push(e);
    let list = super::iterator::iterable_to_list(vm, arg(args, 0))?;
    let a = vm.array_from(&list);
    let k = vm.atoms.errors;
    vm.put(e, k, a, WRITABLE | CONFIGURABLE);
    vm.roots.pop();
    Ok(e)
}

fn error_to_string(vm: &mut Vm, this: Value, _args: &[Value]) -> R<Value> {
    if !vm.heap_is_object(this) {
        return Err(vm.type_error("Error.prototype.toString called on non-object"));
    }
    let nk = vm.atoms.name;
    let n = vm.get(this, nk, this)?;
    let n = if n == Value::UNDEFINED { vm.new_str("Error") } else { vm.to_string(n)? };
    let mk = vm.atoms.message;
    let m = vm.get(this, mk, this)?;
    let m = if m == Value::UNDEFINED { vm.atoms.empty } else { vm.to_string(m)? };
    if vm.str_len(n) == 0 {
        return Ok(m);
    }
    if vm.str_len(m) == 0 {
        return Ok(n);
    }
    let sep = vm.new_str(": ");
    let a = vm.concat(n, sep);
    Ok(vm.concat(a, m))
}

fn is_error(vm: &mut Vm, _this: Value, args: &[Value]) -> R<Value> {
    let v = args.first().copied().unwrap_or(Value::UNDEFINED);
    Ok(Value::bool(vm.heap_is_object(v) && vm.obj_kind(v) == ObjKind::Error))
}

fn capture_stack_trace(vm: &mut Vm, _this: Value, args: &[Value]) -> R<Value> {
    let o = arg(args, 0);
    if vm.heap_is_object(o) {
        let s = vm.new_str("Error");
        let k = vm.atoms.stack;
        vm.define_own(o, k, crate::object::Desc::data(s, WRITABLE | CONFIGURABLE))?;
    }
    Ok(Value::UNDEFINED)
}

/// Error.prototype.stack の getter。[[ErrorData]] を持つオブジェクトだけが文字列を返す
fn stack_get(vm: &mut Vm, this: Value, _args: &[Value]) -> R<Value> {
    if !vm.heap_is_object(this) {
        return Err(vm.type_error("Error.prototype.stack getter called on non-object"));
    }
    if vm.obj_kind(this) == ObjKind::Error {
        return Ok(vm.stack_text(this));
    }
    Ok(Value::UNDEFINED)
}

fn stack_set(vm: &mut Vm, this: Value, args: &[Value]) -> R<Value> {
    if !vm.heap_is_object(this) {
        return Err(vm.type_error("Error.prototype.stack setter called on non-object"));
    }
    let v = arg(args, 0);
    if !vm.is_string(v) {
        return Err(vm.type_error("Error.prototype.stack setter requires a string"));
    }
    if this == vm.intr.error_proto {
        return Err(vm.type_error("Cannot assign to read only property 'stack'"));
    }
    let k = vm.atoms.stack;
    if vm.get_own_property(this, k)?.is_some() {
        if !vm.set(this, k, v, this)? {
            return Err(vm.type_error("Cannot assign to read only property 'stack'"));
        }
    } else {
        vm.create_data_property_or_throw(this, k, v)?;
    }
    Ok(Value::UNDEFINED)
}
