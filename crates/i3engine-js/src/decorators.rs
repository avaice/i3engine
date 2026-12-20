//! デコレーター（TC39 proposal-decorators）の実行時の部分
//!
//! コンパイラーが並べた引数の配列を受け取り、デコレーターを呼んで要素を定義する。
//! 状態は st = [静的な extra initializer, インスタンスの extra initializer, クラスの extra initializer]。
//! フィールドの列（fields / statics）は key, 初期化関数 の並びで、key が undefined のものは
//! 「this で呼ぶだけの関数」（addInitializer と static ブロック）

use crate::builtins::{arg, closure, data};
use crate::object::{Desc, R};
use crate::shape::DEFAULT;
use crate::value::Value;
use crate::vm::Vm;

const METHOD: i32 = 0;
const GETTER: i32 = 1;
const SETTER: i32 = 2;
const FIELD: i32 = 3;
const ACCESSOR: i32 = 4;
const BLOCK: i32 = 5;

const STATIC: i32 = 1;
const PRIVATE: i32 = 2;

pub const DECO_STATE: u8 = 0;
pub const DECO_META: u8 = 1;
pub const DECO_ELEMENT: u8 = 2;
pub const DECO_FINISH: u8 = 3;
pub const DECO_CLASS: u8 = 4;
pub const DECO_RUN: u8 = 5;

impl Vm {
    pub(crate) fn deco_call(&mut self, routine: u8, args: Value) -> R<Value> {
        if routine == DECO_STATE {
            return Ok(self.deco_state());
        }
        let a = self.array_values(args);
        let mark = self.roots.len();
        let r = match routine {
            DECO_META => self.deco_meta(&a),
            DECO_ELEMENT => self.deco_element(&a),
            DECO_FINISH => self.deco_finish(&a),
            DECO_CLASS => self.deco_class(&a),
            _ => self.deco_run(&a),
        };
        self.roots.truncate(mark);
        r
    }

    fn deco_state(&mut self) -> Value {
        let st = self.new_array(0);
        self.roots.push(st);
        for _ in 0..3 {
            let l = self.new_array(0);
            self.array_push(st, l);
        }
        st
    }

    fn deco_list(&mut self, st: Value, i: i32) -> R<Value> {
        self.get(st, Value::smi(i), st)
    }

    /// 継承元の metadata を親にした、新しい metadata オブジェクト
    fn deco_meta(&mut self, a: &[Value]) -> R<Value> {
        let sup = arg(a, 0);
        let mut parent = Value::NULL;
        if self.heap_is_object(sup) {
            let k = self.atoms.sym_metadata;
            let m = self.get(sup, k, sup)?;
            if self.heap_is_object(m) {
                parent = m;
            }
        }
        Ok(self.new_plain_with(parent, 0))
    }

    fn deco_name(&mut self, key: Value, private: bool) -> R<Value> {
        if private {
            return Ok(self.heap.rv(key.off() + 4));
        }
        if self.is_symbol(key) {
            return Ok(key);
        }
        self.to_string(key)
    }

    /// elem が Some（キー）なら、要素のデコレーターの context。None ならクラスの
    fn deco_context(&mut self, kind: &str, name: Value, flags: i32, meta: Value, rec: Value, elem: Option<Value>) -> R<Value> {
        let o = self.new_plain();
        self.roots.push(o);
        let k = self.new_str(kind);
        self.put_str(o, "kind", k, DEFAULT);
        self.put_str(o, "name", name, DEFAULT);
        if let Some(key) = elem {
            let private = flags & PRIVATE != 0;
            let acc = self.new_plain();
            self.roots.push(acc);
            let r = self.alloc_array(2);
            self.roots.push(r);
            self.array_set(r, 0, key);
            self.array_set(r, 1, Value::smi(private as i32));
            let has = closure(self, "has", 1, access_has, r);
            self.put_str(acc, "has", has, DEFAULT);
            if matches!(kind, "method" | "getter" | "field" | "accessor") {
                let f = closure(self, "get", 1, access_get, r);
                self.put_str(acc, "get", f, DEFAULT);
            }
            if matches!(kind, "setter" | "field" | "accessor") {
                let f = closure(self, "set", 2, access_set, r);
                self.put_str(acc, "set", f, DEFAULT);
            }
            self.put_str(o, "access", acc, DEFAULT);
            self.put_str(o, "static", Value::bool(flags & STATIC != 0), DEFAULT);
            self.put_str(o, "private", Value::bool(private), DEFAULT);
        }
        if meta != Value::UNDEFINED {
            self.put_str(o, "metadata", meta, DEFAULT);
        }
        let f = closure(self, "addInitializer", 1, add_initializer, rec);
        self.put_str(o, "addInitializer", f, DEFAULT);
        Ok(o)
    }

