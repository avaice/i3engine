//! NodeList / HTMLCollection / HTMLAllCollection / DOMTokenList
//!
//! NodeList と HTMLCollection は exotic な Host オブジェクト（固定 [TAG_LIST][表の番号][根のラッパー]）。
//! 中身は Page の表にあり、生きているリストは DOM の版が変わっていたら次に触れたとき作り直す。
//! DOMTokenList は固定 [TAG_TOKENS][要素のラッパー]。属性の値を毎回読む。

use alloc::string::String;
use alloc::vec::Vec;

use engine::{Atom, Namespace, NodeId, NodeKind, names};
use i3engine_js::builtins::{accessor, arg, method};
use i3engine_js::shape::{CALLABLE, EXOTIC, HTMLDDA, ObjKind};
use i3engine_js::{Gc, R, Value, Vm};

use crate::binding::{iface, js_str, node_of, proto, str_arg, wrap};
use crate::exotic::{self, Handlers, HOST_INDEXED_GETTER, HOST_NAMED_GETTER, HOST_UNENUMERABLE_NAMES};
use crate::page;

pub const TAG_LIST: i32 = 30;
pub const TAG_TOKENS: i32 = 31;

pub(crate) enum Kind {
    ChildNodes,
    Children,
    /// (HTML の要素と比べる小文字の名前, そのままの名前)。"*" は全部
    ByTag(String, String),
    /// (名前空間の URI（None は null、"*" は全部）, 局所名（"*" は全部）)
    ByTagNs(Option<String>, String),
    ByClass(Vec<String>),
    ByName(String),
    /// Window の名前つきプロパティ（id か、embed・form・img・object の name が一致する要素）
    WindowNamed(String),
    /// Document の名前つきプロパティ（document.foo）
    DocNamed(String),
    /// HTML の名前空間の、この局所名の要素（document.images など）
    HtmlTag(&'static str),
    /// document.links（href のある a・area）
    Links,
    /// document.anchors（name のある a）
    Anchors,
    /// document.all（全部の要素）
    All,
    /// document.all の、この名前の要素（id か、"all"-named の要素の name が一致する）
    AllNamed(String),
    /// 作ったときのまま（querySelectorAll）
    Static,
    /// table.rows
    TableRows,
    /// table.tBodies
    TableBodies,
    /// tbody / thead / tfoot の rows（子の tr）
    SectionRows,
    /// tr.cells（子の td・th）
    RowCells,
}

pub(crate) struct List {
    kind: Kind,
    root: NodeId,
    pub(crate) items: Vec<NodeId>,
    version: u32,
    /// リストのオブジェクト（弱い参照。0 は空き）
    pub(crate) obj: Value,
}

#[derive(Default)]
pub(crate) struct Lists {
    pub(crate) slots: Vec<List>,
    free: Vec<u32>,
}

impl Lists {
    /// 印のつかなかったリストを捨てる
    pub(crate) fn sweep(&mut self, gc: &Gc) {
        for (i, l) in self.slots.iter_mut().enumerate() {
            if l.obj.0 != 0 && !gc.is_marked(l.obj) {
                l.obj = Value(0);
                l.items = Vec::new();
                l.kind = Kind::Static;
                self.free.push(i as u32);
            }
        }
    }
}

/// リストを作る。`collection` なら HTMLCollection
pub(crate) fn new_list(vm: &mut Vm, root: NodeId, kind: Kind, items: Vec<NodeId>, collection: bool) -> Value {
    let pr = proto(vm, if collection { iface::HTML_COLLECTION } else { iface::NODE_LIST });
    let shape = vm.fixed_host_shape(pr, 3, EXOTIC);
    list_with_shape(vm, root, kind, items, shape)
}

/// document.all の HTMLAllCollection
fn new_all(vm: &mut Vm, root: NodeId) -> Value {
    let pr = proto(vm, iface::HTML_ALL_COLLECTION);
    let shape = vm.fixed_host_shape(pr, 3, EXOTIC | CALLABLE | HTMLDDA);
    list_with_shape(vm, root, Kind::All, Vec::new(), shape)
}

fn list_with_shape(vm: &mut Vm, root: NodeId, kind: Kind, items: Vec<NodeId>, shape: Value) -> Value {
    let w = wrap(vm, root);
    let o = vm.new_object(shape);
    vm.set_fixed(o, 0, vm.host_value(TAG_LIST));
    vm.set_fixed(o, 2, w);
    // ここから先は JS のヒープを確保しない（表に入れた直後の GC で消されないように）
    let p = page(vm);
    let version = p.dom_version.wrapping_sub(1);
    let l = List { kind, root, items, version, obj: o };
    let slot = match p.lists.free.pop() {
        Some(s) => {
            p.lists.slots[s as usize] = l;
            s
        }
        None => {
            p.lists.slots.push(l);
            p.lists.slots.len() as u32 - 1
        }
    };
    vm.set_fixed(o, 1, Value::smi(slot as i32));
    o
}

/// ノードごとに 1 つのオブジェクト（childNodes・children・classList など）。what は種類の番号
pub(crate) fn cached(vm: &mut Vm, n: NodeId, what: u8, make: fn(&mut Vm, NodeId) -> Value) -> Value {
    let key = (n.index() as u32, what);
    if let Some(&v) = page(vm).node_cache.get(&key) {
        return v;
    }
    let v = make(vm, n);
    page(vm).node_cache.insert(key, v);
    v
}

pub(crate) const CACHE_CHILD_NODES: u8 = 0;
pub(crate) const CACHE_CHILDREN: u8 = 1;
pub(crate) const CACHE_CLASS_LIST: u8 = 2;

pub(crate) fn child_nodes(vm: &mut Vm, n: NodeId) -> Value {
    cached(vm, n, CACHE_CHILD_NODES, |vm, n| new_list(vm, n, Kind::ChildNodes, Vec::new(), false))
}

pub(crate) fn children(vm: &mut Vm, n: NodeId) -> Value {
    cached(vm, n, CACHE_CHILDREN, |vm, n| new_list(vm, n, Kind::Children, Vec::new(), true))
}

fn slot_of(vm: &Vm, o: Value) -> Option<usize> {
    if vm.heap_is_object(o) && vm.obj_kind(o) == ObjKind::Host && vm.fixed(o, 0) == vm.host_value(TAG_LIST) {
        Some(vm.fixed(o, 1).as_smi() as usize)
    } else {
        None
    }
}

fn has_class(doc: &engine::Document, n: NodeId, want: &[String]) -> bool {
    let Some(c) = doc.attr(n, names::CLASS) else { return false };
    want.iter().all(|w| c.split_ascii_whitespace().any(|t| t == w))
}

/// 版が古ければ作り直す
fn refresh(vm: &Vm, slot: usize) {
    let p = page(vm);
    let l = &mut p.lists.slots[slot];
    if matches!(l.kind, Kind::Static) || l.version == p.dom_version {
        return;
    }
    l.version = p.dom_version;
    l.items.clear();
    let doc = &p.doc;
    let root = l.root;
    if !doc.is_alive(root) {
        return;
    }
    match &l.kind {
        Kind::ChildNodes => l.items.extend(doc.children(root)),
        Kind::Children => l.items.extend(doc.children(root).filter(|&c| doc.kind(c) == NodeKind::Element)),
        Kind::ByTag(lower, exact) => {
            let all = exact == "*";
            let html_doc = crate::binding::is_html_doc(vm, doc.owner(root));
            for d in doc.descendants(root) {
                if d == root || doc.kind(d) != NodeKind::Element {
                    continue;
                }
                let local = doc.atoms().name(doc.tag(d));
                let want = if html_doc && doc.namespace(d) == Namespace::Html { lower.as_str() } else { exact.as_str() };
                // 比べるのは接頭辞つきの名前
                let hit = all
                    || match doc.prefix(d) {
                        Some(p) => want.strip_prefix(p).and_then(|r| r.strip_prefix(':')) == Some(local),
                        None => local == want,
                    };
                if hit {
                    l.items.push(d);
                }
            }
        }
        Kind::ByTagNs(ns, local) => {
            let any_ns = ns.as_deref() == Some("*");
            for d in doc.descendants(root) {
                if d == root || doc.kind(d) != NodeKind::Element {
                    continue;
                }
                if (local == "*" || doc.atoms().name(doc.tag(d)) == local.as_str()) && (any_ns || doc.namespace_uri(d) == ns.as_deref()) {
                    l.items.push(d);
                }
            }
        }
        Kind::ByClass(want) => {
            if !want.is_empty() {
                for d in doc.descendants(root) {
                    if d != root && doc.kind(d) == NodeKind::Element && has_class(doc, d, want) {
                        l.items.push(d);
                    }
                }
            }
        }
        Kind::HtmlTag(name) => {
            for d in doc.descendants(root) {
                if d != root && doc.kind(d) == NodeKind::Element && doc.namespace(d) == Namespace::Html && doc.atoms().name(doc.tag(d)) == *name {
                    l.items.push(d);
                }
            }
        }
        Kind::Links => {
            for d in doc.descendants(root) {
                if (doc.is_html(d, names::A) || doc.is_html(d, names::AREA)) && doc.attr(d, names::HREF).is_some() {
                    l.items.push(d);
                }
            }
        }
        Kind::Anchors => {
            for d in doc.descendants(root) {
                if doc.is_html(d, names::A) && doc.attr(d, names::NAME).is_some() {
                    l.items.push(d);
                }
            }
        }
        Kind::All => l.items.extend(doc.descendants(root).filter(|&d| doc.kind(d) == NodeKind::Element)),
        Kind::AllNamed(name) => l.items.extend(doc.descendants(root).filter(|&d| doc.kind(d) == NodeKind::Element && all_names(doc, d).any(|n| n == name))),
        Kind::ByName(name) => {
            for d in doc.descendants(root) {
                if d != root && doc.kind(d) == NodeKind::Element && doc.namespace(d) == Namespace::Html && doc.attr(d, names::NAME) == Some(name.as_str()) {
                    l.items.push(d);
                }
            }
        }
        Kind::DocNamed(name) => {
            for d in doc.descendants(root) {
                if d != root && doc.kind(d) == NodeKind::Element && crate::domext::doc_names(doc, d).any(|n| n == name.as_str()) {
                    l.items.push(d);
                }
            }
        }
        Kind::WindowNamed(name) => {
            for d in doc.descendants(root) {
                if d != root && doc.kind(d) == NodeKind::Element && crate::window::named_by(doc, d, name) {
                    l.items.push(d);
                }
            }
        }
        Kind::TableRows => {
            // thead の tr、table 直下と tbody の tr、tfoot の tr の順
            let section = |name: engine::Atom, l: &mut Vec<NodeId>| {
                for s in doc.children(root).filter(|&s| doc.is_html(s, name)) {
                    l.extend(doc.children(s).filter(|&r| doc.is_html(r, names::TR)));
                }
            };
            section(names::THEAD, &mut l.items);
            for c in doc.children(root) {
                if doc.is_html(c, names::TR) {
                    l.items.push(c);
                } else if doc.is_html(c, names::TBODY) {
                    l.items.extend(doc.children(c).filter(|&r| doc.is_html(r, names::TR)));
                }
            }
            section(names::TFOOT, &mut l.items);
        }
        Kind::TableBodies => l.items.extend(doc.children(root).filter(|&c| doc.is_html(c, names::TBODY))),
        Kind::SectionRows => l.items.extend(doc.children(root).filter(|&c| doc.is_html(c, names::TR))),
        Kind::RowCells => l.items.extend(doc.children(root).filter(|&c| doc.is_html(c, names::TD) || doc.is_html(c, names::TH))),
        Kind::Static => {}
    }
}

const CACHE_TABLE_ROWS: u8 = 40;
const CACHE_TABLE_BODIES: u8 = 41;
const CACHE_SECTION_ROWS: u8 = 42;
const CACHE_ROW_CELLS: u8 = 43;

/// N.tableList(要素, 種類 0..3)。ノードごとに 1 つの HTMLCollection
pub(crate) fn table_list(vm: &mut Vm, _: Value, args: &[Value]) -> R<Value> {
    let Some(el) = node_of(vm, arg(args, 0)) else { return Err(vm.type_error("Illegal invocation")) };
    Ok(match vm.to_uint32(arg(args, 1))? {
        0 => cached(vm, el, CACHE_TABLE_ROWS, |vm, n| new_list(vm, n, Kind::TableRows, Vec::new(), true)),
        1 => cached(vm, el, CACHE_TABLE_BODIES, |vm, n| new_list(vm, n, Kind::TableBodies, Vec::new(), true)),
        2 => cached(vm, el, CACHE_SECTION_ROWS, |vm, n| new_list(vm, n, Kind::SectionRows, Vec::new(), true)),
        _ => cached(vm, el, CACHE_ROW_CELLS, |vm, n| new_list(vm, n, Kind::RowCells, Vec::new(), true)),
    })
}

fn this_list(vm: &mut Vm, this: Value) -> R<usize> {
    match slot_of(vm, this).filter(|&s| !is_all(vm, s)) {
        Some(s) => {
            refresh(vm, s);
            Ok(s)
        }
        None => Err(vm.type_error("Illegal invocation")),
    }
}

fn item_at(vm: &mut Vm, slot: usize, i: usize) -> Value {
    match page(vm).lists.slots[slot].items.get(i).copied() {
        Some(n) => wrap(vm, n),
        None => Value::NULL,
    }
}

fn list_length(vm: &mut Vm, this: Value, _: &[Value]) -> R<Value> {
    let s = this_list(vm, this)?;
    Ok(Value::smi(page(vm).lists.slots[s].items.len() as i32))
}

fn list_item(vm: &mut Vm, this: Value, args: &[Value]) -> R<Value> {
    let s = this_list(vm, this)?;
    let i = vm.to_uint32(arg(args, 0))?;
    Ok(item_at(vm, s, i as usize))
}

fn named(vm: &Vm, slot: usize, name: &str) -> Option<NodeId> {
    if name.is_empty() {
        return None;
    }
    let p = page(vm);
    let doc = &p.doc;
    p.lists.slots[slot].items.iter().copied().find(|&n| doc.attr(n, names::ID) == Some(name) || doc.attr(n, names::NAME) == Some(name))
}

fn list_named_item(vm: &mut Vm, this: Value, args: &[Value]) -> R<Value> {
    let s = this_list(vm, this)?;
    let name = str_arg(vm, args, 0)?;
    Ok(match named(vm, s, &name) {
        Some(n) => wrap(vm, n),
        None => Value::NULL,
    })
}

const CACHE_ALL: u8 = 26;

fn document_all(vm: &mut Vm, this: Value, _: &[Value]) -> R<Value> {
    let d = crate::binding::this_doc(vm, this)?;
    Ok(cached(vm, d, CACHE_ALL, new_all))
}

/// この要素が document.all で持つ名前（id、name の順。空のものは除く）
fn all_names(doc: &engine::Document, n: NodeId) -> impl Iterator<Item = &str> {
    use names::*;
    let named = [A, BUTTON, EMBED, FORM, FRAME, FRAMESET, IFRAME, IMG, INPUT, MAP, META, OBJECT, SELECT, TEXTAREA].iter().any(|&t| doc.is_html(n, t));
    [doc.attr(n, ID), if named { doc.attr(n, NAME) } else { None }].into_iter().flatten().filter(|v| !v.is_empty())
}

/// get the "all"-named element(s)
fn all_named(vm: &mut Vm, slot: usize, name: &str) -> Option<Value> {
    if name.is_empty() {
        return None;
    }
    let p = page(vm);
    let l = &p.lists.slots[slot];
    let root = l.root;
    let hits: Vec<NodeId> = l.items.iter().copied().filter(|&n| all_names(&p.doc, n).any(|x| x == name)).collect();
    match hits[..] {
        [] => None,
        [n] => Some(wrap(vm, n)),
        _ => Some(new_list(vm, root, Kind::AllNamed(String::from(name)), hits, true)),
    }
}

/// 配列の添字の形（"0"、"12"。"01" や 2^32 - 1 以上は名前）
fn array_index(s: &str) -> Option<u32> {
    s.parse::<u32>().ok().filter(|&i| i != u32::MAX && alloc::format!("{i}") == s)
}

/// get the "all"-indexed or named element(s)
fn all_index_or_name(vm: &mut Vm, slot: usize, v: Value) -> R<Value> {
    if v.is_undefined() {
        return Ok(Value::NULL);
    }
    let s = vm.to_rust_string(v)?;
    refresh(vm, slot);
    Ok(match array_index(&s) {
        Some(i) => item_at(vm, slot, i as usize),
        None => all_named(vm, slot, &s).unwrap_or(Value::NULL),
    })
}

fn is_all(vm: &Vm, slot: usize) -> bool {
    matches!(page(vm).lists.slots[slot].kind, Kind::All)
}

fn this_all(vm: &mut Vm, this: Value) -> R<usize> {
    match slot_of(vm, this).filter(|&s| is_all(vm, s)) {
        Some(s) => {
            refresh(vm, s);
            Ok(s)
        }
        None => Err(vm.type_error("Illegal invocation")),
    }
}

/// HTMLAllCollection の [[Call]]
pub(crate) fn all_call(vm: &mut Vm, o: Value, args: &[Value]) -> R<Value> {
    let s = this_all(vm, o)?;
    all_index_or_name(vm, s, arg(args, 0))
}

fn all_length(vm: &mut Vm, this: Value, _: &[Value]) -> R<Value> {
    let s = this_all(vm, this)?;
    Ok(Value::smi(page(vm).lists.slots[s].items.len() as i32))
}

fn all_item(vm: &mut Vm, this: Value, args: &[Value]) -> R<Value> {
    let s = this_all(vm, this)?;
    all_index_or_name(vm, s, arg(args, 0))
}

fn all_named_item(vm: &mut Vm, this: Value, args: &[Value]) -> R<Value> {
    let s = this_all(vm, this)?;
    if args.is_empty() {
        return Err(vm.type_error("Failed to execute 'namedItem' on 'HTMLAllCollection': 1 argument required, but only 0 present."));
    }
    let name = str_arg(vm, args, 0)?;
    refresh(vm, s);
    Ok(all_named(vm, s, &name).unwrap_or(Value::NULL))
}

fn list_caps(vm: &mut Vm, o: Value) -> u16 {
    if slot_of(vm, o).is_some_and(|_| is_collection(vm, o)) {
        HOST_INDEXED_GETTER | HOST_NAMED_GETTER | HOST_UNENUMERABLE_NAMES
    } else {
        HOST_INDEXED_GETTER
    }
}

fn is_collection(vm: &Vm, o: Value) -> bool {
    let k = &page(vm).lists.slots[vm.fixed(o, 1).as_smi() as usize].kind;
    !matches!(k, Kind::ChildNodes | Kind::Static | Kind::ByName(_))
}

fn list_get(vm: &mut Vm, o: Value, key: Value) -> R<Option<Value>> {
    let Some(s) = slot_of(vm, o) else { return Ok(None) };
    if key.is_smi() {
        refresh(vm, s);
        let i = key.as_smi();
        if i < 0 || i as usize >= page(vm).lists.slots[s].items.len() {
            return Ok(None);
        }
        return Ok(Some(item_at(vm, s, i as usize)));
    }
    if vm.is_string(key) && is_collection(vm, o) {
        refresh(vm, s);
        let name = vm.to_rust(key);
        if is_all(vm, s) {
            // Smi に入らない大きな添字も文字列で来る（そんなに多くの要素はない）
            return Ok(if array_index(&name).is_some() { None } else { all_named(vm, s, &name) });
        }
        if let Some(n) = named(vm, s, &name) {
            return Ok(Some(wrap(vm, n)));
        }
    }
    Ok(None)
}

fn no_set(_: &mut Vm, _: Value, _: Value, _: Value) -> R<bool> {
    Ok(false)
}

fn no_delete(_: &mut Vm, _: Value, _: Value) -> R<Option<bool>> {
    Ok(None)
}

fn list_keys(vm: &mut Vm, o: Value, out: &mut Vec<Value>) -> R<()> {
    if let Some(s) = slot_of(vm, o) {
        refresh(vm, s);
        let n = page(vm).lists.slots[s].items.len();
        out.extend((0..n).map(|i| Value::smi(i as i32)));
        if is_collection(vm, o) {
            // サポートする名前: id と name（重複なし、空でない）
            let mut names: Vec<String> = Vec::new();
            let all = is_all(vm, s);
            let p = page(vm);
            let mut add = |v: &str| {
                if !v.is_empty() && !names.iter().any(|x| x == v) {
                    names.push(String::from(v));
                }
            };
            for &n in &p.lists.slots[s].items {
                if all {
                    all_names(&p.doc, n).for_each(&mut add);
                } else {
                    [names::ID, names::NAME].iter().filter_map(|&a| p.doc.attr(n, a)).for_each(&mut add);
                }
            }
            for n in names {
                let k = vm.new_str(&n);
                vm.roots.push(k);
                out.push(k);
            }
        }
    }
    Ok(())
}

// ---- DOMTokenList ----

pub(crate) fn class_list(vm: &mut Vm, n: NodeId) -> Value {
    cached(vm, n, CACHE_CLASS_LIST, |vm, n| new_tokens(vm, n, 0))
}

/// DOMTokenList の元の属性（new_tokens の kind）
const TOKEN_ATTRS: [Atom; 5] = [names::CLASS, names::REL, names::SANDBOX, names::FOR, names::SIZES];

pub(crate) fn new_tokens(vm: &mut Vm, el: NodeId, kind: u8) -> Value {
    let pr = proto(vm, iface::DOM_TOKEN_LIST);
    let w = wrap(vm, el);
    let shape = vm.fixed_host_shape(pr, 3, EXOTIC);
    let o = vm.new_object(shape);
    vm.set_fixed(o, 0, vm.host_value(TAG_TOKENS));
    vm.set_fixed(o, 1, w);
    vm.set_fixed(o, 2, Value::smi(kind as i32));
    o
}

fn tokens_of(vm: &Vm, o: Value) -> Option<(NodeId, Atom)> {
    if vm.heap_is_object(o) && vm.obj_kind(o) == ObjKind::Host && vm.fixed(o, 0) == vm.host_value(TAG_TOKENS) {
        let k = vm.fixed(o, 2).as_smi() as usize;
        let attr = if k == 5 { page(vm).doc.atom("blocking") } else { TOKEN_ATTRS[k] };
        Some((node_of(vm, vm.fixed(o, 1))?, attr))
    } else {
        None
    }
}

const CACHE_REL_LIST: u8 = 3;
const CACHE_SANDBOX: u8 = 4;
const CACHE_HTML_FOR: u8 = 5;
const CACHE_SIZES: u8 = 6;
const CACHE_BLOCKING: u8 = 7;

fn rel_list(vm: &mut Vm, this: Value, _: &[Value]) -> R<Value> {
    let el = crate::binding::this_element(vm, this)?;
    Ok(cached(vm, el, CACHE_REL_LIST, |vm, n| new_tokens(vm, n, 1)))
}

fn sandbox_list(vm: &mut Vm, this: Value, _: &[Value]) -> R<Value> {
    let el = crate::binding::this_element(vm, this)?;
    Ok(cached(vm, el, CACHE_SANDBOX, |vm, n| new_tokens(vm, n, 2)))
}

fn html_for(vm: &mut Vm, this: Value, _: &[Value]) -> R<Value> {
    let el = crate::binding::this_element(vm, this)?;
    Ok(cached(vm, el, CACHE_HTML_FOR, |vm, n| new_tokens(vm, n, 3)))
}

fn blocking_list(vm: &mut Vm, this: Value, _: &[Value]) -> R<Value> {
    let el = crate::binding::this_element(vm, this)?;
    Ok(cached(vm, el, CACHE_BLOCKING, |vm, n| new_tokens(vm, n, 5)))
}

fn set_blocking_list(vm: &mut Vm, this: Value, args: &[Value]) -> R<Value> {
    let a = page(vm).doc.atom("blocking");
    put_forward(vm, this, args, a)
}

fn sizes_list(vm: &mut Vm, this: Value, _: &[Value]) -> R<Value> {
    let el = crate::binding::this_element(vm, this)?;
    Ok(cached(vm, el, CACHE_SIZES, |vm, n| new_tokens(vm, n, 4)))
}

/// [PutForwards=value]
fn put_forward(vm: &mut Vm, this: Value, args: &[Value], attr: Atom) -> R<Value> {
    let el = crate::binding::this_element(vm, this)?;
    let v = str_arg(vm, args, 0)?;
    crate::dom::set_attr(vm, el, attr, &v);
    Ok(Value::UNDEFINED)
}

fn set_rel_list(vm: &mut Vm, this: Value, args: &[Value]) -> R<Value> {
    put_forward(vm, this, args, names::REL)
}

fn set_sandbox_list(vm: &mut Vm, this: Value, args: &[Value]) -> R<Value> {
    put_forward(vm, this, args, names::SANDBOX)
}

fn set_html_for(vm: &mut Vm, this: Value, args: &[Value]) -> R<Value> {
    put_forward(vm, this, args, names::FOR)
}

fn set_sizes_list(vm: &mut Vm, this: Value, args: &[Value]) -> R<Value> {
    put_forward(vm, this, args, names::SIZES)
}

fn this_tokens(vm: &mut Vm, this: Value) -> R<(NodeId, Atom)> {
    match tokens_of(vm, this) {
        Some(t) => Ok(t),
        None => Err(vm.type_error("Illegal invocation")),
    }
}

/// 属性の値をトークンに分ける（重複は落とす）
fn read_tokens(vm: &Vm, el: NodeId, attr: Atom) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    if let Some(v) = page(vm).doc.attr(el, attr) {
        for t in v.split_ascii_whitespace() {
            if !out.iter().any(|x| x == t) {
                out.push(String::from(t));
            }
        }
    }
    out
}

