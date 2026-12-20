//! BCP 47 の識別子（解析・正規化・照合）と Intl.Locale

use super::*;
use crate::builtins::accessor;
use alloc::string::{String, ToString};
use alloc::vec::Vec;

/// 構造の確認と正規化をした言語タグ
#[derive(Clone, Default)]
pub struct Id {
    pub lang: String,
    pub script: String,
    pub region: String,
    pub variants: Vec<String>,
    pub attrs: Vec<String>,
    /// -u- のキーと値（値が true のものは空）
    pub kw: Vec<(String, String)>,
    /// -t- など（-u- と -x- 以外）
    pub other: Vec<(char, String)>,
    pub private: String,
}

fn alpha(s: &str) -> bool {
    s.bytes().all(|b| b.is_ascii_alphabetic())
}
fn digits(s: &str) -> bool {
    s.bytes().all(|b| b.is_ascii_digit())
}

impl Id {
    /// unicode_locale_id の文法に合うなら解析する（大文字小文字はそのまま）
    pub fn parse(s: &str) -> Option<Id> {
        if s.is_empty() || !s.is_ascii() {
            return None;
        }
        let parts: Vec<String> = s.split('-').map(|p| p.to_ascii_lowercase()).collect();
        if parts.iter().any(|p| p.is_empty() || p.len() > 8 || !p.bytes().all(|b| b.is_ascii_alphanumeric())) {
            return None;
        }
        let n = parts.len();
        let mut id = Id::default();
        let l = &parts[0];
        if !alpha(l) || !(l.len() == 2 || l.len() == 3 || (5..=8).contains(&l.len())) {
            return None;
        }
        id.lang = l.clone();
        let mut i = 1;
        if i < n && parts[i].len() == 4 && alpha(&parts[i]) {
            id.script = parts[i].clone();
            i += 1;
        }
        if i < n && ((parts[i].len() == 2 && alpha(&parts[i])) || (parts[i].len() == 3 && digits(&parts[i]))) {
            id.region = parts[i].clone();
            i += 1;
        }
        while i < n {
            let p = &parts[i];
            let ok = (5..=8).contains(&p.len()) || (p.len() == 4 && p.as_bytes()[0].is_ascii_digit());
            if !ok {
                break;
            }
            if id.variants.contains(p) {
                return None;
            }
            id.variants.push(p.clone());
            i += 1;
        }
        let mut seen: Vec<char> = Vec::new();
        while i < n {
            if parts[i].len() != 1 {
                return None;
            }
            let c = parts[i].as_bytes()[0] as char;
            i += 1;
            if seen.contains(&c) {
                return None;
            }
            seen.push(c);
            if c == 'x' {
                if i >= n {
                    return None;
                }
                id.private = parts[i..].join("-");
                i = n;
                break;
            }
            let start = i;
            while i < n && parts[i].len() > 1 {
                if parts[i].len() < 2 {
                    return None;
                }
                i += 1;
            }
            if i == start {
                return None;
            }
            let sub = &parts[start..i];
            if c == 'u' {
                let mut k = 0;
                while k < sub.len() && sub[k].len() >= 3 {
                    id.attrs.push(sub[k].clone());
                    k += 1;
                }
                while k < sub.len() {
                    if sub[k].len() != 2 {
                        return None;
                    }
                    let key = sub[k].clone();
                    k += 1;
                    let mut ty: Vec<&str> = Vec::new();
                    while k < sub.len() && sub[k].len() >= 3 {
                        ty.push(&sub[k]);
                        k += 1;
                    }
                    if !id.kw.iter().any(|(a, _)| *a == key) {
                        id.kw.push((key, ty.join("-")));
                    }
                }
            } else {
                id.other.push((c, sub.join("-")));
            }
        }
        if i != n {
            return None;
        }
        Some(id)
    }

    pub fn canonicalize(&mut self) {
        let alias = match self.lang.as_str() {
            "iw" => "he",
            "in" => "id",
            "ji" => "yi",
            "jw" => "jv",
            "mo" => "ro",
            "tl" => "fil",
            _ => "",
        };
        if !alias.is_empty() {
            self.lang = alias.to_string();
        }
        if !self.script.is_empty() {
            let mut c = self.script.chars();
            let f = c.next().unwrap().to_ascii_uppercase();
            self.script = alloc::format!("{}{}", f, c.as_str());
        }
        self.region = self.region.to_ascii_uppercase();
        if self.region == "UK" {
            self.region = "GB".to_string();
        }
        self.variants.sort();
        self.attrs.sort();
        self.attrs.dedup();
        self.kw.sort_by(|a, b| a.0.cmp(&b.0));
        for (_, v) in self.kw.iter_mut() {
            if v == "true" {
                v.clear();
            }
        }
        self.other.sort_by(|a, b| a.0.cmp(&b.0));
    }

