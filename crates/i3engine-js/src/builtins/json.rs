//! JSON

use super::{arg, method};
use super::json_raw::NodeKind;
use super::json_raw::Node;
use crate::heap::Kind;
use crate::object::R;
use crate::shape::{self, ObjKind};
use crate::string::Chars;
use crate::value::Value;
use crate::vm::Vm;
use alloc::string::String;
use alloc::vec::Vec;

pub fn init(vm: &mut Vm) {
    let op = vm.intr.object_proto;
    let j = vm.new_plain_with(op, 4);
    let g = vm.global;
    vm.put_str(g, "JSON", j, shape::WRITABLE | shape::CONFIGURABLE);
    method(vm, j, "parse", 2, parse);
    method(vm, j, "stringify", 3, stringify);
    super::json_raw::init(vm, j);
    let tag = vm.atoms.sym_to_string_tag;
    let s = vm.new_str("JSON");
    vm.put(j, tag, s, shape::CONFIGURABLE);
}

const MAX_DEPTH: u32 = 1000;

fn stack_overflow(vm: &mut Vm) -> Value {
    vm.range_error("Maximum call stack size exceeded")
}

/// 列挙できる自分の文字列キー
fn enum_keys(vm: &mut Vm, o: Value) -> R<Vec<Value>> {
    let keys = vm.own_keys(o)?;
    let n = vm.roots.len();
    vm.roots.push(keys);
    let mut out = Vec::new();
    for i in 0..vm.array_len(keys) {
        let k = vm.array_get(keys, i);
        if vm.is_symbol(k) {
            continue;
        }
        match vm.get_own_property(o, k) {
            Ok(Some(d)) if d.enumerable == Some(true) => out.push(k),
            Ok(_) => {}
            Err(e) => {
                vm.roots.truncate(n);
                return Err(e);
            }
        }
    }
    vm.roots.truncate(n);
    Ok(out)
}

// ================= parse =================

trait Unit: Copy + PartialEq {
    fn u(self) -> u32;
    fn make(vm: &mut Vm, s: &[Self]) -> Value;
}
impl Unit for u8 {
    #[inline(always)]
    fn u(self) -> u32 {
        self as u32
    }
    fn make(vm: &mut Vm, s: &[u8]) -> Value {
        vm.new_latin1(s)
    }
}
impl Unit for u16 {
    #[inline(always)]
    fn u(self) -> u32 {
        self as u32
    }
    fn make(vm: &mut Vm, s: &[u16]) -> Value {
        vm.new_str16(s)
    }
}

const CACHE: usize = 256;

struct Parser<'a, T: Unit> {
    s: &'a [T],
    i: usize,
    depth: u32,
    cache: Vec<(u32, u32, u32, Value)>,
    /// cache のキーを GC から守る配列
    keys: Value,
}

fn lossy<T: Unit>(s: &[T]) -> String {
    char::decode_utf16(s.iter().map(|c| c.u() as u16)).map(|r| r.unwrap_or('\u{fffd}')).collect()
}

impl<'a, T: Unit> Parser<'a, T> {
    #[inline(always)]
    fn peek(&self) -> u32 {
        if self.i < self.s.len() { self.s[self.i].u() } else { u32::MAX }
    }

    #[inline(always)]
    fn ws(&mut self) {
        while self.i < self.s.len() {
            match self.s[self.i].u() {
                0x20 | 0x09 | 0x0a | 0x0d => self.i += 1,
                _ => break,
            }
        }
    }

    fn syntax(&self, vm: &mut Vm, msg: &str, pos: usize) -> Value {
        let mut line = 1;
        let mut last = 0;
        for (k, c) in self.s[..pos.min(self.s.len())].iter().enumerate() {
            if c.u() == 0x0a {
                line += 1;
                last = k + 1;
            }
        }
        let sep = if msg.ends_with("JSON") { "" } else { " in JSON" };
        let m = alloc::format!("{}{} at position {} (line {} column {})", msg, sep, pos, line, pos - last + 1);
        vm.syntax_error(&m)
    }

    fn unexpected(&self, vm: &mut Vm, pos: usize) -> Value {
        let n = self.s.len();
        if pos >= n {
            return vm.syntax_error("Unexpected end of JSON input");
        }
        let tok = lossy(&self.s[pos..pos + 1]);
        let m = if n >= 21 {
            let st = pos.saturating_sub(10);
            let en = (pos + 10).min(n);
            let ctx = lossy(&self.s[st..en]);
            match (st > 0, en < n) {
                (true, true) => alloc::format!("Unexpected token '{}', ...\"{}\"... is not valid JSON", tok, ctx),
                (true, false) => alloc::format!("Unexpected token '{}', ...\"{}\" is not valid JSON", tok, ctx),
                (false, true) => alloc::format!("Unexpected token '{}', \"{}\"... is not valid JSON", tok, ctx),
                (false, false) => alloc::format!("Unexpected token '{}', \"{}\" is not valid JSON", tok, ctx),
            }
        } else {
            alloc::format!("Unexpected token '{}', \"{}\" is not valid JSON", tok, lossy(self.s))
        };
        vm.syntax_error(&m)
    }

