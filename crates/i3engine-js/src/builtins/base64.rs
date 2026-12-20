//! Uint8Array の Base64・16 進変換（uint8array-base64）

use super::{arg, method, typed};
use crate::object::R;
use crate::value::Value;
use crate::vm::Vm;
use alloc::string::String;
use alloc::vec::Vec;

const B64: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
const B64URL: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789-_";

#[derive(Clone, Copy, PartialEq)]
enum Last {
    Loose,
    Strict,
    Stop,
}

pub fn init(vm: &mut Vm) {
    let c = typed::uint8_ctor(vm);
    let p = typed::uint8_proto(vm);
    method(vm, c, "fromBase64", 1, from_base64);
    method(vm, c, "fromHex", 1, from_hex);
    method(vm, p, "setFromBase64", 1, set_from_base64);
    method(vm, p, "setFromHex", 1, set_from_hex);
    method(vm, p, "toBase64", 0, to_base64);
    method(vm, p, "toHex", 0, to_hex);
}

fn str_is(vm: &mut Vm, v: Value, text: &str) -> bool {
    if !vm.is_string(v) {
        return false;
    }
    let c = vm.chars(v);
    c.len() == text.len() && text.bytes().enumerate().all(|(i, b)| c.at(i) == b as u16)
}

/// GetOptionsObject
fn options_object(vm: &mut Vm, v: Value) -> R<Value> {
    if v == Value::UNDEFINED {
        return Ok(Value::UNDEFINED);
    }
    if !vm.heap_is_object(v) {
        return Err(vm.type_error("options must be an object"));
    }
    Ok(v)
}

fn opt(vm: &mut Vm, o: Value, name: &str) -> R<Value> {
    if o == Value::UNDEFINED {
        return Ok(Value::UNDEFINED);
    }
    let k = vm.intern_str(name);
    vm.get(o, k, o)
}

/// alphabet が base64url なら true
fn read_alphabet(vm: &mut Vm, o: Value) -> R<bool> {
    let a = opt(vm, o, "alphabet")?;
    if a == Value::UNDEFINED || str_is(vm, a, "base64") {
        return Ok(false);
    }
    if str_is(vm, a, "base64url") {
        return Ok(true);
    }
    Err(vm.type_error("invalid alphabet"))
}

fn read_last(vm: &mut Vm, o: Value) -> R<Last> {
    let a = opt(vm, o, "lastChunkHandling")?;
    if a == Value::UNDEFINED || str_is(vm, a, "loose") {
        return Ok(Last::Loose);
    }
    if str_is(vm, a, "strict") {
        return Ok(Last::Strict);
    }
    if str_is(vm, a, "stop-before-partial") {
        return Ok(Last::Stop);
    }
    Err(vm.type_error("invalid lastChunkHandling"))
}

fn this_u8(vm: &mut Vm, this: Value) -> R<()> {
    if typed::uint8_view(vm, this).is_none() {
        return Err(vm.type_error("this is not a Uint8Array."));
    }
    Ok(())
}

/// 書き込み先の (位置, 長さ)。デタッチされていれば TypeError
fn target(vm: &mut Vm, this: Value) -> R<(usize, usize)> {
    match typed::uint8_view(vm, this) {
        Some((d, n, false)) => Ok((d, n)),
        _ => Err(vm.type_error("Uint8Array is detached or out of bounds")),
    }
}

fn is_ws(c: u16) -> bool {
    matches!(c, 9 | 10 | 12 | 13 | 32)
}

fn skip_ws(s: &[u16], mut i: usize) -> usize {
    while i < s.len() && is_ws(s[i]) {
        i += 1;
    }
    i
}

fn decode_chunk(chunk: &[u8], strict: bool, out: &mut Vec<u8>) -> bool {
    let mut n = 0u32;
    for &c in chunk {
        n = (n << 6) | c as u32;
    }
    match chunk.len() {
        2 => {
            if strict && n & 15 != 0 {
                return false;
            }
            out.push((n >> 4) as u8);
        }
        3 => {
            if strict && n & 3 != 0 {
                return false;
            }
            out.push((n >> 10) as u8);
            out.push((n >> 2) as u8);
        }
        _ => {
            out.push((n >> 16) as u8);
            out.push((n >> 8) as u8);
            out.push(n as u8);
        }
    }
    true
}

