//! Temporal（ISO 8601 暦、UTC と固定オフセットの時間帯のみ）
//!
//! 各型のオブジェクトは ObjKind::Temporal で、固定フィールド 0 に Bytes セルを持つ。
//! 中身は [型の番号][i128 × n]（型ごとの並びは下の定数のとおり）。
//! プロトタイプとコンストラクタは intr.temporal_table（番号 = 型の番号、コンストラクタは +16）。

macro_rules! getter {
    ($vm:expr, $proto:expr, $name:literal, $f:expr) => {{
        let key = $vm.intern_str($name);
        $crate::builtins::accessor_key($vm, $proto, key, concat!("get ", $name), Some($f), None);
    }};
}

pub mod duration;
pub mod fields;
pub mod instant;
pub mod iso;
pub mod now;
pub mod opts;
pub mod ops;
pub mod parse;
pub mod plain_date;
pub mod plain_date_time;
pub mod plain_month_day;
pub mod plain_time;
pub mod plain_year_month;
pub mod tz;
pub mod zoned;

use super::{ctor_in, method};
use crate::heap::{Kind, header};
use crate::object::R;
use crate::shape::{CONFIGURABLE, ObjKind, WRITABLE};
use crate::value::Value;
use crate::vm::Vm;
use alloc::string::String;
use iso::*;
use opts::*;

pub const T_DURATION: u8 = 1;
pub const T_PLAIN_DATE: u8 = 2;
pub const T_PLAIN_TIME: u8 = 3;
pub const T_PLAIN_DATE_TIME: u8 = 4;
pub const T_INSTANT: u8 = 5;
pub const T_PLAIN_YEAR_MONTH: u8 = 6;
pub const T_PLAIN_MONTH_DAY: u8 = 7;
pub const T_ZONED: u8 = 8;

const TABLE_CTOR: u32 = 16;

pub fn init(vm: &mut Vm) {
    let table = vm.alloc_array(32);
    vm.intr.temporal_table = table;
    for i in 0..32 {
        vm.array_set(table, i, Value::UNDEFINED);
    }
    let op = vm.intr.object_proto;
    let ns = vm.new_plain_with(op, 12);
    let g = vm.global;
    vm.put_str(g, "Temporal", ns, WRITABLE | CONFIGURABLE);
    tag(vm, ns, "Temporal");
    duration::init(vm, ns);
    plain_date::init(vm, ns);
    plain_time::init(vm, ns);
    plain_date_time::init(vm, ns);
    instant::init(vm, ns);
    plain_year_month::init(vm, ns);
    plain_month_day::init(vm, ns);
    zoned::init(vm, ns);
    now::init(vm, ns);
}

pub fn tag(vm: &mut Vm, o: Value, name: &str) {
    let k = vm.atoms.sym_to_string_tag;
    let s = vm.new_str(name);
    vm.put(o, k, s, CONFIGURABLE);
}

/// 型のプロトタイプとコンストラクタを作って表に登録する
pub fn define_type(
    vm: &mut Vm,
    ns: Value,
    t: u8,
    name: &'static str,
    length: u32,
    f: crate::vm::NativeFn,
) -> (Value, Value) {
    let op = vm.intr.object_proto;
    let proto = vm.new_plain_with(op, 8);
    let c = ctor_in(vm, ns, name, length, f, proto);
    let full = alloc::format!("Temporal.{}", name);
    tag(vm, proto, &full);
    let table = vm.intr.temporal_table;
    vm.array_set(table, t as u32, proto);
    vm.array_set(table, t as u32 + TABLE_CTOR, c);
    (proto, c)
}

pub fn proto_of(vm: &Vm, t: u8) -> Value {
    vm.array_get(vm.intr.temporal_table, t as u32)
}

pub fn ctor_of(vm: &Vm, t: u8) -> Value {
    vm.array_get(vm.intr.temporal_table, t as u32 + TABLE_CTOR)
}