    fn value(&mut self, vm: &mut Vm) -> R<Value> {
        self.ws();
        match self.peek() {
            0x7b => self.object(vm),
            0x5b => self.array(vm),
            0x22 => self.string_value(vm),
            0x2d | 0x30..=0x39 => self.number(vm),
            0x74 => self.literal(vm, b"true", Value::TRUE),
            0x66 => self.literal(vm, b"false", Value::FALSE),
            0x6e => self.literal(vm, b"null", Value::NULL),
            _ => Err(self.unexpected(vm, self.i)),
        }
    }

    fn literal(&mut self, vm: &mut Vm, word: &[u8], v: Value) -> R<Value> {
        for (k, &b) in word.iter().enumerate() {
            if self.i + k >= self.s.len() || self.s[self.i + k].u() != b as u32 {
                return Err(self.unexpected(vm, self.i + k));
            }
        }
        self.i += word.len();
        Ok(v)
    }

    fn number(&mut self, vm: &mut Vm) -> R<Value> {
        let st = self.i;
        let mut neg = false;
        if self.peek() == 0x2d {
            neg = true;
            self.i += 1;
            if !(0x30..=0x39).contains(&self.peek()) {
                return Err(self.syntax(vm, "No number after minus sign", self.i));
            }
        }
        let int_start = self.i;
        if self.peek() == 0x30 {
            self.i += 1;
            if (0x30..=0x39).contains(&self.peek()) {
                return Err(self.unexpected(vm, self.i));
            }
        } else {
            while (0x30..=0x39).contains(&self.peek()) {
                self.i += 1;
            }
        }
        let int_end = self.i;
        let mut simple = true;
        if self.peek() == 0x2e {
            simple = false;
            self.i += 1;
            if !(0x30..=0x39).contains(&self.peek()) {
                return Err(self.syntax(vm, "Unterminated fractional number", self.i));
            }
            while (0x30..=0x39).contains(&self.peek()) {
                self.i += 1;
            }
        }
        if self.peek() == 0x65 || self.peek() == 0x45 {
            simple = false;
            self.i += 1;
            if self.peek() == 0x2b || self.peek() == 0x2d {
                self.i += 1;
            }
            if !(0x30..=0x39).contains(&self.peek()) {
                return Err(self.syntax(vm, "Exponent part is missing a number", self.i));
            }
            while (0x30..=0x39).contains(&self.peek()) {
                self.i += 1;
            }
        }
        if simple && int_end - int_start <= 9 {
            let mut v: i32 = 0;
            for k in int_start..int_end {
                v = v * 10 + (self.s[k].u() - 0x30) as i32;
            }
            if neg {
                if v == 0 {
                    return Ok(vm.number(-0.0));
                }
                v = -v;
            }
            return Ok(Value::smi(v));
        }
        // 日時や小数など短い数値はヒープを使わず、同じ f64 パーサーに渡す。
        let digits = &self.s[st..self.i];
        let mut buf = [0u8; 32];
        let owned;
        let bytes = if digits.len() <= buf.len() {
            for (slot, c) in buf.iter_mut().zip(digits) {
                *slot = c.u() as u8;
            }
            &buf[..digits.len()]
        } else {
            owned = digits.iter().map(|c| c.u() as u8).collect::<Vec<_>>();
            &owned[..]
        };
        let x = core::str::from_utf8(bytes).ok().and_then(|t| t.parse::<f64>().ok()).unwrap_or(f64::NAN);
        Ok(vm.number(x))
    }

