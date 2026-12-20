//! Temporal.ZonedDateTime（UTC と固定オフセットの時間帯のみ）

use super::fields;
use super::iso::*;
use super::ops::*;
use super::opts::*;
use super::plain_date::{ctor_calendar, read_calendar};
use super::tz::{self, Tz};
use super::*;
use crate::builtins::bigint;
use crate::builtins::{arg, method};
use crate::object::R;
use crate::value::Value;
use crate::vm::Vm;

pub const BEH_OPTION: u8 = 0;
pub const BEH_EXACT: u8 = 1;
pub const BEH_WALL: u8 = 2;

pub fn init(vm: &mut Vm, ns: Value) {
    let (proto, c) = define_type(vm, ns, T_ZONED, "ZonedDateTime", 2, ctor);
    method(vm, c, "from", 1, from);
    method(vm, c, "compare", 2, compare);
    getter!(vm, proto, "calendarId", |vm, t, _| {
        this_zdt(vm, t)?;
        Ok(str_val(vm, "iso8601"))
    });
    getter!(vm, proto, "timeZoneId", |vm, t, _| {
        let (_, z) = this_zdt(vm, t)?;
        let s = z.id();
        Ok(str_val(vm, &s))
    });
    getter!(vm, proto, "era", |vm, t, _| {
        this_zdt(vm, t)?;
        Ok(Value::UNDEFINED)
    });
    getter!(vm, proto, "eraYear", |vm, t, _| {
        this_zdt(vm, t)?;
        Ok(Value::UNDEFINED)
    });
    getter!(vm, proto, "year", |vm, t, _| {
        let d = local(vm, t)?;
        Ok(vm.number(d.date.y as f64))
    });
    getter!(vm, proto, "month", |vm, t, _| Ok(Value::smi(local(vm, t)?.date.m as i32)));
    getter!(vm, proto, "monthCode", |vm, t, _| {
        let d = local(vm, t)?;
        let s = fields::month_code_str(d.date.m);
        Ok(str_val(vm, &s))
    });
    getter!(vm, proto, "day", |vm, t, _| Ok(Value::smi(local(vm, t)?.date.d as i32)));
    getter!(vm, proto, "hour", |vm, t, _| Ok(Value::smi(local(vm, t)?.time.h as i32)));
    getter!(vm, proto, "minute", |vm, t, _| Ok(Value::smi(local(vm, t)?.time.mi as i32)));
    getter!(vm, proto, "second", |vm, t, _| Ok(Value::smi(local(vm, t)?.time.s as i32)));
    getter!(vm, proto, "millisecond", |vm, t, _| Ok(Value::smi(local(vm, t)?.time.ms as i32)));
    getter!(vm, proto, "microsecond", |vm, t, _| Ok(Value::smi(local(vm, t)?.time.us as i32)));
    getter!(vm, proto, "nanosecond", |vm, t, _| Ok(Value::smi(local(vm, t)?.time.ns as i32)));
    getter!(vm, proto, "epochMilliseconds", |vm, t, _| {
        let (ns, _) = this_zdt(vm, t)?;
        Ok(vm.number(floor_div(ns, NS_PER_MS) as f64))
    });
    getter!(vm, proto, "epochNanoseconds", |vm, t, _| {
        let (ns, _) = this_zdt(vm, t)?;
        Ok(bigint::from_i128(vm, ns))
    });
    getter!(vm, proto, "dayOfWeek", |vm, t, _| Ok(Value::smi(day_of_week(local(vm, t)?.date) as i32)));
    getter!(vm, proto, "dayOfYear", |vm, t, _| Ok(Value::smi(day_of_year(local(vm, t)?.date) as i32)));
    getter!(vm, proto, "weekOfYear", |vm, t, _| Ok(Value::smi(week_of_year(local(vm, t)?.date).0 as i32)));
    getter!(vm, proto, "yearOfWeek", |vm, t, _| {
        let d = local(vm, t)?;
        Ok(vm.number(week_of_year(d.date).1 as f64))
    });
    getter!(vm, proto, "hoursInDay", |vm, t, _| {
        let (ns, z) = this_zdt(vm, t)?;
        let d = tz::iso_datetime_for(z, ns).date;
        let next = balance_date(d.y, d.m, d.d + 1);
        let a = tz::start_of_day(z, d);
        let a = re(vm, a)?;
        let b = tz::start_of_day(z, next);
        let b = re(vm, b)?;
        Ok(vm.number(ratio_to_f64(b - a, NS_PER_HOUR)))
    });
    getter!(vm, proto, "daysInWeek", |vm, t, _| {
        this_zdt(vm, t)?;
        Ok(Value::smi(7))
    });
    getter!(vm, proto, "daysInMonth", |vm, t, _| {
        let d = local(vm, t)?.date;
        Ok(Value::smi(days_in_month(d.y, d.m) as i32))
    });
    getter!(vm, proto, "daysInYear", |vm, t, _| Ok(Value::smi(days_in_year(local(vm, t)?.date.y) as i32)));
    getter!(vm, proto, "monthsInYear", |vm, t, _| {
        this_zdt(vm, t)?;
        Ok(Value::smi(12))
    });
    getter!(vm, proto, "inLeapYear", |vm, t, _| Ok(Value::bool(is_leap(local(vm, t)?.date.y))));
    getter!(vm, proto, "offsetNanoseconds", |vm, t, _| {
        let (ns, z) = this_zdt(vm, t)?;
        Ok(vm.number(z.offset_ns(ns) as f64))
    });
    getter!(vm, proto, "offset", |vm, t, _| {
        let (ns, z) = this_zdt(vm, t)?;
        let s = tz::format_offset_ns(z.offset_ns(ns));
        Ok(str_val(vm, &s))
    });
    method(vm, proto, "with", 1, with);
    method(vm, proto, "withPlainTime", 0, with_plain_time);
    method(vm, proto, "withTimeZone", 1, |vm, t, a| {
        let (ns, _) = this_zdt(vm, t)?;
        let z = to_time_zone(vm, arg(a, 0))?;
        create_zoned(vm, ns, z, Value::UNDEFINED)
    });
    method(vm, proto, "withCalendar", 1, |vm, t, a| {
        let (ns, z) = this_zdt(vm, t)?;
        to_calendar(vm, arg(a, 0))?;
        create_zoned(vm, ns, z, Value::UNDEFINED)
    });
    method(vm, proto, "add", 1, |vm, t, a| add_sub(vm, t, a, 1));
    method(vm, proto, "subtract", 1, |vm, t, a| add_sub(vm, t, a, -1));
    method(vm, proto, "until", 1, |vm, t, a| difference(vm, t, a, false));
    method(vm, proto, "since", 1, |vm, t, a| difference(vm, t, a, true));
    method(vm, proto, "round", 1, round);
    method(vm, proto, "equals", 1, |vm, t, a| {
        let (ns, z) = this_zdt(vm, t)?;
        let (ns2, z2) = to_zoned(vm, arg(a, 0), Value::UNDEFINED)?;
        Ok(Value::bool(ns == ns2 && z == z2))
    });
    method(vm, proto, "toString", 0, to_string);
    method(vm, proto, "toJSON", 0, |vm, t, _| {
        let (ns, z) = this_zdt(vm, t)?;
        let s = zoned_string(ns, z, None, 0, 0, 0, false);
        Ok(str_val(vm, &s))
    });
    method(vm, proto, "toLocaleString", 0, |vm, t, _| {
        let (ns, z) = this_zdt(vm, t)?;
        let s = zoned_string(ns, z, None, 0, 0, 0, false);
        Ok(str_val(vm, &s))
    });
    reg_value_of(vm, proto);
    method(vm, proto, "startOfDay", 0, |vm, t, _| {
        let (ns, z) = this_zdt(vm, t)?;
        let d = tz::iso_datetime_for(z, ns).date;
        let r = tz::start_of_day(z, d);
        let r = re(vm, r)?;
        create_zoned(vm, r, z, Value::UNDEFINED)
    });
    method(vm, proto, "getTimeZoneTransition", 1, |vm, t, a| {
        let (ns, z) = this_zdt(vm, t)?;
        let p = arg(a, 0);
        if p == Value::UNDEFINED {
            return type_err(vm, "direction is required");
        }
        let o = if vm.is_string(p) {
            let o = vm.new_plain_with(Value::NULL, 2);
            let k = vm.key_from_str("direction");
            vm.put(o, k, p, crate::shape::DEFAULT);
            o
        } else {
            options_object(vm, p)?
        };
        let v = opt(vm, o, "direction")?;
        if v == Value::UNDEFINED {
            return range(vm, "direction is required");
        }
        let s = vm.to_rust_string(v)?;
        if s != "next" && s != "previous" {
            return range(vm, "invalid direction");
        }
        match z.transition(ns, s == "next") {
            Some(r) if instant_within_limits(r) => create_zoned(vm, r, z, Value::UNDEFINED),
            _ => Ok(Value::NULL),
        }
    });
    method(vm, proto, "toInstant", 0, |vm, t, _| {
        let (ns, _) = this_zdt(vm, t)?;
        instant::create_instant(vm, ns, Value::UNDEFINED)
    });
    method(vm, proto, "toPlainDateTime", 0, |vm, t, _| {
        let (ns, z) = this_zdt(vm, t)?;
        plain_date_time::create_datetime(vm, tz::iso_datetime_for(z, ns), Value::UNDEFINED)
    });
    method(vm, proto, "toPlainDate", 0, |vm, t, _| {
        let (ns, z) = this_zdt(vm, t)?;
        plain_date::create_date(vm, tz::iso_datetime_for(z, ns).date, Value::UNDEFINED)
    });
    method(vm, proto, "toPlainTime", 0, |vm, t, _| {
        let (ns, z) = this_zdt(vm, t)?;
        plain_time::create_time(vm, tz::iso_datetime_for(z, ns).time, Value::UNDEFINED)
    });
}

