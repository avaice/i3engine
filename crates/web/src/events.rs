//! DOM イベント: EventTarget・Event とその仲間・ディスパッチ・on* ハンドラ・ページの読み込みの段階
//!
//! - リスナーは対象のオブジェクトの私的な Symbol のプロパティ（JS の配列）に持つ。GC から見える。
//!   1 つのリスナー = 生配列 [callback, type, flags, extra]
//! - Event は ObjKind::Host で、固定フィールドは [TAG_EVENT][状態の生配列]。
//!   状態 = [type, target, currentTarget, flags, timeStamp, path, 以降は各インターフェースのメンバー]
//! - on* ハンドラは「HANDLER のリスナー」として同じ配列に入れる（位置は最初に設定したときに決まる）。
//!   内容属性（onclick="..."）は、最初に触れたときと発火のたびに調べて、リスナーと同期する。

use alloc::collections::BTreeSet;
use alloc::format;
use alloc::string::String;
use alloc::vec::Vec;

use engine::{NodeId, NodeKind, names};
use i3engine_js::builtins::{self, arg, host_closure, data};
use i3engine_js::shape::{ACCESSOR, CONFIGURABLE, ENUMERABLE, ObjKind, WRITABLE};
use i3engine_js::vm::NativeFn;
use i3engine_js::{R, Value, Vm};

use crate::binding::{iface, node_of, proto, wrap};
use crate::page;

pub const TAG_EVENT: i32 = 10;
pub const TAG_TARGET: i32 = 11;

// ---- 状態 ----

pub(crate) struct State {
    /// リスナーの配列を持たせる私的な Symbol
    sym: Value,
    /// 経路の親（Node ではない対象の親）を持たせる私的な Symbol
    parent_sym: Value,
    /// マイクロタスクを回し終えたあとに呼ぶ関数（IndexedDB の transaction を非アクティブにする）と、呼ぶ必要があるか
    cp_hook: Value,
    cp_armed: bool,
    /// これまでに報告した例外の数（IndexedDB が、リスナーの例外を知るため）
    reported: u32,
    /// 空文字列（intern 済み）
    empty: Value,
    /// Event の仲間（SPECS と同じ順）
    ifaces: Vec<IfaceInfo>,
    /// 0 loading、1 interactive、2 complete
    ready_state: u8,
    /// 入れ子になったディスパッチの深さ
    depth: u32,
    /// error イベントを出している最中（再入を防ぐ）
    reporting: bool,
    dcl_fired: bool,
    loaded: bool,
    /// passive でない wheel のリスナーを付けたことのある要素の番号と、window・文書・シャドウルートに付けたことがあるか
    wheel_nodes: BTreeSet<u32>,
    wheel_all: bool,
}

impl State {
    pub(crate) fn new() -> State {
        State { sym: Value::UNDEFINED, parent_sym: Value::UNDEFINED, cp_hook: Value::UNDEFINED, cp_armed: false, reported: 0, empty: Value::UNDEFINED, ifaces: Vec::new(), ready_state: 0, depth: 0, reporting: false, dcl_fired: false, loaded: false, wheel_nodes: BTreeSet::new(), wheel_all: false }
    }
}

struct IfaceInfo {
    proto: Value,
    /// 状態の配列の長さ
    total: u32,
}

/// イベントの対象
#[derive(Clone, Copy)]
pub enum Target {
    Window,
    /// 文書ノードも含む
    Node(NodeId),
    /// ノードでも window でもない EventTarget（new EventTarget()、XHR など）
    Obj(Value),
}

// ---- インターフェースの表 ----

#[derive(Clone, Copy)]
enum Ty {
    /// boolean
    B,
    /// double（既定値つき）
    N(f64),
    /// DOMString（既定は ""）
    S,
    /// 何でも（既定は null）
    Null,
    /// 何でも（既定は undefined）
    Undef,
    /// 配列（既定は空）
    Arr,
}

struct Spec {
    name: &'static str,
    parent: usize,
    members: &'static [(&'static str, Ty)],
}

const NONE: usize = usize::MAX;
const EVENT: usize = 0;
const CUSTOM: usize = 1;
const UI: usize = 2;
const MOUSE: usize = 3;
const KEYBOARD: usize = 4;
const FOCUS: usize = 5;
const INPUT: usize = 6;
const POINTER: usize = 7;
const WHEEL: usize = 8;
const ERROR: usize = 9;
const REJECTION: usize = 10;
const MESSAGE: usize = 11;
const PROGRESS: usize = 12;
const TRANSITION: usize = 16;
const ANIMATION: usize = 17;

use Ty::*;

const SPECS: &[Spec] = &[
    Spec { name: "Event", parent: NONE, members: &[] },
    Spec { name: "CustomEvent", parent: EVENT, members: &[("detail", Null)] },
    Spec { name: "UIEvent", parent: EVENT, members: &[("view", Null), ("detail", N(0.0)), ("which", N(0.0))] },
    Spec {
        name: "MouseEvent",
        parent: UI,
        members: &[
            ("screenX", N(0.0)),
            ("screenY", N(0.0)),
            ("clientX", N(0.0)),
            ("clientY", N(0.0)),
            ("ctrlKey", B),
            ("shiftKey", B),
            ("altKey", B),
            ("metaKey", B),
            ("button", N(0.0)),
            ("buttons", N(0.0)),
            ("relatedTarget", Null),
            ("movementX", N(0.0)),
            ("movementY", N(0.0)),
        ],
    },
    Spec {
        name: "KeyboardEvent",
        parent: UI,
        members: &[
            ("key", S),
            ("code", S),
            ("location", N(0.0)),
            ("repeat", B),
            ("isComposing", B),
            ("ctrlKey", B),
            ("shiftKey", B),
            ("altKey", B),
            ("metaKey", B),
            ("charCode", N(0.0)),
            ("keyCode", N(0.0)),
        ],
    },
    Spec { name: "FocusEvent", parent: UI, members: &[("relatedTarget", Null)] },
    Spec { name: "InputEvent", parent: UI, members: &[("data", Null), ("isComposing", B), ("inputType", S), ("dataTransfer", Null)] },
    Spec {
        name: "PointerEvent",
        parent: MOUSE,
        members: &[
            ("pointerId", N(0.0)),
            ("width", N(1.0)),
            ("height", N(1.0)),
            ("pressure", N(0.0)),
            ("tangentialPressure", N(0.0)),
            ("tiltX", N(0.0)),
            ("tiltY", N(0.0)),
            ("twist", N(0.0)),
            ("pointerType", S),
            ("isPrimary", B),
        ],
    },
    Spec { name: "WheelEvent", parent: MOUSE, members: &[("deltaX", N(0.0)), ("deltaY", N(0.0)), ("deltaZ", N(0.0)), ("deltaMode", N(0.0))] },
    Spec { name: "ErrorEvent", parent: EVENT, members: &[("message", S), ("filename", S), ("lineno", N(0.0)), ("colno", N(0.0)), ("error", Null)] },
    Spec { name: "PromiseRejectionEvent", parent: EVENT, members: &[("promise", Undef), ("reason", Undef)] },
    Spec {
        name: "MessageEvent",
        parent: EVENT,
        members: &[("data", Null), ("origin", S), ("lastEventId", S), ("source", Null), ("ports", Arr)],
    },
    Spec { name: "ProgressEvent", parent: EVENT, members: &[("lengthComputable", B), ("loaded", N(0.0)), ("total", N(0.0))] },
    Spec { name: "PopStateEvent", parent: EVENT, members: &[("state", Null)] },
    Spec { name: "HashChangeEvent", parent: EVENT, members: &[("oldURL", S), ("newURL", S)] },
    Spec {
        name: "StorageEvent",
        parent: EVENT,
        members: &[("key", Null), ("oldValue", Null), ("newValue", Null), ("url", S), ("storageArea", Null)],
    },
    Spec { name: "TransitionEvent", parent: EVENT, members: &[("propertyName", S), ("elapsedTime", N(0.0)), ("pseudoElement", S)] },
    Spec { name: "AnimationEvent", parent: EVENT, members: &[("animationName", S), ("elapsedTime", N(0.0)), ("pseudoElement", S)] },
    Spec { name: "CompositionEvent", parent: UI, members: &[("data", S)] },
    Spec { name: "CloseEvent", parent: EVENT, members: &[("wasClean", B), ("code", N(0.0)), ("reason", S)] },
    Spec { name: "SubmitEvent", parent: EVENT, members: &[("submitter", Null)] },
    Spec { name: "BeforeUnloadEvent", parent: EVENT, members: &[] },
    Spec { name: "DeviceMotionEvent", parent: EVENT, members: &[("acceleration", Null), ("accelerationIncludingGravity", Null), ("rotationRate", Null), ("interval", N(0.0))] },
    Spec { name: "DeviceOrientationEvent", parent: EVENT, members: &[("alpha", Null), ("beta", Null), ("gamma", Null), ("absolute", B)] },
    Spec { name: "DragEvent", parent: MOUSE, members: &[("dataTransfer", Null)] },
    Spec { name: "TextEvent", parent: UI, members: &[("data", S)] },
    Spec { name: "ClipboardEvent", parent: EVENT, members: &[("clipboardData", Null)] },
];

/// initXxxEvent の引数（type・bubbles・cancelable の後ろ）: (インターフェース名, メソッド名, メンバー)
const INIT_METHODS: &[(&str, &str, &[&str])] = &[
    ("UIEvent", "initUIEvent", &["view", "detail"]),
    (
        "MouseEvent",
        "initMouseEvent",
        &["view", "detail", "screenX", "screenY", "clientX", "clientY", "ctrlKey", "altKey", "shiftKey", "metaKey", "button", "relatedTarget"],
    ),
    ("KeyboardEvent", "initKeyboardEvent", &["view", "key", "location", "ctrlKey", "altKey", "shiftKey", "metaKey"]),
    ("CompositionEvent", "initCompositionEvent", &["view", "data"]),
    ("TextEvent", "initTextEvent", &["view", "data"]),
    ("MessageEvent", "initMessageEvent", &["data", "origin", "lastEventId", "source", "ports"]),
    ("StorageEvent", "initStorageEvent", &["key", "oldValue", "newValue", "url", "storageArea"]),
];

const S_TYPE: u32 = 0;
const S_TARGET: u32 = 1;
const S_CURRENT: u32 = 2;
const S_FLAGS: u32 = 3;
const S_TIME: u32 = 4;
const S_PATH: u32 = 5;
const S_BASE: u32 = 6;

// イベントの flags（smi）
const F_BUBBLES: i32 = 1;
const F_CANCELABLE: i32 = 2;
const F_COMPOSED: i32 = 4;
const F_CANCELED: i32 = 8;
const F_STOP: i32 = 16;
const F_STOP_IMM: i32 = 32;
const F_PASSIVE: i32 = 64;
const F_DISPATCH: i32 = 128;
const F_TRUSTED: i32 = 256;
const F_INIT: i32 = 512;
const PHASE_SHIFT: i32 = 10;
const PHASE_MASK: i32 = 3 << PHASE_SHIFT;
const IFACE_SHIFT: i32 = 12;

// リスナーの flags
const L_CAPTURE: i32 = 1;
const L_ONCE: i32 = 2;
const L_PASSIVE: i32 = 4;
const L_REMOVED: i32 = 8;
const L_HANDLER: i32 = 16;
/// 内容属性から作ったハンドラ
const L_ATTR: i32 = 32;

/// このインターフェースのメンバー（祖先のものが先）: (名前, 型, 状態の位置)
fn members_of(iface: usize) -> Vec<(&'static str, Ty, u32)> {
    let mut chain = Vec::new();
    let mut i = iface;
    while i != NONE {
        chain.push(i);
        i = SPECS[i].parent;
    }
    let mut out = Vec::new();
    let mut slot = S_BASE;
    for &c in chain.iter().rev() {
        for &(n, t) in SPECS[c].members {
            out.push((n, t, slot));
            slot += 1;
        }
    }
    out
}

fn slot_count(iface: usize) -> u32 {
    let mut n = S_BASE;
    let mut i = iface;
    while i != NONE {
        n += SPECS[i].members.len() as u32;
        i = SPECS[i].parent;
    }
    n
}

/// メンバーの位置（なければ 0）
fn slot_of(iface: usize, name: &str) -> u32 {
    members_of(iface).iter().rev().find(|m| m.0 == name).map(|m| m.2).unwrap_or(0)
}

fn is_a(mut iface: usize, base: usize) -> bool {
    while iface != NONE {
        if iface == base {
            return true;
        }
        iface = SPECS[iface].parent;
    }
    false
}

// ---- ハンドラ名 ----

