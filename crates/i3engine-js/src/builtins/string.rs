//! String。Latin1 の文字列は 1 バイトのまま探す・切る・つなぐ（indexOf・slice・split・replace・toLowerCase）

use super::{arg, ctor, method, method_sym};
use crate::object::R;
use crate::shape::{CONFIGURABLE, ObjKind, WRITABLE};
use crate::string::{Chars, is_js_space};
use crate::value::Value;
use crate::vm::Vm;
use alloc::vec::Vec;

/// V8 の最大の文字列の長さ
pub const MAX_LEN: usize = 536_870_888;

pub fn init(vm: &mut Vm) {
    let op = vm.intr.object_proto;
    let s = vm.root_shape(ObjKind::Primitive, op, 0);
    let sp = vm.new_object(s);
    let e = vm.atoms.empty;
    vm.set_fixed(sp, 0, e);
    vm.intr.string_proto = sp;
    let c = ctor(vm, "String", 1, string_ctor, sp);
    method(vm, c, "fromCharCode", 1, from_char_code);
    method(vm, c, "fromCodePoint", 1, from_code_point);
    method(vm, c, "raw", 1, string_raw);

    super::string_html::init(vm, sp);
    method(vm, sp, "at", 1, at);
    method(vm, sp, "charAt", 1, char_at);
    method(vm, sp, "charCodeAt", 1, char_code_at);
    method(vm, sp, "codePointAt", 1, code_point_at);
    method(vm, sp, "concat", 1, concat);
    method(vm, sp, "endsWith", 1, ends_with);
    method(vm, sp, "includes", 1, includes);
    method(vm, sp, "indexOf", 1, index_of_m);
    method(vm, sp, "isWellFormed", 0, is_well_formed);
    method(vm, sp, "lastIndexOf", 1, last_index_of);
    method(vm, sp, "localeCompare", 1, locale_compare);
    method(vm, sp, "match", 1, match_);
    method(vm, sp, "matchAll", 1, match_all);
    method(vm, sp, "normalize", 0, normalize);
    method(vm, sp, "padEnd", 1, pad_end);
    method(vm, sp, "padStart", 1, pad_start);
    method(vm, sp, "repeat", 1, repeat);
    method(vm, sp, "replace", 2, replace);
    method(vm, sp, "replaceAll", 2, replace_all);
    method(vm, sp, "search", 1, search);
    method(vm, sp, "slice", 2, slice);
    method(vm, sp, "split", 2, split);
    method(vm, sp, "startsWith", 1, starts_with);
    method(vm, sp, "substr", 2, substr);
    method(vm, sp, "substring", 2, substring);
    method(vm, sp, "toLocaleLowerCase", 0, |vm, t, a| to_locale_case(vm, t, a, false));
    method(vm, sp, "toLocaleUpperCase", 0, |vm, t, a| to_locale_case(vm, t, a, true));
    method(vm, sp, "toLowerCase", 0, to_lower);
    method(vm, sp, "toString", 0, to_string);
    method(vm, sp, "toUpperCase", 0, to_upper);
    method(vm, sp, "toWellFormed", 0, to_well_formed);
    method(vm, sp, "trim", 0, trim);
    let ts = method(vm, sp, "trimStart", 0, trim_start);
    vm.put_str(sp, "trimLeft", ts, WRITABLE | CONFIGURABLE);
    let te = method(vm, sp, "trimEnd", 0, trim_end);
    vm.put_str(sp, "trimRight", te, WRITABLE | CONFIGURABLE);
    method(vm, sp, "valueOf", 0, value_of);
    let k = vm.atoms.sym_iterator;
    method_sym(vm, sp, k, "[Symbol.iterator]", 0, iterator);
}

// ---- 文字列の組み立て ----

/// 文字列の組み立て。Latin1 のままなら 1 バイトで貯め、広い文字が来たら UTF-16 にする
pub struct Sb {
    l1: Vec<u8>,
    w: Vec<u16>,
    wide: bool,
}

impl Sb {
    pub fn new() -> Sb {
        Sb { l1: Vec::new(), w: Vec::new(), wide: false }
    }
    pub fn with_capacity(n: usize) -> Sb {
        Sb { l1: Vec::with_capacity(n), w: Vec::new(), wide: false }
    }
    pub fn len(&self) -> usize {
        if self.wide { self.w.len() } else { self.l1.len() }
    }
    fn widen(&mut self) {
        if !self.wide {
            self.w = self.l1.iter().map(|&b| b as u16).collect();
            self.l1 = Vec::new();
            self.wide = true;
        }
    }
    #[inline]
    pub fn push(&mut self, c: u16) {
        if !self.wide {
            if c < 256 {
                self.l1.push(c as u8);
                return;
            }
            self.widen();
        }
        self.w.push(c);
    }
    pub fn push_u16s(&mut self, x: &[u16]) {
        if !self.wide {
            if x.iter().all(|&c| c < 256) {
                self.l1.extend(x.iter().map(|&c| c as u8));
                return;
            }
            self.widen();
        }
        self.w.extend_from_slice(x);
    }
    pub fn push_chars(&mut self, c: &Chars, a: usize, b: usize) {
        match c {
            Chars::Latin1(x) => {
                if !self.wide {
                    self.l1.extend_from_slice(&x[a..b]);
                } else {
                    self.w.extend(x[a..b].iter().map(|&v| v as u16));
                }
            }
            Chars::Utf16(x) => self.push_u16s(&x[a..b]),
        }
    }
    pub fn push_value(&mut self, vm: &mut Vm, s: Value) {
        let s = vm.flatten(s);
        let c = vm.flat_chars(s);
        let n = c.len();
        self.push_chars(&c, 0, n);
    }
    pub fn push_ascii(&mut self, s: &str) {
        for b in s.bytes() {
            self.push(b as u16);
        }
    }
    pub fn finish(self, vm: &mut Vm) -> Value {
        if self.len() == 0 {
            return vm.atoms.empty;
        }
        if self.wide { vm.new_str16(&self.w) } else { vm.new_latin1(&self.l1) }
    }
}

