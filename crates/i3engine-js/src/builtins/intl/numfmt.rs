//! 10 進数の丸めと Intl.NumberFormat

use super::*;
use crate::builtins::{accessor, bigint};
use alloc::string::{String, ToString};
use alloc::vec::Vec;
use core::cmp::Ordering;

pub const SANCTIONED_UNITS: [&str; 45] = [
    "acre", "bit", "byte", "celsius", "centimeter", "day", "degree", "fahrenheit", "fluid-ounce", "foot", "gallon",
    "gigabit", "gigabyte", "gram", "hectare", "hour", "inch", "kilobit", "kilobyte", "kilogram", "kilometer", "liter",
    "megabit", "megabyte", "meter", "microsecond", "mile", "mile-scandinavian", "milliliter", "millimeter",
    "millisecond", "minute", "month", "nanosecond", "ounce", "percent", "petabyte", "pound", "second", "stone",
    "terabit", "terabyte", "week", "yard", "year",
];

pub const NBSP: char = '\u{a0}';

// ---- 10 進数 ----

/// 0.d1d2… × 10^pt（d は 0〜9 の値で、先頭と末尾に 0 を持たない。0 は d が空で pt = 1）
#[derive(Clone, Debug)]
pub struct Dec {
    pub neg: bool,
    /// 0 有限、1 NaN、2 無限大
    pub kind: u8,
    pub d: Vec<u8>,
    pub pt: i32,
}

impl Dec {
    pub fn zero() -> Dec {
        Dec { neg: false, kind: 0, d: Vec::new(), pt: 1 }
    }
    pub fn is_zero(&self) -> bool {
        self.kind == 0 && self.d.is_empty()
    }
    fn normalize(&mut self) {
        let lead = self.d.iter().take_while(|&&c| c == 0).count();
        if lead > 0 {
            self.d.drain(..lead);
            self.pt -= lead as i32;
        }
        while self.d.last() == Some(&0) {
            self.d.pop();
        }
        if self.d.is_empty() {
            self.pt = 1;
        }
    }
    pub fn from_f64(x: f64) -> Dec {
        if x.is_nan() {
            return Dec { neg: false, kind: 1, d: Vec::new(), pt: 1 };
        }
        let neg = x.is_sign_negative();
        if x.is_infinite() {
            return Dec { neg, kind: 2, d: Vec::new(), pt: 1 };
        }
        let mut s = String::new();
        crate::string::number_to_string(x.abs(), &mut s);
        let mut d = Dec::parse(&s).unwrap_or_else(Dec::zero);
        d.neg = neg;
        d
    }
    /// 符号・数字・小数点・指数だけの文字列
    pub fn parse(s: &str) -> Option<Dec> {
        let b = s.as_bytes();
        let mut i = 0;
        let mut neg = false;
        if i < b.len() && (b[i] == b'+' || b[i] == b'-') {
            neg = b[i] == b'-';
            i += 1;
        }
        let rest = &s[i..];
        if rest == "Infinity" {
            return Some(Dec { neg, kind: 2, d: Vec::new(), pt: 1 });
        }
        let mut digits: Vec<u8> = Vec::new();
        let mut int_len: i32 = 0;
        let mut seen_dot = false;
        let mut any = false;
        while i < b.len() {
            match b[i] {
                c @ b'0'..=b'9' => {
                    digits.push(c - b'0');
                    if !seen_dot {
                        int_len += 1;
                    }
                    any = true;
                }
                b'.' if !seen_dot => seen_dot = true,
                _ => break,
            }
            i += 1;
        }
        if !any {
            return None;
        }
        let mut exp: i32 = 0;
        if i < b.len() && (b[i] == b'e' || b[i] == b'E') {
            i += 1;
            let mut eneg = false;
            if i < b.len() && (b[i] == b'+' || b[i] == b'-') {
                eneg = b[i] == b'-';
                i += 1;
            }
            let st = i;
            while i < b.len() && b[i].is_ascii_digit() {
                exp = exp.saturating_mul(10).saturating_add((b[i] - b'0') as i32);
                i += 1;
            }
            if st == i {
                return None;
            }
            if eneg {
                exp = -exp;
            }
        }
        if i != b.len() {
            return None;
        }
        let mut d = Dec { neg, kind: 0, d: digits, pt: int_len.saturating_add(exp) };
        d.normalize();
        Some(d)
    }
    fn digit_at(&self, i: i32) -> u8 {
        if i >= 0 && (i as usize) < self.d.len() { self.d[i as usize] } else { 0 }
    }
    /// 整数部が 1 のとき、小数がないか
    pub fn is_integer(&self) -> bool {
        self.d.len() as i32 <= self.pt
    }
    pub fn to_f64(&self) -> f64 {
        match self.kind {
            1 => f64::NAN,
            2 => if self.neg { f64::NEG_INFINITY } else { f64::INFINITY },
            _ => {
                let mut s = String::from("0.");
                for &c in &self.d {
                    s.push((b'0' + c) as char);
                }
                s.push_str(&alloc::format!("e{}", self.pt));
                let v: f64 = s.parse().unwrap_or(0.0);
                if self.neg { -v } else { v }
            }
        }
    }

