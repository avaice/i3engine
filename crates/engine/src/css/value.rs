// 値の部品: 数、長さと単位、色、calc()。小数は固定小数点で扱う

use alloc::vec::Vec;

use super::math::{self, Math, Type};
use super::props_gen::COLORS;
use super::color;
use super::syntax::{next, skip_ws, trim};
use super::token::{Tk, Token, Tokens};
use crate::atom::Atom;
use crate::atoms_gen::atom as k;

/// 長さの単位は 1/64 px
pub const PX: i32 = 64;
/// 数の固定小数点（1.0 = 65536）。割合は 1% = 65536
pub const ONE: i32 = 1 << 16;

/// 色。0xRRGGBBAA
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub struct Color(pub u32);

impl Color {
    pub const TRANSPARENT: Color = Color(0);
    pub const BLACK: Color = Color(0x0000_00FF);
    pub const WHITE: Color = Color(0xFFFF_FFFF);

    pub fn rgba(self) -> (u8, u8, u8, u8) {
        ((self.0 >> 24) as u8, (self.0 >> 16) as u8, (self.0 >> 8) as u8, self.0 as u8)
    }

    pub fn from_rgba(r: u8, g: u8, b: u8, a: u8) -> Color {
        Color((r as u32) << 24 | (g as u32) << 16 | (b as u32) << 8 | a as u32)
    }
}

/// 長さ・大きさの計算値。`Px` は 1/64 px、`Percent` は 1% = 65536。
/// `Calc` は割合が混ざった式で、`Styles::resolve` に基準の長さを渡して求める
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub enum Len {
    Auto,
    None,
    Normal,
    Content,
    MinContent,
    MaxContent,
    FitContent,
    /// fit-content(長さ) と fit-content(割合)
    FitPx(i32),
    FitPct(i32),
    /// stretch（-webkit-fill-available）
    Stretch,
    Px(i32),
    Percent(i32),
    Calc(u32),
}

impl Len {
    pub const ZERO: Len = Len::Px(0);
}

/// 相対単位
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
#[repr(u8)]
pub(crate) enum Unit {
    Em,
    Rem,
    Ex,
    Ch,
    Cap,
    Ic,
    Lh,
    Rlh,
    Vw,
    Vh,
    Vmin,
    Vmax,
    Cqw,
    Cqh,
    Cqmin,
    Cqmax,
}

pub(crate) const UNITS: [Unit; 16] = [
    Unit::Em,
    Unit::Rem,
    Unit::Ex,
    Unit::Ch,
    Unit::Cap,
    Unit::Ic,
    Unit::Lh,
    Unit::Rlh,
    Unit::Vw,
    Unit::Vh,
    Unit::Vmin,
    Unit::Vmax,
    Unit::Cqw,
    Unit::Cqh,
    Unit::Cqmin,
    Unit::Cqmax,
];

/// 単位を解決するのに要る値（1/64 px）
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub(crate) struct Units {
    pub em: i32,
    pub rem: i32,
    /// 行の高さ（lh と rlh）
    pub lh: i32,
    pub rlh: i32,
    pub vw: i32, // ビューポートの幅
    pub vh: i32,
    /// コンテナの幅と高さ
    pub cqw: i32,
    pub cqh: i32,
    /// この要素のフォント（ch・ic を実際の寸法で解くのに使う）
    pub fam: u32,
    pub weight: u16,
    pub italic: bool,
    /// 1ch・1ic の長さ（1/64 px）。負なら分からない（代わりの値を使う）
    pub ch: i32,
    pub ic: i32,
    pub ex: i32,
    pub cap: i32,
}

impl Unit {
    pub fn viewport(self) -> bool {
        matches!(self, Unit::Vw | Unit::Vh | Unit::Vmin | Unit::Vmax)
    }
}

impl Units {
    pub const DEFAULT: Units = Units { em: 16 * PX, rem: 16 * PX, lh: 16 * PX * 6 / 5, rlh: 16 * PX * 6 / 5, vw: 1024 * PX, vh: 768 * PX, cqw: 1024 * PX, cqh: 768 * PX, fam: 0, weight: 400, italic: false, ch: -1, ic: -1, ex: -1, cap: -1 };

