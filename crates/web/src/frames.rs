//! iframe。中の文書は別の Page（別の Vm）で動き、ここは読み込みの印と、フレームの間の知らせを持つ
//!
//! JS から見える所（contentWindow・parent・postMessage）は prelude の js/frame.js が作る。
//! 出どころが同じ文書のオブジェクトは、js/remote.js が Proxy で見せる。相手の Vm は Link で指し、出どころはここで確かめる

use alloc::collections::{BTreeMap, BTreeSet};
use alloc::rc::Rc;
use alloc::string::String;
use alloc::vec::Vec;
use core::cell::Cell;
use core::sync::atomic::{AtomicU32, Ordering};

use engine::{NodeId, names};
use i3engine_js::builtins::{self, arg};
use i3engine_js::{R, Value, Vm};

use crate::page;

/// 知らせの相手。iframe の番号のほかに、親と一番上
pub const PARENT: u32 = u32::MAX;
pub const TOP: u32 = u32::MAX - 1;
/// 新しいタブ（target=_blank など）の代わりに、一番上に出す移動の相手
pub const POPUP: u32 = u32::MAX - 2;
/// Worker への知らせの相手は WORKER + Worker の番号
pub const WORKER: u32 = 0x4000_0000;

/// フレームの間の知らせ（postMessage と、MessagePort を通したもの）
#[derive(Clone, Default, Debug)]
pub struct Packet {
    /// 値を文字にしたもの（frame.js の pack）
    pub data: String,
    /// 出した側の出どころ
    pub origin: String,
    /// 届いてよい出どころ（* ならどこでも）
    pub to: String,
    /// MessagePort の番号（0 なら window へ）
    pub port: u32,
}

/// 別の Page の Vm を指すもの。Page が捨てられたら、何も指さなくなる
#[derive(Clone)]
pub struct Link {
    vm: Rc<Cell<*mut Vm>>,
    serial: u32,
}

impl Link {
    /// 同じスレッドの Vm なので、呼び出しの間は動かず、捨てられもしない
    #[allow(clippy::mut_from_ref)]
    fn vm(&self) -> Option<&mut Vm> {
        unsafe { self.vm.get().as_mut() }
    }
}

/// この Page の Link。Page と一緒に捨てる
struct Anchor(Link);

impl Drop for Anchor {
    fn drop(&mut self) {
        self.0.vm.set(core::ptr::null_mut());
    }
}

#[derive(Default)]
pub(crate) struct State {
    anchor: Option<Anchor>,
    /// 中を出している iframe → 中の文書
    children: BTreeMap<u32, Link>,
    /// 外の文書と、その中の、この文書を出している iframe
    parent: Option<(Link, NodeId)>,
    /// 呼んだ相手。こちらの microtask を回し終えたあとで、相手の microtask も回す
    called: Vec<Link>,
    settling: bool,
    hook: Option<Value>,
    /// 読み込みの途中の iframe（文書の load を待たせる）
    loading: BTreeSet<u32>,
    /// 空の iframe の、スクリプトが触っている文書
    blanks: BTreeMap<u32, NodeId>,
    inner: bool,
    /// iframe の中なら、一番上の文書の出どころ
    top: Option<String>,
}

impl State {
    /// iframe の中の文書か
    pub(crate) fn inner(&self) -> bool {
        self.inner
    }

    pub(crate) fn top(&self) -> Option<&str> {
        self.top.as_deref()
    }
}

/// 文書の木が変わるたびに変わる番号
pub fn version(vm: &Vm) -> u32 {
    page(vm).dom_version
}

/// まだ読み込んでいる iframe があるか
pub(crate) fn delays_load(vm: &Vm) -> bool {
    !page(vm).frames.loading.is_empty()
}

/// 文書の iframe（書いてある順）
pub fn list(vm: &Vm) -> Vec<NodeId> {
    let doc = &page(vm).doc;
    if doc.has_shadows() {
        return crate::shadow::elements_including(doc, doc.root()).into_iter().filter(|&n| doc.is_html(n, names::IFRAME)).collect();
    }
    doc.descendants(doc.root()).filter(|&n| doc.is_html(n, names::IFRAME)).collect()
}