    /// 10^pos の位まで丸める（それより下を落とす）
    pub fn round_at(&mut self, pos: i32, mode: u8, inc: u32) {
        if self.kind != 0 || self.d.is_empty() {
            return;
        }
        let k = self.pt - pos; // 残す桁数
        let len = self.d.len() as i32;
        // 落とす部分の半分との比較（0 は落とすものがない）
        let tail = if k >= len {
            0
        } else if k < 0 {
            -1
        } else {
            let f = self.d[k as usize];
            let rest = self.d[k as usize + 1..].iter().any(|&c| c != 0);
            if f > 5 || (f == 5 && rest) { 1 } else if f == 5 { 2 } else { -1 }
        };
        if inc <= 1 {
            if tail == 0 {
                return;
            }
            let cmp = match tail { 1 => Ordering::Greater, 2 => Ordering::Equal, _ => Ordering::Less };
            let odd = k > 0 && self.d[k as usize - 1] % 2 == 1;
            let up = decide_up(mode, self.neg, false, cmp, odd);
            if k < 0 {
                if up {
                    self.d = alloc::vec![1];
                    self.pt = pos + 1;
                } else {
                    self.d.clear();
                    self.pt = 1;
                }
                return;
            }
            self.d.truncate(k as usize);
            if up {
                let mut i = self.d.len();
                loop {
                    if i == 0 {
                        self.d.insert(0, 1);
                        self.pt += 1;
                        break;
                    }
                    i -= 1;
                    if self.d[i] == 9 {
                        self.d[i] = 0;
                    } else {
                        self.d[i] += 1;
                        break;
                    }
                }
            }
            self.normalize();
            return;
        }
        // 増分つき（残す部分が u128 に収まるときだけ）
        if k > 36 {
            return;
        }
        let mut n: u128 = 0;
        for i in 0..k.max(0) {
            n = n * 10 + self.digit_at(i) as u128;
        }
        let (q, r) = (n / inc as u128, (n % inc as u128) as u32);
        let half_cmp = if inc % 2 == 0 {
            let h = inc / 2;
            if r < h { Ordering::Less } else if r == h { if tail == 0 { Ordering::Equal } else { Ordering::Greater } } else { Ordering::Greater }
        } else {
            let h = (inc - 1) / 2;
            if r < h {
                Ordering::Less
            } else if r == h {
                match tail { 0 | -1 => Ordering::Less, 2 => Ordering::Equal, _ => Ordering::Greater }
            } else {
                Ordering::Greater
            }
        };
        let exact = r == 0 && tail == 0;
        let up = decide_up(mode, self.neg, exact, half_cmp, q % 2 == 1);
        let res = (q + up as u128) * inc as u128;
        self.d = res.to_string().bytes().map(|c| c - b'0').collect();
        self.pt = self.d.len() as i32 + pos;
        self.normalize();
    }

    /// 10 のべき乗をかける
    pub fn shift(&mut self, e: i32) {
        if !self.d.is_empty() {
            self.pt += e;
        }
    }

    /// 整数部の桁（pt が 0 以下なら "0"）と、小数部の桁
    fn split(&self) -> (Vec<u8>, Vec<u8>) {
        let mut int = Vec::new();
        let mut frac = Vec::new();
        if self.pt > 0 {
            for i in 0..self.pt {
                int.push(self.digit_at(i));
            }
        } else {
            int.push(0);
        }
        let start = self.pt.max(0);
        for i in start..self.d.len() as i32 {
            let lead = if i == start && self.pt < 0 { (-self.pt) as usize } else { 0 };
            for _ in 0..lead {
                frac.push(0);
            }
            frac.push(self.d[i as usize]);
        }
        if self.pt < 0 && self.d.is_empty() {
            frac.clear();
        }
        (int, frac)
    }
}

fn decide_up(mode: u8, neg: bool, exact: bool, cmp: Ordering, odd: bool) -> bool {
    if exact {
        return false;
    }
    match mode {
        0 => !neg,
        1 => neg,
        2 => true,
        3 => false,
        4 => cmp == Ordering::Greater || (cmp == Ordering::Equal && !neg),
        5 => cmp == Ordering::Greater || (cmp == Ordering::Equal && neg),
        6 => cmp != Ordering::Less,
        7 => cmp == Ordering::Greater,
        _ => cmp == Ordering::Greater || (cmp == Ordering::Equal && odd),
    }
}

// ---- 桁の設定 ----

pub const MODES: [&str; 9] = ["ceil", "floor", "expand", "trunc", "halfCeil", "halfFloor", "halfExpand", "halfTrunc", "halfEven"];

#[repr(C, packed)]
#[derive(Clone, Copy)]
pub struct Digits {
    pub min_int: u8,
    pub min_fd: u8,
    pub max_fd: u8,
    pub min_sd: u8,
    pub max_sd: u8,
    /// 0 fractionDigits、1 significantDigits、2 morePrecision、3 lessPrecision
    pub rtype: u8,
    pub inc: u16,
    pub mode: u8,
    /// 0 auto、1 morePrecision、2 lessPrecision
    pub prio: u8,
    /// 0 auto、1 stripIfInteger
    pub tzd: u8,
}

impl Digits {
    pub fn default_for(min_fd: u8, max_fd: u8) -> Digits {
        Digits { min_int: 1, min_fd, max_fd, min_sd: 1, max_sd: 21, rtype: 0, inc: 1, mode: 6, prio: 0, tzd: 0 }
    }
}

