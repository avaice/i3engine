//! カスタム要素: customElements（CustomElementRegistry）・HTMLElement のコンストラクタ・反応（reactions）
//!
//! 定義・要素の状態・反応の列は Rust が持つ。引数の検査と whenDefined は下の JS。
//! 反応（アップグレードとライフサイクルのコールバック）は要素ごとの列にため、[CEReactions] の範囲
//! （`begin` / `end`、`scope`）が終わる所でまとめて実行する。dom.rs の通り道は、範囲の外で呼ばれたら
//! 自分で範囲を作る（1 回の変更で終わるネイティブ関数は、JS に戻る前に実行される）。
//! 何回も変更するネイティブ関数は、全体を `scope` で囲む。

use alloc::collections::{BTreeMap, VecDeque};
use alloc::string::String;
use alloc::vec::Vec;

use engine::{Namespace, NodeId, NodeKind};
use i3engine_js::builtins::{arg, method};
use i3engine_js::{R, Value, Vm};

use crate::binding::{iface, js_str, node_of, proto, str_arg, wrap, wrap_with_proto};
use crate::encoding::dom_error;
use crate::{Page, page, shadow};
use engine::names;

const FAILED: u8 = 1;
const CUSTOM: u8 = 2;
/// アップグレードのコンストラクタを走らせている間（precustomized）
const PRE: u8 = 3;
/// レジストリが null
pub(crate) const NULL_REG: u32 = u32::MAX;

struct Def {
    reg: u32,
    name: String,
    /// 局所名のアトム（自律カスタム要素なら name と同じ）
    local: engine::Atom,
    autonomous: bool,
    ctor: Value,
    proto: Value,
    connected: Value,
    disconnected: Value,
    adopted: Value,
    attr_changed: Value,
    observed: Vec<String>,
    disable_shadow: bool,
    disable_internals: bool,
    form_assoc: bool,
    /// formAssociatedCallback / formDisabledCallback / formResetCallback / formStateRestoreCallback
    form_cb: [Value; 4],
    moved: Value,
    /// 構築中の要素（None は「構築済み」の印）
    stack: Vec<Option<NodeId>>,
}

enum Reaction {
    Upgrade(u32),
    /// コールバックと、attributeChangedCallback なら (名前, 古い値, 新しい値)
    Call(Value, Option<(String, Option<String>, Option<String>, Option<String>)>),
    /// adoptedCallback と (古い文書, 新しい文書)
    Adopted(Value, NodeId, NodeId),
    /// フォームの部品のコールバックと引数
    Form(Value, FormArg),
}

enum FormArg {
    Owner(Option<NodeId>),
    Disabled(bool),
    None,
}

pub(crate) struct State {
    defs: Vec<Def>,
    /// (レジストリ, 局所名のアトム) → 定義（自律カスタム要素）
    by_local: BTreeMap<(u32, u32), u32>,
    /// レジストリのオブジェクト（0 は window.customElements）
    regs: Vec<Value>,
    /// 要素 → レジストリ（ないものは文書のもの。NULL_REG は null）
    ereg: BTreeMap<u32, u32>,
    /// shadow root → レジストリ（ないものは host のもの）
    sreg: BTreeMap<u32, u32>,
    /// window のない文書 → initialize されたレジストリ
    dreg: BTreeMap<u32, u32>,
    /// 構築を始める定義（コンストラクタの中の HTMLElement が使う）
    pending: Vec<u32>,
    /// moveBefore の最中
    pub(crate) moving: bool,
    /// 要素 → (定義, FAILED / CUSTOM)。ないものは undefined / uncustomized
    elems: BTreeMap<u32, (u32, u8)>,
    /// 要素ごとの反応の列
    queues: BTreeMap<u32, VecDeque<Reaction>>,
    /// 要素の is 値（createElement・コンストラクタ・cloneNode で決まったもの）
    is: BTreeMap<u32, String>,
    /// [CEReactions] の範囲ごとの要素の列
    stack: Vec<Vec<NodeId>>,
    /// カスタム要素のコンストラクタの間に付いた shadow root（ElementInternals.shadowRoot で見える）
    avail: alloc::collections::BTreeSet<u32>,
    /// attachInternals の済んだ要素
    internals: alloc::collections::BTreeSet<u32>,
    /// フォームの部品ごとの、最後に知らせたフォームと disabled
    face: BTreeMap<u32, (Option<u32>, bool)>,
    /// define の途中
    defining: bool,
    /// HTMLElement のコンストラクタ
    pub(crate) html_ctor: Value,
}

impl Default for State {
    fn default() -> State {
        State {
            defs: Vec::new(),
            by_local: BTreeMap::new(),
            regs: Vec::new(),
            ereg: BTreeMap::new(),
            sreg: BTreeMap::new(),
            dreg: BTreeMap::new(),
            pending: Vec::new(),
            moving: false,
            elems: BTreeMap::new(),
            queues: BTreeMap::new(),
            is: BTreeMap::new(),
            stack: Vec::new(),
            avail: alloc::collections::BTreeSet::new(),
            internals: alloc::collections::BTreeSet::new(),
            face: BTreeMap::new(),
            defining: false,
            html_ctor: Value::UNDEFINED,
        }
    }
}

impl State {
    /// ノードを解放したあと
    pub(crate) fn forget_dead(&mut self, doc: &engine::Document) {
        if self.elems.is_empty() && self.queues.is_empty() {
            return;
        }
        let alive = |i: u32| doc.is_alive(NodeId::from_index(i as usize)) && doc.kind(NodeId::from_index(i as usize)) == NodeKind::Element;
        self.elems.retain(|&n, _| alive(n));
        self.queues.retain(|&n, _| alive(n));
        self.is.retain(|&n, _| alive(n));
        self.internals.retain(|&n| alive(n));
        self.ereg.retain(|&n, _| alive(n));
        self.face.retain(|&n, _| alive(n));
    }

    /// 解放してはいけないノード（反応を待っている・構築中）
    pub(crate) fn pinned(&self) -> impl Iterator<Item = NodeId> + '_ {
        self.queues
            .keys()
            .map(|&n| NodeId::from_index(n as usize))
            .chain(self.stack.iter().flatten().copied())
            .chain(self.defs.iter().flat_map(|d| d.stack.iter().flatten().copied()))
    }
}

/// カスタム要素の名前として正しいか
pub fn valid_name(name: &str) -> bool {
    let mut it = name.chars();
    let Some(first) = it.next() else { return false };
    if !first.is_ascii_lowercase() || !name.contains('-') || name.bytes().any(|b| b.is_ascii_uppercase()) {
        return false;
    }
    // valid element local name: 最初が ASCII の英字なら、残りは空白・NUL・/・> 以外
    if name.bytes().any(|b| matches!(b, 0 | b'\t' | b'\n' | 0x0C | b'\r' | b' ' | b'/' | b'>')) {
        return false;
    }
    !matches!(
        name,
        "annotation-xml" | "color-profile" | "font-face" | "font-face-src" | "font-face-uri" | "font-face-format" | "font-face-name" | "missing-glyph"
    )
}

/// カスタム要素のラッパーのプロトタイプ（定義済みの要素だけ）
pub(crate) fn proto_of(vm: &Vm, n: NodeId) -> Option<Value> {
    let p = page(vm);
    if !p.doc.is_custom(n) {
        return None;
    }
    let &(d, _) = p.custom.elems.get(&(n.index() as u32))?;
    Some(p.custom.defs[d as usize].proto)
}

/// 定義が shadow を禁じている（disabledFeatures に "shadow"）
pub(crate) fn shadow_disabled(p: &Page, el: NodeId) -> bool {
    if p.custom.defs.is_empty() {
        return false;
    }
    let tag = p.doc.tag(el).as_u32();
    let reg = reg_of(p, el);
    p.custom.by_local.get(&(reg, tag)).is_some_and(|&d| p.custom.defs[d as usize].disable_shadow)
}

/// 文書のレジストリ（根の文書は window のもの）
fn doc_reg(p: &Page, doc: NodeId) -> u32 {
    if doc == p.doc.root() { 0 } else { p.custom.dreg.get(&(doc.index() as u32)).copied().unwrap_or(NULL_REG) }
}

/// 要素のレジストリ（NULL_REG は null）
pub(crate) fn reg_of(p: &Page, el: NodeId) -> u32 {
    match p.custom.ereg.get(&(el.index() as u32)) {
        Some(&r) => r,
        None => doc_reg(p, p.doc.owner(el)),
    }
}

