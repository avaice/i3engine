//! インターフェース（プロトタイプとコンストラクタ）と、ノードのラッパー
//!
//! ラッパーは ObjKind::Host のオブジェクトで、固定フィールドは [種類 TAG_NODE][ノードの番号]。
//! メンバーは各モジュールの init が `proto(vm, IFACE)` に足す。

use alloc::string::String;

use engine::{Namespace, NodeId, NodeKind, names};
use i3engine_js::builtins::{self, arg};
use i3engine_js::shape::ObjKind;
use i3engine_js::{R, Value, Vm};

use crate::page;

/// Host オブジェクトの種類（固定フィールド 0）
pub const TAG_NODE: i32 = 1;

/// インターフェースの番号。IFACES と同じ順
pub mod iface {
    pub const EVENT_TARGET: usize = 0;
    pub const NODE: usize = 1;
    pub const DOCUMENT: usize = 2;
    pub const DOCUMENT_FRAGMENT: usize = 3;
    pub const DOCUMENT_TYPE: usize = 4;
    pub const CHARACTER_DATA: usize = 5;
    pub const TEXT: usize = 6;
    pub const COMMENT: usize = 7;
    pub const ELEMENT: usize = 8;
    pub const HTML_ELEMENT: usize = 9;
    pub const SVG_ELEMENT: usize = 10;
    pub const WINDOW: usize = 11;
    pub const HTML_UNKNOWN: usize = 12;
    pub const HTML_DIV: usize = 13;
    pub const HTML_SPAN: usize = 14;
    pub const HTML_ANCHOR: usize = 15;
    pub const HTML_IMAGE: usize = 16;
    pub const HTML_SCRIPT: usize = 17;
    pub const HTML_STYLE: usize = 18;
    pub const HTML_LINK: usize = 19;
    pub const HTML_META: usize = 20;
    pub const HTML_HTML: usize = 21;
    pub const HTML_HEAD: usize = 22;
    pub const HTML_BODY: usize = 23;
    pub const HTML_TEMPLATE: usize = 24;
    pub const HTML_INPUT: usize = 25;
    pub const HTML_BUTTON: usize = 26;
    pub const HTML_FORM: usize = 27;
    pub const HTML_IFRAME: usize = 28;
    pub const HTML_CANVAS: usize = 29;
    pub const HTML_MEDIA: usize = 30;
    pub const HTML_VIDEO: usize = 31;
    pub const HTML_AUDIO: usize = 32;
    pub const HTML_TITLE: usize = 33;
    pub const HTML_PARAGRAPH: usize = 34;
    pub const HTML_UL: usize = 35;
    pub const HTML_LI: usize = 36;
    pub const HTML_TEXTAREA: usize = 37;
    pub const HTML_SELECT: usize = 38;
    pub const HTML_OPTION: usize = 39;
    pub const HTML_LABEL: usize = 40;
    pub const HTML_HEADING: usize = 41;
    pub const HTML_TABLE: usize = 42;
    pub const HTML_SLOT: usize = 43;
    pub const NODE_LIST: usize = 44;
    pub const HTML_COLLECTION: usize = 45;
    pub const DOM_TOKEN_LIST: usize = 46;
    pub const CSS_STYLE_DECLARATION: usize = 47;
    pub const DOM_STRING_MAP: usize = 48;
    pub const NAMED_NODE_MAP: usize = 49;
    pub const ATTR: usize = 50;
    pub const HTML_AREA: usize = 51;
    pub const HTML_BASE: usize = 52;
    pub const SHADOW_ROOT: usize = 53;
    pub const CDATA_SECTION: usize = 54;
    pub const PROCESSING_INSTRUCTION: usize = 55;
    pub const HTML_DOCUMENT: usize = 56;
    pub const CUSTOM_ELEMENT_REGISTRY: usize = 57;
    pub const CANVAS_2D: usize = 58;
    pub const HTML_PICTURE: usize = 59;
    pub const HTML_EMBED: usize = 60;
    pub const HTML_OBJECT: usize = 61;
    pub const HTML_PARAM: usize = 62;
    pub const HTML_SOURCE: usize = 63;
    pub const HTML_TRACK: usize = 64;
    pub const HTML_MAP: usize = 65;
    pub const HTML_FIELD_SET: usize = 66;
    pub const HTML_LEGEND: usize = 67;
    pub const HTML_DATA_LIST: usize = 68;
    pub const HTML_OPT_GROUP: usize = 69;
    pub const HTML_OUTPUT: usize = 70;
    pub const HTML_PROGRESS: usize = 71;
    pub const HTML_METER: usize = 72;
    pub const HTML_H_R: usize = 73;
    pub const HTML_PRE: usize = 74;
    pub const HTML_QUOTE: usize = 75;
    pub const HTML_O_LIST: usize = 76;
    pub const HTML_D_LIST: usize = 77;
    pub const HTML_MOD: usize = 78;
    pub const HTML_DETAILS: usize = 79;
    pub const HTML_MENU: usize = 80;
    pub const HTML_DIALOG: usize = 81;
    pub const HTML_MARQUEE: usize = 82;
    pub const HTML_FRAME_SET: usize = 83;
    pub const HTML_FRAME: usize = 84;
    pub const HTML_DIRECTORY: usize = 85;
    pub const HTML_FONT: usize = 86;
    pub const HTML_TABLE_CAPTION: usize = 87;
    pub const HTML_TABLE_COL: usize = 88;
    pub const HTML_TABLE_SECTION: usize = 89;
    pub const HTML_TABLE_ROW: usize = 90;
    pub const HTML_TABLE_CELL: usize = 91;
    pub const HTML_DATA: usize = 92;
    pub const HTML_TIME: usize = 93;
    pub const HTML_B_R: usize = 94;
    pub const XML_DOCUMENT: usize = 95;
    pub const SVG_GRAPHICS: usize = 96;
    pub const SVG_GEOMETRY: usize = 97;
    pub const SVG_TEXT_CONTENT: usize = 98;
    pub const SVG_TEXT_POSITIONING: usize = 99;
    pub const SVG_GRADIENT: usize = 100;
    pub const SVG_ANIMATION: usize = 101;
    pub const SVG_COMPONENT_TRANSFER_FUNCTION: usize = 102;
    pub const HTML_ALL_COLLECTION: usize = 166;
    pub const COUNT: usize = 167;
}

