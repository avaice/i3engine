//! Number と Boolean

use super::bigint::{self, mag_from_digits, mag_to_f64, mag_to_radix, mul_small_add, shl_mag, trim};
use super::{arg, constant, ctor, method};
use crate::heap::Kind;
use crate::object::R;
use crate::shape::ObjKind;
use crate::string::{is_js_space, number_to_string};
use crate::value::Value;
use crate::vm::Vm;
use alloc::string::String;
use alloc::vec;
use alloc::vec::Vec;

pub fn init(vm: &mut Vm) {
    let op = vm.intr.object_proto;

    // Number.prototype は Number の包み（値は 0）
    let s = vm.root_shape(ObjKind::Primitive, op, 0);
    let np = vm.new_object(s);
    vm.set_fixed(np, 0, Value::smi(0));
    vm.intr.number_proto = np;
    vm.mark_prototype(np);
    let c = ctor(vm, "Number", 1, number_ctor, np);
    let f = |vm: &mut Vm, x: f64| vm.number(x);
    let v = f(vm, f64::EPSILON);
    constant(vm, c, "EPSILON", v);
    let v = f(vm, 9007199254740991.0);
    constant(vm, c, "MAX_SAFE_INTEGER", v);
    let v = f(vm, f64::MAX);
    constant(vm, c, "MAX_VALUE", v);
    let v = f(vm, -9007199254740991.0);
    constant(vm, c, "MIN_SAFE_INTEGER", v);
    let v = f(vm, 5e-324);
    constant(vm, c, "MIN_VALUE", v);
    let v = f(vm, f64::NAN);
    constant(vm, c, "NaN", v);
    let v = f(vm, f64::NEG_INFINITY);
    constant(vm, c, "NEGATIVE_INFINITY", v);
    let v = f(vm, f64::INFINITY);
    constant(vm, c, "POSITIVE_INFINITY", v);
    method(vm, c, "isFinite", 1, is_finite);
    method(vm, c, "isInteger", 1, is_integer);
    method(vm, c, "isNaN", 1, is_nan);
    method(vm, c, "isSafeInteger", 1, is_safe_integer);
    method(vm, c, "parseFloat", 1, parse_float);
    method(vm, c, "parseInt", 2, parse_int);
    method(vm, np, "toExponential", 1, to_exponential);
    method(vm, np, "toFixed", 1, to_fixed);
    method(vm, np, "toLocaleString", 0, to_locale_string);
    method(vm, np, "toPrecision", 1, to_precision);
    method(vm, np, "toString", 1, to_string_radix);
    method(vm, np, "valueOf", 0, value_of);

    // Boolean
    let s = vm.root_shape(ObjKind::Primitive, op, 0);
    let bp = vm.new_object(s);
    vm.set_fixed(bp, 0, Value::FALSE);
    vm.intr.boolean_proto = bp;
    vm.mark_prototype(bp);
    ctor(vm, "Boolean", 1, boolean_ctor, bp);
    method(vm, bp, "toString", 0, boolean_to_string);
    method(vm, bp, "valueOf", 0, boolean_value_of);
}

fn wrap(vm: &mut Vm, v: Value, fallback: fn(&Vm) -> Value) -> R<Value> {
    let nt = vm.native_new_target;
    vm.roots.push(v);
    let proto = vm.proto_from_ctor(nt, fallback);
    vm.roots.pop();
    let proto = proto?;
    let s = vm.root_shape(ObjKind::Primitive, proto, 0);
    let o = vm.new_object(s);
    vm.set_fixed(o, 0, v);
    Ok(o)
}

fn number_ctor(vm: &mut Vm, _this: Value, args: &[Value]) -> R<Value> {
    let is_new = vm.native_new_target != Value::UNDEFINED;
    let v = if args.is_empty() {
        Value::smi(0)
    } else {
        let n = vm.to_numeric(args[0])?;
        if vm.kind_of(n) == Kind::BigInt {
            let x = bigint::to_f64(vm, n);
            vm.number(x)
        } else {
            n
        }
    };
    if !is_new {
        return Ok(v);
    }
    wrap(vm, v, |vm| vm.intr.number_proto)
}

fn boolean_ctor(vm: &mut Vm, _this: Value, args: &[Value]) -> R<Value> {
    let is_new = vm.native_new_target != Value::UNDEFINED;
    let b = Value::bool(vm.to_boolean(arg(args, 0)));
    if !is_new {
        return Ok(b);
    }
    wrap(vm, b, |vm| vm.intr.boolean_proto)
}