/// SetNumberFormatDigitOptions
pub fn read_digits(vm: &mut Vm, opts: Value, mnfd_def: u8, mxfd_def: u8, compact: bool) -> R<Digits> {
    let mut d = Digits::default_for(mnfd_def, mxfd_def);
    let mnid = num_opt(vm, opts, "minimumIntegerDigits", 1.0, 21.0)?;
    d.min_int = mnid.unwrap_or(1.0) as u8;
    let mnfd = get_opt(vm, opts, "minimumFractionDigits")?;
    let mxfd = get_opt(vm, opts, "maximumFractionDigits")?;
    let mnsd = get_opt(vm, opts, "minimumSignificantDigits")?;
    let mxsd = get_opt(vm, opts, "maximumSignificantDigits")?;
    let inc = get_opt(vm, opts, "roundingIncrement")?;
    let inc = default_number(vm, inc, "roundingIncrement", 1.0, 5000.0)?.unwrap_or(1.0) as u16;
    if ![1, 2, 5, 10, 20, 25, 50, 100, 200, 250, 500, 1000, 2000, 2500, 5000].contains(&inc) {
        return range(vm, "roundingIncrement value is out of range.");
    }
    d.inc = inc;
    if let Some(i) = enum_opt(vm, opts, "roundingMode", &MODES)? {
        d.mode = i as u8;
    }
    if let Some(i) = enum_opt(vm, opts, "roundingPriority", &["auto", "morePrecision", "lessPrecision"])? {
        d.prio = i as u8;
    }
    if let Some(i) = enum_opt(vm, opts, "trailingZeroDisplay", &["auto", "stripIfInteger"])? {
        d.tzd = i as u8;
    }
    let has_sd = mnsd != Value::UNDEFINED || mxsd != Value::UNDEFINED;
    let has_fd = mnfd != Value::UNDEFINED || mxfd != Value::UNDEFINED;
    let mut need_sd = true;
    let mut need_fd = true;
    if d.prio == 0 {
        need_sd = has_sd;
        if need_sd || (!has_fd && compact) {
            need_fd = false;
        }
    }
    if need_sd {
        if has_sd {
            let a = default_number(vm, mnsd, "minimumSignificantDigits", 1.0, 21.0)?.unwrap_or(1.0);
            let b = default_number(vm, mxsd, "maximumSignificantDigits", a, 21.0)?.unwrap_or(21.0);
            d.min_sd = a as u8;
            d.max_sd = b as u8;
        } else {
            d.min_sd = 1;
            d.max_sd = 21;
        }
    }
    if need_fd {
        if has_fd {
            let a = default_number(vm, mnfd, "minimumFractionDigits", 0.0, 100.0)?;
            let b = default_number(vm, mxfd, "maximumFractionDigits", 0.0, 100.0)?;
            match (a, b) {
                (None, Some(b)) => {
                    d.max_fd = b as u8;
                    d.min_fd = mnfd_def.min(d.max_fd);
                }
                (Some(a), None) => {
                    d.min_fd = a as u8;
                    d.max_fd = mxfd_def.max(d.min_fd);
                }
                (Some(a), Some(b)) => {
                    if a > b {
                        return range(vm, "maximumFractionDigits value is out of range.");
                    }
                    d.min_fd = a as u8;
                    d.max_fd = b as u8;
                }
                _ => {}
            }
        } else {
            d.min_fd = mnfd_def;
            d.max_fd = mxfd_def;
        }
    }
    if !need_sd && !need_fd {
        d.min_fd = 0;
        d.max_fd = 0;
        d.min_sd = 1;
        d.max_sd = 2;
        d.rtype = 2;
    } else if d.prio == 1 {
        d.rtype = 2;
    } else if d.prio == 2 {
        d.rtype = 3;
    } else if has_sd {
        d.rtype = 1;
    } else {
        d.rtype = 0;
    }
    if d.inc != 1 {
        if d.rtype != 0 {
            return Err(vm.type_error("roundingIncrement requires fraction digits rounding"));
        }
        if d.max_fd != d.min_fd {
            return range(vm, "maximumFractionDigits value is out of range.");
        }
    }
    Ok(d)
}

/// 丸めた数と、少なくとも出す小数の桁数
pub fn round_digits(c: &Digits, x: &Dec) -> (Dec, usize) {
    let (min_fd, max_fd, min_sd, max_sd, rtype, inc, mode) =
        (c.min_fd as i32, c.max_fd as i32, c.min_sd as i32, c.max_sd as i32, c.rtype, c.inc as u32, c.mode);
    if x.kind != 0 {
        return (x.clone(), 0);
    }
    let by_sig = |x: &Dec| -> (Dec, i32, usize) {
        let mut r = x.clone();
        r.round_at(r.pt - max_sd, mode, 1);
        let e = if r.d.is_empty() { 0 } else { r.pt - 1 };
        let mag = e - max_sd + 1;
        let pt = if r.d.is_empty() { 1 } else { r.pt };
        (r, mag, (min_sd - pt).max(0) as usize)
    };
    let by_frac = |x: &Dec| -> (Dec, i32, usize) {
        let mut r = x.clone();
        r.round_at(-max_fd, mode, inc);
        (r, -max_fd, min_fd as usize)
    };
    let (r, _, mf) = match rtype {
        1 => by_sig(x),
        0 => by_frac(x),
        _ => {
            let s = by_sig(x);
            let f = by_frac(x);
            let pick_s = if rtype == 2 { s.1 <= f.1 } else { s.1 > f.1 };
            if pick_s { s } else { f }
        }
    };
    (r, mf)
}

