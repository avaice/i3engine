//! 字句解析。バイト列をそのまま読み、トークンごとの確保はしない。
//! 文字列・テンプレート・識別子の値はトークンに持たず、位置だけ持つ（値は必要なときに cook などで取り出す）。

use crate::Error;
use crate::ast::{Span, Str};
use crate::unicode_tables::{ID_CONTINUE, ID_START};
use alloc::borrow::Cow;
use alloc::format;
use alloc::string::String;
use alloc::vec::Vec;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum T {
    Eof,
    Ident,
    /// `#name`（start は `#` の位置）
    Private,
    Num,
    BigInt,
    Str,
    Regex,
    /// テンプレートの最後の部分（`` ` `` で終わる。最初から終わりまで 1 つのものを含む）
    Template,
    /// テンプレートの `${` で終わる部分
    TemplateHead,
    LBrace,
    RBrace,
    LParen,
    RParen,
    LBracket,
    RBracket,
    Dot,
    Ellipsis,
    Semi,
    Comma,
    Lt,
    Gt,
    LtEq,
    GtEq,
    EqEq,
    NotEq,
    EqEqEq,
    NotEqEq,
    Plus,
    Minus,
    Star,
    Slash,
    Percent,
    StarStar,
    PlusPlus,
    MinusMinus,
    Shl,
    Shr,
    UShr,
    Amp,
    Pipe,
    Caret,
    Bang,
    Tilde,
    AmpAmp,
    PipePipe,
    QQ,
    Question,
    QDot,
    Colon,
    /// `@`（デコレーター）
    At,
    Eq,
    PlusEq,
    MinusEq,
    StarEq,
    SlashEq,
    PercentEq,
    StarStarEq,
    ShlEq,
    ShrEq,
    UShrEq,
    AmpEq,
    PipeEq,
    CaretEq,
    AmpAmpEq,
    PipePipeEq,
    QQEq,
    Arrow,
    // ここから予約語（常に識別子にできない）。Break 以降が予約語
    Break,
    Case,
    Catch,
    Class,
    Const,
    Continue,
    Debugger,
    Default,
    Delete,
    Do,
    Else,
    Enum,
    Export,
    Extends,
    False,
    Finally,
    For,
    Function,
    If,
    Import,
    In,
    Instanceof,
    New,
    Null,
    Return,
    Super,
    Switch,
    This,
    Throw,
    True,
    Try,
    Typeof,
    Var,
    Void,
    While,
    With,
}

impl T {
    #[inline]
    pub fn is_keyword(self) -> bool {
        self as u8 >= T::Break as u8
    }
}

#[derive(Clone, Copy, Debug)]
pub struct Token {
    pub t: T,
    pub start: u32,
    pub end: u32,
    /// この前に改行がある
    pub nl: bool,
    /// 識別子・文字列・テンプレートにエスケープ（テンプレートは CR も）がある
    pub esc: bool,
    /// 数値: 古い形式の 8 進など。文字列: 8 進エスケープ・\8 \9。テンプレート: 不正なエスケープ
    pub octal: bool,
    /// 正規表現: パターンの終わり
    pub aux: u32,
    pub num: f64,
}

impl Token {
    pub const EOF: Token = Token { t: T::Eof, start: 0, end: 0, nl: false, esc: false, octal: false, aux: 0, num: 0.0 };
}

#[derive(Clone, Copy)]
pub struct Lexer<'a> {
    pub src: &'a str,
    b: &'a [u8],
    pub pos: usize,
    module: bool,
}

// 1: 識別子の最初に使える ASCII、2: 識別子の途中で使える ASCII（1 を含む）
const fn make_table() -> [u8; 256] {
    let mut t = [0u8; 256];
    let mut i = 0;
    while i < 256 {
        let c = i as u8;
        if c.is_ascii_alphabetic() || c == b'_' || c == b'$' {
            t[i] = 3;
        } else if c.is_ascii_digit() {
            t[i] = 2;
        }
        i += 1;
    }
    t
}
static CLASS: [u8; 256] = make_table();

fn in_table(table: &[(u32, u32)], c: u32) -> bool {
    table
        .binary_search_by(|&(lo, hi)| {
            if c < lo {
                core::cmp::Ordering::Greater
            } else if c > hi {
                core::cmp::Ordering::Less
            } else {
                core::cmp::Ordering::Equal
            }
        })
        .is_ok()
}

pub fn is_id_start(c: u32) -> bool {
    if c < 0x80 { CLASS[c as usize] & 1 != 0 } else { in_table(&ID_START, c) }
}

pub fn is_id_continue(c: u32) -> bool {
    if c < 0x80 { CLASS[c as usize] != 0 } else { c == 0x200C || c == 0x200D || in_table(&ID_CONTINUE, c) }
}

