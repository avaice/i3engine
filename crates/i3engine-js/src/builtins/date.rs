//! Date（Local は builtins::tz の既定のタイムゾーン）

use super::{arg, ctor, method};
use crate::convert::Hint;
use crate::object::{Desc, R};
use crate::shape::{CONFIGURABLE, ObjKind};
use crate::value::Value;
use crate::vm::Vm;
use alloc::string::String;
use core::sync::atomic::{AtomicUsize, Ordering};

static NOW: AtomicUsize = AtomicUsize::new(0);

/// 現在時刻（ミリ秒）を返す関数を決める（既定は 0）。どのスレッドの Vm からも呼ばれる
pub fn set_now(now: fn() -> f64) {
    NOW.store(now as usize, Ordering::Relaxed);
}

pub(crate) fn host_now() -> f64 {
    match NOW.load(Ordering::Relaxed) {
        0 => 0.0,
        // SAFETY: set_now が入れた fn() -> f64 だけが入っている
        now => unsafe { core::mem::transmute::<usize, fn() -> f64>(now)() },
    }
}

pub fn now() -> f64 {
    // Date はミリ秒の整数
    libm::floor(host_now())
}

const MS_DAY: f64 = 86_400_000.0;

/// LocalTime(t) のオフセット（ミリ秒）。t は有効な時刻値
fn offset_ms(t: f64) -> f64 {
    super::tz::default_offset(libm::floor(t / 1000.0) as i64) as f64 * 1000.0
}

/// LocalTime(t)
fn local_time(t: f64) -> f64 {
    if t.is_nan() { t } else { t + offset_ms(t) }
}

/// UTC(t)。現地の時刻値から UTC の時刻値に
fn utc_of(t: f64) -> f64 {
    if !t.is_finite() || t.abs() > 9e15 {
        return f64::NAN;
    }
    let secs = libm::floor(t / 1000.0);
    let u = super::tz::default_resolve(secs as i64);
    u as f64 * 1000.0 + (t - secs * 1000.0)
}

