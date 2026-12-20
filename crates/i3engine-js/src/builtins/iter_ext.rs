//! Iterator.concat・zip・zipKeyed と Iterator.prototype の chunks・windows・includes・join
//!
//! concat・chunks・windows・zip のヘルパーは iter_helpers と同じ状態の配列を使う（種類は HELPER）。
//! 追加の欄: [8] windows の undersized（true で allow-partial）/ zip の反復子の配列、[9] 終わったか / zip の next の配列、
//! [10] zip の padding、[11] zip の mode、[12] zipKeyed のキー

use super::iter_helpers::{
    COMPLETED, HELPER, RUNNING, S_COUNT, S_FN, S_IT, S_NEXT, S_OP, S_STATE, START, close_keep, direct_next,
    get_flattenable, set_state, this_object,
};
use super::iterator::step_value;
use super::{arg, iter_result, method};
use crate::object::R;
use crate::shape::ObjKind;
use crate::value::Value;
use crate::vm::Vm;
use alloc::vec::Vec;

pub const FIRST_OP: i32 = 5;
const CONCAT: i32 = 5;
const CHUNKS: i32 = 6;
const WINDOWS: i32 = 7;
pub const ZIP: i32 = 8;

const X_FLAG: u32 = 8;
const X_ITERS: u32 = 8;
const X_DONE: u32 = 9;
const X_NEXTS: u32 = 9;
const X_PADDING: u32 = 10;
const X_MODE: u32 = 11;
const X_KEYS: u32 = 12;
const STATE_LEN: usize = 13;

const SHORTEST: i32 = 0;
const LONGEST: i32 = 1;
const STRICT: i32 = 2;

pub fn init(vm: &mut Vm) {
    let ip = vm.intr.iterator_proto;
    let c = vm.intr.iterator_ctor;
    method(vm, c, "concat", 0, concat);
    method(vm, c, "zip", 1, zip);
    method(vm, c, "zipKeyed", 1, zip_keyed);
    method(vm, ip, "chunks", 1, chunks);
    method(vm, ip, "windows", 1, windows);
    method(vm, ip, "includes", 1, includes);
    method(vm, ip, "join", 1, join);
}

// ---- 共通 ----

/// 状態の配列を作ってヘルパーにする。vals は (欄, 値)
fn new_helper(vm: &mut Vm, op: i32, vals: &[(u32, Value)]) -> Value {
    let base = vm.roots.len();
    for &(_, v) in vals {
        vm.roots.push(v);
    }
    let st = vm.alloc_array(STATE_LEN);
    for i in 0..STATE_LEN {
        vm.array_set(st, i as u32, Value::UNDEFINED);
    }
    vm.array_set(st, S_STATE, Value::smi(START));
    vm.array_set(st, S_OP, Value::smi(op));
    for &(i, v) in vals {
        vm.array_set(st, i, v);
    }
    vm.roots.truncate(base);
    vm.roots.push(st);
    let proto = vm.intr.iterator_helper_proto;
    let s = vm.root_shape(ObjKind::Iterator, proto, 0);
    let h = vm.new_object(s);
    vm.roots.pop();
    vm.set_fixed(h, 0, st);
    vm.set_fixed(h, 1, Value::smi(0));
    vm.set_fixed(h, 2, Value::smi(HELPER));
    h
}

fn array_from(vm: &mut Vm, vals: &[Value]) -> Value {
    let a = vm.new_array(0);
    for &v in vals {
        vm.array_push(a, v);
    }
    a
}

/// 配列の反復子の列を、後ろから閉じる。throw が true なら閉じるときの例外は捨てる。最初の例外を返す
fn close_list(vm: &mut Vm, list: &[Value], throw: bool) -> R<()> {
    let base = vm.roots.len();
    let mut first: Option<Value> = None;
    for &it in list.iter().rev() {
        if it == Value::UNDEFINED {
            continue;
        }
        if let Err(e) = vm.iterator_close(it) {
            if first.is_none() {
                vm.roots.push(e);
                first = Some(e);
            }
        }
    }
    vm.roots.truncate(base);
    match first {
        Some(e) if !throw => Err(e),
        _ => Ok(()),
    }
}

fn rooted_err(vm: &mut Vm, e: Value, list: &[Value]) -> Value {
    vm.roots.push(e);
    let _ = close_list(vm, list, true);
    vm.roots.pop();
    e
}

