//! パターン (UTF-16) -> AST。ECMAScript 2024 + Annex B。

use crate::charset::CharSet;
use crate::unicode;
use crate::{Error, Flags};
use alloc::boxed::Box;
use alloc::string::String;
use alloc::vec::Vec;

type R<T> = Result<T, Error>;

fn err<T>(m: &'static str) -> R<T> {
    Err(Error(m))
}

pub const INF: u32 = u32::MAX;
const MAX_DEPTH: usize = 400;

#[derive(Debug)]
pub enum Node {
    Empty,
    Char(u32),
    /// dotAll か
    Any(bool),
    Class(CharSet),
    Seq(Vec<Node>),
    Alt(Vec<Node>),
    Group(usize, Box<Node>),
    Repeat { node: Box<Node>, min: u32, max: u32, greedy: bool, lo: usize, hi: usize },
    BackRef(usize, bool),
    /// 同名の捕獲グループが複数ある名前つき参照
    BackRefMulti(Vec<usize>, bool),
    Look { behind: bool, neg: bool, node: Box<Node> },
    /// multiline か
    Bol(bool),
    Eol(bool),
    /// (否定か, u と i で ſ K を単語文字に含めるか)
    WordB(bool, bool),
}

pub struct Parsed {
    pub node: Node,
    pub ncaps: usize,
    pub names: Vec<(Vec<u16>, usize)>,
}

enum Esc {
    Char(u32),
    Class(CharSet),
    BackRef(usize),
    BackRefMulti(Vec<usize>),
    /// 文字列を含むプロパティ (v フラグ)
    Strs(Vec<Vec<u32>>),
}

#[derive(Default)]
struct VSet {
    cs: CharSet,
    strs: Vec<Vec<u32>>,
    /// 静的に文字列を含みうるか (MayContainStrings)
    may: bool,
}

enum Operand {
    Ch(u32),
    Set(VSet),
}

struct Parser<'a> {
    src: &'a [u16],
    pos: usize,
    unicode: bool,
    vmode: bool,
    icase: bool,
    multiline: bool,
    dotall: bool,
    /// 現在の選択肢の中で定義済みの名前
    defs: Vec<Vec<u16>>,
    total_groups: usize,
    names: Vec<(Vec<u16>, usize)>,
    has_named: bool,
    group_count: usize,
    depth: usize,
}

pub fn parse(src: &[u16], f: &Flags) -> R<Parsed> {
    let mut p = Parser {
        src,
        pos: 0,
        unicode: f.unicode || f.unicode_sets,
        vmode: f.unicode_sets,
        icase: f.ignore_case,
        multiline: f.multiline,
        dotall: f.dot_all,
        defs: Vec::new(),
        total_groups: 0,
        names: Vec::new(),
        has_named: false,
        group_count: 1,
        depth: 0,
    };
    p.scan()?;
    p.pos = 0;
    let node = p.parse_disjunction()?;
    if p.pos < src.len() {
        return err("Unmatched ')'");
    }
    Ok(Parsed { node, ncaps: p.group_count, names: p.names })
}

fn is_syntax(c: u32) -> bool {
    matches!(char::from_u32(c), Some('^' | '$' | '\\' | '.' | '*' | '+' | '?' | '(' | ')' | '[' | ']' | '{' | '}' | '|'))
}

fn hexval(u: u16) -> Option<u32> {
    match u {
        0x30..=0x39 => Some((u - 0x30) as u32),
        0x41..=0x46 => Some((u - 0x41 + 10) as u32),
        0x61..=0x66 => Some((u - 0x61 + 10) as u32),
        _ => None,
    }
}

impl<'a> Parser<'a> {
    fn at(&self, i: usize) -> Option<u16> {
        self.src.get(self.pos + i).copied()
    }

    fn peek_unit(&self) -> Option<u32> {
        self.at(0).map(|u| u as u32)
    }

    fn peek_is(&self, c: char) -> bool {
        self.at(0) == Some(c as u16)
    }

    fn looking_at(&self, s: &str) -> bool {
        s.bytes().enumerate().all(|(i, b)| self.at(i) == Some(b as u16))
    }

    fn eat(&mut self, c: char) -> bool {
        if self.peek_is(c) {
            self.pos += 1;
            true
        } else {
            false
        }
    }