// ---- 設定 ----

#[repr(C, packed)]
#[derive(Clone, Copy)]
pub struct NfCfg {
    pub loc: u8,
    /// 0 decimal、1 percent、2 currency、3 unit
    pub style: u8,
    pub cur: [u8; 3],
    /// 0 symbol、1 narrowSymbol、2 code、3 name
    pub cur_display: u8,
    /// 0 standard、1 accounting
    pub cur_sign: u8,
    pub unit: u8,
    pub unit_den: u8,
    /// 0 short、1 narrow、2 long
    pub unit_display: u8,
    /// 0 standard、1 scientific、2 engineering、3 compact
    pub notation: u8,
    /// 0 short、1 long
    pub compact_display: u8,
    /// 0 auto、1 never、2 always、3 exceptZero、4 negative
    pub sign: u8,
    /// 0 しない、1 min2、2 auto、3 always
    pub grouping: u8,
    pub digits: Digits,
    /// 要求にあった -u-nu-
    pub nu_kw: u8,
}

fn cur_code(c: &NfCfg) -> String {
    let b = c.cur;
    String::from_utf8_lossy(&b).to_string()
}

pub fn new_cfg(vm: &mut Vm, locales: Value, options: Value) -> R<NfCfg> {
    let opts = coerce_options(vm, options)?;
    vm.roots.push(opts);
    let r = read_cfg(vm, locales, opts);
    vm.roots.pop();
    r
}

fn read_cfg(vm: &mut Vm, locales: Value, opts: Value) -> R<NfCfg> {
    let (loc, kw) = resolve(vm, locales, opts)?;
    let mut nu_kw = 0;
    if let Some(nu) = str_opt(vm, opts, "numberingSystem")? {
        let ok = !nu.is_empty() && nu.split('-').all(|p| (3..=8).contains(&p.len()) && p.bytes().all(|b| b.is_ascii_alphanumeric()));
        if !ok {
            return range(vm, "Invalid numberingSystem");
        }
    }
    if kw.iter().any(|(k, v)| k == "nu" && v == "latn") {
        nu_kw = 1;
    }
    let style = enum_opt(vm, opts, "style", &["decimal", "percent", "currency", "unit"])?.unwrap_or(0) as u8;
    let cur_in = str_opt(vm, opts, "currency")?;
    let mut cur = [0u8; 3];
    if let Some(c) = &cur_in {
        if c.len() != 3 || !c.bytes().all(|b| b.is_ascii_alphabetic()) {
            return range(vm, "Invalid currency code");
        }
        cur.copy_from_slice(c.to_ascii_uppercase().as_bytes());
    }
    let cur_display = enum_opt(vm, opts, "currencyDisplay", &["symbol", "narrowSymbol", "code", "name"])?.unwrap_or(0) as u8;
    let cur_sign = enum_opt(vm, opts, "currencySign", &["standard", "accounting"])?.unwrap_or(0) as u8;
    let unit_in = str_opt(vm, opts, "unit")?;
    let (mut unit, mut unit_den) = (255u8, 255u8);
    if let Some(u) = &unit_in {
        let find = |s: &str| SANCTIONED_UNITS.iter().position(|x| *x == s).and_then(|_| data::UNITS.iter().position(|x| x.id == s));
        let (a, b) = match u.split_once("-per-") {
            Some((a, b)) => (find(a), Some(find(b))),
            None => (find(u), None),
        };
        match (a, b) {
            (Some(a), None) => unit = a as u8,
            (Some(a), Some(Some(b))) => {
                unit = a as u8;
                unit_den = b as u8;
            }
            _ => return range(vm, &alloc::format!("Invalid unit argument for Intl.NumberFormat() '{}'", u)),
        }
    }
    let unit_display = enum_opt(vm, opts, "unitDisplay", &["short", "narrow", "long"])?.unwrap_or(0) as u8;
    if style == 2 && cur_in.is_none() {
        return Err(vm.type_error("Currency code is required with currency style."));
    }
    if style == 3 && unit_in.is_none() {
        return Err(vm.type_error("Unit is required with unit style."));
    }
    let notation = enum_opt(vm, opts, "notation", &["standard", "scientific", "engineering", "compact"])?.unwrap_or(0) as u8;
    let (mnfd, mxfd) = if style == 2 {
        let d = data::currency_digits(&String::from_utf8_lossy(&cur));
        (d, d)
    } else if style == 1 {
        (0, 0)
    } else {
        (0, 3)
    };
    let digits = read_digits(vm, opts, mnfd, mxfd, notation == 3)?;
    let compact_display = enum_opt(vm, opts, "compactDisplay", &["short", "long"])?.unwrap_or(0) as u8;
    let default_grouping = if notation == 3 { 1 } else { 2 };
    let gv = get_opt(vm, opts, "useGrouping")?;
    let grouping = if gv == Value::UNDEFINED {
        default_grouping
    } else if gv == Value::TRUE {
        3
    } else if gv == Value::FALSE || gv == Value::NULL || (gv.is_smi() && gv.as_smi() == 0) {
        0
    } else if vm.is_string(gv) {
        let s = vm.to_rust(gv);
        match s.as_str() {
            "min2" => 1,
            "auto" => 2,
            "always" => 3,
            "true" | "false" => default_grouping,
            _ => return range(vm, "Value out of range for Intl.NumberFormat options property useGrouping"),
        }
    } else if vm.to_boolean(gv) {
        3
    } else {
        0
    };
    let sign = enum_opt(vm, opts, "signDisplay", &["auto", "never", "always", "exceptZero", "negative"])?.unwrap_or(0) as u8;
    Ok(NfCfg {
        loc,
        style,
        cur,
        cur_display,
        cur_sign,
        unit,
        unit_den,
        unit_display,
        notation,
        compact_display,
        sign,
        grouping,
        digits,
        nu_kw,
    })
}

