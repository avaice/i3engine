// DOM の変更（JS から使う）。NodeId は作ってから `free` するまで変わらない

use alloc::string::String;
use alloc::vec::Vec;

use super::*;

/// 変更を覚えておく数の上限。超えたら `overflow` にして、全体を計算し直す扱いにする
const CHANGE_LIMIT: usize = 1 << 15;
/// 置き換えで出た文字列のゴミがこれを超え、かつ全体の 1/4 を超えたら詰め直す
const GARBAGE_MIN: usize = 1 << 14;

/// 挿入できない理由
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum DomError {
    /// HierarchyRequestError（祖先を子孫に入れる、親になれない種類、など）
    HierarchyRequest,
    /// NotFoundError（`before` が親の子ではない、解放済みのノード、など）
    NotFound,
}

/// 前回の `Document::take_changes` からの変更。スタイルの再計算に使う。
/// 番号は解放されて別のノードに再利用されていることがあるので、使うときは生きているか確かめること
#[derive(Clone, Default, Debug)]
pub struct Changes {
    /// 入れられたノード（部分木の根。移動もここに入る）
    pub inserted: Vec<NodeId>,
    /// 外されたノード（親, そのとき次にいた兄弟）
    pub removed: Vec<(NodeId, Option<NodeId>)>,
    /// 属性が変わった要素と属性名
    pub attrs: Vec<(NodeId, Atom)>,
    /// 中身が変わったテキスト・コメント
    pub text: Vec<NodeId>,
    /// 外されて、どこにもつながっていない部分木の根（`free` の候補。参照が残っていなければ解放してよい）
    pub detached: Vec<NodeId>,
    /// `<style>` / `<link>` に関わる変更があった（スタイルシートを作り直す）
    pub sheets: bool,
    /// 中身・属性・つながりが変わった `<style>` / `<link>`（読み直すか、外れていれば捨てる）
    pub sheet_nodes: Vec<NodeId>,
    /// 状態（`set_element_state` / `set_custom_states`）が変わった要素
    pub states: Vec<NodeId>,
    /// 表示上の子が変わった shadow host（shadow root ができた・slot の割り当てが変わった）
    pub hosts: Vec<NodeId>,
    /// 数が多すぎて覚えきれなかった（全体を計算し直す）
    pub overflow: bool,
}

impl Changes {
    pub fn is_empty(&self) -> bool {
        self.inserted.is_empty()
            && self.removed.is_empty()
            && self.attrs.is_empty()
            && self.text.is_empty()
            && self.states.is_empty()
            && self.hosts.is_empty()
            && !self.sheets
            && !self.overflow
    }
}

pub(super) fn push_limited<T>(v: &mut Vec<T>, overflow: &mut bool, x: T) {
    if *overflow {
        return;
    }
    if v.len() >= CHANGE_LIMIT {
        *overflow = true;
        return;
    }
    v.push(x);
}

impl Document {
    // ---- 作る ----

    /// 名前をアトムにする（小文字にするのは呼び出し側）
    pub fn atom(&mut self, name: &str) -> Atom {
        self.atoms.intern(name.as_bytes())
    }

    pub fn create_element(&mut self, ns: Namespace, local: Atom) -> NodeId {
        let bits = match ns {
            Namespace::Html => 0,
            Namespace::Svg => SVG,
            Namespace::MathMl => MATHML,
            Namespace::Other => 3 << NS_SHIFT,
        };
        let tag = (local.0 & ATOM_MASK) | bits;
        if tag == atom::TEMPLATE.0 {
            // 中身のノードが「すぐ次の番号」にある決まりなので、空きではなく末尾に 2 つ作る
            return NodeId(self.new_element(tag, (0, 0)));
        }
        NodeId(self.alloc(NodeKind::Element, 0, tag, 0))
    }

    /// 名前空間の URI と接頭辞を指定して要素を作る（`ns` が None なら null の名前空間）。
    /// HTML・SVG・MathML の URI は `create_element` と同じ作り方になる
    pub fn create_element_ns(&mut self, ns: Option<&str>, prefix: Option<&str>, local: Atom) -> NodeId {
        let known = match ns {
            Some("http://www.w3.org/1999/xhtml") => Some(Namespace::Html),
            Some("http://www.w3.org/2000/svg") => Some(Namespace::Svg),
            Some("http://www.w3.org/1998/Math/MathML") => Some(Namespace::MathMl),
            _ => None,
        };
        let prefix = prefix.filter(|p| !p.is_empty());
        if let Some(k) = known {
            let n = self.create_element(k, local);
            if let Some(p) = prefix {
                let p = self.atoms.intern(p.as_bytes());
                self.ext_names.insert(n.0, (Atom::EMPTY, p));
            }
            return n;
        }
        let uri = self.atoms.intern(ns.unwrap_or("").as_bytes());
        let p = self.atoms.intern(prefix.unwrap_or("").as_bytes());
        let n = NodeId(self.alloc(NodeKind::Element, 0, (local.0 & ATOM_MASK) | 3 << NS_SHIFT, 0));
        self.ext_names.insert(n.0, (uri, p));
        n
    }

    /// 名前空間が既知の要素に接頭辞をつける（カスタム要素のコンストラクタのあとに）
    pub fn set_known_prefix(&mut self, el: NodeId, prefix: &str) {
        let p = self.atoms.intern(prefix.as_bytes());
        self.ext_names.insert(el.0, (Atom::EMPTY, p));
    }

    pub fn create_text(&mut self, data: &str) -> NodeId {
        let (s, l) = self.push_str(data);
        NodeId(self.alloc(NodeKind::Text, 0, s, l))
    }

    /// CDATA セクション（Text の一種。extra が 1）
    pub fn create_cdata(&mut self, data: &str) -> NodeId {
        let (s, l) = self.push_str(data);
        NodeId(self.alloc(NodeKind::Text, 1, s, l))
    }

    pub fn create_comment(&mut self, data: &str) -> NodeId {
        let (s, l) = self.push_str(data);
        NodeId(self.alloc(NodeKind::Comment, 0, s, l))
    }

    pub fn create_fragment(&mut self) -> NodeId {
        NodeId(self.alloc(NodeKind::DocumentFragment, 0, 0, 0))
    }

    /// 処理命令（`target` は名前、`data` は中身）
    pub fn create_pi(&mut self, target: &str, data: &str) -> NodeId {
        let mut s = String::with_capacity(target.len() + data.len());
        s.push_str(target);
        s.push_str(data);
        let (start, len) = self.push_str(&s);
        NodeId(self.alloc(NodeKind::ProcessingInstruction, (target.len() as u32).min(MAX_ATTRS as u32), start, len))
    }

    // 空きがあれば使い、なければ末尾に足す
    pub(super) fn alloc(&mut self, kind: NodeKind, extra: u32, a: u32, b: u32) -> u32 {
        if self.free_head == NONE {
            return self.new_node(kind, extra, a, b);
        }
        let id = self.free_head;
        self.free_head = self.nodes[id as usize].next;
        self.nodes[id as usize] = Node {
            parent: NONE,
            first_child: NONE,
            last_child: NONE,
            prev: NONE,
            next: NONE,
            meta: kind as u32 | extra << COUNT_SHIFT,
            a,
            b,
        };
        id
    }

