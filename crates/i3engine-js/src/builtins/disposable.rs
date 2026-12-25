//! Explicit Resource Management: SuppressedError、DisposableStack、AsyncDisposableStack、Symbol.dispose
//!
//! 廃棄の入れ物（DisposeCapability）は Array [error][flags][資源の列][個数][await 待ちの値]。
//! 資源の列は 3 つ組 (値, 廃棄の関数, hint) の並び。hint は 0 sync、1 async、2 sync の関数を async で使う。
//! using 文と、Stack のオブジェクト（固定フィールド 0 に入れ物。undefined なら廃棄済み）が同じ入れ物を使う。

use super::{arg, closure, ctor, data, method, method_sym, native};
use crate::object::R;
use crate::shape::{ObjKind, CONFIGURABLE, WRITABLE};
use crate::value::Value;
use crate::vm::Vm;

const E_ERROR: u32 = 0;
const E_FLAGS: u32 = 1;
const E_LIST: u32 = 2;
const E_COUNT: u32 = 3;
const E_PENDING: u32 = 4;

const HAS_ERROR: i32 = 1;
const NEEDS_AWAIT: i32 = 2;
const HAS_AWAITED: i32 = 4;

const SYNC: u8 = 0;
const ASYNC: u8 = 1;
const ASYNC_FROM_SYNC: u8 = 2;

pub fn init(vm: &mut Vm) {
    let op = vm.intr.object_proto;
    let tag = vm.atoms.sym_to_string_tag;
    let dispose = vm.atoms.sym_dispose;
    let async_dispose = vm.atoms.sym_async_dispose;

    // SuppressedError
    let ep = vm.intr.error_proto;
    let ck = vm.atoms.constructor;
    let error_ctor = vm.get(ep, ck, ep).unwrap_or(Value::UNDEFINED);
    let sp = vm.new_plain_with(ep, 4);
    vm.intr.suppressed_error_proto = sp;
    let c = ctor(vm, "SuppressedError", 3, suppressed_error_ctor, sp);
    vm.set_prototype_of(c, error_ctor).ok();
    let n = vm.new_str("SuppressedError");
    vm.put_str(sp, "name", n, WRITABLE | CONFIGURABLE);
    let e = vm.atoms.empty;
    vm.put_str(sp, "message", e, WRITABLE | CONFIGURABLE);

    // DisposableStack
    let dp = vm.new_plain_with(op, 0);
    vm.intr.disposable_stack_proto = dp;
    ctor(vm, "DisposableStack", 0, disposable_stack_ctor, dp);
    method(vm, dp, "adopt", 2, ds_adopt);
    method(vm, dp, "defer", 1, ds_defer);
    let d = method(vm, dp, "dispose", 0, ds_dispose);
    vm.put(dp, dispose, d, WRITABLE | CONFIGURABLE);
    let key = vm.intern_str("disposed");
    super::accessor_key(vm, dp, key, "get disposed", Some(ds_disposed), None);
    method(vm, dp, "move", 0, ds_move);
    method(vm, dp, "use", 1, ds_use);
    let n = vm.new_str("DisposableStack");
    vm.put(dp, tag, n, CONFIGURABLE);

    // AsyncDisposableStack
    let ap = vm.new_plain_with(op, 0);
    vm.intr.async_disposable_stack_proto = ap;
    ctor(vm, "AsyncDisposableStack", 0, async_disposable_stack_ctor, ap);
    method(vm, ap, "adopt", 2, ads_adopt);
    method(vm, ap, "defer", 1, ads_defer);
    let d = method(vm, ap, "disposeAsync", 0, ads_dispose_async);
    vm.put(ap, async_dispose, d, WRITABLE | CONFIGURABLE);
    let key = vm.intern_str("disposed");
    super::accessor_key(vm, ap, key, "get disposed", Some(ads_disposed), None);
    method(vm, ap, "move", 0, ads_move);
    method(vm, ap, "use", 1, ads_use);
    let n = vm.new_str("AsyncDisposableStack");
    vm.put(ap, tag, n, CONFIGURABLE);

    // %IteratorPrototype%[@@dispose] と %AsyncIteratorPrototype%[@@asyncDispose]
    let ip = vm.intr.iterator_proto;
    method_sym(vm, ip, dispose, "[Symbol.dispose]", 0, iterator_dispose);
    let aip = vm.intr.async_iterator_proto;
    method_sym(vm, aip, async_dispose, "[Symbol.asyncDispose]", 0, async_iterator_dispose);
}

