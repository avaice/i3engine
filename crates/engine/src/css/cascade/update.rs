// スタイルの差分更新: DOM の変更（`Changes`）から、計算し直す要素だけを選んで計算する

use alloc::collections::{BTreeMap, BTreeSet};
use alloc::vec::Vec;

use super::*;
use crate::atoms_gen::atom as k;
use crate::dom::{Changes, NONE as DNONE};
use super::super::sheet::SheetList;
use super::super::selector::{HasLog, NO_LIST, NthKind, Selector, Selectors};

// 要素の「文脈での役割」。セレクタの右端以外の複合セレクタが、どの要素のスタイルに影響するか
const ANC: u8 = 1; // 子孫（左側の複合セレクタが祖先として使われる）
const SIB: u8 = 2; // あとに続く兄弟（+ や ~ の左側）
const SIBF: u8 = 4; // 兄弟の子孫まで影響する
const HAS: u8 = 8; // :has() の引数の中で使われる

/// 有効な規則のセレクタが、何に頼っているか（差分更新で、どこまで計算し直すかを決める）
pub(super) struct Deps {
    /// 差分更新できない規則がある（全体を計算し直す）
    has: bool,
    /// :has() の引数の中に :lang() か :dir() がある（lang・dir 属性が変わったら、全体を計算し直す）
    has_lang: bool,
    /// :has() の引数の一覧ごとの、文脈での使われ方
    has_ctx: BTreeMap<u32, u8>,
    /// :has() の引数に + や ~ がある / 状態の擬似クラスがある / :empty がある
    has_sib: bool,
    /// :has() の引数の :is() などに子孫の結合子がある（起点の外の祖先にも頼る）
    has_deep: bool,
    has_state: bool,
    /// ホストが渡す要素の状態に頼る擬似クラスがある（:has() の引数の中のものは has_estate）
    estate: bool,
    has_estate: bool,
    has_empty: bool,
    /// 1 つのセレクタの中の + の最大数
    next_k: u8,
    later: bool,
    nth_fwd: bool,
    nth_back: bool,
    nth_of: bool,
    first_last: bool,
    empty: bool,
    state_used: bool,
    /// 状態の擬似クラスがある複合セレクタのうち、ほかの要素に響くもの（場所と響く範囲 → 頼る状態）
    state_keys: BTreeMap<StateKey, u16>,
    /// 構造の擬似クラスが、どの役割の複合セレクタで使われているか
    struct_ctx: u8,
    /// アトム（クラス・ID・属性名）ごとの、文脈での使われ方
    ctx: Vec<u8>,
}

/// 状態の擬似クラスがある複合セレクタ。名前・ID・クラスが合わない要素の状態が変わっても、当てはまり方は変わらない
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
struct StateKey {
    /// `Selectors::comps` の範囲。空なら、どの要素にも合うとみなす
    start: u32,
    end: u32,
    cat: u8,
}

/// `state_keys` の数の上限。超えた分は、範囲を空にしてまとめる
const STATE_KEYS: usize = 1024;

impl StateKey {
    fn matches(&self, sels: &Selectors, info: &ElemInfo, classes: &[u32]) -> bool {
        let classes = &classes[info.class_start as usize..(info.class_start + info.class_count as u32) as usize];
        sels.comps[self.start as usize..self.end as usize].iter().all(|k| match *k {
            Comp::Tag { lower, exact } => info.tag == if info.flags & E_HTML != 0 { lower.as_u32() } else { exact.as_u32() },
            Comp::Id(a) => info.id == a.as_u32(),
            Comp::Class(a) => classes.contains(&a.as_u32()),
            _ => true,
        })
    }
}

impl Deps {
    pub(super) fn scan(sels: &Selectors, entries: impl Iterator<Item = u32>, ranges: impl Iterator<Item = u32>, n_atoms: usize) -> Deps {
        let mut d = Deps {
            has: false,
            has_lang: false,
            has_ctx: BTreeMap::new(),
            has_sib: false,
            has_deep: false,
            has_state: false,
            estate: false,
            has_estate: false,
            has_empty: false,
            next_k: 0,
            later: false,
            nth_fwd: false,
            nth_back: false,
            nth_of: false,
            first_last: false,
            empty: false,
            state_used: false,
            state_keys: BTreeMap::new(),
            struct_ctx: 0,
            ctx: alloc::vec![0; n_atoms],
        };
        for e in entries {
            let s = &sels.sels[e as usize];
            d.scan_sel(sels, s, 0, 0);
        }
        // @scope の根と外は、その子孫すべてに響く
        for s in ranges.flat_map(|l| sels.list(l)) {
            d.scan_sel(sels, s, ANC, 0);
        }
        d
    }

    pub(super) fn uses_has(&self) -> bool {
        !self.has_ctx.is_empty()
    }

    fn mark(&mut self, a: Atom, cat: u8) {
        if let Some(slot) = self.ctx.get_mut(a.as_u32() as usize) {
            *slot |= cat;
        }
    }

    fn scan_sel(&mut self, sels: &Selectors, sel: &Selector, init: u8, depth: u32) {
        if depth > 16 {
            self.has = true; // 深すぎるものは安全側に倒す
            return;
        }
        let sib_of = |cat: u8| SIB | if cat & (ANC | SIBF) != 0 { SIBF } else { 0 };
        let (mut cat, mut nexts) = (init, 0u8);
        // 今の複合セレクタの始まりと、頼る状態
        let (mut start, mut bits) = (sel.start, 0);
        for (i, &c) in (sel.start..).zip(sels.comps(sel)) {
            if let Comp::Comb(_) = c {
                self.state_key(StateKey { start, end: i, cat }, core::mem::take(&mut bits));
                start = i + 1;
            }
            match c {
                Comp::Comb(Comb::Descendant | Comb::Child | Comb::Slot | Comb::Part) => cat = ANC,
                Comp::Comb(Comb::Next) => {
                    nexts = nexts.saturating_add(1);
                    self.struct_ctx |= cat;
                    cat = sib_of(cat);
                }
                Comp::Comb(Comb::Later) => {
                    self.later = true;
                    self.struct_ctx |= cat;
                    cat = sib_of(cat);
                }
                Comp::Id(a) | Comp::Class(a) => self.mark(a, cat),
                Comp::Attr { lower, exact, .. } => {
                    self.mark(lower, cat);
                    self.mark(exact, cat);
                }
                Comp::Pc(pc) => {
                    bits |= state_bits(pc);
                    self.pc(pc, cat)
                }
                Comp::Nth { kind, of, .. } => {
                    self.struct_ctx |= cat;
                    match kind {
                        NthKind::Child | NthKind::OfType => self.nth_fwd = true,
                        NthKind::LastChild | NthKind::LastOfType => self.nth_back = true,
                    }
                    if of != NO_LIST {
                        self.nth_of = true;
                        for s in sels.list(of) {
                            self.scan_sel(sels, s, cat | sib_of(cat), depth + 1);
                        }
                    }
                }
                Comp::Is(l) | Comp::Not(l) | Comp::Host(l) => {
                    for s in sels.list(l) {
                        self.scan_sel(sels, s, cat, depth + 1);
                    }
                }
                Comp::HostContext(l) => {
                    for s in sels.list(l) {
                        self.scan_sel(sels, s, ANC, depth + 1);
                    }
                }
                Comp::Has(l) => {
                    *self.has_ctx.entry(l).or_default() |= cat;
                    for s in sels.list(l) {
                        self.scan_has(sels, sels.comps(s), depth + 1);
                    }
                }
                Comp::State(_) => self.estate = true,
                Comp::Lang(_) => self.mark(k::LANG, ANC),
                Comp::Dir(_) => {
                    self.estate = true;
                    self.mark(k::DIR, ANC)
                }
                _ => {}
            }
        }
        self.state_key(StateKey { start, end: sel.start + sel.len, cat }, bits);
        self.next_k = self.next_k.max(nexts);
        // 兄弟の位置は、右端の要素の左側にあるものすべてに響く
        if self.later {
            self.next_k = self.next_k.max(1);
        }
    }

