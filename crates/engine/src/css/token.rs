// CSS のトークナイザ（CSS Syntax Level 3 の 4 章）。入力全体をトークンの配列にする

use alloc::string::String;
use alloc::vec::Vec;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
#[repr(u8)]
pub(crate) enum Tk {
    Ident,
    Function,
    AtKeyword,
    Hash,
    String,
    BadString,
    Url,
    BadUrl,
    Delim,
    Number,
    Percentage,
    Dimension,
    Whitespace,
    Cdo,
    Cdc,
    Colon,
    Semicolon,
    Comma,
    LBracket,
    RBracket,
    LParen,
    RParen,
    LBrace,
    RBrace,
}

pub(crate) const F_ID: u8 = 1; // hash: 識別子として正しい
pub(crate) const F_INT: u8 = 2; // 数: 整数
pub(crate) const F_BUF: u8 = 4; // 値がエスケープを含み、作業用バッファにある
pub(crate) const F_UNIT_BUF: u8 = 8; // dimension の単位が作業用バッファにある
pub(crate) const F_UNMATCHED: u8 = 16; // 何も閉じない閉じ括弧

#[derive(Clone, Copy, Debug)]
pub(crate) struct Token {
    pub kind: Tk,
    pub flags: u8,
    pub start: u32, // 入力の中の範囲
    pub end: u32,
    // 名前・文字列・URL: 値の範囲 / 数: 値（i64 の下位・上位）/ delim: a が文字
    pub a: u32,
    pub b: u32,
    // 開き括弧・関数: 対応する閉じ括弧の番号（なければトークン数）/ dimension: 単位の位置
    pub c: u32,
}

impl Token {
    #[inline]
    pub fn num(&self) -> i64 {
        (self.a as u64 | (self.b as u64) << 32) as i64
    }

    /// 値の計算に使う数（16.16）。掛け算であふれないよう、整数部を ±2^24 に収める
    #[inline]
    pub fn val(&self) -> i64 {
        self.num().clamp(-(1 << 40), 1 << 40)
    }

    #[inline]
    pub fn is_delim(&self, c: u8) -> bool {
        self.kind == Tk::Delim && self.a == c as u32
    }

    #[inline]
    pub fn is_int(&self) -> bool {
        self.flags & F_INT != 0
    }

    /// 開き括弧か関数か
    #[inline]
    pub fn opens(&self) -> bool {
        matches!(self.kind, Tk::Function | Tk::LParen | Tk::LBracket | Tk::LBrace)
    }
}

pub(crate) struct Tokens {
    pub toks: Vec<Token>,
    buf: String,
    units: Vec<(u32, u32, u32)>, // エスケープを含む単位: バッファの中の範囲と、数の表記の終わり
    stack: Vec<u32>,
}

#[inline]
fn is_ws(c: u8) -> bool {
    matches!(c, b' ' | b'\t' | b'\n' | b'\r' | b'\x0c')
}

#[inline]
fn is_newline(c: u8) -> bool {
    matches!(c, b'\n' | b'\r' | b'\x0c')
}

#[inline]
fn is_name_start(c: u8) -> bool {
    c.is_ascii_alphabetic() || c == b'_' || c >= 0x80 || c == 0
}

#[inline]
fn is_name(c: u8) -> bool {
    is_name_start(c) || c.is_ascii_digit() || c == b'-'
}

// エスケープなしでそのまま読める名前のバイト
const fn plain_name() -> [bool; 256] {
    let mut t = [false; 256];
    let mut c = 1;
    while c < 256 {
        let b = c as u8;
        t[c] = b.is_ascii_alphanumeric() || b == b'_' || b == b'-' || b >= 0x80;
        c += 1;
    }
    t
}
static PLAIN_NAME: [bool; 256] = plain_name();

fn valid_escape(b: &[u8], i: usize) -> bool {
    b.get(i) == Some(&b'\\') && !b.get(i + 1).is_some_and(|&c| is_newline(c))
}

fn starts_ident(b: &[u8], i: usize) -> bool {
    match b.get(i) {
        Some(b'-') => match b.get(i + 1) {
            Some(&c) if is_name_start(c) || c == b'-' => true,
            _ => valid_escape(b, i + 1),
        },
        Some(b'\\') => valid_escape(b, i),
        Some(&c) => is_name_start(c),
        None => false,
    }
}