const HANDLERS: &[&str] = &[
    "abort", "auxclick", "beforeinput", "beforematch", "beforetoggle", "blur", "cancel", "canplay", "canplaythrough", "change", "click", "close", "command",
    "contextlost", "contextmenu", "contextrestored", "copy", "cuechange", "cut", "dblclick", "drag", "dragend", "dragenter", "dragleave",
    "dragover", "dragstart", "drop", "durationchange", "emptied", "ended", "error", "focus", "formdata", "input", "invalid", "keydown",
    "keypress", "keyup", "load", "loadeddata", "loadedmetadata", "loadstart", "mousedown", "mouseenter", "mouseleave", "mousemove",
    "mouseout", "mouseover", "mouseup", "paste", "pause", "play", "playing", "progress", "ratechange", "reset", "resize", "scroll",
    "scrollend", "securitypolicyviolation", "seeked", "seeking", "select", "selectionchange", "slotchange", "stalled", "submit", "suspend",
    "timeupdate", "toggle", "volumechange", "waiting", "wheel", "gotpointercapture", "lostpointercapture", "pointercancel", "pointerdown",
    "pointerenter", "pointerleave", "pointermove", "pointerout", "pointerover", "pointerrawupdate", "pointerup", "animationstart",
    "animationend", "animationiteration", "animationcancel", "transitionrun", "transitionstart", "transitionend", "transitioncancel",
];
const WINDOW_HANDLERS: &[&str] = &[
    "afterprint", "beforeprint", "beforeunload", "hashchange", "languagechange", "message", "messageerror", "offline", "online", "pagehide",
    "pageshow", "popstate", "rejectionhandled", "storage", "unhandledrejection", "unload",
];
const DOCUMENT_HANDLERS: &[&str] = &["readystatechange", "visibilitychange", "fullscreenchange", "fullscreenerror", "pointerlockchange"];
/// <body> の on* が window のものになるイベント
const BODY_REFLECTED: &[&str] = &[
    "blur", "error", "focus", "load", "resize", "scroll", "afterprint", "beforeprint", "beforeunload", "hashchange", "languagechange", "message",
    "messageerror", "offline", "online", "pagehide", "pageshow", "popstate", "rejectionhandled", "storage", "unhandledrejection", "unload",
];

// ---- 初期化 ----

pub(crate) fn init(vm: &mut Vm) {
    let name = vm.new_str("listeners");
    let sym = vm.new_private_symbol(name);
    vm.persistent.push(sym);
    let pname = vm.new_str("eventParent");
    let psym = vm.new_private_symbol(pname);
    vm.persistent.push(psym);
    let empty = vm.intern_str("");
    vm.persistent.push(empty);
    {
        let st = &mut page(vm).events;
        st.sym = sym;
        st.parent_sym = psym;
        st.empty = empty;
    }
    init_event_target(vm);
    init_events(vm);
    let g = vm.global;
    builtins::method(vm, g, "reportError", 1, report_error_native);
    init_handlers(vm);
    init_document(vm);
}

fn def_getter(vm: &mut Vm, o: Value, name: &'static str, f: NativeFn, d: Value) {
    let key = vm.intern_str(name);
    let g = host_closure(vm, name, 0, f, d);
    vm.roots.push(g);
    let a = vm.new_accessor(g, Value::UNDEFINED);
    vm.roots.pop();
    vm.put(o, key, a, ACCESSOR | CONFIGURABLE | ENUMERABLE);
}

fn def_accessor(vm: &mut Vm, o: Value, name: &'static str, get: NativeFn, set: NativeFn) {
    let key = vm.intern_str(name);
    let g = builtins::native(vm, name, 0, get);
    vm.roots.push(g);
    let s = builtins::native(vm, name, 1, set);
    vm.roots.push(s);
    let a = vm.new_accessor(g, s);
    vm.roots.truncate(vm.roots.len() - 2);
    vm.put(o, key, a, ACCESSOR | CONFIGURABLE | ENUMERABLE);
}

fn def_const(vm: &mut Vm, o: Value, name: &str, v: i32) {
    vm.put_str(o, name, Value::smi(v), ENUMERABLE);
}

fn init_event_target(vm: &mut Vm) {
    let p = proto(vm, iface::EVENT_TARGET);
    builtins::method(vm, p, "addEventListener", 2, add_event_listener);
    builtins::method(vm, p, "removeEventListener", 2, remove_event_listener);
    builtins::method(vm, p, "dispatchEvent", 1, dispatch_event);
    // コンストラクタを new できるものに差し替える（Node などは Illegal constructor のまま）
    let g = vm.global;
    let k = vm.intern_str("EventTarget");
    if let Ok(c) = vm.get(g, k, g) {
        let n = builtins::native(vm, "EventTarget", 0, event_target_ctor);
        let idx = vm.fixed(n, 0);
        vm.set_fixed(c, 0, idx);
    }
}

fn init_events(vm: &mut Vm) {
    let tag = vm.atoms.sym_to_string_tag;
    let mut ctors: Vec<Value> = Vec::new();
    for (i, spec) in SPECS.iter().enumerate() {
        let pp = if spec.parent == NONE { vm.intr.object_proto } else { page(vm).events.ifaces[spec.parent].proto };
        let p = vm.new_plain_with(pp, 0);
        vm.mark_prototype(p);
        vm.persistent.push(p);
        page(vm).events.ifaces.push(IfaceInfo { proto: p, total: slot_count(i) });
        let c = builtins::ctor(vm, spec.name, 1, event_ctor, p);
        vm.set_fixed(c, 1, Value::smi(i as i32));
        if spec.parent != NONE {
            let pc = ctors[spec.parent];
            let _ = vm.set_prototype_of(c, pc);
        }
        ctors.push(c);
        let n = vm.intern_str(spec.name);
        vm.put(p, tag, n, CONFIGURABLE);
        for &(name, _, slot) in members_of(i).iter().filter(|m| SPECS[i].members.iter().any(|x| x.0 == m.0)) {
            def_getter(vm, p, name, member_get, Value::smi(slot as i32));
        }
    }
    // Event 本体
    let ep = page(vm).events.ifaces[EVENT].proto;
    let ec = ctors[EVENT];
    for (n, v) in [("NONE", 0), ("CAPTURING_PHASE", 1), ("AT_TARGET", 2), ("BUBBLING_PHASE", 3)] {
        def_const(vm, ep, n, v);
        def_const(vm, ec, n, v);
    }
    macro_rules! getter {
        ($name:expr, $f:expr) => {
            def_getter(vm, ep, $name, $f, Value::UNDEFINED)
        };
    }
    getter!("type", ev_type);
    getter!("target", ev_target);
    getter!("srcElement", ev_target);
    getter!("currentTarget", ev_current_target);
    getter!("eventPhase", ev_phase);
    getter!("bubbles", ev_bubbles);
    getter!("cancelable", ev_cancelable);
    getter!("defaultPrevented", ev_default_prevented);
    getter!("composed", ev_composed);
    getter!("isTrusted", ev_trusted);
    getter!("timeStamp", ev_time_stamp);
    def_accessor(vm, ep, "returnValue", ev_return_value, ev_set_return_value);
    def_accessor(vm, ep, "cancelBubble", ev_cancel_bubble, ev_set_cancel_bubble);
    builtins::method(vm, ep, "stopPropagation", 0, ev_stop_propagation);
    builtins::method(vm, ep, "stopImmediatePropagation", 0, ev_stop_immediate);
    builtins::method(vm, ep, "preventDefault", 0, ev_prevent_default);
    builtins::method(vm, ep, "composedPath", 0, ev_composed_path);
    builtins::method(vm, ep, "initEvent", 1, ev_init_event);
    // CustomEvent
    let cp = page(vm).events.ifaces[CUSTOM].proto;
    builtins::method(vm, cp, "initCustomEvent", 1, ev_init_custom_event);
    for (k, &(iface, name, _)) in INIT_METHODS.iter().enumerate() {
        let p = page(vm).events.ifaces[by_name(iface)].proto;
        let f = host_closure(vm, name, 1, ev_init_typed, Value::smi(k as i32));
        vm.roots.push(f);
        vm.put_str(p, name, f, CONFIGURABLE | WRITABLE | ENUMERABLE);
        vm.roots.pop();
    }
    // MouseEvent の別名と、修飾キー
    let mp = page(vm).events.ifaces[MOUSE].proto;
    let cx = slot_of(MOUSE, "clientX") as i32;
    let cy = slot_of(MOUSE, "clientY") as i32;
    for (n, s) in [("x", cx), ("y", cy)] {
        def_getter(vm, mp, n, member_get, Value::smi(s));
    }
    for (i, n) in ["pageX", "pageY", "offsetX", "offsetY"].into_iter().enumerate() {
        def_getter(vm, mp, n, mouse_point, Value::smi(i as i32));
    }
    builtins::method(vm, mp, "getModifierState", 1, ev_get_modifier_state);
    let kp = page(vm).events.ifaces[KEYBOARD].proto;
    builtins::method(vm, kp, "getModifierState", 1, ev_get_modifier_state);
    for (n, v) in [("DOM_KEY_LOCATION_STANDARD", 0), ("DOM_KEY_LOCATION_LEFT", 1), ("DOM_KEY_LOCATION_RIGHT", 2), ("DOM_KEY_LOCATION_NUMPAD", 3)] {
        def_const(vm, kp, n, v);
        def_const(vm, ctors[KEYBOARD], n, v);
    }
    let wp = page(vm).events.ifaces[WHEEL].proto;
    for (n, v) in [("DOM_DELTA_PIXEL", 0), ("DOM_DELTA_LINE", 1), ("DOM_DELTA_PAGE", 2)] {
        def_const(vm, wp, n, v);
        def_const(vm, ctors[WHEEL], n, v);
    }
}

/// GlobalEventHandlers（onclick など）を HTMLElement・SVGElement・Document・Window に足す
fn init_handlers(vm: &mut Vm) {
    let he = proto(vm, iface::HTML_ELEMENT);
    let se = proto(vm, iface::SVG_ELEMENT);
    let doc = proto(vm, iface::DOCUMENT);
    let win = proto(vm, iface::WINDOW);
    let all = [HANDLERS, WINDOW_HANDLERS, DOCUMENT_HANDLERS];
    for (set, list) in all.iter().enumerate() {
        for &name in list.iter() {
            let ty = vm.intern_str(name);
            let gname: &'static str = alloc::boxed::Box::leak(format!("get on{}", name).into_boxed_str());
            let sname: &'static str = alloc::boxed::Box::leak(format!("set on{}", name).into_boxed_str());
            let g = host_closure(vm, gname, 0, handler_get, ty);
            vm.roots.push(g);
            let s = host_closure(vm, sname, 1, handler_set, ty);
            vm.roots.push(s);
            let a = vm.new_accessor(g, s);
            vm.roots.truncate(vm.roots.len() - 2);
            vm.roots.push(a);
            let key = vm.intern_str(&format!("on{}", name));
            let attrs = ACCESSOR | CONFIGURABLE | ENUMERABLE;
            let targets: &[Value] = match set {
                0 => &[he, se, doc, win],
                1 => &[win],
                _ => &[doc],
            };
            for &t in targets {
                vm.put(t, key, a, attrs);
            }
            vm.roots.pop();
        }
    }
}

fn init_document(vm: &mut Vm) {
    let doc = proto(vm, iface::DOCUMENT);
    builtins::accessor(vm, doc, "readyState", Some(document_ready_state), None);
    builtins::method(vm, doc, "createEvent", 1, document_create_event);
}

// ---- 小さな補助 ----

fn st_get(vm: &Vm, st: Value, i: u32) -> Value {
    vm.array_get(st, i)
}

fn st_set(vm: &mut Vm, st: Value, i: u32, v: Value) {
    vm.array_set(st, i, v)
}

fn ev_flags(vm: &Vm, st: Value) -> i32 {
    vm.array_get(st, S_FLAGS).as_smi()
}

fn set_ev_flags(vm: &mut Vm, st: Value, f: i32) {
    vm.array_set(st, S_FLAGS, Value::smi(f));
}

/// this の Event の状態（違えば TypeError）
fn this_state(vm: &mut Vm, this: Value) -> R<Value> {
    if vm.heap_is_object(this) && vm.obj_kind(this) == ObjKind::Host && vm.host_tag(this) == Some(TAG_EVENT) {
        return Ok(vm.fixed(this, 1));
    }
    Err(vm.type_error("Illegal invocation"))
}

/// Event の状態。文書に結びつかないので、ほかの Realm で作ったものも受け取る
fn event_state(vm: &Vm, ev: Value) -> Option<Value> {
    if vm.heap_is_object(ev) && vm.obj_kind(ev) == ObjKind::Host && vm.host_tag(ev) == Some(TAG_EVENT) {
        Some(vm.fixed(ev, 1))
    } else {
        None
    }
}

fn get_str(vm: &mut Vm, o: Value, name: &str) -> R<Value> {
    let k = vm.key_from_str(name);
    vm.get_v(o, k)
}

/// DOMException（なければ name つきの Error）
fn dom_exception(vm: &mut Vm, name: &str, msg: &str) -> Value {
    let g = vm.global;
    let k = vm.key_from_str("DOMException");
    if let Ok(c) = vm.get(g, k, g) {
        if vm.is_constructor(c) {
            let m = vm.new_str(msg);
            vm.roots.push(m);
            let n = vm.new_str(name);
            vm.roots.pop();
            if let Ok(e) = vm.construct(c, &[m, n], c) {
                return e;
            }
        }
    }
    let ep = vm.intr.error_proto;
    let e = vm.make_error(ep, msg);
    vm.roots.push(e);
    let n = vm.new_str(name);
    vm.put_str(e, "name", n, WRITABLE | CONFIGURABLE);
    vm.roots.pop();
    e
}

fn proto_from_new_target(vm: &mut Vm, fallback: Value) -> R<Value> {
    let nt = vm.native_new_target;
    if !vm.heap_is_object(nt) {
        return Ok(fallback);
    }
    let key = vm.atoms.prototype;
    let p = vm.get(nt, key, nt)?;
    Ok(if vm.heap_is_object(p) { p } else { fallback })
}

// ---- Event の生成 ----

