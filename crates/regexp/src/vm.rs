//! 明示的スタックのバックトラック VM

use crate::compile::{Atom, Inst, NONE, Prog};
use crate::parser::INF;
use crate::unicode;
use alloc::vec::Vec;
use core::sync::atomic::{AtomicBool, Ordering};

#[derive(Clone, Copy)]
pub(crate) struct Frame {
    k: u32,
    a: u32,
    b: u32,
    c: u32,
}

// Frame.k
const BRANCH: u32 = 0; // a=pc b=pos
const UNDO_CAP: u32 = 1; // a=slot b=旧値
const UNDO_REG: u32 = 2; // a=reg b=旧値
const GREEDY_F: u32 = 3; // a=次の pc b=下限位置 c=現在位置
const GREEDY_B: u32 = 4; // 後ろ向き
const LAZY: u32 = 5; // a=Rep の pc b=位置 c=個数
const LOOK_POS: u32 = 6; // b=位置
const LOOK_NEG: u32 = 7; // a=抜けた先 pc b=位置

/// 次に stop を見るまでの仕事の量（後戻りの 1 回が 1）
const WORK: i32 = 4096;

/// 照合の作業領域。使い回せる
#[derive(Default)]
pub struct Scratch {
    pub(crate) stack: Vec<Frame>,
    pub(crate) caps: Vec<u32>,
    pub(crate) regs: Vec<u32>,
    left: i32, // 次に stop を見るまでの残り
    pub(crate) stopped: bool,
}

impl Scratch {
    pub fn new() -> Scratch {
        Scratch::default()
    }

    pub(crate) fn prepare(&mut self, nslots: usize, nregs: usize) {
        self.stopped = false;
        self.stack.clear();
        self.caps.clear();
        self.caps.resize(nslots, NONE);
        self.regs.clear();
        self.regs.resize(nregs, 0);
    }
}

/// 入力の 1 単位。Latin1 の文字列は、UTF-16 に広げずにそのまま読む
pub trait Unit: Copy + PartialEq {
    fn code(self) -> u32;

    /// text に字 c があるか
    fn has(text: &[Self], c: u16) -> bool;

    /// 同じ長さの text と lit が同じ字の並びか
    fn same(text: &[Self], lit: &[u16]) -> bool {
        text.iter().zip(lit).all(|(t, &l)| t.code() == l as u32)
    }
}

impl Unit for u8 {
    #[inline(always)]
    fn code(self) -> u32 {
        self as u32
    }

    fn has(text: &[u8], c: u16) -> bool {
        u8::try_from(c).is_ok_and(|c| text.contains(&c))
    }
}

impl Unit for u16 {
    #[inline(always)]
    fn code(self) -> u32 {
        self as u32
    }

    fn has(text: &[u16], c: u16) -> bool {
        text.contains(&c)
    }

    #[inline(always)]
    fn same(text: &[u16], lit: &[u16]) -> bool {
        text == lit
    }
}

#[inline(always)]
pub(crate) fn is_hi(u: u32) -> bool {
    u & 0xFC00 == 0xD800
}

#[inline(always)]
pub(crate) fn is_lo(u: u32) -> bool {
    u & 0xFC00 == 0xDC00
}

#[inline(always)]
fn is_lt(c: u32) -> bool {
    c == 10 || c == 13 || c == 0x2028 || c == 0x2029
}

#[inline(always)]
fn pair(h: u32, l: u32) -> u32 {
    0x10000 + ((h - 0xD800) << 10) + (l - 0xDC00)
}

#[inline(always)]
fn test(p: &Prog, atom: Atom, cp: u32) -> bool {
    match atom {
        Atom::Char(c) | Atom::CharU(c) => cp == c,
        Atom::Set(i) => p.classes[i as usize].has(cp),
        Atom::Any => true,
        Atom::AnyNl => !is_lt(cp),
    }
}

/// 1 文字進める/戻す。失敗は NONE
#[inline(always)]
fn step<U: Unit>(p: &Prog, input: &[U], atom: Atom, pos: u32, back: bool) -> u32 {
    let n = input.len() as u32;
    if !back {
        if pos >= n {
            return NONE;
        }
        let u = input[pos as usize].code();
        if let Atom::Char(c) = atom {
            return if u == c { pos + 1 } else { NONE };
        }
        let (cp, np) = if p.unicode && is_hi(u) && pos + 1 < n && is_lo(input[pos as usize + 1].code()) {
            (pair(u, input[pos as usize + 1].code()), pos + 2)
        } else {
            (u, pos + 1)
        };
        if test(p, atom, cp) { np } else { NONE }
    } else {
        if pos == 0 {
            return NONE;
        }
        let u = input[pos as usize - 1].code();
        if let Atom::Char(c) = atom {
            return if u == c { pos - 1 } else { NONE };
        }
        let (cp, np) = if p.unicode && is_lo(u) && pos >= 2 && is_hi(input[pos as usize - 2].code()) {
            (pair(input[pos as usize - 2].code(), u), pos - 2)
        } else {
            (u, pos - 1)
        };
        if test(p, atom, cp) { np } else { NONE }
    }
}