    pub fn resolve(&self, unit: Unit, v: i32) -> i32 {
        let (base, div) = match unit {
            Unit::Em => (self.em, 1),
            Unit::Ic => (if self.ic >= 0 { self.ic } else { self.em }, 1),
            Unit::Rem => (self.rem, 1),
            // フォントの寸法が分からないときは、仕様の代わりの値（ex・ch は em の半分）
            Unit::Ex => (if self.ex >= 0 { self.ex } else { self.em / 2 }, 1),
            Unit::Ch => (if self.ch >= 0 { self.ch } else { self.em / 2 }, 1),
            Unit::Cap => (if self.cap >= 0 { self.cap } else { self.em * 7 / 10 }, 1),
            Unit::Lh => (self.lh, 1),
            Unit::Rlh => (self.rlh, 1),
            Unit::Vw => (self.vw, 100),
            Unit::Vh => (self.vh, 100),
            Unit::Vmin => (self.vw.min(self.vh), 100),
            Unit::Vmax => (self.vw.max(self.vh), 100),
            Unit::Cqw => (self.cqw, 100),
            Unit::Cqh => (self.cqh, 100),
            Unit::Cqmin => (self.cqw.min(self.cqh), 100),
            Unit::Cqmax => (self.cqw.max(self.cqh), 100),
        };
        clamp_i32(((v as i64 * base as i64 / div) + (1 << 15)) >> 16)
    }
}

/// 割合（1% = 65536）を、基準の長さに掛ける
#[inline]
pub(crate) fn percent_of(p: i32, base: i32) -> i32 {
    const DEN: i64 = 100 << 16;
    let n = p as i64 * base as i64;
    clamp_i32(if n >= 0 { (n + DEN / 2) / DEN } else { (n - DEN / 2) / DEN })
}

#[inline]
pub(crate) fn clamp_i32(v: i64) -> i32 {
    v.clamp(-(i32::MAX as i64), i32::MAX as i64) as i32
}

/// 数（小数部 16 ビットの i64）を i32 に切り詰める
#[inline]
pub(crate) fn fx(v: i64) -> i32 {
    clamp_i32(v)
}

pub(crate) enum Dim {
    /// 絶対単位。1/64 px にしたもの
    Px(i32),
    Rel(Unit, i32),
    /// 角度（度）
    Deg(i32),
    Fr(i32),
    /// 解像度（dppx）
    Dppx(i32),
    /// 時間（ミリ秒）
    Ms(f64),
}

// 名前を小文字のアトムにする（固定の表にある名前だけ）
pub(crate) fn lower_atom(s: &str) -> Atom {
    if s.bytes().any(|c| c.is_ascii_uppercase()) {
        let mut buf = [0u8; 40];
        let b = s.as_bytes();
        if b.len() > buf.len() {
            return Atom::EMPTY;
        }
        for (d, c) in buf.iter_mut().zip(b) {
            *d = c.to_ascii_lowercase();
        }
        return core::str::from_utf8(&buf[..b.len()]).ok().and_then(Atom::from_static).unwrap_or(Atom::EMPTY);
    }
    Atom::from_static(s).unwrap_or(Atom::EMPTY)
}

/// 単位つきの数を解釈する。v は数（16.16）
pub(crate) fn dimension(v: i64, unit: &str) -> Option<Dim> {
    let time = v;
    let v = v.clamp(-(1 << 40), 1 << 40);
    let px = |num: i64, den: i64| Dim::Px(clamp_i32((v * num * PX as i64 / den + (1 << 15)) >> 16));
    let rel = |u: Unit| Dim::Rel(u, fx(v));
    Some(match lower_atom(unit) {
        k::PX => px(1, 1),
        k::EM => rel(Unit::Em),
        k::REM => rel(Unit::Rem),
        k::EX | k::REX => rel(Unit::Ex),
        k::CH | k::RCH => rel(Unit::Ch),
        k::CAP | k::RCAP => rel(Unit::Cap),
        k::IC | k::RIC => rel(Unit::Ic),
        k::LH => rel(Unit::Lh),
        k::RLH => rel(Unit::Rlh),
        k::VW | k::VI | k::SVW | k::LVW | k::DVW | k::SVI | k::LVI | k::DVI => rel(Unit::Vw),
        k::VH | k::VB | k::SVH | k::LVH | k::DVH | k::SVB | k::LVB | k::DVB => rel(Unit::Vh),
        k::VMIN | k::SVMIN | k::LVMIN | k::DVMIN => rel(Unit::Vmin),
        k::VMAX | k::SVMAX | k::LVMAX | k::DVMAX => rel(Unit::Vmax),
        k::CQW | k::CQI => rel(Unit::Cqw),
        k::CQH | k::CQB => rel(Unit::Cqh),
        k::CQMIN => rel(Unit::Cqmin),
        k::CQMAX => rel(Unit::Cqmax),
        k::PT => px(4, 3),
        k::PC => px(16, 1),
        k::IN => px(96, 1),
        k::CM => px(9600, 254),
        k::MM => px(960, 254),
        k::Q => px(240, 254),
        k::DEG => Dim::Deg(fx(v)),
        k::GRAD => Dim::Deg(fx(v * 9 / 10)),
        k::RAD => Dim::Deg(fx(v * 5729578 / 100000)),
        k::TURN => Dim::Deg(fx(v * 360)),
        k::FR => Dim::Fr(fx(v)),
        k::DPPX | k::X => Dim::Dppx(fx(v)),
        k::DPI => Dim::Dppx(fx(v / 96)),
        k::DPCM => Dim::Dppx(fx(v * 254 / 9600)),
        // 2 進の誤差が出ないように丸める
        k::S => Dim::Ms(libm::round(time as f64 / 6.5536) / 10.0),
        k::MS => Dim::Ms(libm::round(time as f64 / 65.536) / 1000.0),
        _ => return None,
    })
}

