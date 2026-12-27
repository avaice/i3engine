//! CSS カウンタ（CSS Lists 3）。並べる前に文書順で一度たどり、list-item の番号と content の counter() の文字を決める

use alloc::collections::BTreeMap;
use alloc::string::String;
use alloc::vec::Vec;
use core::cmp::Ordering;

use engine::css::{BoxStyle, ContentItem, Display, Float, Position, Pseudo, Style, Styles};
use engine::{Document, NodeId, NodeKind, names};

use crate::text::counter_str;
use crate::tree::{MAX_RUNS, push_text};

/// 作ったカウンタ。owner は作った要素の親の深さ（その親の中でだけ生きる）
struct Inst<'a> {
    name: &'a str,
    val: i32,
    owner: usize,
    /// ol reversed のカウンタ（暗黙の増分が -1）
    reversed: bool,
}

/// 擬似要素の content の 1 項目（続く字は 1 つにまとめる）
#[derive(PartialEq)]
pub(crate) enum Run {
    Text(String),
    Image(String),
}

#[derive(Default)]
pub(crate) struct Counters {
    /// display: list-item の要素 → list-item カウンタの値
    pub ordinals: BTreeMap<u32, i32>,
    /// (要素, 疑似要素) → content の中身
    pub runs: BTreeMap<(u32, u8), Vec<Run>>,
    /// 最初の文字を ::first-letter の箱に分けた字のノード
    letters: BTreeMap<u32, Letter>,
    /// ::first-letter の付いた要素 → その字のノード
    hosts: BTreeMap<u32, u32>,
}

/// ::first-letter に入る字の範囲（start..end、バイト）
#[derive(PartialEq, Clone, Copy)]
pub(crate) struct Letter {
    pub host: u32,
    /// 字のノードの親
    parent: u32,
    pub start: u32,
    pub end: u32,
}

impl Counters {
    pub(crate) fn compute(doc: &Document, styles: &Styles) -> Counters {
        let mut w = Walk { doc, styles, insts: Vec::new(), out: Counters::default(), depth: 0, quotes: 0 };
        w.run();
        w.out
    }

    /// 前回 old から値が変わった（増えた・なくなった）要素を out に加える
    pub(crate) fn changed(&self, old: &Counters, out: &mut Vec<u32>) {
        diff(&self.ordinals, &old.ordinals, |&n| out.push(crate::tree::host_of(n)));
        diff(&self.runs, &old.runs, |&(n, _)| out.push(n));
        diff(&self.letters, &old.letters, |n| out.extend([self, old].iter().filter_map(|c| Some(c.letters.get(n)?.parent))));
    }

    #[inline]
    pub(crate) fn letter(&self, text: NodeId) -> Option<&Letter> {
        if self.letters.is_empty() { None } else { self.letters.get(&(text.index() as u32)) }
    }

    pub(crate) fn lettered(&self, host: NodeId) -> Option<NodeId> {
        self.hosts.get(&(host.index() as u32)).map(|&t| NodeId::from_index(t as usize))
    }

    pub(crate) fn runs(&self, node: NodeId, which: Pseudo) -> &[Run] {
        self.runs.get(&(node.index() as u32, which as u8)).map_or(&[], |v| v)
    }
}

/// 片方にしかないキーと、値の違うキー
fn diff<K: Ord, V: PartialEq>(new: &BTreeMap<K, V>, old: &BTreeMap<K, V>, mut f: impl FnMut(&K)) {
    let (mut a, mut b) = (new.iter().peekable(), old.iter().peekable());
    loop {
        let order = match (a.peek(), b.peek()) {
            (Some(x), Some(y)) => x.0.cmp(y.0),
            (Some(_), None) => Ordering::Less,
            (None, Some(_)) => Ordering::Greater,
            (None, None) => return,
        };
        let x = if order != Ordering::Greater { a.next() } else { None };
        let y = if order != Ordering::Less { b.next() } else { None };
        if let Some((k, _)) = x.or(y).filter(|_| x != y) {
            f(k);
        }
    }
}

