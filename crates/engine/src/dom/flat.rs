// 表示上の木（flat tree）: shadow host の子は shadow root の子、slot の子は割り当てられたノード（なければ slot の中身）

use super::*;

impl Document {
    /// slot に割り当てたノードを伝える（計算はホストがする）
    pub fn set_assigned(&mut self, slot: NodeId, nodes: &[NodeId]) {
        let old = self.slotted.get(&slot.0).map_or(&[][..], |l| l);
        if old.len() == nodes.len() && old.iter().zip(nodes).enumerate().all(|(i, (&o, n))| o == n.0 && self.slot_of.get(&o) == Some(&(slot.0, i as u32))) {
            return;
        }
        let old = if nodes.is_empty() {
            self.slotted.remove(&slot.0)
        } else {
            self.slotted.insert(slot.0, nodes.iter().map(|n| n.0).collect())
        };
        for n in old.into_iter().flatten() {
            if self.slot_of.get(&n).is_some_and(|s| s.0 == slot.0) {
                self.slot_of.remove(&n);
            }
        }
        for (i, n) in nodes.iter().enumerate() {
            self.slot_of.insert(n.0, (slot.0, i as u32));
        }
        // 割り当てられる前・外れた後のノードの扱いも変わるので、host から計算し直してもらう
        let mut n = slot.0;
        while self.nodes[n as usize].parent != NONE {
            n = self.nodes[n as usize].parent;
        }
        let host = self.host_of(n);
        if host != NONE {
            self.note_host(host);
        }
    }

    /// 割り当てられている slot
    pub fn slot_of(&self, n: NodeId) -> Option<NodeId> {
        self.slot_of.get(&n.0).map(|s| NodeId(s.0))
    }

    /// 木の根（文書か shadow root）の adoptedStyleSheets の中身を伝える
    pub fn set_adopted_sheets(&mut self, root: NodeId, texts: Vec<alloc::sync::Arc<str>>) {
        let same = match self.adopted.get(&root.0) {
            Some(old) => *old == texts,
            None => texts.is_empty(),
        };
        if same {
            return;
        }
        if texts.is_empty() {
            self.adopted.remove(&root.0);
        } else {
            self.adopted.insert(root.0, texts);
        }
        self.changes.sheets = true;
    }

    pub fn adopted_sheets(&self, root: NodeId) -> &[alloc::sync::Arc<str>] {
        self.adopted.get(&root.0).map_or(&[], |v| v)
    }

