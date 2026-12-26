//! バイト列の受け渡し、TextEncoder/TextDecoder の下請け、atob/btoa、乱数

use alloc::string::String;
use alloc::vec::Vec;

use i3engine_js::builtins::{self, arg};
use i3engine_js::string::Chars;
use i3engine_js::{R, Value, Vm};
use sha2::{Digest, Sha256};

use crate::{Page, page};

/// 中身のバイト列（次に確保するまでの間だけ有効）
#[allow(clippy::mut_from_ref)]
pub fn bytes_of(vm: &Vm, v: Value) -> Option<&'static mut [u8]> {
    let (p, len) = builtins::typed::bytes_ptr(vm, v)?;
    Some(builtins::typed::mem_mut(p, len))
}

/// バイト列から Uint8Array を作る
pub fn new_u8(vm: &mut Vm, data: &[u8]) -> R<Value> {
    let c = page(vm).u8_ctor;
    let a = vm.construct(c, &[Value::smi(data.len() as i32)], c)?;
    if let Some(dst) = bytes_of(vm, a) {
        dst.copy_from_slice(data);
    }
    Ok(a)
}

/// 引数のバイト列（ArrayBuffer か view）。なければ TypeError
fn need_bytes(vm: &mut Vm, v: Value) -> R<&'static mut [u8]> {
    match bytes_of(vm, v) {
        Some(b) => Ok(b),
        None => Err(vm.type_error("The provided value is not of type '(ArrayBuffer or ArrayBufferView)'")),
    }
}

fn js_string_to_rust(vm: &mut Vm, v: Value) -> R<String> {
    let s = vm.to_string(v)?;
    Ok(vm.to_rust(s))
}

// ---- UTF-8 ----

fn utf8enc(vm: &mut Vm, _this: Value, args: &[Value]) -> R<Value> {
    let s = js_string_to_rust(vm, arg(args, 0))?;
    new_u8(vm, s.as_bytes())
}

/// encodeInto: 入る分だけ書く。[読んだ UTF-16 の数, 書いたバイト数]
fn enc_into(vm: &mut Vm, _this: Value, args: &[Value]) -> R<Value> {
    let s = js_string_to_rust(vm, arg(args, 0))?;
    let dst = need_bytes(vm, arg(args, 1))?;
    let (mut read, mut written) = (0usize, 0usize);
    for c in s.chars() {
        let n = c.len_utf8();
        if written + n > dst.len() {
            break;
        }
        c.encode_utf8(&mut dst[written..]);
        written += n;
        read += c.len_utf16();
    }
    Ok(vm.array_from(&[Value::smi(read as i32), Value::smi(written as i32)]))
}

/// 配列 pend の中身を置き換える
fn set_pending(vm: &mut Vm, pend: Value, bytes: &[u8]) -> R<()> {
    let z = Value::smi(0);
    let len = vm.atoms.length;
    vm.set(pend, len, z, pend)?;
    for &b in bytes {
        vm.array_push(pend, Value::smi(b as i32));
    }
    Ok(())
}

fn pending_of(vm: &mut Vm, pend: Value) -> Vec<u8> {
    if !vm.is_array(pend) {
        return Vec::new();
    }
    vm.array_values(pend).iter().map(|v| v.as_smi() as u8).collect()
}

/// encLabel(label): ラベルが指す文字コードの [名前, kind]（なければ null）。
/// kind は dec のもの。変換のない文字コードは -1
fn enc_label(vm: &mut Vm, _this: Value, args: &[Value]) -> R<Value> {
    let l = js_string_to_rust(vm, arg(args, 0))?;
    let Some(name) = fetch::encoding::label_name(l.as_bytes()) else { return Ok(Value::NULL) };
    use fetch::encoding::Encoding;
    let kind = match Encoding::for_label(l.as_bytes()) {
        Ok(Encoding::Utf8) => 0,
        Ok(Encoding::Utf16Le) => 1,
        Ok(Encoding::Windows1252) => 2,
        Ok(Encoding::Utf16Be) => 3,
        Ok(Encoding::ShiftJis) => 4,
        Ok(Encoding::EucJp) => 5,
        Ok(Encoding::Iso2022Jp) => 6,
        Ok(Encoding::EucKr) => 7,
        Ok(Encoding::Big5) => 8,
        Ok(Encoding::Gbk) => 9,
        Ok(Encoding::Gb18030) => 10,
        Ok(Encoding::XUserDefined) => 11,
        Ok(Encoding::SingleByte(i)) => 20 + i as i32,
        Err(_) => -1,
    };
    let n = js_str_of(vm, name);
    Ok(vm.array_from(&[n, Value::smi(kind)]))
}