fn finished_state(vm: &mut Vm, st: Value) -> bool {
    vm.array_get(st, X_DONE) == Value::TRUE
}

// ---- Iterator.concat ----

fn concat(vm: &mut Vm, _this: Value, args: &[Value]) -> R<Value> {
    let base = vm.roots.len();
    let ik = vm.atoms.sym_iterator;
    for &item in args {
        if !vm.heap_is_object(item) {
            vm.roots.truncate(base);
            return Err(vm.type_error("Iterator.concat argument is not an object"));
        }
        let m = match super::string::get_method(vm, item, ik) {
            Ok(m) => m,
            Err(e) => {
                vm.roots.truncate(base);
                return Err(e);
            }
        };
        if m == Value::UNDEFINED {
            vm.roots.truncate(base);
            return Err(vm.type_error("Iterator.concat argument is not iterable"));
        }
        vm.roots.push(m);
        vm.roots.push(item);
    }
    let items: Vec<Value> = vm.roots[base..].to_vec();
    let list = vm.alloc_array(items.len());
    for (i, v) in items.into_iter().enumerate() {
        vm.array_set(list, i as u32, v);
    }
    vm.roots.truncate(base);
    Ok(new_helper(vm, CONCAT, &[(S_FN, list), (S_COUNT, Value::smi(0))]))
}

fn concat_step(vm: &mut Vm, st: Value) -> R<Option<Value>> {
    loop {
        let mut it = vm.array_get(st, S_IT);
        if it == Value::UNDEFINED {
            let list = vm.array_get(st, S_FN);
            let idx = vm.array_get(st, S_COUNT).as_smi() as u32;
            if idx * 2 >= vm.array_len(list) {
                return Ok(None);
            }
            let (m, iterable) = (vm.array_get(list, idx * 2), vm.array_get(list, idx * 2 + 1));
            vm.array_set(st, S_COUNT, Value::smi(idx as i32 + 1));
            it = vm.call(m, iterable, &[])?;
            if !vm.heap_is_object(it) {
                return Err(vm.type_error("Iterator is not an object"));
            }
            vm.roots.push(it);
            let next = direct_next(vm, it);
            vm.roots.pop();
            let next = next?;
            vm.array_set(st, S_IT, it);
            vm.array_set(st, S_NEXT, next);
        }
        let next = vm.array_get(st, S_NEXT);
        match step_value(vm, it, next)? {
            Some(v) => return Ok(Some(v)),
            None => vm.array_set(st, S_IT, Value::UNDEFINED),
        }
    }
}

// ---- chunks・windows ----

/// 大きさの引数。Number の整数で 1..=2^32-1。不正なら、反復子を閉じて例外
fn size_arg(vm: &mut Vm, o: Value, v: Value) -> R<f64> {
    if !vm.is_number(v) {
        let e = vm.type_error("Size must be a number");
        return Err(close_keep(vm, o, e));
    }
    let n = vm.num(v);
    if n.is_nan() || n.is_infinite() || n % 1.0 != 0.0 {
        let e = vm.type_error("Size must be an integer");
        return Err(close_keep(vm, o, e));
    }
    if n < 1.0 || n > 4294967295.0 {
        let e = vm.range_error("Size is out of range");
        return Err(close_keep(vm, o, e));
    }
    Ok(n)
}

fn chunks(vm: &mut Vm, this: Value, args: &[Value]) -> R<Value> {
    let o = this_object(vm, this, "chunks")?;
    let n = size_arg(vm, o, arg(args, 0))?;
    let next = direct_next(vm, o)?;
    let n = vm.number(n);
    let buf = vm.new_array(0);
    Ok(new_helper(vm, CHUNKS, &[(S_IT, o), (S_NEXT, next), (S_FN, buf), (S_COUNT, n)]))
}