    /// host の shadow の中で、ノードが割り当てられている slot
    pub(crate) fn slots_in(&self, host: NodeId) -> impl Iterator<Item = NodeId> + '_ {
        let root = self.shadows.get(&host.0).filter(|_| !self.slotted.is_empty());
        root.into_iter().flat_map(|&r| self.descendants(NodeId(r))).filter(|s| self.slotted.contains_key(&s.0))
    }

    /// 文書につながっている shadow root（作られた順とは限らない）
    pub fn shadow_roots(&self) -> impl Iterator<Item = NodeId> + '_ {
        self.shadows.iter().filter(|(h, _)| self.is_connected(NodeId(**h))).map(|(_, r)| NodeId(*r))
    }

    /// node と、shadow の中も含めた子孫（親は子より先）
    pub fn including_descendants(&self, node: NodeId) -> Vec<NodeId> {
        let mut out = alloc::vec![node];
        out.extend(self.descendants(node));
        if !self.shadows.is_empty() {
            let mut i = 0;
            while i < out.len() {
                if let Some(&r) = self.shadows.get(&out[i].0) {
                    out.extend(self.descendants(NodeId(r)));
                }
                i += 1;
            }
        }
        out
    }

    // 親。shadow root なら host
    #[inline]
    pub(crate) fn including_parent(&self, n: u32) -> u32 {
        let node = &self.nodes[n as usize];
        if node.parent == NONE && node.meta & (KIND_MASK | SHADOW) == NodeKind::DocumentFragment as u32 | SHADOW { node.a } else { node.parent }
    }

    pub fn has_shadow(&self) -> bool {
        !self.shadows.is_empty()
    }

    pub(crate) fn shadow_raw(&self, n: u32) -> u32 {
        if self.shadows.is_empty() { NONE } else { self.shadows.get(&n).copied().unwrap_or(NONE) }
    }

    // n を含む木の根（文書、shadow root、つながっていない木の根）
    pub(crate) fn tree_root(&self, mut n: u32) -> u32 {
        while self.nodes[n as usize].parent != NONE {
            n = self.nodes[n as usize].parent;
        }
        n
    }

    // shadow root r の host（shadow root でなければ NONE）
    pub(crate) fn host_of(&self, r: u32) -> u32 {
        self.shadow_host(NodeId(r)).map_or(NONE, |h| h.0)
    }

    #[inline]
    pub(crate) fn slot_raw(&self, n: u32) -> u32 {
        if self.slot_of.is_empty() { NONE } else { self.slot_of.get(&n).map_or(NONE, |s| s.0) }
    }

    #[inline]
    pub(crate) fn flat_first_raw(&self, n: u32) -> u32 {
        if !self.shadows.is_empty() {
            if let Some(&r) = self.shadows.get(&n) {
                return self.nodes[r as usize].first_child;
            }
            if let Some(&first) = self.slotted.get(&n).and_then(|l| l.first()) {
                return first;
            }
        }
        self.nodes[n as usize].first_child
    }

    #[inline]
    pub(crate) fn flat_next_raw(&self, n: u32) -> u32 {
        if !self.slot_of.is_empty()
            && let Some(&(slot, i)) = self.slot_of.get(&n)
        {
            return self.slotted.get(&slot).and_then(|l| l.get(i as usize + 1)).copied().unwrap_or(NONE);
        }
        self.nodes[n as usize].next
    }

    #[inline]
    pub(crate) fn flat_prev_raw(&self, n: u32) -> u32 {
        if !self.slot_of.is_empty()
            && let Some(&(slot, i)) = self.slot_of.get(&n)
        {
            return self.slotted.get(&slot).and_then(|l| l.get((i as usize).checked_sub(1)?)).copied().unwrap_or(NONE);
        }
        self.nodes[n as usize].prev
    }

    // 表示上の木にないもの（割り当てのない host の子、使われない slot の中身）の親は NONE
    #[inline]
    pub(crate) fn flat_parent_raw(&self, n: u32) -> u32 {
        if self.shadows.is_empty() {
            return self.nodes[n as usize].parent;
        }
        if let Some(&(slot, _)) = self.slot_of.get(&n) {
            return slot;
        }
        let p = self.nodes[n as usize].parent;
        if p == NONE {
            return self.including_parent(n);
        }
        if self.nodes[p as usize].parent == NONE {
            let host = self.including_parent(p);
            if host != NONE {
                return host;
            }
        }
        if self.shadows.contains_key(&p) || self.slotted.contains_key(&p) { NONE } else { p }
    }

    pub fn flat_first_child(&self, n: NodeId) -> Option<NodeId> {
        self.link(self.flat_first_raw(n.0))
    }

    pub fn flat_next_sibling(&self, n: NodeId) -> Option<NodeId> {
        self.link(self.flat_next_raw(n.0))
    }

    pub fn flat_prev_sibling(&self, n: NodeId) -> Option<NodeId> {
        self.link(self.flat_prev_raw(n.0))
    }

    pub fn flat_parent(&self, n: NodeId) -> Option<NodeId> {
        self.link(self.flat_parent_raw(n.0))
    }

    pub fn flat_children(&self, n: NodeId) -> impl Iterator<Item = NodeId> + '_ {
        core::iter::successors(self.flat_first_child(n), |&c| self.flat_next_sibling(c))
    }

    /// node の表示上の子孫（手前に描くものほど後ろ）
    pub fn flat_descendants(&self, node: NodeId) -> Vec<NodeId> {
        let mut out = Vec::new();
        let mut stack = Vec::new();
        let mut next = self.flat_first_child(node);
        loop {
            while let Some(n) = next {
                out.push(n);
                stack.push(n);
                next = self.flat_first_child(n);
            }
            let Some(n) = stack.pop() else { return out };
            next = self.flat_next_sibling(n);
        }
    }

    pub(super) fn note_host(&mut self, host: u32) {
        if self.maybe_connected(host) {
            let ch = &mut self.changes;
            super::mutate::push_limited(&mut ch.hosts, &mut ch.overflow, NodeId(host));
        }
    }

    // n を木から外す前に、n と、n の中の slot の割り当てを外す
    pub(super) fn unslot(&mut self, n: u32) {
        if self.slot_of.contains_key(&n) {
            self.forget_slot_of(n);
            self.note_host(self.nodes[n as usize].parent);
        }
        let host = self.host_of(self.tree_root(n));
        if host == NONE {
            return;
        }
        let slots: Vec<u32> = core::iter::once(n).chain(self.descendants(NodeId(n)).map(|d| d.0)).filter(|d| self.slotted.contains_key(d)).collect();
        for &s in &slots {
            self.forget_slot(s);
        }
        if !slots.is_empty() {
            self.note_host(host);
        }
    }

    // n を解放する前に、割り当ての表から外す
    pub(super) fn forget_slot(&mut self, n: u32) {
        for m in self.slotted.remove(&n).into_iter().flatten() {
            if self.slot_of.get(&m).is_some_and(|s| s.0 == n) {
                self.slot_of.remove(&m);
            }
        }
        self.forget_slot_of(n);
    }

    fn forget_slot_of(&mut self, n: u32) {
        if let Some((slot, i)) = self.slot_of.remove(&n)
            && let Some(list) = self.slotted.get_mut(&slot)
        {
            list.retain(|&m| m != n);
            for (j, m) in list.iter().enumerate().skip(i as usize) {
                self.slot_of.insert(*m, (slot, j as u32));
            }
            if list.is_empty() {
                self.slotted.remove(&slot);
            }
        }
    }
}