    fn peek_cp(&self, uni: bool) -> Option<(u32, usize)> {
        let u = self.at(0)? as u32;
        if uni && (0xD800..0xDC00).contains(&u) {
            if let Some(l) = self.at(1) {
                if (0xDC00..0xE000).contains(&(l as u32)) {
                    return Some((0x10000 + ((u - 0xD800) << 10) + (l as u32 - 0xDC00), 2));
                }
            }
        }
        Some((u, 1))
    }

    /// u/v モードならサロゲートペアを 1 文字として読む
    fn bump(&mut self) -> Option<u32> {
        let (c, n) = self.peek_cp(self.unicode)?;
        self.pos += n;
        Some(c)
    }

    // ---- 事前走査: 捕獲グループ数と名前 ----
    fn scan(&mut self) -> R<()> {
        while self.pos < self.src.len() {
            let u = self.src[self.pos];
            self.pos += 1;
            match u {
                0x5C => self.pos += 1,
                0x5B => {
                    let mut depth = 1;
                    while self.pos < self.src.len() {
                        let c = self.src[self.pos];
                        self.pos += 1;
                        if c == 0x5C {
                            self.pos += 1;
                        } else if c == 0x5B && self.vmode {
                            depth += 1;
                        } else if c == 0x5D {
                            depth -= 1;
                            if depth == 0 {
                                break;
                            }
                        }
                    }
                }
                0x28 => {
                    if self.peek_is('?') {
                        if self.at(1) == Some(0x3C) && self.at(2) != Some(0x3D) && self.at(2) != Some(0x21) {
                            self.pos += 2;
                            let name = self.group_name()?;
                            self.total_groups += 1;
                            self.has_named = true;
                            let idx = self.total_groups;
                            self.names.push((name, idx));
                        }
                    } else {
                        self.total_groups += 1;
                    }
                }
                _ => {}
            }
        }
        Ok(())
    }

    /// `(?<` / `\k<` の直後から `>` まで
    fn group_name(&mut self) -> R<Vec<u16>> {
        let mut out: Vec<u16> = Vec::new();
        let mut first = true;
        loop {
            let Some((mut c, n)) = self.peek_cp(true) else {
                return err("Invalid capture group name");
            };
            self.pos += n;
            if c == '>' as u32 {
                break;
            }
            if c == '\\' as u32 {
                if !self.eat('u') {
                    return err("Invalid capture group name");
                }
                c = self.unicode_escape(true)?.ok_or(Error("Invalid Unicode escape"))?;
            }
            let ok = if first { unicode::is_id_start(c) } else { unicode::is_id_continue(c) };
            if !ok {
                return err("Invalid capture group name");
            }
            first = false;
            push_utf16(&mut out, c);
        }
        if first {
            return err("Invalid capture group name");
        }
        Ok(out)
    }

    // ---- ノード生成 (i フラグの扱いはここで済ませる) ----
    fn mk_char(&self, c: u32) -> Node {
        if self.icase && !(c < 128 && !(c as u8).is_ascii_alphabetic()) {
            let o = unicode::orbit(c, self.unicode);
            if o.len() > 1 {
                let mut s = CharSet::new();
                for x in o {
                    s.push(x, x);
                }
                s.normalize();
                return Node::Class(s);
            }
        }
        Node::Char(c)
    }

    /// 閉包済みでない集合から Node を作る (v モードでは葉で閉包済み)
    fn mk_class(&self, mut s: CharSet, negate: bool) -> Node {
        if self.icase && !self.vmode {
            unicode::close_case(&mut s, self.unicode);
        }
        if negate {
            s = s.invert();
        }
        if s.r.len() == 1 && s.r[0].0 == s.r[0].1 {
            return Node::Char(s.r[0].0);
        }
        Node::Class(s)
    }

    fn leaf_char(&self, c: u32) -> CharSet {
        let mut s = CharSet::single(c);
        if self.vmode && self.icase {
            unicode::close_case(&mut s, true);
        }
        s
    }

    fn escape_set(&self, mut base: CharSet, neg: bool) -> CharSet {
        if self.vmode && self.icase {
            unicode::close_case(&mut base, true);
        }
        if neg { base.invert() } else { base }
    }