    /// 開き引用符の次から。エスケープを含むときの続き。start は最初の文字の位置
    fn string_slow(&mut self, vm: &mut Vm, start: usize, upto: usize) -> R<Vec<u16>> {
        let mut out: Vec<u16> = self.s[start..upto].iter().map(|c| c.u() as u16).collect();
        self.i = upto;
        loop {
            let c = self.peek();
            if c == u32::MAX {
                return Err(self.syntax(vm, "Unterminated string", self.s.len()));
            }
            match c {
                0x22 => {
                    self.i += 1;
                    return Ok(out);
                }
                0x5c => {
                    self.i += 1;
                    let e = self.peek();
                    let r = match e {
                        0x22 => 0x22,
                        0x5c => 0x5c,
                        0x2f => 0x2f,
                        0x62 => 8,
                        0x66 => 12,
                        0x6e => 10,
                        0x72 => 13,
                        0x74 => 9,
                        0x75 => {
                            let mut v = 0u32;
                            for k in 1..=4 {
                                let d = if self.i + k < self.s.len() {
                                    char::from_u32(self.s[self.i + k].u()).and_then(|c| c.to_digit(16))
                                } else {
                                    None
                                };
                                match d {
                                    Some(d) => v = v * 16 + d,
                                    None => return Err(self.syntax(vm, "Bad Unicode escape", self.i + k.min(self.s.len() - self.i))),
                                }
                            }
                            self.i += 4;
                            v
                        }
                        u32::MAX => return Err(self.syntax(vm, "Unterminated string", self.s.len())),
                        _ => return Err(self.syntax(vm, "Bad escaped character", self.i)),
                    };
                    out.push(r as u16);
                    self.i += 1;
                }
                0..=0x1f => return Err(self.syntax(vm, "Bad control character in string literal", self.i)),
                _ => {
                    out.push(c as u16);
                    self.i += 1;
                }
            }
        }
    }

    /// 引用符の中を走査する。(start, end, エスケープがあるか)。i は閉じ引用符の次（エスケープなしのとき）
    fn scan_string(&mut self, vm: &mut Vm) -> R<(usize, usize, bool)> {
        self.i += 1;
        let start = self.i;
        let n = self.s.len();
        let mut i = start;
        while i < n {
            let c = self.s[i].u();
            if c == 0x22 {
                self.i = i + 1;
                return Ok((start, i, false));
            }
            if c == 0x5c {
                return Ok((start, i, true));
            }
            if c < 0x20 {
                return Err(self.syntax(vm, "Bad control character in string literal", i));
            }
            i += 1;
        }
        Err(self.syntax(vm, "Unterminated string", n))
    }

    fn string_value(&mut self, vm: &mut Vm) -> R<Value> {
        let (st, en, esc) = self.scan_string(vm)?;
        if !esc {
            return Ok(T::make(vm, &self.s[st..en]));
        }
        let u = self.string_slow(vm, st, en)?;
        Ok(vm.new_str16(&u))
    }

    fn key(&mut self, vm: &mut Vm) -> R<Value> {
        let (st, en, esc) = self.scan_string(vm)?;
        if esc {
            let u = self.string_slow(vm, st, en)?;
            let s = vm.new_str16(&u);
            return Ok(vm.str_key(s));
        }
        let sl = &self.s[st..en];
        let mut h: u32 = 0x811c_9dc5;
        for c in sl {
            h = (h ^ c.u()).wrapping_mul(0x0100_0193);
        }
        let slot = (h as usize) & (CACHE - 1);
        let e = self.cache[slot];
        if e.0 == h && e.2 as usize == sl.len() && e.3 .0 != 0 {
            let p = e.1 as usize;
            if &self.s[p..p + sl.len()] == sl {
                return Ok(e.3);
            }
        }
        let s = T::make(vm, sl);
        let k = vm.str_key(s);
        vm.array_set(self.keys, slot as u32, k);
        self.cache[slot] = (h, st as u32, sl.len() as u32, k);
        Ok(k)
    }

    fn object(&mut self, vm: &mut Vm) -> R<Value> {
        self.depth += 1;
        if self.depth > MAX_DEPTH {
            return Err(stack_overflow(vm));
        }
        self.i += 1;
        let o = vm.new_plain();
        self.ws();
        if self.peek() == 0x7d {
            self.i += 1;
            self.depth -= 1;
            return Ok(o);
        }
        let mut first = true;
        loop {
            self.ws();
            if self.peek() != 0x22 {
                let m = if first { "Expected property name or '}'" } else { "Expected double-quoted property name" };
                return Err(self.syntax(vm, m, self.i));
            }
            first = false;
            let k = self.key(vm)?;
            self.ws();
            if self.peek() != 0x3a {
                return Err(self.syntax(vm, "Expected ':' after property name", self.i));
            }
            self.i += 1;
            let v = self.value(vm)?;
            match vm.find_own(o, k) {
                Some((loc, _)) => {
                    vm.write_own(o, k, loc, v)?;
                }
                None => {
                    vm.add_property(o, k, v, shape::DEFAULT)?;
                }
            }
            self.ws();
            match self.peek() {
                0x2c => self.i += 1,
                0x7d => {
                    self.i += 1;
                    break;
                }
                _ => return Err(self.syntax(vm, "Expected ',' or '}' after property value", self.i)),
            }
        }
        self.depth -= 1;
        Ok(o)
    }

