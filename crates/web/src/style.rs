//! CSSStyleDeclaration: el.style（インラインスタイル）と getComputedStyle
//!
//! el.style は exotic な Host オブジェクト [TAG_STYLE][要素のラッパー]。中身は持たず、毎回 style 属性を読む
//! （属性といつも同じになる）。書くときは宣言を並べ直して style 属性に書き戻す。
//! ショートハンドは、分け方を知っているもの（SHORTHANDS）だけ個別のプロパティに分けて読み書きする。
//! 計算済みスタイルは [TAG_COMPUTED][要素のラッパー][疑似要素の文字列] で、値は Embedder に聞く。

use alloc::string::String;
use alloc::vec::Vec;
use core::cmp::Ordering;
use core::fmt::Write;

use engine::{NodeId, NodeKind, QuirksMode, names};
use i3engine_js::builtins::{accessor, arg, method};
use i3engine_js::shape::{EXOTIC, ObjKind};
use i3engine_js::{R, Value, Vm};

use crate::binding::{iface, js_str, node_of, proto, str_arg, wrap};
use crate::cssprops::{ALIASES, PROPS};
use crate::exotic::{self, Handlers, HOST_INDEXED_GETTER, HOST_PROTO_NAMES};
use crate::lists::cached;
use crate::page;

pub const TAG_STYLE: i32 = 40;
pub const TAG_COMPUTED: i32 = 41;
const CACHE_STYLE: u8 = 11;

// ---- プロパティの名前 ----

/// 表の名前（小文字）と、探す名前（大文字小文字を問わない）を比べる
fn cmp_ci(table: &str, name: &str) -> Ordering {
    let (x, y) = (table.as_bytes(), name.as_bytes());
    for i in 0..x.len().min(y.len()) {
        let c = x[i].cmp(&y[i].to_ascii_lowercase());
        if c != Ordering::Equal {
            return c;
        }
    }
    x.len().cmp(&y.len())
}

/// CSS のプロパティ名（大文字小文字は問わない）→ 表の名前。別名は本来の名前にする
pub(crate) fn lookup(name: &str) -> Option<&'static str> {
    if let Ok(i) = PROPS.binary_search_by(|p| cmp_ci(p, name)) {
        return Some(PROPS[i]);
    }
    ALIASES.binary_search_by(|(a, _)| cmp_ci(a, name)).ok().map(|i| ALIASES[i].1)
}

/// JS のプロパティ名（backgroundColor・background-color・cssFloat・webkitTransform）→ CSS の名前
fn key_name(vm: &mut Vm, key: Value) -> Option<&'static str> {
    if key.is_smi() || !vm.is_string(key) {
        return None;
    }
    let mut k = [0u8; 48];
    let n = {
        let c = vm.chars(key);
        let n = c.len();
        if n == 0 || n > k.len() {
            return None;
        }
        for (i, slot) in k.iter_mut().enumerate().take(n) {
            let u = c.at(i);
            if u >= 0x80 {
                return None;
            }
            *slot = u as u8;
        }
        n
    };
    let k = &k[..n];
    if k == b"cssFloat" {
        return Some("float");
    }
    if k.contains(&b'-') {
        // style['background-color']（小文字だけ）
        if k.iter().any(|b| b.is_ascii_uppercase()) {
            return None;
        }
        return lookup(core::str::from_utf8(k).ok()?);
    }
    let mut out = [0u8; 100];
    let mut m = 0;
    let mut rest = k;
    if (k.starts_with(b"webkit") || k.starts_with(b"Webkit")) && k.len() > 6 && k[6].is_ascii_uppercase() {
        out[..7].copy_from_slice(b"-webkit");
        m = 7;
        rest = &k[6..];
    }
    for &b in rest {
        if b.is_ascii_uppercase() {
            out[m] = b'-';
            out[m + 1] = b.to_ascii_lowercase();
            m += 2;
        } else {
            out[m] = b;
            m += 1;
        }
    }
    lookup(core::str::from_utf8(&out[..m]).ok()?)
}

// ---- 値 ----

/// 長さを取るプロパティ（単位のない 0 を 0px にし、0 以外の単位のない数を受け付けない）
const LENGTHS: &[&str] = &[
    "block-size", "border-bottom-left-radius", "border-bottom-right-radius", "border-bottom-width", "border-left-width",
    "border-right-width", "border-top-left-radius", "border-top-right-radius", "border-top-width", "bottom", "column-gap",
    "flex-basis", "font-size", "height", "inline-size", "inset-block-end", "inset-block-start", "inset-inline-end",
    "inset-inline-start", "left", "letter-spacing", "margin-block-end", "margin-block-start", "margin-bottom",
    "margin-inline-end", "margin-inline-start", "margin-left", "margin-right", "margin-top", "max-block-size", "max-height",
    "max-inline-size", "max-width", "min-block-size", "min-height", "min-inline-size", "min-width", "outline-offset",
    "outline-width", "padding-block-end", "padding-block-start", "padding-bottom", "padding-inline-end",
    "padding-inline-start", "padding-left", "padding-right", "padding-top", "right", "row-gap", "text-indent", "top",
    "width", "word-spacing",
];

/// 名前の大文字小文字を保つプロパティ（値が識別子 1 つでも小文字にしない）
const CASE_KEPT: &[&str] = &[
    "anchor-name", "animation-name", "container-name", "content", "counter-increment", "counter-reset", "counter-set",
    "font-family", "font-feature-settings", "grid-area", "grid-column-end", "grid-column-start", "grid-row-end",
    "grid-row-start", "grid-template-areas", "position-anchor", "quotes", "scroll-timeline-name", "transition-property",
    "view-timeline-name", "view-transition-name", "will-change",
];

fn is_length_prop(p: &str) -> bool {
    LENGTHS.binary_search(&p).is_ok()
}

/// 単位のない数（"12"、"-0.5"）
fn is_plain_number(s: &str) -> bool {
    let b = s.as_bytes();
    let mut i = 0;
    if i < b.len() && (b[i] == b'+' || b[i] == b'-') {
        i += 1;
    }
    let mut digits = 0;
    let mut dot = false;
    while i < b.len() {
        match b[i] {
            b'0'..=b'9' => digits += 1,
            b'.' if !dot => dot = true,
            _ => return false,
        }
        i += 1;
    }
    digits > 0
}

/// 数か、数になる計算関数
fn is_number(s: &str) -> bool {
    is_plain_number(s) || s.ends_with(')') && accepted("flex-grow", s) == 1
}

fn is_zero(s: &str) -> bool {
    is_plain_number(s) && s.bytes().all(|b| matches!(b, b'0' | b'.' | b'+' | b'-'))
}

/// 長さの成分。単位のない 0 は 0px。0 以外の単位のない数は互換モードでだけ px にする
fn len_comp(t: &str, quirks: bool) -> Option<String> {
    if is_plain_number(t) {
        if is_zero(t) {
            return Some(String::from("0px"));
        }
        if quirks {
            let mut s = String::from(t);
            s.push_str("px");
            return Some(s);
        }
        return None;
    }
    Some(String::from(t))
}

fn is_ident(s: &str) -> bool {
    let b = s.as_bytes();
    !b.is_empty() && (b[0].is_ascii_alphabetic() || b[0] == b'-' || b[0] == b'_') && b.iter().all(|c| c.is_ascii_alphanumeric() || *c == b'-' || *c == b'_')
}

/// 括弧と引用符が釣り合い、最上位に ; ! { } がないか
fn valid_value(v: &str) -> bool {
    let mut depth = 0i32;
    let mut quote = 0u8;
    let b = v.as_bytes();
    let mut i = 0;
    while i < b.len() {
        let c = b[i];
        if quote != 0 {
            if c == b'\\' {
                i += 1;
            } else if c == quote {
                quote = 0;
            }
        } else {
            match c {
                b'"' | b'\'' => quote = c,
                b'(' | b'[' => depth += 1,
                b')' | b']' => {
                    depth -= 1;
                    if depth < 0 {
                        return false;
                    }
                }
                b';' | b'!' | b'{' | b'}' if depth == 0 => return false,
                _ => {}
            }
        }
        i += 1;
    }
    depth == 0 && quote == 0
}

fn hex(c: u8) -> Option<u8> {
    match c {
        b'0'..=b'9' => Some(c - b'0'),
        b'a'..=b'f' => Some(c - b'a' + 10),
        b'A'..=b'F' => Some(c - b'A' + 10),
        _ => None,
    }
}

/// #rgb・#rgba・#rrggbb・#rrggbbaa（# のあと）
fn hex_color(h: &str) -> Option<[u8; 4]> {
    let b = h.as_bytes();
    let mut v = [0u8; 8];
    for (i, &c) in b.iter().enumerate().take(8) {
        v[i] = hex(c)?;
    }
    match b.len() {
        3 | 4 => {
            let a = if b.len() == 4 { v[3] * 17 } else { 255 };
            Some([v[0] * 17, v[1] * 17, v[2] * 17, a])
        }
        6 | 8 => {
            let a = if b.len() == 8 { v[6] * 16 + v[7] } else { 255 };
            Some([v[0] * 16 + v[1], v[2] * 16 + v[3], v[4] * 16 + v[5], a])
        }
        _ => None,
    }
}

/// 0〜1 の小数を Chrome と同じ桁で（2 桁で 8 ビットに戻せれば 2 桁、だめなら 3 桁）
fn push_alpha(out: &mut String, a: u8) {
    let x = a as f64 / 255.0;
    let r2 = (x * 100.0 + 0.5) as i64;
    let v = if ((r2 as f64 / 100.0) * 255.0 + 0.5) as i64 == a as i64 { r2 as f64 / 100.0 } else { ((x * 1000.0 + 0.5) as i64) as f64 / 1000.0 };
    let _ = write!(out, "{}", v);
}

fn push_rgb(out: &mut String, c: [u8; 4]) {
    if c[3] == 255 {
        let _ = write!(out, "rgb({}, {}, {})", c[0], c[1], c[2]);
    } else {
        let _ = write!(out, "rgba({}, {}, {}, ", c[0], c[1], c[2]);
        push_alpha(out, c[3]);
        out.push(')');
    }
}

