//! オブジェクトのプロパティ。形（shape.rs）、辞書モード、要素（添字のプロパティ）
//!
//! キーは intern 済みの文字列、Symbol、または添字（Smi）。添字は要素として持つ。
//! 要素は Value の Array（穴は HOLE）。疎になったら辞書にする。

use crate::heap::Kind;
use crate::shape::{self, ACCESSOR, CONFIGURABLE, DEFAULT, ENUMERABLE, NATIVE, ObjKind, WRITABLE};
use crate::value::Value;
use crate::vm::{GUARDS, Vm};
use alloc::vec::Vec;

pub type R<T> = Result<T, Value>;

#[derive(Clone, Copy, Debug, Default)]
pub struct Desc {
    pub value: Option<Value>,
    pub get: Option<Value>,
    pub set: Option<Value>,
    pub writable: Option<bool>,
    pub enumerable: Option<bool>,
    pub configurable: Option<bool>,
}

impl Desc {
    pub fn data(value: Value, attrs: u32) -> Desc {
        Desc {
            value: Some(value),
            writable: Some(attrs & WRITABLE != 0),
            enumerable: Some(attrs & ENUMERABLE != 0),
            configurable: Some(attrs & CONFIGURABLE != 0),
            ..Desc::default()
        }
    }
    pub fn is_accessor(&self) -> bool {
        self.get.is_some() || self.set.is_some()
    }
    pub fn is_data(&self) -> bool {
        self.value.is_some() || self.writable.is_some()
    }
    pub fn attrs(&self) -> u32 {
        let mut a = 0;
        if self.writable == Some(true) {
            a |= WRITABLE;
        }
        if self.enumerable == Some(true) {
            a |= ENUMERABLE;
        }
        if self.configurable == Some(true) {
            a |= CONFIGURABLE;
        }
        if self.is_accessor() {
            a |= ACCESSOR;
        }
        a
    }
}

/// 自分のプロパティの在りか
#[derive(Clone, Copy, Debug)]
pub enum Loc {
    /// オブジェクトの中のバイト位置
    Field(u32),
    /// 辞書の項目（値のバイト位置）
    Dict(Value, u32),
    /// 密な要素
    Element(u32),
    /// 計算するプロパティ（length など）
    Native,
}

// ---- 辞書 ----
// Array: [count][used][cap][hashcap][(key, value, attrs) × cap][index × hashcap]
// index は項目番号 + 1（0 は空、-1 は消した跡）

const D_COUNT: u32 = 0;
const D_USED: u32 = 1;
const D_CAP: u32 = 2;
const D_HASHCAP: u32 = 3;
const D_ENTRIES: u32 = 4;

impl Vm {
    // ---- 作る ----

    pub fn new_object(&mut self, shape: Value) -> Value {
        let size = shape::instance_size(&self.heap, shape);
        let o = self.alloc(size, shape.0);
        // 固定フィールドとスロットは undefined で埋める（props と elems は 0）
        let mut p = o.off() + 12;
        while p < o.off() + size as u32 {
            self.heap.wv(p, Value::UNDEFINED);
            p += 4;
        }
        o
    }

    pub fn new_plain(&mut self) -> Value {
        let s = self.intr.plain_shape;
        self.new_object(s)
    }

    pub fn new_plain_with(&mut self, proto: Value, inline: u32) -> Value {
        let s = self.root_shape(ObjKind::Plain, proto, inline);
        self.new_object(s)
    }

    pub fn new_array(&mut self, len: u32) -> Value {
        let s = self.intr.array_shape;
        let a = self.new_object(s);
        self.heap.wv(a.off() + 12, Value::smi(0));
        if len > 0 {
            let e = self.alloc_array(len as usize);
            for i in 0..len {
                self.array_set(e, i, Value::HOLE);
            }
            self.heap.wv(a.off() + 8, e);
            self.heap.wv(a.off() + 12, Value::smi(len as i32));
        }
        a
    }

    /// 中身つきの配列
    pub fn array_from(&mut self, items: &[Value]) -> Value {
        let a = self.new_array(0);
        if !items.is_empty() {
            let e = self.alloc_array(items.len());
            for (i, &v) in items.iter().enumerate() {
                self.array_set(e, i as u32, v);
            }
            self.heap.wv(a.off() + 8, e);
            self.heap.wv(a.off() + 12, Value::smi(items.len() as i32));
        }
        a
    }

    // ---- 読む ----

    #[inline]
    pub fn shape_of(&self, o: Value) -> Value {
        self.heap.rv(o.off())
    }
    #[inline]
    pub fn obj_kind(&self, o: Value) -> ObjKind {
        shape::obj_kind(&self.heap, self.shape_of(o))
    }
    #[inline]
    pub fn fixed(&self, o: Value, i: u32) -> Value {
        self.heap.rv(o.off() + shape::fixed_offset(i))
    }
    #[inline]
    pub fn set_fixed(&mut self, o: Value, i: u32, v: Value) {
        debug_assert!(i < shape::fixed(&self.heap, self.shape_of(o)));
        self.heap.wv(o.off() + shape::fixed_offset(i), v)
    }
    #[inline]
    pub(crate) fn props(&self, o: Value) -> Value {
        self.heap.rv(o.off() + 4)
    }
    #[inline]
    pub fn elems(&self, o: Value) -> Value {
        self.heap.rv(o.off() + 8)
    }
    #[inline]
    pub fn is_html_dda(&self, v: Value) -> bool {
        self.heap.is_object(v) && shape::flags(&self.heap, self.shape_of(v)) & shape::HTMLDDA != 0
    }
    pub fn is_callable(&self, v: Value) -> bool {
        self.heap.is_object(v) && shape::flags(&self.heap, self.shape_of(v)) & shape::CALLABLE != 0
    }
    pub fn is_constructor(&self, v: Value) -> bool {
        self.heap.is_object(v) && shape::flags(&self.heap, self.shape_of(v)) & shape::CONSTRUCTOR != 0
    }
    pub fn is_array(&self, v: Value) -> bool {
        self.heap.is_object(v) && self.obj_kind(v) == ObjKind::Array
    }
    /// 配列の length（Array のときだけ）
    #[inline]
    pub fn array_length(&self, a: Value) -> u32 {
        let l = self.fixed(a, 0);
        if l.is_smi() { l.as_smi() as u32 } else { self.num(l) as u32 }
    }
    pub fn elem_dict(&self, o: Value) -> bool {
        let e = self.elems(o);
        e.0 != 0 && self.heap.flags(e) & ELEM_DICT != 0
    }

    /// 自分のプロパティを探す
    pub fn find_own(&mut self, o: Value, key: Value) -> Option<(Loc, u32)> {
        if key.is_smi() {
            let i = key.as_smi() as u32;
            let e = self.elems(o);
            if e.0 == 0 {
                return None;
            }
            if self.heap.flags(e) & ELEM_DICT != 0 {
                return self.dict_find(e, key).map(|at| (Loc::Dict(e, e.off() + at + 4), self.dict_attrs(e, at)));
            }
            if i < self.array_len(e) && self.array_get(e, i) != Value::HOLE {
                if self.obj_kind(o) == ObjKind::Array && i >= self.array_length(o) {
                    return None;
                }
                return Some((Loc::Element(i), DEFAULT));
            }
            return None;
        }
        let s = self.shape_of(o);
        if shape::is_dict(&self.heap, s) {
            let d = self.props(o);
            // 配列の length は辞書にしても fixed の欄が本体
            if key == self.atoms.length && shape::obj_kind(&self.heap, s) == ObjKind::Array {
                return self.dict_find(d, key).map(|at| (Loc::Native, self.dict_attrs(d, at)));
            }
            return self.dict_find(d, key).map(|at| (Loc::Dict(d, d.off() + at + 4), self.dict_attrs(d, at)));
        }
        let (slot, attrs) = self.lookup_own(s, key)?;
        if attrs & NATIVE != 0 {
            return Some((Loc::Native, attrs));
        }
        Some((Loc::Field(self.slot_offset(o, s, slot)), attrs))
    }

    /// 辞書モードでない形 s が key を持つか。(スロット番号, 属性)。持たないことも覚える
    #[inline(always)]
    fn lookup_own(&mut self, s: Value, key: Value) -> Option<(u32, u32)> {
        let i = ((s.0 >> 3) ^ ((key.0 >> 3).wrapping_mul(0x9e37_79b1) >> 16)) as usize & (crate::vm::LOOKUP_CACHE - 1);
        let (cs, ck, found) = self.lookup_cache[i];
        if cs == s.0 && ck == key.0 {
            return found;
        }
        self.lookup_own_slow(s, key, i)
    }

    #[inline(never)]
    fn lookup_own_slow(&mut self, s: Value, key: Value, i: usize) -> Option<(u32, u32)> {
        if shape::wants_table(&mut self.heap, s) {
            let n = shape::table_len(&self.heap, s);
            let t = self.alloc_array(n as usize);
            shape::fill_table(&mut self.heap, s, t);
        }
        let found = shape::lookup(&self.heap, s, key);
        self.lookup_cache[i] = (s.0, key.0, found);
        found
    }

