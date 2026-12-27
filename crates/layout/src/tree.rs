// 並べる木: 文書の flat tree に、::before / ::after の箱とその中身を加えたもの
use alloc::string::String;
use core::ops::Deref;

use engine::css::{Axes, Pseudo, Style, Styles};
use engine::{Atom, Document, Namespace, NodeId, NodeKind, names};

use crate::counter::{Counters, Run};

// 擬似要素のノードの番号: 1 | ::after | ::backdrop（両方なら ::first-letter）| 中身の番号 + 1（5 ビット。0 は擬似要素の箱）| 元の要素の番号（24 ビット）
const GENERATED: u32 = 1 << 31;
const AFTER: u32 = 1 << 30;
const BACKDROP: u32 = 1 << 29;
const ITEM_SHIFT: u32 = 24;
const ITEM_MASK: u32 = 31;
const HOST_MASK: u32 = (1 << ITEM_SHIFT) - 1;

/// 擬似要素のノードか
#[inline]
pub(crate) fn is_generated(n: NodeId) -> bool {
    n.index() as u32 & GENERATED != 0
}

pub(crate) fn box_of(host: NodeId, which: Pseudo) -> NodeId {
    let side = match which {
        Pseudo::After => AFTER,
        Pseudo::Backdrop => BACKDROP,
        Pseudo::FirstLetter => AFTER | BACKDROP,
        _ => 0,
    };
    NodeId::from_index((GENERATED | side | host.index() as u32) as usize)
}

/// 擬似要素のノードなら、元の要素の番号
pub(crate) fn host_of(i: u32) -> u32 {
    if i & GENERATED != 0 { i & HOST_MASK } else { i }
}

/// 擬似要素の箱の種類の数
pub(crate) const KINDS: usize = 4;

/// 擬似要素の箱なら、元の要素の番号と、箱の種類の番号
pub(crate) fn generated_box(n: NodeId) -> Option<(usize, usize)> {
    let i = n.index() as u32;
    (i & GENERATED != 0).then_some(((i & HOST_MASK) as usize, (i >> BACKDROP.trailing_zeros()) as usize % KINDS))
}

/// (元の要素, 種類, 中身の番号 + 1)
fn parts(n: NodeId) -> (NodeId, Pseudo, usize) {
    let i = n.index() as u32;
    let which = match i & (AFTER | BACKDROP) {
        AFTER => Pseudo::After,
        BACKDROP => Pseudo::Backdrop,
        0 => Pseudo::Before,
        _ => Pseudo::FirstLetter,
    };
    (NodeId::from_index((i & HOST_MASK) as usize), which, (i >> ITEM_SHIFT & ITEM_MASK) as usize)
}

#[derive(Clone, Copy)]
pub(crate) struct Tree<'a> {
    pub doc: &'a Document,
    pub styles: &'a Styles,
    pub counters: &'a Counters,
}

impl Deref for Tree<'_> {
    type Target = Document;

    fn deref(&self) -> &Document {
        self.doc
    }
}

impl<'a> Tree<'a> {
    fn pseudo(&self, host: NodeId, which: Pseudo) -> Option<NodeId> {
        if host.index() as u32 > HOST_MASK {
            return None;
        }
        self.styles.pseudo(host, which).map(|_| box_of(host, which))
    }

    /// 最初の文字を ::first-letter の箱に分けた字なら、その箱（箱の次が残りの字）
    #[inline]
    fn lettered(&self, n: Option<NodeId>) -> Option<NodeId> {
        match self.counters.letter(n?) {
            Some(l) => Some(box_of(NodeId::from_index(l.host as usize), Pseudo::FirstLetter)),
            None => n,
        }
    }

    /// 字のノードの出どころ: 文書の字のノードと、その中での始まり（UTF-16）。文書にない字なら None
    pub fn source(&self, n: NodeId) -> Option<(NodeId, u32)> {
        let before = |t: NodeId, end: u32| self.doc.text(t)[..end as usize].encode_utf16().count() as u32;
        if !is_generated(n) {
            return Some((n, self.counters.letter(n).map_or(0, |l| before(n, l.end))));
        }
        let (host, which, _) = parts(n);
        let text = self.counters.lettered(host).filter(|_| which == Pseudo::FirstLetter)?;
        Some((text, before(text, self.counters.letter(text)?.start)))
    }

