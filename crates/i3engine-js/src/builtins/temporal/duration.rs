//! Temporal.Duration

use super::iso::*;
use super::ops::*;
use super::opts::*;
use super::tz::{self, Tz};
use super::*;
use crate::builtins::{arg, method};
use crate::object::R;
use crate::value::Value;
use crate::vm::Vm;
use alloc::string::String;

/// 基準（relativeTo）
#[derive(Clone, Copy)]
pub enum RelTo {
    None,
    Plain(Date),
    Zoned(i128, Tz),
}

const FIELD_NAMES: [&str; 10] =
    ["years", "months", "weeks", "days", "hours", "minutes", "seconds", "milliseconds", "microseconds", "nanoseconds"];

pub fn init(vm: &mut Vm, ns: Value) {
    let (proto, c) = define_type(vm, ns, T_DURATION, "Duration", 0, dur_ctor);
    method(vm, c, "from", 1, dur_from);
    method(vm, c, "compare", 2, dur_compare);
    getter!(vm, proto, "years", |vm, t, _| field(vm, t, 0));
    getter!(vm, proto, "months", |vm, t, _| field(vm, t, 1));
    getter!(vm, proto, "weeks", |vm, t, _| field(vm, t, 2));
    getter!(vm, proto, "days", |vm, t, _| field(vm, t, 3));
    getter!(vm, proto, "hours", |vm, t, _| field(vm, t, 4));
    getter!(vm, proto, "minutes", |vm, t, _| field(vm, t, 5));
    getter!(vm, proto, "seconds", |vm, t, _| field(vm, t, 6));
    getter!(vm, proto, "milliseconds", |vm, t, _| field(vm, t, 7));
    getter!(vm, proto, "microseconds", |vm, t, _| field(vm, t, 8));
    getter!(vm, proto, "nanoseconds", |vm, t, _| field(vm, t, 9));
    getter!(vm, proto, "sign", |vm, t, _| {
        let d = this_dur(vm, t)?;
        Ok(Value::smi(d.sign()))
    });
    getter!(vm, proto, "blank", |vm, t, _| {
        let d = this_dur(vm, t)?;
        Ok(Value::bool(d.sign() == 0))
    });
    method(vm, proto, "with", 1, dur_with);
    method(vm, proto, "negated", 0, |vm, t, _| {
        let d = this_dur(vm, t)?;
        create_duration(vm, d.negated(), Value::UNDEFINED)
    });
    method(vm, proto, "abs", 0, |vm, t, _| {
        let d = this_dur(vm, t)?;
        create_duration(vm, d.abs(), Value::UNDEFINED)
    });
    method(vm, proto, "add", 1, |vm, t, a| add_sub(vm, t, a, 1));
    method(vm, proto, "subtract", 1, |vm, t, a| add_sub(vm, t, a, -1));
    method(vm, proto, "round", 1, dur_round);
    method(vm, proto, "total", 1, dur_total);
    method(vm, proto, "toString", 0, dur_to_string);
    method(vm, proto, "toJSON", 0, |vm, t, _| {
        let d = this_dur(vm, t)?;
        let s = duration_string(&d, None);
        Ok(str_val(vm, &s))
    });
    method(vm, proto, "toLocaleString", 0, |vm, t, _| {
        let d = this_dur(vm, t)?;
        let s = duration_string(&d, None);
        Ok(str_val(vm, &s))
    });
    reg_value_of(vm, proto);
}

fn this_dur(vm: &mut Vm, this: Value) -> R<Dur> {
    let a = this_slots(vm, this, T_DURATION, "Temporal.Duration method")?;
    Ok(Dur::from_arr(&a))
}

fn field(vm: &mut Vm, this: Value, i: usize) -> R<Value> {
    let d = this_dur(vm, this)?;
    Ok(num(vm, d.to_arr()[i]))
}

