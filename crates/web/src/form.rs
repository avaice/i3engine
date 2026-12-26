//! フォームの部品: value・checked・選択肢・選択範囲・form.submit() など
//!
//! 値はアプリと同じ所（Document::user_value）に持つ。入力欄は文字、チェックは "1" か ""、
//! select は選んだ option のノードの番号（複数選択の select だけは State::picked）。

use alloc::string::String;
use alloc::vec::Vec;

use engine::{Namespace, NodeId, NodeKind, names};
use i3engine_js::builtins::{accessor, arg, method};
use i3engine_js::{R, Value, Vm};

use crate::binding::{iface, js_str, node_of, proto, str_arg, this_element, wrap, wrap_opt};
use crate::events::{self, Target};
use crate::lists::{self, Kind};
use crate::page;
use crate::reflect::{child_text, ret_str};

// ---- 種類 ----

const INPUT_TYPES: &[&str] = &[
    "hidden", "text", "search", "tel", "url", "email", "password", "date", "month", "week", "time", "datetime-local", "number", "range",
    "color", "checkbox", "radio", "file", "submit", "image", "reset", "button",
];

/// input の type（小文字。知らないものは "text"）
pub(crate) fn input_type(vm: &Vm, el: NodeId) -> &'static str {
    match page(vm).doc.attr(el, names::TYPE) {
        None => "text",
        Some(t) => INPUT_TYPES.iter().find(|k| k.eq_ignore_ascii_case(t)).copied().unwrap_or("text"),
    }
}

fn is(vm: &Vm, el: NodeId, tag: engine::Atom) -> bool {
    page(vm).doc.is_html(el, tag)
}

fn button_type(vm: &Vm, el: NodeId) -> &'static str {
    match page(vm).doc.attr(el, names::TYPE) {
        Some(t) if t.eq_ignore_ascii_case("reset") => "reset",
        Some(t) if t.eq_ignore_ascii_case("button") => "button",
        Some(t) if t.eq_ignore_ascii_case("submit") => "submit",
        // Auto の状態
        _ if page(vm).doc.attr(el, names::COMMAND).is_some() || page(vm).doc.attr(el, names::COMMANDFOR).is_some() => "button",
        _ => "submit",
    }
}

/// 選択範囲を持てる入力欄か
fn has_selection(vm: &Vm, el: NodeId) -> bool {
    is(vm, el, names::TEXTAREA) || (is(vm, el, names::INPUT) && matches!(input_type(vm, el), "text" | "search" | "url" | "tel" | "password"))
}

fn units(s: &str) -> u32 {
    s.encode_utf16().count() as u32
}

// ---- フォームの持ち主・ラベル ----

fn ancestor(vm: &Vm, el: NodeId, tag: engine::Atom) -> Option<NodeId> {
    let doc = &page(vm).doc;
    let mut at = doc.parent(el);
    while let Some(n) = at {
        if doc.is_html(n, tag) {
            return Some(n);
        }
        at = doc.parent(n);
    }
    None
}

/// 部品のフォーム（form 属性か、祖先の form）
pub(crate) fn form_owner(vm: &Vm, el: NodeId) -> Option<NodeId> {
    let p = page(vm);
    if let Some(id) = p.doc.attr(el, names::FORM).map(String::from) {
        if !p.doc.is_connected(el) {
            return None;
        }
        let root = crate::shadow::root(&p.doc, el);
        return p.doc.element_by_id(root, &id).filter(|&f| p.doc.is_html(f, names::FORM));
    }
    ancestor(vm, el, names::FORM)
}

fn listed(vm: &Vm, n: NodeId) -> bool {
    let doc = &page(vm).doc;
    doc.namespace(n) == Namespace::Html
        && (crate::custom::is_face(vm, n) || matches!(doc.tag(n), names::BUTTON | names::FIELDSET | names::INPUT | names::OBJECT | names::OUTPUT | names::SELECT | names::TEXTAREA))
}

fn labelable(vm: &Vm, n: NodeId) -> bool {
    let doc = &page(vm).doc;
    doc.namespace(n) == Namespace::Html
        && (crate::custom::is_face(vm, n)
            || match doc.tag(n) {
                names::BUTTON | names::METER | names::OUTPUT | names::PROGRESS | names::SELECT | names::TEXTAREA => true,
                names::INPUT => input_type(vm, n) != "hidden",
                _ => false,
            })
}

/// フォームの部品（elements）。image の input は含まない
fn elements_of(vm: &Vm, form: NodeId) -> Vec<NodeId> {
    let doc = &page(vm).doc;
    let scope = if doc.is_connected(form) { crate::shadow::root(doc, form) } else { form };
    doc.descendants(scope)
        .filter(|&n| doc.kind(n) == NodeKind::Element && listed(vm, n) && !(doc.is_html(n, names::INPUT) && input_type(vm, n) == "image"))
        .filter(|&n| form_owner(vm, n) == Some(form))
        .collect()
}

/// form の名前つきプロパティの対象（listed な部品と img。木の順）と、それぞれの名前（id、name の順）
fn form_named_items(vm: &Vm, form: NodeId) -> Vec<(NodeId, [Option<String>; 2])> {
    let doc = &page(vm).doc;
    let scope = if doc.is_connected(form) { crate::shadow::root(doc, form) } else { form };
    let mut out = Vec::new();
    for n in doc.descendants(scope) {
        if doc.kind(n) != NodeKind::Element || !(listed(vm, n) || doc.is_html(n, names::IMG)) || form_owner(vm, n) != Some(form) {
            continue;
        }
        let nz = |a| doc.attr(n, a).filter(|v| !v.is_empty()).map(String::from);
        out.push((n, [nz(names::ID), nz(names::NAME)]));
    }
    out
}

/// form[i]（添字）と form.foo（名前）
pub(crate) fn form_get(vm: &mut Vm, form: NodeId, key: Value) -> R<Option<Value>> {
    if key.is_smi() {
        let i = key.as_smi();
        if i < 0 {
            return Ok(None);
        }
        let items = elements_of(vm, form);
        return Ok(items.get(i as usize).map(|&n| wrap(vm, n)));
    }
    if !vm.is_string(key) {
        return Ok(None);
    }
    let name = vm.to_rust(key);
    if name.is_empty() || !page(vm).doc.has_named(&name) {
        return Ok(None);
    }
    let items: Vec<NodeId> = form_named_items(vm, form).into_iter().filter(|(_, ns)| ns.iter().flatten().any(|x| *x == name)).map(|(n, _)| n).collect();
    Ok(match items.len() {
        0 => None,
        1 => Some(wrap(vm, items[0])),
        _ => Some(lists::new_list(vm, form, Kind::Static, items, false)),
    })
}

pub(crate) fn form_keys(vm: &mut Vm, form: NodeId, out: &mut Vec<Value>) -> R<()> {
    let n = elements_of(vm, form).len();
    for i in 0..n {
        out.push(Value::smi(i as i32));
    }
    let mut all: Vec<String> = Vec::new();
    for (_, ns) in form_named_items(vm, form) {
        for x in ns.into_iter().flatten() {
            if !all.contains(&x) {
                all.push(x);
            }
        }
    }
    for x in all {
        let k = vm.new_str(&x);
        vm.roots.push(k);
        out.push(k);
    }
    Ok(())
}

