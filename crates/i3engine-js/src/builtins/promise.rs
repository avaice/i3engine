//! Promise と await
//!
//! Promise の固定フィールド: [状態][結果][反応の配列]。状態 0 待ち、1 成功、2 失敗。
//! 反応は Array `[cap_promise, cap_resolve, cap_reject, on_fulfilled, on_rejected, genr, ctor]`。
//! cap_resolve が undefined なら cap_promise は素の Promise で、直接決める。
//! genr が 0 でなければ await の続き（そのジェネレータを再開する）。
//! ctor は then を呼んだ Realm の Promise（反応を動かす Realm を決める）。

use super::{arg, closure, ctor, data, method};
use crate::interp::{self, Job};
use crate::object::R;
use crate::shape::ObjKind;
use crate::value::Value;
use crate::vm::{Rejection, Vm};

const PENDING: i32 = 0;
const FULFILLED: i32 = 1;
const REJECTED: i32 = 2;
const HANDLED: Value = Value::smi(1);

pub fn init(vm: &mut Vm) {
    let op = vm.intr.object_proto;
    let pp = vm.new_plain_with(op, 4);
    vm.intr.promise_proto = pp;
    let c = ctor(vm, "Promise", 1, promise_ctor, pp);
    vm.intr.promise_ctor = c;
    method(vm, pp, "then", 2, then);
    method(vm, pp, "catch", 1, catch);
    method(vm, pp, "finally", 1, finally);
    let tag = vm.atoms.sym_to_string_tag;
    let n = vm.new_str("Promise");
    vm.put(pp, tag, n, crate::shape::CONFIGURABLE);
    let r = method(vm, c, "resolve", 1, promise_resolve_static);
    vm.intr.promise_resolve_fn = r;
    method(vm, c, "reject", 1, promise_reject_static);
    method(vm, c, "all", 1, all);
    method(vm, c, "allSettled", 1, all_settled);
    method(vm, c, "any", 1, any);
    method(vm, c, "race", 1, race);
    method(vm, c, "allKeyed", 1, all_keyed);
    method(vm, c, "allSettledKeyed", 1, all_settled_keyed);
    method(vm, c, "withResolvers", 0, with_resolvers);
    method(vm, c, "try", 1, promise_try);
    let sp = vm.atoms.sym_species;
    super::accessor_key(vm, c, sp, "get [Symbol.species]", Some(species), None);
}

fn species(_vm: &mut Vm, this: Value, _args: &[Value]) -> R<Value> {
    Ok(this)
}

pub fn new_promise(vm: &mut Vm) -> Value {
    let pp = vm.intr.promise_proto;
    new_promise_with(vm, pp)
}

fn new_promise_with(vm: &mut Vm, proto: Value) -> Value {
    let s = vm.root_shape(ObjKind::Promise, proto, 0);
    let p = vm.new_object(s);
    vm.set_fixed(p, 0, Value::smi(PENDING));
    vm.set_fixed(p, 1, Value::UNDEFINED);
    vm.set_fixed(p, 2, Value(0));
    p
}

/// (状態, 結果)。状態は 0 待ち、1 成功、2 失敗
pub fn state(vm: &Vm, p: Value) -> (i32, Value) {
    (vm.fixed(p, 0).as_smi(), vm.fixed(p, 1))
}

pub fn is_promise(vm: &Vm, v: Value) -> bool {
    vm.heap_is_object(v) && vm.obj_kind(v) == ObjKind::Promise
}

fn settle(vm: &mut Vm, p: Value, state: i32, v: Value) {
    if vm.fixed(p, 0) != Value::smi(PENDING) {
        return;
    }
    let reactions = vm.fixed(p, 2);
    vm.set_fixed(p, 0, Value::smi(state));
    vm.set_fixed(p, 1, v);
    // 決まったあとの固定フィールド 2: HANDLED なら then がついている
    vm.set_fixed(p, 2, if reactions.0 != 0 { HANDLED } else { Value(0) });
    if state == REJECTED && reactions.0 == 0 {
        vm.rejections.push(Rejection { promise: p, reason: v, handled: false, realm: vm.realm });
    }
    if reactions.0 != 0 {
        let n = vm.array_length(reactions);
        let e = vm.elems(reactions);
        for i in 0..n {
            let r = vm.array_get(e, i);
            vm.jobs.push_back(Job::Reaction { reaction: r, arg: v, rejected: state == REJECTED });
        }
    }
}

pub fn fulfill_promise(vm: &mut Vm, p: Value, v: Value) {
    settle(vm, p, FULFILLED, v);
}

pub fn reject_promise(vm: &mut Vm, p: Value, reason: Value) {
    if Vm::is_abort(reason) || vm.unwinding_abort() {
        return; // 打ち切ったスクリプトの Promise は、決まらないまま残す
    }
    settle(vm, p, REJECTED, reason);
}

