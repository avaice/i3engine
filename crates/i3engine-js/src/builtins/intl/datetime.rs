//! Intl.DateTimeFormat（暦は西暦のみ）

use super::*;
use crate::builtins::{accessor, date, tz};
use alloc::string::{String, ToString};
use alloc::vec::Vec;

#[repr(C, packed)]
#[derive(Clone, Copy)]
pub struct DtCfg {
    pub loc: u8,
    /// 0 IANA の識別子（tz_idx）、1 UTC からのずれ（tz_off 分）
    pub tz_kind: u8,
    pub tz_idx: u16,
    pub tz_off: i16,
    /// 0 時を出さない、1 h11、2 h12、3 h23、4 h24
    pub hc: u8,
    /// 0 なし、1〜4 要求にあった -u-hc-
    pub hc_kw: u8,
    /// 1 narrow、2 short、3 long
    pub weekday: u8,
    pub era: u8,
    /// 1 numeric、2 2-digit
    pub year: u8,
    /// 1 narrow、2 short、3 long、4 numeric、5 2-digit
    pub month: u8,
    pub day: u8,
    /// 1 narrow、2 short、3 long
    pub day_period: u8,
    pub hour: u8,
    pub minute: u8,
    pub second: u8,
    pub fsd: u8,
    /// 0 なし、1 short、2 long、3 shortOffset、4 longOffset、5 shortGeneric、6 longGeneric
    pub tzn: u8,
    /// 0 なし、1 full、2 long、3 medium、4 short
    pub date_style: u8,
    pub time_style: u8,
    pub ca_kw: u8,
    pub nu_kw: u8,
}

impl DtCfg {
    fn blank(loc: Loc) -> DtCfg {
        DtCfg {
            loc,
            tz_kind: 0,
            tz_idx: 0,
            tz_off: 0,
            hc: 0,
            hc_kw: 0,
            weekday: 0,
            era: 0,
            year: 0,
            month: 0,
            day: 0,
            day_period: 0,
            hour: 0,
            minute: 0,
            second: 0,
            fsd: 0,
            tzn: 0,
            date_style: 0,
            time_style: 0,
            ca_kw: 0,
            nu_kw: 0,
        }
    }
    fn has_date(&self) -> bool {
        self.weekday | self.era | self.year | self.month | self.day != 0 || self.date_style != 0
    }
    fn has_time(&self) -> bool {
        self.day_period | self.hour | self.minute | self.second | self.fsd != 0 || self.time_style != 0
    }
}

fn default_hc(loc: Loc) -> u8 {
    if is_ja(loc) || is_gb(loc) { 3 } else { 2 }
}

fn default_tz(c: &mut DtCfg) {
    let idx = tz::default_index().or_else(|| tz::lookup("UTC")).unwrap_or(0);
    c.tz_kind = 0;
    c.tz_idx = idx as u16;
}

// ---- 設定の読み取り ----

/// required: 0 date、1 time、2 any。defaults: 0 date、1 time、2 all
pub fn new_cfg(vm: &mut Vm, locales: Value, options: Value, required: u8, defaults: u8) -> R<DtCfg> {
    let opts = coerce_options(vm, options)?;
    vm.roots.push(opts);
    let r = read_cfg(vm, locales, opts, required, defaults);
    vm.roots.pop();
    r
}

fn parse_offset(s: &str) -> Option<i16> {
    let b = s.as_bytes();
    if b.len() < 3 || (b[0] != b'+' && b[0] != b'-') || !b[1..].iter().all(|c| c.is_ascii_digit() || *c == b':') {
        return None;
    }
    let sign = if b[0] == b'-' { -1 } else { 1 };
    let rest = &s[1..];
    let (h, m) = match rest.len() {
        2 => (&rest[..2], "00"),
        4 if !rest.contains(':') => (&rest[..2], &rest[2..]),
        5 if rest.as_bytes()[2] == b':' => (&rest[..2], &rest[3..]),
        _ => return None,
    };
    let (h, m): (i16, i16) = (h.parse().ok()?, m.parse().ok()?);
    if h > 23 || m > 59 {
        return None;
    }
    Some(sign * (h * 60 + m))
}