fn is_space(c: u32) -> bool {
    matches!(c, 0xA0 | 0x1680 | 0x2000..=0x200A | 0x202F | 0x205F | 0x3000 | 0xFEFF)
}

fn keyword(b: &[u8]) -> Option<T> {
    Some(match b.len() {
        2 => match b {
            b"do" => T::Do,
            b"if" => T::If,
            b"in" => T::In,
            _ => return None,
        },
        3 => match b {
            b"for" => T::For,
            b"new" => T::New,
            b"try" => T::Try,
            b"var" => T::Var,
            _ => return None,
        },
        4 => match b {
            b"case" => T::Case,
            b"else" => T::Else,
            b"enum" => T::Enum,
            b"null" => T::Null,
            b"this" => T::This,
            b"true" => T::True,
            b"void" => T::Void,
            b"with" => T::With,
            _ => return None,
        },
        5 => match b {
            b"break" => T::Break,
            b"catch" => T::Catch,
            b"class" => T::Class,
            b"const" => T::Const,
            b"false" => T::False,
            b"super" => T::Super,
            b"throw" => T::Throw,
            b"while" => T::While,
            _ => return None,
        },
        6 => match b {
            b"delete" => T::Delete,
            b"export" => T::Export,
            b"import" => T::Import,
            b"return" => T::Return,
            b"switch" => T::Switch,
            b"typeof" => T::Typeof,
            _ => return None,
        },
        7 => match b {
            b"default" => T::Default,
            b"extends" => T::Extends,
            b"finally" => T::Finally,
            _ => return None,
        },
        8 => match b {
            b"continue" => T::Continue,
            b"debugger" => T::Debugger,
            b"function" => T::Function,
            _ => return None,
        },
        10 => match b {
            b"instanceof" => T::Instanceof,
            _ => return None,
        },
        _ => return None,
    })
}

/// 予約語か（エスケープされた識別子の検査用）
pub fn is_reserved_word(s: &str) -> bool {
    keyword(s.as_bytes()).is_some()
}

fn hex_val(c: u8) -> Option<u32> {
    match c {
        b'0'..=b'9' => Some((c - b'0') as u32),
        b'a'..=b'f' => Some((c - b'a' + 10) as u32),
        b'A'..=b'F' => Some((c - b'A' + 10) as u32),
        _ => None,
    }
}

impl<'a> Lexer<'a> {
    pub fn new(src: &'a str, module: bool) -> Self {
        Lexer { src, b: src.as_bytes(), pos: 0, module }
    }

    pub fn error(&self, msg: &str, start: usize, end: usize) -> Error {
        Error { message: String::from(msg), span: Span { start: start as u32, end: end.max(start) as u32 } }
    }

    #[inline]
    fn at(&self, i: usize) -> u8 {
        if i < self.b.len() { self.b[i] } else { 0 }
    }

    /// pos の位置の文字（UTF-8 の先頭バイトであること）
    fn char_at(&self, i: usize) -> (u32, usize) {
        let c = self.src[i..].chars().next().unwrap_or('\0');
        (c as u32, c.len_utf8())
    }

