//! Shadow DOM: attachShadow・ShadowRoot・<slot> の割り当てと slotchange・shadow をまたぐ木の根
//!
//! shadow root 自体はエンジンが持つ（親のない DocumentFragment で、host から引ける）。
//! ここは mode などの設定と、slot の割り当て（変更のたびに計算し直して覚え、変われば slotchange）。
//! 割り当ての計算は dom.rs の通り道から `children_changed` / `attr_changed` で頼まれる。

use alloc::collections::BTreeMap;
use alloc::sync::Arc;
use alloc::string::String;
use alloc::vec::Vec;

use engine::{Document, Namespace, NodeId, NodeKind, names};
use i3engine_js::builtins::{accessor, arg, method};
use i3engine_js::{R, Value, Vm};

use crate::binding::{iface, js_str, node_of, proto, this_element, this_node, wrap, wrap_opt};
use crate::encoding::dom_error;
use crate::{Page, page};

#[derive(Clone, Copy)]
pub(crate) struct Info {
    closed: bool,
    delegates_focus: bool,
    manual: bool,
    clonable: bool,
    serializable: bool,
}

#[derive(Default)]
pub(crate) struct State {
    /// shadow root → 設定
    roots: BTreeMap<u32, Info>,
    /// slot → (shadow root, 割り当てられたノード)
    assigned: BTreeMap<u32, (u32, Vec<NodeId>)>,
    /// ノード → 割り当て先の slot
    slot_of: BTreeMap<u32, u32>,
    /// slot.assign() で割り当てたノード（slot → ノード）
    manual: BTreeMap<u32, Vec<NodeId>>,
    /// slotchange を出す slot
    signal: Vec<NodeId>,
    /// 構築したスタイルシートの中身（番号 → 文）と、それを adoptedStyleSheets に入れている木の根
    sheets: BTreeMap<u32, Arc<str>>,
    adopters: BTreeMap<u32, Vec<u32>>,
}

/// shadow root の設定（宣言的に作ったものはエンジンが持つ）
pub(crate) fn info(p: &Page, r: NodeId) -> Option<Info> {
    if let Some(i) = p.shadow.roots.get(&(r.index() as u32)) {
        return Some(*i);
    }
    p.doc.shadow_flags(r).map(|f| Info { closed: f & 1 != 0, delegates_focus: f & 2 != 0, clonable: f & 4 != 0, serializable: f & 8 != 0, manual: f & 16 != 0 })
}

impl State {
    /// ノードを解放したあと
    pub(crate) fn forget_dead(&mut self, doc: &Document) {
        let alive = |i: u32| doc.is_alive(NodeId::from_index(i as usize));
        self.adopters.retain(|&r, _| alive(r));
        if self.roots.is_empty() && self.manual.is_empty() {
            return;
        }
        self.roots.retain(|&r, _| alive(r) && doc.shadow_host(NodeId::from_index(r as usize)).is_some());
        self.assigned.retain(|&s, _| alive(s));
        for (_, (_, l)) in self.assigned.iter_mut() {
            l.retain(|&n| doc.is_alive(n));
        }
        self.slot_of.retain(|&n, s| alive(n) && alive(*s));
        self.manual.retain(|&s, _| alive(s));
        for l in self.manual.values_mut() {
            l.retain(|&n| doc.is_alive(n));
        }
        self.signal.retain(|&n| doc.is_alive(n));
    }

    /// 解放してはいけないノード（slotchange を待っている slot）
    pub(crate) fn pinned(&self) -> impl Iterator<Item = NodeId> + '_ {
        self.signal.iter().copied()
    }
}

// ---- 木 ----

/// 木の根（shadow root で止まる）
pub fn root(doc: &Document, mut n: NodeId) -> NodeId {
    while let Some(p) = doc.parent(n) {
        n = p;
    }
    n
}

/// shadow をまたいだ根（shadow root なら host の側へ続ける）
pub fn including_root(doc: &Document, mut n: NodeId) -> NodeId {
    loop {
        n = root(doc, n);
        match doc.shadow_host(n) {
            Some(h) => n = h,
            None => return n,
        }
    }
}

/// 文書につながっているか（shadow の中も、host がつながっていれば true。template の中身は false）
pub fn is_connected(doc: &Document, mut n: NodeId) -> bool {
    if !doc.is_alive(n) {
        return false;
    }
    loop {
        if doc.kind(n) == NodeKind::TemplateContent {
            return false;
        }
        match doc.parent(n) {
            Some(p) => n = p,
            None => match doc.shadow_host(n) {
                Some(h) => n = h,
                None => return n == doc.root(),
            },
        }
    }
}

