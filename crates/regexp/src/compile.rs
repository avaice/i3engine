//! AST -> バイトコード

use crate::charset::{CharSet, Class, MAX_CP};
use crate::parser::{INF, Node, Parsed};
use crate::Flags;
use alloc::vec::Vec;

pub const NONE: u32 = u32::MAX;

#[derive(Clone, Copy, Debug)]
pub enum Atom {
    /// コード単位 1 つ (u モードでもサロゲートでない BMP 文字)
    Char(u32),
    /// コードポイント 1 つ (u モードのサロゲート・補助面)
    CharU(u32),
    Set(u32),
    Any,
    AnyNl,
}

#[derive(Clone, Copy, Debug)]
pub enum Inst {
    Match,
    Fail,
    One(Atom, bool),
    Lit { off: u32, len: u32, back: bool },
    Rep { atom: Atom, min: u32, max: u32, greedy: bool, back: bool },
    Jmp(u32),
    /// first を先に試し、失敗したら second
    Split(u32, u32),
    Save(u32),
    Reset(u32, u32),
    Bol,
    BolM,
    Eol,
    EolM,
    Word(bool, bool),
    BackRef { n: u32, back: bool, icase: bool },
    /// prog.multi[off..off+cnt] のうち捕獲済みの最初のグループ
    BackRefM { off: u32, cnt: u32, back: bool, icase: bool },
    LookStart { neg: bool, end: u32 },
    LookEnd { neg: bool },
    SetReg(u32, u32),
    PosReg(u32),
    EmptyChk(u32),
    Loop { cnt: u32, min: u32, max: u32, greedy: bool, exit: u32 },
    LoopEnd { cnt: u32, pos: u32, min: u32, head: u32 },
}

pub struct First {
    pub bits: [u32; 8],
    pub high: bool,
    pub single: Option<u16>,
}

pub struct Prog {
    pub insts: Vec<Inst>,
    pub classes: Vec<Class>,
    pub lits: Vec<u16>,
    pub nslots: usize,
    pub nregs: usize,
    pub unicode: bool,
    pub multi: Vec<u32>,
    pub anchored: bool,
    pub first: Option<First>,
    /// どの一致にも含まれるコード単位 (入力に無ければ即失敗)
    pub required: Option<u16>,
}

struct Compiler {
    insts: Vec<Inst>,
    classes: Vec<Class>,
    lits: Vec<u16>,
    multi: Vec<u32>,
    nregs: u32,
    unicode: bool,
}

pub fn compile(p: &Parsed, f: &Flags) -> Prog {
    let unicode = f.unicode || f.unicode_sets;
    let mut c = Compiler {
        insts: Vec::new(),
        classes: Vec::new(),
        lits: Vec::new(),
        multi: Vec::new(),
        nregs: 0,
        unicode,
    };
    c.node(&p.node, false);
    c.insts.push(Inst::Match);

    let mut acc = CharSet::new();
    let nullable = first(&p.node, &mut acc);
    acc.normalize();
    let first = if nullable { None } else { make_first(&acc) };
    Prog {
        insts: c.insts,
        classes: c.classes,
        lits: c.lits,
        nslots: p.ncaps * 2,
        nregs: c.nregs as usize,
        unicode,
        multi: c.multi,
        anchored: starts_with_bol(&p.node),
        first,
        required: required(&p.node, unicode),
    }
}

fn required(n: &Node, unicode: bool) -> Option<u16> {
    match n {
        Node::Char(c) if *c < 0xD800 || (!unicode && *c < 0x10000) => Some(*c as u16),
        Node::Seq(v) => v.iter().rev().find_map(|x| required(x, unicode)),
        Node::Group(_, x) => required(x, unicode),
        Node::Repeat { node, min, .. } if *min >= 1 => required(node, unicode),
        _ => None,
    }
}

fn make_first(acc: &CharSet) -> Option<First> {
    let mut bits = [0u32; 8];
    let mut high = false;
    for &(a, b) in &acc.r {
        if a < 256 {
            for c in a..=b.min(255) {
                bits[(c >> 5) as usize] |= 1 << (c & 31);
            }
        }
        if b >= 256 {
            high = true;
        }
    }
    if high && bits.iter().all(|&w| w == u32::MAX) {
        return None;
    }
    let single = if acc.r.len() == 1 && acc.r[0].0 == acc.r[0].1 && acc.r[0].0 < 0xD800 {
        Some(acc.r[0].0 as u16)
    } else {
        None
    };
    Some(First { bits, high, single })
}

