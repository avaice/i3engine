//! 組み込みオブジェクト
//!
//! 組み込みの関数は `fn(vm, this, args) -> R<Value>`。new で呼ばれたときは this が HOLE で、
//! new.target は vm.native_new_target。実行時に作る関数（Promise の resolve など）は
//! 同じ natives の番号を使い回し、固定フィールド 1（data）に値を持たせる。

pub mod array;
pub mod bigint;
pub mod case;
pub mod case_data;
pub mod collections;
pub mod date;
pub mod dynfn;
pub mod disposable;
pub mod error;
pub mod function;
pub mod global;
pub mod iter_ext;
pub mod iter_helpers;
pub mod iterator;
pub mod intl;
pub mod json;
pub mod json_raw;
pub mod math;
pub mod module_source;
pub mod normalize;
pub mod normalize_data;
pub mod number;
pub mod object;
pub mod promise;
pub mod proxy;
pub mod reflect;
pub mod regexp;
pub mod shadow_realm;
pub mod string;
pub mod sum_precise;
pub mod regexp_legacy;
pub mod string_html;
pub mod symbol;
pub mod temporal;
pub mod base64;
pub mod typed;
pub mod tz;
pub mod tzdata;
pub mod weak;

use crate::object::R;
use crate::shape::{self, CONFIGURABLE, NATIVE, ObjKind, WRITABLE};
use crate::value::Value;
use crate::vm::{Native, NativeFn, Vm};

/// 引数（足りなければ undefined）
#[inline]
pub fn arg(args: &[Value], i: usize) -> Value {
    args.get(i).copied().unwrap_or(Value::UNDEFINED)
}

// ---- 関数を作る ----

fn native_index(vm: &mut Vm, name: &'static str, length: u32, f: NativeFn, host: bool) -> u32 {
    let key = (f as usize, name.as_ptr() as usize, length as usize);
    if let Some(&i) = vm.native_ids.get(&key)
        && vm.natives[i as usize].name == name
    {
        return i;
    }
    let i = vm.natives.len() as u32;
    vm.natives.push(Native { f, name, length, host });
    vm.native_ids.insert(key, i);
    i
}

/// 組み込みの関数オブジェクト
pub fn native(vm: &mut Vm, name: &'static str, length: u32, f: NativeFn) -> Value {
    let host = !vm.building;
    native_with(vm, name, length, f, host)
}

fn native_with(vm: &mut Vm, name: &'static str, length: u32, f: NativeFn, host: bool) -> Value {
    let i = native_index(vm, name, length, f, host);
    let s = vm.intr.native_shape;
    let o = vm.new_object(s);
    let v = vm.native_value(i);
    vm.set_fixed(o, 0, v);
    o
}

fn html_dda_call(_: &mut Vm, _: Value, _: &[Value]) -> R<Value> {
    Ok(Value::NULL)
}

/// [[IsHTMLDDA]] を持つ関数オブジェクト（document.all 用。呼ぶと null）
pub fn new_html_dda(vm: &mut Vm) -> Value {
    let i = native_index(vm, "", 0, html_dda_call, true);
    let s = vm.intr.html_dda_shape;
    let o = vm.new_object(s);
    let v = vm.native_value(i);
    vm.set_fixed(o, 0, v);
    o
}

/// data を持つ組み込みの関数（クロージャ）
pub(crate) fn closure(vm: &mut Vm, name: &'static str, length: u32, f: NativeFn, data: Value) -> Value {
    closure_with(vm, name, length, f, data, false)
}

/// data を持つ、埋め込む側の関数
pub fn host_closure(vm: &mut Vm, name: &'static str, length: u32, f: NativeFn, data: Value) -> Value {
    closure_with(vm, name, length, f, data, true)
}

fn closure_with(vm: &mut Vm, name: &'static str, length: u32, f: NativeFn, data: Value, host: bool) -> Value {
    vm.roots.push(data);
    let o = native_with(vm, name, length, f, host);
    vm.roots.pop();
    vm.set_fixed(o, 1, data);
    o
}

/// 実行中の組み込み関数の data
pub fn data(vm: &Vm) -> Value {
    vm.fixed(vm.native_callee, 1)
}