fn js_str_of(vm: &mut Vm, s: &str) -> Value {
    vm.new_str(s)
}

/// fetch の Decoder で読む文字コード。kind 3 以上（3 utf-16be、4 Shift_JIS、5 EUC-JP、6 ISO-2022-JP）
fn dec_fetch(vm: &mut Vm, kind: i32, input: &[u8], fatal: bool, stream: bool, pend: Value) -> R<Value> {
    use fetch::encoding::{Decoder, Encoding};
    let enc = match kind {
        3 => Encoding::Utf16Be,
        4 => Encoding::ShiftJis,
        5 => Encoding::EucJp,
        6 => Encoding::Iso2022Jp,
        7 => Encoding::EucKr,
        8 => Encoding::Big5,
        9 => Encoding::Gbk,
        10 => Encoding::Gb18030,
        11 => Encoding::XUserDefined,
        k => Encoding::SingleByte((k - 20) as u8),
    };
    // pend は [状態, 端数のバイト...]。端数は前回の続きとして頭に足す
    let st = if vm.is_array(pend) { vm.array_values(pend).first().map_or(0, |v| v.as_smi() as u32) } else { 0 };
    let mut data = pending_of(vm, pend);
    data.drain(..data.len().min(1));
    data.extend_from_slice(input);
    let mut d = Decoder::new(enc);
    d.set_state(st);
    let mut out = String::new();
    d.feed(&data, &mut |s| out.push_str(s));
    if !stream {
        d.finish(&mut |s| out.push_str(s));
    }
    if fatal && d.take_error() {
        return Err(vm.type_error(&alloc::format!("Failed to execute 'decode' on 'TextDecoder': The encoded data was not valid for encoding {}", enc.name().to_ascii_lowercase())));
    }
    if pend != Value::UNDEFINED {
        let keep: Vec<u8> = if stream { d.pending().to_vec() } else { Vec::new() };
        let st = if stream { d.state() } else { 0 };
        set_state_pending(vm, pend, st, &keep)?;
    }
    Ok(vm.new_str(&out))
}

/// pend を [状態, 端数のバイト...] にする
fn set_state_pending(vm: &mut Vm, pend: Value, st: u32, bytes: &[u8]) -> R<()> {
    let z = Value::smi(0);
    let len = vm.atoms.length;
    vm.set(pend, len, z, pend)?;
    vm.array_push(pend, Value::smi(st as i32));
    for &b in bytes {
        vm.array_push(pend, Value::smi(b as i32));
    }
    Ok(())
}

