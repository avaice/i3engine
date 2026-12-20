//! Intl.Collator（UCA を単純にした照合。基本ラテン・ギリシャ・キリル・かな・漢字の並び）

use super::*;
use crate::builtins::{accessor, case, normalize};
use alloc::vec::Vec;

#[repr(C, packed)]
#[derive(Clone, Copy)]
pub struct CoCfg {
    pub loc: u8,
    /// 0 sort、1 search
    pub usage: u8,
    /// 0 base、1 accent、2 case、3 variant
    pub sens: u8,
    pub ignore_punct: u8,
    pub numeric: u8,
    /// 0 false、1 upper、2 lower
    pub case_first: u8,
    /// 要求にあった -u-kn / -u-kf を使ったか
    pub kn_kw: u8,
    pub kf_kw: u8,
}

pub fn default_cfg() -> CoCfg {
    CoCfg { loc: default_loc(), usage: 0, sens: 3, ignore_punct: 0, numeric: 0, case_first: 0, kn_kw: 0, kf_kw: 0 }
}

pub fn new_cfg(vm: &mut Vm, locales: Value, options: Value) -> R<CoCfg> {
    let opts = coerce_options(vm, options)?;
    vm.roots.push(opts);
    let r = read_cfg(vm, locales, opts);
    vm.roots.pop();
    r
}

fn read_cfg(vm: &mut Vm, locales: Value, opts: Value) -> R<CoCfg> {
    let usage = enum_opt(vm, opts, "usage", &["sort", "search"])?.unwrap_or(0) as u8;
    let (loc, kw) = resolve(vm, locales, opts)?;
    if let Some(co) = str_opt(vm, opts, "collation")? {
        let ok = !co.is_empty() && co.split('-').all(|p| (3..=8).contains(&p.len()) && p.bytes().all(|b| b.is_ascii_alphanumeric()));
        if !ok {
            return range(vm, &alloc::format!("Invalid collation : {}", co));
        }
    }
    let kn_opt = bool_opt(vm, opts, "numeric")?;
    let kf_opt = enum_opt(vm, opts, "caseFirst", &["upper", "lower", "false"])?;
    let sens = enum_opt(vm, opts, "sensitivity", &["base", "accent", "case", "variant"])?.unwrap_or(3) as u8;
    let ignore = bool_opt(vm, opts, "ignorePunctuation")?.unwrap_or(false);
    let mut c = CoCfg { loc, usage, sens, ignore_punct: ignore as u8, numeric: 0, case_first: 0, kn_kw: 0, kf_kw: 0 };
    let kn_kw = kw.iter().find(|(k, _)| k == "kn").map(|(_, v)| v.as_str());
    let kf_kw = kw.iter().find(|(k, _)| k == "kf").map(|(_, v)| v.as_str());
    c.numeric = match kn_opt {
        Some(b) => b as u8,
        None => matches!(kn_kw, Some("") | Some("true")) as u8,
    };
    if kn_opt.is_none() && c.numeric == 1 {
        c.kn_kw = 1;
    }
    let kf = match kf_opt {
        Some(i) => Some(i),
        None => match kf_kw {
            Some("upper") => Some(0),
            Some("lower") => Some(1),
            Some("false") => Some(2),
            _ => None,
        },
    };
    if let Some(i) = kf {
        c.case_first = match i { 0 => 1, 1 => 2, _ => 0 };
        if kf_opt.is_none() {
            c.kf_kw = 1;
        }
    }
    Ok(c)
}

// ---- 照合の要素 ----

#[derive(Clone, Copy)]
struct Elem {
    p: u64,
    s: u64,
    t: u8,
}

const BAND: u64 = 1 << 32;
/// ASCII の句読点・記号の順（空白の次）
const ASCII_PUNCT: &str = "_-,;:!?.'\"()[]{}@*/\\&#%`^+<=>|~$";
const PUNCT_COUNT: u64 = 22;

