//! <dialog> のトップレイヤー・フォーカス（dialog focusing steps）・Escape での閉じる操作
//!
//! 開く・閉じるの手順そのものは domjs/ext.js。ここはフォーカスと入力に関わる所を持つ

use alloc::vec::Vec;

use engine::{ElementState, NodeId, NodeKind, names};
use i3engine_js::builtins::arg;
use i3engine_js::{R, Value, Vm};

use crate::binding::{node_of, this_element};
use crate::page;

pub struct State {
    /// モーダルな dialog（トップレイヤー。後ろが上）
    modals: Vec<NodeId>,
    /// dialog → 開いたときにフォーカスのあった要素
    previous: Vec<(NodeId, NodeId)>,
    /// ユーザーの閉じる操作（JS の関数。ext.js が返す）
    pub(crate) close_request: Value,
    /// details の open が変わったときの JS の関数（toggle イベントを出す）
    pub(crate) details_toggled: Value,
    /// JS の手順（`Call` の順）
    pub(crate) calls: [Value; 6],
    /// autofocus を処理した（文書で 1 度だけ）
    autofocus_done: bool,
    /// autofocus を探したときの DOM の版
    autofocus_seen: u32,
    /// setPointerCapture 中
    pub(crate) captured: bool,
}

impl Default for State {
    fn default() -> State {
        State { modals: Vec::new(), previous: Vec::new(), close_request: Value::UNDEFINED, details_toggled: Value::UNDEFINED, calls: [Value::UNDEFINED; 6], autofocus_done: false, autofocus_seen: u32::MAX, captured: false }
    }
}

impl State {
    /// 解放された要素を忘れる（番号が次の要素に使われる前に呼ぶ）
    pub(crate) fn forget_dead(&mut self, doc: &engine::Document) {
        self.modals.retain(|&n| doc.is_alive(n));
        self.previous.retain(|&(d, p)| doc.is_alive(d) && doc.is_alive(p));
    }
}

fn inclusive_ancestor(vm: &Vm, a: NodeId, mut b: NodeId) -> bool {
    let doc = &page(vm).doc;
    loop {
        if a == b {
            return true;
        }
        match doc.parent(b).or_else(|| doc.shadow_host(b)) {
            Some(p) => b = p,
            None => return false,
        }
    }
}

/// inert（自分か祖先の inert 属性）か、モーダルな dialog の外にあって操作を受けないか
pub(crate) fn blocked(vm: &Vm, el: NodeId) -> bool {
    let doc = &page(vm).doc;
    let mut at = Some(el);
    while let Some(n) = at {
        if doc.kind(n) == NodeKind::Element && doc.attr(n, names::INERT).is_some() {
            return true;
        }
        at = doc.parent(n).or_else(|| doc.shadow_host(n));
    }
    match page(vm).dialog.modals.iter().rev().find(|&&d| doc.is_alive(d) && doc.is_connected(d)) {
        Some(&top) => !inclusive_ancestor(vm, top, el),
        None => false,
    }
}

/// 要素の下で、フォーカスできる最初の要素（autofocus があれば優先）。focus delegate の探し方
fn delegate_in(vm: &Vm, root: NodeId) -> Option<NodeId> {
    let p = page(vm);
    let all: Vec<NodeId> = p.doc.descendants(root).filter(|&n| p.doc.kind(n) == NodeKind::Element).collect();
    let area = |n: NodeId| -> Option<NodeId> {
        if crate::reflect::focusable(vm, n) {
            Some(n)
        } else if p.doc.shadow_root(n).is_some() {
            crate::shadow::focus_delegate(vm, n)
        } else {
            None
        }
    };
    all.iter().copied().filter(|&n| p.doc.attr(n, names::AUTOFOCUS).is_some()).find_map(area).or_else(|| all.iter().copied().find_map(area))
}

/// dialog focusing steps
fn focusing_steps(vm: &mut Vm, d: NodeId) {
    if blocked_by_inert(vm, d) {
        return;
    }
    let control = if page(vm).doc.attr(d, names::AUTOFOCUS).is_some() { Some(d) } else { delegate_in(vm, d) }.unwrap_or(d);
    // dialog 自身は Tab では止まらないが、focus の移し先にはなる
    if control == d || crate::reflect::focusable(vm, control) {
        crate::Page::set_focus(vm, Some(control));
    }
}