/// iframe に出すもの
#[derive(Clone, PartialEq, Debug)]
pub enum Source {
    /// about:blank など、何も出さないもの
    Blank,
    /// 空の iframe に、スクリプトが書き込んだもの
    Written(String),
    Srcdoc(String),
    /// 絶対 URL
    Url(String),
}

pub fn source(vm: &Vm, el: NodeId) -> Source {
    let source = source_of(vm, el);
    let p = page(vm);
    if source == Source::Blank
        && let Some(&own) = p.frames.blanks.get(&(el.index() as u32))
        && p.doc.is_alive(own)
    {
        let filled = p.doc.descendants(own).any(|n| p.doc.parent(n).is_some_and(|up| p.doc.is_html(up, names::HEAD) || p.doc.is_html(up, names::BODY)));
        if filled {
            return Source::Written(p.doc.serialize(own, false));
        }
    }
    source
}

fn source_of(vm: &Vm, el: NodeId) -> Source {
    let doc = &page(vm).doc;
    if let Some(text) = doc.attr(el, names::SRCDOC) {
        return Source::Srcdoc(String::from(text));
    }
    let src = doc.attr(el, names::SRC).unwrap_or("").trim();
    if src.is_empty() {
        return Source::Blank;
    }
    let url = crate::reflect::with_base(vm, |base| crate::url::Url::parse(src, base)).map(|url| url.href());
    url.filter(|url| ["http:", "https:", "file:", "data:"].iter().any(|scheme| url.starts_with(scheme))).map_or(Source::Blank, Source::Url)
}

/// iframe の読み込みが始まった
pub fn began(vm: &mut Vm, el: NodeId) {
    if page(vm).scripts.phase() < 3 {
        page(vm).frames.loading.insert(el.index() as u32);
    }
}

/// 読み込みが終わった。load を出す
pub fn loaded(vm: &mut Vm, el: NodeId) {
    vm.note_stack();
    if page(vm).doc.is_alive(el) {
        crate::events::fire(vm, crate::events::Target::Node(el), "load", false, false);
        crate::events::checkpoint(vm);
    }
    gone(vm, el);
}

/// 読み込みの途中で文書から外れた
pub fn gone(vm: &mut Vm, el: NodeId) {
    if page(vm).frames.loading.remove(&(el.index() as u32)) {
        vm.note_stack();
        crate::script::kick(vm);
    }
}

/// この文書を、iframe の中のものにする（スクリプトを動かす前に呼ぶ）。name は window.name、origins は親からの出どころ
pub fn set_parent(vm: &mut Vm, referrer: &str, name: &str, origins: &[String]) {
    page(vm).frames.inner = true;
    page(vm).frames.top = origins.last().cloned();
    let base = vm.roots.len();
    let referrer = vm.new_str(referrer);
    vm.roots.push(referrer);
    let name = vm.new_str(name);
    vm.roots.push(name);
    let origins = vm.new_str(&origins.join("\n"));
    vm.roots.push(origins);
    call(vm, &[Value::smi(0), referrer, name, origins]);
    vm.roots.truncate(base);
}

/// この文書を指すもの。vm は、Page を捨てるまで場所が変わらないこと
pub fn link(vm: &mut Vm) -> Link {
    static NEXT: AtomicU32 = AtomicU32::new(1);
    let ptr: *mut Vm = vm;
    page(vm).frames.anchor.get_or_insert_with(|| Anchor(Link { vm: Rc::new(Cell::new(ptr)), serial: NEXT.fetch_add(1, Ordering::Relaxed) })).0.clone()
}

/// この文書を、parent の iframe el の中に出すものにする（スクリプトを動かす前に呼ぶ）
pub fn connect(vm: &mut Vm, parent: &Link, el: NodeId) {
    let own = link(vm);
    if let Some(outer) = parent.vm() {
        page(outer).frames.children.insert(el.index() as u32, own);
        page(vm).frames.parent = Some((parent.clone(), el));
    }
}

// to（iframe の番号か PARENT）の文書。出どころが違えば None
fn peer(vm: &Vm, to: u32) -> Option<&Link> {
    let state = &page(vm).frames;
    let link = if to == PARENT { &state.parent.as_ref()?.0 } else { state.children.get(&to)? };
    let other = link.vm()?;
    let own = crate::security::origin(vm);
    (own != "null" && own == crate::security::origin(other) && page(vm).security.app == page(other).security.app).then_some(link)
}

