//! 型の変換と、演算子の意味（仕様 7.1、7.2、13）

use crate::heap::Kind;
use crate::object::R;
use crate::shape::ObjKind;
use crate::string::{Chars, number_to_string, string_to_number};
use crate::value::Value;
use crate::vm::Vm;
use alloc::string::String;

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Hint {
    Default,
    Number,
    String,
}

impl Vm {
    pub fn to_boolean(&self, v: Value) -> bool {
        if v.is_smi() {
            return v.as_smi() != 0;
        }
        match v {
            Value::TRUE => true,
            Value::FALSE | Value::UNDEFINED | Value::NULL => false,
            _ => match self.heap.kind(v) {
                Kind::Number => {
                    let x = self.heap.rf64(v.off() + 8);
                    !(x == 0.0 || x.is_nan())
                }
                Kind::Str1 | Kind::Str2 | Kind::Cons => self.str_len(v) != 0,
                Kind::BigInt => !crate::builtins::bigint::is_zero(self, v),
                _ => !self.is_html_dda(v),
            },
        }
    }

    pub fn to_primitive(&mut self, v: Value, hint: Hint) -> R<Value> {
        if !self.heap_is_object(v) {
            return Ok(v);
        }
        let key = self.atoms.sym_to_primitive;
        let exotic = self.get(v, key, v)?;
        if !exotic.is_nullish() {
            if !self.is_callable(exotic) {
                return Err(self.type_error("Symbol.toPrimitive is not a function"));
            }
            let h = match hint {
                Hint::Default => self.atoms.default,
                Hint::Number => self.atoms.number,
                Hint::String => self.atoms.string,
            };
            let r = self.call(exotic, v, &[h])?;
            if self.heap_is_object(r) {
                return Err(self.type_error("Cannot convert object to primitive value"));
            }
            return Ok(r);
        }
        let order = if hint == Hint::String {
            [self.atoms.to_string, self.atoms.value_of]
        } else {
            [self.atoms.value_of, self.atoms.to_string]
        };
        for name in order {
            let f = self.get(v, name, v)?;
            if self.is_callable(f) {
                let r = self.call(f, v, &[])?;
                if !self.heap_is_object(r) {
                    return Ok(r);
                }
            }
        }
        Err(self.type_error("Cannot convert object to primitive value"))
    }

    pub fn to_number(&mut self, v: Value) -> R<f64> {
        if v.is_smi() {
            return Ok(v.as_smi() as f64);
        }
        Ok(match v {
            Value::UNDEFINED => f64::NAN,
            Value::NULL | Value::FALSE => 0.0,
            Value::TRUE => 1.0,
            _ => match self.heap.kind(v) {
                Kind::Number => self.heap.rf64(v.off() + 8),
                Kind::Str1 | Kind::Str2 | Kind::Cons => {
                    let c = self.chars(v);
                    string_to_number(&c)
                }
                Kind::Symbol => return Err(self.type_error("Cannot convert a Symbol value to a number")),
                Kind::BigInt => return Err(self.type_error("Cannot convert a BigInt value to a number")),
                _ => {
                    let p = self.to_primitive(v, Hint::Number)?;
                    return self.to_number(p);
                }
            },
        })
    }

    /// ToNumeric: 数か BigInt
    pub fn to_numeric(&mut self, v: Value) -> R<Value> {
        if v.is_smi() || self.heap.kind(v) == Kind::Number || self.heap.kind(v) == Kind::BigInt {
            return Ok(v);
        }
        let p = self.to_primitive(v, Hint::Number)?;
        if p.is_ref() && self.heap.kind(p) == Kind::BigInt {
            return Ok(p);
        }
        let n = self.to_number(p)?;
        Ok(self.number(n))
    }

    pub fn to_integer_or_infinity(&mut self, v: Value) -> R<f64> {
        if v.is_smi() {
            return Ok(v.as_smi() as f64);
        }
        let n = self.to_number(v)?;
        Ok(if n.is_nan() { 0.0 } else { libm::trunc(n) + 0.0 })
    }

    pub fn to_int32(&mut self, v: Value) -> R<i32> {
        if v.is_smi() {
            return Ok(v.as_smi());
        }
        let n = self.to_number(v)?;
        Ok(f64_to_int32(n))
    }

