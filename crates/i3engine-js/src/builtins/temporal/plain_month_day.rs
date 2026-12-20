//! Temporal.PlainMonthDay

use super::fields::{self, F};
use super::iso::*;
use super::opts::*;
use super::plain_date::{ctor_calendar, read_calendar};
use super::*;
use crate::builtins::{arg, method};
use crate::object::R;
use crate::value::Value;
use crate::vm::Vm;

const REF_YEAR: i64 = 1972;

pub fn init(vm: &mut Vm, ns: Value) {
    let (proto, c) = define_type(vm, ns, T_PLAIN_MONTH_DAY, "PlainMonthDay", 2, ctor);
    method(vm, c, "from", 1, from);
    getter!(vm, proto, "calendarId", |vm, t, _| {
        this_md(vm, t)?;
        Ok(str_val(vm, "iso8601"))
    });
    getter!(vm, proto, "monthCode", |vm, t, _| {
        let d = this_md(vm, t)?;
        let s = fields::month_code_str(d.m);
        Ok(str_val(vm, &s))
    });
    getter!(vm, proto, "day", |vm, t, _| Ok(Value::smi(this_md(vm, t)?.d as i32)));
    method(vm, proto, "with", 1, with);
    method(vm, proto, "equals", 1, |vm, t, a| {
        let x = this_md(vm, t)?;
        let y = to_md(vm, arg(a, 0), Value::UNDEFINED)?;
        Ok(Value::bool(x == y))
    });
    method(vm, proto, "toString", 0, to_string);
    method(vm, proto, "toJSON", 0, |vm, t, _| {
        let d = this_md(vm, t)?;
        let s = md_string(d, 0);
        Ok(str_val(vm, &s))
    });
    method(vm, proto, "toLocaleString", 0, |vm, t, _| {
        let d = this_md(vm, t)?;
        let s = md_string(d, 0);
        Ok(str_val(vm, &s))
    });
    reg_value_of(vm, proto);
    method(vm, proto, "toPlainDate", 1, to_plain_date);
}

/// 月日（参照年つき）を Date として持つ
pub fn this_md(vm: &mut Vm, this: Value) -> R<Date> {
    let a = this_slots(vm, this, T_PLAIN_MONTH_DAY, "Temporal.PlainMonthDay method")?;
    Ok(Date { y: a[2] as i64, m: a[0] as i64, d: a[1] as i64 })
}

pub fn create_month_day(vm: &mut Vm, m: i64, d: i64, ref_year: i64, nt: Value) -> R<Value> {
    if !valid_date(ref_year, m, d) || !date_within_limits(Date { y: ref_year, m, d }) {
        return range(vm, "month-day out of range");
    }
    let proto = proto_for(vm, nt, T_PLAIN_MONTH_DAY)?;
    Ok(new_obj(vm, T_PLAIN_MONTH_DAY, proto, &[m as i128, d as i128, ref_year as i128]))
}

fn ctor(vm: &mut Vm, _this: Value, args: &[Value]) -> R<Value> {
    if vm.native_new_target == Value::UNDEFINED {
        return type_err(vm, "Constructor Temporal.PlainMonthDay requires 'new'");
    }
    let nt = vm.native_new_target;
    let m = to_int_trunc(vm, arg(args, 0))?;
    let d = to_int_trunc(vm, arg(args, 1))?;
    ctor_calendar(vm, arg(args, 2))?;
    let ry = match arg(args, 3) {
        Value::UNDEFINED => REF_YEAR as i128,
        v => to_int_trunc(vm, v)?,
    };
    if ry.abs() > 1 << 40 || m > 1 << 40 || d > 1 << 40 {
        return range(vm, "month-day out of range");
    }
    create_month_day(vm, m as i64, d as i64, ry as i64, nt)
}

