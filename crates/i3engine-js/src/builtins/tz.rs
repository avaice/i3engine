//! IANA タイムゾーン（tzdata.rs の表を引く）。時刻は UTC の秒、オフセットは東向きの秒

use super::tzdata::{FOOTERS, NAMES, NAME_OFF, NAME_ZONE, ZONES, ZONE_OFF, ZONE_PRIMARY};
use alloc::vec::Vec;
use core::cell::UnsafeCell;
use core::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

pub type Zone = u16;

fn name_at(i: usize) -> &'static str {
    &NAMES[NAME_OFF[i] as usize..NAME_OFF[i + 1] as usize - 1]
}

/// 識別子の数
pub fn name_count() -> usize {
    NAME_ZONE.len()
}

/// i 番目の識別子（ASCII 小文字順）
pub fn name(i: usize) -> &'static str {
    name_at(i)
}

/// 識別子 i の zone
pub fn zone_of(i: usize) -> Zone {
    NAME_ZONE[i]
}

/// 識別子を大文字小文字を無視して探す。識別子の番号を返す
pub fn lookup(s: &str) -> Option<usize> {
    if !s.is_ascii() {
        return None;
    }
    let (mut lo, mut hi) = (0, name_count());
    while lo < hi {
        let mid = (lo + hi) / 2;
        let n = name_at(mid);
        let ord = n.bytes().map(|b| b.to_ascii_lowercase()).cmp(s.bytes().map(|b| b.to_ascii_lowercase()));
        match ord {
            core::cmp::Ordering::Equal => return Some(mid),
            core::cmp::Ordering::Less => lo = mid + 1,
            core::cmp::Ordering::Greater => hi = mid,
        }
    }
    None
}

/// zone の primary 識別子
pub fn primary(z: Zone) -> &'static str {
    name_at(ZONE_PRIMARY[z as usize] as usize)
}

struct Reader<'a>(&'a [u8]);

impl Reader<'_> {
    fn varint(&mut self) -> u64 {
        let (mut n, mut sh) = (0u64, 0);
        loop {
            let b = self.0[0];
            self.0 = &self.0[1..];
            n |= ((b & 0x7F) as u64) << sh;
            if b < 0x80 {
                return n;
            }
            sh += 7;
        }
    }
    fn zigzag(&mut self) -> i64 {
        let n = self.varint();
        ((n >> 1) as i64) ^ -((n & 1) as i64)
    }
}

struct Data {
    footer: &'static str,
    offs: [i32; 32],
    rest: &'static [u8],
    ntrans: usize,
}

fn footer_str(i: usize) -> &'static str {
    FOOTERS.split('\n').nth(i).unwrap_or("")
}

fn decode(z: Zone) -> Data {
    let blob = &ZONES[ZONE_OFF[z as usize] as usize..ZONE_OFF[z as usize + 1] as usize];
    let mut r = Reader(blob);
    let footer = footer_str(r.varint() as usize);
    let n = r.varint() as usize;
    let mut offs = [0i32; 32];
    for o in offs.iter_mut().take(n) {
        *o = r.zigzag() as i32;
    }
    let ntrans = r.varint() as usize;
    Data { footer, offs, rest: r.0, ntrans }
}

impl Data {
    /// (時刻, 切り替え後のオフセット, オフセットが実際に変わるか)
    fn each(&self) -> impl Iterator<Item = (i64, i32, bool)> + '_ {
        let mut r = Reader(self.rest);
        let mut t = 0i64;
        let mut prev = self.offs[0];
        (0..self.ntrans).map(move |k| {
            t = if k == 0 { r.zigzag() } else { t + r.varint() as i64 };
            let i = r.0[0] as usize;
            r.0 = &r.0[1..];
            let o = self.offs[i];
            let changed = o != prev;
            prev = o;
            (t, o, changed)
        })
    }
}

// ---- POSIX TZ の規則 ----

#[derive(Clone, Copy)]
enum Day {
    /// Mm.w.d
    Month(u8, u8, u8),
    /// Jn（うるう日を数えない 1 始まり）
    Julian(u16),
    /// n（0 始まり）
    Zero(u16),
}

#[derive(Clone, Copy)]
struct Rule {
    day: Day,
    time: i32,
}

