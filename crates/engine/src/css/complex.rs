// 並びや文字列を持つ値（font-family、content、grid のトラックなど）と、calc() を含む値の解釈。
// スタイルシートを読むときは書式の検査だけに使い、実際の値はスタイルの計算時に作る（単位が決まるため）

use alloc::vec::Vec;

use super::math::{self, Math, Type};
use super::style::{ClipPart, FilterFn, TransformFn, 
    Arena, AspectRatio, BoxArea, Breadth, ContentItem, Family, GradientLine, GradientPart, GridArea, GridLine, Image, ImageRepeat,
    ImageSize, RadialSize, RepeatCount, Shadow, Track, TrackSize,
};
use super::syntax::{next, skip_ws, trim};
use super::token::{Tk, Tokens};
use super::value::{self, CalcOp, Color, Dim, Folded, Len, ONE, Units, fx, lower_atom};
use crate::atoms_gen::atom as k;

/// list-style-type の名前。知らない名前（@counter-style で定義されるものなど）は decimal にする
pub(crate) fn list_style_type(name: crate::atom::Atom) -> super::style::ListStyleType {
    use super::style::ListStyleType;
    ListStyleType::TABLE.iter().find(|e| e.0 == name).map_or(ListStyleType::Decimal, |e| ListStyleType::from_u8(e.1))
}

// auto-fill と auto-fit は 1 つまでで、ほかのトラックは下限か上限が決まった大きさでなければならない（CSS Grid 2 §7.2.3）
fn auto_repeat_fits(tracks: &[Track]) -> bool {
    let auto = |t: &Track| matches!(t, Track::Repeat(RepeatCount::AutoFill | RepeatCount::AutoFit, _));
    let Some(at) = tracks.iter().position(auto) else { return true };
    let Track::Repeat(_, n) = tracks[at] else { return true };
    let (head, tail) = (&tracks[..at], &tracks[at + 1 + n as usize..]);
    let fixed = |t: &Track| match t {
        Track::Size(s) => matches!(s.min, Breadth::Length(_)) || matches!(s.max, Breadth::Length(_)),
        t => !auto(t),
    };
    head.iter().chain(tail).all(fixed)
}

// grid-template-areas の 1 行をマスに分ける。名前のマスは名前、空きマス（. の並び）は ""、書式に合わなければ None
pub(super) fn area_cells(row: &str) -> impl Iterator<Item = Option<&str>> {
    let b = row.as_bytes();
    let mut i = 0;
    core::iter::from_fn(move || {
        while i < b.len() && b[i].is_ascii_whitespace() {
            i += 1;
        }
        if i >= b.len() {
            return None;
        }
        let start = i;
        if b[i] == b'.' {
            while i < b.len() && b[i] == b'.' {
                i += 1;
            }
            return Some(Some(""));
        }
        while i < b.len() && (b[i].is_ascii_alphanumeric() || b[i] == b'-' || b[i] == b'_' || b[i] >= 0x80) {
            i += 1;
        }
        if i == start {
            i = b.len();
            return Some(None);
        }
        Some(row.get(start..i))
    })
}

/// i から、次の（括弧の外の）コンマか hi までの位置
pub(crate) fn comma_end(toks: &[super::token::Token], mut i: usize, hi: usize) -> usize {
    while i < hi && toks[i].kind != Tk::Comma {
        i = next(toks, i, hi);
    }
    i.min(hi)
}

// 1〜4 個の値を、上・右・下・左にそろえる
fn four(v: &[Len]) -> Option<[Len; 4]> {
    Some(match *v {
        [a] => [a; 4],
        [a, b] => [a, b, a, b],
        [a, b, c] => [a, b, c, b],
        [a, b, c, d] => [a, b, c, d],
        _ => return None,
    })
}

/// グラデーションの関数名か（接頭辞つきと repeating- つきを含む）
fn is_gradient(name: &str) -> bool {
    let mut buf = [0u8; 40];
    let b = name.as_bytes();
    if b.len() > buf.len() {
        return false;
    }
    for (d, c) in buf.iter_mut().zip(b) {
        *d = c.to_ascii_lowercase();
    }
    let mut s = &buf[..b.len()];
    for prefix in [&b"-webkit-"[..], b"-moz-", b"-o-", b"repeating-"] {
        s = s.strip_prefix(prefix).unwrap_or(s);
    }
    matches!(s, b"linear-gradient" | b"radial-gradient" | b"conic-gradient")
}

/// 位置のキーワード。(軸: 0 = 横 / 1 = 縦 / 2 = どちらでも, 割合)
pub(crate) fn position_keyword(a: crate::atom::Atom) -> Option<(u8, i32)> {
    Some(match a {
        k::LEFT => (0, 0),
        k::RIGHT => (0, 100),
        k::TOP => (1, 0),
        k::BOTTOM => (1, 100),
        k::CENTER => (2, 50),
        _ => return None,
    })
}

pub(crate) struct Cx<'a> {
    pub src: &'a str,
    pub tk: &'a Tokens,
    pub units: &'a Units,
    /// currentcolor の色（読めるかどうかだけを調べるときは None）
    pub current: Option<Color>,
    pub arena: &'a mut Arena,
    pub ops: &'a mut Vec<CalcOp>,
}