    fn run(&self, n: NodeId) -> Option<&'a Run> {
        let (host, which, item) = parts(n);
        self.counters.runs(host, which).get(item.checked_sub(1)?)
    }

    /// 擬似要素の中身の画像の URL
    pub fn generated_image(&self, n: NodeId) -> Option<&'a str> {
        match is_generated(n).then(|| self.run(n))?? {
            Run::Image(url) => Some(url),
            _ => None,
        }
    }

    #[inline]
    pub fn kind(&self, n: NodeId) -> NodeKind {
        if is_generated(n) {
            return if matches!(self.run(n), Some(Run::Text(_))) { NodeKind::Text } else { NodeKind::Element };
        }
        self.doc.kind(n)
    }

    #[inline]
    pub fn tag(&self, n: NodeId) -> Atom {
        if is_generated(n) { Atom::EMPTY } else { self.doc.tag(n) }
    }

    #[inline]
    pub fn namespace(&self, n: NodeId) -> Namespace {
        if is_generated(n) { Namespace::Html } else { self.doc.namespace(n) }
    }

    #[inline]
    pub fn is_html(&self, n: NodeId, name: Atom) -> bool {
        !is_generated(n) && self.doc.is_html(n, name)
    }

    #[inline]
    pub fn attr(&self, n: NodeId, name: Atom) -> Option<&'a str> {
        if is_generated(n) { None } else { self.doc.attr(n, name) }
    }

    pub fn attrs(&self, n: NodeId) -> &'a [engine::Attr] {
        if is_generated(n) { &[] } else { self.doc.attrs(n) }
    }

    pub fn text(&self, n: NodeId) -> &'a str {
        if is_generated(n) {
            return if let Some(Run::Text(s)) = self.run(n) { s } else { "" };
        }
        let s = self.doc.text(n);
        self.counters.letter(n).map_or(s, |l| &s[l.end as usize..])
    }

    pub fn parent(&self, n: NodeId) -> Option<NodeId> {
        if is_generated(n) { self.flat_parent(n) } else { self.doc.parent(n) }
    }

    pub fn first_child(&self, n: NodeId) -> Option<NodeId> {
        if is_generated(n) { None } else { self.doc.first_child(n) }
    }

    pub fn flat_parent(&self, n: NodeId) -> Option<NodeId> {
        if is_generated(n) {
            let (host, which, item) = parts(n);
            return match self.counters.lettered(host) {
                _ if item != 0 => Some(box_of(host, which)),
                Some(text) if which == Pseudo::FirstLetter => self.doc.flat_parent(text),
                _ => Some(host),
            };
        }
        self.doc.flat_parent(n)
    }

    /// 閉じた <details> か（最初の <summary> だけを並べる）
    fn is_closed(&self, n: NodeId) -> bool {
        self.doc.is_html(n, names::DETAILS) && self.doc.attr(n, names::OPEN).is_none()
    }

    fn doc_first_child(&self, n: NodeId) -> Option<NodeId> {
        if self.is_closed(n) {
            return self.doc.children(n).find(|&c| self.doc.is_html(c, names::SUMMARY));
        }
        self.doc.flat_first_child(n)
    }

    pub fn flat_first_child(&self, n: NodeId) -> Option<NodeId> {
        if is_generated(n) {
            let (host, which, item) = parts(n);
            return (item == 0 && !self.counters.runs(host, which).is_empty()).then(|| item_of(n, 1));
        }
        self.pseudo(n, Pseudo::Before).or_else(|| self.lettered(self.doc_first_child(n))).or_else(|| self.pseudo(n, Pseudo::After))
    }

    pub fn flat_next_sibling(&self, n: NodeId) -> Option<NodeId> {
        if is_generated(n) {
            let (host, which, item) = parts(n);
            return match which {
                _ if item > 0 => (item < self.counters.runs(host, which).len()).then(|| item_of(box_of(host, which), item + 1)),
                Pseudo::FirstLetter => self.counters.lettered(host),
                Pseudo::Before => self.lettered(self.doc_first_child(host)).or_else(|| self.pseudo(host, Pseudo::After)),
                _ => None,
            };
        }
        let next = self.doc.flat_next_sibling(n).filter(|_| !self.doc.flat_parent(n).is_some_and(|p| self.is_closed(p)));
        self.lettered(next).or_else(|| self.pseudo(self.doc.flat_parent(n)?, Pseudo::After))
    }

    /// 次の字のノード。間に要素があれば None
    pub fn next_text(&self, n: NodeId) -> Option<NodeId> {
        core::iter::successors(self.flat_next_sibling(n), |&n| self.flat_next_sibling(n)).find(|&n| matches!(self.kind(n), NodeKind::Text | NodeKind::Element)).filter(|&n| self.kind(n) == NodeKind::Text)
    }

    /// 字のノード n の前にも、間に要素のない字のノードがあるか
    pub fn follows_text(&self, n: NodeId) -> bool {
        // 擬似要素の中では、続く字は 1 つにまとめてある。前に ::first-letter の箱があれば、そこで切れる
        if is_generated(n) || self.counters.letter(n).is_some() {
            return false;
        }
        core::iter::successors(self.doc.flat_prev_sibling(n), |&n| self.doc.flat_prev_sibling(n)).find(|&n| matches!(self.doc.kind(n), NodeKind::Text | NodeKind::Element)).is_some_and(|n| self.doc.kind(n) == NodeKind::Text)
    }

    pub fn flat_children(self, n: NodeId) -> impl Iterator<Item = NodeId> + use<'a> {
        core::iter::successors(self.flat_first_child(n), move |&c| self.flat_next_sibling(c))
    }
}