pub fn this_zdt(vm: &mut Vm, this: Value) -> R<(i128, Tz)> {
    let a = this_slots(vm, this, T_ZONED, "Temporal.ZonedDateTime method")?;
    Ok((a[0], Tz::from_slots(a[1], a[2])))
}

fn local(vm: &mut Vm, this: Value) -> R<DateTime> {
    let (ns, z) = this_zdt(vm, this)?;
    Ok(tz::iso_datetime_for(z, ns))
}

pub fn create_zoned(vm: &mut Vm, ns: i128, z: Tz, nt: Value) -> R<Value> {
    if !instant_within_limits(ns) {
        return range(vm, "epoch nanoseconds out of range");
    }
    let proto = proto_for(vm, nt, T_ZONED)?;
    let (off, utc) = z.to_slots();
    Ok(new_obj(vm, T_ZONED, proto, &[ns, off, utc]))
}

fn ctor(vm: &mut Vm, _this: Value, args: &[Value]) -> R<Value> {
    if vm.native_new_target == Value::UNDEFINED {
        return type_err(vm, "Constructor Temporal.ZonedDateTime requires 'new'");
    }
    let nt = vm.native_new_target;
    let b = bigint::to_bigint(vm, arg(args, 0))?;
    let ns = match bigint::to_i128_wide(vm, b) {
        Some(n) if instant_within_limits(n) => n,
        _ => return range(vm, "epoch nanoseconds out of range"),
    };
    let tzv = arg(args, 1);
    if !vm.is_string(tzv) {
        return type_err(vm, "time zone must be a string");
    }
    let s = vm.to_rust(tzv);
    let ann = if matches!(s.chars().next(), Some('+') | Some('-')) {
        parse::parse_tz_string(&s)
    } else {
        parse::parse_tz_identifier(&s)
    };
    let Some(ann) = ann else { return range(vm, "invalid time zone") };
    let z = tz_from_ann(vm, &ann)?;
    ctor_calendar(vm, arg(args, 2))?;
    create_zoned(vm, ns, z, nt)
}

