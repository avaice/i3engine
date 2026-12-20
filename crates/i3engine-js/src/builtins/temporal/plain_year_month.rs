//! Temporal.PlainYearMonth

use super::fields::{self, F};
use super::iso::*;
use super::ops::*;
use super::opts::*;
use super::plain_date::{ctor_calendar, read_calendar};
use super::*;
use crate::builtins::{arg, method};
use crate::object::R;
use crate::value::Value;
use crate::vm::Vm;

pub fn init(vm: &mut Vm, ns: Value) {
    let (proto, c) = define_type(vm, ns, T_PLAIN_YEAR_MONTH, "PlainYearMonth", 2, ctor);
    method(vm, c, "from", 1, from);
    method(vm, c, "compare", 2, compare);
    getter!(vm, proto, "calendarId", |vm, t, _| {
        this_ym(vm, t)?;
        Ok(str_val(vm, "iso8601"))
    });
    getter!(vm, proto, "era", |vm, t, _| {
        this_ym(vm, t)?;
        Ok(Value::UNDEFINED)
    });
    getter!(vm, proto, "eraYear", |vm, t, _| {
        this_ym(vm, t)?;
        Ok(Value::UNDEFINED)
    });
    getter!(vm, proto, "year", |vm, t, _| {
        let d = this_ym(vm, t)?;
        Ok(vm.number(d.y as f64))
    });
    getter!(vm, proto, "month", |vm, t, _| Ok(Value::smi(this_ym(vm, t)?.m as i32)));
    getter!(vm, proto, "monthCode", |vm, t, _| {
        let d = this_ym(vm, t)?;
        let s = fields::month_code_str(d.m);
        Ok(str_val(vm, &s))
    });
    getter!(vm, proto, "daysInMonth", |vm, t, _| {
        let d = this_ym(vm, t)?;
        Ok(Value::smi(days_in_month(d.y, d.m) as i32))
    });
    getter!(vm, proto, "daysInYear", |vm, t, _| Ok(Value::smi(days_in_year(this_ym(vm, t)?.y) as i32)));
    getter!(vm, proto, "monthsInYear", |vm, t, _| {
        this_ym(vm, t)?;
        Ok(Value::smi(12))
    });
    getter!(vm, proto, "inLeapYear", |vm, t, _| Ok(Value::bool(is_leap(this_ym(vm, t)?.y))));
    method(vm, proto, "with", 1, with);
    method(vm, proto, "add", 1, |vm, t, a| add_sub(vm, t, a, 1));
    method(vm, proto, "subtract", 1, |vm, t, a| add_sub(vm, t, a, -1));
    method(vm, proto, "until", 1, |vm, t, a| difference(vm, t, a, false));
    method(vm, proto, "since", 1, |vm, t, a| difference(vm, t, a, true));
    method(vm, proto, "equals", 1, |vm, t, a| {
        let x = this_ym(vm, t)?;
        let y = to_ym(vm, arg(a, 0), Value::UNDEFINED)?;
        Ok(Value::bool(x == y))
    });
    method(vm, proto, "toString", 0, to_string);
    method(vm, proto, "toJSON", 0, |vm, t, _| {
        let d = this_ym(vm, t)?;
        let s = ym_string(d, 0);
        Ok(str_val(vm, &s))
    });
    method(vm, proto, "toLocaleString", 0, |vm, t, _| {
        let d = this_ym(vm, t)?;
        let s = ym_string(d, 0);
        Ok(str_val(vm, &s))
    });
    reg_value_of(vm, proto);
    method(vm, proto, "toPlainDate", 1, to_plain_date);
}

/// 年月（ref 日つき）を Date として持つ
pub fn this_ym(vm: &mut Vm, this: Value) -> R<Date> {
    let a = this_slots(vm, this, T_PLAIN_YEAR_MONTH, "Temporal.PlainYearMonth method")?;
    Ok(date_of(&a))
}

pub fn create_year_month(vm: &mut Vm, y: i64, m: i64, ref_day: i64, nt: Value) -> R<Value> {
    if !valid_date(y, m, ref_day) || !year_month_within_limits(y, m) {
        return range(vm, "year-month out of range");
    }
    let proto = proto_for(vm, nt, T_PLAIN_YEAR_MONTH)?;
    Ok(new_obj(vm, T_PLAIN_YEAR_MONTH, proto, &[y as i128, m as i128, ref_day as i128]))
}