    pub fn to_uint32(&mut self, v: Value) -> R<u32> {
        Ok(self.to_int32(v)? as u32)
    }

    /// ToLength
    pub fn to_length(&mut self, v: Value) -> R<f64> {
        let n = self.to_integer_or_infinity(v)?;
        Ok(n.clamp(0.0, 9007199254740991.0))
    }

    /// ToIndex
    pub fn to_index(&mut self, v: Value) -> R<usize> {
        if v == Value::UNDEFINED {
            return Ok(0);
        }
        let n = self.to_integer_or_infinity(v)?;
        if !(0.0..=9007199254740991.0).contains(&n) {
            return Err(self.range_error("Invalid index"));
        }
        Ok(n as usize)
    }

    pub fn to_string(&mut self, v: Value) -> R<Value> {
        if v.is_smi() {
            let n = v.as_smi();
            if (0..10).contains(&n) {
                return Ok(self.char_string(b'0' as u16 + n as u16));
            }
            let s = alloc::format!("{}", n);
            return Ok(self.new_str(&s));
        }
        Ok(match v {
            Value::UNDEFINED => self.atoms.undefined,
            Value::NULL => self.atoms.null,
            Value::TRUE => self.atoms.true_,
            Value::FALSE => self.atoms.false_,
            _ => match self.heap.kind(v) {
                Kind::Str1 | Kind::Str2 | Kind::Cons => v,
                Kind::Number => {
                    let mut s = String::new();
                    number_to_string(self.heap.rf64(v.off() + 8), &mut s);
                    self.new_str(&s)
                }
                Kind::Symbol => return Err(self.type_error("Cannot convert a Symbol value to a string")),
                Kind::BigInt => crate::builtins::bigint::to_string(self, v, 10),
                _ => {
                    let p = self.to_primitive(v, Hint::String)?;
                    return self.to_string(p);
                }
            },
        })
    }

    /// Rust の文字列として（エラーメッセージなど）
    pub fn to_rust_string(&mut self, v: Value) -> R<String> {
        let s = self.to_string(v)?;
        Ok(self.to_rust(s))
    }

    /// エラーメッセージ用: 例外を出さずに短く表す
    pub fn describe(&mut self, v: Value) -> String {
        if self.heap_is_object(v) {
            if self.is_callable(v) {
                let n = self.function_name(v);
                let n = if self.is_string(n) { self.to_rust(n) } else { String::new() };
                return alloc::format!("function {}", n);
            }
            return String::from(if self.is_array(v) { "[object Array]" } else { "[object Object]" });
        }
        if self.is_symbol(v) {
            return String::from("Symbol()");
        }
        match self.to_string(v) {
            Ok(s) => {
                let r = self.to_rust(s);
                if self.is_string(v) { alloc::format!("\"{}\"", r) } else { r }
            }
            Err(_) => String::from("?"),
        }
    }

    pub fn to_object(&mut self, v: Value) -> R<Value> {
        if self.heap_is_object(v) {
            return Ok(v);
        }
        if v.is_nullish() {
            return Err(self.type_error("Cannot convert undefined or null to object"));
        }
        let proto = self.proto_for_primitive(v)?;
        let s = self.root_shape(ObjKind::Primitive, proto, 0);
        let o = self.new_object(s);
        self.set_fixed(o, 0, v);
        Ok(o)
    }

    /// ToPropertyKey: intern した文字列、Symbol、添字の Smi
    pub fn to_key(&mut self, v: Value) -> R<Value> {
        if v.is_smi() {
            if v.as_smi() >= 0 {
                return Ok(v);
            }
            let s = self.to_string(v)?;
            return Ok(self.intern(s));
        }
        match self.heap.kind(v) {
            Kind::Str1 | Kind::Str2 | Kind::Cons => Ok(self.str_key(v)),
            Kind::Symbol => Ok(v),
            Kind::Number => {
                let x = self.heap.rf64(v.off() + 8);
                if x >= 0.0 && x <= crate::value::SMI_MAX as f64 && x == libm::trunc(x) && !(x == 0.0 && x.is_sign_negative()) {
                    return Ok(Value::smi(x as i32));
                }
                let s = self.to_string(v)?;
                Ok(self.str_key(s))
            }
            Kind::Object => {
                let p = self.to_primitive(v, Hint::String)?;
                self.to_key(p)
            }
            _ => {
                let s = self.to_string(v)?;
                Ok(self.str_key(s))
            }
        }
    }