    /// 言語・文字・地域・バリアント
    pub fn base(&self) -> String {
        let mut s = self.lang.clone();
        if !self.script.is_empty() {
            s.push('-');
            s.push_str(&self.script);
        }
        if !self.region.is_empty() {
            s.push('-');
            s.push_str(&self.region);
        }
        for v in &self.variants {
            s.push('-');
            s.push_str(v);
        }
        s
    }

    pub fn to_tag(&self) -> String {
        let mut s = self.base();
        let mut exts: Vec<(char, String)> = self.other.clone();
        if !self.attrs.is_empty() || !self.kw.is_empty() {
            let mut u = String::new();
            for a in &self.attrs {
                u.push('-');
                u.push_str(a);
            }
            for (k, v) in &self.kw {
                u.push('-');
                u.push_str(k);
                if !v.is_empty() {
                    u.push('-');
                    u.push_str(v);
                }
            }
            exts.push(('u', u[1..].to_string()));
        }
        exts.sort_by(|a, b| a.0.cmp(&b.0));
        for (c, v) in exts {
            s.push('-');
            s.push(c);
            s.push('-');
            s.push_str(&v);
        }
        if !self.private.is_empty() {
            s.push_str("-x-");
            s.push_str(&self.private);
        }
        s
    }

    pub fn keyword(&self, key: &str) -> Option<&str> {
        self.kw.iter().find(|(k, _)| k == key).map(|(_, v)| v.as_str())
    }

    pub fn set_keyword(&mut self, key: &str, val: &str) {
        match self.kw.iter_mut().find(|(k, _)| k == key) {
            Some(e) => e.1 = val.to_string(),
            None => self.kw.push((key.to_string(), val.to_string())),
        }
        self.kw.sort_by(|a, b| a.0.cmp(&b.0));
    }

    pub fn remove_keyword(&mut self, key: &str) {
        self.kw.retain(|(k, _)| k != key);
    }
}

/// 対応するロケールのうち id にいちばん合うもの。-u- の指定も返す
pub fn lookup(id: &Id) -> Option<(Loc, Vec<(String, String)>)> {
    let mut script = id.script.as_str();
    if (id.lang == "en" && script == "Latn") || (id.lang == "ja" && script == "Jpan") {
        script = "";
    }
    let mut c = id.lang.clone();
    if !script.is_empty() {
        c.push('-');
        c.push_str(script);
    }
    if !id.region.is_empty() {
        c.push('-');
        c.push_str(&id.region);
    }
    loop {
        if let Some(i) = AVAILABLE.iter().position(|a| *a == c) {
            return Some((i as Loc, id.kw.clone()));
        }
        let cut = c.rfind('-')?;
        c.truncate(cut);
    }
}

/// 使うロケールの識別子に、-u- の指定のうち対応して使われたものを足す
pub fn resolved_tag(loc: Loc, kws: &[(&str, &str)]) -> String {
    let mut s = AVAILABLE[loc as usize].to_string();
    let mut kws: Vec<(&str, &str)> = kws.iter().filter(|(_, v)| !v.is_empty()).copied().collect();
    if kws.is_empty() {
        return s;
    }
    kws.sort();
    s.push_str("-u");
    for (k, v) in kws {
        s.push('-');
        s.push_str(k);
        if v != "true" {
            s.push('-');
            s.push_str(v);
        }
    }
    s
}

// ---- Intl.Locale ----

pub struct LocaleData {
    pub id: Id,
}

impl LocaleData {
    pub fn from_bytes(b: &[u8]) -> LocaleData {
        let s = core::str::from_utf8(b).unwrap_or("en");
        let mut id = Id::parse(s).unwrap_or_default();
        id.canonicalize();
        LocaleData { id }
    }
    pub fn tag(&self) -> String {
        self.id.to_tag()
    }
}