/// ノードのレジストリ（要素・shadow root・文書）。None はそのノードに customElementRegistry がないこと
fn node_reg(p: &Page, n: NodeId) -> Option<u32> {
    match p.doc.kind(n) {
        NodeKind::Element => Some(reg_of(p, n)),
        NodeKind::Document => Some(doc_reg(p, n)),
        _ => {
            let h = p.doc.shadow_host(n)?;
            Some(p.custom.sreg.get(&(n.index() as u32)).copied().unwrap_or_else(|| doc_reg(p, p.doc.owner(h))))
        }
    }
}

/// createElement の is 値を覚える（定義がなくても）
pub(crate) fn set_is(vm: &mut Vm, el: NodeId, is: &str) {
    page(vm).custom.is.insert(el.index() as u32, String::from(is));
}

/// 作ったばかりの要素のレジストリを決める（文書のものと違うときだけ覚える）
pub(crate) fn set_registry(vm: &mut Vm, el: NodeId, reg: u32) {
    let p = page(vm);
    if reg_of(p, el) != reg {
        p.custom.ereg.insert(el.index() as u32, reg);
    }
}

/// 木の中のレジストリのない要素・shadow root に reg を入れる（initialize。入れ子の shadow の中は変えない）
fn init_tree(vm: &mut Vm, root: NodeId, reg: u32) -> Vec<NodeId> {
    let p = page(vm);
    let mut done = Vec::new();
    let mut stack = alloc::vec![root];
    while let Some(n) = stack.pop() {
        if p.doc.kind(n) == NodeKind::Element && reg_of(p, n) == NULL_REG {
            p.custom.ereg.insert(n.index() as u32, reg);
            done.push(n);
        }
        let kids: Vec<NodeId> = p.doc.children(n).collect();
        stack.extend(kids.into_iter().rev());
    }
    done
}

/// 定義が 1 つでもあるか
#[inline]
/// どれかの文書（根の文書以外の Document も）につながっているか
fn connected_any(doc: &engine::Document, mut n: NodeId) -> bool {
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
                None => return doc.kind(n) == NodeKind::Document,
            },
        }
    }
}

fn active(p: &Page) -> bool {
    !p.custom.defs.is_empty()
}

/// 要素に当てはまる定義（アップグレード済み・失敗済みなら None）
fn lookup(p: &Page, el: NodeId) -> Option<u32> {
    let doc = &p.doc;
    if doc.kind(el) != NodeKind::Element || doc.namespace(el) != Namespace::Html || p.custom.elems.contains_key(&(el.index() as u32)) {
        return None;
    }
    let tag = doc.tag(el);
    let reg = reg_of(p, el);
    if reg == NULL_REG {
        return None;
    }
    if let Some(&d) = p.custom.by_local.get(&(reg, tag.as_u32())) {
        return Some(d);
    }
    // 拡張した組み込み要素（is 属性）
    let is = match p.custom.is.get(&(el.index() as u32)) {
        Some(s) => s.as_str(),
        None => doc.atoms().get("is").and_then(|a| doc.attr(el, a))?,
    };
    p.custom.defs.iter().position(|d| d.reg == reg && !d.autonomous && d.local == tag && d.name == is).map(|d| d as u32)
}

// ---- 反応 ----

/// [CEReactions] の範囲を始める（範囲の外なら）。true を返したら、あとで `end` を呼ぶこと
pub(crate) fn begin(vm: &Vm) -> bool {
    let s = &mut page(vm).custom;
    if s.stack.is_empty() {
        s.stack.push(Vec::new());
        true
    } else {
        false
    }
}

/// 範囲を閉じて、たまった反応を実行する
pub(crate) fn end(vm: &mut Vm) {
    let q = page(vm).custom.stack.pop().unwrap_or_default();
    invoke(vm, q);
}

/// f の全体を 1 つの [CEReactions] の範囲にする
pub(crate) fn scope<T>(vm: &mut Vm, f: impl FnOnce(&mut Vm) -> T) -> T {
    page(vm).custom.stack.push(Vec::new());
    let r = f(vm);
    end(vm);
    r
}

/// 要素に反応を足し、今の範囲の要素の列に入れる
fn enqueue(vm: &mut Vm, el: NodeId, r: Reaction) {
    let s = &mut page(vm).custom;
    s.queues.entry(el.index() as u32).or_default().push_back(r);
    match s.stack.last_mut() {
        Some(q) => q.push(el),
        None => {
            // 範囲の外（ふつうは起きない）: すぐ実行する
            invoke(vm, alloc::vec![el]);
        }
    }
}

/// 要素の列を順に、各要素の反応を全部実行する
fn invoke(vm: &mut Vm, q: Vec<NodeId>) {
    for el in q {
        let k = el.index() as u32;
        loop {
            let r = {
                let p = page(vm);
                let Some(list) = p.custom.queues.get_mut(&k) else { break };
                match list.pop_front() {
                    Some(r) if p.doc.is_alive(el) => r,
                    _ => {
                        p.custom.queues.remove(&k);
                        break;
                    }
                }
            };
            let res = match r {
                Reaction::Upgrade(d) => upgrade(vm, el, d),
                Reaction::Call(f, attr) => call_back(vm, el, f, attr),
                Reaction::Adopted(f, old, new) => call_adopted(vm, el, f, old, new),
                Reaction::Form(f, a) => call_form(vm, el, f, a),
            };
            if let Err(e) = res {
                crate::events::report_exception(vm, e);
            }
        }
    }
}

fn call_back(vm: &mut Vm, el: NodeId, f: Value, attr: Option<(String, Option<String>, Option<String>, Option<String>)>) -> R<()> {
    let base = vm.roots.len();
    let this = wrap(vm, el);
    vm.roots.push(this);
    let r = match attr {
        None => vm.call(f, this, &[]),
        Some((name, old, new, ns)) => {
            let n = js_str(vm, &name);
            vm.roots.push(n);
            let o = crate::binding::js_str_opt(vm, old.as_deref());
            vm.roots.push(o);
            let v = crate::binding::js_str_opt(vm, new.as_deref());
            vm.roots.push(v);
            let u = crate::binding::js_str_opt(vm, ns.as_deref());
            vm.roots.push(u);
            vm.call(f, this, &[n, o, v, u])
        }
    };
    vm.roots.truncate(base);
    r.map(|_| ())
}

fn call_form(vm: &mut Vm, el: NodeId, f: Value, a: FormArg) -> R<()> {
    let base = vm.roots.len();
    let this = wrap(vm, el);
    vm.roots.push(this);
    let r = match a {
        FormArg::Owner(Some(n)) => {
            let w = wrap(vm, n);
            vm.roots.push(w);
            vm.call(f, this, &[w])
        }
        FormArg::Owner(None) => vm.call(f, this, &[Value::NULL]),
        FormArg::Disabled(b) => vm.call(f, this, &[Value::bool(b)]),
        FormArg::None => vm.call(f, this, &[]),
    };
    vm.roots.truncate(base);
    r.map(|_| ())
}

fn call_adopted(vm: &mut Vm, el: NodeId, f: Value, old: NodeId, new: NodeId) -> R<()> {
    let base = vm.roots.len();
    let this = wrap(vm, el);
    vm.roots.push(this);
    let o = wrap(vm, old);
    vm.roots.push(o);
    let n = wrap(vm, new);
    vm.roots.push(n);
    let r = vm.call(f, this, &[o, n]);
    vm.roots.truncate(base);
    r.map(|_| ())
}

/// node の文書が old から new に変わった（中のカスタム要素に adoptedCallback）
pub(crate) fn adopted(vm: &mut Vm, node: NodeId, old: NodeId, new: NodeId) {
    let p = page(vm);
    if !active(p) {
        return;
    }
    let mut calls = Vec::new();
    for el in shadow::elements_including(&p.doc, node) {
        if p.doc.is_custom(el) {
            if let Some(&(d, _)) = p.custom.elems.get(&(el.index() as u32)) {
                let f = p.custom.defs[d as usize].adopted;
                if f != Value::UNDEFINED {
                    calls.push((el, f));
                }
            }
        }
    }
    for (el, f) in calls {
        enqueue(vm, el, Reaction::Adopted(f, old, new));
    }
}

/// 要素の反応の列に直接足す（その要素の列を実行している最中に使う）
fn enqueue_local(vm: &Vm, el: NodeId, r: Reaction) {
    page(vm).custom.queues.entry(el.index() as u32).or_default().push_back(r);
}

