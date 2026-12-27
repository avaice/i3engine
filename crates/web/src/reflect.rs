//! 属性を映すプロパティ（表で定義する）と、要素ごとの手書きのプロパティ・メソッド
//! （URL の分解、innerText、focus / blur / click、document.activeElement など）
//!
//! 表（REFLECT）の 1 行が getter と setter の 1 組になる。番号は host_closure の data に入れる。
//! フォームの部品の値は form.rs。

use alloc::string::String;
use alloc::vec::Vec;

use engine::{Atom, Namespace, NodeId, NodeKind, names};
use i3engine_js::builtins::{accessor, arg, host_closure, data, method};
use i3engine_js::shape::{ACCESSOR, CONFIGURABLE, ENUMERABLE};
use i3engine_js::vm::NativeFn;
use i3engine_js::{R, Value, Vm};

use crate::binding::{iface, js_str, proto, str_arg, this_element, this_node, wrap, wrap_opt};
use crate::events::{self, Target};
use crate::page;
use crate::url::Url;

/// 要素まわりの状態
#[derive(Default)]
pub struct State {
    pub(crate) css: crate::style::Buf,
    /// focus() されている要素
    pub(crate) focus: Option<NodeId>,
    /// 入力欄の選択範囲 (ノードの番号, 始まり, 終わり, 向き 0 none 1 forward 2 backward)
    pub(crate) selections: Vec<(u32, u32, u32, u8)>,
    /// 利用者が値を変えて、まだ change を出していない入力欄
    pub(crate) typed: Option<NodeId>,
    /// indeterminate なチェックボックス
    pub(crate) indeterminate: Vec<u32>,
    /// 複数選択の select の option の選択（ノードの番号, 選ばれているか）
    pub(crate) picked: Vec<(u32, bool)>,
    /// click() の最中の要素（入れ子の click を止める）
    pub(crate) clicking: Vec<u32>,
    /// submit イベントを配送中のフォーム（firing submission events）
    pub(crate) submitting: Vec<NodeId>,
    /// REFLECT の属性のアトム
    atoms: Vec<Atom>,
    /// 上の match に無い HTML 要素の (タグのアトム, インターフェース)。アトム順
    pub(crate) tag_ifaces: Vec<(u32, u16)>,
    /// JS に渡す文字列の作業場所
    scratch: String,
    /// 属性の名前を組み立てる作業場所
    pub(crate) name: String,
    /// DOMRect・DOMRectList を作る JS の関数（domext が入れる。persistent で生かしてある）
    pub(crate) make_rect: Value,
    pub(crate) make_rect_list: Value,
    /// output のリセット手順（JS の関数。ext.js が返す）
    pub(crate) output_reset: Value,
    /// フォーム送信の前段（検証と submit イベント。JS の関数。forms.js が返す）
    pub(crate) submit_form: Value,
    /// input の写しの引き継ぎ（JS の関数。forms.js が返す）
    pub(crate) clone_steps: Value,
    /// prelude のあとに入れる JS の関数（forms.js が返す）
    pub(crate) late_install: Value,
    /// チェックボックス・ラジオでなくなった input の checkedness を戻す JS
    pub(crate) restore_checked: Value,
    /// CSS module script の CSSStyleSheet を作る JS の関数（cssom.js が返す）
    pub(crate) css_module: Value,
    /// 文書の選択を読む・書く JS の関数（ext.js が返す）
    pub(crate) sel_get: Value,
    pub(crate) sel_set: Value,
    /// contenteditable を編集する JS の関数（edit.js が返す。host::editing の番号で引く）
    pub(crate) edits: [Value; 10],
    /// 変換中の文字列（日本語入力など）のある入力欄
    pub(crate) composing: Option<NodeId>,
    /// 文書の選択が変わるたびに増える
    pub(crate) sel_version: u32,
    /// 基準 URL の覚え (DOM の版, 文書の URL, 基準)
    base: Option<(u32, String, Option<Url>)>,
}

impl State {
    /// 解放された要素を忘れる（番号が次の要素に使われる前に呼ぶ）
    pub(crate) fn forget_dead(&mut self, doc: &engine::Document) {
        for n in [&mut self.focus, &mut self.typed, &mut self.composing] {
            *n = n.filter(|&n| doc.is_alive(n));
        }
        let alive = |n: u32| doc.is_alive(NodeId::from_index(n as usize));
        self.selections.retain(|s| alive(s.0));
        self.indeterminate.retain(|&n| alive(n));
        self.picked.retain(|p| alive(p.0));
    }
}

// ---- 表 ----

#[derive(Clone, Copy)]
pub(crate) enum Ty {
    Str,
    /// 属性がなければ null。null を入れると属性を消す（aria-*）
    NullStr,
    Bool,
    /// 文書の基準 URL で解決した URL
    Url,
    /// 0 以上の整数（負の値を入れると IndexSizeError）
    NonNeg(i32),
    /// 符号なしの整数（既定値、0 を許さないか）
    ULong(u32, bool),
    /// 列挙（受け付ける値, 属性がないとき, 読めないとき）
    Enum(&'static [&'static str], &'static str, &'static str),
    /// 属性がなければ null の列挙（受け付ける値, 読めないとき）
    NullEnum(&'static [&'static str], &'static str),
    /// 符号つきの整数（既定値）
    Long(i32),
    /// 1 以上の整数（既定値。0 や不正な値は既定値に直して設定する）
    ULongFb(u32),
    /// [min, max] に丸める符号なしの整数（既定値, min, max）
    Clamp(u32, u32, u32),
    /// 0 より大きい浮動小数点数（既定値。0 以下の設定は無視する）
    PosDouble(f64),
    /// 文字列。null を "" として設定する（LegacyNullToEmptyString）
    StrLN,
    /// nonce（内部スロット。属性は変えない）
    Nonce,
}

pub(crate) struct Row {
    pub(crate) iface: usize,
    pub(crate) prop: &'static str,
    pub(crate) attr: &'static str,
    pub(crate) ty: Ty,
}

pub(crate) const fn r(iface: usize, prop: &'static str, attr: &'static str, ty: Ty) -> Row {
    Row { iface, prop, attr, ty }
}

const CORS: Ty = Ty::NullEnum(&["anonymous", "use-credentials"], "anonymous");
const PRIORITY: Ty = Ty::Enum(&["high", "low", "auto"], "auto", "auto");
const LAZY: Ty = Ty::Enum(&["lazy", "eager"], "eager", "eager");
const INPUT_TYPES: &[&str] = &[
    "hidden", "text", "search", "tel", "url", "email", "password", "date", "month", "week", "time", "datetime-local", "number", "range",
    "color", "checkbox", "radio", "file", "submit", "image", "reset", "button",
];

use iface::*;
use Ty::*;

