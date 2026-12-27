// CSS Syntax Level 3 の 5 章のうち、規則・宣言の切り出し。トークンの配列の上で、範囲を返すだけ

use alloc::string::String;
use alloc::vec::Vec;

use super::token::{Tk, Token, Tokens};

/// 保存しておく文字列（URL、カスタムプロパティの値、あとで解釈する値など）
pub(crate) struct Texts {
    pub buf: String,
    pub spans: Vec<(u32, u32)>,
}

impl Texts {
    pub fn new() -> Texts {
        Texts { buf: String::new(), spans: Vec::new() }
    }

    pub fn add(&mut self, s: &str) -> u32 {
        let start = self.buf.len() as u32;
        self.buf.push_str(s);
        self.spans.push((start, s.len() as u32));
        self.spans.len() as u32 - 1
    }

    pub fn iter(&self) -> impl Iterator<Item = &str> {
        (0..self.spans.len() as u32).map(|id| self.get(id))
    }

    pub fn get(&self, id: u32) -> &str {
        match self.spans.get(id as usize) {
            Some(&(start, len)) => self.buf.get(start as usize..(start + len) as usize).unwrap_or(""),
            None => "",
        }
    }

    pub fn memory(&self) -> usize {
        self.buf.capacity() + self.spans.capacity() * 8
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum Mode {
    /// スタイルシートの最上位（<!-- と --> を読み飛ばす）
    Stylesheet,
    /// 規則の並び（@media の中など）
    Rules,
    /// 宣言の並び（古い定義。入れ子の規則は認めない。style 属性と @font-face）
    Declarations,
    /// スタイル規則のブロックの中（宣言と、入れ子の規則）
    Block,
}

/// 範囲はトークンの番号（lo 以上 hi 未満）
#[derive(Clone, Copy, Debug)]
pub(crate) enum Item {
    AtRule {
        name: usize,
        prelude: (usize, usize),
        block: Option<(usize, usize)>,
    },
    Rule {
        prelude: (usize, usize),
        block: (usize, usize),
    },
    Decl {
        name: usize,
        value: (usize, usize),
        important: bool,
    },
    /// 捨てた（構文エラー）
    Error,
}

#[inline]
pub(crate) fn skip_ws(toks: &[Token], mut i: usize, end: usize) -> usize {
    while i < end && toks[i].kind == Tk::Whitespace {
        i += 1;
    }
    i
}

/// 前後の空白を除く
pub(crate) fn trim(toks: &[Token], mut lo: usize, mut hi: usize) -> (usize, usize) {
    lo = skip_ws(toks, lo, hi);
    while hi > lo && toks[hi - 1].kind == Tk::Whitespace {
        hi -= 1;
    }
    (lo, hi)
}

/// i の次の構成要素の位置（括弧や関数はまるごと飛ばす）
#[inline]
pub(crate) fn next(toks: &[Token], i: usize, end: usize) -> usize {
    if toks[i].opens() { (toks[i].c as usize + 1).min(end) } else { i + 1 }
}

enum Stop {
    Block(usize),
    Semicolon(usize),
    End,
}

// 規則の前置きの終わり（最上位の `{`、semicolon が真なら `;` も）を探す
fn scan_prelude(toks: &[Token], mut i: usize, end: usize, semicolon: bool) -> Stop {
    while i < end {
        match toks[i].kind {
            Tk::LBrace => return Stop::Block(i),
            Tk::Semicolon if semicolon => return Stop::Semicolon(i),
            _ => i = next(toks, i, end),
        }
    }
    Stop::End
}

// 最上位の `;` の位置（なければ end）
fn scan_value(toks: &[Token], mut i: usize, end: usize) -> usize {
    while i < end && toks[i].kind != Tk::Semicolon {
        i = next(toks, i, end);
    }
    i
}

/// 値の末尾の `!important` を外す
pub(crate) fn split_important(src: &str, tk: &Tokens, lo: usize, hi: usize) -> (usize, bool) {
    let toks = &tk.toks;
    let (lo, hi) = trim(toks, lo, hi);
    if hi >= lo + 2 && toks[hi - 1].kind == Tk::Ident && tk.text(src, &toks[hi - 1]).eq_ignore_ascii_case("important") {
        let mut k = hi - 1;
        while k > lo && toks[k - 1].kind == Tk::Whitespace {
            k -= 1;
        }
        if k > lo && toks[k - 1].is_delim(b'!') {
            return (k - 1, true);
        }
    }
    (hi, false)
}

// 最上位に {} ブロックがあり、ほかにも空白以外があるか（そういう値は宣言ではなく、入れ子の規則）
fn block_with_others(toks: &[Token], lo: usize, hi: usize) -> bool {
    let (mut i, mut block, mut others) = (lo, false, false);
    while i < hi {
        match toks[i].kind {
            Tk::LBrace => {
                if block {
                    return true;
                }
                block = true;
            }
            Tk::Whitespace => {}
            _ => others = true,
        }
        i = next(toks, i, hi);
    }
    block && others
}

fn block_range(toks: &[Token], open: usize, end: usize) -> (usize, usize) {
    (open + 1, (toks[open].c as usize).min(end))
}

/// 次の規則か宣言を切り出す。i を進める。範囲の終わりなら None
pub(crate) fn next_item(src: &str, tk: &Tokens, i: &mut usize, end: usize, mode: Mode) -> Option<Item> {
    let toks = &tk.toks;
    let end = end.min(toks.len());
    loop {
        if *i >= end {
            return None;
        }
        let t = &toks[*i];
        match t.kind {
            Tk::Whitespace => *i += 1,
            Tk::Semicolon if matches!(mode, Mode::Declarations | Mode::Block) => *i += 1,
            Tk::Cdo | Tk::Cdc if mode == Mode::Stylesheet => *i += 1,
            Tk::AtKeyword => {
                let name = *i;
                let lo = *i + 1;
                return Some(match scan_prelude(toks, lo, end, true) {
                    Stop::Block(b) => {
                        let block = block_range(toks, b, end);
                        *i = (block.1 + 1).min(end);
                        Item::AtRule { name, prelude: (lo, b), block: Some(block) }
                    }
                    Stop::Semicolon(s) => {
                        *i = s + 1;
                        Item::AtRule { name, prelude: (lo, s), block: None }
                    }
                    Stop::End => {
                        *i = end;
                        Item::AtRule { name, prelude: (lo, end), block: None }
                    }
                });
            }
            _ if matches!(mode, Mode::Declarations | Mode::Block) => {
                let start = *i;
                if t.kind == Tk::Ident {
                    let k = skip_ws(toks, start + 1, end);
                    if k < end && toks[k].kind == Tk::Colon {
                        let stop = scan_value(toks, k + 1, end);
                        let custom = tk.text(src, t).starts_with("--");
                        if mode == Mode::Declarations || custom || !block_with_others(toks, k + 1, stop) {
                            *i = stop;
                            let (hi, important) = split_important(src, tk, k + 1, stop);
                            let (lo, hi) = trim(toks, k + 1, hi);
                            return Some(Item::Decl { name: start, value: (lo, hi), important });
                        }
                    }
                }
                if mode == Mode::Declarations {
                    *i = scan_value(toks, start, end);
                    return Some(Item::Error);
                }
                // 宣言でなければ、入れ子の規則として読み直す
                return Some(match scan_prelude(toks, start, end, true) {
                    Stop::Block(b) => {
                        let block = block_range(toks, b, end);
                        *i = (block.1 + 1).min(end);
                        Item::Rule { prelude: (start, b), block }
                    }
                    Stop::Semicolon(s) => {
                        *i = s + 1;
                        Item::Error
                    }
                    Stop::End => {
                        *i = end;
                        Item::Error
                    }
                });
            }
            _ => {
                let start = *i;
                return Some(match scan_prelude(toks, start, end, false) {
                    Stop::Block(b) => {
                        let block = block_range(toks, b, end);
                        *i = (block.1 + 1).min(end);
                        Item::Rule { prelude: (start, b), block }
                    }
                    _ => {
                        *i = end;
                        Item::Error
                    }
                });
            }
        }
    }
}

/// An+B（:nth-child などの引数）
pub(crate) fn parse_anb(src: &str, tk: &Tokens, lo: usize, hi: usize) -> Option<(i32, i32)> {
    let toks = &tk.toks;
    let (lo, hi) = trim(toks, lo, hi);
    if lo >= hi {
        return None;
    }
    let int = |t: &Token| -> Option<i32> {
        if t.is_int() { Some((t.num() >> 16).clamp(i32::MIN as i64, i32::MAX as i64) as i32) } else { None }
    };
    let signed = |t: &Token| matches!(src.as_bytes().get(t.start as usize), Some(b'+') | Some(b'-'));
    // "n" "n-" "n-3" の形の名前を読む。(n の後に - だけが残るか, B)
    let tail = |s: &str| -> Option<(bool, Option<i32>)> {
        let rest = s.get(1..)?;
        if !s.as_bytes().first().is_some_and(|c| c | 0x20 == b'n') {
            return None;
        }
        if rest.is_empty() {
            return Some((false, None));
        }
        if rest == "-" {
            return Some((true, None));
        }
        let digits = rest.strip_prefix('-')?;
        if digits.is_empty() || !digits.bytes().all(|c| c.is_ascii_digit()) {
            return None;
        }
        Some((false, Some(-digits.parse::<i32>().ok()?)))
    };
    let mut i = lo;
    let t = &toks[i];
    let (a, rest): (i32, (bool, Option<i32>));
    match t.kind {
        Tk::Number => {
            return if hi == lo + 1 { int(t).map(|b| (0, b)) } else { None };
        }
        Tk::Ident => {
            let s = tk.text(src, t);
            if hi == lo + 1 && s.eq_ignore_ascii_case("odd") {
                return Some((2, 1));
            }
            if hi == lo + 1 && s.eq_ignore_ascii_case("even") {
                return Some((2, 0));
            }
            if let Some(r) = s.strip_prefix('-') {
                a = -1;
                rest = tail(r)?;
            } else {
                a = 1;
                rest = tail(s)?;
            }
            i += 1;
        }
        Tk::Delim if t.is_delim(b'+') && i + 1 < hi && toks[i + 1].kind == Tk::Ident => {
            a = 1;
            rest = tail(tk.text(src, &toks[i + 1]))?;
            i += 2;
        }
        Tk::Dimension => {
            a = int(t)?;
            rest = tail(tk.unit(src, t))?;
            i += 1;
        }
        _ => return None,
    }
    let (dangling, b) = rest;
    if let Some(b) = b {
        return if skip_ws(toks, i, hi) == hi { Some((a, b)) } else { None };
    }
    i = skip_ws(toks, i, hi);
    if dangling {
        // "n-" の後は、符号なしの整数
        if i + 1 == hi && toks[i].kind == Tk::Number && !signed(&toks[i]) {
            return int(&toks[i]).map(|b| (a, -b));
        }
        return None;
    }
    if i == hi {
        return Some((a, 0));
    }
    let t = &toks[i];
    if t.kind == Tk::Number && signed(t) && i + 1 == hi {
        return int(t).map(|b| (a, b));
    }
    if t.is_delim(b'+') || t.is_delim(b'-') {
        let k = skip_ws(toks, i + 1, hi);
        if k + 1 == hi && toks[k].kind == Tk::Number && !signed(&toks[k]) {
            let b = int(&toks[k])?;
            return Some((a, if t.is_delim(b'-') { -b } else { b }));
        }
    }
    None
}