/// Promise の resolve 関数の中身
pub fn resolve_promise(vm: &mut Vm, p: Value, v: Value) -> R<()> {
    if v == p {
        let e = vm.type_error("Chaining cycle detected for promise");
        reject_promise(vm, p, e);
        return Ok(());
    }
    if !vm.heap_is_object(v) {
        fulfill_promise(vm, p, v);
        return Ok(());
    }
    let tk = vm.atoms.then;
    let then = match vm.get(v, tk, v) {
        Ok(t) => t,
        Err(e) => {
            reject_promise(vm, p, e);
            return Ok(());
        }
    };
    if !vm.is_callable(then) {
        fulfill_promise(vm, p, v);
        return Ok(());
    }
    // 素の Promise どうしなら関数を作らずにつなぐ（1 回分の遅れは同じ）
    let (res, rej) = resolving_functions(vm, p);
    vm.jobs.push_back(Job::Call { f: then, this: v, args: [res, rej], argc: 2 });
    Ok(())
}

/// (resolve, reject)。2 つで「もう決めた」の印を共有する
fn resolving_functions(vm: &mut Vm, p: Value) -> (Value, Value) {
    let rec = vm.alloc_array(2);
    vm.array_set(rec, 0, p);
    vm.array_set(rec, 1, Value::FALSE);
    vm.roots.push(rec);
    let res = closure(vm, "", 1, resolve_fn, rec);
    vm.roots.push(res);
    let rej = closure(vm, "", 1, reject_fn, rec);
    vm.roots.truncate(vm.roots.len() - 2);
    (res, rej)
}

fn resolve_fn(vm: &mut Vm, _this: Value, args: &[Value]) -> R<Value> {
    let rec = data(vm);
    if vm.array_get(rec, 1) == Value::TRUE {
        return Ok(Value::UNDEFINED);
    }
    vm.array_set(rec, 1, Value::TRUE);
    let p = vm.array_get(rec, 0);
    resolve_promise(vm, p, arg(args, 0))?;
    Ok(Value::UNDEFINED)
}

fn reject_fn(vm: &mut Vm, _this: Value, args: &[Value]) -> R<Value> {
    let rec = data(vm);
    if vm.array_get(rec, 1) == Value::TRUE {
        return Ok(Value::UNDEFINED);
    }
    vm.array_set(rec, 1, Value::TRUE);
    let p = vm.array_get(rec, 0);
    reject_promise(vm, p, arg(args, 0));
    Ok(Value::UNDEFINED)
}

fn promise_ctor(vm: &mut Vm, this: Value, args: &[Value]) -> R<Value> {
    if this != Value::HOLE {
        return Err(vm.type_error("Promise constructor cannot be invoked without 'new'"));
    }
    let executor = arg(args, 0);
    if !vm.is_callable(executor) {
        return Err(vm.type_error("Promise resolver is not a function"));
    }
    let nt = vm.native_new_target;
    let proto = vm.proto_from_ctor(nt, |vm| vm.intr.promise_proto)?;
    let p = new_promise_with(vm, proto);
    vm.roots.push(p);
    let (res, rej) = resolving_functions(vm, p);
    vm.roots.push(res);
    vm.roots.push(rej);
    if let Err(e) = vm.call(executor, Value::UNDEFINED, &[res, rej]) {
        vm.call(rej, Value::UNDEFINED, &[e])?;
    }
    vm.roots.truncate(vm.roots.len() - 3);
    Ok(p)
}

// ---- 能力（capability） ----

#[derive(Clone, Copy)]
pub struct Cap {
    pub promise: Value,
    /// undefined なら promise は素の Promise
    pub resolve: Value,
    pub reject: Value,
}

pub fn new_capability(vm: &mut Vm, c: Value) -> R<Cap> {
    if c == vm.intr.promise_ctor {
        let p = new_promise(vm);
        return Ok(Cap { promise: p, resolve: Value::UNDEFINED, reject: Value::UNDEFINED });
    }
    if !vm.is_constructor(c) {
        return Err(vm.type_error("Promise capability target is not a constructor"));
    }
    let rec = vm.alloc_array(2);
    vm.array_set(rec, 0, Value::UNDEFINED);
    vm.array_set(rec, 1, Value::UNDEFINED);
    vm.roots.push(rec);
    let ex = closure(vm, "", 2, capability_executor, rec);
    vm.roots.push(ex);
    let p = vm.construct(c, &[ex], c)?;
    vm.roots.truncate(vm.roots.len() - 2);
    let resolve = vm.array_get(rec, 0);
    let reject = vm.array_get(rec, 1);
    if !vm.is_callable(resolve) || !vm.is_callable(reject) {
        return Err(vm.type_error("Promise resolve or reject function is not callable"));
    }
    Ok(Cap { promise: p, resolve, reject })
}