/// アップグレード（定義のコンストラクタを、既にある要素に対して走らせる）
fn upgrade(vm: &mut Vm, el: NodeId, d: u32) -> R<()> {
    let k = el.index() as u32;
    let p = page(vm);
    if p.custom.elems.contains_key(&k) {
        return Ok(());
    }
    if p.custom.defs[d as usize].disable_shadow {
        // 定義より先に解析された宣言的 shadow root は、解析時に付かなかったものとして template に戻す
        p.doc.revert_declarative_shadow(el);
    }
    if p.custom.defs[d as usize].disable_shadow && p.doc.shadow_root(el).is_some() {
        p.custom.elems.insert(k, (d, FAILED));
        return Err(dom_error(vm, "Failed to upgrade the element: its shadow root is attached but the definition disables shadow", "NotSupportedError"));
    }
    p.custom.elems.insert(k, (d, PRE));
    let def = &p.custom.defs[d as usize];
    let (ctor, ac, cc) = (def.ctor, def.attr_changed, def.connected);
    if ac != Value::UNDEFINED {
        let attrs: Vec<(String, String)> = {
            let doc = &p.doc;
            doc.attrs(el)
                .iter()
                .map(|a| (String::from(doc.atoms().name(a.name)), String::from(doc.attr_value(a))))
                .filter(|(n, _)| def.observed.iter().any(|o| o == n))
                .collect()
        };
        for (n, v) in attrs {
            enqueue_local(vm, el, Reaction::Call(ac, Some((n, None, Some(v), None))));
        }
    }
    if cc != Value::UNDEFINED && shadow::is_connected(&page(vm).doc, el) {
        enqueue_local(vm, el, Reaction::Call(cc, None));
    }
    page(vm).custom.defs[d as usize].stack.push(Some(el));
    page(vm).custom.pending.push(d);
    let r = vm.construct(ctor, &[], ctor);
    let p = page(vm);
    p.custom.pending.pop();
    p.custom.defs[d as usize].stack.pop();
    let r = match r {
        Ok(v) if node_of(vm, v) == Some(el) => Ok(()),
        Ok(_) => Err(vm.type_error("custom element constructors must call super() first and must not return a different object")),
        Err(e) => Err(e),
    };
    let p = page(vm);
    match r {
        Ok(()) => {
            p.custom.elems.insert(k, (d, CUSTOM));
            p.doc.set_custom(el, true);
            p.dom_version = p.dom_version.wrapping_add(1);
            face_init(vm, el, d);
            Ok(())
        }
        Err(e) => {
            p.custom.queues.remove(&k);
            p.custom.elems.insert(k, (d, FAILED));
            Err(e)
        }
    }
}

// ---- dom.rs の通り道から ----

/// node を親から外す前に呼ぶ（つながっていたなら、中のカスタム要素に disconnectedCallback）
pub(crate) fn before_remove(vm: &mut Vm, node: NodeId) {
    let p = page(vm);
    if !active(p) || !connected_any(&p.doc, node) {
        return;
    }
    let mut calls = Vec::new();
    for el in shadow::elements_including(&p.doc, node) {
        if p.doc.is_custom(el) {
            if let Some(&(d, _)) = p.custom.elems.get(&(el.index() as u32)) {
                let def = &p.custom.defs[d as usize];
                if p.custom.moving && def.moved != Value::UNDEFINED {
                    continue;
                }
                let f = def.disconnected;
                if f != Value::UNDEFINED {
                    calls.push((el, f));
                }
            }
        }
    }
    for (el, f) in calls {
        enqueue(vm, el, Reaction::Call(f, None));
    }
}

/// parent に nodes を入れたあとに呼ぶ（つながったなら connectedCallback か、アップグレード）
pub(crate) fn after_insert(vm: &mut Vm, parent: NodeId, nodes: &[NodeId]) {
    let p = page(vm);
    if !active(p) || !connected_any(&p.doc, parent) {
        return;
    }
    let mut todo = Vec::new();
    for &n in nodes {
        for el in shadow::elements_including(&p.doc, n) {
            if p.doc.is_custom(el) {
                if let Some(&(d, _)) = p.custom.elems.get(&(el.index() as u32)) {
                    let def = &p.custom.defs[d as usize];
                    let f = if p.custom.moving && def.moved != Value::UNDEFINED { def.moved } else { def.connected };
                    if f != Value::UNDEFINED {
                        todo.push((el, Reaction::Call(f, None)));
                    }
                }
            } else if p.doc.owner(el) == p.doc.root()
                && let Some(d) = lookup(p, el)
            {
                todo.push((el, Reaction::Upgrade(d)));
            }
        }
    }
    for (el, r) in todo {
        enqueue(vm, el, r);
    }
    face_sync(vm);
}

/// node を親から外したあとに呼ぶ
pub(crate) fn after_remove(vm: &mut Vm) {
    face_sync(vm);
}

/// 属性が変わったあとに呼ぶ（見張っている属性なら attributeChangedCallback）
pub(crate) fn attr_changed(vm: &mut Vm, el: NodeId, name: &str, ns: Option<&str>, old: Option<&str>, new: Option<&str>) {
    let p = page(vm);
    let Some(&(d, _)) = p.custom.elems.get(&(el.index() as u32)) else { return };
    let def = &p.custom.defs[d as usize];
    if def.attr_changed == Value::UNDEFINED || !def.observed.iter().any(|o| o == name) {
        return;
    }
    let f = def.attr_changed;
    enqueue(vm, el, Reaction::Call(f, Some((String::from(name), old.map(String::from), new.map(String::from), ns.map(String::from)))));
}

/// 属性を変える前の値が要るか（定義済みのカスタム要素だけ）
#[inline]
pub(crate) fn watches_attrs(vm: &Vm, el: NodeId) -> bool {
    page(vm).doc.is_custom(el)
}

/// 写したばかりの木の要素をアップグレードする（反応として）
pub(crate) fn cloned(vm: &mut Vm, src: NodeId, root: NodeId) {
    let p = page(vm);
    if !active(p) {
        return;
    }
    if !p.custom.is.is_empty() {
        let a = shadow::elements_including(&p.doc, src);
        let b = shadow::elements_including(&p.doc, root);
        if a.len() == b.len() {
            for (x, y) in a.into_iter().zip(b) {
                if let Some(v) = p.custom.is.get(&(x.index() as u32)).cloned() {
                    p.custom.is.insert(y.index() as u32, v);
                }
            }
        }
    }
    let todo: Vec<(NodeId, u32)> = shadow::elements_including(&p.doc, root).into_iter().filter_map(|el| lookup(p, el).map(|d| (el, d))).collect();
    for (el, d) in todo {
        enqueue(vm, el, Reaction::Upgrade(d));
    }
}

