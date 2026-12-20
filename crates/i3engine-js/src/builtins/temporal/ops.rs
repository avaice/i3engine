//! 共通の抽象操作（単位・丸め・Duration の差と丸め）。純粋な整数演算

use super::iso::*;
use super::tz::{self, Tz};

// 単位（小さい番号ほど大きい単位）
pub const YEAR: u8 = 0;
pub const MONTH: u8 = 1;
pub const WEEK: u8 = 2;
pub const DAY: u8 = 3;
pub const HOUR: u8 = 4;
pub const MINUTE: u8 = 5;
pub const SECOND: u8 = 6;
pub const MILLISECOND: u8 = 7;
pub const MICROSECOND: u8 = 8;
pub const NANOSECOND: u8 = 9;

pub const UNIT_NAMES: [&str; 10] =
    ["year", "month", "week", "day", "hour", "minute", "second", "millisecond", "microsecond", "nanosecond"];

// 丸めモード
pub const CEIL: u8 = 0;
pub const FLOOR: u8 = 1;
pub const EXPAND: u8 = 2;
pub const TRUNC: u8 = 3;
pub const HALF_CEIL: u8 = 4;
pub const HALF_FLOOR: u8 = 5;
pub const HALF_EXPAND: u8 = 6;
pub const HALF_TRUNC: u8 = 7;
pub const HALF_EVEN: u8 = 8;

pub fn is_calendar_unit(u: u8) -> bool {
    u <= WEEK
}

pub fn ns_per_unit(u: u8) -> i128 {
    match u {
        DAY => NS_PER_DAY,
        HOUR => NS_PER_HOUR,
        MINUTE => NS_PER_MIN,
        SECOND => NS_PER_SEC,
        MILLISECOND => NS_PER_MS,
        MICROSECOND => NS_PER_US,
        _ => 1,
    }
}

/// 時間単位の丸めの上限（unset は None）
pub fn max_rounding_increment(u: u8) -> Option<i128> {
    match u {
        HOUR => Some(24),
        MINUTE | SECOND => Some(60),
        MILLISECOND | MICROSECOND | NANOSECOND => Some(1000),
        _ => None,
    }
}

pub fn negate_mode(m: u8) -> u8 {
    match m {
        CEIL => FLOOR,
        FLOOR => CEIL,
        HALF_CEIL => HALF_FLOOR,
        HALF_FLOOR => HALF_CEIL,
        x => x,
    }
}

/// 0..=1 の位置 num/den にある値を上側（r2）に丸めるか。neg は元の値が負
pub fn pick_upper(num: i128, den: i128, mode: u8, neg: bool, r1_even: bool) -> bool {
    if num == 0 {
        return false;
    }
    if num >= den {
        return true;
    }
    // 0: zero 1: infinity 2: half-zero 3: half-infinity 4: half-even
    let m = match mode {
        CEIL => if neg { 0 } else { 1 },
        FLOOR => if neg { 1 } else { 0 },
        EXPAND => 1,
        TRUNC => 0,
        HALF_CEIL => if neg { 2 } else { 3 },
        HALF_FLOOR => if neg { 3 } else { 2 },
        HALF_EXPAND => 3,
        HALF_TRUNC => 2,
        _ => 4,
    };
    match m {
        0 => false,
        1 => true,
        _ => {
            let (a, b) = (num * 2, den);
            if a < b {
                false
            } else if a > b {
                true
            } else {
                match m {
                    2 => false,
                    3 => true,
                    _ => !r1_even,
                }
            }
        }
    }
}

/// x を inc の倍数に丸める（RoundNumberToIncrement）
pub fn round_to_increment(x: i128, inc: i128, mode: u8) -> i128 {
    let neg = x < 0;
    let a = x.abs();
    let q = a / inc;
    let rem = a % inc;
    if rem == 0 {
        return x;
    }
    let up = pick_upper(rem, inc, mode, neg, q % 2 == 0);
    let r = (q + up as i128) * inc;
    if neg { -r } else { r }
}

/// 正の数として丸める（RoundNumberToIncrementAsIfPositive）
pub fn round_as_if_positive(x: i128, inc: i128, mode: u8) -> i128 {
    let q = x.div_euclid(inc);
    let rem = x.rem_euclid(inc);
    if rem == 0 {
        return x;
    }
    let up = pick_upper(rem, inc, mode, false, q % 2 == 0);
    (q + up as i128) * inc
}

// ---- Duration ----