/// 半角カナ（U+FF66 から）に当たる全角
const HALF_KANA: &str = "ヲァィゥェォャュョッーアイウエオカキクケコサシスセソタチツテトナニヌネノハヒフヘホマミムメモヤユヨラリルレロワン";

fn is_mark(c: u32) -> bool {
    matches!(c, 0x300..=0x36f | 0x1ab0..=0x1aff | 0x1dc0..=0x1dff | 0x20d0..=0x20ff | 0xfe20..=0xfe2f | 0x3099 | 0x309a)
}

fn lower_of(c: u32) -> u32 {
    let mut v = Vec::new();
    case::map(c, false, &mut v);
    if v.len() == 1 { v[0] } else { c }
}

/// 1 文字の (主, 第 3 レベル)。None は無視する文字
fn weight(c: u32) -> Option<(u64, u8)> {
    if c < 0x80 {
        return match c as u8 {
            b'\t'..=b'\r' => Some((2 + (c as u64 - 9), 0)),
            b' ' => Some((8, 0)),
            b'0'..=b'9' => Some((BAND + (c as u64 - 0x30), 0)),
            b'a'..=b'z' => Some((2 * BAND + (c as u64 - 0x61) * 0x100, 0)),
            b'A'..=b'Z' => Some((2 * BAND + (c as u64 - 0x41) * 0x100, 1)),
            0..=8 | 0xe..=0x1f | 0x7f => None,
            b => {
                let i = ASCII_PUNCT.bytes().position(|x| x == b).unwrap_or(0) as u64;
                Some((16 + i, 0))
            }
        };
    }
    match c {
        0xa0 | 0x2000..=0x200a | 0x202f | 0x205f | 0x3000 => return Some((8, 0)),
        0x200b..=0x200f | 0x2028..=0x202e | 0x2060..=0x2064 | 0xfeff | 0xad => return None,
        0xff01..=0xff5e => return weight(c - 0xfee0).map(|(p, t)| (p, t | 4)),
        _ => {}
    }
    let ch = char::from_u32(c)?;
    if ch.is_alphabetic() {
        let lo = lower_of(c);
        let t = (lo != c) as u8;
        return Some(match lo {
            0x250..=0x2af => (2 * BAND + 0x4000 + lo as u64, t),
            0xc0..=0x24f | 0x1e00..=0x1eff => (2 * BAND + 0x4000 + lo as u64, t),
            0x370..=0x3ff | 0x1f00..=0x1fff => (3 * BAND + lo as u64, t),
            0x400..=0x52f => (4 * BAND + lo as u64, t),
            0x3041..=0x3096 => (5 * BAND + lo as u64, 0),
            0x30a1..=0x30fa => (5 * BAND + lo as u64 - 0x60, 2),
            0x30fc | 0xff70 => (0x100, t), // 長音は記号の後ろ
            0xff66..=0xff9d => {
                let k = HALF_KANA.chars().nth(lo as usize - 0xff66).unwrap_or('ア') as u64;
                (5 * BAND + k - 0x60, 6)
            }
            0x3400..=0x9fff | 0xf900..=0xfaff | 0x20000..=0x3ffff => (6 * BAND + lo as u64, t),
            _ => (7 * BAND + lo as u64, t),
        });
    }
    if ch.is_numeric() {
        return Some((7 * BAND + c as u64, 0));
    }
    Some((0x100 + c as u64, 0))
}

fn push_latin(out: &mut Vec<Elem>, letters: &[char], t: u8) {
    for &l in letters {
        let (p, _) = weight(l as u32).unwrap();
        out.push(Elem { p, s: 0, t });
    }
}

