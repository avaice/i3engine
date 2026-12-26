//! document の残り（forms・links・compatMode・doctype・body の setter など）と、
//! JS で書いたもの（domjs/ext.js: DOMRect・Range・TreeWalker・Selection・コンストラクタなど）

use alloc::string::String;
use alloc::vec::Vec;

use engine::{NodeId, NodeKind, QuirksMode, names};
use i3engine_js::builtins::accessor;
use i3engine_js::{R, Value, Vm};

use crate::binding::{iface, js_str, node_of, proto, str_arg, this_doc, this_node, wrap_opt};
use crate::lists::{self, Kind, cached};
use crate::page;

const SOURCE: &str = concat!(
    "(function(N){'use strict';\n",
    include_str!("domjs/ext.js"),
    "\nconst pop = (function() {\n",
    include_str!("domjs/popover.js"),
    "\nreturn { buttonActivated, popoverPointer, popoverCloseRequest, popoverAttr, topRemoved, dialogSubmitted };\n})();\n",
    "\nconst forms = (function() {\n",
    include_str!("domjs/forms.js"),
    "\n})();\n",
    "\nconst editing = (function() {\n",
    include_str!("domjs/clipboard.js"),
    include_str!("domjs/edit.js"),
    "\n})();\n",
    "return { ...editing, outputReset, selGet, selSet, rect: (x, y, w, h) => new DOMRect(x, y, w, h), rectList: (a) => new DOMRectList(tok, a), submitForm: forms.submitForm, cloneSteps: forms.cloneSteps, lateInstall: forms.lateInstall, restoreChecked: forms.restoreChecked, dialogCloseRequest, detailsToggled, ...pop };\n})"
);
const XPATH: &str = concat!("(function(N){'use strict';\n", include_str!("domjs/xpath.js"), "\n})");
const CSSOM: &str = concat!("(function(N){'use strict';\n", include_str!("domjs/cssom.js"), "\n})");

// document の生きたリスト（lists::cached の種類）
const CACHE_FORMS: u8 = 20;
const CACHE_IMAGES: u8 = 21;
const CACHE_SCRIPTS: u8 = 22;
const CACHE_EMBEDS: u8 = 23;
const CACHE_LINKS: u8 = 24;
const CACHE_ANCHORS: u8 = 25;

fn by_tag(vm: &mut Vm, root: NodeId, tag: &'static str) -> Value {
    lists::new_list(vm, root, Kind::HtmlTag(tag), Vec::new(), true)
}

fn forms(vm: &mut Vm, this: Value, _: &[Value]) -> R<Value> {
    let d = this_node(vm, this)?;
    Ok(cached(vm, d, CACHE_FORMS, |vm, n| by_tag(vm, n, "form")))
}

fn images(vm: &mut Vm, this: Value, _: &[Value]) -> R<Value> {
    let d = this_node(vm, this)?;
    Ok(cached(vm, d, CACHE_IMAGES, |vm, n| by_tag(vm, n, "img")))
}

fn scripts(vm: &mut Vm, this: Value, _: &[Value]) -> R<Value> {
    let d = this_node(vm, this)?;
    Ok(cached(vm, d, CACHE_SCRIPTS, |vm, n| by_tag(vm, n, "script")))
}

fn embeds(vm: &mut Vm, this: Value, _: &[Value]) -> R<Value> {
    let d = this_node(vm, this)?;
    Ok(cached(vm, d, CACHE_EMBEDS, |vm, n| by_tag(vm, n, "embed")))
}

/// document.links
fn links(vm: &mut Vm, this: Value, _: &[Value]) -> R<Value> {
    let d = this_node(vm, this)?;
    Ok(cached(vm, d, CACHE_LINKS, |vm, n| lists::new_list(vm, n, Kind::Links, Vec::new(), true)))
}

/// document.anchors
fn anchors(vm: &mut Vm, this: Value, _: &[Value]) -> R<Value> {
    let d = this_node(vm, this)?;
    Ok(cached(vm, d, CACHE_ANCHORS, |vm, n| lists::new_list(vm, n, Kind::Anchors, Vec::new(), true)))
}