// ---- 共通の補助 ----

fn this_str(vm: &mut Vm, this: Value, name: &str) -> R<Value> {
    if vm.is_string(this) {
        return Ok(this);
    }
    if this.is_nullish() {
        return Err(vm.type_error(&alloc::format!("String.prototype.{} called on null or undefined", name)));
    }
    vm.to_string(this)
}

fn too_long(vm: &mut Vm) -> Value {
    vm.range_error("Invalid string length")
}

/// 相対位置（slice など）。len に収める
fn rel_index(vm: &mut Vm, v: Value, len: usize, default: usize) -> R<usize> {
    if v == Value::UNDEFINED {
        return Ok(default);
    }
    let r = vm.to_integer_or_infinity(v)?;
    let len = len as f64;
    Ok(if r < 0.0 { (len + r).max(0.0) } else { r.min(len) } as usize)
}

fn clamp_index(vm: &mut Vm, v: Value, len: usize) -> R<usize> {
    let r = vm.to_integer_or_infinity(v)?;
    Ok(r.clamp(0.0, len as f64) as usize)
}

/// GetMethod: undefined か null なら undefined、関数でなければ TypeError
pub fn get_method(vm: &mut Vm, v: Value, key: Value) -> R<Value> {
    let m = vm.get_v(v, key)?;
    if m.is_nullish() {
        return Ok(Value::UNDEFINED);
    }
    if !vm.is_callable(m) {
        let d = vm.describe(m);
        return Err(vm.type_error(&alloc::format!("{} is not a function", d)));
    }
    Ok(m)
}

// ---- 探す ----

fn find_bytes(h: &[u8], n: &[u8], from: usize) -> Option<usize> {
    let nl = n.len();
    let last = h.len() - nl;
    let first = n[0];
    let mut i = from;
    while i <= last {
        match h[i..=last].iter().position(|&b| b == first) {
            None => return None,
            Some(p) => {
                i += p;
                if &h[i..i + nl] == n {
                    return Some(i);
                }
                i += 1;
            }
        }
    }
    None
}

fn find_u16(h: &[u16], n: &[u16], from: usize) -> Option<usize> {
    let nl = n.len();
    let last = h.len() - nl;
    let first = n[0];
    let mut i = from;
    while i <= last {
        match h[i..=last].iter().position(|&b| b == first) {
            None => return None,
            Some(p) => {
                i += p;
                if &h[i..i + nl] == n {
                    return Some(i);
                }
                i += 1;
            }
        }
    }
    None
}

/// from 以降で最初に見つかる位置
pub fn index_of(h: &Chars, n: &Chars, from: usize) -> Option<usize> {
    let (hl, nl) = (h.len(), n.len());
    if nl == 0 {
        return if from <= hl { Some(from) } else { None };
    }
    if nl > hl || from > hl - nl {
        return None;
    }
    match (h, n) {
        (Chars::Latin1(h), Chars::Latin1(n)) => find_bytes(h, n, from),
        (Chars::Utf16(h), Chars::Utf16(n)) => find_u16(h, n, from),
        (Chars::Latin1(h), Chars::Utf16(n)) => {
            if n.iter().any(|&c| c > 255) {
                return None;
            }
            (from..=hl - nl).find(|&i| (0..nl).all(|j| h[i + j] as u16 == n[j]))
        }
        (Chars::Utf16(h), Chars::Latin1(n)) => (from..=hl - nl).find(|&i| (0..nl).all(|j| h[i + j] == n[j] as u16)),
    }
}

/// from 以前で最後に見つかる位置
fn last_index_of_chars(h: &Chars, n: &Chars, from: usize) -> Option<usize> {
    let (hl, nl) = (h.len(), n.len());
    if nl > hl {
        return None;
    }
    let mut i = from.min(hl - nl);
    loop {
        if (0..nl).all(|j| h.at(i + j) == n.at(j)) {
            return Some(i);
        }
        if i == 0 {
            return None;
        }
        i -= 1;
    }
}

fn starts_at(h: &Chars, n: &Chars, at: usize) -> bool {
    let nl = n.len();
    at + nl <= h.len() && (0..nl).all(|j| h.at(at + j) == n.at(j))
}

// ---- コンストラクタ ----

fn string_ctor(vm: &mut Vm, this: Value, args: &[Value]) -> R<Value> {
    let nt = vm.native_new_target;
    let s = if args.is_empty() {
        vm.atoms.empty
    } else {
        let a = args[0];
        if this != Value::HOLE && vm.is_symbol(a) {
            return Ok(super::symbol::descriptive_string(vm, a));
        }
        vm.to_string(a)?
    };
    if this != Value::HOLE {
        return Ok(s);
    }
    let proto = vm.proto_from_ctor(nt, |vm| vm.intr.string_proto)?;
    vm.roots.push(s);
    let sh = vm.root_shape(ObjKind::Primitive, proto, 0);
    let o = vm.new_object(sh);
    vm.roots.pop();
    vm.set_fixed(o, 0, s);
    Ok(o)
}

fn from_char_code(vm: &mut Vm, _this: Value, args: &[Value]) -> R<Value> {
    if args.len() == 1 {
        let c = vm.to_uint32(args[0])? as u16;
        return Ok(vm.char_string(c));
    }
    let mut sb = Sb::with_capacity(args.len());
    for &a in args {
        sb.push(vm.to_uint32(a)? as u16);
    }
    Ok(sb.finish(vm))
}

