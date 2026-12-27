// セレクタ（Selectors Level 4）: 解析、詳細度、照合

use alloc::collections::BTreeMap;
use alloc::vec::Vec;
use core::cell::{Cell, RefCell};

use super::syntax::{Texts, next, parse_anb, skip_ws, trim};
use super::token::{F_ID, Tk, Tokens};
use super::value::lower_atom;
use crate::atom::{Atom, Atoms};
use crate::atoms_gen::atom as k;
use crate::dom::{Document, ElementState, NONE, Namespace, NodeId, NodeKind};

pub(crate) const NO_LIST: u32 = u32::MAX;
/// :is() などの入れ子の深さの上限（照合の再帰がこれを超えない）
const MAX_NESTING: u32 = 12;
const MAX_COMPS: usize = 1024;
/// 1 つのセレクタに書ける子孫結合子・後続兄弟結合子の数の上限
const MAX_RETRY: usize = 16;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
#[repr(u8)]
pub(crate) enum Comb {
    Descendant,
    Child,
    Next,
    Later,
    /// ::slotted() の引数の要素 → それが入った slot
    Slot,
    /// ::part() の要素 → それを持つ shadow host
    Part,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
#[repr(u8)]
pub(crate) enum AttrOp {
    Exists,
    Equals,
    Includes,
    DashMatch,
    Prefix,
    Suffix,
    Substring,
}

/// 引数のない擬似クラス
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
#[repr(u8)]
pub(crate) enum Pc {
    Root,
    Empty,
    FirstChild,
    LastChild,
    OnlyChild,
    FirstOfType,
    LastOfType,
    OnlyOfType,
    Link,
    AnyLink,
    Hover,
    Active,
    Focus,
    FocusWithin,
    Target,
    Enabled,
    Disabled,
    Checked,
    Required,
    Optional,
    ReadOnly,
    ReadWrite,
    PlaceholderShown,
    Defined,
    FocusVisible,
    Valid,
    Invalid,
    UserValid,
    UserInvalid,
    InRange,
    OutOfRange,
    Indeterminate,
    Default,
    Autofill,
    Modal,
    Open,
    PopoverOpen,
    Playing,
    Paused,
    Seeking,
    Buffering,
    Stalled,
    Muted,
    VolumeLocked,
    Fullscreen,
    PictureInPicture,
    /// 正しいが、決して当てはまらないもの（:visited など、状態を持たないもの）
    Never,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
#[repr(u8)]
pub(crate) enum NthKind {
    Child,
    LastChild,
    OfType,
    LastOfType,
}

/// 擬似要素
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
#[repr(u8)]
pub enum Pseudo {
    Before = 1,
    After,
    Marker,
    FirstLine,
    FirstLetter,
    Placeholder,
    Selection,
    Backdrop,
    FileSelectorButton,
    /// ::-webkit-scrollbar
    Scrollbar,
    /// 解析はするが、スタイルを計算しないもの
    Other,
}

/// セレクタの 1 要素。照合する順（右から左）に並べる
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum Comp {
    /// 型セレクタ。lower は HTML の要素用（小文字）、exact は SVG など用
    Tag {
        lower: Atom,
        exact: Atom,
    },
    /// 名前空間（0: HTML 1: SVG 2: MathML 3: 名前空間なし＝当てはまらない）
    Ns(u8),
    Id(Atom),
    Class(Atom),
    Attr {
        lower: Atom,
        exact: Atom,
        op: AttrOp,
        insensitive: Option<bool>,
        value: u32,
    },
    Pc(Pc),
    Nth {
        kind: NthKind,
        a: i32,
        b: i32,
        of: u32,
    },
    Is(u32),
    Not(u32),
    Has(u32),
    Lang(u32),
    /// :state(名前)。名前は texts の番号
    State(u32),
    Dir(bool),
    /// :scope、または :has() の基準の要素
    Scope,
    /// :host（引数がなければ NO_LIST）と :host-context()
    Host(u32),
    HostContext(u32),
    /// ::part() の名前（texts の番号）
    Part(u32),
    Comb(Comb),
}

#[derive(Clone, Copy, Debug)]
pub(crate) struct Selector {
    pub start: u32,
    pub len: u32,
    pub spec: u32,
    /// 擬似要素（なければ 0）
    pub pseudo: u8,
}

pub(crate) struct Selectors {
    pub comps: Vec<Comp>,
    pub sels: Vec<Selector>,
    pub lists: Vec<(u32, u32)>,
}

impl Selectors {
    pub fn new() -> Selectors {
        Selectors { comps: Vec::new(), sels: Vec::new(), lists: Vec::new() }
    }

    pub fn list(&self, id: u32) -> &[Selector] {
        match self.lists.get(id as usize) {
            Some(&(start, n)) => &self.sels[start as usize..(start + n) as usize],
            None => &[],
        }
    }

    pub fn comps(&self, s: &Selector) -> &[Comp] {
        &self.comps[s.start as usize..(s.start + s.len) as usize]
    }

    /// 複合セレクタに :host か :host-context() があるか（:is() などの中も見る）
    pub fn mentions_host(&self, comps: &[Comp]) -> bool {
        comps.iter().any(|c| match *c {
            Comp::Host(_) | Comp::HostContext(_) => true,
            Comp::Is(l) | Comp::Not(l) => self.list(l).iter().any(|s| self.mentions_host(self.comps(s))),
            _ => false,
        })
    }

    /// :scope だけの並び（詳細度は 0）を作る
    pub fn scope_list(&mut self) -> u32 {
        self.sels.push(Selector { start: self.comps.len() as u32, len: 1, spec: 0, pseudo: 0 });
        self.comps.push(Comp::Scope);
        self.lists.push((self.sels.len() as u32 - 1, 1));
        self.lists.len() as u32 - 1
    }

    fn max_spec(&self, id: u32) -> u32 {
        self.list(id).iter().map(|s| s.spec).max().unwrap_or(0)
    }

    pub fn memory(&self) -> usize {
        self.comps.capacity() * size_of::<Comp>()
            + self.sels.capacity() * size_of::<Selector>()
            + self.lists.capacity() * 8
    }
}

// 詳細度は (ID, クラス, 型) を 10 ビットずつ詰める
const SPEC_ID: u32 = 1 << 20;
const SPEC_CLASS: u32 = 1 << 10;
const SPEC_TYPE: u32 = 1;

fn add_spec(a: u32, b: u32) -> u32 {
    let field = |shift: u32| (((a >> shift) & 1023) + ((b >> shift) & 1023)).min(1023) << shift;
    field(20) | field(10) | field(0)
}

/// @namespace の宣言
#[derive(Default)]
pub(crate) struct Namespaces {
    pub default: Option<u8>,
    pub prefixes: Vec<(Atom, u8)>,
}

pub(crate) fn namespace_of(url: &str) -> u8 {
    match url {
        "http://www.w3.org/1999/xhtml" => 0,
        "http://www.w3.org/2000/svg" => 1,
        "http://www.w3.org/1998/Math/MathML" => 2,
        _ => 3,
    }
}

pub(crate) struct SelParser<'a> {
    pub src: &'a str,
    pub tk: &'a Tokens,
    pub atoms: &'a mut Atoms,
    pub arena: &'a mut Selectors,
    pub texts: &'a mut Texts,
    pub ns: &'a Namespaces,
    /// いま読んだ複合セレクタの途中に ::slotted() / ::part() があった（out の中の位置と、左側とのつながり）
    pub split: Option<(usize, Comb)>,
    /// @scope の中の規則の parent。なければ NO_LIST
    pub scoped: u32,
    /// :scope と & を読んだか（:is() などの中も）
    pub saw_scope: bool,
    pub saw_amp: bool,
}

// 1 つの複合セレクタ（結合子で区切られた 1 かたまり）を読んだ結果
struct Compound {
    start: usize, // out の中の位置
    comb: Comb,   // 左隣との結合子
}

impl<'a> SelParser<'a> {
    fn text(&self, i: usize) -> &'a str {
        let tk: &'a Tokens = self.tk;
        tk.text(self.src, &tk.toks[i])
    }

    fn intern(&mut self, s: &str) -> Atom {
        self.atoms.intern(s.as_bytes())
    }

    // 小文字にした名前と、そのままの名前
    fn names(&mut self, i: usize) -> (Atom, Atom) {
        let s = self.tk.text(self.src, &self.tk.toks[i]);
        let exact = self.atoms.intern(s.as_bytes());
        if s.bytes().any(|c| c.is_ascii_uppercase()) {
            let lower = s.to_ascii_lowercase();
            (self.atoms.intern(lower.as_bytes()), exact)
        } else {
            (exact, exact)
        }
    }

    /// セレクタの並び。parent は入れ子の親（`&` が指すもの）。forgiving なら解釈できないものを捨てる
    pub fn list(
        &mut self,
        lo: usize,
        hi: usize,
        parent: u32,
        anchor: Option<Comp>,
        forgiving: bool,
        depth: u32,
    ) -> Option<u32> {
        if depth > MAX_NESTING {
            return None;
        }
        let toks = &self.tk.toks;
        let mut found: Vec<(Vec<Comp>, u32, u8)> = Vec::new();
        let mut start = lo;
        let mut i = lo;
        loop {
            if i >= hi || toks[i].kind == Tk::Comma {
                let mut out = Vec::new();
                match self.complex(start, i, parent, anchor, depth, &mut out) {
                    Some((spec, pseudo)) => found.push((out, spec, pseudo)),
                    None if forgiving => {}
                    None => return None,
                }
                if i >= hi {
                    break;
                }
                start = i + 1;
                i += 1;
            } else {
                i = next(toks, i, hi);
            }
        }
        let first = self.arena.sels.len() as u32;
        for (comps, spec, pseudo) in &found {
            let start = self.arena.comps.len() as u32;
            self.arena.comps.extend_from_slice(comps);
            self.arena.sels.push(Selector { start, len: comps.len() as u32, spec: *spec, pseudo: *pseudo });
        }
        self.arena.lists.push((first, found.len() as u32));
        Some(self.arena.lists.len() as u32 - 1)
    }