    /// 解放されていないノードか（番号が範囲内で、`free` 済みでない）
    pub fn is_alive(&self, n: NodeId) -> bool {
        n.index() < self.nodes.len() && self.nodes[n.index()].meta & FREE == 0
    }

    // ---- 木の変更 ----

    /// `child` を `parent` の子 `before` の直前に入れられるか。`append_child` / `insert_before` は
    /// 入れられないとき何もしないので、JS から呼ぶときは先にこれで調べて例外にする
    pub fn can_insert(&self, parent: NodeId, child: NodeId, before: Option<NodeId>) -> Result<(), DomError> {
        self.check_insert(parent, child, before, NONE)
    }

    /// `parent` の子 `old` を `new` に置き換えられるか（replaceChild の検査）
    pub fn can_replace(&self, parent: NodeId, new: NodeId, old: NodeId) -> Result<(), DomError> {
        self.check_insert(parent, new, Some(old), old.0)
    }

    // replacing: 置き換えで外れる子（文書の子の要素の数え方から除く）
    fn check_insert(&self, parent: NodeId, child: NodeId, before: Option<NodeId>, replacing: u32) -> Result<(), DomError> {
        for n in [Some(parent), Some(child), before].into_iter().flatten() {
            if !self.is_alive(n) {
                return Err(DomError::NotFound);
            }
        }
        let (pk, ck) = (self.kind_of(parent.0), self.kind_of(child.0));
        if !matches!(
            pk,
            NodeKind::Document | NodeKind::Element | NodeKind::DocumentFragment | NodeKind::TemplateContent
        ) {
            return Err(DomError::HierarchyRequest);
        }
        // child が parent 自身か祖先（shadow の中なら host の側も）
        let mut p = parent.0;
        while p != NONE {
            if p == child.0 {
                return Err(DomError::HierarchyRequest);
            }
            p = self.including_parent(p);
        }
        if let Some(b) = before
            && self.nodes[b.index()].parent != parent.0
        {
            return Err(DomError::NotFound);
        }
        // 文書が親のときの検査（DOM Standard の ensure pre-insertion validity / replace の 5-6 手順）
        let replace = replacing != NONE;
        let r = before.map_or(NONE, |b| b.0);
        // 他の要素の子があるか（置き換える子は数えない）
        let has_element = || self.children(parent).any(|c| c.0 != replacing && self.kind_of(c.0) == NodeKind::Element);
        let has_doctype = || self.children(parent).any(|c| c.0 != replacing && self.kind_of(c.0) == NodeKind::Doctype);
        // r（置き換えなら old 自身も）より後ろに doctype があるか
        let doctype_after = || {
            let mut c = if replace { self.nodes[r as usize].next } else { r };
            while c != NONE {
                if self.kind_of(c) == NodeKind::Doctype {
                    return true;
                }
                c = self.nodes[c as usize].next;
            }
            false
        };
        let doctype_at_ref = || r != NONE && !replace && self.kind_of(r) == NodeKind::Doctype;
        let element_before = || {
            if r == NONE {
                return false;
            }
            let mut c = self.nodes[parent.index()].first_child;
            while c != NONE && c != r {
                if self.kind_of(c) == NodeKind::Element && c != replacing {
                    return true;
                }
                c = self.nodes[c as usize].next;
            }
            false
        };
        let bad_element = || has_element() || doctype_at_ref() || doctype_after();
        match ck {
            NodeKind::Document => Err(DomError::HierarchyRequest),
            NodeKind::Doctype if pk != NodeKind::Document => Err(DomError::HierarchyRequest),
            NodeKind::Text if pk == NodeKind::Document => Err(DomError::HierarchyRequest),
            NodeKind::Doctype if has_doctype() || (!replace && r == NONE && has_element()) || element_before() => Err(DomError::HierarchyRequest),
            NodeKind::Element if pk == NodeKind::Document && bad_element() => Err(DomError::HierarchyRequest),
            // template の中身もフラグメントとして中身を移す
            NodeKind::DocumentFragment | NodeKind::TemplateContent if pk == NodeKind::Document => {
                let mut els = 0;
                for c in self.children(child) {
                    match self.kind_of(c.0) {
                        NodeKind::Text => return Err(DomError::HierarchyRequest),
                        NodeKind::Element => els += 1,
                        _ => {}
                    }
                }
                if els > 1 || (els == 1 && bad_element()) { Err(DomError::HierarchyRequest) } else { Ok(()) }
            }
            _ => Ok(()),
        }
    }

    /// `child` を `parent` の最後の子にする。元の親から外してから入れる。
    /// フラグメントなら、その子を移す。入れられないとき（`can_insert` が Err）は何もしない
    pub fn append_child(&mut self, parent: NodeId, child: NodeId) {
        self.insert_before(parent, child, None);
    }

    /// `child` を `parent` の子 `before` の直前に入れる（None なら最後）
    pub fn insert_before(&mut self, parent: NodeId, child: NodeId, before: Option<NodeId>) {
        if self.can_insert(parent, child, before).is_err() {
            return;
        }
        let mut before = before.map_or(NONE, |b| b.0);
        if before == child.0 {
            before = self.nodes[child.index()].next;
        }
        if matches!(self.kind_of(child.0), NodeKind::DocumentFragment | NodeKind::TemplateContent) {
            let mut c = self.nodes[child.index()].first_child;
            while c != NONE {
                let next = self.nodes[c as usize].next;
                self.detach(c);
                self.insert(parent.0, before, c);
                self.note_inserted(c);
                c = next;
            }
            return;
        }
        if self.nodes[child.index()].parent != NONE {
            self.note_removed(child.0, false);
            self.detach(child.0);
        }
        self.insert(parent.0, before, child.0);
        self.note_inserted(child.0);
    }

    /// 親から外す（ノードは生きたまま）
    pub fn remove(&mut self, node: NodeId) {
        if !self.is_alive(node)
            || self.nodes[node.index()].parent == NONE
            || self.kind_of(node.0) == NodeKind::TemplateContent
        {
            return;
        }
        self.note_removed(node.0, true);
        self.detach(node.0);
    }

    /// `parent` の子 `old` を `new` に置き換える（replaceChild）。`old` は外れて生きたまま
    pub fn replace_child(&mut self, parent: NodeId, new: NodeId, old: NodeId) -> Result<(), DomError> {
        self.can_replace(parent, new, old)?;
        if new == old {
            return Ok(());
        }
        let mut next = self.nodes[old.index()].next;
        if next == new.0 {
            next = self.nodes[new.index()].next;
        }
        self.remove(old);
        self.insert_before(parent, new, if next == NONE { None } else { Some(NodeId(next)) });
        Ok(())
    }