fn compat_mode(vm: &mut Vm, this: Value, _: &[Value]) -> R<Value> {
    let d = this_doc(vm, this)?;
    let doc = &page(vm).doc;
    let q = match doc.doc_info(d) {
        Some(i) => i.quirks,
        None => doc.quirks_mode(),
    } == QuirksMode::Quirks;
    Ok(js_str(vm, if q { "BackCompat" } else { "CSS1Compat" }))
}

fn doctype(vm: &mut Vm, this: Value, _: &[Value]) -> R<Value> {
    let d = this_node(vm, this)?;
    let n = {
        let doc = &page(vm).doc;
        doc.children(d).find(|&k| doc.kind(k) == NodeKind::Doctype)
    };
    Ok(wrap_opt(vm, n))
}

fn html_element(vm: &Vm, d: NodeId) -> Option<NodeId> {
    let doc = &page(vm).doc;
    doc.children(d).find(|&k| doc.kind(k) == NodeKind::Element)
}

fn body_of(vm: &Vm, d: NodeId) -> Option<NodeId> {
    let doc = &page(vm).doc;
    let html = html_element(vm, d).filter(|&h| doc.is_html(h, names::HTML))?;
    doc.children(html).find(|&k| doc.is_html(k, names::BODY) || doc.is_html(k, names::FRAMESET))
}

const DOC_COLORS: [(&str, &str); 5] = [("fgColor", "text"), ("linkColor", "link"), ("vlinkColor", "vlink"), ("alinkColor", "alink"), ("bgColor", "bgcolor")];

/// document.fgColor など（body の属性の反映）
fn doc_color(vm: &mut Vm, this: Value, _: &[Value]) -> R<Value> {
    let d = this_doc(vm, this)?;
    let k = i3engine_js::builtins::data(vm).as_smi() as usize;
    let s = match body_of(vm, d) {
        Some(b) => {
            let a = page(vm).doc.atom(DOC_COLORS[k].1);
            String::from(page(vm).doc.attr(b, a).unwrap_or(""))
        }
        None => String::new(),
    };
    Ok(js_str(vm, &s))
}

fn set_doc_color(vm: &mut Vm, this: Value, args: &[Value]) -> R<Value> {
    let d = this_doc(vm, this)?;
    let k = i3engine_js::builtins::data(vm).as_smi() as usize;
    let v = i3engine_js::builtins::arg(args, 0);
    let s = if v == Value::NULL { String::new() } else { vm.to_rust_string(v)? };
    if let Some(b) = body_of(vm, d) {
        let a = page(vm).doc.atom(DOC_COLORS[k].1);
        crate::dom::set_attr(vm, b, a, &s);
    }
    Ok(Value::UNDEFINED)
}

fn body(vm: &mut Vm, this: Value, _: &[Value]) -> R<Value> {
    let d = this_doc(vm, this)?;
    let b = body_of(vm, d);
    Ok(wrap_opt(vm, b))
}

fn set_body(vm: &mut Vm, this: Value, args: &[Value]) -> R<Value> {
    let d = this_doc(vm, this)?;
    let v = i3engine_js::builtins::arg(args, 0);
    let n = node_of(vm, v).filter(|&n| {
        let doc = &page(vm).doc;
        doc.is_html(n, names::BODY) || doc.is_html(n, names::FRAMESET)
    });
    let Some(n) = n else {
        return Err(crate::encoding::dom_error(vm, "Failed to set the 'body' property on 'Document': The new body element is of type 'other'. It must be either a 'BODY' or 'FRAMESET' element.", "HierarchyRequestError"));
    };
    let old = body_of(vm, d);
    if old == Some(n) {
        return Ok(Value::UNDEFINED);
    }
    if let Some(o) = old {
        let parent = page(vm).doc.parent(o).unwrap();
        crate::dom::insert(vm, parent, n, Some(o), "body")?;
        crate::dom::remove(vm, o);
        return Ok(Value::UNDEFINED);
    }
    let Some(html) = html_element(vm, d) else {
        return Err(crate::encoding::dom_error(vm, "Failed to set the 'body' property on 'Document': No document element exists.", "HierarchyRequestError"));
    };
    crate::dom::insert(vm, html, n, None, "body")?;
    Ok(Value::UNDEFINED)
}