// ---- 色 ----

fn round_div(n: i64, d: i64) -> i64 {
    if n >= 0 { (n + d / 2) / d } else { (n - d / 2) / d }
}

// 0〜1（16.16）を 0〜255 にする
fn unit_to_u8(v: i64) -> u8 {
    round_div(v.clamp(0, ONE as i64) * 255, ONE as i64) as u8
}

fn hex_color(s: &str) -> Option<Color> {
    let b = s.as_bytes();
    let h = |c: u8| (c as char).to_digit(16);
    let mut v = [0u32; 8];
    if b.len() > 8 {
        return None;
    }
    for (d, &c) in v.iter_mut().zip(b) {
        *d = h(c)?;
    }
    Some(match b.len() {
        3 => Color((v[0] * 17) << 24 | (v[1] * 17) << 16 | (v[2] * 17) << 8 | 0xFF),
        4 => Color((v[0] * 17) << 24 | (v[1] * 17) << 16 | (v[2] * 17) << 8 | (v[3] * 17)),
        6 => Color((v[0] * 16 + v[1]) << 24 | (v[2] * 16 + v[3]) << 16 | (v[4] * 16 + v[5]) << 8 | 0xFF),
        8 => Color((v[0] * 16 + v[1]) << 24 | (v[2] * 16 + v[3]) << 16 | (v[4] * 16 + v[5]) << 8 | (v[6] * 16 + v[7])),
        _ => return None,
    })
}

pub(crate) fn named_color(name: &str) -> Option<Color> {
    let mut buf = [0u8; 24];
    let b = name.as_bytes();
    if b.len() > buf.len() {
        return None;
    }
    for (d, c) in buf.iter_mut().zip(b) {
        *d = c.to_ascii_lowercase();
    }
    let key = &buf[..b.len()];
    COLORS.binary_search_by(|(n, _)| n.as_bytes().cmp(key)).ok().map(|i| Color(COLORS[i].1))
}

// hsl → rgb。h は度、s と l は 0〜1（すべて 16.16）
fn hsl_to_rgb(h: i64, s: i64, l: i64) -> [i64; 3] {
    let one = ONE as i64;
    let h = h.rem_euclid(360 * one);
    let (s, l) = (s.clamp(0, one), l.clamp(0, one));
    let a = (s * l.min(one - l)) >> 16;
    let f = |n: i64| {
        let kk = (n * one + h / 30) % (12 * one);
        let m = (kk - 3 * one).min(9 * one - kk).min(one).max(-one);
        l - ((a * m) >> 16)
    };
    [f(0), f(8), f(4)]
}

/// 色を値として解釈したもの
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum ColorValue {
    Rgba(Color),
    Current,
    /// currentcolor を混ぜる色など。currentcolor が決まってから求める
    Deferred,
}

struct Args<'a> {
    src: &'a str,
    tk: &'a Tokens,
    i: usize,
    hi: usize,
}

#[derive(Clone, Copy, PartialEq)]
enum Arg {
    Num(i64),
    Pct(i64),
    Deg(i64),
    None,
}