static REFLECT: &[Row] = &[
    // 全要素
    r(ELEMENT, "slot", "slot", Str),
    r(ELEMENT, "role", "role", NullStr),
    r(ELEMENT, "ariaActiveDescendant", "aria-activedescendant", NullStr),
    r(ELEMENT, "ariaAtomic", "aria-atomic", NullStr),
    r(ELEMENT, "ariaAutoComplete", "aria-autocomplete", NullStr),
    r(ELEMENT, "ariaBusy", "aria-busy", NullStr),
    r(ELEMENT, "ariaBrailleLabel", "aria-braillelabel", NullStr),
    r(ELEMENT, "ariaBrailleRoleDescription", "aria-brailleroledescription", NullStr),
    r(ELEMENT, "ariaChecked", "aria-checked", NullStr),
    r(ELEMENT, "ariaColCount", "aria-colcount", NullStr),
    r(ELEMENT, "ariaColIndex", "aria-colindex", NullStr),
    r(ELEMENT, "ariaColIndexText", "aria-colindextext", NullStr),
    r(ELEMENT, "ariaColSpan", "aria-colspan", NullStr),
    r(ELEMENT, "ariaCurrent", "aria-current", NullStr),
    r(ELEMENT, "ariaDescription", "aria-description", NullStr),
    r(ELEMENT, "ariaDisabled", "aria-disabled", NullStr),
    r(ELEMENT, "ariaExpanded", "aria-expanded", NullStr),
    r(ELEMENT, "ariaHasPopup", "aria-haspopup", NullStr),
    r(ELEMENT, "ariaHidden", "aria-hidden", NullStr),
    r(ELEMENT, "ariaInvalid", "aria-invalid", NullStr),
    r(ELEMENT, "ariaKeyShortcuts", "aria-keyshortcuts", NullStr),
    r(ELEMENT, "ariaLabel", "aria-label", NullStr),
    r(ELEMENT, "ariaLevel", "aria-level", NullStr),
    r(ELEMENT, "ariaLive", "aria-live", NullStr),
    r(ELEMENT, "ariaModal", "aria-modal", NullStr),
    r(ELEMENT, "ariaMultiLine", "aria-multiline", NullStr),
    r(ELEMENT, "ariaMultiSelectable", "aria-multiselectable", NullStr),
    r(ELEMENT, "ariaOrientation", "aria-orientation", NullStr),
    r(ELEMENT, "ariaPlaceholder", "aria-placeholder", NullStr),
    r(ELEMENT, "ariaPosInSet", "aria-posinset", NullStr),
    r(ELEMENT, "ariaPressed", "aria-pressed", NullStr),
    r(ELEMENT, "ariaReadOnly", "aria-readonly", NullStr),
    r(ELEMENT, "ariaRelevant", "aria-relevant", NullStr),
    r(ELEMENT, "ariaRequired", "aria-required", NullStr),
    r(ELEMENT, "ariaRoleDescription", "aria-roledescription", NullStr),
    r(ELEMENT, "ariaRowCount", "aria-rowcount", NullStr),
    r(ELEMENT, "ariaRowIndex", "aria-rowindex", NullStr),
    r(ELEMENT, "ariaRowIndexText", "aria-rowindextext", NullStr),
    r(ELEMENT, "ariaRowSpan", "aria-rowspan", NullStr),
    r(ELEMENT, "ariaSelected", "aria-selected", NullStr),
    r(ELEMENT, "ariaSetSize", "aria-setsize", NullStr),
    r(ELEMENT, "ariaSort", "aria-sort", NullStr),
    r(ELEMENT, "ariaValueMax", "aria-valuemax", NullStr),
    r(ELEMENT, "ariaValueMin", "aria-valuemin", NullStr),
    r(ELEMENT, "ariaValueNow", "aria-valuenow", NullStr),
    r(ELEMENT, "ariaValueText", "aria-valuetext", NullStr),
    // HTML の要素
    r(HTML_ELEMENT, "title", "title", Str),
    r(HTML_ELEMENT, "lang", "lang", Str),
    r(HTML_ELEMENT, "dir", "dir", Enum(&["ltr", "rtl", "auto"], "", "")),
    r(HTML_ELEMENT, "hidden", "hidden", Bool),
    r(HTML_ELEMENT, "inert", "inert", Bool),
    r(HTML_ELEMENT, "accessKey", "accesskey", Str),
    r(HTML_ELEMENT, "autocapitalize", "autocapitalize", Str),
    r(HTML_ELEMENT, "autofocus", "autofocus", Bool),
    r(HTML_ELEMENT, "nonce", "nonce", Nonce),
    r(HTML_ELEMENT, "inputMode", "inputmode", Enum(&["none", "text", "tel", "url", "email", "numeric", "decimal", "search"], "", "")),
    r(HTML_ELEMENT, "enterKeyHint", "enterkeyhint", Enum(&["enter", "done", "go", "next", "previous", "search", "send"], "", "")),
    r(HTML_ELEMENT, "popover", "popover", NullEnum(&["auto", "manual", "hint"], "manual")),
    // a / area
    // img
    r(HTML_IMAGE, "sizes", "sizes", Str),
    r(HTML_IMAGE, "loading", "loading", LAZY),
    r(HTML_MEDIA, "loading", "loading", LAZY),
    r(HTML_IMAGE, "fetchPriority", "fetchpriority", PRIORITY),
    // script
    r(HTML_SCRIPT, "referrerPolicy", "referrerpolicy", Enum(&["no-referrer", "no-referrer-when-downgrade", "same-origin", "origin", "strict-origin", "origin-when-cross-origin", "strict-origin-when-cross-origin", "unsafe-url"], "", "")),
    r(HTML_SCRIPT, "fetchPriority", "fetchpriority", PRIORITY),
    // link
    r(HTML_LINK, "imageSrcset", "imagesrcset", Str),
    r(HTML_LINK, "imageSizes", "imagesizes", Str),
    r(HTML_LINK, "fetchPriority", "fetchpriority", PRIORITY),
    r(HTML_LINK, "disabled", "disabled", Bool),
    // style / meta / base
    // iframe / canvas
    r(HTML_IFRAME, "allow", "allow", Str),
    r(HTML_IFRAME, "loading", "loading", LAZY),
    // video / audio
    r(HTML_MEDIA, "src", "src", Url),
    r(HTML_MEDIA, "crossOrigin", "crossorigin", CORS),
    r(HTML_MEDIA, "preload", "preload", Enum(&["none", "metadata", "auto"], "metadata", "auto")),
    r(HTML_MEDIA, "autoplay", "autoplay", Bool),
    r(HTML_MEDIA, "loop", "loop", Bool),
    r(HTML_MEDIA, "controls", "controls", Bool),
    r(HTML_MEDIA, "defaultMuted", "muted", Bool),
    // form
    r(HTML_FORM, "rel", "rel", Str),
    // input
    r(HTML_INPUT, "autocomplete", "autocomplete", Str),
    r(HTML_INPUT, "type", "type", Enum(INPUT_TYPES, "text", "text")),
    // button
    // textarea
    r(HTML_TEXTAREA, "autocomplete", "autocomplete", Str),
    // select / option / label
    r(HTML_SELECT, "autocomplete", "autocomplete", Str),
];

// ---- 共通の補助 ----

/// 文字列を JS に（作業場所に写してから。読んだ文字列は確保の途中で動くことがあるため）
pub(crate) fn ret_str(vm: &mut Vm, s: &str) -> Value {
    let p = page(vm);
    let mut sc = core::mem::take(&mut p.elems.scratch);
    sc.clear();
    sc.push_str(s);
    let v = vm.new_str(&sc);
    page(vm).elems.scratch = sc;
    v
}

/// 属性の値を JS の文字列に（なければ ""）
pub(crate) fn ret_attr(vm: &mut Vm, el: NodeId, a: Atom) -> Value {
    let s: &str = page(vm).doc.attr(el, a).unwrap_or("");
    ret_str(vm, s)
}

/// HTML の「整数の読み方」（前の空白、符号、数字。後ろのごみは無視）
pub(crate) fn parse_int(s: &str) -> Option<i64> {
    let s = s.trim_start_matches([' ', '\t', '\n', '\x0c', '\r']);
    let (neg, rest) = match s.as_bytes().first() {
        Some(b'-') => (true, &s[1..]),
        Some(b'+') => (false, &s[1..]),
        _ => (false, s),
    };
    let mut v: i64 = 0;
    let mut n = 0;
    for b in rest.bytes().take_while(|b| b.is_ascii_digit()) {
        v = (v * 10 + (b - b'0') as i64).min(1 << 40);
        n += 1;
    }
    if n == 0 {
        return None;
    }
    Some(if neg { -v } else { v })
}

fn row(i: usize) -> &'static Row {
    match REFLECT.get(i) {
        Some(r) => r,
        None => &crate::reflect_table::REFLECT2[i - REFLECT.len()],
    }
}