fn read_cfg(vm: &mut Vm, locales: Value, opts: Value, required: u8, defaults: u8) -> R<DtCfg> {
    let (loc, kw) = resolve(vm, locales, opts)?;
    let mut c = DtCfg::blank(loc);
    if let Some(ca) = str_opt(vm, opts, "calendar")? {
        let ok = !ca.is_empty() && ca.split('-').all(|p| (3..=8).contains(&p.len()) && p.bytes().all(|b| b.is_ascii_alphanumeric()));
        if !ok {
            return range(vm, &alloc::format!("Invalid calendar : {}", ca));
        }
    }
    if let Some(nu) = str_opt(vm, opts, "numberingSystem")? {
        let ok = !nu.is_empty() && nu.split('-').all(|p| (3..=8).contains(&p.len()) && p.bytes().all(|b| b.is_ascii_alphanumeric()));
        if !ok {
            return range(vm, &alloc::format!("Invalid numberingSystem : {}", nu));
        }
    }
    for (k, v) in &kw {
        match (k.as_str(), v.as_str()) {
            ("ca", "gregory") => c.ca_kw = 1,
            ("nu", "latn") => c.nu_kw = 1,
            ("hc", "h11") => c.hc_kw = 1,
            ("hc", "h12") => c.hc_kw = 2,
            ("hc", "h23") => c.hc_kw = 3,
            ("hc", "h24") => c.hc_kw = 4,
            _ => {}
        }
    }
    let hour12 = bool_opt(vm, opts, "hour12")?;
    let hcopt = enum_opt(vm, opts, "hourCycle", &["h11", "h12", "h23", "h24"])?;
    let tzv = get_opt(vm, opts, "timeZone")?;
    if tzv == Value::UNDEFINED {
        default_tz(&mut c);
    } else {
        let s = vm.to_rust_string(tzv)?;
        if let Some(off) = parse_offset(&s) {
            c.tz_kind = 1;
            c.tz_off = off;
        } else if let Some(i) = tz::lookup(&s) {
            c.tz_idx = i as u16;
        } else {
            return range(vm, &alloc::format!("Invalid time zone specified: {}", s));
        }
    }
    c.weekday = enum_opt(vm, opts, "weekday", &["narrow", "short", "long"])?.map_or(0, |i| i as u8 + 1);
    c.era = enum_opt(vm, opts, "era", &["narrow", "short", "long"])?.map_or(0, |i| i as u8 + 1);
    c.year = enum_opt(vm, opts, "year", &["numeric", "2-digit"])?.map_or(0, |i| i as u8 + 1);
    c.month = enum_opt(vm, opts, "month", &["narrow", "short", "long", "numeric", "2-digit"])?.map_or(0, |i| i as u8 + 1);
    c.day = enum_opt(vm, opts, "day", &["numeric", "2-digit"])?.map_or(0, |i| i as u8 + 1);
    c.day_period = enum_opt(vm, opts, "dayPeriod", &["narrow", "short", "long"])?.map_or(0, |i| i as u8 + 1);
    c.hour = enum_opt(vm, opts, "hour", &["numeric", "2-digit"])?.map_or(0, |i| i as u8 + 1);
    c.minute = enum_opt(vm, opts, "minute", &["numeric", "2-digit"])?.map_or(0, |i| i as u8 + 1);
    c.second = enum_opt(vm, opts, "second", &["numeric", "2-digit"])?.map_or(0, |i| i as u8 + 1);
    c.fsd = num_opt(vm, opts, "fractionalSecondDigits", 1.0, 3.0)?.map_or(0, |n| n as u8);
    c.tzn = enum_opt(
        vm,
        opts,
        "timeZoneName",
        &["short", "long", "shortOffset", "longOffset", "shortGeneric", "longGeneric"],
    )?
    .map_or(0, |i| i as u8 + 1);
    enum_opt(vm, opts, "formatMatcher", &["basic", "best fit"])?;
    c.date_style = enum_opt(vm, opts, "dateStyle", &["full", "long", "medium", "short"])?.map_or(0, |i| i as u8 + 1);
    c.time_style = enum_opt(vm, opts, "timeStyle", &["full", "long", "medium", "short"])?.map_or(0, |i| i as u8 + 1);
    let styled = c.date_style != 0 || c.time_style != 0;
    if styled {
        for (v, name) in [
            (c.weekday, "weekday"), (c.era, "era"), (c.year, "year"), (c.month, "month"), (c.day, "day"),
            (c.day_period, "dayPeriod"), (c.hour, "hour"), (c.minute, "minute"), (c.second, "second"),
            (c.fsd, "fractionalSecondDigits"), (c.tzn, "timeZoneName"),
        ] {
            if v != 0 {
                return Err(vm.type_error(&alloc::format!("Can't set option {} when {} is used", name,
                    if c.date_style != 0 { "dateStyle" } else { "timeStyle" })));
            }
        }
        if required == 0 && c.time_style != 0 {
            return Err(vm.type_error("Invalid option : timeStyle"));
        }
        if required == 1 && c.date_style != 0 {
            return Err(vm.type_error("Invalid option : dateStyle"));
        }
    } else {
        let mut need = true;
        if (required == 0 || required == 2) && c.weekday | c.year | c.month | c.day != 0 {
            need = false;
        }
        if (required == 1 || required == 2) && c.day_period | c.hour | c.minute | c.second | c.fsd != 0 {
            need = false;
        }
        if need && (defaults == 0 || defaults == 2) {
            c.year = 1;
            c.month = 4;
            c.day = 1;
        }
        if need && (defaults == 1 || defaults == 2) {
            c.hour = 1;
            c.minute = 1;
            c.second = 1;
        }
    }
    resolve_hc(&mut c, hour12, hcopt);
    Ok(c)
}

fn resolve_hc(c: &mut DtCfg, hour12: Option<bool>, hcopt: Option<usize>) {
    if c.hour == 0 && c.time_style == 0 {
        c.hc = 0;
        if c.day_period != 0 {
            c.hc = 0;
        }
        return;
    }
    c.hc = match hour12 {
        Some(true) => if is_ja(c.loc) { 1 } else { 2 },
        Some(false) => 3,
        None => match hcopt {
            Some(i) => i as u8 + 1,
            None if c.hc_kw != 0 => c.hc_kw,
            None => default_hc(c.loc),
        },
    };
}