    /// addInitializer の記録: [追加先の配列, 終わったか]
    fn deco_rec(&mut self, target: Value) -> Value {
        let r = self.alloc_array(2);
        self.array_set(r, 0, target);
        self.array_set(r, 1, Value::FALSE);
        self.roots.push(r);
        r
    }

    fn deco_callable(&mut self, f: Value, what: &str) -> R<()> {
        if self.is_callable(f) {
            return Ok(());
        }
        Err(self.type_error(what))
    }

    /// 要素 1 つにデコレーターを（後ろから）適用して、定義する
    fn deco_element(&mut self, a: &[Value]) -> R<Value> {
        let kind = arg(a, 0).as_smi();
        let decs = self.array_values(arg(a, 1));
        let key = arg(a, 2);
        let orig = arg(a, 3);
        let flags = arg(a, 4).as_smi();
        let meta = arg(a, 5);
        let target = arg(a, 6);
        let list = arg(a, 7);
        let st = arg(a, 8);
        let private = flags & PRIVATE != 0;
        if kind == BLOCK {
            self.array_push(list, Value::UNDEFINED);
            self.array_push(list, orig);
            self.array_push(list, Value::smi(0));
            return Ok(Value::UNDEFINED);
        }
        let name = self.deco_name(key, private)?;
        self.roots.push(name);
        let mut get = orig;
        let mut set = Value::UNDEFINED;
        let mut storage = Value::UNDEFINED;
        if kind == ACCESSOR {
            let d = if self.is_string(name) { name } else { self.atoms.empty };
            storage = self.new_private_symbol(d);
            self.roots.push(storage);
            get = closure(self, "", 0, accessor_get, storage);
            self.roots.push(get);
            set = closure(self, "", 1, accessor_set, storage);
            self.roots.push(set);
        }
        let extras = if kind == FIELD {
            let e = self.new_array(0);
            self.roots.push(e);
            e
        } else {
            self.deco_list(st, if flags & STATIC != 0 { 0 } else { 1 })?
        };
        let inits = self.new_array(0);
        self.roots.push(inits);
        let kind_name = match kind {
            METHOD => "method",
            GETTER => "getter",
            SETTER => "setter",
            FIELD => "field",
            _ => "accessor",
        };
        for &dec in decs.iter().rev() {
            self.deco_callable(dec, "Decorator must be a function")?;
            let rec = self.deco_rec(extras);
            let ctx = self.deco_context(kind_name, name, flags, meta, rec, Some(key))?;
            let v = match kind {
                METHOD | GETTER | SETTER => get,
                FIELD => Value::UNDEFINED,
                _ => {
                    let o = self.new_plain();
                    self.roots.push(o);
                    self.put_str(o, "get", get, DEFAULT);
                    self.put_str(o, "set", set, DEFAULT);
                    o
                }
            };
            let r = self.call(dec, Value::UNDEFINED, &[v, ctx])?;
            self.array_set(rec, 1, Value::TRUE);
            if r == Value::UNDEFINED {
                continue;
            }
            self.roots.push(r);
            match kind {
                METHOD | GETTER | SETTER => {
                    self.deco_callable(r, "Decorator must return a function or undefined")?;
                    get = r;
                }
                FIELD => {
                    self.deco_callable(r, "Field decorator must return a function or undefined")?;
                    self.array_push(inits, r);
                }
                _ => {
                    if !self.heap_is_object(r) {
                        return Err(self.type_error("Accessor decorator must return an object or undefined"));
                    }
                    for (i, n) in ["get", "set", "init"].into_iter().enumerate() {
                        let k = self.intern_str(n);
                        let f = self.get(r, k, r)?;
                        if f == Value::UNDEFINED {
                            continue;
                        }
                        self.roots.push(f);
                        self.deco_callable(f, "Accessor decorator result must be functions")?;
                        match i {
                            0 => get = f,
                            1 => set = f,
                            _ => self.array_push(inits, f),
                        }
                    }
                }
            }
        }
        let desc = |d: Desc| Desc { enumerable: Some(false), configurable: Some(true), ..d };
        match kind {
            METHOD => {
                let d = Desc { value: Some(get), writable: Some(!private), ..Desc::default() };
                self.define_own(target, key, desc(d))?;
            }
            GETTER => {
                self.define_own(target, key, desc(Desc { get: Some(get), ..Desc::default() }))?;
            }
            SETTER => {
                self.define_own(target, key, desc(Desc { set: Some(get), ..Desc::default() }))?;
            }
            _ => {
                if kind == ACCESSOR {
                    self.define_own(target, key, desc(Desc { get: Some(get), set: Some(set), ..Desc::default() }))?;
                }
                let n = self.array_length(inits);
                let init = if n == 0 {
                    orig
                } else {
                    let d = self.alloc_array(1 + n as usize);
                    self.roots.push(d);
                    self.array_set(d, 0, orig);
                    for i in 0..n {
                        let f = self.get(inits, Value::smi(i as i32), inits)?;
                        self.array_set(d, 1 + i, f);
                    }
                    closure(self, "", 0, composed_init, d)
                };
                self.array_push(list, if kind == ACCESSOR { storage } else { key });
                self.array_push(list, init);
                self.array_push(list, Value::smi(0));
                if kind == FIELD {
                    for f in self.array_values(extras) {
                        self.array_push(list, Value::UNDEFINED);
                        self.array_push(list, f);
                        self.array_push(list, Value::smi(0));
                    }
                }
            }
        }
        Ok(Value::UNDEFINED)
    }

