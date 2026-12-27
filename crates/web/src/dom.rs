//! DOM の書き換えと検索（Node / Element / Document / CharacterData）
//!
//! 木・属性・テキストの変更は必ずここの `insert` / `remove` / `set_attr` / `remove_attr` / `set_data` を通す
//! （DOM の版、孤児の記録。MutationObserver とカスタム要素もここに掛ける）。
//!
//! ノードの解放: 文書から外れた木（孤児）は、その中にラッパーが 1 つもなくなったら `Document::free` する。
//! ネイティブ関数が作ったばかりのノード（`fresh`）は、次に最上位へ戻るまで解放しない。

use alloc::format;
use alloc::string::String;
use alloc::vec::Vec;

use engine::css::SelectorList;
use engine::{Atom, DomError, Namespace, NodeId, NodeKind, names};
use i3engine_js::builtins::{accessor, arg, method};
use i3engine_js::{R, Value, Vm};

use crate::binding::{iface, is_html_doc, js_str, js_str_opt, node_of, proto, str_arg, this_doc, this_element, this_node, wrap, wrap_opt};
use crate::encoding::dom_error;
use crate::lists::{self, Kind};
use crate::{custom, mutation, page, shadow};

/// 解析済みセレクタを覚えておく数
const SELECTOR_CACHE: usize = 64;
/// 孤児がこれだけたまったら、GC を待たずに掃除する
const ORPHAN_SWEEP: usize = 2048;

// ---- 変更の通り道 ----

fn hierarchy_error(vm: &mut Vm, e: DomError, what: &str) -> Value {
    match e {
        DomError::HierarchyRequest => {
            dom_error(vm, &format!("Failed to execute '{}' on 'Node': The new child element contains the parent, or this node type cannot be inserted here.", what), "HierarchyRequestError")
        }
        DomError::NotFound => dom_error(
            vm,
            &format!("Failed to execute '{}' on 'Node': The node before which the new node is to be inserted is not a child of this node.", what),
            "NotFoundError",
        ),
    }
}

/// 作ったばかりのノードを記録する
pub(crate) fn created(vm: &Vm, n: NodeId) -> NodeId {
    let p = page(vm);
    p.orphans.push(n);
    p.fresh.push(n);
    p.scripts.forget(n);
    n
}

/// 作ったノードを文書 `d` のものにする
fn owned(vm: &mut Vm, n: NodeId, d: NodeId) -> NodeId {
    let doc = &mut page(vm).doc;
    if d != doc.root() {
        doc.adopt(n, d);
    }
    n
}

/// `node` を `parent` の子 `before` の前に入れる（フラグメントなら中身を移す）
pub fn insert(vm: &mut Vm, parent: NodeId, node: NodeId, before: Option<NodeId>, what: &str) -> R<()> {
    let p = page(vm);
    if let Err(e) = p.doc.can_insert(parent, node, before) {
        return Err(hierarchy_error(vm, e, what));
    }
    let implicit = custom::begin(vm);
    // MutationObserver 用: 入るノードと、元の親での位置
    let watch = mutation::active(vm);
    let is_frag = matches!(p.doc.kind(node), NodeKind::DocumentFragment | NodeKind::TemplateContent);
    let old_parent = if is_frag { None } else { p.doc.parent(node) };
    let added: Vec<NodeId> = if is_frag { p.doc.children(node).collect() } else { alloc::vec![node] };
    let from = if watch { old_parent.map(|op| (op, p.doc.prev_sibling(node), p.doc.next_sibling(node))) } else { None };
    if old_parent.is_some() {
        custom::before_remove(vm, node);
    }
    let p = page(vm);
    let mut adopted: Vec<(NodeId, NodeId, NodeId)> = Vec::new();
    if p.doc.has_extra_docs() {
        let d = p.doc.owner(parent);
        for &a in &added {
            let o = p.doc.owner(a);
            if o != d {
                p.doc.adopt(a, d);
                adopted.push((a, o, d));
            }
        }
    }
    for (a, o, d) in adopted {
        custom::adopted(vm, a, o, d);
    }
    let p = page(vm);
    let live = mutation::ranges_live(vm);
    // Range: 動かす元の位置（取り除く方を先に知らせる）
    let moved: Vec<(NodeId, NodeId, i32)> = if live {
        let doc = &p.doc;
        let mut v = Vec::new();
        if let Some(op) = old_parent {
            v.push((op, node, index_of(doc, node)));
        } else if is_frag {
            for &a in &added {
                v.push((node, a, 0));
            }
        }
        v
    } else {
        Vec::new()
    };
    if live && old_parent.is_some() {
        mutation::range_event_nodes(vm, 5, node, 0, node);
    }
    let p = page(vm);
    p.doc.insert_before(parent, node, before);
    p.dom_version = p.dom_version.wrapping_add(1);
    if live {
        for (op, n, i) in moved {
            mutation::range_event_nodes(vm, 0, op, i, n);
        }
        if let Some(&first) = added.first() {
            let i = index_of(&page(vm).doc, first);
            mutation::range_event(vm, 1, Some(parent), Value::smi(i), Value::smi(added.len() as i32), Value::UNDEFINED);
        }
    }
    if watch {
        if let Some((op, prev, next)) = from {
            mutation::child_list(vm, op, &[], &[node], prev, next);
        }
        if let Some(&first) = added.first() {
            let prev = page(vm).doc.prev_sibling(first);
            mutation::child_list(vm, parent, &added, &[], prev, before);
        }
    }
    if page(vm).doc.has_shadows() {
        match old_parent {
            Some(op) => shadow::children_changed(vm, op, &added),
            None if is_frag => shadow::children_changed(vm, node, &added),
            None => {}
        }
        shadow::children_changed(vm, parent, &added);
    }
    custom::after_insert(vm, parent, &added);
    crate::img::inserted(vm, &added);
    crate::link::inserted(vm, parent, &added);
    crate::form::inserted(vm);
    crate::refresh::inserted(vm, &added);
    if page(vm).scripts.has_pending() {
        crate::script::poke(vm);
    }
    if implicit {
        custom::end(vm);
    }
    Ok(())
}

/// 親の子の中での位置
fn index_of(doc: &engine::Document, n: NodeId) -> i32 {
    let mut i = 0;
    let mut c = doc.prev_sibling(n);
    while let Some(x) = c {
        i += 1;
        c = doc.prev_sibling(x);
    }
    i
}

/// 親から外す
pub fn remove(vm: &mut Vm, node: NodeId) {
    let Some(parent) = page(vm).doc.parent(node) else { return };
    let implicit = custom::begin(vm);
    custom::before_remove(vm, node);
    let p = page(vm);
    let (prev, next) = (p.doc.prev_sibling(node), p.doc.next_sibling(node));
    let at = if mutation::ranges_live(vm) { Some(index_of(&page(vm).doc, node)) } else { None };
    if at.is_some() {
        mutation::range_event_nodes(vm, 5, node, 0, node);
    }
    let p = page(vm);
    p.doc.remove(node);
    if let Some(at) = at {
        mutation::range_event_nodes(vm, 0, parent, at, node);
    }
    let p = page(vm);
    p.orphans.push(node);
    if p.mutation.watching() {
        // 記録（removedNodes）に入るまで解放させない
        p.fresh.push(node);
    }
    p.dom_version = p.dom_version.wrapping_add(1);
    mutation::child_list(vm, parent, &[], &[node], prev, next);
    shadow::children_changed(vm, parent, &[node]);
    custom::after_remove(vm);
    crate::dialog::detached(vm);
    crate::img::removed(vm, node, parent, next);
    crate::link::removed(vm, node, parent);
    if implicit {
        custom::end(vm);
    }
}

/// f の中の変更は MutationObserver に知らせない（呼ぶ側がまとめて 1 件にする）
fn quietly<T>(vm: &mut Vm, f: impl FnOnce(&mut Vm) -> T) -> T {
    mutation::pause(vm);
    let r = f(vm);
    mutation::resume(vm);
    r
}

/// parent の子の入れ替えを 1 件の記録にして知らせる。added はフラグメントなら中身
fn children_of(vm: &Vm, node: NodeId) -> Vec<NodeId> {
    let doc = &page(vm).doc;
    if matches!(doc.kind(node), NodeKind::DocumentFragment | NodeKind::TemplateContent) { doc.children(node).collect() } else { alloc::vec![node] }
}

/// 子を全部外す
pub(crate) fn remove_children(vm: &mut Vm, parent: NodeId) {
    let kids: Vec<NodeId> = page(vm).doc.children(parent).collect();
    for k in kids {
        remove(vm, k);
    }
}

pub fn set_attr(vm: &mut Vm, el: NodeId, name: Atom, value: &str) {
    if name == names::MUTED {
        crate::media::muted_will_change(vm, el);
    }
    let p = page(vm);
    let watch = mutation::active(vm);
    let ce = custom::watches_attrs(vm, el);
    let old = if watch || ce { Some(p.doc.attr(el, name).map(String::from)) } else { None };
    let was_present = p.doc.attr(el, name).is_some();
    if p.doc.attr(el, name) != Some(value) {
        p.doc.set_attr(el, name, value);
        p.dom_version = p.dom_version.wrapping_add(1);
    }
    if let Some(old) = old {
        let n = String::from(page(vm).doc.atoms().name(name));
        if watch {
            mutation::attribute(vm, el, &n, old.as_deref());
        }
        if ce {
            let implicit = custom::begin(vm);
            custom::attr_changed(vm, el, &n, None, old.as_deref(), Some(value));
            if implicit {
                custom::end(vm);
            }
        }
    }
    crate::attrsteps::changed(vm, el, name, was_present, Some(value));
}

/// src が変わった要素ごとの後始末（スクリプトの実行、動画の読み込み直し）
pub(crate) fn src_changed(vm: &mut Vm, el: NodeId, removed: bool) {
    let p = page(vm);
    if p.scripts.has_pending() && !removed {
        crate::script::poke(vm);
    }
    if p.media.wants_src() && (p.doc.is_html(el, names::VIDEO) || p.doc.is_html(el, names::AUDIO)) {
        crate::media::src_changed(vm, el);
    }
}

pub fn remove_attr(vm: &mut Vm, el: NodeId, name: Atom) {
    if name == names::MUTED {
        crate::media::muted_will_change(vm, el);
    }
    let watch = mutation::active(vm);
    let ce = custom::watches_attrs(vm, el);
    let nodes = crate::attrs::has_nodes(vm, el);
    let p = page(vm);
    let old = if watch || ce || nodes { p.doc.attr(el, name).map(String::from) } else { None };
    if p.doc.remove_attr(el, name) {
        p.dom_version = p.dom_version.wrapping_add(1);
        if let Some(old) = old {
            let n = String::from(page(vm).doc.atoms().name(name));
            if nodes {
                crate::attrs::removed(vm, el, &n, None, &n, &old);
            }
            if watch {
                mutation::attribute(vm, el, &n, Some(&old));
            }
            if ce {
                let implicit = custom::begin(vm);
                custom::attr_changed(vm, el, &n, None, Some(&old), None);
                if implicit {
                    custom::end(vm);
                }
            }
        }
        crate::attrsteps::changed(vm, el, name, true, None);
    }
}

