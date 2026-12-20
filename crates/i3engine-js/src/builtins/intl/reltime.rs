//! Intl.RelativeTimeFormat

use super::numfmt::{Dec, default_cfg, format_parts};
use super::*;
use alloc::vec::Vec;

#[repr(C, packed)]
#[derive(Clone, Copy)]
struct RtCfg {
    loc: u8,
    /// 0 long、1 short、2 narrow
    style: u8,
    /// 0 always、1 auto
    numeric: u8,
}

const UNITS: [&str; 8] = ["second", "minute", "hour", "day", "week", "month", "quarter", "year"];

fn unit_index(s: &str) -> Option<usize> {
    let s = s.strip_suffix('s').unwrap_or(s);
    UNITS.iter().position(|u| *u == s)
}

/// 単位ごとの {0} つきの文（未来・過去）。n は複数かどうか
fn pattern(c: &RtCfg, unit: usize, future: bool, plural: bool) -> String {
    if is_ja(c.loc) {
        let u = ["秒", "分", "時間", "日", "週間", "か月", "四半期", "年"][unit];
        let sp = if c.style == 2 { "" } else { " " };
        return alloc::format!("{{0}}{}{}{}", sp, u, if future { "後" } else { "前" });
    }
    let (one, other): (&str, &str) = match c.style {
        0 => (
            ["second", "minute", "hour", "day", "week", "month", "quarter", "year"][unit],
            ["seconds", "minutes", "hours", "days", "weeks", "months", "quarters", "years"][unit],
        ),
        1 => (
            ["sec.", "min.", "hr.", "day", "wk.", "mo.", "qtr.", "yr."][unit],
            ["sec.", "min.", "hr.", "days", "wk.", "mo.", "qtrs.", "yr."][unit],
        ),
        _ => {
            let u = ["s", "m", "h", "d", "w", "mo", "q", "y"][unit];
            return if future { alloc::format!("in {{0}}{}", u) } else { alloc::format!("{{0}}{} ago", u) };
        }
    };
    let name = if plural { other } else { one };
    if future { alloc::format!("in {{0}} {}", name) } else { alloc::format!("{{0}} {} ago", name) }
}

/// numeric: auto の特別な言い方
fn auto_text(c: &RtCfg, unit: usize, n: i32) -> Option<&'static str> {
    if is_ja(c.loc) {
        return match (unit, n) {
            (0, 0) => Some("今"),
            (1, 0) => Some("1 分以内"),
            (2, 0) => Some("1 時間以内"),
            (3, -2) => Some("一昨日"),
            (3, -1) => Some("昨日"),
            (3, 0) => Some("今日"),
            (3, 1) => Some("明日"),
            (3, 2) => Some("明後日"),
            (4, -1) => Some("先週"),
            (4, 0) => Some("今週"),
            (4, 1) => Some("来週"),
            (5, -1) => Some("先月"),
            (5, 0) => Some("今月"),
            (5, 1) => Some("来月"),
            (6, -1) => Some("前四半期"),
            (6, 0) => Some("今四半期"),
            (6, 1) => Some("翌四半期"),
            (7, -1) => Some("昨年"),
            (7, 0) => Some("今年"),
            (7, 1) => Some("来年"),
            _ => None,
        };
    }
    let short = c.style != 0;
    Some(match (unit, n) {
        (0, 0) => "now",
        (1, 0) => "this minute",
        (2, 0) => "this hour",
        (3, -1) => "yesterday",
        (3, 0) => "today",
        (3, 1) => "tomorrow",
        (4, -1) => if short { "last wk." } else { "last week" },
        (4, 0) => if short { "this wk." } else { "this week" },
        (4, 1) => if short { "next wk." } else { "next week" },
        (5, -1) => if short { "last mo." } else { "last month" },
        (5, 0) => if short { "this mo." } else { "this month" },
        (5, 1) => if short { "next mo." } else { "next month" },
        (6, -1) => if short { "last qtr." } else { "last quarter" },
        (6, 0) => if short { "this qtr." } else { "this quarter" },
        (6, 1) => if short { "next qtr." } else { "next quarter" },
        (7, -1) => if short { "last yr." } else { "last year" },
        (7, 0) => if short { "this yr." } else { "this year" },
        (7, 1) => if short { "next yr." } else { "next year" },
        _ => return None,
    })
}