impl Args<'_> {
    fn ws(&mut self) {
        self.i = skip_ws(&self.tk.toks, self.i, self.hi);
    }

    fn done(&mut self) -> bool {
        self.ws();
        self.i >= self.hi
    }

    fn eat(&mut self, kind: Tk) -> bool {
        self.ws();
        if self.i < self.hi && self.tk.toks[self.i].kind == kind {
            self.i += 1;
            return true;
        }
        false
    }

    fn eat_delim(&mut self, c: u8) -> bool {
        self.ws();
        if self.i < self.hi && self.tk.toks[self.i].is_delim(c) {
            self.i += 1;
            return true;
        }
        false
    }

    fn arg(&mut self) -> Option<Arg> {
        self.ws();
        let t = self.tk.toks.get(self.i).filter(|_| self.i < self.hi)?;
        let v = match t.kind {
            Tk::Number => Arg::Num(t.val()),
            Tk::Percentage => Arg::Pct(t.val()),
            Tk::Dimension => match dimension(t.val(), self.tk.unit(self.src, t))? {
                Dim::Deg(d) => Arg::Deg(d as i64),
                _ => return None,
            },
            Tk::Ident if self.tk.text(self.src, t).eq_ignore_ascii_case("none") => Arg::None,
            Tk::Function => {
                // calc() の中が数だけなら受け付ける
                let close = (t.c as usize).min(self.hi);
                let mut ops = Vec::new();
                let v = if is_math(self.tk.text(self.src, t))
                    && parse_calc(self.src, self.tk, self.i, close + 1, &Units::DEFAULT, &mut ops).is_some()
                {
                    match fold(&ops)? {
                        Folded::Num(n) => Arg::Num(n as i64),
                        Folded::Pct(p) => Arg::Pct(p as i64),
                        _ => return None,
                    }
                } else {
                    return None;
                };
                self.i = close;
                v
            }
            _ => return None,
        };
        self.i += 1;
        Some(v)
    }
}

fn alpha_u8(a: Arg) -> u8 {
    match a {
        Arg::Num(n) => unit_to_u8(n),
        Arg::Pct(p) => unit_to_u8(p / 100),
        _ => 0,
    }
}

// rgb() hsl() hwb() の引数。新旧の書き方（カンマ区切り・空白区切り）を読む
fn color_function(src: &str, tk: &Tokens, t: &Token, idx: usize, hi: usize) -> Option<Color> {
    let name = lower_atom(tk.text(src, t));
    let close = (t.c as usize).min(hi);
    let mut p = Args { src, tk, i: idx + 1, hi: close };
    let first = p.arg()?;
    let legacy = p.eat(Tk::Comma);
    let second = p.arg()?;
    if legacy && !p.eat(Tk::Comma) {
        return None;
    }
    let third = p.arg()?;
    let mut alpha = Arg::Num(ONE as i64);
    if if legacy { p.eat(Tk::Comma) } else { p.eat_delim(b'/') } {
        alpha = p.arg()?;
        if matches!(alpha, Arg::Deg(_)) || (legacy && alpha == Arg::None) {
            return None;
        }
    }
    if !p.done() {
        return None;
    }
    let args = [first, second, third];
    if legacy && args.contains(&Arg::None) {
        return None;
    }
    let a = alpha_u8(alpha);
    let one = ONE as i64;
    let frac = |v: Arg| match v {
        Arg::Pct(p) => Some(p / 100),
        Arg::Num(n) if !legacy => Some(n / 100),
        Arg::None => Some(0),
        _ => None,
    };
    let hue = |v: Arg| match v {
        Arg::Num(n) | Arg::Deg(n) => Some(n),
        Arg::None => Some(0),
        _ => None,
    };
    let rgb = match name {
        k::RGB | k::RGBA => {
            // 旧式は「全部が数」か「全部が割合」
            let all_pct = args.iter().all(|v| matches!(v, Arg::Pct(_)));
            let all_num = args.iter().all(|v| matches!(v, Arg::Num(_)));
            if legacy && !all_pct && !all_num {
                return None;
            }
            let ch = |v: Arg| match v {
                Arg::Num(n) => Some(round_div(n.clamp(0, 255 * one), one)),
                Arg::Pct(p) => Some(round_div(p.clamp(0, 100 * one) * 255, 100 * one)),
                Arg::None => Some(0),
                _ => None,
            };
            [ch(first)?, ch(second)?, ch(third)?]
        }
        k::HSL | k::HSLA => {
            let c = hsl_to_rgb(hue(first)?, frac(second)?, frac(third)?);
            [unit_to_u8(c[0]) as i64, unit_to_u8(c[1]) as i64, unit_to_u8(c[2]) as i64]
        }
        k::HWB if !legacy => {
            let (w, b) = (frac(second)?.clamp(0, one), frac(third)?.clamp(0, one));
            if w + b >= one {
                let g = unit_to_u8(w * one / (w + b)) as i64;
                [g, g, g]
            } else {
                let c = hsl_to_rgb(hue(first)?, one, one / 2);
                let f = |v: i64| unit_to_u8(((v * (one - w - b)) >> 16) + w) as i64;
                [f(c[0]), f(c[1]), f(c[2])]
            }
        }
        _ => return None,
    };
    Some(Color::from_rgba(rgb[0] as u8, rgb[1] as u8, rgb[2] as u8, a))
}