fn starts_number(b: &[u8], i: usize) -> bool {
    let digit = |k: usize| b.get(k).is_some_and(|c| c.is_ascii_digit());
    match b.get(i) {
        Some(b'+') | Some(b'-') => digit(i + 1) || (b.get(i + 1) == Some(&b'.') && digit(i + 2)),
        Some(b'.') => digit(i + 1),
        Some(c) => c.is_ascii_digit(),
        None => false,
    }
}

// 10 進の表記を固定小数点にする。大きすぎる値は切り詰める
fn parse_number(s: &[u8]) -> (i64, bool) {
    const LIMIT: u128 = 1 << 46;
    let mut i = 0;
    let neg = s.first() == Some(&b'-');
    if matches!(s.first(), Some(b'+') | Some(b'-')) {
        i += 1;
    }
    let mut mant: u128 = 0;
    let mut scale: i32 = 0; // 値 = mant × 10^scale
    let mut int = true;
    while i < s.len() && s[i].is_ascii_digit() {
        if mant < LIMIT {
            mant = mant * 10 + (s[i] - b'0') as u128;
        } else {
            scale += 1;
        }
        i += 1;
    }
    if i + 1 < s.len() && s[i] == b'.' && s[i + 1].is_ascii_digit() {
        int = false;
        i += 1;
        while i < s.len() && s[i].is_ascii_digit() {
            if mant < LIMIT {
                mant = mant * 10 + (s[i] - b'0') as u128;
                scale -= 1;
            }
            i += 1;
        }
    }
    if i < s.len() && (s[i] | 0x20) == b'e' {
        int = false;
        i += 1;
        let eneg = s.get(i) == Some(&b'-');
        if matches!(s.get(i), Some(b'+') | Some(b'-')) {
            i += 1;
        }
        let mut e: i32 = 0;
        while i < s.len() && s[i].is_ascii_digit() {
            e = (e * 10 + (s[i] - b'0') as i32).min(1000);
            i += 1;
        }
        scale += if eneg { -e } else { e };
    }
    let mut v: u128 = mant << 16;
    if scale > 0 {
        for _ in 0..scale.min(40) {
            v = (v * 10).min(LIMIT << 16);
        }
    } else if scale < 0 {
        // 四捨五入する
        let mut k = -scale;
        while k > 1 && v > 0 {
            v /= 10;
            k -= 1;
        }
        if k >= 1 {
            v = (v + 5) / 10;
        }
    }
    let v = v.min(LIMIT << 16) as i64;
    (if neg { -v } else { v }, int)
}

impl Tokens {
    pub fn new() -> Tokens {
        Tokens { toks: Vec::new(), buf: String::new(), units: Vec::new(), stack: Vec::new() }
    }

    /// 名前・文字列・URL の値
    #[inline]
    pub fn text<'a>(&'a self, src: &'a str, t: &Token) -> &'a str {
        let from = if t.flags & F_BUF != 0 { self.buf.as_str() } else { src };
        from.get(t.a as usize..t.b as usize).unwrap_or("")
    }

    /// dimension の単位
    pub fn unit<'a>(&'a self, src: &'a str, t: &Token) -> &'a str {
        if t.flags & F_UNIT_BUF != 0 {
            let (a, b, _) = self.units.get(t.c as usize).copied().unwrap_or((0, 0, 0));
            self.buf.get(a as usize..b as usize).unwrap_or("")
        } else {
            src.get(t.c as usize..t.end as usize).unwrap_or("")
        }
    }

