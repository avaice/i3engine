//! Intl（ECMA-402）。ロケールデータは en（en-US・en-GB）と ja だけを手で持つ。
//! 各クラスのオブジェクトは ObjKind::Intl で、固定フィールド 0 に設定の Bytes、1 に追加の値（bound な format など）。
//! プロトタイプとコンストラクタは intr.intl_table（番号 = クラスの番号、コンストラクタは +16）。

pub mod collator;
pub mod data;
pub mod datetime;
pub mod display;
pub mod list;
pub mod locale;
pub mod numfmt;
pub mod plural;
pub mod reltime;
pub mod segmenter;

use super::{arg, closure, ctor_in, method};
use crate::heap::{Kind, header};
use crate::object::R;
use crate::shape::{CONFIGURABLE, DEFAULT, ObjKind, WRITABLE};
use crate::value::Value;
use crate::vm::Vm;
use alloc::string::{String, ToString};
use alloc::vec::Vec;
use core::sync::atomic::{AtomicU8, Ordering};

pub const K_COLLATOR: u8 = 1;
pub const K_DATETIME: u8 = 2;
pub const K_NUMBER: u8 = 3;
pub const K_PLURAL: u8 = 4;
pub const K_RELATIVE: u8 = 5;
pub const K_LIST: u8 = 6;
pub const K_SEGMENTER: u8 = 7;
pub const K_LOCALE: u8 = 8;
pub const K_DISPLAY: u8 = 9;
/// Segmenter の segment() の結果と、その反復子（クラスではないので表には入れない）
pub const K_SEGMENTS: u8 = 10;
pub const K_SEG_ITER: u8 = 11;
const TABLE_CTOR: u32 = 16;

// ---- 対応するロケール ----

/// 対応するロケールの識別子（番号が Loc）
pub const AVAILABLE: [&str; 5] = ["en", "en-US", "en-GB", "ja", "ja-JP"];

/// 対応するロケールの番号: 0 en, 1 en-US, 2 en-GB, 3 ja, 4 ja-JP
pub type Loc = u8;

pub fn is_ja(l: Loc) -> bool {
    l >= 3
}

pub fn is_gb(l: Loc) -> bool {
    l == 2
}

static DEFAULT_LOC: AtomicU8 = AtomicU8::new(1);

/// 既定のロケールをホスト（navigator.language）から決める。対応しない言語は en-US
pub fn set_default_locale(tag: &str) {
    let loc = locale::Id::parse(tag).map(|mut id| {
        id.canonicalize();
        locale::lookup(&id).map_or(1, |(l, _)| l)
    });
    DEFAULT_LOC.store(loc.unwrap_or(1), Ordering::Relaxed);
}

pub fn default_loc() -> Loc {
    DEFAULT_LOC.load(Ordering::Relaxed)
}

// ---- 初期化 ----

pub fn init(vm: &mut Vm) {
    let table = vm.alloc_array(32);
    vm.intr.intl_table = table;
    for i in 0..32 {
        vm.array_set(table, i, Value::UNDEFINED);
    }
    let op = vm.intr.object_proto;
    let ns = vm.new_plain_with(op, 16);
    let g = vm.global;
    vm.put_str(g, "Intl", ns, WRITABLE | CONFIGURABLE);
    tag(vm, ns, "Intl");
    method(vm, ns, "getCanonicalLocales", 1, get_canonical_locales);
    method(vm, ns, "supportedValuesOf", 1, supported_values_of);
    locale::init(vm, ns);
    collator::init(vm, ns);
    datetime::init(vm, ns);
    display::init(vm, ns);
    list::init(vm, ns);
    numfmt::init(vm, ns);
    plural::init(vm, ns);
    reltime::init(vm, ns);
    segmenter::init(vm, ns);
}

pub fn tag(vm: &mut Vm, o: Value, name: &str) {
    let k = vm.atoms.sym_to_string_tag;
    let s = vm.new_str(name);
    vm.put(o, k, s, CONFIGURABLE);
}

/// クラスのプロトタイプとコンストラクタを作って表に登録する
pub fn define_class(
    vm: &mut Vm,
    ns: Value,
    k: u8,
    name: &'static str,
    length: u32,
    f: crate::vm::NativeFn,
    with_supported: bool,
) -> (Value, Value) {
    let op = vm.intr.object_proto;
    let proto = vm.new_plain_with(op, 8);
    let c = ctor_in(vm, ns, name, length, f, proto);
    tag(vm, proto, &alloc::format!("Intl.{}", name));
    if with_supported {
        method(vm, c, "supportedLocalesOf", 1, supported_locales_of);
    }
    let table = vm.intr.intl_table;
    vm.array_set(table, k as u32, proto);
    vm.array_set(table, k as u32 + TABLE_CTOR, c);
    (proto, c)
}