/// n が shadow の木の中にあるか
pub fn in_shadow(doc: &Document, n: NodeId) -> bool {
    doc.shadow_host(root(doc, n)).is_some()
}

/// a が b の（shadow をまたいだ）祖先か b 自身か
fn including_ancestor(doc: &Document, a: NodeId, mut b: NodeId) -> bool {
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

/// root から（shadow の中も含めて）文書順にたどった要素。root が要素なら root も
pub fn elements_including(doc: &Document, root: NodeId) -> Vec<NodeId> {
    let mut out = Vec::new();
    let mut stack = alloc::vec![root];
    while let Some(n) = stack.pop() {
        if doc.kind(n) == NodeKind::Element {
            out.push(n);
        }
        let mut c = doc.last_child(n);
        while let Some(x) = c {
            stack.push(x);
            c = doc.prev_sibling(x);
        }
        // shadow root は子より先に
        if let Some(r) = doc.shadow_root(n) {
            stack.push(r);
        }
    }
    out
}

/// イベントの対象 a を、b（None は window）から見えるものにする（retarget）
pub fn retarget(doc: &Document, mut a: NodeId, b: Option<NodeId>) -> NodeId {
    loop {
        let r = root(doc, a);
        let Some(h) = doc.shadow_host(r) else { return a };
        if let Some(b) = b {
            if including_ancestor(doc, r, b) {
                return a;
            }
        }
        a = h;
    }
}

/// a が b（None は window）から隠れているか（閉じた shadow の中で、b がその中にいない）
pub(crate) fn closed_hidden(p: &Page, a: NodeId, b: Option<NodeId>) -> bool {
    let doc = &p.doc;
    if !doc.has_shadows() {
        return false;
    }
    let r = root(doc, a);
    let Some(h) = doc.shadow_host(r) else { return false };
    if let Some(b) = b {
        if including_ancestor(doc, r, b) {
            return false;
        }
    }
    info(p, r).is_some_and(|i| i.closed) || closed_hidden(p, h, b)
}

/// ノードが割り当てられている slot
pub(crate) fn assigned_slot(p: &Page, n: NodeId) -> Option<NodeId> {
    if p.shadow.slot_of.is_empty() {
        return None;
    }
    p.shadow.slot_of.get(&(n.index() as u32)).map(|&s| NodeId::from_index(s as usize))
}

fn is_slot(doc: &Document, n: NodeId) -> bool {
    doc.is_html(n, names::SLOT)
}

// ---- slot の割り当て ----

/// slot の名前（name 属性。なければ ""）
fn slot_name(doc: &Document, s: NodeId) -> &str {
    doc.attr(s, names::NAME).unwrap_or("")
}

/// shadow root の slot の割り当てを計算し直す。変わった slot には slotchange を出す
fn assign(vm: &mut Vm, sr: NodeId) {
    let p = page(vm);
    let doc = &p.doc;
    let Some(host) = doc.shadow_host(sr) else { return };
    let manual = info(p, sr).is_some_and(|i| i.manual);
    let slots: Vec<NodeId> = doc.descendants(sr).filter(|&d| is_slot(doc, d)).collect();
    let mut lists: Vec<Vec<NodeId>> = alloc::vec![Vec::new(); slots.len()];
    if manual {
        for (i, &s) in slots.iter().enumerate() {
            if let Some(m) = p.shadow.manual.get(&(s.index() as u32)) {
                lists[i].extend(m.iter().copied().filter(|&n| doc.is_alive(n) && doc.parent(n) == Some(host)));
            }
        }
    } else if !slots.is_empty() {
        for c in doc.children(host) {
            let name = match doc.kind(c) {
                NodeKind::Element => doc.attr(c, names::SLOT).unwrap_or(""),
                NodeKind::Text => "",
                _ => continue,
            };
            if let Some(i) = slots.iter().position(|&s| slot_name(doc, s) == name) {
                lists[i].push(c);
            }
        }
    }
    let r = sr.index() as u32;
    let mut changed: Vec<NodeId> = Vec::new();
    // 木から出ていった slot
    let gone: Vec<u32> = p.shadow.assigned.iter().filter(|(s, (root, _))| *root == r && !slots.iter().any(|x| x.index() as u32 == **s)).map(|(s, _)| *s).collect();
    for s in gone {
        if let Some((_, old)) = p.shadow.assigned.remove(&s) {
            for n in old.iter() {
                if p.shadow.slot_of.get(&(n.index() as u32)) == Some(&s) {
                    p.shadow.slot_of.remove(&(n.index() as u32));
                }
            }
            if !old.is_empty() {
                changed.push(NodeId::from_index(s as usize));
            }
        }
    }
    for (s, list) in slots.iter().zip(lists) {
        let k = s.index() as u32;
        let old = p.shadow.assigned.get(&k).map(|(_, l)| l.as_slice()).unwrap_or(&[]);
        if old == list.as_slice() {
            if !p.shadow.assigned.contains_key(&k) && !list.is_empty() {
                p.shadow.assigned.insert(k, (r, list));
            }
            continue;
        }
        for n in old.iter() {
            if p.shadow.slot_of.get(&(n.index() as u32)) == Some(&k) {
                p.shadow.slot_of.remove(&(n.index() as u32));
            }
        }
        for n in list.iter() {
            p.shadow.slot_of.insert(n.index() as u32, k);
        }
        p.shadow.assigned.insert(k, (r, list));
        changed.push(*s);
    }
    // 描画側の木にも伝える
    let p = page(vm);
    for s in &slots {
        p.doc.set_assigned(*s, p.shadow.assigned.get(&(s.index() as u32)).map_or(&[], |(_, l)| l));
    }
    for s in changed {
        signal(vm, s);
    }
}

// ---- adoptedStyleSheets ----

fn push_adopted(p: &mut Page, root: u32) {
    let texts = p.shadow.adopters.get(&root).into_iter().flatten().filter_map(|id| p.shadow.sheets.get(id)).filter(|t| !t.is_empty()).cloned().collect();
    p.doc.set_adopted_sheets(NodeId::from_index(root as usize), texts);
}

/// N.setAdoptedText(番号, 文): 構築したスタイルシートの中身
pub(crate) fn set_adopted_text(vm: &mut Vm, _: Value, args: &[Value]) -> R<Value> {
    let id = vm.to_number(arg(args, 0))? as u32;
    let text = vm.to_rust_string(arg(args, 1))?;
    let p = page(vm);
    p.shadow.sheets.insert(id, Arc::from(text));
    let roots: Vec<u32> = p.shadow.adopters.iter().filter(|(_, l)| l.contains(&id)).map(|(r, _)| *r).collect();
    for r in roots {
        push_adopted(p, r);
    }
    Ok(Value::UNDEFINED)
}

/// N.setAdopted(文書か shadow root, 番号の配列)
pub(crate) fn set_adopted(vm: &mut Vm, _: Value, args: &[Value]) -> R<Value> {
    let Some(root) = node_of(vm, arg(args, 0)) else { return Ok(Value::UNDEFINED) };
    let mut ids = Vec::new();
    for v in vm.array_values(arg(args, 1)) {
        ids.push(vm.to_number(v)? as u32);
    }
    let p = page(vm);
    let r = root.index() as u32;
    p.shadow.adopters.insert(r, ids);
    push_adopted(p, r);
    Ok(Value::UNDEFINED)
}

/// slot に slotchange を出す予約をする（MutationObserver と同じマイクロタスクで出す）
fn signal(vm: &mut Vm, slot: NodeId) {
    let p = page(vm);
    if p.shadow.signal.contains(&slot) {
        return;
    }
    p.shadow.signal.push(slot);
    crate::mutation::queue_microtask(vm);
}

/// 割り当てられたノード（slot が shadow の中になければ空）
fn assigned_of(p: &Page, slot: NodeId) -> Vec<NodeId> {
    p.shadow.assigned.get(&(slot.index() as u32)).map(|(_, l)| l.clone()).unwrap_or_default()
}

/// 子が変わった（入れたあと・外したあとに呼ぶ）。nodes は入った・出たノード（フラグメントなら中身）
pub(crate) fn children_changed(vm: &mut Vm, parent: NodeId, nodes: &[NodeId]) {
    let doc = &page(vm).doc;
    if !doc.has_shadows() || !doc.is_alive(parent) {
        return;
    }
    // host の子（slot に入るもの）が変わった
    if let Some(sr) = doc.shadow_root(parent) {
        assign(vm, sr);
    }
    let doc = &page(vm).doc;
    let r = root(doc, parent);
    if doc.shadow_host(r).is_none() {
        return;
    }
    // shadow の木に slot が出入りした
    let has_slot = nodes.iter().any(|&n| doc.is_alive(n) && (is_slot(doc, n) || doc.descendants(n).any(|d| is_slot(doc, d))));
    if has_slot {
        assign(vm, r);
    }
    // 割り当てのない slot の中身（代わりに出す内容）が変わった
    let p = page(vm);
    if is_slot(&p.doc, parent) && assigned_of(p, parent).is_empty() {
        signal(vm, parent);
    }
}

/// 属性が変わった（slot の name、host の子の slot 属性）
pub(crate) fn attr_changed(vm: &mut Vm, el: NodeId, name: engine::Atom) {
    let doc = &page(vm).doc;
    if !doc.has_shadows() {
        return;
    }
    if name == names::SLOT {
        if let Some(sr) = doc.parent(el).and_then(|h| doc.shadow_root(h)) {
            assign(vm, sr);
        }
    } else if name == names::NAME && is_slot(doc, el) {
        let r = root(doc, el);
        if doc.shadow_host(r).is_some() {
            assign(vm, r);
        }
    }
}

/// マイクロタスクの始め: slotchange を出す slot を取り出す（なければ undefined）
pub(crate) fn take_slots(vm: &mut Vm) -> Value {
    let list = core::mem::take(&mut page(vm).shadow.signal);
    if list.is_empty() {
        return Value::UNDEFINED;
    }
    let arr = vm.new_array(0);
    vm.roots.push(arr);
    for s in list {
        if page(vm).doc.is_alive(s) {
            let w = wrap(vm, s);
            vm.array_push(arr, w);
        }
    }
    vm.roots.pop();
    arr
}

/// マイクロタスクの終わり: 取り出した slot に slotchange を出す
pub(crate) fn fire_slots(vm: &mut Vm, slots: Value) {
    if !vm.is_array(slots) {
        return;
    }
    vm.roots.push(slots);
    for v in vm.array_values(slots) {
        let Some(s) = node_of(vm, v) else { continue };
        let ev = crate::events::new_event(vm, "Event", "slotchange", true, false);
        vm.roots.push(ev);
        let r = crate::events::dispatch_nested(vm, crate::events::Target::Node(s), ev);
        vm.roots.pop();
        if let Err(e) = r {
            crate::events::report_exception(vm, e);
        }
    }
    vm.roots.pop();
}

// ---- Element ----

fn get_str(vm: &mut Vm, o: Value, name: &str) -> R<Value> {
    let k = vm.key_from_str(name);
    vm.get(o, k, o)
}

/// attachShadow のできる要素
fn can_host(doc: &Document, el: NodeId) -> bool {
    if doc.namespace(el) != Namespace::Html {
        return false;
    }
    let name = doc.atoms().name(doc.tag(el));
    matches!(
        name,
        "article" | "aside" | "blockquote" | "body" | "div" | "footer" | "h1" | "h2" | "h3" | "h4" | "h5" | "h6" | "header" | "main" | "nav" | "p" | "section" | "span"
    ) || crate::custom::valid_name(name)
}

fn flags_of(closed: bool, delegates_focus: bool, clonable: bool, serializable: bool, manual: bool) -> u8 {
    closed as u8 | (delegates_focus as u8) << 1 | (clonable as u8) << 2 | (serializable as u8) << 3 | (manual as u8) << 4
}

fn attach_shadow(vm: &mut Vm, this: Value, args: &[Value]) -> R<Value> {
    let el = this_element(vm, this)?;
    const E: &str = "Failed to execute 'attachShadow' on 'Element': ";
    let init = arg(args, 0);
    if !vm.heap_is_object(init) {
        let m = if args.is_empty() { "1 argument required, but only 0 present." } else { "The provided value is not of type 'ShadowRootInit'." };
        return Err(vm.type_error(&alloc::format!("{}{}", E, m)));
    }
    let clonable = get_str(vm, init, "clonable")?;
    let clonable = vm.to_boolean(clonable);
    let df = get_str(vm, init, "delegatesFocus")?;
    let delegates_focus = vm.to_boolean(df);
    let mode = get_str(vm, init, "mode")?;
    if mode == Value::UNDEFINED {
        return Err(vm.type_error(&alloc::format!("{}Failed to read the 'mode' property from 'ShadowRootInit': Required member is undefined.", E)));
    }
    let mode = vm.to_rust_string(mode)?;
    let closed = match mode.as_str() {
        "open" => false,
        "closed" => true,
        _ => {
            return Err(vm.type_error(&alloc::format!(
                "{}Failed to read the 'mode' property from 'ShadowRootInit': The provided value '{}' is not a valid enum value of type ShadowRootMode.",
                E, mode
            )));
        }
    };
    let ser = get_str(vm, init, "serializable")?;
    let serializable = vm.to_boolean(ser);
    let sa = get_str(vm, init, "slotAssignment")?;
    let manual = if sa == Value::UNDEFINED {
        false
    } else {
        match vm.to_rust_string(sa)?.as_str() {
            "named" => false,
            "manual" => true,
            other => {
                return Err(vm.type_error(&alloc::format!(
                    "{}Failed to read the 'slotAssignment' property from 'ShadowRootInit': The provided value '{}' is not a valid enum value of type SlotAssignmentMode.",
                    E, other
                )));
            }
        }
    };
    let cr = get_str(vm, init, "customElementRegistry")?;
    let reg = if cr == Value::UNDEFINED { None } else { Some(crate::custom::reg_value(vm, cr, &alloc::format!("{}Failed to read the 'customElementRegistry' property from 'ShadowRootInit'", E))?) };
    let p = page(vm);
    if !can_host(&p.doc, el) || crate::custom::shadow_disabled(p, el) {
        return Err(dom_error(vm, &alloc::format!("{}This element does not support attachShadow", E), "NotSupportedError"));
    }
    // 宣言的に作った shadow root は、同じ mode なら空にして使い回す
    if let Some(old) = p.doc.shadow_root(el)
        && p.doc.shadow_flags(old).is_some_and(|f| f & 32 != 0)
    {
        if info(p, old).is_some_and(|i| i.closed) != closed {
            return Err(dom_error(vm, &alloc::format!("{}A shadow root with a different mode is already attached.", E), "NotSupportedError"));
        }
        p.doc.set_shadow_flags(old, flags_of(closed, delegates_focus, clonable, serializable, manual));
        p.shadow.roots.insert(old.index() as u32, Info { closed, delegates_focus, manual, clonable, serializable });
        crate::dom::remove_children(vm, old);
        page(vm).dom_version = page(vm).dom_version.wrapping_add(1);
        return Ok(wrap(vm, old));
    }
    let Some(sr) = p.doc.attach_shadow(el) else {
        return Err(dom_error(vm, &alloc::format!("{}Shadow root cannot be created on a host which already hosts a shadow tree.", E), "NotSupportedError"));
    };
    p.shadow.roots.insert(sr.index() as u32, Info { closed, delegates_focus, manual, clonable, serializable });
    p.doc.set_shadow_flags(sr, flags_of(closed, delegates_focus, clonable, serializable, manual));
    if let Some(r) = reg {
        crate::custom::set_shadow_registry(vm, sr, r);
    }
    crate::custom::shadow_attached(vm, el, sr);
    let p = page(vm);
    p.dom_version = p.dom_version.wrapping_add(1);
    Ok(wrap(vm, sr))
}

fn shadow_root(vm: &mut Vm, this: Value, _: &[Value]) -> R<Value> {
    let el = this_element(vm, this)?;
    let p = page(vm);
    let sr = p.doc.shadow_root(el).filter(|r| info(p, *r).is_some_and(|i| !i.closed));
    Ok(wrap_opt(vm, sr))
}

/// Element・Text の assignedSlot（閉じた shadow の slot は見せない）
fn assigned_slot_js(vm: &mut Vm, this: Value, _: &[Value]) -> R<Value> {
    let n = this_node(vm, this)?;
    let p = page(vm);
    let s = assigned_slot(p, n).filter(|&s| {
        let r = root(&p.doc, s);
        info(p, r).is_some_and(|i| !i.closed)
    });
    Ok(wrap_opt(vm, s))
}

// ---- ShadowRoot ----

fn this_shadow(vm: &mut Vm, this: Value) -> R<NodeId> {
    let n = this_node(vm, this)?;
    if page(vm).doc.shadow_host(n).is_none() {
        return Err(vm.type_error("Illegal invocation"));
    }
    Ok(n)
}

fn info_of(vm: &mut Vm, this: Value) -> R<Info> {
    let n = this_shadow(vm, this)?;
    match info(page(vm), n) {
        Some(i) => Ok(i),
        None => Err(vm.type_error("Illegal invocation")),
    }
}

fn sr_host(vm: &mut Vm, this: Value, _: &[Value]) -> R<Value> {
    let n = this_shadow(vm, this)?;
    let h = page(vm).doc.shadow_host(n);
    Ok(wrap_opt(vm, h))
}

fn sr_mode(vm: &mut Vm, this: Value, _: &[Value]) -> R<Value> {
    let closed = info_of(vm, this)?.closed;
    Ok(js_str(vm, if closed { "closed" } else { "open" }))
}

fn sr_delegates_focus(vm: &mut Vm, this: Value, _: &[Value]) -> R<Value> {
    Ok(Value::bool(info_of(vm, this)?.delegates_focus))
}

fn sr_slot_assignment(vm: &mut Vm, this: Value, _: &[Value]) -> R<Value> {
    let manual = info_of(vm, this)?.manual;
    Ok(js_str(vm, if manual { "manual" } else { "named" }))
}

fn sr_clonable(vm: &mut Vm, this: Value, _: &[Value]) -> R<Value> {
    Ok(Value::bool(info_of(vm, this)?.clonable))
}

fn sr_serializable(vm: &mut Vm, this: Value, _: &[Value]) -> R<Value> {
    Ok(Value::bool(info_of(vm, this)?.serializable))
}

/// フォーカスのある要素を、この shadow root の木の中のものに retarget したもの
fn sr_active_element(vm: &mut Vm, this: Value, _: &[Value]) -> R<Value> {
    let n = this_shadow(vm, this)?;
    let p = page(vm);
    let Some(f) = p.elems.focus.filter(|&f| p.doc.is_alive(f)) else { return Ok(Value::NULL) };
    let r = retarget(&p.doc, f, Some(n));
    let found = if root(&p.doc, r) == n { Some(r) } else { None };
    Ok(wrap_opt(vm, found))
}

// ---- HTMLSlotElement ----

/// flatten: 割り当てがなければ中身、中の slot はその割り当てに開く
fn flattened(p: &Page, slot: NodeId, out: &mut Vec<NodeId>) {
    let doc = &p.doc;
    if doc.shadow_host(root(doc, slot)).is_none() {
        return;
    }
    let mut list = assigned_of(p, slot);
    if list.is_empty() {
        list = doc.children(slot).filter(|&c| matches!(doc.kind(c), NodeKind::Element | NodeKind::Text)).collect();
    }
    for n in list {
        if is_slot(doc, n) && doc.shadow_host(root(doc, n)).is_some() {
            flattened(p, n, out);
        } else {
            out.push(n);
        }
    }
}

fn assigned_list(vm: &mut Vm, this: Value, args: &[Value], elements_only: bool) -> R<Value> {
    let s = this_element(vm, this)?;
    let o = arg(args, 0);
    let flatten = if vm.heap_is_object(o) {
        let f = get_str(vm, o, "flatten")?;
        vm.to_boolean(f)
    } else {
        false
    };
    let p = page(vm);
    let mut nodes = Vec::new();
    if flatten {
        flattened(p, s, &mut nodes);
    } else {
        nodes = assigned_of(p, s);
    }
    if elements_only {
        nodes.retain(|&n| p.doc.kind(n) == NodeKind::Element);
    }
    let arr = vm.new_array(0);
    vm.roots.push(arr);
    for n in nodes {
        let w = wrap(vm, n);
        vm.array_push(arr, w);
    }
    vm.roots.pop();
    Ok(arr)
}

fn assigned_nodes(vm: &mut Vm, this: Value, args: &[Value]) -> R<Value> {
    assigned_list(vm, this, args, false)
}

fn assigned_elements(vm: &mut Vm, this: Value, args: &[Value]) -> R<Value> {
    assigned_list(vm, this, args, true)
}

fn slot_assign(vm: &mut Vm, this: Value, args: &[Value]) -> R<Value> {
    let s = this_element(vm, this)?;
    let mut nodes: Vec<NodeId> = Vec::new();
    for (i, &a) in args.iter().enumerate() {
        let n = node_of(vm, a).filter(|&n| matches!(page(vm).doc.kind(n), NodeKind::Element | NodeKind::Text));
        match n {
            Some(n) => {
                if !nodes.contains(&n) {
                    nodes.push(n);
                }
            }
            None => {
                return Err(vm.type_error(&alloc::format!("Failed to execute 'assign' on 'HTMLSlotElement': parameter {} is not of type 'Element' or 'Text'.", i + 1)));
            }
        }
    }
    let p = page(vm);
    let k = s.index() as u32;
    // 1 つのノードは 1 つの slot にだけ
    for (_, l) in p.shadow.manual.iter_mut() {
        l.retain(|n| !nodes.contains(n));
    }
    p.shadow.manual.retain(|_, l| !l.is_empty());
    if nodes.is_empty() {
        p.shadow.manual.remove(&k);
    } else {
        p.shadow.manual.insert(k, nodes);
    }
    // 割り当ては shadow root ごとに計算し直す（手で割り当てる設定の木すべて）
    let roots: Vec<NodeId> = p.shadow.roots.iter().filter(|(_, i)| i.manual).map(|(&r, _)| NodeId::from_index(r as usize)).collect();
    for r in roots {
        if page(vm).doc.is_alive(r) {
            assign(vm, r);
        }
    }
    Ok(Value::UNDEFINED)
}

fn slot_name_get(vm: &mut Vm, this: Value, _: &[Value]) -> R<Value> {
    let s = this_element(vm, this)?;
    let v = String::from(slot_name(&page(vm).doc, s));
    Ok(js_str(vm, &v))
}

fn slot_name_set(vm: &mut Vm, this: Value, args: &[Value]) -> R<Value> {
    let s = this_element(vm, this)?;
    let v = crate::binding::str_arg(vm, args, 0)?;
    crate::dom::set_attr(vm, s, names::NAME, &v);
    Ok(Value::UNDEFINED)
}

// ---- ProcessingInstruction ----

fn pi_target(vm: &mut Vm, this: Value, _: &[Value]) -> R<Value> {
    let n = this_node(vm, this)?;
    let s = String::from(page(vm).doc.pi_target(n));
    Ok(js_str(vm, &s))
}

const SETUP: &str = r#"(function (N) {
  'use strict';
  for (const k of ['fullscreenElement', 'pointerLockElement', 'pictureInPictureElement']) {
    Object.defineProperty(ShadowRoot.prototype, k, { get() { return null; }, enumerable: true, configurable: true });
  }
  Object.defineProperty(ShadowRoot.prototype, 'onslotchange', {
    get() { return this.__onslotchange || null; },
    set(f) { if (this.__onslotchange) this.removeEventListener('slotchange', this.__onslotchange); this.__onslotchange = typeof f === 'function' ? f : null; if (this.__onslotchange) this.addEventListener('slotchange', this.__onslotchange); },
    enumerable: true, configurable: true,
  });
  const dict = (o, what) => {
    if (o === undefined || o === null) return {};
    if (typeof o !== 'object' && typeof o !== 'function') throw new TypeError(`Failed to execute '${what}' on 'Element': The provided value is not of type 'GetHTMLOptions'.`);
    return o;
  };
  for (const P of [Element.prototype, ShadowRoot.prototype]) {
    const o = {
      getHTML(options) {
        const d = dict(options, 'getHTML');
        const ser = !!d.serializableShadowRoots;
        const list = d.shadowRoots === undefined ? [] : Array.from(d.shadowRoots);
        for (const r of list) if (!(r instanceof ShadowRoot)) throw new TypeError("Failed to execute 'getHTML' on 'Element': The provided value is not of type 'ShadowRoot'.");
        return N.getHtml(this, ser, list);
      },
    };
    for (const k of ['getHTML']) Object.defineProperty(P, k, { value: o[k], writable: true, configurable: true, enumerable: true });
  }
})"#;

