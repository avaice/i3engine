//! HTML の attribute change steps の入口
//!
//! 属性の追加・変更・削除（`dom::set_attr`・`dom::remove_attr`）は、ここを通る。
//! 要素ごとの処理は `changed` に足す。

use alloc::string::String;
use engine::{Atom, NodeId, names};
use i3engine_js::Vm;

use crate::{custom, page, shadow};

/// 名前空間なしの属性が変わった。old_present は変更前にその属性があったか、new は変更後の値（削除なら None）
pub(crate) fn changed(vm: &mut Vm, el: NodeId, name: Atom, old_present: bool, new: Option<&str>) {
    custom::attr_hook(vm, name);
    crate::img::attr_changed(vm, el, name);
    crate::link::attr_changed(vm, el, name);
    if name == names::SRC {
        crate::dom::src_changed(vm, el, new.is_none());
    }
    if name == names::SLOT || name == names::NAME {
        shadow::attr_changed(vm, el, name);
    }
    if name == names::WIDTH || name == names::HEIGHT {
        crate::canvas::size_set(vm, el);
    }
    if name == names::OPEN && page(vm).doc.is_html(el, names::DETAILS) {
        crate::dialog::details_open_changed(vm, el, old_present, new.is_some());
    }
    if name == names::POPOVER && page(vm).doc.top_layer(el).is_some() {
        crate::dialog::call(vm, crate::dialog::Call::Attr, el, None);
    }
    if !page(vm).aria_refs.is_empty() {
        let n = String::from(page(vm).doc.atoms().name(name));
        crate::ariaref::attr_changed(vm, el, &n);
    }
    if name == names::NONCE {
        // 内部スロット [[CryptographicNonce]]。属性が消えたら空にする
        page(vm).nonces.insert(el.index(), new.map(String::from).unwrap_or_default());
    }
}

/// 複製のあと: nonce の内部スロットを写す
pub(crate) fn cloned(vm: &mut Vm, from: NodeId, to: NodeId) {
    let p = page(vm);
    if p.nonces.is_empty() {
        return;
    }
    let (mut a, mut b) = (Some(from), Some(to));
    while let (Some(x), Some(y)) = (a, b) {
        if let Some(v) = p.nonces.get(&x.index()).cloned() {
            p.nonces.insert(y.index(), v);
        }
        a = p.doc.next_in_tree(x, from);
        b = p.doc.next_in_tree(y, to);
    }
}

/// ノードを解放したあと（番号は使い回される）
pub(crate) fn forget_dead(p: &mut crate::Page) {
    let doc = &p.doc;
    let alive = |i: usize| doc.is_alive(NodeId::from_index(i));
    p.nonces.retain(|&n, _| alive(n));
    p.aria_refs.retain(|k, l| {
        l.retain(|&n| doc.is_alive(n));
        alive(k.0)
    });
    p.aria_last.retain(|k, l| {
        l.retain(|&n| doc.is_alive(n));
        alive(k.0 as usize)
    });
}
