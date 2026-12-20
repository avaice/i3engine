//! 要素の方向（HTML の directionality）
//!
//! `directionality` は dir 属性・dir=auto・bdi・input と textarea の値・slot・shadow を見て ltr か rtl を返す。
//! 計算済みスタイルの `direction` や `:dir()` は、この値を使う。

use engine::{Document, NodeId, NodeKind, names};

use crate::{Page, form, shadow};

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Dir {
    Ltr,
    Rtl,
}

fn dir_attr(doc: &Document, el: NodeId) -> Option<&str> {
    let v = doc.attr(el, names::DIR)?;
    ["ltr", "rtl", "auto"].into_iter().find(|k| k.eq_ignore_ascii_case(v))
}

/// 文字列の最初の強い文字の方向
fn first_strong(s: &str) -> Option<Dir> {
    for c in s.chars() {
        let cp = c as u32;
        let rtl = matches!(cp, 0x0590..=0x08FF | 0xFB1D..=0xFDFF | 0xFE70..=0xFEFF | 0x10800..=0x10FFF | 0x1E800..=0x1EFFF);
        if c.is_alphabetic() {
            return Some(if rtl { Dir::Rtl } else { Dir::Ltr });
        }
    }
    None
}

fn text_input(p: &Page, el: NodeId) -> bool {
    p.doc.is_html(el, names::INPUT) && matches!(p.doc.attr(el, names::TYPE).map(|t| t.to_ascii_lowercase()).as_deref(), None | Some("text" | "search" | "tel" | "url" | "email" | "hidden"))
}

/// auto directionality。強い文字がなければ None
fn auto_directionality(vm: &i3engine_js::Vm, el: NodeId) -> Option<Dir> {
    let p = crate::page(vm);
    if p.doc.is_html(el, names::TEXTAREA) || text_input(p, el) {
        return first_strong(&form::value_of(vm, el));
    }
    let mut stack: alloc::vec::Vec<NodeId> = alloc::vec::Vec::new();
    push_children(p, el, &mut stack);
    while let Some(n) = stack.pop() {
        let doc = &p.doc;
        match doc.kind(n) {
            NodeKind::Text => {
                if let Some(d) = first_strong(doc.text(n)) {
                    return Some(d);
                }
            }
            NodeKind::Element => {
                let skip = doc.is_html(n, names::BDI) || doc.is_html(n, names::SCRIPT) || doc.is_html(n, names::STYLE) || doc.is_html(n, names::TEXTAREA) || dir_attr(doc, n).is_some();
                if !skip {
                    push_children(p, n, &mut stack);
                }
            }
            _ => {}
        }
    }
    None
}

/// 木の順に取り出せるよう、逆順に積む。slot は割り当てられたノード
fn push_children(p: &Page, el: NodeId, stack: &mut alloc::vec::Vec<NodeId>) {
    let kids: alloc::vec::Vec<NodeId> = if p.doc.is_html(el, names::SLOT) {
        match shadow::slot_nodes(p, el) {
            Some(l) if !l.is_empty() => l,
            _ => p.doc.children(el).collect(),
        }
    } else {
        p.doc.children(el).collect()
    };
    stack.extend(kids.into_iter().rev());
}

/// 要素の directionality
pub fn directionality(vm: &i3engine_js::Vm, el: NodeId) -> Dir {
    let p = crate::page(vm);
    let mut n = el;
    loop {
        let doc = &p.doc;
        match dir_attr(doc, n) {
            Some(v) if v.eq_ignore_ascii_case("ltr") => return Dir::Ltr,
            Some(v) if v.eq_ignore_ascii_case("rtl") => return Dir::Rtl,
            Some(_) => return auto_directionality(vm, n).unwrap_or(Dir::Ltr),
            None => {}
        }
        if doc.is_html(n, names::BDI) {
            return auto_directionality(vm, n).unwrap_or(Dir::Ltr);
        }
        // 親（slot に割り当てられていれば slot、shadow root なら host）
        let parent = shadow::assigned_slot(p, n).or_else(|| doc.parent(n)).or_else(|| doc.shadow_host(n));
        let Some(mut next) = parent else { return Dir::Ltr };
        if doc.kind(next) != NodeKind::Element {
            match doc.shadow_host(next) {
                Some(h) => next = h,
                None => return Dir::Ltr,
            }
        }
        n = next;
    }
}