#[derive(Clone, Copy, Default, Debug, PartialEq, Eq)]
pub struct Dur {
    pub y: i128,
    pub mo: i128,
    pub w: i128,
    pub d: i128,
    pub h: i128,
    pub mi: i128,
    pub s: i128,
    pub ms: i128,
    pub us: i128,
    pub ns: i128,
}

impl Dur {
    pub fn to_arr(&self) -> [i128; 10] {
        [self.y, self.mo, self.w, self.d, self.h, self.mi, self.s, self.ms, self.us, self.ns]
    }
    pub fn from_arr(a: &[i128]) -> Dur {
        Dur { y: a[0], mo: a[1], w: a[2], d: a[3], h: a[4], mi: a[5], s: a[6], ms: a[7], us: a[8], ns: a[9] }
    }
    pub fn sign(&self) -> i32 {
        for v in self.to_arr() {
            if v < 0 {
                return -1;
            }
            if v > 0 {
                return 1;
            }
        }
        0
    }
    /// 時・分・秒・ミリ秒・マイクロ秒・ナノ秒の合計（ナノ秒）
    pub fn time_ns(&self) -> i128 {
        self.h * NS_PER_HOUR + self.mi * NS_PER_MIN + self.s * NS_PER_SEC + self.ms * NS_PER_MS + self.us * NS_PER_US + self.ns
    }
    pub fn negated(&self) -> Dur {
        let a = self.to_arr().map(|v| -v);
        Dur::from_arr(&a)
    }
    pub fn abs(&self) -> Dur {
        let a = self.to_arr().map(|v| v.abs());
        Dur::from_arr(&a)
    }
    pub fn default_largest_unit(&self) -> u8 {
        for (i, v) in self.to_arr().iter().enumerate() {
            if *v != 0 {
                return i as u8;
            }
        }
        NANOSECOND
    }
    pub fn to_internal(&self) -> Idur {
        Idur { y: self.y, mo: self.mo, w: self.w, d: self.d, t: self.time_ns() }
    }
    /// 日を 24 時間として時間に含める
    pub fn to_internal_24h(&self) -> Idur {
        Idur { y: self.y, mo: self.mo, w: self.w, d: 0, t: self.time_ns() + self.d * NS_PER_DAY }
    }
}

/// 年月日の部分が整数、時間の部分は合計ナノ秒
#[derive(Clone, Copy, Default, Debug, PartialEq, Eq)]
pub struct Idur {
    pub y: i128,
    pub mo: i128,
    pub w: i128,
    pub d: i128,
    pub t: i128,
}

impl Idur {
    pub fn date_sign(&self) -> i32 {
        for v in [self.y, self.mo, self.w, self.d] {
            if v < 0 {
                return -1;
            }
            if v > 0 {
                return 1;
            }
        }
        0
    }
    pub fn sign(&self) -> i32 {
        let s = self.date_sign();
        if s != 0 { s } else { self.t.signum() as i32 }
    }
}

const LIMIT_2_32: i128 = 1 << 32;
const LIMIT_SECONDS: i128 = (1i128 << 53) * NS_PER_SEC;

pub fn is_valid_duration(d: &Dur) -> bool {
    let mut sign = 0;
    for v in d.to_arr() {
        let s = v.signum() as i32;
        if s != 0 {
            if sign != 0 && s != sign {
                return false;
            }
            sign = s;
        }
    }
    if d.y.abs() >= LIMIT_2_32 || d.mo.abs() >= LIMIT_2_32 || d.w.abs() >= LIMIT_2_32 {
        return false;
    }
    let total = d
        .d
        .saturating_mul(NS_PER_DAY)
        .saturating_add(d.h.saturating_mul(NS_PER_HOUR))
        .saturating_add(d.mi.saturating_mul(NS_PER_MIN))
        .saturating_add(d.s.saturating_mul(NS_PER_SEC))
        .saturating_add(d.ms.saturating_mul(NS_PER_MS))
        .saturating_add(d.us.saturating_mul(NS_PER_US))
        .saturating_add(d.ns);
    total.unsigned_abs() < LIMIT_SECONDS as u128
}