/// HTML の「浮動小数点数の読み方」
pub(crate) fn parse_float(s: &str) -> Option<f64> {
    let s = s.trim_start_matches([' ', '\t', '\n', '\x0c', '\r']);
    let b = s.as_bytes();
    let mut i = 0;
    if matches!(b.first(), Some(b'-' | b'+')) {
        i = 1;
    }
    let digits = |mut j: usize| {
        while b.get(j).is_some_and(u8::is_ascii_digit) {
            j += 1;
        }
        j
    };
    let int_end = digits(i);
    if int_end == i && !(b.get(i) == Some(&b'.') && b.get(i + 1).is_some_and(u8::is_ascii_digit)) {
        return None;
    }
    let mut end = int_end;
    if b.get(end) == Some(&b'.') && b.get(end + 1).is_some_and(u8::is_ascii_digit) {
        end = digits(end + 1);
    } else if b.get(end) == Some(&b'.') && matches!(b.get(end + 1), Some(b'e' | b'E')) {
        end += 1;
    }
    if matches!(b.get(end), Some(b'e' | b'E')) {
        let mut j = end + 1;
        if matches!(b.get(j), Some(b'-' | b'+')) {
            j += 1;
        }
        if b.get(j).is_some_and(u8::is_ascii_digit) {
            end = digits(j);
        }
    }
    let v: f64 = s[..end].trim_start_matches('+').parse().ok()?;
    v.is_finite().then_some(v)
}

fn atom_of(vm: &Vm, i: usize) -> Atom {
    page(vm).elems.atoms[i]
}

fn index_size(vm: &mut Vm, what: &str, v: f64) -> Value {
    crate::encoding::dom_error(vm, &alloc::format!("Failed to set the '{}' property: The value provided ({}) is negative.", what, v), "IndexSizeError")
}

fn reflect_get(vm: &mut Vm, this: Value, _: &[Value]) -> R<Value> {
    let el = this_element(vm, this)?;
    let i = data(vm).as_smi() as usize;
    let row = row(i);
    let a = atom_of(vm, i);
    match row.ty {
        Str | StrLN => Ok(ret_attr(vm, el, a)),
        Nonce => {
            let s = match page(vm).nonces.get(&el.index()) {
                Some(s) => s.clone(),
                None => String::from(page(vm).doc.attr(el, a).unwrap_or("")),
            };
            Ok(js_str(vm, &s))
        }
        Long(d) => {
            let v = page(vm).doc.attr(el, a).and_then(parse_int);
            Ok(vm.number(match v {
                Some(x) if x >= i32::MIN as i64 && x <= i32::MAX as i64 => x as i32,
                _ => d,
            } as f64))
        }
        ULongFb(d) => {
            let v = page(vm).doc.attr(el, a).and_then(parse_int);
            let v = match v {
                Some(x) if x >= 1 && x <= i32::MAX as i64 => x as u32,
                _ => d,
            };
            Ok(vm.number(v as f64))
        }
        Clamp(d, min, max) => {
            let v = match page(vm).doc.attr(el, a).and_then(parse_int) {
                Some(x) if x >= 0 => (x as u64).clamp(min as u64, max as u64) as u32,
                _ => d,
            };
            Ok(vm.number(v as f64))
        }
        PosDouble(d) => {
            let v = page(vm).doc.attr(el, a).and_then(parse_float).filter(|&x| x > 0.0).unwrap_or(d);
            Ok(vm.number(v))
        }
        NullStr => match page(vm).doc.attr(el, a) {
            Some(s) => Ok(ret_str(vm, s)),
            None => Ok(Value::NULL),
        },
        Bool => Ok(Value::bool(page(vm).doc.attr(el, a).is_some())),
        Url => {
            let Some(raw) = page(vm).doc.attr(el, a) else {
                // formaction は属性がなければ文書の URL
                let s = if row.attr == "formaction" { page(vm).url.clone() } else { String::new() };
                return Ok(js_str(vm, &s));
            };
            let raw = String::from(raw);
            let s = resolve_url(vm, &raw).unwrap_or(raw);
            Ok(js_str(vm, &s))
        }
        NonNeg(d) => {
            let v = page(vm).doc.attr(el, a).and_then(parse_int);
            let ok = v.is_some_and(|x| x >= 0);
            let v = match v {
                Some(x) if ok && x >= i32::MIN as i64 && x <= i32::MAX as i64 => x as i32,
                _ => d,
            };
            Ok(vm.number(v as f64))
        }
        ULong(d, nz) => {
            let v = page(vm).doc.attr(el, a).and_then(parse_int);
            let v = match v {
                Some(x) if x >= i64::from(nz) && x <= i32::MAX as i64 => x as u32,
                _ => d,
            };
            Ok(vm.number(v as f64))
        }
        Enum(list, missing, invalid) => {
            let s = match page(vm).doc.attr(el, a) {
                None => missing,
                Some(v) => list.iter().find(|k| k.eq_ignore_ascii_case(v)).copied().unwrap_or(invalid),
            };
            Ok(js_str(vm, s))
        }
        NullEnum(list, invalid) => match page(vm).doc.attr(el, a) {
            None => Ok(Value::NULL),
            Some(v) => {
                let s = list.iter().find(|k| k.eq_ignore_ascii_case(v)).copied().unwrap_or(invalid);
                Ok(js_str(vm, s))
            }
        },
    }
}

fn reflect_set(vm: &mut Vm, this: Value, args: &[Value]) -> R<Value> {
    let el = this_element(vm, this)?;
    let i = data(vm).as_smi() as usize;
    let row = row(i);
    let a = atom_of(vm, i);
    let v = arg(args, 0);
    match row.ty {
        StrLN if v == Value::NULL => crate::dom::set_attr(vm, el, a, ""),
        Nonce => {
            let s = vm.to_rust_string(v)?;
            page(vm).nonces.insert(el.index(), s);
        }
        Long(_) => {
            let n = vm.to_int32(v)?;
            crate::dom::set_attr(vm, el, a, &alloc::format!("{}", n));
        }
        ULongFb(d) | Clamp(d, _, _) => {
            let n = vm.to_uint32(v)?;
            let n = if matches!(row.ty, ULongFb(_)) && n == 0 || n > i32::MAX as u32 { d } else { n };
            crate::dom::set_attr(vm, el, a, &alloc::format!("{}", n));
        }
        PosDouble(_) => {
            let x = vm.to_number(v)?;
            if !x.is_finite() {
                return Err(vm.type_error(&alloc::format!("Failed to set the '{}' property: The provided double value is non-finite.", row.prop)));
            }
            if x <= 0.0 {
                return Ok(Value::UNDEFINED);
            }
            let n = vm.number(x);
            let s = vm.to_rust_string(n)?;
            crate::dom::set_attr(vm, el, a, &s);
        }
        Bool => {
            if vm.to_boolean(v) {
                crate::dom::set_attr(vm, el, a, "");
            } else {
                crate::dom::remove_attr(vm, el, a);
            }
        }
        NullStr | NullEnum(..) if v == Value::NULL || v == Value::UNDEFINED => crate::dom::remove_attr(vm, el, a),
        NonNeg(_) => {
            let n = vm.to_int32(v)?;
            if n < 0 {
                return Err(index_size(vm, row.prop, n as f64));
            }
            crate::dom::set_attr(vm, el, a, &alloc::format!("{}", n));
        }
        ULong(d, nz) => {
            let n = vm.to_uint32(v)?;
            if nz && n == 0 {
                return Err(crate::encoding::dom_error(vm, &alloc::format!("Failed to set the '{}' property: The value provided is 0, which is an invalid size.", row.prop), "IndexSizeError"));
            }
            let n = if n > i32::MAX as u32 { d } else { n };
            crate::dom::set_attr(vm, el, a, &alloc::format!("{}", n));
        }
        _ => {
            let s = vm.to_rust_string(v)?;
            crate::dom::set_attr(vm, el, a, &s);
        }
    }
    Ok(Value::UNDEFINED)
}

fn def_reflect(vm: &mut Vm, o: Value, name: &'static str, idx: usize) {
    def_data_accessor(vm, o, name, reflect_get, Some(reflect_set), Value::smi(idx as i32));
}

/// data つきの getter / setter（列挙できる。WebIDL の属性）
pub(crate) fn def_data_accessor(vm: &mut Vm, o: Value, name: &'static str, get: NativeFn, set: Option<NativeFn>, d: Value) {
    let key = vm.intern_str(name);
    vm.roots.push(key);
    let g = host_closure(vm, name, 0, get, d);
    vm.roots.push(g);
    let s = match set {
        Some(f) => host_closure(vm, name, 1, f, d),
        None => Value::UNDEFINED,
    };
    vm.roots.push(s);
    let acc = vm.new_accessor(g, s);
    vm.roots.truncate(vm.roots.len() - 3);
    vm.put(o, key, acc, ACCESSOR | CONFIGURABLE | ENUMERABLE);
}