/// (名前, 親)。親は先に並べる
const IFACES: [(&str, usize); iface::COUNT] = {
    use iface::*;
    [
        ("EventTarget", usize::MAX),
        ("Node", EVENT_TARGET),
        ("Document", NODE),
        ("DocumentFragment", NODE),
        ("DocumentType", NODE),
        ("CharacterData", NODE),
        ("Text", CHARACTER_DATA),
        ("Comment", CHARACTER_DATA),
        ("Element", NODE),
        ("HTMLElement", ELEMENT),
        ("SVGElement", ELEMENT),
        ("Window", EVENT_TARGET),
        ("HTMLUnknownElement", HTML_ELEMENT),
        ("HTMLDivElement", HTML_ELEMENT),
        ("HTMLSpanElement", HTML_ELEMENT),
        ("HTMLAnchorElement", HTML_ELEMENT),
        ("HTMLImageElement", HTML_ELEMENT),
        ("HTMLScriptElement", HTML_ELEMENT),
        ("HTMLStyleElement", HTML_ELEMENT),
        ("HTMLLinkElement", HTML_ELEMENT),
        ("HTMLMetaElement", HTML_ELEMENT),
        ("HTMLHtmlElement", HTML_ELEMENT),
        ("HTMLHeadElement", HTML_ELEMENT),
        ("HTMLBodyElement", HTML_ELEMENT),
        ("HTMLTemplateElement", HTML_ELEMENT),
        ("HTMLInputElement", HTML_ELEMENT),
        ("HTMLButtonElement", HTML_ELEMENT),
        ("HTMLFormElement", HTML_ELEMENT),
        ("HTMLIFrameElement", HTML_ELEMENT),
        ("HTMLCanvasElement", HTML_ELEMENT),
        ("HTMLMediaElement", HTML_ELEMENT),
        ("HTMLVideoElement", HTML_MEDIA),
        ("HTMLAudioElement", HTML_MEDIA),
        ("HTMLTitleElement", HTML_ELEMENT),
        ("HTMLParagraphElement", HTML_ELEMENT),
        ("HTMLUListElement", HTML_ELEMENT),
        ("HTMLLIElement", HTML_ELEMENT),
        ("HTMLTextAreaElement", HTML_ELEMENT),
        ("HTMLSelectElement", HTML_ELEMENT),
        ("HTMLOptionElement", HTML_ELEMENT),
        ("HTMLLabelElement", HTML_ELEMENT),
        ("HTMLHeadingElement", HTML_ELEMENT),
        ("HTMLTableElement", HTML_ELEMENT),
        ("HTMLSlotElement", HTML_ELEMENT),
        ("NodeList", usize::MAX),
        ("HTMLCollection", usize::MAX),
        ("DOMTokenList", usize::MAX),
        ("CSSStyleDeclaration", usize::MAX),
        ("DOMStringMap", usize::MAX),
        ("NamedNodeMap", usize::MAX),
        ("Attr", NODE),
        ("HTMLAreaElement", HTML_ELEMENT),
        ("HTMLBaseElement", HTML_ELEMENT),
        ("ShadowRoot", DOCUMENT_FRAGMENT),
        ("CDATASection", TEXT),
        ("ProcessingInstruction", CHARACTER_DATA),
        ("HTMLDocument", DOCUMENT),
        ("CustomElementRegistry", usize::MAX),
        ("CanvasRenderingContext2D", usize::MAX),
        ("HTMLPictureElement", HTML_ELEMENT),
        ("HTMLEmbedElement", HTML_ELEMENT),
        ("HTMLObjectElement", HTML_ELEMENT),
        ("HTMLParamElement", HTML_ELEMENT),
        ("HTMLSourceElement", HTML_ELEMENT),
        ("HTMLTrackElement", HTML_ELEMENT),
        ("HTMLMapElement", HTML_ELEMENT),
        ("HTMLFieldSetElement", HTML_ELEMENT),
        ("HTMLLegendElement", HTML_ELEMENT),
        ("HTMLDataListElement", HTML_ELEMENT),
        ("HTMLOptGroupElement", HTML_ELEMENT),
        ("HTMLOutputElement", HTML_ELEMENT),
        ("HTMLProgressElement", HTML_ELEMENT),
        ("HTMLMeterElement", HTML_ELEMENT),
        ("HTMLHRElement", HTML_ELEMENT),
        ("HTMLPreElement", HTML_ELEMENT),
        ("HTMLQuoteElement", HTML_ELEMENT),
        ("HTMLOListElement", HTML_ELEMENT),
        ("HTMLDListElement", HTML_ELEMENT),
        ("HTMLModElement", HTML_ELEMENT),
        ("HTMLDetailsElement", HTML_ELEMENT),
        ("HTMLMenuElement", HTML_ELEMENT),
        ("HTMLDialogElement", HTML_ELEMENT),
        ("HTMLMarqueeElement", HTML_ELEMENT),
        ("HTMLFrameSetElement", HTML_ELEMENT),
        ("HTMLFrameElement", HTML_ELEMENT),
        ("HTMLDirectoryElement", HTML_ELEMENT),
        ("HTMLFontElement", HTML_ELEMENT),
        ("HTMLTableCaptionElement", HTML_ELEMENT),
        ("HTMLTableColElement", HTML_ELEMENT),
        ("HTMLTableSectionElement", HTML_ELEMENT),
        ("HTMLTableRowElement", HTML_ELEMENT),
        ("HTMLTableCellElement", HTML_ELEMENT),
        ("HTMLDataElement", HTML_ELEMENT),
        ("HTMLTimeElement", HTML_ELEMENT),
        ("HTMLBRElement", HTML_ELEMENT),
        ("XMLDocument", DOCUMENT),
        ("SVGGraphicsElement", SVG_ELEMENT),
        ("SVGGeometryElement", SVG_GRAPHICS),
        ("SVGTextContentElement", SVG_GRAPHICS),
        ("SVGTextPositioningElement", SVG_TEXT_CONTENT),
        ("SVGGradientElement", SVG_ELEMENT),
        ("SVGAnimationElement", SVG_ELEMENT),
        ("SVGComponentTransferFunctionElement", SVG_ELEMENT),
        ("SVGSVGElement", SVG_GRAPHICS),
        ("SVGGElement", SVG_GRAPHICS),
        ("SVGDefsElement", SVG_GRAPHICS),
        ("SVGSymbolElement", SVG_GRAPHICS),
        ("SVGUseElement", SVG_GRAPHICS),
        ("SVGSwitchElement", SVG_GRAPHICS),
        ("SVGImageElement", SVG_GRAPHICS),
        ("SVGForeignObjectElement", SVG_GRAPHICS),
        ("SVGAElement", SVG_GRAPHICS),
        ("SVGPathElement", SVG_GEOMETRY),
        ("SVGRectElement", SVG_GEOMETRY),
        ("SVGCircleElement", SVG_GEOMETRY),
        ("SVGEllipseElement", SVG_GEOMETRY),
        ("SVGLineElement", SVG_GEOMETRY),
        ("SVGPolylineElement", SVG_GEOMETRY),
        ("SVGPolygonElement", SVG_GEOMETRY),
        ("SVGTextElement", SVG_TEXT_POSITIONING),
        ("SVGTSpanElement", SVG_TEXT_POSITIONING),
        ("SVGTextPathElement", SVG_TEXT_CONTENT),
        ("SVGLinearGradientElement", SVG_GRADIENT),
        ("SVGRadialGradientElement", SVG_GRADIENT),
        ("SVGAnimateElement", SVG_ANIMATION),
        ("SVGAnimateMotionElement", SVG_ANIMATION),
        ("SVGAnimateTransformElement", SVG_ANIMATION),
        ("SVGSetElement", SVG_ANIMATION),
        ("SVGFEFuncRElement", SVG_COMPONENT_TRANSFER_FUNCTION),
        ("SVGFEFuncGElement", SVG_COMPONENT_TRANSFER_FUNCTION),
        ("SVGFEFuncBElement", SVG_COMPONENT_TRANSFER_FUNCTION),
        ("SVGFEFuncAElement", SVG_COMPONENT_TRANSFER_FUNCTION),
        ("SVGDescElement", SVG_ELEMENT),
        ("SVGMetadataElement", SVG_ELEMENT),
        ("SVGTitleElement", SVG_ELEMENT),
        ("SVGStyleElement", SVG_ELEMENT),
        ("SVGScriptElement", SVG_ELEMENT),
        ("SVGMarkerElement", SVG_ELEMENT),
        ("SVGPatternElement", SVG_ELEMENT),
        ("SVGStopElement", SVG_ELEMENT),
        ("SVGClipPathElement", SVG_ELEMENT),
        ("SVGMaskElement", SVG_ELEMENT),
        ("SVGViewElement", SVG_ELEMENT),
        ("SVGMPathElement", SVG_ELEMENT),
        ("SVGFilterElement", SVG_ELEMENT),
        ("SVGFEBlendElement", SVG_ELEMENT),
        ("SVGFEColorMatrixElement", SVG_ELEMENT),
        ("SVGFEComponentTransferElement", SVG_ELEMENT),
        ("SVGFECompositeElement", SVG_ELEMENT),
        ("SVGFEConvolveMatrixElement", SVG_ELEMENT),
        ("SVGFEDiffuseLightingElement", SVG_ELEMENT),
        ("SVGFEDisplacementMapElement", SVG_ELEMENT),
        ("SVGFEDistantLightElement", SVG_ELEMENT),
        ("SVGFEDropShadowElement", SVG_ELEMENT),
        ("SVGFEFloodElement", SVG_ELEMENT),
        ("SVGFEGaussianBlurElement", SVG_ELEMENT),
        ("SVGFEImageElement", SVG_ELEMENT),
        ("SVGFEMergeElement", SVG_ELEMENT),
        ("SVGFEMergeNodeElement", SVG_ELEMENT),
        ("SVGFEMorphologyElement", SVG_ELEMENT),
        ("SVGFEOffsetElement", SVG_ELEMENT),
        ("SVGFEPointLightElement", SVG_ELEMENT),
        ("SVGFESpecularLightingElement", SVG_ELEMENT),
        ("SVGFESpotLightElement", SVG_ELEMENT),
        ("SVGFETileElement", SVG_ELEMENT),
        ("SVGFETurbulenceElement", SVG_ELEMENT),
        ("HTMLAllCollection", usize::MAX),
    ]
};