struct Walk<'a> {
    doc: &'a Document,
    styles: &'a Styles,
    insts: Vec<Inst<'a>>,
    out: Counters,
    depth: usize,
    /// 開いている引用符の数
    quotes: usize,
}

/// 中身を字として並べない要素
fn replaced(doc: &Document, n: NodeId) -> bool {
    let tag = doc.tag(n);
    !doc.is_html(n, tag)
        || matches!(
            tag,
            names::BR | names::IMG | names::INPUT | names::TEXTAREA | names::SELECT | names::BUTTON | names::CANVAS | names::VIDEO | names::AUDIO | names::IFRAME
                | names::OBJECT | names::EMBED | names::METER | names::PROGRESS
        )
}

enum First {
    Found(NodeId),
    /// 字の前に、字でない中身がある
    Stop,
    Empty,
}

const MAX_INSTS: usize = 1 << 16;

impl<'a> Walk<'a> {
    fn run(&mut self) {
        let doc = self.doc;
        // display: contents の要素は箱がないので、その中のカウンタは親の中にあるものとして扱う
        let mut frames: Vec<(NodeId, usize, bool)> = Vec::new();
        let mut boxes = 0;
        let mut next = doc.flat_first_child(doc.root());
        loop {
            let Some(node) = next else {
                let Some((top, len, contents)) = frames.pop() else { break };
                self.depth = boxes;
                if self.styles.has_pseudo(top) {
                    self.pseudo(top, Pseudo::After);
                }
                if !contents {
                    boxes -= 1;
                    self.insts.truncate(len);
                }
                next = doc.flat_next_sibling(top);
                continue;
            };
            if doc.kind(node) != NodeKind::Element {
                next = doc.flat_next_sibling(node);
                continue;
            }
            let Some(st) = self.styles.get(node) else {
                next = doc.flat_next_sibling(node);
                continue;
            };
            let contents = st.boxs.display == Display::Contents;
            self.depth = boxes;
            if !contents {
                self.element(node, &st.boxs, true, node.index() as u32);
                boxes += 1;
            }
            frames.push((node, self.insts.len(), contents));
            self.depth = boxes;
            if self.styles.has_pseudo(node) {
                self.pseudo(node, Pseudo::Marker);
                self.pseudo(node, Pseudo::Before);
                self.letter(node, &st.boxs);
            }
            next = doc.flat_first_child(node);
        }
    }

    fn find(&self, name: &str) -> Option<usize> {
        self.insts.iter().rposition(|i| i.name == name)
    }

    fn reset(&mut self, name: &'a str, val: i32, reversed: bool) {
        // 同じ親の下の兄弟が作ったカウンタは置き換える
        if let Some(i) = self.insts.iter().rposition(|c| c.name == name && c.owner >= self.depth) {
            self.insts.remove(i);
        }
        if self.insts.len() < MAX_INSTS {
            self.insts.push(Inst { name, val, owner: self.depth, reversed });
        }
    }

    /// 無ければ、この要素で 0 のカウンタを作る
    fn get(&mut self, name: &'a str) -> usize {
        match self.find(name) {
            Some(i) => i,
            None => {
                self.reset(name, 0, false);
                self.insts.len() - 1
            }
        }
    }

