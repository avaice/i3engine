//! `<link rel=stylesheet>` と `<style>` の読み込みの足がかり
//!
//! 取得・イベント・CSSOM への受け渡しは prelude の js/link.js が行う。ここは
//! - 変化が起きた所（挿入・取り外し・属性・style の文字）から、その要素だけを JS に知らせる
//! - スクリプトをブロックするスタイルシート・load を遅らせるスタイルシートの印（`linkState`）を持ち、
//!   スクリプトの実行と load の発火に反映する

use alloc::collections::{BTreeMap, BTreeSet};
use alloc::vec::Vec;

use engine::{NodeId, names};
use i3engine_js::builtins::{self, arg};
use i3engine_js::{R, Value, Vm};

use crate::page;

/// linkState のビット
const BLOCKS_SCRIPT: u8 = 1;
const DELAYS_LOAD: u8 = 2;

#[derive(Default)]
pub(crate) struct State {
    hook: Option<Value>,
    /// CSSOM へ渡す関数（cssom.js が入れる）
    make_sheet: Value,
    drop_sheet: Value,
    /// 要素 → 印
    flags: BTreeMap<u32, u8>,
    /// パーサーがまだ届いていない（手前のスクリプトが動いていない）要素
    waiting: BTreeSet<u32>,
}

impl State {
    pub(crate) fn delays_load(&self) -> bool {
        self.flags.values().any(|f| f & DELAYS_LOAD != 0)
    }
}

fn is_target(doc: &engine::Document, n: NodeId) -> bool {
    doc.is_html(n, names::LINK) || doc.is_html(n, names::STYLE)
}

/// 木の中で a が b より前か（同じ木で、a が b の祖先なら前）
fn precedes(doc: &engine::Document, a: NodeId, b: NodeId) -> bool {
    if a == b {
        return false;
    }
    let path = |mut n: NodeId| {
        let mut v = alloc::vec![n];
        while let Some(p) = doc.parent(n) {
            v.push(p);
            n = p;
        }
        v.reverse();
        v
    };
    let (pa, pb) = (path(a), path(b));
    if pa[0] != pb[0] {
        return false;
    }
    let common = pa.iter().zip(pb.iter()).take_while(|(x, y)| x == y).count();
    if common == pa.len() {
        return true;
    }
    if common == pb.len() {
        return false;
    }
    let mut s = doc.next_sibling(pa[common]);
    while let Some(n) = s {
        if n == pb[common] {
            return true;
        }
        s = doc.next_sibling(n);
    }
    false
}

fn call(vm: &mut Vm, el: NodeId, mode: i32) {
    let Some(hook) = page(vm).links.hook else { return };
    if !page(vm).doc.is_alive(el) {
        return;
    }
    let w = crate::binding::wrap(vm, el);
    let base = vm.roots.len();
    vm.roots.push(w);
    crate::window::call_callback(vm, hook, &[w, Value::smi(mode)]);
    vm.roots.truncate(base);
}

fn active(vm: &Vm) -> bool {
    let p = page(vm);
    p.links.hook.is_some() && p.scripts.phase() != 0
}

/// 部分木（shadow の中も）にある link / style
fn targets(doc: &engine::Document, roots: &[NodeId], out: &mut Vec<NodeId>) {
    for &n in roots {
        if doc.has_shadows() {
            for e in crate::shadow::elements_including(doc, n) {
                if is_target(doc, e) && !out.contains(&e) {
                    out.push(e);
                }
            }
        } else {
            for e in core::iter::once(n).chain(doc.descendants(n)) {
                if is_target(doc, e) && !out.contains(&e) {
                    out.push(e);
                }
            }
        }
    }
}