impl<'a> Cx<'a> {
    fn text(&self, i: usize) -> &'a str {
        let tk: &'a Tokens = self.tk;
        tk.text(self.src, &tk.toks[i])
    }

    /// 構成要素がちょうど 1 つならその位置
    fn single(&self, lo: usize, hi: usize) -> Option<usize> {
        let (lo, hi) = trim(&self.tk.toks, lo, hi);
        (lo < hi && next(&self.tk.toks, lo, hi) == hi).then_some(lo)
    }

    /// calc() などの関数（i の位置）を計算する
    pub fn math(&mut self, i: usize, hi: usize) -> Option<Folded> {
        let t = &self.tk.toks[i];
        if t.kind != Tk::Function || !value::is_math(self.tk.text(self.src, t)) {
            return None;
        }
        let end = (t.c as usize + 1).min(hi);
        value::parse_calc(self.src, self.tk, i, end, self.units, self.ops)?;
        value::fold(self.ops)
    }

    /// border-image-slice (kind 0)・width (1)・outset (2): 1〜4 辺の値を、上右下左（slice は fill があれば最後に Fill）の並びにして返す
    pub fn border_image_values(&mut self, lo: usize, hi: usize, kind: u8) -> Option<u32> {
        use crate::css::style::BiVal;
        let tk: &'a Tokens = self.tk;
        let mut vals: Vec<BiVal> = Vec::new();
        let mut fill = false;
        let mut i = skip_ws(&tk.toks, lo, hi);
        while i < hi {
            let e = next(&tk.toks, i, hi);
            let t = tk.toks[i];
            if t.kind == Tk::Ident && kind == 0 && lower_atom(self.text(i)) == k::FILL && e == i + 1 {
                if fill {
                    return None;
                }
                fill = true;
            } else {
                if vals.len() == 4 {
                    return None;
                }
                let v = match t.kind {
                    Tk::Number if e == i + 1 => {
                        if t.val() < 0 {
                            return None;
                        }
                        BiVal::Number(fx(t.val()))
                    }
                    Tk::Ident if kind == 1 && e == i + 1 && lower_atom(self.text(i)) == k::AUTO => BiVal::Auto,
                    Tk::Percentage if kind != 2 && e == i + 1 => {
                        if t.val() < 0 {
                            return None;
                        }
                        BiVal::Length(Len::Percent(fx(t.val())))
                    }
                    _ if kind != 0 => match self.length(i, e)? {
                        Len::Px(v) if v >= 0 => BiVal::Length(Len::Px(v)),
                        Len::Percent(v) if v >= 0 && kind == 1 => BiVal::Length(Len::Percent(v)),
                        _ => return None,
                    },
                    _ => return None,
                };
                vals.push(v);
            }
            i = skip_ws(&tk.toks, e, hi);
        }
        if vals.is_empty() {
            return None;
        }
        let at = |n: usize| vals[n.min(vals.len() - 1)];
        // 上右下左: 1 つなら全部、2 つなら縦横、3 つなら左は右と同じ
        let four = match vals.len() {
            1 => [vals[0]; 4],
            2 => [vals[0], vals[1], vals[0], vals[1]],
            3 => [vals[0], vals[1], vals[2], vals[1]],
            _ => [at(0), at(1), at(2), at(3)],
        };
        let mut list = four.to_vec();
        if fill {
            list.push(BiVal::Fill);
        }
        Some(self.arena.bvals.intern(&list))
    }

    /// 長さか割合（1 つの構成要素）。キーワードは扱わない
    pub fn length(&mut self, lo: usize, hi: usize) -> Option<Len> {
        let i = self.single(lo, hi)?;
        let t = &self.tk.toks[i];
        Some(match t.kind {
            Tk::Number if t.val() == 0 => Len::Px(0),
            Tk::Percentage => Len::Percent(fx(t.val())),
            Tk::Dimension => match value::dimension(t.val(), self.tk.unit(self.src, t))? {
                Dim::Px(v) => Len::Px(v),
                Dim::Rel(u, v) => Len::Px(self.units.resolve(u, v)),
                _ => return None,
            },
            Tk::Function => match self.math(i, hi)? {
                Folded::Px(v) => Len::Px(v),
                Folded::Pct(v) => Len::Percent(v),
                Folded::Mixed => Len::Calc(self.arena.calcs.intern(self.ops)),
                Folded::Num(0) => Len::Px(0),
                Folded::Num(_) => return None,
            },
            _ => return None,
        })
    }

    /// 幅・高さの指定: length() に加えて fit-content(長さか割合)
    pub fn size(&mut self, lo: usize, hi: usize) -> Option<Len> {
        let i = self.single(lo, hi)?;
        let t = self.tk.toks[i];
        if t.kind == Tk::Function && lower_atom(self.text(i)) == k::FIT_CONTENT {
            let end = (t.c as usize).min(hi);
            return match self.length(i + 1, end)? {
                Len::Px(v) if v >= 0 => Some(Len::FitPx(v)),
                Len::Percent(v) if v >= 0 => Some(Len::FitPct(v)),
                _ => None,
            };
        }
        self.length(lo, hi)
    }

    /// 数（calc() を含む）
    pub fn number(&mut self, lo: usize, hi: usize) -> Option<i32> {
        let i = self.single(lo, hi)?;
        let t = &self.tk.toks[i];
        match t.kind {
            Tk::Number => Some(fx(t.val())),
            Tk::Function => match self.math(i, hi)? {
                Folded::Num(v) => Some(v),
                _ => None,
            },
            _ => None,
        }
    }

    /// 数か割合を、数（100% = 1.0 = 65536）で返す（opacity 用）
    /// calc() の結果を整数に丸める（0.5 は大きい方へ）
    pub fn integer(&self, lo: usize, hi: usize) -> Option<i32> {
        let i = self.single(lo, hi)?;
        let v = Math { src: self.src, tk: self.tk, units: self.units, names: &|_| None }.value(i, hi, 0)?;
        (v.ty == Type::Num).then(|| libm::floor(v.v + 0.5) as i32)
    }

    pub fn number_or_percent(&mut self, lo: usize, hi: usize) -> Option<i32> {
        let i = self.single(lo, hi)?;
        let t = &self.tk.toks[i];
        match t.kind {
            Tk::Percentage => Some(fx(t.val() / 100)),
            Tk::Function => match self.math(i, hi)? {
                Folded::Num(v) => Some(v),
                Folded::Pct(v) => Some(v / 100),
                _ => None,
            },
            _ => self.number(lo, hi),
        }
    }

    /// stroke-dasharray: [長さ | % | 数]+。カンマか空白で区切る
    pub fn dash_array(&mut self, lo: usize, hi: usize) -> Option<u32> {
        let mut out: Vec<(u32, i32)> = Vec::new();
        let mut i = skip_ws(&self.tk.toks, lo, hi);
        while i < hi {
            if out.len() >= 256 {
                return None;
            }
            let t = &self.tk.toks[i];
            let end = next(&self.tk.toks, i, hi);
            let v = if t.kind == Tk::Number { Len::Px(value::clamp_i32(t.val() >> 10)) } else { self.length(i, end)? };
            out.push(match v {
                Len::Px(v) if v >= 0 => (0, v),
                Len::Percent(v) if v >= 0 => (1, v),
                _ => return None,
            });
            i = skip_ws(&self.tk.toks, end, hi);
            if i < hi && self.tk.toks[i].kind == Tk::Comma {
                i = skip_ws(&self.tk.toks, i + 1, hi);
                if i >= hi {
                    return None;
                }
            }
        }
        (!out.is_empty()).then(|| self.arena.counters.intern(&out))
    }

    /// SVG の塗りの url(..) [none | 色]?。同じ意味の文字列にして番号を返す
    pub fn svg_url(&mut self, lo: usize, hi: usize) -> Option<u32> {
        let i = skip_ws(&self.tk.toks, lo, hi);
        if i >= hi {
            return None;
        }
        let end = next(&self.tk.toks, i, hi);
        let url = match (self.tk.toks[i].kind, lower_atom(self.text(i))) {
            (Tk::Url, _) => self.text(i),
            (Tk::Function, k::URL) => {
                let a = skip_ws(&self.tk.toks, i + 1, end - 1);
                (a + 1 < end && self.tk.toks[a].kind == Tk::String).then(|| self.text(a))?
            }
            _ => return None,
        };
        let mut text = alloc::format!("url(\"{}\")", url.replace(['"', '\\', '\n'], ""));
        let rest = skip_ws(&self.tk.toks, end, hi);
        let (a, b) = trim(&self.tk.toks, rest, hi);
        if a < b {
            if self.tk.toks[a].kind == Tk::Ident && b == a + 1 && lower_atom(self.text(a)) == k::NONE {
                text.push_str(" none");
            } else {
                let c = match value::parse_color(self.src, self.tk, a, b)? {
                    value::ColorValue::Rgba(c) => super::serialize::color(c),
                    _ => "currentcolor".into(),
                };
                text.push(' ');
                text.push_str(&c);
            }
        }
        Some(self.arena.strs.intern(&text))
    }

    /// font-variation-settings: ["軸" 数]#
    pub fn font_variations(&mut self, lo: usize, hi: usize) -> Option<u32> {
        let mut out: Vec<(u32, i32)> = Vec::new();
        let mut i = skip_ws(&self.tk.toks, lo, hi);
        loop {
            if i >= hi || self.tk.toks[i].kind != Tk::String {
                return None;
            }
            let tag: [u8; 4] = self.text(i).as_bytes().try_into().ok()?;
            let from = skip_ws(&self.tk.toks, i + 1, hi);
            if from >= hi {
                return None;
            }
            let end = next(&self.tk.toks, from, hi);
            let v = self.number(from, end)?;
            let tag = u32::from_be_bytes(tag);
            // 同じ軸はあとの指定が勝つ
            out.retain(|o| o.0 != tag);
            out.push((tag, v));
            i = skip_ws(&self.tk.toks, end, hi);
            if i >= hi {
                break;
            }
            if self.tk.toks[i].kind != Tk::Comma || out.len() > 64 {
                return None;
            }
            i = skip_ws(&self.tk.toks, i + 1, hi);
        }
        out.sort_unstable();
        Some(self.arena.counters.intern(&out))
    }

    /// font-feature-settings: ["機能" [整数 | on | off]?]#
    pub fn font_features(&mut self, lo: usize, hi: usize) -> Option<u32> {
        let mut out: Vec<(u32, i32)> = Vec::new();
        let mut i = skip_ws(&self.tk.toks, lo, hi);
        loop {
            if i >= hi || self.tk.toks[i].kind != Tk::String {
                return None;
            }
            let tag: [u8; 4] = self.text(i).as_bytes().try_into().ok()?;
            if tag.iter().any(|c| !(0x20..0x7F).contains(c)) {
                return None;
            }
            let mut value = 1;
            i = skip_ws(&self.tk.toks, i + 1, hi);
            if i < hi && self.tk.toks[i].kind != Tk::Comma {
                let end = next(&self.tk.toks, i, hi);
                value = match self.tk.toks[i].kind {
                    Tk::Ident => match lower_atom(self.text(i)) {
                        k::ON => 1,
                        k::OFF => 0,
                        _ => return None,
                    },
                    _ => {
                        let v = self.number(i, end)?;
                        if v < 0 || v & 0xFFFF != 0 {
                            return None;
                        }
                        v >> 16
                    }
                };
                i = skip_ws(&self.tk.toks, end, hi);
            }
            let tag = u32::from_be_bytes(tag);
            // 同じ機能はあとの指定が勝つ
            out.retain(|o| o.0 != tag);
            out.push((tag, value));
            if i >= hi {
                break;
            }
            if self.tk.toks[i].kind != Tk::Comma || out.len() > 64 {
                return None;
            }
            i = skip_ws(&self.tk.toks, i + 1, hi);
        }
        out.sort_unstable();
        Some(self.arena.counters.intern(&out))
    }

    pub fn font_family(&mut self, lo: usize, hi: usize) -> Option<u32> {
        let toks = &self.tk.toks;
        let mut out: Vec<Family> = Vec::new();
        let mut name = alloc::string::String::new();
        let mut i = skip_ws(toks, lo, hi);
        loop {
            // カンマまでが 1 つの名前
            name.clear();
            let mut idents = 0;
            let mut quoted = false;
            let mut generic = None;
            while i < hi && toks[i].kind != Tk::Comma {
                match toks[i].kind {
                    Tk::Whitespace => {}
                    Tk::String if idents == 0 && !quoted => {
                        quoted = true;
                        name.push_str(self.text(i));
                    }
                    Tk::Ident if !quoted => {
                        if idents > 0 {
                            name.push(' ');
                        }
                        idents += 1;
                        name.push_str(self.text(i));
                        generic = match lower_atom(self.text(i)) {
                            k::SERIF | k::UI_SERIF => Some(Family::Serif),
                            k::SANS_SERIF | k::UI_SANS_SERIF | k::UI_ROUNDED => Some(Family::SansSerif),
                            k::MONOSPACE | k::UI_MONOSPACE => Some(Family::Monospace),
                            k::CURSIVE => Some(Family::Cursive),
                            k::FANTASY => Some(Family::Fantasy),
                            k::SYSTEM_UI | k::_APPLE_SYSTEM | k::BLINKMACSYSTEMFONT => Some(Family::SystemUi),
                            k::MATH => Some(Family::Math),
                            k::EMOJI => Some(Family::Emoji),
                            k::FANGSONG => Some(Family::Fangsong),
                            _ => None,
                        };
                    }
                    _ => return None,
                }
                i += 1;
            }
            if !quoted && idents == 0 {
                return None;
            }
            out.push(match generic {
                Some(g) if idents == 1 => g,
                _ => Family::Named(self.arena.strs.intern(&name)),
            });
            if i >= hi {
                break;
            }
            i = skip_ws(toks, i + 1, hi);
            if i >= hi || out.len() >= 64 {
                return None;
            }
        }
        Some(self.arena.families.intern(&out))
    }

    /// text-overflow: 1 つか 2 つの値（clip / ellipsis / 文字列）。(左端, 右端)。1 つなら右端だけ
    pub fn text_overflow(&mut self, lo: usize, hi: usize) -> Option<[u32; 2]> {
        let toks = &self.tk.toks;
        let (lo, hi) = trim(toks, lo, hi);
        let mut v = [0u32; 2];
        let (mut n, mut i) = (0, lo);
        while i < hi {
            let t = &toks[i];
            let x = match t.kind {
                Tk::Whitespace => {
                    i += 1;
                    continue;
                }
                Tk::String => self.arena.strs.intern(self.text(i)) + 2,
                Tk::Ident => match lower_atom(self.text(i)) {
                    k::CLIP => 0,
                    k::ELLIPSIS => 1,
                    _ => return None,
                },
                _ => return None,
            };
            if n == 2 {
                return None;
            }
            v[n] = x;
            n += 1;
            i += 1;
        }
        match n {
            1 => Some([0, v[0]]),
            2 => Some(v),
            _ => None,
        }
    }

    /// 文字列 1 つの値（block-ellipsis）。文字列の番号を返す
    pub fn string_value(&mut self, lo: usize, hi: usize) -> Option<u32> {
        let toks = &self.tk.toks;
        let (lo, hi) = trim(toks, lo, hi);
        (lo + 1 == hi && toks[lo].kind == Tk::String).then(|| self.arena.strs.intern(self.text(lo)))
    }

    pub fn content(&mut self, lo: usize, hi: usize) -> Option<u32> {
        let toks = &self.tk.toks;
        let (lo, hi) = trim(toks, lo, hi);
        if lo + 1 == hi && toks[lo].kind == Tk::Ident {
            match lower_atom(self.text(lo)) {
                k::NORMAL => return Some(0),
                k::NONE => return Some(self.arena.contents.intern(&[ContentItem::None])),
                _ => {}
            }
        }
        let mut out: Vec<ContentItem> = Vec::new();
        let mut i = lo;
        while i < hi {
            let t = &toks[i];
            match t.kind {
                Tk::Whitespace => {}
                Tk::String => {
                    let id = self.arena.strs.intern(self.text(i));
                    out.push(ContentItem::Text(id));
                }
                Tk::Url => {
                    let id = self.arena.strs.intern(self.text(i));
                    out.push(ContentItem::Url(id));
                }
                Tk::Ident => out.push(match lower_atom(self.text(i)) {
                    k::OPEN_QUOTE => ContentItem::OpenQuote,
                    k::CLOSE_QUOTE => ContentItem::CloseQuote,
                    k::NO_OPEN_QUOTE => ContentItem::NoOpenQuote,
                    k::NO_CLOSE_QUOTE => ContentItem::NoCloseQuote,
                    _ => return None,
                }),
                Tk::Function => {
                    let close = (t.c as usize).min(hi);
                    let a = skip_ws(toks, i + 1, close);
                    let fname = lower_atom(self.text(i));
                    match fname {
                        // counter(名前, 書式?) / counters(名前, 区切り, 書式?)
                        k::COUNTER | k::COUNTERS if a < close && toks[a].kind == Tk::Ident => {
                            let name = self.arena.strs.intern(self.text(a));
                            let mut j = skip_ws(toks, a + 1, close);
                            let mut sep = None;
                            if fname == k::COUNTERS {
                                if !(j < close && toks[j].kind == Tk::Comma) {
                                    return None;
                                }
                                j = skip_ws(toks, j + 1, close);
                                if !(j < close && toks[j].kind == Tk::String) {
                                    return None;
                                }
                                sep = Some(self.arena.strs.intern(self.text(j)));
                                j = skip_ws(toks, j + 1, close);
                            }
                            let mut style = super::style::ListStyleType::Decimal;
                            if j < close {
                                if toks[j].kind != Tk::Comma {
                                    return None;
                                }
                                j = skip_ws(toks, j + 1, close);
                                if !(j < close && toks[j].kind == Tk::Ident && skip_ws(toks, j + 1, close) == close) {
                                    return None;
                                }
                                style = list_style_type(lower_atom(self.text(j)));
                            }
                            out.push(match sep {
                                Some(sep) => ContentItem::Counters(name, sep, style),
                                None => ContentItem::Counter(name, style),
                            });
                        }
                        // attr(名前, 文字列?)
                        k::ATTR if a < close && toks[a].kind == Tk::Ident => {
                            let id = self.arena.strs.intern(self.text(a));
                            let j = skip_ws(toks, a + 1, close);
                            let mut or = None;
                            if j < close {
                                let s = skip_ws(toks, j + 1, close);
                                if toks[j].kind != Tk::Comma || s >= close || toks[s].kind != Tk::String || skip_ws(toks, s + 1, close) != close {
                                    return None;
                                }
                                or = Some(self.arena.strs.intern(self.text(s)));
                            }
                            out.push(ContentItem::Attr(id, or));
                        }
                        k::URL if a < close && toks[a].kind == Tk::String => {
                            let id = self.arena.strs.intern(self.text(a));
                            out.push(ContentItem::Url(id));
                        }
                        // leader() や target-counter() は未対応
                        _ => return None,
                    }
                }
                // 代替テキスト（/ の後）は読み飛ばす
                Tk::Delim if t.is_delim(b'/') => break,
                _ => return None,
            }
            i = next(toks, i, hi);
        }
        if out.is_empty() || out.len() > 64 {
            return None;
        }
        Some(self.arena.contents.intern(&out))
    }

    // 負の値は書けない。calc() は書けて、使うときに 0 になる
    fn track_length(&mut self, lo: usize, hi: usize) -> Option<Len> {
        let calc = self.tk.toks[skip_ws(&self.tk.toks, lo, hi)..hi].first().is_some_and(|t| t.kind == Tk::Function);
        self.length(lo, hi).filter(|l| calc || !matches!(*l, Len::Px(v) | Len::Percent(v) if v < 0))
    }

    fn breadth(&mut self, i: usize, hi: usize, flexible: bool) -> Option<Breadth> {
        let t = &self.tk.toks[i];
        let end = next(&self.tk.toks, i, hi);
        Some(match t.kind {
            Tk::Ident => match lower_atom(self.text(i)) {
                k::AUTO => Breadth::Auto,
                k::MIN_CONTENT => Breadth::MinContent,
                k::MAX_CONTENT => Breadth::MaxContent,
                _ => return None,
            },
            Tk::Dimension if flexible => match value::dimension(t.val(), self.tk.unit(self.src, t))? {
                Dim::Fr(v) if v >= 0 => Breadth::Fr(v),
                Dim::Fr(_) => return None,
                _ => Breadth::Length(self.track_length(i, end)?),
            },
            _ => Breadth::Length(self.track_length(i, end)?),
        })
    }

    fn track_size(&mut self, i: usize, hi: usize) -> Option<TrackSize> {
        let toks = &self.tk.toks;
        let t = &toks[i];
        if t.kind == Tk::Function {
            let close = (t.c as usize).min(hi);
            match lower_atom(self.text(i)) {
                k::MINMAX => {
                    let mut c = i + 1;
                    while c < close && toks[c].kind != Tk::Comma {
                        c = next(toks, c, close);
                    }
                    if c >= close {
                        return None;
                    }
                    let a = self.single(i + 1, c)?;
                    let b = self.single(c + 1, close)?;
                    return Some(TrackSize { min: self.breadth(a, c, false)?, max: self.breadth(b, close, true)? });
                }
                k::FIT_CONTENT => {
                    let len = self.track_length(i + 1, close)?;
                    return Some(TrackSize { min: Breadth::Auto, max: Breadth::FitContent(len) });
                }
                _ => {}
            }
        }
        let b = self.breadth(i, hi, true)?;
        // fr だけのトラックは minmax(auto, fr)
        Some(TrackSize { min: if matches!(b, Breadth::Fr(_)) { Breadth::Auto } else { b }, max: b })
    }

    // [名前 名前] の中身を足す
    fn line_names(&mut self, i: usize, hi: usize, out: &mut Vec<Track>) -> Option<()> {
        let toks = &self.tk.toks;
        let close = (toks[i].c as usize).min(hi);
        let mut j = i + 1;
        while j < close {
            match toks[j].kind {
                Tk::Whitespace => {}
                Tk::Ident => {
                    // <custom-ident> に使えない語（CSS Grid 2 §7.2.2）
                    if matches!(lower_atom(self.text(j)), k::AUTO | k::SPAN | k::INHERIT | k::INITIAL | k::UNSET | k::REVERT | k::REVERT_LAYER | k::DEFAULT) {
                        return None;
                    }
                    let id = self.arena.strs.intern(self.text(j));
                    out.push(Track::LineName(id));
                }
                _ => return None,
            }
            j += 1;
        }
        Some(())
    }

    fn tracks_into(&mut self, lo: usize, hi: usize, repeat: bool, out: &mut Vec<Track>) -> Option<()> {
        let toks = &self.tk.toks;
        let mut i = skip_ws(toks, lo, hi);
        let mut sizes = 0;
        let mut named = false;
        while i < hi {
            let t = &toks[i];
            // 名前の組は、トラックの間に 1 つまで
            if named && t.kind == Tk::LBracket {
                return None;
            }
            named = t.kind == Tk::LBracket;
            match t.kind {
                Tk::LBracket => self.line_names(i, hi, out)?,
                Tk::Function if repeat && lower_atom(self.text(i)) == k::REPEAT => {
                    let close = (t.c as usize).min(hi);
                    let mut c = i + 1;
                    while c < close && toks[c].kind != Tk::Comma {
                        c += 1;
                    }
                    let n = self.single(i + 1, c)?;
                    let count = match toks[n].kind {
                        Tk::Number if toks[n].is_int() && toks[n].val() > 0 => {
                            RepeatCount::Count(((toks[n].val() >> 16) as u32).min(10000))
                        }
                        Tk::Ident => match lower_atom(self.text(n)) {
                            k::AUTO_FILL => RepeatCount::AutoFill,
                            k::AUTO_FIT => RepeatCount::AutoFit,
                            _ => return None,
                        },
                        _ => return None,
                    };
                    let at = out.len();
                    out.push(Track::Repeat(count, 0));
                    self.tracks_into(c + 1, close, false, out)?;
                    let inner = (out.len() - at - 1) as u32;
                    if inner == 0 {
                        return None;
                    }
                    out[at] = Track::Repeat(count, inner);
                    sizes += 1;
                }
                _ => {
                    out.push(Track::Size(self.track_size(i, hi)?));
                    sizes += 1;
                }
            }
            i = skip_ws(toks, next(toks, i, hi), hi);
            if out.len() > 1024 {
                return None;
            }
        }
        (sizes > 0).then_some(())
    }

    // subgrid に続く [名前] と repeat(n, [名前])。auto-fill は Repeat のまま持ち、1 つまで
    fn subgrid_lines(&mut self, lo: usize, hi: usize, repeat: bool, out: &mut Vec<Track>) -> Option<()> {
        let toks = &self.tk.toks;
        let mut i = skip_ws(toks, lo, hi);
        while i < hi {
            match toks[i].kind {
                Tk::LBracket => {
                    out.push(Track::Line);
                    self.line_names(i, hi, out)?;
                }
                Tk::Function if repeat && lower_atom(self.text(i)) == k::REPEAT => {
                    let close = (toks[i].c as usize).min(hi);
                    let comma = (i + 1..close).find(|&j| toks[j].kind == Tk::Comma)?;
                    let (a, b) = trim(toks, i + 1, comma);
                    let times = match toks[a].kind {
                        Tk::Number if a + 1 == b && toks[a].is_int() && toks[a].val() > 0 => (toks[a].val() >> 16) as usize,
                        Tk::Ident if a + 1 == b && lower_atom(self.text(a)) == k::AUTO_FILL && !out.iter().any(|t| matches!(t, Track::Repeat(..))) => 0,
                        _ => return None,
                    };
                    let mut body = Vec::new();
                    self.subgrid_lines(comma + 1, close, false, &mut body)?;
                    if body.is_empty() {
                        return None;
                    }
                    if times == 0 {
                        out.push(Track::Repeat(RepeatCount::AutoFill, body.len() as u32));
                        out.extend_from_slice(&body);
                    }
                    for _ in 0..times.min(1024 / body.len().max(1)) {
                        out.extend_from_slice(&body);
                    }
                }
                _ => return None,
            }
            i = skip_ws(toks, next(toks, i, hi), hi);
            if out.len() > 2048 {
                return None;
            }
        }
        Some(())
    }

    /// grid-template-columns / rows。none は 0
    pub fn track_list(&mut self, lo: usize, hi: usize) -> Option<u32> {
        let (lo, hi) = trim(&self.tk.toks, lo, hi);
        if lo + 1 == hi && self.tk.toks[lo].kind == Tk::Ident {
            match lower_atom(self.text(lo)) {
                k::NONE => return Some(0),
                _ => {}
            }
        }
        if lo < hi && self.tk.toks[lo].kind == Tk::Ident && lower_atom(self.text(lo)) == k::SUBGRID {
            let mut out = alloc::vec![Track::Subgrid];
            self.subgrid_lines(lo + 1, hi, true, &mut out)?;
            return Some(self.arena.tracks.intern(&out));
        }
        let mut out = Vec::new();
        self.tracks_into(lo, hi, true, &mut out)?;
        if !auto_repeat_fits(&out) {
            return None;
        }
        Some(self.arena.tracks.intern(&out))
    }

    /// grid-auto-columns / rows（トラックの大きさの並び）
    pub fn auto_tracks(&mut self, lo: usize, hi: usize) -> Option<u32> {
        let toks = &self.tk.toks;
        let mut out = Vec::new();
        let mut i = skip_ws(toks, lo, hi);
        while i < hi {
            out.push(Track::Size(self.track_size(i, hi)?));
            i = skip_ws(toks, next(toks, i, hi), hi);
            if out.len() > 256 {
                return None;
            }
        }
        if out.is_empty() {
            return None;
        }
        // auto 1 つだけは初期値
        if out == [Track::Size(TrackSize { min: Breadth::Auto, max: Breadth::Auto })] {
            return Some(0);
        }
        Some(self.arena.tracks.intern(&out))
    }

    /// grid-template-areas。文字列の行から、名前ごとの矩形を作る
    pub fn template_areas(&mut self, lo: usize, hi: usize) -> Option<u32> {
        let toks = &self.tk.toks;
        let (lo, hi) = trim(toks, lo, hi);
        if lo + 1 == hi && toks[lo].kind == Tk::Ident && lower_atom(self.text(lo)) == k::NONE {
            return Some(0);
        }
        let mut areas: Vec<GridArea> = alloc::vec![GridArea { name: u32::MAX, rows: (0, 0), columns: (0, 0) }];
        let mut rows = 0u16;
        let mut cols = 0u16;
        let mut i = lo;
        while i < hi {
            match toks[i].kind {
                Tk::Whitespace => {}
                Tk::String => {
                    let row = self.tk.text(self.src, &toks[i]);
                    let mut col = 0u16;
                    for cell in area_cells(row) {
                        let cell = cell?;
                        // 行と列の数には上限を置く
                        if col >= 1000 || rows >= 1000 {
                            return None;
                        }
                        if !cell.is_empty() {
                            let name = self.arena.strs.intern(cell);
                            match areas.iter_mut().find(|a| a.name == name) {
                                Some(a) => {
                                    // 矩形になるように広げる（形の検査は後でまとめて行う）
                                    a.rows.1 = rows + 1;
                                    a.columns.0 = a.columns.0.min(col);
                                    a.columns.1 = a.columns.1.max(col + 1);
                                }
                                None => areas.push(GridArea { name, rows: (rows, rows + 1), columns: (col, col + 1) }),
                            }
                        }
                        col = col.checked_add(1)?;
                    }
                    if col == 0 || (rows > 0 && col != cols) || areas.len() > 512 {
                        return None;
                    }
                    cols = col;
                    rows = rows.checked_add(1)?;
                }
                _ => return None,
            }
            i += 1;
        }
        if rows == 0 {
            return None;
        }
        // 各領域が矩形か: 領域のマスの数が、外接する矩形の広さと同じこと
        let mut count = alloc::vec![0u32; areas.len()];
        let mut r = 0u16;
        for t in toks.iter().take(hi).skip(lo) {
            if t.kind != Tk::String {
                continue;
            }
            let row = self.tk.text(self.src, t);
            for cell in area_cells(row).flatten() {
                if !cell.is_empty() {
                    let name = self.arena.strs.intern(cell);
                    let k = areas.iter().position(|a| a.name == name)?;
                    count[k] += 1;
                }
            }
            r += 1;
        }
        let _ = r;
        for (a, &n) in areas.iter().zip(&count).skip(1) {
            let size = (a.rows.1 - a.rows.0) as u32 * (a.columns.1 - a.columns.0) as u32;
            if size != n {
                return None;
            }
        }
        areas[0].rows = (0, rows);
        areas[0].columns = (0, cols);
        Some(self.arena.areas.intern(&areas))
    }

    // コンマ区切りの並びを、1 つずつ解釈してまとめる
    pub(super) fn list_of<T: Copy>(
        &mut self,
        lo: usize,
        hi: usize,
        mut item: impl FnMut(&mut Self, usize, usize) -> Option<T>,
    ) -> Option<Vec<T>> {
        let tk: &'a Tokens = self.tk;
        let mut out = Vec::new();
        let mut a = lo;
        loop {
            let b = comma_end(&tk.toks, a, hi);
            out.push(item(self, a, b)?);
            // 層の数には上限を置く
            if out.len() > 32 {
                return None;
            }
            if b >= hi {
                return Some(out);
            }
            a = b + 1;
        }
    }

    /// 画像 1 つ: none | url() | グラデーション | image-set()
    pub fn image(&mut self, lo: usize, hi: usize) -> Option<Image> {
        let i = self.single(lo, hi)?;
        let tk: &'a Tokens = self.tk;
        let toks = &tk.toks;
        let t = &toks[i];
        match t.kind {
            Tk::Ident if lower_atom(self.text(i)) == k::NONE => Some(Image::None),
            Tk::Url => Some(Image::Url(self.arena.strs.intern(self.text(i)))),
            Tk::Function => {
                let name = self.text(i);
                let close = (t.c as usize).min(hi);
                let a = skip_ws(toks, i + 1, close);
                if lower_atom(name) == k::URL {
                    return (a < close && toks[a].kind == Tk::String)
                        .then(|| Image::Url(self.arena.strs.intern(self.text(a))));
                }
                if is_gradient(name) {
                    return self.gradient(i, close).map(Image::Gradient);
                }
                if name.eq_ignore_ascii_case("image-set") || name.eq_ignore_ascii_case("-webkit-image-set") {
                    // 最初の候補を使う
                    let mut j = a;
                    while j < close {
                        match toks[j].kind {
                            Tk::Url | Tk::String => return Some(Image::Url(self.arena.strs.intern(self.text(j)))),
                            Tk::Function => return self.image(j, next(toks, j, close)),
                            _ => j += 1,
                        }
                    }
                }
                None
            }
            _ => None,
        }
    }

    /// background-image / mask-image: 画像の並び。全部 none なら 0
    pub fn images(&mut self, lo: usize, hi: usize) -> Option<u32> {
        let list = self.list_of(lo, hi, |cx, a, b| cx.image(a, b))?;
        // none だけの並びは「画像なし」。層の数が背景色の切り抜きに効くので、2 つ以上なら残す
        if list.len() == 1 && list[0] == Image::None {
            return Some(0);
        }
        Some(self.arena.images.intern(&list))
    }

    // 「端からの距離」を、左上からの位置にする。pct は端の位置（0 / 50 / 100）
    fn edge_position(&mut self, pct: i32, offset: Option<Len>) -> Option<Len> {
        Some(match (pct, offset) {
            (_, None) => Len::Percent(pct * ONE),
            (0, Some(l)) => l,
            (100, Some(Len::Percent(p))) => Len::Percent(100 * ONE - p),
            (100, Some(Len::Px(0))) => Len::Percent(100 * ONE),
            (100, Some(Len::Px(v))) => {
                Len::Calc(self.arena.calcs.intern(&[CalcOp::Pct(100 * ONE), CalcOp::Px(v), CalcOp::Sub]))
            }
            (100, Some(Len::Calc(id))) => {
                let mut ops = alloc::vec![CalcOp::Pct(100 * ONE)];
                ops.extend_from_slice(self.arena.calcs.get(id));
                ops.push(CalcOp::Sub);
                Len::Calc(self.arena.calcs.intern(&ops))
            }
            // center に距離はつけられない
            _ => return None,
        })
    }

    /// 位置 1 つ（1〜4 個の値）。(横, 縦)
    pub fn position(&mut self, lo: usize, hi: usize) -> Option<[Len; 2]> {
        #[derive(Clone, Copy)]
        enum P {
            Kw(u8, i32),
            Len(Len),
        }
        let tk: &'a Tokens = self.tk;
        let toks = &tk.toks;
        let (lo, hi) = trim(toks, lo, hi);
        let mut ps = [P::Kw(2, 50); 4];
        let mut n = 0;
        let mut i = lo;
        while i < hi {
            if n == ps.len() {
                return None;
            }
            let e = next(toks, i, hi);
            ps[n] = if toks[i].kind == Tk::Ident {
                let (axis, pct) = position_keyword(lower_atom(self.text(i)))?;
                P::Kw(axis, pct)
            } else {
                P::Len(self.length(i, e)?)
            };
            n += 1;
            i = skip_ws(toks, e, hi);
        }
        let center = Len::Percent(50 * ONE);
        let pct = |p: i32| Len::Percent(p * ONE);
        match (n, ps[0], ps[1]) {
            (1, P::Kw(1, p), _) => Some([center, pct(p)]),
            (1, P::Kw(_, p), _) => Some([pct(p), center]),
            (1, P::Len(l), _) => Some([l, center]),
            (2, P::Len(x), P::Len(y)) => Some([x, y]),
            (2, P::Kw(a, p), P::Len(y)) if a != 1 => Some([pct(p), y]),
            (2, P::Len(x), P::Kw(a, p)) if a != 0 => Some([x, pct(p)]),
            (2, P::Kw(a1, p1), P::Kw(a2, p2)) => {
                if a1 == 1 || a2 == 0 {
                    (a1 != 0 && a2 != 1).then(|| [pct(p2), pct(p1)])
                } else {
                    Some([pct(p1), pct(p2)])
                }
            }
            (3 | 4, _, _) => {
                // 「端 距離?」が 2 組
                let mut groups = [(2u8, 50i32, None::<Len>); 2];
                let mut g = 0;
                let mut k = 0;
                while k < n {
                    let P::Kw(axis, p) = ps[k] else { return None };
                    if g == groups.len() {
                        return None;
                    }
                    k += 1;
                    let mut offset = None;
                    if k < n
                        && let P::Len(l) = ps[k]
                    {
                        offset = Some(l);
                        k += 1;
                    }
                    groups[g] = (axis, p, offset);
                    g += 1;
                }
                if g != 2 {
                    return None;
                }
                if groups[0].0 == 1 || groups[1].0 == 0 {
                    groups.swap(0, 1);
                }
                if groups[0].0 == 1 || groups[1].0 == 0 {
                    return None;
                }
                Some([self.edge_position(groups[0].1, groups[0].2)?, self.edge_position(groups[1].1, groups[1].2)?])
            }
            _ => None,
        }
    }

    /// background-position / mask-position
    pub fn positions(&mut self, lo: usize, hi: usize) -> Option<u32> {
        let list = self.list_of(lo, hi, |cx, a, b| cx.position(a, b))?;
        Some(self.arena.positions.intern(&list))
    }

    /// background-position-x / -y（縦なら y）。both なら background-position の値から片方だけ取る
    pub fn axis_positions(&mut self, lo: usize, hi: usize, y: bool, both: bool) -> Option<u32> {
        let tk: &'a Tokens = self.tk;
        let list = self.list_of(lo, hi, |cx, a, b| {
            if both {
                return cx.position(a, b);
            }
            let (a, b) = trim(&tk.toks, a, b);
            if a >= b {
                return None;
            }
            let e = next(&tk.toks, a, b);
            let second = skip_ws(&tk.toks, e, b);
            if tk.toks[a].kind != Tk::Ident {
                let l = cx.length(a, e)?;
                return (second == b).then_some([l; 2]);
            }
            let (axis, pct) = position_keyword(lower_atom(cx.text(a)))?;
            if axis == !y as u8 {
                return None;
            }
            let offset = if second < b { Some(cx.length(second, b)?) } else { None };
            Some([cx.edge_position(pct, offset)?; 2])
        })?;
        Some(self.arena.positions.intern(&list))
    }

    /// 大きさ 1 つ: cover | contain | [auto | 長さ]{1,2}
    pub fn image_size(&mut self, lo: usize, hi: usize) -> Option<ImageSize> {
        let tk: &'a Tokens = self.tk;
        let toks = &tk.toks;
        let (lo, hi) = trim(toks, lo, hi);
        if lo >= hi {
            return None;
        }
        let e = next(toks, lo, hi);
        let second = skip_ws(toks, e, hi);
        if toks[lo].kind == Tk::Ident && second == hi {
            match lower_atom(self.text(lo)) {
                k::COVER => return Some(ImageSize::Cover),
                k::CONTAIN => return Some(ImageSize::Contain),
                _ => {}
            }
        }
        let one = |cx: &mut Self, a: usize, b: usize| -> Option<Len> {
            if toks[a].kind == Tk::Ident {
                return (lower_atom(cx.text(a)) == k::AUTO).then_some(Len::Auto);
            }
            match cx.length(a, b)? {
                Len::Px(v) if v < 0 => None,
                Len::Percent(v) if v < 0 => None,
                l => Some(l),
            }
        };
        let w = one(self, lo, e)?;
        let h = if second < hi {
            let e2 = next(toks, second, hi);
            if skip_ws(toks, e2, hi) != hi {
                return None;
            }
            one(self, second, e2)?
        } else {
            Len::Auto
        };
        Some(ImageSize::Size([w, h]))
    }

    /// background-size / mask-size
    pub fn image_sizes(&mut self, lo: usize, hi: usize) -> Option<u32> {
        let list = self.list_of(lo, hi, |cx, a, b| cx.image_size(a, b))?;
        Some(self.arena.image_sizes.intern(&list))
    }

    /// 繰り返し方 1 つ: repeat-x | repeat-y | [repeat | space | round | no-repeat]{1,2}
    pub fn image_repeat(&mut self, lo: usize, hi: usize) -> Option<[ImageRepeat; 2]> {
        let tk: &'a Tokens = self.tk;
        let toks = &tk.toks;
        let (lo, hi) = trim(toks, lo, hi);
        if lo >= hi || toks[lo].kind != Tk::Ident {
            return None;
        }
        let one = |a: crate::atom::Atom| {
            Some(match a {
                k::REPEAT => ImageRepeat::Repeat,
                k::SPACE => ImageRepeat::Space,
                k::ROUND => ImageRepeat::Round,
                k::NO_REPEAT => ImageRepeat::NoRepeat,
                _ => return None,
            })
        };
        let first = lower_atom(self.text(lo));
        let second = skip_ws(toks, lo + 1, hi);
        if second == hi {
            return match first {
                k::REPEAT_X => Some([ImageRepeat::Repeat, ImageRepeat::NoRepeat]),
                k::REPEAT_Y => Some([ImageRepeat::NoRepeat, ImageRepeat::Repeat]),
                a => one(a).map(|r| [r, r]),
            };
        }
        if toks[second].kind != Tk::Ident || skip_ws(toks, second + 1, hi) != hi {
            return None;
        }
        Some([one(first)?, one(lower_atom(self.text(second)))?])
    }

    /// background-origin / background-clip の値 1 つ
    pub fn bg_box(&mut self, lo: usize, hi: usize, clip: bool) -> Option<BoxArea> {
        let i = self.single(lo, hi)?;
        if self.tk.toks[i].kind != Tk::Ident {
            return None;
        }
        Some(match lower_atom(self.text(i)) {
            k::BORDER_BOX => BoxArea::BorderBox,
            k::PADDING_BOX => BoxArea::PaddingBox,
            k::CONTENT_BOX => BoxArea::ContentBox,
            k::TEXT if clip => BoxArea::Text,
            _ => return None,
        })
    }

    /// background-origin / background-clip（clip でなければ text は書けない）
    pub fn bg_boxes(&mut self, lo: usize, hi: usize, clip: bool) -> Option<u32> {
        let list = self.list_of(lo, hi, |cx, a, b| cx.bg_box(a, b, clip))?;
        Some(self.arena.bg_boxes.intern(&list))
    }

    /// mask-composite。接頭辞つきのプロパティの値も読む
    pub fn composites(&mut self, lo: usize, hi: usize) -> Option<u32> {
        let list = self.list_of(lo, hi, |cx, a, b| {
            let name = cx.text(cx.single(a, b)?);
            let names: [&[&str]; 4] = [&["add", "source-over", "plus-lighter"], &["subtract", "source-out"], &["intersect", "source-in"], &["exclude", "xor"]];
            names.iter().position(|n| n.iter().any(|n| name.eq_ignore_ascii_case(n))).map(|i| i as u32)
        })?;
        Some(self.arena.words.intern(&list))
    }

    /// clip-path: none | url | 形 || 基準の箱
    pub fn clip_path(&mut self, lo: usize, hi: usize) -> Option<u32> {
        let tk: &'a Tokens = self.tk;
        let toks = &tk.toks;
        let (lo, hi) = trim(toks, lo, hi);
        if lo + 1 == hi && toks[lo].kind == Tk::Ident && lower_atom(self.text(lo)) == k::NONE {
            return Some(0);
        }
        let (mut area, mut shape) = (None, Vec::new());
        let mut i = lo;
        while i < hi {
            let e = next(toks, i, hi);
            match toks[i].kind {
                Tk::Ident if area.is_none() => {
                    area = Some(match lower_atom(self.text(i)) {
                        k::BORDER_BOX | k::STROKE_BOX | k::VIEW_BOX => BoxArea::BorderBox,
                        k::PADDING_BOX => BoxArea::PaddingBox,
                        k::CONTENT_BOX | k::FILL_BOX => BoxArea::ContentBox,
                        _ if self.text(i).eq_ignore_ascii_case("margin-box") => BoxArea::BorderBox,
                        _ => return None,
                    })
                }
                Tk::Url if shape.is_empty() => shape.push(ClipPart::Url(self.arena.strs.intern(self.text(i)))),
                Tk::Function if shape.is_empty() => self.basic_shape(i, e, &mut shape)?,
                _ => return None,
            }
            i = skip_ws(toks, e, hi);
        }
        if area.is_none() && shape.is_empty() || area.is_some() && matches!(shape.first(), Some(ClipPart::Url(_))) {
            return None;
        }
        shape.insert(0, ClipPart::Box(area.unwrap_or(BoxArea::BorderBox)));
        Some(self.arena.clips.intern(&shape))
    }

    /// clip: auto | rect(上, 右, 下, 左)
    pub fn clip_rect(&mut self, lo: usize, hi: usize) -> Option<u32> {
        let i = self.single(lo, hi)?;
        let toks = &self.tk.toks;
        if toks[i].kind == Tk::Ident {
            return (lower_atom(self.text(i)) == k::AUTO).then_some(0);
        }
        if toks[i].kind != Tk::Function || !self.text(i).eq_ignore_ascii_case("rect") {
            return None;
        }
        let (mut j, end) = trim(toks, i + 1, next(toks, i, hi) - 1);
        let mut v = [Len::Auto; 4];
        let mut commas = None;
        for (n, l) in v.iter_mut().enumerate() {
            // コンマは省ける（古い書き方。全部あるか、全部ないか）
            let tk: &'a Tokens = self.tk;
            if n > 0 {
                let comma = j < end && tk.toks[j].kind == Tk::Comma;
                if comma != *commas.get_or_insert(comma) {
                    return None;
                }
                if comma {
                    j = skip_ws(&tk.toks, j + 1, end);
                }
            }
            if j >= end {
                return None;
            }
            let e = next(&tk.toks, j, end);
            *l = self.length_or_auto(j, e)?;
            if matches!(l, Len::Percent(_)) {
                return None;
            }
            j = skip_ws(&tk.toks, e, end);
        }
        (j >= end).then(|| self.arena.clips.intern(&[ClipPart::Box(BoxArea::BorderBox), ClipPart::Rect(v)]))
    }

    fn length_or_auto(&mut self, lo: usize, hi: usize) -> Option<Len> {
        if self.tk.toks[lo].kind == Tk::Ident {
            return (lower_atom(self.text(lo)) == k::AUTO).then_some(Len::Auto);
        }
        self.length(lo, hi)
    }

    // 形の関数 1 つ（CSS Shapes 1 §3）
    fn basic_shape(&mut self, i: usize, end: usize, out: &mut Vec<ClipPart>) -> Option<()> {
        let tk: &'a Tokens = self.tk;
        let toks = &tk.toks;
        let name = self.text(i);
        let is = |s: &str| name.eq_ignore_ascii_case(s);
        let (lo, hi) = trim(toks, i + 1, end - 1);
        let negative = |l: &Len| matches!(*l, Len::Px(v) | Len::Percent(v) if v < 0);
        // 先頭の fill-rule とコンマ
        let rule = |cx: &Self| -> Option<(bool, usize)> {
            if lo < hi && toks[lo].kind == Tk::Ident {
                let even = match cx.text(lo) {
                    t if t.eq_ignore_ascii_case("evenodd") => true,
                    t if t.eq_ignore_ascii_case("nonzero") => false,
                    _ => return None,
                };
                let c = skip_ws(toks, lo + 1, hi);
                return (c < hi && toks[c].kind == Tk::Comma).then(|| (even, skip_ws(toks, c + 1, hi)));
            }
            Some((false, lo))
        };
        if is("url") {
            out.push(ClipPart::Url(self.arena.strs.intern(self.text(lo))));
            return Some(());
        }
        if is("path") {
            let (even, at) = rule(self)?;
            (at + 1 == hi && toks[at].kind == Tk::String).then(|| out.push(ClipPart::Path(even, self.arena.strs.intern(self.text(at)))))?;
            return Some(());
        }
        if is("polygon") {
            let (even, mut a) = rule(self)?;
            out.push(ClipPart::Polygon(even));
            loop {
                let b = comma_end(toks, a, hi);
                let (x, y) = trim(toks, a, b);
                if x >= y || out.len() > 4096 {
                    return None;
                }
                let e = next(toks, x, y);
                let p = [self.length(x, e)?, self.length(skip_ws(toks, e, y), y)?];
                out.push(ClipPart::Point(p));
                if b >= hi {
                    return Some(());
                }
                a = b + 1;
            }
        }
        if is("circle") || is("ellipse") {
            let mut r = Vec::new();
            let mut at = [Len::Percent(50 * ONE); 2];
            let mut j = lo;
            while j < hi {
                let e = next(toks, j, hi);
                if toks[j].kind == Tk::Ident {
                    match self.text(j) {
                        t if t.eq_ignore_ascii_case("at") => {
                            at = self.position(e, hi)?;
                            break;
                        }
                        t if t.eq_ignore_ascii_case("closest-side") => r.push(Len::Auto),
                        t if t.eq_ignore_ascii_case("farthest-side") => r.push(Len::None),
                        _ => return None,
                    }
                } else {
                    r.push(self.length(j, e).filter(|l| !negative(l))?);
                }
                j = skip_ws(toks, e, hi);
            }
            out.push(match (is("circle"), r[..].first(), r.len()) {
                (true, r, 0 | 1) => ClipPart::Circle(r.copied().unwrap_or(Len::Auto), at),
                (false, None, _) => ClipPart::Ellipse([Len::Auto; 2], at),
                (false, Some(_), 2) => ClipPart::Ellipse([r[0], r[1]], at),
                _ => return None,
            });
            return Some(());
        }
        // inset() rect() xywh()
        let mut v = Vec::new();
        let mut j = lo;
        let mut round = None;
        while j < hi {
            let e = next(toks, j, hi);
            if toks[j].kind == Tk::Ident && self.text(j).eq_ignore_ascii_case("round") {
                round = Some(self.corners(skip_ws(toks, e, hi), hi)?);
                break;
            }
            v.push(if is("rect") { self.length_or_auto(j, e)? } else { self.length(j, e)? });
            j = skip_ws(toks, e, hi);
        }
        out.push(match () {
            _ if is("inset") => ClipPart::Inset(four(&v)?),
            _ if is("rect") && v.len() == 4 => ClipPart::Rect([v[0], v[1], v[2], v[3]]),
            _ if is("xywh") && v.len() == 4 && !negative(&v[2]) && !negative(&v[3]) => ClipPart::Xywh([v[0], v[1], v[2], v[3]]),
            _ => return None,
        });
        if let Some(r) = round.filter(|r| r.iter().flatten().any(|&l| l != Len::ZERO)) {
            out.push(ClipPart::Radii(r));
        }
        Some(())
    }

    // border-radius の値: 横の半径 1〜4 つ [/ 縦の半径 1〜4 つ]?
    fn corners(&mut self, lo: usize, hi: usize) -> Option<[[Len; 2]; 4]> {
        let tk: &'a Tokens = self.tk;
        let toks = &tk.toks;
        let mut sides = [Vec::new(), Vec::new()];
        let (mut i, mut n) = (lo, 0);
        while i < hi {
            let e = next(toks, i, hi);
            if toks[i].is_delim(b'/') {
                n += 1;
                if n > 1 {
                    return None;
                }
            } else {
                sides[n].push(self.length(i, e).filter(|l| !matches!(*l, Len::Px(v) | Len::Percent(v) if v < 0))?);
            }
            i = skip_ws(toks, e, hi);
        }
        let h = four(&sides[0])?;
        let v = if n == 1 { four(&sides[1])? } else { h };
        Some([[h[0], v[0]], [h[1], v[1]], [h[2], v[2]], [h[3], v[3]]])
    }

    /// background-repeat / mask-repeat
    pub fn image_repeats(&mut self, lo: usize, hi: usize) -> Option<u32> {
        let list = self.list_of(lo, hi, |cx, a, b| cx.image_repeat(a, b))?;
        Some(self.arena.image_repeats.intern(&list))
    }

    /// 影 1 つ: inset? と 色? と 長さ 2〜4 個（横 縦 ぼかし 広がり）。inset と色は長さの前後どちらでもよい
    pub fn shadow(&mut self, lo: usize, hi: usize) -> Option<Shadow> {
        let tk: &'a Tokens = self.tk;
        let toks = &tk.toks;
        let (mut inset, mut color) = (false, None);
        let mut lens: Vec<Len> = Vec::new();
        let mut last_len = usize::MAX; // 長さの直前の位置（長さは続けて書く）
        let mut i = skip_ws(toks, lo, hi);
        let mut at = 0;
        while i < hi {
            let e = next(toks, i, hi);
            if toks[i].kind == Tk::Ident && lower_atom(self.text(i)) == k::INSET {
                if inset {
                    return None;
                }
                inset = true;
            } else if let Some(l) = self.length(i, e) {
                if (!lens.is_empty() && last_len + 1 != at) || lens.len() == 4 {
                    return None;
                }
                lens.push(l);
                last_len = at;
            } else if let Some(c) = value::resolve_color(self.src, tk, i, e, self.current) {
                if color.is_some() {
                    return None;
                }
                color = Some(c);
            } else {
                return None;
            }
            at += 1;
            i = skip_ws(toks, e, hi);
        }
        if lens.len() < 2 {
            return None;
        }
        let blur = lens.get(2).copied().unwrap_or(Len::ZERO);
        if matches!(blur, Len::Px(v) if v < 0) {
            return None;
        }
        let (color, current) = match color {
            Some(value::ColorValue::Rgba(c)) => (c, false),
            _ => (Color::BLACK, true),
        };
        Some(Shadow {
            color,
            current,
            inset,
            offset: [lens[0], lens[1]],
            blur,
            spread: lens.get(3).copied().unwrap_or(Len::ZERO),
        })
    }

    /// box-shadow: none | 影, ...
    pub fn shadows(&mut self, lo: usize, hi: usize) -> Option<u32> {
        let toks = &self.tk.toks;
        let (a, b) = trim(toks, lo, hi);
        if a + 1 == b && toks[a].kind == Tk::Ident && lower_atom(self.text(a)) == k::NONE {
            return Some(0);
        }
        let list = self.list_of(lo, hi, |cx, a, b| cx.shadow(a, b))?;
        Some(self.arena.shadows.intern(&list))
    }

    /// quotes: auto | none | [文字列 文字列]+
    pub fn quotes(&mut self, lo: usize, hi: usize) -> Option<u32> {
        let toks = &self.tk.toks;
        let (lo, hi) = trim(toks, lo, hi);
        let mut out: Vec<ContentItem> = Vec::new();
        if lo + 1 == hi && toks[lo].kind == Tk::Ident {
            match lower_atom(self.text(lo)) {
                k::AUTO => return Some(0),
                k::NONE => out.extend([ContentItem::None; 2]),
                _ => return None,
            }
        } else {
            let mut i = lo;
            while i < hi {
                if toks[i].kind != Tk::String || out.len() >= 64 {
                    return None;
                }
                out.push(ContentItem::Text(self.arena.strs.intern(self.text(i))));
                i = skip_ws(toks, i + 1, hi);
            }
            if out.is_empty() || out.len() % 2 != 0 {
                return None;
            }
        }
        Some(self.arena.contents.intern(&out))
    }

    /// counter-reset など: none | [名前 整数?]+。省いた整数は default
    pub fn counters(&mut self, lo: usize, hi: usize, default: i32) -> Option<u32> {
        let toks = &self.tk.toks;
        let (lo, hi) = trim(toks, lo, hi);
        if lo + 1 == hi && toks[lo].kind == Tk::Ident && lower_atom(self.text(lo)) == k::NONE {
            return Some(0);
        }
        let mut out: Vec<(u32, i32)> = Vec::new();
        let mut i = lo;
        while i < hi {
            if toks[i].kind != Tk::Ident {
                return None;
            }
            let name = self.arena.strs.intern(self.text(i));
            let mut v = default;
            i = skip_ws(toks, i + 1, hi);
            if i < hi && toks[i].kind == Tk::Number && toks[i].is_int() {
                v = value::clamp_i32(toks[i].val() >> 16);
                i = skip_ws(toks, i + 1, hi);
            }
            out.push((name, v));
            if out.len() > 64 {
                return None;
            }
        }
        if out.is_empty() {
            return None;
        }
        Some(self.arena.counters.intern(&out))
    }

    /// grid-row-start など: auto | 名前 | 整数 名前? | span 整数? 名前?
    pub fn grid_line(&mut self, lo: usize, hi: usize) -> Option<GridLine> {
        let toks = &self.tk.toks;
        let (mut span, mut num, mut name) = (false, None, u32::MAX);
        let mut i = skip_ws(toks, lo, hi);
        let mut parts = 0;
        while i < hi {
            let t = &toks[i];
            match t.kind {
                Tk::Ident => match lower_atom(self.text(i)) {
                    k::AUTO if parts == 0 && skip_ws(toks, i + 1, hi) == hi => return Some(GridLine::Auto),
                    k::SPAN if !span => span = true,
                    k::AUTO | k::SPAN => return None,
                    _ if name == u32::MAX => name = self.arena.strs.intern(self.text(i)),
                    _ => return None,
                },
                Tk::Number if t.is_int() && num.is_none() && t.val() != 0 => {
                    num = Some((t.val() >> 16).clamp(-10000, 10000) as i32)
                }
                _ => return None,
            }
            parts += 1;
            i = skip_ws(toks, i + 1, hi);
        }
        Some(match (span, num, name) {
            (true, Some(n), _) if n > 0 => GridLine::Span(n as u32, name),
            (true, None, n) if n != u32::MAX => GridLine::Span(1, n),
            (false, Some(n), _) => GridLine::Line(n, name),
            (false, None, n) if n != u32::MAX => GridLine::Named(n),
            _ => return None,
        })
    }

    /// aspect-ratio: auto || 数 [/ 数]?
    pub fn aspect_ratio(&mut self, lo: usize, hi: usize) -> Option<AspectRatio> {
        let toks = &self.tk.toks;
        let mut auto = false;
        let mut nums: [i32; 2] = [0, value::ONE];
        let mut n = 0;
        let mut slash = false;
        let mut i = skip_ws(toks, lo, hi);
        while i < hi {
            let t = &toks[i];
            let end = next(toks, i, hi);
            match t.kind {
                Tk::Ident if lower_atom(self.text(i)) == k::AUTO && !auto => auto = true,
                Tk::Delim if t.is_delim(b'/') && n == 1 && !slash => slash = true,
                Tk::Number | Tk::Function if n < 2 && (n == 0 || slash) => {
                    let v = self.number(i, end)?;
                    if v < 0 {
                        return None;
                    }
                    nums[n] = v;
                    n += 1;
                }
                _ => return None,
            }
            i = skip_ws(toks, end, hi);
        }
        if (n == 0 && !auto) || (slash && n != 2) {
            return None;
        }
        Some(AspectRatio {
            auto: auto || n == 0,
            ratio: (n > 0 && nums[0] > 0 && nums[1] > 0).then_some((nums[0], nums[1])),
        })
    }
}