/// 数と単位（"+.5em"、"-0px"、"1.50%"）を、CSSOM の書き方（先頭の 0、余分な 0 や + を落とす、-0 は 0）にする。数でなければ None
fn canon_number(tok: &str) -> Option<String> {
    let b = tok.as_bytes();
    let mut i = 0;
    if i < b.len() && (b[i] == b'+' || b[i] == b'-') {
        i += 1;
    }
    let ds = i;
    while i < b.len() && b[i].is_ascii_digit() {
        i += 1;
    }
    let mut digits = i - ds;
    if i < b.len() && b[i] == b'.' {
        i += 1;
        let fs = i;
        while i < b.len() && b[i].is_ascii_digit() {
            i += 1;
        }
        if i == fs {
            return None;
        }
        digits += i - fs;
    }
    if digits == 0 {
        return None;
    }
    let num_end = i;
    if i < b.len() && (b[i] == b'e' || b[i] == b'E') && i + 1 < b.len() {
        // 指数（1e3）。単位の e と見分ける: 指数は数字が続くときだけ
        let mut j = i + 1;
        if b[j] == b'+' || b[j] == b'-' {
            j += 1;
        }
        let es = j;
        while j < b.len() && b[j].is_ascii_digit() {
            j += 1;
        }
        if j > es {
            i = j;
        }
    }
    let num_end = if i > num_end { i } else { num_end };
    let unit = &tok[num_end..];
    if !(unit.is_empty() || unit == "%" || unit.bytes().all(|c| c.is_ascii_alphabetic())) {
        return None;
    }
    let v: f64 = tok[..num_end].parse().ok()?;
    if !v.is_finite() {
        return None;
    }
    let mut out = String::new();
    let v = if v == 0.0 { 0.0 } else { v };
    if v.abs() >= 1e9 || v == (v as i64) as f64 {
        let _ = write!(out, "{}", v as i64);
    } else {
        let r = ((v * 1e6 + if v >= 0.0 { 0.5 } else { -0.5 }) as i64) as f64 / 1e6;
        let _ = write!(out, "{}", if r == 0.0 { 0.0 } else { r });
    }
    out.push_str(unit);
    Some(out)
}

/// 空白をまとめ、カンマのあとに空白を 1 つ、括弧の内側の空白を落とし、#色を rgb() にする
fn tidy(v: &str, out: &mut String) {
    let b = v.as_bytes();
    let mut i = 0;
    let mut space = false;
    let start = out.len();
    while i < b.len() {
        let c = b[i];
        match c {
            b' ' | b'\t' | b'\n' | b'\r' | b'\x0c' => {
                space = true;
                i += 1;
            }
            b'"' | b'\'' => {
                if space && out.len() > start {
                    out.push(' ');
                }
                space = false;
                let s = i;
                i += 1;
                while i < b.len() && b[i] != c {
                    if b[i] == b'\\' {
                        i += 1;
                    }
                    i += 1;
                }
                i = (i + 1).min(b.len());
                if c == b'\'' && i >= s + 2 && b[i - 1] == b'\'' {
                    // 'x' は "x" に（中の " は \" にする）
                    out.push('"');
                    let inner = &v[s + 1..i - 1];
                    let mut esc = false;
                    for ch in inner.chars() {
                        if esc {
                            out.push(ch);
                            esc = false;
                        } else if ch == '\\' {
                            out.push(ch);
                            esc = true;
                        } else if ch == '"' {
                            out.push_str("\\\"");
                        } else {
                            out.push(ch);
                        }
                    }
                    out.push('"');
                } else {
                    out.push_str(&v[s..i]);
                }
            }
            b',' => {
                out.push(',');
                space = true;
                i += 1;
            }
            b'(' => {
                out.push('(');
                space = false;
                i += 1;
                // url( は中身をそのまま
                let before = &out.as_bytes()[..out.len() - 1];
                if before.len() >= 3 && before[before.len() - 3..].eq_ignore_ascii_case(b"url") {
                    let s = i;
                    while i < b.len() && b[i] != b')' {
                        i += 1;
                    }
                    // url("…") の形にそろえる
                    let mut u = v[s..i].trim();
                    if u.len() >= 2 && (u.starts_with('"') && u.ends_with('"') || u.starts_with('\'') && u.ends_with('\'')) {
                        u = &u[1..u.len() - 1];
                    }
                    out.push('"');
                    let mut esc = false;
                    for ch in u.chars() {
                        if !esc && ch == '\\' {
                            esc = true;
                            continue;
                        }
                        esc = false;
                        if ch == '"' || ch == '\\' {
                            out.push('\\');
                        }
                        out.push(ch);
                    }
                    out.push('"');
                }
                while i < b.len() && matches!(b[i], b' ' | b'\t' | b'\n' | b'\r' | b'\x0c') {
                    i += 1;
                }
            }
            b')' => {
                out.push(')');
                space = false;
                i += 1;
            }
            _ => {
                if space && out.len() > start {
                    out.push(' ');
                }
                space = false;
                let s = i;
                while i < b.len() && !matches!(b[i], b' ' | b'\t' | b'\n' | b'\r' | b'\x0c' | b',' | b'(' | b')' | b'"' | b'\'') {
                    i += 1;
                }
                let tok = &v[s..i];
                match tok.strip_prefix('#').and_then(hex_color) {
                    Some(rgb) if i >= b.len() || b[i] != b'(' => push_rgb(out, rgb),
                    _ => match canon_number(tok) {
                        Some(n) if i >= b.len() || b[i] != b'(' => out.push_str(&n),
                        _ => out.push_str(tok),
                    },
                }
            }
        }
    }
}

/// 値を整えて out に足す（ショートハンドはそのまま）。正しくなければ false
fn normalize(prop: &str, v: &str, quirks: bool, out: &mut String) -> bool {
    let v = v.trim();
    if prop.starts_with("--") {
        out.push_str(v);
        return true;
    }
    if v.is_empty() || !valid_value(v) {
        return false;
    }
    if is_length_prop(prop) && is_plain_number(v) {
        return match len_comp(v, quirks) {
            Some(s) => {
                out.push_str(&s);
                true
            }
            None => false,
        };
    }
    if is_ident(v) && CASE_KEPT.binary_search(&prop).is_err() {
        out.extend(v.chars().map(|c| c.to_ascii_lowercase()));
        return true;
    }
    tidy(v, out);
    true
}

/// 最上位の空白で区切る（括弧と引用符の中は区切らない）。(始まり, 終わり)
fn tokens(v: &str) -> Vec<(usize, usize)> {
    let b = v.as_bytes();
    let mut out = Vec::new();
    let mut i = 0;
    while i < b.len() {
        while i < b.len() && b[i].is_ascii_whitespace() {
            i += 1;
        }
        if i >= b.len() {
            break;
        }
        let s = i;
        let mut depth = 0;
        let mut quote = 0u8;
        while i < b.len() {
            let c = b[i];
            if quote != 0 {
                if c == b'\\' {
                    i += 1;
                } else if c == quote {
                    quote = 0;
                }
            } else if c == b'"' || c == b'\'' {
                quote = c;
            } else if c == b'(' {
                depth += 1;
            } else if c == b')' {
                depth -= 1;
            } else if depth == 0 && c.is_ascii_whitespace() {
                break;
            }
            i += 1;
        }
        out.push((s, i.min(b.len())));
    }
    out
}

fn words(v: &str) -> Vec<&str> {
    tokens(v).into_iter().map(|(a, b)| &v[a..b]).collect()
}

/// 最上位の区切り文字で分ける
fn split_top(v: &str, sep: u8) -> Vec<&str> {
    let b = v.as_bytes();
    let mut out = Vec::new();
    let (mut depth, mut quote, mut s) = (0, 0u8, 0);
    for (i, &c) in b.iter().enumerate() {
        if quote != 0 {
            if c == quote {
                quote = 0;
            }
        } else if c == b'"' || c == b'\'' {
            quote = c;
        } else if c == b'(' {
            depth += 1;
        } else if c == b')' {
            depth -= 1;
        } else if depth == 0 && c == sep {
            out.push(v[s..i].trim());
            s = i + 1;
        }
    }
    out.push(v[s..].trim());
    out
}

fn is_lengthish(t: &str) -> bool {
    let b = t.as_bytes();
    if b.is_empty() {
        return false;
    }
    if b[0].is_ascii_digit() || ((b[0] == b'.' || b[0] == b'-' || b[0] == b'+') && b.len() > 1 && (b[1].is_ascii_digit() || b[1] == b'.')) {
        return true;
    }
    let l = t.to_ascii_lowercase();
    ["calc(", "min(", "max(", "clamp(", "var(", "env("].iter().any(|f| l.starts_with(f))
}

fn kw(t: &str, list: &[&str]) -> bool {
    list.iter().any(|k| t.eq_ignore_ascii_case(k))
}

const BORDER_STYLES: &[&str] = &["none", "hidden", "dotted", "dashed", "solid", "double", "groove", "ridge", "inset", "outset"];

// ---- ショートハンド ----

#[derive(Clone, Copy, PartialEq)]
enum Kind {
    Box4,
    Radius,
    Pair,
    FlexFlow,
    Side,
    Border,
    Background,
    BgPos,
    Font,
    Flex,
    WhiteSpace,
    TextWrap,
    ListStyle,
    TextDecoration,
    Transition,
    GridLanes,
}

pub(crate) struct Sh {
    name: &'static str,
    kind: Kind,
    longs: &'static [&'static str],
}