/// label が指す部品
pub(crate) fn label_control(vm: &Vm, label: NodeId) -> Option<NodeId> {
    let p = page(vm);
    if let Some(id) = p.doc.attr(label, names::FOR).map(String::from) {
        let root = if p.doc.is_connected(label) { crate::shadow::root(&p.doc, label) } else { p.doc.root() };
        return p.doc.element_by_id(root, &id).filter(|&n| labelable(vm, n));
    }
    let doc = &p.doc;
    doc.descendants(label).find(|&n| doc.kind(n) == NodeKind::Element && labelable(vm, n))
}

/// ElementInternals.labels
pub(crate) fn labels_list(vm: &mut Vm, el: NodeId) -> Value {
    let l = labels_of(vm, el);
    lists::new_list(vm, el, Kind::Static, l, false)
}

fn labels_of(vm: &Vm, el: NodeId) -> Vec<NodeId> {
    let doc = &page(vm).doc;
    let mut root = el;
    while let Some(p) = doc.parent(root) {
        root = p;
    }
    doc.descendants(root).filter(|&n| doc.is_html(n, names::LABEL) && label_control(vm, n) == Some(el)).collect()
}

// ---- 値 ----

/// input / textarea の今の値
pub(crate) fn value_of(vm: &Vm, el: NodeId) -> String {
    let doc = &page(vm).doc;
    if doc.is_html(el, names::TEXTAREA) {
        return match doc.user_value(el) {
            Some(v) => String::from(v),
            None => child_text(vm, el),
        };
    }
    match input_type(vm, el) {
        "hidden" | "submit" | "image" | "reset" | "button" => String::from(doc.attr(el, names::VALUE).unwrap_or("")),
        "checkbox" | "radio" => String::from(doc.attr(el, names::VALUE).unwrap_or("on")),
        "file" => String::new(),
        _ => String::from(doc.user_value(el).or(doc.attr(el, names::VALUE)).unwrap_or("")),
    }
}

pub(crate) fn set_selection(vm: &Vm, el: NodeId, start: u32, end: u32, dir: u8) {
    let s = &mut page(vm).elems.selections;
    let i = el.index() as u32;
    match s.iter_mut().find(|e| e.0 == i) {
        Some(e) => *e = (i, start, end, dir),
        None => s.push((i, start, end, dir)),
    }
}

/// (始まり, 終わり, 向き)。なければ末尾
pub(crate) fn selection(vm: &Vm, el: NodeId) -> (u32, u32, u8) {
    let len = units(&value_of(vm, el));
    match page(vm).elems.selections.iter().find(|e| e.0 == el.index() as u32) {
        Some(&(_, a, b, d)) => (a.min(len), b.min(len), d),
        None => (len, len, 1),
    }
}

/// JS から見える選択範囲。まだ決まっていなければ先頭
fn selection_js(vm: &Vm, el: NodeId) -> (u32, u32, u8) {
    let len = units(&value_of(vm, el));
    match page(vm).elems.selections.iter().find(|e| e.0 == el.index() as u32) {
        Some(&(_, a, b, d)) => (a.min(len), b.min(len), d),
        None => (0, 0, 0),
    }
}

/// 写し（cloneNode）: 入力欄の値・チェック・indeterminate を引き継ぐ
pub(crate) fn cloned(vm: &mut Vm, from: NodeId, to: NodeId) {
    let mut pairs: Vec<(NodeId, NodeId)> = Vec::new();
    {
        let doc = &page(vm).doc;
        let (mut a, mut b) = (Some(from), Some(to));
        while let (Some(x), Some(y)) = (a, b) {
            if doc.kind(x) == NodeKind::Element && (doc.is_html(x, names::INPUT) || doc.is_html(x, names::TEXTAREA)) {
                pairs.push((x, y));
            }
            a = doc.next_in_tree(x, from);
            b = doc.next_in_tree(y, to);
        }
    }
    for (x, y) in pairs {
        let v = page(vm).doc.user_value(x).map(String::from);
        if let Some(v) = v {
            page(vm).doc.set_user_value(y, &v);
        }
        let ind = page(vm).elems.indeterminate.contains(&(x.index() as u32));
        if ind {
            page(vm).elems.indeterminate.push(y.index() as u32);
            page(vm).doc.set_state_bit(y, engine::ElementState::INDETERMINATE, true);
        }
        let f = page(vm).elems.clone_steps;
        if vm.heap_is_object(f) && is(vm, x, names::INPUT) {
            let a = crate::binding::wrap(vm, x);
            vm.roots.push(a);
            let b = crate::binding::wrap(vm, y);
            vm.roots.push(b);
            let _ = vm.call(f, Value::UNDEFINED, &[a, b]);
            vm.roots.truncate(vm.roots.len() - 2);
        }
    }
}

fn set_text_value(vm: &mut Vm, el: NodeId, v: &str) {
    let same = value_of(vm, el) == v;
    page(vm).doc.set_user_value(el, v);
    if same {
        return;
    }
    let len = units(v);
    set_selection(vm, el, len, len, 0);
}

fn value(vm: &mut Vm, this: Value, _: &[Value]) -> R<Value> {
    let el = this_element(vm, this)?;
    let s = value_of(vm, el);
    Ok(ret_str(vm, &s))
}

fn set_value(vm: &mut Vm, this: Value, args: &[Value]) -> R<Value> {
    let el = this_element(vm, this)?;
    let v = arg(args, 0);
    let s = if v == Value::NULL { String::new() } else { vm.to_rust_string(v)? };
    if is(vm, el, names::TEXTAREA) {
        set_text_value(vm, el, &s);
        return Ok(Value::UNDEFINED);
    }
    match input_type(vm, el) {
        "hidden" | "submit" | "image" | "reset" | "button" | "checkbox" | "radio" => crate::dom::set_attr(vm, el, names::VALUE, &s),
        "file" => {
            if !s.is_empty() {
                return Err(crate::encoding::dom_error(
                    vm,
                    "Failed to set the 'value' property on 'HTMLInputElement': This input element accepts a filename, which may only be programmatically set to the empty string.",
                    "InvalidStateError",
                ));
            }
        }
        t => {
            // 改行を落とす（url・email は前後の空白も）
            let mut c: String = s.chars().filter(|&ch| ch != '\n' && ch != '\r').collect();
            if t == "url" || t == "email" {
                c = String::from(c.trim());
            }
            set_text_value(vm, el, &c);
        }
    }
    Ok(Value::UNDEFINED)
}

fn checked_of(vm: &Vm, el: NodeId) -> bool {
    let doc = &page(vm).doc;
    match doc.user_value(el) {
        Some(v) if matches!(input_type(vm, el), "checkbox" | "radio") => !v.is_empty(),
        _ => doc.attr(el, names::CHECKED).is_some(),
    }
}