// ---- transform ----

/// 角度（度、16.16）。単位は deg・grad・rad・turn。0 だけは単位を省ける
fn angle_of(t: &super::token::Token, unit: &str) -> Option<i32> {
    let v = t.val();
    let deg = if t.kind == Tk::Number {
        (v == 0).then_some(0)?
    } else if unit.eq_ignore_ascii_case("deg") {
        v
    } else if unit.eq_ignore_ascii_case("grad") {
        v * 9 / 10
    } else if unit.eq_ignore_ascii_case("rad") {
        v * 18_000_000 / 314_159 // 180 / π
    } else if unit.eq_ignore_ascii_case("turn") {
        v * 360
    } else {
        return None;
    };
    Some(fx(deg))
}

impl<'a> Cx<'a> {
    fn angle(&self, lo: usize, hi: usize) -> Option<i32> {
        let i = self.single(lo, hi)?;
        let t = &self.tk.toks[i];
        match t.kind {
            Tk::Number | Tk::Dimension => angle_of(t, self.tk.unit(self.src, t)),
            Tk::Function => {
                let v = Math { src: self.src, tk: self.tk, units: self.units, names: &|_| None }.value(i, hi, 0)?;
                (v.ty == Type::Deg).then(|| math::fixed(v.v))
            }
            _ => None,
        }
    }