    /// 文字列をキーにする
    pub fn str_key(&mut self, s: Value) -> Value {
        let s = self.intern(s);
        match self.index_of_key(s) {
            Some(i) => Value::smi(i as i32),
            None => s,
        }
    }

    pub fn key_from_str(&mut self, name: &str) -> Value {
        let s = self.intern_str(name);
        self.str_key(s)
    }

    pub fn typeof_(&mut self, v: Value) -> Value {
        let a = &self.atoms;
        if v.is_smi() {
            return a.number;
        }
        match v {
            Value::UNDEFINED => a.undefined,
            Value::NULL => a.object,
            Value::TRUE | Value::FALSE => a.boolean,
            _ => match self.heap.kind(v) {
                Kind::Number => a.number,
                Kind::Str1 | Kind::Str2 | Kind::Cons => a.string,
                Kind::Symbol => a.symbol,
                Kind::BigInt => a.bigint,
                _ => {
                    if self.is_html_dda(v) {
                        self.atoms.undefined
                    } else if self.is_callable(v) {
                        self.atoms.function
                    } else {
                        self.atoms.object
                    }
                }
            },
        }
    }

    // ---- 比較 ----

    pub fn strict_eq(&mut self, a: Value, b: Value) -> bool {
        if a == b {
            // NaN だけは自分と等しくない
            return !(a.is_ref() && self.heap.kind(a) == Kind::Number && self.heap.rf64(a.off() + 8).is_nan());
        }
        if a.is_smi() && b.is_smi() {
            return false;
        }
        let (ka, kb) = (self.kind_of(a), self.kind_of(b));
        match (ka, kb) {
            (Kind::Number, Kind::Number) => self.num(a) == self.num(b),
            (Kind::Str1 | Kind::Str2 | Kind::Cons, Kind::Str1 | Kind::Str2 | Kind::Cons) => self.str_eq(a, b),
            (Kind::BigInt, Kind::BigInt) => crate::builtins::bigint::cmp(self, a, b) == core::cmp::Ordering::Equal,
            _ => false,
        }
    }

    /// Smi も Number として扱う種類
    #[inline]
    pub fn kind_of(&self, v: Value) -> Kind {
        if v.is_smi() { Kind::Number } else { self.heap.kind(v) }
    }

    pub fn same_value_zero(&mut self, a: Value, b: Value) -> bool {
        if self.kind_of(a) == Kind::Number && self.kind_of(b) == Kind::Number {
            let (x, y) = (self.num(a), self.num(b));
            return x == y || (x.is_nan() && y.is_nan());
        }
        self.strict_eq(a, b)
    }

    pub fn same_value(&mut self, a: Value, b: Value) -> bool {
        if self.kind_of(a) == Kind::Number && self.kind_of(b) == Kind::Number {
            let (x, y) = (self.num(a), self.num(b));
            return (x == y && x.is_sign_negative() == y.is_sign_negative()) || (x.is_nan() && y.is_nan());
        }
        self.strict_eq(a, b)
    }