fn item_of(pseudo: NodeId, item: usize) -> NodeId {
    NodeId::from_index(pseudo.index() | item << ITEM_SHIFT)
}

/// 計算済みスタイル。擬似要素のノードも引ける。辺と縦横は、いま並べている向き（1）の論理のもの
#[derive(Clone, Copy)]
pub(crate) struct TreeStyles<'a>(pub &'a Styles, pub Axes);

impl Deref for TreeStyles<'_> {
    type Target = Styles;

    fn deref(&self) -> &Styles {
        self.0
    }
}

impl<'a> TreeStyles<'a> {
    #[inline]
    pub fn get(&self, n: NodeId) -> Option<Style<'a>> {
        if !is_generated(n) {
            return self.0.used_along(n, self.1);
        }
        let (host, which, item) = parts(n);
        let st = self.0.used_pseudo_along(host, which, self.1)?;
        Some(if item == 0 { st } else { self.0.anonymous(st) })
    }

    /// zoom で伸ばしていないスタイル。svg の中身は、絵にしてからまとめて伸ばす
    pub fn plain(&self, n: NodeId) -> Option<Style<'a>> {
        self.0.get(n)
    }

    pub fn zoom(&self, n: NodeId) -> i32 {
        self.0.zoom(NodeId::from_index(host_of(n.index() as u32) as usize))
    }

    pub fn string(&self, id: u32) -> &'a str {
        self.0.string(id)
    }

    pub fn pseudo(&self, n: NodeId, which: Pseudo) -> Option<Style<'a>> {
        if is_generated(n) { None } else { self.0.used_pseudo_along(n, which, self.1) }
    }
}

/// 擬似要素の中身 1 つに入る項目の数の上限
pub(crate) const MAX_RUNS: usize = ITEM_MASK as usize;

/// 字の続きなら最後の字に足し、そうでなければ新しく作る
pub(crate) fn push_text(runs: &mut alloc::vec::Vec<Run>, s: &str) {
    if s.is_empty() {
        return;
    }
    if let Some(Run::Text(t)) = runs.last_mut() {
        t.push_str(s);
    } else if runs.len() < MAX_RUNS {
        runs.push(Run::Text(String::from(s)));
    }
}