/// document.createElement: 定義のある名前なら、その場でコンストラクタを走らせる。None なら定義がない
/// reg は作る要素のレジストリ（NULL_REG なら定義は探さない）。Err(reg) は定義がないので、呼ぶ側が普通の要素を作ること
pub(crate) fn create(vm: &mut Vm, local: engine::Atom, is: Option<&str>, reg: u32) -> Result<Value, u32> {
    let p = page(vm);
    if !active(p) || reg == NULL_REG {
        return Err(reg);
    }
    if let Some(&d) = p.custom.by_local.get(&(reg, local.as_u32())) {
        let ctor = p.custom.defs[d as usize].ctor;
        p.custom.pending.push(d);
        let r = vm.construct(ctor, &[], ctor);
        page(vm).custom.pending.pop();
        let ok = match r {
            Ok(v) => match node_of(vm, v) {
                Some(n) => {
                    let doc = &page(vm).doc;
                    if doc.kind(n) != NodeKind::Element || doc.namespace(n) != Namespace::Html {
                        Err(vm.type_error("Failed to execute 'createElement' on 'Document': The result must implement HTMLElement interface"))
                    } else if !doc.attrs(n).is_empty() {
                        Err(dom_error(vm, "Failed to execute 'createElement' on 'Document': The result must not have attributes", "NotSupportedError"))
                    } else if doc.first_child(n).is_some() {
                        Err(dom_error(vm, "Failed to execute 'createElement' on 'Document': The result must not have children", "NotSupportedError"))
                    } else if doc.parent(n).is_some() {
                        Err(dom_error(vm, "Failed to execute 'createElement' on 'Document': The result must not have a parent", "NotSupportedError"))
                    } else if doc.tag(n) != local {
                        Err(dom_error(vm, "Failed to execute 'createElement' on 'Document': The result must have the same localName", "NotSupportedError"))
                    } else {
                        Ok(v)
                    }
                }
                None => Err(vm.type_error("Failed to execute 'createElement' on 'Document': The result must implement HTMLElement interface")),
            },
            Err(e) => Err(e),
        };
        return Ok(match ok {
            Ok(v) => v,
            Err(e) => {
                // 例外は報告して、失敗した要素（HTMLUnknownElement）を返す
                crate::events::report_exception(vm, e);
                let n = page(vm).doc.create_element(Namespace::Html, local);
                crate::dom::created(vm, n);
                page(vm).custom.elems.insert(n.index() as u32, (d, FAILED));
                set_registry(vm, n, reg);
                let up = proto(vm, iface::HTML_UNKNOWN);
                wrap_with_proto(vm, n, up)
            }
        });
    }
    // 拡張した組み込み要素: 作ってすぐアップグレードする
    let Some(is) = is else { return Err(reg) };
    let p = page(vm);
    let Some(d) = p.custom.defs.iter().position(|d| d.reg == reg && !d.autonomous && d.local == local && d.name == is) else { return Err(reg) };
    let d = d as u32;
    let n = p.doc.create_element(Namespace::Html, local);
    crate::dom::created(vm, n);
    page(vm).custom.is.insert(n.index() as u32, String::from(is));
    set_registry(vm, n, reg);
    scope(vm, |vm| enqueue(vm, n, Reaction::Upgrade(d)));
    Ok(wrap(vm, n))
}


// ---- ElementInternals・フォームの部品 ----

/// フォームの部品（formAssociated を持つ定義でカスタマイズされた要素）か
pub(crate) fn is_face(vm: &Vm, el: NodeId) -> bool {
    let p = page(vm);
    if p.custom.elems.is_empty() {
        return false;
    }
    matches!(p.custom.elems.get(&(el.index() as u32)), Some(&(d, CUSTOM | PRE)) if p.custom.defs[d as usize].form_assoc)
}

fn face_js(vm: &mut Vm, _this: Value, args: &[Value]) -> R<Value> {
    Ok(Value::bool(node_of(vm, arg(args, 0)).is_some_and(|n| is_face(vm, n))))
}

/// attachInternals の前提を調べて、済みの印をつける
fn attach_internals(vm: &mut Vm, _this: Value, args: &[Value]) -> R<Value> {
    const E: &str = "Failed to execute 'attachInternals' on 'HTMLElement': ";
    let Some(el) = node_of(vm, arg(args, 0)) else {
        return Err(vm.type_error("Illegal invocation"));
    };
    let p = page(vm);
    let k = el.index() as u32;
    let is_html = p.doc.kind(el) == NodeKind::Element && p.doc.namespace(el) == Namespace::Html;
    let def = if is_html { p.custom.by_local.get(&(reg_of(p, el), p.doc.tag(el).as_u32())).copied() } else { None };
    let msg = match def {
        None => "Unable to attach ElementInternals to non-custom elements.",
        Some(d) => {
            let def = &p.custom.defs[d as usize];
            if p.custom.is.contains_key(&k) {
                "Unable to attach ElementInternals to a customized built-in element."
            } else if def.disable_internals {
                "ElementInternals is disabled by disabledFeatures static field."
            } else if p.custom.internals.contains(&k) {
                "ElementInternals for the specified element was already attached."
            } else if !matches!(p.custom.elems.get(&k), Some(&(_, CUSTOM | PRE))) {
                "Unable to attach ElementInternals to non-custom elements."
            } else {
                p.custom.internals.insert(k);
                return Ok(Value::UNDEFINED);
            }
        }
    };
    Err(dom_error(vm, &alloc::format!("{}{}", E, msg), "NotSupportedError"))
}

/// ElementInternals.shadowRoot（閉じた shadow も返す）
fn internals_shadow(vm: &mut Vm, _this: Value, args: &[Value]) -> R<Value> {
    let Some(el) = node_of(vm, arg(args, 0)) else { return Ok(Value::NULL) };
    let p = page(vm);
    let sr = p.doc.shadow_root(el).filter(|s| p.custom.avail.contains(&(s.index() as u32)));
    Ok(crate::binding::wrap_opt(vm, sr))
}

fn face_form(vm: &mut Vm, _this: Value, args: &[Value]) -> R<Value> {
    let Some(el) = node_of(vm, arg(args, 0)) else { return Ok(Value::NULL) };
    let f = crate::form::form_owner(vm, el);
    Ok(crate::binding::wrap_opt(vm, f))
}

fn face_labels(vm: &mut Vm, _this: Value, args: &[Value]) -> R<Value> {
    let Some(el) = node_of(vm, arg(args, 0)) else { return Ok(Value::NULL) };
    Ok(crate::form::labels_list(vm, el))
}

/// 自分か、祖先の disabled な fieldset（最初の legend の中を除く）で無効になっているか
pub(crate) fn disabled_of(vm: &Vm, el: NodeId) -> bool {
    let doc = &page(vm).doc;
    if doc.attr(el, names::DISABLED).is_some() {
        return true;
    }
    let mut child = el;
    while let Some(a) = doc.parent(child) {
        if doc.is_html(a, names::FIELDSET) && doc.attr(a, names::DISABLED).is_some() {
            let legend = doc.children(a).find(|&c| doc.is_html(c, names::LEGEND));
            if legend != Some(child) {
                return true;
            }
        }
        child = a;
    }
    false
}

fn face_disabled_js(vm: &mut Vm, _this: Value, args: &[Value]) -> R<Value> {
    Ok(Value::bool(node_of(vm, arg(args, 0)).is_some_and(|n| disabled_of(vm, n))))
}

/// フォームの部品のフォームと disabled が変わっていたら、コールバックを足す
fn face_check(vm: &mut Vm, el: NodeId, d: u32, first: bool) {
    let owner = crate::form::form_owner(vm, el);
    let dis = disabled_of(vm, el);
    let k = el.index() as u32;
    let p = page(vm);
    let (prev_form, prev_dis) = p.custom.face.get(&k).copied().unwrap_or((None, false));
    let now = owner.map(|f| f.index() as u32);
    p.custom.face.insert(k, (now, dis));
    let [fa, _, fd, _] = p.custom.defs[d as usize].form_cb;
    let [fa, fd] = [fa, fd].map(|f| if f == Value::UNDEFINED { None } else { Some(f) });
    if now != prev_form
        && let Some(f) = fa
    {
        enqueue(vm, el, Reaction::Form(f, FormArg::Owner(owner)));
    }
    if dis != prev_dis
        && let Some(f) = fd
    {
        let _ = first;
        enqueue(vm, el, Reaction::Form(f, FormArg::Disabled(dis)));
    }
}

/// アップグレードが終わった要素
fn face_init(vm: &mut Vm, el: NodeId, d: u32) {
    if page(vm).custom.defs[d as usize].form_assoc {
        face_check(vm, el, d, true);
    }
}

/// 木か form・id・disabled・legend の位置が変わったあと、全部のフォームの部品を調べ直す
pub(crate) fn face_sync(vm: &mut Vm) {
    let p = page(vm);
    if p.custom.face.is_empty() {
        return;
    }
    let list: Vec<(NodeId, u32)> = p
        .custom
        .face
        .keys()
        .filter_map(|&k| match p.custom.elems.get(&k) {
            Some(&(d, CUSTOM)) => Some((NodeId::from_index(k as usize), d)),
            _ => None,
        })
        .filter(|&(n, _)| p.doc.is_alive(n))
        .collect();
    for (el, d) in list {
        face_check(vm, el, d, false);
    }
}

/// 属性が変わったあと（form・id・disabled なら、フォームの部品を調べ直す）
pub(crate) fn attr_hook(vm: &mut Vm, name: engine::Atom) {
    if !matches!(name, names::FORM | names::ID | names::DISABLED) || page(vm).custom.face.is_empty() {
        return;
    }
    let implicit = begin(vm);
    face_sync(vm);
    if implicit {
        end(vm);
    }
}