pub fn init(vm: &mut Vm) {
    let op = vm.intr.object_proto;
    let proto = vm.new_plain_with(op, 4);
    vm.intr.date_proto = proto;
    let c = ctor(vm, "Date", 7, date_ctor, proto);
    method(vm, c, "now", 0, date_now);
    method(vm, c, "parse", 1, date_parse);
    method(vm, c, "UTC", 7, date_utc);

    method(vm, proto, "getDate", 0, |vm, t, _| field(vm, t, 2, true));
    method(vm, proto, "getDay", 0, |vm, t, _| field(vm, t, 7, true));
    method(vm, proto, "getFullYear", 0, |vm, t, _| field(vm, t, 0, true));
    method(vm, proto, "getHours", 0, |vm, t, _| field(vm, t, 3, true));
    method(vm, proto, "getMilliseconds", 0, |vm, t, _| field(vm, t, 6, true));
    method(vm, proto, "getMinutes", 0, |vm, t, _| field(vm, t, 4, true));
    method(vm, proto, "getMonth", 0, |vm, t, _| field(vm, t, 1, true));
    method(vm, proto, "getSeconds", 0, |vm, t, _| field(vm, t, 5, true));
    method(vm, proto, "getTime", 0, get_time);
    method(vm, proto, "getTimezoneOffset", 0, get_timezone_offset);
    method(vm, proto, "getUTCDate", 0, |vm, t, _| field(vm, t, 2, false));
    method(vm, proto, "getUTCDay", 0, |vm, t, _| field(vm, t, 7, false));
    method(vm, proto, "getUTCFullYear", 0, |vm, t, _| field(vm, t, 0, false));
    method(vm, proto, "getUTCHours", 0, |vm, t, _| field(vm, t, 3, false));
    method(vm, proto, "getUTCMilliseconds", 0, |vm, t, _| field(vm, t, 6, false));
    method(vm, proto, "getUTCMinutes", 0, |vm, t, _| field(vm, t, 4, false));
    method(vm, proto, "getUTCMonth", 0, |vm, t, _| field(vm, t, 1, false));
    method(vm, proto, "getUTCSeconds", 0, |vm, t, _| field(vm, t, 5, false));
    method(vm, proto, "getYear", 0, get_year);
    method(vm, proto, "setDate", 1, |vm, t, a| set_fields(vm, t, a, 2, 1, true));
    method(vm, proto, "setFullYear", 3, |vm, t, a| set_fields(vm, t, a, 0, 3, true));
    method(vm, proto, "setHours", 4, |vm, t, a| set_fields(vm, t, a, 3, 4, true));
    method(vm, proto, "setMilliseconds", 1, |vm, t, a| set_fields(vm, t, a, 6, 1, true));
    method(vm, proto, "setMinutes", 3, |vm, t, a| set_fields(vm, t, a, 4, 3, true));
    method(vm, proto, "setMonth", 2, |vm, t, a| set_fields(vm, t, a, 1, 2, true));
    method(vm, proto, "setSeconds", 2, |vm, t, a| set_fields(vm, t, a, 5, 2, true));
    method(vm, proto, "setTime", 1, set_time);
    method(vm, proto, "setUTCDate", 1, |vm, t, a| set_fields(vm, t, a, 2, 1, false));
    method(vm, proto, "setUTCFullYear", 3, |vm, t, a| set_fields(vm, t, a, 0, 3, false));
    method(vm, proto, "setUTCHours", 4, |vm, t, a| set_fields(vm, t, a, 3, 4, false));
    method(vm, proto, "setUTCMilliseconds", 1, |vm, t, a| set_fields(vm, t, a, 6, 1, false));
    method(vm, proto, "setUTCMinutes", 3, |vm, t, a| set_fields(vm, t, a, 4, 3, false));
    method(vm, proto, "setUTCMonth", 2, |vm, t, a| set_fields(vm, t, a, 1, 2, false));
    method(vm, proto, "setUTCSeconds", 2, |vm, t, a| set_fields(vm, t, a, 5, 2, false));
    method(vm, proto, "setYear", 1, set_year);
    method(vm, proto, "toDateString", 0, to_date_string);
    method(vm, proto, "toISOString", 0, to_iso_string);
    method(vm, proto, "toJSON", 1, to_json);
    method(vm, proto, "toLocaleDateString", 0, to_locale_date_string);
    method(vm, proto, "toLocaleString", 0, to_locale_string);
    method(vm, proto, "toLocaleTimeString", 0, to_locale_time_string);
    method(vm, proto, "toString", 0, to_string);
    method(vm, proto, "toTemporalInstant", 0, to_temporal_instant);
    method(vm, proto, "toTimeString", 0, to_time_string);
    let utc = method(vm, proto, "toUTCString", 0, to_utc_string);
    vm.put_str(proto, "toGMTString", utc, crate::shape::WRITABLE | CONFIGURABLE);
    method(vm, proto, "valueOf", 0, get_time);
    let k = vm.atoms.sym_to_primitive;
    let f = super::native(vm, "[Symbol.toPrimitive]", 1, to_primitive);
    let _ = vm.define_own(proto, k, Desc::data(f, CONFIGURABLE));
}

// ---- 暦の計算 ----

pub fn days_from_civil(y: i64, m: i64, d: i64) -> i64 {
    let y = if m <= 2 { y - 1 } else { y };
    let era = if y >= 0 { y } else { y - 399 } / 400;
    let yoe = y - era * 400;
    let mp = (m + 9) % 12;
    let doy = (153 * mp + 2) / 5 + d - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146097 + doe - 719468
}

pub fn civil_from_days(z: i64) -> (i64, i64, i64) {
    let z = z + 719468;
    let era = if z >= 0 { z } else { z - 146096 } / 146097;
    let doe = z - era * 146097;
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146096) / 365;
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    (if m <= 2 { y + 1 } else { y }, m, d)
}

