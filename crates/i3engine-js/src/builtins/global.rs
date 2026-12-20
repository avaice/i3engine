//! 大域の関数と console

use super::{arg, closure, data, method};
use crate::heap::Kind;
use crate::interp::Job;
use crate::object::R;
use crate::shape::{self, ACCESSOR, ENUMERABLE, ObjKind};
use crate::value::Value;
use crate::vm::Vm;
use alloc::string::String;
use alloc::vec::Vec;

pub fn init(vm: &mut Vm) {
    let g = vm.global;
    let nan = vm.number(f64::NAN);
    super::constant(vm, g, "NaN", nan);
    let inf = vm.number(f64::INFINITY);
    super::constant(vm, g, "Infinity", inf);
    super::constant(vm, g, "undefined", Value::UNDEFINED);

    // Number.parseInt / parseFloat と同じ関数
    let nk = vm.key_from_str("Number");
    if let Ok(n) = vm.get(g, nk, g) {
        for name in ["parseInt", "parseFloat"] {
            let k = vm.key_from_str(name);
            if let Ok(f) = vm.get(n, k, n) {
                vm.put_str(g, name, f, shape::WRITABLE | shape::CONFIGURABLE);
            }
        }
    }
    method(vm, g, "isNaN", 1, is_nan);
    method(vm, g, "isFinite", 1, is_finite);
    method(vm, g, "encodeURI", 1, encode_uri);
    method(vm, g, "encodeURIComponent", 1, encode_uri_component);
    method(vm, g, "decodeURI", 1, decode_uri);
    method(vm, g, "decodeURIComponent", 1, decode_uri_component);
    method(vm, g, "escape", 1, escape);
    method(vm, g, "unescape", 1, unescape);
    method(vm, g, "queueMicrotask", 1, queue_microtask);

    // console。状態（group の深さ、タイマー、カウンタ）は data のオブジェクトに持つ
    let op = vm.intr.object_proto;
    let console = vm.new_plain_with(op, 0);
    vm.put_str(g, "console", console, shape::WRITABLE | shape::CONFIGURABLE);
    let state = vm.new_plain_with(op, 3);
    vm.roots.push(state);
    let times = vm.new_plain_with(op, 0);
    vm.put_str(state, "times", times, shape::DEFAULT);
    let counts = vm.new_plain_with(op, 0);
    vm.put_str(state, "counts", counts, shape::DEFAULT);
    vm.put_str(state, "depth", Value::smi(0), shape::DEFAULT);
    macro_rules! cm {
        ($name:expr, $len:expr, $f:expr) => {{
            let f = closure(vm, $name, $len, $f, state);
            vm.put_str(console, $name, f, shape::WRITABLE | shape::CONFIGURABLE | ENUMERABLE);
        }};
    }
    cm!("log", 0, log);
    cm!("info", 0, log);
    cm!("debug", 0, log);
    cm!("warn", 0, warn);
    cm!("error", 0, error);
    cm!("table", 1, table);
    cm!("group", 0, group);
    cm!("groupCollapsed", 0, group);
    cm!("groupEnd", 0, group_end);
    cm!("time", 0, time);
    cm!("timeEnd", 0, time_end);
    cm!("timeLog", 0, time_log);
    cm!("trace", 0, trace);
    cm!("assert", 0, assert);
    cm!("dir", 0, dir);
    cm!("count", 0, count);
    cm!("countReset", 0, count_reset);
    vm.roots.pop();
}

// ---- isNaN など ----

fn is_nan(vm: &mut Vm, _this: Value, args: &[Value]) -> R<Value> {
    let x = vm.to_number(arg(args, 0))?;
    Ok(Value::bool(x.is_nan()))
}

fn is_finite(vm: &mut Vm, _this: Value, args: &[Value]) -> R<Value> {
    let x = vm.to_number(arg(args, 0))?;
    Ok(Value::bool(x.is_finite()))
}

fn queue_microtask(vm: &mut Vm, _this: Value, args: &[Value]) -> R<Value> {
    let f = arg(args, 0);
    if !vm.is_callable(f) {
        return Err(vm.type_error("Failed to execute 'queueMicrotask' on 'Window': parameter 1 is not of type 'Function'."));
    }
    vm.jobs.push_back(Job::Call { f, this: Value::UNDEFINED, args: [Value::UNDEFINED, Value::UNDEFINED], argc: 0 });
    Ok(Value::UNDEFINED)
}

// ---- URI ----

fn uri_error(vm: &mut Vm) -> Value {
    let p = vm.intr.uri_error_proto;
    vm.make_error(p, "URI malformed")
}

const URI_UNRESERVED_MARKS: &[u8] = b"-_.!~*'()";
const URI_RESERVED: &[u8] = b";/?:@&=+$,#";

fn uri_literal(b: u8, extra: &[u8]) -> bool {
    b.is_ascii_alphanumeric() || URI_UNRESERVED_MARKS.contains(&b) || extra.contains(&b)
}