/// 色。値がちょうど 1 つの色のときだけ Some
pub(crate) fn parse_color(src: &str, tk: &Tokens, lo: usize, hi: usize) -> Option<ColorValue> {
    resolve_color(src, tk, lo, hi, None)
}

/// `parse_color` と同じ。current を渡すと、currentcolor を混ぜる色も求める
pub(crate) fn resolve_color(src: &str, tk: &Tokens, lo: usize, hi: usize, current: Option<Color>) -> Option<ColorValue> {
    let toks = &tk.toks;
    let (lo, hi) = trim(toks, lo, hi);
    if lo >= hi || next(toks, lo, hi) != hi {
        return None;
    }
    let t = &toks[lo];
    match t.kind {
        Tk::Hash => hex_color(tk.text(src, t)).map(ColorValue::Rgba),
        Tk::Ident => {
            let s = tk.text(src, t);
            if s.eq_ignore_ascii_case("currentcolor") {
                return Some(ColorValue::Current);
            }
            if s.eq_ignore_ascii_case("transparent") {
                return Some(ColorValue::Rgba(Color::TRANSPARENT));
            }
            named_color(s).map(ColorValue::Rgba)
        }
        Tk::Function if lower_atom(tk.text(src, t)) == k::LIGHT_DARK => {
            // color-scheme に未対応なので、いつも明るい配色の側（1 つ目）を使う
            let close = (t.c as usize).min(hi);
            let mut comma = lo + 1;
            while comma < close && toks[comma].kind != Tk::Comma {
                comma = next(toks, comma, close);
            }
            if comma >= close || toks[lo + 1..comma].iter().any(|t| t.kind == Tk::Function && t.c as usize > comma) {
                return None;
            }
            // 2 つ目も色として正しいこと。入れ子の light-dark() は受け付けない
            let inner = |a: usize, b: usize| {
                let (a, b) = trim(toks, a, b);
                if a < b && toks[a].kind == Tk::Function && lower_atom(tk.text(src, &toks[a])) == k::LIGHT_DARK {
                    return None;
                }
                resolve_color(src, tk, a, b, current)
            };
            inner(comma + 1, close)?;
            inner(lo + 1, comma)
        }
        Tk::Function => {
            if !color::is_modern(src, tk, lo) {
                return color_function(src, tk, t, lo, hi).map(ColorValue::Rgba);
            }
            let mut r = color::Reader { src, tk, current, deferred: false };
            let c = r.function(lo, hi)?;
            Some(if r.deferred { ColorValue::Deferred } else { ColorValue::Rgba(c) })
        }
        _ => None,
    }
}

// ---- calc() ----

/// 式（逆ポーランド記法）の 1 要素
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub enum CalcOp {
    /// 数（16.16）
    Num(i32),
    /// 長さ（1/64 px）
    Px(i32),
    /// 割合（1% = 65536）
    Pct(i32),
    Add,
    Sub,
    Mul,
    Div,
    /// 直前の n 個の最小・最大
    Min(u8),
    Max(u8),
    /// 直前の 3 個（下限, 値, 上限）
    Clamp,
}

pub(crate) fn is_math(name: &str) -> bool {
    math::is_function(lower_atom(name))
}

const MAX_CALC_DEPTH: u32 = 24;
const MAX_CALC_OPS: usize = 96;