/// form.reset() のとき、中のフォームの部品に formResetCallback
pub(crate) fn face_reset(vm: &mut Vm, el: NodeId) {
    let p = page(vm);
    if let Some(&(d, CUSTOM)) = p.custom.elems.get(&(el.index() as u32)) {
        let f = p.custom.defs[d as usize].form_cb[1];
        if f != Value::UNDEFINED {
            enqueue(vm, el, Reaction::Form(f, FormArg::None));
        }
    }
}

// ---- HTMLElement のコンストラクタ ----

/// HTMLElement とその仲間のコンストラクタ（カスタム要素のクラスの super() から呼ばれる）
pub(crate) fn html_element_ctor(vm: &mut Vm, this: Value, _args: &[Value]) -> R<Value> {
    let nt = vm.native_new_target;
    let callee = vm.native_callee;
    if this != Value::HOLE || !vm.heap_is_object(nt) {
        return Err(vm.type_error("Failed to construct 'HTMLElement': Please use the 'new' operator, this DOM object constructor cannot be called as a function."));
    }
    if nt == callee {
        return Err(vm.type_error("Illegal constructor"));
    }
    let p = page(vm);
    let pend = p.custom.pending.last().copied().filter(|&d| p.custom.defs[d as usize].ctor == nt);
    let found = pend.or_else(|| {
        let by = |reg: Option<u32>| p.custom.defs.iter().position(|d| d.ctor == nt && reg.is_none_or(|r| d.reg == r)).map(|d| d as u32);
        by(Some(0))
    });
    let Some(d) = found.map(|d| d as usize) else {
        return Err(vm.type_error("Illegal constructor"));
    };
    if p.custom.defs[d].autonomous && callee != p.custom.html_ctor {
        return Err(vm.type_error("Illegal constructor"));
    }
    if !p.custom.defs[d].autonomous {
        // 拡張した組み込み要素: 呼ばれたコンストラクタが、その局所名のインターフェースであること
        let local = p.custom.defs[d].local;
        let n = p.doc.create_element(Namespace::Html, local);
        crate::dom::created(vm, n);
        let want = proto(vm, crate::binding::iface_of(vm, n));
        let k = vm.atoms.prototype;
        let have = vm.get(callee, k, callee)?;
        if want != have {
            return Err(vm.type_error("Illegal constructor"));
        }
    }
    let key = vm.atoms.prototype;
    let pr = vm.get(nt, key, nt)?;
    let pr = if vm.heap_is_object(pr) { pr } else { proto(vm, iface::HTML_ELEMENT) };
    let p = page(vm);
    let def = &mut p.custom.defs[d];
    match def.stack.last().copied() {
        None => {
            // new MyElement() / createElement: ここで要素を作る
            let local = def.local;
            let reg = def.reg;
            let n = p.doc.create_element(Namespace::Html, local);
            crate::dom::created(vm, n);
            set_registry(vm, n, reg);
            let p = page(vm);
            p.custom.elems.insert(n.index() as u32, (d as u32, CUSTOM));
            if !p.custom.defs[d].autonomous {
                let name = p.custom.defs[d].name.clone();
                p.custom.is.insert(n.index() as u32, name);
            }
            if p.custom.defs[d].form_assoc {
                p.custom.face.insert(n.index() as u32, (None, false));
            }
            p.doc.set_custom(n, true);
            Ok(wrap_with_proto(vm, n, pr))
        }
        Some(None) => Err(vm.type_error("Failed to construct 'HTMLElement': This instance is already constructed")),
        Some(Some(n)) => {
            // アップグレード中の要素
            if let Some(top) = def.stack.last_mut() {
                *top = None;
            }
            Ok(wrap_with_proto(vm, n, pr))
        }
    }
}


// ---- スコープ付きのレジストリ ----

fn new_reg(vm: &mut Vm, _this: Value, args: &[Value]) -> R<Value> {
    let o = arg(args, 0);
    vm.persistent.push(o);
    let s = &mut page(vm).custom;
    s.regs.push(o);
    Ok(Value::smi(s.regs.len() as i32 - 1))
}

/// レジストリのオブジェクトの番号
pub(crate) fn reg_id(vm: &Vm, v: Value) -> Option<u32> {
    page(vm).custom.regs.iter().position(|&r| r == v).map(|i| i as u32)
}

/// 値から取り出したレジストリ（null なら NULL_REG）。レジストリでなければ型エラー
pub(crate) fn reg_value(vm: &mut Vm, v: Value, what: &str) -> R<u32> {
    if v == Value::NULL {
        return Ok(NULL_REG);
    }
    match reg_id(vm, v) {
        Some(i) => Ok(i),
        None => Err(vm.type_error(&alloc::format!("{}: '{}' is not of type 'CustomElementRegistry'.", what, "customElementRegistry"))),
    }
}

/// レジストリの番号をオブジェクト（か null）にする
fn reg_obj(vm: &Vm, r: u32) -> Value {
    page(vm).custom.regs.get(r as usize).copied().unwrap_or(Value::NULL)
}

/// node.customElementRegistry
fn reg_of_js(vm: &mut Vm, _this: Value, args: &[Value]) -> R<Value> {
    let Some(n) = node_of(vm, arg(args, 0)) else { return Ok(Value::UNDEFINED) };
    Ok(match node_reg(page(vm), n) {
        Some(r) => reg_obj(vm, r),
        None => Value::UNDEFINED,
    })
}

/// attachShadow のあと（カスタム要素なら ElementInternals から見える）
pub(crate) fn shadow_attached(vm: &mut Vm, el: NodeId, sr: NodeId) {
    let p = page(vm);
    if matches!(p.custom.elems.get(&(el.index() as u32)), Some(&(_, CUSTOM | PRE))) {
        p.custom.avail.insert(sr.index() as u32);
    }
}

/// attachShadow の customElementRegistry
pub(crate) fn set_shadow_registry(vm: &mut Vm, sr: NodeId, reg: u32) {
    let p = page(vm);
    p.custom.sreg.insert(sr.index() as u32, reg);
}

/// 写し元の木のレジストリを写しの木に写す（要素と shadow root）
pub(crate) fn copy_registries(vm: &mut Vm, src: NodeId, dst: NodeId) {
    let p = page(vm);
    if p.custom.ereg.is_empty() && p.custom.sreg.is_empty() {
        return;
    }
    let a = shadow::elements_including(&p.doc, src);
    let b = shadow::elements_including(&p.doc, dst);
    if a.len() != b.len() {
        return;
    }
    for (x, y) in a.into_iter().zip(b) {
        let r = reg_of(p, x);
        if p.custom.ereg.contains_key(&(x.index() as u32)) {
            p.custom.ereg.insert(y.index() as u32, r);
        }
        if let (Some(sx), Some(sy)) = (p.doc.shadow_root(x), p.doc.shadow_root(y))
            && let Some(&r) = p.custom.sreg.get(&(sx.index() as u32))
        {
            p.custom.sreg.insert(sy.index() as u32, r);
        }
    }
}

/// context の中に解析した断片の要素に、context のレジストリを入れる
pub(crate) fn fragment_registry(vm: &mut Vm, context: NodeId, frag: NodeId, live: bool) {
    let p = page(vm);
    let Some(r) = node_reg(p, context) else { return };
    let els = shadow::elements_including(&p.doc, frag);
    for &el in &els {
        if reg_of(p, el) != r {
            p.custom.ereg.insert(el.index() as u32, r);
        }
    }
    // 解析で作った要素は、つながっていなくてもアップグレードの反応を足す（定義のある文書だけ）
    // 定義が見つかるのは、スコープ付きのレジストリだけ（グローバルのは、解析用の文書が window のものでないので null）
    if live && r != 0 && r != NULL_REG && active(p) && p.doc.owner(context) == p.doc.root() {
        for el in els {
            if let Some(d) = lookup(page(vm), el) {
                enqueue(vm, el, Reaction::Upgrade(d));
            }
        }
    }
}