fn windows(vm: &mut Vm, this: Value, args: &[Value]) -> R<Value> {
    let o = this_object(vm, this, "windows")?;
    let n = size_arg(vm, o, arg(args, 0))?;
    let u = arg(args, 1);
    let partial = if u == Value::UNDEFINED || (vm.is_string(u) && vm.str_eq_ascii(u, "only-full")) {
        false
    } else if vm.is_string(u) && vm.str_eq_ascii(u, "allow-partial") {
        true
    } else {
        let e = vm.type_error("undersized must be \"only-full\" or \"allow-partial\"");
        return Err(close_keep(vm, o, e));
    };
    let next = direct_next(vm, o)?;
    let n = vm.number(n);
    let buf = vm.new_array(0);
    Ok(new_helper(
        vm,
        WINDOWS,
        &[(S_IT, o), (S_NEXT, next), (S_FN, buf), (S_COUNT, n), (X_FLAG, Value::bool(partial))],
    ))
}

fn chunks_step(vm: &mut Vm, st: Value) -> R<Option<Value>> {
    if finished_state(vm, st) {
        return Ok(None);
    }
    let (it, next) = (vm.array_get(st, S_IT), vm.array_get(st, S_NEXT));
    let size = vm.num(vm.array_get(st, S_COUNT));
    loop {
        let buf = vm.array_get(st, S_FN);
        match step_value(vm, it, next)? {
            None => {
                vm.array_set(st, X_DONE, Value::TRUE);
                return Ok(if vm.array_length(buf) > 0 { Some(buf) } else { None });
            }
            Some(v) => {
                vm.array_push(buf, v);
                if vm.array_length(buf) as f64 == size {
                    let fresh = vm.new_array(0);
                    vm.array_set(st, S_FN, fresh);
                    return Ok(Some(buf));
                }
            }
        }
    }
}

fn windows_step(vm: &mut Vm, st: Value) -> R<Option<Value>> {
    if finished_state(vm, st) {
        return Ok(None);
    }
    let (it, next) = (vm.array_get(st, S_IT), vm.array_get(st, S_NEXT));
    let size = vm.num(vm.array_get(st, S_COUNT));
    loop {
        let mut buf = vm.array_get(st, S_FN);
        match step_value(vm, it, next)? {
            None => {
                vm.array_set(st, X_DONE, Value::TRUE);
                let len = vm.array_length(buf) as f64;
                if vm.array_get(st, X_FLAG) == Value::TRUE && len > 0.0 && len < size {
                    let vals = vm.array_values(buf);
                    return Ok(Some(array_from(vm, &vals)));
                }
                return Ok(None);
            }
            Some(v) => {
                vm.array_push(buf, v);
                let mut vals = vm.array_values(buf);
                if vals.len() as f64 > size {
                    vals.remove(0);
                    buf = array_from(vm, &vals);
                    vm.array_set(st, S_FN, buf);
                }
                if vals.len() as f64 == size {
                    return Ok(Some(array_from(vm, &vals)));
                }
            }
        }
    }
}

// ---- includes・join ----

fn includes(vm: &mut Vm, this: Value, args: &[Value]) -> R<Value> {
    let o = this_object(vm, this, "includes")?;
    let sk = arg(args, 1);
    let mut skip = 0.0;
    if sk != Value::UNDEFINED {
        if !vm.is_number(sk) {
            let e = vm.type_error("skippedElements must be a number");
            return Err(close_keep(vm, o, e));
        }
        skip = vm.num(sk);
        if skip.is_nan() || (skip.is_finite() && skip % 1.0 != 0.0) {
            let e = vm.type_error("skippedElements must be an integer");
            return Err(close_keep(vm, o, e));
        }
        if skip < 0.0 || (skip.is_finite() && skip > 9007199254740991.0) {
            let e = vm.range_error("skippedElements is out of range");
            return Err(close_keep(vm, o, e));
        }
    }
    let next = direct_next(vm, o)?;
    let needle = arg(args, 0);
    loop {
        let Some(v) = step_value(vm, o, next)? else { return Ok(Value::FALSE) };
        if skip > 0.0 {
            skip -= 1.0;
        } else if vm.same_value_zero(v, needle) {
            vm.iterator_close(o)?;
            return Ok(Value::TRUE);
        }
    }
}

