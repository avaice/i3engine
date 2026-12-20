//! Temporal.PlainDateTime

use super::fields;
use super::iso::*;
use super::ops::*;
use super::opts::*;
use super::plain_date::{ctor_calendar, read_calendar};
use super::tz::{self, Tz};
use super::*;
use crate::builtins::{arg, method};
use crate::object::R;
use crate::value::Value;
use crate::vm::Vm;

pub fn init(vm: &mut Vm, ns: Value) {
    let (proto, c) = define_type(vm, ns, T_PLAIN_DATE_TIME, "PlainDateTime", 3, ctor);
    method(vm, c, "from", 1, from);
    method(vm, c, "compare", 2, compare);
    getter!(vm, proto, "calendarId", |vm, t, _| {
        this_dt(vm, t)?;
        Ok(str_val(vm, "iso8601"))
    });
    getter!(vm, proto, "era", |vm, t, _| {
        this_dt(vm, t)?;
        Ok(Value::UNDEFINED)
    });
    getter!(vm, proto, "eraYear", |vm, t, _| {
        this_dt(vm, t)?;
        Ok(Value::UNDEFINED)
    });
    getter!(vm, proto, "year", |vm, t, _| {
        let d = this_dt(vm, t)?;
        Ok(vm.number(d.date.y as f64))
    });
    getter!(vm, proto, "month", |vm, t, _| Ok(Value::smi(this_dt(vm, t)?.date.m as i32)));
    getter!(vm, proto, "monthCode", |vm, t, _| {
        let d = this_dt(vm, t)?;
        let s = fields::month_code_str(d.date.m);
        Ok(str_val(vm, &s))
    });
    getter!(vm, proto, "day", |vm, t, _| Ok(Value::smi(this_dt(vm, t)?.date.d as i32)));
    getter!(vm, proto, "hour", |vm, t, _| Ok(Value::smi(this_dt(vm, t)?.time.h as i32)));
    getter!(vm, proto, "minute", |vm, t, _| Ok(Value::smi(this_dt(vm, t)?.time.mi as i32)));
    getter!(vm, proto, "second", |vm, t, _| Ok(Value::smi(this_dt(vm, t)?.time.s as i32)));
    getter!(vm, proto, "millisecond", |vm, t, _| Ok(Value::smi(this_dt(vm, t)?.time.ms as i32)));
    getter!(vm, proto, "microsecond", |vm, t, _| Ok(Value::smi(this_dt(vm, t)?.time.us as i32)));
    getter!(vm, proto, "nanosecond", |vm, t, _| Ok(Value::smi(this_dt(vm, t)?.time.ns as i32)));
    getter!(vm, proto, "dayOfWeek", |vm, t, _| Ok(Value::smi(day_of_week(this_dt(vm, t)?.date) as i32)));
    getter!(vm, proto, "dayOfYear", |vm, t, _| Ok(Value::smi(day_of_year(this_dt(vm, t)?.date) as i32)));
    getter!(vm, proto, "weekOfYear", |vm, t, _| Ok(Value::smi(week_of_year(this_dt(vm, t)?.date).0 as i32)));
    getter!(vm, proto, "yearOfWeek", |vm, t, _| {
        let d = this_dt(vm, t)?;
        Ok(vm.number(week_of_year(d.date).1 as f64))
    });
    getter!(vm, proto, "daysInWeek", |vm, t, _| {
        this_dt(vm, t)?;
        Ok(Value::smi(7))
    });
    getter!(vm, proto, "daysInMonth", |vm, t, _| {
        let d = this_dt(vm, t)?.date;
        Ok(Value::smi(days_in_month(d.y, d.m) as i32))
    });
    getter!(vm, proto, "daysInYear", |vm, t, _| Ok(Value::smi(days_in_year(this_dt(vm, t)?.date.y) as i32)));
    getter!(vm, proto, "monthsInYear", |vm, t, _| {
        this_dt(vm, t)?;
        Ok(Value::smi(12))
    });
    getter!(vm, proto, "inLeapYear", |vm, t, _| Ok(Value::bool(is_leap(this_dt(vm, t)?.date.y))));
    method(vm, proto, "with", 1, with);
    method(vm, proto, "withPlainTime", 0, with_plain_time);
    method(vm, proto, "withCalendar", 1, |vm, t, a| {
        let d = this_dt(vm, t)?;
        to_calendar(vm, arg(a, 0))?;
        create_datetime(vm, d, Value::UNDEFINED)
    });
    method(vm, proto, "add", 1, |vm, t, a| add_sub(vm, t, a, 1));
    method(vm, proto, "subtract", 1, |vm, t, a| add_sub(vm, t, a, -1));
    method(vm, proto, "until", 1, |vm, t, a| difference(vm, t, a, false));
    method(vm, proto, "since", 1, |vm, t, a| difference(vm, t, a, true));
    method(vm, proto, "round", 1, round);
    method(vm, proto, "equals", 1, |vm, t, a| {
        let d = this_dt(vm, t)?;
        let o = to_datetime(vm, arg(a, 0), Value::UNDEFINED)?;
        Ok(Value::bool(d == o))
    });
    method(vm, proto, "toString", 0, to_string);
    method(vm, proto, "toJSON", 0, |vm, t, _| {
        let d = this_dt(vm, t)?;
        let s = alloc::format!("{}T{}", fmt_date(d.date), fmt_time(d.time, None));
        Ok(str_val(vm, &s))
    });
    method(vm, proto, "toLocaleString", 0, |vm, t, _| {
        let d = this_dt(vm, t)?;
        let s = alloc::format!("{}T{}", fmt_date(d.date), fmt_time(d.time, None));
        Ok(str_val(vm, &s))
    });
    reg_value_of(vm, proto);
    method(vm, proto, "toZonedDateTime", 1, to_zoned);
    method(vm, proto, "toPlainDate", 0, |vm, t, _| {
        let d = this_dt(vm, t)?;
        plain_date::create_date(vm, d.date, Value::UNDEFINED)
    });
    method(vm, proto, "toPlainTime", 0, |vm, t, _| {
        let d = this_dt(vm, t)?;
        plain_time::create_time(vm, d.time, Value::UNDEFINED)
    });
}

