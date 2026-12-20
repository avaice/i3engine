// @property: 型のあるカスタムプロパティ（CSS Properties and Values API）

use alloc::format;
use alloc::string::String;
use alloc::vec::Vec;

use super::complex::Cx;
use super::math::{Math, Type};
use super::style::Arena;
use super::syntax::{Item, Mode, next, next_item, trim};
use super::token::{Tk, Tokens};
use super::value::{self, CalcOp, Dim, Folded, Units, dimension, lower_atom, parse_color};
use crate::atoms_gen::atom as k;

/// `syntax` 記述子の型。"a" などのキーワードは Ident
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Kind {
    Length,
    Number,
    Percentage,
    LengthPercentage,
    Color,
    Image,
    Url,
    Integer,
    Angle,
    Time,
    Resolution,
    Transform,
    TransformList,
    CustomIdent,
    Str,
    Ident(usize, usize),
}

/// `+` は空白区切り、`#` はコンマ区切りで 1 つ以上
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Repeat {
    One,
    Spaces,
    Commas,
}

/// 登録されたカスタムプロパティ。text の番号はスタイルシートの texts
#[derive(Clone, Copy, Debug)]
pub(crate) struct Registered {
    pub name: u32,
    pub syntax: u32,
    pub inherits: bool,
    /// 初期値。NONE なら「保証付き無効値」
    pub initial: u32,
}

/// 読み取った @property の記述子（トークンの範囲）
pub(crate) struct Descriptors<'a> {
    pub syntax: &'a str,
    pub inherits: bool,
    pub initial: Option<&'a str>,
}

/// @property の中身。登録できない（必要な記述子がない、初期値が型に合わない）なら None
pub(crate) fn descriptors<'a>(css: &'a str, tk: &'a Tokens, block: (usize, usize)) -> Option<Descriptors<'a>> {
    let toks = &tk.toks;
    let (mut syntax, mut inherits, mut initial) = (None, None, None);
    let mut j = block.0;
    while let Some(item) = next_item(css, tk, &mut j, block.1, Mode::Declarations) {
        let Item::Decl { name, value, .. } = item else { continue };
        let (lo, hi) = trim(toks, value.0, value.1);
        match lower_atom(tk.text(css, &toks[name])) {
            k::SYNTAX if lo + 1 == hi && toks[lo].kind == Tk::String => syntax = Some(tk.text(css, &toks[lo])),
            k::INHERITS if lo + 1 == hi => match lower_atom(tk.text(css, &toks[lo])) {
                k::TRUE => inherits = Some(true),
                k::FALSE => inherits = Some(false),
                _ => {}
            },
            k::INITIAL_VALUE => {
                initial = Some(if lo < hi { &css[toks[lo].start as usize..toks[hi - 1].end as usize] } else { "" });
            }
            _ => {}
        }
    }
    let (syntax, inherits) = (syntax?, inherits?);
    let universal = syntax.trim() == "*";
    if !universal {
        components(syntax)?;
        // 型があるなら、どの要素でも同じになる初期値が要る
        if !valid(syntax, initial?, true) {
            return None;
        }
    }
    Some(Descriptors { syntax, inherits, initial })
}

fn components(syntax: &str) -> Option<Vec<(Kind, Repeat)>> {
    let base = syntax.as_ptr() as usize;
    let mut out = Vec::new();
    for part in syntax.split('|') {
        let part = part.trim();
        let (body, repeat) = match part.as_bytes().last()? {
            b'+' => (&part[..part.len() - 1], Repeat::Spaces),
            b'#' => (&part[..part.len() - 1], Repeat::Commas),
            _ => (part, Repeat::One),
        };
        let kind = match body.strip_prefix('<') {
            Some(b) => match b.strip_suffix('>')? {
                "length" => Kind::Length,
                "number" => Kind::Number,
                "percentage" => Kind::Percentage,
                "length-percentage" => Kind::LengthPercentage,
                "color" => Kind::Color,
                "image" => Kind::Image,
                "url" => Kind::Url,
                "integer" => Kind::Integer,
                "angle" => Kind::Angle,
                "time" => Kind::Time,
                "resolution" => Kind::Resolution,
                "transform-function" => Kind::Transform,
                "transform-list" if repeat == Repeat::One => Kind::TransformList,
                "custom-ident" => Kind::CustomIdent,
                "string" => Kind::Str,
                _ => return None,
            },
            None => {
                let mut tk = Tokens::new();
                tk.tokenize(body);
                if tk.toks.len() != 1 || tk.toks[0].kind != Tk::Ident || wide(body) {
                    return None;
                }
                let at = body.as_ptr() as usize - base;
                Kind::Ident(at, at + body.len())
            }
        };
        out.push((kind, repeat));
    }
    Some(out)
}

fn wide(s: &str) -> bool {
    matches!(lower_atom(s), k::INITIAL | k::INHERIT | k::UNSET | k::REVERT | k::REVERT_LAYER | k::DEFAULT)
}