    // ---- 本体 ----
    fn parse_disjunction(&mut self) -> R<Node> {
        self.depth += 1;
        if self.depth > MAX_DEPTH {
            return err("Regular expression too large");
        }
        let mut alts = Vec::new();
        // 選択肢どうしでは同名を許す (同時に捕獲されないため)
        let outer = core::mem::take(&mut self.defs);
        let mut union: Vec<Vec<u16>> = Vec::new();
        loop {
            self.defs = Vec::new();
            alts.push(self.parse_alternative()?);
            for n in core::mem::take(&mut self.defs) {
                if !union.contains(&n) {
                    union.push(n);
                }
            }
            if !self.eat('|') {
                break;
            }
        }
        self.defs = outer;
        for n in union {
            if self.defs.contains(&n) {
                return err("Duplicate capture group name");
            }
            self.defs.push(n);
        }
        self.depth -= 1;
        Ok(if alts.len() == 1 { alts.pop().unwrap() } else { Node::Alt(alts) })
    }

    fn parse_alternative(&mut self) -> R<Node> {
        let mut items = Vec::new();
        while let Some(u) = self.at(0) {
            if u == '|' as u16 || u == ')' as u16 {
                break;
            }
            items.push(self.parse_term()?);
        }
        Ok(match items.len() {
            0 => Node::Empty,
            1 => items.pop().unwrap(),
            _ => Node::Seq(items),
        })
    }

    fn parse_term(&mut self) -> R<Node> {
        let u = self.at(0).unwrap();
        let lo = self.group_count;
        let (atom, quantifiable) = match u {
            0x5E => {
                self.pos += 1;
                return Ok(Node::Bol(self.multiline));
            }
            0x24 => {
                self.pos += 1;
                return Ok(Node::Eol(self.multiline));
            }
            0x28 => self.parse_group()?,
            0x5C => {
                if self.at(1) == Some('b' as u16) || self.at(1) == Some('B' as u16) {
                    let neg = self.at(1) == Some('B' as u16);
                    self.pos += 2;
                    return Ok(Node::WordB(neg, self.unicode && self.icase));
                }
                self.pos += 1;
                let n = match self.parse_escape(false)? {
                    Esc::Char(c) => self.mk_char(c),
                    Esc::Class(s) => self.mk_class(s, false),
                    Esc::BackRef(n) => Node::BackRef(n, self.icase),
                    Esc::BackRefMulti(v) => Node::BackRefMulti(v, self.icase),
                    Esc::Strs(v) => self.vset_node(self.strs_vset(v)),
                };
                (n, true)
            }
            0x2E => {
                self.pos += 1;
                (Node::Any(self.dotall), true)
            }
            0x5B => {
                self.pos += 1;
                (self.parse_class()?, true)
            }
            0x2A | 0x2B | 0x3F => return err("Nothing to repeat"),
            0x7B => {
                if self.unicode || self.try_braces().is_some() {
                    return err("Nothing to repeat");
                }
                self.pos += 1;
                (self.mk_char('{' as u32), true)
            }
            0x7D | 0x5D => {
                if self.unicode {
                    return err("Lone quantifier brackets");
                }
                self.pos += 1;
                (self.mk_char(u as u32), true)
            }
            _ => {
                let c = self.bump().unwrap();
                (self.mk_char(c), true)
            }
        };
        if !quantifiable {
            return Ok(atom);
        }
        let hi = self.group_count;
        self.parse_quantifier(atom, lo, hi)
    }

    /// `{n}` `{n,}` `{n,m}` を試す。成功時は位置を進める。失敗時は位置を戻して None
    fn try_braces(&mut self) -> Option<(u32, u32)> {
        let save = self.pos;
        if !self.eat('{') {
            return None;
        }
        let min = self.digits();
        let r = (|| {
            let min = min?;
            if self.eat('}') {
                return Some((min, min));
            }
            if !self.eat(',') {
                return None;
            }
            if self.eat('}') {
                return Some((min, INF));
            }
            let max = self.digits()?;
            if self.eat('}') { Some((min, max)) } else { None }
        })();
        if r.is_none() {
            self.pos = save;
        }
        r
    }

    fn digits(&mut self) -> Option<u32> {
        let mut v: u32 = 0;
        let mut any = false;
        while let Some(u) = self.at(0) {
            if !(0x30..=0x39).contains(&u) {
                break;
            }
            v = v.saturating_mul(10).saturating_add((u - 0x30) as u32).min(0x7FFF_FFFF);
            any = true;
            self.pos += 1;
        }
        if any { Some(v) } else { None }
    }