/// 上の match に無い HTML 要素のタグ名 → インターフェース
pub(crate) const TAG_IFACES: &[(&str, usize)] = {
    use iface::*;
    &[
        ("picture", HTML_PICTURE),
        ("embed", HTML_EMBED),
        ("object", HTML_OBJECT),
        ("param", HTML_PARAM),
        ("source", HTML_SOURCE),
        ("track", HTML_TRACK),
        ("map", HTML_MAP),
        ("fieldset", HTML_FIELD_SET),
        ("legend", HTML_LEGEND),
        ("datalist", HTML_DATA_LIST),
        ("optgroup", HTML_OPT_GROUP),
        ("output", HTML_OUTPUT),
        ("progress", HTML_PROGRESS),
        ("meter", HTML_METER),
        ("hr", HTML_H_R),
        ("pre", HTML_PRE),
        ("blockquote", HTML_QUOTE),
        ("q", HTML_QUOTE),
        ("ol", HTML_O_LIST),
        ("dl", HTML_D_LIST),
        ("ins", HTML_MOD),
        ("del", HTML_MOD),
        ("details", HTML_DETAILS),
        ("menu", HTML_MENU),
        ("dialog", HTML_DIALOG),
        ("marquee", HTML_MARQUEE),
        ("frameset", HTML_FRAME_SET),
        ("frame", HTML_FRAME),
        ("dir", HTML_DIRECTORY),
        ("font", HTML_FONT),
        ("caption", HTML_TABLE_CAPTION),
        ("col", HTML_TABLE_COL),
        ("colgroup", HTML_TABLE_COL),
        ("tbody", HTML_TABLE_SECTION),
        ("thead", HTML_TABLE_SECTION),
        ("tfoot", HTML_TABLE_SECTION),
        ("tr", HTML_TABLE_ROW),
        ("td", HTML_TABLE_CELL),
        ("th", HTML_TABLE_CELL),
        ("data", HTML_DATA),
        ("time", HTML_TIME),
        ("br", HTML_B_R),
    ]
};