    /// スロット番号からバイト位置（props に入っているものも）
    pub fn slot_offset(&self, o: Value, s: Value, slot: u32) -> u32 {
        match shape::inline_offset(&self.heap, s, slot) {
            Some(off) => o.off() + off,
            None => self.props(o).off() + 8 + 4 * (slot - shape::inline_cap(&self.heap, s)),
        }
    }

    pub fn read_loc(&mut self, o: Value, key: Value, loc: Loc) -> Value {
        match loc {
            Loc::Field(off) | Loc::Dict(_, off) => self.heap.rv(off),
            Loc::Element(i) => self.array_get(self.elems(o), i),
            Loc::Native => self.native_prop(o, key),
        }
    }

    /// 計算するプロパティの値
    fn native_prop(&mut self, o: Value, key: Value) -> Value {
        if key == self.atoms.length {
            if self.obj_kind(o) == ObjKind::Array {
                return self.fixed(o, 0);
            }
            return Value::smi(self.function_length(o) as i32);
        }
        if key == self.atoms.name {
            return self.function_name(o);
        }
        if key == self.atoms.caller {
            return crate::builtins::function::legacy_caller(self, o);
        }
        if key == self.atoms.arguments {
            return Value::NULL;
        }
        Value::UNDEFINED
    }

    /// shape::EXOTIC の Host オブジェクトか
    #[inline]
    pub fn is_exotic_host(&self, o: Value) -> bool {
        self.obj_kind(o) == ObjKind::Host && shape::flags(&self.heap, self.shape_of(o)) & shape::EXOTIC != 0
    }

    /// 外に聞くキーか（添字、またはどこにもない名前）
    fn exotic_key(&mut self, o: Value, key: Value) -> R<bool> {
        if key.is_smi() {
            return Ok(true);
        }
        if self.is_symbol(key) {
            return Ok(false);
        }
        if self.host_caps(o) & crate::vm::HOST_NAMED_PROPERTIES_OBJECT != 0 {
            return self.npo_visible(o, key);
        }
        if self.find_own(o, key).is_some() {
            return Ok(false);
        }
        if self.host_caps(o) & crate::vm::HOST_OVERRIDE_BUILTINS != 0 {
            return Ok(true);
        }
        let p = shape::proto(&self.heap, self.shape_of(o));
        if p == Value::NULL || !p.is_ref() {
            return Ok(true);
        }
        Ok(!self.has_property(p, key)?)
    }

    /// named property visibility algorithm（グローバルオブジェクトから見て、named properties object より手前に同名がない）
    fn npo_visible(&mut self, o: Value, key: Value) -> R<bool> {
        let mut cur = self.npo_global(o);
        while cur != Value::NULL && cur.is_ref() {
            if self.obj_kind(cur) == ObjKind::Proxy {
                return Ok(false);
            }
            let skip = self.is_exotic_host(cur) && self.host_caps(cur) & crate::vm::HOST_NAMED_PROPERTIES_OBJECT != 0;
            if !skip && self.get_own_property(cur, key)?.is_some() {
                return Ok(false);
            }
            cur = self.get_prototype_of(cur)?;
        }
        Ok(true)
    }

    /// named properties object を [[Prototype]] の連鎖に持つグローバルオブジェクト。別の Realm から触られることもある
    fn npo_global(&self, o: Value) -> Value {
        let has = |g: Value| {
            let mut cur = g;
            while cur.is_ref() && cur != Value::NULL && self.obj_kind(cur) != ObjKind::Proxy {
                if cur == o {
                    return true;
                }
                cur = shape::proto(&self.heap, self.shape_of(cur));
            }
            false
        };
        if has(self.global) {
            return self.global;
        }
        (0..self.realms.len() as u32).map(|r| self.realm_global(r)).find(|&g| has(g)).unwrap_or(self.global)
    }

    fn host_caps(&mut self, o: Value) -> u16 {
        match self.host_hooks {
            Some(h) => (h.caps)(self, o),
            None => 0,
        }
    }

    /// 外が持つプロパティの属性（WebIDL の LegacyPlatformObjectGetOwnProperty）
    fn exotic_attrs(&mut self, o: Value, key: Value) -> u32 {
        use crate::vm::*;
        let c = self.host_caps(o);
        if c & HOST_NAMED_PROPERTIES_OBJECT != 0 {
            return WRITABLE | CONFIGURABLE | if c & HOST_UNENUMERABLE_NAMES != 0 { 0 } else { ENUMERABLE };
        }
        if key.is_smi() && c & HOST_INDEXED_GETTER != 0 {
            return ENUMERABLE | CONFIGURABLE | if c & HOST_INDEXED_SETTER != 0 { WRITABLE } else { 0 };
        }
        if c & HOST_NAMED_GETTER == 0 {
            return WRITABLE | ENUMERABLE | CONFIGURABLE;
        }
        CONFIGURABLE
            | if c & HOST_UNENUMERABLE_NAMES != 0 { 0 } else { ENUMERABLE }
            | if c & HOST_NAMED_SETTER != 0 { WRITABLE } else { 0 }
    }

    /// 外が [[Set]]/[[DefineOwnProperty]] を断るキーか（setter のない添字、setter のない既存の名前）
    fn exotic_readonly(&mut self, o: Value, key: Value) -> R<bool> {
        use crate::vm::*;
        let c = self.host_caps(o);
        if key.is_smi() && c & HOST_INDEXED_GETTER != 0 {
            return Ok(c & HOST_INDEXED_SETTER == 0);
        }
        if c & HOST_NAMED_GETTER != 0 && c & HOST_NAMED_SETTER == 0 && !self.is_symbol(key) && self.exotic_key(o, key)? {
            return Ok(self.exotic_get(o, key)?.is_some());
        }
        Ok(false)
    }

    /// WebIDL の [[DefineOwnProperty]]。外が決めたら Some
    fn exotic_define(&mut self, o: Value, key: Value, desc: &Desc) -> R<Option<bool>> {
        use crate::vm::*;
        let Some(h) = self.host_hooks else { return Ok(None) };
        let c = self.host_caps(o);
        if c & HOST_NAMED_PROPERTIES_OBJECT != 0 {
            return Ok(Some(false));
        }
        if key.is_smi() && c & HOST_INDEXED_GETTER != 0 {
            if c & HOST_INDEXED_SETTER == 0 || desc.is_accessor() {
                return Ok(Some(false));
            }
            let v = desc.value.unwrap_or(Value::UNDEFINED);
            return Ok(Some((h.set)(self, o, key, v)?));
        }
        if self.is_symbol(key) || !self.exotic_key(o, key)? {
            return Ok(None);
        }
        let named_setter = c & HOST_NAMED_SETTER != 0;
        if c & HOST_NAMED_GETTER != 0 && !named_setter && self.exotic_get(o, key)?.is_some() {
            return Ok(Some(false));
        }
        if named_setter {
            if desc.is_accessor() {
                return Ok(Some(false));
            }
            let v = desc.value.unwrap_or(Value::UNDEFINED);
            if (h.set)(self, o, key, v)? {
                return Ok(Some(true));
            }
        }
        Ok(None)
    }

    fn exotic_get(&mut self, o: Value, key: Value) -> R<Option<Value>> {
        let Some(h) = self.host_hooks else { return Ok(None) };
        if !self.exotic_key(o, key)? {
            return Ok(None);
        }
        (h.get)(self, o, key)
    }

    /// [[GetOwnProperty]]
    pub fn get_own_property(&mut self, o: Value, key: Value) -> R<Option<Desc>> {
        match self.obj_kind(o) {
            ObjKind::Host if self.is_exotic_host(o) => {
                if key.is_smi() || self.host_caps(o) & crate::vm::HOST_PROTO_NAMES == 0 {
                    if let Some(v) = self.exotic_get(o, key)? {
                        let attrs = self.exotic_attrs(o, key);
                        return Ok(Some(Desc::data(v, attrs)));
                    }
                }
            }
            ObjKind::Proxy => return crate::builtins::proxy::get_own_property(self, o, key),
            ObjKind::Primitive => {
                if let Some(d) = self.string_wrapper_own(o, key) {
                    return Ok(Some(d));
                }
            }
            ObjKind::TypedArray if self.is_ta_key(key) => {
                return Ok(crate::builtins::typed::get_own(self, o, key));
            }
            _ => {}
        }
        let Some((loc, attrs)) = self.find_own(o, key) else { return Ok(None) };
        let v = self.read_loc(o, key, loc);
        if attrs & ACCESSOR != 0 {
            let get = self.heap.rv(v.off() + 4);
            let set = self.heap.rv(v.off() + 8);
            return Ok(Some(Desc {
                get: Some(get),
                set: Some(set),
                enumerable: Some(attrs & ENUMERABLE != 0),
                configurable: Some(attrs & CONFIGURABLE != 0),
                ..Desc::default()
            }));
        }
        let v = self.lazy_value(o, key, v);
        Ok(Some(Desc::data(v, attrs)))
    }