    /// 長さの z（% は不可）
    fn depth(&mut self, lo: usize, hi: usize) -> Option<i32> {
        match self.length(lo, hi)? {
            Len::Px(v) => Some(v),
            _ => None,
        }
    }

    /// 関数 1 つの引数を、コンマで分けて (始め, 終わり) の並びにする
    fn arguments(&self, i: usize, hi: usize, out: &mut Vec<(usize, usize)>) -> Option<usize> {
        let toks = &self.tk.toks;
        let close = (toks[i].c as usize).min(hi);
        let mut a = i + 1;
        loop {
            let b = comma_end(toks, a, close);
            let (x, y) = trim(toks, a, b);
            if x >= y || out.len() >= 16 {
                return None;
            }
            out.push((a, b));
            if b >= close {
                return Some(close + 1);
            }
            a = b + 1;
        }
    }

    /// 変換の関数 1 つ
    fn transform_fn(&mut self, i: usize, hi: usize) -> Option<(TransformFn, usize)> {
        let mut name = [0u8; 12];
        let text = self.text(i).as_bytes();
        if text.len() > name.len() {
            return None;
        }
        for (d, c) in name.iter_mut().zip(text) {
            *d = c.to_ascii_lowercase();
        }
        let name = core::str::from_utf8(&name[..text.len()]).ok()?;
        let mut args = Vec::new();
        let end = self.arguments(i, hi, &mut args)?;
        let n = args.len();
        let num = |cx: &mut Self, k: usize| cx.number(args[k].0, args[k].1);
        let scale_num = |cx: &mut Self, k: usize| cx.number_or_percent(args[k].0, args[k].1);
        let len = |cx: &mut Self, k: usize| cx.length(args[k].0, args[k].1);
        let one = 1 << 16;
        let f = match (name, n) {
            ("matrix", 6) => {
                let mut v = [0i32; 6];
                for (k, v) in v.iter_mut().enumerate() {
                    *v = num(self, k)?;
                }
                let mut m = [0i32; 16];
                m[0] = v[0];
                m[1] = v[1];
                m[4] = v[2];
                m[5] = v[3];
                m[10] = one;
                m[12] = v[4];
                m[13] = v[5];
                m[15] = one;
                TransformFn::Matrix(m)
            }
            ("matrix3d", 16) => {
                let mut m = [0i32; 16];
                for (k, v) in m.iter_mut().enumerate() {
                    *v = num(self, k)?;
                }
                TransformFn::Matrix(m)
            }
            ("translate", 1 | 2) => {
                let x = len(self, 0)?;
                let y = if n == 2 { len(self, 1)? } else { Len::ZERO };
                TransformFn::Translate { x, y, z: 0 }
            }
            ("translatex", 1) => TransformFn::Translate { x: len(self, 0)?, y: Len::ZERO, z: 0 },
            ("translatey", 1) => TransformFn::Translate { x: Len::ZERO, y: len(self, 0)?, z: 0 },
            ("translatez", 1) => TransformFn::Translate { x: Len::ZERO, y: Len::ZERO, z: self.depth(args[0].0, args[0].1)? },
            ("translate3d", 3) => TransformFn::Translate {
                x: len(self, 0)?,
                y: len(self, 1)?,
                z: self.depth(args[2].0, args[2].1)?,
            },
            ("scale", 1 | 2) => {
                let x = scale_num(self, 0)?;
                let y = if n == 2 { scale_num(self, 1)? } else { x };
                TransformFn::Scale { x, y, z: one }
            }
            ("scalex", 1) => TransformFn::Scale { x: scale_num(self, 0)?, y: one, z: one },
            ("scaley", 1) => TransformFn::Scale { x: one, y: scale_num(self, 0)?, z: one },
            ("scalez", 1) => TransformFn::Scale { x: one, y: one, z: scale_num(self, 0)? },
            ("scale3d", 3) => TransformFn::Scale { x: scale_num(self, 0)?, y: scale_num(self, 1)?, z: scale_num(self, 2)? },
            ("rotate" | "rotatez", 1) => TransformFn::Rotate { x: 0, y: 0, z: one, deg: self.angle(args[0].0, args[0].1)? },
            ("rotatex", 1) => TransformFn::Rotate { x: one, y: 0, z: 0, deg: self.angle(args[0].0, args[0].1)? },
            ("rotatey", 1) => TransformFn::Rotate { x: 0, y: one, z: 0, deg: self.angle(args[0].0, args[0].1)? },
            ("rotate3d", 4) => TransformFn::Rotate {
                x: num(self, 0)?,
                y: num(self, 1)?,
                z: num(self, 2)?,
                deg: self.angle(args[3].0, args[3].1)?,
            },
            ("skew", 1 | 2) => TransformFn::Skew {
                x: self.angle(args[0].0, args[0].1)?,
                y: if n == 2 { self.angle(args[1].0, args[1].1)? } else { 0 },
            },
            ("skewx", 1) => TransformFn::Skew { x: self.angle(args[0].0, args[0].1)?, y: 0 },
            ("skewy", 1) => TransformFn::Skew { x: 0, y: self.angle(args[0].0, args[0].1)? },
            ("perspective", 1) => {
                let (a, b) = args[0];
                let toks = &self.tk.toks;
                let (x, y) = trim(toks, a, b);
                if y == x + 1 && toks[x].kind == Tk::Ident && lower_atom(self.text(x)) == k::NONE {
                    TransformFn::Perspective(0)
                } else {
                    match self.length(a, b)? {
                        Len::Px(v) if v >= 0 => TransformFn::Perspective(v),
                        _ => return None,
                    }
                }
            }
            _ => return None,
        };
        Some((f, end))
    }