/// registry.initialize(root)
fn initialize_js(vm: &mut Vm, _this: Value, args: &[Value]) -> R<Value> {
    let reg = reg_arg(args);
    let Some(root) = node_of(vm, arg(args, 1)) else {
        return Err(vm.type_error("Failed to execute 'initialize' on 'CustomElementRegistry': parameter 1 is not of type 'Node'."));
    };
    let scoped = arg(args, 2) == Value::bool(true);
    let p = page(vm);
    let k = root.index() as u32;
    let mut set: Vec<NodeId> = Vec::new();
    match p.doc.kind(root) {
        NodeKind::Document => {
            if !scoped {
                return Err(dom_error(vm, "Failed to execute 'initialize' on 'CustomElementRegistry': The global registry cannot initialize a document.", "NotSupportedError"));
            }
            if doc_reg(p, root) == NULL_REG {
                p.custom.dreg.insert(k, reg);
            }
        }
        NodeKind::Element | NodeKind::DocumentFragment | NodeKind::TemplateContent => {
            if p.doc.shadow_host(root).is_some() && node_reg(p, root) == Some(NULL_REG) {
                p.custom.sreg.insert(k, reg);
            }
            set = init_tree(vm, root, reg);
        }
        _ => {}
    }
    scope(vm, |vm| {
        for el in set {
            let p = page(vm);
            if let Some(d) = lookup(p, el) {
                enqueue(vm, el, Reaction::Upgrade(d));
            }
        }
    });
    Ok(Value::UNDEFINED)
}

// ---- CustomElementRegistry（下請け） ----

/// 最初の引数のレジストリの番号
fn reg_arg(args: &[Value]) -> u32 {
    match args.first() {
        Some(v) if v.is_smi() && v.as_smi() >= 0 => v.as_smi() as u32,
        Some(v) if v.is_smi() => NULL_REG,
        _ => 0,
    }
}

fn find_name(p: &Page, reg: u32, name: &str) -> Option<usize> {
    p.custom.defs.iter().position(|d| d.reg == reg && d.name == name)
}

/// define の前半: 名前・コンストラクタ・extends を調べて、局所名を返す。defining の印をつける
fn check(vm: &mut Vm, _this: Value, args: &[Value]) -> R<Value> {
    let reg = reg_arg(args);
    let args = &args[1..];
    const E: &str = "Failed to execute 'define' on 'CustomElementRegistry': ";
    let name = str_arg(vm, args, 0)?;
    let ctor = arg(args, 1);
    if !vm.is_constructor(ctor) {
        return Err(vm.type_error(&alloc::format!("{}The provided callback is not a constructor.", E)));
    }
    if !valid_name(&name) {
        return Err(dom_error(vm, &alloc::format!("{}\"{}\" is not a valid custom element name", E, name), "SyntaxError"));
    }
    let p = page(vm);
    if find_name(p, reg, &name).is_some() {
        return Err(dom_error(vm, &alloc::format!("{}the name \"{}\" has already been used with this registry", E, name), "NotSupportedError"));
    }
    if p.custom.defs.iter().any(|d| d.reg == reg && d.ctor == ctor) {
        return Err(dom_error(vm, &alloc::format!("{}this constructor has already been used with this registry", E), "NotSupportedError"));
    }
    let ext = arg(args, 2);
    let local = if ext.is_nullish() {
        name
    } else {
        let e = vm.to_rust_string(ext)?;
        let known = {
            let p = page(vm);
            let a = p.doc.atom(&e);
            valid_name(&e) || !(a.is_static() && e.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit()))
        };
        if known {
            return Err(dom_error(vm, &alloc::format!("{}\"{}\" is not a valid name to extend", E, e), "NotSupportedError"));
        }
        e
    };
    let p = page(vm);
    if p.custom.defining {
        return Err(dom_error(vm, &alloc::format!("{}this registry is already defining an element", E), "NotSupportedError"));
    }
    p.custom.defining = true;
    Ok(js_str(vm, &local))
}

fn done(vm: &mut Vm, _this: Value, _: &[Value]) -> R<Value> {
    page(vm).custom.defining = false;
    Ok(Value::UNDEFINED)
}

/// define の後半: (name, local, ctor, proto, connected, disconnected, adopted, attributeChanged, observed, disableShadow)
fn define(vm: &mut Vm, _this: Value, args: &[Value]) -> R<Value> {
    let reg = reg_arg(args);
    let args = &args[1..];
    let name = str_arg(vm, args, 0)?;
    let local_name = str_arg(vm, args, 1)?;
    let cb = |i: usize| {
        let v = arg(args, i);
        if v.is_nullish() { Value::UNDEFINED } else { v }
    };
    let mut observed = Vec::new();
    let o = arg(args, 8);
    if vm.is_array(o) {
        for v in vm.array_values(o) {
            observed.push(vm.to_rust_string(v)?);
        }
    }
    let disable_shadow = vm.to_boolean(arg(args, 9));
    let disable_internals = vm.to_boolean(arg(args, 10));
    let form_assoc = vm.to_boolean(arg(args, 11));
    let mut form_cb = [Value::UNDEFINED; 4];
    for (i, c) in form_cb.iter_mut().enumerate() {
        let v = arg(args, 12 + i);
        if vm.heap_is_object(v) {
            vm.persistent.push(v);
            *c = v;
        }
    }
    for i in 2..8 {
        let v = arg(args, i);
        if vm.heap_is_object(v) {
            vm.persistent.push(v);
        }
    }
    let p = page(vm);
    let local = p.doc.atom(&local_name);
    let autonomous = name == local_name;
    let d = p.custom.defs.len() as u32;
    p.custom.defs.push(Def {
        reg,
        name,
        local,
        autonomous,
        ctor: arg(args, 2),
        proto: arg(args, 3),
        connected: cb(4),
        disconnected: cb(5),
        adopted: cb(6),
        attr_changed: cb(7),
        observed,
        disable_shadow,
        disable_internals,
        form_assoc,
        form_cb,
        moved: {
            let v = arg(args, 17);
            if vm.heap_is_object(v) {
                vm.persistent.push(v);
                v
            } else {
                Value::UNDEFINED
            }
        },
        stack: Vec::new(),
    });
    if autonomous {
        p.custom.by_local.insert((reg, local.as_u32()), d);
    }
    // 文書にある当てはまる要素を、文書順にアップグレードする
    scope(vm, |vm| {
        let p = page(vm);
        let root = p.doc.root();
        let todo: Vec<NodeId> = shadow::elements_including(&p.doc, root).into_iter().filter(|&el| lookup(p, el) == Some(d)).collect();
        for el in todo {
            enqueue(vm, el, Reaction::Upgrade(d));
        }
    });
    Ok(Value::UNDEFINED)
}

fn get(vm: &mut Vm, _this: Value, args: &[Value]) -> R<Value> {
    let reg = reg_arg(args);
    let args = &args[1..];
    let name = str_arg(vm, args, 0)?;
    let p = page(vm);
    Ok(find_name(p, reg, &name).map(|i| p.custom.defs[i].ctor).unwrap_or(Value::UNDEFINED))
}

fn get_name(vm: &mut Vm, _this: Value, args: &[Value]) -> R<Value> {
    let reg = reg_arg(args);
    let args = &args[1..];
    let c = arg(args, 0);
    let p = page(vm);
    match p.custom.defs.iter().find(|d| d.reg == reg && d.ctor == c).map(|d| d.name.clone()) {
        Some(n) => Ok(js_str(vm, &n)),
        None => Ok(Value::NULL),
    }
}

fn valid(vm: &mut Vm, _this: Value, args: &[Value]) -> R<Value> {
    let name = str_arg(vm, args, 0)?;
    Ok(Value::bool(valid_name(&name)))
}

fn upgrade_js(vm: &mut Vm, _this: Value, args: &[Value]) -> R<Value> {
    let reg = reg_arg(args);
    let args = &args[1..];
    let Some(root) = node_of(vm, arg(args, 0)) else {
        return Err(vm.type_error("Failed to execute 'upgrade' on 'CustomElementRegistry': parameter 1 is not of type 'Node'."));
    };
    scope(vm, |vm| {
        let p = page(vm);
        let todo: Vec<(NodeId, u32)> = shadow::elements_including(&p.doc, root).into_iter().filter(|&el| reg_of(p, el) == reg).filter_map(|el| lookup(p, el).map(|d| (el, d))).collect();
        for (el, d) in todo {
            enqueue(vm, el, Reaction::Upgrade(d));
        }
    });
    Ok(Value::UNDEFINED)
}