struct Posix {
    std: i32,
    dst: Option<(i32, Rule, Rule)>,
}

struct P<'a>(&'a [u8]);

impl P<'_> {
    fn peek(&self) -> Option<u8> {
        self.0.first().copied()
    }
    fn name(&mut self) {
        if self.peek() == Some(b'<') {
            while let Some(b) = self.peek() {
                self.0 = &self.0[1..];
                if b == b'>' {
                    break;
                }
            }
        } else {
            while self.peek().is_some_and(|b| b.is_ascii_alphabetic()) {
                self.0 = &self.0[1..];
            }
        }
    }
    fn num(&mut self) -> i32 {
        let mut n = 0;
        while let Some(b) = self.peek().filter(u8::is_ascii_digit) {
            n = n * 10 + (b - b'0') as i32;
            self.0 = &self.0[1..];
        }
        n
    }
    /// [+-]hh[:mm[:ss]] を秒に
    fn hms(&mut self) -> i32 {
        let mut sign = 1;
        match self.peek() {
            Some(b'-') => {
                sign = -1;
                self.0 = &self.0[1..];
            }
            Some(b'+') => self.0 = &self.0[1..],
            _ => {}
        }
        let mut s = self.num() * 3600;
        for unit in [60, 1] {
            if self.peek() == Some(b':') {
                self.0 = &self.0[1..];
                s += self.num() * unit;
            }
        }
        sign * s
    }
    fn rule(&mut self) -> Rule {
        self.0 = &self.0[1..]; // ','
        let day = match self.peek() {
            Some(b'M') => {
                self.0 = &self.0[1..];
                let m = self.num() as u8;
                self.0 = &self.0[1..];
                let w = self.num() as u8;
                self.0 = &self.0[1..];
                Day::Month(m, w, self.num() as u8)
            }
            Some(b'J') => {
                self.0 = &self.0[1..];
                Day::Julian(self.num() as u16)
            }
            _ => Day::Zero(self.num() as u16),
        };
        let mut time = 7200;
        if self.peek() == Some(b'/') {
            self.0 = &self.0[1..];
            time = self.hms();
        }
        Rule { day, time }
    }
}

fn parse_posix(s: &str) -> Posix {
    let mut p = P(s.as_bytes());
    p.name();
    let std = -p.hms();
    if p.peek().is_none() {
        return Posix { std, dst: None };
    }
    p.name();
    let dst = if matches!(p.peek(), Some(b',') | None) { std + 3600 } else { -p.hms() };
    if p.peek() != Some(b',') {
        return Posix { std, dst: None };
    }
    let a = p.rule();
    let b = p.rule();
    Posix { std, dst: Some((dst, a, b)) }
}

fn is_leap(y: i64) -> bool {
    y % 4 == 0 && (y % 100 != 0 || y % 400 == 0)
}

fn days_from_civil(y: i64, m: i64, d: i64) -> i64 {
    let y = if m <= 2 { y - 1 } else { y };
    let era = y.div_euclid(400);
    let yoe = y - era * 400;
    let doy = (153 * (if m > 2 { m - 3 } else { m + 9 }) + 2) / 5 + d - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146097 + doe - 719468
}

fn year_of_days(z: i64) -> i64 {
    let z = z + 719468;
    let era = z.div_euclid(146097);
    let doe = z - era * 146097;
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    yoe + era * 400 + (m <= 2) as i64
}

/// 規則の日の現地時刻（その年の 1/1 0:00 からでなく UTC エポックからの秒、現地時刻のまま）
fn rule_local(r: Rule, y: i64) -> i64 {
    let days = match r.day {
        Day::Month(m, w, d) => {
            let first = days_from_civil(y, m as i64, 1);
            let wd1 = (first + 4).rem_euclid(7); // 1970-01-01 は木曜
            let mut day = 1 + (d as i64 - wd1).rem_euclid(7) + (w as i64 - 1) * 7;
            let dim = match m {
                2 if is_leap(y) => 29,
                2 => 28,
                4 | 6 | 9 | 11 => 30,
                _ => 31,
            };
            while day > dim {
                day -= 7;
            }
            first + day - 1
        }
        Day::Julian(n) => {
            let n = n as i64 - 1;
            days_from_civil(y, 1, 1) + if is_leap(y) && n >= 59 { n + 1 } else { n }
        }
        Day::Zero(n) => days_from_civil(y, 1, 1) + n as i64,
    };
    days * 86400 + r.time as i64
}