fn this_boolean(vm: &mut Vm, this: Value, what: &str) -> R<bool> {
    if this == Value::TRUE || this == Value::FALSE {
        return Ok(this == Value::TRUE);
    }
    if vm.heap_is_object(this) && vm.obj_kind(this) == ObjKind::Primitive {
        let v = vm.fixed(this, 0);
        if v == Value::TRUE || v == Value::FALSE {
            return Ok(v == Value::TRUE);
        }
    }
    Err(vm.type_error(&alloc::format!("Boolean.prototype.{} requires that 'this' be a Boolean", what)))
}

fn boolean_to_string(vm: &mut Vm, this: Value, _args: &[Value]) -> R<Value> {
    let b = this_boolean(vm, this, "toString")?;
    Ok(if b { vm.atoms.true_ } else { vm.atoms.false_ })
}

fn boolean_value_of(vm: &mut Vm, this: Value, _args: &[Value]) -> R<Value> {
    Ok(Value::bool(this_boolean(vm, this, "valueOf")?))
}

fn this_number(vm: &mut Vm, this: Value, what: &str) -> R<f64> {
    if vm.is_number(this) {
        return Ok(vm.num(this));
    }
    if vm.heap_is_object(this) && vm.obj_kind(this) == ObjKind::Primitive {
        let v = vm.fixed(this, 0);
        if vm.is_number(v) {
            return Ok(vm.num(v));
        }
    }
    Err(vm.type_error(&alloc::format!("Number.prototype.{} requires that 'this' be a Number", what)))
}

fn value_of(vm: &mut Vm, this: Value, _args: &[Value]) -> R<Value> {
    if vm.is_number(this) {
        return Ok(this);
    }
    let x = this_number(vm, this, "valueOf")?;
    Ok(vm.number(x))
}

fn is_finite(vm: &mut Vm, _this: Value, args: &[Value]) -> R<Value> {
    let v = arg(args, 0);
    Ok(Value::bool(vm.is_number(v) && vm.num(v).is_finite()))
}

fn is_nan(vm: &mut Vm, _this: Value, args: &[Value]) -> R<Value> {
    let v = arg(args, 0);
    Ok(Value::bool(vm.is_number(v) && vm.num(v).is_nan()))
}

fn is_integer(vm: &mut Vm, _this: Value, args: &[Value]) -> R<Value> {
    let v = arg(args, 0);
    if !vm.is_number(v) {
        return Ok(Value::FALSE);
    }
    let x = vm.num(v);
    Ok(Value::bool(x.is_finite() && libm::trunc(x) == x))
}

fn is_safe_integer(vm: &mut Vm, _this: Value, args: &[Value]) -> R<Value> {
    let v = arg(args, 0);
    if !vm.is_number(v) {
        return Ok(Value::FALSE);
    }
    let x = vm.num(v);
    Ok(Value::bool(x.is_finite() && libm::trunc(x) == x && x.abs() <= 9007199254740991.0))
}

// ---- 文字列から ----

pub fn parse_float(vm: &mut Vm, _this: Value, args: &[Value]) -> R<Value> {
    let s = vm.to_string(arg(args, 0))?;
    let c = vm.chars(s);
    let n = c.len();
    let mut i = 0;
    while i < n && (is_js_space(c.at(i)) || c.at(i) == 0x0a || c.at(i) == 0x0d) {
        i += 1;
    }
    let start = i;
    let at = |i: usize| -> u8 {
        if i < n {
            let ch = c.at(i);
            if ch < 128 { ch as u8 } else { 0 }
        } else {
            0
        }
    };
    if at(i) == b'+' || at(i) == b'-' {
        i += 1;
    }
    let neg = at(start) == b'-';
    let rest_is = |i: usize, w: &[u8]| -> bool { w.iter().enumerate().all(|(k, &b)| at(i + k) == b) };
    if rest_is(i, b"Infinity") {
        return Ok(vm.number(if neg { f64::NEG_INFINITY } else { f64::INFINITY }));
    }
    let mut j = i;
    let mut digits = 0;
    while at(j).is_ascii_digit() {
        j += 1;
        digits += 1;
    }
    if at(j) == b'.' {
        j += 1;
        while at(j).is_ascii_digit() {
            j += 1;
            digits += 1;
        }
    }
    if digits == 0 {
        return Ok(vm.number(f64::NAN));
    }
    if at(j) == b'e' || at(j) == b'E' {
        let mut k = j + 1;
        if at(k) == b'+' || at(k) == b'-' {
            k += 1;
        }
        if at(k).is_ascii_digit() {
            while at(k).is_ascii_digit() {
                k += 1;
            }
            j = k;
        }
    }
    let mut text = String::with_capacity(j - start);
    for k in start..j {
        text.push(at(k) as char);
    }
    let body = text.strip_prefix('+').unwrap_or(&text);
    let x: f64 = body.parse().unwrap_or(f64::NAN);
    Ok(vm.number(x))
}