fn capability_executor(vm: &mut Vm, _this: Value, args: &[Value]) -> R<Value> {
    let rec = data(vm);
    if vm.array_get(rec, 0) != Value::UNDEFINED || vm.array_get(rec, 1) != Value::UNDEFINED {
        return Err(vm.type_error("Promise executor has already been invoked with non-undefined arguments"));
    }
    vm.array_set(rec, 0, arg(args, 0));
    vm.array_set(rec, 1, arg(args, 1));
    Ok(Value::UNDEFINED)
}

pub fn cap_resolve(vm: &mut Vm, cap: Cap, v: Value) -> R<()> {
    if cap.resolve == Value::UNDEFINED {
        resolve_promise(vm, cap.promise, v)
    } else {
        vm.call(cap.resolve, Value::UNDEFINED, &[v]).map(|_| ())
    }
}

pub fn cap_reject(vm: &mut Vm, cap: Cap, v: Value) -> R<()> {
    if cap.resolve == Value::UNDEFINED {
        reject_promise(vm, cap.promise, v);
        Ok(())
    } else {
        vm.call(cap.reject, Value::UNDEFINED, &[v]).map(|_| ())
    }
}

// ---- then ----

fn add_reaction(vm: &mut Vm, p: Value, cap: Option<Cap>, on_ful: Value, on_rej: Value, genr: Value) {
    let r = vm.alloc_array(7);
    let (cp, cr, cj) = match cap {
        Some(c) => (c.promise, c.resolve, c.reject),
        None => (Value(0), Value::UNDEFINED, Value::UNDEFINED),
    };
    for (i, v) in [cp, cr, cj, on_ful, on_rej, genr, vm.intr.promise_ctor].into_iter().enumerate() {
        vm.array_set(r, i as u32, v);
    }
    let state = vm.fixed(p, 0).as_smi();
    if state == PENDING {
        vm.roots.push(r);
        let mut list = vm.fixed(p, 2);
        if list.0 == 0 {
            list = vm.new_array(0);
            vm.set_fixed(p, 2, list);
        }
        vm.array_push(list, r);
        vm.roots.pop();
    } else {
        let v = vm.fixed(p, 1);
        if state == REJECTED && vm.fixed(p, 2) != HANDLED {
            vm.set_fixed(p, 2, HANDLED);
            // まだ知らせていなければ取り消し、知らせたあとなら「あとから処理された」を知らせる
            match vm.rejections.iter().position(|r| r.promise == p && !r.handled) {
                Some(i) => {
                    vm.rejections.remove(i);
                }
                None => vm.rejections.push(Rejection { promise: p, reason: v, handled: true, realm: vm.realm }),
            }
        }
        vm.jobs.push_back(Job::Reaction { reaction: r, arg: v, rejected: state == REJECTED });
    }
}

/// 反応のジョブ
pub fn run_reaction(vm: &mut Vm, r: Value, v: Value, rejected: bool) {
    let genr = vm.array_get(r, 5);
    if genr.0 != 0 {
        let mode = if rejected { interp::RESUME_THROW } else { interp::RESUME_NEXT };
        vm.async_resume(genr, mode, v);
        return;
    }
    let cap = Cap { promise: vm.array_get(r, 0), resolve: vm.array_get(r, 1), reject: vm.array_get(r, 2) };
    let handler = vm.array_get(r, if rejected { 4 } else { 3 });
    let result = if !vm.is_callable(handler) {
        if rejected { Err(v) } else { Ok(v) }
    } else {
        vm.call(handler, Value::UNDEFINED, &[v])
    };
    if cap.promise.0 == 0 {
        if let Err(e) = result {
            vm.report_uncaught(e);
        }
        return;
    }
    let r = match result {
        Ok(x) => cap_resolve(vm, cap, x),
        Err(e) => cap_reject(vm, cap, e),
    };
    if let Err(e) = r {
        vm.report_uncaught(e);
    }
}

fn then(vm: &mut Vm, this: Value, args: &[Value]) -> R<Value> {
    if !is_promise(vm, this) {
        return Err(vm.type_error("Promise.prototype.then called on incompatible receiver"));
    }
    let c = species_constructor(vm, this)?;
    let cap = new_capability(vm, c)?;
    let n = vm.roots.len();
    vm.roots.extend_from_slice(&[cap.promise, cap.resolve, cap.reject]);
    perform_then(vm, this, arg(args, 0), arg(args, 1), Some(cap));
    vm.roots.truncate(n);
    Ok(cap.promise)
}

pub fn perform_then(vm: &mut Vm, p: Value, on_ful: Value, on_rej: Value, cap: Option<Cap>) {
    let f = if vm.is_callable(on_ful) { on_ful } else { Value::UNDEFINED };
    let r = if vm.is_callable(on_rej) { on_rej } else { Value::UNDEFINED };
    add_reaction(vm, p, cap, f, r, Value(0));
}