fn ctor(vm: &mut Vm, _this: Value, args: &[Value]) -> R<Value> {
    if vm.native_new_target == Value::UNDEFINED {
        return type_err(vm, "Constructor Temporal.PlainYearMonth requires 'new'");
    }
    let nt = vm.native_new_target;
    let y = to_int_trunc(vm, arg(args, 0))?;
    let m = to_int_trunc(vm, arg(args, 1))?;
    ctor_calendar(vm, arg(args, 2))?;
    let rd = match arg(args, 3) {
        Value::UNDEFINED => 1,
        v => to_int_trunc(vm, v)?,
    };
    if y.abs() > 1 << 40 || m > 1 << 40 || rd > 1 << 40 {
        return range(vm, "year-month out of range");
    }
    create_year_month(vm, y as i64, m as i64, rd as i64, nt)
}

/// CalendarYearMonthFromFields。参照日は 1
fn from_fields(vm: &mut Vm, f: &F, constrain: bool) -> R<Date> {
    let Some(year) = f.year else { return type_err(vm, "year is required") };
    let month = fields::resolve_month(vm, f)?;
    if year.abs() > 1 << 40 {
        return range(vm, "year out of range");
    }
    let d = regulate_date(year as i64, month.min(1 << 40) as i64, 1, constrain);
    let d = re(vm, d)?;
    if !year_month_within_limits(d.y, d.m) {
        return range(vm, "year-month out of range");
    }
    Ok(d)
}

pub fn to_ym(vm: &mut Vm, item: Value, options: Value) -> R<Date> {
    if vm.heap_is_object(item) {
        if let Some(a) = slots(vm, item, T_PLAIN_YEAR_MONTH) {
            let o = options_object(vm, options)?;
            overflow(vm, o)?;
            return Ok(date_of(&a));
        }
        read_calendar(vm, item)?;
        let f = fields::prepare(vm, item, fields::YEAR | fields::MONTH | fields::MONTH_CODE, 0, false)?;
        let o = options_object(vm, options)?;
        let ov = overflow(vm, o)?;
        return from_fields(vm, &f, ov);
    }
    if !vm.is_string(item) {
        return type_err(vm, "cannot convert to Temporal.PlainYearMonth");
    }
    let s = vm.to_rust(item);
    let p = plain_date::parse_date_string(vm, &s, parse::Kind::YearMonth)?;
    let o = options_object(vm, options)?;
    overflow(vm, o)?;
    let (y, m) = if let Some(d) = p.date {
        if !valid_date(d.y, d.m, d.d) {
            return range(vm, "invalid date");
        }
        (d.y, d.m)
    } else if let Some(ym) = p.year_month {
        ym
    } else {
        return range(vm, "invalid year-month string");
    };
    if !year_month_within_limits(y, m) {
        return range(vm, "year-month out of range");
    }
    Ok(Date { y, m, d: 1 })
}

fn from(vm: &mut Vm, _this: Value, args: &[Value]) -> R<Value> {
    let d = to_ym(vm, arg(args, 0), arg(args, 1))?;
    create_year_month(vm, d.y, d.m, d.d, Value::UNDEFINED)
}

fn compare(vm: &mut Vm, _this: Value, args: &[Value]) -> R<Value> {
    let a = to_ym(vm, arg(args, 0), Value::UNDEFINED)?;
    let b = to_ym(vm, arg(args, 1), Value::UNDEFINED)?;
    Ok(Value::smi(compare_date(a, b)))
}

fn ym_fields(d: Date) -> F {
    F { year: Some(d.y as i128), month: Some(d.m as i128), month_code: Some(fields::month_code_str(d.m)), ..F::default() }
}