/// document.dir（html の dir 属性）
fn dir(vm: &mut Vm, this: Value, _: &[Value]) -> R<Value> {
    let d = this_doc(vm, this)?;
    let s = match html_element(vm, d) {
        Some(h) => match page(vm).doc.attr(h, names::DIR) {
            Some(v) if v.eq_ignore_ascii_case("ltr") => "ltr",
            Some(v) if v.eq_ignore_ascii_case("rtl") => "rtl",
            Some(v) if v.eq_ignore_ascii_case("auto") => "auto",
            _ => "",
        },
        None => "",
    };
    Ok(js_str(vm, s))
}

fn set_dir(vm: &mut Vm, this: Value, args: &[Value]) -> R<Value> {
    let d = this_doc(vm, this)?;
    let s = str_arg(vm, args, 0)?;
    if let Some(h) = html_element(vm, d) {
        crate::dom::set_attr(vm, h, names::DIR, &s);
    }
    Ok(Value::UNDEFINED)
}

fn doc_url(vm: &mut Vm, this: Value, _: &[Value]) -> R<Value> {
    let d = this_doc(vm, this)?;
    let s = match page(vm).doc.doc_info(d) {
        Some(i) => i.url.clone(),
        None => page(vm).url.clone(),
    };
    Ok(js_str(vm, &s))
}

fn character_set(vm: &mut Vm, this: Value, _: &[Value]) -> R<Value> {
    let d = this_doc(vm, this)?;
    let s = page(vm).doc.doc_info(d).map_or(alloc::string::String::from(page(vm).charset.name()), |i| i.charset.clone());
    Ok(js_str(vm, &s))
}

fn content_type(vm: &mut Vm, this: Value, _: &[Value]) -> R<Value> {
    let d = this_doc(vm, this)?;
    let s = page(vm).doc.doc_info(d).map_or(alloc::string::String::from("text/html"), |i| i.content_type.clone());
    Ok(js_str(vm, &s))
}

/// 閲覧コンテキストのない文書は null
fn default_view(vm: &mut Vm, this: Value, _: &[Value]) -> R<Value> {
    let d = this_doc(vm, this)?;
    if page(vm).doc.doc_info(d).is_some_and(|i| i.context == 0) {
        return Ok(Value::NULL);
    }
    Ok(vm.intr.global_this)
}

fn doc_null(vm: &mut Vm, this: Value, _: &[Value]) -> R<Value> {
    this_doc(vm, this)?;
    Ok(Value::NULL)
}

// ---- JS（ext.js）が使う、文書を作る関数 ----

/// N.newDoc(xml, contentType, inheritUrl, plain): 空の文書。閲覧コンテキストなし
fn new_doc(vm: &mut Vm, _this: Value, args: &[Value]) -> R<Value> {
    let xml = vm.to_boolean(i3engine_js::builtins::arg(args, 0));
    let ct = str_arg(vm, args, 1)?;
    let inherit = vm.to_boolean(i3engine_js::builtins::arg(args, 2));
    let plain = vm.to_boolean(i3engine_js::builtins::arg(args, 3));
    let p = page(vm);
    let mut info = engine::DocInfo::html();
    info.xml = xml;
    info.plain = plain;
    info.content_type = ct;
    if inherit {
        info.url = p.url.clone();
    }
    let d = p.doc.create_document(info);
    crate::dom::created(vm, d);
    Ok(crate::binding::wrap(vm, d))
}