// ---- 入れ物 ----

pub fn new_stack(vm: &mut Vm) -> Value {
    let a = vm.alloc_array(5);
    vm.array_set(a, E_ERROR, Value::UNDEFINED);
    vm.array_set(a, E_FLAGS, Value::smi(0));
    vm.array_set(a, E_LIST, Value::UNDEFINED);
    vm.array_set(a, E_COUNT, Value::smi(0));
    vm.array_set(a, E_PENDING, Value::UNDEFINED);
    a
}

fn flags(vm: &Vm, cap: Value) -> i32 {
    vm.array_get(cap, E_FLAGS).as_smi()
}

fn set_flags(vm: &mut Vm, cap: Value, f: i32) {
    vm.array_set(cap, E_FLAGS, Value::smi(f));
}

fn count(vm: &Vm, cap: Value) -> u32 {
    vm.array_get(cap, E_COUNT).as_smi() as u32
}

fn push_record(vm: &mut Vm, cap: Value, value: Value, method: Value, hint: u8) {
    let n = count(vm, cap);
    let mut list = vm.array_get(cap, E_LIST);
    let room = if list == Value::UNDEFINED { 0 } else { vm.array_len(list) / 3 };
    if n >= room {
        vm.roots.extend_from_slice(&[cap, value, method]);
        let nl = vm.alloc_array(3 * (room * 2).max(4) as usize);
        vm.roots.truncate(vm.roots.len() - 3);
        for i in 0..vm.array_len(nl) {
            vm.array_set(nl, i, Value::UNDEFINED);
        }
        for i in 0..3 * n {
            let x = vm.array_get(list, i);
            vm.array_set(nl, i, x);
        }
        vm.array_set(cap, E_LIST, nl);
        list = nl;
    }
    vm.array_set(list, 3 * n, value);
    vm.array_set(list, 3 * n + 1, method);
    vm.array_set(list, 3 * n + 2, Value::smi(hint as i32));
    vm.array_set(cap, E_COUNT, Value::smi(n as i32 + 1));
}

/// AddDisposableResource(cap, value, hint)
pub fn add_resource(vm: &mut Vm, cap: Value, value: Value, hint: u8) -> R<()> {
    if value.is_nullish() {
        if hint != SYNC {
            push_record(vm, cap, Value::UNDEFINED, Value::UNDEFINED, ASYNC);
        }
        return Ok(());
    }
    if !vm.heap_is_object(value) {
        return Err(vm.type_error("Resource is not an object"));
    }
    if hint == SYNC {
        let k = vm.atoms.sym_dispose;
        let m = super::string::get_method(vm, value, k)?;
        if m == Value::UNDEFINED {
            return Err(vm.type_error("Resource is not disposable"));
        }
        push_record(vm, cap, value, m, SYNC);
        return Ok(());
    }
    let k = vm.atoms.sym_async_dispose;
    let m = super::string::get_method(vm, value, k)?;
    if m != Value::UNDEFINED {
        push_record(vm, cap, value, m, ASYNC);
        return Ok(());
    }
    let k = vm.atoms.sym_dispose;
    let m = super::string::get_method(vm, value, k)?;
    if m == Value::UNDEFINED {
        return Err(vm.type_error("Resource is not disposable"));
    }
    push_record(vm, cap, value, m, ASYNC_FROM_SYNC);
    Ok(())
}

/// 廃棄で出た例外を足す。すでにあれば SuppressedError にする
pub fn add_error(vm: &mut Vm, cap: Value, e: Value) {
    let f = flags(vm, cap);
    let mut err = e;
    let old = if f & HAS_ERROR != 0 { vm.array_get(cap, E_ERROR) } else { Value::UNDEFINED };
    if Vm::is_abort(e) || Vm::is_abort(old) {
        err = Value::HOLE; // 打ち切りは SuppressedError に入れない
    } else if f & HAS_ERROR != 0 {
        vm.roots.extend_from_slice(&[cap, e, old]);
        err = make_suppressed(vm, e, old);
        vm.roots.truncate(vm.roots.len() - 3);
    }
    vm.array_set(cap, E_ERROR, err);
    set_flags(vm, cap, f | HAS_ERROR);
}