/// SVG のタグ名 → インターフェースの番号（IFACES の並び）
const SVG_TAG_IFACES: &[(&str, usize)] = &[
    ("svg", 103),
    ("g", 104),
    ("defs", 105),
    ("symbol", 106),
    ("use", 107),
    ("switch", 108),
    ("image", 109),
    ("foreignObject", 110),
    ("a", 111),
    ("path", 112),
    ("rect", 113),
    ("circle", 114),
    ("ellipse", 115),
    ("line", 116),
    ("polyline", 117),
    ("polygon", 118),
    ("text", 119),
    ("tspan", 120),
    ("textPath", 121),
    ("linearGradient", 122),
    ("radialGradient", 123),
    ("animate", 124),
    ("animateMotion", 125),
    ("animateTransform", 126),
    ("set", 127),
    ("feFuncR", 128),
    ("feFuncG", 129),
    ("feFuncB", 130),
    ("feFuncA", 131),
    ("desc", 132),
    ("metadata", 133),
    ("title", 134),
    ("style", 135),
    ("script", 136),
    ("marker", 137),
    ("pattern", 138),
    ("stop", 139),
    ("clipPath", 140),
    ("mask", 141),
    ("view", 142),
    ("mpath", 143),
    ("filter", 144),
    ("feBlend", 145),
    ("feColorMatrix", 146),
    ("feComponentTransfer", 147),
    ("feComposite", 148),
    ("feConvolveMatrix", 149),
    ("feDiffuseLighting", 150),
    ("feDisplacementMap", 151),
    ("feDistantLight", 152),
    ("feDropShadow", 153),
    ("feFlood", 154),
    ("feGaussianBlur", 155),
    ("feImage", 156),
    ("feMerge", 157),
    ("feMergeNode", 158),
    ("feMorphology", 159),
    ("feOffset", 160),
    ("fePointLight", 161),
    ("feSpecularLighting", 162),
    ("feSpotLight", 163),
    ("feTile", 164),
    ("feTurbulence", 165),
];