    // 複合セレクタを結合子でつないだもの。out には照合する順（右から左）で入れる
    fn complex(
        &mut self,
        lo: usize,
        hi: usize,
        parent: u32,
        anchor: Option<Comp>,
        depth: u32,
        out: &mut Vec<Comp>,
    ) -> Option<(u32, u8)> {
        let toks = &self.tk.toks;
        let (lo, hi) = trim(toks, lo, hi);
        if lo >= hi {
            return None;
        }
        let mut seq: Vec<Comp> = Vec::new(); // 書かれた順
        let mut compounds: Vec<Compound> = Vec::new();
        let mut spec = 0;
        let mut pseudo = 0u8;
        let mut has_parent_ref = false;
        self.saw_scope &= depth > 0;
        self.saw_amp &= depth > 0;
        let mut i = lo;
        let mut comb = Comb::Descendant;
        let mut split = false;
        // 結合子で始まる（相対セレクタ）なら、基準の要素から始める
        let leading = self.combinator(&mut i, hi);
        if let Some(c) = leading {
            let anchor = anchor?;
            compounds.push(Compound { start: 0, comb: Comb::Descendant });
            seq.push(anchor);
            has_parent_ref = true;
            comb = c;
            i = skip_ws(toks, i, hi);
        }
        loop {
            if pseudo != 0 || split {
                return None; // 擬似要素の後には続けられない
            }
            compounds.push(Compound { start: seq.len(), comb });
            let (s, p, amp) = self.compound(&mut i, hi, parent, depth, &mut seq)?;
            if let Some((start, comb)) = self.split.take() {
                compounds.push(Compound { start, comb });
                split = true;
            }
            spec = add_spec(spec, s);
            pseudo = p;
            has_parent_ref |= amp;
            let had_ws = i < hi && toks[i].kind == Tk::Whitespace;
            i = skip_ws(toks, i, hi);
            if i >= hi {
                break;
            }
            comb = match self.combinator(&mut i, hi) {
                Some(c) => c,
                None if had_ws => Comb::Descendant,
                None => return None,
            };
            i = skip_ws(toks, i, hi);
            if i >= hi {
                return None;
            }
        }
        // @scope の中では、:scope を書いたものも基準の要素を参照している
        has_parent_ref |= depth == 0 && (self.saw_amp || self.scoped != NO_LIST && parent == self.scoped && self.saw_scope);
        // 入れ子の規則で親を参照していなければ、親の子孫として扱う。:has() の中は基準の要素の子孫
        if !has_parent_ref {
            if let Some(a) = anchor {
                if let Comp::Is(list) = a {
                    spec = add_spec(spec, self.arena.max_spec(list));
                }
                for c in &mut compounds {
                    c.start += 1;
                }
                compounds[0].comb = Comb::Descendant;
                compounds.insert(0, Compound { start: 0, comb: Comb::Descendant });
                seq.insert(0, a);
            }
        } else if leading.is_some()
            && let Some(Comp::Is(list)) = anchor
        {
            spec = add_spec(spec, self.arena.max_spec(list));
        }
        let retries = compounds.iter().skip(1).filter(|c| matches!(c.comb, Comb::Descendant | Comb::Later)).count();
        if seq.len() > MAX_COMPS || retries > MAX_RETRY {
            return None;
        }
        for k in (0..compounds.len()).rev() {
            let end = compounds.get(k + 1).map_or(seq.len(), |c| c.start);
            out.extend_from_slice(&seq[compounds[k].start..end]);
            if k > 0 {
                out.push(Comp::Comb(compounds[k].comb));
            }
        }
        Some((spec, pseudo))
    }

    fn combinator(&self, i: &mut usize, hi: usize) -> Option<Comb> {
        let t = self.tk.toks.get(*i).filter(|_| *i < hi)?;
        let c = if t.is_delim(b'>') {
            Comb::Child
        } else if t.is_delim(b'+') {
            Comb::Next
        } else if t.is_delim(b'~') {
            Comb::Later
        } else {
            return None;
        };
        *i += 1;
        Some(c)
    }

    // 複合セレクタ 1 つ。(詳細度, 擬似要素, & を含むか)
    fn compound(
        &mut self,
        i: &mut usize,
        hi: usize,
        parent: u32,
        depth: u32,
        out: &mut Vec<Comp>,
    ) -> Option<(u32, u8, bool)> {
        let start = out.len();
        let mut spec = 0;
        let mut pseudo = 0u8;
        let mut amp = false;
        let mut split: Option<(usize, Comb)> = None;
        // 型セレクタ（名前空間つきを含む）
        let toks = &self.tk.toks;
        let is_name = |k: usize| k < hi && (toks[k].kind == Tk::Ident || toks[k].is_delim(b'*'));
        let bar = |k: usize| k < hi && toks[k].is_delim(b'|') && !(k + 1 < hi && toks[k + 1].is_delim(b'|'));
        let mut ns: Option<u8> = None; // None は指定なし
        let mut any_ns = false;
        let mut name_at = None;
        if is_name(*i) && bar(*i + 1) && is_name(*i + 2) {
            if toks[*i].kind == Tk::Ident {
                let prefix = self.intern(self.text(*i));
                ns = Some(self.ns.prefixes.iter().find(|p| p.0 == prefix)?.1);
            } else {
                any_ns = true;
            }
            name_at = Some(*i + 2);
            *i += 3;
        } else if bar(*i) && is_name(*i + 1) {
            ns = Some(3);
            name_at = Some(*i + 1);
            *i += 2;
        } else if is_name(*i) {
            name_at = Some(*i);
            *i += 1;
        }
        if let Some(n) = name_at {
            if ns.is_none() && !any_ns {
                ns = self.ns.default;
            }
            if let Some(ns) = ns {
                out.push(Comp::Ns(ns));
            }
            if toks[n].kind == Tk::Ident {
                let (lower, exact) = self.names(n);
                out.push(Comp::Tag { lower, exact });
                spec += SPEC_TYPE;
            }
        }
        let had_type = name_at.is_some();
        while let Some(t) = self.tk.toks.get(*i).filter(|_| *i < hi).copied() {
            match t.kind {
                Tk::Hash if t.flags & F_ID != 0 => {
                    let a = self.intern(self.text(*i));
                    out.push(Comp::Id(a));
                    spec = add_spec(spec, SPEC_ID);
                    *i += 1;
                }
                Tk::Delim if t.is_delim(b'.') && *i + 1 < hi && self.tk.toks[*i + 1].kind == Tk::Ident => {
                    let a = self.intern(self.text(*i + 1));
                    out.push(Comp::Class(a));
                    spec = add_spec(spec, SPEC_CLASS);
                    *i += 2;
                }
                Tk::Delim if t.is_delim(b'&') => {
                    out.push(if parent == NO_LIST || parent == self.scoped { Comp::Scope } else { Comp::Is(parent) });
                    if parent != NO_LIST {
                        spec = add_spec(spec, self.arena.max_spec(parent));
                    }
                    amp = true;
                    self.saw_amp = true;
                    *i += 1;
                }
                Tk::LBracket => {
                    let close = (t.c as usize).min(hi);
                    out.push(self.attribute(*i + 1, close)?);
                    spec = add_spec(spec, SPEC_CLASS);
                    *i = close + 1;
                }
                Tk::Colon => {
                    let double = *i + 1 < hi && self.tk.toks[*i + 1].kind == Tk::Colon;
                    let n = *i + if double { 2 } else { 1 };
                    let nt = self.tk.toks.get(n).filter(|_| n < hi).copied()?;
                    let name = lower_atom(self.text(n));
                    let close = (nt.c as usize).min(hi);
                    let after = if nt.kind == Tk::Function { close + 1 } else { n + 1 };
                    if !matches!(nt.kind, Tk::Ident | Tk::Function) {
                        return None;
                    }
                    // コロン 1 つでも擬似要素になる古い書き方
                    let legacy =
                        nt.kind == Tk::Ident && matches!(name, k::BEFORE | k::AFTER | k::FIRST_LINE | k::FIRST_LETTER);
                    if double && nt.kind == Tk::Function && matches!(name, k::SLOTTED | k::PART) {
                        if pseudo != 0 || split.is_some() {
                            return None;
                        }
                        let (mut a, b) = trim(&self.tk.toks, n + 1, close);
                        if name == k::SLOTTED {
                            split = Some((out.len(), Comb::Slot));
                            let (s, p, _) = self.compound(&mut a, b, parent, depth + 1, out)?;
                            if a != b || p != 0 || self.split.take().is_some() || depth > MAX_NESTING {
                                return None;
                            }
                            spec = add_spec(spec, add_spec(s, SPEC_TYPE));
                        } else {
                            split = Some((out.len(), Comb::Part));
                            while a < b {
                                if self.tk.toks[a].kind != Tk::Ident {
                                    return None;
                                }
                                let id = self.texts.add(self.text(a));
                                out.push(Comp::Part(id));
                                a = skip_ws(&self.tk.toks, a + 1, b);
                            }
                            if split.is_some_and(|s| s.0 == out.len()) {
                                return None;
                            }
                            spec = add_spec(spec, SPEC_TYPE);
                        }
                    } else if double || legacy {
                        // :not() や :is() の中には書けない
                        if pseudo != 0 || depth > 0 {
                            return None;
                        }
                        pseudo = self.pseudo_element(n, name)? as u8;
                        spec = add_spec(spec, SPEC_TYPE);
                    } else if pseudo != 0 {
                        // 擬似要素の後の擬似クラス（::before:hover など）は当てはまらないものとして扱う
                        self.pseudo_class(n, name, nt.kind == Tk::Function, close, parent, depth, &mut Vec::new())?;
                        out.push(Comp::Pc(Pc::Never));
                    } else {
                        let s = self.pseudo_class(n, name, nt.kind == Tk::Function, close, parent, depth, out)?;
                        spec = add_spec(spec, s);
                    }
                    *i = after;
                }
                _ => break,
            }
        }
        if out.len() == start && !had_type && pseudo == 0 && split.is_none() {
            return None;
        }
        self.split = split;
        Some((spec, pseudo, amp))
    }