fn alloc_event(vm: &mut Vm, iface: usize, proto: Value) -> Value {
    let total = page(vm).events.ifaces[iface].total;
    let st = vm.alloc_array(total as usize);
    for i in 0..total {
        vm.array_set(st, i, Value::UNDEFINED);
    }
    vm.roots.push(st);
    let shape = vm.root_shape(ObjKind::Host, proto, 2);
    let o = vm.new_object(shape);
    vm.roots.push(o);
    vm.set_fixed(o, 0, vm.host_value(TAG_EVENT));
    vm.set_fixed(o, 1, st);
    let empty = page(vm).events.empty;
    st_set(vm, st, S_TYPE, empty);
    st_set(vm, st, S_TARGET, Value::NULL);
    st_set(vm, st, S_CURRENT, Value::NULL);
    st_set(vm, st, S_FLAGS, Value::smi((iface as i32) << IFACE_SHIFT));
    st_set(vm, st, S_PATH, Value::UNDEFINED);
    let p = page(vm);
    let t = p.embedder.now() - p.time_origin;
    let tv = vm.number(t);
    st_set(vm, st, S_TIME, tv);
    for (_, ty, slot) in members_of(iface) {
        let v = match ty {
            B => Value::FALSE,
            N(d) => vm.number(d),
            S => empty,
            Null => Value::NULL,
            Undef => Value::UNDEFINED,
            Arr => vm.new_array(0),
        };
        st_set(vm, st, slot, v);
    }
    vm.roots.truncate(vm.roots.len() - 2);
    o
}

/// N.event(interface, type, bubbles, cancelable, members): ブラウザが出す（isTrusted な）イベントを作る。
/// interface は名前か、JS で定義したイベントの prototype。members は [名前, 値, ...]（composed は true だけ）。
/// ページが差し替えられるコンストラクタを通さない
pub(crate) fn make_event(vm: &mut Vm, _this: Value, args: &[Value]) -> R<Value> {
    let kind = arg(args, 0);
    let event_type = vm.to_rust_string(arg(args, 1))?;
    let (bubbles, cancelable) = (vm.to_boolean(arg(args, 2)), vm.to_boolean(arg(args, 3)));
    let ev = if vm.heap_is_object(kind) {
        let ev = new_event_i(vm, EVENT, &event_type, bubbles, cancelable);
        vm.set_prototype_of(ev, kind)?;
        ev
    } else {
        let name = vm.to_rust_string(kind)?;
        new_event(vm, &name, &event_type, bubbles, cancelable)
    };
    vm.roots.push(ev);
    let members = arg(args, 4);
    if vm.heap_is_object(members) {
        for i in (0..vm.array_length(members)).step_by(2) {
            let list = vm.elems(members);
            let (name, value) = (vm.array_get(list, i), vm.array_get(list, i + 1));
            let name = vm.to_rust(name);
            if name == "composed" {
                if let Some(st) = event_state(vm, ev) {
                    let f = ev_flags(vm, st);
                    set_ev_flags(vm, st, f | F_COMPOSED);
                }
            } else {
                set_member(vm, ev, &name, value);
            }
        }
    }
    vm.roots.pop();
    Ok(ev)
}

/// N.fire(target, event): N.event で作ったイベントを出す。キャンセルされたら false
pub(crate) fn fire_made(vm: &mut Vm, _this: Value, args: &[Value]) -> R<Value> {
    let target = classify(vm, arg(args, 0));
    Ok(Value::bool(dispatch(vm, arg(args, 1), target, false, false)?))
}

/// ブラウザが出す（isTrusted な）イベントを作る
pub fn new_event(vm: &mut Vm, iface_name: &str, event_type: &str, bubbles: bool, cancelable: bool) -> Value {
    let i = SPECS.iter().position(|s| s.name == iface_name).unwrap_or(EVENT);
    new_event_i(vm, i, event_type, bubbles, cancelable)
}

/// スクリプトが出したことにする（isTrusted が false）
pub(crate) fn distrust(vm: &mut Vm, ev: Value) {
    if let Some(st) = event_state(vm, ev) {
        let f = ev_flags(vm, st);
        set_ev_flags(vm, st, f & !F_TRUSTED);
    }
}

fn new_event_i(vm: &mut Vm, i: usize, event_type: &str, bubbles: bool, cancelable: bool) -> Value {
    let p = page(vm).events.ifaces[i].proto;
    let ev = alloc_event(vm, i, p);
    vm.roots.push(ev);
    let t = vm.intern_str(event_type);
    let st = vm.fixed(ev, 1);
    st_set(vm, st, S_TYPE, t);
    let mut f = ev_flags(vm, st) | F_INIT | F_TRUSTED;
    if bubbles {
        f |= F_BUBBLES;
    }
    if cancelable {
        f |= F_CANCELABLE;
    }
    set_ev_flags(vm, st, f);
    // UIEvent の view は window
    if is_a(i, UI) {
        let g = vm.intr.global_this;
        let s = slot_of(UI, "view");
        st_set(vm, st, s, g);
        // UA が出す UI イベントは composed（enter・leave を除く）
        if !matches!(event_type, "mouseenter" | "mouseleave" | "pointerenter" | "pointerleave") {
            let f = ev_flags(vm, st) | F_COMPOSED;
            set_ev_flags(vm, st, f);
        }
    }
    vm.roots.pop();
    ev
}

/// イベントのメンバーに値を入れる
pub fn set_member(vm: &mut Vm, ev: Value, name: &str, v: Value) {
    if let Some(st) = event_state(vm, ev) {
        let i = ((ev_flags(vm, st) >> IFACE_SHIFT) & 0xff) as usize;
        let s = slot_of(i, name);
        if s != 0 {
            st_set(vm, st, s, v);
        }
    }
}

fn set_member_str(vm: &mut Vm, ev: Value, name: &str, s: &str) {
    let v = vm.new_str(s);
    set_member(vm, ev, name, v);
}

fn set_member_num(vm: &mut Vm, ev: Value, name: &str, x: f64) {
    let v = vm.number(x);
    set_member(vm, ev, name, v);
}

fn event_ctor(vm: &mut Vm, this: Value, args: &[Value]) -> R<Value> {
    let idx = vm.fixed(vm.native_callee, 1).as_smi() as usize;
    let name = SPECS[idx].name;
    if this != Value::HOLE {
        return Err(vm.type_error(&format!(
            "Failed to construct '{}': Please use the 'new' operator, this DOM object constructor cannot be called as a function.",
            name
        )));
    }
    if args.is_empty() {
        return Err(vm.type_error(&format!("Failed to construct '{}': 1 argument required, but only 0 present.", name)));
    }
    let ty = vm.to_string(args[0])?;
    let ty = vm.intern(ty);
    let init = arg(args, 1);
    let init = if init == Value::UNDEFINED || init == Value::NULL {
        None
    } else if vm.heap_is_object(init) {
        Some(init)
    } else {
        return Err(vm.type_error(&format!("Failed to construct '{}': The provided value is not of type '{}Init'.", name, name)));
    };
    let fallback = page(vm).events.ifaces[idx].proto;
    let proto = proto_from_new_target(vm, fallback)?;
    let ev = alloc_event(vm, idx, proto);
    vm.roots.push(ev);
    let r = event_ctor_init(vm, ev, idx, ty, init);
    vm.roots.pop();
    r?;
    Ok(ev)
}

fn event_ctor_init(vm: &mut Vm, ev: Value, idx: usize, ty: Value, init: Option<Value>) -> R<()> {
    let st = vm.fixed(ev, 1);
    st_set(vm, st, S_TYPE, ty);
    let mut f = ev_flags(vm, st) | F_INIT;
    if let Some(init) = init {
        for (n, bit) in [("bubbles", F_BUBBLES), ("cancelable", F_CANCELABLE), ("composed", F_COMPOSED)] {
            let v = get_str(vm, init, n)?;
            if vm.to_boolean(v) {
                f |= bit;
            }
        }
        set_ev_flags(vm, st, f);
        for (n, ty, slot) in members_of(idx) {
            let v = get_str(vm, init, n)?;
            if v == Value::UNDEFINED {
                if idx == REJECTION && n == "promise" {
                    return Err(vm.type_error(
                        "Failed to construct 'PromiseRejectionEvent': Failed to read the 'promise' property from 'PromiseRejectionEventInit': Required member is undefined.",
                    ));
                }
                continue;
            }
            if n == "view" && v != Value::NULL && vm.window_realm(v).is_none() {
                return Err(vm.type_error(&format!("Failed to construct '{}': Failed to read the 'view' property from 'UIEventInit': The provided value is not of type 'Window'.", SPECS[idx].name)));
            }
            let v = match ty {
                B => Value::bool(vm.to_boolean(v)),
                N(_) => {
                    let x = vm.to_number(v)?;
                    vm.number(x)
                }
                S => vm.to_string(v)?,
                Null | Undef | Arr => v,
            };
            st_set(vm, st, slot, v);
        }
    } else {
        set_ev_flags(vm, st, f);
        if idx == REJECTION {
            return Err(vm.type_error(
                "Failed to construct 'PromiseRejectionEvent': 2 arguments required, but only 1 present.",
            ));
        }
    }
    Ok(())
}

fn member_get(vm: &mut Vm, this: Value, _: &[Value]) -> R<Value> {
    let st = this_state(vm, this)?;
    let slot = data(vm).as_smi() as u32;
    if slot >= vm.array_len(st) {
        return Err(vm.type_error("Illegal invocation"));
    }
    Ok(st_get(vm, st, slot))
}

// pageX・pageY・offsetX・offsetY
fn mouse_point(vm: &mut Vm, this: Value, _: &[Value]) -> R<Value> {
    let st = this_state(vm, this)?;
    let which = data(vm).as_smi();
    let (cx, cy) = (slot_of(MOUSE, "clientX"), slot_of(MOUSE, "clientY"));
    if cy >= vm.array_len(st) {
        return Err(vm.type_error("Illegal invocation"));
    }
    let (x, y) = (st_get(vm, st, cx), st_get(vm, st, cy));
    let (x, y) = (vm.to_number(x)?, vm.to_number(y)?);
    let target = st_get(vm, st, S_TARGET);
    let inside = vm.host_realm(target).filter(|_| which >= 2).and_then(|realm| {
        vm.with_realm(realm, |vm| crate::binding::node_of(vm, target).and_then(|n| crate::geometry::point_in(vm, n, x, y)))
    });
    let (x, y) = inside.unwrap_or_else(|| crate::geometry::page_point(vm, x, y));
    Ok(vm.number(if which % 2 == 0 { x } else { y }))
}

// ---- Event の属性とメソッド ----

fn ev_type(vm: &mut Vm, this: Value, _: &[Value]) -> R<Value> {
    let st = this_state(vm, this)?;
    Ok(st_get(vm, st, S_TYPE))
}

fn ev_target(vm: &mut Vm, this: Value, _: &[Value]) -> R<Value> {
    let st = this_state(vm, this)?;
    Ok(st_get(vm, st, S_TARGET))
}

fn ev_current_target(vm: &mut Vm, this: Value, _: &[Value]) -> R<Value> {
    let st = this_state(vm, this)?;
    Ok(st_get(vm, st, S_CURRENT))
}

fn ev_phase(vm: &mut Vm, this: Value, _: &[Value]) -> R<Value> {
    let st = this_state(vm, this)?;
    Ok(Value::smi((ev_flags(vm, st) & PHASE_MASK) >> PHASE_SHIFT))
}

fn flag_get(vm: &mut Vm, this: Value, bit: i32) -> R<Value> {
    let st = this_state(vm, this)?;
    Ok(Value::bool(ev_flags(vm, st) & bit != 0))
}

fn ev_bubbles(vm: &mut Vm, this: Value, _: &[Value]) -> R<Value> {
    flag_get(vm, this, F_BUBBLES)
}
fn ev_cancelable(vm: &mut Vm, this: Value, _: &[Value]) -> R<Value> {
    flag_get(vm, this, F_CANCELABLE)
}
fn ev_default_prevented(vm: &mut Vm, this: Value, _: &[Value]) -> R<Value> {
    flag_get(vm, this, F_CANCELED)
}
fn ev_composed(vm: &mut Vm, this: Value, _: &[Value]) -> R<Value> {
    flag_get(vm, this, F_COMPOSED)
}
fn ev_trusted(vm: &mut Vm, this: Value, _: &[Value]) -> R<Value> {
    flag_get(vm, this, F_TRUSTED)
}
fn ev_cancel_bubble(vm: &mut Vm, this: Value, _: &[Value]) -> R<Value> {
    flag_get(vm, this, F_STOP)
}

fn ev_time_stamp(vm: &mut Vm, this: Value, _: &[Value]) -> R<Value> {
    let st = this_state(vm, this)?;
    Ok(st_get(vm, st, S_TIME))
}

fn ev_return_value(vm: &mut Vm, this: Value, _: &[Value]) -> R<Value> {
    let st = this_state(vm, this)?;
    Ok(Value::bool(ev_flags(vm, st) & F_CANCELED == 0))
}

fn prevent_default(vm: &mut Vm, st: Value) {
    let f = ev_flags(vm, st);
    if f & F_CANCELABLE != 0 && f & F_PASSIVE == 0 {
        set_ev_flags(vm, st, f | F_CANCELED);
    }
}

fn ev_set_return_value(vm: &mut Vm, this: Value, args: &[Value]) -> R<Value> {
    let st = this_state(vm, this)?;
    if !vm.to_boolean(arg(args, 0)) {
        prevent_default(vm, st);
    }
    Ok(Value::UNDEFINED)
}

fn ev_set_cancel_bubble(vm: &mut Vm, this: Value, args: &[Value]) -> R<Value> {
    let st = this_state(vm, this)?;
    if vm.to_boolean(arg(args, 0)) {
        let f = ev_flags(vm, st);
        set_ev_flags(vm, st, f | F_STOP);
    }
    Ok(Value::UNDEFINED)
}