fn join(vm: &mut Vm, this: Value, args: &[Value]) -> R<Value> {
    let o = this_object(vm, this, "join")?;
    let sep = arg(args, 0);
    let sep = if sep == Value::UNDEFINED {
        vm.new_str(",")
    } else {
        match vm.to_string(sep) {
            Ok(s) => s,
            Err(e) => return Err(close_keep(vm, o, e)),
        }
    };
    let base = vm.roots.len();
    vm.roots.push(sep);
    let next = match direct_next(vm, o) {
        Ok(n) => n,
        Err(e) => {
            vm.roots.truncate(base);
            return Err(e);
        }
    };
    vm.roots.push(next);
    let mut acc = vm.new_str("");
    vm.roots.push(acc);
    let mut first = true;
    let r = loop {
        let v = match step_value(vm, o, next) {
            Ok(Some(v)) => v,
            Ok(None) => break Ok(acc),
            Err(e) => break Err(e),
        };
        if !first {
            acc = vm.concat(acc, sep);
            vm.roots.pop();
            vm.roots.push(acc);
        }
        first = false;
        if !v.is_nullish() {
            vm.roots.push(v);
            let s = vm.to_string(v);
            vm.roots.pop();
            match s {
                Ok(s) => {
                    acc = vm.concat(acc, s);
                    vm.roots.pop();
                    vm.roots.push(acc);
                }
                Err(e) => break Err(close_keep(vm, o, e)),
            }
        }
    };
    vm.roots.truncate(base);
    r
}

// ---- Iterator.zip・zipKeyed ----

fn zip(vm: &mut Vm, _this: Value, args: &[Value]) -> R<Value> {
    zip_common(vm, args, false)
}

fn zip_keyed(vm: &mut Vm, _this: Value, args: &[Value]) -> R<Value> {
    zip_common(vm, args, true)
}

fn zip_common(vm: &mut Vm, args: &[Value], keyed: bool) -> R<Value> {
    let iterables = arg(args, 0);
    if !vm.heap_is_object(iterables) {
        return Err(vm.type_error("Iterator.zip argument is not an object"));
    }
    let opts = arg(args, 1);
    let mut mode = SHORTEST;
    let mut padding_opt = Value::UNDEFINED;
    if opts != Value::UNDEFINED {
        if !vm.heap_is_object(opts) {
            return Err(vm.type_error("Iterator.zip options is not an object"));
        }
        let mk = vm.intern_str("mode");
        let m = vm.get(opts, mk, opts)?;
        if m != Value::UNDEFINED {
            mode = if !vm.is_string(m) {
                -1
            } else if vm.str_eq_ascii(m, "shortest") {
                SHORTEST
            } else if vm.str_eq_ascii(m, "longest") {
                LONGEST
            } else if vm.str_eq_ascii(m, "strict") {
                STRICT
            } else {
                -1
            };
            if mode < 0 {
                return Err(vm.type_error("Invalid zip mode"));
            }
        }
        if mode == LONGEST {
            let pk = vm.intern_str("padding");
            padding_opt = vm.get(opts, pk, opts)?;
            if padding_opt != Value::UNDEFINED && !vm.heap_is_object(padding_opt) {
                return Err(vm.type_error("Iterator.zip padding is not an object"));
            }
        }
    }
    let base = vm.roots.len();
    let r = zip_build(vm, iterables, mode, padding_opt, keyed);
    vm.roots.truncate(base);
    r
}