fn is_word<U: Unit>(ic: bool, input: &[U], i: usize) -> bool {
    let u = input[i].code();
    u < 128 && ((u as u8).is_ascii_alphanumeric() || u == b'_' as u32) || ic && (u == 0x17F || u == 0x212A)
}

/// 大文字小文字を無視した等価比較 (長さはコード単位で len)
fn eq_icase<U: Unit>(p: &Prog, input: &[U], a: usize, b: usize, len: usize) -> bool {
    let n1 = a + len;
    let n2 = b + len;
    let (mut i, mut j) = (a, b);
    while i < n1 {
        let (mut c1, mut w1) = (input[i].code(), 1);
        let (mut c2, mut w2) = (input[j].code(), 1);
        if p.unicode {
            if is_hi(c1) && i + 1 < n1 && is_lo(input[i + 1].code()) {
                c1 = pair(c1, input[i + 1].code());
                w1 = 2;
            }
            if is_hi(c2) && j + 1 < n2 && is_lo(input[j + 1].code()) {
                c2 = pair(c2, input[j + 1].code());
                w2 = 2;
            }
        }
        if w1 != w2 || (c1 != c2 && unicode::canon(c1, p.unicode) != unicode::canon(c2, p.unicode)) {
            return false;
        }
        i += w1;
        j += w2;
    }
    true
}