fn encode(vm: &mut Vm, v: Value, extra: &[u8]) -> R<Value> {
    let s = vm.to_string(v)?;
    let c = vm.chars(s);
    let first = match &c {
        crate::string::Chars::Latin1(b) => b.iter().position(|&u| !uri_literal(u, extra)),
        crate::string::Chars::Utf16(u) => u.iter().position(|&u| u >= 128 || !uri_literal(u as u8, extra)),
    };
    let Some(mut i) = first else { return Ok(s) };
    let n = c.len();
    let mut out: Vec<u8> = Vec::with_capacity(n);
    out.extend((0..i).map(|k| c.at(k) as u8));
    let mut bad = false;
    while i < n {
        let u = c.at(i);
        if u < 128 && uri_literal(u as u8, extra) {
            out.push(u as u8);
            i += 1;
            continue;
        }
        let cp: u32 = if (0xdc00..0xe000).contains(&u) {
            bad = true;
            break;
        } else if (0xd800..0xdc00).contains(&u) {
            i += 1;
            if i >= n || !(0xdc00..0xe000).contains(&c.at(i)) {
                bad = true;
                break;
            }
            0x10000 + (((u as u32) - 0xd800) << 10) + (c.at(i) as u32 - 0xdc00)
        } else {
            u as u32
        };
        i += 1;
        let mut buf = [0u8; 4];
        let ch = char::from_u32(cp).unwrap();
        for &b in ch.encode_utf8(&mut buf).as_bytes() {
            out.push(b'%');
            out.push(b"0123456789ABCDEF"[(b >> 4) as usize]);
            out.push(b"0123456789ABCDEF"[(b & 15) as usize]);
        }
    }
    if bad {
        return Err(uri_error(vm));
    }
    Ok(vm.new_latin1(&out))
}

fn encode_uri(vm: &mut Vm, _this: Value, args: &[Value]) -> R<Value> {
    encode(vm, arg(args, 0), URI_RESERVED)
}

fn encode_uri_component(vm: &mut Vm, _this: Value, args: &[Value]) -> R<Value> {
    encode(vm, arg(args, 0), &[])
}

fn hex(u: u16) -> Option<u32> {
    if u < 128 { (u as u8 as char).to_digit(16) } else { None }
}

fn decode(vm: &mut Vm, v: Value, preserve: &[u8]) -> R<Value> {
    let s = vm.to_string(v)?;
    let c = vm.chars(s);
    let first = match &c {
        crate::string::Chars::Latin1(b) => b.iter().position(|&u| u == b'%'),
        crate::string::Chars::Utf16(u) => u.iter().position(|&u| u == u16::from(b'%')),
    };
    let Some(mut i) = first else { return Ok(s) };
    let n = c.len();
    let mut out: Vec<u16> = Vec::with_capacity(n);
    out.extend((0..i).map(|k| c.at(k)));
    let mut bad = false;
    'outer: while i < n {
        let u = c.at(i);
        if u != b'%' as u16 {
            out.push(u);
            i += 1;
            continue;
        }
        let start = i;
        let byte = |i: usize| -> Option<u8> {
            if i + 2 < n + 0 && c.at(i) == b'%' as u16 {
                Some((hex(c.at(i + 1))? * 16 + hex(c.at(i + 2))?) as u8)
            } else {
                None
            }
        };
        let Some(b) = byte(i) else {
            bad = true;
            break;
        };
        i += 3;
        if b < 0x80 {
            if preserve.contains(&b) {
                for k in start..i {
                    out.push(c.at(k));
                }
            } else {
                out.push(b as u16);
            }
            continue;
        }
        let len = if b & 0xe0 == 0xc0 {
            2
        } else if b & 0xf0 == 0xe0 {
            3
        } else if b & 0xf8 == 0xf0 {
            4
        } else {
            bad = true;
            break;
        };
        let mut bytes = [b, 0, 0, 0];
        for k in 1..len {
            match byte(i) {
                Some(x) if x & 0xc0 == 0x80 => bytes[k] = x,
                _ => {
                    bad = true;
                    break 'outer;
                }
            }
            i += 3;
        }
        match core::str::from_utf8(&bytes[..len]) {
            Ok(t) => {
                let ch = t.chars().next().unwrap();
                let mut buf = [0u16; 2];
                out.extend_from_slice(ch.encode_utf16(&mut buf));
            }
            Err(_) => {
                bad = true;
                break;
            }
        }
    }
    if bad {
        return Err(uri_error(vm));
    }
    Ok(vm.new_str16(&out))
}

fn decode_uri(vm: &mut Vm, _this: Value, args: &[Value]) -> R<Value> {
    decode(vm, arg(args, 0), URI_RESERVED)
}

fn decode_uri_component(vm: &mut Vm, _this: Value, args: &[Value]) -> R<Value> {
    decode(vm, arg(args, 0), &[])
}