    pub fn loose_eq(&mut self, a: Value, b: Value) -> R<bool> {
        if a.is_smi() && b.is_smi() {
            return Ok(a == b);
        }
        let (ka, kb) = (self.kind_of(a), self.kind_of(b));
        let is_str = |k: Kind| matches!(k, Kind::Str1 | Kind::Str2 | Kind::Cons);
        if ka == kb || (is_str(ka) && is_str(kb)) {
            if ka == Kind::Oddball {
                // undefined と null は互いに等しい
                return Ok(a == b || (a.is_nullish() && b.is_nullish()));
            }
            return Ok(self.strict_eq(a, b));
        }
        if a.is_nullish() && b.is_nullish() {
            return Ok(true);
        }
        if a.is_nullish() || b.is_nullish() {
            let o = if a.is_nullish() { b } else { a };
            return Ok(self.is_html_dda(o));
        }
        if ka == Kind::Number && is_str(kb) {
            let y = self.to_number(b)?;
            return Ok(self.num(a) == y);
        }
        if is_str(ka) && kb == Kind::Number {
            let x = self.to_number(a)?;
            return Ok(x == self.num(b));
        }
        if ka == Kind::BigInt && is_str(kb) {
            let Some(y) = crate::builtins::bigint::from_string(self, b) else { return Ok(false) };
            return Ok(crate::builtins::bigint::cmp(self, a, y) == core::cmp::Ordering::Equal);
        }
        if is_str(ka) && kb == Kind::BigInt {
            return self.loose_eq(b, a);
        }
        if a == Value::TRUE || a == Value::FALSE {
            let x = Value::smi((a == Value::TRUE) as i32);
            return self.loose_eq(x, b);
        }
        if b == Value::TRUE || b == Value::FALSE {
            let y = Value::smi((b == Value::TRUE) as i32);
            return self.loose_eq(a, y);
        }
        if ka == Kind::Object && kb != Kind::Object {
            let p = self.to_primitive(a, Hint::Default)?;
            return self.loose_eq(p, b);
        }
        if kb == Kind::Object && ka != Kind::Object {
            let p = self.to_primitive(b, Hint::Default)?;
            return self.loose_eq(a, p);
        }
        if (ka == Kind::BigInt && kb == Kind::Number) || (ka == Kind::Number && kb == Kind::BigInt) {
            let (big, n) = if ka == Kind::BigInt { (a, self.num(b)) } else { (b, self.num(a)) };
            return Ok(crate::builtins::bigint::cmp_f64(self, big, n) == Some(core::cmp::Ordering::Equal));
        }
        Ok(false)
    }

    /// 関係演算 a < b。None は undefined（NaN が絡む）
    pub fn less_than(&mut self, a: Value, b: Value, left_first: bool) -> R<Option<bool>> {
        if a.is_smi() && b.is_smi() {
            return Ok(Some(a.as_smi() < b.as_smi()));
        }
        let (pa, pb) = if left_first {
            let pa = self.to_primitive(a, Hint::Number)?;
            (pa, self.to_primitive(b, Hint::Number)?)
        } else {
            let pb = self.to_primitive(b, Hint::Number)?;
            (self.to_primitive(a, Hint::Number)?, pb)
        };
        if self.is_string(pa) && self.is_string(pb) {
            return Ok(Some(self.str_cmp(pa, pb) == core::cmp::Ordering::Less));
        }
        let (ka, kb) = (self.kind_of(pa), self.kind_of(pb));
        if ka == Kind::BigInt || kb == Kind::BigInt {
            return crate::builtins::bigint::less_than(self, pa, pb);
        }
        let x = self.to_number(pa)?;
        let y = self.to_number(pb)?;
        if x.is_nan() || y.is_nan() {
            return Ok(None);
        }
        Ok(Some(x < y))
    }

    /// a + b
    pub fn add(&mut self, a: Value, b: Value) -> R<Value> {
        if a.is_smi() && b.is_smi() {
            let r = a.as_smi() as i64 + b.as_smi() as i64;
            return Ok(Value::try_smi(r).unwrap_or_else(|| self.number(r as f64)));
        }
        let (ka, kb) = (self.kind_of(a), self.kind_of(b));
        if ka == Kind::Number && kb == Kind::Number {
            let r = self.num(a) + self.num(b);
            return Ok(self.number(r));
        }
        let is_str = |k: Kind| matches!(k, Kind::Str1 | Kind::Str2 | Kind::Cons);
        if is_str(ka) && is_str(kb) {
            return Ok(self.concat(a, b));
        }
        let pa = self.to_primitive(a, Hint::Default)?;
        let pb = self.to_primitive(b, Hint::Default)?;
        if self.is_string(pa) || self.is_string(pb) {
            let sa = self.to_string(pa)?;
            let sb = self.to_string(pb)?;
            return Ok(self.concat(sa, sb));
        }
        let na = self.to_numeric(pa)?;
        let nb = self.to_numeric(pb)?;
        self.arith(crate::bytecode::Op::Add, na, nb)
    }