    // :has() の引数の中身。使われるアトムに HAS の印をつける
    fn scan_has(&mut self, sels: &Selectors, comps: &[Comp], depth: u32) {
        if depth > 16 {
            self.has = true;
            return;
        }
        for c in comps {
            match *c {
                Comp::Comb(Comb::Next | Comb::Later) => self.has_sib = true,
                Comp::Id(a) | Comp::Class(a) => self.mark(a, HAS),
                Comp::Attr { lower, exact, .. } => {
                    self.mark(lower, HAS);
                    self.mark(exact, HAS);
                }
                Comp::Pc(pc) => match pc {
                    Pc::Hover | Pc::Active | Pc::Focus | Pc::FocusWithin | Pc::Target => self.has_state = true,
                    Pc::Empty => self.has_empty = true,
                    _ => {
                        if is_estate(pc) {
                            self.has_estate = true;
                        }
                        for &a in pc_attrs(pc) {
                            self.mark(a, HAS);
                        }
                    }
                },
                Comp::Nth { of, .. } if of != NO_LIST => {
                    for s in sels.list(of) {
                        self.scan_has(sels, sels.comps(s), depth + 1);
                    }
                }
                Comp::Is(l) | Comp::Not(l) => {
                    for s in sels.list(l) {
                        self.has_deep |= sels.comps(s).iter().any(|c| matches!(c, Comp::Comb(Comb::Descendant | Comb::Child)));
                        self.scan_has(sels, sels.comps(s), depth + 1);
                    }
                }
                Comp::State(_) => self.has_estate = true,
                Comp::Lang(_) => self.has_lang = true,
                Comp::Dir(_) => (self.has_lang, self.has_estate) = (true, true),
                // 入れ子の :has() は追いきれない
                Comp::Has(_) => self.has = true,
                _ => {}
            }
        }
    }

    // 複合セレクタが頼る状態を覚える
    fn state_key(&mut self, mut key: StateKey, bits: u16) {
        self.state_used |= bits != 0;
        if bits == 0 || key.cat == 0 {
            return;
        }
        if self.state_keys.len() >= STATE_KEYS && !self.state_keys.contains_key(&key) {
            (key.start, key.end) = (0, 0);
        }
        *self.state_keys.entry(key).or_default() |= bits;
    }

    // info の要素の状態 bits が変わったとき、響きうる範囲
    fn state_ctx(&self, sels: &Selectors, bits: u16, info: &ElemInfo, classes: &[u32]) -> u8 {
        self.state_keys.iter().filter(|&(k, on)| on & bits != 0 && k.matches(sels, info, classes)).fold(0, |cat, (k, _)| cat | k.cat)
    }

    fn pc(&mut self, pc: Pc, cat: u8) {
        match pc {
            Pc::Empty => {
                self.empty = true;
                self.struct_ctx |= cat;
            }
            Pc::FirstChild | Pc::LastChild | Pc::OnlyChild => {
                self.first_last = true;
                self.struct_ctx |= cat;
            }
            Pc::FirstOfType => {
                self.nth_fwd = true;
                self.struct_ctx |= cat;
            }
            Pc::LastOfType | Pc::OnlyOfType => {
                self.nth_back = true;
                self.struct_ctx |= cat;
            }
            _ => {
                if is_estate(pc) {
                    self.estate = true;
                }
                for &a in pc_attrs(pc) {
                    self.mark(a, cat);
                }
                // 祖先の fieldset と optgroup の disabled でも変わる
                if matches!(pc, Pc::Enabled | Pc::Disabled | Pc::ReadOnly | Pc::ReadWrite) {
                    self.mark(k::DISABLED, ANC);
                }
            }
        }
    }
}

// 擬似クラスが頼る、要素の状態の印
fn state_bits(pc: Pc) -> u16 {
    match pc {
        Pc::Hover => E_HOVER,
        Pc::Active => E_ACTIVE,
        Pc::Focus | Pc::FocusVisible => E_FOCUS,
        Pc::FocusWithin => E_FOCUS | E_FOCUS_WITHIN,
        Pc::Target => E_TARGET,
        _ => 0,
    }
}

// ホストが渡す要素の状態で判定しうる擬似クラスか
fn is_estate(pc: Pc) -> bool {
    !matches!(
        pc,
        Pc::Root
            | Pc::Empty
            | Pc::FirstChild
            | Pc::LastChild
            | Pc::OnlyChild
            | Pc::FirstOfType
            | Pc::LastOfType
            | Pc::OnlyOfType
            | Pc::Link
            | Pc::AnyLink
            | Pc::Hover
            | Pc::Active
            | Pc::Focus
            | Pc::FocusWithin
            | Pc::Target
            | Pc::Never
    )
}

// 擬似クラスが頼る属性
fn pc_attrs(pc: Pc) -> &'static [Atom] {
    match pc {
        Pc::Link | Pc::AnyLink => &[k::HREF],
        Pc::Enabled | Pc::Disabled => &[k::DISABLED],
        Pc::Checked => &[k::CHECKED, k::SELECTED, k::VALUE, k::TYPE],
        Pc::Open => &[k::OPEN],
        Pc::Indeterminate => &[k::VALUE],
        Pc::Required | Pc::Optional => &[k::REQUIRED],
        Pc::ReadOnly | Pc::ReadWrite => &[k::READONLY, k::DISABLED],
        Pc::PlaceholderShown => &[k::PLACEHOLDER, k::VALUE],
        _ => &[],
    }
}

/// 差分更新の下ごしらえ（`Cascade::compute_live` が `Styles` に持たせる）
pub(super) struct Live {
    info: Vec<ElemInfo>,
    classes: Vec<u32>,
    xlat: Vec<u32>,
    trees: Vec<u32>,
    root: u32,
    states: States,
    /// 状態の印をつけたノード（要素と祖先）
    state_nodes: Vec<u32>,
    base_ids: usize,
    base_classes: usize,
    // 部分木の根を整理するための印
    mark: Vec<u32>,
    mark_cur: u32,
    explicit: Vec<u16>,
    has_log: Option<HasLog>,
    results: StyleResults,
    /// 計算に使ったスタイルシートと環境
    sheets: SheetList,
    env: Env,
    /// :has() の引数（`Deps::has_ctx` のキー）
    has: Vec<u32>,
}

/// `Cascade::update` の結果
#[derive(Clone, Default, Debug)]
pub struct Update {
    /// 全体を計算し直した
    pub full: bool,
    /// 計算し直した部分木の根（full なら空）
    pub roots: Vec<NodeId>,
    /// スタイルを計算した要素の数
    pub elements: u32,
    /// 前のスタイルと比べられなかった（全部をレイアウトし直す。`layout` と `paint` は空）
    pub damage_all: bool,
    /// レイアウトし直す要素。寸法・配置に関わるスタイルが変わった要素（display: none になった・
    /// なくなったものを含む）、::before / ::after が変わった要素、子が増減した・子のテキストが変わった要素。
    /// 入れられた部分木はその根だけを入れる。番号順、重複なし
    pub layout: Vec<NodeId>,
    /// 描き直すだけでよい要素（色・背景・枠線の色や形・不透明度・文字の飾り・z-index・visibility などだけが変わった）。
    /// `layout` にあるものは入れない。番号順、重複なし
    pub paint: Vec<NodeId>,
}

impl Update {
    fn all() -> Update {
        Update { full: true, damage_all: true, ..Update::default() }
    }
}

// スタイルの変化の種類
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Damage {
    None,
    Paint,
    Layout,
}

// 同じ Styles の中の 2 つのスタイル番号を比べる
fn damage(s: &Styles, old: u32, new: u32) -> Damage {
    if old == new {
        return Damage::None;
    }
    if old == NONE || new == NONE {
        return Damage::Layout;
    }
    let (a, b) = (s.ids.items[old as usize], s.ids.items[new as usize]);
    if a.size != b.size || a.flex != b.flex || a.grid != b.grid {
        return Damage::Layout;
    }
    if a.text != b.text {
        let (x, y) = (&s.text.items[a.text as usize], &s.text.items[b.text as usize]);
        let collapse = |v: Visibility| v == Visibility::Collapse;
        let mut x2 = x.clone();
        x2.color = y.color;
        x2.visibility = y.visibility;
        x2.image_rendering = y.image_rendering;
        x2.cursor = y.cursor;
        x2.text_shadow = y.text_shadow;
        x2.pointer_events = y.pointer_events;
        x2.text_fill = y.text_fill;
        x2.custom = y.custom;
        if x2 != *y || collapse(x.visibility) != collapse(y.visibility) {
            return Damage::Layout;
        }
    }
    if a.boxs != b.boxs {
        let (x, y) = (&s.boxs.items[a.boxs as usize], &s.boxs.items[b.boxs as usize]);
        let mut x2 = x.clone();
        x2.text_decoration_line = y.text_decoration_line;
        x2.text_decoration_style = y.text_decoration_style;
        x2.text_decoration_color = y.text_decoration_color;
        x2.decoration_current = y.decoration_current;
        x2.z_index = y.z_index;
        x2.user_select = y.user_select;
        x2.scrollbar_width = y.scrollbar_width;
        x2.isolation = y.isolation;
        // 1 でない間は、積み重ねの作りが変わらない
        if [x.opacity, y.opacity].iter().all(|o| (1..ONE).contains(o)) {
            x2.opacity = y.opacity;
        }
        if x2 != *y {
            return Damage::Layout;
        }
    }
    if b == (StyleIds { motion: b.motion, ..a }) {
        return Damage::None;
    }
    if a.border != b.border && s.border.items[a.border as usize].width != s.border.items[b.border as usize].width {
        return Damage::Layout;
    }
    Damage::Paint
}

