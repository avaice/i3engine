//! Temporal.Instant

use super::iso::*;
use super::ops::*;
use super::opts::*;
use super::tz::{self, Tz};
use super::*;
use crate::builtins::bigint;
use crate::builtins::{arg, method};
use crate::convert::Hint;
use crate::object::R;
use crate::value::Value;
use crate::vm::Vm;

pub fn init(vm: &mut Vm, ns: Value) {
    let (proto, c) = define_type(vm, ns, T_INSTANT, "Instant", 1, ctor);
    method(vm, c, "from", 1, from);
    method(vm, c, "fromEpochMilliseconds", 1, from_epoch_ms);
    method(vm, c, "fromEpochNanoseconds", 1, from_epoch_ns);
    method(vm, c, "compare", 2, compare);
    getter!(vm, proto, "epochMilliseconds", |vm, t, _| {
        let ns = this_instant(vm, t)?;
        Ok(vm.number(floor_div(ns, NS_PER_MS) as f64))
    });
    getter!(vm, proto, "epochNanoseconds", |vm, t, _| {
        let ns = this_instant(vm, t)?;
        Ok(bigint::from_i128(vm, ns))
    });
    method(vm, proto, "add", 1, |vm, t, a| add_sub(vm, t, a, 1));
    method(vm, proto, "subtract", 1, |vm, t, a| add_sub(vm, t, a, -1));
    method(vm, proto, "until", 1, |vm, t, a| difference(vm, t, a, false));
    method(vm, proto, "since", 1, |vm, t, a| difference(vm, t, a, true));
    method(vm, proto, "round", 1, round);
    method(vm, proto, "equals", 1, |vm, t, a| {
        let x = this_instant(vm, t)?;
        let y = to_instant(vm, arg(a, 0))?;
        Ok(Value::bool(x == y))
    });
    method(vm, proto, "toString", 0, to_string);
    method(vm, proto, "toJSON", 0, |vm, t, _| {
        let x = this_instant(vm, t)?;
        let s = instant_string(x, None, None, 0);
        Ok(str_val(vm, &s))
    });
    method(vm, proto, "toLocaleString", 0, |vm, t, _| {
        let x = this_instant(vm, t)?;
        let s = instant_string(x, None, None, 0);
        Ok(str_val(vm, &s))
    });
    reg_value_of(vm, proto);
    method(vm, proto, "toZonedDateTimeISO", 1, |vm, t, a| {
        let x = this_instant(vm, t)?;
        let z = to_time_zone(vm, arg(a, 0))?;
        zoned::create_zoned(vm, x, z, Value::UNDEFINED)
    });
}

pub fn this_instant(vm: &mut Vm, this: Value) -> R<i128> {
    Ok(this_slots(vm, this, T_INSTANT, "Temporal.Instant method")?[0])
}

pub fn create_instant(vm: &mut Vm, ns: i128, nt: Value) -> R<Value> {
    if !instant_within_limits(ns) {
        return range(vm, "epoch nanoseconds out of range");
    }
    let proto = proto_for(vm, nt, T_INSTANT)?;
    Ok(new_obj(vm, T_INSTANT, proto, &[ns]))
}

fn to_epoch_ns(vm: &mut Vm, v: Value) -> R<i128> {
    let b = bigint::to_bigint(vm, v)?;
    match bigint::to_i128_wide(vm, b) {
        Some(n) if instant_within_limits(n) => Ok(n),
        _ => range(vm, "epoch nanoseconds out of range"),
    }
}

fn ctor(vm: &mut Vm, _this: Value, args: &[Value]) -> R<Value> {
    if vm.native_new_target == Value::UNDEFINED {
        return type_err(vm, "Constructor Temporal.Instant requires 'new'");
    }
    let nt = vm.native_new_target;
    let ns = to_epoch_ns(vm, arg(args, 0))?;
    create_instant(vm, ns, nt)
}

/// ToTemporalInstant
pub fn to_instant(vm: &mut Vm, item: Value) -> R<i128> {
    let mut item = item;
    if vm.heap_is_object(item) {
        if let Some((t, a)) = any_slots(vm, item) {
            if t == T_INSTANT || t == T_ZONED {
                return Ok(a[0]);
            }
        }
        item = vm.to_primitive(item, Hint::String)?;
    }
    if !vm.is_string(item) {
        return type_err(vm, "cannot convert to Temporal.Instant");
    }
    let s = vm.to_rust(item);
    let Some(p) = parse::parse_iso(&s, parse::Kind::Instant) else {
        return range(vm, "invalid instant string");
    };
    let (Some(date), Some(time)) = (p.date, p.time) else { return range(vm, "invalid instant string") };
    if !valid_date(date.y, date.m, date.d) {
        return range(vm, "invalid date");
    }
    let off = if p.z { 0 } else { p.offset.unwrap_or(0) };
    let dt = DateTime { date, time };
    if !datetime_within_limits(dt) {
        return range(vm, "instant out of range");
    }
    let ns = utc_epoch_ns(dt) - off;
    if !instant_within_limits(ns) {
        return range(vm, "instant out of range");
    }
    Ok(ns)
}

fn from(vm: &mut Vm, _this: Value, args: &[Value]) -> R<Value> {
    let ns = to_instant(vm, arg(args, 0))?;
    create_instant(vm, ns, Value::UNDEFINED)
}

