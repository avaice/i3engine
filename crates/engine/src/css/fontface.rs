// @font-face の項目（CSS Fonts 4）を、使う形にする
use alloc::borrow::Cow;
use alloc::string::String;
use alloc::vec::Vec;

use super::sheet::StyleSheets;

/// font-style
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum FaceStyle {
    Normal,
    Italic,
    Oblique,
}

/// font-display
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum FontDisplay {
    Auto,
    Block,
    Swap,
    Fallback,
    Optional,
}

/// src の 1 つ
#[derive(Clone, PartialEq, Eq, Debug)]
pub enum FontSrc {
    /// url()。URL は書かれていたまま（解決は呼び出し側）。format は format() の最初の値（小文字）
    Url { url: String, format: Option<String> },
    /// local()
    Local(String),
}

/// 使える @font-face 1 つ
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct FontFaceRule {
    /// font-family（小文字にしたもの）
    pub family: String,
    pub src: Vec<FontSrc>,
    /// font-weight の範囲（1〜1000）。(0, 0) は auto
    pub weight: (u16, u16),
    pub style: FaceStyle,
    /// unicode-range（両端を含む）。書かれていなければ全部
    pub ranges: Vec<(u32, u32)>,
    pub display: FontDisplay,
    /// font-variation-settings の (軸の名前, 16.16 の値)
    pub variations: Vec<(u32, i32)>,
    /// font-feature-settings の (機能の名前, 値)
    pub features: Vec<(u32, i32)>,
}

// 括弧と引用符の外にあるカンマで分ける
fn split_top(s: &str) -> Vec<&str> {
    let (mut out, mut depth, mut quote, mut from) = (Vec::new(), 0i32, None::<char>, 0usize);
    let mut escaped = false;
    for (i, c) in s.char_indices() {
        if escaped {
            escaped = false;
            continue;
        }
        match (quote, c) {
            (_, '\\') => escaped = true,
            (Some(q), c) if c == q => quote = None,
            (Some(_), _) => {}
            (None, '"' | '\'') => quote = Some(c),
            (None, '(') => depth += 1,
            (None, ')') => depth -= 1,
            (None, ',') if depth == 0 => {
                out.push(&s[from..i]);
                from = i + 1;
            }
            _ => {}
        }
    }
    out.push(&s[from..]);
    out
}

// \ の後を読んで、指している文字を返す
fn escape(chars: &mut core::str::Chars) -> Option<char> {
    let first = chars.next().filter(|&c| c != '\n')?;
    if !first.is_ascii_hexdigit() {
        return Some(first);
    }
    let mut code = first.to_digit(16)?;
    for _ in 0..5 {
        let Some(d) = chars.clone().next().and_then(|c| c.to_digit(16)) else { break };
        code = code << 4 | d;
        chars.next();
    }
    if chars.clone().next().is_some_and(|c| c.is_ascii_whitespace()) {
        chars.next();
    }
    Some(char::from_u32(code).filter(|&c| c != '\0').unwrap_or('\u{FFFD}'))
}

// 注釈を空白にする（引用符と url() の中はそのまま）
fn uncomment(s: &str) -> Cow<'_, str> {
    if !s.contains("/*") {
        return Cow::Borrowed(s);
    }
    let mut out = String::with_capacity(s.len());
    let (mut quote, mut url) = (None::<char>, false);
    let mut chars = s.char_indices();
    while let Some((i, c)) = chars.next() {
        if quote.is_none() && !url && s[i..].starts_with("/*") {
            let end = s[i + 2..].find("*/").map_or(s.len(), |n| i + n + 4);
            out.push(' ');
            return Cow::Owned(out + &uncomment(&s[end..]));
        }
        out.push(c);
        match c {
            '\\' => out.extend(chars.next().map(|(_, c)| c)),
            '"' | '\'' if !url => quote = if quote == Some(c) { None } else { quote.or(Some(c)) },
            '(' if quote.is_none() => {
                let name = out.len() - 1;
                let next = s[i + 1..].trim_start().chars().next();
                url = name >= 3 && out.get(name - 3..name).is_some_and(|f| f.eq_ignore_ascii_case("url")) && !matches!(next, Some('"' | '\''));
            }
            ')' if quote.is_none() => url = false,
            _ => {}
        }
    }
    Cow::Owned(out)
}