    // 文書につながっていない木の中の変更は、スタイルに関わらないので覚えない
    fn note_inserted(&mut self, n: u32) {
        if !self.maybe_connected(n) {
            return;
        }
        self.note_sheets(n, true);
        let ch = &mut self.changes;
        push_limited(&mut ch.inserted, &mut ch.overflow, NodeId(n));
    }

    // 入力欄の値が変わった（並べ直してもらうために、value 属性の変更として覚える）
    pub(super) fn note_value(&mut self, n: u32) {
        if !self.maybe_connected(n) {
            return;
        }
        let ch = &mut self.changes;
        push_limited(&mut ch.attrs, &mut ch.overflow, (NodeId(n), atom::VALUE));
    }

    // 外す前に呼ぶ
    fn note_removed(&mut self, n: u32, orphan: bool) {
        let parent = self.nodes[n as usize].parent;
        let next = self.nodes[n as usize].next;
        if self.maybe_connected(parent) {
            self.note_sheets(n, true);
            let ch = &mut self.changes;
            let next = if next == NONE { None } else { Some(NodeId(next)) };
            push_limited(&mut ch.removed, &mut ch.overflow, (NodeId(parent), next));
        }
        if orphan {
            let ch = &mut self.changes;
            push_limited(&mut ch.detached, &mut ch.overflow, NodeId(n));
        }
    }

    fn is_sheet_node(&self, n: u32) -> bool {
        let node = &self.nodes[n as usize];
        node.meta & KIND_MASK == NodeKind::Element as u32 && (node.a == atom::STYLE.0 || node.a == atom::LINK.0)
    }

    // n（deep なら子孫も）と、n の親の `<style>` / `<link>` を `Changes::sheet_nodes` に入れる
    fn note_sheets(&mut self, n: u32, deep: bool) {
        let parent = self.nodes[n as usize].parent;
        let mut found = Vec::new();
        if parent != NONE && self.is_sheet_node(parent) {
            found.push(NodeId(parent));
        }
        if self.is_sheet_node(n) {
            found.push(NodeId(n));
        }
        if deep && (self.nodes[n as usize].first_child != NONE || self.shadow_raw(n) != NONE) {
            let inside = self.including_descendants(NodeId(n));
            found.extend(inside.iter().skip(1).filter(|d| self.is_sheet_node(d.0)));
            if !self.adopted.is_empty() && inside.iter().any(|d| self.adopted.contains_key(&self.shadow_raw(d.0))) {
                self.changes.sheets = true;
            }
        }
        if found.is_empty() {
            return;
        }
        self.changes.sheets = true;
        for f in found {
            if !self.changes.sheet_nodes.contains(&f) {
                let ch = &mut self.changes;
                push_limited(&mut ch.sheet_nodes, &mut ch.overflow, f);
            }
        }
    }

    // ---- 属性・テキスト ----

    pub fn set_attr(&mut self, node: NodeId, name: Atom, value: &str) {
        if !self.is_alive(node) || self.kind_of(node.0) != NodeKind::Element {
            return;
        }
        let n = node.index();
        let (start, count) = (self.nodes[n].b as usize, (self.nodes[n].meta >> COUNT_SHIFT) as usize);
        let found = (start..start + count).find(|&i| self.attrs[i].name == name && self.attrs[i].ns == AttrNamespace::None);
        if found.is_some_and(|i| self.slice(self.attrs[i].start, self.attrs[i].len) == value) {
            return;
        }
        if name == atom::ID || name == atom::NAME {
            self.id_unindex(node.0);
        }
        match found {
            Some(i) => {
                let old = self.attrs[i].len as usize;
                let (s, l) = self.push_str(value);
                self.attrs[i].start = s;
                self.attrs[i].len = l;
                self.text_garbage += old;
            }
            None => {
                if count >= MAX_ATTRS {
                    return;
                }
                let (s, l) = self.push_str(value);
                let attr = Attr { name, ns: AttrNamespace::None, ext: 0, start: s, len: l };
                if start + count != self.attrs.len() {
                    // 並びが末尾にないので、写して末尾へ引っ越す
                    let new_start = self.attrs.len();
                    self.attrs.extend_from_within(start..start + count);
                    self.nodes[n].b = new_start as u32;
                    self.attr_garbage += count;
                }
                self.attrs.push(attr);
                self.nodes[n].meta = (self.nodes[n].meta & 0xFF) | ((count + 1) as u32) << COUNT_SHIFT;
            }
        }
        if name == atom::ID || name == atom::NAME {
            self.id_index(node.0);
        }
        self.after_attr(node, name);
    }

    pub fn remove_attr(&mut self, node: NodeId, name: Atom) -> bool {
        if !self.is_alive(node) || self.kind_of(node.0) != NodeKind::Element {
            return false;
        }
        let n = node.index();
        let (start, count) = (self.nodes[n].b as usize, (self.nodes[n].meta >> COUNT_SHIFT) as usize);
        let Some(i) = (start..start + count).find(|&i| self.attrs[i].name == name && self.attrs[i].ns == AttrNamespace::None)
        else {
            return false;
        };
        if name == atom::ID || name == atom::NAME {
            self.id_unindex(node.0);
        }
        self.text_garbage += self.attrs[i].len as usize;
        if start + count == self.attrs.len() {
            self.attrs.remove(i);
        } else {
            self.attrs.copy_within(i + 1..start + count, i);
            self.attr_garbage += 1;
        }
        self.nodes[n].meta = (self.nodes[n].meta & 0xFF) | ((count - 1) as u32) << COUNT_SHIFT;
        if count == 1 {
            self.nodes[n].b = 0; // 空になった位置は、ほかの属性が減ると並びの外を指す
        }
        self.after_attr(node, name);
        true
    }

    pub(super) fn after_attr(&mut self, node: NodeId, name: Atom) {
        if self.maybe_connected(node.0) {
            self.note_sheets(node.0, false);
            let ch = &mut self.changes;
            push_limited(&mut ch.attrs, &mut ch.overflow, (node, name));
        }
        self.maybe_compact();
    }

    /// テキスト・コメント・処理命令の中身を置き換える
    pub fn set_data(&mut self, node: NodeId, data: &str) {
        if !self.is_alive(node) || !matches!(self.kind_of(node.0), NodeKind::Text | NodeKind::Comment | NodeKind::ProcessingInstruction) {
            return;
        }
        let n = node.index();
        // 処理命令は「名前 + 中身」を 1 つの文字列で持つ
        let joined;
        let data = if self.kind_of(node.0) == NodeKind::ProcessingInstruction {
            joined = alloc::format!("{}{}", self.pi_target(node), data);
            joined.as_str()
        } else {
            data
        };
        if self.slice(self.nodes[n].a, self.nodes[n].b) == data {
            return;
        }
        self.text_garbage += self.nodes[n].b as usize;
        let (s, l) = self.push_str(data);
        self.nodes[n].a = s;
        self.nodes[n].b = l;
        self.nodes[n].meta &= !SLACK;
        if self.maybe_connected(node.0) {
            self.note_sheets(node.0, false);
            let ch = &mut self.changes;
            push_limited(&mut ch.text, &mut ch.overflow, node);
        }
        self.maybe_compact();
    }