    fn array(&mut self, vm: &mut Vm) -> R<Value> {
        self.depth += 1;
        if self.depth > MAX_DEPTH {
            return Err(stack_overflow(vm));
        }
        self.i += 1;
        self.ws();
        if self.peek() == 0x5d {
            self.i += 1;
            self.depth -= 1;
            return Ok(vm.new_array(0));
        }
        let base = vm.roots.len();
        let r = self.array_items(vm, base);
        vm.roots.truncate(base);
        self.depth -= 1;
        r
    }

    fn array_items(&mut self, vm: &mut Vm, base: usize) -> R<Value> {
        loop {
            let v = self.value(vm)?;
            vm.roots.push(v);
            self.ws();
            match self.peek() {
                0x2c => self.i += 1,
                0x5d => {
                    self.i += 1;
                    break;
                }
                _ => return Err(self.syntax(vm, "Expected ',' or ']' after array element", self.i)),
            }
        }
        let n = vm.roots.len() - base;
        let a = vm.new_array(0);
        let e = vm.alloc_array(n);
        for k in 0..n {
            let v = vm.roots[base + k];
            vm.array_set(e, k as u32, v);
        }
        vm.heap.wv(a.off() + 8, e);
        vm.heap.wv(a.off() + 12, Value::smi(n as i32));
        Ok(a)
    }
}

fn run_parse<T: Unit>(vm: &mut Vm, s: &[T]) -> R<Value> {
    let key_mark = vm.roots.len();
    let keys = vm.alloc_array(CACHE);
    for k in 0..CACHE {
        vm.array_set(keys, k as u32, Value::UNDEFINED);
    }
    vm.roots.push(keys);
    let mut p = Parser { s, i: 0, depth: 0, cache: alloc::vec![(0, 0, 0, Value(0)); CACHE], keys };
    let r = (|| {
        let v = p.value(vm)?;
        vm.roots.push(v);
        p.ws();
        if p.i < s.len() {
            return Err(p.syntax(vm, "Unexpected non-whitespace character after JSON", p.i));
        }
        Ok(v)
    })();
    vm.roots.truncate(key_mark);
    r
}

/// テキストを JSON として解析する（reviver なし）
pub fn parse_text(vm: &mut Vm, text: Value) -> R<Value> {
    let text = vm.flatten(text);
    vm.roots.push(text);
    let len = vm.str_len(text);
    let r = unsafe {
        // ヒープは動かず、text は roots にあるので、parse の間は生きている
        let p = vm.heap.ptr(text.off() + 12);
        if vm.heap.kind(text) == Kind::Str1 {
            run_parse(vm, core::slice::from_raw_parts(p as *const u8, len))
        } else {
            run_parse(vm, core::slice::from_raw_parts(p as *const u16, len))
        }
    };
    vm.roots.pop();
    r
}

pub(crate) fn parse(vm: &mut Vm, _this: Value, args: &[Value]) -> R<Value> {
    let text = vm.to_string(arg(args, 0))?;
    vm.roots.push(text);
    let v = parse_text(vm, text);
    vm.roots.pop();
    let v = v?;
    let reviver = arg(args, 1);
    if vm.is_callable(reviver) {
        let mark = vm.roots.len();
        vm.roots.push(v);
        let units = super::json_raw::key_units(vm, text);
        let res = (|| {
            let rec = super::json_raw::build(vm, &units, v)?;
            let holder = vm.new_plain();
            vm.roots.push(holder);
            let ek = vm.atoms.empty;
            let kk = vm.str_key(ek);
            vm.create_data_property_or_throw(holder, kk, v)?;
            internalize(vm, holder, kk, reviver, Some(&rec), 0)
        })();
        vm.roots.truncate(mark);
        return res;
    }
    Ok(v)
}

fn internalize(vm: &mut Vm, holder: Value, key: Value, reviver: Value, rec: Option<&Node>, depth: u32) -> R<Value> {
    if depth > MAX_DEPTH {
        return Err(stack_overflow(vm));
    }
    let mark = vm.roots.len();
    let r = internalize_inner(vm, holder, key, reviver, rec, depth);
    vm.roots.truncate(mark);
    r
}