pub fn parse_int(vm: &mut Vm, _this: Value, args: &[Value]) -> R<Value> {
    let s = vm.to_string(arg(args, 0))?;
    let radix = vm.to_int32(arg(args, 1))?;
    let c = vm.chars(s);
    let units = c.to_vec();
    Ok(vm.number(parse_int_units(&units, radix)))
}

pub fn parse_int_units(u: &[u16], radix: i32) -> f64 {
    let n = u.len();
    let mut i = 0;
    while i < n && (is_js_space(u[i]) || u[i] == 0x0a || u[i] == 0x0d) {
        i += 1;
    }
    let mut neg = false;
    if i < n && (u[i] == b'+' as u16 || u[i] == b'-' as u16) {
        neg = u[i] == b'-' as u16;
        i += 1;
    }
    let mut radix = radix;
    let mut strip = true;
    if radix != 0 {
        if !(2..=36).contains(&radix) {
            return f64::NAN;
        }
        if radix != 16 {
            strip = false;
        }
    } else {
        radix = 10;
    }
    if strip && i + 1 < n && u[i] == b'0' as u16 && (u[i + 1] == b'x' as u16 || u[i + 1] == b'X' as u16) {
        i += 2;
        radix = 16;
    }
    let mut digits: Vec<u8> = Vec::new();
    while i < n {
        let ch = u[i];
        if ch >= 128 || !(ch as u8 as char).is_digit(radix as u32) {
            break;
        }
        digits.push(ch as u8);
        i += 1;
    }
    if digits.is_empty() {
        return f64::NAN;
    }
    let mut v = 0u64;
    let mut overflow = false;
    for &d in &digits {
        let dv = (d as char).to_digit(radix as u32).unwrap() as u64;
        match v.checked_mul(radix as u64).and_then(|x| x.checked_add(dv)) {
            Some(x) => v = x,
            None => {
                overflow = true;
                break;
            }
        }
    }
    let x = if !overflow {
        v as f64
    } else if radix == 10 {
        let t = core::str::from_utf8(&digits).unwrap();
        t.parse::<f64>().unwrap_or(f64::NAN)
    } else {
        mag_to_f64(&mag_from_digits(&digits, radix as u32))
    };
    if neg { -x } else { x }
}

// ---- 数を文字列に ----

/// 正の有限な f64 の正確な 10 進展開。value = 0.d1d2d3... × 10^pt（末尾の 0 なし）
pub fn exact_digits(x: f64) -> (Vec<u8>, i32) {
    let bits = x.to_bits();
    let exp = ((bits >> 52) & 0x7ff) as i32;
    let frac = bits & ((1u64 << 52) - 1);
    let (mut m, mut e) = if exp == 0 { (frac, -1074) } else { (frac | 1 << 52, exp - 1075) };
    let tz = m.trailing_zeros() as i32;
    m >>= tz;
    e += tz;
    if e >= 0 {
        let mag = shl_mag(&[m], e as usize);
        let mut d = mag_to_radix(&mag, 10);
        let pt = d.len() as i32;
        while d.len() > 1 && d.last() == Some(&b'0') {
            d.pop();
        }
        return (d, pt);
    }
    let k = (-e) as usize;
    let mut mag = vec![m];
    let mut left = k;
    while left > 0 {
        let step = left.min(27);
        mul_small_add(&mut mag, 5u64.pow(step as u32), 0);
        left -= step;
    }
    trim(&mut mag);
    let d = mag_to_radix(&mag, 10);
    let pt = d.len() as i32 - k as i32;
    (d, pt)
}

/// keep 桁（有効数字）に四捨五入（正確な桁なので 5 以上で切り上げ）。(桁, pt)。桁が空なら 0
fn round_digits(mut r: Vec<u8>, pt: i32, keep: i32) -> (Vec<u8>, i32) {
    if keep >= r.len() as i32 {
        return (r, pt);
    }
    if keep < 0 {
        return (Vec::new(), pt);
    }
    let up = r[keep as usize] >= b'5';
    r.truncate(keep as usize);
    if !up {
        return (r, pt);
    }
    let mut i = r.len();
    loop {
        if i == 0 {
            r.insert(0, b'1');
            return (r, pt + 1);
        }
        i -= 1;
        if r[i] == b'9' {
            r[i] = b'0';
        } else {
            r[i] += 1;
            return (r, pt);
        }
    }
}