fn species_constructor(vm: &mut Vm, o: Value) -> R<Value> {
    let ck = vm.atoms.constructor;
    let c = vm.get(o, ck, o)?;
    if c == Value::UNDEFINED {
        return Ok(vm.intr.promise_ctor);
    }
    if !vm.heap_is_object(c) {
        return Err(vm.type_error("object.constructor is not an object"));
    }
    let sk = vm.atoms.sym_species;
    let s = vm.get(c, sk, c)?;
    if s.is_nullish() {
        return Ok(vm.intr.promise_ctor);
    }
    if !vm.is_constructor(s) {
        return Err(vm.type_error("object.constructor[Symbol.species] is not a constructor"));
    }
    Ok(s)
}

fn invoke_then(vm: &mut Vm, p: Value, f: Value, r: Value) -> R<Value> {
    let tk = vm.atoms.then;
    let then = vm.get_v(p, tk)?;
    vm.call(then, p, &[f, r])
}

fn invoke_then_1(vm: &mut Vm, p: Value, f: Value) -> R<Value> {
    let tk = vm.atoms.then;
    let then = vm.get_v(p, tk)?;
    vm.call(then, p, &[f])
}

fn catch(vm: &mut Vm, this: Value, args: &[Value]) -> R<Value> {
    invoke_then(vm, this, Value::UNDEFINED, arg(args, 0))
}

fn finally(vm: &mut Vm, this: Value, args: &[Value]) -> R<Value> {
    if !vm.heap_is_object(this) {
        return Err(vm.type_error("Promise.prototype.finally called on non-object"));
    }
    let on = arg(args, 0);
    if !vm.is_callable(on) {
        return invoke_then(vm, this, on, on);
    }
    let c = species_constructor(vm, this)?;
    let rec = vm.alloc_array(2);
    vm.array_set(rec, 0, on);
    vm.array_set(rec, 1, c);
    vm.roots.push(rec);
    let f = closure(vm, "", 1, then_finally, rec);
    vm.roots.push(f);
    let r = closure(vm, "", 1, catch_finally, rec);
    vm.roots.push(r);
    let out = invoke_then(vm, this, f, r);
    vm.roots.truncate(vm.roots.len() - 3);
    out
}

fn then_finally(vm: &mut Vm, _this: Value, args: &[Value]) -> R<Value> {
    let rec = data(vm);
    let (on, c) = (vm.array_get(rec, 0), vm.array_get(rec, 1));
    let result = vm.call(on, Value::UNDEFINED, &[])?;
    let p = promise_resolve(vm, c, result)?;
    let v = closure(vm, "", 0, value_thunk, arg(args, 0));
    invoke_then_1(vm, p, v)
}

fn catch_finally(vm: &mut Vm, _this: Value, args: &[Value]) -> R<Value> {
    let rec = data(vm);
    let (on, c) = (vm.array_get(rec, 0), vm.array_get(rec, 1));
    let result = vm.call(on, Value::UNDEFINED, &[])?;
    let p = promise_resolve(vm, c, result)?;
    let t = closure(vm, "", 0, thrower, arg(args, 0));
    invoke_then_1(vm, p, t)
}

fn value_thunk(vm: &mut Vm, _this: Value, _args: &[Value]) -> R<Value> {
    Ok(data(vm))
}

fn thrower(vm: &mut Vm, _this: Value, _args: &[Value]) -> R<Value> {
    Err(data(vm))
}

// ---- 静的メソッド ----

/// PromiseResolve(C, x)
pub fn promise_resolve(vm: &mut Vm, c: Value, x: Value) -> R<Value> {
    if is_promise(vm, x) {
        let ck = vm.atoms.constructor;
        let xc = vm.get(x, ck, x)?;
        if xc == c {
            return Ok(x);
        }
    }
    let cap = new_capability(vm, c)?;
    vm.roots.push(cap.promise);
    cap_resolve(vm, cap, x)?;
    vm.roots.pop();
    Ok(cap.promise)
}

fn promise_resolve_static(vm: &mut Vm, this: Value, args: &[Value]) -> R<Value> {
    if !vm.heap_is_object(this) {
        return Err(vm.type_error("PromiseResolve called on non-object"));
    }
    promise_resolve(vm, this, arg(args, 0))
}

fn promise_reject_static(vm: &mut Vm, this: Value, args: &[Value]) -> R<Value> {
    let cap = new_capability(vm, this)?;
    cap_reject(vm, cap, arg(args, 0))?;
    Ok(cap.promise)
}