pub fn set_data(vm: &mut Vm, n: NodeId, data: &str) {
    let old_len = if mutation::ranges_live(vm) { Some(page(vm).doc.text(n).encode_utf16().count() as i32) } else { None };
    let new_len = if old_len.is_some() { data.encode_utf16().count() as i32 } else { 0 };
    set_data_at(vm, n, data, 0, old_len.unwrap_or(0), new_len);
}

/// 文字を offset から count 個、new_len 個に置き換えた結果 data になる（Range の境界の直し方に使う）
fn set_data_at(vm: &mut Vm, n: NodeId, data: &str, offset: i32, count: i32, new_len: i32) {
    let p = page(vm);
    let old = if mutation::active(vm) { Some(String::from(p.doc.text(n))) } else { None };
    p.doc.set_data(n, data);
    if mutation::ranges_live(vm) {
        mutation::range_event(vm, 2, Some(n), Value::smi(offset), Value::smi(count), Value::smi(new_len));
    }
    if let Some(old) = old {
        mutation::char_data(vm, n, &old);
    }
    crate::link::text_changed(vm, n);
}

/// 最上位（JS もネイティブも走っていない所）で呼ぶ。作りたてのノードの保護を解き、たまった孤児を掃除する
pub fn housekeeping(vm: &mut Vm) {
    let p = page(vm);
    p.fresh.clear();
    let limit = p.orphan_limit.max(ORPHAN_SWEEP);
    if p.orphans.len() < limit {
        return;
    }
    sweep_orphans(p);
    if p.orphans.len() >= limit / 2 {
        // ラッパーが残っている孤児が多い。JS のヒープは小さくても DOM がたまるので、GC で確かめる
        vm.note_stack();
        vm.gc();
        // それでも残った分（JS が本当に持っている）の 2 倍たまるまでは、次の GC をしない
        let p = page(vm);
        p.orphan_limit = p.orphans.len() * 2;
    }
}

/// ラッパーが 1 つもない孤児の木を解放する（GC の後と housekeeping から）
pub(crate) fn sweep_orphans(p: &mut crate::Page) {
    let doc = &p.doc;
    let root_of = |n: NodeId| shadow::including_root(doc, n);
    // 解放してはいけない木の根: 作りたてのノードと、静的なリストに入っているノードのいる木
    let mut keep: Vec<u32> = Vec::new();
    for &n in p.fresh.iter() {
        if doc.is_alive(n) {
            keep.push(root_of(n).index() as u32);
        }
    }
    for n in p.scripts.loading().chain(p.custom.pinned()).chain(p.shadow.pinned()).chain(p.input.pinned()) {
        if doc.is_alive(n) {
            keep.push(root_of(n).index() as u32);
        }
    }
    for l in p.lists.slots.iter() {
        if l.obj.0 != 0 {
            for &n in l.items.iter() {
                if doc.is_alive(n) {
                    keep.push(root_of(n).index() as u32);
                }
            }
        }
    }
    keep.sort_unstable();
    keep.dedup();
    let mut orphans = core::mem::take(&mut p.orphans);
    orphans.sort_unstable_by_key(|n| n.index());
    orphans.dedup();
    let doc_root = doc.root();
    let mut rest = Vec::new();
    let mut dead = Vec::new();
    for n in orphans {
        // もう孤児でない（解放済み・どこかに入った・文書そのもの・template の中身）
        if !doc.is_alive(n) || doc.parent(n).is_some() || n == doc_root || doc.kind(n) == NodeKind::TemplateContent || doc.shadow_host(n).is_some() {
            continue;
        }
        let pinned = keep.binary_search(&(n.index() as u32)).is_ok() || has_wrapper(p, n);
        if pinned {
            rest.push(n);
        } else {
            dead.push(n);
        }
    }
    // 文書は、その文書のノードが他で生き残っている間は解放しない
    if doc.has_extra_docs() && dead.iter().any(|&n| doc.kind(n) == NodeKind::Document) {
        let mut roots: Vec<u32> = dead.iter().map(|n| n.index() as u32).collect();
        roots.sort_unstable();
        let mut needed: Vec<u32> = Vec::new();
        for (n, d) in doc.owned_docs() {
            if doc.is_alive(n) && roots.binary_search(&(root_of(n).index() as u32)).is_err() {
                needed.push(d.index() as u32);
            }
        }
        needed.sort_unstable();
        dead.retain(|&n| {
            let keep = doc.kind(n) == NodeKind::Document && needed.binary_search(&(n.index() as u32)).is_ok();
            if keep {
                rest.push(n);
            }
            !keep
        });
    }
    if !dead.is_empty() {
        p.doc.free_all(&dead);
        p.mutation.forget_dead(&p.doc);
        p.media.forget_dead(&p.doc);
        p.canvas.forget_dead(&p.doc);
        p.input.forget_dead(&p.doc);
        p.elems.forget_dead(&p.doc);
        p.dialog.forget_dead(&p.doc);
        p.target = p.target.filter(|&n| p.doc.is_alive(n));
        p.custom.forget_dead(&p.doc);
        p.shadow.forget_dead(&p.doc);
        crate::attrsteps::forget_dead(p);
    }
    p.orphans = rest;
}

/// 木の中にラッパーのあるノードがあるか（template の中身も見る）
fn has_wrapper(p: &crate::Page, root: NodeId) -> bool {
    let doc = &p.doc;
    let has = |n: NodeId| p.wrappers.get(n.index()).is_some_and(|w| w.0 != 0);
    if has(root) {
        return true;
    }
    let shadows = doc.has_shadows();
    for d in doc.descendants(root) {
        if has(d) {
            return true;
        }
        if let Some(c) = doc.template_content(d) {
            if has_wrapper(p, c) {
                return true;
            }
        }
        if shadows && let Some(r) = doc.shadow_root(d) && has_wrapper(p, r) {
            return true;
        }
    }
    if let Some(c) = doc.template_content(root) {
        return has_wrapper(p, c);
    }
    if shadows && let Some(r) = doc.shadow_root(root) {
        return has_wrapper(p, r);
    }
    false
}

// ---- 引数 ----

fn node_arg(vm: &mut Vm, args: &[Value], i: usize, what: &str) -> R<NodeId> {
    match node_of(vm, arg(args, i)) {
        Some(n) => Ok(n),
        None => Err(vm.type_error(&format!("Failed to execute '{}' on 'Node': parameter {} is not of type 'Node'.", what, i + 1))),
    }
}

fn node_or_null(vm: &mut Vm, args: &[Value], i: usize, what: &str) -> R<Option<NodeId>> {
    let v = arg(args, i);
    if v.is_nullish() { Ok(None) } else { node_arg(vm, args, i, what).map(Some) }
}

/// (Node or DOMString)... を 1 つのノードにする（複数ならフラグメント）
fn nodes_into_node(vm: &mut Vm, args: &[Value]) -> R<NodeId> {
    let mut nodes = Vec::with_capacity(args.len());
    for &a in args {
        match node_of(vm, a) {
            Some(n) => nodes.push(n),
            None => {
                let s = vm.to_rust_string(a)?;
                let t = page(vm).doc.create_text(&s);
                nodes.push(created(vm, t));
            }
        }
    }
    if nodes.len() == 1 {
        return Ok(nodes[0]);
    }
    let f = page(vm).doc.create_fragment();
    created(vm, f);
    for n in nodes {
        insert(vm, f, n, None, "append")?;
    }
    Ok(f)
}

// ---- Node ----

fn append_child(vm: &mut Vm, this: Value, args: &[Value]) -> R<Value> {
    let parent = this_node(vm, this)?;
    let node = node_arg(vm, args, 0, "appendChild")?;
    insert(vm, parent, node, None, "appendChild")?;
    Ok(args[0])
}

fn insert_before(vm: &mut Vm, this: Value, args: &[Value]) -> R<Value> {
    let parent = this_node(vm, this)?;
    let node = node_arg(vm, args, 0, "insertBefore")?;
    let before = node_or_null(vm, args, 1, "insertBefore")?;
    insert(vm, parent, node, before, "insertBefore")?;
    Ok(args[0])
}

/// 入れられるかだけ確かめる（Range.insertNode が分割の前に使う）
pub(crate) fn check_insert(vm: &mut Vm, _this: Value, args: &[Value]) -> R<Value> {
    let parent = node_arg(vm, args, 0, "insertNode")?;
    let node = node_arg(vm, args, 1, "insertNode")?;
    let before = node_or_null(vm, args, 2, "insertNode")?;
    if let Err(e) = page(vm).doc.can_insert(parent, node, before) {
        return Err(hierarchy_error(vm, e, "insertNode"));
    }
    Ok(Value::UNDEFINED)
}

/// ParentNode.moveBefore（木につながったまま動かす）
fn move_before(vm: &mut Vm, this: Value, args: &[Value]) -> R<Value> {
    let parent = this_node(vm, this)?;
    if args.len() < 2 {
        return Err(vm.type_error("Failed to execute 'moveBefore' on 'Node': 2 arguments required."));
    }
    let node = node_arg(vm, args, 0, "moveBefore")?;
    let mut before = node_or_null(vm, args, 1, "moveBefore")?;
    let doc = &page(vm).doc;
    let ok = crate::shadow::is_connected(doc, parent) && crate::shadow::is_connected(doc, node) && doc.owner(parent) == doc.owner(node);
    if !ok {
        return Err(dom_error(vm, "Failed to execute 'moveBefore' on 'Node': The new child and the parent must both be connected and in the same tree.", "HierarchyRequestError"));
    }
    if !matches!(doc.kind(node), NodeKind::Element | NodeKind::Text | NodeKind::Comment | NodeKind::ProcessingInstruction) {
        return Err(dom_error(vm, "Failed to execute 'moveBefore' on 'Node': The new child is not an Element or CharacterData.", "HierarchyRequestError"));
    }
    if before == Some(node) {
        before = doc.next_sibling(node);
    }
    custom::moving(vm, |vm| insert(vm, parent, node, before, "moveBefore"))?;
    Ok(Value::UNDEFINED)
}

fn remove_child(vm: &mut Vm, this: Value, args: &[Value]) -> R<Value> {
    let parent = this_node(vm, this)?;
    let child = node_arg(vm, args, 0, "removeChild")?;
    if page(vm).doc.parent(child) != Some(parent) {
        return Err(dom_error(vm, "Failed to execute 'removeChild' on 'Node': The node to be removed is not a child of this node.", "NotFoundError"));
    }
    remove(vm, child);
    Ok(args[0])
}

fn replace_child(vm: &mut Vm, this: Value, args: &[Value]) -> R<Value> {
    custom::scope(vm, |vm| replace_child_in(vm, this, args))
}