/// details の open が変わった: 同じ name の details を閉じ、toggle イベントの用意をする
pub(crate) fn details_open_changed(vm: &mut Vm, el: NodeId, was_open: bool, is_open: bool) {
    if was_open == is_open {
        return;
    }
    if is_open {
        let name = page(vm).doc.attr(el, names::NAME).filter(|n| !n.is_empty()).map(alloc::string::String::from);
        if let Some(name) = name {
            let doc = &page(vm).doc;
            let root = crate::shadow::root(doc, el);
            let others: Vec<NodeId> = doc
                .descendants(root)
                .filter(|&n| n != el && doc.is_html(n, names::DETAILS) && doc.attr(n, names::OPEN).is_some() && doc.attr(n, names::NAME) == Some(name.as_str()))
                .collect();
            for o in others {
                crate::dom::remove_attr(vm, o, names::OPEN);
            }
        }
    }
    let f = page(vm).dialog.details_toggled;
    if vm.heap_is_object(f) {
        let w = crate::binding::wrap(vm, el);
        vm.roots.push(w);
        let r = vm.call(f, Value::UNDEFINED, &[w, Value::bool(was_open)]);
        vm.roots.pop();
        if let Err(e) = r {
            crate::events::report_exception(vm, e);
        }
    }
}

/// 文書の autofocus: 最初の、フォーカスできる autofocus 要素にフォーカスを移す（1 度だけ）
pub(crate) fn flush_autofocus(vm: &mut Vm) {
    if crate::events::ready_state(vm) < 2 {
        return;
    }
    let p = page(vm);
    if p.dialog.autofocus_done || p.dialog.autofocus_seen == p.dom_version {
        return;
    }
    p.dialog.autofocus_seen = p.dom_version;
    if crate::Page::focused(vm).is_some() {
        return;
    }
    let doc = &page(vm).doc;
    let found = doc.descendants(doc.root()).filter(|&n| doc.kind(n) == NodeKind::Element && doc.attr(n, names::AUTOFOCUS).is_some()).find(|&n| crate::reflect::focusable(vm, n));
    if let Some(n) = found {
        page(vm).dialog.autofocus_done = true;
        crate::Page::set_focus(vm, Some(n));
    }
}

fn blocked_by_inert(vm: &Vm, el: NodeId) -> bool {
    let doc = &page(vm).doc;
    let mut at = Some(el);
    while let Some(n) = at {
        if doc.kind(n) == NodeKind::Element && doc.attr(n, names::INERT).is_some() {
            return true;
        }
        at = doc.parent(n).or_else(|| doc.shadow_host(n));
    }
    false
}

/// N.dialogOpened(dialog, modal): トップレイヤーに入れ、今のフォーカスを覚えて、フォーカスを移す
pub(crate) fn opened(vm: &mut Vm, _this: Value, args: &[Value]) -> R<Value> {
    let Some(d) = node_of(vm, arg(args, 0)) else { return Ok(Value::UNDEFINED) };
    let modal = vm.to_boolean(arg(args, 1));
    if !page(vm).doc.is_connected(d) {
        return Ok(Value::UNDEFINED);
    }
    let prev = crate::Page::focused(vm);
    let st = &mut page(vm).dialog;
    st.modals.retain(|&m| m != d);
    st.previous.retain(|&(x, _)| x != d);
    if modal {
        st.modals.push(d);
    }
    if let Some(p) = prev {
        st.previous.push((d, p));
    }
    if modal {
        layer(vm, d, ElementState::MODAL, true);
    }
    page(vm).dialog.autofocus_done = true;
    focusing_steps(vm, d);
    Ok(Value::UNDEFINED)
}

/// N.dialogClosed(dialog): トップレイヤーから外し、フォーカスを戻す
pub(crate) fn closed(vm: &mut Vm, _this: Value, args: &[Value]) -> R<Value> {
    let Some(d) = node_of(vm, arg(args, 0)) else { return Ok(Value::UNDEFINED) };
    let st = &mut page(vm).dialog;
    let was_modal = st.modals.contains(&d);
    st.modals.retain(|&m| m != d);
    let prev = st.previous.iter().position(|&(x, _)| x == d).map(|i| st.previous.remove(i).1);
    if was_modal {
        layer(vm, d, ElementState::MODAL, false);
    }
    if let Some(prev) = prev.filter(|&p| page(vm).doc.is_alive(p)) {
        let inside = crate::Page::focused(vm).is_some_and(|f| inclusive_ancestor(vm, d, f));
        if (inside || was_modal) && crate::reflect::focusable(vm, prev) {
            crate::Page::set_focus(vm, Some(prev));
        } else if inside {
            crate::Page::set_focus(vm, None);
        }
    } else if crate::Page::focused(vm).is_some_and(|f| inclusive_ancestor(vm, d, f)) {
        crate::Page::set_focus(vm, None);
    }
    Ok(Value::UNDEFINED)
}