// ---- URL ----

/// 文書の基準 URL（<base href> を反映）
pub(crate) fn with_base<T>(vm: &Vm, f: impl FnOnce(Option<&Url>) -> T) -> T {
    let p = page(vm);
    let fresh = matches!(&p.elems.base, Some((v, u, _)) if *v == p.dom_version && *u == p.url);
    if !fresh {
        let doc_url = Url::parse(&p.url, None);
        let doc = &p.doc;
        let root = doc.root();
        let href = doc.descendants(root).find(|&n| doc.is_html(n, names::BASE) && doc.attr(n, names::HREF).is_some()).and_then(|n| doc.attr(n, names::HREF));
        let base = match href {
            Some(h) => match Url::parse(h, doc_url.as_ref()) {
                // data: と javascript: は基準にしない
                Some(u) if u.scheme != "data" && u.scheme != "javascript" && p.security.csp.allows_base(&u) => Some(u),
                _ => doc_url,
            },
            None => doc_url,
        };
        p.elems.base = Some((p.dom_version, p.url.clone(), base));
    }
    f(p.elems.base.as_ref().and_then(|b| b.2.as_ref()))
}

/// 基準 URL で解決した URL（解決できなければ None）
pub(crate) fn resolve_url(vm: &Vm, s: &str) -> Option<String> {
    with_base(vm, |b| Url::parse(s, b).map(|u| u.href()))
}

fn base_uri(vm: &mut Vm, this: Value, _: &[Value]) -> R<Value> {
    this_node(vm, this)?;
    let s = with_base(vm, |b| b.map(|u| u.href())).unwrap_or_else(|| page(vm).url.clone());
    Ok(js_str(vm, &s))
}

/// a / area の href を解決した Url
fn link_url(vm: &Vm, el: NodeId) -> Option<Url> {
    let raw = page(vm).doc.attr(el, names::HREF)?;
    let raw = String::from(raw);
    with_base(vm, |b| Url::parse(&raw, b))
}

/// a.protocol など（which: 0 protocol 1 username 2 password 3 host 4 hostname 5 port 6 pathname 7 search 8 hash 9 origin）
fn url_part(vm: &mut Vm, this: Value, _: &[Value]) -> R<Value> {
    let el = this_element(vm, this)?;
    let which = data(vm).as_smi();
    let Some(u) = link_url(vm, el) else {
        // 解決できない（href がない、壊れている）
        let s = if which == 0 { ":" } else { "" };
        return Ok(js_str(vm, s));
    };
    let s = match which {
        0 => u.protocol(),
        1 => u.username.clone(),
        2 => u.password.clone(),
        3 => u.host_port(),
        4 => u.hostname(),
        5 => u.port.map(|p| alloc::format!("{}", p)).unwrap_or_default(),
        6 => u.pathname(),
        7 => u.search(),
        8 => u.hash(),
        _ => u.origin(),
    };
    Ok(js_str(vm, &s))
}

fn set_url_part(vm: &mut Vm, this: Value, args: &[Value]) -> R<Value> {
    let el = this_element(vm, this)?;
    let which = data(vm).as_smi();
    let v = str_arg(vm, args, 0)?;
    let Some(mut u) = link_url(vm, el) else { return Ok(Value::UNDEFINED) };
    match which {
        0 => u.set_protocol(&v),
        1 => u.set_username(&v),
        2 => u.set_password(&v),
        3 => u.set_host(&v),
        4 => u.set_hostname(&v),
        5 => u.set_port(&v),
        6 => u.set_pathname(&v),
        7 => u.set_search(&v),
        8 => u.set_hash(&v),
        _ => return Ok(Value::UNDEFINED),
    }
    crate::dom::set_attr(vm, el, names::HREF, &u.href());
    Ok(Value::UNDEFINED)
}

/// a.toString() は href
fn href_string(vm: &mut Vm, this: Value, _: &[Value]) -> R<Value> {
    let el = this_element(vm, this)?;
    let Some(raw) = page(vm).doc.attr(el, names::HREF) else { return Ok(js_str(vm, "")) };
    let raw = String::from(raw);
    let s = resolve_url(vm, &raw).unwrap_or(raw);
    Ok(js_str(vm, &s))
}

/// base.href は文書の URL で解決する
fn base_href(vm: &mut Vm, this: Value, _: &[Value]) -> R<Value> {
    let el = this_element(vm, this)?;
    let p = page(vm);
    let raw = String::from(p.doc.attr(el, names::HREF).unwrap_or(""));
    let doc_url = Url::parse(&p.url, None);
    let s = Url::parse(&raw, doc_url.as_ref()).map(|u| u.href()).unwrap_or(raw);
    Ok(js_str(vm, &s))
}

fn set_href_attr(vm: &mut Vm, this: Value, args: &[Value]) -> R<Value> {
    let el = this_element(vm, this)?;
    let s = str_arg(vm, args, 0)?;
    crate::dom::set_attr(vm, el, names::HREF, &s);
    Ok(Value::UNDEFINED)
}

// ---- テキスト ----

/// innerText（今は textContent に近いもの: script・style を除き、br を改行に）
/// innerText の途中結果（文字列と、必要な改行の数）
enum Item {
    S(String),
    Br(u32),
}

/// 行の状態（折りたたんだ空白の扱い）
struct Flow {
    /// 直前の文字列の末尾に、折りたたんだ空白が 1 つ残っている
    pending_space: bool,
    line_start: bool,
}

fn style_of(vm: &mut Vm, el: NodeId, prop: &str) -> String {
    let p = page(vm);
    p.embedder.computed_style(&p.doc, el, "", prop)
}

fn text_content_of(vm: &Vm, n: NodeId) -> String {
    let doc = &page(vm).doc;
    doc.descendants(n).filter(|&c| doc.kind(c) == NodeKind::Text).map(|c| doc.text(c)).collect()
}

fn is_block_level(display: &str) -> bool {
    !(display.starts_with("inline") || matches!(display, "none" | "contents" | "table-cell" | "table-row" | "table-row-group" | "table-header-group" | "table-footer-group" | "table-column" | "table-column-group" | "ruby" | "ruby-text" | "ruby-base" | "ruby-text-container" | "ruby-base-container" | ""))
}

fn capitalize(s: &str) -> String {
    let mut out = String::new();
    let mut start = true;
    for c in s.chars() {
        if start && c.is_alphanumeric() {
            out.extend(c.to_uppercase());
            start = false;
        } else {
            out.push(c);
            start = !c.is_alphanumeric() && !matches!(c, '\'' | '_');
        }
    }
    out
}

/// 空白の処理（white-space と text-transform）をしたテキスト
fn render_text(vm: &mut Vm, parent: NodeId, raw: &str, flow: &mut Flow, items: &mut Vec<Item>) {
    let ws = style_of(vm, parent, "white-space-collapse");
    let tt = style_of(vm, parent, "text-transform");
    let t: String = match tt.as_str() {
        "uppercase" => raw.to_uppercase(),
        "lowercase" => raw.to_lowercase(),
        "capitalize" => capitalize(raw),
        _ => String::from(raw),
    };
    if matches!(ws.as_str(), "preserve" | "break-spaces") {
        let t: String = t.replace("\r\n", "\n").replace('\r', "\n");
        if !t.is_empty() {
            flow.line_start = t.ends_with('\n');
            flow.pending_space = false;
            items.push(Item::S(t));
        }
        return;
    }
    let keep_lines = ws == "preserve-breaks";
    let mut out = String::new();
    let mut space = false;
    let mut lead = flow.pending_space || flow.line_start;
    for c in t.chars() {
        let is_ws = matches!(c, ' ' | '\t' | '\n' | '\r' | '\x0c');
        if keep_lines && matches!(c, '\n' | '\r') {
            if c == '\r' {
                continue;
            }
            space = false;
            out.push('\n');
            lead = true;
        } else if is_ws {
            if !lead && !space {
                space = true;
            }
        } else {
            if space {
                out.push(' ');
                space = false;
            }
            out.push(c);
            lead = false;
        }
    }
    // 先頭の空白: 直前に折りたたまれた空白があれば、それを出す
    if flow.pending_space && !out.is_empty() && !out.starts_with('\n') {
        out.insert(0, ' ');
    }
    flow.pending_space = false;
    if !out.is_empty() {
        flow.line_start = out.ends_with('\n');
        items.push(Item::S(out));
    }
    // 末尾の空白は次の文字が来るまで持ち越す
    if space {
        flow.pending_space = true;
    }
}

