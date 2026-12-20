//! import maps（HTML の「import maps」）: 解析・合成・指定子の解決
//!
//! 指定子の写像は、鍵の UTF-16 の順の降順（長い接頭辞が先に当たるように）で持つ。

use alloc::collections::BTreeSet;
use alloc::string::String;
use alloc::vec::Vec;
use core::cmp::Ordering;

use i3engine_js::{Value, Vm, R};

use crate::url::Url;

/// 指定子 → URL（None は null。解決すると TypeError）
type SpecMap = Vec<(String, Option<String>)>;

#[derive(Default)]
pub(crate) struct ImportMap {
    imports: SpecMap,
    scopes: Vec<(String, SpecMap)>,
    integrity: Vec<(String, String)>,
}

/// 解決済みモジュールの集合の要素（基準 URL・正規化した指定子・それが URL か特別なスキームか）
#[derive(PartialEq, Eq, PartialOrd, Ord)]
pub(crate) struct Resolved {
    base: String,
    specifier: String,
    /// 指定子が URL として解釈できなかった、または特別な URL だった
    url_null_or_special: bool,
}

// ---- JSON ----

/// JSON.parse の結果を、この解析に要るぶんだけ Rust の木にしたもの
enum Json {
    Null,
    Other,
    Str(String),
    Arr,
    Obj(Vec<(String, Json)>),
}

/// エンジンの JSON.parse の結果を木にする（ページの JSON.parse には頼らない。鍵は列挙の順）
fn to_tree(vm: &mut Vm, v: Value, depth: u32) -> R<Json> {
    if v == Value::NULL {
        return Ok(Json::Null);
    }
    if vm.is_string(v) {
        return Ok(Json::Str(vm.to_rust_string(v)?));
    }
    if !vm.heap_is_object(v) {
        return Ok(Json::Other);
    }
    if vm.is_array(v) {
        return Ok(Json::Arr);
    }
    let keys = vm.own_keys(v)?;
    vm.roots.push(keys);
    let n = vm.array_len(keys);
    let mut out = Vec::new();
    let mut res = Ok(());
    for i in 0..n {
        let k = vm.array_get(keys, i);
        if vm.is_symbol(k) {
            continue;
        }
        let r = (|| -> R<(String, Json)> {
            let name = vm.to_rust_string(k)?;
            let val = vm.get(v, k, v)?;
            Ok((name, to_tree(vm, val, depth + 1)?))
        })();
        match r {
            Ok(kv) => out.push(kv),
            Err(e) => {
                res = Err(e);
                break;
            }
        }
    }
    vm.roots.pop();
    res.map(|_| Json::Obj(out))
}

// ---- 解析 ----

fn utf16_cmp(a: &str, b: &str) -> Ordering {
    a.encode_utf16().cmp(b.encode_utf16())
}

/// URL 風の指定子（/ ./ ../ で始まるか、絶対 URL）
pub(crate) fn parse_url_like(spec: &str, base: Option<&Url>) -> Option<Url> {
    if spec.starts_with('/') || spec.starts_with("./") || spec.starts_with("../") {
        let base = base?;
        return Url::parse(spec, Some(base));
    }
    Url::parse(spec, None)
}

fn sort_desc(m: &mut SpecMap) {
    m.sort_by(|a, b| utf16_cmp(&b.0, &a.0));
}

fn normalize_map(obj: &[(String, Json)], base: &Url) -> SpecMap {
    let mut out: SpecMap = Vec::new();
    for (key, v) in obj {
        let nk = match parse_url_like(key, Some(base)) {
            Some(u) => u.href(),
            None => key.clone(),
        };
        if nk.is_empty() {
            continue;
        }
        let addr = match v {
            Json::Str(s) => parse_url_like(s, Some(base)).map(|u| u.href()),
            _ => None,
        };
        let addr = match addr {
            Some(a) if nk.ends_with('/') && !a.ends_with('/') => None,
            a => a,
        };
        match out.iter_mut().find(|(k, _)| *k == nk) {
            Some(e) => e.1 = addr,
            None => out.push((nk, addr)),
        }
    }
    sort_desc(&mut out);
    out
}

/// import map の文字列を解析する。失敗は "SyntaxError: ..." か "TypeError: ..."
pub(crate) fn parse(vm: &mut Vm, text: &str, base: &Url) -> Result<ImportMap, String> {
    let s = vm.new_str(text);
    vm.roots.push(s);
    let parsed = i3engine_js::builtins::json::parse_text(vm, s);
    vm.roots.pop();
    let parsed = parsed.map_err(|e| vm.error_text(e))?;
    vm.roots.push(parsed);
    let tree = to_tree(vm, parsed, 0);
    vm.roots.pop();
    let json = tree.map_err(|e| vm.error_text(e))?;
    let Json::Obj(top) = json else { return Err(String::from("TypeError: The import map must be a JSON object")) };
    let mut map = ImportMap::default();
    for (k, v) in &top {
        match k.as_str() {
            "imports" => match v {
                Json::Obj(o) => map.imports = normalize_map(o, base),
                _ => return Err(String::from("TypeError: The \"imports\" of an import map must be an object")),
            },
            "scopes" => {
                let Json::Obj(scopes) = v else { return Err(String::from("TypeError: The \"scopes\" of an import map must be an object")) };
                for (prefix, sv) in scopes {
                    let Json::Obj(o) = sv else { return Err(String::from("TypeError: A scope of an import map must be an object")) };
                    let Some(u) = Url::parse(prefix, Some(base)) else { continue };
                    let key = u.href();
                    let m = normalize_map(o, base);
                    match map.scopes.iter_mut().find(|(k, _)| *k == key) {
                        Some(e) => e.1 = m,
                        None => map.scopes.push((key, m)),
                    }
                }
                map.scopes.sort_by(|a, b| utf16_cmp(&b.0, &a.0));
            }
            "integrity" => {
                let Json::Obj(o) = v else { return Err(String::from("TypeError: The \"integrity\" of an import map must be an object")) };
                for (key, iv) in o {
                    let Some(u) = parse_url_like(key, Some(base)) else { continue };
                    let Json::Str(s) = iv else { continue };
                    let k = u.href();
                    match map.integrity.iter_mut().find(|(n, _)| *n == k) {
                        Some(e) => e.1 = s.clone(),
                        None => map.integrity.push((k, s.clone())),
                    }
                }
            }
            _ => {}
        }
    }
    Ok(map)
}