fn escape(vm: &mut Vm, _this: Value, args: &[Value]) -> R<Value> {
    let s = vm.to_string(arg(args, 0))?;
    let c = vm.chars(s);
    let mut out = String::new();
    for i in 0..c.len() {
        let u = c.at(i);
        if u < 128 && ((u as u8).is_ascii_alphanumeric() || b"@*_+-./".contains(&(u as u8))) {
            out.push(u as u8 as char);
        } else if u < 256 {
            out.push_str(&alloc::format!("%{:02X}", u));
        } else {
            out.push_str(&alloc::format!("%u{:04X}", u));
        }
    }
    Ok(vm.new_str(&out))
}

fn unescape(vm: &mut Vm, _this: Value, args: &[Value]) -> R<Value> {
    let s = vm.to_string(arg(args, 0))?;
    let c = vm.chars(s);
    let n = c.len();
    let mut out: Vec<u16> = Vec::with_capacity(n);
    let mut i = 0;
    while i < n {
        let u = c.at(i);
        if u == b'%' as u16 {
            if i + 5 < n + 0 && c.at(i + 1) == b'u' as u16 {
                let h: Option<u32> = (2..6).try_fold(0u32, |a, k| hex(c.at(i + k)).map(|d| a * 16 + d));
                if let Some(h) = h {
                    out.push(h as u16);
                    i += 6;
                    continue;
                }
            }
            if i + 2 < n {
                if let (Some(a), Some(b)) = (hex(c.at(i + 1)), hex(c.at(i + 2))) {
                    out.push((a * 16 + b) as u16);
                    i += 3;
                    continue;
                }
            }
        }
        out.push(u);
        i += 1;
    }
    Ok(vm.new_str16(&out))
}

// ---- console の表示 ----

const MAX_DEPTH: u32 = 2;
const MAX_ITEMS: usize = 100;

struct Inspect {
    seen: Vec<Value>,
    circular: Vec<Value>,
}

fn is_ident(s: &str) -> bool {
    let mut it = s.chars();
    match it.next() {
        Some(c) if c.is_ascii_alphabetic() || c == '_' || c == '$' => {}
        _ => return false,
    }
    it.all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '$')
}

fn quote(s: &str) -> String {
    let q = if !s.contains('\'') {
        '\''
    } else if !s.contains('"') {
        '"'
    } else if !s.contains('`') {
        '`'
    } else {
        '\''
    };
    let mut o = String::new();
    o.push(q);
    for ch in s.chars() {
        match ch {
            '\n' => o.push_str("\\n"),
            '\t' => o.push_str("\\t"),
            '\r' => o.push_str("\\r"),
            '\\' => o.push_str("\\\\"),
            c if c == q => {
                o.push('\\');
                o.push(c);
            }
            c if (c as u32) < 0x20 => o.push_str(&alloc::format!("\\x{:02X}", c as u32)),
            c => o.push(c),
        }
    }
    o.push(q);
    o
}

fn num_text(x: f64) -> String {
    if x == 0.0 && x.is_sign_negative() {
        return String::from("-0");
    }
    let mut s = String::new();
    crate::string::number_to_string(x, &mut s);
    s
}

fn ctor_name(vm: &mut Vm, o: Value) -> Option<String> {
    let mut cur = o;
    for _ in 0..100 {
        let ck = vm.atoms.constructor;
        if let Ok(Some(d)) = vm.get_own_property(cur, ck) {
            if let Some(f) = d.value {
                if vm.is_callable(f) {
                    let n = vm.function_name(f);
                    if vm.is_string(n) {
                        let t = vm.to_rust(n);
                        if !t.is_empty() {
                            return Some(t);
                        }
                    }
                }
            }
        }
        cur = vm.get_prototype_of(cur).ok()?;
        if cur == Value::NULL {
            return None;
        }
    }
    None
}

impl Inspect {
    fn value(&mut self, vm: &mut Vm, v: Value, depth: u32, top: bool) -> String {
        if v.is_smi() {
            return num_text(v.as_smi() as f64);
        }
        match v {
            Value::UNDEFINED => return String::from("undefined"),
            Value::NULL => return String::from("null"),
            Value::TRUE => return String::from("true"),
            Value::FALSE => return String::from("false"),
            _ => {}
        }
        match vm.heap.kind(v) {
            Kind::Number => num_text(vm.num(v)),
            Kind::Str1 | Kind::Str2 | Kind::Cons => {
                let t = vm.to_rust(v);
                if top { t } else { quote(&t) }
            }
            Kind::BigInt => {
                let s = super::bigint::to_string(vm, v, 10);
                alloc::format!("{}n", vm.to_rust(s))
            }
            Kind::Symbol => self.symbol(vm, v),
            Kind::Object => self.object(vm, v, depth),
            _ => String::from("?"),
        }
    }

    fn symbol(&mut self, vm: &mut Vm, v: Value) -> String {
        let d = vm.heap.rv(v.off() + 4);
        if vm.is_string(d) { alloc::format!("Symbol({})", vm.to_rust(d)) } else { String::from("Symbol()") }
    }