    fn element(&mut self, node: NodeId, b: &BoxStyle, html: bool, id: u32) {
        let doc = self.doc;
        let styles = self.styles;
        // HTML の ol / ul などは list-item カウンタを作る
        let tag = doc.tag(node);
        if html && doc.is_html(node, tag) && matches!(tag, names::OL | names::UL | names::MENU | names::DIR) {
            let (mut start, mut reversed) = (0, false);
            if tag == names::OL {
                reversed = doc.attr(node, names::REVERSED).is_some();
                let given = doc.attr(node, names::START).and_then(|v| v.trim().parse::<i32>().ok());
                start = match given {
                    Some(s) => s,
                    None if reversed => {
                        // 最初に value を持つ項目から逆算する（なければ項目の数）
                        let mut items = 0;
                        let mut from = None;
                        for c in doc.children(node).filter(|&c| doc.is_html(c, names::LI)) {
                            if from.is_none() {
                                from = doc.attr(c, names::VALUE).and_then(|v| v.trim().parse::<i32>().ok()).map(|v| v.saturating_add(items));
                            }
                            items += 1;
                        }
                        from.unwrap_or(items)
                    }
                    None => 1,
                };
                start = if reversed { start.saturating_add(1) } else { start.saturating_sub(1) };
            }
            self.reset("list-item", start, reversed);
        }
        for &(n, v) in styles.counters(b.counter_reset) {
            self.reset(styles.string(n), v, false);
        }
        let inc = styles.counters(b.counter_increment);
        for &(n, v) in inc {
            let i = self.get(styles.string(n));
            self.insts[i].val = self.insts[i].val.saturating_add(v);
        }
        let item = b.display == Display::ListItem;
        if item && !inc.iter().any(|&(n, _)| styles.string(n) == "list-item") {
            let i = self.get("list-item");
            let step = if self.insts[i].reversed { -1 } else { 1 };
            self.insts[i].val = self.insts[i].val.saturating_add(step);
        }
        if item && html && doc.is_html(node, names::LI) {
            if let Some(v) = doc.attr(node, names::VALUE).and_then(|v| v.trim().parse::<i32>().ok()) {
                let i = self.get("list-item");
                self.insts[i].val = v;
            }
        }
        for &(n, v) in styles.counters(b.counter_set) {
            let i = self.get(styles.string(n));
            self.insts[i].val = v;
        }
        if item {
            let i = self.get("list-item");
            let v = self.insts[i].val;
            self.out.ordinals.insert(id, v);
        }
    }

    /// ::first-letter の付いたブロックコンテナなら、最初の文字を探して分ける
    fn letter(&mut self, node: NodeId, b: &BoxStyle) {
        use Display::*;
        if self.styles.pseudo(node, Pseudo::FirstLetter).is_none() || !matches!(b.display, Block | FlowRoot | InlineBlock | ListItem | TableCell | TableCaption) {
            return;
        }
        if replaced(self.doc, node) {
            return;
        }
        let First::Found(text) = self.first_text(node, 0) else { return };
        let s = self.doc.text(text);
        let Some((start, end)) = crate::text::first_letter(s) else { return };
        let keeps = |n: NodeId| self.styles.get(n).is_some_and(|st| st.text.white_space_collapse != engine::css::WhiteSpaceCollapse::Collapse);
        if start > 0 && self.doc.flat_parent(text).is_some_and(keeps) {
            return;
        }
        let id = text.index() as u32;
        let host = node.index() as u32;
        let parent = self.doc.flat_parent(text).map_or(host, |p| p.index() as u32);
        // 外側の ::first-letter と重なったら、内側を使う
        if let Some(outer) = self.out.letters.insert(id, Letter { host, parent, start: start as u32, end: end as u32 }) {
            self.out.hosts.remove(&outer.host);
            self.out.runs.remove(&(outer.host, Pseudo::FirstLetter as u8));
        }
        self.out.hosts.insert(host, id);
        self.out.runs.insert((host, Pseudo::FirstLetter as u8), alloc::vec![Run::Text(String::from(&s[start..end]))]);
    }

    /// node の最初の行の先頭にある字
    fn first_text(&self, node: NodeId, depth: u32) -> First {
        use Display::*;
        let doc = self.doc;
        if depth > 64 || self.styles.pseudo(node, Pseudo::Before).is_some_and(|b| b.boxs.float == Float::None && !matches!(b.boxs.position, Position::Absolute | Position::Fixed)) {
            return First::Stop;
        }
        let mut next = doc.flat_first_child(node);
        while let Some(c) = next {
            next = doc.flat_next_sibling(c);
            match doc.kind(c) {
                NodeKind::Text if doc.text(c).chars().all(|c| c.is_ascii_whitespace()) => continue,
                NodeKind::Text => return First::Found(c),
                NodeKind::Element => {}
                _ => continue,
            }
            let Some(st) = self.styles.get(c) else { continue };
            if st.boxs.display == None || st.boxs.float != Float::None || matches!(st.boxs.position, Position::Absolute | Position::Fixed) {
                continue;
            }
            if replaced(doc, c) || !matches!(st.boxs.display, Inline | Contents | Block | FlowRoot | ListItem) {
                return First::Stop;
            }
            match self.first_text(c, depth + 1) {
                // 空のブロックのあとは、最初の行ではない
                First::Empty if !matches!(st.boxs.display, Inline | Contents) => return First::Stop,
                First::Empty => {}
                found => return found,
            }
        }
        First::Empty
    }