fn internalize_inner(vm: &mut Vm, holder: Value, key: Value, reviver: Value, rec: Option<&Node>, depth: u32) -> R<Value> {
    let val = vm.get(holder, key, holder)?;
    vm.roots.push(val);
    let context = vm.new_plain();
    vm.roots.push(context);
    let rec = match rec {
        Some(r) if vm.same_value(r.val, val) => Some(r),
        _ => None,
    };
    if let Some(r) = rec {
        if !vm.heap_is_object(val) {
            let sk = vm.key_from_str("source");
            let src = vm.new_str16(&r.src);
            vm.create_data_property_or_throw(context, sk, src)?;
        }
    }
    if vm.heap_is_object(val) {
        if super::array::is_array_deep(vm, val)? {
            let items = match rec.map(|r| &r.kind) {
                Some(NodeKind::Arr(items)) => Some(items),
                _ => None,
            };
            let lk = vm.atoms.length;
            let lv = vm.get(val, lk, val)?;
            let len = vm.to_length(lv)? as u32;
            for i in 0..len {
                let k = vm.index_key(i);
                let child = items.and_then(|it| it.get(i as usize));
                let nv = internalize(vm, val, k, reviver, child, depth + 1)?;
                revive(vm, val, k, nv)?;
            }
        } else {
            let entries = match rec.map(|r| &r.kind) {
                Some(NodeKind::Obj(e)) => Some(e),
                _ => None,
            };
            let keys = enum_keys(vm, val)?;
            let n = vm.roots.len();
            vm.roots.extend_from_slice(&keys);
            for (idx, &k) in keys.iter().enumerate() {
                let child = entries.and_then(|es| {
                    let ku = super::json_raw::key_units(vm, k);
                    match es.get(idx) {
                        Some(e) if e.0 == ku => Some(&e.1),
                        _ => es.iter().find(|e| e.0 == ku).map(|e| &e.1),
                    }
                });
                let nv = internalize(vm, val, k, reviver, child, depth + 1)?;
                revive(vm, val, k, nv)?;
            }
            vm.roots.truncate(n);
        }
    }
    let ks = vm.key_to_string(key);
    vm.call(reviver, holder, &[ks, val, context])
}

fn revive(vm: &mut Vm, val: Value, k: Value, nv: Value) -> R<()> {
    if nv == Value::UNDEFINED {
        vm.delete(val, k)?;
    } else {
        let _ = vm.define_own(val, k, crate::object::Desc::data(nv, shape::DEFAULT))?;
    }
    Ok(())
}

// ================= stringify =================

struct Buf {
    b8: Vec<u8>,
    b16: Vec<u16>,
    wide: bool,
}

impl Buf {
    fn widen(&mut self) {
        if !self.wide {
            self.b16 = self.b8.iter().map(|&b| b as u16).collect();
            self.b8 = Vec::new();
            self.wide = true;
        }
    }
    #[inline]
    fn s(&mut self, t: &str) {
        if self.wide {
            self.b16.extend(t.bytes().map(|b| b as u16));
        } else {
            self.b8.extend_from_slice(t.as_bytes());
        }
    }
    #[inline]
    fn byte(&mut self, b: u8) {
        if self.wide {
            self.b16.push(b as u16);
        } else {
            self.b8.push(b);
        }
    }
    fn unit(&mut self, u: u16) {
        if u > 255 {
            self.widen();
        }
        if self.wide {
            self.b16.push(u);
        } else {
            self.b8.push(u as u8);
        }
    }
    fn units(&mut self, us: &[u16]) {
        for &u in us {
            self.unit(u);
        }
    }

    fn escape(&mut self, u: u16) {
        match u {
            8 => self.s("\\b"),
            9 => self.s("\\t"),
            10 => self.s("\\n"),
            12 => self.s("\\f"),
            13 => self.s("\\r"),
            0x22 => self.s("\\\""),
            0x5c => self.s("\\\\"),
            _ => {
                let t = alloc::format!("\\u{:04x}", u);
                self.s(&t);
            }
        }
    }

    fn quote(&mut self, c: &Chars) {
        self.byte(b'"');
        match c {
            Chars::Latin1(b) => {
                let mut run = 0;
                for (i, &x) in b.iter().enumerate() {
                    if x < 0x20 || x == b'"' || x == b'\\' {
                        self.raw8(&b[run..i]);
                        self.escape(x as u16);
                        run = i + 1;
                    }
                }
                self.raw8(&b[run..]);
            }
            Chars::Utf16(u) => {
                let n = u.len();
                let mut i = 0;
                while i < n {
                    let x = u[i];
                    if x < 0x20 || x == 0x22 || x == 0x5c {
                        self.escape(x);
                    } else if (0xd800..0xdc00).contains(&x) {
                        if i + 1 < n && (0xdc00..0xe000).contains(&u[i + 1]) {
                            self.unit(x);
                            self.unit(u[i + 1]);
                            i += 1;
                        } else {
                            self.escape(x);
                        }
                    } else if (0xdc00..0xe000).contains(&x) {
                        self.escape(x);
                    } else {
                        self.unit(x);
                    }
                    i += 1;
                }
            }
        }
        self.byte(b'"');
    }

    fn raw8(&mut self, b: &[u8]) {
        if self.wide {
            self.b16.extend(b.iter().map(|&x| x as u16));
        } else {
            self.b8.extend_from_slice(b);
        }
    }