fn sextet(c: u16, url: bool) -> Option<u8> {
    let t = if url { B64URL } else { B64 };
    if c >= 128 {
        return None;
    }
    t.iter().position(|&x| x == c as u8).map(|p| p as u8)
}

/// FromBase64。(読んだ文字数, バイト列, エラーか)
fn from_base64_impl(s: &[u16], url: bool, last: Last, max: usize) -> (usize, Vec<u8>, bool) {
    let mut bytes = Vec::new();
    if max == 0 {
        return (0, bytes, false);
    }
    let len = s.len();
    let mut read = 0;
    let mut chunk = [0u8; 4];
    let mut cl = 0usize;
    let mut index = 0;
    loop {
        index = skip_ws(s, index);
        if index == len {
            if cl > 0 {
                if last == Last::Stop {
                    return (read, bytes, false);
                } else if last == Last::Loose {
                    if cl == 1 {
                        return (read, bytes, true);
                    }
                    decode_chunk(&chunk[..cl], false, &mut bytes);
                } else {
                    return (read, bytes, true);
                }
            }
            return (len, bytes, false);
        }
        let ch = s[index];
        index += 1;
        if ch == b'=' as u16 {
            if cl < 2 {
                return (read, bytes, true);
            }
            index = skip_ws(s, index);
            if cl == 2 {
                if index == len {
                    if last == Last::Stop {
                        return (read, bytes, false);
                    }
                    return (read, bytes, true);
                }
                if s[index] == b'=' as u16 {
                    index = skip_ws(s, index + 1);
                }
            }
            if index < len {
                return (read, bytes, true);
            }
            if !decode_chunk(&chunk[..cl], last == Last::Strict, &mut bytes) {
                return (read, bytes, true);
            }
            return (len, bytes, false);
        }
        let Some(v) = sextet(ch, url) else {
            return (read, bytes, true);
        };
        let remaining = max - bytes.len();
        if (remaining == 1 && cl == 2) || (remaining == 2 && cl == 3) {
            return (read, bytes, false);
        }
        chunk[cl] = v;
        cl += 1;
        if cl == 4 {
            decode_chunk(&chunk, false, &mut bytes);
            cl = 0;
            read = index;
            if bytes.len() == max {
                return (read, bytes, false);
            }
        }
    }
}

fn hex_val(c: u16) -> Option<u8> {
    match c {
        0x30..=0x39 => Some((c - 0x30) as u8),
        0x41..=0x46 => Some((c - 0x41 + 10) as u8),
        0x61..=0x66 => Some((c - 0x61 + 10) as u8),
        _ => None,
    }
}

/// FromHex。(読んだ文字数, バイト列, エラーか)
fn from_hex_impl(s: &[u16], max: usize) -> (usize, Vec<u8>, bool) {
    let mut bytes = Vec::new();
    let len = s.len();
    if len % 2 != 0 {
        return (0, bytes, true);
    }
    let mut read = 0;
    while read < len && bytes.len() < max {
        let (Some(a), Some(b)) = (hex_val(s[read]), hex_val(s[read + 1])) else {
            return (read, bytes, true);
        };
        bytes.push(a << 4 | b);
        read += 2;
    }
    (read, bytes, false)
}

fn string_arg(vm: &mut Vm, v: Value) -> R<Vec<u16>> {
    if !vm.is_string(v) {
        return Err(vm.type_error("argument must be a string"));
    }
    Ok(vm.chars(v).to_vec())
}

fn new_u8(vm: &mut Vm, bytes: &[u8]) -> R<Value> {
    let (o, data) = typed::new_uint8(vm, bytes.len())?;
    typed::mem_mut(data, bytes.len()).copy_from_slice(bytes);
    Ok(o)
}