// ---- 合成 ----

fn matches_record(key: &str, r: &Resolved) -> bool {
    key == r.specifier || (key.ends_with('/') && r.specifier.starts_with(key) && r.url_null_or_special)
}

impl ImportMap {
    /// 新しい import map を合成する。imports の落とし方は WPT の already-resolved-dropped に合わせ、
    /// 「同じ指定子」か「末尾が / の鍵で解決済みの指定子がそれで始まる」とした。（すでに解決した指定子に効く項目は捨てる。衝突は先にあるほうを残す）
    pub(crate) fn merge(&mut self, mut new: ImportMap, resolved: &BTreeSet<Resolved>) {
        for (prefix, m) in new.scopes.iter_mut() {
            for r in resolved.iter() {
                if r.base == *prefix || (prefix.ends_with('/') && r.base.starts_with(prefix.as_str())) {
                    m.retain(|(k, _)| !matches_record(k, r));
                }
            }
        }
        for (prefix, m) in new.scopes {
            match self.scopes.iter_mut().find(|(k, _)| *k == prefix) {
                Some(e) => {
                    for (k, v) in m {
                        if !e.1.iter().any(|(n, _)| *n == k) {
                            e.1.push((k, v));
                        }
                    }
                    sort_desc(&mut e.1);
                }
                None => self.scopes.push((prefix, m)),
            }
        }
        self.scopes.sort_by(|a, b| utf16_cmp(&b.0, &a.0));
        for (k, v) in new.integrity {
            if !self.integrity.iter().any(|(n, _)| *n == k) {
                self.integrity.push((k, v));
            }
        }
        for r in resolved.iter() {
            new.imports.retain(|(k, _)| !matches_record(k, r));
        }
        for (k, v) in new.imports {
            if !self.imports.iter().any(|(n, _)| *n == k) {
                self.imports.push((k, v));
            }
        }
        sort_desc(&mut self.imports);
    }

    /// 解決の結果の URL に対する integrity（なければ空）
    pub(crate) fn integrity_of(&self, url: &str) -> &str {
        self.integrity.iter().find(|(k, _)| k == url).map(|(_, v)| v.as_str()).unwrap_or("")
    }
}

// ---- 解決 ----

/// 指定子の写像で引く。Ok(None) は当たらなかった、Err は TypeError の文
fn match_map(spec: &str, as_url: Option<&Url>, map: &SpecMap) -> Result<Option<String>, String> {
    let special = as_url.is_none_or(Url::is_special);
    for (key, value) in map {
        if key == spec {
            return match value {
                Some(v) => Ok(Some(v.clone())),
                None => Err(alloc::format!("TypeError: Blocked by a null entry in the import map for '{}'", key)),
            };
        }
        if key.ends_with('/') && spec.starts_with(key.as_str()) && special {
            let Some(v) = value else { return Err(alloc::format!("TypeError: Blocked by a null entry in the import map for '{}'", key)) };
            if !v.ends_with('/') {
                return Err(String::from("TypeError: Invalid import map address"));
            }
            let after = &spec[key.len()..];
            let Some(base) = Url::parse(v, None) else { return Err(String::from("TypeError: Invalid import map address")) };
            let Some(u) = Url::parse(after, Some(&base)) else { return Err(alloc::format!("TypeError: Failed to resolve '{}'", spec)) };
            let href = u.href();
            if !href.starts_with(v.as_str()) {
                return Err(alloc::format!("TypeError: '{}' backtracks above the import map address", spec));
            }
            return Ok(Some(href));
        }
    }
    Ok(None)
}

/// モジュール指定子を解決する。base は参照元の基準 URL（文字列）。
/// resolved には、解決した (基準・指定子) を足す
pub(crate) fn resolve(map: &ImportMap, resolved: &mut BTreeSet<Resolved>, spec: &str, base: &str) -> Result<String, String> {
    let base_url = Url::parse(base, None);
    let as_url = parse_url_like(spec, base_url.as_ref());
    let normalized = match &as_url {
        Some(u) => u.href(),
        None => String::from(spec),
    };
    let record = Resolved {
        base: String::from(base),
        specifier: normalized.clone(),
        url_null_or_special: as_url.as_ref().is_none_or(Url::is_special),
    };
    for (prefix, m) in &map.scopes {
        if base == prefix || (prefix.ends_with('/') && base.starts_with(prefix.as_str())) {
            if let Some(r) = match_map(&normalized, as_url.as_ref(), m)? {
                resolved.insert(record);
                return Ok(r);
            }
        }
    }
    if let Some(r) = match_map(&normalized, as_url.as_ref(), &map.imports)? {
        resolved.insert(record);
        return Ok(r);
    }
    match as_url {
        Some(u) => {
            resolved.insert(record);
            Ok(u.href())
        }
        None => Err(alloc::format!("TypeError: Failed to resolve module specifier '{}'", spec)),
    }
}