fn ev_stop_propagation(vm: &mut Vm, this: Value, _: &[Value]) -> R<Value> {
    let st = this_state(vm, this)?;
    let f = ev_flags(vm, st);
    set_ev_flags(vm, st, f | F_STOP);
    Ok(Value::UNDEFINED)
}

fn ev_stop_immediate(vm: &mut Vm, this: Value, _: &[Value]) -> R<Value> {
    let st = this_state(vm, this)?;
    let f = ev_flags(vm, st);
    set_ev_flags(vm, st, f | F_STOP | F_STOP_IMM);
    Ok(Value::UNDEFINED)
}

fn ev_prevent_default(vm: &mut Vm, this: Value, _: &[Value]) -> R<Value> {
    let st = this_state(vm, this)?;
    prevent_default(vm, st);
    Ok(Value::UNDEFINED)
}

fn ev_composed_path(vm: &mut Vm, this: Value, _: &[Value]) -> R<Value> {
    let st = this_state(vm, this)?;
    let out = vm.new_array(0);
    let path = st_get(vm, st, S_PATH);
    if path == Value::UNDEFINED {
        return Ok(out);
    }
    vm.roots.push(out);
    let n = path_len(vm, path);
    let realm = vm.array_get(path, n).as_smi() as u32;
    vm.with_realm(realm, |vm| {
        // 今の currentTarget から見えない（閉じた shadow の中の）ものは除く
        let cur = node_of(vm, st_get(vm, st, S_CURRENT));
        for i in 0..n {
            let t = path_at(vm, path, i);
            if let Target::Node(n) = t {
                if crate::shadow::closed_hidden(page(vm), n, cur) {
                    continue;
                }
            }
            let v = target_value(vm, t);
            vm.array_push(out, v);
        }
    });
    vm.roots.pop();
    Ok(out)
}

fn ev_init_event(vm: &mut Vm, this: Value, args: &[Value]) -> R<Value> {
    let st = this_state(vm, this)?;
    if args.is_empty() {
        return Err(vm.type_error("Failed to execute 'initEvent' on 'Event': 1 argument required, but only 0 present."));
    }
    let ty = vm.to_string(args[0])?;
    let ty = vm.intern(ty);
    let b = vm.to_boolean(arg(args, 1));
    let c = vm.to_boolean(arg(args, 2));
    init_event_legacy(vm, st, ty, b, c);
    Ok(Value::UNDEFINED)
}

fn init_event_legacy(vm: &mut Vm, st: Value, ty: Value, bubbles: bool, cancelable: bool) {
    let mut f = ev_flags(vm, st);
    if f & F_DISPATCH != 0 {
        return;
    }
    f |= F_INIT;
    f &= !(F_STOP | F_STOP_IMM | F_CANCELED | F_TRUSTED | F_BUBBLES | F_CANCELABLE);
    if bubbles {
        f |= F_BUBBLES;
    }
    if cancelable {
        f |= F_CANCELABLE;
    }
    set_ev_flags(vm, st, f);
    st_set(vm, st, S_TARGET, Value::NULL);
    st_set(vm, st, S_TYPE, ty);
}

fn ev_init_custom_event(vm: &mut Vm, this: Value, args: &[Value]) -> R<Value> {
    let st = this_state(vm, this)?;
    if args.is_empty() {
        return Err(vm.type_error("Failed to execute 'initCustomEvent' on 'CustomEvent': 1 argument required, but only 0 present."));
    }
    if ev_flags(vm, st) & F_DISPATCH != 0 {
        return Ok(Value::UNDEFINED);
    }
    let ty = vm.to_string(args[0])?;
    let ty = vm.intern(ty);
    let b = vm.to_boolean(arg(args, 1));
    let c = vm.to_boolean(arg(args, 2));
    init_event_legacy(vm, st, ty, b, c);
    let d = match arg(args, 3) {
        Value::UNDEFINED => Value::NULL,
        d => d,
    };
    let s = slot_of(CUSTOM, "detail");
    st_set(vm, st, s, d);
    Ok(Value::UNDEFINED)
}

/// initUIEvent・initMouseEvent など（legacy な初期化）
fn ev_init_typed(vm: &mut Vm, this: Value, args: &[Value]) -> R<Value> {
    let k = data(vm).as_smi() as usize;
    let (iface, name, members) = INIT_METHODS[k];
    let st = this_state(vm, this)?;
    if args.is_empty() {
        return Err(vm.type_error(&format!("Failed to execute '{}' on '{}': 1 argument required, but only 0 present.", name, iface)));
    }
    if ev_flags(vm, st) & F_DISPATCH != 0 {
        return Ok(Value::UNDEFINED);
    }
    let ty = vm.to_string(args[0])?;
    let ty = vm.intern(ty);
    let b = vm.to_boolean(arg(args, 1));
    let c = vm.to_boolean(arg(args, 2));
    let i = by_name(iface);
    let all = members_of(i);
    let mut vals: Vec<(u32, Value)> = Vec::new();
    for (j, m) in members.iter().enumerate() {
        let Some(&(_, ty_, slot)) = all.iter().rev().find(|x| x.0 == *m) else { continue };
        let v = arg(args, 3 + j);
        let v = if v == Value::UNDEFINED {
            match ty_ {
                B => Value::FALSE,
                N(d) => vm.number(d),
                S => page(vm).events.empty,
                Null => Value::NULL,
                Undef => Value::UNDEFINED,
                Arr => vm.new_array(0),
            }
        } else {
            match ty_ {
                B => Value::bool(vm.to_boolean(v)),
                N(_) => {
                    let x = vm.to_number(v)?;
                    vm.number(x)
                }
                S => vm.to_string(v)?,
                Arr => {
                    if vm.heap_is_object(v) { v } else { vm.new_array(0) }
                }
                Null | Undef => {
                    if *m == "view" && v != Value::NULL && vm.window_realm(v).is_none() {
                        return Err(vm.type_error(&format!("Failed to execute '{}' on '{}': parameter 4 is not of type 'Window'.", name, iface)));
                    }
                    v
                }
            }
        };
        vals.push((slot, v));
    }
    init_event_legacy(vm, st, ty, b, c);
    for (slot, v) in vals {
        st_set(vm, st, slot, v);
    }
    Ok(Value::UNDEFINED)
}

fn ev_get_modifier_state(vm: &mut Vm, this: Value, args: &[Value]) -> R<Value> {
    let st = this_state(vm, this)?;
    let key = vm.to_string(arg(args, 0))?;
    let key = vm.to_rust(key);
    let i = ((ev_flags(vm, st) >> IFACE_SHIFT) & 0xff) as usize;
    let name = match key.as_str() {
        "Control" => "ctrlKey",
        "Shift" => "shiftKey",
        "Alt" => "altKey",
        "Meta" => "metaKey",
        _ => return Ok(Value::FALSE),
    };
    let s = slot_of(i, name);
    if s == 0 {
        return Ok(Value::FALSE);
    }
    Ok(st_get(vm, st, s))
}

// ---- Document ----

fn document_ready_state(vm: &mut Vm, this: Value, _: &[Value]) -> R<Value> {
    let d = crate::binding::this_doc(vm, this)?;
    let rs = if d == page(vm).doc.root() { page(vm).events.ready_state } else { 2 };
    let s = match rs {
        0 => "loading",
        1 => "interactive",
        _ => "complete",
    };
    Ok(vm.new_str(s))
}

fn by_name(n: &str) -> usize {
    SPECS.iter().position(|s| s.name == n).unwrap_or(EVENT)
}

fn document_create_event(vm: &mut Vm, _this: Value, args: &[Value]) -> R<Value> {
    if args.is_empty() {
        return Err(vm.type_error("Failed to execute 'createEvent' on 'Document': 1 argument required, but only 0 present."));
    }
    let s = vm.to_string(args[0])?;
    let s = vm.to_rust(s);
    let lower = s.to_ascii_lowercase();
    let i = match lower.as_str() {
        "event" | "events" | "htmlevents" | "svgevents" => EVENT,
        "customevent" => CUSTOM,
        "uievent" | "uievents" => UI,
        "mouseevent" | "mouseevents" => MOUSE,
        "keyboardevent" => KEYBOARD,
        "focusevent" => FOCUS,
        "messageevent" => MESSAGE,
        "compositionevent" => 18,
        "hashchangeevent" => 14,
        "storageevent" => 15,
        "beforeunloadevent" => by_name("BeforeUnloadEvent"),
        "devicemotionevent" => by_name("DeviceMotionEvent"),
        "deviceorientationevent" => by_name("DeviceOrientationEvent"),
        "dragevent" => by_name("DragEvent"),
        "textevent" => by_name("TextEvent"),
        _ => {
            let e = dom_exception(vm, "NotSupportedError", &format!("Failed to execute 'createEvent' on 'Document': The provided event type ('{}') is invalid.", s));
            return Err(e);
        }
    };
    let p = page(vm).events.ifaces[i].proto;
    // initEvent 前の状態（INIT 立たず）
    Ok(alloc_event(vm, i, p))
}

// ---- EventTarget ----

fn event_target_ctor(vm: &mut Vm, this: Value, _args: &[Value]) -> R<Value> {
    if this != Value::HOLE {
        return Err(vm.type_error(
            "Failed to construct 'EventTarget': Please use the 'new' operator, this DOM object constructor cannot be called as a function.",
        ));
    }
    let fallback = proto(vm, iface::EVENT_TARGET);
    let p = proto_from_new_target(vm, fallback)?;
    let shape = vm.root_shape(ObjKind::Host, p, 4);
    let o = vm.new_object(shape);
    vm.set_fixed(o, 0, vm.host_value(TAG_TARGET));
    vm.set_fixed(o, 1, Value::UNDEFINED);
    Ok(o)
}

/// EventTarget のメソッドの this（undefined なら global）
fn this_target(vm: &mut Vm, this: Value) -> R<Value> {
    if this == Value::UNDEFINED || this == Value::NULL {
        return Ok(vm.intr.global_this);
    }
    if vm.heap_is_object(this) {
        if vm.is_global_this(this) || node_of(vm, this).is_some() {
            return Ok(this);
        }
        if vm.obj_kind(this) == ObjKind::Host && vm.fixed(this, 0) == vm.host_value(TAG_TARGET) {
            return Ok(this);
        }
        // EventTarget.prototype を継承しているオブジェクト
        let et = proto(vm, iface::EVENT_TARGET);
        let mut cur = vm.get_prototype_of(this)?;
        while vm.heap_is_object(cur) {
            if cur == et {
                return Ok(this);
            }
            cur = vm.get_prototype_of(cur)?;
        }
    }
    Err(vm.type_error("Illegal invocation"))
}

fn classify(vm: &Vm, v: Value) -> Target {
    if let Some(n) = node_of(vm, v) {
        Target::Node(n)
    } else if vm.is_global_this(v) {
        Target::Window
    } else {
        Target::Obj(v)
    }
}

/// 対象の JS オブジェクト（ノードのラッパーは作る）
pub fn target_value(vm: &mut Vm, t: Target) -> Value {
    match t {
        Target::Window => vm.intr.global_this,
        Target::Node(n) => wrap(vm, n),
        Target::Obj(v) => v,
    }
}

// ---- リスナーの表 ----

/// リスナーの表を持つオブジェクト。window なら、WindowProxy ではなく大域オブジェクト
fn list_holder(vm: &Vm, t: Value) -> Value {
    if vm.is_global_this(t) { vm.global } else { t }
}

fn list_get(vm: &mut Vm, t: Value) -> Option<Value> {
    let t = list_holder(vm, t);
    let sym = page(vm).events.sym;
    match vm.get(t, sym, t) {
        Ok(v) if vm.heap_is_object(v) => Some(v),
        _ => None,
    }
}

fn list_ensure(vm: &mut Vm, t: Value) -> Value {
    if let Some(l) = list_get(vm, t) {
        return l;
    }
    let l = vm.new_array(0);
    let sym = page(vm).events.sym;
    let t = list_holder(vm, t);
    vm.put(t, sym, l, WRITABLE);
    l
}

fn list_len(vm: &Vm, l: Value) -> u32 {
    vm.array_length(l)
}

fn list_at(vm: &Vm, l: Value, i: u32) -> Value {
    let e = vm.elems(l);
    vm.array_get(e, i)
}

fn new_entry(vm: &mut Vm, cb: Value, ty: Value, flags: i32, extra: Value) -> Value {
    let e = vm.alloc_array(4);
    vm.array_set(e, 0, cb);
    vm.array_set(e, 1, ty);
    vm.array_set(e, 2, Value::smi(flags));
    vm.array_set(e, 3, extra);
    e
}

fn ent_flags(vm: &Vm, e: Value) -> i32 {
    vm.array_get(e, 2).as_smi()
}

fn set_ent_flags(vm: &mut Vm, e: Value, f: i32) {
    vm.array_set(e, 2, Value::smi(f));
}

/// リスナーを外す（印をつけ、表を作り直す。発火中の写しには REMOVED で伝わる）
fn remove_entry(vm: &mut Vm, t: Value, e: Value) {
    let f = ent_flags(vm, e);
    set_ent_flags(vm, e, f | L_REMOVED);
    let Some(l) = list_get(vm, t) else { return };
    let n = list_len(vm, l);
    let nl = vm.new_array(0);
    vm.roots.push(nl);
    for i in 0..n {
        let x = list_at(vm, l, i);
        if x != e {
            vm.array_push(nl, x);
        }
    }
    vm.roots.pop();
    let sym = page(vm).events.sym;
    let _ = vm.set(t, sym, nl, t);
}