    fn finish(self, vm: &mut Vm) -> Value {
        if self.wide { vm.new_str16(&self.b16) } else { vm.new_latin1(&self.b8) }
    }
}

struct Ser {
    buf: Buf,
    gap: Vec<u16>,
    indent: Vec<u16>,
    replacer: Value,
    props: Option<Vec<Value>>,
    stack: Vec<(Value, Value)>,
    tojson: Value,
    cur_key: Value,
}

fn is_bigint(vm: &Vm, v: Value) -> bool {
    v.is_ref() && vm.heap.kind(v) == Kind::BigInt
}

impl Ser {
    fn newline(&mut self) {
        self.buf.byte(b'\n');
        let ind = core::mem::take(&mut self.indent);
        self.buf.units(&ind);
        self.indent = ind;
    }

    fn write_key(&mut self, vm: &mut Vm, k: Value) {
        if k.is_smi() {
            self.buf.byte(b'"');
            self.buf.s(&alloc::format!("{}", k.as_smi()));
            self.buf.byte(b'"');
        } else {
            let c = vm.chars(k);
            self.buf.quote(&c);
        }
    }

    /// toJSON・replacer・包みの展開をして、書くものがなければ None
    fn prepare(&mut self, vm: &mut Vm, holder: Value, key: Value, v: Value) -> R<Option<Value>> {
        let mut v = v;
        if vm.heap_is_object(v) || is_bigint(vm, v) {
            let f = vm.get_v(v, self.tojson)?;
            if vm.is_callable(f) {
                let ks = vm.key_to_string(key);
                v = vm.call(f, v, &[ks])?;
            }
        }
        if self.replacer != Value::UNDEFINED {
            let ks = vm.key_to_string(key);
            v = vm.call(self.replacer, holder, &[ks, v])?;
        }
        if vm.heap_is_object(v) {
            if vm.obj_kind(v) == ObjKind::Primitive {
                let p = vm.fixed(v, 0);
                if vm.is_number(p) {
                    let x = vm.to_number(v)?;
                    v = vm.number(x);
                } else if vm.is_string(p) {
                    v = vm.to_string(v)?;
                } else if p == Value::TRUE || p == Value::FALSE || is_bigint(vm, p) {
                    v = p;
                }
            }
            if vm.is_callable(v) {
                return Ok(None);
            }
        } else if v == Value::UNDEFINED || vm.is_symbol(v) {
            return Ok(None);
        }
        Ok(Some(v))
    }

    fn write(&mut self, vm: &mut Vm, v: Value) -> R<()> {
        if v.is_smi() {
            let n = v.as_smi();
            if (0..10).contains(&n) {
                self.buf.byte(b'0' + n as u8);
            } else {
                self.buf.s(&alloc::format!("{}", n));
            }
            return Ok(());
        }
        match v {
            Value::NULL => self.buf.s("null"),
            Value::TRUE => self.buf.s("true"),
            Value::FALSE => self.buf.s("false"),
            _ => match vm.heap.kind(v) {
                Kind::Number => {
                    let x = vm.num(v);
                    if x.is_finite() {
                        let mut t = String::new();
                        crate::string::number_to_string(x, &mut t);
                        self.buf.s(&t);
                    } else {
                        self.buf.s("null");
                    }
                }
                Kind::Str1 | Kind::Str2 | Kind::Cons => {
                    let c = vm.chars(v);
                    // Chars は vm を借りるので、書き込みは buf だけを使う
                    self.buf.quote(&c);
                }
                Kind::BigInt => return Err(vm.type_error("Do not know how to serialize a BigInt")),
                Kind::Object => {
                    let ok = vm.obj_kind(v);
                    if ok == ObjKind::Array || (ok == ObjKind::Proxy && super::array::is_array_deep(vm, v)?) {
                        self.array(vm, v)?;
                    } else if ok == ObjKind::RawJson {
                        let rk = vm.key_from_str("rawJSON");
                        let t = vm.get(v, rk, v)?;
                        let u = super::json_raw::key_units(vm, t);
                        self.buf.units(&u);
                    } else {
                        self.object(vm, v)?;
                    }
                }
                _ => self.buf.s("null"),
            },
        }
        Ok(())
    }

    fn enter(&mut self, vm: &mut Vm, o: Value, key: Value) -> R<()> {
        if let Some(i) = self.stack.iter().position(|&(x, _)| x == o) {
            return Err(self.circular(vm, i, key));
        }
        if self.stack.len() as u32 >= MAX_DEPTH {
            return Err(stack_overflow(vm));
        }
        self.stack.push((o, key));
        Ok(())
    }