fn from_epoch_ms(vm: &mut Vm, _this: Value, args: &[Value]) -> R<Value> {
    let n = vm.to_number(arg(args, 0))?;
    if !n.is_finite() || libm::trunc(n) != n {
        return range(vm, "epoch milliseconds must be an integer");
    }
    if n.abs() > 8.64e15 {
        return range(vm, "epoch milliseconds out of range");
    }
    create_instant(vm, n as i128 * NS_PER_MS, Value::UNDEFINED)
}

fn from_epoch_ns(vm: &mut Vm, _this: Value, args: &[Value]) -> R<Value> {
    let ns = to_epoch_ns(vm, arg(args, 0))?;
    create_instant(vm, ns, Value::UNDEFINED)
}

fn compare(vm: &mut Vm, _this: Value, args: &[Value]) -> R<Value> {
    let a = to_instant(vm, arg(args, 0))?;
    let b = to_instant(vm, arg(args, 1))?;
    Ok(Value::smi((a > b) as i32 - (a < b) as i32))
}

fn add_sub(vm: &mut Vm, this: Value, args: &[Value], sign: i128) -> R<Value> {
    let ns = this_instant(vm, this)?;
    let mut d = duration::to_duration(vm, arg(args, 0))?;
    if sign < 0 {
        d = d.negated();
    }
    if d.y != 0 || d.mo != 0 || d.w != 0 || d.d != 0 {
        return range(vm, "Instant arithmetic does not allow calendar units");
    }
    let r = add_instant(ns, d.time_ns());
    let r = re(vm, r)?;
    create_instant(vm, r, Value::UNDEFINED)
}

fn difference(vm: &mut Vm, this: Value, args: &[Value], since: bool) -> R<Value> {
    let ns = this_instant(vm, this)?;
    let other = to_instant(vm, arg(args, 0))?;
    let o = options_object(vm, arg(args, 1))?;
    let st = difference_settings(vm, since, o, Group::Time, &[], NANOSECOND, SECOND)?;
    let diff = round_time_duration(other - ns, st.inc, st.smallest, st.mode);
    let mut r = dur_from_internal(&Idur { t: diff, ..Idur::default() }, st.largest);
    if since {
        r = r.negated();
    }
    duration::create_duration(vm, r, Value::UNDEFINED)
}

fn round(vm: &mut Vm, this: Value, args: &[Value]) -> R<Value> {
    let ns = this_instant(vm, this)?;
    let a = arg(args, 0);
    if a == Value::UNDEFINED {
        return type_err(vm, "options is required");
    }
    let o = if vm.is_string(a) {
        let o = vm.new_plain_with(Value::NULL, 2);
        let k = vm.key_from_str("smallestUnit");
        vm.put(o, k, a, crate::shape::DEFAULT);
        o
    } else {
        options_object(vm, a)?
    };
    let inc = rounding_increment(vm, o)?;
    let mode = rounding_mode(vm, o, HALF_EXPAND)?;
    let smallest = unit_option(vm, o, "smallestUnit")?;
    validate_unit(vm, smallest, Group::Time, false)?;
    let Some(smallest) = smallest else { return range(vm, "smallestUnit is required") };
    validate_increment(vm, inc, NS_PER_DAY / ns_per_unit(smallest), true)?;
    let r = round_as_if_positive(ns, ns_per_unit(smallest) * inc, mode);
    create_instant(vm, r, Value::UNDEFINED)
}

/// tz が Some なら、その時間帯でのオフセット付きで
pub fn instant_string(ns: i128, z: Option<Tz>, digits: Option<u8>, minute: u8) -> String {
    let off = z.map(|z| z.offset_ns(ns)).unwrap_or(0);
    let dt = tz::iso_datetime_for(z.unwrap_or(Tz::Utc), ns);
    let t = if minute == 1 { alloc::format!("{:02}:{:02}", dt.time.h, dt.time.mi) } else { fmt_time(dt.time, digits) };
    let tail = match z {
        None => String::from("Z"),
        Some(_) => tz::format_offset_rounded(off),
    };
    alloc::format!("{}T{}{}", fmt_date(dt.date), t, tail)
}

fn to_string(vm: &mut Vm, this: Value, args: &[Value]) -> R<Value> {
    let ns = this_instant(vm, this)?;
    let o = options_object(vm, arg(args, 0))?;
    let digits = fractional_digits(vm, o)?;
    let mode = rounding_mode(vm, o, TRUNC)?;
    let smallest = unit_option(vm, o, "smallestUnit")?;
    let tzv = opt(vm, o, "timeZone")?;
    validate_unit(vm, smallest, Group::Time, false)?;
    if smallest == Some(HOUR) {
        return range(vm, "smallestUnit must be minute or smaller");
    }
    let z = if tzv != Value::UNDEFINED { Some(to_time_zone(vm, tzv)?) } else { None };
    let p = seconds_precision(smallest, digits);
    let r = round_as_if_positive(ns, ns_per_unit(p.unit) * p.inc, mode);
    if !instant_within_limits(r) {
        return range(vm, "instant out of range");
    }
    let s = instant_string(r, z, p.digits, p.minute as u8);
    Ok(str_val(vm, &s))
}