fn replace_child_in(vm: &mut Vm, this: Value, args: &[Value]) -> R<Value> {
    let parent = this_node(vm, this)?;
    let node = node_arg(vm, args, 0, "replaceChild")?;
    let old = node_arg(vm, args, 1, "replaceChild")?;
    let p = page(vm);
    // 検査の順は仕様どおり（親の種類・祖先、old が子か、node の種類）。engine の can_replace が持っている
    if let Err(e) = p.doc.can_replace(parent, node, old) {
        return Err(match e {
            DomError::NotFound => dom_error(vm, "Failed to execute 'replaceChild' on 'Node': The node to be replaced is not a child of this node.", "NotFoundError"),
            e => hierarchy_error(vm, e, "replaceChild"),
        });
    }
    let mut next = p.doc.next_sibling(old);
    if next == Some(node) {
        next = p.doc.next_sibling(node);
    }
    // 入れるノードが別の所にあれば、先にそこから外す（その親への記録になる）
    if node != old {
        remove(vm, node);
    }
    let prev = page(vm).doc.prev_sibling(old);
    let added = children_of(vm, node);
    quietly(vm, |vm| {
        remove(vm, old);
        insert(vm, parent, node, next, "replaceChild")
    })?;
    mutation::child_list(vm, parent, &added, &[old], prev, next);
    Ok(args[1])
}

/// ノードの写し。deep なら子孫も
/// upgrade: 写しのカスタム要素をアップグレードする（template の中身の写しはしない）
fn clone_node_in(vm: &mut Vm, n: NodeId, deep: bool, upgrade: bool) -> R<NodeId> {
    if page(vm).doc.shadow_host(n).is_some() {
        return Err(dom_error(vm, "Failed to execute 'cloneNode' on 'Node': ShadowRoot nodes are not clonable.", "NotSupportedError"));
    }
    let owner = page(vm).doc.owner(n);
    match page(vm).doc.clone_node(n, deep) {
        Some(c) => {
            created(vm, c);
            if page(vm).doc.kind(c) == NodeKind::Document {
                // 根の文書の写しは、今の URL を持つ
                if owner == page(vm).doc.root() {
                    let url = page(vm).url.clone();
                    if let Some(i) = page(vm).doc.doc_info_mut(c) {
                        i.url = url;
                    }
                }
            } else {
                owned(vm, c, owner);
            }
            crate::script::cloned(vm, n, c);
            crate::img::cloned(vm, c);
            custom::copy_registries(vm, n, c);
            crate::form::cloned(vm, n, c);
            crate::attrsteps::cloned(vm, n, c);
            if upgrade && owner == page(vm).doc.root() {
                custom::cloned(vm, n, c);
            }
            Ok(c)
        }
        None => Err(dom_error(vm, "Failed to execute 'cloneNode' on 'Node': This node type is not supported.", "NotSupportedError")),
    }
}

fn clone_node_js(vm: &mut Vm, this: Value, args: &[Value]) -> R<Value> {
    let n = this_node(vm, this)?;
    let deep = vm.to_boolean(arg(args, 0));
    let inert = in_template(&page(vm).doc, n);
    let c = custom::scope(vm, |vm| clone_node_in(vm, n, deep, !inert))?;
    Ok(wrap(vm, c))
}

/// template の中身の中か（そこの写しはカスタム要素にならない）
fn in_template(doc: &engine::Document, mut n: NodeId) -> bool {
    loop {
        if doc.kind(n) == NodeKind::TemplateContent {
            return true;
        }
        match doc.parent(n) {
            Some(p) => n = p,
            None => return false,
        }
    }
}

fn set_text_content(vm: &mut Vm, this: Value, args: &[Value]) -> R<Value> {
    custom::scope(vm, |vm| set_text_content_in(vm, this, args))
}

fn set_text_content_in(vm: &mut Vm, this: Value, args: &[Value]) -> R<Value> {
    let n = this_node(vm, this)?;
    let v = arg(args, 0);
    let s = if v.is_nullish() { String::new() } else { vm.to_rust_string(v)? };
    let p = page(vm);
    match p.doc.kind(n) {
        NodeKind::Document | NodeKind::Doctype => {}
        NodeKind::Text | NodeKind::Comment | NodeKind::ProcessingInstruction => set_data(vm, n, &s),
        _ => {
            let kids: Vec<NodeId> = p.doc.children(n).collect();
            // エンジンは「テキスト 1 つだけ」ならそのノードを書き換えて済ませる（速い）。
            // JS から違いが見えるとき（そのテキストを JS が持っている・変更を見張られている）は、決まりどおり入れ替える
            let seen = kids.iter().any(|k| p.wrappers.get(k.index()).is_some_and(|w| w.0 != 0)) || mutation::active(vm) || mutation::ranges_live(vm);
            if !seen {
                p.doc.set_text_content(n, &s);
                p.orphans.extend(kids.iter().copied());
                p.dom_version = p.dom_version.wrapping_add(1);
                crate::link::children_changed(vm, n);
            } else {
                let t = if s.is_empty() {
                    None
                } else {
                    let t = p.doc.create_text(&s);
                    Some(created(vm, t))
                };
                quietly(vm, |vm| {
                    for &k in kids.iter() {
                        remove(vm, k);
                    }
                    match t {
                        Some(t) => insert(vm, n, t, None, "textContent"),
                        None => Ok(()),
                    }
                })?;
                let added: Vec<NodeId> = t.into_iter().collect();
                mutation::child_list(vm, n, &added, &kids, None, None);
            }
        }
    }
    Ok(Value::UNDEFINED)
}

fn is_data(vm: &Vm, n: NodeId) -> bool {
    matches!(page(vm).doc.kind(n), NodeKind::Text | NodeKind::Comment | NodeKind::ProcessingInstruction)
}

fn node_value(vm: &mut Vm, this: Value, _: &[Value]) -> R<Value> {
    let n = this_node(vm, this)?;
    if !is_data(vm, n) {
        return Ok(Value::NULL);
    }
    let s = String::from(page(vm).doc.text(n));
    Ok(js_str(vm, &s))
}

fn set_node_value(vm: &mut Vm, this: Value, args: &[Value]) -> R<Value> {
    let n = this_node(vm, this)?;
    if is_data(vm, n) {
        let v = arg(args, 0);
        let s = if v.is_nullish() { String::new() } else { vm.to_rust_string(v)? };
        set_data(vm, n, &s);
    }
    Ok(Value::UNDEFINED)
}

/// 隣り合うテキストをまとめ、空のテキストを消す
fn normalize(vm: &mut Vm, this: Value, args: &[Value]) -> R<Value> {
    custom::scope(vm, |vm| normalize_in(vm, this, args))
}

fn normalize_in(vm: &mut Vm, this: Value, _: &[Value]) -> R<Value> {
    let root = this_node(vm, this)?;
    let all: Vec<NodeId> = {
        let doc = &page(vm).doc;
        doc.descendants(root).filter(|&d| doc.is_exclusive_text(d)).collect()
    };
    for t in all {
        let p = page(vm);
        if !p.doc.is_alive(t) || p.doc.parent(t).is_none() {
            continue;
        }
        if p.doc.prev_sibling(t).is_some_and(|s| p.doc.is_exclusive_text(s)) {
            continue; // 前のテキストにまとめ済み
        }
        let mut s = String::from(p.doc.text(t));
        let mut merged = Vec::new();
        let mut next = p.doc.next_sibling(t);
        while let Some(x) = next {
            if !p.doc.is_exclusive_text(x) {
                break;
            }
            merged.push(x);
            next = p.doc.next_sibling(x);
        }
        if s.is_empty() {
            remove(vm, t);
            continue;
        }
        let live = mutation::ranges_live(vm);
        let start = s.encode_utf16().count() as i32;
        let mut texts = Vec::new();
        for &m in &merged {
            let text = String::from(page(vm).doc.text(m));
            s.push_str(&text);
            texts.push(text.encode_utf16().count() as i32);
        }
        let total: i32 = start + texts.iter().sum::<i32>();
        // データの追加が先、そのあと併合される側の範囲を付け替える
        set_data_at(vm, t, &s, start, 0, total - start);
        if live {
            let mut len = start;
            for (&m, &n) in merged.iter().zip(texts.iter()) {
                mutation::range_event_nodes(vm, 4, t, len, m);
                len += n;
            }
        }
        for m in merged {
            remove(vm, m);
        }
    }
    Ok(Value::UNDEFINED)
}

fn is_same_node(vm: &mut Vm, this: Value, args: &[Value]) -> R<Value> {
    let n = this_node(vm, this)?;
    Ok(Value::bool(node_of(vm, arg(args, 0)) == Some(n)))
}

fn equal(doc: &engine::Document, a: NodeId, b: NodeId) -> bool {
    if doc.kind(a) != doc.kind(b) {
        return false;
    }
    match doc.kind(a) {
        NodeKind::Element => {
            if doc.tag(a) != doc.tag(b) || doc.attrs(a).len() != doc.attrs(b).len() {
                return false;
            }
            if !doc.attrs(a).iter().all(|x| doc.attr(b, x.name) == Some(doc.attr_value(x))) {
                return false;
            }
        }
        NodeKind::Text | NodeKind::Comment | NodeKind::ProcessingInstruction => {
            if doc.text(a) != doc.text(b) {
                return false;
            }
        }
        _ => {}
    }
    let (mut x, mut y) = (doc.first_child(a), doc.first_child(b));
    loop {
        match (x, y) {
            (None, None) => return true,
            (Some(p), Some(q)) => {
                if !equal(doc, p, q) {
                    return false;
                }
                x = doc.next_sibling(p);
                y = doc.next_sibling(q);
            }
            _ => return false,
        }
    }
}

fn is_equal_node(vm: &mut Vm, this: Value, args: &[Value]) -> R<Value> {
    let n = this_node(vm, this)?;
    let Some(o) = node_of(vm, arg(args, 0)) else { return Ok(Value::FALSE) };
    Ok(Value::bool(equal(&page(vm).doc, n, o)))
}

/// 根から自分までの道（根が先頭）
fn path(doc: &engine::Document, mut n: NodeId) -> Vec<NodeId> {
    let mut v = alloc::vec![n];
    while let Some(p) = doc.parent(n) {
        v.push(p);
        n = p;
    }
    v.reverse();
    v
}

fn compare_document_position(vm: &mut Vm, this: Value, args: &[Value]) -> R<Value> {
    let a = this_node(vm, this)?;
    let b = node_arg(vm, args, 0, "compareDocumentPosition")?;
    if a == b {
        return Ok(Value::smi(0));
    }
    let doc = &page(vm).doc;
    let (pa, pb) = (path(doc, a), path(doc, b));
    if pa[0] != pb[0] {
        // 別の木: 順序は実装依存だが一貫させる
        return Ok(Value::smi(1 | 32 | if pa[0].index() < pb[0].index() { 4 } else { 2 }));
    }
    let common = pa.iter().zip(pb.iter()).take_while(|(x, y)| x == y).count();
    if common == pb.len() {
        return Ok(Value::smi(8 | 2)); // b が a を含む
    }
    if common == pa.len() {
        return Ok(Value::smi(16 | 4)); // b は a の中
    }
    // 分かれた所の兄弟の順
    let (x, y) = (pa[common], pb[common]);
    let mut s = doc.next_sibling(x);
    while let Some(n) = s {
        if n == y {
            return Ok(Value::smi(4));
        }
        s = doc.next_sibling(n);
    }
    Ok(Value::smi(2))
}

fn get_root_node(vm: &mut Vm, this: Value, args: &[Value]) -> R<Value> {
    let n = this_node(vm, this)?;
    let o = arg(args, 0);
    let composed = if vm.heap_is_object(o) {
        let k = vm.key_from_str("composed");
        let v = vm.get(o, k, o)?;
        vm.to_boolean(v)
    } else {
        false
    };
    let doc = &page(vm).doc;
    let r = if composed { shadow::including_root(doc, n) } else { shadow::root(doc, n) };
    Ok(wrap(vm, r))
}