// ::before / ::after の一覧のうち、要素 el の分（並びは要素順）
fn pseudo_of(list: &[(u32, u8, u32)], el: u32) -> &[(u32, u8, u32)] {
    let a = list.partition_point(|e| e.0 < el);
    let b = list.partition_point(|e| e.0 <= el);
    &list[a..b]
}

// 要素の ::before / ::after の変化
fn pseudo_damage(s: &Styles, old: &[(u32, u8, u32)], new: &[(u32, u8, u32)]) -> Damage {
    if old.len() != new.len() {
        return Damage::Layout;
    }
    let mut d = Damage::None;
    for (o, n) in old.iter().zip(new) {
        if o.1 != n.1 {
            return Damage::Layout;
        }
        d = d.max(damage(s, o.2, n.2));
    }
    d
}

// 表示上の子が変わった host（重複なし）
fn hosts_of(changes: &Changes) -> BTreeSet<NodeId> {
    changes.hosts.iter().copied().collect()
}

// 変化を集めて、Update の layout / paint にする
struct DamageSet {
    layout: Vec<u32>,
    paint: Vec<u32>,
}

impl DamageSet {
    fn add(&mut self, n: u32, d: Damage) {
        match d {
            Damage::Layout => self.layout.push(n),
            Damage::Paint => self.paint.push(n),
            Damage::None => {}
        }
    }

    // 時刻が進んで変わった分
    fn moved(&mut self, s: &Styles, list: &[(u32, u32, u32)]) {
        for &(el, old, new) in list {
            self.add(el, damage(s, old, new));
        }
    }

    // DOM の変更そのもの（子の増減・テキスト）による分
    fn structure(&mut self, doc: &Document, changes: &Changes) {
        let live = |n: NodeId| doc.is_alive(n) && doc.is_connected(n);
        for &n in &changes.inserted {
            if live(n) {
                self.layout.push(n.0);
                self.layout.push(doc.parent_of(n.0));
            }
        }
        for &(p, _) in &changes.removed {
            if live(p) {
                self.layout.push(p.0);
            }
        }
        for &t in &changes.text {
            if live(t) && doc.kind(t) == NodeKind::Text {
                self.layout.push(doc.parent_of(t.0));
            }
        }
        for &h in &hosts_of(changes) {
            if live(h) {
                self.layout.push(h.0);
                self.layout.extend(doc.slots_in(h).map(|s| s.0));
            }
        }
        // shadow root の子が変わったら、host を並べ直す
        for n in &mut self.layout {
            if *n != DNONE && doc.host_of(*n) != DNONE {
                *n = doc.host_of(*n);
            }
        }
    }

    fn finish(mut self, doc: &Document, up: &mut Update) {
        let el = |n: &u32| *n != DNONE && doc.is_alive(NodeId(*n)) && doc.kind(NodeId(*n)) == NodeKind::Element;
        self.layout.retain(el);
        self.layout.sort_unstable();
        self.layout.dedup();
        self.paint.retain(|n| el(n) && self.layout.binary_search(n).is_err());
        self.paint.sort_unstable();
        self.paint.dedup();
        up.layout = self.layout.into_iter().map(NodeId).collect();
        up.paint = self.paint.into_iter().map(NodeId).collect();
    }
}

// 入れられた部分木の要素につける印（変化の種類は調べない）
const FRESH: u32 = NONE - 1;

const FAKE: u32 = 0x8000_0000;

impl<'a> Computer<'a> {
    // compute_live の最後: 下ごしらえを Styles に持たせる
    pub(super) fn into_live(mut self, states: &States) -> Styles {
        let state_nodes = self.state_chain(states);
        let live = Live {
            classes: core::mem::take(&mut self.classes),
            info: core::mem::take(&mut self.info),
            xlat: core::mem::take(&mut self.xlat),
            trees: core::mem::take(&mut self.trees),
            root: self.root,
            states: *states,
            state_nodes,
            base_ids: self.styles.ids.items.len(),
            base_classes: 0,
            mark: Vec::new(),
            mark_cur: 0,
            explicit: core::mem::take(&mut self.explicit),
            has_log: self.match_cache.has_log.take(),
            results: self.results.keep(),
            sheets: self.sheets.sheet_list(),
            env: self.c.env,
            has: self.c.deps.has_ctx.keys().copied().collect(),
        };
        let mut styles = self.styles;
        let mut live = live;
        live.base_classes = live.classes.len();
        styles.live = Some(alloc::boxed::Box::new(live));
        styles
    }

    // 状態の印がつく要素と祖先
    fn state_chain(&self, states: &States) -> Vec<u32> {
        let mut out = Vec::new();
        for n in [states.hover, states.active, states.focus, states.target].into_iter().flatten() {
            if !self.doc.is_alive(n) || n.index() >= self.info.len() {
                continue;
            }
            let mut p = n.0;
            while p != DNONE {
                if !out.contains(&p) {
                    out.push(p);
                }
                p = self.doc.flat_parent_raw(p);
            }
            let mut host = self.doc.host_of(self.doc.tree_root(n.0));
            while host != DNONE {
                if !out.contains(&host) {
                    out.push(host);
                }
                host = self.doc.host_of(self.doc.tree_root(host));
            }
        }
        out
    }

    // 状態の印を、その要素と祖先につける（先に state_chain の分を外してあること）
    pub(super) fn mark_states(&mut self, states: &States) {
        let doc = self.doc;
        let mut mark = |node: Option<NodeId>, own: u16, ancestors: u16| {
            let Some(n) = node else { return };
            if n.index() >= self.info.len() || !doc.is_alive(n) {
                return;
            }
            self.info[n.index()].flags |= own;
            let mut p = doc.flat_parent_raw(n.0);
            while p != DNONE {
                self.info[p as usize].flags |= ancestors;
                p = doc.flat_parent_raw(p);
            }
            // shadow の中の要素がフォーカスを持つと、host も :focus になる
            if own == E_FOCUS && doc.has_shadows() {
                let mut host = doc.host_of(doc.tree_root(n.0));
                while host != DNONE {
                    self.info[host as usize].flags |= own;
                    host = doc.host_of(doc.tree_root(host));
                }
            }
        };
        mark(states.hover, E_HOVER, E_HOVER);
        mark(states.active, E_ACTIVE, E_ACTIVE);
        mark(states.focus, E_FOCUS, E_FOCUS_WITHIN);
        mark(states.target, E_TARGET, 0);
    }

    // 要素 1 つの下ごしらえ（`prepare` と同じ。最初・最後の子の印と状態の印はつけない）
    fn compute_info(&mut self, n: u32) -> ElemInfo {
        let doc = self.doc;
        let id = NodeId(n);
        if doc.kind(id) != NodeKind::Element {
            return ElemInfo::default();
        }
        let atoms = &self.sheets.atoms;
        let tag = doc.tag(id);
        let mut e = ElemInfo {
            tag: if tag.is_static() { tag.as_u32() } else { self.xlat[(tag.as_u32() - STATIC_COUNT) as usize] },
            id: 0,
            class_start: self.classes.len() as u32,
            class_count: 0,
            flags: E_ELEMENT
                | match doc.namespace(id) {
                    Namespace::Html => E_HTML,
                    Namespace::Svg => E_SVG,
                    Namespace::MathMl => E_MATHML,
                    Namespace::Other => 0,
                },
        };
        for a in doc.attrs(id) {
            match a.name {
                k::ID => e.id = atoms.get(doc.attr_value(a)).map_or(0, |a| a.as_u32()),
                k::CLASS => {
                    for c in doc.attr_value(a).split_ascii_whitespace() {
                        if let Some(a) = atoms.get(c)
                            && e.class_count < u16::MAX
                        {
                            self.classes.push(a.as_u32());
                            e.class_count += 1;
                        }
                    }
                }
                k::HREF if matches!(tag, k::A | k::AREA) && e.flags & E_HTML != 0 => e.flags |= E_LINK,
                _ => {}
            }
        }
        e
    }