pub fn take_error(vm: &mut Vm, cap: Value) -> Option<Value> {
    (flags(vm, cap) & HAS_ERROR != 0).then(|| vm.array_get(cap, E_ERROR))
}

/// 1 つずつ廃棄する。await が要るときはその値を返す（None は全部終わり）
pub fn step(vm: &mut Vm, cap: Value) -> Option<Value> {
    loop {
        let f = flags(vm, cap);
        let n = count(vm, cap);
        if n == 0 {
            if f & NEEDS_AWAIT != 0 && f & HAS_AWAITED == 0 {
                set_flags(vm, cap, f & !NEEDS_AWAIT);
                return Some(Value::UNDEFINED);
            }
            return None;
        }
        let list = vm.array_get(cap, E_LIST);
        let at = 3 * (n - 1);
        let hint = vm.array_get(list, at + 2).as_smi() as u8;
        if hint == SYNC && f & NEEDS_AWAIT != 0 && f & HAS_AWAITED == 0 {
            set_flags(vm, cap, f & !NEEDS_AWAIT);
            return Some(Value::UNDEFINED);
        }
        let (value, method) = (vm.array_get(list, at), vm.array_get(list, at + 1));
        for i in 0..3 {
            vm.array_set(list, at + i, Value::UNDEFINED);
        }
        vm.array_set(cap, E_COUNT, Value::smi(n as i32 - 1));
        if method == Value::UNDEFINED {
            set_flags(vm, cap, f | NEEDS_AWAIT);
            continue;
        }
        vm.roots.push(cap);
        let r = vm.call(method, value, &[]);
        vm.roots.pop();
        match r {
            Err(e) => add_error(vm, cap, e),
            Ok(r) => {
                if hint != SYNC {
                    let f = flags(vm, cap);
                    set_flags(vm, cap, f | HAS_AWAITED);
                    return Some(if hint == ASYNC_FROM_SYNC { Value::UNDEFINED } else { r });
                }
            }
        }
    }
}

fn make_suppressed(vm: &mut Vm, error: Value, suppressed: Value) -> Value {
    let proto = vm.intr.suppressed_error_proto;
    let s = vm.root_shape(ObjKind::Error, proto, 2);
    let e = vm.new_object(s);
    vm.roots.extend_from_slice(&[e, error, suppressed]);
    vm.add_stack(e);
    let k = vm.intern_str("error");
    vm.put(e, k, error, WRITABLE | CONFIGURABLE);
    let k = vm.intern_str("suppressed");
    vm.put(e, k, suppressed, WRITABLE | CONFIGURABLE);
    vm.roots.truncate(vm.roots.len() - 3);
    e
}

fn suppressed_error_ctor(vm: &mut Vm, _this: Value, args: &[Value]) -> R<Value> {
    let nt = if vm.native_new_target == Value::UNDEFINED { vm.native_callee } else { vm.native_new_target };
    let proto = vm.proto_from_ctor(nt, |vm| vm.intr.suppressed_error_proto)?;
    let s = vm.root_shape(ObjKind::Error, proto, 2);
    let e = vm.new_object(s);
    vm.roots.push(e);
    let msg = arg(args, 2);
    if msg != Value::UNDEFINED {
        let m = vm.to_string(msg)?;
        let mk = vm.atoms.message;
        vm.put(e, mk, m, WRITABLE | CONFIGURABLE);
    }
    let opts = arg(args, 3);
    if vm.heap_is_object(opts) {
        let ck = vm.atoms.cause;
        if vm.has_property(opts, ck)? {
            let c = vm.get(opts, ck, opts)?;
            vm.put(e, ck, c, WRITABLE | CONFIGURABLE);
        }
    }
    let k = vm.intern_str("error");
    vm.put(e, k, arg(args, 0), WRITABLE | CONFIGURABLE);
    let k = vm.intern_str("suppressed");
    vm.put(e, k, arg(args, 1), WRITABLE | CONFIGURABLE);
    vm.add_stack(e);
    vm.roots.pop();
    Ok(e)
}

// ---- Stack ----

fn this_stack(vm: &mut Vm, this: Value, kind: ObjKind, what: &str) -> R<Value> {
    if vm.heap_is_object(this) && vm.obj_kind(this) == kind {
        return Ok(this);
    }
    Err(vm.type_error(&alloc::format!("{} called on incompatible receiver", what)))
}