/// N.framePeer(iframe か 1) → 中を触ってよい文書の番号。なければ 0
fn peer_serial(vm: &mut Vm, _this: Value, args: &[Value]) -> R<Value> {
    let to = target(vm, arg(args, 0))?;
    Ok(vm.number(peer(vm, to).map_or(0, |link| link.serial) as f64))
}

/// N.frameCall(iframe か 1, 頼むこと) → 答え。触ってよい文書でなければ undefined
fn remote_call(vm: &mut Vm, _this: Value, args: &[Value]) -> R<Value> {
    let to = target(vm, arg(args, 0))?;
    let text = vm.to_rust(arg(args, 1));
    let Some(link) = peer(vm, to).cloned() else { return Ok(Value::UNDEFINED) };
    let from = page(vm).frames.parent.as_ref().filter(|_| to == PARENT).map(|(_, el)| *el);
    let Some(other) = link.vm() else { return Ok(Value::UNDEFINED) };
    let Some(hook) = page(other).frames.hook else { return Ok(Value::UNDEFINED) };
    if !page(vm).frames.called.iter().any(|old| old.serial == link.serial) {
        page(vm).frames.called.push(link.clone());
    }
    // 使えるスタックは、2 つの Vm で合わせて数える
    other.stack_base = other.stack_base.max(vm.stack_base);
    let base = other.roots.len();
    let from = match from {
        Some(el) => crate::binding::wrap(other, el),
        None => Value::smi(1),
    };
    other.roots.push(from);
    let text = other.new_str(&text);
    other.roots.push(text);
    let global = other.global;
    let answer = other.call(hook, global, &[Value::smi(2), from, text]);
    other.roots.truncate(base);
    match answer {
        Ok(answer) if answer != Value::UNDEFINED => {
            let answer = other.to_rust(answer);
            Ok(vm.new_str(&answer))
        }
        Ok(_) => Ok(Value::UNDEFINED),
        Err(_) => Err(vm.range_error("Maximum call stack size exceeded")),
    }
}

/// 呼んだ相手の microtask を回す。回したら true（こちらに足されたかもしれない）
pub(crate) fn settle(vm: &mut Vm) -> bool {
    if page(vm).frames.settling || page(vm).frames.called.is_empty() {
        return false;
    }
    page(vm).frames.settling = true;
    for link in core::mem::take(&mut page(vm).frames.called) {
        if let Some(other) = link.vm()
            && !page(other).frames.settling
        {
            other.note_stack();
            crate::events::checkpoint(other);
        }
    }
    page(vm).frames.settling = false;
    true
}

/// 知らせが届いた。from は出した iframe（None なら親から、Some(None) なら分からない）
pub fn message(vm: &mut Vm, from: Option<Option<NodeId>>, packet: &Packet) {
    // 届いてよい出どころの検査。受け取る側のスクリプトには任せない
    let own = crate::security::origin(vm);
    if packet.port == 0 && packet.to != "*" && (packet.to != own || own == "null" && !page(vm).security.app) {
        page(vm).embedder.console(2, &alloc::format!("Failed to execute 'postMessage' on 'DOMWindow': The target origin provided ('{}') does not match the recipient window's origin ('{}').", packet.to, own));
        return;
    }
    let base = vm.roots.len();
    let from = match from {
        None => Value::smi(1),
        Some(None) => Value::NULL,
        Some(Some(el)) if page(vm).doc.is_alive(el) => crate::binding::wrap(vm, el),
        _ => return,
    };
    vm.roots.push(from);
    let mut args = alloc::vec![Value::smi(1), from];
    for text in [&packet.data, &packet.origin, &packet.to] {
        let v = vm.new_str(text);
        vm.roots.push(v);
        args.push(v);
    }
    args.push(vm.number(packet.port as f64));
    call(vm, &args);
    vm.roots.truncate(base);
}

/// Worker からの、MessagePort を通した知らせ
pub fn message_worker(vm: &mut Vm, id: u32, packet: &Packet) {
    let base = vm.roots.len();
    let mut args = alloc::vec![Value::smi(1), Value::smi(1000 + id as i32)];
    for text in [&packet.data, &packet.origin, &packet.to] {
        let v = vm.new_str(text);
        vm.roots.push(v);
        args.push(v);
    }
    args.push(vm.number(packet.port as f64));
    call(vm, &args);
    vm.roots.truncate(base);
}