    fn pseudo(&mut self, node: NodeId, which: Pseudo) {
        let styles = self.styles;
        let Some(ps) = styles.pseudo(node, which) else { return };
        if ps.boxs.display == Display::None {
            return;
        }
        if ps.boxs.display != Display::Contents {
            let id = if which == Pseudo::Marker { node.index() as u32 } else { crate::tree::box_of(node, which).index() as u32 };
            self.element(node, &ps.boxs, false, id);
        }
        let mut runs: Vec<Run> = Vec::new();
        for it in styles.content(ps.boxs.content) {
            match *it {
                ContentItem::Text(id) => push_text(&mut runs, styles.string(id)),
                ContentItem::Attr(id, or) => {
                    let doc = self.doc;
                    let value = doc.atoms().get(styles.string(id)).and_then(|a| doc.attr(node, a));
                    push_text(&mut runs, value.unwrap_or_else(|| or.map_or("", |s| styles.string(s))));
                }
                ContentItem::Url(id) if runs.len() < MAX_RUNS => runs.push(Run::Image(String::from(styles.string(id)))),
                ContentItem::Counter(n, ty) => {
                    let i = self.get(styles.string(n));
                    let mut s = String::new();
                    counter_str(ty, self.insts[i].val, &mut s);
                    push_text(&mut runs, &s);
                }
                ContentItem::Counters(n, sep, ty) => {
                    let name = styles.string(n);
                    self.get(name);
                    let mut s = String::new();
                    for (k, c) in self.insts.iter().filter(|c| c.name == name).enumerate() {
                        if k > 0 {
                            s.push_str(styles.string(sep));
                        }
                        counter_str(ty, c.val, &mut s);
                    }
                    push_text(&mut runs, &s);
                }
                ContentItem::OpenQuote => {
                    push_text(&mut runs, self.quote(node, ps, self.quotes, false));
                    self.quotes += 1;
                }
                ContentItem::CloseQuote => {
                    if self.quotes > 0 {
                        self.quotes -= 1;
                        push_text(&mut runs, self.quote(node, ps, self.quotes, true));
                    }
                }
                ContentItem::NoOpenQuote => self.quotes += 1,
                ContentItem::NoCloseQuote => self.quotes = self.quotes.saturating_sub(1),
                _ => {}
            }
        }
        if !runs.is_empty() {
            self.out.runs.insert((node.index() as u32, which as u8), runs);
        }
    }

    /// depth 番目（0 がいちばん外）の引用符（CSS Content 3 §4）
    fn quote(&self, node: NodeId, ps: Style<'a>, depth: usize, close: bool) -> &'a str {
        let list = self.styles.content(ps.text.quotes);
        if !list.is_empty() {
            let i = (depth * 2 + close as usize).min(list.len() - 2 + close as usize);
            return if let ContentItem::Text(id) = list[i] { self.styles.string(id) } else { "" };
        }
        // auto: 親の言葉で決める
        let doc = self.doc;
        let lang = core::iter::successors(doc.parent(node), |&n| doc.parent(n)).find_map(|n| doc.attr(n, names::LANG)).unwrap_or("");
        let lang = lang.split('-').next().unwrap_or("");
        let pairs: [&str; 4] = match lang {
            "ja" => ["「", "」", "『", "』"],
            "fr" => ["«", "»", "«", "»"],
            "de" => ["„", "“", "‚", "‘"],
            _ => ["“", "”", "‘", "’"],
        };
        pairs[depth.min(1) * 2 + close as usize]
    }
}