fn child_nodes(vm: &mut Vm, this: Value, _: &[Value]) -> R<Value> {
    let n = this_node(vm, this)?;
    Ok(lists::child_nodes(vm, n))
}

// ---- ChildNode / ParentNode ----

fn children(vm: &mut Vm, this: Value, _: &[Value]) -> R<Value> {
    let n = this_node(vm, this)?;
    Ok(lists::children(vm, n))
}

fn is_el(vm: &Vm, n: NodeId) -> bool {
    page(vm).doc.kind(n) == NodeKind::Element
}

fn first_element_child(vm: &mut Vm, this: Value, _: &[Value]) -> R<Value> {
    let n = this_node(vm, this)?;
    let doc = &page(vm).doc;
    let c = doc.children(n).find(|&k| doc.kind(k) == NodeKind::Element);
    Ok(wrap_opt(vm, c))
}

fn last_element_child(vm: &mut Vm, this: Value, _: &[Value]) -> R<Value> {
    let n = this_node(vm, this)?;
    let doc = &page(vm).doc;
    let mut c = doc.last_child(n);
    while let Some(x) = c {
        if doc.kind(x) == NodeKind::Element {
            break;
        }
        c = doc.prev_sibling(x);
    }
    Ok(wrap_opt(vm, c))
}

fn child_element_count(vm: &mut Vm, this: Value, _: &[Value]) -> R<Value> {
    let n = this_node(vm, this)?;
    let doc = &page(vm).doc;
    Ok(Value::smi(doc.children(n).filter(|&k| doc.kind(k) == NodeKind::Element).count() as i32))
}

fn next_element_sibling(vm: &mut Vm, this: Value, _: &[Value]) -> R<Value> {
    let n = this_node(vm, this)?;
    let doc = &page(vm).doc;
    let mut c = doc.next_sibling(n);
    while let Some(x) = c {
        if doc.kind(x) == NodeKind::Element {
            break;
        }
        c = doc.next_sibling(x);
    }
    Ok(wrap_opt(vm, c))
}

fn previous_element_sibling(vm: &mut Vm, this: Value, _: &[Value]) -> R<Value> {
    let n = this_node(vm, this)?;
    let doc = &page(vm).doc;
    let mut c = doc.prev_sibling(n);
    while let Some(x) = c {
        if doc.kind(x) == NodeKind::Element {
            break;
        }
        c = doc.prev_sibling(x);
    }
    Ok(wrap_opt(vm, c))
}

fn append(vm: &mut Vm, this: Value, args: &[Value]) -> R<Value> {
    custom::scope(vm, |vm| append_in(vm, this, args))
}

fn append_in(vm: &mut Vm, this: Value, args: &[Value]) -> R<Value> {
    let parent = this_node(vm, this)?;
    let node = nodes_into_node(vm, args)?;
    insert(vm, parent, node, None, "append")?;
    Ok(Value::UNDEFINED)
}

fn prepend(vm: &mut Vm, this: Value, args: &[Value]) -> R<Value> {
    custom::scope(vm, |vm| prepend_in(vm, this, args))
}

fn prepend_in(vm: &mut Vm, this: Value, args: &[Value]) -> R<Value> {
    let parent = this_node(vm, this)?;
    let node = nodes_into_node(vm, args)?;
    let first = page(vm).doc.first_child(parent);
    insert(vm, parent, node, first, "prepend")?;
    Ok(Value::UNDEFINED)
}

fn replace_children(vm: &mut Vm, this: Value, args: &[Value]) -> R<Value> {
    custom::scope(vm, |vm| replace_children_in(vm, this, args))
}

fn replace_children_in(vm: &mut Vm, this: Value, args: &[Value]) -> R<Value> {
    let parent = this_node(vm, this)?;
    let node = nodes_into_node(vm, args)?;
    if let Err(e) = page(vm).doc.can_insert(parent, node, None) {
        return Err(hierarchy_error(vm, e, "replaceChildren"));
    }
    // 入れるノードが今の子でも、いったん全部外してから入れる
    remove(vm, node);
    let kids: Vec<NodeId> = page(vm).doc.children(parent).collect();
    let added = children_of(vm, node);
    quietly(vm, |vm| {
        for &k in kids.iter() {
            remove(vm, k);
        }
        insert(vm, parent, node, None, "replaceChildren")
    })?;
    mutation::child_list(vm, parent, &added, &kids, None, None);
    Ok(Value::UNDEFINED)
}

/// 引数に入っていない、後ろ（前）の最初の兄弟
fn viable_sibling(vm: &Vm, n: NodeId, args: &[Value], forward: bool) -> Option<NodeId> {
    let doc = &page(vm).doc;
    let mut s = if forward { doc.next_sibling(n) } else { doc.prev_sibling(n) };
    while let Some(x) = s {
        if !args.iter().any(|&a| node_of(vm, a) == Some(x)) {
            return Some(x);
        }
        s = if forward { doc.next_sibling(x) } else { doc.prev_sibling(x) };
    }
    None
}

fn before(vm: &mut Vm, this: Value, args: &[Value]) -> R<Value> {
    custom::scope(vm, |vm| before_in(vm, this, args))
}

fn before_in(vm: &mut Vm, this: Value, args: &[Value]) -> R<Value> {
    let n = this_node(vm, this)?;
    let Some(parent) = page(vm).doc.parent(n) else { return Ok(Value::UNDEFINED) };
    let prev = viable_sibling(vm, n, args, false);
    let node = nodes_into_node(vm, args)?;
    let doc = &page(vm).doc;
    let at = match prev {
        Some(p) => doc.next_sibling(p),
        None => doc.first_child(parent),
    };
    insert(vm, parent, node, at, "before")?;
    Ok(Value::UNDEFINED)
}

fn after(vm: &mut Vm, this: Value, args: &[Value]) -> R<Value> {
    custom::scope(vm, |vm| after_in(vm, this, args))
}

fn after_in(vm: &mut Vm, this: Value, args: &[Value]) -> R<Value> {
    let n = this_node(vm, this)?;
    let Some(parent) = page(vm).doc.parent(n) else { return Ok(Value::UNDEFINED) };
    let next = viable_sibling(vm, n, args, true);
    let node = nodes_into_node(vm, args)?;
    insert(vm, parent, node, next, "after")?;
    Ok(Value::UNDEFINED)
}

fn replace_with(vm: &mut Vm, this: Value, args: &[Value]) -> R<Value> {
    custom::scope(vm, |vm| replace_with_in(vm, this, args))
}

fn replace_with_in(vm: &mut Vm, this: Value, args: &[Value]) -> R<Value> {
    let n = this_node(vm, this)?;
    let Some(parent) = page(vm).doc.parent(n) else { return Ok(Value::UNDEFINED) };
    let next = viable_sibling(vm, n, args, true);
    let node = nodes_into_node(vm, args)?;
    if page(vm).doc.parent(n) != Some(parent) || node == n {
        // 自分自身が引数に入っていた（もう外れている）: 元の位置に入れるだけ
        insert(vm, parent, node, next, "replaceWith")?;
        return Ok(Value::UNDEFINED);
    }
    if let Err(e) = page(vm).doc.can_insert(parent, node, Some(n)) {
        return Err(hierarchy_error(vm, e, "replaceWith"));
    }
    remove(vm, node);
    let prev = page(vm).doc.prev_sibling(n);
    let added = children_of(vm, node);
    quietly(vm, |vm| {
        remove(vm, n);
        insert(vm, parent, node, next, "replaceWith")
    })?;
    mutation::child_list(vm, parent, &added, &[n], prev, next);
    Ok(Value::UNDEFINED)
}

fn remove_js(vm: &mut Vm, this: Value, _: &[Value]) -> R<Value> {
    let n = this_node(vm, this)?;
    remove(vm, n);
    Ok(Value::UNDEFINED)
}

// ---- セレクタ ----

/// セレクタを解析して（覚えてあればそれを使って）f に渡す
fn with_selector<T>(vm: &mut Vm, text: &str, what: &str, f: impl FnOnce(&engine::Document, &SelectorList) -> T) -> R<T> {
    let p = page(vm);
    let i = match p.selectors.iter().position(|(t, _)| t == text) {
        Some(i) => i,
        None => {
            let Ok(sel) = engine::css::parse_selector(&mut p.doc, text) else {
                return Err(dom_error(vm, &format!("Failed to execute '{}': '{}' is not a valid selector.", what, text), "SyntaxError"));
            };
            if p.selectors.len() >= SELECTOR_CACHE {
                p.selectors.remove(0);
            }
            p.selectors.push((String::from(text), sel));
            p.selectors.len() - 1
        }
    };
    // よく使うものを後ろへ（前から捨てる）
    let last = p.selectors.len() - 1;
    p.selectors.swap(i, last);
    Ok(f(&p.doc, &p.selectors[last].1))
}

fn query_selector(vm: &mut Vm, this: Value, args: &[Value]) -> R<Value> {
    let root = this_node(vm, this)?;
    let text = str_arg(vm, args, 0)?;
    let n = with_selector(vm, &text, "querySelector", |doc, s| s.query_first(doc, root))?;
    Ok(wrap_opt(vm, n))
}

fn query_selector_all(vm: &mut Vm, this: Value, args: &[Value]) -> R<Value> {
    let root = this_node(vm, this)?;
    let text = str_arg(vm, args, 0)?;
    let items = with_selector(vm, &text, "querySelectorAll", |doc, s| {
        let mut out = Vec::new();
        s.query_all(doc, root, &mut out);
        out
    })?;
    Ok(lists::new_list(vm, root, Kind::Static, items, false))
}

fn matches(vm: &mut Vm, this: Value, args: &[Value]) -> R<Value> {
    let el = this_element(vm, this)?;
    let text = str_arg(vm, args, 0)?;
    let m = with_selector(vm, &text, "matches", |doc, s| s.matches(doc, el, Some(el)))?;
    Ok(Value::bool(m))
}

fn closest(vm: &mut Vm, this: Value, args: &[Value]) -> R<Value> {
    let el = this_element(vm, this)?;
    let text = str_arg(vm, args, 0)?;
    let n = with_selector(vm, &text, "closest", |doc, s| s.closest(doc, el))?;
    Ok(wrap_opt(vm, n))
}

fn get_elements_by_tag_name(vm: &mut Vm, this: Value, args: &[Value]) -> R<Value> {
    let root = this_node(vm, this)?;
    let name = str_arg(vm, args, 0)?;
    let lower = name.to_ascii_lowercase();
    Ok(lists::new_list(vm, root, Kind::ByTag(lower, name), Vec::new(), true))
}

fn get_elements_by_tag_name_ns(vm: &mut Vm, this: Value, args: &[Value]) -> R<Value> {
    let root = this_node(vm, this)?;
    let ns = arg(args, 0);
    let ns = if ns.is_nullish() { None } else { Some(vm.to_rust_string(ns)?).filter(|s| !s.is_empty()) };
    let local = str_arg(vm, args, 1)?;
    Ok(lists::new_list(vm, root, Kind::ByTagNs(ns, local), Vec::new(), true))
}