    // スタイルシート側の名前が増えたので、名前の対応を付け直す（印はそのまま）。
    // 属性が変わった要素は、変わる前のものが要るので触らない（あとで `update_with` が付け直す）
    fn translate(&mut self, changes: &Changes) {
        let doc = self.doc;
        for (i, x) in self.xlat.iter_mut().enumerate().filter(|(_, x)| **x == u32::MAX) {
            *x = self.sheets.atoms.get(doc.atoms().name(Atom(STATIC_COUNT + i as u32))).map_or(u32::MAX, |a| a.as_u32());
        }
        let changed: BTreeSet<u32> = changes.attrs.iter().map(|a| a.0.0).collect();
        let old_classes = core::mem::take(&mut self.classes);
        for n in 0..self.info.len() as u32 {
            let old = self.info[n as usize];
            if old.flags & E_ELEMENT == 0 {
                continue;
            }
            let mut e = old;
            if changed.contains(&n) || !doc.is_alive(NodeId(n)) || doc.kind(NodeId(n)) != NodeKind::Element {
                e.class_start = self.classes.len() as u32;
                self.classes.extend_from_slice(&old_classes[old.class_start as usize..(old.class_start + old.class_count as u32) as usize]);
            } else if doc.tag(NodeId(n)).as_u32() >= STATIC_COUNT + self.xlat.len() as u32 {
                e = ElemInfo::default(); // 番号が再利用された、新しい要素
            } else {
                e = ElemInfo { flags: old.flags, ..self.compute_info(n) };
            }
            self.info[n as usize] = e;
        }
    }

    // 子の「最初・最後の子要素」の印を付け直す。変わった要素を flipped に入れる
    fn fix_first_last(&mut self, p: u32, flipped: &mut Vec<u32>) {
        let doc = self.doc;
        let (mut prev, mut prev_first) = (DNONE, false);
        let mut c = doc.first_child_raw(p);
        while c != DNONE {
            if self.info[c as usize].flags & E_ELEMENT != 0 {
                if prev != DNONE {
                    self.set_first_last(prev, prev_first, false, flipped);
                }
                prev_first = prev == DNONE;
                prev = c;
            }
            c = doc.next_of(c);
        }
        if prev != DNONE {
            self.set_first_last(prev, prev_first, true, flipped);
        }
    }

    fn set_first_last(&mut self, n: u32, first: bool, last: bool, flipped: &mut Vec<u32>) {
        let old = self.info[n as usize].flags;
        let new = (old & !(E_FIRST | E_LAST)) | if first { E_FIRST } else { 0 } | if last { E_LAST } else { 0 };
        if new != old {
            self.info[n as usize].flags = new;
            flipped.push(n);
        }
    }

    // display: none の要素の下は、スタイルを持たない
    pub(super) fn clear_below(&mut self, node: u32) {
        if self.doc.has_shadows() {
            return self.clear_flat(node, &mut Default::default());
        }
        for d in self.doc.descendants(NodeId(node)) {
            self.clear_one(d.0);
        }
    }

    // shadow のある文書で、node の下のスタイルを消す。seen にあるものと、その下は、もう消してある
    fn clear_flat(&mut self, node: u32, seen: &mut BTreeSet<u32>) {
        // 表示上の子孫と、表示されない子孫（割り当てのない host の子など）の両方
        let mut stack = alloc::vec![node];
        while let Some(n) = stack.pop() {
            if !seen.insert(n) {
                continue;
            }
            if n != node {
                self.clear_one(n);
            }
            let mut c = self.doc.flat_first_raw(n);
            while c != DNONE {
                stack.push(c);
                c = self.doc.flat_next_raw(c);
            }
            for r in [n, self.doc.shadow_raw(n)] {
                let mut c = if r == DNONE { r } else { self.doc.first_child_raw(r) };
                while c != DNONE {
                    // ほかの slot に入っているものは、その slot の側で決まる
                    if r != n || self.doc.flat_parent_raw(c) == DNONE {
                        stack.push(c);
                    }
                    c = self.doc.next_of(c);
                }
            }
        }
    }

    fn clear_one(&mut self, n: u32) {
        let old = self.styles.node_style[n as usize];
        if old != NONE {
            self.prior.push((n, old));
            self.styles.node_style[n as usize] = NONE;
            self.visited.push(n);
        }
    }

    // 文書の根の要素の、フォントの大きさと行の高さ（rem と rlh の基準）
    fn root_units(&mut self) {
        if self.root != DNONE {
            let rs = self.styles.node_style[self.root as usize];
            if rs != NONE {
                let ids = self.styles.ids.items[rs as usize];
                let text = &self.styles.text.items[ids.text as usize];
                (self.units.rem, self.units.rlh) = (text.font_size, line_height(text));
            }
        }
    }

    // 祖先のブルームフィルタの印を足す・外す
    fn bloom_ancestors(&mut self, node: u32, add: bool) {
        let mut p = self.doc.flat_parent_raw(node);
        while p != DNONE {
            let mut keys = [0u16; 64];
            let mut n = 0;
            self.bloom_keys(p, |h| {
                if n < keys.len() {
                    keys[n] = h;
                    n += 1;
                }
            });
            for &h in &keys[..n] {
                let c = &mut self.bloom[h as usize];
                if add {
                    *c = c.saturating_add(1);
                } else if *c != u8::MAX {
                    *c -= 1;
                }
            }
            p = self.doc.flat_parent_raw(p);
        }
    }
}

// 差分更新の途中で集めるもの
struct Plan {
    // 計算し直す部分木の根。force は子孫すべて、soft は自分だけ（スタイルが変わったときだけ子孫も）
    force: Vec<u32>,
    soft: Vec<u32>,
    // 兄弟への影響: (親, 影響が及ぶ最初の兄弟（NONE ならなし, ALL なら全員）, 子孫まで, 構造の変化か)
    anchors: Vec<(u32, u32, bool, bool)>,
}

const ALL: u32 = DNONE - 1;

impl<'a> Cascade<'a> {
    /// `compute_live` で作った `styles` を、DOM の変更（`changes`）と要素の状態（`states`）に合わせて更新する。
    /// 変わりうる要素だけを計算し直す（結果は全体を計算し直したものと同じ）。
    /// `changes.sheets` が立っているとき（スタイルシートの追加・削除）は、呼び出し側が
    /// `StyleSheets` と `Cascade` を作り直したうえで、新しい `Cascade` でこの関数を呼ぶ。変わったのが shadow の木の中だけに
    /// 響くシートなら、その host から下だけを計算し直すので、フォントの寸法も変わったときは、`compute_live` からやり直す。
    /// 変更が多すぎるときも全体を計算し直す。
    /// 全体を計算し直したときも、前の結果と比べて `Update::layout` / `paint` を返す
    /// （`styles` が `compute_live` で作ったものでないときなど、比べられなければ `damage_all`）
    pub fn update(&self, styles: &mut Styles, doc: &Document, states: &States, changes: &Changes) -> Update {
        let up = self.update_styles(styles, doc, states, changes);
        styles.arrive();
        styles.mark_pseudo();
        styles.apply_zoom();
        styles.apply_axes();
        up
    }