    /// インスタンスの extra initializer を、フィールドの列の先頭に置く。metadata を class に付ける
    fn deco_finish(&mut self, a: &[Value]) -> R<Value> {
        let (ctor, fields, st, meta) = (arg(a, 0), arg(a, 1), arg(a, 2), arg(a, 3));
        let all = self.new_array(0);
        self.roots.push(all);
        let pre = self.deco_list(st, 1)?;
        for f in self.array_values(pre) {
            self.array_push(all, Value::UNDEFINED);
            self.array_push(all, f);
            self.array_push(all, Value::smi(0));
        }
        for v in self.array_values(fields) {
            self.array_push(all, v);
        }
        self.set_fixed(ctor, 3, all);
        if meta != Value::UNDEFINED {
            let k = self.atoms.sym_metadata;
            self.define_own(ctor, k, Desc::data(meta, DEFAULT))?;
        }
        Ok(Value::UNDEFINED)
    }

    fn deco_class(&mut self, a: &[Value]) -> R<Value> {
        let (ctor, decs, meta, st, name) = (arg(a, 0), self.array_values(arg(a, 1)), arg(a, 2), arg(a, 3), arg(a, 4));
        let extras = self.deco_list(st, 2)?;
        let mut cur = ctor;
        for &dec in decs.iter().rev() {
            self.deco_callable(dec, "Decorator must be a function")?;
            let rec = self.deco_rec(extras);
            let ctx = self.deco_context("class", name, 0, meta, rec, None)?;
            let r = self.call(dec, Value::UNDEFINED, &[cur, ctx])?;
            self.array_set(rec, 1, Value::TRUE);
            if r == Value::UNDEFINED {
                continue;
            }
            self.roots.push(r);
            if !self.is_constructor(r) {
                return Err(self.type_error("Class decorator must return a constructor or undefined"));
            }
            cur = r;
        }
        Ok(cur)
    }