/// 引数なしの設定
pub fn default_cfg(defaults: u8) -> DtCfg {
    let mut c = DtCfg::blank(default_loc());
    default_tz(&mut c);
    if defaults == 0 || defaults == 2 {
        c.year = 1;
        c.month = 4;
        c.day = 1;
    }
    if defaults == 1 || defaults == 2 {
        c.hour = 1;
        c.minute = 1;
        c.second = 1;
        c.hc = default_hc(c.loc);
    }
    c
}

// ---- パターン ----

#[derive(Clone)]
enum Tok {
    Lit(String),
    F(char, usize),
}

fn parse_pattern(p: &str) -> Vec<Tok> {
    let mut out: Vec<Tok> = Vec::new();
    let cs: Vec<char> = p.chars().collect();
    let mut i = 0;
    let mut lit = String::new();
    while i < cs.len() {
        let ch = cs[i];
        if ch == '\'' {
            if cs.get(i + 1) == Some(&'\'') {
                lit.push('\'');
                i += 2;
                continue;
            }
            i += 1;
            while i < cs.len() && cs[i] != '\'' {
                lit.push(cs[i]);
                i += 1;
            }
            i += 1;
        } else if ch.is_ascii_alphabetic() {
            if !lit.is_empty() {
                out.push(Tok::Lit(core::mem::take(&mut lit)));
            }
            let mut n = 1;
            while i + n < cs.len() && cs[i + n] == ch {
                n += 1;
            }
            out.push(Tok::F(ch, n));
            i += n;
        } else {
            lit.push(ch);
            i += 1;
        }
    }
    if !lit.is_empty() {
        out.push(Tok::Lit(lit));
    }
    out
}

/// ICU 72 は時刻と AM/PM のあいだを U+202F にするが、V8 は U+0020 に戻して返す
const AMPM_SPACE: char = ' ';

fn m_letters(width: u8) -> &'static str {
    match width {
        1 => "MMMMM",
        2 => "MMM",
        3 => "MMMM",
        4 => "M",
        _ => "MM",
    }
}

fn date_pattern(c: &DtCfg) -> String {
    let ja = is_ja(c.loc);
    let gb = is_gb(c.loc);
    if c.date_style != 0 {
        let p = match (ja, gb, c.date_style) {
            (false, false, 1) => "EEEE, MMMM d, y",
            (false, false, 2) => "MMMM d, y",
            (false, false, 3) => "MMM d, y",
            (false, false, _) => "M/d/yy",
            (false, true, 1) => "EEEE d MMMM y",
            (false, true, 2) => "d MMMM y",
            (false, true, 3) => "d MMM y",
            (false, true, _) => "dd/MM/y",
            (true, _, 1) => "y年M月d日EEEE",
            (true, _, 2) => "y年M月d日",
            (true, _, _) => "y/MM/dd",
        };
        return p.to_string();
    }
    let y = match c.year { 1 => "y", 2 => "yy", _ => "" };
    let text_month = (1..=3).contains(&c.month);
    let mut m = if c.month == 0 { String::new() } else { m_letters(c.month).to_string() };
    let mut d = match c.day { 1 => "d".to_string(), 2 => "dd".to_string(), _ => String::new() };
    let w = match c.weekday { 1 => "EEEEE", 2 => "EEE", 3 => "EEEE", _ => "" };
    let g = match c.era { 1 => "GGGGG", 2 => "G", 3 => "GGGG", _ => "" };
    let mut core = String::new();
    if ja {
        if text_month {
            if !y.is_empty() { core.push_str(&alloc::format!("{}年", y)); }
            if !m.is_empty() { core.push_str(&alloc::format!("{}月", if c.month == 1 { "M" } else { "M" })); }
            if !d.is_empty() { core.push_str(&alloc::format!("{}日", d)); }
        } else {
            let n = (!y.is_empty()) as u8 + (!m.is_empty()) as u8 + (!d.is_empty()) as u8;
            let has_m = !m.is_empty();
            if has_m && n >= 2 {
                let mut parts: Vec<&str> = Vec::new();
                if !y.is_empty() { parts.push(y); }
                parts.push(&m);
                if !d.is_empty() { parts.push(&d); }
                core = parts.join("/");
            } else {
                if !y.is_empty() { core.push_str(&alloc::format!("{}年", y)); }
                if has_m { core.push_str(&alloc::format!("{}月", m)); }
                if !d.is_empty() { core.push_str(&alloc::format!("{}日", d)); }
            }
        }
        let mut s = String::new();
        if !g.is_empty() {
            s.push_str(g);
        }
        s.push_str(&core);
        if !w.is_empty() {
            if core.is_empty() {
                s.push_str(if c.weekday == 3 { "EEEE" } else { "EEE" });
            } else if c.weekday == 3 {
                s.push_str("EEEE");
            } else {
                s.push_str(&alloc::format!("({})", w));
            }
        }
        return s;
    }
    if text_month {
        if gb {
            if !d.is_empty() { core.push_str(&d); core.push(' '); }
            core.push_str(&m);
            if !y.is_empty() { core.push(' '); core.push_str(y); }
        } else {
            core.push_str(&m);
            if !d.is_empty() { core.push(' '); core.push_str(&d); }
            if !y.is_empty() { core.push_str(if d.is_empty() { " " } else { ", " }); core.push_str(y); }
        }
    } else {
        if gb && !m.is_empty() && !d.is_empty() {
            m = "MM".to_string();
            d = "dd".to_string();
        } else if gb && !m.is_empty() && !y.is_empty() && d.is_empty() {
            m = "MM".to_string();
        }
        let mut parts: Vec<&str> = Vec::new();
        if gb {
            if !d.is_empty() { parts.push(&d); }
            if !m.is_empty() { parts.push(&m); }
        } else {
            if !m.is_empty() { parts.push(&m); }
            if !d.is_empty() { parts.push(&d); }
        }
        if !y.is_empty() { parts.push(y); }
        core = parts.join("/");
    }
    let mut s = String::new();
    if !w.is_empty() {
        s.push_str(w);
        if !core.is_empty() {
            s.push_str(if gb && c.weekday == 3 && c.month == 3 { " " } else { ", " });
        }
    }
    s.push_str(&core);
    if !g.is_empty() {
        if !s.is_empty() { s.push(' '); }
        s.push_str(g);
    }
    s
}