pub fn create_duration(vm: &mut Vm, d: Dur, nt: Value) -> R<Value> {
    // 各欄は Number で表せる値に丸める（ℝ(𝔽(x))）
    let d = Dur::from_arr(&d.to_arr().map(|v| v as f64 as i128));
    if !is_valid_duration(&d) {
        return range(vm, "invalid duration");
    }
    let proto = proto_for(vm, nt, T_DURATION)?;
    Ok(new_obj(vm, T_DURATION, proto, &d.to_arr()))
}

fn dur_ctor(vm: &mut Vm, _this: Value, args: &[Value]) -> R<Value> {
    if vm.native_new_target == Value::UNDEFINED {
        return type_err(vm, "Constructor Temporal.Duration requires 'new'");
    }
    let nt = vm.native_new_target;
    let mut a = [0i128; 10];
    for i in 0..10 {
        let v = arg(args, i);
        if v != Value::UNDEFINED {
            a[i] = to_int_integral(vm, v)?;
        }
    }
    create_duration(vm, Dur::from_arr(&a), nt)
}

/// ToTemporalPartialDurationRecord
fn partial_duration(vm: &mut Vm, obj: Value) -> R<[Option<i128>; 10]> {
    if !vm.heap_is_object(obj) {
        return type_err(vm, "duration-like must be an object");
    }
    // 読む順はプロパティ名の辞書順
    let order = [3usize, 4, 8, 7, 5, 1, 9, 6, 2, 0];
    let mut r = [None; 10];
    let mut any = false;
    for i in order {
        let v = get(vm, obj, FIELD_NAMES[i])?;
        if v != Value::UNDEFINED {
            r[i] = Some(to_int_integral(vm, v)?);
            any = true;
        }
    }
    if !any {
        return type_err(vm, "duration-like has no duration properties");
    }
    Ok(r)
}

pub fn to_duration(vm: &mut Vm, item: Value) -> R<Dur> {
    if let Some(a) = slots(vm, item, T_DURATION) {
        return Ok(Dur::from_arr(&a));
    }
    if vm.heap_is_object(item) {
        let p = partial_duration(vm, item)?;
        let a = p.map(|x| x.unwrap_or(0));
        let d = Dur::from_arr(&a);
        if !is_valid_duration(&d) {
            return range(vm, "invalid duration");
        }
        return Ok(d);
    }
    if !vm.is_string(item) {
        return type_err(vm, "cannot convert to Temporal.Duration");
    }
    let s = vm.to_rust(item);
    match parse::parse_duration(&s) {
        Some(d) if is_valid_duration(&d) => Ok(d),
        _ => range(vm, "invalid duration string"),
    }
}

fn dur_from(vm: &mut Vm, _this: Value, args: &[Value]) -> R<Value> {
    let d = to_duration(vm, arg(args, 0))?;
    create_duration(vm, d, Value::UNDEFINED)
}

fn dur_with(vm: &mut Vm, this: Value, args: &[Value]) -> R<Value> {
    let d = this_dur(vm, this)?;
    let p = partial_duration(vm, arg(args, 0))?;
    let mut a = d.to_arr();
    for i in 0..10 {
        if let Some(v) = p[i] {
            a[i] = v;
        }
    }
    create_duration(vm, Dur::from_arr(&a), Value::UNDEFINED)
}

// ---- relativeTo ----

