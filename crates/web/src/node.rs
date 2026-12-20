//! Node・Element・Document の基本（読み取り）。書き換えと検索は dom.rs

use alloc::string::String;

use engine::{NodeId, NodeKind, names};
use i3engine_js::builtins::{accessor, method};
use i3engine_js::{R, Value, Vm};

use crate::binding::{iface, js_str, js_str_opt, proto, str_arg, this_element, this_node, wrap, wrap_opt};
use crate::page;

pub(crate) fn init(vm: &mut Vm) {
    let node = proto(vm, iface::NODE);
    for (name, v) in [
        ("ELEMENT_NODE", 1),
        ("TEXT_NODE", 3),
        ("COMMENT_NODE", 8),
        ("DOCUMENT_NODE", 9),
        ("DOCUMENT_TYPE_NODE", 10),
        ("DOCUMENT_FRAGMENT_NODE", 11),
        ("ATTRIBUTE_NODE", 2),
        ("CDATA_SECTION_NODE", 4),
        ("PROCESSING_INSTRUCTION_NODE", 7),
        ("DOCUMENT_POSITION_DISCONNECTED", 1),
        ("DOCUMENT_POSITION_PRECEDING", 2),
        ("DOCUMENT_POSITION_FOLLOWING", 4),
        ("DOCUMENT_POSITION_CONTAINS", 8),
        ("DOCUMENT_POSITION_CONTAINED_BY", 16),
        ("DOCUMENT_POSITION_IMPLEMENTATION_SPECIFIC", 32),
    ] {
        crate::binding::iface_constant(vm, iface::NODE, name, Value::smi(v));
    }
    accessor(vm, node, "nodeType", Some(node_type), None);
    accessor(vm, node, "nodeName", Some(node_name), None);
    accessor(vm, node, "parentNode", Some(parent_node), None);
    accessor(vm, node, "parentElement", Some(parent_element), None);
    accessor(vm, node, "firstChild", Some(first_child), None);
    accessor(vm, node, "lastChild", Some(last_child), None);
    accessor(vm, node, "nextSibling", Some(next_sibling), None);
    accessor(vm, node, "previousSibling", Some(previous_sibling), None);
    accessor(vm, node, "ownerDocument", Some(owner_document), None);
    accessor(vm, node, "isConnected", Some(is_connected), None);
    method(vm, node, "hasChildNodes", 0, has_child_nodes);
    method(vm, node, "contains", 1, contains);

    let el = proto(vm, iface::ELEMENT);
    accessor(vm, el, "tagName", Some(tag_name), None);
    accessor(vm, el, "localName", Some(local_name), None);
    accessor(vm, el, "prefix", Some(prefix), None);
    method(vm, el, "getAttribute", 1, get_attribute);
    method(vm, el, "hasAttribute", 1, has_attribute);

    let doc = proto(vm, iface::DOCUMENT);
    accessor(vm, doc, "documentElement", Some(document_element), None);
    accessor(vm, doc, "head", Some(head), None);
    accessor(vm, doc, "body", Some(body), None);
    method(vm, doc, "getElementById", 1, get_element_by_id);
}

fn node_type(vm: &mut Vm, this: Value, _: &[Value]) -> R<Value> {
    let n = this_node(vm, this)?;
    let t = match page(vm).doc.kind(n) {
        NodeKind::Element => 1,
        NodeKind::Text if page(vm).doc.is_cdata(n) => 4,
        NodeKind::Text => 3,
        NodeKind::ProcessingInstruction => 7,
        NodeKind::Comment => 8,
        NodeKind::Document => 9,
        NodeKind::Doctype => 10,
        NodeKind::TemplateContent | NodeKind::DocumentFragment => 11,
    };
    Ok(Value::smi(t))
}

/// 要素の名前（接頭辞つき。HTML の要素は大文字）
fn qualified_upper(vm: &Vm, n: NodeId) -> String {
    let doc = &page(vm).doc;
    let name = doc.atoms().name(doc.tag(n));
    let mut q = String::new();
    if let Some(p) = doc.prefix(n) {
        q.push_str(p);
        q.push(':');
    }
    q.push_str(name);
    if doc.namespace(n) == engine::Namespace::Html { q.make_ascii_uppercase() }
    q
}

