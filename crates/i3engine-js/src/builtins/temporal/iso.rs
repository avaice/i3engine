//! ISO 8601 暦の計算（純粋な整数演算）

use crate::builtins::date::{civil_from_days, days_from_civil};

pub const NS_PER_DAY: i128 = 86_400_000_000_000;
pub const NS_PER_HOUR: i128 = 3_600_000_000_000;
pub const NS_PER_MIN: i128 = 60_000_000_000;
pub const NS_PER_SEC: i128 = 1_000_000_000;
pub const NS_PER_MS: i128 = 1_000_000;
pub const NS_PER_US: i128 = 1_000;
/// Instant の範囲（ナノ秒）
pub const NS_MAX_INSTANT: i128 = 8_640_000_000_000_000_000_000;
pub const NS_MIN_INSTANT: i128 = -NS_MAX_INSTANT;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Date {
    pub y: i64,
    pub m: i64,
    pub d: i64,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub struct Time {
    pub h: i64,
    pub mi: i64,
    pub s: i64,
    pub ms: i64,
    pub us: i64,
    pub ns: i64,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct DateTime {
    pub date: Date,
    pub time: Time,
}

pub type PR<T> = Result<T, &'static str>;

pub fn floor_div(a: i128, b: i128) -> i128 {
    a.div_euclid(b)
}

pub fn is_leap(y: i64) -> bool {
    y % 4 == 0 && (y % 100 != 0 || y % 400 == 0)
}

pub fn days_in_month(y: i64, m: i64) -> i64 {
    match m {
        1 | 3 | 5 | 7 | 8 | 10 | 12 => 31,
        4 | 6 | 9 | 11 => 30,
        _ => {
            if is_leap(y) {
                29
            } else {
                28
            }
        }
    }
}

pub fn days_in_year(y: i64) -> i64 {
    if is_leap(y) { 366 } else { 365 }
}

pub fn valid_date(y: i64, m: i64, d: i64) -> bool {
    (1..=12).contains(&m) && d >= 1 && d <= days_in_month(y, m)
}

pub fn epoch_days(date: Date) -> i64 {
    days_from_civil(date.y, date.m, date.d)
}

pub fn from_epoch_days(days: i64) -> Date {
    let (y, m, d) = civil_from_days(days);
    Date { y, m, d }
}

/// 月を 1..12 に繰り上げる
pub fn balance_year_month(y: i64, m: i64) -> (i64, i64) {
    let m0 = m - 1;
    (y + m0.div_euclid(12), m0.rem_euclid(12) + 1)
}

/// 日数のずれを繰り上げた日付
pub fn balance_date(y: i64, m: i64, d: i64) -> Date {
    let (y, m) = balance_year_month(y, m);
    from_epoch_days(days_from_civil(y, m, 1) + d - 1)
}

pub fn add_days(date: Date, days: i64) -> Date {
    from_epoch_days(epoch_days(date) + days)
}

pub fn compare_date(a: Date, b: Date) -> i32 {
    match (a.y, a.m, a.d).cmp(&(b.y, b.m, b.d)) {
        core::cmp::Ordering::Less => -1,
        core::cmp::Ordering::Equal => 0,
        core::cmp::Ordering::Greater => 1,
    }
}

pub fn compare_time(a: Time, b: Time) -> i32 {
    let x = time_to_ns(a);
    let y = time_to_ns(b);
    (x > y) as i32 - (x < y) as i32
}

pub fn compare_datetime(a: DateTime, b: DateTime) -> i32 {
    let c = compare_date(a.date, b.date);
    if c != 0 { c } else { compare_time(a.time, b.time) }
}

/// 0 時からのナノ秒
pub fn time_to_ns(t: Time) -> i128 {
    t.h as i128 * NS_PER_HOUR
        + t.mi as i128 * NS_PER_MIN
        + t.s as i128 * NS_PER_SEC
        + t.ms as i128 * NS_PER_MS
        + t.us as i128 * NS_PER_US
        + t.ns as i128
}

/// 0..86400e9 のナノ秒から時刻
pub fn time_from_ns(ns: i128) -> Time {
    let ns = ns.rem_euclid(NS_PER_DAY);
    Time {
        h: (ns / NS_PER_HOUR) as i64,
        mi: (ns / NS_PER_MIN % 60) as i64,
        s: (ns / NS_PER_SEC % 60) as i64,
        ms: (ns / NS_PER_MS % 1000) as i64,
        us: (ns / NS_PER_US % 1000) as i64,
        ns: (ns % 1000) as i64,
    }
}

pub fn valid_time(t: Time) -> bool {
    (0..24).contains(&t.h)
        && (0..60).contains(&t.mi)
        && (0..60).contains(&t.s)
        && (0..1000).contains(&t.ms)
        && (0..1000).contains(&t.us)
        && (0..1000).contains(&t.ns)
}

/// 時刻にナノ秒を足して (繰り上がった日数, 時刻)
pub fn add_time(t: Time, ns: i128) -> (i128, Time) {
    let total = time_to_ns(t) + ns;
    (floor_div(total, NS_PER_DAY), time_from_ns(total))
}

pub fn midnight() -> Time {
    Time::default()
}

pub fn noon() -> Time {
    Time { h: 12, ..Time::default() }
}

/// UTC のエポックからのナノ秒
pub fn utc_epoch_ns(dt: DateTime) -> i128 {
    epoch_days(dt.date) as i128 * NS_PER_DAY + time_to_ns(dt.time)
}

pub fn datetime_from_epoch_ns(ns: i128) -> DateTime {
    let days = floor_div(ns, NS_PER_DAY);
    DateTime { date: from_epoch_days(days as i64), time: time_from_ns(ns) }
}

pub fn date_within_limits(d: Date) -> bool {
    datetime_within_limits(DateTime { date: d, time: noon() })
}

pub fn datetime_within_limits(dt: DateTime) -> bool {
    if dt.date.y.abs() > 400_000 {
        return false;
    }
    if (epoch_days(dt.date)).abs() > 100_000_000 + 1 {
        return false;
    }
    let ns = utc_epoch_ns(dt);
    ns > NS_MIN_INSTANT - NS_PER_DAY && ns < NS_MAX_INSTANT + NS_PER_DAY
}

pub fn year_month_within_limits(y: i64, m: i64) -> bool {
    if !(-271821..=275760).contains(&y) {
        return false;
    }
    if y == -271821 && m < 4 {
        return false;
    }
    if y == 275760 && m > 9 {
        return false;
    }
    true
}

pub fn instant_within_limits(ns: i128) -> bool {
    (NS_MIN_INSTANT..=NS_MAX_INSTANT).contains(&ns)
}

/// 曜日（月曜 = 1 … 日曜 = 7）
pub fn day_of_week(d: Date) -> i64 {
    let days = epoch_days(d);
    // 1970-01-01 は木曜
    (days + 3).rem_euclid(7) + 1
}

pub fn day_of_year(d: Date) -> i64 {
    epoch_days(d) - days_from_civil(d.y, 1, 1) + 1
}

/// (週, 週の年)
pub fn week_of_year(d: Date) -> (i64, i64) {
    let doy = day_of_year(d);
    let dow = day_of_week(d);
    let mut week = (doy - dow + 10) / 7;
    let mut year = d.y;
    if week < 1 {
        year -= 1;
        week = weeks_in_year(year);
    } else if week > weeks_in_year(year) {
        week = 1;
        year += 1;
    }
    (week, year)
}

fn weeks_in_year(y: i64) -> i64 {
    let p = |y: i64| (y + y.div_euclid(4) - y.div_euclid(100) + y.div_euclid(400)).rem_euclid(7);
    if p(y) == 4 || p(y - 1) == 3 { 53 } else { 52 }
}

/// 月・日を範囲に収める（constrain）か、外れたらエラー（reject）
pub fn regulate_date(y: i64, m: i64, d: i64, constrain: bool) -> PR<Date> {
    if constrain {
        let m = m.clamp(1, 12);
        let d = d.clamp(1, days_in_month(y, m));
        Ok(Date { y, m, d })
    } else if valid_date(y, m, d) {
        Ok(Date { y, m, d })
    } else {
        Err("date out of range")
    }
}

pub fn regulate_time(t: [i128; 6], constrain: bool) -> PR<Time> {
    let lim = [23i128, 59, 59, 999, 999, 999];
    let mut o = [0i64; 6];
    for i in 0..6 {
        if constrain {
            o[i] = t[i].clamp(0, lim[i]) as i64;
        } else if t[i] < 0 || t[i] > lim[i] {
            return Err("time value out of range");
        } else {
            o[i] = t[i] as i64;
        }
    }
    Ok(Time { h: o[0], mi: o[1], s: o[2], ms: o[3], us: o[4], ns: o[5] })
}

/// 年・月・週・日を足す（AddISODate）
pub fn add_date(d: Date, years: i128, months: i128, weeks: i128, days: i128, constrain: bool) -> PR<Date> {
    if years.abs() > 1 << 40 || months.abs() > 1 << 40 || weeks.abs() > 1 << 40 || days.abs() > 1 << 50 {
        return Err("date out of range");
    }
    let (y, m) = balance_year_month(d.y + years as i64, d.m + months as i64);
    if y.abs() > 1 << 40 {
        return Err("date out of range");
    }
    let mid = regulate_date(y, m, d.d, constrain)?;
    let r = balance_date(mid.y, mid.m, mid.d + days as i64 + 7 * weeks as i64);
    if !date_within_limits(r) {
        return Err("date out of range");
    }
    Ok(r)
}

fn surpasses(sign: i64, y1: i64, m1: i64, d1: i64, two: Date) -> bool {
    let c = Date { y: y1, m: m1, d: d1.min(days_in_month(y1, m1)) };
    sign as i32 * compare_date(c, two) > 0
}

/// 日付の差 (年, 月, 週, 日)。largest は 0=year 1=month 2=week 3=day
pub fn difference_date(one: Date, two: Date, largest: u8) -> (i128, i128, i128, i128) {
    let sign = -compare_date(one, two) as i64;
    if sign == 0 {
        return (0, 0, 0, 0);
    }
    let mut years = 0i64;
    let mut months = 0i64;
    if largest <= 1 {
        if largest == 0 {
            let mut cand = two.y - one.y;
            if cand != 0 {
                cand -= sign;
            }
            while !surpasses(sign, one.y + cand, one.m, one.d, two) {
                years = cand;
                cand += sign;
            }
        }
        let mut cand = sign;
        let (mut iy, mut im) = balance_year_month(one.y + years, one.m + cand);
        while !surpasses(sign, iy, im, one.d, two) {
            months = cand;
            cand += sign;
            let r = balance_year_month(iy, im + sign);
            iy = r.0;
            im = r.1;
        }
    }
    let (iy, im) = balance_year_month(one.y + years, one.m + months);
    let constrained = regulate_date(iy, im, one.d, true).unwrap();
    let days = epoch_days(two) - epoch_days(constrained);
    if largest == 2 {
        (years as i128, months as i128, (days / 7) as i128, (days % 7) as i128)
    } else {
        (years as i128, months as i128, 0, days as i128)
    }
}
