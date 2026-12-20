//! ISO 8601 / RFC 9557 の文字列の解析

use super::iso::*;
use super::ops::Dur;
use alloc::string::String;
use alloc::vec::Vec;

#[derive(Clone, Debug, PartialEq)]
pub enum TzAnn {
    /// 分単位のオフセット
    Offset(i64),
    Name(String),
}

#[derive(Clone, Debug, Default)]
pub struct Parsed {
    pub date: Option<Date>,
    pub time: Option<Time>,
    pub z: bool,
    /// 文字列中のオフセット（ナノ秒）
    pub offset: Option<i128>,
    /// オフセットが秒まで書かれている
    pub offset_sub: bool,
    pub tz: Option<TzAnn>,
    pub calendar: Option<String>,
    /// 年・月だけ / 月・日だけの形
    pub year_month: Option<(i64, i64)>,
    pub month_day: Option<(i64, i64)>,
}

struct Cur<'a> {
    c: &'a [char],
    i: usize,
}

impl<'a> Cur<'a> {
    fn peek(&self) -> Option<char> {
        self.c.get(self.i).copied()
    }
    fn eat(&mut self, ch: char) -> bool {
        if self.peek() == Some(ch) {
            self.i += 1;
            true
        } else {
            false
        }
    }
    fn eat_any(&mut self, set: &[char]) -> Option<char> {
        let p = self.peek()?;
        if set.contains(&p) {
            self.i += 1;
            Some(p)
        } else {
            None
        }
    }
    fn digits(&mut self, n: usize) -> Option<i64> {
        let mut v = 0i64;
        for k in 0..n {
            let ch = *self.c.get(self.i + k)?;
            if !ch.is_ascii_digit() {
                return None;
            }
            v = v * 10 + (ch as u8 - b'0') as i64;
        }
        self.i += n;
        Some(v)
    }
    fn end(&self) -> bool {
        self.i >= self.c.len()
    }
}

fn sign_of(ch: char) -> Option<i64> {
    match ch {
        '+' => Some(1),
        '-' => Some(-1),
        _ => None,
    }
}

fn parse_year(c: &mut Cur) -> Option<i64> {
    if let Some(ch) = c.peek() {
        if let Some(s) = sign_of(ch) {
            c.i += 1;
            let v = c.digits(6)?;
            if s < 0 && v == 0 {
                return None;
            }
            return Some(s * v);
        }
    }
    c.digits(4)
}

fn parse_date(c: &mut Cur) -> Option<Date> {
    let y = parse_year(c)?;
    let ext = c.eat('-');
    let m = c.digits(2)?;
    if ext && !c.eat('-') {
        return None;
    }
    let d = c.digits(2)?;
    if !(1..=12).contains(&m) || !(1..=31).contains(&d) {
        return None;
    }
    Some(Date { y, m, d })
}

/// 小数部（1〜9 桁）をナノ秒に
fn parse_fraction(c: &mut Cur) -> Option<i64> {
    let start = c.i;
    let mut n = 0;
    let mut v = 0i64;
    while let Some(ch) = c.peek() {
        if ch.is_ascii_digit() {
            if n == 9 {
                return None;
            }
            v = v * 10 + (ch as u8 - b'0') as i64;
            n += 1;
            c.i += 1;
        } else {
            break;
        }
    }
    if n == 0 {
        c.i = start;
        return None;
    }
    for _ in n..9 {
        v *= 10;
    }
    Some(v)
}

fn parse_time(c: &mut Cur) -> Option<Time> {
    let h = c.digits(2)?;
    if h > 23 {
        return None;
    }
    let (mut mi, mut s, mut frac) = (0, 0, 0);
    let save = c.i;
    if c.eat(':') {
        mi = c.digits(2)?;
        if c.eat(':') {
            s = c.digits(2)?;
            if c.eat_any(&['.', ',']).is_some() {
                frac = parse_fraction(c)?;
            }
        }
    } else if let Some(m) = c.digits(2) {
        mi = m;
        if let Some(sec) = c.digits(2) {
            s = sec;
            if c.eat_any(&['.', ',']).is_some() {
                frac = parse_fraction(c)?;
            }
        }
    } else {
        c.i = save;
    }
    if mi > 59 || s > 60 {
        return None;
    }
    if s == 60 {
        s = 59;
    }
    Some(Time { h, mi, s, ms: frac / 1_000_000, us: frac / 1000 % 1000, ns: frac % 1000 })
}