/// N.parseHtml(doc, markup): HTML の構文解析で文書の中身を作る
fn parse_html(vm: &mut Vm, _this: Value, args: &[Value]) -> R<Value> {
    let d = this_doc(vm, i3engine_js::builtins::arg(args, 0))?;
    let html = str_arg(vm, args, 1)?;
    let allow = vm.to_boolean(i3engine_js::builtins::arg(args, 2));
    let doc = &mut page(vm).doc;
    let q = doc.parse_into(d, &html, allow);
    if let Some(i) = doc.doc_info_mut(d) {
        i.quirks = q;
    }
    Ok(Value::UNDEFINED)
}

/// N.parseFragment(context, markup): 宣言的 Shadow DOM を受け付ける断片の解析
fn parse_fragment(vm: &mut Vm, _this: Value, args: &[Value]) -> R<Value> {
    let ctx = this_node(vm, i3engine_js::builtins::arg(args, 0))?;
    let html = str_arg(vm, args, 1)?;
    let p = page(vm);
    let context = if let Some(h) = p.doc.shadow_host(ctx) { h } else { ctx };
    let frag = p.doc.parse_fragment_with(context, &html, true);
    crate::dom::created(vm, frag);
    Ok(crate::binding::wrap(vm, frag))
}

/// N.assignDeclarative(node): 宣言的に作った shadow root の slot の割り当て
fn assign_declarative(vm: &mut Vm, _this: Value, args: &[Value]) -> R<Value> {
    let n = this_node(vm, i3engine_js::builtins::arg(args, 0))?;
    crate::shadow::assign_declarative(vm, n);
    Ok(Value::UNDEFINED)
}

/// N.isTemplateContent(node)
fn is_template_content(vm: &mut Vm, _this: Value, args: &[Value]) -> R<Value> {
    let n = this_node(vm, i3engine_js::builtins::arg(args, 0))?;
    Ok(Value::bool(page(vm).doc.kind(n) == engine::NodeKind::TemplateContent))
}

/// N.createDoctype(doc, name, publicId, systemId)
fn create_doctype(vm: &mut Vm, _this: Value, args: &[Value]) -> R<Value> {
    let d = this_doc(vm, i3engine_js::builtins::arg(args, 0))?;
    let name = str_arg(vm, args, 1)?;
    let public_id = str_arg(vm, args, 2)?;
    let system_id = str_arg(vm, args, 3)?;
    let n = page(vm).doc.create_doctype(&name, &public_id, &system_id);
    crate::dom::created(vm, n);
    let doc = &mut page(vm).doc;
    if d != doc.root() {
        doc.adopt(n, d);
    }
    Ok(crate::binding::wrap(vm, n))
}

/// N.isDoc(v): 文書でなければ TypeError
fn is_doc(vm: &mut Vm, _this: Value, args: &[Value]) -> R<Value> {
    this_doc(vm, i3engine_js::builtins::arg(args, 0))?;
    Ok(Value::UNDEFINED)
}

/// N.parseXml(doc, markup): XML として解析して文書の中身を作る。整形式でなければ false
fn parse_xml(vm: &mut Vm, _this: Value, args: &[Value]) -> R<Value> {
    let d = this_doc(vm, i3engine_js::builtins::arg(args, 0))?;
    let src = str_arg(vm, args, 1)?;
    Ok(Value::bool(page(vm).doc.parse_xml_into(d, &src)))
}

/// DocumentType の name・publicId・systemId（data: 0, 1, 2）
fn doctype_part(vm: &mut Vm, this: Value, _: &[Value]) -> R<Value> {
    let n = this_node(vm, this)?;
    let which = i3engine_js::builtins::data(vm).as_smi();
    let s = match page(vm).doc.doctype(n) {
        Some(d) => alloc::string::String::from(match which {
            0 => d.name,
            1 => d.public_id,
            _ => d.system_id,
        }),
        None => return Err(vm.type_error("Illegal invocation")),
    };
    Ok(js_str(vm, &s))
}

/// N.selChanged(): 文書の選択が変わった
fn sel_changed(vm: &mut Vm, _this: Value, _: &[Value]) -> R<Value> {
    let st = &mut page(vm).elems;
    st.sel_version = st.sel_version.wrapping_add(1);
    Ok(Value::UNDEFINED)
}