    /// 要素・フラグメントの子をすべて外し、`data` が空でなければテキスト 1 つを入れる。
    /// 外した子は生きたまま（`Changes::detached` に入る）。テキスト・コメントなら `set_data`
    pub fn set_text_content(&mut self, node: NodeId, data: &str) {
        if !self.is_alive(node) {
            return;
        }
        match self.kind_of(node.0) {
            NodeKind::Text | NodeKind::Comment => return self.set_data(node, data),
            NodeKind::Element | NodeKind::DocumentFragment | NodeKind::TemplateContent => {}
            _ => return,
        }
        // 1 つだけのテキストなら、そのテキストを書き換えるだけで済む
        if let Some(t) = self.first_child(node)
            && self.next_sibling(t).is_none()
            && self.kind_of(t.0) == NodeKind::Text
            && !data.is_empty()
        {
            return self.set_data(t, data);
        }
        self.clear_children(node);
        if !data.is_empty() {
            let t = self.create_text(data);
            if !self.docs.is_empty() {
                let o = self.owner(node);
                self.adopt(t, o);
            }
            self.append_child(node, t);
        }
    }

    // 子をすべて外す
    fn clear_children(&mut self, node: NodeId) {
        let mut c = self.nodes[node.index()].first_child;
        if c == NONE {
            return;
        }
        // 外した位置は「末尾」として 1 回だけ覚える（あとに残る兄弟はない）
        let connected = self.maybe_connected(node.0);
        while c != NONE {
            let next = self.nodes[c as usize].next;
            if connected {
                self.note_sheets(c, true);
            }
            if !self.slotted.is_empty() {
                self.unslot(c);
            }
            let ch = &mut self.changes;
            push_limited(&mut ch.detached, &mut ch.overflow, NodeId(c));
            let node_ref = &mut self.nodes[c as usize];
            node_ref.parent = NONE;
            node_ref.prev = NONE;
            node_ref.next = NONE;
            c = next;
        }
        let p = &mut self.nodes[node.index()];
        p.first_child = NONE;
        p.last_child = NONE;
        if connected {
            let ch = &mut self.changes;
            push_limited(&mut ch.removed, &mut ch.overflow, (node, None));
        }
    }

    // ---- 写し ----

    /// ノードの写しを作る（cloneNode）。`deep` なら子孫も（`<template>` の中身も）写す。
    /// 写しはどこにもつながっていない。文書ノードは情報だけを写した空の文書になる
    pub fn clone_node(&mut self, node: NodeId, deep: bool) -> Option<NodeId> {
        if !self.is_alive(node) {
            return None;
        }
        let top = self.clone_one(node.0)?;
        if !deep {
            return Some(NodeId(top));
        }
        let mut stack: Vec<(u32, u32)> = alloc::vec![(node.0, top)];
        while let Some((src, dst)) = stack.pop() {
            let (sc, dc) = (self.template_content_raw(src), self.template_content_raw(dst));
            if sc != NONE && dc != NONE {
                stack.push((sc, dc));
            }
            let mut c = self.nodes[src as usize].first_child;
            while c != NONE {
                if let Some(n) = self.clone_one(c) {
                    self.append(dst, n);
                    if self.nodes[c as usize].first_child != NONE || self.template_content_raw(c) != NONE {
                        stack.push((c, n));
                    }
                }
                c = self.nodes[c as usize].next;
            }
        }
        Some(NodeId(top))
    }

    // 1 つだけ写す。文字列は元と共有する（書き換えるときは新しい場所に書くので、共有していてよい）
    fn clone_one(&mut self, n: u32) -> Option<u32> {
        let node = self.nodes[n as usize];
        let extra = node.meta >> COUNT_SHIFT;
        let id = match self.kind_of(n) {
            NodeKind::Element => {
                let attrs = self.clone_attrs(n);
                let id = if node.a == atom::TEMPLATE.0 {
                    self.new_element(node.a, attrs)
                } else {
                    self.alloc(NodeKind::Element, attrs.1, node.a, attrs.0)
                };
                self.id_index(id);
                if !self.ext_names.is_empty()
                    && let Some(&e) = self.ext_names.get(&n)
                {
                    self.ext_names.insert(id, e);
                }
                if let Some(v) = self.user_value(NodeId(n)).map(String::from) {
                    self.set_user_value(NodeId(id), &v);
                }
                // clonable な shadow root は、中身ごと写す
                if !self.shadows.is_empty()
                    && let Some(&sr) = self.shadows.get(&n)
                    && let Some(f) = self.shadow_flags.get(&sr).copied()
                    && f & 4 != 0
                    && let Some(root) = self.attach_shadow(NodeId(id))
                {
                    self.shadow_flags.insert(root.0, f);
                    if let Some(frag) = self.clone_node(NodeId(sr), true) {
                        self.move_children(frag.0, root.0);
                    }
                }
                id
            }
            k @ (NodeKind::Text | NodeKind::Comment | NodeKind::ProcessingInstruction) => {
                self.alloc(k, extra, node.a, node.b)
            }
            NodeKind::Doctype => {
                let d = *self.doctypes.get(node.a as usize)?;
                self.doctypes.push(d);
                self.alloc(NodeKind::Doctype, 0, self.doctypes.len() as u32 - 1, 0)
            }
            NodeKind::DocumentFragment | NodeKind::TemplateContent => self.alloc(NodeKind::DocumentFragment, 0, 0, 0),
            NodeKind::Document => {
                let info = self.docs.get(&n).cloned().unwrap_or_else(DocInfo::html);
                self.create_document(info).0
            }
        };
        Some(id)
    }

    /// textContent。要素・フラグメントは子孫のテキストをつなげたもの、文書・DOCTYPE は None
    pub fn text_content(&self, node: NodeId) -> Option<String> {
        if !self.is_alive(node) {
            return None;
        }
        match self.kind_of(node.0) {
            NodeKind::Text | NodeKind::Comment | NodeKind::ProcessingInstruction => Some(String::from(self.text(node))),
            NodeKind::Document | NodeKind::Doctype => None,
            _ => {
                let mut s = String::new();
                for d in self.descendants(node) {
                    if self.kind_of(d.0) == NodeKind::Text {
                        s.push_str(self.text(d));
                    }
                }
                Some(s)
            }
        }
    }

    // ---- id で引く ----

    /// `scope` の子孫（文書なら文書につながっているもの）で、id が `id` の最初の要素（getElementById）。
    /// 初めて呼ばれたときに索引を作り、以後は変更に合わせて直す
    pub fn element_by_id(&mut self, scope: NodeId, id: &str) -> Option<NodeId> {
        if id.is_empty() || !self.is_alive(scope) {
            return None;
        }
        self.make_ids();
        let h = id_hash(id);
        let set = self.ids.as_ref()?;
        let mut best: Option<u32> = None;
        for &(_, n) in set.range((h, 0)..=(h, u32::MAX)) {
            if self.attr(NodeId(n), atom::ID) != Some(id) || !self.is_inside(n, scope.0) {
                continue;
            }
            best = Some(match best {
                Some(b) if self.precedes(b, n) => b,
                _ => n,
            });
        }
        best.map(NodeId)
    }