    /// 自分のプロパティ key が列挙できれば、その値（Object.assign や ... で写すもの）
    pub fn enumerable_value(&mut self, o: Value, key: Value) -> R<Option<Value>> {
        if matches!(self.obj_kind(o), ObjKind::Plain | ObjKind::Array) {
            match self.find_own(o, key) {
                Some((_, attrs)) if attrs & ENUMERABLE == 0 => return Ok(None),
                Some((loc, attrs)) if attrs & ACCESSOR == 0 => return Ok(Some(self.read_loc(o, key, loc))),
                Some(_) => {}
                None => return Ok(None),
            }
        } else if self.get_own_property(o, key)?.is_none_or(|d| d.enumerable != Some(true)) {
            return Ok(None);
        }
        self.get(o, key, o).map(Some)
    }

    /// 関数の prototype は初めて読まれたときに作る（HOLE が目印）
    fn lazy_value(&mut self, o: Value, key: Value, v: Value) -> Value {
        if v == Value::HOLE && key == self.atoms.prototype {
            return crate::builtins::function::materialize_prototype(self, o);
        }
        v
    }

    pub fn get_prototype_of(&mut self, o: Value) -> R<Value> {
        if self.obj_kind(o) == ObjKind::Proxy {
            return crate::builtins::proxy::get_prototype_of(self, o);
        }
        Ok(shape::proto(&self.heap, self.shape_of(o)))
    }

    /// [[Get]]
    pub fn get(&mut self, o: Value, key: Value, receiver: Value) -> R<Value> {
        let mut cur = o;
        loop {
            match self.obj_kind(cur) {
                ObjKind::Proxy => return crate::builtins::proxy::get(self, cur, key, receiver),
                ObjKind::Primitive | ObjKind::TypedArray => {
                    if self.obj_kind(cur) == ObjKind::TypedArray && self.is_ta_key(key) {
                        return Ok(crate::builtins::typed::get_own(self, cur, key).and_then(|d| d.value).unwrap_or(Value::UNDEFINED));
                    }
                    if let Some(d) = self.get_own_property(cur, key)? {
                        if d.is_accessor() {
                            let getter = d.get.unwrap_or(Value::UNDEFINED);
                            if getter == Value::UNDEFINED {
                                return Ok(Value::UNDEFINED);
                            }
                            return self.call(getter, receiver, &[]);
                        }
                        return Ok(d.value.unwrap_or(Value::UNDEFINED));
                    }
                }
                ObjKind::Host if self.is_exotic_host(cur) => {
                    if let Some(v) = self.exotic_get(cur, key)? {
                        return Ok(v);
                    }
                    if let Some((loc, attrs)) = self.find_own(cur, key) {
                        let v = self.read_loc(cur, key, loc);
                        if attrs & ACCESSOR != 0 {
                            let getter = self.heap.rv(v.off() + 4);
                            if getter == Value::UNDEFINED {
                                return Ok(Value::UNDEFINED);
                            }
                            return self.call(getter, receiver, &[]);
                        }
                        return Ok(self.lazy_value(cur, key, v));
                    }
                }
                _ => {
                    if let Some((loc, attrs)) = self.find_own(cur, key) {
                        let v = self.read_loc(cur, key, loc);
                        if attrs & ACCESSOR != 0 {
                            let getter = self.heap.rv(v.off() + 4);
                            if getter == Value::UNDEFINED {
                                return Ok(Value::UNDEFINED);
                            }
                            return self.call(getter, receiver, &[]);
                        }
                        return Ok(self.lazy_value(cur, key, v));
                    }
                }
            }
            cur = shape::proto(&self.heap, self.shape_of(cur));
            if cur == Value::NULL || !cur.is_ref() {
                return Ok(Value::UNDEFINED);
            }
        }
    }

    /// 値がオブジェクトでなくても読める版（プリミティブはプロトタイプから）
    pub fn get_v(&mut self, v: Value, key: Value) -> R<Value> {
        if self.heap_is_object(v) {
            return self.get(v, key, v);
        }
        if self.is_string(v) {
            if key == self.atoms.length {
                return Ok(Value::smi(self.str_len(v) as i32));
            }
            if key.is_smi() {
                let i = key.as_smi() as usize;
                if i < self.str_len(v) {
                    let c = self.chars(v).at(i);
                    return Ok(self.char_string(c));
                }
            }
        }
        let proto = self.proto_for_primitive(v)?;
        self.get(proto, key, v)
    }

    #[inline]
    pub fn heap_is_object(&self, v: Value) -> bool {
        self.heap.is_object(v)
    }

    pub fn proto_for_primitive(&mut self, v: Value) -> R<Value> {
        if v.is_nullish() {
            let msg = alloc::format!("Cannot read properties of {}", if v == Value::NULL { "null" } else { "undefined" });
            return Err(self.type_error(&msg));
        }
        Ok(if self.is_number(v) {
            self.intr.number_proto
        } else if v == Value::TRUE || v == Value::FALSE {
            self.intr.boolean_proto
        } else {
            match self.heap.kind(v) {
                Kind::Str1 | Kind::Str2 | Kind::Cons => self.intr.string_proto,
                Kind::Symbol => self.intr.symbol_proto,
                Kind::BigInt => self.intr.bigint_proto,
                _ => self.intr.object_proto,
            }
        })
    }

    /// [[Set]]。厳密モードでの失敗は呼び出し側が TypeError にする
    #[inline]
    pub fn set(&mut self, o: Value, key: Value, v: Value, receiver: Value) -> R<bool> {
        self.set_with(o, key, v, receiver, MAX_FAST_PROPS)
    }

    /// set で、新しく作るときの名前つきのプロパティの上限（add_named）を決める
    pub(crate) fn set_with(&mut self, o: Value, key: Value, v: Value, receiver: Value, max: u32) -> R<bool> {
        let mut cur = o;
        loop {
            match self.obj_kind(cur) {
                ObjKind::Proxy => return crate::builtins::proxy::set(self, cur, key, v, receiver),
                ObjKind::TypedArray if self.is_ta_key(key) => {
                    match crate::builtins::typed::set_exotic(self, cur, key, v, cur == receiver)? {
                        Some(r) => return Ok(r),
                        None => break,
                    }
                }
                ObjKind::Host if self.is_exotic_host(cur) && (cur == receiver || key.is_smi()) => {
                    let c = self.host_caps(cur);
                    let idx = key.is_smi() && c & crate::vm::HOST_INDEXED_GETTER != 0;
                    if idx && c & crate::vm::HOST_INDEXED_SETTER == 0 {
                        // setter のない添字: あれば書き込めない、なければ作れない（WebIDL）
                        if cur == receiver || self.exotic_get(cur, key)?.is_some() {
                            return Ok(false);
                        }
                    } else if cur == receiver {
                        if !idx && self.exotic_readonly(cur, key)? {
                            return Ok(false);
                        }
                        if let Some(h) = self.host_hooks {
                            // 名前の setter はプロトタイプにある名前でも呼ぶ（WebIDL）
                            if !self.is_symbol(key) && (key.is_smi() || self.find_own(cur, key).is_none()) && (h.set)(self, cur, key, v)? {
                                return Ok(true);
                            }
                        }
                    }
                }
                ObjKind::Host if self.is_exotic_host(cur) && !self.is_symbol(key) => {
                    // 自分が受け手でない: 外が持つプロパティが書き込めなければ失敗（OrdinarySetWithOwnDescriptor）
                    if let Some(d) = self.get_own_property(cur, key)? {
                        if !d.is_accessor() && d.writable == Some(false) {
                            return Ok(false);
                        }
                    }
                }
                ObjKind::Primitive => {
                    if let Some(d) = self.string_wrapper_own(cur, key) {
                        let _ = d;
                        return Ok(false);
                    }
                }
                _ => {}
            }
            if let Some((loc, attrs)) = self.find_own(cur, key) {
                if attrs & ACCESSOR != 0 {
                    let acc = self.read_loc(cur, key, loc);
                    let setter = self.heap.rv(acc.off() + 8);
                    if setter == Value::UNDEFINED {
                        return Ok(false);
                    }
                    self.call(setter, receiver, &[v])?;
                    return Ok(true);
                }
                if attrs & WRITABLE == 0 {
                    return Ok(false);
                }
                if cur == receiver {
                    return self.write_own(cur, key, loc, v);
                }
                break;
            }
            let p = shape::proto(&self.heap, self.shape_of(cur));
            if p == Value::NULL {
                break;
            }
            cur = p;
        }
        // receiver に新しく作る（またはある値を書き換える）
        if !self.heap_is_object(receiver) {
            return Ok(false);
        }
        if receiver != o {
            if let Some(existing) = self.get_own_property(receiver, key)? {
                if existing.is_accessor() || existing.writable == Some(false) {
                    return Ok(false);
                }
                return self.define_own(receiver, key, Desc { value: Some(v), ..Desc::default() });
            }
        }
        self.add_property_with(receiver, key, v, DEFAULT, max)
    }