// ---- Document の名前つきプロパティ ----

/// この要素が文書の名前つきプロパティとして出す名前（id、name の順）
pub(crate) fn doc_names(doc: &engine::Document, n: NodeId) -> impl Iterator<Item = &str> {
    let mut out: [Option<&str>; 2] = [None, None];
    if doc.namespace(n) == engine::Namespace::Html {
        let t = doc.tag(n);
        let is_obj = t == names::OBJECT;
        let counts = matches!(t, x if x == names::EMBED || x == names::FORM || x == names::IFRAME || x == names::IMG || is_obj);
        let exposed = true;
        if counts && exposed {
            let id = doc.attr(n, names::ID).filter(|v| !v.is_empty());
            let name = doc.attr(n, names::NAME).filter(|v| !v.is_empty());
            if is_obj || (t == names::IMG && name.is_some()) {
                out[0] = id;
            }
            out[1] = name;
        }
    }
    out.into_iter().flatten()
}

fn docnamed_get(vm: &mut Vm, o: Value, key: Value) -> R<Option<Value>> {
    if let Some(f) = node_of(vm, o).filter(|&f| page(vm).doc.is_html(f, names::FORM)) {
        return crate::form::form_get(vm, f, key);
    }
    let Some(d) = node_of(vm, o).filter(|&d| page(vm).doc.kind(d) == NodeKind::Document) else { return Ok(None) };
    if !vm.is_string(key) {
        return Ok(None);
    }
    let name = vm.to_rust(key);
    if name.is_empty() {
        return Ok(None);
    }
    let items = page(vm).doc.elements_named(d, &name, |doc, n| doc_names(doc, n).any(|x| x == name));
    if items.is_empty() {
        return Ok(None);
    }
    if items.len() == 1 {
        let n = items[0];
        if page(vm).doc.is_html(n, names::IFRAME) {
            let w = crate::binding::wrap(vm, n);
            let k = vm.key_from_str("contentWindow");
            let cw = vm.get(w, k, w)?;
            if !cw.is_nullish() {
                return Ok(Some(cw));
            }
        }
        return Ok(Some(crate::binding::wrap(vm, n)));
    }
    Ok(Some(lists::new_list(vm, d, Kind::DocNamed(name), items, true)))
}

fn docnamed_keys(vm: &mut Vm, o: Value, out: &mut Vec<Value>) -> R<()> {
    if let Some(f) = node_of(vm, o).filter(|&f| page(vm).doc.is_html(f, names::FORM)) {
        return crate::form::form_keys(vm, f, out);
    }
    let Some(d) = node_of(vm, o).filter(|&d| page(vm).doc.kind(d) == NodeKind::Document) else { return Ok(()) };
    let mut all: Vec<String> = Vec::new();
    {
        let doc = &page(vm).doc;
        for n in doc.descendants(d) {
            if n != d && doc.kind(n) == NodeKind::Element {
                for x in doc_names(doc, n) {
                    if !all.iter().any(|y| y == x) {
                        all.push(String::from(x));
                    }
                }
            }
        }
    }
    for n in all {
        let k = vm.new_str(&n);
        vm.roots.push(k);
        out.push(k);
    }
    Ok(())
}

/// N.dirty(el): 入力欄の値を利用者（API）が入れたか
fn user_dirty(vm: &mut Vm, _this: Value, args: &[Value]) -> R<Value> {
    let n = this_node(vm, i3engine_js::builtins::arg(args, 0))?;
    Ok(Value::bool(page(vm).doc.user_value(n).is_some()))
}

/// N.userValue(el): 利用者の値（なければ null）
fn user_value(vm: &mut Vm, _this: Value, args: &[Value]) -> R<Value> {
    let n = this_node(vm, i3engine_js::builtins::arg(args, 0))?;
    let v = page(vm).doc.user_value(n).map(alloc::string::String::from);
    Ok(match v {
        Some(v) => js_str(vm, &v),
        None => Value::NULL,
    })
}