    fn update_styles(&self, styles: &mut Styles, doc: &Document, states: &States, changes: &Changes) -> Update {
        let fresh = |styles: &mut Styles| {
            *styles = self.rebuild(doc, states, styles);
            Update::all()
        };
        let Some(live) = styles.live.as_ref() else { return fresh(styles) };
        let state_changed = live.states != *states;
        let due = styles.due();
        let resized = !styles.containers.resized.is_empty();
        if changes.is_empty() && !state_changed && !due && !resized {
            return Update::default();
        }
        styles.hidden.clear();
        // 文書の根の要素
        let mut root = DNONE;
        for c in doc.children(doc.root()) {
            if doc.kind(c) == NodeKind::Element {
                root = c.0;
                break;
            }
        }
        let doc_level = changes.inserted.iter().any(|&n| doc.is_alive(n) && doc.parent_of(n.0) == doc.root().0)
            || changes.removed.iter().any(|&(p, _)| p == doc.root());
        // 使われなくなったスタイルがたまったら、作り直して捨てる
        if styles.ids.items.len() > live.base_ids * 2 + 4096
            || live.classes.len() > live.base_classes * 2 + 4096
            || styles.node_style.len() > doc.len() * 2 + 1024
        {
            return fresh(styles);
        }
        let deps = &self.deps;
        let relang = deps.has_lang && changes.attrs.iter().any(|a| matches!(a.1, k::LANG | k::DIR));
        // スタイルシートが変わっても、shadow の木の中だけに響くなら、その host から下だけを計算し直す
        let mut sheet_roots = None;
        if changes.sheets
            && live.env == self.env
            && deps.has_ctx.keys().all(|l| live.has.binary_search(l).is_ok())
            // 仮の番号で覚えたカスタムプロパティの名前に、スタイルシート側の番号がついていないこと
            && (self.sheets.atoms.len() == live.sheets.atoms || styles.local_names.texts.iter().all(|name| self.sheets.atoms.get(name).is_none()))
        {
            sheet_roots = self.sheets.changed_roots(&live.sheets);
        }
        if changes.overflow || changes.sheets && sheet_roots.is_none() || root != live.root || doc_level || deps.has || relang {
            return self.recompute_all(styles, doc, states, changes);
        }
        let live = styles.live.take().unwrap_or_else(|| unreachable!());
        let old_styles = core::mem::replace(styles, Styles::new(0));
        let mut live = live;
        let (info, classes, xlat) =
            (core::mem::take(&mut live.info), core::mem::take(&mut live.classes), core::mem::take(&mut live.xlat));
        let mut c = Computer::with_styles(self, doc, old_styles);
        c.info = info;
        c.classes = classes;
        c.xlat = xlat;
        c.trees = core::mem::take(&mut live.trees);
        c.root = root;
        c.resume = true;
        c.explicit = core::mem::take(&mut live.explicit);
        c.match_cache.has_log = live.has_log.take();
        c.results = live.results.keep();
        if sheet_roots.is_some() {
            if self.sheets.atoms.len() != live.sheets.atoms {
                c.translate(changes);
                live.base_classes = c.classes.len();
            }
            live.sheets = self.sheets.sheet_list();
            live.has = self.deps.has_ctx.keys().copied().collect();
        }
        if let Some(l) = &mut c.match_cache.has_log {
            l.next_pass();
        }
        // 時刻だけで変わるもの
        let (mut soft, mut moved) = (Vec::new(), Vec::new());
        if due {
            let explicit = core::mem::take(&mut c.explicit);
            c.advance(&explicit, &mut soft, &mut moved);
            c.explicit = explicit;
        }
        let result = if changes.is_empty() && !state_changed && soft.is_empty() && !resized {
            let mut ds = DamageSet { layout: Vec::new(), paint: Vec::new() };
            ds.moved(&c.styles, &moved);
            let mut up = Update { elements: moved.len() as u32, ..Update::default() };
            ds.finish(doc, &mut up);
            up
        } else {
            let up = self.update_with(&mut c, &mut live, states, changes, &sheet_roots.unwrap_or_default(), soft, &moved);
            c.settle();
            up
        };
        live.explicit = core::mem::take(&mut c.explicit);
        live.has_log = c.match_cache.has_log.take();
        live.results = c.results.keep();
        let mut s = c.styles;
        live.info = c.info;
        live.classes = c.classes;
        live.xlat = c.xlat;
        live.trees = c.trees;
        live.states = *states;
        s.live = Some(live);
        *styles = s;
        if result.full {
            let mut up = self.recompute_all(styles, doc, states, changes);
            if !up.damage_all && !moved.is_empty() {
                let of = |v: Vec<NodeId>| v.into_iter().map(|n| n.0).collect();
                let mut ds = DamageSet { layout: of(core::mem::take(&mut up.layout)), paint: of(core::mem::take(&mut up.paint)) };
                ds.moved(styles, &moved);
                ds.finish(doc, &mut up);
            }
            return up;
        }
        result
    }

    /// display: none の中の node のスタイルを計算する（`Styles::hidden` で読める）。次の更新まで残る
    pub fn reveal(&self, styles: &mut Styles, doc: &Document, node: NodeId) {
        let known = |s: &Styles, n: u32| s.node_style.get(n as usize).copied().filter(|&id| id != NONE).or_else(|| s.hidden.get(&(n, 0)).copied());
        let mut path = Vec::new();
        let mut at = node.0;
        let mut parent = loop {
            if at == DNONE || path.len() > 4096 {
                return;
            }
            if let Some(id) = known(styles, at) {
                break id;
            }
            if doc.kind(NodeId(at)) == NodeKind::Element {
                path.push(at);
            }
            at = doc.flat_parent_raw(at);
        };
        if path.is_empty() || !doc.is_connected(node) {
            return;
        }
        let Some(mut live) = styles.live.take() else { return };
        if path.iter().any(|&n| n as usize >= live.info.len()) {
            styles.live = Some(live);
            return;
        }
        let mut c = Computer::with_styles(self, doc, core::mem::replace(styles, Styles::new(0)));
        c.info = core::mem::take(&mut live.info);
        c.classes = core::mem::take(&mut live.classes);
        c.xlat = core::mem::take(&mut live.xlat);
        c.trees = core::mem::take(&mut live.trees);
        c.root = live.root;
        c.explicit = core::mem::take(&mut live.explicit);
        c.root_units();
        let motions = c.styles.motions.take();
        let shown = core::mem::take(&mut c.styles.pseudo);
        for &n in path.iter().rev() {
            c.bloom_ancestors(n, true);
            let chain = c.chains.intern(&(n | FAKE, u32::MAX));
            parent = c.element(n, parent, &[], chain).0;
            c.bloom_ancestors(n, false);
            c.styles.hidden.insert((n, 0), parent);
        }
        for &n in &path {
            c.styles.node_style[n as usize] = NONE;
        }
        for (n, which, id) in core::mem::replace(&mut c.styles.pseudo, shown) {
            c.styles.hidden.insert((n, which), id);
        }
        c.styles.motions = motions;
        live.explicit = core::mem::take(&mut c.explicit);
        live.info = c.info;
        live.classes = c.classes;
        live.xlat = c.xlat;
        live.trees = c.trees;
        *styles = c.styles;
        styles.live = Some(live);
    }

    // 番号も含めて作り直す。動いているアニメーションは引き継ぐ
    fn rebuild(&self, doc: &Document, states: &States, old: &mut Styles) -> Styles {
        match old.motions.as_ref().map(|m| m.now) {
            Some(now) => self.compute_moving(doc, states, now, Some(old)),
            None => self.compute_live(doc, states),
        }
    }

    // 全体を計算し直す。前の結果と同じ置き場に計算して、番号を比べて変化を調べる
    fn recompute_all(&self, styles: &mut Styles, doc: &Document, states: &States, changes: &Changes) -> Update {
        let mut old = core::mem::replace(styles, Styles::new(0));
        let Some(prev_live) = old.live.take() else {
            *styles = self.rebuild(doc, states, &mut old);
            return Update::all();
        };
        let prev_nodes = core::mem::take(&mut old.node_style);
        let prev_pseudo = core::mem::take(&mut old.pseudo);
        old.node_style = alloc::vec![NONE; doc.len()];
        old.stats = Stats::default();
        if changes.sheets && let Some(m) = &mut old.motions {
            m.refresh();
        }
        let mut c = Computer::with_styles(self, doc, old);
        c.explicit = prev_live.explicit;
        c.log_has();
        c.still = !core::mem::take(&mut c.styles.containers.resized).is_empty() && c.styles.containers.first;
        if c.styles.motions.is_some() {
            let mut nodes = prev_nodes.clone();
            for &n in changes.inserted.iter().filter(|&&n| doc.is_alive(n)) {
                for d in doc.including_descendants(n) {
                    if let Some(s) = nodes.get_mut(d.index()) {
                        *s = NONE;
                    }
                }
            }
            c.prev = Some((nodes, prev_pseudo.clone()));
        }
        c.prepare(states);
        c.run();
        c.settle();
        let elements = c.styles.stats.elements;
        let mut s = c.into_live(states);
        if let Some(l) = s.live.as_mut() {
            // 置き場の大きさの上限は、最初に作ったときのものを引き継ぐ
            l.base_ids = prev_live.base_ids;
        }
        let mut ds = DamageSet { layout: Vec::new(), paint: Vec::new() };
        for n in doc.including_descendants(doc.root()) {
            if doc.kind(n) == NodeKind::Element {
                let old = prev_nodes.get(n.index()).copied().unwrap_or(NONE);
                let mut dm = damage(&s, old, s.node_style[n.index()]);
                if dm != Damage::Layout {
                    dm = dm.max(pseudo_damage(&s, pseudo_of(&prev_pseudo, n.0), pseudo_of(&s.pseudo, n.0)));
                }
                ds.add(n.0, dm);
            }
        }
        ds.structure(doc, changes);
        *styles = s;
        let mut up = Update { full: true, elements, ..Update::default() };
        ds.finish(doc, &mut up);
        up
    }