    /// 数の演算（ToNumeric した後）
    pub fn arith(&mut self, op: crate::bytecode::Op, a: Value, b: Value) -> R<Value> {
        use crate::bytecode::Op;
        let (ka, kb) = (self.kind_of(a), self.kind_of(b));
        if ka == Kind::BigInt || kb == Kind::BigInt {
            if ka != kb {
                return Err(self.type_error("Cannot mix BigInt and other types, use explicit conversions"));
            }
            return crate::builtins::bigint::arith(self, op, a, b);
        }
        let (x, y) = (self.num(a), self.num(b));
        let r = match op {
            Op::Add => x + y,
            Op::Sub => x - y,
            Op::Mul => x * y,
            Op::Div => x / y,
            Op::Mod => {
                if y == 0.0 || x.is_infinite() || x.is_nan() || y.is_nan() {
                    f64::NAN
                } else if y.is_infinite() {
                    x
                } else {
                    libm::fmod(x, y)
                }
            }
            Op::Exp => js_pow(x, y),
            Op::BitAnd => (f64_to_int32(x) & f64_to_int32(y)) as f64,
            Op::BitOr => (f64_to_int32(x) | f64_to_int32(y)) as f64,
            Op::BitXor => (f64_to_int32(x) ^ f64_to_int32(y)) as f64,
            Op::Shl => (f64_to_int32(x).wrapping_shl(f64_to_int32(y) as u32 & 31)) as f64,
            Op::Shr => (f64_to_int32(x) >> (f64_to_int32(y) as u32 & 31)) as f64,
            Op::UShr => ((f64_to_int32(x) as u32) >> (f64_to_int32(y) as u32 & 31)) as f64,
            _ => unreachable!(),
        };
        Ok(self.number(r))
    }

    pub fn instance_of(&mut self, v: Value, target: Value) -> R<bool> {
        if !self.heap_is_object(target) {
            return Err(self.type_error("Right-hand side of 'instanceof' is not an object"));
        }
        let key = self.atoms.sym_has_instance;
        let h = self.get(target, key, target)?;
        if h == self.intr.has_instance_fn {
            return self.ordinary_has_instance(target, v);
        }
        if !h.is_nullish() {
            let r = self.call(h, target, &[v])?;
            return Ok(self.to_boolean(r));
        }
        if !self.is_callable(target) {
            return Err(self.type_error("Right-hand side of 'instanceof' is not callable"));
        }
        self.ordinary_has_instance(target, v)
    }

    pub fn ordinary_has_instance(&mut self, c: Value, v: Value) -> R<bool> {
        if !self.is_callable(c) {
            return Ok(false);
        }
        if self.obj_kind(c) == ObjKind::Bound {
            let t = self.fixed(c, 0);
            return self.instance_of(v, t);
        }
        if !self.heap_is_object(v) {
            return Ok(false);
        }
        let key = self.atoms.prototype;
        let p = self.get(c, key, c)?;
        if !self.heap_is_object(p) {
            return Err(self.type_error("Function has non-object prototype in instanceof check"));
        }
        let mut o = self.get_prototype_of(v)?;
        while o != Value::NULL {
            if o == p {
                return Ok(true);
            }
            o = self.get_prototype_of(o)?;
        }
        Ok(false)
    }

    pub fn chars_to_number(c: &Chars) -> f64 {
        string_to_number(c)
    }
}

pub fn f64_to_int32(n: f64) -> i32 {
    if n.is_nan() || n.is_infinite() {
        return 0;
    }
    if n.abs() < 2147483648.0 {
        return n as i32;
    }
    let t = libm::trunc(n);
    let m = libm::fmod(t, 4294967296.0);
    let m = if m < 0.0 { m + 4294967296.0 } else { m };
    m as u32 as i32
}

pub fn js_pow(x: f64, y: f64) -> f64 {
    if y.is_nan() {
        return f64::NAN;
    }
    if y == 0.0 {
        return 1.0;
    }
    if (x == 1.0 || x == -1.0) && y.is_infinite() {
        return f64::NAN;
    }
    libm::pow(x, y)
}