/// 言語ごとの既定の文字と地域
const LIKELY: &[(&str, &str, &str)] = &[
    ("en", "Latn", "US"),
    ("ja", "Jpan", "JP"),
    ("zh", "Hans", "CN"),
    ("fr", "Latn", "FR"),
    ("de", "Latn", "DE"),
    ("es", "Latn", "ES"),
    ("it", "Latn", "IT"),
    ("pt", "Latn", "BR"),
    ("ru", "Cyrl", "RU"),
    ("ko", "Kore", "KR"),
    ("ar", "Arab", "EG"),
    ("hi", "Deva", "IN"),
    ("th", "Thai", "TH"),
    ("tr", "Latn", "TR"),
    ("nl", "Latn", "NL"),
    ("pl", "Latn", "PL"),
    ("sv", "Latn", "SE"),
    ("vi", "Latn", "VN"),
    ("id", "Latn", "ID"),
    ("he", "Hebr", "IL"),
    ("uk", "Cyrl", "UA"),
    ("el", "Grek", "GR"),
    ("cs", "Latn", "CZ"),
    ("da", "Latn", "DK"),
    ("fi", "Latn", "FI"),
    ("nb", "Latn", "NO"),
    ("hu", "Latn", "HU"),
    ("ro", "Latn", "RO"),
];

fn likely(id: &Id) -> Option<(&'static str, &'static str, &'static str)> {
    let lang = if id.lang == "und" { "en" } else { id.lang.as_str() };
    let mut r = LIKELY.iter().find(|e| e.0 == lang).copied();
    if lang == "zh" {
        if id.script == "Hant" || id.region == "TW" || id.region == "HK" || id.region == "MO" {
            let reg = if id.region == "HK" || id.region == "MO" { "HK" } else { "TW" };
            r = Some(("zh", "Hant", if id.region.is_empty() { "TW" } else { reg }));
        }
    }
    r
}

pub fn maximize(id: &Id) -> Id {
    let mut r = id.clone();
    if let Some((l, s, c)) = likely(id) {
        if r.lang == "und" {
            r.lang = l.to_string();
        }
        if r.script.is_empty() {
            r.script = s.to_string();
        }
        if r.region.is_empty() {
            r.region = c.to_string();
        }
    }
    r
}

pub fn minimize(id: &Id) -> Id {
    let full = maximize(id);
    for (script, region) in [(false, false), (false, true), (true, false)] {
        let mut t = full.clone();
        if !script {
            t.script.clear();
        }
        if !region {
            t.region.clear();
        }
        let m = maximize(&t);
        if m.lang == full.lang && m.script == full.script && m.region == full.region {
            return t;
        }
    }
    full
}

fn this_locale(vm: &mut Vm, this: Value, what: &str) -> R<Id> {
    let d = this_intl(vm, this, K_LOCALE, what)?;
    Ok(LocaleData::from_bytes(&d).id)
}

fn new_locale(vm: &mut Vm, id: &Id, nt: Value) -> R<Value> {
    let proto = proto_for(vm, nt, K_LOCALE)?;
    let tag = id.to_tag();
    Ok(new_intl(vm, K_LOCALE, proto, tag.as_bytes(), Value::UNDEFINED))
}

fn locale_type(s: &str) -> bool {
    !s.is_empty() && s.split('-').all(|p| (3..=8).contains(&p.len()) && p.bytes().all(|b| b.is_ascii_alphanumeric()))
}

fn ctor(vm: &mut Vm, _this: Value, args: &[Value]) -> R<Value> {
    let nt = new_target(vm, false, "Locale")?;
    let tagv = arg(args, 0);
    let tag = if let Some(d) = intl_data(vm, tagv, K_LOCALE) {
        LocaleData::from_bytes(&d).tag()
    } else if vm.is_string(tagv) || vm.heap_is_object(tagv) {
        vm.to_rust_string(tagv)?
    } else {
        return Err(vm.type_error("First argument to Intl.Locale constructor can't be empty or missing"));
    };
    let opts = arg(args, 1);
    let opts = if opts == Value::UNDEFINED { opts } else { vm.to_object(opts)? };
    vm.roots.push(opts);
    let r = build_locale(vm, &tag, opts, nt);
    vm.roots.pop();
    r
}

