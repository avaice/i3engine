// @container: 要素を囲むコンテナの大きさで当てはまるかが決まる規則と、コンテナの大きさの単位（cqw など）

use alloc::collections::BTreeMap;
use alloc::string::String;
use alloc::vec::Vec;

use super::complex::{Cx, comma_end};
use super::media;
use super::style::{CONTAINER_INLINE, CONTAINER_SCROLL, CONTAINER_SIZE};
use super::syntax::{skip_ws, trim};
use super::token::{Tk, Tokens};
use super::value::{Units, lower_atom};
use crate::atoms_gen::atom as k;

/// @container の条件
pub(crate) struct Condition<'a> {
    /// 外側の条件。なければ NONE
    pub parent: u32,
    src: &'a str,
    tk: Tokens,
    /// コンマ区切りの条件。どれかが当てはまればよい
    pub any: Vec<Query<'a>>,
}

pub(crate) struct Query<'a> {
    pub name: Option<&'a str>,
    /// 問い合わせに要る大きさ（CONTAINER_* の組）
    pub axes: u8,
    range: (usize, usize),
}

/// コンテナの中身の箱（1/64 px）と、単位の基準
pub(crate) struct Container {
    pub width: i32,
    pub height: i32,
    pub units: Units,
}

impl<'a> Condition<'a> {
    pub fn new(src: &'a str, parent: u32) -> Condition<'a> {
        let mut tk = Tokens::new();
        tk.tokenize(src);
        let toks = &tk.toks;
        let mut any = Vec::new();
        let mut start = 0;
        loop {
            let end = comma_end(toks, start, toks.len());
            let (mut lo, hi) = trim(toks, start, end);
            let mut name = None;
            if lo < hi && toks[lo].kind == Tk::Ident && lower_atom(tk.text(src, &toks[lo])) != k::NOT {
                name = Some(&src[toks[lo].start as usize..toks[lo].end as usize]);
                lo = skip_ws(toks, lo + 1, hi);
            }
            any.push(Query { name, axes: media::axes(src, &tk, lo, hi), range: (lo, hi) });
            if end >= toks.len() {
                break;
            }
            start = end + 1;
        }
        Condition { parent, src, tk, any }
    }

    pub fn matches(&self, q: &Query, c: &Container, env: &media::Env) -> bool {
        let (lo, hi) = q.range;
        // 名前だけなら、そのコンテナがあればよい
        lo >= hi || media::container(self.src, &self.tk, lo, hi, env, c)
    }
}

/// 前に並べたときのコンテナの大きさ
#[derive(Default)]
pub(crate) struct Containers {
    pub known: BTreeMap<u32, Known>,
    /// 大きさが変わって、中を計算し直すコンテナ
    pub resized: Vec<u32>,
    /// resized が、初めて大きさの分かったものだけか
    pub first: bool,
}

pub(crate) struct Known {
    pub width: i32,
    pub height: i32,
    pub kind: u8,
    pub names: Vec<String>,
}

impl<'a> Cx<'a> {
    /// container-type。CONTAINER_* の組
    pub fn container_type(&mut self, lo: usize, hi: usize) -> Option<u8> {
        let toks = &self.tk.toks;
        let (mut i, hi) = trim(toks, lo, hi);
        if i >= hi {
            return None;
        }
        let (mut bits, mut n) = (0, 0);
        while i < hi {
            if toks[i].kind != Tk::Ident || n == 2 {
                return None;
            }
            let bit = match lower_atom(self.tk.text(self.src, &toks[i])) {
                k::NORMAL if n == 0 && skip_ws(toks, i + 1, hi) >= hi => 0,
                k::INLINE_SIZE => CONTAINER_INLINE,
                k::SIZE => CONTAINER_SIZE,
                k::SCROLL_STATE => CONTAINER_SCROLL,
                _ => return None,
            };
            if bits & bit != 0 || (n == 1 && bits != CONTAINER_SCROLL && bit != CONTAINER_SCROLL) {
                return None;
            }
            bits |= bit;
            n += 1;
            i = skip_ws(toks, i + 1, hi);
        }
        Some(bits)
    }

    /// container-name。名前の並びの番号（none は 0）
    pub fn container_name(&mut self, lo: usize, hi: usize) -> Option<u32> {
        let toks = &self.tk.toks;
        let (mut i, hi) = trim(toks, lo, hi);
        if i >= hi {
            return None;
        }
        let mut list: Vec<u32> = Vec::new();
        while i < hi {
            if toks[i].kind != Tk::Ident {
                return None;
            }
            let s = self.tk.text(self.src, &toks[i]);
            let rest = skip_ws(toks, i + 1, hi);
            match lower_atom(s) {
                k::NONE if list.is_empty() && rest >= hi => return Some(0),
                k::NONE | k::AND | k::OR | k::NOT | k::DEFAULT | k::INITIAL | k::INHERIT | k::UNSET | k::REVERT | k::REVERT_LAYER => return None,
                _ => {}
            }
            list.push(self.arena.strs.intern(s));
            i = rest;
        }
        Some(self.arena.words.intern(&list))
    }
}