/// 引数なしの既定の設定
pub fn default_cfg() -> NfCfg {
    NfCfg {
        loc: default_loc(),
        style: 0,
        cur: [0; 3],
        cur_display: 0,
        cur_sign: 0,
        unit: 255,
        unit_den: 255,
        unit_display: 0,
        notation: 0,
        compact_display: 0,
        sign: 0,
        grouping: 2,
        digits: Digits::default_for(0, 3),
        nu_kw: 0,
    }
}

// ---- 書式 ----

const EN_COMPACT: [(i32, &str, &str); 5] =
    [(0, "", ""), (3, "K", "thousand"), (6, "M", "million"), (9, "B", "billion"), (12, "T", "trillion")];
const GB_COMPACT: [(i32, &str, &str); 5] =
    [(0, "", ""), (3, "k", "thousand"), (6, "m", "million"), (9, "bn", "billion"), (12, "tn", "trillion")];
const JA_COMPACT: [(i32, &str, &str); 5] = [(0, "", ""), (4, "万", "万"), (8, "億", "億"), (12, "兆", "兆"), (16, "京", "京")];

fn group_number(int: &[u8], grouping: u8, parts: &mut Vec<Part>) {
    let n = int.len();
    let group = match grouping {
        0 => false,
        1 => n >= 5,
        _ => n >= 4,
    };
    let mut cur = String::new();
    for (i, &c) in int.iter().enumerate() {
        if group && i > 0 && (n - i) % 3 == 0 {
            parts.push(Part::new("integer", core::mem::take(&mut cur)));
            parts.push(Part::new("group", ","));
        }
        cur.push((b'0' + c) as char);
    }
    parts.push(Part::new("integer", cur));
}

/// 数の部分（符号と単位などを除く）の Part と、小数があるか
fn number_parts(c: &NfCfg, x: &Dec) -> (Vec<Part>, bool) {
    let mut parts = Vec::new();
    let mut x = x.clone();
    if c.style == 1 {
        x.shift(2);
    }
    let digits = c.digits;
    let mut suffix: Vec<Part> = Vec::new();
    let (r, mf) = match c.notation {
        3 => {
            let steps: &[(i32, &str, &str)] = if is_ja(c.loc) { &JA_COMPACT } else if is_gb(c.loc) { &GB_COMPACT } else { &EN_COMPACT };
            let width = if is_ja(c.loc) { 4 } else { 3 };
            let mut idx = 0;
            if !x.is_zero() {
                for (i, s) in steps.iter().enumerate() {
                    if x.pt - 1 >= s.0 {
                        idx = i;
                    }
                }
            }
            loop {
                let mut m = x.clone();
                m.shift(-steps[idx].0);
                let (r, mf) = round_digits(&digits, &m);
                if idx + 1 < steps.len() && !r.d.is_empty() && r.pt > width {
                    idx += 1;
                    continue;
                }
                if idx > 0 {
                    let (short, long) = (steps[idx].1, steps[idx].2);
                    if c.compact_display == 1 && !is_ja(c.loc) {
                        suffix.push(Part::new("literal", " "));
                        suffix.push(Part::new("compact", long));
                    } else {
                        suffix.push(Part::new("compact", short));
                    }
                }
                break (r, mf);
            }
        }
        1 | 2 => {
            let mut e = if x.is_zero() { 0 } else { x.pt - 1 };
            if c.notation == 2 {
                e = e.div_euclid(3) * 3;
            }
            loop {
                let mut m = x.clone();
                m.shift(-e);
                let (r, mf) = round_digits(&digits, &m);
                let limit = if c.notation == 2 { 3 } else { 1 };
                if !r.d.is_empty() && r.pt > limit {
                    e += if c.notation == 2 { 3 } else { 1 };
                    continue;
                }
                suffix.push(Part::new("exponentSeparator", "E"));
                if e < 0 {
                    suffix.push(Part::new("exponentMinusSign", "-"));
                }
                suffix.push(Part::new("exponentInteger", e.abs().to_string()));
                break (r, mf);
            }
        }
        _ => round_digits(&digits, &x),
    };
    let (mut int, mut frac) = r.split();
    while int.len() < digits.min_int as usize {
        int.insert(0, 0);
    }
    while frac.len() < mf {
        frac.push(0);
    }
    if digits.tzd == 1 && frac.iter().all(|&d| d == 0) {
        frac.clear();
    }
    group_number(&int, c.grouping, &mut parts);
    let has_frac = !frac.is_empty();
    if has_frac {
        parts.push(Part::new("decimal", "."));
        parts.push(Part::new("fraction", frac.iter().map(|&d| (b'0' + d) as char).collect::<String>()));
    }
    // 丸めたあとの値が 0 かを呼び出し側に伝えるため、先頭の桁で判断させる（Part には持たない）
    parts.extend(suffix);
    (parts, has_frac)
}