fn find_listener(vm: &Vm, l: Value, ty: Value, cb: Value, capture: bool) -> Option<Value> {
    for i in 0..list_len(vm, l) {
        let e = list_at(vm, l, i);
        let f = ent_flags(vm, e);
        if f & (L_HANDLER | L_REMOVED) == 0 && vm.array_get(e, 1) == ty && vm.array_get(e, 0) == cb && (f & L_CAPTURE != 0) == capture {
            return Some(e);
        }
    }
    None
}

fn type_arg(vm: &mut Vm, v: Value) -> R<Value> {
    let s = vm.to_string(v)?;
    Ok(vm.intern(s))
}

fn add_event_listener(vm: &mut Vm, this: Value, args: &[Value]) -> R<Value> {
    let t = this_target(vm, this)?;
    if args.len() < 2 {
        return Err(vm.type_error(&format!(
            "Failed to execute 'addEventListener' on 'EventTarget': 2 arguments required, but only {} present.",
            args.len()
        )));
    }
    let ty = type_arg(vm, args[0])?;
    let cb = args[1];
    if cb == Value::NULL || cb == Value::UNDEFINED {
        return Ok(Value::UNDEFINED);
    }
    if !vm.heap_is_object(cb) {
        return Err(vm.type_error("Failed to execute 'addEventListener' on 'EventTarget': parameter 2 is not of type 'Object'."));
    }
    let mut flags = 0;
    let mut signal = Value::UNDEFINED;
    let mut passive_set = false;
    let opts = arg(args, 2);
    if vm.heap_is_object(opts) {
        let v = get_str(vm, opts, "capture")?;
        if vm.to_boolean(v) {
            flags |= L_CAPTURE;
        }
        let v = get_str(vm, opts, "once")?;
        if vm.to_boolean(v) {
            flags |= L_ONCE;
        }
        let v = get_str(vm, opts, "passive")?;
        if v != Value::UNDEFINED {
            passive_set = true;
            if vm.to_boolean(v) {
                flags |= L_PASSIVE;
            }
        }
        signal = get_str(vm, opts, "signal")?;
        if signal != Value::UNDEFINED && !vm.heap_is_object(signal) {
            return Err(vm.type_error("Failed to execute 'addEventListener' on 'EventTarget': Failed to read the 'signal' property from 'AddEventListenerOptions': Failed to convert value to 'AbortSignal'."));
        }
    } else if vm.to_boolean(opts) {
        flags |= L_CAPTURE;
    }
    if !passive_set && default_passive(vm, t, ty) {
        flags |= L_PASSIVE;
    }
    // signal が中止済みなら足さない
    if signal != Value::UNDEFINED {
        let a = get_str(vm, signal, "aborted")?;
        if vm.to_boolean(a) {
            return Ok(Value::UNDEFINED);
        }
    }
    // 内容属性のハンドラを先に登録しておく（順序のため）
    sync_for_add(vm, t, ty);
    let l = list_ensure(vm, t);
    if find_listener(vm, l, ty, cb, flags & L_CAPTURE != 0).is_some() {
        return Ok(Value::UNDEFINED);
    }
    if flags & L_PASSIVE == 0 {
        note_wheel(vm, t, ty);
    }
    let e = new_entry(vm, cb, ty, flags, Value::UNDEFINED);
    vm.roots.push(e);
    vm.array_push(l, e);
    vm.roots.pop();
    if signal != Value::UNDEFINED {
        let add = get_str(vm, signal, "addEventListener")?;
        if vm.is_callable(add) {
            let d = vm.alloc_array(2);
            vm.array_set(d, 0, t);
            vm.array_set(d, 1, e);
            let f = host_closure(vm, "abort", 0, abort_remove, d);
            vm.roots.push(f);
            let o = vm.new_plain();
            vm.roots.push(o);
            vm.put_str(o, "once", Value::TRUE, i3engine_js::shape::DEFAULT);
            let at = vm.intern_str("abort");
            let r = vm.call(add, signal, &[at, f, o]);
            vm.roots.truncate(vm.roots.len() - 2);
            r?;
        }
    }
    Ok(Value::UNDEFINED)
}

/// 内容属性のハンドラの順番を、足すリスナーより前に決める。文書の決まりがまだ決まっていないことがあるので、
/// 属性を関数にするのは、使うときにする
fn sync_for_add(vm: &mut Vm, t: Value, ty: Value) {
    let tyname = vm.to_rust(ty);
    let tg = classify(vm, t);
    let reflected = BODY_REFLECTED.contains(&tyname.as_str());
    let Some(atom) = attr_atom(vm, &tyname) else { return };
    let src = attr_source(vm, tg, reflected);
    if src.is_none_or(|n| page(vm).doc.attr(n, atom).is_none()) {
        return;
    }
    let l = list_ensure(vm, t);
    if find_handler(vm, l, ty).is_none() {
        let e = new_entry(vm, Value::NULL, ty, L_HANDLER | L_ATTR, Value::UNDEFINED);
        vm.roots.push(e);
        vm.array_push(l, e);
        vm.roots.pop();
    }
}

fn abort_remove(vm: &mut Vm, _this: Value, _: &[Value]) -> R<Value> {
    let d = data(vm);
    let t = vm.array_get(d, 0);
    let e = vm.array_get(d, 1);
    remove_entry(vm, t, e);
    Ok(Value::UNDEFINED)
}

fn is_wheel(name: &str) -> bool {
    matches!(name, "wheel" | "mousewheel")
}

// 対象 t に、passive でない ty のリスナーを付ける
fn note_wheel(vm: &mut Vm, t: Value, ty: Value) {
    if !is_wheel(&vm.to_rust(ty)) {
        return;
    }
    match classify(vm, t) {
        // 文書とシャドウルートは、表示上の祖先をたどっても出てこない
        Target::Node(n) if page(vm).doc.kind(n) != NodeKind::Element => page(vm).events.wheel_all = true,
        Target::Window => page(vm).events.wheel_all = true,
        Target::Node(n) => drop(page(vm).events.wheel_nodes.insert(n.index() as u32)),
        Target::Obj(_) => {}
    }
}

/// node の上で回したホイールを、ページが preventDefault で止めるかもしれないか（外したリスナーも数える）。
/// JS を動かさないので、スクリプトの実行中にも呼べる
pub fn may_hold_wheel(p: &crate::Page, node: NodeId) -> bool {
    let attrs = ["onwheel", "onmousewheel"].map(|name| p.doc.atoms().get(name));
    let holds = |n: NodeId| p.events.wheel_nodes.contains(&(n.index() as u32)) || attrs.iter().flatten().any(|&a| p.doc.attr(n, a).is_some());
    p.events.wheel_all || core::iter::successors(Some(node), |&n| p.doc.flat_parent(n)).any(holds)
}

/// window・document・body での wheel/touch は既定で passive
fn default_passive(vm: &mut Vm, t: Value, ty: Value) -> bool {
    let name = vm.to_rust(ty);
    if !matches!(name.as_str(), "wheel" | "mousewheel" | "touchstart" | "touchmove") {
        return false;
    }
    match classify(vm, t) {
        Target::Window => true,
        Target::Node(n) => {
            let doc = &page(vm).doc;
            doc.kind(n) == NodeKind::Document || doc.is_html(n, names::BODY) || doc.is_html(n, names::HTML)
        }
        Target::Obj(_) => false,
    }
}

fn remove_event_listener(vm: &mut Vm, this: Value, args: &[Value]) -> R<Value> {
    let t = this_target(vm, this)?;
    if args.len() < 2 {
        return Err(vm.type_error(&format!(
            "Failed to execute 'removeEventListener' on 'EventTarget': 2 arguments required, but only {} present.",
            args.len()
        )));
    }
    let ty = type_arg(vm, args[0])?;
    let cb = args[1];
    if cb == Value::NULL || cb == Value::UNDEFINED {
        return Ok(Value::UNDEFINED);
    }
    if !vm.heap_is_object(cb) {
        return Err(vm.type_error("Failed to execute 'removeEventListener' on 'EventTarget': parameter 2 is not of type 'Object'."));
    }
    let opts = arg(args, 2);
    let capture = if vm.heap_is_object(opts) {
        let v = get_str(vm, opts, "capture")?;
        vm.to_boolean(v)
    } else {
        vm.to_boolean(opts)
    };
    if let Some(l) = list_get(vm, t) {
        if let Some(e) = find_listener(vm, l, ty, cb, capture) {
            remove_entry(vm, t, e);
        }
    }
    Ok(Value::UNDEFINED)
}

fn dispatch_event(vm: &mut Vm, this: Value, args: &[Value]) -> R<Value> {
    let t = this_target(vm, this)?;
    if args.is_empty() {
        return Err(vm.type_error("Failed to execute 'dispatchEvent' on 'EventTarget': 1 argument required, but only 0 present."));
    }
    let ev = args[0];
    if event_state(vm, ev).is_none() {
        return Err(vm.type_error("Failed to execute 'dispatchEvent' on 'EventTarget': parameter 1 is not of type 'Event'."));
    }
    let target = classify(vm, t);
    if let Some(st) = event_state(vm, ev) {
        // 出している最中のイベントは、dispatch が断る
        let f = ev_flags(vm, st);
        if f & F_DISPATCH == 0 {
            set_ev_flags(vm, st, f & !F_TRUSTED);
        }
    }
    let ok = dispatch(vm, ev, target, false, false)?;
    Ok(Value::bool(ok))
}

// ---- ディスパッチ ----

/// 経路の長さ。生配列の最後には、ノードの番号が指す文書の Realm を入れる
fn path_len(vm: &Vm, path: Value) -> u32 {
    vm.array_len(path) - 1
}

/// 経路の i 番目（状態に積んだ生配列から）
fn path_at(vm: &Vm, path: Value, i: u32) -> Target {
    let v = vm.array_get(path, i);
    if v.is_smi() {
        let n = v.as_smi();
        if n < 0 { Target::Window } else { Target::Node(NodeId::from_index(n as usize)) }
    } else {
        Target::Obj(v)
    }
}

fn build_path(vm: &mut Vm, target: Target, is_load: bool, composed: bool) -> Value {
    let a = match target {
        Target::Node(n) => {
            let mut nodes: Vec<NodeId> = Vec::new();
            let mut cur = Some(n);
            let mut last_doc = false;
            {
                let p = page(vm);
                let doc = &p.doc;
                let shadows = doc.has_shadows();
                let top = if shadows { crate::shadow::root(doc, n) } else { n };
                while let Some(c) = cur {
                    nodes.push(c);
                    last_doc = doc.kind(c) == NodeKind::Document && doc.doc_info(c).is_none_or(|i| i.context != 0);
                    cur = if !shadows {
                        doc.parent(c)
                    } else if let Some(s) = crate::shadow::assigned_slot(p, c) {
                        // slot に割り当てられたノードの親は slot
                        Some(s)
                    } else if let Some(h) = doc.shadow_host(c) {
                        // composed でないイベントは、対象のいる shadow root で止まる
                        if !composed && c == top { None } else { Some(h) }
                    } else {
                        doc.parent(c)
                    };
                }
            }
            let window = last_doc && !is_load;
            let a = vm.alloc_array(nodes.len() + window as usize + 1);
            for (i, n) in nodes.iter().enumerate() {
                vm.array_set(a, i as u32, Value::smi(n.index() as i32));
            }
            if window {
                vm.array_set(a, nodes.len() as u32, Value::smi(-1));
            }
            a
        }
        Target::Window => {
            let a = vm.alloc_array(2);
            vm.array_set(a, 0, Value::smi(-1));
            a
        }
        Target::Obj(v) => {
            // 親の連鎖（IndexedDB の request → transaction → database など）
            let psym = page(vm).events.parent_sym;
            let mut chain: Vec<Value> = Vec::new();
            chain.push(v);
            while chain.len() < 8 {
                let last = chain[chain.len() - 1];
                match vm.get(last, psym, last) {
                    Ok(p) if vm.heap_is_object(p) => chain.push(p),
                    _ => break,
                }
            }
            let a = vm.alloc_array(chain.len() + 1);
            for (i, c) in chain.iter().enumerate() {
                vm.array_set(a, i as u32, *c);
            }
            a
        }
    };
    let (last, realm) = (path_len(vm, a), vm.current_realm());
    vm.array_set(a, last, Value::smi(realm as i32));
    a
}

/// N.setCheckpointHook(f): マイクロタスクを回し終えたあとに（仕掛けたときだけ）呼ぶ関数
pub(crate) fn set_checkpoint_hook(vm: &mut Vm, _this: Value, args: &[Value]) -> R<Value> {
    let f = args.first().copied().unwrap_or(Value::UNDEFINED);
    if vm.is_callable(f) {
        vm.persistent.push(f);
        page(vm).events.cp_hook = f;
    }
    Ok(Value::UNDEFINED)
}

/// N.reportCount(): これまでに報告した例外の数
pub(crate) fn report_count(vm: &mut Vm, _this: Value, _args: &[Value]) -> R<Value> {
    let n = page(vm).events.reported;
    Ok(Value::smi((n & 0x3fff_ffff) as i32))
}

/// N.armCheckpoint(): 次にマイクロタスクを回し終えたとき、hook を呼ぶ
pub(crate) fn arm_checkpoint(vm: &mut Vm, _this: Value, _args: &[Value]) -> R<Value> {
    page(vm).events.cp_armed = true;
    Ok(Value::UNDEFINED)
}