fn call(vm: &mut Vm, args: &[Value]) {
    let Some(hook) = page(vm).frames.hook else { return };
    crate::window::call_callback(vm, hook, args);
    crate::events::checkpoint(vm);
}

fn set_hook(vm: &mut Vm, _this: Value, args: &[Value]) -> R<Value> {
    let f = arg(args, 0);
    vm.persistent.push(f);
    page(vm).frames.hook = Some(f);
    Ok(Value::UNDEFINED)
}

fn supported(vm: &mut Vm, _this: Value, _args: &[Value]) -> R<Value> {
    Ok(Value::bool(page(vm).embedder.has_frames()))
}

fn target(vm: &mut Vm, v: Value) -> R<u32> {
    if v.is_smi() {
        let n = v.as_smi();
        return Ok(if n == 1 { PARENT } else if n >= 1000 { WORKER + (n - 1000) as u32 } else { TOP });
    }
    Ok(crate::binding::this_node(vm, v)?.index() as u32)
}

/// N.framePost(相手, 値, 出どころ, 届いてよい出どころ, ポート)。相手は iframe か、1（親）・2（一番上）
fn post(vm: &mut Vm, _this: Value, args: &[Value]) -> R<Value> {
    let to = target(vm, arg(args, 0))?;
    let packet = Packet { data: vm.to_rust(arg(args, 1)), origin: crate::security::origin(vm), to: vm.to_rust(arg(args, 3)), port: vm.to_number(arg(args, 4))? as u32 };
    page(vm).embedder.frame_post(to, packet);
    Ok(Value::UNDEFINED)
}

/// N.frameNav(iframe, URL)
fn nav(vm: &mut Vm, _this: Value, args: &[Value]) -> R<Value> {
    let to = target(vm, arg(args, 0))?;
    let url = vm.to_rust(arg(args, 1));
    page(vm).embedder.frame_navigate(to, &url);
    Ok(Value::UNDEFINED)
}

fn at(vm: &mut Vm, _this: Value, args: &[Value]) -> R<Value> {
    let i = vm.to_number(arg(args, 0))?;
    let list = list(vm);
    if i < 0.0 {
        return Ok(Value::smi(list.len() as i32));
    }
    Ok(list.get(i as usize).map_or(Value::UNDEFINED, |&n| crate::binding::wrap(vm, n)))
}

/// N.frameBlank(iframe) → 中が外と同じ出どころの空の文書か
fn blank(vm: &mut Vm, _this: Value, args: &[Value]) -> R<Value> {
    let el = crate::binding::this_node(vm, arg(args, 0))?;
    let shared = page(vm).doc.attr(el, names::SANDBOX).is_none_or(|v| v.split_ascii_whitespace().any(|word| word.eq_ignore_ascii_case("allow-same-origin")));
    Ok(Value::bool(shared && source_of(vm, el) == Source::Blank))
}

/// N.frameDoc(iframe, 文書か null)
fn set_doc(vm: &mut Vm, _this: Value, args: &[Value]) -> R<Value> {
    let el = crate::binding::this_node(vm, arg(args, 0))?.index() as u32;
    if arg(args, 1) == Value::NULL {
        page(vm).frames.blanks.remove(&el);
    } else {
        let doc = crate::binding::this_node(vm, arg(args, 1))?;
        page(vm).frames.blanks.insert(el, doc);
    }
    Ok(Value::UNDEFINED)
}

/// iframe の contentWindow
pub(crate) fn window_of(vm: &mut Vm, el: NodeId) -> R<Value> {
    let w = crate::binding::wrap(vm, el);
    let k = vm.key_from_str("contentWindow");
    vm.get(w, k, w)
}

pub(crate) fn natives(vm: &mut Vm, n: Value) {
    builtins::method(vm, n, "setFrameHook", 1, set_hook);
    builtins::method(vm, n, "hasFrames", 0, supported);
    builtins::method(vm, n, "framePost", 5, post);
    builtins::method(vm, n, "frameNav", 2, nav);
    builtins::method(vm, n, "frameAt", 1, at);
    builtins::method(vm, n, "frameBlank", 1, blank);
    builtins::method(vm, n, "frameDoc", 2, set_doc);
    builtins::method(vm, n, "framePeer", 1, peer_serial);
    builtins::method(vm, n, "frameCall", 2, remote_call);
}