fn build_locale(vm: &mut Vm, tag: &str, opts: Value, nt: Value) -> R<Value> {
    let Some(mut id) = Id::parse(tag) else { return range(vm, "Incorrect locale information provided") };
    id.canonicalize();
    if let Some(l) = str_opt(vm, opts, "language")? {
        let ok = alpha(&l) && (l.len() == 2 || l.len() == 3 || (5..=8).contains(&l.len()));
        if !ok {
            return range(vm, "Incorrect locale information provided");
        }
        id.lang = l.to_ascii_lowercase();
    }
    if let Some(s) = str_opt(vm, opts, "script")? {
        if s.len() != 4 || !alpha(&s) {
            return range(vm, "Incorrect locale information provided");
        }
        id.script = s;
    }
    if let Some(r) = str_opt(vm, opts, "region")? {
        if !((r.len() == 2 && alpha(&r)) || (r.len() == 3 && digits(&r))) {
            return range(vm, "Incorrect locale information provided");
        }
        id.region = r;
    }
    for (opt, key) in [("calendar", "ca"), ("collation", "co")] {
        if let Some(v) = str_opt(vm, opts, opt)? {
            if !locale_type(&v) {
                return range(vm, &alloc::format!("Invalid {} : {}", opt, v));
            }
            id.set_keyword(key, &v.to_ascii_lowercase());
        }
    }
    if let Some(i) = enum_opt(vm, opts, "hourCycle", &["h11", "h12", "h23", "h24"])? {
        id.set_keyword("hc", ["h11", "h12", "h23", "h24"][i]);
    }
    if let Some(i) = enum_opt(vm, opts, "caseFirst", &["upper", "lower", "false"])? {
        id.set_keyword("kf", ["upper", "lower", "false"][i]);
    }
    if let Some(b) = bool_opt(vm, opts, "numeric")? {
        id.set_keyword("kn", if b { "" } else { "false" });
    }
    if let Some(v) = str_opt(vm, opts, "numberingSystem")? {
        if !locale_type(&v) {
            return range(vm, &alloc::format!("Invalid numberingSystem : {}", v));
        }
        id.set_keyword("nu", &v.to_ascii_lowercase());
    }
    id.canonicalize();
    new_locale(vm, &id, nt)
}

fn opt_str(vm: &mut Vm, s: Option<&str>) -> Value {
    match s {
        Some(s) if !s.is_empty() => vm.new_str(s),
        _ => Value::UNDEFINED,
    }
}

macro_rules! kw_getter {
    ($vm:expr, $proto:expr, $name:literal, $key:literal) => {
        accessor($vm, $proto, $name, Some(|vm, t, _| {
            let id = this_locale(vm, t, concat!("Intl.Locale.prototype.", $name))?;
            let v = id.keyword($key).map(|s| s.to_string());
            Ok(match v {
                Some(s) if !s.is_empty() => vm.new_str(&s),
                Some(_) => vm.new_str("true"),
                None => Value::UNDEFINED,
            })
        }), None)
    };
}

