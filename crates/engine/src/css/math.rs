// 計算関数（CSS Values and Units 4 の 10 章）を、その場で 1 つの数にする。
// 長さと割合が混ざる式は value::CalcOp の方で扱う

use core::f64::consts::PI;

use super::syntax::{next, trim};
use super::token::{Tk, Tokens};
use super::value::{Dim, ONE, PX, Units, dimension, lower_atom};
use crate::atom::Atom;
use crate::atoms_gen::atom as k;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum Type {
    Num,
    Px,
    Pct,
    Deg,
    Ms,
    Dppx,
    /// 単位の積（px, %, deg, ms, dppx の次数）
    Mul([i8; 5]),
}

const SIMPLE: [Type; 5] = [Type::Px, Type::Pct, Type::Deg, Type::Ms, Type::Dppx];

impl Type {
    fn powers(self) -> [i8; 5] {
        match self {
            Type::Mul(p) => p,
            t => SIMPLE.map(|s| (s == t) as i8),
        }
    }

    // 掛けた（割った）ものの単位
    fn times(self, b: Type, divide: bool) -> Type {
        let (mut p, b) = (self.powers(), b.powers());
        for (p, b) in p.iter_mut().zip(b) {
            *p = p.saturating_add(if divide { -b } else { b });
        }
        match SIMPLE.into_iter().find(|s| s.powers() == p) {
            Some(t) => t,
            None if p == [0; 5] => Type::Num,
            None => Type::Mul(p),
        }
    }
}

/// 単位つきの値（長さは px、角度は度、時間はミリ秒）
#[derive(Clone, Copy, Debug)]
pub(crate) struct Value {
    pub v: f64,
    pub ty: Type,
}

pub(crate) struct Math<'a> {
    pub src: &'a str,
    pub tk: &'a Tokens,
    pub units: &'a Units,
    /// 相対色の成分（r、g、b など）
    pub names: &'a dyn Fn(Atom) -> Option<f64>,
}

const MAX_DEPTH: u32 = 24;

pub(crate) fn is_function(name: Atom) -> bool {
    matches!(
        name,
        k::CALC | k::_WEBKIT_CALC | k::MIN | k::MAX | k::CLAMP | k::ROUND | k::MOD | k::REM | k::SIN | k::COS | k::TAN | k::ASIN
            | k::ACOS | k::ATAN | k::ATAN2 | k::POW | k::SQRT | k::HYPOT | k::LOG | k::EXP | k::ABS | k::SIGN
    )
}

pub(crate) fn constant(name: Atom) -> Option<f64> {
    Some(match name {
        k::E => core::f64::consts::E,
        k::PI => PI,
        k::INFINITY => f64::INFINITY,
        k::_INFINITY => f64::NEG_INFINITY,
        k::NAN => f64::NAN,
        _ => return None,
    })
}

impl Value {
    fn num(v: f64) -> Value {
        Value { v, ty: Type::Num }
    }

    // 三角関数の引数（数ならラジアン）
    fn radians(self) -> Option<f64> {
        match self.ty {
            Type::Num => Some(self.v),
            Type::Deg => Some(self.v * PI / 180.0),
            _ => None,
        }
    }
}

// 16.16 にする。大きすぎる値は端に寄せる
pub(crate) fn fixed(v: f64) -> i32 {
    libm::round(v * ONE as f64) as i32
}