    /// 書き込める自分のデータプロパティに書く
    pub fn write_own(&mut self, o: Value, key: Value, loc: Loc, v: Value) -> R<bool> {
        match loc {
            Loc::Field(off) => self.heap.wv(off, v),
            Loc::Dict(_, off) => {
                self.heap.wv(off, v);
                if key.is_smi() && self.obj_kind(o) == ObjKind::Arguments {
                    self.args_to_param(o, key, v);
                }
            }
            Loc::Element(i) => {
                let e = self.elems(o);
                self.array_set(e, i, v);
                if self.obj_kind(o) == ObjKind::Arguments {
                    self.args_to_param(o, key, v);
                }
            }
            Loc::Native => {
                if key == self.atoms.length && self.obj_kind(o) == ObjKind::Array {
                    return self.set_array_length(o, v);
                }
                // 関数の length・name は書き込めない
                return Ok(false);
            }
        }
        Ok(true)
    }

    /// 新しいプロパティを足す（ないことは確かめてあること）
    #[inline]
    pub fn add_property(&mut self, o: Value, key: Value, v: Value, attrs: u32) -> R<bool> {
        self.add_property_with(o, key, v, attrs, MAX_FAST_PROPS)
    }

    pub(crate) fn add_property_with(&mut self, o: Value, key: Value, v: Value, attrs: u32, max: u32) -> R<bool> {
        let s = self.shape_of(o);
        if shape::flags(&self.heap, s) & shape::NOT_EXTENSIBLE != 0 {
            return Ok(false);
        }
        match self.obj_kind(o) {
            ObjKind::Proxy => {
                return crate::builtins::proxy::define_own(self, o, key, Desc::data(v, attrs));
            }
            ObjKind::TypedArray if key.is_smi() => return Ok(false),
            _ => {}
        }
        self.add_own(o, key, v, attrs, max)
    }

    /// 例外的なオブジェクトの処理を通さずに足す（私的な名前用。Proxy にもそのまま持たせる）
    pub fn add_property_raw(&mut self, o: Value, key: Value, v: Value, attrs: u32) -> R<bool> {
        self.add_own(o, key, v, attrs, MAX_FAST_PROPS)
    }

    fn add_own(&mut self, o: Value, key: Value, v: Value, attrs: u32, max: u32) -> R<bool> {
        let s = self.shape_of(o);
        if shape::flags(&self.heap, s) & shape::NOT_EXTENSIBLE != 0 {
            return Ok(false);
        }
        if key.is_smi() {
            // length が書き込めない配列は伸ばせない（ArrayDefineOwnProperty）
            if self.obj_kind(o) == ObjKind::Array && key.as_smi() as u32 >= self.array_length(o) {
                let length = self.atoms.length;
                if self.find_own(o, length).is_some_and(|(_, a)| a & WRITABLE == 0) {
                    return Ok(false);
                }
            }
            return self.add_element(o, key.as_smi() as u32, v, attrs);
        }
        if self.obj_kind(o) == ObjKind::Array {
            if let Some(i) = self.big_index(key) {
                // Smi に収まらない添字は名前つきのプロパティ。length を押し上げる
                let writable = self.find_own(o, self.atoms.length).is_none_or(|(_, a)| a & WRITABLE != 0);
                if i >= self.array_length(o) {
                    if !writable {
                        return Ok(false);
                    }
                    let r = self.add_named(o, key, v, attrs, max)?;
                    let len = self.number(i as f64 + 1.0);
                    self.set_fixed(o, 0, len);
                    return Ok(r);
                }
            }
        }
        self.add_named(o, key, v, attrs, max)
    }

    /// 名前つきのプロパティを足す。すでに max 個あれば辞書にする
    fn add_named(&mut self, o: Value, key: Value, v: Value, attrs: u32, max: u32) -> R<bool> {
        let s = self.shape_of(o);
        self.guard_attrs(key, attrs);
        if shape::is_dict(&self.heap, s) {
            let d = self.props(o);
            let d = self.dict_insert(d, key, v, attrs);
            self.heap.wv(o.off() + 4, d);
            return Ok(true);
        }
        if shape::count(&self.heap, s) >= max {
            self.to_dict(o);
            return self.add_named(o, key, v, attrs, max);
        }
        // 遷移の一覧は長いことがあるので、最近たどったものを覚える
        let at = ((s.0 >> 3) ^ ((key.0 >> 3).wrapping_mul(0x9e37_79b1) >> 16)) as usize & (crate::vm::NEXT_CACHE - 1);
        let known = self.next_cache[at];
        let child = if known.0 == s.0 && known.1 == key.0 && attrs == DEFAULT { Some(known.2) } else { shape::find_transition(&self.heap, s, key, attrs) };
        let child = match child {
            Some(c) => {
                // 同じ順に作り直すときも、途中の形に表を残さない
                shape::pass_table(&mut self.heap, s, c);
                c
            }
            None => self.new_transition(s, key, attrs),
        };
        if attrs == DEFAULT {
            self.next_cache[at] = (s.0, key.0, child);
        }
        let (_, slot) = shape::info(&self.heap, child);
        let cap = shape::inline_cap(&self.heap, s);
        if slot >= cap {
            // props を伸ばす
            let i = slot - cap;
            let p = self.props(o);
            let have = if p.0 == 0 { 0 } else { self.array_len(p) };
            if i >= have {
                let n = (have * 3 / 2).max(4).max(i + 1);
                let np = self.alloc_array(n as usize);
                for j in 0..have {
                    let x = self.array_get(self.props(o), j);
                    self.array_set(np, j, x);
                }
                for j in have..n {
                    self.array_set(np, j, Value::UNDEFINED);
                }
                self.heap.wv(o.off() + 4, np);
            }
        }
        self.heap.wv(o.off(), child);
        let off = self.slot_offset(o, child, slot);
        self.heap.wv(off, v);
        Ok(true)
    }

    #[inline]
    pub(crate) fn guard_of(&self, key: Value) -> usize {
        shape::hash_key(&self.heap, key) as usize & (GUARDS - 1)
    }

    /// key のプロパティを attrs で作る前に呼ぶ
    #[inline]
    fn guard_attrs(&mut self, key: Value, attrs: u32) {
        if attrs & (ACCESSOR | WRITABLE) != WRITABLE {
            let g = self.guard_of(key);
            self.guards[g] += 1;
        }
    }

    pub fn new_transition(&mut self, s: Value, key: Value, attrs: u32) -> Value {
        let slot = shape::count(&self.heap, s);
        let child = self.alloc_shape();
        shape::init_child(&mut self.heap, child, s, key, attrs, slot);
        shape::pass_table(&mut self.heap, s, child);
        let grown = shape::transitions_need(&self.heap, s).map(|n| self.alloc_array(n as usize));
        if shape::transitions(&self.heap, s).0 == 0 {
            self.shapes_with_transitions.push(s);
        }
        shape::add_transition(&mut self.heap, s, child, grown);
        child
    }

    /// 要素を足す。隙間が大きいか、穴ばかりになる添字は辞書にし、辞書が詰まってくれば並びに戻す
    fn add_element(&mut self, o: Value, i: u32, v: Value, attrs: u32) -> R<bool> {
        let is_array = self.obj_kind(o) == ObjKind::Array;
        let e = self.elems(o);
        let cap = if e.0 == 0 { 0 } else { self.array_len(e) };
        let dict = e.0 != 0 && self.heap.flags(e) & ELEM_DICT != 0;
        let n = (cap * 3 / 2).max(i + 1).max(4);
        if !dict && attrs == DEFAULT && (i < cap || (i < cap + MAX_GAP && (n <= MAX_UNCHECKED || self.filled(e, cap) * 6 > n))) {
            if i >= cap {
                let ne = self.alloc_array(n as usize);
                for j in 0..cap {
                    let x = self.array_get(self.elems(o), j);
                    self.array_set(ne, j, x);
                }
                for j in cap..n {
                    self.array_set(ne, j, Value::HOLE);
                }
                self.heap.wv(o.off() + 8, ne);
            }
            let e = self.elems(o);
            self.array_set(e, i, v);
        } else {
            if !dict {
                self.elements_to_dict(o);
            }
            let d = self.elems(o);
            let (_, used, dcap, _) = self.dict_meta(d);
            if used >= dcap && attrs == DEFAULT {
                self.elements_from_dict(o, i);
            }
            let d = self.elems(o);
            if self.heap.flags(d) & ELEM_DICT == 0 {
                self.array_set(d, i, v);
            } else {
                let d = self.dict_insert(d, Value::smi(i as i32), v, attrs);
                self.heap.set_flags(d, ELEM_DICT);
                self.heap.wv(o.off() + 8, d);
            }
        }
        if is_array && i >= self.array_length(o) {
            let len = self.number(i as f64 + 1.0);
            self.set_fixed(o, 0, len);
        }
        Ok(true)
    }