    fn key_text(&mut self, vm: &mut Vm, k: Value) -> String {
        if vm.is_symbol(k) {
            return alloc::format!("[{}]", self.symbol(vm, k));
        }
        let s = vm.key_to_string(k);
        let t = vm.to_rust(s);
        if is_ident(&t) || (k.is_smi()) { t } else { quote(&t) }
    }

    fn object(&mut self, vm: &mut Vm, o: Value, depth: u32) -> String {
        let kind = vm.obj_kind(o);
        if kind == ObjKind::Error {
            let t = vm.error_text(o);
            return if depth == 0 { t } else { alloc::format!("[{}]", t) };
        }
        if let Some(i) = self.seen.iter().position(|&x| x == o) {
            if !self.circular.contains(&o) {
                self.circular.push(o);
            }
            let _ = i;
            let n = self.circular.iter().position(|&x| x == o).unwrap() + 1;
            return alloc::format!("[Circular *{}]", n);
        }
        let callable = vm.is_callable(o);
        let name = ctor_name(vm, o);
        let tag = {
            let k = vm.atoms.sym_to_string_tag;
            match vm.get(o, k, o) {
                Ok(t) if vm.is_string(t) => Some(vm.to_rust(t)),
                _ => None,
            }
        };
        // 前置き
        let mut prefix = String::new();
        let mut items: Vec<String> = Vec::new();
        let (mut open, mut close) = ('{', '}');
        let mut skip_index_keys = false;
        let mut base: Option<String> = None;
        match kind {
            ObjKind::Array => {
                open = '[';
                close = ']';
                skip_index_keys = true;
                if name.as_deref() != Some("Array") {
                    if let Some(n) = &name {
                        prefix = alloc::format!("{}({}) ", n, vm.array_length(o));
                    }
                }
            }
            _ if callable => {
                let n = vm.function_name(o);
                let n = if vm.is_string(n) { vm.to_rust(n) } else { String::new() };
                let mut kindname = "Function";
                let mut is_class = false;
                if kind == ObjKind::Function {
                    let code = vm.fixed(o, 0);
                    let fl = vm.code_flags(code);
                    if fl & crate::bytecode::CLASS_CTOR != 0 {
                        is_class = true;
                    } else if fl & crate::bytecode::ASYNC != 0 && fl & crate::bytecode::GENERATOR != 0 {
                        kindname = "AsyncGeneratorFunction";
                    } else if fl & crate::bytecode::ASYNC != 0 {
                        kindname = "AsyncFunction";
                    } else if fl & crate::bytecode::GENERATOR != 0 {
                        kindname = "GeneratorFunction";
                    }
                }
                base = Some(if is_class {
                    if n.is_empty() { String::from("[class (anonymous)]") } else { alloc::format!("[class {}]", n) }
                } else if n.is_empty() {
                    alloc::format!("[{} (anonymous)]", kindname)
                } else {
                    alloc::format!("[{}: {}]", kindname, n)
                });
            }
            ObjKind::Date => {
                let t = super::date::time_of(vm, o);
                base = Some(super::date::iso_string(t).unwrap_or_else(|| String::from("Invalid Date")));
            }
            ObjKind::RegExp => {
                base = Some(match vm.to_string(o) {
                    Ok(s) => vm.to_rust(s),
                    Err(_) => String::from("/(?:)/"),
                });
            }
            ObjKind::Primitive => {
                let p = vm.fixed(o, 0);
                let (tn, text) = if vm.is_string(p) {
                    ("String", quote(&vm.to_rust(p)))
                } else if p == Value::TRUE || p == Value::FALSE {
                    ("Boolean", if p == Value::TRUE { "true".into() } else { "false".into() })
                } else if vm.is_number(p) {
                    ("Number", num_text(vm.num(p)))
                } else if vm.is_symbol(p) {
                    ("Symbol", self.symbol(vm, p))
                } else {
                    let s = super::bigint::to_string(vm, p, 10);
                    ("BigInt", alloc::format!("{}n", vm.to_rust(s)))
                };
                base = Some(alloc::format!("[{}: {}]", tn, text));
            }
            ObjKind::Promise => {
                let st = vm.fixed(o, 0);
                let r = vm.fixed(o, 1);
                if st == Value::smi(0) {
                    items.push(String::from("<pending>"));
                } else {
                    self.seen.push(o);
                    let t = self.value(vm, r, depth + 1, false);
                    self.seen.pop();
                    items.push(if st == Value::smi(2) { alloc::format!("<rejected> {}", t) } else { t });
                }
                prefix = String::from("Promise ");
            }
            ObjKind::Map | ObjKind::Set => {
                let is_map = kind == ObjKind::Map;
                let sk = vm.key_from_str("size");
                let size = vm.get(o, sk, o).ok().map(|s| if vm.is_number(s) { vm.num(s) as i64 } else { 0 }).unwrap_or(0);
                prefix = alloc::format!("{}({}) ", if is_map { "Map" } else { "Set" }, size);
                if depth > MAX_DEPTH {
                    return alloc::format!("[{}]", if is_map { "Map" } else { "Set" });
                }
                self.seen.push(o);
                if let Ok(list) = super::iterator::iterable_to_list(vm, o) {
                    let n = vm.roots.len();
                    vm.roots.extend_from_slice(&list);
                    for (i, &e) in list.iter().enumerate() {
                        if i >= MAX_ITEMS {
                            items.push(alloc::format!("... {} more items", list.len() - i));
                            break;
                        }
                        if is_map {
                            let kk = vm.get_v(e, Value::smi(0)).unwrap_or(Value::UNDEFINED);
                            let vv = vm.get_v(e, Value::smi(1)).unwrap_or(Value::UNDEFINED);
                            let a = self.value(vm, kk, depth + 1, false);
                            let b = self.value(vm, vv, depth + 1, false);
                            items.push(alloc::format!("{} => {}", a, b));
                        } else {
                            items.push(self.value(vm, e, depth + 1, false));
                        }
                    }
                    vm.roots.truncate(n);
                }
                self.seen.pop();
            }
            ObjKind::WeakMap | ObjKind::WeakSet | ObjKind::WeakRef => {
                items.push(String::from("<items unknown>"));
                prefix = alloc::format!("{} ", name.clone().unwrap_or_default());
            }
            ObjKind::TypedArray => {
                open = '[';
                close = ']';
                skip_index_keys = true;
                let lk = vm.atoms.length;
                let len = vm.get(o, lk, o).ok().map(|l| vm.num(l) as u32).unwrap_or(0);
                prefix = alloc::format!("{}({}) ", name.clone().unwrap_or_default(), len);
                for i in 0..len.min(MAX_ITEMS as u32) {
                    let e = vm.get(o, Value::smi(i as i32), o).unwrap_or(Value::UNDEFINED);
                    items.push(self.value(vm, e, depth + 1, false));
                }
                if len as usize > MAX_ITEMS {
                    items.push(alloc::format!("... {} more items", len as usize - MAX_ITEMS));
                }
            }
            _ => {
                let proto = vm.get_prototype_of(o).unwrap_or(Value::NULL);
                match &name {
                    None if proto == Value::NULL => prefix = String::from("[Object: null prototype] "),
                    Some(n) if n != "Object" => prefix = alloc::format!("{} ", n),
                    _ => {}
                }
                if let Some(t) = &tag {
                    if Some(t) != name.as_ref() {
                        let p = prefix.trim_end();
                        prefix = if p.is_empty() { alloc::format!("Object [{}] ", t) } else { alloc::format!("{} [{}] ", p, t) };
                    }
                }
            }
        }
        if depth > MAX_DEPTH {
            return match kind {
                ObjKind::Array => String::from("[Array]"),
                _ if base.is_some() => base.unwrap(),
                _ => alloc::format!("[{}]", name.unwrap_or_else(|| String::from("Object"))),
            };
        }
        self.seen.push(o);
        // 配列の要素
        if kind == ObjKind::Array {
            let len = vm.array_length(o);
            let mut i = 0u32;
            let mut shown = 0usize;
            while i < len {
                if shown >= MAX_ITEMS {
                    items.push(alloc::format!("... {} more item{}", len - i, if len - i > 1 { "s" } else { "" }));
                    break;
                }
                let k = Value::smi(i as i32);
                let has = vm.get_own_property(o, k).ok().flatten();
                match has {
                    None => {
                        let mut j = i;
                        while j < len && vm.get_own_property(o, Value::smi(j as i32)).ok().flatten().is_none() {
                            j += 1;
                        }
                        items.push(alloc::format!("<{} empty item{}>", j - i, if j - i > 1 { "s" } else { "" }));
                        i = j;
                    }
                    Some(d) => {
                        let t = if d.is_accessor() {
                            String::from("[Getter/Setter]")
                        } else {
                            self.value(vm, d.value.unwrap_or(Value::UNDEFINED), depth + 1, false)
                        };
                        items.push(t);
                        i += 1;
                    }
                }
                shown += 1;
            }
        }
        // 名前つきのプロパティ
        let keys = if kind == ObjKind::Proxy { None } else { vm.own_keys(o).ok() };
        if let Some(keys) = keys {
            let n = vm.roots.len();
            vm.roots.push(keys);
            let count = vm.array_len(keys);
            for i in 0..count {
                let k = vm.array_get(keys, i);
                if skip_index_keys && k.is_smi() {
                    continue;
                }
                if kind == ObjKind::TypedArray && k.is_smi() {
                    continue;
                }
                let Ok(Some(d)) = vm.get_own_property(o, k) else { continue };
                if d.enumerable != Some(true) {
                    continue;
                }
                if kind == ObjKind::Primitive && k == vm.atoms.length {
                    continue;
                }
                let kt = self.key_text(vm, k);
                let vt = if d.is_accessor() {
                    let g = d.get.map(|g| g != Value::UNDEFINED).unwrap_or(false);
                    let s = d.set.map(|s| s != Value::UNDEFINED).unwrap_or(false);
                    String::from(match (g, s) {
                        (true, true) => "[Getter/Setter]",
                        (true, false) => "[Getter]",
                        _ => "[Setter]",
                    })
                } else {
                    self.value(vm, d.value.unwrap_or(Value::UNDEFINED), depth + 1, false)
                };
                items.push(alloc::format!("{}: {}", kt, vt));
            }
            vm.roots.truncate(n);
        }
        self.seen.pop();
        let _ = ACCESSOR;
        let mut s = String::new();
        if let Some(b) = base {
            s.push_str(&b);
            if !items.is_empty() {
                s.push_str(" {");
                s.push_str(&items.join(", "));
                s.push('}');
            }
        } else {
            s.push_str(&prefix);
            s.push(open);
            s.push_str(&items.join(", "));
            s.push(close);
        }
        if let Some(i) = self.circular.iter().position(|&x| x == o) {
            s = alloc::format!("<ref *{}> {}", i + 1, s);
        }
        s
    }
}

