//! オプション・引数の読み取りと変換（VM に触れるもの）

use super::iso::PR;
use super::ops::*;
use crate::convert::Hint;
use crate::object::R;
use crate::value::Value;
use crate::vm::Vm;
use alloc::string::String;

pub const AUTO: u8 = 255;

pub fn re<T>(vm: &mut Vm, r: PR<T>) -> R<T> {
    r.map_err(|m| vm.range_error(m))
}

pub fn range<T>(vm: &mut Vm, msg: &str) -> R<T> {
    Err(vm.range_error(msg))
}

pub fn type_err<T>(vm: &mut Vm, msg: &str) -> R<T> {
    Err(vm.type_error(msg))
}

pub fn get(vm: &mut Vm, o: Value, name: &str) -> R<Value> {
    let k = vm.key_from_str(name);
    vm.get(o, k, o)
}

pub fn is_object(vm: &Vm, v: Value) -> bool {
    vm.heap_is_object(v)
}

/// GetOptionsObject。undefined は undefined のまま返す（以降の読み取りは undefined）
pub fn options_object(vm: &mut Vm, v: Value) -> R<Value> {
    if v == Value::UNDEFINED || vm.heap_is_object(v) {
        return Ok(v);
    }
    type_err(vm, "options must be an object or undefined")
}

pub fn opt(vm: &mut Vm, o: Value, name: &str) -> R<Value> {
    if o == Value::UNDEFINED { Ok(Value::UNDEFINED) } else { get(vm, o, name) }
}

/// 文字列のオプションを読んで、allowed の何番目か
pub fn string_option(vm: &mut Vm, o: Value, name: &str, allowed: &[&str], default: usize) -> R<usize> {
    let v = opt(vm, o, name)?;
    if v == Value::UNDEFINED {
        return Ok(default);
    }
    let s = vm.to_rust_string(v)?;
    match allowed.iter().position(|a| *a == s) {
        Some(i) => Ok(i),
        None => range(vm, &alloc::format!("invalid value for option {}", name)),
    }
}

/// true = constrain
pub fn overflow(vm: &mut Vm, o: Value) -> R<bool> {
    Ok(string_option(vm, o, "overflow", &["constrain", "reject"], 0)? == 0)
}

pub fn disambiguation(vm: &mut Vm, o: Value) -> R<u8> {
    Ok(string_option(vm, o, "disambiguation", &["compatible", "earlier", "later", "reject"], 0)? as u8)
}

/// 0 use, 1 prefer, 2 ignore, 3 reject
pub fn offset_option(vm: &mut Vm, o: Value, default: u8) -> R<u8> {
    Ok(string_option(vm, o, "offset", &["use", "prefer", "ignore", "reject"], default as usize)? as u8)
}

pub fn rounding_mode(vm: &mut Vm, o: Value, default: u8) -> R<u8> {
    let names = ["ceil", "floor", "expand", "trunc", "halfCeil", "halfFloor", "halfExpand", "halfTrunc", "halfEven"];
    Ok(string_option(vm, o, "roundingMode", &names, default as usize)? as u8)
}

pub fn rounding_increment(vm: &mut Vm, o: Value) -> R<i128> {
    let v = opt(vm, o, "roundingIncrement")?;
    if v == Value::UNDEFINED {
        return Ok(1);
    }
    let n = to_int_trunc(vm, v)?;
    if !(1..=1_000_000_000).contains(&n) {
        return range(vm, "roundingIncrement out of range");
    }
    Ok(n)
}

pub fn validate_increment(vm: &mut Vm, inc: i128, dividend: i128, inclusive: bool) -> R<()> {
    let max = if inclusive { dividend } else { dividend - 1 };
    if inc > max || dividend % inc != 0 {
        return range(vm, "invalid roundingIncrement");
    }
    Ok(())
}

pub fn unit_from_name(s: &str) -> Option<u8> {
    for (i, n) in UNIT_NAMES.iter().enumerate() {
        if *n == s {
            return Some(i as u8);
        }
        if s.len() == n.len() + 1 && s.starts_with(n) && s.ends_with('s') {
            return Some(i as u8);
        }
    }
    None
}

