// スクロールに合わせて進むアニメーション: animation-timeline と animation-range（Scroll-driven Animations 1）

use alloc::format;
use alloc::string::String;

use super::cascade::Styles;
use super::complex::Cx;
use super::props::{DeclParser, Names};
use super::props_gen::Prop;
use super::syntax::{next, skip_ws, trim};
use super::token::Tk;
use super::value::{Len, lower_atom};
use crate::atoms_gen::atom as k;

/// 1 つの進み方を表す数: [種類, inset の始まり (2), inset の終わり (2)]
pub(crate) const STRIDE: usize = 5;
/// 範囲の端 1 つを表す数: [名前, 長さ (2)]
pub(crate) const RANGE: usize = 3;

const AUTO: i32 = 0;
const NONE: i32 = 1;
const SCROLL: i32 = 1 << 8;
const VIEW: i32 = 1 << 9;

// 範囲の名前の番号。0 は normal、1 は名前なし
const NAMES: [(crate::atom::Atom, i32); 7] = [
    (k::COVER, 2),
    (k::CONTAIN, 3),
    (k::ENTRY, 4),
    (k::EXIT, 5),
    (k::ENTRY_CROSSING, 6),
    (k::EXIT_CROSSING, 7),
    (k::SCROLL, 8),
];

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Scroller {
    Nearest,
    Root,
    Own,
}

/// どのスクロールに合わせるか
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Timeline {
    pub scroller: Scroller,
    pub horizontal: bool,
    /// 要素が見えている度合い（view()）で進む
    pub view: bool,
}

/// スクロールする箱の様子（1/64 px）
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Span {
    pub at: f64,
    pub max: f64,
    /// 見えている長さ
    pub view: f64,
    /// 要素の（中身の先頭からの）位置と長さ。view() だけで使う
    pub subject: (f64, f64),
}

fn pack(l: Len) -> [i32; 2] {
    match l {
        Len::Px(v) => [1, v],
        Len::Percent(v) => [2, v],
        Len::Calc(v) => [3, v as i32],
        _ => [0, 0],
    }
}

fn unpack(v: &[i32]) -> Len {
    match v[0] {
        1 => Len::Px(v[1]),
        2 => Len::Percent(v[1]),
        3 => Len::Calc(v[1] as u32),
        _ => Len::Auto,
    }
}

pub(crate) fn timeline(v: &[i32]) -> Option<Timeline> {
    let code = v[0];
    if code == AUTO {
        return None;
    }
    Some(Timeline {
        scroller: match code >> 2 & 3 {
            1 => Scroller::Root,
            2 => Scroller::Own,
            _ => Scroller::Nearest,
        },
        horizontal: matches!(code & 3, 1 | 2),
        view: code & VIEW != 0,
    })
}

/// 進み具合（範囲の始まりが 0、終わりが 1）と、スクロールの端にいるか。進まないものは None
pub(crate) fn progress(styles: &Styles, line: &[i32], start: &[i32], end: &[i32], span: &Span) -> Option<(f64, bool)> {
    if line[0] == NONE {
        return None;
    }
    let len = |l: Len, base: f64| styles.resolve(l, base as i32).unwrap_or(0) as f64;
    let (inset_start, inset_end) = (len(unpack(&line[1..]), span.view), len(unpack(&line[3..]), span.view));
    let (pos, size) = span.subject;
    let named = |name: i32| -> (f64, f64) {
        if line[0] & VIEW == 0 {
            return (0.0, span.max);
        }
        // 要素の先頭と末尾が、見える所の末尾と先頭に来るときのスクロールの位置
        let (enter, entered) = (pos - span.view + inset_end, pos + size - span.view + inset_end);
        let (leave, left) = (pos - inset_start, pos + size - inset_start);
        match name {
            3 => (entered.min(leave), entered.max(leave)),
            4 => (enter, entered.min(leave)),
            5 => (entered.max(leave), left),
            6 => (enter, entered),
            7 => (leave, left),
            8 => (0.0, span.max),
            _ => (enter, left),
        }
    };
    let place = |v: &[i32], last: bool| {
        let (a, b) = named(v[0]);
        if v[0] == 0 { if last { b } else { a } } else { a + len(unpack(&v[1..]), b - a) }
    };
    let (from, to) = (place(start, false), place(end, true));
    let edge = span.at >= span.max && to >= span.max;
    Some(if to > from {
        ((span.at - from) / (to - from), edge)
    } else {
        (if span.at < from { -1.0 } else { 2.0 }, false)
    })
}

impl<'a> Cx<'a> {
    pub(super) fn timeline(&mut self, lo: usize, hi: usize) -> Option<[i32; STRIDE]> {
        let tk = self.tk;
        let toks = &tk.toks;
        let (lo, hi) = trim(toks, lo, hi);
        match self.word(lo, hi) {
            Some(k::AUTO) => return Some([AUTO, 0, 0, 0, 0]),
            Some(k::NONE) => return Some([NONE, 0, 0, 0, 0]),
            Some(_) => return None,
            None => {}
        }
        if lo >= hi || toks[lo].kind != Tk::Function || next(toks, lo, hi) != hi {
            return None;
        }
        let end = (toks[lo].c as usize).min(hi);
        let view = match lower_atom(tk.text(self.src, &toks[lo])) {
            k::SCROLL => false,
            k::VIEW => true,
            _ => return None,
        };
        let (mut axis, mut scroller) = (None, None);
        let mut insets = [Len::Auto; 2];
        let mut n = 0;
        let mut closed = false;
        let mut i = skip_ws(toks, lo + 1, end);
        while i < end {
            let b = next(toks, i, end);
            let word = self.word(i, b);
            let dir = match word {
                Some(k::BLOCK) => Some(0),
                Some(k::INLINE) => Some(1),
                Some(k::X) => Some(2),
                Some(k::Y) => Some(3),
                _ => None,
            };
            let whom = match word {
                Some(k::NEAREST) => Some(0),
                Some(k::ROOT) => Some(1),
                Some(k::SELF) => Some(2),
                _ => None,
            };
            if dir.is_some() && axis.is_none() {
                axis = dir;
                closed = n > 0;
            } else if !view && whom.is_some() && scroller.is_none() {
                scroller = whom;
            } else if view && n < 2 && !closed {
                insets[n] = if word == Some(k::AUTO) { Len::Auto } else { self.length(i, b)? };
                n += 1;
            } else {
                return None;
            }
            i = skip_ws(toks, b, end);
        }
        if n == 1 {
            insets[1] = insets[0];
        }
        let code = if view { VIEW } else { SCROLL } | axis.unwrap_or(0) | scroller.unwrap_or(0) << 2;
        let (a, b) = (pack(insets[0]), pack(insets[1]));
        Some([code, a[0], a[1], b[0], b[1]])
    }

