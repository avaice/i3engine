//! iframe。中の文書は別の Page（別の Vm）で動き、ここは読み込みの印と、フレームの間の知らせを持つ
//!
//! JS から見える所（contentWindow・parent・postMessage）は prelude の js/frame.js が作る。
//! 中の文書は、出どころが同じでも、別の出どころのものとして扱う

use alloc::collections::{BTreeMap, BTreeSet};
use alloc::string::String;
use alloc::vec::Vec;

use engine::{NodeId, names};
use i3engine_js::builtins::{self, arg};
use i3engine_js::{R, Value, Vm};

use crate::page;
use crate::security::Sandbox;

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

#[derive(Default)]
pub(crate) struct State {
    hook: Option<Value>,
    /// 読み込みの途中の iframe（文書の load を待たせる）
    loading: BTreeSet<u32>,
    /// 空の iframe の、スクリプトが触っている文書
    blanks: BTreeMap<u32, NodeId>,
    inner: bool,
    /// iframe の中なら、一番上の文書の出どころ
    top: Option<String>,
    /// window.open で場所だけ取り、まだ URL の決まっていない新しいウィンドウの数
    reserved: u32,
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

/// この文書から新しいウィンドウを開いてよいか。sandbox を引き継いで開くことはできないので、抜けてよいときだけ開く
fn may_open(vm: &Vm) -> bool {
    let sandbox = page(vm).security.sandbox;
    !sandbox.blocks(Sandbox::POPUPS) && !sandbox.blocks(Sandbox::ESCAPE)
}

/// リンクの行き先を新しいウィンドウで開く。利用者の操作でなければ開かない
pub(crate) fn follow(vm: &mut Vm, url: &str, referrer: bool, trusted: bool) {
    if may_open(vm) && (trusted || crate::input::consume(vm)) {
        page(vm).embedder.open_window(url, referrer);
    }
}

/// N.openWindow(URL, referrer, 場所を取ってあるか) → 開いたか。URL が空なら、場所だけ取る
fn open(vm: &mut Vm, _this: Value, args: &[Value]) -> R<Value> {
    let url = vm.to_rust(arg(args, 0));
    let reserved = vm.to_boolean(arg(args, 2));
    if !page(vm).embedder.has_windows() || !may_open(vm) || !(url.is_empty() || opens(&url)) {
        return Ok(Value::FALSE);
    }
    let ready = if reserved { page(vm).frames.reserved > 0 } else { crate::input::consume(vm) };
    if !ready {
        page(vm).embedder.console(1, "Blocked opening a new window: a user gesture is required.");
        return Ok(Value::FALSE);
    }
    if reserved {
        page(vm).frames.reserved -= 1;
    }
    if url.is_empty() {
        page(vm).frames.reserved += 1;
    } else {
        let referrer = vm.to_boolean(arg(args, 1));
        page(vm).embedder.open_window(&url, referrer);
    }
    Ok(Value::TRUE)
}

/// 新しいウィンドウで開ける URL か
pub(crate) fn opens(url: &str) -> bool {
    url.starts_with("http:") || url.starts_with("https:")
}

/// N.frameNamed(名前) → その名前の iframe
fn named(vm: &mut Vm, _this: Value, args: &[Value]) -> R<Value> {
    let name = vm.to_rust(arg(args, 0));
    let found = list(vm).into_iter().find(|&n| page(vm).doc.attr(n, names::NAME) == Some(name.as_str()));
    Ok(found.map_or(Value::UNDEFINED, |n| crate::binding::wrap(vm, n)))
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
    builtins::method(vm, n, "frameNamed", 1, named);
    builtins::method(vm, n, "openWindow", 3, open);
}
