//! Temporal.PlainTime

use super::fields;
use super::iso::*;
use super::ops::*;
use super::opts::*;
use super::tz::{self, Tz};
use super::*;
use crate::builtins::{arg, method};
use crate::object::R;
use crate::value::Value;
use crate::vm::Vm;

pub fn init(vm: &mut Vm, ns: Value) {
    let (proto, c) = define_type(vm, ns, T_PLAIN_TIME, "PlainTime", 0, ctor);
    method(vm, c, "from", 1, from);
    method(vm, c, "compare", 2, compare);
    getter!(vm, proto, "hour", |vm, t, _| field(vm, t, |x| x.h));
    getter!(vm, proto, "minute", |vm, t, _| field(vm, t, |x| x.mi));
    getter!(vm, proto, "second", |vm, t, _| field(vm, t, |x| x.s));
    getter!(vm, proto, "millisecond", |vm, t, _| field(vm, t, |x| x.ms));
    getter!(vm, proto, "microsecond", |vm, t, _| field(vm, t, |x| x.us));
    getter!(vm, proto, "nanosecond", |vm, t, _| field(vm, t, |x| x.ns));
    method(vm, proto, "with", 1, with);
    method(vm, proto, "add", 1, |vm, t, a| add_sub(vm, t, a, 1));
    method(vm, proto, "subtract", 1, |vm, t, a| add_sub(vm, t, a, -1));
    method(vm, proto, "until", 1, |vm, t, a| difference(vm, t, a, false));
    method(vm, proto, "since", 1, |vm, t, a| difference(vm, t, a, true));
    method(vm, proto, "round", 1, round);
    method(vm, proto, "equals", 1, equals);
    method(vm, proto, "toString", 0, to_string);
    method(vm, proto, "toJSON", 0, |vm, t, _| {
        let x = this_time(vm, t)?;
        let s = fmt_time(x, None);
        Ok(str_val(vm, &s))
    });
    method(vm, proto, "toLocaleString", 0, |vm, t, _| {
        let x = this_time(vm, t)?;
        let s = fmt_time(x, None);
        Ok(str_val(vm, &s))
    });
    reg_value_of(vm, proto);
}

pub fn this_time(vm: &mut Vm, this: Value) -> R<Time> {
    let a = this_slots(vm, this, T_PLAIN_TIME, "Temporal.PlainTime method")?;
    Ok(time_of(&a))
}

fn field(vm: &mut Vm, this: Value, f: fn(Time) -> i64) -> R<Value> {
    let t = this_time(vm, this)?;
    Ok(Value::smi(f(t) as i32))
}

pub fn create_time(vm: &mut Vm, t: Time, nt: Value) -> R<Value> {
    if !valid_time(t) {
        return range(vm, "time out of range");
    }
    let proto = proto_for(vm, nt, T_PLAIN_TIME)?;
    Ok(new_obj(
        vm,
        T_PLAIN_TIME,
        proto,
        &[t.h as i128, t.mi as i128, t.s as i128, t.ms as i128, t.us as i128, t.ns as i128],
    ))
}

fn ctor(vm: &mut Vm, _this: Value, args: &[Value]) -> R<Value> {
    if vm.native_new_target == Value::UNDEFINED {
        return type_err(vm, "Constructor Temporal.PlainTime requires 'new'");
    }
    let nt = vm.native_new_target;
    let mut a = [0i128; 6];
    for i in 0..6 {
        let v = arg(args, i);
        if v != Value::UNDEFINED {
            a[i] = to_int_trunc(vm, v)?;
        }
    }
    let r = regulate_time(a, false);
    let t = re(vm, r)?;
    create_time(vm, t, nt)
}

/// ToTemporalTime
pub fn to_time(vm: &mut Vm, item: Value, options: Value) -> R<Time> {
    if vm.heap_is_object(item) {
        if let Some((t, a)) = any_slots(vm, item) {
            match t {
                T_PLAIN_TIME => {
                    let o = options_object(vm, options)?;
                    overflow(vm, o)?;
                    return Ok(time_of(&a));
                }
                T_PLAIN_DATE_TIME => {
                    let o = options_object(vm, options)?;
                    overflow(vm, o)?;
                    return Ok(time_of(&a[3..]));
                }
                T_ZONED => {
                    let dt = tz::iso_datetime_for(Tz::from_slots(a[1], a[2]), a[0]);
                    let o = options_object(vm, options)?;
                    overflow(vm, o)?;
                    return Ok(dt.time);
                }
                _ => {}
            }
        }
        let f = fields::prepare(vm, item, fields::TIME, 0, false)?;
        if !f.any {
            return type_err(vm, "time-like has no time properties");
        }
        let o = options_object(vm, options)?;
        let ov = overflow(vm, o)?;
        return fields::regulate_time_fields(vm, f.time, ov);
    }
    if !vm.is_string(item) {
        return type_err(vm, "cannot convert to Temporal.PlainTime");
    }
    let s = vm.to_rust(item);
    let Some(p) = parse::parse_iso(&s, parse::Kind::Time) else {
        return range(vm, "invalid time string");
    };
    let o = options_object(vm, options)?;
    overflow(vm, o)?;
    match p.time {
        Some(t) => Ok(t),
        None => range(vm, "invalid time string"),
    }
}

