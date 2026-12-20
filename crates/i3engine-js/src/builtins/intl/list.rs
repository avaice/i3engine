//! Intl.ListFormat

use super::*;
use alloc::vec::Vec;

#[repr(C, packed)]
#[derive(Clone, Copy)]
struct LfCfg {
    loc: u8,
    /// 0 conjunction、1 disjunction、2 unit
    ty: u8,
    /// 0 long、1 short、2 narrow
    style: u8,
}

/// (2 つ, 先頭, 中, 最後) の区切り
fn patterns(c: &LfCfg) -> [&'static str; 4] {
    let ja = is_ja(c.loc);
    let gb = is_gb(c.loc);
    match (c.ty, ja) {
        (0, true) => ["、", "、", "、", "、"],
        (1, true) => ["または", "、", "、", "、または"],
        (_, true) => match c.style {
            2 => ["", "", "", ""],
            _ => [" ", " ", " ", " "],
        },
        (0, false) => match (c.style, gb) {
            (0, false) => [" and ", ", ", ", ", ", and "],
            (0, true) => [" and ", ", ", ", ", " and "],
            (1, false) => [" & ", ", ", ", ", ", & "],
            (1, true) => [" and ", ", ", ", ", " and "],
            (_, false) => [", ", ", ", ", ", ", "],
            (_, true) => [", ", ", ", ", ", ", "],
        },
        (1, false) => {
            if gb {
                [" or ", ", ", ", ", " or "]
            } else {
                [" or ", ", ", ", ", ", or "]
            }
        }
        (_, false) => match c.style {
            2 => [" ", " ", " ", " "],
            _ => [", ", ", ", ", ", ", "],
        },
    }
}

fn build(c: &LfCfg, items: &[String]) -> Vec<Part> {
    let p = patterns(c);
    let mut out = Vec::new();
    let n = items.len();
    for (i, s) in items.iter().enumerate() {
        if i > 0 {
            let sep = if n == 2 {
                p[0]
            } else if i == n - 1 {
                p[3]
            } else if i == 1 {
                p[1]
            } else {
                p[2]
            };
            if !sep.is_empty() {
                out.push(Part::new("literal", sep));
            }
        }
        out.push(Part::new("element", s.as_str()));
    }
    out
}

fn this_cfg(vm: &mut Vm, this: Value, what: &str) -> R<LfCfg> {
    let d = this_intl(vm, this, K_LIST, what)?;
    Ok(pod_read(&d))
}

fn ctor(vm: &mut Vm, _this: Value, args: &[Value]) -> R<Value> {
    let nt = new_target(vm, false, "ListFormat")?;
    let proto = proto_for(vm, nt, K_LIST)?;
    vm.roots.push(proto);
    let r = (|| -> R<LfCfg> {
        let opts = options_object(vm, arg(args, 1))?;
        vm.roots.push(opts);
        let r = (|| -> R<LfCfg> {
            let (loc, _) = resolve(vm, arg(args, 0), opts)?;
            let ty = enum_opt(vm, opts, "type", &["conjunction", "disjunction", "unit"])?.unwrap_or(0) as u8;
            let style = enum_opt(vm, opts, "style", &["long", "short", "narrow"])?.unwrap_or(0) as u8;
            Ok(LfCfg { loc, ty, style })
        })();
        vm.roots.pop();
        r
    })();
    vm.roots.pop();
    let cfg = r?;
    Ok(new_intl(vm, K_LIST, proto, &pod_bytes(&cfg), Value::UNDEFINED))
}

/// StringListFromIterable
fn string_list(vm: &mut Vm, iterable: Value) -> R<Vec<String>> {
    let mut out = Vec::new();
    if iterable == Value::UNDEFINED {
        return Ok(out);
    }
    let items = crate::builtins::iterator::iterable_to_list(vm, iterable)?;
    let base = vm.roots.len();
    for &v in &items {
        vm.roots.push(v);
    }
    for v in items {
        if !vm.is_string(v) {
            vm.roots.truncate(base);
            return Err(vm.type_error("Iterable yielded a non-String value"));
        }
        out.push(vm.to_rust(v));
    }
    vm.roots.truncate(base);
    Ok(out)
}

pub fn init(vm: &mut Vm, ns: Value) {
    let (proto, _) = define_class(vm, ns, K_LIST, "ListFormat", 0, ctor, true);
    method(vm, proto, "format", 1, |vm, t, a| {
        let c = this_cfg(vm, t, "Intl.ListFormat.prototype.format")?;
        let items = string_list(vm, arg(a, 0))?;
        let s = parts_text(&build(&c, &items));
        Ok(vm.new_str(&s))
    });
    method(vm, proto, "formatToParts", 1, |vm, t, a| {
        let c = this_cfg(vm, t, "Intl.ListFormat.prototype.formatToParts")?;
        let items = string_list(vm, arg(a, 0))?;
        let parts = build(&c, &items);
        Ok(parts_array(vm, &parts))
    });
    method(vm, proto, "resolvedOptions", 0, |vm, t, _| {
        let c = this_cfg(vm, t, "Intl.ListFormat.prototype.resolvedOptions")?;
        let o = vm.new_plain();
        vm.roots.push(o);
        put_s(vm, o, "locale", AVAILABLE[c.loc as usize]);
        put_s(vm, o, "type", ["conjunction", "disjunction", "unit"][c.ty as usize]);
        put_s(vm, o, "style", ["long", "short", "narrow"][c.style as usize]);
        vm.roots.pop();
        Ok(o)
    });
}