const SETUP: &str = r#"(function (N) {
  'use strict';
  const E = "Failed to execute 'define' on 'CustomElementRegistry': ";
  const regs = new WeakMap();
  const sref = (o) => { const r = regs.get(o); if (!r) throw new TypeError('Illegal invocation'); return r; };
  class CER {
    constructor() { regs.set(this, { id: N.newReg(this), waiting: new Map() }); }
  }
  Object.defineProperty(CER, 'name', { value: 'CustomElementRegistry' });
  const R = CER.prototype;
  Object.defineProperty(R, Symbol.toStringTag, { value: 'CustomElementRegistry', configurable: true });
  Object.defineProperty(globalThis, 'CustomElementRegistry', { value: CER, writable: true, enumerable: false, configurable: true });
  const seq = (v, what) => {
    if (v === null || (typeof v !== 'object' && typeof v !== 'function') || typeof v[Symbol.iterator] !== 'function') throw new TypeError(E + "The '" + what + "' property is not iterable.");
    return Array.from(v, String);
  };
  const methods = {
    define(name, ctor, options) {
      if (arguments.length < 2) throw new TypeError(E + '2 arguments required, but only ' + arguments.length + ' present.');
      name = String(name);
      const { id, waiting } = sref(this);
      const ext = options !== undefined && options !== null ? options.extends : undefined;
      const local = N.check(id, name, ctor, ext);
      let proto, cb = [], observed = [], disabled = [], fcb = [], assoc = false;
      try {
        proto = ctor.prototype;
        if (proto === null || (typeof proto !== 'object' && typeof proto !== 'function')) throw new TypeError(E + "The prototype of the constructor is not an object.");
        for (const k of ['connectedCallback', 'disconnectedCallback', 'connectedMoveCallback', 'adoptedCallback', 'attributeChangedCallback']) {
          const v = proto[k];
          if (v !== undefined && typeof v !== 'function') throw new TypeError(E + "The '" + k + "' property of the prototype is not a function.");
          cb.push(v);
        }
        if (cb[4] !== undefined) {
          const o = ctor.observedAttributes;
          if (o !== undefined) observed = seq(o, 'observedAttributes');
        }
        const d = ctor.disabledFeatures;
        if (d !== undefined) disabled = seq(d, 'disabledFeatures');
        assoc = !!ctor.formAssociated;
        if (assoc) {
          for (const k of ['formAssociatedCallback', 'formResetCallback', 'formDisabledCallback', 'formStateRestoreCallback']) {
            const v = proto[k];
            if (v !== undefined && typeof v !== 'function') throw new TypeError(E + "The '" + k + "' property of the prototype is not a function.");
            fcb.push(v);
          }
        }
      } finally { N.done(); }
      N.define(id, name, local, ctor, proto, cb[0], cb[1], cb[3], cb[4], observed, disabled.includes('shadow'), disabled.includes('internals'), assoc, fcb[0], fcb[1], fcb[2], fcb[3], cb[2]);
      const w = waiting.get(name);
      if (w) { waiting.delete(name); w.resolve(ctor); }
    },
    get(name) { return N.get(sref(this).id, String(name)); },
    getName(ctor) {
      const { id } = sref(this);
      try { Reflect.construct(Object, [], ctor); } catch (e) { throw new TypeError("Failed to execute 'getName' on 'CustomElementRegistry': The provided callback is not a constructor."); }
      return N.getName(id, ctor);
    },
    whenDefined(name) {
      const { id, waiting } = sref(this);
      name = String(name);
      if (!N.valid(name)) return Promise.reject(new DOMException("Failed to execute 'whenDefined' on 'CustomElementRegistry': \"" + name + "\" is not a valid custom element name", 'SyntaxError'));
      const c = N.get(id, name);
      if (c !== undefined) return Promise.resolve(c);
      let w = waiting.get(name);
      if (!w) {
        let resolve;
        const promise = new Promise(r => { resolve = r; });
        w = { promise, resolve };
        waiting.set(name, w);
      }
      return w.promise;
    },
    upgrade(root) { N.upgrade(sref(this).id, root); },
    initialize(root) { N.initialize(sref(this).id, root, sref(this).id !== 0); },
  };
  for (const k of Object.keys(methods)) {
    Object.defineProperty(R, k, { value: methods[k], writable: true, enumerable: true, configurable: true });
  }

  // ---- ElementInternals ----
  const tok = Symbol();
  const data = new WeakMap();
  const def = (o, k, v) => Object.defineProperty(o, k, { value: v, writable: true, enumerable: false, configurable: true });
  const getter = (o, k, f) => Object.defineProperty(o, k, { get: f, enumerable: true, configurable: true });
  const nse = (what) => new DOMException("Failed to " + what + " on 'ElementInternals': The target element is not a form-associated custom element.", 'NotSupportedError');
  class CustomStateSet {
    constructor(t) { if (t !== tok) throw new TypeError('Illegal constructor'); def(this, kSet, new Set()); }
    get size() { return this[kSet].size; }
    has(v) { return this[kSet].has(String(v)); }
    add(v) { this[kSet].add(String(v)); return this; }
    delete(v) { return this[kSet].delete(String(v)); }
    clear() { this[kSet].clear(); }
    forEach(f, t) { if (typeof f !== 'function') throw new TypeError("Failed to execute 'forEach' on 'CustomStateSet': parameter 1 is not of type 'Function'."); this[kSet].forEach((v) => f.call(t, v, v, this)); }
    entries() { return this[kSet].entries(); }
    keys() { return this[kSet].values(); }
    values() { return this[kSet].values(); }
  }
  const kSet = Symbol();
  def(CustomStateSet.prototype, Symbol.iterator, CustomStateSet.prototype.values);
  Object.defineProperty(CustomStateSet.prototype, Symbol.toStringTag, { value: 'CustomStateSet', configurable: true });
  for (const k of ['size']) Object.defineProperty(CustomStateSet.prototype, k, { enumerable: true });
  for (const k of ['has', 'add', 'delete', 'clear', 'forEach', 'entries', 'keys', 'values']) Object.defineProperty(CustomStateSet.prototype, k, { enumerable: true });
  const FLAGS = ['valueMissing', 'typeMismatch', 'patternMismatch', 'tooLong', 'tooShort', 'rangeUnderflow', 'rangeOverflow', 'stepMismatch', 'badInput', 'customError'];
  const ARIA = ['role', 'ariaActiveDescendant', 'ariaAtomic', 'ariaAutoComplete', 'ariaBusy', 'ariaBrailleLabel', 'ariaBrailleRoleDescription', 'ariaChecked', 'ariaColCount', 'ariaColIndex', 'ariaColIndexText', 'ariaColSpan', 'ariaCurrent', 'ariaDescription', 'ariaDisabled', 'ariaExpanded', 'ariaHasPopup', 'ariaHidden', 'ariaInvalid', 'ariaKeyShortcuts', 'ariaLabel', 'ariaLevel', 'ariaLive', 'ariaModal', 'ariaMultiLine', 'ariaMultiSelectable', 'ariaOrientation', 'ariaPlaceholder', 'ariaPosInSet', 'ariaPressed', 'ariaReadOnly', 'ariaRelevant', 'ariaRequired', 'ariaRoleDescription', 'ariaRowCount', 'ariaRowIndex', 'ariaRowIndexText', 'ariaRowSpan', 'ariaSelected', 'ariaSetSize', 'ariaSort', 'ariaValueMax', 'ariaValueMin', 'ariaValueNow', 'ariaValueText'];
  const self = (o, what) => { const d = data.get(o); if (!d) throw new TypeError("Illegal invocation"); return d; };
  class ElementInternals {
    constructor(t) { if (t !== tok) throw new TypeError('Illegal constructor'); }
    get shadowRoot() { return N.shadow(self(this).el); }
    get states() { const d = self(this); return d.states || (d.states = new CustomStateSet(tok)); }
    get form() { const d = self(this); if (!N.face(d.el)) throw nse("get 'form'"); return N.form(d.el); }
    get labels() { const d = self(this); if (!N.face(d.el)) throw nse("get 'labels'"); return N.labels(d.el); }
    get willValidate() { const d = self(this); if (!N.face(d.el)) throw nse("get 'willValidate'"); return willValidate(d.el); }
    get validity() {
      const d = self(this);
      if (!N.face(d.el)) throw nse("get 'validity'");
      if (!d.validity) {
        const v = Object.create(ValidityState.prototype);
        for (const k of FLAGS) getter(v, k, () => !!d.flags[k]);
        getter(v, 'valid', () => !FLAGS.some((k) => d.flags[k]));
        d.validity = v;
      }
      return d.validity;
    }
    get validationMessage() { const d = self(this); if (!N.face(d.el)) throw nse("get 'validationMessage'"); return willValidate(d.el) ? d.message : ''; }
    setFormValue(value, state) {
      const d = self(this);
      if (arguments.length < 1) throw new TypeError("Failed to execute 'setFormValue' on 'ElementInternals': 1 argument required, but only 0 present.");
      if (!N.face(d.el)) throw nse("execute 'setFormValue'");
      if (value !== null && value !== undefined && typeof value !== 'string' && !(value instanceof File) && !(value instanceof FormData)) value = String(value);
      d.value = value === undefined ? null : value;
      d.state = state === undefined ? d.value : state;
    }
    setValidity(flags, message, anchor) {
      const d = self(this);
      if (arguments.length < 1) throw new TypeError("Failed to execute 'setValidity' on 'ElementInternals': 1 argument required, but only 0 present.");
      if (!N.face(d.el)) throw nse("execute 'setValidity'");
      if (flags === null || (typeof flags !== 'object' && typeof flags !== 'function' && flags !== undefined)) throw new TypeError("Failed to execute 'setValidity' on 'ElementInternals': The provided value is not of type 'ValidityStateFlags'.");
      const f = {};
      for (const k of FLAGS) f[k] = !!(flags === undefined ? false : flags[k]);
      if (message !== undefined) message = String(message);
      if (anchor !== undefined && anchor !== null && !(anchor instanceof HTMLElement)) throw new TypeError("Failed to execute 'setValidity' on 'ElementInternals': parameter 3 is not of type 'HTMLElement'.");
      if (FLAGS.some((k) => f[k]) && (message === undefined || message === '')) throw new TypeError("Failed to execute 'setValidity' on 'ElementInternals': The second argument should not be empty if one or more flags in the first argument are true.");
      if (anchor !== undefined && anchor !== null && !within(d.el, anchor)) throw new DOMException("Failed to execute 'setValidity' on 'ElementInternals': The Element argument isn't a shadow-including descendant of the target element.", 'NotFoundError');
      d.flags = f;
      d.message = FLAGS.some((k) => f[k]) ? message.replace(/\r\n?/g, '\n') : '';
      d.anchor = FLAGS.some((k) => f[k]) && anchor ? anchor : null;
    }
    checkValidity() {
      const d = self(this);
      if (!N.face(d.el)) throw nse("execute 'checkValidity'");
      if (!willValidate(d.el) || !FLAGS.some((k) => d.flags[k])) return true;
      d.el.dispatchEvent(new Event('invalid', { cancelable: true }));
      return false;
    }
    reportValidity() {
      const d = self(this);
      if (!N.face(d.el)) throw nse("execute 'reportValidity'");
      if (!willValidate(d.el) || !FLAGS.some((k) => d.flags[k])) return true;
      d.el.dispatchEvent(new Event('invalid', { cancelable: true }));
      return false;
    }
  }
  const within = (host, n) => {
    for (; n; n = n.parentNode || n.host) if (n === host) return true;
    return false;
  };
  const willValidate = (el) => !(el.hasAttribute('readonly') || N.disabled(el) || el.closest('datalist'));
  for (const k of ARIA) {
    Object.defineProperty(ElementInternals.prototype, k, {
      get() { const v = self(this).aria[k]; return v === undefined ? null : v; },
      set(v) { self(this).aria[k] = v === null || v === undefined ? null : String(v); },
      enumerable: true, configurable: true,
    });
  }
  for (const k of ['shadowRoot', 'states', 'form', 'labels', 'willValidate', 'validity', 'validationMessage', 'setFormValue', 'setValidity', 'checkValidity', 'reportValidity']) {
    const d = Object.getOwnPropertyDescriptor(ElementInternals.prototype, k);
    d.enumerable = true;
    Object.defineProperty(ElementInternals.prototype, k, d);
  }
  Object.defineProperty(ElementInternals.prototype, Symbol.toStringTag, { value: 'ElementInternals', configurable: true });
  for (const [n, c] of [['ElementInternals', ElementInternals], ['CustomStateSet', CustomStateSet]]) def(globalThis, n, c);
  def(HTMLElement.prototype, 'attachInternals', function attachInternals() {
    N.attach(this);
    const i = new ElementInternals(tok);
    data.set(i, { el: this, aria: {}, flags: {}, message: '', value: null, state: null, anchor: null });
    return i;
  });
  Object.defineProperty(HTMLElement.prototype, 'attachInternals', { enumerable: true });

  const registry = Object.create(R);
  regs.set(registry, { id: N.newReg(registry), waiting: new Map() });
  for (const [P, k] of [[Element, 'customElementRegistry'], [Document, 'customElementRegistry'], [ShadowRoot, 'customElementRegistry']]) {
    Object.defineProperty(P.prototype, k, { get() { return N.regOf(this); }, enumerable: true, configurable: true });
  }
  Object.defineProperty(globalThis, 'customElements', { get() { return registry; }, enumerable: true, configurable: true });
})"#;