/// JS の手順（domjs/popover.js）
#[derive(Clone, Copy)]
pub(crate) enum Call {
    /// ボタンの、フォームの後の動作（2 つ目はクリックされた要素）
    Activated,
    /// popover の外を押した（離したとき、2 つ目がある）
    Pointer,
    Close,
    Attr,
    Removed,
    /// method=dialog のフォームが送られた
    Submitted,
}

pub(crate) fn call(vm: &mut Vm, which: Call, el: NodeId, other: Option<NodeId>) {
    let f = page(vm).dialog.calls[which as usize];
    if !vm.heap_is_object(f) {
        return;
    }
    let w = crate::binding::wrap(vm, el);
    vm.roots.push(w);
    let o = crate::binding::wrap_opt(vm, other);
    vm.roots.push(o);
    let r = vm.call(f, Value::UNDEFINED, &[w, o]);
    vm.roots.truncate(vm.roots.len() - 2);
    if let Err(e) = r {
        crate::events::report_exception(vm, e);
    }
}

/// method=dialog のフォームが送られた: 一番近い祖先の dialog を閉じる
pub(crate) fn submitted(vm: &mut Vm, form: NodeId, submitter: Option<NodeId>) {
    let doc = &page(vm).doc;
    let mut at = doc.parent(form);
    while let Some(n) = at {
        if doc.is_html(n, names::DIALOG) {
            call(vm, Call::Submitted, n, submitter);
            return;
        }
        at = doc.parent(n);
    }
}

/// トップレイヤーの一番手前に入れる（on）か、外す
fn layer(vm: &mut Vm, el: NodeId, bit: ElementState, on: bool) {
    let doc = &mut page(vm).doc;
    let mut list = doc.top().to_vec();
    list.retain(|&t| t != el);
    if on {
        list.push(el);
    }
    doc.set_top_layer(&list);
    doc.set_state_bit(el, bit, on);
}

/// 木から外れた要素をトップレイヤーから外す（フォーカスは触らない）
pub(crate) fn detached(vm: &mut Vm) {
    if page(vm).doc.top().is_empty() {
        return;
    }
    let doc = &page(vm).doc;
    let gone: Vec<NodeId> = doc.top().iter().copied().filter(|&n| !crate::shadow::is_connected(doc, n)).collect();
    for n in gone {
        layer(vm, n, ElementState::POPOVER_OPEN, false);
        page(vm).doc.set_state_bit(n, ElementState::MODAL, false);
        page(vm).dialog.modals.retain(|&m| m != n);
        call(vm, Call::Removed, n, None);
    }
}

/// N.topLayer(popover, on)
pub(crate) fn top_layer(vm: &mut Vm, _this: Value, args: &[Value]) -> R<Value> {
    let on = vm.to_boolean(arg(args, 1));
    if let Some(el) = node_of(vm, arg(args, 0)) {
        layer(vm, el, ElementState::POPOVER_OPEN, on);
    }
    Ok(Value::UNDEFINED)
}

/// N.popoverFocus(popover): popover focusing steps
pub(crate) fn popover_focus(vm: &mut Vm, _this: Value, args: &[Value]) -> R<Value> {
    let Some(el) = node_of(vm, arg(args, 0)) else { return Ok(Value::UNDEFINED) };
    let doc = &page(vm).doc;
    if doc.is_html(el, names::DIALOG) {
        focusing_steps(vm, el);
        return Ok(Value::UNDEFINED);
    }
    let control = core::iter::once(el).chain(doc.descendants(el)).find(|&n| doc.kind(n) == NodeKind::Element && doc.attr(n, names::AUTOFOCUS).is_some() && crate::reflect::focusable(vm, n));
    if let Some(n) = control {
        crate::Page::set_focus(vm, Some(n));
    }
    Ok(Value::UNDEFINED)
}

/// N.focusedNode()
pub(crate) fn focused_node(vm: &mut Vm, _this: Value, _: &[Value]) -> R<Value> {
    let n = crate::Page::focused(vm);
    Ok(crate::binding::wrap_opt(vm, n))
}