fn get_elements_by_class_name(vm: &mut Vm, this: Value, args: &[Value]) -> R<Value> {
    let root = this_node(vm, this)?;
    let names = str_arg(vm, args, 0)?;
    let want = names.split_ascii_whitespace().map(String::from).collect();
    Ok(lists::new_list(vm, root, Kind::ByClass(want), Vec::new(), true))
}

fn get_elements_by_name(vm: &mut Vm, this: Value, args: &[Value]) -> R<Value> {
    let root = this_node(vm, this)?;
    let name = str_arg(vm, args, 0)?;
    Ok(lists::new_list(vm, root, Kind::ByName(name), Vec::new(), false))
}

// ---- Element: 属性 ----

fn bad_name(name: &str) -> bool {
    name.is_empty() || name.bytes().any(|b| matches!(b, b' ' | b'\t' | b'\n' | b'\x0c' | b'\r' | b'/' | b'>' | b'=' | 0))
}

/// 属性名をアトムにする（HTML の要素なら小文字にする）
fn attr_atom(vm: &mut Vm, el: NodeId, name: &str) -> Atom {
    let html = is_html_doc(vm, page(vm).doc.owner(el));
    let p = page(vm);
    if html && p.doc.namespace(el) == Namespace::Html && name.bytes().any(|b| b.is_ascii_uppercase()) {
        p.doc.atom(&name.to_ascii_lowercase())
    } else {
        p.doc.atom(name)
    }
}

fn set_attribute(vm: &mut Vm, this: Value, args: &[Value]) -> R<Value> {
    let el = this_element(vm, this)?;
    let name = str_arg(vm, args, 0)?;
    let value = str_arg(vm, args, 1)?;
    if bad_name(&name) {
        return Err(dom_error(vm, &format!("Failed to execute 'setAttribute' on 'Element': '{}' is not a valid attribute name.", name), "InvalidCharacterError"));
    }
    let a = attr_atom(vm, el, &name);
    // 名前（接頭辞つき）が同じ名前空間つきの属性があれば、その値を変える
    if page(vm).doc.attr(el, a).is_none() && let Some((uri, local)) = ns_attr_by_name(vm, el, &name) {
        set_attr_ns(vm, el, uri.as_deref(), None, &local, &value);
        return Ok(Value::UNDEFINED);
    }
    set_attr(vm, el, a, &value);
    Ok(Value::UNDEFINED)
}

fn remove_attribute(vm: &mut Vm, this: Value, args: &[Value]) -> R<Value> {
    let el = this_element(vm, this)?;
    let name = str_arg(vm, args, 0)?;
    let a = attr_atom(vm, el, &name);
    if page(vm).doc.attr(el, a).is_none() && let Some((uri, local)) = ns_attr_by_name(vm, el, &name) {
        remove_attr_ns(vm, el, uri.as_deref(), &local);
        return Ok(Value::UNDEFINED);
    }
    remove_attr(vm, el, a);
    Ok(Value::UNDEFINED)
}

/// 名前空間つきの属性で、名前（接頭辞つき）が name のもの。(URI, 局所名)
pub(crate) fn ns_attr_by_name(vm: &Vm, el: NodeId, name: &str) -> Option<(Option<String>, String)> {
    let doc = &page(vm).doc;
    doc.attrs(el)
        .iter()
        .filter(|a| a.ns != engine::AttrNamespace::None)
        .find(|a| doc.attr_qualified(a) == name)
        .map(|a| {
            let (u, _, l) = doc.attr_parts(a);
            (u.map(String::from), String::from(l))
        })
}

fn toggle_attribute(vm: &mut Vm, this: Value, args: &[Value]) -> R<Value> {
    let el = this_element(vm, this)?;
    let name = str_arg(vm, args, 0)?;
    if bad_name(&name) {
        return Err(dom_error(vm, &format!("Failed to execute 'toggleAttribute' on 'Element': '{}' is not a valid attribute name.", name), "InvalidCharacterError"));
    }
    let force = if args.len() > 1 && args[1] != Value::UNDEFINED { Some(vm.to_boolean(args[1])) } else { None };
    let a = attr_atom(vm, el, &name);
    let has = page(vm).doc.attr(el, a).is_some();
    let want = force.unwrap_or(!has);
    if want && !has {
        set_attr(vm, el, a, "");
    } else if !want && has {
        remove_attr(vm, el, a);
    }
    Ok(Value::bool(want))
}

fn get_attribute_names(vm: &mut Vm, this: Value, _: &[Value]) -> R<Value> {
    let el = this_element(vm, this)?;
    let names: Vec<String> = {
        let doc = &page(vm).doc;
        doc.attrs(el).iter().map(|a| doc.attr_qualified(a)).collect()
    };
    let arr = vm.new_array(0);
    for n in names {
        let s = js_str(vm, &n);
        vm.array_push(arr, s);
    }
    Ok(arr)
}

fn has_attributes(vm: &mut Vm, this: Value, _: &[Value]) -> R<Value> {
    let el = this_element(vm, this)?;
    Ok(Value::bool(!page(vm).doc.attrs(el).is_empty()))
}

fn ns_arg(vm: &mut Vm, args: &[Value], i: usize) -> R<Option<String>> {
    let v = arg(args, i);
    if v.is_nullish() {
        return Ok(None);
    }
    let s = vm.to_rust_string(v)?;
    Ok(Some(s).filter(|s| !s.is_empty()))
}

/// 名前空間つきの属性を設定する（なければ足す。あれば値だけ変える）
pub fn set_attr_ns(vm: &mut Vm, el: NodeId, uri: Option<&str>, prefix: Option<&str>, local: &str, value: &str) {
    if uri.is_none() {
        let a = page(vm).doc.atom(local);
        return set_attr(vm, el, a, value);
    }
    let watch = mutation::active(vm);
    let ce = custom::watches_attrs(vm, el);
    let p = page(vm);
    let old = p.doc.find_attr_ns(el, uri, local).map(|i| String::from(p.doc.attr_value(&p.doc.attrs(el)[i])));
    if old.as_deref() != Some(value) || ce {
        p.doc.set_attr_ns(el, uri, prefix, local, value);
        p.dom_version = p.dom_version.wrapping_add(1);
        if watch {
            mutation::attribute(vm, el, local, old.as_deref());
        }
        if ce {
            let implicit = custom::begin(vm);
            custom::attr_changed(vm, el, local, uri, old.as_deref(), Some(value));
            if implicit {
                custom::end(vm);
            }
        }
    }
}

pub fn remove_attr_ns(vm: &mut Vm, el: NodeId, uri: Option<&str>, local: &str) {
    if uri.is_none() {
        if let Some(a) = page(vm).doc.atoms().get(local) {
            remove_attr(vm, el, a);
        }
        return;
    }
    let watch = mutation::active(vm);
    let p = page(vm);
    let found = p.doc.find_attr_ns(el, uri, local).map(|i| &p.doc.attrs(el)[i]);
    let old = found.map(|a| String::from(p.doc.attr_value(a)));
    let name = found.map(|a| p.doc.attr_qualified(a));
    let ce = custom::watches_attrs(vm, el);
    let p = page(vm);
    if p.doc.remove_attr_ns(el, uri, local) {
        p.dom_version = p.dom_version.wrapping_add(1);
        if crate::attrs::has_nodes(vm, el) && let (Some(name), Some(old)) = (&name, &old) {
            crate::attrs::removed(vm, el, name, uri, local, old);
        }
        if watch {
            mutation::attribute(vm, el, local, old.as_deref());
        }
        if ce {
            let implicit = custom::begin(vm);
            custom::attr_changed(vm, el, local, uri, old.as_deref(), None);
            if implicit {
                custom::end(vm);
            }
        }
    }
}

fn get_attribute_ns(vm: &mut Vm, this: Value, args: &[Value]) -> R<Value> {
    let el = this_element(vm, this)?;
    let ns = ns_arg(vm, args, 0)?;
    let local = str_arg(vm, args, 1)?;
    let doc = &page(vm).doc;
    let v = doc.find_attr_ns(el, ns.as_deref(), &local).map(|i| String::from(doc.attr_value(&doc.attrs(el)[i])));
    Ok(js_str_opt(vm, v.as_deref()))
}

fn has_attribute_ns(vm: &mut Vm, this: Value, args: &[Value]) -> R<Value> {
    let el = this_element(vm, this)?;
    let ns = ns_arg(vm, args, 0)?;
    let local = str_arg(vm, args, 1)?;
    Ok(Value::bool(page(vm).doc.find_attr_ns(el, ns.as_deref(), &local).is_some()))
}

fn set_attribute_ns(vm: &mut Vm, this: Value, args: &[Value]) -> R<Value> {
    let el = this_element(vm, this)?;
    let ns = ns_arg(vm, args, 0)?;
    let q = str_arg(vm, args, 1)?;
    let value = str_arg(vm, args, 2)?;
    let (ns, prefix, local) = validate_and_extract(vm, ns.as_deref(), &q, "setAttributeNS")?;
    set_attr_ns(vm, el, ns, prefix, local, &value);
    Ok(Value::UNDEFINED)
}

fn remove_attribute_ns(vm: &mut Vm, this: Value, args: &[Value]) -> R<Value> {
    let el = this_element(vm, this)?;
    let ns = ns_arg(vm, args, 0)?;
    let local = str_arg(vm, args, 1)?;
    remove_attr_ns(vm, el, ns.as_deref(), &local);
    Ok(Value::UNDEFINED)
}

fn set_id(vm: &mut Vm, this: Value, args: &[Value]) -> R<Value> {
    let el = this_element(vm, this)?;
    let v = str_arg(vm, args, 0)?;
    set_attr(vm, el, names::ID, &v);
    Ok(Value::UNDEFINED)
}

fn set_class_name(vm: &mut Vm, this: Value, args: &[Value]) -> R<Value> {
    let el = this_element(vm, this)?;
    let v = str_arg(vm, args, 0)?;
    set_attr(vm, el, names::CLASS, &v);
    Ok(Value::UNDEFINED)
}

fn class_list(vm: &mut Vm, this: Value, _: &[Value]) -> R<Value> {
    let el = this_element(vm, this)?;
    Ok(lists::class_list(vm, el))
}

/// `el.classList = "a b"` は value への代入
fn set_class_list(vm: &mut Vm, this: Value, args: &[Value]) -> R<Value> {
    set_class_name(vm, this, args)
}

fn namespace_uri(vm: &mut Vm, this: Value, _: &[Value]) -> R<Value> {
    let el = this_element(vm, this)?;
    let s = page(vm).doc.namespace_uri(el).map(String::from);
    Ok(crate::binding::js_str_opt(vm, s.as_deref()))
}

// ---- Element: HTML ----

/// innerHTML の読み書きの相手（template なら中身）
fn html_target(vm: &Vm, n: NodeId) -> NodeId {
    page(vm).doc.template_content(n).unwrap_or(n)
}

fn inner_html(vm: &mut Vm, this: Value, _: &[Value]) -> R<Value> {
    let n = this_node(vm, this)?;
    let t = html_target(vm, n);
    let s = page(vm).doc.serialize(t, false);
    Ok(js_str(vm, &s))
}