/// 時間（ナノ秒）を largest 単位まで繰り上げて Duration に（TemporalDurationFromInternal）
pub fn dur_from_internal(i: &Idur, largest: u8) -> Dur {
    let sign: i128 = if i.t < 0 { -1 } else { 1 };
    let mut ns = i.t.abs();
    let (mut d, mut h, mut m, mut s, mut ms, mut us) = (0, 0, 0, 0, 0, 0);
    match largest {
        YEAR | MONTH | WEEK | DAY => {
            us = ns / 1000;
            ns %= 1000;
            ms = us / 1000;
            us %= 1000;
            s = ms / 1000;
            ms %= 1000;
            m = s / 60;
            s %= 60;
            h = m / 60;
            m %= 60;
            d = h / 24;
            h %= 24;
        }
        HOUR => {
            us = ns / 1000;
            ns %= 1000;
            ms = us / 1000;
            us %= 1000;
            s = ms / 1000;
            ms %= 1000;
            m = s / 60;
            s %= 60;
            h = m / 60;
            m %= 60;
        }
        MINUTE => {
            us = ns / 1000;
            ns %= 1000;
            ms = us / 1000;
            us %= 1000;
            s = ms / 1000;
            ms %= 1000;
            m = s / 60;
            s %= 60;
        }
        SECOND => {
            us = ns / 1000;
            ns %= 1000;
            ms = us / 1000;
            us %= 1000;
            s = ms / 1000;
            ms %= 1000;
        }
        MILLISECOND => {
            us = ns / 1000;
            ns %= 1000;
            ms = us / 1000;
            us %= 1000;
        }
        MICROSECOND => {
            us = ns / 1000;
            ns %= 1000;
        }
        _ => {}
    }
    Dur {
        y: i.y,
        mo: i.mo,
        w: i.w,
        d: i.d + d * sign,
        h: h * sign,
        mi: m * sign,
        s: s * sign,
        ms: ms * sign,
        us: us * sign,
        ns: ns * sign,
    }
}

/// 時間（ナノ秒）の丸め
pub fn round_time_duration(ns: i128, inc: i128, unit: u8, mode: u8) -> i128 {
    round_to_increment(ns, ns_per_unit(unit) * inc, mode)
}

/// 合計を unit 単位の実数に（f64）
pub fn total_time_duration(ns: i128, unit: u8) -> f64 {
    let u = ns_per_unit(unit);
    ratio_to_f64(ns, u)
}

/// num / den を正しく丸めた f64 に
pub fn ratio_to_f64(num: i128, den: i128) -> f64 {
    if den == 0 {
        return f64::NAN;
    }
    let neg = (num < 0) != (den < 0);
    let (n, d) = (num.unsigned_abs(), den.unsigned_abs());
    let q = n / d;
    let mut r = n % d;
    let v = if q >> 64 != 0 {
        q as f64
    } else if q == 0 && r == 0 {
        0.0
    } else {
        // 先頭の 1 を見つけてから 64 ビット分の小数を足す（余りがあれば sticky）
        let mut exp = 0i32;
        let mut big: u128 = q;
        if q == 0 {
            loop {
                r *= 2;
                exp += 1;
                if r >= d {
                    r -= d;
                    break;
                }
            }
            big = 1;
        }
        for _ in 0..64 {
            r *= 2;
            big <<= 1;
            if r >= d {
                r -= d;
                big |= 1;
            }
        }
        let sticky = r != 0;
        let h = 127 - big.leading_zeros() as i32;
        let shift = (h - 52) as u32;
        let mut mant = (big >> shift) as u64;
        let rest = big & ((1u128 << shift) - 1);
        let half = 1u128 << (shift - 1);
        if rest > half || (rest == half && (sticky || mant & 1 == 1)) {
            mant += 1;
        }
        libm::ldexp(mant as f64, shift as i32 - 64 - exp)
    };
    if neg { -v } else { v }
}

// ---- 暦の差 ----

pub fn date_add_idur(d: Date, i: &Idur, constrain: bool) -> PR<Date> {
    add_date(d, i.y, i.mo, i.w, i.d, constrain)
}

/// DifferenceISODateTime
pub fn difference_iso_datetime(a: DateTime, b: DateTime, largest: u8) -> PR<Idur> {
    let mut t = time_to_ns(b.time) - time_to_ns(a.time);
    let time_sign = t.signum() as i64;
    let date_sign = compare_date(a.date, b.date) as i64;
    let mut adjusted = b.date;
    if time_sign == date_sign && time_sign != 0 {
        adjusted = balance_date(adjusted.y, adjusted.m, adjusted.d + time_sign);
        t -= time_sign as i128 * NS_PER_DAY;
    }
    let date_largest = largest.min(DAY);
    let (y, mo, w, d) = difference_date(a.date, adjusted, date_largest);
    if largest != date_largest {
        t += d * NS_PER_DAY;
        return Ok(Idur { y, mo, w, d: 0, t });
    }
    Ok(Idur { y, mo, w, d, t })
}