struct CalcParser<'a> {
    src: &'a str,
    tk: &'a Tokens,
    units: &'a Units,
    ops: &'a mut Vec<CalcOp>,
}

impl CalcParser<'_> {
    // sin() や round()、pi など、その場で 1 つの値になるもの
    fn constant(&mut self, lo: usize, hi: usize) -> Option<()> {
        self.push(Math { src: self.src, tk: self.tk, units: self.units, names: &|_| None }.value(lo, hi, 0)?)
    }

    fn push(&mut self, v: math::Value) -> Option<()> {
        self.ops.push(match v.ty {
            Type::Num => CalcOp::Num(math::fixed(v.v)),
            Type::Pct => CalcOp::Pct(math::fixed(v.v)),
            Type::Px => CalcOp::Px(libm::round(v.v * PX as f64) as i32),
            _ => return None,
        });
        Some(())
    }

    // 和: 積 ( (+|-) 積 )*。+ と - の前後には空白が要る
    fn sum(&mut self, mut i: usize, hi: usize, depth: u32) -> Option<()> {
        let toks = &self.tk.toks;
        if depth > MAX_CALC_DEPTH {
            return None;
        }
        // 最上位の + - で区切る
        let (lo, hi) = trim(toks, i, hi);
        i = lo;
        let mut start = lo;
        let mut pending: Option<CalcOp> = None;
        loop {
            let at_op = i < hi
                && (toks[i].is_delim(b'+') || toks[i].is_delim(b'-'))
                && i > lo
                && toks[i - 1].kind == Tk::Whitespace
                && i + 1 < hi
                && toks[i + 1].kind == Tk::Whitespace;
            if i >= hi || at_op {
                self.product(start, i, depth)?;
                if let Some(op) = pending {
                    self.ops.push(op);
                }
                if i >= hi {
                    return (self.ops.len() <= MAX_CALC_OPS).then_some(());
                }
                pending = Some(if toks[i].is_delim(b'+') { CalcOp::Add } else { CalcOp::Sub });
                i += 1;
                start = i;
            } else {
                i = next(toks, i, hi);
            }
        }
    }

    fn product(&mut self, lo: usize, hi: usize, depth: u32) -> Option<()> {
        let toks = &self.tk.toks;
        let (lo, hi) = trim(toks, lo, hi);
        // 長さどうしの掛け算や割り算を含むもの
        let op = |t: &super::token::Token| t.is_delim(b'*') || t.is_delim(b'/');
        if toks[lo..hi].iter().any(op)
            && let Some(v) = (Math { src: self.src, tk: self.tk, units: self.units, names: &|_| None }).product(lo, hi, depth)
        {
            return self.push(v);
        }
        let mut i = lo;
        let mut start = lo;
        let mut pending: Option<CalcOp> = None;
        loop {
            let at_op = i < hi && (toks[i].is_delim(b'*') || toks[i].is_delim(b'/'));
            if i >= hi || at_op {
                self.value(start, i, depth)?;
                if let Some(op) = pending {
                    self.ops.push(op);
                }
                if i >= hi {
                    return Some(());
                }
                pending = Some(if toks[i].is_delim(b'*') { CalcOp::Mul } else { CalcOp::Div });
                i += 1;
                start = i;
            } else {
                i = next(toks, i, hi);
            }
        }
    }

    fn value(&mut self, lo: usize, hi: usize, depth: u32) -> Option<()> {
        let toks = &self.tk.toks;
        let (lo, hi) = trim(toks, lo, hi);
        if lo >= hi || next(toks, lo, hi) != hi {
            return None;
        }
        let t = &toks[lo];
        let close = (t.c as usize).min(hi);
        match t.kind {
            Tk::Number => self.ops.push(CalcOp::Num(fx(t.val()))),
            Tk::Percentage => self.ops.push(CalcOp::Pct(fx(t.val()))),
            Tk::Dimension => match dimension(t.val(), self.tk.unit(self.src, t))? {
                Dim::Px(v) => self.ops.push(CalcOp::Px(v)),
                Dim::Rel(u, v) => self.ops.push(CalcOp::Px(self.units.resolve(u, v))),
                _ => return None,
            },
            Tk::LParen => self.sum(lo + 1, close, depth + 1)?,
            Tk::Function => {
                let name = lower_atom(self.tk.text(self.src, t));
                match name {
                    k::CALC | k::_WEBKIT_CALC => self.sum(lo + 1, close, depth + 1)?,
                    k::MIN | k::MAX | k::CLAMP => {
                        // 引数を最上位のカンマで分ける
                        let mut n = 0u32;
                        let mut start = lo + 1;
                        let mut i = lo + 1;
                        loop {
                            if i >= close || toks[i].kind == Tk::Comma {
                                let (a, b) = trim(toks, start, i);
                                // clamp() の none は、上限・下限なし
                                if name == k::CLAMP && a + 1 == b && lower_atom(self.tk.text(self.src, &toks[a])) == k::NONE {
                                    self.ops.push(CalcOp::Px(if n == 0 { -i32::MAX } else { i32::MAX }));
                                } else {
                                    self.sum(start, i, depth + 1)?;
                                }
                                n += 1;
                                if i >= close {
                                    break;
                                }
                                start = i + 1;
                                i += 1;
                            } else {
                                i = next(toks, i, close);
                            }
                        }
                        match name {
                            k::CLAMP if n == 3 => self.ops.push(CalcOp::Clamp),
                            k::MIN if n <= 32 => self.ops.push(CalcOp::Min(n as u8)),
                            k::MAX if n <= 32 => self.ops.push(CalcOp::Max(n as u8)),
                            _ => return None,
                        }
                    }
                    _ => self.constant(lo, hi)?,
                }
            }
            Tk::Ident => self.constant(lo, hi)?,
            _ => return None,
        }
        Some(())
    }
}