/// ToTemporalZonedDateTime
pub fn to_zoned(vm: &mut Vm, item: Value, options: Value) -> R<(i128, Tz)> {
    let (date, time, z, behaviour, off_ns, offset_opt, disamb);
    if vm.heap_is_object(item) {
        if let Some(a) = slots(vm, item, T_ZONED) {
            let o = options_object(vm, options)?;
            disambiguation(vm, o)?;
            offset_option(vm, o, 3)?;
            overflow(vm, o)?;
            return Ok((a[0], Tz::from_slots(a[1], a[2])));
        }
        read_calendar(vm, item)?;
        let f = fields::prepare(
            vm,
            item,
            fields::DATE | fields::TIME | fields::OFFSET | fields::TIME_ZONE,
            fields::TIME_ZONE,
            true,
        )?;
        let o = options_object(vm, options)?;
        disamb = disambiguation(vm, o)?;
        offset_opt = offset_option(vm, o, 3)?;
        let ov = overflow(vm, o)?;
        let dt = plain_date_time::interpret_fields(vm, &f, ov)?;
        date = dt.date;
        time = Some(dt.time);
        z = f.tz.unwrap();
        behaviour = if f.offset.is_some() { BEH_OPTION } else { BEH_WALL };
        off_ns = f.offset.as_deref().and_then(parse::parse_offset_string).unwrap_or(0);
    } else {
        if !vm.is_string(item) {
            return type_err(vm, "cannot convert to Temporal.ZonedDateTime");
        }
        let s = vm.to_rust(item);
        let p = plain_date::parse_date_string(vm, &s, parse::Kind::Zoned)?;
        let Some(ann) = &p.tz else { return range(vm, "time zone annotation is required") };
        z = tz_from_ann(vm, ann)?;
        let o = options_object(vm, options)?;
        disamb = disambiguation(vm, o)?;
        offset_opt = offset_option(vm, o, 3)?;
        overflow(vm, o)?;
        date = plain_date::date_from_parsed(vm, &p)?;
        time = p.time;
        behaviour = if p.z {
            BEH_EXACT
        } else if p.offset.is_none() {
            BEH_WALL
        } else {
            BEH_OPTION
        };
        off_ns = p.offset.unwrap_or(0);
    }
    let r = interpret_offset(date, time, behaviour, off_ns, z, disamb, offset_opt, false);
    let ns = re(vm, r)?;
    Ok((ns, z))
}