    /// 並び e の、穴でない要素の数
    fn filled(&self, e: Value, cap: u32) -> u32 {
        (0..cap).filter(|&i| self.array_get(e, i) != Value::HOLE).count() as u32
    }

    /// 辞書が詰まっていて、どの属性も既定なら並びに戻す。並びは添字 i まで入る大きさにする
    fn elements_from_dict(&mut self, o: Value, i: u32) {
        let d = self.elems(o);
        let (count, used, _, _) = self.dict_meta(d);
        let mut n = i + 1;
        for e in 0..used {
            let at = D_ENTRIES + 3 * e;
            let k = self.array_get(d, at);
            if k == Value::HOLE {
                continue;
            }
            if self.array_get(d, at + 2) != Value::smi(DEFAULT as i32) {
                return;
            }
            n = n.max(k.as_smi() as u32 + 1);
        }
        if n / 3 > count {
            return;
        }
        let ne = self.alloc_array(n as usize);
        for j in 0..n {
            self.array_set(ne, j, Value::HOLE);
        }
        for e in 0..used {
            let at = D_ENTRIES + 3 * e;
            let k = self.array_get(d, at);
            if k != Value::HOLE {
                let v = self.array_get(d, at + 1);
                self.array_set(ne, k.as_smi() as u32, v);
            }
        }
        self.heap.wv(o.off() + 8, ne);
    }

    fn elements_to_dict(&mut self, o: Value) {
        let e = self.elems(o);
        let mut d = self.dict_new(8);
        if e.0 != 0 {
            let n = self.array_len(e);
            for i in 0..n {
                let x = self.array_get(self.elems(o), i);
                if x != Value::HOLE {
                    d = self.dict_insert(d, Value::smi(i as i32), x, DEFAULT);
                }
            }
        }
        self.heap.set_flags(d, ELEM_DICT);
        self.heap.wv(o.off() + 8, d);
    }

    /// ArraySetLength の値の変換（ToUint32 と ToNumber の 2 回）
    fn array_new_length(&mut self, v: Value) -> R<u32> {
        let n = self.to_number(v)?;
        let len = crate::convert::f64_to_int32(n) as u32;
        let n2 = self.to_number(v)?;
        if len as f64 != n2 {
            return Err(self.range_error("Invalid array length"));
        }
        Ok(len)
    }

    fn set_array_length(&mut self, a: Value, v: Value) -> R<bool> {
        let len = self.array_new_length(v)?;
        let writable = self.find_own(a, self.atoms.length).is_none_or(|(_, at)| at & WRITABLE != 0);
        if !writable {
            return Ok(len == self.array_length(a));
        }
        self.truncate_array(a, len)
    }

    /// length を len にする。消せない要素があればその手前で止まって false
    fn truncate_array(&mut self, a: Value, len: u32) -> R<bool> {
        let old = self.array_length(a);
        let mut len = len;
        let mut ok = true;
        if len < old {
            if old > crate::value::SMI_MAX as u32 {
                // Smi に収まらない添字（名前つきのプロパティ）を大きいほうから消す
                let mut big: Vec<(u32, Value)> = Vec::new();
                let s = self.shape_of(a);
                let named: Vec<Value> = if shape::is_dict(&self.heap, s) {
                    self.dict_keys(self.props(a))
                } else {
                    let mut ks = Vec::new();
                    shape::keys_in_order(&self.heap, s, &mut ks);
                    ks.into_iter().map(|(k, _, _)| k).collect()
                };
                for k in named {
                    if let Some(i) = self.big_index(k) {
                        if i >= len {
                            big.push((i, k));
                        }
                    }
                }
                big.sort_unstable_by(|x, y| y.0.cmp(&x.0));
                for (i, k) in big {
                    if !self.delete(a, k)? {
                        len = i + 1;
                        ok = false;
                        break;
                    }
                }
            }
            let e = self.elems(a);
            if e.0 != 0 && ok {
                if self.heap.flags(e) & ELEM_DICT != 0 {
                    let keys = self.dict_keys(e);
                    // 消せない要素があれば、その手前（大きい添字の側）で止まる
                    for &k in keys.iter() {
                        let i = k.as_smi() as u32;
                        if i >= len && self.dict_get(e, k).is_some_and(|(_, at)| at & CONFIGURABLE == 0) {
                            len = len.max(i + 1);
                            ok = false;
                        }
                    }
                    for k in keys {
                        if k.is_smi() && k.as_smi() as u32 >= len {
                            self.dict_remove(e, k);
                        }
                    }
                } else {
                    let cap = self.array_len(e);
                    for i in len..cap.min(old) {
                        self.array_set(e, i, Value::HOLE);
                    }
                    if len == 0 {
                        self.heap.wv(a.off() + 8, Value(0));
                    }
                }
            }
        }
        let lv = self.number(len as f64);
        self.set_fixed(a, 0, lv);
        Ok(ok)
    }

    /// 辞書モードにする（形を自分専用にする）
    pub fn to_dict(&mut self, o: Value) {
        let s = self.shape_of(o);
        if shape::is_dict(&self.heap, s) {
            return;
        }
        let mut keys = Vec::new();
        shape::keys_in_order(&self.heap, s, &mut keys);
        let mut d = self.dict_new(keys.len() as u32 + 4);
        for (k, slot, attrs) in keys {
            let v = if attrs & NATIVE != 0 {
                self.native_prop(o, k)
            } else {
                let off = self.slot_offset(o, s, slot);
                self.heap.rv(off)
            };
            d = self.dict_insert(d, k, v, attrs & !NATIVE);
        }
        let ns = self.alloc_shape();
        let kind = shape::obj_kind(&self.heap, s);
        let proto = shape::proto(&self.heap, s);
        let flags = shape::flags(&self.heap, s) | shape::DICT;
        // インラインの大きさは元の形と同じ（オブジェクトの大きさが変わらないように）
        let inline = shape::inline_cap(&self.heap, s);
        let fixed = shape::fixed(&self.heap, s);
        shape::init_fixed(&mut self.heap, ns, kind, proto, fixed, inline, flags);
        self.heap.wv(o.off() + 4, d);
        self.heap.wv(o.off(), ns);
        // インラインのスロットは使わない
        for i in 0..inline {
            let off = o.off() + 12 + 4 * (fixed + i);
            self.heap.wv(off, Value::UNDEFINED);
        }
    }

    /// 根 s から keys を順に足した形
    fn replay(&mut self, mut s: Value, keys: &[(Value, u32, u32)]) -> Value {
        for &(key, _, attrs) in keys {
            s = match shape::find_transition(&self.heap, s, key, attrs) {
                Some(c) => {
                    shape::pass_table(&mut self.heap, s, c);
                    c
                }
                None => self.new_transition(s, key, attrs),
            };
        }
        s
    }

    /// 形をたどり直して、プロトタイプか属性の違う同じ並びの形にできるなら、その (根, プロパティ)。
    /// スロットの番号は変わらないので、値は動かさなくてよい
    fn replayable(&self, o: Value) -> Option<(Value, Vec<(Value, u32, u32)>)> {
        let s = self.shape_of(o);
        if !matches!(self.obj_kind(o), ObjKind::Plain | ObjKind::Function) || shape::is_dict(&self.heap, s) || shape::count(&self.heap, s) > MAX_REPLAY {
            return None;
        }
        let mut root = s;
        while shape::parent(&self.heap, root).0 != 0 {
            root = shape::parent(&self.heap, root);
        }
        let mut keys = Vec::new();
        shape::keys_in_order(&self.heap, s, &mut keys);
        Some((root, keys))
    }

    pub fn set_prototype_of(&mut self, o: Value, proto: Value) -> R<bool> {
        let before = shape::proto(&self.heap, self.shape_of(o));
        let done = self.set_prototype_of_new(o, proto)?;
        if shape::proto(&self.heap, self.shape_of(o)) != before {
            for g in &mut self.guards[..GUARDS] {
                *g += 1;
            }
        }
        Ok(done)
    }