/// コンストラクタ。prototype と constructor を結ぶ
pub fn ctor(vm: &mut Vm, name: &'static str, length: u32, f: NativeFn, proto: Value) -> Value {
    let c = ctor_native(vm, name, length, f, proto);
    let g = vm.global;
    vm.put_str(g, name, c, WRITABLE | CONFIGURABLE);
    c
}

/// 大域ではなく target のプロパティとして置くコンストラクタ
pub fn ctor_in(vm: &mut Vm, target: Value, name: &'static str, length: u32, f: NativeFn, proto: Value) -> Value {
    let c = ctor_native(vm, name, length, f, proto);
    vm.put_str(target, name, c, WRITABLE | CONFIGURABLE);
    c
}

/// ctor からグローバルへの登録を除いたもの
pub fn ctor_native(vm: &mut Vm, name: &'static str, length: u32, f: NativeFn, proto: Value) -> Value {
    let c = ctor_local(vm, name, length, f);
    if proto.0 != 0 {
        let pk = vm.atoms.prototype;
        vm.put(c, pk, proto, 0);
        let ck = vm.atoms.constructor;
        vm.put(proto, ck, c, WRITABLE | CONFIGURABLE);
    }
    c
}

/// 大域に置かず、prototype も結ばないコンストラクタ
pub fn ctor_local(vm: &mut Vm, name: &'static str, length: u32, f: NativeFn) -> Value {
    let host = !vm.building;
    let i = native_index(vm, name, length, f, host);
    let s = vm.intr.ctor_native_shape;
    let c = vm.new_object(s);
    let v = vm.native_value(i);
    vm.set_fixed(c, 0, v);
    c
}

/// メソッドを足す（書き込めて、列挙しない）
pub fn method(vm: &mut Vm, o: Value, name: &'static str, length: u32, f: NativeFn) -> Value {
    let fv = native(vm, name, length, f);
    vm.put_str(o, name, fv, WRITABLE | CONFIGURABLE);
    fv
}

/// Symbol をキーにしたメソッド
pub fn method_sym(vm: &mut Vm, o: Value, key: Value, name: &'static str, length: u32, f: NativeFn) -> Value {
    let fv = native(vm, name, length, f);
    vm.put(o, key, fv, WRITABLE | CONFIGURABLE);
    fv
}

/// getter（と setter）
pub fn accessor(vm: &mut Vm, o: Value, name: &'static str, get: Option<NativeFn>, set: Option<NativeFn>) {
    let key = vm.intern_str(name);
    accessor_key(vm, o, key, name, get, set);
}