    /// 次のトークンを読む。正規表現とテンプレートの続きは、パーサーが rescan_* で読み直す
    pub fn next(&mut self) -> Result<Token, Error> {
        let mut nl = false;
        // 先頭のハッシュバン
        if self.pos == 0 && self.b.starts_with(b"#!") {
            while self.pos < self.b.len() && !self.is_line_end_at(self.pos) {
                self.pos += 1;
            }
        }
        let at_start = self.pos == 0;
        loop {
            let c = self.at(self.pos);
            match c {
                b' ' | b'\t' | 0x0B | 0x0C => self.pos += 1,
                b'\n' | b'\r' => {
                    nl = true;
                    self.pos += 1;
                }
                b'/' => match self.at(self.pos + 1) {
                    b'/' => self.skip_line(),
                    b'*' => {
                        let start = self.pos;
                        self.pos += 2;
                        loop {
                            if self.pos >= self.b.len() {
                                return Err(self.error("Unterminated comment", start, self.pos));
                            }
                            let c = self.b[self.pos];
                            if c == b'*' && self.at(self.pos + 1) == b'/' {
                                self.pos += 2;
                                break;
                            }
                            if c == b'\n' || c == b'\r' || (c == 0xE2 && self.is_ls_ps(self.pos)) {
                                nl = true;
                            }
                            self.pos += 1;
                        }
                    }
                    _ => break,
                },
                b'<' if !self.module && self.b[self.pos..].starts_with(b"<!--") => self.skip_line(),
                b'-' if !self.module && (nl || at_start) && self.b[self.pos..].starts_with(b"-->") => self.skip_line(),
                0x80.. => {
                    let (ch, len) = self.char_at(self.pos);
                    if ch == 0x2028 || ch == 0x2029 {
                        nl = true;
                        self.pos += len;
                    } else if is_space(ch) {
                        self.pos += len;
                    } else {
                        break;
                    }
                }
                _ => break,
            }
        }
        let start = self.pos;
        let mut tok = Token { t: T::Eof, start: start as u32, end: start as u32, nl, ..Token::EOF };
        if start >= self.b.len() {
            return Ok(tok);
        }
        let c = self.b[start];
        let t = match c {
            b'a'..=b'z' | b'A'..=b'Z' | b'_' | b'$' => {
                self.pos += 1;
                while CLASS[self.at(self.pos) as usize] != 0 {
                    self.pos += 1;
                }
                let c = self.at(self.pos);
                if c >= 0x80 || c == b'\\' {
                    tok.esc = self.scan_ident_rest(start)?;
                    match keyword(&self.b[start..self.pos]).filter(|_| !tok.esc) {
                        Some(k) => k,
                        None => T::Ident,
                    }
                } else if let Some(k) = keyword(&self.b[start..self.pos]) {
                    k
                } else {
                    T::Ident
                }
            }
            b'\\' => {
                tok.esc = self.scan_ident_rest(start)?;
                T::Ident
            }
            b'0'..=b'9' => return self.scan_number(tok),
            b'"' | b'\'' => {
                self.scan_string(c, &mut tok)?;
                T::Str
            }
            b'`' => {
                self.pos += 1;
                return self.scan_template(tok);
            }
            b'#' => {
                self.pos += 1;
                let c = self.at(self.pos);
                let ok = if c < 0x80 {
                    CLASS[c as usize] & 1 != 0 || c == b'\\'
                } else {
                    is_id_start(self.char_at(self.pos).0)
                };
                if !ok {
                    return Err(self.error("Unexpected character '#'", start, start + 1));
                }
                // 識別子と同じ。最初の文字だけ ID_Start でなければならない
                tok.esc = self.scan_ident_rest(start + 1)?;
                T::Private
            }
            b'.' => {
                if self.at(start + 1).is_ascii_digit() {
                    return self.scan_number(tok);
                }
                if self.at(start + 1) == b'.' && self.at(start + 2) == b'.' {
                    self.pos += 3;
                    T::Ellipsis
                } else {
                    self.pos += 1;
                    T::Dot
                }
            }
            0x80.. => {
                let (ch, _) = self.char_at(start);
                if is_id_start(ch) {
                    tok.esc = self.scan_ident_rest(start)?;
                    T::Ident
                } else {
                    return Err(self.error("Unexpected character", start, start + self.char_at(start).1));
                }
            }
            _ => self.punct(c, start)?,
        };
        tok.t = t;
        tok.end = self.pos as u32;
        Ok(tok)
    }

    #[inline]
    fn punct(&mut self, c: u8, start: usize) -> Result<T, Error> {
        let n1 = self.at(start + 1);
        let n2 = self.at(start + 2);
        let (t, len) = match c {
            b'{' => (T::LBrace, 1),
            b'}' => (T::RBrace, 1),
            b'(' => (T::LParen, 1),
            b')' => (T::RParen, 1),
            b'[' => (T::LBracket, 1),
            b']' => (T::RBracket, 1),
            b';' => (T::Semi, 1),
            b',' => (T::Comma, 1),
            b':' => (T::Colon, 1),
            b'@' => (T::At, 1),
            b'~' => (T::Tilde, 1),
            b'<' => match (n1, n2) {
                (b'<', b'=') => (T::ShlEq, 3),
                (b'<', _) => (T::Shl, 2),
                (b'=', _) => (T::LtEq, 2),
                _ => (T::Lt, 1),
            },
            b'>' => match (n1, n2) {
                (b'>', b'>') => {
                    if self.at(start + 3) == b'=' {
                        (T::UShrEq, 4)
                    } else {
                        (T::UShr, 3)
                    }
                }
                (b'>', b'=') => (T::ShrEq, 3),
                (b'>', _) => (T::Shr, 2),
                (b'=', _) => (T::GtEq, 2),
                _ => (T::Gt, 1),
            },
            b'=' => match (n1, n2) {
                (b'=', b'=') => (T::EqEqEq, 3),
                (b'=', _) => (T::EqEq, 2),
                (b'>', _) => (T::Arrow, 2),
                _ => (T::Eq, 1),
            },
            b'!' => match (n1, n2) {
                (b'=', b'=') => (T::NotEqEq, 3),
                (b'=', _) => (T::NotEq, 2),
                _ => (T::Bang, 1),
            },
            b'+' => match n1 {
                b'+' => (T::PlusPlus, 2),
                b'=' => (T::PlusEq, 2),
                _ => (T::Plus, 1),
            },
            b'-' => match n1 {
                b'-' => (T::MinusMinus, 2),
                b'=' => (T::MinusEq, 2),
                _ => (T::Minus, 1),
            },
            b'*' => match (n1, n2) {
                (b'*', b'=') => (T::StarStarEq, 3),
                (b'*', _) => (T::StarStar, 2),
                (b'=', _) => (T::StarEq, 2),
                _ => (T::Star, 1),
            },
            b'/' => match n1 {
                b'=' => (T::SlashEq, 2),
                _ => (T::Slash, 1),
            },
            b'%' => match n1 {
                b'=' => (T::PercentEq, 2),
                _ => (T::Percent, 1),
            },
            b'&' => match (n1, n2) {
                (b'&', b'=') => (T::AmpAmpEq, 3),
                (b'&', _) => (T::AmpAmp, 2),
                (b'=', _) => (T::AmpEq, 2),
                _ => (T::Amp, 1),
            },
            b'|' => match (n1, n2) {
                (b'|', b'=') => (T::PipePipeEq, 3),
                (b'|', _) => (T::PipePipe, 2),
                (b'=', _) => (T::PipeEq, 2),
                _ => (T::Pipe, 1),
            },
            b'^' => match n1 {
                b'=' => (T::CaretEq, 2),
                _ => (T::Caret, 1),
            },
            b'?' => match (n1, n2) {
                (b'?', b'=') => (T::QQEq, 3),
                (b'?', _) => (T::QQ, 2),
                (b'.', d) if !d.is_ascii_digit() => (T::QDot, 2),
                _ => (T::Question, 1),
            },
            _ => {
                return Err(self.error(&format!("Unexpected character '{}'", c as char), start, start + 1));
            }
        };
        self.pos = start + len;
        Ok(t)
    }