    /// まだ何のプロトタイプにもなっていないオブジェクトの [[SetPrototypeOf]]
    pub(crate) fn set_prototype_of_new(&mut self, o: Value, proto: Value) -> R<bool> {
        if self.obj_kind(o) == ObjKind::Proxy {
            return crate::builtins::proxy::set_prototype_of(self, o, proto);
        }
        let s = self.shape_of(o);
        let cur = shape::proto(&self.heap, s);
        if cur == proto {
            return Ok(true);
        }
        if self.is_exotic_host(o) && self.host_caps(o) & crate::vm::HOST_NAMED_PROPERTIES_OBJECT != 0 {
            return Ok(false);
        }
        if shape::flags(&self.heap, s) & shape::NOT_EXTENSIBLE != 0 {
            return Ok(false);
        }
        // 循環しないか
        let mut p = proto;
        while p != Value::NULL {
            if p == o {
                return Ok(false);
            }
            if self.obj_kind(p) == ObjKind::Proxy {
                break;
            }
            p = shape::proto(&self.heap, self.shape_of(p));
        }
        if let Some((root, keys)) = self.replayable(o) {
            let (kind, fixed) = (self.obj_kind(o), shape::fixed(&self.heap, root));
            let inline = shape::inline_cap(&self.heap, root);
            let flags = shape::flags(&self.heap, root) & (shape::CALLABLE | shape::CONSTRUCTOR | shape::HTMLDDA);
            let root = if flags == 0 && fixed == kind.fixed() {
                self.root_shape(kind, proto, inline)
            } else {
                let r = self.alloc_shape();
                shape::init_fixed(&mut self.heap, r, kind, proto, fixed, inline, flags);
                r
            };
            let s = self.replay(root, &keys);
            self.heap.wv(o.off(), s);
        } else {
            self.to_dict(o);
            let s = self.shape_of(o);
            self.heap.wv(s.off() + 4, proto);
        }
        if proto != Value::NULL {
            self.mark_prototype(proto);
        }
        Ok(true)
    }

    /// プロトタイプとして使われるオブジェクトは辞書にしない（IC で形を見るため）ので印だけ
    pub fn mark_prototype(&mut self, o: Value) {
        let s = self.shape_of(o);
        let f = self.heap.flags(s);
        self.heap.set_flags(s, f | shape::PROTOTYPE);
    }

    pub fn prevent_extensions(&mut self, o: Value) -> R<bool> {
        if self.obj_kind(o) == ObjKind::Proxy {
            return crate::builtins::proxy::prevent_extensions(self, o);
        }
        if self.is_exotic_host(o) {
            use crate::vm::*;
            if self.host_caps(o) & (HOST_INDEXED_GETTER | HOST_NAMED_GETTER | HOST_NAMED_PROPERTIES_OBJECT) != 0 {
                return Ok(false);
            }
        }
        self.to_dict(o);
        let s = self.shape_of(o);
        let f = self.heap.flags(s);
        self.heap.set_flags(s, f | shape::NOT_EXTENSIBLE);
        if self.elems(o).0 != 0 && !self.elem_dict(o) {
            self.elements_to_dict(o);
        }
        Ok(true)
    }

    pub fn is_extensible(&mut self, o: Value) -> R<bool> {
        if self.obj_kind(o) == ObjKind::Proxy {
            return crate::builtins::proxy::is_extensible(self, o);
        }
        Ok(shape::flags(&self.heap, self.shape_of(o)) & shape::NOT_EXTENSIBLE == 0)
    }

    /// [[DefineOwnProperty]]（ValidateAndApplyPropertyDescriptor）
    pub fn define_own(&mut self, o: Value, key: Value, desc: Desc) -> R<bool> {
        match self.obj_kind(o) {
            ObjKind::Proxy => return crate::builtins::proxy::define_own(self, o, key, desc),
            ObjKind::Array if key == self.atoms.length => return self.define_array_length(o, desc),
            ObjKind::TypedArray if self.is_ta_key(key) => return crate::builtins::typed::define(self, o, key, desc),
            ObjKind::Host if self.is_exotic_host(o) => {
                if let Some(r) = self.exotic_define(o, key, &desc)? {
                    return Ok(r);
                }
            }
            ObjKind::Arguments if self.args_is_mapped(o, key) => return self.define_mapped_arguments(o, key, desc),
            _ => {}
        }
        self.define_own_ordinary(o, key, desc)
    }

    /// OrdinaryDefineOwnProperty
    pub fn define_own_ordinary(&mut self, o: Value, key: Value, desc: Desc) -> R<bool> {
        let current = self.get_own_property(o, key)?;
        let Some(cur) = current else {
            if !self.is_extensible(o)? {
                return Ok(false);
            }
            let attrs = desc.attrs();
            let v = if desc.is_accessor() {
                let (g, s) = (desc.get.unwrap_or(Value::UNDEFINED), desc.set.unwrap_or(Value::UNDEFINED));
                self.new_accessor(g, s)
            } else {
                desc.value.unwrap_or(Value::UNDEFINED)
            };
            if self.obj_kind(o) == ObjKind::Array && key.is_smi() {
                let len = self.array_length(o);
                let i = key.as_smi() as u32;
                let lw = self.find_own(o, self.atoms.length).map(|(_, a)| a & WRITABLE != 0).unwrap_or(true);
                if i >= len && !lw {
                    return Ok(false);
                }
            }
            return self.add_property(o, key, v, attrs);
        };
        // 変更できるか
        if cur.configurable == Some(false) {
            if desc.configurable == Some(true) {
                return Ok(false);
            }
            if desc.enumerable.is_some() && desc.enumerable != cur.enumerable {
                return Ok(false);
            }
            if desc.is_accessor() != cur.is_accessor() && (desc.is_accessor() || desc.is_data()) {
                return Ok(false);
            }
            if cur.is_accessor() {
                if desc.get.is_some_and(|g| Some(g) != cur.get) || desc.set.is_some_and(|s| Some(s) != cur.set) {
                    return Ok(false);
                }
            } else if cur.writable == Some(false) {
                if desc.writable == Some(true) {
                    return Ok(false);
                }
                if let Some(v) = desc.value {
                    if !self.same_value(v, cur.value.unwrap()) {
                        return Ok(false);
                    }
                }
            }
        }
        // 新しい属性
        let enumerable = desc.enumerable.or(cur.enumerable).unwrap_or(false);
        let configurable = desc.configurable.or(cur.configurable).unwrap_or(false);
        let mut attrs = 0;
        if enumerable {
            attrs |= ENUMERABLE;
        }
        if configurable {
            attrs |= CONFIGURABLE;
        }
        let to_accessor = desc.is_accessor() || (cur.is_accessor() && !desc.is_data());
        let value = if to_accessor {
            attrs |= ACCESSOR;
            let (g0, s0) = if cur.is_accessor() {
                (cur.get.unwrap(), cur.set.unwrap())
            } else {
                (Value::UNDEFINED, Value::UNDEFINED)
            };
            let g = desc.get.unwrap_or(g0);
            let s = desc.set.unwrap_or(s0);
            self.new_accessor(g, s)
        } else {
            let writable = desc.writable.or(if cur.is_accessor() { None } else { cur.writable }).unwrap_or(false);
            if writable {
                attrs |= WRITABLE;
            }
            desc.value.or(cur.value).unwrap_or(Value::UNDEFINED)
        };
        // String ラッパーの仮想プロパティ（非 configurable・非 writable）は検証を通れば変更なし
        let Some((loc, old_attrs)) = self.find_own(o, key) else { return Ok(true) };
        if old_attrs & !NATIVE == attrs && !to_accessor {
            if let Loc::Native = loc {
                if self.obj_kind(o) == ObjKind::Array {
                    return self.set_array_length(o, value);
                }
            } else {
                self.write_own(o, key, loc, value)?;
                return Ok(true);
            }
        }
        // 属性が変わる: 辞書にして書き換える
        if key.is_smi() {
            if !self.elem_dict(o) {
                self.elements_to_dict(o);
            }
            let d = self.elems(o);
            let d = self.dict_insert(d, key, value, attrs);
            self.heap.set_flags(d, ELEM_DICT);
            self.heap.wv(o.off() + 8, d);
        } else {
            self.guard_attrs(key, attrs);
            if let (Loc::Field(off), Some((_, mut keys))) = (loc, self.replayable(o)) {
                // 変わるのは key を足した形から後ろだけ
                let at = keys.iter().position(|k| k.0 == key).unwrap();
                keys[at].2 = attrs;
                let mut from = self.shape_of(o);
                for _ in at..keys.len() {
                    from = shape::parent(&self.heap, from);
                }
                let s = self.replay(from, &keys[at..]);
                self.heap.wv(o.off(), s);
                self.heap.wv(off, value);
                return Ok(true);
            }
            self.to_dict(o);
            let d = self.props(o);
            let d = self.dict_insert(d, key, value, attrs);
            self.heap.wv(o.off() + 4, d);
        }
        Ok(true)
    }

    fn define_array_length(&mut self, a: Value, desc: Desc) -> R<bool> {
        let new_len = match desc.value {
            Some(v) => Some(self.array_new_length(v)?),
            None => None,
        };
        let (_, attrs) = self.find_own(a, self.atoms.length).unwrap();
        if desc.is_accessor() || desc.configurable == Some(true) || desc.enumerable == Some(true) {
            return Ok(false);
        }
        let writable = attrs & WRITABLE != 0;
        if !writable && desc.writable == Some(true) {
            return Ok(false);
        }
        let mut ok = true;
        if let Some(n) = new_len {
            if !writable {
                return Ok(n == self.array_length(a));
            }
            ok = self.truncate_array(a, n)?;
        }
        if desc.writable == Some(false) && writable {
            // length を書き込めなくする: 形を変える
            self.to_dict(a);
            let d = self.props(a);
            let len = self.fixed(a, 0);
            let d = self.dict_insert(d, self.atoms.length, len, 0);
            self.heap.wv(a.off() + 4, d);
        }
        Ok(ok)
    }