fn node_name(vm: &mut Vm, this: Value, _: &[Value]) -> R<Value> {
    let n = this_node(vm, this)?;
    let s = match page(vm).doc.kind(n) {
        NodeKind::Element => qualified_upper(vm, n),
        NodeKind::Text if page(vm).doc.is_cdata(n) => String::from("#cdata-section"),
        NodeKind::Text => String::from("#text"),
        NodeKind::Comment => String::from("#comment"),
        NodeKind::Document => String::from("#document"),
        NodeKind::TemplateContent | NodeKind::DocumentFragment => String::from("#document-fragment"),
        NodeKind::Doctype => String::from(page(vm).doc.doctype(n).map(|d| d.name).unwrap_or("html")),
        NodeKind::ProcessingInstruction => String::from(page(vm).doc.pi_target(n)),
    };
    Ok(js_str(vm, &s))
}

fn parent_node(vm: &mut Vm, this: Value, _: &[Value]) -> R<Value> {
    let n = this_node(vm, this)?;
    let p = page(vm).doc.parent(n);
    Ok(wrap_opt(vm, p))
}

fn parent_element(vm: &mut Vm, this: Value, _: &[Value]) -> R<Value> {
    let n = this_node(vm, this)?;
    let doc = &page(vm).doc;
    let p = doc.parent(n).filter(|&p| doc.kind(p) == NodeKind::Element);
    Ok(wrap_opt(vm, p))
}

fn first_child(vm: &mut Vm, this: Value, _: &[Value]) -> R<Value> {
    let n = this_node(vm, this)?;
    let c = page(vm).doc.first_child(n);
    Ok(wrap_opt(vm, c))
}

fn last_child(vm: &mut Vm, this: Value, _: &[Value]) -> R<Value> {
    let n = this_node(vm, this)?;
    let c = page(vm).doc.last_child(n);
    Ok(wrap_opt(vm, c))
}

fn next_sibling(vm: &mut Vm, this: Value, _: &[Value]) -> R<Value> {
    let n = this_node(vm, this)?;
    let c = page(vm).doc.next_sibling(n);
    Ok(wrap_opt(vm, c))
}

fn previous_sibling(vm: &mut Vm, this: Value, _: &[Value]) -> R<Value> {
    let n = this_node(vm, this)?;
    let c = page(vm).doc.prev_sibling(n);
    Ok(wrap_opt(vm, c))
}

/// 子孫のテキストをつなげたもの
pub fn descendant_text(vm: &Vm, n: NodeId) -> String {
    let doc = &page(vm).doc;
    let mut s = String::new();
    for d in doc.descendants(n) {
        if doc.kind(d) == NodeKind::Text {
            s.push_str(doc.text(d));
        }
    }
    s
}

pub(crate) fn text_content(vm: &mut Vm, this: Value, _: &[Value]) -> R<Value> {
    let n = this_node(vm, this)?;
    let s = match page(vm).doc.kind(n) {
        NodeKind::Document | NodeKind::Doctype => return Ok(Value::NULL),
        NodeKind::Text | NodeKind::Comment | NodeKind::ProcessingInstruction => String::from(page(vm).doc.text(n)),
        _ => descendant_text(vm, n),
    };
    Ok(js_str(vm, &s))
}

fn owner_document(vm: &mut Vm, this: Value, _: &[Value]) -> R<Value> {
    let n = this_node(vm, this)?;
    let doc = &page(vm).doc;
    if doc.kind(n) == NodeKind::Document {
        return Ok(Value::NULL);
    }
    let r = doc.owner(n);
    Ok(wrap(vm, r))
}

fn is_connected(vm: &mut Vm, this: Value, _: &[Value]) -> R<Value> {
    let n = this_node(vm, this)?;
    let doc = &page(vm).doc;
    Ok(Value::bool(doc.kind(crate::shadow::including_root(doc, n)) == NodeKind::Document))
}

fn has_child_nodes(vm: &mut Vm, this: Value, _: &[Value]) -> R<Value> {
    let n = this_node(vm, this)?;
    Ok(Value::bool(page(vm).doc.first_child(n).is_some()))
}

fn contains(vm: &mut Vm, this: Value, args: &[Value]) -> R<Value> {
    let n = this_node(vm, this)?;
    let Some(mut o) = crate::binding::node_of(vm, i3engine_js::builtins::arg(args, 0)) else { return Ok(Value::FALSE) };
    let doc = &page(vm).doc;
    loop {
        if o == n {
            return Ok(Value::TRUE);
        }
        match doc.parent(o) {
            Some(p) => o = p,
            None => return Ok(Value::FALSE),
        }
    }
}

fn tag_name(vm: &mut Vm, this: Value, _: &[Value]) -> R<Value> {
    let n = this_element(vm, this)?;
    let s = qualified_upper(vm, n);
    Ok(js_str(vm, &s))
}