    fn attribute(&mut self, lo: usize, hi: usize) -> Option<Comp> {
        let toks = &self.tk.toks;
        let mut i = skip_ws(toks, lo, hi);
        // 名前空間の接頭辞（*| や |）は読み飛ばす
        if i < hi && toks[i].is_delim(b'*') && i + 1 < hi && toks[i + 1].is_delim(b'|') {
            i += 2;
        } else if i < hi && toks[i].is_delim(b'|') && !(i + 1 < hi && toks[i + 1].is_delim(b'=')) {
            i += 1;
        } else if i + 2 < hi && toks[i].kind == Tk::Ident && toks[i + 1].is_delim(b'|') && toks[i + 2].kind == Tk::Ident
        {
            i += 2;
        }
        if i >= hi || toks[i].kind != Tk::Ident {
            return None;
        }
        let (lower, exact) = self.names(i);
        i = skip_ws(toks, i + 1, hi);
        if i >= hi {
            return Some(Comp::Attr { lower, exact, op: AttrOp::Exists, insensitive: None, value: 0 });
        }
        let op = if toks[i].is_delim(b'=') {
            i += 1;
            AttrOp::Equals
        } else if i + 1 < hi && toks[i + 1].is_delim(b'=') && toks[i].kind == Tk::Delim {
            let op = match toks[i].a as u8 {
                b'~' => AttrOp::Includes,
                b'|' => AttrOp::DashMatch,
                b'^' => AttrOp::Prefix,
                b'$' => AttrOp::Suffix,
                b'*' => AttrOp::Substring,
                _ => return None,
            };
            i += 2;
            op
        } else {
            return None;
        };
        i = skip_ws(toks, i, hi);
        if i >= hi || !matches!(toks[i].kind, Tk::Ident | Tk::String) {
            return None;
        }
        let value = self.texts.add(self.tk.text(self.src, &toks[i]));
        i = skip_ws(toks, i + 1, hi);
        let mut insensitive = None;
        if i < hi {
            if toks[i].kind != Tk::Ident {
                return None;
            }
            insensitive = match self.text(i) {
                "i" | "I" => Some(true),
                "s" | "S" => Some(false),
                _ => return None,
            };
            if skip_ws(toks, i + 1, hi) != hi {
                return None;
            }
        }
        Some(Comp::Attr { lower, exact, op, insensitive, value })
    }

    fn pseudo_element(&mut self, n: usize, name: Atom) -> Option<Pseudo> {
        let t = self.tk.toks[n];
        if t.kind == Tk::Function {
            // 引数つき（::highlight() など）は、スタイルを計算しない
            return matches!(
                name,
                k::HIGHLIGHT
                    | k::CUE
                    | k::VIEW_TRANSITION_GROUP
                    | k::VIEW_TRANSITION_IMAGE_PAIR
                    | k::VIEW_TRANSITION_OLD
                    | k::VIEW_TRANSITION_NEW
            )
            .then_some(Pseudo::Other);
        }
        Some(match name {
            k::BEFORE => Pseudo::Before,
            k::AFTER => Pseudo::After,
            k::MARKER => Pseudo::Marker,
            k::FIRST_LINE => Pseudo::FirstLine,
            k::FIRST_LETTER => Pseudo::FirstLetter,
            k::PLACEHOLDER => Pseudo::Placeholder,
            k::SELECTION => Pseudo::Selection,
            k::BACKDROP => Pseudo::Backdrop,
            k::FILE_SELECTOR_BUTTON => Pseudo::FileSelectorButton,
            k::CUE
            | k::TARGET_TEXT
            | k::SPELLING_ERROR
            | k::GRAMMAR_ERROR
            | k::VIEW_TRANSITION
            | k::DETAILS_CONTENT
            | k::CHECKMARK
            | k::PICKER_ICON => Pseudo::Other,
            _ if self.text(n).eq_ignore_ascii_case("-webkit-scrollbar") => Pseudo::Scrollbar,
            // 互換のため、-webkit- で始まる擬似要素はどれも受け付ける（当てはまるものはない）
            _ if self.text(n).get(..8).is_some_and(|p| p.eq_ignore_ascii_case("-webkit-")) => Pseudo::Other,
            _ => return None,
        })
    }

    // 擬似クラス。out に足して、詳細度を返す
    #[allow(clippy::too_many_arguments)]
    fn pseudo_class(
        &mut self,
        n: usize,
        name: Atom,
        function: bool,
        close: usize,
        parent: u32,
        depth: u32,
        out: &mut Vec<Comp>,
    ) -> Option<u32> {
        let mut spec = SPEC_CLASS;
        if function {
            let (lo, hi) = (n + 1, close);
            match name {
                k::IS | k::MATCHES | k::_WEBKIT_ANY | k::_MOZ_ANY | k::WHERE => {
                    let list = self.list(lo, hi, parent, None, true, depth + 1)?;
                    spec = if name == k::WHERE { 0 } else { self.arena.max_spec(list) };
                    out.push(Comp::Is(list));
                }
                k::NOT => {
                    let list = self.list(lo, hi, parent, None, false, depth + 1)?;
                    spec = self.arena.max_spec(list);
                    out.push(Comp::Not(list));
                }
                k::HAS => {
                    let list = self.list(lo, hi, parent, Some(Comp::Scope), false, depth + 1)?;
                    spec = self.arena.max_spec(list);
                    out.push(Comp::Has(list));
                }
                k::NTH_CHILD | k::NTH_LAST_CHILD | k::NTH_OF_TYPE | k::NTH_LAST_OF_TYPE => {
                    let toks = &self.tk.toks;
                    let kind = match name {
                        k::NTH_CHILD => NthKind::Child,
                        k::NTH_LAST_CHILD => NthKind::LastChild,
                        k::NTH_OF_TYPE => NthKind::OfType,
                        _ => NthKind::LastOfType,
                    };
                    // 「of セレクタ」を分ける
                    let mut of_at = None;
                    for (j, t) in toks.iter().enumerate().take(hi).skip(lo) {
                        if t.kind == Tk::Ident && self.text(j).eq_ignore_ascii_case("of") {
                            of_at = Some(j);
                            break;
                        }
                    }
                    let (a, b) = parse_anb(self.src, self.tk, lo, of_at.unwrap_or(hi))?;
                    let mut of = NO_LIST;
                    if let Some(j) = of_at {
                        if !matches!(kind, NthKind::Child | NthKind::LastChild) {
                            return None;
                        }
                        of = self.list(j + 1, hi, parent, None, false, depth + 1)?;
                        spec = add_spec(spec, self.arena.max_spec(of));
                    }
                    out.push(Comp::Nth { kind, a, b, of });
                }
                k::LANG => {
                    let toks = &self.tk.toks;
                    let i = skip_ws(toks, lo, hi);
                    if i >= hi || !matches!(toks[i].kind, Tk::Ident | Tk::String) {
                        return None;
                    }
                    let id = self.texts.add(self.tk.text(self.src, &toks[i]));
                    out.push(Comp::Lang(id));
                }
                k::DIR => {
                    let toks = &self.tk.toks;
                    let (lo, hi) = trim(toks, lo, hi);
                    if lo + 1 != hi || toks[lo].kind != Tk::Ident {
                        return None;
                    }
                    out.push(match lower_atom(self.text(lo)) {
                        k::LTR => Comp::Dir(false),
                        k::RTL => Comp::Dir(true),
                        _ => Comp::Pc(Pc::Never),
                    });
                }
                k::STATE => {
                    let toks = &self.tk.toks;
                    let (lo, hi) = trim(toks, lo, hi);
                    if lo + 1 != hi || toks[lo].kind != Tk::Ident {
                        return None;
                    }
                    let id = self.texts.add(self.tk.text(self.src, &toks[lo]));
                    out.push(Comp::State(id));
                }
                k::HOST | k::HOST_CONTEXT => {
                    let list = self.list(lo, hi, parent, None, false, depth + 1)?;
                    spec = add_spec(spec, self.arena.max_spec(list));
                    out.push(if name == k::HOST { Comp::Host(list) } else { Comp::HostContext(list) });
                }
                k::CURRENT => out.push(Comp::Pc(Pc::Never)),
                _ => return None,
            }
            return Some(spec);
        }
        out.push(match name {
            k::ROOT => Comp::Pc(Pc::Root),
            k::EMPTY => Comp::Pc(Pc::Empty),
            k::FIRST_CHILD => Comp::Pc(Pc::FirstChild),
            k::LAST_CHILD => Comp::Pc(Pc::LastChild),
            k::ONLY_CHILD => Comp::Pc(Pc::OnlyChild),
            k::FIRST_OF_TYPE => Comp::Pc(Pc::FirstOfType),
            k::LAST_OF_TYPE => Comp::Pc(Pc::LastOfType),
            k::ONLY_OF_TYPE => Comp::Pc(Pc::OnlyOfType),
            k::LINK => Comp::Pc(Pc::Link),
            k::ANY_LINK | k::_WEBKIT_ANY_LINK | k::_MOZ_ANY_LINK => Comp::Pc(Pc::AnyLink),
            k::HOVER => Comp::Pc(Pc::Hover),
            k::ACTIVE => Comp::Pc(Pc::Active),
            k::FOCUS => Comp::Pc(Pc::Focus),
            k::FOCUS_VISIBLE => Comp::Pc(Pc::FocusVisible),
            k::FOCUS_WITHIN => Comp::Pc(Pc::FocusWithin),
            k::TARGET => Comp::Pc(Pc::Target),
            k::ENABLED => Comp::Pc(Pc::Enabled),
            k::DISABLED => Comp::Pc(Pc::Disabled),
            k::CHECKED => Comp::Pc(Pc::Checked),
            k::REQUIRED => Comp::Pc(Pc::Required),
            k::OPTIONAL => Comp::Pc(Pc::Optional),
            k::READ_ONLY | k::_MOZ_READ_ONLY => Comp::Pc(Pc::ReadOnly),
            k::READ_WRITE | k::_MOZ_READ_WRITE => Comp::Pc(Pc::ReadWrite),
            k::PLACEHOLDER_SHOWN => Comp::Pc(Pc::PlaceholderShown),
            k::DEFINED => Comp::Pc(Pc::Defined),
            k::VALID => Comp::Pc(Pc::Valid),
            k::INVALID => Comp::Pc(Pc::Invalid),
            k::USER_VALID => Comp::Pc(Pc::UserValid),
            k::USER_INVALID => Comp::Pc(Pc::UserInvalid),
            k::IN_RANGE => Comp::Pc(Pc::InRange),
            k::OUT_OF_RANGE => Comp::Pc(Pc::OutOfRange),
            k::INDETERMINATE => Comp::Pc(Pc::Indeterminate),
            k::DEFAULT => Comp::Pc(Pc::Default),
            k::AUTOFILL | k::_WEBKIT_AUTOFILL => Comp::Pc(Pc::Autofill),
            k::MODAL => Comp::Pc(Pc::Modal),
            k::OPEN => Comp::Pc(Pc::Open),
            k::POPOVER_OPEN => Comp::Pc(Pc::PopoverOpen),
            k::PLAYING => Comp::Pc(Pc::Playing),
            k::PAUSED => Comp::Pc(Pc::Paused),
            k::SEEKING => Comp::Pc(Pc::Seeking),
            k::BUFFERING => Comp::Pc(Pc::Buffering),
            k::STALLED => Comp::Pc(Pc::Stalled),
            k::MUTED => Comp::Pc(Pc::Muted),
            k::VOLUME_LOCKED => Comp::Pc(Pc::VolumeLocked),
            k::FULLSCREEN => Comp::Pc(Pc::Fullscreen),
            k::PICTURE_IN_PICTURE => Comp::Pc(Pc::PictureInPicture),
            k::SCOPE => {
                self.saw_scope = true;
                Comp::Scope
            }
            k::HOST => Comp::Host(NO_LIST),
            // 状態を持たないので、決して当てはまらない
            k::VISITED
            | k::TARGET_WITHIN
            | k::LOCAL_LINK
            | k::BLANK
            | k::CURRENT
            | k::PAST
            | k::FUTURE
            | k::ACTIVE_VIEW_TRANSITION => Comp::Pc(Pc::Never),
            _ => return None,
        });
        Some(spec)
    }
}