    /// id か name が `name` の要素がありうるか（なければ、木を調べなくてよい）
    pub fn has_named(&mut self, name: &str) -> bool {
        self.make_ids();
        let h = id_hash(name);
        self.ids.as_ref().is_some_and(|s| s.range((h, 0)..=(h, u32::MAX)).next().is_some())
    }

    /// id か name が `name` の、`scope` の子孫のうち `test` に合うもの（文書順）
    pub fn elements_named(&mut self, scope: NodeId, name: &str, test: impl Fn(&Document, NodeId) -> bool) -> Vec<NodeId> {
        const FEW: usize = 8; // これを超えたら、木をたどって文書順にする
        self.make_ids();
        let h = id_hash(name);
        let Some(set) = self.ids.as_ref() else { return Vec::new() };
        let mut out: Vec<NodeId> = set.range((h, 0)..=(h, u32::MAX)).map(|&(_, n)| NodeId(n)).filter(|&n| test(self, n) && self.is_inside(n.0, scope.0)).collect();
        if out.len() > FEW {
            return self.descendants(scope).filter(|&n| self.kind(n) == NodeKind::Element && test(self, n)).collect();
        }
        out.sort_by(|a, b| match a == b {
            true => core::cmp::Ordering::Equal,
            false if self.precedes(a.0, b.0) => core::cmp::Ordering::Less,
            false => core::cmp::Ordering::Greater,
        });
        out
    }

    fn make_ids(&mut self) {
        if self.ids.is_some() {
            return;
        }
        self.ids = Some(alloc::collections::BTreeSet::new());
        for i in 0..self.nodes.len() as u32 {
            if self.nodes[i as usize].meta & FREE == 0 {
                self.id_index(i);
            }
        }
    }

    // n が scope の子孫か（`<template>` の中身は越えない）
    fn is_inside(&self, n: u32, scope: u32) -> bool {
        let mut p = self.nodes[n as usize].parent;
        while p != NONE {
            if p == scope {
                return true;
            }
            if self.kind_of(p) == NodeKind::TemplateContent {
                return false;
            }
            p = self.nodes[p as usize].parent;
        }
        false
    }

    /// 同じ木の中で、a が b より文書順で前か
    pub(crate) fn precedes(&self, a: u32, b: u32) -> bool {
        let path = |mut n: u32| {
            let mut v = Vec::new();
            while n != NONE {
                v.push(n);
                n = self.nodes[n as usize].parent;
            }
            v.reverse();
            v
        };
        let (pa, pb) = (path(a), path(b));
        let mut i = 0;
        while i < pa.len() && i < pb.len() && pa[i] == pb[i] {
            i += 1;
        }
        if i == pa.len() {
            return i != pb.len(); // a が b の祖先
        }
        if i == pb.len() {
            return false;
        }
        // 分かれた所の兄弟の順
        let (x, y) = (pa[i], pb[i]);
        let mut c = self.nodes[x as usize].next;
        while c != NONE {
            if c == y {
                return true;
            }
            c = self.nodes[c as usize].next;
        }
        false
    }

    pub(crate) fn id_index(&mut self, n: u32) {
        if self.ids.is_none() {
            return;
        }
        for a in [atom::ID, atom::NAME] {
            if let Some(h) = self.attr(NodeId(n), a).map(id_hash) {
                self.ids.as_mut().map(|s| s.insert((h, n)));
            }
        }
    }

    pub(crate) fn id_unindex(&mut self, n: u32) {
        if self.ids.is_none() {
            return;
        }
        for a in [atom::ID, atom::NAME] {
            if let Some(h) = self.attr(NodeId(n), a).map(id_hash) {
                self.ids.as_mut().map(|s| s.remove(&(h, n)));
            }
        }
    }

    // ---- 解放 ----

    /// ノードとその子孫（`<template>` の中身を含む）を解放する。番号と文字列の領域は再利用される。
    /// 解放するのは、どこからも参照されていない部分木だけ（JS が持っている子孫は、先に外しておくこと）
    pub fn free(&mut self, node: NodeId) {
        self.free_all(&[node]);
    }

    /// free をまとめて行う（後始末は最後に1回で済む）
    pub fn free_all(&mut self, nodes: &[NodeId]) {
        for &n in nodes {
            self.free_tree(n);
        }
        self.after_free();
    }

    fn free_tree(&mut self, node: NodeId) {
        if !self.is_alive(node) || node.0 == ROOT {
            return;
        }
        self.remove(node);
        if self.changes.detached.last() == Some(&node) {
            self.changes.detached.pop();
        }
        let mut stack = alloc::vec![node.0];
        while let Some(n) = stack.pop() {
            let node_ref = self.nodes[n as usize];
            if node_ref.meta & FREE != 0 {
                continue;
            }
            let mut c = node_ref.first_child;
            while c != NONE {
                stack.push(c);
                c = self.nodes[c as usize].next;
            }
            match node_ref.meta & KIND_MASK {
                2 => {
                    if !self.shadows.is_empty()
                        && let Some(r) = self.shadows.remove(&n)
                    {
                        stack.push(r);
                        self.shadow_flags.remove(&r);
                        self.adopted.remove(&r);
                    }
                    self.forget_slot(n);
                    self.id_unindex(n);
                    if !self.ext_names.is_empty() {
                        self.ext_names.remove(&n);
                    }
                    // 属性の値と並び
                    let count = (node_ref.meta >> COUNT_SHIFT) as usize;
                    let start = node_ref.b as usize;
                    for a in self.attrs.get(start..start + count).unwrap_or(&[]) {
                        self.text_garbage += a.len as usize;
                    }
                    self.attr_garbage += count;
                    if node_ref.a == atom::TEMPLATE.0 {
                        stack.push(n + 1);
                    }
                }
                3..=5 => self.text_garbage += node_ref.b as usize,
                7 if node_ref.meta & SHADOW != 0 => {
                    if self.shadows.get(&node_ref.a) == Some(&n) {
                        self.shadows.remove(&node_ref.a);
                    }
                }
                _ => {}
            }
            self.forget_owner(n);
            let slot = &mut self.nodes[n as usize];
            *slot = Node {
                parent: NONE,
                first_child: NONE,
                last_child: NONE,
                prev: NONE,
                next: self.free_head,
                meta: NodeKind::Comment as u32 | FREE,
                a: 0,
                b: 0,
            };
            self.free_head = n;
        }
    }