fn is_negative_after_rounding_zero(c: &NfCfg, x: &Dec) -> bool {
    // 丸めた結果が 0 になるか
    if x.kind != 0 {
        return false;
    }
    if x.is_zero() {
        return true;
    }
    let mut y = x.clone();
    if c.style == 1 {
        y.shift(2);
    }
    if c.notation != 0 {
        return false;
    }
    let (r, _) = round_digits(&c.digits, &y);
    r.is_zero()
}

fn sign_text(c: &NfCfg, x: &Dec, zero: bool) -> Option<(&'static str, &'static str)> {
    let neg = x.neg && x.kind != 1;
    match c.sign {
        1 => None,
        2 => Some(if neg { ("minusSign", "-") } else { ("plusSign", "+") }),
        3 => {
            if zero || x.kind == 1 {
                None
            } else if neg {
                Some(("minusSign", "-"))
            } else {
                Some(("plusSign", "+"))
            }
        }
        4 => {
            if neg && !zero {
                Some(("minusSign", "-"))
            } else {
                None
            }
        }
        _ => {
            if neg { Some(("minusSign", "-")) } else { None }
        }
    }
}

/// 数 x の Part
pub fn format_parts(c: &NfCfg, x: &Dec) -> Vec<Part> {
    let zero = is_negative_after_rounding_zero(c, x);
    let sign = sign_text(c, x, zero);
    let (mut num, has_frac) = if x.kind == 1 {
        (alloc::vec![Part::new("nan", "NaN")], false)
    } else if x.kind == 2 {
        (alloc::vec![Part::new("infinity", "∞")], false)
    } else {
        number_parts(c, x)
    };
    let one = x.kind == 0 && !has_frac && num.len() == 1 && num[0].val == "1";
    let mut out: Vec<Part> = Vec::new();
    let accounting_neg = c.style == 2 && c.cur_sign == 1 && matches!(sign, Some(("minusSign", _)));
    let push_sign = |out: &mut Vec<Part>| {
        if let Some((t, v)) = sign {
            if !accounting_neg {
                out.push(Part::new(t, v));
            }
        }
    };
    match c.style {
        0 => {
            push_sign(&mut out);
            out.append(&mut num);
        }
        1 => {
            push_sign(&mut out);
            out.append(&mut num);
            out.push(Part::new("percentSign", "%"));
        }
        2 => {
            let code = cur_code(c);
            let cur = data::currency(&code);
            if c.cur_display == 3 {
                push_sign(&mut out);
                out.append(&mut num);
                if !is_ja(c.loc) {
                    out.push(Part::new("literal", " "));
                }
                let name = match cur {
                    Some(cu) => {
                        if is_ja(c.loc) {
                            cu.ja_name
                        } else if one {
                            cu.en_one
                        } else {
                            cu.en_other
                        }
                    }
                    None => code.as_str(),
                };
                out.push(Part::new("currency", name));
            } else {
                let sym: &str = match (cur, c.cur_display) {
                    (_, 2) | (None, _) => code.as_str(),
                    (Some(cu), 1) => cu.narrow,
                    (Some(cu), _) => {
                        if is_ja(c.loc) {
                            cu.ja
                        } else if is_gb(c.loc) {
                            cu.gb
                        } else {
                            cu.us
                        }
                    }
                };
                if accounting_neg {
                    out.push(Part::new("literal", "("));
                } else {
                    push_sign(&mut out);
                }
                out.push(Part::new("currency", sym));
                if sym.chars().last().is_some_and(|ch| ch.is_alphabetic()) {
                    out.push(Part::new("literal", NBSP.to_string()));
                }
                out.append(&mut num);
                if accounting_neg {
                    out.push(Part::new("literal", ")"));
                }
            }
        }
        _ => {
            let pat = unit_pattern(c, one);
            let (pre, post) = pat.split_once("{0}").unwrap_or(("", ""));
            let mut body = Vec::new();
            push_sign(&mut body);
            body.append(&mut num);
            push_unit_text(&mut out, pre);
            out.append(&mut body);
            push_unit_text(&mut out, post);
        }
    }
    out
}

fn push_unit_text(out: &mut Vec<Part>, s: &str) {
    if s.is_empty() {
        return;
    }
    let trimmed = s.trim_matches(' ');
    let lead = &s[..s.len() - s.trim_start_matches(' ').len()];
    let trail = &s[s.trim_end_matches(' ').len()..];
    if !lead.is_empty() && !trimmed.is_empty() {
        out.push(Part::new("literal", lead));
    }
    if trimmed.is_empty() {
        out.push(Part::new("literal", s));
        return;
    }
    out.push(Part::new("unit", trimmed));
    if !trail.is_empty() {
        out.push(Part::new("literal", trail));
    }
}

