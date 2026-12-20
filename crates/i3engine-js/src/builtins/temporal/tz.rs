//! タイムゾーン（UTC と固定オフセットのみ）

use super::iso::*;
use alloc::string::String;
use super::super::tz as tzdb;
use alloc::vec::Vec;

#[derive(Clone, Copy, Debug)]
pub enum Tz {
    Utc,
    /// 分単位のオフセット
    Offset(i64),
    /// IANA の識別子（builtins::tz の識別子番号）。綴りは識別子ごとに残し、比較は primary で行う
    Named(u16),
}

impl PartialEq for Tz {
    fn eq(&self, o: &Tz) -> bool {
        match (self, o) {
            (Tz::Offset(a), Tz::Offset(b)) => a == b,
            (Tz::Offset(_), _) | (_, Tz::Offset(_)) => false,
            (a, b) => a.zone() == b.zone(),
        }
    }
}
impl Eq for Tz {}

pub const COMPATIBLE: u8 = 0;
pub const EARLIER: u8 = 1;
pub const LATER: u8 = 2;
pub const REJECT: u8 = 3;

impl Tz {
    /// IANA の zone 番号（Utc は UTC 扱い）
    fn zone(&self) -> Option<tzdb::Zone> {
        match self {
            Tz::Utc => tzdb::lookup("UTC").map(tzdb::zone_of),
            Tz::Named(i) => Some(tzdb::zone_of(*i as usize)),
            Tz::Offset(_) => None,
        }
    }

    pub fn offset_ns(&self, epoch_ns: i128) -> i128 {
        match self {
            Tz::Utc => 0,
            Tz::Offset(m) => *m as i128 * NS_PER_MIN,
            Tz::Named(i) => {
                tzdb::offset_at(tzdb::zone_of(*i as usize), epoch_ns.div_euclid(NS_PER_SEC) as i64) as i128 * NS_PER_SEC
            }
        }
    }

    /// 次（forward）／前の切り替えの epoch ns。固定オフセットは None
    pub fn transition(&self, epoch_ns: i128, forward: bool) -> Option<i128> {
        let Tz::Named(i) = self else { return None };
        let z = tzdb::zone_of(*i as usize);
        let t = if forward {
            tzdb::next_transition(z, epoch_ns.div_euclid(NS_PER_SEC) as i64)?
        } else {
            tzdb::prev_transition(z, -(-epoch_ns).div_euclid(NS_PER_SEC) as i64)?
        };
        Some(t as i128 * NS_PER_SEC)
    }

    pub fn id(&self) -> String {
        match self {
            Tz::Utc => String::from("UTC"),
            Tz::Offset(m) => format_offset_id(*m),
            Tz::Named(i) => String::from(tzdb::name(*i as usize)),
        }
    }

    /// スロットへの出し入れ用（[分または識別子番号, 種類（0 オフセット、1 UTC、2 IANA）]）
    pub fn to_slots(&self) -> (i128, i128) {
        match self {
            Tz::Utc => (0, 1),
            Tz::Offset(m) => (*m as i128, 0),
            Tz::Named(i) => (*i as i128, 2),
        }
    }

    pub fn from_slots(off: i128, kind: i128) -> Tz {
        match kind {
            0 => Tz::Offset(off as i64),
            1 => Tz::Utc,
            _ => Tz::Named(off as u16),
        }
    }

    pub fn possible_epoch_ns(&self, dt: DateTime) -> Vec<i128> {
        let local = utc_epoch_ns(dt);
        if let Tz::Named(i) = self {
            let secs = local.div_euclid(NS_PER_SEC);
            let sub = local - secs * NS_PER_SEC;
            let z = tzdb::zone_of(*i as usize);
            return tzdb::local_to_epoch(z, secs as i64).into_iter().map(|e| e as i128 * NS_PER_SEC + sub).collect();
        }
        let mut v = Vec::new();
        v.push(local - self.offset_ns(local));
        v
    }
}

pub fn format_offset_id(minutes: i64) -> String {
    let sign = if minutes < 0 { '-' } else { '+' };
    let a = minutes.abs();
    alloc::format!("{}{:02}:{:02}", sign, a / 60, a % 60)
}

/// オフセット（ナノ秒）を ±HH:MM[:SS[.fffffffff]] に
pub fn format_offset_ns(ns: i128) -> String {
    let sign = if ns < 0 { '-' } else { '+' };
    let a = ns.abs();
    let h = a / NS_PER_HOUR;
    let m = a / NS_PER_MIN % 60;
    let s = a / NS_PER_SEC % 60;
    let f = a % NS_PER_SEC;
    let mut out = alloc::format!("{}{:02}:{:02}", sign, h, m);
    if s != 0 || f != 0 {
        out.push_str(&alloc::format!(":{:02}", s));
        if f != 0 {
            let mut frac = alloc::format!("{:09}", f);
            while frac.ends_with('0') {
                frac.pop();
            }
            out.push('.');
            out.push_str(&frac);
        }
    }
    out
}

/// 分に丸めた ±HH:MM（toString の offset 用）
pub fn format_offset_rounded(ns: i128) -> String {
    let m = super::ops::round_to_increment(ns, NS_PER_MIN, 6);
    format_offset_id((m / NS_PER_MIN) as i64)
}

pub fn iso_datetime_for(tz: Tz, epoch_ns: i128) -> DateTime {
    datetime_from_epoch_ns(epoch_ns + tz.offset_ns(epoch_ns))
}

pub fn epoch_ns_for(tz: Tz, dt: DateTime, disamb: u8) -> PR<i128> {
    if !datetime_within_limits(dt) {
        return Err("date-time out of range");
    }
    let possible = tz.possible_epoch_ns(dt);
    let r = match possible.len() {
        1 => possible[0],
        2 => match disamb {
            EARLIER | COMPATIBLE => possible[0],
            LATER => possible[1],
            _ => return Err("ambiguous time"),
        },
        _ => return Err("time does not exist"),
    };
    if !instant_within_limits(r) {
        return Err("date-time out of range");
    }
    Ok(r)
}

pub fn start_of_day(tz: Tz, date: Date) -> PR<i128> {
    epoch_ns_for(tz, DateTime { date, time: midnight() }, COMPATIBLE)
}