fn promise_try(vm: &mut Vm, this: Value, args: &[Value]) -> R<Value> {
    if !vm.heap_is_object(this) {
        return Err(vm.type_error("Promise.try called on a non-object"));
    }
    let rest = if args.is_empty() { &[][..] } else { &args[1..] };
    match vm.call(arg(args, 0), Value::UNDEFINED, rest) {
        Ok(v) => {
            vm.roots.push(v);
            let r = promise_resolve(vm, this, v);
            vm.roots.pop();
            r
        }
        Err(e) => {
            vm.roots.push(e);
            let cap = new_capability(vm, this);
            vm.roots.pop();
            let cap = cap?;
            vm.roots.push(cap.promise);
            let r = cap_reject(vm, cap, e);
            vm.roots.pop();
            r?;
            Ok(cap.promise)
        }
    }
}

fn with_resolvers(vm: &mut Vm, this: Value, _args: &[Value]) -> R<Value> {
    let cap = new_capability(vm, this)?;
    let n = vm.roots.len();
    vm.roots.push(cap.promise);
    let (res, rej) = if cap.resolve == Value::UNDEFINED {
        resolving_functions(vm, cap.promise)
    } else {
        (cap.resolve, cap.reject)
    };
    vm.roots.extend_from_slice(&[res, rej]);
    let o = vm.new_plain();
    vm.put_str(o, "promise", cap.promise, crate::shape::DEFAULT);
    vm.put_str(o, "resolve", res, crate::shape::DEFAULT);
    vm.put_str(o, "reject", rej, crate::shape::DEFAULT);
    vm.roots.truncate(n);
    Ok(o)
}

/// 組み合わせ（all など）の共通部分。each(要素の Promise, 番号, 状態) で then をつなぐ
fn combinator(
    vm: &mut Vm,
    c: Value,
    iterable: Value,
    kind: u8,
) -> R<Value> {
    let cap = new_capability(vm, c)?;
    let n = vm.roots.len();
    vm.roots.extend_from_slice(&[cap.promise, cap.resolve, cap.reject]);
    let r = combinator_inner(vm, c, iterable, kind, cap);
    let out = match r {
        Ok(()) => Ok(cap.promise),
        Err(e) => {
            cap_reject(vm, cap, e)?;
            Ok(cap.promise)
        }
    };
    vm.roots.truncate(n);
    out
}

/// 状態: Array [値の配列, 残りの数, cap_promise, cap_resolve, cap_reject, 種類]
fn combinator_inner(vm: &mut Vm, c: Value, iterable: Value, kind: u8, cap: Cap) -> R<()> {
    let rk = vm.intern_str("resolve");
    let resolve = vm.get_v(c, rk)?;
    if !vm.is_callable(resolve) {
        return Err(vm.type_error("Promise resolve is not a function"));
    }
    let (it, next) = vm.get_iterator(iterable, false)?;
    let n0 = vm.roots.len();
    vm.roots.extend_from_slice(&[it, next]);
    let values = vm.new_array(0);
    vm.roots.push(values);
    let st = vm.alloc_array(6);
    for (i, v) in [values, Value::smi(1), cap.promise, cap.resolve, cap.reject, Value::smi(kind as i32)]
        .into_iter()
        .enumerate()
    {
        vm.array_set(st, i as u32, v);
    }
    vm.roots.push(st);
    let mut i = 0usize;
    loop {
        // next / done / value の例外では反復子を閉じない
        let Some(x) = super::iterator::step_value(vm, it, next)? else { break };
        vm.roots.push(x);
        let r = combinator_element(vm, c, resolve, st, cap, kind, i, x);
        vm.roots.truncate(vm.roots.len() - 1);
        if let Err(e) = r {
            // IteratorClose(throw): 元の例外を優先する
            vm.roots.push(e);
            let _ = vm.iterator_close(it);
            vm.roots.pop();
            return Err(e);
        }
        i += 1;
    }
    let rem = vm.array_get(st, 1).as_smi() - 1;
    vm.array_set(st, 1, Value::smi(rem));
    if rem == 0 && kind != 3 {
        finish_combinator(vm, st)?;
    }
    vm.roots.truncate(n0);
    Ok(())
}