/// 先頭に来うる文字の集合。空列に一致しうるなら true
fn first(n: &Node, acc: &mut CharSet) -> bool {
    match n {
        Node::Empty | Node::Bol(_) | Node::Eol(_) | Node::WordB(..) | Node::Look { .. } => true,
        Node::Char(c) => {
            acc.push(*c, *c);
            false
        }
        Node::Any(_) => {
            acc.push(0, MAX_CP);
            false
        }
        Node::Class(s) => {
            acc.r.extend_from_slice(&s.r);
            false
        }
        Node::Seq(v) => {
            for x in v {
                if !first(x, acc) {
                    return false;
                }
            }
            true
        }
        Node::Alt(v) => {
            let mut nl = false;
            for x in v {
                nl |= first(x, acc);
            }
            nl
        }
        Node::Group(_, x) => first(x, acc),
        Node::Repeat { node, min, max, .. } => {
            let nl = first(node, acc);
            nl || *min == 0 || *max == 0
        }
        Node::BackRef(..) | Node::BackRefMulti(..) => {
            acc.push(0, MAX_CP);
            true
        }
    }
}

fn starts_with_bol(n: &Node) -> bool {
    match n {
        Node::Bol(m) => !*m,
        Node::Seq(v) => v.first().is_some_and(|x| starts_with_bol(x)),
        Node::Alt(v) => v.iter().all(|x| starts_with_bol(x)),
        Node::Group(_, x) => starts_with_bol(x),
        Node::Repeat { node, min, .. } => *min >= 1 && starts_with_bol(node),
        _ => false,
    }
}

fn min_width(n: &Node) -> u32 {
    match n {
        Node::Char(_) | Node::Any(_) | Node::Class(_) => 1,
        Node::Seq(v) => v.iter().fold(0u32, |a, x| a.saturating_add(min_width(x))),
        Node::Alt(v) => v.iter().map(min_width).min().unwrap_or(0),
        Node::Group(_, x) => min_width(x),
        Node::Repeat { node, min, .. } => min_width(node).saturating_mul(*min),
        _ => 0,
    }
}

impl Compiler {
    fn pc(&self) -> u32 {
        self.insts.len() as u32
    }

    fn emit(&mut self, i: Inst) -> usize {
        self.insts.push(i);
        self.insts.len() - 1
    }

    fn char_atom(&self, c: u32) -> Atom {
        if self.unicode && (c >= 0x10000 || (0xD800..0xE000).contains(&c)) { Atom::CharU(c) } else { Atom::Char(c) }
    }

    fn class_atom(&mut self, s: &CharSet) -> Atom {
        if s.is_full() {
            return Atom::Any;
        }
        if s.r.len() == 1 && s.r[0].0 == s.r[0].1 {
            return self.char_atom(s.r[0].0);
        }
        self.classes.push(Class::new(s));
        Atom::Set(self.classes.len() as u32 - 1)
    }

    fn simple_atom(&mut self, n: &Node) -> Option<Atom> {
        match n {
            Node::Char(c) => Some(self.char_atom(*c)),
            Node::Any(d) => Some(if *d { Atom::Any } else { Atom::AnyNl }),
            Node::Class(s) if !s.is_empty() => Some(self.class_atom(s)),
            _ => None,
        }
    }

    fn mergeable(&self, n: &Node) -> bool {
        match n {
            Node::Char(c) => !self.unicode || !(0xD800..0xE000).contains(c),
            _ => false,
        }
    }

    fn seq(&mut self, v: &[Node], back: bool) {
        // 連続するリテラルを Lit にまとめる
        let mut items: Vec<(usize, usize)> = Vec::new();
        let mut i = 0;
        while i < v.len() {
            let mut j = i;
            if self.mergeable(&v[i]) {
                while j < v.len() && self.mergeable(&v[j]) {
                    j += 1;
                }
            } else {
                j = i + 1;
            }
            items.push((i, j));
            i = j;
        }
        if back {
            items.reverse();
        }
        for (a, b) in items {
            if b - a >= 2 {
                let off = self.lits.len() as u32;
                for n in &v[a..b] {
                    if let Node::Char(c) = n {
                        if *c >= 0x10000 {
                            let x = c - 0x10000;
                            self.lits.push(0xD800 + (x >> 10) as u16);
                            self.lits.push(0xDC00 + (x & 0x3FF) as u16);
                        } else {
                            self.lits.push(*c as u16);
                        }
                    }
                }
                let len = self.lits.len() as u32 - off;
                self.emit(Inst::Lit { off, len, back });
            } else {
                self.node(&v[a], back);
            }
        }
    }