/// new.target.prototype（なければ既定）
pub fn proto_for(vm: &mut Vm, nt: Value, t: u8) -> R<Value> {
    if nt == Value::UNDEFINED || !vm.heap_is_object(nt) {
        return Ok(proto_of(vm, t));
    }
    let key = vm.atoms.prototype;
    let p = vm.get(nt, key, nt)?;
    Ok(if vm.heap_is_object(p) { p } else { proto_of(vm, t) })
}

// ---- スロット ----

fn slot_count(t: u8) -> usize {
    match t {
        T_DURATION => 10,
        T_PLAIN_DATE | T_PLAIN_YEAR_MONTH | T_PLAIN_MONTH_DAY | T_ZONED => 3,
        T_PLAIN_TIME => 6,
        T_PLAIN_DATE_TIME => 9,
        _ => 1,
    }
}

/// 値を持つ新しいオブジェクト（proto は呼び出し側で決める）
pub fn new_obj(vm: &mut Vm, t: u8, proto: Value, vals: &[i128]) -> Value {
    let n = slot_count(t);
    let len = 16 + 16 * n;
    let b = vm.alloc(8 + len, header(Kind::Bytes, 0));
    vm.heap.w32(b.off() + 4, len as u32);
    {
        let bytes = vm.heap.bytes_mut(b.off() + 8, len);
        bytes.fill(0);
        bytes[0] = t;
        for (i, v) in vals.iter().enumerate().take(n) {
            bytes[16 + 16 * i..32 + 16 * i].copy_from_slice(&v.to_le_bytes());
        }
    }
    vm.roots.push(b);
    vm.roots.push(proto);
    let s = vm.root_shape(ObjKind::Temporal, proto, 0);
    let o = vm.new_object(s);
    vm.roots.pop();
    vm.roots.pop();
    vm.set_fixed(o, 0, b);
    o
}

/// 型 t のオブジェクトなら、その値
pub fn slots(vm: &Vm, v: Value, t: u8) -> Option<[i128; 10]> {
    let (tt, a) = any_slots(vm, v)?;
    if tt == t { Some(a) } else { None }
}

pub fn any_slots(vm: &Vm, v: Value) -> Option<(u8, [i128; 10])> {
    if !v.is_ref() || !vm.heap_is_object(v) || vm.obj_kind(v) != ObjKind::Temporal {
        return None;
    }
    let b = vm.fixed(v, 0);
    let len = vm.heap.r32(b.off() + 4) as usize;
    let bytes = vm.heap.bytes(b.off() + 8, len);
    let t = bytes[0];
    let mut a = [0i128; 10];
    for i in 0..slot_count(t) {
        let mut x = [0u8; 16];
        x.copy_from_slice(&bytes[16 + 16 * i..32 + 16 * i]);
        a[i] = i128::from_le_bytes(x);
    }
    Some((t, a))
}

pub fn this_slots(vm: &mut Vm, this: Value, t: u8, what: &str) -> R<[i128; 10]> {
    match slots(vm, this, t) {
        Some(a) => Ok(a),
        None => type_err(vm, &alloc::format!("{} called on incompatible receiver", what)),
    }
}

// ---- 値の取り出しと組み立て ----

pub fn date_of(a: &[i128]) -> Date {
    Date { y: a[0] as i64, m: a[1] as i64, d: a[2] as i64 }
}

pub fn time_of(a: &[i128]) -> Time {
    Time { h: a[0] as i64, mi: a[1] as i64, s: a[2] as i64, ms: a[3] as i64, us: a[4] as i64, ns: a[5] as i64 }
}

pub fn datetime_of(a: &[i128]) -> DateTime {
    DateTime { date: date_of(a), time: time_of(&a[3..]) }
}

pub fn dt_slots(dt: DateTime) -> [i128; 9] {
    let (d, t) = (dt.date, dt.time);
    [d.y as i128, d.m as i128, d.d as i128, t.h as i128, t.mi as i128, t.s as i128, t.ms as i128, t.us as i128, t.ns as i128]
}

pub fn num(vm: &mut Vm, x: i128) -> Value {
    vm.number(x as f64)
}

pub fn str_val(vm: &mut Vm, s: &str) -> Value {
    vm.new_str(s)
}