/// N.getHtml(node, serializableShadowRoots, shadowRoots): shadow root も書き出す innerHTML
fn get_html(vm: &mut Vm, _this: Value, args: &[Value]) -> R<Value> {
    let n = this_node(vm, arg(args, 0))?;
    let ser = vm.to_boolean(arg(args, 1));
    let mut list: Vec<NodeId> = Vec::new();
    for v in vm.array_values(arg(args, 2)) {
        if let Some(r) = node_of(vm, v) {
            list.push(r);
        }
    }
    let p = page(vm);
    let t = p.doc.template_content(n).unwrap_or(n);
    let f = |r: NodeId| -> Option<String> {
        let i = info(p, r)?;
        if !(ser && i.serializable) && !list.contains(&r) {
            return None;
        }
        let mut s = String::from(if i.closed { " shadowrootmode=\"closed\"" } else { " shadowrootmode=\"open\"" });
        if i.delegates_focus {
            s.push_str(" shadowrootdelegatesfocus=\"\"");
        }
        if i.serializable {
            s.push_str(" shadowrootserializable=\"\"");
        }
        if i.manual {
            s.push_str(" shadowrootslotassignment=\"manual\"");
        }
        if i.clonable {
            s.push_str(" shadowrootclonable=\"\"");
        }
        Some(s)
    };
    let out = p.doc.serialize_with(t, false, &f);
    Ok(js_str(vm, &out))
}