    fn parse_quantifier(&mut self, atom: Node, lo: usize, hi: usize) -> R<Node> {
        let (min, max) = match self.at(0) {
            Some(0x2A) => {
                self.pos += 1;
                (0, INF)
            }
            Some(0x2B) => {
                self.pos += 1;
                (1, INF)
            }
            Some(0x3F) => {
                self.pos += 1;
                (0, 1)
            }
            Some(0x7B) => match self.try_braces() {
                Some(q) => {
                    if q.0 > q.1 {
                        return err("numbers out of order in {} quantifier");
                    }
                    q
                }
                None => {
                    if self.unicode {
                        return err("Incomplete quantifier");
                    }
                    return Ok(atom);
                }
            },
            _ => return Ok(atom),
        };
        let greedy = !self.eat('?');
        Ok(Node::Repeat { node: Box::new(atom), min, max, greedy, lo, hi })
    }

    /// `(` から。戻り値の bool は量指定子を付けられるか
    fn parse_group(&mut self) -> R<(Node, bool)> {
        self.pos += 1;
        if self.eat('?') {
            let c = self.at(0);
            if self.eat(':') {
                let n = self.parse_disjunction()?;
                self.close()?;
                return Ok((n, true));
            }
            if c == Some('=' as u16) || c == Some('!' as u16) {
                self.pos += 1;
                let n = self.parse_disjunction()?;
                self.close()?;
                let node = Node::Look { behind: false, neg: c == Some('!' as u16), node: Box::new(n) };
                return Ok((node, !self.unicode));
            }
            if matches!(c, Some(0x69 | 0x6D | 0x73 | 0x2D)) {
                return self.modifiers();
            }
            if c == Some('<' as u16) {
                let d = self.at(1);
                if d == Some('=' as u16) || d == Some('!' as u16) {
                    self.pos += 2;
                    let n = self.parse_disjunction()?;
                    self.close()?;
                    let node = Node::Look { behind: true, neg: d == Some('!' as u16), node: Box::new(n) };
                    return Ok((node, false));
                }
                self.pos += 1;
                let name = self.group_name()?;
                if self.defs.contains(&name) {
                    return err("Duplicate capture group name");
                }
                self.defs.push(name);
                return self.capture();
            }
            return err("Invalid group");
        }
        self.capture()
    }

    /// `(?` の直後 (`i` `m` `s` `-` のいずれか) から。`(?ims-ims:` を読む
    fn modifiers(&mut self) -> R<(Node, bool)> {
        let mut add = 0u8;
        let mut rem = 0u8;
        let mut neg = false;
        loop {
            let Some(u) = self.at(0) else {
                return err("Invalid group");
            };
            self.pos += 1;
            let bit = match u {
                0x69 => 1,
                0x6D => 2,
                0x73 => 4,
                0x2D if !neg => {
                    neg = true;
                    continue;
                }
                0x3A => break,
                _ => return err("Invalid group"),
            };
            let m = if neg { &mut rem } else { &mut add };
            if *m & bit != 0 {
                return err("Repeated flag in modifiers");
            }
            *m |= bit;
        }
        if add & rem != 0 || (neg && add == 0 && rem == 0) {
            return err("Invalid modifiers");
        }
        let saved = (self.icase, self.multiline, self.dotall);
        self.icase = (self.icase || add & 1 != 0) && rem & 1 == 0;
        self.multiline = (self.multiline || add & 2 != 0) && rem & 2 == 0;
        self.dotall = (self.dotall || add & 4 != 0) && rem & 4 == 0;
        let n = self.parse_disjunction();
        (self.icase, self.multiline, self.dotall) = saved;
        let n = n?;
        self.close()?;
        Ok((n, true))
    }

    fn capture(&mut self) -> R<(Node, bool)> {
        let idx = self.group_count;
        self.group_count += 1;
        let n = self.parse_disjunction()?;
        self.close()?;
        Ok((Node::Group(idx, Box::new(n)), true))
    }

    fn close(&mut self) -> R<()> {
        if self.eat(')') { Ok(()) } else { err("Unterminated group") }
    }