/// 同じグループのほかのラジオ
fn radio_group(vm: &Vm, el: NodeId) -> Vec<NodeId> {
    let doc = &page(vm).doc;
    let Some(name) = doc.attr(el, names::NAME).filter(|n| !n.is_empty()) else { return Vec::new() };
    let form = form_owner(vm, el);
    let mut root = el;
    while let Some(p) = doc.parent(root) {
        root = p;
    }
    doc.descendants(root)
        .filter(|&n| n != el && doc.is_html(n, names::INPUT) && input_type(vm, n) == "radio" && doc.attr(n, names::NAME) == Some(name) && form_owner(vm, n) == form)
        .collect()
}

fn set_checked_of(vm: &mut Vm, el: NodeId, on: bool) {
    page(vm).doc.set_user_value(el, if on { "1" } else { "" });
    if on && input_type(vm, el) == "radio" {
        for n in radio_group(vm, el) {
            page(vm).doc.set_user_value(n, "");
        }
    }
}

fn checked(vm: &mut Vm, this: Value, _: &[Value]) -> R<Value> {
    let el = this_element(vm, this)?;
    Ok(Value::bool(checked_of(vm, el)))
}

fn set_checked(vm: &mut Vm, this: Value, args: &[Value]) -> R<Value> {
    let el = this_element(vm, this)?;
    let on = vm.to_boolean(arg(args, 0));
    set_checked_of(vm, el, on);
    Ok(Value::UNDEFINED)
}

fn indeterminate(vm: &mut Vm, this: Value, _: &[Value]) -> R<Value> {
    let el = this_element(vm, this)?;
    Ok(Value::bool(page(vm).elems.indeterminate.contains(&(el.index() as u32))))
}

fn set_indeterminate(vm: &mut Vm, this: Value, args: &[Value]) -> R<Value> {
    let el = this_element(vm, this)?;
    let on = vm.to_boolean(arg(args, 0));
    let l = &mut page(vm).elems.indeterminate;
    let i = el.index() as u32;
    l.retain(|&x| x != i);
    if on {
        l.push(i);
    }
    page(vm).doc.set_state_bit(el, engine::ElementState::INDETERMINATE, on);
    Ok(Value::UNDEFINED)
}

fn value_as_number(vm: &mut Vm, this: Value, _: &[Value]) -> R<Value> {
    let el = this_element(vm, this)?;
    let n = if matches!(input_type(vm, el), "number" | "range") { value_of(vm, el).trim().parse::<f64>().unwrap_or(f64::NAN) } else { f64::NAN };
    Ok(vm.number(n))
}

fn set_value_as_number(vm: &mut Vm, this: Value, args: &[Value]) -> R<Value> {
    let el = this_element(vm, this)?;
    let n = vm.to_number(arg(args, 0))?;
    if !matches!(input_type(vm, el), "number" | "range") {
        return Err(crate::encoding::dom_error(vm, "Failed to set the 'valueAsNumber' property on 'HTMLInputElement': This input element does not support Number values.", "InvalidStateError"));
    }
    let s = if n.is_finite() {
        let v = vm.number(n);
        vm.to_rust_string(v)?
    } else {
        String::new()
    };
    set_text_value(vm, el, &s);
    Ok(Value::UNDEFINED)
}

fn input_type_js(vm: &mut Vm, this: Value, _: &[Value]) -> R<Value> {
    let el = this_element(vm, this)?;
    let t = if is(vm, el, names::TEXTAREA) {
        "textarea"
    } else if is(vm, el, names::BUTTON) {
        button_type(vm, el)
    } else if is(vm, el, names::SELECT) {
        if page(vm).doc.attr(el, names::MULTIPLE).is_some() { "select-multiple" } else { "select-one" }
    } else {
        input_type(vm, el)
    };
    Ok(js_str(vm, t))
}

fn set_input_type(vm: &mut Vm, this: Value, args: &[Value]) -> R<Value> {
    let el = this_element(vm, this)?;
    let s = str_arg(vm, args, 0)?;
    crate::dom::set_attr(vm, el, names::TYPE, &s);
    Ok(Value::UNDEFINED)
}

fn textarea_default(vm: &mut Vm, this: Value, _: &[Value]) -> R<Value> {
    let el = this_element(vm, this)?;
    let s = crate::node::descendant_text(vm, el);
    Ok(js_str(vm, &s))
}

fn set_textarea_default(vm: &mut Vm, this: Value, args: &[Value]) -> R<Value> {
    let el = this_element(vm, this)?;
    let s = str_arg(vm, args, 0)?;
    crate::reflect::replace_with_text(vm, el, &s)?;
    Ok(Value::UNDEFINED)
}

fn text_length(vm: &mut Vm, this: Value, _: &[Value]) -> R<Value> {
    let el = this_element(vm, this)?;
    Ok(Value::smi(units(&value_of(vm, el)) as i32))
}

// ---- 選択範囲 ----

fn no_selection(vm: &mut Vm, what: &str) -> Value {
    crate::encoding::dom_error(
        vm,
        &alloc::format!("Failed to execute '{}' on 'HTMLInputElement': The input element's type does not support selection.", what),
        "InvalidStateError",
    )
}

fn selection_start(vm: &mut Vm, this: Value, _: &[Value]) -> R<Value> {
    let el = this_element(vm, this)?;
    if !has_selection(vm, el) {
        return Ok(Value::NULL);
    }
    Ok(Value::smi(selection_js(vm, el).0 as i32))
}

fn selection_end(vm: &mut Vm, this: Value, _: &[Value]) -> R<Value> {
    let el = this_element(vm, this)?;
    if !has_selection(vm, el) {
        return Ok(Value::NULL);
    }
    Ok(Value::smi(selection_js(vm, el).1 as i32))
}

fn selection_direction(vm: &mut Vm, this: Value, _: &[Value]) -> R<Value> {
    let el = this_element(vm, this)?;
    if !has_selection(vm, el) {
        return Ok(Value::NULL);
    }
    Ok(js_str(vm, match selection_js(vm, el).2 { 2 => "backward", 1 => "forward", _ => "none" }))
}

fn dir_code(s: &str) -> u8 {
    match s {
        "backward" => 2,
        "forward" => 1,
        _ => 0,
    }
}

fn set_range(vm: &mut Vm, el: NodeId, start: u32, end: u32, dir: u8) {
    let len = units(&value_of(vm, el));
    let end = end.min(len);
    let start = start.min(end);
    set_selection(vm, el, start, end, dir);
}

fn set_selection_start(vm: &mut Vm, this: Value, args: &[Value]) -> R<Value> {
    let el = this_element(vm, this)?;
    if !has_selection(vm, el) {
        return Err(no_selection(vm, "selectionStart"));
    }
    let s = vm.to_uint32(arg(args, 0))?;
    let (_, e, d) = selection_js(vm, el);
    set_range(vm, el, s, e.max(s), d);
    Ok(Value::UNDEFINED)
}

fn set_selection_end(vm: &mut Vm, this: Value, args: &[Value]) -> R<Value> {
    let el = this_element(vm, this)?;
    if !has_selection(vm, el) {
        return Err(no_selection(vm, "selectionEnd"));
    }
    let e = vm.to_uint32(arg(args, 0))?;
    let (s, _, d) = selection_js(vm, el);
    set_range(vm, el, s, e, d);
    Ok(Value::UNDEFINED)
}

