//! dataset（DOMStringMap）と attributes（NamedNodeMap）・Attr
//!
//! - dataset: exotic な Host オブジェクト [TAG_DATASET][要素のラッパー][キーの配列]。data-* 属性を毎回読む。
//!   キーの配列は列挙したキーの文字列を生かしておくため（own_keys が JS のヒープを確保する間）。
//! - attributes: exotic な Host オブジェクト [TAG_ATTRMAP][要素のラッパー][名前 → Attr の表]。
//! - Attr: [TAG_ATTR][要素のラッパー（外れていれば undefined）][名前][外れたときの値]。
//!   同じ要素・同じ名前の Attr は、attributes が生きている間は同じオブジェクト。

use alloc::string::String;
use alloc::vec::Vec;

use engine::{AttrNamespace, NodeId, NodeKind};
use i3engine_js::builtins::{accessor, arg, method};
use i3engine_js::shape::{EXOTIC, ObjKind};
use i3engine_js::{R, Value, Vm};

use crate::binding::{iface, js_str, node_of, proto, str_arg, this_element, wrap};
use crate::exotic::{self, Handlers, HOST_INDEXED_GETTER, HOST_NAMED_DELETER, HOST_NAMED_GETTER, HOST_NAMED_SETTER, HOST_UNENUMERABLE_NAMES};
use crate::lists::cached;
use crate::page;

pub const TAG_DATASET: i32 = 42;
pub const TAG_ATTRMAP: i32 = 43;
pub const TAG_ATTR: i32 = 44;
const CACHE_DATASET: u8 = 10;
pub(crate) const CACHE_ATTRS: u8 = 12;

fn el_of(vm: &Vm, o: Value, tag: i32) -> Option<NodeId> {
    if vm.heap_is_object(o) && vm.obj_kind(o) == ObjKind::Host && vm.fixed(o, 0) == vm.host_value(tag) {
        node_of(vm, vm.fixed(o, 1))
    } else {
        None
    }
}

// ---- dataset ----

/// キー（fooBar）→ 属性名（data-foo-bar）。"-" のあとに小文字が来るキーは None
fn data_name(vm: &mut Vm, key: Value, out: &mut String) -> R<bool> {
    out.clear();
    out.push_str("data-");
    let k = if key.is_smi() { alloc::format!("{}", key.as_smi()) } else { vm.to_rust(key) };
    let b = k.as_bytes();
    for (i, c) in k.char_indices() {
        if c == '-' && b.get(i + 1).is_some_and(|n| n.is_ascii_lowercase()) {
            return Ok(false);
        }
        if c.is_ascii_uppercase() {
            out.push('-');
            out.push(c.to_ascii_lowercase());
        } else {
            out.push(c);
        }
    }
    Ok(true)
}

/// 属性名（data-foo-bar）→ キー（fooBar）。対応しなければ None
fn data_key(name: &str) -> Option<String> {
    let rest = name.strip_prefix("data-")?;
    if rest.bytes().any(|b| b.is_ascii_uppercase()) {
        return None;
    }
    let mut out = String::with_capacity(rest.len());
    let mut up = false;
    for c in rest.chars() {
        if up && c.is_ascii_lowercase() {
            out.push(c.to_ascii_uppercase());
            up = false;
            continue;
        }
        if up {
            out.push('-');
        }
        up = c == '-';
        if !up {
            out.push(c);
        }
    }
    if up {
        out.push('-');
    }
    Some(out)
}

fn dataset_get(vm: &mut Vm, o: Value, key: Value) -> R<Option<Value>> {
    let Some(el) = el_of(vm, o, TAG_DATASET) else { return Ok(None) };
    if !key.is_smi() && !vm.is_string(key) {
        return Ok(None);
    }
    let mut name = core::mem::take(&mut page(vm).elems.name);
    let ok = data_name(vm, key, &mut name)?;
    let r = if ok {
        let doc = &page(vm).doc;
        let v = doc.atoms().get(&name).and_then(|a| doc.attr(el, a));
        match v {
            Some(v) => Some(crate::reflect::ret_str(vm, v)),
            None => None,
        }
    } else {
        None
    };
    page(vm).elems.name = name;
    Ok(r)
}