fn write_tokens(vm: &mut Vm, el: NodeId, attr: Atom, tokens: &[String]) {
    // 属性がなく、トークンもないなら何もしない
    if tokens.is_empty() && page(vm).doc.attr(el, attr).is_none() {
        return;
    }
    let v = tokens.join(" ");
    crate::dom::set_attr(vm, el, attr, &v);
}

/// トークンの検査（空は SyntaxError、空白入りは InvalidCharacterError）
fn check_token(vm: &mut Vm, t: &str, what: &str) -> R<()> {
    if t.is_empty() {
        return Err(crate::encoding::dom_error(vm, &alloc::format!("Failed to execute '{}' on 'DOMTokenList': The token provided must not be empty.", what), "SyntaxError"));
    }
    if t.bytes().any(|b| matches!(b, b' ' | b'\t' | b'\n' | b'\x0c' | b'\r')) {
        return Err(crate::encoding::dom_error(
            vm,
            &alloc::format!("Failed to execute '{}' on 'DOMTokenList': The token provided ('{}') contains HTML space characters, which are not valid in tokens.", what, t),
            "InvalidCharacterError",
        ));
    }
    Ok(())
}

fn string_args(vm: &mut Vm, args: &[Value], what: &str) -> R<Vec<String>> {
    let mut out = Vec::with_capacity(args.len());
    for &a in args {
        let s = vm.to_rust_string(a)?;
        check_token(vm, &s, what)?;
        out.push(s);
    }
    Ok(out)
}