    /// [[Delete]]
    pub fn delete(&mut self, o: Value, key: Value) -> R<bool> {
        if self.obj_kind(o) == ObjKind::Proxy {
            return crate::builtins::proxy::delete(self, o, key);
        }
        if self.is_exotic_host(o) {
            if self.host_caps(o) & crate::vm::HOST_NAMED_PROPERTIES_OBJECT != 0 {
                return Ok(false);
            }
            if let Some(h) = self.host_hooks {
                if self.exotic_key(o, key)? {
                    if let Some(r) = (h.delete)(self, o, key)? {
                        return Ok(r);
                    }
                    let c = self.host_caps(o);
                    if key.is_smi() && c & crate::vm::HOST_INDEXED_GETTER != 0 {
                        return Ok(self.exotic_get(o, key)?.is_none());
                    }
                    if c & crate::vm::HOST_NAMED_GETTER != 0 && c & crate::vm::HOST_NAMED_DELETER == 0 && !self.is_symbol(key) && self.exotic_get(o, key)?.is_some() {
                        return Ok(false);
                    }
                }
            }
        }
        if self.obj_kind(o) == ObjKind::Primitive {
            let p = self.fixed(o, 0);
            if self.is_string(p) && (key == self.atoms.length || (key.is_smi() && (key.as_smi() as u32) < self.str_len(p) as u32)) {
                return Ok(false);
            }
        }
        if self.obj_kind(o) == ObjKind::TypedArray && self.is_ta_key(key) {
            return Ok(crate::builtins::typed::get_own(self, o, key).is_none());
        }
        if self.obj_kind(o) == ObjKind::Primitive && self.string_wrapper_own(o, key).is_some() {
            return Ok(false);
        }
        let Some((loc, attrs)) = self.find_own(o, key) else { return Ok(true) };
        if attrs & CONFIGURABLE == 0 {
            return Ok(false);
        }
        if key.is_smi() && self.obj_kind(o) == ObjKind::Arguments {
            self.args_unmap(o, key);
        }
        match loc {
            Loc::Element(i) => {
                let e = self.elems(o);
                self.array_set(e, i, Value::HOLE);
            }
            Loc::Dict(d, _) => self.dict_remove(d, key),
            Loc::Field(_) | Loc::Native => {
                // 最後に足したものなら形を 1 つ戻す
                let s = self.shape_of(o);
                if shape::key(&self.heap, s) == key && matches!(loc, Loc::Field(_)) {
                    let p = shape::parent(&self.heap, s);
                    if let Loc::Field(off) = loc {
                        self.heap.wv(off, Value::UNDEFINED);
                    }
                    self.heap.wv(o.off(), p);
                } else {
                    self.to_dict(o);
                    let d = self.props(o);
                    self.dict_remove(d, key);
                }
            }
        }
        Ok(true)
    }

    /// [[OwnPropertyKeys]]: 添字（昇順）、文字列（足した順）、Symbol（足した順）。Array で返す
    pub fn own_keys(&mut self, o: Value) -> R<Value> {
        if self.obj_kind(o) == ObjKind::Proxy {
            return crate::builtins::proxy::own_keys(self, o);
        }
        let mut indices: Vec<u32> = Vec::new();
        let e = self.elems(o);
        if e.0 != 0 {
            if self.heap.flags(e) & ELEM_DICT != 0 {
                for k in self.dict_keys(e) {
                    indices.push(k.as_smi() as u32);
                }
                indices.sort_unstable();
            } else {
                let n = self.array_len(e);
                let limit = if self.obj_kind(o) == ObjKind::Array { self.array_length(o).min(n) } else { n };
                for i in 0..limit {
                    if self.array_get(e, i) != Value::HOLE {
                        indices.push(i);
                    }
                }
            }
        }
        match self.obj_kind(o) {
            ObjKind::Primitive => {
                let p = self.fixed(o, 0);
                if self.is_string(p) {
                    let n = self.str_len(p) as u32;
                    let mut all: Vec<u32> = (0..n).collect();
                    all.extend(indices.into_iter().filter(|&i| i >= n));
                    indices = all;
                }
            }
            ObjKind::TypedArray => {
                let n = crate::builtins::typed::length(self, o);
                indices = (0..n).collect();
            }
            _ => {}
        }
        let key_roots = self.roots.len();
        let mut host_named: Vec<Value> = Vec::new();
        if self.is_exotic_host(o) && self.host_caps(o) & crate::vm::HOST_NAMED_PROPERTIES_OBJECT == 0 {
            if let Some(h) = self.host_hooks {
                let mut ks = Vec::new();
                (h.keys)(self, o, &mut ks)?;
                // 名前の文字列は Vec にあるだけなので、この先の確保で回収されないように守る
                self.roots.extend(ks.iter().copied());
                for k in ks {
                    if k.is_smi() {
                        indices.push(k.as_smi() as u32);
                    } else {
                        host_named.push(k);
                    }
                }
                indices.sort_unstable();
                indices.dedup();
            }
        }
        let mut named: Vec<Value> = Vec::new();
        let s = self.shape_of(o);
        if shape::is_dict(&self.heap, s) {
            named = self.dict_keys(self.props(o));
        } else {
            let mut ks = Vec::new();
            shape::keys_in_order(&self.heap, s, &mut ks);
            named.extend(ks.into_iter().map(|(k, _, _)| k));
        }
        if self.obj_kind(o) == ObjKind::Primitive && self.is_string(self.fixed(o, 0)) {
            named.insert(0, self.atoms.length);
        }
        // Smi に収まらない添字は、添字の後ろに昇順で並べる
        let mut big: Vec<(u32, Value)> = Vec::new();
        named.retain(|&k| match self.big_index(k) {
            Some(i) => {
                big.push((i, k));
                false
            }
            None => true,
        });
        big.sort_unstable_by_key(|b| b.0);
        // 外が持つ名前は、自分の名前より前（同じ名前は自分のほうを残す）
        let mut interned: Vec<Value> = Vec::with_capacity(host_named.len());
        for k in host_named {
            let k = self.str_key(k);
            self.roots.push(k);
            if !named.contains(&k) && self.exotic_key(o, k)? {
                interned.push(k);
            }
        }
        let host_named = interned;
        let total = indices.len() + big.len() + host_named.len() + named.len();
        let out = self.alloc_array(total);
        self.roots.push(out);
        let mut n = 0;
        for i in indices {
            let k = self.index_key(i);
            self.array_set(out, n, k);
            n += 1;
        }
        for (_, k) in big {
            self.array_set(out, n, k);
            n += 1;
        }
        let (syms, strs): (Vec<Value>, Vec<Value>) = named.iter().partition(|k| self.is_symbol(**k));
        // Smi に収まらない配列添字（2^30 以上）は文字列キーで持っているので、添字の位置へ出す
        let mut big: Vec<(u32, Value)> = Vec::new();
        let mut strs = strs;
        if strs.iter().any(|&k| self.str_len(k) >= 10) {
            strs.retain(|&k| {
                if self.str_len(k) < 10 {
                    return true;
                }
                let c = self.chars(k);
                let n = c.len();
                if n > 10 || c.at(0) == b'0' as u16 {
                    return true;
                }
                let mut v: u64 = 0;
                for i in 0..n {
                    let d = c.at(i).wrapping_sub(b'0' as u16);
                    if d > 9 {
                        return true;
                    }
                    v = v * 10 + d as u64;
                }
                if v < u32::MAX as u64 {
                    big.push((v as u32, k));
                    return false;
                }
                true
            });
            big.sort_unstable();
        }
        for (_, k) in big {
            self.array_set(out, n, k);
            n += 1;
        }
        for k in host_named.into_iter().chain(strs).chain(syms) {
            self.array_set(out, n, k);
            n += 1;
        }
        self.roots.truncate(key_roots);
        Ok(out)
    }

    /// 添字のキー（Smi に収まらなければ文字列）
    pub fn index_key(&mut self, i: u32) -> Value {
        if i <= crate::value::SMI_MAX as u32 {
            Value::smi(i as i32)
        } else {
            let s = alloc::format!("{}", i);
            self.intern_str(&s)
        }
    }

    pub fn is_symbol(&self, v: Value) -> bool {
        v.is_ref() && self.heap.kind(v) == Kind::Symbol
    }

    /// キーを文字列にする（添字の Smi も）
    pub fn key_to_string(&mut self, key: Value) -> Value {
        if key.is_smi() {
            let s = alloc::format!("{}", key.as_smi());
            return self.intern_str(&s);
        }
        key
    }