/// 属性が変わった（attrsteps.rs から）
pub(crate) fn attr_changed(vm: &mut Vm, el: NodeId, name: engine::Atom) {
    if !active(vm) {
        return;
    }
    let doc = &page(vm).doc;
    let hit = if doc.is_html(el, names::LINK) {
        matches!(name, names::REL | names::HREF | names::MEDIA | names::CROSSORIGIN | names::TYPE | names::DISABLED | names::AS | names::IMAGESRCSET | names::SIZES)
    } else if doc.is_html(el, names::STYLE) {
        matches!(name, names::MEDIA | names::TYPE)
    } else {
        false
    };
    if hit && crate::shadow::is_connected(doc, el) {
        call(vm, el, 0);
    }
}

/// ノードが入った（dom.rs の insert から）。子孫の link / style と、入った先が style ならその style
pub(crate) fn inserted(vm: &mut Vm, parent: NodeId, added: &[NodeId]) {
    if !active(vm) {
        return;
    }
    let mut list = Vec::new();
    {
        let doc = &page(vm).doc;
        if !crate::shadow::is_connected(doc, parent) {
            return;
        }
        targets(doc, added, &mut list);
        if doc.is_html(parent, names::STYLE) && !list.contains(&parent) {
            list.push(parent);
        }
    }
    for e in list {
        call(vm, e, 0);
    }
}

/// ノードが外れた（dom.rs の remove から）
pub(crate) fn removed(vm: &mut Vm, node: NodeId, parent: NodeId) {
    if !active(vm) {
        return;
    }
    let mut list = Vec::new();
    {
        let doc = &page(vm).doc;
        targets(doc, &[node], &mut list);
        if doc.is_html(parent, names::STYLE) && crate::shadow::is_connected(doc, parent) && !list.contains(&parent) {
            list.push(parent);
        }
    }
    for e in list {
        call(vm, e, 0);
    }
}

/// 文字（Text）の中身が変わった。style の中なら、その style
pub(crate) fn text_changed(vm: &mut Vm, n: NodeId) {
    if !active(vm) {
        return;
    }
    if let Some(parent) = page(vm).doc.parent(n) {
        children_changed(vm, parent);
    }
}

/// 子が変わった。style なら、その style
pub(crate) fn children_changed(vm: &mut Vm, parent: NodeId) {
    if !active(vm) {
        return;
    }
    let doc = &page(vm).doc;
    if doc.is_html(parent, names::STYLE) && crate::shadow::is_connected(doc, parent) {
        call(vm, parent, 0);
    }
}

/// 文書を読み終えた直後に、パーサーが入れた link / style を JS に知らせる
pub(crate) fn start(vm: &mut Vm) {
    if page(vm).links.hook.is_none() {
        return;
    }
    let list: Vec<NodeId> = {
        let doc = &page(vm).doc;
        doc.descendants(doc.root()).filter(|&n| is_target(doc, n)).collect()
    };
    for n in list {
        call(vm, n, 1);
    }
}

/// 手前のスクリプトを動かし終えたパーサー位置に届いた要素を JS に知らせる
pub(crate) fn reached(vm: &mut Vm) {
    let p = page(vm);
    if p.links.waiting.is_empty() || p.links.hook.is_none() {
        return;
    }
    let front = p.scripts.front();
    let mut go: Vec<NodeId> = Vec::new();
    let mut drop: Vec<u32> = Vec::new();
    {
        let doc = &p.doc;
        for &i in &p.links.waiting {
            let n = NodeId::from_index(i as usize);
            if !crate::shadow::is_connected(doc, n) {
                drop.push(i);
            } else if front.is_none_or(|f| precedes(doc, n, f)) {
                go.push(n);
            }
        }
    }
    for i in drop {
        page(vm).links.waiting.remove(&i);
    }
    for n in go {
        page(vm).links.waiting.remove(&(n.index() as u32));
        call(vm, n, 2);
    }
}

/// n より前に、スクリプトをブロックするスタイルシートがあるか
pub(crate) fn blocks(vm: &Vm, n: NodeId) -> bool {
    let p = page(vm);
    p.links.flags.iter().any(|(&i, &f)| f & BLOCKS_SCRIPT != 0 && {
        let m = NodeId::from_index(i as usize);
        p.doc.is_alive(m) && precedes(&p.doc, m, n)
    })
}