/// "get x" / "set x" の関数名
fn accessor_fn_name(vm: &Vm, prefix: &str, name: &'static str) -> &'static str {
    // "get x" のように付いて渡されたときは、付いていない名前に戻してから付け直す
    let base = name.strip_prefix("get ").or_else(|| name.strip_prefix("set ")).unwrap_or(name);
    if prefix == "get" && name.starts_with("get ") || prefix == "set" && name.starts_with("set ") {
        return name;
    }
    let full = alloc::format!("{} {}", prefix, base);
    if let Some(n) = vm.natives.iter().find(|n| n.name == full) {
        return n.name;
    }
    alloc::boxed::Box::leak(full.into_boxed_str())
}

pub fn accessor_key(vm: &mut Vm, o: Value, key: Value, name: &'static str, get: Option<NativeFn>, set: Option<NativeFn>) {
    let g = match get {
        Some(f) => native(vm, accessor_fn_name(vm, "get", name), 0, f),
        None => Value::UNDEFINED,
    };
    vm.roots.push(g);
    let s = match set {
        Some(f) => native(vm, accessor_fn_name(vm, "set", name), 1, f),
        None => Value::UNDEFINED,
    };
    vm.roots.push(s);
    let a = vm.new_accessor(g, s);
    vm.roots.truncate(vm.roots.len() - 2);
    vm.put(o, key, a, shape::ACCESSOR | CONFIGURABLE);
}

/// 書き込めない値（Math.PI など）
pub fn constant(vm: &mut Vm, o: Value, name: &str, v: Value) {
    vm.put_str(o, name, v, 0);
}

/// 結果のオブジェクト { value, done }
pub fn iter_result(vm: &mut Vm, v: Value, done: bool) -> Value {
    let s = vm.intr.iter_result_shape;
    let o = vm.new_object(s);
    vm.heap.wv(o.off() + 12, v);
    vm.heap.wv(o.off() + 16, Value::bool(done));
    o
}

/// this が求める種類のオブジェクトか
pub fn this_kind(vm: &mut Vm, this: Value, kind: ObjKind, what: &str) -> R<Value> {
    if vm.heap_is_object(this) && vm.obj_kind(this) == kind {
        return Ok(this);
    }
    Err(vm.type_error(&alloc::format!("{} called on incompatible receiver", what)))
}

// ---- 形を作る ----

/// 根の形を新しく作る（root_shapes の表には入れない）
fn fresh_root(vm: &mut Vm, kind: ObjKind, proto: Value, inline: u32, flags: u32) -> Value {
    let s = vm.alloc_shape();
    shape::init(&mut vm.heap, s, kind, proto, inline, flags);
    s
}

fn with_key(vm: &mut Vm, s: Value, name: &str, attrs: u32) -> Value {
    let key = vm.intern_str(name);
    if let Some(c) = shape::find_transition(&vm.heap, s, key, attrs) {
        return c;
    }
    vm.new_transition(s, key, attrs)
}

/// 関数の形: length と name は計算し、prototype はスロット 0
pub(crate) fn function_shape(vm: &mut Vm, kind: ObjKind, proto: Value, flags: u32, prototype: Option<u32>) -> Value {
    let inline = if prototype.is_some() { 1 } else { 0 };
    let s = fresh_root(vm, kind, proto, inline, flags);
    let s = with_key(vm, s, "length", NATIVE | CONFIGURABLE);
    let s = with_key(vm, s, "name", NATIVE | CONFIGURABLE);
    match prototype {
        Some(attrs) => with_key(vm, s, "prototype", attrs),
        None => s,
    }
}

// ---- 初期化 ----

pub fn init(vm: &mut Vm) {
    init_atoms(vm);
    init_realm(vm);
}

/// 今の Realm の組み込みオブジェクトと大域オブジェクトを作る
pub fn init_realm(vm: &mut Vm) {
    // プロトタイプの骨組み
    let object_proto = {
        let s = fresh_root(vm, ObjKind::Plain, Value::NULL, 0, 0);
        vm.new_object(s)
    };
    vm.intr.object_proto = object_proto;
    vm.mark_prototype(object_proto);
    let fp_shape = function_shape(vm, ObjKind::Native, object_proto, shape::CALLABLE, None);
    let function_proto = vm.new_object(fp_shape);
    let noop = native_index(vm, "", 0, function::noop, false);
    let v = vm.native_value(noop);
    vm.set_fixed(function_proto, 0, v);
    vm.intr.function_proto = function_proto;

    vm.intr.plain_shape = vm.root_shape(ObjKind::Plain, object_proto, shape::INLINE_MIN);
    vm.intr.native_shape = function_shape(vm, ObjKind::Native, function_proto, shape::CALLABLE, None);
    vm.intr.html_dda_shape =
        function_shape(vm, ObjKind::Native, function_proto, shape::CALLABLE | shape::HTMLDDA, None);
    vm.intr.ctor_native_shape =
        function_shape(vm, ObjKind::Native, function_proto, shape::CALLABLE | shape::CONSTRUCTOR, None);

    // 大域オブジェクト
    let g = vm.new_plain_with(object_proto, 0);
    vm.to_dict(g);
    vm.global = g;
    vm.intr.global_this = g;
    vm.put_str(g, "globalThis", g, WRITABLE | CONFIGURABLE);

    // 関数の形
    vm.intr.function_shape =
        function_shape(vm, ObjKind::Function, function_proto, shape::CALLABLE | shape::CONSTRUCTOR, Some(WRITABLE));
    // 厳格でない普通の関数は、拡張として自分の caller と arguments（常に null）を持つ（仮想）
    let s = vm.intr.function_shape;
    let s = with_key(vm, s, "arguments", NATIVE);
    vm.intr.sloppy_function_shape = with_key(vm, s, "caller", NATIVE);
    vm.intr.method_shape = function_shape(vm, ObjKind::Function, function_proto, shape::CALLABLE, None);
    vm.intr.arrow_shape = vm.intr.method_shape;
    vm.intr.class_ctor_shape =
        function_shape(vm, ObjKind::Function, function_proto, shape::CALLABLE | shape::CONSTRUCTOR, Some(0));

    // 配列
    let ap_shape = fresh_root(vm, ObjKind::Array, object_proto, 0, 0);
    let ap_shape = with_key(vm, ap_shape, "length", NATIVE | WRITABLE);
    let array_proto = vm.new_object(ap_shape);
    vm.set_fixed(array_proto, 0, Value::smi(0));
    vm.intr.array_proto = array_proto;
    vm.mark_prototype(array_proto);
    let s = fresh_root(vm, ObjKind::Array, array_proto, 0, 0);
    vm.intr.array_shape = with_key(vm, s, "length", NATIVE | WRITABLE);

    // { value, done }
    let s = fresh_root(vm, ObjKind::Plain, object_proto, 2, 0);
    let s = with_key(vm, s, "value", shape::DEFAULT);
    vm.intr.iter_result_shape = with_key(vm, s, "done", shape::DEFAULT);

    error::init(vm);
    function::init(vm);
    object::init(vm);
    iterator::init(vm);
    dynfn::init(vm);
    iter_helpers::init(vm);
    array::init(vm);
    string::init(vm);
    symbol::init(vm);
    number::init(vm);
    math::init(vm);
    bigint::init(vm);
    json::init(vm);
    promise::init(vm);
    regexp::init(vm);
    collections::init(vm);
    weak::init(vm);
    date::init(vm);
    proxy::init(vm);
    reflect::init(vm);
    typed::init(vm);
    temporal::init(vm);
    intl::init(vm);
    base64::init(vm);
    shadow_realm::init(vm);
    global::init(vm);
    disposable::init(vm);
}

fn init_atoms(vm: &mut Vm) {
    macro_rules! atoms {
        ($($field:ident = $text:expr),* $(,)?) => {
            $( vm.atoms.$field = vm.intern_str($text); )*
        };
    }
    atoms!(
        length = "length", prototype = "prototype", constructor = "constructor", name = "name",
        message = "message", value = "value", done = "done", next = "next", get = "get", set = "set",
        writable = "writable", enumerable = "enumerable", configurable = "configurable", to_string = "toString",
        value_of = "valueOf", call = "call", apply = "apply", then = "then", cause = "cause", errors = "errors",
        index = "index", input = "input", groups = "groups", indices = "indices", last_index = "lastIndex",
        callee = "callee", caller = "caller", arguments = "arguments", join = "join", raw = "raw",
        default = "default", empty = "", undefined = "undefined", null = "null", true_ = "true",
        false_ = "false", object = "object", function = "function", number = "number", string = "string",
        boolean = "boolean", symbol = "symbol", bigint = "bigint", nan = "NaN", infinity = "Infinity",
        minus_infinity = "-Infinity", zero = "0", anonymous = "anonymous", return_ = "return", throw_ = "throw",
        stack = "stack",
    );
    macro_rules! symbols {
        ($($field:ident = $text:expr),* $(,)?) => {
            $( {
                let d = vm.intern_str($text);
                vm.atoms.$field = vm.new_symbol(d);
            } )*
        };
    }
    symbols!(
        sym_iterator = "Symbol.iterator", sym_async_iterator = "Symbol.asyncIterator",
        sym_has_instance = "Symbol.hasInstance", sym_to_primitive = "Symbol.toPrimitive",
        sym_to_string_tag = "Symbol.toStringTag", sym_species = "Symbol.species",
        sym_is_concat_spreadable = "Symbol.isConcatSpreadable", sym_unscopables = "Symbol.unscopables",
        sym_match = "Symbol.match", sym_match_all = "Symbol.matchAll", sym_replace = "Symbol.replace",
        sym_search = "Symbol.search", sym_split = "Symbol.split", sym_dispose = "Symbol.dispose",
        sym_async_dispose = "Symbol.asyncDispose", sym_metadata = "Symbol.metadata",
    );
}