fn tokens_add(vm: &mut Vm, this: Value, args: &[Value]) -> R<Value> {
    let (el, attr) = this_tokens(vm, this)?;
    let add = string_args(vm, args, "add")?;
    let mut t = read_tokens(vm, el, attr);
    for a in add {
        if !t.contains(&a) {
            t.push(a);
        }
    }
    write_tokens(vm, el, attr, &t);
    Ok(Value::UNDEFINED)
}

fn tokens_remove(vm: &mut Vm, this: Value, args: &[Value]) -> R<Value> {
    let (el, attr) = this_tokens(vm, this)?;
    let del = string_args(vm, args, "remove")?;
    let mut t = read_tokens(vm, el, attr);
    t.retain(|x| !del.contains(x));
    write_tokens(vm, el, attr, &t);
    Ok(Value::UNDEFINED)
}

fn tokens_toggle(vm: &mut Vm, this: Value, args: &[Value]) -> R<Value> {
    let (el, attr) = this_tokens(vm, this)?;
    let name = str_arg(vm, args, 0)?;
    check_token(vm, &name, "toggle")?;
    let force = if args.len() > 1 && args[1] != Value::UNDEFINED { Some(vm.to_boolean(args[1])) } else { None };
    let mut t = read_tokens(vm, el, attr);
    let has = t.contains(&name);
    let want = force.unwrap_or(!has);
    if want != has {
        if want {
            t.push(name);
        } else {
            t.retain(|x| *x != name);
        }
        write_tokens(vm, el, attr, &t);
    }
    Ok(Value::bool(want))
}