fn from_code_point(vm: &mut Vm, _this: Value, args: &[Value]) -> R<Value> {
    let mut sb = Sb::with_capacity(args.len());
    for &a in args {
        let n = vm.to_number(a)?;
        if n != libm::trunc(n) || !(0.0..=1114111.0).contains(&n) {
            let mut t = alloc::string::String::new();
            crate::string::number_to_string(n, &mut t);
            return Err(vm.range_error(&alloc::format!("Invalid code point {}", t)));
        }
        push_code_point(&mut sb, n as u32);
    }
    Ok(sb.finish(vm))
}

fn push_code_point(sb: &mut Sb, cp: u32) {
    if cp < 0x10000 {
        sb.push(cp as u16);
    } else {
        let c = cp - 0x10000;
        sb.push(0xd800 + (c >> 10) as u16);
        sb.push(0xdc00 + (c & 0x3ff) as u16);
    }
}

fn string_raw(vm: &mut Vm, _this: Value, args: &[Value]) -> R<Value> {
    let cooked = vm.to_object(arg(args, 0))?;
    let rk = vm.atoms.raw;
    let raw = vm.get(cooked, rk, cooked)?;
    let raw = vm.to_object(raw)?;
    let lk = vm.atoms.length;
    let l = vm.get(raw, lk, raw)?;
    let n = vm.to_length(l)? as usize;
    let mut sb = Sb::new();
    for i in 0..n {
        let k = vm.index_key(i as u32);
        let seg = vm.get(raw, k, raw)?;
        let seg = vm.to_string(seg)?;
        sb.push_value(vm, seg);
        if i + 1 == n {
            break;
        }
        if i + 1 < args.len() {
            let sub = vm.to_string(args[i + 1])?;
            sb.push_value(vm, sub);
        }
        if sb.len() > MAX_LEN {
            return Err(too_long(vm));
        }
    }
    Ok(sb.finish(vm))
}

// ---- 位置から読む ----

fn at(vm: &mut Vm, this: Value, args: &[Value]) -> R<Value> {
    let s = this_str(vm, this, "at")?;
    let len = vm.str_len(s) as f64;
    let rel = vm.to_integer_or_infinity(arg(args, 0))?;
    let k = if rel >= 0.0 { rel } else { len + rel };
    if k < 0.0 || k >= len {
        return Ok(Value::UNDEFINED);
    }
    let c = vm.chars(s).at(k as usize);
    Ok(vm.char_string(c))
}

fn char_at(vm: &mut Vm, this: Value, args: &[Value]) -> R<Value> {
    let s = this_str(vm, this, "charAt")?;
    let a = arg(args, 0);
    let pos = if a.is_smi() { a.as_smi() as f64 } else { vm.to_integer_or_infinity(a)? };
    if pos < 0.0 || pos >= vm.str_len(s) as f64 {
        return Ok(vm.atoms.empty);
    }
    let c = vm.chars(s).at(pos as usize);
    Ok(vm.char_string(c))
}

fn char_code_at(vm: &mut Vm, this: Value, args: &[Value]) -> R<Value> {
    let s = this_str(vm, this, "charCodeAt")?;
    let a = arg(args, 0);
    let pos = if a.is_smi() { a.as_smi() as f64 } else { vm.to_integer_or_infinity(a)? };
    if pos < 0.0 || pos >= vm.str_len(s) as f64 {
        return Ok(vm.number(f64::NAN));
    }
    let c = vm.chars(s).at(pos as usize);
    Ok(Value::smi(c as i32))
}

fn code_point_at(vm: &mut Vm, this: Value, args: &[Value]) -> R<Value> {
    let s = this_str(vm, this, "codePointAt")?;
    let pos = vm.to_integer_or_infinity(arg(args, 0))?;
    let len = vm.str_len(s);
    if pos < 0.0 || pos >= len as f64 {
        return Ok(Value::UNDEFINED);
    }
    let i = pos as usize;
    let c = vm.chars(s);
    let a = c.at(i) as u32;
    if (0xd800..0xdc00).contains(&a) && i + 1 < len {
        let b = c.at(i + 1) as u32;
        if (0xdc00..0xe000).contains(&b) {
            return Ok(Value::smi(((a - 0xd800) << 10 | (b - 0xdc00)) as i32 + 0x10000));
        }
    }
    Ok(Value::smi(a as i32))
}

fn concat(vm: &mut Vm, this: Value, args: &[Value]) -> R<Value> {
    let mut s = this_str(vm, this, "concat")?;
    for &a in args {
        let t = vm.to_string(a)?;
        if vm.str_len(s) + vm.str_len(t) > MAX_LEN {
            return Err(too_long(vm));
        }
        s = vm.concat(s, t);
    }
    Ok(s)
}

// ---- 探す・比べる ----

/// IsRegExp
pub fn is_regexp(vm: &mut Vm, v: Value) -> R<bool> {
    if !vm.heap_is_object(v) {
        return Ok(false);
    }
    let k = vm.atoms.sym_match;
    let m = vm.get(v, k, v)?;
    if m != Value::UNDEFINED {
        return Ok(vm.to_boolean(m));
    }
    Ok(vm.obj_kind(v) == ObjKind::RegExp)
}

fn search_string(vm: &mut Vm, v: Value, name: &str) -> R<Value> {
    if is_regexp(vm, v)? {
        return Err(vm.type_error(&alloc::format!(
            "First argument to String.prototype.{} must not be a regular expression",
            name
        )));
    }
    vm.to_string(v)
}

fn includes(vm: &mut Vm, this: Value, args: &[Value]) -> R<Value> {
    let s = this_str(vm, this, "includes")?;
    let n = search_string(vm, arg(args, 0), "includes")?;
    let len = vm.str_len(s);
    let from = clamp_index(vm, arg(args, 1), len)?;
    let (s, n) = (vm.flatten(s), vm.flatten(n));
    let (h, nn) = (vm.flat_chars(s), vm.flat_chars(n));
    Ok(Value::bool(index_of(&h, &nn, from).is_some()))
}