    /// transform: none | 関数の並び
    pub fn transform_list(&mut self, lo: usize, hi: usize) -> Option<u32> {
        let toks = &self.tk.toks;
        let (a, b) = trim(toks, lo, hi);
        if a >= b {
            return None;
        }
        if a + 1 == b && toks[a].kind == Tk::Ident && lower_atom(self.text(a)) == k::NONE {
            return Some(0);
        }
        let mut out = Vec::new();
        let mut i = a;
        while i < b {
            if self.tk.toks[i].kind != Tk::Function || out.len() >= 32 {
                return None;
            }
            let (f, end) = self.transform_fn(i, b)?;
            out.push(f);
            i = skip_ws(&self.tk.toks, end, b);
        }
        Some(self.arena.transforms.intern(&out))
    }

    /// filter: none | 関数の並び
    pub fn filters(&mut self, lo: usize, hi: usize) -> Option<u32> {
        let (a, b) = trim(&self.tk.toks, lo, hi);
        if a >= b {
            return None;
        }
        if a + 1 == b && self.tk.toks[a].kind == Tk::Ident && lower_atom(self.text(a)) == k::NONE {
            return Some(0);
        }
        let mut out = Vec::new();
        let mut i = a;
        while i < b {
            if out.len() >= 32 {
                return None;
            }
            let (f, end) = self.filter_fn(i, b)?;
            out.push(f);
            i = skip_ws(&self.tk.toks, end, b);
        }
        Some(self.arena.filters.intern(&out))
    }