/// 宣言的に作った shadow root（scope の中すべて）の slot の割り当てを計算する
pub(crate) fn assign_declarative(vm: &mut Vm, scope: NodeId) {
    let doc = &page(vm).doc;
    if !doc.has_shadows() {
        return;
    }
    let roots: Vec<NodeId> = elements_including(doc, scope).into_iter().filter_map(|e| doc.shadow_root(e)).filter(|&r| doc.shadow_flags(r).is_some()).collect();
    for r in roots {
        if page(vm).doc.is_alive(r) {
            assign(vm, r);
        }
    }
}

pub(crate) fn init(vm: &mut Vm) {
    let el = proto(vm, iface::ELEMENT);
    method(vm, el, "attachShadow", 1, attach_shadow);
    accessor(vm, el, "shadowRoot", Some(shadow_root), None);
    accessor(vm, el, "assignedSlot", Some(assigned_slot_js), None);
    let text = proto(vm, iface::TEXT);
    accessor(vm, text, "assignedSlot", Some(assigned_slot_js), None);

    let sr = proto(vm, iface::SHADOW_ROOT);
    accessor(vm, sr, "host", Some(sr_host), None);
    accessor(vm, sr, "mode", Some(sr_mode), None);
    accessor(vm, sr, "delegatesFocus", Some(sr_delegates_focus), None);
    accessor(vm, sr, "slotAssignment", Some(sr_slot_assignment), None);
    accessor(vm, sr, "clonable", Some(sr_clonable), None);
    accessor(vm, sr, "serializable", Some(sr_serializable), None);
    accessor(vm, sr, "activeElement", Some(sr_active_element), None);

    let slot = proto(vm, iface::HTML_SLOT);
    accessor(vm, slot, "name", Some(slot_name_get), Some(slot_name_set));
    method(vm, slot, "assignedNodes", 0, assigned_nodes);
    method(vm, slot, "assignedElements", 0, assigned_elements);
    method(vm, slot, "assign", 0, slot_assign);

    let pi = proto(vm, iface::PROCESSING_INSTRUCTION);
    accessor(vm, pi, "target", Some(pi_target), None);

    let n = vm.new_plain();
    vm.roots.push(n);
    method(vm, n, "getHtml", 3, get_html);
    assign_declarative(vm, page(vm).doc.root());
    let r = match vm.eval_script(SETUP, "dom-shadow") {
        Ok(f) => {
            vm.roots.push(f);
            let r = vm.call(f, Value::UNDEFINED, &[n]).map(|_| ()).map_err(|e| vm.error_text(e));
            vm.roots.pop();
            r
        }
        Err(e) => Err(e),
    };
    if let Err(e) = r {
        page(vm).embedder.console(2, &alloc::format!("dom shadow: {}", e));
    }
    vm.roots.pop();
}