// 識別子の並びを、空白 1 つでつないだ名前にする
fn idents(s: &str) -> String {
    let mut out = String::new();
    let mut gap = false;
    let mut chars = s.chars();
    while let Some(c) = chars.next() {
        if c.is_ascii_whitespace() {
            gap = true;
            continue;
        }
        if core::mem::take(&mut gap) && !out.is_empty() {
            out.push(' ');
        }
        if c == '\\' {
            out.extend(escape(&mut chars));
        } else {
            out.push(c);
        }
    }
    out
}

// "..." / '...' / 括弧の中の語を、引用符を外して返す
fn unquote(s: &str) -> Option<String> {
    let s = s.trim();
    let first = s.chars().next()?;
    if first == '"' || first == '\'' {
        let inner = s[1..].strip_suffix(first)?;
        let mut out = String::new();
        let mut chars = inner.chars();
        while let Some(c) = chars.next() {
            if c == '\\' {
                out.extend(escape(&mut chars));
            } else {
                out.push(c);
            }
        }
        Some(out)
    } else {
        Some(s.into())
    }
}

// "name(...)" の中身
fn func<'a>(s: &'a str, name: &str) -> Option<&'a str> {
    let s = s.trim_start();
    let head = s.get(..name.len())?;
    if !head.eq_ignore_ascii_case(name) {
        return None;
    }
    let rest = s[name.len()..].strip_prefix('(')?;
    // 対応する閉じ括弧まで（引用符の中は飛ばす）
    let mut quote = None::<char>;
    let mut depth = 1;
    let mut escaped = false;
    for (i, c) in rest.char_indices() {
        if escaped { escaped = false; continue; }
        match (quote, c) {
            (_, '\\') => escaped = true,
            (Some(q), c) if c == q => quote = None,
            (Some(_), _) => {}
            (None, '"' | '\'') => quote = Some(c),
            (None, '(') => depth += 1,
            (None, ')') => {
                depth -= 1;
                if depth == 0 {
                    return Some(&rest[..i]);
                }
            }
            _ => {}
        }
    }
    None
}

fn after<'a>(s: &'a str, name: &str) -> &'a str {
    // func() が返した中身の後ろ
    let s = s.trim_start();
    let rest = &s[name.len() + 1..];
    let inner = func(s, name).unwrap_or("");
    rest.get(inner.len() + 1..).unwrap_or("")
}

fn parse_src(value: &str) -> Vec<FontSrc> {
    let mut out = Vec::new();
    for item in split_top(value) {
        let item = item.trim();
        if let Some(inner) = func(item, "url") {
            let Some(url) = unquote(inner) else { continue };
            let mut format = None;
            let mut rest = after(item, "url");
            // format() と tech() が続く
            loop {
                rest = rest.trim_start();
                if let Some(f) = func(rest, "format") {
                    format = split_top(f).first().and_then(|v| unquote(v)).map(|v| v.to_ascii_lowercase());
                    rest = after(rest, "format");
                } else if func(rest, "tech").is_some() {
                    rest = after(rest, "tech");
                } else {
                    break;
                }
            }
            out.push(FontSrc::Url { url, format });
        } else if let Some(inner) = func(item, "local") {
            if let Some(name) = unquote(inner) {
                out.push(FontSrc::Local(name.trim().to_lowercase()));
            }
        }
    }
    out
}

fn weight_value(w: &str) -> Option<u16> {
    match w {
        "normal" => Some(400),
        "bold" => Some(700),
        _ => {
            let v: f32 = w.parse().ok()?;
            (1.0..=1000.0).contains(&v).then_some(v as u16)
        }
    }
}

fn parse_weight(value: &str) -> Option<(u16, u16)> {
    let lower = value.trim().to_ascii_lowercase();
    let mut it = lower.split_ascii_whitespace();
    let a = weight_value(it.next()?)?;
    let b = match it.next() {
        Some(w) => weight_value(w)?,
        None => a,
    };
    if it.next().is_some() {
        return None;
    }
    Some((a.min(b), a.max(b)))
}

fn parse_variations(value: &str) -> Option<Vec<(u32, i32)>> {
    if value.trim().eq_ignore_ascii_case("normal") {
        return Some(Vec::new());
    }
    split_top(value)
        .into_iter()
        .map(|v| {
            let v = v.trim();
            let tag: [u8; 4] = unquote(v.get(..6)?)?.as_bytes().try_into().ok()?;
            let n: f64 = v.get(6..)?.trim().parse().ok()?;
            Some((u32::from_be_bytes(tag), (n * 65536.0) as i32))
        })
        .collect()
}