/// インターフェースのプロトタイプ
pub fn proto(vm: &Vm, i: usize) -> Value {
    page(vm).protos[i]
}

/// 全部のインターフェースを作って global に置く
pub(crate) fn define_interfaces(vm: &mut Vm) {
    let op = vm.intr.object_proto;
    let mut ctors = [Value::UNDEFINED; iface::COUNT];
    for (i, &(name, parent)) in IFACES.iter().enumerate() {
        let pp = if parent == usize::MAX { op } else { page(vm).protos[parent] };
        let p = vm.new_plain_with(pp, 0);
        vm.mark_prototype(p);
        vm.persistent.push(p);
        page(vm).protos.push(p);
        // HTML の要素のコンストラクタは、カスタム要素の super() から呼ばれる
        let f = if is_html_element(i) { crate::custom::html_element_ctor } else { illegal_constructor };
        let c = builtins::ctor(vm, name, 0, f, p);
        if i == iface::HTML_ELEMENT {
            vm.persistent.push(c);
            page(vm).custom.html_ctor = c;
        }
        if parent != usize::MAX {
            let pc = ctors[parent];
            let _ = vm.set_prototype_of(c, pc);
        }
        ctors[i] = c;
        let tag = vm.atoms.sym_to_string_tag;
        let n = vm.intern_str(name);
        vm.put(p, tag, n, i3engine_js::shape::CONFIGURABLE);
    }
}

