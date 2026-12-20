//! Temporal.PlainDate

use super::fields::{self, F};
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
    let (proto, c) = define_type(vm, ns, T_PLAIN_DATE, "PlainDate", 3, ctor);
    method(vm, c, "from", 1, from);
    method(vm, c, "compare", 2, compare);
    getter!(vm, proto, "calendarId", |vm, t, _| {
        this_date(vm, t)?;
        Ok(str_val(vm, "iso8601"))
    });
    getter!(vm, proto, "era", |vm, t, _| {
        this_date(vm, t)?;
        Ok(Value::UNDEFINED)
    });
    getter!(vm, proto, "eraYear", |vm, t, _| {
        this_date(vm, t)?;
        Ok(Value::UNDEFINED)
    });
    getter!(vm, proto, "year", |vm, t, _| {
        let d = this_date(vm, t)?;
        Ok(vm.number(d.y as f64))
    });
    getter!(vm, proto, "month", |vm, t, _| {
        let d = this_date(vm, t)?;
        Ok(Value::smi(d.m as i32))
    });
    getter!(vm, proto, "monthCode", |vm, t, _| {
        let d = this_date(vm, t)?;
        let s = fields::month_code_str(d.m);
        Ok(str_val(vm, &s))
    });
    getter!(vm, proto, "day", |vm, t, _| {
        let d = this_date(vm, t)?;
        Ok(Value::smi(d.d as i32))
    });
    getter!(vm, proto, "dayOfWeek", |vm, t, _| {
        let d = this_date(vm, t)?;
        Ok(Value::smi(day_of_week(d) as i32))
    });
    getter!(vm, proto, "dayOfYear", |vm, t, _| {
        let d = this_date(vm, t)?;
        Ok(Value::smi(day_of_year(d) as i32))
    });
    getter!(vm, proto, "weekOfYear", |vm, t, _| {
        let d = this_date(vm, t)?;
        Ok(Value::smi(week_of_year(d).0 as i32))
    });
    getter!(vm, proto, "yearOfWeek", |vm, t, _| {
        let d = this_date(vm, t)?;
        Ok(vm.number(week_of_year(d).1 as f64))
    });
    getter!(vm, proto, "daysInWeek", |vm, t, _| {
        this_date(vm, t)?;
        Ok(Value::smi(7))
    });
    getter!(vm, proto, "daysInMonth", |vm, t, _| {
        let d = this_date(vm, t)?;
        Ok(Value::smi(days_in_month(d.y, d.m) as i32))
    });
    getter!(vm, proto, "daysInYear", |vm, t, _| {
        let d = this_date(vm, t)?;
        Ok(Value::smi(days_in_year(d.y) as i32))
    });
    getter!(vm, proto, "monthsInYear", |vm, t, _| {
        this_date(vm, t)?;
        Ok(Value::smi(12))
    });
    getter!(vm, proto, "inLeapYear", |vm, t, _| {
        let d = this_date(vm, t)?;
        Ok(Value::bool(is_leap(d.y)))
    });
    method(vm, proto, "with", 1, with);
    method(vm, proto, "withCalendar", 1, with_calendar);
    method(vm, proto, "add", 1, |vm, t, a| add_sub(vm, t, a, 1));
    method(vm, proto, "subtract", 1, |vm, t, a| add_sub(vm, t, a, -1));
    method(vm, proto, "until", 1, |vm, t, a| difference(vm, t, a, false));
    method(vm, proto, "since", 1, |vm, t, a| difference(vm, t, a, true));
    method(vm, proto, "equals", 1, equals);
    method(vm, proto, "toPlainDateTime", 0, to_plain_date_time);
    method(vm, proto, "toZonedDateTime", 1, to_zoned_date_time);
    method(vm, proto, "toPlainYearMonth", 0, to_plain_year_month);
    method(vm, proto, "toPlainMonthDay", 0, to_plain_month_day);
    method(vm, proto, "toString", 0, to_string);
    method(vm, proto, "toJSON", 0, |vm, t, _| {
        let d = this_date(vm, t)?;
        let s = fmt_date(d);
        Ok(str_val(vm, &s))
    });
    method(vm, proto, "toLocaleString", 0, |vm, t, _| {
        let d = this_date(vm, t)?;
        let s = fmt_date(d);
        Ok(str_val(vm, &s))
    });
    reg_value_of(vm, proto);
}

pub fn this_date(vm: &mut Vm, this: Value) -> R<Date> {
    let a = this_slots(vm, this, T_PLAIN_DATE, "Temporal.PlainDate method")?;
    Ok(date_of(&a))
}

pub fn create_date(vm: &mut Vm, d: Date, nt: Value) -> R<Value> {
    if !valid_date(d.y, d.m, d.d) || !date_within_limits(d) {
        return range(vm, "date out of range");
    }
    let proto = proto_for(vm, nt, T_PLAIN_DATE)?;
    Ok(new_obj(vm, T_PLAIN_DATE, proto, &[d.y as i128, d.m as i128, d.d as i128]))
}