fn starts_with(vm: &mut Vm, this: Value, args: &[Value]) -> R<Value> {
    let s = this_str(vm, this, "startsWith")?;
    let n = search_string(vm, arg(args, 0), "startsWith")?;
    let len = vm.str_len(s);
    let from = clamp_index(vm, arg(args, 1), len)?;
    let (s, n) = (vm.flatten(s), vm.flatten(n));
    let (h, nn) = (vm.flat_chars(s), vm.flat_chars(n));
    Ok(Value::bool(starts_at(&h, &nn, from)))
}

fn ends_with(vm: &mut Vm, this: Value, args: &[Value]) -> R<Value> {
    let s = this_str(vm, this, "endsWith")?;
    let n = search_string(vm, arg(args, 0), "endsWith")?;
    let len = vm.str_len(s);
    let e = arg(args, 1);
    let end = if e == Value::UNDEFINED { len } else { clamp_index(vm, e, len)? };
    let nl = vm.str_len(n);
    if nl > end {
        return Ok(Value::FALSE);
    }
    let (s, n) = (vm.flatten(s), vm.flatten(n));
    let (h, nn) = (vm.flat_chars(s), vm.flat_chars(n));
    Ok(Value::bool(starts_at(&h, &nn, end - nl)))
}

fn index_of_m(vm: &mut Vm, this: Value, args: &[Value]) -> R<Value> {
    let s = this_str(vm, this, "indexOf")?;
    let n = vm.to_string(arg(args, 0))?;
    let len = vm.str_len(s);
    let from = clamp_index(vm, arg(args, 1), len)?;
    let (s, n) = (vm.flatten(s), vm.flatten(n));
    let (h, nn) = (vm.flat_chars(s), vm.flat_chars(n));
    Ok(match index_of(&h, &nn, from) {
        Some(i) => Value::smi(i as i32),
        None => Value::smi(-1),
    })
}

fn last_index_of(vm: &mut Vm, this: Value, args: &[Value]) -> R<Value> {
    let s = this_str(vm, this, "lastIndexOf")?;
    let n = vm.to_string(arg(args, 0))?;
    let num = vm.to_number(arg(args, 1))?;
    let len = vm.str_len(s);
    let from = if num.is_nan() { len } else { (libm::trunc(num)).clamp(0.0, len as f64) as usize };
    let (s, n) = (vm.flatten(s), vm.flatten(n));
    let (h, nn) = (vm.flat_chars(s), vm.flat_chars(n));
    Ok(match last_index_of_chars(&h, &nn, from) {
        Some(i) => Value::smi(i as i32),
        None => Value::smi(-1),
    })
}

fn locale_compare(vm: &mut Vm, this: Value, args: &[Value]) -> R<Value> {
    let s = this_str(vm, this, "localeCompare")?;
    vm.roots.push(s);
    let t = vm.to_string(arg(args, 0));
    vm.roots.pop();
    let t = t?;
    vm.roots.push(s);
    vm.roots.push(t);
    let r = super::intl::collator::compare_values(vm, s, t, arg(args, 1), arg(args, 2));
    vm.roots.truncate(vm.roots.len() - 2);
    Ok(Value::smi(r?))
}

fn normalize(vm: &mut Vm, this: Value, args: &[Value]) -> R<Value> {
    let s = this_str(vm, this, "normalize")?;
    let f = arg(args, 0);
    let mut form = 0u8;
    if f != Value::UNDEFINED {
        let f = vm.to_string(f)?;
        match ["NFC", "NFD", "NFKC", "NFKD"].iter().position(|n| vm.str_eq_ascii(f, n)) {
            Some(i) => form = i as u8,
            None => return Err(vm.range_error("The normalization form should be one of NFC, NFD, NFKC, NFKD.")),
        }
    }
    let s = vm.flatten(s);
    let c = vm.flat_chars(s);
    if (0..c.len()).all(|i| c.at(i) < 0xa0) {
        return Ok(s);
    }
    let out = super::normalize::normalize(&code_points(&c), form);
    let mut sb = Sb::with_capacity(out.len());
    for cp in out {
        push_code_point(&mut sb, cp);
    }
    Ok(sb.finish(vm))
}

// ---- 切る ----

fn slice(vm: &mut Vm, this: Value, args: &[Value]) -> R<Value> {
    let s = this_str(vm, this, "slice")?;
    let len = vm.str_len(s);
    let a = arg(args, 0);
    let from = if a.is_smi() && a.as_smi() >= 0 { (a.as_smi() as usize).min(len) } else { rel_index(vm, a, len, 0)? };
    let to = rel_index(vm, arg(args, 1), len, len)?;
    if from >= to {
        return Ok(vm.atoms.empty);
    }
    Ok(vm.substring(s, from, to))
}

fn substring(vm: &mut Vm, this: Value, args: &[Value]) -> R<Value> {
    let s = this_str(vm, this, "substring")?;
    let len = vm.str_len(s);
    let a = clamp_index(vm, arg(args, 0), len)?;
    let e = arg(args, 1);
    let b = if e == Value::UNDEFINED { len } else { clamp_index(vm, e, len)? };
    let (from, to) = (a.min(b), a.max(b));
    if from == to {
        return Ok(vm.atoms.empty);
    }
    Ok(vm.substring(s, from, to))
}