/// GetTemporalUnitValuedOption。None は未指定、Some(AUTO) は "auto"
pub fn unit_option(vm: &mut Vm, o: Value, key: &str) -> R<Option<u8>> {
    let v = opt(vm, o, key)?;
    if v == Value::UNDEFINED {
        return Ok(None);
    }
    let s = vm.to_rust_string(v)?;
    if s == "auto" {
        return Ok(Some(AUTO));
    }
    match unit_from_name(&s) {
        Some(u) => Ok(Some(u)),
        None => range(vm, &alloc::format!("invalid unit {}", s)),
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Group {
    Date,
    Time,
    DateTime,
}

pub fn validate_unit(vm: &mut Vm, u: Option<u8>, group: Group, allow_auto: bool) -> R<()> {
    match u {
        None => Ok(()),
        Some(AUTO) => {
            if allow_auto {
                Ok(())
            } else {
                range(vm, "invalid unit auto")
            }
        }
        Some(u) => {
            let bad = match group {
                Group::Date => u > DAY,
                Group::Time => u < HOUR,
                Group::DateTime => false,
            };
            if bad { range(vm, "unit not allowed here") } else { Ok(()) }
        }
    }
}

/// None は auto
pub fn fractional_digits(vm: &mut Vm, o: Value) -> R<Option<u8>> {
    let v = opt(vm, o, "fractionalSecondDigits")?;
    if v == Value::UNDEFINED {
        return Ok(None);
    }
    if !vm.is_number(v) {
        let s = vm.to_rust_string(v)?;
        if s == "auto" {
            return Ok(None);
        }
        return range(vm, "invalid fractionalSecondDigits");
    }
    let n = vm.num(v);
    if !n.is_finite() {
        return range(vm, "invalid fractionalSecondDigits");
    }
    let f = libm::floor(n);
    if !(0.0..=9.0).contains(&f) {
        return range(vm, "invalid fractionalSecondDigits");
    }
    Ok(Some(f as u8))
}

/// 0 auto, 1 always, 2 never, 3 critical
pub fn calendar_name(vm: &mut Vm, o: Value) -> R<u8> {
    Ok(string_option(vm, o, "calendarName", &["auto", "always", "never", "critical"], 0)? as u8)
}

pub struct SecondsPrecision {
    /// None は auto。Some(-1 相当は使わない)
    pub digits: Option<u8>,
    pub unit: u8,
    pub inc: i128,
    pub minute: bool,
}

pub fn seconds_precision(smallest: Option<u8>, digits: Option<u8>) -> SecondsPrecision {
    match smallest {
        Some(MINUTE) => SecondsPrecision { digits: Some(0), unit: MINUTE, inc: 1, minute: true },
        Some(SECOND) => SecondsPrecision { digits: Some(0), unit: SECOND, inc: 1, minute: false },
        Some(MILLISECOND) => SecondsPrecision { digits: Some(3), unit: MILLISECOND, inc: 1, minute: false },
        Some(MICROSECOND) => SecondsPrecision { digits: Some(6), unit: MICROSECOND, inc: 1, minute: false },
        Some(NANOSECOND) => SecondsPrecision { digits: Some(9), unit: NANOSECOND, inc: 1, minute: false },
        _ => match digits {
            None => SecondsPrecision { digits: None, unit: NANOSECOND, inc: 1, minute: false },
            Some(0) => SecondsPrecision { digits: Some(0), unit: SECOND, inc: 1, minute: false },
            Some(d) if d <= 3 => {
                SecondsPrecision { digits: Some(d), unit: MILLISECOND, inc: 10i128.pow(3 - d as u32), minute: false }
            }
            Some(d) if d <= 6 => {
                SecondsPrecision { digits: Some(d), unit: MICROSECOND, inc: 10i128.pow(6 - d as u32), minute: false }
            }
            Some(d) => SecondsPrecision { digits: Some(d), unit: NANOSECOND, inc: 10i128.pow(9 - d as u32), minute: false },
        },
    }
}

// ---- 数値の変換 ----

/// ToIntegerWithTruncation
pub fn to_int_trunc(vm: &mut Vm, v: Value) -> R<i128> {
    let n = vm.to_number(v)?;
    if !n.is_finite() {
        return range(vm, "number must be finite");
    }
    Ok(clamp_f64(libm::trunc(n)))
}

pub fn to_pos_int_trunc(vm: &mut Vm, v: Value) -> R<i128> {
    let n = to_int_trunc(vm, v)?;
    if n <= 0 {
        return range(vm, "number must be positive");
    }
    Ok(n)
}

/// ToIntegerIfIntegral
pub fn to_int_integral(vm: &mut Vm, v: Value) -> R<i128> {
    let n = vm.to_number(v)?;
    if !n.is_finite() || libm::trunc(n) != n {
        return range(vm, "number must be an integer");
    }
    Ok(clamp_f64(n))
}

fn clamp_f64(n: f64) -> i128 {
    let lim = (1u128 << 96) as f64;
    if n >= lim {
        1i128 << 96
    } else if n <= -lim {
        -(1i128 << 96)
    } else {
        n as i128
    }
}

/// ToPrimitive(string) して文字列であること
pub fn prim_string(vm: &mut Vm, v: Value) -> R<String> {
    let p = vm.to_primitive(v, Hint::String)?;
    if !vm.is_string(p) {
        return type_err(vm, "expected a string");
    }
    Ok(vm.to_rust(p))
}

pub fn new_string(vm: &mut Vm, s: &str) -> Value {
    vm.new_str(s)
}

pub struct Settings {
    pub largest: u8,
    pub smallest: u8,
    pub inc: i128,
    pub mode: u8,
}

/// GetDifferenceSettings
pub fn difference_settings(
    vm: &mut Vm,
    since: bool,
    o: Value,
    group: Group,
    disallowed: &[u8],
    fallback_smallest: u8,
    smallest_largest_default: u8,
) -> R<Settings> {
    let largest_opt = unit_option(vm, o, "largestUnit")?;
    let inc = rounding_increment(vm, o)?;
    let mut mode = rounding_mode(vm, o, TRUNC)?;
    let smallest_opt = unit_option(vm, o, "smallestUnit")?;
    validate_unit(vm, largest_opt, group, true)?;
    let largest_auto = matches!(largest_opt, None | Some(AUTO));
    if let Some(l) = largest_opt {
        if l != AUTO && disallowed.contains(&l) {
            return range(vm, "largestUnit not allowed");
        }
    }
    if since {
        mode = negate_mode(mode);
    }
    validate_unit(vm, smallest_opt, group, false)?;
    let smallest = smallest_opt.unwrap_or(fallback_smallest);
    if disallowed.contains(&smallest) {
        return range(vm, "smallestUnit not allowed");
    }
    let default_largest = smallest_largest_default.min(smallest);
    let largest = if largest_auto { default_largest } else { largest_opt.unwrap() };
    if largest.min(smallest) != largest {
        return range(vm, "largestUnit must be larger than smallestUnit");
    }
    if let Some(max) = max_rounding_increment(smallest) {
        validate_increment(vm, inc, max, false)?;
    }
    Ok(Settings { largest, smallest, inc, mode })
}