pub(crate) fn init(vm: &mut Vm) {
    let n = vm.new_plain();
    vm.roots.push(n);
    method(vm, n, "check", 3, check);
    method(vm, n, "done", 0, done);
    method(vm, n, "define", 18, define);
    method(vm, n, "attach", 1, attach_internals);
    method(vm, n, "face", 1, face_js);
    method(vm, n, "shadow", 1, internals_shadow);
    method(vm, n, "form", 1, face_form);
    method(vm, n, "labels", 1, face_labels);
    method(vm, n, "disabled", 1, face_disabled_js);
    method(vm, n, "get", 1, get);
    method(vm, n, "getName", 1, get_name);
    method(vm, n, "valid", 1, valid);
    method(vm, n, "upgrade", 1, upgrade_js);
    method(vm, n, "newReg", 1, new_reg);
    method(vm, n, "regOf", 1, reg_of_js);
    method(vm, n, "initialize", 3, initialize_js);
    let r = match vm.eval_script(SETUP, "dom-custom") {
        Ok(f) => {
            vm.roots.push(f);
            let r = vm.call(f, Value::UNDEFINED, &[n]).map(|_| ()).map_err(|e| vm.error_text(e));
            vm.roots.pop();
            r
        }
        Err(e) => Err(e),
    };
    if let Err(e) = r {
        page(vm).embedder.console(2, &alloc::format!("dom custom: {}", e));
    }
    vm.roots.pop();
}

// ---- dom.rs から（レジストリ付きの作成・写し） ----

/// ドキュメントのレジストリ
pub(crate) fn doc_registry(vm: &Vm, doc: NodeId) -> u32 {
    doc_reg(page(vm), doc)
}

/// createElement などの options から customElementRegistry を読む。undefined なら None
pub(crate) fn registry_option(vm: &mut Vm, opts: Value) -> R<Option<u32>> {
    if !vm.heap_is_object(opts) {
        return Ok(None);
    }
    let k = vm.key_from_str("customElementRegistry");
    let v = vm.get(opts, k, opts)?;
    if v == Value::UNDEFINED {
        return Ok(None);
    }
    reg_value(vm, v, "Failed to read the 'customElementRegistry' property from 'ElementCreationOptions'").map(Some)
}

/// importNode の写し: レジストリを取り込み先の文書に合わせる。explicit があれば、それを全部の要素に入れる
pub(crate) fn imported(vm: &mut Vm, src: NodeId, clone: NodeId, doc: NodeId, explicit: Option<u32>) {
    let p = page(vm);
    let a = shadow::elements_including(&p.doc, src);
    let b = shadow::elements_including(&p.doc, clone);
    if a.len() != b.len() {
        return;
    }
    let target = doc_reg(p, doc);
    for (x, y) in a.into_iter().zip(b) {
        let r = match explicit {
            Some(r) => r,
            None => match reg_of(p, x) {
                NULL_REG => target,
                0 if target != 0 => NULL_REG,
                r => r,
            },
        };
        if reg_of(p, y) != r {
            p.custom.ereg.insert(y.index() as u32, r);
        }
        if let (Some(sx), Some(sy)) = (p.doc.shadow_root(x), p.doc.shadow_root(y)) {
            let sr = node_reg(p, sx).unwrap_or(NULL_REG);
            let r = match explicit {
                Some(r) => r,
                None => match sr {
                    NULL_REG => target,
                    0 if target != 0 => NULL_REG,
                    r => r,
                },
            };
            p.custom.sreg.insert(sy.index() as u32, r);
        }
    }
}

/// moveBefore の間だけ、connectedMoveCallback を使う
pub(crate) fn moving<T>(vm: &mut Vm, f: impl FnOnce(&mut Vm) -> T) -> T {
    page(vm).custom.moving = true;
    let r = f(vm);
    page(vm).custom.moving = false;
    r
}
