//! プロパティバッグの読み取り（PrepareCalendarFields など）と ISO 暦での解決

use super::iso::*;
use super::opts::*;
use super::tz::Tz;
use super::*;
use crate::object::R;
use crate::value::Value;
use crate::vm::Vm;
use alloc::string::String;

// 読む順（プロパティ名の辞書順）
pub const DAY: u32 = 1;
pub const HOUR: u32 = 2;
pub const MICROSECOND: u32 = 4;
pub const MILLISECOND: u32 = 8;
pub const MINUTE: u32 = 16;
pub const MONTH: u32 = 32;
pub const MONTH_CODE: u32 = 64;
pub const NANOSECOND: u32 = 128;
pub const OFFSET: u32 = 256;
pub const SECOND: u32 = 512;
pub const TIME_ZONE: u32 = 1024;
pub const YEAR: u32 = 2048;

pub const DATE: u32 = DAY | MONTH | MONTH_CODE | YEAR;
pub const TIME: u32 = HOUR | MICROSECOND | MILLISECOND | MINUTE | NANOSECOND | SECOND;

const NAMES: [(u32, &str); 12] = [
    (DAY, "day"),
    (HOUR, "hour"),
    (MICROSECOND, "microsecond"),
    (MILLISECOND, "millisecond"),
    (MINUTE, "minute"),
    (MONTH, "month"),
    (MONTH_CODE, "monthCode"),
    (NANOSECOND, "nanosecond"),
    (OFFSET, "offset"),
    (SECOND, "second"),
    (TIME_ZONE, "timeZone"),
    (YEAR, "year"),
];

#[derive(Default, Clone)]
pub struct F {
    pub year: Option<i128>,
    pub month: Option<i128>,
    pub month_code: Option<String>,
    pub day: Option<i128>,
    /// 時・分・秒・ミリ秒・マイクロ秒・ナノ秒
    pub time: [Option<i128>; 6],
    pub offset: Option<String>,
    pub tz: Option<Tz>,
    pub any: bool,
}

/// PrepareCalendarFields。required のものが無ければ TypeError。
/// defaults が true なら時刻の欄は 0 で埋める
pub fn prepare(vm: &mut Vm, item: Value, want: u32, required: u32, defaults: bool) -> R<F> {
    let mut f = F::default();
    for (bit, name) in NAMES {
        if want & bit == 0 {
            continue;
        }
        let v = get(vm, item, name)?;
        if v == Value::UNDEFINED {
            if required & bit != 0 {
                return type_err(vm, &alloc::format!("missing property {}", name));
            }
            continue;
        }
        f.any = true;
        match bit {
            DAY => f.day = Some(to_pos_int_trunc(vm, v)?),
            MONTH => f.month = Some(to_pos_int_trunc(vm, v)?),
            YEAR => f.year = Some(to_int_trunc(vm, v)?),
            MONTH_CODE => {
                let mc = prim_string(vm, v)?;
                let b = mc.as_bytes();
                let ok = (b.len() == 3 || (b.len() == 4 && b[3] == b'L'))
                    && b[0] == b'M'
                    && b[1].is_ascii_digit()
                    && b[2].is_ascii_digit();
                if !ok {
                    return range(vm, "invalid monthCode");
                }
                f.month_code = Some(mc);
            }
            OFFSET => {
                let s = prim_string(vm, v)?;
                if parse::parse_offset_string(&s).is_none() {
                    return range(vm, "invalid offset");
                }
                f.offset = Some(s);
            }
            TIME_ZONE => f.tz = Some(to_time_zone(vm, v)?),
            _ => {
                let i = match bit {
                    HOUR => 0,
                    MINUTE => 1,
                    SECOND => 2,
                    MILLISECOND => 3,
                    MICROSECOND => 4,
                    _ => 5,
                };
                f.time[i] = Some(to_int_trunc(vm, v)?);
            }
        }
    }
    if defaults {
        for i in 0..6 {
            if want & TIME != 0 && f.time[i].is_none() {
                f.time[i] = Some(0);
            }
        }
    }
    Ok(f)
}