    // ---- エスケープ (`\` は消費済み) ----
    fn parse_escape(&mut self, in_class: bool) -> R<Esc> {
        let Some(c) = self.bump() else {
            return err("\\ at end of pattern");
        };
        let ch = char::from_u32(c).unwrap_or('\u{FFFD}');
        match ch {
            'd' | 'D' => Ok(Esc::Class(self.escape_set(digit_set(), ch == 'D'))),
            's' | 'S' => Ok(Esc::Class(self.escape_set(space_set(), ch == 'S'))),
            'w' | 'W' => Ok(Esc::Class(self.escape_set(word_set(self.unicode && self.icase), ch == 'W'))),
            'p' | 'P' if self.unicode => {
                if self.vmode {
                    if let Some(v) = self.property_strings(ch == 'P')? {
                        return Ok(Esc::Strs(v));
                    }
                }
                let s = self.property()?;
                Ok(Esc::Class(self.escape_set(s, ch == 'P')))
            }
            'b' if in_class => Ok(Esc::Char(8)),
            'B' if in_class => {
                if self.unicode { err("Invalid escape") } else { Ok(Esc::Char('B' as u32)) }
            }
            'f' => Ok(Esc::Char(12)),
            'n' => Ok(Esc::Char(10)),
            'r' => Ok(Esc::Char(13)),
            't' => Ok(Esc::Char(9)),
            'v' => Ok(Esc::Char(11)),
            '0'..='9' => self.digit_escape(ch, in_class),
            'c' => {
                if let Some(l) = self.peek_unit() {
                    let b = l as u8;
                    if l < 128 && b.is_ascii_alphabetic() {
                        self.pos += 1;
                        return Ok(Esc::Char(l % 32));
                    }
                    if in_class && !self.unicode && l < 128 && (b.is_ascii_digit() || b == b'_') {
                        self.pos += 1;
                        return Ok(Esc::Char(l % 32));
                    }
                }
                if self.unicode {
                    return err("Invalid unicode escape");
                }
                // 仕様外 (Annex B): `\` 自体が文字で、c は次の文字として読み直す
                self.pos -= 1;
                Ok(Esc::Char('\\' as u32))
            }
            'x' => {
                if let (Some(a), Some(b)) = (self.at(0).and_then(hexval), self.at(1).and_then(hexval)) {
                    self.pos += 2;
                    return Ok(Esc::Char(a * 16 + b));
                }
                if self.unicode { err("Invalid escape") } else { Ok(Esc::Char('x' as u32)) }
            }
            'u' => match self.unicode_escape(self.unicode)? {
                Some(c) => Ok(Esc::Char(c)),
                None => Ok(Esc::Char('u' as u32)),
            },
            'k' => {
                if !(self.unicode || self.has_named) {
                    return Ok(Esc::Char('k' as u32));
                }
                if in_class || !self.eat('<') {
                    return err("Invalid named reference");
                }
                let name = self.group_name()?;
                let mut it = self.names.iter().filter(|n| n.0 == name).map(|n| n.1);
                match (it.next(), it.next()) {
                    (None, _) => err("Invalid named capture referenced"),
                    (Some(a), None) => Ok(Esc::BackRef(a)),
                    _ => Ok(Esc::BackRefMulti(self.names.iter().filter(|n| n.0 == name).map(|n| n.1).collect())),
                }
            }
            '-' if in_class && self.unicode => Ok(Esc::Char(c)),
            _ => {
                if self.unicode {
                    if is_syntax(c) || c == '/' as u32 {
                        Ok(Esc::Char(c))
                    } else if self.vmode && in_class && "&-!#%,:;<=>@`~".contains(ch) {
                        Ok(Esc::Char(c))
                    } else {
                        err("Invalid escape")
                    }
                } else {
                    Ok(Esc::Char(c))
                }
            }
        }
    }

    fn digit_escape(&mut self, first: char, in_class: bool) -> R<Esc> {
        let d = first as u32 - '0' as u32;
        if first == '0' && !self.peek_unit().is_some_and(|u| (0x30..=0x39).contains(&u)) {
            return Ok(Esc::Char(0));
        }
        if self.unicode {
            if in_class || first == '0' {
                return err("Invalid class escape");
            }
            self.pos -= 1;
            let n = self.digits().unwrap() as usize;
            if n <= self.total_groups {
                return Ok(Esc::BackRef(n));
            }
            return err("Invalid escape");
        }
        if first != '0' && !in_class {
            let save = self.pos;
            self.pos -= 1;
            let n = self.digits().unwrap() as usize;
            if n <= self.total_groups {
                return Ok(Esc::BackRef(n));
            }
            self.pos = save;
        }
        // 古い 8 進エスケープ
        if d >= 8 {
            return Ok(Esc::Char(first as u32));
        }
        let mut v = d;
        if let Some(a) = self.peek_unit().filter(|u| (0x30..=0x37).contains(u)) {
            v = v * 8 + (a - 0x30);
            self.pos += 1;
            if d <= 3 {
                if let Some(b) = self.peek_unit().filter(|u| (0x30..=0x37).contains(u)) {
                    v = v * 8 + (b - 0x30);
                    self.pos += 1;
                }
            }
        }
        Ok(Esc::Char(v))
    }