fn substr(vm: &mut Vm, this: Value, args: &[Value]) -> R<Value> {
    let s = this_str(vm, this, "substr")?;
    let size = vm.str_len(s);
    let from = rel_index(vm, arg(args, 0), size, 0)?;
    let l = arg(args, 1);
    let n = if l == Value::UNDEFINED { size as f64 } else { vm.to_integer_or_infinity(l)? };
    let end = (from as f64 + n.max(0.0)).min(size as f64) as usize;
    if from >= end {
        return Ok(vm.atoms.empty);
    }
    Ok(vm.substring(s, from, end))
}

// ---- 大文字・小文字 ----

fn lower_latin1(b: u8) -> u8 {
    if b.is_ascii_uppercase() || ((0xc0..=0xde).contains(&b) && b != 0xd7) { b + 32 } else { b }
}

fn upper_latin1(b: u8) -> u8 {
    if b.is_ascii_lowercase() || ((0xe0..=0xfe).contains(&b) && b != 0xf7) { b - 32 } else { b }
}

fn code_points(c: &Chars) -> Vec<u32> {
    let n = c.len();
    let mut out = Vec::with_capacity(n);
    let mut i = 0;
    while i < n {
        let a = c.at(i) as u32;
        if (0xd800..0xdc00).contains(&a) && i + 1 < n {
            let b = c.at(i + 1) as u32;
            if (0xdc00..0xe000).contains(&b) {
                out.push(0x10000 + ((a - 0xd800) << 10) + (b - 0xdc00));
                i += 2;
                continue;
            }
        }
        out.push(a);
        i += 1;
    }
    out
}

fn case_convert(vm: &mut Vm, s: Value, upper: bool) -> Value {
    let s = vm.flatten(s);
    let len = vm.str_len(s);
    if len == 0 {
        return s;
    }
    // Latin1 の速い道
    if let Chars::Latin1(b) = vm.flat_chars(s) {
        if upper {
            let special = b.iter().any(|&c| c == 0xb5 || c == 0xdf || c == 0xff);
            if !special {
                let Some(first) = b.iter().position(|&c| upper_latin1(c) != c) else { return s };
                let mut out = b.to_vec();
                for c in out[first..].iter_mut() {
                    *c = upper_latin1(*c);
                }
                return vm.new_latin1(&out);
            }
        } else {
            let Some(first) = b.iter().position(|&c| lower_latin1(c) != c) else { return s };
            let mut out = b.to_vec();
            for c in out[first..].iter_mut() {
                *c = lower_latin1(*c);
            }
            return vm.new_latin1(&out);
        }
    }
    let cps = code_points(&vm.flat_chars(s));
    let mut sb = Sb::with_capacity(len);
    let mut buf = Vec::with_capacity(3);
    for (i, &cp) in cps.iter().enumerate() {
        if char::from_u32(cp).is_none() {
            sb.push(cp as u16);
            continue;
        }
        if !upper && cp == 0x3a3 {
            push_code_point(&mut sb, if super::case::final_sigma(&cps, i) { 0x3c2 } else { 0x3c3 });
            continue;
        }
        buf.clear();
        super::case::map(cp, upper, &mut buf);
        for &u in &buf {
            push_code_point(&mut sb, u);
        }
    }
    sb.finish(vm)
}

/// toLocaleLowerCase / toLocaleUpperCase（トルコ語とアゼルバイジャン語は i の扱いが違う）
fn to_locale_case(vm: &mut Vm, this: Value, args: &[Value], upper: bool) -> R<Value> {
    let s = this_str(vm, this, "toLocaleLowerCase")?;
    vm.roots.push(s);
    let list = super::intl::canonical_locale_list(vm, arg(args, 0));
    vm.roots.pop();
    let list = list?;
    let tr = list.first().is_some_and(|id| id.lang == "tr" || id.lang == "az");
    if !tr {
        return Ok(case_convert(vm, s, upper));
    }
    let cps = code_points(&vm.chars(s));
    let mut out: Vec<u16> = Vec::with_capacity(cps.len());
    let mut i = 0;
    while i < cps.len() {
        let c = cps[i];
        i += 1;
        let c = match (upper, c) {
            (true, 0x69) => 0x130,
            (false, 0x49) if cps.get(i) == Some(&0x307) => {
                i += 1;
                0x69
            }
            (false, 0x49) => 0x131,
            (false, 0x130) => 0x69,
            _ => c,
        };
        if c < 0x10000 {
            out.push(c as u16);
        } else {
            let d = c - 0x10000;
            out.push(0xd800 + (d >> 10) as u16);
            out.push(0xdc00 + (d & 0x3ff) as u16);
        }
    }
    let t = vm.new_str16(&out);
    vm.roots.push(t);
    let r = case_convert(vm, t, upper);
    vm.roots.pop();
    Ok(r)
}

fn to_lower(vm: &mut Vm, this: Value, _args: &[Value]) -> R<Value> {
    let s = this_str(vm, this, "toLowerCase")?;
    Ok(case_convert(vm, s, false))
}

fn to_upper(vm: &mut Vm, this: Value, _args: &[Value]) -> R<Value> {
    let s = this_str(vm, this, "toUpperCase")?;
    Ok(case_convert(vm, s, true))
}

// ---- 空白・整形 ----

fn trim_impl(vm: &mut Vm, this: Value, name: &str, start: bool, end: bool) -> R<Value> {
    let s = this_str(vm, this, name)?;
    let s = vm.flatten(s);
    let (a, b) = {
        let c = vm.flat_chars(s);
        let n = c.len();
        let mut a = 0;
        let mut b = n;
        if start {
            while a < b && is_js_space(c.at(a)) {
                a += 1;
            }
        }
        if end {
            while b > a && is_js_space(c.at(b - 1)) {
                b -= 1;
            }
        }
        (a, b)
    };
    if a == b {
        return Ok(vm.atoms.empty);
    }
    Ok(vm.substring(s, a, b))
}