/// UTC オフセット（ナノ秒）。sub_minute が false なら分まで
fn parse_offset(c: &mut Cur, sub_minute: bool) -> Option<i128> {
    parse_offset_full(c, sub_minute).map(|x| x.0)
}

/// (オフセット, 秒まで書かれていたか)
fn parse_offset_full(c: &mut Cur, sub_minute: bool) -> Option<(i128, bool)> {
    let mut sub = false;
    let s = sign_of(c.peek()?)?;
    c.i += 1;
    let h = c.digits(2)?;
    if h > 23 {
        return None;
    }
    let (mut m, mut sec, mut frac) = (0, 0, 0);
    if c.eat(':') {
        m = c.digits(2)?;
        if sub_minute && c.eat(':') {
            sub = true;
            sec = c.digits(2)?;
            if c.eat_any(&['.', ',']).is_some() {
                frac = parse_fraction(c)?;
            }
        }
    } else if let Some(mm) = c.digits(2) {
        m = mm;
        if sub_minute {
            if let Some(ss) = c.digits(2) {
                sub = true;
                sec = ss;
                if c.eat_any(&['.', ',']).is_some() {
                    frac = parse_fraction(c)?;
                }
            }
        }
    }
    if m > 59 || sec > 59 {
        return None;
    }
    let total = h as i128 * NS_PER_HOUR + m as i128 * NS_PER_MIN + sec as i128 * NS_PER_SEC + frac as i128;
    Some((s as i128 * total, sub))
}

fn is_name_start(ch: char) -> bool {
    ch.is_ascii_alphabetic() || ch == '.' || ch == '_'
}

fn is_name_char(ch: char) -> bool {
    ch.is_ascii_alphanumeric() || matches!(ch, '.' | '_' | '-' | '+')
}

/// [..] の注釈。時間帯は '=' を含まない最初のもの
fn parse_annotations(c: &mut Cur, p: &mut Parsed) -> bool {
    let mut first = true;
    let mut cal_critical = false;
    let mut cal_count = 0;
    while c.peek() == Some('[') {
        c.i += 1;
        let critical = c.eat('!');
        // 閉じ括弧までを切り出す
        let start = c.i;
        while let Some(ch) = c.peek() {
            if ch == ']' {
                break;
            }
            c.i += 1;
        }
        if c.peek() != Some(']') {
            return false;
        }
        let body: Vec<char> = c.c[start..c.i].to_vec();
        c.i += 1;
        if let Some(eq) = body.iter().position(|&x| x == '=') {
            let key: String = body[..eq].iter().collect();
            let val: String = body[eq + 1..].iter().collect();
            // キー: [a-z_][a-z0-9_-]*
            let kb = key.as_bytes();
            if kb.is_empty() || !(kb[0].is_ascii_lowercase() || kb[0] == b'_') {
                return false;
            }
            if !kb.iter().all(|&b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_' || b == b'-') {
                return false;
            }
            // 値: 英数字を '-' でつないだもの
            if val.is_empty() || val.split('-').any(|s| s.is_empty() || !s.bytes().all(|b| b.is_ascii_alphanumeric())) {
                return false;
            }
            if key == "u-ca" {
                cal_count += 1;
                if critical {
                    cal_critical = true;
                }
                if p.calendar.is_none() {
                    p.calendar = Some(val);
                }
            } else if critical {
                return false;
            }
            first = false;
        } else {
            if !first || p.tz.is_some() {
                return false;
            }
            let text: String = body.iter().collect();
            let mut bc = Cur { c: &body, i: 0 };
            if matches!(body.first(), Some(&ch) if sign_of(ch).is_some()) {
                let Some(off) = parse_offset(&mut bc, false) else { return false };
                if !bc.end() {
                    return false;
                }
                p.tz = Some(TzAnn::Offset((off / NS_PER_MIN) as i64));
            } else {
                if !valid_tz_name(&text) {
                    return false;
                }
                p.tz = Some(TzAnn::Name(text));
            }
            first = false;
        }
    }
    if cal_count > 1 && cal_critical {
        return false;
    }
    true
}