impl Posix {
    /// y 年の 2 回の切り替え（UTC の秒と切り替え後のオフセット）、時刻順
    fn year_transitions(&self, y: i64) -> [(i64, i32); 2] {
        let (dst, a, b) = self.dst.unwrap();
        let start = (rule_local(a, y) - self.std as i64, dst);
        let end = (rule_local(b, y) - dst as i64, self.std);
        if start.0 <= end.0 { [start, end] } else { [end, start] }
    }

    fn offset_at(&self, t: i64) -> i32 {
        if self.dst.is_none() {
            return self.std;
        }
        let y = year_of_days((t + self.std as i64).div_euclid(86400));
        let mut best = None;
        for yy in y - 1..=y + 1 {
            for (tt, o) in self.year_transitions(yy) {
                if tt <= t {
                    best = Some(o);
                }
            }
        }
        best.unwrap_or(self.std)
    }

    /// t より後（after）／前（!after）の最初の切り替え
    fn transition(&self, t: i64, after: bool) -> Option<i64> {
        self.dst?;
        let y = year_of_days((t + self.std as i64).div_euclid(86400));
        let mut best = None;
        for yy in y - 1..=y + 1 {
            for (tt, _) in self.year_transitions(yy) {
                if after && tt > t && best.is_none_or(|b| tt < b) {
                    best = Some(tt);
                }
                if !after && tt < t && best.is_none_or(|b| tt > b) {
                    best = Some(tt);
                }
            }
        }
        best
    }
}

/// zone の UTC の秒 t でのオフセット（秒）
pub fn offset_at(z: Zone, t: i64) -> i32 {
    let d = decode(z);
    let mut cur = d.offs[0];
    for (tt, o, _) in d.each() {
        if tt > t {
            return cur;
        }
        cur = o;
    }
    if d.footer.is_empty() { cur } else { parse_posix(d.footer).offset_at(t) }
}

/// t（秒）より後ろの切り替え。t が秒未満を含む場合は呼び出し側で切り上げる
pub fn next_transition(z: Zone, t: i64) -> Option<i64> {
    let d = decode(z);
    let mut last = i64::MIN;
    for (tt, _, changed) in d.each() {
        if tt > t && changed {
            return Some(tt);
        }
        last = last.max(tt);
    }
    if d.footer.is_empty() {
        return None;
    }
    parse_posix(d.footer).transition(t.max(last), true)
}

/// t（秒）より前の切り替え
pub fn prev_transition(z: Zone, t: i64) -> Option<i64> {
    let d = decode(z);
    let mut prev = None;
    let mut last = i64::MIN;
    for (tt, _, changed) in d.each() {
        if tt >= t {
            return prev;
        }
        if changed {
            prev = Some(tt);
        }
        last = tt;
    }
    if !d.footer.is_empty() {
        if let Some(x) = parse_posix(d.footer).transition(t, false).filter(|&x| x > last) {
            return Some(x);
        }
    }
    prev
}

/// 現地時刻（現地の秒）に対応する UTC の秒（0〜2 個、昇順）
pub fn local_to_epoch(z: Zone, local: i64) -> Vec<i64> {
    let a = offset_at(z, local - 86400);
    let b = offset_at(z, local + 86400);
    let mut out = Vec::new();
    for o in [a, b] {
        let e = local - o as i64;
        if offset_at(z, e) == o && !out.contains(&e) {
            out.push(e);
        }
    }
    out.sort();
    out
}

// ---- ホストが決める既定のタイムゾーン（Date の Local。既定は UTC） ----

/// 既定の識別子の番号（None は UTC）
static DEFAULT: AtomicUsize = AtomicUsize::new(UTC);
const UTC: usize = usize::MAX;

/// 前に調べた、既定のゾーンのオフセットの区間（[始まり, 終わり) の秒）
#[derive(Clone, Copy)]
struct Span {
    index: usize,
    lo: i64,
    hi: i64,
    offset: i32,
}