fn tz_letters(n: u8) -> &'static str {
    match n { 1 => "z", 2 => "zzzz", 3 => "O", 4 => "OOOO", 5 => "v", _ => "vvvv" }
}

fn time_pattern(c: &DtCfg) -> String {
    let ja = is_ja(c.loc);
    let mut tzn = c.tzn;
    let (mut hour, mut minute, mut second) = (c.hour, c.minute, c.second);
    if c.time_style != 0 {
        hour = 1;
        minute = 1;
        second = (c.time_style <= 3) as u8;
        tzn = match c.time_style { 1 => 2, 2 => 1, _ => 0 };
    }
    let mut s = String::new();
    let hc = c.hc;
    let twelve = hc == 1 || hc == 2;
    if hour != 0 {
        let letter = match hc { 1 => 'K', 2 => 'h', 4 => 'k', _ => 'H' };
        let n = if hour == 2 || (!ja && !twelve) { 2 } else { 1 };
        let hs: String = core::iter::repeat_n(letter, n).collect();
        if ja && c.time_style == 1 {
            // 「H時mm分ss秒」
            let mut p = String::new();
            if twelve { p.push('a'); }
            p.push_str(&hs);
            p.push_str("時mm分ss秒");
            if tzn != 0 { p.push(' '); p.push_str(tz_letters(tzn)); }
            return p;
        }
        if twelve && ja {
            s.push(if c.day_period != 0 { 'B' } else { 'a' });
        }
        s.push_str(&hs);
        if ja && minute == 0 && second == 0 {
            s.push('時');
        }
    }
    if minute != 0 {
        if !s.is_empty() && hour != 0 { s.push(':'); }
        else if !s.is_empty() { s.push(':'); }
        s.push_str(if hour != 0 || second != 0 || minute == 2 { "mm" } else { "m" });
    }
    if second != 0 {
        if !s.is_empty() { s.push(':'); }
        s.push_str(if minute != 0 || second == 2 { "ss" } else { "s" });
    }
    if c.fsd != 0 {
        if second != 0 { s.push('.'); }
        for _ in 0..c.fsd { s.push('S'); }
    }
    if twelve && !ja && hour != 0 {
        if c.day_period != 0 {
            s.push(' ');
            s.push('B');
        } else {
            s.push(AMPM_SPACE);
            s.push('a');
        }
    } else if hour == 0 && c.day_period != 0 {
        if !s.is_empty() { s.push(' '); }
        s.push('B');
    }
    if tzn != 0 {
        if !s.is_empty() { s.push(' '); }
        s.push_str(tz_letters(tzn));
    }
    s
}

fn full_pattern(c: &DtCfg) -> String {
    let has_date = c.date_style != 0 || c.weekday | c.era | c.year | c.month | c.day != 0;
    let has_time = c.time_style != 0 || c.hour | c.minute | c.second | c.day_period | c.fsd != 0;
    let (d, t) = (if has_date { date_pattern(c) } else { String::new() }, if has_time { time_pattern(c) } else { String::new() });
    if has_date && has_time {
        let glue = if is_ja(c.loc) {
            " "
        } else if c.date_style == 1 || c.date_style == 2 {
            " 'at' "
        } else {
            ", "
        };
        return alloc::format!("{}{}{}", d, glue, t);
    }
    if has_date && !has_time && c.tzn != 0 {
        return alloc::format!("{}, {}", d, tz_letters(c.tzn));
    }
    if !has_date && !has_time && c.tzn != 0 {
        return tz_letters(c.tzn).to_string();
    }
    if has_date { d } else { t }
}

// ---- 時刻の分解 ----

struct Fields {
    y: i64,
    mo: usize,
    d: i64,
    h: i64,
    mi: i64,
    s: i64,
    ms: i64,
    wd: usize,
    off: i32,
}

fn zone_of(c: &DtCfg) -> Option<tz::Zone> {
    if c.tz_kind == 0 { Some(tz::zone_of(c.tz_idx as usize)) } else { None }
}

fn offset_secs(c: &DtCfg, secs: i64) -> i32 {
    match zone_of(c) {
        Some(z) => tz::offset_at(z, secs),
        None => c.tz_off as i32 * 60,
    }
}