    fn filter_fn(&mut self, i: usize, hi: usize) -> Option<(FilterFn, usize)> {
        let end = next(&self.tk.toks, i, hi);
        if self.tk.toks[i].kind == Tk::Url {
            return Some((FilterFn::Url(self.arena.strs.intern(self.text(i))), end));
        }
        if self.tk.toks[i].kind != Tk::Function {
            return None;
        }
        let name = self.text(i);
        let is = |s: &str| name.eq_ignore_ascii_case(s);
        let (a, b) = trim(&self.tk.toks, i + 1, end - 1);
        let empty = a >= b;
        if is("url") {
            return Some((FilterFn::Url(self.arena.strs.intern(self.text(a))), end));
        }
        if is("blur") {
            let v = if empty { 0 } else { self.depth(a, b)? };
            return (v >= 0).then_some((FilterFn::Blur(v), end));
        }
        if is("hue-rotate") {
            return Some((FilterFn::HueRotate(if empty { 0 } else { self.angle(a, b)? }), end));
        }
        if is("drop-shadow") {
            // 広がりと inset はない
            let s = self.shadow(a, b).filter(|s| !s.inset && s.spread == Len::ZERO)?;
            return Some((FilterFn::DropShadow(s), end));
        }
        let one = 1 << 16;
        let v = if empty { one } else { self.number_or_percent(a, b).filter(|&v| v >= 0)? };
        Some((
            match () {
                _ if is("brightness") => FilterFn::Brightness(v),
                _ if is("contrast") => FilterFn::Contrast(v),
                _ if is("saturate") => FilterFn::Saturate(v),
                _ if is("grayscale") => FilterFn::Grayscale(v.min(one)),
                _ if is("invert") => FilterFn::Invert(v.min(one)),
                _ if is("opacity") => FilterFn::Opacity(v.min(one)),
                _ if is("sepia") => FilterFn::Sepia(v.min(one)),
                _ => return None,
            },
            end,
        ))
    }