    /// 数の表記（単位や % を除いた部分）
    #[cfg(test)]
    pub fn number_repr<'a>(&self, src: &'a str, t: &Token) -> &'a str {
        let end = if t.flags & F_UNIT_BUF != 0 { self.units.get(t.c as usize).map_or(t.start, |u| u.2) } else { t.c };
        src.get(t.start as usize..end as usize).unwrap_or("")
    }

    // バックスラッシュの次（i）から、エスケープされた 1 文字を読む
    fn escape(src: &str, mut i: usize) -> (char, usize) {
        let b = src.as_bytes();
        let Some(&c) = b.get(i) else { return ('\u{FFFD}', i) };
        if c.is_ascii_hexdigit() {
            let mut v: u32 = 0;
            let mut k = 0;
            while k < 6 && i < b.len() && b[i].is_ascii_hexdigit() {
                v = v * 16 + (b[i] as char).to_digit(16).unwrap_or(0);
                i += 1;
                k += 1;
            }
            if i < b.len() && is_ws(b[i]) {
                i += if b[i] == b'\r' && b.get(i + 1) == Some(&b'\n') { 2 } else { 1 };
            }
            let ch = if v == 0 { '\u{FFFD}' } else { char::from_u32(v).unwrap_or('\u{FFFD}') };
            return (ch, i);
        }
        if c == 0 {
            return ('\u{FFFD}', i + 1);
        }
        match src.get(i..).and_then(|s| s.chars().next()) {
            Some(ch) => (ch, i + ch.len_utf8()),
            None => ('\u{FFFD}', i + 1),
        }
    }

    // 名前を読む。(値の始まり, 終わり, バッファにあるか, 次の位置)
    fn name(&mut self, src: &str, start: usize) -> (u32, u32, bool, usize) {
        let b = src.as_bytes();
        let mut i = start;
        while i < b.len() && PLAIN_NAME[b[i] as usize] {
            i += 1;
        }
        if !(i < b.len() && (b[i] == 0 || valid_escape(b, i))) {
            return (start as u32, i as u32, false, i);
        }
        let a = self.buf.len();
        self.buf.push_str(&src[start..i]);
        loop {
            let run = i;
            while i < b.len() && PLAIN_NAME[b[i] as usize] {
                i += 1;
            }
            self.buf.push_str(src.get(run..i).unwrap_or(""));
            if i < b.len() && b[i] == 0 {
                self.buf.push('\u{FFFD}');
                i += 1;
            } else if valid_escape(b, i) {
                let (ch, next) = Self::escape(src, i + 1);
                self.buf.push(ch);
                i = next;
            } else {
                break;
            }
        }
        (a as u32, self.buf.len() as u32, true, i)
    }

    #[allow(clippy::too_many_arguments)]
    fn push(&mut self, kind: Tk, flags: u8, start: usize, end: usize, a: u32, b: u32, c: u32) {
        self.toks.push(Token { kind, flags, start: start as u32, end: end as u32, a, b, c });
    }

    fn open(&mut self) {
        self.stack.push(self.toks.len() as u32 - 1);
    }

    // 閉じ括弧。いちばん内側の開き括弧と対になるときだけ閉じる
    fn close(&mut self, kind: Tk, at: usize) {
        let idx = self.toks.len() as u32;
        let mut flags = F_UNMATCHED;
        if let Some(&top) = self.stack.last() {
            let want = match self.toks[top as usize].kind {
                Tk::LBrace => Tk::RBrace,
                Tk::LBracket => Tk::RBracket,
                _ => Tk::RParen,
            };
            // 別の種類の括弧の中なら何も閉じない（ただのトークンとして扱う）
            if want == kind {
                self.stack.pop();
                self.toks[top as usize].c = idx;
                flags = 0;
            }
        }
        self.push(kind, flags, at, at + 1, 0, 0, 0);
    }

    pub fn tokenize(&mut self, src: &str) {
        self.tokenize_chunk(src, usize::MAX);
    }

    /// 先頭から、トークンが max 個以上になったあとの最初の最上位の `}` の直後まで読み、読んだバイト数を返す。
    /// 最上位の規則の切れ目なので、続きは別に読んでもトークンは変わらない
    pub fn tokenize_chunk(&mut self, src: &str, max: usize) -> usize {
        self.toks.clear();
        self.buf.clear();
        self.units.clear();
        self.stack.clear();
        // 位置を u32 で持つ
        let mut limit = src.len().min(u32::MAX as usize / 2);
        while !src.is_char_boundary(limit) {
            limit -= 1;
        }
        let src = &src[..limit];
        let b = src.as_bytes();
        let n = b.len();
        self.toks.reserve((n / 4).min(max.saturating_add(64)));
        let mut i = 0;
        while i < n {
            if self.toks.len() >= max
                && self.stack.is_empty()
                && self.toks.last().is_some_and(|t| t.kind == Tk::RBrace && t.flags == 0)
            {
                return i;
            }
            let start = i;
            let c = b[i];
            match c {
                b' ' | b'\t' | b'\n' | b'\r' | b'\x0c' => {
                    while i < n && is_ws(b[i]) {
                        i += 1;
                    }
                    self.push(Tk::Whitespace, 0, start, i, 0, 0, 0);
                }
                b'/' if b.get(i + 1) == Some(&b'*') => {
                    i += 2;
                    loop {
                        match b[i.min(n)..].iter().position(|&c| c == b'*') {
                            Some(p) if b.get(i + p + 1) == Some(&b'/') => {
                                i += p + 2;
                                break;
                            }
                            Some(p) => i += p + 1,
                            None => {
                                i = n;
                                break;
                            }
                        }
                    }
                }
                b'"' | b'\'' => i = self.string(src, i),
                b'#' => {
                    if b.get(i + 1).is_some_and(|&c| is_name(c)) || valid_escape(b, i + 1) {
                        let id = if starts_ident(b, i + 1) { F_ID } else { 0 };
                        let (a, e, buf, next) = self.name(src, i + 1);
                        i = next;
                        self.push(Tk::Hash, id | if buf { F_BUF } else { 0 }, start, i, a, e, 0);
                    } else {
                        i += 1;
                        self.push(Tk::Delim, 0, start, i, c as u32, 0, 0);
                    }
                }
                b'(' => {
                    i += 1;
                    self.push(Tk::LParen, 0, start, i, 0, 0, u32::MAX);
                    self.open();
                }
                b'[' => {
                    i += 1;
                    self.push(Tk::LBracket, 0, start, i, 0, 0, u32::MAX);
                    self.open();
                }
                b'{' => {
                    i += 1;
                    self.push(Tk::LBrace, 0, start, i, 0, 0, u32::MAX);
                    self.open();
                }
                b')' => {
                    self.close(Tk::RParen, i);
                    i += 1;
                }
                b']' => {
                    self.close(Tk::RBracket, i);
                    i += 1;
                }
                b'}' => {
                    self.close(Tk::RBrace, i);
                    i += 1;
                }
                b',' => {
                    i += 1;
                    self.push(Tk::Comma, 0, start, i, 0, 0, 0);
                }
                b':' => {
                    i += 1;
                    self.push(Tk::Colon, 0, start, i, 0, 0, 0);
                }
                b';' => {
                    i += 1;
                    self.push(Tk::Semicolon, 0, start, i, 0, 0, 0);
                }
                b'<' if b[i..].starts_with(b"<!--") => {
                    i += 4;
                    self.push(Tk::Cdo, 0, start, i, 0, 0, 0);
                }
                b'-' if b[i..].starts_with(b"-->") && !starts_number(b, i) => {
                    i += 3;
                    self.push(Tk::Cdc, 0, start, i, 0, 0, 0);
                }
                b'@' if starts_ident(b, i + 1) => {
                    let (a, e, buf, next) = self.name(src, i + 1);
                    i = next;
                    self.push(Tk::AtKeyword, if buf { F_BUF } else { 0 }, start, i, a, e, 0);
                }
                _ if starts_number(b, i) => i = self.numeric(src, i),
                _ if starts_ident(b, i) => i = self.ident_like(src, i),
                _ => {
                    i += 1;
                    self.push(Tk::Delim, 0, start, i, c as u32, 0, 0);
                }
            }
        }
        // 閉じられなかった括弧は、入力の終わりまで
        let len = self.toks.len() as u32;
        for &o in &self.stack {
            self.toks[o as usize].c = len;
        }
        self.stack.clear();
        n
    }

    fn string(&mut self, src: &str, start: usize) -> usize {
        let b = src.as_bytes();
        let quote = b[start];
        let mut i = start + 1;
        while i < b.len() && b[i] != quote && b[i] != b'\\' && !is_newline(b[i]) && b[i] != 0 {
            i += 1;
        }
        if i >= b.len() || b[i] == quote {
            let end = (i + 1).min(b.len());
            self.push(Tk::String, 0, start, end, start as u32 + 1, i as u32, 0);
            return end;
        }
        let a = self.buf.len();
        self.buf.push_str(&src[start + 1..i]);
        loop {
            let run = i;
            while i < b.len() && b[i] != quote && b[i] != b'\\' && !is_newline(b[i]) && b[i] != 0 {
                i += 1;
            }
            self.buf.push_str(src.get(run..i).unwrap_or(""));
            if i >= b.len() {
                break;
            }
            match b[i] {
                0 => {
                    self.buf.push('\u{FFFD}');
                    i += 1;
                }
                b'\\' => {
                    if i + 1 >= b.len() {
                        i += 1;
                    } else if is_newline(b[i + 1]) {
                        // 行の継続
                        i += if b[i + 1] == b'\r' && b.get(i + 2) == Some(&b'\n') { 3 } else { 2 };
                    } else {
                        let (ch, next) = Self::escape(src, i + 1);
                        self.buf.push(ch);
                        i = next;
                    }
                }
                c if c == quote => {
                    i += 1;
                    break;
                }
                _ => {
                    // 改行で文字列が切れた
                    self.buf.truncate(a);
                    self.push(Tk::BadString, 0, start, i, 0, 0, 0);
                    return i;
                }
            }
        }
        self.push(Tk::String, F_BUF, start, i, a as u32, self.buf.len() as u32, 0);
        i
    }

    fn numeric(&mut self, src: &str, start: usize) -> usize {
        let b = src.as_bytes();
        let mut i = start;
        if matches!(b[i], b'+' | b'-') {
            i += 1;
        }
        while i < b.len() && b[i].is_ascii_digit() {
            i += 1;
        }
        if i + 1 < b.len() && b[i] == b'.' && b[i + 1].is_ascii_digit() {
            i += 2;
            while i < b.len() && b[i].is_ascii_digit() {
                i += 1;
            }
        }
        if i < b.len() && (b[i] | 0x20) == b'e' {
            let k = if matches!(b.get(i + 1), Some(b'+') | Some(b'-')) { i + 2 } else { i + 1 };
            if b.get(k).is_some_and(|c| c.is_ascii_digit()) {
                i = k;
                while i < b.len() && b[i].is_ascii_digit() {
                    i += 1;
                }
            }
        }
        let (v, int) = parse_number(&b[start..i]);
        let flags = if int { F_INT } else { 0 };
        let (lo, hi) = (v as u64 as u32, (v as u64 >> 32) as u32);
        if starts_ident(b, i) {
            let (a, e, buf, next) = self.name(src, i);
            if buf {
                self.units.push((a, e, i as u32));
                let u = self.units.len() as u32 - 1;
                self.push(Tk::Dimension, flags | F_UNIT_BUF, start, next, lo, hi, u);
            } else {
                self.push(Tk::Dimension, flags, start, next, lo, hi, i as u32);
            }
            return next;
        }
        if b.get(i) == Some(&b'%') {
            self.push(Tk::Percentage, flags, start, i + 1, lo, hi, i as u32);
            return i + 1;
        }
        self.push(Tk::Number, flags, start, i, lo, hi, i as u32);
        i
    }

    fn ident_like(&mut self, src: &str, start: usize) -> usize {
        let b = src.as_bytes();
        let (a, e, buf, mut i) = self.name(src, start);
        let flags = if buf { F_BUF } else { 0 };
        if b.get(i) != Some(&b'(') {
            self.push(Tk::Ident, flags, start, i, a, e, 0);
            return i;
        }
        i += 1;
        let name = if buf { &self.buf[a as usize..e as usize] } else { &src[a as usize..e as usize] };
        if name.eq_ignore_ascii_case("url") {
            let mut k = i;
            while k < b.len() && is_ws(b[k]) {
                k += 1;
            }
            if !matches!(b.get(k), Some(b'"') | Some(b'\'')) {
                return self.url(src, start, k);
            }
        }
        self.push(Tk::Function, flags, start, i, a, e, u32::MAX);
        self.open();
        i
    }

    // 引用符なしの url(...)。i は空白を飛ばした後の位置
    fn url(&mut self, src: &str, start: usize, mut i: usize) -> usize {
        let b = src.as_bytes();
        let a = self.buf.len();
        let mut bad = false;
        while let Some(&c) = b.get(i) {
            match c {
                b')' => {
                    i += 1;
                    break;
                }
                _ if is_ws(c) => {
                    while i < b.len() && is_ws(b[i]) {
                        i += 1;
                    }
                    if i < b.len() && b[i] != b')' {
                        bad = true;
                        break;
                    }
                }
                b'"' | b'\'' | b'(' | 1..=8 | 0x0B | 0x0E..=0x1F | 0x7F => {
                    bad = true;
                    break;
                }
                b'\\' => {
                    if !valid_escape(b, i) {
                        bad = true;
                        break;
                    }
                    let (ch, next) = Self::escape(src, i + 1);
                    self.buf.push(ch);
                    i = next;
                }
                0 => {
                    self.buf.push('\u{FFFD}');
                    i += 1;
                }
                _ => {
                    let run = i;
                    while i < b.len() && !matches!(b[i], b')' | b'"' | b'\'' | b'(' | b'\\' | 0..=0x20 | 0x7F) {
                        i += 1;
                    }
                    self.buf.push_str(src.get(run..i).unwrap_or(""));
                }
            }
        }
        if bad {
            self.buf.truncate(a);
            while i < b.len() && b[i] != b')' {
                i += if valid_escape(b, i) { 2 } else { 1 };
            }
            let end = (i + 1).min(b.len());
            self.push(Tk::BadUrl, 0, start, end, 0, 0, 0);
            return end;
        }
        self.push(Tk::Url, F_BUF, start, i, a as u32, self.buf.len() as u32, 0);
        i
    }
}