    fn node(&mut self, n: &Node, back: bool) {
        match n {
            Node::Empty => {}
            Node::Char(c) => {
                let a = self.char_atom(*c);
                self.emit(Inst::One(a, back));
            }
            Node::Any(d) => {
                let a = if *d { Atom::Any } else { Atom::AnyNl };
                self.emit(Inst::One(a, back));
            }
            Node::Class(s) => {
                if s.is_empty() {
                    self.emit(Inst::Fail);
                } else {
                    let a = self.class_atom(s);
                    self.emit(Inst::One(a, back));
                }
            }
            Node::Seq(v) => self.seq(v, back),
            Node::Alt(v) => {
                let mut jumps = Vec::new();
                for (i, a) in v.iter().enumerate() {
                    if i + 1 < v.len() {
                        let sp = self.emit(Inst::Split(0, 0));
                        self.node(a, back);
                        jumps.push(self.emit(Inst::Jmp(0)));
                        let next = self.pc();
                        self.insts[sp] = Inst::Split(sp as u32 + 1, next);
                    } else {
                        self.node(a, back);
                    }
                }
                let end = self.pc();
                for j in jumps {
                    self.insts[j] = Inst::Jmp(end);
                }
            }
            Node::Group(idx, x) => {
                let (s, e) = (*idx as u32 * 2, *idx as u32 * 2 + 1);
                self.emit(Inst::Save(if back { e } else { s }));
                self.node(x, back);
                self.emit(Inst::Save(if back { s } else { e }));
            }
            Node::Repeat { node, min, max, greedy, lo, hi } => self.repeat(node, *min, *max, *greedy, *lo, *hi, back),
            Node::BackRef(i, icase) => {
                self.emit(Inst::BackRef { n: *i as u32, back, icase: *icase });
            }
            Node::BackRefMulti(v, icase) => {
                let off = self.multi.len() as u32;
                self.multi.extend(v.iter().map(|&g| g as u32));
                self.emit(Inst::BackRefM { off, cnt: v.len() as u32, back, icase: *icase });
            }
            Node::Look { behind, neg, node } => {
                let st = self.emit(Inst::LookStart { neg: *neg, end: 0 });
                self.node(node, *behind);
                self.emit(Inst::LookEnd { neg: *neg });
                let end = self.pc();
                self.insts[st] = Inst::LookStart { neg: *neg, end };
            }
            Node::Bol(m) => {
                self.emit(if *m { Inst::BolM } else { Inst::Bol });
            }
            Node::Eol(m) => {
                self.emit(if *m { Inst::EolM } else { Inst::Eol });
            }
            Node::WordB(neg, ic) => {
                self.emit(Inst::Word(*neg, *ic));
            }
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn repeat(&mut self, n: &Node, min: u32, max: u32, greedy: bool, lo: usize, hi: usize, back: bool) {
        if max == 0 {
            return;
        }
        if min == 1 && max == 1 {
            return self.node(n, back);
        }
        if let Some(atom) = self.simple_atom(n) {
            self.emit(Inst::Rep { atom, min, max, greedy, back });
            return;
        }
        let nullable = min_width(n) == 0;
        let caps = hi > lo;
        let reset = Inst::Reset(lo as u32 * 2, hi as u32 * 2);
        let split = |greedy: bool, body: u32, exit: u32| if greedy { Inst::Split(body, exit) } else { Inst::Split(exit, body) };
        if min == 0 && max == 1 {
            let sp = self.emit(Inst::Split(0, 0));
            let reg = self.body_start(nullable, caps, reset);
            self.node(n, back);
            if let Some(r) = reg {
                self.emit(Inst::EmptyChk(r));
            }
            let exit = self.pc();
            self.insts[sp] = split(greedy, sp as u32 + 1, exit);
        } else if min == 0 && max == INF {
            let head = self.emit(Inst::Split(0, 0));
            let reg = self.body_start(nullable, caps, reset);
            self.node(n, back);
            if let Some(r) = reg {
                self.emit(Inst::EmptyChk(r));
            }
            self.emit(Inst::Jmp(head as u32));
            let exit = self.pc();
            self.insts[head] = split(greedy, head as u32 + 1, exit);
        } else if min == 1 && max == INF && !nullable {
            let top = self.pc();
            if caps {
                self.emit(reset);
            }
            self.node(n, back);
            let sp = self.emit(Inst::Split(0, 0));
            let exit = self.pc();
            self.insts[sp] = split(greedy, top, exit);
        } else {
            let cnt = self.nregs;
            self.nregs += 1;
            self.emit(Inst::SetReg(cnt, 0));
            let head = self.emit(Inst::Loop { cnt, min, max, greedy, exit: 0 });
            let reg = self.body_start(nullable, caps, reset);
            self.node(n, back);
            self.emit(Inst::LoopEnd { cnt, pos: reg.unwrap_or(NONE), min, head: head as u32 });
            let exit = self.pc();
            self.insts[head] = Inst::Loop { cnt, min, max, greedy, exit };
        }
    }

    /// 反復 1 回分の頭で、位置の保存 (空反復の検査用) と捕獲のリセットを出す
    fn body_start(&mut self, nullable: bool, caps: bool, reset: Inst) -> Option<u32> {
        let mut reg = None;
        if nullable {
            let r = self.nregs;
            self.nregs += 1;
            self.emit(Inst::PosReg(r));
            reg = Some(r);
        }
        if caps {
            self.emit(reset);
        }
        reg
    }
}