const fn sh(name: &'static str, kind: Kind, longs: &'static [&'static str]) -> Sh {
    Sh { name, kind, longs }
}

/// 分け方を知っているショートハンド
static SHORTHANDS: &[Sh] = &[
    sh("margin", Kind::Box4, &["margin-top", "margin-right", "margin-bottom", "margin-left"]),
    sh("padding", Kind::Box4, &["padding-top", "padding-right", "padding-bottom", "padding-left"]),
    sh("inset", Kind::Box4, &["top", "right", "bottom", "left"]),
    sh("border-width", Kind::Box4, &["border-top-width", "border-right-width", "border-bottom-width", "border-left-width"]),
    sh("border-style", Kind::Box4, &["border-top-style", "border-right-style", "border-bottom-style", "border-left-style"]),
    sh("border-color", Kind::Box4, &["border-top-color", "border-right-color", "border-bottom-color", "border-left-color"]),
    sh("border-radius", Kind::Radius, &["border-top-left-radius", "border-top-right-radius", "border-bottom-right-radius", "border-bottom-left-radius"]),
    sh("border-top", Kind::Side, &["border-top-width", "border-top-style", "border-top-color"]),
    sh("border-right", Kind::Side, &["border-right-width", "border-right-style", "border-right-color"]),
    sh("border-bottom", Kind::Side, &["border-bottom-width", "border-bottom-style", "border-bottom-color"]),
    sh("border-left", Kind::Side, &["border-left-width", "border-left-style", "border-left-color"]),
    sh("outline", Kind::Side, &["outline-width", "outline-style", "outline-color"]),
    sh(
        "border",
        Kind::Border,
        &[
            "border-top-width", "border-right-width", "border-bottom-width", "border-left-width", "border-top-style", "border-right-style",
            "border-bottom-style", "border-left-style", "border-top-color", "border-right-color", "border-bottom-color", "border-left-color",
            "border-image-source", "border-image-slice", "border-image-width", "border-image-outset", "border-image-repeat",
        ],
    ),
    sh(
        "background",
        Kind::Background,
        &[
            "background-image", "background-position-x", "background-position-y", "background-size", "background-repeat",
            "background-attachment", "background-origin", "background-clip", "background-color",
        ],
    ),
    sh("background-position", Kind::BgPos, &["background-position-x", "background-position-y"]),
    sh("font", Kind::Font, &["font-style", "font-variant", "font-weight", "font-stretch", "font-size", "line-height", "font-family"]),
    sh("flex", Kind::Flex, &["flex-grow", "flex-shrink", "flex-basis"]),
    sh("flex-flow", Kind::FlexFlow, &["flex-direction", "flex-wrap"]),
    sh("overflow", Kind::Pair, &["overflow-x", "overflow-y"]),
    sh("gap", Kind::Pair, &["row-gap", "column-gap"]),
    sh("place-content", Kind::Pair, &["align-content", "justify-content"]),
    sh("place-items", Kind::Pair, &["align-items", "justify-items"]),
    sh("place-self", Kind::Pair, &["align-self", "justify-self"]),
    sh("white-space", Kind::WhiteSpace, &["white-space-collapse", "text-wrap-mode"]),
    sh("text-wrap", Kind::TextWrap, &["text-wrap-mode", "text-wrap-style"]),
    sh("list-style", Kind::ListStyle, &["list-style-position", "list-style-image", "list-style-type"]),
    sh("text-decoration", Kind::TextDecoration, &["text-decoration-line", "text-decoration-thickness", "text-decoration-style", "text-decoration-color"]),
    sh("grid-lanes", Kind::GridLanes, &["grid-template-rows", "grid-template-columns", "grid-template-areas", "grid-lanes-direction"]),
    sh(
        "transition",
        Kind::Transition,
        &["transition-property", "transition-duration", "transition-timing-function", "transition-delay", "transition-behavior"],
    ),
];

pub(crate) fn shorthand(name: &str) -> Option<&'static Sh> {
    SHORTHANDS.iter().find(|s| s.name == name)
}

// 1 行の領域を、1 つずつ別の行にする
fn split_areas(v: &str) -> String {
    if !v.starts_with(['"', '\'']) {
        return s(v);
    }
    v.trim_matches(['"', '\'']).split_ascii_whitespace().map(|a| alloc::format!("\"{a}\"")).collect::<Vec<_>>().join(" ")
}

// 1 列の領域を 1 行にまとめる。2 列以上なら None
fn merge_areas(v: &str) -> Option<String> {
    if v == "none" {
        return Some(s(v));
    }
    let rows: Vec<&str> = words(v).iter().map(|r| r.trim_matches(['"', '\''])).map(str::trim).collect();
    (!rows.iter().any(|r| r.contains(char::is_whitespace))).then(|| alloc::format!("\"{}\"", rows.join(" ")))
}

// 2 つのキーワードを順不同で。省いた方は並びの先頭
fn two(all: &[&str], a: &[&str], b: &[&str]) -> Option<Vec<String>> {
    let (mut x, mut y) = (None, None);
    for t in all {
        if x.is_none() && kw(t, a) {
            x = Some(t.to_ascii_lowercase());
        } else if y.is_none() && kw(t, b) {
            y = Some(t.to_ascii_lowercase());
        } else {
            return None;
        }
    }
    (!all.is_empty()).then(|| alloc::vec![x.unwrap_or_else(|| s(a[0])), y.unwrap_or_else(|| s(b[0]))])
}

enum Exp {
    Vals(Vec<String>),
    /// 分けられない（そのまま 1 つの宣言として持つ）
    Raw,
    Invalid,
}

fn s(t: &str) -> String {
    String::from(t)
}

/// 1〜4 個 → 上右下左
fn box4<T: Clone>(v: &[T]) -> Option<[T; 4]> {
    Some(match v.len() {
        1 => [v[0].clone(), v[0].clone(), v[0].clone(), v[0].clone()],
        2 => [v[0].clone(), v[1].clone(), v[0].clone(), v[1].clone()],
        3 => [v[0].clone(), v[1].clone(), v[2].clone(), v[1].clone()],
        4 => [v[0].clone(), v[1].clone(), v[2].clone(), v[3].clone()],
        _ => return None,
    })
}

fn collapse4(v: &[&str]) -> String {
    let (t, r, b, l) = (v[0], v[1], v[2], v[3]);
    let mut out = s(t);
    if l != r {
        for x in [r, b, l] {
            out.push(' ');
            out.push_str(x);
        }
    } else if b != t {
        for x in [r, b] {
            out.push(' ');
            out.push_str(x);
        }
    } else if r != t {
        out.push(' ');
        out.push_str(r);
    }
    out
}

fn lengths(ws: &[&str], quirks: bool, check: bool) -> Option<Vec<String>> {
    ws.iter().map(|w| if check { len_comp(w, quirks) } else { Some(s(w)) }).collect()
}

fn time(t: &str) -> bool {
    let l = t.to_ascii_lowercase();
    (l.ends_with("ms") && is_plain_number(&l[..l.len() - 2])) || (l.ends_with('s') && is_plain_number(&l[..l.len() - 1]))
}

fn timing_fn(t: &str) -> bool {
    let l = t.to_ascii_lowercase();
    kw(t, &["ease", "linear", "ease-in", "ease-out", "ease-in-out", "step-start", "step-end"])
        || l.starts_with("cubic-bezier(")
        || l.starts_with("steps(")
        || l.starts_with("linear(")
}

fn position_kw(t: &str) -> bool {
    kw(t, &["left", "right", "top", "bottom", "center"])
}

/// background-position の 1〜2 個 → (x, y)
fn bg_pos(p: &[&str]) -> Option<(String, String)> {
    match p.len() {
        0 => None,
        1 => {
            if kw(p[0], &["top", "bottom"]) {
                Some((s("center"), s(p[0])))
            } else {
                Some((s(p[0]), s("center")))
            }
        }
        2 => {
            if kw(p[0], &["top", "bottom"]) || kw(p[1], &["left", "right"]) {
                Some((s(p[1]), s(p[0])))
            } else {
                Some((s(p[0]), s(p[1])))
            }
        }
        _ => Some((p[..2].join(" "), p[2..].join(" "))),
    }
}