/// N.parseColor(text): CSS の色を "#rrggbbaa" にする（色でなければ null）
fn parse_color(vm: &mut Vm, _this: Value, args: &[Value]) -> R<Value> {
    let text = str_arg(vm, args, 0)?;
    Ok(match engine::css::parse_color(&text) {
        Some(c) => {
            let (r, g, b, a) = c.rgba();
            js_str(vm, &alloc::format!("#{:02x}{:02x}{:02x}{:02x}", r, g, b, a))
        }
        None => Value::NULL,
    })
}

/// N.clearDirty(el): 入力欄の値をふたたび value 属性に従わせる
fn clear_dirty(vm: &mut Vm, _this: Value, args: &[Value]) -> R<Value> {
    let n = this_node(vm, i3engine_js::builtins::arg(args, 0))?;
    page(vm).doc.clear_user_value(n);
    Ok(Value::UNDEFINED)
}

/// N.fireSimple(el, type): 信頼されたイベント（bubbles、キャンセル不可）を送る
fn fire_simple(vm: &mut Vm, _this: Value, args: &[Value]) -> R<Value> {
    let n = this_node(vm, i3engine_js::builtins::arg(args, 0))?;
    let ty = str_arg(vm, args, 1)?;
    crate::form::fire_simple(vm, n, &ty)?;
    Ok(Value::UNDEFINED)
}

