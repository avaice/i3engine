//! window（global）・タイマー・requestAnimationFrame・performance

use alloc::collections::BTreeMap;
use alloc::string::String;
use alloc::vec::Vec;

use engine::{Document, NodeId, NodeKind, Namespace, names};

use i3engine_js::builtins::{self, arg};
use i3engine_js::shape::{CONFIGURABLE, ENUMERABLE, WRITABLE};
use i3engine_js::{R, Value, Vm};

use crate::binding::{iface, proto, wrap};
use crate::exotic::{self, Handlers, HOST_NAMED_GETTER, HOST_UNENUMERABLE_NAMES};
use crate::lists::{self, Kind};
use crate::page;

pub(crate) struct Timer {
    pub id: u32,
    pub due: f64,
    /// setInterval の間隔
    pub interval: Option<f64>,
    pub callback: Value,
    pub args: Vec<Value>,
    /// ブラウザー自身のタスク（clearTimeout で消せない）
    pub internal: bool,
}

const TAG_WINPROPS: i32 = 50;

/// 名前 → その名前の要素（木の順）と、名前の並び
#[derive(Default)]
pub(crate) struct NamedCache {
    version: u32,
    valid: bool,
    order: Vec<String>,
    map: BTreeMap<String, Vec<NodeId>>,
}

/// name の属性が名前になる要素（HTML の named objects）
fn name_counts(doc: &Document, n: NodeId) -> bool {
    doc.namespace(n) == Namespace::Html && [names::EMBED, names::FORM, names::IMG, names::OBJECT].iter().any(|&a| doc.tag(n) == a)
}

pub(crate) fn named_by(doc: &Document, n: NodeId, name: &str) -> bool {
    if name.is_empty() {
        return false;
    }
    doc.attr(n, names::ID) == Some(name) || (name_counts(doc, n) && doc.attr(n, names::NAME) == Some(name))
}

fn named_refresh(vm: &Vm) {
    let p = page(vm);
    if p.win_named.valid && p.win_named.version == p.dom_version {
        return;
    }
    let c = &mut p.win_named;
    c.valid = true;
    c.version = p.dom_version;
    c.order.clear();
    c.map.clear();
    let frames = p.embedder.has_frames();
    let doc = &p.doc;
    let root = doc.root();
    for n in doc.descendants(root) {
        if n == root || doc.kind(n) != NodeKind::Element {
            continue;
        }
        let id = doc.attr(n, names::ID).filter(|v| !v.is_empty());
        let nm = if name_counts(doc, n) || frames && doc.is_html(n, names::IFRAME) { doc.attr(n, names::NAME).filter(|v| !v.is_empty() && Some(*v) != id) } else { None };
        for v in id.into_iter().chain(nm) {
            match c.map.get_mut(v) {
                Some(l) => l.push(n),
                None => {
                    c.order.push(String::from(v));
                    c.map.insert(String::from(v), alloc::vec![n]);
                }
            }
        }
    }
}

fn win_get(vm: &mut Vm, _: Value, key: Value) -> R<Option<Value>> {
    if key.is_smi() && key.as_smi() >= 0 && page(vm).embedder.has_frames() {
        return match crate::frames::list(vm).get(key.as_smi() as usize) {
            Some(&el) => crate::frames::window_of(vm, el).map(Some),
            None => Ok(None),
        };
    }
    if !vm.is_string(key) {
        return Ok(None);
    }
    let name = vm.to_rust(key);
    if name.is_empty() {
        return Ok(None);
    }
    let frames = page(vm).embedder.has_frames();
    let root = page(vm).doc.root();
    let items = page(vm).doc.elements_named(root, &name, |doc, n| named_by(doc, n, &name) || frames && doc.is_html(n, names::IFRAME) && doc.attr(n, names::NAME) == Some(&*name));
    if items.is_empty() {
        return Ok(None);
    }
    let frame = items.iter().copied().find(|&n| page(vm).doc.is_html(n, names::IFRAME) && page(vm).doc.attr(n, names::NAME) == Some(&*name));
    if let Some(el) = frame.filter(|_| page(vm).embedder.has_frames()) {
        return crate::frames::window_of(vm, el).map(Some);
    }
    if items.len() == 1 {
        return Ok(Some(wrap(vm, items[0])));
    }
    Ok(Some(lists::new_list(vm, root, Kind::WindowNamed(name), items, true)))
}

fn win_set(_: &mut Vm, _: Value, _: Value, _: Value) -> R<bool> {
    Ok(false)
}

fn win_delete(_: &mut Vm, _: Value, _: Value) -> R<Option<bool>> {
    Ok(None)
}