    fn circular(&mut self, vm: &mut Vm, i: usize, key: Value) -> Value {
        let ctor = |vm: &mut Vm, o: Value| -> String {
            let ck = vm.atoms.constructor;
            if let Ok(c) = vm.get(o, ck, o) {
                if vm.is_callable(c) {
                    let n = vm.function_name(c);
                    if vm.is_string(n) {
                        return vm.to_rust(n);
                    }
                }
            }
            String::from("Object")
        };
        let kt = |vm: &mut Vm, k: Value| -> String {
            if k.is_smi() {
                alloc::format!("index {}", k.as_smi())
            } else {
                let s = vm.to_rust(k);
                alloc::format!("property '{}'", s)
            }
        };
        let mut m = alloc::format!("Converting circular structure to JSON\n    --> starting at object with constructor '{}'", {
            let o = self.stack[i].0;
            ctor(vm, o)
        });
        let mids: Vec<(Value, Value)> = self.stack[i + 1..].to_vec();
        let mut lines: Vec<String> = Vec::new();
        for (o, k) in mids {
            let kk = kt(vm, k);
            let cn = ctor(vm, o);
            lines.push(alloc::format!("\n    |     {} -> object with constructor '{}'", kk, cn));
        }
        if lines.len() > 3 {
            m.push_str(&lines[0]);
            m.push_str(&lines[1]);
            m.push_str("\n    |     ...");
            m.push_str(&lines[lines.len() - 1]);
        } else {
            for l in &lines {
                m.push_str(l);
            }
        }
        let last = kt(vm, key);
        m.push_str(&alloc::format!("\n    --- {} closes the circle", last));
        vm.type_error(&m)
    }

    fn member(&mut self, vm: &mut Vm, holder: Value, key: Value, v: Value, first: &mut bool) -> R<()> {
        let Some(pv) = self.prepare(vm, holder, key, v)? else { return Ok(()) };
        if !*first {
            self.buf.byte(b',');
        }
        *first = false;
        if !self.gap.is_empty() {
            self.newline();
        }
        self.write_key(vm, key);
        self.buf.byte(b':');
        if !self.gap.is_empty() {
            self.buf.byte(b' ');
        }
        self.write(vm, pv)
    }

    fn object(&mut self, vm: &mut Vm, o: Value) -> R<()> {
        let key = self.cur_key;
        self.enter(vm, o, key)?;
        let saved = self.indent.len();
        let gap = self.gap.clone();
        self.indent.extend_from_slice(&gap);
        self.buf.byte(b'{');
        let mut first = true;
        if let Some(props) = self.props.clone() {
            for k in props {
                let v = vm.get(o, k, o)?;
                self.cur_key = k;
                self.member(vm, o, k, v, &mut first)?;
            }
        } else {
            let s = vm.shape_of(o);
            if vm.obj_kind(o) == ObjKind::Plain && !shape::is_dict(&vm.heap, s) && vm.elems(o).0 == 0 {
                let mut ks = Vec::new();
                shape::keys_in_order(&vm.heap, s, &mut ks);
                for (k, slot, attrs) in ks {
                    if attrs & shape::ENUMERABLE == 0 || vm.is_symbol(k) {
                        continue;
                    }
                    let v = if vm.shape_of(o) == s && attrs & (shape::ACCESSOR | shape::NATIVE) == 0 {
                        let off = vm.slot_offset(o, s, slot);
                        vm.heap.rv(off)
                    } else {
                        vm.get(o, k, o)?
                    };
                    self.cur_key = k;
                    self.member(vm, o, k, v, &mut first)?;
                }
            } else {
                for k in enum_keys(vm, o)? {
                    let v = vm.get(o, k, o)?;
                    self.cur_key = k;
                    self.member(vm, o, k, v, &mut first)?;
                }
            }
        }
        self.indent.truncate(saved);
        if !first && !self.gap.is_empty() {
            self.newline();
        }
        self.buf.byte(b'}');
        self.stack.pop();
        Ok(())
    }

    fn array(&mut self, vm: &mut Vm, a: Value) -> R<()> {
        let key = self.cur_key;
        self.enter(vm, a, key)?;
        let saved = self.indent.len();
        let gap = self.gap.clone();
        self.indent.extend_from_slice(&gap);
        self.buf.byte(b'[');
        let len = if vm.obj_kind(a) == ObjKind::Array {
            vm.array_length(a)
        } else {
            let lk = vm.atoms.length;
            let lv = vm.get(a, lk, a)?;
            vm.to_length(lv)? as u32
        };
        for i in 0..len {
            if i > 0 {
                self.buf.byte(b',');
            }
            if !self.gap.is_empty() {
                self.newline();
            }
            let k = Value::smi(i as i32);
            let e = vm.elems(a);
            let mut v = Value::HOLE;
            if vm.obj_kind(a) == ObjKind::Array && e.0 != 0 && vm.heap.flags(e) & crate::object::ELEM_DICT == 0 && i < vm.array_len(e) {
                v = vm.array_get(e, i);
            }
            if v == Value::HOLE {
                v = vm.get(a, k, a)?;
            }
            self.cur_key = k;
            match self.prepare(vm, a, k, v)? {
                Some(pv) => self.write(vm, pv)?,
                None => self.buf.s("null"),
            }
        }
        self.indent.truncate(saved);
        if len > 0 && !self.gap.is_empty() {
            self.newline();
        }
        self.buf.byte(b']');
        self.stack.pop();
        Ok(())
    }
}