fn elements(cps: &[u32], c: &CoCfg) -> Vec<Elem> {
    let nfd;
    let cps: &[u32] = if cps.iter().all(|&x| x < 0x80) {
        cps
    } else {
        nfd = normalize::normalize(cps, 1);
        &nfd
    };
    let mut out: Vec<Elem> = Vec::with_capacity(cps.len());
    let mut i = 0;
    while i < cps.len() {
        let cp = cps[i];
        i += 1;
        if is_mark(cp) {
            if let Some(last) = out.last_mut() {
                last.s = last.s.wrapping_mul(0x1000).wrapping_add(cp as u64);
            }
            continue;
        }
        match cp {
            0xdf => {
                push_latin(&mut out, &['s', 's'], 0);
                continue;
            }
            0xe6 | 0xc6 => {
                push_latin(&mut out, &['a', 'e'], (cp == 0xc6) as u8);
                continue;
            }
            0x153 | 0x152 => {
                push_latin(&mut out, &['o', 'e'], (cp == 0x152) as u8);
                continue;
            }
            0xf8 | 0xd8 | 0x111 | 0x110 | 0x142 | 0x141 | 0x127 | 0x126 | 0x131 => {
                let base = match cp {
                    0xf8 | 0xd8 => 'o',
                    0x111 | 0x110 => 'd',
                    0x142 | 0x141 => 'l',
                    0x127 | 0x126 => 'h',
                    _ => 'i',
                };
                let (p, _) = weight(base as u32).unwrap();
                let upper = matches!(cp, 0xd8 | 0x110 | 0x141 | 0x126);
                out.push(Elem { p, s: cp as u64, t: upper as u8 });
                continue;
            }
            _ => {}
        }
        let Some((p, t)) = weight(cp) else { continue };
        if p < BAND && c.ignore_punct == 1 && (p < 16 + PUNCT_COUNT) {
            continue;
        }
        if c.numeric == 1 && (BAND..2 * BAND).contains(&p) && t == 0 {
            // 数字の並びは、桁数と値で比べる
            let mut j = i - 1;
            let mut digs: Vec<u64> = Vec::new();
            while j < cps.len() && (0x30..=0x39).contains(&cps[j]) {
                digs.push(cps[j] as u64 - 0x30);
                j += 1;
            }
            i = j;
            let strip = digs.iter().take_while(|&&d| d == 0).count().min(digs.len().saturating_sub(1));
            let digs = &digs[strip..];
            out.push(Elem { p: BAND + 0x1000 + digs.len() as u64, s: 0, t: 0 });
            for &d in digs {
                out.push(Elem { p: BAND + d, s: 0, t: 0 });
            }
            continue;
        }
        out.push(Elem { p, s: 0, t });
    }
    out
}

pub fn compare_cps(a: &[u32], b: &[u32], c: &CoCfg) -> i32 {
    let (ea, eb) = (elements(a, c), elements(b, c));
    let n = ea.len().min(eb.len());
    for i in 0..n {
        if ea[i].p != eb[i].p {
            return if ea[i].p < eb[i].p { -1 } else { 1 };
        }
    }
    if ea.len() != eb.len() {
        return if ea.len() < eb.len() { -1 } else { 1 };
    }
    if c.sens == 0 {
        return 0;
    }
    if c.sens != 2 {
        for i in 0..n {
            if ea[i].s != eb[i].s {
                return if ea[i].s < eb[i].s { -1 } else { 1 };
            }
        }
        if c.sens == 1 {
            return 0;
        }
    }
    for i in 0..n {
        let (mut x, mut y) = (ea[i].t, eb[i].t);
        if c.sens == 2 {
            x &= 1;
            y &= 1;
        }
        if x != y {
            let (cx, cy) = (x & 1, y & 1);
            if cx != cy {
                let upper_first = c.case_first == 1;
                return if (cx < cy) != upper_first { -1 } else { 1 };
            }
            return if x < y { -1 } else { 1 };
        }
    }
    0
}