/// CalendarMonthDayFromFields。参照年は 1972
fn from_fields(vm: &mut Vm, f: &F, constrain: bool) -> R<Date> {
    let Some(day) = f.day else { return type_err(vm, "day is required") };
    let month = fields::resolve_month(vm, f)?;
    // 閏年かどうかだけが分かればよいので 400 年周期に畳む
    let year = match f.year {
        Some(y) => y.rem_euclid(400) as i64,
        None => REF_YEAR,
    };
    let d = regulate_date(year, month.min(1 << 40) as i64, day.min(1 << 40) as i64, constrain);
    let d = re(vm, d)?;
    let r = Date { y: REF_YEAR, m: d.m, d: d.d };
    if !date_within_limits(r) {
        return range(vm, "month-day out of range");
    }
    Ok(r)
}

pub fn to_md(vm: &mut Vm, item: Value, options: Value) -> R<Date> {
    if vm.heap_is_object(item) {
        if let Some(a) = slots(vm, item, T_PLAIN_MONTH_DAY) {
            let o = options_object(vm, options)?;
            overflow(vm, o)?;
            return Ok(Date { y: a[2] as i64, m: a[0] as i64, d: a[1] as i64 });
        }
        read_calendar(vm, item)?;
        let f = fields::prepare(vm, item, fields::DATE, 0, false)?;
        let o = options_object(vm, options)?;
        let ov = overflow(vm, o)?;
        return from_fields(vm, &f, ov);
    }
    if !vm.is_string(item) {
        return type_err(vm, "cannot convert to Temporal.PlainMonthDay");
    }
    let s = vm.to_rust(item);
    let p = plain_date::parse_date_string(vm, &s, parse::Kind::MonthDay)?;
    let o = options_object(vm, options)?;
    overflow(vm, o)?;
    let (m, d) = if let Some(d) = p.date {
        if !valid_date(d.y, d.m, d.d) {
            return range(vm, "invalid date");
        }
        (d.m, d.d)
    } else if let Some(md) = p.month_day {
        md
    } else {
        return range(vm, "invalid month-day string");
    };
    if !valid_date(REF_YEAR, m, d) {
        return range(vm, "invalid month-day");
    }
    Ok(Date { y: REF_YEAR, m, d })
}

fn from(vm: &mut Vm, _this: Value, args: &[Value]) -> R<Value> {
    let d = to_md(vm, arg(args, 0), arg(args, 1))?;
    create_month_day(vm, d.m, d.d, d.y, Value::UNDEFINED)
}

fn md_fields(d: Date) -> F {
    F { month_code: Some(fields::month_code_str(d.m)), day: Some(d.d as i128), ..F::default() }
}

fn with(vm: &mut Vm, this: Value, args: &[Value]) -> R<Value> {
    let d = this_md(vm, this)?;
    let like = arg(args, 0);
    fields::reject_calendar_or_tz(vm, like)?;
    let over = fields::prepare(vm, like, fields::DATE, 0, false)?;
    if !over.any {
        return type_err(vm, "at least one property is required");
    }
    let mut base = md_fields(d);
    fields::merge(&mut base, &over);
    let o = options_object(vm, arg(args, 1))?;
    let ov = overflow(vm, o)?;
    let r = from_fields(vm, &base, ov)?;
    create_month_day(vm, r.m, r.d, r.y, Value::UNDEFINED)
}

pub fn md_string(d: Date, show: u8) -> String {
    if show == 1 || show == 3 {
        alloc::format!("{}-{:02}-{:02}{}", fmt_year(d.y), d.m, d.d, calendar_suffix(show))
    } else {
        alloc::format!("{:02}-{:02}", d.m, d.d)
    }
}

fn to_string(vm: &mut Vm, this: Value, args: &[Value]) -> R<Value> {
    let d = this_md(vm, this)?;
    let o = options_object(vm, arg(args, 0))?;
    let show = calendar_name(vm, o)?;
    let s = md_string(d, show);
    Ok(str_val(vm, &s))
}

fn to_plain_date(vm: &mut Vm, this: Value, args: &[Value]) -> R<Value> {
    let d = this_md(vm, this)?;
    let item = arg(args, 0);
    if !vm.heap_is_object(item) {
        return type_err(vm, "argument must be an object");
    }
    let over = fields::prepare(vm, item, fields::YEAR, 0, false)?;
    let mut base = md_fields(d);
    fields::merge(&mut base, &over);
    let r = fields::date_from_fields(vm, &base, true)?;
    plain_date::create_date(vm, r, Value::UNDEFINED)
}
