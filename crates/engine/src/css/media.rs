// @media の評価。環境（ビューポートの大きさなど）は呼び出し側が渡す

use super::contain::Container;
use super::style::{CONTAINER_INLINE, CONTAINER_SIZE};
use super::syntax::{next, skip_ws, trim};
use super::token::{Tk, Tokens};
use super::value::{self, Dim, PX, lower_atom};
use crate::atom::Atom;
use crate::atoms_gen::atom as k;

/// スタイルを計算する環境
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Env {
    /// ビューポートの幅と高さ（CSS px）
    pub width: u32,
    pub height: u32,
    /// 画面の倍率（1 倍 = 64）
    pub scale: u32,
    /// 暗い配色を好むか（prefers-color-scheme）
    pub dark: bool,
    /// 動きを減らす設定か（prefers-reduced-motion）
    pub reduced_motion: bool,
    /// マウスなど、ホバーできる入力があるか
    pub hover: bool,
    /// スクリプトが動く文書か（scripting）
    pub scripting: bool,
}

impl Default for Env {
    fn default() -> Env {
        Env { width: 1024, height: 768, scale: 64, dark: false, reduced_motion: false, hover: true, scripting: true }
    }
}

const MAX_DEPTH: u32 = 16;

// 特徴の値。比べられる形にしたもの
#[derive(Clone, Copy)]
enum Fv {
    /// 長さ（1/64 px）、数（16.16）、解像度（dppx 16.16）
    Scalar(i64),
    Ratio(i64, i64),
    Ident(Atom),
}

struct M<'a> {
    src: &'a str,
    tk: &'a Tokens,
    env: &'a Env,
    /// @container なら、問い合わせるコンテナ
    of: Option<&'a Container>,
}

fn and(a: Option<bool>, b: Option<bool>) -> Option<bool> {
    match (a, b) {
        (Some(false), _) | (_, Some(false)) => Some(false),
        (Some(true), Some(true)) => Some(true),
        _ => None,
    }
}

fn or(a: Option<bool>, b: Option<bool>) -> Option<bool> {
    match (a, b) {
        (Some(true), _) | (_, Some(true)) => Some(true),
        (Some(false), Some(false)) => Some(false),
        _ => None,
    }
}