    fn update_with(&self, c: &mut Computer<'a>, live: &mut Live, states: &States, changes: &Changes, sheet_roots: &[u32], soft: Vec<u32>, moved: &[(u32, u32, u32)]) -> Update {
        let doc = c.doc;
        let deps = &self.deps;
        let len = doc.len();
        // ---- 下ごしらえの表を、文書の大きさに合わせる ----
        let dynamic = doc.atoms().len() - STATIC_COUNT as usize;
        for i in c.xlat.len()..dynamic {
            let name = doc.atoms().name(Atom(STATIC_COUNT + i as u32));
            c.xlat.push(self.sheets.atoms.get(name).map_or(u32::MAX, |a| a.as_u32()));
        }
        c.info.resize(len, ElemInfo::default());
        c.styles.node_style.resize(len, NONE);
        live.mark.resize(len, 0);
        if !c.trees.is_empty() {
            c.trees.resize(len, NONE);
            for h in &changes.hosts {
                let r = doc.shadow_raw(h.0);
                if r != DNONE {
                    c.trees[r as usize] = r;
                }
            }
        } else {
            c.fill_trees();
        }
        // shadow root の番号は、前は要素だったかもしれない
        for h in &changes.hosts {
            let r = doc.shadow_raw(h.0);
            if r != DNONE {
                c.info[r as usize] = ElemInfo::default();
            }
        }
        c.root_units();
        c.old_pseudo = core::mem::take(&mut c.styles.pseudo);

        let mut plan = Plan { force: core::mem::take(&mut c.styles.containers.resized), soft, anchors: Vec::new() };
        c.still = !plan.force.is_empty() && c.styles.containers.first;
        let ok = |c: &Computer<'a>, n: NodeId| {
            doc.is_alive(n) && doc.kind(n) == NodeKind::Element && n.index() < c.info.len() && doc.is_connected(n)
        };

        // ---- 状態の印を外す ----
        let before: Vec<(u32, u16)> = live
            .state_nodes
            .iter()
            .filter(|&&n| (n as usize) < c.info.len())
            .map(|&n| (n, c.info[n as usize].flags & STATE_BITS))
            .collect();
        for &(n, _) in &before {
            c.info[n as usize].flags &= !STATE_BITS;
        }

        // ---- 入れられた部分木: 下ごしらえを作り、スタイルを消す ----
        let mut ins: Vec<u32> =
            changes.inserted.iter().filter(|&&n| doc.is_alive(n) && doc.is_connected(n) && doc.parent_of(n.0) != DNONE).map(|n| n.0).collect();
        prune(doc, live, &mut ins, &[], true, Document::including_parent);
        let ins_set: BTreeSet<u32> = ins.iter().copied().collect();
        let mut flipped: Vec<u32> = Vec::new();
        let mut scratch: Vec<u32> = Vec::new();
        for &r in &ins {
            // 文書順に、子より親を先に
            let nodes: Vec<u32> = doc.including_descendants(NodeId(r)).into_iter().map(|d| d.0).collect();
            if !c.trees.is_empty() {
                for &x in &nodes {
                    c.trees[x as usize] = NONE;
                    let r = doc.shadow_raw(x);
                    if r != DNONE {
                        c.trees[r as usize] = r;
                        c.info[r as usize] = ElemInfo::default();
                    }
                }
                for &x in &nodes {
                    c.tree_of(x);
                }
            }
            for &x in &nodes {
                let e = c.compute_info(x);
                c.info[x as usize] = e;
                c.styles.node_style[x as usize] = NONE;
                c.visited.push(x);
                c.prior.push((x, FRESH));
            }
            for &x in &nodes {
                for p in [x, doc.shadow_raw(x)] {
                    if p != DNONE && doc.first_child_raw(p) != DNONE {
                        c.fix_first_last(p, &mut scratch);
                        scratch.clear();
                    }
                }
            }
        }

        // ---- 属性が変わった要素: 下ごしらえを作り直す ----
        let mut snaps: BTreeMap<u32, (u32, Vec<u32>)> = BTreeMap::new();
        for &(n, _) in &changes.attrs {
            if !ok(c, n) || snaps.contains_key(&n.0) {
                continue;
            }
            let old = c.info[n.index()];
            let old_classes = c.classes[old.class_start as usize..(old.class_start + old.class_count as u32) as usize].to_vec();
            let mut e = c.compute_info(n.0);
            e.flags |= old.flags & (E_FIRST | E_LAST | E_ROOT);
            c.info[n.index()] = e;
            snaps.insert(n.0, (old.id, old_classes));
        }

        // ---- 構造が変わった親: 最初・最後の子の印を直す ----
        let mut parents: Vec<u32> = Vec::new();
        for &(p, _) in &changes.removed {
            if doc.is_alive(p) {
                parents.push(p.0);
            }
        }
        for &n in &ins {
            let p = doc.parent_of(n);
            if p != DNONE {
                parents.push(p);
            }
        }
        for &n in &changes.inserted {
            // 入れてすぐ外された・別の親へ移されたものの、いまの親
            if doc.is_alive(n) && !ins_set.contains(&n.0) {
                let p = doc.parent_of(n.0);
                if p != DNONE {
                    parents.push(p);
                }
            }
        }
        parents.sort_unstable();
        parents.dedup();
        parents.retain(|&p| doc.is_connected(NodeId(p)));
        for &p in &parents {
            c.fix_first_last(p, &mut flipped);
        }

        // ---- 状態の印を付け直す ----
        c.mark_states(states);
        let new_chain = c.state_chain(states);
        // (要素, 変わった状態)
        let mut state_changed: Vec<(u32, u16)> = Vec::new();
        for &(n, old) in &before {
            state_changed.push((n, c.info[n as usize].flags & STATE_BITS ^ old));
        }
        for &n in &new_chain {
            if !before.iter().any(|b| b.0 == n) {
                state_changed.push((n, c.info[n as usize].flags & STATE_BITS));
            }
        }
        state_changed.retain(|s| s.1 != 0);
        live.state_nodes = new_chain;