    fn is_ls_ps(&self, i: usize) -> bool {
        self.at(i) == 0xE2 && self.at(i + 1) == 0x80 && (self.at(i + 2) == 0xA8 || self.at(i + 2) == 0xA9)
    }

    fn is_line_end_at(&self, i: usize) -> bool {
        let c = self.at(i);
        c == b'\n' || c == b'\r' || (c == 0xE2 && self.is_ls_ps(i))
    }

    /// 行コメントを読み飛ばす（改行は残す）
    fn skip_line(&mut self) {
        while self.pos < self.b.len() && !self.is_line_end_at(self.pos) {
            self.pos += 1;
        }
    }

    /// 識別子の残りを読む。pos は識別子の途中（すでに読んだ分の次）。start は最初の文字の位置。
    /// エスケープがあれば true
    fn scan_ident_rest(&mut self, start: usize) -> Result<bool, Error> {
        let mut esc = false;
        let first = start;
        let mut i = if self.pos > start { self.pos } else { start };
        // `#` の次から呼ばれたときは pos == start（まだ何も読んでいない）
        loop {
            let c = self.at(i);
            if CLASS[c as usize] != 0 {
                i += 1;
            } else if c >= 0x80 {
                let (ch, len) = self.char_at(i);
                let ok = if i == first { is_id_start(ch) } else { is_id_continue(ch) };
                if !ok {
                    break;
                }
                i += len;
            } else if c == b'\\' {
                esc = true;
                if self.at(i + 1) != b'u' {
                    return Err(self.error("Invalid escape in identifier", i, i + 2));
                }
                let (cp, next) = self.scan_unicode_escape(i + 2).ok_or_else(|| self.error("Invalid Unicode escape", i, i + 2))?;
                let ok = if i == first { is_id_start(cp) } else { is_id_continue(cp) };
                if !ok {
                    return Err(self.error("Invalid character in identifier", i, next));
                }
                i = next;
            } else {
                break;
            }
        }
        self.pos = i;
        Ok(esc)
    }

    /// `\u` の次から。`XXXX` または `{X...}`。コードポイントと次の位置
    fn scan_unicode_escape(&self, i: usize) -> Option<(u32, usize)> {
        if self.at(i) == b'{' {
            let mut j = i + 1;
            let mut v: u32 = 0;
            let mut n = 0;
            while let Some(d) = hex_val(self.at(j)) {
                v = v.checked_mul(16)?.checked_add(d)?;
                if v > 0x10FFFF {
                    return None;
                }
                j += 1;
                n += 1;
            }
            if n == 0 || self.at(j) != b'}' {
                return None;
            }
            Some((v, j + 1))
        } else {
            let mut v = 0;
            for k in 0..4 {
                v = v * 16 + hex_val(self.at(i + k))?;
            }
            Some((v, i + 4))
        }
    }