fn parse_features(value: &str) -> Option<Vec<(u32, i32)>> {
    if value.trim().eq_ignore_ascii_case("normal") {
        return Some(Vec::new());
    }
    split_top(value)
        .into_iter()
        .map(|v| {
            let v = v.trim();
            let tag: [u8; 4] = unquote(v.get(..6)?)?.as_bytes().try_into().ok()?;
            let n = match v.get(6..)?.trim().to_ascii_lowercase().as_str() {
                "" | "on" => 1,
                "off" => 0,
                n => n.parse::<u16>().ok()? as i32,
            };
            Some((u32::from_be_bytes(tag), n))
        })
        .collect()
}

fn parse_style(value: &str) -> Option<FaceStyle> {
    let lower = value.trim().to_ascii_lowercase();
    let mut it = lower.split_ascii_whitespace();
    match it.next()? {
        "normal" if it.next().is_none() => Some(FaceStyle::Normal),
        "italic" if it.next().is_none() => Some(FaceStyle::Italic),
        "oblique" => Some(FaceStyle::Oblique),
        _ => None,
    }
}

fn parse_ranges(value: &str) -> Option<Vec<(u32, u32)>> {
    let mut out = Vec::new();
    for item in split_top(value) {
        let item = item.trim();
        let body = item.strip_prefix("U+").or_else(|| item.strip_prefix("u+"))?;
        let (lo, hi) = if body.contains('?') {
            (u32::from_str_radix(&body.replace('?', "0"), 16).ok()?, u32::from_str_radix(&body.replace('?', "F"), 16).ok()?)
        } else if let Some((a, b)) = body.split_once('-') {
            (u32::from_str_radix(a, 16).ok()?, u32::from_str_radix(b, 16).ok()?)
        } else {
            let v = u32::from_str_radix(body, 16).ok()?;
            (v, v)
        };
        if body.len() > 14 || hi > 0x10FFFF || lo > hi {
            // 範囲として正しくないものは、その項目だけ捨てる
            continue;
        }
        out.push((lo, hi));
    }
    (!out.is_empty()).then_some(out)
}

impl StyleSheets {
    /// 使える @font-face の規則（family と src があるもの）。書かれた順
    pub fn font_face_rules(&self) -> Vec<FontFaceRule> {
        let mut rules = Vec::new();
        for face in self.font_faces() {
            let mut family = None;
            let mut src = None;
            let (mut variations, mut features) = (Vec::new(), Vec::new());
            let mut weight = (0, 0);
            let mut style = FaceStyle::Normal;
            let mut ranges = Vec::new();
            let mut display = FontDisplay::Auto;
            for d in face {
                let value = &*uncomment(d.value);
                match d.name.to_ascii_lowercase().as_str() {
                    "font-family" => {
                        // 引用符つきの 1 つの名前か、識別子の並び
                        let v = value.trim();
                        family = if v.starts_with(['"', '\'']) {
                            unquote(v)
                        } else {
                            Some(idents(v))
                        }
                        .map(|f| f.trim().to_lowercase())
                        .filter(|f| !f.is_empty());
                    }
                    "src" => {
                        let list = parse_src(value);
                        src = (!list.is_empty()).then_some(list);
                    }
                    "font-weight" => {
                        if value.trim().eq_ignore_ascii_case("auto") {
                            weight = (0, 0);
                        } else if let Some(w) = parse_weight(value) {
                            weight = w;
                        }
                    }
                    "font-style" => {
                        if let Some(s) = parse_style(value) {
                            style = s;
                        }
                    }
                    "unicode-range" => {
                        if let Some(r) = parse_ranges(value) {
                            ranges = r;
                        }
                    }
                    "font-feature-settings" => {
                        if let Some(v) = parse_features(value) {
                            features = v;
                        }
                    }
                    "font-variation-settings" => {
                        if let Some(v) = parse_variations(value) {
                            variations = v;
                        }
                    }
                    "font-display" => {
                        display = match value.trim().to_ascii_lowercase().as_str() {
                            "auto" => FontDisplay::Auto,
                            "block" => FontDisplay::Block,
                            "swap" => FontDisplay::Swap,
                            "fallback" => FontDisplay::Fallback,
                            "optional" => FontDisplay::Optional,
                            _ => display,
                        };
                    }
                    _ => {}
                }
            }
            if let (Some(family), Some(src)) = (family, src) {
                rules.push(FontFaceRule { family, src, weight, style, ranges, display, variations, features });
            }
        }
        rules
    }
}