fn from(vm: &mut Vm, _this: Value, args: &[Value]) -> R<Value> {
    let (ns, z) = to_zoned(vm, arg(args, 0), arg(args, 1))?;
    create_zoned(vm, ns, z, Value::UNDEFINED)
}

fn compare(vm: &mut Vm, _this: Value, args: &[Value]) -> R<Value> {
    let (a, _) = to_zoned(vm, arg(args, 0), Value::UNDEFINED)?;
    let (b, _) = to_zoned(vm, arg(args, 1), Value::UNDEFINED)?;
    Ok(Value::smi((a > b) as i32 - (a < b) as i32))
}

fn with(vm: &mut Vm, this: Value, args: &[Value]) -> R<Value> {
    let (ns, z) = this_zdt(vm, this)?;
    let like = arg(args, 0);
    fields::reject_calendar_or_tz(vm, like)?;
    let dt = tz::iso_datetime_for(z, ns);
    let off = z.offset_ns(ns);
    let mut base = fields::from_date(dt.date);
    base.time = fields::from_time(dt.time).time;
    base.offset = Some(tz::format_offset_ns(off));
    let over = fields::prepare(vm, like, fields::DATE | fields::TIME | fields::OFFSET, 0, false)?;
    if !over.any {
        return type_err(vm, "at least one property is required");
    }
    fields::merge(&mut base, &over);
    let o = options_object(vm, arg(args, 1))?;
    let dis = disambiguation(vm, o)?;
    let offo = offset_option(vm, o, 1)?;
    let ov = overflow(vm, o)?;
    let r = plain_date_time::interpret_fields(vm, &base, ov)?;
    let new_off = base.offset.as_deref().and_then(parse::parse_offset_string).unwrap_or(0);
    let r = interpret_offset(r.date, Some(r.time), BEH_OPTION, new_off, z, dis, offo, false);
    let r = re(vm, r)?;
    create_zoned(vm, r, z, Value::UNDEFINED)
}