    fn after_free(&mut self) {
        if !self.estates.is_empty() {
            let nodes = &self.nodes;
            self.estates.retain(|i, _| nodes[*i as usize].meta & FREE == 0);
        }
        if !self.cstates.is_empty() {
            let nodes = &self.nodes;
            self.cstates.retain(|i, _| nodes[*i as usize].meta & FREE == 0);
        }
        if !self.picks.is_empty() {
            let nodes = &self.nodes;
            self.picks.retain(|i, _| nodes[*i as usize].meta & FREE == 0);
        }
        if !self.effects.is_empty() {
            let nodes = &self.nodes;
            self.effects.retain(|i, _| nodes[*i as usize].meta & FREE == 0);
        }
        if !self.scrolls.is_empty() {
            let nodes = &self.nodes;
            self.scrolls.retain(|(i, _)| nodes[*i as usize].meta & FREE == 0);
        }
        if !self.user.is_empty() {
            let nodes = &self.nodes;
            self.user.retain(|(i, _)| nodes[*i as usize].meta & FREE == 0);
        }
        self.maybe_compact();
    }

    /// 使われなくなった文字列・属性の領域が多ければ詰め直す
    fn maybe_compact(&mut self) {
        let text = self.text_garbage > GARBAGE_MIN && self.text_garbage * 4 > self.text.len();
        let attrs = self.attr_garbage > GARBAGE_MIN / 4 && self.attr_garbage * 4 > self.attrs.len();
        if text || attrs {
            self.compact();
        }
    }

    /// 生きているノードが使う文字列と属性だけを写して、バッファを詰め直す
    pub fn compact(&mut self) {
        let mut text = String::with_capacity(self.text.len().saturating_sub(self.text_garbage) + 64);
        let mut attrs: Vec<Attr> = Vec::with_capacity(self.attrs.len().saturating_sub(self.attr_garbage));
        let old = core::mem::take(&mut self.text);
        let take = |s: u32, l: u32, text: &mut String| -> (u32, u32) {
            let start = text.len() as u32;
            text.push_str(old.get(s as usize..s as usize + l as usize).unwrap_or(""));
            (start, l)
        };
        for i in 0..self.nodes.len() {
            let meta = self.nodes[i].meta;
            if meta & FREE != 0 {
                continue;
            }
            match meta & KIND_MASK {
                3..=5 => {
                    let (s, l) = take(self.nodes[i].a, self.nodes[i].b, &mut text);
                    self.nodes[i].a = s;
                    self.nodes[i].b = l;
                    self.nodes[i].meta &= !SLACK;
                }
                2 => {
                    let count = (meta >> COUNT_SHIFT) as usize;
                    let start = self.nodes[i].b as usize;
                    let new_start = attrs.len() as u32;
                    for a in self.attrs.get(start..start + count).unwrap_or(&[]) {
                        let (s, l) = take(a.start, a.len, &mut text);
                        attrs.push(Attr { start: s, len: l, ..*a });
                    }
                    self.nodes[i].b = if count == 0 { 0 } else { new_start };
                }
                _ => {}
            }
        }
        for d in &mut self.doctypes {
            for f in [&mut d.name, &mut d.public_id, &mut d.system_id] {
                *f = take(f.0, f.1, &mut text);
            }
        }
        self.text = text;
        self.attrs = attrs;
        self.text_garbage = 0;
        self.attr_garbage = 0;
    }

    /// 確保している領域のうち、使われていない分の見積り（バイト）
    pub fn garbage(&self) -> usize {
        self.text_garbage + self.attr_garbage * size_of::<Attr>()
    }

    /// 解放済みで、再利用を待っているノードの数
    pub fn free_nodes(&self) -> usize {
        let (mut n, mut c) = (0, self.free_head);
        while c != NONE {
            n += 1;
            c = self.nodes[c as usize].next;
        }
        n
    }

    // ---- shadow root・カスタム要素 ----

    /// 要素に shadow root（DocumentFragment）を作る。もうあるか要素でなければ None。
    /// shadow root は親を持たず、host の子にも数えない。host を `free` すると一緒に解放される
    pub fn attach_shadow(&mut self, host: NodeId) -> Option<NodeId> {
        if !self.is_alive(host) || self.kind_of(host.0) != NodeKind::Element || self.shadows.contains_key(&host.0) {
            return None;
        }
        let r = self.alloc(NodeKind::DocumentFragment, 0, host.0, 0);
        self.nodes[r as usize].meta |= SHADOW;
        self.shadows.insert(host.0, r);
        if !self.docs.is_empty() {
            let o = self.owner(host);
            self.adopt(NodeId(r), o);
        }
        self.note_host(host.0);
        Some(NodeId(r))
    }

    /// 宣言的に作った shadow root の設定（1: closed 2: delegatesFocus 4: clonable 8: serializable 16: manual）
    pub fn shadow_flags(&self, root: NodeId) -> Option<u8> {
        if self.shadow_flags.is_empty() {
            return None;
        }
        self.shadow_flags.get(&root.0).copied()
    }

    pub fn set_shadow_flags(&mut self, root: NodeId, flags: u8) {
        self.shadow_flags.insert(root.0, flags);
    }

    /// 宣言的に作ったままの shadow root を、元の `<template shadowrootmode>` に戻す
    /// （解析のあとに host が shadow を禁じる定義を受けたとき）。戻せたら true
    pub fn revert_declarative_shadow(&mut self, host: NodeId) -> bool {
        let Some(&root) = self.shadows.get(&host.0) else { return false };
        let Some(f) = self.shadow_flags.get(&root).copied().filter(|f| f & 32 != 0) else { return false };
        let t = self.new_element(atom::TEMPLATE.0, (0, 0));
        self.set_attr(NodeId(t), atom::SHADOWROOTMODE, if f & 1 != 0 { "closed" } else { "open" });
        if f & 2 != 0 {
            self.set_attr(NodeId(t), atom::SHADOWROOTDELEGATESFOCUS, "");
        }
        if f & 4 != 0 {
            self.set_attr(NodeId(t), atom::SHADOWROOTCLONABLE, "");
        }
        if f & 8 != 0 {
            self.set_attr(NodeId(t), atom::SHADOWROOTSERIALIZABLE, "");
        }
        let content = self.template_content_raw(t);
        self.move_children(root, content);
        let first = self.nodes[host.0 as usize].first_child;
        self.insert(host.0, first, t);
        self.free(NodeId(root));
        true
    }

    /// 要素の shadow root
    pub fn shadow_root(&self, host: NodeId) -> Option<NodeId> {
        if self.shadows.is_empty() {
            return None;
        }
        self.shadows.get(&host.0).map(|&r| NodeId(r))
    }

    /// shadow root の host（shadow root でなければ None）
    pub fn shadow_host(&self, root: NodeId) -> Option<NodeId> {
        let node = &self.nodes[root.index()];
        if node.meta & (KIND_MASK | SHADOW | FREE) == NodeKind::DocumentFragment as u32 | SHADOW { Some(NodeId(node.a)) } else { None }
    }

    /// shadow root が 1 つでもあるか
    pub fn has_shadows(&self) -> bool {
        !self.shadows.is_empty()
    }