/// GetTemporalRelativeToOption
pub fn relative_to(vm: &mut Vm, options: Value) -> R<RelTo> {
    let v = opt(vm, options, "relativeTo")?;
    if v == Value::UNDEFINED {
        return Ok(RelTo::None);
    }
    if vm.heap_is_object(v) {
        if let Some((t, a)) = any_slots(vm, v) {
            match t {
                T_ZONED => return Ok(RelTo::Zoned(a[0], Tz::from_slots(a[1], a[2]))),
                T_PLAIN_DATE => return Ok(RelTo::Plain(date_of(&a))),
                T_PLAIN_DATE_TIME => return Ok(RelTo::Plain(date_of(&a))),
                _ => {}
            }
        }
        let c = get(vm, v, "calendar")?;
        if c != Value::UNDEFINED {
            to_calendar(vm, c)?;
        }
        let want = fields::DATE | fields::TIME | fields::OFFSET | fields::TIME_ZONE;
        let f = fields::prepare(vm, v, want, 0, true)?;
        let date = fields::date_from_fields(vm, &f, true)?;
        let time = fields::regulate_time_fields(vm, f.time, true)?;
        let Some(z) = f.tz else {
            return Ok(RelTo::Plain(date));
        };
        let behaviour = if f.offset.is_some() { zoned::BEH_OPTION } else { zoned::BEH_WALL };
        let off = match &f.offset {
            Some(s) => parse::parse_offset_string(s).unwrap_or(0),
            None => 0,
        };
        let r = zoned::interpret_offset(date, Some(time), behaviour, off, z, tz::COMPATIBLE, 3, false);
        let ns = re(vm, r)?;
        return Ok(RelTo::Zoned(ns, z));
    }
    if !vm.is_string(v) {
        return type_err(vm, "relativeTo must be an object or string");
    }
    let s = vm.to_rust(v);
    let Some(p) = parse::parse_iso(&s, parse::Kind::DateTime) .or_else(|| parse::parse_iso(&s, parse::Kind::Zoned)) else {
        return range(vm, "invalid relativeTo string");
    };
    if let Some(c) = &p.calendar {
        if !is_iso_calendar(c) {
            return range(vm, "unsupported calendar");
        }
    }
    let Some(date) = p.date else { return range(vm, "invalid relativeTo string") };
    if !date_within_limits(date) || !valid_date(date.y, date.m, date.d) {
        return range(vm, "date out of range");
    }
    match &p.tz {
        None => {
            if p.z {
                return range(vm, "UTC designator without time zone");
            }
            Ok(RelTo::Plain(date))
        }
        Some(ann) => {
            let z = tz_from_ann(vm, ann)?;
            let behaviour = if p.z {
                zoned::BEH_EXACT
            } else if p.offset.is_none() {
                zoned::BEH_WALL
            } else {
                zoned::BEH_OPTION
            };
            let off = p.offset.unwrap_or(0);
            let r = zoned::interpret_offset(date, p.time, behaviour, off, z, tz::COMPATIBLE, 3, false);
            let ns = re(vm, r)?;
            Ok(RelTo::Zoned(ns, z))
        }
    }
}

// ---- compare / add / subtract ----

fn dur_compare(vm: &mut Vm, _this: Value, args: &[Value]) -> R<Value> {
    let one = to_duration(vm, arg(args, 0))?;
    let two = to_duration(vm, arg(args, 1))?;
    let o = options_object(vm, arg(args, 2))?;
    let rel = relative_to(vm, o)?;
    if one == two {
        return Ok(Value::smi(0));
    }
    let cal = one.y != 0 || one.mo != 0 || one.w != 0 || two.y != 0 || two.mo != 0 || two.w != 0;
    if let RelTo::Zoned(ns, z) = rel {
        if cal || one.d != 0 || two.d != 0 {
            let a = add_zoned(ns, z, &one.to_internal(), true);
            let a = re(vm, a)?;
            let b = add_zoned(ns, z, &two.to_internal(), true);
            let b = re(vm, b)?;
            return Ok(Value::smi((a > b) as i32 - (a < b) as i32));
        }
    }
    if cal {
        let date = match rel {
            RelTo::Plain(d) => d,
            RelTo::Zoned(ns, z) => tz::iso_datetime_for(z, ns).date,
            RelTo::None => return range(vm, "relativeTo is required to compare calendar units"),
        };
        let end = |d: &Dur| -> PR<i128> {
            let t = d.time_ns();
            let x = add_date(date, d.y, d.mo, d.w, d.d + t / NS_PER_DAY, true)?;
            Ok(utc_epoch_ns(DateTime { date: x, time: midnight() }) + t % NS_PER_DAY)
        };
        let a = end(&one);
        let a = re(vm, a)?;
        let b = end(&two);
        let b = re(vm, b)?;
        return Ok(Value::smi((a > b) as i32 - (a < b) as i32));
    }
    let a = one.to_internal_24h().t;
    let b = two.to_internal_24h().t;
    Ok(Value::smi((a > b) as i32 - (a < b) as i32))
}

