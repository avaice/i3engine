//! iframe。中の文書は別の Page で動き、ここは読み込みの印と、フレームの間の知らせを持つ
//!
//! JS から見える所（contentWindow・parent・postMessage）は prelude の js/frame.js が作る。
//! 出どころが同じ文書は同じ Vm の別の Realm で動き（agent.rs）、中のオブジェクトをそのまま見せる

use alloc::collections::{BTreeMap, BTreeSet};
use alloc::string::String;
use alloc::vec::Vec;

use engine::{NodeId, names};
use i3engine_js::builtins::{self, arg};
use i3engine_js::shape::ObjKind;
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
    /// 同じ Vm の文書を出している iframe → その文書の Realm
    children: BTreeMap<u32, u32>,
    /// 外の文書が同じ Vm にあれば、その Realm と、この文書を出している iframe
    parent: Option<(u32, NodeId)>,
    hook: Option<Value>,
    /// 読み込みの途中の iframe（文書の load を待たせる）
    loading: BTreeSet<u32>,
    /// 空の iframe の、スクリプトが触っている文書
    blanks: BTreeMap<u32, NodeId>,
    inner: bool,
    /// iframe の中なら、親からの出どころ（最後が一番上の文書）
    outer: Vec<String>,
    /// window.open で場所だけ取り、まだ URL の決まっていない新しいウィンドウがある（ためて一度に開けないよう、1 つまで）
    reserved: bool,
}

impl State {
    /// iframe の中の文書か
    pub(crate) fn inner(&self) -> bool {
        self.inner
    }

    pub(crate) fn top(&self) -> Option<&str> {
        self.outer.last().map(String::as_str)
    }

    /// iframe の中なら、親からの出どころ
    pub(crate) fn outer(&self) -> &[String] {
        &self.outer
    }

    /// 出どころが own でない文書の中にあれば、一番上の文書の出どころ
    pub(crate) fn other_origin(&self, own: &str) -> Option<&str> {
        self.top().filter(|_| self.outer.iter().any(|origin| origin != own))
    }
}

/// この文書から新しいウィンドウを開いてよいか。sandbox を引き継いで開くことはできないので、抜けてよいときだけ開く
fn may_open(vm: &Vm) -> bool {
    let sandbox = page(vm).security.sandbox;
    !sandbox.blocks(Sandbox::POPUPS) && !sandbox.blocks(Sandbox::ESCAPE)
}

/// リンクの行き先を新しいウィンドウで開く。利用者の操作でなければ開かない。開いたら、その操作でほかのウィンドウは開けない
pub(crate) fn follow(vm: &mut Vm, url: &str, referrer: bool, trusted: bool) {
    if !may_open(vm) || !(trusted || crate::input::active(vm)) {
        return;
    }
    if page(vm).embedder.allows_windows() {
        crate::input::consume(vm);
        page(vm).embedder.open_window(url, referrer);
    } else if trusted {
        page(vm).embedder.open_in_place(url, referrer);
    }
}