/// dec(kind, bytes, fatal, stream, pend)。kind: 0 utf-8、1 utf-16le、2 windows-1252、3 以上は dec_fetch
fn dec(vm: &mut Vm, _this: Value, args: &[Value]) -> R<Value> {
    let kind = vm.to_number(arg(args, 0))? as i32;
    let input = if arg(args, 1) == Value::UNDEFINED { &mut [][..] } else { need_bytes(vm, arg(args, 1))? };
    let fatal = vm.to_boolean(arg(args, 2));
    let stream = vm.to_boolean(arg(args, 3));
    let pend = arg(args, 4);
    if kind >= 3 {
        let input = input.to_vec();
        return dec_fetch(vm, kind, &input, fatal, stream, pend);
    }
    let mut data = pending_of(vm, pend);
    data.extend_from_slice(input);
    let mut keep: Vec<u8> = Vec::new();
    let r = match kind {
        0 => {
            let mut out = String::new();
            let mut rest: &[u8] = &data;
            loop {
                match core::str::from_utf8(rest) {
                    Ok(s) => {
                        out.push_str(s);
                        break;
                    }
                    Err(e) => {
                        let (ok, bad) = rest.split_at(e.valid_up_to());
                        out.push_str(unsafe { core::str::from_utf8_unchecked(ok) });
                        match e.error_len() {
                            Some(n) => {
                                if fatal {
                                    return Err(vm.type_error("Failed to execute 'decode' on 'TextDecoder': The encoded data was not valid for encoding utf-8"));
                                }
                                out.push('\u{fffd}');
                                rest = &bad[n..];
                            }
                            None => {
                                if stream {
                                    keep.extend_from_slice(bad);
                                } else {
                                    if fatal {
                                        return Err(vm.type_error("Failed to execute 'decode' on 'TextDecoder': The encoded data was not valid for encoding utf-8"));
                                    }
                                    out.push('\u{fffd}');
                                }
                                break;
                            }
                        }
                    }
                }
            }
            vm.new_str(&out)
        }
        1 => {
            let mut units: Vec<u16> = Vec::with_capacity(data.len() / 2);
            let n = data.len() / 2;
            let mut i = 0;
            while i < n {
                let u = u16::from_le_bytes([data[2 * i], data[2 * i + 1]]);
                if (0xd800..0xdc00).contains(&u) {
                    if i + 1 < n {
                        let w = u16::from_le_bytes([data[2 * i + 2], data[2 * i + 3]]);
                        if (0xdc00..0xe000).contains(&w) {
                            units.push(u);
                            units.push(w);
                            i += 2;
                            continue;
                        }
                    } else if stream {
                        keep.extend_from_slice(&data[2 * i..2 * i + 2]);
                        i += 1;
                        continue;
                    }
                    if fatal {
                        return Err(vm.type_error("Failed to execute 'decode' on 'TextDecoder': The encoded data was not valid for encoding utf-16le"));
                    }
                    units.push(0xfffd);
                } else if (0xdc00..0xe000).contains(&u) {
                    if fatal {
                        return Err(vm.type_error("Failed to execute 'decode' on 'TextDecoder': The encoded data was not valid for encoding utf-16le"));
                    }
                    units.push(0xfffd);
                } else {
                    units.push(u);
                }
                i += 1;
            }
            if data.len() % 2 == 1 {
                if stream {
                    keep.push(data[data.len() - 1]);
                } else {
                    if fatal {
                        return Err(vm.type_error("Failed to execute 'decode' on 'TextDecoder': The encoded data was not valid for encoding utf-16le"));
                    }
                    units.push(0xfffd);
                }
            }
            vm.new_str16(&units)
        }
        _ => {
            let units: Vec<u16> = data.iter().map(|&b| cp1252(b)).collect();
            vm.new_str16(&units)
        }
    };
    if pend != Value::UNDEFINED {
        set_pending(vm, pend, &keep)?;
    }
    Ok(r)
}

fn cp1252(b: u8) -> u16 {
    const T: [u16; 32] = [
        0x20ac, 0x81, 0x201a, 0x192, 0x201e, 0x2026, 0x2020, 0x2021, 0x2c6, 0x2030, 0x160, 0x2039, 0x152, 0x8d, 0x17d, 0x8f, 0x90, 0x2018,
        0x2019, 0x201c, 0x201d, 0x2022, 0x2013, 0x2014, 0x2dc, 0x2122, 0x161, 0x203a, 0x153, 0x9d, 0x17e, 0x178,
    ];
    if (0x80..0xa0).contains(&b) { T[(b - 0x80) as usize] } else { b as u16 }
}

// ---- atob / btoa ----

const B64: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";

fn btoa(vm: &mut Vm, _this: Value, args: &[Value]) -> R<Value> {
    if args.is_empty() {
        return Err(vm.type_error("Failed to execute 'btoa' on 'Window': 1 argument required, but only 0 present."));
    }
    let s = vm.to_string(args[0])?;
    let bytes: Vec<u8> = match vm.chars(s) {
        Chars::Latin1(b) => b.to_vec(),
        Chars::Utf16(u) => {
            let mut v = Vec::with_capacity(u.len());
            for &c in u {
                if c > 255 {
                    return Err(dom_error(vm, "Failed to execute 'btoa' on 'Window': The string to be encoded contains characters outside of the Latin1 range.", "InvalidCharacterError"));
                }
                v.push(c as u8);
            }
            v
        }
    };
    let out = b64_encode(&bytes);
    Ok(vm.new_latin1(&out))
}