    fn scan_string(&mut self, quote: u8, tok: &mut Token) -> Result<(), Error> {
        let start = self.pos;
        let mut i = start + 1;
        loop {
            let c = self.at(i);
            if c == quote && i < self.b.len() {
                break;
            }
            match c {
                b'\\' => {
                    tok.esc = true;
                    i += 1;
                    let e = self.at(i);
                    match e {
                        b'\r' => {
                            i += 1;
                            if self.at(i) == b'\n' {
                                i += 1;
                            }
                        }
                        b'\n' => i += 1,
                        0xE2 if self.is_ls_ps(i) => i += 3,
                        b'x' => {
                            if hex_val(self.at(i + 1)).is_none() || hex_val(self.at(i + 2)).is_none() {
                                return Err(self.error("Invalid hexadecimal escape sequence", i - 1, i + 1));
                            }
                            i += 3;
                        }
                        b'u' => match self.scan_unicode_escape(i + 1) {
                            Some((_, next)) => i = next,
                            None => return Err(self.error("Invalid Unicode escape sequence", i - 1, i + 1)),
                        },
                        b'0' if !self.at(i + 1).is_ascii_digit() => i += 1,
                        b'0'..=b'7' => {
                            tok.octal = true;
                            let max = if e <= b'3' { 3 } else { 2 };
                            let mut n = 0;
                            while n < max && (b'0'..=b'7').contains(&self.at(i)) {
                                i += 1;
                                n += 1;
                            }
                        }
                        b'8' | b'9' => {
                            tok.octal = true;
                            i += 1;
                        }
                        _ => {
                            if i >= self.b.len() {
                                return Err(self.error("Unterminated string", start, i));
                            }
                            // 通常の 1 文字（UTF-8 の続きのバイトは次の周回で読み飛ばす）
                            i += 1;
                        }
                    }
                }
                b'\n' | b'\r' => return Err(self.error("Unterminated string", start, i)),
                _ => {
                    if i >= self.b.len() {
                        return Err(self.error("Unterminated string", start, i));
                    }
                    i += 1;
                }
            }
        }
        self.pos = i + 1;
        Ok(())
    }

    /// テンプレートの 1 つの部分を読む。pos は `` ` `` か `}` の次
    fn scan_template(&mut self, mut tok: Token) -> Result<Token, Error> {
        let mut i = self.pos;
        loop {
            let c = self.at(i);
            if i >= self.b.len() {
                return Err(self.error("Unterminated template literal", tok.start as usize, i));
            }
            match c {
                b'`' => {
                    tok.t = T::Template;
                    self.pos = i + 1;
                    break;
                }
                b'$' if self.at(i + 1) == b'{' => {
                    tok.t = T::TemplateHead;
                    self.pos = i + 2;
                    break;
                }
                b'\r' => {
                    tok.esc = true;
                    i += 1;
                }
                b'\\' => {
                    tok.esc = true;
                    i += 1;
                    let e = self.at(i);
                    match e {
                        b'\r' => {
                            i += 1;
                            if self.at(i) == b'\n' {
                                i += 1;
                            }
                        }
                        b'x' => {
                            if hex_val(self.at(i + 1)).is_none() || hex_val(self.at(i + 2)).is_none() {
                                tok.octal = true;
                            }
                            i += 1;
                        }
                        b'u' => match self.scan_unicode_escape(i + 1) {
                            Some((_, next)) => i = next,
                            None => {
                                tok.octal = true;
                                i += 1;
                            }
                        },
                        b'0' if !self.at(i + 1).is_ascii_digit() => i += 1,
                        b'0'..=b'9' => {
                            tok.octal = true;
                            i += 1;
                        }
                        _ => {
                            if i < self.b.len() {
                                i += 1;
                            }
                        }
                    }
                }
                _ => i += 1,
            }
        }
        tok.end = self.pos as u32;
        Ok(tok)
    }

    /// `}` を読んだあと、テンプレートの続きとして読み直す
    pub fn rescan_template(&mut self, tok: &mut Token) -> Result<(), Error> {
        self.pos = tok.start as usize + 1;
        let t = Token { t: T::Eof, start: tok.start, end: tok.start, nl: tok.nl, ..Token::EOF };
        *tok = self.scan_template(t)?;
        Ok(())
    }