fn add_sub(vm: &mut Vm, this: Value, args: &[Value], sign: i128) -> R<Value> {
    let d = this_dur(vm, this)?;
    let r = add_durations(vm, d, arg(args, 0), arg(args, 1), sign)?;
    create_duration(vm, r, Value::UNDEFINED)
}

pub fn add_durations(vm: &mut Vm, d: Dur, other: Value, options: Value, sign: i128) -> R<Dur> {
    let mut other = to_duration(vm, other)?;
    let o = options_object(vm, options)?;
    let rel = relative_to(vm, o)?;
    if sign < 0 {
        other = other.negated();
    }
    let l1 = d.default_largest_unit();
    let l2 = other.default_largest_unit();
    let largest = l1.min(l2);
    match rel {
        RelTo::None => {
            if is_calendar_unit(largest) {
                return range(vm, "relativeTo is required for calendar units");
            }
            let t = d.to_internal_24h().t + other.to_internal_24h().t;
            if t.abs() >= (1i128 << 53) * NS_PER_SEC * 1000 {
                return range(vm, "duration out of range");
            }
            Ok(dur_from_internal(&Idur { t, ..Idur::default() }, largest))
        }
        RelTo::Plain(date) => {
            let dd = |d: &Dur| Idur { y: d.y, mo: d.mo, w: d.w, d: d.d + d.time_ns() / NS_PER_DAY, t: 0 };
            let a = date_add_idur(date, &dd(&d), true);
            let a = re(vm, a)?;
            let b = date_add_idur(a, &dd(&other), true);
            let b = re(vm, b)?;
            let (y, mo, w, dy) = difference_date(date, b, largest.min(DAY));
            Ok(dur_from_internal(&Idur { y, mo, w, d: dy, t: 0 }, largest))
        }
        RelTo::Zoned(ns, z) => {
            let a = add_zoned(ns, z, &d.to_internal(), true);
            let a = re(vm, a)?;
            let b = add_zoned(a, z, &other.to_internal(), true);
            let b = re(vm, b)?;
            if largest >= HOUR {
                return Ok(dur_from_internal(&Idur { t: b - ns, ..Idur::default() }, largest));
            }
            let r = difference_zoned(ns, b, z, largest);
            let r = re(vm, r)?;
            Ok(dur_from_internal(&r, HOUR))
        }
    }
}

// ---- round / total ----

fn unit_options(vm: &mut Vm, arg0: Value, key: &str) -> R<Value> {
    if arg0 == Value::UNDEFINED {
        return type_err(vm, "options is required");
    }
    if vm.is_string(arg0) {
        let o = vm.new_plain_with(Value::NULL, 2);
        let k = vm.key_from_str(key);
        vm.put(o, k, arg0, crate::shape::DEFAULT);
        return Ok(o);
    }
    options_object(vm, arg0)
}