/// rendered text collection steps
fn collect_text(vm: &mut Vm, n: NodeId, items: &mut Vec<Item>, flow: &mut Flow) {
    let (kind, parent) = {
        let doc = &page(vm).doc;
        (doc.kind(n), doc.parent(n))
    };
    match kind {
        NodeKind::Text => {
            let Some(parent) = parent else { return };
            if style_of(vm, parent, "visibility") != "visible" {
                return;
            }
            let raw = String::from(page(vm).doc.text(n));
            render_text(vm, parent, &raw, flow, items);
        }
        NodeKind::Element => {
            let display = style_of(vm, n, "display");
            if display == "none" || display.is_empty() {
                return;
            }
            let (is_br, is_p) = {
                let doc = &page(vm).doc;
                (doc.is_html(n, names::BR), doc.is_html(n, names::P))
            };
            if is_br {
                if style_of(vm, n, "visibility") == "visible" {
                    items.push(Item::S(String::from("\n")));
                    flow.pending_space = false;
                    flow.line_start = true;
                }
                return;
            }
            // 置換要素（中身は描かれない）は 1 つの塊として扱う
            let replaced = {
                let doc = &page(vm).doc;
                let name = doc.atoms().name(doc.tag(n));
                (doc.namespace(n) == Namespace::Html && matches!(name, "img" | "input" | "canvas" | "iframe" | "object" | "embed" | "audio" | "video"))
                    || (doc.namespace(n) == Namespace::Svg && name == "svg")
            };
            if replaced && !is_block_level(&display) {
                if flow.pending_space {
                    items.push(Item::S(String::from(" ")));
                }
                flow.pending_space = false;
                flow.line_start = false;
                return;
            }
            let block = is_block_level(&display) || display == "table-caption";
            let breaks = if is_p { 2 } else { 1 };
            if block {
                items.push(Item::Br(breaks));
                flow.pending_space = false;
                flow.line_start = true;
            }
            let kids: Vec<NodeId> = page(vm).doc.children(n).collect();
            for k in kids {
                collect_text(vm, k, items, flow);
            }
            if display == "table-cell" {
                let more = {
                    let doc = &page(vm).doc;
                    let mut x = doc.next_sibling(n);
                    let mut found = false;
                    while let Some(s) = x {
                        if doc.kind(s) == NodeKind::Element {
                            found = true;
                            break;
                        }
                        x = doc.next_sibling(s);
                    }
                    found
                };
                if more {
                    items.push(Item::S(String::from("\t")));
                    flow.pending_space = false;
                    flow.line_start = false;
                }
            } else if display == "table-row" {
                let more = table_row_follows(vm, n);
                if more {
                    items.push(Item::S(String::from("\n")));
                    flow.pending_space = false;
                    flow.line_start = true;
                }
            }
            if block {
                items.push(Item::Br(breaks));
                flow.pending_space = false;
                flow.line_start = true;
            }
        }
        _ => {}
    }
}

/// 同じ table の中で、この行のあとに別の table-row があるか
fn table_row_follows(vm: &mut Vm, row: NodeId) -> bool {
    let mut table = page(vm).doc.parent(row);
    while let Some(t) = table {
        if style_of(vm, t, "display") == "table" {
            break;
        }
        table = page(vm).doc.parent(t);
    }
    let Some(table) = table else { return false };
    let all: Vec<NodeId> = page(vm).doc.descendants(table).collect();
    let Some(pos) = all.iter().position(|&x| x == row) else { return false };
    for &x in &all[pos + 1..] {
        let doc = &page(vm).doc;
        if doc.kind(x) == NodeKind::Element && !is_descendant_of(doc, x, row) && style_of(vm, x, "display") == "table-row" {
            return true;
        }
    }
    false
}

fn is_descendant_of(doc: &engine::Document, mut x: NodeId, anc: NodeId) -> bool {
    while let Some(p) = doc.parent(x) {
        if p == anc {
            return true;
        }
        x = p;
    }
    false
}

fn inner_text_of(vm: &mut Vm, n: NodeId) -> String {
    let display = style_of(vm, n, "display");
    if display == "none" || display.is_empty() {
        return text_content_of(vm, n);
    }
    let mut items: Vec<Item> = Vec::new();
    let mut flow = Flow { pending_space: false, line_start: true };
    let kids: Vec<NodeId> = page(vm).doc.children(n).collect();
    for k in kids {
        collect_text(vm, k, &mut items, &mut flow);
    }
    // 先頭と末尾の改行の指定は捨て、連続する指定は最大のものにする
    while matches!(items.first(), Some(Item::Br(_))) {
        items.remove(0);
    }
    while matches!(items.last(), Some(Item::Br(_))) {
        items.pop();
    }
    let mut out = String::new();
    let mut i = 0;
    while i < items.len() {
        match &items[i] {
            Item::S(s) => out.push_str(s),
            Item::Br(_) => {
                let mut m = 0;
                while let Some(Item::Br(k)) = items.get(i) {
                    m = m.max(*k);
                    i += 1;
                }
                for _ in 0..m {
                    out.push('\n');
                }
                continue;
            }
        }
        i += 1;
    }
    out
}

fn inner_text(vm: &mut Vm, this: Value, _: &[Value]) -> R<Value> {
    let el = this_element(vm, this)?;
    let s = inner_text_of(vm, el);
    Ok(js_str(vm, &s))
}

/// 改行を <br> にした断片の子（テキストと br）を作る
fn text_with_breaks(vm: &mut Vm, s: &str) -> Vec<NodeId> {
    let mut out = Vec::new();
    let mut buf = String::new();
    let mut it = s.chars().peekable();
    while let Some(c) = it.next() {
        if c == '\n' || c == '\r' {
            if c == '\r' && it.peek() == Some(&'\n') {
                it.next();
            }
            if !buf.is_empty() {
                let t = page(vm).doc.create_text(&buf);
                out.push(crate::dom::created(vm, t));
                buf.clear();
            }
            let br = page(vm).doc.create_element(Namespace::Html, names::BR);
            out.push(crate::dom::created(vm, br));
        } else {
            buf.push(c);
        }
    }
    if !buf.is_empty() {
        let t = page(vm).doc.create_text(&buf);
        out.push(crate::dom::created(vm, t));
    }
    out
}

/// 子をすべて外して、空でなければテキストを 1 つ入れる
pub(crate) fn replace_with_text(vm: &mut Vm, n: NodeId, s: &str) -> R<()> {
    let kids: Vec<NodeId> = page(vm).doc.children(n).collect();
    for k in kids {
        crate::dom::remove(vm, k);
    }
    if !s.is_empty() {
        let t = page(vm).doc.create_text(s);
        crate::dom::created(vm, t);
        crate::dom::insert(vm, n, t, None, "innerText")?;
    }
    Ok(())
}

fn set_inner_text(vm: &mut Vm, this: Value, args: &[Value]) -> R<Value> {
    let el = this_element(vm, this)?;
    let v = arg(args, 0);
    let s = if v == Value::NULL { String::new() } else { vm.to_rust_string(v)? };
    let kids: Vec<NodeId> = page(vm).doc.children(el).collect();
    for k in kids {
        crate::dom::remove(vm, k);
    }
    for n in text_with_breaks(vm, &s) {
        crate::dom::insert(vm, el, n, None, "innerText")?;
    }
    Ok(Value::UNDEFINED)
}