impl M<'_> {
    fn atom(&self, i: usize) -> Atom {
        lower_atom(self.tk.text(self.src, &self.tk.toks[i]))
    }

    // not X | X and X ... | X or X ...。X は括弧つきの条件か特徴。分からないものは None
    fn condition(&self, lo: usize, hi: usize, depth: u32, allow_or: bool) -> Option<bool> {
        let toks = &self.tk.toks;
        let (lo, hi) = trim(toks, lo, hi);
        if lo >= hi || depth > MAX_DEPTH {
            return None;
        }
        let mut i = lo;
        if toks[i].kind == Tk::Ident && self.atom(i) == k::NOT {
            let j = skip_ws(toks, i + 1, hi);
            if j >= hi || next(toks, j, hi) != hi {
                return None;
            }
            return self.in_parens(j, hi, depth).map(|v| !v);
        }
        let mut result = self.in_parens(i, hi, depth);
        i = skip_ws(toks, next(toks, i, hi), hi);
        let mut op = Atom::EMPTY;
        while i < hi {
            if toks[i].kind != Tk::Ident {
                return None;
            }
            let o = self.atom(i);
            if !(o == k::AND || (o == k::OR && allow_or)) || (op != Atom::EMPTY && op != o) {
                return None;
            }
            op = o;
            i = skip_ws(toks, i + 1, hi);
            if i >= hi {
                return None;
            }
            let rhs = self.in_parens(i, hi, depth);
            result = if o == k::AND { and(result, rhs) } else { or(result, rhs) };
            i = skip_ws(toks, next(toks, i, hi), hi);
        }
        result
    }

    fn in_parens(&self, i: usize, hi: usize, depth: u32) -> Option<bool> {
        let toks = &self.tk.toks;
        let t = &toks[i];
        if t.kind != Tk::LParen {
            return None; // 関数の形（未知）など
        }
        let close = (t.c as usize).min(hi);
        let (lo, end) = trim(toks, i + 1, close);
        if lo >= end {
            return None;
        }
        // 中がさらに条件か、特徴か
        if toks[lo].kind == Tk::LParen || (toks[lo].kind == Tk::Ident && self.atom(lo) == k::NOT) {
            return self.condition(lo, end, depth + 1, true);
        }
        self.feature(lo, end)
    }

    fn value(&self, lo: usize, hi: usize) -> Option<Fv> {
        let toks = &self.tk.toks;
        let (lo, hi) = trim(toks, lo, hi);
        if lo >= hi {
            return None;
        }
        let t = &toks[lo];
        let scalar = |i: usize| -> Option<i64> {
            let t = &toks[i];
            match t.kind {
                Tk::Number => Some(t.val()),
                Tk::Dimension => match value::dimension(t.val(), self.tk.unit(self.src, t))? {
                    Dim::Px(v) => Some(v as i64),
                    Dim::Rel(u, v) if self.of.is_some() => self.of.map(|c| c.units.resolve(u, v) as i64),
                    // メディアクエリの em は初期値のフォントサイズ（16px）
                    Dim::Rel(u, v) => Some(
                        value::Units {
                            em: 16 * PX,
                            rem: 16 * PX,
                            lh: 16 * PX * 6 / 5,
                            rlh: 16 * PX * 6 / 5,
                            vw: self.env.width as i32 * PX,
                            vh: self.env.height as i32 * PX,
                            cqw: self.env.width as i32 * PX,
                            cqh: self.env.height as i32 * PX,
                            fam: 0,
                            weight: 400,
                            italic: false,
                            ch: -1,
                            ic: -1,
                            ex: -1,
                            cap: -1,
                        }
                        .resolve(u, v) as i64,
                    ),
                    Dim::Dppx(v) => Some(v as i64),
                    _ => None,
                },
                _ => None,
            }
        };
        if lo + 1 == hi {
            return match t.kind {
                Tk::Ident => Some(Fv::Ident(self.atom(lo))),
                _ => scalar(lo).map(Fv::Scalar),
            };
        }
        // 比（数 / 数）
        let s = skip_ws(toks, lo + 1, hi);
        if s < hi && toks[s].is_delim(b'/') {
            let d = skip_ws(toks, s + 1, hi);
            if d + 1 == hi && toks[lo].kind == Tk::Number && toks[d].kind == Tk::Number {
                return Some(Fv::Ratio(toks[lo].val(), toks[d].val()));
            }
        }
        None
    }

    // いまの環境での特徴の値
    fn current(&self, name: Atom) -> Option<Fv> {
        if let Some(c) = self.of {
            return Some(match name {
                k::WIDTH | k::INLINE_SIZE => Fv::Scalar(c.width as i64),
                k::HEIGHT | k::BLOCK_SIZE => Fv::Scalar(c.height as i64),
                k::ASPECT_RATIO => Fv::Ratio(c.width as i64, c.height.max(1) as i64),
                k::ORIENTATION => Fv::Ident(if c.height >= c.width { k::PORTRAIT } else { k::LANDSCAPE }),
                _ => return None,
            });
        }
        let e = self.env;
        let px = |v: u32| Fv::Scalar(v as i64 * PX as i64);
        let num = |v: i64| Fv::Scalar(v << 16);
        Some(match name {
            k::WIDTH | k::DEVICE_WIDTH => px(e.width),
            k::HEIGHT | k::DEVICE_HEIGHT => px(e.height),
            k::ASPECT_RATIO | k::DEVICE_ASPECT_RATIO => Fv::Ratio(e.width as i64, e.height.max(1) as i64),
            k::RESOLUTION => Fv::Scalar((e.scale as i64) << 10),
            k::_WEBKIT_DEVICE_PIXEL_RATIO => Fv::Scalar((e.scale as i64) << 10),
            k::COLOR => num(8),
            k::COLOR_INDEX | k::MONOCHROME | k::GRID => num(0),
            k::ORIENTATION => Fv::Ident(if e.height >= e.width { k::PORTRAIT } else { k::LANDSCAPE }),
            k::PREFERS_COLOR_SCHEME => Fv::Ident(if e.dark { k::DARK } else { k::LIGHT }),
            k::PREFERS_REDUCED_MOTION => Fv::Ident(if e.reduced_motion { k::REDUCE } else { k::NO_PREFERENCE }),
            k::PREFERS_CONTRAST | k::PREFERS_REDUCED_TRANSPARENCY | k::PREFERS_REDUCED_DATA => {
                Fv::Ident(k::NO_PREFERENCE)
            }
            k::FORCED_COLORS | k::INVERTED_COLORS => Fv::Ident(k::NONE),
            k::SCRIPTING => Fv::Ident(if e.scripting { k::ENABLED } else { k::NONE }),
            k::HOVER | k::ANY_HOVER => Fv::Ident(if e.hover { k::HOVER } else { k::NONE }),
            k::POINTER | k::ANY_POINTER => Fv::Ident(if e.hover { k::FINE } else { k::NONE }),
            k::DISPLAY_MODE => Fv::Ident(k::BROWSER),
            k::UPDATE => Fv::Ident(k::FAST),
            k::OVERFLOW_BLOCK | k::OVERFLOW_INLINE => Fv::Ident(k::SCROLL),
            k::COLOR_GAMUT => Fv::Ident(k::SRGB),
            k::DYNAMIC_RANGE | k::VIDEO_DYNAMIC_RANGE => Fv::Ident(k::STANDARD),
            k::SCAN => Fv::Ident(k::PROGRESSIVE),
            _ => return None,
        })
    }

    // a と b を比べる（-1, 0, 1）
    fn compare(a: Fv, b: Fv) -> Option<i32> {
        let sign = |v: i128| {
            if v < 0 {
                -1
            } else if v > 0 {
                1
            } else {
                0
            }
        };
        match (a, b) {
            (Fv::Scalar(x), Fv::Scalar(y)) => Some(sign(x as i128 - y as i128)),
            (Fv::Ratio(a1, a2), Fv::Ratio(b1, b2)) => Some(sign(a1 as i128 * b2 as i128 - b1 as i128 * a2 as i128)),
            (Fv::Ratio(a1, a2), Fv::Scalar(y)) => Some(sign(((a1 as i128) << 16) - y as i128 * a2 as i128)),
            (Fv::Scalar(x), Fv::Ratio(b1, b2)) => Some(sign(x as i128 * b2 as i128 - ((b1 as i128) << 16))),
            _ => None,
        }
    }

    fn feature(&self, lo: usize, hi: usize) -> Option<bool> {
        let toks = &self.tk.toks;
        // 「名前: 値」
        let mut colon = None;
        let mut i = lo;
        while i < hi {
            if toks[i].kind == Tk::Colon {
                colon = Some(i);
                break;
            }
            i = next(toks, i, hi);
        }
        if let Some(c) = colon {
            let (a, b) = trim(toks, lo, c);
            if a + 1 != b || toks[a].kind != Tk::Ident {
                return None;
            }
            let full = self.tk.text(self.src, &toks[a]);
            let lower = full.to_ascii_lowercase();
            // min- / max- の接頭辞（-webkit-min-device-pixel-ratio も）
            let (name, op) = if let Some(n) = lower.strip_prefix("min-") {
                (lower_atom(n), 1)
            } else if let Some(n) = lower.strip_prefix("max-") {
                (lower_atom(n), -1)
            } else if lower == "-webkit-min-device-pixel-ratio" {
                (k::_WEBKIT_DEVICE_PIXEL_RATIO, 1)
            } else if lower == "-webkit-max-device-pixel-ratio" {
                (k::_WEBKIT_DEVICE_PIXEL_RATIO, -1)
            } else {
                (lower_atom(&lower), 0)
            };
            let cur = self.current(name)?;
            let want = self.value(c + 1, hi)?;
            return match (cur, want) {
                (Fv::Ident(x), Fv::Ident(y)) if op == 0 => Some(x == y),
                (Fv::Ident(_), _) | (_, Fv::Ident(_)) => None,
                _ => {
                    let cmp = Self::compare(cur, want)?;
                    Some(match op {
                        1 => cmp >= 0,
                        -1 => cmp <= 0,
                        _ => cmp == 0,
                    })
                }
            };
        }
        // 名前だけ: 値が 0 や none でなければ真
        if lo + 1 == hi && toks[lo].kind == Tk::Ident {
            return Some(match self.current(self.atom(lo))? {
                Fv::Scalar(v) => v != 0,
                Fv::Ratio(a, _) => a != 0,
                Fv::Ident(a) => a != k::NONE,
            });
        }
        // 範囲の書き方: 値 op 名前 op 値 / 名前 op 値 / 値 op 名前
        let mut items: [(usize, usize); 3] = [(0, 0); 3];
        let mut ops: [(i32, bool); 2] = [(0, false); 2]; // (向き: < は -1、> は 1、= は 0, 等号を含むか)
        let mut n = 0;
        let mut start = lo;
        let mut i = lo;
        while i <= hi {
            let at_op = i < hi && (toks[i].is_delim(b'<') || toks[i].is_delim(b'>') || toks[i].is_delim(b'='));
            if i == hi || at_op {
                if n >= 3 {
                    return None;
                }
                items[n] = (start, i);
                n += 1;
                if i == hi {
                    break;
                }
                if n > 2 {
                    return None;
                }
                let dir = if toks[i].is_delim(b'<') {
                    -1
                } else if toks[i].is_delim(b'>') {
                    1
                } else {
                    0
                };
                let eq = dir == 0 || (i + 1 < hi && toks[i + 1].is_delim(b'='));
                ops[n - 1] = (dir, eq);
                i += if dir != 0 && eq { 2 } else { 1 };
                start = i;
            } else {
                i = next(toks, i, hi);
            }
        }
        if n < 2 {
            return None;
        }
        let name_at = |r: (usize, usize)| -> Option<Atom> {
            let (a, b) = trim(toks, r.0, r.1);
            (a + 1 == b && toks[a].kind == Tk::Ident).then(|| self.atom(a)).filter(|n| self.current(*n).is_some())
        };
        let check = |left: Fv, right: Fv, op: (i32, bool)| -> Option<bool> {
            let c = Self::compare(left, right)?;
            Some(match op.0 {
                -1 => c < 0 || (op.1 && c == 0),
                1 => c > 0 || (op.1 && c == 0),
                _ => c == 0,
            })
        };
        if n == 2 {
            if let Some(name) = name_at(items[0]) {
                return check(self.current(name)?, self.value(items[1].0, items[1].1)?, ops[0]);
            }
            let name = name_at(items[1])?;
            return check(self.value(items[0].0, items[0].1)?, self.current(name)?, ops[0]);
        }
        let name = name_at(items[1])?;
        let cur = self.current(name)?;
        and(
            check(self.value(items[0].0, items[0].1)?, cur, ops[0]),
            check(cur, self.value(items[2].0, items[2].1)?, ops[1]),
        )
    }

    fn query(&self, lo: usize, hi: usize) -> bool {
        let toks = &self.tk.toks;
        let (lo, hi) = trim(toks, lo, hi);
        if lo >= hi {
            return false;
        }
        let mut i = lo;
        let mut negate = false;
        if toks[i].kind == Tk::Ident {
            let a = self.atom(i);
            let after = skip_ws(toks, i + 1, hi);
            // 「not 種類」と「only 種類」。not ( ... ) は条件のほうで扱う
            if (a == k::NOT || a == k::ONLY) && after < hi && toks[after].kind == Tk::Ident {
                negate = a == k::NOT;
                i = after;
            }
        }
        if toks[i].kind == Tk::Ident && self.atom(i) != k::NOT {
            let ty = self.atom(i);
            let type_ok = matches!(ty, k::ALL | k::SCREEN);
            if matches!(ty, k::AND | k::OR | k::ONLY | k::LAYER) {
                return false;
            }
            i = skip_ws(toks, i + 1, hi);
            let mut result = Some(type_ok);
            if i < hi {
                if !(toks[i].kind == Tk::Ident && self.atom(i) == k::AND) {
                    return false;
                }
                i = skip_ws(toks, i + 1, hi);
                // 種類の後は and でつないだ条件だけ
                let rest = self.condition(i, hi, 0, false);
                if i >= hi {
                    return false;
                }
                result = and(result, rest);
            }
            return result.map(|v| v != negate).unwrap_or(false);
        }
        self.condition(i, hi, 0, true).unwrap_or(false)
    }
}