    /// `\u` の直後。`uni` なら `\u{...}` とサロゲート対の結合も扱う。不正なら (uni でなければ) None
    fn unicode_escape(&mut self, uni: bool) -> R<Option<u32>> {
        if uni && self.peek_is('{') {
            self.pos += 1;
            let mut v: u32 = 0;
            let mut n = 0;
            while let Some(h) = self.at(0).and_then(hexval) {
                v = v.saturating_mul(16).saturating_add(h);
                if v > 0x10FFFF {
                    return err("Invalid Unicode escape");
                }
                self.pos += 1;
                n += 1;
            }
            if n == 0 || !self.eat('}') {
                return err("Invalid Unicode escape");
            }
            return Ok(Some(v));
        }
        let Some(v) = self.hex4(0) else {
            return if uni { err("Invalid Unicode escape") } else { Ok(None) };
        };
        self.pos += 4;
        if uni && (0xD800..0xDC00).contains(&v) && self.at(0) == Some('\\' as u16) && self.at(1) == Some('u' as u16) {
            if let Some(lo) = self.hex4(2) {
                if (0xDC00..0xE000).contains(&lo) {
                    self.pos += 6;
                    return Ok(Some(0x10000 + ((v - 0xD800) << 10) + (lo - 0xDC00)));
                }
            }
        }
        Ok(Some(v))
    }

    fn hex4(&self, off: usize) -> Option<u32> {
        let mut v = 0;
        for i in 0..4 {
            v = v * 16 + self.at(off + i).and_then(hexval)?;
        }
        Some(v)
    }

    /// `\p{...}` が文字列を含むプロパティなら、その要素。位置は進めない
    fn property_strings(&mut self, neg: bool) -> R<Option<Vec<Vec<u32>>>> {
        let start = self.pos;
        let mut end = start;
        while end < self.src.len() && self.src[end] != '}' as u16 {
            end += 1;
        }
        if self.at(0) != Some('{' as u16) || end >= self.src.len() {
            return Ok(None);
        }
        let name: String = self.src[start + 1..end].iter().map(|&u| if u < 128 { u as u8 as char } else { '\u{FFFD}' }).collect();
        let Some(v) = unicode::property_strings(&name) else {
            return Ok(None);
        };
        if neg {
            return err("Invalid property name");
        }
        self.pos = end + 1;
        Ok(Some(v))
    }

    fn strs_vset(&self, v: Vec<Vec<u32>>) -> VSet {
        let mut out = VSet { may: true, ..VSet::default() };
        for s in v {
            if s.len() == 1 {
                let l = self.leaf_char(s[0]);
                out.cs.union(&l);
            } else {
                out.strs.push(s);
            }
        }
        out.cs.normalize();
        out
    }

    fn property(&mut self) -> R<CharSet> {
        if !self.eat('{') {
            return err("Invalid property name");
        }
        let mut s = String::new();
        loop {
            let Some(u) = self.at(0) else {
                return err("Invalid property name");
            };
            self.pos += 1;
            if u == '}' as u16 {
                break;
            }
            if u >= 128 {
                return err("Invalid property name");
            }
            s.push(u as u8 as char);
        }
        let r = match s.split_once('=') {
            Some((n, v)) => unicode::property(n, Some(v)),
            None => unicode::property(&s, None),
        };
        r.ok_or(Error("Invalid property name"))
    }

    // ---- 文字クラス (`[` は消費済み) ----
    fn parse_class(&mut self) -> R<Node> {
        if self.vmode {
            let v = self.class_v()?;
            return Ok(self.vset_node(v));
        }
        let negate = self.eat('^');
        let mut set = CharSet::new();
        loop {
            if self.at(0).is_none() {
                return err("Unterminated character class");
            }
            if self.eat(']') {
                break;
            }
            let a = self.class_atom()?;
            if self.peek_is('-') && self.at(1).is_some_and(|u| u != ']' as u16) {
                self.pos += 1;
                let b = self.class_atom()?;
                match (a, b) {
                    (Esc::Char(x), Esc::Char(y)) => {
                        if x > y {
                            return err("Range out of order in character class");
                        }
                        set.push(x, y);
                    }
                    (a, b) => {
                        if self.unicode {
                            return err("Invalid character class");
                        }
                        for e in [a, b] {
                            match e {
                                Esc::Char(c) => set.push(c, c),
                                Esc::Class(s) => set.r.extend_from_slice(&s.r),
                                _ => {}
                            }
                        }
                        set.push('-' as u32, '-' as u32);
                    }
                }
            } else {
                match a {
                    Esc::Char(c) => set.push(c, c),
                    Esc::Class(s) => set.r.extend_from_slice(&s.r),
                    _ => {}
                }
            }
        }
        set.normalize();
        Ok(self.mk_class(set, negate))
    }