/// pos から照合する。成功なら sc.caps に結果 (未設定は NONE)。stop が立ったら、sc.stopped を立てて false を返す
pub(crate) fn run<U: Unit>(p: &Prog, input: &[U], start: usize, sc: &mut Scratch, stop: Option<&AtomicBool>) -> bool {
    let n = input.len() as u32;
    let insts = &p.insts[..];
    let uni = p.unicode;
    let Scratch { stack, caps, regs, left: kept, stopped } = sc;
    let mut left = *kept;
    let mut pc = 0usize;
    let mut pos = start as u32;
    caps[0] = pos;

    'outer: loop {
        'exec: loop {
            match insts[pc] {
                Inst::Match => {
                    caps[1] = pos;
                    *kept = left;
                    return true;
                }
                Inst::Fail => break 'exec,
                Inst::One(atom, back) => {
                    let np = step(p, input, atom, pos, back);
                    if np == NONE {
                        break 'exec;
                    }
                    pos = np;
                    pc += 1;
                }
                Inst::Lit { off, len, back } => {
                    let lit = &p.lits[off as usize..(off + len) as usize];
                    if !back {
                        let e = pos as usize + len as usize;
                        if e > n as usize || !U::same(&input[pos as usize..e], lit) {
                            break 'exec;
                        }
                        pos = e as u32;
                    } else {
                        if pos < len || !U::same(&input[(pos - len) as usize..pos as usize], lit) {
                            break 'exec;
                        }
                        pos -= len;
                    }
                    pc += 1;
                }
                Inst::Rep { atom, min, max, greedy, back } => {
                    let mut cur = pos;
                    let mut cnt = 0u32;
                    if greedy {
                        let mut stop = pos;
                        if !back && !uni {
                            let lim = if max == INF { n } else { n.min(pos.saturating_add(max)) };
                            match atom {
                                Atom::Char(c) | Atom::CharU(c) => {
                                    while cur < lim && input[cur as usize].code() == c {
                                        cur += 1;
                                    }
                                }
                                Atom::Set(i) => {
                                    let cl = &p.classes[i as usize];
                                    while cur < lim && cl.has(input[cur as usize].code()) {
                                        cur += 1;
                                    }
                                }
                                Atom::Any => cur = lim,
                                Atom::AnyNl => {
                                    while cur < lim && !is_lt(input[cur as usize].code()) {
                                        cur += 1;
                                    }
                                }
                            }
                            cnt = cur - pos;
                            if cnt < min {
                                break 'exec;
                            }
                            stop = pos + min;
                        } else {
                            while cnt < max {
                                let np = step(p, input, atom, cur, back);
                                if np == NONE {
                                    break;
                                }
                                cur = np;
                                cnt += 1;
                                if cnt == min {
                                    stop = cur;
                                }
                            }
                            if cnt < min {
                                break 'exec;
                            }
                        }
                        left = left.saturating_sub((cur.abs_diff(pos) / 16) as i32);
                        if cur != stop {
                            stack.push(Frame { k: if back { GREEDY_B } else { GREEDY_F }, a: pc as u32 + 1, b: stop, c: cur });
                        }
                        pos = cur;
                        pc += 1;
                    } else {
                        while cnt < min {
                            let np = step(p, input, atom, cur, back);
                            if np == NONE {
                                break 'exec;
                            }
                            cur = np;
                            cnt += 1;
                        }
                        if max > min {
                            stack.push(Frame { k: LAZY, a: pc as u32, b: cur, c: cnt });
                        }
                        pos = cur;
                        pc += 1;
                    }
                }
                Inst::Jmp(t) => pc = t as usize,
                Inst::Split(a, b) => {
                    stack.push(Frame { k: BRANCH, a: b, b: pos, c: 0 });
                    pc = a as usize;
                }
                Inst::Save(s) => {
                    stack.push(Frame { k: UNDO_CAP, a: s, b: caps[s as usize], c: 0 });
                    caps[s as usize] = pos;
                    pc += 1;
                }
                Inst::Reset(from, to) => {
                    for s in from..to {
                        if caps[s as usize] != NONE {
                            stack.push(Frame { k: UNDO_CAP, a: s, b: caps[s as usize], c: 0 });
                            caps[s as usize] = NONE;
                        }
                    }
                    pc += 1;
                }
                Inst::Bol => {
                    if pos != 0 {
                        break 'exec;
                    }
                    pc += 1;
                }
                Inst::BolM => {
                    if pos != 0 && !is_lt(input[pos as usize - 1].code()) {
                        break 'exec;
                    }
                    pc += 1;
                }
                Inst::Eol => {
                    if pos != n {
                        break 'exec;
                    }
                    pc += 1;
                }
                Inst::EolM => {
                    if pos != n && !is_lt(input[pos as usize].code()) {
                        break 'exec;
                    }
                    pc += 1;
                }
                Inst::Word(neg, ic) => {
                    let a = pos > 0 && is_word(ic, input, pos as usize - 1);
                    let b = pos < n && is_word(ic, input, pos as usize);
                    if (a != b) == neg {
                        break 'exec;
                    }
                    pc += 1;
                }
                Inst::BackRef { .. } | Inst::BackRefM { .. } => {
                    let (g, back, icase) = match insts[pc] {
                        Inst::BackRef { n, back, icase } => (n, back, icase),
                        Inst::BackRefM { off, cnt, back, icase } => {
                            let mut g = NONE;
                            for &x in &p.multi[off as usize..(off + cnt) as usize] {
                                if caps[x as usize * 2] != NONE && caps[x as usize * 2 + 1] != NONE {
                                    g = x;
                                    break;
                                }
                            }
                            (g, back, icase)
                        }
                        _ => unreachable!(),
                    };
                    let (s, e) = if g == NONE { (NONE, NONE) } else { (caps[g as usize * 2], caps[g as usize * 2 + 1]) };
                    if s != NONE && e != NONE {
                        let len = e - s;
                        let t = if !back {
                            if pos as u64 + len as u64 > n as u64 {
                                break 'exec;
                            }
                            pos
                        } else {
                            if pos < len {
                                break 'exec;
                            }
                            pos - len
                        };
                        let (a, b, l) = (s as usize, t as usize, len as usize);
                        let ok = if icase { eq_icase(p, input, a, b, l) } else { input[a..a + l] == input[b..b + l] };
                        if !ok {
                            break 'exec;
                        }
                        if uni && l > 0 {
                            // 結果がサロゲート対の途中で終わってはいけない
                            let bad = if !back {
                                is_hi(input[b + l - 1].code()) && b + l < n as usize && is_lo(input[b + l].code())
                            } else {
                                is_lo(input[b].code()) && b > 0 && is_hi(input[b - 1].code())
                            };
                            if bad {
                                break 'exec;
                            }
                        }
                        pos = if back { t } else { t + len };
                    }
                    pc += 1;
                }
                Inst::LookStart { neg, end } => {
                    stack.push(if neg {
                        Frame { k: LOOK_NEG, a: end, b: pos, c: 0 }
                    } else {
                        Frame { k: LOOK_POS, a: 0, b: pos, c: 0 }
                    });
                    pc += 1;
                }
                Inst::LookEnd { neg } => {
                    let mut bi = stack.len() - 1;
                    while stack[bi].k < LOOK_POS {
                        bi -= 1;
                    }
                    if !neg {
                        let saved = stack[bi].b;
                        let mut w = bi;
                        for r in bi + 1..stack.len() {
                            let f = stack[r];
                            if f.k == UNDO_CAP || f.k == UNDO_REG {
                                stack[w] = f;
                                w += 1;
                            }
                        }
                        stack.truncate(w);
                        pos = saved;
                        pc += 1;
                    } else {
                        while stack.len() > bi + 1 {
                            let f = stack.pop().unwrap();
                            if f.k == UNDO_CAP {
                                caps[f.a as usize] = f.b;
                            } else if f.k == UNDO_REG {
                                regs[f.a as usize] = f.b;
                            }
                        }
                        stack.pop();
                        break 'exec;
                    }
                }
                Inst::SetReg(r, v) => {
                    stack.push(Frame { k: UNDO_REG, a: r, b: regs[r as usize], c: 0 });
                    regs[r as usize] = v;
                    pc += 1;
                }
                Inst::PosReg(r) => {
                    stack.push(Frame { k: UNDO_REG, a: r, b: regs[r as usize], c: 0 });
                    regs[r as usize] = pos;
                    pc += 1;
                }
                Inst::EmptyChk(r) => {
                    if regs[r as usize] == pos {
                        break 'exec;
                    }
                    pc += 1;
                }
                Inst::Loop { cnt, min, max, greedy, exit } => {
                    let c = regs[cnt as usize];
                    if c < min {
                        pc += 1;
                    } else if c >= max {
                        pc = exit as usize;
                    } else if greedy {
                        stack.push(Frame { k: BRANCH, a: exit, b: pos, c: 0 });
                        pc += 1;
                    } else {
                        stack.push(Frame { k: BRANCH, a: pc as u32 + 1, b: pos, c: 0 });
                        pc = exit as usize;
                    }
                }
                Inst::LoopEnd { cnt, pos: pr, min, head } => {
                    let c = regs[cnt as usize];
                    if pr != NONE && c >= min && regs[pr as usize] == pos {
                        break 'exec;
                    }
                    stack.push(Frame { k: UNDO_REG, a: cnt, b: c, c: 0 });
                    regs[cnt as usize] = c + 1;
                    pc = head as usize;
                }
            }
        }

        left = left.saturating_sub(1);
        if left < 0 {
            left = WORK;
            if stop.is_some_and(|stop| stop.load(Ordering::Relaxed)) {
                *stopped = true;
                return false;
            }
        }

        // 失敗: スタックから再開点を探す
        loop {
            let Some(f) = stack.pop() else {
                *kept = left;
                return false;
            };
            match f.k {
                BRANCH => {
                    pc = f.a as usize;
                    pos = f.b;
                    continue 'outer;
                }
                UNDO_CAP => caps[f.a as usize] = f.b,
                UNDO_REG => regs[f.a as usize] = f.b,
                GREEDY_F => {
                    let (a, stop) = (f.a, f.b);
                    let mut cur = f.c;
                    let next = insts[a as usize];
                    loop {
                        cur -= 1;
                        if uni && cur > stop && is_lo(input[cur as usize].code()) && is_hi(input[cur as usize - 1].code()) {
                            cur -= 1;
                        }
                        if cur == stop {
                            break;
                        }
                        match next {
                            Inst::One(Atom::Char(c), false) => {
                                if input[cur as usize].code() == c {
                                    break;
                                }
                            }
                            Inst::Lit { off, back: false, .. } => {
                                if input[cur as usize].code() == p.lits[off as usize] as u32 {
                                    break;
                                }
                            }
                            _ => break,
                        }
                    }
                    if cur != stop {
                        stack.push(Frame { k: GREEDY_F, a, b: stop, c: cur });
                    }
                    pc = a as usize;
                    pos = cur;
                    continue 'outer;
                }
                GREEDY_B => {
                    let (a, stop) = (f.a, f.b);
                    let mut cur = f.c;
                    if uni && is_hi(input[cur as usize].code()) && cur + 2 <= stop && is_lo(input[cur as usize + 1].code()) {
                        cur += 2;
                    } else {
                        cur += 1;
                    }
                    if cur != stop {
                        stack.push(Frame { k: GREEDY_B, a, b: stop, c: cur });
                    }
                    pc = a as usize;
                    pos = cur;
                    continue 'outer;
                }
                LAZY => {
                    let Inst::Rep { atom, max, back, .. } = insts[f.a as usize] else { unreachable!() };
                    let np = step(p, input, atom, f.b, back);
                    if np == NONE {
                        continue;
                    }
                    if f.c + 1 < max {
                        stack.push(Frame { k: LAZY, a: f.a, b: np, c: f.c + 1 });
                    }
                    pc = f.a as usize + 1;
                    pos = np;
                    continue 'outer;
                }
                LOOK_POS => {}
                LOOK_NEG => {
                    pc = f.a as usize;
                    pos = f.b;
                    continue 'outer;
                }
                _ => {}
            }
        }
    }
}