/// 整えた値をショートハンドの成分に分ける（sh.longs と同じ順）
fn expand(sh: &Sh, v: &str, quirks: bool) -> Exp {
    let all = words(v);
    // CSS 全体のキーワードはすべての成分に
    if all.len() == 1 && kw(all[0], &["initial", "inherit", "unset", "revert", "revert-layer"]) {
        return Exp::Vals(sh.longs.iter().map(|_| s(all[0])).collect());
    }
    if v.to_ascii_lowercase().contains("var(") {
        return Exp::Raw;
    }
    let vals: Option<Vec<String>> = match sh.kind {
        Kind::Box4 => {
            let check = is_length_prop(sh.longs[0]);
            let Some(ls) = lengths(&all, quirks, check) else { return Exp::Invalid };
            box4(&ls).map(|a| a.to_vec())
        }
        Kind::Radius => {
            let parts = split_top(v, b'/');
            if parts.len() > 2 {
                return Exp::Invalid;
            }
            let Some(h) = lengths(&words(parts[0]), quirks, true).and_then(|l| box4(&l)) else { return Exp::Invalid };
            let vv = match parts.get(1) {
                Some(p) => match lengths(&words(p), quirks, true).and_then(|l| box4(&l)) {
                    Some(x) => x,
                    None => return Exp::Invalid,
                },
                None => h.clone(),
            };
            // box4 は上右下左。角は 左上・右上・右下・左下 で、同じ並び
            Some((0..4).map(|i| if h[i] == vv[i] { h[i].clone() } else { alloc::format!("{} {}", h[i], vv[i]) }).collect())
        }
        Kind::Pair => {
            if all.is_empty() || all.len() > 2 {
                return Exp::Invalid;
            }
            let check = sh.name == "gap";
            let Some(ls) = lengths(&all, quirks, check) else { return Exp::Invalid };
            Some(alloc::vec![ls[0].clone(), ls.get(1).unwrap_or(&ls[0]).clone()])
        }
        Kind::WhiteSpace => {
            let single = match all.as_slice() {
                [t] if kw(t, &["normal"]) => Some(("collapse", "wrap")),
                [t] if kw(t, &["pre"]) => Some(("preserve", "nowrap")),
                [t] if kw(t, &["pre-wrap"]) => Some(("preserve", "wrap")),
                [t] if kw(t, &["pre-line"]) => Some(("preserve-breaks", "wrap")),
                _ => None,
            };
            if let Some((c, w)) = single {
                return Exp::Vals(alloc::vec![s(c), s(w)]);
            }
            two(&all, &["collapse", "preserve", "preserve-breaks", "preserve-spaces", "break-spaces"], &["wrap", "nowrap"])
        }
        Kind::TextWrap => two(&all, &["wrap", "nowrap"], &["auto", "balance", "stable", "pretty"]),
        Kind::GridLanes => {
            let (mut areas, mut tracks, mut direction) = (Vec::new(), Vec::new(), Vec::new());
            for &t in &all {
                if t.starts_with(['"', '\'']) {
                    areas.push(t);
                } else if kw(t, &["normal", "row", "column", "fill-reverse", "track-reverse"]) {
                    direction.push(t);
                } else {
                    tracks.push(t);
                }
            }
            let none = |v: Vec<&str>| if v.is_empty() { s("none") } else { v.join(" ") };
            let (areas, tracks) = (none(areas), none(tracks));
            let direction = if direction.is_empty() { s("column") } else { direction.join(" ").to_ascii_lowercase() };
            Some(if direction.starts_with("row") {
                alloc::vec![tracks, s("none"), split_areas(&areas), direction]
            } else {
                alloc::vec![s("none"), tracks, areas, direction]
            })
        }
        Kind::FlexFlow => {
            let (mut d, mut w) = (None, None);
            for t in &all {
                if kw(t, &["row", "row-reverse", "column", "column-reverse"]) && d.is_none() {
                    d = Some(s(t));
                } else if kw(t, &["nowrap", "wrap", "wrap-reverse"]) && w.is_none() {
                    w = Some(s(t));
                } else {
                    return Exp::Invalid;
                }
            }
            Some(alloc::vec![d.unwrap_or_else(|| s("row")), w.unwrap_or_else(|| s("nowrap"))])
        }
        Kind::Side | Kind::Border => {
            let (mut w, mut st, mut c) = (None, None, None);
            for t in &all {
                if kw(t, BORDER_STYLES) && st.is_none() {
                    st = Some(s(t));
                } else if (kw(t, &["thin", "medium", "thick"]) || is_lengthish(t)) && w.is_none() {
                    match len_comp(t, quirks) {
                        Some(x) => w = Some(x),
                        None => return Exp::Invalid,
                    }
                } else if c.is_none() {
                    c = Some(s(t));
                } else {
                    return Exp::Invalid;
                }
            }
            let (w, st, c) = (w.unwrap_or_else(|| s("medium")), st.unwrap_or_else(|| s("none")), c.unwrap_or_else(|| s("currentcolor")));
            if sh.kind == Kind::Side {
                Some(alloc::vec![w, st, c])
            } else {
                let mut out = Vec::with_capacity(17);
                for x in [&w, &st, &c] {
                    for _ in 0..4 {
                        out.push(x.clone());
                    }
                }
                // border は border-image も初期値に戻す
                for _ in 0..5 {
                    out.push(s("initial"));
                }
                Some(out)
            }
        }
        Kind::Background => {
            if split_top(v, b',').len() > 1 {
                return Exp::Raw;
            }
            let parts = split_top(v, b'/');
            if parts.len() > 2 {
                return Exp::Invalid;
            }
            let (mut image, mut repeat, mut attach, mut color) = (None, Vec::new(), None, None);
            let mut boxes: Vec<&str> = Vec::new();
            let mut pos: Vec<&str> = Vec::new();
            let mut size: Vec<&str> = Vec::new();
            for (pi, part) in parts.iter().enumerate() {
                let ws = words(part);
                let mut i = 0;
                // / のあとは大きさ（1〜2 個）
                if pi == 1 {
                    while i < ws.len() && size.len() < 2 && (is_lengthish(ws[i]) || kw(ws[i], &["auto", "cover", "contain"])) {
                        size.push(ws[i]);
                        i += 1;
                    }
                    if size.is_empty() {
                        return Exp::Invalid;
                    }
                }
                for &t in &ws[i..] {
                    let l = t.to_ascii_lowercase();
                    if t.eq_ignore_ascii_case("none") || l.starts_with("url(") || l.contains("gradient(") || l.starts_with("image-set(") {
                        image = Some(t);
                    } else if kw(t, &["repeat", "repeat-x", "repeat-y", "no-repeat", "space", "round"]) {
                        repeat.push(t);
                    } else if kw(t, &["scroll", "fixed", "local"]) {
                        attach = Some(t);
                    } else if kw(t, &["border-box", "padding-box", "content-box", "text"]) {
                        boxes.push(t);
                    } else if position_kw(t) || is_lengthish(t) {
                        pos.push(t);
                    } else if color.is_none() {
                        color = Some(t);
                    } else {
                        return Exp::Invalid;
                    }
                }
            }
            let init = || s("initial");
            let (px, py) = match bg_pos(&pos) {
                Some((x, y)) => (x, y),
                None => (init(), init()),
            };
            Some(alloc::vec![
                image.map(s).unwrap_or_else(init),
                px,
                py,
                if size.is_empty() { init() } else { size.join(" ") },
                if repeat.is_empty() { init() } else { repeat.join(" ") },
                attach.map(s).unwrap_or_else(init),
                boxes.first().map(|b| s(b)).unwrap_or_else(init),
                boxes.get(1).or(boxes.first()).map(|b| s(b)).unwrap_or_else(init),
                color.map(s).unwrap_or_else(init),
            ])
        }
        Kind::BgPos => {
            if split_top(v, b',').len() > 1 {
                return Exp::Raw;
            }
            bg_pos(&all).map(|(x, y)| alloc::vec![x, y])
        }
        Kind::Font => {
            let toks = tokens(v);
            if toks.len() == 1 && kw(&v[toks[0].0..toks[0].1], &["caption", "icon", "menu", "message-box", "small-caption", "status-bar"]) {
                return Exp::Raw;
            }
            let (mut style, mut variant, mut weight, mut stretch) = (None, None, None, None);
            let mut found = None;
            for (k, &(a, b)) in toks.iter().enumerate() {
                let t = &v[a..b];
                let size_part = t.split('/').next().unwrap_or(t);
                if is_lengthish(size_part) && !is_plain_number(size_part)
                    || kw(size_part, &["xx-small", "x-small", "small", "medium", "large", "x-large", "xx-large", "xxx-large", "larger", "smaller"])
                {
                    found = Some(k);
                    break;
                }
                if t.eq_ignore_ascii_case("normal") {
                    continue;
                } else if kw(t, &["italic", "oblique"]) && style.is_none() {
                    style = Some(t);
                } else if t.eq_ignore_ascii_case("small-caps") && variant.is_none() {
                    variant = Some(t);
                } else if (kw(t, &["bold", "bolder", "lighter"]) || is_number(t)) && weight.is_none() {
                    weight = Some(t);
                } else if kw(t, &["ultra-condensed", "extra-condensed", "condensed", "semi-condensed", "semi-expanded", "expanded", "extra-expanded", "ultra-expanded"])
                    && stretch.is_none()
                {
                    stretch = Some(t);
                } else {
                    return Exp::Invalid;
                }
            }
            let Some(k) = found else { return Exp::Invalid };
            let (a, b) = toks[k];
            let t = &v[a..b];
            let (size, mut lh) = match t.split_once('/') {
                Some((x, y)) => (x, if y.is_empty() { None } else { Some(y) }),
                None => (t, None),
            };
            let mut next = k + 1;
            let rest_from = |n: usize| if n < toks.len() { toks[n].0 } else { v.len() };
            if lh.is_none() && t.ends_with('/') {
                if next >= toks.len() {
                    return Exp::Invalid;
                }
                lh = Some(&v[toks[next].0..toks[next].1]);
                next += 1;
            } else if lh.is_none() && next < toks.len() && v[toks[next].0..toks[next].1].starts_with('/') {
                let w = &v[toks[next].0 + 1..toks[next].1];
                if w.is_empty() {
                    if next + 1 >= toks.len() {
                        return Exp::Invalid;
                    }
                    lh = Some(&v[toks[next + 1].0..toks[next + 1].1]);
                    next += 2;
                } else {
                    lh = Some(w);
                    next += 1;
                }
            }
            let family = v[rest_from(next)..].trim();
            if family.is_empty() {
                return Exp::Invalid;
            }
            let Some(size) = len_comp(size, quirks) else { return Exp::Invalid };
            let n = || s("normal");
            Some(alloc::vec![
                style.map(s).unwrap_or_else(n),
                variant.map(s).unwrap_or_else(n),
                weight.map(s).unwrap_or_else(n),
                stretch.map(s).unwrap_or_else(n),
                size,
                lh.map(s).unwrap_or_else(n),
                s(family),
            ])
        }
        Kind::Flex => {
            let one = |g: &str, sh: &str, b: &str| Some(alloc::vec![s(g), s(sh), s(b)]);
            match all.as_slice() {
                [t] if t.eq_ignore_ascii_case("none") => one("0", "0", "auto"),
                [t] if t.eq_ignore_ascii_case("auto") => one("1", "1", "auto"),
                [t] if is_number(t) => one(t, "1", "0%"),
                [t] => match len_comp(t, quirks) {
                    Some(b) => one("1", "1", &b),
                    None => return Exp::Invalid,
                },
                [a, b] if is_number(a) && is_number(b) => one(a, b, "0%"),
                [a, b] if is_number(a) => match len_comp(b, quirks) {
                    Some(b) => one(a, "1", &b),
                    None => return Exp::Invalid,
                },
                [a, b, c] if is_number(a) && is_number(b) => match len_comp(c, quirks) {
                    Some(c) => one(a, b, &c),
                    None => return Exp::Invalid,
                },
                _ => return Exp::Invalid,
            }
        }
        Kind::ListStyle => {
            let (mut p, mut im, mut ty) = (None, None, None);
            for t in &all {
                let l = t.to_ascii_lowercase();
                if kw(t, &["inside", "outside"]) && p.is_none() {
                    p = Some(s(t));
                } else if (l.starts_with("url(") || l.contains("gradient(")) && im.is_none() {
                    im = Some(s(t));
                } else if ty.is_none() {
                    ty = Some(s(t));
                } else if t.eq_ignore_ascii_case("none") && im.is_none() {
                    im = Some(s(t));
                } else {
                    return Exp::Invalid;
                }
            }
            Some(alloc::vec![p.unwrap_or_else(|| s("outside")), im.unwrap_or_else(|| s("none")), ty.unwrap_or_else(|| s("disc"))])
        }
        Kind::TextDecoration => {
            let (mut line, mut th, mut st, mut c) = (Vec::new(), None, None, None);
            for t in &all {
                if kw(t, &["none", "underline", "overline", "line-through", "blink"]) {
                    line.push(*t);
                } else if kw(t, &["solid", "double", "dotted", "dashed", "wavy"]) && st.is_none() {
                    st = Some(s(t));
                } else if (is_lengthish(t) || kw(t, &["auto", "from-font"])) && th.is_none() {
                    th = Some(s(t));
                } else if c.is_none() {
                    c = Some(s(t));
                } else {
                    return Exp::Invalid;
                }
            }
            Some(alloc::vec![
                if line.is_empty() { s("none") } else { line.join(" ") },
                th.unwrap_or_else(|| s("auto")),
                st.unwrap_or_else(|| s("solid")),
                c.unwrap_or_else(|| s("currentcolor")),
            ])
        }
        Kind::Transition => {
            let mut cols: [Vec<String>; 5] = Default::default();
            for layer in split_top(v, b',') {
                let (mut prop, mut dur, mut tf, mut delay, mut beh) = (None, None, None, None, None);
                for t in words(layer) {
                    if time(t) {
                        if dur.is_none() {
                            dur = Some(t);
                        } else if delay.is_none() {
                            delay = Some(t);
                        } else {
                            return Exp::Invalid;
                        }
                    } else if timing_fn(t) && tf.is_none() {
                        tf = Some(t);
                    } else if kw(t, &["allow-discrete", "normal"]) && beh.is_none() {
                        beh = Some(t);
                    } else if prop.is_none() {
                        prop = Some(t);
                    } else {
                        return Exp::Invalid;
                    }
                }
                cols[0].push(s(prop.unwrap_or("all")));
                cols[1].push(s(dur.unwrap_or("0s")));
                cols[2].push(s(tf.unwrap_or("ease")));
                cols[3].push(s(delay.unwrap_or("0s")));
                cols[4].push(s(beh.unwrap_or("normal")));
            }
            Some(cols.iter().map(|c| c.join(", ")).collect())
        }
    };
    match vals {
        Some(v) => Exp::Vals(v),
        None => Exp::Invalid,
    }
}