    /// 静的な extra initializer、静的フィールドと static ブロック、クラスの extra initializer
    fn deco_run(&mut self, a: &[Value]) -> R<Value> {
        let (orig, new, st, statics) = (arg(a, 0), arg(a, 1), arg(a, 2), arg(a, 3));
        let l = self.deco_list(st, 0)?;
        for f in self.array_values(l) {
            self.call(f, orig, &[])?;
        }
        self.run_field_list(statics, orig)?;
        let l = self.deco_list(st, 2)?;
        for f in self.array_values(l) {
            self.call(f, new, &[])?;
        }
        Ok(new)
    }
}

fn access_object(vm: &mut Vm, v: Value) -> R<Value> {
    if !vm.heap_is_object(v) {
        return Err(vm.type_error("Decorator access requires an object"));
    }
    Ok(v)
}

fn access_get(vm: &mut Vm, _this: Value, args: &[Value]) -> R<Value> {
    let r = data(vm);
    let o = access_object(vm, arg(args, 0))?;
    let key = vm.array_get(r, 0);
    if vm.array_get(r, 1).as_smi() == 1 {
        vm.private_get(o, key)
    } else {
        vm.get(o, key, o)
    }
}

fn access_set(vm: &mut Vm, _this: Value, args: &[Value]) -> R<Value> {
    let r = data(vm);
    let o = access_object(vm, arg(args, 0))?;
    let key = vm.array_get(r, 0);
    if vm.array_get(r, 1).as_smi() == 1 {
        vm.private_set(o, key, arg(args, 1), false)?;
    } else if !vm.set(o, key, arg(args, 1), o)? {
        return Err(vm.type_error("Cannot assign to read only property"));
    }
    Ok(Value::UNDEFINED)
}

fn access_has(vm: &mut Vm, _this: Value, args: &[Value]) -> R<Value> {
    let r = data(vm);
    let o = access_object(vm, arg(args, 0))?;
    let key = vm.array_get(r, 0);
    let b = if vm.array_get(r, 1).as_smi() == 1 { vm.private_has(o, key) } else { vm.has_property(o, key)? };
    Ok(Value::bool(b))
}

fn add_initializer(vm: &mut Vm, _this: Value, args: &[Value]) -> R<Value> {
    let r = data(vm);
    if vm.array_get(r, 1) == Value::TRUE {
        return Err(vm.type_error("addInitializer called after decoration finished"));
    }
    let f = arg(args, 0);
    if !vm.is_callable(f) {
        return Err(vm.type_error("addInitializer requires a function"));
    }
    let t = vm.array_get(r, 0);
    vm.array_push(t, f);
    Ok(Value::UNDEFINED)
}

fn accessor_get(vm: &mut Vm, this: Value, _args: &[Value]) -> R<Value> {
    let s = data(vm);
    vm.private_get(this, s)
}

fn accessor_set(vm: &mut Vm, this: Value, args: &[Value]) -> R<Value> {
    let s = data(vm);
    vm.private_set(this, s, arg(args, 0), false)?;
    Ok(Value::UNDEFINED)
}

/// フィールドの初期化関数に、デコレーターが返した関数を順に掛ける
fn composed_init(vm: &mut Vm, this: Value, _args: &[Value]) -> R<Value> {
    let d = data(vm);
    let n = vm.array_len(d);
    let orig = vm.array_get(d, 0);
    let mut v = if orig == Value::UNDEFINED { Value::UNDEFINED } else { vm.call(orig, this, &[])? };
    for i in 1..n {
        let f = vm.array_get(d, i);
        v = vm.call(f, this, &[v])?;
    }
    Ok(v)
}