    /// `/` か `/=` を読んだあと、正規表現として読み直す
    pub fn rescan_regex(&mut self, tok: &mut Token) -> Result<(), Error> {
        let start = tok.start as usize;
        let mut i = start + 1;
        let mut in_class = false;
        loop {
            if i >= self.b.len() || self.is_line_end_at(i) {
                return Err(self.error("Unterminated regular expression", start, i));
            }
            match self.b[i] {
                b'\\' => {
                    i += 1;
                    if i >= self.b.len() || self.is_line_end_at(i) {
                        return Err(self.error("Unterminated regular expression", start, i));
                    }
                }
                b'[' => in_class = true,
                b']' => in_class = false,
                b'/' if !in_class => break,
                _ => {}
            }
            i += 1;
        }
        tok.aux = i as u32;
        i += 1;
        // フラグ
        loop {
            let c = self.at(i);
            if c < 0x80 {
                if CLASS[c as usize] != 0 {
                    i += 1;
                } else if c == b'\\' {
                    return Err(self.error("Invalid regular expression flags", start, i));
                } else {
                    break;
                }
            } else {
                let (ch, len) = self.char_at(i);
                if is_id_continue(ch) {
                    i += len;
                } else {
                    break;
                }
            }
        }
        tok.t = T::Regex;
        tok.end = i as u32;
        self.pos = i;
        Ok(())
    }

    fn scan_number(&mut self, mut tok: Token) -> Result<Token, Error> {
        let start = self.pos;
        let c = self.b[start];
        let mut is_big = false;
        if c == b'0' && matches!(self.at(start + 1), b'x' | b'X' | b'o' | b'O' | b'b' | b'B') {
            let radix: u32 = match self.at(start + 1) | 0x20 {
                b'x' => 16,
                b'o' => 8,
                _ => 2,
            };
            self.pos = start + 2;
            let digits_start = self.pos;
            self.scan_digits(radix)?;
            if self.pos == digits_start {
                return Err(self.error("Missing digits after the radix prefix", start, self.pos));
            }
            if self.at(self.pos) == b'n' {
                is_big = true;
                self.pos += 1;
            } else {
                tok.num = parse_radix(&self.src[digits_start..self.pos], radix);
            }
        } else if c == b'0' && self.at(start + 1).is_ascii_digit() {
            // 古い形式（0 から始まる）。8 進、または 8 と 9 を含む 10 進
            tok.octal = true;
            let mut i = start + 1;
            let mut octal = true;
            while self.at(i).is_ascii_digit() {
                if self.at(i) >= b'8' {
                    octal = false;
                }
                i += 1;
            }
            if self.at(i) == b'_' {
                return Err(self.error("Numeric separators are not allowed here", i, i + 1));
            }
            if octal {
                self.pos = i;
                tok.num = parse_radix(&self.src[start + 1..i], 8);
            } else {
                self.pos = i;
                self.scan_fraction_exp()?;
                tok.num = self.src[start..self.pos].parse::<f64>().unwrap_or(f64::NAN);
            }
            if self.at(self.pos) == b'n' {
                return Err(self.error("Invalid BigInt literal", start, self.pos + 1));
            }
        } else {
            // 10 進
            let mut has_sep = false;
            let mut simple = true;
            if c != b'.' {
                if c == b'0' && self.at(start + 1) == b'_' {
                    return Err(self.error("Numeric separators are not allowed here", start + 1, start + 2));
                }
                has_sep = self.scan_digits(10)?;
            }
            let int_end = self.pos;
            if c == b'.' || self.at(self.pos) == b'.' || matches!(self.at(self.pos), b'e' | b'E') {
                simple = false;
                has_sep |= self.scan_fraction_exp()?;
            }
            if simple && self.at(self.pos) == b'n' {
                is_big = true;
                self.pos += 1;
            } else if simple && !has_sep && int_end - start <= 15 {
                let mut v: u64 = 0;
                for &d in &self.b[start..int_end] {
                    v = v * 10 + (d - b'0') as u64;
                }
                tok.num = v as f64;
            } else {
                let s = &self.src[start..self.pos];
                tok.num = if has_sep {
                    let t: String = s.chars().filter(|&c| c != '_').collect();
                    t.parse::<f64>().unwrap_or(f64::NAN)
                } else {
                    s.parse::<f64>().unwrap_or(f64::NAN)
                };
            }
        }
        // 数値の直後に識別子や数字が続いてはいけない
        let c = self.at(self.pos);
        if CLASS[c as usize] != 0 || c == b'\\' || (c >= 0x80 && is_id_start(self.char_at(self.pos).0)) {
            return Err(self.error("Identifier directly after number", start, self.pos + 1));
        }
        tok.t = if is_big { T::BigInt } else { T::Num };
        tok.end = self.pos as u32;
        Ok(tok)
    }