fn tokens_replace(vm: &mut Vm, this: Value, args: &[Value]) -> R<Value> {
    let (el, attr) = this_tokens(vm, this)?;
    let old = str_arg(vm, args, 0)?;
    let new = str_arg(vm, args, 1)?;
    check_token(vm, &old, "replace")?;
    check_token(vm, &new, "replace")?;
    let mut t = read_tokens(vm, el, attr);
    let Some(i) = t.iter().position(|x| *x == old) else { return Ok(Value::FALSE) };
    if let Some(j) = t.iter().position(|x| *x == new) {
        if j != i {
            t.remove(i.max(j));
            t[i.min(j)] = new;
        }
    } else {
        t[i] = new;
    }
    write_tokens(vm, el, attr, &t);
    Ok(Value::TRUE)
}

fn tokens_contains(vm: &mut Vm, this: Value, args: &[Value]) -> R<Value> {
    let (el, attr) = this_tokens(vm, this)?;
    let name = str_arg(vm, args, 0)?;
    let p = page(vm);
    Ok(Value::bool(p.doc.attr(el, attr).is_some_and(|v| v.split_ascii_whitespace().any(|t| t == name))))
}

/// 読み取りでは全トークンを String にせず、必要な位置まで属性値を借りて調べる。
fn unique_tokens(value: &str) -> impl Iterator<Item = &str> {
    let mut first = [""; 8];
    let mut used = 0;
    let mut rest = Vec::new();
    value.split_ascii_whitespace().filter(move |&t| {
        if first[..used].contains(&t) || rest.contains(&t) {
            return false;
        }
        if used < first.len() {
            first[used] = t;
            used += 1;
        } else {
            rest.push(t);
        }
        true
    })
}