pub(crate) fn init(vm: &mut Vm) {
    crate::exotic::register(
        vm,
        crate::binding::TAG_NODE,
        crate::exotic::Handlers {
            get: docnamed_get,
            set: |_, _, _, _| Ok(false),
            delete: |_, _, _| Ok(None),
            keys: docnamed_keys,
            caps: |vm, o| {
                use i3engine_js::vm::*;
                match node_of(vm, o) {
                    Some(d) if page(vm).doc.kind(d) == NodeKind::Document => HOST_NAMED_GETTER | HOST_UNENUMERABLE_NAMES | HOST_OVERRIDE_BUILTINS,
                    Some(f) if page(vm).doc.is_html(f, names::FORM) => HOST_INDEXED_GETTER | HOST_NAMED_GETTER | HOST_UNENUMERABLE_NAMES | HOST_OVERRIDE_BUILTINS,
                    _ => 0,
                }
            },
        },
    );
    let dt = proto(vm, iface::DOCUMENT_TYPE);
    for (i, name) in ["name", "publicId", "systemId"].iter().enumerate() {
        crate::reflect::def_data_accessor(vm, dt, name, doctype_part, None, Value::smi(i as i32));
    }

    let d = proto(vm, iface::DOCUMENT);
    accessor(vm, d, "forms", Some(forms), None);
    accessor(vm, d, "images", Some(images), None);
    accessor(vm, d, "scripts", Some(scripts), None);
    accessor(vm, d, "embeds", Some(embeds), None);
    accessor(vm, d, "plugins", Some(embeds), None);
    accessor(vm, d, "links", Some(links), None);
    accessor(vm, d, "anchors", Some(anchors), None);
    accessor(vm, d, "compatMode", Some(compat_mode), None);
    accessor(vm, d, "URL", Some(doc_url), None);
    accessor(vm, d, "documentURI", Some(doc_url), None);
    accessor(vm, d, "characterSet", Some(character_set), None);
    accessor(vm, d, "charset", Some(character_set), None);
    accessor(vm, d, "inputEncoding", Some(character_set), None);
    accessor(vm, d, "contentType", Some(content_type), None);
    accessor(vm, d, "defaultView", Some(default_view), None);
    accessor(vm, d, "location", Some(doc_null), None);
    accessor(vm, d, "doctype", Some(doctype), None);
    accessor(vm, d, "body", Some(body), Some(set_body));
    accessor(vm, d, "dir", Some(dir), Some(set_dir));
    for (k, (name, _)) in DOC_COLORS.iter().enumerate() {
        crate::reflect::def_data_accessor(vm, d, name, doc_color, Some(set_doc_color), Value::smi(k as i32));
    }

    let n = vm.new_plain();
    vm.roots.push(n);
    i3engine_js::builtins::method(vm, n, "newDoc", 3, new_doc);
    i3engine_js::builtins::method(vm, n, "parseHtml", 2, parse_html);
    i3engine_js::builtins::method(vm, n, "parseXml", 2, parse_xml);
    i3engine_js::builtins::method(vm, n, "isDoc", 1, is_doc);
    i3engine_js::builtins::method(vm, n, "parseFragment", 2, parse_fragment);
    i3engine_js::builtins::method(vm, n, "assignDeclarative", 1, assign_declarative);
    i3engine_js::builtins::method(vm, n, "isTemplateContent", 1, is_template_content);
    i3engine_js::builtins::method(vm, n, "tableList", 2, lists::table_list);
    i3engine_js::builtins::method(vm, n, "createDoctype", 4, create_doctype);
    i3engine_js::builtins::method(vm, n, "selChanged", 0, sel_changed);
    crate::mutation::register_range_hook(vm, n);
    i3engine_js::builtins::method(vm, n, "checkInsert", 3, crate::dom::check_insert);
    i3engine_js::builtins::method(vm, n, "pointerCapture", 1, crate::dialog::capture);
    i3engine_js::builtins::method(vm, n, "event", 5, crate::events::make_event);
    i3engine_js::builtins::method(vm, n, "fire", 2, crate::events::fire_made);
    i3engine_js::builtins::method(vm, n, "dialogOpened", 2, crate::dialog::opened);
    i3engine_js::builtins::method(vm, n, "dialogClosed", 1, crate::dialog::closed);
    i3engine_js::builtins::method(vm, n, "topLayer", 2, crate::dialog::top_layer);
    i3engine_js::builtins::method(vm, n, "popoverFocus", 1, crate::dialog::popover_focus);
    i3engine_js::builtins::method(vm, n, "focusedNode", 0, crate::dialog::focused_node);
    i3engine_js::builtins::method(vm, n, "flatParent", 1, crate::dialog::flat_parent);
    i3engine_js::builtins::method(vm, n, "fireSimple", 2, fire_simple);
    i3engine_js::builtins::method(vm, n, "clipboardWrite", 1, crate::editing::clipboard_write);
    i3engine_js::builtins::method(vm, n, "dirty", 1, user_dirty);
    i3engine_js::builtins::method(vm, n, "clearDirty", 1, clear_dirty);
    i3engine_js::builtins::method(vm, n, "userValue", 1, user_value);
    i3engine_js::builtins::method(vm, n, "parseColor", 1, parse_color);
    crate::input::register_activation(vm, n);
    let r = match crate::jscache::run(vm, crate::jscache::Slot::DomExt, SOURCE, "web-domext", n) {
        Ok(r) => r,
        Err(e) => {
            page(vm).embedder.console(2, &alloc::format!("web domext: {}", e));
            vm.roots.pop();
            return;
        }
    };
    vm.roots.pop();
    match r {
        Ok(o) if vm.heap_is_object(o) => {
            vm.persistent.push(o);
            // 値は o から辿れるので生きている。鍵は作ってすぐ使う
            let fetch = |vm: &mut Vm, n: &str| {
                let k = vm.key_from_str(n);
                vm.get(o, k, o).unwrap_or(Value::UNDEFINED)
            };
            let rect = fetch(vm, "rect");
            let list = fetch(vm, "rectList");
            let reset = fetch(vm, "outputReset");
            let submit_form = fetch(vm, "submitForm");
            let sel_get = fetch(vm, "selGet");
            let sel_set = fetch(vm, "selSet");
            let clone_steps = fetch(vm, "cloneSteps");
            let late = fetch(vm, "lateInstall");
            let restore_checked = fetch(vm, "restoreChecked");
            let close_request = fetch(vm, "dialogCloseRequest");
            page(vm).dialog.close_request = close_request;
            let toggled = fetch(vm, "detailsToggled");
            page(vm).dialog.details_toggled = toggled;
            let calls = ["buttonActivated", "popoverPointer", "popoverCloseRequest", "popoverAttr", "topRemoved", "dialogSubmitted"].map(|n| fetch(vm, n));
            page(vm).dialog.calls = calls;
            let edits = ["edit", "compose", "commit", "composition", "caretMove", "editHost", "editText", "copy", "paste", "exposeClipboard"].map(|n| fetch(vm, n));
            let st = &mut page(vm).elems;
            st.edits = edits;
            st.sel_get = sel_get;
            st.sel_set = sel_set;
            st.make_rect = rect;
            st.make_rect_list = list;
            st.output_reset = reset;
            st.submit_form = submit_form;
            st.clone_steps = clone_steps;
            st.late_install = late;
            st.restore_checked = restore_checked;
        }
        Ok(_) => {}
        Err(e) => {
            let m = vm.error_text(e);
            page(vm).embedder.console(2, &alloc::format!("web domext: {}", m));
        }
    }
    cssom(vm);
    xpath(vm);
}