// ---- 照合 ----

/// 要素ごとの下ごしらえ（ノード番号で引く）
#[derive(Clone, Copy, Default)]
pub(crate) struct ElemInfo {
    /// 要素の名前（スタイルシート側のアトム。該当がなければ u32::MAX）
    pub tag: u32,
    pub id: u32,
    pub class_start: u32,
    pub class_count: u16,
    pub flags: u16,
}

pub(crate) const E_ELEMENT: u16 = 1;
pub(crate) const E_HTML: u16 = 2;
pub(crate) const E_LINK: u16 = 4;
pub(crate) const E_HOVER: u16 = 8;
pub(crate) const E_ACTIVE: u16 = 16;
pub(crate) const E_FOCUS: u16 = 32;
pub(crate) const E_FOCUS_WITHIN: u16 = 64;
pub(crate) const E_TARGET: u16 = 128;
pub(crate) const E_SVG: u16 = 256;
pub(crate) const E_MATHML: u16 = 512;
pub(crate) const E_ROOT: u16 = 1024;
pub(crate) const E_FIRST: u16 = 2048; // 最初の子要素
pub(crate) const E_LAST: u16 = 4096; // 最後の子要素

/// 照合が、対象の要素そのものの何に頼ったか（兄弟とスタイルを共有できるかの判断に使う）。
/// 祖先について調べたことは、兄弟どうしで同じになるので数えない。
/// 状態（:hover など）と、最初・最後の子かどうかは、要素の印（flags）の比較で分かるので数えない
pub(crate) const DEP_SIBLING: u32 = 1; // 兄弟の中の位置や、兄弟の中身
pub(crate) const DEP_CHILDREN: u32 = 2; // 子や子孫
/// 祖先について、その兄弟や子を調べた（兄弟どうしでは同じだが、ほかの場所の同じ形の要素とは違いうる）
pub(crate) const DEP_ANCESTOR: u32 = 4;

// HTML の文書で、値の大文字小文字を区別しない属性
fn insensitive_attr(name: Atom) -> bool {
    matches!(
        name,
        k::ACCEPT
            | k::ACCEPT_CHARSET
            | k::ALIGN
            | k::ALINK
            | k::AXIS
            | k::BGCOLOR
            | k::CHARSET
            | k::CHECKED
            | k::CLEAR
            | k::CODETYPE
            | k::COLOR
            | k::COMPACT
            | k::DECLARE
            | k::DEFER
            | k::DIR
            | k::DIRECTION
            | k::DISABLED
            | k::ENCTYPE
            | k::FACE
            | k::FRAME
            | k::HREFLANG
            | k::HTTP_EQUIV
            | k::LANG
            | k::LANGUAGE
            | k::LINK
            | k::MEDIA
            | k::METHOD
            | k::MULTIPLE
            | k::NOHREF
            | k::NORESIZE
            | k::NOSHADE
            | k::NOWRAP
            | k::READONLY
            | k::REL
            | k::REV
            | k::RULES
            | k::SCOPE
            | k::SCROLLING
            | k::SELECTED
            | k::SHAPE
            | k::TARGET
            | k::TEXT
            | k::TYPE
            | k::VALIGN
            | k::VALUETYPE
            | k::VLINK
    )
}

/// 要素ごとの下ごしらえの引き先
pub(crate) enum Info<'a> {
    /// 全ノード分を前もって作ってある
    Dense { info: &'a [ElemInfo], classes: &'a [u32] },
    /// 必要になった要素だけ、その場で作る（セレクタの問い合わせ用。アトムは文書のもの）
    Lazy(&'a Lazy<'a>),
}

impl Info<'_> {
    #[inline(always)]
    fn get(&self, n: u32) -> ElemInfo {
        match self {
            Info::Dense { info, .. } => info[n as usize],
            Info::Lazy(l) => l.get(n),
        }
    }

    #[inline(always)]
    fn has_class(&self, i: &ElemInfo, a: u32) -> bool {
        let (s, n) = (i.class_start as usize, i.class_count as usize);
        match self {
            Info::Dense { classes, .. } => classes[s..s + n].contains(&a),
            Info::Lazy(l) => l.pool.borrow()[s..s + n].contains(&a),
        }
    }
}

pub(crate) struct Lazy<'a> {
    doc: &'a Document,
    root: u32,
    // 1 要素だけで済むことが多い。最初の 1 件は木を確保せずに持つ。
    first: Cell<Option<(u32, ElemInfo)>>,
    map: RefCell<BTreeMap<u32, ElemInfo>>,
    /// 文書の要素の多くを見たら、番号で引く表に移す（flags が 0 ならまだ作っていない）
    dense: RefCell<Vec<ElemInfo>>,
    pool: RefCell<Vec<u32>>,
}

/// 見た要素がノードの数のこの割合（分の 1）を超えたら、文書の大きさの表を作る。
/// 表を作る手間は、見た要素の数に見合う分で収まる（closest などが大きな文書で遅くならない）
const SPARSE: usize = 64;

