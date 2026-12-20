//! MutationObserver
//!
//! 登録（どのノードを、どの種類で見ているか）と、変更が登録に当たるかの判定はここ。
//! オブジェクト（MutationObserver / MutationRecord）と、まとめて配る所は下の JS。
//! 変更は dom.rs の通り道から `child_list` / `attribute` / `char_data` で知らせてもらう。

use alloc::string::String;
use alloc::vec::Vec;

use engine::NodeId;
use i3engine_js::builtins::{arg, method};
use i3engine_js::{R, Value, Vm};

use crate::binding::{js_str, js_str_opt, node_of, wrap, wrap_opt};
use crate::lists::{self, Kind};
use crate::page;

const CHILD_LIST: u8 = 1;
const ATTRIBUTES: u8 = 2;
const CHARACTER_DATA: u8 = 4;
const SUBTREE: u8 = 8;
const ATTRIBUTE_OLD: u8 = 16;
const CHARACTER_OLD: u8 = 32;

struct Reg {
    observer: Value,
    target: NodeId,
    flags: u8,
    /// attributeFilter（None はすべて）
    filter: Option<Vec<String>>,
}

#[derive(Default)]
pub(crate) struct State {
    regs: Vec<Reg>,
    /// JS の record(observer, type, target, added, removed, prev, next, name, old)
    record: Option<Value>,
    /// 0 でなければ記録しない（まとめて 1 件にする操作の途中）
    quiet: u32,
    /// JS: 配るマイクロタスクを（まだなら）予約する関数
    queue: Option<Value>,
    /// JS: 生きている Range の境界を直す関数 (kind, ...)
    range_hook: Option<Value>,
}

impl State {
    /// 生きている木を見ているオブザーバー（GC から守る）。alive はノードの木が生きているか
    pub(crate) fn observers<'a>(&'a self, mut alive: impl FnMut(NodeId) -> bool + 'a) -> impl Iterator<Item = Value> + 'a {
        self.regs.iter().filter(move |r| alive(r.target)).map(|r| r.observer)
    }

    /// 登録が 1 つでもあるか
    pub(crate) fn watching(&self) -> bool {
        !self.regs.is_empty()
    }

    /// GC のあと: 回収されたオブザーバーの登録を消す
    pub(crate) fn sweep(&mut self, mut marked: impl FnMut(Value) -> bool) {
        if !self.regs.is_empty() {
            self.regs.retain(|r| marked(r.observer));
        }
    }

    /// ノードを解放したあと: なくなったノードへの登録を消す
    pub(crate) fn forget_dead(&mut self, doc: &engine::Document) {
        if !self.regs.is_empty() {
            self.regs.retain(|r| doc.is_alive(r.target));
        }
    }
}

/// 生きている Range があるか
#[inline]
pub(crate) fn ranges_live(vm: &Vm) -> bool {
    page(vm).mutation.range_hook.is_some()
}

/// Range の境界を直す（0: 取り除いた (親, 位置, ノード) / 1: 入れた (親, 位置, 個数) /
/// 2: 文字を置き換えた (ノード, offset, count, 新しい長さ) / 3: splitText (ノード, offset, 新ノード) / 4: normalize の併合 (ノード, 併合される側, 長さ)）
pub(crate) fn range_event(vm: &mut Vm, kind: i32, a: Option<NodeId>, b: Value, c: Value, d: Value) {
    let Some(f) = page(vm).mutation.range_hook else { return };
    let base = vm.roots.len();
    vm.roots.extend([b, c, d]);
    let a = wrap_opt(vm, a);
    vm.roots.push(a);
    let r = vm.call(f, Value::UNDEFINED, &[Value::smi(kind), a, b, c, d]);
    vm.roots.truncate(base);
    if let Err(e) = r {
        crate::events::report_exception(vm, e);
    }
}

pub(crate) fn range_event_nodes(vm: &mut Vm, kind: i32, a: NodeId, b: i32, c: NodeId) {
    let w = wrap(vm, c);
    vm.roots.push(w);
    range_event(vm, kind, Some(a), Value::smi(b), w, Value::UNDEFINED);
    vm.roots.pop();
}

fn set_range_hook(vm: &mut Vm, _this: Value, args: &[Value]) -> R<Value> {
    let f = arg(args, 0);
    vm.persistent.push(f);
    page(vm).mutation.range_hook = Some(f);
    Ok(Value::UNDEFINED)
}

pub(crate) fn register_range_hook(vm: &mut Vm, n: Value) {
    method(vm, n, "setRangeHook", 1, set_range_hook);
}