pub fn cps_of(vm: &mut Vm, s: Value) -> Vec<u32> {
    let s = vm.flatten(s);
    let ch = vm.flat_chars(s);
    let n = ch.len();
    let mut out = Vec::with_capacity(n);
    let mut i = 0;
    while i < n {
        let a = ch.at(i) as u32;
        if (0xd800..0xdc00).contains(&a) && i + 1 < n {
            let b = ch.at(i + 1) as u32;
            if (0xdc00..0xe000).contains(&b) {
                out.push(0x10000 + ((a - 0xd800) << 10) + (b - 0xdc00));
                i += 2;
                continue;
            }
        }
        out.push(a);
        i += 1;
    }
    out
}

/// localeCompare から
pub fn compare_values(vm: &mut Vm, a: Value, b: Value, locales: Value, options: Value) -> R<i32> {
    let cfg = if locales == Value::UNDEFINED && options == Value::UNDEFINED { default_cfg() } else { new_cfg(vm, locales, options)? };
    let (x, y) = (cps_of(vm, a), cps_of(vm, b));
    Ok(compare_cps(&x, &y, &cfg))
}

// ---- クラス ----

fn this_cfg(vm: &mut Vm, this: Value, what: &str) -> R<CoCfg> {
    let d = this_intl(vm, this, K_COLLATOR, what)?;
    Ok(pod_read(&d))
}

fn ctor(vm: &mut Vm, _this: Value, args: &[Value]) -> R<Value> {
    let nt = new_target(vm, true, "Collator")?;
    let proto = proto_for(vm, nt, K_COLLATOR)?;
    vm.roots.push(proto);
    let cfg = new_cfg(vm, arg(args, 0), arg(args, 1));
    vm.roots.pop();
    let cfg = cfg?;
    Ok(new_intl(vm, K_COLLATOR, proto, &pod_bytes(&cfg), Value::UNDEFINED))
}

fn bound_compare(vm: &mut Vm, _this: Value, args: &[Value]) -> R<Value> {
    let co = super::super::data(vm);
    let c = this_cfg(vm, co, "Intl.Collator compare")?;
    let a = vm.to_string(arg(args, 0))?;
    vm.roots.push(a);
    let b = vm.to_string(arg(args, 1));
    vm.roots.pop();
    let b = b?;
    let (x, y) = (cps_of(vm, a), cps_of(vm, b));
    Ok(Value::smi(compare_cps(&x, &y, &c)))
}

pub fn init(vm: &mut Vm, ns: Value) {
    let (proto, _) = define_class(vm, ns, K_COLLATOR, "Collator", 0, ctor, true);
    accessor(vm, proto, "compare", Some(|vm, t, _| {
        this_cfg(vm, t, "get Intl.Collator.prototype.compare")?;
        Ok(bound_fn(vm, t, bound_compare, 2))
    }), None);
    method(vm, proto, "resolvedOptions", 0, |vm, t, _| {
        let c = this_cfg(vm, t, "Intl.Collator.prototype.resolvedOptions")?;
        let o = vm.new_plain();
        vm.roots.push(o);
        let mut kws: Vec<(&str, &str)> = Vec::new();
        if c.kn_kw == 1 { kws.push(("kn", "true")); }
        if c.kf_kw == 1 { kws.push(("kf", ["false", "upper", "lower"][c.case_first as usize])); }
        put_s(vm, o, "locale", &locale::resolved_tag(c.loc, &kws));
        put_s(vm, o, "usage", ["sort", "search"][c.usage as usize]);
        put_s(vm, o, "sensitivity", ["base", "accent", "case", "variant"][c.sens as usize]);
        put_b(vm, o, "ignorePunctuation", c.ignore_punct == 1);
        put_s(vm, o, "collation", "default");
        put_b(vm, o, "numeric", c.numeric == 1);
        put_s(vm, o, "caseFirst", ["false", "upper", "lower"][c.case_first as usize]);
        vm.roots.pop();
        Ok(o)
    });
}