fn dataset_set(vm: &mut Vm, o: Value, key: Value, v: Value) -> R<bool> {
    let Some(el) = el_of(vm, o, TAG_DATASET) else { return Ok(false) };
    let mut name = String::new();
    if !data_name(vm, key, &mut name)? {
        return Err(crate::encoding::dom_error(
            vm,
            &alloc::format!("Failed to set a named property on 'DOMStringMap': '{}' is not a valid property name.", &name[5..]),
            "SyntaxError",
        ));
    }
    if name.bytes().any(|b| matches!(b, b' ' | b'\t' | b'\n' | b'\x0c' | b'\r' | b'/' | b'>' | b'=' | b'"' | b'\'' | 0)) {
        return Err(crate::encoding::dom_error(vm, &alloc::format!("Failed to set a named property on 'DOMStringMap': '{}' is not a valid attribute name.", name), "InvalidCharacterError"));
    }
    let s = vm.to_rust_string(v)?;
    let a = page(vm).doc.atom(&name);
    crate::dom::set_attr(vm, el, a, &s);
    Ok(true)
}

fn dataset_delete(vm: &mut Vm, o: Value, key: Value) -> R<Option<bool>> {
    let Some(el) = el_of(vm, o, TAG_DATASET) else { return Ok(None) };
    let mut name = String::new();
    if !data_name(vm, key, &mut name)? {
        return Ok(None);
    }
    let a = {
        let doc = &page(vm).doc;
        doc.atoms().get(&name).filter(|&a| doc.attr(el, a).is_some())
    };
    match a {
        Some(a) => {
            crate::dom::remove_attr(vm, el, a);
            Ok(Some(true))
        }
        None => Ok(None),
    }
}

fn dataset_keys(vm: &mut Vm, o: Value, out: &mut Vec<Value>) -> R<()> {
    let Some(el) = el_of(vm, o, TAG_DATASET) else { return Ok(()) };
    let keys: Vec<String> = {
        let doc = &page(vm).doc;
        doc.attrs(el).iter().filter(|a| a.ns == AttrNamespace::None).filter_map(|a| data_key(doc.atoms().name(a.name))).collect()
    };
    // キーの文字列はオブジェクトに持たせて生かす（own_keys の確保の間に消えないように）
    let arr = vm.new_array(0);
    vm.set_fixed(o, 2, arr);
    for k in keys {
        let s = vm.intern_str(&k);
        vm.array_push(arr, s);
    }
    let n = vm.array_length(arr);
    for i in 0..n {
        let e = vm.elems(arr);
        out.push(vm.array_get(e, i));
    }
    Ok(())
}

fn dataset(vm: &mut Vm, this: Value, _: &[Value]) -> R<Value> {
    let el = this_element(vm, this)?;
    Ok(cached(vm, el, CACHE_DATASET, |vm, n| {
        let pr = proto(vm, iface::DOM_STRING_MAP);
        let w = wrap(vm, n);
        let shape = vm.fixed_host_shape(pr, 3, EXOTIC);
        let o = vm.new_object(shape);
        vm.set_fixed(o, 0, vm.host_value(TAG_DATASET));
        vm.set_fixed(o, 1, w);
        o
    }))
}

// ---- Attr ----

/// 属性の名前（名前空間つきは xlink:href などの形）
fn qualified(doc: &engine::Document, a: &engine::Attr) -> String {
    doc.attr_qualified(a)
}

/// 要素の属性の (名前, 値)。name は HTML の要素なら小文字にして探す
pub(crate) fn find_attr(vm: &Vm, el: NodeId, name: &str) -> Option<(String, String)> {
    let doc = &page(vm).doc;
    let lower;
    let name = if doc.namespace(el) == engine::Namespace::Html && name.bytes().any(|b| b.is_ascii_uppercase()) && crate::binding::is_html_doc(vm, doc.owner(el)) {
        lower = name.to_ascii_lowercase();
        lower.as_str()
    } else {
        name
    };
    doc.attrs(el).iter().find(|a| qualified(doc, a) == name).map(|a| (qualified(doc, a), String::from(doc.attr_value(a))))
}