    /// HasProperty
    pub fn has_property(&mut self, o: Value, key: Value) -> R<bool> {
        let mut cur = o;
        loop {
            if self.obj_kind(cur) == ObjKind::Proxy {
                return crate::builtins::proxy::has(self, cur, key);
            }
            if self.get_own_property(cur, key)?.is_some() {
                return Ok(true);
            }
            if self.obj_kind(cur) == ObjKind::TypedArray && self.is_ta_key(key) {
                return Ok(false);
            }
            if self.is_exotic_host(cur) && self.host_caps(cur) & crate::vm::HOST_PROTO_NAMES != 0 && !key.is_smi() && self.exotic_get(cur, key)?.is_some() {
                return Ok(true);
            }
            cur = shape::proto(&self.heap, self.shape_of(cur));
            if cur == Value::NULL || !cur.is_ref() {
                return Ok(false);
            }
        }
    }

    /// 組み込みの初期化用: ないと分かっているプロパティを足す
    pub fn put(&mut self, o: Value, key: Value, v: Value, attrs: u32) {
        let _ = self.add_property(o, key, v, attrs);
    }

    pub fn put_str(&mut self, o: Value, name: &str, v: Value, attrs: u32) {
        let k = self.intern_str(name);
        self.put(o, k, v, attrs);
    }

    fn string_wrapper_own(&mut self, o: Value, key: Value) -> Option<Desc> {
        let p = self.fixed(o, 0);
        if !self.is_string(p) {
            return None;
        }
        if key == self.atoms.length {
            return Some(Desc::data(Value::smi(self.str_len(p) as i32), 0));
        }
        if key.is_smi() && (key.as_smi() as usize) < self.str_len(p) {
            let c = self.chars(p).at(key.as_smi() as usize);
            let s = self.char_string(c);
            return Some(Desc::data(s, ENUMERABLE));
        }
        None
    }

    #[inline]
    pub fn is_ta_key(&mut self, key: Value) -> bool {
        key.is_smi() || self.is_canonical_numeric(key)
    }

    /// CanonicalNumericIndexString（TypedArray 用）
    pub fn is_canonical_numeric(&mut self, key: Value) -> bool {
        if !self.is_string(key) {
            return false;
        }
        let c = self.chars(key);
        // 数の形の文字列は 数字・'-'・Infinity・NaN で始まる
        match c.len() {
            0 => return false,
            _ => {
                let f = c.at(0);
                if !(f.wrapping_sub(b'0' as u16) < 10 || f == b'-' as u16 || f == b'I' as u16 || f == b'N' as u16) {
                    return false;
                }
            }
        }
        let n = crate::string::string_to_number(&c);
        if c.len() == 2 && c.at(0) == b'-' as u16 && c.at(1) == b'0' as u16 {
            return true;
        }
        let mut s = alloc::string::String::new();
        crate::string::number_to_string(n, &mut s);
        self.str_eq_ascii(key, &s)
    }

    // ---- 辞書の実装 ----

    pub fn dict_new(&mut self, cap: u32) -> Value {
        let cap = cap.max(4);
        let hashcap = (cap * 2).next_power_of_two();
        let d = self.alloc_array((D_ENTRIES + 3 * cap + hashcap) as usize);
        self.array_set(d, D_COUNT, Value::smi(0));
        self.array_set(d, D_USED, Value::smi(0));
        self.array_set(d, D_CAP, Value::smi(cap as i32));
        self.array_set(d, D_HASHCAP, Value::smi(hashcap as i32));
        d
    }

    fn dict_meta(&self, d: Value) -> (u32, u32, u32, u32) {
        (
            self.array_get(d, D_COUNT).as_smi() as u32,
            self.array_get(d, D_USED).as_smi() as u32,
            self.array_get(d, D_CAP).as_smi() as u32,
            self.array_get(d, D_HASHCAP).as_smi() as u32,
        )
    }

    /// 見つかればキーの位置（セルの先頭からのバイト数）。値は +4、属性は +8
    fn dict_find(&self, d: Value, key: Value) -> Option<u32> {
        let (_, _, cap, hashcap) = self.dict_meta(d);
        let base = D_ENTRIES + 3 * cap;
        let mut i = shape::hash_key(&self.heap, key) & (hashcap - 1);
        loop {
            let e = self.array_get(d, base + i).as_smi();
            if e == 0 {
                return None;
            }
            if e > 0 {
                let at = D_ENTRIES + 3 * (e as u32 - 1);
                if self.array_get(d, at) == key {
                    return Some(8 + 4 * at);
                }
            }
            i = (i + 1) & (hashcap - 1);
        }
    }

    fn dict_attrs(&self, d: Value, at: u32) -> u32 {
        self.heap.rv(d.off() + at + 8).as_smi() as u32
    }

    pub fn dict_get(&self, d: Value, key: Value) -> Option<(Value, u32)> {
        self.dict_find(d, key).map(|at| (self.heap.rv(d.off() + at + 4), self.dict_attrs(d, at)))
    }

    /// 足すか書き換える。表が足りなければ作り直した新しい辞書を返す
    pub fn dict_insert(&mut self, d: Value, key: Value, v: Value, attrs: u32) -> Value {
        if let Some(at) = self.dict_find(d, key) {
            self.heap.wv(d.off() + at + 4, v);
            self.heap.wv(d.off() + at + 8, Value::smi(attrs as i32));
            return d;
        }
        let (count, used, cap, hashcap) = self.dict_meta(d);
        if used >= cap {
            let nd = self.dict_rebuild(d, (count + 1) * 2);
            return self.dict_insert(nd, key, v, attrs);
        }
        let at = D_ENTRIES + 3 * used;
        self.array_set(d, at, key);
        self.array_set(d, at + 1, v);
        self.array_set(d, at + 2, Value::smi(attrs as i32));
        let base = D_ENTRIES + 3 * cap;
        let mut i = shape::hash_key(&self.heap, key) & (hashcap - 1);
        while self.array_get(d, base + i).as_smi() > 0 {
            i = (i + 1) & (hashcap - 1);
        }
        self.array_set(d, base + i, Value::smi(used as i32 + 1));
        self.array_set(d, D_COUNT, Value::smi(count as i32 + 1));
        self.array_set(d, D_USED, Value::smi(used as i32 + 1));
        d
    }

    fn dict_rebuild(&mut self, d: Value, cap: u32) -> Value {
        let nd = self.dict_new(cap);
        let nd = {
            let mut nd = nd;
            let (_, used, _, _) = self.dict_meta(d);
            for e in 0..used {
                let at = D_ENTRIES + 3 * e;
                let k = self.array_get(d, at);
                if k != Value::HOLE {
                    let v = self.array_get(d, at + 1);
                    let a = self.array_get(d, at + 2).as_smi() as u32;
                    nd = self.dict_insert(nd, k, v, a);
                }
            }
            nd
        };
        let f = self.heap.flags(d);
        self.heap.set_flags(nd, f);
        nd
    }

    pub fn dict_remove(&mut self, d: Value, key: Value) {
        let (count, _, cap, hashcap) = self.dict_meta(d);
        let base = D_ENTRIES + 3 * cap;
        let mut i = shape::hash_key(&self.heap, key) & (hashcap - 1);
        loop {
            let e = self.array_get(d, base + i).as_smi();
            if e == 0 {
                return;
            }
            if e > 0 {
                let at = D_ENTRIES + 3 * (e as u32 - 1);
                if self.array_get(d, at) == key {
                    self.array_set(d, at, Value::HOLE);
                    self.array_set(d, at + 1, Value::UNDEFINED);
                    self.array_set(d, base + i, Value::smi(-1));
                    self.array_set(d, D_COUNT, Value::smi(count as i32 - 1));
                    return;
                }
            }
            i = (i + 1) & (hashcap - 1);
        }
    }

    pub fn dict_keys(&self, d: Value) -> Vec<Value> {
        let (_, used, _, _) = self.dict_meta(d);
        (0..used).map(|e| self.array_get(d, D_ENTRIES + 3 * e)).filter(|&k| k != Value::HOLE).collect()
    }
}

/// 要素が辞書になっている（Array のフラグ）
pub const ELEM_DICT: u32 = 2;

/// 並びの終わりから、これ以上離れた添字に書くと辞書にする
const MAX_GAP: u32 = 1024;
/// 並びの大きさがこれ以下なら、穴の割合を見ない
const MAX_UNCHECKED: u32 = 500;

/// これより多くのプロパティを足すと辞書にする
pub(crate) const MAX_FAST_PROPS: u32 = 128;
/// 属性やプロトタイプを変えるとき、辞書にせず形をたどり直すプロパティの数
const MAX_REPLAY: u32 = 64;
/// `o.x = v` と `{ x: v }` で足すときの上限。名前がコードにあるので、キーの種類は増え続けない
pub(crate) const MAX_NAMED_PROPS: u32 = 1020;