fn zip_build(vm: &mut Vm, iterables: Value, mode: i32, padding_opt: Value, keyed: bool) -> R<Value> {
    vm.roots.push(iterables);
    vm.roots.push(padding_opt);
    let mut iters: Vec<Value> = Vec::new();
    let mut nexts: Vec<Value> = Vec::new();
    let mut keys: Vec<Value> = Vec::new();
    if keyed {
        let all = vm.own_keys(iterables)?;
        vm.roots.push(all);
        for i in 0..vm.array_len(all) {
            let key = vm.array_get(all, i);
            if vm.is_private_symbol(key) {
                continue;
            }
            let r = (|| -> R<Option<(Value, Value)>> {
                let Some(d) = vm.get_own_property(iterables, key)? else { return Ok(None) };
                if d.enumerable != Some(true) {
                    return Ok(None);
                }
                let v = vm.get(iterables, key, iterables)?;
                if v == Value::UNDEFINED {
                    return Ok(None);
                }
                vm.roots.push(v);
                let r = get_flattenable(vm, v, false);
                vm.roots.pop();
                r.map(Some)
            })();
            match r {
                Ok(Some((it, next))) => {
                    vm.roots.push(it);
                    vm.roots.push(next);
                    vm.roots.push(key);
                    iters.push(it);
                    nexts.push(next);
                    keys.push(key);
                }
                Ok(None) => {}
                Err(e) => return Err(rooted_err(vm, e, &iters)),
            }
        }
    } else {
        let (input, input_next) = vm.get_iterator(iterables, false)?;
        vm.roots.push(input);
        vm.roots.push(input_next);
        loop {
            match step_value(vm, input, input_next) {
                Err(e) => return Err(rooted_err(vm, e, &iters)),
                Ok(None) => break,
                Ok(Some(v)) => {
                    vm.roots.push(v);
                    let r = get_flattenable(vm, v, false);
                    vm.roots.pop();
                    match r {
                        Ok((it, next)) => {
                            vm.roots.push(it);
                            vm.roots.push(next);
                            iters.push(it);
                            nexts.push(next);
                        }
                        Err(e) => {
                            let mut all = Vec::with_capacity(iters.len() + 1);
                            all.push(input);
                            all.extend_from_slice(&iters);
                            return Err(rooted_err(vm, e, &all));
                        }
                    }
                }
            }
        }
    }
    let n = iters.len();
    let mut padding: Vec<Value> = Vec::new();
    if mode == LONGEST {
        if padding_opt == Value::UNDEFINED {
            padding.resize(n, Value::UNDEFINED);
        } else if keyed {
            for &key in &keys {
                match vm.get(padding_opt, key, padding_opt) {
                    Ok(v) => {
                        vm.roots.push(v);
                        padding.push(v);
                    }
                    Err(e) => return Err(rooted_err(vm, e, &iters)),
                }
            }
        } else {
            let (pit, pnext) = match vm.get_iterator(padding_opt, false) {
                Ok(p) => p,
                Err(e) => return Err(rooted_err(vm, e, &iters)),
            };
            vm.roots.push(pit);
            vm.roots.push(pnext);
            let mut using = true;
            for _ in 0..n {
                if using {
                    match step_value(vm, pit, pnext) {
                        Err(e) => return Err(rooted_err(vm, e, &iters)),
                        Ok(None) => {
                            using = false;
                            padding.push(Value::UNDEFINED);
                        }
                        Ok(Some(v)) => {
                            vm.roots.push(v);
                            padding.push(v);
                        }
                    }
                } else {
                    padding.push(Value::UNDEFINED);
                }
            }
            if using {
                if let Err(e) = vm.iterator_close(pit) {
                    return Err(rooted_err(vm, e, &iters));
                }
            }
        }
    }
    let a_iters = vm.alloc_array(n);
    for (i, &v) in iters.iter().enumerate() {
        vm.array_set(a_iters, i as u32, v);
    }
    vm.roots.push(a_iters);
    let a_nexts = vm.alloc_array(n);
    for (i, &v) in nexts.iter().enumerate() {
        vm.array_set(a_nexts, i as u32, v);
    }
    vm.roots.push(a_nexts);
    let mut vals = alloc::vec![(X_ITERS, a_iters), (X_NEXTS, a_nexts), (X_MODE, Value::smi(mode))];
    if mode == LONGEST {
        let a = vm.alloc_array(n);
        for (i, &v) in padding.iter().enumerate() {
            vm.array_set(a, i as u32, v);
        }
        vm.roots.push(a);
        vals.push((X_PADDING, a));
    }
    if keyed {
        let a = vm.alloc_array(n);
        for (i, &v) in keys.iter().enumerate() {
            vm.array_set(a, i as u32, v);
        }
        vm.roots.push(a);
        vals.push((X_KEYS, a));
    }
    Ok(new_helper(vm, ZIP, &vals))
}

/// まだ開いている反復子を後ろから閉じる。throw が true なら閉じるときの例外は捨てる
fn zip_close_all(vm: &mut Vm, st: Value, throw: bool) -> R<()> {
    let iters = vm.array_get(st, X_ITERS);
    let open: Vec<Value> = (0..vm.array_len(iters)).map(|i| vm.array_get(iters, i)).collect();
    for i in 0..open.len() {
        vm.array_set(iters, i as u32, Value::UNDEFINED);
    }
    let base = vm.roots.len();
    vm.roots.extend_from_slice(&open);
    let r = close_list(vm, &open, throw);
    vm.roots.truncate(base);
    r
}