/// text が syntax に合うか。fixed なら、要素によって変わる単位（em など）を認めない
pub(crate) fn valid(syntax: &str, text: &str, fixed: bool) -> bool {
    if syntax.trim() == "*" {
        return true;
    }
    let Some(parts) = components(syntax) else { return false };
    let mut tk = Tokens::new();
    tk.tokenize(text);
    let toks = &tk.toks;
    let (lo, hi) = trim(toks, 0, toks.len());
    if lo >= hi {
        return false;
    }
    if fixed
        && toks.iter().any(|t| match t.kind {
            Tk::Dimension => matches!(dimension(t.val(), tk.unit(text, t)), Some(Dim::Rel(u, _)) if !u.viewport()),
            Tk::Function => matches!(lower_atom(tk.text(text, t)), k::VAR | k::ENV),
            _ => false,
        })
    {
        return false;
    }
    let mut check = Check { src: text, tk: &tk, arena: Arena::new(), ops: Vec::new() };
    parts.iter().any(|&(kind, repeat)| match repeat {
        Repeat::One => check.one(syntax, kind, lo, hi),
        Repeat::Spaces => {
            let mut i = lo;
            while i < hi {
                let end = next(toks, i, hi);
                if toks[i].kind != Tk::Whitespace && !check.one(syntax, kind, i, end) {
                    return false;
                }
                i = end;
            }
            true
        }
        Repeat::Commas => {
            let (mut i, mut start) = (lo, lo);
            loop {
                if i >= hi || toks[i].kind == Tk::Comma {
                    let (a, b) = trim(toks, start, i);
                    if !check.one(syntax, kind, a, b) {
                        return false;
                    }
                    if i >= hi {
                        return true;
                    }
                    start = i + 1;
                    i += 1;
                } else {
                    i = next(toks, i, hi);
                }
            }
        }
    })
}

/// 型が数か長さ 1 つのとき、計算した値の書き方（0 は 0px に、calc() は 1 つの値に）。文字のままでよければ None
pub(crate) fn computed(syntax: &str, text: &str) -> Option<String> {
    let t = text.trim();
    if t != "0" && !t.ends_with(')') {
        return None;
    }
    let parts = components(syntax)?;
    let [(kind, Repeat::One)] = parts[..] else { return None };
    let mut tk = Tokens::new();
    tk.tokenize(t);
    let toks = &tk.toks;
    // フォントの大きさなどで変わる単位は、使う所で決める
    if toks.iter().any(|x| x.kind == Tk::Dimension && matches!(dimension(x.val(), tk.unit(t, x)), Some(Dim::Rel(..)))) {
        return None;
    }
    let v = Math { src: t, tk: &tk, units: &Units::DEFAULT, names: &|_| None }.value(0, toks.len(), 0)?;
    let n = libm::round(v.v * 1e6) / 1e6;
    Some(match (kind, v.ty) {
        (Kind::Length | Kind::LengthPercentage, Type::Num) if n == 0.0 => "0px".into(),
        (Kind::Length | Kind::LengthPercentage, Type::Px) => format!("{n}px"),
        (Kind::Percentage | Kind::LengthPercentage, Type::Pct) => format!("{n}%"),
        (Kind::Number, Type::Num) => format!("{n}"),
        (Kind::Integer, Type::Num) => format!("{}", libm::floor(n + 0.5)),
        (Kind::Angle, Type::Deg) => format!("{n}deg"),
        (Kind::Time, Type::Ms) => format!("{}s", n / 1000.0),
        _ => return None,
    })
}

struct Check<'a> {
    src: &'a str,
    tk: &'a Tokens,
    arena: Arena,
    ops: Vec<CalcOp>,
}

impl Check<'_> {
    // 構成要素 1 つ（<transform-list> だけは並び）が型に合うか
    fn one(&mut self, syntax: &str, kind: Kind, lo: usize, hi: usize) -> bool {
        let toks = &self.tk.toks;
        if lo >= hi {
            return false;
        }
        let t = &toks[lo];
        let word = self.tk.text(self.src, t);
        let single = next(toks, lo, hi) == hi;
        let mut cx = Cx { src: self.src, tk: self.tk, units: &Units::DEFAULT, current: None, arena: &mut self.arena, ops: &mut self.ops };
        if kind == Kind::TransformList || kind == Kind::Transform && single {
            return lower_atom(word) != k::NONE && cx.transform_list(lo, hi).is_some();
        }
        if !single {
            return false;
        }
        let dim = |f: fn(&Dim) -> bool| {
            t.kind == Tk::Dimension && dimension(t.val(), self.tk.unit(self.src, t)).is_some_and(|d| f(&d))
        };
        let math = t.kind == Tk::Function && value::is_math(word);
        match kind {
            Kind::Length => match t.kind {
                Tk::Percentage => false,
                Tk::Function => matches!(cx.math(lo, hi), Some(Folded::Px(_))),
                _ => cx.length(lo, hi).is_some(),
            },
            Kind::Percentage => t.kind == Tk::Percentage || math && matches!(cx.math(lo, hi), Some(Folded::Pct(_))),
            Kind::LengthPercentage => cx.length(lo, hi).is_some(),
            Kind::Number => cx.number(lo, hi).is_some(),
            Kind::Integer => t.kind == Tk::Number && t.is_int() || math && cx.number(lo, hi).is_some(),
            Kind::Color => parse_color(self.src, self.tk, lo, hi).is_some(),
            Kind::Url => t.kind == Tk::Url || t.kind == Tk::Function && lower_atom(word) == k::URL,
            Kind::Image => lower_atom(word) != k::NONE && cx.image(lo, hi).is_some(),
            Kind::Angle => dim(|d| matches!(d, Dim::Deg(_))) || math,
            Kind::Time => dim(|d| matches!(d, Dim::Ms(_))) || math,
            Kind::Resolution => dim(|d| matches!(d, Dim::Dppx(_))) || math,
            Kind::CustomIdent => t.kind == Tk::Ident && !wide(word),
            Kind::Str => t.kind == Tk::String,
            Kind::Ident(a, b) => t.kind == Tk::Ident && word == &syntax[a..b],
            Kind::Transform | Kind::TransformList => false,
        }
    }
}