/// ほかのスレッドが使っている間は、待たずに計算し直す
struct Cache {
    busy: AtomicBool,
    span: UnsafeCell<Span>,
}

// SAFETY: span に触るのは、busy を立てたスレッドだけ
unsafe impl Sync for Cache {}

static CACHE: Cache = Cache { busy: AtomicBool::new(false), span: UnsafeCell::new(Span { index: UTC, lo: 0, hi: 0, offset: 0 }) };

impl Cache {
    fn with<T>(&self, f: impl FnOnce(&mut Span) -> T) -> Option<T> {
        if self.busy.swap(true, Ordering::Acquire) {
            return None;
        }
        let r = f(unsafe { &mut *self.span.get() });
        self.busy.store(false, Ordering::Release);
        Some(r)
    }
}

/// 既定のタイムゾーンを識別子（大文字小文字は問わない）で決める。知らない識別子なら false
pub fn set_default(name: &str) -> bool {
    let Some(i) = lookup(name) else { return false };
    let z = zone_of(i);
    let p = primary(z);
    DEFAULT.store(if p == "UTC" { UTC } else { lookup(p).unwrap_or(UTC) }, Ordering::Relaxed);
    true
}

/// 既定の識別子の番号（UTC は None）
pub fn default_index() -> Option<usize> {
    Some(DEFAULT.load(Ordering::Relaxed)).filter(|&i| i != UTC)
}

/// 既定のタイムゾーンの識別子（primary）
pub fn default_id() -> &'static str {
    default_index().map_or("UTC", name)
}

/// 既定のタイムゾーンの zone
pub fn default_zone() -> Zone {
    zone_of(default_index().unwrap_or_else(|| lookup("UTC").unwrap_or(0)))
}

/// zone の POSIX 形式の規則（切り替えを持たない zone は空）
pub fn rule(z: Zone) -> &'static str {
    decode(z).footer
}

/// 既定のタイムゾーンの UTC の秒 t でのオフセット（秒）
pub fn default_offset(t: i64) -> i32 {
    let Some(i) = default_index() else { return 0 };
    let known = CACHE.with(|s| (s.index == i && s.lo <= t && t < s.hi).then_some(s.offset));
    if let Some(Some(o)) = known {
        return o;
    }
    let z = zone_of(i);
    let o = offset_at(z, t);
    let lo = prev_transition(z, t.saturating_add(1)).unwrap_or(i64::MIN);
    let hi = next_transition(z, t).unwrap_or(i64::MAX);
    CACHE.with(|s| *s = Span { index: i, lo, hi, offset: o });
    o
}

/// 既定のタイムゾーンの現地時刻（現地の秒）から UTC の秒。重なりは早い方、飛びは切り替え前のオフセット
pub fn default_resolve(local: i64) -> i64 {
    let a = default_offset(local - 86400);
    let b = default_offset(local + 86400);
    let (ea, eb) = (local - a as i64, local - b as i64);
    match (default_offset(ea) == a, default_offset(eb) == b) {
        (true, true) => ea.min(eb),
        (false, true) => eb,
        _ => ea,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn basic() {
        let i = lookup("america/new_york").unwrap();
        let z = zone_of(i);
        assert_eq!(name(i), "America/New_York");
        assert_eq!(offset_at(z, 1700000000), -5 * 3600);
        assert_eq!(offset_at(z, 1690000000), -4 * 3600);
        assert_eq!(offset_at(z, 4118400000), -4 * 3600); // 2100 年の夏（footer の規則）
        assert_eq!(next_transition(z, 1700000000), Some(1710054000));
        assert_eq!(prev_transition(z, 1700000000), Some(1699164000));
        let k = zone_of(lookup("asia/kolkata").unwrap());
        assert_eq!(offset_at(k, 0), 19800);
        assert_eq!(primary(zone_of(lookup("Etc/UTC").unwrap())), "UTC");
        assert_eq!(zone_of(lookup("Asia/Calcutta").unwrap()), k);
        assert_eq!(local_to_epoch(z, 1710054000 - 18000 + 1800).len(), 0);
        assert_eq!(local_to_epoch(z, 1699164000 - 18000 + 1800).len(), 2);
    }
}