fn new_attr(vm: &mut Vm, owner: Value, name: &str, value: Value) -> Value {
    let n = vm.new_str(name);
    let pr = proto(vm, iface::ATTR);
    let shape = vm.fixed_host_shape(pr, 8, 0);
    let o = vm.new_object(shape);
    vm.set_fixed(o, 0, vm.host_value(TAG_ATTR));
    vm.set_fixed(o, 1, owner);
    vm.set_fixed(o, 2, n);
    vm.set_fixed(o, 3, value);
    vm.set_fixed(o, 4, Value::NULL);
    vm.set_fixed(o, 5, Value::NULL);
    // 局所名は名前空間なしのときは名前そのまま（名前空間つきは set_parts が直す）
    vm.set_fixed(o, 6, n);
    // 要素についていないときの、属する文書
    vm.set_fixed(o, 7, Value::UNDEFINED);
    o
}

/// Attr の名前空間・接頭辞・局所名
fn set_parts(vm: &mut Vm, a: Value, uri: Option<&str>, prefix: Option<&str>, local: &str) {
    let u = crate::binding::js_str_opt(vm, uri);
    vm.set_fixed(a, 4, u);
    let p = crate::binding::js_str_opt(vm, prefix);
    vm.set_fixed(a, 5, p);
    let l = vm.new_str(local);
    vm.set_fixed(a, 6, l);
}

/// Attr の (名前空間の URI, 局所名)
fn attr_key(vm: &mut Vm, a: Value) -> (Option<String>, String) {
    let u = vm.fixed(a, 4);
    let uri = if vm.is_string(u) { Some(vm.to_rust(u)) } else { None };
    let l = vm.fixed(a, 6);
    (uri, vm.to_rust(l))
}

/// 要素の、名前空間と局所名で探した属性の (名前, 値)
fn find_attr_by_key(vm: &Vm, el: NodeId, uri: Option<&str>, local: &str) -> Option<(String, String)> {
    let doc = &page(vm).doc;
    let i = doc.find_attr_ns(el, uri, local)?;
    let a = &doc.attrs(el)[i];
    Some((doc.attr_qualified(a), String::from(doc.attr_value(a))))
}

/// 要素の属性 name の Attr（attributes の表から。なければ作って入れる）
fn attr_node(vm: &mut Vm, el: NodeId, name: &str) -> R<Value> {
    let map = attr_map(vm, el);
    vm.roots.push(map);
    let mut table = vm.fixed(map, 2);
    if !vm.heap_is_object(table) {
        table = vm.new_plain_with(Value::NULL, 0);
        vm.set_fixed(map, 2, table);
    }
    let key = vm.key_from_str(name);
    vm.roots.push(key);
    let mut a = vm.get(table, key, table)?;
    if !vm.heap_is_object(a) {
        let w = wrap(vm, el);
        a = new_attr(vm, w, name, Value::UNDEFINED);
        vm.roots.push(a);
        let parts = {
            let doc = &page(vm).doc;
            doc.attrs(el).iter().find(|x| doc.attr_qualified(x) == name).map(|x| {
                let (u, p, l) = doc.attr_parts(x);
                (u.map(String::from), p.map(String::from), String::from(l))
            })
        };
        if let Some((u, p, l)) = parts {
            set_parts(vm, a, u.as_deref(), p.as_deref(), &l);
        }
        vm.set(table, key, a, table)?;
        vm.roots.pop();
    }
    vm.roots.truncate(vm.roots.len() - 2);
    Ok(a)
}

fn this_attr(vm: &mut Vm, this: Value) -> R<Value> {
    if vm.heap_is_object(this) && vm.obj_kind(this) == ObjKind::Host && vm.fixed(this, 0) == vm.host_value(TAG_ATTR) {
        Ok(this)
    } else {
        Err(vm.type_error("Illegal invocation"))
    }
}

/// Attr の今の要素（外れていれば None）
fn attr_owner(vm: &mut Vm, a: Value) -> Option<(NodeId, String)> {
    let el = node_of(vm, vm.fixed(a, 1))?;
    let n = vm.fixed(a, 2);
    let name = vm.to_rust(n);
    Some((el, name))
}

fn attr_name(vm: &mut Vm, this: Value, _: &[Value]) -> R<Value> {
    let a = this_attr(vm, this)?;
    Ok(vm.fixed(a, 2))
}