/// calc() min() max() clamp() を式にする。lo は関数のトークン、hi はその閉じ括弧の次
pub(crate) fn parse_calc(
    src: &str,
    tk: &Tokens,
    lo: usize,
    hi: usize,
    units: &Units,
    ops: &mut Vec<CalcOp>,
) -> Option<()> {
    ops.clear();
    CalcParser { src, tk, units, ops }.value(lo, hi, 0)
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum Folded {
    Num(i32),
    Px(i32),
    Pct(i32),
    /// 割合と長さが混ざっていて、基準の長さが決まるまで求められない
    Mixed,
}

// 式の途中の値。長さは px + pct×基準 の形で持つ
#[derive(Clone, Copy)]
struct Lin {
    num: bool,
    v: i64,   // 数、または px
    pct: i64, // 割合
    mixed: bool,
}

/// 式を計算する。型が合わなければ None
pub(crate) fn fold(ops: &[CalcOp]) -> Option<Folded> {
    let mut st: [Lin; 40] = [Lin { num: true, v: 0, pct: 0, mixed: false }; 40];
    let mut n = 0usize;
    for op in ops {
        match *op {
            CalcOp::Num(v) => {
                st[n] = Lin { num: true, v: v as i64, pct: 0, mixed: false };
                n += 1;
            }
            CalcOp::Px(v) => {
                st[n] = Lin { num: false, v: v as i64, pct: 0, mixed: false };
                n += 1;
            }
            CalcOp::Pct(v) => {
                st[n] = Lin { num: false, v: 0, pct: v as i64, mixed: false };
                n += 1;
            }
            CalcOp::Add | CalcOp::Sub => {
                if n < 2 {
                    return None;
                }
                let (a, b) = (st[n - 2], st[n - 1]);
                if a.num != b.num {
                    return None;
                }
                let s = if *op == CalcOp::Add { 1 } else { -1 };
                st[n - 2] = Lin { num: a.num, v: a.v + s * b.v, pct: a.pct + s * b.pct, mixed: a.mixed || b.mixed };
                n -= 1;
            }
            CalcOp::Mul => {
                if n < 2 {
                    return None;
                }
                let (a, b) = (st[n - 2], st[n - 1]);
                let (x, f) = if b.num {
                    (a, b.v)
                } else if a.num {
                    (b, a.v)
                } else {
                    return None;
                };
                st[n - 2] = Lin { num: x.num, v: mul16(x.v, f), pct: mul16(x.pct, f), mixed: x.mixed };
                n -= 1;
            }
            CalcOp::Div => {
                if n < 2 {
                    return None;
                }
                let (a, b) = (st[n - 2], st[n - 1]);
                if !b.num || b.v == 0 {
                    return None;
                }
                st[n - 2] = Lin { num: a.num, v: div16(a.v, b.v), pct: div16(a.pct, b.v), mixed: a.mixed };
                n -= 1;
            }
            CalcOp::Min(_) | CalcOp::Max(_) | CalcOp::Clamp => {
                let k = match *op {
                    CalcOp::Min(k) | CalcOp::Max(k) => k as usize,
                    _ => 3,
                };
                if k == 0 || n < k {
                    return None;
                }
                let args = &st[n - k..n];
                if args.iter().any(|a| a.num != args[0].num) {
                    return None;
                }
                // 割合が混ざると、基準の長さなしには大小が決まらない
                let pure_pct = args.iter().all(|a| a.v == 0 && !a.mixed) && !args[0].num;
                let mixed = args.iter().any(|a| a.mixed || a.pct != 0) && !pure_pct;
                let pick = |f: fn(&Lin) -> i64| -> i64 {
                    match *op {
                        CalcOp::Min(_) => args.iter().map(f).min().unwrap_or(0),
                        CalcOp::Max(_) => args.iter().map(f).max().unwrap_or(0),
                        _ => f(&args[1]).min(f(&args[2])).max(f(&args[0])),
                    }
                };
                let r = Lin { num: args[0].num, v: pick(|a| a.v), pct: pick(|a| a.pct), mixed };
                n -= k;
                st[n] = r;
                n += 1;
            }
        }
        if n >= st.len() {
            return None;
        }
        // 途中の値が大きくなりすぎないようにする
        let top = &mut st[n - 1];
        top.v = top.v.clamp(-CALC_LIMIT, CALC_LIMIT);
        top.pct = top.pct.clamp(-CALC_LIMIT, CALC_LIMIT);
    }
    if n != 1 {
        return None;
    }
    let r = st[0];
    Some(if r.mixed || (!r.num && r.v != 0 && r.pct != 0) {
        Folded::Mixed
    } else if r.num {
        Folded::Num(fx(r.v))
    } else if r.pct != 0 {
        Folded::Pct(fx(r.pct))
    } else {
        Folded::Px(fx(r.v))
    })
}

// 計算の途中の値は、この範囲に収める
const CALC_LIMIT: i64 = 1 << 46;

// 片方が数（16.16）の掛け算
fn mul16(a: i64, b: i64) -> i64 {
    ((a as i128 * b as i128) >> 16).clamp(-(CALC_LIMIT as i128), CALC_LIMIT as i128) as i64
}

// 数（16.16）での割り算。0 で割ったら 0
fn div16(a: i64, b: i64) -> i64 {
    if b == 0 {
        return 0;
    }
    (((a as i128) << 16) / b as i128).clamp(-(CALC_LIMIT as i128), CALC_LIMIT as i128) as i64
}

/// 式を、基準の長さ（1/64 px）を与えて計算する
pub(crate) fn eval(ops: &[CalcOp], base: i32) -> i32 {
    let mut st = [0i64; 40];
    let mut n = 0usize;
    for op in ops {
        match *op {
            CalcOp::Num(v) | CalcOp::Px(v) => {
                st[n] = v as i64;
                n += 1;
            }
            CalcOp::Pct(v) => {
                st[n] = percent_of(v, base) as i64;
                n += 1;
            }
            CalcOp::Min(k) | CalcOp::Max(k) => {
                let k = k as usize;
                if k == 0 || n < k {
                    return 0;
                }
                let a = &st[n - k..n];
                let r = if matches!(op, CalcOp::Min(_)) { a.iter().min() } else { a.iter().max() };
                let r = *r.unwrap_or(&0);
                n -= k;
                st[n] = r;
                n += 1;
            }
            CalcOp::Clamp => {
                if n < 3 {
                    return 0;
                }
                st[n - 3] = st[n - 2].min(st[n - 1]).max(st[n - 3]);
                n -= 2;
            }
            _ => {
                if n < 2 {
                    return 0;
                }
                let (a, b) = (st[n - 2], st[n - 1]);
                st[n - 2] = match op {
                    CalcOp::Add => a + b,
                    CalcOp::Sub => a - b,
                    // 掛け算と割り算は、片方が数（16.16）
                    CalcOp::Mul => mul16(a, b),
                    _ => div16(a, b),
                };
                n -= 1;
            }
        }
        if n >= st.len() || n == 0 {
            return 0;
        }
        st[n - 1] = st[n - 1].clamp(-CALC_LIMIT, CALC_LIMIT);
    }
    if n == 1 { clamp_i32(st[0]) } else { 0 }
}