/// 時刻を [年, 月(0 始まり), 日, 時, 分, 秒, ミリ秒, 曜日] に
pub fn decompose(t: f64) -> [f64; 8] {
    let day = libm::floor(t / MS_DAY);
    let ms = t - day * MS_DAY;
    let (y, m, d) = civil_from_days(day as i64);
    let ms = ms as i64;
    let wd = ((day as i64 % 7) + 11) % 7; // 1970-01-01 は木曜（4）
    [
        y as f64,
        (m - 1) as f64,
        d as f64,
        (ms / 3_600_000) as f64,
        (ms / 60_000 % 60) as f64,
        (ms / 1000 % 60) as f64,
        (ms % 1000) as f64,
        wd as f64,
    ]
}

fn to_int(x: f64) -> f64 {
    if x.is_nan() { 0.0 } else { libm::trunc(x) }
}

/// MakeDay
fn make_day(year: f64, month: f64, date: f64) -> f64 {
    if !year.is_finite() || !month.is_finite() || !date.is_finite() {
        return f64::NAN;
    }
    let (y, m, dt) = (to_int(year), to_int(month), to_int(date));
    let ym = y + libm::floor(m / 12.0);
    if ym.abs() > 400_000.0 {
        return f64::NAN;
    }
    let mn = (m - libm::floor(m / 12.0) * 12.0) as i64;
    let days = days_from_civil(ym as i64, mn + 1, 1);
    days as f64 + dt - 1.0
}

/// MakeTime
fn make_time(h: f64, m: f64, s: f64, ms: f64) -> f64 {
    if !h.is_finite() || !m.is_finite() || !s.is_finite() || !ms.is_finite() {
        return f64::NAN;
    }
    to_int(h) * 3_600_000.0 + to_int(m) * 60_000.0 + to_int(s) * 1000.0 + to_int(ms)
}

fn make_date(day: f64, time: f64) -> f64 {
    if !day.is_finite() || !time.is_finite() {
        return f64::NAN;
    }
    let tv = day * MS_DAY + time;
    if !tv.is_finite() { f64::NAN } else { tv }
}

pub fn time_clip(t: f64) -> f64 {
    if !t.is_finite() || t.abs() > 8.64e15 {
        return f64::NAN;
    }
    to_int(t) + 0.0
}

/// 7 つの数（年、月、日、時、分、秒、ミリ秒）から時刻
fn from_fields(f: &[f64; 7]) -> f64 {
    make_date(make_day(f[0], f[1], f[2]), make_time(f[3], f[4], f[5], f[6]))
}

// ---- 値の出し入れ ----

fn new_date(vm: &mut Vm, proto: Value, t: f64) -> Value {
    let s = vm.root_shape(ObjKind::Date, proto, 0);
    let o = vm.new_object(s);
    let v = vm.number(t);
    vm.set_fixed(o, 0, v);
    o
}

fn this_time(vm: &mut Vm, this: Value) -> R<f64> {
    if vm.heap_is_object(this) && vm.obj_kind(this) == ObjKind::Date {
        let v = vm.fixed(this, 0);
        return Ok(vm.num(v));
    }
    Err(vm.type_error("this is not a Date object."))
}

pub fn time_of(vm: &Vm, o: Value) -> f64 {
    vm.num(vm.fixed(o, 0))
}

fn date_now(vm: &mut Vm, _this: Value, _args: &[Value]) -> R<Value> {
    Ok(vm.number(now()))
}

fn date_ctor(vm: &mut Vm, _this: Value, args: &[Value]) -> R<Value> {
    if vm.native_new_target == Value::UNDEFINED {
        let s = format_string(now(), Fmt::Full);
        return Ok(vm.new_str(&s));
    }
    let nt = vm.native_new_target;
    let t = match args.len() {
        0 => now(),
        1 => {
            let v = args[0];
            if vm.heap_is_object(v) && vm.obj_kind(v) == ObjKind::Date {
                time_of(vm, v)
            } else {
                let p = vm.to_primitive(v, Hint::Default)?;
                if vm.is_string(p) {
                    let s = vm.to_rust(p);
                    parse(&s)
                } else {
                    let n = vm.to_number(p)?;
                    time_clip(n)
                }
            }
        }
        _ => time_clip(utc_of(components(vm, args)?)),
    };
    let proto = vm.proto_from_ctor(nt, |vm| vm.intr.date_proto)?;
    Ok(new_date(vm, proto, t))
}