fn attr_local_name(vm: &mut Vm, this: Value, _: &[Value]) -> R<Value> {
    let a = this_attr(vm, this)?;
    Ok(vm.fixed(a, 6))
}

fn attr_namespace_uri(vm: &mut Vm, this: Value, _: &[Value]) -> R<Value> {
    let a = this_attr(vm, this)?;
    Ok(vm.fixed(a, 4))
}

fn attr_prefix(vm: &mut Vm, this: Value, _: &[Value]) -> R<Value> {
    let a = this_attr(vm, this)?;
    Ok(vm.fixed(a, 5))
}

fn attr_value(vm: &mut Vm, this: Value, _: &[Value]) -> R<Value> {
    let a = this_attr(vm, this)?;
    if let Some((el, name)) = attr_owner(vm, a) {
        if let Some((_, v)) = find_attr(vm, el, &name) {
            return Ok(js_str(vm, &v));
        }
    }
    let v = vm.fixed(a, 3);
    Ok(if vm.is_string(v) { v } else { js_str(vm, "") })
}

fn set_attr_value(vm: &mut Vm, this: Value, args: &[Value]) -> R<Value> {
    let a = this_attr(vm, this)?;
    let s = str_arg(vm, args, 0)?;
    if let Some((el, name)) = attr_owner(vm, a) {
        let (uri, local) = attr_key(vm, a);
        if uri.is_some() {
            if find_attr_by_key(vm, el, uri.as_deref(), &local).is_some() {
                crate::dom::set_attr_ns(vm, el, uri.as_deref(), None, &local, &s);
                return Ok(Value::UNDEFINED);
            }
        } else if find_attr(vm, el, &name).is_some() || !name.contains(':') {
            let at = page(vm).doc.atom(&name);
            crate::dom::set_attr(vm, el, at, &s);
            return Ok(Value::UNDEFINED);
        }
    }
    let v = vm.new_str(&s);
    vm.set_fixed(a, 3, v);
    Ok(Value::UNDEFINED)
}

fn attr_owner_element(vm: &mut Vm, this: Value, _: &[Value]) -> R<Value> {
    let a = this_attr(vm, this)?;
    let w = vm.fixed(a, 1);
    match attr_owner(vm, a) {
        Some((el, name)) if find_attr(vm, el, &name).is_some() => Ok(w),
        _ => Ok(Value::NULL),
    }
}

fn attr_node_type(vm: &mut Vm, this: Value, _: &[Value]) -> R<Value> {
    this_attr(vm, this)?;
    Ok(Value::smi(2))
}

fn attr_true(vm: &mut Vm, this: Value, _: &[Value]) -> R<Value> {
    this_attr(vm, this)?;
    Ok(Value::TRUE)
}

fn attr_null(vm: &mut Vm, this: Value, _: &[Value]) -> R<Value> {
    this_attr(vm, this)?;
    Ok(Value::NULL)
}

fn attr_owner_document(vm: &mut Vm, this: Value, _: &[Value]) -> R<Value> {
    let a = this_attr(vm, this)?;
    // 要素についていれば要素の文書、外れていれば作った文書（fixed 7 は無いので根）
    let r = match node_of(vm, vm.fixed(a, 1)) {
        Some(el) => page(vm).doc.owner(el),
        None => {
            let d = vm.fixed(a, 7);
            node_of(vm, d).unwrap_or(page(vm).doc.root())
        }
    };
    Ok(wrap(vm, r))
}

/// 要素の Attr の表があるか
pub(crate) fn has_nodes(vm: &mut Vm, el: NodeId) -> bool {
    page(vm).node_cache.contains_key(&(el.index() as u32, CACHE_ATTRS))
}

/// 要素から属性 name（名前空間と局所名は uri と local、値は value だった）が消えた。その Attr を外して、表からも消す
pub(crate) fn removed(vm: &mut Vm, el: NodeId, name: &str, uri: Option<&str>, local: &str, value: &str) {
    let map = attr_map(vm, el);
    let table = vm.fixed(map, 2);
    if !vm.heap_is_object(table) {
        return;
    }
    vm.roots.push(table);
    let key = vm.key_from_str(name);
    vm.roots.push(key);
    if let Ok(a) = vm.get(table, key, table)
        && let Ok(a) = this_attr(vm, a)
        && let (u, l) = attr_key(vm, a)
        && (u.as_deref(), l.as_str()) == (uri, local) // 同じ名前で、名前空間の違う属性がありうる
    {
        if node_of(vm, vm.fixed(a, 1)) == Some(el) {
            detach(vm, a, value);
        }
        let _ = vm.set(table, key, Value::UNDEFINED, table);
    }
    vm.roots.truncate(vm.roots.len() - 2);
}