/// 経路の親を決める（obj の親を parent に。null で外す）
pub(crate) fn set_event_parent(vm: &mut Vm, _this: Value, args: &[Value]) -> R<Value> {
    let psym = page(vm).events.parent_sym;
    let o = args.first().copied().unwrap_or(Value::UNDEFINED);
    if vm.heap_is_object(o) {
        let p = args.get(1).copied().unwrap_or(Value::NULL);
        vm.put(o, psym, p, WRITABLE);
    }
    Ok(Value::UNDEFINED)
}

/// DOM 仕様のディスパッチ。戻り値は「キャンセルされなかった」か。
/// host: ブラウザ本体から呼ばれた（スタックが空）なら、リスナーのあとにマイクロタスクを回す
pub fn dispatch(vm: &mut Vm, ev: Value, target: Target, host: bool, legacy_target_override: bool) -> R<bool> {
    let Some(st) = event_state(vm, ev) else {
        return Err(vm.type_error("parameter 1 is not of type 'Event'."));
    };
    let f = ev_flags(vm, st);
    if f & F_DISPATCH != 0 || f & F_INIT == 0 {
        return Err(dom_exception(vm, "InvalidStateError", "Failed to execute 'dispatchEvent' on 'EventTarget': The event is already being dispatched."));
    }
    set_ev_flags(vm, st, f | F_DISPATCH);
    let ty = st_get(vm, st, S_TYPE);
    let tyname = vm.to_rust(ty);
    let path = build_path(vm, target, tyname == "load" && matches!(target, Target::Node(_)), f & F_COMPOSED != 0);
    // 対象が shadow の中なら、リスナーごとに見せる target を変える（retarget）
    let shadowed = match target {
        Target::Node(n) => page(vm).doc.has_shadows() && crate::shadow::in_shadow(&page(vm).doc, n),
        _ => false,
    };
    vm.roots.push(path);
    vm.roots.push(ev);
    st_set(vm, st, S_PATH, path);
    let tv = target_value(vm, target);
    let shown = if legacy_target_override && matches!(target, Target::Window) {
        let root = page(vm).doc.root();
        wrap(vm, root)
    } else {
        tv
    };
    st_set(vm, st, S_TARGET, shown);
    let ctx = Ctx {
        ty,
        attr: attr_atom(vm, &tyname),
        reflected: BODY_REFLECTED.contains(&tyname.as_str()),
        tyname,
        checkpoint: host && page(vm).events.depth == 0,
        retarget: if shadowed { if let Target::Node(n) = target { Some(n) } else { None } } else { None },
    };
    page(vm).events.depth += 1;
    let n = path_len(vm, path);
    // click の activation behavior を持つ一番内側の要素（対象か、泡立つなら祖先）
    let mut act: Option<NodeId> = None;
    if ctx.tyname == "click" && is_a(((f >> IFACE_SHIFT) & 0xff) as usize, MOUSE) {
        let bub = f & F_BUBBLES != 0;
        let mut inside = false;
        for i in 0..n {
            if i > 0 && !bub {
                break;
            }
            if let Target::Node(c) = path_at(vm, path, i) {
                if crate::host::has_activation(vm, c) {
                    // label の中の interactive content へのクリックでは、label は何もしない
                    if !(inside && page(vm).doc.is_html(c, names::LABEL)) {
                        act = Some(c);
                    }
                    break;
                }
                inside |= crate::host::is_interactive(vm, c);
            }
        }
    }
    let pre = act.and_then(|el| crate::form::pre_click(vm, el));
    // 対象として扱う所: 元の対象と、retarget で対象が host に変わる所（shadow host）
    let at_target = |vm: &Vm, i: u32| -> bool {
        if i == 0 {
            return true;
        }
        match (ctx.retarget, path_at(vm, path, i)) {
            (Some(orig), Target::Node(c)) => crate::shadow::retarget(&page(vm).doc, orig, Some(c)) == c,
            _ => false,
        }
    };
    // 捕捉（対象では AT_TARGET の捕捉用）
    for i in (0..n).rev() {
        set_phase(vm, st, if at_target(vm, i) { 2 } else { 1 });
        invoke(vm, ev, st, path, i, true, &ctx);
    }
    // 対象と泡立ち
    let bubbles = ev_flags(vm, st) & F_BUBBLES != 0;
    for i in 0..n {
        if at_target(vm, i) {
            set_phase(vm, st, 2);
        } else if bubbles {
            set_phase(vm, st, 3);
        } else {
            continue;
        }
        invoke(vm, ev, st, path, i, false, &ctx);
    }
    page(vm).events.depth -= 1;
    let f = ev_flags(vm, st) & !(F_DISPATCH | F_STOP | F_STOP_IMM | F_PASSIVE | PHASE_MASK);
    set_ev_flags(vm, st, f);
    st_set(vm, st, S_CURRENT, Value::NULL);
    if shadowed {
        // shadow の中の対象は、ディスパッチのあとは見せない
        st_set(vm, st, S_TARGET, Value::NULL);
    }
    st_set(vm, st, S_PATH, Value::UNDEFINED);
    vm.roots.truncate(vm.roots.len() - 2);
    let canceled = f & F_CANCELED != 0;
    if let Some(el) = act.filter(|&el| page(vm).doc.is_alive(el)) {
        if canceled {
            if let Some(t) = pre {
                crate::form::undo_click(vm, el, t);
            }
        } else {
            match crate::form::activate(vm, el, target, pre, f & F_TRUSTED != 0) {
                Ok(()) => crate::host::follow_link(vm, el, f & F_TRUSTED != 0),
                Err(e) => report_exception(vm, e),
            }
        }
    }
    Ok(!canceled)
}

struct Ctx {
    ty: Value,
    tyname: String,
    attr: Option<engine::Atom>,
    /// body の on* が window のものになるイベントか
    reflected: bool,
    /// リスナーのあとにマイクロタスクを回す
    checkpoint: bool,
    /// shadow の中の元の対象（retarget する）
    retarget: Option<NodeId>,
}

fn set_phase(vm: &mut Vm, st: Value, p: i32) {
    let f = ev_flags(vm, st);
    set_ev_flags(vm, st, (f & !PHASE_MASK) | (p << PHASE_SHIFT));
}

/// on<type> の属性名の Atom（文書のどこにも無ければ None）
fn attr_atom(vm: &mut Vm, tyname: &str) -> Option<engine::Atom> {
    let n = format!("on{}", tyname);
    page(vm).doc.atoms().get(&n)
}

fn body_node(vm: &Vm) -> Option<NodeId> {
    let doc = &page(vm).doc;
    let root = doc.root();
    for c in doc.children(root) {
        if doc.is_html(c, names::HTML) {
            for b in doc.children(c) {
                if doc.is_html(b, names::BODY) {
                    return Some(b);
                }
            }
        }
    }
    None
}

/// 内容属性を持ちうるノード（window なら body、body 自身は window のイベントでは None）
fn attr_source(vm: &Vm, t: Target, reflected: bool) -> Option<NodeId> {
    match t {
        Target::Window => if reflected { body_node(vm) } else { None },
        Target::Node(n) => {
            let doc = &page(vm).doc;
            if doc.kind(n) != NodeKind::Element {
                return None;
            }
            if reflected && doc.is_html(n, names::BODY) {
                return None;
            }
            Some(n)
        }
        Target::Obj(_) => None,
    }
}

fn find_handler(vm: &Vm, l: Value, ty: Value) -> Option<Value> {
    for i in 0..list_len(vm, l) {
        let e = list_at(vm, l, i);
        if ent_flags(vm, e) & L_HANDLER != 0 && vm.array_get(e, 1) == ty {
            return Some(e);
        }
    }
    None
}

/// 内容属性の本文を関数にする（失敗は null）
fn compile_attr_handler(vm: &mut Vm, tyname: &str, body: &str, window_like: bool) -> Value {
    if !crate::security::context(vm).scripting() || !crate::security::inline_handler(vm, body) {
        return Value::NULL;
    }
    let params = if tyname == "error" && window_like { "event, source, lineno, colno, error" } else { "event" };
    let text = format!("(function on{}({}) {{\n{}\n}})", tyname, params, body);
    let name = format!("on{} attribute", tyname);
    match vm.compile(&text, &name) {
        Ok(code) => {
            vm.roots.push(code);
            let r = vm.run_script(code);
            vm.roots.pop();
            match r {
                Ok(f) if vm.is_callable(f) => f,
                Ok(_) => Value::NULL,
                Err(e) => {
                    report_exception(vm, e);
                    Value::NULL
                }
            }
        }
        Err(msg) => {
            let url = page(vm).url.clone();
            report_error_text(vm, &msg, &url);
            Value::NULL
        }
    }
}

/// 内容属性とハンドラのリスナーをそろえる。obj は属性を持つ側の対象（window ならそのオブジェクト）
fn sync_attr_handler(vm: &mut Vm, obj: Value, src: Option<NodeId>, ty: Value, tyname: &str, atom: Option<engine::Atom>, window_like: bool) {
    let text: Option<String> = match (src, atom) {
        (Some(n), Some(a)) => page(vm).doc.attr(n, a).map(String::from),
        _ => None,
    };
    let existing = list_get(vm, obj).and_then(|l| find_handler(vm, l, ty));
    match (existing, text) {
        (None, None) => {}
        (None, Some(text)) => {
            let l = list_ensure(vm, obj);
            let e = new_entry(vm, Value::NULL, ty, L_HANDLER | L_ATTR, Value::UNDEFINED);
            vm.roots.push(e);
            vm.array_push(l, e);
            attr_compile_into(vm, e, tyname, &text, window_like);
            vm.roots.pop();
        }
        (Some(e), text) => {
            if ent_flags(vm, e) & L_ATTR == 0 {
                return;
            }
            match text {
                None => {
                    // 属性が消えた
                    vm.array_set(e, 0, Value::NULL);
                    vm.array_set(e, 3, Value::UNDEFINED);
                    let f = ent_flags(vm, e);
                    set_ent_flags(vm, e, f & !L_ATTR);
                }
                Some(text) => {
                    let old = vm.array_get(e, 3);
                    let same = old != Value::UNDEFINED && vm.to_rust(old) == text;
                    if !same {
                        vm.roots.push(e);
                        attr_compile_into(vm, e, tyname, &text, window_like);
                        vm.roots.pop();
                    }
                }
            }
        }
    }
}

fn attr_compile_into(vm: &mut Vm, e: Value, tyname: &str, text: &str, window_like: bool) {
    let s = vm.new_str(text);
    vm.array_set(e, 3, s);
    let f = compile_attr_handler(vm, tyname, text, window_like);
    vm.array_set(e, 0, f);
}

/// この対象・この段階で呼ぶリスナーを vm.roots に積んで、数を返す
fn collect(vm: &mut Vm, t: Target, ctx: &Ctx, capturing: bool) -> u32 {
    let mut obj = match t {
        Target::Window => Some(vm.global),
        Target::Obj(v) => Some(v),
        Target::Node(n) => page(vm).wrappers.get(n.index()).copied().filter(|w| w.0 != 0),
    };
    if !capturing {
        // 内容属性
        let src = attr_source(vm, t, ctx.reflected);
        let has_attr = match (src, ctx.attr) {
            (Some(n), Some(a)) => page(vm).doc.attr(n, a).is_some(),
            _ => false,
        };
        if has_attr && obj.is_none() {
            obj = Some(target_value(vm, t));
        }
        if let Some(o) = obj {
            if has_attr || list_get(vm, o).is_some() {
                let window_like = matches!(t, Target::Window);
                sync_attr_handler(vm, o, src, ctx.ty, &ctx.tyname, ctx.attr, window_like);
            }
        }
    }
    let Some(o) = obj else { return 0 };
    let Some(l) = list_get(vm, o) else { return 0 };
    let mut n = 0;
    for i in 0..list_len(vm, l) {
        let e = list_at(vm, l, i);
        let f = ent_flags(vm, e);
        if vm.array_get(e, 1) != ctx.ty || f & L_REMOVED != 0 {
            continue;
        }
        if (f & L_CAPTURE != 0) != capturing {
            continue;
        }
        if f & L_HANDLER != 0 && !vm.is_callable(vm.array_get(e, 0)) {
            continue;
        }
        vm.roots.push(e);
        n += 1;
    }
    n
}

fn invoke(vm: &mut Vm, ev: Value, st: Value, path: Value, i: u32, capturing: bool, ctx: &Ctx) {
    if ev_flags(vm, st) & F_STOP != 0 {
        return;
    }
    let t = path_at(vm, path, i);
    let base = vm.roots.len();
    let n = collect(vm, t, ctx, capturing);
    if n == 0 {
        vm.roots.truncate(base);
        return;
    }
    let cur = target_value(vm, t);
    vm.roots.push(cur);
    st_set(vm, st, S_CURRENT, cur);
    if let Some(orig) = ctx.retarget {
        let at = if let Target::Node(c) = t { Some(c) } else { None };
        let r = crate::shadow::retarget(&page(vm).doc, orig, at);
        let w = wrap(vm, r);
        st_set(vm, st, S_TARGET, w);
    }
    let window_like = matches!(t, Target::Window);
    for k in 0..n as usize {
        let e = vm.roots[base + k];
        let f = ent_flags(vm, e);
        if f & L_REMOVED != 0 {
            continue;
        }
        if f & L_ONCE != 0 {
            remove_entry(vm, cur, e);
        }
        let mut ef = ev_flags(vm, st);
        if f & L_PASSIVE != 0 {
            ef |= F_PASSIVE;
            set_ev_flags(vm, st, ef);
        }
        let cb = vm.array_get(e, 0);
        let r = call_listener(vm, ev, st, cb, cur, f & L_HANDLER != 0, window_like && ctx.tyname == "error");
        let ef = ev_flags(vm, st) & !F_PASSIVE;
        set_ev_flags(vm, st, ef);
        if let Err(err) = r {
            report_exception(vm, err);
        }
        if ctx.checkpoint {
            checkpoint(vm);
        }
        if ev_flags(vm, st) & F_STOP_IMM != 0 {
            break;
        }
        // リスナーの中で path が消されない（DISPATCH 中）ことを前提にしている
    }
    vm.roots.truncate(base);
}