/// Date(y, m, ...) と Date.UTC の引数から時刻（クリップ前）
fn components(vm: &mut Vm, args: &[Value]) -> R<f64> {
    let mut f = [f64::NAN, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0];
    for i in 0..7.min(args.len()) {
        f[i] = vm.to_number(args[i])?;
    }
    if !f[0].is_nan() {
        let yi = to_int(f[0]);
        if (0.0..=99.0).contains(&yi) {
            f[0] = 1900.0 + yi;
        }
    }
    Ok(from_fields(&f))
}

fn date_utc(vm: &mut Vm, _this: Value, args: &[Value]) -> R<Value> {
    let t = components(vm, args)?;
    Ok(vm.number(time_clip(t)))
}

fn date_parse(vm: &mut Vm, _this: Value, args: &[Value]) -> R<Value> {
    let s = vm.to_rust_string(arg(args, 0))?;
    Ok(vm.number(parse(&s)))
}

fn to_temporal_instant(vm: &mut Vm, this: Value, _args: &[Value]) -> R<Value> {
    let t = this_time(vm, this)?;
    if t.is_nan() {
        return Err(vm.range_error("Invalid time value"));
    }
    super::temporal::instant::create_instant(vm, t as i128 * 1_000_000, Value::UNDEFINED)
}

fn get_time(vm: &mut Vm, this: Value, _args: &[Value]) -> R<Value> {
    this_time(vm, this)?;
    Ok(vm.fixed(this, 0))
}

fn get_timezone_offset(vm: &mut Vm, this: Value, _args: &[Value]) -> R<Value> {
    let t = this_time(vm, this)?;
    if t.is_nan() {
        return Ok(vm.number(f64::NAN));
    }
    let secs = -(offset_ms(t) as i64 / 1000);
    Ok(vm.number(secs as f64 / 60.0))
}

fn field(vm: &mut Vm, this: Value, i: usize, local: bool) -> R<Value> {
    let t = this_time(vm, this)?;
    if t.is_nan() {
        return Ok(vm.number(f64::NAN));
    }
    let t = if local { local_time(t) } else { t };
    Ok(vm.number(decompose(t)[i]))
}

fn get_year(vm: &mut Vm, this: Value, _args: &[Value]) -> R<Value> {
    let t = this_time(vm, this)?;
    if t.is_nan() {
        return Ok(vm.number(f64::NAN));
    }
    Ok(vm.number(decompose(local_time(t))[0] - 1900.0))
}

fn store(vm: &mut Vm, this: Value, t: f64) -> Value {
    let v = vm.number(t);
    vm.set_fixed(this, 0, v);
    v
}

fn set_time(vm: &mut Vm, this: Value, args: &[Value]) -> R<Value> {
    this_time(vm, this)?;
    let n = vm.to_number(arg(args, 0))?;
    Ok(store(vm, this, time_clip(n)))
}

/// first は [年, 月, 日, 時, 分, 秒, ミリ秒] のどこから置き換えるか、max は受ける引数の数
fn set_fields(vm: &mut Vm, this: Value, args: &[Value], first: usize, max: usize, local: bool) -> R<Value> {
    let t = this_time(vm, this)?;
    let mut nums = [f64::NAN; 4];
    let n = args.len().clamp(1, max);
    for i in 0..n {
        nums[i] = vm.to_number(arg(args, i))?;
    }
    // 引数を評価している間に値が変わっていても、最初の t を使う
    let mut t = t;
    if t.is_nan() {
        if first != 0 {
            return Ok(vm.number(f64::NAN));
        }
        t = 0.0;
    } else if local {
        t = local_time(t);
    }
    let d = decompose(t);
    let mut f = [d[0], d[1], d[2], d[3], d[4], d[5], d[6]];
    for i in 0..n {
        f[first + i] = nums[i];
    }
    let mut r = from_fields(&f);
    if local {
        r = utc_of(r);
    }
    let r = time_clip(r);
    Ok(store(vm, this, r))
}