/// 外れた Attr にする（今の値を写して持つ）
fn detach(vm: &mut Vm, a: Value, value: &str) {
    let v = vm.new_str(value);
    vm.set_fixed(a, 3, v);
    if let Some(el) = node_of(vm, vm.fixed(a, 1)) {
        let d = page(vm).doc.owner(el);
        let w = wrap(vm, d);
        vm.set_fixed(a, 7, w);
    }
    vm.set_fixed(a, 1, Value::UNDEFINED);
}

// ---- NamedNodeMap ----

fn attr_map(vm: &mut Vm, el: NodeId) -> Value {
    cached(vm, el, CACHE_ATTRS, |vm, n| {
        let pr = proto(vm, iface::NAMED_NODE_MAP);
        let w = wrap(vm, n);
        let shape = vm.fixed_host_shape(pr, 3, EXOTIC);
        let o = vm.new_object(shape);
        vm.set_fixed(o, 0, vm.host_value(TAG_ATTRMAP));
        vm.set_fixed(o, 1, w);
        o
    })
}

fn this_map(vm: &mut Vm, this: Value) -> R<NodeId> {
    match el_of(vm, this, TAG_ATTRMAP) {
        Some(n) => Ok(n),
        None => Err(vm.type_error("Illegal invocation")),
    }
}

fn nth_name(vm: &Vm, el: NodeId, i: usize) -> Option<String> {
    let doc = &page(vm).doc;
    doc.attrs(el).get(i).map(|a| qualified(doc, a))
}

fn map_length(vm: &mut Vm, this: Value, _: &[Value]) -> R<Value> {
    let el = this_map(vm, this)?;
    Ok(Value::smi(page(vm).doc.attrs(el).len() as i32))
}

fn map_item(vm: &mut Vm, this: Value, args: &[Value]) -> R<Value> {
    let el = this_map(vm, this)?;
    let i = vm.to_uint32(arg(args, 0))? as usize;
    match nth_name(vm, el, i) {
        Some(n) => attr_node(vm, el, &n),
        None => Ok(Value::NULL),
    }
}

fn named(vm: &mut Vm, el: NodeId, name: &str) -> R<Value> {
    match find_attr(vm, el, name) {
        Some((n, _)) => attr_node(vm, el, &n),
        None => Ok(Value::NULL),
    }
}

fn map_get_named_item(vm: &mut Vm, this: Value, args: &[Value]) -> R<Value> {
    let el = this_map(vm, this)?;
    let name = str_arg(vm, args, 0)?;
    named(vm, el, &name)
}

fn ns_arg(vm: &mut Vm, args: &[Value], i: usize) -> R<Option<String>> {
    let v = arg(args, i);
    if v.is_nullish() {
        return Ok(None);
    }
    let s = vm.to_rust_string(v)?;
    Ok(Some(s).filter(|s| !s.is_empty()))
}

fn named_ns(vm: &mut Vm, el: NodeId, uri: Option<&str>, local: &str) -> R<Value> {
    match find_attr_by_key(vm, el, uri, local) {
        Some((n, _)) => attr_node(vm, el, &n),
        None => Ok(Value::NULL),
    }
}

fn map_get_named_item_ns(vm: &mut Vm, this: Value, args: &[Value]) -> R<Value> {
    let el = this_map(vm, this)?;
    let ns = ns_arg(vm, args, 0)?;
    let local = str_arg(vm, args, 1)?;
    named_ns(vm, el, ns.as_deref(), &local)
}

fn remove_named_ns(vm: &mut Vm, el: NodeId, uri: Option<&str>, local: &str) -> R<Value> {
    let Some((n, v)) = find_attr_by_key(vm, el, uri, local) else {
        return Err(crate::encoding::dom_error(vm, &alloc::format!("Failed to execute 'removeNamedItemNS' on 'NamedNodeMap': No item with name '{}' was found.", local), "NotFoundError"));
    };
    let a = attr_node(vm, el, &n)?;
    vm.roots.push(a);
    crate::dom::remove_attr_ns(vm, el, uri, local);
    detach(vm, a, &v);
    vm.roots.pop();
    Ok(a)
}