/// 成分をショートハンドの値にまとめる。まとめられなければ None
fn collapse(sh: &Sh, v: &[&str]) -> Option<String> {
    if v.iter().any(|x| x.is_empty()) {
        return None;
    }
    const WIDE: &[&str] = &["initial", "inherit", "unset", "revert", "revert-layer"];
    if v.iter().all(|x| *x == v[0]) && kw(v[0], WIDE) {
        return Some(s(v[0]));
    }
    // CSS 全体のキーワードは、ほかの値と混ぜて書けない
    if v.iter().any(|x| kw(x, WIDE)) {
        return None;
    }
    let join_skip = |pairs: &[(&str, &str)]| {
        let mut out = String::new();
        for (x, d) in pairs {
            if !x.eq_ignore_ascii_case(d) {
                if !out.is_empty() {
                    out.push(' ');
                }
                out.push_str(x);
            }
        }
        out
    };
    Some(match sh.kind {
        Kind::Box4 => collapse4(v),
        Kind::Radius => {
            if v.iter().any(|x| words(x).len() > 1) {
                let h: Vec<&str> = v.iter().map(|x| words(x)[0]).collect();
                let vv: Vec<&str> = v.iter().map(|x| *words(x).last().unwrap_or(&"")).collect();
                alloc::format!("{} / {}", collapse4(&h), collapse4(&vv))
            } else {
                collapse4(v)
            }
        }
        Kind::Pair => {
            if v[0] == v[1] {
                s(v[0])
            } else {
                alloc::format!("{} {}", v[0], v[1])
            }
        }
        Kind::WhiteSpace => {
            let l = [v[0].to_ascii_lowercase(), v[1].to_ascii_lowercase()];
            match (l[0].as_str(), l[1].as_str()) {
                ("collapse", "wrap") => s("normal"),
                ("preserve", "nowrap") => s("pre"),
                ("preserve", "wrap") => s("pre-wrap"),
                ("preserve-breaks", "wrap") => s("pre-line"),
                ("collapse", w) => s(w),
                (c, "wrap") => s(c),
                (c, w) => alloc::format!("{c} {w}"),
            }
        }
        Kind::TextWrap => {
            let o = join_skip(&[(v[0], "wrap"), (v[1], "auto")]);
            if o.is_empty() { s("wrap") } else { o }
        }
        Kind::FlexFlow => alloc::format!("{} {}", v[0], v[1]),
        Kind::GridLanes => {
            let rows = v[3].starts_with("row") || v[3] == "normal" && v[1] == "none" && v[0] != "none";
            let areas = if rows { merge_areas(v[2])? } else { s(v[2]) };
            // 列の向きでは、1 行の領域しか書けない
            if !rows && words(&areas).len() > 1 {
                return None;
            }
            join_skip(&[(&areas, "none"), (v[if rows { 0 } else { 1 }], "none"), (v[3], "")])
        }
        Kind::Side => {
            let o = join_skip(&[(v[0], "medium"), (v[1], "none"), (v[2], "currentcolor")]);
            if o.is_empty() { s("none") } else { o }
        }
        Kind::Border => {
            for g in 0..3 {
                if v[g * 4..g * 4 + 4].iter().any(|x| *x != v[g * 4]) {
                    return None;
                }
            }
            if v[12..].iter().any(|x| !x.eq_ignore_ascii_case("initial")) {
                return None;
            }
            let o = join_skip(&[(v[0], "medium"), (v[4], "none"), (v[8], "currentcolor")]);
            if o.is_empty() { s("none") } else { o }
        }
        Kind::Background => {
            let mut out = String::new();
            let mut add = |x: &str| {
                if !x.eq_ignore_ascii_case("initial") {
                    if !out.is_empty() {
                        out.push(' ');
                    }
                    out.push_str(x);
                }
            };
            add(v[0]);
            if !v[1].eq_ignore_ascii_case("initial") {
                add(v[1]);
                add(v[2]);
                if !v[3].eq_ignore_ascii_case("initial") {
                    add("/");
                    add(v[3]);
                }
            }
            add(v[4]);
            add(v[5]);
            add(v[6]);
            if v[7] != v[6] {
                add(v[7]);
            }
            add(v[8]);
            if out.is_empty() { s("none") } else { out }
        }
        Kind::BgPos => alloc::format!("{} {}", v[0], v[1]),
        Kind::Font => {
            let mut out = join_skip(&[(v[0], "normal"), (v[1], "normal"), (v[2], "normal"), (v[3], "normal")]);
            if !out.is_empty() {
                out.push(' ');
            }
            out.push_str(v[4]);
            if !v[5].eq_ignore_ascii_case("normal") {
                out.push('/');
                out.push_str(v[5]);
            }
            out.push(' ');
            out.push_str(v[6]);
            out
        }
        Kind::Flex => alloc::format!("{} {} {}", v[0], v[1], v[2]),
        Kind::ListStyle => {
            let o = join_skip(&[(v[0], "outside"), (v[1], "none"), (v[2], "disc")]);
            if o.is_empty() { s("outside") } else { o }
        }
        Kind::TextDecoration => {
            let o = join_skip(&[(v[0], "none"), (v[1], "auto"), (v[2], "solid"), (v[3], "currentcolor")]);
            if o.is_empty() { s("none") } else { o }
        }
        Kind::Transition => {
            let cols: Vec<Vec<&str>> = v.iter().map(|c| split_top(c, b',')).collect();
            let n = cols[0].len();
            if cols.iter().any(|c| c.len() != n) {
                return None;
            }
            let mut out = String::new();
            for i in 0..n {
                let (p, d, t, dl, b) = (cols[0][i], cols[1][i], cols[2][i], cols[3][i], cols[4][i]);
                let mut l = String::new();
                let mut add = |x: &str| {
                    if !l.is_empty() {
                        l.push(' ');
                    }
                    l.push_str(x);
                };
                let timed = d != "0s" || dl != "0s";
                if p != "all" || (!timed && t == "ease" && b == "normal") {
                    add(p);
                }
                if timed {
                    add(d);
                }
                if t != "ease" {
                    add(t);
                }
                if dl != "0s" {
                    add(dl);
                }
                if b != "normal" {
                    add(b);
                }
                if i > 0 {
                    out.push_str(", ");
                }
                out.push_str(&l);
            }
            out
        }
    })
}

/// 宣言の値を整える（分けられるショートハンドは分けてまとめ直す）。正しくなければ false
fn decl_value(name: &str, raw: &str, quirks: bool, out: &mut String) -> bool {
    let at = out.len();
    if !normalize(name, raw, quirks, out) {
        out.truncate(at);
        return false;
    }
    if let Some(sh) = shorthand(name) {
        let v = String::from(&out[at..]);
        match expand(sh, &v, quirks) {
            Exp::Vals(vals) => {
                let refs: Vec<&str> = vals.iter().map(|x| x.as_str()).collect();
                if let Some(c) = collapse(sh, &refs) {
                    out.truncate(at);
                    out.push_str(&c);
                }
            }
            Exp::Raw => {}
            Exp::Invalid => {
                out.truncate(at);
                return false;
            }
        }
    }
    true
}

// ---- style 属性の宣言 ----