pub fn proto_of(vm: &Vm, k: u8) -> Value {
    vm.array_get(vm.intr.intl_table, k as u32)
}

pub fn ctor_of(vm: &Vm, k: u8) -> Value {
    vm.array_get(vm.intr.intl_table, k as u32 + TABLE_CTOR)
}

/// new.target.prototype（なければ既定）
pub fn proto_for(vm: &mut Vm, nt: Value, k: u8) -> R<Value> {
    if nt == Value::UNDEFINED || !vm.heap_is_object(nt) {
        return Ok(proto_of(vm, k));
    }
    let key = vm.atoms.prototype;
    let p = vm.get(nt, key, nt)?;
    Ok(if vm.heap_is_object(p) { p } else { proto_of(vm, k) })
}

/// コンストラクタの new.target。new なしで呼べるクラスは自分自身
pub fn new_target(vm: &mut Vm, callable: bool, what: &str) -> R<Value> {
    if vm.native_new_target != Value::UNDEFINED {
        return Ok(vm.native_new_target);
    }
    if callable {
        return Ok(vm.native_callee);
    }
    Err(vm.type_error(&alloc::format!("Constructor Intl.{} requires 'new'", what)))
}

// ---- オブジェクトの中身 ----

/// 設定（POD）を持つ新しいオブジェクト。extra は 2 つ目の固定フィールド
pub fn new_intl(vm: &mut Vm, k: u8, proto: Value, data: &[u8], extra: Value) -> Value {
    let len = 8 + data.len();
    let b = vm.alloc(8 + len, header(Kind::Bytes, 0));
    vm.heap.w32(b.off() + 4, len as u32);
    {
        let bytes = vm.heap.bytes_mut(b.off() + 8, len);
        bytes[0] = k;
        bytes[1..8].fill(0);
        bytes[8..].copy_from_slice(data);
    }
    vm.roots.push(b);
    vm.roots.push(proto);
    vm.roots.push(extra);
    let s = vm.root_shape(ObjKind::Intl, proto, 0);
    let o = vm.new_object(s);
    vm.roots.truncate(vm.roots.len() - 3);
    vm.set_fixed(o, 0, b);
    vm.set_fixed(o, 1, extra);
    o
}

/// 種類 k のオブジェクトなら、設定の写し
pub fn intl_data(vm: &Vm, v: Value, k: u8) -> Option<Vec<u8>> {
    if !v.is_ref() || !vm.heap_is_object(v) || vm.obj_kind(v) != ObjKind::Intl {
        return None;
    }
    let b = vm.fixed(v, 0);
    let len = vm.heap.r32(b.off() + 4) as usize;
    let bytes = vm.heap.bytes(b.off() + 8, len);
    if bytes[0] != k {
        return None;
    }
    Some(bytes[8..].to_vec())
}

pub fn this_intl(vm: &mut Vm, this: Value, k: u8, what: &str) -> R<Vec<u8>> {
    match intl_data(vm, this, k) {
        Some(d) => Ok(d),
        None => Err(vm.type_error(&alloc::format!("{} called on incompatible receiver", what))),
    }
}

pub fn extra(vm: &Vm, o: Value) -> Value {
    vm.fixed(o, 1)
}

pub fn set_extra(vm: &mut Vm, o: Value, v: Value) {
    vm.set_fixed(o, 1, v);
}

/// POD を Bytes に
pub fn pod_bytes<T: Copy>(t: &T) -> Vec<u8> {
    let n = core::mem::size_of::<T>();
    let mut v = alloc::vec![0u8; n];
    unsafe { core::ptr::copy_nonoverlapping(t as *const T as *const u8, v.as_mut_ptr(), n) };
    v
}

pub fn pod_read<T: Copy>(b: &[u8]) -> T {
    assert!(b.len() >= core::mem::size_of::<T>());
    unsafe { core::ptr::read_unaligned(b.as_ptr() as *const T) }
}

/// 値を元に作った関数を getter が返す（bound な format / compare）。取り出しは extra に覚える
pub fn bound_fn(vm: &mut Vm, this: Value, f: crate::vm::NativeFn, length: u32) -> Value {
    let cached = extra(vm, this);
    if cached != Value::UNDEFINED {
        return cached;
    }
    let c = closure(vm, "", length, f, this);
    set_extra(vm, this, c);
    c
}

// ---- 値の作成 ----

pub fn new_s(vm: &mut Vm, s: &str) -> Value {
    vm.new_str(s)
}

/// o.name = v（o は呼び出し側で根にしておく）
pub fn put(vm: &mut Vm, o: Value, name: &str, v: Value) {
    vm.roots.push(v);
    vm.put_str(o, name, v, DEFAULT);
    vm.roots.pop();
}