/// メディアクエリの並び（カンマ区切り）が、環境に当てはまるか。空なら真
pub(crate) fn matches(src: &str, tk: &Tokens, lo: usize, hi: usize, env: &Env) -> bool {
    let toks = &tk.toks;
    let (lo, hi) = trim(toks, lo, hi);
    if lo >= hi {
        return true;
    }
    let m = M { src, tk, env, of: None };
    let mut start = lo;
    let mut i = lo;
    loop {
        if i >= hi || toks[i].kind == Tk::Comma {
            if m.query(start, i) {
                return true;
            }
            if i >= hi {
                return false;
            }
            start = i + 1;
            i += 1;
        } else {
            i = next(toks, i, hi);
        }
    }
}

/// @container の条件が、コンテナ c に当てはまるか
pub(crate) fn container(src: &str, tk: &Tokens, lo: usize, hi: usize, env: &Env, c: &Container) -> bool {
    M { src, tk, env, of: Some(c) }.condition(lo, hi, 0, true).unwrap_or(false)
}

/// @container の条件が問い合わせる大きさ（CONTAINER_* の組）
pub(crate) fn axes(src: &str, tk: &Tokens, lo: usize, hi: usize) -> u8 {
    let mut bits = 0;
    for t in tk.toks[lo..hi].iter().filter(|t| t.kind == Tk::Ident) {
        let name = tk.text(src, t).to_ascii_lowercase();
        let name = name.strip_prefix("min-").or_else(|| name.strip_prefix("max-")).unwrap_or(&name);
        bits |= match lower_atom(name) {
            k::WIDTH | k::INLINE_SIZE => CONTAINER_INLINE,
            k::HEIGHT | k::BLOCK_SIZE | k::ASPECT_RATIO | k::ORIENTATION => CONTAINER_SIZE,
            _ => 0,
        };
    }
    bits
}