pub fn this_dt(vm: &mut Vm, this: Value) -> R<DateTime> {
    let a = this_slots(vm, this, T_PLAIN_DATE_TIME, "Temporal.PlainDateTime method")?;
    Ok(datetime_of(&a))
}

pub fn create_datetime(vm: &mut Vm, dt: DateTime, nt: Value) -> R<Value> {
    if !valid_date(dt.date.y, dt.date.m, dt.date.d) || !valid_time(dt.time) || !datetime_within_limits(dt) {
        return range(vm, "date-time out of range");
    }
    let proto = proto_for(vm, nt, T_PLAIN_DATE_TIME)?;
    Ok(new_obj(vm, T_PLAIN_DATE_TIME, proto, &dt_slots(dt)))
}

fn ctor(vm: &mut Vm, _this: Value, args: &[Value]) -> R<Value> {
    if vm.native_new_target == Value::UNDEFINED {
        return type_err(vm, "Constructor Temporal.PlainDateTime requires 'new'");
    }
    let nt = vm.native_new_target;
    let y = to_int_trunc(vm, arg(args, 0))?;
    let m = to_int_trunc(vm, arg(args, 1))?;
    let d = to_int_trunc(vm, arg(args, 2))?;
    let mut t = [0i128; 6];
    for i in 0..6 {
        let v = arg(args, 3 + i);
        if v != Value::UNDEFINED {
            t[i] = to_int_trunc(vm, v)?;
        }
    }
    ctor_calendar(vm, arg(args, 9))?;
    if y.abs() > 1 << 40 || m > 1 << 40 || d > 1 << 40 {
        return range(vm, "date out of range");
    }
    let r = regulate_time(t, false);
    let time = re(vm, r)?;
    create_datetime(vm, DateTime { date: Date { y: y as i64, m: m as i64, d: d as i64 }, time }, nt)
}