/// 記録する必要があるか（登録が 1 つもなければ、呼ぶ側は古い値などを集めなくてよい）
#[inline]
pub(crate) fn active(vm: &Vm) -> bool {
    let s = &page(vm).mutation;
    !s.regs.is_empty() && s.quiet == 0
}

/// この間の変更は記録しない（終わりに `resume` を呼ぶ）
pub(crate) fn pause(vm: &Vm) {
    page(vm).mutation.quiet += 1;
}

pub(crate) fn resume(vm: &Vm) {
    page(vm).mutation.quiet -= 1;
}

/// target への kind の変更を見ているオブザーバー（重複なし）と、古い値が要るか
fn interested(vm: &Vm, target: NodeId, kind: u8, old_flag: u8, attr: Option<&str>) -> Vec<(Value, bool)> {
    let p = page(vm);
    let mut out: Vec<(Value, bool)> = Vec::new();
    let mut n = Some(target);
    while let Some(a) = n {
        for r in p.mutation.regs.iter() {
            if r.target != a || r.flags & kind == 0 || (a != target && r.flags & SUBTREE == 0) {
                continue;
            }
            if let (Some(name), Some(f)) = (attr, &r.filter) {
                if !f.iter().any(|x| x == name) {
                    continue;
                }
            }
            let old = r.flags & old_flag != 0;
            match out.iter_mut().find(|(o, _)| *o == r.observer) {
                Some(e) => e.1 |= old,
                None => out.push((r.observer, old)),
            }
        }
        n = p.doc.parent(a);
    }
    out
}

fn node_list(vm: &mut Vm, target: NodeId, nodes: &[NodeId]) -> Value {
    if nodes.is_empty() {
        return Value::UNDEFINED; // JS 側で、読まれたときに空のリストを作る
    }
    lists::new_list(vm, target, Kind::Static, nodes.to_vec(), false)
}

/// オブザーバーごとに JS の record を呼ぶ。args[0] はオブザーバー、最後は古い値で、ここで埋める
fn deliver(vm: &mut Vm, who: Vec<(Value, bool)>, args: &mut [Value], old: Value) {
    let Some(f) = page(vm).mutation.record else { return };
    let base = vm.roots.len();
    vm.roots.extend(who.iter().map(|w| w.0));
    vm.roots.extend(args.iter().copied());
    vm.roots.push(old);
    let last = args.len() - 1;
    for (o, want_old) in who {
        args[0] = o;
        args[last] = if want_old { old } else { Value::NULL };
        if let Err(e) = vm.call(f, Value::UNDEFINED, args) {
            crate::events::report_exception(vm, e);
        }
    }
    vm.roots.truncate(base);
}

/// 子が増えた・減った（変更のあとで呼ぶ）
pub(crate) fn child_list(vm: &mut Vm, target: NodeId, added: &[NodeId], removed: &[NodeId], prev: Option<NodeId>, next: Option<NodeId>) {
    if !active(vm) || (added.is_empty() && removed.is_empty()) {
        return;
    }
    let who = interested(vm, target, CHILD_LIST, 0, None);
    if who.is_empty() {
        return;
    }
    let base = vm.roots.len();
    vm.roots.extend(who.iter().map(|w| w.0));
    let t = wrap(vm, target);
    vm.roots.push(t);
    let a = node_list(vm, target, added);
    vm.roots.push(a);
    let r = node_list(vm, target, removed);
    vm.roots.push(r);
    let p = wrap_opt(vm, prev);
    vm.roots.push(p);
    let n = wrap_opt(vm, next);
    vm.roots.push(n);
    let ty = vm.intern_str("childList");
    let mut args = [Value::UNDEFINED, ty, t, a, r, p, n, Value::NULL, Value::NULL];
    deliver(vm, who, &mut args, Value::NULL);
    vm.roots.truncate(base);
}

/// 属性が変わった（変更のあとで呼ぶ）。old は変更前の値（なかったら None）
pub(crate) fn attribute(vm: &mut Vm, el: NodeId, name: &str, old: Option<&str>) {
    if !active(vm) {
        return;
    }
    let who = interested(vm, el, ATTRIBUTES, ATTRIBUTE_OLD, Some(name));
    if who.is_empty() {
        return;
    }
    let base = vm.roots.len();
    vm.roots.extend(who.iter().map(|w| w.0));
    let t = wrap(vm, el);
    vm.roots.push(t);
    let k = js_str(vm, name);
    vm.roots.push(k);
    let o = js_str_opt(vm, old);
    let ty = vm.intern_str("attributes");
    let mut args = [Value::UNDEFINED, ty, t, Value::UNDEFINED, Value::UNDEFINED, Value::NULL, Value::NULL, k, Value::NULL];
    deliver(vm, who, &mut args, o);
    vm.roots.truncate(base);
}