fn token_at(vm: &mut Vm, el: NodeId, attr: Atom, i: usize) -> Option<Value> {
    // JS の確保を行う前に属性値の借用を終える。
    let s = unique_tokens(page(vm).doc.attr(el, attr)?).nth(i).map(String::from)?;
    Some(js_str(vm, &s))
}

fn token_count(vm: &Vm, el: NodeId, attr: Atom) -> usize {
    page(vm).doc.attr(el, attr).map_or(0, |v| unique_tokens(v).count())
}

fn tokens_item(vm: &mut Vm, this: Value, args: &[Value]) -> R<Value> {
    let (el, attr) = this_tokens(vm, this)?;
    let i = vm.to_uint32(arg(args, 0))? as usize;
    Ok(token_at(vm, el, attr, i).unwrap_or(Value::NULL))
}

fn tokens_length(vm: &mut Vm, this: Value, _: &[Value]) -> R<Value> {
    let (el, attr) = this_tokens(vm, this)?;
    Ok(Value::smi(token_count(vm, el, attr) as i32))
}

fn tokens_value(vm: &mut Vm, this: Value, _: &[Value]) -> R<Value> {
    let (el, attr) = this_tokens(vm, this)?;
    let s = String::from(page(vm).doc.attr(el, attr).unwrap_or(""));
    Ok(js_str(vm, &s))
}