fn fields(c: &DtCfg, t: f64) -> Fields {
    let off = offset_secs(c, libm::floor(t / 1000.0) as i64);
    let d = date::decompose(t + off as f64 * 1000.0);
    Fields {
        y: d[0] as i64,
        mo: d[1] as usize,
        d: d[2] as i64,
        h: d[3] as i64,
        mi: d[4] as i64,
        s: d[5] as i64,
        ms: d[6] as i64,
        wd: d[7] as usize,
        off,
    }
}

fn is_dst(c: &DtCfg, f: &Fields) -> bool {
    let Some(z) = zone_of(c) else { return false };
    let y = f.y;
    let jan = date::days_from_civil(y, 1, 1) * 86400;
    let jul = date::days_from_civil(y, 7, 1) * 86400;
    let std = tz::offset_at(z, jan).min(tz::offset_at(z, jul));
    f.off > std
}

fn offset_name(off: i32, long: bool) -> String {
    if off == 0 {
        return "GMT".to_string();
    }
    let sign = if off < 0 { '-' } else { '+' };
    let a = off.abs();
    let (h, m) = (a / 3600, a / 60 % 60);
    if long {
        alloc::format!("GMT{}{:02}:{:02}", sign, h, m)
    } else if m == 0 {
        alloc::format!("GMT{}{}", sign, h)
    } else {
        alloc::format!("GMT{}{}:{:02}", sign, h, m)
    }
}

fn zone_text(c: &DtCfg, f: &Fields, style: u8) -> String {
    let loc = c.loc;
    let primary = zone_of(c).map(tz::primary);
    let ja = is_ja(loc);
    if primary == Some("UTC") {
        return match style {
            1 => "UTC".to_string(),
            2 => (if ja { "協定世界時" } else { "Coordinated Universal Time" }).to_string(),
            _ => "GMT".to_string(),
        };
    }
    let entry = primary.and_then(data::zone_name);
    let dst = is_dst(c, f);
    match (style, entry) {
        (1, Some(z)) => {
            let pair = if ja {
                z.ja_short
            } else if is_gb(loc) {
                z.gb_short
            } else {
                z.us_short
            };
            match pair {
                Some((s, d)) => (if dst { d } else { s }).to_string(),
                None => offset_name(f.off, false),
            }
        }
        (2, Some(z)) => {
            let (s, d) = if ja { z.ja_long } else { z.en_long };
            (if dst { d } else { s }).to_string()
        }
        (5, Some(z)) if !ja => z.en_generic.1.to_string(),
        (6, Some(z)) if !ja => z.en_generic.0.to_string(),
        (2, None) | (4, _) | (6, _) => offset_name(f.off, true),
        _ => offset_name(f.off, false),
    }
}

// ---- 書式化 ----

fn pad(n: i64, w: usize) -> String {
    let s = n.abs().to_string();
    let mut o = String::new();
    if n < 0 {
        o.push('-');
    }
    for _ in s.len()..w {
        o.push('0');
    }
    o.push_str(&s);
    o
}

fn day_period_flexible(c: &DtCfg, f: &Fields) -> &'static str {
    if is_ja(c.loc) {
        return if f.h < 12 { "午前" } else { "午後" };
    }
    if f.h == 12 && f.mi == 0 && f.s == 0 {
        return "noon";
    }
    if f.h == 0 && f.mi == 0 && f.s == 0 {
        return "midnight";
    }
    match f.h {
        6..=11 => "in the morning",
        12..=17 => "in the afternoon",
        18..=20 => "in the evening",
        _ => "at night",
    }
}