fn set_selection_direction(vm: &mut Vm, this: Value, args: &[Value]) -> R<Value> {
    let el = this_element(vm, this)?;
    if !has_selection(vm, el) {
        return Err(no_selection(vm, "selectionDirection"));
    }
    let d = str_arg(vm, args, 0)?;
    let (s, e, _) = selection_js(vm, el);
    set_range(vm, el, s, e, dir_code(&d));
    Ok(Value::UNDEFINED)
}

fn set_selection_range(vm: &mut Vm, this: Value, args: &[Value]) -> R<Value> {
    let el = this_element(vm, this)?;
    if !has_selection(vm, el) {
        return Err(no_selection(vm, "setSelectionRange"));
    }
    let s = vm.to_uint32(arg(args, 0))?;
    let e = vm.to_uint32(arg(args, 1))?;
    let d = if args.len() > 2 && args[2] != Value::UNDEFINED { str_arg(vm, args, 2)? } else { String::new() };
    set_range(vm, el, s, e, dir_code(&d));
    Ok(Value::UNDEFINED)
}

fn select_all(vm: &mut Vm, this: Value, _: &[Value]) -> R<Value> {
    let el = this_element(vm, this)?;
    if has_selection(vm, el) {
        let len = units(&value_of(vm, el));
        set_selection(vm, el, 0, len, 0);
    }
    Ok(Value::UNDEFINED)
}

/// setRangeText(文字, 始まり?, 終わり?, mode?)
fn set_range_text(vm: &mut Vm, this: Value, args: &[Value]) -> R<Value> {
    let el = this_element(vm, this)?;
    if !has_selection(vm, el) {
        return Err(no_selection(vm, "setRangeText"));
    }
    if args.is_empty() {
        return Err(vm.type_error("Failed to execute 'setRangeText': 1 argument required, but only 0 present."));
    }
    let rep = str_arg(vm, args, 0)?;
    let (cs, ce, d) = selection_js(vm, el);
    let (s, e) = if args.len() >= 3 { (vm.to_uint32(args[1])?, vm.to_uint32(args[2])?) } else { (cs, ce) };
    if s > e {
        return Err(crate::encoding::dom_error(vm, "Failed to execute 'setRangeText' on 'HTMLInputElement': The provided start value is larger than the provided end value.", "IndexSizeError"));
    }
    let mode = if args.len() >= 4 { str_arg(vm, args, 3)? } else { String::from("preserve") };
    let old: Vec<u16> = value_of(vm, el).encode_utf16().collect();
    let len = old.len() as u32;
    let (s, e) = (s.min(len), e.min(len));
    let r: Vec<u16> = rep.encode_utf16().collect();
    let mut nv: Vec<u16> = old[..s as usize].to_vec();
    nv.extend_from_slice(&r);
    nv.extend_from_slice(&old[e as usize..]);
    let text = String::from_utf16_lossy(&nv);
    page(vm).doc.set_user_value(el, &text);
    let rl = r.len() as u32;
    let new_end = s + rl;
    let (ns, ne) = match mode.as_str() {
        "select" => (s, new_end),
        "start" => (s, s),
        "end" => (new_end, new_end),
        _ => {
            let delta = rl as i64 - (e - s) as i64;
            let adj = |x: u32| -> u32 {
                if x > e {
                    (x as i64 + delta) as u32
                } else if x > s {
                    s
                } else {
                    x
                }
            };
            let a = adj(cs);
            let b = if ce > e { (ce as i64 + delta) as u32 } else if ce > s { new_end } else { ce };
            (a, b)
        }
    };
    set_selection(vm, el, ns, ne, d);
    Ok(Value::UNDEFINED)
}

// ---- select / option ----

fn options_of(vm: &Vm, sel: NodeId) -> Vec<NodeId> {
    let doc = &page(vm).doc;
    doc.descendants(sel).filter(|&n| doc.is_html(n, names::OPTION) && select_of(doc, n) == Some(sel)).collect()
}

/// option の select（間に option・hr・別の select があれば持たない）
fn select_of(doc: &engine::Document, opt: NodeId) -> Option<NodeId> {
    let mut at = doc.parent(opt);
    while let Some(p) = at {
        if doc.is_html(p, names::SELECT) {
            return Some(p);
        }
        if doc.is_html(p, names::OPTION) || doc.is_html(p, names::HR) || doc.is_html(p, names::DATALIST) {
            return None;
        }
        at = doc.parent(p);
    }
    None
}

fn is_multiple(vm: &Vm, sel: NodeId) -> bool {
    page(vm).doc.attr(sel, names::MULTIPLE).is_some()
}

/// options の選ばれているか（options と同じ順）
fn selectedness(vm: &Vm, sel: NodeId, opts: &[NodeId]) -> Vec<bool> {
    let doc = &page(vm).doc;
    let st = &page(vm).elems;
    if is_multiple(vm, sel) {
        return opts
            .iter()
            .map(|&o| match st.picked.iter().find(|e| e.0 == o.index() as u32) {
                Some(e) => e.1,
                None => doc.attr(o, names::SELECTED).is_some(),
            })
            .collect();
    }
    if doc.user_value(sel) == Some("none") {
        return alloc::vec![false; opts.len()];
    }
    let picked = doc.user_value(sel).and_then(|v| v.parse::<usize>().ok());
    let size = doc.attr(sel, names::SIZE).and_then(crate::reflect::parse_int).unwrap_or(1);
    let chosen = opts
        .iter()
        .position(|n| Some(n.index()) == picked)
        .or_else(|| opts.iter().position(|&n| doc.attr(n, names::SELECTED).is_some()))
        .or_else(|| if size <= 1 { opts.iter().position(|&n| doc.attr(n, names::DISABLED).is_none()) } else { None });
    (0..opts.len()).map(|i| Some(i) == chosen).collect()
}

/// 文書の外で選んだ option が select に入ったら、その option を選ぶ
pub(crate) fn inserted(vm: &mut Vm) {
    let p = page(vm);
    let mut chosen: Vec<(NodeId, u32)> = Vec::new();
    for &(opt, _) in p.elems.picked.iter().filter(|e| e.1) {
        let sel = select_of(&p.doc, NodeId::from_index(opt as usize)).filter(|&sel| p.doc.attr(sel, names::MULTIPLE).is_none());
        chosen.extend(sel.map(|sel| (sel, opt)));
    }
    for (sel, opt) in chosen {
        p.elems.picked.retain(|e| e.0 != opt);
        p.doc.set_user_value(sel, &alloc::format!("{opt}"));
    }
}

/// option を選ぶ（i が None なら外す）
fn select_index(vm: &mut Vm, sel: NodeId, i: Option<usize>) {
    let opts = options_of(vm, sel);
    if is_multiple(vm, sel) {
        let st = &mut page(vm).elems;
        for (k, o) in opts.iter().enumerate() {
            let idx = o.index() as u32;
            st.picked.retain(|e| e.0 != idx);
            st.picked.push((idx, Some(k) == i));
        }
        return;
    }
    // 何も選ばない状態は "none"
    let v = match i.and_then(|i| opts.get(i)) {
        Some(o) => alloc::format!("{}", o.index()),
        None => String::from("none"),
    };
    page(vm).doc.set_user_value(sel, &v);
}