fn tokens_set_value(vm: &mut Vm, this: Value, args: &[Value]) -> R<Value> {
    let (el, attr) = this_tokens(vm, this)?;
    let v = str_arg(vm, args, 0)?;
    crate::dom::set_attr(vm, el, attr, &v);
    Ok(Value::UNDEFINED)
}

const SANDBOX_TOKENS: &[&str] = &[
    "allow-downloads",
    "allow-forms",
    "allow-modals",
    "allow-orientation-lock",
    "allow-pointer-lock",
    "allow-popups",
    "allow-popups-to-escape-sandbox",
    "allow-presentation",
    "allow-same-origin",
    "allow-scripts",
    "allow-top-navigation",
    "allow-top-navigation-by-user-activation",
    "allow-top-navigation-to-custom-protocols",
];

fn tokens_supports(vm: &mut Vm, this: Value, args: &[Value]) -> R<Value> {
    let (el, attr) = this_tokens(vm, this)?;
    let t = str_arg(vm, args, 0)?.to_ascii_lowercase();
    let supported: &[&str] = if attr == names::SANDBOX {
        SANDBOX_TOKENS
    } else if attr == names::REL {
        if page(vm).doc.is_html(el, names::LINK) { &["stylesheet", "icon", "preload", "modulepreload", "prefetch", "preconnect", "dns-prefetch"] } else { &["noreferrer", "noopener", "opener"] }
    } else if attr == page(vm).doc.atom("blocking") {
        &["render"]
    } else {
        return Err(vm.type_error("Failed to execute 'supports' on 'DOMTokenList': DOMTokenList has no supported tokens."));
    };
    Ok(Value::bool(supported.contains(&t.as_str())))
}