pub fn put_s(vm: &mut Vm, o: Value, name: &str, s: &str) {
    let v = vm.new_str(s);
    put(vm, o, name, v);
}

pub fn put_n(vm: &mut Vm, o: Value, name: &str, n: f64) {
    let v = vm.number(n);
    put(vm, o, name, v);
}

pub fn put_b(vm: &mut Vm, o: Value, name: &str, b: bool) {
    put(vm, o, name, Value::bool(b));
}

pub fn strings_array(vm: &mut Vm, items: &[String]) -> Value {
    let a = vm.new_array(0);
    vm.roots.push(a);
    for s in items {
        let v = vm.new_str(s);
        vm.roots.push(v);
        vm.array_push(a, v);
        vm.roots.pop();
    }
    vm.roots.pop();
    a
}

/// formatToParts などの結果の 1 要素
pub struct Part {
    pub ty: &'static str,
    pub val: String,
    /// 追加のプロパティ（unit・source）
    pub tag: Option<(&'static str, &'static str)>,
}

impl Part {
    pub fn new(ty: &'static str, val: impl Into<String>) -> Part {
        Part { ty, val: val.into(), tag: None }
    }
    pub fn tagged(ty: &'static str, val: impl Into<String>, k: &'static str, v: &'static str) -> Part {
        Part { ty, val: val.into(), tag: Some((k, v)) }
    }
}

pub fn parts_text(parts: &[Part]) -> String {
    let mut s = String::new();
    for p in parts {
        s.push_str(&p.val);
    }
    s
}

pub fn parts_array(vm: &mut Vm, parts: &[Part]) -> Value {
    let a = vm.new_array(0);
    vm.roots.push(a);
    for p in parts {
        let o = vm.new_plain();
        vm.roots.push(o);
        put_s(vm, o, "type", p.ty);
        put_s(vm, o, "value", &p.val);
        if let Some((k, v)) = p.tag {
            put_s(vm, o, k, v);
        }
        vm.array_push(a, o);
        vm.roots.pop();
    }
    vm.roots.pop();
    a
}

// ---- オプションの読み取り ----

pub fn range<T>(vm: &mut Vm, msg: &str) -> R<T> {
    Err(vm.range_error(msg))
}

pub fn get_opt(vm: &mut Vm, o: Value, name: &str) -> R<Value> {
    if o == Value::UNDEFINED {
        return Ok(Value::UNDEFINED);
    }
    let k = vm.key_from_str(name);
    vm.get(o, k, o)
}

/// CoerceOptionsToObject（undefined は undefined のまま）
pub fn coerce_options(vm: &mut Vm, v: Value) -> R<Value> {
    if v == Value::UNDEFINED {
        return Ok(v);
    }
    vm.to_object(v)
}

/// GetOptionsObject
pub fn options_object(vm: &mut Vm, v: Value) -> R<Value> {
    if v == Value::UNDEFINED || vm.heap_is_object(v) {
        return Ok(v);
    }
    Err(vm.type_error("options must be an object or undefined"))
}

/// 文字列のオプション（未指定は None）。allowed が空なら何でも
pub fn str_opt(vm: &mut Vm, o: Value, name: &str) -> R<Option<String>> {
    let v = get_opt(vm, o, name)?;
    if v == Value::UNDEFINED {
        return Ok(None);
    }
    Ok(Some(vm.to_rust_string(v)?))
}

/// 許す値の何番目か（未指定は None）
pub fn enum_opt(vm: &mut Vm, o: Value, name: &str, allowed: &[&str]) -> R<Option<usize>> {
    let Some(s) = str_opt(vm, o, name)? else { return Ok(None) };
    match allowed.iter().position(|a| *a == s) {
        Some(i) => Ok(Some(i)),
        None => range(vm, &alloc::format!("Value {} out of range for Intl options property {}", s, name)),
    }
}

pub fn bool_opt(vm: &mut Vm, o: Value, name: &str) -> R<Option<bool>> {
    let v = get_opt(vm, o, name)?;
    if v == Value::UNDEFINED {
        return Ok(None);
    }
    Ok(Some(vm.to_boolean(v)))
}

/// DefaultNumberOption（未指定は None。範囲外は RangeError）
pub fn num_opt(vm: &mut Vm, o: Value, name: &str, min: f64, max: f64) -> R<Option<f64>> {
    let v = get_opt(vm, o, name)?;
    default_number(vm, v, name, min, max)
}

pub fn default_number(vm: &mut Vm, v: Value, name: &str, min: f64, max: f64) -> R<Option<f64>> {
    if v == Value::UNDEFINED {
        return Ok(None);
    }
    let n = vm.to_number(v)?;
    if n.is_nan() || n < min || n > max {
        return range(vm, &alloc::format!("{} value is out of range.", name));
    }
    Ok(Some(libm::floor(n)))
}