    /// radix の数字の並び（`_` 区切りつき）を読む。区切りがあれば true
    fn scan_digits(&mut self, radix: u32) -> Result<bool, Error> {
        let mut sep = false;
        let mut prev_digit = false;
        loop {
            let c = self.at(self.pos);
            let is_digit = match radix {
                16 => c.is_ascii_hexdigit(),
                10 => c.is_ascii_digit(),
                8 => (b'0'..=b'7').contains(&c),
                _ => c == b'0' || c == b'1',
            };
            if is_digit {
                prev_digit = true;
                self.pos += 1;
            } else if c == b'_' {
                let n = self.at(self.pos + 1);
                let next_digit = match radix {
                    16 => n.is_ascii_hexdigit(),
                    10 => n.is_ascii_digit(),
                    8 => (b'0'..=b'7').contains(&n),
                    _ => n == b'0' || n == b'1',
                };
                if !prev_digit || !next_digit {
                    return Err(self.error("Numeric separators are not allowed here", self.pos, self.pos + 1));
                }
                sep = true;
                prev_digit = false;
                self.pos += 1;
            } else {
                break;
            }
        }
        Ok(sep)
    }

    /// 小数部と指数部（あれば）を読む。pos は整数部の終わり。区切りがあれば true
    fn scan_fraction_exp(&mut self) -> Result<bool, Error> {
        let mut sep = false;
        if self.at(self.pos) == b'.' {
            self.pos += 1;
            if self.at(self.pos) == b'_' {
                return Err(self.error("Numeric separators are not allowed here", self.pos, self.pos + 1));
            }
            sep |= self.scan_digits(10)?;
        }
        if matches!(self.at(self.pos), b'e' | b'E') {
            self.pos += 1;
            if matches!(self.at(self.pos), b'+' | b'-') {
                self.pos += 1;
            }
            let s = self.pos;
            sep |= self.scan_digits(10)?;
            if self.pos == s {
                return Err(self.error("Invalid exponent", s, s + 1));
            }
        }
        Ok(sep)
    }
}

/// 2・8・16 進の数字列（`_` を含んでよい）を数値にする
fn parse_radix(s: &str, radix: u32) -> f64 {
    let mut v: u128 = 0;
    let mut f: f64 = 0.0;
    let mut wide = false;
    for c in s.bytes() {
        if c == b'_' {
            continue;
        }
        let d = hex_val(c).unwrap_or(0) as u128;
        if !wide {
            match v.checked_mul(radix as u128).and_then(|x| x.checked_add(d)) {
                Some(n) => v = n,
                None => {
                    wide = true;
                    f = v as f64 * radix as f64 + d as f64;
                }
            }
        } else {
            f = f * radix as f64 + d as f64;
        }
    }
    if wide { f } else { v as f64 }
}

/// BigInt リテラル（末尾の `n` を除いたもの。0x などの接頭辞と `_` を含んでよい）を 10 進の数字列にする
pub fn bigint_decimal(s: &str) -> Cow<'_, str> {
    let b = s.as_bytes();
    let (radix, digits) = if b.len() > 2 && b[0] == b'0' {
        match b[1] | 0x20 {
            b'x' => (16, &s[2..]),
            b'o' => (8, &s[2..]),
            b'b' => (2, &s[2..]),
            _ => (10, s),
        }
    } else {
        (10, s)
    };
    if radix == 10 && !digits.contains('_') {
        return Cow::Borrowed(digits);
    }
    // 10^9 を底とする配列（下位が先）に掛けて足す
    let mut limbs: Vec<u32> = Vec::new();
    for c in digits.bytes() {
        if c == b'_' {
            continue;
        }
        let mut carry = hex_val(c).unwrap_or(0) as u64;
        for l in limbs.iter_mut() {
            let v = *l as u64 * radix as u64 + carry;
            *l = (v % 1_000_000_000) as u32;
            carry = v / 1_000_000_000;
        }
        while carry > 0 {
            limbs.push((carry % 1_000_000_000) as u32);
            carry /= 1_000_000_000;
        }
    }
    let mut out = String::new();
    match limbs.last() {
        None => out.push('0'),
        Some(top) => {
            out.push_str(&format!("{}", top));
            for l in limbs.iter().rev().skip(1) {
                out.push_str(&format!("{:09}", l));
            }
        }
    }
    Cow::Owned(out)
}

/// 識別子のエスケープ（`\uXXXX`、`\u{X}`）を解く
pub fn cook_ident(s: &str) -> String {
    let b = s.as_bytes();
    let mut out = String::with_capacity(s.len());
    let mut i = 0;
    while i < b.len() {
        if b[i] == b'\\' {
            i += 2; // `\u`
            let (v, n) = if b[i] == b'{' {
                let mut j = i + 1;
                let mut v = 0;
                while b[j] != b'}' {
                    v = v * 16 + hex_val(b[j]).unwrap_or(0);
                    j += 1;
                }
                (v, j + 1)
            } else {
                let mut v = 0;
                for k in 0..4 {
                    v = v * 16 + hex_val(b[i + k]).unwrap_or(0);
                }
                (v, i + 4)
            };
            out.push(char::from_u32(v).unwrap_or('\u{FFFD}'));
            i = n;
        } else {
            let ch = s[i..].chars().next().unwrap_or('\0');
            out.push(ch);
            i += ch.len_utf8();
        }
    }
    out
}