/// 宣言の名前
#[derive(Clone, Copy, PartialEq)]
enum Res {
    Known(&'static str),
    /// カスタムプロパティ（範囲）
    Custom(u32, u32),
    Invalid,
}

#[derive(Clone, Copy)]
pub(crate) struct Decl {
    name: Res,
    v0: u32,
    v1: u32,
    imp: bool,
}

/// 作業場所（使い回して確保を減らす）
#[derive(Default)]
pub(crate) struct Buf {
    src: String,
    decls: Vec<Decl>,
}

fn trim_range(b: &[u8], mut a: usize, mut e: usize) -> (usize, usize) {
    while a < e && b[a].is_ascii_whitespace() {
        a += 1;
    }
    while e > a && b[e - 1].is_ascii_whitespace() {
        e -= 1;
    }
    (a, e)
}

/// 宣言の並びを読む（壊れたものは飛ばす）
fn parse_decls(t: &str, out: &mut Vec<Decl>) {
    let b = t.as_bytes();
    let mut i = 0;
    while i < b.len() {
        let start = i;
        let (mut depth, mut quote, mut colon, mut bang) = (0i32, 0u8, usize::MAX, usize::MAX);
        while i < b.len() {
            let c = b[i];
            if quote != 0 {
                if c == b'\\' {
                    i += 1;
                } else if c == quote {
                    quote = 0;
                }
            } else {
                match c {
                    b'"' | b'\'' => quote = c,
                    b'(' | b'[' | b'{' => depth += 1,
                    b')' | b']' | b'}' => depth -= 1,
                    b':' if colon == usize::MAX => colon = i,
                    b'!' if depth == 0 => bang = i,
                    b';' if depth <= 0 => break,
                    _ => {}
                }
            }
            i += 1;
        }
        let end = i.min(b.len());
        i = end + 1;
        if colon == usize::MAX {
            continue;
        }
        let (n0, n1) = trim_range(b, start, colon);
        let (v0, mut v1) = trim_range(b, colon + 1, end);
        if n0 == n1 {
            continue;
        }
        let mut imp = false;
        if bang != usize::MAX && bang > colon {
            if t[bang + 1..end].trim().eq_ignore_ascii_case("important") {
                imp = true;
                v1 = trim_range(b, v0, bang).1;
            } else {
                continue;
            }
        }
        let name = &t[n0..n1];
        let res = if name.starts_with("--") && name.len() > 2 {
            Res::Custom(n0 as u32, n1 as u32)
        } else {
            match lookup(name) {
                Some(p) => Res::Known(p),
                None => Res::Invalid,
            }
        };
        out.push(Decl { name: res, v0: v0 as u32, v1: v1 as u32, imp });
    }
}

impl Buf {
    fn name(&self, d: &Decl) -> &str {
        match d.name {
            Res::Known(p) => p,
            Res::Custom(a, b) => &self.src[a as usize..b as usize],
            Res::Invalid => "",
        }
    }
    fn raw(&self, d: &Decl) -> &str {
        &self.src[d.v0 as usize..d.v1 as usize]
    }
    /// 同じ名前のほかの宣言に負けているか
    fn dead(&self, i: usize) -> bool {
        let d = &self.decls[i];
        if d.name == Res::Invalid {
            return true;
        }
        let n = self.name(d);
        // 前の同名宣言が勝つのは、そちらだけが !important のとき。
        if !d.imp && self.decls[..i].iter().any(|e| e.imp && self.name(e) == n) {
            return true;
        }
        // 後ろの同名宣言と all の優先度を一度の走査で確認する。
        let affected_by_all = n != "all" && !outside_all(n);
        self.decls[i + 1..].iter().any(|e| {
            if d.imp && !e.imp {
                return false;
            }
            let other = self.name(e);
            other == n || (affected_by_all && other == "all")
        })
    }
}

fn quirks(vm: &Vm) -> bool {
    page(vm).doc.quirks_mode() == QuirksMode::Quirks
}

fn take_buf(vm: &Vm) -> Buf {
    core::mem::take(&mut page(vm).elems.css)
}

fn put_buf(vm: &Vm, b: Buf) {
    page(vm).elems.css = b;
}

/// style 属性を読んで並べる。属性がなければ false
fn load(vm: &Vm, el: NodeId, buf: &mut Buf) -> bool {
    let Some(t) = page(vm).doc.attr(el, names::STYLE) else {
        buf.src.clear();
        buf.decls.clear();
        return false;
    };
    // 宣言の範囲は属性の文字列だけで決まる。同じ内容なら要素をまたいで再利用できる。
    if t == buf.src {
        return true;
    }
    buf.src.clear();
    buf.decls.clear();
    buf.src.push_str(t);
    parse_decls(&buf.src, &mut buf.decls);
    true
}

/// 個別のプロパティ（またはカスタム・分けられないショートハンド）の値と !important
/// all が影響しないプロパティ（direction・unicode-bidi・カスタムプロパティ）
fn outside_all(n: &str) -> bool {
    n == "direction" || n == "unicode-bidi" || n.starts_with("--")
}

fn read_long(buf: &Buf, target: &str, quirks: bool) -> Option<(String, bool)> {
    let mut best: Option<(String, bool)> = None;
    for d in buf.decls.iter() {
        let n = buf.name(d);
        // all は、後ろに別の宣言がなければ all の値、あれば空。ほかのプロパティには all も効く
        if target == "all" && n != "all" && d.name != Res::Invalid && !outside_all(n) {
            best = None;
            continue;
        }
        let got = if n == "all" && target != "all" && !outside_all(target) && shorthand(target).is_none() {
            let mut v = String::new();
            if !normalize("all", buf.raw(d), quirks, &mut v) {
                continue;
            }
            best = Some((v, d.imp));
            continue;
        } else if n == target {
            let mut v = String::new();
            if !normalize(n, buf.raw(d), quirks, &mut v) {
                continue;
            }
            v
        } else if let Some(sh) = shorthand(n).filter(|sh| sh.longs.contains(&target)) {
            let mut v = String::new();
            if !normalize(n, buf.raw(d), quirks, &mut v) {
                continue;
            }
            match expand(sh, &v, quirks) {
                Exp::Vals(vals) => {
                    let i = sh.longs.iter().position(|l| *l == target).unwrap_or(0);
                    vals[i].clone()
                }
                _ => continue,
            }
        } else {
            continue;
        };
        if best.as_ref().is_none_or(|b| d.imp || !b.1) {
            best = Some((got, d.imp));
        }
    }
    best
}

/// プロパティの値と !important（なければ None）
fn read(buf: &Buf, target: &str, quirks: bool) -> Option<(String, bool)> {
    let Some(sh) = shorthand(target) else { return read_long(buf, target, quirks) };
    let mut vals = Vec::with_capacity(sh.longs.len());
    let mut imp = None;
    for l in sh.longs {
        match read_long(buf, l, quirks) {
            Some((v, i)) => {
                if imp.is_some_and(|x| x != i) {
                    return None;
                }
                imp = Some(i);
                vals.push(v);
            }
            None => {
                // 分けられなかったショートハンドの宣言そのもの
                return read_long(buf, target, quirks);
            }
        }
    }
    let refs: Vec<&str> = vals.iter().map(|x| x.as_str()).collect();
    match collapse(sh, &refs) {
        Some(c) => Some((c, imp.unwrap_or(false))),
        None => read_long(buf, target, quirks).or(Some((String::new(), false))),
    }
}

fn emit(out: &mut String, name: &str, value: &str, imp: bool) {
    if !out.is_empty() {
        out.push(' ');
    }
    out.push_str(name);
    out.push_str(": ");
    out.push_str(value);
    if imp {
        out.push_str(" !important");
    }
    out.push(';');
}

/// 生きている宣言を整えて書く。成分がそろっていればショートハンドにまとめる
fn serialize(buf: &Buf, quirks: bool, out: &mut String) {
    let n = buf.decls.len();
    let live: Vec<bool> = (0..n).map(|i| !buf.dead(i)).collect();
    let mut done = alloc::vec![false; n];
    for i in 0..n {
        if !live[i] || done[i] {
            continue;
        }
        let d = &buf.decls[i];
        let name = buf.name(d);
        if shorthand(name).is_none()
            && let Some((sh, members)) = recombine(buf, &live, &done, i, quirks)
        {
            let vals: Vec<String> = members
                .iter()
                .map(|&j| {
                    let mut v = String::new();
                    normalize(buf.name(&buf.decls[j]), buf.raw(&buf.decls[j]), quirks, &mut v);
                    v
                })
                .collect();
            let refs: Vec<&str> = vals.iter().map(|x| x.as_str()).collect();
            if let Some(c) = collapse(sh, &refs) {
                emit(out, sh.name, &c, d.imp);
                for j in members {
                    done[j] = true;
                }
                continue;
            }
        }
        let at = out.len();
        emit(out, name, "", false);
        out.truncate(out.len() - 1);
        if !decl_value(name, buf.raw(d), quirks, out) {
            out.truncate(at);
            continue;
        }
        if d.imp {
            out.push_str(" !important");
        }
        out.push(';');
    }
}

/// 宣言 i を成分に持つショートハンドのうち、成分がすべて（同じ重要度で）そろうもの。成分の多い順に試す
fn recombine(buf: &Buf, live: &[bool], done: &[bool], i: usize, quirks: bool) -> Option<(&'static Sh, Vec<usize>)> {
    let d = &buf.decls[i];
    let name = buf.name(d);
    let mut cands: Vec<&'static Sh> = SHORTHANDS.iter().filter(|s| s.longs.contains(&name)).collect();
    cands.sort_by_key(|s| core::cmp::Reverse(s.longs.len()));
    'next: for sh in cands {
        let mut members = Vec::with_capacity(sh.longs.len());
        for l in sh.longs {
            let found = (0..buf.decls.len()).find(|&j| live[j] && !done[j] && buf.name(&buf.decls[j]) == *l && buf.decls[j].imp == d.imp);
            match found {
                Some(j) => {
                    // 値が正しくなければまとめない
                    let mut v = String::new();
                    if !normalize(l, buf.raw(&buf.decls[j]), quirks, &mut v) {
                        continue 'next;
                    }
                    members.push(j)
                }
                None => continue 'next,
            }
        }
        return Some((sh, members));
    }
    None
}

/// 宣言 d の成分のうち、drop に入っていないもの（値は整えて）を書く。名前が target の成分は new で置き換える
fn emit_parts(out: &mut String, sh: &Sh, vals: &[String], imp: bool, drop: &[&str], replace: Option<(&str, &str, bool)>) {
    for (i, l) in sh.longs.iter().enumerate() {
        if drop.contains(l) {
            continue;
        }
        match replace {
            Some((t, v, ti)) if t == *l => emit(out, l, v, ti),
            _ => emit(out, l, &vals[i], imp),
        }
    }
}

/// 宣言を分けた成分（分けられなければ None）
fn parts_of(buf: &Buf, d: &Decl, sh: &Sh, quirks: bool) -> Option<Vec<String>> {
    let mut v = String::new();
    if !normalize(sh.name, buf.raw(d), quirks, &mut v) {
        return None;
    }
    match expand(sh, &v, quirks) {
        Exp::Vals(x) => Some(x),
        _ => None,
    }
}

/// プロパティを設定する（value は空でない）。値が正しくなければ何もしない
fn write_prop(vm: &mut Vm, el: NodeId, target: &str, value: &str, imp: bool) {
    let q = quirks(vm);
    let mut nv = String::new();
    if !decl_value(target, value, q, &mut nv) || !page(vm).accepts.settable(target, &nv) {
        return;
    }
    let tsh = shorthand(target);
    let mut buf = take_buf(vm);
    load(vm, el, &mut buf);
    let mut out = String::with_capacity(buf.src.len() + target.len() + nv.len() + 8);
    let mut done = false;
    if target == "all" {
        // all は、影響するすべての宣言を置き換える
        for i in 0..buf.decls.len() {
            let d = buf.decls[i];
            let n = buf.name(&d);
            if buf.dead(i) || !outside_all(n) {
                continue;
            }
            let at = out.len();
            emit(&mut out, n, "", false);
            out.truncate(out.len() - 1);
            if !decl_value(n, buf.raw(&d), q, &mut out) {
                out.truncate(at);
                continue;
            }
            if d.imp {
                out.push_str(" !important");
            }
            out.push(';');
        }
        emit(&mut out, target, &nv, imp);
        put_buf(vm, buf);
        crate::dom::set_attr(vm, el, names::STYLE, &out);
        return;
    }
    for i in 0..buf.decls.len() {
        if buf.dead(i) {
            continue;
        }
        let d = buf.decls[i];
        let n = buf.name(&d);
        if n == target {
            if !done {
                emit(&mut out, target, &nv, imp);
                done = true;
            }
            continue;
        }
        let dsh = shorthand(n);
        // 書くのが個別のプロパティで、この宣言がそれを含むショートハンド
        if let Some(sh) = dsh.filter(|sh| tsh.is_none() && sh.longs.contains(&target)) {
            if let Some(vals) = parts_of(&buf, &d, sh, q) {
                if done {
                    emit_parts(&mut out, sh, &vals, d.imp, &[target], None);
                } else {
                    let mut refs: Vec<&str> = vals.iter().map(|x| x.as_str()).collect();
                    let k = sh.longs.iter().position(|l| *l == target).unwrap_or(0);
                    refs[k] = &nv;
                    match collapse(sh, &refs).filter(|_| d.imp == imp) {
                        Some(c) => emit(&mut out, n, &c, imp),
                        None => emit_parts(&mut out, sh, &vals, d.imp, &[], Some((target, &nv, imp))),
                    }
                    done = true;
                }
                continue;
            }
        }
        // 書くのがショートハンドで、この宣言の成分と重なる
        if let Some(t) = tsh {
            let covered = match dsh {
                Some(sh) => sh.longs.iter().filter(|l| t.longs.contains(l)).count(),
                None => usize::from(t.longs.contains(&n)),
            };
            if covered > 0 {
                if !done {
                    emit(&mut out, target, &nv, imp);
                    done = true;
                }
                if let Some(sh) = dsh {
                    if covered < sh.longs.len() {
                        if let Some(vals) = parts_of(&buf, &d, sh, q) {
                            emit_parts(&mut out, sh, &vals, d.imp, t.longs, None);
                        }
                    }
                }
                continue;
            }
        }
        let at = out.len();
        emit(&mut out, n, "", false);
        out.truncate(out.len() - 1);
        if !decl_value(n, buf.raw(&d), q, &mut out) {
            out.truncate(at);
            continue;
        }
        if d.imp {
            out.push_str(" !important");
        }
        out.push(';');
    }
    if !done {
        emit(&mut out, target, &nv, imp);
    }
    put_buf(vm, buf);
    crate::dom::set_attr(vm, el, names::STYLE, &out);
}