fn unit_pattern(c: &NfCfg, one: bool) -> String {
    let Some(u) = data::UNITS.get(c.unit as usize) else { return "{0}".to_string() };
    let disp = c.unit_display as usize;
    let ja = is_ja(c.loc);
    let base = |u: &data::Unit, disp: usize| -> String {
        if ja {
            u.ja[disp].to_string()
        } else {
            match disp {
                0 => u.en[if one { 0 } else { 1 }].to_string(),
                1 => u.en[2].to_string(),
                _ => u.en[if one { 3 } else { 4 }].to_string(),
            }
        }
    };
    if c.unit_den == 255 {
        return base(u, disp);
    }
    let den = &data::UNITS[c.unit_den as usize];
    if let Some(p) = data::PER_UNITS.iter().find(|p| p.0 == u.id && p.1 == den.id) {
        return if ja {
            p.3[disp].to_string()
        } else if disp == 2 {
            p.2[2 + !one as usize].to_string()
        } else {
            p.2[disp].to_string()
        };
    }
    if disp == 2 && !ja {
        return alloc::format!("{} per {}", base(u, 2), den.en[3].replace("{0} ", ""));
    }
    let d = data::per_short(den.id);
    let d = if d.is_empty() {
        let p = if ja { den.ja[0] } else { den.en[0] };
        p.replace("{0}", "").trim().to_string()
    } else {
        d.to_string()
    };
    alloc::format!("{}/{}", base(u, disp.min(1)), d)
}

pub fn format_string(c: &NfCfg, x: &Dec) -> String {
    parts_text(&format_parts(c, x))
}

// ---- 値の変換 ----

/// ToIntlMathematicalValue
pub fn to_dec(vm: &mut Vm, v: Value) -> R<Dec> {
    if v.is_smi() {
        return Ok(Dec::from_f64(v.as_smi() as f64));
    }
    let p = vm.to_primitive(v, crate::convert::Hint::Number)?;
    if vm.heap.kind(p) == Kind::BigInt && p.is_ref() {
        let s = bigint::to_string(vm, p, 10);
        let t = vm.to_rust(s);
        return Ok(Dec::parse(&t).unwrap_or_else(Dec::zero));
    }
    if vm.is_string(p) {
        let t = vm.to_rust(p);
        let t = t.trim_matches(|c: char| c.is_whitespace() || c == '\u{feff}');
        if t.is_empty() {
            return Ok(Dec::zero());
        }
        if let Some(d) = Dec::parse(t) {
            return Ok(d);
        }
        let n = vm.to_number(p)?;
        return Ok(Dec::from_f64(n));
    }
    let n = vm.to_number(p)?;
    Ok(Dec::from_f64(n))
}

// ---- クラス ----

fn this_cfg(vm: &mut Vm, this: Value, what: &str) -> R<NfCfg> {
    let d = this_intl(vm, this, K_NUMBER, what)?;
    Ok(pod_read(&d))
}

fn ctor(vm: &mut Vm, _this: Value, args: &[Value]) -> R<Value> {
    let nt = new_target(vm, true, "NumberFormat")?;
    let proto = proto_for(vm, nt, K_NUMBER)?;
    vm.roots.push(proto);
    let cfg = new_cfg(vm, arg(args, 0), arg(args, 1));
    vm.roots.pop();
    let cfg = cfg?;
    Ok(new_intl(vm, K_NUMBER, proto, &pod_bytes(&cfg), Value::UNDEFINED))
}

fn bound_format(vm: &mut Vm, _this: Value, args: &[Value]) -> R<Value> {
    let nf = super::super::data(vm);
    let cfg = this_cfg(vm, nf, "Intl.NumberFormat format")?;
    let x = to_dec(vm, arg(args, 0))?;
    let s = format_string(&cfg, &x);
    Ok(vm.new_str(&s))
}

fn format_to_parts(vm: &mut Vm, this: Value, args: &[Value]) -> R<Value> {
    let cfg = this_cfg(vm, this, "Intl.NumberFormat.prototype.formatToParts")?;
    let x = to_dec(vm, arg(args, 0))?;
    let parts = format_parts(&cfg, &x);
    Ok(parts_array(vm, &parts))
}

fn range_parts(vm: &mut Vm, this: Value, args: &[Value], what: &str) -> R<Vec<Part>> {
    let cfg = this_cfg(vm, this, what)?;
    if arg(args, 0) == Value::UNDEFINED || arg(args, 1) == Value::UNDEFINED {
        return Err(vm.type_error("start and end are required"));
    }
    let a = to_dec(vm, arg(args, 0))?;
    let b = to_dec(vm, arg(args, 1))?;
    if a.kind == 1 || b.kind == 1 {
        return range(vm, "Invalid number: NaN");
    }
    let mut pa = format_parts(&cfg, &a);
    let mut pb = format_parts(&cfg, &b);
    let mut out: Vec<Part> = Vec::new();
    if parts_text(&pa) == parts_text(&pb) {
        out.push(Part::tagged("approximatelySign", "~", "source", "shared"));
        for mut p in pa {
            p.tag = Some(("source", "shared"));
            out.push(p);
        }
        return Ok(out);
    }
    // 先頭と末尾の同じ単位・通貨は 1 つにまとめる（単位は後ろだけ）
    let mut shared_tail: Vec<Part> = Vec::new();
    if cfg.style == 3 || cfg.notation == 3 {
        while let (Some(x), Some(y)) = (pa.last(), pb.last()) {
            if x.ty == y.ty && x.val == y.val && matches!(x.ty, "unit" | "literal" | "compact") {
                shared_tail.insert(0, pa.pop().unwrap());
                pb.pop();
            } else {
                break;
            }
        }
    }
    let spaced = cfg.style != 0 && shared_tail.is_empty() || cfg.style == 1;
    for mut p in pa {
        p.tag = Some(("source", "startRange"));
        out.push(p);
    }
    out.push(Part::tagged("literal", if spaced { " – " } else { "–" }, "source", "shared"));
    for mut p in pb {
        p.tag = Some(("source", "endRange"));
        out.push(p);
    }
    for mut p in shared_tail {
        p.tag = Some(("source", "shared"));
        out.push(p);
    }
    Ok(out)
}