fn prefix(vm: &mut Vm, this: Value, _: &[Value]) -> R<Value> {
    let n = this_element(vm, this)?;
    let s = page(vm).doc.prefix(n).map(String::from);
    Ok(crate::binding::js_str_opt(vm, s.as_deref()))
}

fn local_name(vm: &mut Vm, this: Value, _: &[Value]) -> R<Value> {
    let n = this_element(vm, this)?;
    let doc = &page(vm).doc;
    let s = String::from(doc.atoms().name(doc.tag(n)));
    Ok(js_str(vm, &s))
}

/// 属性の値（名前は HTML 文書の HTML の要素なら小文字にして探す）
pub fn attr_by_name(vm: &Vm, n: NodeId, name: &str) -> Option<String> {
    let doc = &page(vm).doc;
    let lower;
    let name = if doc.namespace(n) == engine::Namespace::Html && name.bytes().any(|b| b.is_ascii_uppercase()) && crate::binding::is_html_doc(vm, doc.owner(n)) {
        lower = name.to_ascii_lowercase();
        lower.as_str()
    } else {
        name
    };
    if let Some(v) = doc.atoms().get(name).and_then(|atom| doc.attr(n, atom)) {
        return Some(String::from(v));
    }
    // 名前空間つきの属性（接頭辞つきの名前で探す）
    doc.attrs(n).iter().filter(|a| a.ns != engine::AttrNamespace::None).find(|a| doc.attr_qualified(a) == name).map(|a| String::from(doc.attr_value(a)))
}

pub(crate) fn id(vm: &mut Vm, this: Value, _: &[Value]) -> R<Value> {
    let n = this_element(vm, this)?;
    let s = String::from(page(vm).doc.attr(n, names::ID).unwrap_or(""));
    Ok(js_str(vm, &s))
}

pub(crate) fn class_name(vm: &mut Vm, this: Value, _: &[Value]) -> R<Value> {
    let n = this_element(vm, this)?;
    let s = String::from(page(vm).doc.attr(n, names::CLASS).unwrap_or(""));
    Ok(js_str(vm, &s))
}

fn get_attribute(vm: &mut Vm, this: Value, args: &[Value]) -> R<Value> {
    let n = this_element(vm, this)?;
    let name = str_arg(vm, args, 0)?;
    let v = attr_by_name(vm, n, &name);
    Ok(js_str_opt(vm, v.as_deref()))
}

fn has_attribute(vm: &mut Vm, this: Value, args: &[Value]) -> R<Value> {
    let n = this_element(vm, this)?;
    let name = str_arg(vm, args, 0)?;
    Ok(Value::bool(attr_by_name(vm, n, &name).is_some()))
}

fn document_element(vm: &mut Vm, this: Value, _: &[Value]) -> R<Value> {
    let n = this_node(vm, this)?;
    let doc = &page(vm).doc;
    let e = doc.children(n).find(|&k| doc.kind(k) == NodeKind::Element);
    Ok(wrap_opt(vm, e))
}

/// html の子で、名前が name の最初の要素
fn html_child(vm: &Vm, doc_node: NodeId, name: engine::Atom) -> Option<NodeId> {
    let doc = &page(vm).doc;
    let html = doc.children(doc_node).find(|&k| doc.kind(k) == NodeKind::Element)?;
    doc.children(html).find(|&k| doc.is_html(k, name))
}

fn head(vm: &mut Vm, this: Value, _: &[Value]) -> R<Value> {
    let n = this_node(vm, this)?;
    let h = html_child(vm, n, names::HEAD);
    Ok(wrap_opt(vm, h))
}

fn body(vm: &mut Vm, this: Value, _: &[Value]) -> R<Value> {
    let n = this_node(vm, this)?;
    let b = html_child(vm, n, names::BODY);
    Ok(wrap_opt(vm, b))
}

pub(crate) fn title(vm: &mut Vm, this: Value, _: &[Value]) -> R<Value> {
    let n = this_node(vm, this)?;
    let doc = &page(vm).doc;
    let t = doc.descendants(n).find(|&d| doc.is_html(d, names::TITLE));
    let s = match t {
        Some(t) => {
            let s = descendant_text(vm, t);
            // 空白をまとめて前後を落とす
            s.split_ascii_whitespace().collect::<alloc::vec::Vec<_>>().join(" ")
        }
        None => String::new(),
    };
    Ok(js_str(vm, &s))
}

pub(crate) fn get_element_by_id(vm: &mut Vm, this: Value, args: &[Value]) -> R<Value> {
    let n = this_node(vm, this)?;
    let want = str_arg(vm, args, 0)?;
    let e = page(vm).doc.element_by_id(n, &want);
    Ok(wrap_opt(vm, e))
}