fn valid_tz_name(s: &str) -> bool {
    if s.is_empty() {
        return false;
    }
    for comp in s.split('/') {
        let ch: Vec<char> = comp.chars().collect();
        if ch.is_empty() || ch.len() > 14 || !is_name_start(ch[0]) || !ch.iter().all(|&x| is_name_char(x)) {
            return false;
        }
        if comp == "." || comp == ".." {
            return false;
        }
    }
    true
}

/// 日付 [T 時刻 [オフセット]] [注釈]
fn parse_datetime_form(chars: &[char]) -> Option<Parsed> {
    let mut c = Cur { c: chars, i: 0 };
    let mut p = Parsed::default();
    p.date = Some(parse_date(&mut c)?);
    if c.eat_any(&['T', 't', ' ']).is_some() {
        p.time = Some(parse_time(&mut c)?);
        parse_zone_part(&mut c, &mut p)?;
    }
    if !parse_annotations(&mut c, &mut p) || !c.end() {
        return None;
    }
    Some(p)
}

fn parse_zone_part(c: &mut Cur, p: &mut Parsed) -> Option<()> {
    if c.eat_any(&['Z', 'z']).is_some() {
        p.z = true;
    } else if matches!(c.peek(), Some(ch) if sign_of(ch).is_some()) {
        let (o, sub) = parse_offset_full(c, true)?;
        p.offset = Some(o);
        p.offset_sub = sub;
    }
    Some(())
}

fn parse_time_form(chars: &[char]) -> Option<Parsed> {
    let mut c = Cur { c: chars, i: 0 };
    let mut p = Parsed::default();
    let has_t = c.eat_any(&['T', 't']).is_some();
    p.time = Some(parse_time(&mut c)?);
    parse_zone_part(&mut c, &mut p)?;
    if !parse_annotations(&mut c, &mut p) || !c.end() {
        return None;
    }
    if !has_t {
        // 年月・月日と紛らわしい形は時刻にしない
        let upto = chars.iter().position(|&x| x == '[').unwrap_or(chars.len());
        let head = &chars[..upto];
        if parse_year_month_form(head).is_some() || parse_month_day_form(head).is_some() {
            return None;
        }
    }
    Some(p)
}

fn parse_year_month_form(chars: &[char]) -> Option<Parsed> {
    let mut c = Cur { c: chars, i: 0 };
    let mut p = Parsed::default();
    let y = parse_year(&mut c)?;
    c.eat('-');
    let m = c.digits(2)?;
    if !(1..=12).contains(&m) {
        return None;
    }
    p.year_month = Some((y, m));
    if !parse_annotations(&mut c, &mut p) || !c.end() {
        return None;
    }
    Some(p)
}

fn parse_month_day_form(chars: &[char]) -> Option<Parsed> {
    let mut c = Cur { c: chars, i: 0 };
    let mut p = Parsed::default();
    let dashes = c.eat('-') && c.eat('-');
    let _ = dashes;
    let m = c.digits(2)?;
    c.eat('-');
    let d = c.digits(2)?;
    if !(1..=12).contains(&m) || d < 1 || d > days_in_month(1972, m) {
        return None;
    }
    p.month_day = Some((m, d));
    if !parse_annotations(&mut c, &mut p) || !c.end() {
        return None;
    }
    Some(p)
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Date,
    DateTime,
    Time,
    YearMonth,
    MonthDay,
    Instant,
    Zoned,
    Calendar,
}