fn from_base64(vm: &mut Vm, _this: Value, args: &[Value]) -> R<Value> {
    let s = string_arg(vm, arg(args, 0))?;
    let o = options_object(vm, arg(args, 1))?;
    let url = read_alphabet(vm, o)?;
    let last = read_last(vm, o)?;
    let (_, bytes, err) = from_base64_impl(&s, url, last, usize::MAX);
    if err {
        return Err(vm.syntax_error("invalid base64 string"));
    }
    new_u8(vm, &bytes)
}

fn from_hex(vm: &mut Vm, _this: Value, args: &[Value]) -> R<Value> {
    let s = string_arg(vm, arg(args, 0))?;
    let (_, bytes, err) = from_hex_impl(&s, usize::MAX);
    if err {
        return Err(vm.syntax_error("invalid hex string"));
    }
    new_u8(vm, &bytes)
}

fn result(vm: &mut Vm, read: usize, written: usize) -> R<Value> {
    let o = vm.new_plain();
    vm.roots.push(o);
    let k = vm.intern_str("read");
    let r = vm.create_data_property_or_throw(o, k, Value::smi(read as i32));
    let k = vm.intern_str("written");
    let r = r.and_then(|_| vm.create_data_property_or_throw(o, k, Value::smi(written as i32)));
    vm.roots.pop();
    r.map(|_| o)
}

fn set_from_base64(vm: &mut Vm, this: Value, args: &[Value]) -> R<Value> {
    this_u8(vm, this)?;
    let s = string_arg(vm, arg(args, 0))?;
    let o = options_object(vm, arg(args, 1))?;
    let url = read_alphabet(vm, o)?;
    let last = read_last(vm, o)?;
    let (d, n) = target(vm, this)?;
    let (read, bytes, err) = from_base64_impl(&s, url, last, n);
    typed::mem_mut(d, bytes.len()).copy_from_slice(&bytes);
    if err {
        return Err(vm.syntax_error("invalid base64 string"));
    }
    result(vm, read, bytes.len())
}

fn set_from_hex(vm: &mut Vm, this: Value, args: &[Value]) -> R<Value> {
    this_u8(vm, this)?;
    let s = string_arg(vm, arg(args, 0))?;
    let (d, n) = target(vm, this)?;
    let (read, bytes, err) = from_hex_impl(&s, n);
    typed::mem_mut(d, bytes.len()).copy_from_slice(&bytes);
    if err {
        return Err(vm.syntax_error("invalid hex string"));
    }
    result(vm, read, bytes.len())
}

fn to_base64(vm: &mut Vm, this: Value, args: &[Value]) -> R<Value> {
    this_u8(vm, this)?;
    let o = options_object(vm, arg(args, 0))?;
    let url = read_alphabet(vm, o)?;
    let omit = opt(vm, o, "omitPadding")?;
    let omit = vm.to_boolean(omit);
    let (d, n) = target(vm, this)?;
    let t = if url { B64URL } else { B64 };
    let src = typed::mem(d, n);
    let mut out = String::with_capacity(n.div_ceil(3) * 4);
    for c in src.chunks(3) {
        let x = (c[0] as u32) << 16 | (*c.get(1).unwrap_or(&0) as u32) << 8 | *c.get(2).unwrap_or(&0) as u32;
        out.push(t[(x >> 18) as usize & 63] as char);
        out.push(t[(x >> 12) as usize & 63] as char);
        if c.len() > 1 {
            out.push(t[(x >> 6) as usize & 63] as char);
        } else if !omit {
            out.push('=');
        }
        if c.len() > 2 {
            out.push(t[x as usize & 63] as char);
        } else if !omit {
            out.push('=');
        }
    }
    Ok(vm.new_str(&out))
}

fn to_hex(vm: &mut Vm, this: Value, _args: &[Value]) -> R<Value> {
    this_u8(vm, this)?;
    let (d, n) = target(vm, this)?;
    let mut out = String::with_capacity(n * 2);
    for &b in typed::mem(d, n) {
        out.push(char::from_digit((b >> 4) as u32, 16).unwrap());
        out.push(char::from_digit((b & 15) as u32, 16).unwrap());
    }
    Ok(vm.new_str(&out))
}