pub fn to_fixed_string(x: f64, f: usize) -> String {
    let neg = x < 0.0;
    let ax = x.abs();
    let mut out = String::new();
    if neg {
        out.push('-');
    }
    let (d, pt) = if ax == 0.0 { (Vec::new(), 0) } else { round_digits_pair(ax, f) };
    if pt <= 0 || d.is_empty() {
        out.push('0');
    } else {
        for i in 0..pt as usize {
            out.push(if i < d.len() { d[i] as char } else { '0' });
        }
    }
    if f > 0 {
        out.push('.');
        for i in 0..f as i32 {
            let idx = pt + i;
            out.push(if idx >= 0 && (idx as usize) < d.len() { d[idx as usize] as char } else { '0' });
        }
    }
    out
}

fn round_digits_pair(ax: f64, f: usize) -> (Vec<u8>, i32) {
    let (d, pt) = exact_digits(ax);
    round_digits(d, pt, pt + f as i32)
}

fn exp_suffix(out: &mut String, e: i32) {
    out.push('e');
    out.push(if e < 0 { '-' } else { '+' });
    out.push_str(&alloc::format!("{}", e.abs()));
}

pub fn to_exponential_string(x: f64, f: Option<usize>) -> String {
    let neg = x < 0.0;
    let ax = x.abs();
    let mut out = String::new();
    if neg {
        out.push('-');
    }
    let (digits, e): (Vec<u8>, i32) = match f {
        _ if ax == 0.0 => (vec![b'0'; f.unwrap_or(0) + 1], 0),
        Some(f) => {
            let (d, pt) = exact_digits(ax);
            let (mut r, pt) = round_digits(d, pt, f as i32 + 1);
            r.resize(f + 1, b'0');
            (r, pt - 1)
        }
        None => {
            // 往復できる最短の桁
            let t = alloc::format!("{:e}", ax);
            let (mant, ex) = t.split_once('e').unwrap();
            let d: Vec<u8> = mant.bytes().filter(|b| b.is_ascii_digit()).collect();
            (d, ex.parse().unwrap())
        }
    };
    out.push(digits[0] as char);
    if digits.len() > 1 {
        out.push('.');
        for &b in &digits[1..] {
            out.push(b as char);
        }
    }
    exp_suffix(&mut out, e);
    out
}

pub fn to_precision_string(x: f64, p: usize) -> String {
    let neg = x < 0.0;
    let ax = x.abs();
    let mut out = String::new();
    if neg {
        out.push('-');
    }
    let (digits, e) = if ax == 0.0 {
        (vec![b'0'; p], 0)
    } else {
        let (d, pt) = exact_digits(ax);
        let (mut r, pt) = round_digits(d, pt, p as i32);
        r.resize(p, b'0');
        (r, pt - 1)
    };
    if e < -6 || e >= p as i32 {
        out.push(digits[0] as char);
        if p > 1 {
            out.push('.');
            for &b in &digits[1..] {
                out.push(b as char);
            }
        }
        exp_suffix(&mut out, e);
    } else if e == p as i32 - 1 {
        for &b in &digits {
            out.push(b as char);
        }
    } else if e >= 0 {
        for (i, &b) in digits.iter().enumerate() {
            if i == e as usize + 1 {
                out.push('.');
            }
            out.push(b as char);
        }
    } else {
        out.push_str("0.");
        for _ in 0..(-(e + 1)) {
            out.push('0');
        }
        for &b in &digits {
            out.push(b as char);
        }
    }
    out
}