pub fn init(vm: &mut Vm, ns: Value) {
    let (proto, _) = define_class(vm, ns, K_LOCALE, "Locale", 1, ctor, false);
    method(vm, proto, "maximize", 0, |vm, t, _| {
        let id = this_locale(vm, t, "Intl.Locale.prototype.maximize")?;
        new_locale(vm, &maximize(&id), Value::UNDEFINED)
    });
    method(vm, proto, "minimize", 0, |vm, t, _| {
        let id = this_locale(vm, t, "Intl.Locale.prototype.minimize")?;
        new_locale(vm, &minimize(&id), Value::UNDEFINED)
    });
    method(vm, proto, "toString", 0, |vm, t, _| {
        let id = this_locale(vm, t, "Intl.Locale.prototype.toString")?;
        Ok(vm.new_str(&id.to_tag()))
    });
    accessor(vm, proto, "baseName", Some(|vm, t, _| {
        let id = this_locale(vm, t, "Intl.Locale.prototype.baseName")?;
        Ok(vm.new_str(&id.base()))
    }), None);
    kw_getter!(vm, proto, "calendar", "ca");
    kw_getter!(vm, proto, "caseFirst", "kf");
    kw_getter!(vm, proto, "collation", "co");
    kw_getter!(vm, proto, "hourCycle", "hc");
    kw_getter!(vm, proto, "numberingSystem", "nu");
    accessor(vm, proto, "numeric", Some(|vm, t, _| {
        let id = this_locale(vm, t, "Intl.Locale.prototype.numeric")?;
        Ok(Value::bool(matches!(id.keyword("kn"), Some("") | Some("true"))))
    }), None);
    accessor(vm, proto, "language", Some(|vm, t, _| {
        let id = this_locale(vm, t, "Intl.Locale.prototype.language")?;
        Ok(vm.new_str(&id.lang))
    }), None);
    accessor(vm, proto, "script", Some(|vm, t, _| {
        let id = this_locale(vm, t, "Intl.Locale.prototype.script")?;
        Ok(opt_str(vm, Some(&id.script)))
    }), None);
    accessor(vm, proto, "region", Some(|vm, t, _| {
        let id = this_locale(vm, t, "Intl.Locale.prototype.region")?;
        Ok(opt_str(vm, Some(&id.region)))
    }), None);
    method(vm, proto, "getCalendars", 0, |vm, t, _| {
        let id = this_locale(vm, t, "Intl.Locale.prototype.getCalendars")?;
        let l: Vec<String> = match id.keyword("ca") {
            Some(c) if !c.is_empty() => alloc::vec![c.to_string()],
            _ if id.lang == "ja" => alloc::vec!["gregory".to_string(), "japanese".to_string()],
            _ => alloc::vec!["gregory".to_string()],
        };
        Ok(strings_array(vm, &l))
    });
    method(vm, proto, "getCollations", 0, |vm, t, _| {
        let id = this_locale(vm, t, "Intl.Locale.prototype.getCollations")?;
        let l: Vec<String> = match id.keyword("co") {
            Some(c) if !c.is_empty() => alloc::vec![c.to_string()],
            _ => alloc::vec!["emoji".to_string(), "eor".to_string()],
        };
        Ok(strings_array(vm, &l))
    });
    method(vm, proto, "getHourCycles", 0, |vm, t, _| {
        let id = this_locale(vm, t, "Intl.Locale.prototype.getHourCycles")?;
        let hc = match id.keyword("hc") {
            Some(c) if !c.is_empty() => c.to_string(),
            _ => {
                let full = maximize(&id);
                (if full.lang == "en" && full.region != "GB" { "h12" } else { "h23" }).to_string()
            }
        };
        Ok(strings_array(vm, &[hc]))
    });
    method(vm, proto, "getNumberingSystems", 0, |vm, t, _| {
        let id = this_locale(vm, t, "Intl.Locale.prototype.getNumberingSystems")?;
        let l: Vec<String> = match id.keyword("nu") {
            Some(c) if !c.is_empty() => alloc::vec![c.to_string()],
            _ => alloc::vec!["latn".to_string()],
        };
        Ok(strings_array(vm, &l))
    });
    method(vm, proto, "getTimeZones", 0, |vm, t, _| {
        let id = this_locale(vm, t, "Intl.Locale.prototype.getTimeZones")?;
        if id.region.is_empty() {
            return Ok(Value::UNDEFINED);
        }
        let l: &[&str] = match id.region.as_str() {
            "JP" => &["Asia/Tokyo"],
            "GB" => &["Europe/London"],
            "US" => &[
                "America/Adak", "America/Anchorage", "America/Boise", "America/Chicago", "America/Denver",
                "America/Detroit", "America/Indiana/Knox", "America/Indiana/Marengo", "America/Indiana/Petersburg",
                "America/Indiana/Tell_City", "America/Indiana/Vevay", "America/Indiana/Vincennes",
                "America/Indiana/Winamac", "America/Indianapolis", "America/Juneau", "America/Kentucky/Monticello",
                "America/Los_Angeles", "America/Louisville", "America/Menominee", "America/Metlakatla",
                "America/New_York", "America/Nome", "America/North_Dakota/Beulah", "America/North_Dakota/Center",
                "America/North_Dakota/New_Salem", "America/Phoenix", "America/Sitka", "America/Yakutat",
                "Pacific/Honolulu",
            ],
            _ => &[],
        };
        let l: Vec<String> = l.iter().map(|s| s.to_string()).collect();
        Ok(strings_array(vm, &l))
    });
    method(vm, proto, "getTextInfo", 0, |vm, t, _| {
        let id = this_locale(vm, t, "Intl.Locale.prototype.getTextInfo")?;
        let rtl = matches!(maximize(&id).script.as_str(), "Arab" | "Hebr" | "Thaa" | "Syrc" | "Nkoo");
        let o = vm.new_plain();
        vm.roots.push(o);
        put_s(vm, o, "direction", if rtl { "rtl" } else { "ltr" });
        vm.roots.pop();
        Ok(o)
    });
    method(vm, proto, "getWeekInfo", 0, |vm, t, _| {
        let id = this_locale(vm, t, "Intl.Locale.prototype.getWeekInfo")?;
        let region = maximize(&id).region;
        let (first, min) = match region.as_str() {
            "US" | "JP" | "CA" | "MX" | "BR" | "KR" | "IN" | "CN" | "TW" | "HK" | "AU" | "IL" | "ZA" | "PH" => (7.0, 1.0),
            "GB" | "DE" | "FR" | "ES" | "IT" | "NL" | "SE" | "NO" | "DK" | "FI" | "PL" | "RU" | "CH" | "AT" | "BE" => {
                (1.0, 4.0)
            }
            _ => (1.0, 1.0),
        };
        let o = vm.new_plain();
        vm.roots.push(o);
        put_n(vm, o, "firstDay", first);
        let w = vm.array_from(&[Value::smi(6), Value::smi(7)]);
        put(vm, o, "weekend", w);
        put_n(vm, o, "minimalDays", min);
        vm.roots.pop();
        Ok(o)
    });
}