pub fn inspect(vm: &mut Vm, v: Value, top: bool) -> String {
    let mut ins = Inspect { seen: Vec::new(), circular: Vec::new() };
    ins.value(vm, v, 0, top)
}

/// console.log の書式（%s などと、残りの引数）
fn format_args(vm: &mut Vm, args: &[Value]) -> String {
    let mut s = String::new();
    let mut rest = 0;
    if let Some(&f) = args.first() {
        if vm.is_string(f) && args.len() > 1 {
            let fmt = vm.to_rust(f);
            if fmt.contains('%') {
                let mut ai = 1;
                let mut it = fmt.chars().peekable();
                while let Some(c) = it.next() {
                    if c != '%' {
                        s.push(c);
                        continue;
                    }
                    let Some(&n) = it.peek() else {
                        s.push('%');
                        break;
                    };
                    if n == '%' {
                        it.next();
                        s.push('%');
                        continue;
                    }
                    if !matches!(n, 's' | 'd' | 'i' | 'f' | 'j' | 'o' | 'O' | 'c') || ai >= args.len() {
                        s.push('%');
                        continue;
                    }
                    it.next();
                    let a = args[ai];
                    ai += 1;
                    match n {
                        's' => {
                            if vm.heap_is_object(a) {
                                let t = inspect(vm, a, false);
                                s.push_str(&t);
                            } else if vm.is_symbol(a) {
                                s.push_str(&inspect(vm, a, false));
                            } else if vm.kind_of(a) == Kind::BigInt {
                                s.push_str(&inspect(vm, a, false));
                            } else {
                                s.push_str(&inspect(vm, a, true));
                            }
                        }
                        'd' | 'i' | 'f' => {
                            if vm.heap_is_object(a) || vm.is_symbol(a) {
                                s.push_str("NaN");
                            } else if vm.kind_of(a) == Kind::BigInt {
                                s.push_str(&inspect(vm, a, false));
                            } else {
                                let x = vm.to_number(a).unwrap_or(f64::NAN);
                                let x = if n == 'i' { libm::trunc(x) } else { x };
                                s.push_str(&num_text(x));
                            }
                        }
                        'j' => match super::json::stringify_value(vm, a) {
                            Ok(Some(t)) => s.push_str(&t),
                            Ok(None) => s.push_str("undefined"),
                            Err(_) => s.push_str("[Circular]"),
                        },
                        'c' => {}
                        _ => s.push_str(&inspect(vm, a, false)),
                    }
                }
                rest = ai;
            }
        }
    }
    for (i, &a) in args.iter().enumerate().skip(rest) {
        if i > 0 {
            s.push(' ');
        }
        let t = inspect(vm, a, true);
        s.push_str(&t);
    }
    s
}