fn win_keys(vm: &mut Vm, _: Value, out: &mut Vec<Value>) -> R<()> {
    named_refresh(vm);
    let names: Vec<String> = page(vm).win_named.order.clone();
    for n in names {
        let k = vm.new_str(&n);
        vm.roots.push(k);
        out.push(k);
    }
    Ok(())
}

pub(crate) fn init(vm: &mut Vm) {
    let g = vm.global;
    let wp = proto(vm, iface::WINDOW);
    // Window.prototype と EventTarget.prototype の間に named properties object を置く
    exotic::register(vm, TAG_WINPROPS, Handlers { get: win_get, set: win_set, delete: win_delete, keys: win_keys, caps: |_, _| HOST_NAMED_GETTER | HOST_UNENUMERABLE_NAMES | i3engine_js::vm::HOST_NAMED_PROPERTIES_OBJECT });
    {
        let et = proto(vm, iface::EVENT_TARGET);
        let shape = vm.exotic_shape(et, 1);
        let np = vm.new_object(shape);
        vm.set_fixed(np, 0, vm.host_value(TAG_WINPROPS));
        vm.mark_prototype(np);
        vm.persistent.push(np);
        let _ = vm.set_prototype_of(wp, np);
    }
    let _ = vm.set_prototype_of(g, wp);
    for name in ["window", "self", "frames", "parent", "top"] {
        let window = vm.intr.global_this;
        vm.put_str(g, name, window, WRITABLE | CONFIGURABLE | ENUMERABLE);
    }
    let root = page(vm).doc.root();
    let d = wrap(vm, root);
    vm.put_str(g, "document", d, ENUMERABLE);

    builtins::method(vm, g, "setTimeout", 1, set_timeout);
    builtins::method(vm, g, "setInterval", 1, set_interval);
    builtins::method(vm, g, "clearTimeout", 1, clear_timer);
    builtins::method(vm, g, "clearInterval", 1, clear_timer);
    builtins::method(vm, g, "requestAnimationFrame", 1, request_animation_frame);
    builtins::method(vm, g, "cancelAnimationFrame", 1, cancel_animation_frame);

    let perf = vm.new_plain();
    builtins::method(vm, perf, "now", 0, performance_now);
    let origin = page(vm).time_origin;
    let ov = vm.number(origin);
    vm.put_str(perf, "timeOrigin", ov, ENUMERABLE);
    vm.put_str(g, "performance", perf, WRITABLE | CONFIGURABLE | ENUMERABLE);
}

fn add_timer(vm: &mut Vm, args: &[Value], repeat: bool) -> R<Value> {
    let mut f = arg(args, 0);
    if !vm.is_callable(f) {
        // 文字列のコードは、その場でコンパイルした関数の代わりに文字列のまま持つ
        let s = vm.to_string(f)?;
        f = s;
    }
    let delay = match arg(args, 1) {
        Value::UNDEFINED => 0.0,
        d => vm.to_int32(d)? as f64,
    };
    let delay = delay.max(0.0);
    let p = page(vm);
    let id = p.next_timer;
    p.next_timer += 1;
    let now = p.embedder.now();
    p.timers.push(Timer {
        id,
        due: now + delay,
        interval: if repeat { Some(delay.max(1.0)) } else { None },
        callback: f,
        args: args.iter().skip(2).copied().collect(),
        internal: false,
    });
    Ok(Value::smi(id as i32))
}

/// ブラウザー自身のタスクを、タイマーの列に入れる
pub(crate) fn queue_task(vm: &mut Vm, callback: Value, args: Vec<Value>) {
    let p = page(vm);
    let id = p.next_timer;
    p.next_timer += 1;
    let due = p.embedder.now();
    p.timers.push(Timer { id, due, interval: None, callback, args, internal: true });
}

fn set_timeout(vm: &mut Vm, _this: Value, args: &[Value]) -> R<Value> {
    add_timer(vm, args, false)
}

fn set_interval(vm: &mut Vm, _this: Value, args: &[Value]) -> R<Value> {
    add_timer(vm, args, true)
}

fn clear_timer(vm: &mut Vm, _this: Value, args: &[Value]) -> R<Value> {
    let id = vm.to_number(arg(args, 0))?;
    page(vm).timers.retain(|t| t.internal || t.id as f64 != id);
    Ok(Value::UNDEFINED)
}

fn request_animation_frame(vm: &mut Vm, _this: Value, args: &[Value]) -> R<Value> {
    let f = arg(args, 0);
    if !vm.is_callable(f) {
        return Err(vm.type_error("Failed to execute 'requestAnimationFrame' on 'Window': The callback provided as parameter 1 is not a function."));
    }
    let p = page(vm);
    let id = p.next_frame;
    p.next_frame += 1;
    p.frame_callbacks.push((id, f));
    Ok(Value::smi(id as i32))
}