/// HTMLElement かその子孫のインターフェースか
pub fn is_html_element(mut i: usize) -> bool {
    while i != usize::MAX {
        if i == iface::HTML_ELEMENT {
            return true;
        }
        i = IFACES[i].1;
    }
    false
}

/// インターフェースの定数（コンストラクタとプロトタイプの両方に置く）
pub fn iface_constant(vm: &mut Vm, i: usize, name: &str, v: Value) {
    let p = proto(vm, i);
    vm.put_str(p, name, v, i3engine_js::shape::ENUMERABLE);
    let ck = vm.atoms.constructor;
    if let Ok(c) = vm.get(p, ck, p) {
        if vm.heap_is_object(c) {
            vm.put_str(c, name, v, i3engine_js::shape::ENUMERABLE);
        }
    }
}

fn illegal_constructor(vm: &mut Vm, _this: Value, _args: &[Value]) -> R<Value> {
    Err(vm.type_error("Illegal constructor"))
}

/// ノードに合うインターフェース
pub(crate) fn iface_of(vm: &Vm, n: NodeId) -> usize {
    use iface::*;
    let doc = &page(vm).doc;
    match doc.kind(n) {
        NodeKind::Document if doc.doc_info(n).is_some_and(|i| i.plain) => DOCUMENT,
        NodeKind::Document if doc.doc_info(n).is_some_and(|i| i.xml) => XML_DOCUMENT,
        NodeKind::Document => HTML_DOCUMENT,
        NodeKind::Doctype => DOCUMENT_TYPE,
        NodeKind::Text if doc.is_cdata(n) => CDATA_SECTION,
        NodeKind::Text => TEXT,
        NodeKind::Comment => COMMENT,
        NodeKind::ProcessingInstruction => PROCESSING_INSTRUCTION,
        NodeKind::DocumentFragment if doc.shadow_host(n).is_some() => SHADOW_ROOT,
        NodeKind::TemplateContent | NodeKind::DocumentFragment => DOCUMENT_FRAGMENT,
        NodeKind::Element => match doc.namespace(n) {
            Namespace::Html => {
                let t = doc.tag(n);
                match t {
                    names::DIV => HTML_DIV,
                    names::SPAN => HTML_SPAN,
                    names::A => HTML_ANCHOR,
                    names::IMG => HTML_IMAGE,
                    names::SCRIPT => HTML_SCRIPT,
                    names::STYLE => HTML_STYLE,
                    names::LINK => HTML_LINK,
                    names::META => HTML_META,
                    names::HTML => HTML_HTML,
                    names::HEAD => HTML_HEAD,
                    names::BODY => HTML_BODY,
                    names::TEMPLATE => HTML_TEMPLATE,
                    names::INPUT => HTML_INPUT,
                    names::BUTTON => HTML_BUTTON,
                    names::FORM => HTML_FORM,
                    names::IFRAME => HTML_IFRAME,
                    names::CANVAS => HTML_CANVAS,
                    names::VIDEO => HTML_VIDEO,
                    names::AUDIO => HTML_AUDIO,
                    names::TITLE => HTML_TITLE,
                    names::P => HTML_PARAGRAPH,
                    names::UL => HTML_UL,
                    names::LI => HTML_LI,
                    names::TEXTAREA => HTML_TEXTAREA,
                    names::SELECT => HTML_SELECT,
                    names::OPTION => HTML_OPTION,
                    names::LABEL => HTML_LABEL,
                    names::H1 | names::H2 | names::H3 | names::H4 | names::H5 | names::H6 => HTML_HEADING,
                    names::TABLE => HTML_TABLE,
                    names::SLOT => HTML_SLOT,
                    names::AREA => HTML_AREA,
                    names::BASE => HTML_BASE,
                    // 知っている要素は HTMLElement、知らないもの（カスタム要素も）は HTMLUnknownElement の扱いだが、
                    // 名前に - を含むものは HTMLElement（カスタム要素）
                    _ if t.is_static() => {
                        let k = &page(vm).elems.tag_ifaces;
                        match k.binary_search_by_key(&t.as_u32(), |e| e.0) {
                            Ok(i) => k[i].1 as usize,
                            Err(_) => HTML_ELEMENT,
                        }
                    }
                    _ if doc.atoms().name(t).contains('-') => HTML_ELEMENT,
                    _ => HTML_UNKNOWN,
                }
            }
            Namespace::Svg => {
                let name = doc.atoms().name(doc.tag(n));
                SVG_TAG_IFACES.iter().find(|(tag, _)| *tag == name).map_or(SVG_ELEMENT, |&(_, i)| i)
            }
            _ => ELEMENT,
        },
    }
}