/// shadow root が delegatesFocus か
pub(crate) fn delegates_focus(p: &Page, sr: NodeId) -> bool {
    p.shadow.roots.get(&(sr.index() as u32)).is_some_and(|i| i.delegates_focus)
}

/// slot に割り当てられたノード
pub(crate) fn slot_nodes(p: &Page, slot: NodeId) -> Option<Vec<NodeId>> {
    p.shadow.assigned.get(&(slot.index() as u32)).map(|(_, l)| l.clone())
}

/// delegatesFocus の host のフォーカスの移し先（autofocus があればそれ、なければ最初のフォーカスできる要素）
pub(crate) fn focus_delegate(vm: &Vm, host: NodeId) -> Option<NodeId> {
    let p = page(vm);
    let sr = p.doc.shadow_root(host)?;
    if !delegates_focus(p, sr) {
        return None;
    }
    let all = crate::focus::flat_descendants(vm, sr);
    let pick = |el: NodeId| -> Option<NodeId> {
        if p.doc.shadow_root(el).is_some() {
            focus_delegate(vm, el)
        } else {
            Some(el)
        }
    };
    let ok = |el: NodeId| crate::reflect::focusable(vm, el) || p.doc.shadow_root(el).is_some_and(|s| delegates_focus(p, s));
    all.iter().copied().filter(|&e| p.doc.attr(e, names::AUTOFOCUS).is_some() && ok(e)).find_map(pick).or_else(|| all.iter().copied().filter(|&e| ok(e)).find_map(pick))
}