fn from(vm: &mut Vm, _this: Value, args: &[Value]) -> R<Value> {
    let t = to_time(vm, arg(args, 0), arg(args, 1))?;
    create_time(vm, t, Value::UNDEFINED)
}

fn compare(vm: &mut Vm, _this: Value, args: &[Value]) -> R<Value> {
    let a = to_time(vm, arg(args, 0), Value::UNDEFINED)?;
    let b = to_time(vm, arg(args, 1), Value::UNDEFINED)?;
    Ok(Value::smi(compare_time(a, b)))
}

fn with(vm: &mut Vm, this: Value, args: &[Value]) -> R<Value> {
    let t = this_time(vm, this)?;
    let like = arg(args, 0);
    fields::reject_calendar_or_tz(vm, like)?;
    let over = fields::prepare(vm, like, fields::TIME, 0, false)?;
    if !over.any {
        return type_err(vm, "at least one time property is required");
    }
    let mut base = fields::from_time(t);
    fields::merge(&mut base, &over);
    let o = options_object(vm, arg(args, 1))?;
    let ov = overflow(vm, o)?;
    let r = fields::regulate_time_fields(vm, base.time, ov)?;
    create_time(vm, r, Value::UNDEFINED)
}

fn add_sub(vm: &mut Vm, this: Value, args: &[Value], sign: i128) -> R<Value> {
    let t = this_time(vm, this)?;
    let mut d = duration::to_duration(vm, arg(args, 0))?;
    if sign < 0 {
        d = d.negated();
    }
    let (_, r) = add_time(t, d.to_internal_24h().t);
    create_time(vm, r, Value::UNDEFINED)
}

fn difference(vm: &mut Vm, this: Value, args: &[Value], since: bool) -> R<Value> {
    let t = this_time(vm, this)?;
    let other = to_time(vm, arg(args, 0), Value::UNDEFINED)?;
    let o = options_object(vm, arg(args, 1))?;
    let st = difference_settings(vm, since, o, Group::Time, &[], NANOSECOND, HOUR)?;
    let diff = time_to_ns(other) - time_to_ns(t);
    let rounded = round_time_duration(diff, st.inc, st.smallest, st.mode);
    let mut r = dur_from_internal(&Idur { t: rounded, ..Idur::default() }, st.largest);
    if since {
        r = r.negated();
    }
    duration::create_duration(vm, r, Value::UNDEFINED)
}

fn round(vm: &mut Vm, this: Value, args: &[Value]) -> R<Value> {
    let t = this_time(vm, this)?;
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
    validate_increment(vm, inc, max_rounding_increment(smallest).unwrap_or(1000), false)?;
    let (_, r) = round_time(t, inc, smallest, mode);
    create_time(vm, r, Value::UNDEFINED)
}

fn equals(vm: &mut Vm, this: Value, args: &[Value]) -> R<Value> {
    let t = this_time(vm, this)?;
    let o = to_time(vm, arg(args, 0), Value::UNDEFINED)?;
    Ok(Value::bool(t == o))
}

fn to_string(vm: &mut Vm, this: Value, args: &[Value]) -> R<Value> {
    let t = this_time(vm, this)?;
    let o = options_object(vm, arg(args, 0))?;
    let digits = fractional_digits(vm, o)?;
    let mode = rounding_mode(vm, o, TRUNC)?;
    let smallest = unit_option(vm, o, "smallestUnit")?;
    validate_unit(vm, smallest, Group::Time, false)?;
    if smallest == Some(HOUR) {
        return range(vm, "smallestUnit must be minute or smaller");
    }
    let p = seconds_precision(smallest, digits);
    let (_, r) = round_time(t, p.inc, p.unit, mode);
    let s = if p.minute { alloc::format!("{:02}:{:02}", r.h, r.mi) } else { fmt_time(r, p.digits) };
    Ok(str_val(vm, &s))
}
