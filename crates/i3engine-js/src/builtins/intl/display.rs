//! Intl.DisplayNames（よく使う地域・言語・通貨・文字・暦だけ。ないものは fallback）

use super::*;
use alloc::string::{String, ToString};

#[repr(C, packed)]
#[derive(Clone, Copy)]
struct DnCfg {
    loc: u8,
    /// 0 long、1 short、2 narrow
    style: u8,
    /// 0 language、1 region、2 script、3 currency、4 calendar、5 dateTimeField
    ty: u8,
    /// 0 code、1 none
    fallback: u8,
    /// 0 dialect、1 standard
    lang_display: u8,
}

fn this_cfg(vm: &mut Vm, this: Value, what: &str) -> R<DnCfg> {
    let d = this_intl(vm, this, K_DISPLAY, what)?;
    Ok(pod_read(&d))
}

fn ctor(vm: &mut Vm, _this: Value, args: &[Value]) -> R<Value> {
    let nt = new_target(vm, false, "DisplayNames")?;
    let proto = proto_for(vm, nt, K_DISPLAY)?;
    vm.roots.push(proto);
    let r = (|| -> R<DnCfg> {
        let opts = arg(args, 1);
        if opts == Value::UNDEFINED {
            return Err(vm.type_error("Required option \"type\" is missing"));
        }
        let opts = options_object(vm, opts)?;
        vm.roots.push(opts);
        let r = (|| -> R<DnCfg> {
            let (loc, _) = resolve(vm, arg(args, 0), opts)?;
            let style = enum_opt(vm, opts, "style", &["long", "short", "narrow"])?.unwrap_or(0) as u8;
            let Some(ty) = enum_opt(vm, opts, "type", &["language", "region", "script", "currency", "calendar", "dateTimeField"])? else {
                return Err(vm.type_error("Required option \"type\" is missing"));
            };
            let fallback = enum_opt(vm, opts, "fallback", &["code", "none"])?.unwrap_or(0) as u8;
            let lang_display = enum_opt(vm, opts, "languageDisplay", &["dialect", "standard"])?.unwrap_or(0) as u8;
            Ok(DnCfg { loc, style, ty: ty as u8, fallback, lang_display })
        })();
        vm.roots.pop();
        r
    })();
    vm.roots.pop();
    let cfg = r?;
    Ok(new_intl(vm, K_DISPLAY, proto, &pod_bytes(&cfg), Value::UNDEFINED))
}

fn title_case(s: &str) -> String {
    let mut out = String::new();
    let mut start = true;
    for ch in s.chars() {
        if start && ch.is_ascii_alphabetic() {
            out.push(ch.to_ascii_uppercase());
        } else {
            out.push(ch);
        }
        start = ch == ' ';
    }
    out
}

fn name_of(table: &[(&str, &'static str, &'static str)], code: &str, ja: bool) -> Option<&'static str> {
    table.iter().find(|e| e.0 == code).map(|e| if ja { e.2 } else { e.1 })
}

fn region_name(c: &DnCfg, code: &str) -> Option<String> {
    let ja = is_ja(c.loc);
    if c.style != 0 && !ja {
        match code {
            "US" => return Some("US".to_string()),
            "GB" => return Some("UK".to_string()),
            "HK" => return Some("Hong Kong".to_string()),
            _ => {}
        }
    }
    name_of(data::REGIONS, code, ja).map(|s| s.to_string())
}