impl<'a> Lazy<'a> {
    pub fn new(doc: &'a Document) -> Lazy<'a> {
        let mut root = NONE;
        for c in doc.children(doc.root()) {
            if doc.kind(c) == NodeKind::Element {
                root = c.index() as u32;
                break;
            }
        }
        Lazy { doc, root, first: Cell::new(None), map: RefCell::new(BTreeMap::new()), dense: RefCell::new(Vec::new()), pool: RefCell::new(Vec::new()) }
    }

    pub fn root(&self) -> u32 {
        self.root
    }

    /// 要素名・クラス・id は、要素の情報を作らずに DOM の文字列と比べる
    fn plain(&self, c: &Comp, n: u32) -> bool {
        let doc = self.doc;
        let id = NodeId(n);
        if doc.kind(id) != NodeKind::Element {
            return false;
        }
        let name = |a: Atom| doc.atoms().name(a);
        match *c {
            Comp::Tag { lower, exact } => doc.tag(id) == if doc.namespace(id) == Namespace::Html { lower } else { exact },
            Comp::Class(a) => doc.attrs(id).iter().any(|x| x.name == k::CLASS && doc.attr_value(x).split_ascii_whitespace().any(|c| c == name(a))),
            Comp::Id(a) => doc.attrs(id).iter().rev().find(|x| x.name == k::ID).is_some_and(|x| doc.attr_value(x) == name(a)),
            _ => false,
        }
    }

    /// 要素の情報のうち、名前と名前空間だけ
    #[inline(always)]
    fn kind(&self, n: u32) -> ElemInfo {
        let (doc, id) = (self.doc, NodeId(n));
        if doc.kind(id) != NodeKind::Element {
            return ElemInfo::default();
        }
        let ns = match doc.namespace(id) {
            Namespace::Html => E_HTML,
            Namespace::Svg => E_SVG,
            Namespace::MathMl => E_MATHML,
            Namespace::Other => 0,
        };
        ElemInfo { tag: doc.tag(id).as_u32(), flags: E_ELEMENT | ns, ..ElemInfo::default() }
    }

    /// 作ってある要素の情報
    #[inline(always)]
    fn cached(&self, n: u32) -> Option<ElemInfo> {
        let dense = self.dense.borrow();
        if !dense.is_empty() {
            return Some(dense[n as usize]).filter(|e| e.flags != 0);
        }
        let (key, info) = self.first.get()?;
        if key == n { Some(info) } else { self.map.borrow().get(&n).copied() }
    }

    fn get(&self, n: u32) -> ElemInfo {
        // 多くの要素を見るとき、ここが最も通る
        let many = !self.dense.borrow().is_empty();
        if many {
            let e = self.dense.borrow()[n as usize];
            if e.flags != 0 {
                return e;
            }
        } else if let Some(e) = self.cached(n) {
            return e;
        }
        let doc = self.doc;
        let id = NodeId(n);
        let mut e = self.kind(n);
        if doc.kind(id) == NodeKind::Element {
            let tag = doc.tag(id);
            if n == self.root {
                e.flags |= E_ROOT;
            }
            let atoms = doc.atoms();
            let mut pool = self.pool.borrow_mut();
            e.class_start = pool.len() as u32;
            for a in doc.attrs(id) {
                match a.name {
                    k::ID => e.id = atoms.get(doc.attr_value(a)).map_or(0, |a| a.as_u32()),
                    k::CLASS => {
                        for c in doc.attr_value(a).split_ascii_whitespace() {
                            if let Some(a) = atoms.get(c)
                                && e.class_count < u16::MAX
                            {
                                pool.push(a.as_u32());
                                e.class_count += 1;
                            }
                        }
                    }
                    k::HREF if matches!(tag, k::A | k::AREA) && e.flags & E_HTML != 0 => e.flags |= E_LINK,
                    _ => {}
                }
            }
            let is_el = |c: Option<NodeId>| c.is_some_and(|c| doc.kind(c) == NodeKind::Element);
            let (mut p, mut q) = (doc.prev_sibling(id), doc.next_sibling(id));
            while p.is_some() && !is_el(p) {
                p = doc.prev_sibling(p.unwrap_or(id));
            }
            while q.is_some() && !is_el(q) {
                q = doc.next_sibling(q.unwrap_or(id));
            }
            if p.is_none() {
                e.flags |= E_FIRST;
            }
            if q.is_none() {
                e.flags |= E_LAST;
            }
        }
        if many {
            self.dense.borrow_mut()[n as usize] = e;
        } else if self.first.get().is_none() {
            self.first.set(Some((n, e)));
        } else {
            let mut map = self.map.borrow_mut();
            map.insert(n, e);
            if map.len() > 32.max(doc.len() / SPARSE) {
                let mut dense = alloc::vec![ElemInfo::default(); doc.len()];
                for (n, e) in core::mem::take(&mut *map).into_iter().chain(self.first.get()) {
                    dense[n as usize] = e;
                }
                *self.dense.borrow_mut() = dense;
            }
        }
        e
    }
}

pub(crate) struct Matcher<'a> {
    pub doc: &'a Document,
    pub info: Info<'a>,
    /// true なら、文書側のアトムをそのままスタイルシート側のアトムとして扱う（`xlat` を使わない）
    pub identity: bool,
    pub sel: &'a Selectors,
    pub texts: &'a Texts,
    /// 文書側の（実行時に登録された）アトム → スタイルシート側のアトム
    pub xlat: &'a [u32],
    pub root: u32,
    /// いまスタイルを決めている要素
    pub subject: u32,
    /// 規則を持つ木が shadow の中なら、その host（:host が指すもの）
    pub host: u32,
    /// ::slotted() の slot、::part() の host
    pub via: u32,
    /// subject の part 属性の名前（外へ出した名前に直したもの）
    pub parts: &'a [&'a str],
    pub deps: u32,
    cache: &'a mut MatchCache,
}

// 兄弟の中の位置を数える条件: (親, 要素名と名前空間（種類を問わないなら NONE と 0）, 条件のセレクタの並び)
type NthKey = (u32, u32, u16, u32);

/// 照合の途中結果を、要素をまたいで覚えておく場所。要素を文書順に照合すると、兄弟の数に比例する探索が毎回は起きなくなる
pub(crate) struct MatchCache {
    /// false なら何も覚えない（検証用）
    pub enabled: bool,
    // 前から何番目か: (条件, ノード, 番号)
    index: [(NthKey, u32, u32); NTH_SLOTS],
    index_at: usize,
    // 条件に合う兄弟の総数
    total: [(NthKey, u32); NTH_SLOTS],
    total_at: usize,
    // 後続兄弟結合子（~）: (結合子の次の位置, そのノードから前の兄弟はどれも当てはまらなかった)
    later: [(u32, u32); LATER_SLOTS],
    // :has(~ …): (セレクタの位置, 親, そのノードから後ろの兄弟はどれも当てはまらなかった)
    has_later: [(u32, u32, u32); HAS_SLOTS],
    // :has(~ …): (セレクタの位置, 当てはまった起点, 見つかった場所の兄弟)
    has_found: [(u32, u32, u32); HAS_SLOTS],
    // :has(子孫): (セレクタの位置, 子孫に見つからなかった要素, そのうち最後に聞かれたもの)
    has_under: [(u32, u32, u32); HAS_SLOTS],
    /// Some なら、:has() の結果をすべて覚える
    pub has_log: Option<HasLog>,
}

/// 調べた :has() の結果。差分更新で、結果の変わった起点だけを探すために使う
#[derive(Default)]
pub(crate) struct HasLog {
    /// 今回の計算の番号。文書はその間変わらないので、同じ番号の結果はそのまま使える
    pass: u32,
    /// (起点, 引数のセレクタの一覧) ごとの (番号, 起点を host として調べたか, 結果)
    map: alloc::collections::BTreeMap<(u32, u32), (u32, bool, bool)>,
}

impl HasLog {
    pub fn next_pass(&mut self) {
        self.pass = self.pass.wrapping_add(1);
    }
}

const NTH_SLOTS: usize = 8;
const LATER_SLOTS: usize = 64;
const HAS_SLOTS: usize = 16;

impl MatchCache {
    pub fn new() -> MatchCache {
        MatchCache {
            enabled: true,
            index: [((NONE, NONE, 0, NONE), NONE, 0); NTH_SLOTS],
            index_at: 0,
            total: [((NONE, NONE, 0, NONE), 0); NTH_SLOTS],
            total_at: 0,
            later: [(NONE, NONE); LATER_SLOTS],
            has_later: [(NONE, NONE, NONE); HAS_SLOTS],
            has_found: [(NONE, NONE, NONE); HAS_SLOTS],
            has_under: [(NONE, NONE, NONE); HAS_SLOTS],
            has_log: None,
        }
    }
}

#[derive(Clone, Copy)]
enum Axis {
    Ancestor,
    Sibling,
}