/// ToTemporalDateTime
pub fn to_datetime(vm: &mut Vm, item: Value, options: Value) -> R<DateTime> {
    if vm.heap_is_object(item) {
        if let Some((t, a)) = any_slots(vm, item) {
            match t {
                T_PLAIN_DATE_TIME => {
                    let o = options_object(vm, options)?;
                    overflow(vm, o)?;
                    return Ok(datetime_of(&a));
                }
                T_ZONED => {
                    let dt = tz::iso_datetime_for(Tz::from_slots(a[1], a[2]), a[0]);
                    let o = options_object(vm, options)?;
                    overflow(vm, o)?;
                    return Ok(dt);
                }
                T_PLAIN_DATE => {
                    let o = options_object(vm, options)?;
                    overflow(vm, o)?;
                    return Ok(DateTime { date: date_of(&a), time: midnight() });
                }
                _ => {}
            }
        }
        read_calendar(vm, item)?;
        let f = fields::prepare(vm, item, fields::DATE | fields::TIME, 0, true)?;
        let o = options_object(vm, options)?;
        let ov = overflow(vm, o)?;
        return interpret_fields(vm, &f, ov);
    }
    if !vm.is_string(item) {
        return type_err(vm, "cannot convert to Temporal.PlainDateTime");
    }
    let s = vm.to_rust(item);
    let p = plain_date::parse_date_string(vm, &s, parse::Kind::DateTime)?;
    let o = options_object(vm, options)?;
    overflow(vm, o)?;
    let date = plain_date::date_from_parsed(vm, &p)?;
    let dt = DateTime { date, time: p.time.unwrap_or_else(midnight) };
    if !datetime_within_limits(dt) {
        return range(vm, "date-time out of range");
    }
    Ok(dt)
}

pub fn interpret_fields(vm: &mut Vm, f: &fields::F, constrain: bool) -> R<DateTime> {
    let date = fields::date_from_fields(vm, f, constrain)?;
    let time = fields::regulate_time_fields(vm, f.time, constrain)?;
    let dt = DateTime { date, time };
    if !datetime_within_limits(dt) {
        return range(vm, "date-time out of range");
    }
    Ok(dt)
}

fn from(vm: &mut Vm, _this: Value, args: &[Value]) -> R<Value> {
    let d = to_datetime(vm, arg(args, 0), arg(args, 1))?;
    create_datetime(vm, d, Value::UNDEFINED)
}

fn compare(vm: &mut Vm, _this: Value, args: &[Value]) -> R<Value> {
    let a = to_datetime(vm, arg(args, 0), Value::UNDEFINED)?;
    let b = to_datetime(vm, arg(args, 1), Value::UNDEFINED)?;
    Ok(Value::smi(compare_datetime(a, b)))
}

fn with(vm: &mut Vm, this: Value, args: &[Value]) -> R<Value> {
    let d = this_dt(vm, this)?;
    let like = arg(args, 0);
    fields::reject_calendar_or_tz(vm, like)?;
    let mut base = fields::from_date(d.date);
    base.time = fields::from_time(d.time).time;
    let over = fields::prepare(vm, like, fields::DATE | fields::TIME, 0, false)?;
    if !over.any {
        return type_err(vm, "at least one property is required");
    }
    fields::merge(&mut base, &over);
    let o = options_object(vm, arg(args, 1))?;
    let ov = overflow(vm, o)?;
    let r = interpret_fields(vm, &base, ov)?;
    create_datetime(vm, r, Value::UNDEFINED)
}

fn with_plain_time(vm: &mut Vm, this: Value, args: &[Value]) -> R<Value> {
    let d = this_dt(vm, this)?;
    let t = match arg(args, 0) {
        Value::UNDEFINED => midnight(),
        v => plain_time::to_time(vm, v, Value::UNDEFINED)?,
    };
    create_datetime(vm, DateTime { date: d.date, time: t }, Value::UNDEFINED)
}