    /// translate | rotate | scale（kind 0, 1, 2）: none | 値。変換の関数 1 つの並びにする
    pub fn individual(&mut self, lo: usize, hi: usize, kind: u8) -> Option<u32> {
        let toks = &self.tk.toks;
        let (a, b) = trim(toks, lo, hi);
        if a >= b {
            return None;
        }
        if a + 1 == b && toks[a].kind == Tk::Ident && lower_atom(self.text(a)) == k::NONE {
            return Some(0);
        }
        let one = 1 << 16;
        let mut parts: Vec<(usize, usize)> = Vec::new();
        let mut i = a;
        while i < b {
            let e = next(&self.tk.toks, i, b);
            parts.push((i, e));
            if parts.len() > 4 {
                return None;
            }
            i = skip_ws(&self.tk.toks, e, b);
        }
        let f = match kind {
            0 => {
                if parts.len() > 3 {
                    return None;
                }
                let x = self.length(parts[0].0, parts[0].1)?;
                let y = match parts.get(1) {
                    Some(p) => self.length(p.0, p.1)?,
                    None => Len::ZERO,
                };
                let z = match parts.get(2) {
                    Some(p) => self.depth(p.0, p.1)?,
                    None => 0,
                };
                TransformFn::Translate { x, y, z }
            }
            1 => {
                // 角度だけ、または 軸（x y z か、x・y・z のキーワード）と角度
                let angle_at = |cx: &Self, p: (usize, usize)| cx.angle(p.0, p.1);
                let last = *parts.last()?;
                let first = parts[0];
                if parts.len() == 1 {
                    TransformFn::Rotate { x: 0, y: 0, z: one, deg: angle_at(self, first)? }
                } else if parts.len() == 2 {
                    // 軸のキーワードは前でも後ろでもよい
                    let (axis, ang) = if self.angle(first.0, first.1).is_some() { (last, first) } else { (first, last) };
                    let (x, y, z) = match lower_atom(self.text(axis.0)) {
                        k::X => (one, 0, 0),
                        k::Y => (0, one, 0),
                        k::Z => (0, 0, one),
                        _ => return None,
                    };
                    TransformFn::Rotate { x, y, z, deg: angle_at(self, ang)? }
                } else if parts.len() == 4 {
                    // 単位のない 0 は、軸の数
                    let unitless = self.number(first.0, first.1).is_some();
                    let (ang, nums) = if !unitless && self.angle(first.0, first.1).is_some() {
                        (first, &parts[1..])
                    } else {
                        (last, &parts[..3])
                    };
                    TransformFn::Rotate {
                        x: self.number(nums[0].0, nums[0].1)?,
                        y: self.number(nums[1].0, nums[1].1)?,
                        z: self.number(nums[2].0, nums[2].1)?,
                        deg: angle_at(self, ang)?,
                    }
                } else {
                    return None;
                }
            }
            _ => {
                if parts.len() > 3 {
                    return None;
                }
                let mut v = [one; 3];
                for (k, p) in parts.iter().enumerate() {
                    v[k] = self.number_or_percent(p.0, p.1)?;
                }
                if parts.len() == 1 {
                    v[1] = v[0];
                }
                TransformFn::Scale { x: v[0], y: v[1], z: v[2] }
            }
        };
        Some(self.arena.transforms.intern(&[f]))
    }

    /// transform-origin（z つき）と perspective-origin（z なし）: 位置と、あれば z
    pub fn origin(&mut self, lo: usize, hi: usize, with_z: bool) -> Option<([Len; 2], i32)> {
        let toks = &self.tk.toks;
        let (a, b) = trim(toks, lo, hi);
        let mut parts: Vec<usize> = Vec::new();
        let mut i = a;
        while i < b {
            parts.push(i);
            i = skip_ws(toks, next(toks, i, b), b);
        }
        let mut end = b;
        let mut z = 0;
        if parts.len() == 3 {
            if !with_z {
                return None;
            }
            let at = parts[2];
            z = self.depth(at, next(&self.tk.toks, at, b))?;
            end = parts[2];
        }
        if parts.is_empty() || parts.len() > 3 {
            return None;
        }
        // キーワードか長さが 1〜2 個だけ
        if parts.len() == 3 && with_z && parts.len() - 1 > 2 {
            return None;
        }
        let pos = self.position(a, end)?;
        let count = if parts.len() == 3 { 2 } else { parts.len() };
        if count > 2 {
            return None;
        }
        Some((pos, z))
    }
}

// ---- グラデーション（CSS Images 3・4） ----