pub struct Nudge {
    pub dur: Idur,
    pub nudged_ns: i128,
    pub expanded: bool,
    pub total: f64,
}

/// どの時刻・暦を基準にするか
#[derive(Clone, Copy)]
pub struct Rel {
    pub dt: DateTime,
    pub tz: Option<Tz>,
}

fn epoch_for(rel: &Rel, dt: DateTime) -> PR<i128> {
    match rel.tz {
        Some(z) => tz::epoch_ns_for(z, dt, tz::COMPATIBLE),
        None => Ok(utc_epoch_ns(dt)),
    }
}

pub fn nudge_to_calendar_unit(
    sign: i128,
    dur: &Idur,
    dest_ns: i128,
    rel: &Rel,
    inc: i128,
    unit: u8,
    mode: u8,
) -> PR<Nudge> {
    let (r1, r2, start_d, end_d);
    match unit {
        YEAR => {
            let years = round_to_increment(dur.y, inc, TRUNC);
            r1 = years;
            r2 = years + inc * sign;
            start_d = Idur { y: r1, ..Idur::default() };
            end_d = Idur { y: r2, ..Idur::default() };
        }
        MONTH => {
            let months = round_to_increment(dur.mo, inc, TRUNC);
            r1 = months;
            r2 = months + inc * sign;
            start_d = Idur { y: dur.y, mo: r1, ..Idur::default() };
            end_d = Idur { y: dur.y, mo: r2, ..Idur::default() };
        }
        WEEK => {
            let ws = add_date(rel.dt.date, dur.y, dur.mo, 0, 0, true)?;
            let we = add_date(ws, 0, 0, 0, dur.d, true)?;
            let (_, _, uw, _) = difference_date(ws, we, 2);
            let weeks = round_to_increment(dur.w + uw, inc, TRUNC);
            r1 = weeks;
            r2 = weeks + inc * sign;
            start_d = Idur { y: dur.y, mo: dur.mo, w: r1, ..Idur::default() };
            end_d = Idur { y: dur.y, mo: dur.mo, w: r2, ..Idur::default() };
        }
        _ => {
            let days = round_to_increment(dur.d, inc, TRUNC);
            r1 = days;
            r2 = days + inc * sign;
            start_d = Idur { y: dur.y, mo: dur.mo, w: dur.w, d: r1, t: 0 };
            end_d = Idur { y: dur.y, mo: dur.mo, w: dur.w, d: r2, t: 0 };
        }
    }
    let start = date_add_idur(rel.dt.date, &start_d, true)?;
    let end = date_add_idur(rel.dt.date, &end_d, true)?;
    let start_ns = epoch_for(rel, DateTime { date: start, time: rel.dt.time })?;
    let end_ns = epoch_for(rel, DateTime { date: end, time: rel.dt.time })?;
    let mut num = dest_ns - start_ns;
    let mut den = end_ns - start_ns;
    if den == 0 {
        return Err("invalid duration rounding");
    }
    if den < 0 {
        num = -num;
        den = -den;
    }
    let neg = sign < 0;
    let up = if num >= den { true } else { pick_upper(num.max(0), den, mode, neg, (r1.abs() / inc) % 2 == 0) };
    let total = ratio_to_f64(r1 * (end_ns - start_ns) + (dest_ns - start_ns) * inc * sign, end_ns - start_ns);
    if up {
        Ok(Nudge { dur: Idur { t: 0, ..end_d }, nudged_ns: end_ns, expanded: true, total })
    } else {
        Ok(Nudge { dur: Idur { t: 0, ..start_d }, nudged_ns: start_ns, expanded: false, total })
    }
}