fn with_plain_time(vm: &mut Vm, this: Value, args: &[Value]) -> R<Value> {
    let (ns, z) = this_zdt(vm, this)?;
    let date = tz::iso_datetime_for(z, ns).date;
    let r = match arg(args, 0) {
        Value::UNDEFINED => tz::start_of_day(z, date),
        v => {
            let t = plain_time::to_time(vm, v, Value::UNDEFINED)?;
            tz::epoch_ns_for(z, DateTime { date, time: t }, tz::COMPATIBLE)
        }
    };
    let r = re(vm, r)?;
    create_zoned(vm, r, z, Value::UNDEFINED)
}

fn add_sub(vm: &mut Vm, this: Value, args: &[Value], sign: i128) -> R<Value> {
    let (ns, z) = this_zdt(vm, this)?;
    let mut d = duration::to_duration(vm, arg(args, 0))?;
    if sign < 0 {
        d = d.negated();
    }
    let o = options_object(vm, arg(args, 1))?;
    let ov = overflow(vm, o)?;
    let r = add_zoned(ns, z, &d.to_internal(), ov);
    let r = re(vm, r)?;
    create_zoned(vm, r, z, Value::UNDEFINED)
}

fn difference(vm: &mut Vm, this: Value, args: &[Value], since: bool) -> R<Value> {
    let (ns, z) = this_zdt(vm, this)?;
    let (ns2, z2) = to_zoned(vm, arg(args, 0), Value::UNDEFINED)?;
    let o = options_object(vm, arg(args, 1))?;
    let st = difference_settings(vm, since, o, Group::DateTime, &[], NANOSECOND, HOUR)?;
    let i = if st.largest <= DAY {
        if z != z2 {
            return range(vm, "time zones differ");
        }
        let r = difference_zoned_rounded(ns, ns2, z, st.largest, st.inc, st.smallest, st.mode);
        re(vm, r)?
    } else {
        Idur { t: round_time_duration(ns2 - ns, st.inc, st.smallest, st.mode), ..Idur::default() }
    };
    let mut r = dur_from_internal(&i, if st.largest <= DAY { HOUR } else { st.largest });
    if since {
        r = r.negated();
    }
    duration::create_duration(vm, r, Value::UNDEFINED)
}

fn round(vm: &mut Vm, this: Value, args: &[Value]) -> R<Value> {
    let (ns, z) = this_zdt(vm, this)?;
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
    if smallest == NANOSECOND && inc == 1 {
        return create_zoned(vm, ns, z, Value::UNDEFINED);
    }
    let dt = tz::iso_datetime_for(z, ns);
    let r = if smallest == DAY {
        let next = balance_date(dt.date.y, dt.date.m, dt.date.d + 1);
        let s = tz::start_of_day(z, dt.date);
        let s = re(vm, s)?;
        let e = tz::start_of_day(z, next);
        let e = re(vm, e)?;
        let rounded = round_to_increment(ns - s, e - s, mode);
        s + rounded
    } else {
        let rd = round_datetime(dt, inc, smallest, mode);
        let r = interpret_offset(rd.date, Some(rd.time), BEH_OPTION, z.offset_ns(ns), z, tz::COMPATIBLE, 1, false);
        re(vm, r)?
    };
    create_zoned(vm, r, z, Value::UNDEFINED)
}