fn build(c: &RtCfg, value: f64, unit: usize) -> Vec<Part> {
    if c.numeric == 1 && value == libm::floor(value) && value.abs() <= 2.0 {
        if let Some(t) = auto_text(c, unit, value as i32) {
            return alloc::vec![Part::new("literal", t)];
        }
    }
    let future = !(value < 0.0 || (value == 0.0 && value.is_sign_negative()));
    let mut nf = default_cfg();
    nf.loc = c.loc;
    let x = Dec::from_f64(value.abs());
    let num = format_parts(&nf, &x);
    let plural = !(x.d.len() == 1 && x.d[0] == 1 && x.pt == 1);
    let pat = pattern(c, unit, future, plural);
    let (pre, post) = pat.split_once("{0}").unwrap_or(("", ""));
    let mut out = Vec::new();
    if !pre.is_empty() {
        out.push(Part::new("literal", pre));
    }
    let uname = UNITS[unit];
    for mut p in num {
        p.tag = Some(("unit", uname));
        out.push(p);
    }
    if !post.is_empty() {
        out.push(Part::new("literal", post));
    }
    out
}

fn this_cfg(vm: &mut Vm, this: Value, what: &str) -> R<RtCfg> {
    let d = this_intl(vm, this, K_RELATIVE, what)?;
    Ok(pod_read(&d))
}

fn ctor(vm: &mut Vm, _this: Value, args: &[Value]) -> R<Value> {
    let nt = new_target(vm, false, "RelativeTimeFormat")?;
    let proto = proto_for(vm, nt, K_RELATIVE)?;
    vm.roots.push(proto);
    let r = (|| -> R<RtCfg> {
        let opts = options_object(vm, arg(args, 1))?;
        vm.roots.push(opts);
        let r = (|| -> R<RtCfg> {
            let (loc, _) = resolve(vm, arg(args, 0), opts)?;
            if let Some(nu) = str_opt(vm, opts, "numberingSystem")? {
                let ok = !nu.is_empty() && nu.split('-').all(|p| (3..=8).contains(&p.len()) && p.bytes().all(|b| b.is_ascii_alphanumeric()));
                if !ok {
                    return range(vm, "Invalid numberingSystem");
                }
            }
            let style = enum_opt(vm, opts, "style", &["long", "short", "narrow"])?.unwrap_or(0) as u8;
            let numeric = enum_opt(vm, opts, "numeric", &["always", "auto"])?.unwrap_or(0) as u8;
            Ok(RtCfg { loc, style, numeric })
        })();
        vm.roots.pop();
        r
    })();
    vm.roots.pop();
    let cfg = r?;
    Ok(new_intl(vm, K_RELATIVE, proto, &pod_bytes(&cfg), Value::UNDEFINED))
}

fn parts_of(vm: &mut Vm, this: Value, args: &[Value], what: &str) -> R<Vec<Part>> {
    let c = this_cfg(vm, this, what)?;
    let v = vm.to_number(arg(args, 0))?;
    let u = vm.to_rust_string(arg(args, 1))?;
    if !v.is_finite() {
        return range(vm, "Value need to be finite number for Intl.RelativeTimeFormat.prototype.format()");
    }
    let Some(unit) = unit_index(&u) else {
        return range(vm, &alloc::format!("Invalid unit argument for format() '{}'", u));
    };
    Ok(build(&c, v, unit))
}

pub fn init(vm: &mut Vm, ns: Value) {
    let (proto, _) = define_class(vm, ns, K_RELATIVE, "RelativeTimeFormat", 0, ctor, true);
    method(vm, proto, "format", 2, |vm, t, a| {
        let p = parts_of(vm, t, a, "Intl.RelativeTimeFormat.prototype.format")?;
        Ok(vm.new_str(&parts_text(&p)))
    });
    method(vm, proto, "formatToParts", 2, |vm, t, a| {
        let p = parts_of(vm, t, a, "Intl.RelativeTimeFormat.prototype.formatToParts")?;
        Ok(parts_array(vm, &p))
    });
    method(vm, proto, "resolvedOptions", 0, |vm, t, _| {
        let c = this_cfg(vm, t, "Intl.RelativeTimeFormat.prototype.resolvedOptions")?;
        let o = vm.new_plain();
        vm.roots.push(o);
        put_s(vm, o, "locale", AVAILABLE[c.loc as usize]);
        put_s(vm, o, "style", ["long", "short", "narrow"][c.style as usize]);
        put_s(vm, o, "numeric", ["always", "auto"][c.numeric as usize]);
        put_s(vm, o, "numberingSystem", "latn");
        vm.roots.pop();
        Ok(o)
    });
}