fn dur_round(vm: &mut Vm, this: Value, args: &[Value]) -> R<Value> {
    let d = this_dur(vm, this)?;
    let o = unit_options(vm, arg(args, 0), "smallestUnit")?;
    let largest_opt = unit_option(vm, o, "largestUnit")?;
    validate_unit(vm, largest_opt, Group::DateTime, true)?;
    let rel = relative_to(vm, o)?;
    let inc = rounding_increment(vm, o)?;
    let mode = rounding_mode(vm, o, HALF_EXPAND)?;
    let smallest_opt = unit_option(vm, o, "smallestUnit")?;
    validate_unit(vm, smallest_opt, Group::DateTime, false)?;
    let smallest_present = smallest_opt.is_some();
    let smallest = smallest_opt.unwrap_or(NANOSECOND);
    let default_largest = d.default_largest_unit().min(smallest);
    let (largest, largest_present) = match largest_opt {
        None => (default_largest, false),
        Some(AUTO) => (default_largest, true),
        Some(u) => (u, true),
    };
    if !smallest_present && !largest_present {
        return range(vm, "at least one of largestUnit or smallestUnit is required");
    }
    if largest.min(smallest) != largest {
        return range(vm, "largestUnit must be larger than smallestUnit");
    }
    if let Some(max) = max_rounding_increment(smallest) {
        validate_increment(vm, inc, max, false)?;
    }
    if inc > 1 && largest != smallest && smallest <= DAY {
        return range(vm, "roundingIncrement not allowed here");
    }
    let result = match rel {
        RelTo::Zoned(ns, z) => {
            let i = d.to_internal();
            let target = add_zoned(ns, z, &i, true);
            let target = re(vm, target)?;
            let r = difference_zoned_rounded(ns, target, z, largest, inc, smallest, mode);
            let r = re(vm, r)?;
            let lu = if largest <= DAY { HOUR } else { largest };
            dur_from_internal(&r, lu)
        }
        RelTo::Plain(date) => {
            let i = d.to_internal_24h();
            let (days, time) = add_time(midnight(), i.t);
            let dd = Idur { d: i.d + days, t: 0, ..i };
            let target_date = date_add_idur(date, &dd, true);
            let target_date = re(vm, target_date)?;
            let start = DateTime { date, time: midnight() };
            let end = DateTime { date: target_date, time };
            let r = difference_plain_datetime_rounded(start, end, largest, inc, smallest, mode);
            let r = re(vm, r)?;
            dur_from_internal(&r, largest)
        }
        RelTo::None => {
            if is_calendar_unit(largest) || is_calendar_unit(smallest) || d.y != 0 || d.mo != 0 || d.w != 0 {
                return range(vm, "relativeTo is required for calendar units");
            }
            let i = d.to_internal_24h();
            let r = if smallest == DAY {
                let r = round_to_increment(i.t, NS_PER_DAY * inc, mode);
                Idur { d: r / NS_PER_DAY, ..Idur::default() }
            } else {
                Idur { t: round_time_duration(i.t, inc, smallest, mode), ..Idur::default() }
            };
            dur_from_internal(&r, largest)
        }
    };
    create_duration(vm, result, Value::UNDEFINED)
}

fn dur_total(vm: &mut Vm, this: Value, args: &[Value]) -> R<Value> {
    let d = this_dur(vm, this)?;
    let o = unit_options(vm, arg(args, 0), "unit")?;
    let rel = relative_to(vm, o)?;
    let unit_opt = unit_option(vm, o, "unit")?;
    let Some(unit) = unit_opt else {
        return range(vm, "unit is required");
    };
    validate_unit(vm, unit_opt, Group::DateTime, false)?;
    let r = match rel {
        RelTo::Zoned(ns, z) => {
            let i = d.to_internal();
            let target = add_zoned(ns, z, &i, true);
            let target = re(vm, target)?;
            if unit > DAY {
                total_time_duration(target - ns, unit)
            } else {
                let bal = difference_zoned(ns, target, z, unit);
                let bal = re(vm, bal)?;
                let start = tz::iso_datetime_for(z, ns);
                let r = total_relative_duration(&bal, target, &Rel { dt: start, tz: Some(z) }, unit);
                re(vm, r)?
            }
        }
        RelTo::Plain(date) => {
            let i = d.to_internal_24h();
            let (days, time) = add_time(midnight(), i.t);
            let dd = Idur { d: i.d + days, t: 0, ..i };
            let target_date = date_add_idur(date, &dd, true);
            let target_date = re(vm, target_date)?;
            let start = DateTime { date, time: midnight() };
            let end = DateTime { date: target_date, time };
            if compare_datetime(start, end) != 0 && (!datetime_within_limits(start) || !datetime_within_limits(end)) {
                return range(vm, "date-time out of range");
            }
            if unit >= DAY {
                total_time_duration(utc_epoch_ns(end) - utc_epoch_ns(start), unit)
            } else {
                let bal = difference_iso_datetime(start, end, unit);
                let bal = re(vm, bal)?;
                let r = total_relative_duration(&bal, utc_epoch_ns(end), &Rel { dt: start, tz: None }, unit);
                re(vm, r)?
            }
        }
        RelTo::None => {
            if d.y != 0 || d.mo != 0 || d.w != 0 || is_calendar_unit(unit) {
                return range(vm, "relativeTo is required for calendar units");
            }
            total_time_duration(d.to_internal_24h().t, unit)
        }
    };
    Ok(vm.number(r))
}