    /// カスタム要素として定義済みの印（:defined）
    pub fn set_custom(&mut self, el: NodeId, on: bool) {
        if !self.is_alive(el) || self.kind_of(el.0) != NodeKind::Element {
            return;
        }
        let meta = &mut self.nodes[el.index()].meta;
        let old = *meta & CUSTOM != 0;
        *meta = if on { *meta | CUSTOM } else { *meta & !CUSTOM };
        if old != on && self.maybe_connected(el.0) {
            // 自分のスタイルだけ計算し直す（style 属性の変更と同じ扱い）
            let ch = &mut self.changes;
            push_limited(&mut ch.attrs, &mut ch.overflow, (el, atom::STYLE));
        }
    }

    pub fn is_custom(&self, el: NodeId) -> bool {
        let m = self.nodes[el.index()].meta;
        m & KIND_MASK == NodeKind::Element as u32 && m & CUSTOM != 0
    }

    // ---- 問い合わせ ----

    /// 文書（根）につながっているか（shadow の中は host がつながっていれば true）。`<template>` の中身の中はつながっていない扱い
    pub fn is_connected(&self, node: NodeId) -> bool {
        if !self.is_alive(node) {
            return false;
        }
        let mut n = node.0;
        loop {
            if n == ROOT {
                return true;
            }
            if self.kind_of(n) == NodeKind::TemplateContent {
                return false;
            }
            n = self.including_parent(n);
            if n == NONE {
                return false;
            }
        }
    }

    // 変更を覚えるかの判定。深すぎる木では途中でやめて、つながっている扱いにする（覚えすぎは害がない）
    pub(super) fn maybe_connected(&self, mut n: u32) -> bool {
        for _ in 0..1024 {
            if n == ROOT {
                return true;
            }
            if n == NONE || self.nodes[n as usize].meta & (FREE | KIND_MASK) == NodeKind::TemplateContent as u32 {
                return false;
            }
            n = self.including_parent(n);
        }
        true
    }

    /// `<style>` の中身を、CSSOM で変えた規則の文字列に差し替える（None で戻す）。
    /// 要素の中身（テキスト）はそのまま。中身が変わったら差し替えは外れる
    pub fn set_sheet_text(&mut self, node: NodeId, text: Option<String>) {
        if !self.is_alive(node) {
            return;
        }
        match text {
            Some(t) => {
                let orig = crate::css::style_text_plain(self, node);
                self.sheet_text.insert(node.0, (orig, t));
            }
            None => {
                if self.sheet_text.remove(&node.0).is_none() {
                    return;
                }
            }
        }
        if self.maybe_connected(node.0) {
            self.changes.sheets = true;
            if !self.changes.sheet_nodes.contains(&node) {
                let ch = &mut self.changes;
                push_limited(&mut ch.sheet_nodes, &mut ch.overflow, node);
            }
            // 変更の量が増えるように、中身が変わったものとしても覚える
            let ch = &mut self.changes;
            push_limited(&mut ch.text, &mut ch.overflow, node);
        }
    }

    /// 差し替えた中身（元の中身が今も同じときだけ）
    pub fn sheet_text(&self, node: NodeId, current: &str) -> Option<&str> {
        let (orig, new) = self.sheet_text.get(&node.0)?;
        (orig == current).then_some(new.as_str())
    }

    /// `set_sheet_text` で変えてあるか
    pub fn has_sheet_text(&self, node: NodeId) -> bool {
        self.sheet_text.contains_key(&node.0)
    }

    /// 覚えている変更の量と、覚えきれなくなったか。取り出さなくても、変更があれば量が増える（&self で見分けるため）
    pub fn change_stamp(&self) -> (usize, bool) {
        let c = &self.changes;
        (c.inserted.len() + c.removed.len() + c.attrs.len() + c.text.len() + c.detached.len() + c.sheet_nodes.len() + c.states.len() + c.hosts.len() + c.sheets as usize, c.overflow)
    }

    /// 要素の状態の 1 つを入れるか外す
    pub fn set_state_bit(&mut self, node: NodeId, bit: ElementState, on: bool) {
        let old = self.estates.get(&node.0).map_or(0, |s| s.0);
        let new = if on { old | bit.0 } else { old & !bit.0 };
        if new != old {
            self.set_element_state(node, ElementState(new));
        }
    }

    /// 要素の状態を設定する（文書からは分からないもの）
    pub fn set_element_state(&mut self, node: NodeId, state: ElementState) {
        if !self.is_alive(node) || self.kind(node) != NodeKind::Element || self.estates.get(&node.0) == Some(&state) {
            return;
        }
        self.estates.insert(node.0, state);
        self.note_state(node.0);
    }

    /// 設定した状態を取り消す（属性による判定に戻る）
    pub fn clear_element_state(&mut self, node: NodeId) {
        if self.estates.remove(&node.0).is_some() {
            self.note_state(node.0);
        }
    }

    /// 設定された状態（なければ None）
    pub fn element_state(&self, node: NodeId) -> Option<ElementState> {
        self.estates.get(&node.0).copied()
    }

    /// :state() で見えるカスタム状態を設定する
    pub fn set_custom_states(&mut self, node: NodeId, names: &[&str]) {
        if !self.is_alive(node) || self.kind(node) != NodeKind::Element {
            return;
        }
        let same = match self.cstates.get(&node.0) {
            Some(v) => v.len() == names.len() && v.iter().zip(names).all(|(a, b)| a == b),
            None => names.is_empty(),
        };
        if same {
            return;
        }
        if names.is_empty() {
            self.cstates.remove(&node.0);
        } else {
            self.cstates.insert(node.0, names.iter().map(|s| alloc::string::String::from(*s)).collect());
        }
        self.note_state(node.0);
    }

    /// スクリプトのアニメーションを、要素にかける（同じ番号のものは入れ替える）
    pub fn set_effect(&mut self, node: NodeId, effect: crate::Effect) {
        if !self.is_alive(node) || self.kind(node) != NodeKind::Element {
            return;
        }
        let list = self.effects.entry(node.0).or_default();
        match list.binary_search_by_key(&effect.id, |e| e.id) {
            Ok(i) if list[i] == effect => return,
            Ok(i) => list[i] = effect,
            Err(i) => list.insert(i, effect),
        }
        self.note_effect(node);
    }

    /// `set_effect` でかけたものを外す
    pub fn remove_effect(&mut self, node: NodeId, id: u32) {
        let Some(list) = self.effects.get_mut(&node.0) else { return };
        let before = list.len();
        list.retain(|e| e.id != id);
        if list.len() == before {
            return;
        }
        if list.is_empty() {
            self.effects.remove(&node.0);
        }
        self.note_effect(node);
    }

    /// img が選んだ画像を覚える
    pub fn set_image_pick(&mut self, node: NodeId, pick: Option<super::ImagePick>) {
        if !self.is_alive(node) || self.picks.get(&node.0) == pick.as_ref() {
            return;
        }
        match pick {
            Some(p) => self.picks.insert(node.0, p),
            None => self.picks.remove(&node.0),
        };
        self.note_effect(node);
    }