impl<'a> Matcher<'a> {
    #[allow(clippy::too_many_arguments)]
    pub fn new(
        doc: &'a Document,
        info: Info<'a>,
        sel: &'a Selectors,
        texts: &'a Texts,
        xlat: &'a [u32],
        root: u32,
        cache: &'a mut MatchCache,
    ) -> Matcher<'a> {
        Matcher { doc, info, identity: false, sel, texts, xlat, root, subject: NONE, host: NONE, via: NONE, parts: &[], deps: 0, cache }
    }

    #[inline]
    fn is_el(&self, n: u32) -> bool {
        n != NONE && self.info.get(n).flags & E_ELEMENT != 0
    }

    #[inline]
    pub fn parent(&self, n: u32) -> u32 {
        let p = self.doc.parent_of(n);
        if self.is_el(p) { p } else { NONE }
    }

    // 親。shadow の木の根なら、規則を持つ木の host（:host だけが当てはまる）
    #[inline]
    pub fn up(&self, n: u32) -> u32 {
        if n == self.host {
            return NONE;
        }
        let p = self.parent(n);
        if p == NONE && self.host != NONE && self.doc.parent_of(n) != NONE && self.doc.host_of(self.doc.parent_of(n)) == self.host {
            return self.host;
        }
        p
    }

    pub fn prev(&self, mut n: u32) -> u32 {
        loop {
            n = self.doc.prev_of(n);
            if n == NONE || self.is_el(n) {
                return n;
            }
        }
    }

    pub fn next(&self, mut n: u32) -> u32 {
        loop {
            n = self.doc.next_of(n);
            if n == NONE || self.is_el(n) {
                return n;
            }
        }
    }

    // 文書側の属性名を、スタイルシート側のアトムにする
    fn css_atom(&self, a: Atom) -> u32 {
        if a.is_static() || self.identity {
            a.as_u32()
        } else {
            self.xlat.get((a.as_u32() - crate::atoms_gen::STATIC_COUNT) as usize).copied().unwrap_or(u32::MAX)
        }
    }

    fn attr(&self, el: u32, name: Atom) -> Option<&'a str> {
        let doc = self.doc;
        doc.attrs_of(el).iter().find(|a| self.css_atom(a.name) == name.as_u32()).map(|a| doc.attr_value(a))
    }

    fn has_attr(&self, el: u32, name: Atom) -> bool {
        self.doc.attrs_of(el).iter().any(|a| a.name == name)
    }

    /// セレクタの並びのどれかが当てはまるか
    pub fn matches_list(&mut self, list: u32, el: u32, scope: u32) -> bool {
        let sel = self.sel;
        sel.list(list).iter().any(|s| s.pseudo == 0 && self.matches(sel.comps(s), s.start, el, scope))
    }

    /// セレクタ（照合順の要素の並び）が要素に当てはまるか。base は comps の先頭の、全体の中での位置
    #[inline]
    pub fn matches(&mut self, comps: &[Comp], base: u32, el: u32, scope: u32) -> bool {
        // ほとんどの候補は右端の複合セレクタで落ちるので、そこだけ先に確かめる
        let mut j = 0;
        while j < comps.len() {
            if let Comp::Comb(_) = comps[j] {
                return self.matches_from(comps, base, j, el, scope);
            }
            if !self.simple(&comps[j], el, scope) {
                return false;
            }
            j += 1;
        }
        true
    }

    // 右端の複合セレクタが当てはまった後の続き。first は最初の結合子の位置
    #[inline(never)]
    fn matches_from(&mut self, comps: &[Comp], base: u32, first: usize, el: u32, scope: u32) -> bool {
        // 子孫結合子と後続兄弟結合子では、候補を順に試す。やり直す位置を覚えておく（位置, いまの候補, 向き, 最初の候補）
        let mut retry: [(u32, u32, Axis, u32); MAX_RETRY] = [(0, 0, Axis::Ancestor, 0); MAX_RETRY];
        // ~ の左側が「このノードから前の兄弟では当てはまらない」と分かっているか。
        // :has() の中（scope あり）では、結果が起点の要素で変わるので使わない
        let use_cache = self.cache.enabled && scope == NONE;
        let mut depth = 0usize;
        let mut i = 0usize;
        let mut cur = el;
        let mut checked = Some(first);
        // 対象の要素から祖先へ上がったか（上がった後の兄弟関係は、対象の兄弟どうしで共通）
        let mut moved_up = el != self.subject;
        loop {
            // いまの要素で、複合セレクタ（次の結合子まで）を確かめる
            let mut ok = true;
            let mut j = i;
            if let Some(f) = checked.take() {
                j = f;
            } else if cur == self.host && matches!(comps.get(j), None | Some(Comp::Comb(_))) {
                ok = false; // host は * にも当てはまらない
            } else {
                while j < comps.len() {
                    if let Comp::Comb(_) = comps[j] {
                        break;
                    }
                    if !self.simple(&comps[j], cur, scope) {
                        ok = false;
                        break;
                    }
                    j += 1;
                }
            }
            if ok {
                if j >= comps.len() {
                    return true;
                }
                let Comp::Comb(c) = comps[j] else { return false };
                let mut next = match c {
                    Comb::Descendant | Comb::Child => {
                        moved_up = true;
                        self.up(cur)
                    }
                    Comb::Slot | Comb::Part => {
                        moved_up = true;
                        self.via
                    }
                    Comb::Next | Comb::Later => {
                        self.deps |= if moved_up { DEP_ANCESTOR } else { DEP_SIBLING };
                        self.prev(cur)
                    }
                };
                if c == Comb::Later && use_cache && next != NONE {
                    let at = base + j as u32 + 1;
                    if self.cache.later[at as usize % LATER_SLOTS] == (at, next) {
                        next = NONE;
                    }
                }
                if next != NONE {
                    match c {
                        Comb::Descendant | Comb::Later => {
                            if depth == retry.len() {
                                return false; // 結合子が多すぎる
                            }
                            let axis = if c == Comb::Descendant { Axis::Ancestor } else { Axis::Sibling };
                            retry[depth] = (j as u32 + 1, next, axis, next);
                            depth += 1;
                        }
                        _ => {}
                    }
                    i = j + 1;
                    cur = next;
                    continue;
                }
                // 進む先がない。子孫結合子で祖先が尽きたのなら、ほかの候補でも当てはまらない
                if matches!(c, Comb::Descendant | Comb::Child | Comb::Slot | Comb::Part) {
                    return false;
                }
                // 兄弟が尽きた: 祖先を選び直せる所まで戻る
                while depth > 0 && matches!(retry[depth - 1].2, Axis::Sibling) {
                    depth -= 1;
                }
            } else if i > 0 && comps[i - 1] == Comp::Comb(Comb::Child) {
                // 親が当てはまらなかった。兄弟を選び直しても親は同じなので、祖先の選び直しまで戻る
                while depth > 0 && matches!(retry[depth - 1].2, Axis::Sibling) {
                    depth -= 1;
                }
            }
            // 直近の選び直せる位置から、次の候補を試す
            loop {
                if depth == 0 {
                    return false;
                }
                let (at, node, axis, start) = retry[depth - 1];
                let mut next = match axis {
                    Axis::Ancestor => self.up(node),
                    Axis::Sibling => self.prev(node),
                };
                if matches!(axis, Axis::Sibling) && use_cache {
                    let slot = (base + at) as usize % LATER_SLOTS;
                    if next != NONE && self.cache.later[slot] == (base + at, next) {
                        next = NONE;
                    }
                    if next == NONE {
                        // 最初の候補から前の兄弟は、どれも当てはまらなかった
                        self.cache.later[slot] = (base + at, start);
                    }
                }
                if next == NONE {
                    if matches!(axis, Axis::Ancestor) {
                        return false;
                    }
                    depth -= 1;
                    while depth > 0 && matches!(retry[depth - 1].2, Axis::Sibling) {
                        depth -= 1;
                    }
                    continue;
                }
                retry[depth - 1].1 = next;
                i = at as usize;
                cur = next;
                break;
            }
        }
    }

    // 兄弟 n が、数える条件に合うか
    fn counted(&mut self, n: u32, key: NthKey, scope: u32) -> bool {
        let i = self.info.get(n);
        if key.1 != NONE && (i.tag != key.1 || i.flags & (E_HTML | E_SVG | E_MATHML) != key.2) {
            return false;
        }
        key.3 == NO_LIST || self.matches_list(key.3, n, scope)
    }

    // 兄弟の中で何番目か（1 始まり）。条件つきで数える。el は条件に合っていること
    fn sibling_index(&mut self, el: u32, kind: NthKind, of: u32, scope: u32) -> i32 {
        let from_end = matches!(kind, NthKind::LastChild | NthKind::LastOfType);
        let same_type = matches!(kind, NthKind::OfType | NthKind::LastOfType);
        let info = self.info.get(el);
        let ns = info.flags & (E_HTML | E_SVG | E_MATHML);
        let key: NthKey =
            (self.doc.parent_of(el), if same_type { info.tag } else { NONE }, if same_type { ns } else { 0 }, of);
        // 条件のセレクタが :has() の中にあると、結果が起点の要素で変わるので覚えない
        let cached = self.cache.enabled && (of == NO_LIST || scope == NONE);
        // 前からの番号。前に数えた兄弟に行き当たったら、そこからの続きにする
        let known = if cached { self.cache.index.iter().find(|e| e.0 == key).map(|e| (e.1, e.2)) } else { None };
        let mut index = 1u32;
        let mut n = el;
        loop {
            if let Some((node, i)) = known
                && n == node
            {
                // el 自身を数えた分（最初の 1）は、覚えていた番号に含まれている
                index = (index - 1).saturating_add(i);
                break;
            }
            n = self.prev(n);
            if n == NONE {
                break;
            }
            if self.counted(n, key, scope) {
                index += 1;
            }
        }
        if cached {
            let slot = match self.cache.index.iter().position(|e| e.0 == key) {
                Some(slot) => slot,
                None => {
                    self.cache.index_at = (self.cache.index_at + 1) % NTH_SLOTS;
                    self.cache.index_at
                }
            };
            self.cache.index[slot] = (key, el, index);
        }
        if !from_end {
            return index.min(i32::MAX as u32) as i32;
        }
        // 後ろからの番号は、条件に合う兄弟の総数から求める
        let known = if cached { self.cache.total.iter().find(|e| e.0 == key).map(|e| e.1) } else { None };
        let total = match known {
            Some(t) => t,
            None => {
                let mut total = index;
                let mut n = el;
                loop {
                    n = self.next(n);
                    if n == NONE {
                        break;
                    }
                    if self.counted(n, key, scope) {
                        total += 1;
                    }
                }
                if cached {
                    self.cache.total_at = (self.cache.total_at + 1) % NTH_SLOTS;
                    self.cache.total[self.cache.total_at] = (key, total);
                }
                total
            }
        };
        (total.saturating_sub(index) + 1).min(i32::MAX as u32) as i32
    }

    #[inline]
    fn simple(&mut self, c: &Comp, el: u32, scope: u32) -> bool {
        if el == self.host {
            return self.simple_host(c, el, scope);
        }
        // 祖先は何度も見るので、作ってある情報があればそれを使う。表があるほど多く見るときは、情報を作る方が速い
        if let Info::Lazy(l) = self.info
            && l.dense.borrow().is_empty()
            && l.cached(el).is_none()
        {
            match c {
                Comp::Tag { .. } | Comp::Class(_) | Comp::Id(_) => return l.plain(c, el),
                Comp::Attr { .. } | Comp::Ns(_) | Comp::Is(_) | Comp::Not(_) | Comp::Has(_) => return self.simple_slow(c, el, scope, l.kind(el)),
                _ => {}
            }
        }
        let info = self.info.get(el);
        match *c {
            Comp::Tag { lower, exact } => {
                info.tag == if info.flags & E_HTML != 0 { lower.as_u32() } else { exact.as_u32() }
            }
            Comp::Class(a) => self.info.has_class(&info, a.as_u32()),
            Comp::Id(a) => info.id == a.as_u32(),
            _ => self.simple_slow(c, el, scope, info),
        }
    }

    // host に当てはまるのは :host だけ（:is() と :not() の中身も同じ）
    fn simple_host(&mut self, c: &Comp, el: u32, scope: u32) -> bool {
        match *c {
            Comp::Host(list) => list == NO_LIST || self.outside(|m| m.matches_list(list, el, scope)),
            Comp::HostContext(list) => self.outside(|m| {
                let mut n = el;
                while n != NONE {
                    if m.is_el(n) && m.matches_list(list, n, scope) {
                        return true;
                    }
                    n = m.doc.including_parent(n);
                }
                false
            }),
            Comp::Is(list) => self.matches_list(list, el, scope),
            Comp::Not(list) => {
                let sel = self.sel;
                // host に当てはまりうるものだけの :not() に限る
                sel.list(list).iter().all(|s| sel.comps(s).iter().any(|c| matches!(c, Comp::Host(_) | Comp::HostContext(_))))
                    && !self.matches_list(list, el, scope)
            }
            Comp::Has(list) => self.has(list, el),
            Comp::Scope => el == scope,
            _ => false,
        }
    }

    // :host() の引数は、host をふつうの要素として照合する
    fn outside(&mut self, f: impl FnOnce(&mut Self) -> bool) -> bool {
        let host = core::mem::replace(&mut self.host, NONE);
        let r = f(self);
        self.host = host;
        r
    }

    fn simple_slow(&mut self, c: &Comp, el: u32, scope: u32, info: ElemInfo) -> bool {
        match *c {
            Comp::Tag { .. } | Comp::Class(_) | Comp::Id(_) => false,
            Comp::Ns(ns) => match ns {
                0 => info.flags & E_HTML != 0,
                1 => info.flags & E_SVG != 0,
                2 => info.flags & E_MATHML != 0,
                _ => false,
            },
            Comp::Attr { lower, exact, op, insensitive, value } => {
                let name = if info.flags & E_HTML != 0 { lower } else { exact };
                let Some(v) = self.attr(el, name) else { return false };
                if op == AttrOp::Exists {
                    return true;
                }
                let want = self.texts.get(value);
                let ci = insensitive.unwrap_or(info.flags & E_HTML != 0 && insensitive_attr(lower));
                let eq = |a: &str, b: &str| if ci { a.eq_ignore_ascii_case(b) } else { a == b };
                match op {
                    AttrOp::Equals => eq(v, want),
                    AttrOp::Includes => !want.is_empty() && v.split_ascii_whitespace().any(|w| eq(w, want)),
                    AttrOp::DashMatch => {
                        eq(v, want)
                            || (v.len() > want.len()
                                && v.as_bytes()[want.len()] == b'-'
                                && v.get(..want.len()).is_some_and(|p| eq(p, want)))
                    }
                    AttrOp::Prefix => !want.is_empty() && v.get(..want.len()).is_some_and(|p| eq(p, want)),
                    AttrOp::Suffix => {
                        !want.is_empty()
                            && v.len() >= want.len()
                            && v.get(v.len() - want.len()..).is_some_and(|p| eq(p, want))
                    }
                    AttrOp::Substring => {
                        !want.is_empty()
                            && if ci {
                                v.as_bytes().windows(want.len()).any(|w| w.eq_ignore_ascii_case(want.as_bytes()))
                            } else {
                                v.contains(want)
                            }
                    }
                    AttrOp::Exists => true,
                }
            }
            Comp::Pc(pc) => self.pseudo_class(pc, el, info),
            Comp::Nth { kind, a, b, of } => {
                self.deps |= if el == self.subject { DEP_SIBLING } else { DEP_ANCESTOR };
                if of != NO_LIST && !self.matches_list(of, el, scope) {
                    return false;
                }
                let n = self.sibling_index(el, kind, of, scope);
                // n = a×k + b（k は 0 以上）と書けるか。a や b が大きくてもあふれないよう 64 ビットで計算する
                let (a, d) = (a as i64, n as i64 - b as i64);
                if a == 0 { d == 0 } else { d % a == 0 && d / a >= 0 }
            }
            Comp::Is(list) => self.matches_list(list, el, scope),
            Comp::Not(list) => !self.matches_list(list, el, scope),
            Comp::Has(list) => self.has(list, el),
            Comp::Lang(id) => {
                let want = self.texts.get(id);
                let mut n = el;
                while n != NONE {
                    if let Some(v) =
                        self.doc.attrs_of(n).iter().find(|a| a.name == k::LANG).map(|a| self.doc.attr_value(a))
                    {
                        return v.len() >= want.len()
                            && v.as_bytes()[..want.len()].eq_ignore_ascii_case(want.as_bytes())
                            && (v.len() == want.len() || v.as_bytes()[want.len()] == b'-');
                    }
                    n = self.parent(n);
                }
                false
            }
            Comp::Dir(rtl) => {
                // ホストが directionality を渡した要素は、それで判定する
                if let Some(st) = self.doc.estates.get(&el)
                    && (st.contains(ElementState::DIR_LTR) || st.contains(ElementState::DIR_RTL))
                {
                    return st.contains(ElementState::DIR_RTL) == rtl;
                }
                let mut n = el;
                while n != NONE {
                    if let Some(v) =
                        self.doc.attrs_of(n).iter().find(|a| a.name == k::DIR).map(|a| self.doc.attr_value(a))
                    {
                        if v.eq_ignore_ascii_case("rtl") {
                            return rtl;
                        }
                        if v.eq_ignore_ascii_case("ltr") {
                            return !rtl;
                        }
                    }
                    n = self.parent(n);
                }
                !rtl
            }
            Comp::State(id) => {
                let want = self.texts.get(id);
                self.doc.has_custom_state(el, want)
            }
            Comp::Scope => el == if scope == NONE { self.root } else { scope },
            Comp::Part(id) => el == self.subject && self.parts.contains(&self.texts.get(id)),
            Comp::Host(_) | Comp::HostContext(_) | Comp::Comb(_) => false,
        }
    }

    fn pseudo_class(&mut self, pc: Pc, el: u32, info: ElemInfo) -> bool {
        let own = el == self.subject;
        let html = info.flags & E_HTML != 0;
        let host = |b: ElementState| self.doc.estates.get(&el).is_some_and(|st| st.contains(b));
        match pc {
            Pc::FocusVisible if host(ElementState::FOCUS_VISIBLE) => return true,
            Pc::Open if html && matches!(Atom(info.tag), k::DETAILS | k::DIALOG) => return self.has_attr(el, k::OPEN),
            Pc::Indeterminate if html && Atom(info.tag) == k::PROGRESS => return !self.has_attr(el, k::VALUE),
            _ => {}
        }
        if let Some(b) = Self::host_state(pc) {
            return self.doc.estates.get(&el).is_some_and(|st| st.contains(b));
        }
        match pc {
            Pc::FocusVisible => info.flags & E_FOCUS != 0,
            Pc::Root => {
                // ほかの文書（DOMParser など）では、その文書の根
                let up = || self.doc.parent(crate::NodeId(el)).filter(|up| up.0 != crate::dom::ROOT);
                el == self.root || up().is_some_and(|up| self.doc.kind(up) == crate::NodeKind::Document)
            }
            Pc::Empty => {
                self.deps |= if own { DEP_CHILDREN } else { DEP_ANCESTOR };
                let mut c = self.doc.first_child_raw(el);
                while c != NONE {
                    match self.doc.kind_of(c) {
                        NodeKind::Element => return false,
                        NodeKind::Text if !self.doc.text(crate::dom::NodeId(c)).is_empty() => return false,
                        _ => {}
                    }
                    c = self.doc.next_of(c);
                }
                true
            }
            Pc::FirstChild => info.flags & E_FIRST != 0,
            Pc::LastChild => info.flags & E_LAST != 0,
            Pc::OnlyChild => info.flags & (E_FIRST | E_LAST) == E_FIRST | E_LAST,
            Pc::FirstOfType | Pc::LastOfType | Pc::OnlyOfType => {
                self.deps |= if own { DEP_SIBLING } else { DEP_ANCESTOR };
                let first = pc == Pc::LastOfType || self.sibling_index(el, NthKind::OfType, NO_LIST, NONE) == 1;
                let last = pc == Pc::FirstOfType || self.sibling_index(el, NthKind::LastOfType, NO_LIST, NONE) == 1;
                first && last
            }
            Pc::Link | Pc::AnyLink => info.flags & E_LINK != 0,
            Pc::Hover => info.flags & E_HOVER != 0,
            Pc::Active => info.flags & E_ACTIVE != 0,
            Pc::Focus => info.flags & E_FOCUS != 0,
            Pc::FocusWithin => info.flags & (E_FOCUS | E_FOCUS_WITHIN) != 0,
            Pc::Target => info.flags & E_TARGET != 0,
            Pc::Enabled | Pc::Disabled => {
                let form = matches!(
                    Atom(info.tag),
                    k::BUTTON | k::INPUT | k::SELECT | k::TEXTAREA | k::OPTGROUP | k::OPTION | k::FIELDSET
                ) && info.flags & E_HTML != 0;
                form && (self.doc.is_disabled(NodeId(el)) == (pc == Pc::Disabled))
            }
            Pc::Checked => {
                info.flags & E_HTML != 0
                    && match Atom(info.tag) {
                        k::INPUT => self.doc.is_checked(NodeId(el)),
                        k::OPTION => self.doc.is_selected(NodeId(el)),
                        _ => false,
                    }
            }
            Pc::Required | Pc::Optional => {
                let form = matches!(Atom(info.tag), k::INPUT | k::SELECT | k::TEXTAREA) && info.flags & E_HTML != 0;
                form && (self.has_attr(el, k::REQUIRED) == (pc == Pc::Required))
            }
            Pc::ReadOnly | Pc::ReadWrite => {
                let editable = matches!(Atom(info.tag), k::INPUT | k::TEXTAREA)
                    && info.flags & E_HTML != 0
                    && !self.has_attr(el, k::READONLY)
                    && !self.doc.is_disabled(NodeId(el));
                editable == (pc == Pc::ReadWrite)
            }
            Pc::PlaceholderShown => {
                matches!(Atom(info.tag), k::INPUT | k::TEXTAREA)
                    && self.has_attr(el, k::PLACEHOLDER)
                    && self.doc.is_blank(NodeId(el))
            }
            // カスタム要素の名前（- を含む HTML の要素）は、定義されてアップグレードされるまで当てはまらない
            Pc::Defined => {
                self.doc.is_custom(NodeId(el))
                    || self.doc.namespace(NodeId(el)) != Namespace::Html
                    || !self.doc.atoms().name(self.doc.tag(NodeId(el))).contains('-')
            }
            _ => false,
        }
    }

    // ホストが渡す状態だけで決まる擬似クラスの、対応するビット
    fn host_state(pc: Pc) -> Option<ElementState> {
        Some(match pc {
            Pc::Valid => ElementState::VALID,
            Pc::Invalid => ElementState::INVALID,
            Pc::UserValid => ElementState::USER_VALID,
            Pc::UserInvalid => ElementState::USER_INVALID,
            Pc::InRange => ElementState::IN_RANGE,
            Pc::OutOfRange => ElementState::OUT_OF_RANGE,
            Pc::Indeterminate => ElementState::INDETERMINATE,
            Pc::Default => ElementState::DEFAULT,
            Pc::Autofill => ElementState::AUTOFILL,
            Pc::Modal => ElementState::MODAL,
            Pc::Open => ElementState::OPEN,
            Pc::PopoverOpen => ElementState::POPOVER_OPEN,
            Pc::Playing => ElementState::PLAYING,
            Pc::Paused => ElementState::PAUSED,
            Pc::Seeking => ElementState::SEEKING,
            Pc::Buffering => ElementState::BUFFERING,
            Pc::Stalled => ElementState::STALLED,
            Pc::Muted => ElementState::MUTED,
            Pc::VolumeLocked => ElementState::VOLUME_LOCKED,
            Pc::Fullscreen => ElementState::FULLSCREEN,
            Pc::PictureInPicture => ElementState::PICTURE_IN_PICTURE,
            _ => return None,
        })
    }

    // :has()。基準の要素から見て、相対セレクタに当てはまる要素があるか
    fn has(&mut self, list: u32, el: u32) -> bool {
        self.deps |= if el == self.subject { DEP_CHILDREN | DEP_SIBLING } else { DEP_ANCESTOR };
        if let Some(log) = &self.cache.has_log
            && let Some(&(pass, _, hit)) = log.map.get(&(el, list))
            && pass == log.pass
        {
            return hit;
        }
        let hit = self.has_now(list, el);
        if let Some(log) = &mut self.cache.has_log {
            log.map.insert((el, list), (log.pass, el == self.host, hit));
        }
        hit
    }

    /// el を起点に調べたことのある :has() のうち、結果が変わったものの引数の一覧
    pub(crate) fn has_changes(&mut self, el: u32) -> Vec<u32> {
        let mut out = Vec::new();
        let Some(log) = &self.cache.has_log else { return out };
        let known: Vec<(u32, bool, bool)> = log.map.range((el, 0)..=(el, u32::MAX)).filter(|e| e.1.0 != log.pass).map(|(k, v)| (k.1, v.1, v.2)).collect();
        for (list, host, old) in known {
            self.host = if host { el } else { NONE };
            if self.has(list, el) != old {
                out.push(list);
            }
        }
        self.host = NONE;
        out
    }

    fn has_now(&mut self, list: u32, el: u32) -> bool {
        let sel = self.sel;
        for s in sel.list(list) {
            let comps = sel.comps(s);
            // 最も左（照合順では最後）の結合子で、探す範囲が決まる
            let lead = comps.iter().rev().find_map(|c| if let Comp::Comb(c) = c { Some(*c) } else { None });
            if el == self.host {
                // :host:has() は shadow の中を探す。host の兄弟は見えない
                if matches!(lead, Some(Comb::Next | Comb::Later)) {
                    continue;
                }
                let mut c = match self.doc.shadow_raw(el) {
                    NONE => NONE,
                    r => self.doc.first_child_raw(r),
                };
                while c != NONE {
                    if self.is_el(c) && (self.matches(comps, s.start, c, el) || self.any_descendant(comps, s.start, c, el, u32::MAX)) {
                        return true;
                    }
                    c = self.doc.next_of(c);
                }
                continue;
            }
            // 入れ子のセレクタがあると :scope が隠れているかもしれないので、覚えるのは単純な形のときだけ
            let plain = self.cache.enabled
                && comps.iter().filter(|c| matches!(c, Comp::Scope)).count() == 1
                && !comps.iter().any(|c| match c {
                    Comp::Is(_) | Comp::Not(_) | Comp::Has(_) => true,
                    Comp::Nth { of, .. } => *of != NO_LIST,
                    _ => false,
                });
            // 結合子が + だけなら、見るのは決まった 1 つの兄弟だけ
            let combs = comps.iter().filter(|c| matches!(c, Comp::Comb(_))).count();
            let only_next = comps.iter().all(|c| !matches!(c, Comp::Comb(c) if *c != Comb::Next));
            let only_child = comps.iter().all(|c| !matches!(c, Comp::Comb(c) if *c != Comb::Child));
            let found = match lead {
                Some(Comb::Next) if only_next => {
                    let mut sib = el;
                    for _ in 0..combs {
                        if sib != NONE {
                            sib = self.next(sib);
                        }
                    }
                    sib != NONE && self.matches(comps, s.start, sib, el)
                }
                Some(Comb::Next) | Some(Comb::Later) => {
                    // 起点が ~ でつながるなら、結果は起点が後ろへ行くほど当てはまりにくくなる:
                    // ある兄弟で見つからなければ、それより後ろの兄弟でも見つからない。
                    // ある兄弟で見つかったら、見つかった場所より前の兄弟でも見つかる
                    let monotone = lead == Some(Comb::Later) && plain;
                    let slot = s.start as usize % HAS_SLOTS;
                    let parent = self.doc.parent_of(el);
                    let before = self.prev(el);
                    let mut known = None;
                    if monotone {
                        let (start, from, witness) = self.cache.has_found[slot];
                        if start == s.start && before != NONE && from == before && witness != el {
                            self.cache.has_found[slot].1 = el;
                            known = Some(true);
                        }
                        let (start, of_parent, failed) = self.cache.has_later[slot];
                        if known.is_none() && start == s.start && of_parent == parent {
                            let mut n = el;
                            while n != NONE && n != failed {
                                n = self.prev(n);
                            }
                            if n == failed {
                                // 次に聞かれるのはたいてい次の兄弟なので、近い方を覚え直す
                                self.cache.has_later[slot].2 = el;
                                known = Some(false);
                            }
                        }
                    }
                    match known {
                        Some(hit) => hit,
                        None => {
                            // 後ろの兄弟と、その子孫
                            let mut sib = self.next(el);
                            let mut hit = false;
                            while sib != NONE {
                                hit = self.matches(comps, s.start, sib, el)
                                    || self.any_descendant(comps, s.start, sib, el, u32::MAX);
                                if hit {
                                    break;
                                }
                                sib = self.next(sib);
                            }
                            if monotone {
                                if hit {
                                    self.cache.has_found[slot] = (s.start, el, sib);
                                } else {
                                    self.cache.has_later[slot] = (s.start, parent, el);
                                }
                            }
                            hit
                        }
                    }
                }
                Some(Comb::Descendant) if plain => {
                    // ある要素の子孫に見つからなければ、その子孫を起点にしても見つからない
                    let slot = s.start as usize % HAS_SLOTS;
                    let (start, top, last) = self.cache.has_under[slot];
                    let mut inside = false;
                    if start == s.start {
                        let mut n = self.parent(el);
                        while n != NONE {
                            if n == top || n == last {
                                inside = true;
                                break;
                            }
                            n = self.parent(n);
                        }
                    }
                    if inside {
                        self.cache.has_under[slot].2 = el;
                        false
                    } else {
                        let hit = self.any_descendant(comps, s.start, el, el, u32::MAX);
                        if !hit {
                            self.cache.has_under[slot] = (s.start, el, el);
                        }
                        hit
                    }
                }
                // 結合子が > だけなら、その数だけ下の階層まで見れば足りる
                Some(Comb::Child) if only_child => self.any_descendant(comps, s.start, el, el, combs as u32),
                _ => self.any_descendant(comps, s.start, el, el, u32::MAX),
            };
            if found {
                return true;
            }
        }
        false
    }

    // top の子孫（max_depth 階層下まで）に、当てはまる要素があるか
    fn any_descendant(&mut self, comps: &[Comp], base: u32, top: u32, scope: u32, max_depth: u32) -> bool {
        let mut n = self.doc.first_child_raw(top);
        let mut depth = 1u32;
        while n != NONE {
            if self.is_el(n) && self.matches(comps, base, n, scope) {
                return true;
            }
            // 次のノード: 子（深さの上限まで）、なければ弟、なければ親の弟
            let child = if depth < max_depth { self.doc.first_child_raw(n) } else { NONE };
            if child != NONE {
                n = child;
                depth += 1;
                continue;
            }
            loop {
                let sib = self.doc.next_of(n);
                if sib != NONE {
                    n = sib;
                    break;
                }
                n = self.doc.parent_of(n);
                depth = depth.saturating_sub(1);
                if n == top || n == NONE {
                    return false;
                }
            }
        }
        false
    }
}