/// N.flatParent(node)
pub(crate) fn flat_parent(vm: &mut Vm, _this: Value, args: &[Value]) -> R<Value> {
    let n = node_of(vm, arg(args, 0)).and_then(|n| page(vm).doc.flat_parent(n));
    Ok(crate::binding::wrap_opt(vm, n))
}

/// Escape が押された（キャンセルされなかった keydown の既定の動作）。閉じる相手がなければ false
pub(crate) fn escape(vm: &mut Vm) -> bool {
    // 手前から見て、モーダルより先に閉じられる popover があれば閉じる
    let doc = &page(vm).doc;
    let top = doc.top().iter().rev().copied().find(|&n| doc.has_state(n, ElementState::MODAL) || !doc.attr(n, names::POPOVER).is_some_and(|v| !v.is_empty() && !v.eq_ignore_ascii_case("auto") && !v.eq_ignore_ascii_case("hint")));
    if let Some(n) = top.filter(|&n| !doc.has_state(n, ElementState::MODAL)) {
        call(vm, Call::Close, n, None);
        return true;
    }
    let target = {
        let p = page(vm);
        let doc = &p.doc;
        let top = p.dialog.modals.iter().rev().copied().find(|&d| doc.is_alive(d) && doc.is_connected(d));
        top.or_else(|| {
            // モードレスの dialog は closedby が any か closerequest のとき
            doc.descendants(doc.root())
                .filter(|&n| doc.is_html(n, names::DIALOG) && doc.attr(n, names::OPEN).is_some())
                .filter(|&n| doc.attr(n, names::CLOSEDBY).is_some_and(|v| v.eq_ignore_ascii_case("any") || v.eq_ignore_ascii_case("closerequest")))
                .last()
        })
    };
    let Some(d) = target else { return false };
    let f = page(vm).dialog.close_request;
    if vm.heap_is_object(f) {
        let w = crate::binding::wrap(vm, d);
        vm.roots.push(w);
        let r = vm.call(f, Value::UNDEFINED, &[w]);
        vm.roots.pop();
        if let Err(e) = r {
            crate::events::report_exception(vm, e);
        }
    }
    true
}

#[allow(dead_code)]
fn unused(vm: &mut Vm, this: Value) -> R<NodeId> {
    this_element(vm, this)
}

/// ポインタ操作の対象: モーダルの外（inert）なら backdrop を押したことにして、一番上のモーダルを対象にする
pub(crate) fn pointer_target(vm: &Vm, t: NodeId) -> NodeId {
    let doc = &page(vm).doc;
    match page(vm).dialog.modals.iter().rev().find(|&&d| doc.is_alive(d) && doc.is_connected(d)) {
        Some(&top) if !inclusive_ancestor(vm, top, t) => top,
        _ => t,
    }
}

/// light dismiss の対象（closedby=any の一番上の dialog）。t はその外か
pub(crate) fn light_dismiss_target(vm: &Vm, t: NodeId) -> Option<NodeId> {
    let p = page(vm);
    let doc = &p.doc;
    let any = |d: NodeId| doc.attr(d, names::CLOSEDBY).is_some_and(|v| v.eq_ignore_ascii_case("any"));
    let top = p.dialog.modals.iter().rev().copied().find(|&d| doc.is_alive(d) && doc.is_connected(d));
    let d = match top {
        Some(d) => d,
        None => doc.descendants(doc.root()).filter(|&n| doc.is_html(n, names::DIALOG) && doc.attr(n, names::OPEN).is_some()).last()?,
    };
    // 戻り値は、外を押したときだけ
    (any(d) && !inclusive_ancestor(vm, d, t)).then_some(d)
}

/// 外を押して離した: closedby=any の dialog を閉じる操作にする
pub(crate) fn light_dismiss(vm: &mut Vm, d: NodeId) {
    if page(vm).dialog.captured {
        return;
    }
    let f = page(vm).dialog.close_request;
    if vm.heap_is_object(f) {
        let w = crate::binding::wrap(vm, d);
        vm.roots.push(w);
        let r = vm.call(f, Value::UNDEFINED, &[w]);
        vm.roots.pop();
        if let Err(e) = r {
            crate::events::report_exception(vm, e);
        }
    }
}

/// N.pointerCapture(on): setPointerCapture の間は light dismiss しない
pub(crate) fn capture(vm: &mut Vm, _this: Value, args: &[Value]) -> R<Value> {
    let on = vm.to_boolean(arg(args, 0));
    page(vm).dialog.captured = on;
    Ok(Value::UNDEFINED)
}