// ---- 暦・時間帯 ----

pub fn is_iso_calendar(s: &str) -> bool {
    s.eq_ignore_ascii_case("iso8601")
}

/// ToTemporalCalendarIdentifier（対応しているのは iso8601 だけ）
pub fn to_calendar(vm: &mut Vm, v: Value) -> R<()> {
    if let Some((t, _)) = any_slots(vm, v) {
        if matches!(t, T_PLAIN_DATE | T_PLAIN_DATE_TIME | T_PLAIN_YEAR_MONTH | T_PLAIN_MONTH_DAY | T_ZONED) {
            return Ok(());
        }
    }
    if !vm.is_string(v) {
        return type_err(vm, "calendar must be a string");
    }
    let s = vm.to_rust(v);
    let Some(p) = parse::parse_iso(&s, parse::Kind::Calendar) else {
        return range(vm, "invalid calendar");
    };
    match p.calendar {
        None => Ok(()),
        Some(c) if is_iso_calendar(&c) => Ok(()),
        _ => range(vm, "unsupported calendar"),
    }
}

pub fn tz_from_ann(vm: &mut Vm, t: &parse::TzAnn) -> R<tz::Tz> {
    match t {
        parse::TzAnn::Offset(m) => Ok(tz::Tz::Offset(*m)),
        parse::TzAnn::Name(n) => {
            match crate::builtins::tz::lookup(n) {
                Some(i) => Ok(tz::Tz::Named(i as u16)),
                None => range(vm, "unsupported time zone"),
            }
        }
    }
}

/// ToTemporalTimeZoneIdentifier
pub fn to_time_zone(vm: &mut Vm, v: Value) -> R<tz::Tz> {
    if let Some(a) = slots(vm, v, T_ZONED) {
        return Ok(tz::Tz::from_slots(a[1], a[2]));
    }
    if !vm.is_string(v) {
        return type_err(vm, "time zone must be a string");
    }
    let s = vm.to_rust(v);
    let Some(ann) = parse::parse_tz_string(&s) else {
        return range(vm, "invalid time zone");
    };
    tz_from_ann(vm, &ann)
}

pub fn calendar_suffix(show: u8) -> &'static str {
    match show {
        1 => "[u-ca=iso8601]",
        3 => "[!u-ca=iso8601]",
        _ => "",
    }
}

/// 年を "+YYYYYY" / "YYYY" の形に
pub fn fmt_year(y: i64) -> String {
    if (0..=9999).contains(&y) {
        alloc::format!("{:04}", y)
    } else {
        alloc::format!("{}{:06}", if y < 0 { '-' } else { '+' }, y.abs())
    }
}

pub fn fmt_date(d: Date) -> String {
    alloc::format!("{}-{:02}-{:02}", fmt_year(d.y), d.m, d.d)
}

/// 時刻の文字列。digits: None は auto（末尾の 0 を省く）
pub fn fmt_time(t: Time, digits: Option<u8>) -> String {
    let mut s = alloc::format!("{:02}:{:02}", t.h, t.mi);
    s.push_str(&fmt_seconds(t, digits));
    s
}

/// ":SS[.fff]"（digits が Some(minute 精度) のときは呼ばない）
pub fn fmt_seconds(t: Time, digits: Option<u8>) -> String {
    let mut s = alloc::format!(":{:02}", t.s);
    let frac = t.ms as i128 * 1_000_000 + t.us as i128 * 1000 + t.ns as i128;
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
        Some(d) => {
            let f = alloc::format!("{:09}", frac);
            s.push('.');
            s.push_str(&f[..d as usize]);
        }
    }
    s
}

/// 一部の型で共通の valueOf（常に TypeError）
pub fn value_of(vm: &mut Vm, _this: Value, _args: &[Value]) -> R<Value> {
    type_err(vm, "Temporal objects cannot be converted with valueOf; use compare or equals")
}

pub fn reg_value_of(vm: &mut Vm, proto: Value) {
    method(vm, proto, "valueOf", 0, value_of);
}