fn remove_named(vm: &mut Vm, el: NodeId, name: &str) -> R<Value> {
    // 名前空間つきの属性は名前空間と局所名で消す
    if let Some((uri, local)) = crate::dom::ns_attr_by_name(vm, el, name) && uri.is_some() {
        return remove_named_ns(vm, el, uri.as_deref(), &local);
    }
    let Some((n, v)) = find_attr(vm, el, name) else {
        return Err(crate::encoding::dom_error(vm, &alloc::format!("Failed to execute 'removeNamedItem' on 'NamedNodeMap': No item with name '{}' was found.", name), "NotFoundError"));
    };
    let a = attr_node(vm, el, &n)?;
    vm.roots.push(a);
    let at = page(vm).doc.atom(&n);
    crate::dom::remove_attr(vm, el, at);
    detach(vm, a, &v);
    vm.roots.pop();
    Ok(a)
}

fn map_remove_named_item(vm: &mut Vm, this: Value, args: &[Value]) -> R<Value> {
    let el = this_map(vm, this)?;
    let name = str_arg(vm, args, 0)?;
    remove_named(vm, el, &name)
}

fn map_remove_named_item_ns(vm: &mut Vm, this: Value, args: &[Value]) -> R<Value> {
    let el = this_map(vm, this)?;
    let ns = ns_arg(vm, args, 0)?;
    let local = str_arg(vm, args, 1)?;
    remove_named_ns(vm, el, ns.as_deref(), &local)
}

/// setNamedItem / setAttributeNode: Attr の名前と値を要素に入れる。前の Attr を返す
fn set_node(vm: &mut Vm, el: NodeId, a: Value) -> R<Value> {
    let a = this_attr(vm, a)?;
    let (uri, local) = attr_key(vm, a);
    // 同じ名前（名前空間つきなら名前空間と局所名）の属性
    let find = |vm: &mut Vm, el: NodeId, name: &str| match &uri {
        Some(_) => find_attr_by_key(vm, el, uri.as_deref(), &local),
        None => find_attr(vm, el, name),
    };
    let n = vm.fixed(a, 2);
    let name = vm.to_rust(n);
    if let Some(owner) = node_of(vm, vm.fixed(a, 1)) {
        if owner != el && find(vm, owner, &name).is_some() {
            return Err(crate::encoding::dom_error(vm, "Failed to execute 'setAttributeNode' on 'Element': The node provided is an attribute node that is already an attribute of another Element; attribute nodes must be explicitly cloned.", "InUseAttributeError"));
        }
    }
    let v = vm.fixed(a, 3);
    let value = if vm.is_string(v) { vm.to_rust(v) } else { String::new() };
    let old = match find(vm, el, &name) {
        Some((on, ov)) => {
            let o = attr_node(vm, el, &on)?;
            if o == a {
                return Ok(a);
            }
            vm.roots.push(o);
            detach(vm, o, &ov);
            Some(o)
        }
        None => None,
    };
    vm.roots.push(a);
    if uri.is_some() {
        let pf = vm.fixed(a, 5);
        let prefix = if vm.is_string(pf) { Some(vm.to_rust(pf)) } else { None };
        // 入れ替えるので、前の属性は先に消して末尾に入れる
        crate::dom::remove_attr_ns(vm, el, uri.as_deref(), &local);
        crate::dom::set_attr_ns(vm, el, uri.as_deref(), prefix.as_deref(), &local, &value);
    } else {
        let at = page(vm).doc.atom(&name);
        crate::dom::set_attr(vm, el, at, &value);
    }
    // a をこの要素の Attr にする
    let w = wrap(vm, el);
    vm.set_fixed(a, 1, w);
    let map = attr_map(vm, el);
    vm.roots.push(map);
    let mut table = vm.fixed(map, 2);
    if !vm.heap_is_object(table) {
        table = vm.new_plain_with(Value::NULL, 0);
        vm.set_fixed(map, 2, table);
    }
    let key = vm.key_from_str(&name);
    vm.set(table, key, a, table)?;
    vm.roots.pop();
    vm.roots.pop();
    if old.is_some() {
        vm.roots.pop();
    }
    Ok(old.unwrap_or(Value::NULL))
}