/// option のアクセスキー: 選ぶ（multiple なら切り替える）。変わったら select に input と change
pub(crate) fn option_command(vm: &mut Vm, opt: NodeId) {
    let Some(sel) = owner_select(vm, opt) else { return };
    if page(vm).doc.attr(opt, names::DISABLED).is_some() {
        return;
    }
    let opts = options_of(vm, sel);
    let Some(k) = opts.iter().position(|&o| o == opt) else { return };
    let before = selectedness(vm, sel, &opts);
    if is_multiple(vm, sel) {
        let idx = opt.index() as u32;
        let on = !before[k];
        for (i, &o) in opts.iter().enumerate() {
            let oi = o.index() as u32;
            let v = if i == k { on } else { before[i] };
            let st = &mut page(vm).elems;
            st.picked.retain(|e| e.0 != oi);
            st.picked.push((oi, v));
        }
        let _ = idx;
    } else {
        if before[k] {
            return;
        }
        select_index(vm, sel, Some(k));
    }
    let _ = fire_simple(vm, sel, "input");
    let _ = fire_simple(vm, sel, "change");
}

fn owner_select(vm: &Vm, opt: NodeId) -> Option<NodeId> {
    select_of(&page(vm).doc, opt)
}

/// 空白をまとめて前後を落とす
fn collapse_ws(s: &str) -> String {
    let mut out = String::new();
    for w in s.split_ascii_whitespace() {
        if !out.is_empty() {
            out.push(' ');
        }
        out.push_str(w);
    }
    out
}

fn option_text(vm: &Vm, o: NodeId) -> String {
    collapse_ws(&crate::node::descendant_text(vm, o))
}

fn option_value(vm: &Vm, o: NodeId) -> String {
    match page(vm).doc.attr(o, names::VALUE) {
        Some(v) => String::from(v),
        None => option_text(vm, o),
    }
}

fn selected_index(vm: &mut Vm, this: Value, _: &[Value]) -> R<Value> {
    let el = this_element(vm, this)?;
    let opts = options_of(vm, el);
    let s = selectedness(vm, el, &opts);
    Ok(Value::smi(s.iter().position(|&b| b).map(|i| i as i32).unwrap_or(-1)))
}

fn set_selected_index(vm: &mut Vm, this: Value, args: &[Value]) -> R<Value> {
    let el = this_element(vm, this)?;
    let i = vm.to_int32(arg(args, 0))?;
    select_index(vm, el, if i >= 0 { Some(i as usize) } else { None });
    Ok(Value::UNDEFINED)
}

fn select_value(vm: &mut Vm, this: Value, _: &[Value]) -> R<Value> {
    let el = this_element(vm, this)?;
    let opts = options_of(vm, el);
    let s = selectedness(vm, el, &opts);
    let v = s.iter().position(|&b| b).map(|i| option_value(vm, opts[i])).unwrap_or_default();
    Ok(js_str(vm, &v))
}

fn set_select_value(vm: &mut Vm, this: Value, args: &[Value]) -> R<Value> {
    let el = this_element(vm, this)?;
    let v = arg(args, 0);
    let s = if v == Value::NULL { String::new() } else { vm.to_rust_string(v)? };
    let opts = options_of(vm, el);
    let i = opts.iter().position(|&o| option_value(vm, o) == s);
    select_index(vm, el, i);
    Ok(Value::UNDEFINED)
}

fn select_options(vm: &mut Vm, this: Value, _: &[Value]) -> R<Value> {
    let el = this_element(vm, this)?;
    let opts = options_of(vm, el);
    Ok(lists::new_list(vm, el, Kind::Static, opts, true))
}

fn selected_options(vm: &mut Vm, this: Value, _: &[Value]) -> R<Value> {
    let el = this_element(vm, this)?;
    let opts = options_of(vm, el);
    let s = selectedness(vm, el, &opts);
    let picked: Vec<NodeId> = opts.iter().zip(s.iter()).filter(|(_, b)| **b).map(|(o, _)| *o).collect();
    Ok(lists::new_list(vm, el, Kind::Static, picked, true))
}

fn select_length(vm: &mut Vm, this: Value, _: &[Value]) -> R<Value> {
    let el = this_element(vm, this)?;
    Ok(Value::smi(options_of(vm, el).len() as i32))
}

fn select_item(vm: &mut Vm, this: Value, args: &[Value]) -> R<Value> {
    let el = this_element(vm, this)?;
    let i = vm.to_uint32(arg(args, 0))? as usize;
    let o = options_of(vm, el).get(i).copied();
    Ok(wrap_opt(vm, o))
}

fn select_named_item(vm: &mut Vm, this: Value, args: &[Value]) -> R<Value> {
    let el = this_element(vm, this)?;
    let name = str_arg(vm, args, 0)?;
    let o = {
        let doc = &page(vm).doc;
        options_of(vm, el).into_iter().find(|&o| doc.attr(o, names::ID) == Some(name.as_str()) || doc.attr(o, names::NAME) == Some(name.as_str()))
    };
    Ok(wrap_opt(vm, o))
}

/// select.add(option, before)
fn select_add(vm: &mut Vm, this: Value, args: &[Value]) -> R<Value> {
    let el = this_element(vm, this)?;
    let Some(o) = node_of(vm, arg(args, 0)) else {
        return Err(vm.type_error("Failed to execute 'add' on 'HTMLSelectElement': The provided value is not of type '(HTMLOptGroupElement or HTMLOptionElement)'."));
    };
    let b = arg(args, 1);
    let before = if b.is_nullish() {
        None
    } else if let Some(n) = node_of(vm, b) {
        Some(n)
    } else {
        let i = vm.to_int32(b)?;
        if i < 0 { None } else { options_of(vm, el).get(i as usize).copied() }
    };
    let parent = before.and_then(|b| page(vm).doc.parent(b)).unwrap_or(el);
    crate::dom::insert(vm, parent, o, before, "add")?;
    Ok(Value::UNDEFINED)
}

/// select.remove(index)。引数がなければ要素そのものを外す
fn select_remove(vm: &mut Vm, this: Value, args: &[Value]) -> R<Value> {
    let el = this_element(vm, this)?;
    if args.is_empty() {
        crate::dom::remove(vm, el);
        return Ok(Value::UNDEFINED);
    }
    let i = vm.to_int32(args[0])?;
    if i >= 0 {
        if let Some(o) = options_of(vm, el).get(i as usize).copied() {
            crate::dom::remove(vm, o);
        }
    }
    Ok(Value::UNDEFINED)
}

fn option_value_js(vm: &mut Vm, this: Value, _: &[Value]) -> R<Value> {
    let el = this_element(vm, this)?;
    let s = option_value(vm, el);
    Ok(js_str(vm, &s))
}

fn set_option_value(vm: &mut Vm, this: Value, args: &[Value]) -> R<Value> {
    let el = this_element(vm, this)?;
    let s = str_arg(vm, args, 0)?;
    crate::dom::set_attr(vm, el, names::VALUE, &s);
    Ok(Value::UNDEFINED)
}