/// 廃棄されていなければ入れ物
fn live_cap(vm: &mut Vm, o: Value) -> R<Value> {
    let cap = vm.fixed(o, 0);
    if cap == Value::UNDEFINED {
        return Err(vm.reference_error("Stack is already disposed"));
    }
    Ok(cap)
}

fn new_stack_object(vm: &mut Vm, kind: ObjKind, proto: Value) -> Value {
    let s = vm.root_shape(kind, proto, 0);
    let o = vm.new_object(s);
    vm.roots.push(o);
    let cap = new_stack(vm);
    vm.roots.pop();
    vm.set_fixed(o, 0, cap);
    o
}

fn construct_stack(vm: &mut Vm, this: Value, kind: ObjKind, name: &str, fallback: fn(&Vm) -> Value) -> R<Value> {
    if this != Value::HOLE {
        return Err(vm.type_error(&alloc::format!("Constructor {} requires 'new'", name)));
    }
    let nt = vm.native_new_target;
    let proto = vm.proto_from_ctor(nt, fallback)?;
    Ok(new_stack_object(vm, kind, proto))
}

fn stack_use(vm: &mut Vm, this: Value, args: &[Value], kind: ObjKind, hint: u8, what: &str) -> R<Value> {
    let o = this_stack(vm, this, kind, what)?;
    let cap = live_cap(vm, o)?;
    let v = arg(args, 0);
    add_resource(vm, cap, v, hint)?;
    Ok(v)
}

fn stack_adopt(vm: &mut Vm, this: Value, args: &[Value], kind: ObjKind, hint: u8, what: &str) -> R<Value> {
    let o = this_stack(vm, this, kind, what)?;
    let cap = live_cap(vm, o)?;
    let (v, on) = (arg(args, 0), arg(args, 1));
    if !vm.is_callable(on) {
        return Err(vm.type_error("onDispose is not a function"));
    }
    let rec = vm.alloc_array(2);
    vm.array_set(rec, 0, v);
    vm.array_set(rec, 1, on);
    vm.roots.push(rec);
    let f = closure(vm, "", 0, adopt_thunk, rec);
    vm.roots.pop();
    push_record(vm, cap, Value::UNDEFINED, f, hint);
    Ok(v)
}

fn adopt_thunk(vm: &mut Vm, _this: Value, _args: &[Value]) -> R<Value> {
    let rec = data(vm);
    let (v, on) = (vm.array_get(rec, 0), vm.array_get(rec, 1));
    vm.call(on, Value::UNDEFINED, &[v])
}

fn stack_defer(vm: &mut Vm, this: Value, args: &[Value], kind: ObjKind, hint: u8, what: &str) -> R<Value> {
    let o = this_stack(vm, this, kind, what)?;
    let cap = live_cap(vm, o)?;
    let on = arg(args, 0);
    if !vm.is_callable(on) {
        return Err(vm.type_error("onDispose is not a function"));
    }
    push_record(vm, cap, Value::UNDEFINED, on, hint);
    Ok(Value::UNDEFINED)
}

fn stack_disposed(vm: &mut Vm, this: Value, kind: ObjKind, what: &str) -> R<Value> {
    let o = this_stack(vm, this, kind, what)?;
    Ok(Value::bool(vm.fixed(o, 0) == Value::UNDEFINED))
}

fn stack_move(vm: &mut Vm, this: Value, kind: ObjKind, proto: Value, what: &str) -> R<Value> {
    let o = this_stack(vm, this, kind, what)?;
    let cap = live_cap(vm, o)?;
    let s = vm.root_shape(kind, proto, 0);
    let n = vm.new_object(s);
    vm.set_fixed(n, 0, cap);
    vm.set_fixed(o, 0, Value::UNDEFINED);
    Ok(n)
}

fn disposable_stack_ctor(vm: &mut Vm, this: Value, _args: &[Value]) -> R<Value> {
    construct_stack(vm, this, ObjKind::DisposableStack, "DisposableStack", |vm| vm.intr.disposable_stack_proto)
}

fn ds_use(vm: &mut Vm, this: Value, args: &[Value]) -> R<Value> {
    stack_use(vm, this, args, ObjKind::DisposableStack, SYNC, "DisposableStack.prototype.use")
}