fn cancel_animation_frame(vm: &mut Vm, _this: Value, args: &[Value]) -> R<Value> {
    let id = vm.to_number(arg(args, 0))?;
    let p = page(vm);
    p.frame_callbacks.retain(|&(i, _)| i as f64 != id);
    p.frame_running.retain(|&(i, _)| i as f64 != id);
    Ok(Value::UNDEFINED)
}

fn performance_now(vm: &mut Vm, _this: Value, _args: &[Value]) -> R<Value> {
    let p = page(vm);
    let t = p.embedder.now() - p.time_origin;
    Ok(vm.number(t))
}

impl crate::Page {
    /// 次にタイマーが来る時刻（なければ None）。requestAnimationFrame が待っていれば「今」
    pub fn next_deadline(vm: &Vm) -> Option<f64> {
        let p = page(vm);
        let t = p.timers.iter().map(|t| t.due).fold(crate::refresh::deadline(vm), f64::min);
        if !p.frame_callbacks.is_empty() {
            let now = p.embedder.now();
            return Some(t.min(now));
        }
        t.is_finite().then_some(t)
    }

    /// 時刻が来たタイマーを順に実行する（1 つごとにマイクロタスクも）。
    /// タスクが足され続けても描画と通信が進むように、長くなったら残りを次に回す
    pub fn run_timers(vm: &mut Vm) {
        const LIMIT_MS: f64 = 50.0;
        let start = page(vm).embedder.now();
        crate::refresh::run(vm);
        loop {
            crate::dom::housekeeping(vm);
            let now = page(vm).embedder.now();
            let p = page(vm);
            // 時刻が来たもののうち、いちばん早いもの（同じなら先に作ったもの）
            let Some(i) = (0..p.timers.len())
                .filter(|&i| p.timers[i].due <= now)
                .min_by(|&a, &b| p.timers[a].due.total_cmp(&p.timers[b].due).then(p.timers[a].id.cmp(&p.timers[b].id)))
            else {
                return;
            };
            let (f, args) = {
                let t = &mut p.timers[i];
                let r = (t.callback, t.args.clone());
                match t.interval {
                    Some(iv) => t.due = now + iv,
                    None => {
                        p.timers.swap_remove(i);
                    }
                }
                r
            };
            // 実行中に GC が走っても消えないように
            let base = vm.roots.len();
            vm.roots.push(f);
            vm.roots.extend_from_slice(&args);
            call_callback(vm, f, &args);
            vm.roots.truncate(base);
            if page(vm).embedder.now() - start >= LIMIT_MS {
                return;
            }
        }
    }

    /// 描く前の処理: requestAnimationFrame の関数を呼ぶ
    pub fn run_animation_frames(vm: &mut Vm) {
        crate::dom::housekeeping(vm);
        crate::dialog::flush_autofocus(vm);
        let p = page(vm);
        p.frame_running = core::mem::take(&mut p.frame_callbacks);
        let t = p.embedder.now() - p.time_origin;
        let base = vm.roots.len();
        let tv = vm.number(t);
        vm.roots.push(tv);
        while !page(vm).frame_running.is_empty() {
            let (_, f) = page(vm).frame_running.remove(0);
            vm.roots.push(f);
            call_callback(vm, f, &[tv]);
        }
        vm.roots.truncate(base);
    }
}

/// コールバックを呼ぶ。例外は報告して続ける
pub fn call_callback(vm: &mut Vm, f: Value, args: &[Value]) {
    vm.note_stack();
    let r = if vm.is_callable(f) {
        let window = vm.intr.global_this;
        vm.call(f, window, args).map(|_| ())
    } else {
        let code = vm.to_rust(f);
        if !vm.eval_allowed {
            page(vm).embedder.console(2, "Refused to evaluate a string as JavaScript because it violates the document's Content Security Policy.");
            return;
        }
        match vm.compile(&code, "timer") {
            Ok(c) => {
                vm.roots.push(c);
                let r = vm.run_script(c);
                vm.roots.pop();
                r.map(|_| ())
            }
            Err(e) => {
                let url = page(vm).url.clone();
                crate::events::report_error_text(vm, &e, &url);
                Err(Value::UNDEFINED)
            }
        }
    };
    if let Err(e) = r {
        if e != Value::UNDEFINED {
            crate::events::report_exception(vm, e);
        }
    }
    crate::events::checkpoint(vm);
}