/// 要素 1 つぶん: resolve を呼んで then をつなぐ
#[allow(clippy::too_many_arguments)]
fn combinator_element(vm: &mut Vm, c: Value, resolve: Value, st: Value, cap: Cap, kind: u8, i: usize, x: Value) -> R<()> {
    let values = vm.array_get(st, 0);
    {
        vm.array_push(values, Value::UNDEFINED);
        let p = vm.call(resolve, c, &[x])?;
        vm.roots.push(p);
        let rem = vm.array_get(st, 1).as_smi();
        vm.array_set(st, 1, Value::smi(rem + 1));
        // allSettled 系は fulfilled と rejected で alreadyCalled を共有する
        let shared = vm.alloc_array(3);
        vm.array_set(shared, 0, st);
        vm.array_set(shared, 1, Value::smi(i as i32));
        vm.array_set(shared, 2, Value::FALSE);
        vm.roots.push(shared);
        let elem = |vm: &mut Vm, f: crate::vm::NativeFn| -> Value {
            let d = if kind == 1 || kind == 5 {
                shared
            } else {
                let d = vm.alloc_array(3);
                vm.array_set(d, 0, st);
                vm.array_set(d, 1, Value::smi(i as i32));
                vm.array_set(d, 2, Value::FALSE);
                d
            };
            vm.roots.push(d);
            let fv = closure(vm, "", 1, f, d);
            vm.roots.pop();
            fv
        };
        let (on_f, on_r) = match kind {
            // all
            0 | 4 => (elem(vm, all_resolve_element), cap_reject_fn(vm, cap)),
            // allSettled
            1 | 5 => (elem(vm, settled_fulfilled), elem(vm, settled_rejected)),
            // any
            2 => (cap_resolve_fn(vm, cap), elem(vm, any_reject_element)),
            // race
            _ => (cap_resolve_fn(vm, cap), cap_reject_fn(vm, cap)),
        };
        vm.roots.extend_from_slice(&[on_f, on_r]);
        let r = invoke_then(vm, p, on_f, on_r);
        vm.roots.truncate(vm.roots.len() - 4);
        r?;
    }
    Ok(())
}

fn cap_of(vm: &Vm, st: Value) -> Cap {
    Cap { promise: vm.array_get(st, 2), resolve: vm.array_get(st, 3), reject: vm.array_get(st, 4) }
}

fn cap_resolve_fn(vm: &mut Vm, cap: Cap) -> Value {
    if cap.resolve != Value::UNDEFINED {
        return cap.resolve;
    }
    resolving_functions(vm, cap.promise).0
}

fn cap_reject_fn(vm: &mut Vm, cap: Cap) -> Value {
    if cap.resolve != Value::UNDEFINED {
        return cap.reject;
    }
    resolving_functions(vm, cap.promise).1
}

fn finish_combinator(vm: &mut Vm, st: Value) -> R<()> {
    let values = vm.array_get(st, 0);
    let cap = cap_of(vm, st);
    if vm.array_get(st, 5).as_smi() >= 4 {
        // CreateKeyedPromiseCombinatorResultObject
        let keys = vm.array_get(st, 6);
        let sh = vm.root_shape(crate::shape::ObjKind::Plain, Value::NULL, 0);
        let o = vm.new_object(sh);
        vm.roots.push(o);
        for i in 0..vm.array_length(keys) {
            let k = vm.array_get(vm.elems(keys), i);
            let v = vm.array_get(vm.elems(values), i);
            vm.create_data_property_or_throw(o, k, v)?;
        }
        vm.roots.pop();
        return cap_resolve(vm, cap, o);
    }
    if vm.array_get(st, 5) == Value::smi(2) {
        let p = vm.intr.aggregate_error_proto;
        let e = vm.make_error(p, "All promises were rejected");
        vm.roots.push(e);
        let k = vm.atoms.errors;
        vm.put(e, k, values, crate::shape::WRITABLE | crate::shape::CONFIGURABLE);
        vm.roots.pop();
        return cap_reject(vm, cap, e);
    }
    cap_resolve(vm, cap, values)
}

/// 要素の関数: 1 回だけ。値を入れて、残りが 0 になったら終わる
fn element_done(vm: &mut Vm, v: Value) -> R<Value> {
    let d = data(vm);
    if vm.array_get(d, 2) == Value::TRUE {
        return Ok(Value::UNDEFINED);
    }
    vm.array_set(d, 2, Value::TRUE);
    let st = vm.array_get(d, 0);
    let i = vm.array_get(d, 1).as_smi() as u32;
    let values = vm.array_get(st, 0);
    let e = vm.elems(values);
    vm.array_set(e, i, v);
    let rem = vm.array_get(st, 1).as_smi() - 1;
    vm.array_set(st, 1, Value::smi(rem));
    if rem == 0 {
        finish_combinator(vm, st)?;
    }
    Ok(Value::UNDEFINED)
}

fn all_resolve_element(vm: &mut Vm, _this: Value, args: &[Value]) -> R<Value> {
    element_done(vm, arg(args, 0))
}

fn any_reject_element(vm: &mut Vm, _this: Value, args: &[Value]) -> R<Value> {
    element_done(vm, arg(args, 0))
}

fn settled(vm: &mut Vm, v: Value, ok: bool) -> R<Value> {
    let o = vm.new_plain();
    vm.roots.push(o);
    let s = vm.new_str(if ok { "fulfilled" } else { "rejected" });
    vm.put_str(o, "status", s, crate::shape::DEFAULT);
    vm.put_str(o, if ok { "value" } else { "reason" }, v, crate::shape::DEFAULT);
    let r = element_done(vm, o);
    vm.roots.pop();
    r
}