fn ds_adopt(vm: &mut Vm, this: Value, args: &[Value]) -> R<Value> {
    stack_adopt(vm, this, args, ObjKind::DisposableStack, SYNC, "DisposableStack.prototype.adopt")
}

fn ds_defer(vm: &mut Vm, this: Value, args: &[Value]) -> R<Value> {
    stack_defer(vm, this, args, ObjKind::DisposableStack, SYNC, "DisposableStack.prototype.defer")
}

fn ds_disposed(vm: &mut Vm, this: Value, _args: &[Value]) -> R<Value> {
    stack_disposed(vm, this, ObjKind::DisposableStack, "DisposableStack.prototype.disposed")
}

fn ds_move(vm: &mut Vm, this: Value, _args: &[Value]) -> R<Value> {
    let p = vm.intr.disposable_stack_proto;
    stack_move(vm, this, ObjKind::DisposableStack, p, "DisposableStack.prototype.move")
}

fn ds_dispose(vm: &mut Vm, this: Value, _args: &[Value]) -> R<Value> {
    let o = this_stack(vm, this, ObjKind::DisposableStack, "DisposableStack.prototype.dispose")?;
    let cap = vm.fixed(o, 0);
    if cap == Value::UNDEFINED {
        return Ok(Value::UNDEFINED);
    }
    vm.set_fixed(o, 0, Value::UNDEFINED);
    vm.roots.push(cap);
    while step(vm, cap).is_some() {}
    vm.roots.pop();
    match take_error(vm, cap) {
        Some(e) => Err(e),
        None => Ok(Value::UNDEFINED),
    }
}

fn async_disposable_stack_ctor(vm: &mut Vm, this: Value, _args: &[Value]) -> R<Value> {
    construct_stack(vm, this, ObjKind::AsyncDisposableStack, "AsyncDisposableStack", |vm| {
        vm.intr.async_disposable_stack_proto
    })
}

fn ads_use(vm: &mut Vm, this: Value, args: &[Value]) -> R<Value> {
    stack_use(vm, this, args, ObjKind::AsyncDisposableStack, ASYNC, "AsyncDisposableStack.prototype.use")
}

fn ads_adopt(vm: &mut Vm, this: Value, args: &[Value]) -> R<Value> {
    stack_adopt(vm, this, args, ObjKind::AsyncDisposableStack, ASYNC, "AsyncDisposableStack.prototype.adopt")
}

fn ads_defer(vm: &mut Vm, this: Value, args: &[Value]) -> R<Value> {
    stack_defer(vm, this, args, ObjKind::AsyncDisposableStack, ASYNC, "AsyncDisposableStack.prototype.defer")
}

fn ads_disposed(vm: &mut Vm, this: Value, _args: &[Value]) -> R<Value> {
    stack_disposed(vm, this, ObjKind::AsyncDisposableStack, "AsyncDisposableStack.prototype.disposed")
}

fn ads_move(vm: &mut Vm, this: Value, _args: &[Value]) -> R<Value> {
    let p = vm.intr.async_disposable_stack_proto;
    stack_move(vm, this, ObjKind::AsyncDisposableStack, p, "AsyncDisposableStack.prototype.move")
}

/// 廃棄の本体（async 関数）。最初に呼ばれたときだけ作る
const DISPOSE_ASYNC: &str = r#"(function (step, take, fail, fin) {
  return async function (cap) {
    while (step(cap)) {
      try { await take(cap); } catch (e) { fail(cap, e); }
    }
    fin(cap);
  };
})"#;

fn driver_step(vm: &mut Vm, _this: Value, args: &[Value]) -> R<Value> {
    let cap = arg(args, 0);
    match step(vm, cap) {
        Some(v) => {
            vm.array_set(cap, E_PENDING, v);
            Ok(Value::TRUE)
        }
        None => Ok(Value::FALSE),
    }
}

fn driver_take(vm: &mut Vm, _this: Value, args: &[Value]) -> R<Value> {
    let cap = arg(args, 0);
    let v = vm.array_get(cap, E_PENDING);
    vm.array_set(cap, E_PENDING, Value::UNDEFINED);
    Ok(v)
}

fn driver_fail(vm: &mut Vm, _this: Value, args: &[Value]) -> R<Value> {
    add_error(vm, arg(args, 0), arg(args, 1));
    Ok(Value::UNDEFINED)
}