// ---- ロケールの一覧 ----

/// CanonicalizeLocaleList。無効な識別子は RangeError
pub fn canonical_locale_list(vm: &mut Vm, locales: Value) -> R<Vec<locale::Id>> {
    let mut out: Vec<locale::Id> = Vec::new();
    if locales == Value::UNDEFINED {
        return Ok(out);
    }
    let single = vm.is_string(locales) || intl_data(vm, locales, K_LOCALE).is_some();
    let items: Vec<Value> = if single {
        alloc::vec![locales]
    } else {
        let o = vm.to_object(locales)?;
        vm.roots.push(o);
        let lk = vm.atoms.length;
        let r = (|| -> R<Vec<Value>> {
            let lv = vm.get(o, lk, o)?;
            let len = vm.to_integer_or_infinity(lv)?.clamp(0.0, 9007199254740991.0) as u64;
            let mut items = Vec::new();
            for i in 0..len {
                let key = vm.key_from_str(&i.to_string());
                if vm.has_property(o, key)? {
                    let v = vm.get(o, key, o)?;
                    vm.roots.push(v);
                    items.push(v);
                }
            }
            Ok(items)
        })();
        let n = r.as_ref().map_or(0, |v| v.len());
        let res = r;
        let rl = vm.roots.len();
        vm.roots.truncate(rl - n - 1);
        res?
    };
    for v in items {
        let tag = if let Some(d) = intl_data(vm, v, K_LOCALE) {
            locale::LocaleData::from_bytes(&d).tag()
        } else if vm.is_string(v) {
            vm.to_rust(v)
        } else if vm.heap_is_object(v) {
            vm.to_rust_string(v)?
        } else {
            return Err(vm.type_error("Incorrect locale information provided"));
        };
        let Some(mut id) = locale::Id::parse(&tag) else {
            return range(vm, "Incorrect locale information provided");
        };
        id.canonicalize();
        if !out.iter().any(|x| x.to_tag() == id.to_tag()) {
            out.push(id);
        }
    }
    Ok(out)
}

fn get_canonical_locales(vm: &mut Vm, _this: Value, args: &[Value]) -> R<Value> {
    let list = canonical_locale_list(vm, arg(args, 0))?;
    let tags: Vec<String> = list.iter().map(|i| i.to_tag()).collect();
    Ok(strings_array(vm, &tags))
}

/// 要求のロケール（なければ既定）から、使うロケールと、そのロケールの -u- の指定
pub fn resolve(vm: &mut Vm, locales: Value, matcher_opts: Value) -> R<(Loc, Vec<(String, String)>)> {
    let list = canonical_locale_list(vm, locales)?;
    enum_opt(vm, matcher_opts, "localeMatcher", &["lookup", "best fit"])?;
    for id in &list {
        if let Some((l, kw)) = locale::lookup(id) {
            return Ok((l, kw));
        }
    }
    Ok((default_loc(), Vec::new()))
}

/// supportedLocalesOf の共通の実装
fn supported_locales_of(vm: &mut Vm, _this: Value, args: &[Value]) -> R<Value> {
    let list = canonical_locale_list(vm, arg(args, 0))?;
    let opts = coerce_options(vm, arg(args, 1))?;
    enum_opt(vm, opts, "localeMatcher", &["lookup", "best fit"])?;
    let mut out = Vec::new();
    for id in &list {
        if locale::lookup(id).is_some() {
            out.push(id.to_tag());
        }
    }
    Ok(strings_array(vm, &out))
}

fn supported_values_of(vm: &mut Vm, _this: Value, args: &[Value]) -> R<Value> {
    let key = vm.to_rust_string(arg(args, 0))?;
    let list: Vec<String> = match key.as_str() {
        "calendar" => alloc::vec!["gregory".to_string(), "iso8601".to_string()],
        "collation" => alloc::vec!["default".to_string()],
        "currency" => {
            let mut v: Vec<String> = data::CURRENCIES.iter().map(|c| c.code.to_string()).collect();
            v.sort();
            v
        }
        "numberingSystem" => alloc::vec!["latn".to_string()],
        "timeZone" => {
            let mut v: Vec<String> = Vec::new();
            for i in 0..super::tz::name_count() {
                let z = super::tz::zone_of(i);
                if super::tz::name(i) == super::tz::primary(z) && super::tz::name(i) != "UTC" {
                    v.push(super::tz::name(i).to_string());
                }
            }
            v.push("UTC".to_string());
            v.sort();
            v
        }
        "unit" => numfmt::SANCTIONED_UNITS.iter().map(|u| u.to_string()).collect(),
        _ => return range(vm, &alloc::format!("Invalid key : {}", key)),
    };
    Ok(strings_array(vm, &list))
}