fn settled_fulfilled(vm: &mut Vm, _this: Value, args: &[Value]) -> R<Value> {
    settled(vm, arg(args, 0), true)
}

fn settled_rejected(vm: &mut Vm, _this: Value, args: &[Value]) -> R<Value> {
    settled(vm, arg(args, 0), false)
}

/// Promise.allKeyed / allSettledKeyed の共通部分
fn keyed(vm: &mut Vm, c: Value, promises: Value, kind: u8) -> R<Value> {
    let cap = new_capability(vm, c)?;
    let n = vm.roots.len();
    vm.roots.extend_from_slice(&[cap.promise, cap.resolve, cap.reject]);
    let r = keyed_inner(vm, c, promises, kind, cap);
    let out = match r {
        Ok(()) => Ok(cap.promise),
        Err(e) => cap_reject(vm, cap, e).map(|_| cap.promise),
    };
    vm.roots.truncate(n);
    out
}

fn keyed_inner(vm: &mut Vm, c: Value, promises: Value, kind: u8, cap: Cap) -> R<()> {
    let rk = vm.intern_str("resolve");
    let resolve = vm.get_v(c, rk)?;
    if !vm.is_callable(resolve) {
        return Err(vm.type_error("Promise resolve is not a function"));
    }
    if !vm.heap_is_object(promises) {
        return Err(vm.type_error("Promise.allKeyed requires an object"));
    }
    let all_keys = vm.own_keys(promises)?;
    vm.roots.push(all_keys);
    let values = vm.new_array(0);
    vm.roots.push(values);
    let keys = vm.new_array(0);
    vm.roots.push(keys);
    let st = vm.alloc_array(7);
    for (i, v) in
        [values, Value::smi(1), cap.promise, cap.resolve, cap.reject, Value::smi(kind as i32), keys].into_iter().enumerate()
    {
        vm.array_set(st, i as u32, v);
    }
    vm.roots.push(st);
    let mut i = 0usize;
    for j in 0..vm.array_len(all_keys) {
        let k = vm.array_get(all_keys, j);
        let Some(d) = vm.get_own_property(promises, k)? else { continue };
        if d.enumerable != Some(true) {
            continue;
        }
        vm.array_push(keys, k);
        let v = vm.get(promises, k, promises)?;
        vm.roots.push(v);
        let r = combinator_element(vm, c, resolve, st, cap, kind, i, v);
        vm.roots.pop();
        r?;
        i += 1;
    }
    let rem = vm.array_get(st, 1).as_smi() - 1;
    vm.array_set(st, 1, Value::smi(rem));
    if rem == 0 {
        finish_combinator(vm, st)?;
    }
    Ok(())
}

fn all_keyed(vm: &mut Vm, this: Value, args: &[Value]) -> R<Value> {
    keyed(vm, this, arg(args, 0), 4)
}
fn all_settled_keyed(vm: &mut Vm, this: Value, args: &[Value]) -> R<Value> {
    keyed(vm, this, arg(args, 0), 5)
}

fn all(vm: &mut Vm, this: Value, args: &[Value]) -> R<Value> {
    combinator(vm, this, arg(args, 0), 0)
}
fn all_settled(vm: &mut Vm, this: Value, args: &[Value]) -> R<Value> {
    combinator(vm, this, arg(args, 0), 1)
}
fn any(vm: &mut Vm, this: Value, args: &[Value]) -> R<Value> {
    combinator(vm, this, arg(args, 0), 2)
}
fn race(vm: &mut Vm, this: Value, args: &[Value]) -> R<Value> {
    combinator(vm, this, arg(args, 0), 3)
}

// ---- await ----

/// await v: 決まったら g を再開する
pub fn await_value(vm: &mut Vm, g: Value, v: Value) -> R<()> {
    let c = vm.intr.promise_ctor;
    let p = promise_resolve(vm, c, v)?;
    vm.roots.push(p);
    add_reaction(vm, p, None, Value::UNDEFINED, Value::UNDEFINED, g);
    vm.roots.pop();
    Ok(())
}

// ---- 同期の反復子を非同期に見せる（for await で同期の反復可能を回すとき） ----