fn map_set_named_item(vm: &mut Vm, this: Value, args: &[Value]) -> R<Value> {
    let el = this_map(vm, this)?;
    set_node(vm, el, arg(args, 0))
}

fn map_get(vm: &mut Vm, o: Value, key: Value) -> R<Option<Value>> {
    let Some(el) = el_of(vm, o, TAG_ATTRMAP) else { return Ok(None) };
    if key.is_smi() {
        let i = key.as_smi();
        if i < 0 {
            return Ok(None);
        }
        return match nth_name(vm, el, i as usize) {
            Some(n) => attr_node(vm, el, &n).map(Some),
            None => Ok(None),
        };
    }
    if !vm.is_string(key) {
        return Ok(None);
    }
    let name = vm.to_rust(key);
    match find_attr(vm, el, &name) {
        Some((n, _)) => attr_node(vm, el, &n).map(Some),
        None => Ok(None),
    }
}

fn no_set(_: &mut Vm, _: Value, _: Value, _: Value) -> R<bool> {
    Ok(false)
}

fn no_delete(_: &mut Vm, _: Value, _: Value) -> R<Option<bool>> {
    Ok(None)
}

fn map_keys(vm: &mut Vm, o: Value, out: &mut Vec<Value>) -> R<()> {
    if let Some(el) = el_of(vm, o, TAG_ATTRMAP) {
        let n = page(vm).doc.attrs(el).len();
        out.extend((0..n).map(|i| Value::smi(i as i32)));
        let mut names: Vec<String> = Vec::new();
        for i in 0..n {
            if let Some(q) = nth_name(vm, el, i) {
                if !names.contains(&q) {
                    names.push(q);
                }
            }
        }
        for q in names {
            let k = vm.new_str(&q);
            vm.roots.push(k);
            out.push(k);
        }
    }
    Ok(())
}

// ---- Element / Document ----

fn attributes(vm: &mut Vm, this: Value, _: &[Value]) -> R<Value> {
    let el = this_element(vm, this)?;
    Ok(attr_map(vm, el))
}

fn get_attribute_node(vm: &mut Vm, this: Value, args: &[Value]) -> R<Value> {
    let el = this_element(vm, this)?;
    let name = str_arg(vm, args, 0)?;
    named(vm, el, &name)
}

fn get_attribute_node_ns(vm: &mut Vm, this: Value, args: &[Value]) -> R<Value> {
    let el = this_element(vm, this)?;
    let ns = ns_arg(vm, args, 0)?;
    let local = str_arg(vm, args, 1)?;
    named_ns(vm, el, ns.as_deref(), &local)
}

fn set_attribute_node(vm: &mut Vm, this: Value, args: &[Value]) -> R<Value> {
    let el = this_element(vm, this)?;
    set_node(vm, el, arg(args, 0))
}

fn remove_attribute_node(vm: &mut Vm, this: Value, args: &[Value]) -> R<Value> {
    let el = this_element(vm, this)?;
    let a = this_attr(vm, arg(args, 0))?;
    let owned = node_of(vm, vm.fixed(a, 1)) == Some(el);
    let n = vm.fixed(a, 2);
    let name = vm.to_rust(n);
    if !owned || find_attr(vm, el, &name).is_none() {
        return Err(crate::encoding::dom_error(vm, "Failed to execute 'removeAttributeNode' on 'Element': The node provided is owned by another element.", "NotFoundError"));
    }
    remove_named(vm, el, &name)
}

fn create_attribute(vm: &mut Vm, this: Value, args: &[Value]) -> R<Value> {
    let d = crate::binding::this_doc(vm, this)?;
    let name = str_arg(vm, args, 0)?;
    if name.is_empty() || name.bytes().any(|b| matches!(b, b' ' | b'\t' | b'\n' | b'\x0c' | b'\r' | b'/' | b'>' | b'=' | 0)) {
        return Err(crate::encoding::dom_error(vm, &alloc::format!("Failed to execute 'createAttribute' on 'Document': The localName provided ('{}') contains an invalid character.", name), "InvalidCharacterError"));
    }
    let e = vm.new_str("");
    let name = if crate::binding::is_html_doc(vm, d) { name.to_ascii_lowercase() } else { name };
    let a = new_attr(vm, Value::UNDEFINED, &name, e);
    let w = wrap(vm, d);
    vm.set_fixed(a, 7, w);
    Ok(a)
}