fn state_depth(vm: &mut Vm) -> i32 {
    let st = data(vm);
    let k = vm.key_from_str("depth");
    match vm.get(st, k, st) {
        Ok(v) if v.is_smi() => v.as_smi(),
        _ => 0,
    }
}

fn set_state_depth(vm: &mut Vm, d: i32) {
    let st = data(vm);
    let k = vm.key_from_str("depth");
    let _ = vm.put_value(st, k, Value::smi(d.max(0)), false);
}

fn emit(vm: &mut Vm, level: u8, text: &str) {
    let d = state_depth(vm);
    let out = if d > 0 {
        let pad: String = core::iter::repeat("  ").take(d as usize).collect();
        let mut o = String::new();
        for (i, line) in text.split('\n').enumerate() {
            if i > 0 {
                o.push('\n');
            }
            o.push_str(&pad);
            o.push_str(line);
        }
        o
    } else {
        String::from(text)
    };
    if let Some(h) = vm.host.as_mut() {
        h.console(level, &out);
    }
}

fn print(vm: &mut Vm, level: u8, args: &[Value]) -> R<Value> {
    let s = format_args(vm, args);
    emit(vm, level, &s);
    Ok(Value::UNDEFINED)
}

fn log(vm: &mut Vm, _this: Value, args: &[Value]) -> R<Value> {
    print(vm, 0, args)
}
fn warn(vm: &mut Vm, _this: Value, args: &[Value]) -> R<Value> {
    print(vm, 1, args)
}
fn error(vm: &mut Vm, _this: Value, args: &[Value]) -> R<Value> {
    print(vm, 2, args)
}