fn of(c: &DnCfg, code: &str) -> Option<String> {
    let ja = is_ja(c.loc);
    match c.ty {
        0 => {
            let id = locale::Id::parse(code)?;
            let mut id = id;
            id.canonicalize();
            if c.lang_display == 0 {
                let dtag = alloc::format!("{}{}{}", id.lang, if id.script.is_empty() { String::new() } else { alloc::format!("-{}", id.script) }, if id.region.is_empty() { String::new() } else { alloc::format!("-{}", id.region) });
                if let Some(n) = name_of(data::DIALECTS, &dtag, ja) {
                    return Some(n.to_string());
                }
            }
            let base = name_of(data::LANGUAGES, &id.lang, ja)?;
            let mut extra: alloc::vec::Vec<String> = alloc::vec::Vec::new();
            if !id.script.is_empty() {
                extra.push(name_of(data::SCRIPTS, &id.script, ja).map_or(id.script.clone(), |s| s.to_string()));
            }
            if !id.region.is_empty() {
                extra.push(region_name(c, &id.region).unwrap_or(id.region.clone()));
            }
            if extra.is_empty() {
                Some(base.to_string())
            } else if ja {
                Some(alloc::format!("{}（{}）", base, extra.join("、")))
            } else {
                Some(alloc::format!("{} ({})", base, extra.join(", ")))
            }
        }
        1 => region_name(c, code),
        2 => name_of(data::SCRIPTS, code, ja).map(|s| s.to_string()),
        3 => {
            let cu = data::currency(code)?;
            Some(if ja { cu.ja_name.to_string() } else { title_case(cu.en_one) })
        }
        4 => name_of(data::CALENDARS, code, ja).map(|s| s.to_string()),
        _ => data::FIELDS.iter().find(|f| f.0 == code).map(|f| {
            if ja {
                f.4.to_string()
            } else {
                match c.style {
                    0 => f.1,
                    1 => f.2,
                    _ => f.3,
                }
                .to_string()
            }
        }),
    }
}

/// 型に合う形か確認して、正規化した識別子
fn canonical(vm: &mut Vm, c: &DnCfg, code: &str) -> R<String> {
    let bad = |vm: &mut Vm| range(vm, &alloc::format!("Invalid argument: {}", code));
    match c.ty {
        0 => {
            let Some(mut id) = locale::Id::parse(code) else { return bad(vm) };
            if !id.attrs.is_empty() || !id.kw.is_empty() || !id.other.is_empty() || !id.private.is_empty() || code.contains('_') {
                return bad(vm);
            }
            id.canonicalize();
            Ok(id.to_tag())
        }
        1 => {
            let ok = (code.len() == 2 && code.bytes().all(|b| b.is_ascii_alphabetic())) || (code.len() == 3 && code.bytes().all(|b| b.is_ascii_digit()));
            if !ok {
                return bad(vm);
            }
            Ok(code.to_ascii_uppercase())
        }
        2 => {
            if code.len() != 4 || !code.bytes().all(|b| b.is_ascii_alphabetic()) {
                return bad(vm);
            }
            let l = code.to_ascii_lowercase();
            Ok(alloc::format!("{}{}", l[..1].to_ascii_uppercase(), &l[1..]))
        }
        3 => {
            if code.len() != 3 || !code.bytes().all(|b| b.is_ascii_alphabetic()) {
                return bad(vm);
            }
            Ok(code.to_ascii_uppercase())
        }
        4 => {
            let ok = !code.is_empty() && code.split('-').all(|p| (3..=8).contains(&p.len()) && p.bytes().all(|b| b.is_ascii_alphanumeric()));
            if !ok {
                return bad(vm);
            }
            Ok(code.to_ascii_lowercase())
        }
        _ => {
            if data::FIELDS.iter().any(|f| f.0 == code) { Ok(code.to_string()) } else { bad(vm) }
        }
    }
}

pub fn init(vm: &mut Vm, ns: Value) {
    let (proto, _) = define_class(vm, ns, K_DISPLAY, "DisplayNames", 2, ctor, true);
    method(vm, proto, "of", 1, |vm, t, a| {
        let c = this_cfg(vm, t, "Intl.DisplayNames.prototype.of")?;
        let code = vm.to_rust_string(arg(a, 0))?;
        let canon = canonical(vm, &c, &code)?;
        Ok(match of(&c, &canon) {
            Some(n) => vm.new_str(&n),
            None if c.fallback == 0 => vm.new_str(&canon),
            None => Value::UNDEFINED,
        })
    });
    method(vm, proto, "resolvedOptions", 0, |vm, t, _| {
        let c = this_cfg(vm, t, "Intl.DisplayNames.prototype.resolvedOptions")?;
        let o = vm.new_plain();
        vm.roots.push(o);
        put_s(vm, o, "locale", AVAILABLE[c.loc as usize]);
        put_s(vm, o, "style", ["long", "short", "narrow"][c.style as usize]);
        put_s(vm, o, "type", ["language", "region", "script", "currency", "calendar", "dateTimeField"][c.ty as usize]);
        put_s(vm, o, "fallback", ["code", "none"][c.fallback as usize]);
        if c.ty == 0 {
            put_s(vm, o, "languageDisplay", ["dialect", "standard"][c.lang_display as usize]);
        }
        vm.roots.pop();
        Ok(o)
    });
}
