//! 要素参照の反映（aria-activedescendant など。HTML の reflecting content attributes の Element? と FrozenArray<Element>?）
//!
//! IDL で明示的に入れた要素（explicitly set attr-element）は Page の表に持つ。content 属性が変わると消える。

use alloc::string::String;
use alloc::vec::Vec;

use engine::{NodeId, NodeKind};
use i3engine_js::builtins::{accessor, arg};
use i3engine_js::{R, Value, Vm};

use crate::binding::{node_of, this_element, wrap};
use crate::{page, shadow};

/// (IDL の名前, content 属性, 配列か)
const PROPS: [(&str, &str, bool); 10] = [
    ("ariaActiveDescendantElement", "aria-activedescendant", false),
    ("ariaControlsElements", "aria-controls", true),
    ("ariaDescribedByElements", "aria-describedby", true),
    ("ariaDetailsElements", "aria-details", true),
    ("ariaErrorMessageElements", "aria-errormessage", true),
    ("ariaFlowToElements", "aria-flowto", true),
    ("ariaLabelledByElements", "aria-labelledby", true),
    ("ariaOwnsElements", "aria-owns", true),
    ("popoverTargetElement", "popovertarget", false),
    ("commandForElement", "commandfor", false),
];

/// attribute change steps: 属性が変わったら明示的な参照を捨てる
pub(crate) fn attr_changed(vm: &mut Vm, el: NodeId, attr: &str) {
    if page(vm).aria_refs.is_empty() {
        return;
    }
    if let Some(k) = PROPS.iter().position(|p| p.1 == attr) {
        page(vm).aria_refs.remove(&(el.index(), k as u8));
    }
}

/// cand の木の根が、this の木の根の shadow を含む祖先（か同じ）か
fn visible_from(doc: &engine::Document, this: NodeId, cand: NodeId) -> bool {
    let target = shadow::root(doc, cand);
    let mut r = shadow::root(doc, this);
    loop {
        if r == target {
            return true;
        }
        match doc.shadow_host(r) {
            Some(h) => r = shadow::root(doc, h),
            None => return false,
        }
    }
}

fn by_id(doc: &engine::Document, this: NodeId, id: &str) -> Option<NodeId> {
    let root = shadow::root(doc, this);
    doc.descendants(root).find(|&n| n != root && doc.kind(n) == NodeKind::Element && doc.attr(n, engine::names::ID) == Some(id))
}

fn get(vm: &mut Vm, this: Value, _: &[Value]) -> R<Value> {
    let el = this_element(vm, this)?;
    let k = i3engine_js::builtins::data(vm).as_smi() as usize;
    let (_, attr, many) = PROPS[k];
    let a = page(vm).doc.atom(attr);
    let explicit = page(vm).aria_refs.get(&(el.index(), k as u8)).cloned();
    let list: Vec<NodeId> = {
        let doc = &page(vm).doc;
        match explicit {
            Some(l) => l.into_iter().filter(|&n| doc.is_alive(n) && visible_from(doc, el, n)).collect(),
            None => {
                let Some(v) = doc.attr(el, a) else {
                    return Ok(Value::NULL);
                };
                if many {
                    let mut out: Vec<NodeId> = Vec::new();
                    for t in v.split_ascii_whitespace() {
                        if let Some(n) = by_id(doc, el, t) {
                            if !out.contains(&n) {
                                out.push(n);
                            }
                        }
                    }
                    out
                } else {
                    by_id(doc, el, v).into_iter().collect()
                }
            }
        }
    };
    if !many {
        return Ok(match list.first() {
            Some(&n) => wrap(vm, n),
            None => Value::NULL,
        });
    }
    // 同じ並びなら前と同じ配列を返す（キャッシュ）
    let key = (el.index() as u32, 100 + k as u8);
    if let Some(&c) = page(vm).node_cache.get(&key) {
        if page(vm).aria_last.get(&key) == Some(&list) {
            return Ok(c);
        }
    }
    let arr = vm.new_array(0);
    vm.roots.push(arr);
    for &n in &list {
        let w = wrap(vm, n);
        vm.array_push(arr, w);
    }
    // 凍結した配列
    let g = vm.global;
    let ok = vm.key_from_str("Object");
    let obj = vm.get(g, ok, g)?;
    let fk = vm.key_from_str("freeze");
    let freeze = vm.get(obj, fk, obj)?;
    let r = vm.call(freeze, obj, &[arr]);
    vm.roots.pop();
    let r = r?;
    page(vm).node_cache.insert(key, r);
    page(vm).aria_last.insert(key, list);
    Ok(r)
}

fn set(vm: &mut Vm, this: Value, args: &[Value]) -> R<Value> {
    let el = this_element(vm, this)?;
    let k = i3engine_js::builtins::data(vm).as_smi() as usize;
    let (name, attr, many) = PROPS[k];
    let a = page(vm).doc.atom(attr);
    let v = arg(args, 0);
    if v.is_nullish() {
        crate::dom::remove_attr(vm, el, a);
        page(vm).aria_refs.remove(&(el.index(), k as u8));
        return Ok(Value::UNDEFINED);
    }
    let mut nodes: Vec<NodeId> = Vec::new();
    let is_el = |vm: &Vm, x: Value| node_of(vm, x).filter(|&n| page(vm).doc.kind(n) == NodeKind::Element);
    if many {
        if !vm.heap_is_object(v) {
            return Err(vm.type_error(&alloc::format!("Failed to set the '{}' property: The provided value is not a sequence.", name)));
        }
        let ik = vm.atoms.sym_iterator;
        let itf = vm.get(v, ik, v)?;
        if itf.is_nullish() {
            return Err(vm.type_error(&alloc::format!("Failed to set the '{}' property: The provided value is not iterable.", name)));
        }
        let lk = vm.key_from_str("length");
        let lv = vm.get(v, lk, v)?;
        let len = vm.to_uint32(lv)?;
        for i in 0..len {
            let item = vm.get(v, Value::smi(i as i32), v)?;
            match is_el(vm, item) {
                Some(n) => nodes.push(n),
                None => return Err(vm.type_error(&alloc::format!("Failed to set the '{}' property: Failed to convert an element of the sequence to Element.", name))),
            }
        }
    } else {
        match is_el(vm, v) {
            Some(n) => nodes.push(n),
            None => return Err(vm.type_error(&alloc::format!("Failed to set the '{}' property: The provided value is not of type 'Element'.", name))),
        }
    }
    crate::dom::set_attr(vm, el, a, "");
    page(vm).aria_refs.insert((el.index(), k as u8), nodes);
    Ok(Value::UNDEFINED)
}

pub(crate) fn init(vm: &mut Vm) {
    use crate::binding::iface;
    for (k, (name, _, _)) in PROPS.iter().enumerate() {
        let owners: &[usize] = match *name {
            "popoverTargetElement" => &[iface::HTML_BUTTON, iface::HTML_INPUT],
            "commandForElement" => &[iface::HTML_BUTTON],
            _ => &[iface::ELEMENT],
        };
        for &i in owners {
            let p = crate::binding::proto(vm, i);
            crate::reflect::def_data_accessor(vm, p, name, get, Some(set), Value::smi(k as i32));
        }
    }
    let _ = accessor;
    let _: Option<String> = None;
}