/// forgiving-base64 decode。正しくなければ None
pub(crate) fn b64_decode(s: &[u8]) -> Option<Vec<u8>> {
    // 通常の data: URL では空白がないので、元のスライスから直接読む。
    let space = |&b: &u8| matches!(b, b' ' | b'\t' | b'\n' | 0x0c | b'\r');
    let compact: Vec<u8>;
    let mut d = if s.iter().any(space) {
        compact = s.iter().copied().filter(|b| !space(b)).collect();
        compact.as_slice()
    } else {
        s
    };
    if d.len() % 4 == 0 {
        d = d.strip_suffix(b"==").or_else(|| d.strip_suffix(b"=")).unwrap_or(d);
    }
    if d.len() % 4 == 1 {
        return None;
    }
    let mut out = Vec::with_capacity(d.len() * 3 / 4);
    let (mut acc, mut bits) = (0u32, 0);
    for &c in d {
        let v = match c {
            b'A'..=b'Z' => c - b'A',
            b'a'..=b'z' => c - b'a' + 26,
            b'0'..=b'9' => c - b'0' + 52,
            b'+' => 62,
            b'/' => 63,
            _ => return None,
        } as u32;
        acc = acc << 6 | v;
        bits += 6;
        if bits >= 8 {
            bits -= 8;
            out.push((acc >> bits) as u8);
            acc &= (1 << bits) - 1;
        }
    }
    Some(out)
}

pub(crate) fn b64_encode(bytes: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(bytes.len().div_ceil(3) * 4);
    for ch in bytes.chunks(3) {
        let n = (ch[0] as u32) << 16 | (*ch.get(1).unwrap_or(&0) as u32) << 8 | *ch.get(2).unwrap_or(&0) as u32;
        out.push(B64[(n >> 18) as usize & 63]);
        out.push(B64[(n >> 12) as usize & 63]);
        out.push(if ch.len() > 1 { B64[(n >> 6) as usize & 63] } else { b'=' });
        out.push(if ch.len() > 2 { B64[n as usize & 63] } else { b'=' });
    }
    out
}

fn atob(vm: &mut Vm, _this: Value, args: &[Value]) -> R<Value> {
    if args.is_empty() {
        return Err(vm.type_error("Failed to execute 'atob' on 'Window': 1 argument required, but only 0 present."));
    }
    let s = js_string_to_rust(vm, args[0])?;
    match b64_decode(s.as_bytes()) {
        Some(out) => Ok(vm.new_latin1(&out)),
        None => Err(dom_error(vm, "Failed to execute 'atob' on 'Window': The string to be decoded is not correctly encoded.", "InvalidCharacterError")),
    }
}

/// b64enc(view) → base64 の文字列
fn b64enc(vm: &mut Vm, _this: Value, args: &[Value]) -> R<Value> {
    let out = b64_encode(need_bytes(vm, arg(args, 0))?);
    Ok(vm.new_latin1(&out))
}

/// b64dec(str) → Uint8Array（正しくなければ undefined）
fn b64dec(vm: &mut Vm, _this: Value, args: &[Value]) -> R<Value> {
    let s = js_string_to_rust(vm, arg(args, 0))?;
    match b64_decode(s.as_bytes()) {
        Some(out) => new_u8(vm, &out),
        None => Ok(Value::UNDEFINED),
    }
}

/// latin1(view) → 1 バイトを 1 文字にした文字列（readAsBinaryString）
fn latin1(vm: &mut Vm, _this: Value, args: &[Value]) -> R<Value> {
    let b = need_bytes(vm, arg(args, 0))?.to_vec();
    Ok(vm.new_latin1(&b))
}

