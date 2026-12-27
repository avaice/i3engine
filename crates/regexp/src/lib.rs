//! ECMAScript (2024) 正規表現エンジン。UTF-16 か Latin1 の入力、バイトコード + 明示スタックのバックトラック VM。

#![cfg_attr(not(test), no_std)]
extern crate alloc;

mod charset;
mod compile;
mod emoji;
mod parser;
mod tables;
mod unicode;
mod vm;

use alloc::string::String;
use alloc::vec::Vec;
use compile::{NONE, Prog};
use core::sync::atomic::AtomicBool;
pub use vm::{Scratch, Unit};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Error(pub &'static str);

impl Error {
    pub fn message(&self) -> &'static str {
        self.0
    }
}

impl core::fmt::Display for Error {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.write_str(self.0)
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Flags {
    pub has_indices: bool,
    pub global: bool,
    pub ignore_case: bool,
    pub multiline: bool,
    pub dot_all: bool,
    pub unicode: bool,
    pub unicode_sets: bool,
    pub sticky: bool,
}

impl Flags {
    /// "dgimsuvy" の部分集合 (重複不可、u と v は同時に指定不可)
    pub fn parse(s: &str) -> Option<Flags> {
        let mut f = Flags::default();
        for c in s.chars() {
            let slot = match c {
                'd' => &mut f.has_indices,
                'g' => &mut f.global,
                'i' => &mut f.ignore_case,
                'm' => &mut f.multiline,
                's' => &mut f.dot_all,
                'u' => &mut f.unicode,
                'v' => &mut f.unicode_sets,
                'y' => &mut f.sticky,
                _ => return None,
            };
            if *slot {
                return None;
            }
            *slot = true;
        }
        if f.unicode && f.unicode_sets {
            return None;
        }
        Some(f)
    }

    /// `flags` プロパティの順 (dgimsuvy)
    pub fn to_string(&self) -> String {
        let mut s = String::new();
        for (b, c) in [
            (self.has_indices, 'd'),
            (self.global, 'g'),
            (self.ignore_case, 'i'),
            (self.multiline, 'm'),
            (self.dot_all, 's'),
            (self.unicode, 'u'),
            (self.unicode_sets, 'v'),
            (self.sticky, 'y'),
        ] {
            if b {
                s.push(c);
            }
        }
        s
    }
}

pub struct Regex {
    prog: Prog,
    flags: Flags,
    ncaps: usize,
    names: Vec<(Vec<u16>, usize)>,
}

impl Regex {
    pub fn new(pattern: &[u16], flags: &str) -> Result<Regex, Error> {
        let flags = Flags::parse(flags).ok_or(Error("Invalid flags"))?;
        let parsed = parser::parse(pattern, &flags)?;
        let prog = compile::compile(&parsed, &flags);
        Ok(Regex { prog, flags, ncaps: parsed.ncaps, names: parsed.names })
    }

    pub fn flags(&self) -> Flags {
        self.flags
    }

    /// グループ 0 を含む捕獲数
    pub fn capture_count(&self) -> usize {
        self.ncaps
    }

    pub fn group_names(&self) -> &[(Vec<u16>, usize)] {
        &self.names
    }

    /// start から照合する (sticky なら start でだけ)。成功なら caps[i] = Some((開始, 終了))。
    /// lastIndex の更新は呼び出し側で行う
    pub fn exec<U: Unit>(&self, input: &[U], start: usize, caps: &mut [Option<(usize, usize)>], sc: &mut Scratch) -> bool {
        self.exec_until(input, start, caps, sc, None) == Some(true)
    }

    /// exec と同じ。stop が立つと、途中でやめて None を返す
    pub fn exec_until<U: Unit>(&self, input: &[U], start: usize, caps: &mut [Option<(usize, usize)>], sc: &mut Scratch, stop: Option<&AtomicBool>) -> Option<bool> {
        let n = input.len();
        if start > n || n >= (u32::MAX - 2) as usize {
            return Some(false);
        }
        let p = &self.prog;
        if let Some(c) = p.required {
            if !input[start..].iter().any(|u| u.code() == c as u32) {
                return Some(false);
            }
        }
        sc.prepare(p.nslots, p.nregs);
        let mut s = start;
        if p.unicode && s > 0 && s < n && vm::is_lo(input[s].code()) && vm::is_hi(input[s - 1].code()) {
            s -= 1;
        }
        let found = if self.flags.sticky || p.anchored {
            if p.anchored && s > 0 { false } else { vm::run(p, input, s, sc, stop) }
        } else {
            self.search(input, s, sc, stop)
        };
        if !found {
            return if sc.stopped { None } else { Some(false) };
        }
        for (i, c) in caps.iter_mut().enumerate() {
            *c = if i < self.ncaps && sc.caps[2 * i] != NONE && sc.caps[2 * i + 1] != NONE {
                Some((sc.caps[2 * i] as usize, sc.caps[2 * i + 1] as usize))
            } else {
                None
            };
        }
        Some(true)
    }

    fn search<U: Unit>(&self, input: &[U], mut s: usize, sc: &mut Scratch, stop: Option<&AtomicBool>) -> bool {
        let p = &self.prog;
        let n = input.len();
        match &p.first {
            None => loop {
                if vm::run(p, input, s, sc, stop) {
                    return true;
                }
                if s >= n || sc.stopped {
                    return false;
                }
                s += step_len(p.unicode, input, s);
            },
            Some(f) => loop {
                if let Some(c) = f.single {
                    match input[s..].iter().position(|x| x.code() == c as u32) {
                        Some(i) => s += i,
                        None => return false,
                    }
                } else {
                    while s < n {
                        let u = input[s].code();
                        let hit = if u < 256 { f.bits[(u >> 5) as usize] >> (u & 31) & 1 != 0 } else { f.high };
                        if hit {
                            break;
                        }
                        s += 1;
                    }
                    if s >= n {
                        return false;
                    }
                }
                if !(p.unicode && s > 0 && vm::is_lo(input[s].code()) && vm::is_hi(input[s - 1].code()))
                    && vm::run(p, input, s, sc, stop)
                {
                    return true;
                }
                if sc.stopped {
                    return false;
                }
                s += step_len(p.unicode, input, s);
            },
        }
    }
}

fn step_len<U: Unit>(unicode: bool, input: &[U], s: usize) -> usize {
    if unicode && s + 1 < input.len() && vm::is_hi(input[s].code()) && vm::is_lo(input[s + 1].code()) { 2 } else { 1 }
}

/// Unicode プロパティ（`\p{name}` / `\p{name=value}`）の範囲の列（昇順・両端含む）。知らない名前は None
pub fn unicode_property_ranges(name: &str, value: Option<&str>) -> Option<Vec<(u32, u32)>> {
    unicode::property(name, value).map(|s| s.r)
}