fn create_attribute_ns(vm: &mut Vm, this: Value, args: &[Value]) -> R<Value> {
    let d = crate::binding::this_doc(vm, this)?;
    let ns = ns_arg(vm, args, 0)?;
    let q = str_arg(vm, args, 1)?;
    let (ns, prefix, local) = crate::dom::validate_and_extract(vm, ns.as_deref(), &q, "createAttributeNS")?;
    let e = vm.new_str("");
    let a = new_attr(vm, Value::UNDEFINED, &q, e);
    vm.roots.push(a);
    set_parts(vm, a, ns, prefix, local);
    vm.roots.pop();
    let w = wrap(vm, d);
    vm.set_fixed(a, 7, w);
    Ok(a)
}

pub(crate) fn init(vm: &mut Vm) {
    exotic::register(vm, TAG_DATASET, Handlers { get: dataset_get, set: dataset_set, delete: dataset_delete, keys: dataset_keys, caps: |_, _| HOST_NAMED_GETTER | HOST_NAMED_SETTER | HOST_NAMED_DELETER });
    exotic::register(vm, TAG_ATTRMAP, Handlers { get: map_get, set: no_set, delete: no_delete, keys: map_keys, caps: |_, _| HOST_INDEXED_GETTER | HOST_NAMED_GETTER | HOST_UNENUMERABLE_NAMES });
    for i in [iface::HTML_ELEMENT, iface::SVG_ELEMENT] {
        let o = proto(vm, i);
        accessor(vm, o, "dataset", Some(dataset), None);
    }
    let el = proto(vm, iface::ELEMENT);
    accessor(vm, el, "attributes", Some(attributes), None);
    method(vm, el, "getAttributeNode", 1, get_attribute_node);
    method(vm, el, "getAttributeNodeNS", 2, get_attribute_node_ns);
    method(vm, el, "setAttributeNode", 1, set_attribute_node);
    method(vm, el, "setAttributeNodeNS", 1, set_attribute_node);
    method(vm, el, "removeAttributeNode", 1, remove_attribute_node);

    let m = proto(vm, iface::NAMED_NODE_MAP);
    accessor(vm, m, "length", Some(map_length), None);
    method(vm, m, "item", 1, map_item);
    method(vm, m, "getNamedItem", 1, map_get_named_item);
    method(vm, m, "getNamedItemNS", 2, map_get_named_item_ns);
    method(vm, m, "setNamedItem", 1, map_set_named_item);
    method(vm, m, "setNamedItemNS", 1, map_set_named_item);
    method(vm, m, "removeNamedItem", 1, map_remove_named_item);
    method(vm, m, "removeNamedItemNS", 2, map_remove_named_item_ns);

    let a = proto(vm, iface::ATTR);
    for n in ["name", "nodeName"] {
        accessor(vm, a, n, Some(attr_name), None);
    }
    accessor(vm, a, "localName", Some(attr_local_name), None);
    accessor(vm, a, "namespaceURI", Some(attr_namespace_uri), None);
    accessor(vm, a, "prefix", Some(attr_prefix), None);
    for n in ["value", "nodeValue", "textContent"] {
        accessor(vm, a, n, Some(attr_value), Some(set_attr_value));
    }
    accessor(vm, a, "ownerElement", Some(attr_owner_element), None);
    accessor(vm, a, "nodeType", Some(attr_node_type), None);
    accessor(vm, a, "specified", Some(attr_true), None);
    for n in ["parentNode", "parentElement", "firstChild", "lastChild", "previousSibling", "nextSibling"] {
        accessor(vm, a, n, Some(attr_null), None);
    }
    accessor(vm, a, "ownerDocument", Some(attr_owner_document), None);

    let d = proto(vm, iface::DOCUMENT);
    method(vm, d, "createAttribute", 1, create_attribute);
    method(vm, d, "createAttributeNS", 2, create_attribute_ns);
    let _ = NodeKind::Element;
}