fn option_text_js(vm: &mut Vm, this: Value, _: &[Value]) -> R<Value> {
    let el = this_element(vm, this)?;
    let s = option_text(vm, el);
    Ok(js_str(vm, &s))
}

fn set_option_text(vm: &mut Vm, this: Value, args: &[Value]) -> R<Value> {
    let el = this_element(vm, this)?;
    let s = str_arg(vm, args, 0)?;
    crate::reflect::replace_with_text(vm, el, &s)?;
    Ok(Value::UNDEFINED)
}

fn option_label(vm: &mut Vm, this: Value, _: &[Value]) -> R<Value> {
    let el = this_element(vm, this)?;
    let s = match page(vm).doc.attr(el, names::LABEL) {
        Some(l) => String::from(l),
        None => option_text(vm, el),
    };
    Ok(js_str(vm, &s))
}

fn set_option_label(vm: &mut Vm, this: Value, args: &[Value]) -> R<Value> {
    let el = this_element(vm, this)?;
    let s = str_arg(vm, args, 0)?;
    crate::dom::set_attr(vm, el, names::LABEL, &s);
    Ok(Value::UNDEFINED)
}

fn option_selected(vm: &mut Vm, this: Value, _: &[Value]) -> R<Value> {
    let el = this_element(vm, this)?;
    let Some(sel) = owner_select(vm, el) else {
        let st = &page(vm).elems;
        let v = match st.picked.iter().find(|e| e.0 == el.index() as u32) {
            Some(e) => e.1,
            None => page(vm).doc.attr(el, names::SELECTED).is_some(),
        };
        return Ok(Value::bool(v));
    };
    let opts = options_of(vm, sel);
    let s = selectedness(vm, sel, &opts);
    Ok(Value::bool(opts.iter().position(|&o| o == el).is_some_and(|i| s[i])))
}

fn set_option_selected(vm: &mut Vm, this: Value, args: &[Value]) -> R<Value> {
    let el = this_element(vm, this)?;
    let on = vm.to_boolean(arg(args, 0));
    let sel = owner_select(vm, el).filter(|&s| !is_multiple(vm, s));
    match sel {
        Some(sel) => {
            let opts = options_of(vm, sel);
            let k = opts.iter().position(|&o| o == el);
            let cur = selectedness(vm, sel, &opts).iter().position(|&b| b);
            if on {
                select_index(vm, sel, k);
            } else if cur == k {
                // 選び直し: 最初の使える option
                let doc = &page(vm).doc;
                let first = opts.iter().position(|&o| doc.attr(o, names::DISABLED).is_none());
                select_index(vm, sel, first);
            }
        }
        None => {
            let st = &mut page(vm).elems;
            let i = el.index() as u32;
            st.picked.retain(|e| e.0 != i);
            st.picked.push((i, on));
        }
    }
    Ok(Value::UNDEFINED)
}

fn option_index(vm: &mut Vm, this: Value, _: &[Value]) -> R<Value> {
    let el = this_element(vm, this)?;
    let i = owner_select(vm, el).and_then(|s| options_of(vm, s).iter().position(|&o| o == el)).unwrap_or(0);
    Ok(Value::smi(i as i32))
}

// ---- form ----

fn form_js(vm: &mut Vm, this: Value, _: &[Value]) -> R<Value> {
    let el = this_element(vm, this)?;
    let f = if is(vm, el, names::OPTION) {
        owner_select(vm, el).and_then(|s| form_owner(vm, s))
    } else if is(vm, el, names::LABEL) {
        label_control(vm, el).and_then(|c| form_owner(vm, c))
    } else {
        form_owner(vm, el)
    };
    Ok(wrap_opt(vm, f))
}

fn labels(vm: &mut Vm, this: Value, _: &[Value]) -> R<Value> {
    let el = this_element(vm, this)?;
    if !labelable(vm, el) {
        return Ok(Value::NULL);
    }
    let l = labels_of(vm, el);
    Ok(lists::new_list(vm, el, Kind::Static, l, false))
}

fn control(vm: &mut Vm, this: Value, _: &[Value]) -> R<Value> {
    let el = this_element(vm, this)?;
    let c = label_control(vm, el);
    Ok(wrap_opt(vm, c))
}

fn form_elements(vm: &mut Vm, this: Value, _: &[Value]) -> R<Value> {
    let el = this_element(vm, this)?;
    let items = elements_of(vm, el);
    Ok(lists::new_list(vm, el, Kind::Static, items, true))
}

fn form_length(vm: &mut Vm, this: Value, _: &[Value]) -> R<Value> {
    let el = this_element(vm, this)?;
    Ok(Value::smi(elements_of(vm, el).len() as i32))
}

/// form.action（なければ文書の URL）
fn form_action(vm: &mut Vm, this: Value, _: &[Value]) -> R<Value> {
    let el = this_element(vm, this)?;
    let raw = String::from(page(vm).doc.attr(el, names::ACTION).unwrap_or(""));
    let s = if raw.is_empty() { page(vm).url.clone() } else { crate::reflect::resolve_url(vm, &raw).unwrap_or(raw) };
    Ok(js_str(vm, &s))
}

fn set_form_action(vm: &mut Vm, this: Value, args: &[Value]) -> R<Value> {
    let el = this_element(vm, this)?;
    let s = str_arg(vm, args, 0)?;
    crate::dom::set_attr(vm, el, names::ACTION, &s);
    Ok(Value::UNDEFINED)
}

fn submit(vm: &mut Vm, this: Value, _: &[Value]) -> R<Value> {
    let el = this_element(vm, this)?;
    if page(vm).elems.submitting.contains(&el) {
        return Ok(Value::UNDEFINED);
    }
    send(vm, el, None);
    Ok(Value::UNDEFINED)
}

/// フォームを送る。method=dialog なら、祖先の dialog を閉じる
fn send(vm: &mut Vm, form: NodeId, submitter: Option<NodeId>) {
    let doc = &page(vm).doc;
    let method = submitter.and_then(|s| doc.attr(s, names::FORMMETHOD)).or_else(|| doc.attr(form, names::METHOD));
    if method.is_some_and(|m| m.eq_ignore_ascii_case("dialog")) {
        crate::dialog::submitted(vm, form, submitter);
        return;
    }
    let p = page(vm);
    let by = submitter.filter(|&s| p.doc.attr(s, names::FORMTARGET).is_some());
    let (el, attr) = by.map_or((form, names::TARGET), |s| (s, names::FORMTARGET));
    let to = crate::host::destination(&p.doc, el, attr);
    if matches!(to, crate::host::Destination::Frame(_)) && !p.embedder.has_frames() {
        return;
    }
    let here = to == crate::host::Destination::Here || to == crate::host::Destination::Outer && !p.frames.inner();
    let replace = here && !events::loaded(vm); // 文書を読み終わる前
    let action = submitter.and_then(|s| p.doc.attr(s, names::FORMACTION)).or_else(|| p.doc.attr(form, names::ACTION)).unwrap_or("");
    // 送り先がなければ文書の URL なので、移る
    if here && (action.is_empty() || crate::reflect::with_base(vm, |base| crate::url::Url::parse(action, base)).is_some_and(|url| crate::refresh::leaves(&url))) {
        crate::refresh::leave(vm);
    }
    let p = page(vm);
    p.embedder.submit_form(&p.doc, form, submitter, replace);
}