pub fn parse_iso(s: &str, kind: Kind) -> Option<Parsed> {
    let chars: Vec<char> = s.chars().collect();
    match kind {
        Kind::Date | Kind::DateTime => {
            let p = parse_datetime_form(&chars)?;
            if p.z {
                return None;
            }
            Some(p)
        }
        Kind::Time => {
            let p = parse_time_form(&chars).or_else(|| parse_datetime_form(&chars).filter(|p| p.time.is_some()))?;
            if p.z {
                return None;
            }
            Some(p)
        }
        Kind::YearMonth => {
            let p = parse_datetime_form(&chars).or_else(|| parse_year_month_form(&chars))?;
            if p.z {
                return None;
            }
            Some(p)
        }
        Kind::MonthDay => {
            let p = parse_datetime_form(&chars).or_else(|| parse_month_day_form(&chars))?;
            if p.z {
                return None;
            }
            Some(p)
        }
        Kind::Instant => {
            let p = parse_datetime_form(&chars)?;
            if p.time.is_none() || !(p.z || p.offset.is_some()) {
                return None;
            }
            Some(p)
        }
        Kind::Zoned => {
            let p = parse_datetime_form(&chars)?;
            p.tz.as_ref()?;
            Some(p)
        }
        Kind::Calendar => {
            let p = parse_datetime_form(&chars)
                .or_else(|| parse_time_form(&chars))
                .or_else(|| parse_year_month_form(&chars))
                .or_else(|| parse_month_day_form(&chars));
            match p {
                Some(p) => Some(p),
                None if valid_calendar_id(s) => Some(Parsed { calendar: Some(String::from(s)), ..Parsed::default() }),
                None => None,
            }
        }
    }
}

fn valid_calendar_id(s: &str) -> bool {
    !s.is_empty()
        && s.split('-').all(|p| (3..=8).contains(&p.len()) && p.bytes().all(|b| b.is_ascii_alphanumeric()))
}

/// タイムゾーン識別子の文字列（"UTC"、"+01:00"、名前）。日時文字列も受ける
pub fn parse_tz_string(s: &str) -> Option<TzAnn> {
    let chars: Vec<char> = s.chars().collect();
    if matches!(chars.first(), Some(&ch) if sign_of(ch).is_some()) {
        let mut c = Cur { c: &chars, i: 0 };
        let off = parse_offset(&mut c, false)?;
        if c.end() {
            return Some(TzAnn::Offset((off / NS_PER_MIN) as i64));
        }
    } else if valid_tz_name(s) {
        return Some(TzAnn::Name(String::from(s)));
    }
    // 日時文字列に含まれる時間帯
    let p = parse_datetime_form(&chars).or_else(|| parse_time_form(&chars))?;
    if let Some(t) = p.tz {
        return Some(t);
    }
    if p.z {
        return Some(TzAnn::Name(String::from("UTC")));
    }
    if let Some(off) = p.offset {
        if p.offset_sub {
            return None;
        }
        return Some(TzAnn::Offset((off / NS_PER_MIN) as i64));
    }
    None
}

/// オフセット文字列（"+01:00" など。ナノ秒まで）
pub fn parse_offset_string(s: &str) -> Option<i128> {
    let chars: Vec<char> = s.chars().collect();
    let mut c = Cur { c: &chars, i: 0 };
    let off = parse_offset(&mut c, true)?;
    if c.end() { Some(off) } else { None }
}

// ---- Duration ----