// ---- toString ----

pub fn duration_string(d: &Dur, digits: Option<u8>) -> String {
    let sign = d.sign();
    let a = d.abs();
    let mut s = String::new();
    if sign < 0 {
        s.push('-');
    }
    s.push('P');
    if a.y != 0 {
        s.push_str(&alloc::format!("{}Y", a.y));
    }
    if a.mo != 0 {
        s.push_str(&alloc::format!("{}M", a.mo));
    }
    if a.w != 0 {
        s.push_str(&alloc::format!("{}W", a.w));
    }
    if a.d != 0 {
        s.push_str(&alloc::format!("{}D", a.d));
    }
    let sub = a.ms * NS_PER_MS + a.us * NS_PER_US + a.ns;
    let secs = a.s + sub / NS_PER_SEC;
    let frac = sub % NS_PER_SEC;
    let seconds_present = secs != 0 || frac != 0;
    let zero_min_and_higher = a.y == 0 && a.mo == 0 && a.w == 0 && a.d == 0 && a.h == 0 && a.mi == 0;
    let show_seconds = seconds_present || zero_min_and_higher || digits.is_some();
    if a.h != 0 || a.mi != 0 || show_seconds {
        s.push('T');
        if a.h != 0 {
            s.push_str(&alloc::format!("{}H", a.h));
        }
        if a.mi != 0 {
            s.push_str(&alloc::format!("{}M", a.mi));
        }
        if show_seconds {
            s.push_str(&alloc::format!("{}", secs));
            match digits {
                None => {
                    if frac != 0 {
                        let mut f = alloc::format!("{:09}", frac);
                        while f.ends_with('0') {
                            f.pop();
                        }
                        s.push('.');
                        s.push_str(&f);
                    }
                }
                Some(0) => {}
                Some(n) => {
                    s.push('.');
                    s.push_str(&alloc::format!("{:09}", frac)[..n as usize]);
                }
            }
            s.push('S');
        }
    }
    s
}

fn dur_to_string(vm: &mut Vm, this: Value, args: &[Value]) -> R<Value> {
    let d = this_dur(vm, this)?;
    let o = options_object(vm, arg(args, 0))?;
    let digits = fractional_digits(vm, o)?;
    let mode = rounding_mode(vm, o, TRUNC)?;
    let smallest = unit_option(vm, o, "smallestUnit")?;
    validate_unit(vm, smallest, Group::Time, false)?;
    if matches!(smallest, Some(HOUR) | Some(MINUTE)) {
        return range(vm, "smallestUnit must be second or smaller");
    }
    let p = seconds_precision(smallest, digits);
    let result = if p.unit == NANOSECOND && p.inc == 1 {
        d
    } else {
        let largest = d.default_largest_unit().min(SECOND);
        let mut i = d.to_internal();
        i.t = round_time_duration(i.t, p.inc, p.unit, mode);
        dur_from_internal(&i, largest)
    };
    if !is_valid_duration(&result) {
        return range(vm, "duration out of range");
    }
    let s = duration_string(&result, p.digits);
    Ok(str_val(vm, &s))
}