fn set_outer_text(vm: &mut Vm, this: Value, args: &[Value]) -> R<Value> {
    let el = this_element(vm, this)?;
    let v = arg(args, 0);
    let s = if v == Value::NULL { String::new() } else { vm.to_rust_string(v)? };
    let Some(parent) = page(vm).doc.parent(el) else {
        return Err(crate::encoding::dom_error(vm, "Failed to set the 'outerText' property on 'HTMLElement': The element has no parent.", "NoModificationAllowedError"));
    };
    let (next, prev) = {
        let doc = &page(vm).doc;
        (doc.next_sibling(el), doc.prev_sibling(el))
    };
    let mut nodes = text_with_breaks(vm, &s);
    if nodes.is_empty() {
        let t = page(vm).doc.create_text("");
        nodes.push(crate::dom::created(vm, t));
    }
    for n in nodes {
        crate::dom::insert(vm, parent, n, Some(el), "outerText")?;
    }
    crate::dom::remove(vm, el);
    // 前後のテキストと隣り合ったら 1 つにする
    let is_text = |vm: &Vm, n: Option<NodeId>| n.filter(|&x| page(vm).doc.kind(x) == NodeKind::Text);
    if let Some(nx) = is_text(vm, next) {
        if let Some(pv) = is_text(vm, page(vm).doc.prev_sibling(nx)) {
            let joined = alloc::format!("{}{}", page(vm).doc.text(pv), page(vm).doc.text(nx));
            crate::dom::set_data(vm, pv, &joined);
            crate::dom::remove(vm, nx);
        }
    }
    if let Some(pv) = is_text(vm, prev) {
        if let Some(nx) = is_text(vm, page(vm).doc.next_sibling(pv)) {
            let joined = alloc::format!("{}{}", page(vm).doc.text(pv), page(vm).doc.text(nx));
            crate::dom::set_data(vm, pv, &joined);
            crate::dom::remove(vm, nx);
        }
    }
    Ok(Value::UNDEFINED)
}

// ---- 全要素の手書きのもの ----

fn attr_is(vm: &Vm, el: NodeId, a: Atom, v: &str) -> bool {
    page(vm).doc.attr(el, a).is_some_and(|x| x.eq_ignore_ascii_case(v))
}

/// 既定で focus できる要素か（tabindex を除く）
fn natively_focusable(vm: &Vm, el: NodeId) -> bool {
    let doc = &page(vm).doc;
    if doc.namespace(el) != Namespace::Html {
        return false;
    }
    let t = doc.tag(el);
    match t {
        names::A | names::AREA => doc.attr(el, names::HREF).is_some(),
        names::BUTTON | names::SELECT | names::TEXTAREA | names::IFRAME => true,
        names::SUMMARY => is_details_summary(vm, el),
        names::INPUT => !attr_is(vm, el, names::TYPE, "hidden"),
        names::AUDIO | names::VIDEO => doc.attr(el, names::CONTROLS).is_some(),
        _ => editable_attr(vm, el) == Some(true),
    }
}

/// details の最初の summary（開閉の操作を受ける summary）か
pub(crate) fn is_details_summary(vm: &Vm, el: NodeId) -> bool {
    let doc = &page(vm).doc;
    let Some(p) = doc.parent(el).filter(|&p| doc.is_html(p, names::DETAILS)) else { return false };
    doc.children(p).find(|&c| doc.is_html(c, names::SUMMARY)) == Some(el)
}

/// contenteditable 属性: Some(true) 編集できる、Some(false) できない、None 親に従う
fn editable_attr(vm: &Vm, el: NodeId) -> Option<bool> {
    let v = page(vm).doc.attr(el, names::CONTENTEDITABLE)?;
    if v.is_empty() || v.eq_ignore_ascii_case("true") || v.eq_ignore_ascii_case("plaintext-only") {
        Some(true)
    } else if v.eq_ignore_ascii_case("false") {
        Some(false)
    } else {
        None
    }
}

pub(crate) fn is_disabled_control(vm: &Vm, el: NodeId) -> bool {
    let doc = &page(vm).doc;
    let t = doc.tag(el);
    doc.namespace(el) == Namespace::Html
        && matches!(t, names::BUTTON | names::INPUT | names::SELECT | names::TEXTAREA | names::OPTION | names::FIELDSET)
        && doc.is_disabled(el)
}

fn tab_index(vm: &mut Vm, this: Value, _: &[Value]) -> R<Value> {
    let el = this_element(vm, this)?;
    if let Some(v) = page(vm).doc.attr(el, names::TABINDEX).and_then(parse_int) {
        if v >= i32::MIN as i64 && v <= i32::MAX as i64 {
            return Ok(vm.number(v as f64));
        }
    }
    // 既定は HTML の決まり（a・area は href がなくても 0）
    let doc = &page(vm).doc;
    let zero = doc.namespace(el) == Namespace::Html
        && (matches!(doc.tag(el), names::A | names::AREA | names::BUTTON | names::FRAME | names::IFRAME | names::INPUT | names::OBJECT | names::SELECT | names::TEXTAREA | names::SUMMARY)
            || matches!(doc.tag(el), names::AUDIO | names::VIDEO) && doc.attr(el, names::CONTROLS).is_some())
        || doc.namespace(el) == Namespace::Svg && doc.tag(el) == names::A;
    Ok(Value::smi(if zero { 0 } else { -1 }))
}

fn set_tab_index(vm: &mut Vm, this: Value, args: &[Value]) -> R<Value> {
    let el = this_element(vm, this)?;
    let n = vm.to_int32(arg(args, 0))?;
    crate::dom::set_attr(vm, el, names::TABINDEX, &alloc::format!("{}", n));
    Ok(Value::UNDEFINED)
}

fn draggable(vm: &mut Vm, this: Value, _: &[Value]) -> R<Value> {
    let el = this_element(vm, this)?;
    let a = names::DRAGGABLE;
    if attr_is(vm, el, a, "true") {
        return Ok(Value::TRUE);
    }
    if attr_is(vm, el, a, "false") {
        return Ok(Value::FALSE);
    }
    let doc = &page(vm).doc;
    Ok(Value::bool(doc.is_html(el, names::IMG) || (doc.is_html(el, names::A) && doc.attr(el, names::HREF).is_some())))
}

fn set_draggable(vm: &mut Vm, this: Value, args: &[Value]) -> R<Value> {
    let el = this_element(vm, this)?;
    let b = vm.to_boolean(arg(args, 0));
    crate::dom::set_attr(vm, el, names::DRAGGABLE, if b { "true" } else { "false" });
    Ok(Value::UNDEFINED)
}

/// spellcheck・translate（祖先の属性に従い、既定は true）
fn inherited_flag(vm: &Vm, el: NodeId, a: Atom, on: &str, off: &str) -> bool {
    let doc = &page(vm).doc;
    let mut at = Some(el);
    while let Some(n) = at {
        if doc.kind(n) == NodeKind::Element {
            if let Some(v) = doc.attr(n, a) {
                if v.is_empty() || v.eq_ignore_ascii_case(on) {
                    return true;
                }
                if v.eq_ignore_ascii_case(off) {
                    return false;
                }
            }
        }
        at = doc.parent(n);
    }
    true
}

fn spellcheck(vm: &mut Vm, this: Value, _: &[Value]) -> R<Value> {
    let el = this_element(vm, this)?;
    Ok(Value::bool(inherited_flag(vm, el, names::SPELLCHECK, "true", "false")))
}

fn set_spellcheck(vm: &mut Vm, this: Value, args: &[Value]) -> R<Value> {
    let el = this_element(vm, this)?;
    let b = vm.to_boolean(arg(args, 0));
    crate::dom::set_attr(vm, el, names::SPELLCHECK, if b { "true" } else { "false" });
    Ok(Value::UNDEFINED)
}

fn translate(vm: &mut Vm, this: Value, _: &[Value]) -> R<Value> {
    let el = this_element(vm, this)?;
    Ok(Value::bool(inherited_flag(vm, el, names::TRANSLATE, "yes", "no")))
}

fn set_translate(vm: &mut Vm, this: Value, args: &[Value]) -> R<Value> {
    let el = this_element(vm, this)?;
    let b = vm.to_boolean(arg(args, 0));
    crate::dom::set_attr(vm, el, names::TRANSLATE, if b { "yes" } else { "no" });
    Ok(Value::UNDEFINED)
}