pub fn add_to_datetime(vm: &mut Vm, dt: DateTime, dur: &Dur, constrain: bool) -> R<DateTime> {
    let i = dur.to_internal_24h();
    let (days, time) = add_time(dt.time, i.t);
    let date = add_date(dt.date, i.y, i.mo, i.w, days, constrain);
    let date = re(vm, date)?;
    let r = DateTime { date, time };
    if !datetime_within_limits(r) {
        return range(vm, "date-time out of range");
    }
    Ok(r)
}

fn add_sub(vm: &mut Vm, this: Value, args: &[Value], sign: i128) -> R<Value> {
    let dt = this_dt(vm, this)?;
    let mut dur = duration::to_duration(vm, arg(args, 0))?;
    if sign < 0 {
        dur = dur.negated();
    }
    let o = options_object(vm, arg(args, 1))?;
    let ov = overflow(vm, o)?;
    let r = add_to_datetime(vm, dt, &dur, ov)?;
    create_datetime(vm, r, Value::UNDEFINED)
}

fn difference(vm: &mut Vm, this: Value, args: &[Value], since: bool) -> R<Value> {
    let dt = this_dt(vm, this)?;
    let other = to_datetime(vm, arg(args, 0), Value::UNDEFINED)?;
    let o = options_object(vm, arg(args, 1))?;
    let st = difference_settings(vm, since, o, Group::DateTime, &[], NANOSECOND, DAY)?;
    let i = difference_plain_datetime_rounded(dt, other, st.largest, st.inc, st.smallest, st.mode);
    let i = re(vm, i)?;
    let mut r = dur_from_internal(&i, st.largest);
    if since {
        r = r.negated();
    }
    duration::create_duration(vm, r, Value::UNDEFINED)
}

fn round(vm: &mut Vm, this: Value, args: &[Value]) -> R<Value> {
    let dt = this_dt(vm, this)?;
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
    if smallest != Some(DAY) {
        validate_unit(vm, smallest, Group::Time, false)?;
    }
    let Some(smallest) = smallest else { return range(vm, "smallestUnit is required") };
    if smallest == DAY {
        validate_increment(vm, inc, 1, true)?;
    } else {
        validate_increment(vm, inc, max_rounding_increment(smallest).unwrap_or(1000), false)?;
    }
    let r = round_datetime(dt, inc, smallest, mode);
    create_datetime(vm, r, Value::UNDEFINED)
}

fn to_string(vm: &mut Vm, this: Value, args: &[Value]) -> R<Value> {
    let dt = this_dt(vm, this)?;
    let o = options_object(vm, arg(args, 0))?;
    let show = calendar_name(vm, o)?;
    let digits = fractional_digits(vm, o)?;
    let mode = rounding_mode(vm, o, TRUNC)?;
    let smallest = unit_option(vm, o, "smallestUnit")?;
    validate_unit(vm, smallest, Group::Time, false)?;
    if smallest == Some(HOUR) {
        return range(vm, "smallestUnit must be minute or smaller");
    }
    let p = seconds_precision(smallest, digits);
    let r = round_datetime(dt, p.inc, p.unit, mode);
    if !datetime_within_limits(r) {
        return range(vm, "date-time out of range");
    }
    let t = if p.minute { alloc::format!("{:02}:{:02}", r.time.h, r.time.mi) } else { fmt_time(r.time, p.digits) };
    let s = alloc::format!("{}T{}{}", fmt_date(r.date), t, calendar_suffix(show));
    Ok(str_val(vm, &s))
}

fn to_zoned(vm: &mut Vm, this: Value, args: &[Value]) -> R<Value> {
    let dt = this_dt(vm, this)?;
    let z = to_time_zone(vm, arg(args, 0))?;
    let o = options_object(vm, arg(args, 1))?;
    let dis = disambiguation(vm, o)?;
    let ns = tz::epoch_ns_for(z, dt, dis);
    let ns = re(vm, ns)?;
    zoned::create_zoned(vm, ns, z, Value::UNDEFINED)
}