fn trim(vm: &mut Vm, this: Value, _args: &[Value]) -> R<Value> {
    trim_impl(vm, this, "trim", true, true)
}
fn trim_start(vm: &mut Vm, this: Value, _args: &[Value]) -> R<Value> {
    trim_impl(vm, this, "trimStart", true, false)
}
fn trim_end(vm: &mut Vm, this: Value, _args: &[Value]) -> R<Value> {
    trim_impl(vm, this, "trimEnd", false, true)
}

fn pad(vm: &mut Vm, this: Value, args: &[Value], at_start: bool) -> R<Value> {
    let s = this_str(vm, this, if at_start { "padStart" } else { "padEnd" })?;
    let max = vm.to_length(arg(args, 0))?;
    let len = vm.str_len(s);
    if max <= len as f64 {
        return Ok(s);
    }
    let f = arg(args, 1);
    let fill = if f == Value::UNDEFINED { vm.new_str(" ") } else { vm.to_string(f)? };
    let fl = vm.str_len(fill);
    if fl == 0 {
        return Ok(s);
    }
    if max > MAX_LEN as f64 {
        return Err(too_long(vm));
    }
    let total = max as usize;
    let mut sb = Sb::with_capacity(total);
    if !at_start {
        sb.push_value(vm, s);
    }
    let fill = vm.flatten(fill);
    {
        let c = vm.flat_chars(fill);
        let mut left = total - len;
        while left > 0 {
            let n = left.min(fl);
            sb.push_chars(&c, 0, n);
            left -= n;
        }
    }
    if at_start {
        sb.push_value(vm, s);
    }
    Ok(sb.finish(vm))
}

fn pad_start(vm: &mut Vm, this: Value, args: &[Value]) -> R<Value> {
    pad(vm, this, args, true)
}
fn pad_end(vm: &mut Vm, this: Value, args: &[Value]) -> R<Value> {
    pad(vm, this, args, false)
}

fn repeat(vm: &mut Vm, this: Value, args: &[Value]) -> R<Value> {
    let s = this_str(vm, this, "repeat")?;
    let n = vm.to_integer_or_infinity(arg(args, 0))?;
    if n < 0.0 || n.is_infinite() {
        let mut t = alloc::string::String::new();
        crate::string::number_to_string(n, &mut t);
        return Err(vm.range_error(&alloc::format!("Invalid count value: {}", t)));
    }
    let len = vm.str_len(s);
    if n == 0.0 || len == 0 {
        return Ok(vm.atoms.empty);
    }
    if n * len as f64 > MAX_LEN as f64 {
        return Err(too_long(vm));
    }
    if n == 1.0 {
        return Ok(s);
    }
    let n = n as usize;
    let s = vm.flatten(s);
    let mut sb = Sb::with_capacity(n * len);
    let c = vm.flat_chars(s);
    for _ in 0..n {
        sb.push_chars(&c, 0, len);
    }
    Ok(sb.finish(vm))
}

fn is_well_formed(vm: &mut Vm, this: Value, _args: &[Value]) -> R<Value> {
    let s = this_str(vm, this, "isWellFormed")?;
    let s = vm.flatten(s);
    Ok(Value::bool(first_lone_surrogate(&vm.flat_chars(s)).is_none()))
}

fn first_lone_surrogate(c: &Chars) -> Option<usize> {
    let Chars::Utf16(u) = c else { return None };
    let n = u.len();
    let mut i = 0;
    while i < n {
        let a = u[i];
        if (0xd800..0xdc00).contains(&a) {
            if i + 1 < n && (0xdc00..0xe000).contains(&u[i + 1]) {
                i += 2;
                continue;
            }
            return Some(i);
        }
        if (0xdc00..0xe000).contains(&a) {
            return Some(i);
        }
        i += 1;
    }
    None
}

fn to_well_formed(vm: &mut Vm, this: Value, _args: &[Value]) -> R<Value> {
    let s = this_str(vm, this, "toWellFormed")?;
    let s = vm.flatten(s);
    let Some(first) = first_lone_surrogate(&vm.flat_chars(s)) else { return Ok(s) };
    let mut v = vm.flat_chars(s).to_vec();
    let n = v.len();
    let mut i = first;
    while i < n {
        let a = v[i];
        if (0xd800..0xdc00).contains(&a) && i + 1 < n && (0xdc00..0xe000).contains(&v[i + 1]) {
            i += 2;
            continue;
        }
        if (0xd800..0xe000).contains(&a) {
            v[i] = 0xfffd;
        }
        i += 1;
    }
    Ok(vm.new_str16(&v))
}

fn this_string_value(vm: &mut Vm, this: Value, name: &str) -> R<Value> {
    if vm.is_string(this) {
        return Ok(this);
    }
    if vm.heap_is_object(this) && vm.obj_kind(this) == ObjKind::Primitive {
        let p = vm.fixed(this, 0);
        if vm.is_string(p) {
            return Ok(p);
        }
    }
    Err(vm.type_error(&alloc::format!("String.prototype.{} requires that 'this' be a String", name)))
}

fn to_string(vm: &mut Vm, this: Value, _args: &[Value]) -> R<Value> {
    this_string_value(vm, this, "toString")
}

fn value_of(vm: &mut Vm, this: Value, _args: &[Value]) -> R<Value> {
    this_string_value(vm, this, "valueOf")
}

fn iterator(vm: &mut Vm, this: Value, _args: &[Value]) -> R<Value> {
    let s = this_str(vm, this, "[Symbol.iterator]")?;
    Ok(super::iterator::string_iterator(vm, s))
}

// ---- split ----