fn call_listener(vm: &mut Vm, ev: Value, st: Value, cb: Value, cur: Value, handler: bool, window_error: bool) -> R<()> {
    if vm.is_callable(cb) {
        if handler {
            let iface = ((ev_flags(vm, st) >> IFACE_SHIFT) & 0xff) as usize;
            if window_error && iface == ERROR {
                // window.onerror(message, source, lineno, colno, error)
                let a: Vec<Value> = ["message", "filename", "lineno", "colno", "error"].iter().map(|n| st_get(vm, st, slot_of(ERROR, n))).collect();
                vm.roots.extend_from_slice(&a);
                let r = vm.call(cb, cur, &a);
                let len = vm.roots.len();
                vm.roots.truncate(len - 5);
                let r = r?;
                if r == Value::TRUE {
                    prevent_default(vm, st);
                }
                return Ok(());
            }
            let r = vm.call(cb, cur, &[ev])?;
            if r == Value::FALSE {
                prevent_default(vm, st);
            }
            return Ok(());
        }
        vm.call(cb, cur, &[ev])?;
        return Ok(());
    }
    // handleEvent を持つオブジェクト
    let he = get_str(vm, cb, "handleEvent")?;
    if !vm.is_callable(he) {
        return Err(vm.type_error("handleEvent is not a function"));
    }
    vm.call(he, cb, &[ev])?;
    Ok(())
}

// ---- on* ハンドラの IDL 属性 ----

/// このオブジェクトの on<ty> の対象（body の window 系は window）と、属性の持ち主
fn handler_target(vm: &mut Vm, this: Value, tyname: &str) -> R<(Value, Target)> {
    let t = this_target(vm, this)?;
    let tg = classify(vm, t);
    if BODY_REFLECTED.contains(&tyname) {
        if let Target::Node(n) = tg {
            if page(vm).doc.is_html(n, names::BODY) {
                return Ok((vm.intr.global_this, Target::Window));
            }
        }
    }
    Ok((t, tg))
}

fn handler_get(vm: &mut Vm, this: Value, _: &[Value]) -> R<Value> {
    let ty = data(vm);
    let tyname = vm.to_rust(ty);
    let (obj, tg) = handler_target(vm, this, &tyname)?;
    let reflected = BODY_REFLECTED.contains(&tyname.as_str());
    let src = attr_source(vm, tg, reflected);
    let atom = attr_atom(vm, &tyname);
    sync_attr_handler(vm, obj, src, ty, &tyname, atom, matches!(tg, Target::Window));
    if let Some(l) = list_get(vm, obj) {
        if let Some(e) = find_handler(vm, l, ty) {
            let cb = vm.array_get(e, 0);
            if vm.is_callable(cb) {
                return Ok(cb);
            }
        }
    }
    Ok(Value::NULL)
}

fn handler_set(vm: &mut Vm, this: Value, args: &[Value]) -> R<Value> {
    let ty = data(vm);
    let tyname = vm.to_rust(ty);
    let (obj, tg) = handler_target(vm, this, &tyname)?;
    let v = arg(args, 0);
    let cb = if vm.is_callable(v) { v } else { Value::NULL };
    if cb != Value::NULL {
        note_wheel(vm, obj, ty);
    }
    let reflected = BODY_REFLECTED.contains(&tyname.as_str());
    let src = attr_source(vm, tg, reflected);
    let atom = attr_atom(vm, &tyname);
    sync_attr_handler(vm, obj, src, ty, &tyname, atom, matches!(tg, Target::Window));
    let l = if cb == Value::NULL { list_get(vm, obj) } else { Some(list_ensure(vm, obj)) };
    let Some(l) = l else { return Ok(Value::UNDEFINED) };
    match find_handler(vm, l, ty) {
        Some(e) => {
            vm.array_set(e, 0, cb);
            vm.array_set(e, 3, Value::UNDEFINED);
            let f = ent_flags(vm, e);
            set_ent_flags(vm, e, f & !L_ATTR);
        }
        None => {
            if cb != Value::NULL {
                let e = new_entry(vm, cb, ty, L_HANDLER, Value::UNDEFINED);
                vm.roots.push(e);
                vm.array_push(l, e);
                vm.roots.pop();
            }
        }
    }
    Ok(Value::UNDEFINED)
}

// ---- 例外の報告 ----

/// "Error: msg\n    at f (name:line:col)" の最初の位置
fn stack_position(vm: &mut Vm, e: Value) -> (String, u32, u32) {
    if !vm.heap_is_object(e) {
        return (String::new(), 0, 0);
    }
    let Ok(s) = get_str(vm, e, "stack") else { return (String::new(), 0, 0) };
    if !vm.is_string(s) {
        return (String::new(), 0, 0);
    }
    let s = vm.to_rust(s);
    for line in s.lines().skip(1) {
        let Some(open) = line.rfind('(') else { continue };
        let Some(close) = line.rfind(')') else { continue };
        let inner = &line[open + 1..close];
        let mut it = inner.rsplitn(3, ':');
        let (Some(c), Some(l), Some(name)) = (it.next(), it.next(), it.next()) else { continue };
        if let (Ok(c), Ok(l)) = (c.parse::<u32>(), l.parse::<u32>()) {
            return (String::from(name), l, c);
        }
    }
    (String::new(), 0, 0)
}

/// 捕まえられなかった例外を報告する: window の error イベント → 取り消されなければコンソール
pub fn report_exception(vm: &mut Vm, e: Value) {
    if Vm::is_abort(e) {
        return;
    }
    page(vm).events.reported = page(vm).events.reported.wrapping_add(1);
    if page(vm).events.reporting {
        report_to_console(vm, e);
        return;
    }
    vm.roots.push(e);
    let text = vm.error_text(e);
    let (mut file, mut line, mut col) = stack_position(vm, e);
    if line == 0 && !vm.frames.is_empty() {
        // 例外自身に位置がなければ、今実行中のスクリプトの位置
        let probe = vm.type_error("");
        (file, line, col) = stack_position(vm, probe);
    }
    let canceled = if crate::script::is_muted(vm, &file) {
        fire_error_event(vm, "Script error.", "", 0, 0, Value::NULL)
    } else {
        fire_error_event(vm, &format!("Uncaught {}", text), &file, line, col, e)
    };
    vm.roots.pop();
    if !canceled {
        report_to_console(vm, e);
    }
}

/// window.reportError(e)
fn report_error_native(vm: &mut Vm, _this: Value, args: &[Value]) -> R<Value> {
    if args.is_empty() {
        return Err(vm.type_error("Failed to execute 'reportError' on 'Window': 1 argument required, but only 0 present."));
    }
    report_exception(vm, args[0]);
    Ok(Value::UNDEFINED)
}

/// Host::uncaught に直接（error_hook を通さない）
fn report_to_console(vm: &mut Vm, e: Value) {
    let hook = vm.error_hook.take();
    vm.report_uncaught(e);
    vm.error_hook = hook;
}

/// JS の中で受け手がなかった例外（ジョブの中など）も error イベントにする
pub(crate) fn error_hook(vm: &mut Vm, e: Value) -> bool {
    report_exception(vm, e);
    true
}

/// マイクロタスクを回し、処理されなかった reject を unhandledrejection にする。
/// スクリプトの途中（DOM の操作が別のスクリプトを動かしたときなど）では、終わるまで回さない
pub fn checkpoint(vm: &mut Vm) {
    if !vm.frames.is_empty() {
        return;
    }
    if vm.page_realms().count() < 2 {
        let own = [vm.current_realm()];
        return settle(vm, &own);
    }
    let realms: Vec<u32> = vm.page_realms().filter(|&r| !vm.with_realm(r, |vm| vm.user.is_null())).collect();
    vm.with_pinned(&realms, |vm| settle(vm, &realms));
}

/// マイクロタスクの列は 1 つを、出どころが同じ iframe の文書（realms）と使う
fn settle(vm: &mut Vm, realms: &[u32]) {
    loop {
        run_jobs_and_imports(vm, realms);
        // 途中で打ち切られたら、残りは次の checkpoint で回す
        if vm.aborted() {
            return;
        }
        let mut told = false;
        for &r in realms {
            told |= vm.with_realm(r, report_rejections);
        }
        if !told {
            break;
        }
    }
    for &r in realms {
        vm.with_realm(r, run_checkpoint_hook);
    }
}

/// 回し終えたあとの後始末（呼ぶ側が仕掛けたときだけ）
fn run_checkpoint_hook(vm: &mut Vm) {
    for _ in 0..4 {
        let st = &mut page(vm).events;
        if !st.cp_armed {
            break;
        }
        st.cp_armed = false;
        let f = st.cp_hook;
        if vm.is_callable(f)
            && let Err(e) = vm.call(f, vm.intr.global_this, &[])
        {
            report_exception(vm, e);
        }
    }
}

/// 処理されなかった reject を知らせる。なければ false
fn report_rejections(vm: &mut Vm) -> bool {
    let list = vm.take_rejections();
    let any = !list.is_empty();
    let base = vm.roots.len();
    vm.roots.extend(list.iter().flat_map(|&(p, r, _)| [p, r]));
    for (p, r, handled) in list {
        if handled {
            fire_rejection_handled(vm, p, r);
        } else if fire_unhandled_rejection(vm, p, r) {
            let text = vm.error_text(r);
            page(vm).embedder.console(2, &format!("Uncaught (in promise) {}", text));
        }
    }
    vm.roots.truncate(base);
    any
}

/// マイクロタスクを回し、import() の要求が出なくなるまで繰り返す
fn run_jobs_and_imports(vm: &mut Vm, realms: &[u32]) {
    loop {
        vm.run_jobs();
        let mut any = false;
        for &r in realms {
            any |= vm.with_realm(r, crate::script::take_imports);
        }
        if !any {
            return;
        }
    }
}

/// 文字列になった例外（スクリプトの構文エラーなど）を報告する
pub fn report_error_text(vm: &mut Vm, text: &str, filename: &str) {
    let err = vm.error_from_text(text);
    report_error_value(vm, text, filename, err);
}

/// 文字列と、それから作った例外のオブジェクト（同じ失敗なら同じオブジェクトを渡す）
pub fn report_error_value(vm: &mut Vm, text: &str, filename: &str, err: Value) {
    if page(vm).events.reporting {
        page(vm).embedder.console(2, &format!("Uncaught {}", text));
        return;
    }
    vm.roots.push(err);
    let canceled = if crate::script::is_muted(vm, filename) {
        fire_error_event(vm, "Script error.", "", 0, 0, Value::NULL)
    } else {
        fire_error_event(vm, &format!("Uncaught {}", text), filename, 0, 0, err)
    };
    vm.roots.pop();
    if !canceled {
        page(vm).embedder.console(2, &format!("Uncaught {}", text));
    }
}

fn fire_error_event(vm: &mut Vm, message: &str, filename: &str, line: u32, col: u32, error: Value) -> bool {
    let ev = new_event_i(vm, ERROR, "error", false, true);
    vm.roots.push(ev);
    set_member_str(vm, ev, "message", message);
    set_member_str(vm, ev, "filename", filename);
    set_member_num(vm, ev, "lineno", line as f64);
    set_member_num(vm, ev, "colno", col as f64);
    set_member(vm, ev, "error", error);
    page(vm).events.reporting = true;
    // 報告のあいだはリスナーごとにマイクロタスクを回さない（回すのは報告したあとの呼び出し側）
    let top = vm.frames.is_empty();
    let ok = dispatch(vm, ev, Target::Window, false, false).unwrap_or(true);
    page(vm).events.reporting = false;
    if top {
        checkpoint(vm);
    }
    vm.roots.pop();
    !ok
}

/// window の error イベントを出す。true なら preventDefault された（処理済み）
pub fn fire_error(vm: &mut Vm, message: &str, filename: &str, lineno: u32, colno: u32, error: Value) -> bool {
    vm.note_stack();
    fire_error_event(vm, message, filename, lineno, colno, error)
}

// ---- ブラウザから出すイベント ----

/// 作ってあるイベントを出す（trusted にしたいときは new_event で作る）。true ならキャンセルされなかった
pub fn fire_event(vm: &mut Vm, target: Target, ev: Value) -> bool {
    vm.note_stack();
    vm.roots.push(ev);
    let r = dispatch(vm, ev, target, true, false);
    vm.roots.pop();
    r.unwrap_or(true)
}

/// JS の中（ネイティブ関数）から同期で出す。マイクロタスクは回さない
pub fn dispatch_nested(vm: &mut Vm, target: Target, ev: Value) -> R<bool> {
    dispatch(vm, ev, target, false, false)
}

/// 種類だけ指定して Event を出す。true ならキャンセルされなかった
pub fn fire(vm: &mut Vm, target: Target, event_type: &str, bubbles: bool, cancelable: bool) -> bool {
    vm.note_stack();
    let ev = new_event_i(vm, EVENT, event_type, bubbles, cancelable);
    fire_event(vm, target, ev)
}