fn dir(vm: &mut Vm, _this: Value, args: &[Value]) -> R<Value> {
    let s = inspect(vm, arg(args, 0), false);
    let s = if vm.is_string(arg(args, 0)) { inspect(vm, arg(args, 0), false) } else { s };
    emit(vm, 0, &s);
    Ok(Value::UNDEFINED)
}

fn group(vm: &mut Vm, _this: Value, args: &[Value]) -> R<Value> {
    if !args.is_empty() {
        print(vm, 0, args)?;
    }
    let d = state_depth(vm);
    set_state_depth(vm, d + 1);
    Ok(Value::UNDEFINED)
}

fn group_end(vm: &mut Vm, _this: Value, _args: &[Value]) -> R<Value> {
    let d = state_depth(vm);
    set_state_depth(vm, d - 1);
    Ok(Value::UNDEFINED)
}

fn label_of(vm: &mut Vm, args: &[Value]) -> R<Value> {
    let a = arg(args, 0);
    if a == Value::UNDEFINED {
        return Ok(vm.new_str("default"));
    }
    let s = vm.to_string(a)?;
    Ok(vm.intern(s))
}

fn sub_object(vm: &mut Vm, name: &str) -> Value {
    let st = data(vm);
    let k = vm.key_from_str(name);
    vm.get(st, k, st).unwrap_or(Value::UNDEFINED)
}

fn time(vm: &mut Vm, _this: Value, args: &[Value]) -> R<Value> {
    let label = label_of(vm, args)?;
    let times = sub_object(vm, "times");
    let k = vm.to_key(label)?;
    let t = vm.number(super::date::now());
    vm.put_value(times, k, t, false)?;
    Ok(Value::UNDEFINED)
}

fn timer_report(vm: &mut Vm, args: &[Value], end: bool) -> R<Value> {
    let label = label_of(vm, args)?;
    let times = sub_object(vm, "times");
    let k = vm.to_key(label)?;
    let start = vm.get(times, k, times)?;
    let name = vm.to_rust(label);
    if !vm.is_number(start) {
        let m = alloc::format!("Warning: No such label '{}' for console.time{}()", name, if end { "End" } else { "Log" });
        emit(vm, 1, &m);
        return Ok(Value::UNDEFINED);
    }
    let el = super::date::now() - vm.num(start);
    let mut m = alloc::format!("{}: {}ms", name, num_text(libm::round(el * 1000.0) / 1000.0));
    if !end && args.len() > 1 {
        let extra = format_args(vm, &args[1..]);
        m.push(' ');
        m.push_str(&extra);
    }
    if end {
        vm.delete(times, k)?;
    }
    emit(vm, 0, &m);
    Ok(Value::UNDEFINED)
}

fn time_end(vm: &mut Vm, _this: Value, args: &[Value]) -> R<Value> {
    timer_report(vm, args, true)
}

fn time_log(vm: &mut Vm, _this: Value, args: &[Value]) -> R<Value> {
    timer_report(vm, args, false)
}

fn count(vm: &mut Vm, _this: Value, args: &[Value]) -> R<Value> {
    let label = label_of(vm, args)?;
    let counts = sub_object(vm, "counts");
    let k = vm.to_key(label)?;
    let cur = vm.get(counts, k, counts)?;
    let n = if cur.is_smi() { cur.as_smi() + 1 } else { 1 };
    vm.put_value(counts, k, Value::smi(n), false)?;
    let m = alloc::format!("{}: {}", vm.to_rust(label), n);
    emit(vm, 0, &m);
    Ok(Value::UNDEFINED)
}

fn count_reset(vm: &mut Vm, _this: Value, args: &[Value]) -> R<Value> {
    let label = label_of(vm, args)?;
    let counts = sub_object(vm, "counts");
    let k = vm.to_key(label)?;
    vm.delete(counts, k)?;
    Ok(Value::UNDEFINED)
}

fn trace(vm: &mut Vm, _this: Value, args: &[Value]) -> R<Value> {
    let msg = format_args(vm, args);
    let p = vm.intr.error_proto;
    let e = vm.make_error(p, "");
    let sk = vm.atoms.stack;
    let st = vm.get(e, sk, e).ok().filter(|s| vm.is_string(*s)).map(|s| vm.to_rust(s)).unwrap_or_default();
    let mut out = if msg.is_empty() { String::from("Trace") } else { alloc::format!("Trace: {}", msg) };
    for line in st.split('\n').skip(1) {
        out.push('\n');
        out.push_str(line);
    }
    emit(vm, 1, &out);
    Ok(Value::UNDEFINED)
}

fn assert(vm: &mut Vm, _this: Value, args: &[Value]) -> R<Value> {
    if vm.to_boolean(arg(args, 0)) {
        return Ok(Value::UNDEFINED);
    }
    let rest = if args.len() > 1 { &args[1..] } else { &[] };
    let m = format_args(vm, rest);
    let t = if m.is_empty() { String::from("Assertion failed") } else { alloc::format!("Assertion failed: {}", m) };
    emit(vm, 2, &t);
    Ok(Value::UNDEFINED)
}