fn render(c: &DtCfg, toks: &[Tok], f: &Fields) -> Vec<Part> {
    let ja = is_ja(c.loc);
    let mut out: Vec<Part> = Vec::new();
    for t in toks {
        match t {
            Tok::Lit(s) => out.push(Part::new("literal", s.as_str())),
            Tok::F(ch, n) => {
                let n = *n;
                let (ty, v): (&'static str, String) = match ch {
                    'G' => {
                        let bc = f.y <= 0;
                        (
                            "era",
                            if ja {
                                if bc { "紀元前" } else { "西暦" }.to_string()
                            } else {
                                match (n, bc) {
                                    (1..=3, true) => "BC",
                                    (1..=3, false) => "AD",
                                    (4, true) => "Before Christ",
                                    (4, false) => "Anno Domini",
                                    (_, true) => "B",
                                    (_, false) => "A",
                                }
                                .to_string()
                            },
                        )
                    }
                    'y' => {
                        let y = if f.y <= 0 { 1 - f.y } else { f.y };
                        ("year", if n == 2 { pad(y % 100, 2) } else { pad(y, n) })
                    }
                    'M' | 'L' => (
                        "month",
                        match n {
                            1 | 2 => pad(f.mo as i64 + 1, n),
                            3 => if ja { alloc::format!("{}月", f.mo + 1) } else { data::EN_MONTHS_SHORT[f.mo].to_string() },
                            4 => if ja { alloc::format!("{}月", f.mo + 1) } else { data::EN_MONTHS[f.mo].to_string() },
                            _ => if ja { (f.mo + 1).to_string() } else { data::EN_MONTHS[f.mo][..1].to_string() },
                        },
                    ),
                    'd' => ("day", pad(f.d, n)),
                    'E' | 'c' => (
                        "weekday",
                        if ja {
                            if n == 4 { alloc::format!("{}曜日", data::JA_DAYS[f.wd]) } else { data::JA_DAYS[f.wd].to_string() }
                        } else {
                            match n {
                                4 => data::EN_DAYS[f.wd],
                                5 => data::EN_DAYS_NARROW[f.wd],
                                _ => data::EN_DAYS_SHORT[f.wd],
                            }
                            .to_string()
                        },
                    ),
                    'a' => (
                        "dayPeriod",
                        if ja {
                            if f.h < 12 { "午前" } else { "午後" }.to_string()
                        } else if is_gb(c.loc) {
                            if f.h < 12 { "am" } else { "pm" }.to_string()
                        } else {
                            match (n, f.h < 12) {
                                (5, true) => "a",
                                (5, false) => "p",
                                (_, true) => "AM",
                                (_, false) => "PM",
                            }
                            .to_string()
                        },
                    ),
                    'B' => ("dayPeriod", day_period_flexible(c, f).to_string()),
                    'h' => ("hour", pad(if f.h % 12 == 0 { 12 } else { f.h % 12 }, n)),
                    'H' => ("hour", pad(f.h, n)),
                    'K' => ("hour", pad(f.h % 12, n)),
                    'k' => ("hour", pad(if f.h == 0 { 24 } else { f.h }, n)),
                    'm' => ("minute", pad(f.mi, n)),
                    's' => ("second", pad(f.s, n)),
                    'S' => {
                        let ms = pad(f.ms, 3);
                        ("fractionalSecond", ms[..n.min(3)].to_string())
                    }
                    'z' => ("timeZoneName", zone_text(c, f, if n == 4 { 2 } else { 1 })),
                    'O' => ("timeZoneName", zone_text(c, f, if n == 4 { 4 } else { 3 })),
                    'v' => ("timeZoneName", zone_text(c, f, if n == 4 { 6 } else { 5 })),
                    _ => ("literal", String::new()),
                };
                out.push(Part::new(ty, v));
            }
        }
    }
    out
}

pub fn format_parts(c: &DtCfg, t: f64) -> Vec<Part> {
    let toks = parse_pattern(&full_pattern(c));
    render(c, &toks, &fields(c, t))
}

pub fn format_string(c: &DtCfg, t: f64) -> String {
    parts_text(&format_parts(c, t))
}

// ---- 範囲 ----

fn tagged(mut parts: Vec<Part>, src: &'static str) -> Vec<Part> {
    for p in parts.iter_mut() {
        p.tag = Some(("source", src));
    }
    parts
}

fn range_sep(c: &DtCfg) -> &'static str {
    if is_ja(c.loc) { "～" } else { " – " }
}

fn range_parts_of(c: &DtCfg, a: f64, b: f64) -> Vec<Part> {
    let pa = format_parts(c, a);
    let pb = format_parts(c, b);
    if parts_text(&pa) == parts_text(&pb) {
        return tagged(pa, "shared");
    }
    let (fa, fb) = (fields(c, a), fields(c, b));
    let ja = is_ja(c.loc);
    let gb = is_gb(c.loc);
    if ja && c.year != 0 && c.month == 2 && c.day != 0 && c.weekday == 0 && c.era == 0 && !c.has_time() {
        // 2026/12/03～2026/12/05
        let mut rc = *c;
        (rc.year, rc.month, rc.day) = (1, 5, 2);
        let mut out = tagged(format_parts(&rc, a), "startRange");
        out.push(Part::tagged("literal", "～", "source", "shared"));
        out.extend(tagged(format_parts(&rc, b), "endRange"));
        return out;
    }
    let sep_part = |s: &str| Part::tagged("literal", s, "source", "shared");
    let styled = c.date_style != 0 || c.time_style != 0;
    // 日付だけ（年月日・文字の月）
    let date_only = !c.has_time() && c.tzn == 0 && c.weekday == 0 && c.era == 0 && !styled && c.month != 0 && (1..=3).contains(&c.month);
    if date_only && !ja && fa.y == fb.y && c.year != 0 && c.day != 0 {
        let same_month = fa.mo == fb.mo;
        // 年・月・日のどれを出すかを変えて書式化する
        let piece = |f: &Fields, year: bool, month: bool, day: bool| -> Vec<Part> {
            let mut pc = *c;
            if !year { pc.year = 0; }
            if !month { pc.month = 0; }
            if !day { pc.day = 0; }
            render(&pc, &parse_pattern(&date_pattern(&pc)), f)
        };
        let lit = |s: &str| Part::tagged("literal", s, "source", "shared");
        let mut out: Vec<Part> = Vec::new();
        if gb {
            out.extend(tagged(piece(&fa, false, !same_month, true), "startRange"));
            out.push(sep_part(" – "));
            out.extend(tagged(piece(&fb, false, !same_month, true), "endRange"));
            if same_month {
                out.push(lit(" "));
                out.extend(tagged(piece(&fa, false, true, false), "shared"));
            }
            out.push(lit(" "));
            out.extend(tagged(piece(&fa, true, false, false), "shared"));
        } else {
            out.extend(tagged(piece(&fa, false, true, true), "startRange"));
            out.push(sep_part(" – "));
            out.extend(tagged(piece(&fb, false, !same_month, true), "endRange"));
            out.push(lit(", "));
            out.extend(tagged(piece(&fa, true, false, false), "shared"));
        }
        return out;
    }
    // 同じ日の時刻だけが違う
    if c.has_time() && c.hour != 0 && !styled && c.tzn == 0 {
        let same_day = fa.y == fb.y && fa.mo == fb.mo && fa.d == fb.d;
        if same_day || !c.has_date() {
            let mut tc = *c;
            tc.year = 0; tc.month = 0; tc.day = 0; tc.weekday = 0; tc.era = 0;
            let tt = parse_pattern(&time_pattern(&tc));
            let mut out: Vec<Part> = Vec::new();
            if c.has_date() {
                let mut dc = *c;
                dc.hour = 0; dc.minute = 0; dc.second = 0; dc.fsd = 0; dc.day_period = 0;
                out.extend(tagged(render(&dc, &parse_pattern(&date_pattern(&dc)), &fa), "shared"));
                out.push(Part::tagged("literal", if ja { " " } else { ", " }, "source", "shared"));
            }
            let twelve = c.hc == 1 || c.hc == 2;
            let same_period = (fa.h < 12) == (fb.h < 12);
            if twelve && !ja && same_period && c.day_period == 0 {
                // 3:04 – 5:06 PM（午前午後は後ろにまとめる）
                let strip: Vec<Tok> = tt.iter().filter(|t| !matches!(t, Tok::F('a', _))).cloned().collect();
                let strip = trim_tail(strip);
                out.extend(tagged(render(&tc, &strip, &fa), "startRange"));
                out.push(sep_part(" – "));
                out.extend(tagged(render(&tc, &strip, &fb), "endRange"));
                out.push(Part::tagged("literal", AMPM_SPACE.to_string(), "source", "shared"));
                let ap = render(&tc, &[Tok::F('a', 1)], &fa);
                out.extend(tagged(ap, "shared"));
            } else {
                out.extend(tagged(render(&tc, &tt, &fa), "startRange"));
                out.push(sep_part(range_sep(c)));
                out.extend(tagged(render(&tc, &tt, &fb), "endRange"));
            }
            return out;
        }
    }
    let mut out = tagged(pa, "startRange");
    out.push(sep_part(range_sep(c)));
    out.extend(tagged(pb, "endRange"));
    out
}