/// N.setSheetText(style 要素, 文字列 | undefined): CSSOM で変えた規則を描画側のスタイルシートに伝える
fn set_sheet_text(vm: &mut Vm, _: Value, args: &[Value]) -> R<Value> {
    let a = i3engine_js::builtins::arg;
    let Some(n) = node_of(vm, a(args, 0)) else { return Ok(Value::UNDEFINED) };
    let t = if a(args, 1) == Value::UNDEFINED { None } else { Some(vm.to_rust_string(a(args, 1))?) };
    page(vm).doc.set_sheet_text(n, t);
    Ok(Value::UNDEFINED)
}

/// CSSOM（domjs/cssom.js）
fn cssom(vm: &mut Vm) {
    let n = vm.new_plain();
    vm.roots.push(n);
    i3engine_js::builtins::method(vm, n, "setSheetText", 2, set_sheet_text);
    i3engine_js::builtins::method(vm, n, "setLinkSheets", 2, crate::link::set_sheets);
    i3engine_js::builtins::method(vm, n, "setAdopted", 2, crate::shadow::set_adopted);
    i3engine_js::builtins::method(vm, n, "setAdoptedText", 2, crate::shadow::set_adopted_text);
    let r = match crate::jscache::run(vm, crate::jscache::Slot::Cssom, CSSOM, "web-cssom", n) {
        Ok(r) => r,
        Err(e) => {
            page(vm).embedder.console(2, &alloc::format!("web cssom: {}", e));
            vm.roots.pop();
            return;
        }
    };
    vm.roots.pop();
    match r {
        Ok(o) if vm.heap_is_object(o) => {
            vm.persistent.push(o);
            let k = vm.key_from_str("makeModuleSheet");
            let f = vm.get(o, k, o).unwrap_or(Value::UNDEFINED);
            page(vm).elems.css_module = f;
        }
        Ok(_) => {}
        Err(e) => {
            let m = vm.error_text(e);
            page(vm).embedder.console(2, &alloc::format!("web cssom: {}", m));
        }
    }
}

/// prelude のあとに、それが要る JS（FormData(form) など）を入れる
pub(crate) fn late(vm: &mut Vm) {
    let f = page(vm).elems.late_install;
    if vm.heap_is_object(f) {
        if let Err(e) = vm.call(f, Value::UNDEFINED, &[]) {
            let m = vm.error_text(e);
            page(vm).embedder.console(2, &alloc::format!("web domext late: {}", m));
        }
    }
}

/// XPath（domjs/xpath.js）
fn xpath(vm: &mut Vm) {
    let n = vm.new_plain();
    vm.roots.push(n);
    let r = match crate::jscache::run(vm, crate::jscache::Slot::Xpath, XPATH, "web-xpath", n) {
        Ok(r) => r,
        Err(e) => {
            page(vm).embedder.console(2, &alloc::format!("web xpath: {}", e));
            vm.roots.pop();
            return;
        }
    };
    vm.roots.pop();
    if let Err(e) = r {
        let m = vm.error_text(e);
        page(vm).embedder.console(2, &alloc::format!("web xpath: {}", m));
    }
}