/// submit イベントを出し、キャンセルされなければ送る
pub(crate) fn submit_with_event(vm: &mut Vm, form: NodeId, submitter: Option<NodeId>) -> R<()> {
    // 配送中のフォームには再入しない。つながっていないフォームは送らない
    if page(vm).elems.submitting.contains(&form) || !crate::shadow::is_connected(&page(vm).doc, form) {
        return Ok(());
    }
    let f = page(vm).elems.submit_form;
    page(vm).elems.submitting.push(form);
    let valid = if vm.heap_is_object(f) {
        let w = crate::binding::wrap(vm, form);
        vm.roots.push(w);
        let sw = match submitter {
            Some(s) => crate::binding::wrap(vm, s),
            None => Value::NULL,
        };
        vm.roots.push(sw);
        let r = vm.call(f, Value::UNDEFINED, &[w, sw]).map(|v| vm.to_boolean(v));
        vm.roots.truncate(vm.roots.len() - 2);
        r
    } else {
        Ok(true)
    };
    let ok = match valid {
        Ok(true) => {
            let ev = events::new_event(vm, "SubmitEvent", "submit", true, true);
            vm.roots.push(ev);
            let sw = match submitter {
                Some(s) => crate::binding::wrap(vm, s),
                None => Value::NULL,
            };
            events::set_member(vm, ev, "submitter", sw);
            let r = events::dispatch_nested(vm, Target::Node(form), ev);
            vm.roots.pop();
            r
        }
        Ok(false) => Ok(false),
        Err(e) => Err(e),
    };
    page(vm).elems.submitting.retain(|&n| n != form);
    if ok? {
        send(vm, form, submitter);
    }
    Ok(())
}

/// 入力欄で Enter: 既定のボタンを押す。なければ、暗黙の送信を止める欄が 1 つ以下なら送る
pub(crate) fn implicit_submit(vm: &mut Vm, el: NodeId) {
    let Some(form) = form_owner(vm, el) else { return };
    let items = elements_of(vm, form);
    if let Some(&b) = items.iter().find(|&&n| is_submit_button(vm, n)) {
        if page(vm).doc.attr(b, names::DISABLED).is_none() {
            let _ = crate::reflect::click_node(vm, b, true);
        }
        return;
    }
    let blocking = items
        .iter()
        .filter(|&&n| is(vm, n, names::INPUT) && matches!(input_type(vm, n), "text" | "search" | "url" | "tel" | "email" | "password" | "date" | "month" | "week" | "time" | "datetime-local" | "number"))
        .count();
    if blocking <= 1 {
        let _ = submit_with_event(vm, form, None);
    }
}

/// 利用者が値を書き換えた（カーソルは caret の位置へ）
pub(crate) fn user_edit(vm: &mut Vm, el: NodeId, v: &str, caret: u32) {
    page(vm).doc.set_user_value(el, v);
    set_selection(vm, el, caret, caret, 1);
}

fn is_submit_button(vm: &Vm, n: NodeId) -> bool {
    (is(vm, n, names::BUTTON) && button_type(vm, n) == "submit") || (is(vm, n, names::INPUT) && matches!(input_type(vm, n), "submit" | "image"))
}

fn request_submit(vm: &mut Vm, this: Value, args: &[Value]) -> R<Value> {
    let el = this_element(vm, this)?;
    let s = arg(args, 0);
    let submitter = if s.is_nullish() {
        None
    } else {
        let Some(n) = node_of(vm, s).filter(|&n| is_submit_button(vm, n)) else {
            return Err(vm.type_error("Failed to execute 'requestSubmit' on 'HTMLFormElement': The specified element is not a submit button."));
        };
        if form_owner(vm, n) != Some(el) {
            return Err(crate::encoding::dom_error(vm, "Failed to execute 'requestSubmit' on 'HTMLFormElement': The specified element is not owned by this form element.", "NotFoundError"));
        }
        Some(n)
    };
    submit_with_event(vm, el, submitter)?;
    Ok(Value::UNDEFINED)
}

/// reset イベントを出し、キャンセルされなければ部品を既定の値に戻す
fn reset_form(vm: &mut Vm, form: NodeId) -> R<()> {
    crate::custom::scope(vm, |vm| reset_form_in(vm, form))
}

fn reset_form_in(vm: &mut Vm, form: NodeId) -> R<()> {
    let ev = events::new_event(vm, "Event", "reset", true, true);
    vm.roots.push(ev);
    let ok = events::dispatch_nested(vm, Target::Node(form), ev);
    vm.roots.pop();
    if !ok? {
        return Ok(());
    }
    for n in elements_of(vm, form) {
        if is(vm, n, names::TEXTAREA) {
            let t = child_text(vm, n);
            set_text_value(vm, n, &t);
        } else if is(vm, n, names::INPUT) {
            match input_type(vm, n) {
                "checkbox" | "radio" => {
                    let on = page(vm).doc.attr(n, names::CHECKED).is_some();
                    page(vm).doc.set_user_value(n, if on { "1" } else { "" });
                }
                "hidden" | "submit" | "image" | "reset" | "button" | "file" => {}
                _ => {
                    let v = String::from(page(vm).doc.attr(n, names::VALUE).unwrap_or(""));
                    set_text_value(vm, n, &v);
                }
            }
        } else if is(vm, n, names::OUTPUT) {
            let f = page(vm).elems.output_reset;
            if vm.heap_is_object(f) {
                let w = crate::binding::wrap(vm, n);
                vm.roots.push(w);
                let r = vm.call(f, Value::UNDEFINED, &[w]);
                vm.roots.pop();
                r?;
            }
        } else if is(vm, n, names::SELECT) {
            let opts = options_of(vm, n);
            let st = &mut page(vm).elems;
            st.picked.retain(|e| !opts.iter().any(|o| o.index() as u32 == e.0));
            page(vm).doc.set_user_value(n, "-");
        } else if crate::custom::is_face(vm, n) {
            crate::custom::face_reset(vm, n);
        }
    }
    Ok(())
}

fn reset(vm: &mut Vm, this: Value, _: &[Value]) -> R<Value> {
    let el = this_element(vm, this)?;
    reset_form(vm, el)?;
    Ok(Value::UNDEFINED)
}

// ---- click の既定の動作 ----

/// click の前: チェックボックス・ラジオを切り替える。(前の状態, 前に選ばれていたラジオ)
pub(crate) fn pre_click(vm: &mut Vm, el: NodeId) -> Option<(bool, Option<NodeId>)> {
    if !is(vm, el, names::INPUT) {
        return None;
    }
    match input_type(vm, el) {
        "checkbox" => {
            let old = checked_of(vm, el);
            set_checked_of(vm, el, !old);
            Some((old, None))
        }
        "radio" => {
            let old = checked_of(vm, el);
            let prev = radio_group(vm, el).into_iter().find(|&n| checked_of(vm, n));
            set_checked_of(vm, el, true);
            Some((old, prev))
        }
        _ => None,
    }
}