fn content_editable(vm: &mut Vm, this: Value, _: &[Value]) -> R<Value> {
    let el = this_element(vm, this)?;
    let s = match page(vm).doc.attr(el, names::CONTENTEDITABLE) {
        None => "inherit",
        Some(v) if v.is_empty() || v.eq_ignore_ascii_case("true") => "true",
        Some(v) if v.eq_ignore_ascii_case("false") => "false",
        Some(v) if v.eq_ignore_ascii_case("plaintext-only") => "plaintext-only",
        Some(_) => "inherit",
    };
    Ok(js_str(vm, s))
}

fn set_content_editable(vm: &mut Vm, this: Value, args: &[Value]) -> R<Value> {
    let el = this_element(vm, this)?;
    let v = str_arg(vm, args, 0)?;
    let l = v.to_ascii_lowercase();
    match l.as_str() {
        "inherit" => crate::dom::remove_attr(vm, el, names::CONTENTEDITABLE),
        "true" | "false" | "plaintext-only" => crate::dom::set_attr(vm, el, names::CONTENTEDITABLE, &l),
        _ => {
            return Err(crate::encoding::dom_error(
                vm,
                &alloc::format!("Failed to set the 'contentEditable' property on 'HTMLElement': The value provided ('{}') is not one of 'true', 'false', 'plaintext-only', or 'inherit'.", v),
                "SyntaxError",
            ));
        }
    }
    Ok(Value::UNDEFINED)
}

/// 自分か祖先の contenteditable で編集できるか
pub(crate) fn is_editable(vm: &Vm, el: NodeId) -> bool {
    let doc = &page(vm).doc;
    let mut at = Some(el);
    while let Some(n) = at {
        if doc.kind(n) == NodeKind::Element {
            if let Some(b) = editable_attr(vm, n) {
                return b;
            }
        }
        at = doc.parent(n);
    }
    false
}

fn is_content_editable(vm: &mut Vm, this: Value, _: &[Value]) -> R<Value> {
    let el = this_element(vm, this)?;
    Ok(Value::bool(page(vm).doc.is_connected(el) && is_editable(vm, el)))
}

// ---- フォーカス ----

/// focus() で focus できるか
pub(crate) fn focusable(vm: &Vm, el: NodeId) -> bool {
    let doc = &page(vm).doc;
    if doc.kind(el) != NodeKind::Element || !crate::shadow::is_connected(doc, el) || is_disabled_control(vm, el) || crate::dialog::blocked(vm, el) {
        return false;
    }
    doc.attr(el, names::TABINDEX).and_then(parse_int).is_some() || natively_focusable(vm, el) || editable_attr(vm, el) == Some(true)
}

fn fire_focus_event(vm: &mut Vm, target: NodeId, ty: &str, related: Option<NodeId>, host: bool) {
    if host {
        events::fire_focus(vm, Target::Node(target), ty, related.map(Target::Node));
        return;
    }
    let bubbles = ty == "focusin" || ty == "focusout";
    let ev = events::new_event(vm, "FocusEvent", ty, bubbles, false);
    vm.roots.push(ev);
    if let Some(r) = related {
        let w = wrap(vm, r);
        events::set_member(vm, ev, "relatedTarget", w);
    }
    let _ = events::dispatch_nested(vm, Target::Node(target), ev);
    vm.roots.pop();
}

/// 打った字を決める（Enter・フォーカスが外れる前）。値を変えていれば change を出す。host はアプリから呼んだとき
pub(crate) fn commit_typed(vm: &mut Vm, host: bool) {
    let Some(el) = page(vm).elems.typed.take().filter(|&n| page(vm).doc.is_alive(n)) else { return };
    if host {
        events::fire(vm, Target::Node(el), "change", true, false);
        return;
    }
    let ev = events::new_event(vm, "Event", "change", true, false);
    vm.roots.push(ev);
    let _ = events::dispatch_nested(vm, Target::Node(el), ev);
    vm.roots.pop();
}

/// フォーカスを移す（blur・focusout・focus・focusin を出す）。host はアプリから呼んだとき
pub(crate) fn move_focus(vm: &mut Vm, to: Option<NodeId>, host: bool) {
    let old = page(vm).elems.focus;
    if old == to {
        return;
    }
    // イベントの間に、外された要素を解放させない
    page(vm).fresh.extend(old.into_iter().chain(to));
    commit_typed(vm, host);
    page(vm).elems.focus = to;
    if let Some(o) = old.filter(|&o| page(vm).doc.is_alive(o)) {
        fire_focus_event(vm, o, "blur", to, host);
        fire_focus_event(vm, o, "focusout", to, host);
    }
    if page(vm).elems.focus != to {
        // リスナーがフォーカスを動かした
        return;
    }
    if let Some(n) = to {
        fire_focus_event(vm, n, "focus", old, host);
        fire_focus_event(vm, n, "focusin", old, host);
    }
    if !host {
        let p = page(vm);
        let f = p.elems.focus;
        p.embedder.focus_changed(&p.doc, f);
    }
}

impl crate::Page {
    /// 利用者の操作でフォーカスが動いた（None は body）。focus などのイベントを出す
    pub fn set_focus(vm: &mut Vm, node: Option<NodeId>) {
        vm.note_stack();
        move_focus(vm, node, true);
    }

    /// 今 focus のある要素
    pub fn focused(vm: &Vm) -> Option<NodeId> {
        let p = page(vm);
        p.elems.focus.filter(|&n| p.doc.is_alive(n) && crate::shadow::is_connected(&p.doc, n))
    }
}

pub(crate) fn focus(vm: &mut Vm, this: Value, _: &[Value]) -> R<Value> {
    let el = this_element(vm, this)?;
    if focusable(vm, el) {
        crate::frames::claim_focus(vm)?;
        // 外の文書のリスナーが、この要素を外していることがある
        if focusable(vm, el) {
            move_focus(vm, Some(el), false);
        }
    }
    Ok(Value::UNDEFINED)
}

fn blur(vm: &mut Vm, this: Value, _: &[Value]) -> R<Value> {
    let el = this_element(vm, this)?;
    if page(vm).elems.focus == Some(el) {
        move_focus(vm, None, false);
    }
    Ok(Value::UNDEFINED)
}

fn body_or_html(vm: &Vm) -> Option<NodeId> {
    let doc = &page(vm).doc;
    let html = doc.children(doc.root()).find(|&k| doc.kind(k) == NodeKind::Element)?;
    doc.children(html).find(|&k| doc.is_html(k, names::BODY) || doc.is_html(k, names::FRAMESET)).or(Some(html))
}

fn active_element(vm: &mut Vm, this: Value, _: &[Value]) -> R<Value> {
    this_node(vm, this)?;
    let doc = &page(vm).doc;
    let n = crate::Page::focused(vm).map(|f| crate::shadow::retarget(doc, f, Some(doc.root()))).or_else(|| body_or_html(vm));
    Ok(wrap_opt(vm, n))
}

fn has_focus(vm: &mut Vm, this: Value, _: &[Value]) -> R<Value> {
    this_node(vm, this)?;
    Ok(Value::TRUE)
}

// ---- click ----

fn click(vm: &mut Vm, this: Value, _: &[Value]) -> R<Value> {
    let el = this_element(vm, this)?;
    click_node(vm, el, false)?;
    Ok(Value::UNDEFINED)
}

/// click イベントを出し、キャンセルされなければ既定の動作をする。trusted は、利用者の操作からか（el.click() なら false）
pub(crate) fn click_node(vm: &mut Vm, el: NodeId, trusted: bool) -> R<()> {
    if is_disabled_control(vm, el) || page(vm).elems.clicking.contains(&(el.index() as u32)) {
        return Ok(());
    }
    page(vm).elems.clicking.push(el.index() as u32);
    let r = click_inner(vm, el, trusted);
    page(vm).elems.clicking.retain(|&x| x != el.index() as u32);
    r
}

fn click_inner(vm: &mut Vm, el: NodeId, trusted: bool) -> R<()> {
    let ev = events::new_event(vm, "PointerEvent", "click", true, true);
    if !trusted {
        events::distrust(vm, ev);
    }
    vm.roots.push(ev);
    events::set_member(vm, ev, "detail", Value::smi(1));
    events::set_member(vm, ev, "pointerId", Value::smi(-1));
    let r = events::dispatch_nested(vm, Target::Node(el), ev);
    vm.roots.pop();
    r.map(|_| ())
}