/// テキストが変わった（変更のあとで呼ぶ）
pub(crate) fn char_data(vm: &mut Vm, n: NodeId, old: &str) {
    if !active(vm) {
        return;
    }
    let who = interested(vm, n, CHARACTER_DATA, CHARACTER_OLD, None);
    if who.is_empty() {
        return;
    }
    let base = vm.roots.len();
    vm.roots.extend(who.iter().map(|w| w.0));
    let t = wrap(vm, n);
    vm.roots.push(t);
    let o = js_str(vm, old);
    let ty = vm.intern_str("characterData");
    let mut args = [Value::UNDEFINED, ty, t, Value::UNDEFINED, Value::UNDEFINED, Value::NULL, Value::NULL, Value::NULL, Value::NULL];
    deliver(vm, who, &mut args, o);
    vm.roots.truncate(base);
}

// ---- JS から ----

fn observe(vm: &mut Vm, _this: Value, args: &[Value]) -> R<Value> {
    let observer = arg(args, 0);
    let Some(target) = node_of(vm, arg(args, 1)) else { return Ok(Value::UNDEFINED) };
    let flags = vm.to_number(arg(args, 2))? as u8;
    let f = arg(args, 3);
    let filter = if vm.is_array(f) {
        let mut v = Vec::new();
        for x in vm.array_values(f) {
            v.push(vm.to_rust_string(x)?);
        }
        Some(v)
    } else {
        None
    };
    let s = &mut page(vm).mutation;
    match s.regs.iter_mut().find(|r| r.observer == observer && r.target == target) {
        Some(r) => {
            r.flags = flags;
            r.filter = filter;
        }
        None => s.regs.push(Reg { observer, target, flags, filter }),
    }
    Ok(Value::UNDEFINED)
}

fn disconnect(vm: &mut Vm, _this: Value, args: &[Value]) -> R<Value> {
    let observer = arg(args, 0);
    page(vm).mutation.regs.retain(|r| r.observer != observer);
    Ok(Value::UNDEFINED)
}

fn empty_list(vm: &mut Vm, _this: Value, _: &[Value]) -> R<Value> {
    let root = page(vm).doc.root();
    Ok(lists::new_list(vm, root, Kind::Static, Vec::new(), false))
}

fn set_record(vm: &mut Vm, _this: Value, args: &[Value]) -> R<Value> {
    let f = arg(args, 0);
    vm.persistent.push(f);
    page(vm).mutation.record = Some(f);
    let q = arg(args, 1);
    vm.persistent.push(q);
    page(vm).mutation.queue = Some(q);
    Ok(Value::UNDEFINED)
}

/// 配るマイクロタスク（MutationObserver と slotchange で共用）を予約する
pub(crate) fn queue_microtask(vm: &mut Vm) {
    if let Some(f) = page(vm).mutation.queue {
        if let Err(e) = vm.call(f, Value::UNDEFINED, &[]) {
            crate::events::report_exception(vm, e);
        }
    }
}

fn take_slots(vm: &mut Vm, _this: Value, _: &[Value]) -> R<Value> {
    Ok(crate::shadow::take_slots(vm))
}

fn fire_slots(vm: &mut Vm, _this: Value, args: &[Value]) -> R<Value> {
    crate::shadow::fire_slots(vm, arg(args, 0));
    Ok(Value::UNDEFINED)
}