/// ノードのラッパー（1 ノードに 1 つ）
pub fn wrap(vm: &mut Vm, n: NodeId) -> Value {
    let i = n.index();
    {
        let p = page(vm);
        if i < p.wrappers.len() && p.wrappers[i].0 != 0 {
            return p.wrappers[i];
        }
    }
    let proto = match crate::custom::proto_of(vm, n) {
        Some(p) => p,
        None => proto(vm, iface_of(vm, n)),
    };
    new_wrapper(vm, n, proto)
}

/// ノードのラッパーを、プロトタイプを指定して作る（あれば差し替える）
pub fn wrap_with_proto(vm: &mut Vm, n: NodeId, proto: Value) -> Value {
    let i = n.index();
    let w = page(vm).wrappers.get(i).copied().unwrap_or(Value(0));
    if w.0 != 0 {
        if vm.get_prototype_of(w).ok() != Some(proto) {
            let _ = vm.set_prototype_of(w, proto);
        }
        return w;
    }
    new_wrapper(vm, n, proto)
}

fn new_wrapper(vm: &mut Vm, n: NodeId, proto: Value) -> Value {
    debug_assert!(page(vm).doc.is_alive(n));
    let i = n.index();
    // Document と form は名前つきプロパティ（legacy platform object）を持つので exotic にする
    let shape = if page(vm).doc.kind(n) == NodeKind::Document || page(vm).doc.is_html(n, engine::names::FORM) { vm.exotic_shape(proto, 4) } else { vm.root_shape(ObjKind::Host, proto, 4) };
    let o = vm.new_object(shape);
    vm.set_fixed(o, 0, vm.host_value(TAG_NODE));
    vm.set_fixed(o, 1, Value::smi(i as i32));
    let p = page(vm);
    if p.wrappers.len() <= i {
        p.wrappers.resize(i + 1, Value(0));
    }
    p.wrappers[i] = o;
    o
}