pub fn parse_duration(s: &str) -> Option<Dur> {
    let chars: Vec<char> = s.chars().collect();
    let mut c = Cur { c: &chars, i: 0 };
    let sign = match c.peek().and_then(sign_of) {
        Some(sg) => {
            c.i += 1;
            sg as i128
        }
        None => 1,
    };
    c.eat_any(&['P', 'p'])?;
    let mut d = Dur::default();
    let mut any = false;
    // 日付部
    let mut stage = 0;
    while let Some(ch) = c.peek() {
        if !ch.is_ascii_digit() {
            break;
        }
        let n = number(&mut c)?;
        let u = c.eat_any(&['Y', 'y', 'M', 'm', 'W', 'w', 'D', 'd'])?.to_ascii_uppercase();
        let st = match u {
            'Y' => 1,
            'M' => 2,
            'W' => 3,
            _ => 4,
        };
        if st <= stage {
            return None;
        }
        stage = st;
        match u {
            'Y' => d.y = n,
            'M' => d.mo = n,
            'W' => d.w = n,
            _ => d.d = n,
        }
        any = true;
    }
    if c.eat_any(&['T', 't']).is_some() {
        let mut stage = 0;
        let mut time_any = false;
        let mut frac_seen = false;
        while let Some(ch) = c.peek() {
            if !ch.is_ascii_digit() {
                break;
            }
            if frac_seen {
                return None;
            }
            let n = number(&mut c)?;
            let mut frac = 0i128;
            let mut flen = 0;
            if c.eat_any(&['.', ',']).is_some() {
                let start = c.i;
                let mut v = 0i128;
                while let Some(x) = c.peek() {
                    if x.is_ascii_digit() {
                        v = v * 10 + (x as u8 - b'0') as i128;
                        c.i += 1;
                    } else {
                        break;
                    }
                }
                flen = c.i - start;
                if flen == 0 || flen > 9 {
                    return None;
                }
                frac = v;
            }
            let u = c.eat_any(&['H', 'h', 'M', 'm', 'S', 's'])?.to_ascii_uppercase();
            let st = match u {
                'H' => 1,
                'M' => 2,
                _ => 3,
            };
            if st <= stage {
                return None;
            }
            stage = st;
            let scale = 10i128.pow(9 - flen as u32);
            match u {
                'H' => {
                    d.h = n;
                    if flen > 0 {
                        let ns = frac * scale * 3600;
                        add_frac(&mut d, ns, 1);
                        frac_seen = true;
                    }
                }
                'M' => {
                    d.mi = n;
                    if flen > 0 {
                        add_frac(&mut d, frac * scale * 60, 2);
                        frac_seen = true;
                    }
                }
                _ => {
                    d.s = n;
                    if flen > 0 {
                        add_frac(&mut d, frac * scale, 3);
                        frac_seen = true;
                    }
                }
            }
            time_any = true;
            any = true;
        }
        if !time_any {
            return None;
        }
    }
    if !any || !c.end() {
        return None;
    }
    let a = d.to_arr().map(|v| v * sign);
    Some(Dur::from_arr(&a))
}

/// 小数部分（ナノ秒の単位に直したもの。時なら 1/3600 秒の端数...）を下の単位へ振り分ける
fn add_frac(d: &mut Dur, ns: i128, from: u8) {
    let mut rest = ns;
    if from <= 1 {
        d.mi += rest / NS_PER_MIN;
        rest %= NS_PER_MIN;
    }
    if from <= 2 {
        d.s += rest / NS_PER_SEC;
        rest %= NS_PER_SEC;
    }
    d.ms += rest / NS_PER_MS;
    rest %= NS_PER_MS;
    d.us += rest / NS_PER_US;
    rest %= NS_PER_US;
    d.ns += rest;
}

fn number(c: &mut Cur) -> Option<i128> {
    let start = c.i;
    let mut v: i128 = 0;
    while let Some(ch) = c.peek() {
        if ch.is_ascii_digit() {
            v = v.checked_mul(10)?.checked_add((ch as u8 - b'0') as i128)?;
            if v > 1 << 100 {
                return None;
            }
            c.i += 1;
        } else {
            break;
        }
    }
    if c.i == start { None } else { Some(v) }
}

/// タイムゾーン識別子そのもの（日時文字列は受けない）
pub fn parse_tz_identifier(s: &str) -> Option<TzAnn> {
    let chars: Vec<char> = s.chars().collect();
    if matches!(chars.first(), Some(&ch) if sign_of(ch).is_some()) {
        let mut c = Cur { c: &chars, i: 0 };
        let off = parse_offset(&mut c, false)?;
        return if c.end() { Some(TzAnn::Offset((off / NS_PER_MIN) as i64)) } else { None };
    }
    if valid_tz_name(s) { Some(TzAnn::Name(String::from(s))) } else { None }
}