    /// 範囲の端 1 つと、その次の場所
    pub(super) fn range_part(&mut self, lo: usize, hi: usize, last: bool) -> Option<([i32; RANGE], usize)> {
        let toks = &self.tk.toks;
        let i = skip_ws(toks, lo, hi);
        if i >= hi {
            return None;
        }
        let b = next(toks, i, hi);
        let after = skip_ws(toks, b, hi);
        let Some(word) = self.word(i, b) else {
            let l = pack(self.length(i, b)?);
            return Some(([1, l[0], l[1]], after));
        };
        if word == k::NORMAL {
            return Some(([0, 0, 0], after));
        }
        let name = NAMES.iter().find(|n| n.0 == word)?.1;
        if after < hi {
            let b = next(toks, after, hi);
            if let Some(l) = self.length(after, b) {
                let l = pack(l);
                return Some(([name, l[0], l[1]], skip_ws(toks, b, hi)));
            }
        }
        let l = pack(Len::Percent(if last { 100 << 16 } else { 0 }));
        Some(([name, l[0], l[1]], after))
    }
}

impl<'a, N: Names> DeclParser<'a, N> {
    // animation-range: [始まり 終わり?]#
    pub(super) fn animation_range(&mut self, lo: usize, hi: usize) -> bool {
        let tk = self.tk;
        let toks = &tk.toks;
        let mut texts = [String::new(), String::new()];
        let mut a = lo;
        loop {
            let e = super::complex::comma_end(toks, a, hi);
            let start = skip_ws(toks, a, e);
            let Some((from, mid)) = self.cx().range_part(start, e, false) else { return false };
            let text = |a: usize, b: usize| {
                let (a, b) = trim(toks, a, b);
                self.src.get(toks[a].start as usize..toks[b - 1].end as usize).unwrap_or("normal")
            };
            for t in &mut texts {
                if a != lo {
                    t.push(',');
                }
            }
            texts[0].push_str(text(start, mid));
            if mid < e {
                texts[1].push_str(text(mid, e));
                if self.cx().range_part(mid, e, true).is_none_or(|r| r.1 < e) {
                    return false;
                }
            } else {
                // 終わりがなければ、同じ名前の範囲の終わりまで
                let name = NAMES.iter().find(|n| n.1 == from[0]);
                texts[1].push_str(name.map_or("normal", |n| n.0.builtin()));
            }
            if e >= hi {
                break;
            }
            a = e + 1;
        }
        for (prop, text) in [Prop::AnimationRangeStart, Prop::AnimationRangeEnd].into_iter().zip(&texts) {
            let v = self.raw_str(text);
            self.push(prop, v);
        }
        true
    }
}

impl Styles {
    pub(super) fn timelines_text(&self, id: u32) -> String {
        let list = self.arena.nums.get(id);
        if list.is_empty() {
            return "auto".into();
        }
        super::serialize::join(list.as_chunks::<STRIDE>().0, ", ", |v| {
            if v[0] <= NONE {
                return if v[0] == AUTO { "auto" } else { "none" }.into();
            }
            let axis = ["", "inline", "x", "y"][(v[0] & 3) as usize];
            let rest = if v[0] & VIEW == 0 {
                ["", "root", "self", ""][(v[0] >> 2 & 3) as usize].into()
            } else {
                let (a, b) = (self.len_text(unpack(&v[1..])), self.len_text(unpack(&v[3..])));
                if a != b { format!("{a} {b}") } else if a == "auto" { String::new() } else { a }
            };
            let (a, b) = if v[0] & VIEW == 0 { (&*rest, axis) } else { (axis, &*rest) };
            let gap = if a.is_empty() || b.is_empty() { "" } else { " " };
            format!("{}({a}{gap}{b})", if v[0] & VIEW == 0 { "scroll" } else { "view" })
        })
    }

    // 名前のある範囲の端が whole % なら、% を書かない
    pub(super) fn ranges_text(&self, id: u32, whole: i32) -> String {
        let list = self.arena.nums.get(id);
        if list.is_empty() {
            return "normal".into();
        }
        super::serialize::join(list.as_chunks::<RANGE>().0, ", ", |v| {
            let len = unpack(&v[1..]);
            match v[0] {
                0 => "normal".into(),
                1 => self.len_text(len),
                n => {
                    let name = NAMES.iter().find(|e| e.1 == n).map_or("", |e| e.0.builtin());
                    if len == Len::Percent(whole << 16) { name.into() } else { format!("{name} {}", self.len_text(len)) }
                }
            }
        })
    }
}