fn set_year(vm: &mut Vm, this: Value, args: &[Value]) -> R<Value> {
    let t = this_time(vm, this)?;
    let y = vm.to_number(arg(args, 0))?;
    if y.is_nan() {
        return Ok(store(vm, this, f64::NAN));
    }
    let t = if t.is_nan() { 0.0 } else { local_time(t) };
    let yi = to_int(y);
    let yyyy = if (0.0..=99.0).contains(&yi) { 1900.0 + yi } else { y };
    let d = decompose(t);
    let r = time_clip(utc_of(from_fields(&[yyyy, d[1], d[2], d[3], d[4], d[5], d[6]])));
    Ok(store(vm, this, r))
}

// ---- 文字列にする ----

const DAYS: [&str; 7] = ["Sun", "Mon", "Tue", "Wed", "Thu", "Fri", "Sat"];
const MONTHS: [&str; 12] = ["Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec"];

#[derive(Clone, Copy, PartialEq)]
enum Fmt {
    Full,
    Date,
    Time,
    Utc,
}

fn year_text4(y: i64) -> String {
    if y < 0 { alloc::format!("-{:04}", -y) } else { alloc::format!("{:04}", y) }
}

fn format_string(t: f64, fmt: Fmt) -> String {
    if t.is_nan() {
        return String::from("Invalid Date");
    }
    let off = if fmt == Fmt::Utc { 0 } else { offset_ms(t) as i64 / 1000 };
    let d = decompose(t + off as f64 * 1000.0);
    let (y, mo, da, h, mi, s, wd) = (d[0] as i64, d[1] as usize, d[2] as i64, d[3] as i64, d[4] as i64, d[5] as i64, d[7] as usize);
    let date = alloc::format!("{} {} {:02} {}", DAYS[wd], MONTHS[mo], da, year_text4(y));
    let (sign, a) = if off < 0 { ('-', -off) } else { ('+', off) };
    let time = alloc::format!("{:02}:{:02}:{:02} GMT{}{:02}{:02}", h, mi, s, sign, a / 3600, a / 60 % 60);
    match fmt {
        Fmt::Full => alloc::format!("{} {}", date, time),
        Fmt::Date => date,
        Fmt::Time => time,
        Fmt::Utc => alloc::format!("{}, {:02} {} {} {:02}:{:02}:{:02} GMT", DAYS[wd], da, MONTHS[mo], year_text4(y), h, mi, s),
    }
}

/// ISO 8601（無効な値は None）
pub fn iso_string(t: f64) -> Option<String> {
    if t.is_nan() {
        return None;
    }
    let d = decompose(t);
    let y = d[0] as i64;
    let ys = if (0..=9999).contains(&y) {
        alloc::format!("{:04}", y)
    } else if y < 0 {
        alloc::format!("-{:06}", -y)
    } else {
        alloc::format!("+{:06}", y)
    };
    Some(alloc::format!(
        "{}-{:02}-{:02}T{:02}:{:02}:{:02}.{:03}Z",
        ys,
        d[1] as i64 + 1,
        d[2] as i64,
        d[3] as i64,
        d[4] as i64,
        d[5] as i64,
        d[6] as i64
    ))
}

macro_rules! fmt_fn {
    ($name:ident, $fmt:expr) => {
        fn $name(vm: &mut Vm, this: Value, _args: &[Value]) -> R<Value> {
            let t = this_time(vm, this)?;
            let s = format_string(t, $fmt);
            Ok(vm.new_str(&s))
        }
    };
}
fmt_fn!(to_string, Fmt::Full);
fmt_fn!(to_date_string, Fmt::Date);
fmt_fn!(to_time_string, Fmt::Time);
fmt_fn!(to_utc_string, Fmt::Utc);

fn to_locale_date_string(vm: &mut Vm, this: Value, args: &[Value]) -> R<Value> {
    let t = this_time(vm, this)?;
    super::intl::datetime::date_to_locale(vm, t, arg(args, 0), arg(args, 1), 0, 0)
}

fn to_locale_time_string(vm: &mut Vm, this: Value, args: &[Value]) -> R<Value> {
    let t = this_time(vm, this)?;
    super::intl::datetime::date_to_locale(vm, t, arg(args, 0), arg(args, 1), 1, 1)
}