/// replacer と space を処理して文字列にする
fn stringify_with(vm: &mut Vm, value: Value, replacer: Value, space: Value) -> R<Option<Value>> {
    let mark = vm.roots.len();
    let r = stringify_inner(vm, value, replacer, space);
    vm.roots.truncate(mark);
    r
}

fn stringify_inner(vm: &mut Vm, value: Value, replacer: Value, space: Value) -> R<Option<Value>> {
    let tojson = vm.key_from_str("toJSON");
    let mut ser = Ser {
        buf: Buf { b8: Vec::new(), b16: Vec::new(), wide: false },
        gap: Vec::new(),
        indent: Vec::new(),
        replacer: Value::UNDEFINED,
        props: None,
        stack: Vec::new(),
        tojson,
        cur_key: Value::UNDEFINED,
    };
    if vm.heap_is_object(replacer) {
        if vm.is_callable(replacer) {
            ser.replacer = replacer;
        } else if super::array::is_array_deep(vm, replacer)? {
            let lk = vm.atoms.length;
            let lv = vm.get(replacer, lk, replacer)?;
            let len = vm.to_length(lv)? as u32;
            let mut list: Vec<Value> = Vec::new();
            for i in 0..len {
                let e = vm.get(replacer, Value::smi(i as i32), replacer)?;
                let item = if vm.is_string(e) {
                    Some(e)
                } else if vm.is_number(e) {
                    Some(vm.to_string(e)?)
                } else if vm.heap_is_object(e) && vm.obj_kind(e) == ObjKind::Primitive {
                    let p = vm.fixed(e, 0);
                    if vm.is_string(p) || vm.is_number(p) { Some(vm.to_string(e)?) } else { None }
                } else {
                    None
                };
                if let Some(s) = item {
                    let k = vm.to_key(s)?;
                    if !list.contains(&k) {
                        if k.is_ref() {
                            vm.roots.push(k);
                        }
                        list.push(k);
                    }
                }
            }
            ser.props = Some(list);
        }
    }
    // space
    let mut sp = space;
    if vm.heap_is_object(sp) && vm.obj_kind(sp) == ObjKind::Primitive {
        let p = vm.fixed(sp, 0);
        if vm.is_number(p) {
            let x = vm.to_number(sp)?;
            sp = vm.number(x);
        } else if vm.is_string(p) {
            sp = vm.to_string(sp)?;
        }
    }
    if vm.is_number(sp) {
        let n = vm.to_integer_or_infinity(sp)?.clamp(0.0, 10.0) as usize;
        ser.gap = alloc::vec![0x20u16; n];
    } else if vm.is_string(sp) {
        let c = vm.chars(sp);
        let n = c.len().min(10);
        ser.gap = (0..n).map(|i| c.at(i)).collect();
    }
    let holder = if ser.replacer != Value::UNDEFINED {
        let h = vm.new_plain();
        vm.roots.push(h);
        let ek = vm.atoms.empty;
        let kk = vm.str_key(ek);
        vm.create_data_property_or_throw(h, kk, value)?;
        h
    } else {
        Value::UNDEFINED
    };
    let ek = vm.atoms.empty;
    let kk = vm.str_key(ek);
    ser.cur_key = kk;
    let Some(pv) = ser.prepare(vm, holder, kk, value)? else { return Ok(None) };
    ser.write(vm, pv)?;
    Ok(Some(ser.buf.finish(vm)))
}

fn stringify(vm: &mut Vm, _this: Value, args: &[Value]) -> R<Value> {
    Ok(stringify_with(vm, arg(args, 0), arg(args, 1), arg(args, 2))?.unwrap_or(Value::UNDEFINED))
}

/// console.log の %j 用
pub fn stringify_value(vm: &mut Vm, v: Value) -> R<Option<String>> {
    match stringify_with(vm, v, Value::UNDEFINED, Value::UNDEFINED)? {
        Some(s) => Ok(Some(vm.to_rust(s))),
        None => Ok(None),
    }
}