/// null は ""（[LegacyNullToEmptyString]）
fn html_arg(vm: &mut Vm, args: &[Value]) -> R<String> {
    let v = arg(args, 0);
    if v == Value::NULL { Ok(String::new()) } else { vm.to_rust_string(v) }
}

fn set_inner_html(vm: &mut Vm, this: Value, args: &[Value]) -> R<Value> {
    custom::scope(vm, |vm| set_inner_html_in(vm, this, args))
}

fn set_inner_html_in(vm: &mut Vm, this: Value, args: &[Value]) -> R<Value> {
    let n = this_node(vm, this)?;
    let html = html_arg(vm, args)?;
    let t = html_target(vm, n);
    // フラグメントの解析には要素の文脈が要る。ShadowRoot なら host、ほかのフラグメントなら body として解析する
    let context = if is_el(vm, n) { n } else { page(vm).doc.shadow_host(n).unwrap_or_else(|| context_body(vm)) };
    let frag = page(vm).doc.parse_fragment(context, &html);
    created(vm, frag);
    let live = !in_template(&page(vm).doc, t);
    custom::fragment_registry(vm, n, frag, live);
    let kids: Vec<NodeId> = page(vm).doc.children(t).collect();
    let added = children_of(vm, frag);
    quietly(vm, |vm| {
        remove_children(vm, t);
        insert(vm, t, frag, None, "innerHTML")
    })?;
    mutation::child_list(vm, t, &added, &kids, None, None);
    Ok(Value::UNDEFINED)
}

fn context_body(vm: &Vm) -> NodeId {
    let doc = &page(vm).doc;
    let root = doc.root();
    doc.descendants(root).find(|&d| doc.is_html(d, names::BODY)).unwrap_or(root)
}

fn outer_html(vm: &mut Vm, this: Value, _: &[Value]) -> R<Value> {
    let n = this_element(vm, this)?;
    let s = page(vm).doc.serialize(n, true);
    Ok(js_str(vm, &s))
}

fn set_outer_html(vm: &mut Vm, this: Value, args: &[Value]) -> R<Value> {
    custom::scope(vm, |vm| set_outer_html_in(vm, this, args))
}

fn set_outer_html_in(vm: &mut Vm, this: Value, args: &[Value]) -> R<Value> {
    let n = this_element(vm, this)?;
    let html = html_arg(vm, args)?;
    let p = page(vm);
    let Some(parent) = p.doc.parent(n) else { return Ok(Value::UNDEFINED) };
    if p.doc.kind(parent) == NodeKind::Document {
        return Err(dom_error(vm, "Failed to set the 'outerHTML' property on 'Element': This element's parent is of type '#document', which is not an element node.", "NoModificationAllowedError"));
    }
    let context = if is_el(vm, parent) { parent } else { context_body(vm) };
    let frag = p.doc.parse_fragment(context, &html);
    created(vm, frag);
    let live = !in_template(&page(vm).doc, context);
    custom::fragment_registry(vm, context, frag, live);
    let (prev, next) = (p.doc.prev_sibling(n), p.doc.next_sibling(n));
    let added = children_of(vm, frag);
    quietly(vm, |vm| {
        remove(vm, n);
        insert(vm, parent, frag, next, "outerHTML")
    })?;
    mutation::child_list(vm, parent, &added, &[n], prev, next);
    Ok(Value::UNDEFINED)
}

/// insertAdjacent* の位置 → (親, 直後のノード)。親がないときは None
fn adjacent(vm: &mut Vm, el: NodeId, pos: &str, what: &str) -> R<Option<(NodeId, Option<NodeId>)>> {
    let doc = &page(vm).doc;
    let r = if pos.eq_ignore_ascii_case("beforebegin") {
        doc.parent(el).map(|p| (p, Some(el)))
    } else if pos.eq_ignore_ascii_case("afterbegin") {
        Some((el, doc.first_child(el)))
    } else if pos.eq_ignore_ascii_case("beforeend") {
        Some((el, None))
    } else if pos.eq_ignore_ascii_case("afterend") {
        doc.parent(el).map(|p| (p, doc.next_sibling(el)))
    } else {
        return Err(dom_error(vm, &format!("Failed to execute '{}' on 'Element': The value provided ('{}') is not one of 'beforeBegin', 'afterBegin', 'beforeEnd', or 'afterEnd'.", what, pos), "SyntaxError"));
    };
    Ok(r)
}

fn insert_adjacent_html(vm: &mut Vm, this: Value, args: &[Value]) -> R<Value> {
    custom::scope(vm, |vm| insert_adjacent_html_in(vm, this, args))
}

fn insert_adjacent_html_in(vm: &mut Vm, this: Value, args: &[Value]) -> R<Value> {
    let el = this_element(vm, this)?;
    let pos = str_arg(vm, args, 0)?;
    let html = str_arg(vm, args, 1)?;
    let Some((parent, at)) = adjacent(vm, el, &pos, "insertAdjacentHTML")? else {
        return Err(dom_error(vm, "Failed to execute 'insertAdjacentHTML' on 'Element': The element has no parent.", "NoModificationAllowedError"));
    };
    let context = if is_el(vm, parent) { parent } else { context_body(vm) };
    let frag = page(vm).doc.parse_fragment(context, &html);
    created(vm, frag);
    let live = !in_template(&page(vm).doc, context);
    custom::fragment_registry(vm, context, frag, live);
    insert(vm, parent, frag, at, "insertAdjacentHTML")?;
    Ok(Value::UNDEFINED)
}

fn insert_adjacent_element(vm: &mut Vm, this: Value, args: &[Value]) -> R<Value> {
    let el = this_element(vm, this)?;
    let pos = str_arg(vm, args, 0)?;
    let node = node_arg(vm, args, 1, "insertAdjacentElement")?;
    let Some((parent, at)) = adjacent(vm, el, &pos, "insertAdjacentElement")? else { return Ok(Value::NULL) };
    insert(vm, parent, node, at, "insertAdjacentElement")?;
    Ok(args[1])
}

fn insert_adjacent_text(vm: &mut Vm, this: Value, args: &[Value]) -> R<Value> {
    let el = this_element(vm, this)?;
    let pos = str_arg(vm, args, 0)?;
    let text = str_arg(vm, args, 1)?;
    let Some((parent, at)) = adjacent(vm, el, &pos, "insertAdjacentText")? else { return Ok(Value::UNDEFINED) };
    let t = page(vm).doc.create_text(&text);
    created(vm, t);
    insert(vm, parent, t, at, "insertAdjacentText")?;
    Ok(Value::UNDEFINED)
}

fn template_content(vm: &mut Vm, this: Value, _: &[Value]) -> R<Value> {
    let n = this_element(vm, this)?;
    let c = page(vm).doc.template_content(n);
    if let Some(c) = c {
        // 中身は、template の文書の inert な文書のもの
        let doc = &mut page(vm).doc;
        let owner = doc.owner(n);
        let (inert, new) = doc.inert_doc(owner);
        if doc.owner(c) == doc.root() {
            doc.adopt(c, inert);
        }
        if new {
            created(vm, inert);
        }
    }
    Ok(wrap_opt(vm, c))
}

// ---- Document ----

/// createElement の局所名（DOM Standard の valid element local name）
fn valid_name(name: &str) -> bool {
    let mut b = name.bytes();
    match b.next() {
        Some(c) if c.is_ascii_alphabetic() || c == b'_' || c == b':' || c >= 0x80 => {}
        _ => return false,
    }
    b.all(|c| !matches!(c, b' ' | b'\t' | b'\n' | b'\x0c' | b'\r' | b'/' | b'>' | 0))
}

/// XML の NameStartChar
fn name_start(c: char) -> bool {
    matches!(c, ':' | 'A'..='Z' | '_' | 'a'..='z' | '\u{C0}'..='\u{D6}' | '\u{D8}'..='\u{F6}' | '\u{F8}'..='\u{2FF}' | '\u{370}'..='\u{37D}' | '\u{37F}'..='\u{1FFF}' | '\u{200C}'..='\u{200D}' | '\u{2070}'..='\u{218F}' | '\u{2C00}'..='\u{2FEF}' | '\u{3001}'..='\u{D7FF}' | '\u{F900}'..='\u{FDCF}' | '\u{FDF0}'..='\u{FFFD}' | '\u{10000}'..='\u{EFFFF}')
}

/// XML の Name（DOM Standard の「valid」な名前の判定）
pub(crate) fn is_xml_name(s: &str) -> bool {
    let mut c = s.chars();
    c.next().is_some_and(name_start) && c.all(|c| name_start(c) || matches!(c, '-' | '.' | '0'..='9' | '\u{B7}' | '\u{300}'..='\u{36F}' | '\u{203F}'..='\u{2040}'))
}

fn create_processing_instruction(vm: &mut Vm, this: Value, args: &[Value]) -> R<Value> {
    let d = this_doc(vm, this)?;
    let target = str_arg(vm, args, 0)?;
    let data = str_arg(vm, args, 1)?;
    if !is_xml_name(&target) {
        return Err(dom_error(vm, &format!("Failed to execute 'createProcessingInstruction' on 'Document': The target provided ('{}') is not a valid name.", target), "InvalidCharacterError"));
    }
    if data.contains("?>") {
        return Err(dom_error(vm, "Failed to execute 'createProcessingInstruction' on 'Document': The data provided ('?>') contains '?>'", "InvalidCharacterError"));
    }
    let n = page(vm).doc.create_pi(&target, &data);
    created(vm, n);
    owned(vm, n, d);
    Ok(wrap(vm, n))
}

fn create_element(vm: &mut Vm, this: Value, args: &[Value]) -> R<Value> {
    let d = this_doc(vm, this)?;
    let name = str_arg(vm, args, 0)?;
    if !valid_name(&name) {
        return Err(dom_error(vm, &format!("Failed to execute 'createElement' on 'Document': The tag name provided ('{}') is not a valid name.", name), "InvalidCharacterError"));
    }
    let html = is_html_doc(vm, d);
    let p = page(vm);
    let main = d == p.doc.root();
    let lower;
    let local = if html { lower = name.to_ascii_lowercase(); lower.as_str() } else { name.as_str() };
    let a = p.doc.atom(local);
    // カスタム要素の定義があれば、そのコンストラクタで作る（閲覧コンテキストのある文書だけ）
    let opts = arg(args, 1);
    let (is, reg) = if vm.heap_is_object(opts) {
        let k = vm.key_from_str("is");
        let v = vm.get(opts, k, opts)?;
        let is = if v == Value::UNDEFINED { None } else { Some(vm.to_rust_string(v)?) };
        (is, custom::registry_option(vm, opts)?)
    } else {
        (None, None)
    };
    let reg = reg.unwrap_or_else(|| custom::doc_registry(vm, d));
    let mut reg_set = reg;
    if main && html {
        match custom::create(vm, a, is.as_deref(), reg) {
            Ok(v) => return Ok(v),
            Err(r) => reg_set = r,
        }
    }
    let p = page(vm);
    // 名前空間: HTML 文書と XHTML 文書は HTML、それ以外の XML 文書は null
    let xhtml = html || p.doc.doc_info(d).is_some_and(|i| i.content_type == "application/xhtml+xml");
    let n = if xhtml { p.doc.create_element(Namespace::Html, a) } else { p.doc.create_element_ns(None, None, a) };
    created(vm, n);
    owned(vm, n, d);
    custom::set_registry(vm, n, reg_set);
    if let Some(i) = &is {
        custom::set_is(vm, n, i);
    }
    if xhtml && a == names::SCRIPT {
        crate::script::created(vm, n);
    }
    Ok(wrap(vm, n))
}