fn to_locale_string(vm: &mut Vm, this: Value, args: &[Value]) -> R<Value> {
    let t = this_time(vm, this)?;
    super::intl::datetime::date_to_locale(vm, t, arg(args, 0), arg(args, 1), 2, 2)
}

fn to_iso_string(vm: &mut Vm, this: Value, _args: &[Value]) -> R<Value> {
    let t = this_time(vm, this)?;
    match iso_string(t) {
        Some(s) => Ok(vm.new_str(&s)),
        None => Err(vm.range_error("Invalid time value")),
    }
}

fn to_json(vm: &mut Vm, this: Value, _args: &[Value]) -> R<Value> {
    let o = vm.to_object(this)?;
    let tv = vm.to_primitive(o, Hint::Number)?;
    if vm.is_number(tv) && !vm.num(tv).is_finite() {
        return Ok(Value::NULL);
    }
    let k = vm.key_from_str("toISOString");
    let f = vm.get(o, k, o)?;
    if !vm.is_callable(f) {
        return Err(vm.type_error("toISOString is not a function"));
    }
    vm.call(f, o, &[])
}

fn to_primitive(vm: &mut Vm, this: Value, args: &[Value]) -> R<Value> {
    if !vm.heap_is_object(this) {
        return Err(vm.type_error("Date.prototype[Symbol.toPrimitive] called on non-object"));
    }
    let h = arg(args, 0);
    let string_first = if vm.is_string(h) {
        if vm.str_eq_ascii(h, "string") || vm.str_eq_ascii(h, "default") {
            true
        } else if vm.str_eq_ascii(h, "number") {
            false
        } else {
            let t = vm.to_rust(h);
            return Err(vm.type_error(&alloc::format!("Invalid hint: {}", t)));
        }
    } else {
        let t = vm.describe(h);
        return Err(vm.type_error(&alloc::format!("Invalid hint: {}", t)));
    };
    let order = if string_first {
        [vm.atoms.to_string, vm.atoms.value_of]
    } else {
        [vm.atoms.value_of, vm.atoms.to_string]
    };
    for k in order {
        let f = vm.get(this, k, this)?;
        if vm.is_callable(f) {
            let r = vm.call(f, this, &[])?;
            if !vm.heap_is_object(r) {
                return Ok(r);
            }
        }
    }
    Err(vm.type_error("Cannot convert object to primitive value"))
}

// ---- 文字列から ----

struct Cur<'a> {
    s: &'a [u8],
    i: usize,
}

impl Cur<'_> {
    fn peek(&self) -> u8 {
        self.s.get(self.i).copied().unwrap_or(0)
    }
    fn eat(&mut self, c: u8) -> bool {
        if self.peek() == c && self.i < self.s.len() {
            self.i += 1;
            true
        } else {
            false
        }
    }
    /// ちょうど n 桁
    fn digits(&mut self, n: usize) -> Option<i64> {
        let mut v = 0i64;
        for _ in 0..n {
            let c = self.peek();
            if !c.is_ascii_digit() {
                return None;
            }
            v = v * 10 + (c - b'0') as i64;
            self.i += 1;
        }
        Some(v)
    }
    fn done(&self) -> bool {
        self.i >= self.s.len()
    }
}