/// コンストラクタに渡す暦（文字列の識別子だけ）
pub fn ctor_calendar(vm: &mut Vm, v: Value) -> R<()> {
    if v == Value::UNDEFINED {
        return Ok(());
    }
    if !vm.is_string(v) {
        return type_err(vm, "calendar must be a string");
    }
    let s = vm.to_rust(v);
    if is_iso_calendar(&s) {
        Ok(())
    } else {
        range(vm, "unsupported calendar")
    }
}

fn ctor(vm: &mut Vm, _this: Value, args: &[Value]) -> R<Value> {
    if vm.native_new_target == Value::UNDEFINED {
        return type_err(vm, "Constructor Temporal.PlainDate requires 'new'");
    }
    let nt = vm.native_new_target;
    let y = to_int_trunc(vm, arg(args, 0))?;
    let m = to_int_trunc(vm, arg(args, 1))?;
    let d = to_int_trunc(vm, arg(args, 2))?;
    ctor_calendar(vm, arg(args, 3))?;
    if y.abs() > 1 << 40 || m > 1 << 40 || d > 1 << 40 {
        return range(vm, "date out of range");
    }
    create_date(vm, Date { y: y as i64, m: m as i64, d: d as i64 }, nt)
}

/// 日付文字列を読む（暦の確認も）
pub fn parse_date_string(vm: &mut Vm, s: &str, kind: parse::Kind) -> R<parse::Parsed> {
    let Some(p) = parse::parse_iso(s, kind) else {
        return range(vm, "invalid ISO string");
    };
    if let Some(c) = &p.calendar {
        if !is_iso_calendar(c) {
            return range(vm, "unsupported calendar");
        }
    }
    Ok(p)
}

pub fn date_from_parsed(vm: &mut Vm, p: &parse::Parsed) -> R<Date> {
    let Some(d) = p.date else { return range(vm, "invalid date string") };
    if !valid_date(d.y, d.m, d.d) || !date_within_limits(d) {
        return range(vm, "date out of range");
    }
    Ok(d)
}

/// プロパティバッグから暦の指定を読む
pub fn read_calendar(vm: &mut Vm, item: Value) -> R<()> {
    if any_slots(vm, item).is_some_and(|(t, _)| {
        matches!(t, T_PLAIN_DATE | T_PLAIN_DATE_TIME | T_PLAIN_YEAR_MONTH | T_PLAIN_MONTH_DAY | T_ZONED)
    }) {
        return Ok(());
    }
    let c = get(vm, item, "calendar")?;
    if c != Value::UNDEFINED {
        to_calendar(vm, c)?;
    }
    Ok(())
}

/// ToTemporalDate
pub fn to_date(vm: &mut Vm, item: Value, options: Value) -> R<Date> {
    if vm.heap_is_object(item) {
        if let Some((t, a)) = any_slots(vm, item) {
            match t {
                T_PLAIN_DATE => {
                    let o = options_object(vm, options)?;
                    overflow(vm, o)?;
                    return Ok(date_of(&a));
                }
                T_ZONED => {
                    let dt = tz::iso_datetime_for(Tz::from_slots(a[1], a[2]), a[0]);
                    let o = options_object(vm, options)?;
                    overflow(vm, o)?;
                    return Ok(dt.date);
                }
                T_PLAIN_DATE_TIME => {
                    let o = options_object(vm, options)?;
                    overflow(vm, o)?;
                    return Ok(date_of(&a));
                }
                _ => {}
            }
        }
        read_calendar(vm, item)?;
        let f = fields::prepare(vm, item, fields::DATE, 0, false)?;
        let o = options_object(vm, options)?;
        let ov = overflow(vm, o)?;
        return fields::date_from_fields(vm, &f, ov);
    }
    if !vm.is_string(item) {
        return type_err(vm, "cannot convert to Temporal.PlainDate");
    }
    let s = vm.to_rust(item);
    let p = parse_date_string(vm, &s, parse::Kind::Date)?;
    if p.date.is_none() {
        return range(vm, "invalid date string");
    }
    let o = options_object(vm, options)?;
    overflow(vm, o)?;
    date_from_parsed(vm, &p)
}

fn from(vm: &mut Vm, _this: Value, args: &[Value]) -> R<Value> {
    let d = to_date(vm, arg(args, 0), arg(args, 1))?;
    create_date(vm, d, Value::UNDEFINED)
}

fn compare(vm: &mut Vm, _this: Value, args: &[Value]) -> R<Value> {
    let a = to_date(vm, arg(args, 0), Value::UNDEFINED)?;
    let b = to_date(vm, arg(args, 1), Value::UNDEFINED)?;
    Ok(Value::smi(compare_date(a, b)))
}

fn with(vm: &mut Vm, this: Value, args: &[Value]) -> R<Value> {
    let d = this_date(vm, this)?;
    let like = arg(args, 0);
    fields::reject_calendar_or_tz(vm, like)?;
    let mut base = fields::from_date(d);
    let over = fields::prepare(vm, like, fields::DATE, 0, false)?;
    if !over.any {
        return type_err(vm, "at least one date property is required");
    }
    fields::merge(&mut base, &over);
    let o = options_object(vm, arg(args, 1))?;
    let ov = overflow(vm, o)?;
    let r = fields::date_from_fields(vm, &base, ov)?;
    create_date(vm, r, Value::UNDEFINED)
}