/// N.openWindow(URL, referrer, 場所を取ってあるか) → 開いたか。URL が空なら、場所だけ取る
fn open(vm: &mut Vm, _this: Value, args: &[Value]) -> R<Value> {
    let url = vm.to_rust(arg(args, 0));
    let reserved = vm.to_boolean(arg(args, 2));
    if !page(vm).embedder.has_windows() || !may_open(vm) || !(url.is_empty() || opens(&url)) {
        return Ok(Value::FALSE);
    }
    let ready = if reserved { page(vm).frames.reserved } else { crate::input::consume(vm) };
    if !ready {
        page(vm).embedder.console(1, "Blocked opening a new window: a user gesture is required.");
        return Ok(Value::FALSE);
    }
    if !page(vm).embedder.allows_windows() {
        return Ok(Value::FALSE);
    }
    page(vm).frames.reserved = url.is_empty();
    if !url.is_empty() {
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
    page(vm).frames.outer = origins.to_vec();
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

/// url と context の文書を、この文書と同じ Vm で動かしてよいか。出どころが同じときだけ
pub(crate) fn shares_agent(vm: &Vm, url: &str, context: &crate::security::Context) -> bool {
    let own = crate::security::origin(vm);
    own != "null" && own == context.origin(url) && page(vm).security.app == context.app
}

/// iframe の contentWindow の Proxy
pub(crate) fn window_proxy(vm: &mut Vm, el: NodeId) -> Option<Value> {
    let hook = page(vm).frames.hook?;
    let el = crate::binding::wrap(vm, el);
    let base = vm.roots.len();
    vm.roots.push(el);
    let proxy = vm.call(hook, Value::UNDEFINED, &[Value::smi(2), el]);
    vm.roots.truncate(base);
    // 組み込みを差し替えたページは、別のものを返せる
    proxy.ok().filter(|&proxy| vm.heap_is_object(proxy) && vm.obj_kind(proxy) == ObjKind::Proxy && vm.heap_is_object(vm.fixed(proxy, 0)))
}

/// この文書を、同じ Vm の outer の iframe el の中に出すものにする
pub(crate) fn connect(vm: &mut Vm, outer: u32, el: NodeId) {
    let realm = vm.current_realm();
    page(vm).frames.parent = Some((outer, el));
    let shelf = vm.with_realm(outer, |vm| {
        page(vm).frames.children.insert(el.index() as u32, realm);
        page(vm).storage.shelf.clone()
    });
    page(vm).storage.shelf = shelf;
}

/// この文書を捨てるので、同じ Vm の外と中の文書から外す
pub(crate) fn disconnect(vm: &mut Vm) {
    let realm = vm.current_realm();
    if let Some((outer, el)) = page(vm).frames.parent.take() {
        vm.with_realm(outer, |vm| {
            let children = &mut page(vm).frames.children;
            if children.get(&(el.index() as u32)) == Some(&realm) {
                children.remove(&(el.index() as u32));
            }
        });
    }
    for (_, inner) in core::mem::take(&mut page(vm).frames.children) {
        vm.with_realm(inner, |vm| page(vm).frames.parent = None);
    }
}

/// N.frameDocument(iframe) → 同じ Vm にある、中の文書。なければ undefined
fn document(vm: &mut Vm, _this: Value, args: &[Value]) -> R<Value> {
    let el = crate::binding::this_node(vm, arg(args, 0))?;
    let Some(&inner) = page(vm).frames.children.get(&(el.index() as u32)) else { return Ok(Value::UNDEFINED) };
    Ok(vm.with_realm(inner, |vm| {
        let root = page(vm).doc.root();
        crate::binding::wrap(vm, root)
    }))
}

/// N.frameUp(どれ) → 同じ Vm にある外の文書の、0 この文書を出している iframe、1 window、2 一番上の window。なければ undefined
fn up(vm: &mut Vm, _this: Value, args: &[Value]) -> R<Value> {
    let which = vm.to_number(arg(args, 0))? as u32;
    let Some((outer, el)) = page(vm).frames.parent else { return Ok(Value::UNDEFINED) };
    if which == 0 {
        return Ok(vm.with_realm(outer, |vm| if page(vm).doc.is_alive(el) { crate::binding::wrap(vm, el) } else { Value::NULL }));
    }
    let to = if which == 1 { Some(outer) } else { top_realm(vm) };
    Ok(to.map_or(Value::UNDEFINED, |to| vm.with_realm(to, |vm| vm.intr.global_this)))
}

/// 一番上の文書が同じ Vm にあれば、その Realm。途中に出どころの違う文書があれば None
fn top_realm(vm: &mut Vm) -> Option<u32> {
    let mut at = vm.current_realm();
    loop {
        let (parent, inner) = vm.with_realm(at, |vm| (page(vm).frames.parent, page(vm).frames.inner));
        match parent {
            Some((outer, _)) => at = outer,
            None => return (!inner).then_some(at),
        }
    }
}

/// N.caller() → これを使った prelude の関数を、同じ Vm の別の文書が呼んでいれば、その Realm。自分なら undefined
fn caller(vm: &mut Vm, _this: Value, _args: &[Value]) -> R<Value> {
    let own = vm.current_realm();
    Ok(vm.outer_realm().filter(|&by| by != own && vm.with_realm(by, |vm| !vm.user.is_null() && vm.owner() == by)).map_or(Value::UNDEFINED, |by| Value::smi(by as i32)))
}

fn realm_arg(vm: &mut Vm, v: Value) -> R<u32> {
    let realm = if v.is_smi() { v.as_smi() as u32 } else { u32::MAX };
    if vm.page_realms().any(|r| r == realm) { Ok(realm) } else { Err(vm.type_error("Illegal invocation")) }
}

/// N.callerURL(caller の値) → その文書の URL
fn caller_url(vm: &mut Vm, _this: Value, args: &[Value]) -> R<Value> {
    let by = realm_arg(vm, arg(args, 0))?;
    let url = vm.with_realm(by, |vm| page(vm).url.clone());
    Ok(vm.new_str(&url))
}

/// by の文書から見た、今の文書（iframe か、1 = 親、2 = 一番上）
fn seen_from(vm: &mut Vm, by: u32) -> Option<Value> {
    let own = vm.current_realm();
    match page(vm).frames.parent {
        Some((outer, el)) if outer == by => return Some(vm.with_realm(by, |vm| crate::binding::wrap(vm, el))),
        _ => {}
    }
    vm.with_realm(by, |vm| match page(vm).frames.parent {
        Some((outer, _)) if outer == own => Some(Value::smi(1)),
        _ if top_realm(vm) == Some(own) => Some(Value::smi(2)),
        _ => None,
    })
}

/// N.postFrom(caller の値, postMessage の引数) → 呼んだ文書から出したら true。その文書から直に指せなければ、その window
fn post_from(vm: &mut Vm, _this: Value, args: &[Value]) -> R<Value> {
    let by = realm_arg(vm, arg(args, 0))?;
    let Some(to) = seen_from(vm, by) else { return Ok(vm.with_realm(by, |vm| vm.intr.global_this)) };
    vm.with_realm(by, |vm| {
        let Some(hook) = page(vm).frames.hook else { return Ok(Value::TRUE) };
        let base = vm.roots.len();
        vm.roots.push(to);
        let done = vm.call(hook, Value::UNDEFINED, &[Value::smi(3), to, arg(args, 1)]);
        vm.roots.truncate(base);
        done.map(|_| Value::TRUE)
    })
}

/// N.navFrom(caller の値, URL) → 呼んだ文書がこの文書を移すことにしたら true
fn nav_from(vm: &mut Vm, _this: Value, args: &[Value]) -> R<Value> {
    let by = realm_arg(vm, arg(args, 0))?;
    let url = vm.to_rust(arg(args, 1));
    let Some(to) = seen_from(vm, by) else { return Ok(Value::FALSE) };
    vm.with_realm(by, |vm| {
        let to = target(vm, to)?;
        page(vm).embedder.frame_navigate(to, &url);
        Ok(Value::TRUE)
    })
}

/// この文書の要素にフォーカスが移るので、外の文書のフォーカスも、この文書を出している iframe へ移す。
/// 出どころの違う文書のフォーカスは動かさない
pub(crate) fn claim_focus(vm: &mut Vm) -> R<()> {
    let Some((outer, el)) = page(vm).frames.parent else { return Ok(()) };
    vm.with_realm(outer, |vm| {
        if !page(vm).doc.is_alive(el) {
            return Ok(());
        }
        let base = vm.roots.len();
        let el = crate::binding::wrap(vm, el);
        vm.roots.push(el);
        let focus = i3engine_js::builtins::native(vm, "focus", 0, crate::reflect::focus);
        vm.roots.push(focus);
        // 途中のリスナーで打ち切られたことが残るよう、全体を 1 つの呼び出しにする
        let moved = vm.call(focus, el, &[]);
        vm.roots.truncate(base);
        moved.map(|_| ())
    })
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
    builtins::method(vm, n, "frameDocument", 1, document);
    builtins::method(vm, n, "frameUp", 1, up);
    builtins::method(vm, n, "caller", 0, caller);
    builtins::method(vm, n, "callerURL", 1, caller_url);
    builtins::method(vm, n, "postFrom", 2, post_from);
    builtins::method(vm, n, "navFrom", 2, nav_from);
    builtins::method(vm, n, "frameNamed", 1, named);
    builtins::method(vm, n, "openWindow", 3, open);
}