fn trim_tail(mut t: Vec<Tok>) -> Vec<Tok> {
    while let Some(Tok::Lit(_)) = t.last() {
        t.pop();
    }
    t
}

// ---- クラス ----

fn this_cfg(vm: &mut Vm, this: Value, what: &str) -> R<DtCfg> {
    let d = this_intl(vm, this, K_DATETIME, what)?;
    Ok(pod_read(&d))
}

fn ctor(vm: &mut Vm, _this: Value, args: &[Value]) -> R<Value> {
    let nt = new_target(vm, true, "DateTimeFormat")?;
    let proto = proto_for(vm, nt, K_DATETIME)?;
    vm.roots.push(proto);
    let cfg = new_cfg(vm, arg(args, 0), arg(args, 1), 2, 0);
    vm.roots.pop();
    let cfg = cfg?;
    Ok(new_intl(vm, K_DATETIME, proto, &pod_bytes(&cfg), Value::UNDEFINED))
}

/// 引数の日付（なければ今）の時刻値
fn time_arg(vm: &mut Vm, v: Value) -> R<f64> {
    let t = if v == Value::UNDEFINED {
        date::now()
    } else if vm.heap_is_object(v) && vm.obj_kind(v) == ObjKind::Date {
        date::time_of(vm, v)
    } else {
        vm.to_number(v)?
    };
    let t = date::time_clip(t);
    if t.is_nan() {
        return range(vm, "Invalid time value");
    }
    Ok(t)
}

fn bound_format(vm: &mut Vm, _this: Value, args: &[Value]) -> R<Value> {
    let dtf = super::super::data(vm);
    let c = this_cfg(vm, dtf, "Intl.DateTimeFormat format")?;
    let t = time_arg(vm, arg(args, 0))?;
    let s = format_string(&c, t);
    Ok(vm.new_str(&s))
}

fn range_args(vm: &mut Vm, args: &[Value]) -> R<(f64, f64)> {
    if arg(args, 0) == Value::UNDEFINED || arg(args, 1) == Value::UNDEFINED {
        return Err(vm.type_error("startDate and endDate are required"));
    }
    let a = time_arg(vm, arg(args, 0))?;
    let b = time_arg(vm, arg(args, 1))?;
    Ok((a, b))
}

fn tz_name(c: &DtCfg) -> String {
    if c.tz_kind == 1 {
        let o = c.tz_off;
        let a = o.abs();
        return alloc::format!("{}{:02}:{:02}", if o < 0 { '-' } else { '+' }, a / 60, a % 60);
    }
    let i = c.tz_idx as usize;
    if tz::primary(tz::zone_of(i)) == "UTC" { "UTC".to_string() } else { tz::name(i).to_string() }
}