/// 線形・放射のサイズを表すキーワード
fn extent_keyword(s: &str) -> Option<RadialSize> {
    Some(match s.to_ascii_lowercase().as_str() {
        "closest-side" | "contain" => RadialSize::ClosestSide,
        "farthest-side" => RadialSize::FarthestSide,
        "closest-corner" => RadialSize::ClosestCorner,
        "farthest-corner" | "cover" => RadialSize::FarthestCorner,
        _ => return None,
    })
}

impl<'a> Cx<'a> {
    /// 構成要素の区切り（空白を飛ばした位置の並び）
    fn parts(&self, lo: usize, hi: usize) -> Vec<(usize, usize)> {
        let toks = &self.tk.toks;
        let mut v = Vec::new();
        let mut i = skip_ws(toks, lo, hi);
        while i < hi {
            let e = next(toks, i, hi);
            v.push((i, e));
            i = skip_ws(toks, e, hi);
        }
        v
    }

    fn ident_is(&self, (a, b): (usize, usize), word: &str) -> bool {
        b == a + 1 && self.tk.toks[a].kind == Tk::Ident && self.text(a).eq_ignore_ascii_case(word)
    }

    /// 角度か割合（conic の停止点）。1 周を 100% とする割合にする
    fn angle_pct(&mut self, a: usize, b: usize) -> Option<Len> {
        if let Some(deg) = self.angle(a, b) {
            return Some(Len::Percent((deg as i64 * 100 / 360) as i32));
        }
        let i = self.single(a, b)?;
        (self.tk.toks[i].kind == Tk::Percentage).then(|| Len::Percent(fx(self.tk.toks[i].val())))
    }

    /// 停止点と中間点の並び（最初のコンマの後ろ）。conic は角度か割合、それ以外は長さか割合
    fn color_stops(&mut self, mut i: usize, hi: usize, conic: bool, out: &mut Vec<GradientPart>) -> Option<()> {
        let tk: &'a Tokens = self.tk;
        let toks = &tk.toks;
        let mut stops = 0;
        let mut last_hint = true; // 最初と、中間点の直後に中間点は置けない
        while i < hi {
            let e = comma_end(toks, i, hi);
            let ps = self.parts(i, e);
            let pos = |cx: &mut Self, (a, b): (usize, usize)| if conic { cx.angle_pct(a, b) } else { cx.length(a, b) };
            let mut color = None;
            let mut at = Vec::new();
            for &p in &ps {
                if let Some(l) = pos(self, p) {
                    if at.len() == 2 {
                        return None;
                    }
                    at.push(l);
                } else if color.is_none() && at.is_empty() {
                    color = Some(value::resolve_color(self.src, tk, p.0, p.1, self.current)?);
                } else {
                    return None;
                }
            }
            match color {
                None if at.len() == 1 && !last_hint => {
                    out.push(GradientPart::Hint(at[0]));
                    last_hint = true;
                }
                Some(c) => {
                    let (color, current) = match c {
                        value::ColorValue::Rgba(c) => (c, false),
                        _ => (Color::BLACK, true),
                    };
                    if at.is_empty() {
                        out.push(GradientPart::Stop { color, current, at: None });
                    }
                    for l in at {
                        out.push(GradientPart::Stop { color, current, at: Some(l) });
                    }
                    stops += 1;
                    last_hint = false;
                }
                _ => return None,
            }
            i = if e < hi { e + 1 } else { hi };
        }
        (stops > 0 && !last_hint).then_some(())
    }

    /// グラデーションの関数（i の位置の Function トークン、close はその閉じ括弧）
    fn gradient(&mut self, i: usize, close: usize) -> Option<u32> {
        let tk: &'a Tokens = self.tk;
        let toks = &tk.toks;
        let mut name = self.text(i).to_ascii_lowercase();
        let mut legacy = false;
        for p in ["-webkit-", "-moz-", "-o-"] {
            if let Some(n) = name.strip_prefix(p) {
                name = n.into();
                legacy = true;
            }
        }
        let repeating = name.starts_with("repeating-");
        let name = name.trim_start_matches("repeating-");
        let lo = i + 1;
        let first_end = comma_end(toks, lo, close);
        let mut first = self.parts(lo, first_end);
        let mut out = Vec::new();
        // 色の混ぜ方は、ほかの前置きの前か後ろに書ける。取り除いてから残りを読む
        let mut how = None;
        let mut pre_end = first_end;
        if !legacy && let Some(n) = first.iter().position(|&p| self.ident_is(p, "in")) {
            let r = super::color::Reader { src: self.src, tk, current: None, deferred: false };
            let (m, end) = r.interpolation(first[n].0, first_end)?;
            how = Some(m);
            if end >= first_end {
                pre_end = first[n].0;
                first.truncate(n);
            } else if n == 0 {
                first.retain(|p| p.0 >= end);
            } else {
                return None;
            }
        }
        let center = [Len::Percent(50 * ONE), Len::Percent(50 * ONE)];
        // 最初の引数が前置きでなければ、停止点から始まる
        let mut stops_from = if how.is_some() { first_end + 1 } else { lo };
        match name {
            "linear-gradient" => {
                let mut line = GradientLine::Angle(180 * ONE);
                if !first.is_empty() {
                    if let Some(deg) = (first.len() == 1).then(|| self.angle(first[0].0, first[0].1)).flatten() {
                        // 古い書き方の角度は数学の向き（0 が右、反時計回り）
                        line = GradientLine::Angle(if legacy { 90 * ONE - deg } else { deg });
                        stops_from = first_end + 1;
                    } else if legacy || self.ident_is(first[0], "to") {
                        // to <辺か角>。古い書き方は「to」なしで、始まりの辺を書く
                        let words = if legacy { &first[..] } else { &first[1..] };
                        let (mut x, mut y) = (0i8, 0i8);
                        let mut ok = !words.is_empty() && words.len() <= 2;
                        for &w in words {
                            let d = match self.text(w.0).to_ascii_lowercase().as_str() {
                                "left" if x == 0 => (-1, 0),
                                "right" if x == 0 => (1, 0),
                                "top" if y == 0 => (0, -1),
                                "bottom" if y == 0 => (0, 1),
                                _ => {
                                    ok = false;
                                    (0, 0)
                                }
                            };
                            if w.1 != w.0 + 1 || toks[w.0].kind != Tk::Ident {
                                ok = false;
                            }
                            x += d.0;
                            y += d.1;
                        }
                        if ok {
                            if legacy {
                                x = -x;
                                y = -y;
                            }
                            line = match (x, y) {
                                (0, -1) => GradientLine::Angle(0),
                                (1, 0) => GradientLine::Angle(90 * ONE),
                                (0, 1) => GradientLine::Angle(180 * ONE),
                                (-1, 0) => GradientLine::Angle(270 * ONE),
                                _ => GradientLine::Corner(x, y),
                            };
                            stops_from = first_end + 1;
                        } else if !legacy {
                            return None;
                        }
                    }
                }
                out.push(GradientPart::Linear { line, repeating });
            }
            "radial-gradient" => {
                let (mut circle, mut ellipse, mut size, mut at) = (false, false, None::<RadialSize>, center);
                let mut lens: Vec<Len> = Vec::new();
                let mut prelude = false;
                if legacy {
                    // -webkit-radial-gradient(<位置>?, <形> || <大きさ>?, 停止点...)
                    if !first.is_empty() && let Some(p) = self.position(lo, first_end) {
                        at = p;
                        stops_from = first_end + 1;
                    }
                    let lo2 = stops_from;
                    let e2 = comma_end(toks, lo2, close);
                    let ps = self.parts(lo2, e2);
                    if !ps.is_empty() && ps.iter().all(|&p| self.ident_is(p, "circle") || self.ident_is(p, "ellipse") || (p.1 == p.0 + 1 && toks[p.0].kind == Tk::Ident && extent_keyword(self.text(p.0)).is_some())) {
                        for &p in &ps {
                            if self.ident_is(p, "circle") {
                                circle = true;
                            } else if self.ident_is(p, "ellipse") {
                            } else {
                                size = extent_keyword(self.text(p.0));
                            }
                        }
                        stops_from = e2 + 1;
                    }
                } else {
                    let mut k = 0;
                    let mut last_len = false;
                    while k < first.len() {
                        let p = first[k];
                        if self.ident_is(p, "at") {
                            at = self.position(p.1, pre_end)?;
                            prelude = true;
                            k = first.len();
                            break;
                        } else if self.ident_is(p, "circle") && !circle && !ellipse {
                            circle = true;
                        } else if self.ident_is(p, "ellipse") && !circle && !ellipse {
                            ellipse = true;
                        } else if toks[p.0].kind == Tk::Ident && p.1 == p.0 + 1 && size.is_none() && lens.is_empty() {
                            // contain・cover は古い書き方だけ。大きさでなければ、色の名前で始まる停止点
                            let word = self.text(p.0);
                            match extent_keyword(word) {
                                Some(s) if !word.eq_ignore_ascii_case("contain") && !word.eq_ignore_ascii_case("cover") => size = Some(s),
                                _ => break,
                            }
                        } else if size.is_none() && let Some(l) = self.length(p.0, p.1) {
                            if lens.len() == 2 || matches!(l, Len::Px(v) if v < 0) || matches!(l, Len::Percent(v) if v < 0) {
                                return None;
                            }
                            // 長さの並びは続けて書く
                            if !lens.is_empty() && !last_len {
                                return None;
                            }
                            lens.push(l);
                            last_len = true;
                            prelude = true;
                            k += 1;
                            continue;
                        } else {
                            break;
                        }
                        prelude = true;
                        last_len = false;
                        k += 1;
                    }
                    if prelude && k < first.len() {
                        return None;
                    }
                    if prelude || first.is_empty() {
                        stops_from = first_end + 1;
                    }
                    // 円は 1 つの長さ（割合は不可）、楕円は 2 つ
                    match lens.len() {
                        0 => {}
                        1 if !ellipse && !matches!(lens[0], Len::Percent(_) | Len::Calc(_)) => {
                            circle = true;
                            size = Some(RadialSize::Len([lens[0], lens[0]]));
                        }
                        2 if !circle => size = Some(RadialSize::Len([lens[0], lens[1]])),
                        _ => return None,
                    }
                }
                out.push(GradientPart::Radial { circle, size: size.unwrap_or(RadialSize::FarthestCorner), at, repeating });
            }
            "conic-gradient" if !legacy => {
                let (mut from, mut at) = (0, center);
                let mut k = 0;
                while k < first.len() {
                    if self.ident_is(first[k], "from") && k + 1 < first.len() && k == 0 {
                        from = self.angle(first[k + 1].0, first[k + 1].1)?;
                        k += 2;
                    } else if self.ident_is(first[k], "at") {
                        at = self.position(first[k].1, pre_end)?;
                        k = first.len();
                    } else {
                        break;
                    }
                }
                if k > 0 {
                    if k < first.len() {
                        return None;
                    }
                    stops_from = first_end + 1;
                }
                out.push(GradientPart::Conic { from, at, repeating });
            }
            _ => return None,
        }
        // 新しい書き方の色が 1 つでもあれば、Oklab で混ぜる
        if how.is_none() && (stops_from..close).any(|i| super::color::is_modern(self.src, tk, i)) {
            how = Some(super::color::Interpolation::OKLAB);
        }
        out.extend(how.map(GradientPart::In));
        self.color_stops(stops_from.min(close), close, name == "conic-gradient", &mut out)?;
        Some(self.arena.gradients.intern(&out))
    }
}