        // ---- 計算し直す根を集める ----
        let mut cleared = BTreeSet::new();
        for &h in &hosts_of(changes) {
            if ok(c, h) {
                plan.force.push(h.0);
                // 割り当てのない子・使われない slot に入った子・slot の使われない中身は、表示されなくなる
                for p in core::iter::once(h).chain(doc.slots_in(h)) {
                    for x in doc.children(p) {
                        if x.index() < c.styles.node_style.len() {
                            c.clear_one(x.0);
                            c.clear_flat(x.0, &mut cleared);
                        }
                    }
                }
            }
        }
        // 当てるスタイルシートの変わった shadow の木。表示されていないものは、スタイルを持たないままでよい
        for &r in sheet_roots.iter().filter(|&&r| (r as usize) < len) {
            if let Some(h) = doc.shadow_host(NodeId(r))
                && ok(c, h)
                && c.styles.node_style[h.index()] != NONE
            {
                plan.force.push(h.0);
            }
        }
        for &r in &ins {
            plan.force.push(r);
        }
        let mut has_points: Vec<u32> = Vec::new();
        let struct_force = deps.struct_ctx & (ANC | SIBF) != 0;
        let struct_sib = deps.struct_ctx & SIB != 0;
        let _ = struct_sib;
        // 属性
        for &(n, name) in &changes.attrs {
            let Some((old_id, old_classes)) = snaps.get(&n.0) else { continue };
            let ci = c.info[n.index()];
            let new_classes = &c.classes[ci.class_start as usize..(ci.class_start + ci.class_count as u32) as usize];
            let bits_of = |a: u32| deps.ctx.get(a as usize).copied().unwrap_or(0);
            let bits = if name == k::CLASS {
                let mut b = 0u8;
                let mut any = false;
                for &x in new_classes.iter().filter(|x| !old_classes.contains(x)) {
                    b |= bits_of(x);
                    any = true;
                }
                for &x in old_classes.iter().filter(|x| !new_classes.contains(x)) {
                    b |= bits_of(x);
                    any = true;
                }
                if !any {
                    continue;
                }
                // 値が変わったが当てはまる規則に関係するクラスではないとき、b は 0 のまま（自分だけ計算し直す）
                b
            } else if name == k::ID {
                if *old_id == ci.id {
                    continue;
                }
                bits_of(*old_id) | bits_of(ci.id)
            } else if name == k::STYLE {
                0
            } else {
                let a = if name.is_static() { name.as_u32() } else { c.xlat[(name.as_u32() - STATIC_COUNT) as usize] };
                if c.c.attrs_used.get(a as usize).copied().unwrap_or(0) == 0 && !(doc.has_shadows() && doc.atoms().name(name) == "exportparts") {
                    continue;
                }
                bits_of(a)
            };
            let bits = if doc.has_shadows() && doc.atoms().name(name) == "exportparts" { bits | ANC } else { bits };
            if bits & HAS != 0 {
                has_points.push(n.0);
            }
            state_like(&mut plan, doc, deps, n.0, bits & ANC != 0, bits & SIB != 0, bits & SIBF != 0, false);
        }
        // 兄弟・構造
        let push_struct = |plan: &mut Plan, n: u32| {
            state_like(plan, doc, deps, n, struct_force, deps.struct_ctx & SIB != 0, struct_force, true);
        };
        if deps.first_last {
            for &n in &flipped {
                if ok(c, NodeId(n)) && !ins_set.contains(&n) {
                    push_struct(&mut plan, n);
                }
            }
        }
        for &(p, next) in &changes.removed {
            if !doc.is_alive(p) || !doc.is_connected(p) {
                continue;
            }
            if deps.empty && doc.kind(p) == NodeKind::Element {
                push_struct(&mut plan, p.0);
            }
            let start = match next {
                None => DNONE,
                Some(x) if doc.is_alive(x) && doc.parent_of(x.0) == p.0 => x.0,
                Some(_) => ALL,
            };
            plan.anchors.push((p.0, start, struct_force, true));
        }
        for &n in &ins {
            let p = doc.parent_of(n);
            if p == DNONE {
                continue;
            }
            if deps.empty && doc.kind(NodeId(p)) == NodeKind::Element {
                push_struct(&mut plan, p);
            }
            plan.anchors.push((p, doc.next_of(n), struct_force, true));
        }
        // 入れられたが、別の入れられたものの中にある・いまは別の場所にあるもの
        for &n in &changes.inserted {
            if !doc.is_alive(n) || ins_set.contains(&n.0) || !doc.is_connected(n) {
                continue;
            }
            let p = doc.parent_of(n.0);
            if p != DNONE {
                if deps.empty && doc.kind(NodeId(p)) == NodeKind::Element {
                    push_struct(&mut plan, p);
                }
                plan.anchors.push((p, ALL, struct_force, true));
            }
        }
        // テキスト
        if deps.empty {
            for &t in &changes.text {
                if !doc.is_alive(t) {
                    continue;
                }
                let p = doc.parent_of(t.0);
                if p != DNONE && ok(c, NodeId(p)) {
                    push_struct(&mut plan, p);
                }
            }
        }
        // ホストが渡した要素の状態（変わった要素と、その周りの規則の対象を計算し直す）
        if deps.estate {
            for &n in &changes.states {
                if ok(c, n) {
                    state_like(&mut plan, doc, deps, n.0, true, true, true, false);
                }
            }
        }
        // 状態
        if deps.state_used {
            for &(n, bits) in &state_changed {
                if ok(c, NodeId(n)) {
                    let cat = deps.state_ctx(&self.sheets.selectors, bits, &c.info[n as usize], &c.classes);
                    state_like(&mut plan, doc, deps, n, cat & ANC != 0, cat & SIB != 0, cat & SIBF != 0, false);
                }
            }
        }
        // :has() の当てはまり方が変わりうる要素（祖先と前の兄弟）
        if !deps.has_ctx.is_empty() {
            let mut around: Vec<u32> = Vec::new();
            let mut struct_points: Vec<u32> = Vec::new();
            for &(p, _) in &changes.removed {
                if doc.is_alive(p) && doc.is_connected(p) {
                    struct_points.push(p.0);
                }
            }
            for &n in &changes.inserted {
                if doc.is_alive(n) && doc.is_connected(n) && doc.parent_of(n.0) != DNONE {
                    struct_points.push(doc.parent_of(n.0));
                }
            }
            if deps.has_empty {
                for &t in &changes.text {
                    if doc.is_alive(t) && doc.is_connected(t) {
                        has_points.push(doc.parent_of(t.0));
                    }
                }
            }
            if deps.has_state {
                has_points.extend(state_changed.iter().map(|s| s.0));
            }
            if deps.has_estate {
                has_points.extend(changes.states.iter().map(|n| n.0));
            }
            if deps.has_deep {
                for &x in has_points.iter().filter(|&&x| doc.is_alive(NodeId(x))) {
                    around.extend(doc.including_descendants(NodeId(x)).into_iter().map(|d| d.0));
                }
            }
            struct_points.sort_unstable();
            struct_points.dedup();
            for &p in &struct_points {
                if doc.host_of(p) != DNONE {
                    around.push(doc.host_of(p));
                } else if doc.kind(NodeId(p)) != NodeKind::Element {
                    continue;
                } else {
                    has_points.push(p);
                    around.push(p);
                }
                // 子の並びが変わった: 親自身と、（兄弟をたどる :has() があれば）子のすべて
                if deps.has_sib {
                    let mut ch = doc.first_child_raw(p);
                    while ch != DNONE {
                        if doc.kind(NodeId(ch)) == NodeKind::Element {
                            around.push(ch);
                        }
                        ch = doc.next_of(ch);
                    }
                }
            }
            has_points.sort_unstable();
            has_points.dedup();
            for &x in &has_points {
                if doc.is_alive(NodeId(x)) && doc.is_connected(NodeId(x)) {
                    has_anchors(&mut around, doc, x, deps.has_sib);
                }
            }
            // 実際に結果が変わったものだけ、頼っている要素を計算し直す
            around.sort_unstable();
            around.dedup();
            around.retain(|&n| ok(c, NodeId(n)));
            for n in around {
                for list in c.has_changes(n) {
                    let cat = deps.has_ctx.get(&list).copied().unwrap_or(0);
                    state_like(&mut plan, doc, deps, n, cat & ANC != 0, cat & SIB != 0, cat & SIBF != 0, false);
                }
            }
        }
        // 兄弟の範囲を根にする
        self.expand_anchors(c, live, &mut plan);