pub fn async_from_sync(vm: &mut Vm, it: Value, next: Value) -> (Value, Value) {
    let rec = vm.alloc_array(2);
    vm.array_set(rec, 0, it);
    vm.array_set(rec, 1, next);
    vm.roots.push(rec);
    let p = vm.intr.async_from_sync_iterator_proto;
    let o = vm.new_plain_with(p, 3);
    vm.roots.push(o);
    let f = closure(vm, "next", 1, from_sync_next, rec);
    vm.put_str(o, "next", f, crate::shape::WRITABLE | crate::shape::CONFIGURABLE);
    let r = closure(vm, "return", 1, from_sync_return, rec);
    vm.put_str(o, "return", r, crate::shape::WRITABLE | crate::shape::CONFIGURABLE);
    vm.roots.push(r);
    let t = closure(vm, "throw", 1, from_sync_throw, rec);
    vm.put_str(o, "throw", t, crate::shape::WRITABLE | crate::shape::CONFIGURABLE);
    vm.roots.truncate(vm.roots.len() - 3);
    (o, f)
}

/// AsyncFromSyncIteratorContinuation。close が true なら、値が拒否されたとき同期の反復子を閉じる
fn from_sync_continue(vm: &mut Vm, it: Value, res: Value, close: bool) -> R<Value> {
    if !vm.heap_is_object(res) {
        return Err(vm.type_error("Iterator result is not an object"));
    }
    let dk = vm.atoms.done;
    let done = vm.get(res, dk, res)?;
    let done = vm.to_boolean(done);
    let vk = vm.atoms.value;
    let v = vm.get(res, vk, res)?;
    let c = vm.intr.promise_ctor;
    let p = match promise_resolve(vm, c, v) {
        Ok(p) => p,
        Err(e) => {
            if !done && close {
                vm.roots.push(e);
                let _ = vm.iterator_close(it);
                vm.roots.pop();
            }
            return Err(e);
        }
    };
    vm.roots.push(p);
    let unwrap = closure(vm, "", 1, if done { unwrap_done } else { unwrap_value }, Value::UNDEFINED);
    vm.roots.push(unwrap);
    let on_rej = if done || !close { Value::UNDEFINED } else { closure(vm, "", 1, close_sync, it) };
    vm.roots.push(on_rej);
    let out = new_promise(vm);
    vm.roots.push(out);
    perform_then(vm, p, unwrap, on_rej, Some(Cap { promise: out, resolve: Value::UNDEFINED, reject: Value::UNDEFINED }));
    vm.roots.truncate(vm.roots.len() - 4);
    Ok(out)
}

/// 値が拒否された: 同期の反復子を閉じて、元の例外を投げ直す
fn close_sync(vm: &mut Vm, _this: Value, args: &[Value]) -> R<Value> {
    let it = data(vm);
    let e = arg(args, 0);
    vm.roots.push(e);
    let _ = vm.iterator_close(it);
    vm.roots.pop();
    Err(e)
}

fn unwrap_value(vm: &mut Vm, _this: Value, args: &[Value]) -> R<Value> {
    Ok(super::iter_result(vm, arg(args, 0), false))
}

fn unwrap_done(vm: &mut Vm, _this: Value, args: &[Value]) -> R<Value> {
    Ok(super::iter_result(vm, arg(args, 0), true))
}

fn wrap_error(vm: &mut Vm, r: R<Value>) -> Value {
    match r {
        Ok(p) => p,
        Err(e) => {
            let p = new_promise(vm);
            reject_promise(vm, p, e);
            p
        }
    }
}

fn from_sync_next(vm: &mut Vm, _this: Value, args: &[Value]) -> R<Value> {
    let rec = data(vm);
    let (it, next) = (vm.array_get(rec, 0), vm.array_get(rec, 1));
    let r = vm.call(next, it, &args[..args.len().min(1)]).and_then(|res| from_sync_continue(vm, it, res, true));
    Ok(wrap_error(vm, r))
}

fn from_sync_return(vm: &mut Vm, _this: Value, args: &[Value]) -> R<Value> {
    let rec = data(vm);
    let it = vm.array_get(rec, 0);
    let r = (|| {
        let rk = vm.atoms.return_;
        let m = vm.get(it, rk, it)?;
        if m.is_nullish() {
            let o = super::iter_result(vm, arg(args, 0), true);
            let p = new_promise(vm);
            fulfill_promise(vm, p, o);
            return Ok(p);
        }
        let res = vm.call(m, it, &args[..args.len().min(1)])?;
        from_sync_continue(vm, it, res, false)
    })();
    Ok(wrap_error(vm, r))
}

fn from_sync_throw(vm: &mut Vm, _this: Value, args: &[Value]) -> R<Value> {
    let rec = data(vm);
    let it = vm.array_get(rec, 0);
    let r = (|| {
        let tk = vm.atoms.throw_;
        let m = vm.get(it, tk, it)?;
        if m.is_nullish() {
            // throw がない: 閉じて TypeError
            vm.iterator_close(it)?;
            return Err(vm.type_error("The iterator does not provide a 'throw' method"));
        }
        let res = vm.call(m, it, &args[..args.len().min(1)])?;
        from_sync_continue(vm, it, res, true)
    })();
    Ok(wrap_error(vm, r))
}