/// click がキャンセルされた: 元に戻す
pub(crate) fn undo_click(vm: &mut Vm, el: NodeId, old: (bool, Option<NodeId>)) {
    if matches!(input_type(vm, el), "checkbox" | "radio") {
        set_checked_of(vm, el, old.0);
    } else {
        let f = page(vm).elems.restore_checked;
        if vm.heap_is_object(f) {
            let w = crate::binding::wrap(vm, el);
            vm.roots.push(w);
            let _ = vm.call(f, Value::UNDEFINED, &[w, Value::bool(old.0)]);
            vm.roots.pop();
        }
    }
    if let Some(p) = old.1 {
        set_checked_of(vm, p, true);
    }
}

pub(crate) fn fire_simple(vm: &mut Vm, n: NodeId, ty: &str) -> R<bool> {
    let ev = events::new_event(vm, "Event", ty, true, false);
    vm.roots.push(ev);
    let r = events::dispatch_nested(vm, Target::Node(n), ev);
    vm.roots.pop();
    r
}

/// click の後（キャンセルされなかった）: input / change、送信、リセット、ラベル。trusted は、利用者の操作による click か
pub(crate) fn activate(vm: &mut Vm, el: NodeId, target: Target, toggled: Option<(bool, Option<NodeId>)>, trusted: bool) -> R<()> {
    if let Some((old, _)) = toggled {
        if checked_of(vm, el) != old && crate::shadow::is_connected(&page(vm).doc, el) {
            fire_simple(vm, el, "input")?;
            fire_simple(vm, el, "change")?;
        }
        return Ok(());
    }
    let doc = &page(vm).doc;
    if doc.namespace(el) != Namespace::Html || crate::reflect::is_disabled_control(vm, el) {
        return Ok(());
    }
    let reset_button = (is(vm, el, names::BUTTON) && button_type(vm, el) == "reset") || (is(vm, el, names::INPUT) && input_type(vm, el) == "reset");
    let owner = form_owner(vm, el);
    if is_submit_button(vm, el) && let Some(f) = owner {
        submit_with_event(vm, f, Some(el))?;
    } else if reset_button && let Some(f) = owner {
        reset_form(vm, f)?;
    } else if is(vm, el, names::BUTTON) || (is(vm, el, names::INPUT) && matches!(input_type(vm, el), "button" | "submit" | "reset" | "image")) {
        let target = if let Target::Node(n) = target { n } else { el };
        crate::dialog::call(vm, crate::dialog::Call::Activated, el, Some(target));
    } else if is(vm, el, names::LABEL) {
        if let Some(c) = label_control(vm, el) {
            crate::reflect::click_node(vm, c, trusted)?;
        }
    } else if is(vm, el, names::SUMMARY) && crate::reflect::is_details_summary(vm, el) {
        let details = page(vm).doc.parent(el).unwrap_or(el);
        if page(vm).doc.attr(details, names::OPEN).is_some() {
            crate::dom::remove_attr(vm, details, names::OPEN);
        } else {
            crate::dom::set_attr(vm, details, names::OPEN, "");
        }
    }
    Ok(())
}

pub(crate) fn init(vm: &mut Vm) {
    let input = proto(vm, iface::HTML_INPUT);
    accessor(vm, input, "value", Some(value), Some(set_value));
    accessor(vm, input, "checked", Some(checked), Some(set_checked));
    accessor(vm, input, "indeterminate", Some(indeterminate), Some(set_indeterminate));
    accessor(vm, input, "valueAsNumber", Some(value_as_number), Some(set_value_as_number));
    accessor(vm, input, "type", Some(input_type_js), Some(set_input_type));
    accessor(vm, input, "files", Some(null_getter), None);
    accessor(vm, input, "list", Some(null_getter), None);
    let ta = proto(vm, iface::HTML_TEXTAREA);
    accessor(vm, ta, "value", Some(value), Some(set_value));
    accessor(vm, ta, "defaultValue", Some(textarea_default), Some(set_textarea_default));
    accessor(vm, ta, "textLength", Some(text_length), None);
    accessor(vm, ta, "type", Some(input_type_js), None);
    for o in [input, ta] {
        accessor(vm, o, "selectionStart", Some(selection_start), Some(set_selection_start));
        accessor(vm, o, "selectionEnd", Some(selection_end), Some(set_selection_end));
        accessor(vm, o, "selectionDirection", Some(selection_direction), Some(set_selection_direction));
        method(vm, o, "setSelectionRange", 2, set_selection_range);
        method(vm, o, "select", 0, select_all);
        method(vm, o, "setRangeText", 1, set_range_text);
    }
    let sel = proto(vm, iface::HTML_SELECT);
    accessor(vm, sel, "value", Some(select_value), Some(set_select_value));
    accessor(vm, sel, "selectedIndex", Some(selected_index), Some(set_selected_index));
    accessor(vm, sel, "options", Some(select_options), None);
    accessor(vm, sel, "selectedOptions", Some(selected_options), None);
    accessor(vm, sel, "length", Some(select_length), None);
    accessor(vm, sel, "type", Some(input_type_js), None);
    method(vm, sel, "item", 1, select_item);
    method(vm, sel, "namedItem", 1, select_named_item);
    method(vm, sel, "add", 1, select_add);
    method(vm, sel, "remove", 0, select_remove);
    let opt = proto(vm, iface::HTML_OPTION);
    accessor(vm, opt, "value", Some(option_value_js), Some(set_option_value));
    accessor(vm, opt, "text", Some(option_text_js), Some(set_option_text));
    accessor(vm, opt, "label", Some(option_label), Some(set_option_label));
    accessor(vm, opt, "selected", Some(option_selected), Some(set_option_selected));
    accessor(vm, opt, "index", Some(option_index), None);
    accessor(vm, opt, "form", Some(form_js), None);
    let btn = proto(vm, iface::HTML_BUTTON);
    accessor(vm, btn, "type", Some(input_type_js), Some(set_input_type));
    for i in [iface::HTML_INPUT, iface::HTML_TEXTAREA, iface::HTML_SELECT, iface::HTML_BUTTON, iface::HTML_OUTPUT] {
        let o = proto(vm, i);
        accessor(vm, o, "form", Some(form_js), None);
        accessor(vm, o, "labels", Some(labels), None);
    }
    let label = proto(vm, iface::HTML_LABEL);
    accessor(vm, label, "control", Some(control), None);
    accessor(vm, label, "form", Some(form_js), None);
    let form = proto(vm, iface::HTML_FORM);
    accessor(vm, form, "elements", Some(form_elements), None);
    accessor(vm, form, "length", Some(form_length), None);
    accessor(vm, form, "action", Some(form_action), Some(set_form_action));
    method(vm, form, "submit", 0, submit);
    method(vm, form, "requestSubmit", 0, request_submit);
    method(vm, form, "reset", 0, reset);
    let _ = wrap;
}

fn null_getter(_: &mut Vm, _: Value, _: &[Value]) -> R<Value> {
    Ok(Value::NULL)
}