/// プロパティを消す。前の値を返す
fn remove_prop(vm: &mut Vm, el: NodeId, target: &str) -> String {
    let q = quirks(vm);
    let mut buf = take_buf(vm);
    if !load(vm, el, &mut buf) {
        put_buf(vm, buf);
        return String::new();
    }
    let old = read(&buf, target, q).map(|x| x.0).unwrap_or_default();
    let tsh = shorthand(target);
    let mut out = String::with_capacity(buf.src.len());
    let mut changed = false;
    for i in 0..buf.decls.len() {
        if buf.dead(i) {
            continue;
        }
        let d = buf.decls[i];
        let n = buf.name(&d);
        if n == target || tsh.is_some_and(|t| t.longs.contains(&n)) || target == "all" && !outside_all(n) {
            changed = true;
            continue;
        }
        if let Some(sh) = shorthand(n) {
            let drop: &[&str] = match tsh {
                Some(t) => t.longs,
                None => core::slice::from_ref(&target),
            };
            if sh.longs.iter().any(|l| drop.contains(l)) {
                if let Some(vals) = parts_of(&buf, &d, sh, q) {
                    emit_parts(&mut out, sh, &vals, d.imp, drop, None);
                    changed = true;
                    continue;
                }
            }
        }
        let at = out.len();
        emit(&mut out, n, "", false);
        out.truncate(out.len() - 1);
        if !decl_value(n, buf.raw(&d), q, &mut out) {
            out.truncate(at);
            continue;
        }
        if d.imp {
            out.push_str(" !important");
        }
        out.push(';');
    }
    put_buf(vm, buf);
    if changed {
        crate::dom::set_attr(vm, el, names::STYLE, &out);
    }
    old
}

/// 個別のプロパティの並び（item / length）
fn longhand_list(buf: &Buf) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for i in 0..buf.decls.len() {
        if buf.dead(i) {
            continue;
        }
        let d = &buf.decls[i];
        let n = buf.name(d);
        match shorthand(n) {
            Some(sh) => {
                for l in sh.longs {
                    if !out.iter().any(|x| x == l) {
                        out.push(s(l));
                    }
                }
            }
            None => {
                if !out.iter().any(|x| x == n) {
                    out.push(s(n));
                }
            }
        }
    }
    out
}

// ---- 計算済みスタイル ----

fn computed(vm: &mut Vm, el: NodeId, pseudo: &str, name: &str) -> String {
    let p = page(vm);
    if let Some(sh) = shorthand(name) {
        let vals: Vec<String> = sh.longs.iter().map(|l| p.embedder.computed_style(&p.doc, el, pseudo, l)).collect();
        let refs: Vec<&str> = vals.iter().map(|x| x.as_str()).collect();
        return collapse(sh, &refs).unwrap_or_default();
    }
    p.embedder.computed_style(&p.doc, el, pseudo, name)
}

// ---- JS から ----

/// (要素, 計算済みか)
fn decl_of(vm: &Vm, o: Value) -> Option<(NodeId, bool)> {
    if !vm.heap_is_object(o) || vm.obj_kind(o) != ObjKind::Host {
        return None;
    }
    let t = vm.fixed(o, 0);
    let computed = if t == vm.host_value(TAG_STYLE) {
        false
    } else if t == vm.host_value(TAG_COMPUTED) {
        true
    } else {
        return None;
    };
    Some((node_of(vm, vm.fixed(o, 1))?, computed))
}

fn this_decl(vm: &mut Vm, this: Value) -> R<(NodeId, bool)> {
    match decl_of(vm, this) {
        Some(x) => Ok(x),
        None => Err(vm.type_error("Illegal invocation")),
    }
}

fn pseudo_of(vm: &mut Vm, o: Value) -> String {
    let p = vm.fixed(o, 2);
    if vm.is_string(p) { vm.to_rust(p) } else { String::new() }
}

/// 名前（getPropertyValue などの引数）→ 表の名前かカスタムプロパティ
fn arg_name(vm: &mut Vm, args: &[Value]) -> R<Option<String>> {
    let n = str_arg(vm, args, 0)?;
    if n.starts_with("--") && n.len() > 2 {
        return Ok(Some(n));
    }
    Ok(lookup(&n).map(String::from))
}

fn get_value(vm: &mut Vm, el: NodeId, name: &str) -> String {
    let q = quirks(vm);
    let mut buf = take_buf(vm);
    let v = if load(vm, el, &mut buf) { read(&buf, name, q).map(|x| x.0).unwrap_or_default() } else { String::new() };
    put_buf(vm, buf);
    v
}

fn no_modify(vm: &mut Vm, what: &str) -> Value {
    crate::encoding::dom_error(
        vm,
        &alloc::format!("Failed to execute '{}' on 'CSSStyleDeclaration': These styles are computed, and therefore read-only.", what),
        "NoModificationAllowedError",
    )
}

fn set_value(vm: &mut Vm, el: NodeId, name: &str, value: &str, imp: bool) {
    if value.trim().is_empty() {
        remove_prop(vm, el, name);
    } else {
        write_prop(vm, el, name, value, imp);
    }
}

fn get_property_value(vm: &mut Vm, this: Value, args: &[Value]) -> R<Value> {
    let (el, comp) = this_decl(vm, this)?;
    let Some(name) = arg_name(vm, args)? else { return Ok(js_str(vm, "")) };
    let v = if comp {
        let ps = pseudo_of(vm, this);
        computed(vm, el, &ps, &name)
    } else {
        get_value(vm, el, &name)
    };
    Ok(js_str(vm, &v))
}

fn get_property_priority(vm: &mut Vm, this: Value, args: &[Value]) -> R<Value> {
    let (el, comp) = this_decl(vm, this)?;
    let Some(name) = arg_name(vm, args)? else { return Ok(js_str(vm, "")) };
    if comp {
        return Ok(js_str(vm, ""));
    }
    let q = quirks(vm);
    let mut buf = take_buf(vm);
    let imp = load(vm, el, &mut buf) && read(&buf, &name, q).is_some_and(|x| x.1);
    put_buf(vm, buf);
    Ok(js_str(vm, if imp { "important" } else { "" }))
}

/// [LegacyNullToEmptyString] の値
fn value_arg(vm: &mut Vm, v: Value) -> R<String> {
    if v == Value::NULL { Ok(String::new()) } else { vm.to_rust_string(v) }
}

fn set_property(vm: &mut Vm, this: Value, args: &[Value]) -> R<Value> {
    let (el, comp) = this_decl(vm, this)?;
    if comp {
        return Err(no_modify(vm, "setProperty"));
    }
    let Some(name) = arg_name(vm, args)? else { return Ok(Value::UNDEFINED) };
    let value = value_arg(vm, arg(args, 1))?;
    let pri = if args.len() > 2 && !arg(args, 2).is_nullish() { vm.to_rust_string(args[2])? } else { String::new() };
    let imp = if pri.is_empty() {
        false
    } else if pri.eq_ignore_ascii_case("important") {
        true
    } else {
        return Ok(Value::UNDEFINED);
    };
    set_value(vm, el, &name, &value, imp);
    Ok(Value::UNDEFINED)
}

fn remove_property(vm: &mut Vm, this: Value, args: &[Value]) -> R<Value> {
    let (el, comp) = this_decl(vm, this)?;
    if comp {
        return Err(no_modify(vm, "removeProperty"));
    }
    let Some(name) = arg_name(vm, args)? else { return Ok(js_str(vm, "")) };
    let old = remove_prop(vm, el, &name);
    Ok(js_str(vm, &old))
}

fn css_text(vm: &mut Vm, this: Value, _: &[Value]) -> R<Value> {
    let (el, comp) = this_decl(vm, this)?;
    if comp {
        return Ok(js_str(vm, ""));
    }
    let q = quirks(vm);
    let mut buf = take_buf(vm);
    let mut out = String::new();
    if load(vm, el, &mut buf) {
        serialize(&buf, q, &mut out);
    }
    put_buf(vm, buf);
    Ok(js_str(vm, &out))
}

fn set_css_text(vm: &mut Vm, this: Value, args: &[Value]) -> R<Value> {
    let (el, comp) = this_decl(vm, this)?;
    if comp {
        return Err(no_modify(vm, "cssText"));
    }
    let text = value_arg(vm, arg(args, 0))?;
    let q = quirks(vm);
    let mut buf = take_buf(vm);
    buf.src.clear();
    buf.decls.clear();
    buf.src.push_str(&text);
    parse_decls(&buf.src, &mut buf.decls);
    let mut out = String::new();
    serialize(&buf, q, &mut out);
    put_buf(vm, buf);
    crate::dom::set_attr(vm, el, names::STYLE, &out);
    Ok(Value::UNDEFINED)
}

fn names_of(vm: &mut Vm, el: NodeId, comp: bool) -> Vec<String> {
    if comp {
        return PROPS.iter().filter(|p| shorthand(p).is_none()).map(|p| s(p)).collect();
    }
    let mut buf = take_buf(vm);
    let v = if load(vm, el, &mut buf) { longhand_list(&buf) } else { Vec::new() };
    put_buf(vm, buf);
    v
}

fn length(vm: &mut Vm, this: Value, _: &[Value]) -> R<Value> {
    let (el, comp) = this_decl(vm, this)?;
    if comp {
        // 描かれない木の要素（文書につながっていないものなど）には、値がない
        if computed(vm, el, "", "display").is_empty() {
            return Ok(Value::smi(0));
        }
        return Ok(Value::smi(PROPS.iter().filter(|p| shorthand(p).is_none()).count() as i32));
    }
    Ok(Value::smi(names_of(vm, el, false).len() as i32))
}