/// "M01".."M12" の月番号。ISO 暦では閏月は無い
pub fn parse_month_code(vm: &mut Vm, s: &str) -> R<i128> {
    let b = s.as_bytes();
    if b.len() == 3 && b[0] == b'M' && b[1].is_ascii_digit() && b[2].is_ascii_digit() {
        let n = ((b[1] - b'0') * 10 + (b[2] - b'0')) as i128;
        if (1..=12).contains(&n) {
            return Ok(n);
        }
    }
    range(vm, "invalid monthCode")
}

/// month と monthCode から月を決める。どちらも無ければ TypeError
pub fn resolve_month(vm: &mut Vm, f: &F) -> R<i128> {
    match (&f.month_code, f.month) {
        (Some(mc), m) => {
            let n = parse_month_code(vm, mc)?;
            if let Some(m) = m {
                if m != n {
                    return range(vm, "month and monthCode do not agree");
                }
            }
            Ok(n)
        }
        (None, Some(m)) => Ok(m),
        (None, None) => type_err(vm, "month or monthCode is required"),
    }
}

pub fn month_code_str(m: i64) -> String {
    alloc::format!("M{:02}", m)
}

/// 時刻の欄から Time を作る
pub fn regulate_time_fields(vm: &mut Vm, t: [Option<i128>; 6], constrain: bool) -> R<Time> {
    let a = t.map(|x| x.unwrap_or(0));
    let r = regulate_time(a, constrain);
    re(vm, r)
}

/// CalendarDateFromFields
pub fn date_from_fields(vm: &mut Vm, f: &F, constrain: bool) -> R<Date> {
    let Some(year) = f.year else { return type_err(vm, "year is required") };
    let Some(day) = f.day else { return type_err(vm, "day is required") };
    let month = resolve_month(vm, f)?;
    let d = regulate_date(year.clamp(-(1 << 40), 1 << 40) as i64, month.min(1 << 40) as i64, day.min(1 << 40) as i64, constrain);
    let d = re(vm, d)?;
    if !date_within_limits(d) {
        return range(vm, "date out of range");
    }
    Ok(d)
}

/// 既存の値に上書きする（CalendarMergeFields）。上書き側に month / monthCode があれば元の両方を捨てる
pub fn merge(base: &mut F, over: &F) {
    if over.year.is_some() {
        base.year = over.year;
    }
    if over.month.is_some() || over.month_code.is_some() {
        base.month = over.month;
        base.month_code = over.month_code.clone();
    }
    if over.day.is_some() {
        base.day = over.day;
    }
    for i in 0..6 {
        if over.time[i].is_some() {
            base.time[i] = over.time[i];
        }
    }
    if over.offset.is_some() {
        base.offset = over.offset.clone();
    }
    if over.tz.is_some() {
        base.tz = over.tz;
    }
}

/// with() に渡すオブジェクトが暦や時間帯を持たないこと
pub fn reject_calendar_or_tz(vm: &mut Vm, item: Value) -> R<()> {
    if !vm.heap_is_object(item) {
        return type_err(vm, "argument must be an object");
    }
    if any_slots(vm, item).is_some() {
        return type_err(vm, "argument must be a plain property bag");
    }
    let c = get(vm, item, "calendar")?;
    if c != Value::UNDEFINED {
        return type_err(vm, "calendar not allowed");
    }
    let t = get(vm, item, "timeZone")?;
    if t != Value::UNDEFINED {
        return type_err(vm, "timeZone not allowed");
    }
    Ok(())
}

/// 日付の欄を既存の値から
pub fn from_date(d: Date) -> F {
    F {
        year: Some(d.y as i128),
        month: Some(d.m as i128),
        month_code: Some(month_code_str(d.m)),
        day: Some(d.d as i128),
        ..F::default()
    }
}

pub fn from_time(t: Time) -> F {
    F {
        time: [
            Some(t.h as i128),
            Some(t.mi as i128),
            Some(t.s as i128),
            Some(t.ms as i128),
            Some(t.us as i128),
            Some(t.ns as i128),
        ],
        ..F::default()
    }
}