fn with(vm: &mut Vm, this: Value, args: &[Value]) -> R<Value> {
    let d = this_ym(vm, this)?;
    let like = arg(args, 0);
    fields::reject_calendar_or_tz(vm, like)?;
    let over = fields::prepare(vm, like, fields::YEAR | fields::MONTH | fields::MONTH_CODE, 0, false)?;
    if !over.any {
        return type_err(vm, "at least one property is required");
    }
    let mut base = ym_fields(d);
    fields::merge(&mut base, &over);
    let o = options_object(vm, arg(args, 1))?;
    let ov = overflow(vm, o)?;
    let r = from_fields(vm, &base, ov)?;
    create_year_month(vm, r.y, r.m, 1, Value::UNDEFINED)
}

fn add_sub(vm: &mut Vm, this: Value, args: &[Value], sign: i128) -> R<Value> {
    let d = this_ym(vm, this)?;
    let mut dur = duration::to_duration(vm, arg(args, 0))?;
    if sign < 0 {
        dur = dur.negated();
    }
    let o = options_object(vm, arg(args, 1))?;
    let ov = overflow(vm, o)?;
    if dur.sign() != 0 && dur.default_largest_unit() >= WEEK {
        return range(vm, "PlainYearMonth arithmetic does not allow days or time units");
    }
    let start = if dur.sign() < 0 {
        Date { y: d.y, m: d.m, d: days_in_month(d.y, d.m) }
    } else {
        let s = Date { y: d.y, m: d.m, d: 1 };
        if !date_within_limits(s) {
            return range(vm, "date out of range");
        }
        s
    };
    let days = dur.d + dur.time_ns() / NS_PER_DAY;
    let added = add_date(start, dur.y, dur.mo, dur.w, days, true);
    let added = re(vm, added)?;
    let r = from_fields(vm, &ym_fields(added), ov)?;
    create_year_month(vm, r.y, r.m, 1, Value::UNDEFINED)
}

fn difference(vm: &mut Vm, this: Value, args: &[Value], since: bool) -> R<Value> {
    let d = this_ym(vm, this)?;
    let other = to_ym(vm, arg(args, 0), Value::UNDEFINED)?;
    let o = options_object(vm, arg(args, 1))?;
    let st = difference_settings(vm, since, o, Group::Date, &[WEEK, DAY], MONTH, YEAR)?;
    let mut i = Idur::default();
    if d.y != other.y || d.m != other.m {
        let a = Date { y: d.y, m: d.m, d: 1 };
        let b = Date { y: other.y, m: other.m, d: 1 };
        if !date_within_limits(a) || !date_within_limits(b) {
            return range(vm, "date out of range");
        }
        let (y, mo, w, dy) = difference_date(a, b, st.largest);
        i = Idur { y, mo, w, d: dy, t: 0 };
        if st.smallest != MONTH || st.inc != 1 {
            let s = DateTime { date: a, time: midnight() };
            let e = DateTime { date: b, time: midnight() };
            let r = round_relative_duration(&i, utc_epoch_ns(e), &Rel { dt: s, tz: None }, st.largest, st.inc, st.smallest, st.mode);
            i = re(vm, r)?;
        }
    }
    let mut r = dur_from_internal(&i, DAY);
    if since {
        r = r.negated();
    }
    duration::create_duration(vm, r, Value::UNDEFINED)
}

pub fn ym_string(d: Date, show: u8) -> String {
    let mut s = alloc::format!("{}-{:02}", fmt_year(d.y), d.m);
    if show == 1 || show == 3 {
        s.push_str(&alloc::format!("-{:02}", d.d));
        s.push_str(calendar_suffix(show));
    }
    s
}

fn to_string(vm: &mut Vm, this: Value, args: &[Value]) -> R<Value> {
    let d = this_ym(vm, this)?;
    let o = options_object(vm, arg(args, 0))?;
    let show = calendar_name(vm, o)?;
    let s = ym_string(d, show);
    Ok(str_val(vm, &s))
}

fn to_plain_date(vm: &mut Vm, this: Value, args: &[Value]) -> R<Value> {
    let d = this_ym(vm, this)?;
    let item = arg(args, 0);
    if !vm.heap_is_object(item) {
        return type_err(vm, "argument must be an object");
    }
    let over = fields::prepare(vm, item, fields::DAY, 0, false)?;
    let mut base = ym_fields(d);
    fields::merge(&mut base, &over);
    let r = fields::date_from_fields(vm, &base, true)?;
    plain_date::create_date(vm, r, Value::UNDEFINED)
}