fn tokens_get(vm: &mut Vm, o: Value, key: Value) -> R<Option<Value>> {
    if !key.is_smi() || key.as_smi() < 0 {
        return Ok(None);
    }
    let Some((el, attr)) = tokens_of(vm, o) else { return Ok(None) };
    Ok(token_at(vm, el, attr, key.as_smi() as usize))
}

fn tokens_keys(vm: &mut Vm, o: Value, out: &mut Vec<Value>) -> R<()> {
    if let Some((el, attr)) = tokens_of(vm, o) {
        let n = token_count(vm, el, attr);
        out.extend((0..n).map(|i| Value::smi(i as i32)));
    }
    Ok(())
}

/// 反復子などは Array.prototype のものを借りる
const SETUP: &str = "(function(){
  const A = Array.prototype;
  const def = (C, names) => { for (const n of names) Object.defineProperty(C.prototype, n, { value: A[n], writable: true, configurable: true, enumerable: n !== Symbol.iterator }); };
  def(NodeList, ['forEach', 'entries', 'keys', 'values', Symbol.iterator]);
  def(DOMTokenList, ['forEach', 'entries', 'keys', 'values', Symbol.iterator]);
  def(HTMLCollection, [Symbol.iterator]);
  def(HTMLAllCollection, [Symbol.iterator]);
  const enumerable = (C, names) => { for (const n of names) Object.defineProperty(C.prototype, n, { enumerable: true }); };
  enumerable(HTMLAllCollection, ['length', 'item', 'namedItem']);
  enumerable(Document, ['all']);
  def(NamedNodeMap, [Symbol.iterator]);
  def(CSSStyleDeclaration, [Symbol.iterator]);
})()";