pub fn nudge_to_zoned_time(sign: i128, dur: &Idur, rel: &Rel, inc: i128, unit: u8, mode: u8) -> PR<Nudge> {
    let z = rel.tz.unwrap();
    let start = date_add_idur(rel.dt.date, &Idur { t: 0, ..*dur }, true)?;
    let end_date = balance_date(start.y, start.m, start.d + sign as i64);
    let start_ns = tz::epoch_ns_for(z, DateTime { date: start, time: rel.dt.time }, tz::COMPATIBLE)?;
    let end_ns = tz::epoch_ns_for(z, DateTime { date: end_date, time: rel.dt.time }, tz::COMPATIBLE)?;
    let day_span = end_ns - start_ns;
    let unit_len = ns_per_unit(unit);
    let mut rounded = round_to_increment(dur.t, unit_len * inc, mode);
    let beyond = rounded - day_span;
    let (did, day_delta, nudged);
    if beyond.signum() != -sign {
        did = true;
        day_delta = sign;
        rounded = round_to_increment(beyond, unit_len * inc, mode);
        nudged = end_ns + rounded;
    } else {
        did = false;
        day_delta = 0;
        nudged = start_ns + rounded;
    }
    Ok(Nudge { dur: Idur { y: dur.y, mo: dur.mo, w: dur.w, d: dur.d + day_delta, t: rounded }, nudged_ns: nudged, expanded: did, total: 0.0 })
}

pub fn nudge_to_day_or_time(dur: &Idur, dest_ns: i128, largest: u8, inc: i128, unit: u8, mode: u8) -> Nudge {
    let td = dur.t + dur.d * NS_PER_DAY;
    let unit_len = ns_per_unit(unit);
    let rounded = round_to_increment(td, unit_len * inc, mode);
    let diff = rounded - td;
    let whole = td / NS_PER_DAY;
    let rwhole = rounded / NS_PER_DAY;
    let delta = rwhole - whole;
    let did = delta != 0 && delta.signum() == td.signum();
    let nudged = dest_ns + diff;
    let (days, rem) = if largest <= DAY { (rwhole, rounded - rwhole * NS_PER_DAY) } else { (0, rounded) };
    Nudge {
        dur: Idur { y: dur.y, mo: dur.mo, w: dur.w, d: days, t: rem },
        nudged_ns: nudged,
        expanded: did,
        total: 0.0,
    }
}

fn bubble(sign: i128, mut dur: Idur, nudged_ns: i128, rel: &Rel, largest: u8, smallest: u8) -> PR<Idur> {
    if smallest == YEAR {
        return Ok(dur);
    }
    let mut idx = smallest as i32 - 1;
    while idx >= largest as i32 {
        let unit = idx as u8;
        if unit != WEEK || largest == WEEK {
            let end_d = match unit {
                YEAR => Idur { y: dur.y + sign, ..Idur::default() },
                MONTH => Idur { y: dur.y, mo: dur.mo + sign, ..Idur::default() },
                WEEK => Idur { y: dur.y, mo: dur.mo, w: dur.w + sign, ..Idur::default() },
                _ => Idur { y: dur.y, mo: dur.mo, w: dur.w, d: dur.d + sign, t: 0 },
            };
            let end = date_add_idur(rel.dt.date, &end_d, true)?;
            let end_ns = epoch_for(rel, DateTime { date: end, time: rel.dt.time })?;
            let beyond = nudged_ns - end_ns;
            if sign * beyond.signum() >= 0 {
                dur = end_d;
            } else {
                break;
            }
        }
        idx -= 1;
    }
    Ok(dur)
}

/// RoundRelativeDuration
pub fn round_relative_duration(
    dur: &Idur,
    dest_ns: i128,
    rel: &Rel,
    largest: u8,
    inc: i128,
    smallest: u8,
    mode: u8,
) -> PR<Idur> {
    let irregular = is_calendar_unit(smallest) || (rel.tz.is_some() && smallest == DAY);
    let sign: i128 = if dur.sign() < 0 { -1 } else { 1 };
    let n = if irregular {
        nudge_to_calendar_unit(sign, dur, dest_ns, rel, inc, smallest, mode)?
    } else if rel.tz.is_some() {
        nudge_to_zoned_time(sign, dur, rel, inc, smallest, mode)?
    } else {
        nudge_to_day_or_time(dur, dest_ns, largest, inc, smallest, mode)
    };
    let mut out = n.dur;
    if n.expanded && smallest != WEEK {
        let start_unit = smallest.min(DAY);
        out = bubble(sign, out, n.nudged_ns, rel, largest, start_unit)?;
    }
    Ok(out)
}

pub fn total_relative_duration(dur: &Idur, dest_ns: i128, rel: &Rel, unit: u8) -> PR<f64> {
    if is_calendar_unit(unit) || (rel.tz.is_some() && unit == DAY) {
        let sign: i128 = if dur.sign() < 0 { -1 } else { 1 };
        return Ok(nudge_to_calendar_unit(sign, dur, dest_ns, rel, 1, unit, TRUNC)?.total);
    }
    Ok(total_time_duration(dur.t + dur.d * NS_PER_DAY, unit))
}