const XML_NS: &str = "http://www.w3.org/XML/1998/namespace";
const XMLNS_NS: &str = "http://www.w3.org/2000/xmlns/";

/// DOM Standard の validate and extract。(名前空間, 接頭辞, 局所名)
pub(crate) fn validate_and_extract<'a>(vm: &mut Vm, ns: Option<&'a str>, q: &'a str, what: &str) -> R<(Option<&'a str>, Option<&'a str>, &'a str)> {
    let ns = ns.filter(|s| !s.is_empty());
    let bad = |vm: &mut Vm, m: &str, t: &str| dom_error(vm, &format!("Failed to execute '{}' on 'Document': {}", what, m), t);
    // 最初の : で接頭辞と局所名に分ける。局所名は valid な名前、接頭辞は空でなく禁止文字を含まないこと
    let (prefix, local) = match q.split_once(':') {
        Some((p, l)) => (Some(p), l),
        None => (None, q),
    };
    let bad_char = |c: char| matches!(c, ' ' | '\t' | '\n' | '\x0c' | '\r' | '/' | '>' | '\0');
    if !valid_name(local) || prefix.is_some_and(|p| p.is_empty() || p.contains(bad_char)) {
        return Err(bad(vm, &format!("The qualified name provided ('{}') contains the invalid name-start character.", q), "InvalidCharacterError"));
    }
    if prefix.is_some() && ns.is_none() {
        return Err(bad(vm, "The namespace URI provided is null, but the qualified name has a prefix.", "NamespaceError"));
    }
    if prefix == Some("xml") && ns != Some(XML_NS) {
        return Err(bad(vm, "The prefix 'xml' is reserved for the XML namespace.", "NamespaceError"));
    }
    if (q == "xmlns" || prefix == Some("xmlns")) && ns != Some(XMLNS_NS) {
        return Err(bad(vm, "The 'xmlns' name is reserved for the XMLNS namespace.", "NamespaceError"));
    }
    if ns == Some(XMLNS_NS) && q != "xmlns" && prefix != Some("xmlns") {
        return Err(bad(vm, "The XMLNS namespace requires the 'xmlns' name or prefix.", "NamespaceError"));
    }
    Ok((ns, prefix, local))
}

fn create_element_ns(vm: &mut Vm, this: Value, args: &[Value]) -> R<Value> {
    let d = this_doc(vm, this)?;
    let ns = arg(args, 0);
    let ns = if ns.is_nullish() { None } else { Some(vm.to_rust_string(ns)?) };
    let q = str_arg(vm, args, 1)?;
    let (ns, prefix, local) = validate_and_extract(vm, ns.as_deref(), &q, "createElementNS")?;
    let opts = arg(args, 2);
    let (is, reg) = if vm.heap_is_object(opts) {
        let k = vm.key_from_str("is");
        let v = vm.get(opts, k, opts)?;
        let is = if v == Value::UNDEFINED { None } else { Some(vm.to_rust_string(v)?) };
        (is, custom::registry_option(vm, opts)?)
    } else {
        (None, None)
    };
    let reg = reg.unwrap_or_else(|| custom::doc_registry(vm, d));
    let (ns, prefix, local) = (ns.map(String::from), prefix.map(String::from), String::from(local));
    let p = page(vm);
    let a = p.doc.atom(&local);
    let mut reg_set = reg;
    if p.doc.root() == d && ns.as_deref() == Some("http://www.w3.org/1999/xhtml") {
        match custom::create(vm, a, is.as_deref(), reg) {
            Ok(v) => {
                if let (Some(pf), Some(n)) = (prefix.as_deref(), crate::binding::node_of(vm, v)) {
                    let doc = &mut page(vm).doc;
                    if !pf.is_empty() && doc.namespace(n) == Namespace::Html {
                        doc.set_known_prefix(n, pf);
                    }
                }
                return Ok(v);
            }
            Err(r) => reg_set = r,
        }
    }
    let p = page(vm);
    let n = p.doc.create_element_ns(ns.as_deref(), prefix.as_deref(), a);
    created(vm, n);
    owned(vm, n, d);
    if a == names::SCRIPT && page(vm).doc.namespace(n) == Namespace::Svg {
        crate::script::created(vm, n);
    }
    custom::set_registry(vm, n, reg_set);
    if let Some(i) = &is {
        custom::set_is(vm, n, i);
    }
    Ok(wrap(vm, n))
}

fn create_text_node(vm: &mut Vm, this: Value, args: &[Value]) -> R<Value> {
    let d = this_doc(vm, this)?;
    let s = str_arg(vm, args, 0)?;
    let n = page(vm).doc.create_text(&s);
    created(vm, n);
    owned(vm, n, d);
    Ok(wrap(vm, n))
}

fn create_cdata_section(vm: &mut Vm, this: Value, args: &[Value]) -> R<Value> {
    let d = this_doc(vm, this)?;
    let s = str_arg(vm, args, 0)?;
    if is_html_doc(vm, d) {
        return Err(dom_error(vm, "Failed to execute 'createCDATASection' on 'Document': This operation is not supported for HTML documents.", "NotSupportedError"));
    }
    if s.contains("]]>") {
        return Err(dom_error(vm, "Failed to execute 'createCDATASection' on 'Document': String contains the CDATA closing token ']]>'.", "InvalidCharacterError"));
    }
    let n = page(vm).doc.create_cdata(&s);
    created(vm, n);
    owned(vm, n, d);
    Ok(wrap(vm, n))
}

fn create_comment(vm: &mut Vm, this: Value, args: &[Value]) -> R<Value> {
    let d = this_doc(vm, this)?;
    let s = str_arg(vm, args, 0)?;
    let n = page(vm).doc.create_comment(&s);
    created(vm, n);
    owned(vm, n, d);
    Ok(wrap(vm, n))
}

fn create_document_fragment(vm: &mut Vm, this: Value, _: &[Value]) -> R<Value> {
    let d = this_doc(vm, this)?;
    let n = page(vm).doc.create_fragment();
    created(vm, n);
    owned(vm, n, d);
    Ok(wrap(vm, n))
}

fn import_node(vm: &mut Vm, this: Value, args: &[Value]) -> R<Value> {
    let d = this_doc(vm, this)?;
    let n = node_arg(vm, args, 0, "importNode")?;
    if page(vm).doc.kind(n) == NodeKind::Document {
        return Err(dom_error(vm, "Failed to execute 'importNode' on 'Document': The node provided is a document, which may not be imported.", "NotSupportedError"));
    }
    let o = arg(args, 1);
    // 2 つめは deep（boolean）か、{ selfOnly, customElementRegistry }
    let mut explicit = None;
    let deep = if vm.heap_is_object(o) {
        let k = vm.key_from_str("selfOnly");
        let v = vm.get(o, k, o)?;
        explicit = custom::registry_option(vm, o)?;
        !vm.to_boolean(v)
    } else {
        vm.to_boolean(o)
    };
    let c = custom::scope(vm, |vm| clone_node_in(vm, n, deep, false))?;
    // 写しを d のものにする（clone_node_in は元の文書のものにしている）
    let doc = &mut page(vm).doc;
    if doc.owner(c) != d {
        doc.adopt(c, d);
    }
    custom::scope(vm, |vm| {
        custom::imported(vm, n, c, d, explicit);
        if d == page(vm).doc.root() {
            custom::cloned(vm, n, c);
        }
    });
    Ok(wrap(vm, c))
}

fn adopt_node(vm: &mut Vm, this: Value, args: &[Value]) -> R<Value> {
    let d = this_doc(vm, this)?;
    let n = node_arg(vm, args, 0, "adoptNode")?;
    let doc = &page(vm).doc;
    if doc.kind(n) == NodeKind::Document {
        return Err(dom_error(vm, "Failed to execute 'adoptNode' on 'Document': The node provided is a document, which may not be adopted.", "NotSupportedError"));
    }
    if doc.shadow_host(n).is_some() {
        return Err(dom_error(vm, "Failed to execute 'adoptNode' on 'Document': The node provided is a shadow root, which may not be adopted.", "HierarchyRequestError"));
    }
    custom::scope(vm, |vm| {
        remove(vm, n);
        let doc = &mut page(vm).doc;
        let o = doc.owner(n);
        if o != d {
            doc.adopt(n, d);
            custom::adopted(vm, n, o, d);
            crate::img::cloned(vm, n);
        }
    });
    Ok(args[0])
}

fn set_title(vm: &mut Vm, this: Value, args: &[Value]) -> R<Value> {
    custom::scope(vm, |vm| set_title_in(vm, this, args))
}

fn set_title_in(vm: &mut Vm, this: Value, args: &[Value]) -> R<Value> {
    let d = this_node(vm, this)?;
    let s = str_arg(vm, args, 0)?;
    let p = page(vm);
    let t = p.doc.descendants(d).find(|&n| p.doc.is_html(n, names::TITLE));
    let t = match t {
        Some(t) => t,
        None => {
            let Some(head) = p.doc.descendants(d).find(|&n| p.doc.is_html(n, names::HEAD)) else { return Ok(Value::UNDEFINED) };
            let t = p.doc.create_element(Namespace::Html, names::TITLE);
            created(vm, t);
            insert(vm, head, t, None, "title")?;
            t
        }
    };
    let kids: Vec<NodeId> = p.doc.children(t).collect();
    p.doc.set_text_content(t, &s);
    p.orphans.extend(kids);
    p.dom_version = p.dom_version.wrapping_add(1);
    Ok(Value::UNDEFINED)
}

// ---- CharacterData ----

fn this_data(vm: &mut Vm, this: Value) -> R<NodeId> {
    let n = this_node(vm, this)?;
    if !is_data(vm, n) {
        return Err(vm.type_error("Illegal invocation"));
    }
    Ok(n)
}

fn units(vm: &Vm, n: NodeId) -> Vec<u16> {
    page(vm).doc.text(n).encode_utf16().collect()
}

fn data(vm: &mut Vm, this: Value, _: &[Value]) -> R<Value> {
    let n = this_data(vm, this)?;
    let s = String::from(page(vm).doc.text(n));
    Ok(js_str(vm, &s))
}

fn set_data_js(vm: &mut Vm, this: Value, args: &[Value]) -> R<Value> {
    let n = this_data(vm, this)?;
    let s = html_arg(vm, args)?;
    set_data(vm, n, &s);
    Ok(Value::UNDEFINED)
}

fn data_length(vm: &mut Vm, this: Value, _: &[Value]) -> R<Value> {
    let n = this_data(vm, this)?;
    let t = page(vm).doc.text(n);
    let len = if t.is_ascii() { t.len() } else { t.encode_utf16().count() };
    Ok(vm.number(len as f64))
}

fn append_data(vm: &mut Vm, this: Value, args: &[Value]) -> R<Value> {
    let n = this_data(vm, this)?;
    let add = str_arg(vm, args, 0)?;
    let mut s = String::from(page(vm).doc.text(n));
    let at = s.encode_utf16().count() as i32;
    s.push_str(&add);
    set_data_at(vm, n, &s, at, 0, add.encode_utf16().count() as i32);
    Ok(Value::UNDEFINED)
}