/// CustomEvent を出す
pub fn fire_custom(vm: &mut Vm, target: Target, event_type: &str, detail: Value, bubbles: bool, cancelable: bool) -> bool {
    vm.note_stack();
    let ev = new_event_i(vm, CUSTOM, event_type, bubbles, cancelable);
    vm.roots.push(ev);
    set_member(vm, ev, "detail", detail);
    vm.roots.pop();
    fire_event(vm, target, ev)
}

#[derive(Clone, Copy, Default)]
pub struct MouseInit {
    pub client_x: f64,
    pub client_y: f64,
    pub screen_x: f64,
    pub screen_y: f64,
    /// 0 左、1 中、2 右
    pub button: i32,
    /// 押されているボタンのビット（1 左、2 右、4 中）
    pub buttons: i32,
    /// click なら回数
    pub detail: i32,
    pub ctrl: bool,
    pub shift: bool,
    pub alt: bool,
    pub meta: bool,
    pub movement_x: f64,
    pub movement_y: f64,
    /// relatedTarget（mouseover・mouseout など）
    pub related: Option<NodeId>,
}

/// (bubbles, cancelable)
fn mouse_flags(ty: &str) -> (bool, bool) {
    match ty {
        "mouseenter" | "mouseleave" | "pointerenter" | "pointerleave" => (false, false),
        "pointercancel" | "gotpointercapture" | "lostpointercapture" => (true, false),
        "mouseover" | "mouseout" | "pointerover" | "pointerout" | "pointerrawupdate" => (true, true),
        _ => (true, true),
    }
}

fn fill_mouse(vm: &mut Vm, ev: Value, init: &MouseInit) {
    set_member_num(vm, ev, "clientX", init.client_x);
    set_member_num(vm, ev, "clientY", init.client_y);
    set_member_num(vm, ev, "screenX", init.screen_x);
    set_member_num(vm, ev, "screenY", init.screen_y);
    set_member_num(vm, ev, "button", init.button as f64);
    set_member_num(vm, ev, "buttons", init.buttons as f64);
    set_member_num(vm, ev, "detail", init.detail as f64);
    set_member_num(vm, ev, "movementX", init.movement_x);
    set_member_num(vm, ev, "movementY", init.movement_y);
    set_member(vm, ev, "ctrlKey", Value::bool(init.ctrl));
    set_member(vm, ev, "shiftKey", Value::bool(init.shift));
    set_member(vm, ev, "altKey", Value::bool(init.alt));
    set_member(vm, ev, "metaKey", Value::bool(init.meta));
    if let Some(r) = init.related {
        let w = crate::binding::wrap(vm, r);
        set_member(vm, ev, "relatedTarget", w);
    }
}

/// click・mousedown・mousemove・pointerdown など。true ならキャンセルされなかった
pub fn fire_mouse(vm: &mut Vm, target: Target, event_type: &str, init: &MouseInit) -> bool {
    vm.note_stack();
    let (b, c) = mouse_flags(event_type);
    // click・auxclick・contextmenu も PointerEvent
    let pointer = event_type.contains("pointer") || matches!(event_type, "click" | "auxclick" | "contextmenu");
    let ev = new_event_i(vm, if pointer { POINTER } else { MOUSE }, event_type, b, c);
    vm.roots.push(ev);
    fill_mouse(vm, ev, init);
    if pointer {
        set_member_str(vm, ev, "pointerType", "mouse");
        set_member(vm, ev, "isPrimary", Value::TRUE);
        set_member_num(vm, ev, "pointerId", 1.0);
        set_member_num(vm, ev, "pressure", if init.buttons != 0 && event_type.contains("pointer") { 0.5 } else { 0.0 });
    }
    let r = fire_event(vm, target, ev);
    vm.roots.pop();
    r
}

/// wheel。mode: 0 ピクセル、1 行、2 ページ
pub fn fire_wheel(vm: &mut Vm, target: Target, delta_x: f64, delta_y: f64, mode: i32, init: &MouseInit) -> bool {
    vm.note_stack();
    let ev = new_event_i(vm, WHEEL, "wheel", true, true);
    vm.roots.push(ev);
    fill_mouse(vm, ev, init);
    set_member_num(vm, ev, "deltaX", delta_x);
    set_member_num(vm, ev, "deltaY", delta_y);
    set_member_num(vm, ev, "deltaMode", mode as f64);
    let r = fire_event(vm, target, ev);
    vm.roots.pop();
    r
}

#[derive(Clone, Copy, Default)]
pub struct KeyInit<'a> {
    pub key: &'a str,
    pub code: &'a str,
    pub key_code: i32,
    /// 0 標準、1 左、2 右、3 テンキー
    pub location: i32,
    pub repeat: bool,
    pub composing: bool,
    pub ctrl: bool,
    pub shift: bool,
    pub alt: bool,
    pub meta: bool,
}

/// keydown・keyup・keypress。true ならキャンセルされなかった
pub fn fire_key(vm: &mut Vm, target: Target, event_type: &str, init: &KeyInit) -> bool {
    vm.note_stack();
    let ev = new_event_i(vm, KEYBOARD, event_type, true, true);
    vm.roots.push(ev);
    set_member_str(vm, ev, "key", init.key);
    set_member_str(vm, ev, "code", init.code);
    set_member_num(vm, ev, "keyCode", init.key_code as f64);
    set_member_num(vm, ev, "which", init.key_code as f64);
    if event_type == "keypress" {
        let c = if init.key == "Enter" { 13.0 } else { init.key.chars().next().map(|c| c as u32 as f64).unwrap_or(0.0) };
        set_member_num(vm, ev, "charCode", c);
        set_member_num(vm, ev, "which", c);
    }
    set_member_num(vm, ev, "location", init.location as f64);
    set_member(vm, ev, "repeat", Value::bool(init.repeat));
    set_member(vm, ev, "isComposing", Value::bool(init.composing));
    set_member(vm, ev, "ctrlKey", Value::bool(init.ctrl));
    set_member(vm, ev, "shiftKey", Value::bool(init.shift));
    set_member(vm, ev, "altKey", Value::bool(init.alt));
    set_member(vm, ev, "metaKey", Value::bool(init.meta));
    let r = fire_event(vm, target, ev);
    vm.roots.pop();
    r
}

/// focus・blur（バブルしない）、focusin・focusout（バブルする）
pub fn fire_focus(vm: &mut Vm, target: Target, event_type: &str, related: Option<Target>) -> bool {
    vm.note_stack();
    let bubbles = event_type == "focusin" || event_type == "focusout";
    let ev = new_event_i(vm, FOCUS, event_type, bubbles, false);
    vm.roots.push(ev);
    if let Some(r) = related {
        let v = target_value(vm, r);
        set_member(vm, ev, "relatedTarget", v);
    }
    let r = fire_event(vm, target, ev);
    vm.roots.pop();
    r
}

/// input・beforeinput（cancelable）
pub fn fire_input(vm: &mut Vm, target: Target, event_type: &str, data: Option<&str>, input_type: &str) -> bool {
    vm.note_stack();
    let ev = new_event_i(vm, INPUT, event_type, true, event_type == "beforeinput");
    vm.roots.push(ev);
    if let Some(d) = data {
        set_member_str(vm, ev, "data", d);
    }
    set_member_str(vm, ev, "inputType", input_type);
    let r = fire_event(vm, target, ev);
    vm.roots.pop();
    r
}

/// 変換中の文字列の input / beforeinput（どちらもキャンセルできない）
pub(crate) fn fire_composing(vm: &mut Vm, target: Target, event_type: &str, data: &str) {
    vm.note_stack();
    let ev = new_event_i(vm, INPUT, event_type, true, false);
    vm.roots.push(ev);
    set_member_str(vm, ev, "data", data);
    set_member_str(vm, ev, "inputType", "insertCompositionText");
    set_member(vm, ev, "isComposing", Value::TRUE);
    fire_event(vm, target, ev);
    vm.roots.pop();
}

/// compositionstart / compositionupdate / compositionend と、前からある textInput
pub(crate) fn fire_text(vm: &mut Vm, target: Target, event_type: &str, data: &str) -> bool {
    vm.note_stack();
    let interface = if event_type == "textInput" { "TextEvent" } else { "CompositionEvent" };
    let ev = new_event(vm, interface, event_type, true, matches!(event_type, "textInput" | "compositionstart"));
    vm.roots.push(ev);
    let view = vm.intr.global_this;
    set_member(vm, ev, "view", view);
    set_member_str(vm, ev, "data", data);
    let ok = fire_event(vm, target, ev);
    vm.roots.pop();
    ok
}

/// message（postMessage・WebSocket など）
pub fn fire_message(vm: &mut Vm, target: Target, data: Value, origin: &str, source: Value) -> bool {
    vm.note_stack();
    let ev = new_event_i(vm, MESSAGE, "message", false, false);
    vm.roots.push(ev);
    set_member(vm, ev, "data", data);
    set_member_str(vm, ev, "origin", origin);
    if source != Value::UNDEFINED {
        set_member(vm, ev, "source", source);
    }
    let r = fire_event(vm, target, ev);
    vm.roots.pop();
    r
}

/// load・progress・loadstart・loadend など（XHR・fetch 用）
pub fn fire_progress(vm: &mut Vm, target: Target, event_type: &str, loaded: f64, total: f64, computable: bool) -> bool {
    vm.note_stack();
    let ev = new_event_i(vm, PROGRESS, event_type, false, false);
    vm.roots.push(ev);
    set_member_num(vm, ev, "loaded", loaded);
    set_member_num(vm, ev, "total", total);
    set_member(vm, ev, "lengthComputable", Value::bool(computable));
    let r = fire_event(vm, target, ev);
    vm.roots.pop();
    r
}

/// animationstart・transitionend など
pub fn fire_motion(vm: &mut Vm, target: Target, event_type: &str, transition: bool, name: &str, elapsed: f64, pseudo: &str) {
    let ev = new_event_i(vm, if transition { TRANSITION } else { ANIMATION }, event_type, true, event_type == "transitionend");
    vm.roots.push(ev);
    set_member_str(vm, ev, if transition { "propertyName" } else { "animationName" }, name);
    set_member_num(vm, ev, "elapsedTime", elapsed);
    set_member_str(vm, ev, "pseudoElement", pseudo);
    fire_event(vm, target, ev);
    vm.roots.pop();
}

/// unhandledrejection を window に出す。true ならキャンセルされなかった（コンソールに出す）
pub fn fire_unhandled_rejection(vm: &mut Vm, promise: Value, reason: Value) -> bool {
    vm.note_stack();
    let ev = new_event_i(vm, REJECTION, "unhandledrejection", false, true);
    vm.roots.push(ev);
    set_member(vm, ev, "promise", promise);
    set_member(vm, ev, "reason", reason);
    let r = fire_event(vm, Target::Window, ev);
    vm.roots.pop();
    r
}

/// rejectionhandled を window に出す
pub fn fire_rejection_handled(vm: &mut Vm, promise: Value, reason: Value) {
    vm.note_stack();
    let ev = new_event_i(vm, REJECTION, "rejectionhandled", false, false);
    vm.roots.push(ev);
    set_member(vm, ev, "promise", promise);
    set_member(vm, ev, "reason", reason);
    fire_event(vm, Target::Window, ev);
    vm.roots.pop();
}

/// その種類のリスナー（on* と内容属性も）が対象にあるか。バブルする先は見ない
pub fn has_listener(vm: &mut Vm, target: Target, event_type: &str) -> bool {
    let ty = vm.intern_str(event_type);
    let ctx = Ctx {
        ty,
        attr: attr_atom(vm, event_type),
        reflected: BODY_REFLECTED.contains(&event_type),
        tyname: String::from(event_type),
        checkpoint: false,
        retarget: None,
    };
    let base = vm.roots.len();
    let n = collect(vm, target, &ctx, true) + collect(vm, target, &ctx, false);
    vm.roots.truncate(base);
    n > 0
}

// ---- ページの読み込みの段階 ----

/// document.readyState が "loading" か
pub fn ready_state(vm: &Vm) -> u8 {
    page(vm).events.ready_state
}

fn set_ready_state(vm: &mut Vm, s: u8) {
    page(vm).events.ready_state = s;
    let root = page(vm).doc.root();
    fire(vm, Target::Node(root), "readystatechange", false, false);
}

/// 文書の解析が終わったとき（defer のスクリプトの前）: interactive → readystatechange
pub fn enter_interactive(vm: &mut Vm) {
    if page(vm).events.ready_state < 1 {
        page(vm).events.ready_state = 1;
        crate::geometry::indicate(vm);
        crate::geometry::update_target(vm);
        set_ready_state(vm, 1);
    }
}

/// 文書の解析とスクリプトが終わったとき: （まだなら interactive →）DOMContentLoaded
pub fn fire_dom_content_loaded(vm: &mut Vm) {
    if page(vm).events.dcl_fired {
        return;
    }
    page(vm).events.dcl_fired = true;
    enter_interactive(vm);
    let root = page(vm).doc.root();
    fire(vm, Target::Node(root), "DOMContentLoaded", true, false);
}

/// 全部読み終えたとき: complete → readystatechange → window の load
pub fn fire_load(vm: &mut Vm) {
    fire_dom_content_loaded(vm);
    if page(vm).events.ready_state >= 2 {
        return;
    }
    set_ready_state(vm, 2);
    vm.note_stack();
    let ev = new_event_i(vm, EVENT, "load", false, false);
    vm.roots.push(ev);
    let _ = dispatch(vm, ev, Target::Window, true, true);
    vm.roots.pop();
    page(vm).events.loaded = true;
    crate::refresh::loaded(vm);
}

/// load イベントを出し終えたか
pub(crate) fn loaded(vm: &Vm) -> bool {
    page(vm).events.loaded
}