fn split(vm: &mut Vm, this: Value, args: &[Value]) -> R<Value> {
    if this.is_nullish() {
        return Err(vm.type_error("String.prototype.split called on null or undefined"));
    }
    let (sep, limit) = (arg(args, 0), arg(args, 1));
    if vm.heap_is_object(sep) {
        let k = vm.atoms.sym_split;
        let m = get_method(vm, sep, k)?;
        if m != Value::UNDEFINED {
            return vm.call(m, sep, &[this, limit]);
        }
    }
    let s = vm.to_string(this)?;
    let lim = if limit == Value::UNDEFINED { u32::MAX } else { vm.to_uint32(limit)? };
    let r = vm.to_string(sep)?;
    let out = vm.new_array(0);
    if lim == 0 {
        return Ok(out);
    }
    if sep == Value::UNDEFINED {
        vm.array_push(out, s);
        return Ok(out);
    }
    let (s, r) = (vm.flatten(s), vm.flatten(r));
    let (len, rl) = (vm.str_len(s), vm.str_len(r));
    if len == 0 {
        if rl != 0 {
            vm.array_push(out, s);
        }
        return Ok(out);
    }
    if rl == 0 {
        let n = len.min(lim as usize);
        for i in 0..n {
            let c = vm.flat_chars(s).at(i);
            let cs = vm.char_string(c);
            vm.array_push(out, cs);
        }
        return Ok(out);
    }
    let mut p = 0;
    let mut count = 0u32;
    loop {
        let q = {
            let (h, n) = (vm.flat_chars(s), vm.flat_chars(r));
            index_of(&h, &n, p)
        };
        let Some(q) = q else { break };
        let piece = vm.substring(s, p, q);
        vm.array_push(out, piece);
        count += 1;
        if count >= lim {
            return Ok(out);
        }
        p = q + rl;
    }
    let piece = vm.substring(s, p, len);
    vm.array_push(out, piece);
    Ok(out)
}

// ---- 置き換え ----

/// GetSubstitution。s の [pos, end) が一致した部分、caps は捕獲、named は名前から捕獲を引く（なければ undefined）
pub fn substitute<'a>(
    out: &mut Sb,
    tpl: &[u16],
    s: &Chars,
    pos: usize,
    end: usize,
    caps: &[Option<Chars<'a>>],
    named: Option<&(dyn Fn(&[u16]) -> Option<Chars<'a>> + '_)>,
) {
    let m = caps.len();
    let n = tpl.len();
    let dollar = b'$' as u16;
    let mut i = 0;
    while i < n {
        let c = tpl[i];
        if c != dollar || i + 1 >= n {
            out.push(c);
            i += 1;
            continue;
        }
        let d = tpl[i + 1];
        match d {
            0x24 => {
                out.push(dollar);
                i += 2;
            }
            0x26 => {
                out.push_chars(s, pos, end);
                i += 2;
            }
            0x60 => {
                out.push_chars(s, 0, pos);
                i += 2;
            }
            0x27 => {
                out.push_chars(s, end, s.len());
                i += 2;
            }
            0x30..=0x39 => {
                let d1 = (d - 0x30) as usize;
                let mut idx = d1;
                let mut used = 2;
                if i + 2 < n && (0x30..=0x39).contains(&tpl[i + 2]) {
                    let two = d1 * 10 + (tpl[i + 2] - 0x30) as usize;
                    if two >= 1 && two <= m {
                        idx = two;
                        used = 3;
                    }
                }
                if idx >= 1 && idx <= m {
                    if let Some(c) = &caps[idx - 1] {
                        out.push_chars(c, 0, c.len());
                    }
                    i += used;
                } else {
                    out.push(dollar);
                    i += 1;
                }
            }
            0x3c => match named {
                None => {
                    out.push(dollar);
                    i += 1;
                }
                Some(f) => match tpl[i + 2..].iter().position(|&c| c == 0x3e) {
                    None => {
                        out.push(dollar);
                        i += 1;
                    }
                    Some(j) => {
                        if let Some(c) = f(&tpl[i + 2..i + 2 + j]) {
                            out.push_chars(&c, 0, c.len());
                        }
                        i += 3 + j;
                    }
                },
            },
            _ => {
                out.push(dollar);
                i += 1;
            }
        }
    }
}

// A literal template can borrow its existing string. Only GetSubstitution
// needs an owned UTF-16 template.
fn replacement_template(vm: &mut Vm, rv: Value) -> (Value, Option<Vec<u16>>) {
    let rv = vm.flatten(rv);
    let chars = vm.flat_chars(rv);
    let has_dollar = match &chars {
        Chars::Latin1(b) => b.contains(&b'$'),
        Chars::Utf16(u) => u.contains(&(b'$' as u16)),
    };
    (rv, has_dollar.then(|| chars.to_vec()))
}

/// 文字列の置き換えを positions（一致の開始位置）について行う
fn replace_positions(vm: &mut Vm, s: Value, pat: Value, rv: Value, functional: bool, positions: &[usize]) -> R<Value> {
    let (slen, plen) = (vm.str_len(s), vm.str_len(pat));
    let (rv, tpl) = if functional { (rv, None) } else { replacement_template(vm, rv) };
    let mut sb = Sb::with_capacity(slen);
    let mut last = 0;
    for &p in positions {
        {
            let c = vm.flat_chars(s);
            sb.push_chars(&c, last, p);
        }
        if functional {
            let r = vm.call(rv, Value::UNDEFINED, &[pat, Value::smi(p as i32), s])?;
            let r = vm.to_string(r)?;
            sb.push_value(vm, r);
        } else if let Some(tpl) = tpl.as_deref() {
            let c = vm.flat_chars(s);
            substitute(&mut sb, tpl, &c, p, p + plen, &[], None);
        } else {
            let c = vm.flat_chars(rv);
            sb.push_chars(&c, 0, c.len());
        }
        last = p + plen;
        if sb.len() > MAX_LEN {
            return Err(too_long(vm));
        }
    }
    {
        let c = vm.flat_chars(s);
        sb.push_chars(&c, last, slen);
    }
    Ok(sb.finish(vm))
}