/// UTF-16 の offset から count 個を with に置き換える
fn replace_units(vm: &mut Vm, n: NodeId, offset: u32, count: u32, with: &str, what: &str) -> R<()> {
    let u = units(vm, n);
    let offset = offset as usize;
    if offset > u.len() {
        return Err(dom_error(vm, &format!("Failed to execute '{}' on 'CharacterData': The offset {} is larger than the node's length ({}).", what, offset, u.len()), "IndexSizeError"));
    }
    let end = offset + (count as usize).min(u.len() - offset);
    let mut out: Vec<u16> = Vec::with_capacity(u.len() + with.len());
    out.extend_from_slice(&u[..offset]);
    out.extend(with.encode_utf16());
    out.extend_from_slice(&u[end..]);
    let s = String::from_utf16_lossy(&out);
    set_data_at(vm, n, &s, offset as i32, (end - offset) as i32, with.encode_utf16().count() as i32);
    Ok(())
}

fn insert_data(vm: &mut Vm, this: Value, args: &[Value]) -> R<Value> {
    let n = this_data(vm, this)?;
    let off = vm.to_uint32(arg(args, 0))?;
    let s = str_arg(vm, args, 1)?;
    replace_units(vm, n, off, 0, &s, "insertData")?;
    Ok(Value::UNDEFINED)
}

fn delete_data(vm: &mut Vm, this: Value, args: &[Value]) -> R<Value> {
    let n = this_data(vm, this)?;
    let off = vm.to_uint32(arg(args, 0))?;
    let count = vm.to_uint32(arg(args, 1))?;
    replace_units(vm, n, off, count, "", "deleteData")?;
    Ok(Value::UNDEFINED)
}

fn replace_data(vm: &mut Vm, this: Value, args: &[Value]) -> R<Value> {
    let n = this_data(vm, this)?;
    let off = vm.to_uint32(arg(args, 0))?;
    let count = vm.to_uint32(arg(args, 1))?;
    let s = str_arg(vm, args, 2)?;
    replace_units(vm, n, off, count, &s, "replaceData")?;
    Ok(Value::UNDEFINED)
}

fn substring_data(vm: &mut Vm, this: Value, args: &[Value]) -> R<Value> {
    let n = this_data(vm, this)?;
    let off = vm.to_uint32(arg(args, 0))? as usize;
    let count = vm.to_uint32(arg(args, 1))? as usize;
    let u = units(vm, n);
    if off > u.len() {
        return Err(dom_error(vm, &format!("Failed to execute 'substringData' on 'CharacterData': The offset {} is larger than the node's length ({}).", off, u.len()), "IndexSizeError"));
    }
    let end = (off + count).min(u.len());
    Ok(vm.new_str16(&u[off..end]))
}

fn split_text(vm: &mut Vm, this: Value, args: &[Value]) -> R<Value> {
    let n = this_data(vm, this)?;
    let off = vm.to_uint32(arg(args, 0))? as usize;
    let u = units(vm, n);
    if off > u.len() {
        return Err(dom_error(vm, &format!("Failed to execute 'splitText' on 'Text': The offset {} is larger than the Text node's length.", off), "IndexSizeError"));
    }
    let tail = String::from_utf16_lossy(&u[off..]);
    let head = String::from_utf16_lossy(&u[..off]);
    let p = page(vm);
    let t = if p.doc.is_cdata(n) { p.doc.create_cdata(&tail) } else { p.doc.create_text(&tail) };
    created(vm, t);
    if let Some(parent) = p.doc.parent(n) {
        let next = p.doc.next_sibling(n);
        insert(vm, parent, t, next, "splitText")?;
        if mutation::ranges_live(vm) {
            mutation::range_event_nodes(vm, 3, n, off as i32, t);
        }
    }
    set_data_at(vm, n, &head, off as i32, (u.len() - off) as i32, 0);
    Ok(wrap(vm, t))
}

fn whole_text(vm: &mut Vm, this: Value, _: &[Value]) -> R<Value> {
    let n = this_data(vm, this)?;
    let doc = &page(vm).doc;
    let mut first = n;
    while let Some(p) = doc.prev_sibling(first).filter(|&p| doc.kind(p) == NodeKind::Text) {
        first = p;
    }
    let mut s = String::new();
    let mut c = Some(first);
    while let Some(x) = c.filter(|&x| doc.kind(x) == NodeKind::Text) {
        s.push_str(doc.text(x));
        c = doc.next_sibling(x);
    }
    Ok(js_str(vm, &s))
}

// ---- 登録 ----

/// ChildNode（before / after / replaceWith / remove）
fn child_node_mixin(vm: &mut Vm, o: Value) {
    method(vm, o, "before", 0, before);
    method(vm, o, "after", 0, after);
    method(vm, o, "replaceWith", 0, replace_with);
    method(vm, o, "remove", 0, remove_js);
}

/// ParentNode（children / append / querySelector など）
fn parent_node_mixin(vm: &mut Vm, o: Value) {
    accessor(vm, o, "children", Some(children), None);
    accessor(vm, o, "firstElementChild", Some(first_element_child), None);
    accessor(vm, o, "lastElementChild", Some(last_element_child), None);
    accessor(vm, o, "childElementCount", Some(child_element_count), None);
    method(vm, o, "append", 0, append);
    method(vm, o, "prepend", 0, prepend);
    method(vm, o, "replaceChildren", 0, replace_children);
    method(vm, o, "moveBefore", 2, move_before);
    method(vm, o, "querySelector", 1, query_selector);
    method(vm, o, "querySelectorAll", 1, query_selector_all);
}

pub(crate) fn init(vm: &mut Vm) {
    let node = proto(vm, iface::NODE);
    accessor(vm, node, "childNodes", Some(child_nodes), None);
    accessor(vm, node, "textContent", Some(crate::node::text_content), Some(set_text_content));
    accessor(vm, node, "nodeValue", Some(node_value), Some(set_node_value));
    method(vm, node, "appendChild", 1, append_child);
    method(vm, node, "insertBefore", 2, insert_before);
    method(vm, node, "removeChild", 1, remove_child);
    method(vm, node, "replaceChild", 2, replace_child);
    method(vm, node, "cloneNode", 0, clone_node_js);
    method(vm, node, "normalize", 0, normalize);
    method(vm, node, "isSameNode", 1, is_same_node);
    method(vm, node, "isEqualNode", 1, is_equal_node);
    method(vm, node, "compareDocumentPosition", 1, compare_document_position);
    method(vm, node, "getRootNode", 0, get_root_node);

    let el = proto(vm, iface::ELEMENT);
    child_node_mixin(vm, el);
    parent_node_mixin(vm, el);
    accessor(vm, el, "nextElementSibling", Some(next_element_sibling), None);
    accessor(vm, el, "previousElementSibling", Some(previous_element_sibling), None);
    accessor(vm, el, "id", Some(crate::node::id), Some(set_id));
    accessor(vm, el, "className", Some(crate::node::class_name), Some(set_class_name));
    accessor(vm, el, "classList", Some(class_list), Some(set_class_list));
    accessor(vm, el, "namespaceURI", Some(namespace_uri), None);
    accessor(vm, el, "innerHTML", Some(inner_html), Some(set_inner_html));
    accessor(vm, el, "outerHTML", Some(outer_html), Some(set_outer_html));
    method(vm, el, "setAttribute", 2, set_attribute);
    method(vm, el, "removeAttribute", 1, remove_attribute);
    method(vm, el, "toggleAttribute", 1, toggle_attribute);
    method(vm, el, "getAttributeNames", 0, get_attribute_names);
    method(vm, el, "hasAttributes", 0, has_attributes);
    method(vm, el, "getAttributeNS", 2, get_attribute_ns);
    method(vm, el, "hasAttributeNS", 2, has_attribute_ns);
    method(vm, el, "setAttributeNS", 3, set_attribute_ns);
    method(vm, el, "removeAttributeNS", 2, remove_attribute_ns);
    method(vm, el, "insertAdjacentHTML", 2, insert_adjacent_html);
    method(vm, el, "insertAdjacentElement", 2, insert_adjacent_element);
    method(vm, el, "insertAdjacentText", 2, insert_adjacent_text);
    method(vm, el, "matches", 1, matches);
    method(vm, el, "webkitMatchesSelector", 1, matches);
    method(vm, el, "closest", 1, closest);
    method(vm, el, "getElementsByTagName", 1, get_elements_by_tag_name);
    method(vm, el, "getElementsByTagNameNS", 2, get_elements_by_tag_name_ns);
    method(vm, el, "getElementsByClassName", 1, get_elements_by_class_name);

    let tpl = proto(vm, iface::HTML_TEMPLATE);
    accessor(vm, tpl, "content", Some(template_content), None);

    let doc = proto(vm, iface::DOCUMENT);
    parent_node_mixin(vm, doc);
    accessor(vm, doc, "title", Some(crate::node::title), Some(set_title));
    method(vm, doc, "createElement", 1, create_element);
    method(vm, doc, "createElementNS", 2, create_element_ns);
    method(vm, doc, "createTextNode", 1, create_text_node);
    method(vm, doc, "createComment", 1, create_comment);
    method(vm, doc, "createCDATASection", 1, create_cdata_section);
    method(vm, doc, "createProcessingInstruction", 2, create_processing_instruction);
    method(vm, doc, "createDocumentFragment", 0, create_document_fragment);
    method(vm, doc, "importNode", 1, import_node);
    method(vm, doc, "adoptNode", 1, adopt_node);
    method(vm, doc, "getElementsByTagName", 1, get_elements_by_tag_name);
    method(vm, doc, "getElementsByTagNameNS", 2, get_elements_by_tag_name_ns);
    method(vm, doc, "getElementsByClassName", 1, get_elements_by_class_name);
    method(vm, doc, "getElementsByName", 1, get_elements_by_name);

    let frag = proto(vm, iface::DOCUMENT_FRAGMENT);
    parent_node_mixin(vm, frag);
    method(vm, frag, "getElementById", 1, crate::node::get_element_by_id);
    accessor(vm, frag, "innerHTML", Some(inner_html), Some(set_inner_html));

    let cd = proto(vm, iface::CHARACTER_DATA);
    child_node_mixin(vm, cd);
    accessor(vm, cd, "data", Some(data), Some(set_data_js));
    accessor(vm, cd, "length", Some(data_length), None);
    accessor(vm, cd, "nextElementSibling", Some(next_element_sibling), None);
    accessor(vm, cd, "previousElementSibling", Some(previous_element_sibling), None);
    method(vm, cd, "appendData", 1, append_data);
    method(vm, cd, "insertData", 2, insert_data);
    method(vm, cd, "deleteData", 2, delete_data);
    method(vm, cd, "replaceData", 3, replace_data);
    method(vm, cd, "substringData", 2, substring_data);

    let text = proto(vm, iface::TEXT);
    accessor(vm, text, "wholeText", Some(whole_text), None);
    method(vm, text, "splitText", 1, split_text);

    let dt = proto(vm, iface::DOCUMENT_TYPE);
    child_node_mixin(vm, dt);
}