fn parse_iso(s: &str) -> Option<f64> {
    let mut c = Cur { s: s.as_bytes(), i: 0 };
    let year = if c.peek() == b'+' || c.peek() == b'-' {
        let neg = c.peek() == b'-';
        c.i += 1;
        let y = c.digits(6)?;
        if neg && y == 0 {
            return None;
        }
        if neg { -y } else { y }
    } else {
        c.digits(4)?
    };
    let (mut month, mut day) = (1, 1);
    if c.eat(b'-') {
        month = c.digits(2)?;
        if c.eat(b'-') {
            day = c.digits(2)?;
        }
    }
    let (mut h, mut mi, mut sec, mut ms) = (0, 0, 0, 0.0);
    let mut offset = Some(0i64);
    if c.eat(b'T') || c.eat(b't') || c.eat(b' ') {
        h = c.digits(2)?;
        if !c.eat(b':') {
            return None;
        }
        mi = c.digits(2)?;
        if c.eat(b':') {
            sec = c.digits(2)?;
            if c.eat(b'.') || c.eat(b',') {
                let start = c.i;
                while c.peek().is_ascii_digit() {
                    c.i += 1;
                }
                if c.i == start {
                    return None;
                }
                let frac = &s[start..c.i];
                let mut x = 0.0;
                let mut scale = 100.0;
                for b in frac.bytes().take(3) {
                    x += (b - b'0') as f64 * scale;
                    scale /= 10.0;
                }
                ms = x;
            }
        }
        offset = None; // 時刻があってオフセットがなければ現地時刻
        if c.eat(b'Z') || c.eat(b'z') {
            offset = Some(0);
        } else if c.peek() == b'+' || c.peek() == b'-' {
            let neg = c.peek() == b'-';
            c.i += 1;
            let oh = c.digits(2)?;
            c.eat(b':');
            let om = c.digits(2)?;
            offset = Some((oh * 60 + om) * if neg { -1 } else { 1 });
        }
    } else if c.peek() == b'Z' || c.peek() == b'z' {
        c.i += 1;
    }
    if !c.done() {
        return None;
    }
    if !(1..=12).contains(&month) || day < 1 || h > 24 || mi > 59 || sec > 59 {
        return None;
    }
    if day > 31 {
        return None;
    }
    if h == 24 && (mi != 0 || sec != 0 || ms != 0.0) {
        return None;
    }
    let days = days_from_civil(year, month, day);
    let t = days as f64 * MS_DAY + (h * 3_600_000 + mi * 60_000 + sec * 1000) as f64 + ms;
    Some(time_clip(match offset {
        Some(o) => t - o as f64 * 60_000.0,
        None => utc_of(t),
    }))
}