fn set_hook(vm: &mut Vm, _this: Value, args: &[Value]) -> R<Value> {
    let f = arg(args, 0);
    vm.persistent.push(f);
    page(vm).links.hook = Some(f);
    Ok(Value::UNDEFINED)
}

/// N.linkWait(要素, 待つか): パーサーがそこへ届くまで取りに行かない
fn link_wait(vm: &mut Vm, _this: Value, args: &[Value]) -> R<Value> {
    let n = crate::binding::this_node(vm, arg(args, 0))?;
    let on = vm.to_boolean(arg(args, 1));
    let w = &mut page(vm).links.waiting;
    if on {
        w.insert(n.index() as u32);
    } else {
        w.remove(&(n.index() as u32));
    }
    Ok(Value::UNDEFINED)
}

/// N.linkSheet(要素, 本文, URL) / N.linkSheetDrop(要素): CSSOM（cssom.js）にシートを作らせる・捨てさせる
fn sheet_call(vm: &mut Vm, f: Value, args: &[Value]) {
    if vm.heap_is_object(f) {
        crate::window::call_callback(vm, f, args);
    }
}

fn link_sheet(vm: &mut Vm, _this: Value, args: &[Value]) -> R<Value> {
    let f = page(vm).links.make_sheet;
    sheet_call(vm, f, args);
    Ok(Value::UNDEFINED)
}

fn link_sheet_drop(vm: &mut Vm, _this: Value, args: &[Value]) -> R<Value> {
    let f = page(vm).links.drop_sheet;
    sheet_call(vm, f, args);
    Ok(Value::UNDEFINED)
}

/// cssom.js 側の N.setLinkSheets(作る関数, 捨てる関数)
pub(crate) fn set_sheets(vm: &mut Vm, _this: Value, args: &[Value]) -> R<Value> {
    let (a, b) = (arg(args, 0), arg(args, 1));
    vm.persistent.push(a);
    vm.persistent.push(b);
    let l = &mut page(vm).links;
    l.make_sheet = a;
    l.drop_sheet = b;
    Ok(Value::UNDEFINED)
}

/// N.modulePreload(link 要素, url)
fn module_preload(vm: &mut Vm, _this: Value, args: &[Value]) -> R<Value> {
    let el = crate::binding::this_node(vm, arg(args, 0))?;
    let url = vm.to_rust_string(arg(args, 1))?;
    Ok(Value::smi(crate::script::module_preload(vm, el, url)))
}

/// モジュールが届いた（script.rs から）。待っている link があれば load / error を出す
pub(crate) fn module_loaded(vm: &mut Vm, url: &str, ok: bool) {
    let Some(hook) = page(vm).links.hook else { return };
    let base = vm.roots.len();
    let u = vm.new_str(url);
    vm.roots.push(u);
    crate::window::call_callback(vm, hook, &[u, Value::smi(if ok { 3 } else { 4 })]);
    vm.roots.truncate(base);
}

fn link_state(vm: &mut Vm, _this: Value, args: &[Value]) -> R<Value> {
    let n = crate::binding::this_node(vm, arg(args, 0))?;
    let f = vm.to_number(arg(args, 1))? as u8;
    let i = n.index() as u32;
    let p = page(vm);
    let old = p.links.flags.get(&i).copied().unwrap_or(0);
    if f == 0 {
        p.links.flags.remove(&i);
    } else {
        p.links.flags.insert(i, f);
    }
    if old != f {
        crate::script::poke_order(vm);
    }
    Ok(Value::UNDEFINED)
}

pub(crate) fn natives(vm: &mut Vm, n: Value) {
    builtins::method(vm, n, "setLinkHook", 1, set_hook);
    builtins::method(vm, n, "linkState", 2, link_state);
    builtins::method(vm, n, "modulePreload", 1, module_preload);
    builtins::method(vm, n, "linkWait", 2, link_wait);
    builtins::method(vm, n, "linkSheet", 3, link_sheet);
    builtins::method(vm, n, "linkSheetDrop", 1, link_sheet_drop);
}
