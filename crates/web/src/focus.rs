//! 逐次フォーカス移動（Tab・Shift+Tab）。tabindex の順、Shadow DOM のスコープ、delegatesFocus

use alloc::vec::Vec;

use engine::{NodeId, NodeKind};
use i3engine_js::Vm;

use crate::page;

/// 並べ替えの鍵（正の tabindex はその値、それ以外は末尾のグループ）
fn key_of(vm: &Vm, el: NodeId) -> i32 {
    match tab_value(vm, el) {
        Some(v) if v > 0 => v,
        _ => i32::MAX,
    }
}

fn tab_value(vm: &Vm, el: NodeId) -> Option<i32> {
    let v = page(vm).doc.attr(el, engine::names::TABINDEX).and_then(crate::reflect::parse_int);
    v.map(|v| v.clamp(i32::MIN as i64, i32::MAX as i64) as i32)
}

/// Tab で止まれる要素か
fn tabbable(vm: &Vm, el: NodeId) -> bool {
    crate::reflect::focusable(vm, el) && tab_value(vm, el).is_none_or(|v| v >= 0)
}

/// 平らな木での子（shadow host は shadow root の子、slot は割り当てられたノードか代替の子）
pub(crate) fn flat_children(vm: &Vm, n: NodeId) -> Vec<NodeId> {
    let p = page(vm);
    let doc = &p.doc;
    if let Some(sr) = doc.shadow_root(n) {
        return doc.children(sr).collect();
    }
    if doc.is_html(n, engine::names::SLOT) && crate::shadow::in_shadow(doc, n) {
        if let Some(list) = crate::shadow::slot_nodes(p, n).filter(|l| !l.is_empty()) {
            return list;
        }
    }
    doc.children(n).collect()
}

struct Item {
    el: NodeId,
    key: i32,
    own: bool,
    inner: Vec<NodeId>,
}

fn collect(vm: &Vm, nodes: &[NodeId], items: &mut Vec<Item>) {
    let doc = &page(vm).doc;
    for &e in nodes {
        if doc.kind(e) != NodeKind::Element {
            continue;
        }
        if let Some(sr) = doc.shadow_root(e) {
            let kids: Vec<NodeId> = doc.children(sr).collect();
            // tabindex が負の host は、中身ごと飛ばす
            let inner = if tab_value(vm, e).is_some_and(|v| v < 0) { Vec::new() } else { flatten(vm, &kids) };
            let own = tabbable(vm, e) && !crate::shadow::delegates_focus(page(vm), sr);
            items.push(Item { el: e, key: key_of(vm, e), own, inner });
        } else if doc.is_html(e, engine::names::SLOT) && crate::shadow::in_shadow(doc, e) {
            let kids = flat_children(vm, e);
            let inner = flatten(vm, &kids);
            items.push(Item { el: e, key: key_of(vm, e), own: tabbable(vm, e), inner });
        } else {
            if tabbable(vm, e) {
                items.push(Item { el: e, key: key_of(vm, e), own: true, inner: Vec::new() });
            }
            let kids: Vec<NodeId> = doc.children(e).collect();
            collect(vm, &kids, items);
        }
    }
}

fn flatten(vm: &Vm, nodes: &[NodeId]) -> Vec<NodeId> {
    let mut items = Vec::new();
    collect(vm, nodes, &mut items);
    items.sort_by_key(|i| i.key);
    let mut out = Vec::new();
    for i in items {
        if i.own {
            out.push(i.el);
        }
        out.extend(i.inner);
    }
    out
}

/// 文書の Tab の順
pub(crate) fn tab_order(vm: &Vm) -> Vec<NodeId> {
    let doc = &page(vm).doc;
    let kids: Vec<NodeId> = doc.children(doc.root()).collect();
    flatten(vm, &kids)
}

fn preorder(vm: &Vm, n: NodeId, out: &mut Vec<NodeId>) {
    if page(vm).doc.kind(n) == NodeKind::Element {
        out.push(n);
    }
    for c in flat_children(vm, n) {
        preorder(vm, c, out);
    }
}

/// Tab（backward なら Shift+Tab）。端を越えたら文書の外へ（フォーカスなし）
pub(crate) fn sequential(vm: &mut Vm, backward: bool) {
    let order = tab_order(vm);
    let cur = crate::Page::focused(vm);
    let next = match cur {
        None => if backward { order.last().copied() } else { order.first().copied() },
        Some(c) => match order.iter().position(|&n| n == c) {
            Some(i) => if backward { i.checked_sub(1).map(|i| order[i]) } else { order.get(i + 1).copied() },
            None => {
                // 順に載っていない要素からは、平らな木での位置を基準にする
                let mut all = Vec::new();
                let root = page(vm).doc.root();
                preorder(vm, root, &mut all);
                let pos = |n: NodeId| all.iter().position(|&x| x == n).unwrap_or(0);
                let here = pos(c);
                if backward { order.iter().rev().find(|&&n| pos(n) < here).copied() } else { order.iter().find(|&&n| pos(n) > here).copied() }
            }
        },
    };
    crate::Page::set_focus(vm, next);
}

/// n の下を、平らな木の順にたどった要素
pub(crate) fn flat_descendants(vm: &Vm, n: NodeId) -> Vec<NodeId> {
    let mut out = Vec::new();
    for c in flat_children(vm, n) {
        preorder(vm, c, &mut out);
    }
    out
}