/// 文字列・テンプレートの中身（引用符を除いたもの）の値を取り出す。
/// テンプレートでは改行を \n にそろえ、不正なエスケープなら None
pub fn cook(raw: &str, template: bool) -> Option<Str<'_>> {
    let b = raw.as_bytes();
    if !b.iter().any(|&c| c == b'\\' || (template && c == b'\r')) {
        return Some(Str::Utf8(Cow::Borrowed(raw)));
    }
    let mut out: Vec<u16> = Vec::with_capacity(raw.len());
    let mut i = 0;
    while i < b.len() {
        let c = b[i];
        if c == b'\\' {
            i += 1;
            let e = *b.get(i)?;
            i += 1;
            match e {
                b'n' => out.push(10),
                b't' => out.push(9),
                b'r' => out.push(13),
                b'b' => out.push(8),
                b'f' => out.push(12),
                b'v' => out.push(11),
                b'\r' => {
                    if b.get(i) == Some(&b'\n') {
                        i += 1;
                    }
                }
                b'\n' => {}
                0xE2 if b.get(i) == Some(&0x80) && matches!(b.get(i + 1), Some(0xA8) | Some(0xA9)) => i += 2,
                b'x' => {
                    let v = hex_val(*b.get(i)?)? * 16 + hex_val(*b.get(i + 1)?)?;
                    out.push(v as u16);
                    i += 2;
                }
                b'u' => {
                    let v;
                    if b.get(i) == Some(&b'{') {
                        let mut j = i + 1;
                        let mut x: u32 = 0;
                        while let Some(d) = b.get(j).and_then(|&c| hex_val(c)) {
                            x = x.checked_mul(16)?.checked_add(d)?;
                            j += 1;
                        }
                        if b.get(j) != Some(&b'}') || x > 0x10FFFF {
                            return None;
                        }
                        v = x;
                        i = j + 1;
                    } else {
                        let mut x = 0;
                        for k in 0..4 {
                            x = x * 16 + hex_val(*b.get(i + k)?)?;
                        }
                        v = x;
                        i += 4;
                    }
                    push_cp(&mut out, v);
                }
                b'0'..=b'7' => {
                    if template {
                        if e == b'0' && !b.get(i).is_some_and(|c| c.is_ascii_digit()) {
                            out.push(0);
                        } else {
                            return None;
                        }
                    } else {
                        let max = if e <= b'3' { 2 } else { 1 };
                        let mut v = (e - b'0') as u16;
                        let mut n = 0;
                        while n < max && b.get(i).is_some_and(|c| (b'0'..=b'7').contains(c)) {
                            v = v * 8 + (b[i] - b'0') as u16;
                            i += 1;
                            n += 1;
                        }
                        out.push(v);
                    }
                }
                b'8' | b'9' => {
                    if template {
                        return None;
                    }
                    out.push(e as u16);
                }
                _ => {
                    // その文字そのもの（UTF-8 の先頭バイトなら 1 文字ぶん）
                    i -= 1;
                    let ch = raw[i..].chars().next()?;
                    i += ch.len_utf8();
                    push_cp(&mut out, ch as u32);
                }
            }
        } else if c == b'\r' && template {
            out.push(10);
            i += 1;
            if b.get(i) == Some(&b'\n') {
                i += 1;
            }
        } else if c < 0x80 {
            out.push(c as u16);
            i += 1;
        } else {
            let ch = raw[i..].chars().next()?;
            push_cp(&mut out, ch as u32);
            i += ch.len_utf8();
        }
    }
    match String::from_utf16(&out) {
        Ok(s) => Some(Str::Utf8(Cow::Owned(s))),
        Err(_) => Some(Str::Utf16(out)),
    }
}

fn push_cp(out: &mut Vec<u16>, v: u32) {
    if v >= 0x10000 {
        let v = v - 0x10000;
        out.push(0xD800 + (v >> 10) as u16);
        out.push(0xDC00 + (v & 0x3FF) as u16);
    } else {
        out.push(v as u16);
    }
}

/// テンプレートの生の文字列（改行を \n にそろえる）
pub fn raw_template(raw: &str) -> Cow<'_, str> {
    if !raw.contains('\r') {
        return Cow::Borrowed(raw);
    }
    let mut out = String::with_capacity(raw.len());
    let mut it = raw.chars().peekable();
    while let Some(c) = it.next() {
        if c == '\r' {
            if it.peek() == Some(&'\n') {
                it.next();
            }
            out.push('\n');
        } else {
            out.push(c);
        }
    }
    Cow::Owned(out)
}
