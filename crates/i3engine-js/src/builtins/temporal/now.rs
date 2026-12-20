//! Temporal.Now（時間帯は既定のタイムゾーン）

use super::iso::*;
use super::tz::{self, Tz};
use super::*;
use crate::builtins::{arg, date, method};
use crate::object::R;
use crate::value::Value;
use crate::vm::Vm;

pub fn init(vm: &mut Vm, ns: Value) {
    let op = vm.intr.object_proto;
    let now = vm.new_plain_with(op, 8);
    vm.put_str(ns, "Now", now, crate::shape::WRITABLE | crate::shape::CONFIGURABLE);
    tag(vm, now, "Temporal.Now");
    method(vm, now, "instant", 0, |vm, _, _| {
        let n = now_ns();
        instant::create_instant(vm, n, Value::UNDEFINED)
    });
    method(vm, now, "timeZoneId", 0, |vm, _, _| Ok(str_val(vm, super::super::tz::default_id())));
    method(vm, now, "plainDateISO", 0, |vm, _, a| {
        let dt = local(vm, arg(a, 0))?;
        plain_date::create_date(vm, dt.date, Value::UNDEFINED)
    });
    method(vm, now, "plainTimeISO", 0, |vm, _, a| {
        let dt = local(vm, arg(a, 0))?;
        plain_time::create_time(vm, dt.time, Value::UNDEFINED)
    });
    method(vm, now, "plainDateTimeISO", 0, |vm, _, a| {
        let dt = local(vm, arg(a, 0))?;
        plain_date_time::create_datetime(vm, dt, Value::UNDEFINED)
    });
    method(vm, now, "zonedDateTimeISO", 0, |vm, _, a| {
        let z = match arg(a, 0) {
            Value::UNDEFINED => default_tz(),
            v => to_time_zone(vm, v)?,
        };
        zoned::create_zoned(vm, now_ns(), z, Value::UNDEFINED)
    });
}

fn default_tz() -> Tz {
    super::super::tz::default_index().map_or(Tz::Utc, |i| Tz::Named(i as u16))
}

fn now_ns() -> i128 {
    (date::now() as i128) * NS_PER_MS
}

fn local(vm: &mut Vm, tzv: Value) -> R<DateTime> {
    let z = match tzv {
        Value::UNDEFINED => default_tz(),
        v => to_time_zone(vm, v)?,
    };
    Ok(tz::iso_datetime_for(z, now_ns()))
}