pub(crate) fn init(vm: &mut Vm) {
    exotic::register(vm, TAG_LIST, Handlers { get: list_get, set: no_set, delete: no_delete, keys: list_keys, caps: list_caps });
    exotic::register(vm, TAG_TOKENS, Handlers { get: tokens_get, set: no_set, delete: no_delete, keys: tokens_keys, caps: |_, _| HOST_INDEXED_GETTER });

    let nl = proto(vm, iface::NODE_LIST);
    accessor(vm, nl, "length", Some(list_length), None);
    method(vm, nl, "item", 1, list_item);

    let hc = proto(vm, iface::HTML_COLLECTION);
    accessor(vm, hc, "length", Some(list_length), None);
    method(vm, hc, "item", 1, list_item);
    method(vm, hc, "namedItem", 1, list_named_item);

    let ac = proto(vm, iface::HTML_ALL_COLLECTION);
    accessor(vm, ac, "length", Some(all_length), None);
    method(vm, ac, "item", 0, all_item);
    method(vm, ac, "namedItem", 1, all_named_item);

    let d = proto(vm, iface::DOCUMENT);
    accessor(vm, d, "all", Some(document_all), None);

    let tl = proto(vm, iface::DOM_TOKEN_LIST);
    accessor(vm, tl, "length", Some(tokens_length), None);
    accessor(vm, tl, "value", Some(tokens_value), Some(tokens_set_value));
    method(vm, tl, "item", 1, tokens_item);
    method(vm, tl, "contains", 1, tokens_contains);
    method(vm, tl, "add", 0, tokens_add);
    method(vm, tl, "remove", 0, tokens_remove);
    method(vm, tl, "toggle", 1, tokens_toggle);
    method(vm, tl, "replace", 2, tokens_replace);
    method(vm, tl, "supports", 1, tokens_supports);
    method(vm, tl, "toString", 0, tokens_value);

    for (i, a) in [(iface::HTML_ANCHOR, "relList"), (iface::HTML_AREA, "relList"), (iface::HTML_LINK, "relList"), (iface::HTML_FORM, "relList")] {
        let p = proto(vm, i);
        accessor(vm, p, a, Some(rel_list), Some(set_rel_list));
    }
    let p = proto(vm, iface::HTML_LINK);
    accessor(vm, p, "sizes", Some(sizes_list), Some(set_sizes_list));
    for i in [iface::HTML_LINK, iface::HTML_SCRIPT, iface::HTML_STYLE] {
        let p = proto(vm, i);
        accessor(vm, p, "blocking", Some(blocking_list), Some(set_blocking_list));
    }
    let p = proto(vm, iface::HTML_IFRAME);
    accessor(vm, p, "sandbox", Some(sandbox_list), Some(set_sandbox_list));
    let p = proto(vm, iface::HTML_OUTPUT);
    accessor(vm, p, "htmlFor", Some(html_for), Some(set_html_for));

    if let Err(e) = vm.eval_script(SETUP, "dom-lists") {
        page(vm).embedder.console(2, &alloc::format!("dom lists: {}", e));
    }
}