/// ノードか null
pub fn wrap_opt(vm: &mut Vm, n: Option<NodeId>) -> Value {
    match n {
        Some(n) => wrap(vm, n),
        None => Value::NULL,
    }
}

/// 値がノードのラッパーなら、そのノード
pub fn node_of(vm: &Vm, v: Value) -> Option<NodeId> {
    if !vm.heap_is_object(v) || vm.obj_kind(v) != ObjKind::Host || vm.fixed(v, 0) != vm.host_value(TAG_NODE) {
        return None;
    }
    Some(NodeId::from_index(vm.fixed(v, 1).as_smi() as usize))
}

/// this のノード（違えば TypeError）
pub fn this_node(vm: &mut Vm, this: Value) -> R<NodeId> {
    match node_of(vm, this) {
        Some(n) => Ok(n),
        None => Err(vm.type_error("Illegal invocation")),
    }
}

/// this の文書ノード
pub fn this_doc(vm: &mut Vm, this: Value) -> R<NodeId> {
    let n = this_node(vm, this)?;
    if page(vm).doc.kind(n) != NodeKind::Document {
        return Err(vm.type_error("Illegal invocation"));
    }
    Ok(n)
}

/// 文書 d が HTML 文書か（XML 文書でないか）
pub fn is_html_doc(vm: &Vm, d: NodeId) -> bool {
    !page(vm).doc.doc_info(d).is_some_and(|i| i.xml)
}

/// this の要素
pub fn this_element(vm: &mut Vm, this: Value) -> R<NodeId> {
    let n = this_node(vm, this)?;
    if page(vm).doc.kind(n) != NodeKind::Element {
        return Err(vm.type_error("Illegal invocation"));
    }
    Ok(n)
}

/// 引数を文字列にする（DOMString）
pub fn str_arg(vm: &mut Vm, args: &[Value], i: usize) -> R<String> {
    let v = arg(args, i);
    let s = vm.to_string(v)?;
    Ok(vm.to_rust(s))
}

/// 引数を文字列にする。null は "" ではなく None（`DOMString?`）
pub fn str_or_null(vm: &mut Vm, args: &[Value], i: usize) -> R<Option<String>> {
    let v = arg(args, i);
    if v == Value::NULL || v == Value::UNDEFINED {
        return Ok(None);
    }
    str_arg(vm, args, i).map(Some)
}

/// Rust の文字列を JS の文字列に
pub fn js_str(vm: &mut Vm, s: &str) -> Value {
    vm.new_str(s)
}

/// 文字列か null
pub fn js_str_opt(vm: &mut Vm, s: Option<&str>) -> Value {
    match s {
        Some(s) => vm.new_str(s),
        None => Value::NULL,
    }
}