fn resolved_options(vm: &mut Vm, this: Value, _args: &[Value]) -> R<Value> {
    let c = this_cfg(vm, this, "Intl.DateTimeFormat.prototype.resolvedOptions")?;
    let o = vm.new_plain();
    vm.roots.push(o);
    let mut kws: Vec<(&str, &str)> = Vec::new();
    if c.ca_kw == 1 { kws.push(("ca", "gregory")); }
    if c.hc_kw != 0 && c.hc_kw == c.hc && c.time_style | c.hour != 0 {
        kws.push(("hc", ["", "h11", "h12", "h23", "h24"][c.hc_kw as usize]));
    }
    if c.nu_kw == 1 { kws.push(("nu", "latn")); }
    put_s(vm, o, "locale", &locale::resolved_tag(c.loc, &kws));
    put_s(vm, o, "calendar", "gregory");
    put_s(vm, o, "numberingSystem", "latn");
    put_s(vm, o, "timeZone", &tz_name(&c));
    let styled = c.date_style != 0 || c.time_style != 0;
    if c.hc != 0 {
        put_s(vm, o, "hourCycle", ["", "h11", "h12", "h23", "h24"][c.hc as usize]);
        put_b(vm, o, "hour12", c.hc == 1 || c.hc == 2);
    }
    if !styled {
        // 実際のパターンに出る幅で答える
        let toks = parse_pattern(&full_pattern(&c));
        let mut seen = [0usize; 128];
        for t in &toks {
            if let Tok::F(ch, n) = t {
                seen[*ch as usize & 127] = *n;
            }
        }
        let g = |ch: char| seen[ch as usize];
        let names = |n: usize| match n { 5 => "narrow", 4 => "long", _ => "short" };
        if c.weekday != 0 { put_s(vm, o, "weekday", names(g('E'))); }
        if c.era != 0 { put_s(vm, o, "era", names(g('G'))); }
        if c.year != 0 { put_s(vm, o, "year", if g('y') == 2 { "2-digit" } else { "numeric" }); }
        if c.month != 0 {
            let n = g('M');
            put_s(vm, o, "month", match n { 1 => "numeric", 2 => "2-digit", 3 => "short", 4 => "long", _ => "narrow" });
        }
        if c.day != 0 { put_s(vm, o, "day", if g('d') == 2 { "2-digit" } else { "numeric" }); }
        if c.day_period != 0 { put_s(vm, o, "dayPeriod", names(if g('B') == 0 { 3 } else { 3 })); }
        if c.hour != 0 {
            let n = g('h') + g('H') + g('K') + g('k');
            put_s(vm, o, "hour", if n == 2 { "2-digit" } else { "numeric" });
        }
        if c.minute != 0 { put_s(vm, o, "minute", if g('m') == 2 { "2-digit" } else { "numeric" }); }
        if c.second != 0 { put_s(vm, o, "second", if g('s') == 2 { "2-digit" } else { "numeric" }); }
        if c.fsd != 0 { put_n(vm, o, "fractionalSecondDigits", c.fsd as f64); }
        if c.tzn != 0 {
            put_s(vm, o, "timeZoneName", ["", "short", "long", "shortOffset", "longOffset", "shortGeneric", "longGeneric"][c.tzn as usize]);
        }
    } else {
        if c.date_style != 0 { put_s(vm, o, "dateStyle", ["", "full", "long", "medium", "short"][c.date_style as usize]); }
        if c.time_style != 0 { put_s(vm, o, "timeStyle", ["", "full", "long", "medium", "short"][c.time_style as usize]); }
    }
    vm.roots.pop();
    Ok(o)
}

pub fn init(vm: &mut Vm, ns: Value) {
    let (proto, _) = define_class(vm, ns, K_DATETIME, "DateTimeFormat", 0, ctor, true);
    accessor(vm, proto, "format", Some(|vm, t, _| {
        this_cfg(vm, t, "get Intl.DateTimeFormat.prototype.format")?;
        Ok(bound_fn(vm, t, bound_format, 1))
    }), None);
    method(vm, proto, "formatToParts", 1, |vm, t, a| {
        let c = this_cfg(vm, t, "Intl.DateTimeFormat.prototype.formatToParts")?;
        let x = time_arg(vm, arg(a, 0))?;
        let parts = format_parts(&c, x);
        Ok(parts_array(vm, &parts))
    });
    method(vm, proto, "formatRange", 2, |vm, t, a| {
        let c = this_cfg(vm, t, "Intl.DateTimeFormat.prototype.formatRange")?;
        let (x, y) = range_args(vm, a)?;
        let s = parts_text(&range_parts_of(&c, x, y));
        Ok(vm.new_str(&s))
    });
    method(vm, proto, "formatRangeToParts", 2, |vm, t, a| {
        let c = this_cfg(vm, t, "Intl.DateTimeFormat.prototype.formatRangeToParts")?;
        let (x, y) = range_args(vm, a)?;
        let parts = range_parts_of(&c, x, y);
        Ok(parts_array(vm, &parts))
    });
    method(vm, proto, "resolvedOptions", 0, resolved_options);
}

// ---- Date.prototype.toLocale*String から ----

pub fn date_to_locale(vm: &mut Vm, t: f64, locales: Value, options: Value, required: u8, defaults: u8) -> R<Value> {
    if t.is_nan() {
        return Ok(vm.new_str("Invalid Date"));
    }
    let c = if locales == Value::UNDEFINED && options == Value::UNDEFINED {
        default_cfg(defaults)
    } else {
        new_cfg(vm, locales, options, required, defaults)?
    };
    let s = format_string(&c, t);
    Ok(vm.new_str(&s))
}