impl Math<'_> {
    /// 値 1 つ（数か計算関数）
    pub fn value(&self, lo: usize, hi: usize, depth: u32) -> Option<Value> {
        let toks = &self.tk.toks;
        let (lo, hi) = trim(toks, lo, hi);
        if lo >= hi || next(toks, lo, hi) != hi || depth > MAX_DEPTH {
            return None;
        }
        let t = &toks[lo];
        let close = (t.c as usize).min(hi);
        let (px, one) = (PX as f64, ONE as f64);
        match t.kind {
            Tk::Number => Some(Value::num(t.num() as f64 / one)),
            Tk::Percentage => Some(Value { v: t.num() as f64 / one, ty: Type::Pct }),
            Tk::Dimension => {
                let (v, ty) = match dimension(t.num(), self.tk.unit(self.src, t))? {
                    Dim::Px(v) => (v as f64 / px, Type::Px),
                    Dim::Rel(u, v) => (self.units.resolve(u, v) as f64 / px, Type::Px),
                    Dim::Deg(v) => (v as f64 / one, Type::Deg),
                    Dim::Dppx(v) => (v as f64 / one, Type::Dppx),
                    Dim::Ms(v) => (v, Type::Ms),
                    Dim::Fr(_) => return None,
                };
                Some(Value { v, ty })
            }
            Tk::Ident => {
                let name = lower_atom(self.tk.text(self.src, t));
                (self.names)(name).or_else(|| constant(name)).map(Value::num)
            }
            Tk::LParen => self.sum(lo + 1, close, depth + 1),
            Tk::Function => self.function(lower_atom(self.tk.text(self.src, t)), lo + 1, close, depth + 1),
            _ => None,
        }
    }

    fn sum(&self, lo: usize, hi: usize, depth: u32) -> Option<Value> {
        let toks = &self.tk.toks;
        let (lo, hi) = trim(toks, lo, hi);
        let (mut i, mut start, mut sign) = (lo, lo, 1.0);
        let mut total: Option<Value> = None;
        loop {
            let at_op = i > lo
                && i + 1 < hi
                && (toks[i].is_delim(b'+') || toks[i].is_delim(b'-'))
                && toks[i - 1].kind == Tk::Whitespace
                && toks[i + 1].kind == Tk::Whitespace;
            if i < hi && !at_op {
                i = next(toks, i, hi);
                continue;
            }
            let p = self.product(start, i, depth)?;
            total = Some(match total {
                None => p,
                Some(t) if t.ty == p.ty => Value { v: t.v + sign * p.v, ty: t.ty },
                Some(_) => return None,
            });
            if i >= hi {
                return total;
            }
            sign = if toks[i].is_delim(b'+') { 1.0 } else { -1.0 };
            i += 1;
            start = i;
        }
    }

    pub fn product(&self, lo: usize, hi: usize, depth: u32) -> Option<Value> {
        let toks = &self.tk.toks;
        let (lo, hi) = trim(toks, lo, hi);
        let (mut i, mut start, mut divide) = (lo, lo, false);
        let mut total: Option<Value> = None;
        loop {
            if i < hi && !toks[i].is_delim(b'*') && !toks[i].is_delim(b'/') {
                i = next(toks, i, hi);
                continue;
            }
            let p = self.value(start, i, depth)?;
            total = Some(match total {
                None => p,
                Some(t) => Value { v: if divide { t.v / p.v } else { t.v * p.v }, ty: t.ty.times(p.ty, divide) },
            });
            if i >= hi {
                return total;
            }
            divide = toks[i].is_delim(b'/');
            i += 1;
            start = i;
        }
    }

    fn function(&self, name: Atom, lo: usize, hi: usize, depth: u32) -> Option<Value> {
        if !is_function(name) {
            return None;
        }
        let toks = &self.tk.toks;
        if matches!(name, k::CALC | k::_WEBKIT_CALC) {
            return self.sum(lo, hi, depth);
        }
        // 引数をコンマで分ける。round() の最初の引数は丸め方のこともある
        let mut args = [Value::num(0.0); 32];
        let mut n = 0;
        let mut how = k::NEAREST;
        let (mut i, mut start) = (lo, lo);
        loop {
            if i < hi && toks[i].kind != Tk::Comma {
                i = next(toks, i, hi);
                continue;
            }
            let (a, b) = trim(toks, start, i);
            let word = if a + 1 == b && toks[a].kind == Tk::Ident { lower_atom(self.tk.text(self.src, &toks[a])) } else { Atom::EMPTY };
            if name == k::ROUND && start == lo && matches!(word, k::NEAREST | k::UP | k::DOWN | k::TO_ZERO) {
                how = word;
            } else if name == k::CLAMP && word == k::NONE {
                let v = if n == 0 { f64::NEG_INFINITY } else { f64::INFINITY };
                *args.get_mut(n)? = Value { v, ty: if n == 0 { Type::Num } else { args[1].ty } };
                n += 1;
            } else {
                *args.get_mut(n)? = self.sum(a, b, depth)?;
                n += 1;
            }
            if i >= hi {
                break;
            }
            i += 1;
            start = i;
        }
        if name == k::CLAMP && args[0].v == f64::NEG_INFINITY {
            args[0].ty = args[1].ty;
        }
        let args = &args[..n];
        let first = *args.first()?;
        let same = args.iter().all(|a| a.ty == first.ty);
        let keep = |v: f64| Some(Value { v, ty: first.ty });
        let plain = |v: f64| Some(Value::num(v));
        match (name, args) {
            (k::MIN, _) if same => keep(args.iter().fold(f64::INFINITY, |a, b| a.min(b.v))),
            (k::MAX, _) if same => keep(args.iter().fold(f64::NEG_INFINITY, |a, b| a.max(b.v))),
            (k::CLAMP, [a, b, c]) if same => keep(b.v.min(c.v).max(a.v)),
            (k::ROUND, [a]) if a.ty == Type::Num => keep(round(how, a.v, 1.0)),
            (k::ROUND, [a, b]) if same => keep(round(how, a.v, b.v)),
            (k::MOD, [a, b]) if same => keep(a.v - b.v * libm::floor(a.v / b.v)),
            (k::REM, [a, b]) if same => keep(libm::fmod(a.v, b.v)),
            (k::SIN, [a]) => plain(libm::sin(a.radians()?)),
            (k::COS, [a]) => plain(libm::cos(a.radians()?)),
            (k::TAN, [a]) => plain(libm::tan(a.radians()?)),
            (k::ASIN | k::ACOS | k::ATAN, [a]) if a.ty == Type::Num => {
                let r = match name {
                    k::ASIN => libm::asin(a.v),
                    k::ACOS => libm::acos(a.v),
                    _ => libm::atan(a.v),
                };
                Some(Value { v: r * 180.0 / PI, ty: Type::Deg })
            }
            (k::ATAN2, [a, b]) if same => Some(Value { v: libm::atan2(a.v, b.v) * 180.0 / PI, ty: Type::Deg }),
            (k::POW, [a, b]) if same && a.ty == Type::Num => plain(libm::pow(a.v, b.v)),
            (k::SQRT, [a]) if a.ty == Type::Num => plain(libm::sqrt(a.v)),
            (k::HYPOT, _) if same => keep(libm::sqrt(args.iter().map(|a| a.v * a.v).sum())),
            (k::LOG, [a]) if a.ty == Type::Num => plain(libm::log(a.v)),
            (k::LOG, [a, b]) if same && a.ty == Type::Num => plain(libm::log(a.v) / libm::log(b.v)),
            (k::EXP, [a]) if a.ty == Type::Num => plain(libm::exp(a.v)),
            (k::ABS, [a]) => keep(a.v.abs()),
            (k::SIGN, [a]) => plain(if a.v > 0.0 { 1.0 } else if a.v < 0.0 { -1.0 } else { a.v }),
            _ => None,
        }
    }
}

fn round(how: Atom, v: f64, step: f64) -> f64 {
    let step = step.abs();
    if step == 0.0 || v.is_infinite() && step.is_infinite() {
        return f64::NAN;
    }
    if v.is_infinite() {
        return v;
    }
    if step.is_infinite() {
        return match how {
            k::UP if v > 0.0 => f64::INFINITY,
            k::DOWN if v < 0.0 => f64::NEG_INFINITY,
            _ => 0.0,
        };
    }
    let n = v / step;
    step * match how {
        k::UP => libm::ceil(n),
        k::DOWN => libm::floor(n),
        k::TO_ZERO => libm::trunc(n),
        _ => libm::floor(n + 0.5),
    }
}