fn resolved_options(vm: &mut Vm, this: Value, _args: &[Value]) -> R<Value> {
    let c = this_cfg(vm, this, "Intl.NumberFormat.prototype.resolvedOptions")?;
    let o = vm.new_plain();
    vm.roots.push(o);
    let nu = if c.nu_kw == 1 { alloc::vec![("nu", "latn")] } else { Vec::new() };
    put_s(vm, o, "locale", &locale::resolved_tag(c.loc, &nu));
    put_s(vm, o, "numberingSystem", "latn");
    put_s(vm, o, "style", ["decimal", "percent", "currency", "unit"][c.style as usize]);
    if c.style == 2 {
        put_s(vm, o, "currency", &cur_code(&c));
        put_s(vm, o, "currencyDisplay", ["symbol", "narrowSymbol", "code", "name"][c.cur_display as usize]);
        put_s(vm, o, "currencySign", ["standard", "accounting"][c.cur_sign as usize]);
    }
    if c.style == 3 {
        let mut u = data::UNITS[c.unit as usize].id.to_string();
        if c.unit_den != 255 {
            u.push_str("-per-");
            u.push_str(data::UNITS[c.unit_den as usize].id);
        }
        put_s(vm, o, "unit", &u);
        put_s(vm, o, "unitDisplay", ["short", "narrow", "long"][c.unit_display as usize]);
    }
    put_digits(vm, o, &c.digits);
    let g = c.grouping;
    if g == 0 {
        put_b(vm, o, "useGrouping", false);
    } else {
        put_s(vm, o, "useGrouping", ["", "min2", "auto", "always"][g as usize]);
    }
    put_s(vm, o, "notation", ["standard", "scientific", "engineering", "compact"][c.notation as usize]);
    if c.notation == 3 {
        put_s(vm, o, "compactDisplay", ["short", "long"][c.compact_display as usize]);
    }
    put_s(vm, o, "signDisplay", ["auto", "never", "always", "exceptZero", "negative"][c.sign as usize]);
    put_rounding(vm, o, &c.digits);
    vm.roots.pop();
    Ok(o)
}

/// 桁数の resolvedOptions（minimumIntegerDigits 〜 maximumSignificantDigits）
pub fn put_digits(vm: &mut Vm, o: Value, d: &Digits) {
    put_n(vm, o, "minimumIntegerDigits", d.min_int as f64);
    if d.rtype != 1 {
        put_n(vm, o, "minimumFractionDigits", d.min_fd as f64);
        put_n(vm, o, "maximumFractionDigits", d.max_fd as f64);
    }
    if d.rtype != 0 {
        put_n(vm, o, "minimumSignificantDigits", d.min_sd as f64);
        put_n(vm, o, "maximumSignificantDigits", d.max_sd as f64);
    }
}

/// roundingIncrement 〜 trailingZeroDisplay
pub fn put_rounding(vm: &mut Vm, o: Value, d: &Digits) {
    put_n(vm, o, "roundingIncrement", d.inc as f64);
    put_s(vm, o, "roundingMode", MODES[d.mode as usize]);
    put_s(vm, o, "roundingPriority", ["auto", "morePrecision", "lessPrecision"][d.prio as usize]);
    put_s(vm, o, "trailingZeroDisplay", ["auto", "stripIfInteger"][d.tzd as usize]);
}

pub fn init(vm: &mut Vm, ns: Value) {
    let (proto, _) = define_class(vm, ns, K_NUMBER, "NumberFormat", 0, ctor, true);
    accessor(vm, proto, "format", Some(|vm, t, _| {
        this_cfg(vm, t, "get Intl.NumberFormat.prototype.format")?;
        Ok(bound_fn(vm, t, bound_format, 1))
    }), None);
    method(vm, proto, "formatToParts", 1, format_to_parts);
    method(vm, proto, "formatRange", 2, |vm, t, a| {
        let p = range_parts(vm, t, a, "Intl.NumberFormat.prototype.formatRange")?;
        Ok(vm.new_str(&parts_text(&p)))
    });
    method(vm, proto, "formatRangeToParts", 2, |vm, t, a| {
        let p = range_parts(vm, t, a, "Intl.NumberFormat.prototype.formatRangeToParts")?;
        Ok(parts_array(vm, &p))
    });
    method(vm, proto, "resolvedOptions", 0, resolved_options);
}

// ---- toLocaleString から ----

/// Number / BigInt の toLocaleString
pub fn to_locale_string(vm: &mut Vm, x: Dec, locales: Value, options: Value) -> R<Value> {
    let cfg = if locales == Value::UNDEFINED && options == Value::UNDEFINED { default_cfg() } else { new_cfg(vm, locales, options)? };
    let s = format_string(&cfg, &x);
    Ok(vm.new_str(&s))
}