fn zip_fail(vm: &mut Vm, st: Value, e: Value) -> Value {
    vm.roots.push(e);
    let _ = zip_close_all(vm, st, true);
    vm.roots.pop();
    e
}

fn zip_step(vm: &mut Vm, st: Value) -> R<Option<Value>> {
    let (iters, nexts) = (vm.array_get(st, X_ITERS), vm.array_get(st, X_NEXTS));
    let (padding, keys) = (vm.array_get(st, X_PADDING), vm.array_get(st, X_KEYS));
    let mode = vm.array_get(st, X_MODE).as_smi();
    let n = vm.array_len(iters);
    if n == 0 {
        return Ok(None);
    }
    let base = vm.roots.len();
    let results = vm.new_array(0);
    vm.roots.push(results);
    let r = (|| -> R<Option<Value>> {
        for i in 0..n {
            let it = vm.array_get(iters, i);
            let step = if it == Value::UNDEFINED {
                Ok(Some(vm.array_get(padding, i)))
            } else {
                step_value(vm, it, vm.array_get(nexts, i))
            };
            let v = match step {
                Err(e) => {
                    vm.array_set(iters, i, Value::UNDEFINED);
                    return Err(zip_fail(vm, st, e));
                }
                Ok(Some(v)) => v,
                Ok(None) => {
                    vm.array_set(iters, i, Value::UNDEFINED);
                    match mode {
                        SHORTEST => {
                            zip_close_all(vm, st, false)?;
                            return Ok(None);
                        }
                        STRICT => {
                            if i != 0 {
                                let e = vm.type_error("Iterators have different lengths");
                                return Err(zip_fail(vm, st, e));
                            }
                            for k in 1..n {
                                let (kit, knext) = (vm.array_get(iters, k), vm.array_get(nexts, k));
                                let done = (|| -> R<bool> {
                                    let res = vm.call(knext, kit, &[])?;
                                    if !vm.heap_is_object(res) {
                                        return Err(vm.type_error("Iterator result is not an object"));
                                    }
                                    let dk = vm.atoms.done;
                                    let d = vm.get(res, dk, res)?;
                                    Ok(vm.to_boolean(d))
                                })();
                                match done {
                                    Err(e) => {
                                        vm.array_set(iters, k, Value::UNDEFINED);
                                        return Err(zip_fail(vm, st, e));
                                    }
                                    Ok(true) => vm.array_set(iters, k, Value::UNDEFINED),
                                    Ok(false) => {
                                        let e = vm.type_error("Iterators have different lengths");
                                        return Err(zip_fail(vm, st, e));
                                    }
                                }
                            }
                            return Ok(None);
                        }
                        _ => {
                            if (0..n).all(|j| vm.array_get(iters, j) == Value::UNDEFINED) {
                                return Ok(None);
                            }
                            vm.array_get(padding, i)
                        }
                    }
                }
            };
            vm.roots.push(v);
            vm.array_push(results, v);
        }
        if keys == Value::UNDEFINED {
            return Ok(Some(results));
        }
        let obj = vm.new_plain_with(Value::NULL, 4);
        vm.roots.push(obj);
        let vals = vm.array_values(results);
        for (i, v) in vals.into_iter().enumerate() {
            let key = vm.array_get(keys, i as u32);
            vm.create_data_property_or_throw(obj, key, v)?;
        }
        Ok(Some(obj))
    })();
    vm.roots.truncate(base);
    r
}

pub(super) fn zip_return(vm: &mut Vm, st: Value) -> R<Value> {
    match vm.array_get(st, S_STATE).as_smi() {
        RUNNING => return Err(vm.type_error("Generator is already running")),
        COMPLETED => {}
        START => {
            set_state(vm, st, COMPLETED);
            zip_close_all(vm, st, false)?;
        }
        _ => {
            set_state(vm, st, RUNNING);
            let r = zip_close_all(vm, st, false);
            set_state(vm, st, COMPLETED);
            r?;
        }
    }
    Ok(iter_result(vm, Value::UNDEFINED, true))
}

pub(super) fn step(vm: &mut Vm, st: Value, op: i32) -> R<Option<Value>> {
    match op {
        CONCAT => concat_step(vm, st),
        CHUNKS => chunks_step(vm, st),
        WINDOWS => windows_step(vm, st),
        _ => zip_step(vm, st),
    }
}