// ---- console.table ----

fn width(s: &str) -> usize {
    s.chars().count()
}

fn center(s: &str, w: usize) -> String {
    let n = width(s);
    let left = (w - n) / 2;
    let mut o = String::new();
    for _ in 0..left {
        o.push(' ');
    }
    o.push_str(s);
    for _ in 0..(w - n - left) {
        o.push(' ');
    }
    o
}

fn enum_keys(vm: &mut Vm, o: Value) -> Vec<Value> {
    let mut out = Vec::new();
    if let Ok(keys) = vm.own_keys(o) {
        let n = vm.roots.len();
        vm.roots.push(keys);
        for i in 0..vm.array_len(keys) {
            let k = vm.array_get(keys, i);
            if vm.is_symbol(k) {
                continue;
            }
            if let Ok(Some(d)) = vm.get_own_property(o, k) {
                if d.enumerable == Some(true) {
                    out.push(k);
                }
            }
        }
        vm.roots.truncate(n);
    }
    out
}

fn table(vm: &mut Vm, _this: Value, args: &[Value]) -> R<Value> {
    let data_v = arg(args, 0);
    if !vm.heap_is_object(data_v) {
        return print(vm, 0, args);
    }
    let mut filter: Option<Vec<String>> = None;
    let cols = arg(args, 1);
    if vm.is_array(cols) {
        let mut f = Vec::new();
        for i in 0..vm.array_length(cols) {
            let c = vm.get(cols, Value::smi(i as i32), cols)?;
            f.push(vm.to_rust_string(c)?);
        }
        filter = Some(f);
    }
    let row_keys = enum_keys(vm, data_v);
    let mut columns: Vec<String> = Vec::new();
    let mut has_values = false;
    let mut rows: Vec<(String, Vec<(String, String)>, Option<String>)> = Vec::new();
    for k in row_keys {
        let kn = {
            let s = vm.key_to_string(k);
            vm.to_rust(s)
        };
        let rv = vm.get(data_v, k, data_v)?;
        let mut cells = Vec::new();
        let mut value = None;
        if vm.heap_is_object(rv) && !vm.is_callable(rv) {
            for ck in enum_keys(vm, rv) {
                let cn = {
                    let s = vm.key_to_string(ck);
                    vm.to_rust(s)
                };
                if let Some(f) = &filter {
                    if !f.contains(&cn) {
                        continue;
                    }
                }
                let cv = vm.get(rv, ck, rv)?;
                let mut ins = Inspect { seen: Vec::new(), circular: Vec::new() };
                let t = ins.value(vm, cv, MAX_DEPTH + 1, false);
                if !columns.contains(&cn) {
                    columns.push(cn.clone());
                }
                cells.push((cn, t));
            }
        } else {
            has_values = true;
            value = Some(inspect(vm, rv, false));
        }
        rows.push((kn, cells, value));
    }
    if let Some(f) = &filter {
        columns = f.clone();
    }
    let mut header: Vec<String> = Vec::new();
    header.push(String::from("(index)"));
    header.extend(columns.iter().cloned());
    if has_values {
        header.push(String::from("Values"));
    }
    let mut grid: Vec<Vec<String>> = Vec::new();
    for (kn, cells, value) in &rows {
        let mut line = Vec::new();
        line.push(kn.clone());
        for c in &columns {
            line.push(cells.iter().find(|(n, _)| n == c).map(|(_, t)| t.clone()).unwrap_or_default());
        }
        if has_values {
            line.push(value.clone().unwrap_or_default());
        }
        grid.push(line);
    }
    let mut w: Vec<usize> = header.iter().map(|h| width(h) + 2).collect();
    for line in &grid {
        for (i, c) in line.iter().enumerate() {
            w[i] = w[i].max(width(c) + 2);
        }
    }
    let rule = |l: &str, m: &str, r: &str| -> String {
        let mut s = String::from(l);
        for (i, &x) in w.iter().enumerate() {
            if i > 0 {
                s.push_str(m);
            }
            for _ in 0..x {
                s.push('─');
            }
        }
        s.push_str(r);
        s
    };
    let row = |cells: &Vec<String>| -> String {
        let mut s = String::from("│");
        for (i, c) in cells.iter().enumerate() {
            if i > 0 {
                s.push('│');
            }
            s.push_str(&center(c, w[i]));
        }
        s.push('│');
        s
    };
    let mut out = rule("┌", "┬", "┐");
    out.push('\n');
    out.push_str(&row(&header));
    out.push('\n');
    out.push_str(&rule("├", "┼", "┤"));
    for line in &grid {
        out.push('\n');
        out.push_str(&row(line));
    }
    out.push('\n');
    out.push_str(&rule("└", "┴", "┘"));
    emit(vm, 0, &out);
    Ok(Value::UNDEFINED)
}