fn item_name(vm: &mut Vm, el: NodeId, comp: bool, i: usize) -> Option<String> {
    if comp {
        return PROPS.iter().filter(|p| shorthand(p).is_none()).nth(i).map(|p| s(p));
    }
    names_of(vm, el, false).into_iter().nth(i)
}

fn item(vm: &mut Vm, this: Value, args: &[Value]) -> R<Value> {
    let (el, comp) = this_decl(vm, this)?;
    let i = vm.to_uint32(arg(args, 0))? as usize;
    let n = item_name(vm, el, comp, i).unwrap_or_default();
    Ok(js_str(vm, &n))
}

fn parent_rule(_: &mut Vm, _: Value, _: &[Value]) -> R<Value> {
    Ok(Value::NULL)
}

fn css_float(vm: &mut Vm, this: Value, _: &[Value]) -> R<Value> {
    let (el, comp) = this_decl(vm, this)?;
    let v = if comp {
        let ps = pseudo_of(vm, this);
        computed(vm, el, &ps, "float")
    } else {
        get_value(vm, el, "float")
    };
    Ok(js_str(vm, &v))
}

fn set_css_float(vm: &mut Vm, this: Value, args: &[Value]) -> R<Value> {
    let (el, comp) = this_decl(vm, this)?;
    if comp {
        return Err(no_modify(vm, "cssFloat"));
    }
    let v = value_arg(vm, arg(args, 0))?;
    set_value(vm, el, "float", &v, false);
    Ok(Value::UNDEFINED)
}

// 名前つき・添字つきのプロパティ

fn decl_get(vm: &mut Vm, o: Value, key: Value) -> R<Option<Value>> {
    let Some((el, comp)) = decl_of(vm, o) else { return Ok(None) };
    if key.is_smi() {
        let i = key.as_smi();
        if i < 0 {
            return Ok(None);
        }
        return Ok(item_name(vm, el, comp, i as usize).map(|n| js_str(vm, &n)));
    }
    let Some(name) = key_name(vm, key) else { return Ok(None) };
    let v = if comp {
        let ps = pseudo_of(vm, o);
        computed(vm, el, &ps, name)
    } else {
        get_value(vm, el, name)
    };
    Ok(Some(js_str(vm, &v)))
}

fn decl_set(vm: &mut Vm, o: Value, key: Value, v: Value) -> R<bool> {
    let Some((el, comp)) = decl_of(vm, o) else { return Ok(false) };
    let Some(name) = key_name(vm, key) else { return Ok(false) };
    if comp {
        return Err(crate::encoding::dom_error(
            vm,
            &alloc::format!("Failed to set the '{}' property on 'CSSStyleDeclaration': These styles are computed, and therefore the '{}' property is read-only.", name, name),
            "NoModificationAllowedError",
        ));
    }
    let value = value_arg(vm, v)?;
    set_value(vm, el, name, &value, false);
    Ok(true)
}

fn decl_delete(_: &mut Vm, _: Value, _: Value) -> R<Option<bool>> {
    Ok(None)
}

fn decl_keys(vm: &mut Vm, o: Value, out: &mut Vec<Value>) -> R<()> {
    if let Some((el, comp)) = decl_of(vm, o) {
        let n = if comp { PROPS.iter().filter(|p| shorthand(p).is_none()).count() } else { names_of(vm, el, false).len() };
        out.extend((0..n).map(|i| Value::smi(i as i32)));
    }
    Ok(())
}

// ---- オブジェクト ----

fn new_decl(vm: &mut Vm, el: NodeId, tag: i32, pseudo: Value) -> Value {
    let pr = proto(vm, iface::CSS_STYLE_DECLARATION);
    let w = wrap(vm, el);
    let shape = vm.fixed_host_shape(pr, 3, EXOTIC);
    let o = vm.new_object(shape);
    vm.set_fixed(o, 0, vm.host_value(tag));
    vm.set_fixed(o, 1, w);
    vm.set_fixed(o, 2, pseudo);
    o
}

fn style_get(vm: &mut Vm, this: Value, _: &[Value]) -> R<Value> {
    let el = crate::binding::this_element(vm, this)?;
    Ok(cached(vm, el, CACHE_STYLE, |vm, n| new_decl(vm, n, TAG_STYLE, Value::UNDEFINED)))
}

/// el.style = "..." は cssText への代入
fn style_set(vm: &mut Vm, this: Value, args: &[Value]) -> R<Value> {
    let st = style_get(vm, this, &[])?;
    vm.roots.push(st);
    let r = set_css_text(vm, st, args);
    vm.roots.pop();
    r
}

pub(crate) fn get_computed_style(vm: &mut Vm, _: Value, args: &[Value]) -> R<Value> {
    let Some(el) = node_of(vm, arg(args, 0)).filter(|&n| page(vm).doc.kind(n) == NodeKind::Element) else {
        return Err(vm.type_error("Failed to execute 'getComputedStyle' on 'Window': parameter 1 is not of type 'Element'."));
    };
    let ps = if args.len() > 1 && !args[1].is_nullish() {
        let p = vm.to_rust_string(args[1])?;
        // ":before" も "::before" と同じ
        let p = if p.starts_with(':') && !p.starts_with("::") { alloc::format!(":{}", p) } else { p };
        vm.new_str(&p)
    } else {
        Value::UNDEFINED
    };
    Ok(new_decl(vm, el, TAG_COMPUTED, ps))
}

/// アプリから: 要素の style 属性の宣言を (名前, 値, !important) で（分けられるショートハンドは分けない）
pub fn inline_declarations(doc: &engine::Document, el: NodeId) -> Vec<(String, String, bool)> {
    let mut buf = Buf::default();
    let mut out = Vec::new();
    let Some(t) = doc.attr(el, names::STYLE) else { return out };
    buf.src.push_str(t);
    parse_decls(&buf.src, &mut buf.decls);
    let q = doc.quirks_mode() == QuirksMode::Quirks;
    for i in 0..buf.decls.len() {
        if buf.dead(i) {
            continue;
        }
        let d = &buf.decls[i];
        let mut v = String::new();
        if decl_value(buf.name(d), buf.raw(d), q, &mut v) {
            out.push((s(buf.name(d)), v, d.imp));
        }
    }
    out
}

/// N.cssSupports(プロパティ, 値): エンジンのスタイルシートの解析が受け付けるか（CSS.supports）
/// エンジンが宣言をどう見るか。1: 受け付けた  0: 知っているプロパティだが値が合わない  -1: まだ知らないプロパティ
fn accepted(name: &str, value: &str) -> i32 {
    let mut sh = engine::css::StyleSheets::new();
    sh.add(&alloc::format!("a{{{}:{}}}", name, value), engine::css::Origin::Author, None);
    if sh.counts().1 > 0 {
        1
    } else if sh.unsupported().properties.is_empty() {
        0
    } else {
        -1
    }
}

/// 書き込めるかを調べた宣言（"名前:値" → 書き込めるか）。同じ値は何度も書き込まれる
#[derive(Default)]
pub(crate) struct Accepts(alloc::collections::BTreeMap<String, bool>);

impl Accepts {
    /// 覚える宣言の長さと数の上限
    const LONGEST: usize = 64;
    const MOST: usize = 256;

    // 名前は ":" を含まないので、つなげても取り違えない
    fn settable(&mut self, name: &str, value: &str) -> bool {
        if name.len() + value.len() >= Self::LONGEST || name.contains(':') {
            return accepted(name, value) != 0;
        }
        let key = alloc::format!("{name}:{value}");
        if let Some(&known) = self.0.get(&key) {
            return known;
        }
        let known = accepted(name, value) != 0;
        if self.0.len() >= Self::MOST {
            self.0.clear();
        }
        self.0.insert(key, known);
        known
    }
}

fn css_supports(vm: &mut Vm, _: Value, args: &[Value]) -> R<Value> {
    let p = vm.to_rust_string(arg(args, 0))?;
    let v = vm.to_rust_string(arg(args, 1))?;
    Ok(Value::smi(accepted(&p, &v)))
}

pub(crate) fn natives(vm: &mut Vm, n: Value) {
    i3engine_js::builtins::method(vm, n, "cssSupports", 2, css_supports);
}

pub(crate) fn init(vm: &mut Vm) {
    exotic::register(vm, TAG_STYLE, Handlers { get: decl_get, set: decl_set, delete: decl_delete, keys: decl_keys, caps: |_, _| HOST_INDEXED_GETTER | HOST_PROTO_NAMES });
    exotic::register(vm, TAG_COMPUTED, Handlers { get: decl_get, set: decl_set, delete: decl_delete, keys: decl_keys, caps: |_, _| HOST_INDEXED_GETTER | HOST_PROTO_NAMES });
    let p = proto(vm, iface::CSS_STYLE_DECLARATION);
    accessor(vm, p, "cssText", Some(css_text), Some(set_css_text));
    accessor(vm, p, "length", Some(length), None);
    accessor(vm, p, "parentRule", Some(parent_rule), None);
    accessor(vm, p, "cssFloat", Some(css_float), Some(set_css_float));
    method(vm, p, "item", 1, item);
    method(vm, p, "getPropertyValue", 1, get_property_value);
    method(vm, p, "getPropertyPriority", 1, get_property_priority);
    method(vm, p, "setProperty", 2, set_property);
    method(vm, p, "removeProperty", 1, remove_property);
    for i in [iface::HTML_ELEMENT, iface::SVG_ELEMENT] {
        let ep = proto(vm, i);
        accessor(vm, ep, "style", Some(style_get), Some(style_set));
    }
    let g = vm.global;
    method(vm, g, "getComputedStyle", 1, get_computed_style);
}

#[cfg(test)]
mod tests {
    #[test]
    fn remembered_declarations_answer_the_same() {
        let mut accepts = super::Accepts::default();
        for round in 0..2 {
            for (name, value, settable) in [("display", "none", true), ("display", "nope", false), ("width", "none", false), ("--x", "a:b", true), ("no-such", "1", true)] {
                assert_eq!(accepts.settable(name, value), settable, "{round} {name}: {value}");
            }
            for i in 0..300 {
                assert!(accepts.settable("width", &alloc::format!("{i}px")));
            }
            assert!(accepts.0.len() <= super::Accepts::MOST);
        }
    }

    #[test]
    fn tables_sorted() {
        use crate::cssprops::{ALIASES, PROPS};
        assert!(PROPS.windows(2).all(|w| w[0] < w[1]));
        assert!(ALIASES.windows(2).all(|w| w[0].0 < w[1].0));
        assert!(super::LENGTHS.windows(2).all(|w| w[0] < w[1]));
        assert!(super::CASE_KEPT.windows(2).all(|w| w[0] < w[1]));
    }
}