fn replace(vm: &mut Vm, this: Value, args: &[Value]) -> R<Value> {
    if this.is_nullish() {
        return Err(vm.type_error("String.prototype.replace called on null or undefined"));
    }
    let (search, rv) = (arg(args, 0), arg(args, 1));
    if vm.heap_is_object(search) {
        let k = vm.atoms.sym_replace;
        let m = get_method(vm, search, k)?;
        if m != Value::UNDEFINED {
            return vm.call(m, search, &[this, rv]);
        }
    }
    let s = vm.to_string(this)?;
    let pat = vm.to_string(search)?;
    let functional = vm.is_callable(rv);
    let rv = if functional { rv } else { vm.to_string(rv)? };
    let (s, pat) = (vm.flatten(s), vm.flatten(pat));
    let pos = {
        let (h, n) = (vm.flat_chars(s), vm.flat_chars(pat));
        index_of(&h, &n, 0)
    };
    let Some(pos) = pos else { return Ok(s) };
    replace_positions(vm, s, pat, rv, functional, &[pos])
}

fn replace_all(vm: &mut Vm, this: Value, args: &[Value]) -> R<Value> {
    if this.is_nullish() {
        return Err(vm.type_error("String.prototype.replaceAll called on null or undefined"));
    }
    let (search, rv) = (arg(args, 0), arg(args, 1));
    if vm.heap_is_object(search) {
        if is_regexp(vm, search)? {
            let fk = vm.key_from_str("flags");
            let flags = vm.get(search, fk, search)?;
            if flags.is_nullish() {
                return Err(vm.type_error("String.prototype.replaceAll called on null or undefined"));
            }
            let flags = vm.to_string(flags)?;
            let has_g = vm.chars(flags).to_vec().contains(&(b'g' as u16));
            if !has_g {
                return Err(vm.type_error("replaceAll must be called with a global RegExp"));
            }
        }
        let k = vm.atoms.sym_replace;
        let m = get_method(vm, search, k)?;
        if m != Value::UNDEFINED {
            return vm.call(m, search, &[this, rv]);
        }
    }
    let s = vm.to_string(this)?;
    let pat = vm.to_string(search)?;
    let functional = vm.is_callable(rv);
    let rv = if functional { rv } else { vm.to_string(rv)? };
    let (s, pat) = (vm.flatten(s), vm.flatten(pat));
    let plen = vm.str_len(pat);
    let adv = plen.max(1);
    let mut positions = Vec::new();
    {
        let (h, n) = (vm.flat_chars(s), vm.flat_chars(pat));
        let mut from = 0;
        while let Some(p) = index_of(&h, &n, from) {
            positions.push(p);
            from = p + adv;
        }
    }
    if positions.is_empty() {
        return Ok(s);
    }
    replace_positions(vm, s, pat, rv, functional, &positions)
}

// ---- match・matchAll・search ----

fn match_(vm: &mut Vm, this: Value, args: &[Value]) -> R<Value> {
    if this.is_nullish() {
        return Err(vm.type_error("String.prototype.match called on null or undefined"));
    }
    let re = arg(args, 0);
    if vm.heap_is_object(re) {
        let k = vm.atoms.sym_match;
        let m = get_method(vm, re, k)?;
        if m != Value::UNDEFINED {
            return vm.call(m, re, &[this]);
        }
    }
    let s = vm.to_string(this)?;
    let rx = super::regexp::regexp_create(vm, re, Value::UNDEFINED)?;
    let k = vm.atoms.sym_match;
    let m = vm.get(rx, k, rx)?;
    vm.call(m, rx, &[s])
}

fn match_all(vm: &mut Vm, this: Value, args: &[Value]) -> R<Value> {
    if this.is_nullish() {
        return Err(vm.type_error("String.prototype.matchAll called on null or undefined"));
    }
    let re = arg(args, 0);
    if vm.heap_is_object(re) {
        if is_regexp(vm, re)? {
            let fk = vm.key_from_str("flags");
            let flags = vm.get(re, fk, re)?;
            if flags.is_nullish() {
                return Err(vm.type_error("String.prototype.matchAll called on null or undefined"));
            }
            let flags = vm.to_string(flags)?;
            if !vm.chars(flags).to_vec().contains(&(b'g' as u16)) {
                return Err(vm.type_error("String.prototype.matchAll called with a non-global RegExp argument"));
            }
        }
        let k = vm.atoms.sym_match_all;
        let m = get_method(vm, re, k)?;
        if m != Value::UNDEFINED {
            return vm.call(m, re, &[this]);
        }
    }
    let s = vm.to_string(this)?;
    let g = vm.new_str("g");
    let rx = super::regexp::regexp_create(vm, re, g)?;
    let k = vm.atoms.sym_match_all;
    let m = vm.get(rx, k, rx)?;
    vm.call(m, rx, &[s])
}

fn search(vm: &mut Vm, this: Value, args: &[Value]) -> R<Value> {
    if this.is_nullish() {
        return Err(vm.type_error("String.prototype.search called on null or undefined"));
    }
    let re = arg(args, 0);
    if vm.heap_is_object(re) {
        let k = vm.atoms.sym_search;
        let m = get_method(vm, re, k)?;
        if m != Value::UNDEFINED {
            return vm.call(m, re, &[this]);
        }
    }
    let s = vm.to_string(this)?;
    let rx = super::regexp::regexp_create(vm, re, Value::UNDEFINED)?;
    let k = vm.atoms.sym_search;
    let m = vm.get(rx, k, rx)?;
    vm.call(m, rx, &[s])
}