    pub fn image_pick(&self, node: NodeId) -> Option<&super::ImagePick> {
        self.picks.get(&node.0)
    }

    // style 属性が変わったときと同じ範囲を、計算し直す
    fn note_effect(&mut self, node: NodeId) {
        if self.maybe_connected(node.0) {
            let Changes { attrs, overflow, .. } = &mut self.changes;
            push_limited(attrs, overflow, (node, atom::STYLE));
        }
    }

    pub(crate) fn has_custom_state(&self, node: u32, name: &str) -> bool {
        self.cstates.get(&node).is_some_and(|v| v.iter().any(|s| s == name))
    }

    pub(super) fn note_state(&mut self, n: u32) {
        if !self.maybe_connected(n) {
            return;
        }
        let ch = &mut self.changes;
        push_limited(&mut ch.states, &mut ch.overflow, NodeId(n));
    }

    /// 前回からの変更を取り出して、覚えている分を空にする
    pub fn take_changes(&mut self) -> Changes {
        core::mem::take(&mut self.changes)
    }

    // ---- フラグメントの解析 ----

    /// HTML のフラグメント解析（innerHTML / insertAdjacentHTML 用）。
    /// `context` の中に `html` を書いたものとして解析し、できた木を新しい DocumentFragment に入れて返す
    pub fn parse_fragment(&mut self, context: NodeId, html: &str) -> NodeId {
        self.parse_fragment_with(context, html, false)
    }

    /// `declarative` なら `<template shadowrootmode>` を shadow root にする（setHTMLUnsafe など）
    pub fn parse_fragment_with(&mut self, context: NodeId, html: &str, declarative: bool) -> NodeId {
        let frag = self.create_fragment();
        if !self.is_alive(context) {
            return frag;
        }
        // 文脈の要素（要素でなければ body 扱い）
        let mut el = context.0;
        if self.kind_of(el) == NodeKind::TemplateContent {
            el = self.nodes[el as usize].parent;
        }
        let (name, ns, mut in_form, mut annotation) = if self.kind_of(el) == NodeKind::Element {
            let tag = self.nodes[el as usize].a;
            let ns = tag >> NS_SHIFT;
            let annotation = ns == 2
                && Atom(tag & ATOM_MASK) == atom::ANNOTATION_XML
                && self.attr(NodeId(el), atom::ENCODING).is_some_and(|v| {
                    v.eq_ignore_ascii_case("text/html") || v.eq_ignore_ascii_case("application/xhtml+xml")
                });
            (String::from(self.atoms.name(Atom(tag & ATOM_MASK))), ns, false, annotation)
        } else {
            (String::from("body"), 0, false, false)
        };
        // 祖先に form があるか
        let mut p = el;
        while p != NONE {
            if self.kind_of(p) == NodeKind::Element && self.nodes[p as usize].a == atom::FORM.0 {
                in_form = true;
                break;
            }
            p = self.nodes[p as usize].parent;
        }
        if ns == 0 {
            annotation = false;
        }
        let src = crate::tree::parse_fragment_doc(&name, ns, in_form, annotation, declarative, self.scripts(context.0), html);
        self.import_children(&src, ROOT_HTML, frag.0);
        if !self.docs.is_empty() {
            let owner = self.owner(context);
            self.adopt(frag, owner);
        }
        frag
    }

    // src の node（ROOT_HTML なら、フラグメント解析の根の要素）の子を、dst の子として写す
    pub(super) fn import_children(&mut self, src: &Document, from: u32, dst: u32) {
        let from = if from == ROOT_HTML { src.nodes[ROOT as usize].first_child } else { from };
        let mut stack: Vec<(u32, u32)> = Vec::new();
        if from != NONE {
            stack.push((from, dst));
        }
        while let Some((src_parent, dst_parent)) = stack.pop() {
            let mut c = src.nodes[src_parent as usize].first_child;
            while c != NONE {
                let sn = src.nodes[c as usize];
                let new = match sn.meta & KIND_MASK {
                    2 => {
                        let local = Atom(sn.a & ATOM_MASK);
                        let local = if local.is_static() {
                            local
                        } else {
                            self.atoms.intern(src.atoms.name(local).as_bytes())
                        };
                        let tag = local.0 | (sn.a & !ATOM_MASK);
                        let first = self.attrs.len() as u32;
                        let count = (sn.meta >> COUNT_SHIFT) as usize;
                        for a in src.attrs_of(c) {
                            let name = if a.name.is_static() {
                                a.name
                            } else {
                                self.atoms.intern(src.atoms.name(a.name).as_bytes())
                            };
                            let (s, l) = self.push_str(src.attr_value(a));
                            self.attrs.push(Attr { name, ns: a.ns, ext: a.ext, start: s, len: l });
                        }
                        let id = if tag == atom::TEMPLATE.0 {
                            self.new_element(tag, (first, count as u32))
                        } else {
                            self.alloc(NodeKind::Element, count as u32, tag, first)
                        };
                        if tag == atom::TEMPLATE.0 {
                            // 中身は別のノード（src 側は c + 1、dst 側は id + 1）
                            stack.push((c + 1, id + 1));
                        }
                        id
                    }
                    3 | 4 => {
                        let (s, l) = self.push_str(src.slice(sn.a, sn.b));
                        self.alloc(if sn.meta & KIND_MASK == 3 { NodeKind::Text } else { NodeKind::Comment }, 0, s, l)
                    }
                    1 => {
                        let d = src.doctype(NodeId(c)).map(|d| (String::from(d.name), String::from(d.public_id), String::from(d.system_id)));
                        let Some((n, p, s)) = d else {
                            c = sn.next;
                            continue;
                        };
                        self.new_doctype(&n, &p, &s)
                    }
                    5 => {
                        let (s, l) = self.push_str(src.slice(sn.a, sn.b));
                        self.alloc(NodeKind::ProcessingInstruction, sn.meta >> COUNT_SHIFT, s, l)
                    }
                    _ => {
                        c = sn.next;
                        continue;
                    }
                };
                self.append(dst_parent, new);
                self.id_index(new);
                if !src.shadows.is_empty()
                    && sn.meta & KIND_MASK == 2
                    && let Some(&sr) = src.shadows.get(&c)
                    && let Some(root) = self.attach_shadow(NodeId(new))
                {
                    self.set_shadow_flags(root, src.shadow_flags.get(&sr).copied().unwrap_or(0));
                    stack.push((sr, root.0));
                }
                if sn.first_child != NONE {
                    stack.push((c, new));
                }
                c = sn.next;
            }
        }
    }
}

fn id_hash(s: &str) -> u64 {
    s.bytes().fold(0xCBF2_9CE4_8422_2325, |h, c| (h ^ c as u64).wrapping_mul(0x0000_0100_0000_01B3))
}

// フラグメント解析の結果の木で、根の `html` 要素を指す印
pub(crate) const ROOT_HTML: u32 = u32::MAX - 1;