fn driver_fin(vm: &mut Vm, _this: Value, args: &[Value]) -> R<Value> {
    match take_error(vm, arg(args, 0)) {
        Some(e) => Err(e),
        None => Ok(Value::UNDEFINED),
    }
}

fn dispose_async_driver(vm: &mut Vm) -> R<Value> {
    let f = vm.intr.dispose_async_impl;
    if f != Value(0) {
        return Ok(f);
    }
    let code = match vm.compile(DISPOSE_ASYNC, "AsyncDisposableStack.prototype.disposeAsync") {
        Ok(c) => c,
        Err(e) => return Err(vm.type_error(&e)),
    };
    vm.roots.push(code);
    let maker = vm.run_script(code);
    vm.roots.pop();
    let maker = maker?;
    vm.roots.push(maker);
    let fns = [
        native(vm, "step", 1, driver_step),
        native(vm, "take", 1, driver_take),
        native(vm, "fail", 2, driver_fail),
        native(vm, "fin", 1, driver_fin),
    ];
    let n = vm.roots.len();
    vm.roots.extend_from_slice(&fns);
    let r = vm.call(maker, Value::UNDEFINED, &fns);
    vm.roots.truncate(n - 1);
    let f = r?;
    vm.intr.dispose_async_impl = f;
    Ok(f)
}

fn ads_dispose_async(vm: &mut Vm, this: Value, _args: &[Value]) -> R<Value> {
    let p = super::promise::new_promise(vm);
    vm.roots.push(p);
    let r = dispose_async_start(vm, this, p);
    vm.roots.pop();
    match r {
        Ok(Some(r)) => Ok(r),
        Ok(None) => Ok(p),
        Err(e) => {
            super::promise::reject_promise(vm, p, e);
            Ok(p)
        }
    }
}

/// Some は結果の Promise、None は p を解決済みにした
fn dispose_async_start(vm: &mut Vm, this: Value, p: Value) -> R<Option<Value>> {
    this_stack(vm, this, ObjKind::AsyncDisposableStack, "AsyncDisposableStack.prototype.disposeAsync")?;
    let cap = vm.fixed(this, 0);
    if cap == Value::UNDEFINED {
        super::promise::fulfill_promise(vm, p, Value::UNDEFINED);
        return Ok(None);
    }
    vm.set_fixed(this, 0, Value::UNDEFINED);
    let f = dispose_async_driver(vm)?;
    Ok(Some(vm.call(f, Value::UNDEFINED, &[cap])?))
}

// ---- 反復子 ----

fn iterator_dispose(vm: &mut Vm, this: Value, _args: &[Value]) -> R<Value> {
    let k = vm.atoms.return_;
    let m = super::string::get_method(vm, this, k)?;
    if m != Value::UNDEFINED {
        vm.call(m, this, &[])?;
    }
    Ok(Value::UNDEFINED)
}

fn async_iterator_dispose(vm: &mut Vm, this: Value, _args: &[Value]) -> R<Value> {
    let pc = vm.intr.promise_ctor;
    let cap = super::promise::new_capability(vm, pc)?;
    vm.roots.push(cap.promise);
    let r = async_iterator_dispose_inner(vm, this, cap);
    vm.roots.pop();
    if let Err(e) = r {
        super::promise::cap_reject(vm, cap, e)?;
    }
    Ok(cap.promise)
}

fn async_iterator_dispose_inner(vm: &mut Vm, this: Value, cap: super::promise::Cap) -> R<()> {
    let k = vm.atoms.return_;
    let m = super::string::get_method(vm, this, k)?;
    if m == Value::UNDEFINED {
        return super::promise::cap_resolve(vm, cap, Value::UNDEFINED);
    }
    let result = vm.call(m, this, &[])?;
    let pc = vm.intr.promise_ctor;
    let wrapper = super::promise::promise_resolve(vm, pc, result)?;
    vm.roots.push(wrapper);
    let unwrap = native(vm, "", 1, unwrap_undefined);
    vm.roots.pop();
    super::promise::perform_then(vm, wrapper, unwrap, Value::UNDEFINED, Some(cap));
    Ok(())
}

fn unwrap_undefined(_vm: &mut Vm, _this: Value, _args: &[Value]) -> R<Value> {
    Ok(Value::UNDEFINED)
}