/// V8 の DoubleToRadixCString と同じ
pub fn to_radix_string(value: f64, radix: u32) -> String {
    const CHARS: &[u8; 36] = b"0123456789abcdefghijklmnopqrstuvwxyz";
    if value.is_nan() {
        return String::from("NaN");
    }
    if value == 0.0 {
        return String::from("0");
    }
    if value.is_infinite() {
        return String::from(if value < 0.0 { "-Infinity" } else { "Infinity" });
    }
    let negative = value < 0.0;
    let value = value.abs();
    let r = radix as f64;
    let mut integer = libm::floor(value);
    let mut fraction = value - integer;
    let next = f64::from_bits(value.to_bits() + 1);
    let mut delta = 0.5 * (next - value);
    delta = delta.max(f64::from_bits(1));
    let mut frac_digits: Vec<u8> = Vec::new();
    if fraction >= delta {
        loop {
            fraction *= r;
            delta *= r;
            let digit = fraction as usize;
            frac_digits.push(CHARS[digit]);
            fraction -= digit as f64;
            if fraction > 0.5 || (fraction == 0.5 && (digit & 1) == 1) {
                if fraction + delta > 1.0 {
                    // 桁上がり
                    loop {
                        match frac_digits.pop() {
                            None => {
                                integer += 1.0;
                                break;
                            }
                            Some(c) => {
                                let d = if c > b'9' { (c - b'a' + 10) as u32 } else { (c - b'0') as u32 };
                                if d + 1 < radix {
                                    frac_digits.push(CHARS[(d + 1) as usize]);
                                    break;
                                }
                            }
                        }
                    }
                    break;
                }
            }
            if fraction < delta {
                break;
            }
        }
    }
    let mut int_digits: Vec<u8> = Vec::new();
    while integer >= 9007199254740992.0 {
        integer /= r;
        int_digits.push(b'0');
    }
    loop {
        let rem = libm::fmod(integer, r);
        int_digits.push(CHARS[rem as usize]);
        integer = (integer - rem) / r;
        if integer <= 0.0 {
            break;
        }
    }
    let mut out = String::new();
    if negative {
        out.push('-');
    }
    for &b in int_digits.iter().rev() {
        out.push(b as char);
    }
    if !frac_digits.is_empty() {
        out.push('.');
        for &b in &frac_digits {
            out.push(b as char);
        }
    }
    out
}

fn num_string(vm: &mut Vm, x: f64) -> Value {
    let mut s = String::new();
    number_to_string(x, &mut s);
    vm.new_str(&s)
}

fn to_string_radix(vm: &mut Vm, this: Value, args: &[Value]) -> R<Value> {
    let x = this_number(vm, this, "toString")?;
    let r = arg(args, 0);
    let radix = if r == Value::UNDEFINED { 10.0 } else { vm.to_integer_or_infinity(r)? };
    if !(2.0..=36.0).contains(&radix) {
        return Err(vm.range_error("toString() radix must be between 2 and 36"));
    }
    if radix == 10.0 {
        if this.is_smi() && (0..10).contains(&this.as_smi()) {
            return vm.to_string(this);
        }
        return Ok(num_string(vm, x));
    }
    let s = to_radix_string(x, radix as u32);
    Ok(vm.new_str(&s))
}

fn to_fixed(vm: &mut Vm, this: Value, args: &[Value]) -> R<Value> {
    let x = this_number(vm, this, "toFixed")?;
    let f = vm.to_integer_or_infinity(arg(args, 0))?;
    if !(0.0..=100.0).contains(&f) {
        return Err(vm.range_error("toFixed() digits argument must be between 0 and 100"));
    }
    if !x.is_finite() || x.abs() >= 1e21 {
        return Ok(num_string(vm, x));
    }
    let s = to_fixed_string(x, f as usize);
    Ok(vm.new_str(&s))
}

fn to_exponential(vm: &mut Vm, this: Value, args: &[Value]) -> R<Value> {
    let x = this_number(vm, this, "toExponential")?;
    let fa = arg(args, 0);
    let f = vm.to_integer_or_infinity(fa)?;
    if !x.is_finite() {
        return Ok(num_string(vm, x));
    }
    if !(0.0..=100.0).contains(&f) {
        return Err(vm.range_error("toExponential() argument must be between 0 and 100"));
    }
    let s = to_exponential_string(x, if fa == Value::UNDEFINED { None } else { Some(f as usize) });
    Ok(vm.new_str(&s))
}

fn to_precision(vm: &mut Vm, this: Value, args: &[Value]) -> R<Value> {
    let x = this_number(vm, this, "toPrecision")?;
    let pa = arg(args, 0);
    if pa == Value::UNDEFINED {
        return Ok(num_string(vm, x));
    }
    let p = vm.to_integer_or_infinity(pa)?;
    if !x.is_finite() {
        return Ok(num_string(vm, x));
    }
    if !(1.0..=100.0).contains(&p) {
        return Err(vm.range_error("toPrecision() argument must be between 1 and 100"));
    }
    let s = to_precision_string(x, p as usize);
    Ok(vm.new_str(&s))
}

fn to_locale_string(vm: &mut Vm, this: Value, args: &[Value]) -> R<Value> {
    let x = this_number(vm, this, "toLocaleString")?;
    super::intl::numfmt::to_locale_string(vm, super::intl::numfmt::Dec::from_f64(x), arg(args, 0), arg(args, 1))
}