/// DifferencePlainDateTimeWithRounding
pub fn difference_plain_datetime_rounded(
    a: DateTime,
    b: DateTime,
    largest: u8,
    inc: i128,
    smallest: u8,
    mode: u8,
) -> PR<Idur> {
    if compare_datetime(a, b) == 0 {
        return Ok(Idur::default());
    }
    if !datetime_within_limits(a) || !datetime_within_limits(b) {
        return Err("date-time out of range");
    }
    let diff = difference_iso_datetime(a, b, largest)?;
    if smallest == NANOSECOND && inc == 1 {
        return Ok(diff);
    }
    let rel = Rel { dt: a, tz: None };
    round_relative_duration(&diff, utc_epoch_ns(b), &rel, largest, inc, smallest, mode)
}

pub fn add_instant(ns: i128, t: i128) -> PR<i128> {
    let r = ns + t;
    if !instant_within_limits(r) {
        return Err("instant out of range");
    }
    Ok(r)
}

pub fn add_zoned(ns: i128, z: Tz, d: &Idur, constrain: bool) -> PR<i128> {
    if d.date_sign() == 0 {
        return add_instant(ns, d.t);
    }
    let dt = tz::iso_datetime_for(z, ns);
    let added = date_add_idur(dt.date, d, constrain)?;
    let mid = tz::epoch_ns_for(z, DateTime { date: added, time: dt.time }, tz::COMPATIBLE)?;
    add_instant(mid, d.t)
}

pub fn difference_zoned(ns1: i128, ns2: i128, z: Tz, largest: u8) -> PR<Idur> {
    if ns1 == ns2 {
        return Ok(Idur::default());
    }
    let start = tz::iso_datetime_for(z, ns1);
    let end = tz::iso_datetime_for(z, ns2);
    let sign: i64 = if ns2 - ns1 > 0 { 1 } else { -1 };
    let max_corr = if sign == 1 { 2 } else { 1 };
    let mut corr = 0;
    let mut td = time_to_ns(end.time) - time_to_ns(start.time);
    if td.signum() as i64 == -sign {
        corr += 1;
    }
    let mut inter_date = end.date;
    let mut ok = false;
    while corr <= max_corr && !ok {
        inter_date = balance_date(end.date.y, end.date.m, end.date.d - corr * sign);
        let inter = DateTime { date: inter_date, time: start.time };
        let inter_ns = tz::epoch_ns_for(z, inter, tz::COMPATIBLE)?;
        td = ns2 - inter_ns;
        if sign != -(td.signum() as i64) {
            ok = true;
        }
        corr += 1;
    }
    if !ok {
        return Err("invalid time zone difference");
    }
    let date_largest = largest.min(DAY);
    let (y, mo, w, d) = difference_date(start.date, inter_date, date_largest);
    Ok(Idur { y, mo, w, d, t: td })
}

pub fn difference_zoned_rounded(
    ns1: i128,
    ns2: i128,
    z: Tz,
    largest: u8,
    inc: i128,
    smallest: u8,
    mode: u8,
) -> PR<Idur> {
    if largest >= HOUR {
        let diff = ns2 - ns1;
        return Ok(Idur { t: round_time_duration(diff, inc, smallest, mode), ..Idur::default() });
    }
    let diff = difference_zoned(ns1, ns2, z, largest)?;
    if smallest == NANOSECOND && inc == 1 {
        return Ok(diff);
    }
    let start = tz::iso_datetime_for(z, ns1);
    let rel = Rel { dt: start, tz: Some(z) };
    round_relative_duration(&diff, ns2, &rel, largest, inc, smallest, mode)
}

/// RoundTime: 時刻の丸め。(繰り上がった日数, 時刻)
pub fn round_time(t: Time, inc: i128, unit: u8, mode: u8) -> (i128, Time) {
    let ns = time_to_ns(t);
    let r = round_to_increment(ns, ns_per_unit(unit) * inc, mode);
    (floor_div(r, NS_PER_DAY), time_from_ns(r))
}

pub fn round_datetime(dt: DateTime, inc: i128, unit: u8, mode: u8) -> DateTime {
    let (days, time) = round_time(dt.time, inc, unit, mode);
    DateTime { date: balance_date(dt.date.y, dt.date.m, dt.date.d + days as i64), time }
}