/// show_offset: 0 auto 1 never。show_tz: 0 auto 1 never 2 critical
pub fn zoned_string(ns: i128, z: Tz, digits: Option<u8>, show_cal: u8, show_offset: u8, show_tz: u8, minute: bool) -> String {
    let dt = tz::iso_datetime_for(z, ns);
    let t = if minute { alloc::format!("{:02}:{:02}", dt.time.h, dt.time.mi) } else { fmt_time(dt.time, digits) };
    let mut s = alloc::format!("{}T{}", fmt_date(dt.date), t);
    if show_offset == 0 {
        s.push_str(&tz::format_offset_rounded(z.offset_ns(ns)));
    }
    if show_tz != 1 {
        s.push('[');
        if show_tz == 2 {
            s.push('!');
        }
        s.push_str(&z.id());
        s.push(']');
    }
    s.push_str(calendar_suffix(show_cal));
    s
}

fn to_string(vm: &mut Vm, this: Value, args: &[Value]) -> R<Value> {
    let (ns, z) = this_zdt(vm, this)?;
    let o = options_object(vm, arg(args, 0))?;
    let show_cal = calendar_name(vm, o)?;
    let digits = fractional_digits(vm, o)?;
    let show_off = string_option(vm, o, "offset", &["auto", "never"], 0)? as u8;
    let mode = rounding_mode(vm, o, TRUNC)?;
    let smallest = unit_option(vm, o, "smallestUnit")?;
    let show_tz = string_option(vm, o, "timeZoneName", &["auto", "never", "critical"], 0)? as u8;
    validate_unit(vm, smallest, Group::Time, false)?;
    if smallest == Some(HOUR) {
        return range(vm, "smallestUnit must be minute or smaller");
    }
    let p = seconds_precision(smallest, digits);
    let r = round_as_if_positive(ns, ns_per_unit(p.unit) * p.inc, mode);
    if !instant_within_limits(r) {
        return range(vm, "instant out of range");
    }
    let s = zoned_string(r, z, p.digits, show_cal, show_off, show_tz, p.minute);
    Ok(str_val(vm, &s))
}

/// InterpretISODateTimeOffset。offset_opt: 0 use 1 prefer 2 ignore 3 reject。minutes は match-minutes
pub fn interpret_offset(
    date: Date,
    time: Option<Time>,
    behaviour: u8,
    offset_ns: i128,
    z: Tz,
    disamb: u8,
    offset_opt: u8,
    match_minutes: bool,
) -> PR<i128> {
    let Some(time) = time else {
        return tz::start_of_day(z, date);
    };
    let dt = DateTime { date, time };
    if behaviour == BEH_WALL || (behaviour == BEH_OPTION && offset_opt == 2) {
        return tz::epoch_ns_for(z, dt, disamb);
    }
    if !datetime_within_limits(dt) {
        return Err("date-time out of range");
    }
    let utc = utc_epoch_ns(dt);
    let exact = behaviour == BEH_EXACT || (behaviour == BEH_OPTION && offset_opt == 0);
    if !exact && epoch_days(date).abs() > 100_000_000 {
        return Err("date out of range");
    }
    if behaviour == BEH_EXACT || (behaviour == BEH_OPTION && offset_opt == 0) {
        let r = utc - offset_ns;
        if !instant_within_limits(r) {
            return Err("instant out of range");
        }
        return Ok(r);
    }
    for cand in z.possible_epoch_ns(dt) {
        if !instant_within_limits(cand) {
            return Err("instant out of range");
        }
        let co = utc - cand;
        if co == offset_ns {
            return Ok(cand);
        }
        if match_minutes && super::ops::round_to_increment(co, NS_PER_MIN, super::ops::HALF_EXPAND) == offset_ns {
            return Ok(cand);
        }
    }
    if offset_opt == 3 {
        return Err("offset does not match time zone");
    }
    tz::epoch_ns_for(z, dt, disamb)
}