const SETUP: &str = r#"(function (N) {
  'use strict';
  const KEY = {};
  const pending = new Set();
  let scheduled = false, serial = 0;
  const E = "Failed to execute 'observe' on 'MutationObserver': ";

  class MutationRecord {
    #t; #g; #a; #r; #p; #n; #k; #o;
    constructor(key, t, g, a, r, p, n, k, o) {
      if (key !== KEY) throw new TypeError('Illegal constructor');
      this.#t = t; this.#g = g; this.#a = a; this.#r = r; this.#p = p; this.#n = n; this.#k = k; this.#o = o;
    }
    get type() { return this.#t; }
    get target() { return this.#g; }
    get addedNodes() { return this.#a ??= N.emptyList(); }
    get removedNodes() { return this.#r ??= N.emptyList(); }
    get previousSibling() { return this.#p; }
    get nextSibling() { return this.#n; }
    get attributeName() { return this.#k; }
    get attributeNamespace() { return null; }
    get oldValue() { return this.#o; }
  }
  Object.defineProperty(MutationRecord.prototype, Symbol.toStringTag, { value: 'MutationRecord', configurable: true });

  class MutationObserver {
    #cb; #q = []; #id = ++serial;
    constructor(callback) {
      if (typeof callback !== 'function') throw new TypeError("Failed to construct 'MutationObserver': parameter 1 is not of type 'Function'.");
      this.#cb = callback;
    }
    observe(target, options) {
      if (!(target instanceof Node)) throw new TypeError(E + "parameter 1 is not of type 'Node'.");
      const o = options === undefined || options === null ? {} : options;
      const childList = !!o.childList, subtree = !!o.subtree;
      let attributes = o.attributes, characterData = o.characterData;
      const aov = o.attributeOldValue, cov = o.characterDataOldValue, filter = o.attributeFilter;
      if ((aov !== undefined || filter !== undefined) && attributes === undefined) attributes = true;
      if (cov !== undefined && characterData === undefined) characterData = true;
      if (!childList && !attributes && !characterData) throw new TypeError(E + "The options object must set at least one of 'attributes', 'characterData', or 'childList' to true.");
      if (aov && !attributes) throw new TypeError(E + "The options object may only set 'attributeOldValue' to true when 'attributes' is true or not present.");
      if (filter !== undefined && !attributes) throw new TypeError(E + "The options object may only set 'attributeFilter' when 'attributes' is true or not present.");
      if (cov && !characterData) throw new TypeError(E + "The options object may only set 'characterDataOldValue' to true when 'characterData' is true or not present.");
      const flags = (childList ? 1 : 0) | (attributes ? 2 : 0) | (characterData ? 4 : 0) | (subtree ? 8 : 0) | (aov ? 16 : 0) | (cov ? 32 : 0);
      N.observe(this, target, flags, filter === undefined ? null : Array.from(filter, String));
    }
    disconnect() {
      N.disconnect(this);
      this.#q.length = 0;
      pending.delete(this);
    }
    takeRecords() { return this.#q.splice(0); }
    static _record(o, t, g, a, r, p, n, k, old) {
      o.#q.push(new MutationRecord(KEY, t, g, a, r, p, n, k, old));
      pending.add(o);
      queue();
    }
    static _flush(o) {
      const rs = o.#q.splice(0);
      if (rs.length) o.#cb.call(o, rs, o);
    }
    static _id(o) { return o.#id; }
  }
  Object.defineProperty(MutationObserver.prototype, Symbol.toStringTag, { value: 'MutationObserver', configurable: true });
  const record = MutationObserver._record, flushOne = MutationObserver._flush, idOf = MutationObserver._id;
  delete MutationObserver._record; delete MutationObserver._flush; delete MutationObserver._id;

  function queue() {
    if (!scheduled) {
      scheduled = true;
      queueMicrotask(flush);
    }
  }

  // DOM の「mutation observer microtask」: オブザーバーに配ってから slotchange を出す
  function flush() {
    scheduled = false;
    const slots = N.takeSlots();
    const list = Array.from(pending).sort((a, b) => idOf(a) - idOf(b));
    pending.clear();
    for (const o of list) {
      try { flushOne(o); } catch (e) { N.report(e); }
    }
    if (slots !== undefined) N.fireSlots(slots);
  }

  N.setRecord(record, queue);
  for (const [n, v] of [['MutationObserver', MutationObserver], ['WebKitMutationObserver', MutationObserver], ['MutationRecord', MutationRecord]]) {
    Object.defineProperty(globalThis, n, { value: v, writable: true, configurable: true, enumerable: false });
  }
})"#;

fn report(vm: &mut Vm, _this: Value, args: &[Value]) -> R<Value> {
    crate::events::report_exception(vm, arg(args, 0));
    Ok(Value::UNDEFINED)
}

pub(crate) fn init(vm: &mut Vm) {
    let n = vm.new_plain();
    vm.roots.push(n);
    method(vm, n, "observe", 4, observe);
    method(vm, n, "disconnect", 1, disconnect);
    method(vm, n, "emptyList", 0, empty_list);
    method(vm, n, "setRecord", 2, set_record);
    method(vm, n, "takeSlots", 0, take_slots);
    method(vm, n, "fireSlots", 1, fire_slots);
    method(vm, n, "report", 1, report);
    let r = match vm.eval_script(SETUP, "dom-mutation") {
        Ok(f) => {
            vm.roots.push(f);
            let r = vm.call(f, Value::UNDEFINED, &[n]).map(|_| ()).map_err(|e| vm.error_text(e));
            vm.roots.pop();
            r
        }
        Err(e) => Err(e),
    };
    if let Err(e) = r {
        page(vm).embedder.console(2, &alloc::format!("dom mutation: {}", e));
    }
    vm.roots.pop();
}