    fn class_atom(&mut self) -> R<Esc> {
        let c = self.bump().unwrap();
        if c != '\\' as u32 {
            return Ok(Esc::Char(c));
        }
        self.parse_escape(true)
    }

    // ---- v モードの文字クラス ----
    fn vset_node(&self, v: VSet) -> Node {
        let VSet { cs, mut strs, .. } = v;
        let has_cs = !cs.is_empty();
        let cls = if cs.r.len() == 1 && cs.r[0].0 == cs.r[0].1 { Node::Char(cs.r[0].0) } else { Node::Class(cs) };
        if strs.is_empty() {
            return cls;
        }
        strs.sort_by(|a, b| b.len().cmp(&a.len()));
        let mut alts = Vec::new();
        let mut empty = false;
        for s in strs {
            if s.is_empty() {
                empty = true;
            } else {
                alts.push(Node::Seq(s.iter().map(|&c| self.mk_char(c)).collect()));
            }
        }
        if has_cs {
            alts.push(cls);
        }
        if empty {
            alts.push(Node::Empty);
        }
        if alts.len() == 1 { alts.pop().unwrap() } else { Node::Alt(alts) }
    }

    fn vset_of(&self, o: Operand) -> VSet {
        match o {
            Operand::Ch(c) => VSet { cs: self.leaf_char(c), strs: Vec::new(), may: false },
            Operand::Set(s) => s,
        }
    }

    /// `[` の直後から `]` まで (`]` を消費)
    fn class_v(&mut self) -> R<VSet> {
        self.depth += 1;
        if self.depth > MAX_DEPTH {
            return err("Regular expression too large");
        }
        let neg = self.eat('^');
        let mut acc = VSet::default();
        if self.eat(']') {
            // 空
        } else {
            let first = self.operand()?;
            let op = if self.looking_at("&&") {
                Some(true)
            } else if self.looking_at("--") {
                Some(false)
            } else {
                None
            };
            if let Some(is_and) = op {
                let mut cur = self.vset_of(first);
                let mut may = cur.may;
                while self.looking_at(if is_and { "&&" } else { "--" }) {
                    self.pos += 2;
                    if is_and && self.peek_is('&') {
                        return err("Invalid set operation in character class");
                    }
                    let o = self.operand()?;
                    let o = self.vset_of(o);
                    if is_and {
                        may &= o.may;
                        cur.cs = cur.cs.intersect(&o.cs);
                        cur.strs.retain(|s| o.strs.contains(s));
                    } else {
                        cur.cs = cur.cs.subtract(&o.cs);
                        cur.strs.retain(|s| !o.strs.contains(s));
                    }
                }
                if !self.eat(']') {
                    return err("Invalid set operation in character class");
                }
                cur.may = may;
                acc = cur;
            } else {
                let mut item = first;
                loop {
                    match item {
                        Operand::Ch(a) => {
                            if self.peek_is('-') && !self.looking_at("--") {
                                self.pos += 1;
                                let Operand::Ch(b) = self.operand()? else {
                                    return err("Invalid character class");
                                };
                                if a > b {
                                    return err("Range out of order in character class");
                                }
                                let mut s = CharSet::from_ranges(&[(a, b)]);
                                if self.icase {
                                    unicode::close_case(&mut s, true);
                                }
                                acc.cs.union(&s);
                            } else {
                                let s = self.leaf_char(a);
                                acc.cs.union(&s);
                            }
                        }
                        Operand::Set(s) => {
                            acc.may |= s.may;
                            acc.cs.union(&s.cs);
                            for x in s.strs {
                                if !acc.strs.contains(&x) {
                                    acc.strs.push(x);
                                }
                            }
                        }
                    }
                    if self.eat(']') {
                        break;
                    }
                    if self.at(0).is_none() {
                        return err("Unterminated character class");
                    }
                    if self.looking_at("&&") || self.looking_at("--") {
                        return err("Invalid set operation in character class");
                    }
                    item = self.operand()?;
                }
            }
        }
        self.depth -= 1;
        if neg {
            if acc.may {
                return err("Negated character class may contain strings");
            }
            acc.cs = acc.cs.invert();
            acc.strs.clear();
        }
        Ok(acc)
    }