/// toString・toUTCString・RFC 2822・"Dec 10, 2026" などの形
fn parse_legacy(s: &str) -> f64 {
    let b = s.as_bytes();
    let n = b.len();
    let mut i = 0;
    let (mut year, mut month, mut day): (Option<i64>, Option<i64>, Option<i64>) = (None, None, None);
    let (mut h, mut mi, mut sec, mut ms) = (0i64, 0i64, 0i64, 0i64);
    let mut offset: Option<i64> = None;
    let mut pm: Option<bool> = None;
    let mut have_time = false;
    while i < n {
        let c = b[i];
        if c == b'(' {
            let mut depth = 0;
            while i < n {
                if b[i] == b'(' {
                    depth += 1;
                } else if b[i] == b')' {
                    depth -= 1;
                    if depth == 0 {
                        i += 1;
                        break;
                    }
                }
                i += 1;
            }
        } else if c.is_ascii_alphabetic() {
            let st = i;
            while i < n && b[i].is_ascii_alphabetic() {
                i += 1;
            }
            let w = s[st..i].to_ascii_lowercase();
            if w.len() >= 3 && MONTHS.iter().any(|m| w.starts_with(&m.to_ascii_lowercase())) && month.is_none() {
                month = MONTHS.iter().position(|m| w.starts_with(&m.to_ascii_lowercase())).map(|p| p as i64);
            } else if w.len() >= 3 && DAYS.iter().any(|d| w.starts_with(&d.to_ascii_lowercase())) {
            } else if w == "am" {
                pm = Some(false);
            } else if w == "pm" {
                pm = Some(true);
            } else if matches!(w.as_str(), "gmt" | "utc" | "ut" | "z") {
                offset.get_or_insert(0);
            } else if let Some(o) = match w.as_str() {
                "est" => Some(-300),
                "edt" => Some(-240),
                "cst" => Some(-360),
                "cdt" => Some(-300),
                "mst" => Some(-420),
                "mdt" => Some(-360),
                "pst" => Some(-480),
                "pdt" => Some(-420),
                _ => None,
            } {
                offset = Some(o);
            } else if w == "t" {
            } else {
                return f64::NAN;
            }
        } else if c.is_ascii_digit() {
            let st = i;
            while i < n && b[i].is_ascii_digit() {
                i += 1;
            }
            let len = i - st;
            let v: i64 = s[st..i].parse().unwrap_or(0);
            if i < n && b[i] == b':' {
                // 時刻
                h = v;
                i += 1;
                let st = i;
                while i < n && b[i].is_ascii_digit() {
                    i += 1;
                }
                mi = s[st..i].parse().unwrap_or(0);
                if i < n && b[i] == b':' {
                    i += 1;
                    let st = i;
                    while i < n && b[i].is_ascii_digit() {
                        i += 1;
                    }
                    sec = s[st..i].parse().unwrap_or(0);
                    if i < n && b[i] == b'.' {
                        i += 1;
                        let st = i;
                        while i < n && b[i].is_ascii_digit() {
                            i += 1;
                        }
                        let f = &s[st..i];
                        let mut x = 0i64;
                        let mut scale = 100;
                        for ch in f.bytes().take(3) {
                            x += (ch - b'0') as i64 * scale;
                            scale /= 10;
                        }
                        ms = x;
                    }
                }
                have_time = true;
            } else if i < n && b[i] == b'/' {
                // m/d/y か y/m/d
                let mut parts = [v, 0, 0];
                let mut lens = [len, 0, 0];
                let mut k = 1;
                while k < 3 && i < n && b[i] == b'/' {
                    i += 1;
                    let st = i;
                    while i < n && b[i].is_ascii_digit() {
                        i += 1;
                    }
                    parts[k] = s[st..i].parse().unwrap_or(0);
                    lens[k] = i - st;
                    k += 1;
                }
                if lens[0] >= 3 {
                    year = Some(parts[0]);
                    month = Some(parts[1] - 1);
                    day = Some(if k > 2 { parts[2] } else { 1 });
                } else {
                    month = Some(parts[0] - 1);
                    day = Some(parts[1]);
                    if k > 2 {
                        year = Some(if lens[2] <= 2 { two_digit_year(parts[2]) } else { parts[2] });
                    }
                }
            } else if len >= 3 || v > 31 {
                year = Some(v);
            } else if day.is_none() {
                day = Some(v);
            } else if year.is_none() {
                year = Some(two_digit_year(v));
            } else {
                return f64::NAN;
            }
        } else if (c == b'+' || c == b'-') && (have_time || offset.is_some()) && i + 1 < n && b[i + 1].is_ascii_digit() {
            let neg = c == b'-';
            i += 1;
            let st = i;
            while i < n && b[i].is_ascii_digit() {
                i += 1;
            }
            let digits = &s[st..i];
            let (oh, om) = if i < n && b[i] == b':' {
                i += 1;
                let st2 = i;
                while i < n && b[i].is_ascii_digit() {
                    i += 1;
                }
                (digits.parse::<i64>().unwrap_or(0), s[st2..i].parse::<i64>().unwrap_or(0))
            } else if digits.len() <= 2 {
                (digits.parse::<i64>().unwrap_or(0), 0)
            } else {
                let v: i64 = digits.parse().unwrap_or(0);
                (v / 100, v % 100)
            };
            offset = Some((oh * 60 + om) * if neg { -1 } else { 1 });
        } else {
            i += 1;
        }
    }
    let (Some(year), Some(month)) = (year, month) else { return f64::NAN };
    let day = day.unwrap_or(1);
    if let Some(p) = pm {
        if h > 12 || h < 1 {
            return f64::NAN;
        }
        h = h % 12 + if p { 12 } else { 0 };
    }
    if !(0..12).contains(&month) || !(1..=31).contains(&day) || h > 24 || mi > 59 || sec > 59 {
        return f64::NAN;
    }
    let days = days_from_civil(year, month + 1, 1) + day - 1;
    let t = days as f64 * MS_DAY + (h * 3_600_000 + mi * 60_000 + sec * 1000 + ms) as f64;
    time_clip(match offset {
        Some(o) => t - o as f64 * 60_000.0,
        None => utc_of(t),
    })
}

fn two_digit_year(v: i64) -> i64 {
    if v < 50 {
        2000 + v
    } else if v < 100 {
        1900 + v
    } else {
        v
    }
}

pub fn parse(s: &str) -> f64 {
    let t = s.trim();
    if let Some(v) = parse_iso(t) {
        return v;
    }
    parse_legacy(t)
}