fn with_calendar(vm: &mut Vm, this: Value, args: &[Value]) -> R<Value> {
    let d = this_date(vm, this)?;
    to_calendar(vm, arg(args, 0))?;
    create_date(vm, d, Value::UNDEFINED)
}

/// 日付だけの足し算（時間の部分は日数に切り捨てる）
fn add_sub(vm: &mut Vm, this: Value, args: &[Value], sign: i128) -> R<Value> {
    let d = this_date(vm, this)?;
    let mut dur = duration::to_duration(vm, arg(args, 0))?;
    if sign < 0 {
        dur = dur.negated();
    }
    let o = options_object(vm, arg(args, 1))?;
    let ov = overflow(vm, o)?;
    let days = dur.d + dur.time_ns() / NS_PER_DAY;
    let r = add_date(d, dur.y, dur.mo, dur.w, days, ov);
    let r = re(vm, r)?;
    create_date(vm, r, Value::UNDEFINED)
}

fn difference(vm: &mut Vm, this: Value, args: &[Value], since: bool) -> R<Value> {
    let d = this_date(vm, this)?;
    let other = to_date(vm, arg(args, 0), Value::UNDEFINED)?;
    let o = options_object(vm, arg(args, 1))?;
    let st = difference_settings(vm, since, o, Group::Date, &[], DAY, DAY)?;
    let mut i = Idur::default();
    if compare_date(d, other) != 0 {
        let (y, mo, w, dy) = difference_date(d, other, st.largest);
        i = Idur { y, mo, w, d: dy, t: 0 };
        if st.smallest != DAY || st.inc != 1 {
            let a = DateTime { date: d, time: midnight() };
            let b = DateTime { date: other, time: midnight() };
            let r = round_relative_duration(&i, utc_epoch_ns(b), &Rel { dt: a, tz: None }, st.largest, st.inc, st.smallest, st.mode);
            i = re(vm, r)?;
        }
    }
    let mut r = dur_from_internal(&i, DAY);
    if since {
        r = r.negated();
    }
    duration::create_duration(vm, r, Value::UNDEFINED)
}

fn equals(vm: &mut Vm, this: Value, args: &[Value]) -> R<Value> {
    let d = this_date(vm, this)?;
    let o = to_date(vm, arg(args, 0), Value::UNDEFINED)?;
    Ok(Value::bool(d == o))
}

fn to_plain_date_time(vm: &mut Vm, this: Value, args: &[Value]) -> R<Value> {
    let d = this_date(vm, this)?;
    let t = match arg(args, 0) {
        Value::UNDEFINED => midnight(),
        v => plain_time::to_time(vm, v, Value::UNDEFINED)?,
    };
    plain_date_time::create_datetime(vm, DateTime { date: d, time: t }, Value::UNDEFINED)
}

fn to_zoned_date_time(vm: &mut Vm, this: Value, args: &[Value]) -> R<Value> {
    let d = this_date(vm, this)?;
    let item = arg(args, 0);
    let (z, time_like);
    if vm.heap_is_object(item) && any_slots(vm, item).is_none() {
        let tzl = get(vm, item, "timeZone")?;
        if tzl == Value::UNDEFINED {
            z = to_time_zone(vm, item)?;
            time_like = Value::UNDEFINED;
        } else {
            z = to_time_zone(vm, tzl)?;
            time_like = get(vm, item, "plainTime")?;
        }
    } else {
        z = to_time_zone(vm, item)?;
        time_like = Value::UNDEFINED;
    }
    let ns = if time_like == Value::UNDEFINED {
        let r = tz::start_of_day(z, d);
        re(vm, r)?
    } else {
        let t = plain_time::to_time(vm, time_like, Value::UNDEFINED)?;
        let r = tz::epoch_ns_for(z, DateTime { date: d, time: t }, tz::COMPATIBLE);
        re(vm, r)?
    };
    zoned::create_zoned(vm, ns, z, Value::UNDEFINED)
}

fn to_plain_year_month(vm: &mut Vm, this: Value, _args: &[Value]) -> R<Value> {
    let d = this_date(vm, this)?;
    plain_year_month::create_year_month(vm, d.y, d.m, 1, Value::UNDEFINED)
}

fn to_plain_month_day(vm: &mut Vm, this: Value, _args: &[Value]) -> R<Value> {
    let d = this_date(vm, this)?;
    plain_month_day::create_month_day(vm, d.m, d.d, 1972, Value::UNDEFINED)
}

fn to_string(vm: &mut Vm, this: Value, args: &[Value]) -> R<Value> {
    let d = this_date(vm, this)?;
    let o = options_object(vm, arg(args, 0))?;
    let show = calendar_name(vm, o)?;
    let mut s = fmt_date(d);
    s.push_str(calendar_suffix(show));
    Ok(str_val(vm, &s))
}

#[allow(dead_code)]
fn unused(_: F) {}