        // ---- 整理して計算する ----
        let mut force = core::mem::take(&mut plan.force);
        force.retain(|&n| ok(c, NodeId(n)));
        let mut soft = core::mem::take(&mut plan.soft);
        soft.retain(|&n| ok(c, NodeId(n)));
        prune(doc, live, &mut force, &[], true, Document::flat_parent_raw);
        prune(doc, live, &mut soft, &force, false, Document::flat_parent_raw);
        // 文書の根の要素を計算し直すなら、全体を計算し直すのと同じ。
        // 自分だけでよい根（:has() の祖先など）は、先に計算して変わらなければそのまま続ける
        let root_soft = soft.iter().position(|&n| n == c.root);
        if let Some(i) = root_soft.filter(|_| !force.contains(&c.root)) {
            soft.remove(i);
            let old = c.styles.node_style[c.root as usize];
            let (style, ..) = c.element(c.root, NONE, &[], NONE);
            c.styles.node_style[c.root as usize] = style;
            if style != old {
                c.styles.node_style[c.root as usize] = old;
                c.styles.pseudo = core::mem::take(&mut c.old_pseudo);
                return Update { full: true, ..Update::default() };
            }
        }
        if force.contains(&c.root) {
            c.styles.pseudo = core::mem::take(&mut c.old_pseudo);
            return Update { full: true, ..Update::default() };
        }
        let mut roots = Vec::new();
        let mut cleared = BTreeSet::new();
        for (list, is_force) in [(&soft, false), (&force, true)] {
            for &r in list {
                roots.push(NodeId(r));
                let p = doc.flat_parent_raw(r);
                let ps = if p == DNONE { NONE } else { c.styles.node_style[p as usize] };
                let hidden = ps == NONE || {
                    let ids = c.styles.ids.items[ps as usize];
                    c.styles.boxs.items[ids.boxs as usize].display == Display::None
                };
                if hidden {
                    c.clear_one(r);
                    c.clear_flat(r, &mut cleared);
                    continue;
                }
                let old = c.styles.node_style[r as usize];
                // 祖先の印を、この部分木のために用意する
                c.bloom_ancestors(r, true);
                let pc = c.chains.intern(&(p | FAKE, u32::MAX));
                c.walk(r, ps, pc, if is_force || old == NONE { None } else { Some(old) });
                c.bloom_ancestors(r, false);
            }
        }
        let old_pseudo = core::mem::take(&mut c.old_pseudo);
        // ---- ::before / ::after の一覧を作り直す ----
        // 計算（と消去）の記録。最後に計算した結果の ::before / ::after だけを残す
        let mut events: Vec<(u32, u32)> = c.visited.iter().enumerate().map(|(i, &e)| (e, i as u32)).collect();
        events.sort_unstable();
        let last_of = |el: u32| -> Option<u32> {
            let end = events.partition_point(|e| e.0 <= el);
            if end > 0 && events[end - 1].0 == el { Some(events[end - 1].1) } else { None }
        };
        let fresh = core::mem::take(&mut c.styles.pseudo);
        let seq = core::mem::take(&mut c.pseudo_seq);
        let mut merged: Vec<(u32, u8, u32)> =
            old_pseudo.iter().filter(|e| last_of(e.0).is_none()).copied().collect();
        for (e, s) in fresh.into_iter().zip(seq) {
            if last_of(e.0) == Some(s) {
                merged.push(e);
            }
        }
        merged.sort_unstable();
        // ---- 変化の種類 ----
        let mut prior = core::mem::take(&mut c.prior);
        prior.sort_by_key(|p| p.0); // 同じ要素は最初の記録（計算前のスタイル）を使う
        prior.dedup_by_key(|p| p.0);
        let mut ds = DamageSet { layout: Vec::new(), paint: Vec::new() };
        for &(el, old) in &prior {
            if old == FRESH || !doc.is_connected(NodeId(el)) {
                continue;
            }
            let mut d = damage(&c.styles, old, c.styles.node_style[el as usize]);
            if d != Damage::Layout {
                d = d.max(pseudo_damage(&c.styles, pseudo_of(&old_pseudo, el), pseudo_of(&merged, el)));
            }
            ds.add(el, d);
        }
        ds.moved(&c.styles, moved);
        ds.structure(doc, changes);
        c.styles.pseudo = merged;
        let n_visited = {
            let mut v = core::mem::take(&mut c.visited);
            v.sort_unstable();
            v.dedup();
            v.len()
        };
        let mut up = Update { full: false, roots, elements: n_visited as u32, ..Update::default() };
        ds.finish(doc, &mut up);
        up
    }

    // anchors（親ごとの、影響が及ぶ最初の兄弟）を、計算し直す根にする
    fn expand_anchors(&self, c: &mut Computer<'a>, live: &mut Live, plan: &mut Plan) {
        let doc = c.doc;
        let deps = &self.deps;
        if plan.anchors.is_empty() {
            return;
        }
        plan.anchors.sort_unstable_by_key(|a| a.0);
        let mut i = 0;
        while i < plan.anchors.len() {
            let p = plan.anchors[i].0;
            let mut j = i;
            let (mut force, mut any_all, mut structural) = (false, false, false);
            live.mark_cur = live.mark_cur.wrapping_add(1);
            let cur = live.mark_cur;
            let mut starts: Vec<u32> = Vec::new();
            while j < plan.anchors.len() && plan.anchors[j].0 == p {
                let (_, start, f, st) = plan.anchors[j];
                force |= f;
                structural |= st;
                if start == ALL {
                    any_all = true;
                } else if start != DNONE {
                    live.mark[start as usize] = cur;
                    starts.push(start);
                }
                j += 1;
            }
            i = j;
            // 構造の変化なら位置に頼る規則（nth など）も、属性・状態の変化なら兄弟結合子と nth-of だけが対象
            let all_following = deps.later || (structural && deps.nth_fwd);
            let all = deps.nth_of || (structural && deps.nth_back);
            if !doc.is_alive(NodeId(p)) || !all_following && !all && deps.next_k == 0 {
                continue;
            }
            let push = |plan: &mut Plan, n: u32| {
                if c.info[n as usize].flags & E_ELEMENT != 0 {
                    if force {
                        plan.force.push(n);
                    } else {
                        plan.soft.push(n);
                    }
                    true
                } else {
                    false
                }
            };
            if all || any_all {
                let mut n = doc.first_child_raw(p);
                while n != DNONE {
                    push(plan, n);
                    n = doc.next_of(n);
                }
            } else if all_following {
                // いちばん前の起点から後ろすべて
                let mut n = doc.first_child_raw(p);
                let mut on = false;
                while n != DNONE {
                    on |= live.mark[n as usize] == cur;
                    if on {
                        push(plan, n);
                    }
                    n = doc.next_of(n);
                }
            } else {
                // 起点ごとに、続く k 個の要素
                for &s in &starts {
                    let (mut n, mut left) = (s, deps.next_k);
                    while n != DNONE && left > 0 {
                        if push(plan, n) {
                            left -= 1;
                        }
                        n = doc.next_of(n);
                    }
                }
            }
        }
    }
}

const STATE_BITS: u16 = E_HOVER | E_ACTIVE | E_FOCUS | E_FOCUS_WITHIN | E_TARGET;

// 要素 n に、スタイルに影響する変化があった。anc: 子孫に響く / sib: あとの兄弟に響く / sibf: 兄弟の子孫にも響く
#[allow(clippy::too_many_arguments)]
fn state_like(plan: &mut Plan, doc: &Document, _deps: &Deps, n: u32, anc: bool, sib: bool, sibf: bool, structural: bool) {
    if anc {
        plan.force.push(n);
    } else {
        plan.soft.push(n);
    }
    if sib {
        let p = doc.parent_of(n);
        if p != DNONE {
            plan.anchors.push((p, doc.next_of(n), sibf, structural));
        }
    }
}

// x の変化で :has() の当てはまり方が変わりうる要素（祖先と、sib なら x と祖先の前の兄弟）を集める
fn has_anchors(out: &mut Vec<u32>, doc: &Document, x: u32, sib: bool) {
    let mut y = x;
    loop {
        if sib {
            let mut p = doc.prev_of(y);
            while p != DNONE {
                if doc.kind(NodeId(p)) == NodeKind::Element {
                    out.push(p);
                }
                p = doc.prev_of(p);
            }
        }
        let p = doc.parent_of(y);
        if p == DNONE || doc.kind(NodeId(p)) != NodeKind::Element {
            // :host:has() は shadow の中を見る
            if p != DNONE && doc.host_of(p) != DNONE {
                out.push(doc.host_of(p));
            }
            break;
        }
        out.push(p);
        y = p;
    }
}

// 祖先もリストに入っている根を取り除く。also にあるものの子孫も取り除く。重複も除く
fn prune(doc: &Document, live: &mut Live, list: &mut Vec<u32>, also: &[u32], cover: bool, up: fn(&Document, u32) -> u32) {
    if list.is_empty() {
        return;
    }
    list.sort_unstable();
    list.dedup();
    live.mark_cur = live.mark_cur.wrapping_add(1);
    let cur = live.mark_cur;
    // 強制の根は祖先として覆うが、soft の根は自分だけなので覆わない
    for &n in also.iter().chain(if cover { list.as_slice() } else { &[] }) {
        live.mark[n as usize] = cur;
    }
    let mut kept = Vec::with_capacity(list.len());
    for &n in list.iter() {
        let mut p = up(doc, n);
        let mut covered = false;
        while p != DNONE {
            if live.mark[p as usize] == cur {
                covered = true;
                break;
            }
            p = up(doc, p);
        }
        if !covered {
            kept.push(n);
        }
    }
    *list = kept;
}