/// pctdec(str) → %XX を戻したバイト列（data: URL）
fn pctdec(vm: &mut Vm, _this: Value, args: &[Value]) -> R<Value> {
    let s = js_string_to_rust(vm, arg(args, 0))?;
    let b = crate::url::percent_decode(s.as_bytes());
    new_u8(vm, &b)
}

/// DOMException（なければ名前つきの Error）
pub fn dom_error(vm: &mut Vm, msg: &str, name: &str) -> Value {
    let g = vm.global;
    if name == "QuotaExceededError" {
        let k = vm.key_from_str("QuotaExceededError");
        if let Ok(c) = vm.get(g, k, g) {
            if vm.is_constructor(c) {
                let m = vm.new_str(msg);
                if let Ok(e) = vm.construct(c, &[m], c) {
                    return e;
                }
            }
        }
    }
    let k = vm.key_from_str("DOMException");
    if let Ok(c) = vm.get(g, k, g) {
        if vm.is_constructor(c) {
            let m = vm.new_str(msg);
            let n = vm.new_str(name);
            if let Ok(e) = vm.construct(c, &[m, n], c) {
                return e;
            }
        }
    }
    let ep = vm.intr.error_proto;
    let e = vm.make_error(ep, msg);
    let n = vm.new_str(name);
    vm.put_str(e, "name", n, i3engine_js::shape::WRITABLE | i3engine_js::shape::CONFIGURABLE);
    e
}

// ---- 乱数 ----

/// 暗号に使える乱数。種と通し番号の SHA-256 を順に出すので、出したものから、種もほかの出力も分からない
#[derive(Default)]
pub(crate) struct Random {
    seed: Option<[u8; 32]>,
    count: u64,
}

impl Random {
    fn fill(&mut self, seed: [u8; 32], out: &mut [u8]) {
        for part in out.chunks_mut(32) {
            let hash = Sha256::new().chain_update(seed).chain_update(self.count.to_le_bytes()).finalize();
            part.copy_from_slice(&hash[..part.len()]);
            self.count += 1;
        }
    }
}

/// 乱数の種。まだなければ embedder から作る
pub(crate) fn random_seed(p: &mut Page) -> [u8; 32] {
    match p.random.seed {
        Some(seed) => seed,
        None => {
            let mut hash = Sha256::new().chain_update(p.embedder.now().to_bits().to_le_bytes());
            for _ in 0..4 {
                hash.update(p.embedder.random().to_le_bytes());
            }
            *p.random.seed.insert(hash.finalize().into())
        }
    }
}

pub(crate) fn random_bytes(vm: &Vm, out: &mut [u8]) {
    let p = page(vm);
    let seed = random_seed(p);
    p.random.fill(seed, out);
}

/// random(view): 中身を乱数で埋める
fn random(vm: &mut Vm, _this: Value, args: &[Value]) -> R<Value> {
    let b = need_bytes(vm, arg(args, 0))?;
    random_bytes(vm, b);
    Ok(arg(args, 0))
}

pub(crate) fn natives(vm: &mut Vm, n: Value) {
    builtins::method(vm, n, "utf8enc", 1, utf8enc);
    builtins::method(vm, n, "encInto", 2, enc_into);
    builtins::method(vm, n, "dec", 5, dec);
    builtins::method(vm, n, "encLabel", 1, enc_label);
    builtins::method(vm, n, "random", 1, random);
    builtins::method(vm, n, "b64enc", 1, b64enc);
    builtins::method(vm, n, "b64dec", 1, b64dec);
    builtins::method(vm, n, "latin1", 1, latin1);
    builtins::method(vm, n, "pctdec", 1, pctdec);
    let g = vm.global;
    builtins::method(vm, g, "btoa", 1, btoa);
    builtins::method(vm, g, "atob", 1, atob);
}

#[cfg(test)]
mod tests {
    use super::Random;

    #[test]
    fn random() {
        let mut random = Random::default();
        let (mut long, mut short) = ([0; 80], [0; 4]);
        random.fill([1; 32], &mut long);
        random.fill([1; 32], &mut short);
        assert_ne!(long[..16], long[32..48]);
        assert_ne!(long[..4], short);
        let mut other = [0; 80];
        Random::default().fill([2; 32], &mut other);
        assert_ne!(long, other);
    }
}
