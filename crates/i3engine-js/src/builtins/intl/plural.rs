//! Intl.PluralRules

use super::numfmt::{Dec, Digits, put_digits, put_rounding, read_digits, round_digits};
use super::*;
use alloc::string::ToString;

#[repr(C, packed)]
#[derive(Clone, Copy)]
struct PrCfg {
    loc: u8,
    ordinal: u8,
    digits: Digits,
}

/// 規則の名前（en と ja）。int は整数部の桁、v は表示する小数の桁数
pub fn category(loc: Loc, ordinal: bool, int: &[u8], v: usize) -> &'static str {
    if is_ja(loc) {
        return "other";
    }
    let n: u64 = int.iter().rev().take(18).rev().fold(0u64, |a, &d| a * 10 + d as u64);
    if !ordinal {
        let i_is_one = n == 1 && int.iter().filter(|&&d| d != 0).count() == 1 && int.len() == 1;
        return if i_is_one && v == 0 { "one" } else { "other" };
    }
    if v != 0 {
        return "other";
    }
    let (m10, m100) = (n % 10, n % 100);
    if m10 == 1 && m100 != 11 {
        "one"
    } else if m10 == 2 && m100 != 12 {
        "two"
    } else if m10 == 3 && m100 != 13 {
        "few"
    } else {
        "other"
    }
}

/// 桁の設定で丸めた数の (整数部の桁, 小数の桁数)
pub fn operands(d: &Digits, x: &Dec) -> (alloc::vec::Vec<u8>, usize) {
    let (r, mf) = round_digits(d, x);
    let (int, frac) = split_digits(&r);
    let mut v = frac.len().max(mf);
    if d.tzd == 1 && frac.iter().all(|&c| c == 0) {
        v = 0;
    }
    (int, v)
}

fn split_digits(r: &Dec) -> (alloc::vec::Vec<u8>, alloc::vec::Vec<u8>) {
    let mut int = alloc::vec::Vec::new();
    let mut frac = alloc::vec::Vec::new();
    if r.pt > 0 {
        for i in 0..r.pt {
            int.push(if (i as usize) < r.d.len() { r.d[i as usize] } else { 0 });
        }
    } else {
        int.push(0);
    }
    if r.pt < 0 {
        for _ in 0..(-r.pt) {
            frac.push(0);
        }
    }
    for i in r.pt.max(0) as usize..r.d.len() {
        frac.push(r.d[i]);
    }
    (int, frac)
}

fn this_cfg(vm: &mut Vm, this: Value, what: &str) -> R<PrCfg> {
    let d = this_intl(vm, this, K_PLURAL, what)?;
    Ok(pod_read(&d))
}

fn ctor(vm: &mut Vm, _this: Value, args: &[Value]) -> R<Value> {
    let nt = new_target(vm, false, "PluralRules")?;
    let proto = proto_for(vm, nt, K_PLURAL)?;
    vm.roots.push(proto);
    let r = (|| -> R<PrCfg> {
        let opts = coerce_options(vm, arg(args, 1))?;
        vm.roots.push(opts);
        let r = (|| -> R<PrCfg> {
            let (loc, _) = resolve(vm, arg(args, 0), opts)?;
            let ordinal = enum_opt(vm, opts, "type", &["cardinal", "ordinal"])?.unwrap_or(0) as u8;
            let digits = read_digits(vm, opts, 0, 3, false)?;
            Ok(PrCfg { loc, ordinal, digits })
        })();
        vm.roots.pop();
        r
    })();
    vm.roots.pop();
    let cfg = r?;
    Ok(new_intl(vm, K_PLURAL, proto, &pod_bytes(&cfg), Value::UNDEFINED))
}

fn select_one(c: &PrCfg, x: &Dec) -> &'static str {
    if x.kind != 0 {
        return "other";
    }
    let (int, v) = operands(&c.digits, x);
    category(c.loc, c.ordinal == 1, &int, v)
}

fn select(vm: &mut Vm, this: Value, args: &[Value]) -> R<Value> {
    let c = this_cfg(vm, this, "Intl.PluralRules.prototype.select")?;
    let n = vm.to_number(arg(args, 0))?;
    let x = Dec::from_f64(n);
    Ok(vm.new_str(select_one(&c, &x)))
}

fn select_range(vm: &mut Vm, this: Value, args: &[Value]) -> R<Value> {
    let c = this_cfg(vm, this, "Intl.PluralRules.prototype.selectRange")?;
    if arg(args, 0) == Value::UNDEFINED || arg(args, 1) == Value::UNDEFINED {
        return Err(vm.type_error("start and end are required"));
    }
    let a = vm.to_number(arg(args, 0))?;
    let b = vm.to_number(arg(args, 1))?;
    if a.is_nan() || b.is_nan() {
        return range(vm, "Invalid number: NaN");
    }
    let (x, y) = (Dec::from_f64(a), Dec::from_f64(b));
    let (ca, cb) = (select_one(&c, &x), select_one(&c, &y));
    let r = if ca == "one" && cb == "one" { "one" } else { "other" };
    Ok(vm.new_str(if is_ja(c.loc) { "other" } else { r }))
}

fn resolved_options(vm: &mut Vm, this: Value, _args: &[Value]) -> R<Value> {
    let c = this_cfg(vm, this, "Intl.PluralRules.prototype.resolvedOptions")?;
    let o = vm.new_plain();
    vm.roots.push(o);
    put_s(vm, o, "locale", AVAILABLE[c.loc as usize]);
    put_s(vm, o, "type", ["cardinal", "ordinal"][c.ordinal as usize]);
    let d = c.digits;
    put_digits(vm, o, &d);
    let cats: &[&str] = if is_ja(c.loc) {
        &["other"]
    } else if c.ordinal == 1 {
        &["few", "one", "two", "other"]
    } else {
        &["one", "other"]
    };
    let cats: alloc::vec::Vec<String> = cats.iter().map(|s| s.to_string()).collect();
    let a = strings_array(vm, &cats);
    put(vm, o, "pluralCategories", a);
    put_rounding(vm, o, &d);
    vm.roots.pop();
    Ok(o)
}

pub fn init(vm: &mut Vm, ns: Value) {
    let (proto, _) = define_class(vm, ns, K_PLURAL, "PluralRules", 0, ctor, true);
    method(vm, proto, "select", 1, select);
    method(vm, proto, "selectRange", 2, select_range);
    method(vm, proto, "resolvedOptions", 0, resolved_options);
}