    fn operand(&mut self) -> R<Operand> {
        let Some(u) = self.at(0) else {
            return err("Unterminated character class");
        };
        let ch = char::from_u32(u as u32).unwrap_or('\u{FFFD}');
        match ch {
            '[' => {
                self.pos += 1;
                Ok(Operand::Set(self.class_v()?))
            }
            '\\' => {
                self.pos += 1;
                if self.peek_is('q') && self.at(1) == Some('{' as u16) {
                    self.pos += 2;
                    return self.class_strings();
                }
                match self.parse_escape(true)? {
                    Esc::Char(c) => Ok(Operand::Ch(c)),
                    Esc::Class(s) => Ok(Operand::Set(VSet { cs: s, strs: Vec::new(), may: false })),
                    Esc::Strs(v) => Ok(Operand::Set(self.strs_vset(v))),
                    _ => err("Invalid escape"),
                }
            }
            '(' | ')' | '{' | '}' | '/' | '-' | '|' | ']' => err("Invalid character in character class"),
            _ => {
                if "&!#$%*+,.:;<=>?@^`~".contains(ch) && self.at(1) == Some(u) {
                    return err("Invalid set operation in character class");
                }
                Ok(Operand::Ch(self.bump().unwrap()))
            }
        }
    }

    fn class_strings(&mut self) -> R<Operand> {
        let mut out = VSet::default();
        let mut cur: Vec<u32> = Vec::new();
        loop {
            if self.at(0).is_none() {
                return err("Invalid escape");
            }
            let closing = self.peek_is('}');
            if closing || self.peek_is('|') {
                self.pos += 1;
                let s = core::mem::take(&mut cur);
                if s.len() == 1 {
                    let l = self.leaf_char(s[0]);
                    out.cs.union(&l);
                } else {
                    out.may = true;
                    if !out.strs.contains(&s) {
                        out.strs.push(s);
                    }
                }
                if closing {
                    return Ok(Operand::Set(out));
                }
                continue;
            }
            let c = self.operand_char()?;
            // i フラグでは文字列を単純大文字小文字畳み込みの形で扱う
            cur.push(if self.icase { unicode::canon(c, true) } else { c });
        }
    }

    fn operand_char(&mut self) -> R<u32> {
        let u = self.at(0).unwrap();
        let ch = char::from_u32(u as u32).unwrap_or('\u{FFFD}');
        if ch == '\\' {
            self.pos += 1;
            return match self.parse_escape(true)? {
                Esc::Char(c) => Ok(c),
                _ => err("Invalid escape"),
            };
        }
        if "(){}[]/-|".contains(ch) {
            return err("Invalid character in character class");
        }
        Ok(self.bump().unwrap())
    }
}

fn push_utf16(out: &mut Vec<u16>, c: u32) {
    if c >= 0x10000 {
        let v = c - 0x10000;
        out.push(0xD800 + (v >> 10) as u16);
        out.push(0xDC00 + (v & 0x3FF) as u16);
    } else {
        out.push(c as u16);
    }
}

pub fn digit_set() -> CharSet {
    CharSet::from_ranges(&[(0x30, 0x39)])
}

pub fn space_set() -> CharSet {
    CharSet::from_ranges(&[
        (9, 13),
        (0x20, 0x20),
        (0xA0, 0xA0),
        (0x1680, 0x1680),
        (0x2000, 0x200A),
        (0x2028, 0x2029),
        (0x202F, 0x202F),
        (0x205F, 0x205F),
        (0x3000, 0x3000),
        (0xFEFF, 0xFEFF),
    ])
}

pub fn word_set(extra: bool) -> CharSet {
    let mut v = alloc::vec![(0x30, 0x39), (0x41, 0x5A), (0x5F, 0x5F), (0x61, 0x7A)];
    if extra {
        v.push((0x17F, 0x17F));
        v.push((0x212A, 0x212A));
    }
    CharSet::from_ranges(&v)
}