// ---- 要素ごとの残り ----

fn null_getter(_: &mut Vm, _: Value, _: &[Value]) -> R<Value> {
    Ok(Value::NULL)
}

/// script.async: 属性があるか（パーサが入れたものかは見ない）
fn script_async(vm: &mut Vm, this: Value, _: &[Value]) -> R<Value> {
    let el = this_element(vm, this)?;
    Ok(Value::bool(page(vm).doc.attr(el, names::ASYNC).is_some() || crate::script::force_async(vm, el)))
}

fn set_script_async(vm: &mut Vm, this: Value, args: &[Value]) -> R<Value> {
    let el = this_element(vm, this)?;
    crate::script::clear_force_async(vm, el);
    if vm.to_boolean(arg(args, 0)) {
        crate::dom::set_attr(vm, el, names::ASYNC, "");
    } else {
        crate::dom::remove_attr(vm, el, names::ASYNC);
    }
    Ok(Value::UNDEFINED)
}

/// 子のテキストだけをつなげたもの（script.text・option.text の元）
pub(crate) fn child_text(vm: &Vm, el: NodeId) -> String {
    let doc = &page(vm).doc;
    let mut s = String::new();
    for c in doc.children(el) {
        if doc.kind(c) == NodeKind::Text {
            s.push_str(doc.text(c));
        }
    }
    s
}

fn script_text(vm: &mut Vm, this: Value, _: &[Value]) -> R<Value> {
    let el = this_element(vm, this)?;
    let s = child_text(vm, el);
    Ok(js_str(vm, &s))
}

fn set_text(vm: &mut Vm, this: Value, args: &[Value]) -> R<Value> {
    let el = this_element(vm, this)?;
    let s = str_arg(vm, args, 0)?;
    replace_with_text(vm, el, &s)?;
    Ok(Value::UNDEFINED)
}

fn anchor_text(vm: &mut Vm, this: Value, _: &[Value]) -> R<Value> {
    let el = this_element(vm, this)?;
    let s = crate::node::descendant_text(vm, el);
    Ok(js_str(vm, &s))
}

fn to_data_url(vm: &mut Vm, this: Value, _: &[Value]) -> R<Value> {
    this_element(vm, this)?;
    Ok(js_str(vm, "data:,"))
}

const METER_PROPS: [(&str, &str); 6] = [("value", "value"), ("min", "min"), ("max", "max"), ("low", "low"), ("high", "high"), ("optimum", "optimum")];

/// meter の IDL 属性（min・max・value・low・high・optimum）の値
fn meter_get(vm: &mut Vm, this: Value, _: &[Value]) -> R<Value> {
    let el = this_element(vm, this)?;
    let k = data(vm).as_smi() as usize;
    let f = |vm: &mut Vm, n: &str| {
        let a = page(vm).doc.atom(n);
        page(vm).doc.attr(el, a).and_then(parse_float)
    };
    let min = f(vm, "min").unwrap_or(0.0);
    let max = f(vm, "max").unwrap_or(1.0).max(min);
    let clamp = |x: f64, lo: f64, hi: f64| x.max(lo).min(hi);
    let value = clamp(f(vm, "value").unwrap_or(0.0), min, max);
    let low = clamp(f(vm, "low").unwrap_or(min), min, max);
    let high = clamp(f(vm, "high").unwrap_or(max), low, max);
    let optimum = clamp(f(vm, "optimum").unwrap_or((min + max) / 2.0), min, max);
    let v = [value, min, max, low, high, optimum][k];
    Ok(vm.number(v))
}

fn meter_set(vm: &mut Vm, this: Value, args: &[Value]) -> R<Value> {
    let el = this_element(vm, this)?;
    let k = data(vm).as_smi() as usize;
    let x = vm.to_number(arg(args, 0))?;
    if !x.is_finite() {
        return Err(vm.type_error(&alloc::format!("Failed to set the '{}' property: The provided double value is non-finite.", METER_PROPS[k].0)));
    }
    let n = vm.number(x);
    let s = vm.to_rust_string(n)?;
    let a = page(vm).doc.atom(METER_PROPS[k].1);
    crate::dom::set_attr(vm, el, a, &s);
    Ok(Value::UNDEFINED)
}

pub(crate) fn init(vm: &mut Vm) {
    {
        let p = page(vm);
        let mut t: Vec<(u32, u16)> = crate::binding::TAG_IFACES.iter().filter_map(|&(n, i)| Atom::from_static(n).map(|a| (a.as_u32(), i as u16))).collect();
        t.sort_unstable();
        p.elems.tag_ifaces = t;
        let atoms: Vec<Atom> = REFLECT.iter().chain(crate::reflect_table::REFLECT2).map(|r| p.doc.atom(r.attr)).collect();
        p.elems.atoms = atoms;
    }
    for (i, row) in REFLECT.iter().chain(crate::reflect_table::REFLECT2).enumerate() {
        let o = proto(vm, row.iface);
        def_reflect(vm, o, row.prop, i);
    }

    let me = proto(vm, HTML_METER);
    for (k, (name, _)) in METER_PROPS.iter().enumerate() {
        def_data_accessor(vm, me, name, meter_get, Some(meter_set), Value::smi(k as i32));
    }

    let node = proto(vm, NODE);
    accessor(vm, node, "baseURI", Some(base_uri), None);

    let he = proto(vm, HTML_ELEMENT);
    accessor(vm, he, "tabIndex", Some(tab_index), Some(set_tab_index));
    accessor(vm, he, "draggable", Some(draggable), Some(set_draggable));
    accessor(vm, he, "spellcheck", Some(spellcheck), Some(set_spellcheck));
    accessor(vm, he, "translate", Some(translate), Some(set_translate));
    accessor(vm, he, "contentEditable", Some(content_editable), Some(set_content_editable));
    accessor(vm, he, "isContentEditable", Some(is_content_editable), None);
    accessor(vm, he, "innerText", Some(inner_text), Some(set_inner_text));
    accessor(vm, he, "outerText", Some(inner_text), Some(set_outer_text));
    method(vm, he, "focus", 0, focus);
    method(vm, he, "blur", 0, blur);
    method(vm, he, "click", 0, click);
    let se = proto(vm, SVG_ELEMENT);
    accessor(vm, se, "tabIndex", Some(tab_index), Some(set_tab_index));
    method(vm, se, "focus", 0, focus);
    method(vm, se, "blur", 0, blur);

    const PARTS: [&str; 10] = ["protocol", "username", "password", "host", "hostname", "port", "pathname", "search", "hash", "origin"];
    for i in [HTML_ANCHOR, HTML_AREA] {
        let o = proto(vm, i);
        for (k, name) in PARTS.iter().enumerate() {
            let set: Option<NativeFn> = if k == 9 { None } else { Some(set_url_part) };
            def_data_accessor(vm, o, name, url_part, set, Value::smi(k as i32));
        }
        method(vm, o, "toString", 0, href_string);
    }
    let a = proto(vm, HTML_ANCHOR);
    accessor(vm, a, "text", Some(anchor_text), Some(set_text));
    let b = proto(vm, HTML_BASE);
    accessor(vm, b, "href", Some(base_href), Some(set_href_attr));

    let sc = proto(vm, HTML_SCRIPT);
    accessor(vm, sc, "async", Some(script_async), Some(set_script_async));
    accessor(vm, sc, "text", Some(script_text), Some(set_text));
    for i in [HTML_LINK, HTML_STYLE] {
        let o = proto(vm, i);
        accessor(vm, o, "sheet", Some(null_getter), None);
    }
    let fr = proto(vm, HTML_IFRAME);
    accessor(vm, fr, "contentWindow", Some(null_getter), None);
    accessor(vm, fr, "contentDocument", Some(null_getter), None);
    let cv = proto(vm, HTML_CANVAS);
    method(vm, cv, "toDataURL", 0, to_data_url);

    let doc = proto(vm, DOCUMENT);
    accessor(vm, doc, "activeElement", Some(active_element), None);
    method(vm, doc, "hasFocus", 0, has_focus);

    crate::form::init(vm);
}
